//! A design that runs on a kernel of its own (`Document::runs_on`), here the probe, which makes boxes
//! and little else: no body of solidcore's enters it without a word.

use serde_json::{Value, json};
use solidcraft_doc::kernel_stamp::RunsOn;
use solidcraft_kernel::held_kernel::WorkKernel;

use crate::Session;

/// An empty design on the probe.
fn on_the_probe() -> Session {
    let mut s = Session::default();
    let probe = WorkKernel::only(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
    std::sync::Arc::make_mut(&mut s.doc).runs_on = RunsOn::only(probe);
    s
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The design's exact bodies that the probe does not hold.
fn not_the_probes(s: &Session) -> Vec<String> {
    let state = s.model.state();
    let held = |b: &solidcraft_kernel::Body| b.held_body().is_some_and(|h| h.backend().0 == solidcraft_kernel_probe::NAME);
    state.bodies.iter().filter(|b| !b.body.is_mesh() && !held(&b.body)).map(|b| b.name.clone()).collect()
}

/// `id` is refused on the design's own kernel, in words that hold `why`, and leaves no body of
/// another kernel behind.
fn refused(s: &mut Session, id: &str, params: Value, why: &str) {
    let error = s.execute(id, &params).err().map(|e| e.to_string()).unwrap_or_default();
    assert_eq!(not_the_probes(s), Vec::<String>::new(), "{id}: {error}");
    assert!(error.contains("probe") && error.contains(why), "{id}: {error}");
}

fn a_block() -> Value {
    json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"})
}

/// The probe does not mirror: the image is refused, not made from the record by solidcore.
#[test]
fn a_mirror_image_stays_with_the_designs_kernel() {
    let mut s = on_the_probe();
    run(&mut s, "solid.box", a_block());
    refused(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": "YZ"}), "transform");
}

/// A STEP file is read by solidcore, whichever kernel is asked: its body does not enter.
#[test]
fn a_step_files_body_does_not_enter_as_solidcores() {
    let path = std::env::temp_dir().join(format!("solidcraft-own-kernel-{}.step", std::process::id()));
    let mut from = Session::default();
    run(&mut from, "solid.box", a_block());
    let state = from.model.state();
    std::fs::write(&path, solidcraft_kernel::step_export(&[&state.bodies[0].body], "box").unwrap()).unwrap();
    refused(&mut on_the_probe(), "file.insert_step", json!({"path": path.to_string_lossy()}), "solidcore's");
    let _ = std::fs::remove_file(&path);
}

/// Triangles are no kernel's, so a mesh comes in; the exact body Convert Mesh makes of it is
/// solidcore's, and does not.
#[cfg(feature = "mesh-convert")]
#[test]
fn a_converted_mesh_does_not_enter_as_solidcores() {
    let path = std::env::temp_dir().join(format!("solidcraft-own-kernel-{}.stl", std::process::id()));
    let mut from = Session::default();
    run(&mut from, "solid.box", a_block());
    run(&mut from, "file.export", json!({"path": path.to_string_lossy()}));
    let mut s = on_the_probe();
    run(&mut s, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    let mesh = s.model.state().bodies[0].name.clone();
    refused(&mut s, "mesh.convert", json!({"body": mesh}), "solidcore's");
}

/// The sheet of a picked cut face is made on the design's own kernel, also when the window asks for
/// it past a command, as here: solidcore's sheet does not stand in for it. The block is 10 x 20 x
/// 30, cut at half its height.
#[test]
fn a_cut_faces_sheet_is_made_on_the_designs_kernel() {
    let sheet = |runs_on: RunsOn| {
        let mut s = Session::default();
        run(&mut s, "solid.box", a_block());
        run(&mut s, "inspect.section", json!({"plane": "XY", "at": 15}));
        let bounds = s.model.state().bodies[0].body.exact_bounds().unwrap();
        let middle = (bounds.min + bounds.max) * 0.5;
        std::sync::Arc::make_mut(&mut s.doc).runs_on = runs_on;
        let face = s.cut_face_work(&crate::Sel::CutFace { body: "Block".into(), plane: 1, point: middle }).unwrap().run();
        face.map(|face| face.sheet_ready().unwrap().body.face_count())
    };
    assert_eq!(sheet(RunsOn::default()), Ok(1));
    let refused = sheet(on_the_probe().doc.runs_on.clone()).unwrap_err();
    assert!(refused.contains("probe"), "{refused}");
}

/// A chamfer that the design's own kernel refuses as too large, naming 2.5 as the largest that builds,
/// keeps that size in its words, equal, by two distances or by an angle: solidcore, whose search would
/// name one it built, is not asked about another kernel's body.
#[test]
fn a_chamfer_too_large_for_the_designs_kernel_keeps_the_size_it_names() {
    use solidcraft_kernel::api::{BackendError, BackendId, ChamferSide, FirstFace, HeldBody, HeldKernel, Primitive, Vec3};
    use std::sync::Arc;
    type Made = Option<Result<Arc<dyn HeldBody>, BackendError>>;
    /// The probe, refusing every chamfer as too large with 2.5 as the largest that builds.
    #[derive(Debug)]
    struct NarrowChamfers;
    fn too_large() -> Made {
        Some(Err(BackendError::TooLarge { why: "the chamfer leaves its face".into(), largest: Some(2.5) }))
    }
    impl HeldKernel for NarrowChamfers {
        fn backend(&self) -> BackendId {
            BackendId(solidcraft_kernel_probe::NAME)
        }
        fn primitive(&self, p: &Primitive) -> Made {
            solidcraft_kernel_probe::ProbeKernel.primitive(p)
        }
        fn chamfer_carrying_face(&self, _: &dyn HeldBody, _: &[Vec3], _: f64) -> Made {
            too_large()
        }
        fn chamfer_sides_carrying_face(&self, _: &dyn HeldBody, _: &[Vec3], _: f64, _: ChamferSide, _: FirstFace) -> Made {
            too_large()
        }
    }
    let mut s = Session::default();
    std::sync::Arc::make_mut(&mut s.doc).runs_on = RunsOn::only(WorkKernel::only(Arc::new(NarrowChamfers)));
    run(&mut s, "solid.box", a_block());
    let edges = json!([[5, 0, 30]]);
    for sides in [
        json!({"edges": edges, "distance": 5}),
        json!({"edges": edges, "distance": 5, "distance2": 4}),
        json!({"edges": edges, "distance": 5, "angle": 45}),
    ] {
        let refused = s.execute("solid.chamfer", &sides).unwrap_err().to_string();
        assert!(refused.contains("the chamfer leaves its face; the largest distance that fits is 2.5 mm"), "{sides}: {refused}");
        assert!(!refused.contains("fails otherwise"), "{sides}: {refused}");
    }
}

/// Shell to the outside on a kernel without the shell that ends in a step where a wall runs smoothly
/// into the opened face: it refuses where the wall would run out thin or stand over the opening, and
/// the design stays as it was. A smaller round, whose wall is whole without that shell, builds. The
/// parts are those of `shell_opening_regressions.rs`; the loopback stands in for the other kernel, so
/// this runs only in a build with it.
#[cfg(feature = "kernel-loopback")]
#[test]
fn a_shell_that_would_leave_a_wall_thin_is_refused_on_another_kernel() {
    let shelled = |commands: &[(&str, Value)], shell: Value| {
        let mut s = Session::default();
        let loopback = WorkKernel::only(std::sync::Arc::new(solidcraft_kernel::loopback::LoopbackKernel));
        std::sync::Arc::make_mut(&mut s.doc).runs_on = RunsOn::only(loopback);
        for (id, params) in commands {
            run(&mut s, id, params.clone());
        }
        let before = s.doc.to_json();
        let refused = s.execute("solid.shell", &shell).err().map(|e| e.to_string());
        assert_eq!(s.doc.to_json() == before, refused.is_some(), "only a shell that builds changes the design");
        refused.unwrap_or_default()
    };
    let rounded = |[l, w, h]: [f64; 3], radius: f64| {
        [("solid.box", json!({"length": l, "width": w, "height": h})), ("solid.fillet", json!({"edges": [[l / 2.0, 0, h]], "radius": radius}))]
    };
    let shell = |face: [f64; 3], thickness: f64| json!({"faces": [face], "thickness": thickness, "direction": "outside"});
    let block = [100.0, 75.0, 40.0];
    let thin = shelled(&rounded(block, 12.0), shell([50.0, 40.0, 40.0], 2.0));
    assert!(thin.contains("run out thin toward the opening") && thin.contains("can't build it whole yet"), "{thin}");
    assert_eq!(shelled(&rounded(block, 4.0), shell([50.0, 40.0, 40.0], 2.0)), "");
    let near = 2.4 * (1.0 - 0.5_f64.sqrt());
    let over = shelled(&rounded([30.0, 22.5, 12.0], 2.4), shell([15.0, near, 12.0 - near], 0.6));
    assert!(over.contains("stand over the opening") && over.contains("can't build it whole yet"), "{over}");
    let boss = [
        ("solid.box", json!({"length": 30, "width": 22.5, "height": 6})),
        ("solid.cylinder", json!({"base": [15, 11.25, 6], "radius": 5.25, "height": 9, "axis": [0, 0, 1], "operation": "join"})),
        ("solid.fillet", json!({"edges": [[20.25, 11.25, 6]], "radius": 2.25})),
    ];
    let over = shelled(&boss, shell([2.0, 2.0, 6.0], 1.5));
    assert!(over.contains("can't build it whole yet"), "{over}");
}

/// A round that does not fit with the fit Reduce, on a kernel whose rounds nothing searches a smaller
/// radius for yet: refused saying so before the kernel's own reason, and the design stays as it was.
/// In a design on solidcore the same round is reduced. One round is refused as too large: 10 along
/// both upright edges of an end 15 wide, where 7.5 is the full round. The other fails, as it would
/// swallow a boss 2.5 from the step's foot it runs along (`fillet_reduce_failed.rs`). The loopback
/// stands in for the other kernel, so this runs only in a build with it.
#[cfg(feature = "kernel-loopback")]
#[test]
fn a_reduced_fillet_says_that_another_kernel_has_none_yet() {
    let rounded = |runs_on: RunsOn, commands: &[(&str, Value)], round: &Value| {
        let mut s = Session::default();
        std::sync::Arc::make_mut(&mut s.doc).runs_on = runs_on;
        for (id, params) in commands {
            run(&mut s, id, params.clone());
        }
        let before = s.doc.to_json();
        let made = s.execute("solid.fillet", round);
        assert_eq!(s.doc.to_json() == before, made.is_err(), "a refused round leaves the design as it was");
        made.map(|out| out["radius_applied"].as_f64()).map_err(|e| e.to_string())
    };
    let end = [("solid.box", json!({"length": 80, "width": 15, "height": 20}))];
    let boss = [
        ("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "A"})),
        ("solid.box", json!({"corner": [0, 0, 20], "length": 40, "width": 10, "height": 10, "operation": "join", "targets": ["A"]})),
        ("solid.cylinder", json!({"base": [20, 12, 20], "axis": [0, 0, 1], "radius": 0.5, "height": 2, "operation": "join", "targets": ["A"]})),
    ];
    let cases = [
        (&end[..], json!({"edges": [[80, 0, 10], [80, 15, 10]], "radius": 10, "fit": "reduce"}), 7.49..7.51),
        (&boss[..], json!({"edges": [[5, 10, 20]], "radius": 3, "fit": "reduce"}), 2.49..2.5),
    ];
    for (commands, round, fits) in cases {
        let reduced = rounded(RunsOn::default(), commands, &round);
        assert!(matches!(reduced, Ok(Some(r)) if fits.contains(&r)), "{reduced:?}");
        let loopback = WorkKernel::only(std::sync::Arc::new(solidcraft_kernel::loopback::LoopbackKernel));
        let Err(refused) = rounded(RunsOn::only(loopback), commands, &round) else { panic!("built on another kernel: {round}") };
        let (_, own) = refused.split_once("Reduce isn't available in this design yet: ").unwrap_or_else(|| panic!("{refused}"));
        assert!(!own.is_empty(), "the kernel's own reason follows: {refused}");
    }
}
