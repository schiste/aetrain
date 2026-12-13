import type { StationHit } from "./surface-hit-test.ts";
import type { PlannerPlace } from "../data/runtime-place-artifacts.ts";
import type { PlannerCity } from "../types/planner-dataset.ts";
import type { PlannerModelMetadata } from "../types/planner-engine.ts";
import { mercatorProject, type MapPoint, type MapSize, type MapView, type WorldPoint } from "./camera-model.ts";
import { buildLandmassPolygons } from "./landmass-model.ts";
import { createListenerRegistry, type ListenerRegistry } from "./listener-registry.ts";
import { createSpatialGrid, type LabelThresholdFn, type SpatialGrid } from "./render-model.ts";
import { DEFAULT_VIEW, OCEAN_FILL_COLOR } from "./surface-constants.ts";
import { diagnostics } from "./surface-diagnostics.ts";
import { createCanvas, createTooltipElement, createZoomControls, readSize } from "./surface-dom.ts";
import { cityRenderPriority, computeEdgeWorldBbox, edgeRenderPriority, isStraightLineSuspect } from "./surface-geometry.ts";
import { createDirtyFlags, createEmptyPlannerState, summarizePlannerRenderState } from "./surface-planner-state.ts";
import type { RailOverview, InfrastructureLayer, CreateCanvasMapSurfaceOptions, DirtyFlags, MapFrame, MapPlannerState, PlannerStateSignature, PointerState, PreparedCity, PreparedEdge, PreparedStation, RenderPlanCache, RenderStats, RouteSegmentRender, ViewChangeListener, VisibleCity, ZoomControls } from "./surface-types.ts";

/**
 * The explicit shared state of one map surface. Every extracted module takes
 * this object instead of closing over a giant factory scope; mutable fields
 * are the former closure `let`s, immutable ones are DOM nodes, prepared scene
 * data and the caller's options.
 */
export interface SurfaceContext {
  // --- caller options (flattened) ---
  readonly cities: PlannerCity[];
  readonly graph: PlannerModelMetadata;
  readonly escapeHtml: (value: unknown) => string;
  readonly formatMinutes: (minutes: number | null | undefined) => string;
  readonly formatPopulation: (population: number) => string;
  readonly labelThreshold: LabelThresholdFn;
  readonly deriveAutoPopThreshold: (zoom: number) => number;
  readonly onCitySelect: ((name: string) => void) | undefined;
  readonly onSegmentSelect: ((segmentIndex: number) => void) | undefined;
  readonly onRenderStatsChange: ((stats: RenderStats) => void) | undefined;

  // --- DOM ---
  readonly mapRoot: HTMLElement;
  readonly scene: HTMLDivElement;
  readonly surfaceRoot: HTMLDivElement;
  readonly backgroundCanvas: HTMLCanvasElement;
  readonly networkCanvas: HTMLCanvasElement;
  readonly cityCanvas: HTMLCanvasElement;
  readonly routeCanvas: HTMLCanvasElement;
  readonly labelsLayer: HTMLDivElement;
  readonly tooltip: HTMLDivElement;
  readonly zoomControls: ZoomControls;
  readonly backgroundContext: CanvasRenderingContext2D;
  readonly networkContext: CanvasRenderingContext2D;
  readonly cityContext: CanvasRenderingContext2D;
  readonly routeContext: CanvasRenderingContext2D;

  // --- prepared scene data ---
  readonly cityWorldById: Map<string, WorldPoint>;
  readonly preparedCities: PreparedCity[];
  readonly preparedStations: PreparedStation[];
  readonly servicePlaces: PlannerPlace[];
  readonly servicePlaceWorld: WorldPoint[];
  readonly registryPlaces: PlannerPlace[];
  readonly registryPlaceWorld: WorldPoint[];
  readonly landmassPolygons: WorldPoint[][][];
  /** Landmass of countries the dataset does not cover (hatched + dimmed). */
  readonly uncoveredLandmassPolygons: WorldPoint[][][];
  readonly edgesByRoute: Pick<ReadonlyMap<string, PreparedEdge>, "get">;
  overview?: RailOverview;
  paintedFrame?: MapFrame;
  transformed?: boolean;
  placesDirty?: boolean;
  infrastructure?: InfrastructureLayer | null;
  readonly edgeRefs: PreparedEdge[];
  readonly viewChangeListeners: Set<ViewChangeListener>;
  readonly labelPool: HTMLDivElement[];

  // --- lifecycle ---
  readonly listeners: ListenerRegistry;
  resizeObserver: ResizeObserver | null;
  stopDprWatch: (() => void) | null;
  disposed: boolean;
  /** Set by the factory to the frame flusher; the scheduler calls it from rAF. */
  flush: () => void;

  // --- mutable state (former closure lets) ---
  /** True once the network carries real, chunk-loaded geometry. */
  networkGeometryLoaded: boolean;
  /** Indexes into servicePlaces that currently sit on a loaded rail route. */
  revealedServicePlaceIndexes: Set<number>;
  camera: MapView;
  semanticZoom: number;
  currentSize: MapSize;
  currentState: MapPlannerState;
  currentSignature: PlannerStateSignature;
  currentFrame: MapFrame | null;
  renderPlanCache: RenderPlanCache | null;
  readonly networkStations: Set<string>;
  lastRenderStats: RenderStats;
  /** Cross-frame label hysteresis: ids of labels placed on the previous frame. */
  previouslyPlacedLabelIds: Set<string>;
  stationHits: StationHit[];
  atlasHits: StationHit[];
  hitGrid: SpatialGrid<VisibleCity>;
  lastVisibleCities: VisibleCity[];
  keyboardNavActive: boolean;
  keyboardFocusedCityId: string | null;
  scheduledFrameId: number;
  pendingReason: string | null;
  pendingDirty: DirtyFlags;
  viewChangeTimeoutId: number;
  zoomSettleTimeoutId: number;
  flight?: { animation: Animation; sample: (t: number) => MapView; duration: number };
  lastHotRenderInfoAt: number;
  lastFrameMetricAt: number;
  emitFrameMetricThisFrame: boolean;
  isZooming: boolean;
  isPanning: boolean;
  panSettleTimeoutId: number;
  pointerState: PointerState | null;
  currentRouteSegments: RouteSegmentRender[];
  lastPointerPoint: MapPoint | null;
  arrivalRing?: HTMLElement;
  lastRoutesFadeTripKey: string;
  pointerOverTooltip: boolean;
  tooltipDismissed: boolean;
  lastTooltipHitKey: string | null;
}

export function createSurfaceContext(options: CreateCanvasMapSurfaceOptions): SurfaceContext {
  const { borderData, cities, stations = [], elementId, graph } = options;
  diagnostics.info("creating canvas map surface", {
    city_count: cities.length,
    station_count: stations.length,
    edge_count: graph.snapshot?.edgeCount ?? graph.edges.length
  });

  const mapRootCandidate = document.getElementById(elementId);
  if (!mapRootCandidate) {
    throw new Error(`Missing map root #${elementId}`);
  }
  const mapRoot: HTMLElement = mapRootCandidate;

  mapRoot.replaceChildren();
  mapRoot.style.position = "relative";
  mapRoot.style.overflow = "hidden";
  mapRoot.style.background = OCEAN_FILL_COLOR;
  mapRoot.style.touchAction = "none";
  mapRoot.style.userSelect = "none";
  // A11y contract: the caller is responsible for providing a #map host
  // element that already declares role / aria-label / aria-keyshortcuts
  // / tabindex (see ae-app.ts ensureShellMarkup). The surface used to
  // setAttribute these here too, which silently overrode the shell's
  // intent — keep the runtime fallback minimal: only fill tabindex when
  // it's missing entirely, so an embedder without a shell still gets a
  // focusable map. Roles + labels are now the shell's job.
  //
  // Keyboard shortcuts wired in surface-input.ts:
  //   Arrow keys  → pan the camera
  //   + / =       → zoom in
  //   - / _       → zoom out
  //   Enter       → select the city under the pointer (if any)
  if (!mapRoot.hasAttribute("tabindex")) {
    mapRoot.tabIndex = 0;
  }

  const listeners = createListenerRegistry();

  const surfaceRoot = document.createElement("div");
  surfaceRoot.className = "aetrain-map-surface";
  surfaceRoot.style.position = "absolute";
  surfaceRoot.style.inset = "0";
  surfaceRoot.style.contain = "layout style paint";
  surfaceRoot.style.cursor = "grab";
  mapRoot.appendChild(surfaceRoot);

  const scene = document.createElement("div");
  scene.className = "rail-scene";
  scene.style.position = "absolute";
  scene.style.inset = "0";
  scene.style.willChange = "transform";
  scene.style.pointerEvents = "none";
  surfaceRoot.appendChild(scene);

  const backgroundCanvas = createCanvas("aetrain-map-canvas background", scene);
  const networkCanvas = createCanvas("aetrain-map-canvas network", scene);
  const cityCanvas = createCanvas("aetrain-map-canvas cities", scene);
  const routeCanvas = createCanvas("aetrain-map-canvas routes", scene);
  const labelsLayer = document.createElement("div");
  labelsLayer.className = "aetrain-map-labels";
  labelsLayer.style.position = "absolute";
  labelsLayer.style.inset = "0";
  labelsLayer.style.pointerEvents = "none";
  labelsLayer.style.contain = "layout style paint";
  labelsLayer.style.transition = "opacity 120ms ease-out";
  labelsLayer.style.willChange = "opacity";
  scene.appendChild(labelsLayer);

  const tooltip = createTooltipElement(surfaceRoot);
  const zoomControls = createZoomControls(surfaceRoot, listeners);

  const backgroundContextOrNull = backgroundCanvas.getContext("2d");
  const networkContextOrNull = networkCanvas.getContext("2d");
  const cityContextOrNull = cityCanvas.getContext("2d");
  const routeContextOrNull = routeCanvas.getContext("2d");
  if (!backgroundContextOrNull || !networkContextOrNull || !cityContextOrNull || !routeContextOrNull) {
    throw new Error("Failed to acquire 2d canvas contexts");
  }

  const cityWorldById = new Map<string, WorldPoint>();
  const preparedCities: PreparedCity[] = cities
    .map((city): PreparedCity => {
      const world = mercatorProject(city.lon, city.lat);
      cityWorldById.set(city.id, world);
      return {
        city,
        renderPriority: cityRenderPriority(city),
        world
      };
    })
    .sort((left, right) => right.renderPriority - left.renderPriority);
  const preparedStations: PreparedStation[] = stations.map((station) => ({
    station,
    world: mercatorProject(station.lon, station.lat)
  }));

  const landmassPolygons: WorldPoint[][][] = buildLandmassPolygons(borderData).map((polygon) =>
    polygon.map((ring) =>
      ring.map((point) => mercatorProject(point.lon, point.lat))
    )
  );
  const coveredCountrySet = new Set(
    (options.coveredCountries ?? []).map((country) => country.trim().toLowerCase())
  );
  const uncoveredLandmassPolygons: WorldPoint[][][] =
    coveredCountrySet.size === 0
      ? []
      : buildLandmassPolygons(
          (borderData ?? []).filter(
            (record) =>
              typeof record?.n === "string" &&
              !coveredCountrySet.has(record.n.trim().toLowerCase())
          )
        ).map((polygon) =>
          polygon.map((ring) => ring.map((point) => mercatorProject(point.lon, point.lat)))
        );
  // Only tile-backed routes need projected bounds and drawing metadata.
  const edgeRefs: PreparedEdge[] = [];
  const prepared = new Map<string, PreparedEdge>();
  const byKey = new Map<string, (typeof graph.edges)[number]>();
  function prepare(edge: (typeof graph.edges)[number]): PreparedEdge | null {
    const fromCity = graph.cityMap[edge.from];
    const toCity = graph.cityMap[edge.to];
    const fromWorld = cityWorldById.get(edge.from);
    const toWorld = cityWorldById.get(edge.to);
    if (!fromCity || !toCity || !fromWorld || !toWorld) {
      return null;
    }

    const geometryWorld: WorldPoint[] | null = !edge.isStubGeometry && edge.geometry && edge.geometry.length >= 3
      ? edge.geometry.map((point) => mercatorProject(point.lon, point.lat))
      : null;
    return {
      from: edge.from,
      to: edge.to,
      fromIndex: edge.fromIndex,
      toIndex: edge.toIndex,
      minutes: edge.minutes,
      key: edge.key,
      fromCity,
      fromWorld,
      geometryWorld,
      worldBbox: computeEdgeWorldBbox(fromWorld, toWorld, geometryWorld),
      renderPriority: edgeRenderPriority(fromCity, toCity),
      isStubGeometry: edge.isStubGeometry === true || !geometryWorld || geometryWorld.length < 3,
      isLowConfidence: !geometryWorld || geometryWorld.length <= 3,
      isStraightLineSuspect: isStraightLineSuspect(fromWorld, toWorld, geometryWorld),
      toCity,
      toWorld
    };
  }
  const edgesByRoute = {
    get(key: string) {
      const current = prepared.get(key);
      if (current) return current;
      const edge = graph.snapshot ? graph.snapshot.lookup(key) : byKey.get(key);
      if (!edge) return;
      const entry = prepare(edge);
      if (!entry) return;
      prepared.set(key, entry);
      edgeRefs.push(entry);
      return entry;
    }
  };
  const networkStations = graph.snapshot?.connected ?? new Set<string>();
  if (!graph.snapshot) for (const edge of graph.edges) {
    byKey.set(edge.key, edge);
    networkStations.add(edge.from);
    networkStations.add(edge.to);
    if (!edge.isStubGeometry && edge.geometry) edgesByRoute.get(edge.key);
  }
  edgeRefs.sort((a, b) => b.renderPriority - a.renderPriority);
  const networkGeometryLoaded = edgeRefs.some(
    (edge) => edge.geometryWorld !== null && edge.geometryWorld.length > 2
  );

  diagnostics.info("prepared map scene data", {
    edge_count: edgeRefs.length,
    landmass_polygon_count: landmassPolygons.length
  });

  const camera: MapView = { ...DEFAULT_VIEW };
  const currentState = createEmptyPlannerState();
  return {
    cities,
    graph,
    escapeHtml: options.escapeHtml,
    formatMinutes: options.formatMinutes,
    formatPopulation: options.formatPopulation,
    labelThreshold: options.labelThreshold,
    deriveAutoPopThreshold: options.deriveAutoPopThreshold,
    onCitySelect: options.onCitySelect,
    onSegmentSelect: options.onSegmentSelect,
    onRenderStatsChange: options.onRenderStatsChange,
    mapRoot,
    surfaceRoot,
    scene,
    backgroundCanvas,
    networkCanvas,
    cityCanvas,
    routeCanvas,
    labelsLayer,
    tooltip,
    zoomControls,
    backgroundContext: backgroundContextOrNull,
    networkContext: networkContextOrNull,
    cityContext: cityContextOrNull,
    routeContext: routeContextOrNull,
    cityWorldById,
    preparedCities,
    preparedStations,
    // Runtime place layers, accumulated as their chunks stream in. World points
    // are projected once on arrival (the same project-once idiom as
    // preparedStations) so the 60fps draw only does world→screen. Parallel
    // arrays keep PlannerPlace metadata addressable by the same index used in
    // the reveal set.
    servicePlaces: [],
    servicePlaceWorld: [],
    registryPlaces: [],
    registryPlaceWorld: [],
    landmassPolygons,
    uncoveredLandmassPolygons,
    edgesByRoute,
    edgeRefs,
    viewChangeListeners: new Set<ViewChangeListener>(),
    labelPool: [],
    listeners,
    resizeObserver: null,
    stopDprWatch: null,
    disposed: false,
    flush: () => undefined,
    networkGeometryLoaded,
    revealedServicePlaceIndexes: new Set<number>(),
    camera,
    semanticZoom: camera.zoom,
    currentSize: readSize(mapRoot),
    currentState,
    currentSignature: summarizePlannerRenderState(currentState),
    currentFrame: null,
    renderPlanCache: null,
    networkStations,
    lastRenderStats: {
      citiesFading: 0,
      culledByFade: 0,
      culledByViewport: 0,
      culledOffNetwork: 0,
      labelCount: 0,
      labelsPackedSticky: 0,
      reachable: 0,
      rendered: 0,
      shown: 0,
      stationsOnNetwork: 0,
      total: cities.length
    },
    previouslyPlacedLabelIds: new Set<string>(),
    stationHits: [],
    atlasHits: [],
    hitGrid: createSpatialGrid<VisibleCity>([]),
    lastVisibleCities: [],
    keyboardNavActive: false,
    keyboardFocusedCityId: null,
    scheduledFrameId: 0,
    pendingReason: null,
    pendingDirty: createDirtyFlags({
      cities: true,
      frame: true,
      labels: true,
      network: true,
      routes: true
    }),
    viewChangeTimeoutId: 0,
    zoomSettleTimeoutId: 0,
    lastHotRenderInfoAt: 0,
    lastFrameMetricAt: 0,
    emitFrameMetricThisFrame: true,
    isZooming: false,
    isPanning: false,
    panSettleTimeoutId: 0,
    pointerState: null,
    currentRouteSegments: [],
    lastPointerPoint: null,
    lastRoutesFadeTripKey: "",
    pointerOverTooltip: false,
    tooltipDismissed: false,
    lastTooltipHitKey: null
  };
}
