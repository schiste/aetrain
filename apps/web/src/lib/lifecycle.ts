export class InvalidStateTransitionError extends Error {
  constructor(state: string, event: string) {
    super(`Cannot apply ${event} in state ${state}`);
    this.name = "InvalidStateTransitionError";
  }
}

export function assertNever(value: never): never {
  throw new Error(`Unhandled state: ${String(value)}`);
}
