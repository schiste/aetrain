// Persistent compact credit line plus an accessible "Data sources &
// licences" dialog. The dialog is a native <dialog> opened with showModal():
// the browser traps focus inside it (everything else becomes inert), closes it
// on Esc, and we restore focus to the opener explicitly on close.
//
// Rendered as a SIBLING of #map (like <ae-map-loader>) because the map surface
// wipes its own children on init. The component reads no signals, so it
// renders exactly once and the open dialog is never torn down by a re-render.

import { productionData, europePreview } from "../../config/env.ts";
import { defineComponent } from "../runtime/component.ts";
import { html } from "../runtime/html.ts";
import { DATA_SOURCES } from "./sources.ts";

const SOURCE_REPO_URL = "https://github.com/schiste/aetrain";
const APP_LICENCE_URL = "https://www.gnu.org/licenses/agpl-3.0.html";

const OSM_COPYRIGHT_URL = "https://www.openstreetmap.org/copyright";

function sourceItem(source: (typeof DATA_SOURCES)[number]): DocumentFragment {
  return html`
    <li class="ae-attr-item">
      <a class="ae-attr-provider" href=${source.sourceUrl} target="_blank" rel="noopener noreferrer">${source.provider}</a>
      <span class="ae-attr-licence">
        <a href=${source.licenceUrl} target="_blank" rel="noopener noreferrer">${source.licence}</a>${source.spdx
          ? html` <code class="ae-attr-spdx">${source.spdx}</code>`
          : null}
      </span>
    </li>
  `;
}

defineComponent("ae-attribution", (host) => {
  let dialog: HTMLDialogElement | null = null;
  let opener: HTMLElement | null = null;

  const open = (event: Event): void => {
    opener = event.currentTarget instanceof HTMLElement ? event.currentTarget : null;
    dialog?.showModal();
    dialog?.querySelector<HTMLElement>(".ae-attr-close")?.focus();
  };

  const close = (): void => {
    dialog?.close();
  };

  const onClose = (): void => {
    const target = opener ?? host.querySelector<HTMLElement>(".ae-attr-open");
    opener = null;
    target?.focus();
  };

  // Native modal dialogs hand focus to browser chrome after the last control;
  // wrap explicitly so Tab/Shift+Tab never leaves the dialog.
  const onDialogKeydown = (event: KeyboardEvent): void => {
    if (event.key !== "Tab" || !dialog) {
      return;
    }
    const focusable = [
      ...dialog.querySelectorAll<HTMLElement>("a[href], button:not([disabled])")
    ];
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (!first || !last) {
      return;
    }
    const active = document.activeElement;
    if (event.shiftKey && (active === first || active === dialog)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && active === last) {
      event.preventDefault();
      first.focus();
    }
  };

  // Clicks on the ::backdrop target the <dialog> itself (the padding-free
  // dialog box contains a full-size inner wrapper, so inside clicks never do).
  const onDialogClick = (event: MouseEvent): void => {
    if (event.target === dialog) {
      close();
    }
  };

  return {
    render() {
      const fragment = html`
        <div class="ae-attr-line">
          <span class="ae-attr-credit">© <a href=${OSM_COPYRIGHT_URL} target="_blank" rel="noopener noreferrer">OpenStreetMap contributors</a> (ODbL) · Wikidata · SNCF</span>
          <button type="button" class="ae-attr-open" aria-haspopup="dialog" onclick=${open}>Data sources &amp; licences</button>
        </div>
        <dialog class="ae-attr-dialog" aria-labelledby="ae-attr-title" onclick=${onDialogClick} onclose=${onClose} onkeydown=${onDialogKeydown}>
          <div class="ae-attr-panel">
            <div class="ae-attr-head">
              <h2 id="ae-attr-title">Data sources &amp; licences</h2>
              <button type="button" class="ae-attr-close" aria-label="Close data sources and licences" onclick=${close}>×</button>
            </div>
            <div class="ae-attr-body">
              <p class="ae-attr-intro">Aetrain combines open data from the providers below. Each remains subject to its own licence; follow the links for the full terms.</p>
              <ul class="ae-attr-list">${DATA_SOURCES.map(sourceItem)}</ul>
              ${europePreview ? html`
                <h3>Local preview</h3>
                <p>Additional timetables are under review. Coverage and dates vary by operator.
                  <a href="/preview-sources.json" target="_blank" rel="noopener noreferrer">Preview providers and licence notes</a>
                </p>
              ` : null}
              ${productionData ? html`
                <h3>Additional rail data</h3>
                <p>Additional tracks and mapped stations use © OpenStreetMap contributors via Geofabrik.
                  Tracks may include freight or heritage lines. These layers are available under ODbL 1.0.
                  <a href="/regional/sources.html" target="_blank" rel="noopener noreferrer">Regional timetable sources, dates and licences</a>
                </p>
              ` : null}
              <h3>Aetrain</h3>
              <p>
                Aetrain itself is free software licensed under the
                <a href=${APP_LICENCE_URL} target="_blank" rel="noopener noreferrer">GNU Affero General Public License v3.0</a>
                (<code class="ae-attr-spdx">AGPL-3.0</code>). Source code:
                <a href=${SOURCE_REPO_URL} target="_blank" rel="noopener noreferrer">github.com/schiste/aetrain</a>.
              </p>
            </div>
          </div>
        </dialog>
      `;
      dialog = fragment.querySelector("dialog");
      return fragment;
    }
  };
});
