/**
 * Serial, priority-ordered dispatch for a single-threaded worker.
 *
 * The planner worker runs every request to completion before it reads the
 * next message, and some requests (augment-geometry, derive-trip) are long
 * synchronous computations. When the client posted every request immediately,
 * a user's search typed while a geometry chunk was being merged sat in the
 * worker's inbox *behind* the entire backlog, so the dropdown stayed empty for
 * as long as that backlog took (seconds on a busy page).
 *
 * The dispatcher keeps at most one request in flight and, whenever the worker
 * becomes free, sends the highest-priority waiting request (lowest number
 * first, FIFO within a priority). A running task cannot be preempted, but a
 * search now waits for at most the single in-flight task instead of the whole
 * queue.
 */
export interface RequestDispatcher {
  /** Queue `send`; it runs when the worker is free and it is next by priority. */
  enqueue(priority: number, send: () => void): void;
  /** Call when the in-flight request has been answered (or failed). */
  settle(): void;
  /** Drop everything waiting and forget the in-flight request. */
  reset(): void;
  /** Number of requests waiting (not counting the in-flight one). */
  waiting(): number;
}

interface QueuedRequest {
  priority: number;
  order: number;
  send: () => void;
  /** Times a higher-priority request was sent ahead of this one. */
  passedOver: number;
}

/**
 * After being passed over this many times a waiting request is promoted by one
 * priority level (repeatedly), so a steady stream of searches or trip
 * derivations cannot starve geometry/tile requests indefinitely.
 */
export const AGING_PASS_LIMIT = 6;

function effectivePriority(request: QueuedRequest): number {
  return request.priority - Math.floor(request.passedOver / AGING_PASS_LIMIT);
}

export function createRequestDispatcher(): RequestDispatcher {
  const queue: QueuedRequest[] = [];
  let busy = false;
  let order = 0;

  function pump(): void {
    if (busy) return;
    let bestIndex = -1;
    for (let index = 0; index < queue.length; index += 1) {
      const candidate = queue[index];
      const best = bestIndex >= 0 ? queue[bestIndex] : undefined;
      if (
        candidate &&
        (!best ||
          effectivePriority(candidate) < effectivePriority(best) ||
          (effectivePriority(candidate) === effectivePriority(best) && candidate.order < best.order))
      ) {
        bestIndex = index;
      }
    }
    if (bestIndex < 0) return;
    const [next] = queue.splice(bestIndex, 1);
    if (!next) return;
    for (const waiting of queue) {
      if (waiting.priority > next.priority) waiting.passedOver += 1;
    }
    busy = true;
    next.send();
  }

  return {
    enqueue(priority, send) {
      queue.push({ priority, order: order++, send, passedOver: 0 });
      pump();
    },
    settle() {
      busy = false;
      pump();
    },
    reset() {
      queue.length = 0;
      busy = false;
    },
    waiting() {
      return queue.length;
    }
  };
}
