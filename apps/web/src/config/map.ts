export function loadAtlas() {
  return import.meta.env.MODE === "production" ? import("../ui/shell/rail-atlas.ts") : null;
}

export function loadPreviewTracks() {
  return import.meta.env.MODE === "europe" ? import("../ui/shell/preview-infrastructure.ts") : null;
}

// Keep the mode next to the imports so Vite emits just one set of borders.
export function loadBorders() {
  return import.meta.env.MODE === "production"
    ? import("../data/detailed-borders.ts")
    : import("../data/landmass-borders.ts");
}
