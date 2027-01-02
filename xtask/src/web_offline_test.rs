//! `cargo xtask web-offline-test [--site DIR]`: prove that the web app works offline and updates.
//!
//! Serves six release builds, a site without the app and a development build at
//! `/solidcraft/app/` (as on GitHub Pages, with its 10-minute HTTP caching) from a local server
//! that can also act offline, flaky, hung or mid-deployment, or hold chosen responses until the
//! test lets them go (nothing here depends on how fast the network or the machine is), plus another copy of the app at
//! `/solidcraft/elsewhere/` on the same origin, and drives headless Chrome through the DevTools
//! protocol through these steps (twenty-two page launches, which failures are numbered by):
//!
//! 1. online, build v1: the page loads, the service worker takes over and keeps every file; the
//!    app's wasm, which the browser's HTTP cache can't hold, is downloaded once (by the page);
//! 2. offline: v1 starts from the kept copy, including its compute worker (the real
//!    `compute-worker.js`, running the page's own script and wasm);
//! 3. the other copy (build v2) is opened and kept; offline, v1 still starts (copies at
//!    different paths keep their own builds);
//! 4. build v2 deployed, but only `build.json` and `sw.js` download: v1 still starts (never a
//!    page whose code can't be fetched);
//! 5. the same for build v3: v1 starts, and v2's unfinished download is dropped (failed updates
//!    don't pile up);
//! 6. build v2 deployed again: its page fails at once while its other files are held back:
//!    v1 starts, and once they are let go its download doesn't stay in progress (so it can be
//!    dropped);
//! 7. v3's files download, but v4 is deployed meanwhile (its `index.html` comes): v1 starts, and
//!    v3 isn't marked complete (a kept build never mixes deployments);
//! 8. online: the first launch already gets v3 (resuming its download), and only v3 stays kept;
//! 9. offline: v3 starts;
//! 10. network hangs: after waiting for it a few seconds, v3 starts from the kept copy;
//! 11. build v4 deployed, but the check for it is held back while v4's worker takes over (as
//!     when another tab updates, which starts once the launch is waiting for the check): the kept
//!     v3 starts and can still start its own worker, its copy retired but not deleted;
//! 12. no open page uses the retired copies any more: a launch (v4) deletes them;
//! 13. build v5's worker downloads, its files held back by the server, while a launch finds v6
//!     deployed and downloads it: v6 starts, v5's download (let go afterwards) isn't dropped
//!     from under its worker, then v6's worker takes over;
//! 14. with no launch in between (a page left open), updates to v2 and then v3 both fail: the
//!     second one's install drops the first's unfinished download;
//! 15. the app removed (no `sw.js`, no `build.json`): the site's page starts, from the network;
//! 16. nothing deployed at all (every file 404): v6 starts from the kept copy;
//! 17. offline: v6 still starts from the kept copy;
//! 18. a development build (`trunk serve`) on the same origin: it starts (no `build.json`)
//!     while the worker retires, dropping everything kept;
//! 19. the development build starts, from the network, with no worker;
//! 20. a sign-in in front of the app (everything redirects to another origin) while v6 is kept:
//!     the launch shows the sign-in page, not the kept v6.
//!
//! Last, the page's own loading screen, with a wasm whose download breaks off halfway: twice, and
//! the page puts the file together from the next download; every time, and it says so and offers
//! **Try again**, which starts it once the network is back; and once with the file then gone from the
//! server, and it says that instead.
//!
//! The site is a small stand-in app (default) or a real web build (`--site dist/web`, after
//! `trunk build --release`); a real build must hold the `sw.js` and `build.json` the generator
//! writes for its files. Each build then gets its own `sw.js` and `build.json` from
//! `cargo xtask web-offline`'s generator and a `data-build` marker on `<html>`. Chrome comes from
//! `CHROME` or the usual install locations; `cargo xtask ci` skips this test when there is none.
//!
//! A real build's copies each get a file of their own, as successive deployments have files
//! named differently.
//!
//! The stand-in app has a content-named script, a wasm the page fetches itself (served `no-store`),
//! a `shared.js` whose name is the same in every build (a page must get its own build's), more files under `icons/` than the browser asks for
//! at once, and an on-demand file under `fonts/` (not kept). Builds v1, v3 and v4 also have the
//! app's compute worker: the real `compute-worker.js` and a script and wasm for it to run, named
//! the same in each of them (a worker must get its page's build's, as the page does).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::web_offline;

const PREFIX: &str = "/solidcraft/app/";
/// Another copy of the app on the same origin.
const ELSEWHERE: &str = "/solidcraft/elsewhere/";
/// How long one launch may take (a real build compiles ~30 MB of wasm). Generous: the CI
/// runners that take fork pull requests run several jobs per machine under gVisor, where one
/// launch has taken over 90 s.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(240);
/// sw.js's NAVIGATE_TIMEOUT_MS, less a margin: a hung network is waited for at least this long.
const SLOW_NETWORK_WAIT: Duration = Duration::from_secs(3);
/// Where Mode::SignIn redirects to (on `localhost`: another origin than the 127.0.0.1 app).
const SIGN_IN: &str = "/sign-in";
/// How many requests Chrome sends to one server at a time over HTTP/1.1; the rest wait for a
/// free connection.
const CONNECTIONS_PER_SERVER: usize = 6;

/// Exercise the real browser build's command bridge, using the same Chrome harness as the offline test.
pub fn run_api(site: &str, smoke: bool) -> Result<(), String> {
    let site = std::fs::canonicalize(site).map_err(|e| format!("{site}: {e}; build apps/solidcraft-web with trunk first"))?;
    if !site.join("index.html").is_file() {
        return Err(format!("{}: index.html missing; build apps/solidcraft-web with trunk first", site.display()));
    }
    let chrome = find_chrome().ok_or("web-api-test: Chrome not found (set CHROME to its executable)")?;
    let work = TempDir::new()?;
    let server = Server::start(site.clone())?;
    server.set(Mode::Serve(site));
    let browser = Chrome::launch(&chrome, &work.0.join("profile"))?;
    let mut cdp = browser.connect()?;
    let downloads = work.0.join("downloads");
    std::fs::create_dir_all(&downloads).map_err(|e| e.to_string())?;
    cdp.call("Browser.setDownloadBehavior", json!({"behavior": "allow", "downloadPath": &downloads}))?;
    if smoke {
        return smoke_test(&mut cdp, server.port, &downloads);
    }
    cdp.call("Emulation.setDeviceMetricsOverride", json!({"width": 1280, "height": 900, "deviceScaleFactor": 1, "mobile": false}))?;
    // The page has the keyboard, as a tab the user is looking at does (for KEYS_TEST).
    cdp.call("Emulation.setFocusEmulationEnabled", json!({"enabled": true}))?;
    // Use the app's normal backend selection, including WebGPU where available.
    cdp.call("Page.navigate", json!({"url": format!("http://127.0.0.1:{}{PREFIX}", server.port)}))?;
    wait_for(&mut cdp, "!!window.solidcraft && !document.getElementById('solidcraft_loading')", "the browser API is ready", |v| v == true)?;
    println!("web-api-test: mouse buttons: {}", mouse_test(&mut cdp)?);
    let result = cdp.eval(API_TEST)?;
    let path = downloads.join("Untitled-view.dxf");
    let started = Instant::now();
    loop {
        if let Ok(dxf) = std::fs::read_to_string(&path) {
            if !(dxf.contains("ENTITIES") && dxf.contains("VISIBLE") && dxf.contains("EOF")) {
                return Err("web-api-test: the view download is not a complete DXF drawing".into());
            }
            break;
        }
        if started.elapsed() > LAUNCH_TIMEOUT {
            return Err("web-api-test: Export Current View did not download its DXF".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("web-api-test: {result}");
    let form_check = cdp.eval(&format!("{FORM_CHECK_TEST}({PULLED_BOX}, false)"))?;
    println!("web-api-test: {form_check}");
    let keys = cdp.eval(KEYS_TEST)?;
    println!("web-api-test: {keys}");
    // A fresh shell lets the preview test observe the Worker it starts.
    let mut preview_tab = browser.new_tab()?;
    preview_tab.call("Emulation.setDeviceMetricsOverride", json!({"width": 1280, "height": 900, "deviceScaleFactor": 1, "mobile": false}))?;
    preview_tab.call("Page.navigate", json!({"url": format!("http://127.0.0.1:{}{PREFIX}?embed=editor", server.port)}))?;
    wait_for(&mut preview_tab, "!!window.solidcraft && !document.getElementById('solidcraft_loading')", "the preview test page is ready", |value| {
        value == true
    })?;
    let preview = preview_tab.eval(FORM_PREVIEW_TEST)?;
    println!("web-api-test: {preview}");
    println!("web-api-test: {}", drawing_test(&browser, server.port)?);
    println!("web-api-test: {}", views_test(&browser, server.port)?);
    Ok(())
}

fn startup_failure(loading_text: Option<&str>) -> Option<String> {
    loading_text.filter(|text| text.contains("failed to start")).map(|text| format!("web-api-test smoke: startup: {text}"))
}

/// One launch, a synthetic saved design opened through the real UI thread, and three
/// token-correlated frames after camera changes. The full API and offline tests remain separate.
fn smoke_test(cdp: &mut Cdp, port: u16, downloads: &Path) -> Result<(), String> {
    let started = Instant::now();
    cdp.call("Page.enable", json!({}))?;
    cdp.call("Page.addScriptToEvaluateOnNewDocument", json!({"source": SMOKE_ERRORS}))?;
    cdp.call("Emulation.setDeviceMetricsOverride", json!({"width": 1280, "height": 720, "deviceScaleFactor": 1, "mobile": false}))?;
    cdp.call("Page.navigate", json!({"url": format!("http://127.0.0.1:{port}{PREFIX}")}))?;
    loop {
        let state = match cdp.eval("({error: window.smokeError, loadingText: document.getElementById('solidcraft_loading')?.textContent, ready: !!window.solidcraft && !document.getElementById('solidcraft_loading')})") {
            Ok(state) => state,
            // Navigation can replace about:blank's execution context during the first poll.
            Err(e) if e.contains("Execution context was destroyed") || e.contains("Cannot find context") => Value::Null,
            Err(e) => return Err(e),
        };
        if let Some(error) = state["error"].as_str() {
            return Err(format!("web-api-test smoke: startup: {error}"));
        }
        if let Some(error) = startup_failure(state["loadingText"].as_str()) {
            return Err(error);
        }
        if state["ready"] == true {
            break;
        }
        if started.elapsed() > LAUNCH_TIMEOUT {
            return Err(format!("web-api-test smoke: startup timed out after {LAUNCH_TIMEOUT:?}"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("web-api-test smoke: {}", cdp.eval(&format!("window.smokeRun(() => {SMOKE_TEST})"))?);
    let mut previous_image = Vec::new();
    for (index, yaw) in [0.3, 0.8, 1.3].into_iter().enumerate() {
        let name = format!("smoke-{index}.png");
        // ui.screenshot's token is queued after this camera command. The app answers only
        // with that request's frame, after at least three paints and its GPU readback.
        let shot = cdp.eval(&format!(
            "window.smokeRun(async () => {{
                await window.solidcraft.request('ui.camera', {{yaw: {yaw}, fit: true}});
                const shot = await window.solidcraft.request('ui.screenshot', {{path: '/downloads/{name}'}});
                const ui = await window.solidcraft.request('ui.inspect');
                if (!Number.isFinite(ui.camera.yaw) || Math.abs(ui.camera.yaw - {yaw}) > 1e-6) throw new Error('camera did not reach yaw {yaw}');
                return shot;
            }})"
        ))?;
        if shot["width"] != 1280 || shot["height"] != 720 {
            return Err(format!("web-api-test smoke: unexpected captured frame: {shot}"));
        }
        let frame_started = Instant::now();
        let image = loop {
            if let Some(error) = cdp.eval("window.smokeError")?.as_str() {
                return Err(format!("web-api-test smoke: frame: {error}"));
            }
            if let Ok(bytes) = std::fs::read(downloads.join(&name))
                && bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                && bytes.ends_with(b"\0\0\0\0IEND\xaeB`\x82")
            {
                break bytes;
            }
            if frame_started.elapsed() > Duration::from_secs(30) {
                return Err(format!("web-api-test smoke: captured frame {name} was not downloaded"));
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        if image == previous_image {
            return Err(format!("web-api-test smoke: the captured image did not change at yaw {yaw}"));
        }
        previous_image = image;
    }
    let form = cdp.eval(&format!("window.smokeRun(() => {FORM_CHECK_TEST}({PULLED_BOX}, true))"))?;
    println!("web-api-test smoke: three token-correlated model frames; {form}; passed in {:.1}s", started.elapsed().as_secs_f64());
    Ok(())
}

// Installed before navigation, so a panic in the first app frame cannot escape the test.
const SMOKE_ERRORS: &str = r#"
window.smokeError = null;
const reportError = console.error;
console.error = (...args) => {
    window.smokeError ||= args.map(String).join(' ');
    reportError.apply(console, args);
};
addEventListener('error', e => { window.smokeError ||= String(e.error?.stack || e.message); });
addEventListener('unhandledrejection', e => { window.smokeError ||= String(e.reason?.stack || e.reason); });
window.smokeRun = async run => {
    let timer;
    const failed = new Promise((_, reject) => {
        const deadline = performance.now() + 60_000;
        timer = setInterval(() => {
            if (window.smokeError) reject(new Error(window.smokeError));
            else if (performance.now() > deadline) reject(new Error('browser smoke commands timed out'));
        }, 100);
    });
    try { return await Promise.race([run(), failed]); }
    finally { clearInterval(timer); }
};
"#;

const SMOKE_TEST: &str = r#"(async () => {
    const app = window.solidcraft;
    const check = (ok, message) => { if (!ok) throw new Error(message); };
    await app.request('ui.home', {open: false});
    await app.execute('solid.box', {length: 30, width: 20, height: 10, body_name: 'Browser smoke box'});
    const kept = await app.request('document.export');
    await app.execute('file.new');
    check((await app.inspect()).bodies.length === 0, 'new design is empty');
    check((await app.request('document.import', {text: kept.text})).errors === 0, 'saved design opens without feature errors');
    const opened = await app.inspect({measure: true});
    check(opened.bodies.length === 1, 'opened design has one body');
    check(Math.abs(opened.bodies[0].volume_mm3 - 6000) < 0.001, 'opened box volume is 6000 mm³');
    const ui = await app.request('ui.inspect');
    check(ui.home === false && ui.viewport[2] > 600 && ui.viewport[3] > 200, 'model viewport is visible');
    return 'opened a saved 30 × 20 × 10 mm box; volume 6000 mm³';
})()"#;

/// The drawing milestone's plate (#4894 W23, acceptance case 84) made and checked by commands
/// alone in a tab of its own, so the steps before leave nothing in it. Kept as a host keeps a
/// design (`document.export`), the app started again in that tab and the design put back
/// (`document.import`), its drawing reads the same, its SVG is the same byte for byte, and its PNG
/// (written to a file, #19897) has the same size in bytes and pixels.
fn drawing_test(browser: &Chrome, port: u16) -> Result<String, String> {
    let mut tab = browser.new_tab()?;
    tab.call("Page.bringToFront", json!({}))?;
    tab.call("Emulation.setFocusEmulationEnabled", json!({"enabled": true}))?;
    let made = start_and_run(&mut tab, port, "made", &Value::Null)?;
    let kept = json!({"text": made["text"], "drawing": made["drawing"], "dimensions": made["dimensions"]});
    let opened = start_and_run(&mut tab, port, "opened", &kept)?;
    if let Some(key) = ["read", "svg", "png"].into_iter().find(|&key| opened[key] != made[key]) {
        return Err(format!("web-api-test: the plate's drawing changed once the app started again: its {key}"));
    }
    Ok("the M2 plate's drawing made by commands, and the same SVG, PNG size and dimensions after the app started again".into())
}

/// The app started afresh at `?drawing={step}`, then [`DRAWING_TEST`] run in it with `kept`.
fn start_and_run(tab: &mut Cdp, port: u16, step: &str, kept: &Value) -> Result<Value, String> {
    tab.call("Page.navigate", json!({"url": format!("http://127.0.0.1:{port}{PREFIX}?drawing={step}")}))?;
    let ready = format!("location.search === '?drawing={step}' && !!window.solidcraft && !document.getElementById('solidcraft_loading')");
    wait_for(tab, &ready, &format!("the app starts ({step})"), |v| v == true)?;
    tab.eval(&format!("{DRAWING_TEST}({PLATE}, {kept})"))
}

/// "Reopen a design's views next time it opens" in the browser (#23271), in a tab of its own: a box
/// saved in the browser's storage and turned to a camera of its own, the page left (as a person
/// closes or reloads it: the app never quits), the app started again and the design opened: it
/// shows that camera exactly, the direction, the zoom and the centre.
fn views_test(browser: &Chrome, port: u16) -> Result<String, String> {
    let mut tab = browser.new_tab()?;
    tab.call("Page.bringToFront", json!({}))?;
    let left = start_views_step(&mut tab, port, "left", &Value::Null)?;
    let back = start_views_step(&mut tab, port, "back", &left)?;
    Ok(format!("a design opened again after the page was left shows the camera it was left with: {back}"))
}

/// The app started afresh at `?views={step}`, then [`VIEWS_TEST`] run in it with `left`.
fn start_views_step(tab: &mut Cdp, port: u16, step: &str, left: &Value) -> Result<Value, String> {
    tab.call("Page.navigate", json!({"url": format!("http://127.0.0.1:{port}{PREFIX}?views={step}")}))?;
    let ready = format!("location.search === '?views={step}' && !!window.solidcraft && !document.getElementById('solidcraft_loading')");
    wait_for(tab, &ready, &format!("the app starts ({step})"), |v| v == true)?;
    tab.eval(&format!("{VIEWS_TEST}({left})"))
}

/// With `left` null: the setting turned on, a box saved as `Views test.sc` in the browser's storage
/// (waited for until the browser has the file) and turned to a camera; that camera is the answer.
/// Else that design opened again, its camera compared with `left`, and the setting turned off.
const VIEWS_TEST: &str = r#"(async (left) => {
    const app = window.solidcraft;
    const check = (condition, message) => { if (!condition) throw new Error(message); };
    const path = '/opfs/Views test.sc';
    const deadline = performance.now() + 120_000;
    const until = async (ready, message) => {
        while (!(await ready())) {
            check(performance.now() < deadline, message);
            await new Promise(done => setTimeout(done, 100));
        }
    };
    if ((await app.request('ui.recover')).dialog) await app.request('ui.recover', {action: 'later'});
    await app.request('ui.home', {open: false});
    if (left === null) {
        await app.request('ui.prefs', {design_reopen_views: true});
        await app.execute('solid.box', {length: 40, width: 30, height: 20, body_name: 'Views box'});
        await app.execute('file.save_as', {path});
        // The page goes next: only once the browser holds the file.
        const stored = async () => {
            const root = await navigator.storage.getDirectory();
            const dirs = [root];
            for await (const [name, handle] of root.entries()) if (handle.kind === 'directory') dirs.push(handle);
            for (const dir of dirs) {
                try { await dir.getFileHandle('Views test.sc'); return true; } catch (_) {}
            }
            return false;
        };
        await until(stored, 'the design reaches the browser storage');
        await app.request('ui.camera', {yaw: 2.3, pitch: 0.25, distance: 150, target: [5, -3, 8]});
        const ui = await app.request('ui.inspect');
        return ui.camera;
    }
    const kept = Object.keys(localStorage).filter(key => key.endsWith('view-memory'));
    check(kept.some(key => localStorage.getItem(key).includes('Views test.sc')), 'the views were kept when the page was left');
    const shown = async () => (await app.execute('document.list', {})).documents.some(d => d.active && d.path === path);
    if (!(await shown())) await app.execute('doc.open', {path});
    await until(shown, 'the design opens again');
    // Its parts meshed and every framing the open makes done.
    for (let frame = 0; frame < 30; frame++) await app.request('ui.inspect');
    const camera = (await app.request('ui.inspect')).camera;
    const near = (a, b) => Math.abs(a - b) < 1e-6;
    const same = ['yaw', 'pitch', 'distance'].every(key => near(camera[key], left[key])) && [0, 1, 2].every(i => near(camera.target[i], left.target[i]));
    await app.request('ui.prefs', {design_reopen_views: false});
    check(same, 'the camera came back as it was left: ' + JSON.stringify(camera) + ' instead of ' + JSON.stringify(left));
    return {yaw: camera.yaw, pitch: camera.pitch, distance: camera.distance, target: camera.target};
})"#;

/// The script that models the plate and puts a top view at 1:2 on its A3 sheet.
const PLATE: &str = include_str!("../../examples/acceptance/drawing_m2.json");

/// With `kept` null: the plate made from [`PLATE`], the views projected below and right of its top
/// view, and its length, width and first bore dimensioned. Else the design `kept.text` put back and
/// its drawing `kept.drawing` opened. Then, as the engine's checkpoint test checks it
/// (`drawing_export_tests.rs`): each dimension reads as the sheet shows it, and Sheet 1 exports as
/// A3, 420 x 297 mm in SVG and 2481 x 1754 pixels in PNG at 150 dpi, with every view drawn and
/// nothing out of date. Last the host keeps the design and says it saved it, so the next start
/// has nothing to recover. Wasm aborts reject at once instead of leaving the reply unsettled.
const DRAWING_TEST: &str = r#"(async (plate, kept) => {
    const app = window.solidcraft;
    const check = (condition, message) => { if (!condition) throw new Error(message); };
    const crashed = new Promise((_, reject) => {
        window.addEventListener('error', event => reject(event.error || new Error(event.message)), {once: true});
    });
    const run = (command, params) => Promise.race([app.execute(command, params), crashed]);
    const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
    // Work left unsaved in another tab is kept for later, not recovered here.
    if ((await app.request('ui.recover')).dialog) await app.request('ui.recover', {action: 'later'});
    await app.request('ui.home', {open: false});
    let drawing, dimensions;
    if (kept === null) {
        const made = await Promise.race([app.request('engine.script', plate), crashed]);
        // The drawing the script left open, by its own list rather than by the script's order.
        const open = (await run('drawing.list')).drawings.filter(d => d.open);
        check(open.length === 1, 'the plate script leaves one drawing open, not ' + open.length);
        drawing = open[0].id;
        const top = made[made.length - 1];
        const below = await run('drawing.view.projected', {parent: top.view, side: 'below'});
        const right = await run('drawing.view.projected', {parent: top.view, side: 'right'});
        // At 1:2, in sheet mm: length by width, length by thickness, thickness by width.
        const views = [[top, [50, 40]], [below, [50, 10]], [right, [10, 40]]];
        for (const [view, size] of views) {
            const box = view.boundary_mm;
            check(Math.abs(box.max[0] - box.min[0] - size[0]) < 1e-6 && Math.abs(box.max[1] - box.min[1] - size[1]) < 1e-6,
                'view ' + view.view + ' is ' + JSON.stringify(box) + ', not ' + size);
        }
        dimensions = [];
        for (const [kind, value] of [[{length: {edge: [50, 0, 20]}}, 100], [{length: {edge: [0, 40, 20]}}, 80], [{radial: {edge: [25, 20, 20]}}, 10]]) {
            const added = await run('drawing.dimension.add', {view: top.view, kind});
            check(Math.abs(added.value - value) < 1e-9, 'a dimension reads ' + added.value + ', not ' + value);
            dimensions.push(added.dimension);
        }
    } else {
        check((await app.request('document.import', {text: kept.text})).errors === 0, 'the kept design evaluates');
        const listed = (await run('drawing.list')).drawings;
        check(listed.some(d => d.id === kept.drawing && !d.open), 'the drawing comes back with its design, closed');
        await run('drawing.open', {drawing: kept.drawing});
        ({drawing, dimensions} = kept);
    }
    const read = [];
    for (const dimension of dimensions) read.push((await run('drawing.dimension.inspect', {dimension})).text);
    // The numbers, and that the last is a diameter: which character stands for one is not this test's business.
    check(same(read.map(text => text.replace('Ø', '⌀')), ['100.00', '80.00', '⌀10.00']), 'the dimensions read ' + JSON.stringify(read));
    // The text each dimension's group sets in the scene every export writes. Groups name their
    // objects by number, past what a JavaScript number holds exactly, so they are matched as a set.
    const groups = (await run('drawing.scene', {sheet: 'Sheet 1'})).scene.groups.filter(g => g.kind === 'dimension');
    const shown = groups.map(g => g.items.filter(item => item.kind === 'text').map(item => item.text).join(''));
    check(same([...shown].sort(), [...read].sort()), 'the sheet shows ' + JSON.stringify(shown));
    const svg = await run('drawing.export', {sheet: 'Sheet 1'});
    // A PNG is written to a file (#19897), here in the browser's file storage.
    const pngPath = '/upload/plate-sheet-1.png';
    const png = await run('drawing.export', {sheet: 'Sheet 1', format: 'png', dpi: 150, path: pngPath});
    check(svg.svg.includes('width="420mm" height="297mm"'), 'the SVG is A3');
    check(png.path === pngPath && png.bytes > 0, 'the PNG is written to ' + pngPath + ', not ' + JSON.stringify(png.path));
    check(same(png.report.pixels, [2481, 1754]), 'the PNG is ' + JSON.stringify(png.report.pixels) + ' pixels');
    // An export leaves out_of_date out of its reply when nothing is out of date.
    check([svg, png].every(e => (e.out_of_date || []).length === 0 && e.views.length === 3 && e.views.every(v => v.status === 'drawn')),
        'every view is drawn and nothing is out of date');
    const exported = await app.request('document.export');
    await app.request('document.saved', {revision: exported.revision});
    return {drawing, dimensions, text: exported.text, read, svg: svg.svg, png: {bytes: png.bytes, pixels: png.report.pixels}};
})"#;

/// The app's mouse buttons follow the browser's: a chord leaves none held (a second button
/// pressed while one is held fires `pointermove`, not `pointerdown`), and so do a drag let go
/// outside the window, a release the page never heard of and the window losing focus. The focus
/// moving inside the page lets go of none (#16209).
fn mouse_test(cdp: &mut Cdp) -> Result<String, String> {
    // The model viewport, not the start page, under the pointer.
    let ui = cdp.eval("window.solidcraft.request('ui.home', {open: false}).then(() => window.solidcraft.request('ui.inspect'))")?;
    let at = |i: usize| ui["viewport"][i].as_f64().ok_or("web-api-test: no model viewport");
    let (x, y) = (at(0)? + at(2)? / 2.0, at(1)? + at(3)? / 2.0);
    let mouse = |cdp: &mut Cdp, kind: &str, (x, y): (f64, f64), button: &str, buttons: u32| {
        let clicks = if kind == "mouseMoved" { 0 } else { 1 };
        cdp.call("Input.dispatchMouseEvent", json!({"type": kind, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": clicks}))
            .map(|_| ())
    };
    // The buttons egui holds once two frames have run.
    let held = |cdp: &mut Cdp| -> Result<u64, String> {
        let v = cdp.eval("(async () => { await window.solidcraft.request('ui.inspect'); await window.solidcraft.request('ui.inspect'); return window.solidcraft.buttons(); })()")?;
        v.as_u64().ok_or_else(|| format!("web-api-test: buttons() gave {v}"))
    };
    let expect = |cdp: &mut Cdp, want: u64, what: &str| -> Result<(), String> {
        let got = held(cdp)?;
        if got == want { Ok(()) } else { Err(format!("web-api-test: {what}: the app holds buttons {got:#b}, the browser {want:#b}")) }
    };
    let c = (x, y);
    mouse(cdp, "mouseMoved", c, "none", 0)?;
    // Right, then left; right let go, then left.
    mouse(cdp, "mousePressed", c, "right", 2)?;
    mouse(cdp, "mousePressed", c, "left", 3)?;
    expect(cdp, 3, "a chord's second button")?;
    mouse(cdp, "mouseReleased", c, "right", 1)?;
    expect(cdp, 1, "one of a chord's buttons let go")?;
    mouse(cdp, "mouseReleased", c, "left", 0)?;
    expect(cdp, 0, "right then left, let go in the same order")?;
    // Left, then right; let go in reverse order.
    mouse(cdp, "mousePressed", c, "left", 1)?;
    mouse(cdp, "mousePressed", c, "right", 3)?;
    mouse(cdp, "mouseReleased", c, "right", 1)?;
    mouse(cdp, "mouseReleased", c, "left", 0)?;
    expect(cdp, 0, "left then right, let go in reverse order")?;
    // A right drag let go outside the window: the canvas has the pointer, so the release arrives.
    mouse(cdp, "mousePressed", c, "right", 2)?;
    mouse(cdp, "mouseMoved", (x + 40.0, y + 20.0), "right", 2)?;
    mouse(cdp, "mouseMoved", (-30.0, -30.0), "right", 2)?;
    expect(cdp, 2, "a drag outside the window")?;
    mouse(cdp, "mouseReleased", (-30.0, -30.0), "right", 0)?;
    expect(cdp, 0, "a drag let go outside the window")?;
    // A release the page never heard of: the next move has no buttons held.
    mouse(cdp, "mouseMoved", c, "none", 0)?;
    mouse(cdp, "mousePressed", c, "right", 2)?;
    mouse(cdp, "mouseMoved", (x + 10.0, y), "none", 0)?;
    expect(cdp, 0, "a move with no buttons after a lost release")?;
    mouse(cdp, "mouseReleased", (x + 10.0, y), "right", 0)?;
    // The focus moves inside the page with a button held, as when a value box takes the keyboard
    // while its manipulator is dragged (#16209): eframe gives it to its hidden text input, the
    // canvas's next sibling, and back to the canvas, and the window hears each blur too.
    let focus = |cdp: &mut Cdp, to: &str| -> Result<(), String> {
        let js = format!(
            "(() => {{ const c = document.getElementById('solidcraft_canvas'), t = c && c.nextElementSibling; if (!t || t.tagName !== 'INPUT') return 'no hidden text input after the canvas'; const e = {to}; e.focus(); return document.activeElement === e ? 'ok' : 'the focus did not move to ' + e.tagName; }})()"
        );
        match cdp.eval(&js)? {
            Value::String(s) if s == "ok" => Ok(()),
            v => Err(format!("web-api-test: {v}")),
        }
    };
    focus(cdp, "c")?;
    mouse(cdp, "mousePressed", c, "middle", 4)?;
    focus(cdp, "t")?;
    expect(cdp, 4, "the focus moved to the hidden text input")?;
    focus(cdp, "c")?;
    expect(cdp, 4, "the focus came back to the canvas")?;
    mouse(cdp, "mouseReleased", c, "middle", 0)?;
    expect(cdp, 0, "let go after the focus moved inside the page")?;
    // The window loses focus with a button held.
    mouse(cdp, "mousePressed", c, "middle", 4)?;
    cdp.eval("window.dispatchEvent(new Event('blur'))")?;
    expect(cdp, 0, "the window lost focus")?;
    mouse(cdp, "mouseReleased", c, "middle", 0)?;
    cdp.call("Input.dispatchKeyEvent", json!({"type": "keyDown", "key": "Escape", "code": "Escape", "windowsVirtualKeyCode": 27}))?;
    cdp.call("Input.dispatchKeyEvent", json!({"type": "keyUp", "key": "Escape", "code": "Escape", "windowsVirtualKeyCode": 27}))?;
    Ok("chords, a drag let go outside, a lost release and blur leave none held; focus moving inside the page lets go of none".into())
}

const PULLED_BOX: &str = include_str!("../../examples/acceptance/forms_pulled_box.json");
// Drive the normal Form panel. The full suite also holds a real worker reply
// to make supersession deterministic without depending on the time spent fitting.
const FORM_CHECK_TEST: &str = r#"(async (recipe, roundTripOnly) => {
    const app = window.solidcraft;
    // A design shown with unsaved changes stays open in its own tab, and the new one opens beside it.
    const newDesign = () => app.execute('file.new');
    const Worker = window.Worker;
    let hold = false;
    let withheld;
    let completed = 0;
    window.Worker = class extends Worker {
        constructor(...args) {
            super(...args);
            this.addEventListener('message', event => {
                if (!event.isTrusted || !(event.data instanceof Uint8Array) || event.data[4] !== 2) return;
                completed++;
                if (hold) {
                    event.stopImmediatePropagation();
                    withheld = [this, event.data];
                }
            }, {capture: true});
        }
    };
    const inspect = async () => (await app.request('ui.inspect')).forms_prototype.diagnostics;
    const wait = async (read, done, label) => {
        const deadline = performance.now() + 60000;
        do {
            const value = await read();
            if (done(value)) return value;
        } while (performance.now() < deadline);
        throw new Error(label);
    };
    const create = async () => {
        await app.execute('form.prototype.create', {primitive:'face', segments:[1,1,1], levels:0});
        await app.execute('form.prototype.refine', {faces:[0], counts:[2,2]});
    };
    // Check is on the FORM tab (the shared environment card has no Check button of its own).
    const openCheck = async () => {
        const button = 'button:form.prototype.validate';
        const handles = await wait(
            () => app.request('ui.handles', {prefix:button}),
            values => values.some(h => h.name === button),
            'Form CAD check button did not appear',
        );
        const {x, y} = handles.find(h => h.name === button);
        await app.request('ui.click', {x, y});
    };
    const current = () => wait(inspect, value => !value.pending && (value.report || value.error), 'Form CAD check did not settle');
    const roundTrip = async () => {
        const check = (ok, message) => { if (!ok) throw new Error('saved Form: ' + message); };
        const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
        const body = result => {
            check(result.bodies.length === 1, 'expected one measured body');
            const b = result.bodies[0];
            check(b.closed === true && Number.isFinite(b.volume_mm3) && b.volume_mm3 > 0, 'body must enclose positive volume');
            return b;
        };
        const [created, pulled, committed, measured] = await app.request('engine.script', recipe);
        check(created.points.length === 8 && same(created.points[0], [-4,-4,4]), 'unexpected box before pulling');
        check(same(pulled.points[0], [-4,-4,5]) && same(pulled.points.slice(1), created.points.slice(1)), 'the pull must move only vertex zero');
        check(pulled.faces.length === 6 && pulled.faces.every(face => face.length === 4) && same(pulled.faces, created.faces), 'expected six intact quad faces');
        check(Number.isSafeInteger(committed.feature), 'commit did not return a feature identity');
        const before = body(measured);
        const kept = await app.request('document.export');
        check((await app.request('document.saved', {revision:kept.revision})).dirty === false, 'exported revision was not acknowledged');
        await newDesign();
        check((await app.inspect()).bodies.length === 0, 'new document must be empty');
        check((await app.request('document.import', {text:kept.text})).errors === 0, 'reopened document has feature errors');
        const reopened = await app.inspect();
        check(reopened.bodies.length === 1 && reopened.bodies[0].feature === committed.feature, 'body lost its originating Form');
        const after = body(await app.execute('inspect.measure'));
        check(after.name === before.name && after.faces === before.faces && after.edges === before.edges && after.vertices === before.vertices,
            'reopened body name or topology changed');
        check(Math.abs(after.volume_mm3 - before.volume_mm3) <= 1e-9 * before.volume_mm3, 'reopened body volume changed');
        await app.execute('form.edit', {feature:committed.feature});
        const editable = await app.execute('form.prototype.inspect');
        check(editable.editing_feature === committed.feature && same(editable.points, pulled.points) && same(editable.faces, pulled.faces),
            'reopened cage lost the authored pull or its topology');
        const replies = completed;
        await openCheck();
        const checked = await current();
        check(completed === replies + 1 && !checked.error && checked.report?.stage === 'complete'
            && checked.report.shape === 'solid' && checked.report.conversion.status === 'passed',
            'worker did not certify the reopened solid: ' + JSON.stringify(checked));
    };
    try {
        await app.request('ui.prefs', {forms_cad_tolerance:0.05});
        await newDesign();
        await roundTrip();
        if (roundTripOnly) return 'sculpted box cage and measured solid survived save/reopen and a real worker CAD check';
        await newDesign();
        completed = 0;
        await create();
        const source = JSON.stringify(await app.execute('form.prototype.inspect'));
        const canonical = await app.execute('form.prototype.validate', {tolerance:0.05});
        await openCheck();
        const checked = await current();
        if (checked.error || completed !== 1 || JSON.stringify(checked.report) !== JSON.stringify(canonical)) {
            throw new Error('Form browser worker disagreed with the canonical check: ' + JSON.stringify(checked));
        }
        if (JSON.stringify(await app.execute('form.prototype.inspect')) !== source) {
            throw new Error('browser CAD check changed the Form source/history');
        }
        hold = true;
        await openCheck();
        await wait(async () => { await inspect(); return withheld; }, Boolean, 'expected a withheld worker reply');
        if (!(await inspect()).pending) throw new Error('withheld check is not pending');
        await newDesign();
        await create(); // same parameters, new document and draft identities
        await inspect();
        hold = false;
        withheld[0].dispatchEvent(new MessageEvent('message', {data:withheld[1]}));
        for (let frame = 0; frame < 4; frame++) {
            const state = await inspect();
            if (state.report || state.error || state.pending) throw new Error('stale worker reply reached the replacement Form');
        }
        await openCheck();
        const replacement = await current();
        if (replacement.error || completed !== 3 || !replacement.report) throw new Error('replacement check did not acquire the drained worker');
        return 'Sculpted Form save/reopen, refined Form CAD worker result, read-only source and stale-reply drain passed';
    } finally {
        window.Worker = Worker;
        await newDesign();
    }
})"#;

/// Hold the worker's message after it computes the real Boolean. The page must still answer
/// inspect while the preview waits, then display the result without committing the Form.
const FORM_PREVIEW_TEST: &str = r#"(async () => {
    const app = window.solidcraft;
    const Worker = window.Worker;
    let withheld;
    window.Worker = class extends Worker {
        constructor(...args) {
            super(...args);
            this.addEventListener('message', event => {
                if (!event.isTrusted || !(event.data instanceof Uint8Array) || event.data[4] !== 5) return;
                event.stopImmediatePropagation();
                withheld = [this, event.data];
            }, {capture: true});
        }
    };
    const wait = async (read, done, label) => {
        const deadline = performance.now() + 60000;
        do {
            const value = await read();
            if (done(value)) return value;
        } while (performance.now() < deadline);
        throw new Error(label);
    };
    try {
        await app.execute('file.new');
        await app.execute('solid.box', {corner:[-0.5,-0.5,-0.5], length:1, width:1, height:1, body_name:'Base'});
        await app.execute('form.prototype.create', {size:8, segments:[1,1,1], levels:2});
        await app.execute('form.prototype.finish_options', {operation:'join', tolerance:'0.05 mm'});
        const original = JSON.stringify(await app.execute('form.prototype.inspect'));
        // The fresh editor has Show combined result enabled by default.
        const inspect = async () => (await app.request('ui.inspect')).forms_prototype.combination;
        await wait(async () => { await inspect(); return withheld; }, Boolean, 'expected a worker reply for the combined preview');
        const waiting = await inspect();
        if (!waiting.busy || waiting.ready || waiting.error) throw new Error('combined preview did not wait for its worker');
        withheld[0].dispatchEvent(new MessageEvent('message', {data:withheld[1]}));
        const result = await wait(inspect, state => state.ready || state.error, 'combined preview did not settle');
        if (result.error || !result.ready) throw new Error('combined preview did not display: ' + JSON.stringify(result));
        if (JSON.stringify(await app.execute('form.prototype.inspect')) !== original) throw new Error('combined preview changed its source');
        // This page is an editing embed: it has no tabs to keep unsaved work in, so a new design is not run over it.
        const refused = await app.execute('file.new').then(() => '', String);
        if (!refused.includes('unsaved changes')) throw new Error('a new design dropped unsaved work in an embed: ' + refused);
        return 'Combined Form CAD preview used a worker and preserved its source';
    } finally {
        window.Worker = Worker;
        await app.execute('document.close', {discard: true});
    }
})()"#;

/// The browser's own tab switching keys reach it while the app has the keyboard (#5227): their
/// default action isn't cancelled, while Tab's is (the app moves between its fields with it).
const KEYS_TEST: &str = r#"(async () => {
    const check = (condition, message) => { if (!condition) throw new Error(message); };
    const canvas = document.getElementById('solidcraft_canvas');
    canvas.focus();
    canvas.dispatchEvent(new FocusEvent('focus'));
    const cancelled = init => {
        const e = new KeyboardEvent('keydown', {key: 'Tab', code: 'Tab', bubbles: true, cancelable: true, ...init});
        canvas.dispatchEvent(e);
        return e.defaultPrevented;
    };
    check(!cancelled({ctrlKey: true}), 'Ctrl+Tab is left to the browser');
    check(!cancelled({ctrlKey: true, shiftKey: true}), 'Ctrl+Shift+Tab is left to the browser');
    check(cancelled({}), 'the app takes Tab (it has the keyboard)');
    return {ctrl_tab: 'browser', ctrl_shift_tab: 'browser', tab: 'app'};
})()"#;

const API_TEST: &str = r#"(async () => {
    const app = window.solidcraft;
    const check = (condition, message) => { if (!condition) throw new Error(message); };
    const waitForUi = async (ready, message) => {
        const deadline = performance.now() + 120_000;
        while (!ready(await app.request('ui.inspect'))) {
            check(performance.now() < deadline, message);
        }
    };
    const rejects = async (call, message) => {
        try { await call(); } catch (error) {
            check(error instanceof Error, 'rejections must be Error objects');
            check(error.message.includes(message), error.message);
            return;
        }
        throw new Error('expected rejection: ' + message);
    };
    const commands = await app.commands();
    check(JSON.stringify(commands).includes('solid.box'), 'command discovery');
    await app.request('ui.home', {open: false});
    const before = await app.inspect();
    check(before.bodies.length === 0, 'test starts with an empty design');
    await app.execute('solid.box', {length: 30, width: 20, height: 10, body_name: 'Browser API box'});
    const after = await app.inspect({measure: true});
    check(after.bodies.length === 1, 'box appears in the active document');
    check(Math.abs(after.bodies[0].volume_mm3 - 6000) < 0.001, 'box volume is 6000 mm³');
    await app.execute('edit.undo');
    check((await app.inspect()).bodies.length === 0, 'undo removes the box');
    await app.execute('edit.redo', null);
    check((await app.inspect()).bodies.length === 1, 'redo restores the box');
    await rejects(() => app.request('missing.browser.method'), 'unknown');
    await rejects(() => app.execute('missing.browser.command'), 'unknown');
    const circular = {}; circular.self = circular;
    await rejects(() => app.request('ui.inspect', circular), 'JSON serializable');
    await rejects(() => app.request('ui.inspect', {value: 1n}), 'JSON serializable');
    await rejects(() => app.request('ui.inspect', {text: 'x'.repeat(16 * 1024 * 1024)}), '16 MiB');
    const queued = Array.from({length: 257}, () => app.request('ui.inspect'));
    const settled = await Promise.allSettled(queued);
    check(settled.filter(r => r.status === 'fulfilled').length === 256, 'queued requests drain across frames');
    check(settled.filter(r => r.status === 'rejected' && r.reason instanceof Error && r.reason.message.includes('pending')).length === 1,
        'queue limit rejects excess work');
    check((await app.inspect()).bodies.length === 1, 'API still works after rejected requests');
    // A host page keeps the design itself (#8517): out, changed, and back in its place.
    const kept = await app.request('document.export');
    check(kept.format === 'json' && kept.dirty === true && kept.text.includes('Browser API box'), 'export gives the design as its file holds it');
    check((await app.request('document.saved', {revision: kept.revision})).dirty === false, 'the host saved that revision');
    await app.execute('solid.box', {length: 10, width: 10, height: 10, body_name: 'Second box'});
    await rejects(() => app.request('document.saved', {revision: kept.revision}), 'changed since');
    await rejects(() => app.request('document.import', {text: 'not a design'}), '');
    check((await app.inspect()).bodies.length === 2, 'a refused import leaves the design as it was');
    // This page has tabs (it is no editing embed), so the design with the second box stays open.
    const imported = await app.request('document.import', {text: kept.text});
    check(imported.errors === 0, 'import evaluates the kept design');
    check((await app.inspect()).bodies.length === 1, 'import puts the kept design back');
    const besides = (await app.execute('document.list')).documents.find(d => d.document_id === imported.kept_open?.document_id);
    check(besides?.dirty && !besides.active, 'the design with unsaved changes stays open beside it');
    await app.request('engine.execute', {command: 'document.close', params: {discard: true}, document: besides.document_id});
    check((await app.request('document.export')).dirty === false, 'an imported design opens saved');
    const ui = await app.request('ui.inspect');
    check(ui.home === false && ui.viewport[2] > 600, 'model viewport is visible');
    // #3431: a native Instant compiles for wasm but panics when exporting in the browser.
    // Exercise both the command timer and the projection/occlusion timers on the real target.
    // A wasm abort stops the frame loop before it can settle the command's reply.
    const crashed = new Promise((_, reject) => {
        window.addEventListener('error', event => reject(event.error || new Error(event.message)), {once: true});
    });
    for (const hidden of ['omit', 'dashed']) {
        const drawing = await Promise.race([app.execute('file.export_view_dxf', {camera: ui.camera, hidden}), crashed]);
        check(drawing.units === 'mm' && drawing.visible > 0, 'view export contains visible edges in mm');
        check(drawing.dxf.includes('ENTITIES') && drawing.dxf.includes('VISIBLE'), 'view export returns a DXF drawing');
        check(drawing.dxf.includes('HIDDEN') === (hidden === 'dashed'), 'view export respects the hidden-edge option');
        for (const stage of ['prepare_ms', 'projection_ms', 'occlusion_ms']) {
            check(Number.isFinite(drawing.stats[stage]) && drawing.stats[stage] >= 0, stage + ' is a valid browser timing');
        }
    }
    check((await app.inspect()).bodies.length === 1, 'view export preserves the document');
    await app.request('ui.start', {command: 'file.export_view_dxf'});
    // Let the new dialog finish its initial layout before taking the button's position.
    await app.request('ui.inspect');
    await app.request('ui.inspect');
    const [x, y] = await app.request('ui.at', {handle: 'dialog:Export DXF…'});
    await app.request('ui.click', {x, y});
    // The click is queued for a later frame. Keep this design until the export has finished.
    await waitForUi(ui => !ui.dialog && !ui.file_picker_busy && !ui.file_busy, 'view export finishes');
    // An export to the same explicit path can publish newer virtual bytes while Save is waiting.
    {
        const handle = FileSystemFileHandle.prototype;
        const createWritable = handle.createWritable;
        const sharedPath = '/opfs/concurrent-write.sc';
        let opened, finish;
        const opening = new Promise(resolve => { opened = resolve; });
        const allowWrite = new Promise(resolve => { finish = resolve; });
        handle.createWritable = function (...args) {
            if (this.name !== 'concurrent-write.sc') return createWritable.apply(this, args);
            opened();
            return allowWrite.then(() => createWritable.apply(this, args));
        };
        const saving = app.execute('file.save_as', {path: sharedPath});
        try {
            await Promise.race([opening, saving.then(() => { throw new Error('save completed before storage opened'); })]);
            // Only a design is still exported onto a design's name (#43643): this one, changed since.
            await app.execute('parameters.add', {name: 'newer_value', expression: '5 mm'});
            await app.execute('file.export', {path: sharedPath});
            finish();
            await saving;
        } finally {
            finish();
            handle.createWritable = createWritable;
        }
        // Closed first: opening the file of an open design shows that design, not the file.
        await app.execute('document.close', {discard: true});
        await app.execute('doc.open', {path: sharedPath});
        // With no design left the start page came up.
        await app.request('ui.home', {open: false});
        await waitForUi(ui => !ui.file_busy && !ui.home, 'the design saved twice opens again');
        const shown = (await app.execute('document.list')).documents.find(d => d.active);
        check(shown?.path === sharedPath && (await app.inspect()).bodies.length === 1, 'the design saved twice is open');
        const {parameters} = await app.execute('parameters.list');
        check(parameters.some(p => p.name === 'newer_value'), 'save completion preserves the newer virtual file');
        await app.execute('parameters.delete', {name: 'newer_value'});
    }
    // A design saved where the browser keeps nothing is refused (#18522); browser storage keeps it.
    await rejects(() => app.execute('file.save', {path: '/upload/linked-part.sc'}), 'cannot keep a design at that path');
    // No command writes over the files the app keeps for itself in browser storage (#35267).
    // An export in another format is refused onto any design's name before that (#43643), so the
    // two designs are asked for as a design.
    for (const [command, name] of [['file.export', 'recovery.sc'], ['parameters.export', 'recovery.json'], ['file.export', 'keep-p1-a1.sc']]) {
        await rejects(() => app.execute(command, {path: '/opfs/' + name}), 'keeps for its own files');
    }
    await rejects(() => app.execute('parameters.export', {path: '/opfs/recovery.sc'}), 'which this export would replace');
    // Browser files exist only in the VFS: native filesystem metadata cannot find them.
    await app.execute('file.save', {path: '/opfs/linked-part.sc'});
    await app.execute('file.new');
    const linked = await app.execute('component.insert_design', {path: '/opfs/linked-part.sc'});
    // The browser's persistence promise controls when Save can acknowledge this revision.
    const handle = FileSystemFileHandle.prototype;
    const createWritable = handle.createWritable;
    let reached, release;
    const writing = new Promise(resolve => { reached = resolve; });
    const fail = new Promise(resolve => { release = resolve; });
    handle.createWritable = function (...args) {
        if (this.name !== 'linked-assembly.sc') return createWritable.apply(this, args);
        reached();
        return fail.then(() => { throw new Error('test OPFS write failed'); });
    };
    try {
        const saving = rejects(() => app.execute('file.save', {path: '/opfs/linked-assembly.sc'}), 'test OPFS write failed');
        await writing;
        check((await app.request('document.export')).dirty, 'pending OPFS save leaves the design unsaved');
        release();
        await saving;
        check((await app.request('document.export')).dirty, 'failed OPFS save leaves the design unsaved');
    } finally {
        release();
        handle.createWritable = createWritable;
    }
    // Fail after opening a real writable stream. The failed save must abort it and
    // keep the original error, rather than leave the browser's temporary copy open.
    for (const phase of ['write throw', 'write rejection', 'close rejection', 'abort rejection']) {
        let aborted = 0;
        handle.createWritable = async function (...args) {
            const stream = await createWritable.apply(this, args);
            if (this.name !== 'linked-assembly.sc') return stream;
            const abort = stream.abort.bind(stream);
            stream.abort = async (...args) => {
                aborted++;
                await abort(...args);
                if (phase === 'abort rejection') throw new Error('test abort failed');
            };
            if (phase === 'write throw') {
                stream.write = () => { throw new Error('test write failed'); };
            } else if (phase === 'write rejection' || phase === 'abort rejection') {
                stream.write = () => Promise.reject(new Error('test write failed'));
            } else {
                stream.close = () => Promise.reject(new Error('test close failed'));
            }
            return stream;
        };
        try {
            await rejects(() => app.execute('file.save', {path: '/opfs/linked-assembly.sc'}),
                phase === 'close rejection' ? 'test close failed' : 'test write failed');
            check(aborted === 1, phase + ' aborts the opened stream once');
            check((await app.request('document.export')).dirty, phase + ' leaves the design unsaved');
        } finally {
            handle.createWritable = createWritable;
        }
    }
    await app.execute('file.save', {path: '/opfs/linked-assembly.sc'});
    const dir = await navigator.storage.getDirectory();
    const savedHandle = await dir.getFileHandle('linked-assembly.sc');
    check((await savedHandle.getFile()).size > 0, 'successful save is already readable in OPFS');
    check(!(await app.request('document.export')).dirty, 'successful OPFS save acknowledges its design');
    const links = await app.execute('component.links');
    check(links.links[0].found === true, 'linked part is found in browser storage');
    check(links.links[0].path === 'linked-part.sc', 'assembly stores a relative link');
    check(links.links[0].file === '/opfs/linked-part.sc', 'relative link resolves to a browser storage key');
    await app.request('ui.menu', {x: 200, y: 300, target: {type: 'occurrence', path: [linked.occurrence]}});
    let menu;
    for (let frame = 0; frame < 120; frame++) {
        menu = await app.request('ui.menu');
        if (menu.items?.some(item => item.id === 'ui.openLinkedDesign')) break;
    }
    check(menu.items?.some(item => item.id === 'ui.openLinkedDesign'), 'occurrence menu offers the source design');
    await app.request('ui.menuPick', {item: 'ui.openLinkedDesign'});
    // The menu starts a staged file load; its reply does not mean the source tab is ready.
    await waitForUi(ui => !ui.file_busy, 'linked source finishes loading');
    const tabs = await app.request('ui.documents');
    check(tabs.documents.length === 2 && tabs.active === 1, 'linked source opens in another tab');
    check((await app.inspect()).bodies[0].name === 'Browser API box', 'source design is active');
    await app.request('ui.documents', {action: 'switch', index: 0});
    check((await app.execute('component.links')).links[0].component === linked.component, 'assembly remains in its tab');
    return {commands: 'discovered', bodies: [0, 1, 0, 1], errors: 'rejected', queue: '256 completed, 1 rejected',
        dxf: 'omit and dashed exported; dialog download checked', linked: 'source opened from browser storage',
        host: 'exported, saved and imported back'};
})()"#;

/// Run the test; `required: false` (from `cargo xtask ci`) skips it when Chrome is missing.
pub fn run(root: &Path, site: Option<&str>, required: bool) -> Result<(), String> {
    let Some(chrome) = find_chrome() else {
        if required {
            return Err("web-offline-test: Chrome not found (set CHROME to its executable)".into());
        }
        println!("web-offline-test: skipped (no Chrome; set CHROME to its executable)");
        return Ok(());
    };
    let work = TempDir::new()?;
    let builds = ["v1", "v2", "v3", "v4", "v5", "v6", "gone", "dev"].map(|b| (work.0.join(b), b));
    let started = match site {
        Some(dir) => {
            check_site(root, Path::new(dir), &work.0.join("check"))?;
            for (to, build) in &builds {
                copy_dir(Path::new(dir), to)?;
                // Trunk names files after their contents, so two real deployments differ in more
                // than `index.html`; copies of one build don't. A file of its own per copy lets
                // a step hold back what one build has and the next lacks (step 13).
                std::fs::write(to.join(format!("own-{build}.txt")), format!("{build}\n")).map_err(|e| format!("{}: {e}", to.display()))?;
                // And a file of one name with each build's own content, as the stand-in has
                // (`shared.js`): the update-in-another-tab step asks for it to tell which build's
                // copy answered. A real build has no such file, and the network's 404 would fail
                // the step whatever the worker does.
                std::fs::write(to.join("shared.js"), format!("document.documentElement.dataset.shared = \"{build}\";\n"))
                    .map_err(|e| format!("{}: {e}", to.display()))?;
                let index = to.join("index.html");
                let html = std::fs::read_to_string(&index).map_err(|e| format!("{}: {e}", index.display()))?;
                std::fs::write(&index, mark(&html, build)?).map_err(|e| format!("{}: {e}", index.display()))?;
            }
            // The wasm ran: the loading screen is gone (started) or says why it couldn't start.
            "(() => { const el = document.getElementById('solidcraft_loading'); return !el || el.innerText.includes('failed to start'); })()"
        }
        None => {
            let registration = registration_script(root)?;
            let loader = root.join("apps/solidcraft-web/compute-worker.js");
            let loader = std::fs::read_to_string(&loader).map_err(|e| format!("{}: {e}", loader.display()))?;
            for (to, build) in &builds {
                // The site without the app doesn't register a worker.
                stand_in(to, build, if *build == "gone" { "" } else { &registration }, &loader)?;
            }
            "['started', 'shared'].every((k) => document.documentElement.dataset[k] === document.documentElement.dataset.build)"
        }
    };
    let mut kept = Vec::new();
    let [(v1, _), (v2, _), (v3, _), (v4, _), (v5, _), (v6, _), (gone, _), (dev, _)] = builds;
    for dir in [&v1, &v2, &v3, &v4, &v5, &v6] {
        kept.push(web_offline::generate(root, dir)?);
    }
    // The site without the app: no worker, no build.json.
    for file in ["sw.js", "build.json"] {
        let _ = std::fs::remove_file(gone.join(file));
    }
    // A development build, as `trunk serve` writes it: no build.json, the retiring worker.
    let _ = std::fs::remove_file(dev.join("build.json"));
    web_offline::retire(root, &dev)?;

    let server = Server::start(v2.clone())?;
    let browser = Chrome::launch(&chrome, &work.0.join("profile"))?;
    println!("web-offline-test: {} ({})", browser.version()?, chrome.display());
    let mut cdp = browser.connect()?;
    // Every file any build keeps, by name (the state counts a cache's entries among them).
    let mut files = std::collections::BTreeSet::new();
    for dir in [&v1, &v2, &v3, &v4, &v5, &v6] {
        let path = dir.join("build.json");
        let build: Value =
            std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(|| format!("{}: not readable", path.display()))?;
        files.extend(build["files"].as_array().into_iter().flatten().filter_map(|f| f["file"].as_str().map(str::to_string)));
    }
    let state_js = STATE_JS.replace("STARTED", started).replace("BUILD_FILES", &json!(files.into_iter().collect::<Vec<_>>()).to_string());
    let count = std::cell::Cell::new(0);
    // Run once, just before the next launch's page navigation is issued (see the update in another
    // tab below).
    let on_navigate: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::new(None);
    let launch_at = |cdp: &mut Cdp, at: &str, build: &str| -> Result<Duration, String> {
        let n = count.get() + 1;
        count.set(n);
        let t = Instant::now();
        let search = format!("?launch={n}");
        let what = format!("launch {n} starts build {build}");
        // One retry: on a heavily loaded machine a launch can stall past the timeout. Loading the
        // same page again must still start the same build.
        for attempt in 1..=2 {
            if let Some(f) = on_navigate.borrow_mut().take() {
                f();
            }
            let r = cdp.call("Page.navigate", json!({ "url": format!("http://127.0.0.1:{}{at}?launch={n}", server.port) }))?;
            if let Some(e) = r["errorText"].as_str().filter(|e| !e.is_empty()) {
                return Err(format!("launch {n} (build {build}): the page didn't load: {e}"));
            }
            match wait_for(cdp, &state_js, &what, |s| {
                s["search"] == search.as_str() && s["ready"] == "complete" && s["build"] == build && s["started"] == true
            }) {
                Ok(()) => return Ok(t.elapsed()),
                Err(e) if attempt == 1 => println!("retry {e}"),
                Err(e) => return Err(e),
            }
        }
        unreachable!()
    };
    let launch = |cdp: &mut Cdp, build: &str| launch_at(cdp, PREFIX, build);
    // The page is controlled by the worker, which keeps exactly this build's files (and the mark
    // that they are all there).
    let keeps = |i: usize| {
        let (name, n) = kept.get(i).map(|(v, n)| (cache_name(PREFIX, v), n + 1)).unwrap_or_default();
        move |s: &Value| s["controlled"] == true && s["kept"] == json!({ name.clone(): n })
    };
    let step = |what: &str, t: Duration| println!("ok    {what} ({:.1}s)", t.as_secs_f64());

    server.set(Mode::Serve(v1.clone()));
    let t = launch(&mut cdp, "v1")?;
    wait_for(&mut cdp, &state_js, "the worker keeps build v1", keeps(0))?;
    // The worker kept the page's own download of the app's wasm instead of asking again.
    if site.is_none() && server.app_wasm.load(Ordering::SeqCst) != 1 {
        return Err(format!("app-v1.wasm was asked for {} times, not once (by the page)", server.app_wasm.load(Ordering::SeqCst)));
    }
    step("online: build v1 starts and is kept for offline use, the app downloaded once", t);

    server.set(Mode::Refuse);
    step("offline: build v1 starts from the kept copy", launch(&mut cdp, "v1")?);
    if site.is_none() {
        // The page kept v1's large wasm.
        check_kept_in_parts(&mut cdp, "v1")?;
        check_unfinished_parts(&mut cdp, "v1")?;
        check_parts_read_under_lock(&mut cdp, "v1")?;
        check_compute_bundle(&mut cdp, "v1")?;
    }

    // The other copy is always online, with build v2.
    let asked = server.app_wasm.load(Ordering::SeqCst);
    let t = launch_at(&mut cdp, ELSEWHERE, "v2")?;
    let elsewhere = kept.get(1).map(|(v, n)| (cache_name(ELSEWHERE, v), n + 1)).unwrap_or_default();
    wait_for(&mut cdp, &state_js, "the other copy keeps build v2", |s| {
        s["controlled"] == true && s["kept"] == json!({ elsewhere.0.clone(): elsewhere.1 })
    })?;
    // v2's wasm is too small to have parts; the page keeps its download of it too.
    let asked = server.app_wasm.load(Ordering::SeqCst) - asked;
    if site.is_none() && asked != 1 {
        return Err(format!("app-v2.wasm was asked for {asked} times, not once (by the page)"));
    }
    launch(&mut cdp, "v1")?;
    step("another copy at another path keeps its own build; offline, v1 still starts here", t);

    server.set(Mode::Flaky(v2.clone()));
    step("flaky: build v2 can't be downloaded whole, so v1 starts", launch(&mut cdp, "v1")?);

    server.set(Mode::Flaky(v3.clone()));
    let t = launch(&mut cdp, "v1")?;
    let [kept1, kept3] = [0, 2].map(|i| kept.get(i).map(|(v, _)| cache_name(PREFIX, v)).unwrap_or_default());
    wait_for(&mut cdp, &state_js, "only v1 and v3's unfinished download are kept", |s| {
        s["caches"].as_object().is_some_and(|c| c.len() == 2 && c.contains_key(&kept1) && c.contains_key(&kept3))
    })?;
    step("flaky again: build v3 neither, so v1 starts; v2's unfinished download is dropped", t);

    let name2_ = cache_name(PREFIX, &kept.get(1).map(|(v, _)| v.clone()).unwrap_or_default());
    let asked = server.slow.load(Ordering::SeqCst);
    server.set(Mode::FailFast(v2.clone()));
    let t = launch(&mut cdp, "v1")?;
    // The other files of v2 are asked for (and held) around the page's failure; let them go.
    // Only as many as the browser sends at once (less the page's connection) are sure to be
    // asked for: the page's failure cancels the download, and with it the files still waiting
    // for a connection (a real build has more files than that). And only the files v1 doesn't
    // have with the same bytes: the worker takes the others from the browser's HTTP cache, as a
    // real build's copies share most files. All of them but `index.html`, which fails at once.
    let others = changed_by(&v2, &v1)?.saturating_sub(1);
    server.wait_asked_slowly(asked + others.min(CONNECTIONS_PER_SERVER - 1))?;
    server.release();
    wait_for(&mut cdp, &state_js, "no download is left marked in progress", |s| s["caches"].get(&name2_).is_some() && s["filling"] == json!([]))?;
    step("one file fails at once, others are still coming: v1 starts; v2's isn't left in progress", t);

    server.set(Mode::Mixed(v3.clone(), v4.clone()));
    let t = launch(&mut cdp, "v1")?;
    let only_v1 = kept1.clone();
    wait_for(&mut cdp, &state_js, "v3 isn't marked complete", |s| s["complete"] == json!([only_v1.clone()]))?;
    step("deployed mid-download: v4's page doesn't fit v3's files, so v1 starts", t);

    server.set(Mode::Serve(v3.clone()));
    let t = launch(&mut cdp, "v3")?;
    wait_for(&mut cdp, &state_js, "the worker keeps build v3 only", keeps(2))?;
    step("update: build v3 starts on the first launch; only it stays kept", t);

    server.set(Mode::Refuse);
    step("offline: build v3 starts from the kept copy", launch(&mut cdp, "v3")?);
    if site.is_none() {
        // The worker kept v3's, as part of the update.
        check_kept_in_parts(&mut cdp, "v3")?;
    }

    server.set(Mode::Hang);
    let t = launch(&mut cdp, "v3")?;
    if t < SLOW_NETWORK_WAIT {
        return Err(format!("slow network: the kept copy started after {t:?}, before the network was given a chance"));
    }
    step("slow network: build v3 starts from the kept copy", t);

    // Every page was remembered long ago.
    let age = "caches.keys().then((ks) => Promise.all(ks.map(async (k) => {
      const c = await caches.open(k);
      if (k.startsWith('solidcraft-app-pages ')) for (const r of await c.keys()) {
        const page = await (await c.match(r)).json();
        await c.put(r, new Response(JSON.stringify({ ...page, at: 0 })));
      }
    }))).then(() => true)";
    // A second tab runs v3. Build v4 is deployed, past the HTTP cache's ten minutes (only the
    // worker's copies hold v3); while this tab's launch waits for build.json, the other tab
    // updates the worker to v4 and leaves. No other page uses v3 then: only the launched page
    // keeps it (v4's worker takes over once the launch has ended).
    server.set(Mode::Serve(v3.clone()));
    let mut other = browser.new_tab()?;
    launch(&mut other, "v3")?;
    server.set(Mode::SlowCheck(v4.clone()));
    cdp.call("Network.clearBrowserCache", json!({}))?;
    other.eval(age)?;
    cdp.call("Page.navigate", json!({ "url": "about:blank" }))?;
    // The other tab updates once the launch is waiting for build.json, and leaves.
    // Only a check made after this launch's navigation begins counts: another tab's check, late on a
    // loaded machine, must not start the update before the launch has loaded its files (the new
    // worker would then serve the new build's files to the old build's page).
    let waiting = server.checks.clone();
    let before = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(usize::MAX));
    *on_navigate.borrow_mut() = Some(Box::new({
        let (before, waiting) = (before.clone(), waiting.clone());
        move || before.store(waiting.load(Ordering::SeqCst), Ordering::SeqCst)
    }));
    let updater = std::thread::spawn(move || -> Result<Cdp, String> {
        let t = Instant::now();
        loop {
            let b = before.load(Ordering::SeqCst);
            if b != usize::MAX && waiting.load(Ordering::SeqCst) > b {
                break;
            }
            if t.elapsed() > LAUNCH_TIMEOUT {
                return Err("the launch never asked for build.json".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        other.eval(
            "navigator.serviceWorker.getRegistration().then((r) => {
              setTimeout(() => { r.update(); location.replace('about:blank'); }, 0);
              return true;
            })",
        )?;
        Ok(other)
    });
    let t = launch(&mut cdp, "v3")?;
    let mut other = updater.join().map_err(|_| "the updating tab panicked".to_string())??;
    let [name3, name4] = [2, 3].map(|i| kept.get(i).map(|(v, _)| cache_name(PREFIX, v)).unwrap_or_default());
    wait_for(&mut cdp, &state_js, "v4's worker keeps v4, v3's copy retired", |s| {
        s["kept"].as_object().is_some_and(|k| k.len() == 1 && k.contains_key(&name4))
            && s["retired"].as_array().is_some_and(|r| r.contains(&json!(name3)))
            && s["settled"] == true
    })?;
    step("update in another tab: the kept v3 still starts; its copy is retired, not deleted", t);
    // The page still open is v3's: a file it asks for now comes from v3's copy, not from v4 which the
    // worker has taken over with (nor from the network, which serves v4).
    let shared = cdp.eval("fetch('shared.js?later', { cache: 'no-store' }).then((r) => r.text())")?;
    if !shared.as_str().is_some_and(|text| text.contains("\"v3\"")) {
        let records = cdp
            .eval(
                "caches.keys().then(async (ks) => { const out = {}; for (const k of ks) if (k.startsWith('solidcraft-app-pages ')) { const c = await caches.open(k); for (const r of await c.keys()) out[r.url] = await (await c.match(r)).text(); } return out; })",
            )
            .unwrap_or_default();
        // Whether the request went through the worker at all (workerStart is 0 when it did not).
        let how = cdp
            .eval(
                "(async () => { const e = performance.getEntriesByType('resource').filter((r) => r.name.includes('shared.js?later')).pop(); const reg = await navigator.serviceWorker.getRegistration(); return { workerStart: e ? e.workerStart : null, controller: navigator.serviceWorker.controller ? navigator.serviceWorker.controller.state : null, active: reg && reg.active ? reg.active.state : null, installing: Boolean(reg && reg.installing), waiting: Boolean(reg && reg.waiting) }; })()",
            )
            .unwrap_or_default();
        return Err(format!("the open v3 page was given another build's file after the update: {shared}; page records: {records}; request: {how}"));
    }
    if site.is_none() {
        check_compute_bundle(&mut cdp, "v3")?;
    }
    // A page whose record is lost never gets the worker's build instead: its request fails visibly.
    let lost = cdp.eval(
        "caches.keys().then(async (ks) => {
          for (const k of ks) if (k.startsWith('solidcraft-app-pages ')) { const c = await caches.open(k); for (const r of await c.keys()) await c.delete(r); }
          return (await fetch('shared.js?lost', { cache: 'no-store' })).status;
        })",
    )?;
    if lost != json!(503) {
        return Err(format!("a page with no remembered build was answered with status {lost}, not the visible failure (503)"));
    }
    other.call("Page.close", json!({}))?;

    server.set(Mode::Serve(v4));
    cdp.eval(age)?;
    // The page on screen still uses v3 while the next one loads; the launch after that deletes it.
    let t = launch(&mut cdp, "v4")?;
    launch(&mut cdp, "v4")?;
    wait_for(&mut cdp, &state_js, "the retired copies are deleted", |s| s["retired"] == json!([]))?;
    step("no open page uses them any more: the retired copies are deleted; v4 starts", t);

    // v5's worker installs, its files coming slowly; meanwhile v6 is deployed and launched.
    let update = "navigator.serviceWorker.getRegistration().then((r) => { r.update(); return true; })";
    let name5 = kept.get(4).map(|(v, _)| cache_name(PREFIX, v)).unwrap_or_default();
    let asked = server.slow.load(Ordering::SeqCst);
    server.set(Mode::SlowFiles(v5.clone(), v6.clone()));
    cdp.eval(update)?;
    wait_for(&mut cdp, &state_js, "v5's worker starts downloading", |s| s["caches"].get(&name5).is_some())?;
    // Chrome sends a server at most six requests at once: a build with more files has the rest
    // wait for the first ones. v6 is deployed once all of v5's files that v6 changes are asked for
    // (any asked later would get v6's file, which rightly ends v5's download, but that isn't this
    // step). The others may never be asked for: the worker takes a copy from the browser's HTTP
    // cache when its SHA-256 is v5's, as a real build's copies share most files.
    server.wait_asked_slowly(asked + changed_by(&v5, &v6)?)?;
    server.set(Mode::Serve(v6));
    // v5's files are still held while v6 launches; they come once v6 has started.
    let t = launch(&mut cdp, "v6")?;
    server.release();
    // The app and its Forms worker are one wasm (#24433), so a finished download is a complete build.
    wait_for(&mut cdp, &state_js, "v5's download is finished, not dropped", |s| s["complete"].as_array().is_some_and(|c| c.contains(&json!(name5))))?;
    cdp.eval(update)?;
    wait_for(&mut cdp, &state_js, "the worker keeps build v6", keeps(5))?;
    step("overlapping downloads: v6 starts; v5's worker still finishes its own; v6 takes over", t);

    // The page stays open while two updates fail in a row: only installs run, no launch.
    let [name2, name3] = [1, 2].map(|i| kept.get(i).map(|(v, _)| cache_name(PREFIX, v)).unwrap_or_default());
    let t = Instant::now();
    server.set(Mode::Flaky(v2.clone()));
    cdp.eval(update)?;
    wait_for(&mut cdp, &state_js, "v2's update fails, leaving an unfinished download", |s| {
        s["caches"].get(&name2).is_some() && s["filling"] == json!([])
    })?;
    server.set(Mode::Flaky(v3.clone()));
    cdp.eval(update)?;
    wait_for(&mut cdp, &state_js, "v3's install drops v2's unfinished download", |s| {
        s["caches"].get(&name3).is_some() && s["caches"].get(&name2).is_none() && s["filling"] == json!([])
    })?;
    step("two failed updates with no launch: the second's install drops the first's leftovers", t.elapsed());

    server.set(Mode::Serve(gone));
    step("app removed (no build.json): the site's page starts from the network", launch(&mut cdp, "gone")?);
    server.set(Mode::Serve(work.0.join("nothing")));
    step("nothing deployed (every file 404): v6 starts from the kept copy", launch(&mut cdp, "v6")?);
    server.set(Mode::Refuse);
    step("offline: build v6 still starts from the kept copy", launch(&mut cdp, "v6")?);

    // In a tab of its own: in the tab that was redirected, Chrome skipped the next launch's check
    // for a new worker (the development build's step below needs it).
    server.set(Mode::SignIn);
    let t = Instant::now();
    let mut tab = browser.new_tab()?;
    tab.call("Page.navigate", json!({ "url": format!("http://127.0.0.1:{}{PREFIX}", server.port) }))?;
    wait_for(&mut tab, "location.pathname", "the sign-in page is shown", |p| p == SIGN_IN)?;
    tab.call("Page.close", json!({}))?;
    step("sign-in in front of the app: the launch shows the sign-in, not the kept v6", t.elapsed());

    server.set(Mode::Serve(dev));
    let t = launch(&mut cdp, "dev")?;
    wait_for(&mut cdp, &state_js, "the worker retires", |s| s["registered"] == 0 && s["caches"] == json!({}))?;
    step("development build deployed: it starts while the worker retires and drops what it kept", t);
    let t = launch(&mut cdp, "dev")?;
    wait_for(&mut cdp, &state_js, "no worker", |s| s["controlled"] == false && s["registered"] == 0)?;
    step("development build: starts from the network", t);

    let broken = work.0.join("broken");
    loading_page(root, &broken)?;
    server.set(Mode::Breaks(broken.clone(), Arc::new(AtomicUsize::new(2))));
    let t = Instant::now();
    cdp.call("Page.navigate", json!({ "url": format!("http://127.0.0.1:{}{PREFIX}?broken=2", server.port) }))?;
    wait_for(&mut cdp, LOADING_STATE_JS, "the loading screen says that it tries again", |s| {
        s["search"] == "?broken=2" && s["text"].as_str().is_some_and(|text| text.contains("Trying again"))
    })?;
    wait_for(&mut cdp, LOADING_STATE_JS, "the wasm is whole after two broken downloads", |s| s["search"] == "?broken=2" && s["whole"] == true)?;
    step("the wasm's download breaks off twice: the page asks again and has the whole file", t.elapsed());

    server.set(Mode::Breaks(broken.clone(), Arc::new(AtomicUsize::new(usize::MAX))));
    let t = Instant::now();
    cdp.call("Page.navigate", json!({ "url": format!("http://127.0.0.1:{}{PREFIX}?broken=all", server.port) }))?;
    wait_for(&mut cdp, LOADING_STATE_JS, "the loading screen gives up and offers Try again", |s| {
        s["search"] == "?broken=all"
            && s["retry"] == true
            && s["text"].as_str().is_some_and(|text| text.contains("failed to start: the download broke off"))
    })?;
    server.set(Mode::Serve(broken.clone()));
    cdp.eval("document.getElementById('solidcraft_retry').click()")?;
    wait_for(&mut cdp, LOADING_STATE_JS, "Try again starts it", |s| s["whole"] == true && s["retry"] == false)?;
    step("it breaks off every time: the page says so, and Try again starts it", t.elapsed());

    let gone = work.0.join("gone");
    loading_page(root, &gone)?;
    std::fs::remove_file(gone.join(BREAKING_WASM)).map_err(|e| format!("{BREAKING_WASM}: {e}"))?;
    server.set(Mode::Breaks(broken, Arc::new(AtomicUsize::new(usize::MAX))));
    let t = Instant::now();
    cdp.call("Page.navigate", json!({ "url": format!("http://127.0.0.1:{}{PREFIX}?broken=gone", server.port) }))?;
    wait_for(&mut cdp, LOADING_STATE_JS, "the loading screen says that it tries again", |s| {
        s["search"] == "?broken=gone" && s["text"].as_str().is_some_and(|text| text.contains("Trying again"))
    })?;
    server.set(Mode::Serve(gone));
    wait_for(&mut cdp, LOADING_STATE_JS, "the loading screen says what the server answered", |s| {
        s["search"] == "?broken=gone" && s["retry"] == true && s["text"].as_str().is_some_and(|text| text.contains("the server answered 404"))
    })?;
    step("it breaks off and is then gone from the server: the page says what the server answered", t.elapsed());
    println!("web-offline-test: passed");
    Ok(())
}

/// What a launch shows: the page, which build it is, whether it started, the worker's caches.
const STATE_JS: &str = "(async () => {
  const scope = new URL('.', location.href).href;
  const prefix = 'solidcraft-app ' + new URL(scope).pathname + ' ';
  const caches_ = {}, kept = {}, retired = [], complete = [];
  // Each cache is read with `caches.match`, never opened: opening a cache that a worker has just
  // deleted makes it again (empty), and nothing would delete it after that.
  const marks = ['build-complete', 'build-retired'];
  for (const k of await caches.keys()) {
    if (!k.startsWith(prefix)) continue;
    const here = async (file) => Boolean(await caches.match(new URL(file, scope).href, { cacheName: k }));
    let n = 0;
    for (const file of BUILD_FILES.concat(marks)) if (await here(file) || await here(`${file}~part/0`)) n += 1;
    caches_[k] = n;
    if (await here('build-complete')) complete.push(k);
    if (await here('build-retired')) retired.push(k);
    else kept[k] = n;
  }
  const filling = (await navigator.locks.query()).held.map((l) => l.name).filter((n) => n.startsWith(prefix));
  return { search: location.search, ready: document.readyState, build: document.documentElement.dataset.build ?? null,
    scriptStartedBuild: document.documentElement.dataset.started ?? null,
    scriptSharedBuild: document.documentElement.dataset.shared ?? null,
    started: STARTED, controlled: !!navigator.serviceWorker.controller, caches: caches_, kept, retired, complete, filling,
    registered: (await navigator.serviceWorker.getRegistrations()).filter((r) => r.scope === scope).length,
    // The newest worker is active and controls this page (not still taking over from an older one).
    settled: await navigator.serviceWorker.getRegistration(scope).then((r) => Boolean(r && r.active && r.active.state === 'activated'
      && !r.installing && !r.waiting && navigator.serviceWorker.controller && navigator.serviceWorker.controller.state === 'activated')) };
})()";

/// What the page of [`loading_page`] shows, and whether it has the whole wasm (null until then).
const LOADING_STATE_JS: &str = "({ search: location.search, whole: window.wholeWasm ?? null,
    text: document.getElementById('solidcraft_progress_text').textContent, retry: !document.getElementById('solidcraft_retry').hidden })";

/// The wasm of [`loading_page`]: named `app-` so that the browser keeps no copy of it (see `answer`),
/// and every launch downloads it.
const BREAKING_WASM: &str = "app-0123456789abcdef_bg.wasm";

/// A page with the loading screen and scripts of the web app's own index.html, whose wasm is long
/// enough to break off in the middle: an empty module with a custom section of known bytes.
fn loading_page(root: &Path, dir: &Path) -> Result<(), String> {
    const LENGTH: usize = 400_000;
    let path = root.join("apps/solidcraft-web/index.html");
    let html = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let screen = html.split_once("<div id=\"solidcraft_loading\">").and_then(|(_, rest)| rest.split_once("</body>"));
    let (screen, _) = screen.ok_or("apps/solidcraft-web/index.html has no loading screen")?;
    let app = format!(
        "<script type=\"module\">
          const bytes = new Uint8Array(await (await fetch('{BREAKING_WASM}')).arrayBuffer());
          await WebAssembly.instantiate(bytes);
          window.wholeWasm = bytes.length === {} && bytes.subarray(15).every((b, i) => b === i % 251);
        </script>",
        LENGTH + 15
    );
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let page = format!("<!DOCTYPE html>\n<html lang=\"en\">\n<body>\n<div id=\"solidcraft_loading\">{screen}{app}\n</body>\n</html>\n");
    std::fs::write(dir.join("index.html"), page).map_err(|e| format!("index.html: {e}"))?;
    // The section's length counts its two bytes of name; in LEB128, padded to four bytes.
    let length = LENGTH + 2;
    let mut wasm = b"\0asm\x01\0\0\0\0".to_vec();
    wasm.extend((0..4).map(|i| ((length >> (7 * i)) & 0x7f) as u8 | if i < 3 { 0x80 } else { 0 }));
    wasm.extend([1, b'x']);
    wasm.extend((0..LENGTH).map(|i| (i % 251) as u8));
    std::fs::write(dir.join(BREAKING_WASM), wasm).map_err(|e| format!("{BREAKING_WASM}: {e}"))
}

/// How many files of `build` `next` changes: has with other bytes, or doesn't have.
fn changed_by(build: &Path, next: &Path) -> Result<usize, String> {
    let path = build.join("build.json");
    let json: Value =
        std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(|| format!("{}: not readable", path.display()))?;
    let files = json["files"].as_array().into_iter().flatten().filter_map(|f| f["file"].as_str());
    Ok(files.filter(|f| changes(build, next, f)).count())
}

/// `next` has `file` with other bytes than `build`, or doesn't have it.
fn changes(build: &Path, next: &Path, file: &str) -> bool {
    std::fs::read(next.join(file)).ok() != std::fs::read(build.join(file)).ok()
}

/// The worker's cache for a build of the copy at `path` (sw.js's CACHE_PREFIX + version).
fn cache_name(path: &str, version: &str) -> String {
    format!("solidcraft-app {path} {version}")
}

/// A real build must hold what the generator writes for its files: `build.json`, and a `sw.js`
/// with them (not the retiring one a debug build gets).
fn check_site(root: &Path, site: &Path, scratch: &Path) -> Result<(), String> {
    copy_dir(site, scratch)?;
    web_offline::generate(root, scratch)?;
    for file in ["sw.js", "build.json"] {
        let built =
            std::fs::read(site.join(file)).map_err(|e| format!("{}: {e} (build it with `trunk build --release`)", site.join(file).display()))?;
        let expected = std::fs::read(scratch.join(file)).map_err(|e| format!("{}: {e}", scratch.join(file).display()))?;
        if built != expected {
            return Err(format!("{}: not what `cargo xtask web-offline` writes for this build (was it a release build?)", site.join(file).display()));
        }
    }
    Ok(())
}

/// Poll the page's state until `done` (errors while a page is loading count as not yet).
fn wait_for(cdp: &mut Cdp, state_js: &str, what: &str, done: impl Fn(&Value) -> bool) -> Result<(), String> {
    let t = Instant::now();
    let mut last = Value::Null;
    while t.elapsed() < LAUNCH_TIMEOUT {
        match cdp.eval(state_js) {
            Ok(s) if done(&s) => return Ok(()),
            Ok(s) => last = s,
            Err(e) => last = Value::String(e),
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(format!("{what}: timed out after {LAUNCH_TIMEOUT:?}; last state: {last}"))
}

/// `<html …>` with `data-build="build"`.
fn mark(html: &str, build: &str) -> Result<String, String> {
    if !html.contains("<html") {
        return Err("index.html has no <html> tag".into());
    }
    Ok(html.replacen("<html", &format!("<html data-build=\"{build}\""), 1))
}

/// The service worker registration from the web app's index.html (so the stand-in uses it).
fn registration_script(root: &Path) -> Result<String, String> {
    let path = root.join("apps/solidcraft-web/index.html");
    let html = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let at = html.find("serviceWorker").ok_or("apps/solidcraft-web/index.html doesn't register the service worker")?;
    let start = html.get(..at).and_then(|h| h.rfind("<script>")).ok_or("index.html: no <script> around the registration")?;
    let end = html.get(at..).and_then(|h| h.find("</script>")).map(|e| at + e + "</script>".len()).ok_or("index.html: unclosed <script>")?;
    html.get(start..end).map(str::to_string).ok_or_else(|| "index.html: bad registration script".into())
}

/// The stand-in's script and wasm for the compute worker, named as Trunk names the app's.
const STAND_IN_GLUE: &str = "solidcraft-web-0123456789abcdef.js";
const STAND_IN_WASM: &str = "solidcraft-web-0123456789abcdef_bg.wasm";

/// Start the stand-in's compute worker as the app does (`compute-worker.js`, sent the app's script
/// and wasm) and read which build's script it ran.
fn check_compute_bundle(cdp: &mut Cdp, build: &str) -> Result<(), String> {
    let result = cdp.eval(&format!(
        "new Promise((resolve, reject) => {{
            const worker = new Worker('compute-worker.js', {{type: 'module'}});
            const timeout = setTimeout(() => {{ worker.terminate(); reject(new Error('compute worker timed out')); }}, 15000);
            worker.onmessage = e => {{ clearTimeout(timeout); worker.terminate(); resolve(e.data); }};
            worker.onerror = e => {{ clearTimeout(timeout); worker.terminate(); reject(new Error(e.message || 'compute worker could not start')); }};
            worker.postMessage({{glue: './{STAND_IN_GLUE}', wasm: './{STAND_IN_WASM}'}});
        }})"
    ))?;
    if result != build {
        return Err(format!("the compute worker for {build} returned {result}"));
    }
    Ok(())
}

/// A valid module that is kept in two parts (`web_offline::PART_SIZE`), as a real app's is in many:
/// the magic bytes and version, then a custom section whose bytes don't repeat from part to part.
fn large_wasm(build: &str) -> Vec<u8> {
    let content = [&[build.len() as u8], build.as_bytes()].concat();
    let content: Vec<u8> = content.into_iter().chain((0..web_offline::PART_SIZE + 1000).map(|i| (i % 251) as u8)).collect();
    let mut wasm = b"\0asm\x01\0\0\0\0".to_vec();
    // The section's size, in LEB128.
    let mut size = content.len();
    while size > 0x7f {
        wasm.push((size & 0x7f) as u8 | 0x80);
        size >>= 7;
    }
    wasm.push(size as u8);
    wasm.extend(content);
    wasm
}

/// Offline: the app's wasm is kept in parts, never whole (#42290), and comes back as it was built.
fn check_kept_in_parts(cdp: &mut Cdp, build: &str) -> Result<(), String> {
    let result = cdp.eval(&format!(
        "(async () => {{
            const at = new URL('app-{build}.wasm', location.href).href;
            const kept = async (url) => Boolean(await caches.match(url));
            const bytes = await (await fetch(at)).arrayBuffer();
            const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
            return {{ whole: await kept(at), parts: [await kept(at + '~part/0'), await kept(at + '~part/1'), await kept(at + '~part/2')],
                valid: WebAssembly.validate(bytes), sha256: Array.from(digest, (b) => b.toString(16).padStart(2, '0')).join('') }};
        }})()"
    ))?;
    let expected = json!({ "whole": false, "parts": [true, true, false], "valid": true, "sha256": web_offline::sha256(&large_wasm(build)) });
    if result != expected {
        return Err(format!("app-{build}.wasm offline: {result}, not {expected}"));
    }
    Ok(())
}

/// Offline: parts of a build that isn't complete are never answered with, as some may be missing.
fn check_unfinished_parts(cdp: &mut Cdp, build: &str) -> Result<(), String> {
    let result = cdp.eval(&format!(
        "(async () => {{
            const at = new URL('app-{build}.wasm', location.href).href, mark = new URL('build-complete', location.href).href;
            const names = await caches.keys();
            const name = (await Promise.all(names.map(async (n) => (await caches.match(at + '~part/0', {{ cacheName: n }})) && n))).find(Boolean);
            const cache = await caches.open(name), complete = await cache.match(mark);
            await cache.delete(mark);
            const answered = await fetch(at).then((r) => r.ok, () => false);
            await cache.put(mark, complete);
            return {{ answered, again: await fetch(at).then((r) => r.ok, () => false) }};
        }})()"
    ))?;
    if result != json!({ "answered": false, "again": true }) {
        return Err(format!("app-{build}.wasm from an unfinished build: {result}"));
    }
    Ok(())
}

/// Offline: a build's cache can't be deleted between two parts of an answer, which would then be cut
/// short: the worker reads them under the build's lock, so it waits for whoever holds the lock alone.
fn check_parts_read_under_lock(cdp: &mut Cdp, build: &str) -> Result<(), String> {
    let result = cdp.eval(&format!(
        "(async () => {{
            const at = new URL('app-{build}.wasm', location.href).href, last = at + '~part/1';
            const names = await caches.keys();
            const name = (await Promise.all(names.map(async (n) => (await caches.match(last, {{ cacheName: n }})) && n))).find(Boolean);
            const cache = await caches.open(name), kept = await cache.match(last);
            let answer;
            await navigator.locks.request(name, async () => {{
                await cache.delete(last);
                answer = fetch(at).then(async (r) => (r.ok ? (await r.arrayBuffer()).byteLength : `HTTP ${{r.status}}`)).catch(String);
                await Promise.race([answer, new Promise((done) => setTimeout(done, 500))]);
                await cache.put(last, kept);
            }});
            return await answer;
        }})()"
    ))?;
    let expected = json!(large_wasm(build).len());
    if result != expected {
        return Err(format!("app-{build}.wasm while its build's lock was held: {result}, not {expected} bytes"));
    }
    Ok(())
}

/// A stand-in app: a page and a content-named script, as Trunk builds them.
fn stand_in(dir: &Path, build: &str, registration: &str, loader: &str) -> Result<(), String> {
    let write = |name: &str, text: String| std::fs::write(dir.join(name), text).map_err(|e| format!("{name}: {e}"));
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let page = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head><meta charset=\"utf-8\"><title>Offline test</title></head>\n<body>\n<script src=\"app-{build}.js\"></script>\n<script src=\"shared.js\"></script>\n{registration}\n<script type=\"module\">await WebAssembly.instantiateStreaming(fetch(\"app-{build}.wasm\"));</script>\n</body>\n</html>\n"
    );
    write("index.html", mark(&page, build)?)?;
    write(&format!("app-{build}.js"), format!("document.documentElement.dataset.started = \"{build}\";\n"))?;
    write("shared.js", format!("document.documentElement.dataset.shared = \"{build}\";\n"))?;
    // The app's wasm, which the page fetches itself (as Trunk's loader does) and keeps for the worker.
    let app = if matches!(build, "v1" | "v3") { large_wasm(build) } else { b"\0asm\x01\0\0\0".to_vec() };
    std::fs::write(dir.join(format!("app-{build}.wasm")), app).map_err(|e| e.to_string())?;
    if matches!(build, "v1" | "v3" | "v4") {
        write("compute-worker.js", loader.to_string())?;
        // As wasm-bindgen's script: `init` instantiates the wasm (the app's `main` then runs).
        write(
            STAND_IN_GLUE,
            format!(
                "export default async function init({{ module_or_path }}) {{\n  const wasm = module_or_path instanceof WebAssembly.Module ? module_or_path : await (await fetch(module_or_path)).arrayBuffer();\n  await WebAssembly.instantiate(wasm);\n  self.postMessage(\"{build}\");\n}}\n"
            ),
        )?;
        // A valid empty module: the Wasm magic bytes followed by binary format version 1.
        std::fs::write(dir.join(STAND_IN_WASM), b"\0asm\x01\0\0\0").map_err(|e| e.to_string())?;
    }
    // More files than the browser asks for at once, as in a real build (icons, styles, wasm).
    std::fs::create_dir_all(dir.join("icons")).map_err(|e| format!("icons: {e}"))?;
    for i in 0..CONNECTIONS_PER_SERVER {
        write(&format!("icons/{i}.txt"), format!("{build} {i}\n"))?;
    }
    std::fs::create_dir_all(dir.join("fonts")).map_err(|e| format!("fonts: {e}"))?;
    write("fonts/on-demand.txt", format!("{build}\n"))
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for e in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let e = e.map_err(|e| format!("{}: {e}", from.display()))?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
        }
    }
    Ok(())
}

/// A scratch directory, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<TempDir, String> {
        let dir = std::env::temp_dir().join(format!("solidcraft-web-offline-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(TempDir(dir))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---- The site's server -----------------------------------------------------------------------

#[derive(Clone)]
enum Mode {
    /// Online, serving this build.
    Serve(PathBuf),
    /// Offline: connections close unanswered.
    Refuse,
    /// Flaky: the build's `build.json` and `sw.js` come; its files fail.
    Flaky(PathBuf),
    /// Mid-deployment: the first build, but the second one's `index.html`.
    Mixed(PathBuf, PathBuf),
    /// The network hangs: connections stay open, unanswered (until the mode changes).
    Hang,
    /// Online, serving this build, but `build.json` hangs (until the mode changes), and `sw.js`
    /// waits for the first `build.json` request: the browser's own check for a new worker, which
    /// a navigation makes, must not install it before the launch is waiting for `build.json`.
    SlowCheck(PathBuf),
    /// Online, serving this build, but its files (not `build.json`, `sw.js`) that the second build
    /// lacks are held until `Server::release`. A file both builds have (`index.html`, a name that
    /// no build changes) is served: the browser would make a request for the second build's copy
    /// wait for the held one, and the launch of the second build must not depend on the first.
    SlowFiles(PathBuf, PathBuf),
    /// Like SlowFiles, but `index.html` fails at once (and isn't counted as asked for).
    FailFast(PathBuf),
    /// Online, serving this build, but the connection drops halfway through a wasm this many times.
    Breaks(PathBuf, Arc<AtomicUsize>),
    /// A sign-in in front of the app (an expired session): every request is redirected to
    /// SIGN_IN on another origin.
    SignIn,
}

struct Server {
    port: u16,
    mode: Arc<Mutex<Mode>>,
    /// How many files that the next build changes were asked for in Mode::SlowFiles (and files in Mode::FailFast).
    slow: Arc<AtomicUsize>,
    /// How many `build.json` requests were held in Mode::SlowCheck.
    checks: Arc<AtomicUsize>,
    /// How many times the stand-in's own wasm (`app-<build>.wasm`) was asked for.
    app_wasm: Arc<AtomicUsize>,
    /// Closed by Mode::SlowFiles, Mode::FailFast and Mode::SlowCheck: their held files wait until it opens
    /// (`Server::release`, or the first held `build.json`).
    gate: Arc<Gate>,
}

/// Responses wait here while it is closed.
struct Gate {
    open: Mutex<bool>,
    changed: Condvar,
}

impl Gate {
    fn set(&self, open: bool) {
        if let Ok(mut o) = self.open.lock() {
            *o = open;
            self.changed.notify_all();
        }
    }

    fn pass(&self) {
        if let Ok(mut o) = self.open.lock() {
            while !*o {
                match self.changed.wait(o) {
                    Ok(g) => o = g,
                    Err(_) => return,
                }
            }
        }
    }
}

impl Server {
    /// Serves the app at PREFIX in the server's mode, and `elsewhere` at ELSEWHERE (always online).
    fn start(elsewhere: PathBuf) -> Result<Server, String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("server: {e}"))?;
        let port = listener.local_addr().map_err(|e| format!("server: {e}"))?.port();
        let mode = Arc::new(Mutex::new(Mode::Refuse));
        let slow = Arc::new(AtomicUsize::new(0));
        let checks = Arc::new(AtomicUsize::new(0));
        let app_wasm = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Gate { open: Mutex::new(true), changed: Condvar::new() });
        let (shared, asked, held, wasm, door) = (mode.clone(), slow.clone(), checks.clone(), app_wasm.clone(), gate.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (shared, asked, held, wasm, door, elsewhere) =
                    (shared.clone(), asked.clone(), held.clone(), wasm.clone(), door.clone(), elsewhere.clone());
                std::thread::spawn(move || {
                    answer(stream, &shared, &Counters { slow: &asked, checks: &held, app_wasm: &wasm, gate: &door }, &elsewhere)
                });
            }
        });
        Ok(Server { port, mode, slow, checks, app_wasm, gate })
    }

    /// Wait until `n` files in all were asked for in Mode::SlowFiles.
    fn wait_asked_slowly(&self, n: usize) -> Result<(), String> {
        let t = Instant::now();
        while t.elapsed() < LAUNCH_TIMEOUT {
            if self.slow.load(Ordering::SeqCst) >= n {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(format!("only {} of {n} slow files were asked for", self.slow.load(Ordering::SeqCst)))
    }

    /// Let go of the files held back in Mode::SlowFiles and Mode::FailFast.
    fn release(&self) {
        self.gate.set(true);
    }

    fn set(&self, mode: Mode) {
        if matches!(mode, Mode::SlowFiles(..) | Mode::FailFast(_) | Mode::SlowCheck(_)) {
            self.gate.set(false);
        }
        if let Ok(mut m) = self.mode.lock() {
            *m = mode;
        }
    }
}

/// Hold a connection while the server's mode stays as it was.
fn hold(shared: &Mutex<Mode>, still: impl Fn(&Mode) -> bool) {
    loop {
        std::thread::sleep(Duration::from_millis(50));
        if !shared.lock().is_ok_and(|m| still(&m)) {
            return;
        }
    }
}

struct Counters<'a> {
    slow: &'a AtomicUsize,
    checks: &'a AtomicUsize,
    app_wasm: &'a AtomicUsize,
    gate: &'a Gate,
}

fn answer(mut stream: TcpStream, shared: &Mutex<Mode>, seen: &Counters, elsewhere: &Path) {
    let Ok(read) = stream.try_clone() else { return };
    let mut reader = BufReader::new(read);
    let mut request = String::new();
    if reader.read_line(&mut request).is_err() {
        return;
    }
    let mut port = "";
    let mut host = String::new();
    loop {
        let mut header = String::new();
        match reader.read_line(&mut header) {
            Ok(0) | Err(_) => return,
            Ok(_) if header == "\r\n" => break,
            Ok(_) => {
                if let Some(h) = header.strip_prefix("Host: ") {
                    host = h.trim().to_string();
                }
            }
        }
    }
    if let Some((_, p)) = host.rsplit_once(':') {
        port = p;
    }
    let path = request.split_whitespace().nth(1).unwrap_or("/");
    let path = path.split('?').next().unwrap_or_default();
    if path == SIGN_IN {
        let body = b"<!DOCTYPE html><html><body>Sign in</body></html>";
        let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(body));
        return;
    }
    let (file, other) = match path.strip_prefix(ELSEWHERE) {
        Some(f) => (Some(f), true),
        None => (path.strip_prefix(PREFIX), false),
    };
    let file = file.map(|f| if f.is_empty() { "index.html" } else { f }).filter(|f| !f.contains(".."));
    let app_wasm = file.is_some_and(|f| f.starts_with("app-") && f.ends_with(".wasm"));
    if app_wasm {
        seen.app_wasm.fetch_add(1, Ordering::SeqCst);
    }
    // The mode when the request comes, not when the connection was opened: Chrome opens
    // connections ahead of use.
    let mode = if other { Mode::Serve(elsewhere.to_path_buf()) } else { shared.lock().map(|m| m.clone()).unwrap_or(Mode::Refuse) };
    let small = file.is_some_and(|f| ["build.json", "sw.js"].contains(&f));
    let mut breaks = false;
    let (dir, flaky, slow_check) = match mode {
        Mode::Serve(dir) => (dir, false, false),
        Mode::Breaks(dir, left) => {
            breaks = file.is_some_and(|f| f.ends_with(".wasm")) && left.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok();
            (dir, false, false)
        }
        Mode::Flaky(dir) => (dir, true, false),
        Mode::SlowCheck(dir) => (dir, false, true),
        Mode::SlowFiles(dir, next) => {
            if let Some(f) = file.filter(|_| !small) {
                // Count shared names too: switching builds before their requests arrive would
                // serve the next build's other bytes and correctly cancel this download's hash
                // check. A file with the same bytes in both is served the same either way.
                if changes(&dir, &next, f) {
                    seen.slow.fetch_add(1, Ordering::SeqCst);
                }
                if !next.join(f).exists() {
                    seen.gate.pass();
                }
            }
            (dir, false, false)
        }
        Mode::FailFast(dir) => {
            if file == Some("index.html") {
                return;
            }
            if !small {
                seen.slow.fetch_add(1, Ordering::SeqCst);
                seen.gate.pass();
            }
            (dir, false, false)
        }
        Mode::Mixed(dir, next) => (if file == Some("index.html") { next } else { dir }, false, false),
        Mode::SignIn => {
            let head = format!("HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}{SIGN_IN}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let _ = stream.write_all(head.as_bytes());
            return;
        }
        Mode::Refuse => return,
        Mode::Hang => return hold(shared, |m| matches!(m, Mode::Hang)),
    };
    if slow_check && file == Some("sw.js") {
        seen.gate.pass();
    }
    if flaky && !small {
        return;
    }
    if slow_check && file == Some("build.json") {
        seen.checks.fetch_add(1, Ordering::SeqCst);
        seen.gate.set(true);
        return hold(shared, |m| matches!(m, Mode::SlowCheck(_)));
    }
    let body = file.and_then(|f| std::fs::read(dir.join(f)).ok());
    let kind = match file.and_then(|f| f.rsplit('.').next()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("json") => "application/json",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    };
    let (status, body) = match body {
        Some(b) => ("200 OK", b),
        None => ("404 Not Found", b"not found".to_vec()),
    };
    // GitHub Pages caches everything for ten minutes. The stand-in's shared.js is the exception:
    // with that, the browser would reuse an older build's copy without asking the worker (a real
    // build names its files after their contents), and the test checks the worker's choice.
    // The stand-in's wasm isn't kept by the browser at all, as Firefox keeps no file over 50 MB
    // (a real build's wasm is 80): the worker can only get it from the page or the network.
    let cache = if file == Some("shared.js") {
        "no-cache"
    } else if app_wasm {
        "no-store"
    } else {
        "max-age=600"
    };
    let head =
        format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: {cache}\r\nConnection: close\r\n\r\n", body.len());
    let sent = if breaks { body.get(..body.len() / 2).unwrap_or_default() } else { &body };
    let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(sent));
}

// ---- Headless Chrome ----------------------------------------------------------------------------

fn find_chrome() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CHROME") {
        return Some(PathBuf::from(p));
    }
    let installed = [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
    ];
    if let Some(p) = installed.iter().map(PathBuf::from).find(|p| p.is_file()) {
        return Some(p);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|d| ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"].map(|n| d.join(n)))
        .find(|p| p.is_file())
}

struct Chrome {
    child: Child,
    profile: PathBuf,
}

impl Chrome {
    fn launch(exe: &Path, profile: &Path) -> Result<Chrome, String> {
        let mut c = Command::new(exe);
        c.arg("--headless=new")
            .arg(format!("--user-data-dir={}", profile.display()))
            // Extensions installed for every profile of the machine (by policy, or by another program) would
            // arrive in this new profile while the test runs, and Chrome can stop the page's service worker
            // as one starts: the request it was answering then fails (#45642).
            .args(["--disable-extensions", "--remote-debugging-port=0", "--no-first-run", "--no-default-browser-check", "about:blank"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // Linux CI runners don't allow Chrome's sandbox; the browser only opens this test's pages.
        if cfg!(target_os = "linux") {
            c.arg("--no-sandbox");
        }
        let child = c.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
        Ok(Chrome { child, profile: profile.to_path_buf() })
    }

    /// The DevTools connection to Chrome's page.
    fn connect(&self) -> Result<Cdp, String> {
        let port = self.port()?;
        let list: Value = serde_json::from_slice(&http(port, "GET", "/json/list")?).map_err(|e| format!("/json/list: {e}"))?;
        let page = list.as_array().and_then(|l| l.iter().find(|t| t["type"] == "page")).ok_or("Chrome has no page to drive")?;
        Cdp::to_target(port, page)
    }

    /// Which browser this is, as `Chrome/159.0.8154.112`.
    fn version(&self) -> Result<String, String> {
        let about: Value = serde_json::from_slice(&http(self.port()?, "GET", "/json/version")?).map_err(|e| format!("/json/version: {e}"))?;
        Ok(about["Browser"].as_str().unwrap_or("unknown browser").to_string())
    }

    /// The DevTools connection to a new tab.
    fn new_tab(&self) -> Result<Cdp, String> {
        let port = self.port()?;
        let tab: Value = serde_json::from_slice(&http(port, "PUT", "/json/new?about:blank")?).map_err(|e| format!("/json/new: {e}"))?;
        Cdp::to_target(port, &tab)
    }

    fn port(&self) -> Result<u16, String> {
        let t = Instant::now();
        loop {
            // Chrome writes its DevTools port here once it listens.
            let file = std::fs::read_to_string(self.profile.join("DevToolsActivePort")).unwrap_or_default();
            if let Some(port) = file.lines().next().and_then(|l| l.trim().parse::<u16>().ok()) {
                return Ok(port);
            }
            if t.elapsed() > Duration::from_secs(30) {
                return Err("Chrome didn't start its DevTools server within 30 s".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Chrome {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn http(port: u16, method: &str, path: &str) -> Result<Vec<u8>, String> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).map_err(|e| format!("DevTools: {e}"))?;
    s.set_read_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
    write!(s, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").map_err(|e| format!("DevTools: {e}"))?;
    let mut r = BufReader::new(s);
    let mut length = 0;
    loop {
        let mut line = String::new();
        r.read_line(&mut line).map_err(|e| format!("DevTools: {e}"))?;
        if line == "\r\n" || line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            length = v.trim().parse().map_err(|_| "DevTools: bad Content-Length")?;
        }
    }
    let mut body = vec![0; length];
    r.read_exact(&mut body).map_err(|e| format!("DevTools: {e}"))?;
    Ok(body)
}

/// A minimal DevTools protocol client: JSON messages over a WebSocket.
struct Cdp {
    stream: TcpStream,
    next: u64,
}

impl Cdp {
    /// Connect to a target from Chrome's `/json` listing.
    fn to_target(port: u16, target: &Value) -> Result<Cdp, String> {
        let ws = target["webSocketDebuggerUrl"].as_str().ok_or("DevTools target without a WebSocket URL")?;
        let path = ws.split_once("//").and_then(|(_, rest)| rest.find('/').map(|i| &rest[i..])).ok_or("bad DevTools URL")?;
        Cdp::connect(port, path)
    }

    fn connect(port: u16, path: &str) -> Result<Cdp, String> {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| format!("DevTools: {e}"))?;
        stream.set_read_timeout(Some(LAUNCH_TIMEOUT)).map_err(|e| e.to_string())?;
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: c29saWRjcmFmdC10ZXN0IQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        .map_err(|e| format!("DevTools: {e}"))?;
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).map_err(|e| format!("DevTools handshake: {e}"))?;
            head.push(byte[0]);
            if head.len() > 8192 {
                return Err("DevTools handshake: no end of headers".into());
            }
        }
        if !head.starts_with(b"HTTP/1.1 101") {
            return Err(format!("DevTools handshake refused: {}", String::from_utf8_lossy(&head)));
        }
        Ok(Cdp { stream, next: 0 })
    }

    fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        // Client frames are masked (RFC 6455 §5.3).
        const MASK: [u8; 4] = [0x5a, 0x17, 0xc3, 0x8e];
        let mut frame = vec![0x80 | opcode];
        match payload.len() {
            n if n < 126 => frame.push(0x80 | n as u8),
            n if n <= 0xffff => {
                frame.push(0x80 | 126);
                frame.extend((n as u16).to_be_bytes());
            }
            n => {
                frame.push(0x80 | 127);
                frame.extend((n as u64).to_be_bytes());
            }
        }
        frame.extend(MASK);
        frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ MASK[i % 4]));
        self.stream.write_all(&frame).map_err(|e| format!("DevTools: {e}"))
    }

    fn recv(&mut self) -> Result<String, String> {
        let mut message = Vec::new();
        loop {
            let mut h = [0u8; 2];
            self.stream.read_exact(&mut h).map_err(|e| match e.kind() {
                // The read timeout ran out: Linux reports it as EAGAIN, which reads as a socket fault.
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
                    format!("DevTools: the page sent no reply within {LAUNCH_TIMEOUT:?}; the app may have stopped (a wasm panic shows in the browser console)")
                }
                _ => format!("DevTools: {e}"),
            })?;
            let (fin, opcode) = (h[0] & 0x80 != 0, h[0] & 0x0f);
            let len = match h[1] & 0x7f {
                126 => {
                    let mut b = [0u8; 2];
                    self.stream.read_exact(&mut b).map_err(|e| format!("DevTools: {e}"))?;
                    u64::from(u16::from_be_bytes(b))
                }
                127 => {
                    let mut b = [0u8; 8];
                    self.stream.read_exact(&mut b).map_err(|e| format!("DevTools: {e}"))?;
                    u64::from_be_bytes(b)
                }
                n => u64::from(n),
            };
            if len > 64 << 20 {
                return Err("DevTools: message too large".into());
            }
            let mut mask = [0u8; 4];
            if h[1] & 0x80 != 0 {
                self.stream.read_exact(&mut mask).map_err(|e| format!("DevTools: {e}"))?;
            }
            let mut payload = vec![0u8; len as usize];
            self.stream.read_exact(&mut payload).map_err(|e| format!("DevTools: {e}"))?;
            payload.iter_mut().enumerate().for_each(|(i, b)| *b ^= mask[i % 4]);
            match opcode {
                0x8 => return Err("DevTools closed the connection".into()),
                0x9 => self.send_frame(0xa, &payload)?,
                0x0..=0x2 => {
                    message.extend(payload);
                    if fin {
                        return String::from_utf8(message).map_err(|e| format!("DevTools: {e}"));
                    }
                }
                _ => {}
            }
        }
    }

    /// Call a DevTools method and return its result.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        self.send_frame(0x1, json!({ "id": id, "method": method, "params": params }).to_string().as_bytes())?;
        loop {
            let reply: Value = serde_json::from_str(&self.recv()?).map_err(|e| format!("DevTools: {e}"))?;
            if reply["id"] == id {
                if let Some(e) = reply.get("error") {
                    return Err(format!("{method}: {e}"));
                }
                return Ok(reply["result"].clone());
            }
        }
    }

    /// Evaluate a JavaScript expression in the page (awaiting a promise) and return its value.
    fn eval(&mut self, expr: &str) -> Result<Value, String> {
        let r = self.call("Runtime.evaluate", json!({ "expression": expr, "awaitPromise": true, "returnByValue": true }))?;
        if let Some(e) = r.get("exceptionDetails") {
            return Err(e["exception"]["description"].as_str().unwrap_or("exception").to_string());
        }
        Ok(r["result"]["value"].clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_failure_reports_the_loading_error() {
        let text = "SolidCraft failed to start: failed to create wgpu surface: webgl2 not available. A browser with WebGPU or WebGL2 is required.";
        assert_eq!(startup_failure(Some(text)), Some(format!("web-api-test smoke: startup: {text}")));
        assert_eq!(startup_failure(Some("Loading 23.4 / 61.2 MB (38%)")), None);
        assert_eq!(startup_failure(Some("Starting…")), None);
        assert_eq!(startup_failure(None), None);
    }

    #[test]
    fn the_registration_comes_from_the_web_apps_page() {
        let s = registration_script(&crate::root()).unwrap_or_default();
        assert!(s.starts_with("<script>") && s.ends_with("</script>") && s.contains("register(\"sw.js\")"), "{s}");
    }

    #[test]
    fn mark_tags_the_html_element() {
        assert_eq!(mark("<!DOCTYPE html>\n<html lang=\"en\">", "v2").ok().as_deref(), Some("<!DOCTYPE html>\n<html data-build=\"v2\" lang=\"en\">"));
        assert!(mark("<body>", "v1").is_err());
    }
}
