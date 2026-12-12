import type { MapPoint, MapSize } from "./camera-model.ts";
import type { ListenerRegistry } from "./listener-registry.ts";
import { TOOLTIP_CLASS } from "./surface-tooltip-html.ts";
import type { ZoomControls } from "./surface-types.ts";

export function createCanvas(className: string, parent: HTMLElement): HTMLCanvasElement {
  const canvas = document.createElement("canvas");
  canvas.className = className;
  canvas.style.position = "absolute";
  canvas.style.left = "0";
  canvas.style.top = "0";
  canvas.style.pointerEvents = "none";
  canvas.style.willChange = "transform";
  parent.appendChild(canvas);
  return canvas;
}

export function createZoomControls(parent: HTMLElement, listeners: ListenerRegistry): ZoomControls {
  const root = document.createElement("div");
  root.className = "zoom-controls";
  root.style.position = "absolute";
  root.style.right = "12px";
  root.style.bottom = "12px";
  root.style.display = "flex";
  root.style.flexDirection = "column";
  root.style.border = "1px solid #1e293b";
  root.style.borderRadius = "6px";
  root.style.overflow = "hidden";
  root.style.background = "#121827";
  root.style.zIndex = "30";

  const zoomIn = document.createElement("button");
  zoomIn.type = "button";
  zoomIn.textContent = "+";
  styleZoomButton(zoomIn, true, listeners);

  const zoomOut = document.createElement("button");
  zoomOut.type = "button";
  zoomOut.textContent = "−";
  styleZoomButton(zoomOut, false, listeners);

  root.appendChild(zoomIn);
  root.appendChild(zoomOut);
  parent.appendChild(root);

  return {
    root,
    zoomIn,
    zoomOut
  };
}

function styleZoomButton(button: HTMLButtonElement, isTop: boolean, listeners: ListenerRegistry): void {
  button.setAttribute("aria-label", isTop ? "Zoom in" : "Zoom out");
  button.style.border = "none";
  button.style.background = "#121827";
  button.style.color = "#f1f5f9";
  button.style.fontSize = "18px";
  button.style.cursor = "pointer";
  button.style.lineHeight = "1";
  button.style.fontFamily = "'Outfit Variable', 'Outfit', system-ui, sans-serif";
  if (isTop) {
    button.style.borderBottom = "1px solid #1e293b";
  }
  listeners.add(button, "mouseenter", () => {
    button.style.background = "#1a2035";
    button.style.color = "#f59e0b";
  });
  listeners.add(button, "mouseleave", () => {
    button.style.background = "#121827";
    button.style.color = "#f1f5f9";
  });
}

export function readSize(element: HTMLElement): MapSize {
  const rect = element.getBoundingClientRect();
  return {
    x: Math.max(1, Math.round(rect.width)),
    y: Math.max(1, Math.round(rect.height))
  };
}

export function getLocalPoint(event: MouseEvent | PointerEvent, element: HTMLElement): MapPoint {
  const rect = element.getBoundingClientRect();
  return {
    x: event.clientX - rect.left,
    y: event.clientY - rect.top
  };
}

export function createTooltipElement(parent: HTMLElement): HTMLDivElement {
  const tooltip = document.createElement("div");
  tooltip.className = TOOLTIP_CLASS;
  tooltip.style.position = "absolute";
  // pointer-events: auto so users can move the pointer into the tooltip
  // without it dismissing (WCAG 1.4.13, "hoverable"). The pointer-over-
  // tooltip flag gates updateHover so the tooltip doesn't flicker
  // away when the cursor crosses the tooltip's bounding box.
  tooltip.style.pointerEvents = "auto";
  tooltip.style.display = "none";
  tooltip.style.zIndex = "35";
  // aria-live="polite" + aria-atomic so the tooltip's full text is
  // announced on each swap rather than the diff. We DO NOT set
  // role="tooltip": that role suppresses live-region announcement in
  // most screen readers (NVDA, JAWS, VoiceOver) — they expect the role
  // to be paired with aria-describedby on a triggering element, which
  // we can't supply for canvas-drawn city markers. Plain live region
  // is the well-supported pattern for swap-text-into-a-fixed-container.
  tooltip.setAttribute("aria-live", "polite");
  tooltip.setAttribute("aria-atomic", "true");
  tooltip.id = "ae-map-tooltip";
  parent.appendChild(tooltip);
  return tooltip;
}
