//! Weld playground (T249, 4a), local only: what each weld type costs on the two playground
//! models, as the app spends it. A test binary of its own, so a timing round builds only this
//! file against the engine, not the engine's whole test module.

use serde_json::json;
use solidcraft_doc::kernel::Body;
use solidcraft_doc::weld::{WeldPick, WeldRecord, WeldSettings};
use solidcraft_doc::weld_joints::{DEFAULT_REACH_MM, find_joints_among, welds_on_joints};
use solidcraft_engine::Session;
use solidcraft_engine::doc::ModelState;
use solidcraft_engine::weld_beads::{build_weld_preview_noted, weld_groove_shape, weld_runs_closed};
use std::collections::BTreeMap;
use std::time::Instant;

/// The kernel's own scopes in `calls` (solidcore-ops call profiles), the 14 largest by own time.
#[cfg(feature = "solidcore-profile")]
macro_rules! kernel_top {
    ($calls:expr) => {{
        let mut by: BTreeMap<&str, (u64, u64, u64)> = BTreeMap::new();
        for summary in $calls.iter().flat_map(|c| &c.profile.summary) {
            let row = by.entry(summary.name).or_default();
            row.0 += summary.count;
            row.1 += summary.total_ns.unwrap_or(0);
            row.2 += summary.self_ns.unwrap_or(0);
        }
        let mut rows: Vec<(&str, (u64, u64, u64))> = by.into_iter().collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1.2));
        let ms = |ns: u64| ns as f64 / 1e6;
        rows.iter().take(14).map(|(n, (c, t, s))| format!("{:.0}/{:.0} ms {n} x{c}", ms(*s), ms(*t))).collect::<Vec<_>>().join("; ")
    }};
}

fn weld(weld_type: &str, size: &[(&str, f64)], picks: Vec<(&str, Vec<WeldPick>)>, edit: impl FnOnce(&mut WeldSettings)) -> WeldSettings {
    let mut settings = WeldSettings {
        weld_type: weld_type.into(),
        size: size.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect(),
        picks: picks.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        ..WeldSettings::default()
    };
    edit(&mut settings);
    settings
}

/// A pick with nothing set, for the fields each pick fills in.
fn pick() -> WeldPick {
    WeldPick { point: None, edge: None, face: None, body: None, index: None, name: None, from_edges: None, source: None }
}

type Box3 = ([f64; 3], [f64; 3]);

/// How many faces of `beads` lie on each kind of surface (bherbruck: welds as analytic surfaces),
/// e.g. "plane 6 cylinder 2 spline 1".
fn face_kinds(beads: &[Body]) -> String {
    use solidcraft_doc::kernel::{FaceSurface, FaceSurfaceKind, face_surface_kind};
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for b in beads {
        for f in 0..b.face_count() {
            let kind = match face_surface_kind(b, f) {
                FaceSurfaceKind::Analytic(FaceSurface::Plane { .. }) => "plane",
                FaceSurfaceKind::Analytic(FaceSurface::Cylinder { .. }) => "cylinder",
                FaceSurfaceKind::Analytic(FaceSurface::Cone { .. }) => "cone",
                FaceSurfaceKind::Analytic(FaceSurface::Sphere { .. }) => "sphere",
                FaceSurfaceKind::Analytic(FaceSurface::Torus { .. }) => "torus",
                FaceSurfaceKind::Spline => "spline",
                FaceSurfaceKind::Other => "other",
            };
            *counts.entry(kind).or_default() += 1;
        }
    }
    counts.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(" ")
}

/// Per weld: the Weld panel's preview (the groove read, whether the run closes, the bead build:
/// what `dialogs_weld.rs` runs off the window thread). Per model: finding the joints of each part
/// set, building every weld that built, then moving one welded part 0.5 mm and building the welds
/// again (what a move costs). Welds along joints are put on the joints found (as "weld all found
/// joints" does); the others are picked by rays from each set's own box, so the models may be
/// moved about. `WT_MODEL_A` / `WT_MODEL_B` name other files. Run with
/// `cargo test -p solidcraft-engine --test weld_timing -- --ignored --nocapture`.
#[test]
#[ignore = "a timing probe on the playground models: run by hand"]
fn weld_timing_on_the_playground_models() {
    // this binary names nothing else of the command families, so their load-time install is
    // not linked in
    solidcraft_engine_app::install();
    let ms = |start: Instant| start.elapsed().as_secs_f64() * 1e3;
    let mid = |a: f64, b: f64| 0.5 * (a + b);
    let down = [0.0, 0.0, -1.0];
    // the profiler's top spans since it was last reset, by their own time
    let spans = || {
        let rows = solidcraft_profile::report().sorted();
        rows.iter()
            .take(6)
            .map(|r| format!("{:.0} ms {}/{} x{}", r.self_time.as_secs_f64() * 1e3, r.category, r.name, r.count))
            .collect::<Vec<_>>()
            .join("; ")
    };
    let bounds = |b: &Body| b.exact_bounds().ok().map(|a| ([a.min.x, a.min.y, a.min.z], [a.max.x, a.max.y, a.max.z]));
    // the face of `b` a ray from `from` along `dir` meets first, as a click on it
    let hit = |name: &str, b: &Body, from: [f64; 3], dir: [f64; 3]| -> Option<WeldPick> {
        let h = b.face_hits_by_ray(from, dir).ok()?.into_iter().min_by(|x, y| x.distance.total_cmp(&y.distance))?;
        Some(WeldPick { face: Some(h.point), body: Some(name.to_owned()), index: Some(h.face), ..pick() })
    };
    let home = r"F:\Solidcraft Fork\claude-code-kit\weld-playground-models\sc\all-weld-types-with-pipes.sc";
    let frame = r"C:\Users\Alexander\Downloads\Test_Frame.sc";
    let models = [std::env::var("WT_MODEL_A").unwrap_or_else(|_| home.into()), std::env::var("WT_MODEL_B").unwrap_or_else(|_| frame.into())];
    let mut table = Vec::new();
    for path in &models {
        let model = std::path::Path::new(path).file_stem().map_or_else(|| path.clone(), |s| s.to_string_lossy().into_owned());
        if !std::path::Path::new(path).is_file() {
            println!("WT MODEL {path}: not found, left out");
            continue;
        }
        let mut s = Session::default();
        let start = Instant::now();
        s.execute("doc.open", &json!({"path": path.as_str()})).unwrap();
        let world = s.world_state().unwrap();
        println!("WT MODEL {model}: opened in {:.0} ms, {} bodies", ms(start), world.bodies.len());
        table.push(format!("WT | {model}: opened | {:.1} | - | - | - | {} bodies |", ms(start), world.bodies.len()));
        // the part sets: "Fillet T: plate" is in set "Fillet T"; a name with no set is the whole model's
        let mut sets: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, b) in world.bodies.iter().enumerate() {
            sets.entry(b.name.split_once(": ").map_or("whole model", |(set, _)| set)).or_default().push(i);
        }
        let part = |set: &str, end: &str| -> Option<(&str, &Body, Box3)> {
            let b = world.bodies.iter().find(|b| b.name.starts_with(set) && b.name.ends_with(end))?;
            Some((b.name.as_str(), &b.body, bounds(&b.body)?))
        };
        let mut cases: Vec<(String, Option<WeldSettings>)> = Vec::new();
        // welds along joints, on the joints found between each set's parts (a few of each type)
        for (set, members) in &sets {
            if members.len() < 2 {
                continue;
            }
            let names: Vec<&str> = members.iter().map(|&i| world.bodies[i].name.as_str()).collect();
            let bodies: Vec<&Body> = members.iter().map(|&i| &world.bodies[i].body).collect();
            let start = Instant::now();
            let joints = find_joints_among(&bodies, DEFAULT_REACH_MM).unwrap_or_default();
            table.push(format!("WT | {set}: joints found | {:.1} | - | - | - | {} joints |", ms(start), joints.len()));
            let types: [(&str, &[(&str, f64)]); 4] =
                [("fillet", &[("a", 3.0)]), ("butt", &[("h", 1.0)]), ("edge", &[("w", 6.0)]), ("tack", &[("l", 10.0), ("n", 3.0)])];
            for (weld_type, size) in types {
                let template = weld(weld_type, size, Vec::new(), |w| {
                    w.face = "flat".into();
                    w.tack_mode = "count".into();
                });
                for (j, w) in welds_on_joints(&template, &joints, &bodies, &names).welds.into_iter().take(4) {
                    cases.push((format!("{set}: {weld_type} on joint {j} ({:?})", joints[j].joint.kind), Some(w)));
                }
            }
        }
        // spots and seams on lapped sheets: on the upper sheet's top over the lap, the lower
        // sheet's top as the area
        let lap = |set: &str, count: usize| -> Option<(Vec<WeldPick>, Vec<WeldPick>)> {
            let (un, ub, (umin, umax)) = part(set, "upper sheet")?;
            let (ln, lb, (lmin, lmax)) = part(set, "lower sheet")?;
            let y = mid(umin[1].max(lmin[1]), umax[1].min(lmax[1]));
            let (x0, x1) = (umin[0].max(lmin[0]) + 20.0, umax[0].min(lmax[0]) - 20.0);
            let at = |k: usize| x0 + (x1 - x0) * k as f64 / (count.max(2) - 1) as f64;
            let points = (0..count).map(|k| hit(un, ub, [at(k), y, umax[2] + 10.0], down)).collect::<Option<Vec<_>>>()?;
            Some((points, vec![hit(ln, lb, [mid(lmin[0], lmax[0]), lmin[1] + 5.0, lmax[2] + 10.0], down)?]))
        };
        for (set, weld_type, process, size, group) in [
            ("Spot lap sheets", "spot", None, ("d", 5.0), "point"),
            ("Projection sheets", "spot", Some("23"), ("d", 4.0), "point"),
            ("Seam lap sheets", "seam", None, ("w", 5.0), "line"),
            ("Fusion lap sheets", "seam", Some("52"), ("w", 3.0), "line"),
        ] {
            let picked = lap(set, 2)
                .map(|(points, area)| weld(weld_type, &[size], vec![(group, points), ("area", area)], |w| w.process = process.map(Into::into)));
            cases.push((format!("{set}: {weld_type} {process:?}"), picked));
        }
        let stake = (|| -> Option<WeldSettings> {
            let (sn, sb, (smin, smax)) = part("Stake web", "skin")?;
            let (wn, wb, (wmin, wmax)) = part("Stake web", "web")?;
            let y = mid(wmin[1], wmax[1]);
            let line = vec![hit(sn, sb, [smin[0] + 20.0, y, smax[2] + 10.0], down)?, hit(sn, sb, [smax[0] - 20.0, y, smax[2] + 10.0], down)?];
            let area = vec![hit(wn, wb, [mid(wmin[0], wmax[0]), y, wmax[2] + 10.0], down)?];
            Some(weld("seam", &[("w", 2.4)], vec![("line", line), ("area", area)], |w| w.process = Some("52".into())))
        })();
        cases.push(("Stake web: seam (52) through the skin".into(), stake));
        // a plug in the hole or slot at the middle of the top plate
        for set in ["Plug plate with hole", "Slot"] {
            let plug = (|| -> Option<WeldSettings> {
                let (tn, tb, (tmin, tmax)) = part(set, "top plate")?;
                let wall = hit(tn, tb, [mid(tmin[0], tmax[0]), mid(tmin[1], tmax[1]), mid(tmin[2], tmax[2])], [0.0, 1.0, 0.0])?;
                Some(weld("plug", &[("h", 8.0)], vec![("hole", vec![wall])], |w| w.face = "flat".into()))
            })();
            cases.push((format!("{set}: plug"), plug));
        }
        let stud = (|| -> Option<WeldSettings> {
            let (pn, pb, (pmin, pmax)) = part("Stud on plate", ": plate")?;
            let (sn, sb, (smin, smax)) = part("Stud on plate", "stud M10")?;
            let ring = hit(sn, sb, [smax[0] + 50.0, mid(smin[1], smax[1]), mid(smin[2], smax[2])], [-1.0, 0.0, 0.0])?;
            let point = hit(pn, pb, [pmin[0] + 10.0, pmin[1] + 10.0, pmax[2] + 10.0], down)?;
            Some(weld("stud", &[("d", 10.0)], vec![("ring", vec![ring]), ("point", vec![point])], |_| ()))
        })();
        cases.push(("Stud on plate: stud d10".into(), stud));
        let surfacing = (|| -> Option<WeldSettings> {
            let (pn, pb, (pmin, pmax)) = part("Surfacing plate", ": plate")?;
            let area = hit(pn, pb, [mid(pmin[0], pmax[0]), mid(pmin[1], pmax[1]), pmax[2] + 10.0], down)?;
            Some(weld("surfacing", &[("t", 2.0)], vec![("area", vec![area])], |_| ()))
        })();
        cases.push(("Surfacing plate: surfacing t2".into(), surfacing));
        // fillets round a tube and along a rod lying on a plate
        let tube = (|| -> Option<WeldSettings> {
            let (tn, tb, (tmin, tmax)) = part("Tube on plate", "tube 60x4")?;
            let (pn, pb, (_, pmax)) = part("Tube on plate", ": plate")?;
            let (cy, z) = (mid(tmin[1], tmax[1]), mid(tmin[2], tmax[2]));
            let wall = hit(tn, tb, [tmax[0] + 20.0, cy, z], [-1.0, 0.0, 0.0])?;
            let base = hit(pn, pb, [tmax[0] + 6.0, cy, pmax[2] + 10.0], down)?;
            Some(weld("fillet", &[("a", 3.0), ("z", 4.0)], vec![("line", vec![wall, base])], |w| w.face = "flat".into()))
        })();
        cases.push(("Tube on plate: fillet a3 round the tube".into(), tube));
        let rod = (|| -> Option<WeldSettings> {
            let (rn, rb, (rmin, rmax)) = part("Rod on plate", "rod 20")?;
            let (pn, pb, (_, pmax)) = part("Rod on plate", ": plate")?;
            let (x, cy) = (mid(rmin[0], rmax[0]), mid(rmin[1], rmax[1]));
            let side = hit(rn, rb, [x, rmax[1] + 30.0, rmin[2] + 3.0], [0.0, -1.0, 0.0])?;
            let base = hit(pn, pb, [x, cy + 12.0, pmax[2] + 10.0], down)?;
            Some(weld("fillet", &[("a", 3.0), ("z", 4.0)], vec![("line", vec![side, base])], |w| w.face = "flat".into()))
        })();
        cases.push(("Rod on plate: fillet a3 along the rod".into(), rod));
        // the fillet at the upper sheet's end on the lower curved sheet: its axis lies under the
        // middle of the lower sheet's box, the upper sheet just over the lower's top
        let curve = (|| -> Option<WeldSettings> {
            let (un, ub, (umin, _)) = part("Sheets on a curve", "upper sheet")?;
            let (ln, lb, (lmin, lmax)) = part("Sheets on a curve", "lower sheet")?;
            let cy = mid(lmin[1], lmax[1]);
            let end = hit(un, ub, [umin[0] - 10.0, cy, lmax[2] + 1.0], [1.0, 0.0, 0.0])?;
            let below = hit(ln, lb, [umin[0] - 5.0, cy, lmax[2] + 50.0], down)?;
            Some(weld("fillet", &[("a", 2.0), ("z", 3.0)], vec![("line", vec![end, below])], |w| w.face = "flat".into()))
        })();
        cases.push(("Sheets on a curve: fillet a2 at the sheet's end".into(), curve));
        // 4c: a fillet from one click on the edge between the parts (the web's foot)
        let edge = (|| -> Option<WeldSettings> {
            let (wn, wb, (wmin, wmax)) = part("Fillet T", "web")?;
            let p = [mid(wmin[0], wmax[0]), wmin[1], wmin[2]];
            let (index, _) = wb.nearest_edge(p.into(), 0.05).ok()??;
            let pick = WeldPick { edge: Some(p), body: Some(wn.to_owned()), index: Some(index), ..pick() };
            Some(weld("fillet", &[("a", 3.0)], vec![("line", vec![pick])], |_| ()))
        })();
        cases.push(("Fillet T: fillet a3 from one click on the web's foot edge".into(), edge));
        // pipe butt welds: each two tubes next to each other along x, picked in the gap (the
        // bevels) near the outside, their outsides as the area
        for (set, members) in sets.iter().filter(|(set, _)| set.starts_with("Pipe")) {
            let mut tubes: Vec<(&str, &Body, Box3)> = members
                .iter()
                .filter_map(|&i| {
                    let b = &world.bodies[i];
                    Some((b.name.as_str(), &b.body, bounds(&b.body)?))
                })
                .collect();
            tubes.sort_by(|a, b| a.2.0[0].total_cmp(&b.2.0[0]));
            for pair in tubes.windows(2) {
                let [(an, ab, (amin, amax)), (bn, bb, (bmin, bmax))] = [pair[0], pair[1]];
                let (g, cy, cz) = (mid(amax[0], bmin[0]), mid(amin[1], amax[1]), mid(amin[2], amax[2]));
                let r = 0.5 * (amax[2] - amin[2]).min(bmax[2] - bmin[2]) - 0.5;
                let butt = (|| -> Option<WeldSettings> {
                    let groove = vec![hit(an, ab, [g, cy, cz + r], [-1.0, 0.0, 0.0])?, hit(bn, bb, [g, cy, cz + r], [1.0, 0.0, 0.0])?];
                    let area = vec![
                        hit(an, ab, [mid(amin[0], amax[0]), cy, amax[2] + 50.0], down)?,
                        hit(bn, bb, [mid(bmin[0], bmax[0]), cy, bmax[2] + 50.0], down)?,
                    ];
                    Some(weld("butt", &[("h", 1.0)], vec![("groove", groove), ("area", area)], |w| w.face = "flat".into()))
                })();
                cases.push((format!("{set}: butt round {an} and {bn}"), butt));
            }
        }

        // each weld as the Weld panel previews it
        let mut placed: Vec<WeldSettings> = Vec::new();
        for (name, picked) in cases {
            // only the cases whose name holds WT_ONLY, when it is set
            if std::env::var("WT_ONLY").is_ok_and(|only| !name.contains(only.as_str())) {
                continue;
            }
            let Some(picked) = picked else {
                println!("WT CASE {name}: its parts or faces were not found");
                table.push(format!("WT | {name} | - | - | - | - | parts or faces not found |"));
                continue;
            };
            // as saved and read back
            let record = WeldRecord {
                id: 1,
                number: 1,
                label: None,
                settings: picked,
                symbol: None,
                symbol_place: None,
                suppressed: false,
                symbol_deleted: false,
                review: None,
                tests: Vec::new(),
            };
            let w = serde_json::from_value::<WeldRecord>(serde_json::to_value(&record).unwrap()).unwrap().settings;
            solidcraft_profile::reset();
            solidcraft_profile::set_enabled(true);
            let start = Instant::now();
            let groove = weld_groove_shape(&w, &world);
            let groove_ms = ms(start);
            let start = Instant::now();
            let closed = weld_runs_closed(&w, &world, &[]);
            let closed_ms = ms(start);
            let start = Instant::now();
            let built = build_weld_preview_noted(&w, &world);
            let build_ms = ms(start);
            solidcraft_profile::set_enabled(false);
            let outcome = match &built {
                Ok((beads, _)) => format!("{} beads, faces {}", beads.len(), face_kinds(beads)),
                Err(why) => format!("REFUSED: {why}"),
            };
            println!(
                "WT CASE {name}: groove read {groove_ms:.1} ms {groove:?}, runs closed {closed_ms:.1} ms {closed}, build {build_ms:.1} ms, {outcome}"
            );
            println!("WT   spans {}", spans());
            table.push(format!(
                "WT | {name} | {:.1} | {groove_ms:.1} | {closed_ms:.1} | {build_ms:.1} | {outcome} |",
                groove_ms + closed_ms + build_ms
            ));
            if built.is_ok_and(|(beads, _)| !beads.is_empty()) {
                placed.push(w);
            }
        }

        // 4d: every weld that built, placed; then one welded part moved and the welds built again
        let Some(moved) = placed.first().and_then(|w| w.picks.values().flatten().find_map(|p| p.body.clone())) else {
            continue;
        };
        for (k, w) in placed.iter().enumerate() {
            let n = u32::try_from(k + 1).unwrap();
            s.doc_mut().welds.push(WeldRecord {
                id: 1_000_000 + u64::from(n),
                number: n,
                label: None,
                settings: w.clone(),
                symbol: None,
                symbol_place: None,
                suppressed: false,
                symbol_deleted: false,
                review: None,
                tests: Vec::new(),
            });
        }
        let start = Instant::now();
        let shown = s.with_weld_beads(world.clone());
        let all_ms = ms(start);
        let beads = shown.bodies.len() - world.bodies.len();
        table.push(format!("WT | {model}: all {} welds built | {all_ms:.1} | - | - | - | {beads} beads |", placed.len()));
        let touching = placed.iter().filter(|w| w.picks.values().flatten().any(|p| p.body.as_ref() == Some(&moved))).count();
        let start = Instant::now();
        s.execute("solid.move", &json!({"bodies": [moved.as_str()], "translate": [0.5, 0, 0]})).unwrap();
        let after = s.world_state().unwrap();
        let move_ms = ms(start);
        solidcraft_profile::reset();
        solidcraft_profile::set_enabled(true);
        let start = Instant::now();
        let shown = s.with_weld_beads(after.clone());
        let rebuild_ms = ms(start);
        solidcraft_profile::set_enabled(false);
        let rebuilt = solidcraft_profile::report().sorted().iter().find(|r| r.name == "build_weld").map_or(0, |r| r.count);
        let beads = shown.bodies.len() - after.bodies.len();
        println!("WT MOVE {model}: {moved} 0.5 mm along x, model {move_ms:.0} ms, welds again {rebuild_ms:.0} ms; spans {}", spans());
        table.push(format!("WT | {model}: {moved} moved 0.5 mm, the model rebuilt | {move_ms:.1} | - | - | - | - |"));
        table.push(format!(
            "WT | {model}: welds after the move, {rebuilt} of {} built again ({touching} name the moved part) | {rebuild_ms:.1} | - | - | - | {beads} beads |",
            placed.len()
        ));
    }
    println!("WT TABLE | weld | preview ms (sum) | groove read ms | runs closed ms | build ms | result |");
    for row in table {
        println!("{row}");
    }
}

/// pg2 W2, local only (the playground file): the box section on its plate in
/// all-weld-types-with-pipes.sc, its outside foot edge clicked once, All around, a3, face
/// standard, square ends, as the Weld panel sends it: the preview is one bead, corners wrapped
/// (the doc test's 1880 mm³). Run with
/// `cargo test -p solidcraft-engine --test weld_timing -- --ignored box_section`.
#[test]
#[ignore = "opens the playground file on this PC: run by hand"]
fn box_section_all_around_from_one_foot_edge_on_the_playground_file() {
    // (a test binary links engine-app's commands only where it names the crate)
    solidcraft_engine_app::install();
    let path = r"F:\Solidcraft Fork\claude-code-kit\weld-playground-models\sc\all-weld-types-with-pipes.sc";
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    let world = s.world_state().unwrap();
    let name = "Box section on plate: tube 60x40x5";
    let tube = &world.body(name).expect("the box section").body;
    let foot = tube
        .edge_faces_and_points()
        .iter()
        .position(|(_, pts)| pts.len() > 1 && pts.iter().all(|q| (q.z - 10.0).abs() < 1e-6 && (q.y - 520.0).abs() < 1e-6))
        .expect("the foot edge at y 520");
    let mut volumes = Vec::new();
    for corners in [None, Some("mitred")] {
        let mut params = json!({
            "weld_type": "fillet", "size": {"a": "3 mm"}, "face": "standard", "ends": "square", "all_around": true, "side": "arrow",
            "picks": {"line": [{"edge": [410.0, 520.0, 10.0], "body": name, "index": foot}]}
        });
        // (as the panel sends it: no key for Wrapped)
        if let Some(corners) = corners {
            params["corners"] = json!(corners);
        }
        let beads = s.weld_preview(&params).unwrap();
        let v: f64 = beads.iter().map(|b| b.volume_at(1e-9).unwrap()).sum();
        println!("W2 PLAYGROUND {corners:?}: {} beads, volume {v:.1} (wrapped 1880.0, mitred 1901.8, open 1800.0)", beads.len());
        // what the view draws: faces the mesher left out show as holes (open corners) although
        // the solid is whole
        for b in &beads {
            use solidcraft_engine::geom::MeshGeom;
            let unmeshed = b.unmeshed_faces();
            let mesh = b.mesh(&solidcraft_doc::kernel::MeshTolerance::chord(0.05)).unwrap();
            println!(
                "W2 PLAYGROUND MESH {corners:?}: {} faces, {unmeshed} unmeshed (coarse), mesh volume {:.1}",
                b.face_count(),
                mesh.measure().volume
            );
            assert_eq!(unmeshed, 0, "{corners:?}: faces the view leaves out");
            assert!((mesh.measure().volume - v).abs() < 0.01 * v, "{corners:?}: the drawn bead has holes");
        }
        volumes.push((beads.len(), v));
    }
    assert!(volumes[0].0 == 1 && (volumes[0].1 - 1880.0).abs() < 4.0, "wrapped: {volumes:?}");
    assert!(volumes[1].0 == 1 && (volumes[1].1 - 1901.8).abs() < 4.0, "mitred: {volumes:?}");
}

/// pg2 group 8: what one kernel cylinder costs, by radius, length and axis (a curved spot builds
/// 16, each about 127 ms on 12 Dec, where a box extrude costs 1-4 ms), and the sizes of the
/// curved sheets a spot's cylinders reach across. Run with
/// `cargo test -p solidcraft-engine --test weld_timing probe_cylinder_cost -- --ignored --nocapture`.
#[test]
#[ignore = "a timing probe: run by hand"]
fn probe_cylinder_cost() {
    solidcraft_engine_app::install();
    for axis in [[0.0, 0.0, 1.0], [0.3, 0.2, 0.932_737_905_308_881_5]] {
        for radius in [0.5, 2.5, 25.0] {
            for height in [10.0, 100.0, 1000.0] {
                let start = Instant::now();
                let made = (0..5).filter(|_| solidcraft_kernel::cylinder([1.0, 2.0, 3.0].into(), axis.into(), radius, height).is_ok()).count();
                let each = start.elapsed().as_secs_f64() * 1e3 / 5.0;
                println!("CYL axis {axis:?} r {radius} h {height}: {each:.1} ms each ({made} of 5 built)");
            }
        }
    }
    let path = r"F:\Solidcraft Fork\claude-code-kit\weld-playground-models\sc\all-weld-types-with-pipes.sc";
    let mut s = Session::default();
    s.execute("doc.open", &json!({"path": path})).unwrap();
    let world = s.world_state().unwrap();
    for end in ["upper sheet", "lower sheet"] {
        if let Some((name, b, (min, max))) = part_of(&world, "Sheets on a curve", end) {
            println!("CYL {name}: box {:.1} x {:.1} x {:.1}, {} faces", max[0] - min[0], max[1] - min[1], max[2] - min[2], b.face_count());
        }
    }
}

/// The part of `world` named `set: …end`, with its box.
fn part_of<'a>(world: &'a ModelState, set: &str, end: &str) -> Option<(&'a str, &'a Body, Box3)> {
    let b = world.bodies.iter().find(|b| b.name.starts_with(set) && b.name.ends_with(end))?;
    let a = b.body.exact_bounds().ok()?;
    Some((b.name.as_str(), &b.body, ([a.min.x, a.min.y, a.min.z], [a.max.x, a.max.y, a.max.z])))
}

/// The face of `b` a ray from `from` along `dir` meets first, as a click on it.
fn face_hit(name: &str, b: &Body, from: [f64; 3], dir: [f64; 3]) -> Option<WeldPick> {
    let h = b.face_hits_by_ray(from, dir).ok()?.into_iter().min_by(|x, y| x.distance.total_cmp(&y.distance))?;
    Some(WeldPick { face: Some(h.point), body: Some(name.to_owned()), index: Some(h.face), ..pick() })
}

/// A fillet from one click on the edge of `set: …end` at its box's bottom, middle of x, side of
/// least y (a web's or a tube's foot on its plate).
fn foot_fillet(world: &ModelState, set: &str, end: &str, edit: impl FnOnce(&mut WeldSettings)) -> Option<WeldSettings> {
    let (n, b, (min, max)) = part_of(world, set, end)?;
    let p = [0.5 * (min[0] + max[0]), min[1], min[2]];
    let (index, _) = b.nearest_edge(p.into(), 0.05).ok()??;
    let click = WeldPick { edge: Some(p), body: Some(n.to_owned()), index: Some(index), ..pick() };
    Some(weld("fillet", &[("a", 3.0)], vec![("line", vec![click])], edit))
}

/// `template` put on the first joint found between the parts of `set`.
fn on_first_joint(world: &ModelState, set: &str, template: &WeldSettings) -> Option<WeldSettings> {
    let members: Vec<_> = world.bodies.iter().filter(|b| b.name.starts_with(set)).collect();
    let names: Vec<&str> = members.iter().map(|b| b.name.as_str()).collect();
    let bodies: Vec<&Body> = members.iter().map(|b| &b.body).collect();
    let joints = find_joints_among(&bodies, DEFAULT_REACH_MM).ok()?;
    welds_on_joints(template, &joints, &bodies, &names).welds.into_iter().next().map(|(_, w)| w)
}

/// `n` spot clicks on the top of `set`'s upper sheet where it laps the lower one (the two boxes'
/// overlap in x and y), spread along the overlap's longer side over its middle half, as the Weld
/// panel sends them (points only: the sheet under them is the builder's to find). One click sits
/// at the middle.
fn spots(world: &ModelState, set: &str, n: usize) -> Option<WeldSettings> {
    spots_with(world, set, n, None)
}

/// As [`spots`], with the process `process` (a projection weld: "23").
fn spots_with(world: &ModelState, set: &str, n: usize, process: Option<&str>) -> Option<WeldSettings> {
    let (un, ub, (umin, umax)) = part_of(world, set, "upper sheet")?;
    let (_, _, (lmin, lmax)) = part_of(world, set, "lower sheet")?;
    let (lo, hi) = ([umin[0].max(lmin[0]), umin[1].max(lmin[1])], [umax[0].min(lmax[0]), umax[1].min(lmax[1])]);
    let long = usize::from(hi[1] - lo[1] > hi[0] - lo[0]);
    let at = |k: usize| {
        let t = if n < 2 { 0.5 } else { 0.25 + 0.5 * k as f64 / (n - 1) as f64 };
        let mut p = [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]), umax[2] + 10.0];
        p[long] = lo[long] + (hi[long] - lo[long]) * t;
        p
    };
    let points = (0..n).map(|k| face_hit(un, ub, at(k), [0.0, 0.0, -1.0])).collect::<Option<Vec<_>>>()?;
    Some(weld("spot", &[("d", 5.0)], vec![("point", points)], |s| s.process = process.map(Into::into)))
}

/// A butt weld with the pass layout `layout` on the first joint of `set`.
fn butt_on(world: &ModelState, set: &str, layout: Vec<u32>) -> Option<WeldSettings> {
    on_first_joint(world, set, &weld("butt", &[("h", 1.0)], Vec::new(), passes(layout)))
}

/// A pass layout shown (none: one pass), the face flat.
fn passes(layout: Vec<u32>) -> impl FnOnce(&mut WeldSettings) {
    move |w| {
        w.face = "flat".into();
        w.passes_shown = !layout.is_empty();
        w.passes = layout;
    }
}

/// One case of [`weld_interactions_timing`]: the weld's settings on the opened model, one per
/// pointer step of a drag.
type Case = Box<dyn Fn(&ModelState) -> Option<Vec<WeldSettings>>>;

/// pg2 group 8 (#24180 W6): what the Weld panel spends on each action Alexander found slow on 12 Dec,
/// stage by stage as `dialogs_weld.rs` runs them off the window thread: the type told from the
/// clicks, the groove read, the closed read, the bead build, then the view's mesh of each bead.
/// Each case is measured cold (the model opened afresh) and warm (the same preview again); a drag
/// (several settings in a row) is its first step cold, then each step warm, as the pointer moves.
/// `WT_ONLY` keeps the cases whose name holds it. Run with
/// `cargo test -p solidcraft-engine --test weld_timing weld_interactions_timing -- --ignored --nocapture`.
#[test]
#[ignore = "a timing probe on the playground model: run by hand"]
fn weld_interactions_timing() {
    solidcraft_engine_app::install();
    use solidcraft_doc::kernel::MeshTolerance;
    use solidcraft_doc::weld::WeldSpans;
    use solidcraft_engine::weld_beads::build_weld_preview_saving;
    let ms = |start: Instant| start.elapsed().as_secs_f64() * 1e3;
    let path = std::env::var("WT_MODEL_A")
        .unwrap_or_else(|_| r"F:\Solidcraft Fork\claude-code-kit\weld-playground-models\sc\all-weld-types-with-pipes.sc".into());
    if !std::path::Path::new(&path).is_file() {
        println!("WI MODEL {path}: not found");
        return;
    }
    let open = || {
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": path.as_str()})).unwrap();
        s.world_state().unwrap()
    };
    // one preview: [tell, groove, closed, build, mesh] ms and what it built
    let preview = |w: &WeldSettings, world: &ModelState| -> ([f64; 5], String) {
        let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let clicks: Vec<(&str, usize, bool, [f64; 3])> =
            w.picks.values().flatten().filter_map(|p| Some((p.body.as_deref()?, p.index?, p.edge.is_some(), p.edge.or(p.face)?))).collect();
        let start = Instant::now();
        let _ = solidcraft_doc::weld_build::weld_type_for(&parts, &clicks);
        let tell = ms(start);
        let start = Instant::now();
        let _ = weld_groove_shape(w, world);
        let groove = ms(start);
        let start = Instant::now();
        let _ = weld_runs_closed(w, world, &[]);
        let closed = ms(start);
        let mut settings = w.clone();
        let start = Instant::now();
        let built = build_weld_preview_saving(&mut settings, world);
        let build = ms(start);
        let start = Instant::now();
        let outcome = match &built {
            Ok(p) => {
                let meshed = p.beads.iter().filter(|b| b.mesh(&MeshTolerance::chord((b.size() * 2e-3).max(1e-3))).is_ok()).count();
                format!("{} beads ({meshed} meshed), faces {}", p.beads.len(), face_kinds(&p.beads))
            }
            Err(why) => format!("REFUSED: {why}"),
        };
        ([tell, groove, closed, build, ms(start)], outcome)
    };
    let stages = |t: [f64; 5]| {
        let sum: f64 = t.iter().sum();
        format!("tell {:.0} groove {:.0} closed {:.0} build {:.0} mesh {:.0} = {sum:.0}", t[0], t[1], t[2], t[3], t[4])
    };
    let spans = || {
        solidcraft_profile::report()
            .sorted()
            .iter()
            .take(8)
            .map(|r| format!("{:.0} ms {}/{} x{}", r.self_time.as_secs_f64() * 1e3, r.category, r.name, r.count))
            .collect::<Vec<_>>()
            .join("; ")
    };
    // the stages inside the general fillet builder and the pass layout, by their whole time (the
    // kernel's booleans and sweeps under them included)
    let stage_spans = || {
        solidcraft_profile::report()
            .sorted()
            .iter()
            .filter(|r| r.category == "weld" && (r.name.starts_with("fillet_") || r.name.starts_with("passes_")))
            .map(|r| format!("{:.0} ms {} x{}", r.total.as_secs_f64() * 1e3, r.name, r.count))
            .collect::<Vec<_>>()
            .join("; ")
    };
    let one = |f: fn(&ModelState) -> Option<WeldSettings>| -> Case { Box::new(move |w: &ModelState| f(w).map(|s| vec![s])) };
    let drag = |f: fn(&ModelState, u32) -> Option<WeldSettings>| -> Case { Box::new(move |w: &ModelState| (0..8).map(|k| f(w, k)).collect()) };
    let cases: Vec<(&str, Case)> = vec![
        // 1, 2: spot clicks on flat and on curved sheets
        ("1 spot flat, 1 click", one(|w| spots(w, "Spot lap sheets", 1))),
        ("1 spot flat, 3 clicks", one(|w| spots(w, "Spot lap sheets", 3))),
        ("2 spot curved, 1 click", one(|w| spots(w, "Sheets on a curve", 1))),
        ("2 spot curved, 3 clicks", one(|w| spots(w, "Sheets on a curve", 3))),
        // 3: All around off, then ticked
        ("3 all around off, box section foot", one(|w| foot_fillet(w, "Box section on plate", "tube 60x40x5", |_| ()))),
        ("3 all around on, box section foot", one(|w| foot_fillet(w, "Box section on plate", "tube 60x40x5", |s| s.all_around = true))),
        ("3 all around off, tube foot", one(|w| foot_fillet(w, "Tube on plate", "tube 60x4", |_| ()))),
        ("3 all around on, tube foot", one(|w| foot_fillet(w, "Tube on plate", "tube 60x4", |s| s.all_around = true))),
        ("3 all around off, Fillet T web foot", one(|w| foot_fillet(w, "Fillet T", "web", |_| ()))),
        ("3 all around on, Fillet T web foot", one(|w| foot_fillet(w, "Fillet T", "web", |s| s.all_around = true))),
        // 4: one pass, then a pass layout
        ("4 passes none, thick butt", one(|w| butt_on(w, "Passes thick butt", vec![]))),
        ("4 passes 1,2,3, thick butt", one(|w| butt_on(w, "Passes thick butt", vec![1, 2, 3]))),
        ("4 passes none, T bevel groove", one(|w| butt_on(w, "Groove 9 T bevel", vec![]))),
        ("4 passes 1,2,3, T bevel groove", one(|w| butt_on(w, "Groove 9 T bevel", vec![1, 2, 3]))),
        ("4 passes none, Fillet T a6", one(|w| foot_fillet(w, "Fillet T", "web", |s| s.size = [("a".to_owned(), 6.0)].into()))),
        (
            "4 passes 1,2,2, Fillet T a6",
            one(|w| {
                foot_fillet(w, "Fillet T", "web", |s| {
                    s.size = [("a".to_owned(), 6.0)].into();
                    passes(vec![1, 2, 2])(s);
                })
            }),
        ),
        // 5: a From/To length and an intermittent length dragged, 8 pointer steps each
        ("5 drag From/To length, Fillet T", drag(|w, k| foot_fillet(w, "Fillet T", "web", |s| s.extent = Some([5.0, 20.0 + 10.0 * f64::from(k)])))),
        (
            "5 drag intermittent length, Fillet T",
            drag(|w, k| {
                let length_mm = 10.0 + 2.0 * f64::from(k);
                foot_fillet(w, "Fillet T", "web", |s| s.spans = Some(WeldSpans { count: 3, length_mm, pitch_mm: 40.0 }))
            }),
        ),
    ];
    for (name, case) in &cases {
        if std::env::var("WT_ONLY").is_ok_and(|only| !name.contains(only.as_str())) {
            continue;
        }
        let opened = open();
        let world: &ModelState = &opened;
        let Some(steps) = case(world) else {
            println!("WI | {name} | parts, faces or joint not found |");
            continue;
        };
        solidcraft_profile::reset();
        solidcraft_profile::set_enabled(true);
        // with the engine's `solidcore-profile` feature, the kernel's own scopes inside the cold
        // preview's solidcore-ops calls (a bead sweep's stations, fits and checks) by own time
        #[cfg(feature = "solidcore-profile")]
        let ((cold, outcome), calls) = solidcraft_doc::kernel::profiled(|| preview(&steps[0], world));
        #[cfg(not(feature = "solidcore-profile"))]
        let (cold, outcome) = preview(&steps[0], world);
        solidcraft_profile::set_enabled(false);
        #[cfg(feature = "solidcore-profile")]
        println!("WI   kernel own/total (cold) {}", kernel_top!(&calls));
        let cold_spans = spans();
        let cold_stages = stage_spans();
        // the panel's stand-in, shown while a slow build runs
        let start = Instant::now();
        let quick = solidcraft_engine::weld_beads::weld_stand_in(&steps[0], world);
        println!("WI   stand-in {:.0} ms, {} beads", ms(start), quick.map_or(0, |q| q.len()));
        if steps.len() == 1 {
            let (warm, _) = preview(&steps[0], world);
            println!("WI | {name} | cold {} | warm {} | {outcome} |", stages(cold), stages(warm));
        } else {
            let warm: Vec<f64> = steps[1..].iter().map(|w| preview(w, world).0.iter().sum()).collect();
            let mean = warm.iter().sum::<f64>() / warm.len() as f64;
            let (lo, hi) = warm.iter().fold((f64::INFINITY, 0.0_f64), |(lo, hi), &t| (lo.min(t), hi.max(t)));
            println!("WI | {name} | cold {} | warm steps {lo:.0}/{mean:.0}/{hi:.0} ms (min/mean/max of {}) | {outcome} |", stages(cold), warm.len());
        }
        println!("WI   spans (cold) {cold_spans}");
        println!("WI   stages (cold) {cold_stages}");
    }
    // 2: the third click on curved sheets, the preview of the first two kept: only its spot built
    let name = "2 spot curved, 3rd click, 2 kept";
    if !std::env::var("WT_ONLY").is_ok_and(|only| !name.contains(only.as_str())) {
        let world = open();
        let Some(three) = spots(&world, "Sheets on a curve", 3) else {
            println!("WI | {name} | parts, faces or joint not found |");
            return;
        };
        let mut two = three.clone();
        if let Some(points) = two.picks.get_mut("point") {
            points.truncate(2);
        }
        let shown = solidcraft_engine::weld_beads::build_weld_preview_saving(&mut two, &world);
        let last = shown.ok().map(|p| (two, world.clone(), p));
        for pass in ["cold", "warm"] {
            let start = Instant::now();
            let built = solidcraft_engine::weld_beads::build_weld_preview_adding(&mut three.clone(), &world, last.as_ref());
            let took = ms(start);
            let outcome = built.map_or_else(|why| format!("REFUSED: {why}"), |p| format!("{} beads", p.beads.len()));
            println!("WI | {name} | {pass} build {took:.0} | {outcome} |");
        }
    }
}

/// pg2 group 8 (#24180 W6, 13 Dec): each weld type's preview (tell, groove, closed, build, mesh;
/// cold, then warm) next to its floor, the least the result itself costs: its beads made from
/// their finished records (no geometry worked out at all) and meshed for the view as the preview
/// meshes them. Any build of these beads costs at least that, so where the warm preview is under
/// 100 times the floor, 100x is impossible for that weld. `WT_ONLY` keeps the cases whose name
/// holds it. Run with
/// `cargo test -p solidcraft-engine --test weld_timing weld_floor_timing -- --ignored --nocapture`.
#[test]
#[ignore = "a timing probe on the playground model: run by hand"]
fn weld_floor_timing() {
    solidcraft_engine_app::install();
    use solidcraft_doc::kernel::MeshTolerance;
    use solidcraft_doc::weld::WeldSpans;
    use solidcraft_engine::weld_beads::build_weld_preview_saving;
    let ms = |start: Instant| start.elapsed().as_secs_f64() * 1e3;
    let path = std::env::var("WT_MODEL_A")
        .unwrap_or_else(|_| r"F:\Solidcraft Fork\claude-code-kit\weld-playground-models\sc\all-weld-types-with-pipes.sc".into());
    if !std::path::Path::new(&path).is_file() {
        println!("WF MODEL {path}: not found");
        return;
    }
    let open = || {
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": path.as_str()})).unwrap();
        s.world_state().unwrap()
    };
    let tolerance = |b: &Body| MeshTolerance::chord((b.size() * 2e-3).max(1e-3));
    // one preview as the panel runs it: its ms and its beads
    let preview = |w: &WeldSettings, world: &ModelState| -> (f64, Result<Vec<Body>, String>) {
        let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let clicks: Vec<(&str, usize, bool, [f64; 3])> =
            w.picks.values().flatten().filter_map(|p| Some((p.body.as_deref()?, p.index?, p.edge.is_some(), p.edge.or(p.face)?))).collect();
        let start = Instant::now();
        let _ = solidcraft_doc::weld_build::weld_type_for(&parts, &clicks);
        let _ = weld_groove_shape(w, world);
        let _ = weld_runs_closed(w, world, &[]);
        let built = build_weld_preview_saving(&mut w.clone(), world).map(|p| p.beads);
        if let Ok(beads) = &built {
            for b in beads {
                let _ = b.mesh(&tolerance(b));
            }
        }
        (ms(start), built)
    };
    let joint = |weld_type: &'static str, size: &'static [(&'static str, f64)]| {
        move |w: &mut WeldSettings| {
            w.weld_type = weld_type.into();
            w.size = size.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect();
            w.face = "flat".into();
            w.tack_mode = "count".into();
        }
    };
    let on = |world: &ModelState, set: &str, edit: &dyn Fn(&mut WeldSettings)| {
        let mut template = WeldSettings::default();
        edit(&mut template);
        on_first_joint(world, set, &template)
    };
    // a seam on lapped sheets: two points along x over the lap on the upper sheet, the lower
    // sheet's top as the area
    let seam = |world: &ModelState, set: &str, process: Option<&str>, w: f64| -> Option<WeldSettings> {
        let (un, ub, (umin, umax)) = part_of(world, set, "upper sheet")?;
        let (ln, lb, (lmin, lmax)) = part_of(world, set, "lower sheet")?;
        let y = 0.5 * (umin[1].max(lmin[1]) + umax[1].min(lmax[1]));
        let (x0, x1) = (umin[0].max(lmin[0]) + 20.0, umax[0].min(lmax[0]) - 20.0);
        let line = vec![face_hit(un, ub, [x0, y, umax[2] + 10.0], [0.0, 0.0, -1.0])?, face_hit(un, ub, [x1, y, umax[2] + 10.0], [0.0, 0.0, -1.0])?];
        let area = vec![face_hit(ln, lb, [0.5 * (lmin[0] + lmax[0]), lmin[1] + 5.0, lmax[2] + 10.0], [0.0, 0.0, -1.0])?];
        Some(weld("seam", &[("w", w)], vec![("line", line), ("area", area)], |s| s.process = process.map(Into::into)))
    };
    let cases: Vec<(&str, Box<dyn Fn(&ModelState) -> Option<WeldSettings>>)> = vec![
        ("fillet a3, Fillet T web foot", Box::new(|w: &ModelState| foot_fillet(w, "Fillet T", "web", |_| ()))),
        ("fillet a3 on joint, Box section", Box::new(move |w: &ModelState| on(w, "Box section on plate", &joint("fillet", &[("a", 3.0)])))),
        (
            "fillet all around, box section",
            Box::new(|w: &ModelState| foot_fillet(w, "Box section on plate", "tube 60x40x5", |s| s.all_around = true)),
        ),
        ("fillet all around, tube", Box::new(|w: &ModelState| foot_fillet(w, "Tube on plate", "tube 60x4", |s| s.all_around = true))),
        ("fillet From/To 5..40, Fillet T", Box::new(|w: &ModelState| foot_fillet(w, "Fillet T", "web", |s| s.extent = Some([5.0, 40.0])))),
        (
            "fillet intermittent 3x12/40, Fillet T",
            Box::new(|w: &ModelState| foot_fillet(w, "Fillet T", "web", |s| s.spans = Some(WeldSpans { count: 3, length_mm: 12.0, pitch_mm: 40.0 }))),
        ),
        ("butt h1, Groove 1 Square", Box::new(move |w: &ModelState| on(w, "Groove 1 Square", &joint("butt", &[("h", 1.0)])))),
        ("butt h1, Butt V plates 2 mm gap", Box::new(move |w: &ModelState| on(w, "Butt V plates 2 mm gap", &joint("butt", &[("h", 1.0)])))),
        ("butt passes 1,2,3, thick butt", Box::new(|w: &ModelState| butt_on(w, "Passes thick butt", vec![1, 2, 3]))),
        ("edge w6, Edge flanged sheets", Box::new(move |w: &ModelState| on(w, "Edge flanged sheets", &joint("edge", &[("w", 6.0)])))),
        ("tack l10 n3, Fillet T", Box::new(move |w: &ModelState| on(w, "Fillet T", &joint("tack", &[("l", 10.0), ("n", 3.0)])))),
        ("tack l10 n3, Groove 1 Square", Box::new(move |w: &ModelState| on(w, "Groove 1 Square", &joint("tack", &[("l", 10.0), ("n", 3.0)])))),
        ("spot d5 flat, 1 click", Box::new(|w: &ModelState| spots(w, "Spot lap sheets", 1))),
        ("spot d5 curved, 1 click", Box::new(|w: &ModelState| spots(w, "Sheets on a curve", 1))),
        ("spot d5 curved, 3 clicks", Box::new(|w: &ModelState| spots(w, "Sheets on a curve", 3))),
        ("seam w5, lap sheets", Box::new(move |w: &ModelState| seam(w, "Seam lap sheets", None, 5.0))),
        ("seam 52 w3, fusion lap sheets", Box::new(move |w: &ModelState| seam(w, "Fusion lap sheets", Some("52"), 3.0))),
        (
            "plug h8, plate with hole",
            Box::new(|w: &ModelState| {
                let (tn, tb, (tmin, tmax)) = part_of(w, "Plug plate with hole", "top plate")?;
                let mid = [0.5 * (tmin[0] + tmax[0]), 0.5 * (tmin[1] + tmax[1]), 0.5 * (tmin[2] + tmax[2])];
                Some(weld("plug", &[("h", 8.0)], vec![("hole", vec![face_hit(tn, tb, mid, [0.0, 1.0, 0.0])?])], |s| s.face = "flat".into()))
            }),
        ),
        (
            "stud d10, plate",
            Box::new(|w: &ModelState| {
                let (pn, pb, (pmin, pmax)) = part_of(w, "Stud on plate", ": plate")?;
                let (sn, sb, (smin, smax)) = part_of(w, "Stud on plate", "stud M10")?;
                let ring = face_hit(sn, sb, [smax[0] + 50.0, 0.5 * (smin[1] + smax[1]), 0.5 * (smin[2] + smax[2])], [-1.0, 0.0, 0.0])?;
                let point = face_hit(pn, pb, [pmin[0] + 10.0, pmin[1] + 10.0, pmax[2] + 10.0], [0.0, 0.0, -1.0])?;
                Some(weld("stud", &[("d", 10.0)], vec![("ring", vec![ring]), ("point", vec![point])], |_| ()))
            }),
        ),
        (
            "surfacing t2, plate",
            Box::new(|w: &ModelState| {
                let (pn, pb, (pmin, pmax)) = part_of(w, "Surfacing plate", ": plate")?;
                let area = face_hit(pn, pb, [0.5 * (pmin[0] + pmax[0]), 0.5 * (pmin[1] + pmax[1]), pmax[2] + 10.0], [0.0, 0.0, -1.0])?;
                Some(weld("surfacing", &[("t", 2.0)], vec![("area", vec![area])], |_| ()))
            }),
        ),
        (
            "butt h1 round two pipes",
            // the two tubes of one set by their exact names (a bare "Pipe" prefix took "Pipe butt
            // V" and "Pipe butt V 114 mm" as one set, and their bevel and cut bodies as tubes)
            Box::new(|w: &ModelState| {
                let (an, ab, (amin, amax)) = part_of(w, "Pipe butt V 114 mm", "tube A")?;
                let (bn, bb, (bmin, bmax)) = part_of(w, "Pipe butt V 114 mm", "tube B")?;
                let centre = |lo: [f64; 3], hi: [f64; 3]| [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]), 0.5 * (lo[2] + hi[2])];
                let (ca, cb) = (centre(amin, amax), centre(bmin, bmax));
                // the tubes' axis: the way their middles lie apart; across it, up (z) or else x
                let k = (0..3).max_by(|&i, &j| (cb[i] - ca[i]).abs().total_cmp(&(cb[j] - ca[j]).abs()))?;
                let up = if k == 2 { 0 } else { 2 };
                let toward = if cb[k] > ca[k] { 1.0 } else { -1.0 };
                // the gap's middle, at a point of the wall just inside the outer radius
                let mut g = ca;
                g[k] = 0.5 * (if toward > 0.0 { amax[k] + bmin[k] } else { amin[k] + bmax[k] });
                g[up] += 0.5 * (amax[up] - amin[up]).min(bmax[up] - bmin[up]) - 0.5;
                let dir = |s: f64| {
                    let mut d = [0.0; 3];
                    d[k] = s;
                    d
                };
                let groove = vec![face_hit(an, ab, g, dir(-toward))?, face_hit(bn, bb, g, dir(toward))?];
                let over = |c: [f64; 3], hi: [f64; 3]| {
                    let mut p = c;
                    p[up] = hi[up] + 50.0;
                    p
                };
                let mut down = [0.0; 3];
                down[up] = -1.0;
                let area = vec![face_hit(an, ab, over(ca, amax), down)?, face_hit(bn, bb, over(cb, bmax), down)?];
                Some(weld("butt", &[("h", 1.0)], vec![("groove", groove), ("area", area)], |s| s.face = "flat".into()))
            }),
        ),
        // chat 7 (13 Dec): every groove the model holds, on its first joint
        ("butt h1, Groove 2 V", Box::new(move |w: &ModelState| on(w, "Groove 2 V", &joint("butt", &[("h", 1.0)])))),
        ("butt h1, Groove 3 Bevel", Box::new(move |w: &ModelState| on(w, "Groove 3 Bevel", &joint("butt", &[("h", 1.0)])))),
        ("butt h1, Groove 4 X", Box::new(move |w: &ModelState| on(w, "Groove 4 X", &joint("butt", &[("h", 1.0)])))),
        ("butt h1, Groove 5 K", Box::new(move |w: &ModelState| on(w, "Groove 5 K", &joint("butt", &[("h", 1.0)])))),
        ("butt h1, Groove 6 Y", Box::new(move |w: &ModelState| on(w, "Groove 6 Y", &joint("butt", &[("h", 1.0)])))),
        ("butt h1, Groove 7 U", Box::new(move |w: &ModelState| on(w, "Groove 7 U", &joint("butt", &[("h", 1.0)])))),
        ("butt h1, Groove 8 J", Box::new(move |w: &ModelState| on(w, "Groove 8 J", &joint("butt", &[("h", 1.0)])))),
        ("butt h1, Groove 9 T bevel", Box::new(move |w: &ModelState| on(w, "Groove 9 T bevel", &joint("butt", &[("h", 1.0)])))),
        ("butt h1, Groove 10 T K", Box::new(move |w: &ModelState| on(w, "Groove 10 T K", &joint("butt", &[("h", 1.0)])))),
        ("butt h1, Groove 15 X 6 over 2", Box::new(move |w: &ModelState| on(w, "Groove 15 X 6 over 2", &joint("butt", &[("h", 1.0)])))),
        // the four roots, on the V
        (
            "butt root melt_through, Groove 2 V",
            Box::new(move |w: &ModelState| {
                on(w, "Groove 2 V", &|s: &mut WeldSettings| {
                    joint("butt", &[("h", 1.0)])(s);
                    s.root = "melt_through".into();
                })
            }),
        ),
        (
            "butt root backing_run, Groove 2 V",
            Box::new(move |w: &ModelState| {
                on(w, "Groove 2 V", &|s: &mut WeldSettings| {
                    joint("butt", &[("h", 1.0)])(s);
                    s.root = "backing_run".into();
                })
            }),
        ),
        (
            "butt root backing_permanent, Groove 2 V",
            Box::new(move |w: &ModelState| {
                on(w, "Groove 2 V", &|s: &mut WeldSettings| {
                    joint("butt", &[("h", 1.0)])(s);
                    s.root = "backing_permanent".into();
                })
            }),
        ),
        (
            "butt root backing_removable, Groove 2 V",
            Box::new(move |w: &ModelState| {
                on(w, "Groove 2 V", &|s: &mut WeldSettings| {
                    joint("butt", &[("h", 1.0)])(s);
                    s.root = "backing_removable".into();
                })
            }),
        ),
        // spots: flat at 3 clicks, a projection weld (round projections: the only shape the
        // builder lays from the panel's settings)
        ("spot d5 flat, 3 clicks", Box::new(|w: &ModelState| spots(w, "Spot lap sheets", 3))),
        ("projection d5, 1 click", Box::new(|w: &ModelState| spots_with(w, "Projection sheets", 1, Some("23")))),
        ("projection d5, 3 clicks", Box::new(|w: &ModelState| spots_with(w, "Projection sheets", 3, Some("23")))),
        ("seam w5, sheets on a curve", Box::new(move |w: &ModelState| seam(w, "Sheets on a curve", None, 5.0))),
        (
            "plug h8, slot",
            Box::new(|w: &ModelState| {
                let (tn, tb, (tmin, tmax)) = part_of(w, "Slot", "top plate")?;
                let mid = [0.5 * (tmin[0] + tmax[0]), 0.5 * (tmin[1] + tmax[1]), 0.5 * (tmin[2] + tmax[2])];
                Some(weld("plug", &[("h", 8.0)], vec![("hole", vec![face_hit(tn, tb, mid, [0.0, 1.0, 0.0])?])], |s| s.face = "flat".into()))
            }),
        ),
        (
            "surfacing t1, plate",
            Box::new(|w: &ModelState| {
                let (pn, pb, (pmin, pmax)) = part_of(w, "Surfacing plate", ": plate")?;
                let area = face_hit(pn, pb, [0.5 * (pmin[0] + pmax[0]), 0.5 * (pmin[1] + pmax[1]), pmax[2] + 10.0], [0.0, 0.0, -1.0])?;
                Some(weld("surfacing", &[("t", 1.0)], vec![("area", vec![area])], |_| ()))
            }),
        ),
        (
            "surfacing t4, plate",
            Box::new(|w: &ModelState| {
                let (pn, pb, (pmin, pmax)) = part_of(w, "Surfacing plate", ": plate")?;
                let area = face_hit(pn, pb, [0.5 * (pmin[0] + pmax[0]), 0.5 * (pmin[1] + pmax[1]), pmax[2] + 10.0], [0.0, 0.0, -1.0])?;
                Some(weld("surfacing", &[("t", 4.0)], vec![("area", vec![area])], |_| ()))
            }),
        ),
        (
            "fillet z1 3 z2 5, Fillet T web foot",
            Box::new(|w: &ModelState| foot_fillet(w, "Fillet T", "web", |s| s.size = [("z1".to_owned(), 3.0), ("z2".to_owned(), 5.0)].into())),
        ),
        ("fillet a3 other side, Fillet T web foot", Box::new(|w: &ModelState| foot_fillet(w, "Fillet T", "web", |s| s.side = "other".into()))),
    ];
    for (name, case) in &cases {
        if std::env::var("WT_ONLY").is_ok_and(|only| !name.contains(only.as_str())) {
            continue;
        }
        let world = open();
        let Some(w) = case(&world) else {
            println!("WF | {name} | parts, faces or joint not found |");
            continue;
        };
        #[cfg(feature = "solidcore-profile")]
        let ((cold, built), calls) = solidcraft_doc::kernel::profiled(|| preview(&w, &world));
        #[cfg(not(feature = "solidcore-profile"))]
        let (cold, built) = preview(&w, &world);
        #[cfg(feature = "solidcore-profile")]
        println!("WF   kernel own/total (cold) {}", kernel_top!(&calls));
        solidcraft_profile::reset();
        solidcraft_profile::set_enabled(true);
        let (warm, _) = preview(&w, &world);
        solidcraft_profile::set_enabled(false);
        let warm_spans: Vec<String> = solidcraft_profile::report()
            .sorted()
            .iter()
            .take(12)
            .map(|r| format!("{:.1} ms {}/{} x{}", r.self_time.as_secs_f64() * 1e3, r.category, r.name, r.count))
            .collect();
        println!("WF   spans (warm) {}", warm_spans.join("; "));
        // the first picture (#24180 Q4): the panel's stand-in, shown while a slow build runs, and
        // its mesh, warm (after one call), with its own spans
        let _ = solidcraft_engine::weld_beads::weld_stand_in(&w, &world);
        solidcraft_profile::reset();
        solidcraft_profile::set_enabled(true);
        let start = Instant::now();
        let quick = solidcraft_engine::weld_beads::weld_stand_in(&w, &world).unwrap_or_default();
        let meshed = quick.iter().filter(|b| b.mesh(&tolerance(b)).is_ok()).count();
        let first = ms(start);
        solidcraft_profile::set_enabled(false);
        let quick_spans: Vec<String> = solidcraft_profile::report()
            .sorted()
            .iter()
            .take(8)
            .map(|r| format!("{:.1} ms {}/{} x{}", r.self_time.as_secs_f64() * 1e3, r.category, r.name, r.count))
            .collect();
        let first_line =
            format!("WF   first picture | {name} | stand-in {first:.1} ms, {} solids ({meshed} drawn) | {}", quick.len(), quick_spans.join("; "));
        let beads = match built {
            Ok(beads) if !beads.is_empty() => beads,
            Ok(_) => {
                println!("WF | {name} | cold {cold:.1} | warm {warm:.1} | no beads |");
                continue;
            }
            Err(why) => {
                println!("WF | {name} | cold {cold:.1} | warm {warm:.1} | REFUSED: {} |", why.chars().take(120).collect::<String>());
                continue;
            }
        };
        // the floor: the finished beads' records (taken outside the timing) made into bodies,
        // then meshed as the preview meshes them; the least of 3 tries
        let records: Vec<_> = beads.iter().filter_map(|b| solidcraft_kernel::brep_record(b).ok()).collect();
        let (mut make, mut mesh) = (f64::INFINITY, f64::INFINITY);
        for _ in 0..3 {
            let start = Instant::now();
            let made: Vec<Body> = records.iter().filter_map(|r| Body::from_record(r.clone()).ok()).collect();
            make = make.min(ms(start));
            let start = Instant::now();
            let meshed = made.iter().filter(|b| b.mesh(&tolerance(b)).is_ok()).count();
            mesh = mesh.min(ms(start));
            assert_eq!((made.len(), meshed), (beads.len(), beads.len()), "{name}: every bead made again from its record and meshed");
        }
        let floor = make + mesh;
        let verdict = if warm < 100.0 * floor { "100x impossible" } else { "100x not ruled out" };
        println!(
            "WF | {name} | cold {cold:.1} | warm {warm:.1} | floor {floor:.2} (make {make:.2} + mesh {mesh:.2}) | warm {:.0}x the floor: {verdict} | {} beads, faces {} |",
            warm / floor,
            beads.len(),
            face_kinds(&beads)
        );
        println!("{first_line}");
    }
}

/// Item 20 (his rulings of 18 Dec: 0.1 s per weld AND per joint; reopening aimed 1000x faster):
/// where the time goes on the part-37 frame, 85 RHS members with 156 T-joints
/// (`C:\SolidcraftTest\work37`; `WT_GRID` and `WT_EACH` name other files). Numbers before any fix,
/// each with the profiler's largest spans by their own time: the joints found among all the
/// members; a fillet a3 on one joint, as the Weld panel builds it, on 20 joints; the same by
/// `weld.create`; one weld over 32 joints; reopening the design that has a weld on every joint and
/// building every bead (`weld.status`, 42-46 s in part 37). Lines start `TS`. Run with
/// `cargo test -p solidcraft-engine --test weld_timing weld_scale_timing -- --ignored --nocapture`.
#[test]
#[ignore = "a timing on the part-37 frame: run by hand"]
fn weld_scale_timing() {
    solidcraft_engine_app::install();
    let ms = |start: Instant| start.elapsed().as_secs_f64() * 1e3;
    // the profiler's largest spans since `profiled` started, by their own time
    let spans = |n: usize| {
        let rows = solidcraft_profile::report().sorted();
        rows.iter()
            .take(n)
            .map(|r| format!("{:.0} ms {}/{} x{}", r.self_time.as_secs_f64() * 1e3, r.category, r.name, r.count))
            .collect::<Vec<_>>()
            .join("; ")
    };
    let profiled = |f: &mut dyn FnMut()| {
        solidcraft_profile::reset();
        solidcraft_profile::set_enabled(true);
        f();
        solidcraft_profile::set_enabled(false);
    };
    // the least, the middle and the most of `times` (ms)
    let spread = |times: &[f64]| {
        let mut t = times.to_vec();
        t.sort_by(f64::total_cmp);
        match (t.first(), t.get(t.len() / 2), t.last()) {
            (Some(lo), Some(mid), Some(hi)) => format!("least {lo:.0} ms, middle {mid:.0} ms, most {hi:.0} ms"),
            _ => "none".to_owned(),
        }
    };
    // the floor (as weld_floor_timing's): the finished beads made again from their records and
    // meshed as the view meshes them, the least of 3 tries; no build of them costs less
    let floor = |beads: &[Body]| -> (f64, f64) {
        use solidcraft_doc::kernel::MeshTolerance;
        let records: Vec<_> = beads.iter().filter_map(|b| solidcraft_kernel::brep_record(b).ok()).collect();
        let (mut make, mut mesh) = (f64::INFINITY, f64::INFINITY);
        for _ in 0..3 {
            let start = Instant::now();
            let made: Vec<Body> = records.iter().filter_map(|r| Body::from_record(r.clone()).ok()).collect();
            make = make.min(ms(start));
            let start = Instant::now();
            for b in &made {
                let _ = b.mesh(&MeshTolerance::chord((b.size() * 2e-3).max(1e-3)));
            }
            mesh = mesh.min(ms(start));
        }
        (make, mesh)
    };
    let path = |var: &str, file: &str| std::env::var(var).unwrap_or_else(|_| format!(r"C:\SolidcraftTest\work37\{file}"));
    let (grid, each) = (path("WT_GRID", "grid_g.sc"), path("WT_EACH", "w_each.sc"));
    for file in [&grid, &each] {
        if !std::path::Path::new(file).is_file() {
            println!("TS MODEL {file}: not found");
            return;
        }
    }

    // the frame, and the joints among all its members ("weld all found joints")
    let mut s = Session::default();
    let start = Instant::now();
    s.execute("doc.open", &json!({"path": grid.as_str()})).unwrap();
    let world = s.world_state().unwrap();
    println!("TS OPEN frame without welds: {:.0} ms, {} bodies", ms(start), world.bodies.len());
    let names: Vec<&str> = world.bodies.iter().map(|b| b.name.as_str()).collect();
    let bodies: Vec<&Body> = world.bodies.iter().map(|b| &b.body).collect();
    let mut joints = Vec::new();
    let mut took = 0.0;
    profiled(&mut || {
        let start = Instant::now();
        joints = find_joints_among(&bodies, DEFAULT_REACH_MM).unwrap_or_default();
        took = ms(start);
    });
    println!("TS JOINTS {} found among {} members in {took:.0} ms | {}", joints.len(), bodies.len(), spans(8));
    let template = weld("fillet", &[("a", 3.0)], Vec::new(), |_| ());
    let welds = welds_on_joints(&template, &joints, &bodies, &names).welds;
    println!("TS WELDS one fillet a3 per joint: {} of {} joints", welds.len(), joints.len());

    // one weld on one joint, as the Weld panel builds it (cold first, then the rest)
    let mut times = Vec::new();
    let mut built = 0;
    let mut beads: Vec<Body> = Vec::new();
    profiled(&mut || {
        for (_, w) in welds.iter().take(20) {
            let start = Instant::now();
            if let Ok((made, _)) = build_weld_preview_noted(w, &world) {
                built += 1;
                beads.extend(made);
            }
            times.push(ms(start));
        }
    });
    let (make, mesh) = floor(&beads);
    let per = (make + mesh) / built.max(1) as f64;
    let middle = {
        let mut t = times.clone();
        t.sort_by(f64::total_cmp);
        t.get(t.len() / 2).copied().unwrap_or(0.0)
    };
    println!(
        "TS FLOOR per joint: {per:.1} ms (make {make:.1} + mesh {mesh:.1} ms for {} beads of {built} welds); the build's middle is {:.0}x the floor",
        beads.len(),
        middle / per.max(1e-9)
    );
    println!(
        "TS PER JOINT panel build, {} welds of one joint ({built} built): first {:.0} ms; {} | {}",
        times.len(),
        times.first().copied().unwrap_or(0.0),
        spread(&times),
        spans(15)
    );

    // the same by weld.create, as part 37 ran it: each a new weld in the design
    let create = |s: &mut Session, w: &WeldSettings| -> (f64, Result<serde_json::Value, String>) {
        let params = json!({"weld_type": w.weld_type, "size": w.size, "picks": w.picks});
        let start = Instant::now();
        let reply = s.execute("weld.create", &params).map_err(|e| e.to_string());
        (ms(start), reply)
    };
    let mut times = Vec::new();
    let mut refused = Vec::new();
    profiled(&mut || {
        for (_, w) in welds.iter().take(20) {
            let (t, reply) = create(&mut s, w);
            times.push(t);
            if let Err(why) = reply {
                refused.push(why);
            }
        }
    });
    println!(
        "TS PER JOINT weld.create, {} welds of one joint ({} refused{}): {} | {}",
        times.len(),
        refused.len(),
        refused.first().map_or(String::new(), |w| format!(", first: {w}")),
        spread(&times),
        spans(15)
    );

    // one weld over 32 joints: the picks of 32 one-joint welds in one
    let mut many = template.clone();
    for (_, w) in welds.iter().skip(20).take(32) {
        for (group, picks) in &w.picks {
            many.picks.entry(group.clone()).or_default().extend(picks.iter().cloned());
        }
    }
    let mut outcome = String::new();
    profiled(&mut || {
        let start = Instant::now();
        let beads = build_weld_preview_noted(&many, &world).map(|(beads, _)| beads.len());
        outcome = format!("{:.0} ms, {}", ms(start), beads.map_or_else(|why| format!("REFUSED: {why}"), |n| format!("{n} beads")));
    });
    println!("TS PER WELD 32 joints, panel build: {outcome} | {}", spans(15));
    let (t, reply) = create(&mut s, &many);
    println!("TS PER WELD 32 joints, weld.create: {t:.0} ms, {}", reply.map_or_else(|why| format!("REFUSED: {why}"), |_| "made".to_owned()));

    // reopening the design with a weld on every joint: the parts, then every bead
    let mut r = Session::default();
    let start = Instant::now();
    r.execute("doc.open", &json!({"path": each.as_str()})).unwrap();
    println!("TS REOPEN open (parts, records): {:.0} ms", ms(start));
    let mut status = String::new();
    profiled(&mut || {
        let start = Instant::now();
        let reply = r.execute("weld.status", &json!({}));
        let welds = reply.as_ref().ok().and_then(|v| v.as_array().map(Vec::len).or_else(|| v.get("welds").and_then(|w| w.as_array()).map(Vec::len)));
        status = format!(
            "{:.0} ms, {} welds{}",
            ms(start),
            welds.map_or("?".to_owned(), |n| n.to_string()),
            reply.err().map_or(String::new(), |e| format!(", ERROR {e}"))
        );
    });
    println!("TS REOPEN weld.status, every bead built: {status} | {}", spans(32));
    // the general fillet builder's tries, by why each was made, whatever their own time
    let rows = solidcraft_profile::report().sorted();
    let tries: Vec<String> = [
        "fillet_try_first",
        "fillet_try_skip",
        "fillet_try_crest",
        "fillet_try_smaller",
        "fillet_among",
        "fillet_meet_read",
        "fillet_quick_holes",
        "fillet_quick_concavity",
        "fillet_quick_sheet",
    ]
    .iter()
    .map(|name| {
        let (count, took) = rows.iter().filter(|r| r.name == *name).fold((0, 0.0), |(c, t), r| (c + r.count, t + r.total.as_secs_f64() * 1e3));
        format!("{name} x{count} {took:.0} ms in all")
    })
    .collect();
    println!("TS REOPEN tries: {}", tries.join("; "));
    // the reopen's floor: every bead the status built, made again from its record and meshed
    let parts = r.world_state().unwrap();
    let shown = r.with_weld_beads(parts.clone());
    let kept: Vec<Body> = shown.bodies.iter().skip(parts.bodies.len()).map(|b| b.body.clone()).collect();
    let (make, mesh) = floor(&kept);
    println!("TS FLOOR reopen: {:.0} ms (make {make:.0} + mesh {mesh:.0} ms) for {} beads of 156 welds", make + mesh, kept.len());
    // a second weld.status: what is left once the beads are kept
    let start = Instant::now();
    let _ = r.execute("weld.status", &json!({}));
    println!("TS REOPEN weld.status again: {:.0} ms", ms(start));
}
