import "./trains.css";
import { createDiagnostics, summarizeError } from "../app-shell/diagnostics.ts";
import { formatCurrency } from "../lib/formatters/currency.ts";
import { required } from "../lib/required.ts";
import { dataBaseUrl } from "../config/env.ts";
import { html } from "../ui/runtime/html.ts";
import { formatMinutes as duration } from "../engine/planner-core.ts";
import { configuredDataRoot } from "../data/dataset-location.ts";
import { renderBookingUrl } from "../data/itinerary.ts";
import { cents, compare, type Cents } from "./budget.ts";
import { DAY, iso, local, lastRide, type Ride, type RideOption } from "./timetable.ts";
import { isReply } from "./timetable-contracts.ts";
import { legPicker, link, select, stopTimetable, value, type Plan } from "./controls.ts";

const diagnostics = createDiagnostics("web/journey/trains");
const elapsed = (rides: RideOption) => Math.round((lastRide(rides).arrive - rides[0].depart) / 60000);
function overnight(rides: RideOption) {
  const last = lastRide(rides);
  return local(rides[0].depart, rides[0].from[3]).slice(0, 10) !== local(last.arrive, last.to[3]).slice(0, 10);
}
const agencies = (rides: Ride[]) => [...new Set(rides.map((r) => r.operator))].join(" + ");

function trainDetails(rides: Ride[]) {
  return rides.map(
    (r, i) =>
      html`<div class="jr-sight">
        ${i
          ? html`<small
              >Change here · ${duration(Math.round((r.depart - required(rides[i - 1], "previous train").arrive) / 60000))} between
              trains</small
            >`
          : null}
        <strong>${r.operator} ${r.train}</strong>
        <p>${local(r.depart, r.from[3])} · ${r.from[2]}<br />${local(r.arrive, r.to[3])} · ${r.to[2]}</p>
        ${r.fare ? html`<b>Published fare · ${r.fare}</b>` : null} ${link(r.url, "Operator")}
      </div>`
  );
}

export function schedule(p: Plan, body: HTMLElement) {
  const { trip, at, data } = p;
  const from = required(trip[at], "departure city"),
    to = required(trip[at + 1], "arrival city");
  const previous = data.rides[p.leg(at - 1)]?.at(-1);
  const days = p.ctx.store.getState().daysInCity?.[from] ?? 0;
  const arrival = previous ? local(previous.arrive, previous.to[3]) : "";
  const earliest = previous ? local(previous.arrive + 15 * 60000, previous.to[3]) : "";
  const after = arrival && days ? iso(Date.parse(arrival.slice(0, 10)) + days * DAY) : earliest.slice(0, 10);
  const firstTime = after === earliest.slice(0, 10) ? earliest.slice(-5) : "";
  // Increment the local calendar date rather than adding 24 hours to the clock across DST.
  const now = new Date();
  const today = Date.UTC(now.getFullYear(), now.getMonth(), now.getDate());
  const chosen = data.rides[p.leg(at)]?.[0];
  if (chosen) {
    const when = local(chosen.depart, chosen.from[3]);
    p.date = when.slice(0, 10);
    p.time = when.slice(-5);
  }
  if (p.date < after) {
    p.date = after;
    p.time = days ? "08:00" : firstTime;
  }
  if (p.date === after && p.time < firstTime) p.time = firstTime;

  function setDate(date: string) {
    reset();
    p.date = date;
    const time = required(body.querySelector<HTMLInputElement>('input[type="time"]'), "departure time");
    time.min = date === after ? firstTime : "";
    if (p.time && p.time < time.min) p.time = time.value = time.min;
    body.querySelectorAll<HTMLButtonElement>(".jr-days button").forEach(button => {
      button.setAttribute("aria-pressed", String(button.value === date));
    });
  }
  function find(e: Event) {
    e.preventDefault();
    stopTimetable(p);
    const results = required(body.querySelector<HTMLElement>(".jr-results"), "train results panel");
    results.textContent = "Checking timetables…";
    function unavailable(message: string) {
      results.textContent = message;
      const seen = new Set<string>();
      for (const id of [from, to]) {
        const country = id.startsWith("fr-cfc-") ? "Corsica" : p.ctx.graph.cityMap[id]?.country;
        const url = country && p.ctx.operatorTimetable?.(country);
        if (!url || seen.has(url)) continue;
        seen.add(url);
        const operator = link(url, "Check " + country + " timetable");
        if (operator) results.append(document.createElement("br"), operator);
      }
    }
    function startupError(error: unknown) {
      stopTimetable(p);
      diagnostics.warn("Could not start timetable search", { error: summarizeError(error) });
      unavailable("Search couldn’t start. Try again or check operator links in Tickets.");
    }
    let worker: Worker;
    try {
      worker = new Worker(new URL("../workers/journey.worker.ts", import.meta.url), { type: "module" });
      p.worker = worker;
    } catch (error) {
      startupError(error);
      return;
    }
    function fail() {
      if (p.worker !== worker) return;
      stopTimetable(p);
      unavailable("Timetable unavailable. Check your connection and try again, or open Tickets for operator links.");
    }
    worker.onerror = fail;
    worker.onmessageerror = fail;
    worker.onmessage = (event: MessageEvent<unknown>) => {
      if (p.worker !== worker) return;
      if (!isReply(event.data) || "error" in event.data) return fail();
      if ("progress" in event.data) {
        results.textContent = "Checking timetables · " + event.data.progress + " / " + event.data.total;
        return;
      }
      stopTimetable(p);
      const { options, covered, start, end } = event.data.result;
      if (p.date < start || p.date > end) {
        results.textContent = "Choose a date between " + start + " and " + end + ".";
        return;
      }
      if (!covered) {
        unavailable("This timetable doesn’t cover both stops. Check the operator links in Tickets.");
        return;
      }
      const possible = options.filter(
        (o) =>
          !previous ||
          (o[0].depart >= previous.arrive + 15 * 60000 &&
            local(o[0].depart, o[0].from[3]).slice(0, 10) >= after)
      );
      if (!possible.length) {
        unavailable(p.connections
          ? "No departures found. Try an earlier time or another date."
          : "No direct trains found. Try an earlier time or include one change.");
        return;
      }
      let order = "Arrival",
        operator = "Any",
        limit = 8;
      const list = document.createElement("div");
      function show() {
        const rows = possible.filter(
          (o) =>
            (operator === "Any" || agencies(o) === operator) && (order !== "Overnight" || overnight(o))
        );
        if (order === "Fastest") rows.sort((a, b) => elapsed(a) - elapsed(b));
        if (order === "Departure") rows.sort((a, b) => a[0].depart - b[0].depart);
        if (order === "Fewest changes") rows.sort((a, b) => a.length - b.length);
        list.replaceChildren(
          html`<p>${rows.length
            ? rows.length + (rows.length === 1 ? " option" : " options") + " · local station times"
            : "No departures match these filters. Change Show or Operator."}</p>
            ${rows.slice(0, limit).map((o) => {
              const first = o[0],
                last = lastRide(o);
              const cross = previous && previous.to[1] !== first.from[1];
              return html`<article>
                <div class="jr-row">
                  <strong
                    >${local(first.depart, first.from[3]).slice(-5)} →
                    ${local(last.arrive, last.to[3]).slice(-5)}${overnight(o)
                      ? " · overnight"
                      : ""}</strong
                  >
                  <b>${duration(elapsed(o))}</b> ${o.length === 1 ? "Direct" : "1 change"}
                </div>
                ${cross
                  ? html`<p class="warning">
                      Station change from ${previous.to[2]}. Check transfer time.
                    </p>`
                  : null}
                ${trainDetails(o)}
                <button
                  class="primary"
                  onclick=${() => {
                    data.rides[p.leg(at)] = o;
                    for (let i = at; i < trip.length - 1; i++) {
                      if (i > at) delete data.rides[p.leg(i)];
                      delete data.quotes[p.leg(i)];
                    }
                    p.save();
                    p.go("Route");
                  }}
                >
                  Choose train
                </button>
              </article>`;
            })}
            ${rows.length > limit
              ? html`<button
                  onclick=${() => {
                    limit += 8;
                    show();
                  }}
                >
                  More departures
                </button>`
              : null}`
        );
      }
      results.replaceChildren(
        html`<div class="jr-row">
          ${select(
            "Show",
            order,
            ["Arrival", "Departure", "Fastest", "Fewest changes", "Overnight"],
            (v) => {
              order = v;
              show();
            }
          )}
          ${select("Operator", operator, ["Any", ...new Set(possible.map(agencies))], (v) => {
            operator = v;
            show();
          })}
        </div>`,
        list
      );
      show();
    };
    try {
      worker.postMessage({
        base: new URL(
          "departures/" + encodeURIComponent(p.version) + "/",
          configuredDataRoot({ VITE_DATA_BASE_URL: dataBaseUrl }, location.origin)
        ).href,
        from,
        to,
        date: p.date,
        time: p.time,
        connections: p.connections
      });
    } catch (error) {
      if (p.worker === worker) startupError(error);
    }
  }
  function reset() {
    stopTimetable(p);
    body.querySelector(".jr-results")?.replaceChildren();
  }
  return html`<h3>Find a train</h3>
    ${legPicker(p, "Trains")}
    ${previous
      ? html`<p>Arrival at ${previous.to[2]} · ${arrival}<br />
          Earliest departure · ${after} ${firstTime}</p>`
      : null}
    <form class="jr-trains" onsubmit=${find}>
      <div class="jr-days" role="group" aria-label="Quick dates">
        ${["Today", "Tomorrow"].map((label, index) => {
          const date = iso(today + index * DAY);
          return html`<button type="button" value=${date} ?disabled=${date < after}
            aria-pressed=${String(date === p.date)}
            onclick=${() => {
              const input = required(body.querySelector<HTMLInputElement>('input[type="date"]'), "departure date");
              input.value = date;
              setDate(date);
            }}>${label}</button>`;
        })}
      </div>
      <div class="jr-row">
        <label
          >Departure date<input
            type="date"
            required
            min=${after || null}
            .value=${p.date}
            oninput=${(e: Event) => setDate(value(e))}
        /></label>
        <label
          >Depart at or after<input
            type="time"
            min=${p.date === after ? firstTime : null}
            required
            .value=${p.time}
            oninput=${(e: Event) => {
              reset();
              p.time = value(e);
            }}
        /></label>
      </div>
      <label class="jr-row"
        ><input
          type="checkbox"
          .checked=${p.connections}
          onchange=${() => {
            reset();
            p.connections = !p.connections;
          }}
        />Include one change at the same station</label
      >
      <button class="primary" type="submit">Search trains</button>
    </form>
    <p>Times are local to each station. Changes allow 15–180 minutes.
      Check availability and disruptions with the operator.</p>
    ${at < trip.length - 2
      ? html`<p>Choosing a train clears later trains and their ticket quotes.</p>`
      : null}
    <div class="jr-results" aria-live="polite"></div>`;
}

const currencies = [
  "EUR",
  "GBP",
  "CHF",
  "CZK",
  "DKK",
  "HUF",
  "NOK",
  "PLN",
  "RON",
  "SEK",
  "UAH",
  "RSD",
  "BAM",
  "MDL",
  "MKD",
  "TRY",
  "GEL",
  "AMD"
];
function amount(label: string, initial: string, change: (v: string) => void) {
  return html`<label
    >${label}<input
      type="number"
      min="0"
      max="99999999"
      step="0.01"
      placeholder="Unknown"
      .value=${initial}
      oninput=${(e: Event) => change(e.target instanceof HTMLInputElement && e.target.validity.valid ? value(e) : "")}
  /></label>`;
}
const money = (n: Cents, currency: string) =>
  formatCurrency(n / 100, currency);
export function tickets(p: Plan) {
  const { data, trip } = p;
  const quotes = trip
    .slice(1)
    .map((_, i) => (data.quotes[p.leg(i)] ??= { ticket: "", extra: "", currency: data.currency }));
  const totals = document.createElement("article");
  function sum() {
    const { sums, missing, difference, passTotal } = compare(quotes, data.pass, data.currency);
    totals.replaceChildren(
      html`<h3>${[...sums].map(([c, n]) => money(n, c)).join(" + ") || "No ticket quotes yet"}</h3>
        <p>
          ${missing
            ? missing + (missing === 1 ? " leg" : " legs") + " without a ticket quote"
            : "All legs priced"}
          · your quotes
        </p>
        ${difference === null
          ? "Enter the pass price and all leg amounts in one currency to compare. Enter 0 for no extras."
          : html`<b>Pass with extras · ${money(passTotal, data.currency)}</b>
              <p>
                ${difference === 0
                  ? "Same cost"
                  : (difference > 0 ? "Pass" : "Tickets") +
                    " cheaper by " +
                    money(cents(Math.abs(difference)), data.currency)}
              </p>`}`
    );
  }
  function update() {
    p.save();
    sum();
  }
  sum();
  return html`<h3>Tickets or rail pass?</h3>
    <p>
      Use operator quotes for your whole party. Include reservations and any uncovered trains in pass
      extras. Check pass eligibility first.
    </p>
    <div class="jr-row">
      ${amount("Pass price", data.pass, (v) => {
        data.pass = v;
        update();
      })}
      ${select("Currency", data.currency, currencies, (v) => {
        data.currency = v;
        update();
      })}
      ${link("https://www.interrail.com/en/plan-your-trip/reservations", "Interrail reservations")}
    </div>
    ${totals}
    ${quotes.map((q, i) => {
      const from = required(trip[i], "departure city"),
        to = required(trip[i + 1], "arrival city");
      const rides = data.rides[p.leg(i)];
      const links = new Map<string, string>();
      const index = p.ctx.itinerary();
      const hops = p.ctx.store.getState().segments[i]?.hops ?? [];
      for (const hop of hops)
        for (const op of index?.detailFor(hop.from, hop.to)?.operators ?? []) {
          const provider = op.booking_provider && index?.provider(op.booking_provider);
          if (provider)
            links.set(
              provider.name,
              renderBookingUrl(provider, { from: p.name(hop.from), to: p.name(hop.to) })
            );
        }
      const eurostar =
        rides?.some((r) => /eurostar/i.test(r.operator)) ||
        [...links.keys()].some((n) => /eurostar/i.test(n));
      return html`<article>
        <div class="jr-row">
          <strong>${p.name(from)} → ${p.name(to)}</strong
          ><button onclick=${() => p.go("Trains", i)}>Trains</button>
        </div>
        ${rides
          ? trainDetails(rides)
          : html`<p>Select a train for operator details and published fares where available.</p>`}
        ${eurostar
          ? link(
              "https://www.interrail.com/en/plan-your-trip/tips-and-tricks/trains-europe/high-speed-trains/eurostar",
              "Eurostar · pass reservation required"
            )
          : null}
        <div class="jr-row">${[...links].map(([name, url]) => link(url, name))}</div>
        <div class="jr-row">
          ${amount("Tickets", q.ticket, (v) => {
            q.ticket = v;
            update();
          })}
          ${amount("Pass extras", q.extra, (v) => {
            q.extra = v;
            update();
          })}
          ${select("Currency", q.currency, currencies, (v) => {
            q.currency = v;
            update();
          })}
        </div>
      </article>`;
    })}
    <p>
      Selections and quotes are stored on this device. Shared map links only include the trip and map
      settings.
    </p>`;
}
