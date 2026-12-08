//! A FreeCAD file's design history as SolidCraft's own typed data, read from cadmpeg's design
//! layer (`CadIr::design`, CADIR 11), for `crates/io` to rebuild as SolidCraft features. No
//! cadmpeg type crosses this module's public API (RFC 0021).
//!
//! History order is the Body containers' member order (a PartDesign Body is an ordered
//! container whose `Tip` is its rollback), then the features outside every Body. A feature's
//! name is its FreeCAD Label; its object is FreeCAD's internal name, which placements and saved
//! references are keyed by. Values bound to a parameter are that parameter's value.

use std::collections::HashMap;

use cad_values::{Vec2, Vec3};

use crate::{
    Combine, HistoryEdge, HistoryEdgeSet, HistoryExtrude, HistoryFeature, HistoryLayout, HistoryLimit, HistoryOperation, HistoryPattern,
    HistoryPrimitive, HistoryRevolve, HistoryShape, HistorySketch, HistorySpan, HistoryTurn, PointRole, SketchConstraintItem, SketchGeometry,
    SketchItem, SketchOperand, SketchRule,
};
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::body::{Pattern, PatternSeeds};
use cadmpeg_ir::design::ops::dressup::{ChamferSize, FilletSet, FilletSize};
use cadmpeg_ir::design::ops::shared::{Limit, PatternLayout, RadialDimension, Spacing, Span};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DefiningRole, DistanceAxis, EntityDefinition, Operand, Planar, PlanarCurve, RadialMeasure, SketchConstraint, SketchEntity,
    SketchPlane, SketchRelation,
};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin, PrimitiveShape, Revolve};
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp, SolidOutput};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point2, Vector3};

/// The features of `ir`'s design in history order, and its sketches by id.
pub(crate) fn read(ir: &CadIr) -> (Vec<HistoryFeature>, HashMap<String, HistorySketch>) {
    let r = Reader { ir };
    (r.features(), r.sketches())
}

struct Reader<'a> {
    ir: &'a CadIr,
}

/// The text after the last `#` of a cadmpeg id: FreeCAD's object name in an fcstd id.
fn object_name(id: &str) -> String {
    id.rsplit_once('#').map_or(id, |(_, n)| n).to_string()
}

fn v3(v: Vector3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

fn pt3(p: cadmpeg_ir::math::Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

fn p2(p: Point2) -> Vec2 {
    Vec2::new(p.u, p.v)
}

impl Reader<'_> {
    fn features(&self) -> Vec<HistoryFeature> {
        let design = &self.ir.design;
        let by_id: HashMap<&str, &Feature> = design.features.iter().map(|f| (f.id.as_str(), f)).collect();
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for root in design.scopes.iter().flat_map(|s| s.roots.iter()) {
            let Some(container) = design.containers.iter().find(|c| c.id() == root) else { continue };
            let (members, body): (Vec<&Member>, Option<(String, String)>) = match container {
                Container::Ordered { name, kind, members, .. } => {
                    let body = (*kind == OrderedKind::Body).then(|| {
                        let object = object_name(root.as_str());
                        (name.clone().unwrap_or_else(|| object.clone()), object)
                    });
                    (members.iter().collect(), body)
                }
                Container::Unordered { members, .. } | Container::Unstated { members, .. } => (members.iter().collect(), None),
            };
            for member in members {
                let Member::Feature(id) = member else { continue };
                let Some(feature) = by_id.get(id.as_str()) else { continue };
                if seen.insert(id.as_str()) {
                    out.push(self.feature(feature, body.clone()));
                }
            }
        }
        out
    }

    fn feature(&self, f: &Feature, body: Option<(String, String)>) -> HistoryFeature {
        let object = f.native_ref.as_ref().map_or_else(|| object_name(f.id.as_str()), |r| object_name(r.as_str()));
        let (body, body_object) = body.unzip();
        HistoryFeature {
            id: f.id.as_str().to_string(),
            name: f.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| object.clone()),
            object,
            body,
            body_object,
            suppressed: f.suppressed.as_ref().is_some_and(|d| self.flag(d)),
            operation: self.operation(&f.definition.operation),
        }
    }

    fn parameter(&self, p: &ParameterId) -> Option<&ParameterValue> {
        self.ir.design.parameters.iter().find(|x| &x.id == p)?.value.as_ref()
    }

    fn driven(&self, p: &ParameterId) -> bool {
        self.ir.design.parameters.iter().find(|x| &x.id == p).is_some_and(|x| matches!(x.definition, ParameterDefinition::Driven))
    }

    /// A Boolean dimension's value: a literal, or its parameter's (negated) value.
    fn flag(&self, d: &Dimension<bool>) -> bool {
        let param = |p| match self.parameter(p) {
            Some(ParameterValue::Boolean(b)) => Some(*b),
            _ => None,
        };
        match d {
            Dimension::Literal(b) => *b,
            Dimension::Parameter(p) => param(p).unwrap_or(false),
            Dimension::Negated(p) => param(p).is_some_and(|b| !b),
        }
    }

    /// A quantity's value in its canonical unit (mm, radians, a count).
    fn num<T: Copy + Into<f64>>(&self, d: &Dimension<T>) -> Option<f64> {
        let param = |p| match self.parameter(p)? {
            ParameterValue::Number(v) => Some(v.get()),
            ParameterValue::Integer(v) => Some(*v as f64),
            _ => None,
        };
        let v = match d {
            Dimension::Literal(t) => (*t).into(),
            Dimension::Parameter(p) => param(p)?,
            Dimension::Negated(p) => -param(p)?,
        };
        v.is_finite().then_some(v)
    }

    fn count(&self, d: &Option<Dimension<u32>>) -> Option<u64> {
        let n = self.num(d.as_ref()?)?;
        (n >= 0.0 && n.fract() == 0.0 && n <= 1e9).then_some(n as u64)
    }

    fn combine(&self, output: &SolidOutput) -> Combine {
        match &output.boolean {
            Some(Boolean::Apply { op, .. }) => match op {
                BooleanOp::Cut => Combine::Cut,
                BooleanOp::Intersect => Combine::Intersect,
                _ => Combine::Join,
            },
            _ => Combine::New,
        }
    }

    fn operation(&self, op: &FeatureOperation) -> HistoryOperation {
        use HistoryOperation as H;
        match op {
            FeatureOperation::Sketch(id) => H::Sketch(id.as_str().to_string()),
            FeatureOperation::Datum(_) => H::Datum,
            FeatureOperation::Stored { .. } => H::Stored,
            FeatureOperation::Extrude(e) => H::Extrude(self.extrude(e)),
            FeatureOperation::Revolve(r) => H::Revolve(self.revolve(r)),
            FeatureOperation::Primitive(p) => H::Primitive(HistoryPrimitive { shape: self.shape(&p.shape), combine: self.combine(&p.output) }),
            FeatureOperation::Fillet(f) => H::Fillet(f.sets.iter().map(|s| self.fillet_set(s)).collect()),
            FeatureOperation::Chamfer(c) => H::Chamfer(
                c.sets
                    .iter()
                    .map(|s| {
                        let (size, size2, angle, other) = match &s.size {
                            Some(ChamferSize::Distance(d)) => (self.num(d), None, None, None),
                            Some(ChamferSize::Distances { first, second }) => {
                                (first.as_ref().and_then(|d| self.num(d)), second.as_ref().and_then(|d| self.num(d)), None, None)
                            }
                            Some(ChamferSize::DistanceAngle { distance, angle }) => {
                                (distance.as_ref().and_then(|d| self.num(d)), None, angle.as_ref().and_then(|d| self.num(d)), None)
                            }
                            _ => (None, None, None, Some("chamfer size")),
                        };
                        let (edges, unread) = self.edges(&s.edges);
                        HistoryEdgeSet { edges, unread, size, size2, angle, flip: s.flip.as_ref().is_some_and(|d| self.flag(d)), other }
                    })
                    .collect(),
            ),
            FeatureOperation::Pattern(p) => H::Pattern(self.pattern(p)),
            FeatureOperation::Shell(_) => H::Other("shell"),
            FeatureOperation::Hole(_) => H::Other("hole"),
            FeatureOperation::Loft(_) => H::Other("loft"),
            FeatureOperation::Sweep(_) => H::Other("sweep"),
            FeatureOperation::Combine(_) => H::Other("boolean"),
            FeatureOperation::Draft(_) => H::Other("draft"),
            FeatureOperation::Thicken(_) => H::Other("thickness"),
            _ => H::Other("operation"),
        }
    }

    /// The id of the one whole sketch `profile` picks.
    fn sketch_of<O: cadmpeg_ir::design::selection::MemberOrder>(profile: &Selection<O>) -> Option<String> {
        let Picks::Named(picks) = &profile.picks else { return None };
        match picks.as_slice() {
            [one] => match &one.target {
                PickTarget::Sketch(id) => Some(id.as_str().to_string()),
                _ => None,
            },
            _ => None,
        }
    }

    fn limit(&self, l: &Limit<cadmpeg_ir::scalar::Length>) -> HistoryLimit {
        match l {
            Limit::Amount(d) => self.num(d).map_or(HistoryLimit::Other("length"), HistoryLimit::Length),
            Limit::ThroughAll => HistoryLimit::ThroughAll,
            Limit::AtOrigin => HistoryLimit::Length(0.0),
            Limit::Next => HistoryLimit::Other("up to the next face"),
            Limit::Last => HistoryLimit::Other("up to the last face"),
            _ => HistoryLimit::Other("up to a face"),
        }
    }

    fn extrude(&self, e: &Extrude) -> HistoryExtrude {
        let (along, reversed) = match &e.direction {
            Some(ExtrudeDirection::ProfileNormal { reversed }) => (None, reversed.as_ref().is_some_and(|d| self.flag(d))),
            Some(ExtrudeDirection::Along { direction, .. }) => (direction.resolved.map(|d| v3(Vector3::from(d))), false),
            None => (None, false),
        };
        let span = match &e.span {
            Some(Span::Between { start, end }) => match (&**start, &**end) {
                (Limit::AtOrigin, end) => HistorySpan::OneSided(self.limit(end)),
                (Limit::ThroughAll, Limit::ThroughAll) => HistorySpan::TwoSided { first: HistoryLimit::ThroughAll, second: HistoryLimit::ThroughAll },
                (start, end) => HistorySpan::TwoSided { first: self.limit(end), second: self.limit(start) },
            },
            Some(Span::Symmetric { amount: Some(a), .. }) => {
                HistorySpan::Symmetric(self.num(a).map_or(HistoryLimit::Other("length"), HistoryLimit::Length))
            }
            _ => HistorySpan::Unknown,
        };
        HistoryExtrude {
            sketch: Self::sketch_of(&e.profile),
            off_plane: !matches!(e.origin, None | Some(ExtrudeOrigin::ProfilePlane)),
            not_solid: matches!(e.output.body, Some(BodyForm::Sheet | BodyForm::Thin(_))),
            along,
            reversed,
            span,
            drafted: e.draft.is_some(),
            combine: self.combine(&e.output),
        }
    }

    fn revolve(&self, r: &Revolve) -> HistoryRevolve {
        let angle = |l: &Limit<cadmpeg_ir::scalar::Angle>| match l {
            Limit::Amount(d) => self.num(d),
            _ => None,
        };
        let turn = match &r.span {
            Some(Span::Between { start, end }) => match &**start {
                Limit::AtOrigin => HistoryTurn::OneSided(angle(end)),
                start => HistoryTurn::TwoSided(angle(end), angle(start)),
            },
            Some(Span::Symmetric { amount, .. }) => HistoryTurn::Symmetric(amount.as_ref().and_then(|a| self.num(a))),
            None => HistoryTurn::Unknown,
        };
        HistoryRevolve {
            sketch: Self::sketch_of(&r.profile),
            axis: r.axis.as_ref().and_then(|a| a.resolved.as_ref()).map(|a| (pt3(a.origin.get()), v3(Vector3::from(a.direction)))),
            turn,
            combine: self.combine(&r.output),
        }
    }

    fn radial(&self, r: &Option<RadialDimension<impl Copy + Into<f64>>>) -> Option<f64> {
        match r.as_ref()? {
            RadialDimension::Radius(d) => self.num(d),
            RadialDimension::Diameter(d) => self.num(d).map(|d| d / 2.0),
        }
    }

    fn shape(&self, s: &PrimitiveShape) -> HistoryShape {
        let n = |d: &Option<Dimension<_>>| d.as_ref().and_then(|d| self.num(d));
        let a = |d: &Option<Dimension<cadmpeg_ir::scalar::Angle>>| d.as_ref().and_then(|d| self.num(d));
        let lats = |l: &Option<[Option<Dimension<cadmpeg_ir::scalar::Angle>>; 2]>| l.as_ref().map_or([None, None], |[x, y]| [a(x), a(y)]);
        let shape = match s {
            PrimitiveShape::Box { size: [l, w, h] } => {
                n(l).zip(n(w)).zip(n(h)).map(|((length, width), height)| HistoryShape::Box { length, width, height })
            }
            PrimitiveShape::Cylinder { radius, height, angle } => {
                self.radial(radius).zip(n(height)).map(|(radius, height)| HistoryShape::Cylinder { radius, height, angle: a(angle) })
            }
            PrimitiveShape::Cone { radii: [r1, r2], height, angle } => self
                .radial(r1)
                .zip(self.radial(r2))
                .zip(n(height))
                .map(|((radius1, radius2), height)| HistoryShape::Cone { radius1, radius2, height, angle: a(angle) }),
            PrimitiveShape::Sphere { radius, latitudes, longitude } => {
                self.radial(radius).map(|radius| HistoryShape::Sphere { radius, latitudes: lats(latitudes), longitude: a(longitude) })
            }
            PrimitiveShape::Torus { radii: [r1, r2], latitudes, longitude } => self
                .radial(r1)
                .zip(self.radial(r2))
                .map(|(major, minor)| HistoryShape::Torus { major, minor, latitudes: lats(latitudes), longitude: a(longitude) }),
            _ => return HistoryShape::Other("primitive"),
        };
        shape.unwrap_or(HistoryShape::Other("primitive without its sizes"))
    }

    /// The edges `sel` picks, and whether some could not be read.
    fn edges<O: cadmpeg_ir::design::selection::MemberOrder>(&self, sel: &Selection<O>) -> (Vec<HistoryEdge>, bool) {
        let Picks::Named(picks) = &sel.picks else { return (Vec::new(), true) };
        let mut out = Vec::new();
        for pick in picks.as_slice() {
            let within = match &pick.target {
                PickTarget::Native { within: Some(cadmpeg_ir::design::selection::NativeOwner::Feature(f)) } => Some(object_name(f.as_str())),
                PickTarget::Native { within: Some(cadmpeg_ir::design::selection::NativeOwner::Container(c)) } => Some(object_name(c.as_str())),
                _ => None,
            };
            let name = pick.native.as_ref().and_then(|n| match &n.value {
                cadmpeg_ir::design::names::NativeNameValue::Text(t) => Some(t.as_str().to_string()),
                _ => None,
            });
            let point = pick.resolved.iter().flatten().find_map(|e| match e {
                cadmpeg_ir::design::refs::EntityRef::Edge(id) => crate::freecad_history::edge_point_of(self.ir, id.as_str()),
                _ => None,
            });
            out.push(HistoryEdge { within, name, point });
        }
        (out, false)
    }

    fn fillet_set(&self, s: &FilletSet) -> HistoryEdgeSet {
        let empty = HistoryEdgeSet { edges: Vec::new(), unread: true, size: None, size2: None, angle: None, flip: false, other: None };
        match s {
            FilletSet::Edges { edges, section, .. } => {
                let (edges, unread) = self.edges(edges);
                let (size, other) = match &section.size {
                    Some(FilletSize::Radius(d)) if section.profile.is_none() => (self.num(d), None),
                    _ => (None, Some("fillet that is not a constant radius")),
                };
                HistoryEdgeSet { edges, unread, size, other, ..empty }
            }
            _ => HistoryEdgeSet { other: Some("face fillet"), ..empty },
        }
    }

    fn pattern(&self, p: &Pattern) -> HistoryPattern {
        let seeds = match &p.seeds {
            PatternSeeds::Features { features, .. } => match &features.picks {
                Picks::Named(picks) => picks
                    .as_slice()
                    .iter()
                    .map(|pick| match &pick.target {
                        PickTarget::FeatureResult(f) => Some(f.as_str().to_string()),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>(),
                _ => None,
            },
            _ => None,
        };
        let layout = match &p.layout {
            PatternLayout::Mirror(m) => match m.plane.resolved.as_ref() {
                Some(plane) => HistoryLayout::Mirror { origin: pt3(plane.origin.get()), normal: v3(Vector3::from(plane.normal)) },
                None => HistoryLayout::Other("mirror without its plane"),
            },
            PatternLayout::Linear(l) if l.second.is_none() => {
                let (count, spacing) = match &l.first.run.spacing {
                    Spacing::Span { count, span } => {
                        let count = self.count(count);
                        let span = span.as_ref().and_then(|d| self.num(d));
                        // FreeCAD's Length runs from the first copy to the last.
                        (count, span.zip(count).filter(|(_, n)| *n > 1).map(|(s, n)| s / (n - 1) as f64))
                    }
                    Spacing::Pitch { count, pitch } => (self.count(count), pitch.as_ref().and_then(|d| self.num(d))),
                    _ => (None, None),
                };
                HistoryLayout::Linear { direction: l.first.direction.resolved.map(|d| v3(Vector3::from(d))), count, spacing }
            }
            PatternLayout::Circular(c) if c.radial.is_none() => {
                let (count, angle) = match &c.angular.spacing {
                    Spacing::Span { count, span } => (self.count(count), span.as_ref().and_then(|d| self.num(d))),
                    _ => (None, None),
                };
                let axis = c.axis.resolved.as_ref().map(|a| (pt3(a.origin.get()), v3(Vector3::from(a.direction))));
                HistoryLayout::Circular { axis, count, angle }
            }
            PatternLayout::Linear(_) => HistoryLayout::Other("two-direction"),
            PatternLayout::Composite(_) => HistoryLayout::Other("multi-transform"),
            _ => HistoryLayout::Other("unknown"),
        };
        HistoryPattern { seeds, layout }
    }

    fn sketches(&self) -> HashMap<String, HistorySketch> {
        let design = &self.ir.design;
        let mut out: HashMap<String, HistorySketch> = HashMap::new();
        for s in &design.sketches {
            let frame = match &s.plane {
                SketchPlane::Placed(c) => {
                    c.resolved.as_ref().map(|f| (pt3(f.origin.get()), v3(Vector3::from(f.x_axis)), v3(Vector3::from(f.z_axis))))
                }
                SketchPlane::Block => None,
            };
            out.insert(s.id.as_str().to_string(), HistorySketch { frame, entities: Vec::new(), constraints: Vec::new() });
        }
        for e in &design.sketch_entities {
            if let Some(s) = out.get_mut(e.sketch.as_str()) {
                s.entities.push(entity(e));
            }
        }
        for c in &design.sketch_constraints {
            if c.active.as_ref().is_some_and(|a| !self.flag(a)) {
                continue;
            }
            if let Some(s) = out.get_mut(c.sketch.as_str()) {
                s.constraints.push(self.constraint(c));
            }
        }
        out
    }

    /// A constraint's value, noting whether its parameter is a reference (driven) one.
    fn value<T: Copy + Into<f64>>(&self, d: &Dimension<T>, driven: &mut bool) -> Option<f64> {
        if let Dimension::Parameter(p) | Dimension::Negated(p) = d {
            *driven |= self.driven(p);
        }
        self.num(d)
    }

    fn constraint(&self, c: &SketchConstraint<Planar>) -> SketchConstraintItem {
        let op = |o: &Operand<Planar>| match o {
            Operand::Entity(e) => SketchOperand::Entity(e.as_str().to_string()),
            Operand::Frame(PrincipalEntity::Origin) => SketchOperand::Origin,
            Operand::Frame(PrincipalEntity::XAxis) => SketchOperand::HorizontalAxis,
            Operand::Frame(PrincipalEntity::YAxis) => SketchOperand::VerticalAxis,
            _ => SketchOperand::Other,
        };
        let mut driven = false;
        let rule = match &c.relation {
            SketchRelation::Coincident { a, b } => SketchRule::Coincident(op(a), op(b)),
            SketchRelation::Horizontal { a, b } => SketchRule::Horizontal(op(a), b.as_ref().map(op)),
            SketchRelation::Vertical { a, b } => SketchRule::Vertical(op(a), b.as_ref().map(op)),
            SketchRelation::Parallel { a, b } => SketchRule::Parallel(op(a), op(b)),
            SketchRelation::Perpendicular { a, b } => SketchRule::Perpendicular(op(a), op(b)),
            SketchRelation::Tangent { a, b, .. } => SketchRule::Tangent(op(a), op(b)),
            SketchRelation::Collinear { a, b } => SketchRule::Collinear(op(a), op(b)),
            SketchRelation::Concentric { a, b } => SketchRule::Concentric(op(a), op(b)),
            SketchRelation::Equal { members } => SketchRule::Equal(members.iter().map(op).collect()),
            SketchRelation::Midpoint { point, of } => SketchRule::Midpoint { point: point.as_str().to_string(), of: op(of) },
            SketchRelation::Symmetric { a, b, about } => SketchRule::Symmetric { a: op(a), b: op(b), about: op(about) },
            SketchRelation::Fixed { of } => SketchRule::Fixed(op(of)),
            SketchRelation::Distance { a, b, along, doubled, value: v } if doubled.is_none_or(|d| !d) => {
                let along = match along {
                    None | Some(DistanceAxis::Aligned) => Some(None),
                    Some(DistanceAxis::Horizontal) => Some(Some(true)),
                    Some(DistanceAxis::Vertical) => Some(Some(false)),
                    Some(DistanceAxis::Along(_)) => None,
                };
                match along {
                    Some(along) => SketchRule::Distance { a: op(a), b: op(b), along, value: self.value(v, &mut driven) },
                    None => SketchRule::Other("distance along a line"),
                }
            }
            SketchRelation::Angle { between: AngleOperands::Between([a, b]), value: v, .. } => {
                SketchRule::Angle { a: op(a), b: op(b), value: self.value(v, &mut driven) }
            }
            SketchRelation::Radial { of, measure, value: v } => match measure {
                RadialMeasure::Radius => SketchRule::Radius { of: of.as_str().to_string(), value: self.value(v, &mut driven) },
                RadialMeasure::Diameter => SketchRule::Diameter { of: of.as_str().to_string(), value: self.value(v, &mut driven) },
                _ => SketchRule::Other("ellipse radius"),
            },
            SketchRelation::Length { of, value: v } => {
                SketchRule::Length { of: of.iter().map(|e| e.as_str().to_string()).collect(), value: self.value(v, &mut driven) }
            }
            _ => SketchRule::Other("constraint"),
        };
        SketchConstraintItem { rule, driven }
    }
}

fn entity(e: &SketchEntity<Planar>) -> SketchItem {
    let curve = match &e.definition {
        EntityDefinition::Free(c) => Some(c),
        EntityDefinition::Defined { form, solved } => match &**form {
            cadmpeg_ir::design::ops::sketch::EntityForm::Derived(_) => None,
            _ => solved.as_ref(),
        },
    };
    let derived =
        matches!(&e.definition, EntityDefinition::Defined { form, .. } if matches!(&**form, cadmpeg_ir::design::ops::sketch::EntityForm::Derived(_)));
    let role = e.roles.iter().find_map(|r| {
        let role = match r.role {
            DefiningRole::Start => PointRole::Start,
            DefiningRole::End => PointRole::End,
            DefiningRole::Center => PointRole::Center,
            _ => return None,
        };
        Some((r.of.as_str().to_string(), role))
    });
    let geometry = match curve {
        _ if derived => SketchGeometry::Reference,
        None => SketchGeometry::Other("entity without geometry"),
        Some(PlanarCurve::Point(p)) => SketchGeometry::Point { at: p2((*p).into()), of: role },
        Some(PlanarCurve::Line { start, end }) => SketchGeometry::Line { start: p2((*start).into()), end: p2((*end).into()) },
        Some(PlanarCurve::Circle { center, radius }) => SketchGeometry::Circle { center: p2((*center).into()), radius: radius.get() },
        Some(PlanarCurve::Arc { center, radius, start, end }) => {
            SketchGeometry::Arc { center: p2((*center).into()), radius: radius.get(), start: start.get(), end: end.get() }
        }
        Some(PlanarCurve::InfiniteLine { .. }) => SketchGeometry::Reference,
        Some(PlanarCurve::Ellipse { .. }) => SketchGeometry::Other("ellipse"),
        Some(PlanarCurve::Parabola { .. } | PlanarCurve::Hyperbola { .. }) => SketchGeometry::Other("conic"),
        Some(PlanarCurve::Nurbs(_)) => SketchGeometry::Other("spline"),
        Some(PlanarCurve::Spatial(_)) => SketchGeometry::Other("spatial curve"),
    };
    SketchItem { id: e.id.as_str().to_string(), construction: e.construction.unwrap_or(false), geometry }
}
