/**
 * Delayed "close the results dropdown on blur" with cancellation.
 *
 * The dropdown must outlive the input's `blur` by a short grace period so a
 * click on a result (which blurs the input first) still lands. The bug this
 * guard fixes: the timer used to be fire-and-forget, so when the user clicked
 * a result and immediately focused the input again and typed (selecting a stop
 * then searching the next city), the stale timer fired ~200ms later and closed
 * the dropdown that the fresh keystrokes had just reopened. Results arrived
 * (and the store state was correct) but stayed hidden, which looked like
 * "search never returns results" and made the e2e flaky.
 *
 * Fix: the pending close is cancelled by any new focus/input, and re-checks
 * focus when it fires.
 */
export interface BlurCloseGuardOptions {
  close(): void;
  /** True while the input is focused again (checked when the timer fires). */
  isFocused(): boolean;
  delayMs?: number;
  setTimeoutFn?: (callback: () => void, delayMs: number) => number;
  clearTimeoutFn?: (id: number) => void;
}

export interface BlurCloseGuard {
  /** Call from the input's `blur` handler. */
  onBlur(): void;
  /** Call from `focus` / `input`: the user is interacting again. */
  cancel(): void;
}

export const BLUR_CLOSE_DELAY_MS = 200;

export function createBlurCloseGuard({
  close,
  isFocused,
  delayMs = BLUR_CLOSE_DELAY_MS,
  setTimeoutFn = (callback, ms) => window.setTimeout(callback, ms),
  clearTimeoutFn = (id) => window.clearTimeout(id)
}: BlurCloseGuardOptions): BlurCloseGuard {
  let timerId = 0;
  const cancel = (): void => {
    if (timerId) {
      clearTimeoutFn(timerId);
      timerId = 0;
    }
  };
  return {
    cancel,
    onBlur(): void {
      cancel();
      timerId = setTimeoutFn(() => {
        timerId = 0;
        if (!isFocused()) {
          close();
        }
      }, delayMs);
    }
  };
}
