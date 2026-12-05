import type { PlannerPlace } from "../data/runtime-place-artifacts.ts";
import type { PlannerEdge } from "../types/planner-engine.ts";
import { cameraForBounds, mercatorProject, type MapView } from "./camera-model.ts";
import { animateCameraTo, startSeedPulse, stopFlyAnimation, stopSeedPulse } from "./surface-animation.ts";
import { clampCamera, getViewState, getViewportBounds } from "./surface-camera.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { diagnostics } from "./surface-diagnostics.ts";
import { computeEdgeWorldBbox, isStraightLineSuspect } from "./surface-geometry.ts";
import { clearZoomInteraction } from "./surface-interaction.ts";
import { disposeSurface } from "./surface-lifecycle.ts";
import { recomputeRevealedServicePlaces } from "./surface-places.ts";
import { createDirtyFlags, diffPlannerState, hasDirtyFlags, normalizePlannerState, summarizePlannerRenderState } from "./surface-planner-state.ts";
import { invalidateView, scheduleRender, scheduleViewChangeNotification } from "./surface-scheduler.ts";
import type { CanvasMapSurface, FitBoundsOptions, MapViewportBounds, PlannerStateInput, RenderStats, ViewChangeListener } from "./surface-types.ts";

export function createSurfaceApi(ctx: SurfaceContext): CanvasMapSurface {
  return {
    flyToCity(cityId: string): void {
      const city = ctx.graph.cityMap[cityId];
      if (!city) {
        diagnostics.warn("cannot fly to unknown city", {
          city_id: cityId
        });
        return;
      }

      diagnostics.info("flying to city", {
        city_id: cityId,
        lat: city.lat,
        lon: city.lon
      });
      ctx.pendingArrivalPulseFor = cityId;
      animateCameraTo(ctx, {
        lat: city.lat,
        lon: city.lon,
        zoom: Math.max(ctx.camera.zoom, 7)
      });
    },
    fitBounds(bounds: MapViewportBounds, options: FitBoundsOptions = {}): void {
      const inset = options.insets ?? {};
      const insets = {
        top: inset.top ?? 48,
        right: inset.right ?? 48,
        bottom: inset.bottom ?? 48,
        left: inset.left ?? 48
      };
      const target = cameraForBounds(bounds, ctx.currentSize, insets, options.maxZoom);
      const reducedMotion =
        typeof window.matchMedia === "function" &&
        window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      diagnostics.info("fitting map to bounds", { ...bounds, animate: options.animate === true && !reducedMotion });
      if (options.animate === true && !reducedMotion) {
        animateCameraTo(ctx, target);
        return;
      }
      stopFlyAnimation(ctx);
      clearZoomInteraction(ctx);
      ctx.camera = clampCamera(target, ctx.currentSize);
      ctx.semanticZoom = ctx.camera.zoom;
      invalidateView(ctx, "fit-bounds");
      scheduleViewChangeNotification(ctx);
    },
    getViewState: () => getViewState(ctx),
    getViewportBounds: () => getViewportBounds(ctx),
    render(nextState: PlannerStateInput): RenderStats {
      const normalizedState = normalizePlannerState(nextState);
      const nextSignature = summarizePlannerRenderState(normalizedState);
      const dirty = diffPlannerState(ctx.currentSignature, nextSignature);
      ctx.currentState = normalizedState;
      ctx.currentSignature = nextSignature;

      if (!hasDirtyFlags(dirty)) {
        diagnostics.debug("skipped map render for non-visual planner state change", {
          search_query_length: String(normalizedState.searchQuery || "").length
        });
        return ctx.lastRenderStats;
      }

      // Drive the empty-state seed pulse off the trip length. The pulse
      // is purely a visual cue, so we start/stop the rAF loop here but
      // don't mark the cities layer dirty unless the trip flag actually
      // flipped — re-rendering on every keystroke would defeat the LOD
      // budget.
      if (normalizedState.trip.length === 0) {
        startSeedPulse(ctx);
      } else {
        stopSeedPulse(ctx);
      }

      scheduleRender(ctx, "planner-state", dirty);
      return ctx.lastRenderStats;
    },
    refreshGeometry(): void {
      // Re-project the geometry of every prepared edge from the upstream
      // planner edge metadata (which augmentGeometry just mutated). We
      // index by edge.key — guaranteed stable + unique by the planner
      // engine — so we tolerate any edge ordering. The camera is
      // intentionally untouched: the spec calls for an in-place upgrade
      // with no reset.
      const edgeByKey = new Map<string, PlannerEdge>();
      for (const edge of ctx.graph.edges) {
        edgeByKey.set(edge.key, edge);
      }
      let updated = 0;
      // Track whether this augment merged any genuinely-curved geometry. A
      // synthesized fallback is a 2-point chord; an interior vertex means the
      // real polyline arrived, which is what un-hides the network layer.
      let sawRealGeometry = false;
      for (const prepared of ctx.edgeRefs) {
        const edge = edgeByKey.get(prepared.key);
        if (!edge || !Array.isArray(edge.geometry) || edge.geometry.length < 2) {
          continue;
        }
        prepared.geometryWorld = edge.geometry.map((point) =>
          mercatorProject(point.lon, point.lat)
        );
        if (prepared.geometryWorld.length > 2) {
          sawRealGeometry = true;
        }
        prepared.worldBbox = computeEdgeWorldBbox(
          prepared.fromWorld,
          prepared.toWorld,
          prepared.geometryWorld
        );
        // Geometry was augmented from the deferred chunk loader. An edge
        // that used to be a 2-point stub may now have a real polyline,
        // so re-read the provenance flag from the upstream planner edge
        // (augmentGeometry flipped it to false where it merged a chunk)
        // and recompute the render-side confidence/suspect flags.
        prepared.isStubGeometry = edge.isStubGeometry === true;
        // A polyline simplified to a coarser LOD (geometryLod > 0) is short by
        // construction, so its vertex count / chord ratio says nothing about
        // data quality; only full-detail geometry is judged on shape.
        const simplified = (edge.geometryLod ?? 0) > 0;
        prepared.isLowConfidence = !simplified && prepared.geometryWorld.length <= 3;
        prepared.isStraightLineSuspect =
          !simplified &&
          isStraightLineSuspect(prepared.fromWorld, prepared.toWorld, prepared.geometryWorld);
        updated += 1;
      }
      // Monotonic: once real geometry has loaded the network stays visible.
      if (sawRealGeometry) {
        ctx.networkGeometryLoaded = true;
      }
      // Newly merged geometry can put a previously-hidden service-place onto a
      // now-loaded route, so re-run the reveal off the freshly upgraded edges.
      // No-ops cheaply when no place layer has streamed in yet.
      recomputeRevealedServicePlaces(ctx);
      diagnostics.info("map surface refreshed geometry", {
        updated_edge_count: updated,
        edge_count: ctx.edgeRefs.length,
        network_geometry_loaded: ctx.networkGeometryLoaded
      });
      // Drop the render-plan cache and trigger a full redraw — geometry
      // affects the network background, the prepared route polylines, and
      // every layer that consults edge polylines for hit-testing. The
      // camera/state signature is preserved so the cache miss is the only
      // observable effect.
      ctx.renderPlanCache = null;
      // The in-place bbox upgrades above can change which edges intersect the
      // viewport while frame.key is unchanged, so the station memo must drop too.
      ctx.visibleStationsCache = null;
      scheduleRender(ctx, "refresh-geometry", createDirtyFlags({
        cities: false,
        frame: false,
        labels: false,
        network: true,
        routes: true
      }));
    },
    setServicePlaceChunk(places: readonly PlannerPlace[]): void {
      // Append + project once (parallel arrays, same project-once idiom as
      // preparedStations), then recompute the reveal set. The metadata array
      // (servicePlaces) stays index-aligned with servicePlaceWorld for the
      // future hover/tooltip follow-up; only the world points feed the draw.
      for (const place of places) {
        ctx.servicePlaces.push(place);
        ctx.servicePlaceWorld.push(mercatorProject(place.lon, place.lat));
      }
      diagnostics.info("appended service-place chunk", {
        chunk_place_count: places.length,
        service_place_count_total: ctx.servicePlaces.length
      });
      recomputeRevealedServicePlaces(ctx);
    },
    setRegistryPlaces(places: readonly PlannerPlace[]): void {
      // Registry-places arrive as one short, already-filtered layer (the 4
      // standalone municipalities), so replace rather than accumulate. They
      // reveal unconditionally — no route-proximity gate — since each is a
      // place of record in its own right, not a stop hung off a rail line.
      ctx.registryPlaces.length = 0;
      ctx.registryPlaceWorld.length = 0;
      for (const place of places) {
        ctx.registryPlaces.push(place);
        ctx.registryPlaceWorld.push(mercatorProject(place.lon, place.lat));
      }
      diagnostics.info("set registry places", {
        registry_place_count: ctx.registryPlaces.length
      });
      scheduleRender(ctx, "registry-places", createDirtyFlags({ cities: true }));
    },
    setViewState(viewState: MapView | null | undefined): void {
      if (!viewState) {
        return;
      }

      diagnostics.info("setting map view state", { ...viewState });
      stopFlyAnimation(ctx);
      clearZoomInteraction(ctx);
      ctx.camera = clampCamera(viewState, ctx.currentSize);
      ctx.semanticZoom = ctx.camera.zoom;
      invalidateView(ctx, "set-view-state");
    },
    subscribeViewChange(listener: ViewChangeListener): () => void {
      diagnostics.debug("subscribed map view change listener", {
        listener_count_before: ctx.viewChangeListeners.size
      });
      ctx.viewChangeListeners.add(listener);
      return () => {
        diagnostics.debug("unsubscribed map view change listener", {
          listener_count_before: ctx.viewChangeListeners.size
        });
        ctx.viewChangeListeners.delete(listener);
      };
    },
    dispose(): void {
      disposeSurface(ctx);
    }
  };
}
