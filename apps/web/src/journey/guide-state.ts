import { assertNever, InvalidStateTransitionError } from "../lib/lifecycle.ts";

type GuidePhase = "idle" | "loading" | "ready" | "fallback" | "disposed";
type Result = "full" | "built-in";
type GuideEvent = "request" | Result | "dispose";

export function guideTransition(phase: GuidePhase, event: GuideEvent): GuidePhase {
  switch (event) {
    case "request":
      if (phase === "idle" || phase === "fallback") return "loading";
      break;
    case "full":
    case "built-in":
      if (phase === "loading") return event === "full" ? "ready" : "fallback";
      break;
    case "dispose":
      if (phase !== "disposed") return "disposed";
      break;
    default:
      return assertNever(event);
  }
  throw new InvalidStateTransitionError(phase, event);
}

// Each mount owns its own completion callback, even when sharing a download.
export function createGuideState() {
  let phase: GuidePhase = "idle";
  let generation = 0;
  return {
    get phase() { return phase; },
    request() {
      if (phase !== "idle" && phase !== "fallback") return;
      phase = guideTransition(phase, "request");
      const id = ++generation;
      return (result: Result) => {
        if (phase !== "loading" || id !== generation) return false;
        phase = guideTransition(phase, result);
        return true;
      };
    },
    dispose() {
      if (phase !== "disposed") phase = guideTransition(phase, "dispose");
    }
  };
}
