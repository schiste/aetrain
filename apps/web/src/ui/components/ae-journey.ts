import { createDiagnostics, summarizeError } from "../../app-shell/diagnostics.ts";
import { required } from "../../lib/required.ts";
import { defineComponent } from "../runtime/component.ts";
import { tryUseAppContext } from "../runtime/context.ts";
import { effect } from "../runtime/signal.ts";
import { formatLeg } from "../runtime/format.ts";
import { html } from "../runtime/html.ts";
import "../../journey/launch.css";

defineComponent("ae-journey", (host) => {
  const stop = effect(() => {
    const ctx = tryUseAppContext();
    const state = ctx?.state();
    const clear = host.querySelector<HTMLElement>(".jr-direct");
    if (clear) clear.hidden = !state?.directTimes;
    const tools = host.querySelector<HTMLElement>(".time-tools");
    if (!tools || !state || !ctx) return;
    const city = ctx.graph.cityMap[state.trip.at(-1) ?? ""];
    tools.hidden = !city;
    if (!city) return;
    const toggle = required(tools.querySelector("button"), "travel time toggle");
    const label = "Travel time from " + city.name;
    const caption = required(toggle.querySelector("span"), "travel time caption");
    if (caption.textContent !== label) {
      caption.textContent = label;
      toggle.title = "Show estimated travel times from " + city.name + " on the map";
    }
    toggle.setAttribute("aria-pressed", String(state.showTravelTimes !== false));
    const select = required(tools.querySelector("select"), "travel time filter");
    const { legMin, legMax, legDynMax } = state;
    const key = [legMin, legMax, legDynMax].join(":");
    if (select.dataset.range === key) return;
    select.dataset.range = key;
    const limits = [30, 60, 120, 180, 240, 360, 480].filter(m => m < legDynMax);
    const all = !legMin && legMax === legDynMax;
    const custom = !all && (legMin > 0 || !limits.includes(legMax));
    select.replaceChildren(new Option("Any time", "all"),
      ...limits.map(m => new Option("≤ " + formatLeg(m), String(m))));
    if (custom) select.add(new Option(formatLeg(legMin) + " – " + formatLeg(legMax), "custom"));
    select.value = all ? "all" : custom ? "custom" : String(legMax);
  });
  const diagnostics = createDiagnostics("web/ui/journey");
  type Launch = { dialog: HTMLDialogElement; dispose?: () => void };
  let active: Launch | undefined;
  function release() {
    const current = active;
    active = undefined;
    current?.dispose?.();
  }
  let launch: ((cityId?: string, tool?: "Trains" | "Places") => Promise<void>) | undefined;
  const onPlaces = (event: Event) => {
    if (event instanceof CustomEvent && typeof event.detail === "string") void launch?.(event.detail);
  };
  host.addEventListener("show-places", onPlaces);
  return {
    render() {
      const ctx = tryUseAppContext();
      if (!ctx) return html``;
      launch = async (cityId, tool) => {
        const dialog = required(host.querySelector("dialog"), "journey dialog");
        if (dialog.open) return;
        // A close event can be queued when the same dialog opens again.
        release();
        const owner: Launch = { dialog };
        active = owner;
        const current = () => active === owner && dialog.open && dialog.isConnected;
        dialog.replaceChildren(html`<p role="status">Loading journey tools…</p>
          <button type="button" onclick=${() => dialog.close()}>Cancel</button>`);
        dialog.showModal();
        try {
          const { mount } = await import("../../journey/panel.ts");
          if (!current()) return;
          owner.dispose = mount(
            dialog,
            ctx,
            host.closest("ae-app")?.getAttribute("data-dataset-version") ?? "", cityId, tool
          );
        } catch (error) {
          if (!current()) return;
          diagnostics.error("Journey panel failed to open", { error: summarizeError(error) });
          dialog.replaceChildren(
            html`<p>Journey tools could not load. Check your connection and try again.</p>
              <button onclick=${() => dialog.close()}>Close</button>`
          );
        }
      };
      return html`<div class="map-tools"><nav class="journey-nav" aria-label="Rail planner">
          <button class="journey-open" aria-haspopup="dialog" onclick=${() => launch?.()}>
            <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="5" cy="6" r="3"/><circle cx="19" cy="18" r="3"/><path d="M8 6h9a3 3 0 0 1 0 6H7a3 3 0 0 0 0 6h9"/></svg>
            Plan journey
          </button>
          <button aria-haspopup="dialog" onclick=${() => launch?.(undefined, "Trains")}>
            <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="5" y="2" width="14" height="16" rx="4"/><path d="M5 10h14M8 14h1m6 0h1M9 18l-3 4m9-4 3 4"/></svg>
            Trains
          </button>
          <button aria-haspopup="dialog" onclick=${() => launch?.(undefined, "Places")}>
            <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20 10c0 5-8 12-8 12S4 15 4 10a8 8 0 1 1 16 0Z"/><circle cx="12" cy="10" r="2.7"/></svg>
            Places
          </button>
        </nav>
        <div class="time-tools" hidden>
          <button type="button" aria-controls="map" aria-pressed="true"
            onclick=${() => ctx.store.setTravelTimesVisible(ctx.store.getState().showTravelTimes === false)}>
            <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M12 6v6l4 2"/></svg>
            <span>Travel time</span><i aria-hidden="true"></i>
          </button>
          <select aria-label="Maximum travel time from current stop" title="Filter destinations by travel time"
            onchange=${(event: Event) => {
              if (!(event.currentTarget instanceof HTMLSelectElement)) return;
              const value = event.currentTarget.value;
              if (value === "custom") return;
              const max = value === "all" ? ctx.store.getState().legDynMax : Number(value);
              if (Number.isFinite(max) && max > 0) ctx.store.setLegRange({ min: 0, max });
            }}></select>
        </div></div>
        <button hidden class="jr-direct" onclick=${() => ctx.store.setDirectTimes()}>
          Direct only ×
        </button>
        <dialog
          class="journey"
          aria-label="Plan journey"
          onclose=${(event: Event) => {
            if (active && event.target === active.dialog && !active.dialog.open) release();
          }}
        >
          <p>Loading journey tools…</p>
        </dialog>`;
    },
    dispose() {
      host.removeEventListener("show-places", onPlaces);
      stop();
      release();
    }
  };
});
