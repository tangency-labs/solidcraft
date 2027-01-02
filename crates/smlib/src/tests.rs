use super::*;
use cad_geom::det::DetMath;

/// A chamfer refused for room is told about its offset, not a fillet's rolling ball (#12128);
/// a round keeps the ball's words.
#[test]
fn a_chamfer_refused_for_room_is_worded_as_a_chamfer() {
    let at = Some([204.518, -3.018, 13.2]);
    for kind in [FitKind::Distance, FitKind::Scale] {
        for why in
            [RoomReason::BallDoesNotFit, RoomReason::BallsFold, RoomReason::OffsetCollapses, RoomReason::FaceConsumed, RoomReason::RailLeavesFace]
        {
            let text = Error::TooLarge { size: 2.5, kind, at, face: None, why: Some(why), builds: false, below: None }.to_string();
            assert!(!text.contains("ball") && !text.contains("roll"), "{kind:?} {why:?}: {text}");
            assert!(text.contains("chamfer") || text.contains("offset"), "{kind:?} {why:?}: {text}");
        }
    }
    let round =
        Error::TooLarge { size: 2.5, kind: FitKind::Radius, at, face: None, why: Some(RoomReason::BallDoesNotFit), builds: false, below: None }
            .to_string();
    assert!(round.contains("the rolling ball does not fit a face it rolls on"), "{round}");
}

/// A limiting face survives the adapter separately from the edge it constrains.
#[test]
fn a_sized_blend_refusal_names_the_limiting_face() {
    let e = Error::TooLarge {
        size: 0.2995,
        kind: FitKind::Distance,
        at: Some([5.0, 0.0, 10.0]),
        face: Some([5.0, 0.5, 10.0]),
        why: Some(RoomReason::BandsOverlap),
        builds: false,
        below: None,
    };
    let text = e.to_string();
    assert!(text.contains("the edge at (5.000, 0.000, 10.000)"), "{text}");
    assert!(text.contains("limited by the face containing (5.000, 0.500, 10.000)"), "{text}");
    assert!(text.contains("the largest distance that fits is 0.2995"), "{text}");
}

#[test]
fn box_end_to_end() {
    let b = Brep::make_box([1.0, 2.0, 3.0], [10.0, 20.0, 30.0]).unwrap();
    assert!((b.volume(1e-7).unwrap() - 6000.0).abs() < 1e-6);
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
    let c = b.try_clone().unwrap();
    drop(b);
    assert!((c.volume(1e-7).unwrap() - 6000.0).abs() < 1e-6);
}

#[test]
fn bad_arguments_are_errors() {
    assert_eq!(Brep::make_box([0.0; 3], [1.0, -1.0, 1.0]).unwrap_err(), Error::Argument);
    assert_eq!(Brep::make_box([f64::NAN, 0.0, 0.0], [1.0; 3]).unwrap_err(), Error::Argument);
    for size in [[1.0, -1.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, f64::NAN]] {
        assert_eq!(core::make_box([0.0; 3], size).err(), Some(Error::Argument), "{size:?}");
    }
    let b = Brep::make_box([0.0; 3], [1.0; 3]).unwrap();
    assert_eq!(b.volume(f64::INFINITY).unwrap_err(), Error::Argument);
}

/// `.smb` files on solidcore, in both forms and with a curved body, and a missing or corrupt file
/// is an error, not a panic.
#[test]
fn solidcore_reads_back_the_files_it_writes() {
    use std::f64::consts::PI;
    let dir = std::env::temp_dir().join(format!("solidcraft-smlib-core-file-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cylinder = core::make_cylinder([1.0, 2.0, 3.0], 2.0, 5.0).map(Brep::made_core).unwrap();
    for ascii in [false, true] {
        let path = dir.join(format!("cylinder-{ascii}.smb"));
        core::file::write(cylinder.core(), &path, ascii).unwrap();
        let back = core::file::read(&path, ascii).map(Brep::made_core).unwrap();
        let v = core::volume(back.core(), 1e-7).unwrap();
        assert!((v - PI * 4.0 * 5.0).abs() < 1e-5, "ascii {ascii}: {v}");
        assert_eq!(core::counts(back.core()).unwrap(), core::counts(cylinder.core()).unwrap(), "ascii {ascii}");
    }
    let body = cylinder.core();
    assert!(core::file::write(body, &dir.join("missing/x.smb"), false).is_err());
    assert!(core::file::read(&dir.join("missing.smb"), false).is_err());
    let junk = dir.join("junk.smb");
    std::fs::write(&junk, b"not a B-rep file").unwrap();
    assert!(core::file::read(&junk, false).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// ASCII that is no B-rep file is refused like binary. It comes back as an empty body today:
/// default-solidcore/bugs/ascii-junk-reads-as-empty.md.
#[test]
#[ignore = "solidcore: an ASCII file of junk reads as an empty B-rep instead of an error"]
fn solidcore_refuses_an_ascii_file_of_junk() {
    let dir = std::env::temp_dir().join(format!("solidcraft-smlib-core-junk-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let junk = dir.join("junk.smb");
    std::fs::write(&junk, b"not a B-rep file").unwrap();
    let r = core::file::read(&junk, true);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(r.is_err());
}

#[test]
fn calls_from_many_threads_are_serialised() {
    let handles: Vec<_> = (0..8)
        .map(|i| {
            std::thread::spawn(move || {
                let s = 1.0 + i as f64;
                let b = Brep::make_box([0.0; 3], [s; 3]).unwrap();
                (b.volume(1e-7).unwrap() - s * s * s).abs() < 1e-9 * s * s * s
            })
        })
        .collect();
    assert!(handles.into_iter().all(|h| h.join().unwrap()));
}

/// The dump folder is process-wide: the tests that set it take turns.
static DUMP_DIR_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `current_call` may return no snapshot while another test changes its process-wide registry.
/// Tests that require a snapshot run alone, with only the worker calls they control.
fn in_own_process(test: &str, f: impl FnOnce()) {
    const CHILD: &str = "SOLIDCRAFT_SMLIB_TEST_CHILD";
    if std::env::var(CHILD).as_deref() == Ok(test) {
        f();
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(CHILD, test)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{test}: {}\n{stdout}\n{stderr}", output.status);
    assert!(stdout.contains("test result: ok. 1 passed; 0 failed;"), "child must execute the selected test: {stdout}");
}

/// Entry points that ask no kernel, so have nothing to say here.
const NO_KERNEL: &[&str] = &[
    "of_body",
    "inertia_tensor",
    "is_valid",
    "is_stopped",
    "failed_tests",
    "native",
    "arrays_keeping_splines",
    "from_arrays",
    "from_record_keeping_splines",
    "to_native_report",
    "to_native_ordered",
    "to_native_ordered_report",
    "blends",
    "word",
    "words",
    "in_call",
    "hold_a_kernel",
    "start",
    "write_kernel_profiles",
    // a thread's blend overflow (#30466): a setting the next blend reads, no kernel call
    "overflow_scope",
    "overflow",
    // a thread's paired rounds on a step's riser: a setting the next blend reads, no kernel call
    "paired_riser_scope",
    "paired_riser",
    // a thread's chamfer corner type: a setting the next chamfer reads, no kernel call
    "chamfer_corner_scope",
    "chamfer_corner",
    // whether a blend since the scope kept edges: a thread-local count, no kernel call
    "kept_edges",
    // whether a blend since the scope left a ride on an edge out: the same, no kernel call
    "left_a_ride",
    // whether a chamfer since the scope cut past an edge it was to keep: a count too
    "cut_past",
    // whether a round since the scope rolled past an edge it was to keep: a count too
    "on_worker",
    "rolled_past",
    // the body told checked for the next blend of it (its stamp read under its lock), no kernel call
    "with_input_checked",
    // how far a taper reached before its walls closed, from the profile: arithmetic, no kernel call
    "from_profile",
    // what an error already in hand stands for, no kernel call
    "is_generic_kernel_failure",
    "is_axis_inside_face",
    "is_failed_operation",
    "is_no_solid",
];

const ANSWERING: &[&str] = &[
    "set_dump_dir",
    "current_call",
    "crash_test",
    "make_box",
    "read",
    "write",
    "try_clone",
    "transformed",
    "turned_ball",
    "volume",
    "counts",
    "boolean",
    "boolean_tagged",
    "boolean_tagged_owned",
    "union_all",
    "union_all_tagged",
    "boolean2d",
    "imprint",
    "imprint_edges",
    "solid_count",
    "fillet",
    "chamfer",
    "blend",
    "blend_dropping",
    "blend_dropping_turns",
    "blend_dropping_turns_edges",
    "blend_dropping_edges",
    "blend_dropping_edges_into_square_walls",
    "blend_dropping_into_square_walls",
    "blend_setback",
    "blend_setback_edges",
    "blend_setback_open",
    "blend_setback_open_edges",
    "fillet_variable",
    "fillet_variable_edge",
    "fillet_variable_chain",
    "fillet_variable_chain_edges",
    "fillet_variable_chains",
    "fillet_variable_chains_edges",
    "fillet_measured_chain",
    "fillet_measured_chain_edges",
    "hold_line_radii",
    "hold_line_radii_edges",
    "chamfer_sides",
    "chamfer_sides_edges",
    "chamfer_sides_firsts",
    "chamfer_sides_firsts_edges",
    "chamfer_end",
    "fillet_two_distances",
    "shell",
    "shell_faces",
    "shell_faces_noted",
    "curved_wall_at_four_face_corner",
    "rest_of_flat_ends",
    "rounds_left_on_edges",
    "offset_faces_by_index",
    "offset_faces",
    "transform_face",
    "thicken",
    "thicken_lifting_exactly",
    "thicken_closed",
    "thicken_by_joints",
    "thicken_with",
    "faces_touch_at_edge_end",
    "has_rim_joints",
    "offset_solid",
    "merge_faces",
    "merge_faces_keeping_edges",
    "draft",
    "draft_faces",
    "split_faces",
    "split_body",
    "split_body_by_sheet",
    "trim_sheet",
    "trim_sheet_by_solid",
    "split_sheet",
    "untrim_face",
    "extend_sheet",
    "extend_sheet_measured",
    "extend_sheet_keeping_splits",
    "extend_flat_sheet",
    "extend_pick",
    "extend_distances_at_corners",
    "extend_room_to_a_turn",
    "face_points",
    "face_point",
    "trim_by_dropped_curves",
    "trim_faces_by_curves",
    "stitch",
    "stitch_sheets",
    "stitch_at_requested_tolerance",
    "stitch_sheets_at_requested_tolerance",
    "stitch_uncovered",
    "stitch_imported",
    "sheet_from_net",
    "offset_sheet",
    "offset_sheet_joined",
    "turns_sharply",
    "classify_point",
    "classify_points",
    "refuting_point",
    "right_at_every_point",
    "has_sunk_cylinder",
    "mass_properties",
    "clearly_encloses_volume",
    "bounds",
    "edge_face_distance",
    "curve_face_gap_bound",
    "curve_face_side_gap_bound",
    "area",
    "is_manifold_solid",
    "tagged",
    "history",
    "check",
    "check_local",
    "face_flat_corners",
    "has_trim_pole_at_middle",
    "check_owned",
    "check_owned_stitched",
    "check_stitched",
    "make_cylinder",
    "make_sphere",
    "make_cone",
    "make_torus",
    "arrays",
    "to_native",
    "to_native_prepared",
    "planar_faces",
    "extrude",
    "revolve",
    "revolve_joining_arcs",
    "sweep",
    "sweep_placed",
    "project_curves",
    "drop_path",
    "project_curves_with_turns",
    "project_curves_past_face",
    "face_section",
    "loft",
    "loft_with",
    "sweep_stations",
    "loft_to_point",
    "loft_to_point_tangent",
    "loft_to_point_through",
    "screw_sweep",
    "screw_sweep_faces",
    "screw_section_holds_axis",
    "screw_sweep_radial",
    "screw_sweep_with_options",
];

/// solidcore-ops' session runs with this crate's fix set once the crate has started: every fix
/// this crate's kernels run with, and no other. (Before, it ran with every fix off.)
#[test]
fn starting_names_this_crates_fixes_to_solidcore_ops() {
    crate::start();
    assert_eq!(solidcore_ops::session::fixes(), crate::trace::fixes());
    assert!(!crate::trace::fixes().is_empty());
}

/// This crate's first kernel call starts it: an application that never called [`crate::start`]
/// has solidcore-ops on the same fixes by the time a body exists.
#[test]
fn a_kernel_call_names_the_fixes_to_solidcore_ops() {
    let made = crate::Brep::make_box([0.0; 3], [1.0; 3]);
    assert!(made.is_ok());
    assert_eq!(solidcore_ops::session::fixes(), crate::trace::fixes());
}

/// Every `pub fn` of the files that hold the crate's kernel entry points is accounted for.
#[test]
fn every_entry_point_is_in_the_guard() {
    let files = [
        include_str!("lib.rs"),
        include_str!("ops.rs"),
        include_str!("split.rs"),
        include_str!("trim.rs"),
        include_str!("sheets.rs"),
        include_str!("measure.rs"),
        include_str!("flat.rs"),
        include_str!("history.rs"),
        include_str!("check.rs"),
        include_str!("sweeps.rs"),
        include_str!("export.rs"),
    ];
    for file in files {
        for line in file.lines() {
            let Some(rest) = line.trim_start().strip_prefix("pub fn ") else { continue };
            let name = rest.split(['(', '<']).next().unwrap_or(rest);
            assert!(ANSWERING.contains(&name) || NO_KERNEL.contains(&name), "`{name}` is in neither list");
        }
    }
}

/// Each entry point answers, with its result or its own refusal, on a body of the right kind or the
/// wrong one: none panics.
#[test]
fn every_entry_point_answers() {
    use crate::sweeps::{Affine, Curve, DraftCorner, Ends, SweepFrame};
    use crate::trim::{Continuation, Holes, Measure};
    use crate::{Blend, BooleanOp, ChamferSecond, CheckLevel, Turn};
    fn says<T>(_name: &str, r: Result<T>) -> Option<T> {
        r.ok()
    }
    let dir = std::env::temp_dir().join(format!("solidcraft-smlib-guard-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    {
        let _dumps = DUMP_DIR_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        set_dump_dir(None);
    }
    let _ = current_call();
    let p = |x: f64, y: f64, z: f64| [x, y, z];
    let edge = [p(5.0, 10.0, 10.0)];
    let top = [p(5.0, 5.0, 10.0)];
    let path = dir.join("a.smb");
    let square = [p(0.0, 0.0, 5.0), p(10.0, 0.0, 5.0), p(10.0, 10.0, 5.0), p(0.0, 10.0, 5.0)];
    let lines: Vec<Curve> = (0..4).map(|i| Curve::Line { start: square[i], end: square[(i + 1) % 4] }).collect();
    std::thread::scope(|sc| {
        let h1 = sc.spawn(|| {
            let a = says("make_box", Brep::make_box([0.0; 3], [10.0; 3])).unwrap();
            let t = says("make_box", Brep::make_box([5.0; 3], [10.0; 3])).unwrap();
            says("write", a.write(&path, false));
            says("read", Brep::read(&path, false));
            says("try_clone", a.try_clone());
            says("transformed", a.transformed(&[[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]));
            says("turned_ball", a.turned_ball(solidcore_ops::session::BallTurn::First));
            let ball = says("make_sphere", Brep::make_sphere([0.0; 3], 5.0));
            assert!(ball.and_then(|ball| says("turned_ball", ball.turned_ball(solidcore_ops::session::BallTurn::Second))).flatten().is_some());
            says("volume", a.volume(1e-6));
            says("counts", a.counts());
            says("boolean", a.boolean(&t, BooleanOp::Union));
            says("boolean_tagged", a.boolean_tagged(&t, BooleanOp::Union));
            says("boolean_tagged_owned", a.try_clone().and_then(|x| Brep::boolean_tagged_owned(Err(x), Ok(&t), BooleanOp::Union)));
            says("union_all", Brep::union_all(&[&a, &t]));
            says("union_all_tagged", Brep::union_all_tagged(&[&a, &t]));
            says("boolean2d", a.boolean2d(&t, BooleanOp::Union));
            says("imprint", a.imprint(&t));
            says("imprint_edges", a.imprint_edges(&t));
            says("solid_count", a.solid_count());
            says("fillet", a.fillet(&edge, 0.1, 1.0));
            says("chamfer", a.chamfer(&edge, 0.1, 1.0));
            says("blend", a.blend(Blend::Round, &edge, &[1.0], 0.1));
            says("blend_dropping", a.blend_dropping(Blend::Round, Turn::Mitre, &edge, &[1.0], 0.1));
            says(
                "blend_dropping_turns",
                a.blend_dropping_turns(Blend::Round, Turn::Mitre, &[crate::EdgeTurn { turn: Turn::Auto, group: 0 }], &edge, &[1.0], 0.1),
            );
            says(
                "blend_dropping_turns_edges",
                a.blend_dropping_turns_edges(Blend::Round, Turn::Mitre, &[crate::EdgeTurn { turn: Turn::Auto, group: 0 }], &[0], &[1.0]),
            );
            says("blend_dropping_edges", a.blend_dropping_edges(Blend::Round, Turn::Mitre, &[0], &[1.0]));
            assert!(a.blend_dropping_edges(Blend::Round, Turn::Mitre, &[usize::MAX], &[1.0]).is_err());
            says("blend_dropping_into_square_walls", a.blend_dropping_into_square_walls(Blend::Round, Turn::Mitre, &edge, &[1.0], 0.1));
            assert!(a.blend_dropping_into_square_walls(Blend::Round, Turn::Mitre, &[], &[], 0.1).is_err());
            says("blend_dropping_edges_into_square_walls", a.blend_dropping_edges_into_square_walls(Blend::Round, Turn::Mitre, &[0], &[1.0]));
            assert!(a.blend_dropping_edges_into_square_walls(Blend::Round, Turn::Mitre, &[usize::MAX], &[1.0]).is_err());
        });
        let h2 = sc.spawn(|| {
            let a = says("make_box", Brep::make_box([0.0; 3], [10.0; 3])).unwrap();
            let corner = [p(10.0, 10.0, 10.0)];
            let three = [p(5.0, 10.0, 10.0), p(10.0, 5.0, 10.0), p(10.0, 10.0, 5.0)];
            says("blend_setback", a.blend_setback(Blend::Round, &three, &[1.0; 3], &corner, &[2.0], 0.1));
            says("blend_setback_edges", a.blend_setback_edges(Blend::Round, &[0, 1, 2], &[1.0; 3], &corner, &[2.0], 0.1));
            says("blend_setback_open", a.blend_setback_open(Blend::Round, &three, &[1.0; 3], &corner, &[2.0], 0.1));
            says("blend_setback_open_edges", a.blend_setback_open_edges(Blend::Round, &[0, 1, 2], &[1.0; 3], &corner, &[2.0], 0.1));
            says("fillet_variable", a.fillet_variable(edge[0], 0.1, p(0.0, 10.0, 10.0), 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 1.0]));
            says("fillet_variable_edge", a.fillet_variable_edge(0, p(0.0, 10.0, 10.0), 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 1.0]));
            says("fillet_variable_chain", a.fillet_variable_chain(&edge, 0.1, p(0.0, 10.0, 10.0), 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 1.0]));
            says("fillet_variable_chain_edges", a.fillet_variable_chain_edges(&[0], p(0.0, 10.0, 10.0), 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 1.0]));
            says(
                "fillet_variable_chains",
                a.fillet_variable_chains(&[edge.to_vec()], 0.1, p(0.0, 10.0, 10.0), 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 1.0]),
            );
            says(
                "fillet_variable_chains_edges",
                a.fillet_variable_chains_edges(&[vec![0]], p(0.0, 10.0, 10.0), 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 1.0]),
            );
            says("fillet_measured_chain", a.fillet_measured_chain(&edge, 0.1, p(0.0, 10.0, 10.0), 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 1.0]));
            says("fillet_measured_chain_edges", a.fillet_measured_chain_edges(&[0], p(0.0, 10.0, 10.0), 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 1.0]));
            let hold = [p(0.0, 8.0, 10.0), p(10.0, 8.0, 10.0)];
            says("hold_line_radii", a.hold_line_radii(&edge, 0.1, p(0.0, 10.0, 10.0), &hold, hold[0]));
            says("hold_line_radii_edges", a.hold_line_radii_edges(&[0], p(0.0, 10.0, 10.0), &hold, hold[0]));
            says("chamfer_sides", a.chamfer_sides(&edge, 0.1, 1.0, ChamferSecond::Distance(2.0), p(0.0, 0.0, 1.0)));
            says("chamfer_sides_edges", a.chamfer_sides_edges(&[0], 1.0, ChamferSecond::Distance(2.0), p(0.0, 0.0, 1.0)));
            says("chamfer_sides_firsts", a.chamfer_sides_firsts(&edge, 0.1, 1.0, ChamferSecond::Distance(2.0), &[p(0.0, 0.0, 1.0)]));
            says("chamfer_sides_firsts_edges", a.chamfer_sides_firsts_edges(&[0], 1.0, ChamferSecond::Distance(2.0), &[p(0.0, 0.0, 1.0)]));
            says("chamfer_end", a.chamfer_end(p(5.0, 5.0, 10.0), p(0.0, 0.0, 1.0), 2.0, 1.0, 1.0, false, f64::INFINITY));
            says("fillet_two_distances", a.fillet_two_distances(&edge, 0.1, [1.0, 2.0], false));
        });
        let h3 = sc.spawn(|| {
            let a = says("make_box", Brep::make_box([0.0; 3], [10.0; 3])).unwrap();
            let t = says("make_box", Brep::make_box([5.0; 3], [10.0; 3])).unwrap();
            let sheet = says("planar_faces", Brep::planar_faces(&lines)).unwrap();
            says("shell", a.shell(&top, 0.1, 1.0));
            says("shell_faces", a.shell_faces(&[0], 1.0));
            says("shell_faces_noted", a.shell_faces_noted(&[0], 1.0, crate::ShellRules::Usual).map(|(made, _)| made));
            says("curved_wall_at_four_face_corner", a.curved_wall_at_four_face_corner());
            says("rest_of_flat_ends", a.rest_of_flat_ends(&[0], 1.0));
            assert!(a.shell_faces(&[usize::MAX], 1.0).is_err());
            says("offset_faces", a.offset_faces(&top, 0.1, 1.0));
            says("offset_faces_by_index", a.offset_faces_by_index(&[0], 1.0).map(|(moved, _)| moved));
            assert!(a.offset_faces_by_index(&[usize::MAX], 1.0).is_err());
            says("rounds_left_on_edges", a.rounds_left_on_edges(&[0, usize::MAX], None));
            says("rounds_left_on_edges", a.rounds_left_on_edges(&[0], Some(([1.0; 3], [0.0; 3], [f64::NAN; 3], 0.5))));
            let lost_face = crate::PickedFace { index: usize::MAX, at: top[0], tolerance: 0.1 };
            assert!(a.transform_face(lost_face, p(0.0, 0.0, 1.0), top[0], p(0.0, 0.0, 1.0), 0.0).is_err());
            says("thicken", a.thicken(1.0, false));
            says("thicken_by_joints", a.thicken_by_joints(1.0, false));
            says("thicken_with", a.thicken_with(1.0, false, false, crate::ShellRules::TouchingWalls));
            says("faces_touch_at_edge_end", a.faces_touch_at_edge_end());
            says("has_rim_joints", a.has_rim_joints());
            says("thicken_lifting_exactly", a.thicken_lifting_exactly(1.0, false));
            says("offset_solid", a.offset_solid(1.0, true));
            says("merge_faces", a.merge_faces(&top, 0.1));
            says("merge_faces_keeping_edges", a.merge_faces_keeping_edges(&[0]));
            says("draft", a.draft(&[p(5.0, 10.0, 5.0)], 0.1, [0.0; 3], p(0.0, 0.0, 1.0), p(0.0, 0.0, 1.0), 0.1));
            says("draft_faces", a.draft_faces(&[0], [0.0; 3], p(0.0, 0.0, 1.0), p(0.0, 0.0, 1.0), 0.1));
            assert!(a.draft_faces(&[], [0.0; 3], p(0.0, 0.0, 1.0), p(0.0, 0.0, 1.0), 0.1).is_err());
            assert!(a.draft_faces(&[usize::MAX], [0.0; 3], p(0.0, 0.0, 1.0), p(0.0, 0.0, 1.0), 0.1).is_err());
            let tool =
                says("Surface::plane", ssi::Surface::plane(p(0.0, 0.0, 5.0), p(1.0, 0.0, 0.0), p(0.0, 1.0, 0.0), [-50.0, 50.0], [-50.0, 50.0]))
                    .unwrap();
            says("split_faces", a.split_faces(&[0], &[&tool]));
            says("split_body", a.split_body(&tool));
            says("split_body_by_sheet", a.split_body_by_sheet(&sheet, 0));
            says("trim_sheet", a.trim_sheet(&sheet, &[p(5.0, 5.0, 5.0)]));
            says("trim_sheet_by_solid", sheet.trim_sheet_by_solid(&a, Some(p(5.0, 5.0, 5.0)), &[]));
            says("trim_sheet_by_solid", sheet.trim_sheet_by_solid(&a, None, &[p(5.0, 5.0, 5.0)]));
            says("split_sheet", a.split_sheet(&sheet));
            says("untrim_face", sheet.untrim_face(p(5.0, 5.0, 5.0), 0.1, Holes::All, true, false));
            says("extend_sheet", sheet.extend_sheet(p(5.0, 5.0, 5.0), 0.1, 1.0, Continuation::Natural));
            says("extend_sheet_measured", sheet.extend_sheet_measured(p(5.0, 5.0, 5.0), 0.1, 1.0, Continuation::Natural, Measure::AtMiddle));
            says(
                "extend_sheet_keeping_splits",
                sheet.extend_sheet_keeping_splits(p(5.0, 5.0, 5.0), 0.1, 1.0, Continuation::Natural, Measure::AtMiddle),
            );
            says("extend_flat_sheet", sheet.extend_flat_sheet(&[p(5.0, 0.0, 5.0), p(10.0, 5.0, 5.0)], 0.1, 1.0));
            assert!(matches!(says("extend_pick", sheet.extend_pick(p(5.0, 0.0, 5.0), 0.1)), Some(Some(_))));
            says("extend_distances_at_corners", sheet.extend_distances_at_corners(&[p(5.0, 0.0, 5.0)], 0.1, 1.0, Continuation::Natural));
            says("extend_room_to_a_turn", sheet.extend_room_to_a_turn(&[p(5.0, 0.0, 5.0)], 0.1));
            assert!(sheet.extend_distances_at_corners(&[], 0.1, 1.0, Continuation::Natural).is_err());
            assert!(a.extend_distances_at_corners(&[p(5.0, 10.0, 10.0)], 0.1, f64::NAN, Continuation::Natural).is_err());
            says("face_points", a.face_points());
            says("face_point", a.face_point(0));
            says("trim_by_dropped_curves", sheet.trim_by_dropped_curves(std::slice::from_ref(&lines), &[p(5.0, 5.0, 5.0)], 1e-6));
            says("trim_faces_by_curves", sheet.trim_faces_by_curves(&[(0, lines.clone())], &[p(5.0, 5.0, 5.0)], 1e-6));
            says("stitch", sheet.stitch(0.1));
            says("stitch_sheets", sheet.stitch_sheets(0.1));
            says("stitch_at_requested_tolerance", sheet.stitch_at_requested_tolerance(0.1));
            says("stitch_sheets_at_requested_tolerance", sheet.stitch_sheets_at_requested_tolerance(0.1));
            says("stitch_uncovered", sheet.stitch_uncovered(0.1));
            says("stitch_imported", sheet.stitch_imported(0.1));
            says(
                "sheet_from_net",
                Brep::sheet_from_net([1, 1], None, &[vec![[0.0; 3], [1.0, 0.0, 0.0]], vec![[0.0, 1.0, 0.0], [1.0, 1.0, 0.0]]], None),
            );
            says("sheet_from_net", Brep::sheet_from_net([3, 3], None, &[vec![[f64::NAN; 3]]], None));
            says("offset_sheet", sheet.offset_sheet(1.0));
            says("offset_sheet_joined", sheet.offset_sheet_joined(1.0));
            assert!(sheet.offset_sheet_joined(f64::NAN).is_err());
            says("turns_sharply", sheet.turns_sharply(1.0));
            assert!(sheet.turns_sharply(f64::NAN).is_err());
            says("classify_point", a.classify_point([1.0; 3]));
            says("classify_points", a.classify_points(&[[1.0; 3], [f64::NAN; 3]]));
            says(
                "refuting_point",
                a.refuting_point(
                    &t,
                    BooleanOp::Union,
                    a.boolean(&t, BooleanOp::Union).ok().flatten().as_ref(),
                    &[[7.0, 7.0, 10.0], [f64::NAN; 3]],
                    0.0,
                ),
            );
            says("right_at_every_point", a.right_at_every_point(&t, BooleanOp::Union, None, &[[7.0, 7.0, 10.0], [f64::NAN; 3]]));
            says("has_sunk_cylinder", a.has_sunk_cylinder(&t));
            says("has_sunk_cylinder", a.has_sunk_cylinder(&a));
        });
        let a = says("make_box", Brep::make_box([0.0; 3], [10.0; 3])).unwrap();
        says("mass_properties", a.mass_properties(1e-6));
        says("clearly_encloses_volume", a.clearly_encloses_volume());
        says("bounds", a.bounds());
        says("edge_face_distance", a.edge_face_distance(0, 0));
        let spline = solidcore_record::brep::Curve::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[0.0; 3], [1.0; 3]] };
        says("curve_face_gap_bound", a.curve_face_gap_bound(&spline, [0.0, 1.0], 0, 1e-3));
        says("curve_face_side_gap_bound", a.curve_face_side_gap_bound(&spline, [0.0, 1.0], 0, 1e-3));
        says("area", a.area(1e-6));
        says("is_manifold_solid", a.is_manifold_solid());
        says("history", says("tagged", a.tagged(0)).unwrap().history());
        says("check", a.check(CheckLevel::All));
        says("check_stitched", a.check_stitched(CheckLevel::All));
        says("check_local", a.check_local(&[0], &[0], CheckLevel::All));
        says("face_flat_corners", a.face_flat_corners(0));
        says("has_trim_pole_at_middle", a.has_trim_pole_at_middle());
        says("check_owned", a.try_clone().and_then(|c| c.check_owned(CheckLevel::All)));
        says("check_owned_stitched", a.try_clone().and_then(|c| c.check_owned_stitched(CheckLevel::All)));
        says("make_cylinder", Brep::make_cylinder([0.0; 3], 1.0, 1.0));
        says("make_sphere", Brep::make_sphere([0.0; 3], 1.0));
        says("make_cone", Brep::make_cone([0.0; 3], 2.0, 1.0, 1.0));
        says("make_torus", Brep::make_torus([0.0; 3], 2.0, 1.0));
        says("arrays", a.arrays());
        says("to_native", a.to_native().map_err(|_| Error::Argument));
        says("to_native_prepared", a.to_native_prepared().map_err(|_| Error::Argument));
        says("extrude", Brep::extrude(&lines, p(0.0, 0.0, 1.0), 1.0, 0.0, DraftCorner::Curvature, true));
        says("revolve", Brep::revolve(&lines, p(20.0, 0.0, 0.0), p(0.0, 1.0, 0.0), 1.0, true));
        says("revolve_joining_arcs", Brep::revolve_joining_arcs(&lines, p(20.0, 0.0, 0.0), p(0.0, 1.0, 0.0), 1.0, true));
        let run = [Curve::Line { start: p(5.0, 5.0, 5.0), end: p(5.0, 5.0, 15.0) }];
        says("sweep", Brep::sweep(&lines, &run, SweepFrame::Follow, true));
        says("sweep_placed", Brep::sweep_placed(&lines, &run, SweepFrame::Follow, true));
        says("project_curves", a.project_curves(top[0], 0.1, &lines, p(0.0, 0.0, -1.0), 0.01));
        says("drop_path", a.drop_path(top[0], 0.1, &lines, 0.01));
        says("project_curves_with_turns", a.project_curves_with_turns(top[0], 0.1, &lines, p(0.0, 0.0, -1.0), 0.01));
        says("project_curves_past_face", a.project_curves_past_face(top[0], 0.1, &lines, p(0.0, 0.0, -1.0), 0.01));
        says("face_section", a.face_section(top[0], 0.1, top[0], p(1.0, 0.0, 0.0), 0.01));
        let lifted: Vec<Curve> = (0..4)
            .map(|i| Curve::Line { start: [square[i][0], square[i][1], 9.0], end: [square[(i + 1) % 4][0], square[(i + 1) % 4][1], 9.0] })
            .collect();
        says("loft", Brep::loft(&[lines.clone(), lifted.clone()], 1, true));
        says("loft_with", Brep::loft_with(&[lines.clone(), lifted], 1, true, Default::default()));
        let i3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        says("sweep_stations", Brep::sweep_stations(&lines, &[Affine { m: i3, t: [0.0; 3] }, Affine { m: i3, t: [0.0, 0.0, 2.0] }], Ends::Capped));
        says("loft_to_point", Brep::loft_to_point(&lines, p(5.0, 5.0, 12.0)));
        says("loft_to_point_tangent", Brep::loft_to_point_tangent(&lines, p(5.0, 5.0, 12.0)));
        // The base twice, at one height: its own refusal.
        says("loft_to_point_through", Brep::loft_to_point_through(&[lines.clone(), lines.clone()], p(5.0, 5.0, 12.0), &[0.0, 0.5, 1.0]));
        says("screw_sweep", Brep::screw_sweep(&lines, p(30.0, 0.0, 0.0), p(0.0, 0.0, 1.0), 12.0, 1.0, 0.01));
        says("screw_sweep_faces", Brep::screw_sweep_faces(&lines, p(30.0, 0.0, 0.0), p(0.0, 0.0, 1.0), 12.0, 1.0, 0.01));
        says("screw_section_holds_axis", Brep::screw_section_holds_axis(&lines, p(30.0, 0.0, 0.0), p(0.0, 0.0, 1.0)));
        says("screw_sweep_radial", Brep::screw_sweep_radial(&lines, p(30.0, 0.0, 0.0), p(0.0, 0.0, 1.0), 12.0, 1.0, &[(0.0, 0.0), (1.0, 0.0)], 0.01));
        says(
            "screw_sweep_with_options",
            Brep::screw_sweep_with_options(
                &lines,
                p(30.0, 0.0, 0.0),
                p(0.0, 0.0, 1.0),
                12.0,
                1.0,
                crate::sweeps::ScrewSweepOptions { law: None, join_spline_walls: true, tolerance: 0.01 },
            ),
        );
        h1.join().unwrap();
        h2.join().unwrap();
        h3.join().unwrap();
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// While a dump folder is set, a call that answers serialises none of its inputs, and one that
/// fails serialises each once: the rig's timings, taken with a folder set, are the kernel's.
#[test]
fn only_a_failing_call_serialises_its_inputs() {
    let _dumps = DUMP_DIR_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = std::env::temp_dir().join(format!("solidcraft-smlib-core-dump-lazy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    core::dump::set_dir(Some(dir.clone()));
    let serialised = || core::dump::SERIALISED.with(std::cell::Cell::get);
    let a = core::make_box([0.0; 3], [10.0; 3]).unwrap();
    let b = core::make_box([5.0; 3], [10.0; 3]).unwrap();
    let before = serialised();
    let v = core::volume(&a, 1e-8);
    let u = core::boolean::boolean(&a, &b, BooleanOp::Union);
    let answered = serialised() - before;
    let r: Result<()> = core::with_body("smlib_test_failure", &a, |_, _| Err(solidcore::SolidError::invalid_input("test", "refused")));
    let failed = serialised() - before - answered;
    core::dump::set_dir(None);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(v.is_ok() && matches!(u, Ok(Some(_))) && r.is_err());
    assert_eq!((answered, failed), (0, 1));
}

/// A failing solidcore call leaves its inputs and what failed, and an answered one leaves nothing;
/// the call in flight is named, and gone after. Its process has no unrelated registry writers.
#[test]
fn a_failing_solidcore_call_leaves_a_dump_and_names_itself() {
    in_own_process("tests::a_failing_solidcore_call_leaves_a_dump_and_names_itself", || {
        let _dumps = DUMP_DIR_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("solidcraft-smlib-core-dump-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        core::dump::set_dir(Some(dir.clone()));
        let a = core::make_box([0.0; 3], [10.0; 3]).unwrap();
        let seen: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
        let r: Result<()> = core::with_body("smlib_test_failure", &a, |_, _| {
            *seen.lock().unwrap() = core::dump::current();
            Err(solidcore::SolidError::invalid_input("test", "refused"))
        });
        core::dump::set_dir(None);
        assert!(r.is_err());
        assert!(seen.lock().unwrap().as_deref().is_some_and(|c| c.contains("smlib_test_failure")), "{seen:?}");
        assert!(!core::dump::current().is_some_and(|c| c.contains("smlib_test_failure")), "no longer in flight");
        let got: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        let text = got.iter().find(|n| n.ends_with("-smlib_test_failure.txt")).unwrap_or_else(|| panic!("{got:?}"));
        assert!(std::fs::read_to_string(dir.join(text)).unwrap().contains("refused"));
        let smb = got.iter().find(|n| n.ends_with("-smlib_test_failure-brep.smb")).unwrap_or_else(|| panic!("{got:?}"));
        let back = core::file::read(&dir.join(smb), false).unwrap();
        assert!((core::volume(&back, 1e-7).unwrap() - 1000.0).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(&dir);
    });
}

/// SMLib may end an edge at a parameter of its own (a knot its vertex lies at, where its drop onto
/// the patch ends): within the edge's tolerance as SMLib held it, on its curve, the pcurve is
/// mapped onto our interval exactly; farther is SMLib trimming the edge, refused with how far. An
/// edge whose gap from its surface raised its tolerance (two of Poppy Humanoid's left thigh, SMLib
/// ending them 0.1 um short) is held at that tolerance.
#[test]
fn a_pcurve_smlib_ends_within_the_edges_tolerance_is_mapped_onto_our_interval() {
    use solidcore_ops::pcurve::TrimEdge;
    use solidcore_record::brep::{Curve, Curve2};
    let line = Curve::Line { start: [0.0, 0.0, 0.0], end: [2.0, 0.0, 0.0] };
    let edge = TrimEdge { curve: &line, nurbs: None, interval: [0.0, 1.0], vertices: [0, 1], tolerance: 1e-5 };
    let theirs = [0.0, 1.0 - 2e-8];
    let pc = Curve2::Spline { knots: vec![0.0, 0.0, theirs[1], theirs[1]], points: vec![[0.0, 0.0], [1.0, 0.0]] };
    let mapped = crate::pcurves::on_our_interval(pc.clone(), &edge, theirs, edge.tolerance, [0.0; 2]).unwrap();
    assert_eq!(mapped.interval(), Some([0.0, 1.0]));
    assert_eq!(solidcore_ops::pcurve::eval(&mapped, 1.0), Some([1.0, 0.0]));
    // 0.02 mm along the edge is past its 1e-5 mm.
    let err = crate::pcurves::on_our_interval(pc, &edge, [0.0, 0.99], edge.tolerance, [0.0; 2]).unwrap_err();
    assert!(err.contains("SMLib moved an edge's interval") && err.contains("tolerance"), "{err}");
    // Held at 0.03 mm, as an edge 0.01 mm off its surface is, the same end is within it.
    let short = Curve2::Spline { knots: vec![0.0, 0.0, 0.99, 0.99], points: vec![[0.0, 0.0], [1.0, 0.0]] };
    let held = crate::pcurves::on_our_interval(short.clone(), &edge, [0.0, 0.99], 0.03, [0.0; 2]).unwrap();
    assert_eq!(held.interval(), Some([0.0, 1.0]));
    assert_eq!(solidcore_ops::pcurve::eval(&held, 1.0), Some([1.0, 0.0]));
    // Within the tolerance of the vertex at that end (the caller covering the gap), the move is
    // mapped too; that of the vertex at the other end does not reach it.
    let reached = crate::pcurves::on_our_interval(short.clone(), &edge, [0.0, 0.99], edge.tolerance, [0.0, 0.03]).unwrap();
    assert_eq!(reached.interval(), Some([0.0, 1.0]));
    let err = crate::pcurves::on_our_interval(short, &edge, [0.0, 0.99], edge.tolerance, [0.03, 0.0]).unwrap_err();
    assert!(err.contains("SMLib moved an edge's interval"), "{err}");
}

/// A closed tube (a square of side 10 round z, degree 1, its seam at the middle of the side
/// y = 0) whose face below a cut runs up the seam to a vertex there and back along two edges: a
/// line on the side y = 0 leaving the vertex into the face, and a polyline round the tube back
/// to it. The line starts 15 nm across the seam (a RailCore V6 hotend's spline tube has an edge
/// whose first 25 nm lie across its seam), so SMLib drops that piece of it and starts the edge
/// on the seam, about 15 nm along. Past the edge's 1e-5 mm the move was refused and the face
/// left out; within its vertex's tolerance, whose gap the reader covers, the pcurve is mapped
/// onto the edge's own interval.
#[test]
fn an_edge_starting_a_hair_across_a_closed_patchs_seam_keeps_its_interval() {
    use solidcore_ops::pcurve::{TrimEdge, TrimFace, TrimUse, Trims};
    use solidcore_record::brep::{Curve, Curve2, Surface};
    let ring = [[5.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0], [5.0, 0.0]];
    let u_knots = vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0];
    let surface = Surface::Spline {
        u_knots: u_knots.clone(),
        v_knots: vec![0.0, 0.0, 5.0, 5.0],
        points: ring.iter().map(|&[x, y]| vec![[x, y, 0.0], [x, y, 5.0]]).collect(),
    };
    let (h, across) = (2.5, 1.5e-5);
    let (bottom, cut, far) = ([5.0, 0.0, 0.0], [5.0, 0.0, h], [9.0, 0.0, 3.5]);
    let curves = [
        // The bottom rim, from the seam round.
        Curve::Spline { knots: u_knots.clone(), points: ring.iter().map(|&[x, y]| [x, y, 0.0]).collect() },
        // The seam, up to the vertex.
        Curve::Line { start: bottom, end: cut },
        // Into the face from just across the seam.
        Curve::Line { start: [5.0 - across, 0.0, h], end: far },
        // Round the tube and back to the vertex from the seam's other side.
        Curve::Spline {
            knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0],
            points: vec![far, [10.0, 0.0, 3.5], [10.0, 10.0, 3.5], [0.0, 10.0, 3.5], [0.0, 0.0, 3.5], cut],
        },
    ];
    let intervals = [[0.0, 5.0], [0.0, 1.0], [0.0, 1.0], [0.0, 5.0]];
    let ends = [[0, 0], [0, 1], [1, 2], [2, 1]];
    let line = |a: [f64; 2], b: [f64; 2], t: [f64; 2]| Some(Curve2::Spline { knots: vec![t[0], t[0], t[1], t[1]], points: vec![a, b] });
    let face = |reach: Vec<f64>| TrimFace {
        surface: &surface,
        nurbs: None,
        domain: [[0.0, 5.0], [0.0, 5.0]],
        edges: (0..4).map(|k| TrimEdge { curve: &curves[k], nurbs: None, interval: intervals[k], vertices: ends[k], tolerance: 1e-5 }).collect(),
        vertices: vec![bottom, cut, far],
        vertex_tolerances: reach,
        loops: vec![vec![
            TrimUse { edge: 0, forward: true, pcurve: line([0.0, 0.0], [5.0, 0.0], [0.0, 5.0]) },
            TrimUse { edge: 1, forward: true, pcurve: line([5.0, 0.0], [5.0, h], [0.0, 1.0]) },
            TrimUse { edge: 3, forward: false, pcurve: None },
            TrimUse { edge: 2, forward: false, pcurve: None },
            TrimUse { edge: 1, forward: false, pcurve: line([0.0, 0.0], [0.0, h], [0.0, 1.0]) },
        ]],
        tolerance: 1e-5,
    };
    let err = crate::pcurves::SmlibTrims.trims(&face(Vec::new())).unwrap_err();
    assert!(err.contains("SMLib moved an edge's interval"), "{err}");
    let pcs = crate::pcurves::SmlibTrims.trims(&face(vec![1e-5, 1e-4, 1e-5])).unwrap();
    let pc = &pcs[0][3];
    assert_eq!(pc.interval(), Some([0.0, 1.0]));
    // It starts on the seam, at the vertex's height.
    let [u, v] = solidcore_ops::pcurve::eval(pc, 0.0).unwrap();
    assert!(u.abs() < 1e-9 && (v - h).abs() < 1e-4, "{u} {v}");
}

/// An edge whose curve runs 2.5 um past its vertex and its face's patch (as Poppy Humanoid's
/// Congé19 has them), with a tolerance of 0.5 um: SMLib trims such an edge back to the patch
/// when it makes its trim, unless the edge's tolerance covers its gap. The gap is measured
/// (SMLib's own, over the patch) and covered, so the face's pcurves come back on the edge's
/// own interval, ending at the patch's corner.
#[test]
fn an_edge_a_few_um_past_its_patch_keeps_its_interval() {
    use solidcore_ops::pcurve::{TrimEdge, TrimFace, TrimUse, Trims};
    use solidcore_record::brep::{Curve, Surface};
    // S(u, v) = (10u, 10v, 2v^2), bicubic
    let g = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
    let z = [0.0, 0.0, 2.0 / 3.0, 2.0];
    let bezier = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let points: Vec<Vec<[f64; 3]>> = (0..4).map(|i| (0..4).map(|j| [10.0 * g[i], 10.0 * g[j], z[j]]).collect()).collect();
    let surface = Surface::Spline { u_knots: bezier.clone(), v_knots: bezier.clone(), points: points.clone() };
    let past = 2.5e-3;
    let spline = |p: Vec<[f64; 3]>| Curve::Spline { knots: bezier.clone(), points: p };
    let curves = [
        spline((0..4).map(|i| [(10.0 + past) * g[i], 0.0, 0.0]).collect()),
        spline((0..4).map(|j| points[3][j]).collect()),
        spline((0..4).map(|i| points[3 - i][3]).collect()),
        spline((0..4).map(|j| points[0][3 - j]).collect()),
    ];
    let ends = [[0, 1], [1, 2], [2, 3], [3, 0]];
    let edges = (0..4)
        .map(|k| TrimEdge { curve: &curves[k], nurbs: None, interval: [0.0, 1.0], vertices: ends[k], tolerance: if k == 0 { 1e-3 } else { 1e-5 } })
        .collect();
    let face = TrimFace {
        surface: &surface,
        nurbs: None,
        domain: [[0.0, 1.0], [0.0, 1.0]],
        edges,
        vertices: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 2.0], [0.0, 10.0, 2.0]],
        vertex_tolerances: vec![1e-5; 4],
        loops: vec![(0..4).map(|k| TrimUse { edge: k, forward: true, pcurve: None }).collect()],
        tolerance: 1e-5,
    };
    let pcs = crate::pcurves::SmlibTrims.trims(&face).unwrap();
    let pc = &pcs[0][0];
    assert_eq!(pc.interval(), Some([0.0, 1.0]));
    let [u, v] = solidcore_ops::pcurve::eval(pc, 1.0).unwrap();
    assert!((u - 1.0).abs() < 1e-9 && v.abs() < 1e-9, "{u} {v}");
}

/// A solidcore call blocked on a channel until `release`, on its own thread: a call that runs long
/// or never returns, as one design's slow operation does.
fn call_held_open(body: &str) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<Result<()>>) {
    let call: &'static str = Box::leak(body.to_owned().into_boxed_str());
    let (started, is_started) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let held = std::thread::spawn(move || {
        core::run(call, |_| {
            let _ = started.send(());
            let _ = released.recv();
            Ok(())
        })
    });
    is_started.recv().unwrap();
    (release, held)
}

/// An unrelated call may have the same name as the dump test's call. It must not affect the
/// test's assertions about when its own call starts and ends.
#[test]
fn the_dump_test_is_independent_of_other_running_calls() {
    let (release, held) = call_held_open("smlib_test_failure");
    let result = std::panic::catch_unwind(a_failing_solidcore_call_leaves_a_dump_and_names_itself);
    release.send(()).unwrap();
    held.join().unwrap().unwrap();
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

/// Runs `f` on another thread and gives its answer; a failure here rather than a test that hangs
/// when `f` waits for a call that does not end. The limit is no measure of speed: `f` is free to
/// take all of it, and only a wait with no end fails.
fn answered<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(std::time::Duration::from_secs(120)).expect("this call waited for a call on another thread that has not ended")
}

/// One design's long kernel call must never hold up another's: the kernel call of a design closed
/// or still open, blocked here on a channel, while another makes and measures a body of its own.
#[test]
fn a_kernel_call_that_does_not_end_holds_up_no_other_call() {
    in_own_process("tests::a_kernel_call_that_does_not_end_holds_up_no_other_call", || {
        let (release, held) = call_held_open("held_open_by_no_other_call");
        let volume = answered(|| {
            let a = Brep::make_box([0.0; 3], [10.0; 3]).unwrap();
            let b = Brep::make_box([5.0, 0.0, 0.0], [10.0; 3]).unwrap();
            a.boolean(&b, BooleanOp::Union).unwrap().unwrap().volume(1e-7).unwrap()
        });
        assert!((volume - 1500.0).abs() < 1e-6, "{volume}");
        assert!(current_call().is_some_and(|c| c.contains("held_open_by_no_other_call")), "the call still runs");
        // And one holds up no other held open beside it.
        let (release_too, held_too) = call_held_open("held_open_too_by_no_other_call");
        assert!(current_call().is_some_and(|c| c.contains("held_open_by_no_other_call") && c.contains("held_open_too_by_no_other_call")));
        for (release, held) in [(release, held), (release_too, held_too)] {
            release.send(()).unwrap();
            held.join().unwrap().unwrap();
        }
        assert!(
            !current_call().is_some_and(|c| c.contains("held_open_by_no_other_call") || c.contains("held_open_too_by_no_other_call")),
            "neither is in flight any more"
        );
    });
}

/// Bodies are made and used on whichever kernel is free, at the same time on several threads, and
/// each answer is the one a single kernel gives: a body made while another call held the first
/// kernel is used once it is free, and two bodies from different kernels go into one boolean.
#[test]
fn bodies_move_between_kernels_and_calls_run_side_by_side() {
    let (release, held) = call_held_open("held_open_beside_moved_bodies");
    let on_second = answered(|| Brep::make_box([5.0, 0.0, 0.0], [10.0; 3]).unwrap());
    release.send(()).unwrap();
    held.join().unwrap().unwrap();
    let first = Brep::make_box([0.0; 3], [10.0; 3]).unwrap();
    let v = first.boolean(&on_second, BooleanOp::Subtract).unwrap().unwrap().volume(1e-7).unwrap();
    assert!((v - 500.0).abs() < 1e-6, "{v}");

    let shared = std::sync::Arc::new(Brep::make_box([0.0; 3], [10.0; 3]).unwrap());
    let workers: Vec<_> = (0..8)
        .map(|n| {
            let shared = shared.clone();
            std::thread::spawn(move || {
                for i in 0..20 {
                    let side = 2.0 + f64::from((n + i) % 5);
                    let tool = Brep::make_box([10.0 - side; 3], [side + 1.0; 3]).unwrap();
                    let cut = shared.boolean(&tool, BooleanOp::Subtract).unwrap().unwrap();
                    let rounded = Brep::make_box([0.0; 3], [10.0; 3]).unwrap().fillet(&[[5.0, 0.0, 0.0]], 1e-6, 1.0).unwrap();
                    let lost = (1.0 - std::f64::consts::FRAC_PI_4) * 10.0;
                    assert!((cut.volume(1e-7).unwrap() - (1000.0 - side.det_powi(3))).abs() < 1e-5);
                    assert!((rounded.volume(1e-7).unwrap() - (1000.0 - lost)).abs() < 1e-4);
                }
            })
        })
        .collect();
    for worker in workers {
        answered(move || worker.join().unwrap());
    }
}

/// A panic in a call running beside another costs neither: the panicking call's kernel is thrown
/// away and the other call and later ones go on.
#[test]
fn a_panic_beside_a_running_call_costs_only_its_own_kernel() {
    let (release, held) = call_held_open("held_open_beside_a_panic");
    let r: Result<()> = core::run("panicking", |_| panic!("on purpose"));
    assert!(matches!(r, Err(Error::Internal(_))), "{r:?}");
    let v = answered(|| Brep::make_box([0.0; 3], [2.0; 3]).unwrap().volume(1e-7).unwrap());
    assert!((v - 8.0).abs() < 1e-6, "{v}");
    release.send(()).unwrap();
    held.join().unwrap().unwrap();
}

/// A stuck call keeps its kernel and nothing more: the pool never holds more than its limit of
/// idle kernels however many calls ran side by side, and once as many calls as it allows are
/// stuck, a new call is refused rather than growing it or waiting.
#[test]
fn the_kernel_pool_stays_bounded_when_calls_stick() {
    let mut pool = core::Pool { idle: Vec::new(), running: 0, most_idle: 1, most_running: 3 };
    let mut made = 0;
    let mut make = || {
        made += 1;
        made
    };
    let (a, b, c) = (pool.take(&mut make), pool.take(&mut make), pool.take(&mut make));
    assert_eq!((a, b, c), (Some(1), Some(2), Some(3)), "side by side, each on its own");
    assert_eq!(pool.take(&mut make), None, "refused, not waiting, not one more");
    pool.put(a);
    assert_eq!(pool.take(&mut make), Some(1), "room again, its kernel used again");
    // The other two never come back here: they still count, and hold no idle slot.
    pool.put(Some(1));
    pool.put(b);
    assert_eq!(pool.idle, [1], "no more idle than allowed");
    assert_eq!(pool.running, 1, "one still stuck");
    // A stopped call's kernel is not used again.
    pool.put(None);
    assert_eq!(pool.running, 0);
    assert_eq!(pool.idle, [1]);
}

/// A stop reaches a running call at solidcore's next check and later calls before they start;
/// the kernel it ran on is not used again; calls of other work and answers from a body go on.
#[test]
fn a_stopped_call_ends_at_its_next_check_and_holds_up_nothing() {
    let stop = stop::Stop::new();
    let (started, is_started) = std::sync::mpsc::channel();
    let running = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            stop.within(|| {
                let first: Result<()> = core::run("stopped_call", |k| {
                    let _ = started.send(());
                    // A long solidcore loop, until it is stopped.
                    loop {
                        k.check_cancelled("stopped_call")?;
                        std::thread::yield_now();
                    }
                });
                let next = Brep::make_box([0.0; 3], [1.0; 3]);
                (first, next.map(|_| ()))
            })
        })
    };
    is_started.recv().unwrap();
    let body = answered(|| Brep::make_box([0.0; 3], [10.0; 3]).unwrap());
    stop.stop();
    let (first, next) = answered(move || running.join().unwrap());
    assert!(first.is_err_and(|e| e.to_string().contains("cancel")));
    assert!(next.is_err_and(|e| e.to_string().contains("cancelled")), "refused before it starts");
    // Under a stopped token, a body still answers, and is as it was.
    let v = stop.within(|| body.volume(1e-7)).unwrap();
    assert!((v - 1000.0).abs() < 1e-6, "{v}");
    assert!(stop.within(|| body.boolean(&body, BooleanOp::Union)).is_err(), "an operation is refused");
    // What fills a shared cell is not stopped.
    assert!(stop.within(|| stop::unstoppable(|| Brep::make_box([0.0; 3], [1.0; 3]))).is_ok());
    // And nothing else is affected.
    let v = body.boolean(&body, BooleanOp::Union).unwrap().unwrap().volume(1e-7).unwrap();
    assert!((v - 1000.0).abs() < 1e-6, "{v}");
}

/// Work entered under a token while another is over it stops when either does (#10577): a
/// dialog's Cancel stops the kernel work of its design's job, and the design's own token, and
/// later work under it, go on.
#[test]
fn a_token_under_another_stops_when_either_does() {
    let looping = |design: stop::Stop, dialog: stop::Stop| {
        let (started, is_started) = std::sync::mpsc::channel();
        let running = std::thread::spawn(move || {
            design.within(|| {
                dialog.within(|| {
                    core::run("nested_stop", |k| {
                        let _ = started.send(());
                        loop {
                            k.check_cancelled("nested_stop")?;
                            std::thread::yield_now();
                        }
                    })
                })
            })
        });
        is_started.recv().unwrap();
        running
    };
    // The inner token stopped: the work stops, the design's token does not.
    let (design, dialog) = (stop::Stop::new(), stop::Stop::new());
    let running = looping(design.clone(), dialog.clone());
    dialog.stop();
    let result: Result<()> = answered(move || running.join().unwrap());
    assert!(result.is_err_and(|e| e.to_string().contains("cancel")));
    assert!(!design.is_stopped());
    assert!(design.within(|| Brep::make_box([0.0; 3], [1.0; 3])).is_ok(), "later work under the design's token runs");
    // The outer token stopped: the work stops too.
    let (design, dialog) = (stop::Stop::new(), stop::Stop::new());
    let running = looping(design.clone(), dialog.clone());
    design.stop();
    let result: Result<()> = answered(move || running.join().unwrap());
    assert!(result.is_err_and(|e| e.to_string().contains("cancel")));
    assert!(!dialog.is_stopped(), "the token entered beneath is not stopped itself");
    // A token stopped before the work is entered under it: refused before it starts.
    let (design, dialog) = (stop::Stop::new(), stop::Stop::new());
    dialog.stop();
    assert!(design.within(|| dialog.within(|| Brep::make_box([0.0; 3], [1.0; 3]))).is_err());
    assert!(dialog.within(|| design.within(|| Brep::make_box([0.0; 3], [1.0; 3]))).is_err(), "either way round");
}

/// A limit on a call's work (#20575) stops it at the check that makes the count, the same on every
/// machine, and says it was the limit: a call that stays under it, and one stopped from outside,
/// do not.
#[test]
fn a_work_limit_stops_a_call_at_its_count_and_says_so() {
    let checks = std::cell::Cell::new(0_u32);
    let (result, spent) = stop::within_polls(500, || {
        let result: Result<()> = core::run("limited_call", |k| {
            loop {
                checks.set(checks.get() + 1);
                k.check_cancelled("limited_call")?;
            }
        });
        result
    });
    assert!(result.is_err_and(|e| e.to_string().contains("cancel")));
    assert!(spent);
    // The call's own check before it starts counts too, and nothing else does.
    assert!((490..=499).contains(&checks.get()), "{}", checks.get());

    let (result, spent) = stop::within_polls(500, || -> Result<()> { core::run("short_call", |k| k.check_cancelled("short_call")) });
    assert!(result.is_ok() && !spent);

    let outer = stop::Stop::new();
    let (result, spent) = outer.within(|| {
        stop::within_polls(u64::MAX, || {
            outer.stop();
            let result: Result<()> = core::run("stopped_call", |k| k.check_cancelled("stopped_call"));
            result
        })
    });
    assert!(result.is_err() && !spent, "stopped from outside, not by the limit");
}

/// A stop met anywhere in making a sheet from a control net is the call's error, not a refusal
/// of the net: each limit on the kernel's checks short of the one the call finishes within stops
/// it with the outer cancellation, and at least one of them stops it past its own check before it
/// starts, inside the kernel's work.
#[test]
fn a_sheet_from_a_net_stopped_anywhere_is_the_call_s_cancellation() {
    let points = vec![vec![[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]], vec![[10.0, 0.0, 0.0], [10.0, 10.0, 0.0]]];
    let mut stopped = 0_u32;
    for polls in 1..=100_000_u64 {
        let (made, spent) = stop::within_polls(polls, || Brep::sheet_from_net([1, 1], None, &points, None));
        match made {
            Ok(Ok(_)) => {
                assert!(!spent, "made, yet stopped at check {polls}");
                assert!(stopped >= 2, "stopped only before it started: {stopped}");
                return;
            }
            Ok(Err(why)) => panic!("stopped at check {polls}, the net came back refused: {why}"),
            Err(e) => {
                assert!(spent && e.to_string().contains("cancel"), "check {polls}: {e}");
                stopped += 1;
            }
        }
    }
    panic!("the sheet was not made within 100000 checks");
}

/// Every call samples the same random points, whatever its kernel did before: what depends on
/// them answers the same on any kernel of the pool. (Seven points of a box's first face, each
/// dithered by a random draw, after the call has sampled the box's other faces.)
#[test]
fn every_call_starts_clean_on_any_kernel() {
    use solidcore::topology::brep::p3::brep_copy;
    use solidcore::topology::face::p2::points_in_face;
    let body = core::make_box([0.0; 3], [1.0, 2.0, 3.0]).unwrap();
    let draw = |k: &mut _| {
        brep_copy(k, &body.kernel())
            .and_then(|mut b| {
                let faces = b.face_list().to_vec();
                for &f in &faces[1..] {
                    points_in_face(k, &mut b, f, 5)?;
                }
                points_in_face(k, &mut b, faces[0], 7)
            })
            .map(|points| points.pv.iter().step_by(2).map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>())
    };
    let first = core::run("draw", draw).unwrap();
    assert_eq!(first.len(), 7);
    assert_eq!(core::run("draw", draw).unwrap(), first, "the same kernel, later");
    let held = hold_a_kernel();
    assert_eq!(core::run("draw", draw).unwrap(), first, "another kernel");
    drop(held);
}

/// The sites in this crate that still make a bare status ([`Error::Status`], "SMLib failed (status
/// n)") for a failure that has no type yet: a set that only shrinks. A failure solidcore-ops types
/// travels as its refusal ([`Error::Refused`]), never as a new status; a site that goes lowers its
/// file's count here (a file that reaches none drops its line). Counted in the crate's code: every
/// use of `Error::Status`, called or point-free (`.map_err(Error::Status)`), but not in comments,
/// match patterns, `*tests.rs` files or the top-level `#[cfg(test)] mod name { .. }` blocks (a
/// `#[cfg(test)]` item of another kind, or a `mod name;` declaration, hides no code).
#[test]
fn status_sites_only_shrink() {
    const SITES: &[(&str, usize)] = &[("core/blend.rs", 2), ("core/ssi.rs", 1)];
    /// The lines of `text` outside its top-level inline test modules (rustfmt closes one with a
    /// `}` alone at the start of a line).
    fn code_lines(text: &str) -> Vec<&str> {
        let lines: Vec<&str> = text.lines().collect();
        let (mut out, mut i) = (Vec::new(), 0);
        while i < lines.len() {
            let next = lines.get(i + 1).copied().unwrap_or("");
            let inline_mod = ["mod ", "pub mod ", "pub(crate) mod "].iter().any(|p| next.starts_with(p)) && next.ends_with(" {");
            if lines[i] == "#[cfg(test)]" && inline_mod {
                i += 2;
                while i < lines.len() && lines[i] != "}" {
                    i += 1;
                }
                i += 1;
                continue;
            }
            out.push(lines[i]);
            i += 1;
        }
        out
    }
    /// The uses of `Error::Status` in `line` that make a status (not a match pattern).
    fn uses(line: &str) -> usize {
        const NAME: &str = "Error::Status";
        line.match_indices(NAME)
            .filter(|(i, _)| {
                let rest = &line[i + NAME.len()..];
                if rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
                    return false;
                }
                let Some(args) = rest.strip_prefix('(') else { return true };
                let after = args.find(')').map_or("", |j| args[j + 1..].trim_start());
                !(after.starts_with("=>") || after.starts_with("if ") || after.starts_with('|'))
            })
            .count()
    }
    fn walk(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<(String, usize)>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                walk(&p, root, out);
                continue;
            }
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if !name.ends_with(".rs") || name.ends_with("tests.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&p).unwrap();
            let n: usize = code_lines(&text).into_iter().filter(|l| !l.trim_start().starts_with("//")).map(uses).sum();
            if n > 0 {
                out.push((p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), n));
            }
        }
    }
    // the counter itself: a point-free use counts, a pattern does not, nor a test module
    assert_eq!(uses("    .map_err(Error::Status)?;"), 1);
    assert_eq!(uses("        Error::Status(s) => s,"), 0);
    assert_eq!(uses("        Err(Error::Status(1001))"), 1);
    let module = "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn b() { Error::Status(1) }\n}\nfn c() {}\n#[cfg(test)]\nmod more_tests;\n#[cfg(test)]\nconst X: u8 = 0;";
    assert_eq!(code_lines(module), ["fn a() {}", "fn c() {}", "#[cfg(test)]", "mod more_tests;", "#[cfg(test)]", "const X: u8 = 0;"]);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    walk(&root, &root, &mut found);
    let expected: Vec<(String, usize)> = SITES.iter().map(|&(f, n)| (f.to_owned(), n)).collect();
    for (file, n) in &found {
        let listed = SITES.iter().find(|(f, _)| f == file).map_or(0, |&(_, m)| m);
        assert!(*n <= listed, "{file} makes {n} bare statuses, {listed} listed: carry the typed refusal (Error::Refused), not a new status");
    }
    assert_eq!(found, expected, "fewer bare statuses than listed: lower the counts in SITES");
}

/// What a passed-on status means is solidcore-ops' to say ([`solidcore_ops::Error`]'s predicates),
/// for the bare status and for the refusal that carries one: the same errors as the numbers this
/// crate's callers compared with, in the same words (RFC 0024 §7.3, #25054).
#[test]
#[allow(deprecated)] // solidcore-ops' bare status is one of the refusals
fn a_status_is_read_by_solidcore_ops_predicates() {
    use solidcore_ops::Error as Ops;
    for code in [1001, 1006, 1007, 1020, 1025, 1040, -1101] {
        for e in [Error::Status(code), Error::Refused(Ops::Status(code))] {
            assert!(e.is_generic_kernel_failure(), "{e:?}");
            assert_eq!(e.is_axis_inside_face(), code == 1025, "{e:?}");
            assert_eq!(e.is_failed_operation(), code == 1001, "{e:?}");
        }
        let words = if code == 1007 { "SMLib rejected the input (SM_ERR_INVALID_INPUT)".to_owned() } else { format!("SMLib failed (status {code})") };
        assert_eq!(Error::Status(code).to_string(), words);
    }
    let typed = [
        Error::Argument,
        Error::NotSolid,
        Error::NoRoom,
        Error::Solidcore("smlib_copy: solidcore failed (status 1001)".into()),
        Error::Rejected { operation: "x", reason: "y" },
        Error::Refused(Ops::NoRoom),
    ];
    for e in typed {
        assert!(!e.is_generic_kernel_failure() && !e.is_axis_inside_face() && !e.is_failed_operation(), "{e:?}");
    }
}

/// Each operand of a boolean tagged as it is and combined (solidcore#3359): the same record, the
/// same numbering and the same history as tagging copies of them and combining those, which
/// copied each operand once more. A cut by a box and by a cylinder, a union and an intersection.
#[test]
fn a_tagged_boolean_is_the_boolean_of_tagged_copies() {
    let plate = Brep::make_box([0.0, 0.0, 0.0], [40.0, 30.0, 6.0]).unwrap();
    let pocket = Brep::make_box([5.0, 5.0, 2.0], [8.0, 6.0, 10.0]).unwrap();
    let bore = Brep::made_core(core::make_cylinder([25.0, 15.0, -1.0], 4.0, 8.0).unwrap());
    let boss = Brep::made_core(core::make_cylinder([30.0, 10.0, 3.0], 3.0, 9.0).unwrap());
    let cases = [
        (&plate, &pocket, BooleanOp::Subtract),
        (&plate, &bore, BooleanOp::Subtract),
        (&plate, &boss, BooleanOp::Union),
        (&plate, &boss, BooleanOp::Intersect),
    ];
    for (a, b, op) in cases {
        let before = a.tagged(0).unwrap().boolean(&b.tagged(1).unwrap(), op).unwrap().unwrap();
        let after = a.boolean_tagged(b, op).unwrap().unwrap();
        assert_eq!(after.to_native_ordered().unwrap(), before.to_native_ordered().unwrap(), "{op:?}");
        assert_eq!(after.history().unwrap(), before.history().unwrap(), "{op:?}");
    }
    // The operands are left as they were: untagged, their records unchanged.
    let plain = Brep::make_box([0.0, 0.0, 0.0], [40.0, 30.0, 6.0]).unwrap();
    assert_eq!(plate.to_native_ordered().unwrap(), plain.to_native_ordered().unwrap());
}

/// A boolean of operands handed over and tagged themselves, with no copy: the same record,
/// numbering and history as the boolean that tags copies of them. Each operand is imported from
/// its record, as a body's form is made for a boolean, once handed over and once read. A cut by a
/// box and by a cylinder, a union and an intersection, with one operand handed over and both.
#[test]
fn a_boolean_of_handed_over_operands_is_the_boolean_of_tagged_copies() {
    let plate = Brep::make_box([0.0, 0.0, 0.0], [40.0, 30.0, 6.0]).unwrap().to_native().unwrap();
    let pocket = Brep::make_box([5.0, 5.0, 2.0], [8.0, 6.0, 10.0]).unwrap().to_native().unwrap();
    let bore = Brep::made_core(core::make_cylinder([25.0, 15.0, -1.0], 4.0, 8.0).unwrap()).to_native().unwrap();
    let boss = Brep::made_core(core::make_cylinder([30.0, 10.0, 3.0], 3.0, 9.0).unwrap()).to_native().unwrap();
    let import = |r| Brep::from_record(r, true).unwrap();
    let cases = [
        (&plate, &pocket, BooleanOp::Subtract),
        (&plate, &bore, BooleanOp::Subtract),
        (&plate, &boss, BooleanOp::Union),
        (&plate, &boss, BooleanOp::Intersect),
    ];
    for (a, b, op) in cases {
        let (ra, rb) = (import(a), import(b));
        let want = ra.boolean_tagged(&rb, op).unwrap().unwrap();
        for (hand_a, hand_b) in [(true, false), (false, true), (true, true)] {
            let (sa, sb) = (import(a), import(b));
            let (sa_before, sb_before) = (sa.to_native().unwrap(), sb.to_native().unwrap());
            let ia = if hand_a { Err(import(a)) } else { Ok(&sa) };
            let ib = if hand_b { Err(import(b)) } else { Ok(&sb) };
            let got = Brep::boolean_tagged_owned(ia, ib, op).unwrap().unwrap();
            assert_eq!(got.to_native_ordered().unwrap(), want.to_native_ordered().unwrap(), "{op:?} {hand_a} {hand_b}");
            assert_eq!(got.history().unwrap(), want.history().unwrap(), "{op:?} {hand_a} {hand_b}");
            // a read operand is left as it was
            assert_eq!(sa.to_native().unwrap(), sa_before, "{op:?}");
            assert_eq!(sb.to_native().unwrap(), sb_before, "{op:?}");
        }
    }
}

/// A union of operands each tagged as it is (solidcore#3359): the same record, numbering and
/// history as the union of tagged copies.
#[test]
fn a_tagged_union_is_the_union_of_tagged_copies() {
    let a = Brep::make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
    let b = Brep::make_box([8.0, 2.0, 2.0], [10.0, 6.0, 6.0]).unwrap();
    let c = Brep::made_core(core::make_cylinder([5.0, 5.0, 9.0], 3.0, 5.0).unwrap());
    let operands = [&a, &b, &c];
    let tagged: Vec<Brep> = operands.iter().enumerate().map(|(i, x)| x.tagged(i).unwrap()).collect();
    let refs: Vec<&Brep> = tagged.iter().collect();
    let before = Brep::union_all(&refs).unwrap();
    let after = Brep::union_all_tagged(&operands).unwrap();
    assert_eq!(after.to_native_ordered().unwrap(), before.to_native_ordered().unwrap());
    assert_eq!(after.history().unwrap(), before.history().unwrap());
}
