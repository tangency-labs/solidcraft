//! Weld playground (T249, 4a), local only: what each weld type costs on the two playground
//! models, as the app spends it. A test binary of its own, so a timing round builds only this
//! file against the engine, not the engine's whole test module.

use serde_json::json;
use solidcraft_doc::kernel::Body;
use solidcraft_doc::weld::{WeldPick, WeldRecord, WeldSettings};
use solidcraft_doc::weld_joints::{DEFAULT_REACH_MM, find_joints_among, welds_on_joints};
use solidcraft_engine::Session;
use solidcraft_engine::weld_beads::{build_weld_preview_noted, weld_groove_shape, weld_runs_closed};
use std::collections::BTreeMap;
use std::time::Instant;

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
            };
            let w = serde_json::from_value::<WeldRecord>(serde_json::to_value(&record).unwrap()).unwrap().settings;
            solidcraft_profile::reset();
            solidcraft_profile::set_enabled(true);
            let start = Instant::now();
            let groove = weld_groove_shape(&w, &world);
            let groove_ms = ms(start);
            let start = Instant::now();
            let closed = weld_runs_closed(&w, &world);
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
            println!("W2 PLAYGROUND MESH {corners:?}: {} faces, {unmeshed} unmeshed (coarse), mesh volume {:.1}", b.face_count(), mesh.measure().volume);
            assert_eq!(unmeshed, 0, "{corners:?}: faces the view leaves out");
            assert!((mesh.measure().volume - v).abs() < 0.01 * v, "{corners:?}: the drawn bead has holes");
        }
        volumes.push((beads.len(), v));
    }
    assert!(volumes[0].0 == 1 && (volumes[0].1 - 1880.0).abs() < 4.0, "wrapped: {volumes:?}");
    assert!(volumes[1].0 == 1 && (volumes[1].1 - 1901.8).abs() < 4.0, "mitred: {volumes:?}");
}
