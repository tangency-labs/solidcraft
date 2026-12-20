//! What an evaluation costs after an edit at the end of a large design: the features before
//! the edit are reused, so the edit's cost must not grow with the bodies and imported files
//! the design already holds. A sketch on a fixed plane once moved every body of every placed
//! component into its frame, and every evaluation wrote every imported STEP file out again to
//! fingerprint it, so each sketch command took longer the more parts were inserted.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use cad_values::{Plane, Vec2, Vec3};
use solidcraft_kernel as kernel;
use solidcraft_sketch::Sketch;

use crate::eval::{
    DESIGN_LEN, ImportDigests, PlacementReads, Value, body_world, fingerprint, hash_feature_json, hash_placement, param_names, placement_digest,
};
use crate::*;

/// Work counted on this thread: bodies moved, STEP/mesh contents digested, joint faces and bodies
/// measured, bodies searched for by name, features searched for by id, bodies a cut (or
/// intersect) ran its booleans on, bodies searched for the cylinder a tap marking lies on,
/// bodies whose faces a tapped hole read for its wall, intersects run to find a pattern's copies
/// that cut nothing, the tools a cut of many tools is made with (one when they are cut in one
/// go), unions run to tell the tools of a cut apart, face surfaces classified for a hole's
/// direction, joins made of bodies that are all apart without running the kernel's union, the
/// holes whose tools were built (not moved from another copy's), the imported files read for an
/// import feature, the tight boxes the kernel was asked for, the flats of sheets made from
/// surfaces laid out (their pieces cut), the blends the kernel was asked for, the searches for
/// the radius that fits, the meshes a cam's profile was read from, and the kernel's point
/// classifications a pattern's copies were probed with, and the bodies a hole's points were
/// classified in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Counts {
    pub moved: usize,
    pub digested: usize,
    pub imports_read: usize,
    /// Imported files handed to worker threads to be read ahead of the timeline
    /// ([`super::parallel::prefetch_imports`]), counted on the thread that hands them out.
    pub imports_prefetched: usize,
    pub cam_meshes: usize,
    pub mesh_digested: usize,
    pub joint_faces: usize,
    pub faces_at: usize,
    /// Measurements [`ModelBody::edge_measures`] made of a body's edges (`model.edges`).
    pub edge_measures: usize,
    /// Kernel asks [`ModelBody::smooth_edges`] made for the edges it did not know yet.
    pub smooth_edges: usize,
    /// Stored edge names looked up by [`crate::name_lookup::locate_projected_edge`].
    pub edge_lookups: usize,
    pub measures: usize,
    pub body_searches: usize,
    /// Bodies walked to tell what a feature changed of them ([`crate::eval::placement_reuse`]'s proof).
    pub placement_body_walks: usize,
    pub feature_searches: usize,
    pub cut: usize,
    pub cylinder_search: usize,
    pub tapped_wall: usize,
    /// Faces of those bodies whose extent the hole read from the body's mesh.
    pub tapped_wall_faces: usize,
    pub miss_intersects: usize,
    pub cut_tools: usize,
    pub apart_unions: usize,
    pub surfaces: usize,
    pub flats: usize,
    pub joined_apart: usize,
    pub kept_checks: usize,
    pub detached_checks: usize,
    pub reused_checks: usize,
    /// Builds a live preview recorded under off that an `each_feature` evaluation took and only
    /// checked ([`super::UncheckedBuild`]).
    pub unchecked_builds_taken: usize,
    pub thread_cuts: usize,
    pub thread_face_moves: usize,
    pub grouped_thread_fallbacks: usize,
    pub hole_tools: usize,
    pub run_on_probes: usize,
    /// Bodies a hole moved into its own frame to measure their box there ([`super::hole_run_on`]).
    pub run_on_frames: usize,
    /// Kernel intersection booleans run by [`super::hole_run_on_clearing`].
    pub run_on_intersects: usize,
    pub tight_boxes: usize,
    pub blends: usize,
    pub fit_searches: usize,
    pub classifications: usize,
    pub hole_points: usize,
    /// Contact tests a join made to find which bodies its tool meets.
    pub contact_tests: usize,
    /// Kernel union calls (`union` or `union_all`) made by `join`.
    pub join_unions: usize,
    /// Per-step placement joint solves made while stepping a `CapturePosition` timeline.
    pub step_joint_solves: usize,
    /// Steps of an evaluation with driven dimensions that evaluated the parameters again
    /// ([`super::DrivenStep`]).
    pub driven_step_evals: usize,
    /// Features whose change worked out ahead of the timeline ([`super::parallel::prefetch_components`])
    /// the timeline took.
    pub prefetched_taken: usize,
    /// Historical states whose bodies `Model::release_left` had to scan.
    pub release_states_scanned: usize,
    /// Timelines mapped to find the component of a body's feature ([`super::FeatureComponents`]).
    pub feature_maps: usize,
    /// Prior feature states whose bodies `Model::evaluate` read to know which solids they hold
    /// before letting go of a superseded body's forms.
    pub held_states_read: usize,
    /// Expressions read to tell whether they are just a number ([`crate::expr::is_literal`]).
    pub literal_reads: usize,
    /// Parameter values a refingerprint worked out afresh, not taken from the evaluation
    /// ([`super::Model::refingerprint_from`]).
    pub refingerprint_values: usize,
    /// Bodies whose edges a blend's pick was measured against ([`super::edge_within_reach`],
    /// [`super::edge_through`]).
    pub edge_searches: usize,
}

thread_local! {
    static COUNTS: Cell<Counts> = const {
        Cell::new(Counts {
            moved: 0,
            digested: 0,
            imports_read: 0,
            imports_prefetched: 0,
            cam_meshes: 0,
            mesh_digested: 0,
            joint_faces: 0,
            faces_at: 0,
            edge_measures: 0,
            smooth_edges: 0,
            edge_lookups: 0,
            measures: 0,
            body_searches: 0,
            placement_body_walks: 0,
            feature_searches: 0,
            cut: 0,
            cylinder_search: 0,
            tapped_wall: 0,
            tapped_wall_faces: 0,
            miss_intersects: 0,
            cut_tools: 0,
            apart_unions: 0,
            surfaces: 0,
            flats: 0,
            joined_apart: 0,
            kept_checks: 0,
            detached_checks: 0,
            reused_checks: 0,
            unchecked_builds_taken: 0,
            thread_cuts: 0,
            thread_face_moves: 0,
            grouped_thread_fallbacks: 0,
            hole_tools: 0,
            run_on_probes: 0,
            run_on_frames: 0,
            run_on_intersects: 0,
            tight_boxes: 0,
            blends: 0,
            fit_searches: 0,
            classifications: 0,
            hole_points: 0,
            contact_tests: 0,
            join_unions: 0,
            step_joint_solves: 0,
            driven_step_evals: 0,
            prefetched_taken: 0,
            release_states_scanned: 0,
            feature_maps: 0,
            held_states_read: 0,
            literal_reads: 0,
            refingerprint_values: 0,
            edge_searches: 0,
        })
    };
}

pub(crate) fn count(f: impl FnOnce(&mut Counts)) {
    COUNTS.with(|c| {
        let mut n = c.get();
        f(&mut n);
        c.set(n);
    });
}

thread_local! {
    static WRITTEN: Cell<usize> = const { Cell::new(0) };
}

/// A feature written out on this thread to be fingerprinted.
pub(super) fn count_written() {
    WRITTEN.with(|c| c.set(c.get() + 1));
}

/// The features `f` writes out on this thread to fingerprint them.
fn written(f: impl FnOnce()) -> usize {
    WRITTEN.with(|c| c.set(0));
    f();
    WRITTEN.with(Cell::get)
}

thread_local! {
    static BODY_CLONES: Cell<usize> = const { Cell::new(0) };
}

/// Zero-sized marker carried on [`ModelBody`] under tests so every `ModelBody::clone` increments
/// `BODY_CLONES` without altering [`Counts`] assertions in unrelated cost tests.
#[derive(Debug, Default)]
pub(super) struct CountedBodyClone;

impl Clone for CountedBodyClone {
    fn clone(&self) -> Self {
        BODY_CLONES.with(|c| c.set(c.get() + 1));
        Self
    }
}

/// Run `f` and return its result alongside the number of [`ModelBody`] clones made on this thread.
fn body_clones<R>(f: impl FnOnce() -> R) -> (R, usize) {
    BODY_CLONES.with(|c| c.set(0));
    let result = f();
    (result, BODY_CLONES.with(Cell::get))
}

thread_local! {
    static PLAN_MESHES: Cell<usize> = const { Cell::new(0) };
}

/// A display plan evaluated into a mesh on this thread by [`ModelBody::plan_mesh_at`].
pub(super) fn count_plan_mesh() {
    PLAN_MESHES.with(|c| c.set(c.get() + 1));
}

/// Run `f` and return its result alongside the display plans [`ModelBody::plan_mesh_at`]
/// evaluated into a mesh on this thread while it ran.
fn plan_meshes<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let before = PLAN_MESHES.with(Cell::get);
    let result = f();
    (result, PLAN_MESHES.with(Cell::get) - before)
}

thread_local! {
    static PLANNED_MESHES: Cell<usize> = const { Cell::new(0) };
}

/// A reference mesh made on this thread from the display plan made already, the body not planned
/// again for it.
pub(super) fn count_planned_mesh() {
    PLANNED_MESHES.with(|c| c.set(c.get() + 1));
}

/// Run `f` and return its result alongside the reference meshes made on this thread while it ran
/// from a display plan made already.
pub(super) fn planned_meshes<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let before = PLANNED_MESHES.with(Cell::get);
    let result = f();
    (result, PLANNED_MESHES.with(Cell::get) - before)
}

thread_local! {
    static EVAL_KEYS: Cell<usize> = const { Cell::new(0) };
}

/// A feature's cache key worked out on this thread ([`super::EvalKey`]).
pub(super) fn count_eval_key() {
    EVAL_KEYS.with(|c| c.set(c.get() + 1));
}

/// Run `f` and return its result alongside the cache keys worked out on this thread while it ran.
fn eval_keys<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let before = EVAL_KEYS.with(Cell::get);
    let result = f();
    (result, EVAL_KEYS.with(Cell::get) - before)
}

/// A search on this thread through all of a design's features for one.
pub(crate) fn count_feature_search() {
    count(|c| c.feature_searches += 1);
}

/// An expression read on this thread to tell whether it is just a number.
pub(crate) fn count_literal_read() {
    count(|c| c.literal_reads += 1);
}

/// Parameter values worked out afresh on this thread to fingerprint results again.
pub(crate) fn count_refingerprint_values() {
    count(|c| c.refingerprint_values += 1);
}

/// The flat of a sheet made from surfaces laid out on this thread: its pieces cut.
pub(crate) fn count_flat() {
    count(|c| c.flats += 1);
}

/// The searches `f` makes on this thread through all features or all bodies.
fn searched(f: impl FnOnce()) -> usize {
    let n = counted(f);
    n.feature_searches + n.body_searches
}

thread_local! {
    /// Models digested on this thread for the cache keys of the features that start from them
    /// ([`super::ModelState::digest`]). Kept apart from [`Counts`]: digesting a model the first
    /// time a feature starts from it is no work the tests of [`Counts`] weigh.
    static STATE_DIGESTS: Cell<usize> = const { Cell::new(0) };
}

/// Counts one model digested on this thread.
pub(crate) fn count_state_digest() {
    STATE_DIGESTS.with(|c| c.set(c.get() + 1));
}

/// The models `f` digested on this thread.
fn state_digests_in(f: impl FnOnce()) -> usize {
    let before = STATE_DIGESTS.with(Cell::get);
    f();
    STATE_DIGESTS.with(Cell::get) - before
}

/// The work `f` does on this thread.
pub(crate) fn counted(f: impl FnOnce()) -> Counts {
    COUNTS.with(|c| c.set(Counts::default()));
    f();
    COUNTS.with(Cell::get)
}

/// Run `f` while measuring its [`Counts`] without modifying this thread's outer counters.
pub(crate) fn measure<R>(f: impl FnOnce() -> R) -> (R, Counts) {
    let saved = COUNTS.with(|c| c.replace(Counts::default()));
    struct Restore(Counts);
    impl Drop for Restore {
        fn drop(&mut self) {
            COUNTS.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(saved);
    let r = f();
    let delta = COUNTS.with(Cell::get);
    (r, delta)
}

/// Add `delta` to this thread's [`Counts`].
pub(crate) fn add(delta: Counts) {
    let Counts {
        moved,
        digested,
        imports_read,
        imports_prefetched,
        cam_meshes,
        mesh_digested,
        joint_faces,
        faces_at,
        edge_measures,
        smooth_edges,
        edge_lookups,
        measures,
        body_searches,
        placement_body_walks,
        feature_searches,
        cut,
        cylinder_search,
        tapped_wall,
        tapped_wall_faces,
        miss_intersects,
        cut_tools,
        apart_unions,
        surfaces,
        flats,
        joined_apart,
        kept_checks,
        detached_checks,
        reused_checks,
        unchecked_builds_taken,
        thread_cuts,
        thread_face_moves,
        grouped_thread_fallbacks,
        hole_tools,
        run_on_probes,
        run_on_frames,
        run_on_intersects,
        tight_boxes,
        blends,
        fit_searches,
        classifications,
        hole_points,
        contact_tests,
        join_unions,
        step_joint_solves,
        driven_step_evals,
        prefetched_taken,
        release_states_scanned,
        feature_maps,
        held_states_read,
        literal_reads,
        refingerprint_values,
        edge_searches,
    } = delta;
    count(|c| {
        c.moved += moved;
        c.digested += digested;
        c.imports_read += imports_read;
        c.imports_prefetched += imports_prefetched;
        c.cam_meshes += cam_meshes;
        c.mesh_digested += mesh_digested;
        c.joint_faces += joint_faces;
        c.faces_at += faces_at;
        c.edge_measures += edge_measures;
        c.smooth_edges += smooth_edges;
        c.edge_lookups += edge_lookups;
        c.measures += measures;
        c.body_searches += body_searches;
        c.placement_body_walks += placement_body_walks;
        c.feature_searches += feature_searches;
        c.cut += cut;
        c.cylinder_search += cylinder_search;
        c.tapped_wall += tapped_wall;
        c.tapped_wall_faces += tapped_wall_faces;
        c.miss_intersects += miss_intersects;
        c.cut_tools += cut_tools;
        c.apart_unions += apart_unions;
        c.surfaces += surfaces;
        c.flats += flats;
        c.joined_apart += joined_apart;
        c.kept_checks += kept_checks;
        c.detached_checks += detached_checks;
        c.reused_checks += reused_checks;
        c.unchecked_builds_taken += unchecked_builds_taken;
        c.thread_cuts += thread_cuts;
        c.thread_face_moves += thread_face_moves;
        c.grouped_thread_fallbacks += grouped_thread_fallbacks;
        c.hole_tools += hole_tools;
        c.run_on_probes += run_on_probes;
        c.run_on_frames += run_on_frames;
        c.run_on_intersects += run_on_intersects;
        c.tight_boxes += tight_boxes;
        c.blends += blends;
        c.fit_searches += fit_searches;
        c.classifications += classifications;
        c.hole_points += hole_points;
        c.contact_tests += contact_tests;
        c.join_unions += join_unions;
        c.step_joint_solves += step_joint_solves;
        c.driven_step_evals += driven_step_evals;
        c.prefetched_taken += prefetched_taken;
        c.release_states_scanned += release_states_scanned;
        c.feature_maps += feature_maps;
        c.held_states_read += held_states_read;
        c.literal_reads += literal_reads;
        c.refingerprint_values += refingerprint_values;
        c.edge_searches += edge_searches;
    });
}

#[test]
fn joint_face_measurements_are_shared_across_motion_samples_and_snap_kinds() {
    use crate::joints::{Joint, JointKind, JointOrigin, Snap, XRef};
    let mut doc = Document::new("joint face work");
    let part = doc.add_component(Some("Crank"), 0).unwrap();
    let occurrence = doc.occurrences.iter_mut().find(|o| o.component == part).unwrap();
    occurrence.grounded = false;
    let occurrence = occurrence.id;
    let id = doc
        .add_feature(
            FeatureKind::Cylinder {
                base: point_expr(Vec3::ZERO),
                axis: crate::dir_expr(Vec3::Z),
                radius: "2".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            None,
        )
        .unwrap();
    doc.feature_mut(id).unwrap().component = part;
    let unrelated = doc.add_component(Some("Unconnected"), 0).unwrap();
    blocks_with_cuts(&mut doc, unrelated, 8, 0);
    let mut model = Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let pick = Vec3::new(0.0, 0.0, 10.0);
    let face = joints::face_name_at(&doc, &state, part, pick, false).unwrap();
    doc.assembly.joints.push(Joint {
        id: 100,
        name: "Pivot".into(),
        kind: JointKind::Revolute,
        a: JointOrigin::new(0, Snap::Frame { origin: pick, z: Vec3::Z, x: Some(Vec3::X) }),
        b: JointOrigin::new(occurrence, Snap::FaceCenter { pick, face: None, x: Some(XRef::Dir(Vec3::X)) }),
        values: vec![0.0],
        limits: Vec::new(),
        flip: true,
        offset: 0.0,
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        offset_xy: [0.0; 2],
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        dynamics: Vec::new(),
    });
    // One body supplies both old nearest-face snaps and persistent named-face snaps.
    // A scratch model shares its measurements, even though each sample changes the pose.
    let snapshot = model.clone();
    let work = counted(|| {
        for name in [None, Some(face)] {
            doc.assembly.joints[0].b.snap = Snap::FaceCenter { pick, face: name, x: Some(XRef::Dir(Vec3::X)) };
            for k in 0..145 {
                let angle = (k as f64 * 2.5).to_radians();
                doc.assembly.joints[0].values[0] = angle;
                let solution = joints::solve(&doc, &snapshot.state());
                assert!(solution.errors.is_empty() && solution.conflicts.is_empty(), "{solution:?}");
                let point = apply_point(&solution.world[&occurrence], Vec3::new(5.0, 0.0, 10.0));
                assert!(point.dist(Vec3::new(5.0 * angle.det_cos(), 5.0 * angle.det_sin(), 10.0)) < 1e-9);
                doc.apply_joint_solution(&solution);
            }
        }
    });
    assert_eq!(work.joint_faces, 1, "pose-only samples must not remeasure unchanged faces: {work:?}");
    let warm = counted(|| {
        let solution = joints::solve(&doc, &state);
        assert!(solution.errors.is_empty() && solution.conflicts.is_empty());
    });
    assert_eq!(warm.feature_searches, 0, "finding cached joint frames must not search the timeline for every body");

    // Editing geometry creates a fresh measurement without changing a retained snapshot.
    let FeatureKind::Cylinder { height, .. } = &mut doc.feature_mut(id).unwrap().kind else { panic!("cylinder") };
    *height = "12".into();
    model.evaluate(&doc);
    let origin = &doc.assembly.joints[0].b;
    let work = counted(|| {
        let changed = joints::resolve_origin(&doc, &model.state(), origin).unwrap();
        let retained = joints::resolve_origin(&doc, &snapshot.state(), origin).unwrap();
        assert!((changed[3][2] - 12.0).abs() < 1e-9);
        assert!((retained[3][2] - 10.0).abs() < 1e-9);
    });
    assert_eq!(work.joint_faces, 1, "only the edited body must be measured: {work:?}");
}

#[test]
fn joint_face_measurements_never_follow_a_replaced_body_or_stale_offset() {
    use crate::joints::{JointOrigin, Snap};
    let mut doc = Document::new("replaced joint geometry");
    let mut state = ModelState::default();
    state.bodies.push(ModelBody::new("Pin".into(), kernel::cylinder(Vec3::ZERO, Vec3::Z, 2.0, 10.0).unwrap(), 0));
    let origin = JointOrigin::new(0, Snap::FaceCenter { pick: Vec3::new(0.0, 0.0, 10.0), face: None, x: None });
    let work = counted(|| {
        joints::resolve_origin(&doc, &state, &origin).unwrap();
    });
    assert_eq!(work.joint_faces, 1);
    let retained = state.clone();
    // Body is public; a clone's old measurement must never mask a direct replacement.
    state.bodies[0].body = kernel::cylinder(Vec3::ZERO, Vec3::Z, 2.0, 12.0).unwrap();
    let changed = joints::resolve_origin(&doc, &state, &origin).unwrap();
    assert!((changed[3][2] - 12.0).abs() < 1e-9);
    let work = counted(|| {
        let old = joints::resolve_origin(&doc, &retained, &origin).unwrap();
        assert!((old[3][2] - 10.0).abs() < 1e-9);
        doc.body_offsets.insert("Pin".into(), rigid(Vec3::new(0.0, 0.0, 1.0), Vec3::ZERO, Vec3::Z, 0.0));
        let moved = joints::resolve_origin(&doc, &retained, &origin).unwrap();
        assert!((moved[3][2] - 11.0).abs() < 1e-9);
    });
    assert_eq!(work.joint_faces, 0, "offsets are applied after the shared face measurements");
}

/// A parameter sweep resolves every joint origin of the design at each value (#28891): one
/// resolver groups the bodies by component once, where `resolve_origin` searches every body of
/// the model, and the timeline for each, for every origin. Same frames to the bit, same errors.
#[test]
fn origin_resolver_matches_resolve_origin_without_searching_the_timeline_per_origin() {
    use crate::joints::{JointOrigin, OriginResolver, Snap};
    let mut doc = Document::new("many parts");
    let mut parts = Vec::new();
    for k in 0..6 {
        let part = doc.add_component(Some(&format!("Part {k}")), 0).unwrap();
        blocks_with_cuts(&mut doc, part, 3, 1);
        parts.push((part, doc.occurrences.iter().find(|o| o.component == part).unwrap().id));
    }
    blocks_with_cuts(&mut doc, 0, 20, 0);
    parts.push((0, 0));
    // Faces and edges picked on, beside and far from each part's blocks (one not finite), a
    // point, a face name that is gone and an occurrence that is gone.
    let mut origins = Vec::new();
    for &(part, occ) in &parts {
        let y = 100.0 * part as f64;
        for pick in [Vec3::new(5.0, y + 5.0, 4.0), Vec3::new(25.0, y + 5.0, 0.0), Vec3::new(1e6, y, 0.0), Vec3::new(f64::NAN, y, 0.0)] {
            origins.push(JointOrigin::new(occ, Snap::FaceCenter { pick, face: None, x: None }));
            origins.push(JointOrigin::new(occ, Snap::Edge { pick, edge: None, face: None, corner: None, axis: None }));
        }
        origins.push(JointOrigin::new(occ, Snap::Point { point: Vec3::new(1.0, y, 2.0), z: None, x: None }));
        origins.push(JointOrigin::new(occ, Snap::FaceCenter { pick: Vec3::new(5.0, y + 5.0, 4.0), face: Some("gone".into()), x: None }));
    }
    origins.push(JointOrigin::new(9999, Snap::FaceCenter { pick: Vec3::ZERO, face: None, x: None }));
    let same = |a: &Result<Mat>, b: &Result<Mat>| match (a, b) {
        (Ok(a), Ok(b)) => a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| x.to_bits() == y.to_bits()),
        (Err(a), Err(b)) => a.to_string() == b.to_string(),
        _ => false,
    };
    // Each way on its own evaluation, so that neither reads frames the other kept.
    let (mut old_model, mut new_model) = (Model::new(), Model::new());
    old_model.evaluate(&doc);
    new_model.evaluate(&doc);
    let (old_st, new_st) = (old_model.state(), new_model.state());
    let old: Vec<_> = origins.iter().map(|o| joints::resolve_origin(&doc, &old_st, o)).collect();
    let resolver = OriginResolver::new(&doc, &new_st);
    let new: Vec<_> = origins.iter().map(|o| resolver.resolve(o)).collect();
    for ((o, a), b) in origins.iter().zip(&old).zip(&new) {
        assert!(same(a, b), "{o:?}: {a:?} against {b:?}");
    }
    assert!(old.iter().filter(|r| r.is_ok()).count() > 20 && old.iter().filter(|r| r.is_err()).count() > 5, "{old:?}");
    // Once the frames are kept, the old way still searches the timeline for every body of the
    // model for each origin on a body; the resolver not once.
    let found: Vec<_> = origins.iter().zip(&old).filter(|(o, r)| r.is_ok() && !matches!(o.snap, Snap::Point { .. })).map(|(o, _)| o).collect();
    let before = counted(|| {
        for o in &found {
            let _ = joints::resolve_origin(&doc, &old_st, o);
        }
    });
    let resolver = OriginResolver::new(&doc, &old_st);
    let after = counted(|| {
        for o in &found {
            let _ = resolver.resolve(o);
        }
    });
    assert!(before.feature_searches >= found.len() * old_st.bodies.len(), "{before:?}");
    assert_eq!(after.feature_searches, 0, "{after:?}");
}

/// Every solve of a drag resolves its edge origins again: they share the joint faces' one
/// measurement, as a face origin does, instead of tessellating the whole body each time.
#[test]
fn an_edge_origin_measures_its_faces_once() {
    use crate::joints::{JointOrigin, Snap};
    let doc = Document::new("edge origin");
    let mut state = ModelState::default();
    state.bodies.push(ModelBody::new("Block".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap(), 0));
    let pick = Vec3::new(5.0, 0.0, 10.0);
    let origin = JointOrigin::new(0, Snap::Edge { pick, edge: None, face: None, corner: None, axis: None });
    let work = counted(|| {
        for _ in 0..8 {
            let frame = joints::resolve_origin(&doc, &state.clone(), &origin).unwrap();
            assert!(apply_point(&frame, Vec3::ZERO).dist(pick) < 1e-9);
        }
    });
    assert_eq!(work.joint_faces, 1, "a solve must not measure the faces again: {work:?}");
}

/// The summed area of `body`'s faces as [`ModelBody::faces_at`] measures them at `tol`.
fn measured_area(body: &ModelBody, tol: f64) -> f64 {
    body.faces_at(tol).unwrap().iter().map(|f| f.area).sum()
}

/// The viewport asks which faces a feature changed at every rebuild of its highlight: a body's
/// faces are measured once per geometry and tolerance, snapshots share the measurement, and a
/// replaced body never answers with the old one.
#[test]
fn face_measurements_are_made_once_per_body_and_tolerance() {
    let mut state = ModelState::default();
    state.bodies.push(ModelBody::new("Block".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap(), 0));
    let snapshot = state.clone();
    let work = counted(|| {
        for _ in 0..8 {
            assert_eq!(state.bodies[0].faces_at(0.01).unwrap().len(), 6);
            assert!((measured_area(&state.bodies[0], 0.01) - 2200.0).abs() < 1e-6);
            assert!((measured_area(&snapshot.bodies[0], 0.01) - 2200.0).abs() < 1e-6);
        }
    });
    assert_eq!(work.faces_at, 1, "every rebuild and every snapshot shares one measurement: {work:?}");

    // Another tolerance is another measurement, kept beside the first.
    let work = counted(|| {
        for tol in [0.02, 0.01, 0.02, 0.01] {
            assert!((measured_area(&state.bodies[0], tol) - 2200.0).abs() < 1e-6);
        }
    });
    assert_eq!(work.faces_at, 1, "{work:?}");

    // Body is public; a clone's old measurement must never mask a direct replacement.
    state.bodies[0].body = kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let work = counted(|| {
        for _ in 0..3 {
            assert!((measured_area(&state.bodies[0], 0.01) - 600.0).abs() < 1e-6);
            assert!((measured_area(&snapshot.bodies[0], 0.01) - 2200.0).abs() < 1e-6);
        }
    });
    assert_eq!(work.faces_at, 1, "only the replaced body is measured, and the snapshot keeps its own: {work:?}");
}

/// Face measurements take any tolerance and stay bounded: a hostile tolerance answers as the
/// uncached measurement does, a body keeps [`super::FACES_KEPT`] measurements however many
/// tolerances it is asked at, and a dropped one is made again with the same answer.
#[test]
fn face_measurements_are_bounded_and_take_any_tolerance() {
    let body = ModelBody::new("Block".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap(), 0);
    for tol in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 0.0, 1e300] {
        let direct = body.body.faces(tol).map(|faces| faces.len()).map_err(|e| e.to_string());
        for _ in 0..2 {
            let cached = body.faces_at(tol).map(|faces| faces.len()).map_err(|e| e.to_string());
            assert_eq!(cached, direct, "tolerance {tol}");
        }
    }
    for k in 1..=3 * super::FACES_KEPT {
        assert_eq!(body.faces_at(k as f64 * 1e-3).unwrap().len(), 6);
    }
    assert_eq!(body.faces.lock().unwrap().len(), super::FACES_KEPT, "the measurements kept are bounded");
    let work = counted(|| {
        assert!((measured_area(&body, 1e-3) - 2200.0).abs() < 1e-6);
        assert!((measured_area(&body, 1e-3) - 2200.0).abs() < 1e-6);
    });
    assert_eq!(work.faces_at, 1, "a dropped measurement is made again, once: {work:?}");
}

/// `model.edges` measures a body's edges once per geometry and tolerance (#29328): every call
/// answers what measuring them again answers, bit for bit, errors included; snapshots share the
/// measurement, and a replaced body is measured anew.
mod edge_measures {
    use super::*;

    /// What `model.edges` measured on every call before: [`kernel::Body::edges`], then each
    /// edge's `mid` and `length` on its exact curve where the kernel gives one, from
    /// `arc_length` and `point_at_arc_length` called one after the other. `Debug` of an `f64`
    /// round-trips, so equal text is equal bits.
    fn measured_again(body: &kernel::Body, tol: f64) -> std::result::Result<String, String> {
        let exact = |index: usize| -> Option<(Vec3, f64)> {
            let exact = body.edge_exact(index)?;
            let interval = Some(exact.interval);
            let curve = exact.form.unwrap_or(exact.curve);
            let length = kernel::curves::arc_length(&curve, interval).ok()?;
            if !(length.is_finite() && length > 0.0) {
                return None;
            }
            let mid = Vec3::from(kernel::curves::point_at_arc_length(&curve, interval, false, length * 0.5).ok()?.point);
            mid.is_finite().then_some((mid, length))
        };
        let edges = body.edges(tol).map_err(|e| e.to_string())?;
        let old: Vec<EdgeMeasure> = edges
            .iter()
            .map(|e| {
                let (mid, length) = exact(e.index).unwrap_or((e.mid, e.length));
                EdgeMeasure { index: e.index, mid, length, start: e.points.first().copied(), end: e.points.last().copied() }
            })
            .collect();
        Ok(format!("{old:?}"))
    }

    fn listed(body: &ModelBody, tol: f64) -> std::result::Result<String, String> {
        body.edge_measures(tol).map(|edges| format!("{edges:?}")).map_err(|e| e.to_string())
    }

    #[test]
    fn edges_are_measured_once_per_body_and_tolerance() {
        let mut state = ModelState::default();
        state.bodies.push(ModelBody::new("Pin".into(), kernel::cylinder(Vec3::ZERO, Vec3::Z, 2.0, 10.0).unwrap(), 0));
        let snapshot = state.clone();
        let expected = measured_again(&state.bodies[0].body, 0.02);
        let work = counted(|| {
            for _ in 0..8 {
                assert_eq!(listed(&state.bodies[0], 0.02), expected);
                assert_eq!(listed(&snapshot.bodies[0], 0.02), expected);
            }
        });
        assert_eq!(work.edge_measures, 1, "every call and every snapshot shares one measurement: {work:?}");

        // Body is public; a clone's old measurement must never mask a direct replacement.
        state.bodies[0].body = kernel::cylinder(Vec3::ZERO, Vec3::Z, 3.0, 10.0).unwrap();
        let replaced = measured_again(&state.bodies[0].body, 0.02);
        assert_ne!(replaced, expected);
        let work = counted(|| {
            for _ in 0..3 {
                assert_eq!(listed(&state.bodies[0], 0.02), replaced);
                assert_eq!(listed(&snapshot.bodies[0], 0.02), expected);
            }
        });
        assert_eq!(work.edge_measures, 1, "only the replaced body is measured, and the snapshot keeps its own: {work:?}");
    }

    /// Straight edges, circles and a hole's rims, at any tolerance (hostile ones included): the
    /// same answer or the same error as measuring again, and a bounded number kept.
    #[test]
    fn edges_answer_as_measuring_them_again_at_any_tolerance() {
        let plate = kernel::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 5.0)).unwrap();
        let bore = kernel::cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 4.0, 7.0).unwrap();
        let holed = kernel::boolean(&plate, &bore, kernel::BoolOp::Cut).unwrap().unwrap();
        for body in [plate, bore, holed] {
            let model_body = ModelBody::new("B".into(), body.clone(), 0);
            for tol in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 0.0, 1e-3, 0.08, 1e300] {
                let direct = measured_again(&body, tol);
                for _ in 0..2 {
                    assert_eq!(listed(&model_body, tol), direct, "tolerance {tol}");
                }
            }
            assert_eq!(model_body.edge_measures.lock().unwrap().len(), super::super::EDGES_KEPT, "the measurements kept are bounded");
        }
    }
}

/// A point inside display edge `edge` of `body`: halfway along a straight edge, or a middle
/// vertex of a curved one (its polyline's vertices lie on the curve).
fn inside_edge(body: &ModelBody, edge: usize) -> Vec3 {
    let mesh = body.mesh();
    match mesh.edges.get(edge).map(Vec::as_slice) {
        Some([a, b]) => a.lerp(*b, 0.5),
        Some(points) => points.get(points.len() / 2).copied().unwrap_or_default(),
        None => Vec3::ZERO,
    }
}

/// A Fillet dialog with a picked face asks which of the face's edges are smooth joins at every
/// frame it draws: the kernel is asked once per edge, snapshots share the answers, and a replaced
/// body never answers with the old one's.
#[test]
fn smooth_edges_are_worked_out_once_per_body() {
    let block = kernel::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
    let rounded = kernel::fillet(&block, &[Vec3::new(20.0, 20.0, 10.0)], 5.0).unwrap();
    let mut state = ModelState::default();
    state.bodies.push(ModelBody::new("Block".into(), rounded.clone(), 0));
    let snapshot = state.clone();
    let body = &state.bodies[0];
    let edges: Vec<usize> = (0..body.mesh().edges.len()).collect();
    let direct = kernel::smooth_picks(&rounded, &edges.iter().map(|&e| inside_edge(body, e)).collect::<Vec<_>>()).unwrap();
    assert!(direct.contains(&true) && direct.contains(&false), "the round meets its sides smoothly and the rest sharply: {direct:?}");

    let (first, half) = edges.split_at(edges.len() / 2);
    let work = counted(|| {
        assert_eq!(body.smooth_edges(first, |e| inside_edge(body, e)).as_deref(), Some(&direct[..first.len()]));
        for _ in 0..8 {
            assert_eq!(body.smooth_edges(first, |e| inside_edge(body, e)).as_deref(), Some(&direct[..first.len()]));
            let shared = &snapshot.bodies[0];
            assert_eq!(shared.smooth_edges(first, |e| inside_edge(shared, e)).as_deref(), Some(&direct[..first.len()]));
        }
    });
    assert_eq!(work.smooth_edges, 1, "every frame and every snapshot shares one ask: {work:?}");

    // Edges not asked about yet are the only ones the kernel is asked for.
    let work = counted(|| {
        for _ in 0..3 {
            assert_eq!(body.smooth_edges(&edges, |e| inside_edge(body, e)), Some(direct.clone()));
            assert_eq!(body.smooth_edges(half, |e| inside_edge(body, e)).as_deref(), Some(&direct[first.len()..]));
        }
    });
    assert_eq!(work.smooth_edges, 1, "{work:?}");

    // Body is public; a clone's old answers must never mask a direct replacement.
    state.bodies[0].body = block.clone();
    let replaced = &state.bodies[0];
    let sharp = kernel::smooth_picks(&block, &[Vec3::new(20.0, 20.0, 10.0)]).unwrap();
    let work = counted(|| {
        for _ in 0..3 {
            assert_eq!(replaced.smooth_edges(&[0], |_| Vec3::new(20.0, 20.0, 10.0)), Some(sharp.clone()));
            let shared = &snapshot.bodies[0];
            assert_eq!(shared.smooth_edges(&edges, |e| inside_edge(shared, e)), Some(direct.clone()));
        }
    });
    assert_eq!(work.smooth_edges, 1, "only the replaced body is asked again, and the snapshot keeps its own: {work:?}");
}

/// `parts` imported files of two boxes each, every one in its own component placed away from
/// the origin (as inserted parts are).
fn placed_imports(parts: usize) -> Document {
    let mut doc = Document::new("placed imports");
    for i in 0..parts {
        let x = 30.0 * i as f64;
        let a = kernel::box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 10.0, 10.0, 10.0)).unwrap();
        let b = kernel::box_solid(Vec3::new(x, 20.0, 0.0), Vec3::new(x + 5.0, 25.0, 5.0)).unwrap();
        let step: Arc<str> = kernel::step_export(&[&a, &b], "test").unwrap().into();
        let comp = doc.add_component(Some(&format!("Part {i}")), 0).unwrap();
        let o = doc.occurrences.iter_mut().find(|o| o.component == comp).unwrap();
        o.transform = rigid(Vec3::new(0.0, 0.0, 5.0 * i as f64), Vec3::ZERO, Vec3::Z, 0.05 * i as f64);
        let kind =
            FeatureKind::Import { file: format!("part{i}.step"), step, components: Vec::new(), skip: Vec::new(), records: None, body_index: None };
        let id = doc.add_feature(kind, Some(&format!("Part {i}"))).unwrap();
        doc.feature_mut(id).unwrap().component = comp;
    }
    doc
}

/// Every placement of a part is measured from the part's one measure, moved (#27247: measuring
/// 1,936 placements of one plate integrated it 1,936 times, 14 s): volume, area and counts the
/// part's, the centre of mass moved by the placement, the box the placement's own. The figures
/// are those of each placed copy integrated on its own.
#[test]
fn placements_of_a_part_are_measured_from_its_one_measure() {
    let mut doc = placed_imports(1);
    let comp = doc.occurrences[0].component;
    for k in 1..6 {
        let turn = rigid(Vec3::new(40.0 * k as f64, -15.0, 3.0), Vec3::ZERO, Vec3::new(0.3, 0.2, 1.0), 0.4 * k as f64);
        doc.add_occurrence(comp, 0, turn).unwrap();
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()));
    let world = world_state(&doc, &model.state()).unwrap();
    assert_eq!(world.bodies.len(), 12, "two bodies, six placements");
    let (measured, work) = measure(|| world.bodies.iter().map(|b| b.measure().unwrap()).collect::<Vec<_>>());
    assert_eq!(work.measures, 2, "each of the part's two bodies is integrated once");
    for (b, m) in world.bodies.iter().zip(&measured) {
        let own = kernel::measure(&b.body).unwrap();
        assert!((m.volume - own.volume).abs() <= 1e-9 * own.volume, "{}: {} vs {}", b.name, m.volume, own.volume);
        assert!((m.area - own.area).abs() <= 1e-9 * own.area, "{}: {} vs {}", b.name, m.area, own.area);
        assert!(m.centroid.dist(own.centroid) <= 1e-9, "{}: {:?} vs {:?}", b.name, m.centroid, own.centroid);
        assert_eq!((m.bbox.min, m.bbox.max), (own.bbox.min, own.bbox.max), "{}", b.name);
        assert_eq!((m.faces, m.edges, m.vertices, m.shells, &m.merged), (own.faces, own.edges, own.vertices, own.shells, &own.merged));
    }
}

/// A placement whose matrix passes as the identity keeps its body as it is, so it measures as
/// that body: its centre is not moved by the matrix's rounding-sized turn (9e-13 rad here, which
/// would shift a centre 1e5 mm out by about 1e-7 mm).
#[test]
fn a_placement_kept_as_it_is_measures_as_its_unmoved_body() {
    let far = Vec3::new(1e5, 0.0, 0.0);
    let source = ModelBody::new("Far".into(), kernel::box_solid(far, far + Vec3::new(10.0, 20.0, 30.0)).unwrap(), 1);
    let nearly = rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, 9e-13);
    assert!(crate::is_identity(&nearly) && nearly != crate::IDENTITY);
    let placed = PlacedBodies::default().placed(&source, &nearly, "Far (placed)".into()).unwrap();
    assert!(placed.body.same(&source.body), "kept as it is");
    assert_eq!(placed.measure().unwrap().centroid, source.measure().unwrap().centroid);
}

/// A mesh body's placements measure themselves: a rigid motion does not carry a mesh's measure
/// (an open triangle's centre is its box's centre, and a position no triangle uses is in its
/// box but not in its measure), so a placed open mesh is measured as it stands.
#[test]
fn placements_of_a_mesh_measure_themselves() {
    let positions = [Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(5.0, 5.0, 5.0)];
    let source = ModelBody::new("Open".into(), kernel::mesh_body(&positions, &[[0, 1, 2]]).unwrap(), 1);
    let turn = rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_4);
    let placed = kernel::place_matrix(&source.body, turn).unwrap();
    assert!(super::placed_mesh::PlacedMeasure::new(&source, &placed, &turn).is_none());
}

#[test]
fn deleting_an_imported_component_reuses_only_matching_pinned_slots() {
    let mut doc = placed_imports(1);
    let f = &mut doc.features[0];
    let FeatureKind::Import { step, components, .. } = &mut f.kind else { panic!("expected the two-box STEP import") };
    *components = kernel::step_import_shared(step).unwrap().tree.clone();
    f.body_names = vec![String::new(), "small".into()];
    let mut model = Model::new();
    model.evaluate(&doc);
    let before = model.state();
    let large_name = before.bodies[0].name.clone();
    doc.features[0].pin_body_names(&[large_name.clone(), "small".into()], &[], None);
    let old_fingerprint = model.results[0].fingerprint;
    model.refingerprint(&doc);
    assert_ne!(model.results[0].fingerprint, old_fingerprint, "pinning the first slot must change the import fingerprint");
    let original = doc.clone();
    let FeatureKind::Import { skip, .. } = &mut doc.features[0].kind else { panic!("expected the two-box STEP import") };
    skip.push(0);
    let (_, work) = measure(|| model.evaluate(&doc));
    assert_eq!(work.imports_read, 0, "dropping a slot must not ask the STEP reader for the assembly");
    let state = model.state();
    let remaining = state.body("small").unwrap();
    assert_eq!(state.bodies.len(), 1);
    assert!(remaining.body.same(&before.body("small").unwrap().body));
    let mut fresh = Model::new();
    let (_, baseline) = measure(|| fresh.evaluate(&doc));
    assert_eq!(baseline.imports_read, 1);
    let reference = fresh.state();
    let fresh_body = reference.body("small").unwrap();
    assert_eq!(remaining.body.exact_bounds().unwrap(), fresh_body.body.exact_bounds().unwrap());
    assert!((remaining.body.volume_at(1e-3).unwrap() - fresh_body.body.volume_at(1e-3).unwrap()).abs() < 1e-9);
    assert_eq!(remaining.key, fresh_body.key);
    assert_eq!(crate::naming::face_names(remaining), crate::naming::face_names(fresh_body));
    assert_eq!(remaining.component, fresh_body.component);

    // A longer skip list can also bring a body back. That body is absent from the previous result.
    let mut swapped = doc.clone();
    let FeatureKind::Import { skip, .. } = &mut swapped.features[0].kind else { panic!("expected the two-box STEP import") };
    *skip = vec![1, 12];
    let (_, work) = measure(|| model.evaluate(&swapped));
    assert_eq!(work.imports_read, 1);
    assert_eq!(model.state().bodies.len(), 1);
    assert_eq!(model.state().bodies[0].name, large_name);

    // A renamed pin, or a new STEP payload with the same slots, needs ordinary evaluation.
    for change_source in [false, true] {
        let mut model = Model::new();
        model.evaluate(&original);
        let mut changed = doc.clone();
        if change_source {
            let FeatureKind::Import { step, .. } = &mut changed.features[0].kind else { panic!("expected the two-box STEP import") };
            *step = format!("{}\n", step).into();
        } else {
            changed.features[0].body_names[1] = "new".into();
        }
        let (_, work) = measure(|| model.evaluate(&changed));
        assert_eq!(work.imports_read, 1);
        let expected = if change_source { "small" } else { "new" };
        assert_eq!(model.state().bodies[0].name, expected);
    }
}

/// An inserted assembly skips the later instances of a part it places more than once, and their
/// slots keep the file's name for the part, the name the first instance's body has. When such
/// instances are the file's last bodies, deleting another part of the assembly still keeps the
/// bodies left, without reading the file again: a name stored at a skipped slot before the file's
/// end is not one the importer keeps for a solid past it.
#[test]
fn deleting_a_part_keeps_an_import_whose_last_bodies_are_skipped_repeats() {
    let plate = kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 2.0)).unwrap();
    let screw = kernel::box_solid(Vec3::new(20.0, 0.0, 0.0), Vec3::new(23.0, 3.0, 8.0)).unwrap();
    let again = kernel::box_solid(Vec3::new(30.0, 0.0, 0.0), Vec3::new(33.0, 3.0, 8.0)).unwrap();
    let step: Arc<str> = kernel::step_export(&[&plate, &screw, &again], "test").unwrap().into();
    let components = kernel::step_import_shared(&step).unwrap().tree.clone();
    let mut doc = Document::new("skipped repeats");
    let kind = FeatureKind::Import { file: "station.step".into(), step, components, skip: vec![2], records: None, body_index: None };
    let id = doc.add_feature(kind, Some("Station")).unwrap();
    doc.feature_mut(id).unwrap().body_names = vec!["plate".into(), "screw".into(), "screw".into()];
    let names = |m: &Model| m.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let mut model = Model::new();
    let (_, work) = measure(|| model.evaluate(&doc));
    assert_eq!(work.imports_read, 1);
    assert_eq!(names(&model), ["plate", "screw"]);
    // An evaluation that reads no file keeps what the file had for the next.
    let (_, work) = measure(|| model.evaluate(&doc));
    assert_eq!(work.imports_read, 0);
    let before = model.state();
    // The plate's part deleted: its slot is skipped as well.
    let FeatureKind::Import { skip, .. } = &mut doc.features[0].kind else { panic!("expected the STEP import") };
    *skip = vec![0, 2];
    let (_, work) = measure(|| model.evaluate(&doc));
    assert_eq!(work.imports_read, 0, "the screw is kept, and the file is not read again: {work:?}");
    assert_eq!(names(&model), ["screw"]);
    let state = model.state();
    let kept = state.body("screw").unwrap();
    assert!(kept.body.same(&before.body("screw").unwrap().body));
    // As reading the file again makes it.
    let mut fresh = Model::new();
    let (_, work) = measure(|| fresh.evaluate(&doc));
    assert_eq!(work.imports_read, 1);
    assert_eq!(names(&fresh), ["screw"]);
    let reference = fresh.state();
    let read = reference.body("screw").unwrap();
    assert_eq!(kept.body.exact_bounds().unwrap(), read.body.exact_bounds().unwrap());
    assert!((kept.body.volume_at(1e-3).unwrap() - read.body.volume_at(1e-3).unwrap()).abs() < 1e-9);
    assert_eq!(kept.key, read.key);
    assert_eq!(crate::naming::face_names(kept), crate::naming::face_names(read));
}

fn line_sketch(plane: PlaneRef, to: Vec2) -> FeatureKind {
    let mut sk = Sketch::new();
    let a = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let b = sk.add_point(to, None).unwrap();
    sk.add_line_pts(a, b, None).unwrap();
    FeatureKind::Sketch { plane, sketch: sk }
}

#[test]
fn a_sketch_on_a_fixed_plane_costs_the_same_in_a_large_placed_design() {
    let parts = 12;
    let mut doc = placed_imports(parts);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert_eq!(model.state().bodies.len(), parts * 2);

    // A construction plane, then sketches on the origin planes, on an offset of one and on the
    // construction plane, as commands make them one after another: no body is moved and no
    // file digested again.
    let plane = doc.add_feature(FeatureKind::ConstructionPlane { plane: PlaneRef::Origin { name: "XZ".into() } }, Some("Datum")).unwrap();
    assert_eq!(counted(|| model.evaluate(&doc)), Counts::default(), "construction plane");
    assert!(model.result(plane).unwrap().error.is_none());
    let planes = [
        PlaneRef::Origin { name: "XY".into() },
        PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "YZ".into() }), distance: "5 mm".into() },
        PlaneRef::Construction { feature: plane.into(), placement: None },
    ];
    for (k, plane) in planes.into_iter().enumerate() {
        let id = doc.add_feature(line_sketch(plane, Vec2::new(10.0, 1.0 + k as f64)), None).unwrap();
        let work = counted(|| model.evaluate(&doc));
        assert_eq!(work, Counts::default(), "sketch {k}");
        assert_eq!(model.last_recomputed, 1);
        let r = model.result(id).unwrap();
        assert!(r.error.is_none(), "{:?}", r.error);
        assert_eq!(model.state().bodies.len(), parts * 2);
        // Editing the sketch again recomputes it alone, for the same cost.
        if let Ok(sk) = doc.sketch_mut(id)
            && let Some(p) = sk.points.get_mut(1)
        {
            p.pos = Vec2::new(12.0, 2.0);
        }
        let work = counted(|| model.evaluate(&doc));
        assert_eq!(work, Counts::default(), "sketch {k} edited");
        assert_eq!(model.last_recomputed, 1);
    }
}

/// Construction geometry is an input of every feature: moving a construction plane moves the
/// sketch on it, though the sketch itself is unchanged.
#[test]
fn moving_a_construction_plane_moves_the_sketch_on_it() {
    let mut doc = Document::new("Datum");
    let offset = |distance: &str| FeatureKind::ConstructionPlane {
        plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: distance.into() },
    };
    let plane = doc.add_feature(offset("5 mm"), Some("Datum")).unwrap();
    let sketch = doc.add_feature(line_sketch(PlaneRef::Construction { feature: plane.into(), placement: None }, Vec2::new(10.0, 1.0)), None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!((model.state().sketch(sketch).unwrap().plane.origin.z - 5.0).abs() < 1e-9);
    doc.feature_mut(plane).unwrap().kind = offset("12 mm");
    model.evaluate(&doc);
    assert!((model.state().sketch(sketch).unwrap().plane.origin.z - 12.0).abs() < 1e-9, "the sketch follows its plane");
}

/// A boundary surface reads its own sketch and nothing else: an edit of a sketch it does not use
/// leaves it as it was. A delete in a later sketch rebuilt a patch through four arcs of an earlier
/// one, whose edge tolerances take most of a second to prove, twice per check (#17714).
#[test]
fn a_boundary_surface_keeps_its_result_when_another_sketch_changes() {
    let mut doc = Document::new("Boundary");
    let mut square = Sketch::new();
    let corners = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)].map(|(x, y)| square.add_point(Vec2::new(x, y), None).unwrap());
    let mut curves = Vec::new();
    for k in 0..4 {
        let line = square.add_line_pts(corners[k], corners[(k + 1) % 4], None).unwrap();
        curves.push(square.curves[line].id.clone());
    }
    let loop_sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: square }, None).unwrap();
    let other = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XZ".into() }, Vec2::new(10.0, 1.0)), None).unwrap();
    let patch = doc
        .add_feature(FeatureKind::SurfaceBoundary { sketch: loop_sketch.into(), curves, orders: Vec::new(), crown: 0.0, samples: 25 }, None)
        .unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert_eq!(model.state().bodies.len(), 1);

    // The line sketch before the patch changes: it alone is evaluated again.
    if let Ok(sk) = doc.sketch_mut(other)
        && let Some(p) = sk.points.get_mut(1)
    {
        p.pos = Vec2::new(12.0, 2.0);
    }
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 1, "only the edited sketch");
    assert!(model.result(patch).unwrap().error.is_none());
    assert_eq!(model.state().bodies.len(), 1);

    // Its own sketch changes: the patch follows it.
    if let Ok(sk) = doc.sketch_mut(loop_sketch)
        && let Some(p) = sk.points.get_mut(corners[2])
    {
        p.pos = Vec2::new(30.0, 20.0);
    }
    let size = model.state().bodies[0].body.size();
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 2, "the square and the patch");
    assert!(model.result(patch).unwrap().error.is_none());
    assert!(model.state().bodies[0].body.size() > size, "the patch reaches the moved corner");
}

/// A pipe along curves of a sketch of its own part reads that sketch and the bodies it cuts or
/// joins (a new body: none), as an extrude of such a sketch does (#27046). A change before it in
/// another part leaves it as it was. Every pipe was built again after any change before it.
#[test]
fn a_pipe_keeps_its_result_when_a_feature_before_it_changes() {
    let mut doc = Document::new("Pipe");
    let other_part = doc.add_component(Some("Other"), 0).unwrap();
    block(&mut doc, "Other", Vec3::new(40.0, 0.0, 0.0), [5.0; 3]);
    let other = doc.features[0].id;
    doc.feature_mut(other).unwrap().component = other_part;
    // The pipe's part is placed away from the origin, so its path is mapped into the part's frame.
    let cable_part = doc.add_component(Some("Cable"), 0).unwrap();
    doc.occurrences.iter_mut().find(|o| o.component == cable_part).unwrap().transform = rigid(Vec3::new(0.0, 50.0, 5.0), Vec3::ZERO, Vec3::Z, 0.3);
    // A line, an arc and a line, tangent where they meet.
    let mut path = Sketch::new();
    let start = path.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let bend = path.add_point(Vec2::new(20.0, 0.0), None).unwrap();
    let first = path.add_line_pts(start, bend, None).unwrap();
    let arc = path.add_arc(Vec2::new(20.0, 10.0), Vec2::new(20.0, 0.0), Vec2::new(30.0, 10.0), [None, Some(bend), None], None).unwrap();
    let arc_end = path.points.len() - 1;
    let end = path.add_point(Vec2::new(30.0, 30.0), None).unwrap();
    let last = path.add_line_pts(arc_end, end, None).unwrap();
    let curves = [first, arc, last].iter().map(|&c| path.curves[c].id.clone()).collect();
    let path_sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: path }, None).unwrap();
    doc.feature_mut(path_sketch).unwrap().component = cable_part;
    let pipe = doc
        .add_feature(
            FeatureKind::Pipe {
                path_sketch: path_sketch.into(),
                path: curves,
                path_body: None,
                path_edges: Vec::new(),
                diameter: "4".into(),
                wall: Some("1".into()),
                operation: Operation::NewBody,
                targets: Vec::new(),
                target_features: Vec::new(),
            },
            None,
        )
        .unwrap();
    let f = doc.feature_mut(pipe).unwrap();
    f.component = cable_part;
    f.body_names = vec!["Cable".into()];
    // Each body's name, volume and face names, to compare with what a fresh evaluation makes.
    let shape = |m: &Model| -> Vec<(String, i64, Vec<String>)> {
        let mut bodies: Vec<_> = m
            .state()
            .bodies
            .iter()
            .map(|b| (b.name.clone(), (kernel::measure(&b.body).unwrap().volume * 1e6).round() as i64, (*crate::naming::face_names(b)).clone()))
            .collect();
        bodies.sort();
        bodies
    };
    let fresh = |doc: &Document| {
        let mut m = Model::new();
        m.evaluate(doc);
        shape(&m)
    };
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert_eq!(model.state().bodies.len(), 2);
    let cable = |m: &Model| shape(m).into_iter().find(|b| b.0 == "Cable").unwrap().1;

    // The block in the other part grows: the block alone is built again.
    if let FeatureKind::Box { length, .. } = &mut doc.feature_mut(other).unwrap().kind {
        *length = "8".into();
    }
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 1, "only the block");
    assert_eq!(shape(&model), fresh(&doc));

    // The block goes: nothing is built again.
    doc.feature_mut(other).unwrap().suppressed = true;
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 0);
    assert_eq!(shape(&model), fresh(&doc));

    // Its path gets longer: the sketch and the pipe are built again.
    doc.sketch_mut(path_sketch).unwrap().points[end].pos = Vec2::new(30.0, 40.0);
    let volume = cable(&model);
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 2, "the sketch and the pipe");
    assert!(model.result(pipe).unwrap().error.is_none());
    assert!(cable(&model) > volume, "the pipe follows its longer path");
    assert_eq!(shape(&model), fresh(&doc));
}

/// A sketch's own colour (#18115): a design saved without one reads and saves as before, and a
/// colour given to one sketch is read back from the file on that sketch only.
#[test]
fn a_sketch_colour_is_saved_only_when_set() {
    let mut doc = Document::new("Colours");
    let first = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(10.0, 1.0)), None).unwrap();
    let second = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XZ".into() }, Vec2::new(5.0, 2.0)), None).unwrap();
    let plain = doc.to_json();
    assert!(!plain.contains("\"color\""), "a design without sketch colours saves no colour key");
    let old = Document::from_json(&plain).unwrap();
    assert_eq!((old.sketch_color(first), old.sketch_color(second)), (None, None));
    assert_eq!(old.to_json(), plain, "a file without colours saves unchanged");

    let given = crate::component_color::PALETTE[4];
    doc.sketch_mut(first).unwrap().view.color = Some(given);
    let saved = Document::from_json(&doc.to_json()).unwrap();
    assert_eq!(saved.sketch_color(first), Some(given));
    assert_eq!(saved.sketch_color(second), None, "only the sketch given a colour has one");
}

/// Construction geometry can follow another part in a sketch while the whole boundary extruded
/// from it stays put. A shared point still moves the drawn curve, and a missing boundary fails.
#[test]
fn a_whole_profile_extrusion_reads_its_boundary_and_naming_curves() {
    let mut doc = Document::new("Construction geometry");
    block(&mut doc, "Other", Vec3::new(30.0, 30.0, 30.0), [2.0; 3]);
    let other = doc.features[0].id;
    let mut sketch = Sketch::new();
    let center = sketch.add_point(Vec2::new(3.0, 2.0), None).unwrap();
    sketch.add_circle(Vec2::ZERO, 4.0, Some(center), Some("rim")).unwrap();
    let end = sketch.add_point(Vec2::new(20.0, 2.0), None).unwrap();
    let guide = sketch.add_line_pts(center, end, None).unwrap();
    sketch.curves[guide].construction = true;
    let id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
    let extrude = doc
        .add_feature(
            FeatureKind::Extrude {
                target_features: Vec::new(),
                thin: None,
                sketch: id.into(),
                profiles: ProfileSel::WholeBoundaries { profiles: vec![WholeProfileBoundary { outer: vec!["rim".into()], holes: Vec::new() }] },
                extent: serde_json::from_value(serde_json::json!({"distance": "2"})).unwrap(),
                operation: Operation::NewBody,
                targets: Vec::new(),
            },
            None,
        )
        .unwrap();
    doc.feature_mut(extrude).unwrap().body_names = vec!["Disk".into()];
    let mut model = Model::new();
    model.evaluate(&doc);
    let first = model.state();
    let disk = first.body("Disk").unwrap();
    let names = crate::naming::face_names(disk);
    let mut reopened = Model::adopt(&doc, &model.saved(&doc).unwrap()).unwrap();
    // With another body gone, only the relative cache entry can give back the disk.
    doc.feature_mut(other).unwrap().suppressed = true;
    doc.sketch_mut(id).unwrap().points[end].pos.x = 25.0;
    for session in [&mut model, &mut reopened] {
        let before = session.state();
        session.evaluate(&doc);
        assert_eq!(session.last_recomputed, 1, "only the sketch");
        assert_eq!(session.last_restored, 1);
        let next = session.state();
        assert!(next.body("Other").is_none());
        assert_eq!(next.sketch(id).unwrap().sketch.point(end).unwrap().x, 25.0);
        let disk = next.body("Disk").unwrap();
        assert!(disk.body.same(&before.body("Disk").unwrap().body));
        assert_eq!(crate::naming::face_names(disk), names);
    }

    doc.sketch_mut(id).unwrap().points[center].pos.x = 8.0;
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 2, "the guide and rim share the moved point");
    assert!((centroid_of(&model, extrude).x - 8.0).abs() < 1e-7);
    assert_eq!(crate::naming::face_names(model.state().body("Disk").unwrap()), names);

    doc.sketch_mut(id).unwrap().curves[0].id = "other".into();
    model.evaluate(&doc);
    assert!(model.result(extrude).unwrap().error.is_some(), "the old pick no longer resolves");
    assert!(model.state().body("Disk").is_none());
}

#[test]
fn a_sketch_on_a_face_still_sees_the_placed_bodies() {
    let parts = 3;
    let mut doc = placed_imports(parts);
    let mut model = Model::new();
    model.evaluate(&doc);
    // A face pick reads the model as the sketch's component sees it: the other components'
    // bodies are moved into its frame, as before.
    let top = Plane::new(Vec3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y).unwrap();
    let face = PlaneRef::Face { plane: top, at: Vec3::new(5.0, 5.0, 10.0), name: None, anchor: None, centred: false };
    doc.add_feature(line_sketch(face, Vec2::new(3.0, 3.0)), None).unwrap();
    let work = counted(|| model.evaluate(&doc));
    assert!(work.moved >= parts * 2 - 2, "{work:?}");
    assert_eq!(work.digested, 0);
}

/// A sketch on a face of a plate placed turned (its own frame, so the plate is moved into it),
/// evaluated once: the design, its model, the plate's component, the sketch, its anchor and the
/// face picked.
fn sketch_on_a_turned_occurrence() -> (Document, Model, u64, u64, FaceAnchor, Plane) {
    use solidcraft_sketch::{LinkKind, LinkSource};

    let mut doc = Document::new("turned face");
    let comp = doc.add_component(Some("Plate"), 0).unwrap();
    let occurrence = doc.occurrences.iter_mut().find(|o| o.component == comp).unwrap();
    occurrence.transform = rigid(Vec3::ZERO, Vec3::ZERO, Vec3::X, std::f64::consts::FRAC_PI_2);
    let path = vec![occurrence.id];
    let kind = serde_json::from_value(serde_json::json!({
        "type": "box", "corner": [0, 0, 0], "length": "90", "width": "120", "height": "8"
    }))
    .unwrap();
    let plate = doc.add_feature(kind, Some("Plate")).unwrap();
    doc.feature_mut(plate).unwrap().component = comp;
    let mut model = Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let raw = state.bodies.first().unwrap();
    let index = raw.body.face_sources().unwrap().iter().position(|s| matches!(s, Some(kernel::FaceSource::Box { axis: 2, high: true, .. }))).unwrap();
    let world = world_state(&doc, &state).unwrap();
    let shown = world.bodies.first().unwrap();
    let picked = shown.body.face_plane(index).unwrap();
    let anchor = doc.capture_face_anchor(raw, index, &picked, &path, 0, &[]).unwrap();
    let source = LinkSource::Face { body: raw.name.clone(), at: apply_point(&doc.component_transform(comp), Vec3::new(30., 60., 8.)) };
    let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &world, &picked, LinkKind::Project, &source).unwrap();
    let plane = PlaneRef::Face { plane: picked, at: picked.origin, name: None, anchor: Some(Box::new(anchor.clone())), centred: false };
    let mut sketch = Sketch::new();
    let a = sketch.add_point(Vec2::ZERO, None).unwrap();
    let b = sketch.add_point(Vec2::new(3., 3.), None).unwrap();
    sketch.add_line_pts(a, b, None).unwrap();
    sketch.add_link(LinkKind::Project, source, &resolved.geom).unwrap();
    let id = doc.add_feature(FeatureKind::Sketch { plane, sketch }, None).unwrap();
    doc.feature_mut(id).unwrap().component = 0;
    let first = counted(|| model.evaluate(&doc));
    assert!(first.moved > 0, "{first:?}");
    assert!(model.result(id).unwrap().error.is_none(), "{:?}", model.result(id).unwrap().error);
    (doc, model, comp, id, anchor, picked)
}

/// A joint plate (#21885) on a face of another part's body reads that part's placement, as a
/// mounting plate does: moving it builds the plate again.
#[test]
fn a_joint_plate_reads_the_placement_of_its_faces_part() {
    let (mut doc, model, comp, _, anchor, picked) = sketch_on_a_turned_occurrence();
    let plane = PlaneRef::Face { plane: picked, at: picked.origin, name: None, anchor: Some(Box::new(anchor)), centred: false };
    let m = |line: &str| serde_json::json!({"member": {"feature": 1, "line": line}});
    let kind = serde_json::from_value(serde_json::json!({"type": "frame_joint_plate",
        "joints": [{"plane": plane, "members": [m("a"), m("b")]}], "reach": "260", "edges": "straight", "thickness": "10",
        "sides": "one", "cutback": "0", "setback": "0", "lines": "none", "pattern": "opposite", "hole_diameter": "22",
        "edge_distance": "30", "pitch": "60", "gauge": "60", "end_clearance": "30"}))
    .unwrap();
    let id = doc.add_feature(kind, None).unwrap();
    let st = model.state();
    let digest = |doc: &Document| placement_digest(doc, doc.feature(id).unwrap(), Some(&st), &super::FeatureComponents::new(doc));
    let before = digest(&doc);
    place(&mut doc, comp, rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::X, std::f64::consts::FRAC_PI_3));
    assert_ne!(digest(&doc), before);
}

#[test]
fn editing_a_sketch_on_a_turned_occurrence_reuses_its_frame_bodies() {
    let (mut doc, model, comp, id, anchor, picked) = sketch_on_a_turned_occurrence();
    let reopened = Model::adopt(&doc, &model.saved(&doc).unwrap()).unwrap();
    for mut model in [model, reopened] {
        let before = state_in_face_anchor_frame(&doc, &model.state_before(id), &anchor, 0).unwrap().bodies.first().unwrap().mesh();

        for to in [Vec2::new(4., 5.), Vec2::new(6., 7.)] {
            doc.sketch_mut(id).unwrap().points.get_mut(1).unwrap().pos = to;
            let work = counted(|| model.evaluate(&doc));
            assert_eq!(work.moved, 0, "sketch edit must reuse the unchanged placement: {work:?}");
            assert_eq!(model.last_recomputed, 1);
            let result = model.result(id).unwrap();
            assert!(result.error.is_none(), "{:?}", result.error);
            let solved = model.state();
            let solved = solved.sketch(id).unwrap();
            assert!(solved.sketch.links.iter().all(|link| !link.lost));
            assert!((solved.plane.normal().dot(picked.normal()) - 1.).abs() < 1e-9);
            let after = state_in_face_anchor_frame(&doc, &model.state_before(id), &anchor, 0).unwrap().bodies.first().unwrap().mesh();
            assert!(Arc::ptr_eq(&before, &after), "the anchored body's mesh must survive sketch edits");
        }
        // A changed placement is a different frame: the body is moved again, not reused.
        let turned = doc.occurrences.iter().find(|o| o.component == comp).unwrap().transform;
        doc.occurrences.iter_mut().find(|o| o.component == comp).unwrap().transform =
            rigid(Vec3::ZERO, Vec3::ZERO, Vec3::X, std::f64::consts::FRAC_PI_3);
        let work = counted(|| model.evaluate(&doc));
        assert!(work.moved > 0, "a changed placement must move the body again: {work:?}");
        doc.occurrences.iter_mut().find(|o| o.component == comp).unwrap().transform = turned;
        model.evaluate(&doc);
    }
}

/// Evaluations between two edits of the sketch that move nothing (a delete refreshes the model
/// more than once, an undo can take its sketch from the cache) leave its frame bodies in place:
/// they once aged them out, and the next edit moved and meshed every placed body again, which
/// in a design of thousands of imported bodies took a minute per edit.
#[test]
fn evaluations_that_move_nothing_keep_the_frame_bodies() {
    let (mut doc, mut model, _, id, _, _) = sketch_on_a_turned_occurrence();
    let edit = |doc: &mut Document, to: Vec2| doc.sketch_mut(id).unwrap().points.get_mut(1).unwrap().pos = to;
    edit(&mut doc, Vec2::new(4., 5.));
    let work = counted(|| model.evaluate(&doc));
    assert_eq!(work.moved, 0, "{work:?}");
    for _ in 0..3 {
        let work = counted(|| model.evaluate(&doc));
        assert_eq!((work.moved, model.last_recomputed), (0, 0), "{work:?}");
    }
    edit(&mut doc, Vec2::new(6., 7.));
    let work = counted(|| model.evaluate(&doc));
    assert_eq!(model.last_recomputed, 1);
    assert_eq!(work.moved, 0, "the edit after idle evaluations must reuse the moved plate: {work:?}");
}

/// A Frame Member is built turned by the Rotate steps after it, so their turns (and the
/// parameters their angles use) are in its fingerprint and the key its result is cached under;
/// with none left, the keys are what they were before, and designs without turns keep theirs.
#[test]
fn a_frame_without_turns_keeps_its_fingerprint() {
    let kind = |v: serde_json::Value| serde_json::from_value::<FeatureKind>(v).unwrap();
    let mut doc = Document::new("frame");
    doc.set_param("tilt", "20 deg", None, None).unwrap();
    let frame = doc
        .add_feature(
            kind(serde_json::json!({"type": "frame_member", "path_sketch": 1,
                "profile": {"source": "library", "profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}}})),
            None,
        )
        .unwrap();
    let key = |doc: &Document| {
        let vals = super::evaluation_values(doc).0;
        let f = doc.feature(frame).unwrap();
        let steps = super::ImportDigests::default();
        let constructions = super::construction_indices(doc);
        let fp = super::chain_fingerprint(doc, &vals, f, 0, false, &steps, None, &constructions, &super::FeatureComponents::new(doc));
        // And the key its result is cached under, which leaves the chain out.
        let comps = super::ComponentDigests::of(doc);
        (fp, super::EvalKey::new(doc, &vals, f, fp, 0, 0, &ModelState::default(), &steps, &constructions, &comps).whole)
    };
    let before = key(&doc);
    let turn = doc
        .add_feature(kind(serde_json::json!({"type": "frame_member_turn", "member": {"feature": frame, "line": "l1"}, "angle": "tilt"})), None)
        .unwrap();
    let turned = key(&doc);
    assert!(turned.0 != before.0 && turned.1 != before.1, "the turn is in the keys");
    doc.set_param("tilt", "40 deg", None, None).unwrap();
    let tilted = key(&doc);
    assert!(tilted.0 != turned.0 && tilted.1 != turned.1, "so is the value of the parameter its angle uses");
    doc.features.iter_mut().filter(|f| f.id == turn).for_each(|f| f.suppressed = true);
    assert_eq!(key(&doc), before, "a suppressed turn isn't");
    doc.features.iter_mut().filter(|f| f.id == turn).for_each(|f| f.suppressed = false);
    doc.delete_feature(turn).unwrap();
    assert_eq!(key(&doc), before);
}

#[test]
fn an_imported_file_is_fingerprinted_by_its_text() {
    let doc = placed_imports(2);
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert_eq!(work.digested, 2);
    let fingerprints = |m: &Model| m.results.iter().map(|r| r.fingerprint).collect::<Vec<_>>();
    let before = fingerprints(&model);

    // The same text held by another copy (an undo state, a design opened again): the same
    // fingerprints, and nothing evaluated again.
    let mut copy = doc.clone();
    for f in &mut copy.features {
        if let FeatureKind::Import { step, .. } = &mut f.kind {
            *step = Arc::from(step.to_string());
        }
    }
    let work = counted(|| model.evaluate(&copy));
    assert_eq!(work.digested, 2);
    assert_eq!(fingerprints(&model), before);
    assert_eq!(model.last_recomputed, 0);

    // Other text: that feature and the ones after it are evaluated again.
    let other = kernel::box_solid(Vec3::ZERO, Vec3::new(4.0, 4.0, 4.0)).unwrap();
    let text: Arc<str> = kernel::step_export(&[&other], "test").unwrap().into();
    if let Some(FeatureKind::Import { step, .. }) = copy.features.last_mut().map(|f| &mut f.kind) {
        *step = text;
    }
    let work = counted(|| model.evaluate(&copy));
    assert_eq!(work.digested, 1);
    let after = fingerprints(&model);
    assert_eq!(after.first(), before.first());
    assert_ne!(after.last(), before.last());
    assert_eq!(model.last_recomputed, 1);
    assert_eq!(model.state().bodies.len(), 3);
}

/// An import after a sketch that follows a moved part keeps its result: the file is not read
/// again. A joint moving a part re-read the imported STEP file, and a large file took seconds to
/// read, so every move of the joint was as slow as the file was big (#17310).
#[test]
fn an_import_after_a_moved_sketch_is_not_read_again() {
    let (mut doc, mut model, comp, _, _, _) = sketch_on_a_turned_occurrence();
    let part = kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let step: Arc<str> = kernel::step_export(&[&part], "test").unwrap().into();
    doc.add_feature(
        FeatureKind::Import { file: "part.step".into(), step, components: Vec::new(), skip: Vec::new(), records: None, body_index: None },
        None,
    )
    .unwrap();
    let work = counted(|| model.evaluate(&doc));
    assert_eq!(work.imports_read, 1, "the file is read once: {work:?}");

    // The part turns: the sketch on its face follows it, and the import after it is not read
    // again: the import reads the file and nothing of the model.
    doc.occurrences.iter_mut().find(|o| o.component == comp).unwrap().transform = rigid(Vec3::ZERO, Vec3::ZERO, Vec3::X, std::f64::consts::FRAC_PI_3);
    let work = counted(|| model.evaluate(&doc));
    assert_eq!(work.imports_read, 0, "the import after the sketch must not be read again: {work:?}");
    assert_eq!(model.last_recomputed, 1, "only the sketch is evaluated again: {work:?}");
    assert_eq!(model.state().bodies.len(), 2, "the plate and the imported part: {work:?}");
}

/// Adds a single-box imported component to `doc`, returning `(component_id, feature_id)`.
fn add_imported_part(doc: &mut Document, part_name: &str, body_name: &str, origin_x: f64, size: f64) -> (u64, u64) {
    let solid = kernel::box_solid(Vec3::new(origin_x, 0.0, 0.0), Vec3::new(origin_x + size, size, size)).unwrap();
    let step: Arc<str> = kernel::step_export(&[&solid], part_name).unwrap().into();
    let comp = doc.add_component(Some(part_name), 0).unwrap();
    let kind =
        FeatureKind::Import { file: format!("{part_name}.step"), step, components: Vec::new(), skip: Vec::new(), records: None, body_index: None };
    let id = doc.add_feature(kind, Some(part_name)).unwrap();
    let f = doc.feature_mut(id).unwrap();
    f.component = comp;
    f.body_names = vec![body_name.into()];
    (comp, id)
}

/// Past the naming depth limit (a model whose bodies were named through more than
/// [`crate::naming::MAX_DEPTH`] features, as a large design's are by the end of its timeline), an
/// edit that changes the design's components reads no import's file ahead when the import's change
/// is kept: the key it is read ahead by holds the naming depth, as the key it is replayed by does.
/// (Deleting a part of a design of 2,300 features read every later STEP import ahead, and the
/// timeline then replayed each one.)
#[test]
fn imports_past_the_naming_limit_are_not_read_ahead_for_nothing() {
    let mut doc = Document::new("past the naming limit");
    // Each block's body is named one feature deeper than the deepest before it.
    for i in 0..crate::naming::MAX_DEPTH {
        block(&mut doc, &format!("Spacer{i}"), Vec3::new(0.0, -20.0 - 3.0 * i as f64, 0.0), [2.0, 2.0, 2.0]);
    }
    let (comp_a, _) = add_imported_part(&mut doc, "PartA", "BlockA", 0.0, 10.0);
    add_imported_part(&mut doc, "PartB", "BlockB", 20.0, 10.0);
    add_imported_part(&mut doc, "PartC", "BlockC", 40.0, 10.0);

    let mut model = Model::new();
    let initial = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert_eq!(initial.imports_read, 3, "{initial:?}");
    let before_b = &model.results[model.results.len() - 3].state;
    assert!(crate::naming::past_limit(before_b), "the imports stand past the naming limit");

    // PartA goes: the design's components change, so nothing is taken as the last evaluation left
    // it, and PartB and PartC replay their kept changes without their files being read again.
    doc.remove_component_tree(comp_a).unwrap();
    // Two cores at least, so the work ahead of the timeline runs on any machine.
    let work = counted(|| super::parallel::with_cores(2, || model.evaluate(&doc)));
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(work.imports_read, 0, "PartB and PartC replay: {work:?}");
    assert_eq!(work.imports_prefetched, 0, "and are not read ahead for nothing: {work:?}");
    let mut fresh = Model::new();
    fresh.evaluate(&doc);
    assert_eq!(import_snapshot(&model), import_snapshot(&fresh));
}

/// Inserting a STEP file past the naming limit, as `file.insert_step` does: the import is added and
/// read, then its body is given its component, which changes the design's body-to-component
/// overrides, so the next evaluation takes nothing as the last one left it. Every import, the new
/// one too, then replays its kept change, and no file is read ahead for nothing. (Each STEP insert
/// into a design of some 2,300 features took 3 to 4.5 minutes.)
#[test]
fn an_insert_past_the_naming_limit_reads_no_import_ahead() {
    let mut doc = Document::new("insert past the naming limit");
    for i in 0..crate::naming::MAX_DEPTH {
        block(&mut doc, &format!("Spacer{i}"), Vec3::new(0.0, -20.0 - 3.0 * i as f64, 0.0), [2.0, 2.0, 2.0]);
    }
    add_imported_part(&mut doc, "PartA", "BlockA", 0.0, 10.0);
    add_imported_part(&mut doc, "PartB", "BlockB", 20.0, 10.0);
    add_imported_part(&mut doc, "PartC", "BlockC", 40.0, 10.0);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));

    let (comp_d, _) = add_imported_part(&mut doc, "PartD", "BlockD", 60.0, 10.0);
    let added = counted(|| model.evaluate(&doc));
    assert_eq!(added.imports_read, 1, "only PartD's file is read: {added:?}");
    assert!(crate::naming::past_limit(&model.results[model.results.len() - 2].state), "PartD stands past the naming limit");

    doc.body_components.insert("BlockD".into(), comp_d);
    // Two cores at least, so the work ahead of the timeline runs on any machine.
    let placed = counted(|| super::parallel::with_cores(2, || model.evaluate(&doc)));
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(placed.imports_read, 0, "every import replays its kept change: {placed:?}");
    assert_eq!(placed.imports_prefetched, 0, "and none is read ahead for nothing: {placed:?}");
    let mut fresh = Model::new();
    fresh.evaluate(&doc);
    assert_eq!(import_snapshot(&model), import_snapshot(&fresh));
}

/// An import's change is held for its feature, outside the bounded changes, and the read-ahead
/// finds it there: deleting a part before two imports reads neither file ahead. (It read both on
/// other threads and waited for them, and the timeline then replayed each held change.)
#[test]
fn an_import_held_for_its_feature_is_not_read_ahead() {
    let mut doc = Document::new("held imports");
    let (comp_a, _) = add_imported_part(&mut doc, "PartA", "BlockA", 0.0, 10.0);
    add_imported_part(&mut doc, "PartB", "BlockB", 20.0, 10.0);
    add_imported_part(&mut doc, "PartC", "BlockC", 40.0, 10.0);
    let mut model = Model::new();
    let initial = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert_eq!(initial.imports_read, 3, "{initial:?}");
    assert_eq!(model.cache.lock().unwrap().pinned_imports().0, 3, "each import is held for its feature");

    // PartA goes: PartB and PartC move up the timeline, so neither is taken as the last evaluation
    // left it, and both replay their held changes without their files being read again.
    doc.remove_component_tree(comp_a).unwrap();
    // Two cores at least, so the work ahead of the timeline runs on any machine.
    let work = counted(|| super::parallel::with_cores(2, || model.evaluate(&doc)));
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(work.imports_read, 0, "PartB and PartC replay: {work:?}");
    assert_eq!(work.imports_prefetched, 0, "and are not read ahead for nothing: {work:?}");
    let mut fresh = Model::new();
    fresh.evaluate(&doc);
    assert_eq!(import_snapshot(&model), import_snapshot(&fresh));
}

/// Snapshot of a model's bodies (name, cache key, owning component, quantized volume, face names)
/// and threads for verifying cached replay matches fresh evaluation identically.
fn import_snapshot(model: &Model) -> (Vec<(String, u64, u64, i64, Vec<String>)>, Vec<ThreadInfo>) {
    let st = model.state();
    let bodies = st
        .bodies
        .iter()
        .map(|b| {
            let vol = (kernel::measure(&b.body).unwrap().volume * 1e6).round() as i64;
            (b.name.clone(), b.key, b.component, vol, (*crate::naming::face_names(b)).clone())
        })
        .collect();
    (bodies, st.threads.clone())
}

/// Deleting an early independent Import component must not re-evaluate later independent Import
/// components — both in-session and on the first edit after opening a saved design — while
/// preserving carried face names and linked cosmetic threads. A saved import whose bodies carry a
/// legacy key safely falls back to evaluating once.
#[test]
fn deleting_an_early_import_keeps_later_independent_imports() {
    let mut doc = Document::new("assembly delete");
    doc.add_feature(FeatureKind::ConstructionPlane { plane: PlaneRef::Origin { name: "XY".into() } }, Some("Datum")).unwrap();
    let (_comp_a, _feat_a) = add_imported_part(&mut doc, "PartA", "BlockA", 0.0, 10.0);
    let (comp_b, _feat_b) = add_imported_part(&mut doc, "PartB", "BlockB", 20.0, 10.0);
    let (_comp_c, feat_c) = add_imported_part(&mut doc, "PartC", "BlockC", 40.0, 10.0);
    let (_comp_d, feat_d) = add_imported_part(&mut doc, "PartD", "BlockD", 60.0, 10.0);
    let (_comp_e, _feat_e) = add_imported_part(&mut doc, "PartE", "BlockE", 80.0, 10.0);

    doc.feature_mut(feat_c).unwrap().link_faces = vec![vec!["F1:top".into(), "F1:bottom".into()]];
    doc.feature_mut(feat_d).unwrap().link_threads = vec![vec![ThreadInfo {
        feature: 0,
        body: String::new(),
        designation: "M8".into(),
        major_diameter: 8.0,
        radius: 4.0,
        pitch: 1.25,
        internal: true,
        axis_point: Vec3::new(65.0, 5.0, 0.0),
        axis: solidcraft_geom::UnitVec3::new(Vec3::Z).unwrap(),
        start: 0.0,
        end: 10.0,
        series: crate::thread_forms::default_series(),
        class: None,
        hand: crate::thread_forms::ThreadHand::default(),
        starts: 1,
    }]];

    let mut model = Model::new();
    let initial = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert_eq!(initial.imports_read, 5, "{initial:?}");

    let saved = model.saved(&doc).unwrap();
    let reopened = Model::adopt(&doc, &saved).unwrap();

    // Mutate PartD's saved body key to simulate a design saved by an older version with a
    // different key: PartD must fall back to evaluating once while PartC and PartE stay cached.
    let mut legacy_saved = model.saved(&doc).unwrap();
    let block_d = legacy_saved.records["model_bodies"].as_array_mut().unwrap().iter_mut().find(|b| b["name"] == "BlockD").unwrap();
    block_d["key"] = serde_json::json!("deadbeef");
    let rekeyed = Model::adopt(&doc, &legacy_saved).unwrap();

    doc.remove_component_tree(comp_b).unwrap();

    let mut fresh = Model::new();
    fresh.evaluate(&doc);
    let expected = import_snapshot(&fresh);
    assert_eq!(expected.0.len(), 4);
    assert_eq!(expected.1.len(), 1);
    assert_eq!(expected.1[0].body, "BlockD");
    assert_eq!(expected.1[0].feature, feat_d);

    for (what, mut candidate, reads) in [("in-session", model, 0), ("opened", reopened, 0), ("opened legacy key", rekeyed, 1)] {
        let work = counted(|| candidate.evaluate(&doc));
        assert!(candidate.results.iter().all(|r| r.error.is_none()), "{what}");
        assert_eq!(work.imports_read, reads, "{what}: {work:?}");
        assert_eq!(candidate.last_recomputed, reads, "{what}: {work:?}");
        assert_eq!(import_snapshot(&candidate), expected, "{what}: cached replay must match fresh evaluation");
    }
}

/// Updating an early independent Import feature (changing its STEP payload and body count) must
/// re-evaluate only that import and reuse every later independent Import feature, both in-session
/// and on the first edit after opening a saved design.
#[test]
fn updating_an_early_import_keeps_later_independent_imports() {
    let mut doc = Document::new("assembly update");
    let (_comp_a, _feat_a) = add_imported_part(&mut doc, "PartA", "BlockA", 0.0, 10.0);
    let (_comp_b, feat_b) = add_imported_part(&mut doc, "PartB", "BlockB", 20.0, 10.0);
    let (_comp_c, _feat_c) = add_imported_part(&mut doc, "PartC", "BlockC", 40.0, 10.0);
    let (_comp_d, _feat_d) = add_imported_part(&mut doc, "PartD", "BlockD", 60.0, 10.0);

    let mut model = Model::new();
    let initial = counted(|| model.evaluate(&doc));
    assert_eq!(initial.imports_read, 4, "{initial:?}");

    let saved = model.saved(&doc).unwrap();
    let reopened = Model::adopt(&doc, &saved).unwrap();

    // Update PartB to carry two bodies instead of one, shifting body indices before PartC and PartD.
    let b1 = kernel::box_solid(Vec3::new(20.0, 0.0, 0.0), Vec3::new(32.0, 12.0, 12.0)).unwrap();
    let b2 = kernel::box_solid(Vec3::new(20.0, 20.0, 0.0), Vec3::new(26.0, 26.0, 6.0)).unwrap();
    let new_step: Arc<str> = kernel::step_export(&[&b1, &b2], "PartB").unwrap().into();
    let f = doc.feature_mut(feat_b).unwrap();
    if let FeatureKind::Import { step, .. } = &mut f.kind {
        *step = new_step;
    }
    f.body_names = vec!["BlockB1".into(), "BlockB2".into()];

    let mut fresh = Model::new();
    fresh.evaluate(&doc);
    let expected = import_snapshot(&fresh);
    assert_eq!(expected.0.len(), 5);

    for (what, mut candidate) in [("in-session", model), ("opened", reopened)] {
        let work = counted(|| candidate.evaluate(&doc));
        assert!(candidate.results.iter().all(|r| r.error.is_none()), "{what}");
        assert_eq!(work.imports_read, 1, "{what}: only the updated import should be read: {work:?}");
        assert_eq!(candidate.last_recomputed, 1, "{what}: only the updated import should recompute: {work:?}");
        assert_eq!(import_snapshot(&candidate), expected, "{what}: cached replay must match fresh evaluation");
    }
}

/// An Import replayed from the cache keeps every other record of the state before it, so a state whose Frame Member
/// end records changed is not that Import's change: replaying it would bring back the old ends.
#[test]
fn an_import_change_needs_the_frame_member_end_records_unchanged() {
    use crate::frame_corners::{EndCut, MemberEnds};
    let before = ModelState::default();
    let mut doc = Document::new("import change");
    let (_, id) = add_imported_part(&mut doc, "Part", "Block", 0.0, 10.0);
    let import = doc.feature(id).unwrap();
    assert!(before.clone().import_change_from(&before, import).is_some(), "nothing else changed: the Import's own change");
    let mut after = before.clone();
    let ends = MemberEnds { body: "Member 1".into(), member: "L1".into(), ends: [EndCut::Square, EndCut::Coped] };
    after.member_ends.insert(3, vec![ends]);
    assert!(after.import_change_from(&before, import).is_none(), "another feature's end records changed");
}

/// Independent Import caching must stay exact when body-name collisions are unchanged, removed, or
/// newly introduced by an earlier edit (both in-session and after opening a saved design).
#[test]
fn import_cache_recomputes_when_body_name_collisions_change() {
    let mut doc = Document::new("assembly collisions");
    let (comp_a, _feat_a) = add_imported_part(&mut doc, "PartA", "Block", 0.0, 10.0);
    let (comp_b, _feat_b) = add_imported_part(&mut doc, "PartB", "Plate", 20.0, 10.0);
    let (_comp_c, feat_c) = add_imported_part(&mut doc, "PartC", "Block", 40.0, 10.0);
    let (_comp_d, _feat_d) = add_imported_part(&mut doc, "PartD", "Cap", 60.0, 10.0);

    let mut model = Model::new();
    let initial = counted(|| model.evaluate(&doc));
    assert_eq!(initial.imports_read, 4, "{initial:?}");
    let names = |m: &Model| m.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&model), ["Block", "Plate", "Block (2)", "Cap"]);

    // 1. Deleting unrelated PartB leaves PartC's blocker ("Block") intact: zero imports re-read.
    doc.remove_component_tree(comp_b).unwrap();
    let work = counted(|| model.evaluate(&doc));
    assert_eq!(work.imports_read, 0, "unrelated delete must keep PartC and PartD cached: {work:?}");
    assert_eq!(model.last_recomputed, 0, "{work:?}");
    assert_eq!(names(&model), ["Block", "Block (2)", "Cap"]);
    let mut fresh = Model::new();
    fresh.evaluate(&doc);
    assert_eq!(import_snapshot(&model), import_snapshot(&fresh));

    // Save this colliding state and reopen it before removing the blocker.
    let saved = model.saved(&doc).unwrap();
    let mut reopened = Model::adopt(&doc, &saved).unwrap();

    // 2. Deleting PartA frees "Block": PartC must re-evaluate and claim "Block", while PartD stays cached.
    doc.remove_component_tree(comp_a).unwrap();
    let mut fresh = Model::new();
    fresh.evaluate(&doc);
    let expected = import_snapshot(&fresh);
    assert_eq!(names(&fresh), ["Block", "Cap"]);

    for (what, candidate) in [("in-session", &mut model), ("opened", &mut reopened)] {
        let work = counted(|| candidate.evaluate(&doc));
        assert_eq!(work.imports_read, 1, "{what}: only PartC should re-evaluate when its blocker disappears: {work:?}");
        assert_eq!(candidate.last_recomputed, 1, "{what}: {work:?}");
        assert_eq!(import_snapshot(candidate), expected, "{what}");
    }
    assert_eq!(names(&model), ["Block", "Cap"]);

    // 3. Introducing a new collision ("Cap" in PartC) before PartD must force PartD to re-evaluate
    //    and disambiguate to "Cap (2)".
    doc.feature_mut(feat_c).unwrap().body_names = vec!["Cap".into()];
    let work = counted(|| model.evaluate(&doc));
    assert_eq!(work.imports_read, 2, "PartC and colliding PartD must both evaluate: {work:?}");
    assert_eq!(model.last_recomputed, 2, "{work:?}");
    assert_eq!(names(&model), ["Cap", "Cap (2)"]);
    let mut fresh = Model::new();
    fresh.evaluate(&doc);
    assert_eq!(import_snapshot(&model), import_snapshot(&fresh));
}

/// A design that stores its imports' body names (any design saved after they were read) deletes a
/// part of one import without reading again the imports after it whose parts were numbered after
/// that part's name: a part takes its stored name wherever that name is free, whatever names come
/// before it, so only the import that lost the part is read again, by a model that read the
/// imports under their stored names and on the first edit after opening the design. A part whose
/// stored name was taken, and so was numbered, still needs the names before it. (In a design of
/// 29 STEP imports, deleting one plate from the first import read later imports again.)
#[test]
fn deleting_a_part_keeps_later_imports_numbered_after_its_name() {
    let mut doc = Document::new("stored import names");
    let mut import = |name: &str, parts: [(Vec3, Vec3); 2], skip: Vec<u64>, stored: [&str; 2]| {
        let solids: Vec<_> = parts.iter().map(|(lo, hi)| kernel::box_solid(*lo, *hi).unwrap()).collect();
        let step: Arc<str> = kernel::step_export(&solids.iter().collect::<Vec<_>>(), name).unwrap().into();
        let comp = doc.add_component(Some(name), 0).unwrap();
        let kind = FeatureKind::Import { file: format!("{name}.step"), step, components: Vec::new(), skip, records: None, body_index: None };
        let id = doc.add_feature(kind, Some(name)).unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.component = comp;
        f.body_names = stored.map(Into::into).to_vec();
        id
    };
    let boxed = |x: f64, y: f64, size: f64| (Vec3::new(x, y, 0.0), Vec3::new(x + size, y + size, size));
    let feat_a = import("StationA", [boxed(0.0, 0.0, 10.0), boxed(0.0, 20.0, 6.0)], Vec::new(), ["Plate", "Gear"]);
    // StationB's first part was deleted before: its plate is the file's second part.
    import("StationB", [boxed(40.0, 20.0, 4.0), boxed(40.0, 0.0, 10.0)], vec![0], ["Spacer", "Plate (2)"]);
    // StationC's gear finds `Gear` taken and is numbered `Gear (2)`; its plate takes its name.
    import("StationC", [boxed(60.0, 0.0, 10.0), boxed(60.0, 20.0, 6.0)], Vec::new(), ["Plate (3)", "Gear"]);

    let mut model = Model::new();
    let initial = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert_eq!(initial.imports_read, 3, "{initial:?}");
    let names = |m: &Model| m.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&model), ["Plate", "Gear", "Plate (2)", "Plate (3)", "Gear (2)"]);
    let saved = model.saved(&doc).unwrap();
    let mut reopened = Model::adopt(&doc, &saved).unwrap();

    // StationA's plate is deleted: the names `Plate (2)` and `Plate (3)` were numbered after it.
    if let FeatureKind::Import { skip, .. } = &mut doc.feature_mut(feat_a).unwrap().kind {
        skip.push(0);
    }
    let mut fresh = Model::new();
    fresh.evaluate(&doc);
    assert_eq!(names(&fresh), ["Gear", "Plate (2)", "Plate (3)", "Gear (2)"]);
    let expected = import_snapshot(&fresh);

    for (what, candidate) in [("stored names read", &mut model), ("opened", &mut reopened)] {
        let work = counted(|| candidate.evaluate(&doc));
        assert!(candidate.results.iter().all(|r| r.error.is_none()), "{what}");
        assert_eq!(work.imports_read, 1, "{what}: only StationA is read again: {work:?}");
        assert_eq!(candidate.last_recomputed, 1, "{what}: {work:?}");
        assert_eq!(import_snapshot(candidate), expected, "{what}: cached replay must match fresh evaluation");
    }

    // A stored name taken by an earlier part still reads the import again: StationB's `Plate (2)`
    // once StationA's gear is named so. StationC's gear was numbered after `Gear`, which is gone
    // now: it is read again and takes `Gear`.
    doc.feature_mut(feat_a).unwrap().body_names = vec!["Plate".into(), "Plate (2)".into()];
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(work.imports_read, 3, "StationA, StationB and StationC: {work:?}");
    assert_eq!(model.last_recomputed, 3, "{work:?}");
    let mut fresh = Model::new();
    fresh.evaluate(&doc);
    assert_eq!(names(&fresh), ["Plate (2)", "Plate (2) (2)", "Plate (3)", "Gear"]);
    assert_eq!(import_snapshot(&model), import_snapshot(&fresh));
}

/// Pinning body names fingerprints the timeline again only from the first renamed feature on
/// (`Model::pinned_prefix`), and gives the fingerprints the full pass gives: random pins
/// on a timeline of boxes, cuts, patterns of features (one placed before its source, as one made
/// with the timeline rolled back is), a suppressed feature and a history marker, after an
/// evaluation and after earlier pins.
#[test]
fn pinning_body_names_fingerprints_as_the_full_pass_does() {
    let kind = |v: serde_json::Value| serde_json::from_value::<FeatureKind>(v).unwrap();
    let mut doc = Document::new("pins");
    let mut ids = Vec::new();
    for i in 0..10 {
        let x = 20.0 * i as f64;
        let b =
            kind(serde_json::json!({"type": "box", "corner": [x, 0.0, 0.0], "length": "10", "width": "10", "height": "10", "operation": "new_body"}));
        ids.push(doc.add_feature(b, None).unwrap());
        if i % 3 == 1 {
            let c = kind(
                serde_json::json!({"type": "cylinder", "axis": [0.0, 0.0, 1.0], "base": [x + 5.0, 5.0, -1.0], "height": "12", "radius": "2", "operation": "cut"}),
            );
            ids.push(doc.add_feature(c, None).unwrap());
        }
    }
    let circular = |features: Vec<u64>| {
        kind(serde_json::json!({"type": "pattern", "features": features, "bodies": [],
            "pattern": {"type": "circular", "angle": "360 deg", "axis": [0.0, 0.0, 1.0], "count": "3", "origin": [0.0, -40.0, 0.0]}}))
    };
    ids.push(doc.add_feature(circular(vec![ids[2]]), None).unwrap());
    // A pattern of a later feature, placed early in the timeline.
    let early = doc.add_feature(circular(vec![ids[9]]), None).unwrap();
    let at = doc.features.iter().position(|f| f.id == early).unwrap();
    let f = doc.features.remove(at);
    doc.features.insert(3, f);
    ids.push(early);
    doc.feature_mut(ids[5]).unwrap().suppressed = true;

    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let fps = |m: &Model| m.results.iter().map(|r| (r.id, r.fingerprint)).collect::<Vec<_>>();
    let mut old = Arc::new(doc);
    let mut model = Model::new();
    model.evaluate_shared(&old);
    let (mut proven, mut kept) = (0, 0);
    for round in 0..60 {
        if round % 20 == 10 {
            // From an evaluation's fingerprints again, with the marker in some rounds.
            let mut d = (*old).clone();
            d.marker = (round == 30).then_some(d.features.len() - 2);
            old = Arc::new(d);
            model.evaluate_shared(&old);
        }
        let mut new = (*old).clone();
        let mut renamed = Vec::new();
        for _ in 0..1 + next(3) {
            let f = &mut new.features[next(old.features.len())];
            let slot = next(3);
            f.body_names.resize(f.body_names.len().max(slot + 1), String::new());
            f.body_names[slot] = format!("Pinned {round} {slot}");
            renamed.push(f.id);
        }
        new.reserved_body_names.insert(format!("Body{}", 100 + round));
        let new = Arc::new(new);
        let start = model.pinned_prefix(&old, &renamed);
        let first = new.features.iter().position(|f| renamed.contains(&f.id)).unwrap();
        assert!(start <= first, "round {round}: kept {start} past the first renamed feature {first}");
        proven += usize::from(start > 0);
        kept += start;
        let mut partial = model.clone();
        partial.refingerprint_shared(&new, start);
        let mut full = model.clone();
        let listed = counted(|| full.refingerprint_shared(&new, 0));
        assert_eq!(fps(&partial), fps(&full), "round {round}");
        // The parameters the evaluation read stand for the pinned design: not worked out again,
        // and the fingerprints are those of the parameters worked out afresh.
        assert_eq!(listed.refingerprint_values, 0, "round {round}");
        let mut fresh = model.clone();
        assert_eq!(counted(|| fresh.refingerprint_from(&new, 0)).refingerprint_values, 1, "round {round}");
        assert_eq!(fps(&fresh), fps(&full), "round {round}");
        assert_ne!(fps(&partial), fps(&model), "round {round}: the names are fingerprinted");
        // The pinned fingerprints prove themselves for the next pin, as the full pass's do.
        assert_eq!(partial.fingerprinted.as_ref().map(|(_, d)| *d), full.fingerprinted.as_ref().map(|(_, d)| *d));
        model = partial;
        old = new;
    }
    assert!(proven > 40 && kept > 0, "the stored fingerprints were reused: {proven} rounds, {kept} results");

    // No proof, no reuse: results changed since, another design, or the design about to change
    // in place.
    let last = [*ids.last().unwrap()];
    assert!(model.pinned_prefix(&old, &last) > 0);
    let mut changed = model.clone();
    changed.results[0].fingerprint ^= 1;
    assert_eq!(changed.pinned_prefix(&old, &last), 0);
    assert_eq!(model.pinned_prefix(&Arc::new((*old).clone()), &last), 0);
    let mut forgot = model.clone();
    forgot.forget_fingerprints();
    assert_eq!(forgot.pinned_prefix(&old, &last), 0);
}

/// A design evaluated ahead, on a worker thread of its own, fingerprints its features from the
/// texts the window's evaluation wrote: none is written out again there (the store was per
/// thread, and every ahead run started it empty), and the fingerprints are the same.
#[test]
fn an_evaluation_on_another_thread_reuses_the_written_features() {
    let mut doc = Document::new("ahead");
    for i in 0..40 {
        let x = 20.0 * i as f64;
        let b = serde_json::json!({"type": "box", "corner": [x, 0.0, 0.0], "length": "10", "width": "10", "height": "10", "operation": "new_body"});
        doc.add_feature(serde_json::from_value(b).unwrap(), None).unwrap();
    }
    let mut window = Model::new();
    let first = written(|| window.evaluate(&doc));
    assert!(first >= doc.features.len(), "{first} written");
    let fps = |m: &Model| m.results.iter().map(|r| r.fingerprint).collect::<Vec<_>>();
    let (doc2, mut ahead) = (doc.clone(), window.clone());
    ahead.no_cache = true;
    let (work, ahead_fps) = std::thread::spawn(move || {
        let work = written(|| ahead.evaluate(&doc2));
        (work, fps(&ahead))
    })
    .join()
    .unwrap();
    assert_eq!(work, 0, "features written out again");
    assert_eq!(ahead_fps, fps(&window));
}

/// A design of `n` boxes along X, `size` mm tall: its features numbered from 1, as every design's.
fn boxes(name: &str, n: usize, size: f64) -> Document {
    let mut doc = Document::new(name);
    for i in 0..n {
        let x = 20.0 * i as f64;
        let h = size.to_string();
        let b = serde_json::json!({"type": "box", "corner": [x, 0.0, 0.0], "length": "10", "width": "10", "height": h, "operation": "new_body"});
        doc.add_feature(serde_json::from_value(b).unwrap(), None).unwrap();
    }
    doc
}

/// The first box of `doc` given another width each `round`.
fn edit_first_box(doc: &mut Document, round: usize) {
    let id = doc.features[0].id;
    if let FeatureKind::Box { width, .. } = &mut doc.feature_mut(id).unwrap().kind {
        let w = if round.is_multiple_of(2) { "11" } else { "10" };
        *width = w.into();
    }
}

/// Two designs evaluated in turn, their first feature edited before each evaluation: the
/// texts written out to fingerprint their features. When the texts were kept for every design
/// together, by id, the two designs (both numbered from 1) took each other's places, and each
/// evaluation wrote out every feature again; each evaluator keeps its own now, and writes out
/// only the feature edited. `designs[i]` is evaluated by `models[i]`.
fn texts_written_in_turn(designs: &mut [Document; 2], models: &mut [Model; 2], rounds: usize) -> Vec<usize> {
    let mut work = Vec::new();
    for round in 0..rounds {
        for (doc, model) in designs.iter_mut().zip(models.iter_mut()) {
            edit_first_box(doc, round);
            work.push(written(|| model.evaluate(doc)));
        }
    }
    work
}

/// Two designs open side by side, evaluated in turn, find the texts of their own features: each
/// evaluation writes out only the feature edited, and the fingerprints are those of each design
/// evaluated on its own.
#[test]
fn two_designs_evaluated_in_turn_write_out_only_what_changed() {
    let mut designs = [boxes("a", 30, 10.0), boxes("b", 30, 12.0)];
    let ids = |doc: &Document| doc.features.iter().map(|f| f.id).collect::<Vec<_>>();
    assert_eq!(ids(&designs[0]), ids(&designs[1]), "the same ids in both designs");
    let mut models = [Model::new(), Model::new()];
    for (doc, model) in designs.iter().zip(models.iter_mut()) {
        model.evaluate(doc);
    }
    let work = texts_written_in_turn(&mut designs, &mut models, 4);
    assert_eq!(work, vec![1; 8], "texts written out by each evaluation");
    let fps = |m: &Model| m.results.iter().map(|r| r.fingerprint).collect::<Vec<_>>();
    for (doc, model) in designs.iter().zip(models.iter()) {
        let mut alone = Model::new();
        alone.evaluate(doc);
        assert_eq!(fps(model), fps(&alone), "{}", doc.name);
    }
}

/// Bench for the texts kept to fingerprint features, in the dev profile (the counts are the same
/// in every profile; the time is only indicative):
/// `cargo test -p solidcraft-doc --lib bench_fingerprint_texts_of_two_designs -- --ignored --nocapture`
/// Two designs of `N` boxes evaluated in turn, the first box of each edited before each
/// evaluation: the texts written out, and, once both evaluators are dropped, how many of the
/// last design's texts are still held (found again with no evaluator).
#[test]
#[ignore = "bench"]
fn bench_fingerprint_texts_of_two_designs() {
    use std::time::Instant;
    let (n, rounds) = (200usize, 6usize);
    let mut designs = [boxes("a", n, 10.0), boxes("b", n, 12.0)];
    let mut models = [Model::new(), Model::new()];
    for (doc, model) in designs.iter().zip(models.iter_mut()) {
        model.evaluate(doc);
    }
    let start = Instant::now();
    let work: usize = texts_written_in_turn(&mut designs, &mut models, rounds).iter().sum();
    let ms = start.elapsed().as_secs_f64() * 1e3;
    drop(models);
    let steps = ImportDigests::default();
    let again = written(|| {
        for f in &designs[1].features {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            hash_feature_json(f, &steps, &mut h);
        }
    });
    let kept = n - again;
    println!("FINGERPRINT_TEXTS designs=2 features={n} evaluations={} written={work} kept_after_close={kept} ms={ms:.1}", 2 * rounds);
}

/// A 10 mm square plate per hole along X, 4 mm thick, in component `comp`, with `holes` square
/// holes cut through it by boxes drawn in component `tools` (the plate's own, usually). The
/// plate's body name.
fn plate_with_holes(doc: &mut Document, comp: u64, tools: u64, holes: usize) -> String {
    let length = format!("{}", 10 * holes.max(1));
    let kind = FeatureKind::Box {
        corner: point_expr(Vec3::ZERO),
        length: length.into(),
        width: "10".into(),
        height: "4".into(),
        operation: Operation::NewBody,
        centred: false,
        turn: None,
    };
    let plate = doc.add_feature(kind, None).unwrap();
    doc.feature_mut(plate).unwrap().component = comp;
    let mut model = Model::new();
    model.evaluate(doc);
    let body = model.state().bodies.iter().find(|b| b.feature == plate).unwrap().name.clone();
    for k in 0..holes {
        let corner = point_expr(Vec3::new(10.0 * k as f64 + 4.0, 4.0, -1.0));
        let kind = FeatureKind::Box {
            corner,
            length: "2".into(),
            width: "2".into(),
            height: "6".into(),
            operation: Operation::Cut,
            centred: false,
            turn: None,
        };
        let id = doc.add_feature(kind, None).unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.component = tools;
        f.participants = vec![body.clone()];
    }
    body
}

fn place(doc: &mut Document, comp: u64, m: Mat) {
    doc.occurrences.iter_mut().find(|o| o.component == comp).unwrap().transform = m;
}

fn volume(model: &Model, body: &str) -> f64 {
    kernel::measure(&model.state().body(body).unwrap().body).unwrap().volume
}

/// A cam's profile is read from the cam's bodies, and their meshes are made once: a solve that
/// moves the parts does not mesh them again. Every turn of the cam worked the profile out again,
/// and the mesh of every body of the cam's component was the cost of it (#3389).
#[test]
fn a_cams_profile_is_meshed_once() {
    use crate::joints::cam::CamProfile;
    use crate::joints::{Joint, JointKind, JointOrigin, Snap};
    let mut doc = Document::new("cam");
    let comp = doc.add_component(Some("Cam"), 0).unwrap();
    // The cam's body: a cylinder in the cam's own component.
    let kind = FeatureKind::Cylinder {
        base: point_expr(Vec3::ZERO),
        axis: crate::dir_expr(Vec3::Z),
        radius: "5".into(),
        height: "10".into(),
        operation: Operation::NewBody,
        references: Vec::new(),
    };
    let id = doc.add_feature(kind, None).unwrap();
    doc.feature_mut(id).unwrap().component = comp;
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    let st = model.state();
    let occurrence = doc.occurrences.iter().find(|o| o.component == comp).unwrap().id;
    // The joint that turns the cam, and the profile picked on the cam's body.
    let origin = |occ: u64| JointOrigin::new(occ, Snap::Point { point: Vec3::ZERO, z: None, x: None });
    let joint = Joint {
        id: 1,
        name: "Cam".into(),
        kind: JointKind::Revolute,
        a: origin(0),
        b: origin(occurrence),
        values: Vec::new(),
        limits: Vec::new(),
        dynamics: Vec::new(),
        flip: false,
        offset: 0.0,
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        offset_xy: [0.0; 2],
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
    };
    let profile = CamProfile::Edges { occurrence, picks: vec![Vec3::new(5.0, 0.0, 10.0)], names: Vec::new() };
    let work = counted(|| {
        crate::joints::cam::profile_points(&doc, &st, &profile, &joint, (&crate::IDENTITY, &crate::IDENTITY)).unwrap();
    });
    assert_eq!(work.cam_meshes, 1, "the retained curves are sampled once: {work:?}");
    let work = counted(|| {
        crate::joints::cam::profile_points(&doc, &st, &profile, &joint, (&crate::IDENTITY, &crate::IDENTITY)).unwrap();
    });
    assert_eq!(work.cam_meshes, 0, "the retained curve samples are kept: {work:?}");
}

#[test]
fn turning_a_joint_between_parts_cuts_no_hole_again() {
    let mut doc = Document::new("two parts");
    let base = doc.add_component(Some("Base"), 0).unwrap();
    let arm = doc.add_component(Some("Arm"), 0).unwrap();
    let base_plate = plate_with_holes(&mut doc, base, base, 3);
    let arm_plate = plate_with_holes(&mut doc, arm, arm, 3);
    place(&mut doc, arm, rigid(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO, Vec3::Z, 0.0));
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert!((volume(&model, &base_plate) - (1200.0 - 3.0 * 16.0)).abs() < 1e-6);
    // Turning the arm (as a revolute joint does) moves it and nothing else: each part's holes
    // stay cut in its own frame, so no hole is cut again.
    for step in 1..=3 {
        place(&mut doc, arm, rigid(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO, Vec3::Z, 0.3 * f64::from(step)));
        model.evaluate(&doc);
        assert_eq!(model.last_recomputed, 0, "step {step}");
        assert!((volume(&model, &arm_plate) - (1200.0 - 3.0 * 16.0)).abs() < 1e-6);
    }
    // Moving both parts together changes nothing between them either.
    for comp in [base, arm] {
        place(&mut doc, comp, rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    }
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 0);
}

#[test]
fn a_coil_cut_recipe_requires_a_numeric_axis() {
    let mut doc = Document::new("coil cut");
    let kind = serde_json::from_value(serde_json::json!({
        "type": "coil", "base": ["0", "0", "0"], "diameter": "20", "pitch": "8",
        "turns": "2", "section_size": "1", "operation": "cut"
    }))
    .unwrap();
    let coil = doc.add_feature(kind, None).unwrap();
    let feature = doc.feature(coil).unwrap();
    let vals = BTreeMap::new();
    assert!(super::tool_recipe(&doc, feature, &vals).is_some());

    let mut referenced = feature.clone();
    let FeatureKind::Coil { axis_ref, .. } = &mut referenced.kind else { panic!("expected a Coil") };
    *axis_ref = Some(AxisRef::Construction { feature: 1.into() });
    assert!(super::tool_recipe(&doc, &referenced, &vals).is_none());
}

#[test]
fn a_tool_cutting_another_part_cuts_again_when_that_part_moves() {
    let mut doc = Document::new("cross part");
    let tools = doc.add_component(Some("Tools"), 0).unwrap();
    let plate = doc.add_component(Some("Plate"), 0).unwrap();
    let other = doc.add_component(Some("Other"), 0).unwrap();
    // The other part first, so the cut across parts is the last feature: it alone is evaluated
    // again when it changes.
    plate_with_holes(&mut doc, other, other, 1);
    let body = plate_with_holes(&mut doc, plate, tools, 1);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert!((volume(&model, &body) - (400.0 - 16.0)).abs() < 1e-6);
    // An unrelated part moving: the cut keeps its result.
    place(&mut doc, other, rigid(Vec3::new(0.0, 40.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 0);
    // The plate moving away from the tool by 5 mm: the hole is cut again where the tool now meets
    // it, half of it on the plate.
    place(&mut doc, plate, rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 1);
    assert!((volume(&model, &body) - (400.0 - 8.0)).abs() < 1e-6, "{}", volume(&model, &body));
    // The tool's part following it: the hole is where it was at first, the first result again.
    place(&mut doc, tools, rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 0);
    assert!((volume(&model, &body) - (400.0 - 16.0)).abs() < 1e-6, "{}", volume(&model, &body));
}

/// A combine whose tool is a further placement's body (`Bit (Drill:2)`) reads that placement
/// alone. A component or another placement added elsewhere keeps the combine's result; moving
/// the tool's own placement cuts again. Reading every placement cut each such combine again
/// for every occurrence added anywhere in the design.
#[test]
fn a_combine_with_a_placed_copys_tool_keeps_its_result_when_other_placements_are_added() {
    let boxed = |corner: Vec3, length: &str, height: &str| FeatureKind::Box {
        corner: point_expr(corner),
        length: length.into(),
        width: length.into(),
        height: height.into(),
        operation: Operation::NewBody,
        centred: false,
        turn: None,
    };
    let mut doc = Document::new("copy tool");
    let board = doc.add_feature(boxed(Vec3::ZERO, "100", "10"), None).unwrap();
    let drill = doc.add_component(Some("Drill"), 0).unwrap();
    let bit = doc.add_feature(boxed(Vec3::new(-50.0, -50.0, 5.0), "10", "5"), None).unwrap();
    doc.feature_mut(bit).unwrap().component = drill;
    let copy = doc.add_occurrence(drill, 0, rigid(Vec3::new(70.0, 70.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0)).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let st = model.state();
    let name_of = |id: u64| st.bodies.iter().find(|b| b.feature == id).unwrap().name.clone();
    let (board, tool) = (name_of(board), crate::WorldNames::new(&doc, &st).name(&name_of(bit), drill, &[copy]));
    let kind = FeatureKind::Combine {
        target: board.clone().into(),
        tools: vec![tool.into()],
        tool_features: Vec::new(),
        operation: Operation::Cut,
        keep_tools: true,
        offset: None,
        offset_edges: OffsetEdges::Sharp,
        offset_faces: Vec::new(),
        offset_radius: None,
        placement: Vec::new(),
    };
    let combine = doc.add_feature(kind, None).unwrap();
    model.evaluate(&doc);
    assert!(model.result(combine).is_some_and(|r| r.error.is_none()), "{:?}", model.result(combine));
    assert!((volume(&model, &board) - (100_000.0 - 500.0)).abs() < 1e-6, "{}", volume(&model, &board));
    // A new component and another placement of the drill, away from the board: nothing to cut again.
    doc.add_component(Some("Other"), 0).unwrap();
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 0, "component added");
    doc.add_occurrence(drill, 0, rigid(Vec3::new(500.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0)).unwrap();
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 0, "placement added");
    // The tool's own placement moved off the board: the hole goes with it.
    doc.occurrences.iter_mut().find(|o| o.id == copy).unwrap().transform = rigid(Vec3::new(300.0, 300.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 1, "tool moved");
    assert!((volume(&model, &board) - 100_000.0).abs() < 1e-6, "{}", volume(&model, &board));
}

/// A placement takes the next item id, but builds nothing: the shared evaluation's proof must
/// keep the model rather than evaluate the whole timeline again for every copy (#1147).
#[test]
fn adding_a_placement_keeps_the_placement_reuse_proof() {
    let mut doc = Document::new("adding a placement");
    let comp = doc.add_component(Some("Part"), 0).unwrap();
    let cube = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "10".into(),
                width: "10".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("Cube"),
        )
        .unwrap();
    doc.feature_mut(cube).unwrap().component = comp;
    let mut doc = Arc::new(doc);
    let mut model = Model::new();
    assert!(model.evaluate_shared(&doc), "initial evaluation must run");
    let state = model.state();
    let next_id = doc.next_id;
    let occurrence = Arc::make_mut(&mut doc).add_occurrence(comp, 0, rigid(Vec3::new(20.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0)).unwrap();
    assert!(occurrence >= next_id && doc.next_id > next_id, "the placement took a new id");
    assert!(!model.evaluate_shared(&doc), "adding a placement must keep the placement proof");
    assert_eq!(model.last_recomputed, 0);
    assert!(Arc::ptr_eq(&state, &model.state()), "the evaluated model is kept");
}

/// A root design with two 10 x 10 x 4 mm plates, "Plate" at the origin and "Other" 30 mm along Y,
/// and a sketch on origin plane `plane` of the rectangle `profile` spans (opposite corners, in mm):
/// (the plate part, the other part, the sketch).
fn two_plates_and_a_sketch(doc: &mut Document, plane: &str, profile: [Vec2; 2]) -> (u64, u64, u64) {
    let plate = doc.add_component(Some("Plate"), 0).unwrap();
    let other = doc.add_component(Some("Other"), 0).unwrap();
    place(doc, other, rigid(Vec3::new(0.0, 30.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    plate_with_holes(doc, other, other, 0);
    plate_with_holes(doc, plate, plate, 0);
    let mut sk = Sketch::new();
    let [a, c] = profile;
    let p = [a, Vec2::new(c.x, a.y), c, Vec2::new(a.x, c.y)].map(|q| sk.add_point(q, None).unwrap());
    for k in 0..4 {
        sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
    }
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: plane.into() }, sketch: sk }, None).unwrap();
    (plate, other, sketch)
}

/// `kind` added to the root with its face points named after the faces under them, as the
/// command that makes it names them.
fn add_named(doc: &mut Document, kind: FeatureKind) -> u64 {
    let mut model = Model::new();
    model.evaluate(doc);
    let names = face_point_names(doc, &model.state(), &kind, 0).unwrap();
    assert!(names.iter().all(|n| !n.is_empty()), "{names:?}");
    let id = doc.add_feature(kind, None).unwrap();
    doc.feature_mut(id).unwrap().face_names = names;
    id
}

/// An extrude in the root from the top of the plate (z 4) 6 mm up, over 2 to 8 mm on X and Y.
fn extrude_from_the_plate(doc: &mut Document) -> (u64, u64, u64) {
    let (plate, other, sketch) = two_plates_and_a_sketch(doc, "XY", [Vec2::new(2.0, 2.0), Vec2::new(8.0, 8.0)]);
    let kind = FeatureKind::Extrude {
        thin: None,
        sketch: SketchId(sketch),
        profiles: ProfileSel::All,
        extent: serde_json::from_value(serde_json::json!({"distance": "6", "from": [5.0, 5.0, 4.0]})).unwrap(),
        operation: Operation::NewBody,
        targets: vec![],
        target_features: Vec::new(),
    };
    (plate, other, add_named(doc, kind))
}

/// Where the body feature `id` made has its centre.
fn centroid_of(model: &Model, id: u64) -> Vec3 {
    let st = model.state();
    kernel::measure(&st.bodies.iter().find(|b| b.feature == id).unwrap().body).unwrap().centroid
}

/// An extrude from a face of the plate reads where the plate is, and nothing else (#6325): a
/// joint moving another part leaves its result, and every result after it, as it was.
#[test]
fn an_extrude_from_its_own_part_keeps_its_result_when_another_part_moves() {
    let mut doc = Document::new("from object");
    let (plate, other, extrude) = extrude_from_the_plate(&mut doc);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert!((centroid_of(&model, extrude).z - 7.0).abs() < 1e-6, "{:?}", centroid_of(&model, extrude));
    place(&mut doc, other, rigid(Vec3::new(0.0, 40.0, 3.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 0);
    // The plate lifted 5 mm: the extrude starts on its top where it is now (#928).
    place(&mut doc, plate, rigid(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 1);
    assert!((centroid_of(&model, extrude).z - 12.0).abs() < 1e-6, "{:?}", centroid_of(&model, extrude));
}

/// A revolve To a face of the plate, as the extrude from it: it turns again only when the plate
/// moves.
#[test]
fn a_revolve_to_its_own_part_keeps_its_result_when_another_part_moves() {
    let mut doc = Document::new("revolve to object");
    let (plate, other, sketch) = two_plates_and_a_sketch(&mut doc, "XZ", [Vec2::new(12.0, 0.0), Vec2::new(15.0, 2.0)]);
    let kind = FeatureKind::Revolve {
        sketch: SketchId(sketch),
        profiles: ProfileSel::All,
        axis: AxisRef::SketchAxis { axis: "y".into() },
        angle: "90 deg".into(),
        operation: Operation::NewBody,
        targets: vec![],
        target_features: Vec::new(),
        angle2: None,
        symmetric: false,
        convention: Default::default(),
        join_profile_arcs: false,
        join_profile_curves: false,
        to: Some(serde_json::from_value(serde_json::json!([5.0, 5.0, 4.0])).unwrap()),
        to_ref: None,
    };
    let revolve = add_named(&mut doc, kind);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    let turned = volume(&model, &model.state().bodies.iter().find(|b| b.feature == revolve).unwrap().name.clone());
    place(&mut doc, other, rigid(Vec3::new(0.0, 40.0, 3.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 0);
    // The plate turned a quarter about Z: the revolve turns to its top where it is now.
    place(&mut doc, plate, rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2));
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 1);
    let now = volume(&model, &model.state().bodies.iter().find(|b| b.feature == revolve).unwrap().name.clone());
    assert!((now - turned).abs() > 1.0, "{turned} then {now}");
}

/// A From face without a name is found by its point, on whatever body lies there: moving any
/// part extrudes again.
#[test]
fn an_extrude_from_a_face_without_a_name_extrudes_again_when_any_part_moves() {
    let mut doc = Document::new("from a point");
    let (_, other, extrude) = extrude_from_the_plate(&mut doc);
    doc.feature_mut(extrude).unwrap().face_names.clear();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!((centroid_of(&model, extrude).z - 7.0).abs() < 1e-6, "{:?}", centroid_of(&model, extrude));
    place(&mut doc, other, rigid(Vec3::new(0.0, 40.0, 3.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 1);
}

/// A From on a construction plane names no face (#8527), and the plane can stand on any part:
/// moving any part extrudes again, as a From face without a name does.
#[test]
fn an_extrude_from_a_construction_plane_extrudes_again_when_any_part_moves() {
    let mut doc = Document::new("from a plane");
    let (_, other, sketch) = two_plates_and_a_sketch(&mut doc, "XY", [Vec2::new(2.0, 2.0), Vec2::new(8.0, 8.0)]);
    let extent = serde_json::json!({
        "distance": "6",
        "from": [5.0, 5.0, 4.0],
        "from_ref": {"type": "plane", "plane": {"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": "4"}},
    });
    let kind = FeatureKind::Extrude {
        thin: None,
        sketch: SketchId(sketch),
        profiles: ProfileSel::All,
        extent: serde_json::from_value(extent).unwrap(),
        operation: Operation::NewBody,
        targets: vec![],
        target_features: vec![],
    };
    let extrude = doc.add_feature(kind, None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert!((centroid_of(&model, extrude).z - 7.0).abs() < 1e-6, "{:?}", centroid_of(&model, extrude));
    place(&mut doc, other, rigid(Vec3::new(0.0, 40.0, 3.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 1);
}

#[test]
fn a_body_is_measured_once_while_it_stays_the_same() {
    let mut doc = Document::new("measured once");
    let cylinder = |doc: &mut Document, x: f64| {
        let kind = FeatureKind::Cylinder {
            base: point_expr(Vec3::new(x, 0.0, 0.0)),
            axis: crate::dir_expr(Vec3::Z),
            radius: "2".into(),
            height: "10".into(),
            operation: Operation::NewBody,
            references: Vec::new(),
        };
        doc.add_feature(kind, None).unwrap();
    };
    cylinder(&mut doc, 0.0);
    cylinder(&mut doc, 10.0);
    let mut model = Model::new();
    model.evaluate(&doc);
    let measure_all = |st: &ModelState| {
        for b in &st.bodies {
            b.measure().unwrap();
        }
    };
    let first = model.state();
    assert_eq!(counted(|| measure_all(&first)).measures, 2);
    assert_eq!(counted(|| measure_all(&first)).measures, 0, "measured again");
    // A feature added: only its body is new.
    cylinder(&mut doc, 20.0);
    model.evaluate(&doc);
    let st = model.state();
    assert_eq!(counted(|| measure_all(&st)).measures, 1);
    // A body replaced in its holder is measured as it is now; the others keep theirs.
    let mut replaced = st.bodies[0].clone();
    replaced.body = kernel::box_solid(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)).unwrap();
    assert!((replaced.measure().unwrap().volume - 6.0).abs() < 1e-9);
    assert!((st.bodies[0].measure().unwrap().volume - first.bodies[0].measure().unwrap().volume).abs() < 1e-12);
}

#[test]
fn placed_bodies_taken_as_before_keep_their_measure() {
    let mut doc = Document::new("placed measure");
    let component = doc.add_component(Some("Part"), 0).unwrap();
    doc.body_components.insert("Pin".into(), component);
    doc.occurrences[0].transform = rigid(Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO, Vec3::Y, 0.3);
    let mut state = ModelState::default();
    state.bodies.push(ModelBody::new("Pin".into(), kernel::cylinder(Vec3::ZERO, Vec3::Z, 2.0, 8.0).unwrap(), 1));
    let mut cache = PlacedBodies::default();
    let before = world_state_reusing(&doc, &state, &mut cache).unwrap();
    let centroid = before.bodies[0].measure().unwrap().centroid;
    let again = world_state_reusing(&doc, &state, &mut cache).unwrap();
    assert_eq!(counted(|| assert_eq!(again.bodies[0].measure().unwrap().centroid, centroid)).measures, 0);
}

/// #7961 review: a placed body taken as before keeps the whole edges' table a hover made, so the
/// next hover after the world is rebuilt (another active component) reads it instead of working
/// the body's faces out again.
#[test]
fn placed_bodies_taken_as_before_keep_their_whole_edge_table() {
    let mut doc = Document::new("placed whole edges");
    let component = doc.add_component(Some("Part"), 0).unwrap();
    doc.body_components.insert("Pin".into(), component);
    doc.occurrences[0].transform = rigid(Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO, Vec3::Y, 0.3);
    let pin = kernel::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
    let slot = kernel::box_solid(Vec3::new(-1.0, -10.0, 9.0), Vec3::new(1.0, 10.0, 12.0)).unwrap();
    let mut state = ModelState::default();
    state.bodies.push(ModelBody::new("Pin".into(), kernel::boolean(&pin, &slot, kernel::BoolOp::Cut).unwrap().unwrap(), 1));
    let mut cache = PlacedBodies::default();
    let before = world_state_reusing(&doc, &state, &mut cache).unwrap();
    let hovered = before.bodies[0].whole_edge(0);
    assert!(before.bodies[0].running_on_ready(), "the hover made the table");
    let again = world_state_reusing(&doc, &state, &mut cache).unwrap();
    assert!(again.bodies[0].running_on_ready(), "the placed body taken again keeps it");
    assert!(Arc::ptr_eq(&before.bodies[0].running_on(), &again.bodies[0].running_on()), "one table");
    assert_eq!(again.bodies[0].whole_edge(0), hovered);
}

#[test]
fn shared_evaluation_requires_its_actual_model_and_unmodified_geometry_inputs() {
    let mut doc = Document::new("shared evaluation");
    let feature = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "2".into(),
                width: "3".into(),
                height: "4".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    let mut doc = Arc::new(doc);
    let mut model = Model::new();
    assert!(model.evaluate_shared(&doc));
    let original = model.state();
    assert!(!model.evaluate_shared(&doc));
    assert_eq!(model.last_recomputed, 0);
    assert!(Arc::ptr_eq(&original, &model.state()));

    // A geometry edit must be seen even when a caller did not evaluate it before moving.
    let FeatureKind::Box { length, .. } = &mut Arc::make_mut(&mut doc).feature_mut(feature).unwrap().kind else { panic!("box") };
    *length = "5".into();
    assert!(model.evaluate_shared(&doc));
    assert!((model.state().bodies[0].measure().unwrap().volume - 60.).abs() < 1e-8);
    assert!((original.bodies[0].measure().unwrap().volume - 24.).abs() < 1e-8);
    assert!(!model.evaluate_shared(&doc));

    let mut other_doc = (*doc).clone();
    let FeatureKind::Box { length, .. } = &mut other_doc.feature_mut(feature).unwrap().kind else { panic!("box") };
    *length = "7".into();
    let mut other = Model::new();
    other.evaluate(&other_doc);
    model.results = other.results;
    assert!(model.evaluate_shared(&doc), "replaced results cannot use the retained proof");
    assert_eq!(model.state().bodies.len(), 1);
    model.no_cache = true;
    assert!(model.evaluate_shared(&doc));
    model.no_cache = false;
    assert!(model.evaluate_shared(&doc));
    let ahead = model.clone();
    model.prime(&ahead);
    assert!(model.evaluate_shared(&doc), "primed results use normal evaluation");
    model.unprime();
    assert!(model.evaluate_shared(&doc));
    model.evaluate(&doc);
    assert!(model.evaluate_shared(&doc), "the borrowed-document API invalidates the shared-input proof");
    Arc::make_mut(&mut doc).set_param("Width", "6 mm", None, None).unwrap();
    let FeatureKind::Box { width, .. } = &mut Arc::make_mut(&mut doc).feature_mut(feature).unwrap().kind else { panic!("box") };
    *width = "Width".into();
    assert!(model.evaluate_shared(&doc));
    assert!((model.state().bodies[0].measure().unwrap().volume - 120.).abs() < 1e-8);
    Arc::make_mut(&mut doc).set_param("Width", "9 mm", None, None).unwrap();
    assert!(model.evaluate_shared(&doc));
    assert!((model.state().bodies[0].measure().unwrap().volume - 180.).abs() < 1e-8);
    // A primitive's label can change its result without replacing the geometry state.
    // Restoring the earlier document must restore that label and fingerprint too.
    let name = doc.feature(feature).unwrap().name.clone();
    let mut renamed = (*doc).clone();
    renamed.feature_mut(feature).unwrap().name = "Renamed box".into();
    assert!(model.rename_feature(&renamed, feature));
    assert!(model.evaluate_shared(&doc), "refingerprinted results must not keep the old shared-input proof");
    assert_eq!(model.result(feature).unwrap().name, name);
    assert!(model.is_current(&doc));
}

#[test]
fn shared_imported_mesh_inputs_keep_payload_identity_and_invalidate_replacements() {
    let mut doc = Document::new("shared mesh input");
    let component = doc.add_component(Some("Part"), 0).unwrap();
    let feature = doc
        .add_feature(
            FeatureKind::MeshImport {
                file: "triangle.stl".into(),
                meshes: vec![MeshData {
                    name: "Triangle".into(),
                    positions: Arc::from([0., 0., 0., 1., 0., 0., 0., 1., 0.]),
                    triangles: Arc::from([0, 1, 2]),
                    color: None,
                    corner_normals: Default::default(),
                    fan_diagonals: Default::default(),
                }],
            },
            None,
        )
        .unwrap();
    doc.feature_mut(feature).unwrap().component = component;
    let mut doc = Arc::new(doc);
    let mut model = Model::new();
    assert!(model.evaluate_shared(&doc));
    let original = model.state();
    Arc::make_mut(&mut doc).occurrences[0].transform = rigid(Vec3::new(10., 0., 0.), Vec3::ZERO, Vec3::Z, 0.3);
    assert!(!model.evaluate_shared(&doc));
    assert!(Arc::ptr_eq(&original, &model.state()));
    for edit in 0..6 {
        let FeatureKind::MeshImport { meshes, .. } = &mut Arc::make_mut(&mut doc).feature_mut(feature).unwrap().kind else { panic!("mesh") };
        let mesh = &mut meshes[0];
        match edit {
            0 => Arc::make_mut(&mut mesh.positions)[3] = 2.,
            1 => Arc::make_mut(&mut mesh.triangles).swap(1, 2),
            2 => mesh.color = Some([0.2, 0.4, 0.6]),
            3 => mesh.name = "Renamed".into(),
            4 => mesh.corner_normals = Arc::from([0., 1., 1., 0., 1., 1., 0., 1., 1.]),
            _ => mesh.positions = Arc::from(mesh.positions.to_vec()),
        }
        assert!(model.evaluate_shared(&doc), "mesh edit {edit} must invalidate");
        assert!(model.results.iter().all(|r| r.error.is_none()));
        let mut fresh = Model::new();
        fresh.no_cache = true;
        fresh.evaluate(&doc);
        let (actual, expected) = (model.state(), fresh.state());
        assert_eq!(actual.bodies[0].name, expected.bodies[0].name);
        let (actual, expected) = (actual.bodies[0].mesh(), expected.bodies[0].mesh());
        assert_eq!(actual.positions, expected.positions);
        assert_eq!(actual.triangles, expected.triangles);
        assert_eq!(actual.normals, expected.normals);
        assert!(!model.evaluate_shared(&doc));
    }
}

#[test]
fn mesh_import_reuses_the_validated_body_only_for_its_input_arrays() {
    let mesh = crate::MeshData {
        name: "Triangle".into(),
        positions: vec![0., 0., 0., 1., 0., 0., 0., 1., 0.].into(),
        triangles: vec![0, 1, 2].into(),
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
        color: None,
    };
    let mut doc = Document::default();
    let id = doc.add_feature(FeatureKind::MeshImport { file: "triangle.stl".into(), meshes: vec![mesh.clone()] }, None).unwrap();
    let prepared = PreparedMeshImport::build(std::slice::from_ref(&mesh)).unwrap();
    let built = prepared.body(0, &mesh).unwrap().clone();

    let mut model = Model::default();
    model.prime_mesh_import(id, prepared);
    model.evaluate(&doc);
    assert!(model.state().bodies[0].body.same_shape(&built));
    assert!(model.prepared_meshes.is_none());

    // A prepared body for the same feature cannot replace new shading data.
    let prepared = PreparedMeshImport::build(&[mesh]).unwrap();
    let FeatureKind::MeshImport { meshes, .. } = &mut doc.feature_mut(id).unwrap().kind else { panic!("mesh import") };
    meshes[0].corner_normals = vec![0., 0., 1., 0., 0., 1., 0., 0., 1.].into();
    model.prime_mesh_import(id, prepared);
    model.evaluate(&doc);
    let state = model.state();
    let body = &state.bodies[0].body;
    assert!(!body.same_shape(&built));
    assert_eq!(body.triangle_corner_normals().unwrap().len(), 1);
}

#[test]
fn shared_evaluation_refreshes_live_sketches_and_keeps_unknown_features_conservative() {
    let mut doc = Document::new("live and unknown inputs");
    let feature = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(2., 1.)), None).unwrap();
    let mut doc = Arc::new(doc);
    let mut model = Model::new();
    assert!(model.evaluate_shared(&doc));
    assert!(!model.evaluate_shared(&doc));
    let solved = model.state().sketch(feature).unwrap().clone();
    let mut live = solved.sketch.clone();
    live.points[1].pos.y += 2.;
    assert!(model.show_live_sketch(feature, live, solved.report.clone()));
    assert!(model.is_stale());
    assert!(model.evaluate_shared(&doc));
    assert!(!model.is_stale());
    assert_eq!(model.state().sketch(feature).unwrap().sketch.points, solved.sketch.points);
    // A construction point is not classified for placement-only reuse (its definition may name
    // any part's geometry), even when, as here, it is given by numbers.
    let at = crate::construct::GeoRef::Point { p: Vec3::new(1.0, 2.0, 3.0) };
    Arc::make_mut(&mut doc).add_feature(FeatureKind::ConstructionPoint { def: crate::construct::PointDef::At { point: at } }, None).unwrap();
    assert!(model.evaluate_shared(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert!(model.evaluate_shared(&doc), "an unclassified feature must keep the ordinary evaluation path");
}

/// A saved model writes each set of sketch keys once, as the keys it sets and drops relative to
/// the set written before it (every state repeating its whole set made a 5,484-feature design's
/// model too large for its file, which then kept only some states and evaluated the rest on
/// opening). Every state reads back the keys it was evaluated with, also in a model thinned to
/// fewer states; a set that names no set before it is refused.
#[test]
fn saved_states_read_back_their_sketch_keys() {
    let mut doc = Document::new("Sketch keys");
    for i in 0..4 {
        doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(f64::from(i) + 1.0, 1.0)), None).unwrap();
        for j in 0..3 {
            let corner = point_expr(Vec3::new(f64::from(i) * 20.0, f64::from(j) * 20.0, 0.0));
            let kind = FeatureKind::Box {
                corner,
                length: "5".into(),
                width: "5".into(),
                height: "5".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            };
            doc.add_feature(kind, None).unwrap();
        }
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    let keys = |m: &Model| m.results.iter().map(|r| r.state.sketch_keys.clone()).collect::<Vec<_>>();
    assert_eq!(model.state().sketch_keys.len(), 4);
    let saved = model.saved(&doc).unwrap();
    assert_eq!(saved.records["sketch_key_sets"].as_array().unwrap().len(), 4, "one set per sketch");
    assert_eq!(saved.records["states"].as_array().unwrap().len(), doc.features.len());
    assert_eq!(keys(&Model::adopt(&doc, &saved).unwrap()), keys(&model));
    // The final state alone (every body costs more than the budget): the sets are all kept.
    let pieces: Vec<Vec<(usize, usize)>> = (0..saved.bodies.len()).map(|i| vec![(i, 1 << 20)]).collect();
    let (thinned, _, _) = saved.thinned(&pieces, 0).unwrap();
    assert_eq!(thinned.records["states"].as_array().unwrap().len(), 1);
    assert_eq!(thinned.final_state().unwrap().sketch_keys, model.state().sketch_keys);
    assert_eq!(keys(&Model::adopt(&doc, &thinned).unwrap()), keys(&model));
    // Sets and drops read as written; a base that is not an earlier set is refused.
    let with_sets = |sets: serde_json::Value| SavedModel {
        records: {
            let mut r = saved.records.clone();
            r["sketch_key_sets"] = sets;
            r
        },
        bodies: saved.bodies.clone(),
    };
    let first = *model.state().sketch_keys.keys().next().unwrap();
    let dropped = with_sets(serde_json::json!([
        {"set": [[first, "0000000000000001"], [7, "0000000000000002"]], "drop": []},
        {"base": 0, "set": [], "drop": []},
        {"base": 1, "set": [[8, "0000000000000003"]], "drop": [first]},
        {"base": 0, "set": [[7, "00000000000000ff"]], "drop": []},
    ]));
    let want: BTreeMap<u64, u64> = [(7, 0xff), (first, 1)].into();
    assert_eq!(dropped.final_state().unwrap().sketch_keys, want);
    let dropped = with_sets(serde_json::json!([
        {"set": [[first, "0000000000000001"], [7, "0000000000000002"]], "drop": []},
        {"base": 0, "set": [], "drop": []},
        {"base": 0, "set": [], "drop": []},
        {"base": 1, "set": [[8, "0000000000000003"]], "drop": [first]},
    ]));
    assert_eq!(dropped.final_state().unwrap().sketch_keys, [(7, 2), (8, 3)].into());
    for base in [3, 4] {
        let sets =
            serde_json::json!([{"set": [], "drop": []}, {"set": [], "drop": []}, {"set": [], "drop": []}, {"base": base, "set": [], "drop": []}]);
        assert!(with_sets(sets).final_state().is_err(), "base {base}");
    }
}

/// Synthetic states isolate cache storage from geometry: ids run backwards as they can after
/// reordering a timeline, and a later state changes and then removes an earlier entry.
fn model_with_named_face_points() -> (Document, Model) {
    let mut doc = Document::new("Face points");
    for i in 0..12 {
        doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(f64::from(i) + 1.0, 1.0)), None).unwrap();
    }
    doc.features.reverse();
    let mut model = Model::new();
    model.evaluate(&doc);
    let first = doc.features[0].id;
    let mut points = BTreeMap::new();
    for (i, result) in model.results.iter_mut().enumerate() {
        points.insert(result.id, vec![Vec3::new(i as f64, -0.0, 2.0)]);
        if i == 6 {
            points.insert(first, vec![Vec3::new(20.0, 0.0, -0.0)]);
        }
        if i == 9 {
            points.remove(&first);
        }
        Arc::make_mut(&mut result.state).named_faces = points.clone();
    }
    (doc, model)
}

#[test]
fn saved_states_keep_named_face_points_once_and_restore_each_states_values() {
    let (doc, model) = model_with_named_face_points();
    let saved = model.saved(&doc).unwrap();
    assert_eq!(saved.records["named_faces"].as_array().unwrap().len(), 13, "each feature's points once, plus the changed entry");
    let states = saved.records["states"].as_array().unwrap();
    for state in states.iter().take(6) {
        assert_eq!(state["named_faces"].as_array().unwrap().len(), 1, "backwards feature ids still form one compact run");
    }
    let points = |m: &Model| {
        m.results
            .iter()
            .map(|r| {
                r.state
                    .named_faces
                    .iter()
                    .map(|(f, points)| (*f, points.iter().map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect::<Vec<_>>()))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    let reopened = Model::adopt(&doc, &saved).unwrap();
    assert_eq!(points(&reopened), points(&model), "each state keeps its own values, including signed zero");
    let saved_again = reopened.saved(&doc).unwrap();
    assert_eq!(points(&Model::adopt(&doc, &saved_again).unwrap()), points(&model));
    let (thinned, _, _) = saved.thinned(&[], 0).unwrap();
    assert_eq!(thinned.records["states"].as_array().unwrap().len(), 1);
    assert_eq!(thinned.final_state().unwrap().named_faces, model.state().named_faces);
}

#[test]
fn saved_named_face_points_refuse_missing_malformed_and_excessive_records() {
    use serde_json::json;
    let (doc, model) = model_with_named_face_points();
    let saved = model.saved(&doc).unwrap();
    let last = saved.records["states"].as_array().unwrap().len() - 1;
    let check = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut records = saved.records.clone();
        edit(&mut records);
        let hostile = SavedModel { records, bodies: saved.bodies.clone() };
        assert!(hostile.final_state().is_err());
        assert!(Model::adopt(&doc, &hostile).is_err());
    };
    check(&|r| {
        r.as_object_mut().unwrap().remove("named_faces");
    });
    check(&|r| {
        r["named_faces"][0][1][0][0] = json!(null);
    });
    check(&|r| {
        r["states"][last]["named_faces"] = json!([[0, u64::MAX]]);
    });
    check(&|r| {
        r["states"][last]["named_faces"] = json!([[13, 1]]);
    });
    check(&|r| {
        r["states"][last]["named_faces"] = json!([[0, 1], [0, 1]]);
    });
    // Different entries for one feature are also ambiguous within one state.
    check(&|r| {
        r["named_faces"][1][0] = r["named_faces"][0][0].clone();
        r["states"][last]["named_faces"] = json!([[0, 2]]);
    });
    // A small run list must not expand into millions of deeply cloned points.
    check(&|r| {
        r["named_faces"][0][1] = json!(vec![Vec3::ZERO; 1000]);
        r["states"][last]["named_faces"] = json!(vec![[0, 1]; 50_000]);
    });
}

#[test]
fn saved_pattern_slots_count_toward_the_state_budget() {
    use serde_json::json;
    let mut doc = Document::new("Pattern layout");
    doc.add_feature(FeatureKind::ConstructionPlane { plane: PlaneRef::Origin { name: "XY".into() } }, None).unwrap();
    let feature = doc.features[0].id;
    let mut model = Model::new();
    model.evaluate(&doc);
    let mut saved = model.saved(&doc).unwrap();
    let state = &mut saved.records["states"][0];
    state["pattern_body_layouts"] = json!({(feature.to_string()): {"copies_per_source": 2, "made_slots": [0, 1]}});
    assert_eq!(saved.final_state().unwrap().pattern_body_layout(feature).unwrap().sources().collect::<Vec<_>>(), [0, 0]);

    // A compressed body run leaves room for two entries. The pattern map adds one entry
    // and two slots, so preflight must refuse the state before expanding the body run.
    saved.records["states"][0]["bodies"] = json!([[0, 49_999_998]]);
    assert!(matches!(saved.final_state(), Err(DocError::Invalid(message)) if message == "saved model: states"));
}

#[test]
fn a_saved_bodys_text_counts_toward_the_state_budget() {
    use serde_json::json;
    let mut doc = Document::new("Long body text");
    plate_with_holes(&mut doc, 0, 0, 0);
    let mut model = Model::new();
    model.evaluate(&doc);
    let mut saved = model.saved(&doc).unwrap();
    assert!(saved.final_state().is_ok());
    // One body's megabyte of text, held 3,200 times over: each reference clones the text.
    saved.records["model_bodies"][0]["split_from"] = json!("x".repeat(1 << 20));
    saved.records["states"][0]["bodies"] = json!(vec![[0, 1]; 3_200]);
    assert!(matches!(saved.final_state(), Err(DocError::Invalid(message)) if message == "saved model: states"));
}

/// The dirty check and autosave compare the whole document after every edit; a scanned
/// part's shared triangles must not be read for that. A coordinate that equals nothing (not a
/// number) shows whether the shared arrays were read: only reading them makes a mesh differ
/// from its own copy.
#[test]
fn comparing_a_copied_mesh_does_not_read_its_shared_arrays() {
    let mesh = MeshData {
        name: "Scan".into(),
        positions: Arc::from([0., 0., 0., 1., 0., 0., 0., 1., f64::NAN]),
        triangles: Arc::from([0, 1, 2]),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    let copy = mesh.clone();
    assert!(copy == mesh, "a copy shares the arrays and is the same mesh without reading them");
    let mut renamed = mesh.clone();
    renamed.name = "Other".into();
    assert!(renamed != mesh);
    let mut coloured = mesh.clone();
    coloured.color = Some([0.2, 0.4, 0.6]);
    assert!(coloured != mesh);
    let unshared = MeshData { positions: Arc::from(mesh.positions.to_vec()), ..mesh.clone() };
    assert!(unshared != mesh, "arrays that are not shared still compare value by value");
    let finite = MeshData { positions: Arc::from([0., 0., 0., 1., 0., 0., 0., 1., 0.]), ..mesh.clone() };
    let equal = MeshData { positions: Arc::from(finite.positions.to_vec()), triangles: Arc::from(finite.triangles.to_vec()), ..finite.clone() };
    assert!(equal == finite, "equal values in other arrays are the same mesh");
    let flipped = MeshData { triangles: Arc::from([0, 2, 1]), ..finite.clone() };
    assert!(flipped != finite);
    let marked = MeshData { fan_diagonals: Arc::from([0, 1]), ..finite.clone() };
    assert!(marked != finite, "fan diagonals are part of the mesh");
}

/// `blocks` boxes, each its own body, in component `comp`, then a cut box without targets
/// through each of the first `cuts` (it cuts every body of its component).
fn blocks_with_cuts(doc: &mut Document, comp: u64, blocks: usize, cuts: usize) {
    let y = 100.0 * comp as f64;
    for k in 0..blocks {
        let corner = point_expr(Vec3::new(20.0 * k as f64, y, 0.0));
        let kind = FeatureKind::Box {
            corner,
            length: "10".into(),
            width: "10".into(),
            height: "4".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        let id = doc.add_feature(kind, None).unwrap();
        doc.feature_mut(id).unwrap().component = comp;
    }
    for k in 0..cuts {
        let corner = point_expr(Vec3::new(20.0 * k as f64 + 4.0, y + 4.0, -1.0));
        let kind = FeatureKind::Box {
            corner,
            length: "2".into(),
            width: "2".into(),
            height: "6".into(),
            operation: Operation::Cut,
            centred: false,
            turn: None,
        };
        let id = doc.add_feature(kind, None).unwrap();
        doc.feature_mut(id).unwrap().component = comp;
    }
}

#[test]
fn an_evaluation_from_the_cache_does_not_search_the_bodies_for_each_cut() {
    // Each cut reads where every body of its component is placed; looking each one up by name
    // made an evaluation quadratic in the bodies, even with every feature taken from the cache.
    let searches = |blocks: usize| {
        let mut doc = Document::new("blocks");
        blocks_with_cuts(&mut doc, 0, blocks, 3);
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
        let work = counted(|| model.evaluate(&doc));
        assert_eq!(model.last_recomputed, 0);
        work.body_searches
    };
    let (few, many) = (searches(4), searches(24));
    assert_eq!(few, many, "searches grew with the bodies: {few} for 4 blocks, {many} for 24");
}

/// The bodies part of the placement digest as it was before the bodies were looked up once:
/// each body searched by name, placed through [`body_world`].
fn digest_searching_each_body(doc: &Document, f: &Feature, st: &ModelState) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut reads = PlacementReads::default();
    reads.drawn_targets(Some(st), f);
    let inverse = mat_inverse(&doc.component_transform(f.component)).unwrap();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for name in &reads.bodies {
        name.hash(&mut h);
        match st.body(name) {
            Some(b) => hash_placement(&mat_mul(&inverse, &body_world(doc, b)), &mut h),
            None => u8::MAX.hash(&mut h),
        }
    }
    h.finish() | 1
}

#[test]
fn looking_bodies_up_once_keeps_every_placement_digest() {
    // Two parts placed apart, a body moved into the other part and one moved within its part:
    // each cut's digest is the one searching each body gave, bit for bit, so saved caches stay
    // valid.
    let mut doc = Document::new("digests");
    let a = doc.add_component(Some("A"), 0).unwrap();
    let b = doc.add_component(Some("B"), 0).unwrap();
    blocks_with_cuts(&mut doc, a, 5, 2);
    blocks_with_cuts(&mut doc, b, 4, 2);
    blocks_with_cuts(&mut doc, 0, 3, 1);
    place(&mut doc, a, rigid(Vec3::new(3.0, -7.0, 1.5), Vec3::ZERO, Vec3::Z, 0.4));
    place(&mut doc, b, rigid(Vec3::new(-20.0, 5.0, 0.0), Vec3::ZERO, Vec3::X, 0.25));
    let mut model = Model::new();
    model.evaluate(&doc);
    let names: Vec<String> = model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 12);
    doc.body_components.insert(names[1].clone(), b);
    doc.body_offsets.insert(names[2].clone(), rigid(Vec3::new(0.0, 0.0, 2.0), Vec3::ZERO, Vec3::Y, 0.1));
    doc.body_offsets.insert(names[6].clone(), rigid(Vec3::new(1.0, 1.0, 0.0), Vec3::ZERO, Vec3::Z, -0.3));
    model.evaluate(&doc);
    let st = model.state();
    let cuts: Vec<&Feature> = doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Box { operation: Operation::Cut, .. })).collect();
    assert_eq!(cuts.len(), 5);
    for f in cuts {
        let digest = placement_digest(&doc, f, Some(&st), &super::FeatureComponents::new(&doc));
        assert_ne!(digest, 0);
        assert_eq!(digest, digest_searching_each_body(&doc, f, &st), "cut {}", f.id);
    }
}

/// #19451: a mirror of a cut that names a further placement's body (`Plate (Part:2)`, not in the
/// model) reads every placement, as the cut does (#20040): moving that placement evaluates both
/// again.
#[test]
fn a_mirror_of_a_cut_naming_a_further_placements_body_reads_every_placement() {
    let mut doc = Document::new("mirror");
    let part = doc.add_component(Some("Part"), 0).unwrap();
    let plate = plate_with_holes(&mut doc, part, 0, 1);
    let cut = doc.features.last().unwrap().id;
    doc.feature_mut(cut).unwrap().participants = vec![format!("{plate} (Part:2)")];
    let second = doc.add_occurrence(part, 0, rigid(Vec3::new(50.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0)).unwrap();
    let mirror = mirror_of(&mut doc, &[cut], PlaneRef::Origin { name: "YZ".into() });
    let digests = |doc: &Document| {
        let mut model = Model::new();
        model.evaluate(doc);
        [cut, mirror].map(|id| placement_digest(doc, doc.feature(id).unwrap(), Some(&model.state_before(id)), &super::FeatureComponents::new(doc)))
    };
    let before = digests(&doc);
    doc.occurrences.iter_mut().find(|o| o.id == second).unwrap().transform = rigid(Vec3::new(80.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    let after = digests(&doc);
    assert_ne!(after[0], before[0], "the cut reads the moved placement");
    assert_ne!(after[1], before[1], "so does its mirror");
}

/// #19451: a mirror of a root cut into a placed part cuts the part where it is placed, so it is
/// evaluated again when that part moves, not when another does.
#[test]
fn a_mirror_of_a_cut_reads_where_the_cuts_target_is_placed() {
    let mut doc = Document::new("mirror");
    let part = doc.add_component(Some("Part"), 0).unwrap();
    let other = doc.add_component(Some("Other"), 0).unwrap();
    plate_with_holes(&mut doc, part, 0, 1);
    let cut = doc.features.last().unwrap().id;
    let mirror = mirror_of(&mut doc, &[cut], PlaneRef::Origin { name: "YZ".into() });
    let digest = |doc: &Document| {
        let mut model = Model::new();
        model.evaluate(doc);
        placement_digest(doc, doc.feature(mirror).unwrap(), Some(&model.state_before(mirror)), &super::FeatureComponents::new(doc))
    };
    let before = digest(&doc);
    assert_ne!(before, 0);
    place(&mut doc, other, rigid(Vec3::new(0.0, 0.0, 50.0), Vec3::ZERO, Vec3::Z, 0.0));
    assert_eq!(digest(&doc), before, "another part moved");
    place(&mut doc, part, rigid(Vec3::new(0.0, 0.0, 20.0), Vec3::ZERO, Vec3::Z, std::f64::consts::PI));
    assert_ne!(digest(&doc), before, "the cut's target moved");
}

/// A mirror of `features` across `plane`, in the root.
fn mirror_of(doc: &mut Document, features: &[u64], plane: PlaneRef) -> u64 {
    let kind = FeatureKind::Mirror {
        features: features.iter().map(|id| FeatureId(*id)).collect(),
        plane,
        bodies: Vec::new(),
        combine: false,
        placements: Vec::new(),
    };
    doc.add_feature(kind, None).unwrap()
}

/// #19451: a mirror of a mirror made in another part reads where that part is placed, though
/// what it copies is the root's: the inner mirror's copies are composed in the outer one's frame
/// through the part's placement. Another part moved changes nothing it reads.
#[test]
fn a_mirror_of_a_mirror_in_another_part_reads_where_that_part_is_placed() {
    let mut doc = Document::new("mirror");
    let part = doc.add_component(Some("Part"), 0).unwrap();
    let other = doc.add_component(Some("Other"), 0).unwrap();
    plate_with_holes(&mut doc, 0, 0, 1);
    let cut = doc.features.last().unwrap().id;
    let plane = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "YZ".into() }), distance: "3 mm".into() };
    let inner = mirror_of(&mut doc, &[cut], plane);
    doc.feature_mut(inner).unwrap().component = part;
    let outer = mirror_of(&mut doc, &[inner], PlaneRef::Origin { name: "XZ".into() });
    let digest = |doc: &Document| {
        let mut model = Model::new();
        model.evaluate(doc);
        placement_digest(doc, doc.feature(outer).unwrap(), Some(&model.state_before(outer)), &super::FeatureComponents::new(doc))
    };
    place(&mut doc, part, rigid(Vec3::new(0.0, 0.0, 20.0), Vec3::ZERO, Vec3::Z, std::f64::consts::PI));
    let before = digest(&doc);
    assert_ne!(before, 0);
    place(&mut doc, other, rigid(Vec3::new(0.0, 0.0, 50.0), Vec3::ZERO, Vec3::Z, 0.0));
    assert_eq!(digest(&doc), before, "another part moved");
    place(&mut doc, part, rigid(Vec3::new(0.0, 0.0, 20.0), Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2));
    assert_ne!(digest(&doc), before, "the inner mirror's part turned");
}

/// #19451: a mirror of a round in a design with nothing placed copies it as before, without the
/// exact box of any body: those found the frame the round's edges are kept in, which is the
/// mirror's own when nothing is placed.
#[test]
fn a_mirror_of_a_round_with_nothing_placed_measures_no_box() {
    let mut doc = Document::new("blocks");
    block(&mut doc, "A", Vec3::new(-10.0, -5.0, 0.0), [20.0, 10.0, 10.0]);
    block(&mut doc, "B", Vec3::new(-10.0, 20.0, 0.0), [20.0, 10.0, 10.0]);
    let kind = FeatureKind::Fillet {
        faces: Vec::new(),
        edges: vec![Position(Vec3::new(10.0, 5.0, 5.0))],
        radius: "1".into(),
        body: None,
        style: Default::default(),
        fit: Default::default(),
        corner: Default::default(),
        setbacks: Vec::new(),
        turn: Default::default(),
        tangent_chain: false,
        edge_radii: Vec::new(),
        overflow: crate::FilletOverflow::RollPast,
    };
    let round = doc.add_feature(kind, None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let rounded = volume(&model, "A");
    let mirror = mirror_of(&mut doc, &[round], PlaneRef::Origin { name: "YZ".into() });
    let work = counted(|| model.evaluate(&doc));
    assert_eq!(model.result(mirror).and_then(|r| r.error.clone()), None);
    assert!(volume(&model, "A") < rounded - 1e-3, "the copy rounds A's other edge");
    assert_eq!(work.tight_boxes, 0, "{work:?}");
}

/// The first edit after a design opens from its saved model evaluates only what the edit
/// changes, as every later edit does: a block changed leaves the other block and its round as
/// they were. The saved model gave only each feature's whole result, so the first edit after
/// opening evaluated every feature after it, the features of other bodies and parts included.
#[test]
fn the_first_edit_after_opening_keeps_the_features_of_other_bodies() {
    let mut doc = Document::new("blocks");
    block(&mut doc, "A", Vec3::new(-10.0, -5.0, 0.0), [20.0, 10.0, 10.0]);
    block(&mut doc, "B", Vec3::new(-10.0, 20.0, 0.0), [20.0, 10.0, 10.0]);
    let kind = FeatureKind::Fillet {
        faces: Vec::new(),
        edges: vec![Position(Vec3::new(10.0, 25.0, 10.0))],
        radius: "2".into(),
        body: Some("B".into()),
        style: Default::default(),
        fit: Default::default(),
        corner: Default::default(),
        setbacks: Vec::new(),
        turn: Default::default(),
        tangent_chain: false,
        edge_radii: Vec::new(),
        overflow: crate::FilletOverflow::RollPast,
    };
    doc.add_feature(kind, None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    let rounded = volume(&model, "B");
    assert!(rounded < 2000.0 - 1.0, "{rounded}");
    let saved = model.saved(&doc).unwrap();
    let reopened = Model::adopt(&doc, &saved).unwrap();
    // The same file with the round's body keyed otherwise (saved by a version that keyed it
    // another way): what the round changed is not taken back, the round is evaluated again.
    let mut other_key = model.saved(&doc).unwrap();
    // B as the round left it: the deepest of its records (a body keeps the feature that made it).
    let rounded_b = other_key.records["model_bodies"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter(|b| b["name"] == "B")
        .max_by_key(|b| b["depth"].as_u64())
        .unwrap();
    assert_eq!(rounded_b["depth"], 3, "{rounded_b}");
    rounded_b["key"] = serde_json::json!("deadbeef");
    let rekeyed = Model::adopt(&doc, &other_key).unwrap();
    let a = doc.features.first().unwrap().id;
    if let FeatureKind::Box { length, .. } = &mut doc.feature_mut(a).unwrap().kind {
        *length = "25".into();
    }
    let bodies = |model: &Model| {
        let st = model.state();
        st.bodies.iter().map(|b| (b.name.clone(), b.key, crate::naming::face_names(b))).collect::<Vec<_>>()
    };
    let mut fresh = Model::new();
    fresh.evaluate(&doc);
    let rebuilt = bodies(&fresh);
    for (what, mut model, evaluated) in [("in the session", model, 1), ("opened", reopened, 1), ("opened, keyed otherwise", rekeyed, 2)] {
        let work = counted(|| model.evaluate(&doc));
        assert_eq!(model.last_recomputed, evaluated, "{what}: {work:?}");
        assert_eq!(work.blends, evaluated - 1, "{what}: {work:?}");
        assert!((volume(&model, "A") - 2500.0).abs() < 1e-6, "{what}: {}", volume(&model, "A"));
        assert!((volume(&model, "B") - rounded).abs() < 1e-9, "{what}: {} then {rounded}", volume(&model, "B"));
        assert_eq!(bodies(&model), rebuilt, "{what}: the same bodies, keys and face names as the design evaluated afresh");
    }
}

/// A join into the only body there is takes it without asking whether the tool meets it: the
/// contact test meshes the body finely, and on a part of a few hundred faces it took longer than
/// the join. With two bodies the tool picks the one it meets, as before.
#[test]
fn a_join_into_the_only_body_makes_no_contact_test() {
    let boss = |corner: Vec3| FeatureKind::Box {
        corner: point_expr(corner),
        length: "4".into(),
        width: "4".into(),
        height: "4".into(),
        operation: Operation::Join,
        centred: false,
        turn: None,
    };
    let mut doc = Document::new("one block");
    block(&mut doc, "A", Vec3::new(-10.0, -5.0, 0.0), [20.0, 10.0, 10.0]);
    doc.add_feature(boss(Vec3::new(-2.0, -2.0, 10.0)), None).unwrap();
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert_eq!(work.contact_tests, 0, "{work:?}");
    assert!((volume(&model, "A") - (2000.0 + 64.0)).abs() < 1e-6, "{}", volume(&model, "A"));
    // A second block: the boss joins the one it stands on.
    let mut doc = Document::new("two blocks");
    block(&mut doc, "A", Vec3::new(-10.0, -5.0, 0.0), [20.0, 10.0, 10.0]);
    block(&mut doc, "B", Vec3::new(-10.0, 20.0, 0.0), [20.0, 10.0, 10.0]);
    doc.add_feature(boss(Vec3::new(-2.0, 23.0, 10.0)), None).unwrap();
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert!(work.contact_tests > 0, "{work:?}");
    assert!((volume(&model, "A") - 2000.0).abs() < 1e-6, "{}", volume(&model, "A"));
    assert!((volume(&model, "B") - (2000.0 + 64.0)).abs() < 1e-6, "{}", volume(&model, "B"));
}

/// A cut that takes nothing from the body says so without measuring its volume: the cut's
/// history traces every face of the body to the body itself, so the tool took no material
/// (#8990: two exact volumes, a second each, for one such cut). A cut that takes material is
/// still told apart, and says nothing.
#[test]
fn a_cut_that_takes_nothing_is_known_without_measuring() {
    // A square on XY from (x, y) to (x + 4, y + 4), cut 4 mm up into block A.
    let cut_at = |doc: &mut Document, x: f64, y: f64| {
        let mut sk = Sketch::new();
        let p = [(x, y), (x + 4.0, y), (x + 4.0, y + 4.0), (x, y + 4.0)].map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap());
        for k in 0..4 {
            sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
        }
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        let kind = FeatureKind::Extrude {
            target_features: Vec::new(),
            thin: None,
            sketch: SketchId(sketch),
            profiles: ProfileSel::All,
            extent: serde_json::from_value(serde_json::json!({"distance": "4"})).unwrap(),
            operation: Operation::Cut,
            targets: vec![],
        };
        doc.add_feature(kind, Some("Cut")).unwrap()
    };
    // Against the block's side at x 10, face to face: it takes nothing.
    let mut doc = Document::new("beside");
    block(&mut doc, "A", Vec3::new(-10.0, -5.0, 0.0), [20.0, 10.0, 10.0]);
    let cut = cut_at(&mut doc, 10.0, -2.0);
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    let result = model.result(cut).unwrap();
    assert!(result.error.is_none(), "{:?}", result.error);
    assert!(result.warning.as_deref().is_some_and(|w| w.contains("the cut removes no material")), "{:?}", result.warning);
    assert_eq!(work.measures, 0, "{work:?}");
    assert!((volume(&model, "A") - 2000.0).abs() < 1e-6, "{}", volume(&model, "A"));
    // Into the block's corner: it takes 2 x 2 x 4 mm, and says nothing.
    let mut doc = Document::new("into");
    block(&mut doc, "A", Vec3::new(-10.0, -5.0, 0.0), [20.0, 10.0, 10.0]);
    let cut = cut_at(&mut doc, 8.0, 3.0);
    let mut model = Model::new();
    model.evaluate(&doc);
    let result = model.result(cut).unwrap();
    assert!(result.error.is_none() && result.warning.is_none(), "{:?} {:?}", result.error, result.warning);
    assert!((volume(&model, "A") - (2000.0 - 16.0)).abs() < 1e-6, "{}", volume(&model, "A"));
}

/// `comps` parts, each with `bodies` boxes, `sketches` sketches and `taps` taps, placed `copies`
/// times: a design and its state, made without evaluating it.
fn placed_parts(comps: usize, bodies: usize, sketches: usize, taps: usize, copies: usize) -> (Document, ModelState) {
    let mut doc = Document::new("placed parts");
    let mut one = Document::new("one sketch");
    one.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(3.0, 4.0)), None).unwrap();
    let mut m = Model::new();
    m.evaluate(&one);
    let solved = m.state().sketches.first().unwrap().clone();
    let mut st = ModelState::default();
    let solid = kernel::box_solid(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0)).unwrap();
    for c in 0..comps {
        let comp = doc.add_component(Some(&format!("C{c}")), 0).unwrap();
        let o = doc.occurrences.iter_mut().find(|o| o.component == comp).unwrap();
        o.transform = rigid(Vec3::new(10.0 * c as f64, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.01 * c as f64);
        for k in 1..copies {
            doc.add_occurrence(comp, 0, rigid(Vec3::new(10.0 * c as f64, 20.0 * k as f64, 0.0), Vec3::ZERO, Vec3::Z, 0.02 * k as f64)).unwrap();
        }
        let mut names = Vec::new();
        for b in 0..bodies {
            let kind =
                serde_json::from_value(serde_json::json!({"type": "box", "corner": [0, 0, 0], "length": "2", "width": "3", "height": "4"})).unwrap();
            let name = format!("B{c}_{b}");
            let id = doc.add_feature(kind, Some(&name)).unwrap();
            doc.feature_mut(id).unwrap().component = comp;
            st.bodies.push(ModelBody::new(name.clone(), solid.clone(), id));
            names.push((name, id));
        }
        for s in 0..sketches {
            let id = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(1.0 + s as f64, 2.0)), None).unwrap();
            doc.feature_mut(id).unwrap().component = comp;
            let mut s2 = SolvedSketch::clone(&solved);
            s2.feature = id;
            st.sketches.push(Arc::new(s2));
        }
        for t in 0..taps {
            let (body, feature) = names[t % names.len()].clone();
            st.threads.push(ThreadInfo {
                feature,
                body,
                designation: "M6".into(),
                major_diameter: 6.0,
                radius: 3.0,
                pitch: 1.0,
                internal: true,
                axis_point: Vec3::new(1.0, 1.0, 0.0),
                axis: solidcraft_geom::UnitVec3::Z,
                start: 0.0,
                end: 4.0,
                series: crate::thread_forms::default_series(),
                class: None,
                hand: Default::default(),
                starts: 1,
            });
        }
    }
    (doc, st)
}

#[test]
fn placing_parts_looks_each_sketch_and_tap_up_once() {
    // A large assembly searched all features for every sketch and construction, and all bodies
    // twice for every tap and placement, each time its world state was made (every command).
    let searches = |sketches: usize, taps: usize| {
        let (doc, state) = placed_parts(4, 2, sketches, taps, 3);
        let mut world = ModelState::default();
        let n = searched(|| world = world_state(&doc, &state).unwrap());
        assert_eq!(world.bodies.len(), 4 * 2 * 3);
        assert_eq!(world.sketches.len(), 4 * sketches);
        assert_eq!(world.threads.len(), 4 * taps * 3);
        n
    };
    assert_eq!(searches(8, 6), searches(1, 1));
}

#[test]
fn a_placed_tap_follows_its_body_offset() {
    let (mut doc, state) = placed_parts(1, 1, 0, 1, 1);
    let comp = doc.components[0].id;
    doc.body_offsets.insert("B0_0".into(), rigid(Vec3::new(0.0, 0.0, 7.0), Vec3::ZERO, Vec3::Z, 0.0));
    let world = world_state(&doc, &state).unwrap();
    let tap = world.threads.first().unwrap();
    let expected =
        apply_point(&mat_mul(&doc.component_transform(comp), &rigid(Vec3::new(0.0, 0.0, 7.0), Vec3::ZERO, Vec3::Z, 0.0)), Vec3::new(1.0, 1.0, 0.0));
    assert!(tap.axis_point.dist(expected) < 1e-9, "{:?} {expected:?}", tap.axis_point);
}

/// What adding a feature of `kind` at the end of `doc` did to the bodies already there: how many
/// its cut ran booleans on, and which it left exactly as they were (the same geometry, its name,
/// key and face names carried over). A cut that cannot reach a body hands it back as it was, and
/// must not pay a whole boolean to find that out (#10225); the sheet metal hole (#10226) and the
/// cosmetic thread (#10227) check their own shortcuts with it too.
pub(super) struct CutWork {
    pub cut: usize,
    pub kept: Vec<String>,
    pub model: Model,
}

pub(super) fn cut_work(doc: &mut Document, kind: FeatureKind) -> CutWork {
    let mut model = Model::new();
    model.evaluate(doc);
    let id = doc.add_feature(kind, None).unwrap();
    let work = counted(|| model.evaluate(doc));
    let result = model.result(id).unwrap();
    assert_eq!(result.error, None, "the feature builds");
    let before = model.state_before(id);
    let kept = result
        .state
        .bodies
        .iter()
        .filter(|b| {
            before
                .body(&b.name)
                .is_some_and(|old| old.body.same(&b.body) && old.key == b.key && crate::naming::face_names(old) == crate::naming::face_names(b))
        })
        .map(|b| b.name.clone())
        .collect();
    CutWork { cut: work.cut, kept, model }
}

/// A box body named `name`, `size` long on each side from `corner`.
fn block(doc: &mut Document, name: &str, corner: Vec3, size: [f64; 3]) {
    let id = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(corner),
                length: size[0].to_string().into(),
                width: size[1].to_string().into(),
                height: size[2].to_string().into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(id).unwrap().body_names = vec![name.into()];
}

/// A cylinder that cuts, standing on `base` along Z.
fn cutter(base: Vec3, radius: f64, height: f64) -> FeatureKind {
    FeatureKind::Cylinder {
        base: point_expr(base),
        axis: crate::dir_expr(Vec3::Z),
        radius: radius.to_string().into(),
        height: height.to_string().into(),
        operation: Operation::Cut,
        references: Vec::new(),
    }
}

/// A cut leaves the bodies its tool cannot reach as they were, without a boolean on each: in a
/// design of many bodies those booleans were most of a hole's time (#10225).
#[test]
fn a_cut_leaves_bodies_it_cannot_reach_as_they_were() {
    let mut doc = Document::new("far");
    block(&mut doc, "Near", Vec3::ZERO, [50.0, 40.0, 30.0]);
    // 0.5 mm clear of the tool, and far off.
    block(&mut doc, "Beside", Vec3::new(13.5, 0.0, 0.0), [20.0, 40.0, 30.0]);
    for i in 0..5 {
        block(&mut doc, &format!("Far{i}"), Vec3::new(200.0 * (i + 1) as f64, 0.0, 0.0), [50.0, 40.0, 30.0]);
    }
    // Near and Beside overlap; the hole goes through Near only, beside Beside.
    let work = cut_work(&mut doc, cutter(Vec3::new(10.0, 20.0, -5.0), 3.0, 40.0));
    assert_eq!(work.cut, 1, "only the body the tool reaches goes through the boolean");
    assert_eq!(work.kept, ["Beside", "Far0", "Far1", "Far2", "Far3", "Far4"]);
    assert!(volume(&work.model, "Near") < 60_000.0 - 800.0, "and it is cut");
}

/// A cut still goes through the boolean wherever its tool reaches a body: on a face, along a
/// line, into a dome above its edge circle. The boxes are exact, so a tool clear of a body by
/// more than their tolerances leaves it out. (Bodies its tool cannot reach are left out of it:
/// `a_cut_leaves_bodies_it_cannot_reach_as_they_were`.)
#[test]
fn a_cut_still_runs_where_its_tool_touches_grazes_or_meets_a_curved_face() {
    // A cylinder whose side is tangent to the face x = 50, one 0.5 µm clear of it (far past the
    // bodies' tolerances, so left out), one 0.1 mm in.
    for (x, cuts, boolean) in [(53.0, false, 1), (53.0005, false, 0), (52.9, true, 1)] {
        let mut doc = Document::new("graze");
        block(&mut doc, "A", Vec3::ZERO, [50.0, 40.0, 30.0]);
        let work = cut_work(&mut doc, cutter(Vec3::new(x, 20.0, 0.0), 3.0, 30.0));
        assert_eq!(work.cut, boolean, "the tool at x = {x} goes through the boolean {boolean} time(s)");
        let v = volume(&work.model, "A");
        assert_eq!(v < 60_000.0 - 1.0, cuts, "the tool at x = {x} cuts material: {v}");
        assert!(!cuts || work.kept.is_empty(), "a body cut is a new body");
    }
    // A box meeting the block only along its top edge.
    let mut doc = Document::new("edge");
    block(&mut doc, "A", Vec3::ZERO, [50.0, 40.0, 30.0]);
    let along = FeatureKind::Box {
        corner: point_expr(Vec3::new(50.0, 0.0, 30.0)),
        length: "10".into(),
        width: "40".into(),
        height: "10".into(),
        operation: Operation::Cut,
        centred: false,
        turn: None,
    };
    assert_eq!(cut_work(&mut doc, along).cut, 1);
    // A dome: a sphere's cap rising 10 mm above the circle it stands on. A thin tool drilled into
    // its top near the apex, well above that circle, cuts it.
    let mut doc = Document::new("dome");
    doc.add_feature(FeatureKind::Sphere { center: point_expr(Vec3::new(0.0, 0.0, -10.0)), radius: "20".into(), operation: Operation::NewBody }, None)
        .unwrap();
    let below = FeatureKind::Box {
        corner: point_expr(Vec3::new(-30.0, -30.0, -40.0)),
        length: "60".into(),
        width: "60".into(),
        height: "40".into(),
        operation: Operation::Cut,
        centred: false,
        turn: None,
    };
    doc.add_feature(below, None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let dome = model.state().bodies[0].name.clone();
    let whole = volume(&model, &dome);
    let work = cut_work(&mut doc, cutter(Vec3::new(2.0, 1.0, 8.0), 1.0, 5.0));
    assert_eq!(work.cut, 1);
    assert!(volume(&work.model, &dome) < whole - 1.0, "the drill cuts into the dome");
    assert!(work.kept.is_empty());
}

/// A hole at points of a sketch of its component that names the body it cuts reads that sketch,
/// that body and the bodies about its axes, which its tools are sized by and cleared around
/// ([`super::hole_axis_reads`]): a change before it to a body away from every axis leaves it as it
/// was, and one to a body in a counterbore's column or to the body it cuts drills it again. Every
/// hole was drilled again after any change before it, 17 s of one delete on a design of 24 holes.
#[test]
fn a_hole_at_sketch_points_keeps_its_result_when_a_body_away_from_it_changes() {
    let mut doc = Document::new("Holes");
    block(&mut doc, "Plate", Vec3::new(-20.0, -20.0, 0.0), [40.0, 40.0, 4.0]);
    let plate = doc.features[0].id;
    block(&mut doc, "Far", Vec3::new(60.0, 60.0, 0.0), [5.0; 3]);
    let far = doc.features[1].id;
    // Over the plate, 1 mm above it, inside the column of the first hole's counterbore.
    block(&mut doc, "Near", Vec3::new(8.0, -2.0, 5.0), [2.0, 4.0, 2.0]);
    let near = doc.features[2].id;
    let mut sk = Sketch::new();
    let first = sk.add_point(Vec2::new(5.0, 0.0), None).unwrap();
    let second = sk.add_point(Vec2::new(-10.0, 0.0), None).unwrap();
    let ids = vec![sk.points[first].id.clone(), sk.points[second].id.clone()];
    let top = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "4 mm".into() };
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: top, sketch: sk }, Some("Points")).unwrap();
    let hole_kind: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "hole", "position": [0, 0, 0], "direction": [0, 0, -1], "diameter": "5",
        "hole": {"type": "counterbore", "cb_diameter": "10", "cb_depth": "2"},
        "points": {"sketch": sketch, "ids": ids},
    }))
    .unwrap();
    let hole = doc.add_feature(hole_kind, Some("Holes")).unwrap();
    doc.feature_mut(hole).unwrap().participants = vec!["Plate".into()];
    // Each body's name, volume and face names, and each feature's warning, to compare with what a
    // fresh evaluation makes.
    type Shape = (Vec<(String, i64, Vec<String>)>, Vec<Option<String>>);
    let shape = |m: &Model| -> Shape {
        let bodies = m
            .state()
            .bodies
            .iter()
            .map(|b| (b.name.clone(), (kernel::measure(&b.body).unwrap().volume * 1e6).round() as i64, (*crate::naming::face_names(b)).clone()))
            .collect();
        (bodies, m.results.iter().map(|r| r.warning.clone()).collect())
    };
    let fresh = |doc: &Document| {
        let mut m = Model::new();
        m.evaluate(doc);
        shape(&m)
    };
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
    let solid = 40.0 * 40.0 * 4.0;
    let cut = 2.0 * std::f64::consts::PI * (5.0 * 5.0 * 2.0 + 2.5 * 2.5 * 2.0);
    let volume = |m: &Model| kernel::measure(&m.state().body("Plate").unwrap().body).unwrap().volume;
    assert!((volume(&model) - (solid - cut)).abs() < 1e-4 * solid, "two counterbored holes through the plate: {}", volume(&model));
    let before = model.state_before(hole);
    let reads = doc.feature(hole).unwrap().reads(&doc, &BTreeMap::new(), &before).expect("the hole knows what it reads");
    let names: Vec<&str> = reads.bodies.iter().map(|&i| before.bodies[i].name.as_str()).collect();
    assert_eq!(names, ["Plate", "Near"], "the body it cuts and the body in a counterbore's column, not Far");
    assert_eq!(reads.sketches, [sketch]);

    // The block away from both holes grows: the block alone is built again.
    if let FeatureKind::Box { length, .. } = &mut doc.feature_mut(far).unwrap().kind {
        *length = "8".into();
    }
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 1, "only the far block");
    assert_eq!(shape(&model), fresh(&doc));

    // The block in a counterbore's column changes: the block and the holes.
    if let FeatureKind::Box { length, .. } = &mut doc.feature_mut(near).unwrap().kind {
        *length = "1.5".into();
    }
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 2, "the near block and the holes");
    assert_eq!(shape(&model), fresh(&doc));

    // The plate they cut grows: the plate and the holes.
    if let FeatureKind::Box { width, .. } = &mut doc.feature_mut(plate).unwrap().kind {
        *width = "44".into();
    }
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 2, "the plate and the holes");
    assert!((volume(&model) - (40.0 * 44.0 * 4.0 - cut)).abs() < 1e-4 * solid, "{}", volume(&model));
    assert_eq!(shape(&model), fresh(&doc));

    // A point of the sketch moves: the sketch and the holes.
    doc.sketch_mut(sketch).unwrap().points[second].pos = Vec2::new(-12.0, 3.0);
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 2, "the sketch and the holes");
    assert_eq!(shape(&model), fresh(&doc));

    // A hole that names no body it cuts may cut any body: it is drilled again after any change.
    // (The far block takes a length it has not had before: at one it had, it would replay the
    // change it made then and count as kept.)
    doc.feature_mut(hole).unwrap().participants.clear();
    model.evaluate(&doc);
    if let FeatureKind::Box { length, .. } = &mut doc.feature_mut(far).unwrap().kind {
        *length = "6".into();
    }
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 2, "the far block and the holes");
    assert_eq!(shape(&model), fresh(&doc));
}

/// A hole at points of a sketch on a plane tilted to every world axis knows what it reads too: its
/// axes run square to no world axis, and the bodies about them are those whose exact boxes, grown
/// by its widest diameter, an axis line passes through ([`super::hole_axis_reads`]). Read only
/// across the world axes they ran square to, such holes were drilled again after any change before
/// them.
#[test]
fn a_hole_tilted_to_every_world_axis_keeps_its_result_when_a_body_away_from_it_changes() {
    let mut doc = Document::new("Tilted holes");
    block(&mut doc, "Plate", Vec3::new(-20.0, -20.0, 0.0), [40.0, 40.0, 4.0]);
    let plate = doc.features[0].id;
    block(&mut doc, "Far", Vec3::new(60.0, 60.0, 0.0), [5.0; 3]);
    let far = doc.features[1].id;
    // Through the plate's top face, its normal (1, 2, 6) / sqrt(41): x along the face, y = n × x.
    let (s5, s205) = (5f64.sqrt(), 205f64.sqrt());
    let tilted =
        Plane { origin: Vec3::new(0.0, 0.0, 4.0), x: Vec3::new(2.0 / s5, -1.0 / s5, 0.0), y: Vec3::new(6.0 / s205, 12.0 / s205, -5.0 / s205) };
    let mut sk = Sketch::new();
    let first = sk.add_point(Vec2::new(5.0, 0.0), None).unwrap();
    let second = sk.add_point(Vec2::new(-10.0, 0.0), None).unwrap();
    let ids = vec![sk.points[first].id.clone(), sk.points[second].id.clone()];
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Custom { plane: tilted }, sketch: sk }, Some("Points")).unwrap();
    let hole_kind: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "hole", "position": [0, 0, 0], "direction": [0, 0, -1], "diameter": "5",
        "points": {"sketch": sketch, "ids": ids},
    }))
    .unwrap();
    let hole = doc.add_feature(hole_kind, Some("Holes")).unwrap();
    doc.feature_mut(hole).unwrap().participants = vec!["Plate".into()];
    // Each body's name, volume and face names, and each feature's warning, to compare with what a
    // fresh evaluation makes.
    type Shape = (Vec<(String, i64, Vec<String>)>, Vec<Option<String>>);
    let shape = |m: &Model| -> Shape {
        let bodies = m
            .state()
            .bodies
            .iter()
            .map(|b| (b.name.clone(), (kernel::measure(&b.body).unwrap().volume * 1e6).round() as i64, (*crate::naming::face_names(b)).clone()))
            .collect();
        (bodies, m.results.iter().map(|r| r.warning.clone()).collect())
    };
    let fresh = |doc: &Document| {
        let mut m = Model::new();
        m.evaluate(doc);
        shape(&m)
    };
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let volume = |m: &Model| kernel::measure(&m.state().body("Plate").unwrap().body).unwrap().volume;
    assert!(volume(&model) < 40.0 * 40.0 * 4.0 - 1.0, "the holes cut the plate: {}", volume(&model));
    let before = model.state_before(hole);
    let reads = doc.feature(hole).unwrap().reads(&doc, &BTreeMap::new(), &before).expect("the tilted hole knows what it reads");
    let names: Vec<&str> = reads.bodies.iter().map(|&i| before.bodies[i].name.as_str()).collect();
    assert_eq!(names, ["Plate"], "the body it cuts, not Far");

    // The block away from both holes grows: the block alone is built again.
    if let FeatureKind::Box { length, .. } = &mut doc.feature_mut(far).unwrap().kind {
        *length = "8".into();
    }
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 1, "only the far block");
    assert_eq!(shape(&model), fresh(&doc));

    // The plate they cut grows: the plate and the holes.
    if let FeatureKind::Box { width, .. } = &mut doc.feature_mut(plate).unwrap().kind {
        *width = "44".into();
    }
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 2, "the plate and the holes");
    assert_eq!(shape(&model), fresh(&doc));
}

/// A hole at points of a sketch reads the bodies about its axes in every component, as its tools
/// meet them, not only those of its own component: a block of another part away from its axes
/// changing leaves it as it was, and the same block moved into an axis drills it again. In an
/// assembly of many parts, every hole was drilled again after a change to any part (#27072).
#[test]
fn a_hole_at_sketch_points_reads_the_bodies_of_other_parts_about_its_axes() {
    let mut doc = Document::new("Holes in parts");
    let part = doc.add_component(Some("Plate part"), 0).unwrap();
    let other = doc.add_component(Some("Block part"), 0).unwrap();
    block(&mut doc, "Plate", Vec3::new(-20.0, -20.0, 0.0), [40.0, 40.0, 4.0]);
    block(&mut doc, "Block", Vec3::new(60.0, 60.0, 0.0), [5.0; 3]);
    let (plate, moved) = (doc.features[0].id, doc.features[1].id);
    doc.feature_mut(plate).unwrap().component = part;
    doc.feature_mut(moved).unwrap().component = other;
    let mut sk = Sketch::new();
    let first = sk.add_point(Vec2::new(5.0, 0.0), None).unwrap();
    let second = sk.add_point(Vec2::new(-10.0, 0.0), None).unwrap();
    let ids = vec![sk.points[first].id.clone(), sk.points[second].id.clone()];
    let top = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "4 mm".into() };
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: top, sketch: sk }, Some("Points")).unwrap();
    doc.feature_mut(sketch).unwrap().component = part;
    let hole_kind: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "hole", "position": [0, 0, 0], "direction": [0, 0, -1], "diameter": "5",
        "points": {"sketch": sketch, "ids": ids},
    }))
    .unwrap();
    let hole = doc.add_feature(hole_kind, Some("Holes")).unwrap();
    doc.feature_mut(hole).unwrap().component = part;
    doc.feature_mut(hole).unwrap().participants = vec!["Plate".into()];
    let fresh = |doc: &Document| full_eval_snapshot(&cold_model(doc));
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
    let read_names = |model: &Model, doc: &Document| -> Vec<String> {
        let before = model.state_before(hole);
        let reads = doc.feature(hole).unwrap().reads(doc, &BTreeMap::new(), &before).expect("the hole knows what it reads");
        reads.bodies.iter().map(|&i| before.bodies[i].name.clone()).collect()
    };
    assert_eq!(read_names(&model, &doc), ["Plate"], "the body it cuts, not the other part's block away from it");

    // The other part's block grows away from the holes: the block alone is built again.
    if let FeatureKind::Box { length, .. } = &mut doc.feature_mut(moved).unwrap().kind {
        *length = "8".into();
    }
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 1, "only the other part's block");
    assert_eq!(full_eval_snapshot(&model), fresh(&doc));

    // The block moves over the first hole, inside its drill's width: the block and the holes.
    if let FeatureKind::Box { corner, length, width, height, .. } = &mut doc.feature_mut(moved).unwrap().kind {
        *corner = point_expr(Vec3::new(4.0, -1.0, 6.0));
        (*length, *width, *height) = ("2".into(), "2".into(), "2".into());
    }
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 2, "the block and the holes");
    assert_eq!(full_eval_snapshot(&model), fresh(&doc));
    assert_eq!(read_names(&model, &doc), ["Plate", "Block"], "the other part's block on an axis is read");
}

/// A blind hole at points of a sketch inside a body starts at the sketch's plane when the plane is
/// a derived one, and at the body's surface when the plane is given outright
/// ([`super::hole_from_inside`]). The sketch's key holds its solved plane and geometry, not which
/// kind of plane it lies on: the hole's own key says so ([`super::hole_start_digest`]), and a
/// sketch set on another kind of plane in the same place drills the hole again, whether the hole
/// knows what it reads or not.
#[test]
fn a_hole_at_sketch_points_is_drilled_again_when_its_sketch_takes_another_kind_of_plane() {
    // Naming the body it cuts (it knows what it reads), and cutting every body (it does not).
    for cut in ["Plate", "*"] {
        let mut doc = Document::new("Hole start");
        block(&mut doc, "Plate", Vec3::new(-20.0, -20.0, 0.0), [40.0, 40.0, 10.0]);
        let mut sk = Sketch::new();
        let point = sk.add_point(Vec2::new(5.0, 0.0), None).unwrap();
        let ids = vec![sk.points[point].id.clone()];
        let inside = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "6 mm".into() };
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: inside, sketch: sk }, Some("Points")).unwrap();
        let hole_kind: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "hole", "position": [0, 0, 0], "direction": [0, 0, -1], "diameter": "5", "depth": "2",
            "points": {"sketch": sketch, "ids": ids},
        }))
        .unwrap();
        let hole = doc.add_feature(hole_kind, Some("Hole")).unwrap();
        doc.feature_mut(hole).unwrap().participants = vec![cut.into()];
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{cut}: {:?}", model.results);
        let reads = doc.feature(hole).unwrap().reads(&doc, &BTreeMap::new(), &model.state_before(hole));
        assert_eq!(reads.is_some(), cut == "Plate", "{cut}: whether the hole knows what it reads");
        let key = model.state().sketch_keys.get(&sketch).copied();

        // The same plane, given outright: the sketch solves as it did, and the hole starts elsewhere.
        let solved = model.state().sketch(sketch).unwrap().plane;
        if let FeatureKind::Sketch { plane, .. } = &mut doc.feature_mut(sketch).unwrap().kind {
            *plane = PlaneRef::Custom { plane: solved };
        }
        model.evaluate(&doc);
        assert_eq!(model.state().sketch_keys.get(&sketch).copied(), key, "{cut}: the sketch's key does not tell the two planes apart");
        assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&doc)), "{cut}");
    }
}

/// Gives box feature `id` the corner `at` and the size `size`.
fn reshape(doc: &mut Document, id: u64, at: Vec3, size: [f64; 3]) {
    if let FeatureKind::Box { corner, length, width, height, .. } = &mut doc.feature_mut(id).unwrap().kind {
        *corner = point_expr(at);
        (*length, *width, *height) = (size[0].to_string().into(), size[1].to_string().into(), size[2].to_string().into());
    }
}

/// `model` holds what a fresh evaluation of `doc` makes, its warnings and notes too.
fn assert_as_fresh(model: &Model, doc: &Document, what: &str) {
    let said = |m: &Model| -> Vec<_> { m.results.iter().map(|r| (r.error.clone(), r.warning.clone(), r.info_note())).collect() };
    let cold = cold_model(doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{what}: {:?}", said(model));
    assert_eq!(said(model), said(&cold), "{what}");
    assert_eq!(full_eval_snapshot(model), full_eval_snapshot(&cold), "{what}");
}

/// Evaluates `doc` as `edit` changes it, which builds `rebuilt` features, then `doc` itself again
/// without the whole models the cache kept, which builds none: both as a fresh evaluation does.
fn edit_and_undo(model: &mut Model, doc: &Document, what: &str, rebuilt: usize, edit: impl FnOnce(&mut Document)) {
    let mut edited = doc.clone();
    edit(&mut edited);
    model.evaluate(&edited);
    assert_eq!(model.last_recomputed, rebuilt, "{what}");
    assert_as_fresh(model, &edited, what);
    undo_and_redo(model, std::iter::once(doc), what);
}

/// Evaluates each of `docs`, all evaluated before, without the whole models the cache kept:
/// nothing is built again, and each is as a fresh evaluation makes it.
fn undo_and_redo<'a>(model: &mut Model, docs: impl Iterator<Item = &'a Document>, what: &str) {
    for doc in docs {
        model.cache.lock().unwrap().forget_states();
        model.evaluate(doc);
        assert_eq!(model.last_recomputed, 0, "{what}, undone");
        assert_as_fresh(model, doc, what);
    }
}

/// A tapped hole at points of a sketch reads every body of the model, as its thread is looked for
/// on any of them, and so does a hole that names none: a change undone brings its result back, its
/// threads too, and anything it reads changed drills it again.
#[test]
fn a_tapped_hole_at_sketch_points_comes_back_with_an_undo() {
    // Naming the body it cuts, and cutting any of its component's.
    for named in [true, false] {
        let mut doc = Document::new("Tapped holes");
        let part = doc.add_component(Some("Part"), 0).unwrap();
        block(&mut doc, "Plate", Vec3::new(-20.0, -20.0, 0.0), [40.0, 40.0, 10.0]);
        block(&mut doc, "Far", Vec3::new(60.0, 60.0, -20.0), [12.0, 12.0, 6.0]);
        let (plate, far) = (doc.features[0].id, doc.features[1].id);
        let mut sk = Sketch::new();
        let first = sk.add_point(Vec2::new(5.0, 0.0), None).unwrap();
        let second = sk.add_point(Vec2::new(-10.0, 0.0), None).unwrap();
        let ids = vec![sk.points[first].id.clone(), sk.points[second].id.clone()];
        let at = |height: &str| PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: height.into() };
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: at("10 mm"), sketch: sk }, Some("Points")).unwrap();
        let hole_kind: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "hole", "position": [0, 0, 0], "direction": [0, 0, -1], "diameter": "4.2", "thread": "M5",
            "points": {"sketch": sketch, "ids": ids},
        }))
        .unwrap();
        let hole = doc.add_feature(hole_kind, Some("Taps")).unwrap();
        if named {
            doc.feature_mut(hole).unwrap().participants = vec!["Plate".into()];
        }
        let mut model = Model::new();
        model.evaluate(&doc);
        assert_as_fresh(&model, &doc, "made");
        assert_eq!(model.state().threads.len(), 2);
        let reads = doc.feature(hole).unwrap().reads(&doc, &BTreeMap::new(), &model.state_before(hole)).expect("the hole knows what it reads");
        assert_eq!((reads.bodies, reads.sketches), (vec![0, 1], vec![sketch]), "every body and its sketch");

        // The bodies: the one it cuts, and one away from it, under a hole, hidden, gone or new.
        edit_and_undo(&mut model, &doc, "the plate grows", 2, |d| reshape(d, plate, Vec3::new(-20.0, -20.0, 0.0), [40.0, 44.0, 10.0]));
        edit_and_undo(&mut model, &doc, "the block grows", 2, |d| reshape(d, far, Vec3::new(60.0, 60.0, -20.0), [12.0, 12.0, 9.0]));
        edit_and_undo(&mut model, &doc, "the block under a hole", 2, |d| reshape(d, far, Vec3::new(-1.0, -6.0, -20.0), [12.0, 12.0, 6.0]));
        edit_and_undo(&mut model, &doc, "the block hidden", 0, |d| d.visibility.hidden_bodies = vec!["Far".into()]);
        edit_and_undo(&mut model, &doc, "the block suppressed", 1, |d| d.feature_mut(far).unwrap().suppressed = true);
        // The same bodies as with it suppressed, so that result comes back.
        edit_and_undo(&mut model, &doc, "the block gone", 0, |d| {
            d.features.remove(1);
        });
        edit_and_undo(&mut model, &doc, "the block in another part", 2, |d| d.feature_mut(far).unwrap().component = part);
        edit_and_undo(&mut model, &doc, "a new block under a hole", 2, |d| {
            block(d, "New", Vec3::new(-16.0, -6.0, -20.0), [12.0, 12.0, 6.0]);
            let new = d.features.pop().unwrap();
            d.features.insert(2, new);
        });
        edit_and_undo(&mut model, &doc, "another body under the plate's name", 2, |d| {
            d.feature_mut(plate).unwrap().kind = FeatureKind::Cylinder {
                base: point_expr(Vec3::ZERO),
                axis: crate::dir_expr(Vec3::Z),
                radius: "20".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            };
        });
        // Its sketch.
        edit_and_undo(&mut model, &doc, "a point moves", 2, |d| d.sketch_mut(sketch).unwrap().points[second].pos = Vec2::new(-12.0, 3.0));
        edit_and_undo(&mut model, &doc, "the sketch's plane moves", 2, |d| {
            if let FeatureKind::Sketch { plane, .. } = &mut d.feature_mut(sketch).unwrap().kind {
                *plane = at("8 mm");
            }
        });
        // Its own definition.
        edit_and_undo(&mut model, &doc, "another size", 1, |d| {
            if let FeatureKind::Hole { thread, diameter, .. } = &mut d.feature_mut(hole).unwrap().kind {
                (*thread, *diameter) = (Some("M6".into()), "5".into());
            }
        });
        edit_and_undo(&mut model, &doc, "a class", 1, |d| {
            if let FeatureKind::Hole { thread_class, .. } = &mut d.feature_mut(hole).unwrap().kind {
                *thread_class = Some("6H".into());
            }
        });
        edit_and_undo(&mut model, &doc, "a thread depth", 1, |d| {
            if let FeatureKind::Hole { thread_depth, .. } = &mut d.feature_mut(hole).unwrap().kind {
                *thread_depth = Some("4".into());
            }
        });
        edit_and_undo(&mut model, &doc, "a depth", 1, |d| {
            if let FeatureKind::Hole { depth, .. } = &mut d.feature_mut(hole).unwrap().kind {
                *depth = Some("7".into());
            }
        });

        // A modelled thread may read anything, as before; undone, the cosmetic one comes back.
        let mut modelled = doc.clone();
        if let FeatureKind::Hole { modeled, .. } = &mut modelled.feature_mut(hole).unwrap().kind {
            *modeled = true;
        }
        model.evaluate(&modelled);
        assert_eq!(model.last_recomputed, 1, "{:?}", model.results);
        assert!(model.state().threads.is_empty() && model.state().modelled_threads.contains_key(&hole), "{:?}", model.results);
        assert!(modelled.feature(hole).unwrap().reads(&modelled, &BTreeMap::new(), &model.state_before(hole)).is_none());
        undo_and_redo(&mut model, std::iter::once(&doc), "a modelled thread");

        // Several edits undone one by one, then made again.
        let steps = [40.0, 42.0, 46.0, 50.0].map(|width| {
            let mut d = doc.clone();
            reshape(&mut d, plate, Vec3::new(-20.0, -20.0, 0.0), [40.0, width, 10.0]);
            d
        });
        for d in &steps {
            model.evaluate(d);
        }
        undo_and_redo(&mut model, steps.iter().rev().chain(&steps), "the plate's width");
    }
}

/// A cylinder body named `name` standing on `base` along Z.
fn shaft(doc: &mut Document, name: &str, base: Vec3, radius: f64, height: f64) {
    let id = doc
        .add_feature(
            FeatureKind::Cylinder {
                base: point_expr(base),
                axis: crate::dir_expr(Vec3::Z),
                radius: radius.to_string().into(),
                height: height.to_string().into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            None,
        )
        .unwrap();
    doc.feature_mut(id).unwrap().body_names = vec![name.into()];
}

/// The work of adding `kind` at the end of `doc`, and the tap markings the design then has.
fn marking_work(doc: &mut Document, kind: FeatureKind) -> (Counts, Vec<ThreadInfo>) {
    let mut model = Model::new();
    model.evaluate(doc);
    let id = doc.add_feature(kind, None).unwrap();
    let work = counted(|| model.evaluate(doc));
    assert_eq!(model.result(id).unwrap().error, None, "the feature builds");
    (work, model.state().threads.clone())
}

/// A cosmetic tap marking at `p`.
fn marking(p: Vec3) -> FeatureKind {
    FeatureKind::Thread {
        face: FacePick(p),
        designation: Some("M6".into()),
        length: None,
        offset: None,
        modeled: false,
        from: None,
        up_to: None,
        series: crate::thread_forms::default_series(),
        class: None,
        hand: crate::thread_forms::ThreadHand::Right,
        starts: 1,
        ease_out: None,
        to_bottom: false,
        clearance: None,
        tip: Default::default(),
        chamfer_angle: None,
        chamfer_depth: None,
        steep_flank: Default::default(),
        continuous_flanks: false,
        cone_tip: false,
        start_on_face: false,
        old_auto_size: false,
        face_as_drawn: false,
        series_from_designation: false,
        additional_faces: Vec::new(),
        target_bodies: Vec::new(),
        single_face_selection: false,
    }
}

/// Four selected cylindrical faces on one plate for a grouped Thread feature.
fn grouped_thread_document(modeled: bool) -> (Document, u64) {
    let mut doc = Document::new("grouped threads");
    block(&mut doc, "Part", Vec3::new(-15.0, -15.0, 0.0), [30.0, 30.0, 2.0]);
    let mut faces = Vec::new();
    for (x, y) in [(-8.0, -8.0), (8.0, -8.0), (-8.0, 8.0), (8.0, 8.0)] {
        doc.add_feature(
            FeatureKind::Cylinder {
                base: point_expr(Vec3::new(x, y, 2.0)),
                axis: crate::dir_expr(Vec3::Z),
                radius: "3".into(),
                height: "4".into(),
                operation: Operation::Join,
                references: Vec::new(),
            },
            None,
        )
        .unwrap();
        faces.push(FacePick(Vec3::new(x + 3.0, y, 5.0)));
    }
    let mut kind = marking(faces.remove(0).0);
    if let FeatureKind::Thread { additional_faces, modeled: value, designation, .. } = &mut kind {
        *additional_faces = faces;
        *value = modeled;
        *designation = Some("M6x0.75".into());
    }
    let id = doc.add_feature(kind, None).unwrap();
    (doc, id)
}

/// A cosmetic group keeps one feature and one marking at each selected cylindrical face.
#[test]
fn a_grouped_thread_marks_every_selected_face_with_one_feature() {
    let (doc, id) = grouped_thread_document(false);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert_eq!(model.result(id).unwrap().error, None);
    assert_eq!(doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Thread { .. })).count(), 1);
    let state = model.state();
    let threads = &state.threads;
    assert_eq!(threads.len(), 4);
    assert!(threads.iter().all(|t| t.feature == id && t.designation == "M6x0.75"));
    let origins: Vec<_> = threads.iter().map(|t| (t.axis_point.x.round() as i64, t.axis_point.y.round() as i64)).collect();
    assert_eq!(origins, vec![(-8, -8), (8, -8), (-8, 8), (8, 8)]);
}

#[test]
fn a_pattern_replays_every_grouped_thread_pick_on_its_named_body() {
    let (mut doc, id) = grouped_thread_document(false);
    if let FeatureKind::Thread { additional_faces, target_bodies, .. } = &mut doc.feature_mut(id).unwrap().kind {
        additional_faces.truncate(1);
        *target_bodies = vec!["Part".into(); 2];
    }
    let pattern = doc
        .add_feature(
            FeatureKind::Pattern {
                body_name_template: None,
                body_name_start: None,
                features: vec![FeatureId(id)],
                pattern: PatternKind::Rectangular {
                    dir1: Dir(Vec3::Y),
                    count1: "2".into(),
                    spacing1: "16".into(),
                    dir2: None,
                    count2: None,
                    spacing2: None,
                    reference1: None,
                    reference2: None,
                    skip: Vec::new(),
                    skip_members: Vec::new(),
                    alignment: solidcraft_sketch::PatternAlignment::Right,
                    alignment2: Default::default(),
                    reversed: false,
                    reversed2: false,
                    distance1: Default::default(),
                    distance2: Default::default(),
                    extent1: None,
                    extent2: None,
                    copy_at_end1: false,
                    copy_at_end2: false,
                    spacing_list1: Vec::new(),
                    spacing_list2: Vec::new(),
                },
                bodies: Vec::new(),
                placements: Vec::new(),
                components: Vec::new(),
                occurrences: Vec::new(),
                seeds: Vec::new(),
                join: false,
                blend_copies_together: false,
            },
            None,
        )
        .unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert_eq!(model.result(id).unwrap().error, None);
    assert_eq!(model.result(pattern).unwrap().error, None);
    let state = model.state();
    let copied: Vec<_> = state
        .threads
        .iter()
        .filter(|t| t.feature == pattern)
        .map(|t| (t.body.as_str(), t.axis_point.x.round() as i64, t.axis_point.y.round() as i64))
        .collect();
    assert_eq!(copied, vec![("Part", -8, 8), ("Part", 8, 8)]);
}

/// A pattern replays the continuous-flank group and reuses only its final exact output.
#[test]
fn a_patterned_modelled_thread_reuses_its_final_check() {
    let (mut doc, id) = grouped_thread_document(true);
    if let FeatureKind::Thread { additional_faces, target_bodies, continuous_flanks, .. } = &mut doc.feature_mut(id).unwrap().kind {
        additional_faces.truncate(1);
        *target_bodies = vec!["Part".into(); 2];
        *continuous_flanks = true;
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|result| result.error.is_none()));
    let pattern = doc
        .add_feature(
            FeatureKind::Pattern {
                body_name_template: None,
                body_name_start: None,
                features: vec![FeatureId(id)],
                pattern: PatternKind::Rectangular {
                    dir1: Dir(Vec3::Y),
                    count1: "2".into(),
                    spacing1: "16".into(),
                    dir2: None,
                    count2: None,
                    spacing2: None,
                    reference1: None,
                    reference2: None,
                    skip: Vec::new(),
                    skip_members: Vec::new(),
                    alignment: solidcraft_sketch::PatternAlignment::Right,
                    alignment2: Default::default(),
                    reversed: false,
                    reversed2: false,
                    distance1: Default::default(),
                    distance2: Default::default(),
                    extent1: None,
                    extent2: None,
                    copy_at_end1: false,
                    copy_at_end2: false,
                    spacing_list1: Vec::new(),
                    spacing_list2: Vec::new(),
                },
                bodies: Vec::new(),
                placements: Vec::new(),
                components: Vec::new(),
                occurrences: Vec::new(),
                seeds: Vec::new(),
                join: false,
                blend_copies_together: false,
            },
            None,
        )
        .unwrap();
    let work = counted(|| model.evaluate(&doc));
    let result = model.result(pattern).unwrap();
    assert_eq!(result.error, None);
    assert_eq!(work.thread_cuts, 1);
    assert_eq!(work.kept_checks, 1);
    assert_eq!(work.detached_checks, 0);
    assert_eq!(work.reused_checks, 1);
    let body = &result.state.body("Part").unwrap().body;
    assert!(!super::checked_thread_output(body), "the pattern's receipt ends with its scope");
    kernel::check_kept(body).unwrap();
}

/// Different points on the same cylindrical interval create just one marking.
fn tapped_plate() -> Document {
    let mut doc = Document::new("tapped plate");
    block(&mut doc, "Plate", Vec3::ZERO, [90.0, 30.0, 10.0]);
    doc
}

/// Centres of the seed and its three +X copies on the top face.
fn tapped_spots() -> [Vec3; 4] {
    [10.0, 30.0, 50.0, 70.0].map(|x| Vec3::new(x, 10.0, 10.0))
}

/// An M8 hole at `at`, drilled 8 mm deep at d - P = 6.75 mm, the metric tap drill this test was
/// written with (within M8's drills, 6.647 to 6.8 mm). `modelled` cuts the groove (thread depth
/// 6 mm); otherwise the hole is the same drill with no thread.
fn m8_hole(at: Vec3, modelled: bool) -> FeatureKind {
    let diameter = "6.75".to_string();
    FeatureKind::Hole {
        position: FacePick(at),
        at: None,
        direction: crate::dir_expr(-Vec3::Z),
        diameter: diameter.into(),
        depth: Some("8".into()),
        hole: HoleKind::default(),
        points: None,
        auto_thread_diameter: false,
        saved_drill_for: None,
        clearance: None,
        thread: modelled.then(|| "M8".into()),
        thread_depth: modelled.then(|| "6".into()),
        hand: crate::thread_forms::ThreadHand::Right,
        thread_class: None,
        modeled: modelled,
        ease_out: None,
        face_as_drawn: false,
        half_turn_flanks: false,
        drilled_then_sized: false,
        to: None,
        to_ref: None,
        references: Vec::new(),
        old_surface_start: false,
        mirror_outward: false,
        measure_from: Default::default(),
        hardware: None,
        from_position: false,
        position_in_component: false,
        far: None,
    }
}

/// Rectangular pattern of `feature` only: +X, four instances, 20 mm apart.
fn pattern_along_x(feature: u64) -> FeatureKind {
    FeatureKind::Pattern {
        body_name_template: None,
        body_name_start: None,
        features: vec![FeatureId(feature)],
        pattern: PatternKind::Rectangular {
            reference1: None,
            reference2: None,
            skip: Vec::new(),
            skip_members: Vec::new(),
            dir1: Dir(Vec3::X),
            count1: "4".into(),
            spacing1: "20".into(),
            dir2: None,
            count2: None,
            spacing2: None,
            alignment: solidcraft_sketch::PatternAlignment::Right,
            alignment2: Default::default(),
            reversed: false,
            reversed2: false,
            distance1: Default::default(),
            distance2: Default::default(),
            extent1: None,
            extent2: None,
            copy_at_end1: false,
            copy_at_end2: false,
            spacing_list1: Vec::new(),
            spacing_list2: Vec::new(),
        },
        bodies: Vec::new(),
        placements: Vec::new(),
        components: Vec::new(),
        occurrences: Vec::new(),
        seeds: Vec::new(),
        join: false,
        blend_copies_together: false,
    }
}

fn built(doc: &Document) -> Model {
    let mut model = Model::new();
    model.evaluate(doc);
    assert!(model.results.iter().all(|result| result.error.is_none()), "{:?}", model.results);
    model
}

/// Every modelled copy of a tapped hole on one plate shares one thread boolean.
#[test]
fn a_pattern_of_modelled_tapped_holes_cuts_each_body_once() {
    let mut doc = tapped_plate();
    let hole = doc.add_feature(m8_hole(Vec3::new(10.0, 10.0, 10.0), true), None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert_eq!(model.result(hole).unwrap().error, None);
    let pattern = doc.add_feature(pattern_along_x(hole), None).unwrap();
    let work = counted(|| model.evaluate(&doc));
    assert_eq!(model.result(pattern).unwrap().error, None);
    let grooved = volume(&model, "Plate");
    let mut plain = tapped_plate();
    for at in tapped_spots() {
        plain.add_feature(m8_hole(at, false), None).unwrap();
    }
    let plain = volume(&built(&plain), "Plate");
    assert!(plain - grooved >= 1.0, "grooves remove material the plain bores do not: plain {plain}, grooved {grooved}");
    assert_eq!(work.thread_cuts, 1, "every copy on one body shares one cut, got {}", work.thread_cuts);
}

/// The patterned plate matches four separate modelled holes at the same spots.
#[test]
fn a_pattern_of_modelled_tapped_holes_matches_separate_holes() {
    let mut patterned = tapped_plate();
    let hole = patterned.add_feature(m8_hole(Vec3::new(10.0, 10.0, 10.0), true), None).unwrap();
    patterned.add_feature(pattern_along_x(hole), None).unwrap();
    let patterned = built(&patterned);
    let mut separate = tapped_plate();
    for at in tapped_spots() {
        separate.add_feature(m8_hole(at, true), None).unwrap();
    }
    let separate = built(&separate);
    let (patterned_volume, separate_volume) = (volume(&patterned, "Plate"), volume(&separate, "Plate"));
    let scale = patterned_volume.abs().max(separate_volume.abs());
    assert!((patterned_volume - separate_volume).abs() < 1e-6 * scale, "{patterned_volume} vs {separate_volume}");
}

/// The tapped plate with a plain 4 mm hole through it at each of [`tapped_spots`].
fn holed_plate() -> Document {
    let mut doc = tapped_plate();
    for at in tapped_spots() {
        doc.add_feature(cutter(Vec3::new(at.x, at.y, -1.0), 2.0, 12.0), None).unwrap();
    }
    doc
}

/// A modelled M4x0.7 Thread feature on the walls of the holes at `spots`, its grooves' flanks
/// `continuous` (as a new one is made) or a face each turn.
fn m4_thread_on(spots: &[Vec3], continuous: bool) -> FeatureKind {
    let mut walls = spots.iter().map(|at| FacePick(Vec3::new(at.x + 2.0, at.y, 5.0)));
    let mut kind = marking(walls.next().unwrap().0);
    if let FeatureKind::Thread { designation, modeled, continuous_flanks, additional_faces, .. } = &mut kind {
        *designation = Some("M4x0.7".into());
        *modeled = true;
        *continuous_flanks = continuous;
        *additional_faces = walls.collect();
    }
    kind
}

/// A modelled Thread feature on holes lying apart sets every wall to size, then cuts their
/// grooves once, as a pattern of tapped holes does: each wall set on a body that already had the
/// earlier grooves made the feature's time grow with the square of its faces.
#[test]
fn a_modelled_thread_on_holes_apart_cuts_their_grooves_once() {
    for continuous in [true, false] {
        let mut doc = holed_plate();
        let (work, _) = marking_work(&mut doc, m4_thread_on(&tapped_spots(), continuous));
        assert_eq!(work.thread_cuts, 1, "continuous flanks {continuous}: every wall on one body shares one cut, got {}", work.thread_cuts);
        assert_eq!(work.thread_face_moves, 1, "continuous flanks {continuous}: every wall is set in one face move, got {}", work.thread_face_moves);
    }
}

/// The holes threaded by one feature match the same holes threaded one feature each, with either
/// flank style.
#[test]
fn a_modelled_thread_on_holes_apart_matches_one_thread_per_hole() {
    for continuous in [true, false] {
        let mut together = holed_plate();
        together.add_feature(m4_thread_on(&tapped_spots(), continuous), None).unwrap();
        let together = built(&together);
        let mut one_each = holed_plate();
        for at in tapped_spots() {
            one_each.add_feature(m4_thread_on(&[at], continuous), None).unwrap();
        }
        let one_each = built(&one_each);
        let (together_volume, one_each_volume) = (volume(&together, "Plate"), volume(&one_each, "Plate"));
        let scale = together_volume.abs().max(one_each_volume.abs());
        assert!((together_volume - one_each_volume).abs() < 1e-6 * scale, "continuous flanks {continuous}: {together_volume} vs {one_each_volume}");
    }
}

/// Different points on the same cylindrical interval create just one marking.
#[test]
fn duplicate_grouped_thread_picks_resolve_to_one_marking() {
    let (mut doc, id) = grouped_thread_document(false);
    if let FeatureKind::Thread { additional_faces, .. } = &mut doc.feature_mut(id).unwrap().kind {
        additional_faces.push(FacePick(Vec3::new(-8.0, -5.0, 4.0)));
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    assert_eq!(model.result(id).unwrap().error, None);
    assert_eq!(model.state().threads.len(), 4);
}

/// A malformed saved group is bounded before expensive geometry is visited.
#[test]
fn an_oversized_grouped_thread_is_refused() {
    let (mut doc, id) = grouped_thread_document(false);
    if let FeatureKind::Thread { additional_faces, .. } = &mut doc.feature_mut(id).unwrap().kind {
        *additional_faces = vec![FacePick(Vec3::new(-5.0, -8.0, 5.0)); 1024];
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.result(id).unwrap().error.as_ref().is_some_and(|e| e.contains("at most 1024")));
    assert!(model.state().threads.is_empty());
}

/// A body-qualified modelled group cuts every selected shaft within one timeline feature.
#[test]
fn a_grouped_modelled_thread_cuts_every_selected_shaft() {
    let (mut doc, id) = grouped_thread_document(true);
    if let FeatureKind::Thread { target_bodies, .. } = &mut doc.feature_mut(id).unwrap().kind {
        *target_bodies = vec!["Part".into(); 4];
    }
    assert_eq!(doc.feature(id).unwrap().kind.input_bodies(), ["Part"; 4]);
    assert_eq!(doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Thread { .. })).count(), 1);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert_eq!(model.result(id).unwrap().error, None);
    let before = model.state_before(id);
    let after = model.state();
    assert_eq!(after.bodies.len(), 1);
    assert!(!before.bodies[0].body.same_shape(&after.bodies[0].body));
    assert!(after.threads.is_empty(), "modelled threads are geometry, not tap markings");
    let base_volume = kernel::measure(&before.bodies[0].body).unwrap().volume;
    let threaded_volume = kernel::measure(&after.bodies[0].body).unwrap().volume;
    assert!(base_volume - threaded_volume > 8.0, "all four grooves remove material");
    for (x, y) in [(-8.0, -8.0), (8.0, -8.0), (-8.0, 8.0), (8.0, 8.0)] {
        // Four phases at radius 2.9 mm, inside the original 3 mm shaft. A 0.75 mm
        // ISO groove spans more than a quarter turn there, so at least one is cut.
        let probes = [Vec3::new(x + 2.9, y, 4.0), Vec3::new(x, y + 2.9, 4.0), Vec3::new(x - 2.9, y, 4.0), Vec3::new(x, y - 2.9, 4.0)];
        assert!(probes.iter().all(|p| before.bodies[0].body.classify_point(*p).unwrap() == kernel::PointClass::Inside));
        assert!(
            probes.iter().any(|p| after.bodies[0].body.classify_point(*p).unwrap() == kernel::PointClass::Outside),
            "shaft at ({x}, {y}) is threaded"
        );
        assert_eq!(after.bodies[0].body.classify_point(Vec3::new(x, y, 4.0)).unwrap(), kernel::PointClass::Inside, "the shaft core stays intact");
        assert_eq!(
            after.bodies[0].body.classify_point(Vec3::new(x, y, 1.0)).unwrap(),
            kernel::PointClass::Inside,
            "the supporting plate stays intact"
        );
    }
}

/// A bad later pick refuses the complete group rather than leaving earlier markings behind.
#[test]
fn an_invalid_grouped_thread_face_keeps_the_starting_model() {
    let (mut doc, id) = grouped_thread_document(false);
    if let FeatureKind::Thread { additional_faces, .. } = &mut doc.feature_mut(id).unwrap().kind {
        additional_faces.push(FacePick(Vec3::new(1000.0, 0.0, 0.0)));
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.result(id).unwrap().error.is_some());
    assert!(model.state().threads.is_empty());
    let before = model.state_before(id);
    assert!(model.state().bodies[0].body.same_shape(&before.bodies[0].body));
}

/// Evaluate just the grouped thread, after its unchanged support geometry is already cached.
fn grouped_thread_work(mode: kernel::Validation, refuse_trim: bool, continuous_flanks: bool) -> (Counts, Model, u64) {
    let (mut doc, id) = grouped_thread_document(true);
    if let FeatureKind::Thread { continuous_flanks: value, .. } = &mut doc.feature_mut(id).unwrap().kind {
        *value = continuous_flanks;
    }
    doc.feature_mut(id).unwrap().suppressed = true;
    let mut model = Model::new();
    model.set_validation(mode);
    model.evaluate(&doc);
    assert!(model.results.iter().all(|result| result.error.is_none()));
    doc.feature_mut(id).unwrap().suppressed = false;
    let prior = super::thread::replace_empty_trim_for_test(refuse_trim);
    let work = counted(|| model.evaluate(&doc));
    super::thread::replace_empty_trim_for_test(prior);
    assert_eq!(model.result(id).unwrap().error, None, "the grouped thread builds");
    kernel::check_kept(&model.state().bodies[0].body).unwrap();
    (work, model, id)
}

/// Separate tools share one target cut and one full native-result validity check.
#[test]
fn a_grouped_modelled_thread_cuts_and_checks_each_target_once() {
    use solidcraft_kernel::api::record::brep::Surface;
    for continuous_flanks in [false, true] {
        let (work, model, _) = grouped_thread_work(kernel::Validation::EachFeature, false, continuous_flanks);
        assert_eq!(work.thread_cuts, 1);
        assert_eq!(work.kept_checks, 1);
        assert_eq!(work.detached_checks, 0, "reuse the check before copying a native body for another check");
        assert_eq!(work.reused_checks, 1);
        assert_eq!(work.grouped_thread_fallbacks, 0);
        let state = model.state();
        assert_eq!(state.bodies.len(), 1);
        let flanks = state.bodies[0]
            .body
            .try_record()
            .unwrap()
            .faces
            .iter()
            .filter(|f| {
                matches!(f.surface, Surface::Sweep { .. })
                    || (f.nurbs.is_none() && matches!(f.surface, Surface::Spline { .. } | Surface::RationalSpline { .. }))
            })
            .count();
        if continuous_flanks {
            assert_eq!(flanks, 8, "two whole flank faces on each of the four shafts");
        } else {
            assert!(flanks > 8, "historical half-turn faces remain segmented");
        }
    }
}

/// A refused grouped trim returns to the existing per-face square-stop fallback.
#[test]
fn a_grouped_thread_keeps_the_established_shoulder_fallback() {
    let (work, model, id) = grouped_thread_work(kernel::Validation::EachFeature, true, false);
    assert_eq!(work.grouped_thread_fallbacks, 1);
    assert_eq!(work.thread_cuts, 4, "the failed preparation never cut a target");
    assert_eq!(work.kept_checks + work.detached_checks, 1, "the fallback still validates its final body");
    assert_eq!(work.reused_checks, 0);
    assert!(model.result(id).unwrap().warning.as_ref().is_some_and(|w| w.contains("left uncut")));
}

/// A later replay step must still see the target in its component before feature-end stamping.
#[test]
fn modelled_thread_batching_and_fallback_keep_the_targets_component() {
    for refuse_trim in [false, true] {
        let (mut doc, id) = grouped_thread_document(true);
        let component = doc.add_component(Some("Threaded part"), 0).unwrap();
        assert_ne!(component, 0);
        for feature in &mut doc.features {
            feature.component = component;
        }
        doc.feature_mut(id).unwrap().suppressed = true;
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|result| result.error.is_none()));
        doc.feature_mut(id).unwrap().suppressed = false;
        let before = model.state();
        let original = before.body("Part").unwrap();
        assert_eq!(original.component, component);
        let mut after = (*before).clone();
        let _scope = super::EvalValidationGuard::new(kernel::Validation::EachFeature);
        let prior = super::thread::replace_empty_trim_for_test(refuse_trim);
        let mut result = Ok(());
        let mut warning = None;
        let work = counted(|| {
            result = kernel::validating(kernel::Validation::EachFeature, || {
                super::thread::eval(&doc, &BTreeMap::new(), doc.feature(id).unwrap(), &mut after, &mut warning)
            })
            .0;
        });
        super::thread::replace_empty_trim_for_test(prior);
        result.unwrap();
        assert_eq!(work.thread_cuts, if refuse_trim { 4 } else { 1 });
        assert_eq!(work.grouped_thread_fallbacks, usize::from(refuse_trim));
        let remade = after.body("Part").unwrap();
        assert_eq!(remade.name, original.name);
        assert_eq!(remade.feature, original.feature);
        assert_eq!(remade.component, component, "thread cuts keep their owner's identity before the next replay step");
        assert!(!remade.body.same_shape(&original.body), "the operation actually changed the target");
        kernel::check_kept(&remade.body).unwrap();
    }
}

/// Explicit Off mode keeps the original sequential orchestration and shoulder checks.
#[test]
fn grouped_thread_batching_does_not_change_explicit_off_validation() {
    let (work, _, _) = grouped_thread_work(kernel::Validation::Off, false, false);
    assert_eq!(work.thread_cuts, 4);
    assert_eq!(work.kept_checks, 4);
    assert_eq!(work.reused_checks, 0);
    assert_eq!(work.grouped_thread_fallbacks, 0);
}

/// A grouped thread over custom support bodies, with only its work counted.
fn custom_grouped_thread_work(mut doc: Document, faces: &[Vec3]) -> (Counts, Model, u64) {
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|result| result.error.is_none()));
    let mut kind = marking(faces[0]);
    if let FeatureKind::Thread { additional_faces, modeled, designation, .. } = &mut kind {
        *additional_faces = faces.iter().skip(1).copied().map(FacePick).collect();
        *modeled = true;
        *designation = Some("M6x0.75".into());
    }
    let id = doc.add_feature(kind, None).unwrap();
    let work = counted(|| model.evaluate(&doc));
    assert_eq!(model.result(id).unwrap().error, None, "the custom grouped thread builds");
    for body in &model.state().bodies {
        kernel::check_kept(&body.body).unwrap();
    }
    (work, model, id)
}

/// Distinct target bodies each keep one final cut and one complete native-result check.
#[test]
fn a_grouped_modelled_thread_cuts_and_checks_each_of_two_bodies_once() {
    let mut doc = Document::new("two threaded bodies");
    let mut faces = Vec::new();
    for (name, x) in [("First", 0.0), ("Second", 40.0)] {
        block(&mut doc, name, Vec3::new(x - 10.0, -10.0, 0.0), [20.0, 20.0, 2.0]);
        let boss = doc
            .add_feature(
                FeatureKind::Cylinder {
                    base: point_expr(Vec3::new(x, 0.0, 2.0)),
                    axis: crate::dir_expr(Vec3::Z),
                    radius: "3".into(),
                    height: "4".into(),
                    operation: Operation::Join,
                    references: Vec::new(),
                },
                None,
            )
            .unwrap();
        doc.feature_mut(boss).unwrap().participants = vec![name.into()];
        faces.push(Vec3::new(x + 3.0, 0.0, 5.0));
    }
    let (work, model, id) = custom_grouped_thread_work(doc, &faces);
    assert_eq!(work.thread_cuts, 2);
    assert_eq!(work.kept_checks, 2);
    assert_eq!(work.reused_checks, 2);
    assert_eq!(work.grouped_thread_fallbacks, 0);
    let before = model.state_before(id);
    let after = model.state();
    assert_eq!(after.bodies.len(), 2);
    for body in &after.bodies {
        assert!(!body.body.same_shape(&before.body(&body.name).unwrap().body));
    }
}

/// Overlapping exact boxes are not proof that two diagonally separated grooves can be joined.
#[test]
fn overlapping_grouped_thread_tool_boxes_keep_the_sequential_cutter() {
    let mut doc = Document::new("diagonal threads");
    block(&mut doc, "Part", Vec3::new(-10.0, -10.0, 0.0), [25.0, 25.0, 2.0]);
    let mut faces = Vec::new();
    for (x, y) in [(0.0, 0.0), (5.0, 5.0)] {
        doc.add_feature(
            FeatureKind::Cylinder {
                base: point_expr(Vec3::new(x, y, 2.0)),
                axis: crate::dir_expr(Vec3::Z),
                radius: "3".into(),
                height: "4".into(),
                operation: Operation::Join,
                references: Vec::new(),
            },
            None,
        )
        .unwrap();
        faces.push(Vec3::new(x + 3.0, y, 5.0));
    }
    let (work, model, _) = custom_grouped_thread_work(doc, &faces);
    assert_eq!(work.thread_cuts, 2, "no grouped target cut runs when the tool boxes overlap");
    assert_eq!(work.kept_checks, 2, "each ordinary shoulder cut still checks its own result");
    assert_eq!(work.reused_checks, 1, "only the last unchanged output satisfies the feature-end check");
    assert_eq!(work.grouped_thread_fallbacks, 0, "an unproven grouping is not a kernel failure");
    assert_eq!(model.state().bodies.len(), 1);
}

/// EachStep explicitly retains the existing per-face sequence and its shoulder checks.
#[test]
fn grouped_thread_batching_does_not_change_explicit_each_step_validation() {
    let (work, _, _) = grouped_thread_work(kernel::Validation::EachStep, false, false);
    assert_eq!(work.thread_cuts, 4);
    assert_eq!(work.kept_checks, 4);
    assert_eq!(work.reused_checks, 0);
    assert_eq!(work.grouped_thread_fallbacks, 0);
}

/// The validation work of a short modelled thread on a shaft joined to a plate.
fn shoulder_thread_checks(tip: crate::thread_forms::ThreadTip, continuous_flanks: bool) -> Counts {
    let mut doc = Document::new("shoulder checks");
    block(&mut doc, "Part", Vec3::new(-10.0, -10.0, 0.0), [20.0, 20.0, 2.0]);
    doc.add_feature(
        FeatureKind::Cylinder {
            base: point_expr(Vec3::new(0.0, 0.0, 2.0)),
            axis: crate::dir_expr(Vec3::Z),
            radius: "3".into(),
            height: "4".into(),
            operation: Operation::Join,
            references: Vec::new(),
        },
        None,
    )
    .unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|result| result.error.is_none()));
    let mut kind = marking(Vec3::new(3.0, 0.0, 5.0));
    if let FeatureKind::Thread { modeled, designation, tip: value, continuous_flanks: flanks, .. } = &mut kind {
        *modeled = true;
        *designation = Some("M6x0.75".into());
        *value = tip;
        *flanks = continuous_flanks;
    }
    let id = doc.add_feature(kind, None).unwrap();
    let work = counted(|| model.evaluate(&doc));
    let result = model.result(id).unwrap();
    assert_eq!(result.error, None, "the thread builds");
    assert!(!super::checked_thread_output(&result.state.bodies[0].body), "the receipt ends with the feature");
    // The retained native result passed inside the feature. Its reconstructed record must also pass.
    kernel::check_kept(&result.state.bodies[0].body).unwrap();
    work
}

/// A successful shoulder check already satisfies EachFeature's native-result check contract.
#[test]
fn a_modelled_thread_reuses_its_successful_shoulder_check() {
    for continuous_flanks in [false, true] {
        let work = shoulder_thread_checks(crate::thread_forms::ThreadTip::None, continuous_flanks);
        assert_eq!(work.kept_checks, 1, "check the native shoulder result once");
        assert_eq!(work.detached_checks, 0);
        assert_eq!(work.reused_checks, 1, "the unchanged final output reuses that success");
    }
}

/// A tip boolean creates another result; the shoulder's success cannot validate that result.
#[test]
fn a_chamfered_thread_still_checks_its_changed_output() {
    let work = shoulder_thread_checks(crate::thread_forms::ThreadTip::Both, false);
    assert_eq!(work.kept_checks + work.detached_checks, 2, "check the shoulder and the later chamfered result");
    assert_eq!(work.reused_checks, 0);
}

/// Continuous flanks cut the chamfer first, so the checked shoulder result includes the tip.
#[test]
fn a_continuous_chamfered_thread_reuses_its_final_shoulder_check() {
    let work = shoulder_thread_checks(crate::thread_forms::ThreadTip::Both, true);
    assert_eq!(work.kept_checks, 1);
    assert_eq!(work.detached_checks, 0);
    assert_eq!(work.reused_checks, 1);
}

/// Replaying a thread on one body retains one latest receipt, while other bodies keep theirs.
#[test]
fn thread_check_receipts_retain_only_the_latest_shape_per_body() {
    use super::{EvalValidationGuard, checked_thread_output, remember_checked_thread_output};
    let original = kernel::box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 2.0)).unwrap();
    let replacement = kernel::box_solid(Vec3::ZERO, Vec3::new(3.0, 2.0, 2.0)).unwrap();
    let other = kernel::box_solid(Vec3::new(10.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 2.0)).unwrap();
    let _scope = EvalValidationGuard::new(kernel::Validation::EachFeature);
    let retained = || {
        super::CHECKED_THREAD_OUTPUTS.with(|cell| {
            let checked = cell.take();
            let count = checked.as_ref().map_or(0, BTreeMap::len);
            cell.set(checked);
            count
        })
    };
    remember_checked_thread_output("First", &original);
    remember_checked_thread_output("Second", &other);
    assert_eq!(retained(), 2);
    for _ in 0..16 {
        remember_checked_thread_output("First", &replacement);
        assert_eq!(retained(), 2, "updates replace the previous receipt for this body");
    }
    assert!(!checked_thread_output(&original), "the earlier shape is no longer retained");
    assert!(checked_thread_output(&replacement.clone()));
    assert!(checked_thread_output(&other), "another body keeps its own receipt");
    let equal_geometry = kernel::box_solid(Vec3::ZERO, Vec3::new(3.0, 2.0, 2.0)).unwrap();
    assert!(!checked_thread_output(&equal_geometry), "equal geometry is not the checked record");
}

/// Successful checks belong to one exact shape and one feature, including nested and failed work.
#[test]
fn thread_check_receipts_are_scoped_to_one_feature_and_validation_mode() {
    use super::{EvalValidationGuard, checked_thread_output, remember_checked_thread_output};
    use kernel::Validation;
    let body = kernel::box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 2.0)).unwrap();
    let other = kernel::box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 2.0)).unwrap();
    let original_mode = super::EVAL_VALIDATION.get();
    remember_checked_thread_output("Part", &body);
    assert!(!checked_thread_output(&body), "there is no receipt outside a feature");
    {
        let _outer = EvalValidationGuard::new(Validation::EachFeature);
        remember_checked_thread_output("Part", &body);
        assert!(checked_thread_output(&body.clone()));
        assert!(!checked_thread_output(&other), "equal geometry is not the same result");
        for mode in [Validation::EachStep, Validation::Off, Validation::EachFeature] {
            let _inner = EvalValidationGuard::new(mode);
            assert!(!checked_thread_output(&body), "the inner feature has no outer receipts");
            remember_checked_thread_output("Other", &other);
            assert_eq!(checked_thread_output(&other), mode == Validation::EachFeature);
        }
        assert!(checked_thread_output(&body));
        assert!(!checked_thread_output(&other));
        let failed: std::result::Result<(), &str> = {
            let _inner = EvalValidationGuard::new(Validation::EachFeature);
            remember_checked_thread_output("Other", &other);
            Err("feature failed")
        };
        assert!(failed.is_err());
        assert!(checked_thread_output(&body));
        assert!(!checked_thread_output(&other), "failed feature receipts do not escape");
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _inner = EvalValidationGuard::new(Validation::EachFeature);
            remember_checked_thread_output("Other", &other);
            panic!("feature unwound");
        }));
        assert!(unwound.is_err());
        assert!(checked_thread_output(&body));
        assert!(!checked_thread_output(&other), "unwound feature receipts do not escape");
        let on_worker = body.clone();
        std::thread::spawn(move || assert!(!checked_thread_output(&on_worker), "worker scopes stay separate")).join().unwrap();
    }
    assert_eq!(super::EVAL_VALIDATION.get(), original_mode);
    assert!(!checked_thread_output(&body));
}

/// A tap marking looks for its cylinder in the bodies near it only: each body searched was
/// tessellated again, so many markings in a design of many bodies took quadratic time (#10227).
#[test]
fn a_tap_marking_searches_only_the_bodies_near_it() {
    let mut doc = Document::new("far");
    shaft(&mut doc, "Shaft", Vec3::ZERO, 3.0, 6.0);
    for i in 0..5 {
        block(&mut doc, &format!("Far{i}"), Vec3::new(200.0 * (i + 1) as f64, 0.0, 0.0), [50.0, 40.0, 30.0]);
    }
    let (work, threads) = marking_work(&mut doc, marking(Vec3::new(3.0, 0.0, 3.0)));
    assert_eq!(work.cylinder_search, 1, "only the shaft is searched");
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].body, "Shaft");
    assert_eq!(threads[0].designation, "M6");
    assert!((threads[0].radius - 3.0).abs() < 1e-6 && !threads[0].internal);

    // A tapped hole in a plate among far bodies: only the plate is searched for its wall.
    let mut doc = Document::new("tapped");
    block(&mut doc, "Plate", Vec3::ZERO, [60.0, 60.0, 12.0]);
    for i in 0..5 {
        block(&mut doc, &format!("Far{i}"), Vec3::new(200.0 * (i + 1) as f64, 0.0, 0.0), [50.0, 40.0, 30.0]);
    }
    let hole = FeatureKind::Hole {
        position: FacePick(Vec3::new(30.0, 30.0, 12.0)),
        at: None,
        direction: crate::dir_expr(-Vec3::Z),
        diameter: "5".into(),
        depth: Some("10".into()),
        hole: HoleKind::default(),
        points: None,
        thread: Some("M6".into()),
        thread_depth: None,
        hand: crate::thread_forms::ThreadHand::Right,
        thread_class: None,
        modeled: false,
        ease_out: None,
        face_as_drawn: false,
        half_turn_flanks: false,
        drilled_then_sized: false,
        to: None,
        to_ref: None,
        references: Vec::new(),
        old_surface_start: false,
        mirror_outward: false,
        measure_from: Default::default(),
        auto_thread_diameter: false,
        saved_drill_for: None,
        clearance: None,
        hardware: None,
        from_position: false,
        position_in_component: false,
        far: None,
    };
    let (work, threads) = marking_work(&mut doc, hole);
    assert_eq!(work.cylinder_search, 1, "only the plate is searched");
    assert_eq!(work.tapped_wall, 1, "only the plate's faces are read for the wall");
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].body, "Plate");
    assert!(threads[0].internal && (threads[0].radius - 2.5).abs() < 1e-6);
}

/// Bodies within reach of a tap marking are still searched: the shaft it lies on, a block 3 mm
/// off (within a twentieth of the block's size, where the cylinder search itself looks), and one
/// 3.6 mm off (just past it, but within the margin the boxes keep); a block 4.5 mm off is not.
/// The marking stays on the shaft.
#[test]
fn a_tap_marking_still_searches_the_bodies_within_its_reach() {
    let mut doc = Document::new("near");
    shaft(&mut doc, "Shaft", Vec3::ZERO, 3.0, 6.0);
    // Each block is 50 x 40 x 30 (a twentieth of its size is 3.54 mm), its face x = 3 + gap.
    for (name, gap) in [("Close", 3.0), ("Edge", 3.6), ("Clear", 4.5)] {
        block(&mut doc, name, Vec3::new(3.0 + gap, -20.0, 0.0), [50.0, 40.0, 30.0]);
    }
    let (work, threads) = marking_work(&mut doc, marking(Vec3::new(3.0, 0.0, 3.0)));
    assert_eq!(work.cylinder_search, 3, "the shaft, Close and Edge are searched");
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].body, "Shaft");

    // A pin in a hole a hair wider: a marking on the pin, and one on the hole's wall.
    for (p, body, internal) in [(Vec3::new(2.0, 0.0, 5.0), "Pin", false), (Vec3::new(2.5, 0.0, 5.0), "Plate", true)] {
        let mut doc = Document::new("pin");
        block(&mut doc, "Plate", Vec3::new(-20.0, -20.0, 0.0), [40.0, 40.0, 10.0]);
        let bore = FeatureKind::Cylinder {
            base: point_expr(Vec3::new(0.0, 0.0, -1.0)),
            axis: crate::dir_expr(Vec3::Z),
            radius: "2.5".into(),
            height: "12".into(),
            operation: Operation::Cut,
            references: Vec::new(),
        };
        doc.add_feature(bore, None).unwrap();
        shaft(&mut doc, "Pin", Vec3::ZERO, 2.0, 10.0);
        let mut kind = marking(p);
        if let FeatureKind::Thread { designation, .. } = &mut kind {
            *designation = None;
        }
        let (work, threads) = marking_work(&mut doc, kind);
        assert_eq!(work.cylinder_search, 2, "both bodies are searched for {body}");
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].body, body);
        assert_eq!(threads[0].internal, internal);
    }
}

/// A tap marking in a part looks in that part's own bodies first: the bodies of other parts are
/// in their own coordinates, so a part built alike has a face at the same point, and searching
/// it too tessellated every such body for nothing.
#[test]
fn a_tap_marking_in_a_part_searches_that_parts_bodies_first() {
    let mut doc = Document::new("parts");
    let mut parts = Vec::new();
    for name in ["A", "B"] {
        let comp = doc.add_component(Some(name), 0).unwrap();
        shaft(&mut doc, &format!("Shaft {name}"), Vec3::ZERO, 3.0, 6.0);
        doc.features.last_mut().unwrap().component = comp;
        parts.push(comp);
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    let id = doc.add_feature(marking(Vec3::new(3.0, 0.0, 3.0)), None).unwrap();
    doc.feature_mut(id).unwrap().component = parts[1];
    let work = counted(|| model.evaluate(&doc));
    assert_eq!(model.result(id).unwrap().error, None, "the marking builds");
    assert_eq!(work.cylinder_search, 1, "only part B's shaft is searched");
    let threads = &model.state().threads;
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].body, "Shaft B");
}

/// A flat sheet of the default rule (2.5 mm steel) on a `w` x `h` rectangle from `corner` on XY.
fn flat_sheet(doc: &mut Document, corner: Vec2, w: f64, h: f64) {
    let mut sk = Sketch::new();
    let p = [corner, corner + Vec2::new(w, 0.0), corner + Vec2::new(w, h), corner + Vec2::new(0.0, h)].map(|q| sk.add_point(q, None).unwrap());
    for k in 0..4 {
        sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
    }
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    doc.add_feature(FeatureKind::SheetBase { sketch: SketchId(sketch), profiles: ProfileSel::All, rule: None, flip: false }, None).unwrap();
}

/// A hole of `diameter` at `position`, drilling along `direction` through all.
fn hole(position: Vec3, direction: Vec3, diameter: f64) -> FeatureKind {
    serde_json::from_value(serde_json::json!({
        "type": "hole", "position": [position.x, position.y, position.z], "direction": [direction.x, direction.y, direction.z],
        "diameter": diameter.to_string(),
    }))
    .unwrap()
}

/// The sheet metal bodies of a model.
fn sheet_bodies(model: &Model) -> Vec<String> {
    model.state().surface_sheets.iter().map(|s| s.body.clone()).collect()
}

/// A cut leaves the sheets it cannot reach as they were, without checking that it would leave
/// each one unchanged (#10226).
#[test]
fn a_cut_leaves_sheets_it_cannot_reach_as_they_were() {
    let mut doc = Document::new("far sheets");
    for i in 0..5 {
        flat_sheet(&mut doc, Vec2::new(200.0 * i as f64, 0.0), 150.0, 100.0);
    }
    block(&mut doc, "Plate", Vec3::new(0.0, -200.0, 0.0), [60.0, 60.0, 12.0]);
    let work = cut_work(&mut doc, cutter(Vec3::new(30.0, -170.0, -1.0), 3.0, 20.0));
    assert_eq!(work.cut, 1, "only the plate goes through a boolean");
    assert_eq!(work.kept, sheet_bodies(&work.model), "every sheet is left as it was");
    assert!(volume(&work.model, "Plate") < 43_200.0 - 300.0, "and the plate is cut");
}

/// A tapped hole reads for its wall the faces of the bodies its drill line comes near: the plate
/// it is drilled in, a block far below on the same line, and one whose side lies a radius off the
/// line; not a block beside it. The marking stays in the plate's hole.
#[test]
fn a_tapped_hole_reads_the_bodies_along_its_drill_line() {
    let mut doc = Document::new("line");
    block(&mut doc, "Plate", Vec3::ZERO, [60.0, 60.0, 12.0]);
    block(&mut doc, "Below", Vec3::new(20.0, 20.0, -150.0), [20.0, 20.0, 20.0]);
    block(&mut doc, "Grazing", Vec3::new(32.5, 20.0, -60.0), [20.0, 20.0, 20.0]);
    block(&mut doc, "Beside", Vec3::new(50.0, 20.0, -60.0), [20.0, 20.0, 20.0]);
    let hole = FeatureKind::Hole {
        position: FacePick(Vec3::new(30.0, 30.0, 12.0)),
        at: None,
        direction: crate::dir_expr(-Vec3::Z),
        diameter: "5".into(),
        depth: Some("10".into()),
        hole: HoleKind::default(),
        points: None,
        thread: Some("M6".into()),
        thread_depth: None,
        hand: crate::thread_forms::ThreadHand::Right,
        thread_class: None,
        modeled: false,
        ease_out: None,
        face_as_drawn: false,
        half_turn_flanks: false,
        drilled_then_sized: false,
        to: None,
        to_ref: None,
        references: Vec::new(),
        old_surface_start: false,
        mirror_outward: false,
        measure_from: Default::default(),
        auto_thread_diameter: false,
        saved_drill_for: None,
        clearance: None,
        hardware: None,
        from_position: false,
        position_in_component: false,
        far: None,
    };
    let (work, threads) = marking_work(&mut doc, hole);
    assert_eq!(work.tapped_wall, 3, "Plate, Below and Grazing are read");
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].body, "Plate");
    assert!(threads[0].internal && (threads[0].radius - 2.5).abs() < 1e-6);
}

/// A hole leaves the sheets it cannot reach as they were, without drilling, checking or cutting
/// each one: in a design of many sheet parts that was most of a hole's time (#10226).
#[test]
fn a_hole_leaves_sheets_it_cannot_reach_as_they_were() {
    let mut doc = Document::new("far sheets");
    for i in 0..5 {
        flat_sheet(&mut doc, Vec2::new(200.0 * i as f64, 0.0), 150.0, 100.0);
    }
    block(&mut doc, "Plate", Vec3::new(0.0, -200.0, 0.0), [60.0, 60.0, 12.0]);
    let work = cut_work(&mut doc, hole(Vec3::new(30.0, -170.0, 12.0), Vec3::new(0.0, 0.0, -1.0), 6.0));
    let sheets = sheet_bodies(&work.model);
    assert_eq!(sheets.len(), 5);
    assert_eq!(work.cut, 1, "only the plate goes through a boolean");
    assert_eq!(work.kept, sheets, "every sheet is left as it was");
    assert!(volume(&work.model, "Plate") < 43_200.0 - 300.0, "and the plate is drilled");
}

/// A hole drilled into a sheet's rim still bores that sheet, beside sheets it cannot reach. The
/// sheet takes the drill as a bore of the panel it runs along and builds its body again (see
/// `surface_hole_cut`), so no body goes through a boolean: on main the flat sheet was cut and read
/// back, one boolean. The far sheets are left as they were.
#[test]
fn a_hole_into_a_rim_still_bores_its_sheet_beside_far_ones() {
    let mut doc = Document::new("rim");
    for i in 0..4 {
        flat_sheet(&mut doc, Vec2::new(200.0 * i as f64, 0.0), 60.0, 40.0);
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    // The sheet the drill runs along: the one at the origin, which holds the middle of its run, 30
    // along it and halfway through the 2.5 mm.
    let mid = Vec3::new(30.0, 20.0, 1.25);
    let holds = |m: &Model, name: &str| m.state().body(name).is_some_and(|b| matches!(b.body.classify_point(mid), Ok(kernel::PointClass::Inside)));
    let near = sheet_bodies(&model).into_iter().find(|b| holds(&model, b.as_str())).expect("the sheet at the origin");
    let whole = volume(&model, &near);
    // Into its rim at x = 60, along it (-x) through all, 1.5 across, halfway through its thickness.
    let d = 1.5;
    let work = cut_work(&mut doc, hole(Vec3::new(60.0, 20.0, 1.25), Vec3::new(-1.0, 0.0, 0.0), d));
    assert_eq!(work.cut, 0, "the sheet bores itself: no body goes through a boolean");
    let mut far: Vec<String> = sheet_bodies(&work.model).into_iter().filter(|b| *b != near).collect();
    let mut kept = work.kept.clone();
    far.sort();
    kept.sort();
    assert!(far.len() == 3 && kept == far, "the far sheets are left as they were: {kept:?} of {far:?}");
    let state = work.model.state();
    let sheet = state.surface_sheets.iter().find(|s| s.body == near).expect("the drilled sheet");
    assert!(sheet.bores.len() == 1 && (sheet.bores[0].radius - d / 2.0).abs() < 1e-12, "kept as a bore of the sheet: {:?}", sheet.bores);
    // It takes the bore's cylinder through the plate's 60: π (d/2)² 60 = 106.03 mm³ (to 2 %, as on
    // main).
    let removed = whole - volume(&work.model, &near);
    let bore = std::f64::consts::PI * (d / 2.0).det_powi(2) * 60.0;
    assert!((removed - bore).abs() < 0.02 * bore, "removed {removed} of {bore}");
}

/// A flange on a sheet made from surfaces lays the sheet's flat out once, however many flanges
/// the sheet already has: naming its pick (the model's name for the edge), finding the sheet and
/// the edge again by that name, and keying the panels it makes lay nothing out. Each of them laid
/// the whole sheet out again, five flats for every flange built (#6748).
#[test]
fn a_flange_lays_its_sheet_out_once() {
    let mut doc = Document::new("flanges");
    flat_sheet(&mut doc, Vec2::new(0.0, 0.0), 150.0, 100.0);
    let mut model = Model::new();
    model.evaluate(&doc);
    let flange = |p: Vec3| FeatureKind::SheetFlange {
        edges: vec![FlangeEdge::at(p)],
        height: "20 mm".into(),
        angle: "90 deg".into(),
        radius: None,
        position: "inside".into(),
        flip: false,
        body: None,
        corner_relief_shape: None,
        corner_relief: None,
        height_from: None,
        profile: None,
        bend_relief_shape: None,
        corners: Vec::new(),
        offset: None,
        start_setback: None,
        end_setback: None,
        start_extension: None,
        end_extension: None,
        k_factor: None,
        bend_allowance: None,
    };
    for p in [Vec3::new(75.0, 0.0, 2.5), Vec3::new(75.0, 100.0, 2.5), Vec3::new(0.0, 50.0, 2.5), Vec3::new(150.0, 50.0, 2.5)] {
        // The pick is named as the engine names it, on the model as it is.
        let mut names = Vec::new();
        let naming = counted(|| names = crate::sheet::sheet_edge_names(&model.state(), &[p])).flats;
        assert!(names.first().is_some_and(|n| n.contains('|')), "the model's name for the edge: {names:?}");
        let id = doc.add_feature(flange(p), None).unwrap();
        doc.feature_mut(id).unwrap().edge_names = names;
        let built = counted(|| model.evaluate(&doc)).flats;
        assert_eq!(model.result(id).unwrap().error, None, "the flange at {p:?} builds");
        assert_eq!((naming, built), (0, 1), "the flange at {p:?}: flats laid out naming its pick, and building it");
    }
}

/// `sheets` flat sheets of the default rule, 150 x 100 mm, each flanged on its four rims by one
/// flange feature and followed by `boxes` boxes apart from it: every feature after the first
/// sheet starts from a model that holds sheets. The flanges' picks are named on the model as it is.
fn flanged_sheets_and_boxes(sheets: usize, boxes: usize) -> (Document, Model) {
    let mut doc = Document::new("flanged sheets");
    let mut model = Model::new();
    for k in 0..sheets {
        let x = 300.0 * k as f64;
        flat_sheet(&mut doc, Vec2::new(x, 0.0), 150.0, 100.0);
        model.evaluate(&doc);
        let picks = [Vec3::new(x + 75.0, 0.0, 2.5), Vec3::new(x + 75.0, 100.0, 2.5), Vec3::new(x, 50.0, 2.5), Vec3::new(x + 150.0, 50.0, 2.5)];
        let names = crate::sheet::sheet_edge_names(&model.state(), &picks);
        let flange = FeatureKind::SheetFlange {
            edges: picks.iter().map(|p| FlangeEdge::at(*p)).collect(),
            height: "20 mm".into(),
            angle: "90 deg".into(),
            radius: None,
            position: "inside".into(),
            flip: false,
            body: None,
            corner_relief_shape: None,
            corner_relief: None,
            height_from: None,
            profile: None,
            bend_relief_shape: None,
            corners: Vec::new(),
            offset: None,
            start_setback: None,
            end_setback: None,
            start_extension: None,
            end_extension: None,
            k_factor: None,
            bend_allowance: None,
        };
        let id = doc.add_feature(flange, None).unwrap();
        doc.feature_mut(id).unwrap().edge_names = names;
        for b in 0..boxes {
            let block = FeatureKind::Box {
                corner: point_expr(Vec3::new(x + 15.0 * b as f64, 200.0, 0.0)),
                length: "10".into(),
                width: "10".into(),
                height: "4".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            };
            doc.add_feature(block, None).unwrap();
        }
    }
    model.evaluate(&doc);
    for r in &model.results {
        assert_eq!(r.error, None, "`{}` builds", r.name);
    }
    assert_eq!(model.state().surface_sheets.len(), sheets);
    (doc, model)
}

/// An evaluation whose features all come from the cache (an edit set back: undo, redo) digests
/// none of the models they start from again: each state's digest is worked out once, when a
/// feature first starts from it, and kept with the cache. The digest serialises every sheet of
/// the model, and every feature after the edit took it again on each evaluation.
#[test]
fn an_edit_set_back_digests_no_model_again() {
    let mut doc = Document::new("sheets set back");
    for k in 0..2 {
        let x = 300.0 * k as f64;
        flat_sheet(&mut doc, Vec2::new(x, 0.0), 150.0, 100.0);
        for b in 0..2 {
            let block = FeatureKind::Box {
                corner: point_expr(Vec3::new(x + 15.0 * b as f64, 200.0, 0.0)),
                length: "10".into(),
                width: "10".into(),
                height: "4".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            };
            doc.add_feature(block, None).unwrap();
        }
    }
    let mut model = Model::new();
    let built = state_digests_in(|| model.evaluate(&doc));
    assert!(built > 0, "each feature's key digests the model it starts from");
    // The first box after the first sheet, set to 5 and back: every feature after it comes
    // from the cache from then on.
    let first_box = 2;
    let mut again = Vec::new();
    for height in [5, 4, 5, 4] {
        set_box_height(&mut doc, first_box, height);
        again.push(state_digests_in(|| model.evaluate(&doc)));
        assert!(model.results.iter().all(|r| r.error.is_none()), "the design builds at {height}");
    }
    assert_eq!(model.last_recomputed, 0, "every feature comes from the cache");
    assert_eq!(again.last(), Some(&0), "models digested by each evaluation after the build ({built}): {again:?}");
    let mut fresh = Model::new();
    fresh.evaluate(&doc);
    assert_eq!(model.state().digest(), fresh.state().digest(), "the same model as an evaluation from scratch");
}

/// Sets the height of feature `index`, a box, to `height`.
fn set_box_height(doc: &mut Document, index: usize, height: usize) {
    let FeatureKind::Box { height: h, .. } = &mut doc.features[index].kind else { panic!("feature {index} is not a box") };
    *h = height.to_string().into();
}

/// What an evaluation of a design holding sheet metal costs when every feature after an edit
/// comes from the cache (the edit set back: undo, redo): each feature's cache key digests the
/// model it starts from, every sheet serialised, before the cache is searched. The edit is the
/// first box after the last sheet but one: both versions of the features after it fit in the
/// cache, which holds 64 MB of models (each holds a copy of the sheets).
/// `cargo test -p solidcraft-doc --lib -- cost_tests::sheet_state_digest_cost --ignored --nocapture`
#[test]
#[ignore]
fn sheet_state_digest_cost() {
    let (sheets, boxes) = (40, 7);
    let (mut doc, mut model) = flanged_sheets_and_boxes(sheets, boxes);
    let features = model.results.len();
    let edited = (sheets - 2) * (3 + boxes) + 3;
    // The models the features from the edit on start from: what a pass from the cache digests.
    let before: Vec<Arc<ModelState>> = model.results[edited - 1..features - 1].iter().map(|r| r.state.clone()).collect();
    let json_bytes: usize = before.iter().map(|st| serde_json::to_string(&st.surface_sheets).unwrap().len()).sum();
    let t = std::time::Instant::now();
    for st in &before {
        std::hint::black_box(st.digest());
    }
    let digests_ms = t.elapsed().as_secs_f64() * 1e3;
    drop(before);
    // 5 high: every feature after it is built again.
    set_box_height(&mut doc, edited, 5);
    model.evaluate(&doc);
    let mut cached_pass_ms = f64::MAX;
    let mut restored = 0;
    for run in 0..6 {
        set_box_height(&mut doc, edited, if run % 2 == 0 { 4 } else { 5 });
        let t = std::time::Instant::now();
        model.evaluate(&doc);
        cached_pass_ms = cached_pass_ms.min(t.elapsed().as_secs_f64() * 1e3);
        assert_eq!(model.last_recomputed, 0, "every feature after the edit comes from the cache");
        restored = model.last_restored;
    }
    println!(
        "SHEET_STATE_DIGEST sheets={sheets} features={features} restored={restored} pass_sheet_json_bytes={json_bytes} pass_digests_ms={digests_ms:.1} cached_pass_ms={cached_pass_ms:.1}"
    );
}

/// A 1.5 mm disc of 50 mm radius with a 3.5 mm through hole at `radius` on X, patterned `count`
/// times around Z (#9007). The pattern's id.
fn disc_with_hole_pattern(doc: &mut Document, radius: f64, count: usize) -> u64 {
    let disc = FeatureKind::Cylinder {
        base: point_expr(Vec3::ZERO),
        axis: crate::dir_expr(Vec3::Z),
        radius: "50".into(),
        height: "1.5".into(),
        operation: Operation::NewBody,
        references: Vec::new(),
    };
    doc.add_feature(disc, Some("Disc")).unwrap();
    let hole: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "hole", "position": [radius, 0, 1.5], "direction": [0, 0, -1], "diameter": "3.5",
    }))
    .unwrap();
    let hole = doc.add_feature(hole, Some("Hole")).unwrap();
    hole_pattern(doc, hole, count)
}

fn hole_pattern(doc: &mut Document, hole: u64, count: usize) -> u64 {
    let pattern: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "pattern", "features": [hole],
        "pattern": {"type": "circular", "origin": [0, 0, 0], "axis": [0, 0, 1], "count": count.to_string(), "angle": "360 deg"},
    }))
    .unwrap();
    doc.add_feature(pattern, None).unwrap()
}

fn disc_volume(model: &Model) -> f64 {
    let st = model.state();
    assert_eq!(st.bodies.len(), 1);
    kernel::measure(&st.bodies[0].body).unwrap().volume
}

#[test]
fn a_circular_pattern_of_a_through_hole_cuts_its_copies_at_once() {
    // The copies' tools run twice the disc's size along Z, so the kernel's box test, which
    // grows each box by a share of the tool's size, finds them meeting (#9007); they are still
    // 4.3 mm apart, centre to centre, and are cut in one go. No copy is intersected with the
    // disc to see whether it takes material: each passes through the disc's material.
    let mut doc = Document::new("sieve");
    let pattern = disc_with_hole_pattern(&mut doc, 20.0, 29);
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
    assert_eq!((work.cut_tools, work.miss_intersects), (1, 0), "{work:?}");
    let hole = std::f64::consts::PI * 1.75 * 1.75 * 1.5;
    let disc = std::f64::consts::PI * 2500.0 * 1.5;
    let v = disc_volume(&model);
    assert!((v - (disc - 29.0 * hole)).abs() < 1e-3 * hole, "{v}");
    // The same copies again, landing in the holes cut already: they are intersected together, in
    // one boolean, and each still counts as a copy that removes no material.
    let hole_id = doc.features.iter().find(|f| f.name == "Hole").unwrap().id;
    hole_pattern(&mut doc, hole_id, 29);
    let work = counted(|| model.evaluate(&doc));
    let again = model.results.last().unwrap();
    assert!(again.error.is_none(), "{again:?}");
    // (The kernel may add a note on a retry of a boolean on faces that lie on each other.)
    assert!(again.warning.as_deref().is_some_and(|w| w.starts_with("28 of 28 cut copies remove no material")), "{again:?}");
    assert_eq!(work.miss_intersects, 1, "{work:?}");
    assert!((disc_volume(&model) - v).abs() < 1e-3 * hole);
    assert!(model.results.iter().any(|r| r.id == pattern && r.warning.is_none()));
}

/// The copies of a pattern that remove no material are tested against the target in one boolean,
/// not one a copy (#18396): a body with many faces makes every boolean cost seconds, and a
/// design of many patterns pays that a copy at a time.
#[test]
fn the_copies_that_remove_no_material_are_tested_in_one_boolean() {
    // The same copies again, landing in the holes cut already: they remove no material, and
    // the kernel is asked about all of them at once. The count of the copies that remove no
    // material does not change: all 28 still count.
    let mut doc = Document::new("cut nothing");
    disc_with_hole_pattern(&mut doc, 20.0, 29);
    let mut model = Model::new();
    counted(|| model.evaluate(&doc));
    let hole_id = doc.features.iter().find(|f| f.name == "Hole").unwrap().id;
    hole_pattern(&mut doc, hole_id, 29);
    let work = counted(|| model.evaluate(&doc));
    let again = model.results.last().unwrap();
    assert!(again.error.is_none(), "{again:?}");
    assert!(again.warning.as_deref().is_some_and(|w| w.starts_with("28 of 28 cut copies remove no material")), "{again:?}");
    assert_eq!(work.miss_intersects, 1, "{work:?}");
}

#[test]
fn skipped_pattern_copies_do_not_count_as_cuts_that_remove_no_material() {
    for omitted in [vec![2, 4], vec![1, 2, 3, 4, 5], Vec::new()] {
        let mut doc = Document::new("skipped repeated holes");
        disc_with_hole_pattern(&mut doc, 20.0, 6);
        let mut model = Model::new();
        model.evaluate(&doc);
        let before = disc_volume(&model);
        let hole = doc.features.iter().find(|f| f.name == "Hole").unwrap().id;
        let again = hole_pattern(&mut doc, hole, 6);
        let FeatureKind::Pattern { pattern: PatternKind::Circular { skip_members, .. }, .. } = &mut doc.feature_mut(again).unwrap().kind else {
            panic!("a circular pattern");
        };
        *skip_members = omitted
            .iter()
            .map(|&copy| {
                PatternMember(
                    PatternAddress::Steps(vec![PatternStep(FeatureId::DANGLING, copy, 0)]),
                    FeatureId(hole),
                    PatternMemberKey::Stable(PatternMemberIdentity::Single),
                )
            })
            .collect();

        let work = counted(|| model.evaluate(&doc));
        let result = model.result(again).unwrap();
        assert!(result.error.is_none(), "{omitted:?}: {result:?}");
        let retained = 5 - omitted.len();
        if retained == 0 {
            assert!(result.warning.is_none(), "{result:?}");
        } else {
            let want = format!("{retained} of {retained} cut copies remove no material");
            assert!(result.warning.as_deref().is_some_and(|w| w.starts_with(&want)), "{omitted:?}: {result:?}");
        }
        // The spaced copies' cut history certifies the misses without a separate intersection.
        assert_eq!(work.miss_intersects, 0, "{omitted:?}: {work:?}");
        assert!((disc_volume(&model) - before).abs() < 1e-6, "repeated cuts leave the plate unchanged");
    }
}

#[test]
fn copies_of_a_hole_that_come_close_are_cut_one_by_one() {
    // At 8.5 mm radius, 16 copies of a 3.5 mm hole overlap their neighbours: they are not apart,
    // and each is cut on its own, as before.
    let mut doc = Document::new("crowded");
    disc_with_hole_pattern(&mut doc, 8.5, 16);
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
    assert_eq!((work.cut_tools, work.miss_intersects), (15, 0), "{work:?}");
    // At 9 mm they come within 0.012 mm of each other without touching: their exact shapes are
    // apart, so they are cut in one go, and all 16 holes are cut.
    let mut doc = Document::new("close");
    disc_with_hole_pattern(&mut doc, 9.0, 16);
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
    assert_eq!((work.cut_tools, work.miss_intersects), (1, 0), "{work:?}");
    let hole = std::f64::consts::PI * 1.75 * 1.75 * 1.5;
    let disc = std::f64::consts::PI * 2500.0 * 1.5;
    let v = disc_volume(&model);
    assert!((v - (disc - 16.0 * hole)).abs() < 1e-3 * hole, "{v}");
}

#[test]
fn many_copies_cut_in_groups_leave_what_one_cut_leaves() {
    // 48 holes on a 40 mm circle, 5.2 mm apart: the 47 copies are more than one joined tool
    // takes, so they are cut as two (#8765). The disc comes out as cutting all of them in one go
    // leaves it: the same volume, the same faces, named the same.
    let disc = |limit: usize| {
        super::JOINED_TOOLS_LIMIT.with(|l| l.set(limit));
        let mut doc = Document::new("perforated");
        disc_with_hole_pattern(&mut doc, 40.0, 48);
        let mut model = Model::new();
        let work = counted(|| model.evaluate(&doc));
        super::JOINED_TOOLS_LIMIT.with(|l| l.set(super::MAX_JOINED_TOOLS));
        assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
        let st = model.state();
        assert_eq!(st.bodies.len(), 1);
        let mut names = crate::naming::face_names(&st.bodies[0]).to_vec();
        names.sort();
        (disc_volume(&model), st.bodies[0].body.face_count(), names, work.cut_tools)
    };
    let (volume, faces, names, tools) = disc(super::MAX_JOINED_TOOLS);
    let (one_volume, one_faces, one_names, one_tools) = disc(usize::MAX);
    assert_eq!((tools, one_tools), (2, 1));
    let hole = std::f64::consts::PI * 1.75 * 1.75 * 1.5;
    assert!((volume - one_volume).abs() < 1e-6 * hole, "{volume} vs {one_volume}");
    assert!((one_volume - (std::f64::consts::PI * 2500.0 * 1.5 - 48.0 * hole)).abs() < 1e-3 * hole, "{one_volume}");
    assert_eq!(faces, one_faces);
    assert_eq!(names, one_names);
}

/// A 60 x 60 x 3 plate cut through by one sketch of `n` x `n` separate 2 mm squares, 4 mm apart,
/// with at most `shells` shells in one joined tool: the plate's volume, its face count and the
/// extrude's error.
fn plate_cut_by_squares(n: usize, shells: usize) -> (f64, usize, Option<String>) {
    super::JOINED_SHELLS_LIMIT.with(|l| l.set(shells));
    let mut doc = Document::new("squares");
    let kind = FeatureKind::Box {
        corner: point_expr(Vec3::ZERO),
        length: "60".into(),
        width: "60".into(),
        height: "3".into(),
        operation: Operation::NewBody,
        centred: false,
        turn: None,
    };
    doc.add_feature(kind, Some("Plate")).unwrap();
    let mut sk = Sketch::new();
    for (i, j) in (0..n).flat_map(|i| (0..n).map(move |j| (i, j))) {
        let (x, y) = (2.0 + 4.0 * i as f64, 2.0 + 4.0 * j as f64);
        let p = [(x, y), (x + 2.0, y), (x + 2.0, y + 2.0), (x, y + 2.0)].map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap());
        for k in 0..4 {
            sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
        }
    }
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    let kind = FeatureKind::Extrude {
        thin: None,
        sketch: SketchId(sketch),
        profiles: ProfileSel::All,
        extent: serde_json::from_value(serde_json::json!({"distance": "3"})).unwrap(),
        operation: Operation::Cut,
        targets: vec![],
        target_features: Vec::new(),
    };
    doc.add_feature(kind, Some("Squares")).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    super::JOINED_SHELLS_LIMIT.with(|l| l.set(super::MAX_JOINED_SHELLS));
    let error = model.results.iter().find_map(|r| r.error.clone());
    let st = model.state();
    let faces = st.bodies.first().map_or(0, |b| b.body.face_count());
    (disc_volume(&model), faces, error)
}

#[test]
fn profiles_apart_past_one_tools_shells_cut_in_groups() {
    // 25 squares apart, joined into tools of at most 8 shells: four tools, each cut in turn, as
    // more than 1024 squares are cut with the kernel's own limit (#20398: 1369 squares ended in
    // "pieces: portable B-rep: shell count"). The plate comes out as one cut of all of them
    // leaves it.
    let (volume, faces, error) = plate_cut_by_squares(5, 8);
    let (one_volume, one_faces, one_error) = plate_cut_by_squares(5, usize::MAX);
    assert_eq!((error, one_error), (None, None));
    let plate = 60.0 * 60.0 * 3.0 - 25.0 * 4.0 * 3.0;
    assert!((volume - plate).abs() < 1e-6 * plate && (one_volume - plate).abs() < 1e-6 * plate, "{volume} {one_volume} vs {plate}");
    assert_eq!((faces, one_faces), (6 + 25 * 4, 6 + 25 * 4));
}

#[test]
fn more_profiles_apart_than_one_tool_holds_join_into_several_tools() {
    // 1100 boxes apart, each one shell: more than one tool of profiles apart holds, so they come
    // out as two tools, each of at most that many shells, together all the boxes' faces.
    let tools: Vec<crate::lineage::Traced> = (0..1100)
        .map(|i| {
            let (x, y) = (3.0 * (i % 40) as f64, 3.0 * (i / 40) as f64);
            crate::lineage::Traced::unnamed(kernel::box_solid(Vec3::new(x, y, 0.0), Vec3::new(x + 1.0, y + 1.0, 1.0)).unwrap())
        })
        .collect();
    let bodies: Vec<kernel::Body> = tools.iter().map(|t| t.body.clone()).collect();
    // The kernel builds a body of all 1,100 apart shells: the cap of 1,024 shells holds a record
    // that comes from outside the kernel, not one the kernel builds itself (#23997).
    let one = kernel::join_apart(&bodies).map(|joined| joined.map(|b| b.try_record().unwrap().shells.len()));
    assert_eq!(one, Ok(Some(1100)));
    let joined = super::join_apart_tools(tools).unwrap();
    let shells: Vec<usize> = joined.iter().map(|t| t.body.try_record().unwrap().shells.len()).collect();
    assert_eq!(shells, vec![550, 550]);
    assert_eq!(joined.iter().map(|t| t.body.face_count()).sum::<usize>(), 6 * 1100);
}

/// A ring (25 mm outside, 16 mm bore, 55 mm high) with a blind groove, 8 mm wide and 30 mm deep,
/// cut into its bore from below, in a circular pattern of ten about Z: their boxes, grown as the
/// kernel grows them, meet, their exact shapes are 1.9 mm apart. The ring's faces counted as its
/// surfaces are, and the work.
fn grooved_ring_faces() -> (usize, Counts) {
    let mut doc = Document::new("grooves");
    let cylinder = |base: Vec3, radius: &str, height: &str, operation: Operation| FeatureKind::Cylinder {
        base: point_expr(base),
        axis: crate::dir_expr(Vec3::Z),
        radius: radius.into(),
        height: height.into(),
        operation,
        references: Vec::new(),
    };
    doc.add_feature(cylinder(Vec3::ZERO, "25", "55", Operation::NewBody), Some("Ring")).unwrap();
    doc.add_feature(cylinder(Vec3::new(0.0, 0.0, -1.0), "16", "57", Operation::Cut), Some("Bore")).unwrap();
    let groove = doc.add_feature(cylinder(Vec3::new(16.0, 0.0, -1.0), "4", "31", Operation::Cut), Some("Groove")).unwrap();
    hole_pattern(&mut doc, groove, 10);
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
    let st = model.state();
    assert_eq!(st.bodies.len(), 1);
    (kernel::measure(&st.bodies[0].body).unwrap().merged.faces, work)
}

#[test]
fn copies_that_notch_the_same_round_face_cut_at_once_leave_the_faces_of_one_by_one() {
    // The ten grooves notch the same round bore. Cut all in one go, they leave it in as many
    // faces as cutting them one after another does (#9007).
    let (patterned, work) = grooved_ring_faces();
    let cut = |a: kernel::Body, b: &kernel::Body| kernel::boolean(&a, b, kernel::BoolOp::Cut).unwrap().unwrap();
    let ring =
        cut(kernel::cylinder(Vec3::ZERO, Vec3::Z, 25.0, 55.0).unwrap(), &kernel::cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 16.0, 57.0).unwrap());
    let groove = kernel::cylinder(Vec3::new(16.0, 0.0, -1.0), Vec3::Z, 4.0, 31.0).unwrap();
    let one_by_one = (0..10).fold(ring, |ring, k| {
        let copy = kernel::transform(&groove, Vec3::ZERO, Vec3::ZERO, Vec3::Z, (36.0 * k as f64).to_radians()).unwrap();
        cut(ring, &copy)
    });
    assert_eq!(patterned, kernel::measure(&one_by_one).unwrap().merged.faces);
    assert_eq!(work.cut_tools, 1, "{work:?}");
}

/// A shaft (10 mm radius, 40 mm high) with a helical groove cut into its wall, and the groove
/// in a circular pattern of `count` about Z: the shaft's volume and the work the pattern cost.
fn shaft_with_coil_pattern(doc: &mut Document, count: Option<usize>) -> (f64, Counts) {
    let shaft = FeatureKind::Cylinder {
        base: point_expr(Vec3::ZERO),
        axis: crate::dir_expr(Vec3::Z),
        radius: "10".into(),
        height: "40".into(),
        operation: Operation::NewBody,
        references: Vec::new(),
    };
    doc.add_feature(shaft, Some("Shaft")).unwrap();
    // A groove that climbs 120 mm a turn around the shaft's wall: over the shaft's height it
    // runs a third of a turn, and the copies of it round the shaft are a twelfth of a turn
    // apart.
    let groove: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "coil", "base": [0, 0, 0], "axis": [0, 0, 1], "diameter": "20", "pitch": "120",
        "turns": "1", "section_size": "0.5", "section": "circular", "operation": "cut",
    }))
    .unwrap();
    let groove = doc.add_feature(groove, Some("Groove")).unwrap();
    if let Some(count) = count {
        let pattern: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "pattern", "features": [groove],
            "pattern": {"type": "circular", "origin": [0, 0, 0], "axis": [0, 0, 1], "count": count.to_string(), "angle": "360 deg"},
        }))
        .unwrap();
        doc.add_feature(pattern, Some("Grooves")).unwrap();
    }
    let mut model = Model::new();
    let work = counted(|| model.evaluate(doc));
    assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
    (disc_volume(&model), work)
}

/// A circular pattern of a coil cut (#17632): the copies of a helical groove are told apart
/// with one union of all of them, not with a union for every pair of them, and they are cut in
/// one go.
#[test]
fn a_circular_pattern_of_a_coil_cut_cuts_its_copies_at_once() {
    // The groove wraps round the shaft, so every copy's box is the whole cylinder and the
    // copies' boxes meet: their exact shapes decide whether they are apart. Telling the
    // forty-nine copies of a pattern of fifty apart took a union for each of their 1176 pairs,
    // and minutes on the design of #17632. The copies are cut in two groups, and each group is
    // told apart with one union.
    let mut doc = Document::new("grooved shaft");
    let (volume, work) = shaft_with_coil_pattern(&mut doc, Some(50));
    assert_eq!((work.cut_tools, work.apart_unions), (2, 2), "{work:?}");
    // The shaft less fifty grooves: fifty times what one groove takes away.
    let mut doc = Document::new("one groove");
    let (one, _) = shaft_with_coil_pattern(&mut doc, None);
    let shaft = std::f64::consts::PI * 100.0 * 40.0;
    let taken = shaft - volume;
    assert!((taken - 50.0 * (shaft - one)).abs() < 0.02 * taken, "{taken} against {}", 50.0 * (shaft - one));
}

/// A 100 x 100 x 2 plate with a 3 mm hole at (5, 5) drilled from its top, in a 10 x 9 grid on a
/// 10 mm pitch: the plate's volume, the holes' and the work.
fn plate_with_hole_grid(hole: serde_json::Value) -> (f64, f64, Counts) {
    let mut doc = Document::new("perforated");
    let plate: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "box", "corner": [0, 0, 0], "length": "100", "width": "100", "height": "2",
    }))
    .unwrap();
    doc.add_feature(plate, Some("Plate")).unwrap();
    let mut spec = serde_json::json!({"type": "hole", "position": [5, 5, 2], "direction": [0, 0, -1], "diameter": "3"});
    if let (Some(spec), Some(extra)) = (spec.as_object_mut(), hole.as_object()) {
        spec.extend(extra.clone());
    }
    let hole = doc.add_feature(serde_json::from_value(spec).unwrap(), Some("Hole")).unwrap();
    let pattern: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "pattern", "features": [hole],
        "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": "10", "spacing1": "10", "dir2": [0, 1, 0], "count2": "9", "spacing2": "10"},
    }))
    .unwrap();
    doc.add_feature(pattern, Some("Grid")).unwrap();
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
    (disc_volume(&model), std::f64::consts::PI * 1.5 * 1.5 * 2.0, work)
}

/// A hole as deep as its plate, after `others` boxes 300 mm and more away and, with `under`, a
/// slab touching the plate's bottom face: the plate's and slab's volumes and the work.
fn plate_hole_among_bodies(others: usize, under: bool) -> (f64, Option<f64>, Counts) {
    let mut doc = Document::new("bodies");
    let solid = |corner: [f64; 3], length: f64, height: f64| -> FeatureKind {
        serde_json::from_value(serde_json::json!({
            "type": "box", "corner": corner, "length": length.to_string(), "width": length.to_string(), "height": height.to_string(),
        }))
        .unwrap()
    };
    for i in 0..others {
        doc.add_feature(solid([300.0 + 30.0 * i as f64, 0.0, 0.0], 20.0, 20.0), Some(&format!("Far{i}"))).unwrap();
    }
    if under {
        doc.add_feature(solid([0.0, 0.0, -5.0], 100.0, 5.0), Some("Under")).unwrap();
    }
    doc.add_feature(solid([0.0, 0.0, 0.0], 100.0, 2.0), Some("Plate")).unwrap();
    let hole: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "hole", "position": [50, 50, 2], "direction": [0, 0, -1], "diameter": "3", "depth": "2",
    }))
    .unwrap();
    doc.add_feature(hole, Some("Hole")).unwrap();
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
    let st = model.state();
    // The plate is the body from z = 0 to 2 at the origin, the slab the one below it.
    let volume = |top: f64| {
        st.bodies
            .iter()
            .find(|b| b.body.exact_bounds().is_ok_and(|bb| bb.min.x.abs() < 1e-6 && (bb.max.z - top).abs() < 1e-6))
            .map(|b| kernel::measure(&b.body).unwrap().volume)
    };
    (volume(2.0).unwrap(), volume(0.0), work)
}

/// A hole with a depth looks for material and air either side of its bottom, to know whether it
/// comes out there (#17873), in the bodies whose boxes hold those points only (#19946). It
/// classified both points in every body of the design: 2 x 21 classifications with 20 boxes far
/// away, which in a design of hundreds of imported parts cost minutes for each evaluation of its
/// holes. A body touching the plate where the hole ends is still asked.
#[test]
fn a_hole_classifies_its_bottom_in_the_bodies_there_only() {
    let through = 20_000.0 - std::f64::consts::PI * 1.5 * 1.5 * 2.0;
    for others in [0, 20] {
        let (plate, under, work) = plate_hole_among_bodies(others, false);
        assert!((plate - through).abs() < 1e-6 * through, "{others} boxes: {plate}");
        assert_eq!(under, None);
        assert_eq!(work.hole_points, 2, "{others} boxes: {work:?}");
    }
    let (plate, under, work) = plate_hole_among_bodies(20, true);
    assert!((plate - through).abs() < 1e-6 * through, "{plate}");
    assert!((under.unwrap() - 50_000.0).abs() < 1e-6 * 50_000.0, "the slab is not drilled: {under:?}");
    assert_eq!(work.hole_points, 4, "{work:?}");
}

#[test]
fn targeted_holes_and_their_copies_classify_only_the_plate() {
    let mut doc = Document::new("plate and reference");
    let reference = MeshData {
        name: "Reference".into(),
        // A tetrahedron whose box contains both holes. At the plate's bottom (z = 0)
        // the mesh ends at x + y = 45, and the plate starts at x + y = 48.
        positions: [0., 0., -5., 60., 0., -5., 0., 60., -5., 0., 0., 15.].into(),
        triangles: [0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3].into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    doc.add_feature(FeatureKind::MeshImport { file: "reference.stl".into(), meshes: vec![reference] }, Some("Reference")).unwrap();
    let plate = doc
        .add_feature(
            serde_json::from_value(serde_json::json!({"type": "box", "corner": [24, 24, 0], "length": "10", "width": "10", "height": "10"})).unwrap(),
            Some("Plate"),
        )
        .unwrap();
    doc.feature_mut(plate).unwrap().body_names = vec!["Plate".into()];
    let hole = doc
        .add_feature(
            serde_json::from_value(serde_json::json!({
                "type": "hole", "position": [27, 27, 10], "direction": [0, 0, -1], "diameter": "3", "depth": "5",
            }))
            .unwrap(),
            Some("Hole"),
        )
        .unwrap();
    doc.feature_mut(hole).unwrap().participants = vec!["Plate".into()];
    doc.add_feature(
        serde_json::from_value(serde_json::json!({
            "type": "pattern", "features": [hole],
            "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": "2", "spacing1": "4"},
        }))
        .unwrap(),
        Some("Copy"),
    )
    .unwrap();

    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
    // Two samples either side of the depth of each of the two holes.
    assert_eq!(work.hole_points, 4, "{work:?}");
    let volume = kernel::measure(&model.state().body("Plate").unwrap().body).unwrap().volume;
    let expected = 1000.0 - 2.0 * std::f64::consts::PI * 1.5 * 1.5 * 5.0;
    assert!((volume - expected).abs() < 1e-6 * expected, "{volume} against {expected}");
}

/// A pattern of a hole builds its tools once when every copy is drilled the same way, and for
/// each copy when the tools look at the material there (#7942).
#[test]
fn copies_of_a_plain_hole_move_its_tools_and_a_drill_point_drills_each() {
    // A plain hole's tools are the same at every copy, moved: they are built for the hole and
    // for the pattern's first copy, and the 90 holes are all cut (#7942).
    let (v, hole, work) = plate_with_hole_grid(serde_json::json!({}));
    assert!((v - (20_000.0 - 90.0 * hole)).abs() < 1e-6 * hole, "{v}");
    assert_eq!(work.hole_tools, 2, "{work:?}");
    // A counterbore's are too.
    let cb = serde_json::json!({"hole": {"type": "counterbore", "cb_diameter": "5", "cb_depth": "1"}});
    let (v, hole, work) = plate_with_hole_grid(cb);
    let pocket = std::f64::consts::PI * (2.5 * 2.5 - 1.5 * 1.5) * 1.0;
    assert!((v - (20_000.0 - 90.0 * (hole + pocket))).abs() < 1e-6 * hole, "{v}");
    assert_eq!(work.hole_tools, 2, "{work:?}");
    // A blind hole with a drill point looks at the material at each copy, so each copy is
    // drilled on its own, as before.
    let drilled = serde_json::json!({"depth": "1", "hole": {"type": "drilled", "tip_angle": "118 deg"}});
    let (_, _, work) = plate_with_hole_grid(drilled);
    assert_eq!(work.hole_tools, 90, "{work:?}");
}

/// A 200 x 100 x 1 plate with a 2 mm through hole at (4, 4) in a `count1` x `count2` grid on a
/// 6 mm pitch: the plate's volume, the holes' and the work.
fn plate_with_hole_pattern(count1: usize, count2: usize) -> (f64, f64, Counts) {
    let mut doc = Document::new("vents");
    let plate: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "box", "corner": [0, 0, 0], "length": "200", "width": "100", "height": "1",
    }))
    .unwrap();
    doc.add_feature(plate, Some("Plate")).unwrap();
    let hole: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "hole", "position": [4, 4, 1], "direction": [0, 0, -1], "diameter": "2",
    }))
    .unwrap();
    let hole = doc.add_feature(hole, Some("Hole")).unwrap();
    let pattern: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "pattern", "features": [hole],
        "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": count1.to_string(), "spacing1": "6",
            "dir2": [0, 1, 0], "count2": count2.to_string(), "spacing2": "6"},
    }))
    .unwrap();
    doc.add_feature(pattern, Some("Vents")).unwrap();
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
    (disc_volume(&model), std::f64::consts::PI, work)
}

/// 512 identical through holes from a feature pattern of one hole (#261): each copy was cut into
/// an ever more complex plate, so 128 took 30 s and 512 did not finish in 150 s. The copies are
/// apart, so they are joined into tools of at most [`super::MAX_JOINED_TOOLS`] pieces and the
/// plate is cut once for each tool: the 127 copies of a 16 x 8 grid in 4 cuts and the 511 of a
/// 32 x 16 grid in 16, four times the cuts for four times the copies (a cut for each copy would
/// be 127 and 511). Counted, not timed (#14587): each of those cuts still works on the whole
/// plate, so their time grows with the holes cut before them, and a load on the machine moves
/// the ratio of two times past any limit that still tells a cut a copy from a cut a tool.
#[test]
fn a_pattern_of_512_holes_cuts_the_plate_once_for_each_joined_tool() {
    for (count1, count2, cuts) in [(16, 8, 4), (32, 16, 16)] {
        let (v, hole, work) = plate_with_hole_pattern(count1, count2);
        let n = (count1 * count2) as f64;
        assert!((v - (20_000.0 - n * hole)).abs() < 1e-6 * n * hole, "{n} holes: {v}");
        assert_eq!((work.cut_tools, work.miss_intersects), (cuts, 0), "{n} holes: {work:?}");
    }
}

/// A copy of a hole with material just above its spot, which is cut out of its tools there, has
/// its own tools built: the moved tools of a copy in the clear would cut that material (#7942).
#[test]
fn a_hole_copy_under_material_builds_its_own_tools() {
    let mut doc = Document::new("perforated under a block");
    for (corner, length, height) in [([0.0, 0.0, 0.0], "100", "2"), ([0.0, 0.0, 2.1], "20", "1")] {
        let block: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "box", "corner": corner, "length": length, "width": length, "height": height,
        }))
        .unwrap();
        doc.add_feature(block, None).unwrap();
    }
    let spec = serde_json::json!({"type": "hole", "position": [5, 5, 2], "direction": [0, 0, -1], "diameter": "3"});
    let hole = doc.add_feature(serde_json::from_value(spec).unwrap(), Some("Hole")).unwrap();
    let pattern: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "pattern", "features": [hole],
        "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": "10", "spacing1": "10", "dir2": [0, 1, 0], "count2": "9", "spacing2": "10"},
    }))
    .unwrap();
    doc.add_feature(pattern, Some("Grid")).unwrap();
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
    let mut volumes: Vec<f64> = model.state().bodies.iter().map(|b| kernel::measure(&b.body).unwrap().volume).collect();
    volumes.sort_by(f64::total_cmp);
    let hole = std::f64::consts::PI * 1.5 * 1.5 * 2.0;
    // The block 0.1 mm over the four holes under it is left whole, and the plate has all 90.
    assert_eq!(volumes.len(), 2, "{volumes:?}");
    assert!((volumes[0] - 400.0).abs() < 1e-6, "{volumes:?}");
    assert!((volumes[1] - (20_000.0 - 90.0 * hole)).abs() < 1e-6 * hole, "{volumes:?}");
    // Each block piece already lies in the full-width run-on of the first tool.
    assert_eq!(work.run_on_probes, 0, "{work:?}");
    // The three copies under the block build theirs, and so does a copy in the clear after one.
    assert!(work.hole_tools > 4 && work.hole_tools < 90, "{work:?}");
}

/// A pattern of a pattern is held to the copies one pattern makes, counted before they are made
/// (#7942).
#[test]
fn a_pattern_of_a_pattern_is_refused_past_the_copies_one_pattern_makes() {
    // Four holes in a row, patterned 5000 times: 14997 copies, more than one pattern makes. The
    // two counts are multiplied before any copy is placed, so a pattern of two large patterns
    // is refused without placing them all (#7942).
    let mut doc = Document::new("nested");
    let plate: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "box", "corner": [0, 0, 0], "length": "20", "width": "10", "height": "2",
    }))
    .unwrap();
    doc.add_feature(plate, Some("Plate")).unwrap();
    let hole: FeatureKind =
        serde_json::from_value(serde_json::json!({"type": "hole", "position": [5, 5, 2], "direction": [0, 0, -1], "diameter": "1"})).unwrap();
    let hole = doc.add_feature(hole, Some("Hole")).unwrap();
    let row = |features: u64, count: &str, spacing: &str| -> FeatureKind {
        serde_json::from_value(serde_json::json!({
            "type": "pattern", "features": [features],
            "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": count, "spacing1": spacing},
        }))
        .unwrap()
    };
    let inner = doc.add_feature(row(hole, "4", "2"), Some("Inner")).unwrap();
    let outer = doc.add_feature(row(inner, "5000", "0.001"), Some("Outer")).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().find(|r| r.id == inner).is_some_and(|r| r.error.is_none()), "{:?}", model.results);
    let error = model.results.iter().find(|r| r.id == outer).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("too many pattern instances"), "{error}");
}

#[test]
fn tools_are_apart_only_when_they_neither_meet_nor_nest() {
    let rod = |x: f64, y: f64, r: f64| kernel::cylinder(Vec3::new(x, y, -100.0), Vec3::Z, r, 200.0).unwrap();
    // Long rods whose boxes, grown as the kernel grows them, meet: 0.5 mm apart.
    assert!(super::tools_clearly_apart(&[rod(0.0, 0.0, 1.0), rod(2.5, 0.0, 1.0)]));
    // Touching, crossing and nested rods are not apart.
    assert!(!super::tools_clearly_apart(&[rod(0.0, 0.0, 1.0), rod(2.0, 0.0, 1.0)]));
    assert!(!super::tools_clearly_apart(&[rod(0.0, 0.0, 1.0), rod(1.5, 0.0, 1.0)]));
    assert!(!super::tools_clearly_apart(&[rod(0.0, 0.0, 3.0), rod(0.5, 0.0, 1.0)]));
    let tube = kernel::boolean(&rod(0.0, 0.0, 5.0), &rod(0.0, 0.0, 4.0), kernel::BoolOp::Cut).unwrap().unwrap();
    assert!(!super::tools_clearly_apart(&[tube.clone(), rod(0.0, 0.0, 4.5)]));
    // A rod in the tube's bore, clear of its wall, is apart from it.
    assert!(super::tools_clearly_apart(&[tube, rod(0.0, 0.0, 3.0)]));
}

fn imported_meshes() -> Document {
    let mut doc = Document::new("reference meshes");
    let comp = doc.add_component(Some("Part"), 0).unwrap();
    let meshes = (0..2)
        .map(|i| MeshData {
            name: format!("Mesh{i}"),
            positions: [0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 4.0].into(),
            triangles: [0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3].into(),
            color: Some([0.2, 0.4, 0.6]),
            corner_normals: Default::default(),
            fan_diagonals: Default::default(),
        })
        .collect();
    let id = doc.add_feature(FeatureKind::MeshImport { file: "tetrahedra.stl".into(), meshes }, Some("Meshes")).unwrap();
    doc.feature_mut(id).unwrap().component = comp;
    doc
}

fn meshes_mut(doc: &mut Document) -> &mut Vec<MeshData> {
    let FeatureKind::MeshImport { meshes, .. } = &mut doc.features[0].kind else { panic!("mesh fixture") };
    meshes
}

fn same_as_fresh(doc: &Document, model: &Model) {
    let mut fresh = Model::new();
    fresh.no_cache = true;
    fresh.evaluate(doc);
    assert_eq!(model.results.iter().map(|r| r.fingerprint).collect::<Vec<_>>(), fresh.results.iter().map(|r| r.fingerprint).collect::<Vec<_>>());
    let (actual, expected) = (model.state(), fresh.state());
    assert_eq!(actual.bodies.len(), expected.bodies.len());
    for (a, b) in actual.bodies.iter().zip(&expected.bodies) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.mesh().positions, b.mesh().positions);
        assert_eq!(a.mesh().triangles, b.mesh().triangles);
        assert_eq!(a.body.color(), b.body.color());
    }
    assert!(model.results.iter().all(|r| r.error.is_none()));
}

#[test]
fn unchanged_mesh_payloads_are_not_read_again_for_rigid_motion() {
    let mut doc = imported_meshes();
    for mesh in meshes_mut(&mut doc) {
        mesh.generate_crease_normals(10.0).unwrap();
        assert!(!mesh.corner_normals.is_empty());
    }
    let compact: serde_json::Value = serde_json::from_str(&super::feature_json(&doc.features[0], &super::ImportDigests::default())).unwrap();
    for mesh in compact[0]["meshes"].as_array().unwrap() {
        assert_eq!(mesh["positions"], serde_json::json!([]));
        assert_eq!(mesh["triangles"], serde_json::json!([]));
        assert!(mesh.get("corner_normals").is_none(), "the fingerprint must hash the retained digest without serializing shading payloads");
    }
    let mut model = Model::new();
    assert_eq!(counted(|| model.evaluate(&doc)).mesh_digested, 2);
    for k in 1..5 {
        doc = doc.clone(); // Undo/preview copies share the arrays, not the document itself.
        doc.occurrences[0].transform = rigid(Vec3::new(f64::from(k), 2.0, 3.0), Vec3::ZERO, Vec3::Z, 0.1 * f64::from(k));
        assert_eq!(
            counted(|| {
                model.evaluate(&doc);
                assert!(model.is_current(&doc));
            })
            .mesh_digested,
            0
        );
        assert_eq!(model.last_recomputed, 0);
        same_as_fresh(&doc, &model);
    }
    let saved = serde_json::to_string(&doc).unwrap();
    let reopened: Document = serde_json::from_str(&saved).unwrap();
    assert_eq!(counted(|| model.evaluate(&reopened)).mesh_digested, 2, "new array identities must be checked");
    assert_eq!(model.last_recomputed, 0, "equal content has equal fingerprints");
    same_as_fresh(&reopened, &model);
}

#[test]
fn mesh_payload_edits_invalidate_the_cache_and_undo_restores_the_geometry() {
    let mut doc = imported_meshes();
    let original = doc.clone();
    let mut model = Model::new();
    model.evaluate(&doc);
    let fingerprint = model.results[0].fingerprint;
    Arc::make_mut(&mut meshes_mut(&mut doc)[0].positions)[3] = 5.0;
    assert!(!model.is_current(&doc));
    assert_eq!(counted(|| model.evaluate(&doc)).mesh_digested, 1);
    assert_ne!(model.results[0].fingerprint, fingerprint);
    same_as_fresh(&doc, &model);
    let edited = doc.clone();
    Arc::make_mut(&mut meshes_mut(&mut doc)[0].triangles).swap(0, 1);
    assert_eq!(counted(|| model.evaluate(&doc)).mesh_digested, 1);
    same_as_fresh(&doc, &model);
    for restored in [&original, &edited, &original] {
        model.evaluate(restored);
        same_as_fresh(restored, &model);
    }
    assert_eq!(model.results[0].fingerprint, fingerprint);
}

#[test]
fn mesh_metadata_and_order_remain_part_of_the_fingerprint() {
    let mut doc = imported_meshes();
    let mut model = Model::new();
    model.evaluate(&doc);
    for edit in 0..7 {
        let before = model.results[0].fingerprint;
        match edit {
            0 => meshes_mut(&mut doc)[0].name = "Renamed".into(),
            1 => meshes_mut(&mut doc)[0].color = Some([0.8, 0.1, 0.3]),
            2 => doc.features[0].name = "Renamed feature".into(),
            3 => meshes_mut(&mut doc).swap(0, 1),
            4 => {
                meshes_mut(&mut doc).pop();
            }
            5 => {
                let mesh = meshes_mut(&mut doc)[0].clone();
                meshes_mut(&mut doc).push(MeshData { name: "Added".into(), ..mesh });
            }
            _ => {
                let FeatureKind::MeshImport { file, .. } = &mut doc.features[0].kind else { panic!("mesh fixture") };
                *file = "renamed.stl".into();
            }
        }
        assert!(!model.is_current(&doc));
        let work = counted(|| model.evaluate(&doc));
        if edit < 3 || edit == 6 {
            assert_eq!(work.mesh_digested, 0, "metadata alone: {edit}");
        }
        assert_ne!(model.results[0].fingerprint, before, "edit {edit}");
        same_as_fresh(&doc, &model);
    }
}

#[test]
fn an_added_and_deleted_sketch_entity_keeps_its_fingerprint() {
    let mut doc = Document::new("sketch fingerprint");
    let id = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(10.0, 0.0)), None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let key = model.state().sketch_keys.get(&id).copied();
    let json = super::feature_json(doc.feature(id).unwrap(), &super::ImportDigests::default());

    // Make and delete an id: the counters advance, but the geometry is the same.
    {
        let sk = doc.sketch_mut(id).unwrap();
        let a = sk.add_point(Vec2::new(2.0, 2.0), None).unwrap();
        let b = sk.add_point(Vec2::new(3.0, 2.0), None).unwrap();
        let line = sk.add_line_pts(a, b, None).unwrap();
        sk.remove_curves(&[line]);
        sk.remove_points(&[b]);
        sk.remove_points(&[a]);
    }

    let json_after = super::feature_json(doc.feature(id).unwrap(), &super::ImportDigests::default());
    assert_eq!(json, json_after, "deleted ids are not geometry");
    model.evaluate(&doc);
    assert_eq!(model.state().sketch_keys.get(&id).copied(), key);
    assert_eq!((model.last_recomputed, model.last_restored), (0, 0));
}

#[test]
fn a_hole_skips_the_parts_its_line_cannot_reach() {
    use solidcraft_geom::Aabb3;
    let unit = Aabb3 { min: Vec3::ZERO, max: Vec3::new(1.0, 1.0, 1.0) };
    // Down through the box, from above and from below (the line runs both ways).
    assert!(super::line_meets_box(Vec3::new(0.5, 0.5, 5.0), Vec3::new(0.0, 0.0, -1.0), &unit));
    assert!(super::line_meets_box(Vec3::new(0.5, 0.5, -5.0), Vec3::new(0.0, 0.0, -1.0), &unit));
    // Beside it, parallel to a side: a zero direction component keeps the line out of the slab.
    assert!(!super::line_meets_box(Vec3::new(2.0, 0.5, 5.0), Vec3::new(0.0, 0.0, -1.0), &unit));
    // Slanted past a corner, and slanted through it.
    assert!(!super::line_meets_box(Vec3::new(3.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), &unit));
    assert!(super::line_meets_box(Vec3::new(-1.0, -1.0, 0.5), Vec3::new(1.0, 1.0, 0.0), &unit));
    // Touching a face counts; an empty box never meets.
    assert!(super::line_meets_box(Vec3::new(1.0, 0.5, 9.0), Vec3::new(0.0, 0.0, 1.0), &unit));
    assert!(!super::line_meets_box(Vec3::new(0.5, 0.5, 0.5), Vec3::new(0.0, 0.0, 1.0), &Aabb3::EMPTY));
}

#[test]
fn a_hole_classifies_the_faces_it_reads_not_every_face_of_the_design() {
    // Forty separate cylinders, three faces each. A hole placed on the top of one drills down,
    // and finding that out reads the nearest face only: it used to classify every face of every
    // body first, which in an assembly of hundreds of imported parts took seconds per hole.
    let mut doc = Document::new("hole direction work");
    for k in 0..40 {
        let kind = FeatureKind::Cylinder {
            base: point_expr(Vec3::new(10.0 * f64::from(k), 0.0, 0.0)),
            axis: crate::dir_expr(Vec3::Z),
            radius: "2".into(),
            height: "10".into(),
            operation: Operation::NewBody,
            references: Vec::new(),
        };
        doc.add_feature(kind, None).unwrap();
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    let st = model.state();
    assert_eq!(st.bodies.len(), 40);
    let mut dir = None;
    let work = counted(|| dir = super::hole_direction_at(&st, Vec3::new(250.5, 0.5, 10.0), &[]));
    let dir = dir.unwrap();
    assert!((dir - Vec3::new(0.0, 0.0, -1.0)).len() < 1e-9, "drills down into the top: {dir:?}");
    assert!(work.surfaces <= 2, "classified {} face surfaces for one hole", work.surfaces);
    // A point on a side wall drills into that wall.
    let side = super::hole_direction_at(&st, Vec3::new(252.0, 0.0, 5.0), &[]).unwrap();
    assert!((side - Vec3::new(-1.0, 0.0, 0.0)).len() < 1e-6, "into the side wall: {side:?}");
}

/// A cut whose target name is taken by another component's sheet, while a body of the cut's own
/// component was asked for that name, is refused before the sheet is machined (#12141).
#[test]
fn an_ambiguous_target_is_refused_before_a_sheet_is_machined() {
    let mut doc = Document::new("names");
    let linked = doc.add_component(Some("Encoder"), 0).unwrap();
    let local = doc.add_component(Some("Assembly"), 0).unwrap();
    flat_sheet(&mut doc, Vec2::new(0.0, 0.0), 40.0, 40.0);
    for f in doc.features.iter_mut() {
        f.component = linked;
    }
    let base = doc.features.last().unwrap().id;
    doc.feature_mut(base).unwrap().body_names = vec!["Plate".into()];
    let own = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(100.0, 0.0, 0.0)),
                length: "10".into(),
                width: "10".into(),
                height: "2".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(own).unwrap().component = local;
    doc.feature_mut(own).unwrap().body_names = vec!["Plate".into()];
    let cut = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(10.0, 10.0, -5.0)),
                length: "5".into(),
                width: "5".into(),
                height: "20".into(),
                operation: Operation::Cut,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(cut).unwrap().component = local;
    doc.feature_mut(cut).unwrap().participants = vec!["Plate".into()];
    let mut model = Model::new();
    model.evaluate(&doc);
    let err = model.result(cut).and_then(|r| r.error.clone()).expect("the cut is refused");
    assert!(err.contains("ambiguous") && err.contains("`Encoder`"), "{err}");
    let st = model.state();
    let sheet = st.surface_sheets.iter().find(|s| s.body == "Plate").expect("the linked sheet");
    assert!(sheet.sheet.panels.iter().all(|p| p.region.holes.is_empty()), "the linked sheet is not machined");
}

/// A hole's look at the material over its entry face (#10695) is best effort: when the kernel
/// cannot build the run-on's column (here a column of no width), the hole keeps its full run-on
/// and cuts nothing out of its tools, as before the check, instead of failing.
#[test]
fn a_hole_whose_run_on_column_cannot_be_built_keeps_its_run_on() {
    let mut state = ModelState::default();
    state.bodies.push(ModelBody::new("Over".into(), kernel::box_solid(Vec3::new(-5.0, -5.0, 0.5), Vec3::new(5.0, 5.0, 2.0)).unwrap(), 0));
    for reach in [0.0, f64::NAN] {
        let (top, near) = super::hole_run_on(&state, &Plane::XY, reach, 1.0, &[]);
        assert_eq!(top, 1.0, "reach {reach}");
        assert!(near.is_empty(), "reach {reach}");
    }
    // With a column, the body 0.5 over the face halves the run-on to its gap.
    let (top, near) = super::hole_run_on(&state, &Plane::XY, 3.0, 1.0, &[]);
    assert!((top - 0.25).abs() < 1e-6, "top {top}");
    assert!(near.is_empty());
}

#[test]
fn form_face_names_use_the_author_frame_and_only_the_named_support_body() {
    for placed in [false, true] {
        let mut doc = Document::new("Form support naming");
        let author = if placed {
            let component = doc.add_component(Some("Author"), 0).unwrap();
            place(&mut doc, component, rigid(Vec3::new(80.0, 20.0, 5.0), Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2));
            component
        } else {
            0
        };
        let mut state = ModelState::default();
        let support = kernel::box_solid(Vec3::new(78.0, 17.0, 0.0), Vec3::new(88.0, 27.0, 2.0)).unwrap();
        state.bodies.push(ModelBody::new("Support".into(), support, 100));
        let framed = crate::eval::state_in_frame(&doc, &state, author).unwrap();
        let body = framed.body("Support").unwrap();
        let top = (0..body.body.face_count()).find(|&i| body.body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        let (profile, cage) = forms::Profile::seed(body, top, [2, 2], 0).unwrap();
        let forms::SupportRef::Face { name, .. } = &profile.source else {
            panic!("face support");
        };
        let expected = name.clone();
        let distractor = ModelBody::new("Flush unrelated".into(), body.body.clone(), 200);
        drop(framed);
        doc.body_components.insert("Flush unrelated".into(), author);
        state.bodies.insert(0, distractor);
        let kind = FeatureKind::Form {
            definition: Box::new(forms::Definition {
                cage,
                parameters: Default::default(),
                profile: Some(Box::new(profile)),
                imported: None,
                pipe: None,
                matching: None,
                placement: Default::default(),
                symmetry: None,
                hierarchy: None,
                frozen: Default::default(),
            }),
            tolerance: "0.01 mm".into(),
            operation: Operation::NewBody,
            targets: vec![],
        };
        assert_eq!(face_point_names(&doc, &state, &kind, author).unwrap(), vec![expected]);
        state.bodies.retain(|body| body.name != "Support");
        assert_eq!(
            face_point_names(&doc, &state, &kind, author).unwrap(),
            vec![String::new()],
            "a missing support must not fall through to the flush body"
        );
    }
}

/// A cover can shorten the run-on below a nearer piece. The hole still checks whether its
/// shortened tool reaches the piece before subtracting it.
#[test]
fn a_shortened_run_on_checks_its_first_piece() {
    let mut state = ModelState::default();
    for (name, low, high) in [("Plate", -5.0, 0.0), ("Near", 0.15, 0.18), ("Cover", 0.25, 0.5)] {
        let body = kernel::box_solid(Vec3::new(-50.0, -50.0, low), Vec3::new(50.0, 50.0, high)).unwrap();
        state.bodies.push(ModelBody::new(name.into(), body, 0));
    }
    let vals = Default::default();
    let depth = Some("2".into());
    let reach =
        super::hole_reach(&vals, &state, &Vec3::ZERO, -Vec3::Z, "3", &depth, &HoleKind::Simple, None, false, &[], None, false, None, &[]).unwrap();
    assert!((reach.top - 0.125).abs() < 1e-6);
    assert_eq!(reach.above.len(), 1);
    let work = counted(|| {
        let tools = super::hole_tools_reaching(&vals, &state, &Vec3::ZERO, -Vec3::Z, "3", &depth, &HoleKind::Simple, None, &reach, None).unwrap();
        let volume = kernel::measure(&tools[0].0.body).unwrap().volume;
        let expected = std::f64::consts::PI * 1.5_f64.det_powi(2) * (2.0 + reach.top);
        assert!((volume - expected).abs() < 1e-6, "{volume}");
    });
    assert_eq!(work.run_on_probes, 1);
}

/// `n` boxes of 2 x 2 x 2 in a row, `pitch` from one to the next, joined into the first by one
/// Combine: the model, and the Combine.
fn boxes_joined(n: usize, pitch: f64) -> (Model, u64, Counts) {
    let mut doc = Document::new("joined boxes");
    let mut made = Vec::new();
    for i in 0..n {
        let kind = FeatureKind::Box {
            corner: point_expr(Vec3::new(pitch * i as f64, 0.0, 0.0)),
            length: "2".into(),
            width: "2".into(),
            height: "2".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        made.push(doc.add_feature(kind, None).unwrap());
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    let names: Vec<String> = made.iter().map(|id| model.state().bodies.iter().find(|b| b.feature == *id).unwrap().name.clone()).collect();
    let (target, tools) = names.split_first().unwrap();
    let combine = doc
        .add_feature(
            FeatureKind::Combine {
                target: target.clone().into(),
                tools: tools.iter().map(|t| t.clone().into()).collect(),
                tool_features: Vec::new(),
                operation: Operation::Join,
                keep_tools: false,
                offset: None,
                offset_edges: OffsetEdges::Sharp,
                offset_faces: Vec::new(),
                offset_radius: None,
                placement: Vec::new(),
            },
            None,
        )
        .unwrap();
    let work = counted(|| model.evaluate(&doc));
    (model, combine, work)
}

/// Joining bodies that are all apart runs no kernel union (#3455: 64 separate pegs took the
/// union 4.5 s, growing with the square of their number): they are one body of several pieces
/// as they stand. Bodies that meet still go through the union.
#[test]
fn a_join_of_bodies_that_are_all_apart_runs_no_union() {
    let (model, combine, work) = boxes_joined(12, 5.0);
    assert!(
        model.result(combine).is_some_and(|r| r.error.is_none() && r.warning.as_deref().is_some_and(|w| w.contains("keeps the 12 separate pieces"))),
        "{:?}",
        model.result(combine)
    );
    assert_eq!(work.joined_apart, 1, "{work:?}");
    let st = model.state();
    assert_eq!(st.bodies.len(), 1);
    let body = &st.bodies[0].body;
    assert_eq!((body.lumps().unwrap().len(), body.face_count()), (12, 72));
    assert!((kernel::measure(body).unwrap().volume - 96.0).abs() < 1e-9);

    // Each box overlaps the next by half: the kernel's union makes them one piece.
    let (model, combine, work) = boxes_joined(4, 1.0);
    assert!(model.result(combine).is_some_and(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.result(combine));
    assert_eq!(work.joined_apart, 0, "{work:?}");
    let st = model.state();
    assert_eq!(st.bodies.len(), 1);
    assert_eq!(st.bodies[0].body.lumps().unwrap().len(), 1);
    assert!((kernel::measure(&st.bodies[0].body).unwrap().volume - 20.0).abs() < 1e-9);
}

/// Multi-target joins and `Touching::Separate` keep exact results when AABB prefiltering and mesh
/// caching skip meshing disjoint pairs.
#[test]
fn multi_target_join_and_separate_touching_preserve_exact_results() {
    let mut doc = Document::new("multi-target join");
    block(&mut doc, "A", Vec3::new(0.0, 0.0, 0.0), [10.0, 10.0, 10.0]);
    block(&mut doc, "B", Vec3::new(50.0, 0.0, 0.0), [10.0, 10.0, 10.0]);
    block(&mut doc, "C", Vec3::new(100.0, 0.0, 0.0), [10.0, 10.0, 10.0]);
    // Boss on B joins B only; A and C stay untouched.
    doc.add_feature(
        FeatureKind::Box {
            corner: point_expr(Vec3::new(52.0, 2.0, 10.0)),
            length: "4".into(),
            width: "4".into(),
            height: "5".into(),
            operation: Operation::Join,
            centred: false,
            turn: None,
        },
        None,
    )
    .unwrap();
    // Boss bridging B and C merges B and C into one body while A stays separate.
    doc.add_feature(
        FeatureKind::Box {
            corner: point_expr(Vec3::new(58.0, 2.0, 2.0)),
            length: "44".into(),
            width: "4".into(),
            height: "4".into(),
            operation: Operation::Join,
            centred: false,
            turn: None,
        },
        None,
    )
    .unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert_eq!(model.state().bodies.len(), 2);
    assert!((volume(&model, "A") - 1000.0).abs() < 1e-6);
    // B (1000) + boss (80) + C (1000) + bridge (44*4*4 = 704) - 2 overlaps (2*4*4 = 32 each)
    let expected_bc = 1000.0 + 80.0 + 1000.0 + 704.0 - 64.0;
    assert!((volume(&model, "B") - expected_bc).abs() < 1e-6, "{} vs {expected_bc}", volume(&model, "B"));
}

#[test]
fn multi_target_join_keeps_a_target_when_contact_is_undecided() {
    let size = Vec3::new(2.0, 3.0, 6.0);
    let target = kernel::box_solid(Vec3::ZERO, size).unwrap();
    let distant = kernel::box_solid(Vec3::new(20.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0) + size).unwrap();
    // The box diagonal is 7 mm. The gap equals the 0.0014 mm contact reach to rounding.
    let corner = Vec3::new(2.0014, 0.0, 0.0);
    let tool = kernel::box_solid(corner, corner + size).unwrap();
    let contact = target.meets(&tool).unwrap_err();
    assert!(contact.to_string().contains("is undecided"), "{contact}");

    let mut state = ModelState::default();
    state.bodies.push(ModelBody::new("Distant".into(), distant, 1));
    state.bodies.push(ModelBody::new("Target".into(), target, 2));
    let joined = super::join(&mut state, vec![crate::lineage::Traced::unnamed(tool)], &[0, 1]).unwrap();
    assert_eq!(joined.names, ["Target"]);
    let body = &state.body("Target").unwrap().body;
    assert_eq!((body.lumps().unwrap().len(), body.face_count(), body.edge_count()), (2, 12, 24));
    assert!((kernel::measure(body).unwrap().volume - 72.0).abs() < 1e-9);
    assert_eq!(state.body("Distant").unwrap().body.face_count(), 6);
}

/// A tool that touches only a newly joined bridge must meet the remade target. This checks
/// that the join discards the old target's bounds when the bridge joins two live targets.
#[test]
fn multi_target_join_uses_the_remade_target_after_a_bridge() {
    let mut doc = Document::new("multi-tool bridge cache invalidation");
    // Put C first in `live` so a stale cache on A would cause tool 3 to miss A and fall back to C.
    block(&mut doc, "C", Vec3::new(100.0, 0.0, 0.0), [10.0, 10.0, 10.0]);
    block(&mut doc, "A", Vec3::new(0.0, 0.0, 0.0), [10.0, 10.0, 10.0]);
    block(&mut doc, "B", Vec3::new(20.0, 0.0, 0.0), [10.0, 10.0, 10.0]);
    // One multi-tool extrude (3 profiles in order):
    // 1. (1..5, 1..5): touches A only, so the join checks A and caches its bounds.
    // 2. (8..22, 1..5): bridges A and B while C stays live, so the join remakes A.
    // 3. (13..17, 5..9): lies strictly in the gap x=13..17 between original A (x<=10) and B
    //    (x>=20), touching only the bridge from tool 2 along y=5.
    join_rects(&mut doc, &[(1.0, 1.0, 4.0, 4.0), (8.0, 1.0, 14.0, 4.0), (13.0, 5.0, 4.0, 4.0)], 10.0);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert_eq!(model.state().bodies.len(), 2);
    assert!((volume(&model, "C") - 1000.0).abs() < 1e-6, "tool 3 must not fall back to C: {}", volume(&model, "C"));
    // A (1000) + B (1000) + gap span of bridge (10*4*10 = 400) + tool 3 (4*4*10 = 160);
    // tool 1 lies inside A and the bridge ends overlap A and B.
    let expected_a = 1000.0 + 1000.0 + 400.0 + 160.0;
    assert!((volume(&model, "A") - expected_a).abs() < 1e-6, "{} vs {expected_a}", volume(&model, "A"));
}

/// When an import's background checks end having healed a part, the model takes the healed
/// body in the import's place: settling marks the import and what follows it stale, the next
/// evaluation reads the healed body under another fingerprint, and settling the same heal again
/// changes nothing. Another model of the same design, whose checks healed nothing, keeps the
/// file's bodies.
#[test]
fn an_imports_healed_parts_replace_its_bodies_once_its_checks_end() {
    // the heal preference held on for the whole test, on its thread
    let _on = kernel::heal_preference_for_tests(true);
    let mut doc = placed_imports(1);
    let later = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(10.0, 1.0)), None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()));
    let volumes = |m: &Model| {
        let mut v = m.state().bodies.iter().map(|b| b.body.volume_at(1e-6).unwrap().round()).collect::<Vec<_>>();
        v.sort_by(f64::total_cmp);
        v
    };
    assert_eq!(volumes(&model), [125.0, 1000.0]);
    let fingerprints = |m: &Model| m.results.iter().map(|r| r.fingerprint).collect::<Vec<_>>();
    let before = fingerprints(&model);
    let import = doc.features[0].id;
    let issue = kernel::ImportIssue {
        kind: kernel::IssueKind::Repaired,
        item: Some(1),
        part: String::new(),
        paths: Vec::new(),
        faces: 0,
        times: 1,
        detail: "healed SMLib's check failures".into(),
    };
    let healed = kernel::box_solid(Vec3::ZERO, Vec3::new(3.0, 3.0, 3.0)).unwrap();
    let face_origin = vec![0; healed.face_count()];
    // Each healed face says which face of the body as read it was: here in reverse order.
    let face_source: Vec<usize> = (0..healed.face_count()).rev().collect();
    let body_of = |m: &Model, volume: f64| {
        let st = m.state();
        let b = st.bodies.iter().find(|b| b.body.volume_at(1e-6).unwrap().round() == volume).unwrap().clone();
        crate::naming::face_names(&b)
    };
    let names_before = body_of(&model, 1000.0);
    let checks = kernel::ImportChecks::ended_for_tests(
        vec![issue],
        vec![kernel::HealedBody { index: 0, body: healed, face_origin, face_source: face_source.clone() }],
    );
    let r = model.results.iter_mut().find(|r| r.id == import).unwrap();
    r.import_report =
        Some(Arc::new(kernel::ImportReport { parts: 2, solids: 2, issues: Vec::new(), single_root: false, split_edges: 0, checks: checks.clone() }));

    assert!(model.settle_import_checks(), "a heal changes the import");
    assert!(model.settle_import_checks(), "until an evaluation brings it in, it is still owed");
    assert!(model.results.iter().all(|r| r.stale), "the import and what follows it are stale");
    model.evaluate(&doc);
    assert_eq!(volumes(&model), [27.0, 125.0], "the healed part replaces the file's");
    // A reference to a face of the body as read finds the face it became.
    let names_after = body_of(&model, 27.0);
    assert_eq!(names_after.len(), face_source.len());
    for (k, &from) in face_source.iter().enumerate() {
        assert_eq!(names_after[k], names_before[from], "healed face {k} is read face {from}");
    }
    let after = fingerprints(&model);
    assert!(after.iter().zip(&before).all(|(a, b)| a != b), "no result keeps an unhealed fingerprint");
    assert!(model.result(later).unwrap().error.is_none());

    // The same heal settled again: nothing to do.
    let r = model.results.iter_mut().find(|r| r.id == import).unwrap();
    r.import_report = Some(Arc::new(kernel::ImportReport { parts: 2, solids: 2, issues: Vec::new(), single_root: false, split_edges: 0, checks }));
    assert!(!model.settle_import_checks());
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 0);
    assert_eq!(fingerprints(&model), after);

    let mut other = Model::new();
    other.evaluate(&doc);
    assert_eq!(volumes(&other), [125.0, 1000.0], "another model keeps the file's bodies");
    assert_eq!(fingerprints(&other), before);
}

/// The evaluation that brings a large import's healed parts in takes them from the read the
/// import made, without reading the file again: the model holds the read until what its check
/// found is settled. Read again, a 240 MB assembly was parsed, converted and checked a second
/// time on the window thread while the first read's bodies were still shown, and the system
/// killed the app for its memory. Once a check ends with nothing to bring in, the read is let go.
#[test]
fn an_imports_healed_parts_come_from_the_read_it_made() {
    // the heal preference held on for the whole test, on its thread
    let _on = kernel::heal_preference_for_tests(true);
    let mut doc = placed_imports(1);
    // Larger than the cache of recent reads keeps once nothing uses them (1 MB), as such a file is.
    let FeatureKind::Import { step, .. } = &mut doc.features[0].kind else { panic!("import fixture") };
    *step = step.replacen("DATA;", &format!("DATA;\n/* {} */", "x".repeat(2 << 20)), 1).into();
    let import = doc.features[0].id;
    let mut model = Model::new();
    let read_run = {
        // The check of the read still runs after the import shows, as a large file's does.
        let _open = kernel::ImportChecks::hold_open_for_tests();
        model.evaluate(&doc);
        let run = model.result(import).and_then(|r| r.import_report.clone()).expect("the read's report").checks.clone();
        assert!(run.is_running(), "the check runs on after the import");
        assert!(model.holds_import_read(import), "the model holds the read while its check runs");
        // The check ends having healed the first part.
        let healed = kernel::box_solid(Vec3::ZERO, Vec3::new(3.0, 3.0, 3.0)).unwrap();
        let n = healed.face_count();
        let checks = kernel::ImportChecks::ended_for_tests(
            Vec::new(),
            vec![kernel::HealedBody { index: 0, body: healed, face_origin: vec![0; n], face_source: (0..n).collect() }],
        );
        let r = model.results.iter_mut().find(|r| r.id == import).unwrap();
        r.import_report =
            Some(Arc::new(kernel::ImportReport { parts: 2, solids: 2, issues: Vec::new(), single_root: false, split_edges: 0, checks }));
        assert!(model.settle_import_checks(), "the heal is owed");
        assert!(model.holds_import_read(import), "held for the evaluation that brings the heal in");
        model.evaluate(&doc);
        let mut volumes: Vec<f64> = model.state().bodies.iter().map(|b| b.body.volume_at(1e-6).unwrap().round()).collect();
        volumes.sort_by(f64::total_cmp);
        assert_eq!(volumes, [27.0, 125.0], "the healed part replaces the file's");
        let now = model.result(import).and_then(|r| r.import_report.clone()).expect("the report").checks.clone();
        assert!(now == run, "the healed parts came from the read the import made: the file was not read again");
        run
    };
    // The read's check ends (its boxes pass): nothing more to bring in, so the read is let go.
    assert!(read_run.wait().is_some());
    assert!(!model.settle_import_checks());
    assert!(!model.holds_import_read(import), "let go once its check is settled");
}

/// #17708 review: when the checks of the import's read end with the heals the model already has
/// (a file read again, whose checks heal it again), the import is not news: the window is told
/// of the heal once, and nothing goes stale.
#[test]
fn a_heal_the_next_read_finds_again_is_told_once() {
    // the heal preference held on for the whole test, on its thread
    let _on = kernel::heal_preference_for_tests(true);
    let doc = placed_imports(1);
    let mut model = Model::new();
    model.evaluate(&doc);
    let import = doc.features[0].id;
    let issue = kernel::ImportIssue {
        kind: kernel::IssueKind::Repaired,
        item: Some(1),
        part: String::new(),
        paths: Vec::new(),
        faces: 0,
        times: 1,
        detail: "healed SMLib's check failures".into(),
    };
    // A run of the import's checks that healed its first part (each run its own, as each read
    // starts one).
    let run = || {
        let healed = kernel::box_solid(Vec3::ZERO, Vec3::new(3.0, 3.0, 3.0)).unwrap();
        let n = healed.face_count();
        kernel::ImportChecks::ended_for_tests(
            vec![issue.clone()],
            vec![kernel::HealedBody { index: 0, body: healed, face_origin: vec![0; n], face_source: (0..n).collect() }],
        )
    };
    let ended = |model: &mut Model, checks: kernel::ImportChecks| {
        let r = model.results.iter_mut().find(|r| r.id == import).unwrap();
        r.import_report =
            Some(Arc::new(kernel::ImportReport { parts: 2, solids: 2, issues: Vec::new(), single_root: false, split_edges: 0, checks }));
    };
    ended(&mut model, run());
    assert!(model.settle_import_checks());
    assert_eq!(model.take_import_notices(), [import], "the heal is news once");
    model.evaluate(&doc);
    let fingerprints: Vec<u64> = model.results.iter().map(|r| r.fingerprint).collect();
    // The checks of the read that brought the heal in end with the same heals.
    ended(&mut model, run());
    assert!(!model.settle_import_checks(), "the same heals owe no evaluation");
    assert!(model.take_import_notices().is_empty(), "the same heal found again is not news");
    assert!(model.results.iter().all(|r| !r.stale));
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 0);
    assert_eq!(model.results.iter().map(|r| r.fingerprint).collect::<Vec<_>>(), fingerprints);
}

/// #20133: a save while an import's SMLib check of its parts runs does not wait for it. The
/// model is left out of the save (the design is rebuilt when it opens), since what the check
/// finds is part of the model; once the check ends, the model is kept with what it found.
#[test]
fn a_save_while_an_import_is_checked_keeps_no_model_and_does_not_wait() {
    let doc = placed_imports(1);
    let mut model = Model::new();
    model.evaluate(&doc);
    let import = doc.features[0].id;
    let (checks, end) = kernel::ImportChecks::running_for_tests();
    let r = model.results.iter_mut().find(|r| r.id == import).unwrap();
    r.import_report = Some(Arc::new(kernel::ImportReport { parts: 2, solids: 2, issues: Vec::new(), single_root: false, split_edges: 0, checks }));
    assert!(model.checking_imports());
    // (were it to wait, this would never return: nothing else ends the check)
    assert!(model.saved_if_checked(&doc).is_none(), "no model while the check runs");
    let issue = kernel::ImportIssue {
        kind: kernel::IssueKind::NeedsRepair,
        item: Some(1),
        part: String::new(),
        paths: Vec::new(),
        faces: 0,
        times: 1,
        detail: "fails SMLib's check".into(),
    };
    end(vec![issue]);
    assert!(!model.checking_imports());
    let saved = model.saved_if_checked(&doc).expect("the model once the check has ended");
    let feature = &saved.records["features"][0];
    assert_eq!(feature["warning"], serde_json::json!(crate::eval::import_warning(&["fails SMLib's check"])));
    assert_eq!(feature["import_report"]["issues"][0]["detail"], "fails SMLib's check", "kept with what the check found");
    assert_eq!(saved.records, model.saved(&doc).unwrap().records, "as a save that waited keeps it");
}

/// The operations panel's Cancel of an import's check: its run ends stopped, nothing it found
/// is kept (the import stays as read, and is checked again when it is evaluated), and it is not
/// shown as a warning or a repair.
#[test]
fn a_cancelled_import_check_keeps_nothing_it_found() {
    let doc = placed_imports(1);
    let mut model = Model::new();
    model.evaluate(&doc);
    let import = doc.features[0].id;
    let end = model.running_import_check_for_tests(import);
    let (id, checks) = model.running_import_checks().next().expect("the check is an operation");
    assert_eq!(id, import);
    assert!(checks.progress().is_some(), "the operations panel has its progress");
    assert!(model.cancel_import_check(import));
    assert!(checks.cancelling(), "the row says it is stopping");
    let issue = kernel::ImportIssue {
        kind: kernel::IssueKind::NeedsRepair,
        item: Some(1),
        part: String::new(),
        paths: Vec::new(),
        faces: 0,
        times: 1,
        detail: "would need repair".into(),
    };
    end(vec![issue]);
    assert!(!model.checking_imports());
    model.settle_import_checks();
    let r = model.result(import).expect("the import is still there");
    assert!(r.import_report.as_ref().is_none_or(|i| i.issues.is_empty()), "nothing it found is kept: {:?}", r.import_report);
    assert!(r.warning.as_deref().is_none_or(|w| !w.contains("would need repair")), "{:?}", r.warning);
    assert!(r.stale, "the import is evaluated again, so a replacement check runs");
    assert!(model.saved_if_checked(&doc).is_none(), "no model until it is checked again");
}

/// A feature-check batch that ends within a second never shows an operations row, so a short
/// check after an edit does not flash over the view.
#[test]
fn a_short_feature_check_does_not_show_a_row() {
    let mut doc = Document::new("short feature check");
    block(&mut doc, "A", Vec3::ZERO, [10.0, 10.0, 10.0]);
    let mut model = Model::new();
    model.evaluate(&doc);
    let end = model.running_feature_checks_for_tests(std::time::Duration::ZERO);
    assert!(model.checking_features(), "the check runs");
    assert!(model.running_feature_checks().is_none(), "under a second: no row");
    assert!(model.cancel_feature_checks(), "the batch can still be cancelled");
    model.settle_feature_checks(true);
    assert!(!model.checking_features());
    drop(end);
}

/// The operations panel's Cancel of the SMLib checks of the last features' bodies: the batch
/// stops, its held results are dropped, and the features are marked stale to be checked again,
/// so no model is kept until then.
#[test]
fn a_cancelled_feature_check_marks_the_features_stale_and_keeps_no_model() {
    let mut doc = Document::new("cancelled feature check");
    block(&mut doc, "A", Vec3::ZERO, [10.0, 10.0, 10.0]);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(!model.checking_features(), "the evaluation waited for its check");
    let end = model.running_feature_checks_for_tests(std::time::Duration::from_secs(2));
    let progress = model.running_feature_checks().expect("the check is an operation");
    assert_eq!((progress.done, progress.total, progress.cancelling), (0, 1, false));
    assert!(model.cancel_feature_checks());
    assert!(model.running_feature_checks().expect("still running").cancelling, "the row says it is stopping");
    model.settle_feature_checks(true);
    assert!(!model.checking_features());
    assert!(model.is_stale(), "the feature is checked again");
    assert!(model.saved_if_checked(&doc).is_none(), "no model until it is checked again");
    drop(end);
}

/// #20633: a window is woken once when an import's check of its parts ends, and not at all while
/// it runs, so an untouched window draws nothing for the minutes a large import's check takes.
#[test]
fn a_window_is_woken_once_when_an_imports_check_ends() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let doc = placed_imports(1);
    let mut model = Model::new();
    model.evaluate(&doc);
    let import = doc.features[0].id;
    let end = model.running_import_check_for_tests(import);
    assert!(model.checking_imports());
    let woke = Arc::new(AtomicUsize::new(0));
    let w = woke.clone();
    model.on_import_checks_end(Arc::new(move || {
        w.fetch_add(1, Ordering::SeqCst);
    }));
    assert_eq!(woke.load(Ordering::SeqCst), 0, "nothing while the check runs");
    end(Vec::new());
    assert_eq!(woke.load(Ordering::SeqCst), 1, "the end of the check wakes the window once");
    assert!(!model.checking_imports());
    // A model whose checks have all ended wakes nothing: the result is already in.
    let w = woke.clone();
    model.on_import_checks_end(Arc::new(move || {
        w.fetch_add(1, Ordering::SeqCst);
    }));
    assert_eq!(woke.load(Ordering::SeqCst), 1, "no check is running, so nothing is woken");
}

/// The tolerance heal preference is part of an import's and a Repair's fingerprint, and of no
/// other feature's: turned off, the model is not current and evaluates both again (the import
/// read as it is, the Repair without its heal); turned back on, it comes back to the first
/// fingerprints.
#[test]
fn turning_the_heal_preference_off_evaluates_imports_and_repair_again() {
    let mut doc = placed_imports(1);
    let mut model = Model::new();
    {
        let _on = kernel::heal_preference_for_tests(true);
        model.evaluate(&doc);
    }
    let body = model.state().bodies[0].name.clone();
    let repair = doc.add_feature(FeatureKind::Repair { body: body.into(), gap: "0.2 mm".into(), patch_holes: false }, None).unwrap();
    let import = doc.features[0].id;
    let fingerprint_of = |m: &Model, id: u64| m.result(id).unwrap().fingerprint;
    let (on_import, on_repair) = {
        let _on = kernel::heal_preference_for_tests(true);
        model.evaluate(&doc);
        assert!(model.heals() && model.is_current(&doc));
        (fingerprint_of(&model, import), fingerprint_of(&model, repair))
    };
    {
        let _off = kernel::heal_preference_for_tests(false);
        assert!(!model.is_current(&doc), "the preference turned off: the model is owed an evaluation");
        model.evaluate(&doc);
        assert!(!model.heals());
        assert!(model.last_recomputed >= 2, "the import and the Repair evaluated again: {}", model.last_recomputed);
        assert_ne!(fingerprint_of(&model, import), on_import);
        assert_ne!(fingerprint_of(&model, repair), on_repair);
        assert!(model.is_current(&doc));
    }
    let _on = kernel::heal_preference_for_tests(true);
    assert!(!model.is_current(&doc), "turned back on: owed again");
    model.evaluate(&doc);
    assert_eq!((fingerprint_of(&model, import), fingerprint_of(&model, repair)), (on_import, on_repair));

    // A feature that is neither keeps its fingerprint either way.
    let sketch = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(10.0, 1.0)), None).unwrap();
    let f = doc.feature(sketch).unwrap();
    let off = super::ImportDigests { heal_off: true, ..super::ImportDigests::default() };
    let print = |steps: &super::ImportDigests| super::fingerprint(&doc, 7, f, &BTreeMap::new(), false, steps);
    assert_eq!(print(&off), print(&super::ImportDigests::default()));
    let r = doc.feature(repair).unwrap();
    assert_ne!(
        super::fingerprint(&doc, 7, r, &BTreeMap::new(), false, &off),
        super::fingerprint(&doc, 7, r, &BTreeMap::new(), false, &super::ImportDigests::default())
    );
}

/// A background heal that ends after the preference was turned off is not taken, nor its note:
/// the import keeps no "healed" warning or report over the part as read, nothing is told, and
/// the import and what follows it are stale, owed an evaluation that reads it again.
#[test]
fn a_heal_that_ends_after_the_preference_turned_off_leaves_no_healed_note() {
    let mut doc = placed_imports(1);
    doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(10.0, 1.0)), None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let import = doc.features[0].id;
    let issue = kernel::ImportIssue {
        kind: kernel::IssueKind::Repaired,
        item: Some(1),
        part: String::new(),
        paths: Vec::new(),
        faces: 0,
        times: 1,
        detail: "healed SMLib's check failures".into(),
    };
    let healed = kernel::box_solid(Vec3::ZERO, Vec3::new(3.0, 3.0, 3.0)).unwrap();
    let n = healed.face_count();
    let checks = kernel::ImportChecks::ended_for_tests(
        vec![issue],
        vec![kernel::HealedBody { index: 0, body: healed, face_origin: vec![0; n], face_source: (0..n).collect() }],
    );
    let r = model.results.iter_mut().find(|r| r.id == import).unwrap();
    r.import_report = Some(Arc::new(kernel::ImportReport { parts: 2, solids: 2, issues: Vec::new(), single_root: false, split_edges: 0, checks }));

    assert!(model.settle_import_checks_under(false), "an evaluation is owed: the import is read again");
    assert!(!model.has_import_heals(), "the heal is not taken");
    assert!(model.take_import_notices().is_empty(), "nothing is told of a heal not taken");
    let r = model.result(import).unwrap();
    assert!(!r.warning.as_deref().unwrap_or("").contains("healed"), "{:?}", r.warning);
    assert!(r.import_report.as_ref().is_none_or(|i| i.current().issues.iter().all(|i| !i.detail.contains("healed"))), "{:?}", r.import_report);
    assert!(model.settle_import_checks_under(false), "settled again: still owed");
    assert!(!model.has_import_heals() && model.take_import_notices().is_empty());
    assert!(model.results.iter().all(|r| r.stale), "the import and what follows it are stale");
}

/// An import whose background check healed a part keeps its model cache across save and open:
/// the heal digest travels in the saved manifest, `Model::adopt` restores it so the cached healed
/// bodies are accepted without re-importing, later edits after the import reuse it, saving again
/// keeps the cache, and turning off the heal preference or re-evaluating the import itself drops
/// the digest cleanly.
#[test]
fn a_healed_import_keeps_its_model_cache_across_save_and_open() {
    let _on = kernel::heal_preference_for_tests(true);
    let mut doc = placed_imports(1);
    let sketch = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(10.0, 1.0)), None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let import = doc.features[0].id;
    let unhealed_fp = model.result(import).unwrap().fingerprint;

    let issue = kernel::ImportIssue {
        kind: kernel::IssueKind::Repaired,
        item: Some(1),
        part: String::new(),
        paths: Vec::new(),
        faces: 0,
        times: 1,
        detail: "healed SMLib's check failures".into(),
    };
    let healed = kernel::box_solid(Vec3::ZERO, Vec3::new(3.0, 3.0, 3.0)).unwrap();
    let healed_vol = healed.volume_at(1e-6).unwrap();
    let n = healed.face_count();
    let checks = kernel::ImportChecks::ended_for_tests(
        vec![issue],
        vec![kernel::HealedBody { index: 0, body: healed, face_origin: vec![0; n], face_source: (0..n).collect() }],
    );
    let r = model.results.iter_mut().find(|r| r.id == import).unwrap();
    r.import_report = Some(Arc::new(kernel::ImportReport { parts: 2, solids: 2, issues: Vec::new(), single_root: false, split_edges: 0, checks }));

    // Before settling the new heal, saving reports why it skips the cache.
    assert!(model.cache_skip_reason(&doc).is_some_and(|r| r.contains("healed after evaluation")), "{:?}", model.cache_skip_reason(&doc));
    assert!(model.saved_if_checked(&doc).is_none());

    // Settle the heal and evaluate so the model carries the healed body.
    assert!(model.settle_import_checks_under(true));
    model.evaluate(&doc);
    // That evaluation reads the import again with its heal, which starts a fresh SMLib check of
    // its parts on a kernel thread; a save keeps no model while one runs (#20133). Wait for it
    // to end, as a save once the check ends would.
    for r in &model.results {
        if let Some(report) = &r.import_report {
            report.checks.wait();
        }
    }
    assert!(!model.checking_imports());
    assert!(model.has_import_heals());
    assert!(model.cache_skip_reason(&doc).is_none(), "{:?}", model.cache_skip_reason(&doc));
    let healed_fp = model.result(import).unwrap().fingerprint;
    assert_ne!(healed_fp, unhealed_fp);
    assert!((model.state().bodies[0].body.volume_at(1e-6).unwrap() - healed_vol).abs() < 1e-6);

    // First save + adopt: the cache is written and adopted with the healed body.
    let saved = model.saved_if_checked(&doc).expect("healed import keeps its model cache");
    assert!(saved.records.get("import_heals").is_some());
    // Thinning the cache preserves `import_heals` so adopting a thinned cache still succeeds.
    let pieces: Vec<Vec<(usize, usize)>> = (0..saved.bodies.len()).map(|i| vec![(i, 1)]).collect();
    let (thinned, _, _) = saved.thinned(&pieces, usize::MAX).expect("thinning succeeds");
    assert_eq!(thinned.records.get("import_heals"), saved.records.get("import_heals"));
    assert!(Model::adopt(&doc, &thinned).is_ok(), "adopt accepts thinned healed import cache");
    let mut adopted = Model::adopt(&doc, &saved).expect("adopt accepts healed import cache");
    assert!(adopted.is_current(&doc));
    assert!(adopted.has_import_heals());
    assert!((adopted.state().bodies[0].body.volume_at(1e-6).unwrap() - healed_vol).abs() < 1e-6);

    // Editing a feature after the import reuses the adopted healed import without re-evaluating it.
    let _ = sketch;
    doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(20.0, 2.0)), None).unwrap();
    adopted.evaluate(&doc);
    assert_eq!(adopted.last_recomputed, 1, "only the new feature should evaluate");
    assert_eq!(adopted.result(import).unwrap().fingerprint, healed_fp);
    assert!((adopted.state().bodies[0].body.volume_at(1e-6).unwrap() - healed_vol).abs() < 1e-6);

    // Saving a second time from the adopted model keeps the cache too.
    let saved_again = adopted.saved_if_checked(&doc).expect("second save keeps the model cache");
    let mut adopted_again = Model::adopt(&doc, &saved_again).expect("second adopt succeeds");
    assert!(adopted_again.is_current(&doc));

    // Inserting an unrelated feature before the import reuses the healed import from the change
    // cache without re-importing it.
    let mut before_doc = doc.clone();
    let early = line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(5.0, 5.0));
    before_doc.add_feature(early, None).unwrap();
    let last = before_doc.features.pop().unwrap();
    before_doc.features.insert(0, last);
    adopted_again.evaluate(&before_doc);
    assert!(adopted_again.has_import_heals(), "change-cache hit keeps the healed import");
    assert!((adopted_again.state().bodies[0].body.volume_at(1e-6).unwrap() - healed_vol).abs() < 1e-6);

    // If the import itself must actually be re-evaluated (cache miss), the digest-only heal
    // entry is dropped so it evaluates cleanly with the unhealed fingerprint.
    adopted_again.no_cache = true;
    adopted_again.evaluate(&doc);
    assert!(!adopted_again.has_import_heals(), "digest-only heal dropped on re-evaluation");
    assert_eq!(adopted_again.result(import).unwrap().fingerprint, unhealed_fp);

    // Turning off the tolerance heal preference invalidates the adopted healed model.
    let _off = kernel::heal_preference_for_tests(false);
    assert!(!adopted.is_current(&doc));
}

/// A cut measures the tight box of its tool, and the body's only when the box can show
/// the tool apart of it (#18821): the kernel takes minutes to work out the tight box of
/// a body with many faces (347 s for the cup of the report), against 30 s for the cut
/// the box was measured for. A tool inside the body is not apart from it.
#[test]
fn a_cut_measures_the_tight_box_of_its_tool_only() {
    // A tool inside the body: the body's tight box cannot show it apart of the body,
    // so it is not measured, and the cut is made all the same.
    let mut doc = Document::new("a cut inside");
    block(&mut doc, "A", Vec3::ZERO, [20.0, 20.0, 20.0]);
    let kind = FeatureKind::Box {
        corner: point_expr(Vec3::new(5.0, 5.0, 5.0)),
        length: "10".into(),
        width: "10".into(),
        height: "10".into(),
        operation: Operation::Cut,
        centred: false,
        turn: None,
    };
    let cut = doc.add_feature(kind, None).unwrap();
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.result(cut).is_some_and(|r| r.error.is_none()), "{:?}", model.result(cut));
    // The tool's tight box, and no other.
    assert_eq!(work.tight_boxes, 1, "{work:?}");
    // The cut is made all the same.
    assert_eq!(work.cut, 1, "{work:?}");
    assert_eq!(model.state().bodies.len(), 1);

    // A tool that reaches out of the body but meets the box of its vertices: that box lies
    // inside the body's exact box, so the exact box cannot show the tool apart of the body
    // and is not measured either (a hole through a wall of a rounded spline body measured
    // it for over a minute).
    let mut doc = Document::new("a cut through");
    block(&mut doc, "A", Vec3::ZERO, [20.0, 20.0, 20.0]);
    let kind = FeatureKind::Box {
        corner: point_expr(Vec3::new(5.0, 5.0, 15.0)),
        length: "10".into(),
        width: "10".into(),
        height: "10".into(),
        operation: Operation::Cut,
        centred: false,
        turn: None,
    };
    let cut = doc.add_feature(kind, None).unwrap();
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.result(cut).is_some_and(|r| r.error.is_none()), "{:?}", model.result(cut));
    // The tool's tight box, and no other.
    assert_eq!(work.tight_boxes, 1, "{work:?}");
    assert_eq!(work.cut, 1, "{work:?}");
    let st = model.state();
    assert_eq!(st.bodies.len(), 1);
    // The tool crosses the top face: it takes 500 mm3 of the block with it.
    assert!((kernel::measure(&st.bodies[0].body).unwrap().volume - (8000.0 - 500.0)).abs() < 1e-6);

    // A tool clear of the box of the body's vertices: only the exact box can show it apart of
    // the body, so it is measured, and the body is left as it was without a boolean.
    let mut doc = Document::new("a cut beside");
    block(&mut doc, "A", Vec3::ZERO, [20.0, 20.0, 20.0]);
    let kind = FeatureKind::Box {
        corner: point_expr(Vec3::new(30.0, 5.0, 5.0)),
        length: "10".into(),
        width: "10".into(),
        height: "10".into(),
        operation: Operation::Cut,
        centred: false,
        turn: None,
    };
    let cut = doc.add_feature(kind, None).unwrap();
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.result(cut).is_some(), "{:?}", model.result(cut));
    // The tool's tight box and the body's.
    assert_eq!(work.tight_boxes, 2, "{work:?}");
    assert_eq!(work.cut, 0, "{work:?}");
    let st = model.state();
    assert_eq!(st.bodies.len(), 1);
    assert!((kernel::measure(&st.bodies[0].body).unwrap().volume - 8000.0).abs() < 1e-6);
}

/// The design of #4282: a cube with a hole through it along each of the three axes, all of
/// them through the cube's centre, and a round on every edge of the result.
fn holed_cube(doc: &mut Document, size: f64, hole: f64) {
    block(doc, "Cube", Vec3::new(-size / 2.0, -size / 2.0, 0.0), [size, size, size]);
    // The three holes: a hole along each axis, its axis through the cube's centre.
    for (base, axis) in
        [(Vec3::new(-size / 2.0, 0.0, size / 2.0), Vec3::X), (Vec3::new(0.0, -size / 2.0, size / 2.0), Vec3::Y), (Vec3::new(0.0, 0.0, 0.0), Vec3::Z)]
    {
        let kind = FeatureKind::Cylinder {
            base: point_expr(base),
            axis: crate::dir_expr(axis),
            radius: (hole / 2.0).to_string().into(),
            height: size.to_string().into(),
            operation: Operation::Cut,
            references: Vec::new(),
        };
        doc.add_feature(kind, None).unwrap();
    }
}

/// The middle of every edge of the body, the points a round of all of them is picked with.
fn every_edge(body: &kernel::Body) -> Vec<Vec3> {
    let tol = (body.size() * 1e-3).max(1e-3);
    body.edges(tol).unwrap().iter().map(|e| e.mid).collect()
}

/// A round of every edge of the body, with `radius`, and the feature it makes.
fn round_of_every_edge(doc: &mut Document, body: &kernel::Body, radius: &str) -> u64 {
    let edges = every_edge(body);
    let kind = FeatureKind::Fillet {
        faces: Vec::new(),
        edges: edges.into_iter().map(Position).collect(),
        radius: radius.into(),
        body: None,
        style: Default::default(),
        fit: Default::default(),
        corner: Default::default(),
        setbacks: Vec::new(),
        turn: Default::default(),
        tangent_chain: true,
        edge_radii: Vec::new(),
        overflow: crate::FilletOverflow::RollPast,
    };
    doc.add_feature(kind, None).unwrap()
}

/// With "Certify geometry" off a feature that fails is run again certified, and that run's result
/// is the one reported, unless the failure is one the proofs cannot change: a round too large for
/// the faces beside its edges is refused from the fit's exact geometry, so the certified run
/// refused it again word for word and doubled the refusal's time (fillet audit of 2026-12-04).
/// It is reported as the fast run gives it. A live preview shows the fast run's refusal too
/// (T-4536), and since nothing would run it again it is the feature's result, cached as any
/// other: the feature's OK on the design reads it from the cache the preview shares.
/// The round is the one of [`a_refused_round_that_names_no_radius_to_try_does_not_search_for_one`].
#[test]
fn a_round_too_large_is_refused_once_with_certify_geometry_off() {
    kernel::rigor::following_designs(|| {
        let mut doc = Document::new("ball-trimmed block");
        block(&mut doc, "Part", Vec3::new(-30.0, -20.0, 0.0), [60.0, 40.0, 25.0]);
        let ball = FeatureKind::Sphere { center: point_expr(Vec3::new(0.0, 0.0, 12.5)), radius: "35.75".into(), operation: Operation::Intersect };
        doc.add_feature(ball, None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
        let top = [Vec3::new(30.0, -10.0, 25.0), Vec3::new(-30.0, 10.0, 25.0), Vec3::new(-15.0, -20.0, 25.0), Vec3::new(15.0, 20.0, 25.0)];
        let kind = FeatureKind::Fillet {
            faces: Vec::new(),
            edges: top.into_iter().map(Position).collect(),
            radius: "5".into(),
            body: None,
            style: Default::default(),
            fit: Default::default(),
            corner: Default::default(),
            setbacks: Vec::new(),
            turn: Default::default(),
            tangent_chain: true,
            edge_radii: Vec::new(),
            overflow: crate::FilletOverflow::RollPast,
        };
        let fillet = doc.add_feature(kind, None).unwrap();
        // Evaluated apart from the preview (no shared cache): the fast run alone.
        let mut apart = Model::new();
        let work = counted(|| apart.evaluate(&doc));
        let error = apart.result(fillet).and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(error.contains("larger than the faces beside its edges allow"), "{error}");
        assert_eq!(work.blends, 1, "no certified run of a round too large: {work:?}");
        // The preview, on a copy sharing the model's cache: the fast run alone.
        let mut preview = model.clone();
        preview.set_preview(true);
        let work = counted(|| preview.evaluate(&doc));
        let shown = preview.result(fillet).and_then(|r| r.error.clone()).unwrap_or_default();
        assert_eq!(shown, error);
        assert_eq!(work.blends, 1, "the preview runs the round once: {work:?}");
        // OK: the preview's refusal, from the cache.
        let work = counted(|| model.evaluate(&doc));
        let ok = model.result(fillet).and_then(|r| r.error.clone()).unwrap_or_default();
        assert_eq!(ok, error);
        assert_eq!(work.blends, 0, "OK takes the preview's refusal: {work:?}");
    });
}

/// A round the kernel refuses without naming a radius that fits does not make the document
/// search for the largest radius that fits (#4282): the search cannot be guided then, and it
/// blends every edge again for each of the sizes it tries. On the design of #4282 (a cube with
/// a hole through each axis, a 2 mm round of every edge) those ten blends of the forty-one edges
/// took 77 s, fifteen times the blend that failed, and they found nothing. That round now builds
/// ([`the_round_of_every_edge_of_a_cube_holed_along_each_axis_builds`]); the refusal here is
/// one the kernel still cannot size.
#[test]
fn a_refused_round_that_names_no_radius_to_try_does_not_search_for_one() {
    // A 60 x 40 x 25 block cut down to a ball of radius 35.75 about (0, 0, 12.5), and a 5 mm
    // round of its four top edges (solidcore-ops'
    // `rounds_whose_rails_cross_past_their_edges_ends_on_a_sphere_are_mitred`).
    // The top face is the rectangle less its corners outside the circle of radius
    // rho = sqrt(35.75^2 - 12.5^2) = 33.49, so the four edges end on the ball and share no
    // corner. Past their ends the rails of two neighbouring rounds run on as the lines
    // x = 30 - r and y = 20 - r and cross on the top face while (30 - r)^2 + (20 - r)^2 < rho^2,
    // above r = 25 - sqrt(625 - (1300 - rho^2) / 2) = 1.850. Since #22798 the mitre handles that
    // crossing: such rounds are built in turns and meet in the conic where their cylinders
    // cross, so 2 mm builds (59677.698 mm^3). At 5 mm the mitred body exists too (the same
    // section integral gives 58861.194 mm^3), but the kernel cannot build it: its turns are
    // refused, and the round is refused as having no room, without naming a radius that fits.
    let mut doc = Document::new("ball-trimmed block");
    block(&mut doc, "Part", Vec3::new(-30.0, -20.0, 0.0), [60.0, 40.0, 25.0]);
    let ball = FeatureKind::Sphere { center: point_expr(Vec3::new(0.0, 0.0, 12.5)), radius: "35.75".into(), operation: Operation::Intersect };
    doc.add_feature(ball, None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    let top = [Vec3::new(30.0, -10.0, 25.0), Vec3::new(-30.0, 10.0, 25.0), Vec3::new(-15.0, -20.0, 25.0), Vec3::new(15.0, 20.0, 25.0)];
    let kind = FeatureKind::Fillet {
        faces: Vec::new(),
        edges: top.into_iter().map(Position).collect(),
        radius: "5".into(),
        body: None,
        style: Default::default(),
        fit: Default::default(),
        corner: Default::default(),
        setbacks: Vec::new(),
        turn: Default::default(),
        tangent_chain: true,
        edge_radii: Vec::new(),
        overflow: crate::FilletOverflow::RollPast,
    };
    let fillet = doc.add_feature(kind, None).unwrap();
    let work = counted(|| model.evaluate(&doc));
    let r = model.result(fillet);
    let error = r.and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("larger than the faces beside its edges allow"), "{error}");
    // The blend the kernel refused, and no search for a radius that fits.
    assert_eq!(work.blends, 1, "{work:?}");
    assert_eq!(work.fit_searches, 0, "{work:?}");
}

/// The design of #4282 at a third of its size: a 10 mm cube with a hole of radius 5/3 through
/// its centre along each axis, and a round R = 2/3 of every one of its edges. The round builds
/// one valid body (the kernel refused it without a radius to try until #21715: rail ends whose
/// feet straddle a hole's seam at the three-hole corners), and it removes the volume derived here:
/// - 11.04862 for the 12 cube edges with their 8 corners, exact: the cube less the rounded box
///   of b = a - 2R, a^3 - (b^3 + 6 b^2 R + 3 pi b R^2 + 4/3 pi R^3).
/// - 6.52825 for the 6 hole rims, exact: each a quarter-torus spandrel by Pappus, the area
///   R^2 (1 - pi/4) about the hole's axis at r + R (10 - 3 pi) / (12 - 3 pi).
/// - 2.15652 for the 12 edges where two holes meet, approximate: R^2 (tan(t/2) - t/2) along each
///   2.840 mm edge, the angle t between the walls going from 90 to 60 degrees, the walls taken as
///   flat and the three-hole corners left out.
///
/// Together 19.73339. The tolerance, 0.02 mm3, is about 1% of the approximate 2.157: the kernel's
/// 19.72604 is 0.0073 below the sum.
#[test]
fn the_round_of_every_edge_of_a_cube_holed_along_each_axis_builds() {
    let mut doc = Document::new("holed cube");
    holed_cube(&mut doc, 10.0, 10.0 / 3.0);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    let body = model.state().bodies[0].body.clone();
    let before = kernel::measure(&body).unwrap().volume;
    let fillet = round_of_every_edge(&mut doc, &body, &format!("{} mm", 2.0 / 3.0));
    model.evaluate(&doc);
    assert_eq!(model.result(fillet).and_then(|r| r.error.clone()), None);
    let st = model.state();
    assert_eq!(st.bodies.len(), 1);
    let rounded = &st.bodies[0].body;
    kernel::check_kept(rounded).unwrap();
    let removed = before - kernel::measure(rounded).unwrap().volume;
    assert!((removed - 19.73339).abs() < 0.02, "{removed}");
}

/// A round the kernel refuses naming SMLib's largest fitting radius reports that size directly
/// without searching by retrying builds (#10849), and applying that reported radius builds.
#[test]
fn a_refused_round_that_names_a_radius_to_try_searches_for_it() {
    // A 10 mm box with a 6 mm round of all its edges: the radius is too large and SMLib
    // names the largest that fits (5 mm less its open margin, ~4.99 mm) without retrying builds.
    let mut doc = Document::new("a box");
    block(&mut doc, "A", Vec3::ZERO, [10.0, 10.0, 10.0]);
    let mut model = Model::new();
    model.evaluate(&doc);
    let body = model.state().bodies[0].body.clone();
    let fillet = round_of_every_edge(&mut doc, &body, "6");
    let work = counted(|| model.evaluate(&doc));
    let r = model.result(fillet);
    let error = r.and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("larger than the faces beside its edges allow"), "{error}");
    let Some(kernel::BlendFit::Radius(fit)) = r.and_then(FeatureResult::largest_fit) else {
        panic!("expected a fitting radius in refusal: {error}");
    };
    assert!(fit > 4.9 && fit <= 5.0, "unexpected fit size {fit}: {error}");
    // One refused blend and zero iterative fit searches.
    assert_eq!(work.blends, 1, "{work:?}");
    assert_eq!(work.fit_searches, 0, "{work:?}");
    // Applying SMLib's reported fitting radius succeeds cleanly.
    if let FeatureKind::Fillet { radius, .. } = &mut doc.feature_mut(fillet).unwrap().kind {
        *radius = format!("{fit} mm").into();
    }
    model.evaluate(&doc);
    assert_eq!(model.result(fillet).and_then(|r| r.error.clone()), None);
}

/// A round refused because it would cut through a thin wall into the hollow behind it names,
/// without searching, a radius solidcore built it at (#10849; the kernel rig's 1668 case).
/// A 104 x 64 x 42 box hollowed 2 mm from the inside, open at the bottom: an R7 round of the
/// outer top edge at (32, 42) has its centre at (32 - r, 42 - r), and its arc uncovers the
/// hollow's corner (30, 40) where sqrt2 (r - 2) = r, r = 4 + 2 sqrt2 = 6.828427.
#[test]
fn a_round_refused_into_a_hollow_searches_for_the_largest_radius_that_fits() {
    let mut doc = Document::new("thin wall");
    block(&mut doc, "Case", Vec3::new(-52.0, -32.0, 0.0), [104.0, 64.0, 42.0]);
    let hollow = FeatureKind::Box {
        corner: point_expr(Vec3::new(-50.0, -30.0, -1.0)),
        length: "100".into(),
        width: "60".into(),
        height: "41".into(),
        operation: Operation::Cut,
        centred: false,
        turn: None,
    };
    doc.add_feature(hollow, None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    let kind = FeatureKind::Fillet {
        faces: Vec::new(),
        edges: vec![Position(Vec3::new(0.0, 32.0, 42.0))],
        radius: "7".into(),
        body: None,
        style: Default::default(),
        fit: Default::default(),
        corner: Default::default(),
        setbacks: Vec::new(),
        turn: Default::default(),
        tangent_chain: true,
        edge_radii: Vec::new(),
        overflow: crate::FilletOverflow::RollPast,
    };
    let fillet = doc.add_feature(kind, None).unwrap();
    let work = counted(|| model.evaluate(&doc));
    let error = model.result(fillet).and_then(|r| r.error.clone()).unwrap_or_default();
    // solidcore's own refusal (the adapter's hollow check is gone), naming the radius its
    // estimate built at, 6.818444, just under the 4 + 2√2 the wall opens at
    assert!(error.contains("the blend would break through a wall into the hollow behind it"), "{error}");
    assert!(error.contains("it builds at a radius of 6.818"), "{error}");
    assert_eq!(work.blends, 1, "{work:?}");
    assert_eq!(work.fit_searches, 0, "{work:?}");
}

/// A refused fillet keeping its edges (#30466) is built again rolling past them only where
/// keeping them changed what the kernel did. A round r 6 of every edge of a 10 mm box is one
/// blend of twelve edges, which rolls past whatever is asked: asked to keep its edges it is one
/// refused blend with the refusal rolling past gives, as rolling past is, not built again. The
/// R7 round of the hollowed case's outer top edge
/// ([`a_round_refused_into_a_hollow_searches_for_the_largest_radius_that_fits`]) is a blend of
/// one edge, which keeps the edges asked to: refused keeping them, then built again rolling
/// past, one blend more than rolling past alone, and refused as rolling past refuses it.
#[test]
fn a_refused_fillet_keeping_its_edges_is_built_again_only_where_it_kept_edges() {
    let every_edge_r6 = |overflow| {
        let mut doc = Document::new("a box");
        block(&mut doc, "A", Vec3::ZERO, [10.0, 10.0, 10.0]);
        let mut model = Model::new();
        model.evaluate(&doc);
        let body = model.state().bodies[0].body.clone();
        let fillet = round_of_every_edge(&mut doc, &body, "6");
        if let FeatureKind::Fillet { overflow: o, .. } = &mut doc.feature_mut(fillet).unwrap().kind {
            *o = overflow;
        }
        let work = counted(|| model.evaluate(&doc));
        let error = model.result(fillet).and_then(|r| r.error.clone());
        assert!(error.as_deref().is_some_and(|e| e.contains("larger than the faces beside its edges allow")), "{error:?}");
        (work.blends, error)
    };
    let hollow_rim_r7 = |overflow| {
        let mut doc = Document::new("thin wall");
        block(&mut doc, "Case", Vec3::new(-52.0, -32.0, 0.0), [104.0, 64.0, 42.0]);
        let hollow = FeatureKind::Box {
            corner: point_expr(Vec3::new(-50.0, -30.0, -1.0)),
            length: "100".into(),
            width: "60".into(),
            height: "41".into(),
            operation: Operation::Cut,
            centred: false,
            turn: None,
        };
        doc.add_feature(hollow, None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let kind = FeatureKind::Fillet {
            faces: Vec::new(),
            edges: vec![Position(Vec3::new(0.0, 32.0, 42.0))],
            radius: "7".into(),
            body: None,
            style: Default::default(),
            fit: Default::default(),
            corner: Default::default(),
            setbacks: Vec::new(),
            turn: Default::default(),
            tangent_chain: true,
            edge_radii: Vec::new(),
            overflow,
        };
        let fillet = doc.add_feature(kind, None).unwrap();
        let work = counted(|| model.evaluate(&doc));
        let error = model.result(fillet).and_then(|r| r.error.clone());
        assert!(error.as_deref().is_some_and(|e| e.contains("into the hollow behind it")), "{error:?}");
        (work.blends, error)
    };
    let (kept, rolled) = (every_edge_r6(crate::FilletOverflow::KeepEdges), every_edge_r6(crate::FilletOverflow::RollPast));
    assert_eq!(kept, rolled, "twelve edges: the blend rolling past, once");
    let (kept, rolled) = (hollow_rim_r7(crate::FilletOverflow::KeepEdges), hollow_rim_r7(crate::FilletOverflow::RollPast));
    assert_eq!(kept.0, rolled.0 + 1, "one edge: refused keeping it, then built rolling past");
    assert_eq!(kept.1, rolled.1, "one edge: refused as rolling past refuses it");
}

/// Whether a pattern's copies take material is read from the cut's own history first (#18396):
/// a copy whose tool leaves a wall in the body, on a surface the body did not have, took
/// material, and is neither probed with the kernel's point classifications (#11257) nor
/// intersected with the body.
#[test]
fn a_pattern_knows_its_copies_took_material_from_the_cut() {
    // The ten grooves of the pattern notch the same round bore. Each leaves its own round wall
    // (4 mm about its own axis, a surface the ring did not have) in the ring: none is probed.
    // The probe asked the kernel for 36 classifications here, batched a line to a call.
    let (faces, work) = grooved_ring_faces();
    assert_eq!(faces, 24, "the ring comes out as it did");
    assert_eq!((work.classifications, work.miss_intersects), (0, 0), "{work:?}");
}

/// A pattern's copies the cut's history cannot place are probed with the kernel's point
/// classifications (#11257), the points of a line in one call, not one call a point: the kernel
/// makes the body's copy and its search structures once for all the points of a call.
#[test]
fn a_pattern_probes_the_copies_the_cut_does_not_place_with_one_classification_a_line() {
    let mut doc = Document::new("in the bore");
    let cylinder = |base: Vec3, radius: &str, height: &str, operation: Operation| FeatureKind::Cylinder {
        base: point_expr(base),
        axis: crate::dir_expr(Vec3::Z),
        radius: radius.into(),
        height: height.into(),
        operation,
        references: Vec::new(),
    };
    doc.add_feature(cylinder(Vec3::ZERO, "25", "55", Operation::NewBody), Some("Ring")).unwrap();
    doc.add_feature(cylinder(Vec3::new(0.0, 0.0, -1.0), "16", "57", Operation::Cut), Some("Bore")).unwrap();
    // Sixteen pegs 2 mm round on a 10 mm circle, all in the empty bore (out to 12 mm of its 16):
    // each 3.9 mm from the next, so their 4 mm boxes meet and the cut can't place them.
    let peg = doc.add_feature(cylinder(Vec3::new(10.0, 0.0, 10.0), "2", "20", Operation::Cut), Some("Peg")).unwrap();
    let pattern = hole_pattern(&mut doc, peg, 16);
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    let result = model.result(pattern).unwrap();
    assert!(result.error.is_none(), "{result:?}");
    assert!(result.warning.as_deref().is_some_and(|w| w.starts_with("15 of 15 cut copies remove no material")), "{result:?}");
    // Each of the 15 copies is probed along 4 lines (its round side's axis and the three lines
    // through the middle of its box), each line with one call for the peg's points and one for
    // the ring's points among them (none in the ring): 15 x 4 x 2.
    assert_eq!(work.classifications, 120, "{work:?}");
}

/// A body of two pieces can lose a whole piece to a copy that leaves none of its faces: that copy
/// took material, and the cut's history does not count it a miss.
#[test]
fn a_copy_that_takes_a_whole_piece_of_a_body_is_not_a_miss() {
    let block = |corner: Vec3, size: f64, operation: Operation| FeatureKind::Box {
        corner: point_expr(corner),
        length: size.to_string().into(),
        width: size.to_string().into(),
        height: size.to_string().into(),
        operation,
        centred: false,
        turn: None,
    };
    let mut doc = Document::new("two pieces");
    doc.add_feature(block(Vec3::ZERO, 10.0, Operation::NewBody), Some("A")).unwrap();
    // A second piece of A, 4 mm across at x 30: the join meets nothing and keeps it apart.
    doc.add_feature(block(Vec3::new(30.0, 0.0, 0.0), 4.0, Operation::Join), Some("Piece")).unwrap();
    // A 6 mm cutter at x 18 to 24, clear of both pieces; its copy 11 mm on, x 29 to 35, holds the
    // whole second piece.
    let cutter = doc.add_feature(block(Vec3::new(18.0, -1.0, -1.0), 6.0, Operation::Cut), Some("Cutter")).unwrap();
    let pattern: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "pattern", "features": [cutter],
        "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": "2", "spacing1": "11"},
    }))
    .unwrap();
    let pattern = doc.add_feature(pattern, None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let result = model.result(pattern).unwrap();
    assert!(result.error.is_none(), "{result:?}");
    assert!(!result.warning.as_deref().is_some_and(|w| w.contains("cut copies remove no material")), "{:?}", result.warning);
    let st = model.state();
    let v: f64 = st.bodies.iter().map(|b| kernel::measure(&b.body).unwrap().volume).sum();
    assert!((v - 1000.0).abs() < 1e-6, "{v}");
}

/// A pattern's copies that leave no face in the body, each clear of the others, took no
/// material: the cut's history says so, and the count of the copies that remove no material is
/// the one the kernel's tests gave, without asking it (#18396).
#[test]
fn a_pattern_knows_its_copies_beside_the_body_took_no_material() {
    let mut doc = Document::new("beside the ring");
    let cylinder = |base: Vec3, radius: &str, height: &str, operation: Operation| FeatureKind::Cylinder {
        base: point_expr(base),
        axis: crate::dir_expr(Vec3::Z),
        radius: radius.into(),
        height: height.into(),
        operation,
        references: Vec::new(),
    };
    doc.add_feature(cylinder(Vec3::ZERO, "25", "55", Operation::NewBody), Some("Ring")).unwrap();
    // Every copy stands 60 mm from the axis: 4 mm round, 31 mm or more from the ring, and about
    // 38 mm from the next copy.
    let peg = doc.add_feature(cylinder(Vec3::new(60.0, 0.0, -1.0), "4", "57", Operation::Cut), Some("Peg")).unwrap();
    let pattern = hole_pattern(&mut doc, peg, 10);
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    let result = model.result(pattern).unwrap();
    assert!(result.error.is_none(), "{result:?}");
    assert!(result.warning.as_deref().is_some_and(|w| w.starts_with("9 of 9 cut copies remove no material")), "{result:?}");
    assert_eq!((work.classifications, work.miss_intersects), (0, 0), "{work:?}");
}

/// #611: a parameter rename keeps the results only when they are the ones evaluating `previous`
/// gives: a `previous` that builds something else (a literal that differs) is refused, and the
/// model is left as it was.
#[test]
fn a_parameter_rename_keeps_no_results_evaluated_for_another_design() {
    let mut doc = Document::default();
    doc.set_param("w", "2", None, None).unwrap();
    let feature = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "w".into(),
                width: "3".into(),
                height: "4".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let shown = model.results.iter().map(|r| r.fingerprint).collect::<Vec<_>>();
    let mut other = doc.clone();
    let FeatureKind::Box { height, .. } = &mut other.feature_mut(feature).unwrap().kind else { panic!("box") };
    *height = "5".into();
    let mut renamed = other.clone();
    renamed.rename_param("w", "v").unwrap();
    assert_eq!(renamed.param_rename_from(&other), Some(("w".into(), "v".into())));
    assert!(!model.rename_param(&other, &renamed, "w", "v"), "the results are not the 2 x 3 x 5 box's");
    assert_eq!(model.results.iter().map(|r| r.fingerprint).collect::<Vec<_>>(), shown, "the model is left as it was");
    // The design the results were evaluated for is renamed without evaluating.
    let mut same = doc.clone();
    same.rename_param("w", "v").unwrap();
    assert!(model.rename_param(&doc, &same, "w", "v"));
    model.evaluate(&same);
    assert_eq!(model.last_recomputed, 0);
}

/// Add a sketch on XY with disjoint rectangles `(x, y, w, h)` and extrude all of them to `height`
/// with `Operation::Join`.
fn join_rects(doc: &mut Document, rects: &[(f64, f64, f64, f64)], height: f64) -> u64 {
    let mut sk = Sketch::new();
    for &(x, y, w, h) in rects {
        let pts = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(|(px, py)| sk.add_point(Vec2::new(px, py), None).unwrap());
        for k in 0..4 {
            sk.add_line_pts(pts[k], pts[(k + 1) % 4], None).unwrap();
        }
    }
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    let kind = FeatureKind::Extrude {
        target_features: Vec::new(),
        thin: None,
        sketch: SketchId(sketch),
        profiles: ProfileSel::All,
        extent: serde_json::from_value(serde_json::json!({"distance": height.to_string()})).unwrap(),
        operation: Operation::Join,
        targets: Vec::new(),
    };
    doc.add_feature(kind, None).unwrap()
}

/// Multi-target join batches all tools hitting each target into one kernel union per target,
/// preserving body names, exact volumes, and exact traced face lineage.
#[test]
fn multi_target_join_batches_tools_per_target() {
    let mut doc = Document::new("multi-target batch");
    block(&mut doc, "A", Vec3::new(0.0, 0.0, 0.0), [40.0, 10.0, 10.0]);
    block(&mut doc, "B", Vec3::new(0.0, 30.0, 0.0), [40.0, 10.0, 10.0]);
    let mut model = Model::new();
    model.evaluate(&doc);

    // Three bosses on A and three bosses on B in one feature: 6 tools across 2 targets.
    let rects =
        [(2.0, 3.0, 4.0, 4.0), (14.0, 3.0, 4.0, 4.0), (26.0, 3.0, 4.0, 4.0), (2.0, 33.0, 4.0, 4.0), (14.0, 33.0, 4.0, 4.0), (26.0, 33.0, 4.0, 4.0)];
    let extrude = join_rects(&mut doc, &rects, 14.0);
    let work = counted(|| model.evaluate(&doc));
    assert!(model.result(extrude).is_some_and(|r| r.error.is_none()), "{:?}", model.result(extrude));
    assert_eq!(work.join_unions, 2, "one batched union per target: {work:?}");
    assert!(work.contact_tests > 0, "{work:?}");

    let st = model.state();
    let names: Vec<&str> = st.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, vec!["A", "B"]);
    assert!((volume(&model, "A") - 4192.0).abs() < 1e-6, "{}", volume(&model, "A"));
    assert!((volume(&model, "B") - 4192.0).abs() < 1e-6, "{}", volume(&model, "B"));
    for b in &st.bodies {
        assert!((0..b.body.face_count()).all(|i| crate::naming::face_name_exact(b, i)), "exact lineage lost on {}", b.name);
    }
}

/// A bridging tool meeting two or more targets merges them in one batched union call, preserving
/// exact volume, thread re-attribution, and face lineage; a chain of overlapping tools in one
/// feature also bridges targets cleanly.
#[test]
fn multi_target_join_batches_bridging_tool_with_threads_and_lineage() {
    let mut doc = Document::new("bridge three targets");
    block(&mut doc, "A", Vec3::new(0.0, 0.0, 0.0), [20.0, 10.0, 10.0]);
    block(&mut doc, "B", Vec3::new(30.0, 0.0, 0.0), [20.0, 10.0, 10.0]);
    block(&mut doc, "C", Vec3::new(60.0, 0.0, 0.0), [20.0, 10.0, 10.0]);
    doc.add_feature(
        FeatureKind::Cylinder {
            base: point_expr(Vec3::new(40.0, 5.0, 10.0)),
            axis: crate::dir_expr(Vec3::Z),
            radius: "3".into(),
            height: "6".into(),
            operation: Operation::Join,
            references: Vec::new(),
        },
        None,
    )
    .unwrap();
    doc.add_feature(marking(Vec3::new(43.0, 5.0, 13.0)), None).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert_eq!(model.state().threads.len(), 1);
    assert_eq!(model.state().threads[0].body, "B");
    let before_sum = volume(&model, "A") + volume(&model, "B") + volume(&model, "C");

    // One bar spanning from A across B into C merges all three into A in one batched union.
    let bridge = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(15.0, 2.0, 2.0)),
                length: "50".into(),
                width: "6".into(),
                height: "6".into(),
                operation: Operation::Join,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.result(bridge).is_some_and(|r| r.error.is_none()), "{:?}", model.result(bridge));
    assert_eq!(work.join_unions, 1, "bridging A, B, and C must run one batched union: {work:?}");
    let st = model.state();
    assert_eq!(st.bodies.len(), 1);
    assert_eq!(st.bodies[0].name, "A");
    assert!((volume(&model, "A") - (before_sum + 720.0)).abs() < 1e-4, "{}", volume(&model, "A"));
    assert_eq!(st.threads.len(), 1);
    assert_eq!(st.threads[0].body, "A", "thread on absorbed B must move to A");
    assert!((0..st.bodies[0].body.face_count()).all(|i| crate::naming::face_name_exact(&st.bodies[0], i)));

    // A chain of two overlapping tools in one pattern feature: copy 1 extends A, copy 2 meets
    // copy 1 and B (without touching A's base body), so both merge A and B into one body.
    let mut doc = Document::new("chained bridge");
    block(&mut doc, "A", Vec3::new(0.0, 0.0, 0.0), [10.0, 10.0, 10.0]);
    block(&mut doc, "B", Vec3::new(26.0, 0.0, 0.0), [10.0, 10.0, 10.0]);
    let seed = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(8.0, 2.0, 2.0)),
                length: "8".into(),
                width: "6".into(),
                height: "6".into(),
                operation: Operation::Join,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let pattern: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "pattern",
        "features": [seed],
        "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": "3", "spacing1": "6"},
    }))
    .unwrap();
    let pat = doc.add_feature(pattern, None).unwrap();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.result(pat).is_some_and(|r| r.error.is_none()), "{:?}", model.result(pat));
    assert_eq!(work.join_unions, 1, "chained bridge merges A, queued copy, bridging copy, and B in one union: {work:?}");
    let st = model.state();
    assert_eq!(st.bodies.len(), 1);
    assert_eq!(st.bodies[0].name, "A");
    assert!((volume(&model, "A") - 2576.0).abs() < 1e-4, "{}", volume(&model, "A"));
}

/// Multi-target join fast-paths apart tools that miss every target via `union_all_apart`, and
/// batches multiple tools hitting one target while keeping a sheet metal body's identity intact.
#[test]
fn multi_target_join_batches_same_target_apart_tools_and_keeps_sheet_identity() {
    // Four apart bosses that miss both A and B fall back to A and join without any kernel union.
    let mut doc = Document::new("apart fallback");
    block(&mut doc, "A", Vec3::new(0.0, 0.0, 0.0), [10.0, 10.0, 10.0]);
    block(&mut doc, "B", Vec3::new(0.0, 30.0, 0.0), [10.0, 10.0, 10.0]);
    let mut model = Model::new();
    model.evaluate(&doc);

    let apart_rects = [(40.0, 0.0, 4.0, 4.0), (50.0, 0.0, 4.0, 4.0), (60.0, 0.0, 4.0, 4.0), (70.0, 0.0, 4.0, 4.0)];
    let extrude = join_rects(&mut doc, &apart_rects, 4.0);
    let work = counted(|| model.evaluate(&doc));
    assert!(model.result(extrude).is_some_and(|r| r.error.is_none()), "{:?}", model.result(extrude));
    assert_eq!(work.joined_apart, 1, "apart fallback tools must join without intersection work: {work:?}");
    assert_eq!(work.join_unions, 0, "{work:?}");
    let st = model.state();
    assert_eq!(st.body("A").unwrap().body.lumps().unwrap().len(), 5);
    assert!((volume(&model, "A") - 1256.0).abs() < 1e-6, "{}", volume(&model, "A"));
    assert_eq!(st.body("B").unwrap().body.lumps().unwrap().len(), 1);
    assert!((volume(&model, "B") - 1000.0).abs() < 1e-6, "{}", volume(&model, "B"));

    // Sheet metal identity rule: multiple tools meeting A (including one reaching across a sheet
    // metal body) batch into A without absorbing the sheet.
    let mut doc = Document::new("sheet kept");
    block(&mut doc, "A", Vec3::new(0.0, 0.0, 0.0), [20.0, 20.0, 10.0]);
    flat_sheet(&mut doc, Vec2::new(25.0, 0.0), 20.0, 20.0);
    let mut model = Model::new();
    model.evaluate(&doc);
    let sheets = sheet_bodies(&model);
    assert_eq!(sheets.len(), 1);
    let sheet_name = sheets[0].clone();
    let sheet_vol = volume(&model, &sheet_name);

    let rects = [(2.0, 2.0, 4.0, 4.0), (10.0, 2.0, 4.0, 4.0), (18.0, 12.0, 10.0, 4.0)];
    let extrude = join_rects(&mut doc, &rects, 14.0);
    let work = counted(|| model.evaluate(&doc));
    assert!(model.result(extrude).is_some_and(|r| r.error.is_none()), "{:?}", model.result(extrude));
    assert_eq!(work.join_unions, 1, "all three tools joining A must batch into one union: {work:?}");
    assert_eq!(sheet_bodies(&model), vec![sheet_name.clone()]);
    assert_eq!(model.state().bodies.len(), 2);
    assert!((volume(&model, "A") - 4608.0).abs() < 1e-4, "{}", volume(&model, "A"));
    assert!((volume(&model, &sheet_name) - sheet_vol).abs() < 1e-6, "{}", volume(&model, &sheet_name));
}

/// Snapshot of a model's evaluated state for verifying cached incremental replay matches a cold
/// `no_cache` evaluation identically (bodies, volume, exact bounds via `m.bbox`, face counts, face
/// names, cosmetic threads, body counter, and resolved named face points).
fn full_eval_snapshot(model: &Model) -> (Vec<(String, u64, i64, [i64; 6], usize, Vec<String>)>, Vec<ThreadInfo>, usize, Vec<(u64, Vec<[u64; 3]>)>) {
    let st = model.state();
    let bodies = st
        .bodies
        .iter()
        .map(|b| {
            let m = kernel::measure(&b.body).unwrap();
            let vol = (m.volume * 1e6).round() as i64;
            let bb = [
                (m.bbox.min.x * 1e6).round() as i64,
                (m.bbox.min.y * 1e6).round() as i64,
                (m.bbox.min.z * 1e6).round() as i64,
                (m.bbox.max.x * 1e6).round() as i64,
                (m.bbox.max.y * 1e6).round() as i64,
                (m.bbox.max.z * 1e6).round() as i64,
            ];
            (b.name.clone(), b.component, vol, bb, b.body.face_count(), (*crate::naming::face_names(b)).clone())
        })
        .collect();
    let named_faces =
        st.named_faces.iter().map(|(&id, pts)| (id, pts.iter().map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect())).collect();
    (bodies, st.threads.clone(), st.body_counter, named_faces)
}

fn cold_model(doc: &Document) -> Model {
    let mut fresh = Model::new();
    fresh.no_cache = true;
    fresh.evaluate(doc);
    fresh
}

/// Editing, adding, or deleting an unrelated earlier component or body must skip recomputing
/// downstream modeled threads — both grouped body-qualified threads with `face_names` and legacy
/// threads without `target_bodies`, in-session and on the first edit after opening a saved design.
/// Editing a threaded body or moving an unread body to overlap it must recompute cleanly and stay
/// identical to a cold evaluation.
#[test]
fn unrelated_earlier_edits_and_deletes_skip_downstream_modeled_threads() {
    let mut doc = Document::new("modeled thread cache");
    doc.set_param("A_h", "10 mm", None, None).unwrap();
    doc.set_param("B_len", "4 mm", None, None).unwrap();

    let comp_a = doc.add_component(Some("PartA"), 0).unwrap();
    let box_a = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(0.0, 0.0, 0.0)),
                length: "10".into(),
                width: "10".into(),
                height: "A_h".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("BlockA"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(box_a).unwrap();
        f.component = comp_a;
        f.body_names = vec!["BlockA".into()];
    }

    // Component B at x = 60..90: a plate with 4 M6 shafts and a grouped modeled Thread with
    // explicit target_bodies and stored face_names.
    let comp_b = doc.add_component(Some("PartB"), 0).unwrap();
    let plate_b = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(60.0, -15.0, 0.0)),
                length: "30".into(),
                width: "30".into(),
                height: "2".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("PlateB"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(plate_b).unwrap();
        f.component = comp_b;
        f.body_names = vec!["PlateB".into()];
    }
    let mut b_faces = Vec::new();
    for (x, y) in [(67.0, -8.0), (83.0, -8.0), (67.0, 8.0), (83.0, 8.0)] {
        let shaft = doc
            .add_feature(
                FeatureKind::Cylinder {
                    base: point_expr(Vec3::new(x, y, 2.0)),
                    axis: crate::dir_expr(Vec3::Z),
                    radius: "3".into(),
                    height: "B_len".into(),
                    operation: Operation::Join,
                    references: Vec::new(),
                },
                None,
            )
            .unwrap();
        doc.feature_mut(shaft).unwrap().component = comp_b;
        b_faces.push(FacePick(Vec3::new(x + 3.0, y, 5.0)));
    }
    let mut b_thread_kind = marking(b_faces.remove(0).0);
    if let FeatureKind::Thread { additional_faces, modeled, designation, target_bodies, continuous_flanks, .. } = &mut b_thread_kind {
        *additional_faces = b_faces;
        *modeled = true;
        *designation = Some("M6x0.75".into());
        *target_bodies = vec!["PlateB".into(); 4];
        *continuous_flanks = true;
    }
    // Capture face_names on PlateB before adding the thread, as the command does.
    let mut seed = Model::new();
    seed.evaluate(&doc);
    assert!(seed.results.iter().all(|r| r.error.is_none()), "{:?}", seed.results.iter().find(|r| r.error.is_some()));
    let b_face_names = face_point_names(&doc, &seed.state(), &b_thread_kind, comp_b).unwrap();
    assert!(b_face_names.iter().all(|n| !n.is_empty()), "{b_face_names:?}");
    let thread_b = doc.add_feature(b_thread_kind, Some("ThreadB")).unwrap();
    {
        let f = doc.feature_mut(thread_b).unwrap();
        f.component = comp_b;
        f.face_names = b_face_names;
    }

    // Component C at x = 140..160: a single shaft with a legacy modeled Thread (empty target_bodies).
    let comp_c = doc.add_component(Some("PartC"), 0).unwrap();
    let shaft_c = doc
        .add_feature(
            FeatureKind::Cylinder {
                base: point_expr(Vec3::new(150.0, 0.0, 0.0)),
                axis: crate::dir_expr(Vec3::Z),
                radius: "3".into(),
                height: "4".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            Some("ShaftC"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(shaft_c).unwrap();
        f.component = comp_c;
        f.body_names = vec!["ShaftC".into()];
    }
    let mut c_thread_kind = marking(Vec3::new(153.0, 0.0, 2.0));
    if let FeatureKind::Thread { modeled, designation, continuous_flanks, .. } = &mut c_thread_kind {
        *modeled = true;
        *designation = Some("M6x0.75".into());
        *continuous_flanks = true;
    }
    let thread_c = doc.add_feature(c_thread_kind, Some("ThreadC")).unwrap();
    doc.feature_mut(thread_c).unwrap().component = comp_c;

    let mut model = Model::new();
    let initial = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert!(initial.thread_cuts >= 2, "initial evaluation cuts both modeled threads: {initial:?}");

    let saved = model.saved(&doc).unwrap();
    let reopened = Model::adopt(&doc, &saved).unwrap();

    // 1. Unrelated earlier edit (PartA height): only BlockA recomputes; zero thread cuts.
    doc.set_param("A_h", "14 mm", None, None).unwrap();
    let expected = full_eval_snapshot(&cold_model(&doc));
    for (what, mut candidate) in [("in-session", model.clone()), ("opened", reopened)] {
        let work = counted(|| candidate.evaluate(&doc));
        assert!(candidate.results.iter().all(|r| r.error.is_none()), "{what}");
        assert_eq!(work.thread_cuts, 0, "{what}: unrelated edit must not recut threads: {work:?}");
        assert_eq!(candidate.last_recomputed, 1, "{what}: only BlockA should recompute");
        assert_eq!(full_eval_snapshot(&candidate), expected, "{what}: cached replay must match cold eval");
    }
    model.evaluate(&doc);

    // 2. Deleting unrelated earlier PartA: zero features recomputed, zero thread cuts.
    let mut without_a = doc.clone();
    without_a.remove_component_tree(comp_a).unwrap();
    let work = counted(|| model.evaluate(&without_a));
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(work.thread_cuts, 0, "deleting PartA must not recut downstream threads: {work:?}");
    assert_eq!(model.last_recomputed, 0, "deleting PartA must recompute zero features");
    assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&without_a)));

    // 3. Adding an unrelated earlier component before PartB & PartC: only the new box recomputes.
    let mut with_d = without_a.clone();
    let comp_d = with_d.add_component(Some("PartD"), 0).unwrap();
    let box_d = with_d
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(-80.0, 0.0, 0.0)),
                length: "10".into(),
                width: "10".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("BlockD"),
        )
        .unwrap();
    {
        let f = with_d.feature_mut(box_d).unwrap();
        f.component = comp_d;
        f.body_names = vec!["BlockD".into()];
    }
    with_d.features.rotate_right(1);
    let work = counted(|| model.evaluate(&with_d));
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(work.thread_cuts, 0, "adding far PartD must not recut downstream threads: {work:?}");
    assert_eq!(model.last_recomputed, 1, "only BlockD should recompute");
    assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&with_d)));

    // 4. Soundness: editing PartB's shaft height must recompute PartB's thread (while PartC stays cached).
    let mut edited_b = doc.clone();
    model.evaluate(&edited_b);
    edited_b.set_param("B_len", "5 mm", None, None).unwrap();
    let work = counted(|| model.evaluate(&edited_b));
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(work.thread_cuts, 1, "only PartB's grouped thread should recut: {work:?}");
    assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&edited_b)));

    // 5. Soundness: adding an unread body overlapping PartB must invalidate PartB's geometric
    //    face-naming clearance and match a cold evaluation identically.
    let mut overlapping = doc.clone();
    model.evaluate(&overlapping);
    let comp_o = overlapping.add_component(Some("Overlap"), 0).unwrap();
    let box_o = overlapping
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(62.0, -12.0, 0.0)),
                length: "26".into(),
                width: "24".into(),
                height: "6".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("OverlapBlock"),
        )
        .unwrap();
    {
        let f = overlapping.feature_mut(box_o).unwrap();
        f.component = comp_o;
        f.body_names = vec!["OverlapBlock".into()];
    }
    overlapping.features.rotate_right(1);
    let work = counted(|| model.evaluate(&overlapping));
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(work.thread_cuts, 1, "overlapping unread body must invalidate PartB's thread clearance: {work:?}");
    assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&overlapping)));
}

/// Cosmetic threads (both body-qualified with `face_names` and legacy) and patterns of cosmetic
/// threads must stay cached across unrelated earlier edits and deletes — both in-session and after
/// opening a saved design — while recomputing when an unrelated body moves into a legacy thread's
/// cylinder reach.
#[test]
fn unrelated_earlier_edits_keep_downstream_cosmetic_threads_and_pattern_cached() {
    let mut doc = Document::new("cosmetic thread cache");
    doc.set_param("A_x", "0 mm", None, None).unwrap();

    let comp_a = doc.add_component(Some("PartA"), 0).unwrap();
    let box_a = doc
        .add_feature(
            FeatureKind::Cylinder {
                base: [Expr::from("A_x"), Expr::from("0"), Expr::from("0")],
                axis: crate::dir_expr(Vec3::Z),
                radius: "3".into(),
                height: "8".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            Some("PinA"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(box_a).unwrap();
        f.component = comp_a;
        f.body_names = vec!["PinA".into()];
    }

    // Component B at x = 60: plate with two bosses, a body-qualified cosmetic Thread on the first
    // boss with stored face_names, and a rectangular Pattern copying that Thread onto the second.
    let comp_b = doc.add_component(Some("PartB"), 0).unwrap();
    let plate_b = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(50.0, -10.0, 0.0)),
                length: "30".into(),
                width: "20".into(),
                height: "2".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("PlateB"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(plate_b).unwrap();
        f.component = comp_b;
        f.body_names = vec!["PlateB".into()];
    }
    for x in [58.0, 72.0] {
        let boss = doc
            .add_feature(
                FeatureKind::Cylinder {
                    base: point_expr(Vec3::new(x, 0.0, 2.0)),
                    axis: crate::dir_expr(Vec3::Z),
                    radius: "3".into(),
                    height: "6".into(),
                    operation: Operation::Join,
                    references: Vec::new(),
                },
                None,
            )
            .unwrap();
        doc.feature_mut(boss).unwrap().component = comp_b;
    }
    let mut b_thread_kind = marking(Vec3::new(61.0, 0.0, 5.0));
    if let FeatureKind::Thread { target_bodies, .. } = &mut b_thread_kind {
        *target_bodies = vec!["PlateB".into()];
    }
    let mut seed = Model::new();
    seed.evaluate(&doc);
    let b_face_names = face_point_names(&doc, &seed.state(), &b_thread_kind, comp_b).unwrap();
    assert_eq!(b_face_names.len(), 1);
    assert!(!b_face_names[0].is_empty());
    let thread_b = doc.add_feature(b_thread_kind, Some("CosmeticB")).unwrap();
    {
        let f = doc.feature_mut(thread_b).unwrap();
        f.component = comp_b;
        f.face_names = b_face_names;
    }
    let pattern_b = doc
        .add_feature(
            FeatureKind::Pattern {
                body_name_template: None,
                body_name_start: None,
                features: vec![FeatureId(thread_b)],
                pattern: PatternKind::Rectangular {
                    reference1: None,
                    reference2: None,
                    dir1: Dir(Vec3::X),
                    count1: "2".into(),
                    spacing1: "14".into(),
                    dir2: None,
                    count2: None,
                    spacing2: None,
                    skip: Vec::new(),
                    skip_members: Vec::new(),
                    alignment: solidcraft_sketch::PatternAlignment::Right,
                    alignment2: Default::default(),
                    reversed: false,
                    reversed2: false,
                    distance1: Default::default(),
                    distance2: Default::default(),
                    extent1: None,
                    extent2: None,
                    copy_at_end1: false,
                    copy_at_end2: false,
                    spacing_list1: Vec::new(),
                    spacing_list2: Vec::new(),
                },
                bodies: Vec::new(),
                placements: Vec::new(),
                components: Vec::new(),
                occurrences: Vec::new(),
                seeds: Vec::new(),
                join: false,
                blend_copies_together: false,
            },
            Some("PatternB"),
        )
        .unwrap();
    doc.feature_mut(pattern_b).unwrap().component = comp_b;

    // Component C at x = 140: legacy cosmetic thread without target_bodies.
    let comp_c = doc.add_component(Some("PartC"), 0).unwrap();
    let pin_c = doc
        .add_feature(
            FeatureKind::Cylinder {
                base: point_expr(Vec3::new(140.0, 0.0, 0.0)),
                axis: crate::dir_expr(Vec3::Z),
                radius: "3".into(),
                height: "8".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            Some("PinC"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(pin_c).unwrap();
        f.component = comp_c;
        f.body_names = vec!["PinC".into()];
    }
    let thread_c = doc.add_feature(marking(Vec3::new(143.0, 0.0, 4.0)), Some("CosmeticC")).unwrap();
    doc.feature_mut(thread_c).unwrap().component = comp_c;

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert_eq!(model.state().threads.len(), 3);

    let reopened = Model::adopt(&doc, &model.saved(&doc).unwrap()).unwrap();

    // 1. Editing PinA away from B & C: only PinA recomputes; zero cylinder searches.
    doc.set_param("A_x", "5 mm", None, None).unwrap();
    let expected = full_eval_snapshot(&cold_model(&doc));
    for (what, mut candidate) in [("in-session", model.clone()), ("opened", reopened)] {
        let work = counted(|| candidate.evaluate(&doc));
        assert!(candidate.results.iter().all(|r| r.error.is_none()), "{what}");
        assert_eq!(work.cylinder_search, 0, "{what}: unrelated edit must skip cosmetic threads: {work:?}");
        assert_eq!(candidate.last_recomputed, 1, "{what}: only PinA should recompute");
        assert_eq!(full_eval_snapshot(&candidate), expected, "{what}");
    }
    model.evaluate(&doc);

    // 2. Deleting PartA: zero features recomputed, all 3 cosmetic threads preserved identically.
    let mut without_a = doc.clone();
    without_a.remove_component_tree(comp_a).unwrap();
    let work = counted(|| model.evaluate(&without_a));
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(work.cylinder_search, 0, "{work:?}");
    assert_eq!(model.last_recomputed, 0);
    assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&without_a)));

    // 3. Soundness: moving PinA right onto Component C's legacy pick must invalidate CosmeticC.
    doc.set_param("A_x", "140 mm", None, None).unwrap();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert!(model.last_recomputed >= 2, "PinA and legacy CosmeticC must recompute when PinA enters reach");
    assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&doc)));
}

/// Independent downstream Shell (with `face_names`), Scale, Mirror of bodies, OffsetFace (with
/// `face_names`), Fillet, and Pattern of Extrude must stay cached across unrelated earlier edits
/// and component deletes (in-session and after `Model::adopt`), and recompute when their own
/// inputs change.
#[test]
fn unrelated_earlier_edits_keep_downstream_shell_scale_mirror_and_extrude_pattern_cached() {
    let mut doc = Document::new("multi-feature independent cache");
    doc.set_param("A_h", "10 mm", None, None).unwrap();
    doc.set_param("B_w", "20 mm", None, None).unwrap();

    let comp_a = doc.add_component(Some("PartA"), 0).unwrap();
    let box_a = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(0.0, 0.0, 0.0)),
                length: "10".into(),
                width: "10".into(),
                height: "A_h".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("BlockA"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(box_a).unwrap();
        f.component = comp_a;
        f.body_names = vec!["BlockA".into()];
    }

    // Component B at x = 40: box -> Shell (with face_names) -> Scale -> Mirror of body.
    let comp_b = doc.add_component(Some("PartB"), 0).unwrap();
    let box_b = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(40.0, 0.0, 0.0)),
                length: "B_w".into(),
                width: "20".into(),
                height: "12".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("BlockB"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(box_b).unwrap();
        f.component = comp_b;
        f.body_names = vec!["BlockB".into()];
    }
    let shell_kind = FeatureKind::Shell {
        faces: vec![FacePick(Vec3::new(50.0, 10.0, 12.0))],
        thickness: "2".into(),
        body: Some("BlockB".into()),
        direction: String::new(),
        tangent_chain: false,
    };
    let mut seed = Model::new();
    seed.evaluate(&doc);
    let shell_names = face_point_names(&doc, &seed.state(), &shell_kind, comp_b).unwrap();
    assert_eq!(shell_names.len(), 1);
    assert!(!shell_names[0].is_empty());
    let shell_b = doc.add_feature(shell_kind, Some("ShellB")).unwrap();
    {
        let f = doc.feature_mut(shell_b).unwrap();
        f.component = comp_b;
        f.face_names = shell_names;
    }
    let scale_b = doc
        .add_feature(
            FeatureKind::Scale {
                body_features: Vec::new(),
                bodies: vec!["BlockB".into()],
                origin: Position(Vec3::ZERO),
                about: Some(ScaleAbout::Centre),
                factor: "1.1".into(),
                factors: None,
                keeps_thread_records: false,
            },
            Some("ScaleB"),
        )
        .unwrap();
    doc.feature_mut(scale_b).unwrap().component = comp_b;
    let mirror_b = doc
        .add_feature(
            FeatureKind::Mirror {
                features: Vec::new(),
                plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XZ".into() }), distance: "10 mm".into() },
                bodies: vec!["BlockB".into()],
                combine: false,
                placements: Vec::new(),
            },
            Some("MirrorB"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(mirror_b).unwrap();
        f.component = comp_b;
        f.body_names = vec!["BlockB_Mirror".into()];
    }

    // Component C at x = 100: plate -> Sketch -> Extrude cut -> Pattern of Extrude -> OffsetFace
    // (with face_names) -> Fillet.
    let comp_c = doc.add_component(Some("PartC"), 0).unwrap();
    let plate_c = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(100.0, 0.0, 0.0)),
                length: "40".into(),
                width: "20".into(),
                height: "8".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("PlateC"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(plate_c).unwrap();
        f.component = comp_c;
        f.body_names = vec!["PlateC".into()];
    }
    let mut sk = Sketch::new();
    let p = [Vec2::new(106.0, 7.0), Vec2::new(112.0, 7.0), Vec2::new(112.0, 13.0), Vec2::new(106.0, 13.0)].map(|q| sk.add_point(q, None).unwrap());
    for k in 0..4 {
        sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
    }
    let sketch_c = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("SketchC")).unwrap();
    doc.feature_mut(sketch_c).unwrap().component = comp_c;
    let cut_c = doc
        .add_feature(
            FeatureKind::Extrude {
                target_features: Vec::new(),
                thin: None,
                sketch: SketchId(sketch_c),
                profiles: ProfileSel::All,
                extent: serde_json::from_value(serde_json::json!({"distance": "10"})).unwrap(),
                operation: Operation::Cut,
                targets: vec!["PlateC".into()],
            },
            Some("CutC"),
        )
        .unwrap();
    doc.feature_mut(cut_c).unwrap().component = comp_c;
    let pat_c = doc
        .add_feature(
            FeatureKind::Pattern {
                body_name_template: None,
                body_name_start: None,
                features: vec![FeatureId(cut_c)],
                pattern: PatternKind::Rectangular {
                    reference1: None,
                    reference2: None,
                    dir1: Dir(Vec3::X),
                    count1: "2".into(),
                    spacing1: "16".into(),
                    dir2: None,
                    count2: None,
                    spacing2: None,
                    skip: Vec::new(),
                    skip_members: Vec::new(),
                    alignment: solidcraft_sketch::PatternAlignment::Right,
                    alignment2: Default::default(),
                    reversed: false,
                    reversed2: false,
                    distance1: Default::default(),
                    distance2: Default::default(),
                    extent1: None,
                    extent2: None,
                    copy_at_end1: false,
                    copy_at_end2: false,
                    spacing_list1: Vec::new(),
                    spacing_list2: Vec::new(),
                },
                bodies: Vec::new(),
                placements: Vec::new(),
                components: Vec::new(),
                occurrences: Vec::new(),
                seeds: Vec::new(),
                join: false,
                blend_copies_together: false,
            },
            Some("PatternC"),
        )
        .unwrap();
    doc.feature_mut(pat_c).unwrap().component = comp_c;
    let offset_kind =
        FeatureKind::OffsetFace { faces: vec![FacePick(Vec3::new(140.0, 10.0, 4.0))], distance: "2".into(), body: Some("PlateC".into()) };
    seed.evaluate(&doc);
    let offset_names = face_point_names(&doc, &seed.state(), &offset_kind, comp_c).unwrap();
    assert_eq!(offset_names.len(), 1);
    assert!(!offset_names[0].is_empty());
    let offset_c = doc.add_feature(offset_kind, Some("OffsetC")).unwrap();
    {
        let f = doc.feature_mut(offset_c).unwrap();
        f.component = comp_c;
        f.face_names = offset_names;
    }
    let fillet_c = doc
        .add_feature(
            FeatureKind::Fillet {
                faces: Vec::new(),
                edges: vec![Position(Vec3::new(100.0, 10.0, 8.0))],
                radius: "1".into(),
                body: Some("PlateC".into()),
                style: Default::default(),
                fit: Default::default(),
                corner: Default::default(),
                setbacks: Vec::new(),
                turn: Default::default(),
                tangent_chain: false,
                edge_radii: Vec::new(),
                overflow: crate::FilletOverflow::RollPast,
            },
            Some("FilletC"),
        )
        .unwrap();
    doc.feature_mut(fillet_c).unwrap().component = comp_c;

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));

    let reopened = Model::adopt(&doc, &model.saved(&doc).unwrap()).unwrap();

    // 1. Unrelated edit to PartA: only BlockA recomputes; zero blends or downstream work.
    doc.set_param("A_h", "16 mm", None, None).unwrap();
    let expected = full_eval_snapshot(&cold_model(&doc));
    for (what, mut candidate) in [("in-session", model.clone()), ("opened", reopened)] {
        let work = counted(|| candidate.evaluate(&doc));
        assert!(candidate.results.iter().all(|r| r.error.is_none()), "{what}");
        assert_eq!(work.blends, 0, "{what}: unrelated edit must skip FilletC: {work:?}");
        assert_eq!(candidate.last_recomputed, 1, "{what}: only BlockA should recompute");
        assert_eq!(full_eval_snapshot(&candidate), expected, "{what}");
    }
    model.evaluate(&doc);

    // 2. Deleting PartA: zero features recomputed across all of PartB and PartC.
    let mut without_a = doc.clone();
    without_a.remove_component_tree(comp_a).unwrap();
    let work = counted(|| model.evaluate(&without_a));
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(work.blends, 0, "{work:?}");
    assert_eq!(model.last_recomputed, 0, "deleting PartA must recompute zero features");
    assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&without_a)));

    // 3. Soundness: editing PartB's width recomputes BlockB + ShellB + ScaleB + MirrorB (4
    //    features) while leaving PartC's entire chain cached!
    model.evaluate(&doc);
    doc.set_param("B_w", "24 mm", None, None).unwrap();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(work.blends, 0, "editing PartB must keep PartC's Fillet cached: {work:?}");
    assert_eq!(model.last_recomputed, 4, "BlockB, ShellB, ScaleB, MirrorB should recompute");
    assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&doc)));
}

/// Editing a sketch line referenced via `AxisRef::SketchLine` from another sketch (either in the
/// same component or in another component) — or moving that other component — must invalidate both
/// the dependent `Revolve` and a `Pattern` of that `Revolve`, while unrelated earlier edits still
/// keep same-component `Revolve` and `Pattern` features cached.
#[test]
fn editing_external_sketch_line_axis_invalidates_revolve_and_pattern_cache() {
    let rect_sketch = |x0: f64, y0: f64, w: f64, h: f64| {
        let mut sk = Sketch::new();
        let p = [Vec2::new(x0, y0), Vec2::new(x0 + w, y0), Vec2::new(x0 + w, y0 + h), Vec2::new(x0, y0 + h)].map(|q| sk.add_point(q, None).unwrap());
        for k in 0..4 {
            sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
        }
        sk
    };
    let axis_sketch = |x: f64| {
        let mut sk = Sketch::new();
        let a = sk.add_point(Vec2::new(x, 0.0), None).unwrap();
        let b = sk.add_point(Vec2::new(x, 10.0), None).unwrap();
        let line = sk.add_line_pts(a, b, None).unwrap();
        let id = sk.curves[line].id.clone();
        (sk, id)
    };
    let rect_pattern = |src: u64| FeatureKind::Pattern {
        body_name_template: None,
        body_name_start: None,
        features: vec![FeatureId(src)],
        pattern: PatternKind::Rectangular {
            reference1: None,
            reference2: None,
            dir1: Dir(Vec3::Y),
            count1: "2".into(),
            spacing1: "12".into(),
            dir2: None,
            count2: None,
            spacing2: None,
            skip: Vec::new(),
            skip_members: Vec::new(),
            alignment: solidcraft_sketch::PatternAlignment::Right,
            alignment2: Default::default(),
            reversed: false,
            reversed2: false,
            distance1: Default::default(),
            distance2: Default::default(),
            extent1: None,
            extent2: None,
            copy_at_end1: false,
            copy_at_end2: false,
            spacing_list1: Vec::new(),
            spacing_list2: Vec::new(),
        },
        bodies: Vec::new(),
        placements: Vec::new(),
        components: Vec::new(),
        occurrences: Vec::new(),
        seeds: Vec::new(),
        join: false,
        blend_copies_together: false,
    };

    // 1. Same-component external axis sketch: unrelated edit stays cached; editing axis sketch
    //    invalidates both Revolve and Pattern of Revolve.
    let mut doc = Document::new("revolve same-component external axis");
    doc.set_param("A_h", "10 mm", None, None).unwrap();
    let comp_a = doc.add_component(Some("PartA"), 0).unwrap();
    let box_a = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "10".into(),
                width: "10".into(),
                height: "A_h".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("BlockA"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(box_a).unwrap();
        f.component = comp_a;
        f.body_names = vec!["BlockA".into()];
    }

    let comp_b = doc.add_component(Some("PartB"), 0).unwrap();
    let (sk_axis_b, axis_b_curve) = axis_sketch(50.0);
    let axis_b = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk_axis_b }, Some("AxisB")).unwrap();
    doc.feature_mut(axis_b).unwrap().component = comp_b;
    let prof_b = doc
        .add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: rect_sketch(60.0, 0.0, 4.0, 6.0) }, Some("ProfB"))
        .unwrap();
    doc.feature_mut(prof_b).unwrap().component = comp_b;
    let rev_b = doc
        .add_feature(
            FeatureKind::Revolve {
                target_features: Vec::new(),
                sketch: SketchId(prof_b),
                profiles: ProfileSel::All,
                axis: AxisRef::SketchLine { curve: axis_b_curve, sketch: Some(axis_b) },
                angle: "180 deg".into(),
                operation: Operation::NewBody,
                targets: Vec::new(),
                angle2: None,
                symmetric: false,
                convention: Default::default(),
                join_profile_arcs: false,
                join_profile_curves: false,
                to: None,
                to_ref: None,
            },
            Some("RevB"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(rev_b).unwrap();
        f.component = comp_b;
        f.body_names = vec!["RevB".into()];
    }
    let pat_b = doc.add_feature(rect_pattern(rev_b), Some("PatB")).unwrap();
    {
        let f = doc.feature_mut(pat_b).unwrap();
        f.component = comp_b;
        f.body_names = vec!["RevB_Copy".into()];
    }

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&doc)));

    // Unrelated edit to PartA keeps RevolveB and PatB cached.
    doc.set_param("A_h", "14 mm", None, None).unwrap();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(model.last_recomputed, 1, "only BlockA should recompute on unrelated edit");
    let before_axis_edit = full_eval_snapshot(&model);
    assert_eq!(before_axis_edit, full_eval_snapshot(&cold_model(&doc)));

    // Moving the axis line in AxisB must invalidate both RevB and PatB.
    if let FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(axis_b).unwrap().kind {
        for pt in &mut sketch.points {
            pt.pos.x -= 3.0;
        }
    }
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert!(model.last_recomputed >= 3, "AxisB, RevB, and PatB must recompute: {}", model.last_recomputed);
    let after_axis_edit = full_eval_snapshot(&model);
    assert_ne!(after_axis_edit, before_axis_edit, "moving external axis line must change revolved geometry");
    assert_eq!(after_axis_edit, full_eval_snapshot(&cold_model(&doc)));

    // 2. Cross-component external axis sketch: both editing the axis sketch and moving its owning
    //    component must invalidate Revolve and Pattern of Revolve.
    let mut doc = Document::new("revolve cross-component external axis");
    let comp_axis = doc.add_component(Some("PartAxis"), 0).unwrap();
    let (sk_axis_c, axis_c_curve) = axis_sketch(110.0);
    let axis_c = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk_axis_c }, Some("AxisC")).unwrap();
    doc.feature_mut(axis_c).unwrap().component = comp_axis;

    let comp_c = doc.add_component(Some("PartC"), 0).unwrap();
    let prof_c = doc
        .add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: rect_sketch(120.0, 0.0, 4.0, 6.0) }, Some("ProfC"))
        .unwrap();
    doc.feature_mut(prof_c).unwrap().component = comp_c;
    let rev_c = doc
        .add_feature(
            FeatureKind::Revolve {
                target_features: Vec::new(),
                sketch: SketchId(prof_c),
                profiles: ProfileSel::All,
                axis: AxisRef::SketchLine { curve: axis_c_curve, sketch: Some(axis_c) },
                angle: "180 deg".into(),
                operation: Operation::NewBody,
                targets: Vec::new(),
                angle2: None,
                symmetric: false,
                convention: Default::default(),
                join_profile_arcs: false,
                join_profile_curves: false,
                to: None,
                to_ref: None,
            },
            Some("RevC"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(rev_c).unwrap();
        f.component = comp_c;
        f.body_names = vec!["RevC".into()];
    }
    let pat_c = doc.add_feature(rect_pattern(rev_c), Some("PatC")).unwrap();
    {
        let f = doc.feature_mut(pat_c).unwrap();
        f.component = comp_c;
        f.body_names = vec!["RevC_Copy".into()];
    }

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    let initial_c = full_eval_snapshot(&model);
    assert_eq!(initial_c, full_eval_snapshot(&cold_model(&doc)));

    // Editing the axis line in another component invalidates both RevC and PatC.
    if let FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(axis_c).unwrap().kind {
        for pt in &mut sketch.points {
            pt.pos.x -= 2.0;
        }
    }
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert!(model.last_recomputed >= 3, "AxisC, RevC, and PatC must recompute: {}", model.last_recomputed);
    let edited_c = full_eval_snapshot(&model);
    assert_ne!(edited_c, initial_c);
    assert_eq!(edited_c, full_eval_snapshot(&cold_model(&doc)));

    // Moving the component that owns AxisC also invalidates both RevC and PatC.
    place(&mut doc, comp_axis, rigid(Vec3::new(-3.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert!(model.last_recomputed >= 2, "RevC and PatC must recompute when PartAxis moves: {}", model.last_recomputed);
    let moved_c = full_eval_snapshot(&model);
    assert_ne!(moved_c, edited_c);
    assert_eq!(moved_c, full_eval_snapshot(&cold_model(&doc)));
}

/// A hollow rectangular tube (outer `w` x `h`, wall thickness `wall`, length `len`, centred on X
/// and Y, standing on Z = 0..`h`), open at both X ends.
fn hollow_tube(doc: &mut Document, len: f64, w: f64, h: f64, wall: f64) {
    let outer = FeatureKind::Box {
        corner: point_expr(Vec3::new(-len / 2.0, -w / 2.0, 0.0)),
        length: len.to_string().into(),
        width: w.to_string().into(),
        height: h.to_string().into(),
        operation: Operation::NewBody,
        centred: false,
        turn: None,
    };
    doc.add_feature(outer, Some("Tube")).unwrap();
    let cavity = FeatureKind::Box {
        corner: point_expr(Vec3::new(-len / 2.0 - 1.0, -w / 2.0 + wall, wall)),
        length: (len + 2.0).to_string().into(),
        width: (w - 2.0 * wall).to_string().into(),
        height: (h - 2.0 * wall).to_string().into(),
        operation: Operation::Cut,
        centred: false,
        turn: None,
    };
    doc.add_feature(cavity, Some("Cavity")).unwrap();
}

/// A multi-point hole with 2..7 apart sketch points cuts all of them in one boolean without
/// tessellating the body's display mesh, and leaves the same volume, faces and names as cutting
/// them one by one.
#[test]
fn a_multi_point_hole_with_fewer_than_eight_points_cuts_at_once() {
    let run = |limit: usize| {
        super::JOINED_TOOLS_LIMIT.with(|l| l.set(limit));
        let mut doc = Document::new("six holes");
        block(&mut doc, "Plate", Vec3::new(0.0, 0.0, 0.0), [100.0, 40.0, 4.0]);
        let mut sk = Sketch::new();
        let ids: Vec<String> = (0..6)
            .map(|i| {
                let idx = sk.add_point(Vec2::new(10.0 + 15.0 * i as f64, 20.0), None).unwrap();
                sk.points[idx].id.clone()
            })
            .collect();
        let top = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "4 mm".into() };
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: top, sketch: sk }, Some("Points")).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let hole_kind: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "hole", "position": [0, 0, 0], "direction": [0, 0, -1], "diameter": "5",
            "points": {"sketch": sketch, "ids": ids},
        }))
        .unwrap();
        doc.add_feature(hole_kind, Some("Holes")).unwrap();
        let work = counted(|| model.evaluate(&doc));
        super::JOINED_TOOLS_LIMIT.with(|l| l.set(super::MAX_JOINED_TOOLS));
        assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
        let st = model.state();
        let body = &st.bodies[0];
        let meshed = body.mesh.get().is_some();
        let mut names = crate::naming::face_names(body).to_vec();
        names.sort();
        (disc_volume(&model), body.body.face_count(), names, work, meshed)
    };
    let (v_batch, f_batch, n_batch, w_batch, meshed) = run(super::MAX_JOINED_TOOLS);
    let (v_seq, f_seq, n_seq, _, _) = run(1);
    assert_eq!((w_batch.cut, w_batch.cut_tools), (1, 1), "{w_batch:?}");
    assert!(!meshed, "multi-point hole on a planar face should not tessellate the display mesh");
    let expected = 100.0 * 40.0 * 4.0 - 6.0 * std::f64::consts::PI * 2.5 * 2.5 * 4.0;
    assert!((v_batch - expected).abs() < 1e-4 * expected, "{v_batch} vs {expected}");
    assert!((v_batch - v_seq).abs() < 1e-6 * expected, "{v_batch} vs {v_seq}");
    assert_eq!(f_batch, f_seq);
    assert_eq!(n_batch, n_seq);
}

/// Mirroring many disjoint hole features onto the other half of a hollow tube batches all their
/// mirrored cuts into one `apply_traced` call (one boolean for <= 32 tools) with zero display mesh
/// tessellation and identical geometry and face names to cutting each hole one by one.
#[test]
fn mirroring_many_hole_features_batches_disjoint_cuts_and_keeps_names() {
    let run = |limit: usize| {
        super::JOINED_TOOLS_LIMIT.with(|l| l.set(limit));
        let mut doc = Document::new("mirrored tube holes");
        hollow_tube(&mut doc, 300.0, 80.0, 100.0, 3.0);
        let mut holes = Vec::new();
        for i in 0..12 {
            let x = 15.0 + 10.0 * i as f64;
            let y = if i % 2 == 0 { -20.0 } else { 20.0 };
            holes.push(doc.add_feature(hole(Vec3::new(x, y, 100.0), Vec3::new(0.0, 0.0, -1.0), 5.0), Some(&format!("H{i}"))).unwrap());
        }
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
        assert!(model.state().bodies[0].mesh.get().is_none(), "single holes on planar faces should not tessellate the display mesh");
        let mirror = mirror_of(&mut doc, &holes, PlaneRef::Origin { name: "YZ".into() });
        let work = counted(|| model.evaluate(&doc));
        super::JOINED_TOOLS_LIMIT.with(|l| l.set(super::MAX_JOINED_TOOLS));
        assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
        let st = model.state();
        let body = &st.bodies[0];
        let meshed = body.mesh.get().is_some();
        let mut names = crate::naming::face_names(body).to_vec();
        names.sort();
        (mirror, disc_volume(&model), body.body.face_count(), names, work, meshed)
    };
    let (_, v_batch, f_batch, n_batch, w_batch, meshed) = run(super::MAX_JOINED_TOOLS);
    let (_, v_seq, f_seq, n_seq, _, _) = run(1);
    assert_eq!((w_batch.cut, w_batch.cut_tools, w_batch.miss_intersects), (1, 1, 0), "{w_batch:?}");
    assert!(!meshed, "mirroring planar holes should not tessellate the display mesh");
    let tube_v = 300.0 * (80.0 * 100.0 - 74.0 * 94.0);
    let holes_v = 24.0 * std::f64::consts::PI * 2.5 * 2.5 * 6.0;
    let expected = tube_v - holes_v;
    assert!((v_batch - expected).abs() < 1e-4 * expected, "{v_batch} vs {expected}");
    assert!((v_batch - v_seq).abs() < 1e-6 * expected, "{v_batch} vs {v_seq}");
    assert_eq!(f_batch, f_seq);
    assert_eq!(n_batch, n_seq);
}

/// Mirroring overlapping hole features flushes the pending cut batch before any overlapping hole
/// so the geometry and face names stay identical to sequential execution.
#[test]
fn mirroring_overlapping_holes_flushes_and_matches_sequential_cut() {
    let run = |limit: usize| {
        super::JOINED_TOOLS_LIMIT.with(|l| l.set(limit));
        let mut doc = Document::new("overlapping mirror");
        block(&mut doc, "Plate", Vec3::new(-60.0, -20.0, 0.0), [120.0, 40.0, 6.0]);
        let h1 = doc.add_feature(hole(Vec3::new(20.0, 0.0, 6.0), Vec3::new(0.0, 0.0, -1.0), 8.0), Some("H1")).unwrap();
        // Overlaps H1 (centres 4 mm apart, radii 4 mm each).
        let h2 = doc.add_feature(hole(Vec3::new(24.0, 0.0, 6.0), Vec3::new(0.0, 0.0, -1.0), 8.0), Some("H2")).unwrap();
        // Disjoint from both H1 and H2.
        let h3 = doc.add_feature(hole(Vec3::new(45.0, 0.0, 6.0), Vec3::new(0.0, 0.0, -1.0), 6.0), Some("H3")).unwrap();
        mirror_of(&mut doc, &[h1, h2, h3], PlaneRef::Origin { name: "YZ".into() });
        let mut model = Model::new();
        model.evaluate(&doc);
        super::JOINED_TOOLS_LIMIT.with(|l| l.set(super::MAX_JOINED_TOOLS));
        assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
        let body = &model.state().bodies[0];
        let mut names = crate::naming::face_names(body).to_vec();
        names.sort();
        (disc_volume(&model), body.body.face_count(), names)
    };
    let (v_batch, f_batch, n_batch) = run(super::MAX_JOINED_TOOLS);
    let (v_seq, f_seq, n_seq) = run(1);
    assert!((v_batch - v_seq).abs() < 1e-6 * v_seq.max(1.0), "{v_batch} vs {v_seq}");
    assert_eq!(f_batch, f_seq);
    assert_eq!(n_batch, n_seq);
}

/// Mirroring disjoint cuts where one splits the target body falls back to sequential replay so
/// split body names, piece order, volumes and face names match sequential execution identically.
#[test]
fn mirroring_cuts_that_split_a_body_matches_sequential_pieces_and_names() {
    let run = |limit: usize| {
        super::JOINED_TOOLS_LIMIT.with(|l| l.set(limit));
        let mut doc = Document::new("split mirror");
        block(&mut doc, "Bar", Vec3::new(-60.0, 0.0, 0.0), [120.0, 10.0, 10.0]);
        let slice = FeatureKind::Box {
            corner: point_expr(Vec3::new(18.0, -1.0, -1.0)),
            length: "4".into(),
            width: "12".into(),
            height: "12".into(),
            operation: Operation::Cut,
            centred: false,
            turn: None,
        };
        let c1 = doc.add_feature(slice, Some("Slice")).unwrap();
        let c2 = doc.add_feature(hole(Vec3::new(40.0, 5.0, 10.0), Vec3::new(0.0, 0.0, -1.0), 4.0), Some("Hole")).unwrap();
        mirror_of(&mut doc, &[c1, c2], PlaneRef::Origin { name: "YZ".into() });
        let mut model = Model::new();
        model.evaluate(&doc);
        super::JOINED_TOOLS_LIMIT.with(|l| l.set(super::MAX_JOINED_TOOLS));
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let bodies: Vec<(String, f64, usize, Vec<String>)> = model
            .state()
            .bodies
            .iter()
            .map(|b| {
                let mut names = crate::naming::face_names(b).to_vec();
                names.sort();
                (b.name.clone(), kernel::measure(&b.body).unwrap().volume, b.body.face_count(), names)
            })
            .collect();
        bodies
    };
    let batch = run(super::MAX_JOINED_TOOLS);
    let seq = run(1);
    assert_eq!(batch.len(), 3, "{batch:?}");
    assert_eq!(batch.len(), seq.len());
    for (a, b) in batch.iter().zip(&seq) {
        assert_eq!(a.0, b.0);
        assert!((a.1 - b.1).abs() < 1e-6 * b.1.max(1.0), "{} vs {}", a.1, b.1);
        assert_eq!(a.2, b.2);
        assert_eq!(a.3, b.3);
    }
}

/// Mirroring disjoint cuts where the first consumes the only target body falls back to sequential
/// replay so the second cut reports the same "no body to cut or intersect" refusal as sequential.
#[test]
fn mirroring_cuts_that_consume_the_target_matches_sequential_refusal() {
    let run = |limit: usize| {
        super::JOINED_TOOLS_LIMIT.with(|l| l.set(limit));
        let mut doc = Document::new("consume mirror");
        block(&mut doc, "Stub", Vec3::new(-25.0, 0.0, 0.0), [20.0, 10.0, 10.0]);
        let cover = FeatureKind::Box {
            corner: point_expr(Vec3::new(4.0, -1.0, -1.0)),
            length: "22".into(),
            width: "12".into(),
            height: "12".into(),
            operation: Operation::Cut,
            centred: false,
            turn: None,
        };
        let c1 = doc.add_feature(cover, Some("Cover")).unwrap();
        let c2 = doc.add_feature(hole(Vec3::new(40.0, 5.0, 10.0), Vec3::new(0.0, 0.0, -1.0), 4.0), Some("Hole")).unwrap();
        let mirror = mirror_of(&mut doc, &[c1, c2], PlaneRef::Origin { name: "YZ".into() });
        let mut model = Model::new();
        model.evaluate(&doc);
        super::JOINED_TOOLS_LIMIT.with(|l| l.set(super::MAX_JOINED_TOOLS));
        model.result(mirror).and_then(|r| r.error.clone())
    };
    let err_batch = run(super::MAX_JOINED_TOOLS);
    let err_seq = run(1);
    assert!(err_batch.as_deref().is_some_and(|e| e.contains("no body to cut")), "{err_batch:?}");
    assert_eq!(err_batch, err_seq);
}

/// Captured cross-component face anchors (`FaceAnchor::placement`), their `auto_face` border links,
/// captured construction planes, and pinned sketch-to-sketch links (`Link::sketch_placements`) keep
/// identical `placement_digest` values across rigid assembly motion, so driving a joint recomputes
/// zero features on the stationary component while still invalidating broken occurrence paths and
/// keeping legacy/root uncaptured anchors live.
#[test]
fn captured_face_anchor_and_sketch_link_digests_stay_invariant_across_rigid_motion() {
    use solidcraft_sketch::{LinkKind, LinkSource, SketchPlacement};

    let mut doc = Document::new("rigid assembly in-place references");
    let housing = doc.add_component(Some("Housing"), 0).unwrap();
    let cap = doc.add_component(Some("Cap"), 0).unwrap();
    let mut extras = Vec::new();
    for k in 0..4 {
        let c = doc.add_component(Some(&format!("Hardware{k}")), 0).unwrap();
        place(&mut doc, c, rigid(Vec3::new(100.0 + k as f64 * 20.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.3));
        let b = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::ZERO),
                    length: "5".into(),
                    width: "5".into(),
                    height: "5".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some(&format!("HardwareBox{k}")),
            )
            .unwrap();
        doc.feature_mut(b).unwrap().component = c;
        extras.push(c);
    }
    let housing_box = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(-20.0, -20.0, 0.0)),
                length: "40".into(),
                width: "40".into(),
                height: "20".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("HousingBody"),
        )
        .unwrap();
    doc.feature_mut(housing_box).unwrap().component = housing;
    let cap_box = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(-20.0, -20.0, 40.0)),
                length: "40".into(),
                width: "40".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("CapBody"),
        )
        .unwrap();
    doc.feature_mut(cap_box).unwrap().component = cap;
    let cap_sketch_id = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(6.0, 4.0)), Some("CapSketch")).unwrap();
    doc.feature_mut(cap_sketch_id).unwrap().component = cap;

    let mut model = Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let cap_body = state.bodies.iter().find(|b| b.feature == cap_box).unwrap();
    let top_index =
        cap_body.body.face_sources().unwrap().iter().position(|s| matches!(s, Some(kernel::FaceSource::Box { axis: 2, high: true, .. }))).unwrap();
    let picked = cap_body.body.face_plane(top_index).unwrap();
    let cap_path = doc.first_path(cap);
    let housing_path = doc.first_path(housing);
    let anchor = doc.capture_face_anchor(cap_body, top_index, &picked, &cap_path, housing, &housing_path).unwrap();
    assert!(anchor.placement.is_some(), "cross-component anchor captures its placement");

    // 1. In-place sketch on Cap's face with an auto_face border link.
    let face_plane = PlaneRef::Face { plane: picked, at: picked.origin, name: None, anchor: Some(Box::new(anchor.clone())), centred: false };
    let resolved = crate::project::resolve_anchored_face(&doc, &state, &picked, LinkKind::Project, &anchor).unwrap();
    let mut face_sk = Sketch::new();
    let p0 = face_sk.add_point(Vec2::new(-4.0, -4.0), None).unwrap();
    let p1 = face_sk.add_point(Vec2::new(4.0, 4.0), None).unwrap();
    face_sk.add_line_pts(p0, p1, None).unwrap();
    let link_id = face_sk.add_link(LinkKind::Project, resolved.source, &resolved.geom).unwrap();
    if let Some(link) = face_sk.links.iter_mut().find(|l| l.id == link_id) {
        link.face_name = Some(anchor.target.name.clone());
        link.auto_face = true;
    }
    let anchored_sketch = doc.add_feature(FeatureKind::Sketch { plane: face_plane.clone(), sketch: face_sk }, Some("AnchoredSketch")).unwrap();
    doc.feature_mut(anchored_sketch).unwrap().component = housing;

    // 2. In-place offset construction plane on Cap's face.
    let offset_plane = PlaneRef::Offset { base: Box::new(face_plane), distance: "5 mm".into() };
    let anchored_plane = doc.add_feature(FeatureKind::ConstructionPlane { plane: offset_plane }, Some("AnchoredPlane")).unwrap();
    doc.feature_mut(anchored_plane).unwrap().component = housing;

    // 3. In-place sketch projecting Cap's sketch with captured `sketch_placements`.
    let cap_curve = doc.sketch(cap_sketch_id).unwrap().curves[0].id.clone();
    let link_src = LinkSource::SketchCurve { sketch: cap_sketch_id, curve: cap_curve };
    let resolved_curve = crate::project::resolve(&doc, &BTreeMap::new(), &state, &Plane::XY, LinkKind::Project, &link_src).unwrap();
    let mut linked_sk = Sketch::new();
    let sk_link_id = linked_sk.add_link(LinkKind::Project, link_src, &resolved_curve.geom).unwrap();
    if let Some(link) = linked_sk.links.iter_mut().find(|l| l.id == sk_link_id) {
        link.sketch_placements.push(SketchPlacement { sketch: cap_sketch_id, placement: IDENTITY });
    }
    let pinned_link_sketch =
        doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: linked_sk }, Some("PinnedLinkSketch")).unwrap();
    doc.feature_mut(pinned_link_sketch).unwrap().component = housing;

    // 4. Downstream housing cut after the cross-component references.
    let housing_cut = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(-5.0, -5.0, 5.0)),
                length: "10".into(),
                width: "10".into(),
                height: "10".into(),
                operation: Operation::Cut,
                centred: false,
                turn: None,
            },
            Some("HousingCut"),
        )
        .unwrap();
    doc.feature_mut(housing_cut).unwrap().component = housing;

    let initial = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    // `state_for_face_anchor_only` avoids transforming the 4 unrelated rotated Hardware bodies
    // when evaluating `AnchoredSketch` and `AnchoredPlane` (only `PinnedLinkSketch` frames live state).
    assert!(initial.moved <= extras.len() + 2, "unexpected frame body transforms: {initial:?}");

    let tracked = [anchored_sketch, anchored_plane, pinned_link_sketch, housing_cut];
    let digests_before: Vec<u64> = tracked
        .iter()
        .map(|&id| placement_digest(&doc, doc.feature(id).unwrap(), Some(&model.state_before(id)), &super::FeatureComponents::new(&doc)))
        .collect();
    let state_before = model.state();

    // Rigidly translate Cap along Z (simulating a slider `joint.drive` stroke).
    for stroke in [-20.0_f64, -100.0, -250.0, 0.0] {
        place(&mut doc, cap, rigid(Vec3::new(0.0, 0.0, stroke), Vec3::ZERO, Vec3::Z, 0.0));
        let digests_after: Vec<u64> = tracked
            .iter()
            .map(|&id| placement_digest(&doc, doc.feature(id).unwrap(), Some(&model.state_before(id)), &super::FeatureComponents::new(&doc)))
            .collect();
        assert_eq!(digests_after, digests_before, "rigid stroke {stroke} must not change captured placement digests");
        let work = counted(|| model.evaluate(&doc));
        assert_eq!(model.last_recomputed, 0, "rigid stroke {stroke} must recompute zero features");
        assert_eq!(work.moved, 0, "rigid stroke {stroke} must move zero frame bodies");
        assert!(Arc::ptr_eq(&state_before, &model.state()), "rigid stroke {stroke} must retain the evaluated state");
    }

    // Breaking Cap's occurrence path must still invalidate the captured face anchor and fail cleanly.
    let mut broken = doc.clone();
    broken.occurrences.retain(|o| o.component != cap);
    let broken_sketch_digest = placement_digest(
        &broken,
        broken.feature(anchored_sketch).unwrap(),
        Some(&model.state_before(anchored_sketch)),
        &super::FeatureComponents::new(&broken),
    );
    let broken_plane_digest = placement_digest(
        &broken,
        broken.feature(anchored_plane).unwrap(),
        Some(&model.state_before(anchored_plane)),
        &super::FeatureComponents::new(&broken),
    );
    assert_ne!(broken_sketch_digest, digests_before[0], "missing source occurrence must invalidate captured sketch anchor");
    assert_ne!(broken_plane_digest, digests_before[1], "missing source occurrence must invalidate captured plane anchor");
    let mut broken_model = model.clone();
    broken_model.evaluate(&broken);
    assert!(broken_model.result(anchored_sketch).and_then(|r| r.error.as_ref()).is_some());
    assert!(broken_model.result(anchored_plane).and_then(|r| r.error.as_ref()).is_some());

    // An uncaptured (legacy) FaceAnchor (`placement: None`) must remain live when Cap moves.
    let mut legacy = doc.clone();
    if let FeatureKind::Sketch { plane: PlaneRef::Face { anchor: Some(a), .. }, .. } = &mut legacy.feature_mut(anchored_sketch).unwrap().kind {
        a.placement = None;
    }
    let mut legacy_model = Model::new();
    legacy_model.evaluate(&legacy);
    let legacy_before = placement_digest(
        &legacy,
        legacy.feature(anchored_sketch).unwrap(),
        Some(&legacy_model.state_before(anchored_sketch)),
        &super::FeatureComponents::new(&legacy),
    );
    place(&mut legacy, cap, rigid(Vec3::new(0.0, 0.0, -50.0), Vec3::ZERO, Vec3::Z, 0.0));
    let legacy_after = placement_digest(
        &legacy,
        legacy.feature(anchored_sketch).unwrap(),
        Some(&legacy_model.state_before(anchored_sketch)),
        &super::FeatureComponents::new(&legacy),
    );
    assert_ne!(legacy_after, legacy_before, "uncaptured legacy FaceAnchor must stay live across motion");
}

/// An offset curve in a face (`LinkSource::FaceOffset`) whose source is a foreign sketch pinned in
/// `Link::sketch_placements` reads that sketch at its captured placement, as a direct or
/// intersected sketch curve does: moving the sketch's component leaves the offset's placement
/// digest alone, while the same offset with no pin still follows the moved sketch.
#[test]
fn pinned_sketch_under_face_offset_is_not_read_through_its_live_component() {
    use solidcraft_sketch::{LinkKind, LinkSource, SketchPlacement};

    let mut doc = Document::new("offset of a pinned foreign sketch");
    let housing = doc.add_component(Some("Housing"), 0).unwrap();
    let cap = doc.add_component(Some("Cap"), 0).unwrap();
    let housing_box = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(-20.0, -20.0, -20.0)),
                length: "40".into(),
                width: "40".into(),
                height: "20".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("HousingBody"),
        )
        .unwrap();
    doc.feature_mut(housing_box).unwrap().component = housing;
    let cap_sketch_id = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(6.0, 4.0)), Some("CapSketch")).unwrap();
    doc.feature_mut(cap_sketch_id).unwrap().component = cap;

    let mut model = Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let housing_body = state.bodies.iter().find(|b| b.feature == housing_box).unwrap().name.clone();
    let cap_curve = doc.sketch(cap_sketch_id).unwrap().curves[0].id.clone();
    let from = LinkSource::SketchCurve { sketch: cap_sketch_id, curve: cap_curve };
    let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &state, &Plane::XY, LinkKind::Project, &from).unwrap();
    let offset = LinkSource::FaceOffset {
        body: housing_body,
        at: Vec3::new(1.0, 1.0, 0.0),
        from: Box::new(from),
        distance: 2.0,
        tolerance: None,
        flip: false,
    };

    let offset_sketch = |pinned: bool, name: &str, doc: &mut Document| {
        let mut sk = Sketch::new();
        let id = sk.add_link(LinkKind::Project, offset.clone(), &resolved.geom).unwrap();
        if pinned && let Some(link) = sk.links.iter_mut().find(|l| l.id == id) {
            link.sketch_placements.push(SketchPlacement { sketch: cap_sketch_id, placement: IDENTITY });
        }
        let f = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some(name)).unwrap();
        doc.feature_mut(f).unwrap().component = housing;
        f
    };
    let pinned = offset_sketch(true, "PinnedOffset", &mut doc);
    let unpinned = offset_sketch(false, "UnpinnedOffset", &mut doc);
    model.evaluate(&doc);

    let digest =
        |doc: &Document, id: u64| placement_digest(doc, doc.feature(id).unwrap(), Some(&model.state_before(id)), &super::FeatureComponents::new(doc));
    let (pinned_before, unpinned_before) = (digest(&doc, pinned), digest(&doc, unpinned));
    place(&mut doc, cap, rigid(Vec3::new(0.0, 0.0, -30.0), Vec3::ZERO, Vec3::Z, 0.0));
    assert_eq!(digest(&doc, pinned), pinned_before, "moving the pinned sketch's component must not rebuild the offset");
    assert_ne!(digest(&doc, unpinned), unpinned_before, "an offset of an unpinned foreign sketch must follow its component");
}

/// Appending features to a growing multi-body timeline must not make `Model::release_left`
/// rescan every historical state's bodies on each command; editing an earlier feature so a body
/// actually leaves the model still scans and releases departed forms.
#[test]
fn release_left_skips_historical_state_scans_while_appending_and_releases_departed_solids() {
    let mut doc = Document::new("release witness");
    let first = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "10".into(),
                width: "10".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("Base"),
        )
        .unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    model.release_left();
    for k in 1..20 {
        doc.add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(k as f64 * 25.0, 0.0, 0.0)),
                length: "8".into(),
                width: "8".into(),
                height: "8".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
        model.evaluate(&doc);
        let work = counted(|| model.release_left());
        assert_eq!(work.release_states_scanned, 0, "step {k}: appending must prove every noted solid held via its witness");
    }
    assert_eq!(model.state().bodies.len(), 20);
    // Editing the first feature replaces every historical state, so old solids actually depart.
    let FeatureKind::Box { length, .. } = &mut doc.feature_mut(first).unwrap().kind else { panic!("box") };
    *length = "14".into();
    model.evaluate(&doc);
    let passes_before = model.cache.lock().unwrap().release_passes;
    let work = counted(|| model.release_left());
    assert!(work.release_states_scanned > 0, "departed solids must be verified against held states");
    assert_eq!(model.cache.lock().unwrap().release_passes, passes_before + 1);
    assert!((kernel::measure(&model.state().bodies[0].body).unwrap().volume - 1400.0).abs() < 1e-6);
}

/// Incremental append evaluation in `expr::eval_params` must match full evaluation on growing
/// literal feature-input lists as well as fallback cases (references, duplicates, and errors).
#[test]
fn incremental_eval_params_matches_full_evaluation_on_appended_literal_inputs() {
    use crate::expr::{ParamDef, eval_params};
    let mut defs: Vec<ParamDef> = vec![
        ParamDef { name: "base".into(), expr: "10 mm".into(), unit: "mm".into() },
        ParamDef { name: "double".into(), expr: "base * 2".into(), unit: "mm".into() },
    ];
    let (v0, e0) = eval_params(&defs, 1.0);
    assert!(e0.is_empty());
    assert!((v0["double"].v - 20.0).abs() < 1e-12);
    for k in 1..=30 {
        defs.push(ParamDef { name: format!("d{k}"), expr: format!("{}", k as f64 * 1.5), unit: "mm".into() });
        let (vals, errs) = eval_params(&defs, 1.0);
        assert!(errs.is_empty(), "step {k}: {errs:?}");
        assert_eq!(vals.len(), defs.len());
        assert!((vals[&format!("d{k}")].v - k as f64 * 1.5).abs() < 1e-12);
    }
    // Appending a parameter that references an existing one falls back cleanly and evaluates right.
    defs.push(ParamDef { name: "sum".into(), expr: "d1 + d30".into(), unit: "mm".into() });
    let (vals, errs) = eval_params(&defs, 1.0);
    assert!(errs.is_empty(), "{errs:?}");
    assert!((vals["sum"].v - 46.5).abs() < 1e-12);
    // Appending a bad literal expression records the error cleanly without corrupting prior values.
    defs.push(ParamDef { name: "broken".into(), expr: "10 mm + 5 deg".into(), unit: "mm".into() });
    let (vals, errs) = eval_params(&defs, 1.0);
    assert!(errs.contains_key("broken"), "{errs:?}");
    assert!((vals["sum"].v - 46.5).abs() < 1e-12);
}

/// `Document::name_feature_inputs` and `Document::param_defs` preserve exact slot ordering,
/// existing names, user-parameter avoidance, and design-unit rules in a single pass.
#[test]
fn name_feature_inputs_and_param_defs_preserve_order_and_units() {
    let mut doc = Document::new("param defs");
    doc.units = "in".into();
    doc.set_param("d2", "2 in", Some("in"), None).unwrap();
    let f1 = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "10".into(),
                width: "d2".into(),
                height: "30".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(f1).unwrap().param_names = vec![String::new(), "custom_w".into()];
    doc.name_feature_inputs(f1);
    assert_eq!(doc.feature(f1).unwrap().param_names, vec!["d1", "custom_w", "d3"]);
    let mut defs = Vec::new();
    let inch = counted(|| defs = doc.param_defs());
    let by_name: BTreeMap<&str, (&str, &str)> = defs.iter().map(|p| (p.name.as_str(), (p.expr.as_str(), p.unit.as_str()))).collect();
    assert_eq!(by_name.get("d1"), Some(&("10", "mm")));
    assert_eq!(by_name.get("custom_w"), Some(&("d2", "in")));
    assert_eq!(by_name.get("d3"), Some(&("30", "mm")));
    assert_eq!(inch.literal_reads, 3, "a design in inches reads each named length input");
    // In a design in mm every length input is in mm, a bare number or not: no input is read to
    // tell (every command builds this list for every named input).
    doc.units = "mm".into();
    let mm = counted(|| defs = doc.param_defs());
    let by_name: BTreeMap<&str, (&str, &str)> = defs.iter().map(|p| (p.name.as_str(), (p.expr.as_str(), p.unit.as_str()))).collect();
    assert_eq!(by_name.get("d1"), Some(&("10", "mm")));
    assert_eq!(by_name.get("custom_w"), Some(&("d2", "mm")));
    assert_eq!(by_name.get("d3"), Some(&("30", "mm")));
    assert_eq!(mm.literal_reads, 0);
}

/// `ShapeIndex` (used by `check_kept`, `Checks::detach`, `replaced`, and `added_bytes`) matches
/// every body pair accepted by `Body::same_shape` — including two distinct lazily moved wrappers
/// sharing a source and rigid motion (without materializing either), and a materialized lazy move
/// paired with the ready record it produced — even though their `solid_id()` values differ.
#[test]
fn shape_index_matches_same_shape_for_lazy_moved_and_ready_bodies() {
    let mut doc = Document::new("lazy shape index");
    block(&mut doc, "A", Vec3::ZERO, [10.0, 10.0, 10.0]);
    let mut model = Model::new();
    model.evaluate(&doc);
    let base = model.state().bodies[0].body.clone();

    let shift_pos = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [25.0, 0.0, 0.0, 1.0]];
    let shift_neg_zero = [[1.0, -0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [25.0, -0.0, 0.0, 1.0]];
    let other_shift = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [40.0, 0.0, 0.0, 1.0]];

    let moved_a = kernel::transform_matrix(&base, shift_pos).unwrap();
    let moved_b = kernel::transform_matrix(&base, shift_neg_zero).unwrap();
    let moved_other = kernel::transform_matrix(&base, other_shift).unwrap();

    assert_ne!(moved_a.solid_id(), moved_b.solid_id(), "separate lazy moves have distinct wrapper addresses");
    assert!(moved_a.same_shape(&moved_b));
    assert!(!moved_a.same_shape(&moved_other));
    assert!(!moved_a.lazy_move_made() && !moved_b.lazy_move_made());

    let state_of = |body: kernel::Body| ModelState { bodies: vec![ModelBody::new("A".into(), body, 1)], ..ModelState::default() };
    let before_lazy = state_of(moved_a.clone());
    let after_lazy = state_of(moved_b.clone());
    let after_other = state_of(moved_other.clone());

    let checks = super::overlap::Checks::new(kernel::Validation::EachFeature);
    assert!(super::ShapeIndex::new(&before_lazy.bodies).contains(&moved_b));
    assert!(!super::ShapeIndex::new(&before_lazy.bodies).contains(&moved_other));
    assert_eq!(counted(|| super::check_kept(&before_lazy, &after_lazy).unwrap()).kept_checks, 0);
    assert!(checks.detach(&before_lazy, &after_lazy).is_none_or(|v| v.is_empty()));
    assert!(super::replaced(&before_lazy, &after_lazy).is_empty());
    assert_eq!(after_lazy.added_bytes(&before_lazy), 0);
    assert!(!moved_a.lazy_move_made() && !moved_b.lazy_move_made(), "shape indexing must not materialize lazy moves");
    assert_eq!(super::replaced(&before_lazy, &after_other).len(), 1);

    // A materialized lazy move and a ready body sharing its Arc<Brep> also differ by solid_id(),
    // yet satisfy same_shape() in both directions.
    let ready = moved_a.into_ready_for_tests();
    assert!(moved_a.lazy_move_made());
    assert_ne!(moved_a.solid_id(), ready.solid_id());
    assert!(moved_a.same_shape(&ready) && ready.same_shape(&moved_a));

    let state_moved = state_of(moved_a);
    let state_ready = state_of(ready);
    for (before, after) in [(&state_moved, &state_ready), (&state_ready, &state_moved)] {
        assert!(super::ShapeIndex::new(&before.bodies).contains(&after.bodies[0].body));
        assert_eq!(counted(|| super::check_kept(before, after).unwrap()).kept_checks, 0);
        assert!(checks.detach(before, after).is_none_or(|v| v.is_empty()));
        assert!(super::replaced(before, after).is_empty());
        assert_eq!(after.added_bytes(before), 0);
    }
}

/// A Rebuild Surface's report is held by every state after it, each a copy of its own (the map
/// is cloned, sharing nothing), so the cache's estimates count it, and count it in full in what
/// a state adds over the one before it, even when that one holds the same report.
#[test]
fn rebuild_reports_are_counted_in_the_cache_budget() {
    let plain = super::ModelState::default();
    let mut reported = super::ModelState::default();
    let edge = kernel::nets::EdgeEdited { edge: 0, kind: kernel::nets::EdgeEdit::Free, moved_at_most: 0.0, angle_after_deg: None };
    reported.net_edits.insert(7, kernel::nets::NetEdited { faces: Vec::new(), edges: vec![edge; 1000] });
    let at_least = 1000 * std::mem::size_of::<kernel::nets::EdgeEdited>();
    assert!(reported.retained_bytes() >= plain.retained_bytes() + at_least);
    assert!(reported.added_bytes(&plain) >= at_least);
    assert!(reported.added_bytes(&reported.clone()) >= at_least, "each state's copy of the map is its own");
}

/// Fast-path model renames (`rename_body`, `rename_feature`, `rename_param`) update results
/// in place without evaluating any feature, so they must clear `last_recomputed` and
/// `last_restored` from the preceding evaluation just as `evaluate_shared` does on reuse.
#[test]
fn fast_path_model_renames_clear_last_recomputed() {
    let mut doc = Document::new("rename clears last_recomputed");
    doc.set_param("w", "10 mm", Some("mm"), None).unwrap();
    let feature = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "w".into(),
                width: "10".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("Plate"),
        )
        .unwrap();
    doc.feature_mut(feature).unwrap().body_names = vec!["Body1".into()];

    let mut model = Model::new();
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 1);

    let mut renamed_param = doc.clone();
    renamed_param.rename_param("w", "plate_w").unwrap();
    assert!(model.rename_param(&doc, &renamed_param, "w", "plate_w"));
    assert_eq!((model.last_recomputed, model.last_restored), (0, 0));

    let mut grown = renamed_param.clone();
    grown.set_param("plate_w", "20 mm", Some("mm"), None).unwrap();
    model.evaluate(&grown);
    assert_eq!(model.last_recomputed, 1);

    let mut renamed_feature = grown.clone();
    renamed_feature.feature_mut(feature).unwrap().name = "BasePlate".into();
    assert!(model.rename_feature(&renamed_feature, feature));
    assert_eq!((model.last_recomputed, model.last_restored), (0, 0));

    let mut taller = renamed_feature.clone();
    taller.set_param("plate_w", "30 mm", Some("mm"), None).unwrap();
    model.evaluate(&taller);
    assert_eq!(model.last_recomputed, 1);

    let mut renamed_body = taller.clone();
    renamed_body.feature_mut(feature).unwrap().body_names = vec!["PlateBody".into()];
    assert!(model.rename_body(&renamed_body, "Body1", "PlateBody"));
    assert_eq!((model.last_recomputed, model.last_restored), (0, 0));
}

/// Zero-allocation hashing in `EvalKey::new` (threads, component ancestry via `ComponentDigests`,
/// and body-name collision checks via `HashSet`) distinguishes every relevant change while keeping
/// unrelated sibling components and unrelated body threads out of the `relative` key.
#[test]
fn eval_key_distinguishes_threads_components_and_body_names() {
    use crate::thread_forms::ThreadHand;

    let mut doc = Document::new("eval key hashing");
    let grand = doc.add_component(Some("Grand"), 0).unwrap();
    let parent = doc.add_component(Some("Parent"), grand).unwrap();
    let child = doc.add_component(Some("Child"), parent).unwrap();
    let mut unrelated = 0u64;
    for k in 0..10 {
        unrelated = doc.add_component(Some(&format!("Sibling{k}")), 0).unwrap();
    }

    let make_box = |doc: &mut Document, comp: u64, name: &str, corner: Vec3| -> u64 {
        let id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(corner),
                    length: "20".into(),
                    width: "20".into(),
                    height: "20".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.component = comp;
        f.body_names = vec![name.into()];
        id
    };
    make_box(&mut doc, child, "Target", Vec3::ZERO);
    make_box(&mut doc, unrelated, "Other", Vec3::new(100.0, 0.0, 0.0));

    let cut_id = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(5.0, 5.0, -1.0)),
                length: "5".into(),
                width: "5".into(),
                height: "22".into(),
                operation: Operation::Cut,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
    {
        let f = doc.feature_mut(cut_id).unwrap();
        f.component = child;
        f.participants = vec!["Target".into()];
        // More than 4 body names exercises the `HashSet<&str>` body-name collision path.
        f.body_names = vec!["Out1".into(), "Out2".into(), "Out3".into(), "Out4".into(), "Out5".into()];
    }

    let mut model = Model::new();
    model.evaluate(&doc);
    // State immediately before `cut_id`.
    let before = (*model.results[1].state).clone();
    let steps = super::ImportDigests::default();

    let eval_key = |doc: &Document, st: &ModelState| {
        let vals = super::evaluation_values(doc).0;
        let comps = super::ComponentDigests::of(doc);
        let constructions = super::construction_indices(doc);
        let f = doc.feature(cut_id).unwrap();
        let fp = super::chain_fingerprint(doc, &vals, f, 0, false, &steps, Some(st), &constructions, &super::FeatureComponents::new(doc));
        let k = super::EvalKey::new(doc, &vals, f, fp, 11, 22, st, &steps, &constructions, &comps);
        (k.reads.map(|(h, _)| h).unwrap(), k.relative.unwrap())
    };

    let base = eval_key(&doc, &before);

    // 1. Thread changes: thread on `Target` changes both `reads` and `relative`; thread on
    //    unrelated `Other` changes `reads` only.
    let sample_thread = |body: &str, designation: &str| ThreadInfo {
        feature: 99,
        body: body.into(),
        designation: designation.into(),
        major_diameter: 8.0,
        radius: 4.0,
        pitch: 1.25,
        internal: true,
        axis_point: Vec3::ZERO,
        axis: solidcraft_geom::UnitVec3::Z,
        start: 0.0,
        end: 10.0,
        series: crate::thread_forms::default_series(),
        class: None,
        hand: ThreadHand::Right,
        starts: 1,
    };
    let mut with_other_thread = before.clone();
    with_other_thread.threads.push(sample_thread("Other", "M8"));
    let k_other_thread = eval_key(&doc, &with_other_thread);
    assert_ne!(k_other_thread.0, base.0, "unrelated thread still changes `reads`");
    assert_eq!(k_other_thread.1, base.1, "unrelated thread does not change `relative`");

    let mut with_target_thread = before.clone();
    with_target_thread.threads.push(sample_thread("Target", "M8"));
    let k_target_m8 = eval_key(&doc, &with_target_thread);
    assert_ne!(k_target_m8.0, base.0);
    assert_ne!(k_target_m8.1, base.1);

    with_target_thread.threads[0].pitch = 1.0;
    let k_target_fine = eval_key(&doc, &with_target_thread);
    assert_ne!(k_target_fine.0, k_target_m8.0);
    assert_ne!(k_target_fine.1, k_target_m8.1);

    // 2. Component ancestry changes: renaming `Grand` (depth 2 ancestor) or `Child` changes
    //    `relative`; renaming an unrelated sibling does not.
    let mut doc_sibling = doc.clone();
    doc_sibling.components.iter_mut().find(|c| c.id == unrelated).unwrap().name = "RenamedSibling".into();
    assert_eq!(eval_key(&doc_sibling, &before).1, base.1, "unrelated component does not change `relative`");

    let mut doc_ancestor = doc.clone();
    doc_ancestor.components.iter_mut().find(|c| c.id == grand).unwrap().name = "RenamedGrand".into();
    assert_ne!(eval_key(&doc_ancestor, &before).1, base.1, "ancestor rename must invalidate `relative`");

    let mut doc_child = doc.clone();
    doc_child.components.iter_mut().find(|c| c.id == child).unwrap().name = "RenamedChild".into();
    assert_ne!(eval_key(&doc_child, &before).1, base.1, "component rename must invalidate `relative`");

    // 3. Body-name collision check (> 4 names): renaming an unrelated body to another non-colliding
    //    name keeps `relative`, while renaming it to match `f.body_names` invalidates both keys.
    let mut renamed_unrelated = before.clone();
    renamed_unrelated.bodies[1].name = "StillUnrelated".into();
    assert_eq!(eval_key(&doc, &renamed_unrelated).1, base.1, "non-colliding unrelated rename must keep `relative`");
    let mut colliding = before.clone();
    colliding.bodies[1].name = "Out5".into();
    let k_colliding = eval_key(&doc, &colliding);
    assert_ne!(k_colliding.0, base.0);
    assert_ne!(k_colliding.1, base.1);
}

/// Multi-body `join` pre-filters targets by inflated exact bounds before calling `Body::meets`,
/// so distant untouched bodies never run fine contact tests or get meshed.
#[test]
fn join_with_distant_bodies_skips_contact_tests_and_meshing_for_distant_targets() {
    let mut doc = Document::new("distant join");
    for i in 0..5 {
        block(&mut doc, &format!("B{i}"), Vec3::new(50.0 * i as f64, 0.0, 0.0), [10.0, 10.0, 10.0]);
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    assert!(model.state().bodies.iter().all(|b| b.cached_mesh().is_none()));

    // A single boss standing on B2 must only contact-test B2, leaving B0/B1/B3/B4 unmeshed.
    let boss = FeatureKind::Box {
        corner: point_expr(Vec3::new(102.0, 2.0, 10.0)),
        length: "4".into(),
        width: "4".into(),
        height: "4".into(),
        operation: Operation::Join,
        centred: false,
        turn: None,
    };
    let f1 = doc.add_feature(boss, None).unwrap();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.result(f1).is_some_and(|r| r.error.is_none()), "{:?}", model.result(f1));
    assert_eq!(work.contact_tests, 1, "only the touching target B2 should run Body::meets: {work:?}");
    assert_eq!(work.join_unions, 1, "{work:?}");
    for name in ["B0", "B1", "B3", "B4"] {
        assert!(model.state().body(name).unwrap().cached_mesh().is_none(), "distant target {name} must not be meshed");
    }
    assert!((volume(&model, "B2") - 1064.0).abs() < 1e-6, "{}", volume(&model, "B2"));
    for name in ["B0", "B1", "B3", "B4"] {
        assert!((volume(&model, name) - 1000.0).abs() < 1e-6, "{name}: {}", volume(&model, name));
    }

    // Two bosses standing on B1 and B3: one contact test per tool, distant targets stay unmeshed.
    let f2 = join_rects(&mut doc, &[(52.0, 2.0, 4.0, 4.0), (152.0, 2.0, 4.0, 4.0)], 14.0);
    let work = counted(|| model.evaluate(&doc));
    assert!(model.result(f2).is_some_and(|r| r.error.is_none()), "{:?}", model.result(f2));
    assert_eq!(work.contact_tests, 2, "each tool should contact-test only its own target: {work:?}");
    assert_eq!(work.join_unions, 2, "{work:?}");
    for name in ["B0", "B2", "B4"] {
        assert!(model.state().body(name).unwrap().cached_mesh().is_none(), "untouched target {name} must stay unmeshed");
    }
    assert!((volume(&model, "B1") - 1064.0).abs() < 1e-6, "{}", volume(&model, "B1"));
    assert!((volume(&model, "B3") - 1064.0).abs() < 1e-6, "{}", volume(&model, "B3"));
}

/// `join_pattern_copies` uses batched union (`join_union_batch`) for overlapping copies and
/// `union_all_apart` for disjoint copies, matching the exact union volume.
#[test]
fn join_pattern_copies_matches_exact_union_volume() {
    // Five overlapping 10x10x10 cubes spaced 6 mm along X span 0..34 -> exact volume 3400 mm^3.
    let mut doc = Document::new("pattern join overlap");
    block(&mut doc, "Bar", Vec3::ZERO, [10.0, 10.0, 10.0]);
    let mut model = Model::new();
    model.evaluate(&doc);
    let pat_kind: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "pattern",
        "features": [],
        "bodies": ["Bar"],
        "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": "5", "spacing1": "6"},
        "join": true,
    }))
    .unwrap();
    let pat = doc.add_feature(pat_kind, None).unwrap();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.result(pat).is_some_and(|r| r.error.is_none()), "{:?}", model.result(pat));
    assert_eq!(work.join_unions, 1, "overlapping pattern copies must batch into one union: {work:?}");
    assert_eq!(model.state().bodies.len(), 1);
    assert_eq!(model.state().bodies[0].name, "Bar");
    assert!((volume(&model, "Bar") - 3400.0).abs() < 1e-4, "{}", volume(&model, "Bar"));

    // Four disjoint 10x10x10 cubes spaced 25 mm along X fast-path via `union_all_apart` and stay
    // four separate bodies totaling 4000 mm^3.
    let mut doc = Document::new("pattern join apart");
    block(&mut doc, "Peg", Vec3::ZERO, [10.0, 10.0, 10.0]);
    let mut model = Model::new();
    model.evaluate(&doc);
    let pat_kind: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "pattern",
        "features": [],
        "bodies": ["Peg"],
        "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": "4", "spacing1": "25"},
        "join": true,
    }))
    .unwrap();
    let pat = doc.add_feature(pat_kind, None).unwrap();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.result(pat).is_some_and(|r| r.error.is_none()), "{:?}", model.result(pat));
    assert_eq!(work.joined_apart, 1, "disjoint pattern copies should fast-path via union_all_apart: {work:?}");
    assert_eq!(work.join_unions, 0, "{work:?}");
    let st = model.state();
    assert_eq!(st.bodies.len(), 4);
    assert_eq!(st.bodies[0].name, "Peg");
    let total: f64 = st.bodies.iter().map(|b| kernel::measure(&b.body).unwrap().volume).sum();
    assert!((total - 4000.0).abs() < 1e-4, "{total}");
}

/// Parallel multi-body `Pattern`, `Mirror`, `Fillet`, `Scale`, `Move` (with composed `copy_frames`),
/// and `Cut` produce deterministic body names, ordering, and exact geometry across repeated runs.
#[test]
fn parallel_pattern_mirror_fillet_scale_move_and_cut_are_deterministic() {
    let eval_snapshot = |doc: &Document| -> Vec<(String, usize, f64, solidcraft_geom::Aabb3)> {
        let mut model = Model::new();
        model.evaluate(doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
        model
            .state()
            .bodies
            .iter()
            .map(|b| (b.name.clone(), b.body.face_count(), kernel::measure(&b.body).unwrap().volume, b.body.exact_bounds().unwrap()))
            .collect()
    };

    // 1. Multi-body Pattern (2 sources x 4 instances = 8 bodies).
    let mut doc = Document::new("par pattern");
    block(&mut doc, "A", Vec3::new(0.0, 0.0, 0.0), [10.0, 10.0, 10.0]);
    block(&mut doc, "B", Vec3::new(0.0, 20.0, 0.0), [10.0, 10.0, 10.0]);
    let pat: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "pattern",
        "features": [],
        "bodies": ["A", "B"],
        "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": "4", "spacing1": "20"},
    }))
    .unwrap();
    doc.add_feature(pat, None).unwrap();
    let run1 = eval_snapshot(&doc);
    let run2 = eval_snapshot(&doc);
    assert_eq!(run1.len(), 8);
    assert_eq!(run1, run2, "parallel body pattern must be deterministic");
    assert!(run1.iter().all(|(_, f, v, _)| *f == 6 && (*v - 1000.0).abs() < 1e-6));

    // 2. Multi-body Mirror across YZ (3 bodies -> 6 bodies).
    let mut doc = Document::new("par mirror");
    for i in 0..3 {
        block(&mut doc, &format!("M{i}"), Vec3::new(10.0 + 20.0 * i as f64, 0.0, 0.0), [10.0, 10.0, 10.0]);
    }
    doc.add_feature(
        FeatureKind::Mirror {
            features: Vec::new(),
            plane: PlaneRef::Origin { name: "YZ".into() },
            bodies: vec![BodyName("M0".into()), BodyName("M1".into()), BodyName("M2".into())],
            combine: false,
            placements: Vec::new(),
        },
        None,
    )
    .unwrap();
    let run1 = eval_snapshot(&doc);
    let run2 = eval_snapshot(&doc);
    assert_eq!(run1.len(), 6);
    assert_eq!(run1, run2, "parallel mirror must be deterministic");
    assert!((run1[3].3.min.x - (-20.0)).abs() < 1e-6 && (run1[3].3.max.x - (-10.0)).abs() < 1e-6);
    assert!((run1[4].3.min.x - (-40.0)).abs() < 1e-6 && (run1[4].3.max.x - (-30.0)).abs() < 1e-6);
    assert!((run1[5].3.min.x - (-60.0)).abs() < 1e-6 && (run1[5].3.max.x - (-50.0)).abs() < 1e-6);

    // 3. Multi-body Fillet across 3 bodies in one feature.
    let mut doc = Document::new("par fillet");
    for i in 0..3 {
        block(&mut doc, &format!("F{i}"), Vec3::new(30.0 * i as f64, 0.0, 0.0), [10.0, 10.0, 10.0]);
    }
    doc.add_feature(
        FeatureKind::Fillet {
            faces: Vec::new(),
            edges: vec![Position(Vec3::new(5.0, 0.0, 10.0)), Position(Vec3::new(35.0, 0.0, 10.0)), Position(Vec3::new(65.0, 0.0, 10.0))],
            radius: "1".into(),
            body: None,
            style: Default::default(),
            fit: Default::default(),
            corner: Default::default(),
            setbacks: Vec::new(),
            turn: Default::default(),
            tangent_chain: false,
            edge_radii: Vec::new(),
            overflow: crate::FilletOverflow::RollPast,
        },
        None,
    )
    .unwrap();
    let run1 = eval_snapshot(&doc);
    let run2 = eval_snapshot(&doc);
    assert_eq!(run1, run2, "parallel fillet must be deterministic");
    let names: Vec<&str> = run1.iter().map(|(n, ..)| n.as_str()).collect();
    assert_eq!(names, vec!["F0", "F1", "F2"]);
    let expected_fillet_v = 1000.0 - 10.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    for (_, faces, vol, _) in &run1 {
        assert_eq!(*faces, 7);
        assert!((*vol - expected_fillet_v).abs() < 1e-3, "{vol} vs {expected_fillet_v}");
    }

    // 4. Multi-body Cut (3 surviving targets cut in parallel, 1 distant target pruned).
    let mut doc = Document::new("par cut");
    for i in 0..3 {
        block(&mut doc, &format!("C{i}"), Vec3::new(20.0 * i as f64, 0.0, 0.0), [10.0, 10.0, 10.0]);
    }
    block(&mut doc, "Far", Vec3::new(200.0, 0.0, 0.0), [10.0, 10.0, 10.0]);
    let mut model = Model::new();
    model.evaluate(&doc);
    doc.add_feature(
        FeatureKind::Box {
            corner: point_expr(Vec3::new(-5.0, 3.0, 3.0)),
            length: "60".into(),
            width: "4".into(),
            height: "4".into(),
            operation: Operation::Cut,
            centred: false,
            turn: None,
        },
        None,
    )
    .unwrap();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    assert_eq!(work.cut, 3, "only the 3 intersecting bodies should be cut: {work:?}");
    let run1 = eval_snapshot(&doc);
    let run2 = eval_snapshot(&doc);
    assert_eq!(run1, run2, "parallel cut must be deterministic");
    for (i, item) in run1.iter().enumerate().take(3) {
        assert!((item.2 - 840.0).abs() < 1e-4, "C{i}: {}", item.2);
    }
    assert!((run1[3].2 - 1000.0).abs() < 1e-6, "Far: {}", run1[3].2);

    // 5. Multi-body Scale and Move (copy + non-identity copy_frames composed into one transform).
    let mut doc = Document::new("par scale move");
    block(&mut doc, "S0", Vec3::new(0.0, 0.0, 0.0), [10.0, 10.0, 10.0]);
    block(&mut doc, "S1", Vec3::new(30.0, 0.0, 0.0), [10.0, 10.0, 10.0]);
    doc.add_feature(
        FeatureKind::Scale {
            body_features: Vec::new(),
            bodies: vec![BodyName("S0".into()), BodyName("S1".into())],
            origin: Position(Vec3::ZERO),
            about: None,
            factor: "2".into(),
            factors: None,
            keeps_thread_records: false,
        },
        None,
    )
    .unwrap();
    let frame = rigid(Vec3::new(0.0, 0.0, 20.0), Vec3::ZERO, Vec3::Z, 0.0);
    doc.add_feature(
        FeatureKind::Move {
            body_features: Vec::new(),
            bodies: vec![BodyName("S0".into()), BodyName("S1".into())],
            translate: ["0".into(), "50".into(), "0".into()],
            rotate_axis: None,
            rotate_about: None,
            origin: None,
            angle: None,
            copy: true,
            copy_frames: vec![frame, frame],
            carry: Vec::new(),
            leave: Vec::new(),
        },
        None,
    )
    .unwrap();
    let run1 = eval_snapshot(&doc);
    let run2 = eval_snapshot(&doc);
    assert_eq!(run1.len(), 4);
    assert_eq!(run1, run2, "parallel scale + move copy must be deterministic");
    for (_, _, vol, _) in &run1 {
        assert!((*vol - 8000.0).abs() < 1e-4, "{vol}");
    }
    assert!(run1[2].3.min.dist(Vec3::new(0.0, 50.0, 20.0)) < 1e-6, "{:?}", run1[2].3);
    assert!(run1[2].3.max.dist(Vec3::new(20.0, 70.0, 40.0)) < 1e-6, "{:?}", run1[2].3);
    assert!(run1[3].3.min.dist(Vec3::new(60.0, 50.0, 20.0)) < 1e-6, "{:?}", run1[3].3);
    assert!(run1[3].3.max.dist(Vec3::new(80.0, 70.0, 40.0)) < 1e-6, "{:?}", run1[3].3);
}

/// `world_state_moved_reusing` and `body_frames_with_source` with nested multi-occurrence
/// subassemblies, sketches, constructions, and cosmetic threads produce exact placements and
/// identical outputs across cache reuse and occurrence moves.
#[test]
fn world_state_moved_reusing_and_body_frames_match_nested_assembly() {
    let mut doc = Document::new("nested world");
    let sub = doc.add_component(Some("Sub"), 0).unwrap();
    let part = doc.add_component(Some("Part"), sub).unwrap();

    // Place Sub at x = 10 and a second instance at x = 100.
    let occ_sub1 = doc.occurrence_of(sub).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ_sub1).unwrap().transform = rigid(Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    let occ_sub2 = doc.add_occurrence(sub, 0, rigid(Vec3::new(100.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0)).unwrap();

    // Place Part inside Sub at y = 10 and a second instance at y = 40.
    let occ_part1 = doc.occurrence_of(part).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ_part1).unwrap().transform = rigid(Vec3::new(0.0, 10.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    let _occ_part2 = doc.add_occurrence(part, sub, rigid(Vec3::new(0.0, 40.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0)).unwrap();

    // Root body, sketch, and construction plane.
    block(&mut doc, "RootBox", Vec3::ZERO, [5.0, 5.0, 5.0]);
    let root_sk = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(5.0, 0.0)), Some("RootSk")).unwrap();
    let offset_xy = |d: &str| FeatureKind::ConstructionPlane {
        plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: d.into() },
    };
    let root_cp = doc.add_feature(offset_xy("1"), Some("RootCP")).unwrap();

    // Sub sketch and construction plane.
    let sub_sk = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(6.0, 0.0)), Some("SubSk")).unwrap();
    doc.feature_mut(sub_sk).unwrap().component = sub;
    let sub_cp = doc.add_feature(offset_xy("3"), Some("SubCP")).unwrap();
    doc.feature_mut(sub_cp).unwrap().component = sub;

    // Part sketch, construction plane, cylinder, and cosmetic thread.
    let part_sk = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(7.0, 0.0)), Some("PartSk")).unwrap();
    doc.feature_mut(part_sk).unwrap().component = part;
    let part_cp = doc.add_feature(offset_xy("5"), Some("PartCP")).unwrap();
    doc.feature_mut(part_cp).unwrap().component = part;
    let cyl = doc
        .add_feature(
            FeatureKind::Cylinder {
                base: point_expr(Vec3::ZERO),
                axis: crate::dir_expr(Vec3::Z),
                radius: "3".into(),
                height: "12".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            Some("Pin"),
        )
        .unwrap();
    doc.feature_mut(cyl).unwrap().component = part;
    let tap = doc.add_feature(marking(Vec3::new(3.0, 0.0, 6.0)), Some("Tap")).unwrap();
    doc.feature_mut(tap).unwrap().component = part;

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    let st = model.state();
    assert_eq!(st.bodies.len(), 2);
    assert_eq!(st.sketches.len(), 3);
    assert_eq!(st.construct.len(), 3);
    assert_eq!(st.threads.len(), 1);

    let frames = doc.body_frames_with_source(&st);
    let mut cache = PlacedBodies::default();
    let empty_moves = BTreeMap::new();
    let world = world_state_moved_reusing(&doc, &st, &empty_moves, &mut cache).unwrap();

    // 1 root body + 2*2 nested Part placements = 5 world bodies.
    assert_eq!(frames.len(), 5);
    assert_eq!(world.bodies.len(), 5);
    for ((wname, def, comp, _, mat), wb) in frames.iter().zip(&world.bodies) {
        assert_eq!(wname, &wb.name);
        assert_eq!(def, wb.definition_name());
        assert_eq!(*comp, wb.component);
        assert_eq!(*mat, *wb.source_transform);
    }

    // Sketches and constructions belong only to each component's primary (first) placement.
    assert_eq!(world.sketches.len(), 3);
    assert_eq!(world.construct.len(), 3);
    let find_sk = |feat: u64| world.sketches.iter().find(|s| s.feature == feat).unwrap();
    assert!(find_sk(root_sk).plane.origin.dist(Vec3::ZERO) < 1e-9);
    assert!(find_sk(sub_sk).plane.origin.dist(Vec3::new(10.0, 0.0, 0.0)) < 1e-9);
    assert!(find_sk(part_sk).plane.origin.dist(Vec3::new(10.0, 10.0, 0.0)) < 1e-9);

    let cp_origin = |feat: u64| match &world.construct.iter().find(|c| c.feature == feat).unwrap().geom {
        crate::construct::ConstructGeom::Plane(p) => p.origin,
        other => panic!("expected plane, got {other:?}"),
    };
    assert!(cp_origin(root_cp).dist(Vec3::new(0.0, 0.0, 1.0)) < 1e-9);
    assert!(cp_origin(sub_cp).dist(Vec3::new(10.0, 0.0, 3.0)) < 1e-9);
    assert!(cp_origin(part_cp).dist(Vec3::new(10.0, 10.0, 5.0)) < 1e-9);

    // Cosmetic threads appear on all 4 placements of Part, with matching body names and world axes.
    assert_eq!(world.threads.len(), 4);
    let mut thread_xy: Vec<(f64, f64)> = world.threads.iter().map(|t| (t.axis_point.x, t.axis_point.y)).collect();
    thread_xy.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let expected_xy = [(10.0, 10.0), (10.0, 40.0), (100.0, 10.0), (100.0, 40.0)];
    for ((ax, ay), (ex, ey)) in thread_xy.iter().zip(expected_xy) {
        assert!((ax - ex).abs() < 1e-9 && (ay - ey).abs() < 1e-9, "({ax}, {ay}) vs ({ex}, {ey})");
    }
    for t in &world.threads {
        assert!(world.body(&t.body).is_some(), "thread body `{}` missing from world state", t.body);
    }

    // Reusing `PlacedBodies` with a moved second Sub occurrence shifts only its placements.
    let mut moves = BTreeMap::new();
    moves.insert(occ_sub2, rigid(Vec3::new(200.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    let moved_world = world_state_moved_reusing(&doc, &st, &moves, &mut cache).unwrap();
    assert_eq!(moved_world.bodies.len(), 5);
    assert_eq!(moved_world.threads.len(), 4);
    let mut moved_xy: Vec<(f64, f64)> = moved_world.threads.iter().map(|t| (t.axis_point.x, t.axis_point.y)).collect();
    moved_xy.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    for ((ax, ay), (ex, ey)) in moved_xy.iter().zip([(10.0, 10.0), (10.0, 40.0), (200.0, 10.0), (200.0, 40.0)]) {
        assert!((ax - ex).abs() < 1e-9 && (ay - ey).abs() < 1e-9, "({ax}, {ay}) vs ({ex}, {ey})");
    }
}

#[test]
fn placed_bodies_release_superseded_kernel_forms_while_keeping_active() {
    let mut doc = Document::new("placed bodies release");
    let comp_a = doc.add_component(Some("CompA"), 0).unwrap();
    let comp_b = doc.add_component(Some("CompB"), 0).unwrap();
    let occ_a = doc.occurrence_of(comp_a).unwrap().id;
    let occ_b = doc.occurrence_of(comp_b).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().transform = rigid(Vec3::new(20.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    doc.occurrences.iter_mut().find(|o| o.id == occ_b).unwrap().transform = rigid(Vec3::new(60.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);

    let feat_a = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "10".into(),
                width: "10".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("BoxA"),
        )
        .unwrap();
    doc.feature_mut(feat_a).unwrap().component = comp_a;
    let feat_b = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "10".into(),
                width: "10".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("BoxB"),
        )
        .unwrap();
    doc.feature_mut(feat_b).unwrap().component = comp_b;

    let mut model = Model::new();
    model.evaluate(&doc);
    let st = model.state();
    let mut cache = PlacedBodies::default();
    let empty = BTreeMap::new();
    let world1 = world_state_moved_reusing(&doc, &st, &empty, &mut cache).unwrap();
    let a1 = world1.bodies.iter().find(|b| b.component == comp_a).unwrap().clone();
    let b1 = world1.bodies.iter().find(|b| b.component == comp_b).unwrap().clone();

    assert!(a1.body.smlib_refusal().is_none());
    assert!(a1.body.nearest_face(Vec3::new(25.0, 5.0, 15.0)).is_some());
    assert!(b1.body.smlib_refusal().is_none());
    assert!(b1.body.nearest_face(Vec3::new(65.0, 5.0, 15.0)).is_some());
    assert!(a1.body.holds_kernel_form());
    assert!(b1.body.holds_kernel_form());

    let mut moves = BTreeMap::new();
    moves.insert(occ_a, rigid(Vec3::new(45.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    let world2 = world_state_moved_reusing(&doc, &st, &moves, &mut cache).unwrap();
    assert!(!a1.body.holds_kernel_form(), "superseded placed copy must release its kernel forms");
    assert!(b1.body.holds_kernel_form(), "reused active placed copy must retain its kernel forms");
    let b2 = world2.bodies.iter().find(|b| b.component == comp_b).unwrap();
    assert!(b2.body.holds_kernel_form());
}

#[test]
fn saved_model_states_share_origin_frames() {
    use crate::joints::{Joint, JointKind, JointOrigin, Snap};
    let mut doc = Document::new("shared origin frames");
    let comp_a = doc.add_component(Some("A"), 0).unwrap();
    let comp_b = doc.add_component(Some("B"), 0).unwrap();
    let occ_a = doc.occurrences.iter().find(|o| o.component == comp_a).unwrap().id;
    let occ_b = doc.occurrences.iter().find(|o| o.component == comp_b).unwrap().id;

    let add_box = |doc: &mut Document, comp: u64, origin: Vec3| {
        let id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(origin),
                    length: "10 mm".into(),
                    width: "10 mm".into(),
                    height: "10 mm".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        doc.feature_mut(id).unwrap().component = comp;
    };
    add_box(&mut doc, comp_a, Vec3::ZERO);
    add_box(&mut doc, comp_b, Vec3::new(20.0, 0.0, 0.0));
    add_box(&mut doc, comp_b, Vec3::new(40.0, 0.0, 0.0));

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    let pick = Vec3::new(5.0, 5.0, 10.0);
    let face = joints::face_name_at(&doc, &model.state(), comp_a, pick, false).unwrap();
    let origin_a = JointOrigin::new(occ_a, Snap::FaceCenter { pick, face: Some(face), x: None });
    doc.assembly.joints.push(Joint {
        id: 1,
        name: "J1".into(),
        kind: JointKind::Rigid,
        a: origin_a.clone(),
        b: JointOrigin::new(occ_b, Snap::Point { point: Vec3::ZERO, z: None, x: None }),
        values: Vec::new(),
        limits: Vec::new(),
        dynamics: Vec::new(),
        flip: false,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
    });
    model.evaluate(&doc);
    let saved = model.saved(&doc).expect("saved model");
    let adopted = Model::adopt(&doc, &saved).expect("adopt saved model");
    assert_eq!(adopted.results.len(), 3);

    let first = &adopted.results[0].state;
    for r in &adopted.results[1..] {
        assert!(r.state.origin_frames.shares(&first.origin_frames), "adopted states must share one OriginFrames cache");
    }
    assert_eq!(first.origin_resolutions(), 0);
    let frame0 = joints::resolve_origin(&doc, first, &origin_a).unwrap();
    assert_eq!(first.origin_resolutions(), 1);
    let frame2 = joints::resolve_origin(&doc, &adopted.results[2].state, &origin_a).unwrap();
    assert_eq!(frame0, frame2);
    assert_eq!(
        adopted.results[2].state.origin_resolutions(),
        1,
        "resolving the same origin on a later adopted state must reuse the shared OriginFrames cache"
    );
}

/// Replays main's eager per-step joint solving over `model.results` (solving on the initial empty
/// state and after every `CapturePosition` or body-changing feature `< marker`), so tests can
/// compare `CaptureStepper`'s lazy solves directly against main's eager solve rather than only
/// comparing lazy runs with each other.
fn eager_capture_occurrences(doc: &Document, model: &Model) -> BTreeMap<u64, Mat> {
    let vals = super::evaluation_values(doc).0;
    let mut d = doc.clone();
    for o in &mut d.occurrences {
        if let Some(base) = o.base_transform {
            o.transform = base;
        }
    }
    for j in &mut d.assembly.joints {
        if j.kind == crate::joints::JointKind::Rigid {
            continue;
        }
        if let Some(base) = &j.base_values {
            let dofs = j.kind.dofs().len();
            let mut q = base.clone();
            q.resize(dofs, 0.0);
            for i in 0..dofs {
                let expr = j.base_exprs.get(i).and_then(|e| e.clone());
                if let Some(e) = &expr {
                    let kind = if j.kind.is_angle(i) { crate::expr::Kind::Angle } else { crate::expr::Kind::Length };
                    if let Ok(v) = super::val(&vals, e, kind)
                        && v.is_finite()
                        && v.abs() < 1e9
                        && let Some(slot) = q.get_mut(i)
                    {
                        *slot = v;
                    }
                }
                j.exprs.set_value(i, expr);
            }
            crate::joints::clamp(j, &mut q);
            j.values = q;
        }
    }
    let solve = |d: &mut Document, state: &ModelState| {
        if !d.assembly.joints.iter().any(|j| !j.suppressed) {
            return;
        }
        let has_base_joints = d.assembly.joints.iter().any(|j| !j.suppressed && j.base_values.is_some());
        let mut sol = crate::joints::solve_holding_with_analysis(d, state, &BTreeMap::new(), crate::joints::Analysis::Placement);
        if !has_base_joints {
            let moved_occs: std::collections::BTreeSet<u64> = d
                .features
                .iter()
                .filter_map(|f| match &f.kind {
                    FeatureKind::CapturePosition { moves, .. } => Some(moves.iter().map(|m| m.occurrence)),
                    _ => None,
                })
                .flatten()
                .collect();
            sol.world.retain(|occ, _| !moved_occs.contains(occ));
        }
        if !sol.world.is_empty() || !sol.values.is_empty() {
            d.apply_joint_solution(&sol);
        }
    };
    solve(&mut d, &ModelState::default());
    let marker = doc.marker.unwrap_or(usize::MAX);
    let mut prev_state = Arc::new(ModelState::default());
    for (i, (f, r)) in doc.features.iter().zip(&model.results).enumerate() {
        if i >= marker || f.suppressed || r.skipped || r.error.is_some() {
            continue;
        }
        let is_capture = if let FeatureKind::CapturePosition { moves, joints } = &f.kind {
            let _ = d.apply_capture_position_step(&vals, moves);
            for cj in joints {
                let resolved = crate::assembly::eval_captured_joint(&d, &vals, cj).unwrap_or_else(|_| cj.clone());
                if let Some(j) = d.assembly.joints.iter_mut().find(|j| j.id == resolved.joint)
                    && j.kind != crate::joints::JointKind::Rigid
                {
                    let dofs = j.kind.dofs().len();
                    let mut q = resolved.values.clone();
                    q.resize(dofs, 0.0);
                    crate::joints::clamp(j, &mut q);
                    j.values = q;
                    for k in 0..dofs {
                        j.exprs.set_value(k, resolved.exprs.get(k).and_then(|e| e.clone()));
                    }
                }
            }
            true
        } else {
            false
        };
        if is_capture || super::bodies_changed(&prev_state, &r.state) {
            solve(&mut d, &r.state);
        }
        prev_state = r.state.clone();
    }
    d.occurrences.into_iter().map(|o| (o.id, o.transform)).collect()
}

fn assert_occurrences_close(actual: &BTreeMap<u64, Mat>, expected: &BTreeMap<u64, Mat>, label: &str) {
    assert_eq!(actual.len(), expected.len(), "{label}: occurrence count mismatch");
    for (occ, exp) in expected {
        let act = actual.get(occ).unwrap_or_else(|| panic!("{label}: missing occurrence {occ}"));
        for (c, (ac, ec)) in act.iter().zip(exp.iter()).enumerate() {
            for (r, (av, ev)) in ac.iter().zip(ec.iter()).enumerate() {
                assert!((av - ev).abs() < 1e-9, "{label}: occ {occ} mat[{c}][{r}] = {av} vs eager {ev}");
            }
        }
    }
}

#[test]
fn capture_position_lazy_step_joints_match_cold_and_reduce_solves() {
    use crate::joints::{Joint, JointKind, JointOrigin, Snap};
    let mut doc = Document::new("lazy capture step joints");
    let comp_a = doc.add_component(Some("A"), 0).unwrap();
    let comp_b = doc.add_component(Some("B"), 0).unwrap();
    let comp_c = doc.add_component(Some("C"), 0).unwrap();
    let occ_a = doc.occurrences.iter().find(|o| o.component == comp_a).unwrap().id;
    let occ_b = doc.occurrences.iter().find(|o| o.component == comp_b).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().base_transform = Some(IDENTITY);
    doc.add_user_param("dx", "25 mm", Some("mm"), None).unwrap();

    let add_box = |doc: &mut Document, comp: u64, origin: Vec3| {
        let id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(origin),
                    length: "10 mm".into(),
                    width: "10 mm".into(),
                    height: "10 mm".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        doc.feature_mut(id).unwrap().component = comp;
        id
    };
    add_box(&mut doc, comp_a, Vec3::ZERO);
    add_box(&mut doc, comp_b, Vec3::ZERO);
    for k in 0..10 {
        add_box(&mut doc, comp_c, Vec3::new(f64::from(k) * 15.0, 40.0, 0.0));
    }

    let plane_a = doc
        .add_feature(
            FeatureKind::ConstructionPlane {
                plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "YZ".into() }), distance: "5 mm".into() },
            },
            Some("PlaneA"),
        )
        .unwrap();
    doc.feature_mut(plane_a).unwrap().component = comp_a;

    // Resolve face names on A and B before adding the joint and CapturePosition.
    let mut seed = Model::new();
    seed.evaluate(&doc);
    let pick = Vec3::new(5.0, 5.0, 10.0);
    let face_a = joints::face_name_at(&doc, &seed.state(), comp_a, pick, false).unwrap();
    let face_b = joints::face_name_at(&doc, &seed.state(), comp_b, pick, false).unwrap();

    doc.assembly.joints.push(Joint {
        id: 1,
        name: "SlideAB".into(),
        kind: JointKind::Slider,
        a: JointOrigin::new(occ_a, Snap::FaceCenter { pick, face: Some(face_a), x: None }),
        b: JointOrigin::new(occ_b, Snap::FaceCenter { pick, face: Some(face_b), x: None }),
        values: vec![15.0],
        limits: vec![None],
        dynamics: Vec::new(),
        flip: false,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: Some(vec![15.0]),
        base_values: Some(vec![0.0]),
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
    });

    doc.add_feature(
        FeatureKind::CapturePosition {
            moves: vec![CapturedOccurrenceMove {
                occurrence: occ_a,
                space: MoveSpace::Local,
                translate: ["dx".into(), "0".into(), "0".into()],
                origin: None,
                rotate_axis: None,
                angle: None,
                rotation: None,
                path: None,
            }],
            joints: vec![CapturedJoint { joint: 1, values: vec![15.0], exprs: Vec::new() }],
        },
        Some("CaptureAB"),
    )
    .unwrap();

    for k in 10..20 {
        add_box(&mut doc, comp_c, Vec3::new(f64::from(k) * 15.0, 40.0, 0.0));
    }

    let mut sk = Sketch::new();
    let p0 = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let p1 = sk.add_point(Vec2::new(10.0, 0.0), None).unwrap();
    sk.add_line_pts(p0, p1, None).unwrap();
    sk.add_link(
        solidcraft_sketch::LinkKind::Project,
        solidcraft_sketch::LinkSource::ConstructionPlane { feature: plane_a },
        &[solidcraft_sketch::LinkGeom::Line(Vec2::new(30.0, -5.0), Vec2::new(30.0, 5.0))],
    )
    .unwrap();
    let sk_id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("SkB")).unwrap();
    doc.feature_mut(sk_id).unwrap().component = comp_b;

    let mut cold = Model::new();
    cold.no_cache = true;
    cold.evaluate(&doc);
    assert!(cold.results.iter().all(|r| r.error.is_none()), "{:?}", cold.results);

    let mut model = Model::new();
    let eval_counts = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    assert_eq!(model.resolved_occurrences(), cold.resolved_occurrences());
    assert_eq!(model.resolved_joints(), cold.resolved_joints());
    let eager = eager_capture_occurrences(&doc, &model);
    assert_occurrences_close(model.resolved_occurrences(), &eager, "slider lazy vs eager");
    let ta = model.resolved_occurrences().get(&occ_a).expect("occ_a transform");
    let tb = model.resolved_occurrences().get(&occ_b).expect("occ_b transform");
    assert!(apply_point(ta, Vec3::ZERO).dist(Vec3::new(25.0, 0.0, 0.0)) < 1e-6, "occ_a shifted by dx=25mm");
    assert!(
        apply_point(tb, pick).dist(Vec3::new(30.0, 5.0, 25.0)) < 1e-6,
        "slider on built face must land pick at (30, 5, 25), got {:?}",
        apply_point(tb, pick)
    );
    assert!(
        eval_counts.step_joint_solves <= 4,
        "lazy component-scoped joints should avoid solving on every unrelated feature, got {}",
        eval_counts.step_joint_solves
    );

    let current_counts = counted(|| assert!(model.is_current(&doc)));
    assert!(
        current_counts.step_joint_solves <= 3,
        "is_current should only flush joints before placement-reading features, got {}",
        current_counts.step_joint_solves
    );

    let saved = model.saved(&doc).expect("saved model");
    let mut adopted = None;
    let adopt_counts = counted(|| {
        adopted = Some(Model::adopt(&doc, &saved).expect("adopt saved model"));
    });
    let mut adopted = adopted.unwrap();
    assert_eq!(adopted.resolved_occurrences(), model.resolved_occurrences());
    assert_eq!(adopted.resolved_joints(), model.resolved_joints());
    assert!(adopted.is_current(&doc));
    assert!(
        adopt_counts.step_joint_solves <= 4,
        "single-pass adopt with lazy joints should not re-solve across a second pass, got {}",
        adopt_counts.step_joint_solves
    );

    // An incremental edit in unrelated component C reuses the single-pass adopted cache and
    // skips solving joints across the unchanged prefix.
    add_box(&mut doc, comp_c, Vec3::new(400.0, 40.0, 0.0));
    let edit_counts = counted(|| adopted.evaluate(&doc));
    assert_eq!(adopted.last_recomputed, 1);
    assert!(
        edit_counts.step_joint_solves <= 3,
        "incremental edit on unrelated component should not solve per prefix feature, got {}",
        edit_counts.step_joint_solves
    );
}

#[test]
fn parallel_sketch_cache_load_matches_evaluated_sketches() {
    let mut doc = Document::new("parallel sketch cache");
    let planes = ["XY", "XZ", "YZ"];
    let mut first_rect = None;
    for i in 0..20usize {
        let mut sk = Sketch::new();
        let off = i as f64 * 5.0;
        if i % 2 == 0 {
            let p = [
                sk.add_point(Vec2::new(off, 0.0), None).unwrap(),
                sk.add_point(Vec2::new(off + 10.0, 0.0), None).unwrap(),
                sk.add_point(Vec2::new(off + 10.0, 10.0), None).unwrap(),
                sk.add_point(Vec2::new(off, 10.0), None).unwrap(),
            ];
            for k in 0..4 {
                sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
            }
        } else {
            let a = sk.add_point(Vec2::new(off, 0.0), None).unwrap();
            let b = sk.add_point(Vec2::new(off + 8.0, 4.0), None).unwrap();
            sk.add_line_pts(a, b, None).unwrap();
        }
        let id = doc
            .add_feature(
                FeatureKind::Sketch { plane: PlaneRef::Origin { name: planes[i % planes.len()].into() }, sketch: sk },
                Some(&format!("Sk{i}")),
            )
            .unwrap();
        if first_rect.is_none() {
            first_rect = Some(id);
        }
    }
    doc.add_feature(
        FeatureKind::Extrude {
            target_features: Vec::new(),
            sketch: crate::SketchId(first_rect.unwrap()),
            profiles: ProfileSel::Indices { indices: vec![0] },
            extent: serde_json::from_value(serde_json::json!({"distance": "5 mm"})).unwrap(),
            operation: Operation::NewBody,
            targets: Vec::new(),
            thin: None,
        },
        None,
    )
    .unwrap();

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    let saved = model.saved(&doc).expect("saved model");
    assert_eq!(saved.records["sketches"].as_array().map(Vec::len), Some(20));

    let mut adopted = Model::adopt(&doc, &saved).expect("adopt saved model");
    assert_eq!(adopted.state().sketches.len(), model.state().sketches.len());
    for (a, b) in adopted.state().sketches.iter().zip(&model.state().sketches) {
        assert_eq!(a.feature, b.feature);
        assert_eq!(a.name, b.name);
        assert_eq!(a.plane, b.plane);
        assert_eq!(a.profiles.len(), b.profiles.len());
        assert_eq!(a.profiles_3d.len(), b.profiles_3d.len());
        assert_eq!(a.ends, b.ends);
        assert_eq!(a.sketch.points.len(), b.sketch.points.len());
        assert_eq!(a.sketch.curves.len(), b.sketch.curves.len());
    }
    assert!(adopted.is_current(&doc));
    adopted.evaluate(&doc);
    assert_eq!(adopted.last_recomputed, 0);
}

#[test]
fn capture_position_preserves_last_valid_joint_pose_when_body_removed() {
    use crate::joints::{Joint, JointKind, JointOrigin, Snap};
    let mut doc = Document::new("batch remove preserves joint pose");
    let comp_a = doc.add_component(Some("A"), 0).unwrap();
    let comp_b = doc.add_component(Some("B"), 0).unwrap();
    let occ_a = doc.occurrences.iter().find(|o| o.component == comp_a).unwrap().id;
    let occ_b = doc.occurrences.iter().find(|o| o.component == comp_b).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().grounded = true;
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().base_transform = Some(IDENTITY);
    doc.occurrences.iter_mut().find(|o| o.id == occ_b).unwrap().base_transform = Some(IDENTITY);

    let add_box = |doc: &mut Document, comp: u64, name: &str| {
        let id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::ZERO),
                    length: "10 mm".into(),
                    width: "10 mm".into(),
                    height: "10 mm".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.component = comp;
        f.body_names = vec![name.into()];
    };
    add_box(&mut doc, comp_a, "ABox");
    add_box(&mut doc, comp_b, "BBox");

    let mut seed = Model::new();
    seed.evaluate(&doc);
    let pick = Vec3::new(5.0, 5.0, 10.0);
    let face_b = joints::face_name_at(&doc, &seed.state(), comp_b, pick, false).unwrap();

    doc.assembly.joints.push(Joint {
        id: 1,
        name: "RigidAB".into(),
        kind: JointKind::Rigid,
        a: JointOrigin::new(occ_a, Snap::Point { point: Vec3::new(50.0, 0.0, 0.0), z: None, x: None }),
        b: JointOrigin::new(occ_b, Snap::FaceCenter { pick, face: Some(face_b), x: None }),
        values: Vec::new(),
        limits: Vec::new(),
        dynamics: Vec::new(),
        flip: false,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
    });

    // Remove the only box in jointed component B without any intervening placement-reading feature.
    let rem = doc.add_feature(FeatureKind::Remove { bodies: vec!["BBox".into()], body_features: Vec::new() }, Some("RemoveB")).unwrap();
    doc.feature_mut(rem).unwrap().component = comp_b;

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let eager = eager_capture_occurrences(&doc, &model);
    assert_occurrences_close(model.resolved_occurrences(), &eager, "remove preserves pose vs eager");
    let t = model.resolved_occurrences().get(&occ_b).expect("occ_b transform");
    let landed = apply_point(t, pick);
    assert!(landed.dist(Vec3::new(50.0, 0.0, 0.0)) < 1e-6, "batched create + remove must preserve the last valid joint pose, landed at {landed:?}");

    let saved = model.saved(&doc).expect("saved model");
    let adopted = Model::adopt(&doc, &saved).expect("adopt saved model");
    assert_eq!(adopted.resolved_occurrences(), model.resolved_occurrences());
    assert!(adopted.is_current(&doc));
}

#[test]
fn capture_position_keeps_the_centered_pose_after_a_wall_is_removed() {
    use crate::joints::{Constraint, Joint, JointKind, JointOrigin, Snap};
    let mut doc = Document::new("last valid Center pose");
    let slot = doc.add_component(Some("Slot"), 0).unwrap();
    let slider = doc.add_component(Some("Slider"), 0).unwrap();
    let wall_occ = doc.occurrences.iter_mut().find(|o| o.component == slot).unwrap();
    wall_occ.grounded = true;
    wall_occ.base_transform = Some(IDENTITY);
    let wall_occ = wall_occ.id;
    let slider_occ = doc.occurrences.iter().find(|o| o.component == slider).unwrap().id;
    for (x, name) in [(0.0, "Left"), (30.0, "Right")] {
        let id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::new(x, 0.0, 0.0)),
                    length: "10 mm".into(),
                    width: "10 mm".into(),
                    height: "10 mm".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.component = slot;
        f.body_names = vec![name.into()];
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    let [a, b] = [10.0, 30.0].map(|x| joints::between_face_pick(&doc, &model.state(), slot, Vec3::new(x, 5.0, 5.0)).unwrap());
    doc.assembly.joints.push(Joint {
        id: 1,
        name: "Center1".into(),
        kind: JointKind::Planar,
        a: JointOrigin::new(wall_occ, Snap::BetweenFaces { a, b, snap: None }),
        b: JointOrigin::new(slider_occ, Snap::Frame { origin: Vec3::ZERO, z: Vec3::X, x: None }),
        values: vec![0.0; 3],
        limits: vec![None; 3],
        dynamics: Vec::new(),
        flip: false,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: Some(Constraint::Center),
    });

    // No intervening feature reads the pose. The solve must still see both walls once.
    let rem = doc.add_feature(FeatureKind::Remove { bodies: vec!["Right".into()], body_features: Vec::new() }, Some("RemoveRight")).unwrap();
    doc.feature_mut(rem).unwrap().component = slot;
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let eager = eager_capture_occurrences(&doc, &model);
    assert_occurrences_close(model.resolved_occurrences(), &eager, "Center after wall removal");
    let landed = apply_point(&model.resolved_occurrences()[&slider_occ], Vec3::ZERO);
    assert!((landed.x - 20.0).abs() < 1e-6, "last valid Center pose was at x = 20, got {landed:?}");
}

#[test]
fn capture_position_revolute_joint_on_built_faces_matches_eager_solve() {
    use crate::joints::{Joint, JointKind, JointOrigin, Snap, XRef};
    let mut doc = Document::new("revolute built faces vs eager");
    let comp_a = doc.add_component(Some("A"), 0).unwrap();
    let comp_b = doc.add_component(Some("B"), 0).unwrap();
    let comp_c = doc.add_component(Some("C"), 0).unwrap();
    let occ_a = doc.occurrences.iter().find(|o| o.component == comp_a).unwrap().id;
    let occ_b = doc.occurrences.iter().find(|o| o.component == comp_b).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().grounded = true;
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().base_transform = Some(IDENTITY);
    doc.occurrences.iter_mut().find(|o| o.id == occ_b).unwrap().base_transform = Some(IDENTITY);

    let add_box = |doc: &mut Document, comp: u64, origin: Vec3, name: Option<&str>| {
        let id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(origin),
                    length: "10 mm".into(),
                    width: "10 mm".into(),
                    height: "10 mm".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.component = comp;
        if let Some(n) = name {
            f.body_names = vec![n.into()];
        }
        id
    };
    add_box(&mut doc, comp_a, Vec3::ZERO, Some("ABox"));
    add_box(&mut doc, comp_b, Vec3::ZERO, Some("BBox"));
    add_box(&mut doc, comp_b, Vec3::new(20.0, 0.0, 0.0), Some("BExtra"));
    for k in 0..10 {
        add_box(&mut doc, comp_c, Vec3::new(f64::from(k) * 15.0, 40.0, 0.0), None);
    }

    let plane_a = doc
        .add_feature(
            FeatureKind::ConstructionPlane {
                plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "YZ".into() }), distance: "5 mm".into() },
            },
            Some("PlaneA"),
        )
        .unwrap();
    doc.feature_mut(plane_a).unwrap().component = comp_a;

    let mut seed = Model::new();
    seed.evaluate(&doc);
    let pick = Vec3::new(5.0, 5.0, 10.0);
    let face_a = joints::face_name_at(&doc, &seed.state(), comp_a, pick, false).unwrap();
    let face_b = joints::face_name_at(&doc, &seed.state(), comp_b, pick, false).unwrap();

    // Remove an extra body in jointed component B without any intervening placement read to
    // exercise the `Modified` solve boundary before CapturePosition drives the revolute joint.
    let rem = doc.add_feature(FeatureKind::Remove { bodies: vec!["BExtra".into()], body_features: Vec::new() }, Some("RemoveBExtra")).unwrap();
    doc.feature_mut(rem).unwrap().component = comp_b;

    let angle = std::f64::consts::FRAC_PI_2;
    doc.assembly.joints.push(Joint {
        id: 1,
        name: "RevAB".into(),
        kind: JointKind::Revolute,
        a: JointOrigin::new(occ_a, Snap::FaceCenter { pick, face: Some(face_a), x: Some(XRef::Dir(Vec3::X)) }),
        b: JointOrigin::new(occ_b, Snap::FaceCenter { pick, face: Some(face_b), x: Some(XRef::Dir(Vec3::X)) }),
        values: vec![angle],
        limits: vec![None],
        dynamics: Vec::new(),
        flip: true,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: Some(vec![angle]),
        base_values: Some(vec![0.0]),
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
    });

    doc.add_feature(
        FeatureKind::CapturePosition { moves: Vec::new(), joints: vec![CapturedJoint { joint: 1, values: vec![angle], exprs: Vec::new() }] },
        Some("CaptureRev"),
    )
    .unwrap();

    for k in 10..20 {
        add_box(&mut doc, comp_c, Vec3::new(f64::from(k) * 15.0, 40.0, 0.0), None);
    }

    let mut sk = Sketch::new();
    let p0 = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let p1 = sk.add_point(Vec2::new(10.0, 0.0), None).unwrap();
    sk.add_line_pts(p0, p1, None).unwrap();
    sk.add_link(
        solidcraft_sketch::LinkKind::Project,
        solidcraft_sketch::LinkSource::ConstructionPlane { feature: plane_a },
        &[solidcraft_sketch::LinkGeom::Line(Vec2::new(0.0, 5.0), Vec2::new(10.0, 5.0))],
    )
    .unwrap();
    let sk_id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("SkRevB")).unwrap();
    doc.feature_mut(sk_id).unwrap().component = comp_b;

    let mut model = Model::new();
    let eval_counts = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    let eager = eager_capture_occurrences(&doc, &model);
    assert_occurrences_close(model.resolved_occurrences(), &eager, "revolute lazy vs eager");

    let tb = model.resolved_occurrences().get(&occ_b).expect("occ_b transform");
    let pivot = apply_point(tb, pick);
    assert!(pivot.dist(pick) < 1e-6, "revolute pivot must stay at {pick:?}, got {pivot:?}");
    let tip = apply_point(tb, Vec3::new(10.0, 5.0, 10.0));
    assert!(tip.dist(Vec3::new(5.0, 10.0, 10.0)) < 1e-6, "90 deg revolute must rotate (10, 5, 10) to (5, 10, 10), got {tip:?}");
    assert!(
        eval_counts.step_joint_solves <= 5,
        "lazy revolute stepping should still skip unrelated component C boxes, got {}",
        eval_counts.step_joint_solves
    );

    let saved = model.saved(&doc).expect("saved model");
    let adopted = Model::adopt(&doc, &saved).expect("adopt saved model with revolute joint");
    assert_occurrences_close(adopted.resolved_occurrences(), &eager, "revolute adopt vs eager");
    assert!(adopted.is_current(&doc));
}

#[test]
fn capture_position_resolves_sketch_point_joint_when_sketch_appears() {
    use crate::joints::{Joint, JointKind, JointOrigin, Snap};
    let mut doc = Document::new("sketch point joint");
    let comp_a = doc.add_component(Some("A"), 0).unwrap();
    let comp_b = doc.add_component(Some("B"), 0).unwrap();
    let comp_c = doc.add_component(Some("C"), 0).unwrap();
    let occ_a = doc.occurrences.iter().find(|o| o.component == comp_a).unwrap().id;
    let occ_b = doc.occurrences.iter().find(|o| o.component == comp_b).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().grounded = true;
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().base_transform = Some(IDENTITY);
    doc.occurrences.iter_mut().find(|o| o.id == occ_b).unwrap().base_transform = Some(IDENTITY);

    let plane_a = doc
        .add_feature(
            FeatureKind::ConstructionPlane {
                plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "YZ".into() }), distance: "5 mm".into() },
            },
            Some("PlaneA"),
        )
        .unwrap();
    doc.feature_mut(plane_a).unwrap().component = comp_a;

    // A placement-reading feature before SkB flushes joints while SkB does not yet exist.
    let mut sk_flush = Sketch::new();
    let fp0 = sk_flush.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let fp1 = sk_flush.add_point(Vec2::new(5.0, 0.0), None).unwrap();
    sk_flush.add_line_pts(fp0, fp1, None).unwrap();
    sk_flush
        .add_link(
            solidcraft_sketch::LinkKind::Project,
            solidcraft_sketch::LinkSource::ConstructionPlane { feature: plane_a },
            &[solidcraft_sketch::LinkGeom::Line(Vec2::new(5.0, -5.0), Vec2::new(5.0, 5.0))],
        )
        .unwrap();
    let flush_id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk_flush }, Some("SkFlush")).unwrap();
    doc.feature_mut(flush_id).unwrap().component = comp_c;

    // Create the sketch referenced by Snap::SketchPoint with no bodies added anywhere.
    let mut sk_b = Sketch::new();
    let p0 = sk_b.add_point(Vec2::new(20.0, 0.0), None).unwrap();
    let p0_id = sk_b.points[p0].id.clone();
    let sk_b_id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk_b }, Some("SkB")).unwrap();
    doc.feature_mut(sk_b_id).unwrap().component = comp_b;

    doc.assembly.joints.push(Joint {
        id: 1,
        name: "SketchPtAB".into(),
        kind: JointKind::Rigid,
        a: JointOrigin::new(occ_a, Snap::Point { point: Vec3::new(100.0, 0.0, 0.0), z: None, x: None }),
        b: JointOrigin::new(occ_b, Snap::SketchPoint { sketch: sk_b_id, point: p0_id, x: None }),
        values: Vec::new(),
        limits: Vec::new(),
        dynamics: Vec::new(),
        flip: false,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
    });

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let t = model.resolved_occurrences().get(&occ_b).expect("occ_b transform");
    let landed = apply_point(t, Vec3::new(20.0, 0.0, 0.0));
    assert!(landed.dist(Vec3::new(100.0, 0.0, 0.0)) < 1e-6, "Snap::SketchPoint joint must re-solve when its sketch appears, landed at {landed:?}");

    let saved = model.saved(&doc).expect("saved model");
    let adopted = Model::adopt(&doc, &saved).expect("adopt saved model");
    assert_eq!(adopted.resolved_occurrences(), model.resolved_occurrences());
    assert!(adopted.is_current(&doc));
}

#[test]
fn capture_position_flushes_joints_for_foreign_revolve_axis_in_adopt() {
    use crate::joints::{Joint, JointKind, JointOrigin, Snap};
    let mut doc = Document::new("foreign revolve axis in adopt");
    let comp_a = doc.add_component(Some("A"), 0).unwrap();
    let comp_b = doc.add_component(Some("B"), 0).unwrap();
    let occ_a = doc.occurrences.iter().find(|o| o.component == comp_a).unwrap().id;
    let occ_b = doc.occurrences.iter().find(|o| o.component == comp_b).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().grounded = true;
    doc.occurrences.iter_mut().find(|o| o.id == occ_a).unwrap().base_transform = Some(IDENTITY);
    doc.occurrences.iter_mut().find(|o| o.id == occ_b).unwrap().base_transform = Some(IDENTITY);

    let add_box = |doc: &mut Document, comp: u64| {
        let id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::ZERO),
                    length: "10 mm".into(),
                    width: "10 mm".into(),
                    height: "10 mm".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        doc.feature_mut(id).unwrap().component = comp;
    };
    add_box(&mut doc, comp_a);
    add_box(&mut doc, comp_b);

    let mut seed = Model::new();
    seed.evaluate(&doc);
    let pick = Vec3::new(5.0, 5.0, 10.0);
    let face_b = joints::face_name_at(&doc, &seed.state(), comp_b, pick, false).unwrap();

    // Axis sketch owned by component B (at x = 0 locally; moved to x = 30 by the joint).
    let mut sk_axis = Sketch::new();
    let a0 = sk_axis.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let a1 = sk_axis.add_point(Vec2::new(0.0, 20.0), None).unwrap();
    let axis_idx = sk_axis.add_line_pts(a0, a1, None).unwrap();
    let axis_curve = sk_axis.curves[axis_idx].id.clone();
    let sk_axis_id =
        doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk_axis }, Some("SkAxisB")).unwrap();
    doc.feature_mut(sk_axis_id).unwrap().component = comp_b;

    // Profile sketch owned by root (component 0) at x in [40, 50].
    let mut sk_prof = Sketch::new();
    let p = [Vec2::new(40.0, 0.0), Vec2::new(50.0, 0.0), Vec2::new(50.0, 10.0), Vec2::new(40.0, 10.0)].map(|q| sk_prof.add_point(q, None).unwrap());
    for k in 0..4 {
        sk_prof.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
    }
    let sk_prof_id =
        doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk_prof }, Some("SkProfRoot")).unwrap();

    // Root-owned Revolve and SurfaceRevolve referencing the foreign sketch axis in component B.
    let rev = doc
        .add_feature(
            FeatureKind::Revolve {
                target_features: Vec::new(),
                sketch: SketchId(sk_prof_id),
                profiles: ProfileSel::All,
                axis: AxisRef::SketchLine { curve: axis_curve.clone(), sketch: Some(sk_axis_id) },
                angle: "180 deg".into(),
                operation: Operation::NewBody,
                targets: Vec::new(),
                angle2: None,
                symmetric: false,
                convention: Default::default(),
                join_profile_arcs: false,
                join_profile_curves: false,
                to: None,
                to_ref: None,
            },
            Some("RevRoot"),
        )
        .unwrap();
    doc.feature_mut(rev).unwrap().body_names = vec!["RevSolid".into()];

    let srev = doc
        .add_feature(
            FeatureKind::SurfaceRevolve {
                sketch: SketchId(sk_prof_id),
                profiles: Some(ProfileSel::All),
                curves: Vec::new(),
                axis: AxisRef::SketchLine { curve: axis_curve, sketch: Some(sk_axis_id) },
                angle: "180 deg".into(),
                angle2: None,
                symmetric: false,
                faced: true,
                stays_surface: true,
                whole_curves: false,
            },
            Some("SurfRevRoot"),
        )
        .unwrap();
    doc.feature_mut(srev).unwrap().body_names = vec!["RevSurf".into()];

    let mut unjointed = Model::new();
    unjointed.evaluate(&doc);
    assert!(unjointed.results.iter().all(|r| r.error.is_none()), "{:?}", unjointed.results);

    // Move component B to +30 mm along X via a joint; no placement-reading feature intervenes
    // before RevRoot / SurfRevRoot, so both must flush pending joints before reading the axis.
    doc.assembly.joints.push(Joint {
        id: 1,
        name: "ShiftB".into(),
        kind: JointKind::Rigid,
        a: JointOrigin::new(occ_a, Snap::Point { point: Vec3::new(35.0, 5.0, 10.0), z: Some(Vec3::Z), x: Some(Vec3::X) }),
        b: JointOrigin::new(occ_b, Snap::FaceCenter { pick, face: Some(face_b), x: Some(crate::joints::XRef::Dir(Vec3::X)) }),
        values: Vec::new(),
        limits: Vec::new(),
        dynamics: Vec::new(),
        flip: true,
        offset: 0.0,
        offset_xy: [0.0; 2],
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
    });

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    assert_ne!(
        model.state().body("RevSolid").unwrap().mesh().positions,
        unjointed.state().body("RevSolid").unwrap().mesh().positions,
        "root Revolve must flush pending joints before reading a foreign sketch axis"
    );
    assert_ne!(
        model.state().body("RevSurf").unwrap().mesh().positions,
        unjointed.state().body("RevSurf").unwrap().mesh().positions,
        "root SurfaceRevolve must flush pending joints before reading a foreign sketch axis"
    );

    let saved = model.saved(&doc).expect("saved model");
    let mut adopted = Model::adopt(&doc, &saved).expect("adopt saved model with foreign revolve axis");
    assert_eq!(adopted.resolved_occurrences(), model.resolved_occurrences());
    assert!(adopted.is_current(&doc));
    adopted.evaluate(&doc);
    assert_eq!(adopted.last_recomputed, 0);
}

/// Adding an unrelated component must not invalidate the evaluation cache (`EvalKey::whole`,
/// `EvalKey::reads`, `EvalKey::relative`, or `primed`) for existing features — including features
/// whose `Feature::reads` is `None` (#22662).
#[test]
fn adding_unrelated_component_keeps_eval_cache_warm() {
    let mut doc = Document::new("unrelated component cache");
    let comp_a = doc.add_component(Some("PartA"), 0).unwrap();
    let plate = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "20".into(),
                width: "20".into(),
                height: "6".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("Plate"),
        )
        .unwrap();
    doc.feature_mut(plate).unwrap().component = comp_a;
    let hole_f = doc.add_feature(hole(Vec3::new(10.0, 10.0, 6.0), Vec3::new(0.0, 0.0, -1.0), 3.0), Some("Hole1")).unwrap();
    doc.feature_mut(hole_f).unwrap().component = comp_a;

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    // Confirm the Hole feature exercises the `EvalKey::whole` path (`reads == None`).
    assert!(doc.feature(hole_f).unwrap().reads(&doc, &BTreeMap::new(), &model.state_before(hole_f)).is_none());

    // Add a new unrelated component (as `component.create` / `parts.insert` does).
    let _fastener = doc.add_component(Some("M5x10 BHCS"), 0).unwrap();

    // Force cache lookup (no `self.results` prefix reuse) using the shared EvalCache.
    let mut cached = Model { cache: model.cache.clone(), ..Model::new() };
    cached.evaluate(&doc);
    assert!(cached.results.iter().all(|r| r.error.is_none()));
    assert_eq!(cached.last_recomputed, 0, "adding an unrelated component must hit the eval cache");
    assert_eq!(cached.last_restored, doc.features.len());
    assert_eq!(full_eval_snapshot(&cached), full_eval_snapshot(&cold_model(&doc)));

    // Primed results evaluated before the unrelated component was added also remain valid.
    let mut primed = Model::new();
    primed.prime(&model);
    primed.evaluate(&doc);
    assert_eq!(primed.last_recomputed, 0, "adding an unrelated component must not invalidate primed results");
    assert_eq!(primed.last_restored, doc.features.len());
}

/// Toggling UI-only component metadata (`history_hidden`, `identification_color`, properties,
/// etc.) must not invalidate the evaluation cache or `evaluate_shared`'s placement proof (#22662).
#[test]
fn component_display_metadata_changes_keep_eval_cache_warm() {
    let mut doc = Document::new("component display metadata");
    let comp_a = doc.add_component(Some("PartA"), 0).unwrap();
    let plate = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "20".into(),
                width: "20".into(),
                height: "6".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("Plate"),
        )
        .unwrap();
    doc.feature_mut(plate).unwrap().component = comp_a;
    let hole_f = doc.add_feature(hole(Vec3::new(10.0, 10.0, 6.0), Vec3::new(0.0, 0.0, -1.0), 3.0), Some("Hole1")).unwrap();
    doc.feature_mut(hole_f).unwrap().component = comp_a;

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()));

    // Mutate every display/metadata-only field on PartA.
    let c = doc.components.iter_mut().find(|c| c.id == comp_a).unwrap();
    c.history_hidden = true;
    c.identification_color = Some([10, 20, 30]);
    c.identification_color_index = Some(42);
    c.properties.insert("finish".into(), "anodized".into());
    c.name_split = Some(crate::ComponentNameSplit { separator: "-".into(), left_property: "part".into(), right_property: "rev".into() });

    let mut cached = Model { cache: model.cache.clone(), ..Model::new() };
    cached.evaluate(&doc);
    assert!(cached.results.iter().all(|r| r.error.is_none()));
    assert_eq!(cached.last_recomputed, 0, "UI-only component changes must hit the eval cache");
    assert_eq!(cached.last_restored, doc.features.len());
    assert_eq!(full_eval_snapshot(&cached), full_eval_snapshot(&cold_model(&doc)));

    // Local-geometry shared evaluation proof also stays valid across UI-only component changes.
    let mut local_doc = Document::new("local display metadata");
    let comp_l = local_doc.add_component(Some("LocalPart"), 0).unwrap();
    let box_l = local_doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "10".into(),
                width: "10".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("Cube"),
        )
        .unwrap();
    local_doc.feature_mut(box_l).unwrap().component = comp_l;
    let mut shared_doc = Arc::new(local_doc);
    let mut shared_model = Model::new();
    assert!(shared_model.evaluate_shared(&shared_doc));
    {
        let d = Arc::make_mut(&mut shared_doc);
        let c = d.components.iter_mut().find(|c| c.id == comp_l).unwrap();
        c.history_hidden = true;
        c.identification_color = Some([1, 2, 3]);
    }
    assert!(!shared_model.evaluate_shared(&shared_doc), "UI-only component change must keep evaluate_shared proof");
    assert_eq!(shared_model.last_recomputed, 0);
}

/// Renaming a component that a feature can reach must still invalidate that feature's cache key
/// (e.g. so target error messages reflect the renamed component).
#[test]
fn renaming_reached_component_invalidates_its_cache_key() {
    let mut doc = Document::new("rename reached component");
    let comp_a = doc.add_component(Some("OldName"), 0).unwrap();
    let comp_b = doc.add_component(Some("Cutter"), 0).unwrap();
    let plate = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "20".into(),
                width: "20".into(),
                height: "6".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("Plate"),
        )
        .unwrap();
    doc.feature_mut(plate).unwrap().component = comp_a;
    // Cut in comp_b with default targets: comp_b has no bodies, so `empty_boolean_targets` names
    // the overlapping body's component (`OldName`).
    let cut = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(2.0, 2.0, 0.0)),
                length: "4".into(),
                width: "4".into(),
                height: "6".into(),
                operation: Operation::Cut,
                centred: false,
                turn: None,
            },
            Some("MissCut"),
        )
        .unwrap();
    doc.feature_mut(cut).unwrap().component = comp_b;

    let mut model = Model::new();
    model.evaluate(&doc);
    let err_before = model.result(cut).and_then(|r| r.error.as_deref()).unwrap_or("");
    assert!(err_before.contains("OldName"), "expected error naming OldName, got: {err_before}");

    doc.components.iter_mut().find(|c| c.id == comp_a).unwrap().name = "NewName".into();
    let mut cached = Model { cache: model.cache.clone(), ..Model::new() };
    cached.evaluate(&doc);
    let err_after = cached.result(cut).and_then(|r| r.error.as_deref()).unwrap_or("");
    assert!(err_after.contains("NewName"), "expected refreshed error naming NewName, got: {err_after}");
    assert!(cached.last_recomputed >= 1);

    // Primed results must also reject reuse when a reached component was renamed.
    let mut primed = Model::new();
    primed.prime(&model);
    primed.evaluate(&doc);
    let err_primed = primed.result(cut).and_then(|r| r.error.as_deref()).unwrap_or("");
    assert!(err_primed.contains("NewName"), "expected primed miss naming NewName, got: {err_primed}");
    assert!(primed.last_recomputed >= 1);

    // Rolled-back results must also reject reuse when a reached component was renamed while rolled back.
    doc.components.iter_mut().find(|c| c.id == comp_a).unwrap().name = "OldName".into();
    let mut rolled = Model::new();
    rolled.evaluate(&doc);
    assert!(rolled.result(cut).and_then(|r| r.error.as_deref()).is_some_and(|e| e.contains("OldName")));
    doc.marker = Some(1);
    rolled.evaluate(&doc);
    doc.components.iter_mut().find(|c| c.id == comp_a).unwrap().name = "RenamedWhileRolled".into();
    doc.marker = None;
    rolled.evaluate(&doc);
    let err_rolled = rolled.result(cut).and_then(|r| r.error.as_deref()).unwrap_or("");
    assert!(err_rolled.contains("RenamedWhileRolled"), "expected rolled miss naming RenamedWhileRolled, got: {err_rolled}");
    assert!(rolled.last_recomputed >= 1);

    // So must the model's own result, when the model that failed it evaluates the renamed design.
    model.evaluate(&doc);
    let err_live = model.result(cut).and_then(|r| r.error.as_deref()).unwrap_or("");
    assert!(err_live.contains("RenamedWhileRolled"), "expected the live error naming RenamedWhileRolled, got: {err_live}");
    assert!(model.last_recomputed >= 1);
}

/// Adding a missing destination component for a `BodyTransfer` must invalidate its cached refusal
/// so the transfer succeeds on the next evaluation (#22662).
#[test]
fn body_transfer_cache_invalidates_when_destination_component_is_added() {
    let mut doc = Document::new("body transfer cache");
    block(&mut doc, "Plate", Vec3::ZERO, [10.0, 10.0, 4.0]);
    let dest = doc.add_component(Some("Dest"), 0).unwrap();
    let transfer = doc
        .add_feature(
            FeatureKind::BodyTransfer { bodies: vec![crate::BodyName("Plate".into())], from: 0, to: dest, transform: crate::IDENTITY },
            Some("MovePlate"),
        )
        .unwrap();
    let saved_dest = doc.components.pop().unwrap();

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.result(transfer).and_then(|r| r.error.as_deref()).is_some(), "transfer to missing component must fail");

    doc.components.push(saved_dest);
    let mut cached = Model { cache: model.cache.clone(), ..Model::new() };
    cached.evaluate(&doc);
    assert_eq!(cached.result(transfer).and_then(|r| r.error.as_deref()), None, "transfer must succeed once destination component exists");
    assert_eq!(cached.state().body("Plate").unwrap().component, dest);
    assert!(cached.last_recomputed >= 1);
}

#[test]
fn feature_error_codes_do_not_describe_recovered_kernel_failures() {
    kernel::failure::clear();
    let body = kernel::box_solid(Vec3::ZERO, Vec3::new(30.0, 2.0, 10.0)).unwrap();
    let failure = kernel::fillet(&body, &[Vec3::new(15.0, 0.0, 10.0), Vec3::new(15.0, 2.0, 10.0)], 1.5).unwrap_err();
    let code = kernel::failure::last().expect("the refused round records its kernel code");
    assert_eq!(super::feature_failure_code(&DocError::Kernel(failure)), Some(code));
    // The feature recovered from that call and later refused unrelated input.
    let invalid = DocError::Kernel(kernel::KernelError::Invalid("non-finite profile".into()));
    assert!(kernel::failure::last().is_some(), "the recovered call is still recorded");
    assert_eq!(super::feature_failure_code(&invalid), None);
    assert_eq!(super::feature_failure_code(&DocError::Invalid("no profile".into())), None);
    kernel::failure::clear();
}

/// Compare `reused` against a cold `no_cache` evaluation of `doc` bit-for-bit on world bodies,
/// placement transforms, mesh vertices, normals, and triangle topology.
fn assert_world_bit_exact(doc: &Document, reused: &Model, label: &str) {
    assert!(reused.results.iter().all(|r| r.error.is_none()), "{label}: reused errors: {:?}", reused.results.iter().find(|r| r.error.is_some()));
    let mut cold = Model::new();
    cold.no_cache = true;
    cold.evaluate(doc);
    assert!(cold.results.iter().all(|r| r.error.is_none()), "{label}: cold errors: {:?}", cold.results.iter().find(|r| r.error.is_some()));

    let actual = world_state(doc, &reused.state()).unwrap();
    let expected = world_state(doc, &cold.state()).unwrap();
    assert_eq!(actual.bodies.len(), expected.bodies.len(), "{label}: world body count");
    for (a, b) in actual.bodies.iter().zip(&expected.bodies) {
        assert_eq!(a.name, b.name, "{label}: body name");
        assert_eq!(a.component, b.component, "{label}: body component for {}", a.name);
        assert_eq!(
            a.source_transform.map(|col| col.map(f64::to_bits)),
            b.source_transform.map(|col| col.map(f64::to_bits)),
            "{label}: world transform for {}",
            a.name
        );
        let (ma, mb) = (a.mesh(), b.mesh());
        assert_eq!(ma.positions.len(), mb.positions.len(), "{label}: vertex count for {}", a.name);
        assert!(
            ma.positions
                .iter()
                .zip(&mb.positions)
                .all(|(p, q)| p.x.to_bits() == q.x.to_bits() && p.y.to_bits() == q.y.to_bits() && p.z.to_bits() == q.z.to_bits()),
            "{label}: bit-exact mesh positions for {}",
            a.name
        );
        assert!(
            ma.normals
                .iter()
                .zip(&mb.normals)
                .all(|(p, q)| p.x.to_bits() == q.x.to_bits() && p.y.to_bits() == q.y.to_bits() && p.z.to_bits() == q.z.to_bits()),
            "{label}: bit-exact mesh normals for {}",
            a.name
        );
        assert_eq!(ma.triangles, mb.triangles, "{label}: triangle indices for {}", a.name);
    }
}

fn rect_sketch(plane: PlaneRef, a: Vec2, c: Vec2) -> FeatureKind {
    let mut sk = Sketch::new();
    let p = [a, Vec2::new(c.x, a.y), c, Vec2::new(a.x, c.y)].map(|q| sk.add_point(q, None).unwrap());
    for k in 0..4 {
        sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
    }
    FeatureKind::Sketch { plane, sketch: sk }
}

/// Real component-local parametric features (extrude, cut hole, rectangular pattern, fillet,
/// chamfer, shell, move, scale, mirror) hit the `Model::evaluate_shared` placement-only reuse
/// fast path across revolute joint drives and occurrence transforms with bit-exact world
/// geometry, and invalidate cleanly when a parametric input changes.
#[test]
fn shared_evaluation_reuses_component_local_parametric_features_across_joint_drives() {
    use crate::joints::{Joint, JointKind, JointOrigin, Snap};

    let mut doc = Document::new("parametric placement reuse");
    let base = doc.add_component(Some("Base"), 0).unwrap();
    let arm = doc.add_component(Some("Arm"), 0).unwrap();
    let arm_occ = doc.occurrences.iter_mut().find(|o| o.component == arm).unwrap();
    arm_occ.grounded = false;
    let arm_occ_id = arm_occ.id;

    // Base component: Sketch -> Extrude -> Cylinder Cut -> Rectangular Pattern -> Fillet -> Chamfer -> Box + Shell.
    let base_sk =
        doc.add_feature(rect_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::ZERO, Vec2::new(40.0, 30.0)), Some("BaseSketch")).unwrap();
    doc.feature_mut(base_sk).unwrap().component = base;

    let base_ext = doc
        .add_feature(
            FeatureKind::Extrude {
                sketch: SketchId(base_sk),
                profiles: ProfileSel::All,
                extent: serde_json::from_value(serde_json::json!({"distance": "12"})).unwrap(),
                operation: Operation::NewBody,
                targets: Vec::new(),
                target_features: Vec::new(),
                thin: None,
            },
            Some("BaseExtrude"),
        )
        .unwrap();
    let f = doc.feature_mut(base_ext).unwrap();
    f.component = base;
    f.body_names = vec!["BasePlate".into()];

    let base_cut = doc
        .add_feature(
            FeatureKind::Cylinder {
                base: point_expr(Vec3::new(10.0, 15.0, -1.0)),
                axis: dir_expr(Vec3::Z),
                radius: "3".into(),
                height: "14".into(),
                operation: Operation::Cut,
                references: Vec::new(),
            },
            Some("BaseHole"),
        )
        .unwrap();
    doc.feature_mut(base_cut).unwrap().component = base;

    let base_pat = doc
        .add_feature(
            FeatureKind::Pattern {
                body_name_template: None,
                body_name_start: None,
                features: vec![FeatureId(base_cut)],
                pattern: serde_json::from_value(serde_json::json!({
                    "type": "rectangular",
                    "dir1": [1.0, 0.0, 0.0],
                    "count1": "2",
                    "spacing1": "20"
                }))
                .unwrap(),
                bodies: Vec::new(),
                placements: Vec::new(),
                components: Vec::new(),
                occurrences: Vec::new(),
                seeds: Vec::new(),
                join: false,
                blend_copies_together: false,
            },
            Some("BaseHolePattern"),
        )
        .unwrap();
    doc.feature_mut(base_pat).unwrap().component = base;

    let base_fillet = doc
        .add_feature(
            FeatureKind::Fillet {
                faces: Vec::new(),
                edges: vec![Position(Vec3::new(20.0, 0.0, 12.0))],
                radius: "1.5".into(),
                body: Some("BasePlate".into()),
                style: FilletStyle::Constant,
                fit: Default::default(),
                corner: Default::default(),
                setbacks: Vec::new(),
                turn: Default::default(),
                tangent_chain: false,
                edge_radii: Vec::new(),
                overflow: crate::FilletOverflow::RollPast,
            },
            Some("BaseFillet"),
        )
        .unwrap();
    doc.feature_mut(base_fillet).unwrap().component = base;

    let base_chamfer = doc
        .add_feature(
            FeatureKind::Chamfer {
                edges: vec![Position(Vec3::new(20.0, 30.0, 12.0))],
                distance: "1".into(),
                distance2: None,
                angle: None,
                flip: false,
                body: Some("BasePlate".into()),
                tangent_chain: false,
                measure: crate::ChamferMeasure::NEW,
            },
            Some("BaseChamfer"),
        )
        .unwrap();
    doc.feature_mut(base_chamfer).unwrap().component = base;

    let cup_box = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(60.0, 0.0, 0.0)),
                length: "20".into(),
                width: "20".into(),
                height: "12".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("BaseCupBox"),
        )
        .unwrap();
    let f = doc.feature_mut(cup_box).unwrap();
    f.component = base;
    f.body_names = vec!["BaseCup".into()];

    let cup_shell = doc
        .add_feature(
            FeatureKind::Shell {
                faces: vec![FacePick(Vec3::new(70.0, 10.0, 12.0))],
                thickness: "2".into(),
                body: Some("BaseCup".into()),
                direction: String::new(),
                tangent_chain: false,
            },
            Some("BaseCupShell"),
        )
        .unwrap();
    doc.feature_mut(cup_shell).unwrap().component = base;

    // Arm component: Box -> Hole -> Fillet -> Chamfer -> Move (copy) -> Scale -> Mirror.
    let arm_box = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "30".into(),
                width: "20".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("ArmBarBox"),
        )
        .unwrap();
    let f = doc.feature_mut(arm_box).unwrap();
    f.component = arm;
    f.body_names = vec!["ArmBar".into()];

    let arm_hole = doc
        .add_feature(
            FeatureKind::Hole {
                position: FacePick(Vec3::new(15.0, 10.0, 10.0)),
                at: None,
                direction: dir_expr(Vec3::new(0.0, 0.0, -1.0)),
                diameter: "6".into(),
                depth: None,
                hole: HoleKind::Simple,
                points: None,
                thread: None,
                auto_thread_diameter: false,
                saved_drill_for: None,
                clearance: None,
                thread_depth: None,
                hand: Default::default(),
                thread_class: None,
                modeled: false,
                ease_out: None,
                to: None,
                to_ref: None,
                references: Vec::new(),
                old_surface_start: false,
                mirror_outward: false,
                measure_from: Default::default(),
                hardware: None,
                from_position: false,
                position_in_component: false,
                face_as_drawn: false,
                half_turn_flanks: false,
                drilled_then_sized: false,
                far: None,
            },
            Some("ArmHole"),
        )
        .unwrap();
    doc.feature_mut(arm_hole).unwrap().component = arm;

    let arm_fillet = doc
        .add_feature(
            FeatureKind::Fillet {
                faces: Vec::new(),
                edges: vec![Position(Vec3::new(15.0, 0.0, 10.0))],
                radius: "1.5".into(),
                body: Some("ArmBar".into()),
                style: FilletStyle::Constant,
                fit: Default::default(),
                corner: Default::default(),
                setbacks: Vec::new(),
                turn: Default::default(),
                tangent_chain: false,
                edge_radii: Vec::new(),
                overflow: crate::FilletOverflow::RollPast,
            },
            Some("ArmFillet"),
        )
        .unwrap();
    doc.feature_mut(arm_fillet).unwrap().component = arm;

    let arm_chamfer = doc
        .add_feature(
            FeatureKind::Chamfer {
                edges: vec![Position(Vec3::new(15.0, 20.0, 10.0))],
                distance: "1".into(),
                distance2: None,
                angle: None,
                flip: false,
                body: Some("ArmBar".into()),
                tangent_chain: false,
                measure: crate::ChamferMeasure::NEW,
            },
            Some("ArmChamfer"),
        )
        .unwrap();
    doc.feature_mut(arm_chamfer).unwrap().component = arm;

    let arm_move = doc
        .add_feature(
            FeatureKind::Move {
                bodies: vec!["ArmBar".into()],
                body_features: Vec::new(),
                translate: ["0".into(), "40".into(), "0".into()],
                rotate_axis: None,
                rotate_about: None,
                origin: None,
                angle: None,
                copy: true,
                copy_frames: Vec::new(),
                carry: Vec::new(),
                leave: Vec::new(),
            },
            Some("ArmCopy"),
        )
        .unwrap();
    let f = doc.feature_mut(arm_move).unwrap();
    f.component = arm;
    f.body_names = vec!["ArmCopyBody".into()];

    let arm_scale = doc
        .add_feature(
            FeatureKind::Scale {
                bodies: vec!["ArmCopyBody".into()],
                body_features: Vec::new(),
                origin: Position(Vec3::ZERO),
                about: Some(ScaleAbout::Centre),
                factor: "0.8".into(),
                factors: None,
                keeps_thread_records: false,
            },
            Some("ArmScale"),
        )
        .unwrap();
    doc.feature_mut(arm_scale).unwrap().component = arm;

    let arm_mirror = doc
        .add_feature(
            FeatureKind::Mirror {
                features: Vec::new(),
                plane: PlaneRef::Origin { name: "YZ".into() },
                bodies: vec!["ArmCopyBody".into()],
                combine: false,
                placements: Vec::new(),
            },
            Some("ArmMirror"),
        )
        .unwrap();
    doc.feature_mut(arm_mirror).unwrap().component = arm;

    // Revolute joint driving the Arm occurrence relative to the root frame.
    doc.assembly.joints.push(Joint {
        id: 1,
        name: "Elbow".into(),
        kind: JointKind::Revolute,
        a: JointOrigin::new(0, Snap::Frame { origin: Vec3::new(0.0, 0.0, 12.0), z: Vec3::Z, x: Some(Vec3::X) }),
        b: JointOrigin::new(arm_occ_id, Snap::Frame { origin: Vec3::ZERO, z: Vec3::Z, x: Some(Vec3::X) }),
        values: vec![0.0],
        limits: Vec::new(),
        flip: false,
        offset: 0.0,
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        offset_xy: [0.0; 2],
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        dynamics: Vec::new(),
    });

    let mut doc = Arc::new(doc);
    let mut model = Model::new();
    assert!(model.evaluate_shared(&doc), "initial evaluation must run");
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    let proven_state = model.state();

    for deg in [15.0_f64, 45.0, 90.0, 135.0, -30.0] {
        let d = Arc::make_mut(&mut doc);
        d.assembly.joints[0].values[0] = deg.to_radians();
        let solution = joints::solve(d, &model.state());
        assert!(solution.errors.is_empty() && solution.conflicts.is_empty(), "deg={deg}: {solution:?}");
        d.apply_joint_solution(&solution);

        assert!(!model.evaluate_shared(&doc), "joint drive to {deg} deg must hit placement-only reuse fast path");
        assert_eq!(model.last_recomputed, 0);
        assert!(Arc::ptr_eq(&proven_state, &model.state()), "reused ModelState Arc must stay identical");
        assert!(model.is_current(&doc), "reused model must stay current at {deg} deg");
        assert_world_bit_exact(&doc, &model, &format!("joint drive {deg} deg"));
    }

    // Direct occurrence transform on Base also hits placement-only reuse.
    place(Arc::make_mut(&mut doc), base, rigid(Vec3::new(25.0, -10.0, 5.0), Vec3::ZERO, Vec3::Z, 0.4));
    assert!(!model.evaluate_shared(&doc), "direct occurrence move must hit placement-only reuse");
    assert!(Arc::ptr_eq(&proven_state, &model.state()));
    assert_world_bit_exact(&doc, &model, "direct Base move");

    // Editing a parametric dimension invalidates the retained proof and re-evaluates, then re-proves.
    let FeatureKind::Fillet { radius, .. } = &mut Arc::make_mut(&mut doc).feature_mut(base_fillet).unwrap().kind else {
        panic!("expected fillet");
    };
    *radius = "2.25".into();
    assert!(model.evaluate_shared(&doc), "fillet radius edit must invalidate placement-only reuse");
    assert!(!Arc::ptr_eq(&proven_state, &model.state()));
    assert_world_bit_exact(&doc, &model, "after fillet edit");

    let next_proven = model.state();
    place(Arc::make_mut(&mut doc), base, rigid(Vec3::new(-5.0, 15.0, 2.0), Vec3::ZERO, Vec3::Z, -0.25));
    assert!(!model.evaluate_shared(&doc), "placement move after geometry edit must reuse the new proof");
    assert!(Arc::ptr_eq(&next_proven, &model.state()));
    assert_world_bit_exact(&doc, &model, "move after fillet edit");
}

/// Every cross-component dependency (foreign cut target, foreign sketch, From Object on a foreign
/// face, foreign combine tool, foreign fillet body, mirror referencing another placement,
/// cross-component sketch projection, pattern replaying a foreign feature) must conservatively
/// fall back to ordinary evaluation (`evaluate_shared` returns `true`) and match cold evaluation
/// bit-for-bit.
#[test]
fn shared_evaluation_falls_back_on_cross_component_parametric_dependencies() {
    // 1. Cross-component Box Cut (plate in Plate, cutter in Tools).
    {
        let mut doc = Document::new("cross-component cut");
        let plate = doc.add_component(Some("Plate"), 0).unwrap();
        let tools = doc.add_component(Some("Tools"), 0).unwrap();
        let body = plate_with_holes(&mut doc, plate, tools, 1);
        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc));
        assert!((volume(&model, &body) - 384.0).abs() < 1e-6);

        place(Arc::make_mut(&mut doc), plate, rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
        assert!(model.evaluate_shared(&doc), "cross-component cut must fall back to ordinary evaluation");
        assert!((volume(&model, &body) - 392.0).abs() < 1e-6);
        assert_world_bit_exact(&doc, &model, "cross-component cut");
    }

    // 2. Cross-component Extrude referencing a sketch owned by another component.
    {
        let mut doc = Document::new("cross-component extrude sketch");
        let comp_a = doc.add_component(Some("CompA"), 0).unwrap();
        let comp_b = doc.add_component(Some("CompB"), 0).unwrap();
        let sk = doc.add_feature(rect_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::ZERO, Vec2::new(10.0, 10.0)), None).unwrap();
        doc.feature_mut(sk).unwrap().component = comp_a;
        let ext = doc
            .add_feature(
                FeatureKind::Extrude {
                    sketch: SketchId(sk),
                    profiles: ProfileSel::All,
                    extent: serde_json::from_value(serde_json::json!({"distance": "5"})).unwrap(),
                    operation: Operation::NewBody,
                    targets: Vec::new(),
                    target_features: Vec::new(),
                    thin: None,
                },
                None,
            )
            .unwrap();
        doc.feature_mut(ext).unwrap().component = comp_b;

        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc));
        place(Arc::make_mut(&mut doc), comp_b, rigid(Vec3::new(15.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
        assert!(model.evaluate_shared(&doc), "extrude of foreign sketch must fall back");
        assert_world_bit_exact(&doc, &model, "cross-component extrude sketch");
    }

    // 3. Cross-component Extrude with From Object on another component's face.
    {
        let mut doc = Document::new("cross-component from object");
        let (plate, _other, _extrude) = extrude_from_the_plate(&mut doc);
        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc));
        place(Arc::make_mut(&mut doc), plate, rigid(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, Vec3::Z, 0.0));
        assert!(model.evaluate_shared(&doc), "extrude with From Object on foreign component must fall back");
        assert_world_bit_exact(&doc, &model, "cross-component from object");
    }

    // 4. Cross-component Combine (target in CompA, tool in CompB).
    {
        let mut doc = Document::new("cross-component combine");
        let comp_a = doc.add_component(Some("CompA"), 0).unwrap();
        let comp_b = doc.add_component(Some("CompB"), 0).unwrap();
        let target_id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::ZERO),
                    length: "10".into(),
                    width: "10".into(),
                    height: "4".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        let f = doc.feature_mut(target_id).unwrap();
        f.component = comp_a;
        f.body_names = vec!["PlateA".into()];

        let tool_id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::new(4.0, 4.0, -1.0)),
                    length: "2".into(),
                    width: "2".into(),
                    height: "6".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        let f = doc.feature_mut(tool_id).unwrap();
        f.component = comp_b;
        f.body_names = vec!["ToolB".into()];

        let combine_id = doc
            .add_feature(
                FeatureKind::Combine {
                    target: "PlateA".into(),
                    tools: vec!["ToolB".into()],
                    tool_features: Vec::new(),
                    operation: Operation::Cut,
                    keep_tools: true,
                    offset: None,
                    offset_edges: OffsetEdges::Sharp,
                    offset_faces: Vec::new(),
                    offset_radius: None,
                    placement: Vec::new(),
                },
                None,
            )
            .unwrap();
        doc.feature_mut(combine_id).unwrap().component = comp_a;

        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc));
        place(Arc::make_mut(&mut doc), comp_b, rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
        assert!(model.evaluate_shared(&doc), "cross-component combine must fall back");
        assert_world_bit_exact(&doc, &model, "cross-component combine");
    }

    // 5. Cross-component Fillet (feature in CompB targeting CompA's body).
    {
        let mut doc = Document::new("cross-component fillet");
        let comp_a = doc.add_component(Some("CompA"), 0).unwrap();
        let comp_b = doc.add_component(Some("CompB"), 0).unwrap();
        let box_id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::ZERO),
                    length: "20".into(),
                    width: "20".into(),
                    height: "10".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        let f = doc.feature_mut(box_id).unwrap();
        f.component = comp_a;
        f.body_names = vec!["BlockA".into()];

        let fillet_id = doc
            .add_feature(
                FeatureKind::Fillet {
                    faces: Vec::new(),
                    edges: vec![Position(Vec3::new(10.0, 0.0, 10.0))],
                    radius: "1.5".into(),
                    body: Some("BlockA".into()),
                    style: FilletStyle::Constant,
                    fit: Default::default(),
                    corner: Default::default(),
                    setbacks: Vec::new(),
                    turn: Default::default(),
                    tangent_chain: false,
                    edge_radii: Vec::new(),
                    overflow: crate::FilletOverflow::RollPast,
                },
                None,
            )
            .unwrap();
        doc.feature_mut(fillet_id).unwrap().component = comp_b;

        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc));
        place(Arc::make_mut(&mut doc), comp_b, rigid(Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
        assert!(model.evaluate_shared(&doc), "fillet targeting a foreign body must fall back");
        assert_world_bit_exact(&doc, &model, "cross-component fillet");
    }

    // 6. Mirror referencing an occurrence placement (`placements` non-empty).
    {
        let mut doc = Document::new("mirror with placement");
        let part = doc.add_component(Some("Part"), 0).unwrap();
        let occ = doc.occurrence_of(part).unwrap().id;
        place(&mut doc, part, rigid(Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
        let box_id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::ZERO),
                    length: "5".into(),
                    width: "5".into(),
                    height: "5".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        let f = doc.feature_mut(box_id).unwrap();
        f.component = part;
        f.body_names = vec!["Cube".into()];

        doc.add_feature(
            FeatureKind::Mirror {
                features: Vec::new(),
                plane: PlaneRef::Origin { name: "YZ".into() },
                bodies: vec!["Cube".into()],
                combine: false,
                placements: vec![vec![occ]],
            },
            None,
        )
        .unwrap();

        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc));
        place(Arc::make_mut(&mut doc), part, rigid(Vec3::new(25.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
        assert!(model.evaluate_shared(&doc), "mirror with placement path must fall back");
        assert_world_bit_exact(&doc, &model, "mirror with placement");
    }

    // 7. Cross-component Sketch projection on a turned occurrence.
    {
        let (doc, _, comp, _, _, _) = sketch_on_a_turned_occurrence();
        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc));
        place(Arc::make_mut(&mut doc), comp, rigid(Vec3::ZERO, Vec3::ZERO, Vec3::X, std::f64::consts::FRAC_PI_3));
        assert!(model.evaluate_shared(&doc), "sketch with cross-component face anchor and link must fall back");
        assert_world_bit_exact(&doc, &model, "cross-component sketch projection");
    }

    // 8. Pattern replaying a feature owned by another component.
    {
        let mut doc = Document::new("cross-component feature pattern");
        let comp_a = doc.add_component(Some("CompA"), 0).unwrap();
        let comp_b = doc.add_component(Some("CompB"), 0).unwrap();
        let _body = plate_with_holes(&mut doc, comp_a, comp_a, 1);
        let cut_id = doc.features.last().unwrap().id;
        let pat_id = doc
            .add_feature(
                FeatureKind::Pattern {
                    body_name_template: None,
                    body_name_start: None,
                    features: vec![FeatureId(cut_id)],
                    pattern: serde_json::from_value(serde_json::json!({
                        "type": "rectangular",
                        "dir1": [1.0, 0.0, 0.0],
                        "count1": "2",
                        "spacing1": "3"
                    }))
                    .unwrap(),
                    bodies: Vec::new(),
                    placements: Vec::new(),
                    components: Vec::new(),
                    occurrences: Vec::new(),
                    seeds: Vec::new(),
                    join: false,
                    blend_copies_together: false,
                },
                None,
            )
            .unwrap();
        doc.feature_mut(pat_id).unwrap().component = comp_b;

        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc));
        place(Arc::make_mut(&mut doc), comp_b, rigid(Vec3::new(2.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
        assert!(model.evaluate_shared(&doc), "pattern replaying a foreign component's feature must fall back");
        assert_world_bit_exact(&doc, &model, "cross-component feature pattern");
    }

    // 9. Thread whose target body belongs to another component.
    {
        let mut doc = Document::new("cross-component thread target");
        let comp_a = doc.add_component(Some("A"), 0).unwrap();
        let comp_b = doc.add_component(Some("B"), 0).unwrap();
        shaft(&mut doc, "ShaftA", Vec3::ZERO, 3.0, 20.0);
        doc.features.last_mut().unwrap().component = comp_a;
        let mut kind = marking(Vec3::new(3.0, 0.0, 3.0));
        if let FeatureKind::Thread { target_bodies, .. } = &mut kind {
            *target_bodies = vec!["ShaftA".into()];
        }
        let thread = doc.add_feature(kind, None).unwrap();
        doc.feature_mut(thread).unwrap().component = comp_b;

        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc));
        assert_eq!(model.state().threads.len(), 1, "the thread marks the shaft");
        place(Arc::make_mut(&mut doc), comp_b, rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
        assert!(model.evaluate_shared(&doc), "thread on a foreign target body must fall back");
        assert_world_bit_exact(&doc, &model, "cross-component thread target");
    }

    // 10. Thread without target bodies (an older design's) that finds its face only on another
    // component's body.
    {
        let mut doc = Document::new("cross-component legacy thread");
        let comp_a = doc.add_component(Some("A"), 0).unwrap();
        let comp_b = doc.add_component(Some("B"), 0).unwrap();
        shaft(&mut doc, "ShaftA", Vec3::ZERO, 3.0, 20.0);
        doc.features.last_mut().unwrap().component = comp_a;
        let thread = doc.add_feature(marking(Vec3::new(3.0, 0.0, 3.0)), None).unwrap();
        doc.feature_mut(thread).unwrap().component = comp_b;

        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc));
        assert_eq!(model.state().threads.iter().map(|t| t.body.as_str()).collect::<Vec<_>>(), ["ShaftA"]);
        place(Arc::make_mut(&mut doc), comp_b, rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
        assert!(model.evaluate_shared(&doc), "thread found on a foreign body must fall back");
        assert_world_bit_exact(&doc, &model, "cross-component legacy thread");
    }

    // 11. Pattern of an own thread without target bodies whose copy finds its face only on another
    // component's body: the own shaft is 20 mm away from where the copy lands, the foreign one is there.
    {
        let mut doc = Document::new("cross-component thread pattern");
        let comp_a = doc.add_component(Some("A"), 0).unwrap();
        let comp_b = doc.add_component(Some("B"), 0).unwrap();
        shaft(&mut doc, "ShaftA", Vec3::new(20.0, 0.0, 0.0), 3.0, 20.0);
        doc.features.last_mut().unwrap().component = comp_a;
        shaft(&mut doc, "ShaftB", Vec3::ZERO, 3.0, 20.0);
        doc.features.last_mut().unwrap().component = comp_b;
        let thread = doc.add_feature(marking(Vec3::new(3.0, 0.0, 3.0)), None).unwrap();
        doc.feature_mut(thread).unwrap().component = comp_b;
        let pattern = doc
            .add_feature(
                FeatureKind::Pattern {
                    body_name_template: None,
                    body_name_start: None,
                    features: vec![FeatureId(thread)],
                    pattern: serde_json::from_value(serde_json::json!({
                        "type": "rectangular",
                        "dir1": [1.0, 0.0, 0.0],
                        "count1": "2",
                        "spacing1": "20"
                    }))
                    .unwrap(),
                    bodies: Vec::new(),
                    placements: Vec::new(),
                    components: Vec::new(),
                    occurrences: Vec::new(),
                    seeds: Vec::new(),
                    join: false,
                    blend_copies_together: false,
                },
                None,
            )
            .unwrap();
        doc.feature_mut(pattern).unwrap().component = comp_b;

        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc));
        let state = model.state();
        let copies: Vec<_> = state.threads.iter().filter(|t| t.feature == pattern).map(|t| t.body.as_str()).collect();
        assert_eq!(copies, ["ShaftA"], "the copy marks the other component's shaft");
        place(Arc::make_mut(&mut doc), comp_b, rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
        assert!(model.evaluate_shared(&doc), "a thread copy found on a foreign body must fall back");
        assert_world_bit_exact(&doc, &model, "cross-component thread pattern");
    }
}

/// A cosmetic thread on a shaft of its own component keeps the placement-only reuse when only an
/// occurrence moves (#25323): one picked on its target body, as a new thread is, running up to a
/// fixed plane, and one picked by position alone, as an older design's is. The other component
/// has a shaft at the same point of its own coordinates, which the older thread does not read.
#[test]
fn shared_evaluation_reuses_component_local_threads() {
    let mut doc = Document::new("component-local threads");
    let screw = doc.add_component(Some("Screw"), 0).unwrap();
    let pin = doc.add_component(Some("Pin"), 0).unwrap();
    shaft(&mut doc, "Shank", Vec3::ZERO, 3.0, 20.0);
    doc.features.last_mut().unwrap().component = screw;
    shaft(&mut doc, "Stud", Vec3::new(20.0, 0.0, 0.0), 3.0, 20.0);
    doc.features.last_mut().unwrap().component = screw;
    shaft(&mut doc, "PinBody", Vec3::new(20.0, 0.0, 0.0), 3.0, 20.0);
    doc.features.last_mut().unwrap().component = pin;

    let mut picked = marking(Vec3::new(3.0, 0.0, 3.0));
    if let FeatureKind::Thread { target_bodies, up_to, .. } = &mut picked {
        *target_bodies = vec!["Shank".into()];
        *up_to = Some(ThreadLimit::Plane(PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "12".into() }));
    }
    let picked = doc.add_feature(picked, None).unwrap();
    doc.feature_mut(picked).unwrap().component = screw;
    let older = doc.add_feature(marking(Vec3::new(23.0, 0.0, 3.0)), None).unwrap();
    doc.feature_mut(older).unwrap().component = screw;

    let mut doc = Arc::new(doc);
    let mut model = Model::new();
    assert!(model.evaluate_shared(&doc), "initial evaluation must run");
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert_eq!(model.state().threads.iter().map(|t| t.body.as_str()).collect::<Vec<_>>(), ["Shank", "Stud"]);
    let proven = model.state();

    for (comp, at) in [(screw, Vec3::new(10.0, -4.0, 2.0)), (pin, Vec3::new(-6.0, 8.0, 0.0))] {
        place(Arc::make_mut(&mut doc), comp, rigid(at, Vec3::ZERO, Vec3::Z, 0.3));
        assert!(!model.evaluate_shared(&doc), "moving an occurrence must reuse the model with its threads");
        assert!(Arc::ptr_eq(&proven, &model.state()));
        assert_world_bit_exact(&doc, &model, "thread after occurrence move");
    }
}

/// Timing benchmark comparing cold/full re-evaluation and warm ordinary `Model::evaluate`
/// against `Model::evaluate_shared` placement-only reuse on a 12-component parametric assembly
/// (each component: Box + Cut + Fillet + Chamfer) driven across 20 motion steps.
#[test]
#[ignore]
fn bench_placement_reuse_parametric() {
    let mut doc = Document::new("12-component parametric assembly");
    let mut comps = Vec::with_capacity(12);
    for i in 0..12 {
        let comp = doc.add_component(Some(&format!("Part{i}")), 0).unwrap();
        comps.push(comp);
        place(&mut doc, comp, rigid(Vec3::new(50.0 * i as f64, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));

        let body_name = format!("PartBody{i}");
        let bx = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::ZERO),
                    length: "30".into(),
                    width: "20".into(),
                    height: "12".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some(&format!("Box{i}")),
            )
            .unwrap();
        let f = doc.feature_mut(bx).unwrap();
        f.component = comp;
        f.body_names = vec![body_name.clone()];

        let cut = doc
            .add_feature(
                FeatureKind::Cylinder {
                    base: point_expr(Vec3::new(15.0, 10.0, -1.0)),
                    axis: dir_expr(Vec3::Z),
                    radius: "4".into(),
                    height: "14".into(),
                    operation: Operation::Cut,
                    references: Vec::new(),
                },
                Some(&format!("Cut{i}")),
            )
            .unwrap();
        doc.feature_mut(cut).unwrap().component = comp;

        let fil = doc
            .add_feature(
                FeatureKind::Fillet {
                    faces: Vec::new(),
                    edges: vec![Position(Vec3::new(15.0, 0.0, 12.0))],
                    radius: "1.5".into(),
                    body: Some(body_name.clone().into()),
                    style: FilletStyle::Constant,
                    fit: Default::default(),
                    corner: Default::default(),
                    setbacks: Vec::new(),
                    turn: Default::default(),
                    tangent_chain: false,
                    edge_radii: Vec::new(),
                    overflow: crate::FilletOverflow::RollPast,
                },
                Some(&format!("Fillet{i}")),
            )
            .unwrap();
        doc.feature_mut(fil).unwrap().component = comp;

        let chf = doc
            .add_feature(
                FeatureKind::Chamfer {
                    edges: vec![Position(Vec3::new(15.0, 20.0, 12.0))],
                    distance: "1".into(),
                    distance2: None,
                    angle: None,
                    flip: false,
                    body: Some(body_name.into()),
                    tangent_chain: false,
                    measure: crate::ChamferMeasure::NEW,
                },
                Some(&format!("Chamfer{i}")),
            )
            .unwrap();
        doc.feature_mut(chf).unwrap().component = comp;
    }

    let base_doc = Arc::new(doc);
    let steps: Vec<Arc<Document>> = (1..=20)
        .map(|step| {
            let mut d = (*base_doc).clone();
            let angle = 0.08 * step as f64;
            for (i, &comp) in comps.iter().enumerate() {
                place(&mut d, comp, rigid(Vec3::new(50.0 * i as f64, 2.0 * step as f64, 0.5 * step as f64), Vec3::ZERO, Vec3::Z, angle));
            }
            Arc::new(d)
        })
        .collect();

    // Cold/full re-evaluation (no_cache = true) across 20 steps.
    let mut cold_model = Model::new();
    cold_model.no_cache = true;
    let t_cold = std::time::Instant::now();
    for step_doc in &steps {
        cold_model.evaluate(step_doc);
    }
    let cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0;

    // Warm ordinary Model::evaluate across 20 steps.
    let mut warm_model = Model::new();
    warm_model.evaluate(&base_doc);
    let t_warm = std::time::Instant::now();
    for step_doc in &steps {
        warm_model.evaluate(step_doc);
    }
    let warm_ms = t_warm.elapsed().as_secs_f64() * 1000.0;

    // Shared placement-only reuse across 20 steps.
    let mut shared_model = Model::new();
    assert!(shared_model.evaluate_shared(&base_doc));
    let proven = shared_model.state();
    let t_shared = std::time::Instant::now();
    for (idx, step_doc) in steps.iter().enumerate() {
        assert!(!shared_model.evaluate_shared(step_doc), "step {idx} must hit placement-only reuse");
    }
    let shared_ms = t_shared.elapsed().as_secs_f64() * 1000.0;

    assert!(Arc::ptr_eq(&proven, &shared_model.state()));
    assert_world_bit_exact(steps.last().unwrap(), &shared_model, "bench final step");
    eprintln!(
        "bench_placement_reuse_parametric (12 parametric components x 20 steps): cold={cold_ms:.2} ms, warm_eval={warm_ms:.2} ms, evaluate_shared={shared_ms:.3} ms (vs cold: {:.1}x, vs warm: {:.1}x)",
        cold_ms / shared_ms.max(1e-6),
        warm_ms / shared_ms.max(1e-6),
    );
}

// ---- sketch helpers

fn add_circle_sketch(doc: &mut Document, comp: u64, plane: PlaneRef, center: Vec2, radius: f64, id_name: &str) -> u64 {
    let mut sk = Sketch::new();
    sk.add_circle(center, radius, None, Some(id_name)).unwrap();
    let id = doc.add_feature(FeatureKind::Sketch { plane, sketch: sk }, None).unwrap();
    doc.feature_mut(id).unwrap().component = comp;
    id
}

fn add_line_sketch(doc: &mut Document, comp: u64, plane: PlaneRef, a: Vec2, b: Vec2, id_name: &str) -> u64 {
    let mut sk = Sketch::new();
    let p0 = sk.add_point(a, None).unwrap();
    let p1 = sk.add_point(b, None).unwrap();
    sk.add_line_pts(p0, p1, Some(id_name)).unwrap();
    let id = doc.add_feature(FeatureKind::Sketch { plane, sketch: sk }, None).unwrap();
    doc.feature_mut(id).unwrap().component = comp;
    id
}

fn add_arc_rail_sketch(doc: &mut Document, comp: u64, id_name: &str) -> u64 {
    let mut sk = Sketch::new();
    // Bulges from x = 10 at z = 0 and z = 40 out to x = 15 at z = 20 in XZ (y runs down world Z).
    sk.add_arc(Vec2::new(-27.5, -20.0), Vec2::new(10.0, -40.0), Vec2::new(10.0, 0.0), [None, None, None], Some(id_name)).unwrap();
    let id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XZ".into() }, sketch: sk }, None).unwrap();
    doc.feature_mut(id).unwrap().component = comp;
    id
}

fn eval_fresh_no_cache(doc: &Document) -> Model {
    let mut m = Model::new();
    m.no_cache = true;
    m.evaluate(doc);
    assert!(
        m.results.iter().all(|r| r.error.is_none()),
        "fresh eval errors: {:?}",
        m.results.iter().filter_map(|r| r.error.as_deref()).collect::<Vec<_>>()
    );
    m
}

fn assert_body_matches_fresh(cached: &Model, fresh: &Model, body_name: &str) {
    let c = kernel::measure(&cached.state().body(body_name).unwrap().body).unwrap();
    let f = kernel::measure(&fresh.state().body(body_name).unwrap().body).unwrap();
    assert!((c.volume - f.volume).abs() < 1e-3, "{body_name} volume: cached {} vs fresh {}", c.volume, f.volume);
    assert!((c.area - f.area).abs() < 1e-3, "{body_name} area: cached {} vs fresh {}", c.area, f.area);
    assert!(c.bbox.min.dist(f.bbox.min) < 1e-3 && c.bbox.max.dist(f.bbox.max) < 1e-3, "{body_name} bbox: cached {:?} vs fresh {:?}", c.bbox, f.bbox);
}

#[test]
fn planar_sweep_path_sketch_in_moved_component_recomputes_and_matches_fresh() {
    let mut doc = Document::new("sweep path in C2");
    let c1 = doc.add_component(Some("C1"), 0).unwrap();
    let c2 = doc.add_component(Some("C2"), 0).unwrap();
    let prof = add_circle_sketch(&mut doc, c1, PlaneRef::Origin { name: "XY".into() }, Vec2::ZERO, 4.0, "c");
    let path = add_line_sketch(&mut doc, c2, PlaneRef::Origin { name: "XZ".into() }, Vec2::ZERO, Vec2::new(0.0, -20.0), "p");
    let sw = doc
        .add_feature(
            FeatureKind::Sweep {
                target_features: Vec::new(),
                sketch: SketchId(prof),
                profiles: ProfileSel::All,
                path_sketch: SketchId(path),
                path: vec![PathEntry::OfPathSketch("p".into())],
                path_body: None,
                path_edges: Vec::new(),
                orientation: SweepOrientation::Perpendicular,
                twist: None,
                scale: None,
                rails: Vec::new(),
                rail_fit: RailFit::Scale,
                operation: Operation::NewBody,
                targets: Vec::new(),
                whole_curves: false,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(sw).unwrap().component = c1;
    doc.feature_mut(sw).unwrap().body_names = vec!["Swept".into()];

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    place(&mut doc, c2, rigid(Vec3::new(3.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    let fresh = eval_fresh_no_cache(&doc);
    assert!(model.last_recomputed > 0, "expected recomputation after moving C2");
    assert_body_matches_fresh(&model, &fresh, "Swept");
}

#[test]
fn planar_sweep_of_sketch_path_entry_in_moved_component_recomputes_and_matches_fresh() {
    let mut doc = Document::new("sweep OfSketch in C2");
    let c1 = doc.add_component(Some("C1"), 0).unwrap();
    let c2 = doc.add_component(Some("C2"), 0).unwrap();
    let prof = add_circle_sketch(&mut doc, c1, PlaneRef::Origin { name: "XY".into() }, Vec2::ZERO, 4.0, "c");
    let dummy_path = add_line_sketch(&mut doc, c1, PlaneRef::Origin { name: "XZ".into() }, Vec2::ZERO, Vec2::new(0.0, -10.0), "d");
    let c2_path = add_line_sketch(&mut doc, c2, PlaneRef::Origin { name: "XZ".into() }, Vec2::ZERO, Vec2::new(0.0, -25.0), "seg");
    let sw = doc
        .add_feature(
            FeatureKind::Sweep {
                target_features: Vec::new(),
                sketch: SketchId(prof),
                profiles: ProfileSel::All,
                path_sketch: SketchId(dummy_path),
                path: vec![PathEntry::OfSketch { sketch: SketchId(c2_path), curve: "seg".into() }],
                path_body: None,
                path_edges: Vec::new(),
                orientation: SweepOrientation::Perpendicular,
                twist: None,
                scale: None,
                rails: Vec::new(),
                rail_fit: RailFit::Scale,
                operation: Operation::NewBody,
                targets: Vec::new(),
                whole_curves: false,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(sw).unwrap().component = c1;
    doc.feature_mut(sw).unwrap().body_names = vec!["SweptOfSketch".into()];

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    place(&mut doc, c2, rigid(Vec3::new(3.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    let fresh = eval_fresh_no_cache(&doc);
    assert!(model.last_recomputed > 0, "expected recomputation after moving C2");
    assert_body_matches_fresh(&model, &fresh, "SweptOfSketch");
}

#[test]
fn planar_sweep_rail_in_moved_component_recomputes_and_matches_fresh() {
    let mut doc = Document::new("sweep rail in C2");
    let c1 = doc.add_component(Some("C1"), 0).unwrap();
    let c2 = doc.add_component(Some("C2"), 0).unwrap();
    let prof = add_circle_sketch(&mut doc, c1, PlaneRef::Origin { name: "XY".into() }, Vec2::ZERO, 10.0, "c");
    let path = add_line_sketch(&mut doc, c1, PlaneRef::Origin { name: "XZ".into() }, Vec2::ZERO, Vec2::new(0.0, -40.0), "up");
    let rail = add_line_sketch(&mut doc, c2, PlaneRef::Origin { name: "XZ".into() }, Vec2::new(10.0, 0.0), Vec2::new(5.0, -40.0), "in");
    let sw = doc
        .add_feature(
            FeatureKind::Sweep {
                target_features: Vec::new(),
                sketch: SketchId(prof),
                profiles: ProfileSel::All,
                path_sketch: SketchId(path),
                path: vec![PathEntry::OfPathSketch("up".into())],
                path_body: None,
                path_edges: Vec::new(),
                orientation: SweepOrientation::Perpendicular,
                twist: None,
                scale: None,
                rails: vec![SweepRail { sketch: SketchId(rail), curves: vec!["in".into()] }],
                rail_fit: RailFit::Scale,
                operation: Operation::NewBody,
                targets: Vec::new(),
                whole_curves: false,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(sw).unwrap().component = c1;
    doc.feature_mut(sw).unwrap().body_names = vec!["RailedSweep".into()];

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    place(&mut doc, c2, rigid(Vec3::new(4.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    let fresh = eval_fresh_no_cache(&doc);
    assert!(model.last_recomputed > 0, "expected recomputation after moving C2");
    assert_body_matches_fresh(&model, &fresh, "RailedSweep");
}

#[test]
fn planar_loft_rail_in_moved_component_recomputes_and_matches_fresh() {
    let mut doc = Document::new("loft rail in C2");
    let c1 = doc.add_component(Some("C1"), 0).unwrap();
    let c2 = doc.add_component(Some("C2"), 0).unwrap();
    let s0 = add_circle_sketch(&mut doc, c1, PlaneRef::Origin { name: "XY".into() }, Vec2::ZERO, 10.0, "c0");
    let s1 = add_circle_sketch(
        &mut doc,
        c1,
        PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "40 mm".into() },
        Vec2::ZERO,
        10.0,
        "c1",
    );
    let rail = add_arc_rail_sketch(&mut doc, c2, "arc");
    let loft = doc
        .add_feature(
            FeatureKind::Loft {
                target_features: Vec::new(),
                sections: vec![
                    LoftSection { sketch: SketchId(s0), profiles: ProfileSel::All, point: None, tip: Default::default() },
                    LoftSection { sketch: SketchId(s1), profiles: ProfileSel::All, point: None, tip: Default::default() },
                ],
                operation: Operation::NewBody,
                targets: Vec::new(),
                rails: vec![SweepRail { sketch: SketchId(rail), curves: vec!["arc".into()] }],
                rail_fit: RailFit::Stretch,
                centerline: None,
                connectors: Vec::new(),
                leave: [None, None],
                continuity: [kernel::Continuity::G0; 2],
            },
            None,
        )
        .unwrap();
    doc.feature_mut(loft).unwrap().component = c1;
    doc.feature_mut(loft).unwrap().body_names = vec!["RailedLoft".into()];

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    place(&mut doc, c2, rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2));
    model.evaluate(&doc);
    let fresh = eval_fresh_no_cache(&doc);
    assert!(model.last_recomputed > 0, "expected recomputation after moving C2");
    assert_body_matches_fresh(&model, &fresh, "RailedLoft");
}

#[test]
fn planar_surface_sweep_rail_in_moved_component_recomputes_and_matches_fresh() {
    let mut doc = Document::new("surface sweep rail in C2");
    let c1 = doc.add_component(Some("C1"), 0).unwrap();
    let c2 = doc.add_component(Some("C2"), 0).unwrap();
    let prof = add_circle_sketch(&mut doc, c1, PlaneRef::Origin { name: "XY".into() }, Vec2::ZERO, 10.0, "c");
    let path = add_line_sketch(&mut doc, c1, PlaneRef::Origin { name: "XZ".into() }, Vec2::ZERO, Vec2::new(0.0, -40.0), "up");
    let rail = add_line_sketch(&mut doc, c2, PlaneRef::Origin { name: "XZ".into() }, Vec2::new(10.0, 0.0), Vec2::new(5.0, -40.0), "in");
    let ssw = doc
        .add_feature(
            FeatureKind::SurfaceSweep {
                sketch: SketchId(prof),
                profiles: None,
                curves: vec!["c".into()],
                path_sketch: SketchId(path),
                path: vec!["up".into()],
                path_body: None,
                path_edges: Vec::new(),
                orientation: SweepOrientation::Perpendicular,
                twist: None,
                scale: None,
                rails: vec![SweepRail { sketch: SketchId(rail), curves: vec!["in".into()] }],
                rail_fit: RailFit::Scale,
                spline_as_samples: false,
                stays_surface: true,
                whole_curves: false,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(ssw).unwrap().component = c1;
    doc.feature_mut(ssw).unwrap().body_names = vec!["RailedSurfaceSweep".into()];

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    place(&mut doc, c2, rigid(Vec3::new(4.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    let fresh = eval_fresh_no_cache(&doc);
    assert!(model.last_recomputed > 0, "expected recomputation after moving C2");
    assert_body_matches_fresh(&model, &fresh, "RailedSurfaceSweep");
}

#[test]
fn planar_surface_loft_rail_in_moved_component_recomputes_and_matches_fresh() {
    let mut doc = Document::new("surface loft rail in C2");
    let c1 = doc.add_component(Some("C1"), 0).unwrap();
    let c2 = doc.add_component(Some("C2"), 0).unwrap();
    let s0 = add_circle_sketch(&mut doc, c1, PlaneRef::Origin { name: "XY".into() }, Vec2::ZERO, 10.0, "c0");
    let s1 = add_circle_sketch(
        &mut doc,
        c1,
        PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "40 mm".into() },
        Vec2::ZERO,
        10.0,
        "c1",
    );
    let rail = add_arc_rail_sketch(&mut doc, c2, "arc");
    let sloft = doc
        .add_feature(
            FeatureKind::SurfaceLoft {
                sections: vec![
                    SheetSection { sketch: SketchId(s0), profiles: None, curves: vec!["c0".into()], body: None, edges: Vec::new() },
                    SheetSection { sketch: SketchId(s1), profiles: None, curves: vec!["c1".into()], body: None, edges: Vec::new() },
                ],
                continuity: [kernel::Continuity::G0, kernel::Continuity::G0],
                crown: [0.0, 0.0],
                rails: vec![SweepRail { sketch: SketchId(rail), curves: vec!["arc".into()] }],
                rail_fit: RailFit::Stretch,
                faced: true,
                stays_surface: true,
                connectors: Vec::new(),
                leave: [None, None],
                sampled_ends: false,
                sampled_sections: false,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(sloft).unwrap().component = c1;
    doc.feature_mut(sloft).unwrap().body_names = vec!["RailedSurfaceLoft".into()];

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    place(&mut doc, c2, rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2));
    model.evaluate(&doc);
    let fresh = eval_fresh_no_cache(&doc);
    assert!(model.last_recomputed > 0, "expected recomputation after moving C2");
    assert_body_matches_fresh(&model, &fresh, "RailedSurfaceLoft");
}

#[test]
fn planar_surface_network_in_moved_component_recomputes_and_matches_fresh() {
    let mut doc = Document::new("surface network in C2");
    let c1 = doc.add_component(Some("C1"), 0).unwrap();
    let c2 = doc.add_component(Some("C2"), 0).unwrap();
    let mut sk = Sketch::new();
    let p00 = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let p10 = sk.add_point(Vec2::new(10.0, 0.0), None).unwrap();
    let p11 = sk.add_point(Vec2::new(10.0, 10.0), None).unwrap();
    let p01 = sk.add_point(Vec2::new(0.0, 10.0), None).unwrap();
    sk.add_line_pts(p00, p10, Some("u0")).unwrap();
    sk.add_line_pts(p01, p11, Some("u1")).unwrap();
    sk.add_line_pts(p00, p01, Some("v0")).unwrap();
    sk.add_line_pts(p10, p11, Some("v1")).unwrap();
    let sk_id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    doc.feature_mut(sk_id).unwrap().component = c2;
    let nc = |curve: &str| NetworkCurve {
        sketch: Some(SketchId(sk_id)),
        curves: vec![curve.into()],
        body: None,
        edges: Vec::new(),
        point: None,
        continuity: kernel::Continuity::G0,
        strength: None,
    };
    let net = doc
        .add_feature(FeatureKind::SurfaceNetwork { u: vec![nc("u0"), nc("u1")], v: vec![nc("v0"), nc("v1")], operation: Operation::NewBody }, None)
        .unwrap();
    doc.feature_mut(net).unwrap().component = c1;
    doc.feature_mut(net).unwrap().body_names = vec!["NetPatch".into()];

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    place(&mut doc, c2, rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    let fresh = eval_fresh_no_cache(&doc);
    assert!(model.last_recomputed > 0, "expected recomputation after moving C2");
    assert_body_matches_fresh(&model, &fresh, "NetPatch");
}

#[test]
fn moving_unrelated_component_preserves_planar_sweep_cache() {
    let mut doc = Document::new("unrelated C3");
    let c1 = doc.add_component(Some("C1"), 0).unwrap();
    let c2 = doc.add_component(Some("C2"), 0).unwrap();
    let c3 = doc.add_component(Some("C3"), 0).unwrap();
    let prof = add_circle_sketch(&mut doc, c1, PlaneRef::Origin { name: "XY".into() }, Vec2::ZERO, 4.0, "c");
    let path = add_line_sketch(&mut doc, c2, PlaneRef::Origin { name: "XZ".into() }, Vec2::ZERO, Vec2::new(0.0, -20.0), "p");
    let sw = doc
        .add_feature(
            FeatureKind::Sweep {
                target_features: Vec::new(),
                sketch: SketchId(prof),
                profiles: ProfileSel::All,
                path_sketch: SketchId(path),
                path: vec![PathEntry::OfPathSketch("p".into())],
                path_body: None,
                path_edges: Vec::new(),
                orientation: SweepOrientation::Perpendicular,
                twist: None,
                scale: None,
                rails: Vec::new(),
                rail_fit: RailFit::Scale,
                operation: Operation::NewBody,
                targets: Vec::new(),
                whole_curves: false,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(sw).unwrap().component = c1;
    block(&mut doc, "C3Box", Vec3::ZERO, [5.0, 5.0, 5.0]);
    doc.features.last_mut().unwrap().component = c3;

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    place(&mut doc, c3, rigid(Vec3::new(15.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 0, "moving unrelated C3 must preserve cache");
}

#[test]
fn moving_parent_assembly_containing_both_components_preserves_cache() {
    let mut doc = Document::new("parent assembly");
    let asm = doc.add_component(Some("Asm"), 0).unwrap();
    let c1 = doc.add_component(Some("C1"), asm).unwrap();
    let c2 = doc.add_component(Some("C2"), asm).unwrap();
    let prof = add_circle_sketch(&mut doc, c1, PlaneRef::Origin { name: "XY".into() }, Vec2::ZERO, 4.0, "c");
    let path = add_line_sketch(&mut doc, c2, PlaneRef::Origin { name: "XZ".into() }, Vec2::ZERO, Vec2::new(0.0, -20.0), "p");
    let sw = doc
        .add_feature(
            FeatureKind::Sweep {
                target_features: Vec::new(),
                sketch: SketchId(prof),
                profiles: ProfileSel::All,
                path_sketch: SketchId(path),
                path: vec![PathEntry::OfPathSketch("p".into())],
                path_body: None,
                path_edges: Vec::new(),
                orientation: SweepOrientation::Perpendicular,
                twist: None,
                scale: None,
                rails: Vec::new(),
                rail_fit: RailFit::Scale,
                operation: Operation::NewBody,
                targets: Vec::new(),
                whole_curves: false,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(sw).unwrap().component = c1;

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    place(&mut doc, asm, rigid(Vec3::new(10.0, -5.0, 2.0), Vec3::ZERO, Vec3::Z, 0.5));
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 0, "moving parent assembly containing both C1 and C2 must preserve cache");
}

#[test]
fn same_component_planar_path_sketch_has_zero_placement_digest_and_preserves_cache() {
    let mut doc = Document::new("same component sweep");
    let c1 = doc.add_component(Some("C1"), 0).unwrap();
    let prof = add_circle_sketch(&mut doc, c1, PlaneRef::Origin { name: "XY".into() }, Vec2::ZERO, 4.0, "c");
    let path = add_line_sketch(&mut doc, c1, PlaneRef::Origin { name: "XZ".into() }, Vec2::ZERO, Vec2::new(0.0, -20.0), "p");
    let sw = doc
        .add_feature(
            FeatureKind::Sweep {
                target_features: Vec::new(),
                sketch: SketchId(prof),
                profiles: ProfileSel::All,
                path_sketch: SketchId(path),
                path: vec![PathEntry::OfPathSketch("p".into())],
                path_body: None,
                path_edges: Vec::new(),
                orientation: SweepOrientation::Perpendicular,
                twist: None,
                scale: None,
                rails: Vec::new(),
                rail_fit: RailFit::Scale,
                operation: Operation::NewBody,
                targets: Vec::new(),
                whole_curves: false,
            },
            None,
        )
        .unwrap();
    doc.feature_mut(sw).unwrap().component = c1;

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    let st = model.state();
    let f = doc.feature(sw).unwrap();
    assert_eq!(placement_digest(&doc, f, Some(&st), &super::FeatureComponents::new(&doc)), 0);

    place(&mut doc, c1, rigid(Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.4));
    model.evaluate(&doc);
    assert_eq!(model.last_recomputed, 0, "moving C1 when path_sketch is in C1 must preserve cache");
}

#[test]
fn cross_component_thin_extrude_recomputes_and_matches_fresh() {
    let mut doc = Document::new("cross component thin extrude");
    let c1 = doc.add_component(Some("C1"), 0).unwrap();
    let c2 = doc.add_component(Some("C2"), 0).unwrap();
    let sk = add_line_sketch(&mut doc, c2, PlaneRef::Origin { name: "XY".into() }, Vec2::ZERO, Vec2::new(10.0, 0.0), "l");
    let ext = doc
        .add_feature(
            FeatureKind::Extrude {
                target_features: Vec::new(),
                sketch: SketchId(sk),
                profiles: ProfileSel::All,
                extent: serde_json::from_value(serde_json::json!({"distance": "5"})).unwrap(),
                operation: Operation::NewBody,
                targets: Vec::new(),
                thin: Some(ThinWall {
                    curves: vec!["l".into()],
                    thickness: "2".into(),
                    side: ThinSide::Center,
                    thickness2: None,
                    whole_curves: false,
                    outline: false,
                }),
            },
            None,
        )
        .unwrap();
    doc.feature_mut(ext).unwrap().component = c1;

    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

    place(&mut doc, c2, rigid(Vec3::new(6.0, 3.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    assert!(model.last_recomputed > 0, "moving C2 owning thin extrude sketch must invalidate cache");

    let fresh = eval_fresh_no_cache(&doc);
    let body_name = model.state().bodies[0].name.clone();
    assert_body_matches_fresh(&model, &fresh, &body_name);
}

/// Cosmetic tapped holes follow body copies; replaying the hole creates only one per instance.
#[test]
fn cosmetic_threads_follow_body_patterns_and_mirrors() {
    for (mirror, join, spacing) in [(false, false, 40), (false, true, 30), (false, true, 40), (true, false, 40), (true, true, 40)] {
        let mut doc = Document::new("cosmetic body copies");
        block(&mut doc, "Plate", Vec3::new(10.0, 0.0, 0.0), [30.0, 30.0, 10.0]);
        let mut hole = m8_hole(Vec3::new(20.0, 10.0, 10.0), false);
        if let FeatureKind::Hole { thread, thread_depth, .. } = &mut hole {
            *thread = Some("M8".into());
            *thread_depth = Some("6".into());
        }
        doc.add_feature(hole, None).unwrap();
        let seed = built(&doc).state().threads[0].clone();
        let kind = if mirror {
            FeatureKind::Mirror {
                features: Vec::new(),
                plane: PlaneRef::Origin { name: "YZ".into() },
                bodies: vec!["Plate".into()],
                combine: join,
                placements: Vec::new(),
            }
        } else {
            let mut kind = pattern_along_x(0);
            if let FeatureKind::Pattern { features, bodies, pattern, join: joined, .. } = &mut kind {
                features.clear();
                *bodies = vec!["Plate".into()];
                *joined = join;
                if let PatternKind::Rectangular { count1, spacing1, .. } = pattern {
                    *count1 = "3".into();
                    *spacing1 = spacing.to_string().into();
                }
            }
            kind
        };
        let id = doc.add_feature(kind, None).unwrap();
        let model = built(&doc);
        let state = model.state();
        assert_eq!(state.threads.len(), if mirror { 2 } else { 3 });
        for (k, t) in state.threads.iter().enumerate() {
            assert!(state.body(&t.body).is_some());
            assert_eq!(t.feature, if k == 0 { seed.feature } else { id });
            let x = if mirror && k > 0 { -seed.axis_point.x } else { seed.axis_point.x + k as f64 * spacing as f64 };
            assert!((t.axis_point.x - x).abs() < 1e-8);
            assert!((t.axis_point.y - seed.axis_point.y).abs() < 1e-8);
            assert!((t.axis_point.z - seed.axis_point.z).abs() < 1e-8);
            assert_eq!(t.hand, if mirror && k > 0 { crate::thread_forms::ThreadHand::Left } else { seed.hand });
            if join && !mirror && spacing == 30 {
                assert_eq!(t.body, "Plate");
            } else if k > 0 {
                assert_ne!(t.body, seed.body);
            }
        }
    }
}

#[test]
fn cosmetic_tapped_hole_feature_pattern_has_no_duplicate_threads() {
    let mut doc = tapped_plate();
    let mut hole = m8_hole(tapped_spots()[0], false);
    if let FeatureKind::Hole { thread, thread_depth, .. } = &mut hole {
        *thread = Some("M8".into());
        *thread_depth = Some("6".into());
    }
    let id = doc.add_feature(hole, None).unwrap();
    doc.add_feature(pattern_along_x(id), None).unwrap();
    let model = built(&doc);
    assert_eq!(model.state().threads.len(), 4);
    for (t, point) in model.state().threads.iter().zip(tapped_spots()) {
        assert_eq!(t.body, "Plate");
        assert!((t.axis_point.x - point.x).abs() < 1e-8);
    }
}

// Reproduce the previous hash without the body-copy thread marker.
fn fingerprint_before_copied_threads(
    doc: &Document,
    prev: u64,
    f: &Feature,
    vals: &BTreeMap<String, Value>,
    rolled_back: bool,
    steps: &ImportDigests,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    prev.hash(&mut h);
    rolled_back.hash(&mut h);
    vals.get(DESIGN_LEN).map(|v| v.v.to_bits()).hash(&mut h);
    let cached = hash_feature_json(f, steps, &mut h);
    // An import read, and a Repair evaluated, with the tolerance heal off are other results.
    if steps.heal_off && matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::Repair { .. }) {
        ("tolerance heal", "off").hash(&mut h);
    }
    // An import whose checks healed its parts is the healed import ([`ImportDigests::heals`]).
    if let Some(digest) = steps.heal_digest(f.id) {
        digest.hash(&mut h);
    }
    if matches!(f.kind, FeatureKind::FrameMember { .. }) {
        // Older cached member bodies do not have line provenance; rebuild them once.
        "frame-member-line".hash(&mut h);
    }
    let owned;
    let names: &[String] = match &cached {
        Some(entry) => &entry.2,
        None => {
            owned = param_names(f);
            &owned
        }
    };
    for n in names {
        n.hash(&mut h);
        match (vals.get(n), doc.text_param(n)) {
            (Some(v), _) => {
                v.v.to_bits().hash(&mut h);
                v.len.hash(&mut h);
                v.ang.hash(&mut h);
                // Only a value that has a mass power hashes it, so the fingerprints a design's
                // saved model cache holds from before masses existed still match.
                if v.mass != 0 {
                    v.mass.hash(&mut h);
                }
            }
            (None, Some(p)) => p.text.hash(&mut h),
            (None, None) => 0u8.hash(&mut h),
        }
    }
    h.finish()
}

fn threaded_copy_plate() -> Document {
    let mut doc = Document::new("cosmetic body copies");
    block(&mut doc, "Plate", Vec3::new(10.0, 0.0, 0.0), [30.0, 30.0, 10.0]);
    let mut hole = m8_hole(Vec3::new(20.0, 10.0, 10.0), false);
    if let FeatureKind::Hole { thread, thread_depth, .. } = &mut hole {
        *thread = Some("M8".into());
        *thread_depth = Some("6".into());
    }
    doc.add_feature(hole, None).unwrap();
    doc
}

#[test]
fn saved_body_copies_without_thread_marker_rebuild() {
    for mirror in [false, true] {
        let mut doc = threaded_copy_plate();
        let kind = if mirror {
            FeatureKind::Mirror {
                features: Vec::new(),
                plane: PlaneRef::Origin { name: "YZ".into() },
                bodies: vec!["Plate".into()],
                combine: false,
                placements: Vec::new(),
            }
        } else {
            let mut kind = pattern_along_x(0);
            if let FeatureKind::Pattern { features, bodies, .. } = &mut kind {
                features.clear();
                *bodies = vec!["Plate".into()];
            }
            kind
        };
        let id = doc.add_feature(kind, None).unwrap();
        let model = built(&doc);
        let expected = model.state().threads.clone();
        let mut saved = model.saved(&doc).unwrap();
        // Simulate a pre-change result: no copied markings and the old chain hash.
        let vals = super::evaluation_values(&doc).0;
        let f = doc.feature(id).unwrap();
        let prev = model.results[model.results.len() - 2].fingerprint;
        let steps = ImportDigests::default();
        let current = fingerprint(&doc, prev, f, &vals, false, &steps);
        let legacy = fingerprint_before_copied_threads(&doc, prev, f, &vals, false, &steps);
        assert_ne!(current, legacy);
        let old_chain = model.result(id).unwrap().fingerprint ^ current ^ legacy;
        saved.records["states"].as_array_mut().unwrap().last_mut().unwrap()["threads"] = serde_json::json!([[0, 1]]);
        assert!(Model::adopt(&doc, &saved).is_ok(), "the incomplete markings alone do not invalidate the saved hash");
        let features = saved.records["features"].as_array_mut().unwrap();
        features.last_mut().unwrap()["fingerprint"] = serde_json::json!(format!("{old_chain:016x}"));
        assert!(Model::adopt(&doc, &saved).is_err(), "old fingerprint must reject stale saved results");
        let rebuilt = built(&doc);
        assert_eq!(rebuilt.state().threads, expected);
    }
}

/// A Mirror of the first body in the plane YZ, after a body from `make`: its id and the model.
fn mirrored_in_yz(make: impl FnOnce(&mut Document)) -> (Document, u64, Model) {
    let mut doc = Document::new("mirror of a body");
    make(&mut doc);
    let name = built(&doc).state().bodies[0].name.clone();
    let id = doc
        .add_feature(
            FeatureKind::Mirror {
                features: Vec::new(),
                plane: PlaneRef::Origin { name: "YZ".into() },
                bodies: vec![name.as_str().into()],
                combine: false,
                placements: Vec::new(),
            },
            None,
        )
        .unwrap();
    let model = built(&doc);
    assert_eq!(model.state().bodies.len(), 2);
    (doc, id, model)
}

/// The Mirror's chain fingerprint as it was before the torus salt, and the saved model's.
fn mirror_fingerprint_before_salt(doc: &Document, id: u64, model: &Model) -> u64 {
    let vals = super::evaluation_values(doc).0;
    let f = doc.feature(id).unwrap();
    let before = &model.results[model.results.len() - 2];
    super::chain_fingerprint_unsalted(
        doc,
        &vals,
        f,
        before.fingerprint,
        false,
        &ImportDigests::default(),
        Some(&before.state),
        &super::construction_indices(doc),
        &super::FeatureComponents::new(doc),
    )
}

fn torus_at_x10(doc: &mut Document) {
    let kind =
        FeatureKind::Torus { center: point_expr(Vec3::new(10.0, 0.0, 4.0)), major: "40".into(), minor: "12".into(), operation: Operation::NewBody };
    doc.add_feature(kind, None).unwrap();
}

/// #26246: a Mirror of a body with a torus face keeps that face a torus, so a design saved
/// before it, whose Mirror holds the old copy under the old fingerprint, evaluates that Mirror
/// again once (to the torus, so its drawing comes out exact) and a saved Mirror of a body without
/// a torus face keeps its fingerprint and its saved result.
#[test]
fn saved_mirror_of_a_torus_rebuilds_once_and_one_without_keeps_its_result() {
    let (doc, id, model) = mirrored_in_yz(torus_at_x10);
    let has_torus = |m: &Model| {
        let copy = m.state().bodies[1].body.clone();
        (0..copy.face_count()).any(|i| matches!(kernel::face_surface(&copy, i), Some(kernel::FaceSurface::Torus { .. })))
    };
    assert!(has_torus(&model), "the mirrored copy holds a torus face");
    let old = mirror_fingerprint_before_salt(&doc, id, &model);
    let now = model.result(id).unwrap().fingerprint;
    assert_eq!(now, old ^ super::mirror_torus_salt());
    assert_ne!(now, old);

    let mut saved = model.saved(&doc).unwrap();
    assert!(Model::adopt(&doc, &saved).is_ok(), "a result saved with the salt is kept");
    saved.records["features"].as_array_mut().unwrap().last_mut().unwrap()["fingerprint"] = serde_json::json!(format!("{old:016x}"));
    assert!(Model::adopt(&doc, &saved).is_err(), "a Mirror of a torus saved under the old fingerprint is evaluated again");
    let rebuilt = built(&doc);
    assert!(has_torus(&rebuilt));
    assert_eq!(rebuilt.result(id).unwrap().fingerprint, now);

    // No torus: nothing is added to the fingerprint, so the saved result stands.
    let (doc, id, model) = mirrored_in_yz(|doc| block(doc, "Block", Vec3::new(10.0, 0.0, 0.0), [20.0, 10.0, 5.0]));
    assert_eq!(model.result(id).unwrap().fingerprint, mirror_fingerprint_before_salt(&doc, id, &model));
    let saved = model.saved(&doc).unwrap();
    assert!(Model::adopt(&doc, &saved).is_ok());
}

/// A Mirror of features reflects each source's tool, not a body: a groove cut by a torus (a
/// revolve of a circle works the same) is mirrored with no body made by the source in the model.
/// Its Mirror is salted all the same, as the Mirror of bodies is, and one of a box is not (#26246).
#[test]
fn a_mirror_of_a_torus_cut_is_salted_and_one_of_a_box_cut_is_not() {
    let mirrored = |cutter: FeatureKind| {
        let mut doc = Document::new("mirror of a cut");
        block(&mut doc, "Plate", Vec3::new(-40.0, -40.0, 0.0), [80.0, 80.0, 10.0]);
        let cut = doc.add_feature(cutter, None).unwrap();
        let id = doc
            .add_feature(
                FeatureKind::Mirror {
                    features: vec![crate::FeatureId(cut)],
                    plane: PlaneRef::Origin { name: "YZ".into() },
                    bodies: Vec::new(),
                    combine: false,
                    placements: Vec::new(),
                },
                None,
            )
            .unwrap();
        let model = built(&doc);
        let now = model.result(id).unwrap().fingerprint;
        let old = mirror_fingerprint_before_salt(&doc, id, &model);
        (now, old)
    };
    let torus =
        FeatureKind::Torus { center: point_expr(Vec3::new(15.0, 0.0, 10.0)), major: "10".into(), minor: "3".into(), operation: Operation::Cut };
    let (now, old) = mirrored(torus);
    assert_eq!(now, old ^ super::mirror_torus_salt());
    let cutter = FeatureKind::Box {
        corner: point_expr(Vec3::new(10.0, 0.0, 5.0)),
        length: "5".into(),
        width: "5".into(),
        height: "10".into(),
        operation: Operation::Cut,
        centred: false,
        turn: None,
    };
    let (now, old) = mirrored(cutter);
    assert_eq!(now, old);
}

/// A Mirror of a Combine reflects the Combine's tool bodies, which hold a torus the Combine's own
/// result does not name: a Ring cut out of a plate is mirrored with the groove, and is salted.
#[test]
fn a_mirror_of_a_combine_with_a_torus_tool_is_salted() {
    let mut doc = Document::new("mirror of a combine");
    block(&mut doc, "Plate", Vec3::new(-40.0, -40.0, 0.0), [80.0, 80.0, 10.0]);
    let torus =
        FeatureKind::Torus { center: point_expr(Vec3::new(15.0, 0.0, 5.0)), major: "10".into(), minor: "3".into(), operation: Operation::NewBody };
    doc.add_feature(torus, None).unwrap();
    let st = built(&doc).state();
    let (plate, ring) = (st.bodies[0].name.clone(), st.bodies[1].name.clone());
    let combine = FeatureKind::Combine {
        target: plate.into(),
        tools: vec![ring.into()],
        tool_features: Vec::new(),
        operation: Operation::Cut,
        keep_tools: true,
        offset: None,
        offset_edges: OffsetEdges::Sharp,
        offset_faces: Vec::new(),
        offset_radius: None,
        placement: Vec::new(),
    };
    let combine = doc.add_feature(combine, None).unwrap();
    let kind = FeatureKind::Mirror {
        features: vec![crate::FeatureId(combine)],
        plane: PlaneRef::Origin { name: "YZ".into() },
        bodies: Vec::new(),
        combine: false,
        placements: Vec::new(),
    };
    let id = doc.add_feature(kind, None).unwrap();
    let model = built(&doc);
    let now = model.result(id).unwrap().fingerprint;
    assert_eq!(now, mirror_fingerprint_before_salt(&doc, id, &model) ^ super::mirror_torus_salt());
}

/// Feature `id`'s chain fingerprint without the salts that read the model, after the result of
/// the feature before it in `model`.
fn fingerprint_before_salts(doc: &Document, id: u64, model: &Model) -> u64 {
    let vals = super::evaluation_values(doc).0;
    let i = doc.features.iter().position(|f| f.id == id).unwrap();
    let before = &model.results[i - 1];
    super::chain_fingerprint_unsalted(
        doc,
        &vals,
        &doc.features[i],
        before.fingerprint,
        false,
        &ImportDigests::default(),
        Some(&before.state),
        &super::construction_indices(doc),
        &super::FeatureComponents::new(doc),
    )
}

/// An edge flange `height` high, inside, on the free edge of a sheet at `p`.
fn edge_flange(p: Vec3, height: &str) -> FeatureKind {
    let mut kind = sheet_flange(p);
    if let FeatureKind::SheetFlange { height: h, .. } = &mut kind {
        *h = height.into();
    }
    kind
}

/// #25042: an edge flange on an edge that a flat cut across a bend left takes that edge, where a
/// pick 1 from its end took the sheet's end before. A 200 x 100 sheet gets a 30 high wall on its
/// edge at y = 100 (not salted: no cut crosses a joint yet), is unfolded, cut in the flat from
/// (150, 80) across the wall's bend and past x = 200, and folded again; then a 10 high flange is
/// picked at (199, 80). Its fingerprint is salted, so a model saved before, under the old one,
/// evaluates it again.
#[test]
fn an_edge_flange_on_a_sheet_with_a_cut_across_a_bend_is_salted_and_one_before_the_cut_is_not() {
    let mut doc = Document::new("flange on a cut across a bend");
    flat_sheet(&mut doc, Vec2::new(0.0, 0.0), 200.0, 100.0);
    let wall = doc.add_feature(edge_flange(Vec3::new(100.0, 100.0, 2.5), "30 mm"), None).unwrap();
    doc.add_feature(FeatureKind::SheetUnfold { body: None, refold: false, fixed: None }, None).unwrap();
    let cutter = FeatureKind::Box {
        corner: point_expr(Vec3::new(150.0, 80.0, -1.0)),
        length: "51".into(),
        width: "80".into(),
        height: "4".into(),
        operation: Operation::Cut,
        centred: false,
        turn: None,
    };
    doc.add_feature(cutter, None).unwrap();
    doc.add_feature(FeatureKind::SheetUnfold { body: None, refold: true, fixed: None }, None).unwrap();
    let lip = doc.add_feature(edge_flange(Vec3::new(199.0, 80.0, 2.5), "10 mm"), None).unwrap();
    let model = built(&doc);
    let before_lip = &model.results[model.results.len() - 2].state;
    assert!(before_lip.surface_sheets.iter().any(|s| !s.sheet.cuts.is_empty()), "the cut crosses the wall's bend");

    assert_eq!(model.result(wall).unwrap().fingerprint, fingerprint_before_salts(&doc, wall, &model), "no cut yet: not salted");
    let old = fingerprint_before_salts(&doc, lip, &model);
    let now = model.result(lip).unwrap().fingerprint;
    assert_eq!(now, old ^ super::edge_flange_cut_salt());
    assert_ne!(now, old);

    let mut saved = model.saved(&doc).unwrap();
    assert!(Model::adopt(&doc, &saved).is_ok(), "a result saved with the salt is kept");
    saved.records["features"].as_array_mut().unwrap().last_mut().unwrap()["fingerprint"] = serde_json::json!(format!("{old:016x}"));
    assert!(Model::adopt(&doc, &saved).is_err(), "an edge flange saved under the old fingerprint is evaluated again");
}

// Reproduce the previous hash without the tapped hole's thread marker.
fn fingerprint_before_hole_thread_note(
    doc: &Document,
    prev: u64,
    f: &Feature,
    vals: &BTreeMap<String, Value>,
    rolled_back: bool,
    steps: &ImportDigests,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    prev.hash(&mut h);
    rolled_back.hash(&mut h);
    vals.get(DESIGN_LEN).map(|v| v.v.to_bits()).hash(&mut h);
    let cached = hash_feature_json(f, steps, &mut h);
    // An import read, and a Repair evaluated, with the tolerance heal off are other results.
    if steps.heal_off && matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::Repair { .. }) {
        ("tolerance heal", "off").hash(&mut h);
    }
    // Without `mesh-convert`, a Convert Mesh result is the "not available in this build" refusal.
    if !cfg!(feature = "mesh-convert") && matches!(f.kind, FeatureKind::MeshConvert { .. }) {
        ("mesh-convert", "off").hash(&mut h);
    }
    // An import whose checks healed its parts is the healed import.
    if let Some(digest) = steps.heal_digest(f.id) {
        digest.hash(&mut h);
    }
    if matches!(f.kind, FeatureKind::FrameMember { .. }) {
        // Older cached member bodies do not have line provenance; rebuild them once.
        "frame-member-line".hash(&mut h);
    }
    if matches!(&f.kind, FeatureKind::Pattern { bodies, .. } | FeatureKind::Mirror { bodies, .. } if !bodies.is_empty()) {
        // Saved body copies predating cosmetic thread propagation must rebuild once.
        "body-copy-threads".hash(&mut h);
    }
    if matches!(f.kind, FeatureKind::Loft { .. } | FeatureKind::SurfaceLoft { .. }) {
        "loft-joined-sections".hash(&mut h);
        "loft-pairing-16528".hash(&mut h);
    }
    if let FeatureKind::Loft { rails, .. } = &f.kind
        && rails.len() >= 3
    {
        "loft-many-rails-joined-25084".hash(&mut h);
    }
    if let FeatureKind::Loft { sections, .. } = &f.kind
        && sections.iter().any(|s| doc.feature(s.sketch.0).is_some_and(|g| g.component != f.component))
    {
        "loft-section-frame-26197".hash(&mut h);
    }
    let owned;
    let names: &[String] = match &cached {
        Some(entry) => &entry.2,
        None => {
            owned = param_names(f);
            &owned
        }
    };
    for n in names {
        n.hash(&mut h);
        match (vals.get(n), doc.text_param(n)) {
            (Some(v), _) => {
                v.v.to_bits().hash(&mut h);
                v.len.hash(&mut h);
                v.ang.hash(&mut h);
                if v.mass != 0 {
                    v.mass.hash(&mut h);
                }
            }
            (None, Some(p)) if p.built => doc.text_value(n, vals).map_err(|e| e.to_string()).hash(&mut h),
            (None, Some(p)) => p.text.hash(&mut h),
            (None, None) => 0u8.hash(&mut h),
        }
    }
    h.finish()
}

/// #27509: a design saved before a tapped hole's note kept its result, which has no note. The
/// hole's fingerprint now carries a marker, as saved body copies do, so the saved result is
/// refused and the hole is evaluated again once, with its note: here the warning of a thread
/// depth longer than its wall (#30844).
#[test]
fn saved_tapped_holes_without_thread_marker_rebuild() {
    let mut doc = Document::new("tapped hole over a bore");
    block(&mut doc, "Block", Vec3::ZERO, [40.0, 30.0, 12.0]);
    let at = Vec3::new(10.0, 15.0, 12.0);
    // The bore: 8 mm deep, threaded 6 mm down its wall.
    let mut bore = m8_hole(at, false);
    if let FeatureKind::Hole { thread, thread_depth, .. } = &mut bore {
        *thread = Some("M8".into());
        *thread_depth = Some("6".into());
    }
    doc.add_feature(bore, None).unwrap();
    // A tapped hole over the same bore: it removes nothing, and asks for 20 mm of thread on a
    // wall 8 mm long, so it threads the whole wall and says so.
    let mut tapped = m8_hole(at, false);
    if let FeatureKind::Hole { thread, thread_depth, .. } = &mut tapped {
        *thread = Some("M8".into());
        *thread_depth = Some("20".into());
    }
    let id = doc.add_feature(tapped, None).unwrap();
    let model = built(&doc);
    let note = "thread depth 20 mm is longer than the 8 mm wall; threaded along the whole wall";
    let warning = model.result(id).unwrap().warning.clone().unwrap_or_default();
    assert!(warning.contains(note), "{warning}");
    let mut saved = model.saved(&doc).unwrap();
    assert!(Model::adopt(&doc, &saved).is_ok(), "a model this build saved is adopted as it is");
    // A design saved before the note: its cached hole result has no note, and its fingerprint is
    // the one this build computes without the marker.
    let vals = super::evaluation_values(&doc).0;
    let f = doc.feature(id).unwrap();
    let prev = model.results[model.results.len() - 2].fingerprint;
    let steps = ImportDigests::default();
    let current = fingerprint(&doc, prev, f, &vals, false, &steps);
    let legacy = fingerprint_before_hole_thread_note(&doc, prev, f, &vals, false, &steps);
    assert_ne!(current, legacy);
    let old_chain = model.result(id).unwrap().fingerprint ^ current ^ legacy;
    let features = saved.records["features"].as_array_mut().unwrap();
    let record = features.last_mut().unwrap();
    record["fingerprint"] = serde_json::json!(format!("{old_chain:016x}"));
    record.as_object_mut().unwrap().remove("warning");
    assert!(Model::adopt(&doc, &saved).is_err(), "a hole result saved before the note must be evaluated again");
    let rebuilt = built(&doc);
    let warning = rebuilt.result(id).unwrap().warning.clone().unwrap_or_default();
    assert!(warning.contains(note), "{warning}");
}

#[test]
fn saved_named_body_pattern_without_marker_rebuilds() {
    use std::hash::{Hash, Hasher};
    let mut doc = Document::new("named-body offset pattern");
    block(&mut doc, "Block", Vec3::ZERO, [40.0, 40.0, 10.0]);
    let box_id = doc.features.last().unwrap().id;
    let offset_id = doc
        .add_feature(
            FeatureKind::OffsetFace { faces: vec![crate::FacePick(Vec3::new(40.0, 20.0, 5.0))], distance: "3".into(), body: Some("Block".into()) },
            None,
        )
        .unwrap();
    let pattern_id = doc
        .add_feature(
            FeatureKind::Pattern {
                features: vec![crate::FeatureId(box_id), crate::FeatureId(offset_id)],
                pattern: crate::PatternKind::Rectangular {
                    dir1: crate::Dir(Vec3::X),
                    count1: "2".into(),
                    spacing1: "60".into(),
                    dir2: None,
                    count2: None,
                    spacing2: None,
                    reference1: None,
                    reference2: None,
                    skip: Vec::new(),
                    skip_members: Vec::new(),
                    alignment: solidcraft_sketch::PatternAlignment::Right,
                    alignment2: Default::default(),
                    reversed: false,
                    reversed2: false,
                    distance1: Default::default(),
                    distance2: Default::default(),
                    extent1: None,
                    extent2: None,
                    copy_at_end1: false,
                    copy_at_end2: false,
                    spacing_list1: Vec::new(),
                    spacing_list2: Vec::new(),
                },
                bodies: Vec::new(),
                placements: Vec::new(),
                components: Vec::new(),
                occurrences: Vec::new(),
                seeds: Vec::new(),
                join: false,
                blend_copies_together: true,
                body_name_template: None,
                body_name_start: None,
            },
            None,
        )
        .unwrap();
    let model = built(&doc);
    assert_eq!(model.state().bodies.len(), 2);
    let mut saved = model.saved(&doc).unwrap();
    assert!(Model::adopt(&doc, &saved).is_ok());

    let vals = super::evaluation_values(&doc).0;
    let f = doc.feature(pattern_id).unwrap();
    let prev = model.results[model.results.len() - 2].fingerprint;
    let steps = ImportDigests::default();
    let current = fingerprint(&doc, prev, f, &vals, false, &steps);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let pre_tag_base = {
        let mut h0 = std::collections::hash_map::DefaultHasher::new();
        prev.hash(&mut h0);
        false.hash(&mut h0);
        vals.get(DESIGN_LEN).map(|v| v.v.to_bits()).hash(&mut h0);
        hash_feature_json(f, &steps, &mut h0);
        h0.finish()
    };
    pre_tag_base.hash(&mut h);
    for g in super::replayed_sources(&doc, &[crate::FeatureId(box_id), crate::FeatureId(offset_id)]) {
        fingerprint(&doc, 0, g, &vals, false, &steps).hash(&mut h);
    }
    let legacy = h.finish();
    assert_ne!(current, legacy);
    let old_chain = model.result(pattern_id).unwrap().fingerprint ^ current ^ legacy;
    let features = saved.records["features"].as_array_mut().unwrap();
    features.last_mut().unwrap()["fingerprint"] = serde_json::json!(format!("{old_chain:016x}"));
    assert!(Model::adopt(&doc, &saved).is_err(), "a saved pattern predating #31414 must be evaluated again");
}

#[test]
fn mirrored_threads_follow_occurrence_past_unrelated_feature() {
    let mut doc = threaded_copy_plate();
    let part = doc.add_component(Some("Source"), 0).unwrap();
    for f in &mut doc.features {
        f.component = part;
    }
    let occurrence = doc.occurrences.iter().find(|o| o.component == part).unwrap().id;
    let mirror = doc
        .add_feature(
            FeatureKind::Mirror {
                features: Vec::new(),
                plane: PlaneRef::Origin { name: "YZ".into() },
                bodies: vec!["Plate".into()],
                combine: false,
                placements: vec![vec![occurrence]],
            },
            None,
        )
        .unwrap();
    block(&mut doc, "Unrelated", Vec3::new(200.0, 0.0, 0.0), [5.0; 3]);
    let mut model = built(&doc);
    let before = model.state().threads.iter().find(|t| t.feature == mirror).unwrap().axis_point;
    place(&mut doc, part, rigid(Vec3::new(7.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let state = model.state();
    let after = state.threads.iter().find(|t| t.feature == mirror).unwrap().axis_point;
    // Reusing the moved result must not leave the thread behind: it moves, and it matches a fresh build.
    let fresh = eval_fresh_no_cache(&doc).state().threads.iter().find(|t| t.feature == mirror).map(|t| t.axis_point);
    assert!(after.dist(before) > 1e-6, "the mirrored thread didn't move: {before:?}");
    assert!(fresh.is_some_and(|p| p.dist(after) < 1e-8), "after {after:?} fresh {fresh:?}");
    assert_eq!(state.threads, eval_fresh_no_cache(&doc).state().threads);
}

/// [`threaded_copy_plate`] with its thread modelled: cut into the plate, recorded in
/// `modelled_threads`.
fn modelled_copy_plate() -> Document {
    let mut doc = threaded_copy_plate();
    for f in &mut doc.features {
        if let FeatureKind::Hole { modeled, .. } = &mut f.kind {
            *modeled = true;
        }
    }
    doc
}

/// The modelled threads a feature recorded, in the state.
fn modelled_of(st: &ModelState, feature: u64) -> Vec<ThreadInfo> {
    st.modelled_threads.values().flatten().filter(|t| t.feature == feature).cloned().collect()
}

/// A body mirror's copy of a modelled thread follows the placed part when the mirror's result is
/// reused for the new pose, past an unrelated feature, as a cosmetic one does.
#[test]
fn mirrored_modelled_threads_follow_occurrence_past_unrelated_feature() {
    let mut doc = modelled_copy_plate();
    let part = doc.add_component(Some("Source"), 0).unwrap();
    for f in &mut doc.features {
        f.component = part;
    }
    let occurrence = doc.occurrences.iter().find(|o| o.component == part).unwrap().id;
    let mirror = doc
        .add_feature(
            FeatureKind::Mirror {
                features: Vec::new(),
                plane: PlaneRef::Origin { name: "YZ".into() },
                bodies: vec!["Plate".into()],
                combine: false,
                placements: vec![vec![occurrence]],
            },
            None,
        )
        .unwrap();
    block(&mut doc, "Unrelated", Vec3::new(200.0, 0.0, 0.0), [5.0; 3]);
    let mut model = built(&doc);
    let before = modelled_of(&model.state(), mirror);
    assert_eq!(before.len(), 1, "{:?}", model.state().modelled_threads);
    place(&mut doc, part, rigid(Vec3::new(7.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let after = modelled_of(&model.state(), mirror);
    let fresh = modelled_of(&eval_fresh_no_cache(&doc).state(), mirror);
    assert!(after[0].axis_point.dist(before[0].axis_point) > 1e-6, "the mirrored modelled thread didn't move: {before:?}");
    assert_eq!(after, fresh);
}

/// Listing a body twice in a combined mirror copies its modelled thread once per site, as it
/// does a cosmetic one. The plate touches the mirror plane, so each mirror joins its copy.
#[test]
fn repeated_combined_mirror_has_no_duplicate_modelled_threads() {
    let mut doc = Document::new("modelled body copies");
    block(&mut doc, "Plate", Vec3::ZERO, [30.0, 30.0, 10.0]);
    let mut hole = m8_hole(Vec3::new(20.0, 10.0, 10.0), true);
    if let FeatureKind::Hole { thread, thread_depth, .. } = &mut hole {
        *thread = Some("M8".into());
        *thread_depth = Some("6".into());
    }
    doc.add_feature(hole, None).unwrap();
    doc.add_feature(
        FeatureKind::Mirror {
            features: Vec::new(),
            plane: PlaneRef::Origin { name: "YZ".into() },
            bodies: vec!["Plate".into(), "Plate".into()],
            combine: true,
            placements: Vec::new(),
        },
        None,
    )
    .unwrap();
    let model = built(&doc);
    let state = model.state();
    let all: Vec<&ThreadInfo> = state.modelled_threads.values().flatten().collect();
    for (k, a) in all.iter().enumerate() {
        for b in &all[k + 1..] {
            assert!(!(a.body == b.body && a.axis_point.dist(b.axis_point) < 1e-8), "duplicate modelled thread on {}: {all:?}", a.body);
        }
    }
    assert!(all.iter().any(|t| (t.axis_point.x - 20.0).abs() < 1e-8), "{all:?}");
    assert!(all.iter().any(|t| (t.axis_point.x + 20.0).abs() < 1e-8), "{all:?}");
}

#[test]
fn repeated_combined_mirror_has_no_duplicate_threads() {
    let mut doc = threaded_copy_plate();
    doc.add_feature(
        FeatureKind::Mirror {
            features: Vec::new(),
            plane: PlaneRef::Origin { name: "YZ".into() },
            bodies: vec!["Plate".into(), "Plate".into()],
            combine: true,
            placements: Vec::new(),
        },
        None,
    )
    .unwrap();
    let model = built(&doc);
    let state = model.state();
    // Listing the body twice mirrors it twice, and each union can leave its own mirrored lump: one thread per body and
    // site, never two identical records on one body.
    for (k, a) in state.threads.iter().enumerate() {
        for b in &state.threads[k + 1..] {
            assert!(!(a.body == b.body && a.axis_point.dist(b.axis_point) < 1e-8), "duplicate thread on {}: {:?}", a.body, state.threads);
        }
    }
    let bodies: Vec<&String> = state.bodies.iter().map(|b| &b.name).collect();
    let with_threads: std::collections::BTreeSet<&str> = state.threads.iter().map(|t| t.body.as_str()).collect();
    assert_eq!(with_threads.len(), state.threads.len(), "{:?} on {bodies:?}", state.threads);
    assert!(state.threads.iter().any(|t| (t.axis_point.x - 20.0).abs() < 1e-8));
    assert!(state.threads.iter().any(|t| (t.axis_point.x + 20.0).abs() < 1e-8));
}

#[test]
fn combined_mirror_thread_dedup_preserves_distinct_markings() {
    let model = built(&threaded_copy_plate());
    let mut state = (*model.state()).clone();
    let seed = state.threads[0].clone();
    let mut same = seed.clone();
    same.feature += 1;
    same.axis_point.x += 1e-10;
    state.threads.push(same);
    super::dedup_threads(&mut state);
    assert_eq!(state.threads.len(), 1);
    let mut variants = vec![seed.clone(); 7];
    variants[0].body = "Other".into();
    variants[1].axis_point.x += 0.01;
    variants[2].axis = solidcraft_geom::UnitVec3::new(Vec3::X).unwrap();
    variants[3].start += 0.01;
    variants[4].end += 0.01;
    variants[5].hand = crate::thread_forms::ThreadHand::Left;
    variants[6].pitch += 0.01;
    state.threads.extend(variants);
    super::dedup_threads(&mut state);
    assert_eq!(state.threads.len(), 8);
}

/// A hole along a world axis beside a wall of the part it drills reads how high the part rises
/// from the part's exact box, without moving the part into the hole's frame: the moved copy was
/// a new record, which the kernel read in again with every blend face proved again, so on a
/// filleted part that was most of every hole drilled into it. A slanted hole still measures the
/// part in its own frame, where the box is tight about its axis.
#[test]
fn a_hole_along_an_axis_reads_the_part_beside_it_without_moving_it() {
    let plate = kernel::box_solid(Vec3::new(-50.0, -50.0, -5.0), Vec3::new(50.0, 50.0, 0.0)).unwrap();
    let wall = kernel::box_solid(Vec3::new(10.0, -50.0, 0.0), Vec3::new(20.0, 50.0, 10.0)).unwrap();
    let part = kernel::boolean(&plate, &wall, kernel::BoolOp::Union).unwrap().unwrap();
    let mut state = ModelState::default();
    state.bodies.push(ModelBody::new("Part".into(), part, 0));
    // Into the plate's top at the origin, square to it: the wall beside it is not in the way.
    let square = Plane::from_normal(Vec3::ZERO, Vec3::Z).unwrap();
    let (run_on, work) = measure(|| super::hole_run_on(&state, &square, 1.5, 0.5, &[]));
    assert_eq!((run_on.0, run_on.1.len()), (0.5, 0), "the run-on is kept whole");
    assert_eq!(work.run_on_frames, 0, "{work:?}");
    // Slanted, the part's box says nothing tight about the axis: it is measured in the frame.
    let slanted = Plane::from_normal(Vec3::ZERO, Vec3::new(0.0, 0.3, 1.0)).unwrap();
    let (_, work) = measure(|| super::hole_run_on(&state, &slanted, 1.5, 0.5, &[]));
    assert_eq!(work.run_on_frames, 1, "{work:?}");
}

/// A hole's direction never skips a body silently. A body whose exact box the kernel can't
/// measure is still asked for its faces at the hole's point, and a body that can't name its
/// faces there, or the normal of one of them, fails the hole instead of being left out (a body
/// left out keeps the saved direction, which may drill away from its face into the air).
#[test]
fn a_hole_direction_never_skips_a_body_the_kernel_cant_answer_for() {
    let p = Vec3::new(1.0, 2.0, 3.0);
    let tol = 1e-5;
    let up = Vec3::new(0.0, 0.0, 1.0);
    let refused = || kernel::KernelError::Failed("refused".into());
    // No exact box: the faces are still asked for, and the face found gives its normal.
    let got = super::hole_body_normals(Err(refused()), || Ok(vec![(4, 0.0)]), |f| Ok((f == 4).then_some(up)), p, tol).unwrap();
    assert_eq!(got, Some(vec![up]), "a body without an exact box is still asked for its faces");
    // A box that rules the point out skips the body without asking.
    let far = solidcraft_geom::Aabb3 { min: Vec3::new(10.0, 10.0, 10.0), max: Vec3::new(11.0, 11.0, 11.0) };
    let got = super::hole_body_normals(Ok(far), || Err(refused()), |_| Err(refused()), p, tol).unwrap();
    assert_eq!(got, None, "a box away from the point needs no face query");
    // A box that holds the point, and the kernel refuses the faces: an error, not a skip.
    let near = solidcraft_geom::Aabb3 { min: Vec3::ZERO, max: Vec3::new(5.0, 5.0, 5.0) };
    assert!(super::hole_body_normals(Ok(near), || Err(refused()), |_| Ok(Some(up)), p, tol).is_err(), "refused faces fail the hole");
    assert!(super::hole_body_normals(Err(refused()), || Err(refused()), |_| Ok(Some(up)), p, tol).is_err(), "no box and refused faces fail the hole");
    // A face found whose normal the kernel refuses: an error too.
    assert!(super::hole_body_normals(Ok(near), || Ok(vec![(0, 0.0)]), |_| Err(refused()), p, tol).is_err(), "a refused normal fails the hole");
    // No face that close: the body has nothing to say, and that is not an error.
    assert_eq!(super::hole_body_normals(Ok(near), || Ok(Vec::new()), |_| Err(refused()), p, tol).unwrap(), None);
    // A face with no normal at the point (an apex) is on the face but adds no normal.
    assert_eq!(super::hole_body_normals(Ok(near), || Ok(vec![(2, 0.0)]), |_| Ok(None), p, tol).unwrap(), Some(Vec::new()));
    // A face that has no normal at the point (the kernel says so) adds none; a kernel that fails
    // to answer still fails the hole.
    let none_here = super::normal_if_the_face_has_one(Err(kernel::KernelError::Invalid("the face has no normal at that point".into())));
    assert_eq!(none_here.unwrap(), None, "a pole or apex is no normal, not a failure");
    assert!(super::normal_if_the_face_has_one(Err(refused())).is_err(), "a failed answer still fails the hole");
    assert_eq!(super::normal_if_the_face_has_one(Ok(Some(up))).unwrap(), Some(up));
}

/// A hole whose point is a sphere's pole, where a sphere's face has no unique normal: the hole
/// gets an answer, never an error.
#[test]
fn a_hole_at_a_sphere_pole_is_not_refused() {
    let ball = kernel::sphere(Vec3::ZERO, 10.0).unwrap();
    let pole = Vec3::new(0.0, 0.0, 10.0);
    for face in 0..ball.face_count() {
        assert!(super::hole_face_normal(&ball, face, pole, 1e-6).is_ok(), "face {face} at the pole");
    }
}

/// A hole at a cone's apex, where the cone has no normal: alone it keeps its direction, and a
/// block whose face passes through the apex is no reason to refuse it: the faces that have a
/// normal decide, the block's top face here. Made-up
/// shapes: a cone of radius 5 and height 10 turned about the y axis, apex at (0, 10, 0); a block
/// "Under" from (-1, 9, -10), size 2 x 2 x 10, whose top face z = 0 holds the apex. The direction
/// +Z leaves that top face (its normal is +Z), so it is mirrored to -Z, into the block.
#[test]
fn a_hole_at_an_apex_beside_another_bodys_face_is_decided_by_the_faces_with_a_normal() {
    use kernel::api::{Loop2, Region2};
    let pts = [Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(0.0, 10.0)];
    let region = Region2 { outer: Loop2::polygon(&pts), holes: Vec::new() };
    let cone = kernel::revolve(&Plane::XY, &[region], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), std::f64::consts::TAU).unwrap().remove(0);
    let apex = Vec3::new(0.0, 10.0, 0.0);
    let mut state = ModelState::default();
    state.bodies.push(ModelBody::new("Cone".into(), cone, 0));
    let dir = Vec3::Z;
    let got = super::hole_dir_into_face(&state, apex, dir, &[], true).unwrap();
    assert!((got - dir).len2() < 1e-18, "a cone apex alone keeps the direction: {got:?}");
    let block = kernel::box_solid(Vec3::new(-1.0, 9.0, -10.0), Vec3::new(1.0, 11.0, 0.0)).unwrap();
    state.bodies.push(ModelBody::new("Under".into(), block, 1));
    let got = super::hole_dir_into_face(&state, apex, dir, &[], true).unwrap();
    assert!((got + dir).len2() < 1e-18, "the block's top face mirrors the direction into the block: {got:?}");
}

/// Two circles of radius 10 (curves `c0` at z = 0 and `c1` at z = 40) lofted into `Loft`, with
/// `connectors` and `leave` (#16528): the document and the loft's feature id.
fn circle_loft(connectors: Vec<LoftConnector>, leave: [Option<LoftEndLeave>; 2]) -> (Document, u64, u64) {
    let mut doc = Document::new("loft shape");
    let xy = || PlaneRef::Origin { name: "XY".into() };
    let s0 = add_circle_sketch(&mut doc, 0, xy(), Vec2::ZERO, 10.0, "c0");
    let s1 = add_circle_sketch(&mut doc, 0, PlaneRef::Offset { base: Box::new(xy()), distance: "40 mm".into() }, Vec2::ZERO, 10.0, "c1");
    let section = |sketch: u64| LoftSection { sketch: SketchId(sketch), profiles: ProfileSel::All, point: None, tip: Default::default() };
    let loft = doc
        .add_feature(
            FeatureKind::Loft {
                sections: vec![section(s0), section(s1)],
                operation: Operation::NewBody,
                targets: Vec::new(),
                target_features: Vec::new(),
                rails: Vec::new(),
                rail_fit: RailFit::Scale,
                centerline: None,
                connectors,
                leave,
                continuity: [kernel::Continuity::G0; 2],
            },
            None,
        )
        .unwrap();
    doc.feature_mut(loft).unwrap().body_names = vec!["Loft".into()];
    (doc, loft, s1)
}

/// A connector point on a curve of the circle loft's sections.
fn on_curve(curve: &str, at: f64) -> LoftConnectorPoint {
    LoftConnectorPoint { curve: curve.into(), at }
}

/// A loft connector names its sections' curves: when the curve one point names is deleted (the
/// section's circle drawn again, under another id), the loft fails with the typed error that
/// names the connector and the section, instead of dropping the connector (#16528).
#[test]
fn a_loft_connector_on_a_deleted_curve_fails_the_loft_naming_it() {
    let connector = LoftConnector { points: vec![on_curve("c0", 0.25), on_curve("c1", 0.25)] };
    let (mut doc, loft, top) = circle_loft(vec![connector], [None, None]);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let Some(FeatureKind::Sketch { sketch, .. }) = doc.feature_mut(top).map(|f| &mut f.kind) else { panic!("the top section is a sketch") };
    sketch.remove_curves(&[0]);
    sketch.add_circle(Vec2::ZERO, 10.0, None, Some("c2")).unwrap();
    model.evaluate(&doc);
    let error = model.result(loft).and_then(|r| r.error.clone()).unwrap_or_default();
    let want = DocError::LoftConnectorLost { connector: 0, section: 1, what: "curve `c1`".into() }.to_string();
    assert!(error.contains(&want), "{error}");
}

/// A loft without connectors or end angles saves exactly as lofts saved before them, keys and
/// all, and reads back to the same text; one with them saves them and reads them back as they
/// were (#16528).
#[test]
fn an_untouched_loft_saves_as_before_and_shape_control_reads_back() {
    let (plain, _, _) = circle_loft(Vec::new(), [None, None]);
    let text = plain.to_json();
    assert!(!text.contains("\"connectors\"") && !text.contains("\"leave\""), "{text}");
    assert_eq!(Document::from_json(&text).unwrap().to_json(), text);
    let connectors = vec![LoftConnector { points: vec![on_curve("c0", 0.25), on_curve("c1", 0.5)] }];
    let leave = [Some(LoftEndLeave { angle: 20.0, strength: 1.5 }), None];
    let (shaped, loft, _) = circle_loft(connectors.clone(), leave);
    let reopened = Document::from_json(&shaped.to_json()).unwrap();
    match &reopened.feature(loft).unwrap().kind {
        FeatureKind::Loft { connectors: read, leave: read_leave, .. } => assert_eq!((read, read_leave), (&connectors, &leave)),
        other => panic!("not a loft: {other:?}"),
    }
}

/// #25459: bodies built in the root and moved into components with `BodyTransfer`
/// (`component.move_bodies` / `component.from_bodies`), including chained transfers and
/// component-local edits after the transfer, keep `Model::evaluate_shared` on its placement-only
/// reuse fast path. Cross-component cuts or patterns replaying a feature across a transfer into
/// another component still fall back conservatively to ordinary evaluation.
#[test]
fn shared_evaluation_reuses_body_transfers_and_falls_back_when_crossed() {
    use crate::BodyName;
    use crate::joints::{Joint, JointKind, JointOrigin, Snap};
    use crate::points::{Dir, FacePick, Position};

    // 1. Positive reuse: boxes built in root, moved via BodyTransfer into Static (with non-identity
    //    transfer frame) and Rotor, plus a chained transfer and a local Fillet in Rotor.
    {
        let mut doc = Document::new("body transfer reuse");
        let static_comp = doc.add_component(Some("Static"), 0).unwrap();
        let staging = doc.add_component(Some("Staging"), 0).unwrap();
        let rotor = doc.add_component(Some("Rotor"), 0).unwrap();
        let static_occ = doc.occurrences.iter().find(|o| o.component == static_comp).unwrap().id;
        let rotor_occ = doc.occurrences.iter().find(|o| o.component == rotor).unwrap().id;
        doc.occurrences.iter_mut().find(|o| o.id == static_occ).unwrap().grounded = true;

        let make_box = |doc: &mut Document, corner: Vec3, size: Vec3, name: &str| {
            let id = doc
                .add_feature(
                    FeatureKind::Box {
                        corner: point_expr(corner),
                        length: format!("{}", size.x).into(),
                        width: format!("{}", size.y).into(),
                        height: format!("{}", size.z).into(),
                        operation: Operation::NewBody,
                        centred: false,
                        turn: None,
                    },
                    Some(name),
                )
                .unwrap();
            doc.feature_mut(id).unwrap().body_names = vec![name.into()];
            id
        };
        let b0 = make_box(&mut doc, Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0), "B0");
        let _arm = make_box(&mut doc, Vec3::new(0.0, -105.0, 45.0), Vec3::new(200.0, 10.0, 10.0), "Arm");

        let shift = rigid(Vec3::new(12.0, -4.0, 3.0), Vec3::ZERO, Vec3::Z, 0.2);
        let t0 = doc
            .add_feature(FeatureKind::BodyTransfer { bodies: vec![BodyName("B0".into())], from: 0, to: static_comp, transform: shift }, None)
            .unwrap();
        doc.feature_mut(t0).unwrap().component = static_comp;

        // Chained transfer: root -> Staging -> Rotor.
        let t1 = doc
            .add_feature(FeatureKind::BodyTransfer { bodies: vec![BodyName("Arm".into())], from: 0, to: staging, transform: crate::IDENTITY }, None)
            .unwrap();
        doc.feature_mut(t1).unwrap().component = staging;
        let t2 = doc
            .add_feature(
                FeatureKind::BodyTransfer { bodies: vec![BodyName("Arm".into())], from: staging, to: rotor, transform: crate::IDENTITY },
                None,
            )
            .unwrap();
        doc.feature_mut(t2).unwrap().component = rotor;

        // Component-local fillet in Rotor on the transferred body.
        let fillet = doc
            .add_feature(
                FeatureKind::Fillet {
                    faces: Vec::new(),
                    edges: vec![Position(Vec3::new(100.0, -105.0, 55.0))],
                    radius: "1.5".into(),
                    body: Some(BodyName("Arm".into())),
                    style: Default::default(),
                    fit: Default::default(),
                    corner: Default::default(),
                    setbacks: Vec::new(),
                    turn: Default::default(),
                    tangent_chain: false,
                    edge_radii: Vec::new(),
                    overflow: crate::FilletOverflow::RollPast,
                },
                Some("ArmFillet"),
            )
            .unwrap();
        doc.feature_mut(fillet).unwrap().component = rotor;

        doc.assembly.joints.push(Joint {
            id: 1,
            name: "J".into(),
            kind: JointKind::Revolute,
            a: JointOrigin::new(static_occ, Snap::Frame { origin: Vec3::new(0.0, -100.0, 50.0), z: Vec3::Z, x: Some(Vec3::X) }),
            b: JointOrigin::new(rotor_occ, Snap::Frame { origin: Vec3::new(0.0, -100.0, 50.0), z: Vec3::Z, x: Some(Vec3::X) }),
            values: vec![0.0],
            limits: Vec::new(),
            flip: false,
            offset: 0.0,
            angle: 0.0,
            suppressed: false,
            exprs: Default::default(),
            offset_xy: [0.0; 2],
            captured: None,
            base_values: None,
            base_exprs: Vec::new(),
            starts_at: None,
            constraint: None,
            dynamics: Vec::new(),
        });

        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc), "initial evaluation must run");
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
        let proven = model.state();

        for deg in [30.0_f64, 90.0, 180.0, -45.0] {
            let d = Arc::make_mut(&mut doc);
            d.assembly.joints[0].values[0] = deg.to_radians();
            let solution = joints::solve(d, &model.state());
            assert!(solution.errors.is_empty() && solution.conflicts.is_empty(), "deg={deg}: {solution:?}");
            d.apply_joint_solution(&solution);

            assert!(!model.evaluate_shared(&doc), "joint drive to {deg} deg must hit placement-only reuse");
            assert_eq!(model.last_recomputed, 0);
            assert!(Arc::ptr_eq(&proven, &model.state()));
            assert!(model.is_current(&doc));
            assert_world_bit_exact(&doc, &model, &format!("body transfer joint {deg} deg"));
        }

        // Editing a geometry input or transfer matrix invalidates and then re-proves.
        let FeatureKind::Box { length, .. } = &mut Arc::make_mut(&mut doc).feature_mut(b0).unwrap().kind else { panic!("box") };
        *length = "14".into();
        assert!(model.evaluate_shared(&doc), "geometry edit before BodyTransfer must invalidate");
        let next_proven = model.state();
        place(Arc::make_mut(&mut doc), rotor, rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.3));
        assert!(!model.evaluate_shared(&doc), "move after re-evaluation must hit placement-only reuse");
        assert!(Arc::ptr_eq(&next_proven, &model.state()));
        assert_world_bit_exact(&doc, &model, "body transfer after edit");
    }

    // 2. Negative fallback: a root Cut modifying a body after BodyTransfer moved it into Rotor.
    {
        let mut doc = Document::new("cross-component cut after transfer");
        let rotor = doc.add_component(Some("Rotor"), 0).unwrap();
        let plate = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::ZERO),
                    length: "20".into(),
                    width: "20".into(),
                    height: "10".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some("Plate"),
            )
            .unwrap();
        doc.feature_mut(plate).unwrap().body_names = vec!["Plate".into()];
        let tr = doc
            .add_feature(FeatureKind::BodyTransfer { bodies: vec![BodyName("Plate".into())], from: 0, to: rotor, transform: crate::IDENTITY }, None)
            .unwrap();
        doc.feature_mut(tr).unwrap().component = rotor;
        // Cut stays in root (0) while targeting Plate (now in Rotor).
        let cut = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::new(5.0, 5.0, 0.0)),
                    length: "10".into(),
                    width: "10".into(),
                    height: "10".into(),
                    operation: Operation::Cut,
                    centred: false,
                    turn: None,
                },
                Some("RootCut"),
            )
            .unwrap();
        doc.feature_mut(cut).unwrap().participants = vec!["Plate".into()];

        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc));
        place(Arc::make_mut(&mut doc), rotor, rigid(Vec3::new(4.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
        assert!(model.evaluate_shared(&doc), "root cut into transferred body must fall back to ordinary evaluation");
        assert_world_bit_exact(&doc, &model, "root cut after transfer");
    }

    // 3. Negative fallback: a root Pattern replaying a root Hole after BodyTransfer moved the
    //    body into Rotor (even when the pattern copy misses the body at the initial pose).
    {
        let mut doc = Document::new("pattern across body transfer");
        let rotor = doc.add_component(Some("Rotor"), 0).unwrap();
        let plate = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::ZERO),
                    length: "20".into(),
                    width: "20".into(),
                    height: "10".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some("Plate"),
            )
            .unwrap();
        doc.feature_mut(plate).unwrap().body_names = vec!["Plate".into()];
        let hole = doc
            .add_feature(
                FeatureKind::Hole {
                    position: FacePick(Vec3::new(5.0, 10.0, 10.0)),
                    at: None,
                    direction: point_expr(-Vec3::Z),
                    diameter: "4".into(),
                    depth: Some("10".into()),
                    hole: HoleKind::Simple,
                    points: None,
                    thread: None,
                    auto_thread_diameter: false,
                    saved_drill_for: None,
                    clearance: None,
                    thread_depth: None,
                    hand: Default::default(),
                    thread_class: None,
                    modeled: false,
                    ease_out: None,
                    to: None,
                    to_ref: None,
                    references: Vec::new(),
                    old_surface_start: false,
                    mirror_outward: false,
                    measure_from: Default::default(),
                    hardware: None,
                    from_position: false,
                    position_in_component: false,
                    face_as_drawn: false,
                    half_turn_flanks: false,
                    drilled_then_sized: false,
                    far: None,
                },
                Some("Hole1"),
            )
            .unwrap();
        let tr = doc
            .add_feature(FeatureKind::BodyTransfer { bodies: vec![BodyName("Plate".into())], from: 0, to: rotor, transform: crate::IDENTITY }, None)
            .unwrap();
        doc.feature_mut(tr).unwrap().component = rotor;
        let pat = doc
            .add_feature(
                FeatureKind::Pattern {
                    body_name_template: None,
                    body_name_start: None,
                    features: vec![FeatureId(hole)],
                    pattern: crate::PatternKind::Rectangular {
                        dir1: Dir(Vec3::X),
                        count1: "2".into(),
                        spacing1: "8".into(),
                        dir2: None,
                        count2: None,
                        spacing2: None,
                        reference1: None,
                        reference2: None,
                        skip: Vec::new(),
                        skip_members: Vec::new(),
                        alignment: Default::default(),
                        alignment2: Default::default(),
                        reversed: false,
                        reversed2: false,
                        distance1: Default::default(),
                        distance2: Default::default(),
                        extent1: Default::default(),
                        extent2: Default::default(),
                        copy_at_end1: false,
                        copy_at_end2: false,
                        spacing_list1: Vec::new(),
                        spacing_list2: Vec::new(),
                    },
                    bodies: Vec::new(),
                    placements: Vec::new(),
                    components: Vec::new(),
                    occurrences: Vec::new(),
                    seeds: Vec::new(),
                    join: false,
                    blend_copies_together: false,
                },
                Some("Pat"),
            )
            .unwrap();
        doc.feature_mut(pat).unwrap().participants = vec!["Plate".into()];

        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc));
        place(Arc::make_mut(&mut doc), rotor, rigid(Vec3::new(0.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.5));
        assert!(model.evaluate_shared(&doc), "pattern across BodyTransfer into another component must fall back");
        assert_world_bit_exact(&doc, &model, "pattern across transfer");
    }
}

/// A grounded part and a part turned by a revolute joint about Z at (0, -100, 50), for the
/// placement-only reuse tests: returns the document and the two components.
fn grounded_and_turned_parts(name: &str) -> (Document, u64, u64) {
    use crate::joints::{Joint, JointKind, JointOrigin, Snap};
    let mut doc = Document::new(name);
    let fixed = doc.add_component(Some("Static"), 0).unwrap();
    let turned = doc.add_component(Some("Rotor"), 0).unwrap();
    let fixed_occ = doc.occurrences.iter().find(|o| o.component == fixed).unwrap().id;
    let turned_occ = doc.occurrences.iter().find(|o| o.component == turned).unwrap().id;
    doc.occurrences.iter_mut().find(|o| o.id == fixed_occ).unwrap().grounded = true;
    let arm = add_named(
        &mut doc,
        FeatureKind::Box {
            corner: point_expr(Vec3::new(0.0, -105.0, 45.0)),
            length: "200".into(),
            width: "10".into(),
            height: "10".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        },
    );
    doc.feature_mut(arm).unwrap().component = turned;
    let at = Snap::Frame { origin: Vec3::new(0.0, -100.0, 50.0), z: Vec3::Z, x: Some(Vec3::X) };
    doc.assembly.joints.push(Joint {
        id: 1,
        name: "J".into(),
        kind: JointKind::Revolute,
        a: JointOrigin::new(fixed_occ, at.clone()),
        b: JointOrigin::new(turned_occ, at),
        values: vec![0.0],
        limits: Vec::new(),
        flip: false,
        offset: 0.0,
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        offset_xy: [0.0; 2],
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        dynamics: Vec::new(),
    });
    (doc, fixed, turned)
}

/// Turns the joint of [`grounded_and_turned_parts`] to `deg` and refreshes the model as a motion
/// study step does; returns whether the timeline was evaluated.
fn turn_joint(doc: &mut Arc<Document>, model: &mut Model, deg: f64) -> bool {
    let d = Arc::make_mut(doc);
    d.assembly.joints[0].values[0] = deg.to_radians();
    let solution = joints::solve(d, &model.state());
    assert!(solution.errors.is_empty() && solution.conflicts.is_empty(), "deg={deg}: {solution:?}");
    d.apply_joint_solution(&solution);
    model.evaluate_shared(doc)
}

/// A sketch on XY with one line `path` from the origin to `to`, in component `comp`.
fn path_sketch_in(doc: &mut Document, comp: u64, to: Vec2) -> u64 {
    let mut sk = Sketch::new();
    let a = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let b = sk.add_point(to, None).unwrap();
    sk.add_line_pts(a, b, Some("path")).unwrap();
    let id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
    doc.feature_mut(id).unwrap().component = comp;
    id
}

fn pipe_along(sketch: u64) -> FeatureKind {
    serde_json::from_value(serde_json::json!({"type": "pipe", "path_sketch": sketch, "path": ["path"], "diameter": "4"})).unwrap()
}

/// Pipes, coils and construction planes whose inputs are all in their own component keep a motion
/// study on placement-only reuse: one of them in a design no longer makes every step evaluate the
/// whole timeline. A pipe along another component's sketch, or a coil about a construction axis,
/// still evaluates again.
#[test]
fn shared_evaluation_reuses_local_pipes_coils_and_construction_planes() {
    // 1. All local: a pipe along its own sketch, a coil of its own section, a construction plane
    //    offset from XY, all in the grounded part; turning the other part evaluates nothing.
    {
        let (mut doc, fixed, turned) = grounded_and_turned_parts("local pipe, coil and plane");
        let path = path_sketch_in(&mut doc, fixed, Vec2::new(40.0, 0.0));
        let pipe = add_named(&mut doc, pipe_along(path));
        doc.feature_mut(pipe).unwrap().component = fixed;
        // A pipe in the turned part along that part's own sketch: its path is read in the part's
        // own frame exactly, so it is the same at every placement, bit for bit.
        let turned_path = path_sketch_in(&mut doc, turned, Vec2::new(0.0, -60.0));
        let turned_pipe = add_named(&mut doc, pipe_along(turned_path));
        doc.feature_mut(turned_pipe).unwrap().component = turned;
        let coil = add_named(
            &mut doc,
            serde_json::from_value(serde_json::json!({
                "type": "coil", "base": ["0", "30", "0"], "diameter": "20", "pitch": "8", "turns": "2", "section_size": "1"
            }))
            .unwrap(),
        );
        doc.feature_mut(coil).unwrap().component = fixed;
        let plane = doc
            .add_feature(
                FeatureKind::ConstructionPlane {
                    plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "5".into() },
                },
                None,
            )
            .unwrap();
        doc.feature_mut(plane).unwrap().component = fixed;

        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc), "initial evaluation must run");
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
        let proven = model.state();
        for deg in [30.0_f64, 90.0, 180.0, -45.0] {
            assert!(!turn_joint(&mut doc, &mut model, deg), "turning to {deg} deg must hit placement-only reuse");
            assert_eq!(model.last_recomputed, 0);
            assert!(Arc::ptr_eq(&proven, &model.state()));
            assert_world_bit_exact(&doc, &model, &format!("local pipe, coil and plane at {deg} deg"));
        }
    }

    // 2. A pipe in the turned part along a sketch of the grounded part reads the sketch through
    //    the parts' placements: turning evaluates again.
    {
        let (mut doc, fixed, turned) = grounded_and_turned_parts("pipe along another part's sketch");
        let path = path_sketch_in(&mut doc, fixed, Vec2::new(40.0, 0.0));
        let pipe = add_named(&mut doc, pipe_along(path));
        doc.feature_mut(pipe).unwrap().component = turned;
        let mut doc = Arc::new(doc);
        let mut model = Model::new();
        assert!(model.evaluate_shared(&doc));
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
        assert!(turn_joint(&mut doc, &mut model, 60.0), "a pipe along another part's sketch must evaluate again");
        assert_world_bit_exact(&doc, &model, "pipe along another part's sketch");
    }

    // 3. A coil about a construction axis (which may be on any part) or a world axis (taken into the
    //    coil's frame through its part's placement) is not local.
    for axis in [AxisRef::Construction { feature: 1.into() }, AxisRef::World { axis: "Z".into() }] {
        let (mut doc, fixed, _) = grounded_and_turned_parts("coil about an outside axis");
        let coil = add_named(
            &mut doc,
            serde_json::from_value(serde_json::json!({
                "type": "coil", "base": ["0", "30", "0"], "diameter": "20", "pitch": "8", "turns": "2", "section_size": "1"
            }))
            .unwrap(),
        );
        let feature = doc.feature_mut(coil).unwrap();
        feature.component = fixed;
        let FeatureKind::Coil { axis_ref, .. } = &mut feature.kind else { panic!("expected a Coil") };
        *axis_ref = Some(axis.clone());
        let feature = doc.feature(coil).unwrap().clone();
        let before = ModelState::default();
        let components: std::collections::HashMap<u64, u64> = doc.features.iter().map(|g| (g.id, g.component)).collect();
        assert!(!super::placement_reuse::placement_local_feature(&doc, &feature, &before, &before, &components), "{axis:?}");
    }
}

/// #25703: an Extrude Through All that names its target bodies reads only those bodies'
/// bounds, so changing an unrelated body restores the cut instead of rebuilding it (including
/// two-sided `through_all2` and a pattern replaying the cut). An untargeted Through All reads
/// every body and still rebuilds when any body changes.
#[test]
fn through_all_extrude_with_explicit_targets_reuses_cache_when_unrelated_body_changes() {
    let make_doc = |targets: Vec<BodyName>, through_all: bool, through_all2: bool, with_pattern: bool| {
        let mut doc = Document::new("through-all-cache");
        doc.set_param("L", "50 mm", None, None).unwrap();
        doc.set_param("W", "20 mm", None, None).unwrap();
        let mover = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::new(-200.0, 0.0, 0.0)),
                    length: "L".into(),
                    width: "10".into(),
                    height: "10".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some("Mover"),
            )
            .unwrap();
        doc.feature_mut(mover).unwrap().body_names = vec!["Mover".into()];
        let block = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::new(0.0, -5.0, 0.0)),
                    length: "30".into(),
                    width: "W".into(),
                    height: "20".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some("Block"),
            )
            .unwrap();
        doc.feature_mut(block).unwrap().body_names = vec!["Block".into()];
        let mut sk = solidcraft_sketch::Sketch::new();
        // Plane::XZ has x = +X, y = -Z, normal = +Y, so y in [-15, -5] maps to z in [5, 15].
        let p0 = sk.add_point(Vec2::new(5.0, -15.0), None).unwrap();
        let p1 = sk.add_point(Vec2::new(11.0, -15.0), None).unwrap();
        let p2 = sk.add_point(Vec2::new(11.0, -5.0), None).unwrap();
        let p3 = sk.add_point(Vec2::new(5.0, -5.0), None).unwrap();
        for (a, b) in [(p0, p1), (p1, p2), (p2, p3), (p3, p0)] {
            sk.add_curve(solidcraft_sketch::CurveKind::Line { a, b }, None).unwrap();
        }
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XZ".into() }, sketch: sk }, Some("Sk")).unwrap();
        let extent: Extent = serde_json::from_value(serde_json::json!({
            "distance": if through_all { "1" } else { "5" },
            "distance2": through_all2.then_some("1"),
            "direction": if through_all2 { "positive" } else { "symmetric" },
            "through_all": through_all,
            "through_all2": through_all2,
        }))
        .unwrap();
        let cut = doc
            .add_feature(
                FeatureKind::Extrude {
                    sketch: SketchId(sketch),
                    profiles: ProfileSel::All,
                    extent,
                    operation: Operation::Cut,
                    targets,
                    target_features: Vec::new(),
                    thin: None,
                },
                Some("Cut"),
            )
            .unwrap();
        if with_pattern {
            doc.add_feature(
                FeatureKind::Pattern {
                    body_name_template: None,
                    body_name_start: None,
                    features: vec![FeatureId(cut)],
                    pattern: crate::PatternKind::Rectangular {
                        dir1: Dir(Vec3::X),
                        count1: "2".into(),
                        spacing1: "12".into(),
                        dir2: None,
                        count2: None,
                        spacing2: None,
                        reference1: None,
                        reference2: None,
                        skip: Vec::new(),
                        skip_members: Vec::new(),
                        alignment: Default::default(),
                        alignment2: Default::default(),
                        reversed: false,
                        reversed2: false,
                        distance1: Default::default(),
                        distance2: Default::default(),
                        extent1: Default::default(),
                        extent2: Default::default(),
                        copy_at_end1: false,
                        copy_at_end2: false,
                        spacing_list1: Vec::new(),
                        spacing_list2: Vec::new(),
                    },
                    bodies: Vec::new(),
                    placements: Vec::new(),
                    components: Vec::new(),
                    occurrences: Vec::new(),
                    seeds: Vec::new(),
                    join: false,
                    blend_copies_together: false,
                },
                Some("Pat"),
            )
            .unwrap();
        }
        doc
    };

    // 1. Targeted symmetric Through All cut: changing Mover restores Block, Sk, and Cut.
    let mut doc = make_doc(vec![BodyName("Block".into())], true, false, false);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    assert!((volume(&model, "Block") - (30.0 * 20.0 * 20.0 - 6.0 * 10.0 * 20.0)).abs() < 1e-4);

    for l in ["60 mm", "70 mm"] {
        doc.set_param("L", l, None, None).unwrap();
        model.evaluate(&doc);
        assert_eq!((model.last_recomputed, model.last_restored), (1, 3), "L={l}");
        assert!((volume(&model, "Block") - (30.0 * 20.0 * 20.0 - 6.0 * 10.0 * 20.0)).abs() < 1e-4);
    }

    // Changing the targeted body Block must rebuild Block and Cut (Mover stays in the unchanged prefix).
    doc.set_param("W", "30 mm", None, None).unwrap();
    model.evaluate(&doc);
    assert_eq!((model.last_recomputed, model.last_restored), (2, 1));
    assert!((volume(&model, "Block") - (30.0 * 30.0 * 20.0 - 6.0 * 10.0 * 30.0)).abs() < 1e-4);

    // 2. Targeted two-sided Through All (`through_all2`): changing Mover restores Cut.
    let mut doc = make_doc(vec![BodyName("Block".into())], false, true, false);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    doc.set_param("L", "60 mm", None, None).unwrap();
    model.evaluate(&doc);
    assert_eq!((model.last_recomputed, model.last_restored), (1, 3), "through_all2 targeted");
    doc.set_param("W", "30 mm", None, None).unwrap();
    model.evaluate(&doc);
    assert_eq!((model.last_recomputed, model.last_restored), (2, 1), "through_all2 target changed");

    // 3. Untargeted Through All: reads all bodies' bounds, so changing Mover still rebuilds Cut.
    let mut doc = make_doc(vec![], true, false, false);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    doc.set_param("L", "60 mm", None, None).unwrap();
    model.evaluate(&doc);
    assert_eq!((model.last_recomputed, model.last_restored), (2, 2), "untargeted through_all must rebuild");

    // 4. Pattern replaying a targeted Through All cut: changing Mover restores Cut and Pat.
    let mut doc = make_doc(vec![BodyName("Block".into())], true, false, true);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    doc.set_param("L", "60 mm", None, None).unwrap();
    model.evaluate(&doc);
    assert_eq!((model.last_recomputed, model.last_restored), (1, 4), "pattern of targeted through_all");
    doc.set_param("W", "30 mm", None, None).unwrap();
    model.evaluate(&doc);
    assert_eq!((model.last_recomputed, model.last_restored), (3, 1), "pattern rebuilds when target changes");
    assert!((volume(&model, "Block") - (30.0 * 30.0 * 20.0 - 2.0 * 6.0 * 10.0 * 30.0)).abs() < 1e-4);
}

// Based on the public reproduction and regression in #27073 by aw113sgte.
fn independent_blocks_for_replay() -> Document {
    let mut doc = Document::new("replays");
    doc.set_param("L", "10 mm", None, None).unwrap();
    let first = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(-50.0, 0.0, 0.0)),
                length: "L".into(),
                width: "10".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("First"),
        )
        .unwrap();
    doc.feature_mut(first).unwrap().body_names = vec!["First".into()];
    for i in 0..5 {
        block(&mut doc, &format!("Block{i}"), Vec3::new(20.0 * i as f64, 0.0, 0.0), [5.0, 5.0, 5.0]);
    }
    doc
}

/// A replay already has its change in the cache. Storing another whole model after every
/// replay costs a pass over all bodies and consumes the budget for no new computation.
#[test]
fn replayed_features_are_not_kept_again_as_whole_models() {
    let mut doc = independent_blocks_for_replay();
    let n = doc.features.len();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    assert_eq!(model.cache.lock().unwrap().len(), n);

    for (edit, length) in [12.0, 10.0, 12.0].into_iter().enumerate() {
        doc.set_param("L", &format!("{length} mm"), None, None).unwrap();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let recomputed = usize::from(edit == 0);
        assert_eq!((model.last_recomputed, model.last_restored), (recomputed, n - recomputed));
        assert_eq!(model.cache.lock().unwrap().len(), n + 1, "only the changed first box adds a whole model");

        let mut fresh = Model::new();
        fresh.evaluate(&doc);
        assert!(fresh.results.iter().all(|r| r.error.is_none()), "{:?}", fresh.results);
        let state = model.state();
        let fresh_state = fresh.state();
        assert_eq!(state.bodies.len(), n);
        assert_eq!(state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>(), fresh_state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
        for body in &state.bodies {
            let expected = if body.name == "First" { length * 10.0 * 10.0 } else { 5.0 * 5.0 * 5.0 };
            assert!((volume(&model, &body.name) - expected).abs() < 1e-6, "{} at L={length}", body.name);
            assert!((volume(&model, &body.name) - volume(&fresh, &body.name)).abs() < 1e-6, "{} at L={length}", body.name);
        }
    }
}

/// An evaluation ahead still holds whole replay results for its following run. Their
/// added bodies must remain charged even when the ordinary cache stores no new whole model.
#[test]
fn replayed_features_kept_for_the_next_run_are_charged() {
    let mut doc = independent_blocks_for_replay();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let kept = Arc::new(KeptResults::default());
    model.keep(Some(kept.clone()));
    doc.set_param("L", "12 mm", None, None).unwrap();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    assert_eq!((model.last_recomputed, model.last_restored), (1, 5));
    assert_eq!(kept.len(), 6);
    let mut before = Arc::new(ModelState::default());
    let mut expected = 0;
    for result in &model.results {
        let added = result.state.added_bytes(&before);
        assert!(added > 0, "each box adds a body, including a replayed box");
        expected += added;
        before = result.state.clone();
    }
    assert_eq!(kept.bytes(), expected, "replayed bodies count against the ahead-run byte budget");
    assert_eq!(model.cache.lock().unwrap().len(), 7, "keeping an ahead-run result does not duplicate it in the ordinary cache");
}

/// A plate, a block away from it, and a rectangle (`y[0]` to `y[1]` across the plate) of a sketch
/// under it extruded Through All with no target bodies: the plate, the block, the sketch and the
/// extrude, in this order.
fn plate_run_through(operation: Operation, y: [f64; 2]) -> Document {
    let mut doc = Document::new("Through all");
    block(&mut doc, "Plate", Vec3::ZERO, [40.0, 30.0, 10.0]);
    block(&mut doc, "Far", Vec3::new(100.0, 12.0, 20.0), [20.0, 5.0, 6.0]);
    let mut sk = Sketch::new();
    let p = [(10.0, y[0]), (20.0, y[0]), (20.0, y[1]), (10.0, y[1])].map(|(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap());
    for (a, b) in [(p[0], p[1]), (p[1], p[2]), (p[2], p[3]), (p[3], p[0])] {
        sk.add_curve(solidcraft_sketch::CurveKind::Line { a, b }, None).unwrap();
    }
    let plane = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "-2 mm".into() };
    let sketch = doc.add_feature(FeatureKind::Sketch { plane, sketch: sk }, Some("Sk")).unwrap();
    let extent: Extent = serde_json::from_value(serde_json::json!({"distance": "1", "direction": "symmetric", "through_all": true})).unwrap();
    let kind = FeatureKind::Extrude {
        sketch: SketchId(sketch),
        profiles: ProfileSel::All,
        extent,
        operation,
        targets: Vec::new(),
        target_features: Vec::new(),
        thin: None,
    };
    doc.add_feature(kind, Some("Run")).unwrap();
    doc
}

/// A cut that splits a body says so with each piece's volume (#29302), measured when the note is
/// read and not while the cut is evaluated: every evaluation of a spline cut through two rounds
/// spent 161 ms of its 861 integrating its two pieces for a note only `timeline.inspect` reads.
/// The slot (x 10..20) runs through the 40 x 30 x 10 mm plate, leaving 10 x 30 x 10 and
/// 20 x 30 x 10 mm³; the bodies measured for the note are the model's own, so the measure stays
/// with them for whatever asks next.
#[test]
fn a_cut_split_measures_its_pieces_only_when_its_note_is_read() {
    let doc = plate_run_through(Operation::Cut, [-5.0, 35.0]);
    let mut model = Model::new();
    model.evaluate(&doc);
    let integrated = |model: &Model| -> Vec<bool> {
        model.state().bodies.iter().filter(|b| b.name.starts_with("Plate")).map(|b| b.body.cached_measure_bits().0.is_some()).collect()
    };
    assert_eq!(integrated(&model), [false, false], "a piece was integrated while the cut was evaluated");
    let note = model.results[3].cut_split_note().expect("the cut split the plate");
    assert!(note.starts_with("the cut split `Plate` into 2 bodies: `Plate` ("), "{note}");
    assert!(note.contains("`Plate (1)` (") && note.contains("(3000 mm³)") && note.contains("(6000 mm³)"), "{note}");
    assert_eq!(integrated(&model), [true, true], "the note measured bodies other than the model's");
}

/// An Extrude Through All with no target bodies reads every body of the model, each of which says
/// how far it runs: a change undone brings its result back, and any body, its sketch or its own
/// definition changed builds it again. (A join shows how far it ran; a cut does not.)
#[test]
fn a_through_all_extrude_with_no_targets_comes_back_with_an_undo() {
    for operation in [Operation::Cut, Operation::Join] {
        let mut doc = plate_run_through(operation, [10.0, 20.0]);
        let part = doc.add_component(Some("Part"), 0).unwrap();
        let [plate, far, sketch, run] = [0, 1, 2, 3].map(|i: usize| doc.features[i].id);
        let mut model = Model::new();
        model.evaluate(&doc);
        assert_as_fresh(&model, &doc, "made");
        let reads = doc.feature(run).unwrap().reads(&doc, &BTreeMap::new(), &model.state_before(run)).expect("the extrude knows what it reads");
        assert_eq!((reads.bodies, reads.sketches), (vec![0, 1], vec![sketch]), "every body and its sketch");
        let before = volume(&model, "Plate");

        // The bodies: the plate, and one away from it, in the extrude's way, hidden, gone or new.
        edit_and_undo(&mut model, &doc, "the plate grows", 2, |d| reshape(d, plate, Vec3::ZERO, [50.0, 30.0, 10.0]));
        edit_and_undo(&mut model, &doc, "the block grows", 2, |d| reshape(d, far, Vec3::new(100.0, 12.0, 20.0), [20.0, 5.0, 16.0]));
        edit_and_undo(&mut model, &doc, "the block in the way", 2, |d| reshape(d, far, Vec3::new(12.0, 12.0, 20.0), [20.0, 5.0, 6.0]));
        edit_and_undo(&mut model, &doc, "the block hidden", 0, |d| d.visibility.hidden_bodies = vec!["Far".into()]);
        edit_and_undo(&mut model, &doc, "the block suppressed", 1, |d| d.feature_mut(far).unwrap().suppressed = true);
        // The same bodies as with it suppressed, so that result comes back.
        edit_and_undo(&mut model, &doc, "the block gone", 0, |d| {
            d.features.remove(1);
        });
        edit_and_undo(&mut model, &doc, "the block in another part", 2, |d| d.feature_mut(far).unwrap().component = part);
        edit_and_undo(&mut model, &doc, "a new block in the way", 2, |d| {
            block(d, "New", Vec3::new(15.0, 15.0, 40.0), [10.0, 10.0, 5.0]);
            let new = d.features.pop().unwrap();
            d.features.insert(2, new);
        });
        edit_and_undo(&mut model, &doc, "another body under the plate's name", 2, |d| {
            d.feature_mut(plate).unwrap().kind = FeatureKind::Cylinder {
                base: point_expr(Vec3::ZERO),
                axis: crate::dir_expr(Vec3::Z),
                radius: "30".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            };
        });
        // Its sketch.
        edit_and_undo(&mut model, &doc, "a corner moves", 2, |d| {
            let points = &mut d.sketch_mut(sketch).unwrap().points;
            points.iter_mut().find(|p| p.pos.x > 15.0 && p.pos.y > 15.0).unwrap().pos = Vec2::new(22.0, 22.0);
        });
        edit_and_undo(&mut model, &doc, "the sketch's plane moves", 2, |d| {
            if let FeatureKind::Sketch { plane, .. } = &mut d.feature_mut(sketch).unwrap().kind {
                *plane = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "-3 mm".into() };
            }
        });
        // Its own definition.
        edit_and_undo(&mut model, &doc, "one way", 1, |d| {
            if let FeatureKind::Extrude { extent, .. } = &mut d.feature_mut(run).unwrap().kind {
                extent.direction = crate::Direction::Positive;
            }
        });

        // Several edits undone one by one, then made again: the block's height is the join's.
        let steps = [6.0, 10.0, 14.0, 18.0].map(|height| {
            let mut d = doc.clone();
            reshape(&mut d, far, Vec3::new(100.0, 12.0, 20.0), [20.0, 5.0, height]);
            d
        });
        for d in &steps {
            model.evaluate(d);
        }
        assert_eq!(volume(&model, "Plate") > before + 1.0, operation == Operation::Join, "the tallest block's reach");
        undo_and_redo(&mut model, steps.iter().rev().chain(&steps), "the block's height");
    }

    // A cut that splits the plate says so again when it comes back.
    let doc = plate_run_through(Operation::Cut, [-5.0, 35.0]);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results[3].cut_split_note().is_some(), "{:?}", model.results[3]);
    edit_and_undo(&mut model, &doc, "a split plate grows", 2, |d| reshape(d, doc.features[0].id, Vec3::ZERO, [50.0, 30.0, 10.0]));
    assert!(model.results[3].cut_split_note().is_some(), "{:?}", model.results[3]);
}

#[test]
fn a_walk_maps_the_timeline_once_however_many_features_read_bodies() {
    // Every cut reads where the bodies of its part are placed, and finds a body's part through the
    // feature that made it. Mapping the timeline for each cut made an evaluation of a large
    // assembly cost its features squared, even with every feature taken from the cache.
    let maps = |blocks: usize| {
        let mut doc = Document::new("blocks");
        blocks_with_cuts(&mut doc, 0, blocks, blocks);
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
        let work = counted(|| model.evaluate(&doc));
        assert_eq!(model.last_recomputed, 0);
        work.feature_maps
    };
    let (few, many) = (maps(4), maps(24));
    assert!(few >= 1, "the cuts found no body's part through its feature");
    assert_eq!(few, many, "the timeline was mapped {few} times for 4 cuts, {many} for 24");
}

/// A hole drilled at a position reads only the bodies near its axis line: an edit of a body far
/// from it does not drill it again, while moving that body onto the axis does, and both give what
/// a cold evaluation gives. With its position's face name stored (as the command stores it) too.
/// (The plate is the largest body: the hole's tolerances follow the largest body's size.)
#[test]
fn a_hole_is_not_drilled_again_for_an_edit_of_a_body_off_its_axis() {
    for named in [false, true] {
        let mut doc = Document::new("hole off axis");
        doc.set_param("bx", "100 mm", None, None).unwrap();
        doc.set_param("bh", "6 mm", None, None).unwrap();
        let plate = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::ZERO),
                    length: "40".into(),
                    width: "40".into(),
                    height: "6".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some("Plate"),
            )
            .unwrap();
        doc.feature_mut(plate).unwrap().body_names = vec!["Plate".into()];
        let other = doc
            .add_feature(
                FeatureKind::Box {
                    corner: [crate::Expr::from("bx"), crate::Expr::from("0"), crate::Expr::from("-20")],
                    length: "20".into(),
                    width: "20".into(),
                    height: "bh".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some("Other"),
            )
            .unwrap();
        doc.feature_mut(other).unwrap().body_names = vec!["Other".into()];
        let kind = hole(Vec3::new(10.0, 10.0, 6.0), Vec3::new(0.0, 0.0, -1.0), 3.0);
        let names = if named {
            let mut seed = Model::new();
            seed.evaluate(&doc);
            let names = face_point_names(&doc, &seed.state(), &kind, 0).unwrap();
            assert!(names.iter().any(|n| !n.is_empty()), "{names:?}");
            names
        } else {
            Vec::new()
        };
        let hole_f = doc.add_feature(kind, Some("Hole1")).unwrap();
        doc.feature_mut(hole_f).unwrap().face_names = names;
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        // Far from the axis: only the edited body is built again and the hole is taken from the
        // cache (the plate, before the edit, is neither recomputed nor counted as restored).
        doc.set_param("bh", "8 mm", None, None).unwrap();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()));
        assert_eq!((model.last_recomputed, model.last_restored), (1, 1), "named: {named}");
        assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&doc)), "named: {named}");
        // Under the hole, which drills through all: the hole cuts it too.
        doc.set_param("bx", "0 mm", None, None).unwrap();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()));
        assert_eq!(model.last_recomputed, 2, "named: {named}");
        let cold = cold_model(&doc);
        assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold), "named: {named}");
        let volume = |m: &Model| kernel::measure(&m.state().body("Other").unwrap().body).unwrap().volume;
        assert!(volume(&model) < 20.0 * 20.0 * 8.0 - 1.0, "the moved body is drilled: {}", volume(&model));
        // And back off the axis.
        doc.set_param("bx", "100 mm", None, None).unwrap();
        model.evaluate(&doc);
        assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&doc)), "named: {named}");
    }
}

/// An import's result stays cached while its feature is in the design, whatever the byte budget
/// of the other changes drops (a design whose imported parts hold more than that budget parsed
/// some of their STEP text again on every replay); an edited import's earlier result and a
/// deleted import's result go back to the bounded changes.
#[test]
fn imports_stay_cached_while_their_feature_is_in_the_design() {
    use super::{CachedEval, Change, EvalCache, ImportChange};
    let import = |n: usize| CachedEval {
        error: None,
        error_code: None,
        warning: None,
        import_report: None,
        repair: None,
        lost_projections: None,
        ms: 1.0,
        state: Change::Import(ImportChange {
            bodies: Arc::from(Vec::new()),
            threads: Arc::from(Vec::new()),
            blocked: Arc::from(vec![format!("b{n}")]),
        }),
        unchecked: None,
        results: None,
    };
    let mut c = EvalCache::default();
    c.changes.budget = 1;
    c.pin_import(7, 70, import(0), 1 << 30);
    for k in 0..100u64 {
        c.changes.put(1000 + k, import(k as usize), 1 << 20, 0.0);
    }
    assert!(c.change(70).is_some(), "the pinned import survives a full change budget");
    assert_eq!(c.pinned_imports(), (1, 1 << 30));
    c.pin_import(7, 71, import(1), 10);
    assert_eq!(c.pinned_imports(), (1, 10), "one entry per import feature");
    assert!(c.change(71).is_some());
    c.unpin_imports_except(&std::collections::HashSet::from([7]));
    assert_eq!(c.pinned_imports().0, 1, "a live feature keeps its import");
    c.unpin_imports_except(&std::collections::HashSet::new());
    assert_eq!(c.pinned_imports().0, 0, "a deleted feature's import is let go");
}

/// What an evaluation ahead keeps for the run after it is bounded by bytes as well as by count:
/// the first result is always kept, then nothing past the byte budget.
#[test]
fn kept_results_are_bounded_by_bytes() {
    use super::CachedEval;
    let e = CachedEval {
        error: None,
        error_code: None,
        warning: None,
        import_report: None,
        repair: None,
        lost_projections: None,
        ms: 1.0,
        state: Arc::new(ModelState::default()),
        unchecked: None,
        results: None,
    };
    let kept = KeptResults::default();
    kept.put(1, &e, super::kept_bytes() + 1);
    assert_eq!(kept.len(), 1, "the first result is always kept");
    kept.put(2, &e, 1);
    assert_eq!(kept.len(), 1, "nothing past the byte budget");
    kept.put(1, &e, 5);
    assert_eq!((kept.len(), kept.bytes()), (1, 5), "a result kept again is charged anew");
    kept.put(2, &e, 1);
    assert_eq!((kept.len(), kept.bytes()), (2, 6));
}

/// The stores a batch's rebuilds keep their results in (`KeptResults::rebuilt`, one per
/// `timeline.compute_all`) are charged against the one byte budget of the store they were rebuilt
/// from: however many rebuilds, what they keep together stays within it. A result kept again is
/// charged only what it grew by, and a store dropped gives its bytes back.
#[test]
fn rebuilt_kept_results_share_one_byte_budget() {
    use super::CachedEval;
    let e = CachedEval {
        error: None,
        error_code: None,
        warning: None,
        import_report: None,
        repair: None,
        lost_projections: None,
        ms: 1.0,
        state: Arc::new(ModelState::default()),
        unchecked: None,
        results: None,
    };
    let parent = KeptResults::with_budget(10);
    let child = parent.rebuilt();
    assert!(Arc::ptr_eq(&child, &parent.rebuilt()), "one store per rebuild");
    let grandchild = child.rebuilt();
    parent.put(1, &e, 4);
    child.put(2, &e, 4);
    grandchild.put(3, &e, 4);
    assert_eq!((grandchild.len(), grandchild.held_bytes()), (0, 8), "past the shared budget, nothing more is kept");
    grandchild.put(4, &e, 2);
    assert_eq!((grandchild.len(), parent.held_bytes()), (1, 10), "what still fits is kept");
    child.put(2, &e, 5);
    assert_eq!((child.bytes(), child.held_bytes()), (4, 10), "kept again holding more than is left: the earlier one stays");
    child.put(2, &e, 1);
    assert_eq!((child.bytes(), child.held_bytes()), (1, 7), "kept again holding less: charged anew");
    assert_eq!(parent.bytes() + child.bytes() + grandchild.bytes(), parent.held_bytes());
    drop(parent);
    assert_eq!(child.held_bytes(), 3, "a store dropped gives back what it held");
}

/// A rename forgets the kept results that quote the old name, and gives the bytes they held back
/// to the budget the store shares with the stores rebuilt from it: a rename does not leave the
/// rest of the batch less room to keep its results in.
#[test]
fn a_rename_gives_the_bytes_it_forgets_back_to_the_shared_budget() {
    use super::CachedEval;
    let result = |warning: Option<&str>| CachedEval {
        error: None,
        error_code: None,
        warning: warning.map(str::to_string),
        import_report: None,
        repair: None,
        lost_projections: None,
        ms: 1.0,
        state: Arc::new(ModelState::default()),
        unchecked: None,
        results: None,
    };
    let parent = KeptResults::with_budget(100);
    let child = parent.rebuilt();
    parent.put(1, &result(Some("`Pad` suppressed and not copied")), 30);
    parent.put(2, &result(None), 20);
    child.put(3, &result(None), 10);
    assert_eq!(parent.held_bytes(), 60);
    parent.forget_renamed(7, "Pad");
    assert_eq!((parent.len(), parent.bytes()), (1, 20), "the result quoting the old name is forgotten");
    assert_eq!(child.held_bytes(), 30, "its bytes go back to the shared budget");
    child.put(4, &result(None), 70);
    assert_eq!((child.len(), child.held_bytes()), (2, 100), "and a rebuilt store can keep them again");
    assert_eq!(parent.bytes() + child.bytes(), parent.held_bytes());
}

/// Imported parts that together hold more than the byte budget of cached changes are not parsed
/// again when an earlier feature is edited: each import's result is held for its feature (the
/// design this was found on held 451 MB of imported parts, and every edit before them replayed
/// half of them from their STEP text). Without the hold, the same budget drops them.
#[test]
fn an_edit_before_large_imports_does_not_read_them_again() {
    let mut doc = Document::new("imports past the change budget");
    doc.set_param("h", "6 mm", None, None).unwrap();
    let plate = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(0.0, -40.0, 0.0)),
                length: "20".into(),
                width: "20".into(),
                height: "h".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("Plate"),
        )
        .unwrap();
    doc.feature_mut(plate).unwrap().body_names = vec!["Plate".into()];
    let mut parts = Vec::new();
    for (i, part) in ["PartA", "PartB", "PartC"].into_iter().enumerate() {
        parts.push(add_imported_part(&mut doc, part, &format!("Block{i}"), 20.0 * i as f64, 10.0).0);
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    assert_eq!(model.cache.lock().unwrap().pinned_imports().0, 3);
    // As if the imports held more than the budgets: every other change and state gives way.
    let shrink = |m: &Model| {
        let mut c = m.cache.lock().unwrap();
        c.changes.budget = 1;
        c.set_budget(1);
        c.forget_states();
    };
    shrink(&model);
    for h in ["7 mm", "8 mm", "9 mm"] {
        doc.set_param("h", h, None, None).unwrap();
        shrink(&model);
        let work = counted(|| model.evaluate(&doc));
        assert!(model.results.iter().all(|r| r.error.is_none()));
        assert_eq!((model.last_recomputed, model.last_restored), (1, 3), "only the plate is built again ({h}): {work:?}");
        assert_eq!(work.imports_read, 0, "{work:?}");
        let mut fresh = Model::new();
        fresh.evaluate(&doc);
        assert_eq!(import_snapshot(&model), import_snapshot(&fresh), "the held imports replay as a fresh evaluation builds them");
    }
    // Results the budget dropped are built again, and held again.
    model.cache.lock().unwrap().unpin_imports_except(&std::collections::HashSet::new());
    model.cache.lock().unwrap().changes = super::Store::new(1);
    doc.set_param("h", "10 mm", None, None).unwrap();
    shrink(&model);
    model.evaluate(&doc);
    assert!(model.last_recomputed >= 2, "the evaluation pins them again: {}", model.last_recomputed);
    // A deleted import's result is let go at the next evaluation.
    doc.remove_component_tree(*parts.last().unwrap()).unwrap();
    model.evaluate(&doc);
    assert_eq!(model.cache.lock().unwrap().pinned_imports().0, 2);
}

/// Inserting a part reads its own file and no other (#26726). An insert files the new bodies
/// under their component (`body_components`), which every feature reads, so the parts inserted
/// before are evaluated in a new context. Their imports are held for their features and reused
/// there; the work done in parallel ahead of the timeline looked only among the other cached
/// changes, read every earlier part's file again, and each insert took longer than the one
/// before. A part whose component has a feature after its import is evaluated ahead as a chain
/// of its own: there only the new part, which nothing holds yet, reads its file.
#[test]
fn inserting_a_part_reads_only_its_own_file() {
    for with_feature in [false, true] {
        let mut doc = Document::new("inserted parts");
        let mut model = Model::new();
        for i in 0..6 {
            let x = 20.0 * i as f64;
            let body = format!("Block{i}");
            let (comp, _) = add_imported_part(&mut doc, &format!("Part{i}"), &body, x, 10.0);
            doc.body_components.insert(body, comp);
            if with_feature {
                let corner = point_expr(Vec3::new(x, 30.0, 0.0));
                let kind = FeatureKind::Box {
                    corner,
                    length: "5".into(),
                    width: "5".into(),
                    height: "5".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                };
                let id = doc.add_feature(kind, None).unwrap();
                let f = doc.feature_mut(id).unwrap();
                f.component = comp;
                f.body_names = vec![format!("Peg{i}")];
                doc.body_components.insert(format!("Peg{i}"), comp);
            }
            let (_, work) = measure(|| model.evaluate(&doc));
            assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
            assert_eq!(model.state().bodies.len(), (i + 1) * (1 + usize::from(with_feature)));
            assert_eq!(model.cache.lock().unwrap().pinned_imports().0, i + 1);
            // Two parts with a feature each are the fewest evaluated ahead as chains; with one core
            // (or on wasm) nothing is evaluated ahead and the timeline reads the new file itself.
            let ahead = usize::from(with_feature && i > 0 && super::parallel::available_cores() > 1);
            assert_eq!((work.imports_read, work.imports_prefetched), (1, ahead), "insert {i} (feature {with_feature}): {work:?}");
        }
        let mut fresh = Model::new();
        fresh.evaluate(&doc);
        assert_eq!(import_snapshot(&model), import_snapshot(&fresh), "feature {with_feature}");
    }
}

/// Appending a sketch on a face and projecting one edge of another body must not scan every
/// historical state for the solids it holds or move every unrelated placed component into the sketch's
/// frame (#24011).
#[test]
fn sketch_on_face_and_edge_projection_do_not_scan_prior_states_or_move_unrelated_bodies() {
    use solidcraft_sketch::{LinkKind, LinkSource};

    let mut doc = Document::new("sketch and project cost");
    // Place Base in its own component at a non-identity transform so selective framing must
    // actually move Base into the sketch's frame to project its edge at the right coordinates.
    let base_comp = doc.add_component(Some("BaseComp"), 0).unwrap();
    let base_occ = doc.occurrences.iter_mut().find(|o| o.component == base_comp).unwrap();
    base_occ.transform = rigid(Vec3::new(10.0, 20.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    let base = doc
        .add_feature(
            serde_json::from_value(serde_json::json!({
                "type": "box", "corner": [0, 0, 0], "length": "40", "width": "20", "height": "10"
            }))
            .unwrap(),
            Some("Base"),
        )
        .unwrap();
    doc.feature_mut(base).unwrap().component = base_comp;
    doc.feature_mut(base).unwrap().body_names = vec!["Base".into()];

    let motor_comp = doc.add_component(Some("Motor"), 0).unwrap();
    let motor_occ = doc.occurrences.iter_mut().find(|o| o.component == motor_comp).unwrap();
    motor_occ.transform = rigid(Vec3::new(100.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    let motor_path = vec![motor_occ.id];
    let motor = doc
        .add_feature(
            serde_json::from_value(serde_json::json!({
                "type": "box", "corner": [0, 0, 0], "length": "10", "width": "10", "height": "10"
            }))
            .unwrap(),
            Some("Motor"),
        )
        .unwrap();
    doc.feature_mut(motor).unwrap().component = motor_comp;
    doc.feature_mut(motor).unwrap().body_names = vec!["Motor".into()];

    // 10 unrelated placed components, each with a non-identity transform.
    for i in 0..10 {
        let comp = doc.add_component(Some(&format!("Extra {i}")), 0).unwrap();
        let occ = doc.occurrences.iter_mut().find(|o| o.component == comp).unwrap();
        occ.transform = rigid(Vec3::new(0.0, 40.0 * (i as f64 + 1.0), 0.0), Vec3::ZERO, Vec3::Z, 0.1 * (i as f64 + 1.0));
        let b = doc
            .add_feature(
                serde_json::from_value(serde_json::json!({
                    "type": "box", "corner": [0, 0, 0], "length": "8", "width": "8", "height": "8"
                }))
                .unwrap(),
                Some(&format!("ExtraBox{i}")),
            )
            .unwrap();
        doc.feature_mut(b).unwrap().component = comp;
        doc.feature_mut(b).unwrap().body_names = vec![format!("ExtraBody{i}")];
    }

    let mut model = Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let raw = state.body("Motor").unwrap();
    let index = raw.body.face_sources().unwrap().iter().position(|s| matches!(s, Some(kernel::FaceSource::Box { axis: 2, high: true, .. }))).unwrap();
    let world = world_state(&doc, &state).unwrap();
    let picked = world.body("Motor").unwrap().body.face_plane(index).unwrap();
    let anchor = doc.capture_face_anchor(raw, index, &picked, &motor_path, 0, &[]).unwrap();

    // 1. Append a sketch on Motor's top face with its auto-projected face link.
    let face_src = LinkSource::Face { body: raw.name.clone(), at: Vec3::new(105.0, 5.0, 10.0) };
    let face_res = crate::project::resolve(&doc, &BTreeMap::new(), &world, &picked, LinkKind::Project, &face_src).unwrap();
    let mut sketch = Sketch::new();
    let link_id = sketch.add_link(LinkKind::Project, face_src, &face_res.geom).unwrap();
    if let Some(l) = sketch.links.iter_mut().find(|l| l.id == link_id) {
        l.face_name = Some(anchor.target.name.clone());
        l.auto_face = true;
    }
    let plane = PlaneRef::Face { plane: picked, at: Vec3::new(105.0, 5.0, 10.0), name: None, anchor: Some(Box::new(anchor)), centred: false };
    let sk_id = doc.add_feature(FeatureKind::Sketch { plane, sketch }, Some("OnMotor")).unwrap();
    doc.feature_mut(sk_id).unwrap().component = 0;

    let first = counted(|| model.evaluate(&doc));
    assert!(model.result(sk_id).unwrap().error.is_none(), "{:?}", model.result(sk_id).unwrap().error);
    assert_eq!(first.held_states_read, 0, "appending a sketch must not scan every historical state: {first:?}");
    assert!(first.moved <= 1, "sketch on a face must move only its anchored body: {first:?}");

    // 2. Project an edge of Base (at a non-identity placement in another component): must move
    // Base into the sketch's frame without moving the 10 unrelated placed components.
    // Perturb the seeded endpoints before evaluating so the assertion proves `eval_sketch`
    // actively refreshed the edge from Base's placed frame rather than keeping stale geometry.
    let edge_src = LinkSource::Edge { body: "Base".into(), at: Vec3::new(30.0, 20.0, 10.0) };
    let edge_res = crate::project::resolve(&doc, &BTreeMap::new(), &world, &picked, LinkKind::Project, &edge_src).unwrap();
    let edge_link = doc.sketch_mut(sk_id).unwrap().add_link(LinkKind::Project, edge_src, &edge_res.geom).unwrap();
    let sk_mut = doc.sketch_mut(sk_id).unwrap();
    for idx in sk_mut.link_points(&edge_link) {
        if let Some(pt) = sk_mut.points.get_mut(idx) {
            pt.pos = Vec2::new(-999.0, -999.0);
        }
    }

    let second = counted(|| model.evaluate(&doc));
    let res = model.result(sk_id).unwrap();
    assert!(res.error.is_none(), "{:?}", res.error);
    assert!(res.warning.is_none(), "projected edge must refresh without warning: {:?}", res.warning);
    assert!(res.lost_projections.is_none(), "projected edge must not be lost: {:?}", res.lost_projections);
    assert_eq!(second.held_states_read, 0, "projecting an edge must not scan every historical state: {second:?}");
    assert!(second.moved <= 2, "projecting an edge of Base must not move the 10 unrelated placed components: {second:?}");
    // Verify the projected edge lands at Base's placed world coordinates (x in [10, 50], y = 20),
    // not Base's unplaced local coordinates (x in [0, 40], y = 0) or the perturbed seed (-999, -999).
    let solved = model.state();
    let sk = solved.sketch(sk_id).unwrap();
    assert!(sk.sketch.links.iter().all(|l| !l.lost), "projected links must not be marked lost: {:?}", sk.sketch.links);
    let pts: Vec<Vec3> =
        sk.sketch.link_points(&edge_link).into_iter().filter_map(|idx| sk.sketch.points.get(idx)).map(|pt| sk.plane.to_world(pt.pos)).collect();
    assert_eq!(pts.len(), 2, "projected edge must produce 2 endpoints: {pts:?}");
    for p in &pts {
        assert!((p.y - 20.0).abs() < 1e-6, "projected edge must use Base's placed y=20, got {p:?}");
        assert!((p.x - 10.0).abs() < 1e-6 || (p.x - 50.0).abs() < 1e-6, "projected edge must use Base's placed x in {{10, 50}}, got {p:?}");
    }
}

/// Multi-body cuts, joins, cavity/join-apart notices, duplicate-name first-match lookups, and the
/// `Rigor::Fast` certified-retry path produce identical `ModelState`, warnings, and errors without
/// quadratic `ModelState::body` scans.
#[test]
fn eval_cut_join_and_certified_retry_stay_identical_without_quadratic_body_scans() {
    let mut doc = Document::new("cut join notices and parity");
    for k in 0..12 {
        block(&mut doc, &format!("Block{k}"), Vec3::new(20.0 * k as f64, 0.0, 0.0), [10.0, 10.0, 10.0]);
    }
    let through_cut = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(4.0, 4.0, -1.0)),
                length: "2".into(),
                width: "2".into(),
                height: "12".into(),
                operation: Operation::Cut,
                centred: false,
                turn: None,
            },
            Some("ThroughCut"),
        )
        .unwrap();
    let cavity_cut = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(24.0, 4.0, 4.0)),
                length: "2".into(),
                width: "2".into(),
                height: "2".into(),
                operation: Operation::Cut,
                centred: false,
                turn: None,
            },
            Some("CavityCut"),
        )
        .unwrap();
    let touch_join = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(40.0, 0.0, 8.0)),
                length: "4".into(),
                width: "4".into(),
                height: "4".into(),
                operation: Operation::Join,
                centred: false,
                turn: None,
            },
            Some("TouchJoin"),
        )
        .unwrap();
    let apart_join = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(0.0, 50.0, 0.0)),
                length: "2".into(),
                width: "2".into(),
                height: "2".into(),
                operation: Operation::Join,
                centred: false,
                turn: None,
            },
            Some("ApartJoin"),
        )
        .unwrap();

    let mut model = Model::new();
    model.evaluate(&doc);
    let cold = cold_model(&doc);
    assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold));
    let notes = |m: &Model| m.results.iter().map(|r| (r.id, r.error.clone(), r.warning.clone())).collect::<Vec<_>>();
    assert_eq!(notes(&model), notes(&cold));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    assert!(model.result(through_cut).unwrap().warning.is_none());
    let cavity_warning = model.result(cavity_cut).unwrap().warning.as_deref().unwrap_or_default();
    assert!(cavity_warning.contains("closed cavity inside `Block1`"), "{cavity_warning}");
    assert!(model.result(touch_join).unwrap().warning.is_none());
    let apart_warning = model.result(apart_join).unwrap().warning.as_deref().unwrap_or_default();
    assert!(apart_warning.contains("doesn't touch `Block0`") && apart_warning.contains("2 separate pieces"), "{apart_warning}");

    // Duplicate-name states keep first-match semantics (`ModelState::body`) with zero linear scans.
    let state = model.state();
    let solid_plain = state.body("Block3").unwrap().body.clone();
    let solid_cavity = state.body("Block1").unwrap().body.clone();
    let solid_two_lumps = state.body("Block0").unwrap().body.clone();
    let cut_feature = doc.feature(cavity_cut).unwrap();
    let mut before = ModelState::default();
    before.bodies.push(ModelBody::new("Dup".into(), solid_plain.clone(), 1));

    let mut after_first_plain = ModelState::default();
    after_first_plain.bodies.push(ModelBody::new("Dup".into(), solid_plain.clone(), 1));
    after_first_plain.bodies.push(ModelBody::new("Dup".into(), solid_two_lumps.clone(), 2));
    let mut after_first_plain_cavity = ModelState::default();
    after_first_plain_cavity.bodies.push(ModelBody::new("Dup".into(), solid_plain.clone(), 1));
    after_first_plain_cavity.bodies.push(ModelBody::new("Dup".into(), solid_cavity.clone(), 2));

    let mut after_first_two = ModelState::default();
    after_first_two.bodies.push(ModelBody::new("Dup".into(), solid_two_lumps, 1));
    after_first_two.bodies.push(ModelBody::new("Dup".into(), solid_plain.clone(), 2));
    let mut after_first_cavity = ModelState::default();
    after_first_cavity.bodies.push(ModelBody::new("Dup".into(), solid_cavity, 1));
    after_first_cavity.bodies.push(ModelBody::new("Dup".into(), solid_plain, 2));

    let mut warn_plain = None;
    let mut warn_cavity = None;
    let work = counted(|| {
        assert!(join_pieces_added(&before, &after_first_plain).is_empty());
        assert_eq!(join_pieces_added(&before, &after_first_two), vec![("Dup".to_string(), 2)]);
        super::note_cut_cavity(&doc, &before, &after_first_plain_cavity, cut_feature, &mut warn_plain);
        super::note_cut_cavity(&doc, &before, &after_first_cavity, cut_feature, &mut warn_cavity);
    });
    assert_eq!(work.body_searches, 0, "indexed notice helpers must not linearly scan bodies: {work:?}");
    assert!(warn_plain.is_none(), "first match has no cavity: {warn_plain:?}");
    assert!(warn_cavity.as_deref().is_some_and(|w| w.contains("closed cavity inside `Dup`")), "{warn_cavity:?}");

    // Appending cuts and joins must not scale `body_searches` with the existing body count.
    let tail_searches = |blocks: usize| {
        let mut d = Document::new("cut join scaling");
        for k in 0..blocks {
            d.add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::new(20.0 * k as f64, 0.0, 0.0)),
                    length: "10".into(),
                    width: "10".into(),
                    height: "10".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        }
        let mut m = Model::new();
        m.evaluate(&d);
        d.add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(4.0, 4.0, -1.0)),
                length: "2".into(),
                width: "2".into(),
                height: "12".into(),
                operation: Operation::Cut,
                centred: false,
                turn: None,
            },
            Some("Cut"),
        )
        .unwrap();
        d.add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(20.0, 0.0, 8.0)),
                length: "4".into(),
                width: "4".into(),
                height: "4".into(),
                operation: Operation::Join,
                centred: false,
                turn: None,
            },
            Some("Join"),
        )
        .unwrap();
        let work = counted(|| m.evaluate(&d));
        assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().find(|r| r.error.is_some()));
        work.body_searches
    };
    let (few, many) = (tail_searches(6), tail_searches(24));
    assert_eq!(few, many, "cut/join body_searches must stay O(1) in body count: few={few}, many={many}");

    // Certified-retry path (`certify_geometry = false`) matches `certify_geometry = true` on both
    // successful bodies and refused features.
    kernel::rigor::following_designs(|| {
        let build = |certify: bool| {
            let mut d = Document::new("retry parity");
            d.certify_geometry = certify;
            block(&mut d, "Part", Vec3::new(-30.0, -20.0, 0.0), [60.0, 40.0, 25.0]);
            d.add_feature(
                FeatureKind::Sphere { center: point_expr(Vec3::new(0.0, 0.0, 12.5)), radius: "35.75".into(), operation: Operation::Intersect },
                Some("Trim"),
            )
            .unwrap();
            let top = [Vec3::new(30.0, -10.0, 25.0), Vec3::new(-30.0, 10.0, 25.0), Vec3::new(-15.0, -20.0, 25.0), Vec3::new(15.0, 20.0, 25.0)];
            d.add_feature(
                FeatureKind::Fillet {
                    faces: Vec::new(),
                    edges: top.into_iter().map(Position).collect(),
                    radius: "5".into(),
                    body: None,
                    style: Default::default(),
                    fit: Default::default(),
                    corner: Default::default(),
                    setbacks: Vec::new(),
                    turn: Default::default(),
                    tangent_chain: true,
                    edge_radii: Vec::new(),
                    overflow: crate::FilletOverflow::RollPast,
                },
                Some("TooLargeFillet"),
            )
            .unwrap();
            let mut m = Model::new();
            m.evaluate(&d);
            m
        };
        let fast = build(false);
        let certified = build(true);
        assert_eq!(full_eval_snapshot(&fast), full_eval_snapshot(&certified));
        assert_eq!(notes(&fast), notes(&certified));
        assert!(fast.results.last().unwrap().error.is_some());
    });
}

#[test]
fn cached_feature_replay_clones_carried_bodies_once() {
    use super::{Change, Changed, ImportChange, ModelChange, Relative};

    const CARRIED: usize = 8;
    let solid = kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let mut base = ModelState::default();
    for k in 0..CARRIED {
        base.bodies.push(ModelBody::new(format!("Body{}", k + 1), solid.clone(), k as u64 + 1));
    }
    base.body_counter = CARRIED;

    let made = ModelBody::new("Made1".into(), solid.clone(), 100);
    let kept: Vec<Changed> = (0..CARRIED).map(Changed::Kept).chain(std::iter::once(Changed::Made(Box::new(made.clone())))).collect();
    let model_change = Change::Model(Box::new(ModelChange {
        bodies: Arc::from(kept),
        sketch: None,
        body_counter: CARRIED + 1,
        blend: None,
        fitted: None,
        tapered: None,
        kept_separate: None,
        split_off: None,
        slow_cut: None,
        grown: None,
        tab_slot: None,
        living_hinge: None,
        mating: None,
        plane_trim_pieces: None,
        pattern_left_out: None,
        moved: None,
        pattern_body_layout: None,
        member_ends: None,
        named_faces: None,
        added_threads: Arc::from([]),
        modelled_threads: None,
        clear_of: Arc::from([]),
        clear_read_indices: Arc::from([]),
        relative: Some(Arc::new(Relative { read: Vec::new(), made: vec![made], counter: CARRIED + 1 })),
    }));

    let (next_model, c_model) = body_clones(|| base.with_change(&model_change, 100).unwrap());
    assert_eq!(next_model.bodies.len(), CARRIED + 1);
    assert_eq!(next_model.body_counter, CARRIED + 1);
    assert_eq!(c_model, CARRIED + 1, "with_change(Change::Model) should clone each carried body once (got {c_model} for {CARRIED} carried + 1 made)",);

    let (next_rel, c_rel) = body_clones(|| base.with_relative(&model_change, 100).unwrap());
    assert_eq!(next_rel.bodies.len(), CARRIED + 1);
    assert_eq!(next_rel.body_counter, CARRIED + 1);
    assert_eq!(c_rel, CARRIED + 1, "with_relative should clone each carried body once (got {c_rel} for {CARRIED} carried + 1 made)",);

    let imp_bodies = vec![ModelBody::new("ImportedA".into(), solid.clone(), 200), ModelBody::new("ImportedB".into(), solid, 200)];
    let import_change = Change::Import(ImportChange { bodies: Arc::from(imp_bodies), threads: Arc::from([]), blocked: Arc::from([]) });
    let (next_imp, c_imp) = body_clones(|| base.with_change(&import_change, 200).unwrap());
    assert_eq!(next_imp.bodies.len(), CARRIED + 2);
    assert_eq!(
        c_imp,
        CARRIED + 2,
        "with_change(Change::Import) should clone each carried body once (got {c_imp} for {CARRIED} carried + 2 imported)",
    );
}

/// Stress benchmark for A+B measurement of multi-body cut/join evaluation and notice-helper
/// scaling: builds a 240-body timeline + 40 cuts + 40 joins, plus a 400-body direct helper
/// micro-benchmark, printing exact wall-clock ms and `body_searches` / `held_states_read`.
#[test]
#[ignore]
fn bench_multibody_cut_join_eval_scaling() {
    const BLOCKS: usize = 240;
    const CUTS: usize = 40;
    const JOINS: usize = 40;

    let mut base_doc = Document::new("multibody cut join bench");
    for k in 0..BLOCKS {
        block(&mut base_doc, &format!("B{k}"), Vec3::new(20.0 * k as f64, 0.0, 0.0), [10.0, 10.0, 10.0]);
    }
    let mut full_doc = base_doc.clone();
    let mut first_cut_id = None;
    for k in 0..CUTS {
        let id = full_doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::new(20.0 * k as f64 + 4.0, 4.0, -1.0)),
                    length: "2".into(),
                    width: "2".into(),
                    height: "12".into(),
                    operation: Operation::Cut,
                    centred: false,
                    turn: None,
                },
                Some(&format!("Cut{k}")),
            )
            .unwrap();
        if first_cut_id.is_none() {
            first_cut_id = Some(id);
        }
    }
    for k in 0..JOINS {
        let target_k = CUTS + k;
        full_doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::new(20.0 * target_k as f64, 0.0, 8.0)),
                    length: "4".into(),
                    width: "4".into(),
                    height: "4".into(),
                    operation: Operation::Join,
                    centred: false,
                    turn: None,
                },
                Some(&format!("Join{k}")),
            )
            .unwrap();
    }

    // 1. Incremental tail: pre-evaluate the 240 base blocks, then evaluate the 40 cuts + 40 joins.
    let mut inc = Model::new();
    inc.evaluate(&base_doc);
    let t_inc = std::time::Instant::now();
    let inc_counts = counted(|| inc.evaluate(&full_doc));
    let inc_ms = t_inc.elapsed().as_secs_f64() * 1000.0;
    assert!(inc.results.iter().all(|r| r.error.is_none()), "{:?}", inc.results.iter().find(|r| r.error.is_some()));

    // 2. Cold full evaluation (240 blocks + 40 cuts + 40 joins).
    let mut cold = Model::new();
    cold.no_cache = true;
    let t_cold = std::time::Instant::now();
    let cold_counts = counted(|| cold.evaluate(&full_doc));
    let cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0;
    assert!(cold.results.iter().all(|r| r.error.is_none()), "{:?}", cold.results.iter().find(|r| r.error.is_some()));
    assert_eq!(inc.state().bodies.len(), BLOCKS);
    assert_eq!(cold.state().bodies.len(), BLOCKS);

    // 3. Direct notice-helper micro-benchmark on 400-body states (200 iterations each).
    let solid = kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let mut before = ModelState::default();
    let mut after = ModelState::default();
    for k in 0..400 {
        let name = format!("Body{k}");
        before.bodies.push(ModelBody::new(name.clone(), solid.clone(), k as u64 + 1));
        after.bodies.push(ModelBody::new(name, solid.clone(), k as u64 + 1));
    }
    let cut_feature = full_doc.feature(first_cut_id.unwrap()).unwrap();
    let t_helpers = std::time::Instant::now();
    let helper_counts = counted(|| {
        for _ in 0..200 {
            let mut warn = None;
            super::note_cut_cavity(&full_doc, &before, &after, cut_feature, &mut warn);
            assert!(warn.is_none());
            assert!(join_pieces_added(&before, &after).is_empty());
        }
    });
    let helpers_ms = t_helpers.elapsed().as_secs_f64() * 1000.0;

    println!(
        "bench_multibody_cut_join_eval_scaling ({BLOCKS} blocks + {CUTS} cuts + {JOINS} joins): \
         inc={inc_ms:.2} ms (body_searches={}, held_states_read={}, cut={}, join_unions={}, contact_tests={}), \
         cold={cold_ms:.2} ms (body_searches={}, held_states_read={}), \
         helpers_400x200={helpers_ms:.2} ms (body_searches={})",
        inc_counts.body_searches,
        inc_counts.held_states_read,
        inc_counts.cut,
        inc_counts.join_unions,
        inc_counts.contact_tests,
        cold_counts.body_searches,
        cold_counts.held_states_read,
        helper_counts.body_searches,
    );
}

/// RAII guard for [`super::JOINED_TOOLS_LIMIT`] so panics in a test never leak a custom limit to
/// other tests on the same thread.
struct JoinedToolsLimitGuard(usize);

impl JoinedToolsLimitGuard {
    fn set(limit: usize) -> Self {
        let prev = super::JOINED_TOOLS_LIMIT.with(|l| {
            let old = l.get();
            l.set(limit);
            old
        });
        Self(prev)
    }
}

impl Drop for JoinedToolsLimitGuard {
    fn drop(&mut self) {
        super::JOINED_TOOLS_LIMIT.with(|l| l.set(self.0));
    }
}

/// Evaluate a plate + seed hole, then append `pattern` and measure the pattern evaluation's work,
/// body volume, face count, and sorted persistent face names under `limit`.
fn run_hole_pattern_case(
    base: serde_json::Value,
    hole_spec: serde_json::Value,
    pattern_spec: serde_json::Value,
    limit: usize,
) -> (f64, usize, Vec<String>, Counts) {
    let _guard = JoinedToolsLimitGuard::set(limit);
    let mut doc = Document::new("cbore-pattern");
    doc.add_feature(serde_json::from_value(base).unwrap(), Some("Plate")).unwrap();
    let hole = doc.add_feature(serde_json::from_value(hole_spec).unwrap(), Some("Hole")).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
    let mut pat = pattern_spec;
    if let Some(obj) = pat.as_object_mut() {
        obj.insert("features".into(), serde_json::json!([hole]));
    }
    doc.add_feature(serde_json::from_value(pat).unwrap(), Some("Pattern")).unwrap();
    let work = counted(|| model.evaluate(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
    let st = model.state();
    assert_eq!(st.bodies.len(), 1);
    let body = &st.bodies[0];
    let mut names = crate::naming::face_names(body).to_vec();
    names.sort();
    (disc_volume(&model), body.body.face_count(), names, work)
}

/// Rectangular patterns of counterbored and countersunk holes batch disjoint copies per tool slot
/// (all counterbores/countersinks, then all bores) and match unbatched sequential subtraction in
/// volume, face count, and persistent face names (#19378).
#[test]
fn rectangular_counterbore_and_countersink_hole_patterns_batch_per_slot() {
    let plate = serde_json::json!({"type": "box", "corner": [0, 0, 0], "length": "100", "width": "100", "height": "10"});
    let rect_4x4 = serde_json::json!({
        "type": "pattern",
        "pattern": {
            "type": "rectangular",
            "dir1": [1, 0, 0], "count1": "4", "spacing1": "20",
            "dir2": [0, 1, 0], "count2": "4", "spacing2": "20"
        }
    });
    // Counterbore: bore d=4 (r=2), cbore d=8 (r=4) x depth 3 through 10 mm plate (16 holes total).
    let cb_hole = serde_json::json!({
        "type": "hole", "position": [15, 15, 10], "direction": [0, 0, -1], "diameter": "4",
        "hole": {"type": "counterbore", "cb_diameter": "8", "cb_depth": "3"}
    });
    let (v_batch, f_batch, n_batch, w_batch) = run_hole_pattern_case(plate.clone(), cb_hole.clone(), rect_4x4.clone(), super::MAX_JOINED_TOOLS);
    let (v_seq, f_seq, n_seq, _) = run_hole_pattern_case(plate.clone(), cb_hole, rect_4x4.clone(), 1);
    assert_eq!((w_batch.cut, w_batch.cut_tools, w_batch.apart_unions, w_batch.miss_intersects), (1, 2, 0, 0), "{w_batch:?}");
    assert_eq!(w_batch.hole_tools, 1, "pattern reuses one counterbore template: {w_batch:?}");
    let one_cb = std::f64::consts::PI * (2.0 * 2.0 * 10.0 + (4.0 * 4.0 - 2.0 * 2.0) * 3.0);
    let expected_cb = 100_000.0 - 16.0 * one_cb;
    assert!((v_batch - expected_cb).abs() < 1e-4 * one_cb, "{v_batch} vs {expected_cb}");
    assert!((v_batch - v_seq).abs() < 1e-6 * expected_cb, "{v_batch} vs {v_seq}");
    assert_eq!(f_batch, f_seq);
    assert_eq!(n_batch, n_seq);

    // Countersink: bore d=4 (r=2), csink d=8 (r=4) at 90 deg through 10 mm plate (16 holes total).
    let cs_hole = serde_json::json!({
        "type": "hole", "position": [15, 15, 10], "direction": [0, 0, -1], "diameter": "4",
        "hole": {"type": "countersink", "cs_diameter": "8", "cs_angle": "90 deg"}
    });
    let (v_batch, f_batch, n_batch, w_batch) = run_hole_pattern_case(plate.clone(), cs_hole.clone(), rect_4x4.clone(), super::MAX_JOINED_TOOLS);
    let (v_seq, f_seq, n_seq, _) = run_hole_pattern_case(plate, cs_hole, rect_4x4, 1);
    assert_eq!((w_batch.cut, w_batch.cut_tools, w_batch.apart_unions, w_batch.miss_intersects), (1, 2, 0, 0), "{w_batch:?}");
    assert_eq!(w_batch.hole_tools, 1, "pattern reuses one countersink template: {w_batch:?}");
    // Frustum from r=4 to r=2 over height h=2 adds PI*h/3*(4^2 + 4*2 + 2^2) - PI*2^2*2 to the bore.
    let frustum_extra = std::f64::consts::PI * 2.0 / 3.0 * (16.0 + 8.0 + 4.0) - std::f64::consts::PI * 4.0 * 2.0;
    let one_cs = std::f64::consts::PI * 4.0 * 10.0 + frustum_extra;
    let expected_cs = 100_000.0 - 16.0 * one_cs;
    assert!((v_batch - expected_cs).abs() < 1e-3 * one_cs, "{v_batch} vs {expected_cs}");
    assert!((v_batch - v_seq).abs() < 1e-6 * expected_cs, "{v_batch} vs {v_seq}");
    assert_eq!(f_batch, f_seq);
    assert_eq!(n_batch, n_seq);
}

/// Circular patterns of counterbored and countersunk holes (both wide bolt circles with disjoint
/// AABBs and tight bolt circles whose diagonal AABBs overlap) batch per tool slot and match
/// sequential subtraction identically (#19378).
#[test]
fn circular_counterbore_and_countersink_hole_patterns_batch_per_slot() {
    let disc = serde_json::json!({"type": "cylinder", "base": [0, 0, 0], "axis": [0, 0, 1], "radius": "50", "height": "10"});
    let circ_12 = serde_json::json!({
        "type": "pattern",
        "pattern": {"type": "circular", "origin": [0, 0, 0], "axis": [0, 0, 1], "count": "12", "angle": "360 deg"}
    });
    // Wide bolt circle (R = 35): counterbore AABBs are all mutually disjoint (0 apart_unions).
    let cb_wide = serde_json::json!({
        "type": "hole", "position": [35, 0, 10], "direction": [0, 0, -1], "diameter": "4",
        "hole": {"type": "counterbore", "cb_diameter": "8", "cb_depth": "3"}
    });
    let (v_batch, f_batch, n_batch, w_batch) = run_hole_pattern_case(disc.clone(), cb_wide.clone(), circ_12.clone(), super::MAX_JOINED_TOOLS);
    let (v_seq, f_seq, n_seq, _) = run_hole_pattern_case(disc.clone(), cb_wide, circ_12.clone(), 1);
    assert_eq!((w_batch.cut, w_batch.cut_tools, w_batch.apart_unions, w_batch.miss_intersects), (1, 2, 0, 0), "{w_batch:?}");
    let disc_v = std::f64::consts::PI * 2500.0 * 10.0;
    let one_cb = std::f64::consts::PI * (4.0 * 10.0 + 12.0 * 3.0);
    let expected = disc_v - 12.0 * one_cb;
    assert!((v_batch - expected).abs() < 1e-3 * one_cb, "{v_batch} vs {expected}");
    assert!((v_batch - v_seq).abs() < 1e-6 * expected, "{v_batch} vs {v_seq}");
    assert_eq!(f_batch, f_seq);
    assert_eq!(n_batch, n_seq);

    // Tight bolt circle (R = 20): chord 10.35 mm > cb_diameter 8 mm (disjoint cylinders), while
    // adjacent copies near 45° have overlapping AABBs (dx = dy = 7.32 < 8), exercising exact-shape
    // disjointness per slot.
    let cb_tight = serde_json::json!({
        "type": "hole", "position": [20, 0, 10], "direction": [0, 0, -1], "diameter": "3.5",
        "hole": {"type": "counterbore", "cb_diameter": "8", "cb_depth": "3"}
    });
    let (v_batch, f_batch, n_batch, w_batch) = run_hole_pattern_case(disc.clone(), cb_tight.clone(), circ_12.clone(), super::MAX_JOINED_TOOLS);
    let (v_seq, f_seq, n_seq, _) = run_hole_pattern_case(disc.clone(), cb_tight, circ_12.clone(), 1);
    assert_eq!((w_batch.cut, w_batch.cut_tools, w_batch.apart_unions, w_batch.miss_intersects), (1, 2, 1, 0), "{w_batch:?}");
    assert!((v_batch - v_seq).abs() < 1e-6 * v_seq, "{v_batch} vs {v_seq}");
    assert_eq!(f_batch, f_seq);
    assert_eq!(n_batch, n_seq);

    // Circular countersink pattern (R = 30).
    let cs_circ = serde_json::json!({
        "type": "hole", "position": [30, 0, 10], "direction": [0, 0, -1], "diameter": "4",
        "hole": {"type": "countersink", "cs_diameter": "8", "cs_angle": "90 deg"}
    });
    let (v_batch, f_batch, n_batch, w_batch) = run_hole_pattern_case(disc.clone(), cs_circ.clone(), circ_12.clone(), super::MAX_JOINED_TOOLS);
    let (v_seq, f_seq, n_seq, _) = run_hole_pattern_case(disc, cs_circ, circ_12, 1);
    assert_eq!((w_batch.cut, w_batch.cut_tools, w_batch.miss_intersects), (1, 2, 0), "{w_batch:?}");
    assert!((v_batch - v_seq).abs() < 1e-6 * v_seq, "{v_batch} vs {v_seq}");
    assert_eq!(f_batch, f_seq);
    assert_eq!(n_batch, n_seq);
}

/// When patterned counterbore copies actually intersect each other (rectangular or circular),
/// slot batching falls back to the original interleaved sequential order and matches `limit = 1`
/// identically (#19378).
#[test]
fn overlapping_counterbore_hole_pattern_falls_back_to_sequential() {
    // Rectangular: cb_diameter 10 mm on 8 mm pitch (counterbores overlap by 2 mm; bores d=4 are apart).
    let plate = serde_json::json!({"type": "box", "corner": [0, 0, 0], "length": "100", "width": "40", "height": "10"});
    let cb_rect = serde_json::json!({
        "type": "hole", "position": [20, 20, 10], "direction": [0, 0, -1], "diameter": "4",
        "hole": {"type": "counterbore", "cb_diameter": "10", "cb_depth": "3"}
    });
    let rect_overlap = serde_json::json!({
        "type": "pattern",
        "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": "4", "spacing1": "8"}
    });
    let (v_batch, f_batch, n_batch, w_batch) = run_hole_pattern_case(plate.clone(), cb_rect.clone(), rect_overlap.clone(), super::MAX_JOINED_TOOLS);
    let (v_seq, f_seq, n_seq, _) = run_hole_pattern_case(plate, cb_rect, rect_overlap, 1);
    assert_eq!(w_batch.cut_tools, 6, "3 overlapping copies fall back to 6 sequential tools: {w_batch:?}");
    assert!((v_batch - v_seq).abs() < 1e-6 * v_seq, "{v_batch} vs {v_seq}");
    assert_eq!(f_batch, f_seq);
    assert_eq!(n_batch, n_seq);

    // Circular: R = 12, 12 copies -> chord 6.21 mm < cb_diameter 8 mm (adjacent counterbores overlap).
    let disc = serde_json::json!({"type": "cylinder", "base": [0, 0, 0], "axis": [0, 0, 1], "radius": "30", "height": "10"});
    let cb_circ = serde_json::json!({
        "type": "hole", "position": [12, 0, 10], "direction": [0, 0, -1], "diameter": "4",
        "hole": {"type": "counterbore", "cb_diameter": "8", "cb_depth": "3"}
    });
    let circ_overlap = serde_json::json!({
        "type": "pattern",
        "pattern": {"type": "circular", "origin": [0, 0, 0], "axis": [0, 0, 1], "count": "12", "angle": "360 deg"}
    });
    let (v_batch, f_batch, n_batch, w_batch) = run_hole_pattern_case(disc.clone(), cb_circ.clone(), circ_overlap.clone(), super::MAX_JOINED_TOOLS);
    let (v_seq, f_seq, n_seq, _) = run_hole_pattern_case(disc, cb_circ, circ_overlap, 1);
    assert_eq!(w_batch.cut_tools, 22, "11 overlapping copies fall back to 22 sequential tools: {w_batch:?}");
    assert!((v_batch - v_seq).abs() < 1e-6 * v_seq, "{v_batch} vs {v_seq}");
    assert_eq!(f_batch, f_seq);
    assert_eq!(n_batch, n_seq);
}

/// A multi-point sketch counterbored hole also batches per tool slot (all counterbores, then all
/// bores) and matches sequential subtraction identically (#19378).
#[test]
fn multi_point_counterbore_hole_batches_per_slot() {
    let run = |limit: usize| {
        let _guard = JoinedToolsLimitGuard::set(limit);
        let mut doc = Document::new("multi-point-cbore");
        block(&mut doc, "Plate", Vec3::ZERO, [120.0, 40.0, 10.0]);
        let mut sk = Sketch::new();
        let ids: Vec<String> = (0..6)
            .map(|i| {
                let idx = sk.add_point(Vec2::new(15.0 + 18.0 * i as f64, 20.0), None).unwrap();
                sk.points[idx].id.clone()
            })
            .collect();
        let top = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "10 mm".into() };
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: top, sketch: sk }, Some("Points")).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let hole_kind: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "hole", "position": [0, 0, 0], "direction": [0, 0, -1], "diameter": "4",
            "hole": {"type": "counterbore", "cb_diameter": "8", "cb_depth": "3"},
            "points": {"sketch": sketch, "ids": ids},
        }))
        .unwrap();
        doc.add_feature(hole_kind, Some("Holes")).unwrap();
        let work = counted(|| model.evaluate(&doc));
        assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
        let state = model.state();
        let body = &state.bodies[0];
        let mut names = crate::naming::face_names(body).to_vec();
        names.sort();
        (disc_volume(&model), body.body.face_count(), names, work)
    };
    let (v_batch, f_batch, n_batch, w_batch) = run(super::MAX_JOINED_TOOLS);
    let (v_seq, f_seq, n_seq, _) = run(1);
    assert_eq!((w_batch.cut, w_batch.cut_tools, w_batch.apart_unions), (1, 2, 0), "{w_batch:?}");
    assert!((v_batch - v_seq).abs() < 1e-6 * v_seq, "{v_batch} vs {v_seq}");
    assert_eq!(f_batch, f_seq);
    assert_eq!(n_batch, n_seq);
}

/// A+B benchmark comparing sequential (`JOINED_TOOLS_LIMIT = 1`) vs per-slot batched counterbore
/// hole patterns on a 6x6 rectangular grid (35 copies = 70 tools) and a 24-copy circular pattern
/// (23 copies = 46 tools) (#19378).
#[test]
#[ignore = "benchmark"]
fn bench_counterbore_hole_patterns_rect_6x6_and_circular_24() {
    let plate = serde_json::json!({"type": "box", "corner": [0, 0, 0], "length": "160", "width": "160", "height": "10"});
    let rect_hole = serde_json::json!({
        "type": "hole", "position": [20, 20, 10], "direction": [0, 0, -1], "diameter": "4",
        "hole": {"type": "counterbore", "cb_diameter": "8", "cb_depth": "3"}
    });
    let rect_6x6 = serde_json::json!({
        "type": "pattern",
        "pattern": {
            "type": "rectangular",
            "dir1": [1, 0, 0], "count1": "6", "spacing1": "20",
            "dir2": [0, 1, 0], "count2": "6", "spacing2": "20"
        }
    });
    let t0 = std::time::Instant::now();
    let (v_seq_r, f_seq_r, n_seq_r, _) = run_hole_pattern_case(plate.clone(), rect_hole.clone(), rect_6x6.clone(), 1);
    let seq_rect_ms = t0.elapsed().as_secs_f64() * 1e3;
    let t1 = std::time::Instant::now();
    let (v_bat_r, f_bat_r, n_bat_r, w_bat_r) = run_hole_pattern_case(plate, rect_hole, rect_6x6, super::MAX_JOINED_TOOLS);
    let bat_rect_ms = t1.elapsed().as_secs_f64() * 1e3;
    assert_eq!((w_bat_r.cut_tools, w_bat_r.apart_unions), (4, 0), "{w_bat_r:?}");
    assert!((v_bat_r - v_seq_r).abs() < 1e-6 * v_seq_r);
    assert_eq!(f_bat_r, f_seq_r);
    assert_eq!(n_bat_r, n_seq_r);

    let disc = serde_json::json!({"type": "cylinder", "base": [0, 0, 0], "axis": [0, 0, 1], "radius": "60", "height": "10"});
    let circ_hole = serde_json::json!({
        "type": "hole", "position": [40, 0, 10], "direction": [0, 0, -1], "diameter": "4",
        "hole": {"type": "counterbore", "cb_diameter": "8", "cb_depth": "3"}
    });
    let circ_24 = serde_json::json!({
        "type": "pattern",
        "pattern": {"type": "circular", "origin": [0, 0, 0], "axis": [0, 0, 1], "count": "24", "angle": "360 deg"}
    });
    let t2 = std::time::Instant::now();
    let (v_seq_c, f_seq_c, n_seq_c, _) = run_hole_pattern_case(disc.clone(), circ_hole.clone(), circ_24.clone(), 1);
    let seq_circ_ms = t2.elapsed().as_secs_f64() * 1e3;
    let t3 = std::time::Instant::now();
    let (v_bat_c, f_bat_c, n_bat_c, w_bat_c) = run_hole_pattern_case(disc, circ_hole, circ_24, super::MAX_JOINED_TOOLS);
    let bat_circ_ms = t3.elapsed().as_secs_f64() * 1e3;
    assert_eq!(w_bat_c.cut_tools, 2, "{w_bat_c:?}");
    assert!((v_bat_c - v_seq_c).abs() < 1e-6 * v_seq_c);
    assert_eq!(f_bat_c, f_seq_c);
    assert_eq!(n_bat_c, n_seq_c);

    println!(
        "[bench #19378] rect 6x6 cbore: seq={seq_rect_ms:.1} ms, batched={bat_rect_ms:.1} ms ({:.2}x); circ 24 cbore: seq={seq_circ_ms:.1} ms, batched={bat_circ_ms:.1} ms ({:.2}x)",
        seq_rect_ms / bat_rect_ms.max(0.001),
        seq_circ_ms / bat_circ_ms.max(0.001),
    );
}

/// A face-based feature with no body named applies to the nearest body to its pick, found by the
/// distance to each body's exact box. A design of one body has only that body to choose, so no
/// box is measured: the box of a body whose rounded edge a notch cuts through took 15 s of the
/// 16 s an Offset Face took (#18294).
#[test]
fn a_face_feature_on_the_only_body_measures_no_box() {
    let mut doc = Document::new("one block");
    block(&mut doc, "A", Vec3::ZERO, [20.0, 20.0, 20.0]);
    let kind = FeatureKind::OffsetFace { faces: vec![FacePick(Vec3::new(10.0, 10.0, 20.0))], distance: "5".into(), body: None };
    let offset = doc.add_feature(kind, None).unwrap();
    let mut model = Model::new();
    let work = counted(|| model.evaluate(&doc));
    assert_eq!(model.result(offset).and_then(|r| r.error.clone()), None);
    assert_eq!(work.tight_boxes, 0, "{work:?}");
    let st = model.state();
    assert_eq!(st.bodies.len(), 1);
    assert!((kernel::measure(&st.bodies[0].body).unwrap().volume - 20.0 * 20.0 * 25.0).abs() < 1e-6);
}

/// Filleted 80 x 60 x 8 plate (`R = 4` on the 4 vertical corners), optionally with joined
/// cylindrical lugs (`radius = 5`, `height = 12` standing on `z = 8` at `lug_centers`), then a
/// counterbored through hole (`d = 4`, `cb_d = 8`, `cb_depth = 2.5`) at `(20, 20, 8)` in a 2 x 2
/// rectangular pattern (`15 x 20` pitch). Returns the document before adding the hole/pattern and
/// a closure that appends them so tests can isolate the hole + pattern evaluation cost (#2974).
fn filleted_plate_with_lugs(lug_centers: &[[f64; 2]]) -> Document {
    let mut doc = Document::new("cbore-lugs-2974");
    block(&mut doc, "Plate", Vec3::ZERO, [80.0, 60.0, 8.0]);
    let fillet = FeatureKind::Fillet {
        faces: Vec::new(),
        edges: vec![
            Position(Vec3::new(0.0, 0.0, 4.0)),
            Position(Vec3::new(80.0, 0.0, 4.0)),
            Position(Vec3::new(80.0, 60.0, 4.0)),
            Position(Vec3::new(0.0, 60.0, 4.0)),
        ],
        radius: "4".into(),
        body: None,
        style: Default::default(),
        fit: Default::default(),
        corner: Default::default(),
        setbacks: Vec::new(),
        turn: Default::default(),
        tangent_chain: false,
        edge_radii: Vec::new(),
        overflow: crate::FilletOverflow::RollPast,
    };
    doc.add_feature(fillet, Some("CornerFillets")).unwrap();
    for (idx, &[x, y]) in lug_centers.iter().enumerate() {
        let lug = FeatureKind::Cylinder {
            base: point_expr(Vec3::new(x, y, 8.0)),
            axis: crate::dir_expr(Vec3::Z),
            radius: "5".into(),
            height: "12".into(),
            operation: Operation::Join,
            references: Vec::new(),
        };
        doc.add_feature(lug, Some(&format!("Lug{}", idx + 1))).unwrap();
    }
    doc
}

fn add_cbore_pattern(doc: &mut Document) -> (u64, u64) {
    let hole: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "hole",
        "position": [20, 20, 8],
        "direction": [0, 0, -1],
        "diameter": "4",
        "hole": {"type": "counterbore", "cb_diameter": "8", "cb_depth": "2.5"},
    }))
    .unwrap();
    let hole_id = doc.add_feature(hole, Some("CboreHole")).unwrap();
    let pattern: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "pattern",
        "features": [hole_id],
        "pattern": {
            "type": "rectangular",
            "dir1": [1, 0, 0], "count1": "2", "spacing1": "15",
            "dir2": [0, 1, 0], "count2": "2", "spacing2": "20",
        },
    }))
    .unwrap();
    let pattern_id = doc.add_feature(pattern, Some("CborePattern")).unwrap();
    (hole_id, pattern_id)
}

/// A 2 x 2 counterbored hole pattern on a filleted plate keeps the same fast-path when two
/// non-intersecting cylindrical lugs stand 15+ mm away on the same body (#2974): per-face run-on
/// clearance skips `hole_run_on_clearing`'s 3D `Intersect` booleans (`run_on_intersects == 0`),
/// disjoint-component layer batching cuts the 3 pattern copies in 2 batched cuts instead of 6,
/// and a lug that *does* intersect a hole's run-on column still runs the exact boolean and keeps
/// its overhanging material protected.
#[test]
fn counterbored_hole_pattern_with_distant_cylindrical_lugs_skips_run_on_intersects() {
    use std::f64::consts::PI;

    let filleted_plate_vol = 80.0 * 60.0 * 8.0 - 4.0 * 8.0 * 16.0 * (1.0 - PI / 4.0);
    let one_cbore_vol = PI * (2.0 * 2.0 * 8.0 + (4.0 * 4.0 - 2.0 * 2.0) * 2.5);
    let one_lug_vol = PI * 5.0 * 5.0 * 12.0;

    // 1. Baseline: filleted plate without lugs.
    let mut doc_plain = filleted_plate_with_lugs(&[]);
    let mut model_plain = Model::new();
    model_plain.evaluate(&doc_plain);
    assert!(model_plain.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model_plain.results);
    add_cbore_pattern(&mut doc_plain);
    let work_plain = counted(|| model_plain.evaluate(&doc_plain));
    assert!(model_plain.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model_plain.results);
    let state_plain = model_plain.state();
    let body_plain = &state_plain.body("Plate").unwrap().body;
    let vol_plain = kernel::measure(body_plain).unwrap().volume;
    let expect_plain = filleted_plate_vol - 4.0 * one_cbore_vol;
    assert!((vol_plain - expect_plain).abs() < 1e-4 * expect_plain, "plain vol {vol_plain} vs {expect_plain}");
    assert_eq!(body_plain.shell_count(), 1);
    assert_eq!(body_plain.material_region_count(), 1);
    assert_eq!(work_plain.run_on_intersects, 0, "{work_plain:?}");

    // 2. Same filleted plate with two non-intersecting cylindrical lugs 15+ mm away.
    let mut doc_lugs = filleted_plate_with_lugs(&[[65.0, 15.0], [65.0, 45.0]]);
    let mut model_lugs = Model::new();
    model_lugs.evaluate(&doc_lugs);
    assert!(model_lugs.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model_lugs.results);
    add_cbore_pattern(&mut doc_lugs);
    let work_lugs = counted(|| model_lugs.evaluate(&doc_lugs));
    assert!(model_lugs.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model_lugs.results);
    let state_lugs = model_lugs.state();
    let body_lugs = &state_lugs.body("Plate").unwrap().body;
    let vol_lugs = kernel::measure(body_lugs).unwrap().volume;
    let expect_lugs = expect_plain + 2.0 * one_lug_vol;
    assert!((vol_lugs - expect_lugs).abs() < 1e-4 * expect_lugs, "lugged vol {vol_lugs} vs {expect_lugs}");
    assert_eq!(body_lugs.face_count(), body_plain.face_count() + 4, "two lugs add 2 walls + 2 top caps");
    assert_eq!(body_lugs.shell_count(), 1);
    assert_eq!(body_lugs.material_region_count(), 1);
    assert_eq!(work_lugs.run_on_intersects, 0, "distant lugs must not trigger run-on intersects: {work_lugs:?}");
    assert_eq!(work_lugs.cut_tools, work_plain.cut_tools, "{work_lugs:?}");

    // 3. Intersecting lug: lug at (42, 20) (r = 5, x in [37, 47]) overlaps the counterbore rim
    // (r = 4, x in [31, 39]) of hole copy (35, 20) while leaving its axis on the plate top.
    let mut doc_hit = filleted_plate_with_lugs(&[[42.0, 20.0]]);
    let mut model_hit = Model::new();
    model_hit.evaluate(&doc_hit);
    assert!(model_hit.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model_hit.results);
    add_cbore_pattern(&mut doc_hit);
    let work_hit = counted(|| model_hit.evaluate(&doc_hit));
    assert!(model_hit.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model_hit.results);
    let state_hit = model_hit.state();
    let body_hit = &state_hit.body("Plate").unwrap().body;
    assert!(work_hit.run_on_intersects >= 1, "intersecting lug must run exact run-on intersect: {work_hit:?}");
    // The overhanging lug material above z = 8 where the cbore rim overlaps it stays intact.
    assert_eq!(body_hit.classify_point(Vec3::new(38.0, 20.0, 8.5)).unwrap(), kernel::PointClass::Inside);
    // The counterbored hole itself is still drilled through the plate below z = 8.
    assert_eq!(body_hit.classify_point(Vec3::new(35.0, 20.0, 4.0)).unwrap(), kernel::PointClass::Outside);
    let vol_hit = kernel::measure(body_hit).unwrap().volume;
    let expect_hit = expect_plain + one_lug_vol;
    assert!((vol_hit - expect_hit).abs() < 1e-4 * expect_hit, "intersecting lug vol {vol_hit} vs {expect_hit}");
}

/// A+B benchmark for #2974: compares `boolean_ms` and total elapsed ms of a 2 x 2 counterbored
/// hole pattern on a filleted plate without vs with two non-intersecting cylindrical lugs 15+ mm
/// away on the same body. Run with `--ignored --nocapture`.
#[test]
#[ignore = "benchmark; run with --ignored --nocapture"]
fn bench_2974_counterbored_hole_pattern_with_distant_cylinders() {
    let run_case = |label: &str, lugs: &[[f64; 2]]| -> (f64, f64, Counts) {
        let mut doc = filleted_plate_with_lugs(lugs);
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{label}: {:?}", model.results);
        add_cbore_pattern(&mut doc);
        let t0 = std::time::Instant::now();
        let (work, ktimes) = kernel::profile::capture(|| counted(|| model.evaluate(&doc)));
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{label}: {:?}", model.results);
        println!(
            "[#2974] {label}: elapsed_ms={elapsed_ms:.2}, boolean_ms={:.2}, tessellate_ms={:.2}, run_on_intersects={}, cut_tools={}",
            ktimes.boolean_ms, ktimes.tessellate_ms, work.run_on_intersects, work.cut_tools
        );
        (elapsed_ms, ktimes.boolean_ms, work)
    };

    let (plain_ms, plain_bool_ms, plain_work) = run_case("A_plate_no_lugs", &[]);
    let (lugs_ms, lugs_bool_ms, lugs_work) = run_case("B_plate_with_2_lugs", &[[65.0, 15.0], [65.0, 45.0]]);
    let ratio_bool = if plain_bool_ms > 0.0 { lugs_bool_ms / plain_bool_ms } else { 1.0 };
    let ratio_total = if plain_ms > 0.0 { lugs_ms / plain_ms } else { 1.0 };
    println!("[#2974] ratio (B / A): boolean_ms={ratio_bool:.2}x, elapsed_ms={ratio_total:.2}x");
    assert_eq!(plain_work.run_on_intersects, 0);
    assert_eq!(lugs_work.run_on_intersects, 0);
    assert_eq!(lugs_work.cut_tools, plain_work.cut_tools);
}

/// Whether this machine has one core, saying that `test` is skipped there: with one core the
/// feature checks run in line ([`super::overlap::Checks`]), and OK builds a round again rather
/// than take its preview's build (#27101), whose check it could only run beside the evaluation.
fn one_core(test: &str) -> bool {
    let one = std::thread::available_parallelism().map_or(1, usize::from) < 2;
    if one {
        eprintln!("{test}: skipped: one core, the feature checks run in line and OK builds the round again");
    }
    one
}

/// `doc` with feature `name` of `kind` (as a command stores it) added at its end.
fn with_feature(doc: &Document, name: &str, kind: serde_json::Value) -> (Document, u64) {
    let mut doc = doc.clone();
    let id = doc.add_feature(serde_json::from_value(kind).unwrap(), Some(name)).unwrap();
    (doc, id)
}

/// The model a live preview of `doc` evaluates on a copy of `m` (`Session::preview_scratch`):
/// unchecked, its rounds and chamfers built as `each_feature` builds them and recorded (#27101).
fn previewed(m: &Model, doc: &Document) -> Model {
    let mut preview = m.clone();
    preview.set_preview(true);
    preview.set_validation(kernel::Validation::Off);
    preview.set_records_unchecked(true);
    preview.evaluate(doc);
    preview
}

/// #27101: OK after a live preview takes the preview's build of a round and runs only the
/// check, beside the features after it, as it checks a round it builds: the round is not built
/// again, and the model is the one building it gives, its bodies keyed the same. A second
/// evaluation offered the same build, whose check has taken it, builds the round again.
#[test]
fn ok_takes_its_previews_round_and_only_checks_it() {
    if one_core("ok_takes_its_previews_round_and_only_checks_it") {
        return;
    }
    let mut block = Document::new("rounded block");
    block
        .add_feature(
            serde_json::from_value(
                serde_json::json!({"type": "box", "corner": [0.0, 0.0, 0.0], "length": "10", "width": "10", "height": "10", "operation": "new_body"}),
            )
            .unwrap(),
            Some("Block"),
        )
        .unwrap();
    let (rounded, round) = with_feature(&block, "Round", serde_json::json!({"type": "fillet", "edges": [[10.0, 5.0, 10.0]], "radius": "2"}));
    let mut m = Model::new();
    m.evaluate(&block);
    let untouched = m.clone();
    let preview = previewed(&m, &rounded);
    let built = preview.result(round).unwrap();
    assert!(built.error.is_none() && built.unchecked.as_ref().is_some_and(|b| b.deferred), "{:?}", built.error);
    // The same edit built on a copy of the model with a cache of its own.
    let mut fresh = untouched.clone();
    fresh.cache = Arc::new(std::sync::Mutex::new(super::EvalCache::default()));
    let building = counted(|| fresh.evaluate(&rounded));
    assert_eq!((building.blends, building.unchecked_builds_taken, fresh.last_recomputed), (1, 0, 1));
    m.prime_also(&preview);
    let ok = counted(|| m.evaluate(&rounded));
    m.unprime();
    assert_eq!((ok.blends, ok.unchecked_builds_taken, m.last_recomputed), (0, 1, 0), "OK built the round again");
    // Checked beside the evaluation, as a round it builds is.
    assert_eq!((ok.detached_checks, building.detached_checks), (1, 1));
    let (took, made) = (m.result(round).unwrap(), fresh.result(round).unwrap());
    assert_eq!((&took.error, &took.warning), (&made.error, &made.warning));
    assert!(took.unchecked.is_none(), "checked now");
    assert_eq!(m.state().digest(), fresh.state().digest(), "the bodies keyed as building the round keys them");
    let volume = |m: &Model| kernel::measure(&m.state().bodies[0].body).unwrap().volume;
    assert_eq!(volume(&m), volume(&fresh));
    // The model takes its result from now on, and the check took the preview's operands: another
    // copy offered the same build builds the round itself.
    m.evaluate(&rounded);
    assert_eq!(m.last_recomputed, 0);
    let mut other = untouched.clone();
    other.cache = Arc::new(std::sync::Mutex::new(super::EvalCache::default()));
    other.prime_also(&preview);
    let again = counted(|| other.evaluate(&rounded));
    assert_eq!((again.blends, again.unchecked_builds_taken), (1, 0));
    assert_eq!(other.state().digest(), fresh.state().digest());
    // A preview that built the block again under off built the round on another model (its
    // bodies keyed otherwise), whatever its definitions: its round is not taken.
    let mut elsewhere = untouched.clone();
    elsewhere.cache = Arc::new(std::sync::Mutex::new(super::EvalCache::default()));
    let mut apart = Model::new();
    apart.set_preview(true);
    apart.set_validation(kernel::Validation::Off);
    apart.set_records_unchecked(true);
    apart.evaluate(&rounded);
    assert!(apart.result(round).unwrap().unchecked.is_some());
    elsewhere.prime_also(&apart);
    let other_model = counted(|| elsewhere.evaluate(&rounded));
    assert_eq!((other_model.blends, other_model.unchecked_builds_taken), (1, 0));
    assert_eq!(elsewhere.state().digest(), fresh.state().digest());
}

/// Applying a face offset can take the exact geometry of its preview, while running the
/// same validity check and keeping the same model as a fresh build of the feature.
#[test]
fn ok_checks_its_previewed_face_offset_without_building_it_again() {
    if one_core("ok_checks_its_previewed_face_offset_without_building_it_again") {
        return;
    }
    let mut before = Document::new("offset block");
    block(&mut before, "Block", Vec3::ZERO, [20.0, 20.0, 20.0]);
    let mut after = before.clone();
    let offset = after
        .add_feature(
            FeatureKind::OffsetFace { faces: vec![FacePick(Vec3::new(10.0, 10.0, 20.0))], distance: "5".into(), body: Some("Block".into()) },
            Some("Offset top"),
        )
        .unwrap();
    let mut apply = Model::new();
    apply.evaluate(&before);
    let preview = previewed(&apply, &after);
    let built = preview.result(offset).unwrap();
    assert!(built.error.is_none() && built.unchecked.as_ref().is_some_and(|b| b.deferred), "{:?}", built.error);
    let mut fresh = apply.clone();
    fresh.cache = Arc::new(std::sync::Mutex::new(super::EvalCache::default()));
    fresh.evaluate(&after);
    apply.prime_also(&preview);
    let work = counted(|| apply.evaluate(&after));
    apply.unprime();
    assert_eq!((work.unchecked_builds_taken, work.detached_checks, apply.last_recomputed), (1, 1, 0));
    let applied = apply.result(offset).unwrap();
    assert!(applied.error.is_none());
    assert!(applied.unchecked.is_none());
    assert!(built.results.is_some());
    assert_eq!(applied.results, built.results);
    assert_eq!(apply.state().digest(), fresh.state().digest());
    let state = apply.state();
    let volume = kernel::measure(&state.bodies[0].body).unwrap().volume;
    assert!((volume - 20.0 * 20.0 * 25.0).abs() < 1e-6);
}

/// #27101: a round on a part SMLib's check already refuses (an imported block with an edge off
/// its face) builds unchecked in the preview; OK takes that build, its check refuses it, and the
/// round fails with exactly the error and warning it fails with when OK builds it.
#[test]
fn ok_refuses_its_previews_round_with_the_words_building_it_gives() {
    if one_core("ok_refuses_its_previews_round_with_the_words_building_it_gives") {
        return;
    }
    let mut imported = Document::new("refused round");
    let step: Arc<str> = std::fs::read_to_string(kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH).unwrap().into();
    let kind = FeatureKind::Import { file: "block.step".into(), step, components: Vec::new(), skip: Vec::new(), records: None, body_index: None };
    let block = imported.add_feature(kind, Some("Block")).unwrap();
    imported.feature_mut(block).unwrap().body_names = vec!["Block".into()];
    let (rounded, round) =
        with_feature(&imported, "Round", serde_json::json!({"type": "fillet", "edges": [[10.0, 30.0, 10.0]], "radius": "1", "body": "Block"}));
    let settled = |m: &mut Model, doc: &Document| {
        for _ in 0..4 {
            let refused = m.settle_feature_checks(true);
            while m.checking_imports() {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            if !m.settle_import_checks() && !refused {
                return;
            }
            m.evaluate(doc);
        }
    };
    let mut fresh = Model::new();
    fresh.evaluate(&rounded);
    settled(&mut fresh, &rounded);
    let made = fresh.result(round).unwrap().clone();
    let refusal = made.error.clone().expect("the check refuses the round");
    assert!(refusal.contains("SMLib's check refuses the result"), "{refusal}");
    let mut m = Model::new();
    m.evaluate(&imported);
    settled(&mut m, &imported);
    let preview = previewed(&m, &rounded);
    let built = preview.result(round).unwrap();
    assert!(built.error.is_none() && built.unchecked.is_some(), "the preview shows the round: {:?}", built.error);
    m.prime_also(&preview);
    let ok = counted(|| {
        m.evaluate(&rounded);
        settled(&mut m, &rounded);
    });
    m.unprime();
    assert_eq!((ok.blends, ok.unchecked_builds_taken), (0, 1), "OK took the preview's round");
    let took = m.result(round).unwrap();
    assert_eq!((&took.error, &took.warning, &took.error_code), (&made.error, &made.warning, &made.error_code));
}

/// #27285: decode/input refusals on `FeatureKind::Import` settle once under `Rigor::Fast`
/// (`certify_geometry = false`) and cache in preview without a redundant `Certified` retry, while
/// kernel-level import failures (`KernelError::Failed`) still retry under `Certified`.
#[test]
fn a_failing_import_is_refused_once_with_certify_geometry_off() {
    const INVALID_STEP: &str = "not a step file";
    const EMPTY_STEP: &str = "\
ISO-10303-21;\n\
HEADER;\n\
FILE_DESCRIPTION(('empty'),'2;1');\n\
FILE_NAME('empty.step','2026-01-01T00:00:00',(''),(''),'','','');\n\
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\n\
ENDSEC;\n\
DATA;\n\
ENDSEC;\n\
END-ISO-10303-21;\n";

    kernel::rigor::following_designs(|| {
        let mut doc = Document::new("invalid import");
        doc.certify_geometry = false;
        let invalid_kind = FeatureKind::Import {
            file: "invalid.step".into(),
            step: Arc::from(INVALID_STEP),
            components: Vec::new(),
            skip: Vec::new(),
            records: None,
            body_index: None,
        };
        let import_id = doc.add_feature(invalid_kind, Some("ImportInvalid")).unwrap();

        let mut fast = Model::new();
        let fast_work = counted(|| fast.evaluate(&doc));
        let fast_error = fast.result(import_id).and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(!fast_error.is_empty(), "decode failure expected");
        assert_eq!(fast_work.imports_read, 1, "a decode-failing import must not retry under Certified: {fast_work:?}");

        let mut certified_doc = doc.clone();
        certified_doc.certify_geometry = true;
        let mut certified = Model::new();
        let certified_work = counted(|| certified.evaluate(&certified_doc));
        let certified_error = certified.result(import_id).and_then(|r| r.error.clone()).unwrap_or_default();
        assert_eq!(certified_work.imports_read, 1, "{certified_work:?}");
        assert_eq!(fast_error, certified_error, "Fast and Certified must report the exact same decode error");

        // Preview and OK on a shared model cache: the settled decode refusal is cached and not re-read.
        let mut base = Model::new();
        let mut preview = base.clone();
        preview.set_preview(true);
        let preview_work = counted(|| preview.evaluate(&doc));
        assert_eq!(preview_work.imports_read, 1, "{preview_work:?}");
        assert_eq!(preview.result(import_id).and_then(|r| r.error.clone()).unwrap_or_default(), fast_error);

        let ok_work = counted(|| base.evaluate(&doc));
        assert_eq!(ok_work.imports_read, 0, "OK takes the settled decode refusal from cache: {ok_work:?}");
        assert_eq!(base.result(import_id).and_then(|r| r.error.clone()).unwrap_or_default(), fast_error);

        // A kernel-level `Failed` import refusal (`STEP import: no bodies`) is NOT settled at Fast
        // and still keeps the Certified retry.
        let mut empty_doc = Document::new("empty import");
        empty_doc.certify_geometry = false;
        let empty_kind = FeatureKind::Import {
            file: "empty.step".into(),
            step: Arc::from(EMPTY_STEP),
            components: Vec::new(),
            skip: Vec::new(),
            records: None,
            body_index: None,
        };
        let empty_id = empty_doc.add_feature(empty_kind, Some("ImportEmpty")).unwrap();
        let mut empty_model = Model::new();
        let empty_work = counted(|| empty_model.evaluate(&empty_doc));
        let empty_error = empty_model.result(empty_id).and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(empty_error.contains("STEP import: no bodies"), "{empty_error}");
        assert_eq!(empty_work.imports_read, 2, "KernelError::Failed import must keep Certified retry: {empty_work:?}");
    });
}

mod chain_order_tests {
    use super::*;
    use crate::eval::chain_order as eval_chain_order;
    use cad_geom::det::DetMath;
    use solidcraft_sketch::CurveKind;

    /// Verbatim pre-optimization [`SolvedSketch::chain_order`] for bit-identical parity and A+B benchmarking.
    fn naive_solved_sketch_chain_order(ss: &SolvedSketch, ids: &[String]) -> Result<Vec<String>> {
        let tol = 1e-5;
        let mut ends = Vec::with_capacity(ids.len());
        for id in ids {
            let ci = ss.sketch.curve_index(id).ok_or_else(|| DocError::Unknown(format!("curve `{id}`")))?;
            let segs = ss.sketch.segs(ci);
            let (Some(first), Some(last)) = (segs.first(), segs.last()) else {
                return Err(DocError::Invalid(format!("curve `{id}` has no length")));
            };
            ends.push((id.clone(), first.start(), last.end()));
        }
        let joined = |p: Vec2, skip: usize| ends.iter().enumerate().any(|(k, e)| k != skip && (e.1.dist(p) < tol || e.2.dist(p) < tol));
        let Some((start, at)) = ends.iter().enumerate().find_map(|(k, e)| match (joined(e.1, k), joined(e.2, k)) {
            (false, _) => Some((k, e.2)),
            (_, false) => Some((k, e.1)),
            _ => None,
        }) else {
            return Err(DocError::Invalid("the curves close into a loop: an open chain is needed".into()));
        };
        let (mut order, mut at) = (vec![start], at);
        while order.len() < ends.len() {
            let Some((k, e)) = ends.iter().enumerate().find(|(k, e)| !order.contains(k) && (e.1.dist(at) < tol || e.2.dist(at) < tol)) else {
                return Err(DocError::Invalid("the curves are not joined end to end into one chain".into()));
            };
            at = if e.1.dist(at) < tol { e.2 } else { e.1 };
            order.push(k);
        }
        Ok(order.iter().filter_map(|k| ends.get(*k).map(|e| e.0.clone())).collect())
    }

    /// Verbatim pre-optimization [`crate::eval::chain_order`] for bit-identical parity and A+B benchmarking.
    fn naive_eval_chain_order<T: Clone>(curves: Vec<T>, joint: f64, ends: impl Fn(&T) -> Option<(Vec3, Vec3)>) -> Vec<T> {
        let ends: Vec<Option<(Vec3, Vec3)>> = curves.iter().map(ends).collect();
        let meets = |p: Vec3, q: Vec3| p.dist(q) <= joint;
        let connected = ends.windows(2).all(|w| match (w[0], w[1]) {
            (Some((a, b)), Some((c, d))) => meets(a, c) || meets(a, d) || meets(b, c) || meets(b, d),
            _ => true,
        });
        if curves.len() < 3 || connected {
            return curves;
        }
        let n = curves.len();
        let shared = |i: usize, p: Vec3| (0..n).any(|j| j != i && ends[j].is_some_and(|(a, b)| meets(a, p) || meets(b, p)));
        let head = (0..n).find(|&i| ends[i].is_some_and(|(a, b)| !shared(i, a) || !shared(i, b))).or_else(|| (0..n).find(|&i| ends[i].is_some()));
        let Some(head) = head else { return curves };
        let mut used = vec![false; n];
        let mut order = vec![head];
        used[head] = true;
        let mut tail = match ends[head] {
            Some((a, b)) if !shared(head, a) => b,
            Some((a, _)) => a,
            None => return curves,
        };
        while let Some(next) = (0..n).find(|&j| !used[j] && ends[j].is_some_and(|(a, b)| meets(a, tail) || meets(b, tail))) {
            let Some((a, b)) = ends[next] else { break };
            tail = if meets(a, tail) { b } else { a };
            used[next] = true;
            order.push(next);
        }
        order.extend((0..n).filter(|&j| !used[j]));
        let mut slots: Vec<Option<T>> = curves.into_iter().map(Some).collect();
        order.into_iter().filter_map(|i| slots.get_mut(i).and_then(Option::take)).collect()
    }

    fn shuffle_indices(n: usize, mut seed: u64) -> Vec<usize> {
        let mut idx: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let j = (seed as usize) % (i + 1);
            idx.swap(i, j);
        }
        idx
    }

    fn solved_sketch_from_lines(lines: &[(&str, Vec2, Vec2)]) -> SolvedSketch {
        let mut sketch = Sketch::new();
        {
            let mut batch = sketch.batch();
            for (i, &(id, p0, p1)) in lines.iter().enumerate() {
                let a = batch.add_point(p0, Some(&format!("p{i}_a"))).unwrap();
                let b = batch.add_point(p1, Some(&format!("p{i}_b"))).unwrap();
                batch.add_curve(CurveKind::Line { a, b }, Some(id)).unwrap();
            }
        }
        let report = solidcraft_sketch::solve(&mut sketch);
        SolvedSketch {
            feature: 1,
            name: "ChainSketch".into(),
            plane: Plane::XY,
            sketch,
            report,
            profiles: Vec::new(),
            profiles_3d: Vec::new(),
            ends: Default::default(),
        }
    }

    fn build_2d_open_chain_sketch(n: usize, offset: Vec2, jitter: f64) -> (SolvedSketch, Vec<String>) {
        let mut sketch = Sketch::new();
        let mut ids = Vec::with_capacity(n);
        {
            let mut batch = sketch.batch();
            for i in 0..n {
                let id = format!("c{i}");
                let p_lo = Vec2::new(offset.x + i as f64 * 10.0, offset.y + (i as f64 * 0.3).det_sin());
                let p_hi = Vec2::new(offset.x + (i + 1) as f64 * 10.0, offset.y + ((i + 1) as f64 * 0.3).det_sin());
                // Straddle 2 * tol cell boundaries with controlled sub-tolerance jitter.
                let dx = if i.is_multiple_of(3) { jitter } else { -jitter };
                let dy = if i.is_multiple_of(2) { -jitter * 0.5 } else { jitter * 0.5 };
                let (p0, p1) = if !i.is_multiple_of(2) { (p_hi + Vec2::new(dx, dy), p_lo) } else { (p_lo, p_hi + Vec2::new(dx, dy)) };
                let a = batch.add_point(p0, Some(&format!("p{i}_a"))).unwrap();
                let b = batch.add_point(p1, Some(&format!("p{i}_b"))).unwrap();
                batch.add_curve(CurveKind::Line { a, b }, Some(&id)).unwrap();
                ids.push(id);
            }
        }
        let report = solidcraft_sketch::solve(&mut sketch);
        let ss = SolvedSketch {
            feature: 1,
            name: "ChainSketch".into(),
            plane: Plane::XY,
            sketch,
            report,
            profiles: Vec::new(),
            profiles_3d: Vec::new(),
            ends: Default::default(),
        };
        (ss, ids)
    }

    #[test]
    fn solved_sketch_chain_order_matches_naive_on_open_closed_disconnected_and_edge_cases() {
        // 1. Empty, single, unknown, zero-length.
        let mut ss_basic = solved_sketch_from_lines(&[("a", Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0))]);
        assert_eq!(ss_basic.chain_order(&[]), naive_solved_sketch_chain_order(&ss_basic, &[]));
        assert!(ss_basic.chain_order(&[]).is_err());

        let one = vec!["a".to_string()];
        assert_eq!(ss_basic.chain_order(&one), naive_solved_sketch_chain_order(&ss_basic, &one));
        assert_eq!(ss_basic.chain_order(&one).unwrap(), vec!["a".to_string()]);

        let unknown = vec!["a".to_string(), "missing".to_string()];
        assert_eq!(ss_basic.chain_order(&unknown), naive_solved_sketch_chain_order(&ss_basic, &unknown));
        assert!(matches!(ss_basic.chain_order(&unknown), Err(DocError::Unknown(_))));

        // Zero-length curve (out-of-bounds endpoints -> empty segs).
        let mut empty_curve = ss_basic.sketch.curves[0].clone();
        empty_curve.id = "empty".into();
        empty_curve.kind = CurveKind::Line { a: 9999, b: 9998 };
        ss_basic.sketch.curves.push(empty_curve);
        let with_empty = vec!["a".to_string(), "empty".to_string()];
        assert_eq!(ss_basic.chain_order(&with_empty), naive_solved_sketch_chain_order(&ss_basic, &with_empty));

        // 2. Shuffled open chain straddling grid cell boundaries (cell = 2e-5, jitter = 3e-6).
        let (ss_open, open_ids) = build_2d_open_chain_sketch(40, Vec2::new(-1e-5, -1e-5), 3e-6);
        for seed in [1u64, 42, 999] {
            let perm: Vec<String> = shuffle_indices(open_ids.len(), seed).into_iter().map(|i| open_ids[i].clone()).collect();
            let got = ss_open.chain_order(&perm);
            let want = naive_solved_sketch_chain_order(&ss_open, &perm);
            assert_eq!(got, want, "open chain mismatch for seed {seed}");
            assert_eq!(got.unwrap().len(), 40);
        }

        // 3. Closed loop: both must return the exact loop refusal error.
        let ss_loop = solved_sketch_from_lines(&[
            ("e0", Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)),
            ("e1", Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0)),
            ("e2", Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)),
            ("e3", Vec2::new(0.0, 10.0), Vec2::new(0.0, 0.0)),
        ]);
        let loop_ids: Vec<String> = ["e2", "e0", "e3", "e1"].into_iter().map(str::to_string).collect();
        let got_loop = ss_loop.chain_order(&loop_ids);
        assert_eq!(got_loop, naive_solved_sketch_chain_order(&ss_loop, &loop_ids));
        assert!(got_loop.is_err());

        // 4. Disconnected chain: exact error parity.
        let ss_disc = solved_sketch_from_lines(&[
            ("a0", Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)),
            ("a1", Vec2::new(10.0, 0.0), Vec2::new(20.0, 0.0)),
            ("b0", Vec2::new(50.0, 0.0), Vec2::new(60.0, 0.0)),
        ]);
        let disc_ids: Vec<String> = ["a1", "b0", "a0"].into_iter().map(str::to_string).collect();
        let got_disc = ss_disc.chain_order(&disc_ids);
        assert_eq!(got_disc, naive_solved_sketch_chain_order(&ss_disc, &disc_ids));
        assert!(got_disc.is_err());

        // 5. Duplicate ids in the input slice `ids`.
        let dup_ids: Vec<String> = ["a0", "a0", "a1"].into_iter().map(str::to_string).collect();
        assert_eq!(ss_disc.chain_order(&dup_ids), naive_solved_sketch_chain_order(&ss_disc, &dup_ids));

        // 6. Duplicate curve names in `sketch.curves` must resolve to the FIRST index (matching Iterator::position).
        let mut ss_dup_name = solved_sketch_from_lines(&[
            ("c0", Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)),
            ("c1", Vec2::new(10.0, 0.0), Vec2::new(20.0, 0.0)),
            ("c2", Vec2::new(20.0, 0.0), Vec2::new(30.0, 0.0)),
            ("decoy", Vec2::new(500.0, 0.0), Vec2::new(510.0, 0.0)),
        ]);
        ss_dup_name.sketch.curves[3].id = "c1".into();
        let dup_name_ids: Vec<String> = ["c2", "c0", "c1"].into_iter().map(str::to_string).collect();
        let got_dup_name = ss_dup_name.chain_order(&dup_name_ids);
        assert_eq!(got_dup_name, naive_solved_sketch_chain_order(&ss_dup_name, &dup_name_ids));
        assert_eq!(got_dup_name.unwrap(), vec!["c2", "c1", "c0"]);

        // 7. Branching / multi-vertex tie-breaking: 3 curves meet at (10, 0) plus a loop continuation.
        let ss_branch = solved_sketch_from_lines(&[
            ("stem", Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)),
            ("b_hi", Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0)),
            ("b_lo", Vec2::new(10.0, 10.0), Vec2::new(10.0, 0.0)),
            ("tail", Vec2::new(10.0, 0.0), Vec2::new(20.0, 0.0)),
        ]);
        let branch_base: Vec<String> = ["stem", "b_hi", "b_lo", "tail"].into_iter().map(str::to_string).collect();
        for seed in 1u64..=12 {
            let perm: Vec<String> = shuffle_indices(branch_base.len(), seed).into_iter().map(|i| branch_base[i].clone()).collect();
            assert_eq!(ss_branch.chain_order(&perm), naive_solved_sketch_chain_order(&ss_branch, &perm), "branch seed {seed}");
        }

        // 8. Large coordinates (>= 1e11 * tol = 1e6) exercising linear fallback.
        let (ss_far, far_ids) = build_2d_open_chain_sketch(16, Vec2::new(2.0e6, -2.0e6), 2e-6);
        let far_perm: Vec<String> = shuffle_indices(far_ids.len(), 77).into_iter().map(|i| far_ids[i].clone()).collect();
        let got_far = ss_far.chain_order(&far_perm);
        assert_eq!(got_far, naive_solved_sketch_chain_order(&ss_far, &far_perm));
        assert_eq!(got_far.unwrap().len(), 16);

        // 9. Non-finite coordinate (NaN) exercising linear fallback.
        let mut ss_nan = solved_sketch_from_lines(&[
            ("n0", Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)),
            ("n1", Vec2::new(10.0, 0.0), Vec2::new(20.0, 0.0)),
            ("n2", Vec2::new(20.0, 0.0), Vec2::new(30.0, 0.0)),
        ]);
        ss_nan.sketch.points[0].pos = Vec2::new(f64::NAN, 0.0);
        let nan_ids: Vec<String> = ["n2", "n0", "n1"].into_iter().map(str::to_string).collect();
        assert_eq!(ss_nan.chain_order(&nan_ids), naive_solved_sketch_chain_order(&ss_nan, &nan_ids));
    }

    #[test]
    fn eval_chain_order_matches_naive_on_open_closed_disconnected_none_and_fallbacks() {
        type Item = (usize, Option<(Vec3, Vec3)>);
        let ends_of = |it: &Item| it.1;
        let ids_of = |items: &[Item]| -> Vec<usize> { items.iter().map(|it| it.0).collect() };
        let assert_parity = |label: &str, items: Vec<Item>, joint: f64| {
            let got = eval_chain_order(items.clone(), joint, ends_of);
            let want = naive_eval_chain_order(items, joint, ends_of);
            assert_eq!(ids_of(&got), ids_of(&want), "eval::chain_order parity mismatch on {label}");
        };

        let joint = 1e-4;

        // 1. Short slices (0, 1, 2) and already-connected chain.
        assert_parity("empty", vec![], joint);
        assert_parity("one", vec![(0, Some((Vec3::ZERO, Vec3::X)))], joint);
        assert_parity("two", vec![(0, Some((Vec3::ZERO, Vec3::X))), (1, Some((Vec3::new(10.0, 0.0, 0.0), Vec3::new(11.0, 0.0, 0.0))))], joint);
        assert_parity(
            "already_connected",
            vec![
                (0, Some((Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)))),
                (1, Some((Vec3::new(1.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0)))),
                (2, Some((Vec3::new(2.0, 0.0, 0.0), Vec3::new(3.0, 0.0, 0.0)))),
            ],
            joint,
        );

        // 2. Shuffled 3D open chain with boundary-straddling jitter and exact == joint distance.
        let mut open_3d: Vec<Item> = (0..50usize)
            .map(|i| {
                let p0 = Vec3::new(i as f64 * 5.0 - 1e-4, (i as f64 * 0.2).det_sin() * 3.0, (i as f64 * 0.15).det_cos() * 2.0);
                let p1 = Vec3::new((i + 1) as f64 * 5.0 - 1e-4, ((i + 1) as f64 * 0.2).det_sin() * 3.0, ((i + 1) as f64 * 0.15).det_cos() * 2.0);
                // Exact `== joint` gap on every 5th joint, sub-joint jitter elsewhere.
                let gap = if i.is_multiple_of(5) { Vec3::new(joint, 0.0, 0.0) } else { Vec3::new(0.3 * joint, -0.2 * joint, 0.2 * joint) };
                let seg = if !i.is_multiple_of(2) { (p1, p0 + gap) } else { (p0 + gap, p1) };
                (i, Some(seg))
            })
            .collect();
        for seed in [7u64, 13, 2026] {
            let perm: Vec<Item> = shuffle_indices(open_3d.len(), seed).into_iter().map(|i| open_3d[i]).collect();
            assert_parity(&format!("open_3d_seed_{seed}"), perm, joint);
        }

        // 3. Shuffled 3D closed loop (ring): must pick first Some as head and walk from tail = a.
        let ring_n = 24usize;
        let ring: Vec<Item> = (0..ring_n)
            .map(|i| {
                let a0 = (i as f64) * std::f64::consts::TAU / (ring_n as f64);
                let a1 = ((i + 1) % ring_n) as f64 * std::f64::consts::TAU / (ring_n as f64);
                let p0 = Vec3::new(a0.det_cos() * 10.0, a0.det_sin() * 10.0, a0.det_cos() * 2.0);
                let p1 = Vec3::new(a1.det_cos() * 10.0, a1.det_sin() * 10.0, a1.det_cos() * 2.0);
                (i, Some(if i.is_multiple_of(3) { (p1, p0) } else { (p0, p1) }))
            })
            .collect();
        for seed in [3u64, 19, 88] {
            let perm: Vec<Item> = shuffle_indices(ring.len(), seed).into_iter().map(|i| ring[i]).collect();
            assert_parity(&format!("closed_ring_seed_{seed}"), perm, joint);
        }

        // 4. Disconnected components + mixed None endpoints (leading, middle, trailing, all None).
        let mixed: Vec<Item> = vec![
            (0, None),
            (1, Some((Vec3::new(20.0, 0.0, 0.0), Vec3::new(30.0, 0.0, 0.0)))),
            (2, Some((Vec3::new(100.0, 0.0, 0.0), Vec3::new(110.0, 0.0, 0.0)))),
            (3, None),
            (4, Some((Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)))),
            (5, Some((Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0)))),
            (6, Some((Vec3::new(110.0, 0.0, 0.0), Vec3::new(120.0, 0.0, 0.0)))),
            (7, None),
        ];
        for seed in 1u64..=10 {
            let perm: Vec<Item> = shuffle_indices(mixed.len(), seed).into_iter().map(|i| mixed[i]).collect();
            assert_parity(&format!("mixed_none_seed_{seed}"), perm, joint);
        }
        assert_parity("all_none", vec![(0, None), (1, None), (2, None), (3, None)], joint);

        // 5. Branching vertices & duplicate segments (minimum-index tie-breaking parity).
        let branch: Vec<Item> = vec![
            (0, Some((Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)))),
            (1, Some((Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 0.0)))),
            (2, Some((Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 10.0)))),
            (3, Some((Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0)))),
            (4, Some((Vec3::new(10.0, 0.0, 10.0), Vec3::new(10.0, 0.0, 0.0)))),
            (5, Some((Vec3::new(20.0, 0.0, 0.0), Vec3::new(30.0, 0.0, 0.0)))),
        ];
        for seed in 1u64..=16 {
            let perm: Vec<Item> = shuffle_indices(branch.len(), seed).into_iter().map(|i| branch[i]).collect();
            assert_parity(&format!("branch_3d_seed_{seed}"), perm, joint);
        }

        // 6. Large coordinates (>= 1e11 * joint) exercising linear fallback.
        let far_shift = Vec3::new(2.0e11 * joint, -2.0e11 * joint, 1.5e11 * joint);
        let far_chain: Vec<Item> = (0..12)
            .map(|i| {
                let p0 = far_shift + Vec3::new(i as f64 * 10.0, 0.0, 0.0);
                let p1 = far_shift + Vec3::new((i + 1) as f64 * 10.0, 0.0, 0.0);
                (i, Some((p0, p1)))
            })
            .collect();
        let far_perm: Vec<Item> = shuffle_indices(far_chain.len(), 55).into_iter().map(|i| far_chain[i]).collect();
        assert_parity("large_coords_fallback", far_perm, joint);

        // 7. Non-finite coordinates exercising linear fallback.
        open_3d[3] = (3, Some((Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0))));
        open_3d[7] = (7, Some((Vec3::new(f64::INFINITY, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0))));
        let nan_perm: Vec<Item> = shuffle_indices(open_3d.len(), 91).into_iter().map(|i| open_3d[i]).collect();
        assert_parity("non_finite_coords_fallback", nan_perm, joint);

        // 8. `joint <= 0.0`, `NaN`, and `INFINITY` exercising linear fallback.
        let exact_touch: Vec<Item> = vec![
            (0, Some((Vec3::new(20.0, 0.0, 0.0), Vec3::new(30.0, 0.0, 0.0)))),
            (1, Some((Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)))),
            (2, Some((Vec3::new(30.0, 0.0, 0.0), Vec3::new(40.0, 0.0, 0.0)))),
            (3, Some((Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0)))),
        ];
        for bad_joint in [0.0, -1e-4, f64::NAN, f64::INFINITY] {
            assert_parity(&format!("joint_{bad_joint}"), exact_touch.clone(), bad_joint);
        }
    }

    /// A+B benchmark for #27233: compares verbatim naive BEFORE vs spatial-indexed AFTER on
    /// [`SolvedSketch::chain_order`] (`N = 512, 1024`) and [`crate::eval::chain_order`] (`N = 1024, 4096`),
    /// asserting bit-identical outputs. Run with `--release --ignored --nocapture`.
    #[test]
    #[ignore = "benchmark; run with --ignored --nocapture"]
    fn bench_chain_order_ab() {
        let median_ms = |mut samples: [f64; 3]| -> f64 {
            samples.sort_by(f64::total_cmp);
            samples[1]
        };

        for n in [512usize, 1024] {
            let (ss, ids) = build_2d_open_chain_sketch(n, Vec2::ZERO, 2e-6);
            let shuffled: Vec<String> = shuffle_indices(n, 0x5EED_2D00 ^ n as u64).into_iter().map(|i| ids[i].clone()).collect();

            let mut before_out = None;
            let mut before_times = [0.0; 3];
            for slot in &mut before_times {
                let t0 = std::time::Instant::now();
                let res = naive_solved_sketch_chain_order(&ss, std::hint::black_box(&shuffled));
                *slot = t0.elapsed().as_secs_f64() * 1000.0;
                before_out = Some(res);
            }

            let mut after_out = None;
            let mut after_times = [0.0; 3];
            for slot in &mut after_times {
                let t0 = std::time::Instant::now();
                let res = ss.chain_order(std::hint::black_box(&shuffled));
                *slot = t0.elapsed().as_secs_f64() * 1000.0;
                after_out = Some(res);
            }

            assert_eq!(after_out, before_out, "SolvedSketch::chain_order bit-identical output mismatch at N={n}");
            assert_eq!(after_out.unwrap().unwrap().len(), n);
            let before_ms = median_ms(before_times);
            let after_ms = median_ms(after_times);
            let speedup = if after_ms > 0.0 { before_ms / after_ms } else { f64::INFINITY };
            println!("[#27233] SolvedSketch::chain_order N={n}: before={before_ms:.3} ms, after={after_ms:.3} ms, speedup={speedup:.1}x");
        }

        let joint = 1e-4;
        for n in [1024usize, 4096] {
            let chain: Vec<(usize, (Vec3, Vec3))> = (0..n)
                .map(|i| {
                    let p0 = Vec3::new(i as f64 * 5.0, (i as f64 * 0.1).det_sin() * 10.0, (i as f64 * 0.07).det_cos() * 10.0);
                    let p1 = Vec3::new((i + 1) as f64 * 5.0, ((i + 1) as f64 * 0.1).det_sin() * 10.0, ((i + 1) as f64 * 0.07).det_cos() * 10.0);
                    (i, if !i.is_multiple_of(2) { (p1, p0) } else { (p0, p1) })
                })
                .collect();
            let shuffled: Vec<(usize, (Vec3, Vec3))> = shuffle_indices(n, 0x5EED_3D00 ^ n as u64).into_iter().map(|i| chain[i]).collect();

            let mut before_out = Vec::new();
            let mut before_times = [0.0; 3];
            for slot in &mut before_times {
                let input = shuffled.clone();
                let t0 = std::time::Instant::now();
                before_out = naive_eval_chain_order(std::hint::black_box(input), joint, |c| Some(c.1));
                *slot = t0.elapsed().as_secs_f64() * 1000.0;
            }

            let mut after_out = Vec::new();
            let mut after_times = [0.0; 3];
            for slot in &mut after_times {
                let input = shuffled.clone();
                let t0 = std::time::Instant::now();
                after_out = eval_chain_order(std::hint::black_box(input), joint, |c| Some(c.1));
                *slot = t0.elapsed().as_secs_f64() * 1000.0;
            }

            assert_eq!(after_out, before_out, "eval::chain_order bit-identical output mismatch at N={n}");
            assert_eq!(after_out.len(), n);
            let before_ms = median_ms(before_times);
            let after_ms = median_ms(after_times);
            let speedup = if after_ms > 0.0 { before_ms / after_ms } else { f64::INFINITY };
            println!("[#27233] eval::chain_order N={n}: before={before_ms:.3} ms, after={after_ms:.3} ms, speedup={speedup:.1}x");
        }
    }
}

/// Moving one body again and again reads only the states that changed to know which solids the
/// earlier results hold, not every body of every earlier state: the work per Move must not
/// grow with the other bodies or with the timeline (#27041).
#[test]
fn moving_one_body_does_not_read_every_earlier_state() {
    fn states_read_per_move(others: usize, moves: usize) -> Vec<usize> {
        let mut doc = Document::new("moves among many bodies");
        for k in 0..others {
            block(&mut doc, &format!("B{k}"), Vec3::new(30.0 * k as f64, 0.0, 0.0), [20.0, 20.0, 20.0]);
        }
        block(&mut doc, "M", Vec3::new(0.0, 50.0, 0.0), [20.0, 20.0, 20.0]);
        let mut model = Model::new();
        model.evaluate(&doc);
        let mut read = Vec::new();
        for _ in 0..moves {
            doc.add_feature(
                FeatureKind::Move {
                    bodies: vec![BodyName("M".into())],
                    body_features: Vec::new(),
                    translate: ["0".into(), "0".into(), "0".into()],
                    rotate_axis: None,
                    rotate_about: None,
                    origin: None,
                    angle: None,
                    copy: false,
                    copy_frames: Vec::new(),
                    carry: Vec::new(),
                    leave: Vec::new(),
                },
                None,
            )
            .unwrap();
            read.push(counted(|| model.evaluate(&doc)).held_states_read);
            assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.last());
        }
        read
    }
    let few = states_read_per_move(2, 12);
    let many = states_read_per_move(40, 12);
    // The first Move counts the states the boxes left; every later one only the state the
    // Move before it left, however many bodies or features there are.
    assert!(few[0] > 0 && many[0] > few[0], "the first Move reads the states the boxes left: {few:?} {many:?}");
    assert!(few[1..].iter().all(|&n| n <= 1), "{few:?}");
    assert_eq!(few[1..], many[1..], "the states read must not depend on the bodies left alone");
}

/// The solids a state holds are counted once per state, by states held weakly, and a weakly
/// held state is moved by `Arc::make_mut` instead of changed in place. The cache's noted states
/// already hold every state an evaluation starts from weakly, so counting holds weakly no state
/// that was not held so before: after evaluations that supersede bodies, in the model and in a
/// copy of it, and after live sketch frames, every live state counted is a noted state (#27041).
#[test]
fn counted_states_are_states_the_cache_already_holds_weakly() {
    let mut doc = Document::new("counted states are noted states");
    block(&mut doc, "M", Vec3::ZERO, [20.0, 20.0, 20.0]);
    block(&mut doc, "N", Vec3::new(40.0, 0.0, 0.0), [20.0, 20.0, 20.0]);
    let sketch = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(2., 1.)), None).unwrap();
    let move_body = |name: &str| FeatureKind::Move {
        bodies: vec![BodyName(name.into())],
        body_features: Vec::new(),
        translate: ["0".into(), "0".into(), "1".into()],
        rotate_axis: None,
        rotate_about: None,
        origin: None,
        angle: None,
        copy: false,
        copy_frames: Vec::new(),
        carry: Vec::new(),
        leave: Vec::new(),
    };
    let all_noted = |model: &Model, when: &str| {
        let (live, missing) = model.held_states_not_noted();
        assert!(live > 0, "{when}: the Moves counted states");
        assert!(missing.is_empty(), "{when}: {} of {live} counted states are not noted", missing.len());
    };
    let mut model = Model::new();
    model.evaluate(&doc);
    for name in ["M", "N", "M"] {
        doc.add_feature(move_body(name), None).unwrap();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.last());
        all_noted(&model, "after a Move");
    }
    let mut copy = model.clone();
    let mut more = doc.clone();
    more.add_feature(move_body("N"), None).unwrap();
    copy.evaluate(&more);
    all_noted(&copy, "a copy after a Move");
    all_noted(&model, "the model beside its copy");
    let solved = model.state().sketch(sketch).unwrap().clone();
    for dy in [1.0, 2.0] {
        let mut live = solved.sketch.clone();
        live.points[1].pos.y += dy;
        assert!(model.show_live_sketch(sketch, live, solved.report.clone()));
    }
    doc.add_feature(move_body("N"), None).unwrap();
    model.evaluate(&doc);
    assert!(!model.is_stale());
    all_noted(&model, "after live frames and a Move");
}

/// A plate with a hole whose floor is rounded, the hole and its round in a rectangular pattern
/// of `count` copies along X (#27889's plate, smaller), made as a new pattern is: its copies'
/// rounds blended together (`blend_copies_together`).
fn plate_of_rounded_holes(count: usize) -> Document {
    let mut doc = Document::new("rounded holes");
    block(&mut doc, "Plate", Vec3::new(0.0, 0.0, 0.0), [12.0 * count as f64 + 8.0, 20.0, 10.0]);
    let hole: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "hole", "position": [10, 10, 10], "direction": [0, 0, -1], "diameter": "6", "depth": "7",
    }))
    .unwrap();
    let hole = doc.add_feature(hole, Some("Hole")).unwrap();
    let round = FeatureKind::Fillet {
        faces: Vec::new(),
        edges: vec![Position(Vec3::new(13.0, 10.0, 3.0))],
        radius: "2".into(),
        body: None,
        style: Default::default(),
        fit: Default::default(),
        corner: Default::default(),
        setbacks: Vec::new(),
        turn: Default::default(),
        tangent_chain: false,
        edge_radii: Vec::new(),
        overflow: crate::FilletOverflow::RollPast,
    };
    let round = doc.add_feature(round, Some("HoleFloor")).unwrap();
    let pattern: FeatureKind = serde_json::from_value(serde_json::json!({
        "type": "pattern", "features": [hole, round],
        "pattern": {"type": "rectangular", "dir1": [1, 0, 0], "count1": count.to_string(), "spacing1": "12"},
        "blend_copies_together": true,
    }))
    .unwrap();
    doc.add_feature(pattern, Some("Holes")).unwrap();
    doc
}

/// #27889: a pattern's copies of a round that cannot meet are blended in one call after the
/// first, not one after the other, and the body is the one the copy-by-copy blends make: the
/// same faces, each under the same name (a name and the centre of the face it names, compared
/// pair by pair, so two copies that swapped names would fail), volume and warnings. Each blend rebuilds the whole body, so one per
/// copy grew with the copies (96 copies of a hole's round took 85 s). Blending one copy at a time
/// (the together path switched off) is the reference; the count of copies blended together tells
/// the two paths apart, as the shape alone would not.
#[test]
fn a_patterns_copies_of_a_round_are_blended_together_as_one_by_one_would() {
    type Shape = (Vec<(String, usize, i64, Vec<String>)>, Vec<(Option<String>, Option<String>)>);
    // Each face's name with the centre of the face it names, so a name is compared with its face.
    let named = |m: &Model| -> Vec<(String, Vec3)> {
        let b = &m.state().bodies[0];
        let (names, centres) = (crate::naming::face_names(b), crate::naming::face_centres(b).unwrap());
        assert_eq!(names.len(), centres.len());
        let mut v: Vec<(String, Vec3)> = names.iter().cloned().zip(centres).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    };
    let shape = |m: &Model| -> Shape {
        let bodies = m
            .state()
            .bodies
            .iter()
            .map(|b| {
                let v = (kernel::measure(&b.body).unwrap().volume * 1e6).round() as i64;
                (b.name.clone(), b.body.face_count(), v, (*crate::naming::face_names(b)).clone())
            })
            .collect();
        (bodies, m.results.iter().map(|r| (r.error.clone(), r.warning.clone())).collect())
    };
    let run = |doc: &Document, min: usize| {
        super::FILLET_COPIES_TOGETHER_MIN.with(|c| c.set(min));
        super::FILLET_COPIES_BLENDED_TOGETHER.with(|c| c.set(0));
        let mut m = Model::new();
        m.evaluate(doc);
        super::FILLET_COPIES_TOGETHER_MIN.with(|c| c.set(super::FILLET_COPIES_TOGETHER));
        (shape(&m), named(&m), super::FILLET_COPIES_BLENDED_TOGETHER.with(Cell::get))
    };
    let doc = plate_of_rounded_holes(5);
    let (one_by_one, one_by_one_faces, none) = run(&doc, usize::MAX);
    let (together, together_faces, blended) = run(&doc, super::FILLET_COPIES_TOGETHER);
    assert!(one_by_one.1.iter().all(|(e, _)| e.is_none()), "{:?}", one_by_one.1);
    assert_eq!(none, 0);
    // Five holes, the original and four copies: the first copy on its own, the other three together.
    assert_eq!(blended, 3);
    // The same faces under the same names; the joint blend lists them in another order.
    let sorted = |s: &Shape| -> Shape {
        let mut s = s.clone();
        for b in &mut s.0 {
            b.3.sort();
        }
        s
    };
    assert_eq!(sorted(&together), sorted(&one_by_one));
    // and each name on the same face: its centre where one by one puts it (within 0.05 mm of the
    // meshed centroid), so names swapped between copies fail here
    assert_eq!(together_faces.len(), one_by_one_faces.len());
    for ((name, at), (_, want)) in together_faces.iter().zip(&one_by_one_faces) {
        assert!((*at - *want).length() < 0.05, "`{name}` names the face at {at:?}, one by one at {want:?}");
    }
    // Each copy rounded its hole's floor: one face per round more than the holes alone make.
    let holes_only = {
        let mut d = doc.clone();
        let round = d.features.iter().find(|f| matches!(f.kind, FeatureKind::Fillet { .. })).unwrap().id;
        d.feature_mut(round).unwrap().suppressed = true;
        let mut m = Model::new();
        m.evaluate(&d);
        m.state().bodies[0].body.face_count()
    };
    assert_eq!(together.0[0].1, holes_only + 5, "{together:?}");
    // Each copy's round is named after the edge it rounds, as the original's is, not by its place
    // in the face order (`F4:face:12`), which the order of the blends changes.
    let pattern = doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Pattern { .. })).unwrap().id;
    let hole = doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Hole { .. })).unwrap().id;
    // Copy k's round is the face at copy k's hole (12 mm along per copy), so its name leads a
    // saved pick to that copy and no other.
    for k in 1..=4 {
        let want = format!("F{pattern}:blend(F{hole}:bore:base@F{pattern}.{k}|F{hole}:bore:side:0@F{pattern}.{k})");
        let at = together_faces.iter().find(|(n, _)| *n == want).map(|(_, c)| *c);
        let hole_at = Vec3::new(10.0 + 12.0 * f64::from(k), 10.0, 0.0);
        assert!(at.is_some_and(|c| (Vec3::new(c.x, c.y, 0.0) - hole_at).length() < 0.2), "`{want}` at {at:?}, not at copy {k}'s hole");
    }
    assert!(!together.0[0].3.iter().any(|n| n.contains(":face:")), "{:?}", together.0[0].3);
}

/// #27889, #6478: copies whose rounds sit on one shared face (a round on each hole's rim, all on
/// the plate's top) are blended together once each copy's blend is seen to stay apart from the
/// others' (`blends_kept_apart`), and the first copy is not blended twice. #27889 left them to the
/// one-by-one path, after it once blended the first copy and then saw the copies meet (a chamfer
/// pattern of 96 holes took 1.7 % longer); since #6478 the pattern's 4 copies are blended in one
/// call, the reporter's case (a pegboard of hole rims on one plate).
#[test]
fn copies_of_a_round_on_one_shared_face_are_blended_together_without_extra_work() {
    let mut doc = plate_of_rounded_holes(5);
    let round = doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Fillet { .. })).unwrap().id;
    if let FeatureKind::Fillet { edges, radius, .. } = &mut doc.feature_mut(round).unwrap().kind {
        // the rim, on the plate's top
        *edges = vec![Position(Vec3::new(13.0, 10.0, 10.0))];
        *radius = "1".into();
    }
    super::FILLET_COPIES_BLENDED_TOGETHER.with(|c| c.set(0));
    super::FILLET_FIRST_COPIES_REDONE.with(|c| c.set(0));
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    assert_eq!(super::FILLET_COPIES_BLENDED_TOGETHER.with(Cell::get), 3, "the copies after the first copy, in one call with it");
    assert_eq!(super::FILLET_FIRST_COPIES_REDONE.with(Cell::get), 0);
    // every rim is rounded: the five holes' rims add a face each
    let faces = model.state().bodies[0].body.face_count();
    let holes_only = {
        let mut d = doc.clone();
        d.feature_mut(round).unwrap().suppressed = true;
        let mut m = Model::new();
        m.evaluate(&d);
        m.state().bodies[0].body.face_count()
    };
    assert_eq!(faces, holes_only + 5);
}

/// #6478: rim rounds of copies on one shared face, blended together, give the body the one-by-one
/// blends give: the same face count, the same volume within 1e-9 of it, and each copy's round
/// named by its history, at its own hole. The one-by-one body is the same design with
/// `blend_copies_together` off, which blends each copy on the body the last one left.
#[test]
fn copies_of_a_round_on_one_shared_face_blended_together_give_the_one_by_one_body() {
    let made = |together: bool| {
        let mut doc = plate_of_rounded_holes(5);
        let round = doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Fillet { .. })).unwrap().id;
        if let FeatureKind::Fillet { edges, radius, .. } = &mut doc.feature_mut(round).unwrap().kind {
            *edges = vec![Position(Vec3::new(13.0, 10.0, 10.0))];
            *radius = "1".into();
        }
        let pattern = doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Pattern { .. })).unwrap().id;
        if let FeatureKind::Pattern { blend_copies_together, .. } = &mut doc.feature_mut(pattern).unwrap().kind {
            *blend_copies_together = together;
        }
        super::FILLET_COPIES_BLENDED_TOGETHER.with(|c| c.set(0));
        let mut m = Model::new();
        m.evaluate(&doc);
        assert!(m.results.iter().all(|r| r.error.is_none()), "together {together}: {:?}", m.results);
        let joint = super::FILLET_COPIES_BLENDED_TOGETHER.with(Cell::get);
        let b = &m.state().bodies[0];
        let names = (*crate::naming::face_names(b)).clone();
        let centres = crate::naming::face_centres(b).unwrap();
        (b.body.face_count(), b.body.volume_at(1e-3).unwrap(), joint, names, centres, pattern, round)
    };
    let (faces_one, volume_one, joint_one, ..) = made(false);
    let (faces, volume, joint, names, centres, pattern, round) = made(true);
    assert_eq!(joint_one, 0, "off, each copy is blended on its own");
    assert_eq!(joint, 3, "on, the 3 copies after the first copy are blended in one call with it");
    assert_eq!(faces, faces_one, "the same faces");
    assert!((volume - volume_one).abs() <= 1e-9 * volume_one, "the same volume: {volume} against {volume_one}");
    assert!(!names.iter().any(|n| n.contains(":face:")), "every round is named by its history: {names:?}");
    for k in 1..5 {
        let copy = format!("@F{pattern}.{k}");
        let at = names.iter().position(|n| n.starts_with(&format!("F{pattern}:blend(")) && n.contains(&copy)).and_then(|i| centres.get(i).copied());
        let rim = Vec3::new(10.0 + 12.0 * f64::from(k), 10.0, 10.0);
        assert!(
            at.is_some_and(|c| (Vec3::new(c.x, c.y, 10.0) - rim).length() < 4.5),
            "copy {k}'s round (of {round}) at {at:?}, not at its rim: {names:?}"
        );
    }
}

/// #27889: copies whose joint call would pass the kernel more picks than one blend call takes
/// (1000) go one by one, and the shortcut sees that before it resolves a pick or blends a copy,
/// so no copy is blended twice. The limit is lowered for the test: 4 holes, the original and 3
/// copies, and the 2 copies after the first one pick over a limit of 1. Without the check the 2
/// were blended together (the kernel takes 2), and past the real limit the kernel refused them after the first copy's blend.
#[test]
fn copies_past_the_kernels_pick_limit_are_left_to_the_one_by_one_path_without_extra_work() {
    let doc = plate_of_rounded_holes(4);
    super::FILLET_COPIES_BLENDED_TOGETHER.with(|c| c.set(0));
    super::FILLET_FIRST_COPIES_REDONE.with(|c| c.set(0));
    super::KERNEL_MAX_PICKS_FOR_TESTS.with(|c| c.set(1));
    let mut model = Model::new();
    model.evaluate(&doc);
    super::KERNEL_MAX_PICKS_FOR_TESTS.with(|c| c.set(super::KERNEL_MAX_PICKS));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    assert_eq!(super::FILLET_COPIES_BLENDED_TOGETHER.with(Cell::get), 0);
    assert_eq!(super::FILLET_FIRST_COPIES_REDONE.with(Cell::get), 0);
}

/// #27889: a pattern saved before its copies' rounds were blended together (no
/// `blend_copies_together` in the file) blends them one by one, as it did, so the rounds keep the
/// names by place they were saved with (`F<pattern>:face:<k>`, the face's place in the body, which
/// a joint blend changes), and a later feature that picks one of them by that name works on the
/// same face. Here a Delete Face picks copy 2's round by its name, with its point put on copy 3's
/// round on purpose, so that only the name can take it to copy 2's: afterwards the floor of the
/// second copy's hole is sharp again and the other rounds are still there.
#[test]
fn an_older_patterns_copies_keep_their_names_by_place_for_a_later_pick() {
    let mut doc = plate_of_rounded_holes(5);
    let pattern = doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Pattern { .. })).unwrap().id;
    if let FeatureKind::Pattern { blend_copies_together, .. } = &mut doc.feature_mut(pattern).unwrap().kind {
        *blend_copies_together = false;
    }
    let near = |centres: &[Vec3], p: Vec3| centres.iter().any(|c| (*c - p).length() < 0.2);
    let (copy2, copy3) = (Vec3::new(34.0, 10.0, 3.9), Vec3::new(46.0, 10.0, 3.9));
    super::FILLET_COPIES_BLENDED_TOGETHER.with(|c| c.set(0));
    let mut m = Model::new();
    m.evaluate(&doc);
    assert_eq!(super::FILLET_COPIES_BLENDED_TOGETHER.with(Cell::get), 0, "an older pattern blends its copies one by one");
    let b = &m.state().bodies[0];
    let (names, centres) = ((*crate::naming::face_names(b)).clone(), crate::naming::face_centres(b).unwrap());
    let at = centres.iter().position(|c| (*c - copy2).length() < 0.2).expect("copy 2's round");
    let name = names[at].clone();
    // The name the one-by-one blends give copy 2's round on main: its place in the body. Blended
    // together, the round is made earlier and would be `face:2`, so a design saved on main would
    // pick another face.
    assert_eq!(name, format!("F{pattern}:face:6"), "copy 2's round keeps the name by place main gives it");
    let unround = FeatureKind::DeleteFace { faces: vec![crate::FacePick(copy3)], body: None, heal: true, grow: false };
    let unround = doc.add_feature(unround, Some("Unround")).unwrap();
    doc.feature_mut(unround).unwrap().face_names = vec![name.clone()];
    let mut m = Model::new();
    m.evaluate(&doc);
    assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    let centres = crate::naming::face_centres(&m.state().bodies[0]).unwrap();
    assert!(!near(&centres, copy2), "`{name}` took copy 2's round away");
    for k in [1.0, 3.0, 4.0] {
        assert!(near(&centres, Vec3::new(10.0 + 12.0 * k, 10.0, 3.9)), "copy {k}'s round is still there");
    }
}

/// #27889: a new pattern (`blend_copies_together`) blends its copies' rounds together, and an
/// older one, the same pattern without it, one by one; both build the same body.
#[test]
fn only_a_new_pattern_blends_its_copies_together_and_both_build_one_body() {
    let new = plate_of_rounded_holes(5);
    let mut old = new.clone();
    let pattern = old.features.iter().find(|f| matches!(f.kind, FeatureKind::Pattern { .. })).unwrap().id;
    if let FeatureKind::Pattern { blend_copies_together, .. } = &mut old.feature_mut(pattern).unwrap().kind {
        *blend_copies_together = false;
    }
    let run = |doc: &Document| {
        super::FILLET_COPIES_BLENDED_TOGETHER.with(|c| c.set(0));
        let mut m = Model::new();
        m.evaluate(doc);
        let b = &m.state().bodies[0];
        let v = (kernel::measure(&b.body).unwrap().volume * 1e6).round() as i64;
        ((b.body.face_count(), v), super::FILLET_COPIES_BLENDED_TOGETHER.with(Cell::get))
    };
    let ((new_shape, together), (old_shape, one_by_one)) = (run(&new), run(&old));
    assert_eq!((together, one_by_one), (3, 0));
    assert_eq!(new_shape, old_shape);
}

/// [`super::parallel_tapped_wall`] as it was before #28618, which read the extent of every
/// cylindrical face of a body from its mesh before testing it; and how many faces it read.
fn tapped_wall_before(st: &ModelState, entry: Vec3, inward: Vec3, radius: f64, reach: f64) -> (Vec<(f64, f64, Vec3)>, usize) {
    let tol = (radius * 1e-6).max(1e-6);
    let (mut walls, mut read): (Vec<(f64, f64, Vec3)>, usize) = (Vec::new(), 0);
    for body in &st.bodies {
        let far = super::more::exact_box(&body.body).map_or(f64::INFINITY, |b| (b.min - entry).len().max((b.max - entry).len()) + b.diagonal());
        if far.is_finite() && super::more::line_beyond_reach(body, entry, inward, radius * 1.01 + tol + 1e-3 + 2e-4 * far) {
            continue;
        }
        let mesh = body.mesh();
        for face in 0..body.body.face_count() {
            read += usize::from(matches!(kernel::face_surface(&body.body, face), Some(kernel::FaceSurface::Cylinder { .. })));
            let Some(c) = kernel::cylinder_face(&body.body, &mesh, face) else { continue };
            let offset = entry - c.axis_point;
            if !c.internal
                || (c.radius - radius).abs() > tol
                || c.axis.dot(inward).abs() < 1.0 - 1e-8
                || (offset - c.axis * offset.dot(c.axis)).len() > tol
            {
                continue;
            }
            let a = (c.axis_point + c.axis * c.start - entry).dot(inward);
            let b = (c.axis_point + c.axis * c.end - entry).dot(inward);
            let (lo, hi) = (a.min(b).max(0.0), a.max(b));
            let mid = (lo + hi) * 0.5;
            if hi > lo + 1e-9 && lo < reach - 1e-6 && !walls.iter().any(|(l, h, _)| (*l..=*h).contains(&mid)) {
                walls.push((lo, hi, entry + inward * mid + inward.any_perp() * radius));
            }
        }
    }
    walls.sort_by(|a, b| a.0.total_cmp(&b.0));
    (walls, read)
}

/// The walls' numbers as bits, to compare them exactly.
fn wall_bits(walls: &[(f64, f64, Vec3)]) -> Vec<[u64; 5]> {
    walls.iter().map(|(lo, hi, p)| [lo.to_bits(), hi.to_bits(), p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect()
}

/// A 120 x 120 x 10 plate with a 5 x 5 grid of holes through it, 22 mm apart, the `i`-th of
/// radius `radius(i)`; a 4 mm counterbore 3 mm deep over the first, and a pin of the first's
/// radius standing on its axis below the plate. The model, and each hole's centre and radius.
fn holed_plate_sized(radius: impl Fn(usize) -> f64) -> (Model, Vec<(Vec3, f64)>) {
    let mut doc = Document::new("holed plate");
    block(&mut doc, "Plate", Vec3::ZERO, [120.0, 120.0, 10.0]);
    let at = |i: usize| Vec3::new(16.0 + 22.0 * (i % 5) as f64, 16.0 + 22.0 * (i / 5) as f64, 0.0);
    let holes: Vec<(Vec3, f64)> = (0..25).map(|i| (at(i), radius(i))).collect();
    for &(c, r) in &holes {
        doc.add_feature(cutter(c - Vec3::Z, r, 12.0), None).unwrap();
    }
    doc.add_feature(cutter(holes[0].0 + Vec3::Z * 7.0, 4.0, 4.0), None).unwrap();
    shaft(&mut doc, "Pin", holes[0].0 - Vec3::Z * 30.0, holes[0].1, 20.0);
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    (model, holes)
}

/// A tapped hole reads from the mesh only the faces on its own axis and of its own radius: it
/// read every cylindrical face of the body, each a scan of all the body's triangles, so a part
/// with many holes took a time growing with the square of their number (#28618).
#[test]
fn a_tapped_wall_reads_only_the_faces_on_its_axis() {
    let (model, holes) = holed_plate_sized(|_| 2.5);
    let st = model.state();
    let (mut before, mut after) = (0, 0);
    for &(c, r) in &holes {
        let (entry, inward) = (c + Vec3::Z * 10.0, -Vec3::Z);
        let (walls, work) = measure(|| super::parallel_tapped_wall(&st, entry, inward, r, 10.0));
        let (old, read) = tapped_wall_before(&st, entry, inward, r, 10.0);
        assert_eq!(wall_bits(&walls), wall_bits(&old), "the hole at {c:?}");
        assert!(!walls.is_empty(), "the hole at {c:?} finds its wall");
        assert!(work.tapped_wall_faces <= 3, "the hole at {c:?} read {} faces", work.tapped_wall_faces);
        before += read;
        after += work.tapped_wall_faces;
    }
    println!("tapped wall, 25 holes: {before} faces read from the mesh before, {after} now");
    assert!(before >= 10 * after, "{before} faces read before, {after} now");
}

/// The walls found are the ones found before, within projection round-off and in the same order, for holes of
/// several sizes asked with their own radius and sizes a tolerance off, entries on the axes and
/// a tolerance off them, tilted and reversed directions, short reaches, random lines, and
/// numbers that are not finite.
#[test]
fn a_tapped_wall_is_found_as_before() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let sizes: Vec<f64> = (0..25).map(|_| [2.0, 2.5, 3.0][(next() * 3.0) as usize]).collect();
    let (model, holes) = holed_plate_sized(|i| sizes[i]);
    let st = model.state();
    let mut asks: Vec<(Vec3, Vec3, f64, f64)> = Vec::new();
    for &(c, r) in &holes {
        let tol = (r * 1e-6).max(1e-6);
        let top = c + Vec3::Z * 10.0;
        for radius in [r, r + tol, r - tol, r + 2.0 * tol, r * (1.0 + 1e-6), 4.0] {
            asks.push((top, -Vec3::Z, radius, 10.0));
        }
        for off in [tol, 2.0 * tol, 0.5 * tol] {
            asks.push((top + Vec3::X * off, -Vec3::Z, r, 10.0));
        }
        for tilt in [1e-5, 1e-4, 2e-4, 1e-3] {
            let d = Vec3::new(tilt, 0.0, -1.0);
            asks.push((top, d * (1.0 / d.len()), r, 10.0));
        }
        asks.push((c, Vec3::Z, r, 10.0));
        asks.push((c - Vec3::Z * 30.0, Vec3::Z, r, 50.0));
        for reach in [0.0, 1e-6, 3.0, f64::INFINITY] {
            asks.push((top, -Vec3::Z, r, reach));
        }
    }
    for _ in 0..200 {
        let entry = Vec3::new(next() * 130.0 - 5.0, next() * 130.0 - 5.0, next() * 50.0 - 30.0);
        let inward = [Vec3::Z, -Vec3::Z, Vec3::X, -Vec3::Y][(next() * 4.0) as usize];
        asks.push((entry, inward, [2.0, 2.5, 3.0, 4.0][(next() * 4.0) as usize], next() * 20.0));
    }
    let (c, r) = holes[0];
    for (entry, inward, radius, reach) in [
        (Vec3::new(f64::NAN, c.y, 10.0), -Vec3::Z, r, 10.0),
        (c + Vec3::Z * 10.0, Vec3::new(0.0, 0.0, f64::NAN), r, 10.0),
        (c + Vec3::Z * 10.0, -Vec3::Z, f64::NAN, 10.0),
        (c + Vec3::Z * 10.0, -Vec3::Z, f64::INFINITY, 10.0),
        (c + Vec3::Z * 10.0, -Vec3::Z, r, f64::NAN),
        (Vec3::new(1e300, c.y, 10.0), -Vec3::Z, r, 10.0),
        (c + Vec3::Z * 10.0, Vec3::ZERO, r, 10.0),
    ] {
        asks.push((entry, inward, radius, reach));
    }
    let mut found = 0;
    for (entry, inward, radius, reach) in asks {
        let walls = super::parallel_tapped_wall(&st, entry, inward, radius, reach);
        let (old, _) = tapped_wall_before(&st, entry, inward, radius, reach);
        assert_eq!(walls.len(), old.len(), "at {entry:?} along {inward:?}, radius {radius}, reach {reach}");
        for ((lo, hi, p), (old_lo, old_hi, old_p)) in walls.iter().zip(&old) {
            // The fixture's rims are planar, so tessellation introduces no axial
            // approximation. It does round their coordinates and the subsequent
            // subtract/dot/reconstruct operations. Bound 32 rounded operations by
            // gamma(32) < 64*EPSILON, allowing another factor two for both paths.
            // Use the fixture's 120 mm span as well as the entry's magnitude to
            // cover cancellation (notably the exact 10 - 7 = 3 mm counterbore).
            let bound = 128.0 * f64::EPSILON * (120.0 + entry.length());
            for (a, b) in [(*lo, *old_lo), (*hi, *old_hi), (p.x, old_p.x), (p.y, old_p.y), (p.z, old_p.z)] {
                if a.is_finite() && b.is_finite() {
                    assert!((a - b).abs() <= bound, "{a} versus {b}, bound {bound}, at {entry:?}");
                } else {
                    // Hostile inputs retain exactly the same non-finite result.
                    assert_eq!(a.to_bits(), b.to_bits());
                }
            }
        }
        found += walls.len();
    }
    assert!(found > 100, "the asks find walls ({found})");
}

/// A plate occupies z = 0..10; the first bore's counterbore occupies z = 7..10.
/// Thus its radius-2 cylindrical wall starts 3 mm below z=10 and ends 10 mm below.
/// Removing that face's reference triangles simulates a tessellation omitting the narrow
/// wall: the old mesh query loses it, while its B-rep extent must remain exactly [3, 10].
/// Match the cylinder radius with the production query's tolerance: the Boolean
/// surface frame can round the nominal radius, so bit equality can leave its triangles.
#[test]
fn tapped_wall_extent_ignores_reference_triangles() {
    let (model, holes) = holed_plate_sized(|_| 2.0);
    let mut st = (*model.state()).clone();
    let (centre, radius) = holes[0];
    let entry = centre + Vec3::Z * 10.0;
    let expected = super::parallel_tapped_wall(&st, entry, -Vec3::Z, radius, 10.0);
    assert_eq!(expected.len(), 1);
    assert_eq!((expected[0].0, expected[0].1), (3.0, 10.0));
    for body in &mut st.bodies {
        let mut mesh = (*body.mesh()).clone();
        let keep: Vec<bool> = mesh
            .tri_face
            .iter()
            .map(|&face| {
                !matches!(kernel::face_surface(&body.body, face as usize),
                Some(kernel::FaceSurface::Cylinder { radius: r, .. }) if (r - radius).abs() <= radius * 1e-6)
            })
            .collect();
        mesh.triangles = mesh.triangles.into_iter().zip(&keep).filter_map(|(t, keep)| keep.then_some(t)).collect();
        mesh.tri_face = mesh.tri_face.into_iter().zip(&keep).filter_map(|(f, keep)| keep.then_some(f)).collect();
        body.mesh = Arc::new(std::sync::OnceLock::from(Arc::new(mesh)));
    }
    assert_eq!(wall_bits(&super::parallel_tapped_wall(&st, entry, -Vec3::Z, radius, 10.0)), wall_bits(&expected));
    assert!(tapped_wall_before(&st, entry, -Vec3::Z, radius, 10.0).0.is_empty());
}

/// #28620: the placement-only proof (`placement_local_feature`, run at the end of every
/// evaluation) takes each body's component from the features' component table instead of
/// searching the timeline for every body of every state.
mod placement_component_table {
    use super::*;
    use crate::eval::placement_reuse::{
        Diffs, Owners, body_component, face_names_owned_by, modified_or_created_bodies_owned_by, placement_local_feature, placement_local_feature_in,
    };

    /// The features' component table the evaluation passes to the proof.
    fn table(doc: &Document) -> std::collections::HashMap<u64, u64> {
        crate::eval::ComponentDigests::of(doc).feature_component
    }

    /// The proof of a box without attachments or participants before the table, kept as the
    /// reference: a new body is local; a cut checks every body of its default scope, each owner
    /// found by searching the timeline.
    fn searched_box_proof(doc: &Document, st: &ModelState, f: &Feature) -> bool {
        let FeatureKind::Box { operation, .. } = &f.kind else { panic!("a box") };
        *operation == Operation::NewBody
            || st.bodies.iter().filter(|b| b.in_default_scope(f)).all(|b| b.component == f.component && doc.model_body_component(b) == f.component)
    }

    /// The proof of each feature of `doc` with the table and with the reference, and the timeline
    /// searches each made.
    fn proofs(doc: &Document) -> ((Vec<bool>, usize), (Vec<bool>, usize)) {
        let mut model = Model::new();
        model.evaluate(doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
        let components = table(doc);
        let empty = ModelState::default();
        let run = |proof: &dyn Fn(&Feature, &ModelState, &ModelState) -> bool| {
            let mut found = Vec::new();
            let searches = counted(|| {
                let mut prev = &empty;
                for (f, r) in doc.features.iter().zip(&model.results) {
                    let after: &ModelState = &r.state;
                    found.push(proof(f, prev, after));
                    prev = after;
                }
            })
            .feature_searches;
            (found, searches)
        };
        let table_proof = run(&|f, before, after| placement_local_feature(doc, f, before, after, &components));
        let searched = run(&|f, before, _| searched_box_proof(doc, before, f));
        assert_eq!(model.placement_local, table_proof.0.iter().all(|&ok| ok));
        (table_proof, searched)
    }

    #[test]
    fn the_proof_holds_as_before_without_searching_the_timeline_for_each_body() {
        for n in [4, 24] {
            let mut doc = Document::new("blocks");
            blocks_with_cuts(&mut doc, 0, n, n);
            let ((found, searches), (expected, before)) = proofs(&doc);
            assert_eq!(found, expected, "{n} blocks");
            assert!(found.iter().all(|&ok| ok), "{n} blocks: every box is local to its part");
            // Each cut looked up each block's owner in the timeline; the table needs no search.
            assert_eq!(before, n * n, "{n} blocks");
            assert_eq!(searches, 0, "{n} blocks");
        }
    }

    #[test]
    fn the_proof_holds_as_before_with_parts_and_a_moved_body() {
        let mut doc = Document::new("parts");
        let a = doc.add_component(Some("A"), 0).unwrap();
        let b = doc.add_component(Some("B"), 0).unwrap();
        blocks_with_cuts(&mut doc, a, 5, 3);
        blocks_with_cuts(&mut doc, b, 4, 2);
        blocks_with_cuts(&mut doc, 0, 3, 2);
        let ((found, _), (expected, _)) = proofs(&doc);
        assert_eq!(found, expected);
        // A block of A that no cut reaches, recorded as B's: its owner comes from the record.
        let mut model = Model::new();
        model.evaluate(&doc);
        let moved = model.state().bodies.iter().rev().find(|body| body.component == a).unwrap().name.clone();
        doc.body_components.insert(moved, b);
        let ((found, _), (expected, _)) = proofs(&doc);
        assert_eq!(found, expected);
    }

    /// A box that makes a new body of its own at `x` along the row of part `comp`.
    fn lone_block(doc: &mut Document, comp: u64, x: f64) -> u64 {
        let kind = FeatureKind::Box {
            corner: point_expr(Vec3::new(x, 100.0 * comp as f64, 0.0)),
            length: "10".into(),
            width: "10".into(),
            height: "4".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        let id = doc.add_feature(kind, None).unwrap();
        doc.feature_mut(id).unwrap().component = comp;
        id
    }

    /// A hole of `diameter` on the top face of the block at `(x, y)` of part `comp`'s row, that
    /// face's stored name taken from `st`; `None` when `st` names no face there.
    fn face_hole(doc: &mut Document, st: &ModelState, comp: u64, x: f64, y: f64) -> Option<u64> {
        let top = Vec3::new(x, y, 4.0);
        let name = crate::naming::face_names_at(st, &[top]).pop().filter(|n| !n.is_empty())?;
        let id = doc.add_feature(hole(top, -Vec3::Z, 2.0), None).ok()?;
        let f = doc.feature_mut(id).unwrap();
        f.face_names = vec![name];
        f.component = comp;
        Some(id)
    }

    /// #33257: a command at the end of a design keeps every feature before it, so the proof that
    /// the design is placement-only must not look over every body again for the features before
    /// it: each hole on a named face looked for the body with that face among all of them, and
    /// each Fillet, Shell or Pattern compared the bodies before and after it, features x bodies, a
    /// second of every `sketch.create` in a design of 700 bodies.
    #[test]
    fn a_feature_added_at_the_end_does_not_send_the_proof_over_every_body_again() {
        for n in [8usize, 24] {
            let mut doc = Document::new("blocks");
            for k in 0..n {
                block(&mut doc, &format!("B{k}"), Vec3::new(20.0 * k as f64, 0.0, 0.0), [10.0, 10.0, 4.0]);
            }
            let mut model = Model::new();
            model.evaluate(&doc);
            let state = model.state();
            for k in 0..n {
                let id = face_hole(&mut doc, &state, 0, 20.0 * k as f64 + 5.0, 5.0).expect("the top face has a name");
                doc.feature_mut(id).unwrap().participants = vec![format!("B{k}")];
            }
            let first = counted(|| model.evaluate(&doc));
            assert!(model.results.iter().all(|r| r.error.is_none()), "{n} blocks: {:?}", model.results.iter().find(|r| r.error.is_some()));
            assert!(model.placement_local, "{n} blocks");
            // Each hole looks the body of its face's name up among the n.
            assert_eq!(first.placement_body_walks, n * n, "{n} blocks");
            lone_block(&mut doc, 0, -20.0);
            let work = counted(|| model.evaluate(&doc));
            assert_eq!(model.last_recomputed, 1, "{n} blocks");
            assert!(model.placement_local, "{n} blocks");
            assert_eq!(work.placement_body_walks, 0, "{n} blocks: the holes before the new block are as they were");
            // And again with nothing new at all.
            let work = counted(|| model.evaluate(&doc));
            assert!(model.placement_local, "{n} blocks");
            assert_eq!(work.placement_body_walks, 0, "{n} blocks, evaluated again");
        }
    }

    /// [`Owners`]'s `owned` as it was before the kept lookups (e6ac67a307d): the body's own part
    /// and the part its feature or record puts it in.
    fn old_owned(doc: &Document, comps: &std::collections::HashMap<u64, u64>, b: &ModelBody, own: u64) -> bool {
        b.component == own && body_component(doc, comps, b) == own
    }

    /// `modified_or_created_bodies_owned_by` as it was before the kept diffs (e6ac67a307d): both
    /// states' bodies indexed by name and compared, every time. The reference the new one is held to.
    fn old_modified_or_created(
        doc: &Document,
        comps: &std::collections::HashMap<u64, u64>,
        before: &ModelState,
        after: &ModelState,
        own: u64,
        require_any: bool,
    ) -> bool {
        let own_body = |b: &ModelBody| old_owned(doc, comps, b, own);
        let before_by_name: std::collections::HashMap<&str, &ModelBody> = before.bodies.iter().map(|b| (b.name.as_str(), b)).collect();
        let after_by_name: std::collections::HashMap<&str, &ModelBody> = after.bodies.iter().map(|b| (b.name.as_str(), b)).collect();
        if before_by_name.len() != before.bodies.len() || after_by_name.len() != after.bodies.len() {
            return false;
        }
        let mut any = false;
        for old in &before.bodies {
            match after_by_name.get(old.name.as_str()) {
                Some(now) if now.body.same(&old.body) => {}
                Some(now) => {
                    any = true;
                    if !own_body(old) || !own_body(now) {
                        return false;
                    }
                }
                None => {
                    any = true;
                    if !own_body(old) {
                        return false;
                    }
                }
            }
        }
        for now in &after.bodies {
            if !before_by_name.contains_key(now.name.as_str()) {
                any = true;
                if !own_body(now) {
                    return false;
                }
            }
        }
        !require_any || any
    }

    /// `face_names_owned_by` as it was before the kept lookups (e6ac67a307d).
    fn old_face_names(doc: &Document, comps: &std::collections::HashMap<u64, u64>, st: &ModelState, f: &Feature, own: u64) -> bool {
        f.face_names.iter().filter(|n| !n.is_empty()).all(|n| crate::name_lookup::face_body(st, n).is_some_and(|b| old_owned(doc, comps, b, own)))
    }

    /// A feature of `kind` on the block `k` of part `p`'s row, in that part; `None` when `kind` does
    /// not read as a feature.
    fn extra_feature(doc: &mut Document, kind: usize, p: u64, k: usize, holes: &[u64]) -> Option<u64> {
        let (x, y) = (20.0 * k as f64, 100.0 * p as f64);
        let json = |v: serde_json::Value| serde_json::from_value::<FeatureKind>(v).ok();
        let kind = match kind {
            // A round, a chamfer and a shell of no named body: the bodies they changed are the proof's.
            0 => Some(FeatureKind::Fillet {
                faces: Vec::new(),
                edges: vec![Position(Vec3::new(x + 10.0, y + 5.0, 4.0))],
                radius: "1".into(),
                body: None,
                style: Default::default(),
                fit: Default::default(),
                corner: Default::default(),
                setbacks: Vec::new(),
                turn: Default::default(),
                tangent_chain: false,
                edge_radii: Vec::new(),
                overflow: crate::FilletOverflow::RollPast,
            }),
            1 => json(serde_json::json!({"type": "chamfer", "edges": [[x + 10.0, y + 5.0, 4.0]], "distance": "0.5"})),
            2 => json(serde_json::json!({"type": "shell", "faces": [[x + 5.0, y + 5.0, 4.0]], "thickness": "1"})),
            3 => {
                let hole = *holes.last()?;
                json(serde_json::json!({"type": "pattern", "features": [hole], "bodies": [],
                    "pattern": {"type": "circular", "angle": "360 deg", "axis": [0.0, 0.0, 1.0], "count": "3", "origin": [0.0, -40.0, 0.0]}}))
            }
            _ => {
                let hole = *holes.last()?;
                let plane = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "YZ".into() }), distance: "3 mm".into() };
                Some(FeatureKind::Mirror { features: vec![FeatureId(hole)], plane, bodies: Vec::new(), combine: false, placements: Vec::new() })
            }
        }?;
        let id = doc.add_feature(kind, None).ok()?;
        doc.feature_mut(id)?.component = p;
        Some(id)
    }

    /// The proof of each feature over `model`'s results, three ways, held to the same answers: what
    /// the evaluation kept, nothing kept, and the helpers the kept lookups replaced as they were
    /// before them. `None` when a feature failed (nothing is proved of those). The kept way looks
    /// over no body when the evaluation found every feature local.
    fn check_proof(doc: &Document, model: &Model, label: &str) -> Option<bool> {
        if model.results.iter().any(|r| r.error.is_some() || r.skipped || r.stale || r.unkept) {
            return None;
        }
        let components = table(doc);
        let owners = Owners::new(&components, model.placement_diffs.clone());
        let mut prev = model.empty.clone();
        let mut kept = Vec::new();
        let walks = counted(|| {
            for (f, r) in doc.features.iter().zip(&model.results) {
                owners.at(&prev, &r.state);
                kept.push(placement_local_feature_in(doc, f, &prev, &r.state, &owners));
                prev = r.state.clone();
            }
        })
        .placement_body_walks;
        let mut prev = &*model.empty;
        let mut worked_out = Vec::new();
        for (f, r) in doc.features.iter().zip(&model.results) {
            worked_out.push(placement_local_feature(doc, f, prev, &r.state, &components));
            prev = &r.state;
        }
        assert_eq!(kept, worked_out, "{label}");
        // The two helpers, held to their old selves: with the kept lookups and without.
        let plain = Owners::plain(&components);
        let mut prev = model.empty.clone();
        for (f, r) in doc.features.iter().zip(&model.results) {
            let own = f.component;
            for owners in [&owners, &plain] {
                owners.at(&prev, &r.state);
                for require_any in [false, true] {
                    assert_eq!(
                        modified_or_created_bodies_owned_by(doc, owners, &prev, &r.state, own, require_any),
                        old_modified_or_created(doc, &components, &prev, &r.state, own, require_any),
                        "{label}: feature {} bodies, require_any {require_any}",
                        f.id
                    );
                }
                assert_eq!(
                    face_names_owned_by(doc, owners, &prev, f, own),
                    old_face_names(doc, &components, &prev, f, own),
                    "{label}: feature {} face names",
                    f.id
                );
            }
            prev = r.state.clone();
        }
        let all = kept.iter().all(|&ok| ok);
        if model.placement_local {
            assert!(all, "{label}: the evaluation found every feature local");
            assert_eq!(walks, 0, "{label}: nothing is looked over again");
        }
        Some(all)
    }

    /// The proof kept from one evaluation to the next is the proof worked out afresh, after any
    /// run of edits: blocks, cuts, holes on a named face, rounds, chamfers, shells, patterns and
    /// mirrors added; the last or a middle feature deleted; two swapped; one renamed, suppressed,
    /// changed or moved to another part; a body moved to another part; and an edit undone, its
    /// states coming back from the cache.
    #[test]
    fn the_proof_kept_across_edits_is_the_proof_worked_out_again() {
        let mut x: u64 = 0x5eed_3325_7aaa_0001;
        let mut next = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % n as u64) as usize
        };
        let (mut local, mut not_local, mut compared, mut disagree, mut refused) = (0, 0, 0, 0, 0);
        let mut added = [0usize; 5];
        for run in 0..10 {
            let mut doc = Document::new("edits");
            let a = doc.add_component(Some("A"), 0).unwrap();
            let b = doc.add_component(Some("B"), 0).unwrap();
            let parts = [0, a, b];
            for &p in &parts {
                blocks_with_cuts(&mut doc, p, 3, 2);
            }
            let mut model = Model::new();
            model.evaluate(&doc);
            let mut holes: Vec<u64> = Vec::new();
            let mut history: Vec<Document> = Vec::new();
            for step in 0..40 {
                history.push(doc.clone());
                let edit = next(21);
                let mut made = None;
                match edit {
                    0 | 1 => {
                        lone_block(&mut doc, parts[next(3)], 400.0 + 20.0 * step as f64);
                    }
                    2 => {
                        let p = parts[next(3)];
                        let kind = FeatureKind::Box {
                            corner: point_expr(Vec3::new(20.0 * next(3) as f64 + 4.0, 100.0 * p as f64 + 4.0, -1.0)),
                            length: "2".into(),
                            width: "2".into(),
                            height: "6".into(),
                            operation: Operation::Cut,
                            centred: false,
                            turn: None,
                        };
                        let id = doc.add_feature(kind, None).unwrap();
                        doc.feature_mut(id).unwrap().component = p;
                    }
                    3 | 4 => {
                        let p = parts[next(3)];
                        let st = model.state();
                        holes.extend(face_hole(&mut doc, &st, p, 20.0 * next(3) as f64 + 8.0, 100.0 * p as f64 + 8.0));
                    }
                    5 if doc.features.len() > 4 => {
                        doc.features.pop();
                    }
                    6 => {
                        let i = next(doc.features.len());
                        if let FeatureKind::Box { height, .. } = &mut doc.features[i].kind {
                            *height = format!("{}", 3 + next(4)).into();
                        }
                    }
                    7 => {
                        let i = next(doc.features.len());
                        doc.features[i].component = parts[next(3)];
                    }
                    8 => {
                        let state = model.state();
                        if let Some(body) = state.bodies.get(next(state.bodies.len().max(1))).map(|b| b.name.clone()) {
                            doc.body_components.insert(body, parts[next(3)]);
                        }
                    }
                    9..=13 => {
                        let kind = edit - 9;
                        holes.retain(|id| doc.feature(*id).is_some());
                        if extra_feature(&mut doc, kind, parts[next(3)], next(3), &holes).is_some() {
                            made = Some(kind);
                        }
                    }
                    14 if doc.features.len() > 6 => {
                        // A middle feature deleted.
                        let id = doc.features[doc.features.len() / 2].id;
                        let _ = doc.delete_feature(id);
                    }
                    15 if doc.features.len() > 6 => {
                        let i = next(doc.features.len() - 1);
                        doc.features.swap(i, i + 1);
                    }
                    16 => {
                        let i = next(doc.features.len());
                        doc.features[i].name = format!("Renamed {step}");
                    }
                    17 | 18 => {
                        let i = next(doc.features.len());
                        doc.features[i].suppressed = !doc.features[i].suppressed;
                    }
                    _ => {
                        // An edit undone: the states before it come back from the cache.
                        if history.len() > 1 {
                            history.pop();
                            doc = history.pop().unwrap();
                        }
                    }
                }
                model.evaluate(&doc);
                let label = format!("run {run} step {step} edit {edit}");
                let Some(all) = check_proof(&doc, &model, &label) else {
                    // A feature failed (a round with nothing to round, a shell of nothing): the edit is
                    // taken back, and the next one starts from a design that evaluates.
                    doc = history.pop().unwrap();
                    model.evaluate(&doc);
                    refused += 1;
                    continue;
                };
                if let Some(kind) = made {
                    added[kind] += 1;
                }
                if model.placement_local != all {
                    disagree += 1;
                    eprintln!("DISAGREE {label}: the evaluation says {}, the results say {all}", model.placement_local);
                }
                compared += 1;
                if all {
                    local += 1;
                } else {
                    not_local += 1;
                }
            }
        }
        eprintln!("compared {compared}, local {local}, not {not_local}, disagree {disagree}, refused {refused}, added {added:?}");
        assert!(compared > 150 && local > 20 && not_local > 20, "{compared} compared, {local} local, {not_local} not: the edits cover both answers");
    }

    #[test]
    fn the_table_finds_the_owner_the_timeline_search_finds() {
        let mut doc = Document::new("owners");
        let a = doc.add_component(Some("A"), 0).unwrap();
        let b = doc.add_component(Some("B"), 0).unwrap();
        blocks_with_cuts(&mut doc, a, 3, 1);
        blocks_with_cuts(&mut doc, b, 2, 1);
        blocks_with_cuts(&mut doc, 0, 2, 1);
        // A second feature with the first one's id, in another part: both find the first.
        let first = doc.features[0].clone();
        let mut twin = first.clone();
        twin.component = if first.component == b { a } else { b };
        doc.features.push(twin);
        doc.body_components.insert("Moved".into(), b);
        let components = table(&doc);
        let mut ids: Vec<u64> = doc.features.iter().map(|f| f.id).collect();
        // Ids no feature has: the root's.
        ids.extend([0, 123_456, u64::MAX]);
        let parts = [0, a, b, 999];
        let names = ["Moved", "Body1", "Other"];
        let solid = kernel::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let mut x: u64 = 0x2862_0d0c_4a1e_5eed;
        let mut next = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % n as u64) as usize
        };
        for _ in 0..2000 {
            let mut body = ModelBody::new(names[next(names.len())].into(), solid.clone(), ids[next(ids.len())]);
            body.component = parts[next(parts.len())];
            body.transferred = next(4) == 0;
            body.source_name = (next(4) == 0).then(|| "Source".to_string());
            let expected = doc.model_body_component(&body);
            assert_eq!(
                body_component(&doc, &components, &body),
                expected,
                "{} {} {} {:?}",
                body.name,
                body.feature,
                body.transferred,
                body.source_name
            );
        }
        let twin_made = ModelBody::new("Other".into(), solid, first.id);
        assert_eq!(body_component(&doc, &components, &twin_made), first.component, "the first feature of an id");
    }

    /// #33257: what the proof costs for a design of many bodies, by kind of feature.
    #[test]
    #[ignore = "bench: prints the proof's time by kind of feature"]
    fn bench_33257_placement_proof_time() {
        let n = 350;
        let mut doc = Document::new("blocks and holes");
        for k in 0..n {
            block(&mut doc, &format!("B{k}"), Vec3::new(40.0 * (k % 30) as f64, 40.0 * (k / 30) as f64, 0.0), [20.0, 20.0, 6.0]);
        }
        let mut holes = Vec::new();
        for k in 0..n {
            let x = 40.0 * (k % 30) as f64 + 10.0;
            let y = 40.0 * (k / 30) as f64 + 10.0;
            let id = doc.add_feature(hole(Vec3::new(x, y, 6.0), -Vec3::Z, 4.0), None).unwrap();
            doc.feature_mut(id).unwrap().participants = vec![format!("B{k}")];
            holes.push(id);
        }
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()).map(|r| &r.error));
        assert!(model.placement_local);
        let time = |label: &str, doc: &Document| {
            let components = table(doc);
            let empty = ModelState::default();
            let t = std::time::Instant::now();
            let mut prev = &empty;
            let mut ok = 0;
            for (f, r) in doc.features.iter().zip(&model.results) {
                ok += usize::from(placement_local_feature(doc, f, prev, &r.state, &components));
                prev = &r.state;
            }
            let plain = t.elapsed().as_secs_f64() * 1e3;
            // The pass the evaluation makes: first with nothing kept, then with what that kept.
            let mut kept = Diffs::default();
            let mut passes = Vec::new();
            for _ in 0..2 {
                let t = std::time::Instant::now();
                let owners = Owners::new(&components, kept);
                let mut prev = model.empty.clone();
                for (f, r) in doc.features.iter().zip(&model.results) {
                    owners.at(&prev, &r.state);
                    placement_local_feature_in(doc, f, &prev, &r.state, &owners);
                    prev = r.state.clone();
                }
                kept = owners.finish();
                passes.push(t.elapsed().as_secs_f64() * 1e3);
            }
            println!(
                "{label}: {} features ({ok} local): {plain:.1} ms from nothing, {:.1} ms the first evaluation, {:.1} ms the next with it kept",
                doc.features.len(),
                passes[0],
                passes[1]
            );
        };
        time("blocks + holes naming their body", &doc);
        let mut named = doc.clone();
        let state = model.state();
        for (k, id) in holes.iter().enumerate() {
            let body = state.body(&format!("B{k}")).unwrap();
            let face = crate::naming::face_names(body)[0].clone();
            named.feature_mut(*id).unwrap().face_names = vec![face];
        }
        time("same, each hole with the name of a face of its body", &named);
    }

    /// The timeline searches of the proof, for the table and before it, on designs of n blocks
    /// and n cuts in one part.
    #[test]
    #[ignore = "bench: prints the proof's timeline searches"]
    fn bench_28620_placement_proof_searches() {
        println!("| blocks and cuts | before | after |");
        println!("|---:|---:|---:|");
        for n in [8, 32, 96] {
            let mut doc = Document::new("blocks");
            blocks_with_cuts(&mut doc, 0, n, n);
            let ((found, after), (expected, before)) = proofs(&doc);
            assert_eq!(found, expected);
            println!("| {n} | {before} | {after} |");
        }
    }
}

/// At Normal display quality a body's display plan is planned at the reference mesh's own
/// tolerance, so [`ModelBody::plan_mesh_at`] takes [`ModelBody::mesh`] when it is made rather than
/// evaluating the same plan a second time (#28219). These tests hold the function as it was
/// ([`old_plan_mesh_at`]) as the reference: the same meshes to the bit at every level, whichever
/// of the two meshes is asked for first, and one evaluation fewer at Normal.
mod plan_mesh_once_tests {
    use super::*;
    use crate::display_quality::DisplayQuality;
    use crate::eval::placed_mesh::PlacedMesh;
    use solidcraft_geom::Mesh;
    use solidcraft_kernel::Body;

    /// [`ModelBody::plan_mesh_at`] before #28219, what its cell was filled with: a placed copy's
    /// definition's plan mesh moved, else this body's plan evaluated.
    fn old_plan_mesh_at(mb: &ModelBody, q: DisplayQuality) -> Option<Arc<Mesh>> {
        match mb.mesh_placement.as_deref() {
            Some(placed) => placed.plan_mesh(q, &mb.name),
            None => mb.display_plan_at(q).and_then(|plan| mb.body.mesh_of(&plan).ok()).map(Arc::new),
        }
    }

    /// Every number of `m` by its bits, every index and flag, with the lengths between.
    fn bits(m: &Mesh) -> Vec<u64> {
        let mut out = vec![m.positions.len() as u64];
        for p in &m.positions {
            out.extend([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
        }
        out.push(m.normals.len() as u64);
        for n in &m.normals {
            out.extend([n.x.to_bits(), n.y.to_bits(), n.z.to_bits()]);
        }
        out.push(m.triangles.len() as u64);
        out.extend(m.triangles.iter().flatten().map(|i| u64::from(*i)));
        out.push(m.tri_face.len() as u64);
        out.extend(m.tri_face.iter().map(|f| u64::from(*f)));
        out.push(m.edges.len() as u64);
        for edge in &m.edges {
            out.push(edge.len() as u64);
            for p in edge {
                out.extend([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
            }
        }
        out.push(u64::from(m.display_only_edges));
        for flags in [&m.seams, &m.smooth_edges, &m.sharp_edges] {
            out.push(flags.len() as u64);
            out.extend(flags.iter().map(|f| u64::from(*f)));
        }
        out.push(m.edge_faces.len() as u64);
        for faces in &m.edge_faces {
            out.push(faces.len() as u64);
            out.extend(faces.iter().map(|f| u64::from(*f)));
        }
        out
    }

    fn same(a: &Option<Arc<Mesh>>, b: &Option<Arc<Mesh>>) -> bool {
        a.as_deref().map(bits) == b.as_deref().map(bits)
    }

    /// xorshift64*: numbers in [0, 1) from a fixed seed.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
        }

        fn between(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.next()
        }
    }

    /// Solids of every kind of face the planner meets (planes, cylinders, spheres, tori), from well
    /// under a millimetre (where the chord tolerance is its 1 µm floor at Normal) to metres, and
    /// `random` more from a fixed seed.
    fn bodies(seed: u64, random: usize) -> Vec<(String, Body)> {
        let mut out = vec![
            ("tiny box".to_string(), kernel::box_solid(Vec3::ZERO, Vec3::new(0.1, 0.2, 0.05)).unwrap()),
            ("tiny cylinder".to_string(), kernel::cylinder(Vec3::ZERO, Vec3::Z, 0.1, 0.2).unwrap()),
            ("cylinder".to_string(), kernel::cylinder(Vec3::ZERO, Vec3::Z, 20.0, 50.0).unwrap()),
            ("sphere".to_string(), kernel::sphere(Vec3::new(3.0, -2.0, 1.0), 37.5).unwrap()),
            ("large torus".to_string(), kernel::torus(Vec3::ZERO, 1500.0, 200.0).unwrap()),
        ];
        let mut rng = Rng(seed);
        for i in 0..random {
            let at = Vec3::new(rng.between(-100.0, 100.0), rng.between(-100.0, 100.0), rng.between(-100.0, 100.0));
            let scale = 10f64.det_powf(rng.between(-1.0, 3.0));
            let body = match i % 4 {
                0 => {
                    kernel::box_solid(at, at + Vec3::new(scale * rng.between(0.2, 1.0), scale * rng.between(0.2, 1.0), scale * rng.between(0.2, 1.0)))
                }
                1 => {
                    let axis = Vec3::new(rng.between(-1.0, 1.0), rng.between(-1.0, 1.0), rng.between(0.3, 1.0));
                    let axis = axis * (1.0 / (axis.x * axis.x + axis.y * axis.y + axis.z * axis.z).sqrt());
                    kernel::cylinder(at, axis, scale * rng.between(0.1, 0.5), scale * rng.between(0.2, 1.0))
                }
                2 => kernel::sphere(at, scale * rng.between(0.2, 0.5)),
                _ => kernel::torus(at, scale * 0.5, scale * rng.between(0.05, 0.4)),
            };
            out.push((format!("random {i}"), body.unwrap()));
        }
        out
    }

    fn fresh(name: &str, body: &Body) -> ModelBody {
        ModelBody::new(name.to_string(), body.clone(), 1)
    }

    /// At every level the plan mesh is the old function's to the bit, whether the reference mesh is
    /// made before it or after; at Normal, made before, it is that very mesh.
    #[test]
    fn plan_meshes_are_the_old_ones_whichever_mesh_comes_first() {
        for (name, body) in bodies(0x5EED_2821_9000_0001, 12) {
            for q in DisplayQuality::ALL {
                let old = old_plan_mesh_at(&fresh(&name, &body), q);
                assert!(old.is_some(), "{name} {q:?}: a solid has a plan");

                let after = fresh(&name, &body);
                let reference = after.mesh();
                let new = after.plan_mesh_at(q);
                assert!(same(&new, &old), "{name} {q:?}: asked after the reference mesh");
                let shared = new.as_ref().is_some_and(|m| Arc::ptr_eq(m, &reference));
                assert_eq!(shared, q == DisplayQuality::Normal, "{name} {q:?}: the reference mesh is taken at Normal only");

                let before = fresh(&name, &body);
                let new = before.plan_mesh_at(q);
                assert!(same(&new, &old), "{name} {q:?}: asked before the reference mesh");
                assert!(!new.as_ref().is_some_and(|m| Arc::ptr_eq(m, &before.mesh())), "{name} {q:?}: no reference to take yet");
            }
        }
    }

    /// Bodies that keep their display plan (an import's) or their meshes give the same meshes as
    /// before, and share at Normal too.
    #[test]
    fn bodies_keeping_their_plans_or_meshes_give_the_old_meshes() {
        for (name, body) in bodies(0x0BAD_5EED_0000_2821, 4) {
            for (how, kept) in [("plans", body.keeping_plans()), ("meshes", body.keeping_meshes())] {
                for q in DisplayQuality::ALL {
                    let old = old_plan_mesh_at(&fresh(&name, &kept), q);
                    let mb = fresh(&name, &kept);
                    let reference = mb.mesh();
                    let new = mb.plan_mesh_at(q);
                    assert!(same(&new, &old), "{name} keeping {how}, {q:?}");
                    let shared = new.as_ref().is_some_and(|m| Arc::ptr_eq(m, &reference));
                    assert_eq!(shared, q == DisplayQuality::Normal, "{name} keeping {how}, {q:?}");
                }
            }
        }
    }

    /// A placed copy of a part shows its definition's plan mesh moved, as before: nothing is taken
    /// from the copy's own reference mesh and nothing more is evaluated here.
    #[test]
    fn placed_copies_give_their_definitions_plan_mesh_moved_as_before() {
        let m = crate::rigid(Vec3::new(10.0, 20.0, 30.0), Vec3::ZERO, Vec3::Z, 0.7);
        let placed = |source: &ModelBody| {
            let mut p = ModelBody::new("Copy".into(), kernel::transform_matrix(&source.body, m).unwrap(), 1);
            p.mesh_placement = Some(Arc::new(PlacedMesh::new(source, &m).unwrap()));
            p
        };
        let body = kernel::cylinder(Vec3::ZERO, Vec3::Z, 2.0, 8.0).unwrap();
        for q in DisplayQuality::ALL {
            let old = old_plan_mesh_at(&placed(&fresh("Part", &body)), q);
            let copy = placed(&fresh("Part", &body));
            let reference = copy.mesh();
            let (new, evaluated) = plan_meshes(|| copy.plan_mesh_at(q));
            assert!(same(&new, &old), "{q:?}");
            assert_eq!(evaluated, 0, "{q:?}: the definition's plan mesh, moved");
            assert!(!new.as_ref().is_some_and(|m| Arc::ptr_eq(m, &reference)), "{q:?}");
        }
    }

    /// A mesh body has no plan, so no plan mesh, at any level, its reference mesh made or not.
    #[test]
    fn a_mesh_body_has_no_plan_mesh_at_any_level() {
        let body = kernel::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]]).unwrap();
        for q in DisplayQuality::ALL {
            assert!(old_plan_mesh_at(&fresh("Mesh", &body), q).is_none());
            let mb = fresh("Mesh", &body);
            assert!(!mb.mesh().triangles.is_empty());
            let (new, evaluated) = plan_meshes(|| mb.plan_mesh_at(q));
            assert!(new.is_none() && evaluated == 0, "{q:?}");
        }
    }

    /// The count this change is for: with the reference mesh made, Normal evaluates nothing more;
    /// the other levels, and Normal asked first, evaluate their plan once, as before.
    #[test]
    fn normal_evaluates_no_plan_once_the_reference_mesh_is_made() {
        let body = kernel::cylinder(Vec3::ZERO, Vec3::Z, 20.0, 50.0).unwrap();
        let mb = fresh("Body1", &body);
        let reference = mb.mesh();
        for q in DisplayQuality::ALL {
            let (mesh, evaluated) = plan_meshes(|| mb.plan_mesh_at(q));
            let expected = usize::from(q != DisplayQuality::Normal);
            assert_eq!(evaluated, expected, "{q:?}");
            let (again, evaluated) = plan_meshes(|| mb.plan_mesh_at(q));
            assert_eq!(evaluated, 0, "{q:?}: made once per level");
            assert!(Arc::ptr_eq(&mesh.unwrap(), &again.unwrap()));
        }
        assert!(Arc::ptr_eq(&mb.plan_mesh_at(DisplayQuality::Normal).unwrap(), &reference));
        let first = fresh("Body1", &body);
        let (_, evaluated) = plan_meshes(|| first.plan_mesh_at(DisplayQuality::Normal));
        assert_eq!(evaluated, 1, "no reference mesh made yet: the plan is evaluated, as before");
    }

    /// A reference mesh asked for after the Normal plan is made takes that plan, and is to the bit
    /// the one a body that plans again for it has; a plan at another level is not taken. The two
    /// bodies are made apart: the kernel's recent meshes answer for a record meshed before.
    #[test]
    fn a_reference_mesh_takes_the_normal_plan_made_before_it() {
        let seed = 0x5EED_0230_0000_0001;
        for ((name, body), (_, again)) in bodies(seed, 8).into_iter().zip(bodies(seed, 8)) {
            let old = fresh(&name, &again).mesh();
            let mb = fresh(&name, &body);
            mb.warm_plan_in_place(DisplayQuality::Fine);
            mb.warm_plan_in_place(DisplayQuality::Normal);
            let (mesh, taken) = planned_meshes(|| mb.mesh());
            assert_eq!(taken, 1, "{name}");
            assert_eq!(bits(&mesh), bits(&old), "{name}");

            let fine = fresh(&name, &body);
            fine.warm_plan_in_place(DisplayQuality::Fine);
            let (mesh, taken) = planned_meshes(|| fine.mesh());
            assert_eq!(taken, 0, "{name}: no plan at the reference mesh's tolerance");
            assert_eq!(bits(&mesh), bits(&old), "{name}");
        }
        // A body with no plan is meshed as ever.
        let mesh_body = kernel::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]]).unwrap();
        let mb = fresh("Mesh", &mesh_body);
        mb.warm_plan_in_place(DisplayQuality::Normal);
        let (mesh, taken) = planned_meshes(|| mb.mesh());
        assert!(taken == 0 && bits(&mesh) == bits(&fresh("Mesh", &mesh_body).mesh()));
    }

    /// A placed copy's mesh takes its definition's plan, made once for every copy where the
    /// definition stands, and is the mesh it was to the bit; no moved plan is made for it.
    #[test]
    fn a_placed_copys_mesh_takes_its_definitions_plan() {
        let m = crate::rigid(Vec3::new(10.0, 20.0, 30.0), Vec3::ZERO, Vec3::Z, 0.7);
        let body = || kernel::cylinder(Vec3::ZERO, Vec3::Z, 2.0, 8.0).unwrap();
        let copies = || {
            let source = fresh("Part", &body());
            let moved = kernel::transform_matrix(&source.body, m).unwrap();
            [0, 1].map(|_| {
                let mut p = fresh("Copy", &moved);
                p.mesh_placement = Some(Arc::new(PlacedMesh::new(&source, &m).unwrap()));
                p
            })
        };
        let old = copies().map(|c| c.mesh());
        let new = copies();
        let (meshes, taken) = planned_meshes(|| {
            new.each_ref().map(|c| {
                c.warm_plan_in_place(DisplayQuality::Normal);
                c.mesh()
            })
        });
        assert_eq!(taken, 1, "the definition is planned and meshed once");
        for ((mesh, old), copy) in meshes.iter().zip(&old).zip(&new) {
            assert_eq!(bits(mesh), bits(old));
            assert!(copy.plan[DisplayQuality::Normal.index()].get().is_none(), "the plan is not moved to the copy");
        }
    }

    /// The bench's bodies: the fixed-seed solids, a plate with a grid of 20 holes cut through it and
    /// a block with its four upright edges rounded: many faces and curved edges, where evaluating a
    /// plan and flagging its edges costs the most.
    fn bench_bodies() -> Vec<(String, Body)> {
        let mut out = bodies(0x00C0_FFEE_0000_2821, 24);
        let mut plate = kernel::box_solid(Vec3::ZERO, Vec3::new(120.0, 80.0, 10.0)).unwrap();
        for i in 0..5 {
            for j in 0..4 {
                let at = Vec3::new(15.0 + 22.5 * f64::from(i), 13.0 + 18.0 * f64::from(j), -1.0);
                let hole = kernel::cylinder(at, Vec3::Z, 4.0, 12.0).unwrap();
                plate = kernel::boolean(&plate, &hole, kernel::BoolOp::Cut).unwrap().unwrap();
            }
        }
        out.push(("plate with 20 holes".to_string(), plate));
        let block = kernel::box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 20.0)).unwrap();
        let upright = [Vec3::new(0.0, 0.0, 10.0), Vec3::new(60.0, 0.0, 10.0), Vec3::new(60.0, 40.0, 10.0), Vec3::new(0.0, 40.0, 10.0)];
        out.push(("filleted block".to_string(), kernel::fillet(&block, &upright, 6.0).unwrap()));
        out
    }

    /// `f`'s result and the milliseconds it took.
    fn timed<T>(f: impl FnOnce() -> T) -> (T, f64) {
        let started = std::time::Instant::now();
        let out = f();
        (out, started.elapsed().as_secs_f64() * 1e3)
    }

    fn median(mut values: Vec<f64>) -> f64 {
        values.sort_by(f64::total_cmp);
        values[values.len() / 2]
    }

    /// The plan mesh at Normal of bodies as the app holds them when the viewport asks for it (the
    /// model has made the reference mesh, the GPU viewport the display plan it draws): before, the
    /// plan evaluated again; after, the reference mesh taken. The isolated call is timed apart from
    /// the reference mesh and the plan, then the whole (both made, then the plan mesh) end to end.
    /// Each side meshes a set of bodies of its own (records not shared, so neither finds the other's
    /// meshes in the kernel's recent meshes), and every pass makes every mesh again.
    /// `cargo test -p solidcraft-doc --lib eval::cost_tests::plan_mesh_once_tests::bench_plan_mesh_at_normal -- --ignored --nocapture`
    #[test]
    #[ignore = "bench: prints the meshes evaluated and the time taken before and after"]
    fn bench_plan_mesh_at_normal() {
        const PASSES: usize = 7;
        let q = DisplayQuality::Normal;
        let sets = [bench_bodies(), bench_bodies()];
        let ready = |name: &str, body: &Body| {
            let mb = fresh(name, body);
            let reference = mb.mesh();
            assert!(mb.display_plan_at(q).is_some(), "{name}: a solid has a plan");
            (mb, reference)
        };
        let (mut call_before, mut call_after, mut whole_before, mut whole_after) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let (mut plans_before, mut plans_after) = (0, 0);
        for pass in 0..PASSES {
            let (mut call_old, mut call_new, mut whole_old, mut whole_new) = (0.0, 0.0, 0.0, 0.0);
            for ((name, before_body), (_, after_body)) in sets[0].iter().zip(&sets[1]) {
                let ((old_mb, _), made_old) = timed(|| ready(name, before_body));
                let (old, old_ms) = timed(|| old_plan_mesh_at(&old_mb, q));
                let ((new_mb, reference), made_new) = timed(|| ready(name, after_body));
                let ((new, evaluated), new_ms) = timed(|| plan_meshes(|| new_mb.plan_mesh_at(q)));
                assert!(same(&new, &old), "{name}: the same mesh to the bit");
                assert!(new.as_ref().is_some_and(|m| Arc::ptr_eq(m, &reference)), "{name}: the reference mesh itself");
                if pass == 0 {
                    plans_before += 1;
                    plans_after += evaluated;
                }
                call_old += old_ms;
                call_new += new_ms;
                whole_old += made_old + old_ms;
                whole_new += made_new + new_ms;
            }
            call_before.push(call_old);
            call_after.push(call_new);
            whole_before.push(whole_old);
            whole_after.push(whole_new);
        }
        let n = sets[0].len();
        let (before, after) = (n + plans_before, n + plans_after);
        let (call_before, call_after) = (median(call_before), median(call_after));
        let (whole_before, whole_after) = (median(whole_before), median(whole_after));
        println!("| Scenario | Before | After | Speedup |");
        println!("|---|---|---|---|");
        println!("| Meshes evaluated at Normal, {n} bodies (reference + plan) | {before} | {after} | {:.2}x |", before as f64 / after as f64);
        println!("| Plan meshes evaluated at Normal | {plans_before} | {plans_after} | - |");
        println!(
            "| `plan_mesh_at(Normal)`, reference and plan made, {n} bodies, ms (median of {PASSES}) | {call_before:.3} | {call_after:.3} | {:.1}x |",
            call_before / call_after
        );
        println!(
            "| End to end: reference mesh, plan, plan mesh, {n} bodies, ms (median of {PASSES}) | {whole_before:.1} | {whole_after:.1} | {:.2}x |",
            whole_before / whole_after
        );
        assert_eq!(plans_after, 0);
        assert_eq!(after * 2, before);
    }
}

/// [`construction_state`] in a design with components: the placed model each root construction,
/// Move turn and pattern on an edge is built on takes the bodies the last such call of the
/// evaluation placed, and is the model placing every body afresh gives (#28144).
pub(in crate::eval) mod construction_state {
    use super::place;
    use crate::eval::*;
    use std::cell::Cell;

    thread_local! {
        static PLACED: Cell<usize> = const { Cell::new(0) };
    }

    /// `n` bodies [`world_state_placed`] placed on this thread, each a B-rep transform.
    pub(in crate::eval) fn count_placed(n: usize) {
        PLACED.with(|c| c.set(c.get() + n));
    }

    /// What `f` gives, and the bodies it placed on this thread.
    fn placed_in<R>(f: impl FnOnce() -> R) -> (R, usize) {
        PLACED.with(|c| c.set(0));
        let out = f();
        (out, PLACED.with(Cell::get))
    }

    /// [`construction_state`] before #28144, as it was: every call places every body afresh.
    fn construction_state_before<'a>(doc: &Document, st: &'a ModelState, comp: u64) -> Result<std::borrow::Cow<'a, ModelState>> {
        if comp == 0 && !doc.occurrences.is_empty() {
            // Where the design has each body: what is built on it must not depend on the pose a
            // flexible subassembly stands in (`Document::placements_as_designed`).
            return Ok(std::borrow::Cow::Owned(world_state_as_designed(doc, st)?));
        }
        state_in_frame(doc, st, comp)
    }

    /// Everything a construction can read of a model, every number by its exact bits (`{:?}` writes
    /// an `f64` so that it reads back the same): each body's name, owner, frames, face names, exact
    /// edges and display mesh, then the sketches, constructions and threads.
    fn picture(st: &ModelState) -> String {
        let mut out = format!("bodies counted {}\n", st.body_counter);
        for b in &st.bodies {
            let edges: Vec<usize> = (0..b.body.edge_count()).collect();
            let curves = kernel::edge_geometry(&b.body, &edges).map(|g| format!("{g:?}")).unwrap_or_else(|e| format!("no edges: {e}"));
            let mesh = b.mesh();
            out += &format!(
                "{} {} {} {} {} {} {:?} {:?} {:?} {:?} {:?} {:?} {} {} {:?} {:?} {:?} {curves}\n",
                b.name,
                b.feature,
                b.component,
                b.transferred,
                b.key,
                b.source_key,
                b.source_name,
                *b.source_transform,
                b.support_frame(),
                b.imported,
                b.repair_issue,
                crate::naming::face_names(b),
                b.body.face_count(),
                b.body.edge_count(),
                mesh.positions,
                mesh.triangles,
                mesh.tri_face,
            );
        }
        for s in &st.sketches {
            out += &format!("sketch {} {:?}\n", s.feature, s.plane);
        }
        out += &format!("{:?}\n{:?}\n{:?}\n", st.construct, st.threads, st.modelled_threads);
        out
    }

    /// [`construction_state`] for `comp` (its picture, or its error) and the bodies it placed.
    fn reusing(doc: &Document, st: &ModelState, comp: u64) -> (std::result::Result<String, String>, usize) {
        placed_in(|| construction_state(doc, st, comp).map(|c| picture(&c)).map_err(|e| e.to_string()))
    }

    /// The same with the code before #28144.
    fn afresh(doc: &Document, st: &ModelState, comp: u64) -> (std::result::Result<String, String>, usize) {
        placed_in(|| construction_state_before(doc, st, comp).map(|c| picture(&c)).map_err(|e| e.to_string()))
    }

    /// A box in a component of its own for each placement, the component placed there: the design
    /// and its components.
    fn design(placements: &[crate::Mat]) -> (Document, Vec<u64>) {
        let mut doc = Document::new("placed parts");
        let mut comps = Vec::new();
        for (i, m) in placements.iter().enumerate() {
            let name = format!("Part {i}");
            let comp = doc.add_component(Some(name.as_str()), 0).unwrap();
            place(&mut doc, comp, *m);
            let block = FeatureKind::Box {
                corner: crate::point_expr(Vec3::ZERO),
                length: (10 + i).to_string().into(),
                width: "6".into(),
                height: "4".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            };
            let name = format!("Block {i}");
            let id = doc.add_feature(block, Some(name.as_str())).unwrap();
            doc.feature_mut(id).unwrap().component = comp;
            comps.push(comp);
        }
        (doc, comps)
    }

    /// `doc` evaluated feature after feature, every feature built: each state then holds the
    /// evaluator's cache, as every state the timeline's own loop makes does.
    fn evaluated(doc: &Document) -> Model {
        let mut model = Model::new();
        crate::eval::parallel::with_cores(1, || model.evaluate(doc));
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        model
    }

    /// A fixed-seed generator of numbers in [0, 1).
    struct Lcg(u64);

    impl Lcg {
        fn unit(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }

        fn below(&mut self, n: usize) -> usize {
            ((self.unit() * n as f64) as usize).min(n.saturating_sub(1))
        }
    }

    /// A placement turned about a random axis and moved anywhere within 100 mm.
    fn turned(r: &mut Lcg) -> crate::Mat {
        let axis = Vec3::new(r.unit() - 0.5, r.unit() - 0.5, r.unit() + 0.1);
        let at = Vec3::new(200.0 * r.unit() - 100.0, 200.0 * r.unit() - 100.0, 50.0 * r.unit());
        crate::rigid(at, Vec3::new(r.unit(), r.unit(), r.unit()), axis, 6.0 * r.unit())
    }

    /// The placements no assembly is made with: a mirror image, a part 1e300 mm away, and a
    /// placement with a NaN or an infinite term.
    fn odd(which: usize) -> crate::Mat {
        let mut m = crate::IDENTITY;
        match which {
            0 => {
                m[0][0] = -1.0;
                m[3][0] = 40.0;
            }
            1 => m[3][0] = 1e300,
            2 => m[3][1] = f64::NAN,
            _ => m[3][2] = f64::INFINITY,
        }
        m
    }

    fn three_parts() -> Vec<crate::Mat> {
        vec![
            crate::rigid(Vec3::new(30.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.5),
            crate::rigid(Vec3::new(0.0, 40.0, 5.0), Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 1.0, 0.0), 1.2),
            crate::rigid(Vec3::new(-20.0, -15.0, 0.0), Vec3::ZERO, Vec3::X, -0.7),
        ]
    }

    /// The second call of an evaluation places nothing; one after a part moved places that part's
    /// body alone. Each gives the model placing every body gives, which places all three each time.
    #[test]
    fn a_second_call_places_nothing_and_one_after_a_move_only_the_moved_part() {
        let (mut doc, comps) = design(&three_parts());
        let model = evaluated(&doc);
        let st = model.state();
        let (want, placed) = afresh(&doc, &st, 0);
        assert_eq!(placed, 3);
        assert!(want.is_ok(), "{want:?}");
        let (first, placed) = reusing(&doc, &st, 0);
        assert_eq!((&first, placed), (&want, 3));
        for _ in 0..3 {
            let (again, placed) = reusing(&doc, &st, 0);
            assert_eq!(placed, 0, "an unchanged body under an unchanged placement is placed once");
            assert_eq!(again, want);
        }
        place(&mut doc, comps[1], crate::rigid(Vec3::new(5.0, 50.0, 0.0), Vec3::ZERO, Vec3::Y, 0.4));
        let (want, placed) = afresh(&doc, &st, 0);
        assert_eq!(placed, 3);
        let (got, placed) = reusing(&doc, &st, 0);
        assert_eq!((got, placed), (want, 1));
        // A component's own model is not the root's: it is the model in its frame, as before.
        for comp in comps {
            assert_eq!(reusing(&doc, &st, comp).0, afresh(&doc, &st, comp).0);
        }
    }

    /// A part placed in place, mirrored, far away, or by a matrix with a NaN or an infinite term: the
    /// same model or the same error as placing every body afresh. A call that fails keeps the bodies
    /// placed before it, and one at the identity places none.
    #[test]
    fn odd_placements_give_the_same_model_or_error_and_a_failure_keeps_the_placed_bodies() {
        let parts = three_parts();
        let (mut doc, comps) = design(&parts);
        let model = evaluated(&doc);
        let st = model.state();
        let (first, placed) = reusing(&doc, &st, 0);
        assert_eq!(placed, 3);
        assert_eq!(first, afresh(&doc, &st, 0).0);
        for bad in [odd(2), odd(3)] {
            place(&mut doc, comps[1], bad);
            let (want, _) = afresh(&doc, &st, 0);
            assert!(want.is_err(), "{want:?}");
            assert_eq!(reusing(&doc, &st, 0).0, want);
            place(&mut doc, comps[1], parts[1]);
            let (again, placed) = reusing(&doc, &st, 0);
            assert_eq!((again, placed), (first.clone(), 0), "a failed call keeps what the call before it placed");
        }
        place(&mut doc, comps[1], crate::IDENTITY);
        let (want, placed_afresh) = afresh(&doc, &st, 0);
        assert_eq!(placed_afresh, 2);
        assert_eq!(reusing(&doc, &st, 0), (want, 0));
        for which in [0, 1] {
            place(&mut doc, comps[1], odd(which));
            let (want, _) = afresh(&doc, &st, 0);
            assert_eq!(reusing(&doc, &st, 0).0, want);
            // A part placed is placed once; one that cannot be placed is tried again.
            let tried = usize::from(want.is_err());
            let (again, placed) = reusing(&doc, &st, 0);
            assert_eq!((again, placed), (want, tried));
        }
    }

    /// Random designs of one to four parts, each call after a random edit (a part moved, put in
    /// place, put at an odd placement, or nothing changed): the root's model and each component's
    /// are those the code before gives.
    #[test]
    fn random_designs_and_edits_give_the_model_placing_every_body_afresh_gives() {
        let mut r = Lcg(0x2814_4000_0000_0001);
        for _ in 0..6 {
            let parts = 1 + r.below(4);
            let placements: Vec<crate::Mat> = (0..parts).map(|_| turned(&mut r)).collect();
            let (mut doc, comps) = design(&placements);
            let model = evaluated(&doc);
            let st = model.state();
            for _ in 0..10 {
                let comp = comps[r.below(parts)];
                match r.below(6) {
                    0 => place(&mut doc, comp, turned(&mut r)),
                    1 => place(&mut doc, comp, crate::IDENTITY),
                    2 => place(&mut doc, comp, odd(r.below(4))),
                    _ => {}
                }
                for c in [0, comp] {
                    assert_eq!(reusing(&doc, &st, c).0, afresh(&doc, &st, c).0, "component {c}");
                }
            }
        }
    }

    /// `parts` boxes, each in a component of its own placed turned and apart, then `datums` root
    /// construction points and axes on a corner and an edge of each in turn, where each is shown.
    fn assembly(parts: usize, datums: usize) -> (Document, Vec<u64>) {
        let placements: Vec<crate::Mat> = (0..parts)
            .map(|i| crate::rigid(Vec3::new(40.0 * i as f64, 15.0, -5.0 * i as f64), Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0), 0.3 + 0.1 * i as f64))
            .collect();
        let (mut doc, _) = design(&placements);
        let mut ids = Vec::new();
        for k in 0..datums {
            let m = &placements[k % parts];
            let kind = if k % 2 == 0 {
                let at = crate::apply_point(m, Vec3::new(0.0, 6.0, 4.0));
                FeatureKind::ConstructionPoint { def: crate::construct::PointDef::At { point: crate::construct::GeoRef::Vertex { at, edges: None } } }
            } else {
                let at = crate::apply_point(m, Vec3::new(0.0, 3.0, 0.0));
                FeatureKind::ConstructionAxis {
                    def: crate::construct::AxisDef::Edge { edge: crate::construct::GeoRef::Edge { at, name: None } },
                    reverse: false,
                }
            };
            let name = format!("Datum {k}");
            let id = doc.add_feature(kind, Some(name.as_str())).unwrap();
            doc.feature_mut(id).unwrap().component = 0;
            ids.push(id);
        }
        (doc, ids)
    }

    /// The bodies an evaluation of [`assembly`] places, and the bodies the code before placed for
    /// the same datums (each placing every part). Every datum is checked against the one built on the
    /// model placed afresh.
    fn placed_by_evaluation(parts: usize, datums: usize) -> (usize, usize) {
        let (doc, ids) = assembly(parts, datums);
        let mut model = Model::new();
        let ((), after) = placed_in(|| crate::eval::parallel::with_cores(1, || model.evaluate(&doc)));
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let vals = evaluation_values(&doc).0;
        let shown = model.state();
        let mut before = 0;
        for id in &ids {
            let st = model.state_before(*id);
            let (cst, placed) = placed_in(|| construction_state_before(&doc, &st, 0));
            before += placed;
            let cst = cst.unwrap();
            let ctx = crate::construct::Ctx { doc: &doc, vals: &vals, st: &cst, depth: 0, component: 0 };
            let (geom, bodies) = match &doc.feature(*id).unwrap().kind {
                FeatureKind::ConstructionPoint { def } => (
                    crate::construct::ConstructGeom::Point(crate::construct::resolve_point(&ctx, def).unwrap()),
                    crate::construct::source_bodies(&ctx, &def.refs()),
                ),
                FeatureKind::ConstructionAxis { def, .. } => {
                    let (origin, dir) = crate::construct::resolve_axis(&ctx, def).unwrap();
                    (crate::construct::ConstructGeom::Axis { origin, dir }, crate::construct::source_bodies(&ctx, &def.refs()))
                }
                other => panic!("not a datum: {other:?}"),
            };
            let built = shown.construct.iter().find(|c| c.feature == *id).unwrap();
            assert_eq!(format!("{:?} {:?}", built.geom, built.bodies), format!("{geom:?} {bodies:?}"), "datum {id}");
        }
        (before, after)
    }

    /// Eight root datums on six placed parts: the evaluation places the six parts once, where each
    /// datum placed all six again (48), and builds every datum where the code before built it.
    #[test]
    fn root_datums_of_one_evaluation_place_the_assembly_once() {
        let (before, after) = placed_by_evaluation(6, 8);
        assert_eq!(before, 48);
        assert_eq!(after, 6);
        assert!(before >= 8 * after, "{before} before, {after} after");
    }

    /// Bodies placed by an evaluation of root datums on placed parts, before and after #28144.
    /// `cargo test -p solidcraft-doc --lib eval::cost_tests::construction_state -- --ignored --nocapture`
    #[test]
    #[ignore = "bench: prints the bodies placed before and after"]
    fn bench_root_datums_on_placed_parts() {
        println!("| Scenario | Before | After | Speedup |");
        println!("|---|---|---|---|");
        for (parts, datums) in [(8, 8), (32, 12), (64, 16)] {
            let (before, after) = placed_by_evaluation(parts, datums);
            let speedup = before as f64 / after.max(1) as f64;
            println!("| {parts} parts, {datums} root datums: bodies placed | {before} | {after} | {speedup:.1}x |");
        }
    }
}

/// #28617: a step of an evaluation with driven dimensions takes the last step's values when its
/// driven tables are the same, and the features before the first sketch that owns one are worked
/// out ahead of the timeline.
mod driven_steps {
    use super::*;
    use solidcraft_sketch::ConstraintKind;

    type Step = (Vec<(String, u64, i8, i8, i8)>, BTreeMap<String, String>, u64, u64);

    fn bits(vals: &BTreeMap<String, Value>) -> Vec<(String, u64, i8, i8, i8)> {
        vals.iter().map(|(n, v)| (n.clone(), v.v.to_bits(), v.len, v.ang, v.mass)).collect()
    }

    /// What a step read before #28617, worked out afresh at every step: the reference.
    fn old_step(doc: &Document, i: usize, st: &ModelState, defs: &[crate::expr::ParamDef], meta: &[DrivenParam], pass: u64) -> Step {
        let solved = st.driven_params();
        let (mut available, mut unavailable) = (BTreeMap::new(), BTreeMap::new());
        for d in meta {
            let own = d.feature_index == i && doc.features.get(i).is_some_and(|f| matches!(f.kind, FeatureKind::Sketch { .. }));
            let (n, f) = (&d.name, &d.feature_name);
            if own && let Some(v) = d.value {
                available.insert(n.clone(), v);
            } else if d.feature_index == i {
                unavailable
                    .insert(n.clone(), format!("circular reference: driven dimension `{n}` cannot be used in the sketch `{f}` that defines it"));
            } else if d.feature_index > i {
                unavailable
                    .insert(n.clone(), format!("forward reference: driven dimension `{n}` (from `{f}`) cannot be used before `{f}` in the timeline"));
            } else if let Some(&v) = solved.get(n) {
                available.insert(n.clone(), v);
            } else {
                unavailable.insert(n.clone(), format!("driven dimension `{n}` (from `{f}`) is unavailable because `{f}` was not evaluated"));
            }
        }
        let unit = crate::expr::unit_info(doc.units.trim());
        let doc_len = unit.filter(|(k, _)| *k == crate::expr::Kind::Length).map(|(_, s)| s).unwrap_or(1.0);
        let (mut vals, perr) = crate::expr::eval_params_with_driven(defs, &available, &unavailable, doc_len);
        if let Some((crate::expr::Kind::Length, scale)) = unit
            && scale != 1.0
        {
            vals.insert(DESIGN_LEN.into(), Value::num(scale));
        }
        let (ctx, shared) = (super::super::context_digest(doc, &vals) ^ pass, super::super::shared_context_digest(doc, &vals) ^ pass);
        (bits(&vals), perr, ctx, shared)
    }

    fn new_step(memo: &mut Option<super::super::DrivenStep>, doc: &Document, i: usize, st: &ModelState, meta: &[DrivenParam], pass: u64) -> Step {
        let s = super::super::DrivenStep::at(memo, doc, i, st, &doc.param_defs(), meta, pass);
        (bits(&s.vals), s.perr.clone(), s.ctx, s.shared_ctx)
    }

    /// A sketch of one line whose driven length is the parameter `name`.
    fn driven_sketch(doc: &mut Document, name: &str, len: f64) -> u64 {
        let mut sk = Sketch::new();
        let a = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let b = sk.add_point(Vec2::new(len, 0.0), None).unwrap();
        let l = sk.add_line_pts(a, b, None).unwrap();
        let c = sk.add_constraint(ConstraintKind::Length { l, value: len }, None).unwrap();
        sk.constraints.iter_mut().find(|k| k.id == c).unwrap().driven = true;
        let id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        doc.set_driven_dimension_param(id, &c, Some(name)).unwrap();
        id
    }

    fn reading_box(doc: &mut Document, comp: u64, x: f64, length: &str, height: &str) {
        let kind = FeatureKind::Box {
            corner: point_expr(Vec3::new(x, -40.0, 0.0)),
            length: length.into(),
            width: "10".into(),
            height: height.into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        let id = doc.add_feature(kind, None).unwrap();
        doc.feature_mut(id).unwrap().component = comp;
    }

    /// Two driven sketches, boxes before, between and after them reading their dimensions, and
    /// parameters reading those.
    fn two_driven(units: &str) -> Document {
        let mut doc = Document::new("driven steps");
        doc.units = units.into();
        reading_box(&mut doc, 0, 0.0, "10", "4");
        driven_sketch(&mut doc, "a", 25.0);
        for k in 0..3 {
            reading_box(&mut doc, 0, 30.0 * k as f64, "a", "4");
        }
        driven_sketch(&mut doc, "b", 15.0);
        for k in 0..3 {
            reading_box(&mut doc, 0, 30.0 * k as f64, "p", "b / 5");
        }
        for (name, expr) in [("p", "a / 2 + 1 mm"), ("q", "b * 2"), ("r", "p + q"), ("s", "12 mm")] {
            doc.params.push(Param { name: name.into(), expr: expr.into(), unit: "mm".into(), comment: String::new(), model: false });
        }
        doc
    }

    /// Steps in a random order, on random states, with the stored values a driven dimension's
    /// own sketch reads made -0.0, 0.0, NaN, infinite, 1e300 or duplicated: every step reads
    /// what the old code worked out afresh, to the bit, and the last step's values are taken
    /// again only when they are the same.
    #[test]
    fn a_step_reads_what_it_read_before_in_any_order() {
        for units in ["mm", "in"] {
            let doc = two_driven(units);
            let mut model = Model::new();
            model.evaluate(&doc);
            assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
            let mut states: Vec<Arc<ModelState>> = vec![Arc::new(ModelState::default())];
            states.extend(model.results.iter().map(|r| r.state.clone()));
            let meta = doc.driven_params();
            assert_eq!(meta.len(), 2);
            let variants: Vec<Vec<DrivenParam>> = [None, Some(0.0), Some(-0.0), Some(f64::NAN), Some(f64::INFINITY), Some(1e300), Some(25.0)]
                .into_iter()
                .map(|v| {
                    let mut m = meta.clone();
                    if let Some(v) = v {
                        m[0].value = Some(Value::length(v));
                    }
                    m
                })
                .chain(std::iter::once({
                    let mut m = meta.clone();
                    m.push(DrivenParam { feature_index: 0, ..meta[1].clone() });
                    m
                }))
                .collect();
            let defs = doc.param_defs();
            let mut memo = None;
            let mut seed = 28_617u64;
            let mut next = |n: usize| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (seed >> 33) as usize % n
            };
            let steps = 600;
            let work = counted(|| {
                let mut last = None;
                for _ in 0..steps {
                    // Runs of the same step, so that the memo is taken as often as it is missed.
                    let (i, st, m, pass) = match last {
                        Some(l) if next(3) > 0 => l,
                        _ => (next(doc.features.len() + 1), next(states.len()), next(variants.len()), [0, 1, u64::MAX][next(3)]),
                    };
                    last = Some((i, st, m, pass));
                    let want = old_step(&doc, i, &states[st], &defs, &variants[m], pass);
                    let got = new_step(&mut memo, &doc, i, &states[st], &variants[m], pass);
                    assert_eq!(got, want, "{units} step {i} on state {st}, meta {m}");
                }
            });
            assert!(work.driven_step_evals > 0 && work.driven_step_evals < steps, "{work:?}");
        }
    }

    /// A stored value of -0.0 is not taken for 0.0: its bits differ, so the parameters reading it
    /// are evaluated again.
    #[test]
    fn negative_zero_is_not_taken_for_zero() {
        let doc = two_driven("mm");
        let st = ModelState::default();
        let mut meta = doc.driven_params();
        let sketch = meta[0].feature_index;
        let mut memo = None;
        for v in [0.0, -0.0, -0.0, 0.0] {
            meta[0].value = Some(Value::length(v));
            let want = old_step(&doc, sketch, &st, &doc.param_defs(), &meta, 7);
            assert_eq!(new_step(&mut memo, &doc, sketch, &st, &meta, 7), want, "{v}");
            assert_eq!(memo.as_ref().unwrap().vals["a"].v.to_bits(), v.to_bits());
        }
    }

    /// The parameters are evaluated once for each change of the driven tables, not once for
    /// each feature: a design of 61 features with two driven sketches evaluates them at most
    /// four times, where it evaluated them 61 times.
    #[test]
    fn the_parameters_are_evaluated_once_per_change_of_the_driven_tables() {
        let mut doc = Document::new("driven tables");
        driven_sketch(&mut doc, "a", 25.0);
        for k in 0..30 {
            reading_box(&mut doc, 0, 15.0 * k as f64, "a / 5", "4");
        }
        driven_sketch(&mut doc, "b", 15.0);
        for k in 0..29 {
            reading_box(&mut doc, 0, 15.0 * k as f64, "b / 5", "a / 5");
        }
        let features = doc.features.len();
        assert_eq!(features, 61);
        let mut model = Model::new();
        let cold = counted(|| model.evaluate(&doc));
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
        assert!(cold.driven_step_evals <= 4, "{cold:?}");
        assert!(features >= 15 * cold.driven_step_evals);
        let st = model.state();
        let first = &st.bodies[0].body;
        assert!((kernel::measure(first).unwrap().volume - 5.0 * 10.0 * 4.0).abs() < 1e-6);
        let last = &st.bodies[58].body;
        assert!((kernel::measure(last).unwrap().volume - 3.0 * 10.0 * 5.0).abs() < 1e-6);
        let warm = counted(|| model.evaluate(&doc));
        assert_eq!(model.last_recomputed, 0);
        assert!(warm.driven_step_evals <= 4, "{warm:?}");
    }

    /// Parts of a box (its body name pinned) with two holes cut in it, each in its own component.
    fn holed_parts(doc: &mut Document) {
        for k in 0..3 {
            let comp = doc.add_component(Some(&format!("Part{k}")), 0).unwrap();
            let x0 = 40.0 * k as f64;
            let body = format!("Plate{k}");
            let kind = FeatureKind::Box {
                corner: point_expr(Vec3::new(x0, 0.0, 0.0)),
                length: "20".into(),
                width: "20".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            };
            let id = doc.add_feature(kind, None).unwrap();
            let f = doc.feature_mut(id).unwrap();
            f.component = comp;
            f.body_names = vec![body.clone()];
            for y in [6.0, 14.0] {
                let kind = FeatureKind::Cylinder {
                    base: point_expr(Vec3::new(x0 + 10.0, y, -1.0)),
                    axis: crate::dir_expr(Vec3::Z),
                    radius: "2".into(),
                    height: "12".into(),
                    operation: Operation::Cut,
                    references: Vec::new(),
                };
                let id = doc.add_feature(kind, None).unwrap();
                let f = doc.feature_mut(id).unwrap();
                f.component = comp;
                f.participants = vec![body.clone()];
            }
        }
    }

    /// The features before the first sketch that owns a driven dimension are worked out ahead
    /// of the timeline, as many as in the same design without it, and the model is the one
    /// worked out on one thread, to the bit. A driven sketch first leaves nothing to work out
    /// ahead, as before.
    #[test]
    fn features_before_the_first_driven_sketch_are_worked_out_ahead() {
        type Snap = (Vec<(u64, u64, Option<String>, Option<String>, bool)>, Vec<(String, u64, u64, Vec<String>)>);
        let snap = |m: &Model| -> Snap {
            let results = m.results.iter().map(|r| (r.id, r.fingerprint, r.error.clone(), r.warning.clone(), r.skipped)).collect();
            let st = m.state();
            let bodies = st
                .bodies
                .iter()
                .map(|b| (b.name.clone(), b.component, kernel::measure(&b.body).unwrap().volume.to_bits(), (*crate::naming::face_names(b)).clone()))
                .collect();
            (results, bodies)
        };
        // No driven sketch, one after the parts, one before them.
        let taken = [None, Some(false), Some(true)].map(|driven_first| {
            let mut doc = Document::new("ahead");
            if driven_first == Some(true) {
                driven_sketch(&mut doc, "a", 25.0);
            }
            holed_parts(&mut doc);
            if driven_first == Some(false) {
                driven_sketch(&mut doc, "a", 25.0);
            }
            reading_box(&mut doc, 0, 0.0, if driven_first.is_some() { "a" } else { "25" }, "4");
            let mut ahead = Model::new();
            let work = counted(|| super::super::parallel::with_cores(4, || ahead.evaluate(&doc)));
            let mut one = Model::new();
            super::super::parallel::with_cores(1, || one.evaluate(&doc));
            assert!(ahead.results.iter().all(|r| r.error.is_none()), "{:?}", ahead.results.iter().find(|r| r.error.is_some()));
            assert_eq!(snap(&ahead), snap(&one), "driven first: {driven_first:?}");
            assert_eq!(ahead.context, one.context);
            work.prefetched_taken
        });
        assert!(taken[0] > 0, "the parts are worked out ahead without driven dimensions: {taken:?}");
        assert_eq!(taken[1], taken[0], "and as many before a driven sketch: {taken:?}");
        assert_eq!(taken[2], 0, "and none after one: {taken:?}");
    }
}

/// A chamfer of every edge of a box whose stored edge names no longer resolve fails asking to
/// reselect, and looks each name up a fixed number of times: once to find it, and once more, for
/// the whole blend, to tell the edges the other names still find from the lost ones. It once
/// looked every other edge up again for each lost name, so the work grew with the square of the
/// edges picked (#27928).
#[test]
fn a_chamfer_of_many_lost_edge_names_looks_each_name_up_a_fixed_number_of_times() {
    let mut doc = Document::new("lost names");
    let bx = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "40".into(),
                width: "30".into(),
                height: "20".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("Box1"),
        )
        .unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let mid = |a: [f64; 3], b: [f64; 3]| Vec3::new((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0);
    let (x, y, z) = (40.0, 30.0, 20.0);
    let mut picks = Vec::new();
    for (py, pz) in [(0.0, 0.0), (y, 0.0), (0.0, z), (y, z)] {
        picks.push(mid([0.0, py, pz], [x, py, pz]));
    }
    for (px, pz) in [(0.0, 0.0), (x, 0.0), (0.0, z), (x, z)] {
        picks.push(mid([px, 0.0, pz], [px, y, pz]));
    }
    for (px, py) in [(0.0, 0.0), (x, 0.0), (0.0, y), (x, y)] {
        picks.push(mid([px, py, 0.0], [px, py, z]));
    }
    let names = crate::naming::edge_names_at(&model.state().bodies[0], &picks);
    let dead = format!("F{}", bx + 1000);
    let names: Vec<String> = names.iter().map(|n| n.replace(&format!("F{bx}"), &dead)).collect();
    assert!(names.iter().all(|n| n.contains(&dead)), "names of the box's edges, made dead: {names:?}");
    let edges = picks.len();
    let chf = doc
        .add_feature(
            FeatureKind::Chamfer {
                edges: picks.into_iter().map(Position).collect(),
                distance: "1".into(),
                distance2: None,
                angle: None,
                flip: false,
                body: None,
                tangent_chain: false,
                measure: crate::ChamferMeasure::NEW,
            },
            Some("Chamfer1"),
        )
        .unwrap();
    doc.feature_mut(chf).unwrap().edge_names = names;
    let work = counted(|| model.evaluate(&doc));
    let error = model.result(chf).unwrap().error.clone().unwrap_or_default();
    assert!(error.contains("no longer exists"), "the chamfer asks for its edges to be picked again: {error}");
    assert!(work.edge_lookups <= 2 * edges, "{} lookups for {edges} lost names: {work:?}", work.edge_lookups);
}

thread_local! {
    static OFFSETS_WRITTEN: Cell<usize> = const { Cell::new(0) };
}

/// The body offsets written out on this thread for a placement digest.
pub(super) fn count_offsets_written() {
    OFFSETS_WRITTEN.with(|c| c.set(c.get() + 1));
}

/// The body offsets `f` writes out on this thread.
fn offsets_written(f: impl FnOnce()) -> usize {
    OFFSETS_WRITTEN.with(|c| c.set(0));
    f();
    OFFSETS_WRITTEN.with(Cell::get)
}

/// Sketches of a placed part projecting a sketch of the design each hash every body offset in
/// their digest. Written out for each of them, an evaluation from the cache cost the offsets times
/// the sketches (#28850); a walk writes them once, and each digest keeps its bits.
#[test]
fn a_walk_writes_the_body_offsets_once_however_many_sketches_read_placements() {
    use solidcraft_sketch::{LinkKind, LinkSource};
    let design = |sketches: usize| {
        let mut doc = Document::new("offsets");
        let part = doc.add_component(Some("Part"), 0).unwrap();
        place(&mut doc, part, rigid(Vec3::new(30.0, -5.0, 2.0), Vec3::ZERO, Vec3::Z, 0.3));
        blocks_with_cuts(&mut doc, part, 6, 0);
        let source = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(6.0, 4.0)), Some("Source")).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        for (k, b) in model.state().bodies.iter().enumerate() {
            doc.body_offsets.insert(b.name.clone(), rigid(Vec3::new(k as f64, 1.0, 0.0), Vec3::ZERO, Vec3::Z, 0.1 * k as f64));
        }
        let curve = doc.sketch(source).unwrap().curves[0].id.clone();
        let link = LinkSource::SketchCurve { sketch: source, curve };
        let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &model.state(), &Plane::XY, LinkKind::Project, &link).unwrap();
        let mut ids = Vec::new();
        for _ in 0..sketches {
            let mut sk = Sketch::new();
            sk.add_link(LinkKind::Project, link.clone(), &resolved.geom).unwrap();
            let id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
            doc.feature_mut(id).unwrap().component = part;
            ids.push(id);
        }
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
        (doc, model, ids)
    };
    let written = |sketches: usize| {
        let (doc, mut model, _) = design(sketches);
        let n = offsets_written(|| model.evaluate(&doc));
        assert_eq!(model.last_recomputed, 0);
        n
    };
    let (few, many) = (written(2), written(12));
    assert!(few >= 1, "no sketch read the body offsets");
    assert_eq!(few, many, "the offsets were written {few} times for 2 sketches, {many} for 12");

    // A walk gives each sketch the digest the offsets written out for it gave: those of a walk
    // over another document, which writes them for each feature, as every walk did before.
    let (doc, model, ids) = design(12);
    let copy = doc.clone();
    let digests = |components: &super::FeatureComponents| -> Vec<u64> {
        ids.iter().map(|&id| placement_digest(&doc, doc.feature(id).unwrap(), Some(&model.state_before(id)), components)).collect()
    };
    let (mut shared, mut each) = (Vec::new(), Vec::new());
    let once = offsets_written(|| shared = digests(&super::FeatureComponents::new(&doc)));
    let per_feature = offsets_written(|| each = digests(&super::FeatureComponents::new(&copy)));
    assert!(shared.iter().all(|&d| d != 0));
    assert_eq!(shared, each);
    assert_eq!((once, per_feature), (1, ids.len()));
}

/// A placed part of `blocks` bodies, each body offset, and `sketches` sketches of the part
/// projecting a sketch of the design: each sketch's placement digest reads every body offset.
fn projected_with_offsets(blocks: usize, sketches: usize) -> (Document, Model) {
    use solidcraft_sketch::{LinkKind, LinkSource};
    let mut doc = Document::new("adopt offsets");
    let part = doc.add_component(Some("Part"), 0).unwrap();
    place(&mut doc, part, rigid(Vec3::new(30.0, -5.0, 2.0), Vec3::ZERO, Vec3::Z, 0.3));
    blocks_with_cuts(&mut doc, part, blocks, 0);
    let source = doc.add_feature(line_sketch(PlaneRef::Origin { name: "XY".into() }, Vec2::new(6.0, 4.0)), Some("Source")).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    for (k, b) in model.state().bodies.iter().enumerate() {
        doc.body_offsets.insert(b.name.clone(), rigid(Vec3::new(k as f64, 1.0, 0.0), Vec3::ZERO, Vec3::Z, 0.01 * k as f64));
    }
    let curve = doc.sketch(source).unwrap().curves[0].id.clone();
    let link = LinkSource::SketchCurve { sketch: source, curve };
    let resolved = crate::project::resolve(&doc, &BTreeMap::new(), &model.state(), &Plane::XY, LinkKind::Project, &link).unwrap();
    for _ in 0..sketches {
        let mut sk = Sketch::new();
        sk.add_link(LinkKind::Project, link.clone(), &resolved.geom).unwrap();
        let id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        doc.feature_mut(id).unwrap().component = part;
    }
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    (doc, model)
}

/// The body offsets written adopting the saved model of [`projected_with_offsets`], the
/// adoption's time and the time writing the offsets that many times takes on its own, in
/// milliseconds.
fn adopt_offsets_written(blocks: usize, sketches: usize) -> (usize, f64, f64) {
    let (doc, model) = projected_with_offsets(blocks, sketches);
    let saved = model.saved(&doc).expect("the model is saved");
    let start = std::time::Instant::now();
    let written = offsets_written(|| {
        Model::adopt(&doc, &saved).expect("the saved model is adopted");
    });
    let adopt_ms = start.elapsed().as_secs_f64() * 1e3;
    let start = std::time::Instant::now();
    for _ in 0..written {
        std::hint::black_box(serde_json::to_string(&doc.body_offsets).unwrap_or_default());
    }
    (written, adopt_ms, start.elapsed().as_secs_f64() * 1e3)
}

/// Adopting a saved model keys each result with the walk's one copy of the body offsets written
/// out: a key writing them for each sketch that read placements cost the offsets times those
/// sketches, as an evaluation did before (#28850).
#[test]
fn adopting_a_saved_model_writes_the_body_offsets_once_however_many_sketches_read_placements() {
    let (few, many) = (adopt_offsets_written(6, 2).0, adopt_offsets_written(6, 12).0);
    assert!(few >= 1, "no sketch read the body offsets");
    assert_eq!(few, many, "the offsets were written {few} times for 2 sketches, {many} for 12");
}

/// `cargo test -p solidcraft-doc --lib adopt_cost_ -- --ignored --nocapture`
#[test]
#[ignore]
fn adopt_cost_offsets() {
    for (blocks, sketches) in [(100, 100), (300, 300)] {
        let (written, adopt_ms, write_ms) = adopt_offsets_written(blocks, sketches);
        println!("ADOPT_COST_OFFSETS blocks={blocks} sketches={sketches} offsets_written={written} adopt_ms={adopt_ms:.2} write_ms={write_ms:.2}");
    }
}

/// #29636: an Import feature's warning names every refused solid first and never cuts one off;
/// the other warnings follow, three of them and how many more.
#[test]
fn an_import_warning_names_every_refused_solid_first() {
    let warnings = [
        "property `material property` has no text value; skipped",
        "solid 'Witness': 8 control points moved",
        "solid 'Witness': imported as surfaces: the outer shell is not closed",
        "a note",
        "another note",
        "solid 'Body143': not imported: the outer shell is not closed",
        "solid 'Body7': not imported: pcurves failed on 1 of 241 faces",
    ];
    assert_eq!(
        crate::eval::import_warning(&warnings).as_deref(),
        Some(concat!(
            "solid 'Body143': not imported: the outer shell is not closed; ",
            "solid 'Body7': not imported: pcurves failed on 1 of 241 faces; ",
            "property `material property` has no text value; skipped; solid 'Witness': 8 control points moved; ",
            "solid 'Witness': imported as surfaces: the outer shell is not closed (+2 more)"
        ))
    );
    // nothing refused: the first three as before
    assert_eq!(crate::eval::import_warning(&["a", "b", "c", "d"]).as_deref(), Some("a; b; c (+1 more)"));
    assert_eq!(crate::eval::import_warning::<&str>(&[]), None);
}

/// A Pattern or Mirror before a sketch that replays it reads the sketch's definition from
/// wherever it is in the timeline, so adopting the sketch must fingerprint from that replay too.
#[test]
fn a_replay_before_an_adopted_sketch_moves_the_fingerprint_start_back() {
    let mut doc = Document::new("replay before sketch");
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::new() }, Some("S")).unwrap();
    let mirror = doc
        .add_feature(
            FeatureKind::Mirror {
                features: vec![crate::FeatureId(sketch)],
                plane: PlaneRef::Origin { name: "YZ".into() },
                bodies: Vec::new(),
                combine: false,
                placements: Vec::new(),
            },
            Some("M"),
        )
        .unwrap();
    // The replay comes first in the timeline, its source after it.
    let at = doc.features.iter().position(|f| f.id == mirror).unwrap();
    let mirror = doc.features.remove(at);
    let mirror_id = mirror.id;
    let sketch_at = doc.features.iter().position(|f| f.id == sketch).unwrap();
    doc.features.insert(sketch_at, mirror);
    assert_eq!(super::Model::first_replaying_before(&doc, 1, &[sketch]), 0);
    assert_eq!(super::Model::first_replaying_before(&doc, 1, &[mirror_id]), 1, "its own source is not before it");
}

/// Hovering edge after edge of an imported body asked `whole_edge` of each, and each ask read the
/// body's exact record again (#7961: 1 to 1.6 s an edge on a ball screw). The pieces now come
/// from the table [`ModelBody::running_on`] works out once per geometry: the first ask makes it
/// and later ones read it, with the kernel's own answers. On the old code the asks left the
/// table unmade.
#[test]
fn whole_edges_of_one_body_are_read_from_one_table() {
    // a slot across a pin's top: the side's seam ends on one rim arc, two pieces of one edge
    let pin = kernel::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
    let slot = kernel::box_solid(Vec3::new(-1.0, -10.0, 9.0), Vec3::new(1.0, 10.0, 12.0)).unwrap();
    let slotted = kernel::boolean(&pin, &slot, kernel::BoolOp::Cut).unwrap().unwrap();
    let b = ModelBody::new("Pin".into(), slotted.clone(), 0);
    assert!(!b.running_on_ready());
    let edges = b.mesh().edges.len();
    assert!(edges > 0);
    let first = b.whole_edge(0);
    assert!(b.running_on_ready(), "the first ask makes the table");
    let table = b.running_on();
    let mut gathered = 0;
    for e in 0..edges + 2 {
        let got = if e == 0 { first.clone() } else { b.whole_edge(e) };
        assert_eq!(got, kernel::whole_edge(&slotted, e), "edge {e}");
        gathered += usize::from(got.len() == 2);
    }
    assert_eq!(gathered, 2, "the slotted rim arc's two pieces each gather both");
    assert!(Arc::ptr_eq(&table, &b.running_on()), "every ask read the one table");
}

/// A `ModelBody` whose `body` is replaced after its edge table was kept (a configuration clone
/// does this) answers from the new body, not from the old table: hovering the slotted pin's
/// rim after it became a plain pin gathers no pieces, and the old table stays as it was.
#[test]
fn whole_edges_after_a_body_replacement_follow_the_new_body() {
    let pin = kernel::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
    let slot = kernel::box_solid(Vec3::new(-1.0, -10.0, 9.0), Vec3::new(1.0, 10.0, 12.0)).unwrap();
    let slotted = kernel::boolean(&pin, &slot, kernel::BoolOp::Cut).unwrap().unwrap();
    let mut b = ModelBody::new("Pin".into(), slotted.clone(), 0);
    let edges = b.mesh().edges.len();
    let _ = b.whole_edge(0);
    let table = b.running_on();
    let old: Vec<_> = (0..edges).map(|e| table.whole_edge(e)).collect();
    assert!(old.iter().any(|g| g.len() == 2), "the slotted body has an edge in two pieces");
    b.body = pin.clone();
    assert!(!b.running_on_ready(), "the kept table is for the old body");
    for e in 0..edges + 2 {
        assert_eq!(b.whole_edge(e), kernel::whole_edge(&pin, e), "edge {e} follows the new body");
    }
    let still: Vec<_> = (0..edges).map(|e| table.whole_edge(e)).collect();
    assert_eq!(still, old, "the old table is left as it was");
}

/// #30729 review: after a `ModelBody`'s `body` is replaced, the table worked out for the new body
/// is kept in the old one's place, so asking again reuses it: before, every `running_on()` on
/// the replaced body worked a new table out and dropped it. The table is the new body's, and
/// the old table, held elsewhere, is untouched.
#[test]
fn a_replaced_body_keeps_its_own_edge_table() {
    let pin = kernel::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
    let slot = kernel::box_solid(Vec3::new(-1.0, -10.0, 9.0), Vec3::new(1.0, 10.0, 12.0)).unwrap();
    let slotted = kernel::boolean(&pin, &slot, kernel::BoolOp::Cut).unwrap().unwrap();
    let mut b = ModelBody::new("Pin".into(), pin.clone(), 0);
    let old = b.running_on();
    b.body = slotted.clone();
    let edges = b.mesh().edges.len();
    let first = b.running_on();
    assert!(b.running_on_ready(), "the replaced body's table is kept");
    assert!(Arc::ptr_eq(&first, &b.running_on()), "asked again, the one table");
    assert!(!Arc::ptr_eq(&first, &old), "a table of its own");
    for e in 0..edges + 2 {
        assert_eq!(first.whole_edge(e), kernel::whole_edge(&slotted, e), "edge {e} is the new body's");
    }
    assert!((0..edges).any(|e| first.whole_edge(e).len() == 2), "the slotted body has an edge in two pieces");
    assert!(first.complete() && old.complete(), "a solidcore body's table reads everything");
}

/// A 20 mm flange at 90 degrees on the free edge of a sheet at `p`.
fn sheet_flange(p: Vec3) -> FeatureKind {
    FeatureKind::SheetFlange {
        edges: vec![FlangeEdge::at(p)],
        height: "20 mm".into(),
        angle: "90 deg".into(),
        radius: None,
        position: "inside".into(),
        flip: false,
        body: None,
        corner_relief_shape: None,
        corner_relief: None,
        height_from: None,
        profile: None,
        bend_relief_shape: None,
        corners: Vec::new(),
        offset: None,
        start_setback: None,
        end_setback: None,
        start_extension: None,
        end_extension: None,
        k_factor: None,
        bend_allowance: None,
    }
}

/// `sheets` sheet metal bodies side by side, each a 150 x 100 flat sheet with a flange on each of
/// its four edges, then `boxes` small boxes apart from them, evaluated. Every feature builds.
fn flanged_sheets_then_boxes(sheets: usize, boxes: usize) -> Model {
    let mut doc = Document::new("flanged sheets");
    for i in 0..sheets {
        let x = 200.0 * i as f64;
        flat_sheet(&mut doc, Vec2::new(x, 0.0), 150.0, 100.0);
        for p in [Vec3::new(x + 75.0, 0.0, 2.5), Vec3::new(x + 75.0, 100.0, 2.5), Vec3::new(x, 50.0, 2.5), Vec3::new(x + 150.0, 50.0, 2.5)] {
            doc.add_feature(sheet_flange(p), None).unwrap();
        }
    }
    for k in 0..boxes {
        let corner = Vec3::new(20.0 * k as f64, 300.0, 0.0);
        let block = FeatureKind::Box {
            corner: point_expr(corner),
            length: "10".into(),
            width: "10".into(),
            height: "10".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        doc.add_feature(block, None).unwrap();
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    for r in &model.results {
        assert_eq!(r.error, None, "{} builds", r.name);
    }
    assert_eq!(model.state().surface_sheets.len(), sheets);
    model
}

/// A feature that leaves a sheet metal body as it was keeps the very sheet the state before it
/// holds: every state the timeline keeps held a deep copy of every sheet of the design, so a
/// design of many sheets and many features kept the sheets once per feature.
#[test]
fn a_feature_that_leaves_a_sheet_as_it_was_shares_it() {
    let model = flanged_sheets_then_boxes(2, 2);
    let (mut unchanged, mut shared) = (0, 0);
    for pair in model.results.windows(2) {
        let [before, after] = pair else { continue };
        for sheet in after.state.surface_sheets.iter() {
            let Some(old) = before.state.surface_sheets.iter().find(|s| s.body == sheet.body) else { continue };
            if old == sheet {
                unchanged += 1;
                shared += usize::from(std::ptr::eq(old, sheet));
            }
        }
    }
    // The first sheet through the second one's six features (its sketch, base and four flanges)
    // and both boxes, the second through the boxes: each kept, not copied.
    assert_eq!((unchanged, shared), (10, 10));
}

/// Measures what the states of a timeline of flanged sheets and boxes hold of the sheets: each
/// sheet held as a copy of its own (a state's sheet at an address no earlier state's sheet has),
/// the JSON size of those copies, and a clone of the last state.
#[test]
#[ignore = "measurement: cargo test -p solidcraft-doc --lib -- sheets_held_by_the_timeline_cost --ignored --nocapture"]
fn sheets_held_by_the_timeline_cost() {
    let (sheets, boxes) = (10, 100);
    let start = std::time::Instant::now();
    let model = flanged_sheets_then_boxes(sheets, boxes);
    let eval_ms = start.elapsed().as_secs_f64() * 1e3;
    let mut seen = std::collections::HashSet::new();
    let (mut refs, mut copies, mut bytes) = (0usize, 0usize, 0usize);
    for r in &model.results {
        for sheet in r.state.surface_sheets.iter() {
            refs += 1;
            if seen.insert(std::ptr::from_ref(sheet)) {
                copies += 1;
                bytes += serde_json::to_vec(sheet).map_or(0, |v| v.len());
            }
        }
    }
    let state = model.state();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(&state.surface_sheets).unwrap_or_default().hash(&mut h);
    let rounds = 200;
    let start = std::time::Instant::now();
    for _ in 0..rounds {
        std::hint::black_box((*state).clone());
    }
    let clone_us = start.elapsed().as_secs_f64() * 1e6 / rounds as f64;
    println!(
        "SHEETS_HELD sheets={sheets} features={} sheet_refs={refs} sheet_copies={copies} copy_json_bytes={bytes} sheets_digest={:016x} state_clone_us={clone_us:.1} eval_ms={eval_ms:.0}",
        model.results.len(),
        h.finish()
    );
}

/// `n` boxes, each its own body, evaluated and saved, and the model saved again with the state of
/// feature `unkept` left out, as a thinned file leaves it out.
fn boxes_saved_without_one_state(n: usize, unkept: usize) -> (Document, SavedModel, SavedModel) {
    let mut doc = Document::new("thinned boxes");
    for i in 0..n {
        let kind = FeatureKind::Box {
            corner: point_expr(Vec3::new(4.0 * i as f64, 0.0, 0.0)),
            length: "2".into(),
            width: "2".into(),
            height: "2".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        doc.add_feature(kind, None).unwrap();
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    let whole = model.saved(&doc).expect("saved model");
    let mut thinned = SavedModel { records: whole.records.clone(), bodies: whole.bodies.clone() };
    thinned.records["features"][unkept].as_object_mut().unwrap().remove("state");
    (doc, whole, thinned)
}

/// What an opened model caches: its results, the keys its features reached and the keys of its
/// cached states.
fn opened_cache(model: &Model) -> (Vec<(u64, u64, bool)>, Vec<(u64, u64)>, Vec<u64>) {
    let results = model.results.iter().map(|r| (r.fingerprint, r.state.digest(), r.error.is_some())).collect();
    let mut reached: Vec<(u64, u64)> = model.component_keys.iter().map(|(f, k)| (*f, *k)).collect();
    reached.sort_unstable();
    let mut states: Vec<u64> = model.cache.lock().unwrap().states.map.keys().copied().collect();
    states.sort_unstable();
    (results, reached, states)
}

/// A saved model missing a state is evaluated again where it is missing, and every result is
/// cached after that: the features before it are not keyed beforehand only to be dropped, and
/// taking just the final state keys none of them. Its results and cached states are the whole
/// model's.
#[test]
fn a_thinned_model_keys_its_features_only_where_it_caches_them() {
    let (doc, whole, thinned) = boxes_saved_without_one_state(6, 4);
    let (fast, keys) = eval_keys(|| Model::adopt_final_only(&doc, &thinned).unwrap());
    assert_eq!(fast.last_recomputed, 0);
    assert!(fast.has_unkept());
    assert_eq!(keys, 0, "the features before the missing state were keyed for nothing");

    let reference = Model::adopt(&doc, &whole).unwrap();
    assert_eq!(reference.last_recomputed, 0);
    let (reopened, keys) = eval_keys(|| Model::adopt(&doc, &thinned).unwrap());
    assert_eq!(reopened.last_recomputed, 1);
    assert!(!reopened.has_unkept());
    assert_eq!(opened_cache(&reopened), opened_cache(&reference));
    // The missing feature keyed by its evaluation, then each feature once as it is cached.
    let (_, evaluation) = eval_keys(|| {
        let mut again = Model::adopt_final_only(&doc, &thinned).unwrap();
        again.evaluate(&doc);
    });
    assert_eq!(keys, evaluation + doc.features.len());
}

/// Opening a saved model of many bodies missing one state: the cache keys worked out and the
/// time taken, for a state missing halfway and one missing just before the final state.
#[test]
#[ignore = "benchmark: run explicitly with -- --ignored --nocapture"]
fn thinned_model_opening_cost() {
    let n = 240;
    for unkept in [n / 2, n - 2] {
        let (doc, _, thinned) = boxes_saved_without_one_state(n, unkept);
        let (reopened, adopt_keys) = eval_keys(|| Model::adopt(&doc, &thinned).unwrap());
        assert!(!reopened.has_unkept());
        let (_, final_only_keys) = eval_keys(|| Model::adopt_final_only(&doc, &thinned).unwrap());
        let (mut adopt_ms, mut final_only_ms) = (f64::INFINITY, f64::INFINITY);
        for _ in 0..5 {
            let started = std::time::Instant::now();
            let model = Model::adopt(&doc, &thinned).unwrap();
            adopt_ms = adopt_ms.min(started.elapsed().as_secs_f64() * 1e3);
            drop(model);
            let started = std::time::Instant::now();
            let model = Model::adopt_final_only(&doc, &thinned).unwrap();
            final_only_ms = final_only_ms.min(started.elapsed().as_secs_f64() * 1e3);
            drop(model);
        }
        println!(
            "THINPASS n={n} unkept_at={unkept} adopt_keys={adopt_keys} final_only_keys={final_only_keys} adopt_ms={adopt_ms:.2} final_only_ms={final_only_ms:.2}"
        );
    }
}

/// A stack of parts on face-to-face joints, each part's sketch projecting a plane of the part
/// below it (a feature that reads placements, where a capture step solves the joints), then a
/// Capture Position. At those steps the joints name faces of parts not built yet. Returns the
/// design and the loose part's occurrence the capture moves.
fn stacked_capture_design(parts: usize) -> (Document, u64) {
    use crate::joints::{Joint, JointKind, JointOrigin, Snap};
    let mut doc = Document::new("stacked capture lookups");
    doc.add_user_param("dx", "25 mm", Some("mm"), None).unwrap();
    let comps: Vec<u64> = (0..parts).map(|k| doc.add_component(Some(&format!("P{k}")), 0).unwrap()).collect();
    let loose = doc.add_component(Some("Loose"), 0).unwrap();
    let occ = |doc: &Document, comp: u64| doc.occurrences.iter().find(|o| o.component == comp).unwrap().id;
    for (k, &comp) in comps.iter().enumerate() {
        if k > 0 {
            // A plane of the part below, projected into this part's sketch.
            let below = comps[k - 1];
            let plane = doc
                .add_feature(
                    FeatureKind::ConstructionPlane {
                        plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "YZ".into() }), distance: "5 mm".into() },
                    },
                    Some(&format!("Plane{k}")),
                )
                .unwrap();
            doc.feature_mut(plane).unwrap().component = below;
            let mut sk = Sketch::new();
            let p0 = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
            let p1 = sk.add_point(Vec2::new(10.0, 0.0), None).unwrap();
            sk.add_line_pts(p0, p1, None).unwrap();
            sk.add_link(
                solidcraft_sketch::LinkKind::Project,
                solidcraft_sketch::LinkSource::ConstructionPlane { feature: plane },
                &[solidcraft_sketch::LinkGeom::Line(Vec2::new(30.0, -5.0), Vec2::new(30.0, 5.0))],
            )
            .unwrap();
            let sk_id =
                doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some(&format!("S{k}"))).unwrap();
            doc.feature_mut(sk_id).unwrap().component = comp;
        }
        let id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(Vec3::new(0.0, 0.0, 10.0 * k as f64)),
                    length: "10 mm".into(),
                    width: "10 mm".into(),
                    height: "10 mm".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some(&format!("Box{k}")),
            )
            .unwrap();
        doc.feature_mut(id).unwrap().component = comp;
    }
    let id = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(50.0, 0.0, 0.0)),
                length: "5 mm".into(),
                width: "5 mm".into(),
                height: "5 mm".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            Some("LooseBox"),
        )
        .unwrap();
    doc.feature_mut(id).unwrap().component = loose;
    let mut seed = Model::new();
    seed.evaluate(&doc);
    for k in 1..parts {
        let pick = Vec3::new(5.0, 5.0, 10.0 * k as f64);
        let top = joints::face_name_at(&doc, &seed.state(), comps[k - 1], pick, false).unwrap();
        let bottom = joints::face_name_at(&doc, &seed.state(), comps[k], pick, false).unwrap();
        let (a, b) = (occ(&doc, comps[k - 1]), occ(&doc, comps[k]));
        doc.assembly.joints.push(Joint {
            id: 100 + k as u64,
            name: format!("J{k}"),
            kind: if k % 2 == 0 { JointKind::Rigid } else { JointKind::Revolute },
            a: JointOrigin::new(a, Snap::FaceCenter { pick, face: Some(top), x: None }),
            b: JointOrigin::new(b, Snap::FaceCenter { pick, face: Some(bottom), x: None }),
            values: if k % 2 == 0 { Vec::new() } else { vec![0.0] },
            limits: if k % 2 == 0 { Vec::new() } else { vec![None] },
            dynamics: Vec::new(),
            flip: true,
            offset: 0.0,
            offset_xy: [0.0; 2],
            angle: 0.0,
            suppressed: false,
            exprs: Default::default(),
            captured: None,
            base_values: None,
            base_exprs: Vec::new(),
            starts_at: None,
            constraint: None,
        });
    }
    let loose_occ = occ(&doc, loose);
    doc.add_feature(
        FeatureKind::CapturePosition {
            moves: vec![CapturedOccurrenceMove {
                occurrence: loose_occ,
                space: MoveSpace::Local,
                translate: ["dx".into(), "0".into(), "0".into()],
                origin: None,
                rotate_axis: None,
                angle: None,
                rotation: None,
                path: None,
            }],
            joints: vec![CapturedJoint { joint: 101, values: vec![0.3], exprs: Vec::new() }],
        },
        Some("Capture"),
    )
    .unwrap();
    doc.occurrences.iter_mut().find(|o| o.id == loose_occ).unwrap().base_transform = Some(IDENTITY);
    doc.assembly.joints.iter_mut().find(|j| j.id == 101).unwrap().base_values = Some(vec![0.0]);
    (doc, loose_occ)
}

/// Joint origins on a part's bodies looked up and not found while `f` runs on this thread.
fn failed_lookups(f: impl FnOnce()) -> usize {
    let before = joints::FAILED_LOOKUPS.with(Cell::get);
    f();
    joints::FAILED_LOOKUPS.with(Cell::get) - before
}

/// What an evaluation gave, to compare a model with one evaluated from scratch: each result's
/// id, fingerprint, error, warning, whether it was skipped and its bodies, then the placements
/// and joint values the captures resolved.
type Outcome = (Vec<ResultOutcome>, BTreeMap<u64, Mat>, BTreeMap<u64, CapturedJoint>);
type ResultOutcome = (u64, u64, Option<String>, Option<String>, bool, Vec<(String, u64, usize, u64)>);

/// [`Outcome`] of `model`.
fn evaluated_outcome(model: &Model) -> Outcome {
    let results: Vec<_> = model
        .results
        .iter()
        .map(|r| {
            let bodies: Vec<_> = r.state.bodies.iter().map(|b| (b.name.clone(), b.component, b.body.face_count(), b.body.size().to_bits())).collect();
            (r.id, r.fingerprint, r.error.clone(), r.warning.clone(), r.skipped, bodies)
        })
        .collect();
    (results, model.resolved_occurrences().clone(), model.resolved_joints().clone())
}

#[test]
fn a_capture_step_looks_for_a_missing_face_once_per_model_state() {
    let (mut doc, loose_occ) = stacked_capture_design(5);
    let mut model = Model::new();
    let first = failed_lookups(|| model.evaluate(&doc));
    // The faces of the parts above each sketch are not built yet where it is solved.
    assert!(first > 0, "the joints name faces not built yet at some capture steps");
    let fresh = |doc: &Document| {
        let mut cold = Model::new();
        cold.no_cache = true;
        cold.evaluate(doc);
        cold
    };
    assert_eq!(evaluated_outcome(&model), evaluated_outcome(&fresh(&doc)));

    // A placement change alone: the steps are solved on the same model states again, and the
    // faces missing from them are not looked for again.
    doc.set_param("dx", "40 mm", Some("mm"), None).unwrap();
    let moved = failed_lookups(|| model.evaluate(&doc));
    assert_eq!(model.last_recomputed, 1, "only the capture is evaluated again");
    assert_eq!(moved, 0, "the faces found missing on these states are not looked for again (was {first} per evaluation)");
    assert_eq!(evaluated_outcome(&model), evaluated_outcome(&fresh(&doc)));
    assert!(model.resolved_occurrences().contains_key(&loose_occ));

    // A captured joint value changed, then the design as it was (an undo).
    let before = doc.clone();
    if let Some(FeatureKind::CapturePosition { joints, .. }) = doc.features.last_mut().map(|f| &mut f.kind) {
        joints[0].values = vec![0.6];
    }
    assert_eq!(failed_lookups(|| model.evaluate(&doc)), 0);
    assert_eq!(evaluated_outcome(&model), evaluated_outcome(&fresh(&doc)));
    assert_eq!(failed_lookups(|| model.evaluate(&before)), 0);
    assert_eq!(evaluated_outcome(&model), evaluated_outcome(&fresh(&before)));

    // A joint that names a face no part has: it fails at every step, with the same error.
    let mut lost = before.clone();
    if let Some(j) = lost.assembly.joints.iter_mut().find(|j| j.id == 102)
        && let crate::joints::Snap::FaceCenter { face, .. } = &mut j.b.snap
    {
        *face = Some("F999999:top".into());
    }
    let first = failed_lookups(|| model.evaluate(&lost));
    assert_eq!(evaluated_outcome(&model), evaluated_outcome(&fresh(&lost)));
    lost.set_param("dx", "10 mm", Some("mm"), None).unwrap();
    // Only on the state the capture makes again, where the placements are taken at the end.
    let again = failed_lookups(|| model.evaluate(&lost));
    assert!(again <= 1 && first > again, "{again} lookups failed again, {first} the first time");
    assert_eq!(evaluated_outcome(&model), evaluated_outcome(&fresh(&lost)));
    let solved = joints::solve(&lost, &model.state());
    assert!(solved.errors.iter().any(|(id, _, _)| *id == 102), "{:?}", solved.errors);
}

#[test]
fn cam_profile_uses_retained_curves() {
    use crate::joints::cam::CamProfile;
    use crate::joints::{Joint, JointKind, JointOrigin, Snap};
    let mut doc = Document::new("cam");
    let comp = doc.add_component(Some("Cam"), 0).unwrap();
    // A 10 by 10 by 10 box has four retained edges in its top loop.
    let kind = FeatureKind::Box {
        corner: point_expr(Vec3::ZERO),
        length: "10".into(),
        width: "10".into(),
        height: "10".into(),
        operation: Operation::NewBody,
        centred: false,
        turn: None,
    };
    let id = doc.add_feature(kind, None).unwrap();
    doc.feature_mut(id).unwrap().component = comp;
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    let st = model.state();
    let occurrence = doc.occurrences.iter().find(|o| o.component == comp).unwrap().id;
    // The joint that turns the cam, and the profile picked on the cam's body.
    let origin = |occ: u64| JointOrigin::new(occ, Snap::Point { point: Vec3::ZERO, z: None, x: None });
    let joint = Joint {
        id: 1,
        name: "Cam".into(),
        kind: JointKind::Revolute,
        a: origin(0),
        b: origin(occurrence),
        values: Vec::new(),
        limits: Vec::new(),
        dynamics: Vec::new(),
        flip: false,
        offset: 0.0,
        angle: 0.0,
        suppressed: false,
        exprs: Default::default(),
        offset_xy: [0.0; 2],
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
    };
    let profile = CamProfile::Edges { occurrence, picks: vec![Vec3::new(5.0, 0.0, 10.0)], names: Vec::new() };
    let (points, placed, _) = crate::joints::cam::profile_points(&doc, &st, &profile, &joint, (&crate::IDENTITY, &crate::IDENTITY)).unwrap();
    // Intersecting z = 10 with [0, 10]^3 gives precisely these four vertices.
    // Subdividing the reference mesh's straight edges would add intermediate
    // points to the old mesh-derived loop, changing this exact list and its length.
    assert_eq!(placed, occurrence);
    let mut points = points;
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    assert_eq!(points, vec![Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 10.0, 10.0), Vec3::new(10.0, 0.0, 10.0), Vec3::new(10.0, 10.0, 10.0),]);
}

/// A live preview (unchecked, [`kernel::Validation::Off`]) of a design the window has built,
/// checked, takes the window's results rather than building them again: opening a round's
/// window rebuilt the round, and every feature before it, unchecked. Never the other way round:
/// a checked evaluation sharing the cache of an unchecked one builds every feature itself.
#[test]
fn a_preview_takes_checked_builds_and_a_checked_evaluation_never_takes_unchecked_ones() {
    let mut block = Document::new("rounded block");
    block
        .add_feature(
            serde_json::from_value(
                serde_json::json!({"type": "box", "corner": [0.0, 0.0, 0.0], "length": "10", "width": "10", "height": "10", "operation": "new_body"}),
            )
            .unwrap(),
            Some("Block"),
        )
        .unwrap();
    let (rounded, round) = with_feature(&block, "Round", serde_json::json!({"type": "fillet", "edges": [[10.0, 5.0, 10.0]], "radius": "2"}));
    for checked in [kernel::Validation::EachFeature, kernel::Validation::EachStep] {
        let mut window = Model::new();
        window.set_validation(checked);
        window.evaluate(&rounded);
        assert!(window.result(round).unwrap().error.is_none());
        // A fresh model on the window's cache alone: a copy of the window would carry its
        // results, which a model reuses before it asks the cache.
        let mut preview = Model::new();
        preview.cache = window.cache.clone();
        preview.set_preview(true);
        preview.set_validation(kernel::Validation::Off);
        preview.set_records_unchecked(true);
        let work = counted(|| preview.evaluate(&rounded));
        assert_eq!((work.blends, preview.last_recomputed), (0, 0), "{checked:?}: the preview built again what the window built");
        assert_eq!(preview.state().digest(), window.state().digest(), "{checked:?}");

        // The other way round: unchecked first, then a checked model sharing its cache (a model
        // keeps its own results when its mode changes, so another model asks the cache).
        let mut unchecked = Model::new();
        unchecked.set_validation(kernel::Validation::Off);
        unchecked.evaluate(&rounded);
        let mut later = Model::new();
        later.cache = unchecked.cache.clone();
        later.set_validation(checked);
        let work = counted(|| later.evaluate(&rounded));
        assert_eq!((work.blends, later.last_recomputed), (1, 2), "{checked:?}: a checked evaluation took an unchecked build");
    }
}

/// A modelled Thread with continuous flanks (as a new one is made) builds on a shaft and in a
/// hole, the same solid as its flanks in half turns: the joined flank walls meet the shaft's and
/// the hole's cylinders where the Boolean reads them right, and the screw-wall rule
/// (`solidcore` `boolean::screw_edge_run`) refuses none of them. The half-turn layout's cut is
/// the one measured against the closed form in `solidcore-ops`' sweep tests.
#[test]
fn a_default_modelled_thread_builds_as_its_half_turn_flanks_do() {
    for designation in ["M8", "1/4-20 UNC"] {
        let t = crate::thread_forms::read_thread(designation).unwrap();
        let (d, p) = (t.major_diameter, t.pitch);
        let h = 8.0 * p;
        for internal in [false, true] {
            let volume_with = |continuous: bool| {
                let mut doc = Document::new("thread");
                let pick = if internal {
                    block(&mut doc, "Part", Vec3::ZERO, [3.0 * d, 3.0 * d, h]);
                    doc.add_feature(cutter(Vec3::new(1.5 * d, 1.5 * d, -1.0), (d - p) / 2.0, h + 2.0), None).unwrap();
                    Vec3::new(1.5 * d + (d - p) / 2.0, 1.5 * d, h / 2.0)
                } else {
                    shaft(&mut doc, "Part", Vec3::ZERO, d / 2.0, h);
                    Vec3::new(d / 2.0, 0.0, h / 2.0)
                };
                let mut kind = marking(pick);
                if let FeatureKind::Thread { designation: des, modeled, continuous_flanks, series, .. } = &mut kind {
                    *des = Some(designation.into());
                    *modeled = true;
                    *continuous_flanks = continuous;
                    *series = t.series;
                }
                doc.add_feature(kind, None).unwrap();
                volume(&built(&doc), "Part")
            };
            let (joined, pieces) = (volume_with(true), volume_with(false));
            assert!((joined - pieces).abs() <= 1e-9 * pieces.abs(), "{designation} internal {internal}: continuous {joined}, half turns {pieces}");
        }
    }
}

/// #33792: a joint drive built every modelled thread of a design again though none of them read
/// anything the motion changes. A part turned by a joint is cut by a feature of the root part
/// (which reads where the part is, so it is built again on every drive), and every feature after
/// it then had to be known by the bodies it read alone. A thread on a screw that stands in a plate
/// read the screw but not the plate its box meets, which kept its change from being kept: it was
/// cut again, helix by helix, after any change before it. It reads the plate now, as its face naming
/// does.
#[test]
fn a_drive_keeps_a_modelled_thread_on_a_screw_standing_in_a_plate() {
    let (mut doc, fixed, turned) = grounded_and_turned_parts("screw in a plate");
    let block = |doc: &mut Document, comp: u64, corner: Vec3, size: [f64; 3], name: &str| {
        let kind = FeatureKind::Box {
            corner: point_expr(corner),
            length: size[0].to_string().into(),
            width: size[1].to_string().into(),
            height: size[2].to_string().into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        let id = doc.add_feature(kind, Some(name)).unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.component = comp;
        f.body_names = vec![name.into()];
        id
    };
    let plate = block(&mut doc, fixed, Vec3::new(300.0, -15.0, 0.0), [30.0, 30.0, 2.0], "Plate");
    let screw = doc
        .add_feature(
            FeatureKind::Cylinder {
                base: point_expr(Vec3::new(315.0, 0.0, 1.5)),
                axis: crate::dir_expr(Vec3::Z),
                radius: "3".into(),
                height: "8".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            Some("Screw"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(screw).unwrap();
        f.component = fixed;
        f.body_names = vec!["Screw".into()];
    }
    let mut seed = Model::new();
    seed.evaluate(&doc);
    let arm = seed.state().bodies.iter().find(|b| doc.model_body_component(b) == turned).map(|b| b.name.clone()).unwrap();
    // The root part's cut into the turned part: where the part is, the cut is.
    let cut = block(&mut doc, 0, Vec3::new(50.0, -103.0, 47.0), [4.0, 4.0, 4.0], "Pocket");
    {
        let f = doc.feature_mut(cut).unwrap();
        if let FeatureKind::Box { operation, .. } = &mut f.kind {
            *operation = Operation::Cut;
        }
        f.body_names = Vec::new();
        f.participants = vec![arm.clone()];
    }
    let mut thread = marking(Vec3::new(318.0, 0.0, 5.0));
    if let FeatureKind::Thread { modeled, designation, target_bodies, continuous_flanks, .. } = &mut thread {
        *modeled = true;
        *designation = Some("M6".into());
        *target_bodies = vec!["Screw".into()];
        *continuous_flanks = true;
    }
    let mut seed = Model::new();
    seed.evaluate(&doc);
    let names = face_point_names(&doc, &seed.state(), &thread, fixed).unwrap();
    assert!(names.iter().all(|n| !n.is_empty()), "{names:?}");
    let thread = doc.add_feature(thread, Some("ScrewThread")).unwrap();
    {
        let f = doc.feature_mut(thread).unwrap();
        f.component = fixed;
        f.face_names = names;
    }

    let mut doc = Arc::new(doc);
    let mut model = Model::new();
    let first = counted(|| assert!(model.evaluate_shared(&doc)));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert!(first.thread_cuts >= 1, "the first evaluation cuts the thread: {first:?}");
    for deg in [20.0, 45.0, 0.0] {
        let work = counted(|| assert!(turn_joint(&mut doc, &mut model, deg)));
        assert!(model.results.iter().all(|r| r.error.is_none()), "deg={deg}");
        // The cut across parts is the one feature that reads where the part is, so it is the only
        // one built again.
        assert_eq!(model.last_recomputed, 1, "deg={deg}: only the cut is built again: {work:?}");
        assert_eq!(work.thread_cuts, 0, "deg={deg}: the drive must not cut the thread again: {work:?}");
        assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&doc)), "deg={deg}: reuse must match a fresh evaluation");
        assert_world_bit_exact(&doc, &model, &format!("deg={deg}"));
    }

    // Soundness: what a thread reads is still read. The plate it stands in changing (thinner, so it
    // no longer reaches the screw's base) builds the thread again, and the result is the fresh one.
    let mut thinner = (*doc).clone();
    if let FeatureKind::Box { height, .. } = &mut thinner.feature_mut(plate).unwrap().kind {
        *height = "1".into();
    }
    let work = counted(|| model.evaluate(&thinner));
    assert!(model.results.iter().all(|r| r.error.is_none()));
    assert!(work.thread_cuts >= 1, "a changed plate cuts the thread again: {work:?}");
    assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&thinner)));
    // A body made to stand in the thread's box builds it again too.
    let mut crowded = thinner.clone();
    block(&mut crowded, fixed, Vec3::new(318.0, -2.0, 6.0), [6.0, 4.0, 2.0], "Washer");
    // Before the thread, so that the thread has it to read.
    let at = crowded.features.iter().position(|f| f.id == screw).unwrap() + 1;
    let moved = crowded.features.remove(crowded.features.len() - 1);
    crowded.features.insert(at, moved);
    let work = counted(|| model.evaluate(&crowded));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    assert!(work.thread_cuts >= 1, "a body in the thread's box cuts it again: {work:?}");
    assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&crowded)));
}

/// A thread whose neighbour changes on every drive (the turned arm sweeps through the box the
/// thread's face naming looks at) is built again as often as it must be, and always as a fresh
/// evaluation builds it.
#[test]
fn a_thread_beside_a_part_the_joint_moves_matches_a_fresh_evaluation_on_every_drive() {
    let (mut doc, fixed, turned) = grounded_and_turned_parts("screw beside the arm");
    let screw = doc
        .add_feature(
            FeatureKind::Cylinder {
                base: point_expr(Vec3::new(150.0, -100.0, 46.0)),
                axis: crate::dir_expr(Vec3::Z),
                radius: "3".into(),
                height: "8".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            Some("Screw"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(screw).unwrap();
        f.component = fixed;
        f.body_names = vec!["Screw".into()];
    }
    // The root part's cut into the turned part, which reads where the part is: the drive evaluates.
    let mut seed = Model::new();
    seed.evaluate(&doc);
    let arm = seed.state().bodies.iter().find(|b| doc.model_body_component(b) == turned).map(|b| b.name.clone()).unwrap();
    let pocket = doc
        .add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(50.0, -103.0, 47.0)),
                length: "4".into(),
                width: "4".into(),
                height: "4".into(),
                operation: Operation::Cut,
                centred: false,
                turn: None,
            },
            Some("Pocket"),
        )
        .unwrap();
    {
        let f = doc.feature_mut(pocket).unwrap();
        f.component = 0;
        f.body_names = Vec::new();
        f.participants = vec![arm];
    }
    let mut thread = marking(Vec3::new(153.0, -100.0, 50.0));
    if let FeatureKind::Thread { modeled, designation, target_bodies, continuous_flanks, .. } = &mut thread {
        *modeled = true;
        *designation = Some("M6".into());
        *target_bodies = vec!["Screw".into()];
        *continuous_flanks = true;
    }
    let mut seed = Model::new();
    seed.evaluate(&doc);
    let names = face_point_names(&doc, &seed.state(), &thread, fixed).unwrap();
    assert!(names.iter().all(|n| !n.is_empty()), "{names:?}");
    let thread = doc.add_feature(thread, Some("ScrewThread")).unwrap();
    {
        let f = doc.feature_mut(thread).unwrap();
        f.component = fixed;
        f.face_names = names;
    }
    let mut doc = Arc::new(doc);
    let mut model = Model::new();
    let first = counted(|| assert!(model.evaluate_shared(&doc)));
    assert!(first.thread_cuts >= 1, "{first:?}");
    for deg in [20.0, 45.0, 10.0, 0.0] {
        assert!(turn_joint(&mut doc, &mut model, deg), "deg={deg}: the cut across parts makes the drive evaluate");
        assert!(model.results.iter().all(|r| r.error.is_none()), "deg={deg}");
        assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&doc)), "deg={deg}");
        assert_world_bit_exact(&doc, &model, &format!("deg={deg}"));
    }
}

/// A still part and a turned part each carry `screws` plates with a screw standing in each; the
/// root part cuts into the turned part, drills the plates and puts a modelled thread on each screw,
/// all after the parts it reads.
fn many_screws_design(count: usize) -> Document {
    let (mut doc, fixed, turned) = grounded_and_turned_parts("many screws");
    let new_block = |doc: &mut Document, comp: u64, corner: Vec3, size: [f64; 3], name: &str| {
        let kind = FeatureKind::Box {
            corner: point_expr(corner),
            length: size[0].to_string().into(),
            width: size[1].to_string().into(),
            height: size[2].to_string().into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        let id = doc.add_feature(kind, Some(name)).unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.component = comp;
        f.body_names = vec![name.into()];
        id
    };
    let new_screw = |doc: &mut Document, comp: u64, base: Vec3, name: &str| {
        let id = doc
            .add_feature(
                FeatureKind::Cylinder {
                    base: point_expr(base),
                    axis: crate::dir_expr(Vec3::Z),
                    radius: "3".into(),
                    height: "8".into(),
                    operation: Operation::NewBody,
                    references: Vec::new(),
                },
                Some(name),
            )
            .unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.component = comp;
        f.body_names = vec![name.into()];
    };
    let mut plates = Vec::new();
    let mut screws = Vec::new();
    for k in 0..count {
        let x = k as f64 * 40.0;
        new_block(&mut doc, fixed, Vec3::new(300.0 + x, -15.0, 0.0), [30.0, 30.0, 2.0], &format!("SPlate{k}"));
        new_screw(&mut doc, fixed, Vec3::new(315.0 + x, 0.0, 1.5), &format!("SScrew{k}"));
        plates.push((format!("SPlate{k}"), Vec3::new(315.0 + x, 0.0, 0.0)));
        screws.push((format!("SScrew{k}"), Vec3::new(318.0 + x, 0.0, 5.0)));
        let x = k as f64 * 30.0;
        new_block(&mut doc, turned, Vec3::new(20.0 + x, -88.0, 45.0), [25.0, 25.0, 2.0], &format!("RPlate{k}"));
        new_screw(&mut doc, turned, Vec3::new(32.5 + x, -75.5, 46.0), &format!("RScrew{k}"));
        plates.push((format!("RPlate{k}"), Vec3::new(32.5 + x, -75.5, 45.0)));
        screws.push((format!("RScrew{k}"), Vec3::new(35.5 + x, -75.5, 50.0)));
    }
    let mut seed = Model::new();
    seed.evaluate(&doc);
    let arm = seed.state().bodies.iter().find(|b| doc.model_body_component(b) == turned).map(|b| b.name.clone()).unwrap();
    // Root-authored: the cut into the turned part (where the part is, the cut is) ...
    let cut = new_block(&mut doc, 0, Vec3::new(50.0, -103.0, 47.0), [4.0, 4.0, 4.0], "Pocket");
    {
        let f = doc.feature_mut(cut).unwrap();
        if let FeatureKind::Box { operation, .. } = &mut f.kind {
            *operation = Operation::Cut;
        }
        f.body_names = Vec::new();
        f.participants = vec![arm.clone()];
    }
    // ... holes through the plates, before the threads ...
    let hole = |doc: &mut Document, at: Vec3, plate: &str, name: &str| {
        let id = doc
            .add_feature(
                FeatureKind::Cylinder {
                    base: point_expr(at),
                    axis: crate::dir_expr(Vec3::Z),
                    radius: "1.5".into(),
                    height: "3".into(),
                    operation: Operation::Cut,
                    references: Vec::new(),
                },
                Some(name),
            )
            .unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.body_names = Vec::new();
        f.participants = vec![plate.into()];
    };
    for (i, (plate, at)) in plates.iter().enumerate() {
        hole(&mut doc, Vec3::new(at.x + 9.0, at.y, at.z - 0.5), plate, &format!("Hole{i}"));
    }
    // ... a modelled thread on each screw ...
    let state = {
        let mut m = Model::new();
        m.evaluate(&doc);
        m.state()
    };
    for (i, (name, at)) in screws.iter().enumerate() {
        let mut thread = marking(*at);
        if let FeatureKind::Thread { modeled, designation, target_bodies, continuous_flanks, .. } = &mut thread {
            *modeled = true;
            *designation = Some("M6".into());
            *target_bodies = vec![name.clone().into()];
            *continuous_flanks = true;
        }
        let names = face_point_names(&doc, &state, &thread, 0).unwrap();
        assert!(names.iter().all(|n| !n.is_empty()), "{names:?}");
        let id = doc.add_feature(thread, Some(&format!("Thread{i}"))).unwrap();
        doc.feature_mut(id).unwrap().face_names = names;
    }
    // ... and more holes after the threads.
    for (i, (plate, at)) in plates.iter().enumerate() {
        hole(&mut doc, Vec3::new(at.x - 9.0, at.y, at.z - 0.5), plate, &format!("LateHole{i}"));
    }

    doc
}

/// What a thread reads: a cosmetic one makes no body and names no face, so it reads its target
/// alone; a modelled one also reads the bodies standing in the box its face naming looks at (the
/// plate the screw stands in).
#[test]
fn a_cosmetic_thread_reads_only_its_target_and_a_modelled_one_reads_its_neighbours_too() {
    let mut doc = many_screws_design(1);
    let ids: Vec<u64> = doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Thread { .. })).map(|f| f.id).collect();
    assert_eq!(ids.len(), 2);
    let mut model = Model::new();
    assert!(model.evaluate_shared(&Arc::new(doc.clone())));
    let read_bodies = |doc: &Document, model: &Model, id: u64| {
        let st = model.state_before(id);
        let reads = doc.feature(id).unwrap().reads(doc, &BTreeMap::new(), &st).expect("the thread knows what it reads");
        reads.bodies.iter().map(|&i| st.bodies[i].name.to_string()).collect::<Vec<_>>()
    };
    for &id in &ids {
        let modelled = read_bodies(&doc, &model, id);
        assert!(modelled.len() >= 2, "a modelled thread reads the plate its screw stands in: {modelled:?}");
        if let FeatureKind::Thread { modeled, .. } = &mut doc.feature_mut(id).unwrap().kind {
            *modeled = false;
        }
        let mut cosmetic_model = Model::new();
        assert!(cosmetic_model.evaluate_shared(&Arc::new(doc.clone())));
        let cosmetic = read_bodies(&doc, &cosmetic_model, id);
        assert_eq!(cosmetic.len(), 1, "a cosmetic thread reads its target alone: {cosmetic:?}");
        assert!(modelled.contains(&cosmetic[0]), "{modelled:?} {cosmetic:?}");
    }
}

/// A drive to a pose the cache serves measures a few boxes for each thread, not the box of every
/// body of the model for each: a modelled thread looks at the box of every body to find those
/// standing in its own, in every state it is looked up in, and a design with a thread for each
/// screw measured them all, for each thread, on every drive however much of it the cache served.
#[test]
fn a_drive_to_a_pose_the_cache_serves_measures_boxes_for_the_threads_only_not_for_every_body() {
    let mut doc = Arc::new(many_screws_design(3));
    let mut model = Model::new();
    assert!(model.evaluate_shared(&doc));
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    let threads = doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Thread { .. })).count();
    assert_eq!(threads, 6);
    for deg in [20.0, 45.0, 0.0] {
        assert!(turn_joint(&mut doc, &mut model, deg));
    }
    for deg in [20.0, 45.0, 0.0, 45.0, 20.0] {
        let work = counted(|| assert!(turn_joint(&mut doc, &mut model, deg)));
        assert_eq!(work.thread_cuts, 0, "deg={deg}: {work:?}");
        // A dozen boxes (of the bodies a pose remakes) for each thread; every body for each thread measured 267.
        assert!(work.tight_boxes <= 16 * threads, "deg={deg}: a pose the cache serves measures the boxes of the bodies of the model again: {work:?}");
        assert_eq!(full_eval_snapshot(&model), full_eval_snapshot(&cold_model(&doc)), "deg={deg}");
    }
}

/// What a thread reads beside its target is the bodies whose boxes meet the box its face naming
/// looks at, as a fresh measurement of every body finds them, whatever happens to the bodies after
/// their boxes were measured: one added (first, last), removed, renamed (a neighbour; the target),
/// reordered, or given other geometry under its name.
#[test]
fn what_a_thread_reads_beside_its_target_follows_bodies_added_removed_renamed_reordered_and_replaced() {
    use super::{more, thread_naming_box, with_overlapping_bodies};
    let doc = many_screws_design(3);
    let mut model = Model::new();
    model.evaluate(&doc);
    let (f, state) = model
        .results
        .iter()
        .find_map(|r| {
            let f = doc.feature(r.id)?;
            matches!(&f.kind, FeatureKind::Thread { modeled: true, target_bodies, .. } if target_bodies.iter().any(|n| n.as_ref() == "SScrew0"))
                .then(|| (f, r.state.clone()))
        })
        .unwrap();
    let FeatureKind::Thread { target_bodies, .. } = &f.kind else { return };
    let targets = |st: &ModelState| -> Option<Vec<usize>> {
        let mut read: Vec<usize> = target_bodies.iter().map(|n| st.bodies.iter().position(|b| b.name == n.as_ref())).collect::<Option<_>>()?;
        read.sort_unstable();
        read.dedup();
        Some(read)
    };
    // What the search finds with the boxes the bodies keep once measured.
    let found = |st: &ModelState| with_overlapping_bodies(st, targets(st)?, |prev| thread_naming_box(f, prev));
    // What it finds with every box measured afresh, from a body of its own.
    let fresh = |st: &ModelState| {
        let target = targets(st)?;
        let boxes: Vec<_> =
            target.iter().map(|&i| thread_naming_box(f, &ModelBody::new(String::new(), st.bodies[i].body.clone(), 0))).collect::<Option<_>>()?;
        let mut all = target.clone();
        for (j, b) in st.bodies.iter().enumerate() {
            if b.body.is_mesh() || target.contains(&j) {
                continue;
            }
            let near = match more::exact_box(&b.body) {
                Some(bx) => boxes.iter().any(|bb| !more::boxes_apart(&Some(*bb), &Some(bx))),
                None => true,
            };
            if near {
                all.push(j);
            }
        }
        all.sort_unstable();
        Some(all)
    };
    let check = |label: &str, st: &ModelState| {
        let want = fresh(st);
        assert_eq!(found(st), want, "{label}");
        assert_eq!(found(st), want, "{label}, again");
        want
    };
    let base = (*state).clone();
    let index = |st: &ModelState, name: &str| st.bodies.iter().position(|b| b.name == name).unwrap();
    let (screw, plate, far) = (index(&base, "SScrew0"), index(&base, "SPlate0"), index(&base, "RPlate0"));
    let kept = check("as made", &base).unwrap();
    assert!(kept.contains(&plate) && kept.contains(&screw) && !kept.contains(&far), "{kept:?}");

    let mut st = base.clone();
    st.bodies.remove(plate);
    assert_eq!(check("neighbour removed", &st).unwrap().len(), kept.len() - 1);
    for (label, at) in [("neighbour added first", 0), ("neighbour added last", base.bodies.len())] {
        let mut st = base.clone();
        let mut extra = base.bodies[plate].clone();
        extra.name = "Extra".to_owned();
        st.bodies.insert(at, extra);
        assert!(check(label, &st).unwrap().contains(&at), "{label}");
    }
    let mut st = base.clone();
    st.bodies[plate].name = "Renamed".to_owned();
    check("neighbour renamed", &st).unwrap();
    let mut st = base.clone();
    st.bodies[screw].name = "Renamed".to_owned();
    assert_eq!(check("target renamed", &st), None);
    let mut st = base.clone();
    st.bodies.swap(plate, screw);
    check("neighbour and target swapped", &st).unwrap();
    let mut st = base.clone();
    st.bodies.swap(plate, far);
    assert_ne!(check("neighbour and a far body swapped", &st).unwrap(), kept);
    // The same name over other geometry: the neighbour's body is a far plate's; the target's too.
    let mut st = base.clone();
    st.bodies[plate].body = base.bodies[far].body.clone();
    assert!(!check("neighbour's geometry replaced", &st).unwrap().contains(&plate));
    let mut st = base.clone();
    st.bodies[screw].body = base.bodies[far].body.clone();
    check("target's geometry replaced", &st);
    assert_eq!(check("as made, again", &base).as_ref(), Some(&kept));
}

/// A modelled thread's result stays inside the box its face naming is read in
/// ([`super::thread_naming_box`], with the bodies standing in it read), on shafts a little under
/// the size of threads up to 3 mm pitch, which the thread grows to its size: the bodies the naming
/// votes against are those whose boxes meet the result's, so they must be among those read.
#[test]
fn a_modelled_threads_result_stays_inside_the_box_its_naming_is_read_in() {
    use super::thread_naming_box;
    let mut checked = 0;
    for (radius, designation) in [(2.2, "M5"), (2.9, "M6"), (3.6, "M8"), (4.4, "M10"), (5.4, "M12"), (7.2, "M16"), (9.0, "M20"), (10.8, "M24")] {
        let mut doc = Document::new("thread box");
        let screw = doc
            .add_feature(
                FeatureKind::Cylinder {
                    base: point_expr(Vec3::ZERO),
                    axis: crate::dir_expr(Vec3::Z),
                    radius: radius.to_string().into(),
                    height: "8".into(),
                    operation: Operation::NewBody,
                    references: Vec::new(),
                },
                Some("Screw"),
            )
            .unwrap();
        doc.feature_mut(screw).unwrap().body_names = vec!["Screw".into()];
        let mut kind = marking(Vec3::new(radius, 0.0, 4.0));
        if let FeatureKind::Thread { modeled, designation: d, target_bodies, continuous_flanks, .. } = &mut kind {
            *modeled = true;
            *d = Some(designation.into());
            *target_bodies = vec!["Screw".into()];
            *continuous_flanks = true;
        }
        let mut seed = Model::new();
        seed.evaluate(&doc);
        let Ok(names) = face_point_names(&doc, &seed.state(), &kind, 0) else { continue };
        let thread = doc.add_feature(kind, Some("Thread")).unwrap();
        doc.feature_mut(thread).unwrap().face_names = names;
        let mut model = Model::new();
        model.evaluate(&doc);
        let at = model.results.iter().position(|r| r.id == thread).unwrap();
        if model.results[at].error.is_some() {
            continue;
        }
        let before = model.results[at - 1].state.body("Screw").unwrap().clone();
        let after = model.results[at].state.body("Screw").unwrap().clone();
        let bb = thread_naming_box(doc.feature(thread).unwrap(), &before).unwrap();
        let mb = after.mesh_bounds();
        assert!(bb.contains(mb.min) && bb.contains(mb.max), "{designation} on radius {radius}: result {mb:?} outside the box {bb:?}");
        checked += 1;
    }
    assert!(checked >= 6, "{checked} threads built");
}

// ---- twin screws: neighbours that take part in a thread's face naming ----
fn twin_add(doc: &mut Document, comp: u64, kind: FeatureKind, name: &str, body: Option<&str>, on: Option<&str>) -> u64 {
    let id = doc.add_feature(kind, Some(name)).unwrap();
    let f = doc.feature_mut(id).unwrap();
    f.component = comp;
    f.body_names = body.map(|b| b.into()).into_iter().collect();
    f.participants = on.map(|b| b.into()).into_iter().collect();
    id
}

fn twin_cyl(base: Vec3, r: f64, h: f64, op: Operation) -> FeatureKind {
    FeatureKind::Cylinder {
        base: point_expr(base),
        axis: crate::dir_expr(Vec3::Z),
        radius: r.to_string().into(),
        height: h.to_string().into(),
        operation: op,
        references: Vec::new(),
    }
}

fn twin_thread(p: Vec3, target: &str) -> FeatureKind {
    let mut t = marking(p);
    if let FeatureKind::Thread { modeled, designation, target_bodies, continuous_flanks, .. } = &mut t {
        *modeled = true;
        *designation = Some("M6".into());
        *target_bodies = vec![target.into()];
        *continuous_flanks = true;
    }
    t
}

/// A modelled thread on body `target` at `p` (names picked in `doc` as it stands), added to `doc`.
fn twin_add_thread(doc: &mut Document, comp: u64, p: Vec3, target: &str, name: &str) -> u64 {
    let kind = twin_thread(p, target);
    let mut seed = Model::new();
    seed.evaluate(doc);
    let names = face_point_names(doc, &seed.state(), &kind, comp).unwrap();
    let id = twin_add(doc, comp, kind, name, None, None);
    doc.feature_mut(id).unwrap().face_names = names;
    id
}

fn twin_chamfer(doc: &mut Document, comp: u64, p: Vec3, name: String) -> u64 {
    let id = twin_add(
        doc,
        comp,
        FeatureKind::Chamfer {
            edges: vec![Position(p)],
            distance: "0.3".into(),
            distance2: None,
            angle: None,
            flip: false,
            body: Some("Screw".into()),
            tangent_chain: false,
            measure: crate::ChamferMeasure::NEW,
        },
        "Cham",
        None,
        None,
    );
    doc.feature_mut(id).unwrap().edge_names = vec![name];
    id
}

fn twin_names(doc: &Document, body: &str) -> Vec<String> {
    let m = cold_model(doc);
    let st = m.state();
    st.body(body).map(|b| (*crate::naming::face_names(b)).clone()).unwrap_or_default()
}

fn twin_edge(doc: &Document, p: Vec3) -> String {
    let m = cold_model(doc);
    let st = m.state();
    st.body("Screw").map(|b| crate::naming::edge_names_at(b, &[p])[0].clone()).unwrap_or_default()
}

/// A point on each face of `body` that has a triangle between the heights `z`, by face.
fn twin_face_points(doc: &Document, body: &str, z: (f64, f64)) -> Vec<Vec3> {
    let m = cold_model(doc);
    let st = m.state();
    let Some(b) = st.body(body) else { return Vec::new() };
    let mesh = b.mesh();
    let mut seen = std::collections::BTreeMap::new();
    for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        if let Some([a, b2, c]) = mesh.tri(t) {
            let p = (a + b2 + c) * (1.0 / 3.0);
            if p.z > z.0 && p.z < z.1 {
                seen.entry(*f as usize).or_insert(p);
            }
        }
    }
    seen.into_values().collect()
}

/// Deletes (heals over) a face of the screw picked by its name; the first of the screw's
/// faces between the heights `z` whose name the pick finds.
fn twin_add_face_pick(doc: &mut Document, comp: u64, z: (f64, f64)) -> bool {
    for p in twin_face_points(doc, "Screw", z) {
        let kind = FeatureKind::DeleteFace { faces: vec![crate::FacePick(p)], body: None, heal: true, grow: false };
        let mut seed = Model::new();
        seed.evaluate(doc);
        let Ok(names) = face_point_names(doc, &seed.state(), &kind, comp) else { continue };
        if names.iter().any(|n| n.is_empty()) {
            continue;
        }
        let id = twin_add(doc, comp, kind, "DelFace", None, None);
        doc.feature_mut(id).unwrap().face_names = names;
        return true;
    }
    false
}

struct TwinScene {
    doc: Document,
    tube: u64,
    bore: u64,
    screw: u64,
    /// Each twin screw's feature and its thread's.
    twins: Vec<(u64, u64)>,
}

/// Twin screws (each with the thread the screw has, in the same place) before a tube with a bore
/// (the screw's own shaft), then the screw with a modelled thread, and later features that pick
/// its top rim by edge name and one of its faces by face name.
fn twin_scene(twins: usize) -> TwinScene {
    twin_scene_in(Document::new("twin screws"), 0, 0, twins)
}

/// [`twin_scene`] in `doc`, the twins and the tube in the part `tc`, the screw in the part `sc`.
fn twin_scene_in(mut doc: Document, tc: u64, sc: u64, twins: usize) -> TwinScene {
    let mark = Vec3::new(3.0, 0.0, 3.0);
    let mut twin_ids = Vec::new();
    for k in 0..twins {
        let n = format!("Twin{k}");
        let c = twin_add(&mut doc, tc, twin_cyl(Vec3::new(0.0, 0.0, -1.0), 3.0, 8.0, Operation::NewBody), &n, Some(&n), None);
        let t = twin_add_thread(&mut doc, tc, mark, &n, &format!("TwinThread{k}"));
        twin_ids.push((c, t));
    }
    let tube = twin_add(&mut doc, tc, twin_cyl(Vec3::ZERO, 8.0, 10.0, Operation::NewBody), "Tube", Some("Tube"), None);
    let bore = twin_add(&mut doc, tc, twin_cyl(Vec3::new(0.0, 0.0, -1.0), 3.0, 12.0, Operation::Cut), "Bore", None, Some("Tube"));
    let screw = twin_add(&mut doc, sc, twin_cyl(Vec3::new(0.0, 0.0, -1.0), 3.0, 8.0, Operation::NewBody), "Screw", Some("Screw"), None);
    twin_add_thread(&mut doc, sc, mark, "Screw", "Thread");
    // The top rim: the bottom one runs into the thread, and a chamfer cannot end on it.
    let p = Vec3::new(3.0, 0.0, 7.0);
    let name = twin_edge(&doc, p);
    twin_chamfer(&mut doc, sc, p, name);
    assert!(twin_add_face_pick(&mut doc, sc, (1.0, 6.0)), "a face of the screw to pick by name");
    TwinScene { doc, tube, bore, screw, twins: twin_ids }
}

fn twin_edit(g: &TwinScene, what: &str) -> Document {
    let mut d = g.doc.clone();
    let set_radius = |d: &mut Document, id: u64, r: &str| {
        if let FeatureKind::Cylinder { radius, .. } = &mut d.feature_mut(id).unwrap().kind {
            *radius = r.into();
        }
    };
    match what {
        "tube thinner" => set_radius(&mut d, g.tube, "5"),
        "tube suppressed" => {
            d.feature_mut(g.tube).unwrap().suppressed = true;
            d.feature_mut(g.bore).unwrap().suppressed = true;
        }
        "screw first" => {
            let at = d.features.iter().position(|f| f.id == g.screw).unwrap();
            let moved = d.features.remove(at);
            d.features.insert(0, moved);
        }
        "twins swapped" => {
            for pair in [(g.twins[0].0, g.twins[1].0), (g.twins[0].1, g.twins[1].1)] {
                let a = d.features.iter().position(|f| f.id == pair.0).unwrap();
                let b = d.features.iter().position(|f| f.id == pair.1).unwrap();
                d.features.swap(a, b);
            }
        }
        "first twin suppressed" => {
            d.feature_mut(g.twins[0].0).unwrap().suppressed = true;
            d.feature_mut(g.twins[0].1).unwrap().suppressed = true;
        }
        "first twin thread changed" => {
            if let FeatureKind::Thread { designation, .. } = &mut d.feature_mut(g.twins[0].1).unwrap().kind {
                *designation = Some("M8".into());
            }
        }
        _ => panic!("{what}"),
    }
    d
}

/// The model takes `d` and is the one a fresh evaluation of `d` makes, notes and errors included.
fn twin_step(label: &str, d: &Document, model: &mut Model) {
    model.evaluate(d);
    twin_same(label, d, model);
}

fn twin_same(label: &str, d: &Document, model: &Model) {
    let cold = cold_model(d);
    let notes = |m: &Model| {
        m.results
            .iter()
            .filter(|r| r.error.is_some() || r.warning.is_some())
            .map(|r| (r.name.clone(), r.error.clone(), r.warning.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(notes(model), notes(&cold), "{label}: notes");
    assert!(full_eval_snapshot(model) == full_eval_snapshot(&cold), "{label}: the kept model differs from a fresh evaluation");
}

/// Twin screws with the same thread in the same place, before the screw and the tube it stands in,
/// take part in the naming of the screw's thread: its faces are named from the twin's, a later
/// feature picks one of them by name and chamfers the screw's rims by edge name. Whatever is done
/// to the neighbours (their order swapped, a thread changed, one removed, the screw put before
/// them), the model kept is the model a fresh evaluation makes, also when it was saved and opened.
#[test]
fn a_thread_named_beside_twin_screws_matches_a_fresh_evaluation_after_each_change() {
    let g = twin_scene(2);
    let names = |d: &Document| twin_names(d, "Screw");
    // The neighbours do take part: other names without them, other names in the other order.
    let mut bare = g.doc.clone();
    for (screw, thread) in &g.twins {
        bare.feature_mut(*screw).unwrap().suppressed = true;
        bare.feature_mut(*thread).unwrap().suppressed = true;
    }
    assert_ne!(names(&g.doc), names(&bare), "the twins name the thread's faces");
    assert_ne!(names(&g.doc), names(&twin_edit(&g, "twins swapped")), "the order of the twins is what names them");

    let mut model = Model::new();
    twin_step("first evaluation", &g.doc, &mut model);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    for what in ["twins swapped", "first twin thread changed", "first twin suppressed", "screw first", "tube suppressed"] {
        twin_step(what, &twin_edit(&g, what), &mut model);
        twin_step(&format!("{what}, and back"), &g.doc, &mut model);
    }
    // Saved, opened, then changed.
    let saved = model.saved(&g.doc).unwrap();
    let mut reopened = Model::adopt(&g.doc, &saved).unwrap();
    twin_step("opened", &g.doc, &mut reopened);
    twin_step("opened, twins swapped", &twin_edit(&g, "twins swapped"), &mut reopened);
}

/// The same with the screw and its neighbours in different parts, on several cores: a first
/// evaluation takes the results prefetched on other cores only where they are the ones evaluating
/// in order would make.
#[test]
fn a_thread_named_beside_a_twin_screw_in_another_part_matches_a_fresh_evaluation_on_several_cores() {
    let mut doc = Document::new("twin screws in parts");
    let a = doc.add_component(Some("A"), 0).unwrap();
    let b = doc.add_component(Some("B"), 0).unwrap();
    let g = twin_scene_in(doc, a, b, 1);
    let mut model = Model::new();
    super::parallel::with_cores(4, || {
        model.evaluate(&g.doc);
    });
    twin_same("first evaluation, 4 cores", &g.doc, &model);
    for what in ["tube suppressed", "first twin suppressed", "screw first"] {
        let d = twin_edit(&g, what);
        super::parallel::with_cores(4, || {
            model.evaluate(&d);
        });
        twin_same(&format!("{what}, 4 cores"), &d, &model);
    }
}

/// A twin screw in a part the joint turns, with its own thread, beside a screw in the still part
/// that the root part threads and chamfers (by edge and by face name): the drive restores the
/// screw's thread while its neighbour moves and arrives in its box, and each pose is the model a
/// fresh evaluation makes.
#[test]
fn a_drive_that_moves_a_twin_screw_beside_a_thread_matches_a_fresh_evaluation_at_every_pose() {
    let (mut doc, fixed, turned) = grounded_and_turned_parts("twin screw on the arm");
    // The twin is placed so that the turn to 20 degrees brings it onto the screw.
    let a = 20f64.to_radians();
    let (cx, cy) = (150.0 * a.det_cos(), -100.0 - 150.0 * a.det_sin());
    twin_add(&mut doc, turned, twin_cyl(Vec3::new(cx, cy, 46.0), 3.0, 8.0, Operation::NewBody), "Twin0", Some("Twin0"), None);
    twin_add_thread(&mut doc, turned, Vec3::new(cx + 3.0, cy, 50.0), "Twin0", "TwinThread");
    twin_add(&mut doc, fixed, twin_cyl(Vec3::new(150.0, -100.0, 46.0), 3.0, 8.0, Operation::NewBody), "Screw", Some("Screw"), None);
    let mut seed = Model::new();
    seed.evaluate(&doc);
    let arm = seed.state().bodies.iter().find(|b| doc.model_body_component(b) == turned).map(|b| b.name.clone()).unwrap();
    // The root part's cut into the arm reads where the arm is: every drive evaluates.
    let cut = FeatureKind::Box {
        corner: point_expr(Vec3::new(50.0, -103.0, 47.0)),
        length: "4".into(),
        width: "4".into(),
        height: "4".into(),
        operation: Operation::Cut,
        centred: false,
        turn: None,
    };
    twin_add(&mut doc, 0, cut, "Pocket", None, Some(&arm));
    twin_add_thread(&mut doc, 0, Vec3::new(153.0, -100.0, 50.0), "Screw", "Thread");
    let p = Vec3::new(153.0, -100.0, 54.0);
    let edge = twin_edge(&doc, p);
    twin_chamfer(&mut doc, 0, p, edge);
    assert!(twin_add_face_pick(&mut doc, 0, (47.0, 53.0)));
    let mut doc = Arc::new(doc);
    let mut model = Model::new();
    assert!(model.evaluate_shared(&doc));
    twin_same("start", &doc, &model);
    for deg in [20.0, -20.0, 0.0, 20.0] {
        assert!(turn_joint(&mut doc, &mut model, deg), "deg={deg}: the cut makes the drive evaluate");
        twin_same(&format!("deg {deg}"), &doc, &model);
    }
}

/// Moving the part that holds the bodies beside a modelled thread leaves the thread alone: the
/// bodies are named in the frames they are stored in, which a joint does not change, so what the
/// thread's faces are named from is the same wherever the parts stand. Screws in the still part
/// are threaded from the root part and stand in plates of the turned part; the joint turns, an
/// unrelated feature is edited and the joint turns again, with another feature making each drive
/// evaluate: no thread is cut again, and every pose is the model a fresh evaluation makes.
#[test]
fn moving_the_part_that_holds_the_plates_cuts_no_thread_again() {
    let (mut doc, fixed, turned) = grounded_and_turned_parts("plates in the turned part");
    let plate = |at: Vec3| FeatureKind::Box {
        corner: point_expr(at),
        length: "12".into(),
        width: "12".into(),
        height: "2".into(),
        operation: Operation::NewBody,
        centred: false,
        turn: None,
    };
    for (k, x) in [300.0, 330.0].into_iter().enumerate() {
        let (plate_name, screw_name) = (format!("Plate{k}"), format!("Screw{k}"));
        twin_add(&mut doc, turned, plate(Vec3::new(x - 6.0, -6.0, 0.0)), &plate_name, Some(plate_name.as_str()), None);
        twin_add(&mut doc, fixed, twin_cyl(Vec3::new(x, 0.0, -1.0), 3.0, 8.0, Operation::NewBody), &screw_name, Some(screw_name.as_str()), None);
    }
    let mut seed = Model::new();
    seed.evaluate(&doc);
    let arm = seed.state().bodies.iter().find(|b| doc.model_body_component(b) == turned).map(|b| b.name.clone()).unwrap();
    // The root part's cut into the arm reads where the arm is: every drive evaluates.
    let pocket = |size: &str| FeatureKind::Box {
        corner: point_expr(Vec3::new(50.0, -103.0, 47.0)),
        length: size.into(),
        width: "4".into(),
        height: "4".into(),
        operation: Operation::Cut,
        centred: false,
        turn: None,
    };
    let cut = twin_add(&mut doc, 0, pocket("4"), "Pocket", None, Some(&arm));
    for (k, x) in [300.0, 330.0].into_iter().enumerate() {
        twin_add_thread(&mut doc, 0, Vec3::new(x + 3.0, 0.0, 3.0), &format!("Screw{k}"), &format!("Thread{k}"));
    }
    let mut doc = Arc::new(doc);
    let mut model = Model::new();
    let first = counted(|| assert!(model.evaluate_shared(&doc)));
    assert_eq!(first.thread_cuts, 2, "{first:?}");
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    for deg in [20.0, 45.0] {
        let work = counted(|| assert!(turn_joint(&mut doc, &mut model, deg)));
        assert_eq!(work.thread_cuts, 0, "deg={deg}: {work:?}");
        twin_same(&format!("deg {deg}"), &doc, &model);
    }
    // An unrelated feature edited, then the joint turned again.
    let edited = Arc::make_mut(&mut doc);
    if let FeatureKind::Box { length, .. } = &mut edited.feature_mut(cut).unwrap().kind {
        *length = "5".into();
    }
    let work = counted(|| {
        model.evaluate_shared(&doc);
    });
    assert_eq!(work.thread_cuts, 0, "the cut edited: {work:?}");
    twin_same("the cut edited", &doc, &model);
    for deg in [10.0, 0.0, 20.0] {
        let work = counted(|| assert!(turn_joint(&mut doc, &mut model, deg)));
        assert_eq!(work.thread_cuts, 0, "deg={deg}, after the edit: {work:?}");
        twin_same(&format!("deg {deg}, after the edit"), &doc, &model);
    }
}

/// A design with a cosmetic thread on each of many screws, edited many times, keeps nothing of its
/// bodies once it is dropped: a cosmetic thread makes no body and reads none beside its target,
/// and what a modelled one reads is worked out from the boxes the bodies keep, not kept itself.
#[test]
fn many_cosmetic_threads_edited_many_times_hold_no_body_once_the_model_is_dropped() {
    let mut doc = Document::new("cosmetic threads");
    let at = |k: usize| Vec3::new(20.0 * (k % 10) as f64, 20.0 * (k / 10) as f64, 0.0);
    let mut plates = Vec::new();
    for k in 0..100 {
        let (plate_name, screw_name) = (format!("Plate{k}"), format!("Screw{k}"));
        let kind = FeatureKind::Box {
            corner: point_expr(at(k) + Vec3::new(-6.0, -6.0, 0.0)),
            length: "12".into(),
            width: "12".into(),
            height: "2".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        plates.push(twin_add(&mut doc, 0, kind, &plate_name, Some(plate_name.as_str()), None));
        twin_add(
            &mut doc,
            0,
            twin_cyl(at(k) + Vec3::new(0.0, 0.0, -1.0), 3.0, 8.0, Operation::NewBody),
            &screw_name,
            Some(screw_name.as_str()),
            None,
        );
    }
    let mut seed = Model::new();
    seed.evaluate(&doc);
    for k in 0..100 {
        let mut kind = marking(at(k) + Vec3::new(3.0, 0.0, 3.0));
        if let FeatureKind::Thread { target_bodies, .. } = &mut kind {
            *target_bodies = vec![format!("Screw{k}").as_str().into()];
        }
        let names = face_point_names(&doc, &seed.state(), &kind, 0).unwrap();
        let id = twin_add(&mut doc, 0, kind, &format!("Thread{k}"), None, None);
        doc.feature_mut(id).unwrap().face_names = names;
    }
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().find(|r| r.error.is_some()));
    let mut seen: Vec<kernel::WeakBodyIdentity> = model.state().bodies.iter().map(|b| b.body.weak_identity()).collect();
    for i in 0..20 {
        let mut edited = doc.clone();
        if let FeatureKind::Box { height, .. } = &mut edited.feature_mut(plates[(i * 7) % 100]).unwrap().kind {
            *height = (3 + i % 3).to_string().into();
        }
        model.evaluate(&edited);
        assert!(model.results.iter().all(|r| r.error.is_none()), "edit {i}");
        seen.extend(model.state().bodies.iter().map(|b| b.body.weak_identity()));
        doc = edited;
    }
    assert!(seen.iter().any(|w| w.is_alive()));
    drop(model);
    drop(seed);
    drop(doc);
    let held = seen.iter().filter(|w| w.is_alive()).count();
    assert_eq!(held, 0, "{held} of {} bodies are still held after the model and the design are dropped", seen.len());
}

/// Saved mesh-picked holes must not be adopted under the new exact face lookup key.
#[test]
fn exact_face_lookup_salt_rejects_saved_hole_results_once() {
    let mut doc = tapped_plate();
    let id = doc.add_feature(m8_hole(tapped_spots()[0], false), None).unwrap();
    let model = built(&doc);
    let old = mirror_fingerprint_before_salt(&doc, id, &model);
    let now = model.result(id).unwrap().fingerprint;
    assert_eq!(now, old ^ super::exact_face_lookup_salt());
    assert_ne!(now, old);
    let mut saved = model.saved(&doc).unwrap();
    assert!(Model::adopt(&doc, &saved).is_ok());
    saved.records["features"].as_array_mut().unwrap().last_mut().unwrap()["fingerprint"] = serde_json::json!(format!("{old:016x}"));
    assert!(Model::adopt(&doc, &saved).is_err());
    let rebuilt = built(&doc);
    assert_eq!(rebuilt.result(id).unwrap().fingerprint, now);
    assert!(Model::adopt(&doc, &rebuilt.saved(&doc).unwrap()).is_ok());
}

/// Both sides of an extrude and an object-limited revolve carry the salt. Distance-only,
/// suppressed and rolled-back features retain their old fingerprint.
#[test]
fn exact_face_lookup_salt_covers_object_limits_only_when_active() {
    let mut doc = Document::new("object limit fingerprints");
    let (_, _, id) = extrude_from_the_plate(&mut doc);
    let model = built(&doc);
    let vals = super::evaluation_values(&doc).0;
    let before = &model.results[model.results.len() - 2];
    let steps = ImportDigests::default();
    let constructions = super::construction_indices(&doc);
    let components = super::FeatureComponents::new(&doc);
    let mut feature = doc.feature(id).unwrap().clone();
    let extrude = feature.kind.clone();
    for side in 0..4 {
        feature.kind = extrude.clone();
        if let FeatureKind::Extrude { extent, .. } = &mut feature.kind {
            if side == 1 {
                extent.to = Some(FacePick(Vec3::new(5.0, 5.0, 4.0)));
            } else if side == 2 {
                extent.to2 = Some(FacePick(Vec3::new(5.0, 5.0, 4.0)));
            }
        }
        if side == 3 {
            feature.kind = FeatureKind::Revolve {
                sketch: SketchId(0),
                profiles: ProfileSel::All,
                axis: AxisRef::SketchAxis { axis: "y".into() },
                angle: "90 deg".into(),
                operation: Operation::NewBody,
                targets: vec![],
                target_features: Vec::new(),
                angle2: None,
                symmetric: false,
                convention: Default::default(),
                join_profile_arcs: false,
                join_profile_curves: false,
                to: Some(FacePick(Vec3::new(5.0, 5.0, 4.0))),
                to_ref: None,
            };
        }
        for (suppressed, rolled_back) in [(false, false), (true, false), (false, true)] {
            feature.suppressed = suppressed;
            let old = super::chain_fingerprint_unsalted(
                &doc,
                &vals,
                &feature,
                before.fingerprint,
                rolled_back,
                &steps,
                Some(&before.state),
                &constructions,
                &components,
            );
            let now = super::chain_fingerprint(
                &doc,
                &vals,
                &feature,
                before.fingerprint,
                rolled_back,
                &steps,
                Some(&before.state),
                &constructions,
                &components,
            );
            let salt = if side != 0 && !suppressed && !rolled_back { super::exact_face_lookup_salt() } else { 0 };
            assert_eq!(now, old ^ salt, "side {side}, suppressed {suppressed}, rolled back {rolled_back}");
        }
    }
}
