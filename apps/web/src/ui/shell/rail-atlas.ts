import { signal as createSignal } from "../runtime/signal.ts";
import { normalizeForCoverage } from "../runtime/coverage.ts";
import type { MappedStation } from "../runtime/context.ts";
import { mercatorProject } from "../../map/camera-model.ts";
import manifest from "./atlas-index.json";
import { countryLabel } from "../../data/country-label.ts";
import type { CanvasMapSurface } from "../../map/surface-types.ts";

type Box = [number, number, number, number];
type Tile = [...Box, string, string];
type Atlas = { scale: number; regions: Record<string, Box> };

const root = "/rail-atlas/";
const operators: Record<string, string> = {
  GB: "https://www.nationalrail.co.uk/",
  IT: "https://www.trenitalia.com/",
  "FR-COR": "https://cf-corse.corsica/horaires/",
  DK: "https://www.rejseplanen.dk/",
  SE: "https://www.sj.se/",
  EE: "https://elron.ee/",
  LV: "https://www.vivi.lv/",
  LT: "https://ltglink.lt/",
  PL: "https://portalpasazera.pl/",
  CZ: "https://www.cd.cz/",
  HU: "https://www.mavcsoport.hu/",
  SK: "https://www.zssk.sk/",
  SI: "https://potniski.sz.si/",
  HR: "https://www.hzpp.hr/",
  RO: "https://mersultrenurilor.infofer.ro/",
  BG: "https://www.bdz.bg/",
  GR: "https://www.hellenictrain.gr/",
  PT: "https://www.cp.pt/",
  UA: "https://booking.uz.gov.ua/",
  RS: "https://srbijavoz.rs/",
  ME: "https://zpcg.me/"
};

export function railAtlas(host: HTMLElement, map: CanvasMapSurface) {
  const index = manifest as unknown as Atlas;
  const regions = Object.entries(index.regions);
  const codes = new Map(regions.map(([code]) => [code === "FR-COR" ? "Corsica" : countryLabel(code), code]));
  const cache = new Map<string, Promise<Tile[]>>();
  const details = new Map<string, Promise<string>>();
  const controller = new AbortController();
  const { signal } = controller;
  const stations = createSignal<(MappedStation & { key: string })[] | null>(null);
  let loading = false;
  let selected: MappedStation | undefined;
  function loadStations() {
    if (loading || stations.peek()) return;
    loading = true;
    void fetch(root + "stations.json", { signal })
      .then(async (response) => {
        if (!response.ok || signal.aborted) return;
        const data: Record<string, [string, number, number][]> = await response.json();
        const names = Object.entries(data).flatMap(([code, rows]) => {
          const country = countryLabel(code);
          return rows.map(([name, lon, lat]) => ({
            name,
            country,
            lon,
            lat,
            key: normalizeForCoverage(name)
          }));
        });
        if (!signal.aborted) {
          stations.set(names);
          lastKey = "";
          void update();
        }
      })
      .catch(() => undefined)
      .finally(() => {
        loading = false;
      });
  }
  let generation = 0;
  let lastKey = "";
  let enabled = true;
  function load<T>(store: Map<string, Promise<T>>, file: string, read: (response: Response) => Promise<T>) {
    const cached = store.get(file);
    if (cached) return cached;
    const task = fetch(root + file, { signal })
      .then((response) => {
        if (!response.ok) throw new Error(file);
        return read(response);
      })
      .catch((error) => {
        store.delete(file);
        throw error;
      });
    store.set(file, task);
    return task;
  }
  async function update() {
    const id = ++generation;
    if (!enabled) return;
    const { west, south, east, north } = map.getViewportBounds();
    const visible = ([w, s, e, n]: Box | Tile) => e >= west && w <= east && n >= south && s <= north;
    const zoom = map.getViewState().zoom;
    if (zoom >= 9) loadStations();
    const tiles = (
      await Promise.all(
        regions
          .filter(([, box]) => visible(box))
          .map(([code]) =>
            load(cache, code + ".json", async (response) => (await response.json()).tiles as Tile[]).catch(
              () => []
            )
          )
      )
    )
      .flat()
      .filter(visible);
    if (signal.aborted || id !== generation) return;
    const detailed = zoom >= 8 && tiles.length <= 16;
    const markers =
      zoom >= 9
        ? (stations
            .peek()
            ?.filter((s) => s.lon >= west && s.lon <= east && s.lat >= south && s.lat <= north) ?? [])
        : [];
    const key =
      markers.map((s) => s.lon + "/" + s.lat).join() + String(detailed) + tiles.map((tile) => tile[4]).join();
    if (key === lastKey) return;
    const paths = await Promise.all(
      tiles.map((tile) =>
        detailed ? load(details, tile[4], (response) => response.text()).catch(() => tile[5]) : tile[5]
      )
    );
    if (signal.aborted || id !== generation) return;
    while (details.size > 24) details.delete(details.keys().next().value!);
    lastKey = key;
    map.setInfrastructure({
      path: new Path2D(paths.join("")),
      scale: index.scale,
      stations: markers.map((s) => ({
        name: s.name,
        world: mercatorProject(s.lon, s.lat),
        selected: s === selected
      }))
    });
  }
  const toggle = document.createElement("button");
  toggle.className = "rail-toggle";
  toggle.type = "button";
  function setEnabled(value: boolean) {
    enabled = value;
    toggle.textContent = enabled ? "Teal tracks · service unconfirmed" : "Show all railway tracks";
    toggle.setAttribute("aria-pressed", String(value));
    if (!enabled) {
      map.setInfrastructure(null);
      lastKey = "";
    }
    void update();
  }
  toggle.onclick = () => setEnabled(!enabled);
  host.querySelector("#map-legend")?.replaceChildren(toggle);
  const unsubscribe = map.subscribeViewChange(() => void update());
  setEnabled(true);
  return {
    search(query: string, country?: string) {
      if (query.length < 3) return [];
      loadStations();
      const key = normalizeForCoverage(query);
      const local: Record<string, string> = {
        rome: "roma",
        venice: "venezia",
        florence: "firenze",
        naples: "napoli",
        turin: "torino",
        genoa: "genova",
        copenhagen: "kobenhavn",
        lisbon: "lisboa"
      };
      const prefix = local[key] ?? key;
      return (stations() ?? [])
        .filter((s) => (!country || s.country === country) && s.key.startsWith(prefix))
        .sort(
          (a, b) =>
            Number(b.key === prefix) - Number(a.key === prefix) ||
            Number(/termini|centrale|central|waverley|piccadilly/.test(b.key)) -
              Number(/termini|centrale|central|waverley|piccadilly/.test(a.key))
        )
        .slice(0, 4);
    },
    locate(station: MappedStation) {
      selected = station;
      lastKey = "";
      const { lon, lat } = station;
      map.fitBounds(
        { west: lon - 0.01, east: lon + 0.01, north: lat + 0.01, south: lat - 0.01 },
        { animate: false, maxZoom: 12 }
      );
      setEnabled(true);
    },
    has: (country: string) => codes.has(country),
    timetable: (country: string) => operators[codes.get(country) ?? ""],
    show(country: string) {
      const [west, south, east, north] = index.regions[codes.get(country)!]!;
      map.fitBounds({ west, south, east, north }, { animate: false });
      setEnabled(true);
    },
    dispose() {
      controller.abort();
      unsubscribe();
    }
  };
}
