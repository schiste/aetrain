import test from "node:test";
import assert from "node:assert/strict";
import { mercatorProject, projectWorldToScreen } from "./camera-model.ts";
import { sceneTransform } from "./scene-transform.ts";

test("the moving scene and the settled map project to the same pixels", () => {
  const size = { x: 391, y: 843 };
  const initial = { lon: 9, lat: 60, zoom: 5 };
  const frame = { cameraWorld: mercatorProject(initial.lon, initial.lat), zoom: initial.zoom };
  const city = mercatorProject(10.75, 59.91);
  const start = projectWorldToScreen(city, initial, size);
  for (const zoom of [4.5, 5, 6.4]) {
    const target = { lon: 10, lat: 59, zoom };
    const delta = sceneTransform(frame, target);
    const end = projectWorldToScreen(city, target, size);
    for (const axis of ["x", "y"] as const) {
      const centre = size[axis] / 2;
      const pixel = (start[axis] - centre) * delta.scale + centre + delta[axis];
      assert.ok(Math.abs(pixel - end[axis]) < 1e-8);
    }
  }
});
