import { defineComponent } from "../runtime/component.ts";
import { tryUseAppContext } from "../runtime/context.ts";
import { effect } from "../runtime/signal.ts";
import { html } from "../runtime/html.ts";
import "../../journey/launch.css";

defineComponent("ae-journey", (host) => {
  const stop = effect(() => {
    const direct = tryUseAppContext()?.state().directTimes;
    const clear = host.querySelector<HTMLElement>(".jr-direct");
    if (clear) clear.hidden = !direct;
  });
  let dispose: (() => void) | undefined;
  let launch: ((cityId?: string, tool?: "Trains" | "Places") => Promise<void>) | undefined;
  const onPlaces = (event: Event) => void launch?.((event as CustomEvent<string>).detail);
  host.addEventListener("show-places", onPlaces);
  return {
    render() {
      const ctx = tryUseAppContext();
      if (!ctx) return html``;
      launch = async (cityId, tool) => {
        const dialog = host.querySelector("dialog")!;
        dialog.showModal();
        try {
          const { mount } = await import("../../journey/panel.ts");
          if (dialog.open && ctx)
            dispose = mount(
              dialog,
              ctx,
              host.closest("ae-app")?.getAttribute("data-dataset-version") ?? "", cityId, tool
            );
        } catch {
          dialog.replaceChildren(
            html`<p>Journey tools could not load. Check your connection and try again.</p>
              <button onclick=${() => dialog.close()}>Close</button>`
          );
        }
      };
      return html`<nav class="journey-nav" aria-label="Rail planner">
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
        <button hidden class="jr-direct" onclick=${() => ctx.store.setDirectTimes()}>
          Direct only ×
        </button>
        <dialog
          class="journey"
          aria-label="Plan journey"
          onclose=${() => {
            dispose?.();
            dispose = undefined;
          }}
        >
          <p>Loading journey tools…</p>
        </dialog>`;
    },
    dispose() {
      host.removeEventListener("show-places", onPlaces);
      stop();
      dispose?.();
    }
  };
});
