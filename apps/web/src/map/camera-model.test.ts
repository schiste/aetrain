import test from "node:test";
import assert from "node:assert/strict";

import {
  boundsCenter,
  cameraForBounds,
  fitBoundsZoom,
  mercatorProject,
  mercatorUnproject,
  panCameraByPixels,
  projectWorldToScreen,
  zoomCameraAroundPoint
} from "./camera-model.ts";

test("mercator projection roundtrips representative coordinates", () => {
  const paris = { lat: 48.8566, lon: 2.3522 };
  const world = mercatorProject(paris.lon, paris.lat);
  const restored = mercatorUnproject(world.x, world.y);

  assert.ok(Math.abs(restored.lat - paris.lat) < 0.0001);
  assert.ok(Math.abs(restored.lon - paris.lon) < 0.0001);
});

test("zoomCameraAroundPoint preserves the anchored world point on screen", () => {
  const size = { x: 1200, y: 800 };
  const camera = { lat: 50, lon: 10, zoom: 5 };
  const cityWorld = mercatorProject(4.8357, 45.764);

  const before = projectWorldToScreen(cityWorld, camera, size);
  const nextCamera = zoomCameraAroundPoint(camera, size, before, 6.5);
  const after = projectWorldToScreen(cityWorld, nextCamera, size);

  assert.ok(Math.abs(after.x - before.x) < 0.001);
  assert.ok(Math.abs(after.y - before.y) < 0.001);
});

test("panCameraByPixels shifts the projected scene by the requested screen delta", () => {
  const size = { x: 1000, y: 700 };
  const camera = { lat: 50, lon: 10, zoom: 5.25 };
  const cityWorld = mercatorProject(2.3522, 48.8566);
  const before = projectWorldToScreen(cityWorld, camera, size);
  const nextCamera = panCameraByPixels(camera, 42, -18);
  const after = projectWorldToScreen(cityWorld, nextCamera, size);

  assert.ok(Math.abs((after.x - before.x) - 42) < 0.01);
  assert.ok(Math.abs((after.y - before.y) + 18) < 0.01);
});

test("fitBoundsZoom and boundsCenter produce a Europe-scale overview", () => {
  const europeBounds = { west: -11, east: 35, south: 34, north: 72 };
  const center = boundsCenter(europeBounds);
  const zoom = fitBoundsZoom(europeBounds, { x: 1200, y: 900 }, 32);

  assert.ok(center.lon > 5 && center.lon < 20);
  assert.ok(center.lat > 45 && center.lat < 60);
  assert.ok(zoom > 3 && zoom < 6);
});

test("cameraForBounds frames the bounds inside the inset viewport", () => {
  const bounds = { west: 2, east: 12, south: 44, north: 52 };
  const size = { x: 1000, y: 800 };
  const insets = { top: 20, right: 20, bottom: 300, left: 20 };
  const camera = cameraForBounds(bounds, size, insets);

  const corners = [
    projectWorldToScreen(mercatorProject(bounds.west, bounds.north), camera, size),
    projectWorldToScreen(mercatorProject(bounds.east, bounds.south), camera, size)
  ];
  for (const corner of corners) {
    assert.ok(corner.x >= insets.left - 1 && corner.x <= size.x - insets.right + 1, `x ${corner.x}`);
    assert.ok(corner.y >= insets.top - 1 && corner.y <= size.y - insets.bottom + 1, `y ${corner.y}`);
  }
});

test("cameraForBounds caps the zoom for a single point", () => {
  const camera = cameraForBounds(
    { west: 4.8, east: 4.8, south: 45.7, north: 45.7 },
    { x: 800, y: 600 },
    { top: 0, right: 0, bottom: 0, left: 0 },
    8
  );
  assert.equal(camera.zoom, 8);
  assert.ok(Math.abs(camera.lon - 4.8) < 0.001 && Math.abs(camera.lat - 45.7) < 0.001);
});
