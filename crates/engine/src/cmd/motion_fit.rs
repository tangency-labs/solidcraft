//! A planar four-bar fitted to target points (#44942): `motion.fit_linkage` looks for values of
//! chosen dimensions that take a point of the coupler through points in order, and says what holds
//! between them; `motion.set_linkage` sets such values in one undo step.
//!
//! The linkage is read from the design's joints. Its motion is worked out by [`cad_geom::four_bar`]
//! and the search is [`cad_geom::four_bar_fit`]'s; every result is then built on a copy of the
//! design and driven through its motion by the joints themselves.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use cad_geom::four_bar::{FourBar, MAX_TURNS, PINS, Pin, Side, Trouble};
use cad_geom::four_bar_fit::{self as search, Candidate, MAX_DIMENSIONS, MAX_TARGETS, Target, Task, Verdict};
use cad_geom::four_bar_read::{self as reading, Axes, Dimension, Hinge, NoFourBar, Seat, Seen, Straight};
use cad_geom::steps::{Steps, now, rest};
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::expr::{self, Kind};
use solidcraft_doc::joints::{self, Joint, JointKind, JointOrigin, OriginResolver, Snap};
use solidcraft_doc::{Mat, apply_point, apply_vector, mat_inverse, mat_mul};
use solidcraft_geom::Vec3Geom;
use web_time::Instant;

use super::{associative, drive_with_contact, joint_id, path_world, traced_point};
use crate::cmd::compare::caller_cancelled;
use crate::cmd::joints::{occurrence_id, resolve_holding};
use crate::params::bad;
use crate::schema::motion_fit::{
    FitLinkageParams, LinkLengths, LinkageCandidate, LinkageDimension, LinkageDimensionNow, LinkageFit, LinkageFrame, LinkageHit, LinkageNow,
    LinkageProblem, LinkageProblemKind, LinkageReplay, LinkageSearch, LinkageSet, LinkageSetReply, LinkageTarget, LinkageVary, LinkageVerdict,
    SetLinkageParams,
};
use crate::{EngineError, Result, Session};

const FIT: &str = "motion.fit_linkage";
const SET: &str = "motion.set_linkage";

/// The step a result is driven by, radians.
const STEP: f64 = 5.0 * std::f64::consts::PI / 180.0;
/// Between the points of a result's path, radians, and the most of them.
const PATH_STEP: f64 = 2.0 * std::f64::consts::PI / 180.0;
const MAX_PATH: usize = 720;

pub(super) const FIT_DOC: &str = "joint: id|name of the revolute joint between the ground and the crank; occurrence: id|name (or a path of ids) and point: [x, y, z] \
     world point: the marker, on the coupler; targets?: [{point: [x, y] | [x, y, z] in `frame`, angle?: degrees of the joint}…] in the order to \
     pass them (none: only the linkage as it is); vary: [{parameter: name | dimensions: [crank | coupler | rocker | ground | \
     crank_pivot_x|y|z | rocker_pivot_x|y|z…] held equal, min, max}…] (mm); frame?: id|name of an occurrence on the ground; from?: degrees \
     (default where the joint is); to?: degrees, needed when the last target has no angle; tolerance?: mm (default 0.01); min_transmission?: \
     degrees; starts? (default 24); candidates? (default 5); budget_s? (default 20); point_ref?: a joint origin snap - only a result whose \
     verdict is `fits` meets every target with the motion between them checked";
pub(super) const SET_DOC: &str = "joint: id|name of the joint that drives the crank; set: [{parameter: name | dimensions: […], value}…] as a result of \
     motion.fit_linkage gives them; frame?: as there - one undo step; motion studies and the parts' shapes stay";

/// The four joints of the linkage and which link each of its parts is.
struct Bar {
    joints: [u64; 4],
    /// Whether each joint's `a` is on the first of its links.
    forward: [bool; 4],
    ground: BTreeSet<u64>,
}

/// The point followed.
struct Marker {
    path: Vec<u64>,
    origin: JointOrigin,
}

/// What a value is given to.
enum Knob {
    Parameter { name: String, kind: Kind },
    Dimensions(Vec<LinkageDimension>),
}

impl LinkageDimension {
    /// Every one.
    pub const ALL: [LinkageDimension; 10] = [
        LinkageDimension::Ground,
        LinkageDimension::Crank,
        LinkageDimension::Coupler,
        LinkageDimension::Rocker,
        LinkageDimension::CrankPivotX,
        LinkageDimension::CrankPivotY,
        LinkageDimension::CrankPivotZ,
        LinkageDimension::RockerPivotX,
        LinkageDimension::RockerPivotY,
        LinkageDimension::RockerPivotZ,
    ];

    fn of(self, axes: &Axes) -> Dimension {
        match self {
            LinkageDimension::Crank => Dimension::Crank,
            LinkageDimension::Coupler => Dimension::Coupler,
            LinkageDimension::Rocker => Dimension::Rocker,
            LinkageDimension::Ground => Dimension::Ground,
            LinkageDimension::CrankPivotX => Dimension::CrankPivot(axes.x),
            LinkageDimension::CrankPivotY => Dimension::CrankPivot(axes.y),
            LinkageDimension::CrankPivotZ => Dimension::CrankPivot(axes.z),
            LinkageDimension::RockerPivotX => Dimension::RockerPivot(axes.x),
            LinkageDimension::RockerPivotY => Dimension::RockerPivot(axes.y),
            LinkageDimension::RockerPivotZ => Dimension::RockerPivot(axes.z),
        }
    }

    fn name(self) -> String {
        serde_json::to_value(self).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
    }

    /// Whether `other` places the same pivot too, so that the two can't be set apart.
    fn clashes(self, other: LinkageDimension) -> bool {
        use LinkageDimension::{Coupler, Crank, Ground, Rocker};
        let length = |d| matches!(d, Crank | Coupler | Rocker);
        self == other || (self == Ground && !length(other)) || (other == Ground && !length(self))
    }

    fn is_length(self) -> bool {
        matches!(self, LinkageDimension::Crank | LinkageDimension::Coupler | LinkageDimension::Rocker | LinkageDimension::Ground)
    }
}

fn stopped(s: &Session) -> bool {
    s.stop.is_stopped() || caller_cancelled()
}

fn unless_stopped(s: &Session, cmd: &str) -> Result<()> {
    if stopped(s) { Err(EngineError::Cancelled(cmd.into())) } else { Ok(()) }
}

fn joint(s: &Session, id: u64) -> Option<&Joint> {
    s.doc.assembly.joints.iter().find(|j| j.id == id)
}

fn name_of(s: &Session, id: u64) -> String {
    joint(s, id).map_or_else(|| id.to_string(), |j| j.name.clone())
}

/// The parts that move as one: every occurrence by the least id of its group, the fixed ones by 0.
struct Groups(BTreeMap<u64, u64>);

impl Groups {
    fn of(s: &Session) -> Groups {
        let mut g = Groups(BTreeMap::new());
        let rigid = |j: &Joint| j.kind == JointKind::Rigid && !j.suppressed;
        let own = s.doc.assembly.joints.iter().filter(|j| rigid(j));
        let groups = s.doc.rigid_group_joints();
        let welds = s.doc.weld_joints(&s.model.state(), &groups);
        for j in own.chain(&groups).chain(&welds) {
            g.join(j.a.occurrence, j.b.occurrence);
        }
        let jointed: BTreeSet<u64> = s.doc.assembly.joints.iter().filter(|j| !j.suppressed).flat_map(|j| [j.a.occurrence, j.b.occurrence]).collect();
        for o in &s.doc.occurrences {
            if o.grounded || (o.parent != 0 && !jointed.contains(&o.id)) {
                g.join(o.id, o.parent);
            }
        }
        g
    }

    fn root(&self, mut id: u64) -> u64 {
        // Each step goes to a smaller id.
        while let Some(up) = self.0.get(&id) {
            id = *up;
        }
        id
    }

    fn join(&mut self, a: u64, b: u64) {
        let (a, b) = (self.root(a), self.root(b));
        if a != b {
            self.0.insert(a.max(b), a.min(b));
        }
    }
}

/// The planar four-bar that joint `id` drives, with `on` on its coupler where that is given.
fn find(s: &Session, id: u64, on: Option<u64>, cmd: &str) -> Result<Bar> {
    let groups = Groups::of(s);
    let hinges: Vec<(u64, u64, u64)> = s
        .doc
        .assembly
        .joints
        .iter()
        .filter(|j| !j.suppressed && matches!(j.kind, JointKind::Revolute | JointKind::Cylindrical))
        .map(|j| (j.id, groups.root(j.a.occurrence), groups.root(j.b.occurrence)))
        .filter(|(_, a, b)| a != b)
        .collect();
    let name = name_of(s, id);
    let Some(&(_, a, b)) = hinges.iter().find(|(j, ..)| *j == id) else {
        return Err(bad(cmd, format!("'{name}' turns no part: give the revolute joint between the ground and the crank")));
    };
    if a != 0 && b != 0 {
        return Err(bad(
            cmd,
            format!("neither part of '{name}' is fixed: give the joint between the ground and the crank, and ground the part that stands still"),
        ));
    }
    let crank = a.max(b);
    // The hinges of a link, with the link at the other end and whether the link given is their `a`.
    let from = |link: u64| {
        hinges.iter().filter_map(move |&(j, a, b)| match link {
            l if l == a => Some((j, b, true)),
            l if l == b => Some((j, a, false)),
            _ => None,
        })
    };
    let on = on.map(|o| groups.root(o));
    let mut found = Vec::new();
    for (crank_pin, coupler, second) in from(crank).filter(|(_, l, _)| *l != 0) {
        for (rocker_pin, rocker, third) in from(coupler).filter(|(_, l, _)| *l != 0 && *l != crank) {
            for (rocker_pivot, _, last) in from(rocker).filter(|(_, l, _)| *l == 0) {
                found.push((coupler, [id, crank_pin, rocker_pin, rocker_pivot], [a == 0, second, third, !last]));
            }
        }
    }
    if found.is_empty() {
        return Err(bad(
            cmd,
            format!(
                "'{name}' drives no four-bar: a crank, a coupler and a rocker, joined by revolute joints, with the rocker's other end on the ground"
            ),
        ));
    }
    if let Some(on) = on {
        found.retain(|(coupler, ..)| *coupler == on);
        if found.is_empty() {
            return Err(bad(cmd, format!("the point must be on the coupler, the part between the crank and the rocker that '{name}' drives")));
        }
    }
    let mut found = found.into_iter();
    let (Some((_, joints, forward)), None) = (found.next(), found.next()) else {
        return Err(bad(cmd, format!("'{name}' drives more than one four-bar: suppress the joints that are not part of the one meant")));
    };
    let ground = std::iter::once(0).chain(s.doc.occurrences.iter().map(|o| o.id)).filter(|o| groups.root(*o) == 0).collect();
    Ok(Bar { joints, forward, ground })
}

fn row(m: &Mat, k: usize) -> Vec3 {
    m.get(k).map_or(Vec3::ZERO, |r| Vec3::new(r[0], r[1], r[2]))
}

/// The frames of the linkage's joints as the parts stand.
fn hinges(s: &Session, bar: &Bar, cmd: &str) -> Result<[Hinge; 4]> {
    let st = s.model.state();
    let resolver = OriginResolver::new(&s.doc, &st);
    let params = joints::Params::new(&s.doc);
    let mut out = Vec::with_capacity(4);
    for (id, forward) in bar.joints.into_iter().zip(bar.forward) {
        let j = joint(s, id).ok_or_else(|| bad(cmd, "a joint of the linkage is gone"))?;
        let a = j.offset_frame_a(resolver.world(&j.a)?);
        let flip = mat_inverse(&joints::flip_of(j)).ok_or_else(|| bad(cmd, format!("'{}' has no direction", j.name)))?;
        // The second side as it would be with the value at 0 turned by the value.
        let b = mat_mul(&resolver.world(&j.b)?, &flip);
        let [a, b] = [a, b].map(|m| Seat { origin: row(&m, 3), x: row(&m, 0) });
        let axis = row(&j.offset_frame_a(resolver.world(&j.a)?), 2);
        let range = joints::expressed_limits(&params, j)?.first().copied().flatten().map_or([f64::NEG_INFINITY, f64::INFINITY], |(lo, hi)| [lo, hi]);
        let (base, moving) = if forward { (a, b) } else { (b, a) };
        out.push(Hinge { base, moving, axis, forward, range });
    }
    <[Hinge; 4]>::try_from(out).map_err(|_| bad(cmd, "a joint of the linkage is gone"))
}

/// Where the frame the targets are given in is in the world.
fn placed(s: &Session, frame: u64) -> Mat {
    if frame == 0 { solidcraft_doc::IDENTITY } else { joints::occurrence_world(&s.doc, frame) }
}

fn axes(s: &Session, frame: u64) -> Axes {
    let m = placed(s, frame);
    Axes { origin: row(&m, 3), x: row(&m, 0), y: row(&m, 1), z: row(&m, 2) }
}

/// What is asked about: the linkage, the marker and the frame.
struct Ask {
    bar: Bar,
    marker: Option<Marker>,
    frame: u64,
}

impl Ask {
    fn new(s: &Session, joint: &Value, marker: Option<Marker>, frame: Option<&Value>, cmd: &str) -> Result<Ask> {
        let id = joint_id(s, Some(joint).filter(|v| !v.is_null()), cmd)?;
        let bar = find(s, id, marker.as_ref().map(|m| m.origin.occurrence), cmd)?;
        let frame = match frame {
            None | Some(Value::Null) => 0,
            Some(v) => occurrence_id(s, Some(v), cmd)?,
        };
        if !bar.ground.contains(&frame) {
            return Err(bad(cmd, "`frame` must be a part that stands still with the linkage's ground"));
        }
        Ok(Ask { bar, marker, frame })
    }

    fn driver(&self) -> u64 {
        self.bar.joints[0]
    }

    /// The linkage as it stands in `s`.
    fn seen(&self, s: &Session, side: Option<Side>, cmd: &str) -> Result<Seen> {
        self.read(s, side, cmd).map(|(seen, _)| seen)
    }

    fn read(&self, s: &Session, side: Option<Side>, cmd: &str) -> Result<(Seen, [Hinge; 4])> {
        let hinges = hinges(s, &self.bar, cmd)?;
        let marker = match &self.marker {
            Some(m) => marker_at(s, m, cmd)?,
            None => hinges[1].moving.origin,
        };
        let values = self.bar.joints.map(|id| joint(s, id).and_then(|j| j.values.first().copied()).unwrap_or(0.0));
        let named = |pin: Pin| PINS.into_iter().zip(self.bar.joints).find(|(p, _)| *p == pin).map_or_else(String::new, |(_, id)| name_of(s, id));
        let seen = reading::read(&hinges, marker, &axes(s, self.frame), values, side).map_err(|why| {
            bad(
                cmd,
                match why {
                    NoFourBar::NotParallel(pin) => {
                        format!("the axis of '{}' is not parallel to that of '{}': the linkage is not planar", named(pin), named(Pin::CrankPivot))
                    }
                    NoFourBar::NoLength => "two joints of one link share an axis, so it has no length".to_owned(),
                    NoFourBar::NotNumbers => "the linkage's joints have no usable positions".to_owned(),
                },
            )
        })?;
        Ok((seen, hinges))
    }
}

/// Where the marker is in the world.
fn marker_at(s: &Session, m: &Marker, cmd: &str) -> Result<Vec3> {
    let local = apply_point(&joints::resolve_origin(&s.doc, &s.model.state(), &m.origin)?, Vec3::ZERO);
    Ok(apply_point(&path_world(s, &m.path, cmd)?, local))
}

/// The side of the joint that `d` places: the joint's index and whether it is `a`.
fn side_of(bar: &Bar, d: Dimension) -> (usize, bool) {
    let (pin, second) = reading::placed_by(d);
    let i = PINS.iter().position(|p| *p == pin).unwrap_or(0);
    (i, bar.forward.get(i).copied().unwrap_or(true) != second)
}

/// The point a joint's side can be moved by, where it is one.
fn movable(o: &mut JointOrigin) -> Option<&mut Vec3> {
    match &mut o.snap {
        _ if !o.inside.is_empty() => None,
        Snap::Point { point, slot_faces: None, .. } => Some(point),
        Snap::Frame { origin, .. } => Some(origin),
        _ => None,
    }
}

/// Why `d` can't be set, if it can't.
fn fixed(s: &Session, bar: &Bar, d: Dimension) -> Option<String> {
    let (i, a) = side_of(bar, d);
    let j = joint(s, *bar.joints.get(i)?)?;
    let mut side = if a { j.a.clone() } else { j.b.clone() };
    if movable(&mut side).is_some() {
        return None;
    }
    let part = s.doc.occurrences.iter().find(|o| o.id == side.occurrence).map_or("the design", |o| o.name.as_str());
    Some(format!("'{}' sits on geometry of {part}: vary the parameter that places it", j.name))
}

fn knob(s: &Session, ask: &Ask, seen: &Seen, parameter: Option<&str>, dimensions: Option<&[LinkageDimension]>, cmd: &str) -> Result<Knob> {
    match (parameter, dimensions) {
        (Some(name), None) => {
            let name = name.trim();
            if s.doc.is_driven_param(name) {
                return Err(bad(cmd, format!("'{name}' is measured, not set")));
            }
            let p = s.doc.param(name).ok_or_else(|| bad(cmd, format!("there is no parameter '{name}'")))?;
            if let Some(from) = expr::references(&p.expr).first() {
                return Err(bad(cmd, format!("'{name}' is worked out from '{from}': vary that instead")));
            }
            match p.kind() {
                kind @ (Kind::Length | Kind::Angle | Kind::Unitless) => Ok(Knob::Parameter { name: name.to_owned(), kind }),
                _ => Err(bad(cmd, format!("'{name}' is no length, angle or plain number"))),
            }
        }
        (None, Some(list)) if !list.is_empty() => {
            let axes = axes(s, ask.frame);
            for d in list {
                if let Dimension::CrankPivot(way) | Dimension::RockerPivot(way) = d.of(&axes)
                    && !seen.holds(way)
                {
                    return Err(bad(cmd, format!("{} is not in the plane the linkage moves in", d.name())));
                }
                if let Some(why) = fixed(s, &ask.bar, d.of(&axes)) {
                    return Err(bad(cmd, format!("{}: {why}", d.name())));
                }
            }
            Ok(Knob::Dimensions(list.to_vec()))
        }
        _ => Err(bad(cmd, "give each thing to vary or set either a `parameter` or `dimensions`")),
    }
}

/// Nothing is set twice.
fn apart(knobs: &[Knob], cmd: &str) -> Result<()> {
    let mut names = BTreeSet::new();
    let mut dimensions: Vec<LinkageDimension> = Vec::new();
    for k in knobs {
        match k {
            Knob::Parameter { name, .. } if !names.insert(name.as_str()) => return Err(bad(cmd, format!("'{name}' is given twice"))),
            Knob::Parameter { .. } => {}
            Knob::Dimensions(list) => {
                for d in list {
                    if let Some(other) = dimensions.iter().find(|o| d.clashes(**o)) {
                        return Err(bad(cmd, format!("{} and {} place the same joint", other.name(), d.name())));
                    }
                    dimensions.push(*d);
                }
            }
        }
    }
    Ok(())
}

/// The value of each knob in `s`, in mm, degrees or as it is.
fn values_now(s: &Session, knobs: &[Knob], seen: &Seen, axes: &Axes) -> Vec<f64> {
    let (vals, _) = s.doc.param_values();
    knobs
        .iter()
        .map(|k| match k {
            Knob::Parameter { name, .. } => vals.get(name).map_or(f64::NAN, |v| expr::reported_value(*v)),
            Knob::Dimensions(list) => list.first().map_or(f64::NAN, |d| seen.measure(d.of(axes))),
        })
        .collect()
}

fn typed(kind: Kind, v: f64) -> String {
    match kind {
        Kind::Angle => format!("{v} deg"),
        Kind::Length => format!("{v} mm"),
        _ => format!("{v}"),
    }
}

/// The parameter values among `values`, as `parameters.change` takes them.
fn changes(knobs: &[Knob], values: &[f64]) -> serde_json::Map<String, Value> {
    let each = knobs.iter().zip(values);
    each.filter_map(|(k, v)| if let Knob::Parameter { name, kind } = k { Some((name.clone(), json!(typed(*kind, *v)))) } else { None }).collect()
}

fn failed(s: &Session) -> BTreeSet<u64> {
    s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.id).collect()
}

/// `s` with the parameters among `values` set, or why it can't be built.
fn with_parameters(s: &mut Session, knobs: &[Knob], values: &[f64], cmd: &str) -> Result<()> {
    let set = changes(knobs, values);
    if set.is_empty() {
        return Ok(());
    }
    let before = failed(s);
    crate::cmd::parameters::change(s, &json!({"changes": set}))?;
    if let Some(r) = s.model.results.iter().find(|r| r.error.is_some() && !before.contains(&r.id)) {
        return Err(bad(cmd, format!("'{}' can't be built with these values: {}", r.name, r.error.as_deref().unwrap_or_default())));
    }
    Ok(())
}

/// How far the sides of joints move on their parts for `values`: the joint, whether its `a`, and
/// the way in the part's own coordinates.
type Moves = Vec<(u64, bool, Vec3)>;

/// What `values` make of the linkage, on `t`, a copy of the design with the parameters among them
/// set, whose joints this moves: the linkage and the moves.
fn with_dimensions(t: &mut Session, ask: &Ask, knobs: &[Knob], values: &[f64], side: Side, cmd: &str) -> Result<(Seen, Moves)> {
    let (seen, hinges) = ask.read(t, Some(side), cmd)?;
    let axes = axes(t, ask.frame);
    let mut moves = Moves::new();
    let given = knobs.iter().zip(values);
    let given = given.flat_map(|(k, v)| if let Knob::Dimensions(list) = k { list.as_slice() } else { &[] }.iter().map(move |d| (*d, *v)));
    for (d, value) in given {
        let dimension = d.of(&axes);
        if let Some(why) = fixed(t, &ask.bar, dimension) {
            return Err(bad(cmd, format!("{}: {why}", d.name())));
        }
        let now = seen.measure(dimension);
        let to = reading::placed_at(&hinges, dimension, now, value).ok_or_else(|| bad(cmd, format!("{} can't be set to {value}", d.name())))?;
        let from = reading::placed_at(&hinges, dimension, now, now).unwrap_or(to);
        let (i, a) = side_of(&ask.bar, dimension);
        let Some(j) = ask.bar.joints.get(i).and_then(|id| joint(t, *id)) else { continue };
        let on = if a { j.a.occurrence } else { j.b.occurrence };
        let part = if on == 0 { solidcraft_doc::IDENTITY } else { joints::occurrence_world(&t.doc, on) };
        let back = mat_inverse(&part).ok_or_else(|| bad(cmd, "a part's placement is not invertible"))?;
        moves.push((j.id, a, apply_vector(&back, to - from)));
    }
    if moves.is_empty() {
        return Ok((seen, moves));
    }
    move_sides(t, &moves);
    Ok((ask.seen(t, Some(side), cmd)?, moves))
}

fn move_sides(s: &mut Session, moves: &Moves) {
    let doc = s.doc_mut();
    for (id, a, by) in moves {
        if let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == *id)
            && let Some(p) = movable(if *a { &mut j.a } else { &mut j.b })
        {
            *p += *by;
        }
    }
}

/// The joints put where the linkage has them at `input` and solved, the driving one held. What
/// goes wrong with one of them.
fn stand(s: &mut Session, bar: &Bar, linkage: &FourBar, input: f64) -> std::result::Result<(), String> {
    let values = linkage.values(input);
    let doc = s.doc_mut();
    for (id, value) in bar.joints.into_iter().zip(values) {
        if let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == id)
            && j.exprs.values.first().is_none_or(Option::is_none)
            && let Some(q) = j.values.first_mut()
        {
            *q = value;
        }
    }
    let sol = resolve_holding(s, &joints::Held::from_iter([((bar.joints[0], 0), input)]));
    holds(&sol, bar)
}

fn holds(sol: &joints::Solution, bar: &Bar) -> std::result::Result<(), String> {
    let of = |id: &u64| bar.joints.contains(id);
    let wrong = sol.errors.iter().chain(&sol.conflicts).find(|(id, ..)| of(id));
    wrong.map_or(Ok(()), |(_, name, why)| Err(format!("'{name}': {why}")))
}

/// Whether the crank's value is worked out from an expression, which then stays what gives it.
fn told(s: &Session, id: u64) -> bool {
    joint(s, id).is_some_and(|j| j.exprs.values.first().is_some_and(Option::is_some))
}

// ----------------------------------------------------------------------------------- setting them

pub(super) fn set_linkage(s: &mut Session, p: &Value) -> Result<Value> {
    let given: SetLinkageParams = crate::schema::check::read(SET, p)?;
    if given.set.is_empty() || given.set.len() > MAX_DIMENSIONS {
        return Err(bad(SET, format!("`set` must have 1 to {MAX_DIMENSIONS} values")));
    }
    let ask = Ask::new(s, &given.joint, None, given.frame.as_ref(), SET)?;
    let before = ask.seen(s, None, SET)?;
    let mut knobs = Vec::new();
    for v in &given.set {
        knobs.push(knob(s, &ask, &before, v.parameter.as_deref(), v.dimensions.as_deref(), SET)?);
    }
    apart(&knobs, SET)?;
    let values: Vec<f64> = given.set.iter().map(|v| v.value).collect();
    check_values(&knobs, &values, SET)?;
    // Worked out on a copy: where the sides go, and whether the loop closes with them.
    let mut t = s.scratch();
    with_parameters(&mut t, &knobs, &values, SET)?;
    let (after, moves) = with_dimensions(&mut t, &ask, &knobs, &values, before.linkage.side, SET)?;
    let input = if told(s, ask.driver()) { after.input } else { before.input };
    let pose = after.linkage.pose(input);
    if pose.open_by > 0.0 {
        return Err(bad(
            SET,
            format!(
                "with these values the linkage does not close where '{}' stands, at {:.4}°: drive it to where the motion starts first",
                name_of(s, ask.driver()),
                input.to_degrees()
            ),
        ));
    }
    drop(t);
    unless_stopped(s, SET)?;
    move_sides(s, &moves);
    with_parameters(s, &knobs, &values, SET)?;
    stand(s, &ask.bar, &after.linkage, input).map_err(|why| bad(SET, format!("the joints do not hold with these values: {why}")))?;
    let now = ask.seen(s, None, SET)?;
    let (vals, _) = s.doc.param_values();
    let parameters =
        changes(&knobs, &values).into_iter().filter_map(|(n, _)| vals.get(&n).map(|v| (n, expr::round_reported(expr::reported_value(*v))))).collect();
    let moved: BTreeSet<u64> = moves.iter().map(|(id, ..)| *id).collect();
    let reply = LinkageSetReply {
        parameters,
        joints: moved.into_iter().map(|id| name_of(s, id)).collect(),
        lengths: lengths(&now.linkage),
        notes: if moves.is_empty() { Vec::new() } else { vec![SHAPES.to_owned()] },
    };
    serde_json::to_value(reply).map_err(|e| bad(SET, e.to_string()))
}

const SHAPES: &str = "`dimensions` move joint points on the parts; the parts keep their shape";
const INTERFERENCE: &str = "interference between the parts is not checked: run motion.interference after setting a result";
const CONTACT: &str = "contact sets were left out";

fn check_values(knobs: &[Knob], values: &[f64], cmd: &str) -> Result<()> {
    for (k, v) in knobs.iter().zip(values) {
        if !v.is_finite() || v.abs() > 1e6 {
            return Err(bad(cmd, "values must be numbers within ±1e6"));
        }
        if let Knob::Dimensions(list) = k
            && *v <= 0.0
            && let Some(d) = list.iter().find(|d| d.is_length())
        {
            return Err(bad(cmd, format!("{} must be above 0", d.name())));
        }
    }
    Ok(())
}

fn lengths(l: &FourBar) -> LinkLengths {
    let [ground, crank, coupler, rocker] = [l.ground(), l.crank, l.coupler, l.rocker].map(expr::round_reported);
    LinkLengths { ground, crank, coupler, rocker }
}

// ----------------------------------------------------------------------------------- finding them

pub(super) fn fit_linkage(s: &mut Session, p: &Value) -> Result<Value> {
    serde_json::to_value(fit(s, p)?.0).map_err(|e| bad(FIT, e.to_string()))
}

/// The linkage at one value of its driving joint, to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnPose {
    /// The crank's pivot, the crank pin, the rocker pin and the rocker's pivot, in the world.
    pub pins: [Vec3; 4],
    /// The marker.
    pub marker: Vec3,
    /// The transmission angle, degrees.
    pub transmission: f64,
    /// Whether the loop closes there.
    pub closes: bool,
}

/// What a fit found, to draw at any pose.
#[derive(Clone, Debug)]
pub struct DrawnFit {
    axes: Axes,
    frame: Mat,
    now: Seen,
    found: Vec<Seen>,
}

impl DrawnFit {
    /// Whether the linkage moves in the XY plane of the frame the targets are given in.
    #[must_use]
    pub fn is_flat(&self) -> bool {
        self.now.holds(self.axes.x) && self.now.holds(self.axes.y)
    }

    /// Where a target at `p` in the frame is in the world: where two numbers give it, in the
    /// marker's plane.
    #[must_use]
    pub fn target(&self, p: Vec3) -> Vec3 {
        let p = apply_point(&self.frame, p);
        if self.is_flat() { self.beside(p) } else { p }
    }

    /// Where world point `p`, moved into the marker's plane, is in the frame.
    #[must_use]
    pub fn in_frame(&self, p: Vec3) -> Option<Vec3> {
        Some(apply_point(&mat_inverse(&self.frame)?, self.beside(p)))
    }

    fn beside(&self, p: Vec3) -> Vec3 {
        self.now.world(self.now.in_plane(p).0, self.now.linkage.marker_height)
    }

    /// Result `k` with the driving joint at `angle` degrees; without `k`, the linkage as it is.
    #[must_use]
    pub fn pose(&self, k: Option<usize>, angle: f64) -> Option<DrawnPose> {
        let seen = match k {
            None => &self.now,
            Some(k) => self.found.get(k)?,
        };
        let input = angle.to_radians();
        let pose = seen.linkage.pose(input);
        let (pins, marker) = seen.drawn(&seen.linkage, input);
        Some(DrawnPose { pins, marker, transmission: pose.transmission.to_degrees(), closes: pose.open_by <= 0.0 })
    }
}

/// `motion.fit_linkage` with `p`, and what draws it.
pub fn fit(s: &Session, p: &Value) -> Result<(LinkageFit, DrawnFit)> {
    now(fit_in_steps(s, p))
}

/// [`fit`] on `s`, a few steps at a time where there is no thread to search on. A step is one
/// linkage of the search, with the parts rebuilt where a parameter needs that, or one pose driven.
#[must_use]
pub fn fit_steps(s: Session, p: Value) -> Steps<Result<(LinkageFit, DrawnFit)>> {
    Steps::new(async move { fit_in_steps(&s, &p).await })
}

async fn fit_in_steps(s: &Session, p: &Value) -> Result<(LinkageFit, DrawnFit)> {
    let given: FitLinkageParams = crate::schema::check::read(FIT, p)?;
    let marker = {
        let (path, local) = traced_point(s, p, FIT)?;
        // Read as a trace's point is: a snap that is null is none.
        let mut p = p.clone();
        if given.point_ref.is_none()
            && let Some(o) = p.as_object_mut()
        {
            o.remove("point_ref");
        }
        Marker { origin: associative::marked(s, &p, &path, local, FIT)?, path }
    };
    // Shown moves aside, the design as it is.
    let mut base = s.scratch();
    base.clear_pending_moves();
    base.doc_mut().assembly.contact_enabled = false;
    let s = &base;
    let ask = Ask::new(s, &given.joint, Some(marker), given.frame.as_ref(), FIT)?;
    let seen = ask.seen(s, None, FIT)?;
    let linkage = describe(s, &ask, &seen);
    let mut out = LinkageFit { linkage, targets: Vec::new(), candidates: Vec::new(), search: None, notes: Vec::new() };
    let mut drawn = DrawnFit { axes: axes(s, ask.frame), frame: placed(s, ask.frame), now: seen.clone(), found: Vec::new() };
    // Asked without targets, whatever else is given: the linkage as it is.
    if p.get("targets").is_none() || (given.targets.is_empty() && given.vary.is_empty()) {
        return Ok((out, drawn));
    }
    let mut knobs = Vec::new();
    for v in &given.vary {
        knobs.push(knob(s, &ask, &seen, v.parameter.as_deref(), v.dimensions.as_deref(), FIT)?);
    }
    apart(&knobs, FIT)?;
    let plan = Plan::new(s, &ask, &seen, &given, &knobs)?;
    out.targets = plan.world.iter().map(|p| [p.x, p.y, p.z]).collect();
    let began = Instant::now();
    let [searched_by, replayed_by] = shares(plan.budget).map(|share| began.checked_add(share));
    let mut found = plan.search(s, &ask, &seen, &knobs, searched_by).await?;
    for c in found.candidates {
        unless_stopped(s, FIT)?;
        // Out of time, one result is better than none; it says that nothing drove it.
        if !out.candidates.is_empty() && late(replayed_by) {
            found.search.complete = false;
            break;
        }
        rest().await;
        if let Some((told, bar)) = plan.result(s, &ask, &seen, &knobs, c, replayed_by).await? {
            out.candidates.push(told);
            drawn.found.push(bar);
        }
    }
    let mut order: Vec<usize> = (0..out.candidates.len()).collect();
    order.sort_by(|a, b| {
        let of = |k: &usize| out.candidates.get(*k).map(|c| (c.verdict, c.worst_error));
        match (of(a), of(b)) {
            (Some((va, ea)), Some((vb, eb))) => va.cmp(&vb).then(ea.total_cmp(&eb)),
            _ => std::cmp::Ordering::Equal,
        }
    });
    out.candidates = order.iter().filter_map(|k| out.candidates.get(*k).cloned()).collect();
    drawn.found = order.iter().filter_map(|k| drawn.found.get(*k).cloned()).collect();
    out.search = Some(found.search);
    out.notes.push(INTERFERENCE.to_owned());
    if knobs.iter().any(|k| matches!(k, Knob::Dimensions(_))) {
        out.notes.push(SHAPES.to_owned());
    }
    if !s.doc.assembly.contact_sets.is_empty() {
        out.notes.push(CONTACT.to_owned());
    }
    Ok((out, drawn))
}

fn describe(s: &Session, ask: &Ask, seen: &Seen) -> LinkageNow {
    let axes = axes(s, ask.frame);
    let dimensions = LinkageDimension::ALL.into_iter().filter(|d| match d.of(&axes) {
        Dimension::CrankPivot(way) | Dimension::RockerPivot(way) => seen.holds(way),
        _ => true,
    });
    LinkageNow {
        joints: ask.bar.joints.map(|id| name_of(s, id)),
        lengths: lengths(&seen.linkage),
        dimensions: dimensions
            .map(|d| LinkageDimensionNow {
                dimension: d,
                value: expr::round_reported(seen.measure(d.of(&axes))) + 0.0,
                fixed: fixed(s, &ask.bar, d.of(&axes)),
            })
            .collect(),
        frames: s
            .doc
            .occurrences
            .iter()
            .filter(|o| ask.bar.ground.contains(&o.id))
            .map(|o| LinkageFrame { occurrence: o.id, name: o.name.clone() })
            .collect(),
        angle: expr::round_reported(seen.input.to_degrees()),
        transmission: seen.linkage.pose(seen.input).transmission.to_degrees(),
    }
}

/// What a search answered, before its results are checked on the design.
struct Searched {
    candidates: Vec<Candidate>,
    search: LinkageSearch,
}

struct Plan {
    targets: Vec<Target>,
    /// The targets in the world.
    world: Vec<Vec3>,
    ranges: Vec<[f64; 2]>,
    now: Vec<f64>,
    start: f64,
    end: f64,
    tolerance: f64,
    transmission: f64,
    starts: usize,
    answers: usize,
    budget: Duration,
}

impl Plan {
    fn new(s: &Session, ask: &Ask, seen: &Seen, p: &FitLinkageParams, knobs: &[Knob]) -> Result<Plan> {
        let within = |v: f64, lo: f64, hi: f64, name: &str| {
            if v >= lo && v <= hi { Ok(v) } else { Err(bad(FIT, format!("`{name}` must be from {lo} to {hi}"))) }
        };
        if p.targets.is_empty() || p.targets.len() > MAX_TARGETS {
            return Err(bad(FIT, format!("give 1 to {MAX_TARGETS} target points")));
        }
        if knobs.is_empty() || knobs.len() > MAX_DIMENSIONS {
            return Err(bad(FIT, format!("`vary` must have 1 to {MAX_DIMENSIONS} parameters or dimensions")));
        }
        let turn = |v: f64, name: &str| within(v, -3600.0, 3600.0, name).map(f64::to_radians);
        let start = p.from.map_or(Ok(seen.input), |v| turn(v, "from"))?;
        let mut given = Vec::new();
        for t in &p.targets {
            given.push(t.angle.map(|v| turn(v, "angle")).transpose()?);
        }
        let end = match (given.last().copied().flatten(), p.to) {
            (_, Some(to)) => turn(to, "to")?,
            (Some(last), None) => last,
            (None, None) => return Err(bad(FIT, "the last target has no `angle`: give `to`, how far to drive the joint")),
        };
        let mut ranges = Vec::new();
        for (v, k) in p.vary.iter().zip(knobs) {
            check_range(v, k)?;
            ranges.push([v.min, v.max]);
        }
        let (targets, world) = places(s, ask, seen, knobs, &p.targets, &given)?;
        // The start is a pose of the linkage as it is.
        let trouble = seen.linkage.check(seen.input, start, 0.0).ok_or_else(|| bad(FIT, "`from` is too far from where the joint is"))?;
        if let Some(t) = trouble.stretches.iter().find(|t| matches!(t.trouble, Trouble::Open | Trouble::DeadPoint)) {
            return Err(bad(FIT, format!("the linkage does not get to `from` as it is: it stops at {:.4}°", t.from.to_degrees())));
        }
        let now = values_now(s, knobs, seen, &axes(s, ask.frame)).into_iter().zip(&ranges).map(|(v, [lo, hi])| v.max(*lo).min(*hi)).collect();
        let budget = within(p.budget_s.unwrap_or(20.0), 0.01, 3600.0, "budget_s")?;
        let plan = Plan {
            targets,
            world,
            ranges,
            now,
            start,
            end,
            tolerance: within(p.tolerance.unwrap_or(0.01), 1e-6, 1e3, "tolerance")?,
            transmission: within(p.min_transmission.unwrap_or(0.0), 0.0, 90.0, "min_transmission")?.to_radians(),
            starts: p.starts.unwrap_or(24).clamp(1, 500) as usize,
            answers: p.candidates.unwrap_or(5).clamp(1, 10) as usize,
            budget: Duration::try_from_secs_f64(budget).unwrap_or(Duration::from_secs(20)),
        };
        if !plan.task().is_in_reach() {
            return Err(bad(FIT, format!("`from` and the angles of the targets must be at most {MAX_TURNS} turns apart, each from the next")));
        }
        Ok(plan)
    }

    fn task(&self) -> Task<'_> {
        Task {
            start: self.start,
            end: self.end,
            targets: &self.targets,
            tolerance: self.tolerance,
            transmission: self.transmission,
            ranges: &self.ranges,
            now: &self.now,
            starts: self.starts,
            answers: self.answers,
        }
    }

    async fn search(&self, s: &Session, ask: &Ask, seen: &Seen, knobs: &[Knob], deadline: Option<Instant>) -> Result<Searched> {
        let axes = axes(s, ask.frame);
        let side = seen.linkage.side;
        // The parameters among the knobs: the others are set on the linkage they make.
        let is_parameter: Vec<bool> = knobs.iter().map(|k| matches!(k, Knob::Parameter { .. })).collect();
        let only = |values: &[f64]| -> Vec<f64> { values.iter().zip(&is_parameter).filter(|(_, p)| **p).map(|(v, _)| *v).collect() };
        let ranges: Vec<[f64; 2]> = self.ranges.iter().zip(&is_parameter).filter(|(_, p)| **p).map(|(r, _)| *r).collect();
        let mut rebuilt = 0;
        let mut build = |values: &[f64]| -> Option<FourBar> {
            if stopped(s) || late(deadline) {
                return None;
            }
            rebuilt += 1;
            let mut given = values.iter();
            let all: Vec<f64> = is_parameter.iter().map(|p| if *p { given.next().copied().unwrap_or(f64::NAN) } else { f64::NAN }).collect();
            let mut t = s.scratch();
            with_parameters(&mut t, knobs, &all, FIT).ok()?;
            ask.seen(&t, Some(side), FIT).ok().map(|seen| seen.linkage)
        };
        let straight = if ranges.is_empty() { None } else { Straight::in_steps(&ranges, &mut build).await };
        unless_stopped(s, FIT)?;
        let mut shape = |values: &[f64]| -> Option<FourBar> {
            let own = only(values);
            let mut bar = match &straight {
                _ if own.is_empty() => seen.linkage.clone(),
                Some(straight) => straight.at(&own)?,
                None => build(&own)?,
            };
            for (k, v) in knobs.iter().zip(values) {
                if let Knob::Dimensions(list) = k {
                    for d in list {
                        bar = seen.with(&bar, d.of(&axes), *v);
                    }
                }
            }
            bar.is_sound().then_some(bar)
        };
        let found = search::fit_in_steps(&self.task(), &mut shape, &mut |_| !stopped(s) && !late(deadline))
            .await
            .ok_or_else(|| bad(FIT, "the ranges or targets are not usable"))?;
        unless_stopped(s, FIT)?;
        let search = LinkageSearch {
            complete: found.complete,
            starts_done: found.starts_done,
            starts: self.starts,
            tried: found.tried,
            rebuilt,
            not_built: found.no_linkage,
        };
        Ok(Searched { candidates: found.candidates, search })
    }

    /// Candidate `c` with its values rounded where that changes nothing, built on a copy of the
    /// design and driven through its motion. `None` when the design can't be built with it.
    async fn result(
        &self,
        s: &Session,
        ask: &Ask,
        seen: &Seen,
        knobs: &[Knob],
        c: Candidate,
        by: Option<Instant>,
    ) -> Result<Option<(LinkageCandidate, Seen)>> {
        let side = seen.linkage.side;
        let build = |values: &[f64]| -> Option<(Session, Seen)> {
            let mut t = s.scratch();
            with_parameters(&mut t, knobs, values, FIT).ok()?;
            let (seen, _) = with_dimensions(&mut t, ask, knobs, values, side, FIT).ok()?;
            Some((t, seen))
        };
        let task = self.task();
        let mut chosen = None;
        for places in [4, 6, 9] {
            let to = |v: f64, r: &[f64; 2]| round(v, places).max(r[0]).min(r[1]);
            let values: Vec<f64> = c.values.iter().zip(&self.ranges).map(|(v, r)| to(*v, r)).collect();
            let Some((t, bar)) = build(&values) else { continue };
            let judged = search::judged(values, bar.linkage.clone(), &task);
            let same = judged.verdict == c.verdict && judged.worst <= c.worst + 1e-3 * self.tolerance.max(c.worst);
            chosen = Some((t, bar, judged));
            if same {
                break;
            }
        }
        let Some((mut t, bar, c)) = chosen else { return Ok(None) };
        let mut told = self.told(s, ask, &bar, knobs, &c);
        let (replay, wrong) = self.replay(&mut t, ask, &bar, &c, by).await?;
        let clean = wrong.is_none() && replay.is_some();
        told.replay = replay;
        if let Some(wrong) = wrong {
            told.problems.push(wrong);
        }
        if !clean && told.verdict == LinkageVerdict::Fits {
            told.verdict = LinkageVerdict::NotVerified;
        }
        Ok(Some((told, bar)))
    }

    /// `c` in the reply's words and units.
    fn told(&self, s: &Session, ask: &Ask, bar: &Seen, knobs: &[Knob], c: &Candidate) -> LinkageCandidate {
        let deg = |v: f64| expr::round_reported(v.to_degrees());
        let named = |pin: Pin| PINS.into_iter().zip(ask.bar.joints).find(|(p, _)| *p == pin).map(|(_, id)| name_of(s, id));
        let at = |p: [f64; 2]| {
            let w = bar.world(p, bar.linkage.marker_height);
            [w.x, w.y, w.z]
        };
        let mut problems = Vec::new();
        let mut from = self.start;
        let mut path = Vec::new();
        let mut follows = true;
        let mut least: Option<(f64, f64)> = None;
        for (k, (leg, hit)) in c.legs.iter().zip(&c.hits).enumerate() {
            let target = k + 1;
            for st in &leg.stretches {
                let (kind, joint) = match st.trouble {
                    Trouble::Open => (LinkageProblemKind::Open, None),
                    Trouble::DeadPoint => (LinkageProblemKind::DeadPoint, None),
                    Trouble::Transmission => (LinkageProblemKind::Transmission, None),
                    Trouble::Limit(pin) => (LinkageProblemKind::Limit, named(pin)),
                };
                problems.push(LinkageProblem { kind, target, from: deg(st.from), to: deg(st.to), joint });
            }
            let reached = if follows { leg.follows_to } else { from };
            if follows {
                let span = reached - from;
                let n = ((span.abs() / PATH_STEP).ceil() as usize).clamp(1, MAX_PATH);
                path.extend((usize::from(k > 0)..=n).map(|i| at(bar.linkage.pose(from + span * i as f64 / n as f64).marker)));
            }
            if (reached - hit.input).abs() > 1e-9 {
                follows = false;
                problems.push(LinkageProblem { kind: LinkageProblemKind::NotReached, target, from: deg(reached), to: deg(hit.input), joint: None });
            }
            if let Some((angle, input)) = leg.least_transmission
                && least.is_none_or(|(l, _)| angle < l)
            {
                least = Some((angle, input));
            }
            from = hit.input;
        }
        path.truncate(MAX_PATH * 2);
        let worst = c.hits.iter().enumerate().max_by(|(_, a), (_, b)| a.error.total_cmp(&b.error)).map_or(1, |(k, _)| k + 1);
        LinkageCandidate {
            verdict: match c.verdict {
                Verdict::Fits => LinkageVerdict::Fits,
                Verdict::Misses => LinkageVerdict::Misses,
                Verdict::Breaks => LinkageVerdict::Breaks,
                Verdict::Jumps => LinkageVerdict::Jumps,
                Verdict::Fails => LinkageVerdict::Fails,
            },
            set: knobs
                .iter()
                .zip(&c.values)
                .map(|(k, v)| match k {
                    Knob::Parameter { name, .. } => LinkageSet { parameter: Some(name.clone()), dimensions: None, value: *v },
                    Knob::Dimensions(list) => LinkageSet { parameter: None, dimensions: Some(list.clone()), value: *v },
                })
                .collect(),
            lengths: lengths(&bar.linkage),
            hits: c
                .hits
                .iter()
                .map(|h| LinkageHit {
                    angle: deg(h.input),
                    at: at(h.at),
                    error: h.error,
                    error_other_way: Some(h.other_side).filter(|o| *o < h.error),
                })
                .collect(),
            worst_error: c.worst,
            worst_target: worst,
            least_transmission: least.map(|(angle, input)| [angle.to_degrees(), deg(input)]),
            problems,
            replay: None,
            path,
        }
    }

    /// Drives `t`, the design with a candidate's values, from the start through its targets, as far
    /// as nothing is wrong, and compares the marker with where the lengths put it.
    async fn replay(
        &self,
        t: &mut Session,
        ask: &Ask,
        bar: &Seen,
        c: &Candidate,
        by: Option<Instant>,
    ) -> Result<(Option<LinkageReplay>, Option<LinkageProblem>)> {
        let Some(marker) = &ask.marker else { return Ok((None, None)) };
        let id = ask.driver();
        if let Some(e) = t.doc_mut().assembly.joints.iter_mut().find(|j| j.id == id).and_then(|j| j.exprs.values.first_mut()) {
            *e = None;
        }
        let problem = |target: usize, from: f64, to: f64| {
            let [from, to] = [from, to].map(|v| expr::round_reported(v.to_degrees()));
            Some(LinkageProblem { kind: LinkageProblemKind::Replay, target, from, to, joint: None })
        };
        let near = (0.5 * self.tolerance).clamp(1e-4, 0.01);
        let mut out = LinkageReplay { poses: 0, largest_difference: 0.0 };
        let compare = |t: &Session, out: &mut LinkageReplay, q: f64| -> Result<bool> {
            let (_, want) = bar.drawn(&bar.linkage, q);
            let off = marker_at(t, marker, FIT)?.dist(want);
            out.poses += 1;
            out.largest_difference = out.largest_difference.max(off);
            Ok(off <= near)
        };
        let mut from = self.start;
        // Where the first leg already begins with something wrong there is nothing to drive.
        let clear = |leg: &cad_geom::four_bar::Motion| leg.stretches.iter().find(|s| s.trouble != Trouble::Transmission).map(|s| s.from);
        if c.legs.first().and_then(clear).is_some_and(|q| (q - from).abs() < 1e-9) {
            return Ok((None, None));
        }
        if stand(t, &ask.bar, &bar.linkage, from).is_err() || !compare(t, &mut out, from)? {
            return Ok((Some(out), problem(1, from, from)));
        }
        for (k, (leg, hit)) in c.legs.iter().zip(&c.hits).enumerate() {
            let wrong = clear(leg);
            let to = wrong.unwrap_or(hit.input);
            let n = ((to - from).abs() / STEP).ceil() as usize;
            for i in 1..=n {
                unless_stopped(t, FIT)?;
                rest().await;
                if late(by) {
                    return Ok((None, None));
                }
                // Up to what is wrong, not into it.
                if wrong.is_some() && i == n {
                    break;
                }
                let (last, q) = (from + (to - from) * (i - 1) as f64 / n as f64, from + (to - from) * i as f64 / n as f64);
                let Some(mut values) = joint(t, id).map(|j| j.values.clone()) else { return Ok((None, None)) };
                if let Some(v) = values.first_mut() {
                    *v = q;
                }
                let (_, sol) = drive_with_contact(t, &[(id, values)], &BTreeSet::from([(id, 0)]))?;
                if holds(&sol, &ask.bar).is_err() || !compare(t, &mut out, q)? {
                    return Ok((Some(out), problem(k + 1, last, q)));
                }
            }
            if wrong.is_some() {
                break;
            }
            from = to;
        }
        Ok((Some(out), None))
    }
}

/// Of `budget`, how long the search may take, and with it the driving of what it found: that is
/// left a quarter of the time.
pub(crate) fn shares(budget: Duration) -> [Duration; 2] {
    [budget.mul_f64(0.75), budget]
}

fn late(by: Option<Instant>) -> bool {
    by.is_some_and(|d| Instant::now() >= d)
}

/// `v` to `places` decimals.
fn round(v: f64, places: i32) -> f64 {
    let k = cad_geom::det::powi(10.0, places);
    let r = (v * k).round() / k;
    if r.is_finite() { r } else { v }
}

fn check_range(v: &LinkageVary, k: &Knob) -> Result<()> {
    let name = match k {
        Knob::Parameter { name, .. } => name.clone(),
        Knob::Dimensions(list) => list.first().map(|d| d.name()).unwrap_or_default(),
    };
    if v.min > v.max || !v.min.is_finite() || !v.max.is_finite() {
        return Err(bad(FIT, format!("{name}: `min` must be a number no larger than `max`")));
    }
    check_values(std::slice::from_ref(k), &[v.min], FIT)?;
    check_values(std::slice::from_ref(k), &[v.max], FIT)
}

/// The targets in the plane of motion and in the world.
fn places(
    s: &Session,
    ask: &Ask,
    seen: &Seen,
    knobs: &[Knob],
    targets: &[LinkageTarget],
    angles: &[Option<f64>],
) -> Result<(Vec<Target>, Vec<Vec3>)> {
    // Only what the parts are built with can move the marker along the axes.
    let stays = knobs.iter().all(|k| matches!(k, Knob::Dimensions(_)));
    let (axes, frame) = (axes(s, ask.frame), placed(s, ask.frame));
    let (mut out, mut world) = (Vec::new(), Vec::new());
    for (k, (t, input)) in targets.iter().zip(angles).enumerate() {
        if t.point.iter().any(|v| !v.is_finite() || v.abs() >= 1e7) {
            return Err(bad(FIT, format!("target {} must be numbers within ±1e7", k + 1)));
        }
        let own = seen.linkage.marker_height;
        let (flat, height) = match t.point.as_slice() {
            [x, y] => {
                if seen.holds(axes.z) || !seen.holds(axes.x) || !seen.holds(axes.y) {
                    return Err(bad(FIT, "the linkage does not move in the frame's XY plane: give each target as [x, y, z]"));
                }
                (seen.in_plane(apply_point(&frame, Vec3::new(*x, *y, 0.0))).0, None)
            }
            [x, y, z] => {
                let (flat, off) = seen.in_plane(apply_point(&frame, Vec3::new(*x, *y, *z)));
                if stays && off.abs() > 1e-4 {
                    return Err(bad(
                        FIT,
                        format!("target {} is {:.4} mm off the plane the point moves in: no dimension brings the point there", k + 1, off.abs()),
                    ));
                }
                (flat, Some(own + off))
            }
            _ => return Err(bad(FIT, format!("target {} must be [x, y] or [x, y, z]", k + 1))),
        };
        out.push(Target { point: flat, height, input: *input });
        world.push(seen.world(flat, height.unwrap_or(own)));
    }
    Ok((out, world))
}
