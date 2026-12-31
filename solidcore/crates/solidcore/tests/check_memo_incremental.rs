//! The incremental check (`geom::check_memo`): a check that meets neighbourhoods an earlier
//! check found clean skips their geometric tests, and must report exactly what the full
//! check reports. Every body here is checked in full (`Kernel::memoize_curve_caches` off),
//! then twice on one kernel with the memo on, each time on a fresh body: the first check
//! fills the memo, the second skips what it can. The three must give the same lines.
//!
//! The bodies: the primitives, a boolean result, plates with grids of holes, every `.smb`
//! under `crates/solidcore/tests/data` and every fixture directory, and bodies made broken
//! after a clean check of the same shape, whose broken neighbourhoods must be tested again.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use solidcore::boolean::api_brep::boolean_difference;
use solidcore::curve::curve::Curve;
use solidcore::geom::attribute::AttributeStore;
use solidcore::math::{Point3, Vec3};
use solidcore::primitive::api_curves::{create_circle, create_line_segment};
use solidcore::primitive::api_primitives as primitives;
use solidcore::sweep::api_brep::create_linear_sweep;
use solidcore::sweep::screw::screw_sweep;
use solidcore::topology::brep::p10::TopologyEnv;
use solidcore::topology::brep::p7::read_from_file;
use solidcore::topology::brep::validation::{
    check_brep, check_brep_full, update_tolerances_after_boolean, CheckLevel, ValidityScope,
};
use solidcore::topology::database_io::FileType;
use solidcore::topology::topology::NotifyRecords;
use solidcore::{Brep, Kernel};
use std::path::{Path, PathBuf};

/// Reads `bytes` as an ASCII `.smb` and names it by arena identities; `None` when the
/// reader refuses it.
fn read_smb(bytes: Vec<u8>) -> Option<Brep> {
    let mut k = Kernel::default();
    let mut b = Brep::new_with_infinite_region().ok()?;
    let mut records = NotifyRecords::new();
    let mut attributes = AttributeStore::default();
    let key = solidcore::topology::loopuse::notify_ref;
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut attributes,
        key_of: &key,
        records: &mut records,
        next_key: 1 << 50,
    };
    read_from_file(&mut k, &mut b, bytes, FileType::Ascii, false, &mut env).ok()?;
    b.use_arena_naming().ok()?;
    Some(b)
}

/// Every `.smb` file under `dir`.
fn smb_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut entries: Vec<_> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            out.extend(smb_files(&p));
        } else if p.extension().is_some_and(|e| e == "smb") {
            out.push(p);
        }
    }
    out
}

/// The check lines at level 2 of a fresh body from `make`, in full.
fn full(make: &dyn Fn() -> Brep) -> Vec<String> {
    let mut k = Kernel::default();
    let mut b = make();
    match check_brep_full(&mut k, &mut b, CheckLevel::Level2, ValidityScope::Body) {
        Ok(check) => check.lines(),
        Err(e) => vec![format!("error: {e}")],
    }
}

/// The check lines at level 2 of a fresh body from `make`, on `k` with its memo.
fn on(k: &mut Kernel, make: &dyn Fn() -> Brep) -> Vec<String> {
    let mut b = make();
    match check_brep(k, &mut b, CheckLevel::Level2) {
        Ok(check) => check.lines(),
        Err(e) => vec![format!("error: {e}")],
    }
}

/// Checks the body `make` builds in full and twice on one kernel with the memo, and
/// requires the same lines; says whether the body was found valid. With `digested`, a valid
/// body must also leave something clean: its geometry is all of kinds with a digest.
fn same(label: &str, make: &dyn Fn() -> Brep, digested: bool) -> bool {
    let want = full(make);
    let mut k = Kernel::default();
    assert_eq!(on(&mut k, make), want, "{label}: first check");
    let filled = k.check_memo.borrow().len();
    assert_eq!(on(&mut k, make), want, "{label}: second check");
    if digested && want.is_empty() {
        assert!(filled > 0, "{label}: a valid body left nothing clean");
    }
    want.is_empty()
}

/// A `side` by `side` by 10 plate with `n` by `n` circular holes of radius 3 on a 20
/// grid, swept from a square of lines and B-spline circles.
fn plate(n: u32) -> Brep {
    plate_with_first_hole_moved(n, 0.0)
}

/// [`plate`] with its first hole's centre moved `dx` along x.
fn plate_with_first_hole_moved(n: u32, dx: f64) -> Brep {
    let side = 20.0 * f64::from(n);
    let corners = [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(side, 0.0, 0.0),
        Point3::new(side, side, 0.0),
        Point3::new(0.0, side, 0.0),
    ];
    let mut curves: Vec<Curve> = (0..4)
        .map(|i| Curve::from(create_line_segment(corners[i], corners[(i + 1) % 4]).unwrap()))
        .collect();
    for i in 0..n * n {
        let c = Point3::new(
            10.0 + f64::from(i % n) * 20.0 + if i == 0 { dx } else { 0.0 },
            10.0 + f64::from(i / n) * 20.0,
            0.0,
        );
        curves.push(Curve::from(create_circle(c, 3.0).unwrap()));
    }
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let mut k = Kernel::default();
    create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), 10.0, true).unwrap()
}

fn holed_block() -> Brep {
    let mut k = Kernel::default();
    let o = Point3::new(0.0, 0.0, 0.0);
    let block = primitives::create_box(&mut k, o, 4.0, 4.0, 2.0).unwrap();
    let drill = primitives::create_cylinder(&mut k, Point3::new(2.0, 2.0, -1.0), 1.0, 4.0).unwrap();
    let mut holed = boolean_difference(&mut k, block, drill).unwrap();
    holed.refresh_cached_topology();
    holed
}

/// A body maker of [`primitives_and_a_boolean_check_the_same_incrementally`].
type Maker = Box<dyn Fn() -> Brep>;

#[test]
fn primitives_and_a_boolean_check_the_same_incrementally() {
    let o = Point3::new(0.0, 0.0, 0.0);
    let makers: Vec<(&str, Maker)> = vec![
        (
            "box",
            Box::new(move || {
                primitives::create_box(&mut Kernel::default(), o, 2.0, 3.0, 4.0).unwrap()
            }),
        ),
        (
            "cylinder",
            Box::new(move || {
                primitives::create_cylinder(&mut Kernel::default(), o, 1.5, 4.0).unwrap()
            }),
        ),
        (
            "cone",
            Box::new(move || {
                primitives::create_cone(&mut Kernel::default(), o, 2.0, 0.5, 3.0).unwrap()
            }),
        ),
        (
            "sphere",
            Box::new(move || primitives::create_sphere(&mut Kernel::default(), o, 2.5).unwrap()),
        ),
        (
            "torus",
            Box::new(move || {
                primitives::create_torus(&mut Kernel::default(), o, 5.0, 1.5).unwrap()
            }),
        ),
        ("box less cylinder", Box::new(holed_block)),
    ];
    for (label, make) in &makers {
        assert!(same(label, make.as_ref(), true), "{label}: not valid");
    }
}

#[test]
fn plates_with_holes_check_the_same_incrementally() {
    for n in [1, 2, 4] {
        assert!(same(&format!("{n} by {n} holes"), &|| plate(n), true));
    }
}

/// A body made after a clean check of another: the box the boolean cut keeps faces of, then
/// the boolean's result, on one kernel; each check gives the full check's lines.
#[test]
fn a_boolean_result_after_its_input_checks_the_same() {
    let o = Point3::new(0.0, 0.0, 0.0);
    let block = || primitives::create_box(&mut Kernel::default(), o, 4.0, 4.0, 2.0).unwrap();
    let mut k = Kernel::default();
    assert_eq!(on(&mut k, &block), full(&block));
    assert_eq!(on(&mut k, &holed_block), full(&holed_block));
    assert_eq!(on(&mut k, &holed_block), full(&holed_block));
}

#[test]
fn a_sphere_join_reuses_face_checks_when_vertex_face_gap_slots_change() {
    let mut builder = Kernel::default();
    let first = primitives::create_sphere(&mut builder, Point3::ZERO, 5.0).unwrap();
    let second = primitives::create_sphere(&mut builder, Point3::new(6.0, 0.0, 0.0), 5.0).unwrap();
    let joined = solidcore::boolean::api_brep::boolean_union(&mut builder, first, second).unwrap();
    let make = || joined.clone_standing_for_self().unwrap();

    let mut k = Kernel::default();
    assert!(on(&mut k, &make).is_empty());

    // Measure the real gap on every use. Normally only one use per vertex and
    // face keeps its gap, since the surface parameters can jump across a seam.
    let with_gaps = || {
        use solidcore::topology::vertexuse::{calc_vertex_face_gap, has_vertex_face_gap};

        let mut b = make();
        for v in b.vertex_list().to_vec() {
            for vu in b.vertex(v).unwrap().vertexuses.clone() {
                if has_vertex_face_gap(&b, vu).unwrap() {
                    let gap = calc_vertex_face_gap(&builder, &mut b, vu, true, false)
                        .unwrap()
                        .unwrap();
                    b.vertexuse_mut(vu).unwrap().vertex_face_gap = gap;
                }
            }
        }
        b
    };
    let full_check = check_brep_full(
        &mut Kernel::default(),
        &mut with_gaps(),
        CheckLevel::Level2,
        ValidityScope::Body,
    )
    .unwrap();
    let checked = check_brep(&mut k, &mut with_gaps(), CheckLevel::Level2).unwrap();
    assert!(full_check.is_valid(), "{:?}", full_check.lines());
    assert!(checked.is_valid(), "{:?}", checked.lines());
    assert_eq!(checked.lines(), full_check.lines());
    assert_eq!(checked.warnings().count(), full_check.warnings().count());
    // Each sphere contributes one connected part of its surface to the union.
    assert_eq!(joined.face_list().len(), 2);
    assert_eq!(k.check_memo.borrow().last_clean()[0], 2);

    let with_excessive_gap = || {
        let mut b = make();
        for vu in b.vertex(b.vertex_list()[0]).unwrap().vertexuses.clone() {
            let gap = &mut b.vertexuse_mut(vu).unwrap().vertex_face_gap;
            gap.vertexuse = Some(vu);
            gap.gap_3d = 1.0;
        }
        b
    };
    let want = full(&with_excessive_gap);
    assert!(!want.is_empty(), "the excessive gap passed");
    assert_eq!(on(&mut k, &with_excessive_gap), want);
    assert_eq!(k.check_memo.borrow().last_clean()[0], 2);
}

#[test]
fn a_sphere_seam_is_checked_again_after_a_vertex_face_gap_changes() {
    use solidcore::topology::vertex;

    let sphere = primitives::create_sphere(&mut Kernel::default(), Point3::ZERO, 5.0).unwrap();
    let face = sphere.face_list()[0];
    let v = sphere.vertex_list()[0];
    let seam_use = vertex::vertexuse_of_face(&sphere, v, Some(face))
        .unwrap()
        .unwrap();
    let make = || sphere.clone_standing_for_self().unwrap();
    let mut k = Kernel::default();
    assert!(on(&mut k, &make).is_empty());

    let unchanged = k.work_counters.vertex_drops();
    assert!(on(&mut k, &make).is_empty());
    let reused = k.work_counters.vertex_drops() - unchanged;
    let changed = || {
        let mut b = make();
        // Stay below the tolerance pass's half-vertex-tolerance limit.
        let length = b.vertex(v).unwrap().tolerance / 4.0;
        let gap = &mut b.vertexuse_mut(seam_use).unwrap().vertex_face_gap;
        gap.vertexuse = Some(seam_use);
        gap.gap_3d = length;
        b
    };
    let before = k.work_counters.vertex_drops();
    assert_eq!(on(&mut k, &changed), full(&changed));
    assert!(
        k.work_counters.vertex_drops() - before > reused,
        "the seam classification was reused after its input gap changed"
    );
}

#[test]
fn a_missing_trim_still_clears_its_stale_vertex_face_gap() {
    use solidcore::topology::edgeuse::p1::{mate, set_uv_trim_curve, UvTrimCurveArg};

    let mut b = plate(1);
    let eu = b.edge(b.edge_list()[0]).unwrap().edgeuses[0];
    let mate = mate(&b, eu).unwrap().unwrap();
    set_uv_trim_curve(&mut b, eu, UvTrimCurveArg::Null, 0.0, true, None).unwrap();
    let make = || b.clone_standing_for_self().unwrap();
    let mut k = Kernel::default();
    assert!(on(&mut k, &make).is_empty());

    let stale = || {
        let mut b = make();
        for eu in [eu, mate] {
            let vu = b.edgeuse(eu).unwrap().vertexuse.unwrap();
            let gap = &mut b.vertexuse_mut(vu).unwrap().vertex_face_gap;
            gap.vertexuse = Some(vu);
            gap.gap_3d = 1.0;
        }
        b
    };
    // Building the missing trim replaces these gaps before the tolerance pass.
    let want = full(&stale);
    assert!(
        want.is_empty(),
        "the trim must clear the stale gaps: {want:?}"
    );
    assert_eq!(on(&mut k, &stale), want);
}

/// Moves vertex `v` of `b` by `dx` along x as a modelling step does (`SetPoint`), which
/// resets the gaps its uses cached; writing the point alone would leave the check reading
/// the gaps measured before the move.
fn move_vertex(b: &mut Brep, v: solidcore::topology::VertexId, dx: f64) {
    use solidcore::error::EntityRef;
    use solidcore::topology::loopuse::notify_ref;
    let mut p = b.vertex(v).unwrap().point;
    p.x += dx;
    let mut records = NotifyRecords::new();
    let mut attributes = AttributeStore::default();
    solidcore::topology::vertex::set_point(
        b,
        v,
        p,
        &mut records,
        &mut attributes,
        None,
        notify_ref(EntityRef::Vertex(v)),
        &|vu| notify_ref(EntityRef::Vertexuse(vu)),
    )
    .unwrap();
}

/// A plate checked clean, then the same plate with one corner moved off its faces: the
/// moved vertex's neighbourhoods have other digests and are tested again, so the check
/// reports what the full check reports. The check may grow a vertex's tolerance to cover
/// a gap below Test #82's limit (`LARGE_SMALL_SIZE_RATIO` times the body's tolerance) and
/// passes such a plate; past twice that limit it refuses it. So the small moves only need
/// the same lines, and the moves of ten times the limit and of 0.5 must be reported.
#[test]
fn a_moved_vertex_is_tested_again_after_its_shape_was_clean() {
    let limit = solidcore::geom::tol::LARGE_SMALL_SIZE_RATIO * plate(2).tolerance();
    let moved = |dx: f64| {
        move || {
            let mut b = plate(2);
            let v = b.vertex_list()[0];
            move_vertex(&mut b, v, dx);
            b
        }
    };
    let mut k = Kernel::default();
    assert!(on(&mut k, &|| plate(2)).is_empty());
    for (dx, reported) in [
        (2e-4, false),
        (1e-3, false),
        (10.0 * limit, true),
        (0.5, true),
    ] {
        let make = moved(dx);
        let want = full(&make);
        if reported {
            assert!(!want.is_empty(), "moved {dx}: valid");
        }
        assert_eq!(on(&mut k, &make), want, "moved {dx}");
    }
}

/// A plate checked clean, then the same plate whose vertex uses cached a gap no
/// measurement gives: the check reads a cached gap instead of measuring, so the full check
/// reports it, and the incremental check must test those vertices again, not skip them as
/// the clean shape they look like.
#[test]
fn a_vertex_with_another_cached_gap_is_tested_again() {
    let stale = || {
        let mut b = plate(2);
        let v = b.vertex_list()[0];
        for vu in b.vertex(v).unwrap().vertexuses.clone() {
            let u = b.vertexuse_mut(vu).unwrap();
            u.vertex_face_gap.vertexuse = Some(vu);
            u.vertex_face_gap.gap_3d = 1.0;
        }
        b
    };
    let mut k = Kernel::default();
    assert!(on(&mut k, &|| plate(2)).is_empty());
    let want = full(&stale);
    assert!(!want.is_empty(), "a cached gap of 1 passed");
    assert_eq!(on(&mut k, &stale), want);
}

/// A plate with a corner moved 3e-4 is valid at the default body tolerance (the check may
/// grow the vertex's tolerance up to Test #82's limit, `LARGE_SMALL_SIZE_RATIO` times the
/// body's tolerance, 0.01) and checked clean. The same plate with a body tolerance of 1e-7
/// has a limit of 1e-4, which the move passes: the body tolerance is read by the vertex
/// tests, so the incremental check must not skip them as the clean plate it looks like.
#[test]
fn another_body_tolerance_is_tested_again() {
    let moved = |tolerance: Option<f64>| {
        move || {
            let mut b = plate(2);
            let v = b.vertex_list()[0];
            move_vertex(&mut b, v, 3e-4);
            if let Some(t) = tolerance {
                b.set_tolerance(t);
            }
            b
        }
    };
    let mut k = Kernel::default();
    assert!(full(&moved(None)).is_empty(), "the moved plate is valid");
    assert!(on(&mut k, &moved(None)).is_empty());
    let tight = moved(Some(1e-7));
    let want = full(&tight);
    assert!(!want.is_empty(), "the tight plate is valid");
    assert_eq!(on(&mut k, &tight), want);
}

/// A plate checked clean, then the same plate with one hole moved: both checks give the
/// same lines, and the vertices whose tests read nothing the move changed (round the other
/// holes and at the outer corners) stay clean, though they sit on the faces the moved hole
/// is cut into.
#[test]
fn moving_one_hole_leaves_the_other_vertices_clean() {
    let mut k = Kernel::default();
    assert!(on(&mut k, &|| plate(2)).is_empty());
    let moved = || plate_with_first_hole_moved(2, 1.0);
    let want = full(&moved);
    assert!(want.is_empty(), "the moved plate is valid: {want:?}");
    assert_eq!(on(&mut k, &moved), want);
    let [_, _, vertices] = k.check_memo.borrow().last_clean();
    assert!(vertices > 0, "no vertex was clean");
}

/// A plate checked clean, then the same plate with one hole moved: the edges whose tests read
/// nothing the move changed (the other holes' rims and seams and the outer edges) stay clean,
/// though the top and bottom faces they run along have a moved loop. An edge's tests read of
/// each of its faces only the surface, tolerance and domain, and the edge use's own trim.
#[test]
fn moving_one_hole_leaves_the_other_edges_clean() {
    let mut k = Kernel::default();
    assert!(on(&mut k, &|| plate(2)).is_empty());
    let moved = || plate_with_first_hole_moved(2, 1.0);
    assert!(on(&mut k, &moved).is_empty());
    let [_, edges, _] = k.check_memo.borrow().last_clean();
    // the moved hole's edges: its two rims and its seam, every vertex 3 from its new centre
    let b = moved();
    let at_moved_hole = |e: solidcore::topology::EdgeId| {
        b.edge(e).unwrap().vertices.iter().all(|&v| {
            let p = b.vertex(v).unwrap().point;
            let (dx, dy) = (p.x - 11.0, p.y - 10.0);
            (dx * dx + dy * dy - 9.0).abs() < 1e-6
        })
    };
    let others = b.edge_list().iter().filter(|&&e| !at_moved_hole(e)).count();
    assert_eq!(b.edge_list().len() - others, 3, "the moved hole's edges");
    assert_eq!(edges, others, "edges clean after the move");
}

/// Two kernels sharing their memos (`Kernel::share_memos`), as an application's pools of
/// kernels do when an operation runs on one kernel and the check of its result on another: a
/// plate checked clean on the first leaves its neighbourhoods clean for the second, whose
/// check of the same plate skips what the first kernel's own second check skips, and gives
/// the full check's lines. A kernel that shares
/// nothing finds nothing clean. The plate with a corner moved and a body tolerance of 1e-7
/// ([`another_body_tolerance_is_tested_again`]) is then tested again on the second kernel and
/// refused there as in full, though the first found the plate it looks like clean.
#[test]
fn a_kernel_sharing_memos_skips_what_another_found_clean_and_reports_the_same() {
    let make = || plate(2);
    let want = full(&make);
    assert!(want.is_empty(), "the plate is valid: {want:?}");
    let mut first = Kernel::default();
    let mut second = Kernel::default();
    second.share_memos(&first.shared_memos());
    assert_eq!(on(&mut first, &make), want, "the first kernel");
    assert_eq!(on(&mut second, &make), want, "the second kernel");
    let shared = second.check_memo.borrow().last_clean();
    assert_eq!(on(&mut first, &make), want, "the first kernel again");
    let again = first.check_memo.borrow().last_clean();
    assert_eq!(
        shared, again,
        "the second kernel skips what the first skips checking the plate again"
    );
    assert!(
        shared.iter().all(|&n| n > 0),
        "nothing was clean: {shared:?}"
    );
    let mut alone = Kernel::default();
    assert_eq!(on(&mut alone, &make), want, "a kernel of its own");
    assert_eq!(alone.check_memo.borrow().last_clean(), [0, 0, 0]);
    let tight = || {
        let mut b = plate(2);
        let v = b.vertex_list()[0];
        move_vertex(&mut b, v, 3e-4);
        b.set_tolerance(1e-7);
        b
    };
    let refused = full(&tight);
    assert!(!refused.is_empty(), "the tight plate fails the full check");
    assert_eq!(
        on(&mut second, &tight),
        refused,
        "the tight plate on the second kernel"
    );
}

/// A square tooth screw-swept two turns about z, as a modelled thread's or a coil's wall is
/// made: its walls keep their sweep definition beside their nets.
fn coil() -> Brep {
    let rz = [(4.0, 0.0), (4.4, 0.0), (4.4, 0.4), (4.0, 0.4)];
    let profile: Vec<Curve> = (0..4)
        .map(|i| {
            let ((ar, az), (br, bz)) = (rz[i], rz[(i + 1) % 4]);
            Curve::from(
                create_line_segment(Point3::new(ar, 0.0, az), Point3::new(br, 0.0, bz)).unwrap(),
            )
        })
        .collect();
    let mut k = Kernel::default();
    let origin = Point3::new(0.0, 0.0, 0.0);
    screw_sweep(
        &mut k,
        &profile,
        origin,
        Vec3::new(0.0, 0.0, 1.0),
        1.0,
        2.0,
        1e-4,
    )
    .unwrap()
}

/// A screw-swept body checked clean, then the same body again: every face, edge and vertex is
/// clean the second time, its swept walls too, and the check says what the full check says.
/// A wall's surface keeps its sweep definition, which had no content digest, so the walls and
/// everything beside them were tested in full after every operation on a threaded body
/// (#11615: each later hole 40 times slower on a plate with four modelled threads).
#[test]
fn a_screw_swept_wall_checked_clean_is_skipped_the_next_time() {
    let b = coil();
    let swept = b
        .face_list()
        .iter()
        .filter(|&&f| {
            solidcore::topology::face::p2::surface(&b, f)
                .unwrap()
                .is_some_and(|s| s.procedural_sweep().is_some())
        })
        .count();
    assert!(swept > 0, "the coil has walls with a sweep definition");
    let want = full(&coil);
    assert!(want.is_empty(), "the coil is valid: {want:?}");
    let mut k = Kernel::default();
    assert_eq!(on(&mut k, &coil), want, "first check");
    assert_eq!(on(&mut k, &coil), want, "second check");
    let clean = k.check_memo.borrow().last_clean();
    let all = [
        b.face_list().len(),
        b.edge_list().len(),
        b.vertex_list().len(),
    ];
    assert_eq!(
        clean, all,
        "faces, edges and vertices clean the second time"
    );
}

/// The check lines at `level` of a fresh body from `make`: in full (memo off) when `k` is
/// `None`, else on `k` with its memo.
fn at(k: Option<&mut Kernel>, make: &dyn Fn() -> Brep, level: CheckLevel) -> Vec<String> {
    let mut b = make();
    let out = match k {
        Some(k) => check_brep(k, &mut b, level),
        None => check_brep_full(&mut Kernel::default(), &mut b, level, ValidityScope::Body),
    };
    match out {
        Ok(check) => check.lines(),
        Err(e) => vec![format!("error: {e}")],
    }
}

/// A level-2 check that passes leaves the body clean for a level-0 check (every level-0 test
/// runs at level 2 with the same predicate), which then reports what the full level-0 check
/// reports and skips every face, edge and vertex; a level-0 pass leaves nothing clean for
/// level 2, whose tests are more.
#[test]
fn a_level_2_pass_is_clean_at_level_0_and_not_the_other_way() {
    let make = || plate(3);
    let b = make();
    let all = [
        b.face_list().len(),
        b.edge_list().len(),
        b.vertex_list().len(),
    ];
    let want0 = at(None, &make, CheckLevel::Level0);
    let want2 = at(None, &make, CheckLevel::Level2);
    assert!(want2.is_empty(), "the plate is valid: {want2:?}");
    let mut k = Kernel::default();
    assert_eq!(at(Some(&mut k), &make, CheckLevel::Level2), want2);
    assert_eq!(at(Some(&mut k), &make, CheckLevel::Level0), want0);
    assert_eq!(
        k.check_memo.borrow().last_clean(),
        all,
        "level 0 after level 2"
    );

    let mut k = Kernel::default();
    assert_eq!(at(Some(&mut k), &make, CheckLevel::Level0), want0);
    assert_eq!(at(Some(&mut k), &make, CheckLevel::Level2), want2);
    assert_eq!(
        k.check_memo.borrow().last_clean(),
        [0, 0, 0],
        "level 2 after level 0"
    );
}

/// Every vendored body checked at level 2 and then at level 0 on one kernel reports at level 0
/// what the full level-0 check reports.
#[test]
fn every_vendored_body_checks_the_same_at_level_0_after_level_2() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut read = 0;
    for dir in [root.join("tests/data"), root.join("../../fixtures")] {
        for path in smb_files(&dir) {
            let bytes = std::fs::read(&path).unwrap();
            if read_smb(bytes.clone()).is_none() {
                continue;
            }
            read += 1;
            let make = || read_smb(bytes.clone()).unwrap();
            let want = at(None, &make, CheckLevel::Level0);
            let mut k = Kernel::default();
            let _ = at(Some(&mut k), &make, CheckLevel::Level2);
            assert_eq!(
                at(Some(&mut k), &make, CheckLevel::Level0),
                want,
                "{}",
                path.display()
            );
        }
    }
    assert!(read >= 20, "only {read} bodies read");
}

#[test]
fn every_vendored_body_checks_the_same_incrementally() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut read = 0;
    let mut valid = 0;
    for dir in [root.join("tests/data"), root.join("../../fixtures")] {
        for path in smb_files(&dir) {
            let bytes = std::fs::read(&path).unwrap();
            if read_smb(bytes.clone()).is_none() {
                continue;
            }
            read += 1;
            let make = || read_smb(bytes.clone()).unwrap();
            // (a body may hold geometry with no digest, an offset surface or a blend's
            // definition, and so leave nothing clean)
            valid += usize::from(same(&path.display().to_string(), &make, false));
        }
    }
    assert!(read >= 20, "only {read} bodies read");
    assert!(valid >= 5, "only {valid} of {read} bodies valid");
}

/// A kernel with the memo off.
fn memo_off() -> Kernel {
    Kernel {
        memoize_curve_caches: false,
        ..Kernel::default()
    }
}

/// Every vertex's and edge's tolerance of `b`, in list order, bit for bit.
fn tolerances(b: &Brep) -> (Vec<u64>, Vec<u64>) {
    let v = b
        .vertex_list()
        .iter()
        .map(|&v| b.vertex(v).unwrap().tolerance.to_bits())
        .collect();
    let e = b
        .edge_list()
        .iter()
        .map(|&e| {
            solidcore::topology::edge::tolerance(b, e)
                .unwrap()
                .to_bits()
        })
        .collect();
    (v, e)
}

/// A boolean result's tolerance update ([`update_tolerances_after_boolean`]) of a fresh body
/// from `make`: with the memo off, the tolerances it leaves; on `k`, the same tolerances.
fn update_same(label: &str, make: &dyn Fn() -> Brep, k: &mut Kernel) {
    let mut off = memo_off();
    let mut want = make();
    update_tolerances_after_boolean(&mut off, &mut want).unwrap();
    let mut got = make();
    update_tolerances_after_boolean(k, &mut got).unwrap();
    assert_eq!(tolerances(&got), tolerances(&want), "{label}");
}

/// The tolerance update after a boolean, run twice on one kernel on fresh builds of a body:
/// the second skips the edge use pairs the first found clean, and both leave every tolerance as the
/// update with the memo off does. The primitives, a boolean result, plates and every
/// vendored body.
#[test]
fn the_tolerance_update_skips_clean_faces_and_grows_the_same() {
    let mut k = Kernel::default();
    update_same("box less cylinder", &holed_block, &mut k);
    update_same("box less cylinder again", &holed_block, &mut k);
    for n in [1, 2, 4] {
        update_same(&format!("{n} by {n} holes"), &|| plate(n), &mut k);
        update_same(&format!("{n} by {n} holes again"), &|| plate(n), &mut k);
    }
    assert!(
        k.check_memo.borrow().update_skips() > 0,
        "no pair was skipped"
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for dir in [root.join("tests/data"), root.join("../../fixtures")] {
        for path in smb_files(&dir) {
            let bytes = std::fs::read(&path).unwrap();
            if read_smb(bytes.clone()).is_none() {
                continue;
            }
            let make = || read_smb(bytes.clone()).unwrap();
            let mut k = Kernel::default();
            let label = path.display().to_string();
            // a body the update cannot run on is refused the same way with the memo on
            let mut off = memo_off();
            let mut b = make();
            if update_tolerances_after_boolean(&mut off, &mut b).is_err() {
                assert!(
                    update_tolerances_after_boolean(&mut k, &mut make()).is_err(),
                    "{label}"
                );
                continue;
            }
            update_same(&label, &make, &mut k);
            update_same(&label, &make, &mut k);
        }
    }
}

/// A kernel whose memo is on or off (`memoize`), with the prewarm of the gap samples beside the
/// tolerance walk allowed or not (`prewarm`): a cancel token that counts its polls keeps all
/// work on the calling thread.
fn kernel_for_prewarm(memoize: bool, prewarm: bool) -> Kernel {
    let mut k = Kernel {
        memoize_curve_caches: memoize,
        ..Kernel::default()
    };
    if !prewarm {
        k.set_cancel_token(solidcore::kernel::CancelToken::after_polls(u64::MAX));
    }
    k
}

/// The tolerance update of the coil with the memo off takes each edge/face gap sample once,
/// with its prewarm allowed or not: a sample the prewarm took would not be kept, so the walk
/// would take it again, and the prewarm takes none (review F10).
#[test]
fn an_update_with_the_memo_off_takes_each_gap_sample_once_with_or_without_the_prewarm() {
    let faces = coil().face_list().len();
    assert!(
        faces >= 8,
        "the coil reaches the prewarm's face count: {faces}"
    );
    let samples = |prewarm: bool| {
        let mut k = kernel_for_prewarm(false, prewarm);
        let mut b = coil();
        k.work_counters.reset();
        update_tolerances_after_boolean(&mut k, &mut b).unwrap();
        (k.work_counters.edge_face_gap_samples(), tolerances(&b))
    };
    let off = samples(false);
    assert!(off.0 > 0, "the walk took no gap sample");
    assert_eq!(samples(true), off);
}

/// The tolerance update of a screw-swept body, run twice on one kernel with the memo on (each
/// time on a fresh build): the second skips the edge use pairs the first found clean, the same
/// number with the prewarm beside the walk allowed or not. The prewarm's scan reads the clean
/// pairs without counting them, so a skip is counted once, by the walk (review F12).
#[test]
fn a_repeated_screw_wall_update_skips_the_same_pairs_with_or_without_the_prewarm() {
    let faces = coil().face_list().len();
    assert!(
        faces >= 8,
        "the coil reaches the prewarm's face count: {faces}"
    );
    let skips = |prewarm: bool| {
        let mut k = kernel_for_prewarm(true, prewarm);
        update_tolerances_after_boolean(&mut k, &mut coil()).unwrap();
        let first = k.check_memo.borrow().update_skips();
        let mut again = coil();
        update_tolerances_after_boolean(&mut k, &mut again).unwrap();
        let second = k.check_memo.borrow().update_skips() - first;
        (first, second, tolerances(&again))
    };
    let off = skips(false);
    assert!(off.1 > 0, "the second update skipped no pair");
    assert_eq!(skips(true), off);
}

/// A plate whose update found it clean, then the same plate with a vertex use caching a
/// vertex/face gap of 1, which the update reads as it is and grows the vertex for: the memo
/// must not skip that vertex's pairs as the clean ones they look like, so the vertex grows as with the
/// memo off.
#[test]
fn the_tolerance_update_grows_a_vertex_whose_cached_gap_is_wide() {
    let stale = || {
        let mut b = plate(2);
        let v = b.vertex_list()[0];
        for vu in b.vertex(v).unwrap().vertexuses.clone() {
            let u = b.vertexuse_mut(vu).unwrap();
            u.vertex_face_gap.vertexuse = Some(vu);
            u.vertex_face_gap.gap_3d = 1e-3;
        }
        b
    };
    let mut k = Kernel::default();
    update_same("plate", &|| plate(2), &mut k);
    let mut off = memo_off();
    let mut want = stale();
    let before = tolerances(&want);
    update_tolerances_after_boolean(&mut off, &mut want).unwrap();
    assert_ne!(
        tolerances(&want),
        before,
        "the wide cached gap grew nothing"
    );
    update_same("stale plate", &stale, &mut k);
}

/// Everything `b` holds, as its `Debug` text prints it (every `f64` so that it reads back to
/// the same bits): its entities, their tolerances, trims and UV points and the gaps cached on
/// their uses.
fn whole(b: &Brep) -> String {
    without_cache_slots(&format!("{b:?}"))
}

/// `text` without the trim caches its surfaces' cache slots hold (`cache_slot: CacheSlot(..)`):
/// a surface's cache is built from the surface and its face as they stand, whoever builds it.
fn without_cache_slots(text: &str) -> String {
    const SLOT: &str = "cache_slot: CacheSlot(";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(SLOT) {
        out.push_str(&rest[..at + SLOT.len()]);
        let mut depth = 1;
        let mut end = rest.len();
        for (i, c) in rest[at + SLOT.len()..].char_indices() {
            match c {
                '(' | '{' | '[' => depth += 1,
                ')' | '}' | ']' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                end = at + SLOT.len() + i;
                break;
            }
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// A check that skips what an earlier check found clean leaves its body bit for bit as a
/// check that runs every test leaves it: tolerances, trims, UV points and cached gaps alike.
/// A check of a body whose trims are present runs on the body itself and fills what it
/// measures; a later check that skipped those tests and left its body otherwise made every
/// operation after it depend on whether, and when, another check had met the same
/// neighbourhood (a design's checks run beside its evaluation and share one memo, so the same
/// design came out with other last bits from one run to the next). The primitives, a boolean
/// result, plates with holes and every vendored body.
#[test]
fn a_check_that_skips_leaves_its_body_as_a_check_that_runs_every_test() {
    let o = Point3::new(0.0, 0.0, 0.0);
    let mut makers: Vec<(String, Maker)> = vec![
        (
            "box".into(),
            Box::new(move || {
                primitives::create_box(&mut Kernel::default(), o, 2.0, 3.0, 4.0).unwrap()
            }),
        ),
        (
            "cylinder".into(),
            Box::new(move || {
                primitives::create_cylinder(&mut Kernel::default(), o, 1.5, 4.0).unwrap()
            }),
        ),
        (
            "sphere".into(),
            Box::new(move || primitives::create_sphere(&mut Kernel::default(), o, 2.5).unwrap()),
        ),
        (
            "torus".into(),
            Box::new(move || {
                primitives::create_torus(&mut Kernel::default(), o, 5.0, 1.5).unwrap()
            }),
        ),
        ("box less cylinder".into(), Box::new(holed_block)),
        ("2 by 2 holes".into(), Box::new(|| plate(2))),
    ];
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for dir in [root.join("tests/data"), root.join("../../fixtures")] {
        for path in smb_files(&dir) {
            let bytes = std::fs::read(&path).unwrap();
            if read_smb(bytes.clone()).is_some() {
                makers.push((
                    path.display().to_string(),
                    Box::new(move || read_smb(bytes.clone()).unwrap()),
                ));
            }
        }
    }
    let mut skipped = 0;
    for (label, make) in &makers {
        // every test run: a kernel whose memo has met nothing
        let mut ran = make();
        let ran_lines =
            check_brep(&mut Kernel::default(), &mut ran, CheckLevel::Level2).map(|c| c.lines());
        // the same body after a check of another build of it filled the memo
        let mut k = Kernel::default();
        let _ = check_brep(&mut k, &mut make(), CheckLevel::Level2);
        let mut skipping = make();
        let skipping_lines =
            check_brep(&mut k, &mut skipping, CheckLevel::Level2).map(|c| c.lines());
        skipped += usize::from(k.check_memo.borrow().last_clean().iter().any(|&n| n > 0));
        assert_eq!(
            skipping_lines.is_ok(),
            ran_lines.is_ok(),
            "{label}: one check failed"
        );
        assert!(
            whole(&skipping) == whole(&ran),
            "{label}: the check that skipped left its body otherwise"
        );
    }
    assert!(skipped >= 5, "only {skipped} checks skipped anything");
}

/// `make`'s body with editing turned on or off.
fn editing(make: &dyn Fn() -> Brep, on: bool) -> impl Fn() -> Brep + '_ {
    move || {
        let mut b = make();
        b.set_editing_enabled(on);
        b
    }
}

/// The check reads nothing of whether editing is enabled: every body here, primitives,
/// plates, a boolean result and every vendored `.smb`, valid or not, gives the same lines in
/// the full check (memo off) with editing on as with it off. This is what lets the memo keep
/// a pass across the flag (`check_memo::body_salt`).
#[test]
fn every_body_checks_the_same_in_full_with_editing_on_and_off() {
    let o = Point3::new(0.0, 0.0, 0.0);
    let mut makers: Vec<(String, Maker)> = vec![
        (
            "box".into(),
            Box::new(move || {
                primitives::create_box(&mut Kernel::default(), o, 2.0, 3.0, 4.0).unwrap()
            }),
        ),
        (
            "torus".into(),
            Box::new(move || {
                primitives::create_torus(&mut Kernel::default(), o, 5.0, 1.5).unwrap()
            }),
        ),
        ("box less cylinder".into(), Box::new(holed_block)),
        ("2 by 2 holes".into(), Box::new(|| plate(2))),
        (
            "moved hole, tight tolerance".into(),
            Box::new(|| {
                let mut b = plate_with_first_hole_moved(2, 3e-4);
                b.set_tolerance(1e-7);
                b
            }),
        ),
    ];
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for dir in [root.join("tests/data"), root.join("../../fixtures")] {
        for path in smb_files(&dir) {
            let bytes = std::fs::read(&path).unwrap();
            if read_smb(bytes.clone()).is_some() {
                makers.push((
                    path.display().to_string(),
                    Box::new(move || read_smb(bytes.clone()).unwrap()),
                ));
            }
        }
    }
    assert!(makers.len() >= 25, "only {} bodies", makers.len());
    for (label, make) in &makers {
        let off = full(&editing(make.as_ref(), false));
        let on = full(&editing(make.as_ref(), true));
        assert_eq!(on, off, "{label}");
    }
}

/// A body checked clean with editing on is clean with editing off, and the other way round:
/// the second check skips every face, edge and vertex and gives the full check's lines (a
/// removal checks its result with editing on, and the blend after it checks the same body
/// with editing off).
#[test]
fn a_body_clean_with_editing_on_is_clean_with_it_off_and_back() {
    for first in [true, false] {
        let make = || plate(2);
        let want = full(&make);
        assert!(want.is_empty(), "the plate is valid: {want:?}");
        let mut k = Kernel::default();
        assert_eq!(on(&mut k, &editing(&make, first)), want, "first check");
        assert_eq!(on(&mut k, &editing(&make, !first)), want, "second check");
        let b = make();
        let all = [
            b.face_list().len(),
            b.edge_list().len(),
            b.vertex_list().len(),
        ];
        assert_eq!(
            k.check_memo.borrow().last_clean(),
            all,
            "editing {first} then {}: everything clean the second time",
            !first
        );
    }
}
