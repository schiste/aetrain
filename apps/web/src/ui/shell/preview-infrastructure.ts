import { trackMap } from "../../data/map-assets.ts";
import type { CanvasMapSurface, MapViewportBounds } from "../../map/surface-types.ts";

// Initial views concentrate on the European network within the landmass extent.
const views: Record<string, [string, MapViewportBounds]> = {
  Albania: ["AL", { west: 19.2, east: 20.7, south: 40.3, north: 42.4 }],
  Belarus: ["BY", { west: 23, east: 33, south: 51, north: 56.4 }],
  Russia: ["RU", { west: 29, east: 46, south: 53, north: 60 }]
};

export function trackMaps(host: HTMLElement, map: CanvasMapSurface) {
  const close = document.createElement("button");
  close.type = "button";
  close.className = "track-map-close";
  close.hidden = true;
  host.querySelector(".map-hud")?.prepend(close);
  let request: AbortController | null = null;
  function clear() {
    request?.abort();
    request = null;
    close.hidden = true;
    map.setInfrastructure(null);
  }
  close.onclick = clear;
  return {
    async show(country: string) {
      const view = views[country];
      if (!view) return;
      clear();
      const [code, bounds] = view;
      const controller = new AbortController();
      request = controller;
      close.hidden = false;
      close.textContent = "Loading tracks… ×";
      try {
        const response = await fetch(`/infrastructure/${code}.json`, { signal: controller.signal });
        if (!response.ok) throw new Error("Missing infrastructure");
        const { path, scale } = trackMap(await response.json());
        if (controller.signal.aborted) return;
        map.setInfrastructure({ path: new Path2D(path), scale });
        map.fitBounds(bounds, { animate: false });
        close.textContent = `${country} · tracks only · no timetable ×`;
        close.focus({ preventScroll: true });
      } catch {
        if (!controller.signal.aborted) close.textContent = "Track map unavailable ×";
      }
    },
    dispose() {
      request?.abort();
      close.remove();
    }
  };
}
