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
  return {
    render() {
      const ctx = tryUseAppContext();
      if (!ctx) return html``;
      async function open() {
        const dialog = host.querySelector("dialog")!;
        dialog.showModal();
        try {
          const { mount } = await import("../../journey/panel.ts");
          if (dialog.open && ctx)
            dispose = mount(
              dialog,
              ctx,
              host.closest("ae-app")?.getAttribute("data-dataset-version") ?? ""
            );
        } catch {
          dialog.replaceChildren(
            html`<p>Journey tools could not load. Check your connection and try again.</p>
              <button onclick=${() => dialog.close()}>Close</button>`
          );
        }
      }
      return html`<button class="journey-open" aria-haspopup="dialog" onclick=${open}>
          Plan journey <span aria-hidden="true">↗</span>
        </button>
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
      stop();
      dispose?.();
    }
  };
});
