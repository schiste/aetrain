// Map filter panel — interest range, population range, leg dual-range,
// and the "next leg from <last stop>" hint.
//
// Why this component scaffolds DOM imperatively instead of returning a
// fresh `html\`...\`` fragment on every render: the runtime calls
// host.replaceChildren() on each render, which is correct for static
// content but destroys live DOM state on form inputs. When a slider
// fires `input` continuously during a drag, the resulting state change
// triggers a re-render → new <input> nodes → drag tracking lost.
//
// Solution mirrors ae-search: build the inputs + spans once on first
// connect, wire event listeners once, and on subsequent renders only
// update values and visibility — never replace the nodes themselves.
// Inputs that currently have focus are NOT synced to state (the user
// is actively dragging; their input value is the source of truth until
// they release). Everything else updates each render.

import { createDiagnostics } from "../../app-shell/diagnostics.ts";
import { defineComponent } from "../runtime/component.ts";
import { tryUseAppContext, type AppContext } from "../runtime/context.ts";
import { formatLeg } from "../runtime/format.ts";

const diagnostics = createDiagnostics("web/ui/filters");

defineComponent("ae-filters", (host) => {
  interface Scaffolding {
    detailsEl: HTMLDetailsElement;
    summaryLabel: HTMLSpanElement;
    resetBtn: HTMLButtonElement;
    intInput: HTMLInputElement;
    intSpan: HTMLSpanElement;
    popInput: HTMLInputElement;
    popSpan: HTMLSpanElement;
    legFilterEl: HTMLDivElement;
    legFromEl: HTMLElement;
    legMinInput: HTMLInputElement;
    legMaxInput: HTMLInputElement;
    dualFillEl: HTMLDivElement;
    legSpan: HTMLSpanElement;
    legInfoEl: HTMLDivElement;
    statusEl: HTMLDivElement;
  }

  let scaffold: Scaffolding | null = null;

  // Short inline help under a slider. Wired to the slider via
  // aria-describedby so screen readers hear it with the control.
  function makeHelp(id: string, text: string): HTMLParagraphElement {
    const help = document.createElement("p");
    help.className = "fh";
    help.id = id;
    help.textContent = text;
    return help;
  }

  // The numeric readouts are clickable (type an exact value). Make that
  // discoverable and keyboard-reachable: pointer cursor + hint, and
  // role=button with Enter/Space.
  function makeReadoutInteractive(span: HTMLElement, label: string, activate: () => void): void {
    span.setAttribute("role", "button");
    span.tabIndex = 0;
    span.title = "Click to type an exact value";
    span.setAttribute("aria-label", `${label}: click to type an exact value`);
    span.addEventListener("keydown", (event: KeyboardEvent) => {
      if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        activate();
      }
    });
  }

  function ensureScaffolding(ctx: AppContext): Scaffolding {
    if (scaffold) return scaffold;

    const details = document.createElement("details");
    details.className = "filters";
    details.id = "map-filters";
    details.open = host.dataset.filtersOpen === "open";
    details.addEventListener("toggle", () => {
      host.dataset.filtersOpen = details.open ? "open" : "closed";
    });

    const summary = document.createElement("summary");
    const summaryLabel = document.createElement("span");
    summaryLabel.textContent = "Map filters";
    const resetBtn = document.createElement("button");
    resetBtn.type = "button";
    resetBtn.className = "filters-reset";
    resetBtn.textContent = "Reset";
    resetBtn.setAttribute("aria-label", "Reset filters to defaults");
    resetBtn.addEventListener("click", (event) => {
      event.preventDefault();
      event.stopPropagation();
      // Delegate to the shell — only it can pair clearing the manual
      // override with an immediate zoom-derived re-application, since
      // the map surface is the source of truth for the current zoom.
      ctx.onResetFilters();
    });
    summary.append(summaryLabel, resetBtn);
    details.appendChild(summary);

    const fc = document.createElement("div");
    fc.className = "fc";

    // Interest row
    const intRow = document.createElement("div");
    intRow.className = "fg";
    const intLabel = document.createElement("label");
    intLabel.htmlFor = "f-int";
    intLabel.textContent = "Interest";
    const intInput = document.createElement("input");
    intInput.type = "range";
    intInput.id = "f-int";
    intInput.min = "1";
    intInput.max = "10";
    intInput.setAttribute("aria-label", "Minimum city interest rating");
    intInput.setAttribute("aria-describedby", "fh-int");
    intInput.addEventListener("input", () => {
      ctx.store.setFilterInterest(intInput.value);
    });
    const intSpan = document.createElement("span");
    intSpan.className = "fv";
    intSpan.id = "fv-int";
    const editInterest = (): void => {
      inlineEditNumber(intSpan, {
        current: ctx.state.peek().filterInterest,
        min: 1,
        max: 10,
        step: 1,
        format: (value) => `${value}+`,
        apply: (value) => ctx.store.setFilterInterest(value)
      });
    };
    intSpan.addEventListener("click", editInterest);
    makeReadoutInteractive(intSpan, "Minimum interest", editInterest);
    intRow.append(intLabel, intInput, intSpan);
    fc.append(
      intRow,
      makeHelp("fh-int", ctx.cities[0]?.wiki !== undefined
        ? "Show stops at or above this Wikimedia interest score. 1 includes unscored stops."
        : "Hide cities rated below this on the map (1 shows all, 10 only the top sights).")
    );

    // Pop row
    const popRow = document.createElement("div");
    popRow.className = "fg";
    const popLabel = document.createElement("label");
    popLabel.htmlFor = "f-pop";
    popLabel.textContent = "Pop.";
    const popInput = document.createElement("input");
    popInput.type = "range";
    popInput.id = "f-pop";
    popInput.min = "0";
    popInput.max = "1000";
    popInput.step = "10";
    popInput.setAttribute("aria-label", "Minimum city population in thousands");
    popInput.setAttribute("aria-describedby", "fh-pop");
    popInput.addEventListener("input", () => {
      ctx.store.setFilterPop(popInput.value);
    });
    const popSpan = document.createElement("span");
    popSpan.className = "fv";
    popSpan.id = "fv-pop";
    const editPop = (): void => {
      inlineEditNumber(popSpan, {
        current: ctx.state.peek().filterPop,
        min: 0,
        max: 1000,
        step: 10,
        format: (value) => (value === 0 ? "All" : `${value}k+`),
        apply: (value) => ctx.store.setFilterPop(value)
      });
    };
    popSpan.addEventListener("click", editPop);
    makeReadoutInteractive(popSpan, "Minimum population", editPop);
    popRow.append(popLabel, popInput, popSpan);
    fc.append(
      popRow,
      makeHelp("fh-pop", "Hide smaller places. “auto” follows the map zoom; drag the slider to set it yourself.")
    );

    // Leg filter (hidden when trip is empty)
    const legFilterEl = document.createElement("div");
    legFilterEl.id = "leg-filter";

    const legSeparator = document.createElement("div");
    legSeparator.style.cssText = "height:1px;background:#1e293b;margin:8px 0";
    legFilterEl.appendChild(legSeparator);

    const legHeader = document.createElement("div");
    legHeader.style.cssText = "font-size:11px;color:#94a3b8;margin-bottom:6px;text-transform:uppercase;letter-spacing:.3px";
    legHeader.append("Travel time from your last stop · ");
    const legFromEl = document.createElement("b");
    legFromEl.id = "leg-from";
    legFromEl.style.color = "#f59e0b";
    legHeader.appendChild(legFromEl);
    legFilterEl.appendChild(legHeader);

    const legRow = document.createElement("div");
    legRow.className = "fg";
    const legLabel = document.createElement("label");
    legLabel.htmlFor = "f-leg-min";
    legLabel.textContent = "Duration";
    legRow.appendChild(legLabel);

    const dualRange = document.createElement("div");
    dualRange.className = "dual-range";
    const legMinInput = document.createElement("input");
    legMinInput.type = "range";
    legMinInput.id = "f-leg-min";
    legMinInput.min = "0";
    legMinInput.step = "15";
    legMinInput.setAttribute("aria-label", "Minimum travel time from your last stop");
    legMinInput.setAttribute("aria-describedby", "fh-leg");
    legMinInput.addEventListener("input", () => {
      const stateNow = ctx.state.peek();
      ctx.store.setLegRange({ min: legMinInput.value, max: stateNow.legMax });
    });
    const legMaxInput = document.createElement("input");
    legMaxInput.type = "range";
    legMaxInput.id = "f-leg-max";
    legMaxInput.min = "0";
    legMaxInput.step = "15";
    legMaxInput.setAttribute("aria-label", "Maximum travel time from your last stop");
    legMaxInput.setAttribute("aria-describedby", "fh-leg");
    legMaxInput.addEventListener("input", () => {
      const stateNow = ctx.state.peek();
      ctx.store.setLegRange({ min: stateNow.legMin, max: legMaxInput.value });
    });
    const dualTrack = document.createElement("div");
    dualTrack.className = "dual-track";
    const dualFillEl = document.createElement("div");
    dualFillEl.className = "dual-fill";
    dualFillEl.id = "dual-fill";
    dualRange.append(legMinInput, legMaxInput, dualTrack, dualFillEl);
    legRow.appendChild(dualRange);

    const legSpan = document.createElement("span");
    legSpan.className = "fv";
    legSpan.id = "fv-leg";
    legSpan.style.width = "80px";
    const editLeg = (): void => {
      const stateNow = ctx.state.peek();
      openLegInlineEdit(legSpan, ctx, stateNow.legMin, stateNow.legMax, stateNow.legDynMax);
    };
    legSpan.addEventListener("click", editLeg);
    makeReadoutInteractive(legSpan, "Travel time range", editLeg);
    legRow.appendChild(legSpan);
    legFilterEl.appendChild(legRow);
    legFilterEl.appendChild(
      makeHelp("fh-leg", "Only cities you can reach from your last stop within this travel time stay highlighted.")
    );

    const legInfoEl = document.createElement("div");
    legInfoEl.id = "leg-info";
    legInfoEl.style.cssText = "font-size:11px;color:var(--ae-fg-dim);font-style:italic";
    legFilterEl.appendChild(legInfoEl);

    fc.appendChild(legFilterEl);

    const statusEl = document.createElement("div");
    statusEl.className = "fi";
    statusEl.id = "fi-txt";
    // Filter status text changes whenever the user adjusts a slider —
    // announce it politely so screen readers keep up with the filter
    // hit-count without interrupting the drag.
    statusEl.setAttribute("role", "status");
    statusEl.setAttribute("aria-live", "polite");
    fc.appendChild(statusEl);

    details.appendChild(fc);
    host.replaceChildren(details);

    scaffold = {
      detailsEl: details,
      summaryLabel,
      resetBtn,
      intInput,
      intSpan,
      popInput,
      popSpan,
      legFilterEl,
      legFromEl,
      legMinInput,
      legMaxInput,
      dualFillEl,
      legSpan,
      legInfoEl,
      statusEl
    };
    return scaffold;
  }

  return {
    render() {
      const ctx = tryUseAppContext();
      if (!ctx) {
        // Pre-context render: skip scaffolding until the shell is ready.
        return null;
      }
      const s = ensureScaffolding(ctx);

      const state = ctx.state();
      const visibility = ctx.visibility();
      const status = ctx.statusText();
      const showLegFilter = state.trip.length >= 1;
      const lastStopId = showLegFilter ? state.trip[state.trip.length - 1] : "";
      const lastStop = lastStopId ? ctx.graph.cityMap[lastStopId]?.name ?? lastStopId : "";

      // Sync inputs, but only when NOT focused — a focused input may be
      // mid-drag, and stomping its value would lose the user's gesture.
      syncInputValue(s.intInput, state.filterInterest);
      syncInputAria(s.intInput, "aria-valuetext", `${state.filterInterest} or higher`);

      syncInputValue(s.popInput, state.filterPop);
      // Surface the auto/manual distinction to screen readers via the
      // value text — without this, an SR user has no way to know the
      // slider will move on its own when they pan the map.
      const popValueLabel = state.filterPop === 0 ? "All populations" : `${state.filterPop} thousand or higher`;
      const popValueSuffix = state.popFilterManual ? "" : " (auto-adjusting with zoom)";
      syncInputAria(s.popInput, "aria-valuetext", popValueLabel + popValueSuffix);

      const dynMaxStr = String(state.legDynMax);
      if (s.legMinInput.max !== dynMaxStr) s.legMinInput.max = dynMaxStr;
      if (s.legMaxInput.max !== dynMaxStr) s.legMaxInput.max = dynMaxStr;
      syncInputValue(s.legMinInput, state.legMin);
      syncInputValue(s.legMaxInput, state.legMax);
      syncInputAria(s.legMinInput, "aria-valuetext", `Minimum ${formatLeg(state.legMin)}`);
      syncInputAria(s.legMaxInput, "aria-valuetext", `Maximum ${formatLeg(state.legMax)}`);

      // Spans (no DOM stability concern — they're text-only).
      if (s.intSpan.querySelector("input") === null) {
        s.intSpan.textContent = `${state.filterInterest}+`;
      }
      if (s.popSpan.querySelector("input") === null) {
        // Append a small "auto" tag when the filter is being driven
        // by zoom rather than the user. Sighted hint that the value
        // will move on its own; screen readers get the same info via
        // aria-valuetext on the slider below.
        const base = state.filterPop === 0 ? "All" : `${state.filterPop}k+`;
        const autoTag = state.popFilterManual ? "" : " auto";
        s.popSpan.textContent = base + autoTag;
        s.popSpan.classList.toggle("fv-auto", !state.popFilterManual);
      }
      if (s.legSpan.querySelector("input") === null) {
        s.legSpan.textContent = `${formatLeg(state.legMin)} — ${formatLeg(state.legMax)}`;
      }

      const range = state.legDynMax || 1440;
      const left = (state.legMin / range) * 100;
      const right = (state.legMax / range) * 100;
      s.dualFillEl.style.left = `${left}%`;
      s.dualFillEl.style.width = `${Math.max(0, right - left)}%`;

      s.legFromEl.textContent = lastStop ?? "—";
      s.legFilterEl.style.display = showLegFilter ? "block" : "none";

      s.legInfoEl.textContent =
        showLegFilter
          ? `${visibility.reachable} cities reachable in ${formatLeg(state.legMin)} – ${formatLeg(state.legMax)}`
          : "Reachable cities: —";

      s.statusEl.textContent = status;

      // The pop filter is now considered "at defaults" whenever it's
      // in auto mode (regardless of the current value, which is just
      // whatever the zoom-derived function returned). The Reset
      // button still appears for any other filter that's off-default.
      const isAtDefaults =
        state.filterInterest === (ctx.cities[0]?.wiki !== undefined ? 1 : 5)
        && !state.popFilterManual
        && state.legMin === 0
        && state.legMax === state.legDynMax;
      s.resetBtn.hidden = isAtDefaults;

      return null;
    }
  };
});

function syncInputValue(input: HTMLInputElement, next: number | string): void {
  const nextStr = String(next);
  if (input.value === nextStr) return;
  // The focused input is the source of truth during drag — don't stomp.
  if (document.activeElement === input) return;
  input.value = nextStr;
}

function syncInputAria(input: HTMLInputElement, attr: string, value: string): void {
  if (input.getAttribute(attr) === value) return;
  input.setAttribute(attr, value);
}

interface InlineEditConfig {
  current: number;
  min: number;
  max: number;
  step: number;
  format: (value: number) => string;
  apply: (value: number) => void;
}

function inlineEditNumber(target: HTMLElement, config: InlineEditConfig): void {
  if (target.querySelector("input")) {
    return;
  }

  const input = document.createElement("input");
  input.type = "number";
  input.className = "fv-input";
  input.value = String(config.current);
  input.min = String(config.min);
  input.max = String(config.max);
  input.step = String(config.step);

  target.textContent = "";
  target.appendChild(input);
  input.focus();
  input.select();

  function commit(): void {
    let value = Number.parseInt(input.value, 10);
    if (Number.isNaN(value)) {
      value = config.current;
    }
    value = Math.max(config.min, Math.min(config.max, value));
    diagnostics.debug("inline number edit committed", { value });
    config.apply(value);
    target.textContent = config.format(value);
  }

  input.addEventListener("blur", commit);
  input.addEventListener("keydown", (event: KeyboardEvent) => {
    if (event.key === "Enter") {
      event.preventDefault();
      input.blur();
    }
    if (event.key === "Escape") {
      input.value = String(config.current);
      input.blur();
    }
  });
}

function openLegInlineEdit(
  target: HTMLElement,
  ctx: AppContext,
  legMin: number,
  legMax: number,
  legDynMax: number
): void {
  if (target.querySelector("input")) {
    return;
  }

  target.textContent = "";

  const minInput = document.createElement("input");
  minInput.type = "number";
  minInput.className = "fv-input";
  minInput.value = String(Math.round((legMin / 60) * 10) / 10);
  minInput.min = "0";
  minInput.max = String(Math.ceil(legDynMax / 60));
  minInput.step = "0.25";
  minInput.style.width = "28px";
  minInput.style.textAlign = "center";

  const dash = document.createElement("span");
  dash.textContent = " — ";
  dash.style.color = "var(--ae-fg-dim)";
  dash.style.fontSize = "11px";

  const maxInput = document.createElement("input");
  maxInput.type = "number";
  maxInput.className = "fv-input";
  maxInput.value = String(Math.round((legMax / 60) * 10) / 10);
  maxInput.min = "0";
  maxInput.max = String(Math.ceil(legDynMax / 60));
  maxInput.step = "0.25";
  maxInput.style.width = "28px";
  maxInput.style.textAlign = "center";

  const suffix = document.createElement("span");
  suffix.textContent = "h";
  suffix.style.color = "#f59e0b";
  suffix.style.fontSize = "11px";

  target.append(minInput, dash, maxInput, suffix);
  minInput.focus();
  minInput.select();

  function commit(): void {
    let nextMin = Number.parseFloat(minInput.value);
    let nextMax = Number.parseFloat(maxInput.value);
    if (Number.isNaN(nextMin)) nextMin = legMin / 60;
    if (Number.isNaN(nextMax)) nextMax = legMax / 60;

    const maxHours = Math.ceil(legDynMax / 60);
    nextMin = Math.max(0, Math.min(maxHours, nextMin));
    nextMax = Math.max(0, Math.min(maxHours, nextMax));
    if (nextMin > nextMax) {
      [nextMin, nextMax] = [nextMax, nextMin];
    }

    diagnostics.info("inline leg range edit committed", {
      next_min: nextMin,
      next_max: nextMax
    });
    ctx.store.setLegRange({
      min: Math.round(nextMin * 60),
      max: Math.round(nextMax * 60)
    });
  }

  minInput.addEventListener("keydown", (event: KeyboardEvent) => {
    if (event.key === "Enter") {
      event.preventDefault();
      maxInput.focus();
      maxInput.select();
    }
    if (event.key === "Escape") {
      commit();
    }
  });

  maxInput.addEventListener("keydown", (event: KeyboardEvent) => {
    if (event.key === "Enter" || event.key === "Escape") {
      event.preventDefault();
      commit();
    }
  });

  maxInput.addEventListener("blur", () => {
    window.setTimeout(() => {
      if (document.activeElement !== minInput) {
        commit();
      }
    }, 100);
  });

  minInput.addEventListener("blur", () => {
    window.setTimeout(() => {
      if (document.activeElement !== maxInput) {
        commit();
      }
    }, 100);
  });
}
