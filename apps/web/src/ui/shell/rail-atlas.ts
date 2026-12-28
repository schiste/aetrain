import { createDiagnostics, summarizeError } from "../../app-shell/diagnostics.ts";
import { signal as createSignal } from "../runtime/signal.ts";
import { normalizeForCoverage } from "../runtime/coverage.ts";
import type { MappedStation } from "../runtime/context.ts";
import { mercatorProject } from "../../map/camera-model.ts";
import manifest from "./atlas-index.json";
import { countryLabel } from "../../data/country-label.ts";
import type { CanvasMapSurface } from "../../map/surface-types.ts";
import { loadAtlasPath, loadAtlasStations, loadAtlasTiles } from "../../data/atlas-loader.ts";
import { atlasIndex, type Box, type Tile } from "../../data/map-assets.ts";

const diagnostics = createDiagnostics("web/atlas");
const operators: Record<string, string> = {
  GB: "https://www.nationalrail.co.uk/",
  IE: "https://www.irishrail.ie/",
  BA: "https://www.zfbh.ba/en/time-table/",
  MD: "https://www.railway.md/",
  MK: "https://mzt.mk/",
  GE: "https://www.railway.ge/en/traffic-general-schedule/",
  AM: "https://pass.railway.am/",
  AZ: "https://ticket.ady.az/",
  LI: "https://www.oebb.at/",
  MC: "https://www.ter.sncf.com/sud-provence-alpes-cote-d-azur",
  XK: "https://www.trainkos.com/orari/",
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
  const index = atlasIndex(manifest);
  const regions = Object.entries(index.regions);
  const codes = new Map(regions.map(([code]) => [code === "FR-COR" ? "Corsica" : countryLabel(code), code]));
  const cache = new Map<string, Promise<Tile[]>>();
  const details = new Map<string, Promise<string>>();
  const controller = new AbortController();
  const { signal } = controller;
  // Refresh after every await, including JSON decoding and detail requests.
  const stopped = () => signal.aborted;
  const stations = createSignal<(MappedStation & { key: string })[] | null>(null);
  let loading = false;
  let selected: MappedStation | undefined;
  function report(layer: string, error: unknown) {
    if (!stopped()) diagnostics.warn("Atlas layer unavailable", { layer, error: summarizeError(error) });
  }
  function refresh() {
    void update().catch(error => report("viewport", error));
  }
  function loadStations() {
    if (loading || stations.peek()) return;
    loading = true;
    void loadAtlasStations(signal)
      .then((data) => {
        if (stopped()) return;
        const names = Object.entries(data).flatMap(([code, rows]) => {
          const country = code === "FR-COR" ? "Corsica" : countryLabel(code);
          return rows.map(([name, lon, lat]) => ({
            name,
            country,
            lon,
            lat,
            key: normalizeForCoverage(name)
          }));
        });
        if (!stopped()) {
          stations.set(names);
          lastKey = "";
          refresh();
        }
      })
      .catch(error => report("stations", error))
      .finally(() => {
        loading = false;
      });
  }
  let generation = 0;
  let lastKey = "";
  let enabled = true;
  function load<T>(
    store: Map<string, Promise<T>>,
    key: string,
    read: (key: string, signal: AbortSignal) => Promise<T>
  ) {
    const cached = store.get(key);
    if (cached) return cached;
    const task = read(key, signal).catch((error) => {
      store.delete(key);
      throw error;
    });
    store.set(key, task);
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
          .map(([code]) => load(cache, code, loadAtlasTiles).catch(error => {
            report("tiles", error);
            return [];
          }))
      )
    )
      .flat()
      .filter(visible);
    if (stopped() || id !== generation) return;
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
        detailed ? load(details, tile[4], loadAtlasPath).catch(error => {
          report("detail", error);
          return tile[5];
        }) : tile[5]
      )
    );
    if (stopped() || id !== generation) return;
    while (details.size > 24) {
      const oldest = details.keys().next();
      if (oldest.done) break;
      details.delete(oldest.value);
    }
    lastKey = key;
    map.setInfrastructure({
      path: new Path2D(paths.join("")),
      scale: index.scale,
      stations: markers.map((s) => ({
        name: s.name,
        world: mercatorProject(s.lon, s.lat),
        selected: s === selected,
        select: () => inspect(s)
      }))
    });
  }
  const card = document.createElement("section");
  card.className = "station-card";
  card.hidden = true;
  card.setAttribute("aria-label", "Mapped station");
  card.setAttribute("aria-live", "polite");
  const title = document.createElement("strong");
  const note = document.createElement("span");
  note.textContent = "Railway station · service unconfirmed";
  const link = document.createElement("a");
  link.textContent = "Operator timetable ↗";
  link.target = "_blank";
  link.rel = "noopener noreferrer";
  const close = document.createElement("button");
  close.type = "button";
  close.setAttribute("aria-label", "Close station");
  close.textContent = "×";
  close.onclick = () => inspect();
  card.append(title, note, link, close);
  host.append(card);
  function inspect(station?: MappedStation) {
    selected = station;
    card.hidden = !station;
    if (station) {
      title.textContent = station.name + " · " + station.country;
      const href = operators[codes.get(station.country) ?? ""];
      link.hidden = !href;
      if (href) link.href = href;
    }
    lastKey = "";
    refresh();
  }
  host.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && selected) inspect();
  }, { signal });
  const toggle = document.createElement("button");
  toggle.className = "rail-toggle";
  toggle.type = "button";
  function setEnabled(value: boolean) {
    enabled = value;
    toggle.textContent = enabled ? "All railways · check service" : "Show all railway tracks";
    toggle.setAttribute("aria-pressed", String(value));
    if (!enabled) {
      inspect();
      map.setInfrastructure(null);
      lastKey = "";
    }
    refresh();
  }
  toggle.onclick = () => setEnabled(!enabled);
  host.querySelector("#map-legend")?.replaceChildren(toggle);
  const unsubscribe = map.subscribeViewChange(refresh);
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
      inspect(station);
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
      const code = codes.get(country);
      const region = code && index.regions[code];
      if (!region) return;
      const [west, south, east, north] = region;
      map.fitBounds({ west, south, east, north }, { animate: false });
      setEnabled(true);
    },
    dispose() {
      card.remove();
      controller.abort();
      unsubscribe();
    }
  };
}
