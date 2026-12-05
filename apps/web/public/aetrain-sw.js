/**
 * Aetrain service worker.
 *
 * Cache strategy:
 *   - cache-first for /assets/<hash>.{js,css,wasm} — Vite emits content-
 *     hashed filenames so entries are immutable for their lifetime.
 *   - dataset artifacts live under `<data root>/datasets/...` where the data
 *     root is same-origin (/data/...) or the public R2 origin (cross-origin,
 *     CORS-enabled, so responses are cacheable and non-opaque):
 *       * `datasets/current.json` is the mutable pointer: network-first with
 *         a cache fallback, so a deploy/publish is picked up immediately and
 *         the app still boots offline.
 *       * `datasets/<dataset_version>/...` is immutable: cache-first in a
 *         cache keyed by the dataset version taken from the URL itself. When
 *         the page reports the active version (DATASET_VERSION message) every
 *         other version's cache is dropped.
 *   - legacy flat same-origin /data/... artifacts (local pipeline output with
 *     no pointer) keep the previous behaviour: cache-first keyed by the
 *     version the page last reported.
 *   - network-first for index.html — users always get the latest shell so
 *     a deploy never strands them on a cached HTML referencing pruned
 *     assets.
 *   - default for everything else — leave it to the network.
 *
 * The file is plain JS on purpose: it must be deployable from /aetrain-sw.js
 * with no build step. Keep it self-contained.
 */

/* eslint-disable no-restricted-globals */

const SW_VERSION = "ae-sw-v2";
const SW_FAMILY_PREFIX = "ae-sw-";
const ASSET_CACHE = `${SW_VERSION}::assets`;
const HTML_CACHE = `${SW_VERSION}::html`;
const POINTER_CACHE = `${SW_VERSION}::pointer`;
const DATA_CACHE_PREFIX = `${SW_VERSION}::data::`;

// `<anything>/datasets/current.json` and `<anything>/datasets/<version>/<file>`.
const POINTER_PATH = /\/datasets\/current\.json$/;
const VERSIONED_PATH = /\/datasets\/([^/]+)\/.+$/;

let activeDataVersion = null;

self.addEventListener("install", (event) => {
  // Activate immediately so the new SW takes over without a manual reload.
  event.waitUntil(self.skipWaiting());
});

self.addEventListener("activate", (event) => {
  event.waitUntil((async () => {
    await self.clients.claim();
    // Drop caches from older SW generations (any `ae-sw-*` cache whose prefix
    // is not the current version). Current-generation data caches are pruned
    // when the page reports the active dataset version.
    const cacheNames = await caches.keys();
    await Promise.all(
      cacheNames.map(async (name) => {
        if (name.startsWith(SW_FAMILY_PREFIX) && !name.startsWith(`${SW_VERSION}::`)) {
          await caches.delete(name);
        }
      })
    );
  })());
});

self.addEventListener("message", (event) => {
  const data = event.data || {};
  if (data.type === "DATASET_VERSION" && typeof data.version === "string") {
    if (data.version !== activeDataVersion) {
      activeDataVersion = data.version;
      event.waitUntil(pruneStaleDataCaches(dataCacheName(data.version)));
    }
  } else if (data.type === "SKIP_WAITING") {
    self.skipWaiting();
  }
});

self.addEventListener("fetch", (event) => {
  const request = event.request;
  if (request.method !== "GET") {
    return;
  }

  let url;
  try {
    url = new URL(request.url);
  } catch {
    return;
  }

  const sameOrigin = url.origin === self.location.origin;

  // Dataset requests may be cross-origin (R2). Matched by path shape only,
  // and only over https or same-origin; the page's CSP connect-src already
  // limits which origins it can reach.
  if (isDatasetPointer(url, sameOrigin)) {
    event.respondWith(networkFirst(request, POINTER_CACHE));
    return;
  }
  const version = datasetVersionFromUrl(url, sameOrigin);
  if (version !== null) {
    event.respondWith(cacheFirst(request, dataCacheName(version)));
    return;
  }

  // Everything below is same-origin only.
  if (!sameOrigin) {
    return;
  }

  if (isAssetRequest(url)) {
    event.respondWith(cacheFirst(request, ASSET_CACHE));
    return;
  }

  if (isLegacyDataRequest(url)) {
    event.respondWith(cacheFirst(request, dataCacheName(activeDataVersion || "legacy")));
    return;
  }

  if (isHtmlNavigation(request, url)) {
    event.respondWith(networkFirst(request, HTML_CACHE));
    return;
  }
});

function dataCacheName(version) {
  return `${DATA_CACHE_PREFIX}${version}`;
}

function isDatasetPointer(url, sameOrigin) {
  if (!sameOrigin && url.protocol !== "https:") {
    return false;
  }
  return POINTER_PATH.test(url.pathname);
}

/** The dataset version in an immutable artifact URL, or null. */
function datasetVersionFromUrl(url, sameOrigin) {
  if (!sameOrigin && url.protocol !== "https:") {
    return null;
  }
  if (POINTER_PATH.test(url.pathname)) {
    return null;
  }
  const match = VERSIONED_PATH.exec(url.pathname);
  return match ? decodeURIComponent(match[1]) : null;
}

function isAssetRequest(url) {
  return url.pathname.startsWith("/assets/");
}

function isLegacyDataRequest(url) {
  return url.pathname.startsWith("/data/");
}

function isHtmlNavigation(request, url) {
  if (request.mode === "navigate") {
    return true;
  }
  if (request.destination === "document") {
    return true;
  }
  // Treat the bare root and explicit index.html requests as the shell.
  if (url.pathname === "/" || url.pathname === "/index.html") {
    return true;
  }
  return false;
}

async function cacheFirst(request, cacheName) {
  const cache = await caches.open(cacheName);
  const cached = await cache.match(request);
  if (cached) {
    return cached;
  }
  try {
    const response = await fetch(request);
    if (response && response.ok && response.type !== "opaque") {
      cache.put(request, response.clone()).catch(() => undefined);
    }
    return response;
  } catch {
    // Last resort: surface a useful 504 instead of throwing into the page.
    return new Response("Service unavailable", {
      status: 504,
      statusText: "Gateway Timeout",
      headers: { "Content-Type": "text/plain" }
    });
  }
}

async function networkFirst(request, cacheName) {
  const cache = await caches.open(cacheName);
  try {
    const response = await fetch(request);
    if (response && response.ok && response.type !== "opaque") {
      cache.put(request, response.clone()).catch(() => undefined);
    }
    return response;
  } catch (error) {
    const cached = await cache.match(request);
    if (cached) {
      return cached;
    }
    throw error;
  }
}

async function pruneStaleDataCaches(keepName) {
  const cacheNames = await caches.keys();
  await Promise.all(
    cacheNames.map(async (name) => {
      if (name.startsWith(DATA_CACHE_PREFIX) && name !== keepName) {
        await caches.delete(name);
      }
    })
  );
}
