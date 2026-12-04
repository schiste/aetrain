import type { MapPoint, MapSize, WorldPoint } from "./camera-model.ts";
import type { MapFrame } from "./surface-types.ts";

// Small canvas drawing helpers with no surface state.

export function drawSegmentDurationBadge(
  context: CanvasRenderingContext2D,
  anchor: MapPoint,
  text: string
): void {
  if (!text) return;
  context.save();
  context.font = "600 11px 'JetBrains Mono', ui-monospace, monospace";
  context.textAlign = "center";
  context.textBaseline = "middle";
  const padding = 5;
  const metrics = context.measureText(text);
  const width = Math.ceil(metrics.width) + padding * 2;
  const height = 16;
  const x = Math.round(anchor.x - width / 2);
  const y = Math.round(anchor.y - height / 2);
  // Pill background — accent orange so the badges feel of-a-piece
  // with the route line.
  context.beginPath();
  const radius = height / 2;
  context.moveTo(x + radius, y);
  context.lineTo(x + width - radius, y);
  context.arcTo(x + width, y, x + width, y + radius, radius);
  context.lineTo(x + width, y + height - radius);
  context.arcTo(x + width, y + height, x + width - radius, y + height, radius);
  context.lineTo(x + radius, y + height);
  context.arcTo(x, y + height, x, y + height - radius, radius);
  context.lineTo(x, y + radius);
  context.arcTo(x, y, x + radius, y, radius);
  context.closePath();
  context.fillStyle = "#f59e0b";
  context.fill();
  // Black text on amber meets WCAG AA at this size.
  context.fillStyle = "#0b0f19";
  context.fillText(text, anchor.x, anchor.y + 0.5);
  context.restore();
}
export function syncCanvasSize(
  canvas: HTMLCanvasElement,
  context: CanvasRenderingContext2D,
  size: MapSize,
  pixelRatio: number
): void {
  const width = Math.max(1, Math.round(size.x * pixelRatio));
  const height = Math.max(1, Math.round(size.y * pixelRatio));
  if (canvas.width !== width || canvas.height !== height) {
    canvas.width = width;
    canvas.height = height;
    canvas.style.width = `${size.x}px`;
    canvas.style.height = `${size.y}px`;
  }

  context.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
}

export function clearCanvas(context: CanvasRenderingContext2D, canvas: HTMLCanvasElement): void {
  context.save();
  context.setTransform(1, 0, 0, 1, 0, 0);
  context.clearRect(0, 0, canvas.width, canvas.height);
  context.restore();
}

export function tracePoints(context: CanvasRenderingContext2D, points: MapPoint[]): void {
  const first = points[0];
  if (!first) return;
  context.moveTo(first.x, first.y);
  for (let index = 1; index < points.length; index += 1) {
    const point = points[index];
    if (!point) continue;
    context.lineTo(point.x, point.y);
  }
}

export function traceWorldRing(
  context: CanvasRenderingContext2D,
  ring: WorldPoint[],
  frame: MapFrame
): void {
  if (!ring || ring.length < 3) {
    return;
  }

  const firstWorld = ring[0];
  if (!firstWorld) return;
  const first = frame.projectWorld(firstWorld);
  context.moveTo(first.x, first.y);
  for (let index = 1; index < ring.length; index += 1) {
    const ringPoint = ring[index];
    if (!ringPoint) continue;
    const point = frame.projectWorld(ringPoint);
    context.lineTo(point.x, point.y);
  }
  context.closePath();
}

export function toCanvasColor(hexColor: string, alpha: number): string {
  const normalized = String(hexColor || "#000000").replace("#", "");
  const expanded =
    normalized.length === 3
      ? normalized
          .split("")
          .map((ch) => `${ch}${ch}`)
          .join("")
      : normalized.padStart(6, "0").slice(0, 6);
  const red = Number.parseInt(expanded.slice(0, 2), 16);
  const green = Number.parseInt(expanded.slice(2, 4), 16);
  const blue = Number.parseInt(expanded.slice(4, 6), 16);
  return `rgba(${red}, ${green}, ${blue}, ${alpha})`;
}
