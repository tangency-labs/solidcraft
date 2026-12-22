//! Dimensions on drawing views found again in the model (W19b, #4896): an 80 x 40 x 30 box from
//! the origin (length along X, width along Y, height along Z), every value worked by hand.

use cad_geom::det::DetMath;
use std::collections::BTreeSet;
use std::f64::consts::FRAC_1_SQRT_2;
use std::sync::Arc;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::ModelBody;
use solidcraft_doc::appearance::face_index_at;
use solidcraft_doc::drawing::centre_mark::CentreMark;
use solidcraft_doc::drawing::dimension::{
    Candidate, Dimension, DimensionKind, EdgePick, LabelKind, MAX_CANDIDATES, ModelEdge, ModelFace, ModelPoint, Resolved, Silhouette, Status,
    TextPlace,
};
use solidcraft_doc::drawing::measure::{LinearDirection, Reading, SilhouetteSide};
use solidcraft_doc::drawing::view::{View, ViewKind, ViewPlace};
use solidcraft_doc::drawing::{Drawing, Source, Units};
use solidcraft_doc::drawing_view::{Looking, ViewDirection, ViewOverrides};
use solidcraft_doc::ids::IdSource;
use solidcraft_doc::metadata::Owner;
use solidcraft_doc::model_ref::{BODY_SOURCE_KEYS, Reference};
use solidcraft_doc::naming::{edge_names, face_names};
use solidcraft_geom::drawing_sheet::{Orientation, PaperSize, Sheet};
use solidcraft_geom::drawing_view::{NamedView, ProjectedSide};
use solidcraft_geom::prelude::*;

use crate::Session;

const EPS: f64 = 1e-9;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// The box, a drawing of it with its front view at 1:2 and the right view lined up with it, and
/// the box feature's id. The drawing isn't open, so the model can change.
struct Fixture {
    s: Session,
    d: Drawing,
    ids: IdSource,
    front: u64,
    right: u64,
    feature: u64,
}

fn boxed() -> Fixture {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    let feature = s.doc.features.last().unwrap().id;
    let mut ids = IdSource::seeded(4896);
    let a3 = Sheet::standard(PaperSize::A3, Orientation::Landscape);
    let mut d = Drawing::new("Box", "en", "Sheet 1", a3, None, &BTreeSet::new(), &mut ids).unwrap();
    let source = d.allocate_id(&mut ids).unwrap();
    d.sources.push(Source { id: source, path: None });
    let sheet = d.sheets[0].id;
    let (front, right) = (d.allocate_id(&mut ids).unwrap(), d.allocate_id(&mut ids).unwrap());
    let half = ViewOverrides { scale: Some("1:2".parse().unwrap()), ..ViewOverrides::default() };
    let base = ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) };
    let side = ViewKind::Projected { parent: front, side: ProjectedSide::Right };
    d.add_views([
        Arc::new(View {
            id: front,
            sheet,
            kind: base,
            place: ViewPlace::At([150.0, 150.0]),
            settings: half,
            reference_shown_percent: 0.0,
            centre_marks: None,
            breaks: None,
            label: None,
            rotation: 0.0,
            name: String::new(),
        }),
        Arc::new(View {
            id: right,
            sheet,
            kind: side,
            place: ViewPlace::Aligned(300.0),
            settings: ViewOverrides::default(),
            reference_shown_percent: 0.0,
            centre_marks: None,
            breaks: None,
            label: None,
            rotation: 0.0,
            name: String::new(),
        }),
    ]);
    d.validate().unwrap();
    Fixture { s, d, ids, front, right, feature }
}

#[test]
fn drawing_edge_uses_body_identity_when_its_saved_label_changes() {
    let f = boxed();
    let mut edge = f.s.doc.edge_reference(&f.s.model, &EdgePick::Index { body: "Box".into(), index: 0 }, &[]).unwrap();
    assert_eq!(edge.identity.as_ref().unwrap().id, f.body().id);
    edge.body = "Cits ķermenis []!".into();
    assert!(f.s.doc.finds_one(&f.s.model, Reference::Edge(&edge)));

    let mut saved = serde_json::to_value(&edge).unwrap();
    let restored: ModelEdge = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(restored, edge);
    saved["identity"]["id"]["output"] = json!(9999);
    saved["body"] = json!("Box");
    let missing: ModelEdge = serde_json::from_value(saved).unwrap();
    assert!(!f.s.doc.finds_one(&f.s.model, Reference::Edge(&missing)));

    let mut legacy = edge;
    legacy.identity = None;
    legacy.body = "Box".into();
    assert!(f.s.doc.finds_one(&f.s.model, Reference::Edge(&legacy)));
}

#[test]
fn drawing_edge_follows_authored_body_key_across_independent_generation() {
    let mut old = boxed();
    let id = old.body().id;
    old.s.doc_mut().metadata.set(Owner::Design, BODY_SOURCE_KEYS, json!({"outer-panel":id})).unwrap();
    let edge = old.s.doc.edge_reference(&old.s.model, &EdgePick::Index { body: "Box".into(), index: 0 }, &[]).unwrap();
    assert_eq!(edge.identity.as_ref().unwrap().source_key.as_deref(), Some("outer-panel"));

    let mut generated = crate::session();
    run(&mut generated, "solid.box", json!({"length": 8, "width": 4, "height": 3, "body_name": "Box"}));
    run(&mut generated, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Fasāde"}));
    let current = generated.model.state().bodies.iter().find(|body| body.name == "Fasāde").unwrap().id;
    assert_ne!(id, current);
    // The old ID is now in use by another body. A missing key must leave the dimension lost.
    assert!(!generated.doc.finds_one(&generated.model, Reference::Edge(&edge)));
    generated.doc_mut().metadata.set(Owner::Design, BODY_SOURCE_KEYS, json!({"outer-panel":current})).unwrap();
    assert!(generated.doc.finds_one(&generated.model, Reference::Edge(&edge)));
}

#[test]
fn drawing_edge_pins_the_implicit_occurrence_instead_of_switching_to_another() {
    let mut s = crate::session();
    let component = run(&mut s, "component.create", json!({"name":"Frame"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Panel"}));
    let first = s.doc.occurrence_of(component).unwrap().id;
    let edge = s.doc.edge_reference(&s.model, &EdgePick::Index { body: "Panel".into(), index: 0 }, &[]).unwrap();
    assert_eq!(edge.path, [first]);

    let mut doc = (*s.doc).clone();
    let second = doc.add_occurrence(component, 0, solidcraft_doc::IDENTITY).unwrap();
    doc.occurrences.retain(|occurrence| occurrence.id != first);
    let changed = crate::session_new(doc);
    assert!(changed.doc.occurrences.iter().any(|occurrence| occurrence.id == second));
    assert!(changed.model.state().body_by_id(edge.identity.as_ref().unwrap().id).is_some());
    assert!(!changed.doc.finds_one(&changed.model, Reference::Edge(&edge)));
}

impl Fixture {
    /// The box's body as the model has it now.
    fn body(&self) -> ModelBody {
        self.s.model.state().bodies.iter().find(|b| b.name == "Box").unwrap().clone()
    }

    /// The box's edges with an end at `p`: each one's name and ends.
    fn edges_at(&self, p: [f64; 3]) -> Vec<(String, Vec3, Vec3)> {
        let b = self.body();
        let p = Vec3::new(p[0], p[1], p[2]);
        let near = |q: Vec3| q.dist(p) < 1e-6;
        let lines = b.mesh().edges.clone();
        lines
            .iter()
            .zip(edge_names(&b))
            .filter_map(|(line, name)| Some((name, *line.first()?, *line.last()?)))
            .filter(|(_, a, z)| near(*a) || near(*z))
            .collect()
    }

    /// The box's edge from `a` to `b` (either way), as a dimension saves it.
    fn edge(&self, a: [f64; 3], b: [f64; 3]) -> ModelEdge {
        let to = Vec3::new(b[0], b[1], b[2]);
        let (name, ..) = self.edges_at(a).into_iter().find(|(_, p, q)| p.dist(to) < 1e-6 || q.dist(to) < 1e-6).unwrap();
        ModelEdge { identity: None, body: "Box".into(), origin_feature: self.feature, name, path: Vec::new() }
    }

    /// The box's edge whose every point is `radius` from `centre`: one of a circle's or an arc's.
    fn round(&self, centre: [f64; 3], radius: f64) -> ModelEdge {
        let b = self.body();
        let c = Vec3::new(centre[0], centre[1], centre[2]);
        let lines = b.mesh().edges.clone();
        let (_, name) = lines.iter().zip(edge_names(&b)).find(|(line, _)| line.iter().all(|p| (p.dist(c) - radius).abs() < 1e-6)).unwrap();
        ModelEdge { identity: None, body: "Box".into(), origin_feature: self.feature, name, path: Vec::new() }
    }

    /// The box's face at `p`, by its name.
    fn face(&self, p: [f64; 3]) -> ModelFace {
        let b = self.body();
        let index = face_index_at(&b, Vec3::new(p[0], p[1], p[2])).unwrap();
        ModelFace { identity: None, body: "Box".into(), origin_feature: self.feature, name: face_names(&b)[index].clone(), path: Vec::new() }
    }

    /// The box's corner at `p`, by the names of the edges that meet there.
    fn body_corner(&self, p: [f64; 3]) -> solidcraft_doc::drawing::dimension::BodyPoint {
        let edges = self.edges_at(p).into_iter().map(|(name, ..)| name).collect();
        solidcraft_doc::drawing::dimension::BodyPoint {
            identity: None,
            body: "Box".into(),
            origin_feature: self.feature,
            edges,
            centre: false,
            end_of_first: None,
            extreme: None,
            extreme_along: None,
            path: Vec::new(),
        }
    }

    fn corner(&self, p: [f64; 3]) -> ModelPoint {
        ModelPoint::Body(self.body_corner(p))
    }

    /// Adds a dimension on `view` (2 decimals, its text centred) and gives its id.
    fn add(&mut self, view: u64, kind: DimensionKind, override_text: Option<&str>) -> u64 {
        let id = self.d.allocate_id(&mut self.ids).unwrap();
        let override_text = override_text.map(str::to_string);
        self.d.add_dimensions([Arc::new(Dimension {
            id,
            view,
            kind,
            offset_mm: 10.0,
            text: TextPlace::Centred,
            decimals: 2,
            override_text,
            tolerance: None,
            role: Default::default(),
            last_good: None,
            from_model: None,
            text_height: None,
            length_format: None,
            first_end: None,
            second_end: None,
            extension_from_point: false,
        })]);
        self.d.validate().unwrap();
        id
    }

    fn linear(&mut self, view: u64, a: [f64; 3], b: [f64; 3], direction: LinearDirection, reading: Reading) -> u64 {
        let kind = DimensionKind::Linear { a: self.corner(a), b: self.corner(b), direction, reading };
        self.add(view, kind, None)
    }

    fn resolve(&self, id: u64) -> Resolved {
        self.s.doc.resolve_dimensions(&self.s.model, &self.d, &[id]).unwrap().remove(0)
    }
}

/// `r` was measured, reading `value` (millimetres or radians).
fn assert_reads(r: &Resolved, value: f64, foreshortened: bool) {
    assert!(matches!(r.status, Status::Ok | Status::Overridden), "{r:?}");
    let m = r.measured.unwrap();
    assert!((m.value - value).abs() < EPS, "{} against {value}: {r:?}", m.value);
    assert_eq!(m.foreshortened, foreshortened, "{r:?}");
}

/// In the front view, between the two bottom front corners horizontally 80, from the bottom to
/// the top vertically 30, aligned from (0, 0, 0) to (80, 0, 30) √7300, and the top front edge's
/// length 80: none foreshortened, every name exact. In the right view, from (0, 0, 0) to
/// (80, 40, 0): projected horizontally 40, its true length √8000, foreshortened. The text is the
/// number in the design's millimetres with the dimension's decimals, or in the drawing's own unit.
/// Two names that share both ends of one edge name no one corner.
#[test]
fn a_box_measures_as_its_views_show_it() {
    let mut f = boxed();
    let (front, right) = (f.front, f.right);
    let wide = f.linear(front, [0.0, 0.0, 0.0], [80.0, 0.0, 0.0], LinearDirection::Horizontal, Reading::Projected);
    let tall = f.linear(front, [0.0, 0.0, 0.0], [0.0, 0.0, 30.0], LinearDirection::Vertical, Reading::Projected);
    let slant = f.linear(front, [0.0, 0.0, 0.0], [80.0, 0.0, 30.0], LinearDirection::Aligned, Reading::Projected);
    let top = f.edge([0.0, 0.0, 30.0], [80.0, 0.0, 30.0]);
    let length = f.add(front, DimensionKind::Length { edge: top, direction: LinearDirection::Aligned, reading: Reading::True }, None);
    let across = f.linear(right, [0.0, 0.0, 0.0], [80.0, 40.0, 0.0], LinearDirection::Horizontal, Reading::Projected);
    let diagonal = f.linear(right, [0.0, 0.0, 0.0], [80.0, 40.0, 0.0], LinearDirection::Aligned, Reading::True);
    for (id, value, foreshortened) in [
        (wide, 80.0, false),
        (tall, 30.0, false),
        (slant, 7300f64.sqrt(), false),
        (length, 80.0, false),
        (across, 40.0, true),
        (diagonal, 8000f64.sqrt(), true),
    ] {
        let r = f.resolve(id);
        assert_reads(&r, value, foreshortened);
        assert_eq!(r.status, Status::Ok);
        assert!(r.exact, "{r:?}");
        assert_eq!(r.points.len(), 2);
    }
    assert_eq!(f.resolve(wide).text.as_deref(), Some("80.00"));
    let ends = f.resolve(wide).points;
    assert!(ends[0].dist(Vec3::ZERO) < EPS && ends[1].dist(Vec3::new(80.0, 0.0, 0.0)) < EPS, "{ends:?}");
    f.d.units = Units::Fixed { unit: "cm".into() };
    assert_eq!(f.resolve(wide).text.as_deref(), Some("8.00"), "the drawing's own unit");
    // Every dimension at once, in the order asked for; an id the drawing doesn't have is refused.
    let all = f.s.doc.resolve_dimensions(&f.s.model, &f.d, &[tall, wide]).unwrap();
    let values: Vec<f64> = all.iter().map(|r| r.measured.unwrap().value).collect();
    assert!((values[0] - 30.0).abs() < EPS && (values[1] - 80.0).abs() < EPS, "{values:?}");
    let refused = f.s.doc.resolve_dimensions(&f.s.model, &f.d, &[wide, 99]).unwrap_err().to_string();
    assert!(refused.contains(&solidcraft_doc::ids::encode(99)), "{refused}");
    // Two names for one edge share both its ends: they name no one corner, and neither is chosen.
    let top = f.edge([0.0, 0.0, 30.0], [80.0, 0.0, 30.0]).name;
    let twice = ModelPoint::Body(solidcraft_doc::drawing::dimension::BodyPoint { edges: vec![top.clone(), top], ..f.body_corner([0.0, 0.0, 30.0]) });
    let kind = DimensionKind::Linear { a: twice, b: f.corner([0.0, 0.0, 0.0]), direction: LinearDirection::Vertical, reading: Reading::Projected };
    let both = f.add(front, kind, None);
    let r = f.resolve(both);
    let Status::Ambiguous(corners) = &r.status else { panic!("{r:?}") };
    assert_eq!(corners.len(), 2, "{r:?}");
    assert!(corners.iter().all(|c| matches!(c, Candidate::Corner(_))));
}

/// A dimension follows the model: the length changed from 80 to 100 reads 100, and undone, 80 again,
/// exact. Working it out never changes the drawing.
#[test]
fn a_dimension_follows_a_change_and_its_undo() {
    let mut f = boxed();
    let wide = f.linear(f.front, [0.0, 0.0, 0.0], [80.0, 0.0, 0.0], LinearDirection::Horizontal, Reading::Projected);
    let saved = f.d.to_json().unwrap();
    let list = run(&mut f.s, "parameters.list", json!({"filter": "feature"}));
    let length = list["parameters"].as_array().unwrap().iter().find(|p| p["value"].as_f64() == Some(80.0)).unwrap()["name"].clone();
    run(&mut f.s, "parameters.change", json!({"name": length, "expression": "100 mm"}));
    assert_reads(&f.resolve(wide), 100.0, false);
    assert_eq!(f.resolve(wide).text.as_deref(), Some("100.00"));
    run(&mut f.s, "edit.undo", json!({}));
    let back = f.resolve(wide);
    assert_reads(&back, 80.0, false);
    assert!(back.exact);
    assert_eq!(f.d.to_json().unwrap(), saved, "the record is what it was");
}

/// After an equal 10 mm chamfer on the top front edge, the chamfer's edge on the right face meets
/// that face's top edge at 45° in the right view, and at 135° on the other side. The front view
/// sees the top edge end-on, so the angle can't be measured there.
#[test]
fn an_angle_between_two_edges() {
    let mut f = boxed();
    run(&mut f.s, "solid.chamfer", json!({"edges": [[40, 0, 30]], "distance": 10, "body": "Box"}));
    let chamfer = f.edge([80.0, 0.0, 20.0], [80.0, 10.0, 30.0]);
    let top = f.edge([80.0, 10.0, 30.0], [80.0, 40.0, 30.0]);
    let angle = |a: &ModelEdge, b: &ModelEdge, other_side| DimensionKind::Angle {
        a: a.clone().into(),
        b: b.clone().into(),
        reading: Reading::Projected,
        other_side,
    };
    let (right, front) = (f.right, f.front);
    let near = f.add(right, angle(&chamfer, &top, false), None);
    let far = f.add(right, angle(&chamfer, &top, true), None);
    let end_on = f.add(front, angle(&chamfer, &top, false), None);
    let r = f.resolve(near);
    assert_reads(&r, 45f64.to_radians(), false);
    assert_eq!(r.text.as_deref(), Some("45.00°"));
    assert_eq!(r.points.len(), 4, "the two lines");
    assert_reads(&f.resolve(far), 135f64.to_radians(), false);
    let r = f.resolve(end_on);
    assert!(matches!(&r.status, Status::Unmeasurable(why) if why.contains("end-on")), "{r:?}");
    assert_eq!((r.measured, r.text), (None, None));
}

/// A hole 12 across along Y through the box at (40, 15), and a 5 mm fillet on its top right edge
/// (along Y): the front view sees both face on, so the hole's front edge reads 6 as a radius and 12
/// as a diameter, centred on the hole's axis, and the fillet's front arc R5 from the right face to
/// the top. The right view sees the hole's edge end-on, and a straight edge isn't round: neither
/// can be measured. The hole's back edge reads where it is, 40 behind. The hole made 16 across
/// reads Ø16, and undone Ø12 again; deleted, it is lost, and undone found again.
#[test]
fn a_circle_and_an_arc_read_their_radius_and_diameter() {
    let mut f = boxed();
    run(
        &mut f.s,
        "solid.cylinder",
        json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": "Hole"}),
    );
    run(&mut f.s, "solid.fillet", json!({"edges": [[80, 20, 30]], "radius": 5, "body": "Box"}));
    let (front, right) = (f.front, f.right);
    let radial = |edge: &ModelEdge, diameter| DimensionKind::Radial { edge: edge.clone(), diameter };
    let (hole, arc) = (f.round([40.0, 0.0, 15.0], 6.0), f.round([75.0, 0.0, 25.0], 5.0));
    let across = f.add(front, radial(&hole, true), None);
    let half = f.add(front, radial(&hole, false), None);
    let fillet = f.add(front, radial(&arc, false), None);
    let r = f.resolve(across);
    assert_reads(&r, 12.0, false);
    assert_eq!(r.text.as_deref(), Some("Ø12.00"));
    assert!(r.exact, "{r:?}");
    let centre = Vec3::new(40.0, 0.0, 15.0);
    assert!(r.points[0].dist(centre) < EPS, "the centre: {r:?}");
    assert!(r.points[1..].iter().all(|p| (p.dist(centre) - 6.0).abs() < EPS && p.y.abs() < EPS), "on the edge: {r:?}");
    let back_rim = f.round([40.0, 40.0, 15.0], 6.0);
    let back = f.add(front, radial(&back_rim, true), None);
    let r = f.resolve(back);
    assert_reads(&r, 12.0, false);
    assert!(r.points.iter().all(|p| (p.y - 40.0).abs() < EPS), "on the back face: {r:?}");
    let r = f.resolve(half);
    assert_reads(&r, 6.0, false);
    assert_eq!(r.text.as_deref(), Some("R6.00"));
    let r = f.resolve(fillet);
    assert_reads(&r, 5.0, false);
    assert_eq!(r.text.as_deref(), Some("R5.00"));
    let ends = [r.points[1], r.points[3]];
    let at = |p: Vec3| ends.iter().any(|q| q.dist(p) < EPS);
    assert!(at(Vec3::new(80.0, 0.0, 25.0)) && at(Vec3::new(75.0, 0.0, 30.0)), "from the right face to the top: {r:?}");
    let diagonal = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    assert!(r.points[2].dist(Vec3::new(75.0 + diagonal, 0.0, 25.0 + diagonal)) < EPS, "its middle: {r:?}");
    // End-on, and straight.
    let end_on = f.add(right, radial(&hole, true), None);
    let r = f.resolve(end_on);
    assert!(matches!(&r.status, Status::Unmeasurable(why) if why.ends_with("(it isn't parallel to it)")), "{r:?}");
    assert_eq!((r.measured, r.text, r.points.is_empty()), (None, None, true));
    let left = f.edge([0.0, 0.0, 0.0], [0.0, 0.0, 30.0]);
    let straight = f.add(front, radial(&left, false), None);
    let r = f.resolve(straight);
    assert!(matches!(&r.status, Status::Unmeasurable(why) if why.ends_with("isn't a circle or an arc")), "{r:?}");
    // The hole made 16 across, and undone.
    let list = run(&mut f.s, "parameters.list", json!({"filter": "feature"}));
    let size = list["parameters"].as_array().unwrap().iter().find(|p| p["value"].as_f64() == Some(6.0)).unwrap()["name"].clone();
    run(&mut f.s, "parameters.change", json!({"name": size, "expression": "8 mm"}));
    assert_reads(&f.resolve(across), 16.0, false);
    run(&mut f.s, "edit.undo", json!({}));
    assert_reads(&f.resolve(across), 12.0, false);
    run(&mut f.s, "timeline.delete", json!({"feature": "Hole"}));
    let r = f.resolve(across);
    assert!(matches!(&r.status, Status::Lost(why, _) if why.contains("no longer exists")), "{r:?}");
    run(&mut f.s, "edit.undo", json!({}));
    assert_reads(&f.resolve(across), 12.0, false);
    // A slot across the rim leaves two arcs of one circle: it is still that circle, not exactly, with
    // its arrow on what is left of it.
    run(&mut f.s, "solid.box", json!({"length": 2, "width": 5, "height": 20, "corner": [39, -1, 5], "operation": "cut", "targets": ["Box"]}));
    let r = f.resolve(across);
    assert_reads(&r, 12.0, false);
    assert!(!r.exact, "{r:?}");
    let centre = Vec3::new(40.0, 0.0, 15.0);
    assert!(r.points[0].dist(centre) < 1e-6, "{r:?}");
    assert!(r.points[1..].iter().all(|p| (p.dist(centre) - 6.0).abs() < 1e-6 && (p.x - 40.0).abs() >= 1.0 - 1e-6), "{r:?}");
    // A slot through the whole hole, along a line through its centre, leaves arcs too short to read a
    // circle from on their own: each still lies on the circle the longer ones give.
    run(&mut f.s, "edit.undo", json!({}));
    run(&mut f.s, "solid.box", json!({"length": 40, "width": 42, "height": 3, "corner": [20, -1, 13.5], "operation": "cut", "targets": ["Box"]}));
    let r = f.resolve(across);
    assert_reads(&r, 12.0, false);
    assert!(!r.exact, "{r:?}");
}

/// A variable fillet on the top front edge, 5 at the left end, 5 halfway and 3 at the right end
/// (#26625, from #25975): its blend is no cylinder, so its end arcs are held as splines. The left
/// end, where the radius holds, is the R5 ball's circle. The right end, where the radius shrinks 2
/// in 40, is no circle: a variable round is the envelope of its balls, and between square faces its
/// end stands ((sqrt 2 - 1)^2 / 2) * 3 * 0.05^2 = 0.00064 off the R3 ball's circle at its middle,
/// inside the tolerance an edge's centre is found round with (1e-5 of the box's sqrt 8900
/// diagonal, 0.00094). It ends on that ball, square to the top and the front face, so the right
/// view reads R3 and R5 about the balls' centres, to half the last of the 6 decimals a dimension
/// shows (the circle through its start, middle and end, R2.9985, is wrong at the third), and a
/// centre mark on the R3 end sits on its ball's centre. A curvature fillet's end meets both faces
/// tangent too, but its curvature is 0 there where a circle's is not: no circle, refused. So is a
/// law from 10 to 2 along the edge, whose ends stand 0.0858 r 0.1^2 off their balls' circles
/// (0.0086 at R10, 0.0017 at R2), past the tolerance.
#[test]
fn a_variable_fillets_end_arcs_read_their_radius_face_on() {
    let shown = 5e-7; // half a unit in the 6th decimal a dimension shows (MAX_DECIMALS)
    let mut f = boxed();
    let fillet = |f: &mut Fixture, p: Value| run(&mut f.s, "solid.fillet", p);
    fillet(
        &mut f,
        json!({"edges": [[40, 0, 30]], "type": "variable", "radius": 5, "mid": [[0.5, 5]], "radius2": 3, "start": [0, 0, 30], "body": "Box"}),
    );
    let right = f.right;
    let radial = |edge: &ModelEdge| DimensionKind::Radial { edge: edge.clone(), diameter: false };
    let near = |p: Vec3, q: [f64; 3]| p.dist(Vec3::new(q[0], q[1], q[2])) <= shown;
    for (a, b, centre, radius, text) in [
        ([80.0, 0.0, 27.0], [80.0, 3.0, 30.0], [80.0, 3.0, 27.0], 3.0, "R3.00"),
        ([0.0, 0.0, 25.0], [0.0, 5.0, 30.0], [0.0, 5.0, 25.0], 5.0, "R5.00"),
    ] {
        let id = f.add(right, radial(&f.edge(a, b)), None);
        let r = f.resolve(id);
        assert_eq!(r.status, Status::Ok, "{r:?}");
        assert!((r.measured.unwrap().value - radius).abs() <= shown, "{r:?}");
        assert_eq!(r.text.as_deref(), Some(text));
        assert!(near(r.points[0], centre), "centred on the ball: {r:?}");
        assert!((near(r.points[1], a) && near(r.points[3], b)) || (near(r.points[1], b) && near(r.points[3], a)), "from the front to the top: {r:?}");
        let d = radius * FRAC_1_SQRT_2;
        assert!(near(r.points[2], [centre[0], centre[1] - d, centre[2] + d]), "its middle, on the ball's circle: {r:?}");
    }
    // A centre mark on the R3 end, through the same reading.
    let mark = f.d.allocate_id(&mut f.ids).unwrap();
    let edge = f.edge([80.0, 0.0, 27.0], [80.0, 3.0, 30.0]);
    f.d.add_centre_marks([Arc::new(CentreMark { id: mark, view: right, edge, overshoot_mm: 2.0, end_overshoot_mm: None })]);
    f.d.validate().unwrap();
    let m = f.s.doc.resolve_centre_marks(&f.s.model, &f.d, &[mark]).unwrap().remove(0);
    assert_eq!(m.status, Status::Ok, "{m:?}");
    assert!(m.centre.is_some_and(|c| near(c, [80.0, 3.0, 27.0])), "{m:?}");
    assert!(m.radius_mm.is_some_and(|x| (x - 3.0).abs() <= shown), "{m:?}");
    // No circle: a curvature fillet's ends, and a law changing 0.1 per millimetre.
    let refused = |f: &mut Fixture, x: f64| {
        let b = f.body();
        let lines = b.mesh().edges.clone();
        let (_, name) = lines
            .iter()
            .zip(edge_names(&b))
            .find(|(line, name)| name.contains("blend") && line.len() > 2 && line.iter().all(|p| (p.x - x).abs() < 1e-6))
            .unwrap();
        let edge = ModelEdge { identity: None, body: "Box".into(), origin_feature: f.feature, name, path: Vec::new() };
        let id = f.add(right, radial(&edge), None);
        let r = f.resolve(id);
        assert!(matches!(&r.status, Status::Unmeasurable(why) if why.ends_with("isn't a circle or an arc")), "x = {x}: {r:?}");
    };
    for p in [
        json!({"edges": [[40, 0, 30]], "type": "curvature", "radius": 5, "body": "Box"}),
        json!({"edges": [[40, 0, 30]], "type": "variable", "radius": 10, "radius2": 2, "start": [0, 0, 30], "body": "Box"}),
    ] {
        run(&mut f.s, "edit.undo", json!({}));
        fillet(&mut f, p);
        refused(&mut f, 0.0);
        refused(&mut f, 80.0);
    }
}

/// A name saved from a face that was split finds the one edge on a body with the one face: it is
/// that edge, not exactly, for a length, a radius and a centre alike.
#[test]
fn one_piece_of_a_name_is_that_edge() {
    let mut f = boxed();
    run(&mut f.s, "solid.cylinder", json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    // As a name reads once its second face was split by a face that has since gone.
    let piece = |e: ModelEdge| ModelEdge { name: format!("{}#[F9:side]#1", e.name), ..e };
    let top = piece(f.edge([0.0, 0.0, 30.0], [80.0, 0.0, 30.0]));
    let rim = piece(f.round([40.0, 0.0, 15.0], 6.0));
    let length = f.add(f.front, DimensionKind::Length { edge: top, direction: LinearDirection::Aligned, reading: Reading::True }, None);
    let across = f.add(f.front, radial(&rim, true), None);
    let centre = ModelPoint::Body(solidcraft_doc::drawing::dimension::BodyPoint {
        identity: None,
        body: rim.body,
        origin_feature: rim.origin_feature,
        edges: vec![rim.name],
        centre: true,
        end_of_first: None,
        extreme: None,
        extreme_along: None,
        path: Vec::new(),
    });
    let up = DimensionKind::Linear { a: f.corner([0.0, 0.0, 0.0]), b: centre, direction: LinearDirection::Vertical, reading: Reading::Projected };
    let up = f.add(f.front, up, None);
    for (id, value) in [(length, 80.0), (across, 12.0), (up, 15.0)] {
        let r = f.resolve(id);
        assert_reads(&r, value, false);
        assert!(!r.exact, "{r:?}");
    }
}

/// What a dimension measures is gone when its edge is filleted away, and found again on undo; a
/// new box with the same body's name isn't the box it measured. A suppressed or rolled-back
/// feature is said so, and found again when it is back. An occurrence path that leads nowhere is
/// lost.
#[test]
fn lost_and_suppressed_say_so_and_never_move_to_other_geometry() {
    let mut f = boxed();
    let top = f.edge([0.0, 0.0, 30.0], [80.0, 0.0, 30.0]);
    let length = f.add(f.front, DimensionKind::Length { edge: top.clone(), direction: LinearDirection::Aligned, reading: Reading::True }, None);
    run(&mut f.s, "solid.fillet", json!({"edges": [[40, 0, 30]], "radius": 5, "body": "Box"}));
    let r = f.resolve(length);
    assert!(matches!(&r.status, Status::Lost(why, _) if why.contains("no longer exists")), "{r:?}");
    assert_eq!((r.measured, r.text.as_deref(), r.points.is_empty()), (None, None, true));
    run(&mut f.s, "edit.undo", json!({}));
    assert_reads(&f.resolve(length), 80.0, false);
    // Suppressed, then back.
    let name = f.s.doc.features.last().unwrap().name.clone();
    run(&mut f.s, "timeline.suppress", json!({"feature": name, "suppressed": true}));
    assert_eq!(f.resolve(length).status, Status::Suppressed);
    run(&mut f.s, "timeline.suppress", json!({"feature": name, "suppressed": false}));
    assert_reads(&f.resolve(length), 80.0, false);
    // Through an occurrence that isn't there.
    let placed = ModelEdge { path: vec![999], ..top };
    let through = f.add(f.front, DimensionKind::Length { edge: placed, direction: LinearDirection::Aligned, reading: Reading::True }, None);
    assert!(matches!(f.resolve(through).status, Status::Lost(..)));
    // Deleted, and a new box made with the same body's name.
    run(&mut f.s, "timeline.delete", json!({"feature": name}));
    run(&mut f.s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    let r = f.resolve(length);
    assert!(matches!(&r.status, Status::Lost(why, _) if why.contains("another feature")), "{r:?}");
}

/// A fillet on the top front edge takes the edge a length measures: it is lost, never measured,
/// with leads to what took its place. First the fillet's face (its middle 45° round from the box's
/// faces), then that face's four edges (where it meets the front and the top, and its arcs at each
/// end), then the box's six faces: offered, never taken. The record is as it was. A corner that
/// edge met is lost with the same face first. With the fillet suppressed it reads 80 again.
#[test]
fn a_filleted_edge_is_lost_with_its_blend_and_never_measured() {
    let mut f = boxed();
    let top = f.edge([0.0, 0.0, 30.0], [80.0, 0.0, 30.0]);
    let length = f.add(f.front, DimensionKind::Length { edge: top, direction: LinearDirection::Aligned, reading: Reading::True }, None);
    let corner = f.linear(f.front, [0.0, 0.0, 30.0], [0.0, 0.0, 0.0], LinearDirection::Vertical, Reading::Projected);
    let saved = f.d.to_json().unwrap();
    run(&mut f.s, "solid.fillet", json!({"edges": [[40, 0, 30]], "radius": 5, "body": "Box"}));
    let r = f.resolve(length);
    let Status::Lost(why, leads) = &r.status else { panic!("{r:?}") };
    assert!(why.contains("no longer exists"), "{r:?}");
    assert_eq!((r.measured, r.text.as_deref(), r.points.is_empty()), (None, None, true));
    let b = f.body();
    let diagonal = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let blend = face_index_at(&b, Vec3::new(40.0, 5.0 - diagonal, 25.0 + diagonal)).unwrap();
    assert_eq!(leads.first(), Some(&Candidate::Face { body: "Box".into(), index: blend }), "{leads:?}");
    // By where each lead is, never by how many edges the kernel cuts them into.
    let mesh = b.mesh();
    let edge = |c: &Candidate| match c {
        Candidate::Edge { body, index } if body == "Box" => mesh.edges.get(*index),
        _ => None,
    };
    let lines: Vec<&Vec<Vec3>> = leads.iter().skip(1).map_while(edge).collect();
    let along = |y: f64, z: f64| lines.iter().any(|l| l.iter().all(|p| (p.y - y).abs() < 1e-6 && (p.z - z).abs() < 1e-6));
    let on_arc = |p: &Vec3| ((p.y - 5.0).det_hypot(p.z - 25.0) - 5.0).abs() < 1e-6;
    let round = |x: f64| lines.iter().any(|l| l.iter().all(|p| (p.x - x).abs() < 1e-6 && on_arc(p)));
    assert!(along(0.0, 25.0) && along(5.0, 30.0) && round(0.0) && round(80.0), "the blend's edges next: {leads:?}");
    let faces: Vec<usize> = leads[1 + lines.len()..]
        .iter()
        .map(|c| match c {
            Candidate::Face { body, index } if body == "Box" => *index,
            _ => panic!("then the box's faces: {leads:?}"),
        })
        .collect();
    let sides = [[40.0, 0.0, 15.0], [40.0, 40.0, 15.0], [40.0, 20.0, 0.0], [40.0, 20.0, 30.0], [0.0, 20.0, 15.0], [80.0, 20.0, 15.0]];
    for p in sides {
        let side = face_index_at(&b, Vec3::from(p)).unwrap();
        assert!(faces.contains(&side), "the box's face at {p:?}: {leads:?}");
    }
    assert!(leads.len() <= MAX_CANDIDATES, "{leads:?}");
    assert_eq!(f.d.to_json().unwrap(), saved, "the record is what it was");
    let r = f.resolve(corner);
    assert!(matches!(&r.status, Status::Lost(_, c) if c.first() == leads.first()), "{r:?}");
    let fillet = f.s.doc.features.last().unwrap().name.clone();
    run(&mut f.s, "timeline.suppress", json!({"feature": fillet, "suppressed": true}));
    assert_reads(&f.resolve(length), 80.0, false);
    assert_reads(&f.resolve(corner), 30.0, false);
}

/// A notch across the top front edge splits it in two: its length is no longer one number, so the
/// dimension lists both pieces and chooses neither, while the corners at its ends are still
/// found (through a piece, so not exact) 80 apart. The pieces still lie on one line, square to the
/// left front edge, found through them, so not exact either.
#[test]
fn a_split_edge_is_ambiguous_for_its_length_and_its_ends_still_meet() {
    let mut f = boxed();
    let top = f.edge([0.0, 0.0, 30.0], [80.0, 0.0, 30.0]);
    let length = f.add(f.front, DimensionKind::Length { edge: top.clone(), direction: LinearDirection::Aligned, reading: Reading::True }, None);
    let left = f.edge([0.0, 0.0, 0.0], [0.0, 0.0, 30.0]);
    let square = f.add(f.front, DimensionKind::Angle { a: top.into(), b: left.into(), reading: Reading::Projected, other_side: false }, None);
    let ends = f.linear(f.front, [0.0, 0.0, 30.0], [80.0, 0.0, 30.0], LinearDirection::Horizontal, Reading::Projected);
    run(&mut f.s, "solid.box", json!({"length": 10, "width": 5, "height": 5, "corner": [35, -1, 26], "operation": "cut", "targets": ["Box"]}));
    let r = f.resolve(length);
    let Status::Ambiguous(candidates) = &r.status else { panic!("{r:?}") };
    assert_eq!(candidates.len(), 2, "{r:?}");
    assert!(candidates.iter().all(|c| matches!(c, Candidate::Edge { body, .. } if body == "Box")));
    assert_eq!(r.measured, None);
    let r = f.resolve(ends);
    assert_reads(&r, 80.0, false);
    assert!(!r.exact, "found through a piece");
    let r = f.resolve(square);
    assert_reads(&r, std::f64::consts::FRAC_PI_2, false);
    assert!(!r.exact, "found through its pieces");
}

/// A hole's centre is found through its rim, exactly: 40 along and 15 up from the box's bottom
/// front left corner. A slot across the rim leaves it several arcs of one circle, so the centre is
/// still that circle's, not exactly; with the hole suppressed its centre is lost.
#[test]
fn a_holes_centre_is_found_through_its_rim() {
    let mut f = boxed();
    run(&mut f.s, "solid.cylinder", json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    let hole = f.s.doc.features.last().unwrap().name.clone();
    let rim = f.round([40.0, 0.0, 15.0], 6.0);
    let centre = ModelPoint::Body(solidcraft_doc::drawing::dimension::BodyPoint {
        identity: None,
        body: rim.body,
        origin_feature: rim.origin_feature,
        edges: vec![rim.name],
        centre: true,
        end_of_first: None,
        extreme: None,
        extreme_along: None,
        path: Vec::new(),
    });
    let to_centre = |f: &mut Fixture, direction| {
        let kind = DimensionKind::Linear { a: f.corner([0.0, 0.0, 0.0]), b: centre.clone(), direction, reading: Reading::Projected };
        f.add(f.front, kind, None)
    };
    let (across, up) = (to_centre(&mut f, LinearDirection::Horizontal), to_centre(&mut f, LinearDirection::Vertical));
    let r = f.resolve(across);
    assert_reads(&r, 40.0, false);
    assert!(r.exact, "{r:?}");
    assert_reads(&f.resolve(up), 15.0, false);
    run(&mut f.s, "solid.box", json!({"length": 2, "width": 5, "height": 30, "corner": [39, -1, 0], "operation": "cut", "targets": ["Box"]}));
    let r = f.resolve(across);
    assert_reads(&r, 40.0, false);
    assert!(!r.exact, "{r:?}");
    run(&mut f.s, "timeline.suppress", json!({"feature": hole, "suppressed": true}));
    assert_eq!(f.resolve(across).status, Status::Suppressed);
}

/// A reference to what a feature made says what became of that feature, not that it is lost: a hole
/// suppressed or rolled back is suppressed, and a fillet put before what it rounds has failed, with
/// why. Each reads again when its feature is back. A deleted feature's is lost.
#[test]
fn a_suppressed_or_failed_feature_is_not_lost() {
    let mut f = boxed();
    let body = f.s.doc.features.last().unwrap().name.clone();
    run(&mut f.s, "solid.cylinder", json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    let hole = f.s.doc.features.last().unwrap().name.clone();
    let rim = f.round([40.0, 0.0, 15.0], 6.0);
    let across = f.add(f.front, radial(&rim, true), None);
    let centre = ModelPoint::Body(solidcraft_doc::drawing::dimension::BodyPoint {
        identity: None,
        body: rim.body.clone(),
        origin_feature: rim.origin_feature,
        edges: vec![rim.name.clone()],
        centre: true,
        end_of_first: None,
        extreme: None,
        extreme_along: None,
        path: Vec::new(),
    });
    let to_centre =
        DimensionKind::Linear { a: f.corner([0.0, 0.0, 0.0]), b: centre, direction: LinearDirection::Vertical, reading: Reading::Projected };
    let up = f.add(f.front, to_centre, None);
    let both = |f: &Fixture| [f.resolve(across).status, f.resolve(up).status];
    run(&mut f.s, "timeline.suppress", json!({"feature": hole, "suppressed": true}));
    assert_eq!(both(&f), [Status::Suppressed, Status::Suppressed]);
    run(&mut f.s, "timeline.suppress", json!({"feature": hole, "suppressed": false}));
    assert_eq!(both(&f), [Status::Ok, Status::Ok]);
    run(&mut f.s, "timeline.roll_to", json!({"feature": body}));
    assert_eq!(both(&f), [Status::Suppressed, Status::Suppressed]);
    run(&mut f.s, "timeline.roll_to", json!({}));
    assert_eq!(both(&f), [Status::Ok, Status::Ok]);

    run(&mut f.s, "solid.fillet", json!({"edges": [[80, 20, 30]], "radius": 5, "body": "Box", "name": "Round"}));
    let round = f.round([75.0, 0.0, 25.0], 5.0);
    let arc = f.add(f.front, radial(&round, false), None);
    assert_reads(&f.resolve(arc), 5.0, false);
    run(&mut f.s, "timeline.reorder", json!({"feature": "Round", "position": 0, "allow_errors": true}));
    let r = f.resolve(arc);
    assert!(matches!(&r.status, Status::Failed(why) if !why.is_empty()) && r.measured.is_none(), "{r:?}");
    run(&mut f.s, "edit.undo", json!({}));
    assert_reads(&f.resolve(arc), 5.0, false);

    run(&mut f.s, "timeline.delete", json!({"feature": hole}));
    assert!(matches!(&f.resolve(across).status, Status::Lost(why, _) if why.contains("no longer exists")), "{:?}", f.resolve(across));
}

fn radial(edge: &ModelEdge, diameter: bool) -> DimensionKind {
    DimensionKind::Radial { edge: edge.clone(), diameter }
}

/// The box's two ends read 80 between them, exactly, across the view or along it, and 80 over cos 45°
/// along a diagonal; its points are each end's two ends on paper, z 0 to 30. The right view sees them
/// face on, so it can't. A fillet takes the corners a dimension between corners needs and leaves the
/// faces measured. A slot through an end leaves two pieces on one plane: still that face, not exactly.
#[test]
fn flat_faces_are_measured_when_their_corners_are_gone() {
    let mut f = boxed();
    let (near, far) = (f.face([0.0, 20.0, 15.0]), f.face([80.0, 20.0, 15.0]));
    let kind = |direction| DimensionKind::Faces { a: near.clone(), b: far.clone(), direction };
    let aligned = f.add(f.front, kind(LinearDirection::Aligned), None);
    let r = f.resolve(aligned);
    assert_reads(&r, 80.0, false);
    assert!(r.exact && r.points.len() == 4, "{r:?}");
    let spans = |p: &[Vec3], x: f64| p.iter().all(|q| (q.x - x).abs() < 1e-9) && (p[0].z - p[1].z).abs() > 30.0 - 1e-9;
    assert!(spans(&r.points[..2], 0.0) && spans(&r.points[2..], 80.0), "{r:?}");
    let along = f.add(f.front, kind(LinearDirection::Horizontal), None);
    assert_reads(&f.resolve(along), 80.0, false);
    let diagonal = f.add(f.front, kind(LinearDirection::Along(cad_values::Vec2::new(1.0, 1.0))), None);
    assert!((f.resolve(diagonal).measured.unwrap().value - 80.0 * 2f64.sqrt()).abs() < 1e-9);
    let seen = f.add(f.right, kind(LinearDirection::Aligned), None);
    assert!(matches!(&f.resolve(seen).status, Status::Unmeasurable(why) if why.contains("edge-on")), "{:?}", f.resolve(seen));
    let corners = f.linear(f.front, [0.0, 0.0, 30.0], [80.0, 0.0, 30.0], LinearDirection::Horizontal, Reading::Projected);
    assert_reads(&f.resolve(corners), 80.0, false);

    run(&mut f.s, "solid.fillet", json!({"edges": [[0, 20, 30], [80, 20, 30]], "radius": 5, "body": "Box"}));
    assert!(!matches!(f.resolve(corners).status, Status::Ok), "{:?}", f.resolve(corners));
    assert_reads(&f.resolve(aligned), 80.0, false);
    run(&mut f.s, "edit.undo", json!({}));

    run(&mut f.s, "solid.box", json!({"length": 5, "width": 4, "height": 32, "corner": [-1, 18, -1], "operation": "cut", "targets": ["Box"]}));
    let r = f.resolve(aligned);
    assert_reads(&r, 80.0, false);
    assert!(!r.exact, "{r:?}");
}

/// A face split on purpose is separate faces: its pieces are listed and none is chosen, though they
/// lie on one plane. A chamfer's face isn't parallel to the end it is measured from, and a hole's
/// isn't flat, so neither can be read; a suppressed feature says so.
#[test]
fn a_flat_face_that_isnt_one_face_or_isnt_parallel_says_so() {
    let mut f = boxed();
    let (near, far) = (f.face([0.0, 20.0, 15.0]), f.face([80.0, 20.0, 15.0]));
    let id = f.add(f.front, DimensionKind::Faces { a: near.clone(), b: far, direction: LinearDirection::Aligned }, None);
    let feature = f.s.doc.features.last().unwrap().name.clone();
    run(&mut f.s, "solid.chamfer", json!({"edges": [[80, 20, 30]], "distance": 5, "body": "Box"}));
    let slope = f.face([77.5, 20.0, 27.5]);
    let tilted = f.add(f.front, DimensionKind::Faces { a: near.clone(), b: slope, direction: LinearDirection::Aligned }, None);
    assert!(matches!(&f.resolve(tilted).status, Status::Unmeasurable(why) if why.contains("parallel")), "{:?}", f.resolve(tilted));
    run(&mut f.s, "solid.cylinder", json!({"radius": 3, "height": 42, "base": [20, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"]}));
    let round = f.face([17.0, 20.0, 15.0]);
    let not_flat = f.add(f.front, DimensionKind::Faces { a: near, b: round, direction: LinearDirection::Aligned }, None);
    assert!(matches!(&f.resolve(not_flat).status, Status::Unmeasurable(why) if why.contains("isn't flat")), "{:?}", f.resolve(not_flat));
    run(&mut f.s, "solid.split_face", json!({"body": "Box", "faces": [[0, 20, 15]], "plane": {"origin": [0, 20, 0], "normal": [0, 1, 0]}}));
    let r = f.resolve(id);
    assert!(matches!(&r.status, Status::Ambiguous(c) if c.len() >= 2) && r.measured.is_none(), "{r:?}");
    run(&mut f.s, "timeline.suppress", json!({"feature": feature, "suppressed": true}));
    assert_eq!(f.resolve(id).status, Status::Suppressed);
}

/// A boss of radius 5 along X on the box's right face reads Ø10 between its silhouettes in the front
/// view, exactly, with its silhouettes 10 apart from one end of it to the other. A notch across its
/// top leaves it the one cylindrical face, so it still reads Ø10, exactly. The right view looks along its axis, so it can't be measured there;
/// with the boss suppressed it is lost.
#[test]
fn a_cylinders_diameter_is_found_through_all_its_faces() {
    let mut f = boxed();
    run(&mut f.s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [80, 20, 15], "axis": "X", "operation": "join", "targets": ["Box"]}));
    let boss = f.s.doc.features.last().unwrap().name.clone();
    let face = f.face([90.0, 22.5, 15.0 + 5.0 * 30f64.to_radians().det_cos()]);
    let (front, right) =
        (f.add(f.front, DimensionKind::Cylinder { face: face.clone() }, None), f.add(f.right, DimensionKind::Cylinder { face }, None));
    let r = f.resolve(front);
    assert_reads(&r, 10.0, false);
    assert!(r.exact, "{r:?}");
    // Each silhouette from x = 80 to 100, one at z = 20 and the other at z = 10 (either way round).
    let [a, b, c, d] = r.points.as_slice() else { panic!("{r:?}") };
    let ends = |p: &Vec3, q: &Vec3| (p.x - 80.0).abs() < 1e-6 && (q.x - 100.0).abs() < 1e-6 && (p.z - q.z).abs() < 1e-9 && (p.y - 20.0).abs() < 1e-9;
    assert!(ends(a, b) && ends(c, d) && ((a.z - c.z).abs() - 10.0).abs() < 1e-9 && (a.z + c.z - 30.0).abs() < 1e-9, "{:?}", r.points);
    let r = f.resolve(right);
    assert!(matches!(&r.status, Status::Unmeasurable(why) if why.contains("end-on")), "{r:?}");
    run(&mut f.s, "solid.box", json!({"length": 2, "width": 50, "height": 3, "corner": [89, -1, 18], "operation": "cut", "targets": ["Box"]}));
    let r = f.resolve(front);
    assert_reads(&r, 10.0, false);
    assert!(r.exact, "the notch leaves one cylindrical face: {r:?}");
    run(&mut f.s, "timeline.suppress", json!({"feature": boss, "suppressed": true}));
    let r = f.resolve(front);
    // The boss that made its face is suppressed, so the dimension says so: it isn't lost.
    assert!(matches!(&r.status, Status::Suppressed), "{r:?}");
}

/// The point `degrees` from the top of the sphere at `centre` of `radius`, off its seams.
fn on_sphere(centre: [f64; 3], radius: f64, degrees: f64) -> [f64; 3] {
    let (up, out) = (degrees.to_radians().det_cos(), degrees.to_radians().det_sin() * FRAC_1_SQRT_2);
    [centre[0] + radius * out, centre[1] - radius * out, centre[2] + radius * up]
}

/// A sphere's size reads SR on the arc of its contour that lies on its faces, unless they are the
/// whole sphere. A ball of radius 6 on the end of a Ø10 boss along X ends where it meets the boss,
/// x = 100 - √11: the front view reads SR6.00 on the contour past that, its arc's middle at x = 106;
/// the right view, which looks along the boss, on its whole contour. A notch whose rims' planes
/// cross the front contour on the ball leaves it rim to rim, and a new radius of 7 reads SR7.00.
/// A cap of radius 12 standing 4 above the box's top reads SR12.00 in the front view on the arc
/// above the top (its middle at z = 34) and is refused in a top view, which sees its rim, not its
/// radius. With the cap suppressed it says so.
#[test]
fn a_spheres_size_reads_on_its_contour_where_its_faces_are() {
    let mut f = boxed();
    run(&mut f.s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [80, 20, 15], "axis": "X", "operation": "join", "targets": ["Box"]}));
    run(&mut f.s, "solid.sphere", json!({"radius": 6, "center": [100, 20, 15], "operation": "join", "targets": ["Box"]}));
    let ball = f.s.doc.features.last().unwrap().id;
    run(&mut f.s, "solid.sphere", json!({"radius": 12, "center": [40, 20, 22], "operation": "join", "targets": ["Box"]}));
    let cap_feature = f.s.doc.features.last().unwrap().id;
    let (end, cap) = (f.face(on_sphere([100.0, 20.0, 15.0], 6.0, 60.0)), f.face(on_sphere([40.0, 20.0, 22.0], 12.0, 30.0)));
    let sphere = |face: &ModelFace| DimensionKind::Sphere { face: face.clone() };
    let (front, right) = (f.add(f.front, sphere(&end), None), f.add(f.right, sphere(&end), None));
    let r = f.resolve(front);
    assert_reads(&r, 6.0, false);
    assert_eq!((r.text.as_deref(), r.label), (Some("SR6.00"), Some(LabelKind::SphericalRadius)), "{r:?}");
    let rim = 100.0 - 11f64.sqrt();
    let [centre, start, mid, stop] = r.points.as_slice() else { panic!("{r:?}") };
    assert!(centre.dist(Vec3::new(100.0, 20.0, 15.0)) < 1e-9 && mid.dist(Vec3::new(106.0, 20.0, 15.0)) < 1e-6, "{:?}", r.points);
    assert!((start.x - rim).abs() < 1e-6 && (stop.x - rim).abs() < 1e-6 && (start.z - stop.z).abs() > 9.0, "rim to rim: {:?}", r.points);
    let r = f.resolve(right);
    assert_reads(&r, 6.0, false);
    assert!(r.points[1].dist(r.points[3]) < 1e-9, "the whole contour: {:?}", r.points);
    // A notch behind the ball (y 22 to 30) has rims on x = 104 and z = 11 and 19, whose planes also
    // cross the front contour where the ball goes on: it still reads rim to rim.
    run(&mut f.s, "solid.box", json!({"length": 6, "width": 8, "height": 8, "corner": [104, 22, 11], "operation": "cut", "targets": ["Box"]}));
    let r = f.resolve(front);
    assert_eq!(r.text.as_deref(), Some("SR6.00"), "{r:?}");
    let [_, start, mid, stop] = r.points.as_slice() else { panic!("{r:?}") };
    assert!(mid.dist(Vec3::new(106.0, 20.0, 15.0)) < 1e-6, "{:?}", r.points);
    assert!((start.x - rim).abs() < 1e-6 && (stop.x - rim).abs() < 1e-6, "rim to rim past the notch's planes: {:?}", r.points);
    run(&mut f.s, "timeline.edit", json!({"feature": ball.to_string(), "set": {"radius": 7}}));
    let r = f.resolve(front);
    assert_eq!(r.text.as_deref(), Some("SR7.00"), "the ball's new radius: {r:?}");
    assert!(r.points[2].dist(Vec3::new(107.0, 20.0, 15.0)) < 1e-6, "{:?}", r.points);
    let on_top = f.add(f.front, sphere(&cap), None);
    let r = f.resolve(on_top);
    assert_eq!(r.text.as_deref(), Some("SR12.00"), "{r:?}");
    let [_, start, mid, stop] = r.points.as_slice() else { panic!("{r:?}") };
    assert!(mid.dist(Vec3::new(40.0, 20.0, 34.0)) < 1e-6 && (start.z - 30.0).abs() < 1e-6 && (stop.z - 30.0).abs() < 1e-6, "{:?}", r.points);
    let top = f.d.allocate_id(&mut f.ids).unwrap();
    let (sheet, source) = (f.d.sheets[0].id, f.d.sources[0].id);
    let kind = ViewKind::Base { source, view: ViewDirection::Named(NamedView::Top) };
    let place = ViewPlace::At([300.0, 230.0]);
    let settings = ViewOverrides { scale: Some("1:2".parse().unwrap()), ..ViewOverrides::default() };
    f.d.add_views([Arc::new(View {
        id: top,
        sheet,
        kind,
        place,
        settings,
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    let from_above = f.add(top, sphere(&cap), None);
    let r = f.resolve(from_above);
    assert!(matches!(&r.status, Status::Unmeasurable(why) if why.contains("contour in this view isn't on it")), "{r:?}");
    run(&mut f.s, "timeline.suppress", json!({"feature": cap_feature, "suppressed": true}));
    assert!(matches!(f.resolve(on_top).status, Status::Suppressed), "{:?}", f.resolve(on_top));
}

/// Caps of radius 12 on the box's top whose contour arcs in the front view span 11° and 12°, either
/// side of one step of 32 round a circle, read SR12.00 on arcs that wide: their rims are circles, so
/// the contour is cut exactly where it leaves them.
#[test]
fn a_spheres_narrow_cap_reads_on_an_arc_as_wide_as_it() {
    for degrees in [11.0f64, 12.0] {
        let mut f = boxed();
        let half = (degrees / 2.0).to_radians();
        let centre = [40.0, 20.0, 30.0 - 12.0 * half.det_cos()];
        run(&mut f.s, "solid.sphere", json!({"radius": 12, "center": centre, "operation": "join", "targets": ["Box"]}));
        let cap = f.face(on_sphere(centre, 12.0, degrees / 4.0));
        let id = f.add(f.front, DimensionKind::Sphere { face: cap }, None);
        let r = f.resolve(id);
        assert_eq!(r.text.as_deref(), Some("SR12.00"), "{degrees}°: {r:?}");
        let [c, start, _, stop] = r.points.as_slice() else { panic!("{r:?}") };
        let spans = (*start - *c).normalized().unwrap().dot((*stop - *c).normalized().unwrap()).det_acos();
        assert!((spans - degrees.to_radians()).abs() < 1e-6, "{degrees}°: spans {}°", spans.to_degrees());
    }
}

/// Two bosses along X on the box's right face, radius 5 at z = 15 and radius 3 at z = 25: in the
/// front view the big one's near silhouette (z = 20) is 8 from the small one's far one (z = 28),
/// exactly, each silhouette from x = 80 to 100. The right view looks along their axes. A flat cut
/// along the small boss's top takes its far silhouette away; with the small boss suppressed it is
/// lost.
#[test]
fn two_cylinders_silhouettes_are_found_on_their_faces() {
    let mut f = boxed();
    for (radius, z) in [(5, 15), (3, 25)] {
        run(
            &mut f.s,
            "solid.cylinder",
            json!({"radius": radius, "height": 20, "base": [80, 20, z], "axis": "X", "operation": "join", "targets": ["Box"]}),
        );
    }
    let small = f.s.doc.features.last().unwrap().name.clone();
    let below = |r: f64, z: f64| [90.0, 20.0 - r * 0.5, z - r * 30f64.to_radians().det_cos()];
    let a = Silhouette { face: f.face(below(5.0, 15.0)), side: SilhouetteSide::Near };
    let b = Silhouette { face: f.face(below(3.0, 25.0)), side: SilhouetteSide::Far };
    let kind = DimensionKind::Silhouettes { a, b, direction: LinearDirection::Aligned };
    let (front, right) = (f.add(f.front, kind.clone(), None), f.add(f.right, kind, None));
    let r = f.resolve(front);
    assert_reads(&r, 8.0, false);
    assert!(r.exact, "{r:?}");
    let [a, b, c, d] = r.points.as_slice() else { panic!("{r:?}") };
    // Each from one end of the faces along the axis to the other, whichever way the axis runs.
    let at = |p: &Vec3, x: f64, z: f64| (p.x - x).abs() < 1e-6 && (p.y - 20.0).abs() < 1e-9 && (p.z - z).abs() < 1e-9;
    let runs = |p, q, z| (at(p, 80.0, z) && at(q, 100.0, z)) || (at(p, 100.0, z) && at(q, 80.0, z));
    assert!(runs(a, b, 20.0) && runs(c, d, 28.0), "{:?}", r.points);
    let r = f.resolve(right);
    assert!(matches!(&r.status, Status::Unmeasurable(why) if why.contains("end-on")), "{r:?}");
    run(&mut f.s, "solid.box", json!({"length": 31, "width": 50, "height": 10, "corner": [79, -1, 27], "operation": "cut", "targets": ["Box"]}));
    let r = f.resolve(front);
    assert!(matches!(&r.status, Status::Unmeasurable(why) if why.contains("far silhouette in this view isn't on it")), "{r:?}");
    run(&mut f.s, "timeline.suppress", json!({"feature": small, "suppressed": true}));
    let r = f.resolve(front);
    assert!(matches!(&r.status, Status::Lost(..) | Status::Suppressed), "{r:?}");
}

/// A slot through the front face splits it, and the top front edge with it; an angle is put on the
/// piece left of the slot, square to the back left edge. With the slot suppressed the edge is whole
/// again, and the piece's name finds it only through the face the piece was cut from: still square,
/// but found through a piece, so not exact.
#[test]
fn a_pieces_angle_on_the_whole_edge_again_is_not_exact() {
    let mut f = boxed();
    run(&mut f.s, "solid.box", json!({"length": 10, "width": 5, "height": 32, "corner": [35, -1, -1], "operation": "cut", "targets": ["Box"]}));
    let piece = f.edge([0.0, 0.0, 30.0], [35.0, 0.0, 30.0]);
    assert!(piece.name.contains('#'), "a piece's name: {}", piece.name);
    let back = f.edge([0.0, 40.0, 0.0], [0.0, 40.0, 30.0]);
    let square = f.add(f.front, DimensionKind::Angle { a: piece.into(), b: back.into(), reading: Reading::Projected, other_side: false }, None);
    let slot = f.s.doc.features.last().unwrap().name.clone();
    run(&mut f.s, "timeline.suppress", json!({"feature": slot, "suppressed": true}));
    let r = f.resolve(square);
    assert_reads(&r, std::f64::consts::FRAC_PI_2, false);
    assert!(!r.exact, "found through a piece");
}

/// Text given instead of the number is shown, and the number is still worked out: after the
/// length changes to 100 it reads 100 and shows the same text.
#[test]
fn an_override_shows_its_text_and_still_reads_the_model() {
    let mut f = boxed();
    let kind = DimensionKind::Linear {
        a: f.corner([0.0, 0.0, 0.0]),
        b: f.corner([80.0, 0.0, 0.0]),
        direction: LinearDirection::Horizontal,
        reading: Reading::Projected,
    };
    let id = f.add(f.front, kind, Some("≈80"));
    let r = f.resolve(id);
    assert_eq!((&r.status, r.text.as_deref()), (&Status::Overridden, Some("≈80")));
    assert_reads(&r, 80.0, false);
    let list = run(&mut f.s, "parameters.list", json!({"filter": "feature"}));
    let length = list["parameters"].as_array().unwrap().iter().find(|p| p["value"].as_f64() == Some(80.0)).unwrap()["name"].clone();
    run(&mut f.s, "parameters.change", json!({"name": length, "expression": "100 mm"}));
    let r = f.resolve(id);
    assert_eq!((&r.status, r.text.as_deref()), (&Status::Overridden, Some("≈80")));
    assert_reads(&r, 100.0, false);
}

/// A cone on the box's top, its base Ø20 at z = 30 and its apex 20 above, reads its included angle
/// 2·atan(1/2) in the front view and the right one, whose planes hold its axis: between its
/// silhouettes from the apex to its base's rim, 10 either side of the axis. An iso view reads the
/// same angle, foreshortened; a top view, along its axis, is refused. Made 10 tall, it reads 90°.
/// Half a cone, cut along its axis, is refused in the front view, where one silhouette is gone. With
/// the cone suppressed it says so.
#[test]
fn a_cones_angle_reads_between_its_silhouettes_where_its_faces_are() {
    let mut f = boxed();
    run(&mut f.s, "solid.cone", json!({"radius": 10, "height": 20, "base": [40, 20, 30], "operation": "join", "targets": ["Box"]}));
    let cone_feature = f.s.doc.features.last().unwrap().id;
    // 10 below the apex, the cone's radius is 5: an eighth of a turn round from the front.
    let on_cone = [40.0 + 5.0 * FRAC_1_SQRT_2, 20.0 - 5.0 * FRAC_1_SQRT_2, 40.0];
    let face = f.face(on_cone);
    let kind = || DimensionKind::Cone { face: face.clone() };
    let angle = 2.0 * 0.5f64.det_atan();
    // A new dimension of `kind` in `view`, read.
    let added = |f: &mut Fixture, view: u64, kind: DimensionKind| {
        let id = f.add(view, kind, None);
        f.resolve(id)
    };
    let front = f.add(f.front, kind(), None);
    let r = f.resolve(front);
    assert_reads(&r, angle, false);
    let apex = Vec3::new(40.0, 20.0, 50.0);
    let [a0, a1, b0, b1] = r.points.as_slice() else { panic!("{r:?}") };
    assert!(a0.dist(apex) < 1e-6 && b0.dist(apex) < 1e-6, "from the apex: {:?}", r.points);
    for rim in [a1, b1] {
        assert!((rim.z - 30.0).abs() < 1e-6 && (rim.y - 20.0).abs() < 1e-6 && ((rim.x - 40.0).abs() - 10.0).abs() < 1e-6, "{:?}", r.points);
    }
    assert!((a1.x - b1.x).abs() > 19.0, "either side of the axis: {:?}", r.points);
    let right = f.right;
    assert_reads(&added(&mut f, right, kind()), angle, false);
    let iso = base_view(&mut f, ViewDirection::Named(NamedView::IsoFrontRight), [320.0, 230.0]);
    let top = base_view(&mut f, ViewDirection::Named(NamedView::Top), [150.0, 250.0]);
    assert_reads(&added(&mut f, iso, kind()), angle, true);
    let r = added(&mut f, top, kind());
    assert!(matches!(&r.status, Status::Unmeasurable(why) if why.contains("end-on")), "{r:?}");
    run(&mut f.s, "timeline.edit", json!({"feature": cone_feature.to_string(), "set": {"height": 10}}));
    assert_reads(&f.resolve(front), std::f64::consts::FRAC_PI_2, false);
    run(&mut f.s, "timeline.suppress", json!({"feature": cone_feature, "suppressed": true}));
    assert!(matches!(f.resolve(front).status, Status::Suppressed), "{:?}", f.resolve(front));
    // Half a cone of its own: the half past x = 140 cut away.
    run(&mut f.s, "solid.cone", json!({"radius": 10, "height": 20, "base": [140, 20, 0], "operation": "new", "body_name": "Half"}));
    let half_feature = f.s.doc.features.last().unwrap().id;
    run(&mut f.s, "solid.box", json!({"length": 15, "width": 30, "height": 25, "corner": [140, 5, -1], "operation": "cut", "targets": ["Half"]}));
    let half = f.s.model.state().bodies.iter().find(|b| b.name == "Half").unwrap().clone();
    let index = face_index_at(&half, Vec3::new(140.0 - 5.0 * FRAC_1_SQRT_2, 20.0 - 5.0 * FRAC_1_SQRT_2, 10.0)).unwrap();
    let face =
        ModelFace { identity: None, body: "Half".into(), origin_feature: half_feature, name: face_names(&half)[index].clone(), path: Vec::new() };
    let not_whole = |r: &Resolved| matches!(&r.status, Status::Unmeasurable(why) if why.contains("isn't a whole cone in this view"));
    let front_view = f.front;
    let r = added(&mut f, front_view, DimensionKind::Cone { face: face.clone() });
    assert!(not_whole(&r), "{r:?}");
    // Seen tilted off its axis's plane, its silhouettes aren't opposite: looking along (2, 0, 1), they
    // are 104.5° either way round the axis from +X, both on the kept half, so it reads, foreshortened;
    // along (0, 2, 1), one is at 194.5° on it and the other at -14.5°, cut away.
    let looking = |direction: [f64; 3]| ViewDirection::Looking(Looking { direction, up: [0.0, 0.0, 1.0], origin: [0.0; 3] });
    let both = base_view(&mut f, looking([2.0, 0.0, 1.0]), [100.0, 250.0]);
    assert_reads(&added(&mut f, both, DimensionKind::Cone { face: face.clone() }), angle, true);
    let one = base_view(&mut f, looking([0.0, 2.0, 1.0]), [300.0, 80.0]);
    let r = added(&mut f, one, DimensionKind::Cone { face });
    assert!(not_whole(&r), "{r:?}");
}

/// A base view of `f`'s model along `direction` at 1:2, centred `at` on the sheet: its id.
fn base_view(f: &mut Fixture, direction: ViewDirection, at: [f64; 2]) -> u64 {
    let id = f.d.allocate_id(&mut f.ids).unwrap();
    let (sheet, source) = (f.d.sheets[0].id, f.d.sources[0].id);
    let kind = ViewKind::Base { source, view: direction };
    let settings = ViewOverrides { scale: Some("1:2".parse().unwrap()), ..ViewOverrides::default() };
    f.d.add_views([Arc::new(View {
        id,
        sheet,
        kind,
        place: ViewPlace::At(at),
        settings,
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    id
}

#[test]
fn auto_mark_exclusions_follow_the_existing_reference_statuses() {
    use solidcraft_doc::drawing::auto_marks::resolve_exclusions;
    let mut f = boxed();
    let edge = f.edge([0.0, 0.0, 0.0], [80.0, 0.0, 0.0]);
    let mut missing = edge.clone();
    missing.body = "Missing".into();
    let read = |f: &Fixture| resolve_exclusions(&f.s.doc, &f.s.model, &[edge.clone(), missing.clone()]).unwrap();
    let first = read(&f);
    assert_eq!(first[0].status, Status::Ok);
    assert!(first[0].edge_index.is_some());
    assert!(matches!(first[1].status, Status::Lost(..)));
    assert!(first[1].edge_index.is_none());
    let name = f.s.doc.features.last().unwrap().name.clone();
    run(&mut f.s, "timeline.suppress", json!({"feature": name, "suppressed": true}));
    assert_eq!(read(&f)[0].status, Status::Suppressed);
    run(&mut f.s, "timeline.suppress", json!({"feature": name, "suppressed": false}));
    assert_eq!(read(&f)[0].status, Status::Ok);
    let bad = ModelEdge { identity: None, body: String::new(), ..edge.clone() };
    assert!(resolve_exclusions(&f.s.doc, &f.s.model, &[bad]).is_err());
}

#[test]
fn auto_mark_candidates_include_both_hole_rims_without_view_line_visibility() {
    use cad_values::Plane;
    use solidcraft_doc::drawing::auto_marks::{circular_edges, group_candidates};
    let mut f = boxed();
    run(
        &mut f.s,
        "solid.cylinder",
        json!({"radius": 6, "height": 42, "base": [40, -1, 15], "axis": "Y", "operation": "cut", "targets": ["Box"], "name": "Hole"}),
    );
    let body = f.body();
    let arcs = circular_edges(&body, &[], &Plane::XZ).unwrap();
    let hole: Vec<_> = arcs.iter().filter(|a| (a.radius - 6.0).abs() < 1e-6 && (a.center.x - 40.0).abs() < 1e-6).collect();
    assert!(hole.iter().any(|a| a.depth.abs() < 1e-6));
    assert!(hole.iter().any(|a| (a.depth - 40.0).abs() < 1e-6));
    assert!(hole.iter().all(|a| a.edge.body == "Box" && a.edge.path.is_empty()));
    let marks = group_candidates(&arcs).unwrap();
    let hole_marks: Vec<_> = marks.iter().filter(|m| (m.radius - 6.0).abs() < 1e-6 && (m.center.x - 40.0).abs() < 1e-6).collect();
    assert_eq!(hole_marks.len(), 1);
    assert!(hole_marks[0].sources.len() >= 2);
    let end_on = circular_edges(&body, &[], &Plane::YZ).unwrap();
    assert!(!end_on.iter().any(|a| (a.radius - 6.0).abs() < 1e-6));
}

#[test]
fn auto_mark_exclusion_split_is_reported_and_recovers_after_undo() {
    use solidcraft_doc::drawing::auto_marks::resolve_exclusions;
    let mut f = boxed();
    let edge = f.edge([0.0, 0.0, 30.0], [80.0, 0.0, 30.0]);
    run(&mut f.s, "solid.box", json!({"length": 10, "width": 5, "height": 5, "corner": [35, -1, 26], "operation": "cut", "targets": ["Box"]}));
    let read = |f: &Fixture| resolve_exclusions(&f.s.doc, &f.s.model, std::slice::from_ref(&edge)).unwrap().remove(0);
    let split = read(&f);
    assert!(matches!(&split.status, Status::Ambiguous(candidates) if candidates.len() == 2));
    assert!(split.edge_index.is_none());
    run(&mut f.s, "edit.undo", json!({}));
    assert_eq!(read(&f).status, Status::Ok);
}

#[test]
fn auto_mark_candidate_scan_rejects_invalid_paths_and_view_basis() {
    use cad_values::Plane;
    use solidcraft_doc::drawing::auto_marks::circular_edges;
    let f = boxed();
    let body = f.body();
    assert!(circular_edges(&body, &[0], &Plane::XZ).is_err());
    let invalid = Plane { x: Vec3::ZERO, ..Plane::XZ };
    assert!(circular_edges(&body, &[], &invalid).is_err());
    let skewed = Plane { y: Plane::XZ.x, ..Plane::XZ };
    assert!(circular_edges(&body, &[], &skewed).is_err());
}

#[test]
fn auto_mark_rule_commands_preserve_exclusions_and_undo() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length":100,"width":50,"height":20,"body_name":"Block"}));
    run(&mut s, "solid.cylinder", json!({"radius":6,"height":52,"base":[40,-1,10],"axis":"Y","operation":"cut","targets":["Block"],"name":"Hole"}));
    let drawing = run(&mut s, "drawing.create", json!({}));
    let sheet = drawing["sheets"][0]["id"].clone();
    let view = run(&mut s, "drawing.view.base", json!({"sheet":sheet,"view":"front","scale":"1:1"}))["view"].clone();
    let set = "drawing.auto_center_mark.set";
    let inspect = "drawing.auto_center_mark.inspect";
    let exclude = "drawing.auto_center_mark.exclude";
    let include = "drawing.auto_center_mark.include";
    assert_eq!(run(&mut s, set, json!({"view":view,"enabled":true}))["changed"], true);
    assert_eq!(run(&mut s, set, json!({"view":view,"enabled":true}))["changed"], false);
    let unchanged = s.drawing("test").unwrap().to_json().unwrap();
    assert!(s.execute(exclude, &json!({"view":view,"edge":[5,0,0]})).is_err());
    assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), unchanged);
    let result = run(&mut s, exclude, json!({"view":view,"edge":[46,0,10]}));
    assert_eq!(result["exclusions"][0]["status"], "ok");
    let reference = result["exclusions"][0]["reference"].clone();
    assert_eq!(run(&mut s, exclude, json!({"view":view,"edge":[46,0,10]}))["changed"], false);
    let saved = s.drawing("test").unwrap().to_json().unwrap();
    let reopened = Drawing::from_json(&saved).unwrap();
    assert_eq!(reopened.views.iter().filter_map(|v| v.centre_marks.as_ref()).next().unwrap().exclude.len(), 1);
    assert_eq!(run(&mut s, include, json!({"view":view,"reference":reference}))["changed"], true);
    assert!(run(&mut s, inspect, json!({"view":view}))["exclusions"].as_array().unwrap().is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, inspect, json!({"view":view}))["exclusions"].as_array().unwrap().len(), 1);
    run(&mut s, set, json!({"view":view,"enabled":false}));
    assert_eq!(run(&mut s, inspect, json!({"view":view}))["enabled"], false);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, inspect, json!({"view":view}))["exclusions"].as_array().unwrap().len(), 1);
    let drawing_id = solidcraft_doc::ids::encode(s.open_drawing.unwrap());
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "timeline.delete", json!({"feature":"Hole"}));
    run(&mut s, "drawing.open", json!({"drawing":drawing_id}));
    assert_eq!(run(&mut s, inspect, json!({"view":view}))["exclusions"][0]["status"], "lost");
    assert_eq!(run(&mut s, include, json!({"view":view,"reference":reference}))["changed"], true);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, inspect, json!({"view":view}))["exclusions"][0]["status"], "lost");
    run(&mut s, "drawing.close", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "drawing.open", json!({"drawing":drawing_id}));
    assert_eq!(run(&mut s, inspect, json!({"view":view}))["exclusions"][0]["status"], "ok");
}

#[test]
fn auto_mark_candidates_group_a_real_counterbore_by_connected_faces() {
    use cad_values::Plane;
    use solidcraft_doc::drawing::auto_marks::{circular_edges, group_candidates};
    let mut f = boxed();
    run(&mut f.s, "solid.cylinder", json!({"radius":6,"height":42,"base":[40,-1,15],"axis":"Y","operation":"cut","targets":["Box"],"name":"Hole"}));
    run(
        &mut f.s,
        "solid.cylinder",
        json!({"radius":10,"height":7,"base":[40,-1,15],"axis":"Y","operation":"cut","targets":["Box"],"name":"Counterbore"}),
    );
    let arcs = circular_edges(&f.body(), &[], &Plane::XZ).unwrap();
    let marks = group_candidates(&arcs).unwrap();
    let centre = Plane::XZ.to_local(Vec3::new(40.0, 0.0, 15.0));
    let at_hole: Vec<_> = marks.iter().filter(|mark| mark.center.dist(centre) < 1e-6).collect();
    assert_eq!(at_hole.len(), 1, "{marks:?}");
    assert!((at_hole[0].radius - 10.0).abs() < 1e-6);
    assert!(at_hole[0].sources.len() >= 3);
}

#[test]
fn auto_mark_inspect_reports_excessive_limits_and_clears_when_disabled() {
    let mut s = crate::session();
    let pin_reply = run(&mut s, "component.create", json!({"name": "Pin"}));
    let comp = pin_reply["component"].as_u64().unwrap();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [0, 0, 0], "axis": "Y", "operation": "new"}));

    let mut doc = (*s.doc).clone();
    for i in 1..1025 {
        doc.add_occurrence(
            comp,
            0,
            solidcraft_doc::rigid(cad_values::Vec3::new(i as f64 * 20.0, 0.0, 0.0), cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0),
        )
        .unwrap();
    }
    let mut s = crate::session_new(doc);
    let drawing = run(&mut s, "drawing.create", json!({}));
    let sheet = drawing["sheets"][0]["id"].clone();
    let view = run(&mut s, "drawing.view.base", json!({"sheet": sheet, "view": "front", "scale": "1:1"}))["view"].clone();

    // Enabling automatic marks reports the limit in reason
    let set_result = run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": true}));
    assert_eq!(set_result["enabled"], true);
    assert!(set_result["reason"].as_str().unwrap().contains("more than 2048 automatic-mark edges to group"));

    // Inspect exposes the reason
    let inspect_result = run(&mut s, "drawing.auto_center_mark.inspect", json!({"view": view}));
    assert_eq!(inspect_result["enabled"], true);
    assert!(inspect_result["reason"].as_str().unwrap().contains("more than 2048 automatic-mark edges to group"));

    // Disabling clears the reason
    let unset_result = run(&mut s, "drawing.auto_center_mark.set", json!({"view": view, "enabled": false}));
    assert_eq!(unset_result["enabled"], false);
    assert!(unset_result.get("reason").is_none());
}

/// #28793: picking a face by a point on it must not be refused as "on 2 faces" when another
/// body merely has a face within its 5 % pick reach. Genuine ties (touching coplanar faces,
/// shared edges) remain refused, and the 5 % fallback stays for points off every face.
#[test]
fn face_dimension_point_pick_prefers_exact_face_over_nearby_body() {
    let front_view = |s: &mut Session| -> Value {
        let drawing = run(s, "drawing.create", json!({"standard_views": true}));
        let views = drawing["sheets"][0]["views"].as_array().unwrap();
        let front = views.iter().find(|v| v["name"] == "Front" || v["label"] == "Front" || v["direction"] == "front").unwrap_or(&views[0]);
        front["id"].clone()
    };

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"name": "Plate", "length": 650, "width": 600, "height": 18}));
    run(&mut s, "solid.box", json!({"operation": "new", "name": "Plate 2", "length": 650, "width": 600, "height": 18, "corner": [0, 0, 22]}));
    let front = front_view(&mut s);

    // Exact repro from #28793: top and bottom of Plate with Plate 2 4 mm above (well inside 5 % ≈ 44 mm).
    let r = run(
        &mut s,
        "drawing.dimension.add",
        json!({"view": front, "dry_run": true, "kind": {"faces": {"a": [325, 300, 18], "b": [325, 300, 0], "direction": "vertical"}}}),
    );
    assert!((r["value"].as_f64().unwrap() - 18.0).abs() < 1e-6, "{r}");

    // Gap between the two parallel panels: each pick lies exactly on its own panel's face.
    let gap = run(
        &mut s,
        "drawing.dimension.add",
        json!({"view": front, "dry_run": true, "kind": {"faces": {"a": [325, 300, 22], "b": [325, 300, 18], "direction": "vertical"}}}),
    );
    assert!((gap["value"].as_f64().unwrap() - 4.0).abs() < 1e-6, "{gap}");

    // Slightly rounded point (0.01 mm off Plate's top face, 3.99 mm from Plate 2) still picks Plate.
    let near = run(
        &mut s,
        "drawing.dimension.add",
        json!({"view": front, "dry_run": true, "kind": {"faces": {"a": [325, 300, 18.01], "b": [325, 300, 0], "direction": "vertical"}}}),
    );
    assert!((near["value"].as_f64().unwrap() - 18.0).abs() < 1e-6, "{near}");

    // Shared edge on one body is genuinely on 2 faces and stays refused.
    let edge_err = s
        .execute(
            "drawing.dimension.add",
            &json!({"view": front, "dry_run": true, "kind": {"faces": {"a": [0, 300, 18], "b": [325, 300, 0], "direction": "vertical"}}}),
        )
        .unwrap_err()
        .to_string();
    assert!(edge_err.contains("is on 2 faces"), "{edge_err}");

    // Far-away point is refused as "no face".
    let far_err = s
        .execute(
            "drawing.dimension.add",
            &json!({"view": front, "dry_run": true, "kind": {"faces": {"a": [325, 300, 200], "b": [325, 300, 0], "direction": "vertical"}}}),
        )
        .unwrap_err()
        .to_string();
    assert!(far_err.contains("no face at"), "{far_err}");

    // Genuine coplanar touch between two bodies stays refused as ambiguous.
    let mut s_touch = Session::default();
    run(&mut s_touch, "solid.box", json!({"name": "Bottom", "length": 100, "width": 100, "height": 18}));
    run(&mut s_touch, "solid.box", json!({"operation": "new", "name": "Top", "length": 100, "width": 100, "height": 18, "corner": [0, 0, 18]}));
    let front = front_view(&mut s_touch);
    let touch_err = s_touch
        .execute(
            "drawing.dimension.add",
            &json!({"view": front, "dry_run": true, "kind": {"faces": {"a": [50, 50, 18], "b": [50, 50, 0], "direction": "vertical"}}}),
        )
        .unwrap_err()
        .to_string();
    assert!(touch_err.contains("is on 2 faces"), "{touch_err}");

    // Single body: 5 % pick reach still catches a rough pick off every face.
    let mut s_one = Session::default();
    run(&mut s_one, "solid.box", json!({"name": "Plate", "length": 650, "width": 600, "height": 18}));
    let front = front_view(&mut s_one);
    let rough = run(
        &mut s_one,
        "drawing.dimension.add",
        json!({"view": front, "dry_run": true, "kind": {"faces": {"a": [325, 300, 19.0], "b": [325, 300, 0], "direction": "vertical"}}}),
    );
    assert!((rough["value"].as_f64().unwrap() - 18.0).abs() < 1e-6, "{rough}");

    // Small body 0.1 mm above a much larger slab: a pick 0.005 mm off the small body's face
    // resolves to the small body rather than being stolen by the slab's larger relative tier.
    let mut s_scale = Session::default();
    run(&mut s_scale, "solid.box", json!({"name": "Slab", "length": 1000, "width": 1000, "height": 20}));
    run(&mut s_scale, "solid.box", json!({"operation": "new", "name": "Pin", "length": 10, "width": 10, "height": 10, "corner": [500, 500, 20.1]}));
    let front = front_view(&mut s_scale);
    let small = run(
        &mut s_scale,
        "drawing.dimension.add",
        json!({"view": front, "dry_run": true, "kind": {"faces": {"a": [505, 505, 20.095], "b": [505, 505, 30.1], "direction": "vertical"}}}),
    );
    assert!((small["value"].as_f64().unwrap() - 10.0).abs() < 1e-6, "{small}");
}
