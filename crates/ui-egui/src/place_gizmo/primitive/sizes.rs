//! The sizes of the open base shape where their arrows in the model stand (#41195). One
//! description serves every shape: a [`Size`] says which field it is, the wall it moves and how
//! far that wall may go, and `canvas::size_arrows` draws and pulls them all alike. A shape only
//! lists its walls, which `cad_geom::size_walls` stands.
//!
//! What stays in place as a size changes: a box's corner (its centre, or the side on its face,
//! when that places it), a wedge's likewise, the axis and the bottom of a cylinder or a cone, and
//! the centre of a sphere or a torus. A coil keeps its axis, its start and its revolutions, or its
//! pitch where the window sizes it by height and pitch.

use std::sync::Arc;

use cad_geom::size_walls::{Block, Rise, SizeWall, WireSection, ring_walls};
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::{Document, Feature, FeatureKind, Mat, PointExpr, apply_point, apply_vector};
use solidcraft_engine::geom::prelude::*;

use super::{expr_point, parameters};
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::selection::SelectionExt as _;

/// One size: a pull of its arrow moves its wall with the pointer.
#[derive(Clone, Debug)]
pub(crate) struct Size {
    /// Its field in the dialog ([`text`]).
    pub key: &'static str,
    pub wall: SizeWall,
    pub range: Range,
    /// The size (mm); `None` while the field holds none that its wall can stand at.
    pub mm: Option<f64>,
    /// The field is a plain number, which a pull may replace, or the name of [`Size::parameter`]:
    /// a formula stays as written.
    pub plain: bool,
    /// The parameter a pull changes, where the field is a name ([`parameters::target`]).
    pub parameter: Option<String>,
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

    /// No limit: the wall that would be one goes along.
    const ANY: Range = Range { low: f64::NEG_INFINITY, high: f64::INFINITY, ends: false };

    /// Whether a size of `v` is in the range.
    fn takes(self, v: f64) -> bool {
        if self.ends { (self.low..=self.high).contains(&v) } else { self.low < v && v < self.high }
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

/// [`text`], for a pull or the value box to write.
pub(crate) fn text_mut<'a>(d: &'a mut Dialog, key: &str) -> Option<&'a mut String> {
    if key == COIL_HEIGHT {
        return match d.extra.get_mut(key) {
            Some(Value::String(text)) => Some(text),
            _ => None,
        };
    }
    let Kind::Primitive { fields, .. } = &mut d.kind else { return None };
    fields.iter_mut().find(|f| f.0 == key).map(|f| &mut f.1)
}

/// The texts of the fields OK makes the shape from: the window hides the others.
pub(super) fn texts(d: &Dialog) -> Vec<&str> {
    let Kind::Primitive { cmd, fields, .. } = &d.kind else { return Vec::new() };
    let coil = *cmd == "solid.coil";
    let by = d.extra.get("size_by").and_then(Value::as_str).filter(|_| coil);
    let drawn = coil && !crate::dialogs::sels(d, 0).profiles().is_empty();
    let hidden = |key: &str| match key {
        "pitch" => by == Some("height_revolutions"),
        "revolutions" => by == Some("height_pitch"),
        "diameter" | "section_size" => drawn,
        _ => false,
    };
    let height = by.and_then(|_| text(d, COIL_HEIGHT));
    fields.iter().filter(|(key, _)| !hidden(key)).map(|(_, text)| text.as_str()).chain(height).collect()
}

/// The texts that place the shape. The distances from the edges a cylinder or cone was saved with
/// are among them while the window does not show it on their face (`hole_refs::base_now`).
fn place_texts<'a>(doc: &'a Document, d: &'a Dialog) -> Vec<&'a str> {
    fn add<'a>(value: &'a Value, to: &mut Vec<&'a str>) {
        match value {
            Value::String(text) => to.push(text),
            Value::Array(items) => items.iter().for_each(|item| add(item, to)),
            Value::Object(items) => items.values().for_each(|item| add(item, to)),
            _ => {}
        }
    }
    let mut texts = Vec::new();
    for key in ["corner", "center", "base", "axis"] {
        if let Some(value) = d.extra.get(key) {
            add(value, &mut texts);
        }
    }
    if let Some(FeatureKind::Cylinder { references, .. } | FeatureKind::Cone { references, .. }) =
        d.editing.filter(|_| matches!(d.kind, Kind::Primitive { at: None, .. })).and_then(|(id, _)| doc.feature(id)).map(|f| &f.kind)
    {
        for reference in references {
            match &reference.circle {
                Some(offset) => texts.extend([offset.x.as_ref(), offset.y.as_ref()]),
                None => texts.push(reference.distance.as_ref()),
            }
        }
    }
    texts
}

/// The direction the arrow of a round size takes, for the point it stands at and the axis it is
/// square to (a sphere has none).
pub(crate) type Side<'a> = &'a dyn Fn(Vec3, Option<Vec3>) -> Option<Vec3>;

/// Where a picked face or vertex places the shape: the point, and the face's normal.
type At = Option<(Vec3, Option<Vec3>)>;

/// The sizes of the open base shape's dialog, for their arrows; none for any other dialog, or
/// while its place is not known.
pub(crate) fn sizes(app: &SolveApp, d: &Dialog, side: Side<'_>) -> Vec<Size> {
    if !matches!(d.kind, Kind::Primitive { .. }) {
        return Vec::new();
    }
    let doc = parameters::shown_document(app, d);
    let valued = doc.is_some();
    let mut sizes = sizes_in(app, d, side, doc.unwrap_or_else(|| app.session.doc.clone()));
    for size in &mut sizes {
        // A value typed for a parameter that is none yet: nothing to pull from.
        size.plain &= valued || size.parameter.is_none();
    }
    let mut names: Vec<String> = sizes.iter().filter(|size| size.plain).filter_map(|size| size.parameter.clone()).collect();
    names.sort_unstable();
    names.dedup();
    for name in names {
        follow(app, d, side, &name, &mut sizes);
    }
    sizes
}

/// The walls of the parameter `name` where it is more than one size, or places the shape too: each
/// goes as far as all that follows the parameter takes it, and only as far as every size of the
/// shape allows. Such a size does not reach zero, where a formula with it may be nothing. A wall
/// that does not go evenly with the parameter (its square, say, places the shape) has no arrow.
fn follow(app: &SolveApp, d: &Dialog, side: Side<'_>, name: &str, sizes: &mut [Size]) {
    /// How much larger (mm) the parameter is for the first look at where the walls go; twice that
    /// for the second.
    const MORE: f64 = 1.0;
    let doc = &app.session.doc;
    let uses = texts(d).into_iter().chain(place_texts(doc, d)).filter(|text| parameters::uses(doc, text, name)).count();
    if uses < 2 {
        return;
    }
    let named = |size: &Size| size.parameter.as_deref() == Some(name);
    let Some(now) = sizes.iter().find(|size| named(size)).and_then(|size| size.mm) else { return };
    let [first, second] =
        [now + MORE, now + 2.0 * MORE].map(|mm| parameters::document_at(app, d, name, mm).map(|doc| sizes_in(app, d, side, doc)).unwrap_or_default());
    let mut range = Range::ANY;
    for size in sizes.iter() {
        if let Some(there) = first.iter().find(|other| other.key == size.key) {
            limit(&mut range, size, there, now, MORE);
        }
    }
    let moved = |to: &[Size], key: &str, mm: f64| to.iter().find(|other| other.key == key).map(|other| other.wall.at(mm));
    for size in sizes.iter_mut().filter(|size| named(size)) {
        let there = moved(&first, size.key, now + MORE).zip(moved(&second, size.key, now + 2.0 * MORE));
        size.range = range;
        match there.and_then(|(first, second)| size.wall.moving(now, size.wall.at(now), MORE, [first, second])) {
            Some(wall) => size.wall = wall,
            None => size.plain = false,
        }
    }
}

/// Narrows `range`, that of a parameter at `now` (mm), to where `size` keeps inside its own range:
/// `there` is the size with the parameter larger by `more`. Its ends may move with the parameter
/// too, as a ring's two radii are each other's.
fn limit(range: &mut Range, size: &Size, there: &Size, now: f64, more: f64) {
    /// A room that changes by less than this for each millimetre stays as it is.
    const STAYS: f64 = 1e-9;
    let (Some(v), Some(next)) = (size.mm, there.mm) else { return };
    for (room, then) in [(v - size.range.low, next - there.range.low), (size.range.high - v, there.range.high - next)] {
        let rate = (then - room) / more;
        // An end that is not there leaves no number, and no limit.
        if !rate.is_finite() || rate.abs() < STAYS || room < 0.0 {
            continue;
        }
        let end = now - room / rate;
        if rate > 0.0 {
            range.low = range.low.max(end);
        } else {
            range.high = range.high.min(end);
        }
    }
}

/// Whether the parameter `name` can be `mm`: every size that is in its range now still is.
/// [`follow`] finds how far that is where the sizes go evenly with the parameter; this holds for a
/// formula that does not.
pub(crate) fn may_be(app: &SolveApp, d: &Dialog, side: Side<'_>, name: &str, mm: f64) -> bool {
    let Some(doc) = parameters::document_at(app, d, name, mm) else { return false };
    let there = sizes_in(app, d, side, doc);
    let fits = |size: &Size| size.mm.is_some_and(|v| size.range.takes(v));
    let mut now = sizes_in(app, d, side, parameters::document(app, d)).into_iter().filter(fits);
    now.all(|size| there.iter().any(|other| other.key == size.key && fits(other)))
}

/// [`sizes`] with the parameters as `doc` has them.
fn sizes_in(app: &SolveApp, d: &Dialog, side: Side<'_>, doc: Arc<Document>) -> Vec<Size> {
    let Kind::Primitive { cmd, at, .. } = &d.kind else { return Vec::new() };
    let mut shape = Shape::new(app, d, *at, side, doc);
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

/// The fields of a box, or of the box a wedge is made in.
const BLOCK: [&str; 3] = ["length", "width", "height"];

/// The open shape while its walls are listed.
struct Shape<'a> {
    app: &'a SolveApp,
    d: &'a Dialog,
    /// The design the fields are read in, with the window's own values for its parameters.
    doc: Arc<Document>,
    at: At,
    side: Side<'a>,
    /// The feature Edit Feature has open; none for a new shape.
    saved: Option<&'a Feature>,
    /// The frame of the component the shape is in, or will be made in.
    frame: Mat,
    sizes: Vec<Size>,
}

impl<'a> Shape<'a> {
    fn new(app: &'a SolveApp, d: &'a Dialog, at: At, side: Side<'a>, doc: Arc<Document>) -> Self {
        let s = &app.session;
        let feature = d.editing.and_then(|(id, _)| s.doc.feature(id));
        let component = feature.map_or(s.active_component, |f| f.component);
        let frame = if component != 0 && solidcraft_engine::frames::placed(s) {
            crate::dialogs::feature_frame(s, component)
        } else {
            solidcraft_engine::doc::IDENTITY
        };
        Shape { app, d, doc, at, side, saved: feature, frame, sizes: Vec::new() }
    }

    /// Lists the wall of the field `key`; none when the dialog has no such field.
    fn add(&mut self, key: &'static str, wall: SizeWall, range: Range) {
        let Some(text) = text(self.d, key) else { return };
        let mm = self.value(key).filter(|v| *v >= range.low.min(0.0));
        let parameter = self.parameter(key);
        let plain = mm.is_some() && (parameter.is_some() || solidcraft_engine::doc::expr::is_literal(text));
        self.sizes.push(Size { key, wall, range, mm, plain, parameter });
    }

    /// [`Shape::add`] for a round size about `axis` (a sphere has none), whose field is its
    /// diameter or its radius as the window's Size says, with its arrow to the side at `centre`.
    fn add_round(&mut self, [diameter, radius]: [&'static str; 2], centre: Vec3, axis: Option<Vec3>, range: Range) -> Option<()> {
        let dir = (self.side)(centre, axis)?;
        self.add(diameter, SizeWall { base: centre, dir, share: 0.5 }, range);
        self.add(radius, SizeWall { base: centre, dir, share: 1.0 }, range);
        Some(())
    }

    /// The length (mm) in the field `key`, read as OK reads it; none while it does not evaluate.
    fn value(&self, key: &str) -> Option<f64> {
        crate::length_input::eval(&self.doc, text(self.d, key)?, ValueKind::Length).ok().filter(|v| v.is_finite())
    }

    /// The parameter a pull of the field `key` changes.
    fn parameter(&self, key: &str) -> Option<String> {
        parameters::target(&self.app.session.doc, self.d, text(self.d, key)?)
    }

    /// The number in the field `key`, which has no unit.
    fn number(&self, key: &str) -> Option<f64> {
        crate::length_input::eval(&self.doc, text(self.d, key)?, ValueKind::Unitless).ok().filter(|v| v.is_finite())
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
        let p = expr_point(&self.doc, v)?;
        Some(if saved.is_some_and(|s| *v == crate::dialogs::pt_expr(s)) { apply_point(&self.frame, p) } else { p })
    }

    /// The typed or saved axis, in the world, in every form the command reads as a direction; with
    /// none the shape stands along its component's Z.
    fn placed_axis(&self, saved: Option<&PointExpr>) -> Option<Vec3> {
        let Some(v) = self.d.extra.get("axis") else { return Some(apply_vector(&self.frame, Vec3::Z)) };
        let axis = crate::dialogs::axis_now(&self.doc, v).or_else(|| {
            let typed = serde_json::from_value::<solidcraft_engine::schema::AxisDirExpr>(v.clone()).ok()?;
            crate::dialogs::axis_now(&self.doc, &crate::dialogs::pt_expr(&typed.0))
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
                    Some(f) => crate::hole_refs::base_now(&self.app.session, &self.doc, f, &self.frame, point, axis)?,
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
            let ends = across[1] - across[0] > POINT;
            // Both sides at one parameter go together.
            let together = self.parameter(min).is_some_and(|name| self.parameter(max) == Some(name));
            let range = |low: f64, high: f64| if together { Range::ANY } else { Range { low, high, ends } };
            self.add(min, walls.0, range(f64::NEG_INFINITY, high));
            self.add(max, walls.1, range(low, f64::INFINITY));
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
        self.add_round(["top_diameter", "top_radius"], rise.at(1.0), Some(rise.axis), Range { ends: foot > POINT, ..Range::ABOVE_ZERO })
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
        if let Some(line) = super::coil_axis(self.app, &self.doc, d) {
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
