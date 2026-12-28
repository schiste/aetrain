import { html } from "../ui/runtime/html.ts";
import type { AppContext } from "../ui/runtime/context.ts";
import { required } from "../lib/required.ts";
import type { Saved } from "./saved.ts";
export const tabs = ["Explore", "Route", "Trains", "Tickets", "Places"] as const;
export type Tab = (typeof tabs)[number];
export function value(e: Event) {
  if (e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement) return e.target.value;
  throw new Error("Expected journey input or select");
}
export const link = (url: string, text: string) =>
  /^https:\/\/[^/]/i.test(url)
    ? html`<a href=${url} target="_blank" rel="noopener noreferrer">${text} ↗</a>`
    : null;
export function select(label: string, current: string, items: string[], change: (v: string) => void) {
  return html`<label
    >${label}<select onchange=${(e: Event) => change(value(e))}>
      ${items.map((item) => html`<option ?selected=${item === current}>${item}</option>`)}
    </select></label
  >`;
}
export interface Plan {
  ctx: AppContext;
  version: string;
  data: Saved;
  trip: string[];
  name: (id: string) => string;
  go: (tab: Tab, index?: number) => void;
  save: () => void;
  at: number;
  leg: (i: number) => string;
  date: string;
  time: string;
  connections: boolean;
  worker?: Worker;
}
// A queued event can arrive after terminate(). Revoke ownership first.
export function stopTimetable(p: Plan) {
  const worker = p.worker;
  p.worker = undefined;
  worker?.terminate();
}

export function legPicker(p: Plan, tab: Tab = "Places") {
  if (p.trip.length < 2) return null;
  const legs = p.trip.slice(1).map((id, i) => i + 1 + ". " + p.name(required(p.trip[i], "departure city")) + " → " + p.name(id));
  return select("Journey leg", required(legs[p.at], "selected leg"), legs, (v) => p.go(tab, legs.indexOf(v)));
}
