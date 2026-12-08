//! A FreeCAD design's history rebuilt as SolidCraft features: its sketches, the operations that
//! use them (Pad, Pocket, Revolution, Groove, Fillet, Chamfer) and the bodies they build.
//!
//! cadmpeg decodes the file at full depth into its neutral model, and `crates/cadmpeg` reads its
//! design layer into SolidCraft's typed history ([`Arenas`]); this module writes a small
//! [`Document`] with one feature per FreeCAD feature, in history order. Sketch
//! geometry is FreeCAD's stored solved geometry; a constraint is carried over only when the
//! sketch still solves to that same geometry with it.
//!
//! What cannot be rebuilt (another operation, an up-to-face extent, a sketch curve kind we do not
//! draw) is an error naming it: the caller then imports the file's solids as before. The caller
//! also compares the rebuilt bodies with the file's own solids ([`check_against`]).

use std::collections::HashMap;

use cad_values::{Plane, Vec2, Vec3};
use solidcraft_doc::sketch::{ConstraintKind, CurveKind, Sketch};
use solidcraft_doc::{
    AxisRef, Dir, Direction, Document, Expr, Extent, ExtrudeConvention, FeatureKind, Operation, PlaneRef, Position, ProfileSel, RevolveConvention,
    SketchId,
};
use solidcraft_geom::prelude::*;

/// Features read at most (a design with more is imported as solids).
const MAX_FEATURES: usize = 2000;
/// Sketch entities and constraints read at most per sketch.
const MAX_SKETCH_ITEMS: usize = 2000;
/// Two sketch points closer than this (mm) are one point.
const SAME_POINT: f64 = 1e-7;
/// A solve may move a point this far (mm) and still keep FreeCAD's geometry.
const KEPT: f64 = 1e-6;

/// A FreeCAD design rebuilt as features.
pub struct NativeDesign {
    /// The features, in history order, in the document's root component; the bodies are named
    /// after FreeCAD's bodies.
    pub doc: Document,
    /// What came over only in part (constraints that were left out, for one).
    pub warnings: Vec<String>,
}

pub(super) use solidcraft_cadmpeg::DesignHistory as Arenas;
use solidcraft_cadmpeg::{
    Combine, HistoryEdge, HistoryEdgeSet, HistoryExtrude, HistoryLayout, HistoryLimit, HistoryOperation, HistoryPattern, HistoryPrimitive,
    HistoryRevolve, HistoryShape, HistorySketch, HistorySpan, HistoryTurn, PointRole, SketchGeometry, SketchOperand, SketchRule,
};

/// Where a fillet or chamfer edge is: a point on it, in model coordinates.
type EdgePoint<'a> = dyn Fn(&HistoryEdge) -> Option<Vec3> + 'a;

/// A row-major 4 × 4 placement matrix.
pub(super) type Mat4 = [[f64; 4]; 4];

fn apply(m: &Mat4, p: Vec3) -> Vec3 {
    let row = |r: &[f64; 4]| r[0] * p.x + r[1] * p.y + r[2] * p.z + r[3];
    Vec3::new(row(&m[0]), row(&m[1]), row(&m[2]))
}

fn rotate(m: &Mat4, d: Vec3) -> Vec3 {
    let row = |r: &[f64; 4]| r[0] * d.x + r[1] * d.y + r[2] * d.z;
    Vec3::new(row(&m[0]), row(&m[1]), row(&m[2]))
}

fn mm(v: f64) -> Expr {
    Expr::from(format!("{} mm", round(v)).as_str())
}

fn deg(radians: f64) -> Expr {
    Expr::from(format!("{} deg", round(radians.to_degrees())).as_str())
}

/// `v` without the last bits of binary noise (`9.999999999999998` → `10`).
fn round(v: f64) -> f64 {
    let r = (v * 1e9).round() / 1e9;
    if r == 0.0 { 0.0 } else { r }
}

/// The design's history rebuilt as features.
pub(super) fn rebuild(arenas: &Arenas) -> Result<NativeDesign, String> {
    if arenas.features.len() > MAX_FEATURES {
        return Err(format!("{} features (at most {MAX_FEATURES} are rebuilt)", arenas.features.len()));
    }
    let mut b = Builder::new();
    // A point on a model edge, placed: the edge's shape by its object's placement, and that
    // object by its body's.
    let body_of: HashMap<&str, &str> = arenas.features.iter().filter_map(|f| Some((f.object.as_str(), f.body_object.as_deref()?))).collect();
    let placed_edge = |edge: &HistoryEdge| -> Option<Vec3> {
        let mut p = edge.point?;
        let object = edge.within.as_deref()?;
        if let Some(m) = arenas.placements.get(object) {
            p = apply(m, p);
        }
        Some(body_of.get(object).and_then(|b| arenas.placements.get(*b)).map_or(p, |m| apply(m, p)))
    };
    for feature in &arenas.features {
        let name = feature.name.as_str();
        let suppressed = feature.suppressed;
        let body = feature.body.as_deref();
        b.frame = feature.body_object.as_deref().and_then(|o| arenas.placements.get(o)).copied().unwrap_or(IDENTITY);
        let made = match &feature.operation {
            // Construction geometry and stored shapes (binders: copies of other geometry for
            // sketches to refer to) make no solid.
            HistoryOperation::Datum | HistoryOperation::Stored => None,
            HistoryOperation::Sketch(sid) => Some(b.sketch(arenas, sid, name)?),
            _ if suppressed => {
                b.warnings.push(format!("{name}: suppressed in FreeCAD, left out"));
                None
            }
            HistoryOperation::Extrude(e) => Some(b.extrude(e, name, body)?),
            HistoryOperation::Revolve(r) => Some(b.revolve(r, name, body)?),
            HistoryOperation::Primitive(p) => {
                let placement = arenas.placements.get(&feature.object).copied().unwrap_or(IDENTITY);
                Some(b.primitive(p, name, body, &placement)?)
            }
            HistoryOperation::Fillet(sets) => Some(b.edge_treatment(sets, true, name, body, &placed_edge)?),
            HistoryOperation::Chamfer(sets) => Some(b.edge_treatment(sets, false, name, body, &placed_edge)?),
            HistoryOperation::Pattern(p) => Some(b.pattern(p, name, body, arenas.pattern_axes.get(&feature.object))?),
            HistoryOperation::Other(what) => return Err(format!("{name}: a FreeCAD {what} is not rebuilt yet")),
        };
        if let Some(fid) = made {
            b.made.insert(feature.id.clone(), fid);
        }
        if let (Some(fid), true) = (made, suppressed)
            && let Some(f) = b.doc.feature_mut(fid)
        {
            f.suppressed = true;
        }
    }
    if b.bodies.is_empty() {
        return Err("no solid is built by its history".into());
    }
    Ok(NativeDesign { doc: b.doc, warnings: b.warnings })
}

/// The design's sketches alone, for a file whose history is not rebuilt: each comes in as
/// [`rebuild`] makes it (on its placed plane, with the constraints that keep its geometry), so
/// the file's solids can come in with its sketches beside them. A sketch that cannot be made is
/// left out with a warning saying why. An error when no sketch can be made.
pub(super) fn sketches(arenas: &Arenas) -> Result<NativeDesign, String> {
    if arenas.features.len() > MAX_FEATURES {
        return Err(format!("{} features (at most {MAX_FEATURES} are read)", arenas.features.len()));
    }
    let mut b = Builder::new();
    let mut made = 0;
    for feature in &arenas.features {
        let HistoryOperation::Sketch(sid) = &feature.operation else { continue };
        b.frame = feature.body_object.as_deref().and_then(|o| arenas.placements.get(o)).copied().unwrap_or(IDENTITY);
        match b.sketch(arenas, sid, &feature.name) {
            Ok(_) => made += 1,
            Err(e) => b.warnings.push(format!("{e}; the sketch was left out")),
        }
    }
    if made == 0 {
        return Err("no sketch could be read".into());
    }
    Ok(NativeDesign { doc: b.doc, warnings: b.warnings })
}

struct Builder {
    doc: Document,
    warnings: Vec<String>,
    /// cadmpeg sketch id → (our sketch feature, its plane).
    sketches: HashMap<String, (u64, Plane)>,
    /// FreeCAD body name → whether a feature has made it yet.
    bodies: HashMap<String, ()>,
    /// The placement of the body the current feature is in.
    frame: Mat4,
    /// cadmpeg feature id → our feature made for it (the last, when it made several).
    made: HashMap<String, u64>,
}

const IDENTITY: Mat4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// The parts of a sketch entity a constraint can name.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
enum Role {
    Start,
    End,
    Center,
    Point,
}

impl Builder {
    fn new() -> Builder {
        Builder {
            doc: Document::new("FreeCAD"),
            warnings: Vec::new(),
            sketches: HashMap::new(),
            bodies: HashMap::new(),
            frame: IDENTITY,
            made: HashMap::new(),
        }
    }

    fn add(&mut self, kind: FeatureKind, name: &str) -> Result<u64, String> {
        // Two sketches (or planes) may not share a name; FreeCAD labels can repeat, so number it.
        let free =
            if self.doc.name_clash(&kind, name) { solidcraft_doc::copy_name(name, |n| self.doc.name_clash(&kind, n)) } else { name.to_string() };
        self.doc.add_feature(kind, Some(&free)).map_err(|e| format!("{name}: {e}"))
    }

    /// The operation and target of a solid feature in FreeCAD body `body`.
    fn operation(
        &mut self,
        op: Combine,
        name: &str,
        body: Option<&str>,
    ) -> Result<(Operation, Vec<solidcraft_doc::BodyName>, Option<String>), String> {
        let word = |op: Combine| match op {
            Combine::New => "new body",
            Combine::Join => "join",
            Combine::Cut => "cut",
            Combine::Intersect => "intersect",
        };
        let Some(body) = body else {
            // A Part workbench solid: a body of its own.
            return match op {
                Combine::New => Ok((Operation::NewBody, Vec::new(), Some(name.to_string()))),
                other => Err(format!("{name}: a {} outside a body is not rebuilt yet", word(other))),
            };
        };
        if self.bodies.contains_key(body) {
            let operation = match op {
                Combine::Join | Combine::New => Operation::Join,
                Combine::Cut => Operation::Cut,
                Combine::Intersect => Operation::Intersect,
            };
            Ok((operation, vec![body.into()], None))
        } else {
            match op {
                // A body's first solid feature makes the body.
                Combine::Join | Combine::New => {
                    self.bodies.insert(body.to_string(), ());
                    Ok((Operation::NewBody, Vec::new(), Some(body.to_string())))
                }
                other => Err(format!("{name}: a {} with nothing to act on", word(other))),
            }
        }
    }

    fn named(&mut self, id: u64, body: Option<String>) {
        if let (Some(body), Some(f)) = (body, self.doc.feature_mut(id)) {
            self.bodies.insert(body.clone(), ());
            f.body_names = vec![body];
        }
    }

    fn profile(&self, sketch: Option<&str>, name: &str) -> Result<(u64, Plane), String> {
        match sketch {
            Some(id) => self.sketches.get(id).copied().ok_or_else(|| format!("{name}: its sketch was not rebuilt")),
            None => Err(format!("{name}: a profile that is not a sketch is not rebuilt yet")),
        }
    }

    /// A Pad or Pocket. cadmpeg states the way the material goes (a Pocket's sketch normal
    /// already turned).
    fn extrude(&mut self, d: &HistoryExtrude, name: &str, body: Option<&str>) -> Result<u64, String> {
        let (sketch, plane) = self.profile(d.sketch.as_deref(), name)?;
        if d.off_plane {
            return Err(format!("{name}: an extrusion that starts off its sketch plane is not rebuilt yet"));
        }
        if d.not_solid {
            return Err(format!("{name}: a surface extrusion is not rebuilt yet"));
        }
        if d.drafted {
            return Err(format!("{name}: a tapered extrusion is not rebuilt yet"));
        }
        let along = match d.along {
            Some(v) => rotate(&self.frame, v),
            None if d.reversed => -plane.normal(),
            None => plane.normal(),
        };
        let n = plane.normal();
        let cos = along.dot(n) / along.len().max(f64::MIN_POSITIVE);
        if cos.abs() < 1.0 - 1e-9 {
            return Err(format!("{name}: an extrusion along a slanted direction is not rebuilt yet"));
        }
        let side = |l: &HistoryLimit| -> Result<(Option<f64>, bool), String> {
            match l {
                HistoryLimit::Length(v) => Ok((Some(*v), false)),
                HistoryLimit::ThroughAll => Ok((None, true)),
                HistoryLimit::Other(what) => Err(format!("{name}: an extrusion {what} is not rebuilt yet")),
            }
        };
        let positive = if cos > 0.0 { Direction::Positive } else { Direction::Negative };
        let two_sided = matches!(d.span, HistorySpan::TwoSided { .. });
        let (direction, (first, through), second, convention) = match &d.span {
            HistorySpan::OneSided(l) => (positive, side(l)?, None, ExtrudeConvention::LegacyPerSide),
            HistorySpan::Symmetric(l) => (Direction::Symmetric, side(l)?, None, ExtrudeConvention::TotalDistance),
            HistorySpan::TwoSided { first, second } => {
                let (second, through2) = side(second)?;
                let first = side(first)?;
                if through2 != first.1 {
                    return Err(format!("{name}: a two-sided extrusion through all on one side only is not rebuilt yet"));
                }
                (positive, first, if through2 { None } else { second }, ExtrudeConvention::LegacyPerSide)
            }
            HistorySpan::Unknown => return Err(format!("{name}: no extent")),
        };
        // Through all both ways is a symmetric through all here.
        let direction = if through && two_sided { Direction::Symmetric } else { direction };
        let (operation, targets, made) = self.operation(d.combine, name, body)?;
        let profiles = self.even_odd(sketch);
        let kind = FeatureKind::Extrude {
            sketch: SketchId(sketch),
            profiles,
            extent: Extent {
                distance: mm(first.unwrap_or(10.0)),
                convention,
                direction,
                distance2: second.map(mm),
                start_offset: None,
                symmetric_offset: false,
                through_all: through,
                taper: None,
                taper2: None,
                to: None,
                to_offset: None,
                from: None,
                // The PR was written before these: no second side follows the first (the
                // FreeCAD two-sided extent is one side each way), no taper, no join apart.
                second_follows_first: false,
                through_all_to_corner: through,
                through_all_by_direction: false,
                corner: None,
                to_body_apart: false,
                through_all2: false,
                to2: None,
                to_offset2: None,
                from_level: false,
                pick_clamped: false,
                from_curved_level: false,
                picked_placements: Vec::new(),
                one_sided_direction: None,
                to_ref: None,
                from_ref: None,
                extend_to_face: false,
                to_snapped_face: false,
            },
            operation,
            targets,
            thin: None,
        };
        let id = self.add(kind, name)?;
        self.named(id, made);
        Ok(id)
    }

    /// A box, cylinder, cone, sphere or torus at its object's `placement` (in its body).
    fn primitive(&mut self, d: &HistoryPrimitive, name: &str, body: Option<&str>, placement: &Mat4) -> Result<u64, String> {
        use std::f64::consts::{FRAC_PI_2, PI, TAU};
        let at = apply(&self.frame, apply(placement, Vec3::ZERO));
        let x = rotate(&self.frame, rotate(placement, Vec3::X));
        let y = rotate(&self.frame, rotate(placement, Vec3::Y));
        let z = rotate(&self.frame, rotate(placement, Vec3::Z));
        let upright = near(x, Vec3::X) && near(y, Vec3::Y);
        let whole = |a: Option<f64>, full: f64| a.is_none_or(|a| (a - full).abs() < 1e-9);
        let lats = |l: &[Option<f64>; 2], lo: f64, hi: f64| whole(l[0], lo) && whole(l[1], hi);
        let kind_name = match &d.shape {
            HistoryShape::Box { .. } => "box",
            HistoryShape::Cylinder { .. } => "cylinder",
            HistoryShape::Cone { .. } => "cone",
            HistoryShape::Sphere { .. } => "sphere",
            HistoryShape::Torus { .. } => "torus",
            HistoryShape::Other(what) => what,
        };
        let partial = || Err(format!("{name}: a partial or turned {kind_name} is not rebuilt yet"));
        let (op, targets, made) = self.operation(d.combine, name, body)?;
        if !targets.is_empty() && self.bodies.len() > 1 {
            return Err(format!("{name}: a primitive combined with one of several bodies is not rebuilt yet"));
        }
        let corner = solidcraft_doc::point_expr(at);
        let kind = match &d.shape {
            HistoryShape::Box { length, width, height } if upright => FeatureKind::Box {
                corner,
                length: mm(*length),
                width: mm(*width),
                height: mm(*height),
                operation: op,
                // FreeCAD places a Part box by its lowest corner, as `corner` is.
                centred: false,
                turn: None,
            },
            HistoryShape::Cylinder { radius, height, angle } if whole(*angle, TAU) => FeatureKind::Cylinder {
                base: corner,
                axis: solidcraft_doc::dir_expr(z),
                radius: mm(*radius),
                height: mm(*height),
                operation: op,
                references: Vec::new(),
            },
            HistoryShape::Cone { radius1, radius2, height, angle } if whole(*angle, TAU) => FeatureKind::Cone {
                base: corner,
                axis: solidcraft_doc::dir_expr(z),
                radius: mm(*radius1),
                top_radius: mm(*radius2),
                height: mm(*height),
                operation: op,
                references: Vec::new(),
            },
            HistoryShape::Sphere { radius, latitudes, longitude } if lats(latitudes, -FRAC_PI_2, FRAC_PI_2) && whole(*longitude, TAU) => {
                FeatureKind::Sphere { center: corner, radius: mm(*radius), operation: op }
            }
            HistoryShape::Torus { major, minor, latitudes, longitude } if near(z, Vec3::Z) && lats(latitudes, -PI, PI) && whole(*longitude, TAU) => {
                FeatureKind::Torus { center: corner, major: mm(*major), minor: mm(*minor), operation: op }
            }
            HistoryShape::Other(what) => return Err(format!("{name}: a {what} is not rebuilt yet")),
            _ => return partial(),
        };
        let id = self.add(kind, name)?;
        self.named(id, made);
        Ok(id)
    }

    /// The regions FreeCAD makes faces of: a loop inside another is a hole, one inside that
    /// a region again (even-odd). All the sketch's profiles when none is nested in another.
    fn even_odd(&self, sketch: u64) -> ProfileSel {
        let Ok(sk) = self.doc.sketch(sketch) else { return ProfileSel::All };
        let profiles = solidcraft_doc::sketch::find_profiles(sk);
        let outer_area = |p: &solidcraft_doc::sketch::Profile| p.region.outer.signed_area().abs();
        let keep: Vec<&solidcraft_doc::sketch::Profile> = profiles
            .iter()
            .filter(|p| {
                let Some(on) = p.region.outer.polyline(1e-3).first().copied() else { return true };
                let depth = profiles.iter().filter(|q| outer_area(q) > outer_area(p) && q.region.outer.contains(on)).count();
                depth % 2 == 0
            })
            .collect();
        if keep.len() == profiles.len() {
            return ProfileSel::All;
        }
        let whole = keep
            .iter()
            .map(|p| p.whole_curve_boundaries().map(|(outer, holes)| solidcraft_doc::WholeProfileBoundary { outer, holes }))
            .collect::<Option<Vec<_>>>();
        match whole {
            Some(profiles) if !profiles.is_empty() => ProfileSel::WholeBoundaries { profiles },
            _ => ProfileSel::All,
        }
    }

    /// A Mirrored, LinearPattern or PolarPattern of features: their copies, replayed.
    /// `axis`: the origin axis the pattern names, when it names one (see [`Arenas::pattern_axes`]).
    fn pattern(&mut self, d: &HistoryPattern, name: &str, body: Option<&str>, axis: Option<&(Vec3, Vec3)>) -> Result<u64, String> {
        if body.is_none_or(|b| !self.bodies.contains_key(b)) {
            return Err(format!("{name}: a pattern outside a body is not rebuilt yet"));
        }
        let mut features = Vec::new();
        for seed in d.seeds.iter().flatten() {
            let made = self.made.get(seed);
            features.push(solidcraft_doc::FeatureId(*made.ok_or_else(|| format!("{name}: it copies something that was not rebuilt"))?));
        }
        if d.seeds.is_none() {
            return Err(format!("{name}: it copies something that was not rebuilt"));
        }
        if features.is_empty() {
            return Err(format!("{name}: nothing to copy"));
        }
        let count = |n: Option<u64>| n.filter(|n| (1..=10_000).contains(n)).ok_or_else(|| format!("{name}: no count"));
        let kind = match &d.layout {
            HistoryLayout::Mirror { origin, normal } => {
                let origin = apply(&self.frame, *origin);
                let normal = rotate(&self.frame, *normal);
                let plane = Plane::from_normal(origin, normal).ok_or_else(|| format!("{name}: a degenerate mirror plane"))?;
                FeatureKind::Mirror { features, plane: PlaneRef::Custom { plane }, bodies: Vec::new(), combine: false, placements: Vec::new() }
            }
            HistoryLayout::Linear { direction, count: n, spacing } => {
                let dir = axis.map(|a| a.1).or(*direction);
                let dir = dir.map(|d| rotate(&self.frame, d)).and_then(Vec3::normalized).ok_or_else(|| format!("{name}: no direction"))?;
                FeatureKind::Pattern {
                    body_name_template: None,
                    body_name_start: None,
                    features,
                    pattern: solidcraft_doc::PatternKind::Rectangular {
                        dir1: Dir(dir),
                        count1: Expr::from(count(*n)?.to_string().as_str()),
                        spacing1: mm(spacing.ok_or_else(|| format!("{name}: no spacing"))?),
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
                    join: false,
                }
            }
            HistoryLayout::Circular { axis: stated, count: n, angle } => {
                let (at, along) = match axis.or(stated.as_ref()) {
                    Some((at, along)) => (Some(*at), Some(*along)),
                    None => (None, None),
                };
                let origin = apply(&self.frame, at.ok_or_else(|| format!("{name}: no axis"))?);
                let axis = along.map(|d| rotate(&self.frame, d)).and_then(Vec3::normalized).ok_or_else(|| format!("{name}: no axis"))?;
                FeatureKind::Pattern {
                    body_name_template: None,
                    body_name_start: None,
                    features,
                    pattern: solidcraft_doc::PatternKind::Circular {
                        origin: solidcraft_doc::point_expr(origin),
                        axis: Dir(axis),
                        count: Expr::from(count(*n)?.to_string().as_str()),
                        // FreeCAD's angle runs from the first copy to the last, as ours does for
                        // less than a whole turn.
                        angle: deg(angle.ok_or_else(|| format!("{name}: no angle"))?),
                        alignment: Default::default(),
                        reversed: false,
                        axis_ref: None,
                        axis_feature: None,
                        skip: Vec::new(),
                        skip_members: Vec::new(),
                    },
                    bodies: Vec::new(),
                    placements: Vec::new(),
                    components: Vec::new(),
                    occurrences: Vec::new(),
                    join: false,
                }
            }
            HistoryLayout::Other(what) => return Err(format!("{name}: a {what} pattern is not rebuilt yet")),
        };
        self.add(kind, name)
    }

    fn revolve(&mut self, d: &HistoryRevolve, name: &str, body: Option<&str>) -> Result<u64, String> {
        let (sketch, plane) = self.profile(d.sketch.as_deref(), name)?;
        let (at, along) = d.axis.ok_or_else(|| format!("{name}: no axis"))?;
        let origin = apply(&self.frame, at);
        let dir = Some(along).map(|d| rotate(&self.frame, d)).and_then(Vec3::normalized).ok_or_else(|| format!("{name}: no axis"))?;
        let angle = |a: Option<f64>| a.ok_or_else(|| format!("{name}: a revolution that is not by an angle is not rebuilt yet"));
        let (first, second, symmetric) = match d.turn {
            HistoryTurn::OneSided(a) => (angle(a)?, None, false),
            HistoryTurn::Symmetric(a) => (angle(a)?, None, true),
            HistoryTurn::TwoSided(a, b) => (angle(a)?, Some(angle(b)?), false),
            HistoryTurn::Unknown => return Err(format!("{name}: no extent")),
        };
        // FreeCAD turns the profile right-handed about the axis; ours turns it along the sketch
        // normal for a positive angle, so the angles change sign when the two disagree.
        let centre = self.doc.sketch(sketch).map(|sk| plane.to_world(drawn_centre(sk))).map_err(|e| format!("{name}: {e}"))?;
        let radial = centre - origin - dir * (centre - origin).dot(dir);
        let sign = if dir.cross(radial).dot(plane.normal()) < 0.0 { -1.0 } else { 1.0 };
        let (first, second) = (first * sign, second.map(|a| a * sign));
        let (operation, targets, made) = self.operation(d.combine, name, body)?;
        let profiles = self.even_odd(sketch);
        let kind = FeatureKind::Revolve {
            sketch: SketchId(sketch),
            profiles,
            axis: AxisRef::Line { origin: solidcraft_doc::point_expr(origin), dir: Dir(dir) },
            angle: deg(first),
            operation,
            targets,
            angle2: second.map(deg),
            symmetric,
            convention: RevolveConvention::SketchNormal,
            join_profile_arcs: false,
            join_profile_curves: false,
            to: None,
        };
        let id = self.add(kind, name)?;
        self.named(id, made);
        Ok(id)
    }

    /// A fillet or chamfer: one feature per set of edges.
    fn edge_treatment(
        &mut self,
        sets: &[HistoryEdgeSet],
        fillet: bool,
        name: &str,
        body: Option<&str>,
        edge_point: &EdgePoint<'_>,
    ) -> Result<u64, String> {
        let body = body.filter(|b| self.bodies.contains_key(*b)).ok_or_else(|| format!("{name}: no body to act on"))?;
        if sets.is_empty() {
            return Err(format!("{name}: no edges"));
        }
        let mut last = None;
        for (i, g) in sets.iter().enumerate() {
            if let Some(what) = g.other {
                return Err(format!("{name}: a {what} is not rebuilt yet"));
            }
            if g.unread {
                return Err(format!("{name}: its edges could not be found in the shape it rounds"));
            }
            let mut edges = Vec::new();
            for e in &g.edges {
                let at = edge_point(e)
                    .ok_or_else(|| format!("{name}: an edge it rounds ({}) could not be placed", e.name.as_deref().unwrap_or("unnamed")))?;
                edges.push(Position(at));
            }
            if edges.is_empty() {
                return Err(format!("{name}: no edges"));
            }
            let kind = if fillet {
                FeatureKind::Fillet {
                    faces: Vec::new(),
                    edge_radii: Vec::new(),
                    edges,
                    radius: mm(g.size.ok_or_else(|| format!("{name}: no radius"))?),
                    body: Some(body.into()),
                    style: Default::default(),
                    fit: Default::default(),
                    corner: Default::default(),
                    setbacks: Vec::new(),
                    turn: Default::default(),
                    // As the commands pick an edge: round its whole tangent chain.
                    tangent_chain: true,
                }
            } else {
                let distance = mm(g.size.ok_or_else(|| format!("{name}: no size"))?);
                let (distance2, angle) = (g.size2.map(mm), g.angle.map(deg));
                FeatureKind::Chamfer { edges, distance, distance2, angle, flip: g.flip, body: Some(body.into()), tangent_chain: true }
            };
            let label = if sets.len() > 1 { format!("{name} {}", i + 1) } else { name.to_string() };
            last = Some(self.add(kind, &label)?);
        }
        last.ok_or_else(|| format!("{name}: no edges"))
    }

    fn sketch(&mut self, arenas: &Arenas, sid: &str, name: &str) -> Result<u64, String> {
        let rec = arenas.sketches.get(sid).ok_or_else(|| format!("{name}: no sketch"))?;
        let (origin, u, normal) = rec.frame.ok_or_else(|| format!("{name}: its placement could not be read"))?;
        let (origin, u, normal) = (apply(&self.frame, origin), rotate(&self.frame, u), rotate(&self.frame, normal));
        let plane = Plane::new(origin, u, normal.cross(u)).ok_or_else(|| format!("{name}: a degenerate placement"))?;
        let plane_ref = if near_plane(&plane, &Plane::XY) { PlaneRef::Origin { name: "XY".into() } } else { PlaneRef::Custom { plane } };

        let (sketch, kept, total) = build_sketch(rec, &mut self.doc).map_err(|e| format!("{name}: {e}"))?;
        if kept < total {
            self.warnings.push(format!("{name}: {kept} of its {total} constraints came over"));
        }
        let id = self.add(FeatureKind::Sketch { plane: plane_ref, sketch }, name)?;
        self.sketches.insert(sid.to_string(), (id, plane));
        Ok(id)
    }
}

/// The middle of a sketch's drawn (not construction) curves' points.
fn drawn_centre(sk: &Sketch) -> Vec2 {
    let mut sum = Vec2::new(0.0, 0.0);
    let mut n = 0.0;
    for c in sk.curves.iter().filter(|c| !c.construction) {
        for p in c.kind.point_ids() {
            if let Some(p) = sk.points.get(p) {
                sum += p.pos;
                n += 1.0;
            }
        }
    }
    if n > 0.0 { sum * (1.0 / n) } else { sum }
}

fn near(a: Vec3, b: Vec3) -> bool {
    (a - b).len() < 1e-9
}

fn near_plane(a: &Plane, b: &Plane) -> bool {
    near(a.origin, b.origin) && near(a.x, b.x) && near(a.y, b.y)
}

/// One locus key: an entity and the part of it.
type Locus = (String, Role);

/// Union-find over locus keys.
struct Merge {
    parent: Vec<usize>,
}

impl Merge {
    fn find(&mut self, mut i: usize) -> usize {
        while let Some(&p) = self.parent.get(i) {
            if p == i {
                break;
            }
            let gp = self.parent.get(p).copied().unwrap_or(p);
            if let Some(slot) = self.parent.get_mut(i) {
                *slot = gp;
            }
            i = p;
        }
        i
    }
    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b
            && let Some(slot) = self.parent.get_mut(a.max(b))
        {
            *slot = a.min(b);
        }
    }
}

/// Joins the curve ends closer than [`SAME_POINT`]. A grid of twice that cell size only picks the
/// pairs to test (`dist` decides); a non-finite or huge coordinate tests every pair. A component's
/// root is its lowest key whatever the order of the unions, so the pairs may come in any order.
fn merge_ends(keys: &[(Locus, Vec2)], merge: &mut Merge) {
    let ends: Vec<(usize, Vec2)> =
        keys.iter().enumerate().filter(|(_, ((_, r), _))| matches!(r, Role::Start | Role::End)).map(|(i, (_, p))| (i, *p)).collect();
    let gridded = ends.iter().all(|(_, p)| p.x.abs() < 1e9 && p.y.abs() < 1e9);
    let cell = |p: Vec2| ((p.x / (2.0 * SAME_POINT)).floor() as i64, (p.y / (2.0 * SAME_POINT)).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut near: Vec<usize> = Vec::new();
    for (n, &(j, b)) in ends.iter().enumerate() {
        near.clear();
        if gridded {
            let (cx, cy) = cell(b);
            for c in (cx - 1..=cx + 1).flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y))) {
                near.extend(grid.get(&c).into_iter().flatten());
            }
            grid.entry((cx, cy)).or_default().push(n);
        } else {
            near.extend(0..n);
        }
        for &m in &near {
            #[cfg(test)]
            PAIRS_TESTED.with(|c| c.set(c.get() + 1));
            if let Some(&(i, a)) = ends.get(m)
                && a.dist(b) < SAME_POINT
            {
                merge.union(i, j);
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Pairs of curve ends tested by [`merge_ends`] on this thread.
    static PAIRS_TESTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[path = "design_merge_ends_tests.rs"]
mod merge_ends_tests;

/// A FreeCAD sketch as ours: its geometry, with the constraints that keep it. Returns the sketch
/// and how many of its constraints were kept out of how many.
fn build_sketch(rec: &HistorySketch, doc: &mut Document) -> Result<(Sketch, usize, usize), String> {
    if rec.entities.len() > MAX_SKETCH_ITEMS || rec.constraints.len() > MAX_SKETCH_ITEMS {
        return Err("a sketch too large to rebuild".into());
    }
    // The sketch origin: a locus of its own, point 0 of ours.
    let origin: Locus = (String::new(), Role::Point);
    let role = |r: PointRole| match r {
        PointRole::Start => Role::Start,
        PointRole::End => Role::End,
        PointRole::Center => Role::Center,
    };

    // Every locus with its position. A point that defines a curve (a line's end, a centre) is
    // that curve's locus; any other point is its own.
    let mut keys: Vec<(Locus, Vec2)> = vec![(origin.clone(), Vec2::new(0.0, 0.0))];
    let mut point_entity: HashMap<&str, Locus> = HashMap::new();
    let mut curves: Vec<(&str, &SketchGeometry, bool)> = Vec::new();
    for e in &rec.entities {
        let id = e.id.as_str();
        match &e.geometry {
            SketchGeometry::Point { at, of: Some((curve, r)) } => {
                point_entity.insert(id, (curve.clone(), role(*r)));
                keys.push(((curve.clone(), role(*r)), *at));
            }
            SketchGeometry::Point { at, of: None } => {
                point_entity.insert(id, (id.to_string(), Role::Point));
                keys.push(((id.to_string(), Role::Point), *at));
            }
            g @ (SketchGeometry::Line { .. } | SketchGeometry::Circle { .. } | SketchGeometry::Arc { .. }) => curves.push((id, g, e.construction)),
            // Geometry projected from outside the sketch and the sketch's own axes: kept out of
            // the profile here.
            SketchGeometry::Reference => {}
            SketchGeometry::Other(what) => return Err(format!("a sketch {what} is not rebuilt yet")),
        }
    }
    // The loci a curve needs that no point entity states, from the curve itself.
    let stated: std::collections::HashSet<Locus> = keys.iter().map(|(k, _)| k.clone()).collect();
    for (id, g, _) in &curves {
        let needs: Vec<(Role, Vec2)> = match g {
            SketchGeometry::Line { start, end } => vec![(Role::Start, *start), (Role::End, *end)],
            SketchGeometry::Circle { center, .. } => vec![(Role::Center, *center)],
            SketchGeometry::Arc { center, radius, start, end } => vec![
                (Role::Center, *center),
                (Role::Start, *center + Vec2::new(start.cos(), start.sin()) * *radius),
                (Role::End, *center + Vec2::new(end.cos(), end.sin()) * *radius),
            ],
            _ => Vec::new(),
        };
        for (r, at) in needs {
            let k = (id.to_string(), r);
            if !stated.contains(&k) {
                keys.push((k, at));
            }
        }
    }
    let index: HashMap<Locus, usize> = keys.iter().enumerate().map(|(i, (k, _))| (k.clone(), i)).collect();
    let locus_of = |o: &SketchOperand| -> Option<Locus> {
        match o {
            SketchOperand::Entity(e) => point_entity.get(e.as_str()).cloned(),
            SketchOperand::Origin => Some(origin.clone()),
            _ => None,
        }
    };
    let mut merge = Merge { parent: (0..keys.len()).collect() };
    // Curve ends at one place are one point (FreeCAD joins tangent ends without a coincidence).
    merge_ends(&keys, &mut merge);
    // Coincidences FreeCAD states between points.
    for c in &rec.constraints {
        let SketchRule::Coincident(a, b) = &c.rule else { continue };
        let (Some(a), Some(b)) = (locus_of(a).and_then(|l| index.get(&l).copied()), locus_of(b).and_then(|l| index.get(&l).copied())) else {
            continue;
        };
        if let (Some((_, pa)), Some((_, pb))) = (keys.get(a), keys.get(b))
            && pa.dist(*pb) < KEPT
        {
            merge.union(a, b);
        }
    }

    // Points: one per merged group; the group holding the origin is the sketch origin.
    let mut sk = Sketch::new();
    let mut point_of: HashMap<usize, usize> = HashMap::new();
    point_of.insert(merge.find(0), 0);
    let mut point = |i: usize, sk: &mut Sketch| -> Result<usize, String> {
        let root = merge.find(i);
        if let Some(p) = point_of.get(&root) {
            return Ok(*p);
        }
        let at = keys.get(root).map(|(_, p)| *p).ok_or("a point out of range")?;
        let p = sk.add_point(at, None).map_err(|e| e.to_string())?;
        point_of.insert(root, p);
        Ok(p)
    };
    let mut pt: HashMap<Locus, usize> = HashMap::new();
    for (i, (k, _)) in keys.iter().enumerate() {
        pt.insert(k.clone(), point(i, &mut sk)?);
    }
    let get = |k: &Locus| pt.get(k).copied().ok_or("a point out of range");
    let mut curve_of: HashMap<String, usize> = HashMap::new();
    for (id, g, construction) in curves {
        let key = |r: Role| (id.to_string(), r);
        let kind = match g {
            SketchGeometry::Line { .. } => CurveKind::Line { a: get(&key(Role::Start))?, b: get(&key(Role::End))? },
            SketchGeometry::Circle { radius, .. } => CurveKind::Circle { c: get(&key(Role::Center))?, r: *radius },
            _ => CurveKind::Arc { c: get(&key(Role::Center))?, a: get(&key(Role::Start))?, b: get(&key(Role::End))? },
        };
        let c = sk.add_curve(kind, None).map_err(|e| e.to_string())?;
        if let Some(curve) = sk.curves.get_mut(c) {
            curve.construction = construction;
        }
        curve_of.insert(id.to_string(), c);
    }

    // Constraints, each kept only when the sketch still solves to FreeCAD's geometry with it.
    let solved = sk.clone();
    let mut dof = solidcraft_doc::sketch::solve(&mut sk.clone()).dof;
    let ctx = Ctx { pt: &pt, point_entity: &point_entity, curve_of: &curve_of, sk: &solved };
    // A coincidence of two points is kept by the merge above, not as a constraint.
    let merged = |r: &SketchRule| matches!(r, SketchRule::Coincident(a, b) if ctx.point(a).is_some() && ctx.point(b).is_some());
    let total = rec.constraints.iter().filter(|c| !merged(&c.rule)).count();
    let mut kept = 0;
    for c in &rec.constraints {
        if merged(&c.rule) || c.driven {
            continue;
        }
        for candidate in ctx.candidates(&c.rule) {
            if let Some(d) = try_add(&mut sk, doc, candidate, dof, &solved)? {
                dof = d;
                kept += 1;
                break;
            }
        }
    }
    Ok((sk, kept, total))
}

/// Add `k` when the sketch still solves, loses a degree of freedom, and keeps every point where
/// FreeCAD put it.
fn try_add(sk: &mut Sketch, doc: &mut Document, k: ConstraintKind, dof: usize, geometry: &Sketch) -> Result<Option<usize>, String> {
    let param = match k.value() {
        Some(v) => {
            let (e, unit) = if k.is_angle() { (format!("{} deg", round(v.to_degrees())), "deg") } else { (format!("{} mm", round(v)), "mm") };
            Some(doc.new_model_param(&e, unit).map_err(|e| e.to_string())?)
        }
        None => None,
    };
    let undo = |doc: &mut Document, param: &Option<String>| {
        if let Some(p) = param {
            let _ = doc.remove_param(p);
        }
    };
    let mut trial = sk.clone();
    if trial.add_constraint(k, param.clone()).is_err() {
        undo(doc, &param);
        return Ok(None);
    }
    let rep = solidcraft_doc::sketch::solve(&mut trial);
    let moved = trial.points.iter().zip(&geometry.points).any(|(a, b)| a.pos.dist(b.pos) > KEPT);
    if rep.ok() && rep.dof < dof && !moved {
        *sk = trial;
        return Ok(Some(rep.dof));
    }
    undo(doc, &param);
    Ok(None)
}

struct Ctx<'a> {
    pt: &'a HashMap<Locus, usize>,
    point_entity: &'a HashMap<&'a str, Locus>,
    curve_of: &'a HashMap<String, usize>,
    sk: &'a Sketch,
}

impl Ctx<'_> {
    fn point(&self, o: &SketchOperand) -> Option<usize> {
        match o {
            SketchOperand::Entity(e) => self.pt.get(self.point_entity.get(e.as_str())?).copied(),
            SketchOperand::Origin => Some(0),
            _ => None,
        }
    }
    fn curve(&self, o: &SketchOperand) -> Option<usize> {
        match o {
            SketchOperand::Entity(e) => self.curve_of.get(e).copied(),
            _ => None,
        }
    }
    fn is_line(&self, c: usize) -> bool {
        self.sk.curves.get(c).is_some_and(|c| matches!(c.kind, CurveKind::Line { .. }))
    }
    fn line_points(&self, c: usize) -> Option<(usize, usize)> {
        match self.sk.curves.get(c)?.kind {
            CurveKind::Line { a, b } => Some((a, b)),
            _ => None,
        }
    }
    /// The line whose two ends `p` and `q` are.
    fn line_between(&self, p: usize, q: usize) -> Option<usize> {
        (0..self.sk.curves.len()).find(|&l| self.line_points(l).is_some_and(|(a, b)| (a, b) == (p, q) || (a, b) == (q, p)))
    }

    /// Our constraints that may say what `rule` says, most likely first.
    fn candidates(&self, rule: &SketchRule) -> Vec<ConstraintKind> {
        use ConstraintKind::*;
        let two = |a: Option<usize>, b: Option<usize>| a.zip(b);
        let curves = |a: &SketchOperand, b: &SketchOperand| two(self.curve(a), self.curve(b));
        let mut out = Vec::new();
        match rule {
            SketchRule::Horizontal(a, None) => out.extend(self.curve(a).map(|l| Horizontal { l })),
            SketchRule::Vertical(a, None) => out.extend(self.curve(a).map(|l| Vertical { l })),
            SketchRule::Horizontal(a, Some(b)) => out.extend(two(self.point(a), self.point(b)).map(|(p, q)| HorizontalPoints { p, q })),
            SketchRule::Vertical(a, Some(b)) => out.extend(two(self.point(a), self.point(b)).map(|(p, q)| VerticalPoints { p, q })),
            SketchRule::Parallel(a, b) => out.extend(curves(a, b).map(|(a, b)| Parallel { a, b })),
            SketchRule::Perpendicular(a, b) => out.extend(curves(a, b).map(|(a, b)| Perpendicular { a, b })),
            SketchRule::Tangent(a, b) => out.extend(curves(a, b).map(|(a, b)| Tangent { a, b })),
            SketchRule::Equal(m) => {
                if let [a, b] = m.as_slice() {
                    out.extend(curves(a, b).map(|(a, b)| Equal { a, b }));
                }
            }
            SketchRule::Collinear(a, b) => out.extend(curves(a, b).map(|(a, b)| Collinear { a, b })),
            SketchRule::Concentric(a, b) => out.extend(curves(a, b).map(|(a, b)| Concentric { a, b })),
            SketchRule::Midpoint { point, of } => {
                out.extend(two(self.point(&SketchOperand::Entity(point.clone())), self.curve(of)).map(|(p, l)| Midpoint { p, l }))
            }
            SketchRule::Symmetric { a, b, about } => {
                if let (Some(p), Some(q)) = (self.point(a), self.point(b)) {
                    match (self.curve(about), about) {
                        (Some(l), _) if self.is_line(l) => out.push(Symmetric { p, q, l }),
                        (_, SketchOperand::HorizontalAxis) => out.push(VerticalPoints { p, q }),
                        (_, SketchOperand::VerticalAxis) => out.push(HorizontalPoints { p, q }),
                        _ => {}
                    }
                }
            }
            // A point on a curve or on one of the sketch's axes.
            SketchRule::Coincident(a, b) => {
                let (p, on) = match (self.point(a), self.point(b)) {
                    (Some(p), None) => (p, b),
                    (None, Some(p)) => (p, a),
                    _ => return out,
                };
                match on {
                    // On the sketch's horizontal axis: level with the origin.
                    SketchOperand::HorizontalAxis => out.push(HorizontalPoints { p, q: 0 }),
                    SketchOperand::VerticalAxis => out.push(VerticalPoints { p, q: 0 }),
                    on => out.extend(self.curve(on).map(|c| PointOnCurve { p, c })),
                }
            }
            SketchRule::Fixed(of) => {
                if let Some((a, b)) = self.curve(of).and_then(|l| self.line_points(l)) {
                    out.push(Fix { p: a });
                    out.push(Fix { p: b });
                } else if let Some(p) = self.point(of) {
                    out.push(Fix { p });
                }
            }
            SketchRule::Radius { of, value } => {
                out.extend(self.curve_of.get(of).copied().zip(*value).map(|(c, value)| Radius { c, value: value.abs() }))
            }
            SketchRule::Diameter { of, value } => {
                out.extend(self.curve_of.get(of).copied().zip(*value).map(|(c, value)| Diameter { c, value: value.abs() }))
            }
            SketchRule::Length { of, value } => {
                if let ([one], Some(value)) = (of.as_slice(), value)
                    && let Some(l) = self.curve_of.get(one).copied().filter(|l| self.is_line(*l))
                {
                    out.push(Length { l, value: value.abs() });
                }
            }
            SketchRule::Distance { a, b, along, value } => {
                let Some(v) = value.map(f64::abs) else { return out };
                match along {
                    Some(true) => out.extend(two(self.point(a), self.point(b)).map(|(p, q)| DistanceX { p, q, value: v })),
                    Some(false) => out.extend(two(self.point(a), self.point(b)).map(|(p, q)| DistanceY { p, q, value: v })),
                    None => match (self.point(a), self.point(b), self.curve(a), self.curve(b)) {
                        (Some(p), Some(q), _, _) => {
                            // A line's length is the distance between its ends.
                            out.extend(self.line_between(p, q).map(|l| Length { l, value: v }));
                            out.push(Distance { p, q, value: v });
                        }
                        (Some(p), None, _, Some(l)) | (None, Some(p), Some(l), _) if self.is_line(l) => {
                            out.push(PointLineDistance { p, l, value: v })
                        }
                        _ => {}
                    },
                }
            }
            SketchRule::Angle { a, b, value: Some(v) } => {
                let axis = |o: &SketchOperand| match o {
                    SketchOperand::HorizontalAxis => Some(0.0),
                    SketchOperand::VerticalAxis => Some(std::f64::consts::FRAC_PI_2),
                    _ => None,
                };
                match (axis(a), self.curve(b), axis(b), self.curve(a)) {
                    (Some(offset), Some(l), _, _) | (_, _, Some(offset), Some(l)) => {
                        let base = v + offset;
                        for a in [base, -base, std::f64::consts::PI - base, base - std::f64::consts::PI] {
                            out.push(LineAngle { l, value: a });
                        }
                    }
                    _ => {
                        if let (Some(a), Some(b)) = (self.curve(a), self.curve(b))
                            && self.is_line(a)
                            && self.is_line(b)
                        {
                            for (value, flip) in [(*v, false), (*v, true), (-v, false), (-v, true)] {
                                out.push(Angle { a, b, value: value.abs(), flip });
                                if value < 0.0 {
                                    out.push(Angle { a: b, b: a, value: value.abs(), flip });
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        out
    }
}

/// Bodies match when each rebuilt body has the volume, extent and centroid of one of the file's
/// solids.
/// Returns why they do not.
pub(super) fn check_against(rebuilt: &[solidcraft_doc::kernel::Body], file: &[solidcraft_doc::kernel::Body]) -> Result<(), String> {
    if rebuilt.len() != file.len() {
        return Err(format!("it rebuilds {} solids where the file has {}", rebuilt.len(), file.len()));
    }
    let key = |b: &solidcraft_doc::kernel::Body| -> Result<(f64, Vec3, Vec3, Vec3), String> {
        let m = solidcraft_doc::kernel::measure(b).map_err(|e| e.to_string())?;
        Ok((m.volume, m.bbox.min, m.bbox.max, m.centroid))
    };
    let mut theirs: Vec<Option<(f64, Vec3, Vec3, Vec3)>> = file.iter().map(|b| key(b).ok()).collect();
    for b in rebuilt {
        let (v, lo, hi, c) = key(b)?;
        let size = (hi - lo).len().max(1.0);
        let close = |a: Vec3, b: Vec3| (a - b).len() < 1e-4 * size;
        let found = theirs.iter_mut().find(|t| {
            t.as_ref()
                .is_some_and(|(tv, tlo, thi, tc)| (v - tv).abs() <= 1e-4 * tv.abs().max(1.0) && close(lo, *tlo) && close(hi, *thi) && close(c, *tc))
        });
        match found {
            Some(slot) => *slot = None,
            None => return Err(format!("a rebuilt solid (volume {:.3} mm³) matches none of the file's", v)),
        }
    }
    Ok(())
}

/// Bodies the document builds, by name, in its order.
pub(super) fn evaluate(doc: &Document) -> Result<Vec<solidcraft_doc::kernel::Body>, String> {
    let mut model = solidcraft_doc::Model::new();
    model.evaluate(doc);
    if let Some(r) = model.results.iter().find(|r| r.error.is_some()) {
        return Err(format!("{}: {}", r.name, r.error.clone().unwrap_or_default()));
    }
    Ok(model.state().bodies.iter().map(|b| b.body.clone()).collect())
}
