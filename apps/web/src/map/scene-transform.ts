import { mercatorProject, scaleForZoom, type MapView } from "./camera-model.ts";
import type { MapFrame } from "./surface-types.ts";

// The transform origin is the centre of the painted viewport.
export function sceneTransform(frame: Pick<MapFrame, "cameraWorld" | "zoom">, camera: MapView) {
  const centre = mercatorProject(camera.lon, camera.lat);
  const pixels = scaleForZoom(camera.zoom);
  const scale = pixels / scaleForZoom(frame.zoom);
  const x = (frame.cameraWorld.x - centre.x) * pixels;
  const y = (frame.cameraWorld.y - centre.y) * pixels;
  return { x, y, scale, transform: `translate3d(${x}px,${y}px,0) scale(${scale})` };
}
