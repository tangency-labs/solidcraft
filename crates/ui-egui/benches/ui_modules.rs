//! CPU frame cost of the real Design workspace, driven by the headless scenario harness.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use egui::{Event, MouseWheelSource, MouseWheelUnit, TouchPhase};
use serde::Serialize;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_ui_egui::scenario::{Harness, rect_of};
use solidcraft_ui_egui::{bench_support, browser};

const WARMUP: usize = 12;
const SAMPLES: usize = 60;

#[cfg(feature = "bench-allocs")]
#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

// Keep the same JSON keys in both modes. Unmeasured metrics serialize as null.
#[derive(Serialize)]
struct Stats {
    median_us: Option<f64>,
    p90_us: Option<f64>,
    min_us: Option<f64>,
    allocations_per_frame: Option<f64>,
    bytes_per_frame: Option<f64>,
}

fn measure(h: &mut Harness, mut prepare: impl FnMut(&mut Harness, usize) -> Result<Vec<Event>, String>) -> Result<Stats, String> {
    #[cfg(not(feature = "bench-allocs"))]
    let mut times = Vec::with_capacity(SAMPLES);
    #[cfg(feature = "bench-allocs")]
    let (mut calls, mut bytes) = (0, 0);
    for frame in 0..WARMUP + SAMPLES {
        let events = prepare(h, frame)?;
        if frame < WARMUP {
            h.frame_with(events);
            continue;
        }
        #[cfg(not(feature = "bench-allocs"))]
        let start = Instant::now();
        #[cfg(feature = "bench-allocs")]
        let before = dhat::HeapStats::get();
        h.frame_with(events);
        #[cfg(not(feature = "bench-allocs"))]
        times.push(start.elapsed().as_secs_f64() * 1e6);
        #[cfg(feature = "bench-allocs")]
        {
            let after = dhat::HeapStats::get();
            calls += after.total_blocks - before.total_blocks;
            bytes += after.total_bytes - before.total_bytes;
        }
    }
    #[cfg(not(feature = "bench-allocs"))]
    {
        times.sort_by(f64::total_cmp);
        Ok(Stats {
            median_us: Some((times[(SAMPLES - 1) / 2] + times[SAMPLES / 2]) / 2.0),
            p90_us: Some(times[(SAMPLES * 9).div_ceil(10) - 1]),
            min_us: Some(times[0]),
            allocations_per_frame: None,
            bytes_per_frame: None,
        })
    }
    #[cfg(feature = "bench-allocs")]
    Ok(Stats {
        median_us: None,
        p90_us: None,
        min_us: None,
        allocations_per_frame: Some(calls as f64 / SAMPLES as f64),
        bytes_per_frame: Some(bytes as f64 / SAMPLES as f64),
    })
}

fn build_tree(h: &mut Harness) -> Result<Vec<u64>, String> {
    // Repeated placements give the Browser thousands of distinct rows with a short,
    // nonempty feature history and no solids to mesh on the viewport worker.
    let session = &mut h.app.session;
    let component = session.execute("component.create", &json!({"name": "Frame fixture"})).map_err(|e| e.to_string())?;
    let id = component["component"].as_u64().ok_or("component.create returned no component")?;
    let mut sketches = Vec::new();
    for i in 0..90 {
        session.execute("sketch.create", &json!({"plane":"XY", "name":format!("Frame sketch {i}")})).map_err(|e| e.to_string())?;
        sketches.push(session.active_sketch.ok_or("sketch.create returned no active sketch")?);
        session.execute("sketch.finish", &json!({})).map_err(|e| e.to_string())?;
    }
    session.execute("component.activate", &json!({"component":0})).map_err(|e| e.to_string())?;
    for _ in 1..50 {
        session.execute("occurrence.copy", &json!({"component":id})).map_err(|e| e.to_string())?;
    }
    h.app.run("browser.expand_all", json!({}))?;
    h.app.status = None;
    h.settle();
    Ok(sketches)
}

fn wheel(phase: TouchPhase, dy: f32) -> Event {
    Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: egui::vec2(0.0, dy),
        phase,
        source: MouseWheelSource::Trackpad,
        modifiers: egui::Modifiers::NONE,
    }
}

fn run() -> Result<(), String> {
    let start = Instant::now();
    let mut h = Harness::new();
    h.ctx.disable_accesskit();
    h.app.home.open = false;
    let sketches = build_tree(&mut h)?;
    let row_count = bench_support::expanded_browser_rows(&mut h)?;
    h.frames(3);
    let fixture_time = start.elapsed();
    let rows = browser::drawn_rows();
    let row_height = rows.first().ok_or("Browser drew no rows")?.1.height();
    let pointer = rect_of("browser:card").ok_or("Browser is hidden")?.center();
    if row_count <= rows.len() || rect_of("history:card").is_none() || rect_of("panel:MODEL:CREATE").is_none() {
        return Err("fixture needs a scrolling Browser, visible History and full Model (SOLID) ribbon".into());
    }
    println!("Browser rows: {row_count}   Fixture: {:.3} s   Frames: {WARMUP} warm-up + {SAMPLES} measured", fixture_time.as_secs_f64());
    #[cfg(feature = "bench-allocs")]
    let _profiler = dhat::Profiler::builder().testing().build();
    let mut results = BTreeMap::new();
    results.insert("warm_idle", measure(&mut h, |_, _| Ok(Vec::new()))?);
    h.frame_with(vec![Event::PointerMoved(pointer), wheel(TouchPhase::Start, 0.0)]);
    results.insert("warm_scroll", measure(&mut h, |_, _| Ok(vec![wheel(TouchPhase::Move, -row_height)]))?);
    if rows.first().map(|r| &r.0) == browser::drawn_rows().first().map(|r| &r.0) {
        return Err("wheel events did not advance the Browser".into());
    }
    h.frame_with(vec![wheel(TouchPhase::End, 0.0), Event::PointerGone]);
    results.insert(
        "selection_change",
        measure(&mut h, |h, frame| {
            let pick = Sel::Feature { id: sketches[frame % sketches.len()] };
            h.app.run("select.set", json!({"items":[pick]}))?;
            Ok(Vec::new())
        })?,
    );
    h.app.run("select.clear", json!({}))?;
    h.app.status = None;
    results.insert(
        "cold_rebuild",
        measure(&mut h, |h, _| {
            // The engine invalidates document caches and increments doc_revision on mutable
            // access. Existing weak Browser/History cache keys expire on copy-on-write.
            let _ = h.app.session.doc_mut();
            Ok(Vec::new())
        })?,
    );
    h.app.run("view.browser", json!({"visible":false}))?;
    h.app.run("view.timeline", json!({"visible":false}))?;
    h.app.status = None;
    h.settle();
    if rect_of("browser:card").is_some() || rect_of("history:card").is_some() || rect_of("panel:MODEL:CREATE").is_none() {
        return Err("ribbon_only panel visibility is incorrect".into());
    }
    results.insert("ribbon_only", measure(&mut h, |_, _| Ok(Vec::new()))?);
    h.app.start("solid.box");
    h.settle();
    if rect_of("dialog:outer").is_none() {
        return Err("box tool panel is hidden".into());
    }
    results.insert("box_panel", measure(&mut h, |_, _| Ok(Vec::new()))?);

    if cfg!(feature = "bench-allocs") {
        println!("{:<18} {:>14} {:>14}", "scenario", "allocs/frame", "bytes/frame");
    } else {
        println!("{:<18} {:>10} {:>10} {:>10}", "scenario", "median us", "p90 us", "min us");
    }
    for name in ["warm_idle", "warm_scroll", "selection_change", "cold_rebuild", "ribbon_only", "box_panel"] {
        let s = &results[name];
        if let (Some(calls), Some(bytes)) = (s.allocations_per_frame, s.bytes_per_frame) {
            println!("{name:<18} {calls:>14.1} {bytes:>14.1}");
        } else if let (Some(median), Some(p90), Some(min)) = (s.median_us, s.p90_us, s.min_us) {
            println!("{name:<18} {median:>10.2} {p90:>10.2} {min:>10.2}");
        }
    }
    // The checkout's commit, asked now: the crate no longer stamps it at build time.
    let commit = std::process::Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_else(|| "unknown".into());
    let commit = commit.as_str();
    let report = json!({
        "git_commit": (commit != "unknown").then_some(commit), "row_count": row_count, "fixture_seconds": fixture_time.as_secs_f64(),
        "warmup_frames": WARMUP, "sample_frames": SAMPLES, "scenarios": results,
    });
    let target = std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(target);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("ui-modules-bench.json");
    let bytes = serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?;
    solidcraft_io::write_atomic(&path, &bytes, false).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("JSON: {}", path.display());
    Ok(())
}

fn main() -> Result<(), String> {
    // Every command family, before the first command lookup: a bench is a program of its own, and
    // the UI crate no longer installs them.
    solidcraft_engine_app::install();
    // The scenario harness constructs a large SolveApp. Windows' main thread stack is small.
    std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn(run).map_err(|e| e.to_string())?.join().map_err(|_| "benchmark thread failed")?
}
