// SolidCraft's service worker: the web app keeps working offline and updates itself.
//
// `cargo xtask web-offline` (Trunk's post_build hook) writes the build into the line below: the
// version (workspace version + a hash of every built file) and the files to keep, each with its
// SHA-256, and the same as `build.json` next to it. Files the app only fetches when it needs
// them (the CJK font) aren't kept: they come from the network. Every download is checked
// against its SHA-256: a deployment that lands mid-download (another build's `index.html`) fails
// the download instead of mixing into the kept build. A new build changes this file, so the
// browser installs the new worker, which keeps the new build before taking over.
//
// The compute worker's files (`workers/`, over 100 MB unpacked, used only by Forms checks) are
// kept later: once a page of the build reports that the app has started (index.html), or when a
// page first starts the compute worker, whichever is earlier. On a first visit the browser is
// still compiling the app's wasm, and downloading and hashing both at once ran small devices out of
// memory. A build holding all but those is usable (USABLE): launches start it. Offline, a compute
// worker not kept yet fails to start with a message saying so; one kept is used. Its files, too,
// only go into a build's cache with the SHA-256 that build lists, so builds never mix.
//
// A launch only ever starts a build whose every file is kept, so a half-downloaded update can't
// break it. It asks for `build.json` (waiting at most NAVIGATE_TIMEOUT_MS): offline, slow or
// unchanged, the kept build starts; when a new build is deployed, it is downloaded first
// (waiting at most UPDATE_TIMEOUT_MS; the download goes on in the background after that) and
// started. When the site has no `build.json` (the app was removed), launches go to the network,
// the kept build answering when that fails. So they do when `build.json` is redirected or
// refused (a sign-in in front of the app): the browser then shows the sign-in. Each page then
// gets its files from the build it started (remembered in PAGES), never from another build
// with a file of the same name.
//
// A cache is only deleted when nothing uses it: a download holds its lock (Web Locks, shared,
// in any tab or worker; the browser releases it when the download ends or its worker stops), and
// an open page uses the build it started. Then unfinished downloads are dropped, and so are
// builds replaced by a newer worker (RETIRED). The origin is shared with other apps (github.io)
// and other copies of this one (the release zip works from any path): only caches named after
// this worker's path (CACHE_PREFIX…, PAGES) are ever touched.
//
// Unbuilt (VERSION "dev", as debug builds get it), the worker retires: it drops what a release
// build kept and unregisters, so `trunk serve` after `trunk serve --release --no-autoreload`
// shows the development build. Deploying this file unbuilt switches the worker off for everyone.
/* @build */ const VERSION = "dev", FILES = [];
const RETIRE = VERSION === "dev";

const PATH = new URL(self.registration.scope).pathname;
const CACHE_PREFIX = `solidcraft-app ${PATH} `;
const CACHE = CACHE_PREFIX + VERSION;
/** Which build each open page started: page id → cache name (or NETWORK). */
const PAGES = `solidcraft-app-pages ${PATH}`;
/** A page that came from the network gets its files from there too. */
const NETWORK = "network";
const NAVIGATE_TIMEOUT_MS = 4000;
const UPDATE_TIMEOUT_MS = 20000;
/** The entry that marks a cache as holding its whole build. */
const COMPLETE = "build-complete";
/** The entry that marks a cache as holding all of its build but the files kept later (LATER). */
const USABLE = "build-usable";
/** The entry with a kept build's files and their SHA-256 (for keeping the LATER ones). */
const MANIFEST = "build-files";
/** The files kept once the app has started, not with the rest: the compute worker's. */
const later = (file) => file.startsWith("workers/");
/** What a page sends once the app has started: keep the compute worker's files now. */
const KEEP_LATER = "keep-compute-worker";
/** The entry that marks a build replaced by a newer worker. */
const RETIRED = "build-retired";
/** A page remembered this recently may still be loading (not yet listed among the clients). A slow
 * device can take minutes between the launch's answer and the page appearing; a live page's record is
 * kept for as long as it is listed. */
const PAGE_LOADING_MS = 10 * 60 * 1000;

const url = (file) => new URL(file, self.registration.scope).href;
const has = (name, entry) => caches.match(url(entry), { cacheName: name }).then(Boolean);
/** A kept build's app can start: it holds every file but maybe the LATER ones. */
const usable = async (name) => (await has(name, USABLE)) || has(name, COMPLETE);

/** Run `fn` while using the cache `name`: it isn't deleted meanwhile. */
const using = (name, fn) => navigator.locks.request(name, { mode: "shared" }, fn);

/** Delete the cache `name` if nothing is using it and `unwanted()` (asked once no one can start to) agrees. */
const drop = (name, unwanted) =>
  navigator.locks.request(name, { ifAvailable: true }, async (free) => free && (await unwanted()) && caches.delete(name));

const hex = (buffer) => Array.from(new Uint8Array(buffer), (b) => b.toString(16).padStart(2, "0")).join("");

/** A file's bytes and headers, fetched with HTTP cache mode `mode`; fails unless they are this build's. */
async function download(file, sha256, mode, signal) {
  const response = await fetch(new Request(url(file), { cache: mode }), { signal });
  if (!response.ok) throw new Error(`${file}: HTTP ${response.status}`);
  const body = await response.arrayBuffer();
  if (hex(await crypto.subtle.digest("SHA-256", body)) !== sha256) throw new Error(`${file}: not this build's`);
  return [body, response.headers];
}

/** Downloads in progress, by cache and file: a file asked for twice at once is downloaded once. */
const fetching = new Map();

/** Keep one file of the build in `cache` (named `name`) unless it is there already. */
async function keepFile(name, cache, { file, sha256 }, signal) {
  const key = `${name}\n${file}`;
  const pending = fetching.get(key);
  // Another download of it that failed (it may only have been cancelled with its own batch) is tried again.
  if (pending && (await pending.then(() => true, () => false))) return;
  if (await cache.match(url(file))) return;
  const keeping = (async () => {
    // The browser's HTTP cache first (the page has just loaded most files), which saves asking
    // the server. A copy only counts when its SHA-256 is this build's, so a stale one never mixes
    // builds; anything else is revalidated with the server (`no-cache`).
    const cached = await download(file, sha256, "force-cache", signal).catch(() => null);
    const [body, headers] = cached || (await download(file, sha256, "no-cache", signal));
    await cache.put(url(file), new Response(body, { headers }));
  })();
  fetching.set(key, keeping);
  try {
    await keeping;
  } finally {
    if (fetching.get(key) === keeping) fetching.delete(key);
  }
}

/** Keep `files` in `cache` (named `name`); the first file that fails cancels the others. */
async function keepAll(name, cache, files) {
  const cancel = new AbortController();
  const results = await Promise.allSettled(
    files.map((f) =>
      keepFile(name, cache, f, cancel.signal).catch((error) => {
        cancel.abort();
        throw error;
      }),
    ),
  );
  const failed = results.find((r) => r.status === "rejected");
  if (failed) throw failed.reason;
}

/**
 * Keep every file of a build but the LATER ones (an earlier partial download is resumed, and what a
 * first visit's page already kept is used: index.html puts only files with this build's SHA-256
 * here), marking it USABLE (and COMPLETE when it has no LATER files); resolves to its cache's name.
 */
function keep(version, files) {
  const name = CACHE_PREFIX + version;
  return using(name, async () => {
    const cache = await caches.open(name);
    await cache.delete(url(RETIRED)); // Back in use (a rollback).
    if (await usable(name)) return name;
    await cache.put(url(MANIFEST), new Response(JSON.stringify(files)));
    await keepAll(name, cache, files.filter((f) => !later(f.file)));
    await cache.put(url(USABLE), new Response(version));
    if (!files.some((f) => later(f.file))) await cache.put(url(COMPLETE), new Response(version));
    return name;
  });
}

/** The kept build `name`'s files (MANIFEST), or null. */
async function manifest(name) {
  const response = await caches.match(url(MANIFEST), { cacheName: name });
  return response ? response.json() : null;
}

/** Keep the LATER files of the usable build `name` too, marking it COMPLETE. */
function finish(name) {
  return using(name, async () => {
    if (!(await caches.has(name)) || (await has(name, COMPLETE)) || !(await has(name, USABLE))) return;
    const files = await manifest(name);
    if (!files) return;
    await keepAll(name, await caches.open(name), files);
    await (await caches.open(name)).put(url(COMPLETE), new Response(name.slice(CACHE_PREFIX.length)));
  });
}

const pageEntry = (id) => url(`~page/${encodeURIComponent(id)}`);

/** Remember which build a page started. */
async function started(id, build) {
  if (!id) return;
  const record = JSON.stringify({ build, at: Date.now() });
  await (await caches.open(PAGES)).put(pageEntry(id), new Response(record));
}

/**
 * The build a page started, or null when it was not remembered. Never this worker's build instead:
 * after an update that is another build than the page's, and its files would be mixed into the page.
 */
async function startedBy(id) {
  const response = id ? await caches.match(pageEntry(id), { cacheName: PAGES }) : null;
  return response ? (await response.json()).build : null;
}

/** The builds open pages use (pages closed since are forgotten). */
async function inUse() {
  const open = new Set((await self.clients.matchAll({ includeUncontrolled: true })).map((c) => c.id));
  const pages = await caches.open(PAGES);
  const builds = new Set();
  for (const request of await pages.keys()) {
    const id = decodeURIComponent(request.url.split("~page/")[1] ?? "");
    const record = await pages.match(request).then((r) => r?.json()).catch(() => null);
    if (record && (open.has(id) || Date.now() - record.at < PAGE_LOADING_MS)) builds.add(record.build);
    else await pages.delete(request);
  }
  return builds;
}

/** Drop unfinished downloads nothing is using, and replaced builds no open page uses. */
async function sweep() {
  for (const name of await caches.keys()) {
    if (!name.startsWith(CACHE_PREFIX) || name === CACHE) continue;
    await drop(name, async () => !(await usable(name)) || ((await has(name, RETIRED)) && !(await inUse()).has(name)));
  }
}

self.addEventListener("install", (event) => {
  // Clean up first: a page open for days sees updates (and failed ones) without any launch.
  const install = () => sweep().catch(() => {}).then(() => keep(VERSION, FILES));
  event.waitUntil(RETIRE ? self.skipWaiting() : install().then(() => self.skipWaiting()));
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      if (RETIRE) {
        for (const name of await caches.keys()) if (name.startsWith(CACHE_PREFIX) || name === PAGES) await caches.delete(name);
        return self.registration.unregister();
      }
      const older = (await caches.keys()).filter((name) => name.startsWith(CACHE_PREFIX) && name !== CACHE);
      // Claim first: from the moment this worker is the active one, a page the old worker controlled has
      // no controller until it is claimed, and a request it makes then goes straight to the network, which
      // serves the newest build, not the page's. Nothing slow goes before this.
      await self.clients.claim();
      for (const name of older) await (await caches.open(name)).put(url(RETIRED), new Response(""));
      await sweep();
      // With no earlier build kept, the pages open when the first worker takes over came from the
      // network, and get their files from it. After an update a page with no record is not
      // assumed to be anything: its record may only be late, and the network now serves a newer
      // build than the page's.
      if (!older.length) {
        for (const client of await self.clients.matchAll({ includeUncontrolled: true })) {
          if (!(await startedBy(client.id).catch(() => null))) await started(client.id, NETWORK).catch(() => {});
        }
      }
    })(),
  );
});

// A page's app has started: keep the LATER files of its build and of this worker's.
self.addEventListener("message", (event) => {
  if (RETIRE || event.data !== KEEP_LATER) return;
  event.waitUntil(
    (async () => {
      const build = await startedBy(event.source && event.source.id).catch(() => null);
      for (const name of new Set([build, CACHE])) if (name && name !== NETWORK) await finish(name).catch(() => {});
    })(),
  );
});

/** The promise's value, or null when it fails or takes longer than `ms`. */
function within(ms, promise) {
  return Promise.race([promise.catch(() => null), new Promise((resolve) => setTimeout(resolve, ms, null))]);
}

/** No app is deployed here any more (the server says `build.json` doesn't exist). */
const GONE = "gone";

/** The site wants a sign-in first (`build.json` is redirected, often to another origin, or refused). */
const SIGN_IN = "sign-in";

/** The deployed build's version and files, GONE, SIGN_IN, or null (unknown: offline, failing, invalid). */
async function deployed() {
  // `manual`: a redirect to another origin would only fail (CORS), looking like being offline.
  const response = await fetch(url("build.json"), { cache: "no-cache", redirect: "manual" });
  if (response.type === "opaqueredirect" || response.status === 401 || response.status === 403) return SIGN_IN;
  if (response.status === 404 || response.status === 410) return GONE;
  const build = response.ok ? await response.json() : null;
  const valid = build && typeof build.version === "string" && Array.isArray(build.files);
  return valid && build.files.every((f) => typeof f.file === "string" && typeof f.sha256 === "string") ? build : null;
}

/** Keep the worker alive for `promise` (allowed while the launch is being answered). */
function extend(event, promise) {
  try {
    event.waitUntil(promise.catch(() => {}));
  } catch {
    // The event has ended; the work goes on while the worker runs.
  }
}

/** A launch: the start page of a complete build (whatever query the URL has: `?sample`), and that build. */
async function launch(event) {
  const kept = await caches.match(url("index.html"), { cacheName: CACHE });
  if (!kept) return [await fetch(event.request), NETWORK]; // Nothing kept yet (the first visit).
  extend(event, sweep());
  const build = await within(NAVIGATE_TIMEOUT_MS, deployed());
  if (build === SIGN_IN) return [await fetch(event.request), NETWORK];
  if (build === GONE) {
    const page = await fetch(event.request).catch(() => null);
    return page && page.ok ? [page, NETWORK] : [kept, CACHE];
  }
  if (!build || build.version === VERSION) return [kept, CACHE];
  const download = keep(build.version, build.files);
  extend(event, download);
  const name = await within(UPDATE_TIMEOUT_MS, download);
  const page = name && (await caches.match(url("index.html"), { cacheName: name }));
  return page ? [page, name] : [kept, CACHE];
}

/**
 * A launch that fails unexpectedly still starts the kept build (or asks the network). A newer
 * worker only takes over once the launch has ended, by when its page is remembered (in use).
 */
async function launchOrKept(event) {
  let page, build;
  try {
    [page, build] = await launch(event);
  } catch {
    page = await caches.match(url("index.html"), { cacheName: CACHE }).catch(() => null);
    build = page ? CACHE : NETWORK;
    page = page || (await fetch(event.request));
  }
  await started(event.resultingClientId, build).catch(() => {});
  return page;
}

/** A page's files come from the build it started, else the network. */
async function asset(event) {
  const build = await startedBy(event.clientId).catch(() => null);
  const options = { cacheName: build, ignoreSearch: true };
  if (build && build !== NETWORK) {
    const kept = await caches.match(event.request, options);
    if (kept) return kept;
  }
  // Imports by a dedicated worker can arrive without a page's build record.
  // All three assets share a content digest, so a kept build
  // can answer for that exact bundle without mixing glue and Wasm.
  const prefix = url("workers/");
  const workerFile = event.request.url.startsWith(prefix) && event.request.url.slice(prefix.length).split(/[?#]/)[0];
  if (workerFile && /^[a-f0-9]{64}\/solidcraft-compute-worker(?:_loader\.js|\.js|_bg\.wasm)$/.test(workerFile)) {
    const builds = [];
    for (const name of await caches.keys()) if (name.startsWith(CACHE_PREFIX) && (await usable(name))) builds.push(name);
    builds.sort((a, b) => (b === build) - (a === build)); // The page's own build first.
    for (const name of builds) {
      const part = await caches.match(event.request, { cacheName: name, ignoreSearch: true });
      if (part) return part;
    }
    // Not kept yet (a build keeps them once its app has started): the first use downloads them into
    // a kept build that lists this one, checked against its SHA-256, and keeps the others with it.
    const file = `workers/${workerFile}`;
    for (const name of builds) {
      const entry = (await manifest(name).catch(() => null))?.find((f) => f.file === file);
      if (!entry) continue;
      extend(event, finish(name));
      const part = await using(name, async () => {
        if (!(await caches.has(name))) return null;
        const cache = await caches.open(name);
        await keepFile(name, cache, entry);
        return cache.match(url(file));
      }).catch(() => null);
      if (part) return part;
      return new Response("SolidCraft's compute worker isn't kept for offline use yet. Connect to the internet and try again.", {
        status: 503,
        headers: { "Content-Type": "text/plain" },
      });
    }
    return fetch(event.request);
  }
  // A page whose build is not known, or whose build's copy is gone, would get another build's files
  // (a mixed page that never starts). It fails visibly instead: reloading starts a whole build.
  if (!build || (build !== NETWORK && !(await caches.has(build)))) {
    return new Response("This page's version of the app is no longer kept. Reload the page.", { status: 503, headers: { "Content-Type": "text/plain" } });
  }
  return fetch(event.request);
}

self.addEventListener("fetch", (event) => {
  const request = event.request;
  if (RETIRE || request.method !== "GET" || new URL(request.url).origin !== self.location.origin) return;
  const path = request.url.split(/[?#]/)[0];
  const start = request.mode === "navigate" && (path === url("") || path === url("index.html"));
  event.respondWith(start ? launchOrKept(event) : asset(event));
});
