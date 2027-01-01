//! Equation curves (#8352): a fit point spline whose points come from formulas. The sketch keeps
//! the formulas beside the spline; the design's parameters are worked out in the document layer
//! (`solidcraft_doc::sketch_equation`), which places the points again before every solve. The
//! points are fixed for the solver, so dragging never bends the curve, while other geometry can
//! still share its end points.
//!
//! With a `z` formula (#12662) the curve leaves the plane: it is kept as a drawn 3D curve (a
//! wire with fit points, as a 3D spline is), so a 3D sketch can give it a height that follows the
//! design's parameters too. A 3D curve's coordinates are the sketch's own 3D coordinates, the
//! space its other 3D curves are drawn in.

use cad_values::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::model::{CurveKind, Result, Sketch, SketchError};
use crate::wire_solve::{WireConstraint, WireConstraintKind};

/// Longest formula or range expression an equation curve takes (characters).
pub const MAX_EQUATION_TEXT: usize = 1024;

/// What the variable of an equation curve is in its formulas (#9333).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VariableUnit {
    /// A plain number: a range with units is converted to numbers in the curve's defaults.
    #[default]
    Number,
    /// A length, as the range is: `a ^ 2 / (4 * t)` is a length when `a` is one.
    Range,
}

impl VariableUnit {
    /// The word a command or a design spells it with.
    pub fn parse(word: &str) -> Option<VariableUnit> {
        match word {
            "number" => Some(VariableUnit::Number),
            "range" => Some(VariableUnit::Range),
            _ => None,
        }
    }

    fn is_number(&self) -> bool {
        *self == VariableUnit::Number
    }
}

/// The coordinates an equation curve's formulas give (#35574). The formulas keep their places: the
/// first is in `x`, the second in `y` and the third in `z`, whatever they are called.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Coordinates {
    /// x, y and z.
    #[default]
    Cartesian,
    /// rho, the distance from the z axis; phi, the angle about it from x; and z. Without z(t) the
    /// curve is on the sketch plane, in polar coordinates.
    Cylindrical,
    /// r, the distance from the origin; theta, the angle from the z axis; and phi, the angle about
    /// it from x. Always a 3D curve.
    Spherical,
}

impl Coordinates {
    /// The word a command or a design spells it with.
    pub fn parse(word: &str) -> Option<Coordinates> {
        match word {
            "cartesian" => Some(Coordinates::Cartesian),
            "cylindrical" => Some(Coordinates::Cylindrical),
            "spherical" => Some(Coordinates::Spherical),
            _ => None,
        }
    }

    /// What the three formulas give, in order.
    pub fn names(self) -> [&'static str; 3] {
        match self {
            Coordinates::Cartesian => ["x", "y", "z"],
            Coordinates::Cylindrical => ["rho", "phi", "z"],
            Coordinates::Spherical => ["r", "theta", "phi"],
        }
    }

    /// Which of the three formulas give an angle; the others give a length.
    pub fn angles(self) -> [bool; 3] {
        match self {
            Coordinates::Cartesian => [false, false, false],
            Coordinates::Cylindrical => [false, true, false],
            Coordinates::Spherical => [false, true, true],
        }
    }

    pub fn is_cartesian(&self) -> bool {
        *self == Coordinates::Cartesian
    }
}

/// A curve drawn from formulas: x(t) and y(t) over t from `start` to `end`, or (with `x` left
/// out) the explicit y = f(x) over x from `start` to `end`. The formulas use the design's
/// expression language and parameters. The variable is a plain number unless `variable_unit`
/// says otherwise. Plain angles read degrees unless `radians_trig` preserves the older radians
/// convention. A formula's result without a unit is in the design's length unit. A `z` formula
/// (#12662) lifts the curve off the plane into a 3D curve. In cylindrical or spherical
/// `coordinates` (#35574) the three formulas give distances and angles instead of x, y and z.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EquationCurve {
    /// The fit point spline it places (a curve id of the sketch), or the drawn 3D curve it
    /// places when it has a `z` formula (a wire id of the sketch).
    pub curve: String,
    /// x(t). `None`: the explicit form, where the variable is x itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<String>,
    /// y(t), or f(x) in the explicit form.
    pub y: String,
    /// z(t): the height of the curve in the sketch's own 3D coordinates (#12662). `Some` makes
    /// this a 3D curve, which the sketch keeps as a drawn 3D curve (a wire) instead of a plane
    /// spline; it then needs the sketch's 3D Sketch option. The explicit form is a plane curve,
    /// so it takes no `z`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<String>,
    /// Where the variable starts and ends.
    pub start: String,
    pub end: String,
    /// How far (mm) the spline may stray from the formulas: the number of points was chosen for
    /// it when the curve was made or last edited.
    pub tolerance: f64,
    /// What the variable is in the formulas. Left out of the file for a plain number.
    #[serde(default, skip_serializing_if = "VariableUnit::is_number")]
    pub variable_unit: VariableUnit,
    /// Whether plain angles in the formulas use the old radians convention (#19630).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub radians_trig: bool,
    /// The length unit the curve's plain numbers are in ("in", "mm"), when it is not the
    /// design's: set on a curve brought from a design in another unit, so that it keeps its size.
    /// `None`: the design's unit, whatever that is now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub units: Option<String>,
    /// What the formulas give. Left out of the file for x, y and z.
    #[serde(default, skip_serializing_if = "Coordinates::is_cartesian")]
    pub coordinates: Coordinates,
}

/// The sketch's saved list contains the original flat records for radians curves and tagged
/// records for degrees curves. Old readers must not mistake a degrees curve for a radians
/// curve just because they recognise all its formula fields, nor a distance or an angle for x or
/// y: a curve in cylindrical or spherical coordinates has a tag of its own (#35574).
pub(crate) mod saved_equations {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::EquationCurve;

    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Saved<T> {
        Degrees { degrees: T },
        Polar { polar: T },
        Radians(T),
    }

    pub fn serialize<S: Serializer>(curves: &[EquationCurve], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(curves.iter().map(|curve| match curve {
            EquationCurve { coordinates, .. } if !coordinates.is_cartesian() => Saved::Polar { polar: curve },
            EquationCurve { radians_trig: true, .. } => Saved::Radians(curve),
            _ => Saved::Degrees { degrees: curve },
        }))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<EquationCurve>, D::Error> {
        Ok(Vec::<Saved<EquationCurve>>::deserialize(d)?
            .into_iter()
            .map(|record| match record {
                Saved::Degrees { mut degrees } => {
                    degrees.radians_trig = false;
                    degrees
                }
                // Its own mark says how it reads plain angles.
                Saved::Polar { polar } => polar,
                Saved::Radians(mut curve) => {
                    // An old reader can add a flat curve without a mark while saving a newer file.
                    curve.radians_trig = true;
                    curve
                }
            })
            .collect())
    }
}

impl EquationCurve {
    /// The name the formulas use for the curve's variable.
    pub fn variable(&self) -> &'static str {
        if self.x.is_some() { "t" } else { "x" }
    }

    /// Whether `name` in the formula [`EquationCurve::list`] calls `what` is the curve's variable,
    /// not a parameter. The start and end of the range are read without the variable, so a
    /// parameter of its name is what they refer to.
    pub fn hides(&self, what: &str, name: &str) -> bool {
        name == self.variable() && !matches!(what, "Curve Start" | "Curve End")
    }

    /// Whether the curve leaves the sketch plane (it has a `z` formula, #12662).
    pub fn is_3d(&self) -> bool {
        self.z.is_some()
    }

    /// The formulas, each with what it sets (for the parameters a sketch uses).
    pub fn list(&self) -> Vec<(&'static str, &String)> {
        let mut out = Vec::with_capacity(5);
        if let Some(x) = &self.x {
            out.push(("Curve X", x));
        }
        out.push(("Curve Y", &self.y));
        if let Some(z) = &self.z {
            out.push(("Curve Z", z));
        }
        out.extend([("Curve Start", &self.start), ("Curve End", &self.end)]);
        out
    }

    /// Mutable view of [`EquationCurve::list`], for renaming the parameters they refer to.
    pub fn list_mut(&mut self) -> Vec<&mut String> {
        let mut out: Vec<&mut String> = self.x.iter_mut().collect();
        out.push(&mut self.y);
        out.extend(self.z.iter_mut());
        out.extend([&mut self.start, &mut self.end]);
        out
    }
}

impl Sketch {
    /// The equation behind a curve, when it is an equation curve.
    pub fn equation_of(&self, curve: &str) -> Option<&EquationCurve> {
        self.equations.iter().find(|e| e.curve == curve)
    }

    /// Add an equation curve: a cubic fit spline through `at` (fixed points), closed smoothly
    /// when `closed` (then the last position is the first one again and is not repeated), with
    /// `equation` kept beside it. Returns the curve's index.
    pub fn add_equation_curve(&mut self, at: &[Vec2], closed: bool, mut equation: EquationCurve) -> Result<usize> {
        let pts = self.equation_points(at, closed, None)?;
        let curve = self.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: closed, nurbs: None, handles: Vec::new() }, None)?;
        equation.curve = self.curves.get(curve).map(|c| c.id.clone()).ok_or_else(|| SketchError::Invalid("the new curve is missing".into()))?;
        self.equations.push(equation);
        Ok(curve)
    }

    /// Give an equation curve new points (its formulas were edited): the start point (and the
    /// end point of an open curve) keep their ids, so geometry joined there stays joined; the
    /// points in between are made again, and the old ones go with whatever referred to them.
    pub fn replace_equation_curve(&mut self, curve: usize, at: &[Vec2], closed: bool, equation: EquationCurve) -> Result<()> {
        let Some(CurveKind::Spline { pts: old, control: false, .. }) = self.curves.get(curve).map(|c| c.kind.clone()) else {
            return Err(SketchError::Invalid("an equation curve must be a fit point spline".into()));
        };
        let (Some(first), Some(last)) = (old.first().copied(), old.last().copied()) else {
            return Err(SketchError::Invalid("the equation curve has no points".into()));
        };
        let id = self.curves.get(curve).map(|c| c.id.clone()).ok_or_else(|| SketchError::Invalid("unknown curve".into()))?;
        let keep_end = (last != first).then_some(last);
        let pts = self.equation_points(at, closed, Some((first, keep_end)))?;
        let unused: Vec<usize> = old.iter().copied().filter(|p| !pts.contains(p)).collect();
        if let Some(c) = self.curves.get_mut(curve) {
            c.kind = CurveKind::Spline { pts, control: false, degree: 3, periodic: closed, nurbs: None, handles: Vec::new() };
        }
        // The old points no other curve uses (the in-between points, and an end a closed curve
        // no longer has) go, with the constraints on them.
        let mut gone: Vec<usize> = unused.into_iter().filter(|p| *p != 0 && !self.curves.iter().any(|c| c.kind.uses(*p))).collect();
        gone.sort_unstable();
        gone.dedup();
        self.remove_points(&gone);
        match self.equations.iter_mut().find(|e| e.curve == id) {
            Some(e) => *e = EquationCurve { curve: id, ..equation },
            None => self.equations.push(EquationCurve { curve: id, ..equation }),
        }
        Ok(())
    }

    /// The point indices of an equation curve through `at`: new fixed points, or (`reuse`) the
    /// given start point and, for an open curve, end point moved to where the curve now starts
    /// and ends.
    fn equation_points(&mut self, at: &[Vec2], closed: bool, reuse: Option<(usize, Option<usize>)>) -> Result<Vec<usize>> {
        let wanted = if closed { 3 } else { 2 };
        if at.len() < wanted || at.len() > crate::curves::MAX_SPLINE_POINTS {
            return Err(SketchError::Invalid(format!("an equation curve needs {wanted} to {} points", crate::curves::MAX_SPLINE_POINTS)));
        }
        if self.points.len().saturating_add(at.len()) > crate::limits::max_points() {
            return Err(SketchError::TooLarge);
        }
        let place = |sk: &mut Sketch, existing: Option<usize>, p: Vec2| -> Result<usize> {
            let i = match existing {
                Some(i) => {
                    let q = sk.points.get_mut(i).ok_or_else(|| SketchError::Invalid("missing equation curve point".into()))?;
                    q.pos = Sketch::check_pos(p)?;
                    i
                }
                None => sk.add_point(p, None)?,
            };
            if let Some(q) = sk.points.get_mut(i) {
                q.fixed = true;
            }
            Ok(i)
        };
        let (first_at, rest) = at.split_first().ok_or_else(|| SketchError::Invalid("no points".into()))?;
        let first = place(self, reuse.map(|r| r.0), *first_at)?;
        let mut pts = vec![first];
        let (middle, end_at) = if closed {
            // The last position is the first one again: the curve closes on its first point.
            (rest.split_last().map(|(_, m)| m).unwrap_or(&[]), None)
        } else {
            let (end_at, middle) = rest.split_last().ok_or_else(|| SketchError::Invalid("no end point".into()))?;
            (middle, Some(*end_at))
        };
        for p in middle {
            pts.push(place(self, None, *p)?);
        }
        match end_at {
            Some(p) => pts.push(place(self, reuse.and_then(|r| r.1), p)?),
            None => pts.push(first),
        }
        Ok(pts)
    }

    /// Move an equation curve's points to `at` (one position per point of the spline, in order;
    /// a closed curve's last point is its first one, and its position is skipped). Every point
    /// is fixed. Used each time the formulas are worked out again.
    pub fn place_equation_points(&mut self, curve: usize, at: &[Vec2]) -> Result<()> {
        let Some(CurveKind::Spline { pts, control: false, .. }) = self.curves.get(curve).map(|c| &c.kind) else {
            return Err(SketchError::Invalid("an equation curve must be a fit point spline".into()));
        };
        if pts.len() != at.len() {
            return Err(SketchError::Invalid("the equation curve's point count changed".into()));
        }
        let moves: Vec<(usize, Vec2)> = pts.iter().copied().zip(at.iter().copied()).collect();
        for (i, p) in moves {
            let p = Self::check_pos(p)?;
            let q = self.points.get_mut(i).ok_or_else(|| SketchError::Invalid("missing equation curve point".into()))?;
            q.pos = p;
            q.fixed = true;
        }
        Ok(())
    }

    /// The 3D curves whose points their formulas place. Those points are fixed, as a plane
    /// equation curve's are: no constraint or drag moves them (#45530).
    pub(crate) fn equation_wires(&self) -> impl Iterator<Item = &str> {
        self.equations.iter().filter(|e| e.is_3d()).map(|e| e.curve.as_str())
    }

    /// Whether 3D curve `wire` is one whose points its formulas place.
    pub fn is_equation_wire(&self, wire: &str) -> bool {
        self.equation_wires().any(|w| w == wire)
    }

    /// Add a 3D equation curve (#12662): a drawn 3D curve through `at` (fit points, as a 3D
    /// spline's), with `equation` kept beside it. Returns the wire's id. The curve closes
    /// smoothly where its last point is its first again, and its coordinates are the sketch's own
    /// 3D ones (the space a 3D spline is drawn in).
    pub fn add_equation_wire(&mut self, at: &[Vec3], mut equation: EquationCurve) -> Result<String> {
        let id = self.add_drawn_wire_in(at, crate::wire::WireSpace::Component)?;
        equation.curve = id.clone();
        self.equations.retain(|e| e.curve != id);
        self.equations.push(equation);
        Ok(id)
    }

    /// Give a 3D equation curve new points (its formulas were edited), keeping its id: the drawn
    /// curve's fit points are replaced (however many the new formulas need) and its polyline is
    /// made from them again. What a 3D constraint joins to its start or end stays joined there
    /// (#45626).
    pub fn replace_equation_wire(&mut self, wire: &str, at: &[Vec3], mut equation: EquationCurve) -> Result<()> {
        let index = self.wire_index(wire).ok_or_else(|| SketchError::Invalid("unknown 3D curve".into()))?;
        let Some(old) = self.wires.get(index).filter(|w| w.link.is_none()).map(|w| w.fit.clone()) else {
            return Err(SketchError::Invalid("a linked 3D curve is not an equation curve".into()));
        };
        self.set_equation_wire_fit(index, at)?;
        self.renumber_equation_wire_constraints(wire, &old, at);
        equation.curve = wire.to_string();
        self.equations.retain(|e| e.curve != wire);
        self.equations.push(equation);
        Ok(())
    }

    /// The 3D constraints on equation curve `wire`, whose fit points were `old` and are `at` now.
    /// They name a fit point by its index: those on the start and the end keep to them. With
    /// another number of points, the ones in between are made again and the constraints on the
    /// old ones go, as on a plane equation curve ([`Sketch::replace_equation_curve`]).
    fn renumber_equation_wire_constraints(&mut self, wire: &str, old: &[Vec3], at: &[Vec3]) {
        let closed = |fit: &[Vec3]| fit.len() > 2 && fit.first() == fit.last();
        // A closed curve's end is its start, so what is joined there stays at the start when the
        // curve opens; the new end is free, as a plane curve's is.
        let opens = closed(old) && !closed(at);
        let old_end = old.len().saturating_sub(1);
        let end = if opens { 0 } else { at.len().saturating_sub(1) };
        let mut kept: Vec<WireConstraint> = Vec::with_capacity(self.wire_constraints.len());
        for mut c in std::mem::take(&mut self.wire_constraints) {
            let mut names_end = false;
            let holds = c.kind.named_points_mut().into_iter().filter(|p| p.wire == wire).all(|p| match p.index {
                0 => {
                    names_end = true;
                    true
                }
                i if i == old_end => {
                    p.index = end;
                    names_end = true;
                    true
                }
                _ => old.len() == at.len(),
            });
            if !holds {
                continue;
            }
            // A Fix holds the point where the formulas put it, not where they had it.
            if let WireConstraintKind::Fix { p, at: held, .. } = &mut c.kind
                && p.wire == wire
                && let Some(now) = at.get(p.index)
            {
                *held = *now;
            }
            if opens && names_end {
                // Both ends are the start now. A point that is its own mirror image is on the
                // plane; joined to itself, or at a distance from itself, it says nothing.
                match &c.kind {
                    WireConstraintKind::Symmetric { a, b, plane } if a == b => {
                        c.kind = WireConstraintKind::OnPlane { p: a.clone(), plane: plane.clone() };
                    }
                    WireConstraintKind::Coincident { a, b }
                    | WireConstraintKind::Distance { a, b, .. }
                    | WireConstraintKind::AxisDistance { a, b, .. }
                        if a == b =>
                    {
                        continue;
                    }
                    _ => {}
                }
                // What held both ends alike says one thing twice: once is enough, and a
                // dimension that drives is the one to keep.
                if let Some(twice) = kept.iter_mut().find(|k| k.kind.same_as(&c.kind) || k.kind.same_dimension(&c.kind)) {
                    if twice.driven && !c.driven {
                        *twice = c;
                    }
                    continue;
                }
            }
            kept.push(c);
        }
        self.wire_constraints = kept;
    }

    /// Move a 3D equation curve's fit points to `at`, one per fit point: the polyline follows
    /// them, as `sketch.move3d` would have it. Used each time the formulas are worked out again.
    pub fn place_equation_wire_points(&mut self, wire: usize, at: &[Vec3]) -> Result<()> {
        let current = self.wires.get(wire).filter(|w| w.link.is_none()).map(|w| w.fit.len()).unwrap_or(0);
        if current != at.len() || current == 0 {
            return Err(SketchError::Invalid("the 3D equation curve's point count changed".into()));
        }
        let pts = crate::wire::drawn_polyline(at)?;
        let Some(w) = self.wires.get_mut(wire) else {
            return Err(SketchError::Invalid("unknown 3D curve".into()));
        };
        w.fit = at.to_vec();
        w.arc = None;
        w.pts = pts;
        Ok(())
    }

    /// Place a 3D equation curve on a new fit of its formulas, which may take another number of
    /// points. A 3D constraint names a fit point by its index, so only a curve that no 3D
    /// constraint names takes another number; the others keep theirs
    /// ([`Sketch::place_equation_wire_points`]).
    pub fn refit_equation_wire(&mut self, wire: usize, at: &[Vec3]) -> Result<()> {
        let Some(w) = self.wires.get(wire).filter(|w| w.link.is_none() && !w.fit.is_empty()) else {
            return Err(SketchError::Invalid("unknown 3D curve".into()));
        };
        if w.fit.len() == at.len() {
            return self.place_equation_wire_points(wire, at);
        }
        if self.wire_constraints.iter().any(|c| c.kind.wires().contains(&w.id.as_str())) {
            return Err(SketchError::Invalid("a 3D constraint holds the equation curve's point count".into()));
        }
        self.set_equation_wire_fit(wire, at)
    }

    /// Give drawn 3D curve `wire` the fit points `at`, however many, and its polyline made from
    /// them, within the sketch's budget of 3D points.
    fn set_equation_wire_fit(&mut self, wire: usize, at: &[Vec3]) -> Result<()> {
        let pts = crate::wire::drawn_polyline(at)?;
        self.wire_budget_for(Some(wire), pts.len(), at.len())?;
        if let Some(w) = self.wires.get_mut(wire) {
            w.fit = at.to_vec();
            w.arc = None;
            w.pts = pts;
        }
        Ok(())
    }

    /// The equation curves' formulas, each with the name hidden from it: the curve's variable for
    /// x, y and z (a rename of a parameter of that name must not touch them), and none for the
    /// range's start and end, which are read without it.
    pub fn equation_exprs_mut(&mut self) -> Vec<(&'static str, &mut String)> {
        self.equations
            .iter_mut()
            .flat_map(|e| {
                let variable = e.variable();
                let formulas = e.x.iter_mut().chain([&mut e.y]).chain(e.z.iter_mut()).map(move |s| (variable, s));
                formulas.chain([&mut e.start, &mut e.end].map(|s| ("", s)))
            })
            .collect()
    }

    /// Forget the equations of removed curves.
    pub(crate) fn prune_equations(&mut self, removed: &std::collections::BTreeSet<String>) {
        self.equations.retain(|e| !removed.contains(&e.curve));
    }
}
