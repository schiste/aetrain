import { InvalidStateTransitionError } from "../../lib/lifecycle.ts";

type ShellState =
  | { kind: "idle" | "failed" }
  | { kind: "starting" | "active"; owner: AbortController };

// A connection owns one signal. Disconnect invalidates it even if the same
// element reconnects while a previous dataset or planner is still loading.
export class ShellLifecycle {
  private state: ShellState = { kind: "idle" };

  get phase() {
    return this.state.kind;
  }

  connect(): AbortSignal {
    if (this.state.kind !== "idle") throw new InvalidStateTransitionError(this.phase, "connect");
    const owner = new AbortController();
    this.state = { kind: "starting", owner };
    return owner.signal;
  }

  complete(signal: AbortSignal, outcome: "active" | "failed"): boolean {
    if (signal.aborted) return false;
    if (this.state.kind !== "starting" || signal !== this.state.owner.signal) {
      throw new InvalidStateTransitionError(this.phase, outcome);
    }
    const { owner } = this.state;
    if (outcome === "failed") {
      this.state = { kind: "failed" };
      owner.abort();
    } else {
      this.state = { kind: "active", owner };
    }
    return true;
  }

  disconnect(): void {
    const current = this.state;
    this.state = { kind: "idle" };
    if ("owner" in current) current.owner.abort();
  }
}
