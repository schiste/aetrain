// `defineComponent` wires a custom-element class to a factory that returns a
// `render` function. The factory runs once per instance (on first
// connectedCallback). The render function is registered as an effect so any
// signals it reads will trigger re-renders. Cleanup runs on
// disconnectedCallback.
//
// Light-DOM only: rendered nodes go directly into the host element so
// existing #-id and CSS-class-based selectors (Playwright, the canvas
// surface, the URL state binding) keep working. No Shadow DOM.

import { createDiagnostics, summarizeError } from "../../app-shell/diagnostics.ts";
import { effect } from "./signal.ts";

interface ComponentLifecycle {
  /**
   * Render the component's children. Called eagerly the first time the
   * element connects, then again whenever a signal it reads has changed.
   * Should return a DocumentFragment (typically built with the `html`
   * helper) — the host's previous children are replaced with it.
   *
   * Returning `null` skips the render (use this for "no change" guards).
   */
  render: () => DocumentFragment | null;
  /**
   * Optional teardown hook — called from disconnectedCallback after the
   * effect subscription is torn down.
   */
  dispose?: () => void;
}

export type ComponentFactory = (host: HTMLElement) => ComponentLifecycle;

interface ComponentInstance {
  stopEffect: () => void;
  dispose?: () => void;
}

const diagnostics = createDiagnostics("web/ui/component");

function showRenderFailure(host: HTMLElement, error: unknown) {
  diagnostics.error("Component render failed", {
    component: host.localName,
    error: summarizeError(error)
  });
  const note = document.createElement("div");
  note.className = "ae-section-error";
  note.setAttribute("role", "alert");
  const reload = document.createElement("button");
  reload.type = "button";
  reload.textContent = "Reload planner";
  reload.onclick = () => window.location.reload();
  note.append("This section couldn’t load. ", reload);
  host.replaceChildren(note);
}

const COMPONENT_INSTANCES = new WeakMap<HTMLElement, ComponentInstance>();

export function defineComponent(
  tag: string,
  factory: ComponentFactory
): CustomElementConstructor {
  const existing = customElements.get(tag);
  if (existing) return existing;

  class Component extends HTMLElement {
    private __lifecycle: ComponentLifecycle | null = null;

    connectedCallback(): void {
      try {
        this.__lifecycle ??= factory(this);
      } catch (error) {
        showRenderFailure(this, error);
        return;
      }
      const lifecycle = this.__lifecycle;
      const stopEffect = effect(() => {
        try {
          const fragment = lifecycle.render();
          if (fragment !== null) this.replaceChildren(fragment);
        } catch (error) {
          // A subscriber failure must not stop updates to sibling controls.
          showRenderFailure(this, error);
        }
      });

      COMPONENT_INSTANCES.set(this, {
        stopEffect,
        dispose: lifecycle.dispose
      });
    }

    disconnectedCallback(): void {
      const instance = COMPONENT_INSTANCES.get(this);
      if (!instance) {
        return;
      }
      COMPONENT_INSTANCES.delete(this);
      instance.stopEffect();
      instance.dispose?.();
    }
  }

  customElements.define(tag, Component);
  return Component;
}
