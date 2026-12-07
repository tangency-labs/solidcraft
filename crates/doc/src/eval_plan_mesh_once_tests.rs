//! At Normal display quality a body's display plan is planned at the reference mesh's own
//! tolerance, so [`ModelBody::plan_mesh_at`] takes [`ModelBody::mesh`] when it is made rather than
//! evaluating the same plan a second time (#28219). These tests hold the function as it was
//! ([`old_plan_mesh_at`]) as the reference: the same meshes to the bit at every level, whichever
//! of the two meshes is asked for first, and one evaluation fewer at Normal.

use std::cell::Cell;
use std::sync::Arc;

use cad_values::Vec3;
use solidcraft_geom::Mesh;
use solidcraft_kernel::{self as kernel, Body};

use super::placed_mesh::PlacedMesh;
use crate::ModelBody;
use crate::display_quality::DisplayQuality;

thread_local! {
    /// Plans evaluated into a mesh by [`ModelBody::plan_mesh_at`] on this thread.
    static EVALUATED: Cell<usize> = const { Cell::new(0) };
}

/// [`ModelBody::plan_mesh_at`] evaluates a plan into a mesh.
pub(super) fn count_evaluation() {
    EVALUATED.with(|c| c.set(c.get() + 1));
}

/// `f`'s result and the plans [`ModelBody::plan_mesh_at`] evaluated while it ran.
fn evaluations<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = EVALUATED.with(Cell::get);
    let out = f();
    (out, EVALUATED.with(Cell::get) - before)
}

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
        let scale = 10f64.powf(rng.between(-1.0, 3.0));
        let body = match i % 4 {
            0 => kernel::box_solid(at, at + Vec3::new(scale * rng.between(0.2, 1.0), scale * rng.between(0.2, 1.0), scale * rng.between(0.2, 1.0))),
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
        let (new, evaluated) = evaluations(|| copy.plan_mesh_at(q));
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
        let (new, evaluated) = evaluations(|| mb.plan_mesh_at(q));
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
        let (mesh, evaluated) = evaluations(|| mb.plan_mesh_at(q));
        let expected = usize::from(q != DisplayQuality::Normal);
        assert_eq!(evaluated, expected, "{q:?}");
        let (again, evaluated) = evaluations(|| mb.plan_mesh_at(q));
        assert_eq!(evaluated, 0, "{q:?}: made once per level");
        assert!(Arc::ptr_eq(&mesh.unwrap(), &again.unwrap()));
    }
    assert!(Arc::ptr_eq(&mb.plan_mesh_at(DisplayQuality::Normal).unwrap(), &reference));
    let first = fresh("Body1", &body);
    let (_, evaluated) = evaluations(|| first.plan_mesh_at(DisplayQuality::Normal));
    assert_eq!(evaluated, 1, "no reference mesh made yet: the plan is evaluated, as before");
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
/// `cargo test -p solidcraft-doc --lib eval::plan_mesh_once_tests::bench_plan_mesh_at_normal -- --ignored --nocapture`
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
            let ((new, evaluated), new_ms) = timed(|| evaluations(|| new_mb.plan_mesh_at(q)));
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
        "| `plan_mesh_at(Normal)`, reference mesh and plan made, {n} bodies, ms (median of {PASSES}) | {call_before:.3} | {call_after:.3} | {:.1}x |",
        call_before / call_after
    );
    println!(
        "| End to end: reference mesh, plan, plan mesh, {n} bodies, ms (median of {PASSES}) | {whole_before:.1} | {whole_after:.1} | {:.2}x |",
        whole_before / whole_after
    );
    assert_eq!(plans_after, 0);
    assert_eq!(after * 2, before);
}
