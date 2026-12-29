import type { Signal } from "../runtime/signal.ts";

// The live region needs a short empty interval to repeat identical messages.
// A new message always gets the full display interval, even on rapid clicks.
export function temporaryText(owner: AbortSignal, output: Signal<string>, duration: number, delay = 0) {
  const initial = output.peek();
  let reveal: ReturnType<typeof setTimeout> | undefined;
  let reset: ReturnType<typeof setTimeout> | undefined;
  function cancel() {
    clearTimeout(reveal);
    clearTimeout(reset);
    reveal = reset = undefined;
  }
  owner.addEventListener("abort", cancel, { once: true });
  return (text: string) => {
    if (owner.aborted) return;
    cancel();
    if (delay) {
      output.set(initial);
      reveal = setTimeout(() => output.set(text), delay);
    } else {
      output.set(text);
    }
    reset = setTimeout(() => output.set(initial), duration);
  };
}
