// Run with Node 24+ after publishing a dataset or replacing regional tracks.
// Use the same decoder and shape checks as detailed tiles. A stale overview
// is ignored by the client until regenerated.
import { readFileSync, writeFileSync } from "node:fs";
import { decodeTilePayload } from "../src/data/geometry-tiles.ts";
import { hasRailShape } from "../src/data/rail-shape.ts";
import { mercatorProject } from "../src/map/camera-model.ts";

const json = file => JSON.parse(readFileSync(file, "utf8"));
const root = "../../dist-data/";
const { base_path, dataset_version } = json(root + "datasets/current.json");
const scale = 2 ** 18;
const tiles = new Map();
// Keep each path intact. Include its full extent in the tile bounds so a
// long train line is visible even when its starting city is off screen.
function addPath(path, coords) {
  const [x,y] = coords[0];
  const key = Math.floor(x/1024) + ":" + Math.floor(y/1024);
  if (!tiles.has(key)) tiles.set(key, {
    minX: 1, maxX: 0, minY: 1, maxY: 0, path: ""
  });
  const tile = tiles.get(key);
  for (const [a,b] of coords) {
    tile.minX = Math.min(tile.minX, a/scale);
    tile.minY = Math.min(tile.minY, b/scale);
    tile.maxX = Math.max(tile.maxX, a/scale);
    tile.maxY = Math.max(tile.maxY, b/scale);
  }
  tile.path += path;
}
const segments = new Set();
// Douglas-Peucker at a quarter of a pixel at zoom 7. Preserve at least
// one bend, even on short tracks.
function simplify(points, start, end, keep) {
  const [x,y] = points[start];
  const dx = points[end][0]-x, dy = points[end][1]-y;
  const length = dx*dx + dy*dy || 1;
  let max = start === 0 && end === points.length-1 ? 0 : 4;
  let split = -1;
  for (let i = start+1; i < end; i++) {
    const a = points[i][0]-x, b = points[i][1]-y;
    const t = Math.min(1, Math.max(0, (a*dx+b*dy)/length));
    const distance = (a-t*dx)**2 + (b-t*dy)**2;
    if (distance > max) {
      max = distance;
      split = i;
    }
  }
  if (split < 0) return;
  simplify(points, start, split, keep);
  keep.push(points[split]);
  simplify(points, split, end, keep);
}
function append(dir, manifest) {
  for (const tile of json(dir + manifest).chunks) {
    const lod = tile.lods.find(entry => entry.level === 2);
    for (const shape of decodeTilePayload(json(dir + (lod?.file ?? tile.file)))) {
      if (!hasRailShape(shape)) continue;
      let coords = [];
      for (const point of shape.points) {
        const world = mercatorProject(point.lon_e5 / 1e5, point.lat_e5 / 1e5);
        const xy = [Math.round(world.x * scale), Math.round(world.y * scale)];
        const prev = coords.at(-1);
        if (!prev || prev[0] !== xy[0] || prev[1] !== xy[1]) coords.push(xy);
      }
      if (coords.length < 3) continue;
      const keep = [coords[0]];
      simplify(coords, 0, coords.length-1, keep);
      keep.push(coords.at(-1));
      coords = keep;
      const [x,y] = coords[0];
      const [u,v] = coords.at(-1);
      if (!coords.some(([a,b]) => (a-x)*(v-y) !== (b-y)*(u-x))) continue;
      if (x > u || (x === u && y > v)) coords.reverse();
      let path = "";
      for (let i = 1; i < coords.length; i++) {
        const [a,b] = coords[i-1];
        const from = a * scale + b;
        const to = coords[i][0] * scale + coords[i][1];
        const key = from < to ? from + ":" + to : to + ":" + from;
        if (segments.has(key)) {
          if (path) addPath(path, coords);
          path = "";
          continue;
        }
        segments.add(key);
        if (!path) path = "M" + coords[i-1] + "l";
        path += (coords[i][0]-a) + " " + (coords[i][1]-b) + " ";
      }
      if (path) addPath(path, coords);
    }
  }
}
append(root + base_path, "edge-geometries.manifest.json");
append("public/regional/", "tracks.json");
writeFileSync("public/rail-overview.json", JSON.stringify({ version: dataset_version, scale, tiles: [...tiles.values()] }));
