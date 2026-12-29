import { formatCount } from "../lib/formatters/display.ts";
import { createDiagnostics, summarizeError } from "../app-shell/diagnostics.ts";
import { assertNever } from "../lib/lifecycle.ts";
import { createGuideState } from "./guide-state.ts";
import { required } from "../lib/required.ts";
import { parseSaved, type Saved } from "./saved.ts";
import { journeyStarters } from "./starters.ts";
import { cityInterest } from "./interest.ts";
import { html } from "../ui/runtime/html.ts";
import type { AppContext } from "../ui/runtime/context.ts";
import { formatMinutes as duration, haversine } from "../engine/planner-core.ts";
import { guide, network, optimize, score, sightScore, type Nearby, type Sight } from "./route.ts";
import seed from "./places.json";
import fallbackUrl from "./guide.json?url";
import { articleUrl, loadGuide } from "./catalog.ts";
import { resolveDataset } from "../data/runtime-data.ts";
import { type RideOption, lastRide, local, iso } from "./timetable.ts";
import { tabs, link, legPicker, select, stopTimetable, type Tab, type Plan } from "./controls.ts";
import { schedule, tickets } from "./travel.ts";
import "./panel.css";

const diagnostics = createDiagnostics("web/journey");
let fullGuide: Promise<Sight[]> | undefined;
const networks = new WeakMap<AppContext["graph"], ReturnType<typeof network>>();
const indexes = new WeakMap<AppContext["cities"], Map<string, Nearby[]>>();
async function catalogue() {
  const dataset = await resolveDataset().catch(error => {
    diagnostics.warn("Using packaged guide", { error: summarizeError(error) });
    return null;
  });
  const sources = [fallbackUrl];
  if (dataset?.pointer?.journey_guide === true)
    sources.push(new URL("journey-guide.json", dataset.basePath).href);
  return loadGuide(sources, seed);
}

const key = "aetrain.journey.v1";
let memory: Saved = { saved: [], rides: {}, quotes: {}, pass: "", currency: "EUR" };
function read() {
  try {
    const raw = localStorage.getItem(key);
    if (raw) memory = parseSaved(raw) ?? memory;
  } catch (error) {
    diagnostics.warn("Saved journey unavailable", { error: summarizeError(error) });
  }
  return memory;
}
export function mount(dialog: HTMLDialogElement, ctx: AppContext, version: string, focusId?: string, tool?: Tab) {
  const data = read(),
    saved = new Set(data.saved);
  const city = (id: string) => required(ctx.graph.cityMap[id], "trip city");
  const name = (id: string) => city(id).name;
  const trip = [...ctx.store.getState().trip];
  let sights: Sight[] = seed;
  let nearby = indexes.get(ctx.cities) ?? guide(trip.map(city), sights);
  const guideState = createGuideState();
  const shownByCity = new Map<string, number>();
  function enrich() {
    if (!trip.length || (tab !== "Places" && tab !== "Explore")) return;
    const complete = guideState.request();
    if (!complete) return;
    const pending = fullGuide ??= catalogue().catch((error: unknown) => {
      diagnostics.warn("Extended guide unavailable", { error: summarizeError(error) });
      return seed;
    });
    void pending.then((items) => {
      if (items === seed && fullGuide === pending) fullGuide = undefined;
      if (!dialog.open || !complete(items === seed ? "built-in" : "full")) return;
      sights = items;
      nearby = indexes.get(ctx.cities) ?? guide(ctx.cities, sights);
      if (items !== seed) indexes.set(ctx.cities, nearby);
      if (tab === "Places" || tab === "Explore") draw();
    }).catch(reportFailure);
  }
  function retryGuide() {
    if (!dialog.open || guideState.phase !== "fallback") return;
    enrich();
    body.focus({ preventScroll: true });
    draw();
  }
  function guideStatus() {
    const phase = guideState.phase;
    switch (phase) {
      case "idle":
      case "disposed":
        return null;
      case "loading":
        return html`<span role="status">Loading more sights…</span>`;
      case "fallback":
        return html`<span role="status">Extended guide unavailable. Showing built-in sights.</span>
          <button type="button" onclick=${retryGuide}>Retry guide</button>`;
      case "ready":
        return html`<span role="status">Ranked from ${formatCount(sights.length)} places in the guide.</span>`;
      default:
        return assertNever(phase);
    }
  }
  const closeToTrip = (id: string) => trip.some((stop) => haversine(city(stop), city(id)) < 10);
  function travel(a: string, b: string) {
    let distances = networks.get(ctx.graph);
    if (!distances) {
      distances = network(ctx.graph);
      networks.set(ctx.graph, distances);
    }
    return distances(a, b);
  }
  let tab: Tab = tool ?? (focusId ? "Places" : trip.length > 1 ? "Route" : "Explore"),
    hours = 4,
    direct = !!ctx.store.getState().directTimes,
    theme = "All",
    maxExtra = 60;
  let undo: string[] | undefined,
    limit = 10;
  const p: Plan = {
    ctx,
    version,
    data,
    trip,
    name,
    go,
    save,
    at: focusId ? Math.max(0, trip.indexOf(focusId)) : 0,
    connections: false,
    date: iso(Date.now() - new Date().getTimezoneOffset() * 60000),
    time: "08:00",
    leg: (i) =>
      [
        version,
        ...trip
          .slice(0, i + 2)
          .map((id, j) => (j <= i ? id + ":" + (ctx.store.getState().daysInCity?.[id] ?? 0) : id))
      ].join("|")
  };
  function save() {
    data.saved = [...saved];
    try {
      localStorage.setItem(key, JSON.stringify(data));
    } catch (error) {
      diagnostics.warn("Saving for this visit only", { error: summarizeError(error) });
      required(dialog.querySelector("output"), "journey status").textContent = "Saved for this visit only.";
    }
  }
  dialog.replaceChildren(
    html`<header>
        <h2>Plan journey</h2>
        <button aria-label="Close journey planner" onclick=${() => dialog.close()}>×</button>
      </header>
      <nav aria-label="Journey tools">
        ${tabs.map((t) => html`<button onclick=${() => go(t)}>${t}</button>`)}
      </nav>
      <output role="status"></output>
      <section tabindex="-1"></section>`
  );
  const body = required(dialog.querySelector("section"), "journey panel");
  function go(next: Tab, index = p.at) {
    stopTimetable(p);
    tab = next;
    if (guideState.phase === "idle") enrich();
    limit = 10;
    p.at = Math.max(0, Math.min(index, trip.length - 2));
    dialog
      .querySelectorAll("nav button")
      .forEach((el, i) => el.setAttribute("aria-pressed", String(tabs[i] === tab)));
    draw();
    body.scrollTop = 0;
    body.focus({ preventScroll: true });
  }
  function draw() {
    const expanded = new Set(
      Array.from(body.querySelectorAll("details[open] > summary"), (el) => el.textContent)
    );
    const focus = document.activeElement;
    const elements = "button,select,input,summary";
    const index = Array.from(body.querySelectorAll(elements)).findIndex((el) => el === focus);
    const scroll = body.scrollTop;
    const view =
      tab === "Explore"
        ? explore()
        : tab === "Places"
          ? places()
          : trip.length < 2
            ? needTrip()
            : tab === "Route"
              ? route()
              : tab === "Trains"
                ? schedule(p, body)
                : tickets(p);
    body.replaceChildren(view);
    body.querySelectorAll("details").forEach((el) => {
      if (expanded.has(el.querySelector("summary")?.textContent ?? "")) el.open = true;
    });
    body.scrollTop = scroll;
    if (index >= 0) body.querySelectorAll<HTMLElement>(elements)[index]?.focus({ preventScroll: true });
  }
  function search() {
    dialog.close();
    ctx.search.requestInsertAt(trip.length);
  }
  let pendingOrder: string[] | undefined;
  function active() {
    return guideState.phase !== "disposed" && dialog.open && body.parentElement === dialog;
  }
  function reportFailure(error: unknown) {
    diagnostics.error("Journey operation failed", { error: summarizeError(error) });
    const output = dialog.querySelector("output");
    if (active() && output) output.textContent = "Couldn’t update your journey. Please try again.";
  }
  async function edit(order: string[], mutate: () => Promise<boolean>, onSuccess: () => void) {
    if (pendingOrder || !active()) return;
    // The store publishes the proposed order before the promise resolves.
    pendingOrder = order;
    try {
      if (await mutate() && active()) onSuccess();
    } catch (error) {
      reportFailure(error);
    } finally {
      pendingOrder = undefined;
    }
  }
  function insert(id: string, at = trip.length) {
    const order = [...trip];
    order.splice(at, 0, id);
    return edit(order, () => ctx.store.insertStop(at, id), () => {
      dialog.close();
      ctx.fitTrip?.();
    });
  }
  function start(ids: string[]) {
    return edit(ids, () => ctx.store.startTrip(ids), () => {
      trip.push(...ids);
      ctx.fitTrip?.();
      go(tab, 0);
    });
  }
  function needTrip() {
    const { cities, pairs } = journeyStarters(ctx.cities);
    const first = trip[0];
    const trains = tab === "Trains";
    const places = tab === "Places";
    return html`<h3>${trip.length ? "Choose a destination" : trains ? "Find a train" : places ? "Explore a city" : "Where will you start?"}</h3>
      <p>${first !== undefined
          ? "Explore train journeys from " + name(first) + ", or search the map for your next stop."
          : places ? "Add a stop to see nearby sights and detours."
          : trains ? "Add a departure and destination to check train times."
          : "Pick a city to see how far you can travel by rail."}</p>
      <div class="jr-row">
        <button class="primary" onclick=${search}>Search cities</button>
        ${trip.length
          ? html`<button onclick=${() => go("Explore")}>Explore nearby</button>`
          : trains
            ? pairs.map(pair => html`<button onclick=${() => start(pair.map(c => c.id))}>
                ${pair.map(c => c.name).join(" → ")}
              </button>`)
            : cities.map(c => html`<button onclick=${() => start([c.id])}>${c.name}</button>`)}
      </div>`;
  }
  function explore() {
    const origin = trip.at(-1);
    if (origin === undefined) return needTrip();
    const times = ctx.store.getState().distFromLast;
    const nonStop = new Map<string, number>();
    for (const e of ctx.graph.edges)
      if (e.from === origin && e.direct)
        nonStop.set(e.to, Math.min(nonStop.get(e.to) ?? Infinity, e.minutes));
    const rows = Object.entries(times)
      .map(([id, t]) => ({ id, t: direct ? (nonStop.get(id) ?? Infinity) : t }))
      .filter((x) => x.t > 0 && x.t <= hours * 60 && !trip.includes(x.id))
      .sort((a, b) => (nearby.get(b.id)?.length ?? 0) - (nearby.get(a.id)?.length ?? 0) || a.t - b.t);
    const unique = new Set(trip.flatMap((id) => nearby.get(id)?.map((s) => s.qid) ?? []));
    const curated = rows.filter(({ id }) => {
      const list = nearby.get(id) ?? [];
      if (!list.length) return true;
      if (list.every((s) => unique.has(s.qid))) return false;
      for (const s of list) unique.add(s.qid);
      return true;
    });
    return html`<h3>From ${name(origin)}</h3>
      <div class="jr-row">
        ${[2, 4, 6, 8].map(
          (n) =>
            html`<button
              aria-pressed=${String(n === hours)}
              onclick=${() => {
                hours = n;
                limit = 10;
                draw();
              }}
            >
              ${n}h
            </button>`
        )}
        <button
          aria-pressed=${String(direct)}
          onclick=${() => {
            direct = !direct;
            draw();
          }}
        >
          Direct only
        </button>
      </div>
      <p>
        ${formatCount(rows.length)} destinations within ${hours}h · estimated rail time.
        ${direct
          ? "Only routes marked direct in the map data."
          : "Check the timetable for transfers and waiting time."}
      </p>
      <div class="jr-row">
        <button
          class="primary"
          onclick=${() => {
            ctx.store.setDirectTimes(direct ? Object.fromEntries(nonStop) : undefined);
            ctx.store.setLegRange({ min: 0, max: hours * 60 });
            dialog.close();
          }}
        >
          Show on map</button
        ><button onclick=${search}>Search cities</button>
      </div>
      ${guideState.phase === "fallback" || guideState.phase === "loading" ? html`<p>${guideStatus()}</p>` : null}
      ${curated.slice(0, limit).map(
        ({ id, t }) =>
          html`<article>
            <div class="jr-row">
              <strong>${name(id)}</strong><small>${city(id).country}</small><b>${duration(t)}</b
              ><button onclick=${() => insert(id)}>+ Add</button>
            </div>
            ${(nearby.get(id) ?? [])
              .slice(0, 2)
              .map((s) => s.title)
              .join(" · ")}
          </article>`
      )}
      ${more(curated.length)}`;
  }
  function more(count: number) {
    return count > limit
      ? html`<button
          onclick=${() => {
            limit += 15;
            draw();
          }}
        >
          Show more
        </button>`
      : null;
  }
  function apply(order: string[], previous?: string[]) {
    return edit(order, () => ctx.store.applyOrder(order), () => {
      trip.splice(0, trip.length, ...order);
      undo = previous;
      ctx.fitTrip?.();
      go("Route", 0);
    });
  }
  function route() {
    const best = optimize(trip, travel);
    const state = ctx.store.getState();
    const planned = trip.slice(1).map((_, i) => data.rides[p.leg(i)]);
    const count = planned.filter(Boolean).length;
    const departure = planned[0]?.[0].depart;
    const arrival = planned.at(-1)?.at(-1)?.arrive;
    const previousOrder = undo;
    return html`<h3>${trip.length} stops</h3>
      <p>
        ${count} of ${planned.length} legs
        scheduled${count === planned.length && departure !== undefined && arrival !== undefined
          ? " · " +
            duration(Math.round((arrival - departure) / 60000)) +
            " including stays"
          : ""}
      </p>
      ${count < planned.length
        ? html`<button
            class="primary"
            onclick=${() =>
              go(
                "Trains",
                planned.findIndex((r) => !r)
              )}
          >
            Plan next leg
          </button>`
        : null}
      ${best
        ? html`<article>
            <b>Save about ${duration(best.saving)} by rail</b>
            <p>${best.order.map(name).join(" → ")}</p>
            <button class="primary" onclick=${() => apply(best.order, [...trip])}>
              Apply faster order
            </button>
          </article>`
        : null}
      ${previousOrder ? html`<button onclick=${() => apply(previousOrder)}>Undo reordering</button>` : null}
      <p>
        ${trip.length < 4
          ? "Add two intermediate stops to compare stop orders."
          : trip.length > 12
            ? "Automatic ordering supports up to 12 stops."
            : best
              ? "First and last stops stay fixed."
              : "No shorter order found with these endpoints."}
        Times exclude waiting. Changing stops can change your train choices.
      </p>
      ${trip.slice(1).map((id, i) => {
        const segment = state.segments[i],
          rides = data.rides[p.leg(i)];
        return html`<article>
          <div class="jr-row">
            <strong>${name(required(trip[i], "departure city"))} → ${name(id)}</strong
            ><b
              >${rides
                ? duration(Math.round((lastRide(rides).arrive - rides[0].depart) / 60000))
                : segment
                  ? "≈ " + duration(segment.time)
                  : "No route"}</b
            >
          </div>
          ${rides ? summary(rides) : null}
          <div class="jr-row">
            <button onclick=${() => go("Trains", i)}>${rides ? "Change train" : "Find trains"}</button>
            <button onclick=${() => go("Places", i)}>Find detours</button>
            <button
              onclick=${() => {
                dialog.close();
                ctx.search.requestInsertAt(i + 1);
              }}
            >
              Insert stop
            </button>
          </div>
        </article>`;
      })}<button onclick=${search}>+ Add destination</button>`;
  }
  function summary(rides: RideOption) {
    const a = rides[0],
      b = lastRide(rides);
    return html`<p>
      ${local(a.depart, a.from[3])} → ${local(b.arrive, b.to[3])} ·
      ${rides.map((r) => r.operator + " " + r.train).join(" / ")}
    </p>`;
  }
  function ranked(list: Nearby[], id: string) {
    const ordered = [...list].sort(
      (a, b) => sightScore(b, theme, saved).total - sightScore(a, theme, saved).total || a.km - b.km
    );
    const shown = shownByCity.get(id) ?? 3;
    const remaining = ordered.length - shown;
    return html`${ordered.slice(0, shown).map(sight)}
    ${ordered.length > 3
      ? html`<button
          onclick=${() => {
            if (remaining <= 0) shownByCity.delete(id);
            else shownByCity.set(id, shown + 10);
            draw();
          }}
        >
          ${remaining <= 0 ? "Show fewer" : "Show " + Math.min(10, remaining) + " more"}
        </button>`
      : null}`;
  }
  function sight(s: Nearby) {
    const fit = sightScore(s, theme, saved);
    const article = articleUrl(s);
    return html`<div class="jr-sight">
      <div class="jr-row">
        <strong>${s.title}</strong>
        <button
          aria-pressed=${String(saved.has(s.qid))}
          onclick=${() => {
            if (saved.has(s.qid)) saved.delete(s.qid);
            else saved.add(s.qid);
            save();
            draw();
          }}
        >
          ${saved.has(s.qid) ? "Saved" : "Save"}
        </button>
      </div>
      <small>${s.kind ?? s.theme} · ${s.km.toFixed(1)} km from city marker</small>
      <details>
        <summary>
          Sight fit · ${fit.total}/100 ·
          ${s.sitelinks !== undefined
            ? s.sitelinks + " Wikimedia links"
            : s.editions + " Wikipedia editions"}
        </summary>
        Wikimedia coverage ${fit.coverage}/30 · Proximity ${fit.distance}/30 · Selected interest
        ${fit.interest}/20 · Saved ${fit.bookmark}/20
      </details>
      <div class="jr-row">
        ${article ? link(article, "Wikipedia") : null}${link(
          "https://www.wikidata.org/wiki/" + s.qid,
          "Wikidata"
        )}
        ${s.commons
          ? link("https://commons.wikimedia.org/wiki/" + encodeURIComponent(s.commons), "Commons")
          : s.image
            ? link("https://commons.wikimedia.org/wiki/File:" + encodeURIComponent(s.image), "Commons")
            : link(
                "https://commons.wikimedia.org/wiki/Special:MediaSearch?type=image&search=depicts%3A" +
                  s.qid,
                "Search Commons"
              )}
      </div>
    </div>`;
  }
  function places() {
    const a = trip[p.at];
    if (a === undefined) return needTrip();
    const b = trip[p.at + 1];
    const loaded = guideState.phase === "ready" || guideState.phase === "fallback";
    const base = b && loaded ? travel(a, b) : 0;
    const seen = new Set<string>();
    const first = focusId && trip.includes(focusId) ? focusId : a;
    const current = [...new Set([first, ...trip])].map((id) => {
      const list = (nearby.get(id) ?? []).filter(s => theme === "All" || s.theme === theme);
      list.forEach(s => seen.add(s.qid));
      const row = city(id).wiki;
      const parts = row && cityInterest(row);
      const search = encodeURIComponent(name(id).split(" (")[0] + " " + city(id).country);
      return html`<details ?open=${id === first}>
        <summary>${name(id)} · ${list.length} nearby</summary>
        <div class="jr-row">
          ${link("https://en.wikivoyage.org/wiki/Special:Search?search=" + search, "Wikivoyage")}
          ${row?.[0] ? link("https://www.wikidata.org/wiki/Q" + row[0], "City on Wikidata") : null}
        </div>
        ${row && parts ? html`<details>
          <summary>Wikimedia interest · ${parts.total}/10</summary>
          <p>City coverage (${row[1]} links) ${parts.coverage}/3 · Sights within 6 km (${row[2]}) ${parts.choice}/3 ·
          Themes (${row[3]}) ${parts.variety}/2 · Landmark with 20+ links ${parts.landmark}/1 ·
          Sight within 2 km ${parts.proximity}/1</p>
          <small>Based on Wikimedia coverage, which varies by region. Distances are straight from the city marker.</small>
        </details>` : row === null ? html`<p>Not enough Wikimedia data to score this stop.</p>` : null}
        ${list.length ? ranked(list, id) : html`<p>${loaded ? "No matching sights within 6 km in this guide." : "Loading sights…"}</p>`}
      </details>`;
    });
    const candidates = (loaded ? [...nearby] : [])
      .flatMap(([id, list]) => {
        const extra = Math.max(0, travel(a, id) + (b ? travel(b, id) : 0) - base);
        if (!Number.isFinite(extra) || extra > maxExtra || closeToTrip(id)) return [];
        const relevant = list.filter((s) => !seen.has(s.qid) && (theme === "All" || s.theme === theme));
        if (!relevant.length) return [];
        const points = score(relevant, extra, theme === "All" ? "" : theme, saved);
        return [{ id, relevant, extra, points }];
      })
      .sort((x, y) => y.points.total - x.points.total || x.extra - y.extra);
    const unique = candidates
      .filter((c) => {
        c.relevant = c.relevant.filter((s) => !seen.has(s.qid));
        c.points = score(c.relevant, c.extra, theme === "All" ? "" : theme, saved);
        c.relevant.forEach((s) => seen.add(s.qid));
        return !!c.relevant.length;
      })
      .sort((x, y) => y.points.total - x.points.total || x.extra - y.extra);
    const alternatives =
      !loaded || unique.length || theme !== "All"
        ? []
        : ctx.cities
            .flatMap((c) => {
              if (closeToTrip(c.id)) return [];
              const extra = travel(a, c.id) + (b ? travel(b, c.id) : 0) - base;
              return Number.isFinite(extra) && extra <= maxExtra
                ? [{ city: c, extra: Math.max(0, extra) }]
                : [];
            })
            .sort(
              (x, y) =>
                x.extra - y.extra || y.city.pop - x.city.pop || x.city.id.localeCompare(y.city.id)
            )
            .slice(0, 5);
    return html`<h3>Along the way</h3>
      ${saved.size
        ? html`<details>
            <summary>Saved sights · ${saved.size}</summary>
            ${sights
              .filter((s) => saved.has(s.qid))
              .map(
                (s) =>
                  html`<p>
                    ${link(articleUrl(s) ?? "https://www.wikidata.org/wiki/" + s.qid, s.title)}
                    <button
                      onclick=${() => {
                        saved.delete(s.qid);
                        save();
                        draw();
                      }}
                    >
                      Remove
                    </button>
                  </p>`
              )}
          </details>`
        : null}
      <div class="jr-row">
        ${select("Interest", theme, ["All", ...new Set(sights.map((s) => s.theme))], (v) => {
          theme = v;
          draw();
        })}
        ${select(
          b ? "Extra rail time" : "Travel time",
          duration(maxExtra),
          [30, 60, 120, 240, 480].map(duration),
          (v) => {
            const minutes = [30, 60, 120, 240, 480].find((n) => duration(n) === v);
            if (minutes === undefined) return;
            maxExtra = minutes;
            draw();
          }
        )}
      </div>
      ${current}
      <h3>${b ? "Detours" : "Next stops"}</h3>
      ${legPicker(p)}
      <p>
        ${guideStatus()}
        Stops within 10 km of your cities are excluded. Includes estimated rail time only. Allow extra
        time for the visit and connections.
      </p>
      ${unique.length
        ? unique.slice(0, limit).map(
            ({ id, relevant, extra, points: r }) =>
              html`<article>
                <div class="jr-row">
                  <strong>${name(id)}</strong><b>${b ? "+" : ""}${duration(extra)}</b
                  ><button onclick=${() => insert(id, p.at + 1)}>+ Add stop</button>
                </div>
                <details>
                  <summary>Trip fit · ${r.total}/100</summary>
                  Choice ${r.choice}/25 · Variety ${r.variety}/20 ·
                  ${theme === "All" ? "Wikimedia coverage" : "Interest"} ${r.match}/20 · Proximity
                  ${r.proximity}/10 · Rail time ${r.time}/15 · Saved ${r.favourite}/10
                </details>
                ${ranked(relevant, id)}
              </article>`
          )
        : alternatives.length
          ? html`<p>No listed sights within this budget. These rail stops add the least travel time.</p>
              ${alternatives.map(
                ({ city, extra }) =>
                  html`<article class="jr-row">
                    <strong>${city.name}</strong><b>${b ? "+" : ""}${duration(extra)}</b
                    ><button onclick=${() => insert(city.id, p.at + 1)}>+ Add stop</button>
                  </article>`
              )}`
          : html`<p>Try a longer time limit or a different interest.</p>`}${more(unique.length)}
      <p>
        Coordinates and identifiers from Wikipedia and Wikidata. Check access and opening times before
        visiting. Distances are approximate. Saved sights influence the next ranking on this device.
      </p>`;
  }
  go(tab);
  // A shared URL or browser history can replace the trip while this modal is open.
  const unsubscribe = ctx.store.subscribe((state) => {
    if (!active()) return;
    const matches = (order: string[]) =>
      order.length === state.trip.length && order.every((id, i) => state.trip[i] === id);
    // Both the proposed order and a rollback to the original trip belong to this edit.
    if (!matches(trip) && !(pendingOrder && matches(pendingOrder))) dialog.close();
  });
  return () => {
    if (guideState.phase === "disposed") return;
    guideState.dispose();
    unsubscribe();
    stopTimetable(p);
    dialog.replaceChildren();
  };
}
