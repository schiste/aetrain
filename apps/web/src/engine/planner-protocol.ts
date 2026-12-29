import type { SummarizedError } from "../types/diagnostics.ts";

export const PLANNER_WORKER_MESSAGE_TYPES = Object.freeze({
  INITIALIZE: "planner/initialize",
  DERIVE_TRIP: "planner/derive-trip",
  SEARCH_CITIES: "planner/search-cities",
  SET_TRANSFER_PENALTY: "planner/set-transfer-penalty",
  AUGMENT_GEOMETRY: "planner/augment-geometry",
  RELEASE_GEOMETRY: "planner/release-geometry"
} as const);

export type PlannerWorkerMessageType =
  (typeof PLANNER_WORKER_MESSAGE_TYPES)[keyof typeof PLANNER_WORKER_MESSAGE_TYPES];

export type PlannerWorkerResponse<TPayload = unknown> =
  | {
      ok: true;
      requestId: string;
      payload: TPayload;
    }
  | {
      ok: false;
      requestId: string;
      error: SummarizedError;
    };
