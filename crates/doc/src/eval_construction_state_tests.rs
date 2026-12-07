//! [`construction_state`] in a design with components: the placed model each root construction,
//! Move turn and pattern on an edge is built on takes the bodies the last such call of the
//! evaluation placed, and is the model placing every body afresh gives (#28144).

use super::*;
use std::cell::Cell;

thread_local! {
    static PLACED: Cell<usize> = const { Cell::new(0) };
}

/// `n` bodies [`world_state_placed`] placed on this thread, each a B-rep transform.
pub(super) fn count_placed(n: usize) {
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

/// Puts component `comp`'s occurrence at `m`.
fn place(doc: &mut Document, comp: u64, m: crate::Mat) {
    if let Some(o) = doc.occurrences.iter_mut().find(|o| o.component == comp) {
        o.transform = m;
    }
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
    super::parallel::with_cores(1, || model.evaluate(doc));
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
            FeatureKind::ConstructionAxis { def: crate::construct::AxisDef::Edge { edge: crate::construct::GeoRef::Edge { at, name: None } } }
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
    let ((), after) = placed_in(|| super::parallel::with_cores(1, || model.evaluate(&doc)));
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
            FeatureKind::ConstructionAxis { def } => {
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
/// `cargo test -p solidcraft-doc --lib eval::construction_state_tests -- --ignored --nocapture`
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
