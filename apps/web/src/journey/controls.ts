import { html } from "../ui/runtime/html.ts";
import type { AppContext } from "../ui/runtime/context.ts";
import type { Ride } from "./timetable.ts";
import type { Quote } from "./budget.ts";
export const tabs = ["Explore", "Route", "Trains", "Tickets", "Places"] as const;
export type Tab = (typeof tabs)[number];
export const value = (e: Event) => (e.target as HTMLInputElement).value;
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
export interface Saved {
  saved: string[];
  rides: Record<string, Ride[]>;
  quotes: Record<string, Quote>;
  pass: string;
  currency: string;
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
export function legPicker(p: Plan, tab: Tab = "Places") {
  if (p.trip.length < 2) return null;
  const legs = p.trip.slice(1).map((id, i) => i + 1 + ". " + p.name(p.trip[i]!) + " → " + p.name(id));
  return select("Journey leg", legs[p.at]!, legs, (v) => p.go(tab, legs.indexOf(v)));
}
