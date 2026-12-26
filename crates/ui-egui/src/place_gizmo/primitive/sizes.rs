//! The sizes of the open base shape where their arrows in the model stand (#41195). One
//! description serves every shape: a [`Size`] says which field it is, the wall it moves and how
//! far that wall may go, and `canvas::size_arrows` draws and pulls them all alike. A shape only
//! lists its walls.
//!
//! What stays in place as a size changes: a box's corner (its centre, or the side on its face,
//! when that places it), the axis and the bottom of a cylinder or a cone, and the centre of a
//! sphere or a torus.

use cad_values::Vec3;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::{FeatureKind, Mat, PointExpr, apply_point, apply_vector};
use solidcraft_engine::geom::prelude::*;

use super::expr_point;
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};

/// One size: the wall it moves is `share` of it from `base` along `dir` (unit, the way the arrow
/// points), so a pull moves the wall with the pointer and the size by `1 / share` of the way.
/// `base` does not depend on the size itself. A negative `share` is a wall that goes out as its
/// number falls.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Size {
    /// Its field in the dialog ([`text`]).
    pub key: &'static str,
    pub base: Vec3,
    pub dir: Vec3,
    pub share: f64,
    pub range: Range,
    /// The size (mm); `None` while the field holds none that its wall can stand at.
    pub mm: Option<f64>,
    /// The field is a plain number, which a pull may replace: a parameter's name or a formula
    /// stays as written.
    pub plain: bool,
}

/// How far a pull may take a size (mm).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Range {
    low: f64,
    high: f64,
    /// The ends can be reached themselves; else a pull stops short of them.
    ends: bool,
}

impl Range {
    const ABOVE_ZERO: Range = Range { low: 0.0, high: f64::INFINITY, ends: false };

    /// Longer than `low`, along the axis or, where `way` is below zero, against it.
    fn beyond(low: f64, way: f64) -> Range {
        if way < 0.0 { Range { low: f64::NEG_INFINITY, high: -low, ends: false } } else { Range { low, ..Range::ABOVE_ZERO } }
    }

    /// `v` held in the range, `gap` short of an end it may not reach, and whether it was held.
    pub(crate) fn hold(self, v: f64, gap: f64) -> (f64, bool) {
        let gap = if self.ends { 0.0 } else { gap.min((self.high - self.low) * 0.5).max(0.0) };
        let (low, high) = (self.low + gap, self.high - gap);
        if v < low {
            (low, true)
        } else if v > high {
            (high, true)
        } else {
            (v, false)
        }
    }
}

/// Below this (mm) the end of a cone is a point, as it is built.
const POINT: f64 = 1e-6;

/// The text of the size `key` of a base shape's dialog.
fn text<'a>(d: &'a Dialog, key: &str) -> Option<&'a str> {
    let Kind::Primitive { fields, .. } = &d.kind else { return None };
    fields.iter().find(|f| f.0 == key).map(|f| f.1.as_str())
}

/// [`text`], for a pull or the value box to write.
pub(crate) fn text_mut<'a>(d: &'a mut Dialog, key: &str) -> Option<&'a mut String> {
    let Kind::Primitive { fields, .. } = &mut d.kind else { return None };
    fields.iter_mut().find(|f| f.0 == key).map(|f| &mut f.1)
}

/// The length (mm) the field `key` holds, read as OK reads it.
fn value(app: &SolveApp, d: &Dialog, key: &str) -> Option<f64> {
    crate::length_input::eval(&app.session.doc, text(d, key)?, ValueKind::Length).ok().filter(|v| v.is_finite())
}

/// The direction the arrow of a round size takes, for the point it stands at and the axis it is
/// square to (a sphere has none).
pub(crate) type Side<'a> = &'a dyn Fn(Vec3, Option<Vec3>) -> Option<Vec3>;

/// Where a picked face or vertex places the shape: the point, and the face's normal.
type At = Option<(Vec3, Option<Vec3>)>;

/// The sizes of the open base shape's dialog, for their arrows; none for any other dialog, or
/// while its place is not known.
pub(crate) fn sizes(app: &SolveApp, d: &Dialog, side: Side<'_>) -> Vec<Size> {
    let Kind::Primitive { cmd, at, .. } = &d.kind else { return Vec::new() };
    let mut shape = Shape::new(app, d, *at, side);
    let done = match *cmd {
        "solid.box" => shape.box_(),
        "solid.cylinder" => shape.cylinder(),
        "solid.cone" => shape.cone(),
        "solid.sphere" => shape.sphere(),
        "solid.torus" => shape.torus(),
        _ => None,
    };
    if done.is_some() { shape.sizes } else { Vec::new() }
}

/// The open shape while its walls are listed.
struct Shape<'a> {
    app: &'a SolveApp,
    d: &'a Dialog,
    at: At,
    side: Side<'a>,
    /// The feature Edit Feature has open; none for a new shape.
    saved: Option<&'a FeatureKind>,
    /// The frame of the component the shape is in, or will be made in.
    frame: Mat,
    sizes: Vec<Size>,
}

impl<'a> Shape<'a> {
    fn new(app: &'a SolveApp, d: &'a Dialog, at: At, side: Side<'a>) -> Self {
        let s = &app.session;
        let feature = d.editing.and_then(|(id, _)| s.doc.feature(id));
        let component = feature.map_or(s.active_component, |f| f.component);
        let frame = if component != 0 && solidcraft_engine::frames::placed(s) {
            crate::dialogs::feature_frame(s, component)
        } else {
            solidcraft_engine::doc::IDENTITY
        };
        Shape { app, d, at, side, saved: feature.map(|f| &f.kind), frame, sizes: Vec::new() }
    }

    /// Lists the wall of the field `key`; none when the dialog has no such field.
    fn add(&mut self, key: &'static str, (base, dir, share): (Vec3, Vec3, f64), range: Range) {
        let Some(text) = text(self.d, key) else { return };
        let mm = value(self.app, self.d, key).filter(|v| *v >= 0.0 || range.low < 0.0);
        let plain = mm.is_some() && solidcraft_engine::doc::expr::is_literal(text);
        self.sizes.push(Size { key, base, dir, share, range, mm, plain });
    }

    /// [`Shape::add`] for a round size about `axis` (a sphere has none), whose field is its
    /// diameter or its radius as the window's Size says, with its arrow to the side at `centre`.
    fn add_round(&mut self, [diameter, radius]: [&'static str; 2], centre: Vec3, axis: Option<Vec3>, range: Range) -> Option<()> {
        let dir = (self.side)(centre, axis)?;
        self.add(diameter, (centre, dir, 0.5), range);
        self.add(radius, (centre, dir, 1.0), range);
        Some(())
    }

    /// The size in the field `key` without its sign, zero while it holds none.
    fn size(&self, key: &str) -> f64 {
        super::size(self.app, self.d, key)
    }

    /// The typed or saved placement under `key`, in the world. Edit Feature gives it as saved, in
    /// its component's frame, until it is changed (#2926); a new shape with none is made at its
    /// component's origin.
    fn placed_point(&self, key: &str, saved: Option<&PointExpr>) -> Option<Vec3> {
        let Some(v) = self.d.extra.get(key) else { return Some(apply_point(&self.frame, Vec3::ZERO)) };
        let p = expr_point(self.app, v)?;
        Some(if saved.is_some_and(|s| *v == crate::dialogs::pt_expr(s)) { apply_point(&self.frame, p) } else { p })
    }

    /// The typed or saved axis, in the world; with none the shape stands along its component's Z.
    fn placed_axis(&self, saved: Option<&PointExpr>) -> Option<Vec3> {
        let Some(v) = self.d.extra.get("axis") else { return Some(apply_vector(&self.frame, Vec3::Z)) };
        let axis = crate::dialogs::axis_now(&self.app.session, v)
            .or_else(|| serde_json::from_value::<solidcraft_engine::schema::AxisDir>(v.clone()).ok().map(|a| a.0))?;
        Some(if saved.is_some_and(|s| *v == crate::dialogs::pt_expr(s)) { apply_vector(&self.frame, axis) } else { axis })
    }

    /// The base and the axis of a shape that stands on its base.
    fn standing(&self) -> Option<(Vec3, Vec3)> {
        let (base, axis) = match self.saved {
            Some(FeatureKind::Cylinder { base, axis, .. } | FeatureKind::Cone { base, axis, .. }) => (Some(base), Some(axis)),
            _ => (None, None),
        };
        match self.at {
            Some((p, Some(n))) => Some((p, n)),
            Some((p, None)) => Some((p, self.placed_axis(axis)?)),
            None => Some((self.placed_point("base", base)?, self.placed_axis(axis)?)),
        }
    }

    fn box_(&mut self) -> Option<()> {
        const WORLD: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];
        let (saved, turn) = match self.saved {
            Some(FeatureKind::Box { corner, turn, .. }) => (Some(corner), *turn),
            _ => (None, None),
        };
        let mut axes = WORLD.map(|a| apply_vector(&self.frame, turn.map_or(a, |t| apply_vector(&t, a))));
        // A new box that is given a place is made square to the world where its component is
        // turned by quarter turns (`frames`), else along the component's own axes.
        let given = self.at.is_some() || ["corner", "center"].iter().any(|k| self.d.extra.contains_key(*k));
        if self.saved.is_none() && given && axes.iter().all(|a| WORLD.iter().any(|w| super::square_to(*a, *w))) {
            axes = WORLD;
        }
        // How much of each size lies behind the point that stays in place.
        let (point, behind) = match self.at {
            // A picked place measures along the world's axes: a turned box has no arrows on it.
            Some(_) if axes.iter().zip(WORLD).any(|(a, w)| a.dist(w) > 1e-9) => return None,
            Some((p, n)) => (p, WORLD.map(|a| crate::dialogs::box_behind(n, a))),
            None if self.d.extra.contains_key("center") => (self.placed_point("center", saved)?, [0.5; 3]),
            None => (self.placed_point("corner", saved)?, [0.0; 3]),
        };
        const KEYS: [&str; 3] = ["length", "width", "height"];
        let sizes = KEYS.map(|k| self.size(k));
        // The way from that point to the middle of the box, along each axis.
        let middle: [Vec3; 3] = std::array::from_fn(|i| axes[i] * (sizes[i] * (0.5 - behind[i])));
        for (i, key) in KEYS.into_iter().enumerate() {
            let base = (0..3).filter(|j| *j != i).fold(point, |p, j| p + middle[j]);
            let (dir, share) = match behind[i] {
                0.5 => (axes[i], 0.5),
                1.0 => (-axes[i], 1.0),
                _ => (axes[i], 1.0),
            };
            self.add(key, (base, dir, share), Range::ABOVE_ZERO);
        }
        Some(())
    }

    fn cylinder(&mut self) -> Option<()> {
        let (base, axis) = self.standing()?;
        let (height, way) = self.run("height");
        self.add("height", (base, axis * way, way), Range::beyond(0.0, way));
        self.add_round(["diameter", "radius"], base + axis * (height * 0.5), Some(axis), Range::ABOVE_ZERO)
    }

    /// The length in the field `key` and the way it runs: along the axis, or against it below zero.
    fn run(&self, key: &str) -> (f64, f64) {
        let length = value(self.app, self.d, key).unwrap_or(0.0);
        (length, if length < 0.0 { -1.0 } else { 1.0 })
    }

    /// The foot, the top edge and the top. The top may close to a point, unless the foot is one.
    fn cone(&mut self) -> Option<()> {
        let (base, axis) = self.standing()?;
        let (height, way) = self.run("height");
        let top = base + axis * height;
        let foot = self.size("diameter").max(self.size("radius"));
        self.add_round(["diameter", "radius"], base, Some(axis), Range::ABOVE_ZERO)?;
        self.add("height", (base, axis * way, way), Range::beyond(0.0, way));
        self.add_round(["top_diameter", "top_radius"], top, Some(axis), Range { ends: foot > POINT, ..Range::ABOVE_ZERO })
    }

    /// The centre of a shape that is placed by it.
    fn centre(&self) -> Option<Vec3> {
        let saved = match self.saved {
            Some(FeatureKind::Sphere { center, .. } | FeatureKind::Torus { center, .. }) => Some(center),
            _ => None,
        };
        match self.at {
            Some((p, _)) => Some(p),
            None => self.placed_point("center", saved),
        }
    }

    fn sphere(&mut self) -> Option<()> {
        self.add_round(["diameter", "radius"], self.centre()?, None, Range::ABOVE_ZERO)
    }

    /// The outside and the top of the ring, which lies flat in its component. The ring stays open:
    /// the major radius above the minor one.
    fn torus(&mut self) -> Option<()> {
        let (centre, axis) = (self.centre()?, apply_vector(&self.frame, Vec3::Z));
        let (major, minor) = (self.size("major"), self.size("minor"));
        let side = (self.side)(centre, Some(axis))?;
        self.add("major", (centre + side * minor, side, 1.0), Range { low: minor, ..Range::ABOVE_ZERO });
        self.add("minor", (centre + side * major, axis, 1.0), Range { high: major, ..Range::ABOVE_ZERO });
        Some(())
    }
}
