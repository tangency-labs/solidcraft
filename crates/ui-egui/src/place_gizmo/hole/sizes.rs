//! The sizes of the open Hole window that are pulled in the model (#41261): which field each is,
//! the wall it moves and how far that wall may go, so that a pull never ends in a hole that cannot
//! be built. `cad_geom::size_walls::Bore` stands the walls, and `canvas::size_arrows::hole` draws
//! and pulls them. With several holes the walls are the first one's, and a pull changes them all.
//!
//! The limits are the command's own (`solid.hole`): a counterbore is wider than its hole and ends
//! above its bottom, a countersink is at least as wide.

use cad_geom::size_walls::{Bore, Cone, SizeWall};
use cad_geom::symmetry::MirrorPlane;
use cad_values::Vec3;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::{ModelBody, Operation};
use solidcraft_engine::{Sel, Session};

use crate::SolveApp;
use crate::dialogs::targets::TARGETS;
use crate::dialogs::{Dialog, Kind, TO_OBJECT, resolve_sel_body_names, sels, to_object_on};
use crate::dialogs_hole::{Dim, allowance_mm, bore_diameter, far_side_offered, recess_diameter};
use crate::place_gizmo::primitive::sizes::{Range, Size};

/// The sizes: the bore's diameter, then those of a counterbore and of a countersink.
pub(crate) const DIAMETER: &str = "diameter";
pub(crate) const CB_DIAMETER: &str = "cb_diameter";
pub(crate) const CB_DEPTH: &str = "cb_depth";
pub(crate) const CS_DIAMETER: &str = "cs_diameter";
pub(crate) const CS_ANGLE: &str = "cs_angle";
pub(crate) const KEYS: [&str; 5] = [DIAMETER, CB_DIAMETER, CB_DEPTH, CS_DIAMETER, CS_ANGLE];

/// How much of the bore (mm) a pull leaves at least between the seats at its two ends. Those
/// within a micrometre of each other meet for the command; twice that is left for rounding.
const BETWEEN: f64 = 2e-3;

/// How much wider (mm) than its hole a counterbore with bridge layers is at least: the layers
/// need an edge to lie on.
const BRIDGED: f64 = 0.04;

/// The angle between the sides of a countersink, and how far a pull may take it (radians).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sides {
    pub cone: Cone,
    pub range: (f64, f64),
}

/// The angles between a countersink's sides a pull makes go from the first of these (degrees), or
/// the first whose cone the hole has room for, to the last: between a needle and a flat cone.
const ANGLES: [f64; 10] = [5.0, 10.0, 15.0, 20.0, 30.0, 45.0, 60.0, 90.0, 120.0, 150.0];
const FLATTEST: f64 = 175.0;

/// A counterbore or a countersink, at the entry or on the far side: how deep it goes in a hole of
/// a given diameter (mm).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Seat {
    /// A counterbore's depth, or the head clearance above a countersink's cone.
    flat: f64,
    /// The cone's diameter, and how much deeper it goes for each mm it is wider than the hole.
    wide: f64,
    slope: f64,
}

impl Seat {
    /// A countersink of the diameter `wide` whose sides are at `angle` (radians), below `flat`.
    fn cone(bore: &Bore, wide: f64, angle: f64, flat: f64) -> Option<Seat> {
        let slope = bore.cone(bore.diameter + 1.0, angle, 0.0)?.end;
        Some(Seat { flat, wide, slope })
    }

    fn depth(self, bore: f64) -> f64 {
        self.flat + (self.wide - bore).max(0.0) * self.slope
    }
}

/// The narrowest hole in which two seats touch in the length `room`, as their cones go deeper the
/// narrower it is, and how much wider it is for each mm between them. None where neither is a cone.
fn narrowest(seats: [Seat; 2], room: f64) -> Option<(f64, f64)> {
    let (flat, slope) = seats.iter().fold((0.0, 0.0), |(flat, slope), s| (flat + s.flat + s.wide * s.slope, slope + s.slope));
    (slope > 0.0).then(|| ((flat - room) / slope, slope.recip()))
}

/// The names of the bodies the hole cuts, as the command chooses them (`solid.hole`): those in
/// Target Bodies; with none there, the body on whose face the points were drawn or, in another
/// component, the place is; else the component's that are shown. None: every body.
fn cut(s: &Session, d: &Dialog) -> Option<Vec<String>> {
    let st = s.model.state();
    let targets = d.inputs.iter().find(|i| i.label == TARGETS).map(|i| i.items.as_slice()).unwrap_or_default();
    if !targets.is_empty() {
        return Some(resolve_sel_body_names(&s.doc, &st, targets));
    }
    if d.extra.contains_key("participants") {
        return None;
    }
    let own = |b: &&ModelBody| !b.envelope && s.doc.model_body_component(b) == s.active_component;
    let place = sels(d, 0).first();
    if let Some(Sel::SketchPoint { id }) = place
        && let Some(sketch) = id.split_once(':').and_then(|(sketch, _)| sketch.parse().ok())
        && let Some(body) = solidcraft_engine::sketch_join_target(s, sketch)
        && st.body(&body).is_some_and(|b| own(&b))
    {
        return Some(vec![body]);
    }
    let picked = match place {
        Some(Sel::Face { body, .. }) if !body.is_empty() => {
            let world = s.world_state().ok()?;
            world.body(body).map(|b| b.definition_name().to_owned())
        }
        _ => None,
    };
    if let Some(body) = picked.as_ref().and_then(|name| st.body(name))
        && !own(&body)
    {
        return Some(vec![body.name.clone()]);
    }
    match solidcraft_engine::shown_scope_for(s, Operation::Cut).filter(|shown| !shown.is_empty()) {
        Some(shown) => Some(shown.into_iter().chain(picked).collect()),
        None => Some(st.bodies.iter().filter(own).map(|b| b.name.clone()).collect()),
    }
}

/// How far below the face a hole at `centre` that goes through comes out: at the last face of the
/// bodies it cuts that its axis meets.
fn exit(s: &Session, d: &Dialog, centre: Vec3, out: Vec3) -> Option<f64> {
    let (from, along) = ([centre.x, centre.y, centre.z], [-out.x, -out.y, -out.z]);
    let (state, cut) = (s.world_state().ok()?, cut(s, d));
    let named = |b: &ModelBody| cut.as_ref().is_none_or(|names| names.iter().any(|n| *n == b.name || n == b.definition_name()));
    let cuts = state.bodies.iter().filter(|b| !b.body.is_mesh() && !b.envelope && named(b));
    let hits = cuts.filter_map(|b| b.body.face_hits_by_ray(from, along).ok());
    hits.flatten().map(|hit| hit.distance).filter(|v| *v > 0.0).max_by(f64::total_cmp)
}

/// How far below the face the object picked for To Object ends a hole at `centre`: level with the
/// point it was picked at. None for a plane or another sketch's point, which `exit` stands in for.
fn object(d: &Dialog, centre: Vec3, out: Vec3) -> Option<f64> {
    let picked = d.inputs.iter().find(|i| i.label == TO_OBJECT)?.items.first()?;
    let (Sel::Face { point, .. } | Sel::Vertex { point, .. } | Sel::Edge { point, .. }) = picked else { return None };
    MirrorPlane::through(centre, -out).map(|face| face.height(*point)).filter(|v| *v > 0.0)
}

/// How the view sees the hole: the way its bore's wall is pulled, the line of the eye and the way
/// up on the screen (unit).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    pub side: Vec3,
    pub sight: Vec3,
    pub up: Vec3,
}

/// The text of the size `key` of the Hole window.
pub(crate) fn text<'a>(kind: &'a Kind, key: &str) -> Option<&'a str> {
    let Kind::Hole { diameter, cb_diameter, cb_depth, cs_diameter, cs_angle, .. } = kind else { return None };
    match key {
        DIAMETER => Some(diameter),
        CB_DIAMETER => Some(cb_diameter),
        CB_DEPTH => Some(cb_depth),
        CS_DIAMETER => Some(cs_diameter),
        CS_ANGLE => Some(cs_angle),
        _ => None,
    }
}

/// [`text`], for a pull or a value box to write.
pub(crate) fn text_mut<'a>(kind: &'a mut Kind, key: &str) -> Option<&'a mut String> {
    let Kind::Hole { diameter, cb_diameter, cb_depth, cs_diameter, cs_angle, .. } = kind else { return None };
    match key {
        DIAMETER => Some(diameter),
        CB_DIAMETER => Some(cb_diameter),
        CB_DEPTH => Some(cb_depth),
        CS_DIAMETER => Some(cs_diameter),
        CS_ANGLE => Some(cs_angle),
        _ => None,
    }
}

/// The name of the size `key`, as the window has it.
pub(crate) fn label(kind: &Kind, key: &str) -> &'static str {
    let Kind::Hole { kind, .. } = kind else { return "" };
    let size = match key {
        CB_DIAMETER | CS_DIAMETER => Dim::TopDiameter,
        CB_DEPTH => Dim::CbDepth,
        CS_ANGLE => Dim::CsAngle,
        _ => Dim::Diameter,
    };
    size.label(*kind)
}

/// The open Hole window's sizes for their handles: the walls to pull, and a countersink's sides.
#[derive(Default)]
pub(crate) struct Sizes {
    pub walls: Vec<Size>,
    pub sides: Option<Sides>,
}

/// The sizes of a hole at `centre` on a face that `out` (unit) points out of, with the handles
/// where the view sees them best. None for any other window.
pub(crate) fn sizes(app: &SolveApp, d: &Dialog, centre: Vec3, out: Vec3, seen: Seen) -> Sizes {
    let Kind::Hole { diameter, depth, kind, cb_diameter, cb_depth, cs_diameter, cs_angle, opts } = &d.kind else { return Sizes::default() };
    let doc = &app.session.doc;
    let plain = |text: &str, kind: ValueKind| crate::hole_params::plain(doc, &d.kind, text, kind);
    // The other fields as the parameters pulled so far leave them.
    let changed = crate::hole_params::values(doc, &d.kind);
    let eval = |text: &str, kind: ValueKind| crate::hole_params::read(doc, changed.as_ref(), text, kind);
    let length = |text: &str| eval(text, ValueKind::Length).filter(|v| *v > 0.0);
    let mut sizes = Sizes::default();
    let mut add = |key: &'static str, text: &str, mm: Option<f64>, wall: SizeWall, range: Range| {
        sizes.walls.push(Size { key, wall, range, mm, plain: mm.is_some() && plain(text, ValueKind::Length) });
    };
    // As it is cut, with its print allowance (#36051); so are the recess's.
    let wide = bore_diameter(doc, diameter, opts, &eval);
    let bore = Bore { centre, out, side: seen.side, diameter: wide.unwrap_or(0.0) };
    let to_object = to_object_on(&d.inputs);
    let layers = 2.0 * length(&opts.bridge).filter(|_| *kind == 1).unwrap_or(0.0);
    let far = (opts.far != 0 && far_side_offered(opts, to_object)).then(|| {
        let wide = length(&opts.far_diameter);
        let cone = || Seat::cone(&bore, wide?, eval(&opts.far_angle, ValueKind::Angle)?, 0.0);
        let seat = if opts.far == 1 { length(&opts.far_depth).map(|flat| Seat { flat, ..Seat::default() }) } else { cone() };
        (wide, seat.unwrap_or_default())
    });
    let far_seat = far.map_or(Seat::default(), |(_, seat)| seat);
    // The length the hole has for its seats: down to its bottom, or to where it comes out, asked
    // only where the seat there or a bridge needs it. The counterbore of a hole through all that is
    // deeper than the part is only a wider hole.
    let bottom = if to_object { object(d, centre, out) } else { length(depth).filter(|_| !opts.all) };
    let through = bottom.is_none() && (to_object || opts.all && layers > 0.0);
    let comes_out = (far.is_some() || through).then(|| exit(&app.session, d, centre, out)).flatten();
    let long = match (bottom, comes_out) {
        (Some(bottom), Some(exit)) => Some(bottom.min(exit)),
        (bottom, exit) => bottom.or(exit),
    };
    let room = long.map(|long| long - layers - far_seat.depth(bore.diameter));
    // Where the bore starts below the face, and the widest its recesses leave it.
    let mut from = 0.0;
    let mut range = Range::ABOVE_ZERO;
    let mut sides = None;
    let mut near = None;
    match *kind {
        1 => {
            let (top, deep) = (recess_diameter(doc, opts, 1, cb_diameter, &eval), length(cb_depth));
            let (edge, reached) = if layers > 0.0 { (BRIDGED, true) } else { (0.0, false) };
            add(CB_DIAMETER, cb_diameter, top, bore.edge(seen.sight, seen.up), Range::ABOVE_ZERO.from(bore.diameter + edge, reached));
            // The hole goes on below its counterbore, under the two layers of a bridge.
            let floor = room.map_or(Range::ABOVE_ZERO, |room| Range::ABOVE_ZERO.to(room, false).short(BETWEEN));
            add(CB_DEPTH, cb_depth, deep, bore.floor(top.unwrap_or(bore.diameter)), floor);
            from = deep.unwrap_or(0.0);
            near = Some(Seat { flat: from, ..Seat::default() });
            if let Some(top) = top {
                range = range.to(top - edge, reached);
            }
        }
        2 => {
            let top = recess_diameter(doc, opts, 2, cs_diameter, &eval);
            let pocket = length(&opts.head_clearance).unwrap_or(0.0);
            let angle = eval(cs_angle, ValueKind::Angle);
            let seat = angle.and_then(|angle| Seat::cone(&bore, top?, angle, pocket));
            // Only a seat on the far side holds the cone: one deeper than a blind hole ends there.
            let room = room.filter(|_| far.is_some());
            let mut edge = Range::ABOVE_ZERO.from(bore.diameter, wide.is_some());
            if let (Some(seat), Some(room)) = (seat, room) {
                edge = edge.to(bore.diameter + ((room - pocket) / seat.slope).max(0.0), false).short(BETWEEN / seat.slope);
            }
            add(CS_DIAMETER, cs_diameter, top, bore.edge(seen.sight, seen.up), edge);
            from = pocket;
            if let Some(top) = top {
                range = range.to(top, true);
                let cone = angle.and_then(|angle| bore.cone(top, angle, pocket));
                from = cone.map_or(pocket, |cone| cone.end);
                let fits = |degrees: &f64| match (bore.cone(top, degrees.to_radians(), pocket), room) {
                    (Some(cone), Some(room)) => cone.end < room - BETWEEN,
                    (cone, _) => cone.is_some(),
                };
                let sharpest = ANGLES.into_iter().find(fits).unwrap_or(FLATTEST);
                let turns = cone.filter(|_| plain(cs_angle, ValueKind::Angle));
                sides = turns.map(|cone| Sides { cone, range: (sharpest.to_radians(), FLATTEST.to_radians()) });
            }
            near = seat;
        }
        _ => {}
    }
    if let Some((Some(wide), _)) = far {
        range = range.to(wide, opts.far == 2);
    }
    if let (Some(_), Some(long)) = (far, long)
        && let Some((low, wider)) = narrowest([near.unwrap_or_default(), far_seat], long)
    {
        range = range.from(low, false).short(BETWEEN * wider);
    }
    // A tapped hole's diameter comes from its thread, a clearance hole's from its bolt.
    if !opts.tapped && !opts.clearance {
        // The field holds the diameter without the allowance: the wall stands past it by the
        // allowance, and the ends of its range are as much lower.
        let allowance = allowance_mm(doc, opts);
        let mut wall = bore.wall(from);
        wall.base = wall.at(allowance);
        let typed = wide.and_then(|_| length(diameter));
        add(DIAMETER, diameter, typed, wall, range.shifted(-allowance).from(0.0, false));
    }
    sizes.sides = sides;
    sizes
}
