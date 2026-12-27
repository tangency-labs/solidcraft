//! A probe, not a test: builds every body of a STEP file one at a time, as the STEP import does
//! (`scx_step::build_body` under millimetres, gaps closed and healing), each on its own context
//! with a time cap, and writes one line per body: entity, faces asked, outcome, error kind, the
//! entity named, seconds, and scx's words. For sending scx counts and extracts of a large file.
//!
//! `SC_STEP_PROBE=<file.step> SC_STEP_PROBE_OUT=<out.tsv>`; optional `SC_STEP_PROBE_SECS` (cap per
//! body, default 60), `SC_STEP_PROBE_THREADS` (default 6), `SC_STEP_PROBE_ONLY` (entity ids,
//! comma separated).

use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The entity an error names, where it names one.
fn named(e: &scx_step::BuildError) -> String {
    use scx_step::BuildError as B;
    match e {
        B::Pending { entity, .. } | B::Geometry { entity, .. } | B::Undecided { entity, .. } | B::Gap { entity, .. } => format!("#{entity}"),
        B::GapPastBody { entity, gap, size, .. } => format!("#{entity} gap {gap:e} size {size:e}"),
        B::Curveless { edge, .. } | B::Degenerate { edge } => format!("#{edge}"),
        B::PastPatch { face, edge } => format!("face #{face} edge #{edge}"),
        B::Pcurve { face, .. } => format!("face #{face}"),
        B::NotOrientable { shell } | B::Flat { shell } | B::Mass { shell, .. } => format!("shell #{shell}"),
        _ => String::new(),
    }
}

#[test]
#[ignore = "probe: set SC_STEP_PROBE and SC_STEP_PROBE_OUT"]
fn step_probe() {
    let Some(path) = std::env::var_os("SC_STEP_PROBE") else { return };
    let out_path = std::env::var_os("SC_STEP_PROBE_OUT").unwrap();
    let secs: f64 = std::env::var("SC_STEP_PROBE_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(60.0);
    let threads: usize = std::env::var("SC_STEP_PROBE_THREADS").ok().and_then(|s| s.parse().ok()).unwrap_or(6);
    let only: Option<Vec<u64>> = std::env::var("SC_STEP_PROBE_ONLY").ok().map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect());
    let bytes = std::fs::read(&path).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    let t = Instant::now();
    let parsed = scx_p21::parse_with(&text, scx_p21::Limits::for_bytes(text.len()), &scx_p21::Unwatched).unwrap();
    eprintln!("parse {:.1} s", t.elapsed().as_secs_f64());
    drop(bytes);
    let ex = parsed.exchange;
    // As SolidCraft's import reads it (step_in: each file to its own stated accuracy, healing on).
    let opts = scx_step::ReadOptions::default()
        .assuming_units(scx_p21::units::Units::default())
        .closing_gaps()
        .proving_to(scx_step::ProvedTo::Source)
        .healing();
    let read = scx_step::read(&ex, &opts).unwrap();
    let bodies: Vec<&scx_step::ImportedBody> = read.bodies.iter().filter(|b| only.as_ref().is_none_or(|o| o.contains(&b.entity))).collect();
    eprintln!("read: {} bodies, {} skipped; probing {}", read.bodies.len(), read.skipped.len(), bodies.len());
    let out = Mutex::new(std::fs::File::create(&out_path).unwrap());
    writeln!(out.lock().unwrap(), "entity\tfaces\toutcome\tkind\tnamed\tsecs\twords").unwrap();
    for s in &read.skipped {
        writeln!(out.lock().unwrap(), "{}\t\tskipped\t\t\t0\t{:?}", s.entity, s.why).unwrap();
    }
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(body) = bodies.get(i) else { break };
                    let faces: usize = body.shells.iter().map(|s| s.faces.len()).sum();
                    let stop = Arc::new(scx_num::budget::Stop::new());
                    let (tx, rx) = std::sync::mpsc::channel::<()>();
                    let timer = {
                        let stop = Arc::clone(&stop);
                        std::thread::spawn(move || {
                            if rx.recv_timeout(Duration::from_secs_f64(secs)).is_err() {
                                stop.set();
                            }
                        })
                    };
                    let t = Instant::now();
                    let doc = scx_brep::Document::default();
                    let mut plain = scx_brep::op::PlainCx::with_budget(1 << 30);
                    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        scx_step::build_body(&ex, body, &opts, &mut plain.cx_stopping(&doc, &stop))
                    }));
                    let el = t.elapsed().as_secs_f64();
                    let _ = tx.send(());
                    let _ = timer.join();
                    let line = match made {
                        Ok(Ok(b)) => format!(
                            "{}\t{faces}\tbuilt\t{:?}\t\t{el:.3}\t{} faces; check clean {}",
                            body.entity,
                            b.kind,
                            b.body.faces().count(),
                            b.findings.is_clean()
                        ),
                        Ok(Err(e)) => format!(
                            "{}\t{faces}\t{}\t{:?}\t{}\t{el:.3}\t{}",
                            body.entity,
                            e.name(),
                            e.kind(),
                            named(&e),
                            e.to_string().replace(['\t', '\n'], " ")
                        ),
                        Err(_) => format!("{}\t{faces}\tpanic\t\t\t{el:.3}\t", body.entity),
                    };
                    writeln!(out.lock().unwrap(), "{line}").unwrap();
                    eprintln!("{} of {}: {line}", i + 1, bodies.len());
                }
            });
        }
    });
}

/// A probe, not a test: the G2 corner's last two scx calls as `fillet_g2_corners` should make
/// them, each timed with a cap: `scx_repair::patch_loop` (G2) on an open-corner sheet's hole,
/// the patch's face alone (the patched body less the sheet's faces, `scx_local::remove_faces`),
/// then `scx_stitch::stitch(&[sheet, patch_face], Want::Closed)`. Writes `patch_face.scx.txt`,
/// `patched.scx.txt` and `calls.txt` into `SC_G2_OUT`.
///
/// `SC_G2_SHEET=<sheet.scx.txt> SC_G2_EDGES=<edge ids, comma separated> SC_G2_OUT=<dir>`;
/// optional `SC_G2_SECS` (cap per call, default 300).
#[test]
#[ignore = "probe: set SC_G2_SHEET, SC_G2_EDGES and SC_G2_OUT"]
fn g2_stitch_probe() {
    let Some(sheet) = std::env::var_os("SC_G2_SHEET") else { return };
    let out = std::path::PathBuf::from(std::env::var_os("SC_G2_OUT").unwrap());
    let secs: f64 = std::env::var("SC_G2_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(300.0);
    let edges: Vec<scx_brep::EdgeId> =
        std::env::var("SC_G2_EDGES").unwrap().split(',').map(|x| scx_brep::EdgeId::from_raw(x.trim().parse().unwrap())).collect();
    std::fs::create_dir_all(&out).unwrap();
    let doc = scx_brep::Document::default();
    let sheet = scx_record::read_text(&std::fs::read_to_string(sheet).unwrap(), &doc, scx_record::Limits::DEFAULT).unwrap();
    let log = Mutex::new(std::fs::File::create(out.join("calls.txt")).unwrap());
    let note = |s: String| {
        eprintln!("{s}");
        writeln!(log.lock().unwrap(), "{s}").unwrap();
    };
    // Runs `f` on a fresh context whose stop is set after `secs`.
    fn capped<T>(secs: f64, f: impl FnOnce(&mut scx_brep::op::Cx<'_>) -> T) -> (T, f64) {
        let stop = Arc::new(scx_num::budget::Stop::new());
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let timer = {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                if rx.recv_timeout(Duration::from_secs_f64(secs)).is_err() {
                    stop.set();
                }
            })
        };
        let doc = scx_brep::Document::default();
        let mut plain = scx_brep::op::PlainCx::with_budget(1 << 30);
        let t = Instant::now();
        let out = f(&mut plain.cx_stopping(&doc, &stop));
        let el = t.elapsed().as_secs_f64();
        let _ = tx.send(());
        let _ = timer.join();
        (out, el)
    }
    let (patched, el) = capped(secs, |cx| scx_repair::patch_loop(&sheet, &edges, scx_repair::Continuity::G2, &[], 0.0, cx));
    let patched = match patched {
        Ok(p) => {
            note(format!("scx_repair::patch_loop(sheet, {edges:?}, G2, [], 0.0): Ok, {} faces, {el:.3} s", p.done.body.faces().count()));
            p.done.body
        }
        Err(e) => return note(format!("scx_repair::patch_loop: Err {e} ({el:.3} s)\n{e:#?}")),
    };
    std::fs::write(out.join("patched.scx.txt"), scx_record::write_text(&patched).unwrap()).unwrap();
    let kept: Vec<scx_brep::FaceId> = sheet.faces().map(|f| f.id()).filter(|id| patched.face(*id).is_some()).collect();
    let (face, el) = capped(secs, |cx| scx_local::remove_faces(&patched, &kept, cx));
    let face = match face {
        Ok(r) => {
            note(format!(
                "scx_local::remove_faces(patched, the sheet's {} faces {kept:?}): Ok, {} faces, {el:.3} s",
                kept.len(),
                r.done.body.faces().count()
            ));
            r.done.body
        }
        Err(e) => return note(format!("scx_local::remove_faces: Err {e} ({el:.3} s)\n{e:#?}")),
    };
    std::fs::write(out.join("patch_face.scx.txt"), scx_record::write_text(&face).unwrap()).unwrap();
    note(format!("scx_stitch::stitch(&[sheet, patch_face], Want::Closed): started, cap {secs} s"));
    let (sewn, el) = capped(secs, |cx| scx_stitch::stitch(&[&sheet, &face], scx_stitch::Want::Closed, cx));
    match sewn {
        Ok(s) => note(format!("scx_stitch::stitch: Ok, {} faces, {el:.3} s; report {:#?}", s.done.body.faces().count(), s.report)),
        Err(e) => note(format!("scx_stitch::stitch: Err {e} ({el:.3} s)\n{e:#?}")),
    }
}
