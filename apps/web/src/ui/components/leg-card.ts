// Leg card: itinerary details for one trip segment (duration is already shown
// by the segment badge above it). Split into a pure `describeLegCard` (no DOM,
// unit-tested under node --test) and `renderLegCard`, which only lays the
// description out with the shared `html` helper. Styling lives in tokens.css
// (classes only; no inline styles, so it stays CSP-safe).

import { serviceClassLabel, type LegViewModel } from "../../data/itinerary.ts";
import { html } from "../runtime/html.ts";
import { formatMinutes } from "../runtime/format.ts";

export type LegChipKind = "direct" | "change" | "unknown" | "class" | "night";

export interface LegChip {
  kind: LegChipKind;
  text: string;
  /** Decorative glyph rendered aria-hidden before the text. */
  glyph?: string;
}

export interface LegBookLink {
  href: string;
  text: string;
  /** Screen-reader suffix; the link opens a new tab. */
  hint: string;
}

export interface LegCardContent {
  /** Accessible name for the whole group. */
  ariaLabel: string;
  chips: LegChip[];
  frequency: string | null;
  operators: string | null;
  book: LegBookLink | null;
}

export function describeLegCard(model: LegViewModel): LegCardContent {
  const chips: LegChip[] = [
    {
      kind: model.changes === null ? "unknown" : model.changes === 0 ? "direct" : "change",
      text: model.changesLabel
    }
  ];
  for (const serviceClass of model.serviceClasses) {
    chips.push({ kind: "class", text: serviceClassLabel(serviceClass) });
  }
  if (model.night) {
    chips.push({ kind: "night", text: "Night train", glyph: "\u{1F319}" });
  }

  // Only https links are ever rendered, whatever the artifact said.
  const booking = model.booking && model.booking.href.startsWith("https://") ? model.booking : null;
  const book: LegBookLink | null = booking
    ? {
        href: booking.href,
        text: `Book with ${booking.providerName}`,
        hint: " (opens in a new tab)"
      }
    : null;

  const facts = [
    `${formatMinutes(model.minutes)} from ${model.from} to ${model.to}`,
    model.changesLabel.toLowerCase(),
    model.night ? "night train" : null,
    model.frequencyText,
    model.operators.length > 0 ? `operated by ${model.operators.join(", ")}` : null
  ].filter((fact): fact is string => fact !== null);

  return {
    ariaLabel: `Leg details: ${facts.join(", ")}`,
    chips,
    frequency: model.frequencyText,
    operators: model.operators.length > 0 ? `Operated by ${model.operators.join(", ")}` : null,
    book
  };
}

export function renderLegCard(model: LegViewModel): DocumentFragment {
  const content = describeLegCard(model);
  return html`
    <div class="leg-card" role="group" aria-label=${content.ariaLabel}>
      <div class="lc-chips">
        ${content.chips.map(
          (chip) => html`<span class="lc-chip" data-kind=${chip.kind}>${
            chip.glyph ? html`<span aria-hidden="true">${chip.glyph}</span> ` : null
          }${chip.text}</span>`
        )}
      </div>
      ${content.frequency ? html`<div class="lc-line lc-freq">${content.frequency}</div>` : null}
      ${content.operators ? html`<div class="lc-line lc-ops">${content.operators}</div>` : null}
      ${content.book
        ? html`<a
            class="lc-book"
            href=${content.book.href}
            target="_blank"
            rel="noopener noreferrer"
          >${content.book.text}<span class="lc-sr">${content.book.hint}</span></a>`
        : null}
    </div>
  `;
}
