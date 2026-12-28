import { atlasStations, atlasTiles, trackMap } from "./map-assets.ts";

async function request(path: string, signal: AbortSignal) {
  const response = await fetch(path, { signal });
  signal.throwIfAborted();
  if (!response.ok) throw new Error(`HTTP ${response.status} loading ${path}`);
  return response;
}

export async function loadTrackMap(code: string, signal: AbortSignal) {
  const response = await request(`/infrastructure/${code}.json`, signal);
  return trackMap(await response.json());
}

export async function loadAtlasStations(signal: AbortSignal) {
  const response = await request("/rail-atlas/stations.json", signal);
  return atlasStations(await response.json());
}

export async function loadAtlasTiles(code: string, signal: AbortSignal) {
  const response = await request(`/rail-atlas/${code}.json`, signal);
  return atlasTiles(await response.json());
}

export async function loadAtlasPath(file: string, signal: AbortSignal) {
  const response = await request(`/rail-atlas/${file}`, signal);
  return response.text();
}
