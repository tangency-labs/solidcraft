// SolidCraft's service worker: the web app keeps working offline and updates itself.
//
// `cargo xtask web-offline` (Trunk's post_build hook) writes the build into the line below: the
// version (workspace version + a hash of every built file) and the files to keep, each with its
// SHA-256, and the same as `build.json` next to it. Files the app only fetches when it needs
// them (the CJK font) aren't kept: they come from the network. Every download is checked
// against its SHA-256: a deployment that lands mid-download (another build's `index.html`) fails
// the download instead of mixing into the kept build. A new build changes this file, so the
// browser installs the new worker, which keeps the whole new build before taking over.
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
/* @build */ const VERSION = "dev", FILES = [], LOCALES = [];
const RETIRE = VERSION === "dev";

const PATH = new URL(self.registration.scope).pathname;
const CACHE_PREFIX = `solidcraft-app ${PATH} `;
const CACHE = CACHE_PREFIX + VERSION;
/** Which build each open page started: page id → cache name (or NETWORK). */
const PAGES = `solidcraft-app-pages ${PATH}`;
/** Non-English locale tables the user has fetched, so offline starts and updates keep them. */
const CHOSEN_LOCALES = `solidcraft-app-locales ${PATH}`;
/** A page that came from the network gets its files from there too. */
const NETWORK = "network";
const NAVIGATE_TIMEOUT_MS = 4000;
const UPDATE_TIMEOUT_MS = 20000;
/** The entry that marks a cache as holding its whole build. */
const COMPLETE = "build-complete";
/** The entry that marks a build replaced by a newer worker. */
const RETIRED = "build-retired";
/** The entry inside a build's cache holding that build's `locales` SHA-256 list. */
const BUILD_LOCALES = "build-locales";
/** A page remembered this recently may still be loading (not yet listed among the clients). A slow
 * device can take minutes between the launch's answer and the page appearing; a live page's record is
 * kept for as long as it is listed. */
const PAGE_LOADING_MS = 10 * 60 * 1000;

const url = (file) => new URL(file, self.registration.scope).href;
const has = (name, entry) => caches.match(url(entry), { cacheName: name }).then(Boolean);
/** A kept build holds its whole app: COMPLETE, or kept by an earlier worker that left the separate
 * Forms worker's files for later ("build-usable"); this build has none. */
const whole = async (name) => (await has(name, COMPLETE)) || has(name, "build-usable");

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

const localeEntry = (file) => url(`~locale/${encodeURIComponent(file)}`);

/** Relative paths (`locales/<id>.tbl.z`) of non-English catalogs this browser has chosen. */
async function chosenLocales() {
  const store = await caches.open(CHOSEN_LOCALES);
  const out = [];
  for (const request of await store.keys()) {
    const file = decodeURIComponent(request.url.split("~locale/")[1] ?? "");
    if (file.startsWith("locales/") && file.endsWith(".tbl.z")) out.push(file);
  }
  return out;
}

/** Remember a locale table so future offline launches and build updates keep it. */
async function rememberLocale(file) {
  await (await caches.open(CHOSEN_LOCALES)).put(localeEntry(file), new Response("1"));
}

/** Relative `locales/...tbl.z` path when `requestUrl` asks for a staged locale table, else null. */
function localePathOf(requestUrl) {
  const base = url("locales/");
  const clean = requestUrl.split(/[?#]/)[0];
  if (!clean.startsWith(base)) return null;
  const rel = "locales/" + clean.slice(base.length);
  return rel.endsWith(".tbl.z") && !rel.includes("..") ? rel : null;
}

/** Lookup the expected SHA-256 for `file` in `build`'s cached locale list (or this worker's). */
async function localeDigest(build, file) {
  let list = build === CACHE ? LOCALES : null;
  if (!list && build && build !== NETWORK) {
    const resp = await caches.match(url(BUILD_LOCALES), { cacheName: build }).catch(() => null);
    list = resp ? await resp.json().catch(() => null) : null;
  }
  if (!Array.isArray(list)) return null;
  const entry = list.find((item) => item && item.file === file);
  return entry && typeof entry.sha256 === "string" ? entry.sha256 : null;
}

/**
 * Keep every file of a build (plus any non-English locale tables this browser already chose,
 * verified against this build's own `locales` SHA-256 list); resolves to its cache's name.
 * The first file that fails cancels the others.
 */
function keep(version, files, locales = []) {
  const name = CACHE_PREFIX + version;
  return using(name, async () => {
    const cache = await caches.open(name);
    await cache.delete(url(RETIRED)); // Back in use (a rollback).
    const localeList = Array.isArray(locales) ? locales : [];
    const chosen = await chosenLocales().catch(() => []);
    const neededLocales = localeList.filter((entry) => chosen.includes(entry.file));
    const allFiles = neededLocales.length ? files.concat(neededLocales) : files;
    if (await has(name, COMPLETE)) {
      let missing = false;
      for (const { file } of neededLocales) {
        if (!(await cache.match(url(file)))) {
          missing = true;
          break;
        }
      }
      if (!missing) return name;
    }
    if (localeList.length) {
      await cache.put(url(BUILD_LOCALES), new Response(JSON.stringify(localeList)));
    }
    const cancel = new AbortController();
    const results = await Promise.allSettled(
      allFiles.map(async ({ file, sha256 }) => {
        try {
          if (await cache.match(url(file))) return;
          // The browser's HTTP cache first (the page has just loaded most files), which saves asking
          // the server. A copy only counts when its SHA-256 is this build's, so a stale one never mixes
          // builds; anything else is revalidated with the server (`no-cache`).
          const cached = await download(file, sha256, "force-cache", cancel.signal).catch(() => null);
          const [body, headers] = cached || (await download(file, sha256, "no-cache", cancel.signal));
          await cache.put(url(file), new Response(body, { headers }));
        } catch (error) {
          cancel.abort();
          throw error;
        }
      }),
    );
    const failed = results.find((r) => r.status === "rejected");
    if (failed) throw failed.reason;
    await cache.put(url(COMPLETE), new Response(version));
    return name;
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
    await drop(name, async () => !(await whole(name)) || ((await has(name, RETIRED)) && !(await inUse()).has(name)));
  }
}

self.addEventListener("install", (event) => {
  // Clean up first: a page open for days sees updates (and failed ones) without any launch.
  const install = () => sweep().catch(() => {}).then(() => keep(VERSION, FILES, LOCALES));
  event.waitUntil(RETIRE ? self.skipWaiting() : install().then(() => self.skipWaiting()));
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      if (RETIRE) {
        for (const name of await caches.keys()) {
          if (name.startsWith(CACHE_PREFIX) || name === PAGES || name === CHOSEN_LOCALES) await caches.delete(name);
        }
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
  const localesValid = build && (build.locales === undefined || (Array.isArray(build.locales) && build.locales.every((f) => typeof f.file === "string" && typeof f.sha256 === "string")));
  return valid && localesValid && build.files.every((f) => typeof f.file === "string" && typeof f.sha256 === "string") ? build : null;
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
  const download = keep(build.version, build.files, build.locales || []);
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

/** A page's files (and its workers') come from the build it started, else the network. */
async function asset(event) {
  const build = await startedBy(event.clientId).catch(() => null);
  // A dedicated worker a page starts (the Forms compute worker, which runs the page's own wasm) gets
  // its files from the page's build too.
  if (event.request.destination === "worker" && event.resultingClientId && build) await started(event.resultingClientId, build).catch(() => {});
  const options = { cacheName: build, ignoreSearch: true };
  if (build && build !== NETWORK) {
    const kept = await caches.match(event.request, options);
    if (kept) return kept;
  }
  // A worker whose page isn't known (a browser that doesn't say which worker a worker script
  // starts): this service worker's build's copy, else the network. The app's script is named after
  // its contents, so its copy is the page's own.
  if (!build && (await self.clients.get(event.clientId).catch(() => null))?.type === "worker") {
    return (await caches.match(event.request, { cacheName: CACHE, ignoreSearch: true })) || fetch(event.request);
  }
  // A page whose build is not known, or whose build's copy is gone, would get another build's files
  // (a mixed page that never starts). It fails visibly instead: reloading starts a whole build.
  if (!build || (build !== NETWORK && !(await caches.has(build)))) {
    return new Response("This page's version of the app is no longer kept. Reload the page.", { status: 503, headers: { "Content-Type": "text/plain" } });
  }
  const localeFile = localePathOf(event.request.url);
  if (localeFile) {
    const response = await fetch(event.request);
    if (response.ok) {
      const targetCache = build === NETWORK ? CACHE : build;
      const expected = await localeDigest(targetCache, localeFile).catch(() => null);
      const body = await response.arrayBuffer();
      const digestOk = !expected || hex(await crypto.subtle.digest("SHA-256", body)) === expected;
      if (digestOk) {
        await rememberLocale(localeFile).catch(() => {});
        if (await caches.has(targetCache)) {
          await using(targetCache, async () => {
            if (await caches.has(targetCache)) {
              const cache = await caches.open(targetCache);
              await cache.put(url(localeFile), new Response(body.slice(0), { headers: response.headers }));
            }
          }).catch(() => {});
        }
      }
      return new Response(body, { status: response.status, statusText: response.statusText, headers: response.headers });
    }
    return response;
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
