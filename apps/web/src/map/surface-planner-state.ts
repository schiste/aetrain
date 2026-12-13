import type { DirtyFlags, MapPlannerState, PlannerStateInput, PlannerStateSignature } from "./surface-types.ts";

export function createEmptyPlannerState(): MapPlannerState {
  return {
    distFromLast: {},
    filterInterest: 5,
    filterPop: 100,
    legDynMax: 1440,
    legMax: 1440,
    legMin: 0,
    popFilterManual: false,
    searchQuery: "",
    segments: [],
    trip: []
  };
}

export function normalizePlannerState(state: PlannerStateInput): MapPlannerState {
  return {
    ...createEmptyPlannerState(),
    ...state
  };
}

export function summarizePlannerRenderState(state: MapPlannerState): PlannerStateSignature {
  return {
    distRef: state.directTimes ?? state.distFromLast,
    // popFilterManual is part of the key so toggling auto↔manual invalidates
    // the render plan even when filterInterest/filterPop are unchanged — in
    // auto mode the effective pop threshold comes from the live frame.zoom
    // (which already varies frame.key), so filterPop alone wouldn't capture
    // the switch.
    filterKey: `${state.filterInterest}:${state.filterPop}:${state.popFilterManual ? "m" : "a"}`,
    legKey: `${state.legMin}:${state.legMax}:${state.legDynMax}:${state.showTravelTimes !== false}`,
    segmentsRef: state.segments,
    tripKey: state.trip.join("\u0000")
  };
}

export function diffPlannerState(
  previous: PlannerStateSignature,
  next: PlannerStateSignature
): DirtyFlags {
  const dirty = createDirtyFlags();

  if (previous.tripKey !== next.tripKey || previous.segmentsRef !== next.segmentsRef) {
    dirty.routes = true;
  }

  if (
    previous.tripKey !== next.tripKey ||
    previous.filterKey !== next.filterKey ||
    previous.legKey !== next.legKey ||
    previous.distRef !== next.distRef
  ) {
    dirty.cities = true;
    dirty.labels = true;
  }

  return dirty;
}

export function createDirtyFlags(flags: Partial<DirtyFlags> = {}): DirtyFlags {
  return {
    cities: Boolean(flags.cities),
    frame: Boolean(flags.frame),
    labels: Boolean(flags.labels),
    network: Boolean(flags.network),
    routes: Boolean(flags.routes)
  };
}

export function mergeDirtyFlags(target: DirtyFlags, next: DirtyFlags): void {
  target.cities ||= next.cities;
  target.frame ||= next.frame;
  target.labels ||= next.labels;
  target.network ||= next.network;
  target.routes ||= next.routes;
}

export function hasDirtyFlags(flags: DirtyFlags): boolean {
  return flags.cities || flags.frame || flags.labels || flags.network || flags.routes;
}
