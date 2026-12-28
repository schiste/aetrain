// For established invariants only. Optional user inputs must be handled at
// their boundary, before entering the domain or renderer.
export function required<T>(value: T, context: string): NonNullable<T> {
  if (value == null) throw new Error(`Missing ${context}`);
  return value;
}
