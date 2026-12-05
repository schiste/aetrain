// Top-level Aetrain shell. Mounted into <div id="app"> on boot. Owns:
//   - planner client (worker or inline fallback)
//   - planner store + URL state binding
//   - canvas map surface
//   - the sidebar custom element + #map / #citycount slots
//
// The shell builds a single AppContext, registers it via setAppContext, and
// the sidebar's child components consume it on every render. URL state is
// hydrated before the planner store emits its first change so the trip
// snapshot survives reloads.

import { createDiagnostics, summarizeError } from "../../app-shell/diagnostics.ts";
import { notifyServiceWorkerDatasetVersion } from "../../app-shell/service-worker.ts";
import { borderData as rawBorderData } from "../../data/landmass-borders.ts";
import { loadEdgeGeometries, loadPlannerDataset, loadRuntimePlaces } from "../../data/runtime-data.ts";
import type { PlannerPlace } from "../../data/runtime-place-artifacts.ts";
import {
  createPlannerClient,
  prewarmPlannerClient
} from "../../engine/planner-client.ts";
import { createCanvasMapSurface } from "../../map/canvas-map-surface.ts";
import type { LabelThresholdValue } from "../../map/render-model.ts";
import type { RawBorderRecord } from "../../map/landmass-model.ts";
import { derivePopThresholdForZoom } from "../../state/auto-pop-scale.ts";
import { createPlannerStore } from "../../state/planner-store.ts";
import type { PlannerState } from "../../state/planner-store.ts";
import { bindPlannerUrlState, parsePlannerUrlHash } from "../../state/planner-url-state.ts";
import { DATA_SOURCES } from "../attribution/sources.ts";
import { interestIsMeaningful } from "../runtime/city-facts.ts";
import { coveredCountriesOf } from "../runtime/coverage.ts";
import { isDebugControlsVisible } from "../runtime/debug-mode.ts";
import { buildShareText, describeDataset, formatCityCount } from "../runtime/trip-copy.ts";
import type { PlannerDataset } from "../../types/planner-dataset.ts";

import "../components/ae-sidebar.ts";
import "../components/ae-debug-toggles.ts";
import "../components/ae-help.ts";
import "../components/ae-map-loader.ts";
import "../components/ae-undo-toast.ts";
import "../attribution/ae-attribution.ts";
import { setAppContext, type AppContext } from "../runtime/context.ts";
import { beginMapLoading, updateMapLoadingLabel } from "./map-loading.ts";
import { signal, type Signal } from "../runtime/signal.ts";
import {
  escapeHtml,
  formatMinutes,
  formatPopulation
} from "../runtime/format.ts";
import { defineComponent } from "../runtime/component.ts";
import { html } from "../runtime/html.ts";

const diagnostics = createDiagnostics("web/ui/app");
const borderData = rawBorderData as RawBorderRecord[];

interface ShellResources {
  context: AppContext;
  dispose(): void;
}

let activeShell: ShellResources | null = null;
let bootInFlight: Promise<ShellResources | null> | null = null;

defineComponent("ae-app", (host) => {
  let initialized = false;
  return {
    render() {
      if (!initialized) {
        initialized = true;
        ensureShellMarkup(host);
        void boot(host).catch((error: unknown) => {
          diagnostics.error("ae-app boot failed", { error: summarizeError(error) });
        });
      }
      // We render the static shell exactly once and let the inner custom
      // elements drive their own re-renders. Returning null after the
      // first render means the host's children are never rebuilt by the
      // shell's render pass — only by the sidebar/map themselves.
      return null;
    },
    dispose() {
      diagnostics.info("ae-app disposing");
      activeShell?.dispose();
      activeShell = null;
      setAppContext(null);
    }
  };
});

function ensureShellMarkup(host: HTMLElement): void {
  if (host.querySelector("ae-sidebar")) {
    return;
  }
  host.replaceChildren(
    html`
      <ae-sidebar></ae-sidebar>
      <!--
        role="region" rather than "application" so screen readers keep
        their usual heading / landmark shortcuts working when the map
        has focus. The keyboard pan/zoom handler is bound to the
        element directly and fires regardless of role; the only thing
        "application" bought us was forwarding *every* key to JS, which
        we don't actually need (we capture specific keys explicitly).
        aria-keyshortcuts surfaces the bindings to assistive tech that
        can read them.
      -->
      <div
        id="map"
        role="region"
        aria-label="European rail network map"
        aria-keyshortcuts="ArrowUp ArrowDown ArrowLeft ArrowRight Plus Minus Enter Slash Escape"
        tabindex="0"
      ></div>
      <ae-map-loader></ae-map-loader>
      ${isDebugControlsVisible() ? html`<ae-debug-toggles></ae-debug-toggles>` : null}
      <ae-help></ae-help>
      <div class="map-hud">
        <div id="citycount">
          <span id="cc-text">Loading cities\u2026</span>
        </div>
        <div id="map-legend">
          <span class="legend-swatch" aria-hidden="true"></span>
          <span>Not covered yet</span>
        </div>
      </div>
      <ae-attribution></ae-attribution>
      <ae-undo-toast></ae-undo-toast>
    `
  );
}

async function boot(host: HTMLElement): Promise<ShellResources | null> {
  if (activeShell) {
    return activeShell;
  }
  if (bootInFlight) {
    return bootInFlight;
  }

  bootInFlight = (async () => {
    diagnostics.info("booting ae-app shell");
    // Surface the map loader from the first frame: this begins before the
    // dataset fetch and ends once the surface has rendered (below). The
    // <ae-map-loader> overlay reads this via the shared mapLoadingState.
    const endBootLoading = beginMapLoading("Loading map…");
    const statusText = signal("Loading dataset…");
    const visibility = signal({ shown: 0, total: 0, reachable: 0 });
    const stateSignal = signal<PlannerState>(createSeedState());
    const copyButtonLabel = signal("Copy summary");
    const shareButtonLabel = signal("Share link");
    const announcement = signal("");
    const datasetMeta = signal<string>("Loading dataset…");
    const searchOpen = signal<boolean>(false);
    const pendingInsertAt = signal<number | null>(null);

    // Pre-warm the planner worker in parallel with the dataset fetch. This
    // overlaps worker module resolution + WASM compile cost (typically
    // 100-300ms) with the network/parse cost of loading the dataset, which
    // would otherwise be serialised. The worker sits idle until INITIALIZE
    // arrives below.
    const prewarmedPlanner = prewarmPlannerClient();

    let dataset: PlannerDataset;
    try {
      dataset = await loadPlannerDataset();
    } catch (error) {
      // No POC fallback to silently degrade to. Release the pre-warmed
      // worker, render a hard error state in place of the shell, and stop.
      prewarmedPlanner.abort();
      diagnostics.error("failed to load planner dataset", {
        error: summarizeError(error)
      });
      // renderLoadError wipes the shell (and the loader element with it),
      // but drain the ref-count anyway so the signal stays truthful.
      endBootLoading();
      renderLoadError(host, error);
      return null;
    }

    const coveredCountries = coveredCountriesOf(dataset.cities);
    datasetMeta.set(
      describeDataset({
        countryCount: coveredCountries.length,
        sourceCount: DATA_SOURCES.length,
        generatedAt: dataset.meta?.generated_at ?? null
      })
    );
    host.dataset.datasetVersion = dataset.meta?.dataset_version || "";

    diagnostics.info("dataset loaded into ae-app", {
      city_count: dataset.cities.length,
      station_count: dataset.stations?.length ?? 0,
      route_count: Object.keys(dataset.routeData).length,
      dataset_version: dataset.meta?.dataset_version || null
    });

    void notifyServiceWorkerDatasetVersion(dataset.meta?.dataset_version);

    let planner;
    try {
      planner = await prewarmedPlanner.initialize(
        dataset.cities,
        dataset.routeData,
        dataset.plannerArtifacts
      );
    } catch (error) {
      diagnostics.warn(
        "pre-warmed worker initialize failed, falling back to fresh client",
        { error: summarizeError(error) }
      );
      planner = await createPlannerClient(
        dataset.cities,
        dataset.routeData,
        dataset.plannerArtifacts
      );
    }
    const graph = planner.metadata;
    if (graph.invalidRouteKeys.length > 0) {
      host.dataset.invalidRouteCount = String(graph.invalidRouteKeys.length);
      diagnostics.warn("planner metadata contains invalid route keys", {
        invalid_route_count: graph.invalidRouteKeys.length
      });
    }

    const plannerStore = createPlannerStore({
      cities: dataset.cities,
      planner,
      onStateChange(next) {
        // Push a fresh reference so signal change detection fires (the
        // store mutates its state in place).
        stateSignal.set({ ...next });
      },
      onStatusChange(text) {
        statusText.set(text);
      }
    });

    const mapSurface = createCanvasMapSurface({
      borderData,
      cities: dataset.cities,
      stations: dataset.stations ?? [],
      elementId: "map",
      escapeHtml,
      formatMinutes,
      formatPopulation,
      graph,
      labelThreshold,
      deriveAutoPopThreshold: derivePopThresholdForZoom,
      coveredCountries,
      onCitySelect(cityId) {
        diagnostics.info("toggle city requested", { city_id: cityId });
        void plannerStore.toggleCity(cityId).catch((error: unknown) => {
          diagnostics.error("toggleCity failed", { error: summarizeError(error) });
        });
      },
      onSegmentSelect(segmentIndex) {
        // segment i bridges trip[i] → trip[i+1], so the insertion target
        // is trip index segmentIndex + 1.
        const insertAt = segmentIndex + 1;
        diagnostics.info("segment-click insert requested", {
          segment_index: segmentIndex,
          insert_at: insertAt
        });
        pendingInsertAt.set(insertAt);
        searchOpen.set(true);
      },
      onRenderStatsChange(stats) {
        visibility.set({
          shown: stats.shown,
          total: stats.total,
          reachable: stats.reachable
        });
        const ccText = document.getElementById("cc-text");
        if (ccText) ccText.textContent = formatCityCount(stats.shown);
        statusText.set(formatCityCount(stats.shown));
      }
    });

    function announce(text: string): void {
      // Clear first so repeating the same message is still announced.
      announcement.set("");
      window.setTimeout(() => announcement.set(text), 60);
      window.setTimeout(() => {
        if (announcement.peek() === text) announcement.set("");
      }, 6000);
    }

    const context: AppContext = {
      store: plannerStore,
      state: stateSignal,
      graph,
      cities: dataset.cities,
      segmentsOf(state: PlannerState) {
        return state.segments;
      },
      suggestionsOf(state: PlannerState) {
        return state.suggestions;
      },
      visibility,
      statusText,
      datasetMeta,
      search: {
        isOpen: searchOpen,
        setOpen(open: boolean) {
          searchOpen.set(open);
          // Closing the panel without picking anything also cancels the
          // pending insert target — otherwise a later toggleCity call
          // would unexpectedly insert at a stale index.
          if (!open) {
            pendingInsertAt.set(null);
          }
        },
        onSelectResult(cityId: string) {
          const insertIndex = pendingInsertAt.peek();
          if (insertIndex !== null) {
            diagnostics.info("inserting search result at gap", {
              insert_at: insertIndex,
              city_id: cityId
            });
            void plannerStore
              .insertStop(insertIndex, cityId)
              .catch((error: unknown) => {
                diagnostics.error("insertStop failed", {
                  error: summarizeError(error)
                });
              });
            pendingInsertAt.set(null);
          } else {
            void plannerStore.toggleCity(cityId).catch((error: unknown) => {
              diagnostics.error("toggleCity failed", { error: summarizeError(error) });
            });
          }
          searchOpen.set(false);
          void plannerStore.setSearchQuery("").catch((error: unknown) => {
            diagnostics.error("setSearchQuery failed", { error: summarizeError(error) });
          });
          mapSurface.flyToCity(cityId);
        },
        pendingInsertAt,
        requestInsertAt(index: number) {
          diagnostics.info("insert-between requested", { index });
          pendingInsertAt.set(index);
          searchOpen.set(true);
        }
      },
      copyButtonLabel,
      shareButtonLabel,
      announcement,
      coveredCountries,
      showInterest: interestIsMeaningful(dataset.cities),
      async onShareTrip() {
        const state = plannerStore.getState();
        if (state.trip.length === 0) {
          diagnostics.debug("ignored share for empty trip");
          flashLabel(copyButtonLabel, "Add a stop first", "Copy summary");
          announce("Add at least one stop to copy a trip summary.");
          return;
        }
        const text = buildShareText({
          trip: state.trip,
          segments: state.segments,
          cityMap: graph.cityMap,
          url: window.location.href
        });
        try {
          await copyText(text);
        } catch (error) {
          diagnostics.warn("copy summary failed", { error: summarizeError(error) });
          announce("Could not copy automatically. Copy the link from the address bar instead.");
          return;
        }
        flashLabel(copyButtonLabel, "Copied!", "Copy summary");
        announce("Trip summary copied to clipboard.");
      },
      async onShareLink() {
        const state = plannerStore.getState();
        if (state.trip.length === 0) {
          flashLabel(shareButtonLabel, "Add a stop first", "Share link");
          announce("Add at least one stop, then share the link.");
          return;
        }
        const url = window.location.href;
        if (canUseNativeShare()) {
          try {
            await navigator.share({
              title: "My Aetrain rail trip",
              text: `A ${state.trip.length}-stop rail trip planned on Aetrain`,
              url
            });
            return;
          } catch (error) {
            // Dismissing the share sheet is not a failure; anything else
            // falls back to copying the link.
            if (error instanceof DOMException && error.name === "AbortError") {
              return;
            }
            diagnostics.warn("native share failed, copying link instead", {
              error: summarizeError(error)
            });
          }
        }
        try {
          await copyText(url);
        } catch (error) {
          diagnostics.warn("copy link failed", { error: summarizeError(error) });
          announce("Could not copy automatically. Copy the link from the address bar instead.");
          return;
        }
        flashLabel(shareButtonLabel, "Link copied!", "Share link");
        announce("Link copied to clipboard.");
      },
      onClearTrip() {
        diagnostics.info("clear trip requested");
        void plannerStore.clearTrip().catch((error: unknown) => {
          diagnostics.error("clearTrip failed", { error: summarizeError(error) });
        });
      },
      onResetFilters() {
        diagnostics.info("filters reset requested");
        const snapshot = plannerStore.getState();
        plannerStore.setFilterInterest(5);
        // Order matters: clear the manual override first, then write
        // the zoom-derived value via the auto setter. Doing it in this
        // sequence avoids a transient render frame where filterPop is
        // back at the default 100 between writes.
        plannerStore.clearManualFilterPop();
        const view = mapSurface.getViewState();
        plannerStore.setAutoFilterPop(roundToSliderStep(derivePopThresholdForZoom(view.zoom)));
        plannerStore.setLegRange({ min: 0, max: snapshot.legDynMax });
      }
    };

    setAppContext(context);

    // Re-render every time the store's effective state changes so the map
    // surface re-derives (the store also calls onRenderStatsChange via
    // mapSurface.render). The legacy app called updateRenderedVisibility()
    // directly inside onStateChange — we mirror that here.
    plannerStore.subscribe(() => {
      mapSurface.render(plannerStore.getState());
    });

    const urlBinding = bindPlannerUrlState({
      plannerStore,
      mapSurface,
      cities: dataset.cities
    });
    const urlHadMapView = parsePlannerUrlHash(window.location.hash)?.mapView != null;
    await urlBinding.hydrate();
    diagnostics.info("url state hydrated");
    if (!urlHadMapView) {
      fitInitialView(mapSurface, dataset.cities, plannerStore.getState().trip);
    }
    const stopUrlSync = urlBinding.start();

    plannerStore.initialize();
    // Push initial state into the signal so child components see real
    // values on their first render (before any user action).
    stateSignal.set({ ...plannerStore.getState() });
    mapSurface.render(plannerStore.getState());
    diagnostics.info("ae-app shell mounted");
    // The map is now interactive. End the boot-loading episode; if the
    // deferred geometry upgrade below is still in flight it keeps its own
    // ref-count, so the overlay stays up seamlessly until that finishes too.
    endBootLoading();

    // Hot upgrade: kick off the deferred edge-geometry load *after* the
    // shell is interactive. Cold path remains under the small-payload
    // budget; once geometry lands we augment the planner model in place
    // and re-derive the current trip so its segments and the background
    // network gain curves. Failures degrade silently to straight-line
    // geometry — the planner adapter already synthesised those.
    //
    // The viewport-streaming stub passes the current map bounds so the
    // backend's (forthcoming) per-chunk bbox metadata can be used to
    // skip non-visible chunks. Without bboxes, every chunk is treated
    // as visible — same behaviour as before. See
    // docs/bugs/2026-05-edge-geometry-chunk-bboxes.md.
    const loadedChunkFiles = new Set<string>();
    void scheduleEdgeGeometryUpgrade({
      planner,
      plannerStore,
      mapSurface,
      loadedChunkFiles
    });
    // Hot upgrade: stream the lazy place layers alongside the geometry.
    // Service-places reveal progressively as their supporting rail geometry
    // lands (the surface keys reveal off loaded edges); registry-places are a
    // tiny standalone layer surfaced once. Failures degrade to cities-only —
    // the layers are optional. See project_place_layers_unconsumed.
    void scheduleRuntimePlaceLoad({
      meta: dataset.meta,
      mapSurface
    });
    // Re-fetch newly-visible chunks on view change. Debounced via the
    // existing subscribeViewChange (which already batches at
    // VIEW_CHANGE_COMMIT_DELAY_MS in the surface). When the manifest
    // has no bboxes, the seenChunkFiles dedupe makes every re-fetch a
    // no-op after the first call — current behaviour is preserved.
    const stopGeometryRefetch = mapSurface.subscribeViewChange(() => {
      void scheduleEdgeGeometryUpgrade({
        planner,
        plannerStore,
        mapSurface,
        loadedChunkFiles,
        triggeredBy: "view-change"
      });
    });

    // Auto-adjust the population filter to match the current zoom
    // level. The store's setAutoFilterPop is a no-op when the user has
    // manually overridden the slider, so we can listen unconditionally
    // here. Also fire once at boot so the initial zoom drives the
    // first threshold, not the store's hard-coded default of 100.
    //
    // This only syncs the *slider thumb* (cosmetic) — the map's dot gate
    // samples the continuous curve against the live camera zoom itself.
    // We round to the slider's step of 10 so the thumb doesn't sit on a
    // non-multiple and look jittery; the gate stays continuous regardless.
    const applyAutoPopFromZoom = () => {
      const view = mapSurface.getViewState();
      const next = roundToSliderStep(derivePopThresholdForZoom(view.zoom));
      plannerStore.setAutoFilterPop(next);
    };
    applyAutoPopFromZoom();
    const stopAutoPop = mapSurface.subscribeViewChange(applyAutoPopFromZoom);

    const onBeforeUnload = () => {
      diagnostics.info("ae-app beforeunload cleanup");
      stopGeometryRefetch();
      stopAutoPop();
      planner.close();
      stopUrlSync();
    };
    window.addEventListener("beforeunload", onBeforeUnload);

    const resources: ShellResources = {
      context,
      dispose(): void {
        diagnostics.info("ae-app shell disposing");
        window.removeEventListener("beforeunload", onBeforeUnload);
        stopGeometryRefetch();
        stopAutoPop();
        stopUrlSync();
        planner.close();
        // Removes the map's wheel/pointer/keyboard/resize/DPR listeners,
        // observers, rAF loops and timers, and drops view-change subscribers.
        mapSurface.dispose();
      }
    };
    activeShell = resources;
    return resources;
  })();

  try {
    return await bootInFlight;
  } finally {
    bootInFlight = null;
  }
}

// Coalesce window for streamed geometry chunks. Each chunk that lands within
// this window of an open flush joins the same batch, so the boot burst of 7
// chunks collapses into one (or few) merged `augmentGeometry` calls instead of
// 7 serial round-trips on the single-threaded planner worker. That worker also
// serves derive-trip, so fewer augments == less queue contention during the
// post-boot window where the perf test adds stops and measures derive-trip P50.
// A leading-edge throttle (not a reset debounce): the first un-flushed chunk
// opens the window, later chunks join it, and the window still fires on time so
// a slow trickle of chunks can't starve the flush indefinitely.
const GEOMETRY_AUGMENT_COALESCE_MS = 250;

interface EdgeGeometryUpgradeArgs {
  planner: {
    augmentGeometry(rawEdgeGeometries: import("../../types/planner-dataset.ts").RawEdgeGeometries): Promise<void>;
  };
  plannerStore: {
    refreshDerivedState(): Promise<boolean>;
  };
  mapSurface: {
    refreshGeometry(): void;
    getViewportBounds(): import("../../map/canvas-map-surface.ts").MapViewportBounds;
  };
  /** Mutated in place to record which chunk files have been fetched
   *  across all calls in this shell instance. Lets re-fetches dedupe. */
  loadedChunkFiles: Set<string>;
  triggeredBy?: "initial" | "view-change";
}

async function scheduleEdgeGeometryUpgrade({
  planner,
  plannerStore,
  mapSurface,
  loadedChunkFiles,
  triggeredBy = "initial"
}: EdgeGeometryUpgradeArgs): Promise<void> {
  const startedAt =
    typeof performance !== "undefined" && typeof performance.now === "function"
      ? performance.now()
      : Date.now();
  // Only surface the loader for the initial deferred load. View-change
  // refetches are mostly no-op cache hits (the manifest has no per-chunk
  // bboxes yet) and would flash the overlay on every pan; skip them until
  // real viewport streaming makes each refetch meaningful.
  const endLoading =
    triggeredBy === "initial" ? beginMapLoading("Loading rail geometry…") : null;
  try {
    let appliedChunks = 0;
    let flushedBatches = 0;
    // Geometries buffered behind the coalesce window, the open-window timer,
    // and a serial chain so two flushes can never race an augment onto the
    // worker concurrently.
    let pendingGeometries: import("../../types/planner-dataset.ts").RawEdgeGeometry[] = [];
    let flushTimer: ReturnType<typeof setTimeout> | null = null;
    let flushChain: Promise<void> = Promise.resolve();

    const flushPending = async (): Promise<void> => {
      if (pendingGeometries.length === 0) {
        return;
      }
      const batch = pendingGeometries;
      pendingGeometries = [];
      await planner.augmentGeometry({ geometries: batch });
      mapSurface.refreshGeometry();
      flushedBatches += 1;
    };

    const scheduleFlush = (): void => {
      // Leading-edge throttle: the first buffered chunk opens the window;
      // chunks arriving before it fires simply join the same batch.
      if (flushTimer !== null) {
        return;
      }
      flushTimer = setTimeout(() => {
        flushTimer = null;
        flushChain = flushChain.then(flushPending);
      }, GEOMETRY_AUGMENT_COALESCE_MS);
    };

    const result = await loadEdgeGeometries({
      viewport: mapSurface.getViewportBounds(),
      seenChunkFiles: loadedChunkFiles,
      // Buffer each chunk and let the coalesce window merge the boot burst
      // into one (or few) augments instead of one worker round-trip per chunk.
      // augmentGeometry walks all edges regardless of batch size, so a merged
      // batch fills the same edges in a single O(edges) pass and refreshGeometry
      // redraws the (now partially real) network once per flush. The combined
      // `result.geometries` stays empty over the worker path and is
      // intentionally NOT re-applied below.
      onChunk: (chunk) => {
        loadedChunkFiles.add(chunk.chunkFile);
        for (const geometry of chunk.geometries.geometries) {
          pendingGeometries.push(geometry);
        }
        appliedChunks += 1;
        // Only the load that owns the overlay (the initial deferred load)
        // advances its label. updateMapLoadingLabel is a no-op when nothing is
        // loading, so a view-change refetch can't resurrect or stomp it.
        if (endLoading) {
          updateMapLoadingLabel(
            `Loading rail geometry… ${chunk.loadedCount} of ${chunk.totalCount}`
          );
        }
        scheduleFlush();
      }
    });

    // Drain whatever is still buffered behind the throttle window so the final
    // batch is augmented before derived state recomputes against it.
    if (flushTimer !== null) {
      clearTimeout(flushTimer);
      flushTimer = null;
    }
    flushChain = flushChain.then(flushPending);
    await flushChain;

    if (result.loadedChunkFiles.length === 0) {
      // Nothing new to apply (cache hit on every visible chunk). The
      // common case for view-change triggers once everything's loaded.
      // Checked via loadedChunkFiles, not result.geometries — the latter is
      // empty in streaming mode even when chunks were applied via onChunk.
      diagnostics.debug("geometry upgrade no-op", {
        triggered_by: triggeredBy,
        already_loaded_count: loadedChunkFiles.size
      });
      return;
    }
    for (const file of result.loadedChunkFiles) {
      loadedChunkFiles.add(file);
    }
    // Derived planner state (trip legs, summaries) only needs recomputing once
    // the network is fully upgraded, so it stays out of the per-chunk path —
    // we don't pay its O(routes) cost on every chunk for state the background
    // reveal doesn't depend on.
    await plannerStore.refreshDerivedState();
    const now =
      typeof performance !== "undefined" && typeof performance.now === "function"
        ? performance.now()
        : Date.now();
    diagnostics.info("geometry augmented", {
      triggered_by: triggeredBy,
      applied_chunks: appliedChunks,
      // The coalesce ratio: how many streamed chunks collapsed into how many
      // worker augment round-trips. The boot burst (7 chunks) should land as 1
      // (or few) flushes — the headline metric for this contention fix.
      flushed_batches: flushedBatches,
      newly_loaded_chunks: result.loadedChunkFiles.length,
      total_loaded_chunks: loadedChunkFiles.size,
      elapsed_ms: Math.round((now - startedAt) * 1000) / 1000
    });
  } catch (error) {
    diagnostics.warn("deferred edge-geometry upgrade failed", {
      triggered_by: triggeredBy,
      error: summarizeError(error)
    });
  } finally {
    endLoading?.();
  }
}

interface RuntimePlaceLoadArgs {
  meta: import("../../types/planner-dataset.ts").RuntimeArtifactMeta | undefined;
  mapSurface: {
    /** Append a streamed batch of service-places; the surface accumulates
     *  them and recomputes which sit on loaded rail geometry. */
    setServicePlaceChunk(places: PlannerPlace[]): void;
    /** Replace the standalone authority places (already filtered to unlinked). */
    setRegistryPlaces(places: PlannerPlace[]): void;
  };
}

/** Read a string-valued meta field. `RuntimeArtifactMeta` is an open record
 *  (`[key: string]: unknown`), so the manifest paths come back untyped — coerce
 *  defensively and treat a missing/blank value as "layer absent". */
function readStringMetaField(
  meta: RuntimePlaceLoadArgs["meta"],
  key: string
): string | null {
  const value = meta?.[key];
  return typeof value === "string" && value.length > 0 ? value : null;
}

/**
 * Stream the two lazy place layers after the shell is interactive.
 *
 * service-places: streamed chunk-by-chunk into `setServicePlaceChunk`, which
 * accumulates and recomputes the reveal index. Reveal is driven by the surface
 * (proximity to loaded rail geometry), so the stops light up as their corridor
 * geometry arrives — no global "all or nothing" flash.
 *
 * registry-places: a tiny single-chunk layer. We load it fully (no `onChunk`,
 * so the terminal result carries the combined array) and keep only the
 * standalone (unlinked) municipalities — the linked ones duplicate a city dot.
 *
 * Both layers are optional: a dataset without the manifests is a silent no-op,
 * and a fetch failure degrades to cities-only.
 */
async function scheduleRuntimePlaceLoad({
  meta,
  mapSurface
}: RuntimePlaceLoadArgs): Promise<void> {
  const serviceManifest = readStringMetaField(meta, "service_place_artifact_path");
  const registryManifest = readStringMetaField(meta, "registry_place_artifact_path");

  const tasks: Promise<void>[] = [];

  if (serviceManifest) {
    // Per-layer dedup set: the manifest is single-chunk today, but the set
    // keeps the streaming contract honest if it grows (and matches the
    // geometry upgrade's seen-set idiom).
    const seenChunkFiles = new Set<string>();
    tasks.push(
      loadRuntimePlaces({
        manifestFile: serviceManifest,
        layerId: "service-places",
        seenChunkFiles,
        onChunk: (chunk) => {
          seenChunkFiles.add(chunk.chunkFile);
          mapSurface.setServicePlaceChunk(chunk.places);
        }
      })
        .then((result) => {
          diagnostics.info("service-places layer loaded", {
            loaded_chunk_count: result.loadedChunkFiles.length
          });
        })
        .catch((error: unknown) => {
          diagnostics.warn("service-places layer load failed", {
            error: summarizeError(error)
          });
        })
    );
  } else {
    diagnostics.debug("service-places layer absent from meta");
  }

  if (registryManifest) {
    tasks.push(
      loadRuntimePlaces({
        manifestFile: registryManifest,
        layerId: "registry-places"
        // No onChunk: this layer is tiny, so we take the combined terminal
        // result and filter it in one pass.
      })
        .then((result) => {
          const standalone = result.places.filter((place) => place.linkedCityId == null);
          mapSurface.setRegistryPlaces(standalone);
          diagnostics.info("registry-places layer loaded", {
            total_count: result.places.length,
            standalone_count: standalone.length
          });
        })
        .catch((error: unknown) => {
          diagnostics.warn("registry-places layer load failed", {
            error: summarizeError(error)
          });
        })
    );
  } else {
    diagnostics.debug("registry-places layer absent from meta");
  }

  await Promise.all(tasks);
}

// The population slider has a step of 10; the auto curve returns continuous
// thousands, so snap the value we write to the slider to the nearest step to
// keep the thumb from landing on a non-multiple. Clamped to the curve's 0
// floor. The map's dot gate does NOT use this — it samples the raw curve.
const POP_SLIDER_STEP = 10;
function roundToSliderStep(value: number): number {
  return Math.max(0, Math.round(value / POP_SLIDER_STEP) * POP_SLIDER_STEP);
}

function createSeedState(): PlannerState {
  return {
    distFromLast: {},
    filterInterest: 5,
    filterPop: 100,
    popFilterManual: false,
    legDynMax: 1440,
    legMax: 1440,
    legMin: 0,
    searchQuery: "",
    searchResults: [],
    searchPending: false,
    searchSettledQuery: "",
    segments: [],
    suggestions: [],
    trip: []
  };
}

function renderLoadError(host: HTMLElement, error: unknown): void {
  const summary = summarizeError(error);
  const detail = summary.message || "Unknown error";
  const onRetry = (event: Event) => {
    event.preventDefault();
    window.location.reload();
  };
  host.replaceChildren(
    html`
      <div
        class="ae-load-error"
        role="alert"
        aria-live="assertive"
        data-testid="ae-load-error"
      >
        <div class="ae-load-error-card">
          <h1>Couldn't load planner data</h1>
          <p>The Aetrain dataset failed to load. Check your network connection and try again.</p>
          <pre class="ae-load-error-detail">${detail}</pre>
          <button type="button" class="btn bp" onclick=${onRetry}>Retry</button>
        </div>
      </div>
    `
  );
}

function labelThreshold(zoom: number): LabelThresholdValue {
  if (zoom <= 4) return { interest: 10, pop: 2_000_000 };
  if (zoom <= 5) return { interest: 8, pop: 500_000 };
  if (zoom <= 6) return { interest: 7, pop: 200_000 };
  if (zoom <= 7) return { interest: 6, pop: 100_000 };
  if (zoom <= 8) return { interest: 5, pop: 50_000 };
  if (zoom <= 9) return { interest: 4, pop: 20_000 };
  return { interest: 1, pop: 0 };
}

async function copyText(text: string): Promise<void> {
  if (navigator.clipboard?.writeText) {
    await navigator.clipboard.writeText(text);
    return;
  }

  const input = document.createElement("textarea");
  input.value = text;
  input.setAttribute("readonly", "readonly");
  input.style.position = "absolute";
  input.style.left = "-9999px";
  document.body.appendChild(input);
  input.select();
  const copied = document.execCommand("copy");
  document.body.removeChild(input);
  if (!copied) {
    throw new Error("Copy to clipboard is not available in this browser");
  }
}

function flashLabel(label: Signal<string>, text: string, restore: string): void {
  label.set(text);
  window.setTimeout(() => label.set(restore), 1500);
}

function canUseNativeShare(): boolean {
  if (typeof navigator.share !== "function") return false;
  // Only hand off to the OS share sheet on touch / narrow devices; on
  // desktop a copied link is the more predictable outcome.
  return (
    window.matchMedia("(pointer: coarse)").matches ||
    window.matchMedia("(max-width: 800px)").matches
  );
}

interface FitCity {
  id: string;
  lat: number;
  lon: number;
}

/**
 * Frame the map on first load: the trip when the URL carries one, otherwise
 * the whole rail network (the default Europe-wide view left the network
 * squashed against the bottom edge). Instant when the user prefers reduced
 * motion; the surface decides that, we only ask for an animation.
 */
function fitInitialView(
  mapSurface: { fitBounds(bounds: { west: number; east: number; south: number; north: number }, options?: { animate?: boolean; maxZoom?: number }): void },
  cities: readonly FitCity[],
  trip: readonly string[]
): void {
  const byId = new Map(cities.map((city) => [city.id, city]));
  const tripCities = trip.map((id) => byId.get(id)).filter((city): city is FitCity => city !== undefined);
  const subject = tripCities.length > 0 ? tripCities : cities;
  if (subject.length === 0) return;
  // A trip is framed exactly; for the whole network use the 0.5%-99.5%
  // extent so a stray outlier (or a mis-geocoded city) cannot blow up the box.
  const trim = tripCities.length > 0 ? 0 : 0.005;
  const lons = subject.map((city) => city.lon).sort((a, b) => a - b);
  const lats = subject.map((city) => city.lat).sort((a, b) => a - b);
  const low = Math.floor(trim * (subject.length - 1));
  const high = subject.length - 1 - low;
  const west = lons[low] ?? 0;
  const east = lons[high] ?? 0;
  const south = lats[low] ?? 0;
  const north = lats[high] ?? 0;
  mapSurface.fitBounds(
    { west, east, south, north },
    tripCities.length > 0 ? { animate: true, maxZoom: 8 } : { animate: false, maxZoom: 7 }
  );
}

export async function mountAetrainShell(root: HTMLElement): Promise<void> {
  diagnostics.info("mounting ae-app into root");
  if (!root.querySelector("ae-app")) {
    const node = document.createElement("ae-app");
    root.replaceChildren(node);
  }
}
