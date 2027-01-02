//! The sizes of the open base shape where their arrows in the model stand (#41195). One
//! description serves every shape: a [`Size`] says which field it is, the wall it moves and how
//! far that wall may go, and `canvas::size_arrows` draws and pulls them all alike. A shape only
//! lists its walls, which `cad_geom::size_walls` stands.
//!
//! What stays in place as a size changes: a box's corner (its centre, or the side on its face,
//! when that places it), a wedge's likewise, the axis and the bottom of a cylinder or a cone, and
//! the centre of a sphere or a torus. A coil keeps its axis, its start and its revolutions, or its
//! pitch where the window sizes it by height and pitch.

use cad_geom::size_walls::{Block, Rise, SizeWall, WireSection, ring_walls};
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::{Feature, FeatureKind, Mat, PointExpr, apply_point, apply_vector};
use solidcraft_engine::geom::prelude::*;

use super::expr_point;
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::selection::SelectionExt as _;

/// One size: a pull of its arrow moves its wall with the pointer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Size {
    /// Its field in the dialog ([`text`]).
    pub key: &'static str,
    pub wall: SizeWall,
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
    /// Whether each end can be reached itself; else a pull stops short of it.
    ends: [bool; 2],
    /// How far short of such an end it stops at least.
    short: f64,
}

impl Range {
    pub(crate) const ABOVE_ZERO: Range = Range { low: 0.0, high: f64::INFINITY, ends: [false; 2], short: 0.0 };
    /// Zero too.
    pub(crate) const FROM_ZERO: Range = Range { ends: [true; 2], ..Range::ABOVE_ZERO };

    /// Longer than `low`, along the axis or, where `way` is below zero, against it.
    fn beyond(low: f64, way: f64) -> Range {
        if way < 0.0 { Range { low: f64::NEG_INFINITY, high: -low, ..Range::ABOVE_ZERO } } else { Range { low, ..Range::ABOVE_ZERO } }
    }

    /// The range from `low` on, where that is further in; `reached`: `low` itself too.
    pub(crate) fn from(self, low: f64, reached: bool) -> Range {
        let [was, high] = self.ends;
        if low < self.low { self } else { Range { low, ends: [reached && (low > self.low || was), high], ..self } }
    }

    /// The range up to `high`, where that is further in; `reached`: `high` itself too.
    pub(crate) fn to(self, high: f64, reached: bool) -> Range {
        let [low, was] = self.ends;
        if high > self.high { self } else { Range { high, ends: [low, reached && (high < self.high || was)], ..self } }
    }

    /// The range with both ends `by` further up.
    pub(crate) fn shifted(self, by: f64) -> Range {
        Range { low: self.low + by, high: self.high + by, ..self }
    }

    /// The range whose ends that may not be reached a pull stops at least `short` of.
    pub(crate) fn short(self, short: f64) -> Range {
        Range { short, ..self }
    }

    /// `v` held in the range, `gap` short of an end it may not reach, and whether it was held.
    pub(crate) fn hold(self, v: f64, gap: f64) -> (f64, bool) {
        let gap = gap.max(self.short).min((self.high - self.low) * 0.5).max(0.0);
        let [low, high] = self.ends.map(|reached| if reached { 0.0 } else { gap });
        let (low, high) = (self.low + low, self.high - high);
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

/// Where a coil sized by its height keeps that height, among the dialog's options.
const COIL_HEIGHT: &str = "coil_height";

/// The text of the size `key` of a base shape's dialog.
fn text<'a>(d: &'a Dialog, key: &str) -> Option<&'a str> {
    if key == COIL_HEIGHT {
        return d.extra.get(key)?.as_str();
    }
    let Kind::Primitive { fields, .. } = &d.kind else { return None };
    fields.iter().find(|f| f.0 == key).map(|f| f.1.as_str())
}

/// [`text`], or a hole's size, for a pull or the value box to write.
pub(crate) fn text_mut<'a>(d: &'a mut Dialog, key: &str) -> Option<&'a mut String> {
    if key == COIL_HEIGHT {
        return match d.extra.get_mut(key) {
            Some(Value::String(text)) => Some(text),
            _ => None,
        };
    }
    match &mut d.kind {
        Kind::Primitive { fields, .. } => fields.iter_mut().find(|f| f.0 == key).map(|f| &mut f.1),
        kind @ Kind::SurfacePlace(_) => crate::dialogs_surface_place::repeat_mut(kind, key),
        kind => crate::place_gizmo::hole::sizes::text_mut(kind, key),
    }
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
    if let Some(form) = crate::dialogs_surface_place::form(d) {
        return repeats(app, d, form);
    }
    let Kind::Primitive { cmd, at, .. } = &d.kind else { return Vec::new() };
    let mut shape = Shape::new(app, d, *at, side);
    let done = match *cmd {
        "solid.box" => shape.box_(),
        "solid.cylinder" => shape.cylinder(),
        "solid.coil" => shape.coil(),
        "solid.cone" => shape.cone(),
        "solid.sphere" => shape.sphere(),
        "solid.torus" => shape.torus(),
        "solid.wedge" => shape.wedge(),
        _ => None,
    };
    if done.is_some() { shape.sizes } else { Vec::new() }
}

/// The two repeats of a surface being placed: an arrow at the end of its U and one at the end of its
/// V, whose origin stays (#45633).
fn repeats(app: &SolveApp, d: &Dialog, form: &crate::dialogs_surface_place::SurfacePlaceForm) -> Vec<Size> {
    let Some(walls) = crate::dialogs_surface_place::repeat_walls(d) else { return Vec::new() };
    let low = *cad_geom::texture_frame::REPEAT_RANGE.start();
    crate::dialogs_surface_place::repeat_texts(form)
        .into_iter()
        .zip(walls)
        .map(|((key, text), wall)| {
            let mm = crate::length_input::eval(&app.session.doc, text, ValueKind::Length).ok().filter(|mm| mm.is_finite());
            let plain = mm.is_some() && solidcraft_engine::doc::expr::is_literal(text);
            Size { key, wall, range: Range::ABOVE_ZERO.from(low, true), mm, plain }
        })
        .collect()
}

/// The fields of a box, or of the box a wedge is made in.
const BLOCK: [&str; 3] = ["length", "width", "height"];

/// The open shape while its walls are listed.
struct Shape<'a> {
    app: &'a SolveApp,
    d: &'a Dialog,
    at: At,
    side: Side<'a>,
    /// The feature Edit Feature has open; none for a new shape.
    saved: Option<&'a Feature>,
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
        Shape { app, d, at, side, saved: feature, frame, sizes: Vec::new() }
    }

    /// Lists the wall of the field `key`; none when the dialog has no such field.
    fn add(&mut self, key: &'static str, wall: SizeWall, range: Range) {
        let Some(text) = text(self.d, key) else { return };
        let mm = self.value(key).filter(|v| *v >= range.low.min(0.0));
        let plain = mm.is_some() && solidcraft_engine::doc::expr::is_literal(text);
        self.sizes.push(Size { key, wall, range, mm, plain });
    }

    /// [`Shape::add`] for a round size about `axis` (a sphere has none), whose field is its
    /// diameter or its radius as the window's Size says, with its arrow to the side at `centre`.
    fn add_round(&mut self, [diameter, radius]: [&'static str; 2], centre: Vec3, axis: Option<Vec3>, range: Range) -> Option<()> {
        let dir = (self.side)(centre, axis)?;
        self.add(diameter, SizeWall { base: centre, dir, share: 0.5 }, range);
        self.add(radius, SizeWall { base: centre, dir, share: 1.0 }, range);
        Some(())
    }

    /// The length in the field `key`, none while it does not evaluate.
    fn value(&self, key: &str) -> Option<f64> {
        value(self.app, self.d, key)
    }

    /// The number in the field `key`, which has no unit.
    fn number(&self, key: &str) -> Option<f64> {
        crate::length_input::eval(&self.app.session.doc, text(self.d, key)?, ValueKind::Unitless).ok().filter(|v| v.is_finite())
    }

    /// [`Shape::value`] without its sign, zero while there is none.
    fn size(&self, key: &str) -> f64 {
        self.value(key).map_or(0.0, f64::abs)
    }

    /// The typed or saved placement under `key`, in the world. Edit Feature gives it as saved, in
    /// its component's frame, until it is changed (#2926); a new shape with none is made at its
    /// component's origin.
    fn placed_point(&self, key: &str, saved: Option<&PointExpr>) -> Option<Vec3> {
        let Some(v) = self.d.extra.get(key) else { return Some(apply_point(&self.frame, Vec3::ZERO)) };
        let p = expr_point(self.app, v)?;
        Some(if saved.is_some_and(|s| *v == crate::dialogs::pt_expr(s)) { apply_point(&self.frame, p) } else { p })
    }

    /// The typed or saved axis, in the world, in every form the command reads as a direction; with
    /// none the shape stands along its component's Z.
    fn placed_axis(&self, saved: Option<&PointExpr>) -> Option<Vec3> {
        let Some(v) = self.d.extra.get("axis") else { return Some(apply_vector(&self.frame, Vec3::Z)) };
        let axis = crate::dialogs::axis_now(&self.app.session, v).or_else(|| {
            let typed = serde_json::from_value::<solidcraft_engine::schema::AxisDirExpr>(v.clone()).ok()?;
            crate::dialogs::axis_now(&self.app.session, &crate::dialogs::pt_expr(&typed.0))
        })?;
        Some(if saved.is_some_and(|s| *v == crate::dialogs::pt_expr(s)) { apply_vector(&self.frame, axis) } else { axis })
    }

    /// What the feature in Edit Feature saved.
    fn kind(&self) -> Option<&'a FeatureKind> {
        self.saved.map(|f| &f.kind)
    }

    /// The base and the axis of a shape that stands on its base. One saved with reference edges
    /// whose window does not show it on their face stands where they put it now, as the model
    /// builds it.
    fn standing(&self) -> Option<(Vec3, Vec3)> {
        let (base, axis) = match self.kind() {
            Some(FeatureKind::Cylinder { base, axis, .. } | FeatureKind::Cone { base, axis, .. }) => (Some(base), Some(axis)),
            _ => (None, None),
        };
        match self.at {
            Some((p, Some(n))) => Some((p, n)),
            Some((p, None)) => Some((p, self.placed_axis(axis)?)),
            None => {
                let (point, axis) = (self.placed_point("base", base)?, self.placed_axis(axis)?);
                let point = match self.saved {
                    Some(f) => crate::hole_refs::base_now(&self.app.session, f, &self.frame, point, axis)?,
                    None => point,
                };
                Some((point, axis))
            }
        }
    }

    /// The box of the open Box or Wedge, `corner` and `turn` as its feature saved them. One that
    /// is new, given a place and `upright` is made square to the world where its component is
    /// turned by quarter turns (`frames`); any other stands along its component's own axes.
    fn block(&self, corner: Option<&PointExpr>, turn: Option<Mat>, upright: bool) -> Option<Block> {
        const WORLD: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];
        let mut axes = WORLD.map(|a| apply_vector(&self.frame, turn.map_or(a, |t| apply_vector(&t, a))));
        let given = self.at.is_some() || ["corner", "center"].iter().any(|k| self.d.extra.contains_key(*k));
        if upright && self.saved.is_none() && given && axes.iter().all(|a| WORLD.iter().any(|w| super::square_to(*a, *w))) {
            axes = WORLD;
        }
        let (point, behind) = match self.at {
            // A picked place measures along the world's axes: a turned shape has no arrows on it.
            Some(_) if axes.iter().zip(WORLD).any(|(a, w)| a.dist(w) > 1e-9) => return None,
            Some((p, n)) => (p, WORLD.map(|a| crate::dialogs::box_behind(n, a))),
            None if self.d.extra.contains_key("center") => (self.placed_point("center", corner)?, [0.5; 3]),
            None => (self.placed_point("corner", corner)?, [0.0; 3]),
        };
        Some(Block { point, axes, behind, sizes: BLOCK.map(|k| self.size(k)) })
    }

    fn box_(&mut self) -> Option<()> {
        let (corner, turn) = match self.kind() {
            Some(FeatureKind::Box { corner, turn, .. }) => (Some(corner), *turn),
            _ => (None, None),
        };
        let block = self.block(corner, turn, true)?;
        for (key, wall) in BLOCK.into_iter().zip(block.walls()) {
            self.add(key, wall, Range::ABOVE_ZERO);
        }
        Some(())
    }

    /// The box's sizes, and the small face's four sides, which may lie beyond the box. The small
    /// face may close to an edge, not to a point.
    fn wedge(&mut self) -> Option<()> {
        let (corner, turn) = match self.kind() {
            Some(FeatureKind::Wedge { corner, turn, .. }) => (Some(corner), *turn),
            _ => (None, None),
        };
        let block = self.block(corner, turn, false)?;
        let small = [["top_x_min", "top_x_max"], ["top_z_min", "top_z_max"]].map(|ends| ends.map(|k| self.value(k).unwrap_or(0.0)));
        let [length, width, height, x_min, x_max, z_min, z_max] = block.wedge_walls(small);
        for (key, wall) in BLOCK.into_iter().zip([length, width, height]) {
            self.add(key, wall, Range::ABOVE_ZERO);
        }
        let [x, z] = small;
        for (min, max, walls, [low, high], across) in
            [("top_x_min", "top_x_max", (x_min, x_max), x, z), ("top_z_min", "top_z_max", (z_min, z_max), z, x)]
        {
            let ends = [across[1] - across[0] > POINT; 2];
            self.add(min, walls.0, Range { low: f64::NEG_INFINITY, high, ends, ..Range::ABOVE_ZERO });
            self.add(max, walls.1, Range { low, ends, ..Range::ABOVE_ZERO });
        }
        Some(())
    }

    fn cylinder(&mut self) -> Option<()> {
        let rise = self.rise()?;
        self.add("height", rise.wall(), Range::beyond(0.0, rise.way()));
        self.add_round(["diameter", "radius"], rise.at(0.5), Some(rise.axis), Range::ABOVE_ZERO)
    }

    /// The height of a shape that stands on its base.
    fn rise(&self) -> Option<Rise> {
        let (base, axis) = self.standing()?;
        Some(Rise::new(base, axis, self.value("height").unwrap_or(0.0)))
    }

    /// The foot, the top edge and the top. The top may close to a point, unless the foot is one.
    fn cone(&mut self) -> Option<()> {
        let rise = self.rise()?;
        let foot = self.size("diameter").max(self.size("radius"));
        self.add_round(["diameter", "radius"], rise.base, Some(rise.axis), Range::ABOVE_ZERO)?;
        self.add("height", rise.wall(), Range::beyond(0.0, rise.way()));
        self.add_round(["top_diameter", "top_radius"], rise.at(1.0), Some(rise.axis), Range { ends: [foot > POINT; 2], ..Range::ABOVE_ZERO })
    }

    /// The centre of a shape that is placed by it.
    fn centre(&self) -> Option<Vec3> {
        let saved = match self.kind() {
            Some(FeatureKind::Sphere { center, .. } | FeatureKind::Torus { center, .. }) => Some(center),
            _ => None,
        };
        match self.at {
            Some((p, _)) => Some(p),
            None => self.placed_point("center", saved),
        }
    }

    /// The line a coil climbs along, in the world: its base, and its axis the way it climbs. None
    /// while its axis is a pick or a reference that is not found.
    fn coil_line(&self) -> Option<(Vec3, Vec3)> {
        let (d, s) = (self.d, &self.app.session);
        let reversed = d.extra.get("reversed").and_then(Value::as_bool) == Some(true);
        let climbs = |(point, axis): (Vec3, Vec3)| (point, if reversed { -axis } else { axis });
        if let Some(line) = super::coil_axis(self.app, d) {
            return Some(climbs(line));
        }
        if !crate::dialogs::sels(d, 1).is_empty() {
            return None;
        }
        let (base, axis) = match self.kind() {
            Some(FeatureKind::Coil { base, axis, .. }) => (Some(base), Some(axis)),
            _ => (None, None),
        };
        let place = match crate::dialogs::sels(d, 0).first() {
            Some(solidcraft_engine::Sel::Plane { name, feature }) => {
                let plane = crate::dialogs::plane_of_pick(s, name, *feature)?;
                Some((plane.origin, Some(plane.normal())))
            }
            _ => self.at,
        };
        let (point, normal) = place.map_or((None, None), |(p, n)| (Some(p), n));
        let point = point.map_or_else(|| self.placed_point("base", base), Some)?;
        let direction = normal.filter(|_| !d.extra.contains_key("axis")).map_or_else(|| self.placed_axis(axis), Some)?;
        Some(climbs((point, direction)))
    }

    /// The diameter of a coil: the typed one, or the picked axis' own while the field is empty.
    fn coil_diameter(&self) -> Option<f64> {
        let picked = || crate::dialogs::coil_picked_diameter(&self.app.session, crate::dialogs::sels(self.d, 1).first()?);
        if text(self.d, "diameter")?.trim().is_empty() { picked() } else { self.value("diameter") }
    }

    /// The outside of the wire, and the end of the climb by whichever of the pitch and the height
    /// the window asks for. A sketch's section has no diameter of its own: only the climb.
    fn coil(&mut self) -> Option<()> {
        let (mut base, axis) = self.coil_line()?;
        let turns = self.number("revolutions").filter(|n| *n > 0.0);
        let option = |key: &str| self.d.extra.get(key).and_then(Value::as_str);
        let (by, position) = (option("size_by"), option("section_position"));
        let drawn = crate::dialogs::sels(self.d, 0).profiles().first().copied();
        let section = if drawn.is_some() { 0.0 } else { self.size("section_size") };
        if let Some((sketch, index)) = drawn {
            // The section starts where it is drawn, along the axis.
            let world = crate::open_meshing::session_world(&self.app.session);
            let sketch = world.sketch(sketch)?;
            let middle = sketch.plane.to_world(sketch.profiles.get(index)?.centroid);
            base += axis * solidcraft_kernel::affine::distance_along(base.into(), axis.into(), middle.into());
        }
        let inside = match position {
            Some("inside") => 1.0,
            Some("outside") => 0.0,
            _ => 0.5,
        };
        let wire = WireSection { size: section, triangle: option("section") == Some("triangle"), inside };
        // What the height counts past the climb of the wire's centre line, as `solid.coil` takes it
        // off; with square ends the command has no such height by the revolutions.
        let past = match by {
            Some(_) if drawn.is_some() || option("height_measure") != Some("overall") => 0.0,
            Some("height_pitch") if option("end_cut") == Some("square") => wire.square_end(self.coil_diameter()?, self.value("pitch")?),
            Some(_) if option("end_cut") == Some("square") => return None,
            Some(_) => section,
            None => 0.0,
        };
        // The least climb of a turn: neighbouring turns may not touch.
        let apart = turns.filter(|n| *n > 1.0).map_or(0.0, |_| section);
        let (key, per, low) = match by {
            Some("height_pitch") => (COIL_HEIGHT, 1.0, past),
            Some(_) => (COIL_HEIGHT, 1.0, past + apart * turns.unwrap_or(0.0)),
            None => ("pitch", turns?, apart),
        };
        let climb = Rise { per, past, ..Rise::new(base, axis, self.value(key).unwrap_or(0.0)) };
        self.add(key, climb.wall(), Range::beyond(low, climb.way()));
        if drawn.is_none() {
            let side = (self.side)(climb.at(0.5), Some(axis))?;
            // The section stays clear of the axis.
            let range = Range { low: wire.least_diameter(), ..Range::ABOVE_ZERO };
            self.add("diameter", wire.wall(climb.at(0.5), side), range);
        }
        Some(())
    }

    fn sphere(&mut self) -> Option<()> {
        self.add_round(["diameter", "radius"], self.centre()?, None, Range::ABOVE_ZERO)
    }

    /// The outside and the top of the ring, which lies flat in its component. The ring stays open:
    /// the major radius above the minor one.
    fn torus(&mut self) -> Option<()> {
        let (centre, axis) = (self.centre()?, apply_vector(&self.frame, Vec3::Z));
        let (major, minor) = (self.size("major"), self.size("minor"));
        let [outside, top] = ring_walls(centre, axis, (self.side)(centre, Some(axis))?, major, minor);
        self.add("major", outside, Range { low: minor, ..Range::ABOVE_ZERO });
        self.add("minor", top, Range { high: major, ..Range::ABOVE_ZERO });
        Some(())
    }
}
