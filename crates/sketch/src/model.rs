use cad_geom::det::DetMath;

/// The sketch's 2D point type, for the crate's other modules to take from here.
pub(crate) use cad_values::Vec2;
use cad_values::{Plane, Seg2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::Aabb2;
use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::link::{LinkGeom, LinkKind, LinkSource, sketch_axis_geom};
use crate::union_find::{find, union};

mod derivative_handle_rows {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum WireRows {
        CubicFlat(Vec<usize>),
        Dense(Vec<Vec<usize>>),
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Vec<Vec<usize>>, D::Error> {
        match WireRows::deserialize(deserializer)? {
            WireRows::CubicFlat(handles) => Ok(handles.into_iter().map(|handle| vec![handle]).collect()),
            WireRows::Dense(handles) => Ok(handles),
        }
    }

    pub fn serialize<S: Serializer>(rows: &[Vec<usize>], serializer: S) -> std::result::Result<S::Ok, S::Error> {
        if rows.is_empty() || rows.iter().all(|row| row.len() == 1) {
            let flat: Vec<usize> = rows.iter().filter_map(|row| row.first().copied()).collect();
            flat.serialize(serializer)
        } else {
            rows.serialize(serializer)
        }
    }
}

/// The default caps on what a sketch builds; [`crate::limits`] says the caps in force, which the
/// app may raise up to the ceilings below.
pub const MAX_POINTS: usize = crate::limits::DEFAULT_POINTS;
pub const MAX_CONSTRAINTS: usize = 2 * MAX_POINTS;
/// Curves need points, so this follows the point cap.
pub const MAX_CURVES: usize = MAX_POINTS;
/// Hard caps that keep hostile input from exhausting memory or time: the most a sketch read from
/// a design may hold, whatever limit the app that made it had (#10874).
pub const CEILING_POINTS: usize = crate::limits::CEILING_POINTS;
pub const CEILING_CONSTRAINTS: usize = 2 * CEILING_POINTS;
pub const CEILING_CURVES: usize = CEILING_POINTS;

/// Largest coordinate or dimension value (mm) a sketch accepts.
pub const MAX_COORD: f64 = 1e9;

/// A position a sketch accepts: finite and within [`MAX_COORD`].
pub(crate) fn in_range(p: Vec2) -> bool {
    p.is_finite() && p.x.abs() < MAX_COORD && p.y.abs() < MAX_COORD
}

/// [`in_range`] for a 3D position.
pub(crate) fn in_range3(p: Vec3) -> bool {
    p.is_finite() && p.x.abs() < MAX_COORD && p.y.abs() < MAX_COORD && p.z.abs() < MAX_COORD
}

/// A radius a sketch accepts: finite, positive and within [`MAX_COORD`].
pub(crate) fn radius_in_range(r: f64) -> bool {
    r.is_finite() && r > 1e-9 && r < MAX_COORD
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SketchError {
    #[error("unknown sketch entity `{0}`")]
    Unknown(String),
    #[error("`{0}` is the wrong kind of entity for this: {1}")]
    WrongKind(String, String),
    #[error("duplicate id `{0}`")]
    Duplicate(String),
    #[error("invalid value: {0}")]
    Invalid(String),
    /// Cap hit on points, curves or constraints ([`crate::limits::max_points`] and the others).
    /// Insert SVG/DXF of a dense drawing (a floorplan) often hits this; scale alone does not
    /// reduce how many curves the file has, and the limit can be raised (#10874).
    #[error(
        "sketch is too large (at most {} points or curves); simplify the drawing, split it across sketches or raise Preferences > Sketch > Largest sketch (up to {}) — changing scale does not reduce how many curves it has",
        crate::limits::max_points(),
        crate::limits::CEILING_POINTS
    )]
    TooLarge,
    /// Fonts this text falls back to are being looked for beside the window: ask again.
    #[error("the fonts for this text are still being looked for")]
    FontPending,
}

pub(crate) type Result<T> = std::result::Result<T, SketchError>;

/// Adds many points, curves and constraints to a sketch at once ([`Sketch::batch`]), for an import
/// of a dense drawing. It keeps every id the sketch holds in a set, so a new id costs one lookup
/// instead of a search of the whole sketch, and makes the same ids and checks as
/// [`Sketch::add_point`], [`Sketch::add_curve`] and [`Sketch::add_constraint`]. It borrows the
/// sketch for its whole life, so nothing else can change the ids it keeps.
pub struct SketchBatch<'a> {
    sketch: &'a mut Sketch,
    taken: HashSet<String>,
    /// The id of the first constraint of each `same_key`, what [`Sketch::same_constraint`]
    /// finds: made on the first [`SketchBatch::add_constraint`].
    same: Option<HashMap<SameKey, String>>,
}

impl SketchBatch<'_> {
    /// [`Sketch::add_point`].
    pub fn add_point(&mut self, p: Vec2, id: Option<&str>) -> Result<usize> {
        let i = self.sketch.add_point_with(p, id, Some(&self.taken))?;
        self.keep(|sk| sk.points.get(i).map(|p| p.id.clone()));
        Ok(i)
    }

    /// [`Sketch::add_curve`].
    pub fn add_curve(&mut self, kind: CurveKind, id: Option<&str>) -> Result<usize> {
        let i = self.sketch.add_curve_with(kind, id, Some(&self.taken))?;
        self.keep(|sk| sk.curves.get(i).map(|c| c.id.clone()));
        Ok(i)
    }

    /// [`Sketch::add_line`].
    pub fn add_line(&mut self, p0: Vec2, p1: Vec2, a: Option<usize>, b: Option<usize>, id: Option<&str>) -> Result<usize> {
        self.sketch.add_line_with(p0, p1, a, b, id, Some(&mut self.taken))
    }

    /// [`Sketch::fresh`]: the same id, asked of the ids the batch keeps. As there, the sketch
    /// does not hold the id until the entity that takes it is added.
    pub fn fresh(&mut self, prefix: &str) -> Result<String> {
        self.sketch.next_id(prefix, Some(&self.taken))
    }

    /// [`SketchBatch::add_point`] for a point of link `link`: fixed, and held by the link.
    pub(crate) fn add_link_point(&mut self, p: Vec2, link: &str) -> Result<usize> {
        let i = self.add_point(p, None)?;
        if let Some(sp) = self.sketch.points.get_mut(i) {
            sp.fixed = true;
            sp.link = Some(link.to_string());
        }
        Ok(i)
    }

    /// Add derivative rows for a linked fit spline, using and extending this batch's id index.
    pub(crate) fn add_link_spline_derivative_rows(&mut self, curve: usize) -> Result<()> {
        let Self { sketch, taken, .. } = self;
        let start = sketch.points.len();
        sketch.add_spline_derivative_rows_in_place(curve, Some(taken))?;
        let ids = sketch.points.get(start..).unwrap_or_default().iter().map(|point| point.id.clone()).collect::<Vec<_>>();
        taken.extend(ids);
        let handles = sketch
            .curves
            .get(curve)
            .and_then(|curve| match &curve.kind {
                CurveKind::Spline { handles, .. } => Some(handles.iter().flatten().copied().collect::<Vec<_>>()),
                _ => None,
            })
            .unwrap_or_default();
        for handle in handles {
            if let Some(point) = sketch.points.get_mut(handle) {
                point.fixed = true;
            }
        }
        Ok(())
    }

    /// Adds `curve` as it is, with no check: its id is one [`SketchBatch::fresh`] just gave.
    pub(crate) fn push_curve(&mut self, curve: Curve) {
        self.taken.insert(curve.id.clone());
        self.sketch.curves.push(curve);
    }

    /// Adds a curve projected from a link and gives fit-point splines their fixed derivative
    /// handles. Handles are added through this batch so their ids remain reserved as the link is
    /// built.
    pub(crate) fn push_link_curve(&mut self, curve: Curve) -> Result<()> {
        self.push_curve(curve);
        let index = self.sketch.curves.len().saturating_sub(1);
        if !matches!(self.sketch.curves.get(index).map(|curve| &curve.kind), Some(CurveKind::Spline { control: false, .. })) {
            return Ok(());
        }
        let Some(tips) = self.sketch.spline_derivative_handle_tips(index)? else {
            return Ok(());
        };
        let total = tips.iter().fold(0usize, |count, row| count.saturating_add(row.len()));
        if self.sketch.points.len().saturating_add(total) > crate::limits::max_points() {
            return Err(SketchError::TooLarge);
        }
        let mut rows = Vec::with_capacity(tips.len());
        for row_tips in tips {
            let mut row = Vec::with_capacity(row_tips.len());
            for tip in row_tips {
                row.push(self.add_point(tip, None)?);
            }
            rows.push(row);
        }
        for handle in rows.iter().flatten() {
            if let Some(point) = self.sketch.points.get_mut(*handle) {
                point.fixed = true;
            }
        }
        if let Some(CurveKind::Spline { handles, .. }) = self.sketch.curves.get_mut(index).map(|curve| &mut curve.kind) {
            *handles = rows;
            Ok(())
        } else {
            Err(SketchError::Invalid("the linked fit-point spline disappeared".into()))
        }
    }

    /// The sketch as the batch has left it so far.
    pub fn sketch(&self) -> &Sketch {
        self.sketch
    }

    /// [`Sketch::add_constraint`]: the same checks, id, and constraint returned when the sketch
    /// already says it, which a table finds instead of a search of every constraint.
    pub fn add_constraint(&mut self, kind: ConstraintKind, param: Option<String>) -> Result<String> {
        self.sketch.validate(&kind)?;
        let key = same_key(&kind);
        let same = match key {
            // A pierce, or a dimension (never the same as another): as `same_constraint` does.
            None => self.sketch.same_constraint(&kind).map(str::to_owned),
            Some(key) => {
                let sketch = &*self.sketch;
                self.same.get_or_insert_with(|| first_of_each_key(sketch)).get(&key).cloned()
            }
        };
        if let Some(same) = same {
            return Ok(same);
        }
        let id = self.sketch.push_constraint(kind, param, Some(&self.taken))?;
        self.taken.insert(id.clone());
        if let (Some(key), Some(same)) = (key, self.same.as_mut()) {
            same.entry(key).or_insert_with(|| id.clone());
        }
        Ok(id)
    }

    fn keep(&mut self, id: impl FnOnce(&Sketch) -> Option<String>) {
        if let Some(id) = id(self.sketch) {
            self.taken.insert(id);
        }
    }
}

/// What makes two geometric constraints the same for [`Sketch::same_constraint`]: the kind and
/// its entities, in either order where the order doesn't matter. None for a pierce (it names a
/// curve of another sketch by id) and a dimension.
type SameKey = (u8, usize, usize, usize);

fn same_key(k: &ConstraintKind) -> Option<SameKey> {
    use ConstraintKind::*;
    let pair = |x: usize, y: usize| if x <= y { (x, y) } else { (y, x) };
    Some(match *k {
        Coincident { p, q } => (0, pair(p, q).0, pair(p, q).1, 0),
        PointOnCurve { p, c } => (1, p, c, 0),
        Horizontal { l } => (2, l, 0, 0),
        Vertical { l } => (3, l, 0, 0),
        HorizontalPoints { p, q } => (4, pair(p, q).0, pair(p, q).1, 0),
        VerticalPoints { p, q } => (5, pair(p, q).0, pair(p, q).1, 0),
        Parallel { a, b } => (6, pair(a, b).0, pair(a, b).1, 0),
        Perpendicular { a, b } => (7, pair(a, b).0, pair(a, b).1, 0),
        Collinear { a, b } => (8, pair(a, b).0, pair(a, b).1, 0),
        Tangent { a, b } => (9, pair(a, b).0, pair(a, b).1, 0),
        Equal { a, b } => (10, pair(a, b).0, pair(a, b).1, 0),
        Concentric { a, b } => (11, pair(a, b).0, pair(a, b).1, 0),
        Midpoint { p, l } => (12, p, l, 0),
        Symmetric { p, q, l } => (13, pair(p, q).0, pair(p, q).1, l),
        Fix { p } => (14, p, 0, 0),
        Smooth { a, b } => (15, pair(a, b).0, pair(a, b).1, 0),
        SymmetricLines { a, b, l } => (16, pair(a, b).0, pair(a, b).1, l),
        _ => return None,
    })
}

/// The id of the first constraint of each key, the one [`Sketch::same_constraint`] finds.
fn first_of_each_key(sk: &Sketch) -> HashMap<SameKey, String> {
    let mut first = HashMap::new();
    for c in &sk.constraints {
        if let Some(key) = same_key(&c.kind) {
            first.entry(key).or_insert_with(|| c.id.clone());
        }
    }
    first
}

/// A sketch point. `fixed` points are constants for the solver.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SPoint {
    pub id: String,
    pub pos: Vec2,
    #[serde(default)]
    pub fixed: bool,
    /// Projected (linked) reference geometry: the id of the link that owns this point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// A point placed by expressions over the design's parameters: it is `fixed` where they
    /// come to (`Document::apply_point_values` works them out before each solve).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exprs: Option<Box<PointExprs>>,
    /// A point that only helps place or dimension other geometry, as a construction line does:
    /// features that read a sketch's points (a Hole from the whole sketch) leave it out (#18448).
    /// Not saved when false, so a design without one is written as it was.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub construction: bool,
}

/// The expressions of a point placed by parameters, over the design's parameters; a coordinate
/// without one keeps the number stored in the point (mm).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PointExprs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<String>,
}

impl PointExprs {
    /// The expressions set, each with what it sets.
    pub fn list(&self) -> Vec<(&'static str, &String)> {
        [("Point X", &self.x), ("Point Y", &self.y)].into_iter().filter_map(|(what, e)| e.as_ref().map(|e| (what, e))).collect()
    }

    /// The expressions as text, such as `x = "w", y = "h / 2"`.
    pub fn describe(&self) -> String {
        [("x", &self.x), ("y", &self.y)].into_iter().filter_map(|(c, e)| e.as_ref().map(|e| format!("{c} = \"{e}\""))).collect::<Vec<_>>().join(", ")
    }

    /// Mutable view of [`PointExprs::list`], for renaming the parameters they refer to.
    pub fn list_mut(&mut self) -> Vec<&mut String> {
        [&mut self.x, &mut self.y].into_iter().filter_map(Option::as_mut).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CurveKind {
    /// Segment between two points (indices into `Sketch::points`).
    Line { a: usize, b: usize },
    /// Full circle: centre point and radius.
    Circle { c: usize, r: f64 },
    /// Counter-clockwise arc around `c` from `a` to `b` (radius = |a − c|; the solver keeps
    /// |b − c| equal to it).
    Arc { c: usize, a: usize, b: usize },
    /// Ellipse: centre `c`, end of the major axis `m`, minor radius `r`.
    Ellipse { c: usize, m: usize, r: f64 },
    /// Spline through its points (fit points) or, with `control`, a clamped B-spline of
    /// `degree` over them (control points).
    Spline {
        pts: Vec<usize>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        control: bool,
        #[serde(default = "three")]
        degree: u8,
        /// Explicit cyclic C2 fit interpolation; absent retains natural endpoints.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        periodic: bool,
        /// A control spline's own knots and weights (a projected free-form edge as the exact
        /// curve it is); none: the clamped uniform B-spline over its points, all weights 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        nurbs: Option<crate::Nurbs>,
        /// Dense derivative-handle rows, one row per fit point and one slot per derivative order.
        /// Cubic rows serialize as a flat list of tangent point IDs.
        #[serde(default, with = "derivative_handle_rows", skip_serializing_if = "Vec::is_empty")]
        handles: Vec<Vec<usize>>,
    },
    /// Conic from `a` to `b` shaped by the `apex` point and `rho` in (0, 1) (0.5 parabola,
    /// less elliptical, more hyperbolic).
    Conic { a: usize, b: usize, apex: usize, rho: f64 },
}

fn three() -> u8 {
    3
}

impl CurveKind {
    /// Every point the curve uses.
    pub fn point_ids(&self) -> Vec<usize> {
        match self {
            CurveKind::Line { a, b } => vec![*a, *b],
            CurveKind::Circle { c, .. } => vec![*c],
            CurveKind::Arc { c, a, b } => vec![*c, *a, *b],
            CurveKind::Ellipse { c, m, .. } => vec![*c, *m],
            CurveKind::Spline { pts, handles, .. } => pts.iter().chain(handles.iter().flatten()).copied().collect(),
            CurveKind::Conic { a, b, apex, .. } => vec![*a, *b, *apex],
        }
    }
    pub fn uses(&self, p: usize) -> bool {
        self.point_ids().contains(&p)
    }
    /// Renumber the points the curve uses.
    pub fn map_points(&mut self, f: &dyn Fn(usize) -> usize) {
        match self {
            CurveKind::Line { a, b } => {
                *a = f(*a);
                *b = f(*b);
            }
            CurveKind::Circle { c, .. } => *c = f(*c),
            CurveKind::Arc { c, a, b } => {
                *c = f(*c);
                *a = f(*a);
                *b = f(*b);
            }
            CurveKind::Ellipse { c, m, .. } => {
                *c = f(*c);
                *m = f(*m);
            }
            CurveKind::Spline { pts, handles, .. } => {
                for q in pts.iter_mut() {
                    *q = f(*q);
                }
                for q in handles.iter_mut().flatten() {
                    *q = f(*q);
                }
            }
            CurveKind::Conic { a, b, apex, .. } => {
                *a = f(*a);
                *b = f(*b);
                *apex = f(*apex);
            }
        }
    }
    /// Start and end points of an open curve.
    pub fn ends(&self) -> Option<(usize, usize)> {
        match self {
            CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. } | CurveKind::Conic { a, b, .. } => Some((*a, *b)),
            CurveKind::Spline { periodic: true, .. } => None,
            CurveKind::Spline { pts, .. } => Some((*pts.first()?, *pts.last()?)),
            CurveKind::Circle { .. } | CurveKind::Ellipse { .. } => None,
        }
    }
    /// Free-form curves (drawn and profiled as polylines).
    pub fn is_freeform(&self) -> bool {
        matches!(self, CurveKind::Ellipse { .. } | CurveKind::Spline { .. } | CurveKind::Conic { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    pub id: String,
    #[serde(flatten)]
    pub kind: CurveKind,
    #[serde(default)]
    pub construction: bool,
    /// An arc drawn clockwise: stored counter-clockwise, but `<id>.start` / `<id>.end` keep the
    /// as-drawn meaning.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reversed: bool,
    /// Projected (linked) reference geometry: the id of the link that owns this curve. Its
    /// points are fixed and a linked circle keeps its radius.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Centerline line type: like construction (not part of profiles), drawn dash-dot; marks
    /// an axis (revolve, diameter dimensions).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub centerline: bool,
    /// Fixed (locked): its points and radius are constants for the solver.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fixed: bool,
    /// Infinite line type (#1359), for lines only: construction geometry drawn across the whole
    /// view, through its two points, which fix where it lies and which way it runs. Never part of
    /// a profile (it is construction too).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub infinite: bool,
    /// The fit spline owning this tangent guide.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spline_handle_of: Option<String>,
    /// The control spline owning this polygon side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spline_control_polygon_of: Option<String>,
    /// Requested source continuity for a fit-point spline, or the lowest continuity at a
    /// control-spline knot. This is not an error certificate for computed `Seg2` pieces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub differentiability: Option<u8>,
    /// Source parameter values for explicit Hermite spans. Adjacent values set the span's global
    /// interval; each returned Bezier piece uses a local unit parameter. Absent selects the
    /// default parameterization.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit_parameters: Option<Vec<f64>>,
    /// The linked curve this sketch-owned piece was cut from (#8979). The piece is tied to it
    /// by constraints and follows it when the link rebuilds; the source is hidden.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut_from: Option<String>,
}

impl Curve {
    /// Whether this open or periodic cubic fit spline uses the chord-scaled tangent representation.
    pub fn is_chord_scaled_cubic_fit_point_spline(&self) -> bool {
        matches!(self.kind, CurveKind::Spline { control: false, degree: 3, .. }) && self.fit_parameters.is_none()
    }

    /// Whether this fit spline uses explicit polynomial fit-point parameters and continuity.
    pub fn is_polynomial_fit_point_spline(&self) -> bool {
        matches!(self.kind, CurveKind::Spline { control: false, degree: 3 | 5 | 7 | 9, .. })
            && self.fit_parameters.is_some()
            && self.differentiability.is_some()
    }

    /// Differentiability of the source spline. Fit-point splines use their requested order, and
    /// control splines use the continuity implied by their knots. The chord-scaled cubic source is
    /// C1. This order does not certify the continuity of rounded Bezier pieces returned by
    /// [`Sketch::exact_segs`].
    pub fn spline_differentiability(&self) -> u8 {
        self.differentiability.unwrap_or_else(|| match &self.kind {
            CurveKind::Spline { control: true, degree, nurbs, .. } => control_spline_differentiability(*degree, nurbs.as_ref()),
            CurveKind::Spline { degree, .. } => degree.saturating_sub(1) / 2,
            _ => 0,
        })
    }

    /// The spline that owns this tangent guide or control polygon side.
    pub fn spline_guide_owner(&self) -> Option<&str> {
        self.spline_handle_of.as_deref().or(self.spline_control_polygon_of.as_deref())
    }
}

/// Geometry of one polynomial fit spline, captured before a parameter interval drag.
/// Trial intervals use the same Hermite evaluator as committed sketch curves.
pub struct FitSplineIntervalPreview {
    points: Vec<Vec2>,
    tips: Vec<Vec<Vec2>>,
    parameters: Vec<f64>,
    degree: u8,
    continuity: u8,
    span: usize,
}

/// One bounded refinement step for a fit-spline interval that should pass through the cursor.
pub enum FitSplineCursorHit {
    /// The span passes through the target within the spline solver's geometric tolerance.
    Reached(Vec2),
    /// A nearby interval and span parameter for the next refinement step.
    Step { interval: f64, parameter: f64 },
    /// The local solve cannot make a bounded, well-conditioned step.
    Stop,
}

impl FitSplineIntervalPreview {
    /// Start a bounded root search for intervals whose span contains `target`.
    pub fn span_hits(&self, bounds: [f64; 2], target: Vec2) -> Option<Box<dyn solidcraft_kernel::curves::FitSplineSpanHits>> {
        solidcraft_kernel::curves::fit_spline_span_hits(solidcraft_kernel::curves::FitSplineSpanQuery {
            points: &self.points,
            tips: &self.tips,
            degree: usize::from(self.degree),
            continuity: usize::from(self.continuity),
            parameters: &self.parameters,
            span: self.span,
            bounds,
            target,
        })
        .ok()?
    }

    /// Exact spans of the starting curve or of a trial interval. No sketch or solver state is changed.
    pub fn segments(&self, interval: Option<f64>) -> Option<Vec<Seg2>> {
        let mut parameters = self.parameters.clone();
        if let Some(interval) = interval {
            shift_spline_interval(&mut parameters, self.span, interval).ok()?;
        }
        let (spans, _) =
            crate::curves::fit_point_spline_beziers_with_parameters(&self.points, &self.tips, self.degree, false, self.continuity, &parameters)
                .ok()?;
        spans.iter().map(|span| fit_spline_segment(span)).collect()
    }

    /// A common line for all fit points and prescribed derivatives is invariant under changes to
    /// the intervals. Solver-owned derivative tips are deliberately excluded from this check.
    pub fn stays_on_chord_line(&self) -> bool {
        solidcraft_kernel::curves::fit_point_spline_stays_on_chord_line(
            &self.points,
            &self.tips,
            usize::from(self.degree),
            usize::from(self.continuity),
            self.span,
        )
    }

    /// Whether a span remains on its endpoint chord and travels forward along it.
    pub fn segment_is_forward_on_chord(segment: Seg2) -> bool {
        fn controls(segment: Seg2) -> Option<Vec<Vec2>> {
            Some(match segment {
                Seg2::Cubic { p0, p1, p2, p3 } => vec![p0, p1, p2, p3],
                Seg2::Bezier { n, p } => p.get(..=usize::from(n))?.to_vec(),
                _ => return None,
            })
        }
        let Some(controls) = controls(segment) else { return false };
        solidcraft_kernel::curves::bezier_is_forward_on_chord(&controls)
    }

    /// Refine the interval and span parameter together for a target in sketch coordinates.
    pub fn refine_cursor_hit(&self, interval: f64, parameter: f64, target: Vec2, bounds: [f64; 2]) -> FitSplineCursorHit {
        if !interval.is_finite() || interval <= 0.0 || !parameter.is_finite() || !target.x.is_finite() || !target.y.is_finite() {
            return FitSplineCursorHit::Stop;
        }
        let Some(span) = self.segments(Some(interval)).and_then(|segments| segments.get(self.span).copied()) else {
            return FitSplineCursorHit::Stop;
        };
        let point = span.point_at(parameter);
        let (Some(error_distance), Some(chord_length)) =
            (solidcraft_kernel::curves::point_distance(target, point), solidcraft_kernel::curves::point_distance(span.start(), span.end()))
        else {
            return FitSplineCursorHit::Stop;
        };
        if error_distance <= 1e-8 * (1.0 + chord_length) {
            return FitSplineCursorHit::Reached(point);
        }
        if !bounds[0].is_finite() || bounds[0] <= 0.0 || !bounds[1].is_finite() || bounds[1] <= bounds[0] {
            return FitSplineCursorHit::Stop;
        }
        let nearby =
            if interval < bounds[1] * (1.0 - 1e-5) { (interval * (1.0 + 1e-5)).min(bounds[1]) } else { (interval * (1.0 - 1e-5)).max(bounds[0]) };
        if nearby == interval {
            return FitSplineCursorHit::Stop;
        }
        let Some(nearby_span) = self.segments(Some(nearby)).and_then(|segments| segments.get(self.span).copied()) else {
            return FitSplineCursorHit::Stop;
        };
        let nearby_point = nearby_span.point_at(parameter);
        let tangent = span.derivative(parameter);
        let Some((next_interval, next_parameter)) = solidcraft_kernel::curves::fit_point_spline_cursor_refinement_step(
            point,
            nearby_point,
            tangent,
            interval,
            nearby,
            parameter,
            target,
            bounds,
        ) else {
            return FitSplineCursorHit::Stop;
        };
        FitSplineCursorHit::Step { interval: next_interval, parameter: next_parameter }
    }
}

fn shift_spline_interval(parameters: &mut [f64], span: usize, interval: f64) -> Result<()> {
    if !(1e-6..=crate::MAX_COORD).contains(&interval) {
        return Err(SketchError::Invalid("spline parameter interval is outside the supported range".into()));
    }
    let start = parameters.get(span).copied().ok_or_else(|| SketchError::Invalid("unknown spline span".into()))?;
    let next = span.checked_add(1).ok_or_else(|| SketchError::Invalid("unknown spline span".into()))?;
    let tail = parameters.get_mut(next..).filter(|tail| !tail.is_empty()).ok_or_else(|| SketchError::Invalid("unknown spline span".into()))?;
    let end = tail.first().copied().ok_or_else(|| SketchError::Invalid("unknown spline span".into()))?;
    let shift = interval - (end - start);
    for value in tail {
        *value += shift;
        if !value.is_finite() || value.abs() > crate::MAX_COORD {
            return Err(SketchError::Invalid("spline parameter values are outside the supported range".into()));
        }
    }
    Ok(())
}

fn fit_spline_segment(span: &[Vec2]) -> Option<Seg2> {
    if let [p0, p1, p2, p3] = span { Some(Seg2::Cubic { p0: *p0, p1: *p1, p2: *p2, p3: *p3 }) } else { solidcraft_geom::bezier(span) }
}

fn spline_osculating_circle(point: Vec2, tangent: Vec2, acceleration: Vec2) -> Option<(Vec2, f64)> {
    let (center, radius) = solidcraft_kernel::curves::osculating_circle_from_derivatives(point, tangent, acceleration)?;
    (in_range(center) && (1e-9..crate::MAX_COORD).contains(&radius)).then_some((center, radius))
}

fn deserialize_sketch_curves<'de, D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Vec<Curve>, D::Error> {
    let mut curves = Vec::<Curve>::deserialize(deserializer)?;
    // Early builds of the control polygon used the tangent guide field for both kinds of guide.
    let control_splines: std::collections::BTreeSet<String> =
        curves.iter().filter(|curve| matches!(curve.kind, CurveKind::Spline { control: true, .. })).map(|curve| curve.id.clone()).collect();
    for curve in &mut curves {
        if curve.spline_control_polygon_of.is_none() && curve.spline_handle_of.as_ref().is_some_and(|parent| control_splines.contains(parent)) {
            curve.spline_control_polygon_of = curve.spline_handle_of.take();
        }
        if let CurveKind::Spline { control, degree, pts, nurbs, .. } = &curve.kind {
            if *control {
                curve.differentiability.get_or_insert_with(|| control_spline_differentiability(*degree, nurbs.as_ref()));
            } else if *degree == 3 && curve.fit_parameters.is_none() {
                // The unparameterized cubic representation keeps its established chord-scaled behavior.
                curve.differentiability = None;
            } else {
                curve.differentiability.get_or_insert(degree.saturating_sub(1) / 2);
                if curve.fit_parameters.is_none() {
                    curve.fit_parameters = Some((0..pts.len()).map(|index| index as f64).collect());
                }
            }
        }
    }
    Ok(curves)
}

pub(crate) fn control_spline_differentiability(degree: u8, nurbs: Option<&crate::Nurbs>) -> u8 {
    let Some(nurbs) = nurbs else { return degree.saturating_sub(1) };
    let (Some(first), Some(last)) = (nurbs.knots.first(), nurbs.knots.last()) else { return degree.saturating_sub(1) };
    let mut least = degree.saturating_sub(1);
    let mut i = 0;
    while i < nurbs.knots.len() {
        let knot = nurbs.knots[i];
        let mut end = i + 1;
        while nurbs.knots.get(end).is_some_and(|next| *next == knot) {
            end += 1;
        }
        if knot > *first && knot < *last {
            let multiplicity = u8::try_from(end - i).unwrap_or(u8::MAX);
            least = least.min(degree.saturating_sub(multiplicity));
        }
        i = end;
    }
    least
}

fn control_polygon_sides(points: &[usize], periodic: bool) -> impl Iterator<Item = (usize, usize)> + '_ {
    let closing = points.last().copied().zip(points.first().copied()).filter(|(last, first)| periodic && last != first);
    points.iter().copied().zip(points.iter().copied().skip(1)).chain(closing)
}

/// The extension of a counter-clockwise arc (`start`, `sweep` in radians) out to a virtual corner
/// at `p` on its circle, as short pieces from the corner round to the arc's nearer end. None when
/// the corner is on the arc itself or at one of its ends.
fn arc_extension(p: Vec2, center: Vec2, radius: f64, start: f64, sweep: f64) -> Vec<(Vec2, Vec2)> {
    use std::f64::consts::TAU;
    if !(radius.is_finite() && radius > 0.0 && start.is_finite() && sweep.is_finite()) {
        return Vec::new();
    }
    // Angular tolerance matching the 1e-9 mm the line case allows at an end.
    let tol = 1e-9 / radius;
    let along = ((p - center).angle() - start).rem_euclid(TAU);
    let past_end = along - sweep;
    let before_start = TAU - along;
    if past_end <= tol || before_start <= tol {
        return Vec::new();
    }
    // Round from the corner to the end it is nearer along the circle.
    let (from, span) = if past_end <= before_start { (start + along, -past_end) } else { (start + along, before_start) };
    let pieces = (span.abs() / 5f64.to_radians()).ceil().clamp(1.0, 72.0) as usize;
    let at = |k: usize| {
        let a = from + span * k as f64 / pieces as f64;
        center + Vec2::new(a.det_cos(), a.det_sin()) * radius
    };
    (0..pieces).map(|k| (if k == 0 { p } else { at(k) }, at(k + 1))).collect()
}

/// How two circles lie, for a [`ConstraintKind::CircleCircleDistance`]: which gap between their
/// edges it measures, along the line through their centres.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TwoCircles {
    /// Each outside the other: the gap between them, `distance − ra − rb`.
    #[default]
    Apart,
    /// Crossing each other: how far they overlap, `ra + rb − distance`.
    Crossing,
    /// One inside the other: the narrowest gap between the inner one and the outer one,
    /// `|ra − rb| − distance`.
    Nested,
    /// From the far edge of `a` to the far edge of `b`: the overall extent of the two,
    /// `distance + ra + rb` (#26202).
    Overall,
    /// From the far edge of `a` to the near edge of `b`: `distance + ra − rb` (#26202).
    FarA,
    /// From the near edge of `a` to the far edge of `b`: `distance − ra + rb` (#26202).
    FarB,
}

impl TwoCircles {
    /// Saved only when the circles are not apart.
    pub fn is_apart(&self) -> bool {
        *self == TwoCircles::Apart
    }
    /// How circles of radii `ra` and `rb` with centres `distance` apart lie (touching circles
    /// count as apart, or as nested when one touches the other from inside).
    pub fn of(distance: f64, ra: f64, rb: f64) -> TwoCircles {
        if distance >= ra + rb {
            TwoCircles::Apart
        } else if distance <= (ra - rb).abs() {
            TwoCircles::Nested
        } else {
            TwoCircles::Crossing
        }
    }
    /// The gap between the edges of such circles (what the dimension measures).
    pub fn gap(self, distance: f64, ra: f64, rb: f64) -> f64 {
        match self {
            TwoCircles::Apart => distance - ra - rb,
            TwoCircles::Crossing => ra + rb - distance,
            TwoCircles::Nested => (ra - rb).abs() - distance,
            TwoCircles::Overall => distance + ra + rb,
            TwoCircles::FarA => distance + ra - rb,
            TwoCircles::FarB => distance - ra + rb,
        }
    }
    /// What a dimension with these edges reads as the circles lie: the distance between its two
    /// edge points. As [`Self::gap`], except that a far edge and a near one stay a distance apart
    /// when the circles have since moved one inside the other, where the signed gap turns
    /// negative (radii 1 and 10, centres 2 apart: the far edge of the small one is 7 from the
    /// near edge of the large one, not -7).
    pub fn measured(self, distance: f64, ra: f64, rb: f64) -> f64 {
        match self {
            TwoCircles::FarA | TwoCircles::FarB => self.gap(distance, ra, rb).abs(),
            _ => self.gap(distance, ra, rb),
        }
    }
    /// How far apart the centres are when the gap is `value` (the inverse of [`Self::gap`]).
    pub fn centres_apart(self, value: f64, ra: f64, rb: f64) -> f64 {
        match self {
            TwoCircles::Apart => ra + rb + value,
            TwoCircles::Crossing => ra + rb - value,
            TwoCircles::Nested => (ra - rb).abs() - value,
            TwoCircles::Overall => value - ra - rb,
            TwoCircles::FarA => value - ra + rb,
            TwoCircles::FarB => value + ra - rb,
        }
    }
    /// Which edges a dimension between circles of radii `ra` and `rb` with centres `distance`
    /// apart measures: the near edges as the circles lie ([`Self::of`]), or the far edge of
    /// each circle `far_a` / `far_b` says, the edge that faces away from the other circle.
    pub fn picked(distance: f64, ra: f64, rb: f64, far_a: bool, far_b: bool) -> TwoCircles {
        match (far_a, far_b) {
            (true, true) => TwoCircles::Overall,
            (true, false) => TwoCircles::FarA,
            (false, true) => TwoCircles::FarB,
            (false, false) => TwoCircles::of(distance, ra, rb),
        }
    }
    /// Whether the edge of circle `a` measured from goes to its far side.
    pub fn far_a(self) -> bool {
        matches!(self, TwoCircles::Overall | TwoCircles::FarA)
    }
    /// Whether the edge of circle `b` measured to goes to its far side.
    pub fn far_b(self) -> bool {
        matches!(self, TwoCircles::Overall | TwoCircles::FarB)
    }
}

/// Geometric constraints and dimensions. Indices refer to `Sketch::points` (`p`, `q`) or
/// `Sketch::curves` (`l`, `c`, `a`, `b`). Dimension values are millimetres or radians.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConstraintKind {
    /// A pattern instance point is a rigid transform of its seed. Angles are radians;
    /// a circular pattern keeps its centre as a point, rather than a sampled position.
    PatternPoint {
        p: usize,
        q: usize,
        center: Option<usize>,
        angle: f64,
        offset: Vec2,
        /// Displacements along and perpendicular to live sketch lines (at most two).
        #[serde(default)]
        directions: [Option<(usize, Vec2)>; 2],
    },
    /// The independent radius of a patterned circle or ellipse follows its seed.
    PatternRadius {
        a: usize,
        b: usize,
    },
    Coincident {
        p: usize,
        q: usize,
    },
    PointOnCurve {
        p: usize,
        c: usize,
    },
    /// Point `p` on curve `c` at `at`, its share (0 to 1) of the curve's length from the curve's
    /// start: a line's first point, an arc's start (counter-clockwise), a circle's point on sketch
    /// +X (counter-clockwise), an ellipse's major-axis end (counter-clockwise), a spline's or a
    /// conic's first point. Divide Curve places its points with it, so they keep equal shares of
    /// the curve's length as the curve changes. The length is measured along the exact curve.
    PointAlong {
        p: usize,
        c: usize,
        at: f64,
    },
    Horizontal {
        l: usize,
    },
    Vertical {
        l: usize,
    },
    HorizontalPoints {
        p: usize,
        q: usize,
    },
    VerticalPoints {
        p: usize,
        q: usize,
    },
    Parallel {
        a: usize,
        b: usize,
    },
    Perpendicular {
        a: usize,
        b: usize,
    },
    Collinear {
        a: usize,
        b: usize,
    },
    Tangent {
        a: usize,
        b: usize,
    },
    Equal {
        a: usize,
        b: usize,
    },
    Concentric {
        a: usize,
        b: usize,
    },
    Midpoint {
        p: usize,
        l: usize,
    },
    Symmetric {
        p: usize,
        q: usize,
        l: usize,
    },
    /// The supporting lines of `a` and `b` mirror about `l`; their endpoints can slide.
    SymmetricLines {
        a: usize,
        b: usize,
        l: usize,
    },
    Fix {
        p: usize,
    },
    /// A pierce (#3599): the point `p` of this sketch is held where the curve `curve` of the
    /// sketch `sketch` crosses the plane of this sketch.
    Pierce {
        /// The point of this sketch the pierce holds.
        p: usize,
        /// The sketch the pierced curve belongs to.
        sketch: u64,
        /// The id of the pierced curve in that sketch.
        curve: String,
        /// The plane of this sketch, in world coordinates: the curve is cut against it.
        plane: Plane,
        /// The pierced curve, in world coordinates: it crosses the plane where it changes
        /// side.
        world: Vec<Vec3>,
    },
    // Dimensions (driving).
    Distance {
        p: usize,
        q: usize,
        value: f64,
    },
    DistanceX {
        p: usize,
        q: usize,
        value: f64,
    },
    DistanceY {
        p: usize,
        q: usize,
        value: f64,
    },
    PointLineDistance {
        p: usize,
        l: usize,
        value: f64,
    },
    /// Distance from line `l` to the edge of circle or arc `c`, along the line's normal: the
    /// gap `|distance from the centre to the line| − radius` while the line misses the circle,
    /// or, `inside`, how far the edge reaches past the line, `radius − |distance|`, while the
    /// line cuts it. Zero is tangency either way. With `far`, the distance from the line to the
    /// far edge of the circle, the side that faces away from the line: `|distance| + radius`
    /// (#26202). An arc is measured to its whole circle.
    LineCircleDistance {
        l: usize,
        c: usize,
        value: f64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        inside: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        far: bool,
    },
    /// Distance from point `p` to the edge of circle or arc `c`, along the radius through the
    /// point: `|p − centre| − radius` while the point is outside the circle or, `inside`, how
    /// far within the edge it lies, `radius − |p − centre|`. Zero puts the point on the circle.
    /// With `far`, the distance to the far edge, across the centre from the point:
    /// `|p − centre| + radius`, whether the point is inside or outside. With a horizontal or
    /// vertical `axis` the same edges are measured along x or y, the offset of the point from
    /// the centre along it standing for `|p − centre|`: to the circle's leftmost or rightmost
    /// point, or its lowest or highest. An arc is measured to its whole circle.
    PointCircleDistance {
        p: usize,
        c: usize,
        value: f64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        inside: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        far: bool,
        #[serde(default, skip_serializing_if = "crate::dims::LinearAxis::is_aligned")]
        axis: crate::dims::LinearAxis,
    },
    /// Distance between the edges of circles or arcs `a` and `b`, along the line through their
    /// centres: the gap between them, how far they overlap, or the narrowest gap between the
    /// inner one and the outer one, as `circles` says ([`TwoCircles`]). Zero is tangency in each
    /// case. `circles` can also take either circle to its far edge, up to the overall extent of
    /// the two. Arcs are measured to their whole circles. With a horizontal or vertical `axis`
    /// the same edges are measured along x or y instead: between the circles' leftmost and
    /// rightmost points, or their lowest and highest, as `circles` takes them at their offset
    /// along that axis.
    CircleCircleDistance {
        a: usize,
        b: usize,
        value: f64,
        #[serde(default, skip_serializing_if = "TwoCircles::is_apart")]
        circles: TwoCircles,
        #[serde(default, skip_serializing_if = "crate::dims::LinearAxis::is_aligned")]
        axis: crate::dims::LinearAxis,
    },
    Length {
        l: usize,
        value: f64,
    },
    /// Signed angle of a line's stored start-to-end direction from sketch +X (radians).
    LineAngle {
        l: usize,
        value: f64,
    },
    /// Signed logical sweep of an arc (radians), preserving clockwise and major arcs.
    ArcSweep {
        c: usize,
        value: f64,
    },
    /// Overall length of a straight slot: cap-centre distance plus both cap radii.
    SlotOverallLength {
        a: usize,
        b: usize,
        value: f64,
    },
    Radius {
        c: usize,
        value: f64,
    },
    Diameter {
        c: usize,
        value: f64,
    },
    /// Angle from line `a` to line `b`, radians, counter-clockwise. With `flip` the angle is
    /// measured to the reversed direction of one line (the constraint holds `value + 180°`), which
    /// lets a dimension pick any of the four angles between two lines.
    Angle {
        a: usize,
        b: usize,
        value: f64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
    },
    /// Curvature continuity (G2) where curves `a` and `b` share an end point: tangent and
    /// equal curvature.
    Smooth {
        a: usize,
        b: usize,
    },
    /// Length along an arc.
    ArcLength {
        c: usize,
        value: f64,
    },
    /// Twice the distance from point `p` to line `l` (a diameter about a centerline).
    LinearDiameter {
        p: usize,
        l: usize,
        value: f64,
    },
    /// Normal distance of an associative offset. Its output id remains stable
    /// when a curved boundary retires a corner; refresh_offsets drives the geometry.
    OffsetDistance {
        output: String,
        value: f64,
        /// Keep the chosen side when the positive driving length is edited.
        #[serde(default)]
        reverse: bool,
    },
    /// The spacing of rectangular pattern `pattern`'s first direction, or with `second` its
    /// second. Driving, it sets the pattern's spacing; driven, the solve finds it.
    PatternSpacing {
        pattern: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        second: bool,
        value: f64,
    },
}

impl ConstraintKind {
    pub fn is_dimension(&self) -> bool {
        self.value().is_some()
    }
    pub fn value(&self) -> Option<f64> {
        use ConstraintKind::*;
        match *self {
            Distance { value, .. }
            | DistanceX { value, .. }
            | DistanceY { value, .. }
            | PointLineDistance { value, .. }
            | LineCircleDistance { value, .. }
            | PointCircleDistance { value, .. }
            | CircleCircleDistance { value, .. }
            | Length { value, .. }
            | LineAngle { value, .. }
            | ArcSweep { value, .. }
            | SlotOverallLength { value, .. }
            | Radius { value, .. }
            | Diameter { value, .. }
            | ArcLength { value, .. }
            | LinearDiameter { value, .. }
            | OffsetDistance { value, .. }
            | PatternSpacing { value, .. }
            | Angle { value, .. } => Some(value),
            _ => None,
        }
    }
    pub fn set_value(&mut self, v: f64) {
        use ConstraintKind::*;
        match self {
            Distance { value, .. }
            | DistanceX { value, .. }
            | DistanceY { value, .. }
            | PointLineDistance { value, .. }
            | LineCircleDistance { value, .. }
            | PointCircleDistance { value, .. }
            | CircleCircleDistance { value, .. }
            | Length { value, .. }
            | LineAngle { value, .. }
            | ArcSweep { value, .. }
            | SlotOverallLength { value, .. }
            | Radius { value, .. }
            | Diameter { value, .. }
            | ArcLength { value, .. }
            | LinearDiameter { value, .. }
            | OffsetDistance { value, .. }
            | PatternSpacing { value, .. }
            | Angle { value, .. } => *value = v,
            _ => {}
        }
    }
    pub fn is_angle(&self) -> bool {
        matches!(self, ConstraintKind::Angle { .. } | ConstraintKind::LineAngle { .. } | ConstraintKind::ArcSweep { .. })
    }
    /// Short type name for listings.
    pub fn name(&self) -> &'static str {
        use ConstraintKind::*;
        match self {
            PatternPoint { .. } | PatternRadius { .. } => "Pattern",
            Coincident { .. } | PointOnCurve { .. } => "Coincident",
            PointAlong { .. } => "PointAlong",
            Horizontal { .. } | HorizontalPoints { .. } => "Horizontal",
            Vertical { .. } | VerticalPoints { .. } => "Vertical",
            Parallel { .. } => "Parallel",
            Perpendicular { .. } => "Perpendicular",
            Collinear { .. } => "Collinear",
            Tangent { .. } => "Tangent",
            Equal { .. } => "Equal",
            Concentric { .. } => "Concentric",
            Midpoint { .. } => "MidPoint",
            Symmetric { .. } | SymmetricLines { .. } => "Symmetry",
            Fix { .. } => "Fix",
            Pierce { .. } => "Pierce",
            Distance { .. }
            | DistanceX { .. }
            | DistanceY { .. }
            | PointLineDistance { .. }
            | LineCircleDistance { .. }
            | PointCircleDistance { .. }
            | CircleCircleDistance { .. }
            | Length { .. }
            | PatternSpacing { .. } => "LinearDimension",
            Radius { .. } => "RadialDimension",
            Diameter { .. } => "DiameterDimension",
            Angle { .. } | LineAngle { .. } | ArcSweep { .. } => "AngularDimension",
            SlotOverallLength { .. } => "LinearDimension",
            Smooth { .. } => "Smooth",
            ArcLength { .. } => "ArcLengthDimension",
            LinearDiameter { .. } => "LinearDiameterDimension",
            OffsetDistance { .. } => "OffsetDimension",
        }
    }
    /// Does the constraint refer to point `p` (by index)?
    pub fn refers_to_point(&self, p: usize) -> bool {
        self.indices().0.contains(&p)
    }
    /// The points and the curves the constraint refers to.
    pub fn indices(&self) -> (Vec<usize>, Vec<usize>) {
        use ConstraintKind::*;
        match *self {
            PatternPoint { p, q, center, directions, .. } => {
                (vec![p, q].into_iter().chain(center).collect(), directions.into_iter().flatten().map(|(l, _)| l).collect())
            }
            PatternRadius { a, b } => (vec![], vec![a, b]),
            Coincident { p, q } | HorizontalPoints { p, q } | VerticalPoints { p, q } => (vec![p, q], vec![]),
            Distance { p, q, .. } | DistanceX { p, q, .. } | DistanceY { p, q, .. } => (vec![p, q], vec![]),
            PointOnCurve { p, c } | PointAlong { p, c, .. } => (vec![p], vec![c]),
            Horizontal { l } | Vertical { l } | Length { l, .. } | LineAngle { l, .. } => (vec![], vec![l]),
            Radius { c, .. } | Diameter { c, .. } | ArcSweep { c, .. } => (vec![], vec![c]),
            Parallel { a, b } | Perpendicular { a, b } | Collinear { a, b } | Tangent { a, b } | Equal { a, b } | Concentric { a, b } => {
                (vec![], vec![a, b])
            }
            Angle { a, b, .. } | SlotOverallLength { a, b, .. } => (vec![], vec![a, b]),
            Midpoint { p, l } | PointLineDistance { p, l, .. } => (vec![p], vec![l]),
            LineCircleDistance { l, c, .. } => (vec![], vec![l, c]),
            PointCircleDistance { p, c, .. } => (vec![p], vec![c]),
            CircleCircleDistance { a, b, .. } => (vec![], vec![a, b]),
            Symmetric { p, q, l } => (vec![p, q], vec![l]),
            SymmetricLines { a, b, l } => (vec![], vec![a, b, l]),
            Fix { p } => (vec![p], vec![]),
            // The pierced curve belongs to another sketch: it has no index here.
            Pierce { p, .. } => (vec![p], vec![]),
            Smooth { a, b } => (vec![], vec![a, b]),
            ArcLength { c, .. } => (vec![], vec![c]),
            LinearDiameter { p, l, .. } => (vec![p], vec![l]),
            OffsetDistance { .. } | PatternSpacing { .. } => (vec![], vec![]),
        }
    }
    /// Renumber the points and curves the constraint refers to; false when one has no new
    /// number (the constraint is then partly renumbered and should be dropped).
    pub fn remap(&mut self, pmap: &dyn Fn(usize) -> Option<usize>, cmap: &dyn Fn(usize) -> Option<usize>) -> bool {
        use ConstraintKind::*;
        let mut ok = true;
        let mut fp = |i: &mut usize| match pmap(*i) {
            Some(n) => *i = n,
            None => ok = false,
        };
        let mut ok2 = true;
        let mut fc = |i: &mut usize| match cmap(*i) {
            Some(n) => *i = n,
            None => ok2 = false,
        };
        match self {
            PatternPoint { p, q, center, directions, .. } => {
                fp(p);
                fp(q);
                if let Some(c) = center {
                    fp(c);
                }
                for (l, _) in directions.iter_mut().flatten() {
                    fc(l);
                }
            }
            PatternRadius { a, b } => {
                fc(a);
                fc(b);
            }
            Coincident { p, q } | HorizontalPoints { p, q } | VerticalPoints { p, q } => {
                fp(p);
                fp(q);
            }
            Distance { p, q, .. } | DistanceX { p, q, .. } | DistanceY { p, q, .. } => {
                fp(p);
                fp(q);
            }
            PointOnCurve { p, c } | PointAlong { p, c, .. } => {
                fp(p);
                fc(c);
            }
            Horizontal { l } | Vertical { l } | Length { l, .. } | LineAngle { l, .. } => fc(l),
            Radius { c, .. } | Diameter { c, .. } | ArcSweep { c, .. } => fc(c),
            Parallel { a, b } | Perpendicular { a, b } | Collinear { a, b } | Tangent { a, b } | Equal { a, b } | Concentric { a, b } => {
                fc(a);
                fc(b);
            }
            Angle { a, b, .. } | SlotOverallLength { a, b, .. } => {
                fc(a);
                fc(b);
            }
            Midpoint { p, l } | PointLineDistance { p, l, .. } => {
                fp(p);
                fc(l);
            }
            LineCircleDistance { l, c, .. } => {
                fc(l);
                fc(c);
            }
            PointCircleDistance { p, c, .. } => {
                fp(p);
                fc(c);
            }
            CircleCircleDistance { a, b, .. } => {
                fc(a);
                fc(b);
            }
            Symmetric { p, q, l } => {
                fp(p);
                fp(q);
                fc(l);
            }
            SymmetricLines { a, b, l } => {
                fc(a);
                fc(b);
                fc(l);
            }
            Fix { p } => fp(p),
            // Only the point of this sketch is renumbered; the pierced curve is another
            // sketch's, named by id.
            Pierce { p, .. } => fp(p),
            Smooth { a, b } => {
                fc(a);
                fc(b);
            }
            ArcLength { c, .. } => fc(c),
            LinearDiameter { p, l, .. } => {
                fp(p);
                fc(l);
            }
            OffsetDistance { .. } | PatternSpacing { .. } => {}
        }
        ok && ok2
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Constraint {
    pub id: String,
    #[serde(flatten)]
    pub kind: ConstraintKind,
    /// For dimensions: the model parameter that drives the value (e.g. `d1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    /// A driven (reference) dimension: it measures, it does not constrain.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub driven: bool,
    /// For a driven dimension: the read-only parameter name exposing its measured value (#14426).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driven_param: Option<String>,
    /// For dimensions: where the value text was placed, relative to the dimension's frame
    /// (see [`crate::dim_frame`]); None for the default place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Vec2>,
    /// For dimensions: its tolerance (RFC 0025, §4.3), in internal units (mm, or radians for an
    /// angle), the same record a drawing dimension keeps. Drawings that bring the dimension in
    /// show it from RFC 0025's S2 on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerance: Option<crate::DimensionTolerance>,
    /// For dimensions: normal, auxiliary (in parentheses) or exact (basic, in a box).
    #[serde(default, skip_serializing_if = "crate::DimensionRole::is_normal")]
    pub role: crate::DimensionRole,
    /// For dimensions: how many like features it measures (`4×`); none for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

/// How a sketch is shown and drawn in (the Sketch Palette options kept with the sketch). Every
/// flag is off by default, so a sketch shows everything, with grid and snap.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SketchView {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_profile: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_points: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_dimensions: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_constraints: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_projected: bool,
    /// Construction geometry (the `construction` line type) is not drawn and cannot be picked.
    /// Centerlines are a line type of their own and keep showing; projected construction
    /// geometry belongs to `hide_projected`, the way its colour already says it does.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_construction: bool,
    /// Hide the construction sides of spline control polygons.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_control_polygons: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_grid: bool,
    /// Clicks don't snap to the grid.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_snap: bool,
    /// Cut away the model in front of the sketch plane while editing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub slice: bool,
    /// 3D sketch: drawing may leave the sketch plane.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub three_d: bool,
    /// The sketch was started by 3D Sketch, with no plane chosen: its plane is only a frame, and a
    /// 3D tool's click in empty space lands on the frame plane facing the view (#19426). A sketch
    /// on a picked plane, with 3D turned on afterwards, keeps that plane for its clicks. Only the
    /// app's tools read it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_plane_chosen: bool,
    /// The sketch's own colour, as red, green and blue (#18115). While the sketch is not being
    /// edited, its finished curves take it in the view and its icon is drawn in it; projected,
    /// lost, construction, centreline and locked curves keep their theme colours. None: the
    /// theme's colours. Only display reads it: evaluation leaves it out of the sketch's
    /// fingerprint, so a new colour rebuilds nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
}

/// Where a sketch's 2D geometry lies for its 3D curves ([`Sketch::frame`]): derived from the
/// model each time the sketch's links are refreshed, so two sketches compare equal whatever it is.
#[derive(Clone, Copy, Debug, Default)]
pub struct SketchFrame(pub Option<cad_values::Plane>);

impl PartialEq for SketchFrame {
    fn eq(&self, _: &SketchFrame) -> bool {
        true
    }
}

/// A sketch array shared by unchanged document and undo snapshots.
/// Mutable access detaches the array, preserving independent sketch edits.
#[cfg_attr(not(test), derive(Clone))]
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SharedVec<T>(std::sync::Arc<Vec<T>>);

/// Counted in this crate's tests: a copy of a sketch is two of these (its points and its curves).
#[cfg(test)]
impl<T: Clone> Clone for SharedVec<T> {
    fn clone(&self) -> Self {
        crate::tests::count_array_copy();
        Self(self.0.clone())
    }
}

impl<T: PartialEq> PartialEq<SharedVec<T>> for [T] {
    fn eq(&self, other: &SharedVec<T>) -> bool {
        self == other.as_slice()
    }
}

impl<T: PartialEq> PartialEq<[T]> for SharedVec<T> {
    fn eq(&self, other: &[T]) -> bool {
        self.as_slice() == other
    }
}

impl<T> Default for SharedVec<T> {
    fn default() -> Self {
        Self(Vec::new().into())
    }
}

impl<T> From<Vec<T>> for SharedVec<T> {
    fn from(values: Vec<T>) -> Self {
        Self(values.into())
    }
}

impl<T> FromIterator<T> for SharedVec<T> {
    fn from_iter<I: IntoIterator<Item = T>>(values: I) -> Self {
        Self(values.into_iter().collect::<Vec<_>>().into())
    }
}

impl<T> std::ops::Deref for SharedVec<T> {
    type Target = Vec<T>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T: Clone> std::ops::DerefMut for SharedVec<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        std::sync::Arc::make_mut(&mut self.0)
    }
}

impl<T: Clone> IntoIterator for SharedVec<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        std::sync::Arc::unwrap_or_clone(self.0).into_iter()
    }
}

impl<'a, T> IntoIterator for &'a SharedVec<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, T: Clone> IntoIterator for &'a mut SharedVec<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

#[derive(Deserialize)]
struct SketchWire {
    points: Vec<SPoint>,
    #[serde(deserialize_with = "deserialize_sketch_curves")]
    curves: Vec<Curve>,
    constraints: Vec<Constraint>,
    #[serde(default)]
    patterns: Vec<crate::pattern::SketchPattern>,
    #[serde(default)]
    groups: Vec<crate::group::SketchGroup>,
    #[serde(default)]
    links: Vec<crate::link::Link>,
    #[serde(default)]
    offsets: Vec<crate::offset::OffsetChain>,
    #[serde(default)]
    freeform_offsets: Vec<crate::freeform_offset::FreeformOffset>,
    #[serde(default)]
    freeform_chain_offsets: Vec<crate::freeform_offset::FreeformChainOffset>,
    #[serde(default)]
    wires: Vec<crate::wire::Wire>,
    #[serde(default)]
    wire_constraints: Vec<crate::wire_solve::WireConstraint>,
    #[serde(default)]
    wires_joined: bool,
    #[serde(default)]
    plane_translation: Option<Vec3>,
    #[serde(default, with = "crate::equation::saved_equations")]
    equations: Vec<crate::equation::EquationCurve>,
    #[serde(default)]
    counters: std::collections::BTreeMap<String, u64>,
    #[serde(default)]
    diametral_tapers: std::collections::BTreeSet<String>,
    #[serde(default)]
    view: SketchView,
}

/// A 2D sketch. Point 0 is always the fixed sketch origin (id `origin`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "SketchWire")]
pub struct Sketch {
    pub points: SharedVec<SPoint>,
    pub curves: SharedVec<Curve>,
    pub constraints: Vec<Constraint>,
    /// Editable sketch patterns; their relations are ordinary solver constraints.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patterns: Vec<crate::pattern::SketchPattern>,
    /// Sets of curves that keep their shape; their rows are solved with the curves' own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<crate::group::SketchGroup>,
    /// Links to geometry outside the sketch (projections, intersections, includes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<crate::link::Link>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offsets: Vec<crate::offset::OffsetChain>,
    /// New certified normal offsets; legacy sampled output splines remain independent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub freeform_offsets: Vec<crate::freeform_offset::FreeformOffset>,
    /// Trimmed offsets of chains that include a free-form curve: ordinary curves rebuilt
    /// from their sources when the distance that drives them changes (#12294).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub freeform_chain_offsets: Vec<crate::freeform_offset::FreeformChainOffset>,
    /// 3D curves (world coordinates) carried by the sketch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wires: Vec<crate::wire::Wire>,
    /// Constraints among the drawn 3D curves' fit points, solved after the planar sketch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wire_constraints: Vec<crate::wire_solve::WireConstraint>,
    /// The drawn 3D curves that met were joined (once, at the sketch's first 3D constraint or
    /// the first curve drawn after it could take one): later edits join only new curves, so a
    /// joint deleted stays deleted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wires_joined: bool,
    /// Translation of this sketch from its construction plane, in the sketch component's
    /// coordinates. A paste can request this independently of the plane's captured placement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane_translation: Option<Vec3>,
    /// The plane the 2D geometry lies on, in the drawn 3D curves' component coordinates, as the
    /// document last resolved it (#10616): a 3D point on a 2D point or curve is placed through it.
    /// Not saved; set when the sketch's links are refreshed.
    #[serde(skip)]
    pub frame: SketchFrame,
    /// Curves drawn from formulas (#8352): the fit point splines they place, with their formulas.
    #[serde(default, skip_serializing_if = "Vec::is_empty", with = "crate::equation::saved_equations")]
    pub equations: Vec<crate::equation::EquationCurve>,
    /// Next number per id prefix (`l` → l1, l2…).
    #[serde(default)]
    counters: std::collections::BTreeMap<String, u64>,
    /// Points, by id, that a rebuilt offset's curve no longer uses, until
    /// [`Sketch::drop_offset_leftovers`] removes them. Not saved.
    #[serde(skip)]
    pub(crate) offset_leftovers: std::collections::BTreeSet<String>,
    /// IDs of angles entered as diameter ratios. Their parameters are ordinary angle
    /// formulas, so this display choice has no effect on solving or its fingerprint.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub diametral_tapers: std::collections::BTreeSet<String>,
    /// Display options (Sketch Palette).
    #[serde(default, skip_serializing_if = "is_default_view")]
    pub view: SketchView,
}

impl TryFrom<SketchWire> for Sketch {
    type Error = String;

    fn try_from(wire: SketchWire) -> std::result::Result<Self, Self::Error> {
        let mut sketch = Self {
            points: wire.points.into(),
            curves: wire.curves.into(),
            constraints: wire.constraints,
            patterns: wire.patterns,
            groups: wire.groups,
            links: wire.links,
            offsets: wire.offsets,
            freeform_offsets: wire.freeform_offsets,
            freeform_chain_offsets: wire.freeform_chain_offsets,
            wires: wire.wires,
            wire_constraints: wire.wire_constraints,
            wires_joined: wire.wires_joined,
            plane_translation: wire.plane_translation,
            frame: SketchFrame(None),
            equations: wire.equations,
            counters: wire.counters,
            offset_leftovers: Default::default(),
            diametral_tapers: wire.diametral_tapers,
            view: wire.view,
        };
        let missing_rows: Vec<usize> = sketch
            .curves
            .iter()
            .enumerate()
            .filter_map(|(index, curve)| match &curve.kind {
                CurveKind::Spline { control: false, handles, .. } if handles.is_empty() && curve.is_polynomial_fit_point_spline() => Some(index),
                _ => None,
            })
            .collect();
        for curve in missing_rows {
            sketch.add_spline_derivative_rows_in_place(curve, None).map_err(|error| error.to_string())?;
        }
        Ok(sketch)
    }
}

impl Sketch {
    /// Everything of the sketch a numerical solve's residuals can read besides its constraints
    /// (which a solve reads through its residual blocks, with the values it is solving for), as
    /// text that tells any two such states apart: for remembering the solver's runs
    /// (`solver::lm_memo`). Every field is named, so a new one has to be decided on here.
    pub(crate) fn solve_fingerprint(&self) -> String {
        let Sketch {
            points,
            curves,
            constraints: _,
            patterns,
            groups,
            links,
            offsets,
            freeform_offsets,
            freeform_chain_offsets,
            wires,
            wire_constraints,
            wires_joined,
            plane_translation: _, // Already included in the resolved frame.
            equations,
            counters: _,
            offset_leftovers: _,
            diametral_tapers: _,
            view: _,
            frame,
        } = self;
        format!(
            "{points:?}{curves:?}{patterns:?}{groups:?}{links:?}{offsets:?}{freeform_offsets:?}{freeform_chain_offsets:?}{wires:?}{wire_constraints:?}{wires_joined:?}{equations:?}{frame:?}"
        )
    }
}

fn is_default_view(v: &SketchView) -> bool {
    *v == SketchView::default()
}

/// Where a sketch's points, curves and links end, with its id counters ([`Sketch::added_mark`]):
/// what [`Sketch::drop_added`] takes the sketch back to.
#[derive(Clone, Debug)]
pub struct AddedMark {
    points: usize,
    curves: usize,
    links: usize,
    counters: std::collections::BTreeMap<String, u64>,
}

impl Default for Sketch {
    fn default() -> Self {
        Sketch::new()
    }
}

impl Sketch {
    /// Bodies read by projected geometry and by 3D constraints held to model faces.
    pub fn linked_bodies(&self) -> Vec<&str> {
        self.links
            .iter()
            .flat_map(|link| link.source.bodies())
            .chain(self.wire_constraints.iter().filter_map(|c| c.kind.model_plane()).flat_map(|plane| plane.source.bodies()))
            .collect()
    }

    pub fn new() -> Self {
        Sketch {
            points: vec![SPoint { id: "origin".into(), pos: Vec2::ZERO, fixed: true, link: None, exprs: None, construction: false }].into(),
            curves: SharedVec::default(),
            constraints: Vec::new(),
            patterns: Vec::new(),
            groups: Vec::new(),
            links: Vec::new(),
            offsets: Vec::new(),
            freeform_offsets: Vec::new(),
            freeform_chain_offsets: Vec::new(),
            wires: Vec::new(),
            wire_constraints: Vec::new(),
            wires_joined: false,
            plane_translation: None,
            frame: SketchFrame(None),
            equations: Vec::new(),
            counters: Default::default(),
            offset_leftovers: Default::default(),
            diametral_tapers: Default::default(),
            view: SketchView::default(),
        }
    }

    /// Forget the id counters a fingerprint must not see: they advance with every id made,
    /// including ones since deleted. The document keeps them; only a copy about to be hashed
    /// calls this. The display options stay, because `three_d` and the `hide_*` flags change
    /// what the evaluated sketch does.
    pub fn clear_id_counters(&mut self) {
        self.counters.clear();
    }

    /// Where the points, curves and links end now, and the id counters: see
    /// [`Sketch::drop_added`].
    pub fn added_mark(&self) -> AddedMark {
        AddedMark { points: self.points.len(), curves: self.curves.len(), links: self.links.len(), counters: self.counters.clone() }
    }

    /// Drop the points, curves and links added after `mark` and put the id counters back, so a
    /// link that failed partway ([`Sketch::add_link`] only appends) leaves nothing behind. A
    /// list no longer than at `mark` is not touched, so a sketch still sharing it isn't copied.
    pub fn drop_added(&mut self, mark: AddedMark) {
        if self.points.len() > mark.points {
            self.points.truncate(mark.points);
        }
        if self.curves.len() > mark.curves {
            self.curves.truncate(mark.curves);
        }
        self.links.truncate(mark.links);
        self.counters = mark.counters;
        // A dropped point's id can be given again.
        if !self.offset_leftovers.is_empty() {
            let points = &self.points;
            self.offset_leftovers.retain(|id| points.iter().any(|p| p.id == *id));
        }
    }

    /// A new unused id with the given prefix (`l` → `l3`).
    pub fn fresh(&mut self, prefix: &str) -> Result<String> {
        self.next_id(prefix, None)
    }

    /// Reserve many identities with the same counters as `fresh`, indexing taken ids once.
    pub fn fresh_ids_on_load(&mut self, prefix: &str, count: usize) -> Result<Vec<String>> {
        let mut taken: HashSet<String> = self.all_ids().map(str::to_owned).collect();
        let mut ids = Vec::new();
        for _ in 0..count {
            let id = self.next_id(prefix, Some(&taken))?;
            taken.insert(id.clone());
            ids.push(id);
        }
        Ok(ids)
    }

    /// Remove damaged guides in one pass, preserving constraints on surviving curves.
    pub fn drop_guides_on_load(&mut self, which: &[usize]) {
        self.drop_curves(which);
    }

    /// [`Sketch::fresh`], asking `taken` (every id the sketch holds, kept by a [`SketchBatch`])
    /// instead of searching the sketch when given: the same id either way.
    fn next_id(&mut self, prefix: &str, taken: Option<&HashSet<String>>) -> Result<String> {
        let mut n = self.counters.get(prefix).copied().unwrap_or(0);
        n = n.checked_add(1).ok_or_else(|| SketchError::Invalid("sketch identity counter exhausted".into()))?;
        let first = format!("{prefix}{n}");
        if !taken.map_or_else(|| self.id_taken(&first), |t| t.contains(&first)) {
            self.counters.insert(prefix.to_string(), n);
            return Ok(first);
        }
        let budget = self
            .points
            .len()
            .saturating_add(self.curves.len())
            .saturating_add(self.constraints.len())
            .saturating_add(self.patterns.len())
            .saturating_add(self.groups.len())
            .saturating_add(self.links.len())
            .saturating_add(self.wires.len())
            .saturating_add(self.wire_constraints.len())
            .saturating_add(
                self.offsets.iter().filter_map(|r| r.topology.as_ref()).fold(0usize, |n, r| n.saturating_add(r.roles.len()).saturating_add(1)),
            )
            .saturating_add(1);
        // A damaged counter may start before a long occupied prefix. Index
        // reservations once so probing that prefix cannot rescan all geometry
        // for each candidate ID.
        let indexed;
        let taken = match taken {
            Some(t) => t,
            None => {
                indexed = self.all_ids().map(str::to_owned).collect::<HashSet<String>>();
                &indexed
            }
        };
        for _ in 0..budget.saturating_sub(1) {
            n = n.checked_add(1).ok_or_else(|| SketchError::Invalid("sketch identity counter exhausted".into()))?;
            let id = format!("{prefix}{n}");
            if !taken.contains(&id) {
                self.counters.insert(prefix.to_string(), n);
                return Ok(id);
            }
        }
        Err(SketchError::TooLarge)
    }

    /// Every id the sketch holds: its points, curves, constraints, patterns, links, wires and
    /// their 3D constraints, and offset topologies with their outputs (what
    /// [`Sketch::id_taken`] searches).
    fn all_ids(&self) -> impl Iterator<Item = &str> {
        self.points
            .iter()
            .map(|p| p.id.as_str())
            .chain(self.curves.iter().map(|c| c.id.as_str()))
            .chain(self.constraints.iter().map(|c| c.id.as_str()))
            .chain(self.patterns.iter().map(|p| p.id.as_str()))
            .chain(self.groups.iter().map(|b| b.id.as_str()))
            .chain(self.links.iter().map(|l| l.id.as_str()))
            .chain(self.wires.iter().map(|w| w.id.as_str()))
            .chain(self.wire_constraints.iter().map(|c| c.id.as_str()))
            .chain(
                self.offsets
                    .iter()
                    .filter_map(|r| r.topology.as_ref())
                    .flat_map(|t| std::iter::once(t.id.as_str()).chain(t.roles.iter().map(|r| r.output.as_str()))),
            )
    }

    /// Adds many points and curves without searching the sketch for each new id: see
    /// [`SketchBatch`].
    pub fn batch(&mut self) -> SketchBatch<'_> {
        let taken = self.all_ids().map(str::to_owned).collect();
        SketchBatch { sketch: self, taken, same: None }
    }
    pub(crate) fn id_taken(&self, id: &str) -> bool {
        #[cfg(test)]
        crate::tests::count_id_scan();
        self.points.iter().any(|p| p.id == id)
            || self.curves.iter().any(|c| c.id == id)
            || self.constraints.iter().any(|c| c.id == id)
            || self.patterns.iter().any(|p| p.id == id)
            || self.groups.iter().any(|b| b.id == id)
            || self.links.iter().any(|l| l.id == id)
            || self.wires.iter().any(|w| w.id == id)
            || self.wire_constraints.iter().any(|c| c.id == id)
            || self.offsets.iter().filter_map(|r| r.topology.as_ref()).any(|r| r.id == id || r.roles.iter().any(|role| role.output == id))
    }

    pub fn point_index(&self, id: &str) -> Option<usize> {
        #[cfg(test)]
        crate::tests::count_id_search();
        self.points.iter().position(|p| p.id == id)
    }
    pub fn curve_index(&self, id: &str) -> Option<usize> {
        #[cfg(test)]
        crate::tests::count_id_search();
        self.curves.iter().position(|c| c.id == id)
    }
    pub fn point(&self, i: usize) -> Option<Vec2> {
        self.points.get(i).map(|p| p.pos)
    }

    pub(crate) fn check_pos(p: Vec2) -> Result<Vec2> {
        if in_range(p) {
            Ok(p)
        } else if p.is_finite() {
            Err(SketchError::Invalid(format!("the point {:?} is outside the range of a sketch (±{MAX_COORD} mm)", [p.x, p.y])))
        } else {
            Err(SketchError::Invalid("a point of a sketch must have finite coordinates".into()))
        }
    }

    /// Add a free point (or reuse an existing one within `merge_tol` of `p` when `merge_tol > 0`).
    pub fn add_point(&mut self, p: Vec2, id: Option<&str>) -> Result<usize> {
        self.add_point_with(p, id, None)
    }

    /// [`Sketch::add_point`], with the ids a [`SketchBatch`] keeps when given.
    fn add_point_with(&mut self, p: Vec2, id: Option<&str>, taken: Option<&HashSet<String>>) -> Result<usize> {
        let p = Self::check_pos(p)?;
        if self.points.len() >= crate::limits::max_points() {
            return Err(SketchError::TooLarge);
        }
        let id = self.new_id(id, "p", taken)?;
        self.points.push(SPoint { id, pos: p, fixed: false, link: None, exprs: None, construction: false });
        Ok(self.points.len() - 1)
    }

    /// The id of a curve about to be added, refused once the sketch holds the most curves it
    /// may ([`crate::limits::max_curves`]; past the ceiling a design file is not opened).
    /// `taken`: as [`Sketch::new_id`].
    pub(crate) fn curve_id(&mut self, id: Option<&str>, prefix: &str, taken: Option<&HashSet<String>>) -> Result<String> {
        self.curve_room()?;
        self.new_id(id, prefix, taken)
    }

    /// Room for one more curve under the limit in force.
    fn curve_room(&self) -> Result<()> {
        if self.curves.len() >= crate::limits::max_curves() {
            return Err(SketchError::TooLarge);
        }
        Ok(())
    }

    /// The id a new entity gets: `id` if it is free, else a fresh one with `prefix`. `taken`, when
    /// given, holds every id the sketch has (a [`SketchBatch`]'s).
    pub(crate) fn new_id(&mut self, id: Option<&str>, prefix: &str, taken: Option<&HashSet<String>>) -> Result<String> {
        match id {
            Some(i) if taken.map_or_else(|| self.id_taken(i), |t| t.contains(i)) => Err(SketchError::Duplicate(i.into())),
            Some("") => Err(SketchError::Invalid("empty id".into())),
            Some(i) => Ok(i.into()),
            None => self.next_id(prefix, taken),
        }
    }

    /// Endpoint ids of a curve's own points: `<curve>.start`, `.end`, `.center`. `taken`, when
    /// given, holds every id the sketch has (a [`SketchBatch`]'s) and gets the new point's.
    fn own_point(&mut self, curve: &str, role: &str, p: Vec2, taken: Option<&mut HashSet<String>>) -> Result<usize> {
        let id = format!("{curve}.{role}");
        let free = !taken.as_deref().map_or_else(|| self.id_taken(&id), |t| t.contains(&id));
        let i = self.add_point_with(p, free.then_some(id.as_str()), taken.as_deref())?;
        if let (Some(t), Some(p)) = (taken, self.points.get(i)) {
            t.insert(p.id.clone());
        }
        Ok(i)
    }

    /// Line between existing points `a` and `b`.
    pub fn add_line_pts(&mut self, a: usize, b: usize, id: Option<&str>) -> Result<usize> {
        self.add_line_pts_with(a, b, id, None)
    }

    /// [`Sketch::add_line_pts`]; `taken` as in [`Sketch::own_point`].
    fn add_line_pts_with(&mut self, a: usize, b: usize, id: Option<&str>, taken: Option<&mut HashSet<String>>) -> Result<usize> {
        if a >= self.points.len() || b >= self.points.len() || a == b {
            return Err(SketchError::Invalid("line needs two distinct points".into()));
        }
        let id = self.curve_id(id, "l", taken.as_deref())?;
        if let Some(t) = taken {
            t.insert(id.clone());
        }
        self.curves.push(Curve {
            id,
            kind: CurveKind::Line { a, b },
            construction: false,
            reversed: false,
            link: None,
            centerline: false,
            fixed: false,
            infinite: false,
            spline_handle_of: None,
            spline_control_polygon_of: None,
            differentiability: None,
            fit_parameters: None,
            cut_from: None,
        });
        Ok(self.curves.len() - 1)
    }

    /// Line from `p0` to `p1`, reusing given point indices when provided.
    pub fn add_line(&mut self, p0: Vec2, p1: Vec2, a: Option<usize>, b: Option<usize>, id: Option<&str>) -> Result<usize> {
        self.add_line_with(p0, p1, a, b, id, None)
    }

    /// [`Sketch::add_line`]; `taken` as in [`Sketch::own_point`], kept up to date with each id
    /// made here as its entity joins the sketch.
    fn add_line_with(
        &mut self,
        p0: Vec2,
        p1: Vec2,
        a: Option<usize>,
        b: Option<usize>,
        id: Option<&str>,
        mut taken: Option<&mut HashSet<String>>,
    ) -> Result<usize> {
        Self::check_pos(p0)?;
        Self::check_pos(p1)?;
        let id = self.curve_id(id, "l", taken.as_deref())?;
        let a = match a {
            Some(i) if i < self.points.len() => i,
            _ => self.own_point(&id, "start", p0, taken.as_deref_mut())?,
        };
        let b = match b {
            Some(i) if i < self.points.len() && i != a => i,
            _ => self.own_point(&id, "end", p1, taken.as_deref_mut())?,
        };
        self.add_line_pts_with(a, b, Some(&id), taken)
    }

    pub fn add_circle(&mut self, center: Vec2, r: f64, c: Option<usize>, id: Option<&str>) -> Result<usize> {
        if !radius_in_range(r) {
            return Err(SketchError::Invalid(format!("radius {r}")));
        }
        let id = self.curve_id(id, "c", None)?;
        let c = match c {
            Some(i) if i < self.points.len() => i,
            _ => self.own_point(&id, "center", center, None)?,
        };
        self.curves.push(Curve {
            id,
            kind: CurveKind::Circle { c, r },
            construction: false,
            reversed: false,
            link: None,
            centerline: false,
            fixed: false,
            infinite: false,
            spline_handle_of: None,
            spline_control_polygon_of: None,
            differentiability: None,
            fit_parameters: None,
            cut_from: None,
        });
        Ok(self.curves.len() - 1)
    }

    /// Counter-clockwise arc around `center` from `p0` to `p1` (the end point is projected onto
    /// the circle through `p0`).
    pub fn add_arc(&mut self, center: Vec2, p0: Vec2, p1: Vec2, pts: [Option<usize>; 3], id: Option<&str>) -> Result<usize> {
        let r = center.dist(p0);
        if !radius_in_range(r) {
            return Err(SketchError::Invalid("degenerate arc".into()));
        }
        let p1 = center + (p1 - center).normalized().ok_or_else(|| SketchError::Invalid("degenerate arc".into()))? * r;
        let id = self.curve_id(id, "a", None)?;
        let n = self.points.len();
        let c = match pts[0] {
            Some(i) if i < n => i,
            _ => self.own_point(&id, "center", center, None)?,
        };
        let a = match pts[1] {
            Some(i) if i < n => i,
            _ => self.own_point(&id, "start", p0, None)?,
        };
        let b = match pts[2] {
            Some(i) if i < n && i != a => i,
            _ => self.own_point(&id, "end", p1, None)?,
        };
        self.curves.push(Curve {
            id,
            kind: CurveKind::Arc { c, a, b },
            construction: false,
            reversed: false,
            link: None,
            centerline: false,
            fixed: false,
            infinite: false,
            spline_handle_of: None,
            spline_control_polygon_of: None,
            differentiability: None,
            fit_parameters: None,
            cut_from: None,
        });
        Ok(self.curves.len() - 1)
    }

    pub fn add_constraint(&mut self, kind: ConstraintKind, param: Option<String>) -> Result<String> {
        self.validate(&kind)?;
        if let Some(same) = self.same_constraint(&kind) {
            return Ok(same.to_string());
        }
        self.push_constraint(kind, param, None)
    }

    /// The rest of [`Sketch::add_constraint`] once `kind` is valid and new: the limit, then the
    /// id, asking `taken` when a [`SketchBatch`] gives it.
    fn push_constraint(&mut self, kind: ConstraintKind, param: Option<String>, taken: Option<&HashSet<String>>) -> Result<String> {
        if self.constraints.len() >= crate::limits::max_constraints() {
            return Err(SketchError::TooLarge);
        }
        let id = self.next_id("k", taken)?;
        self.constraints.push(Constraint {
            id: id.clone(),
            kind,
            param,
            driven: false,
            driven_param: None,
            text: None,
            tolerance: None,
            role: Default::default(),
            count: None,
        });
        Ok(id)
    }

    /// The id of a geometric (not dimensional) constraint that already says what `kind` says: the
    /// same kind on the same entities, in either order where the order doesn't matter.
    pub fn same_constraint(&self, kind: &ConstraintKind) -> Option<&str> {
        use ConstraintKind::*;
        #[cfg(test)]
        crate::tests::count_constraint_scan();
        // A pierce names a curve of another sketch by id, so its identity is not a pair of
        // indices: the same point pierced by the same curve of the same sketch.
        if let Pierce { p, sketch, curve, .. } = kind {
            return self
                .constraints
                .iter()
                .find(|c| matches!(&c.kind, Pierce { p: q, sketch: s, curve: k, .. } if q == p && s == sketch && k == curve))
                .map(|c| c.id.as_str());
        }
        let want = same_key(kind)?;
        self.constraints.iter().find(|c| same_key(&c.kind) == Some(want)).map(|c| c.id.as_str())
    }

    /// The meeting end points `(end_of_a, end_of_b)` of two distinct open curves `a` and `b` for a
    /// [`ConstraintKind::Smooth`] constraint: the same point index, two end points linked by a
    /// `Coincident` constraint (e.g. a spline end tied to a projected curve's end), or two end
    /// points already at the same position within 1e-6 mm.
    pub fn smooth_ends(&self, a: usize, b: usize) -> Option<(usize, usize)> {
        if a == b {
            return None;
        }
        let (a0, a1) = self.curves.get(a)?.kind.ends()?;
        let (b0, b1) = self.curves.get(b)?.kind.ends()?;
        for pa in [a0, a1] {
            for pb in [b0, b1] {
                if pa == pb {
                    return Some((pa, pb));
                }
            }
        }
        for pa in [a0, a1] {
            for pb in [b0, b1] {
                let linked = self
                    .constraints
                    .iter()
                    .any(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if (p == pa && q == pb) || (p == pb && q == pa)));
                if linked {
                    return Some((pa, pb));
                }
            }
        }
        for pa in [a0, a1] {
            let Some(qa) = self.point(pa) else { continue };
            for pb in [b0, b1] {
                if self.point(pb).is_some_and(|qb| qa.dist(qb) < 1e-6) {
                    return Some((pa, pb));
                }
            }
        }
        None
    }

    /// Curve `start` with every drawn curve that carries it on smoothly, in both directions: each
    /// ends where the one before does, turning no more than `tolerance` radians there.
    /// Construction curves are left out, and the chain stops where two curves both carry it on.
    /// `start` comes first; a closed or unknown curve is a chain of its own.
    pub fn tangent_chain(&self, start: usize, tolerance: f64) -> Vec<usize> {
        // the way out of curve `c` past its end point `p`
        let way_out = |c: usize, p: usize| -> Option<Vec2> {
            let segs = self.exact_segs(c).unwrap_or_else(|| self.segs(c));
            let (head, tail, at) = (segs.first()?, segs.last()?, self.point(p)?);
            let way = if tail.end().dist(at) < head.start().dist(at) { tail.end_tangent() } else { -head.start_tangent() };
            way.normalized()
        };
        let mut chain = vec![start];
        let Some((a, b)) = self.curves.get(start).and_then(|c| c.kind.ends()) else { return chain };
        for first in [a, b] {
            let (mut on, mut end) = (start, first);
            while let Some(out) = way_out(on, end) {
                // each curve that leaves this end the same way: itself, and its far end
                let carries_on = |(c, curve): (usize, &Curve)| -> Option<(usize, usize)> {
                    let (p, q) = curve.kind.ends().filter(|_| !curve.construction && !chain.contains(&c))?;
                    let [joint, far] = if self.same_place(p, end) { [p, q] } else { [q, p] };
                    (self.same_place(joint, end) && out.dot(-way_out(c, joint)?) >= tolerance.det_cos()).then_some((c, far))
                };
                let next: Vec<(usize, usize)> = self.curves.iter().enumerate().filter_map(carries_on).collect();
                let [(c, far)] = next[..] else { break };
                chain.push(c);
                (on, end) = (c, far);
            }
        }
        chain
    }

    /// Whether points `p` and `q` lie on each other.
    fn same_place(&self, p: usize, q: usize) -> bool {
        p == q || self.point(p).zip(self.point(q)).is_some_and(|(a, b)| a.dist(b) < 1e-6)
    }

    /// Check indices and entity kinds of a constraint.
    pub fn validate(&self, k: &ConstraintKind) -> Result<()> {
        use ConstraintKind::*;
        let (ps, cs) = k.indices();
        for p in &ps {
            if *p >= self.points.len() {
                return Err(SketchError::Unknown(format!("point #{p}")));
            }
        }
        for c in &cs {
            if *c >= self.curves.len() {
                return Err(SketchError::Unknown(format!("curve #{c}")));
            }
        }
        let is_line = |i: usize| matches!(self.curves.get(i).map(|c| &c.kind), Some(CurveKind::Line { .. }));
        let is_round = |i: usize| matches!(self.curves.get(i).map(|c| &c.kind), Some(CurveKind::Circle { .. } | CurveKind::Arc { .. }));
        let name = |i: usize| self.curves.get(i).map(|c| c.id.clone()).unwrap_or_default();
        let need_line = |i: usize| if is_line(i) { Ok(()) } else { Err(SketchError::WrongKind(name(i), "needs a line".into())) };
        let need_round = |i: usize| if is_round(i) { Ok(()) } else { Err(SketchError::WrongKind(name(i), "needs a circle or arc".into())) };
        match *k {
            PatternPoint { p, q, angle, offset, directions, .. } => {
                for (l, distance) in directions.into_iter().flatten() {
                    need_line(l)?;
                    if !distance.x.is_finite() || !distance.y.is_finite() || distance.x.abs() > MAX_COORD || distance.y.abs() > MAX_COORD {
                        return Err(SketchError::Invalid("invalid pattern direction displacement".into()));
                    }
                }
                if p == q
                    || !angle.is_finite()
                    || angle.abs() > std::f64::consts::TAU
                    || !offset.x.is_finite()
                    || !offset.y.is_finite()
                    || offset.x.abs() > MAX_COORD
                    || offset.y.abs() > MAX_COORD
                {
                    return Err(SketchError::Invalid("invalid pattern transform".into()));
                }
            }
            PatternRadius { a, b } => {
                let independent_radius =
                    |c: usize| matches!(self.curves.get(c).map(|c| &c.kind), Some(CurveKind::Circle { .. } | CurveKind::Ellipse { .. }));
                if a == b || !independent_radius(a) || !independent_radius(b) {
                    return Err(SketchError::Invalid("pattern radius needs two circles or ellipses".into()));
                }
            }
            Horizontal { l }
            | Vertical { l }
            | Length { l, .. }
            | LineAngle { l, .. }
            | Symmetric { l, .. }
            | PointLineDistance { l, .. }
            | LinearDiameter { l, .. } => need_line(l)?,
            // The middle of a line is its ends' mean; the middle of an arc is halfway along it.
            Midpoint { l, .. } if !matches!(self.curves.get(l).map(|c| &c.kind), Some(CurveKind::Line { .. } | CurveKind::Arc { .. })) => {
                return Err(SketchError::WrongKind(name(l), "needs a line or an arc".into()));
            }
            SymmetricLines { a, b, l } => {
                if a == b || a == l || b == l {
                    return Err(SketchError::Invalid("line symmetry needs three distinct lines".into()));
                }
                for i in [a, b, l] {
                    need_line(i)?;
                    let ends = self.curves.get(i).and_then(|c| c.kind.ends());
                    let direction = ends.and_then(|(p, q)| (self.point(q)? - self.point(p)?).normalized());
                    if direction.is_none() {
                        return Err(SketchError::Invalid(format!("line symmetry needs a nonzero length for `{}`", name(i))));
                    }
                }
            }
            ArcLength { c, .. } | ArcSweep { c, .. } if !matches!(self.curves.get(c).map(|c| &c.kind), Some(CurveKind::Arc { .. })) => {
                return Err(SketchError::WrongKind(name(c), "arc length needs an arc".into()));
            }
            Smooth { a, b } => {
                if self.smooth_ends(a, b).is_none() {
                    return Err(SketchError::Invalid("curvature continuity needs two curves sharing an end point".into()));
                }
            }
            // A line perpendicular to a circle or arc is normal to it: through its centre (#29416).
            Perpendicular { a, b } if is_line(a) && is_round(b) || is_round(a) && is_line(b) => {}
            Parallel { a, b } | Perpendicular { a, b } | Collinear { a, b } | Angle { a, b, .. } => {
                need_line(a)?;
                need_line(b)?;
            }
            PointAlong { p, c, at } => {
                if !(at.is_finite() && (0.0..=1.0).contains(&at)) {
                    return Err(SketchError::Invalid("a point along a curve needs a share of its length from 0 to 1".into()));
                }
                if self.curves.get(c).is_some_and(|x| x.kind.uses(p)) {
                    return Err(SketchError::Invalid("a curve's own point cannot be placed along it".into()));
                }
            }
            // On an ellipse, a radius dimension holds its minor radius.
            Radius { c, .. } if matches!(self.curves.get(c).map(|x| &x.kind), Some(CurveKind::Ellipse { .. })) => {}
            Radius { c, .. } | Diameter { c, .. } => need_round(c)?,
            Concentric { a, b } => {
                need_round(a)?;
                need_round(b)?;
            }
            SlotOverallLength { a, b, value } => {
                if a == b || ![a, b].iter().all(|i| matches!(self.curves.get(*i).map(|c| &c.kind), Some(CurveKind::Arc { .. }))) {
                    return Err(SketchError::Invalid("overall slot length needs two different arc caps".into()));
                }
                let radius = |cap: usize| {
                    self.constraints
                        .iter()
                        .filter(|c| !c.driven)
                        .find_map(|dimension| match dimension.kind {
                            Radius { c, value } if c == cap => Some(value),
                            Diameter { c, value } if c == cap => Some(value / 2.0),
                            // Slot caps are constrained equal; a diameter on either drives both.
                            Diameter { c, value } | Radius { c, value }
                                if (c == a || c == b)
                                    && self
                                        .constraints
                                        .iter()
                                        .any(|e| matches!(e.kind, Equal { a: x, b: y } if (x == a && y == b) || (x == b && y == a))) =>
                            {
                                Some(if matches!(dimension.kind, Diameter { .. }) { value / 2.0 } else { value })
                            }
                            _ => None,
                        })
                        .or_else(|| self.radius(cap))
                        .unwrap_or(0.0)
                };
                if value <= radius(a) + radius(b) + 1e-9 {
                    return Err(SketchError::Invalid("overall slot length must exceed its width".into()));
                }
            }
            LineCircleDistance { l, c, .. } => {
                need_line(l)?;
                need_round(c)?;
            }
            PointCircleDistance { c, .. } => need_round(c)?,
            CircleCircleDistance { a, b, .. } => {
                if a == b {
                    return Err(SketchError::Invalid("a distance between circles needs two different circles or arcs".into()));
                }
                need_round(a)?;
                need_round(b)?;
            }
            Tangent { a, b } => {
                let free = |i: usize| self.curves.get(i).is_some_and(|c| c.kind.is_freeform());
                if !(is_round(a) || is_round(b) || free(a) || free(b)) {
                    return Err(SketchError::WrongKind(name(a), "tangent needs a circle or arc".into()));
                }
            }
            Equal { a, b } if is_line(a) != is_line(b) => {
                return Err(SketchError::WrongKind(name(b), "equal needs two lines or two circles/arcs".into()));
            }
            Coincident { p, q } if p == q => return Err(SketchError::Invalid("a point is always coincident with itself".into())),
            _ => {}
        }
        if let Some(v) = k.value()
            && (!v.is_finite() || v.abs() > MAX_COORD || (v < 0.0 && !k.is_angle() && !matches!(k, OffsetDistance { .. } | PatternSpacing { .. })))
        {
            return Err(SketchError::Invalid(format!("dimension value {v}")));
        }
        if let OffsetDistance { output, value, .. } = k
            && (value.abs() <= 1e-9 || output.len() > 512 || self.offset_distance(output).is_none())
        {
            return Err(SketchError::Invalid("offset dimension needs a nonzero distance and an existing association".into()));
        }
        if let PatternSpacing { pattern, .. } = k
            && !self.patterns.iter().any(|p| p.id == *pattern && matches!(p.kind, crate::SketchPatternKind::Rectangular { .. }))
        {
            return Err(SketchError::Invalid("a pattern spacing dimension needs its rectangular pattern".into()));
        }
        if let ArcSweep { value, .. } = *k
            && !(value.abs() > 1e-9 && value.abs() < std::f64::consts::TAU - 1e-9)
        {
            return Err(SketchError::Invalid("arc sweep must be nonzero and less than a full turn".into()));
        }
        if let Pierce { plane, world, .. } = k
            && crate::pierce::pierce_point_world(plane, world).is_none()
        {
            return Err(SketchError::Invalid("the pierced curve does not cross this sketch's plane".into()));
        }
        Ok(())
    }

    /// The sketch scaled by `factor`, for its first dimension (#1365): drawn
    /// geometry has no size of its own until a dimension gives it one, so the first length
    /// dimension scales the whole sketch to its value instead of distorting it. Only a sketch
    /// with nothing that fixes a size: no other driving length dimension, nothing fixed,
    /// projected or patterned, no offsets and no 3D curves. A linked sketch axis can give a
    /// direction or symmetry line through the origin without giving the drawing a size. Every
    /// geometric constraint and angle holds on the scaled sketch as it held before.
    /// `None` when the sketch does not qualify, also when its curves form several separate
    /// chains (#3786): the dimension sizes only its own, and when `dimension` is a radius or
    /// diameter and the sketch's only drawn curve is a circle (#11438): a radius or diameter
    /// cannot distort a circle, so scaling would only move its centre. Any other first
    /// dimension on a lone circle scales it as before.
    /// A drawing tied to the origin scales about the origin; one drawn away from it scales about
    /// its own middle and stays where it was drawn (#11043), unless `about_origin` asks for the
    /// origin anyway (the behaviour before #11043).
    /// Move the free side of a sided distance dimension to the opposite side of its reference at
    /// `mag` so a negative typed distance flips the sketch instead of failing validation. Returns
    /// false for intrinsic sizes (length, radius, diameter) or when neither side can move.
    pub fn flip_for_negative_dimension(&mut self, k: &ConstraintKind, mag: f64) -> bool {
        let movable = |sk: &Sketch, i: usize| sk.points.get(i).is_some_and(|pt| !pt.fixed && pt.link.is_none());
        let line_ends = |sk: &Sketch, l: usize| match sk.curves.get(l).map(|c| &c.kind) {
            Some(CurveKind::Line { a, b }) => Some((*a, *b)),
            _ => None,
        };
        match *k {
            ConstraintKind::DistanceX { p, q, .. } => {
                let (Some(pp), Some(pq)) = (self.point(p), self.point(q)) else { return false };
                if movable(self, q) {
                    let dx = pq.x - pp.x;
                    let side = if dx.abs() > 1e-9 { -dx.signum() } else { -1.0 };
                    if let Some(pt) = self.points.get_mut(q) {
                        pt.pos.x = pp.x + side * mag;
                    }
                    true
                } else if movable(self, p) {
                    let dx = pp.x - pq.x;
                    let side = if dx.abs() > 1e-9 { -dx.signum() } else { 1.0 };
                    if let Some(pt) = self.points.get_mut(p) {
                        pt.pos.x = pq.x + side * mag;
                    }
                    true
                } else {
                    false
                }
            }
            ConstraintKind::DistanceY { p, q, .. } => {
                let (Some(pp), Some(pq)) = (self.point(p), self.point(q)) else { return false };
                if movable(self, q) {
                    let dy = pq.y - pp.y;
                    let side = if dy.abs() > 1e-9 { -dy.signum() } else { -1.0 };
                    if let Some(pt) = self.points.get_mut(q) {
                        pt.pos.y = pp.y + side * mag;
                    }
                    true
                } else if movable(self, p) {
                    let dy = pp.y - pq.y;
                    let side = if dy.abs() > 1e-9 { -dy.signum() } else { 1.0 };
                    if let Some(pt) = self.points.get_mut(p) {
                        pt.pos.y = pq.y + side * mag;
                    }
                    true
                } else {
                    false
                }
            }
            ConstraintKind::Distance { p, q, .. } => {
                let (Some(pp), Some(pq)) = (self.point(p), self.point(q)) else { return false };
                let dir = (pq - pp).normalized().unwrap_or(Vec2::X);
                if movable(self, q) {
                    if let Some(pt) = self.points.get_mut(q) {
                        pt.pos = pp - dir * mag;
                    }
                    true
                } else if movable(self, p) {
                    if let Some(pt) = self.points.get_mut(p) {
                        pt.pos = pq + dir * mag;
                    }
                    true
                } else {
                    false
                }
            }
            ConstraintKind::PointLineDistance { p, l, .. } | ConstraintKind::LinearDiameter { p, l, .. } => {
                let d = if matches!(k, ConstraintKind::LinearDiameter { .. }) { mag * 0.5 } else { mag };
                let Some((ia, ib)) = line_ends(self, l) else { return false };
                let (Some(la), Some(lb)) = (self.point(ia), self.point(ib)) else { return false };
                let Some(u) = (lb - la).normalized() else { return false };
                let n = Vec2::new(-u.y, u.x);
                let Some(pp) = self.point(p) else { return false };
                let signed = n.dot(pp - la);
                let side = if signed.abs() > 1e-9 { -signed.signum() } else { -1.0 };
                if movable(self, p) {
                    let proj = pp - n * signed;
                    if let Some(pt) = self.points.get_mut(p) {
                        pt.pos = proj + n * (side * d);
                    }
                    true
                } else if movable(self, ia) && movable(self, ib) {
                    let delta = n * (signed - side * d);
                    if let Some(pt) = self.points.get_mut(ia) {
                        pt.pos += delta;
                    }
                    if let Some(pt) = self.points.get_mut(ib) {
                        pt.pos += delta;
                    }
                    true
                } else {
                    false
                }
            }
            ConstraintKind::OffsetDistance { ref output, .. } => {
                if !mag.is_finite() || mag <= 1e-9 || mag > MAX_COORD {
                    return false;
                }
                let Some(constraint) =
                    self.constraints.iter_mut().find(|c| matches!(&c.kind, ConstraintKind::OffsetDistance { output: id, .. } if id == output))
                else {
                    return false;
                };
                if let ConstraintKind::OffsetDistance { value, reverse, .. } = &mut constraint.kind {
                    *reverse = !*reverse;
                    *value = mag;
                }
                true
            }
            _ => false,
        }
    }

    pub fn scaled_for_first_dimension(&self, factor: f64, dimension: &ConstraintKind, about_origin: bool) -> Option<Sketch> {
        if !(factor.is_finite() && (1e-6..=1e6).contains(&factor)) {
            return None;
        }
        if self.lone_circle_for(dimension).is_some() || self.has_size() {
            return None;
        }
        let mut axes = BTreeMap::new();
        for link in &self.links {
            let LinkSource::SketchAxis { name } = &link.source else { return None };
            let LinkGeom::Line(a, b) = sketch_axis_geom(name)? else { return None };
            if link.kind != LinkKind::Project || link.lost {
                return None;
            }
            axes.insert(link.id.as_str(), [a, b]);
        }
        let axis_point = |i: usize| self.points.get(i).is_some_and(|p| p.link.as_deref().is_some_and(|id| axes.contains_key(id)));
        if self.points.iter().enumerate().any(|(i, p)| (p.fixed || p.link.is_some()) && (i != 0 || p.pos != Vec2::ZERO) && !axis_point(i)) {
            return None;
        }
        let drawn_curves = || self.curves.iter().filter(|c| c.link.is_none());
        for curve in &self.curves {
            if let Some(link) = curve.link.as_deref() {
                let &[from, to] = axes.get(link)?;
                let CurveKind::Line { a, b } = curve.kind else { return None };
                let endpoint = |i: usize| self.points.get(i).filter(|p| p.link.as_deref() == Some(link)).map(|p| p.pos);
                let ends = [endpoint(a)?, endpoint(b)?];
                if ends != [from, to] && ends != [to, from] {
                    return None;
                }
            } else if curve.fixed || !axes.is_empty() && curve.kind.point_ids().into_iter().any(axis_point) {
                return None;
            }
        }
        // Shapes nothing joins (#3786) are not one drawing: only one connected chain of curves
        // scales. A sketch axis is shared by references to its direction, and does not by
        // itself connect separate drawings.
        let mut parent: Vec<usize> = (0..self.points.len()).collect();
        for c in drawn_curves() {
            let ids = c.kind.point_ids();
            for w in ids.windows(2) {
                if let [a, b] = *w {
                    union(&mut parent, a, b);
                }
            }
        }
        for c in self.constraints.iter().filter(|c| !c.driven) {
            let (mut points, curves) = c.kind.indices();
            // An explicit endpoint or the length of the axis segment does give a size.
            if !axes.is_empty()
                && (points.iter().copied().any(axis_point)
                    || matches!(c.kind, ConstraintKind::Equal { .. }) && curves.iter().any(|&i| self.curves.get(i).is_some_and(|c| c.link.is_some())))
            {
                return None;
            }
            points.extend(curves.into_iter().filter_map(|i| self.curves.get(i)).filter(|c| c.link.is_none()).flat_map(|c| c.kind.point_ids()));
            for w in points.windows(2) {
                if let [a, b] = *w {
                    union(&mut parent, a, b);
                }
            }
        }
        let roots: Vec<usize> = drawn_curves().filter_map(|c| c.kind.point_ids().first().copied()).map(|p| find(&mut parent, p)).collect();
        let first = roots.first().copied();
        if roots.iter().any(|&r| Some(r) != first) {
            return None;
        }
        // The fixed point the drawing grows or shrinks about (#11043): the sketch origin when
        // asked, or when the drawing is tied to it (joined to the origin, or held by a constraint
        // to a sketch axis); otherwise the middle of the drawing, so a shape drawn away from the
        // origin keeps its place and only changes size.
        let anchor = match first {
            Some(root) if !about_origin && find(&mut parent, 0) != root && !self.tied_to_axes() => {
                let mut lo = Vec2::new(f64::INFINITY, f64::INFINITY);
                let mut hi = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
                for (i, p) in self.points.iter().enumerate() {
                    if find(&mut parent, i) == root && !p.fixed && p.link.is_none() {
                        lo = Vec2::new(lo.x.min(p.pos.x), lo.y.min(p.pos.y));
                        hi = Vec2::new(hi.x.max(p.pos.x), hi.y.max(p.pos.y));
                    }
                }
                let mid = (lo + hi) * 0.5;
                if in_range(mid) { mid } else { Vec2::ZERO }
            }
            _ => Vec2::ZERO,
        };
        let scale = |p: Vec2| anchor + (p - anchor) * factor;
        let mut out = self.clone();
        for p in out.points.iter_mut().filter(|p| !p.fixed && p.link.is_none()) {
            p.pos = scale(p.pos);
            if !in_range(p.pos) {
                return None;
            }
        }
        for c in &mut out.curves {
            if let CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. } = &mut c.kind {
                *r *= factor;
                if !radius_in_range(*r) {
                    return None;
                }
            }
        }
        // Dimension texts keep their places relative to what they measure.
        for t in out.constraints.iter_mut().filter_map(|c| c.text.as_mut()) {
            *t = scale(*t);
        }
        Some(out)
    }

    /// Does a driving constraint hold drawn geometry to a projected sketch axis or the origin
    /// point: the drawing then has a place relative to the origin, and scales about it.
    fn tied_to_axes(&self) -> bool {
        let held_point = |i: usize| i == 0 || self.points.get(i).is_some_and(|p| p.link.is_some());
        let held_curve = |i: usize| self.curves.get(i).is_some_and(|c| c.link.is_some());
        self.constraints.iter().filter(|c| !c.driven).any(|c| {
            let (points, curves) = c.kind.indices();
            points.into_iter().any(held_point) || curves.into_iter().any(held_curve)
        })
    }

    /// The sketch with its lone circle's radius scaled by `factor` and its centre where it is,
    /// for a first radius or diameter `dimension` that [`Sketch::scaled_for_first_dimension`]
    /// leaves to the solver (#11438). The solve then starts at the requested size, however far
    /// it is from the drawn one, instead of squeezing the circle there. `None` when the sketch
    /// is not one lone circle sized by nothing else, when anything is fixed or projected (a
    /// sketch axis too: the solver then sizes the circle against it), or the new radius is out
    /// of range.
    pub fn lone_circle_sized_for_first_dimension(&self, factor: f64, dimension: &ConstraintKind) -> Option<Sketch> {
        if !(factor.is_finite() && (1e-6..=1e6).contains(&factor))
            || self.has_size()
            || !self.links.is_empty()
            || self.curves.iter().any(|c| c.fixed || c.link.is_some())
            || self.points.iter().enumerate().any(|(i, p)| (p.fixed || p.link.is_some()) && (i != 0 || p.pos != Vec2::ZERO))
        {
            return None;
        }
        let i = self.lone_circle_for(dimension)?;
        let mut out = self.clone();
        if let Some(CurveKind::Circle { r, .. }) = out.curves.get_mut(i).map(|c| &mut c.kind) {
            *r *= factor;
            if !radius_in_range(*r) {
                return None;
            }
        }
        Some(out)
    }

    /// The index of the sketch's only drawn curve when it is a circle and `dimension` is a
    /// radius or diameter: one that cannot distort the circle. A projected sketch axis is not
    /// drawn and does not count.
    fn lone_circle_for(&self, dimension: &ConstraintKind) -> Option<usize> {
        if !matches!(dimension, ConstraintKind::Radius { .. } | ConstraintKind::Diameter { .. }) {
            return None;
        }
        let mut drawn = self.curves.iter().enumerate().filter(|(_, c)| c.link.is_none());
        match (drawn.next(), drawn.next()) {
            (Some((i, c)), None) if matches!(c.kind, CurveKind::Circle { .. }) => Some(i),
            _ => None,
        }
    }

    /// Does something already fix a size of the sketch: a driving length dimension, a fix,
    /// pattern or pierce constraint, a pattern, a group of fixed scale, an offset or a 3D curve? Fixed and projected
    /// geometry is left to the callers, since a linked sketch axis gives no size.
    fn has_size(&self) -> bool {
        let sizes = self.constraints.iter().any(|c| match c.kind {
            ConstraintKind::Fix { .. } | ConstraintKind::PatternPoint { .. } | ConstraintKind::PatternRadius { .. } => true,
            // A pierce holds its point where another sketch's curve crosses this plane:
            // scaling the sketch would move it off the crossing.
            ConstraintKind::Pierce { .. } => true,
            ref k => k.is_dimension() && !k.is_angle() && !c.driven,
        });
        sizes
            || !self.patterns.is_empty()
            || self.groups.iter().any(|b| b.scale == crate::group::GroupScale::Fixed)
            || !self.offsets.is_empty()
            || !self.freeform_offsets.is_empty()
            || !self.freeform_chain_offsets.is_empty()
            || !self.wires.is_empty()
    }

    /// Is point `i` held in place: fixed, projected (linked), fixed by a Fix constraint or a
    /// point of a fixed curve, or held there by a pierce. Text points carried by a closed sketch
    /// group follow the group's frame instead of being locked.
    pub fn point_locked(&self, i: usize) -> bool {
        self.points.get(i).is_some_and(|p| match p.link.as_deref() {
            Some(_) => !self.is_closed_group_text_point(i),
            None => p.fixed,
        }) || self.constraints.iter().any(|c| c.kind == ConstraintKind::Fix { p: i })
            || self.constraints.iter().any(|c| matches!(&c.kind, ConstraintKind::Pierce { p, .. } if *p == i))
            || self.curves.iter().any(|c| c.fixed && c.kind.uses(i))
            || self.is_noneditable_derivative_point(i)
    }

    /// The points every solve keeps as they are: [`Sketch::fixed_points`], and while a group is
    /// open for editing its contents, every point outside it.
    pub fn locked_points(&self) -> Vec<bool> {
        let mut out = self.fixed_points();
        // While a group is open, everything outside its contents stays where it is.
        if let Some((free, _)) = self.open_contents() {
            for (o, f) in out.iter_mut().zip(free) {
                *o |= !f;
            }
        }
        out
    }

    /// [`Sketch::point_locked`] for every point at once: fixed, fixed by a constraint, a point of
    /// a fixed curve, or linked (except text carried by a closed sketch group).
    pub fn fixed_points(&self) -> Vec<bool> {
        let grouped_texts = self.closed_group_text_links();
        let mut out: Vec<bool> = self
            .points
            .iter()
            .map(|p| match p.link.as_deref() {
                Some(l) => !grouped_texts.contains(l),
                None => p.fixed,
            })
            .collect();
        let mut set = |i: usize| {
            if let Some(x) = out.get_mut(i) {
                *x = true;
            }
        };
        for c in &self.constraints {
            if let ConstraintKind::Fix { p } = c.kind {
                set(p);
            }
            if let ConstraintKind::Pierce { p, .. } = c.kind {
                set(p);
            }
        }
        for c in self.curves.iter().filter(|c| c.fixed) {
            for p in c.kind.point_ids() {
                set(p);
            }
        }
        for p in self.noneditable_derivative_points() {
            set(p);
        }
        out
    }

    /// Fit-point parameter values, using unit-spaced values when no custom parameterization is saved.
    pub fn fit_point_parameters(&self, curve: usize) -> Option<Vec<f64>> {
        let CurveKind::Spline { pts, control: false, periodic: false, .. } = &self.curves.get(curve)?.kind else { return None };
        let values = self.curves.get(curve)?.fit_parameters.as_ref().cloned().unwrap_or_else(|| (0..pts.len()).map(|index| index as f64).collect());
        (values.len() == pts.len()
            && values.iter().all(|value| value.is_finite() && value.abs() <= crate::MAX_COORD)
            && values.iter().zip(values.iter().skip(1)).all(|(a, b)| b - a > 1e-12))
        .then_some(values)
    }

    /// Change one fit-point interval, shifting all following parameter values by the same amount.
    pub fn set_fit_point_span_parameter_interval(&mut self, curve: usize, span: usize, interval: f64) -> Result<()> {
        let mut next =
            self.fit_point_parameters(curve).ok_or_else(|| SketchError::Invalid("the curve is not an editable open fit-point spline".into()))?;
        shift_spline_interval(&mut next, span, interval)?;
        let Some(target) = self.curves.get_mut(curve) else { return Err(SketchError::Invalid("unknown spline".into())) };
        if !target.is_polynomial_fit_point_spline() || !matches!(&target.kind, CurveKind::Spline { periodic: false, .. }) {
            return Err(SketchError::Invalid("parameter scaling requires an open polynomial fit-point spline".into()));
        }
        target.fit_parameters = Some(next);
        self.refresh_pattern_shapes();
        self.refresh_spline_derivative_cache()?;
        self.validate_spline_handles()
    }

    /// Snapshot the inputs needed to compare trial intervals without cloning or editing a sketch.
    pub fn fit_spline_interval_preview(&self, curve: usize, span: usize) -> Option<FitSplineIntervalPreview> {
        let curve_data = self.curves.get(curve)?;
        let CurveKind::Spline { pts, degree, handles, periodic: false, .. } = &curve_data.kind else { return None };
        if !curve_data.is_polynomial_fit_point_spline() || span >= pts.len().saturating_sub(1) {
            return None;
        }
        Some(FitSplineIntervalPreview {
            points: pts.iter().map(|point| self.point(*point)).collect::<Option<_>>()?,
            tips: handles.iter().map(|row| row.iter().map(|point| self.point(*point)).collect()).collect::<Option<_>>()?,
            parameters: self.fit_point_parameters(curve)?,
            degree: *degree,
            continuity: curve_data.spline_differentiability(),
            span,
        })
    }

    /// Derivative-handle points whose positions the continuity solve owns. They remain concrete
    /// sketch points for geometry and persistence, while the differentiability value determines
    /// that they are cache values rather than independent solver variables.
    pub fn solver_owned_derivative_points(&self) -> std::collections::BTreeSet<usize> {
        let mut owned = std::collections::BTreeSet::new();
        for curve in &self.curves {
            let CurveKind::Spline { control: false, degree, handles, .. } = &curve.kind else { continue };
            let max_order = usize::from(degree.saturating_sub(1)) / 2;
            let hidden_count = usize::from(curve.spline_differentiability().saturating_sub(max_order as u8)).min(max_order);
            if hidden_count == 0 || handles.len() < 3 {
                continue;
            }
            let first_hidden_slot = max_order - hidden_count;
            for row in handles.iter().skip(1).take(handles.len().saturating_sub(2)) {
                for point in row.iter().skip(first_hidden_slot).take(hidden_count) {
                    owned.insert(*point);
                }
            }
        }
        owned
    }

    /// Derivative points whose values are owned by the continuity solver.
    pub fn noneditable_derivative_points(&self) -> std::collections::BTreeSet<usize> {
        self.solver_owned_derivative_points()
    }

    /// Recompute and persist the cache points owned by fit-spline continuity. The curve's
    /// differentiability and derivative order identify which rows the solver may update.
    pub fn refresh_spline_derivative_cache(&mut self) -> Result<()> {
        let splines: Vec<(Vec<usize>, Vec<Vec<usize>>, u8, bool, u8, Option<Vec<f64>>)> = self
            .curves
            .iter()
            .filter_map(|curve| match &curve.kind {
                CurveKind::Spline { pts, control: false, degree, periodic, handles, .. } => {
                    Some((pts.clone(), handles.clone(), *degree, *periodic, curve.spline_differentiability(), curve.fit_parameters.clone()))
                }
                _ => None,
            })
            .collect();
        for (points, rows, degree, periodic, differentiability, fit_parameters) in splines {
            let max_order = usize::from(degree.saturating_sub(1)) / 2;
            let hidden_count = usize::from(differentiability.saturating_sub(max_order as u8)).min(max_order);
            if hidden_count == 0 {
                continue;
            }
            let fit: Vec<Vec2> = points
                .iter()
                .map(|point| self.point(*point).ok_or_else(|| SketchError::Invalid("missing spline fit point".into())))
                .collect::<Result<_>>()?;
            let tips: Vec<Vec<Vec2>> = rows
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|point| self.point(*point).ok_or_else(|| SketchError::Invalid("missing spline derivative handle".into())))
                        .collect()
                })
                .collect::<Result<_>>()?;
            let (_, resolved) = crate::curves::fit_point_spline_beziers_with_parameters(
                &fit,
                &tips,
                degree,
                periodic,
                differentiability,
                fit_parameters.as_deref().unwrap_or(&[]),
            )?;
            let first_hidden_slot = max_order - hidden_count;
            for row_index in 1..rows.len().saturating_sub(1) {
                for slot in first_hidden_slot..max_order {
                    let (Some(point), Some(position)) =
                        (rows.get(row_index).and_then(|row| row.get(slot)), resolved.get(row_index).and_then(|row| row.get(slot)))
                    else {
                        return Err(SketchError::Invalid("incomplete solver-owned spline derivative row".into()));
                    };
                    let Some(target) = self.points.get_mut(*point) else {
                        return Err(SketchError::Invalid("missing solver-owned spline derivative point".into()));
                    };
                    target.pos = *position;
                }
            }
        }
        Ok(())
    }

    fn is_noneditable_derivative_point(&self, point: usize) -> bool {
        self.solver_owned_derivative_points().contains(&point)
    }

    /// The construction axes `sketch.ellipse` draws with an ellipse, or what is left of them when
    /// one was deleted: the major axis line (from the point opposite the major end to the major
    /// end) with the point opposite the major end, and the minor axis line (held on the ellipse
    /// at one end) with that end, then the one opposite; both are bisected by the centre. None
    /// for an ellipse with neither (one from an older design, or whose axes were deleted).
    ///
    /// The axes are read from the constraints alone, with no mark in the design: any line the
    /// centre bisects through the major end, and any other with an end held on the ellipse,
    /// first in curve order, counts, construction or not (a diameter drawn that way before the
    /// minor axis is taken for it). Deleting the midpoint or point-on-curve constraint makes
    /// it an ellipse without that axis. Each call scans the constraints once, and again per line
    /// the centre bisects; `chain`, a line drag and a move ask it for the ellipses they meet.
    #[allow(clippy::type_complexity)]
    pub fn ellipse_axis_lines(&self, e: usize) -> Option<(Option<(usize, usize)>, Option<(usize, usize, usize)>)> {
        let Some(CurveKind::Ellipse { c, m, .. }) = self.curves.get(e).map(|x| &x.kind) else { return None };
        let line = |l: usize| match self.curves.get(l).map(|x| &x.kind) {
            Some(CurveKind::Line { a, b }) => Some((*a, *b)),
            _ => None,
        };
        // The lines the centre bisects, in curve order: one pass over the constraints, so a
        // large sketch does not pay curves times constraints per ellipse.
        let mut held: Vec<usize> = self
            .constraints
            .iter()
            .filter_map(|k| match k.kind {
                ConstraintKind::Midpoint { p, l } if !k.driven && p == *c => Some(l),
                _ => None,
            })
            .collect();
        held.sort_unstable();
        held.dedup();
        let on =
            |q: usize| self.constraints.iter().any(|k| !k.driven && matches!(k.kind, ConstraintKind::PointOnCurve { p, c: on } if p == q && on == e));
        let major = held.iter().find_map(|&l| match line(l) {
            Some((a, b)) if a == *m || b == *m => Some((l, if a == *m { b } else { a })),
            _ => None,
        });
        let minor = held.iter().copied().filter(|l| major.is_none_or(|(major, _)| *l != major)).find_map(|l| {
            let (a, b) = line(l)?;
            if on(a) {
                Some((l, a, b))
            } else if on(b) {
                Some((l, b, a))
            } else {
                None
            }
        });
        (major.is_some() || minor.is_some()).then_some((major, minor))
    }

    /// The ellipse whose axis line `l` is (see [`Sketch::ellipse_axis_lines`]), if any.
    pub fn ellipse_of_axis(&self, l: usize) -> Option<usize> {
        if !matches!(self.curves.get(l).map(|x| &x.kind), Some(CurveKind::Line { .. })) {
            return None;
        }
        (0..self.curves.len()).find(|&e| {
            self.ellipse_axis_lines(e)
                .is_some_and(|(major, minor)| major.is_some_and(|(line, _)| line == l) || minor.is_some_and(|(line, ..)| line == l))
        })
    }

    /// Whether line `l` is one of an ellipse's axes (see [`Sketch::ellipse_axis_lines`]).
    pub fn is_ellipse_axis(&self, l: usize) -> bool {
        // An axis is bisected by its ellipse's centre: only the ellipses centred on a point that
        // bisects `l` are asked.
        let centres: Vec<usize> = self
            .constraints
            .iter()
            .filter_map(|k| match k.kind {
                ConstraintKind::Midpoint { p, l: m } if !k.driven && m == l => Some(p),
                _ => None,
            })
            .collect();
        (0..self.curves.len())
            .filter(|&e| matches!(self.curves.get(e).map(|x| &x.kind), Some(CurveKind::Ellipse { c, .. }) if centres.contains(c)))
            .filter_map(|e| self.ellipse_axis_lines(e))
            .any(|(major, minor)| major.is_some_and(|(line, _)| line == l) || minor.is_some_and(|(line, ..)| line == l))
    }

    /// The curves joined end to end with curve `ci` (through shared or coincident end points),
    /// `ci` first, then the others in sketch order: what a double-click selects. An ellipse and
    /// its construction axes count as joined, as a rectangle's edges and its diagonals are.
    pub fn chain(&self, ci: usize) -> Vec<usize> {
        if ci >= self.curves.len() {
            return Vec::new();
        }
        // Points made one by coincident constraints.
        let mut root: Vec<usize> = (0..self.points.len()).collect();
        for c in &self.constraints {
            if let ConstraintKind::Coincident { p, q } = c.kind {
                union(&mut root, p, q);
            }
        }
        let ends: Vec<Option<[usize; 2]>> =
            self.curves.iter().map(|c| c.kind.ends().map(|(a, b)| [find(&mut root, a), find(&mut root, b)])).collect();
        // The curves with an end at each root: a curve's neighbours are the curves listed at its
        // own ends' roots, the ones that share an end root with it.
        let mut at: HashMap<usize, Vec<usize>> = HashMap::new();
        for (j, e) in ends.iter().enumerate() {
            for p in e.iter().flatten() {
                let curves = at.entry(*p).or_default();
                if curves.last() != Some(&j) {
                    curves.push(j);
                }
            }
        }
        // Each ellipse with whichever of its axes are left (one may have been deleted), and the
        // groups each curve is in.
        let ellipses: Vec<Vec<usize>> = (0..self.curves.len())
            .filter_map(|e| {
                let (major, minor) = self.ellipse_axis_lines(e)?;
                Some(std::iter::once(e).chain(major.map(|(l, _)| l)).chain(minor.map(|(l, ..)| l)).collect())
            })
            .collect();
        let mut groups_of: Vec<Vec<usize>> = vec![Vec::new(); self.curves.len()];
        for (g, group) in ellipses.iter().enumerate() {
            for &m in group {
                if let Some(groups) = groups_of.get_mut(m) {
                    groups.push(g);
                }
            }
        }
        let mut seen = vec![false; self.curves.len()];
        let mut stack = vec![ci];
        let mut out = Vec::new();
        while let Some(i) = stack.pop() {
            if seen.get(i).copied().unwrap_or(true) {
                continue;
            }
            if let Some(s) = seen.get_mut(i) {
                *s = true;
            }
            out.push(i);
            if let Some(Some([a, b])) = ends.get(i) {
                for p in [Some(a), (a != b).then_some(b)].into_iter().flatten() {
                    for &j in at.get(p).into_iter().flatten() {
                        #[cfg(test)]
                        crate::tests::count_chain_candidate();
                        if !seen.get(j).copied().unwrap_or(true) {
                            stack.push(j);
                        }
                    }
                }
            }
            for &g in groups_of.get(i).into_iter().flatten() {
                if let Some(group) = ellipses.get(g) {
                    stack.extend(group);
                }
            }
        }
        let first = out.first().copied();
        out.sort_unstable();
        if let Some(f) = first {
            out.retain(|x| *x != f);
            out.insert(0, f);
        }
        out
    }

    /// Whether at least two open splines end at `fit`, including ends joined by Coincident
    /// constraints. The viewport uses this to show one-sided tangent guides at a joint.
    pub fn shared_spline_endpoint(&self, fit: usize) -> bool {
        if fit >= self.points.len() {
            return false;
        }
        let direct = self
            .curves
            .iter()
            .filter(|curve| {
                matches!(&curve.kind,
                    CurveKind::Spline { pts, periodic: false, .. }
                        if pts.first() == Some(&fit) || pts.last() == Some(&fit)
                )
            })
            .take(2)
            .count()
            > 1;
        if direct {
            return true;
        }
        if !self.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { .. })) {
            return false;
        }
        let mut root: Vec<usize> = (0..self.points.len()).collect();
        for constraint in &self.constraints {
            if let ConstraintKind::Coincident { p, q } = constraint.kind {
                union(&mut root, p, q);
            }
        }
        let group = find(&mut root, fit);
        self.curves
            .iter()
            .filter(|curve| {
                matches!(&curve.kind,
                    CurveKind::Spline { pts, periodic: false, .. }
                        if pts.first().is_some_and(|p| find(&mut root, *p) == group)
                            || pts.last().is_some_and(|p| find(&mut root, *p) == group)
                )
            })
            .take(2)
            .count()
            > 1
    }

    /// Virtual sharp corners (what a fillet or chamfer leaves where dimensions measured to the
    /// corner): points used by no curve, held on two or more lines or arcs (their extensions).
    /// Each with the extension segments from the corner to the nearest end of those curves, for
    /// drawing.
    pub fn virtual_corners(&self) -> Vec<(usize, Vec<(Vec2, Vec2)>)> {
        const MAX_POINT_REFERENCES: usize = 1_000_000;
        if self.points.len() > CEILING_POINTS || self.constraints.len() > CEILING_CONSTRAINTS || self.curves.len() > MAX_POINT_REFERENCES {
            return Vec::new();
        }
        let mut remaining = MAX_POINT_REFERENCES;
        for curve in &self.curves {
            let count = match &curve.kind {
                CurveKind::Line { .. } | CurveKind::Ellipse { .. } => 2,
                CurveKind::Circle { .. } => 1,
                CurveKind::Arc { .. } | CurveKind::Conic { .. } => 3,
                CurveKind::Spline { pts, handles, .. } => pts.len().saturating_add(handles.iter().map(Vec::len).sum::<usize>()),
            };
            let Some(left) = remaining.checked_sub(count) else { return Vec::new() };
            remaining = left;
        }
        // Index curve usage once, including centres and spline interior points.
        let mut used = vec![false; self.points.len()];
        for curve in &self.curves {
            for point in curve.kind.point_ids() {
                if let Some(slot) = used.get_mut(point) {
                    *slot = true;
                }
            }
        }
        let mut incidence = vec![Vec::new(); self.points.len()];
        let mut seen = std::collections::HashSet::new();
        for constraint in &self.constraints {
            let ConstraintKind::PointOnCurve { p, c } = constraint.kind else { continue };
            if p == 0 || used.get(p).copied() != Some(false) || !self.point(p).is_some_and(|p| p.is_finite()) {
                continue;
            }
            let Some(curve) = self.curves.get(c) else { continue };
            if !matches!(curve.kind, CurveKind::Line { .. } | CurveKind::Arc { .. })
                || curve.kind.point_ids().iter().any(|i| !self.point(*i).is_some_and(|p| p.is_finite()))
            {
                continue;
            }
            if seen.insert((p, c))
                && let Some(on) = incidence.get_mut(p)
            {
                on.push(c);
            }
        }
        let mut out = Vec::new();
        for (i, on) in incidence.into_iter().enumerate().skip(1) {
            if on.len() < 2 {
                continue;
            }
            let Some(p) = self.point(i) else { continue };
            let mut ext = Vec::new();
            for c in on {
                // An arc's extension runs on round along its circle, and only when the corner is
                // beyond its ends: a corner on the arc itself needs none.
                if self.curves.get(c).is_some_and(|c| matches!(c.kind, CurveKind::Arc { .. })) {
                    if let Some(Seg2::Arc { center, radius, start, sweep }) = self.line_or_arc_seg(c) {
                        ext.extend(arc_extension(p, center, radius, start, sweep));
                    }
                    continue;
                }
                let Some((a, b)) = self.curves.get(c).and_then(|c| c.kind.ends()) else { continue };
                let (Some(pa), Some(pb)) = (self.point(a), self.point(b)) else { continue };
                let near = if p.dist(pa) <= p.dist(pb) { pa } else { pb };
                // A line only needs one when the corner is beyond its ends.
                let inside = matches!(self.curves.get(c).map(|c| &c.kind), Some(CurveKind::Line { .. })) && {
                    let d = pb - pa;
                    let t = (p - pa).dot(d) / d.dot(d).max(1e-300);
                    (0.0..=1.0).contains(&t)
                };
                if !inside && p.dist(near) > 1e-9 {
                    ext.push((p, near));
                }
            }
            out.push((i, ext));
        }
        out
    }

    /// Every point a constraint touches: its points and the points of its curves.
    pub fn constraint_points(&self, k: &ConstraintKind) -> Vec<usize> {
        let (mut pts, curves) = k.indices();
        pts.extend(curves.into_iter().flat_map(|c| self.curves.get(c).map(|x| x.kind.point_ids()).unwrap_or_default()));
        pts
    }

    /// What a solve holding `points` and the radii of `radii` moves with them, as the solver
    /// couples its variables: (per point, per curve radius). The held points, and the free
    /// points and free circle/ellipse radii joined to them through curves and driving
    /// constraints without passing through a constant (a held, fixed or projected point or
    /// radius couples nothing).
    pub fn coupled(&self, points: &[usize], radii: &[usize]) -> (Vec<bool>, Vec<bool>) {
        let (n, m) = (self.points.len(), self.curves.len());
        // Nodes: points, then curve radii, then one node standing for everything held.
        let held = n + m;
        let mut root: Vec<usize> = (0..=held).collect();
        let mut seed = vec![false; n + m];
        for v in points.iter().copied().chain(radii.iter().map(|c| n.saturating_add(*c))) {
            if let Some(s) = seed.get_mut(v) {
                *s = true;
            }
        }
        let locked = self.locked_points();
        let open = self.open_contents().map(|(_, curves)| curves);
        let free = |v: usize| {
            if seed.get(v).copied().unwrap_or(true) {
                return false;
            }
            match v.checked_sub(n) {
                None => !locked.get(v).copied().unwrap_or(true),
                Some(c) => {
                    open.as_ref().is_none_or(|inside| inside.get(c).copied().unwrap_or(false))
                        && self.curves.get(c).is_some_and(|x| {
                            matches!(x.kind, CurveKind::Circle { .. } | CurveKind::Ellipse { .. })
                                && !x.fixed
                                && (x.link.is_none() || self.is_closed_group_text_curve(c))
                        })
                }
            }
        };
        let curve_nodes = |c: usize| {
            let mut v = self.curves.get(c).map(|x| x.kind.point_ids()).unwrap_or_default();
            v.push(n + c);
            v
        };
        // What the solver's equations join (see `solve_with`): an arc's centre and ends, a
        // periodic spline's first and last points, and each driving constraint's entities. A
        // curve alone joins nothing (a circle's radius and centre move independently).
        let own = self.curves.iter().filter_map(|x| match &x.kind {
            CurveKind::Arc { c, a, b } => Some(vec![*c, *a, *b]),
            CurveKind::Spline { pts, periodic: true, control: false, .. } => match (pts.first(), pts.last()) {
                (Some(a), Some(b)) if a != b => Some(vec![*a, *b]),
                _ => None,
            },
            _ => None,
        });
        // A group joins its axis ends, its member points and its member radii.
        let groups = self.frame_rows().into_iter().map(|f| {
            let mut v = vec![f.o, f.x];
            v.extend(f.points.iter().map(|(p, _)| *p));
            v.extend(f.radii.iter().map(|(c, _)| n + c));
            v
        });
        let held_constraints = self.held_mask();
        let edges = own.chain(groups).chain(
            self.constraints
                .iter()
                .enumerate()
                .filter(|(i, c)| !c.driven && !held_constraints.as_ref().is_some_and(|h| h.get(*i).copied().unwrap_or(false)))
                .map(|(_, c)| {
                    let (mut v, curves) = c.kind.indices();
                    v.extend(curves.into_iter().flat_map(curve_nodes));
                    v
                }),
        );
        for e in edges {
            let mut join = e.iter().copied().filter(|&v| free(v));
            let first = if e.iter().any(|v| seed.get(*v).copied().unwrap_or(false)) { Some(held) } else { join.next() };
            if let Some(first) = first {
                for v in join {
                    union(&mut root, first, v);
                }
            }
        }
        let r = find(&mut root, held);
        let mut coupled = |v: usize| seed.get(v).copied().unwrap_or(false) || (free(v) && find(&mut root, v) == r);
        ((0..n).map(&mut coupled).collect(), (n..n + m).map(&mut coupled).collect())
    }

    /// Is curve `c` held in place: fixed or projected (linked, except text carried by a closed
    /// sketch group).
    pub fn curve_locked(&self, c: usize) -> bool {
        self.curves.get(c).is_some_and(|cu| {
            let locked = cu.fixed || (cu.link.is_some() && !self.is_closed_group_text_curve(c));
            locked || self.is_freeform_offset_output(&cu.id)
        })
    }

    /// Radius of a circle or arc.
    pub fn radius(&self, ci: usize) -> Option<f64> {
        match self.curves.get(ci)?.kind {
            CurveKind::Circle { r, .. } => Some(r),
            CurveKind::Arc { c, a, .. } => Some(self.point(c)?.dist(self.point(a)?)),
            _ => None,
        }
    }
    pub fn center(&self, ci: usize) -> Option<Vec2> {
        match self.curves.get(ci)?.kind {
            CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } | CurveKind::Ellipse { c, .. } => self.point(c),
            _ => None,
        }
    }

    /// Boundary segments of a curve (a circle gives two half arcs).
    pub fn segs(&self, ci: usize) -> Vec<Seg2> {
        let Some(cu) = self.curves.get(ci) else { return Vec::new() };
        if cu.kind.is_freeform() {
            let poly = self.polyline(ci);
            return poly.windows(2).filter(|w| w[0].dist(w[1]) > 1e-12).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect();
        }
        match cu.kind {
            CurveKind::Circle { c, r } => match self.point(c) {
                Some(c) => cad_values::Loop2::circle(c, r).segs,
                None => Vec::new(),
            },
            _ => self.line_or_arc_seg(ci).into_iter().collect(),
        }
    }

    /// The one segment of a line or an arc, without building a list ([`Sketch::segs`] for any
    /// curve).
    pub fn line_or_arc_seg(&self, ci: usize) -> Option<Seg2> {
        match self.curves.get(ci)?.kind {
            CurveKind::Line { a, b } => Some(Seg2::Line { a: self.point(a)?, b: self.point(b)? }),
            CurveKind::Arc { c, a, b } => {
                let (c, pa, pb) = (self.point(c)?, self.point(a)?, self.point(b)?);
                let start = (pa - c).angle();
                let mut sweep = (pb - c).angle() - start;
                while sweep <= 1e-12 {
                    sweep += std::f64::consts::TAU;
                }
                Some(Seg2::Arc { center: c, radius: c.dist(pa), start, sweep })
            }
            _ => None,
        }
    }

    /// Computed `Seg2` boundary pieces for a free-form curve: ellipses as four conics, conics,
    /// fit-point splines and supported control splines as Beziers (one per fit-point interval or
    /// knot span). Rational spans that are conics stay conics. None for other curves and for
    /// unsupported higher-degree or rational splines, which stay polylines.
    ///
    /// For a fit-point spline, fit points, parameter intervals, derivative handles, and requested
    /// differentiability define the source curve. For a control spline, control points and knots
    /// define it. This method returns the computed pieces used by sketch profile and editing
    /// operations, document feature construction, and viewport drawing. Each Bezier piece has a
    /// local unit parameter; the source interval is not carried with it. No general positional or
    /// derivative error bound is returned, and the source continuity order does not certify the
    /// rounded pieces' endpoint continuity. Sketch constraints read fit-point endpoint derivatives
    /// from handles where stored; cubic C2 acceleration comes from exact span derivatives. The
    /// viewport osculating-circle control uses these source derivatives too.
    pub fn exact_segs(&self, ci: usize) -> Option<Vec<Seg2>> {
        let cu = self.curves.get(ci)?;
        let pt = |i: &usize| self.point(*i);
        match &cu.kind {
            CurveKind::Ellipse { c, m, r } => {
                let (c, m) = (pt(c)?, pt(m)?);
                let u = m - c;
                let v = u.perp().normalized()? * *r;
                let w = std::f64::consts::FRAC_1_SQRT_2;
                let corners = [c + u, c + v, c - u, c - v];
                Some(
                    (0..4)
                        .map(|i| {
                            let (a, b) = (corners[i], corners[(i + 1) % 4]);
                            Seg2::Conic { a, apex: a + b - c, b, w }
                        })
                        .collect(),
                )
            }
            CurveKind::Conic { a, b, apex, rho } => Some(vec![Seg2::Conic { a: pt(a)?, apex: pt(apex)?, b: pt(b)?, w: rho / (1.0 - rho).max(1e-9) }]),
            CurveKind::Spline { pts, control: false, degree, periodic, handles, .. } => {
                let p: Vec<Vec2> = pts.iter().map(pt).collect::<Option<_>>()?;
                if *degree == 3 && cu.fit_parameters.is_none() {
                    let tangents: Option<Vec<Vec2>> = handles.iter().map(|row| row.first().and_then(pt)).collect();
                    crate::curves::fit_beziers_with_handles(&p, &tangents?, *periodic)
                        .ok()?
                        .into_iter()
                        .map(|[p0, p1, p2, p3]| Some(Seg2::Cubic { p0, p1, p2, p3 }))
                        .collect()
                } else {
                    let tips: Option<Vec<Vec<Vec2>>> = handles.iter().map(|row| row.iter().map(pt).collect()).collect();
                    let tips = tips?;
                    let differentiability = cu.spline_differentiability();
                    let result = if let Some(parameters) = cu.fit_parameters.as_deref() {
                        crate::curves::fit_point_spline_beziers_with_parameters(&p, &tips, *degree, *periodic, differentiability, parameters)
                    } else {
                        crate::curves::fit_point_spline_beziers(&p, &tips, *degree, *periodic, differentiability)
                    };
                    let (spans, _) = result.ok()?;
                    spans.iter().map(|span| fit_spline_segment(span)).collect()
                }
            }
            CurveKind::Spline { pts, control: true, degree, periodic: true, .. } => {
                let p: Vec<Vec2> = pts.iter().map(pt).collect::<Option<_>>()?;
                let pieces = crate::nurbs::closed_control_beziers(&p, *degree)?;
                pieces.iter().map(|piece| solidcraft_geom::bezier(piece)).collect()
            }
            CurveKind::Spline { pts, control: true, degree, nurbs: Some(nurbs), .. } => {
                let p: Vec<Vec2> = pts.iter().map(pt).collect::<Option<_>>()?;
                nurbs.segs(&p, *degree)
            }
            CurveKind::Spline { pts, control: true, degree, nurbs: None, .. } if (*degree as usize) <= cad_values::MAX_BEZIER_DEGREE => {
                let p: Vec<Vec2> = pts.iter().map(pt).collect::<Option<_>>()?;
                let k = (*degree as usize).min(p.len().saturating_sub(1)).max(1);
                Some(crate::curves::bspline_beziers(&p, k).iter().filter_map(|c| solidcraft_geom::bezier(c)).collect())
            }
            _ => None,
        }
    }

    /// The exact [`Seg2`] pieces of a curve of any kind, in the curve's own direction of travel:
    /// lines, circles and arcs from their analytic form, free-form curves through
    /// [`Sketch::exact_segs`]. Empty for a curve with no exact pieces (a spline above
    /// `cad_values::MAX_BEZIER_DEGREE`).
    pub fn exact_pieces(&self, ci: usize) -> Vec<Seg2> {
        match self.exact_segs(ci) {
            Some(segs) => segs,
            None => self.segs(ci),
        }
    }

    /// The unit direction from the corner point `point` into the corner that curves `sides` make
    /// there: halfway between the ways the two leave the point, on their exact tangents. `None`
    /// where they run straight on into each other, or where one does not end at the point.
    pub fn corner_bisector(&self, point: usize, sides: (usize, usize)) -> Option<Vec2> {
        let leaving = |ci: usize| {
            let (a, b) = self.curves.get(ci)?.kind.ends()?;
            let pieces = self.exact_pieces(ci);
            if a == point {
                Some(pieces.first()?.start_tangent())
            } else if b == point {
                Some(-pieces.last()?.end_tangent())
            } else {
                None
            }
        };
        let way = leaving(sides.0)? + leaving(sides.1)?;
        let [x, y, _] = (way.len() > 1e-6).then(|| cad_geom::vector::direction_between([0.0; 3], [way.x, way.y, 0.0])).flatten()?;
        Some(Vec2::new(x, y))
    }

    /// Polyline of a free-form curve (ellipse, spline, conic); other curves: their segments'
    /// polylines.
    pub fn polyline(&self, ci: usize) -> Vec<Vec2> {
        let Some(cu) = self.curves.get(ci) else { return Vec::new() };
        let pt = |i: &usize| self.point(*i);
        match &cu.kind {
            CurveKind::Ellipse { c, m, r } => match (pt(c), pt(m)) {
                (Some(c), Some(m)) => crate::curves::ellipse_polyline(c, m, *r),
                _ => Vec::new(),
            },
            CurveKind::Spline { control: false, degree, .. } if *degree > 3 || cu.fit_parameters.is_some() => {
                self.exact_segs(ci).unwrap_or_default().into_iter().flat_map(|seg| seg.polyline(1e-3)).collect()
            }
            CurveKind::Spline { pts, control, degree, periodic, nurbs, handles, .. } => {
                let p: Option<Vec<Vec2>> = pts.iter().map(pt).collect();
                let handles: Option<Vec<Vec2>> = handles.iter().map(|row| row.first().and_then(pt)).collect();
                match (p, handles) {
                    (Some(p), Some(handles)) if !control && cu.fit_parameters.is_none() => {
                        crate::curves::spline_polyline_with_handles(&p, &handles, *periodic)
                    }
                    (Some(p), Some(_)) | (Some(p), None) => crate::curves::spline_polyline_mode(&p, *control, *degree, *periodic, nurbs.as_ref()),
                    _ => Vec::new(),
                }
            }
            CurveKind::Conic { a, b, apex, rho } => match (pt(a), pt(apex), pt(b)) {
                (Some(a), Some(x), Some(b)) => crate::curves::conic_polyline(a, x, b, *rho),
                _ => Vec::new(),
            },
            _ => {
                let mut out: Vec<Vec2> = Vec::new();
                for s in self.segs(ci) {
                    for q in s.polyline(1e-3) {
                        if out.last().is_none_or(|l| l.dist(q) > 1e-12) {
                            out.push(q);
                        }
                    }
                }
                out
            }
        }
    }

    /// Add a curve of any kind over existing points.
    pub fn add_curve(&mut self, kind: CurveKind, id: Option<&str>) -> Result<usize> {
        self.add_curve_with(kind, id, None)
    }

    /// [`Sketch::add_curve`], with the ids a [`SketchBatch`] keeps when given.
    fn add_curve_with(&mut self, kind: CurveKind, id: Option<&str>, taken: Option<&HashSet<String>>) -> Result<usize> {
        // Most curve kinds finish every fallible check before the push. Cloning a sketch for
        // each one in a batch makes SharedVec copy every earlier curve on each push. Stage only
        // polynomial splines whose derivative rows can still fail after their curve is added.
        let adds_derivative_rows = matches!(
            &kind,
            CurveKind::Spline { control: false, degree: 5 | 7 | 9, handles, .. } if handles.is_empty()
        );
        if adds_derivative_rows {
            let mut candidate = self.clone();
            let index = candidate.add_curve_in_place(kind, id, taken)?;
            *self = candidate;
            Ok(index)
        } else {
            self.add_curve_in_place(kind, id, taken)
        }
    }

    fn add_curve_in_place(&mut self, kind: CurveKind, id: Option<&str>, taken: Option<&HashSet<String>>) -> Result<usize> {
        let ids = kind.point_ids();
        if ids.iter().any(|p| *p >= self.points.len()) {
            return Err(SketchError::Invalid("curve point out of range".into()));
        }
        let differentiability = match &kind {
            CurveKind::Spline { control: true, degree, nurbs, .. } => Some(control_spline_differentiability(*degree, nurbs.as_ref())),
            CurveKind::Spline { control: false, degree, .. } if *degree > 3 => Some(degree.saturating_sub(1) / 2),
            _ => None,
        };
        let fit_parameters = match &kind {
            CurveKind::Spline { pts, control: false, degree, .. } if *degree > 3 => Some((0..pts.len()).map(|index| index as f64).collect()),
            _ => None,
        };
        let prefix = match &kind {
            CurveKind::Line { .. } => "l",
            // As `add_circle`: a radius that is not a number would save and not open again.
            CurveKind::Circle { r, .. } => {
                if !radius_in_range(*r) {
                    return Err(SketchError::Invalid(format!("radius {r}")));
                }
                "c"
            }
            CurveKind::Arc { .. } => "a",
            CurveKind::Ellipse { m, c, r } => {
                if m == c || !radius_in_range(*r) {
                    return Err(SketchError::Invalid("degenerate ellipse".into()));
                }
                "e"
            }
            CurveKind::Spline { pts, control, degree, periodic, nurbs, handles } => {
                if let Some(nurbs) = nurbs {
                    if !*control || *periodic {
                        return Err(SketchError::Invalid("only an open control spline has its own knots".into()));
                    }
                    nurbs.check(pts.len(), *degree)?;
                }
                if pts.len() < 2 || pts.len() > crate::curves::MAX_SPLINE_POINTS || !(1..=cad_values::MAX_BEZIER_DEGREE as u8).contains(degree) {
                    return Err(SketchError::Invalid(format!("a spline needs 2 to 500 points and degree 1 to {}", cad_values::MAX_BEZIER_DEGREE)));
                }
                if !*control && !matches!(*degree, 3 | 5 | 7 | 9) {
                    return Err(SketchError::Invalid("fit-point splines support degrees 3, 5, 7 and 9".into()));
                }
                if *periodic && *control {
                    crate::periodic::validate_closed_control(pts.len(), *degree)?;
                } else if *periodic {
                    if *degree != 3 {
                        return Err(SketchError::Invalid("periodic mode requires a cubic fit spline".into()));
                    }
                    let p = pts
                        .iter()
                        .map(|i| self.point(*i).ok_or_else(|| SketchError::Invalid("missing periodic point".into())))
                        .collect::<Result<Vec<_>>>()?;
                    crate::periodic_beziers(&p)?;
                }
                if !handles.is_empty() {
                    let expected = if *periodic { pts.len().saturating_sub(1) } else { pts.len() };
                    let orders = if *control { 0 } else { usize::from(*degree).saturating_sub(1) / 2 };
                    let handle_ids: Vec<usize> = handles.iter().flatten().copied().collect();
                    if *control
                        || handles.len() != expected
                        || handles.iter().any(|row| row.len() != orders)
                        || handle_ids.iter().any(|point| *point >= self.points.len())
                        || handle_ids.iter().any(|point| pts.contains(point))
                        || handle_ids.iter().copied().collect::<std::collections::BTreeSet<_>>().len() != handle_ids.len()
                    {
                        return Err(SketchError::Invalid("invalid spline derivative handles".into()));
                    }
                }
                "s"
            }
            CurveKind::Conic { rho, .. } => {
                if !(rho.is_finite() && *rho > 1e-6 && *rho < 1.0 - 1e-6) {
                    return Err(SketchError::Invalid("rho must be between 0 and 1".into()));
                }
                "n"
            }
        };
        self.curve_room()?;
        let id = self.new_id(id, prefix, taken)?;
        self.curves.push(Curve {
            id,
            kind,
            construction: false,
            reversed: false,
            link: None,
            centerline: false,
            fixed: false,
            infinite: false,
            spline_handle_of: None,
            spline_control_polygon_of: None,
            differentiability,
            fit_parameters,
            cut_from: None,
        });
        let index = self.curves.len() - 1;
        let needs_derivative_rows = self.curves.get(index).is_some_and(|curve| {
            curve.is_polynomial_fit_point_spline() && matches!(&curve.kind, CurveKind::Spline { control: false, handles, .. } if handles.is_empty())
        });
        if needs_derivative_rows {
            self.add_spline_derivative_rows_in_place(index, taken)?;
        }
        Ok(index)
    }

    fn spline_derivative_handle_tips(&self, curve: usize) -> Result<Option<Vec<Vec<Vec2>>>> {
        let (points, degree, periodic, existing, polynomial) = match self.curves.get(curve) {
            Some(spline @ Curve { kind: CurveKind::Spline { pts, control: false, degree, periodic, handles, .. }, .. }) => {
                (pts.clone(), *degree, *periodic, handles.clone(), spline.is_polynomial_fit_point_spline())
            }
            Some(_) => return Err(SketchError::Invalid("derivative handles require a fit-point spline".into())),
            None => return Err(SketchError::Invalid("unknown spline".into())),
        };
        if !existing.is_empty() {
            return Ok(None);
        }
        let fit: Vec<Vec2> = points
            .iter()
            .map(|point| self.point(*point).ok_or_else(|| SketchError::Invalid("missing spline fit point".into())))
            .collect::<Result<_>>()?;
        let tips = if polynomial {
            crate::curves::default_polynomial_fit_point_spline_handle_tips(&fit, degree, periodic)?
        } else {
            crate::curves::default_fit_point_spline_handle_tips(&fit, degree, periodic)?
        };
        Ok(Some(tips))
    }

    pub(crate) fn add_spline_derivative_rows_in_place(&mut self, curve: usize, taken: Option<&HashSet<String>>) -> Result<()> {
        let Some(tips) = self.spline_derivative_handle_tips(curve)? else {
            return Ok(());
        };
        let total = tips.iter().fold(0usize, |count, row| count.saturating_add(row.len()));
        if self.points.len().saturating_add(total) > crate::limits::max_points() {
            return Err(SketchError::TooLarge);
        }
        let rows = tips
            .into_iter()
            .map(|row| row.into_iter().map(|tip| self.add_point_with(tip, None, taken)).collect::<Result<Vec<_>>>())
            .collect::<Result<Vec<_>>>()?;
        if let Some(CurveKind::Spline { handles, .. }) = self.curves.get_mut(curve).map(|curve| &mut curve.kind) {
            *handles = rows;
            Ok(())
        } else {
            Err(SketchError::Invalid("the fit-point spline disappeared".into()))
        }
    }

    /// Rebuild malformed saved derivative rows from the fit points during document loading.
    /// Returns the old point IDs so the loader can remove any that became orphaned.
    pub fn rebuild_spline_derivative_rows_on_load(&mut self, curve: usize) -> Result<Vec<usize>> {
        let mut candidate = self.clone();
        let old: Vec<usize> = match candidate.curves.get(curve).map(|curve| &curve.kind) {
            Some(CurveKind::Spline { control: false, handles, .. }) => handles.iter().flatten().copied().collect(),
            Some(_) => return Err(SketchError::Invalid("derivative rows can only be rebuilt on a fit-point spline".into())),
            None => return Err(SketchError::Invalid("unknown spline".into())),
        };
        if let Some(CurveKind::Spline { handles, .. }) = candidate.curves.get_mut(curve).map(|curve| &mut curve.kind) {
            *handles = Vec::new();
        }
        candidate.add_spline_derivative_rows_in_place(curve, None)?;
        *self = candidate;
        Ok(old)
    }

    /// Give a fit spline one editable tangent handle at each fit point. The handles begin at the
    /// natural cubic control offsets, preserving its exact curve.
    pub fn add_spline_handles(&mut self, curve: usize) -> Result<()> {
        let mut candidate = self.clone();
        candidate.add_spline_handles_in_place(curve)?;
        candidate.validate_spline_handles()?;
        *self = candidate;
        Ok(())
    }

    /// Reset polynomial derivative handles while retaining their dense point IDs. Unparameterized
    /// cubic fit splines discard their tangent rows instead.
    pub fn reset_spline_derivative_handles(&mut self, curve: usize) -> Result<()> {
        let (points, degree, periodic, differentiability, rows, polynomial) = match self.curves.get(curve) {
            Some(curve @ Curve { kind: CurveKind::Spline { pts, control: false, degree, periodic, handles, .. }, .. }) => {
                (pts.clone(), *degree, *periodic, curve.spline_differentiability(), handles.clone(), curve.is_polynomial_fit_point_spline())
            }
            Some(_) => return Err(SketchError::Invalid("derivative handles can only be reset on a fit-point spline".into())),
            None => return Err(SketchError::Invalid("unknown spline".into())),
        };
        if !polynomial {
            let Some(Curve { kind: CurveKind::Spline { handles, .. }, .. }) = self.curves.get_mut(curve) else {
                return Err(SketchError::Invalid("unknown spline".into()));
            };
            handles.clear();
            return Ok(());
        }
        let fit: Vec<Vec2> = points
            .iter()
            .map(|point| self.point(*point).ok_or_else(|| SketchError::Invalid("missing spline fit point".into())))
            .collect::<Result<_>>()?;
        let defaults = crate::curves::default_polynomial_fit_point_spline_handle_tips(&fit, degree, periodic)?;
        if rows.len() != defaults.len() {
            return Err(SketchError::Invalid("spline derivative rows do not match its fit points".into()));
        }
        let max_order = usize::from(degree.saturating_sub(1)) / 2;
        let hidden_count = usize::from(differentiability.saturating_sub(max_order as u8));
        let first_hidden_slot = max_order.saturating_sub(hidden_count);
        for (row_index, (ids, values)) in rows.iter().zip(defaults).enumerate() {
            for (slot, (id, value)) in ids.iter().zip(values).enumerate() {
                let solver_owned = row_index > 0 && row_index + 1 < rows.len() && (first_hidden_slot..max_order).contains(&slot);
                if !solver_owned {
                    let Some(point) = self.points.get_mut(*id) else {
                        return Err(SketchError::Invalid("missing spline derivative point".into()));
                    };
                    point.pos = value;
                }
            }
        }
        self.refresh_spline_derivative_cache()
    }

    /// Whether this curve is an owned side of a control spline.
    pub fn is_control_polygon_segment(&self, index: usize) -> bool {
        self.curves.get(index).is_some_and(|curve| curve.spline_control_polygon_of.is_some())
    }

    /// Add selectable construction segments that share the spline's actual control points.
    pub fn add_spline_control_polygon(&mut self, index: usize) -> Result<Vec<usize>> {
        let Some(Curve { id, link: None, kind: CurveKind::Spline { pts, control: true, periodic, .. }, .. }) = self.curves.get(index) else {
            return Err(SketchError::Invalid("a control polygon requires an editable control point spline".into()));
        };
        let sides: Vec<_> = control_polygon_sides(pts, *periodic).collect();
        let id = id.clone();
        self.spline_handles_allowed(&id)?;
        if self.curves.iter().any(|c| c.spline_control_polygon_of.as_deref() == Some(id.as_str())) {
            return Err(SketchError::Invalid("the spline already has a control polygon".into()));
        }
        if self.curves.len().saturating_add(sides.len()) > crate::limits::max_curves() {
            return Err(SketchError::TooLarge);
        }
        let mut candidate = self.clone();
        let mut created = Vec::with_capacity(sides.len());
        for (a, b) in sides {
            let name = candidate.fresh("h")?;
            let line = candidate.add_line_pts(a, b, Some(&name))?;
            if let Some(segment) = candidate.curves.get_mut(line) {
                segment.construction = true;
                segment.spline_control_polygon_of = Some(id.clone());
            }
            created.push(line);
        }
        candidate.validate_spline_handles()?;
        *self = candidate;
        Ok(created)
    }

    /// Fit splines whose visible derivative handles still match the defaults from their fit
    /// points, so a fit-point drag can keep the natural interpolation policy.
    pub fn natural_handle_splines(&self) -> Vec<usize> {
        (0..self.curves.len())
            .filter(|&curve| {
                self.natural_handles(curve).is_some_and(|(ids, natural)| {
                    ids.iter().zip(&natural).all(|(id, b)| self.point(*id).is_some_and(|a| a.dist(*b) <= 1e-6 * (1.0 + b.len())))
                })
            })
            .collect()
    }

    /// Put visible derivative handles of `curves` back where their fit points put them. Hidden
    /// continuity values remain solver-owned and are refreshed after the solve.
    pub fn renew_natural_handles(&mut self, curves: &[usize]) {
        self.renew_natural_handles_with_fixed(curves, &[]);
    }

    /// [`Sketch::renew_natural_handles`], leaving explicitly held points where the caller put
    /// them even when the spline's natural handles would otherwise move them.
    pub fn renew_natural_handles_with_fixed(&mut self, curves: &[usize], fixed: &[usize]) {
        // A handle held in place (fixed, or by a Fix constraint) stays where it is.
        let mut locked = self.locked_points();
        for point in fixed {
            if let Some(is_locked) = locked.get_mut(*point) {
                *is_locked = true;
            }
        }
        for &curve in curves {
            let Some((ids, natural)) = self.natural_handles(curve) else { continue };
            for (id, at) in ids.iter().zip(natural) {
                if locked.get(*id).copied() == Some(false)
                    && let Some(point) = self.points.get_mut(*id)
                {
                    point.pos = at;
                }
            }
        }
    }

    /// The tangent handles a move of the points `moved` carries along, each with its offset from
    /// its fit point: the handle at every moved fit point of a fit spline that is not in
    /// `natural` (whose handles [`Sketch::renew_natural_handles`] places). A handle that moves
    /// itself or is held in place is not carried. Carried, both arms of a fit point's tangent
    /// guide keep their direction and length, so the curve keeps its shape round that point.
    pub fn carried_spline_handles(&self, moved: impl IntoIterator<Item = usize>, natural: &[usize]) -> Vec<(usize, usize, Vec2)> {
        let mut is_moved = vec![false; self.points.len()];
        for q in moved {
            if let Some(m) = is_moved.get_mut(q) {
                *m = true;
            }
        }
        let moving = |q: usize| is_moved.get(q).copied().unwrap_or(false);
        let locked = self.locked_points();
        let mut carried = Vec::new();
        for (index, curve) in self.curves.iter().enumerate() {
            let CurveKind::Spline { pts, control: false, periodic, handles, .. } = &curve.kind else { continue };
            if handles.is_empty() || natural.contains(&index) {
                continue;
            }
            for (k, row) in handles.iter().enumerate() {
                // A closed spline's last fit point closes it at its first and shares its handle.
                let closing = if *periodic && k == 0 { pts.last().copied() } else { None };
                let Some(fit) = pts.get(k).copied().into_iter().chain(closing).find(|&q| moving(q)) else { continue };
                for &handle in row {
                    if moving(handle) || locked.get(handle).copied().unwrap_or(true) {
                        continue;
                    }
                    if let (Some(at), Some(from)) = (self.point(handle), self.point(fit)) {
                        carried.push((handle, fit, at - from));
                    }
                }
            }
        }
        carried
    }

    /// Put each handle of `carried` (see [`Sketch::carried_spline_handles`]) at its offset from
    /// where its fit point is now.
    pub fn carry_spline_handles(&mut self, carried: &[(usize, usize, Vec2)]) {
        for &(handle, fit, offset) in carried {
            if let Some(at) = self.point(fit)
                && let Some(point) = self.points.get_mut(handle)
            {
                point.pos = at + offset;
            }
        }
    }

    /// Visible handle point IDs and their default positions, excluding solver-owned cache slots.
    fn natural_handles(&self, curve: usize) -> Option<(Vec<usize>, Vec<Vec2>)> {
        let curve = self.curves.get(curve)?;
        let CurveKind::Spline { pts, control: false, periodic, degree, handles, .. } = &curve.kind else {
            return None;
        };
        if handles.is_empty() {
            return None;
        }
        let fit: Vec<Vec2> = pts.iter().map(|i| self.point(*i)).collect::<Option<_>>()?;
        let defaults = if curve.is_polynomial_fit_point_spline() {
            crate::curves::default_polynomial_fit_point_spline_handle_tips(&fit, *degree, *periodic).ok()?
        } else {
            crate::curves::default_fit_point_spline_handle_tips(&fit, *degree, *periodic).ok()?
        };
        let mut ids = Vec::new();
        let mut natural = Vec::new();
        let max_order = usize::from(degree.saturating_sub(1)) / 2;
        let hidden_count = usize::from(curve.spline_differentiability().saturating_sub(max_order as u8));
        let first_hidden_slot = max_order.saturating_sub(hidden_count);
        let row_count = handles.len();
        for (row_index, (row, defaults)) in handles.iter().zip(defaults).enumerate() {
            for (slot, (handle, tip)) in row.iter().zip(defaults).enumerate() {
                let solver_owned = row_index > 0 && row_index + 1 < row_count && (first_hidden_slot..max_order).contains(&slot);
                if !solver_owned {
                    ids.push(*handle);
                    natural.push(tip);
                }
            }
        }
        (natural.len() == ids.len()).then_some((ids, natural))
    }

    /// Add tangent guide lines to fit splines that have derivative rows but no guides.
    pub fn add_missing_spline_handles(&mut self) -> Result<()> {
        let missing: Vec<usize> = self
            .curves
            .iter()
            .enumerate()
            .filter_map(|(index, curve)| match curve.kind {
                CurveKind::Spline { control: false, periodic, ref pts, .. }
                    if curve.spline_handle_of.is_none()
                        && !self.curves.iter().any(|helper| helper.spline_handle_of.as_deref() == Some(curve.id.as_str()))
                        && curve.link.is_none()
                        && !self.is_freeform_offset_output(&curve.id)
                        && !self.offsets.iter().any(|offset| offset.owns_output(&curve.id)) =>
                {
                    let _ = periodic;
                    (!pts.is_empty()).then_some(index)
                }
                _ => None,
            })
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let mut candidate = self.clone();
        for index in missing {
            candidate.add_spline_handles_in_place(index)?;
        }
        candidate.validate_spline_handles()?;
        *self = candidate;
        Ok(())
    }

    /// Why the spline `spline_id` may not take tangent handles, if it may not. An equation places
    /// its fit points, a pattern moves its copies' points, an offset rebuilds its output: none of
    /// them would carry free handles along.
    fn spline_handles_allowed(&self, spline_id: &str) -> Result<()> {
        if self.equations.iter().any(|equation| equation.curve == spline_id) {
            return Err(SketchError::Invalid("an equation curve's shape comes from its formula; it has no tangent handles".into()));
        }
        if self
            .patterns
            .iter()
            .any(|pattern| pattern.contains(spline_id) || pattern.instances.iter().any(|i| i.curves.iter().any(|c| c == spline_id)))
        {
            return Err(SketchError::Invalid("a patterned spline has no tangent handles".into()));
        }
        if self.is_freeform_offset_output(spline_id) || self.offsets.iter().any(|offset| offset.owns_output(spline_id)) {
            return Err(SketchError::Invalid("an offset's spline follows its source; it has no tangent handles".into()));
        }
        Ok(())
    }

    /// Where the tangent handles of fit spline `curve` start, one per fit point (as
    /// [`Sketch::add_spline_handles`] would place them: on the curve's own tangents), while it has
    /// none stored. `None` for a spline that has handles already or cannot take them (a control
    /// point, projected, equation, patterned or offset spline). A selected spline shows these, and
    /// the first drag of one stores them (#6502).
    pub fn spline_handle_preview(&self, curve: usize) -> Option<Vec<Vec2>> {
        let curve_data = self.curves.get(curve)?;
        if curve_data.is_chord_scaled_cubic_fit_point_spline() && matches!(&curve_data.kind, CurveKind::Spline { handles, .. } if !handles.is_empty())
        {
            return None;
        }
        self.spline_derivative_preview(curve, 1)
    }

    /// Handle tips for a derivative order at each fit point, including handles the solver owns.
    pub fn spline_derivative_preview(&self, curve: usize, order: usize) -> Option<Vec<Vec2>> {
        let curve_data = self.curves.get(curve)?;
        let Curve { id, link: None, kind: CurveKind::Spline { pts, control: false, periodic, degree, handles, .. }, .. } = curve_data else {
            return None;
        };
        if order == 0 || order > usize::from(degree.saturating_sub(1) / 2) || self.spline_handles_allowed(id).is_err() {
            return None;
        }
        let fit: Vec<Vec2> = pts.iter().map(|point| self.point(*point)).collect::<Option<_>>()?;
        let expected_count = if *periodic { pts.len().saturating_sub(1) } else { pts.len() };
        if handles.len() == expected_count && handles.iter().all(|row| row.len() == usize::from(degree.saturating_sub(1) / 2)) {
            return handles.iter().map(|row| self.point(*row.get(order - 1)?)).collect();
        }
        let defaults = if curve_data.is_polynomial_fit_point_spline() {
            crate::curves::default_polynomial_fit_point_spline_handle_tips(&fit, *degree, *periodic)
        } else {
            crate::curves::default_fit_point_spline_handle_tips(&fit, *degree, *periodic)
        };
        defaults.ok()?.into_iter().map(|row| row.get(order - 1).copied()).collect()
    }

    /// Osculating circles at the fit points of an open degree-five, seven or nine fit spline, or a C2 polynomial cubic.
    /// Interior points use the outgoing span; the final point uses the incoming span. Where stored, the source
    /// derivative handles define each circle; cubic acceleration comes from the exact span derivative.
    pub fn spline_osculating_circles(&self, curve: usize) -> Option<Vec<Option<(Vec2, f64)>>> {
        let spline = self.curves.get(curve)?;
        if !matches!(spline.kind, CurveKind::Spline { control: false, degree: 5 | 7 | 9, periodic: false, .. })
            && !(matches!(spline.kind, CurveKind::Spline { control: false, degree: 3, periodic: false, .. })
                && spline.is_polynomial_fit_point_spline()
                && spline.spline_differentiability() >= 2)
        {
            return None;
        }
        let CurveKind::Spline { pts, degree, .. } = &spline.kind else { return None };
        let fit_points: Vec<Vec2> = pts.iter().map(|point| self.point(*point)).collect::<Option<_>>()?;
        let tangent_tips = self.spline_derivative_preview(curve, 1)?;
        let acceleration_tips = (*degree > 3).then(|| self.spline_derivative_preview(curve, 2)).flatten();
        let segs = self.exact_segs(curve)?;
        let mut circles = Vec::with_capacity(fit_points.len());
        for (index, point) in fit_points.iter().copied().enumerate() {
            let at_end = index + 1 == fit_points.len();
            let mut tips = Vec::with_capacity(2);
            tips.push(*tangent_tips.get(index)?);
            if let Some(acceleration_tips) = &acceleration_tips {
                tips.push(*acceleration_tips.get(index)?);
            }
            let derivatives = solidcraft_kernel::curves::fit_point_spline_endpoint_derivatives(point, &tips, at_end).ok()?;
            let tangent = *derivatives.first()?;
            let acceleration = derivatives.get(1).copied().or_else(|| {
                let span = if at_end { segs.last()? } else { segs.get(index)? };
                span.derivatives(if at_end { 1.0 } else { 0.0 }, 2)?.get(1).copied()
            });
            circles.push(acceleration.and_then(|acceleration| spline_osculating_circle(point, tangent, acceleration)));
        }
        Some(circles)
    }

    fn add_spline_handles_in_place(&mut self, curve: usize) -> Result<()> {
        let (points, periodic, spline_id) = match self.curves.get(curve) {
            Some(Curve { id, link: None, kind: CurveKind::Spline { pts, control: false, periodic, .. }, .. }) => (pts.clone(), *periodic, id.clone()),
            Some(_) => return Err(SketchError::Invalid("tangent handles require a fit spline".into())),
            None => return Err(SketchError::Invalid("unknown spline".into())),
        };
        self.spline_handles_allowed(&spline_id)?;
        self.add_spline_derivative_rows_in_place(curve, None)?;
        let handles: Vec<usize> = match self.curves.get(curve).map(|curve| &curve.kind) {
            Some(CurveKind::Spline { handles, .. }) => handles.iter().filter_map(|row| row.first().copied()).collect(),
            _ => return Err(SketchError::Invalid("the fit-point spline disappeared".into())),
        };
        let count = if periodic { points.len().saturating_sub(1) } else { points.len() };
        if handles.len() != count {
            return Err(SketchError::Invalid("the spline's tangent rows are incomplete".into()));
        }
        let helper_count = self.curves.iter().filter(|candidate| candidate.spline_handle_of.as_deref() == Some(spline_id.as_str())).count();
        if helper_count == count {
            return Ok(());
        }
        if helper_count != 0 || self.curves.len().saturating_add(count) > crate::limits::max_curves() {
            return Err(SketchError::Invalid("the spline's tangent guides are incomplete".into()));
        }
        for (index, (point, handle)) in points.iter().take(count).zip(handles).enumerate() {
            let (start, end) = if !periodic && index + 1 == points.len() { (handle, *point) } else { (*point, handle) };
            let id = self.fresh("h")?;
            let line = self.add_line_pts(start, end, Some(&id))?;
            if let Some(curve) = self.curves.get_mut(line) {
                curve.construction = true;
                curve.spline_handle_of = Some(spline_id.clone());
            }
        }
        Ok(())
    }

    /// Discard damaged tangent guide lines on load while retaining derivative rows and point IDs.
    pub fn discard_spline_handles_on_load(&mut self, id: &str) {
        let removed: Vec<_> =
            self.curves.iter().enumerate().filter(|(_, curve)| curve.spline_handle_of.as_deref() == Some(id)).map(|(index, _)| index).collect();
        self.drop_curves(&removed);
    }

    /// Refuse a point past the range a sketch takes ([`MAX_COORD`]). The design reader checks the
    /// range of numbers written with a decimal point, but an older design's upgrade steps read a
    /// sketch before that check, and a whole number such as `18446744073709551615` passes it.
    pub fn validate_point_positions(&self) -> Result<()> {
        match self.points.iter().find(|p| !in_range(p.pos)) {
            Some(p) => Err(SketchError::Invalid(format!("point {} is outside the range of a sketch (±{MAX_COORD} mm)", p.id))),
            None => Ok(()),
        }
    }

    /// Refuse malformed persisted spline guides before they reach sketch evaluation.
    pub fn validate_spline_handles(&self) -> Result<()> {
        let mut work = 0usize;
        let mut helper_lines_by_parent = std::collections::BTreeMap::<&str, Vec<&Curve>>::new();
        let mut spline_types = std::collections::BTreeMap::<&str, bool>::new();
        for curve in &self.curves {
            if let Some(parent) = curve.spline_guide_owner() {
                helper_lines_by_parent.entry(parent).or_default().push(curve);
            }
            if let CurveKind::Spline { control, .. } = curve.kind {
                spline_types.insert(curve.id.as_str(), control);
            }
        }
        for spline in &self.curves {
            let CurveKind::Spline { pts, control, degree, periodic, handles, .. } = &spline.kind else {
                if spline.fit_parameters.is_some() {
                    return Err(SketchError::Invalid("only a fit-point spline can store parameter values".into()));
                }
                continue;
            };
            let fit_parameters = &spline.fit_parameters;
            let helper_lines = helper_lines_by_parent.get(spline.id.as_str()).map_or(&[][..], Vec::as_slice);
            if *control {
                if !handles.is_empty() || fit_parameters.is_some() {
                    return Err(SketchError::Invalid("a control spline cannot have fit-point derivative handles".into()));
                }
                if !helper_lines.is_empty() {
                    work = work.saturating_add(pts.len()).saturating_add(helper_lines.len());
                    if work > 1_000_000 {
                        return Err(SketchError::Invalid("invalid spline control polygon".into()));
                    }
                    let undirected = |(a, b): (usize, usize)| (a.min(b), a.max(b));
                    let mut expected: Vec<_> = control_polygon_sides(pts, *periodic).map(undirected).collect();
                    let mut actual: Vec<_> = helper_lines
                        .iter()
                        .filter_map(|line| match line.kind {
                            CurveKind::Line { a, b } if line.construction && !line.centerline && !line.infinite && a != b => Some(undirected((a, b))),
                            _ => None,
                        })
                        .collect();
                    expected.sort_unstable();
                    actual.sort_unstable();
                    if actual != expected || actual.len() != helper_lines.len() {
                        return Err(SketchError::Invalid("invalid spline control polygon segments".into()));
                    }
                }
                continue;
            }

            let order_count = usize::from(degree.saturating_sub(1)) / 2;
            let expected_count = if *periodic { pts.len().saturating_sub(1) } else { pts.len() };
            let handle_ids: Vec<usize> = handles.iter().flatten().copied().collect();
            let legacy_cubic = *degree == 3 && fit_parameters.is_none();
            if legacy_cubic && spline.differentiability.is_some() {
                return Err(SketchError::Invalid("an unparameterized cubic fit spline cannot store differentiability".into()));
            }
            if legacy_cubic && handles.is_empty() {
                if !helper_lines.is_empty() {
                    return Err(SketchError::Invalid("invalid spline tangent construction lines".into()));
                }
                continue;
            }
            work = work.saturating_add(pts.len()).saturating_add(handle_ids.len()).saturating_add(helper_lines.len());
            if work > 1_000_000
                || handles.len() != expected_count
                || handles.iter().any(|row| row.len() != order_count)
                || fit_parameters.as_ref().is_some_and(|values| {
                    values.len() != pts.len()
                        || values.iter().any(|value| !value.is_finite() || value.abs() > crate::MAX_COORD)
                        || values.iter().zip(values.iter().skip(1)).any(|(a, b)| b - a <= 1e-12)
                })
                || handle_ids.iter().any(|point| *point >= self.points.len() || pts.contains(point))
                || handle_ids.iter().copied().collect::<std::collections::BTreeSet<_>>().len() != handle_ids.len()
            {
                return Err(SketchError::Invalid("invalid spline derivative handles".into()));
            }
            if !legacy_cubic && (fit_parameters.is_none() || spline.differentiability.is_none()) {
                return Err(SketchError::Invalid("a polynomial fit-point spline needs parameter values and differentiability".into()));
            }
            let differentiability = spline.spline_differentiability();
            let min_continuity = degree.saturating_sub(1) / 2;
            if differentiability < min_continuity || differentiability >= *degree {
                return Err(SketchError::Invalid("fit-point spline differentiability is outside the supported range".into()));
            }
            let fit: Vec<Vec2> = pts
                .iter()
                .map(|point| self.point(*point).ok_or_else(|| SketchError::Invalid("missing spline point".into())))
                .collect::<Result<_>>()?;
            let tips: Vec<Vec<Vec2>> = handles
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|point| self.point(*point).ok_or_else(|| SketchError::Invalid("missing spline derivative handle".into())))
                        .collect()
                })
                .collect::<Result<_>>()?;
            crate::curves::fit_point_spline_beziers_with_parameters(
                &fit,
                &tips,
                *degree,
                *periodic,
                differentiability,
                fit_parameters.as_deref().unwrap_or(&[]),
            )?;

            if !helper_lines.is_empty() {
                if helper_lines.len() != expected_count {
                    return Err(SketchError::Invalid("invalid spline tangent guide count".into()));
                }
                let expected: std::collections::BTreeSet<(usize, usize)> = pts
                    .iter()
                    .take(expected_count)
                    .zip(handles.iter())
                    .filter_map(|(fit, row)| row.first().map(|handle| ((*fit).min(*handle), (*fit).max(*handle))))
                    .collect();
                let actual: std::collections::BTreeSet<(usize, usize)> = helper_lines
                    .iter()
                    .filter(|line| line.construction)
                    .filter_map(|line| match line.kind {
                        CurveKind::Line { a, b } if !line.centerline && !line.infinite && a != b => Some((a.min(b), a.max(b))),
                        _ => None,
                    })
                    .collect();
                if actual != expected || actual.len() != helper_lines.len() {
                    return Err(SketchError::Invalid("invalid spline tangent construction lines".into()));
                }
            }
        }
        let noneditable = self.noneditable_derivative_points();
        for constraint in &self.constraints {
            let (points, curves) = constraint.kind.indices();
            let refers_to_noneditable = points.iter().any(|point| noneditable.contains(point))
                || curves.iter().any(|index| {
                    self.curves.get(*index).is_some_and(|curve| {
                        curve.spline_handle_of.is_some() && curve.kind.point_ids().into_iter().any(|point| noneditable.contains(&point))
                    })
                });
            if refers_to_noneditable {
                return Err(SketchError::Invalid("non-editable spline derivative points cannot be constrained".into()));
            }
        }
        for curve in &self.curves {
            if let Some(parent) = curve.spline_guide_owner()
                && (spline_types.get(parent) != Some(&curve.spline_control_polygon_of.is_some())
                    || (curve.spline_handle_of.is_some() && curve.spline_control_polygon_of.is_some())
                    || !matches!(curve.kind, CurveKind::Line { .. })
                    || !curve.construction)
            {
                return Err(SketchError::Invalid("invalid spline construction guide".into()));
            }
        }
        Ok(())
    }

    /// Remove curves (by index) and then any points no longer used by a curve (except the
    /// origin and free points, and a removed ellipse's centre while one of its axes stays, as a
    /// Center Rectangle's centre stays), and constraints that referred to removed entities.
    pub fn remove_curves(&mut self, which: &[usize]) {
        let mut which = which.to_vec();
        let removed_ids: std::collections::BTreeSet<String> = which
            .iter()
            .filter_map(|index| self.curves.get(*index))
            .filter(|curve| matches!(curve.kind, CurveKind::Spline { .. }))
            .map(|curve| curve.id.clone())
            .collect();
        for (index, curve) in self.curves.iter().enumerate() {
            if curve.spline_guide_owner().is_some_and(|parent| removed_ids.contains(parent)) {
                which.push(index);
            }
        }
        let removed_handles: std::collections::BTreeSet<String> =
            which.iter().filter_map(|index| self.curves.get(*index)).filter_map(|curve| curve.spline_guide_owner().map(str::to_owned)).collect();
        if !removed_handles.is_empty() {
            for (index, curve) in self.curves.iter().enumerate() {
                if curve.spline_guide_owner().is_some_and(|parent| removed_handles.contains(parent)) {
                    which.push(index);
                }
            }
        }
        which.sort_unstable();
        which.dedup();
        let mut owned: Vec<usize> = Vec::new();
        for (i, c) in self.curves.iter().enumerate() {
            if which.contains(&i) {
                owned.extend(c.kind.point_ids());
            }
        }
        // An ellipse going while one of its axes stays leaves its centre, which still bisects
        // them, as a Center Rectangle's centre stays with its edges gone.
        let centres: Vec<usize> = which
            .iter()
            .filter_map(|&e| {
                let CurveKind::Ellipse { c, .. } = self.curves.get(e)?.kind else { return None };
                let (major, minor) = self.ellipse_axis_lines(e)?;
                [major.map(|(l, _)| l), minor.map(|(l, ..)| l)].into_iter().flatten().any(|l| !which.contains(&l)).then_some(c)
            })
            .collect();
        owned.retain(|p| !centres.contains(p));
        let on_ends = self.points_on_ends_of(&which);
        self.drop_curves(&which);
        for (p, q) in on_ends {
            // Only a full sketch refuses one more; the point then comes loose as before.
            let _ = self.add_constraint(ConstraintKind::Coincident { p, q }, None);
        }
        let mut orphans: Vec<usize> = owned.into_iter().filter(|p| *p != 0 && !self.point_used_by_curve(*p)).collect();
        orphans.sort_unstable();
        orphans.dedup();
        self.keep_ties_through(&orphans);
        self.remove_points(&orphans);
        self.prune_links();
        // A source deleted by id leaves its pieces plain curves of the sketch (#8979).
        self.release_cut_pieces();
        self.prune_patterns();
        let axes = self.prune_groups();
        self.remove_group_axes(axes);
        self.prune_patterns();
    }

    /// Points held on one of the curves `which` exactly at one of its ends, and that end: a point
    /// on a curve at its end meets whatever else ends there, so when the curve goes the two are
    /// tied instead of coming apart (a trimmed circle ending on a line where a fillet starts kept
    /// its end there only through the line). Pairs already in one coincident group are left out.
    fn points_on_ends_of(&self, which: &[usize]) -> Vec<(usize, usize)> {
        let mut groups: Vec<usize> = (0..self.points.len()).collect();
        for c in &self.constraints {
            if let ConstraintKind::Coincident { p, q } = c.kind
                && p < groups.len()
                && q < groups.len()
            {
                union(&mut groups, p, q);
            }
        }
        let mut pairs = Vec::new();
        for k in &self.constraints {
            let ConstraintKind::PointOnCurve { p, c } = k.kind else { continue };
            let Some((a, b)) = which.contains(&c).then(|| self.curves.get(c).and_then(|k| k.kind.ends())).flatten() else { continue };
            let Some(at) = self.point(p) else { continue };
            for end in [a, b] {
                let Some(e) = self.point(end) else { continue };
                if end != p && at.dist(e) <= crate::END_TOL && find(&mut groups, p) != find(&mut groups, end) {
                    union(&mut groups, p, end);
                    pairs.push((p, end));
                }
            }
        }
        pairs
    }

    /// Points held together only through points about to go stay together: two rectangles'
    /// corners made coincident with one arc end are tied to each other when a trim takes that
    /// end away, instead of coming apart where they still meet.
    pub(crate) fn keep_ties_through(&mut self, gone: &[usize]) {
        if gone.is_empty() {
            return;
        }
        let gone: std::collections::BTreeSet<usize> = gone.iter().copied().collect();
        let n = self.points.len();
        // Coincident groups with every point, and with the points that stay only.
        let (mut all, mut kept): (Vec<usize>, Vec<usize>) = ((0..n).collect(), (0..n).collect());
        for c in &self.constraints {
            if let ConstraintKind::Coincident { p, q } = c.kind {
                union(&mut all, p, q);
                if !gone.contains(&p) && !gone.contains(&q) {
                    union(&mut kept, p, q);
                }
            }
        }
        let mut first = std::collections::BTreeMap::<usize, usize>::new();
        let mut ties = Vec::new();
        for x in (0..n).filter(|x| !gone.contains(x)) {
            let group = find(&mut all, x);
            match first.get(&group).copied() {
                None => {
                    first.insert(group, x);
                }
                Some(f) if find(&mut kept, f) != find(&mut kept, x) => {
                    union(&mut kept, f, x);
                    ties.push((f, x));
                }
                Some(_) => {}
            }
        }
        for (p, q) in ties {
            // Only a full sketch refuses one more; the points then come apart as before.
            let _ = self.add_constraint(ConstraintKind::Coincident { p, q }, None);
        }
    }

    pub(crate) fn point_used_by_curve(&self, p: usize) -> bool {
        self.curves.iter().any(|c| c.kind.uses(p))
    }

    /// Remove curves only (points stay), remapping constraints.
    pub(crate) fn drop_curves(&mut self, which: &[usize]) {
        self.prune_offsets_for_removed_curves(which);
        let removed: std::collections::BTreeSet<String> = which.iter().filter_map(|i| self.curves.get(*i).map(|c| c.id.clone())).collect();
        self.prune_equations(&removed);
        let which: std::collections::BTreeSet<_> = which.iter().copied().collect();
        let mut cmap = vec![None; self.curves.len()];
        let mut n = 0;
        for (i, slot) in cmap.iter_mut().enumerate() {
            if !which.contains(&i) {
                *slot = Some(n);
                n += 1;
            }
        }
        let mut idx = 0;
        self.curves.retain(|_| {
            let k = !which.contains(&idx);
            idx += 1;
            k
        });
        let cm = |i: usize| cmap.get(i).copied().flatten();
        let pm = |i: usize| Some(i);
        self.constraints.retain_mut(|c| c.kind.remap(&pm, &cm));
    }

    /// Remove points (never the origin) and every curve/constraint using them.
    pub fn remove_points(&mut self, which: &[usize]) {
        if which.is_empty() {
            return;
        }
        let gone = |p: usize| p != 0 && which.contains(&p);
        let mut dead_curves: Vec<usize> =
            self.curves.iter().enumerate().filter(|(_, c)| c.kind.point_ids().into_iter().any(gone)).map(|(i, _)| i).collect();
        // A spline that goes takes its tangent lines (#6502): none is left without its spline.
        let dead_splines: std::collections::BTreeSet<String> = dead_curves
            .iter()
            .filter_map(|i| self.curves.get(*i))
            .filter(|c| matches!(&c.kind, CurveKind::Spline { .. }))
            .map(|c| c.id.clone())
            .collect();
        for (i, c) in self.curves.iter().enumerate() {
            if c.spline_guide_owner().is_some_and(|parent| dead_splines.contains(parent)) && !dead_curves.contains(&i) {
                dead_curves.push(i);
            }
        }
        dead_curves.sort_unstable();
        // Points only a removed curve owned go too when nothing else uses them: an offset's
        // generated points, and a removed spline's handle points.
        let private = dead_curves
            .iter()
            .filter_map(|i| self.curves.get(*i))
            .flat_map(|c| match &c.kind {
                _ if self.is_freeform_offset_output(&c.id) => c.kind.point_ids(),
                CurveKind::Spline { handles, .. } => handles.iter().flatten().copied().collect(),
                _ => Vec::new(),
            })
            .collect::<std::collections::BTreeSet<_>>();
        self.drop_curves(&dead_curves);
        let mut removed = which.iter().copied().filter(|i| *i != 0).collect::<std::collections::BTreeSet<_>>();
        // Keep any node still named by a surviving curve or constraint.
        let referenced = self.curves.iter().flat_map(|c| c.kind.point_ids()).collect::<std::collections::BTreeSet<_>>();
        let constraint_points = std::cell::RefCell::new(std::collections::BTreeSet::new());
        for constraint in &self.constraints {
            let mut kind = constraint.kind.clone();
            kind.remap(
                &|p| {
                    constraint_points.borrow_mut().insert(p);
                    Some(p)
                },
                &Some,
            );
        }
        let constraint_points = constraint_points.into_inner();
        for index in private {
            if index != 0 && !referenced.contains(&index) && !constraint_points.contains(&index) {
                removed.insert(index);
            }
        }
        let gone = |p: usize| removed.contains(&p);
        let mut pmap = vec![None; self.points.len()];
        let mut n = 0;
        for (i, slot) in pmap.iter_mut().enumerate() {
            if !gone(i) {
                *slot = Some(n);
                n += 1;
            }
        }
        let pm = |i: usize| pmap.get(i).copied().flatten();
        for c in &mut self.curves {
            c.kind.map_points(&|i| pm(i).unwrap_or(0));
        }
        let cm = |i: usize| Some(i);
        self.constraints.retain_mut(|c| c.kind.remap(&pm, &cm));
        let mut idx = 0;
        self.points.retain(|_| {
            let k = !gone(idx);
            idx += 1;
            k
        });
        self.prune_links();
        self.prune_patterns();
        let axes = self.prune_groups();
        self.remove_group_axes(axes);
        self.prune_patterns();
    }

    /// Resolve a point reference: a point id (`origin`, `l1.end`, `p3`) or `<curve>.start|end|center`.
    pub fn resolve_point(&self, r: &str) -> Option<usize> {
        if let Some(i) = self.point_index(r) {
            return Some(i);
        }
        let (cid, role) = r.rsplit_once('.')?;
        Self::curve_point(self.curves.get(self.curve_index(cid)?)?, role)
    }

    /// The point a reference names, read as [`Sketch::resolve_point`] reads it. A point that a
    /// coincident constraint merged into another keeps its id through its curve (`c1.center`), so
    /// features naming sketch points find it as the sketch commands do (#24862).
    pub fn point_by_ref(&self, r: &str) -> Option<&SPoint> {
        self.points.get(self.resolve_point(r)?)
    }

    /// The point a role (`start`, `end`, `center`, `major` or `apex`) names on a curve. A reversed
    /// curve swaps its start and end, so they keep their as-drawn meaning.
    pub(crate) fn curve_point(c: &Curve, role: &str) -> Option<usize> {
        let role = match (role, c.reversed) {
            ("start", true) => "end",
            ("end", true) => "start",
            (r, _) => r,
        };
        match (&c.kind, role) {
            (CurveKind::Circle { c, .. }, "center") | (CurveKind::Arc { c, .. }, "center") | (CurveKind::Ellipse { c, .. }, "center") => Some(*c),
            (CurveKind::Ellipse { m, .. }, "major") => Some(*m),
            (CurveKind::Conic { apex, .. }, "apex") => Some(*apex),
            (k, "start") => k.ends().map(|e| e.0),
            (k, "end") => k.ends().map(|e| e.1),
            _ => None,
        }
    }

    /// Axis-aligned bounds of all geometry (for views). An arc's are exact: its polyline's points
    /// need not reach the circle's extremes (a whole circle is one arc, whose chords start at its
    /// start angle), so the quarter points it sweeps through are added.
    pub fn bounds(&self) -> Option<(Vec2, Vec2)> {
        let extremes = |s: &Seg2| -> Vec<Vec2> {
            let Seg2::Arc { center, radius, start, sweep } = *s else { return Vec::new() };
            let (lo, hi) = if sweep >= 0.0 { (start, start + sweep) } else { (start + sweep, start) };
            let quarter = std::f64::consts::FRAC_PI_2;
            let first = (lo / quarter).ceil() as i64;
            let last = (hi / quarter).floor() as i64;
            if !(lo.is_finite() && hi.is_finite()) || last - first > 4 {
                return Vec::new();
            }
            (first..=last).map(|k| center + Vec2::from_angle(k as f64 * quarter) * radius).collect()
        };
        let b: Aabb2 = (0..self.curves.len())
            .flat_map(|i| self.segs(i))
            .flat_map(|s| {
                let mut pts = s.polyline(0.5);
                pts.extend(extremes(&s));
                pts
            })
            .collect();
        (!b.is_empty()).then_some((b.min, b.max))
    }
}
