//! The sizes of the open Boss, Lip, Rest and Snap Fit windows that are pulled in the model
//! (#41267), beside the arrow of the Height or the Length: which field each is, the wall it moves
//! and how far that wall may go, so that a pull never ends in a feature that cannot be built.
//! `cad_geom::plastic_walls` stands the walls, and `canvas::size_arrows::plastic` draws and pulls
//! them. The limits are the evaluator's own (`doc::eval`, `plastic_eval`).

use cad_geom::plastic_walls::{Arm, RimPlace, Stud};
use cad_geom::size_walls::{Bore, SizeWall};
use cad_values::Vec3;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::plastic::{PLASTIC_MIN_SIZE, PlasticValues};

use super::primitive::sizes::{Range, Size};
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_plastic::Pl;

/// One size and how its arrow is drawn.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Handle {
    pub size: Size,
    /// In the second colour.
    pub second: bool,
    /// The arrow runs to the wall from where the size is zero, as a depth's does, instead of
    /// standing on it.
    pub runs: bool,
}

/// A plastic feature's length: above zero, and no shorter than the evaluator takes.
fn lengths() -> Range {
    Range::ABOVE_ZERO.short(PLASTIC_MIN_SIZE)
}

/// The window's fields as numbers, the parameters as the pulls so far leave them.
struct Read<'a> {
    app: &'a SolveApp,
    d: &'a Dialog,
    changed: Option<solidcraft_engine::doc::Document>,
}

impl<'a> Read<'a> {
    fn new(app: &'a SolveApp, d: &'a Dialog) -> Self {
        Read { app, d, changed: crate::hole_params::values(&app.session.doc, &d.kind) }
    }

    fn value(&self, text: &str, kind: ValueKind) -> Option<f64> {
        crate::hole_params::read(&self.app.session.doc, self.changed.as_ref(), text, kind)
    }

    fn length(&self, text: &str) -> Option<f64> {
        self.value(text, ValueKind::Length).filter(|v| *v > 0.0)
    }

    /// The size in the field `text`, for its arrow: `shown` when the arrow stands for a value the
    /// field does not have yet, which stays so until the arrow is pulled.
    fn size(&self, key: &'static str, text: &str, shown: Option<f64>, wall: SizeWall, range: Range) -> Size {
        let mm = self.length(text).or(shown);
        let plain = mm.is_some() && (shown.is_some() || crate::hole_params::plain(&self.app.session.doc, &self.d.kind, text, ValueKind::Length));
        Size { key, wall, range, mm, plain }
    }

    /// What the plastic rule of the body the feature is on gives; none without a rule.
    fn rule(&self) -> Option<PlasticValues> {
        let doc = &self.app.session.doc;
        let Sel::Face { body, .. } = self.d.inputs.first()?.items.first()? else { return None };
        let world = crate::open_meshing::session_world(&self.app.session);
        let rule = doc.plastic_rule_for(world.body(body)?.definition_name())?;
        doc.plastic_values(&self.changed.as_ref().unwrap_or(doc).param_values().0, &rule).ok()
    }

    /// The draft typed, or the rule's while the field is empty.
    fn draft(&self, text: &str) -> Option<f64> {
        if text.trim().is_empty() { Some(self.rule().map_or(0.0, |rule| rule.draft)) } else { self.value(text, ValueKind::Angle) }
    }
}

/// How the view sees the feature.
#[derive(Clone, Copy)]
pub(crate) struct Seen<'a> {
    /// The way the arrow of a round size goes, for the point it stands at.
    pub side: &'a dyn Fn(Vec3) -> Option<Vec3>,
    /// The place on a lip's edge that its Width arrow starts at.
    pub rim: Option<RimPlace>,
}

/// The sizes of the open plastic window for their arrows, of a feature at `foot` on a face that
/// `out` (unit) points out of. None for any other window, or while the feature has no shape.
pub(crate) fn handles(app: &SolveApp, d: &Dialog, foot: Vec3, out: Vec3, seen: Seen<'_>) -> Vec<Handle> {
    let Kind::Plastic(pl) = &d.kind else { return Vec::new() };
    let read = Read::new(app, d);
    let handles = match pl {
        Pl::Boss { .. } => boss(&read, pl, foot, out, seen),
        Pl::Lip { .. } => lip(&read, pl, seen),
        Pl::Rest { .. } => rest(&read, pl, foot, out, seen),
        Pl::SnapFit { .. } => snap_fit(&read, pl, foot, out),
        Pl::Rules { .. } | Pl::Assign { .. } => None,
    };
    handles.unwrap_or_default()
}

/// The side of the post, and in the second colour the hole's: its wall at the top, across from the
/// post's arrow, and its bottom, half way between the two walls, clear of the Height arrow.
fn boss(read: &Read, pl: &Pl, foot: Vec3, out: Vec3, seen: Seen<'_>) -> Option<Vec<Handle>> {
    let Pl::Boss { diameter, height, hole_diameter, hole_depth, draft, .. } = pl else { return None };
    let stud = Stud::new(foot, out, read.length(height)?, read.draft(draft)?)?;
    let side = (seen.side)(foot)?;
    let (wide, hole) = (read.length(diameter), read.length(hole_diameter));
    // Left empty, the hole goes down to the face.
    let to_face = hole_depth.trim().is_empty().then_some(stud.height);
    let narrows = stud.narrows(if hole.is_some() { read.length(hole_depth).or(to_face).unwrap_or(0.0) } else { 0.0 });
    let range = lengths().from(narrows + hole.unwrap_or(0.0), false);
    let mut handles = vec![Handle { size: read.size("diameter", diameter, None, stud.side(side), range), second: false, runs: false }];
    if hole_diameter.trim().is_empty() {
        return Some(handles);
    }
    let bore = Bore { centre: stud.top(), out, side: -side, diameter: hole.unwrap_or(0.0) };
    let range = wide.map_or(lengths(), |wide| lengths().to(wide - narrows, false));
    handles.push(Handle { size: read.size("hole_diameter", hole_diameter, None, bore.wall(0.0), range), second: true, runs: false });
    let deepest = wide.zip(hole).and_then(|(wide, hole)| stud.wider_down_to(wide, hole));
    let range = deepest.map_or(lengths(), |deepest| lengths().to(deepest, false));
    let floor = bore.floor(wide.or(hole).unwrap_or(0.0));
    handles.push(Handle { size: read.size("hole_depth", hole_depth, to_face, floor, range), second: true, runs: true });
    Some(handles)
}

/// The width, across the rim from the edge it starts at. The other edge is as far as it goes.
fn lip(read: &Read, pl: &Pl, seen: Seen<'_>) -> Option<Vec<Handle>> {
    let Pl::Lip { groove, width, gap, .. } = pl else { return None };
    let RimPlace { at, into, wide } = seen.rim?;
    // A groove is its clearance wider than the lip that goes in it.
    let gap = match (*groove, gap.trim().is_empty()) {
        (false, _) => 0.0,
        (true, true) => read.rule().map_or(0.0, |rule| rule.clearance),
        (true, false) => read.value(gap, ValueKind::Length)?.max(0.0),
    };
    let wall = SizeWall { base: at, dir: into, share: 1.0 };
    let wall = SizeWall { base: wall.at(gap), ..wall };
    let size = read.size("width", width, None, wall, lengths().to(wide - gap, false));
    Some(vec![Handle { size, second: false, runs: true }])
}

/// The side of a round rest, or two sides of a rectangular one. Its wall and its draft need room.
fn rest(read: &Read, pl: &Pl, foot: Vec3, out: Vec3, seen: Seen<'_>) -> Option<Vec<Handle>> {
    let Pl::Rest { round, diameter, width, length, height, draft, thickness, .. } = pl else { return None };
    let stud = Stud::new(foot, out, read.length(height)?, read.draft(draft)?)?;
    let least = if thickness.trim().is_empty() { stud.narrows(0.0) } else { 2.0 * read.length(thickness)? };
    let range = lengths().from(least, false);
    if *round {
        let size = read.size("diameter", diameter, None, stud.side((seen.side)(foot)?), range);
        return Some(vec![Handle { size, second: false, runs: false }]);
    }
    let [along, across] = stud.sides(super::rest::along(read.app, read.d, out));
    Some(vec![
        Handle { size: read.size("width", width, None, across, range), second: false, runs: false },
        Handle { size: read.size("length", length, None, along, range), second: true, runs: false },
    ])
}

/// The back and one side of the arm, and in the second colour the point and the underside of the
/// catch, whichever way it points.
fn snap_fit(read: &Read, pl: &Pl, foot: Vec3, out: Vec3) -> Option<Vec<Handle>> {
    let Pl::SnapFit { length, thickness, width, catch_depth, catch_length, .. } = pl else { return None };
    let long = read.length(length)?;
    let size = |text: &str| read.length(text).unwrap_or(0.0);
    let walls = Arm {
        foot,
        out,
        hook: super::snap_fit::catch(read.d, out)?,
        length: long,
        thickness: size(thickness),
        width: size(width),
        catch_depth: size(catch_depth),
        catch_length: size(catch_length),
    }
    .walls()?;
    Some(vec![
        Handle { size: read.size("thickness", thickness, None, walls.thickness, lengths()), second: false, runs: false },
        Handle { size: read.size("catch_depth", catch_depth, None, walls.catch_depth, lengths()), second: true, runs: false },
        Handle { size: read.size("width", width, None, walls.width, lengths()), second: false, runs: false },
        // The catch is shorter than the arm.
        Handle { size: read.size("catch_length", catch_length, None, walls.catch_length, lengths().to(long, false)), second: true, runs: false },
    ])
}
