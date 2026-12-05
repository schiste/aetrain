// Compact "?" help button + accessible dialog listing the gestures and
// keyboard shortcuts that are otherwise invisible (drag to reorder, Alt+Arrow,
// click a slider value to type, undo after removal, map keyboard navigation).
//
// Like <ae-attribution>, the dialog is a native <dialog> opened with
// showModal(): the browser makes everything else inert and closes it on Esc,
// and we explicitly restore focus to the opener. The component reads no
// signals, so it renders once and an open dialog is never torn down.

import { defineComponent } from "../runtime/component.ts";
import { html } from "../runtime/html.ts";

interface HelpItem {
  keys: string[];
  text: string;
}

const MOUSE_AND_TOUCH: readonly HelpItem[] = [
  { keys: ["Click / tap a city"], text: "Add it to your trip; click it again to remove it." },
  { keys: ["Click a trip route"], text: "Insert a stop between two stops (or use “Insert stop here”)." },
  { keys: ["Drag a stop"], text: "Drag a stop by its number in the list to reorder your trip." },
  { keys: ["Click a slider value"], text: "Click a value such as “5+” or “0h — 24h” to type an exact number." },
  { keys: ["Scroll / pinch, drag"], text: "Zoom and pan the map; the + and − buttons also zoom." },
  { keys: ["Undo"], text: "After removing a stop, press Undo in the message at the bottom within a few seconds." }
];

const KEYBOARD: readonly HelpItem[] = [
  { keys: ["Tab"], text: "Move between controls; Shift+Tab goes back." },
  { keys: ["Arrow keys"], text: "Pan the map when it has focus." },
  { keys: ["+", "−"], text: "Zoom the map in and out." },
  { keys: ["/"], text: "On the map: step through visible cities with the arrow keys, Enter to add, Esc to leave." },
  { keys: ["Alt", "↑ / ↓"], text: "With a trip stop focused, move it up or down the list." },
  { keys: ["↑ / ↓", "Enter"], text: "In search results: highlight a city and add it." },
  { keys: ["Esc"], text: "Close search results, dialogs and map tooltips." }
];

function itemRow(item: HelpItem): DocumentFragment {
  return html`
    <div class="ae-help-row">
      <dt>${item.keys.map((key) => html`<kbd>${key}</kbd>`)}</dt>
      <dd>${item.text}</dd>
    </div>
  `;
}

defineComponent("ae-help", (host) => {
  let dialog: HTMLDialogElement | null = null;
  let opener: HTMLElement | null = null;

  const open = (event: Event): void => {
    opener = event.currentTarget instanceof HTMLElement ? event.currentTarget : null;
    dialog?.showModal();
    dialog?.querySelector<HTMLElement>(".ae-help-close")?.focus();
  };
  const close = (): void => {
    dialog?.close();
  };
  const onClose = (): void => {
    const target = opener ?? host.querySelector<HTMLElement>(".ae-help-open");
    opener = null;
    target?.focus();
  };
  const onDialogClick = (event: MouseEvent): void => {
    if (event.target === dialog) close();
  };
  // Native modal dialogs hand focus to browser chrome after the last control;
  // wrap so Tab never leaves the dialog.
  const onDialogKeydown = (event: KeyboardEvent): void => {
    if (event.key !== "Tab" || !dialog) return;
    const focusable = [...dialog.querySelectorAll<HTMLElement>("button:not([disabled])")];
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (!first || !last) return;
    const active = document.activeElement;
    if (event.shiftKey && (active === first || active === dialog)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && active === last) {
      event.preventDefault();
      first.focus();
    }
  };

  return {
    render() {
      const fragment = html`
        <button
          type="button"
          class="ae-help-open"
          aria-haspopup="dialog"
          aria-label="Help: gestures and keyboard shortcuts"
          title="Help: gestures and keyboard shortcuts"
          onclick=${open}
        >?</button>
        <dialog
          class="ae-help-dialog"
          aria-labelledby="ae-help-title"
          onclick=${onDialogClick}
          onclose=${onClose}
          onkeydown=${onDialogKeydown}
        >
          <div class="ae-help-panel">
            <div class="ae-help-head">
              <h2 id="ae-help-title">How to use Aetrain</h2>
              <button type="button" class="ae-help-close" aria-label="Close help" onclick=${close}>×</button>
            </div>
            <div class="ae-help-body">
              <h3>Mouse and touch</h3>
              <dl class="ae-help-list">${MOUSE_AND_TOUCH.map(itemRow)}</dl>
              <h3>Keyboard</h3>
              <dl class="ae-help-list">${KEYBOARD.map(itemRow)}</dl>
            </div>
          </div>
        </dialog>
      `;
      dialog = fragment.querySelector("dialog");
      return fragment;
    }
  };
});
