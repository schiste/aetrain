export function easeInOutQuint(value: number): number {
  return value < 0.5
    ? 16 * value * value * value * value * value
    : 1 - ((-2 * value + 2) ** 5) / 2;
}

export function lerp(from: number, to: number, progress: number): number {
  return from + (to - from) * progress;
}

export function roundCoordinate(value: number, digits: number): number {
  const power = 10 ** digits;
  return Math.round(value * power) / power;
}

export function now(): number {
  if (typeof performance !== "undefined" && typeof performance.now === "function") {
    return performance.now();
  }
  return Date.now();
}

export function roundMs(value: number): number {
  return Math.round(value * 1000) / 1000;
}
