import type { PlannerPlace } from "../data/runtime-place-artifacts.ts";
import type { PlannerCity, PlannerStation } from "../types/planner-dataset.ts";
import type { PlannerEdge, PlannerModelMetadata, PlannerSegment } from "../types/planner-engine.ts";
import type { MapPoint, MapSize, MapView, ViewportInsets, WorldPoint } from "./camera-model.ts";
import type { RawBorderRecord } from "./landmass-model.ts";
import type { LabelCandidate, LabelThresholdFn, LodProfile, SpatialGrid } from "./render-model.ts";

export interface MapPlannerState {
  distFromLast: Record<string, number>;
  directTimes?: Record<string, number>;
  showTravelTimes?: boolean;
  filterInterest: number;
  filterPop: number;
  legDynMax: number;
  legMax: number;
  legMin: number;
  /** True once the user has touched the population slider/inline-edit. While
   *  false, the dot gate derives its threshold from the live camera zoom via
   *  the injected `deriveAutoPopThreshold`; once true we honour `filterPop`
   *  verbatim and stop auto-driving it from zoom. Mirrors the store's
   *  `popFilterManual` flag (see state/planner-store.ts). */
  popFilterManual: boolean;
  searchQuery: string;
  segments: (PlannerSegment | null)[];
  trip: string[];
}

export type PlannerStateInput = Partial<MapPlannerState>;

export interface RenderStats {
  /** Cities whose fade opacity is strictly between 0 and 1 — i.e. those
   *  mid-ramp during a wheel/pinch gesture. Useful for verifying the fade
   *  band is actually being crossed gradually rather than snapping. */
  citiesFading: number;
  /** Cities culled because their pop-fade opacity reached 0 (below the
   *  bottom of the live fade band). Formerly culledByLod; the LOD city
   *  budget that also fed it is gone, so fade is now the only cause. */
  culledByFade: number;
  culledByViewport: number;
  /** Non-trip, non-focused cities that cleared the pop/interest sliders but
   *  are hidden because none of their rail edges are in the viewport. The
   *  network-anchoring gate; a spike means the sliders would surface more
   *  dots than the visible network supports. */
  culledOffNetwork: number;
  labelCount: number;
  /** Of the placed labels, how many were re-placed from the previous
   *  frame's sticky set (hysteresis-preserved). The remainder = new entries
   *  picked up this frame. */
  labelsPackedSticky: number;
  reachable: number;
  rendered: number;
  shown: number;
  /** Distinct cities that are stations on at least one in-viewport rail edge
   *  — the candidate pool the dot gate draws from. Makes the always-on
   *  network observable: drawn_edges and this should move together. */
  stationsOnNetwork: number;
  total: number;
}

export interface MarkerStyle {
  color: string;
  fillColor: string;
  fillOpacity: number;
  opacity: number;
  radius: number;
  weight: number;
}

export interface VisibleCity extends MapPoint {
  city: PlannerCity;
  /** Smoothstepped fade opacity in [0, 1] for the current frame. Trip /
   *  keyboard-focused cities pin to 1; everyone else ramps with
   *  `cityPopFadeOpacity(city.pop, popThreshold, fadeRatio)` as the
   *  live-zoom-derived population threshold slides past the city. */
  fadeOpacity: number;
  inTrip: boolean;
  inRoutePath: boolean;
  radius: number;
  style: MarkerStyle;
  travelTime: number | undefined;
}

export interface InternalLabelCandidate extends LabelCandidate {
  /** Inherited from the parent VisibleCity's fadeOpacity so the label ramps
   *  in sync with its dot during a zoom gesture. Required (not optional) so
   *  the apply path doesn't need null checks per frame. */
  fadeOpacity: number;
  priority: number;
}

export interface PlannerStateSignature {
  distRef: unknown;
  filterKey: string;
  legKey: string;
  segmentsRef: unknown;
  tripKey: string;
}

export interface DirtyFlags {
  cities: boolean;
  frame: boolean;
  labels: boolean;
  network: boolean;
  routes: boolean;
}

export interface MapFrame {
  camera: MapView;
  cameraWorld: WorldPoint;
  key: string;
  lod: LodProfile;
  pixelRatio: number;
  projectCity(city: PlannerCity): MapPoint;
  projectWorld(worldPoint: WorldPoint): MapPoint;
  size: MapSize;
  zoom: number;
  /** The visible map area expressed in mercator world space, padded by
   *  the LOD's networkPadding. Lets per-edge bbox culling skip the
   *  expensive frame.projectWorld() pass for off-screen edges. */
  viewportWorldBbox: WorldBoundingBox;
}

export interface RenderPlan {
  hitGrid: SpatialGrid<VisibleCity>;
  labels: InternalLabelCandidate[];
  stats: RenderStats;
  visibleCities: VisibleCity[];
}

export interface RenderPlanCache {
  distRef: unknown;
  filterKey: string;
  frameKey: string;
  includeLabels: boolean;
  legKey: string;
  plan: RenderPlan;
  tripKey: string;
}

export interface PointerState {
  touch: boolean;
  second?: { id: number; lastPoint: MapPoint };
  dragDistance: number;
  id: number;
  lastPoint: MapPoint;
  moved: boolean;
}

/** A trip segment as rendered on the routes canvas. Cached after each
 *  draw so the pointer-move hover hit-test can address segments
 *  without re-projecting their geometry. */
export interface RouteSegmentRender {
  /** Zero-based index in state.segments — segment i covers
   *  trip[i] → trip[i+1]. */
  index: number;
  from: string;
  to: string;
  minutes: number;
  /** Projected polyline in screen-space pixels. */
  points: MapPoint[];
  /** Arc-length midpoint of the polyline, used to anchor the duration
   *  badge and as the tooltip anchor on hover. */
  midpoint: MapPoint;
}

export interface PreparedCity {
  city: PlannerCity;
  renderPriority: number;
  world: WorldPoint;
}

export interface PreparedStation {
  station: PlannerStation;
  world: WorldPoint;
}

export interface WorldBoundingBox {
  minX: number;
  maxX: number;
  minY: number;
  maxY: number;
}

export interface PreparedEdge {
  /** Immutable planner array last projected, replaced on each tile upgrade. */
  projectedSource?: PlannerEdge["geometry"];
  from: string;
  to: string;
  fromIndex: number;
  toIndex: number;
  minutes: number;
  key: string;
  fromCity: PlannerCity;
  toCity: PlannerCity;
  fromWorld: WorldPoint;
  toWorld: WorldPoint;
  geometryWorld: WorldPoint[] | null;
  /** Bounding box of the polyline (fromWorld, toWorld, plus geometry
   *  points if any) in mercator world space. Lets the network draw skip
   *  per-edge projection for edges entirely outside the viewport — a
   *  cheap pre-cull before frame.projectWorld() and the screen-space
   *  polyline test. Recomputed when geometry is augmented. */
  worldBbox: WorldBoundingBox;
  renderPriority: number;
  /** Sparse but non-collinear full-detail tracks get a lighter stroke. */
  isLowConfidence: boolean;
  /** True when the planner edge was tagged at the dataset boundary as a
   *  synthesized 2-point endpoint stub (no chunk-backed polyline yet).
   *  The background draw skips these entirely so we never render grey
   *  straight-line edges that imply geometric authority the data
   *  doesn't have. Flipped to false in-place when augmentGeometry
   *  upgrades the edge with real chunk geometry. Distinct from
   *  isStraightLineSuspect: a stub is a known absence of data; a
   *  suspect is real geometry that happens to be near-collinear. */
  isStubGeometry: boolean;
  /** True when the edge has real geometry but it's BOTH long enough to
   *  span a real region (chord > STRAIGHT_LINE_MIN_CHORD_WORLD ≈ 130 km
   *  at 50°N) AND near-collinear (path/chord ratio < STRAIGHT_LINE_MAX_PATH_CHORD_RATIO).
   *  Used as a *low-confidence hint* (dotted/thin stroke) rather than a
   *  hard cull — long flat HSR corridors deserve to be drawn, just
   *  honestly. Cached at prep time, re-evaluated on geometry augment. */
  isStraightLineSuspect: boolean;
}

export interface ZoomControls {
  root: HTMLDivElement;
  zoomIn: HTMLButtonElement;
  zoomOut: HTMLButtonElement;
}

export type ViewChangeListener = (view: MapView) => void;

export interface CreateCanvasMapSurfaceOptions {
  borderData: RawBorderRecord[] | null | undefined;
  cities: PlannerCity[];
  stations?: PlannerStation[];
  elementId: string;
  escapeHtml: (value: unknown) => string;
  formatMinutes: (minutes: number | null | undefined) => string;
  formatPopulation: (population: number) => string;
  graph: PlannerModelMetadata;
  labelThreshold: LabelThresholdFn;
  /** Maps the *live* camera zoom to a population threshold (in thousands)
   *  for the auto-driven city dot gate. Injected (like `labelThreshold`) so
   *  the renderer never imports the product's population curve directly; the
   *  shell wires in `state/auto-pop-scale.ts#derivePopThresholdForZoom`. Only
   *  consulted while `popFilterManual` is false. */
  deriveAutoPopThreshold: (zoom: number) => number;
  onCitySelect?: (name: string) => void;
  /**
   * Fired when the user clicks an existing trip segment on the routes
   * layer (segments only exist for trip.length >= 2). The shell uses
   * this to trigger the "insert between" UX, with `segmentIndex` being
   * the zero-based index in state.segments; the inserted stop lands at
   * trip index segmentIndex + 1.
   */
  onSegmentSelect?: (segmentIndex: number) => void;
  onRenderStatsChange?: (stats: RenderStats) => void;
  /**
   * Country labels (matching the `n` field of `borderData`) the dataset
   * covers. Countries in `borderData` that are NOT listed get a dimmed,
   * hatched fill so "no data here yet" reads differently from "no network".
   * Omit (or pass an empty list) to draw every country the same.
   */
  coveredCountries?: readonly string[];
}

export interface FitBoundsOptions {
  /** Pixels kept free on each side (defaults to 48 all round). */
  insets?: Partial<ViewportInsets>;
  /** Animate the move. Ignored (instant) under prefers-reduced-motion. */
  animate?: boolean;
  /** Upper zoom limit, so tiny extents do not zoom to street level. */
  maxZoom?: number;
}

export interface MapViewportBounds {
  west: number;
  south: number;
  east: number;
  north: number;
}

export interface InfrastructureLayer {
  stations?: { name: string; world: WorldPoint; selected: boolean; select?: () => void }[];
  path: Path2D;
  scale: number;
}

export interface CanvasMapSurface {
  setInfrastructure(layer: InfrastructureLayer | null): void;
  /** `cityId` is the canonical city id. */
  flyToCity(cityId: string): void;
  getViewState(): MapView;
  /** Frame a lat/lon box in the visible map area. Respects reduced motion. */
  fitBounds(bounds: MapViewportBounds, options?: FitBoundsOptions): void;
  /** Returns the visible map area as a lat/lon bounding box. Used by
   *  the deferred-geometry stub to fetch only chunks whose bbox
   *  intersects what the user is looking at (once the backend ships
   *  per-chunk bboxes). */
  getViewportBounds(): MapViewportBounds;
  render(nextState: PlannerStateInput): RenderStats;
  /**
   * Re-project edge geometries from the underlying PlannerModelMetadata.edges
   * array. Called after a deferred-load augmentGeometry pass so the
   * background network and prepared route polylines pick up curves without
   * a full surface rebuild — and crucially without resetting the camera.
   */
  refreshGeometry(changed?: PlannerEdge[]): void;
  /**
   * Append a streamed chunk of service-places (replacement-bus stops) and
   * recompute which of them sit on a loaded rail route. Called once per chunk
   * as the service-places layer streams in; the reveal is recomputed off the
   * render path, so callers can fire this freely as chunks land.
   */
  setServicePlaceChunk(places: readonly PlannerPlace[]): void;
  /**
   * Replace the registry-place layer (the standalone authority municipalities
   * with no linked city). Unlike service-places these reveal unconditionally
   * and arrive as a single short layer, so this replaces rather than appends.
   */
  setRegistryPlaces(places: readonly PlannerPlace[]): void;
  setViewState(viewState: MapView | null | undefined): void;
  subscribeViewChange(listener: ViewChangeListener): () => void;
  /**
   * Tear the surface down: removes every listener (wheel, pointer, keyboard,
   * resize, devicePixelRatio), disconnects the ResizeObserver, cancels all rAF
   * loops and timers, and drops view-change subscriptions. Idempotent.
   */
  dispose(): void;
}
