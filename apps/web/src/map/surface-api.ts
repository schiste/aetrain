import { hasRailShape } from "../data/rail-shape.ts";
import { makeRouteKey } from "../data/route-keys.ts";
import type { PlannerPlace } from "../data/runtime-place-artifacts.ts";
import { cameraForBounds, mercatorProject, type MapView } from "./camera-model.ts";
import { readSize } from "./surface-dom.ts";
import { animateCameraTo, stopFlyAnimation } from "./surface-animation.ts";
import { clampCamera, getViewState, getViewportBounds } from "./surface-camera.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { diagnostics } from "./surface-diagnostics.ts";
import { computeEdgeWorldBbox, isStraightLineSuspect } from "./surface-geometry.ts";
import { clearZoomInteraction } from "./surface-interaction.ts";
import { disposeSurface } from "./surface-lifecycle.ts";
import { DETAIL_ZOOM } from "./surface-constants.ts";
import { createDirtyFlags, diffPlannerState, hasDirtyFlags, normalizePlannerState, summarizePlannerRenderState } from "./surface-planner-state.ts";
import { invalidateView, scheduleRender, scheduleViewChangeNotification } from "./surface-scheduler.ts";
import type { CanvasMapSurface, FitBoundsOptions, MapViewportBounds, PlannerStateInput, RenderStats, ViewChangeListener } from "./surface-types.ts";

export function createSurfaceApi(ctx: SurfaceContext): CanvasMapSurface {
  return {
    setStations(stations) {
      ctx.preparedStations.length = 0;
      for (const station of stations) {
        ctx.preparedStations.push({ station, world: mercatorProject(station.lon, station.lat) });
      }
      scheduleRender(ctx, "stations", createDirtyFlags({ cities: true }));
    },
    setOverview(layer) {
      ctx.overview = layer;
      scheduleRender(ctx, "overview", createDirtyFlags({ network: true }));
    },
    setInfrastructure(layer) {
      ctx.infrastructure = layer;
      scheduleRender(ctx, "infrastructure", createDirtyFlags({ network: true }));
    },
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
      animateCameraTo(ctx, {
        lat: city.lat,
        lon: city.lon,
        zoom: Math.max(ctx.camera.zoom, 7)
      }, cityId);
    },
    fitBounds(bounds: MapViewportBounds, options: FitBoundsOptions = {}): void {
      const inset = options.insets ?? {};
      const insets = {
        top: inset.top ?? 48,
        right: inset.right ?? 48,
        bottom: inset.bottom ?? 48,
        left: inset.left ?? 48
      };
      const target = cameraForBounds(bounds, readSize(ctx.mapRoot), insets, options.maxZoom);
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

      scheduleRender(ctx, "planner-state", dirty);
      return ctx.lastRenderStats;
    },
    refreshGeometry(shapes, released = []): void {
      // Project directly into the surface index. Sending these coordinates
      // through the routing worker used to block search behind two clones.
      const before = ctx.edgeRefs.length;
      let updated = 0;
      const direct = new Set<string>();
      for (const shape of shapes) {
        if (!hasRailShape(shape)) continue;
        const { from_city_id: from, to_city_id: to } = shape;
        const key = makeRouteKey(from, to);
        const reverse = makeRouteKey(to, from);
        direct.add(key);
        const forward = ctx.edgesByRoute.get(key);
        const backward = direct.has(reverse) ? undefined : ctx.edgesByRoute.get(reverse);
        if (!forward && !backward) continue;
        const points = shape.points.map(p => mercatorProject(p.lon_e5 / 1e5, p.lat_e5 / 1e5));
        const simplified = (shape.lod ?? 0) > 0;
        for (const edge of [forward, backward]) {
          if (!edge) continue;
          edge.geometryWorld = edge === forward ? points : points.slice().reverse();
          edge.worldBbox = computeEdgeWorldBbox(edge.fromWorld, edge.toWorld, edge.geometryWorld);
          edge.isStubGeometry = false;
          edge.isLowConfidence = !simplified && points.length <= 3;
          edge.isStraightLineSuspect = !simplified &&
            isStraightLineSuspect(edge.fromWorld, edge.toWorld, edge.geometryWorld);
          updated++;
        }
      }
      if (updated) ctx.networkGeometryLoaded = true;
      for (const [from, to] of released) {
        for (const key of [makeRouteKey(from, to), makeRouteKey(to, from)]) {
          const edge = ctx.edgesByRoute.get(key);
          if (!edge || edge.isStubGeometry) continue;
          edge.isStubGeometry = true;
          edge.geometryWorld = null;
          edge.worldBbox = computeEdgeWorldBbox(edge.fromWorld, edge.toWorld, null);
          updated++;
        }
      }
      if (before !== ctx.edgeRefs.length) {
        ctx.edgeRefs.sort((a, b) => b.renderPriority - a.renderPriority);
      }
      if (!updated) return;
      ctx.placesDirty = true;
      diagnostics.info("map surface refreshed geometry", {
        updated_edge_count: updated,
        edge_count: ctx.edgeRefs.length,
        network_geometry_loaded: ctx.networkGeometryLoaded
      });
      // Tile arrivals change tracks and service places, never city membership.
      scheduleRender(ctx, "refresh-geometry", createDirtyFlags({
        cities: ctx.camera.zoom >= DETAIL_ZOOM,
        frame: false,
        labels: false,
        network: !ctx.overview || ctx.camera.zoom >= DETAIL_ZOOM,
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
      ctx.placesDirty = true;
      if (ctx.camera.zoom >= DETAIL_ZOOM) scheduleRender(ctx, "places", createDirtyFlags({ cities: true }));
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
