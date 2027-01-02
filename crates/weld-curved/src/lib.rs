//! A fillet bead along one root edge, sewn from faces
//! the kernel holds exactly. Each leg's face is its part's own plane or cylinder (on a ball, a cone or
//! a ring: rows ruled between curves on it, at most [`slack`] under it) up to a toe
//! curve fitted through the sections; the bead's face is ruled between the toe curves (in strips
//! for a concave or convex face); the ends are flat. A leg that crosses onto the next face of its
//! part is split there, a bead under another tube stops at that tube's outer skin, and a stretch
//! of the root that can carry no bead is left out and named. Nothing is made of flat triangles:
//! what cannot be built this way is refused with the reason.
//!
//! One root is tens of faces. The steps: [`section`] reads a section of the bead (no kernel
//! call but the root's own point and direction, and the rims of the faces the legs reach);
//! sections with the same faces under their legs make a segment; [`fit`] turns each of a
//! segment's curves into one edge; [`shell`] lays the faces out for the kernel's sewing.

mod corner;
mod fit;
mod room;
mod section;
mod shell;
mod stock;
mod surf;

use cad_geom::Aabb3;
use cad_geom::about_line::{lean, normal_towards, off_line};
use cad_geom::det::DetMath;
use cad_geom::vector::clamped_acos;
use std::cell::{Cell, RefCell};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, BoolOp, EdgeSpec, FaceSpec, PointClass};

pub use corner::corner;
use fit::{MOST_PIECES, fair, leg_edge, off_surface};
pub use room::slack;
pub use section::EndShape;
use section::{Flaw, Leg, Section, Sig, THIN, Tracer, rows_on};
use stock::Part;
use surf::Surf;

/// Sections read along a root at first, one to this many millimetres.
const COARSE: f64 = 0.5;
/// How far along the root (mm) a section is read either side of one to take its curves' rates.
const RATE_STEP: f64 = 1e-3;
/// A stretch of bead shorter than this along its root (mm) is not built: the weld tolerance.
const SHORT: f64 = THIN;
/// Two changes of the faces under the legs nearer than this along the root (mm) are not followed:
/// the sections that give a segment's curves their directions are read up to two rate steps in
/// from each end.
const MICRO: f64 = 5.0 * RATE_STEP;
/// The most changes of the faces under the legs followed between two sections read along a root.
const MOST_CHANGES: usize = 16;
/// The strips a flat face is first read in where it has to stand proud of a part somewhere; it is
/// built in no more than its turn needs.
const PROUD_STRIPS: usize = 16;
/// Points of one leg nearer than this (mm) are one point (the sewing joins ends a micrometre apart).
const COLLAPSE: f64 = 2e-6;
/// How near (mm) the sections either side of a change of faces must agree.
const SNAP: f64 = 1e-5;
/// A segment's root turns no further than this (radians): a face on a cylinder stays well under
/// half a turn, and a closed root is never one edge.
const MOST_TURN: f64 = 1.6;
/// Joins between the strips of a curved bead face turn less than this (radians, 5 degrees): the
/// display hides joins under 6.
const JOIN: f64 = 0.087_27;
/// The least pieces a shaped end's curves are in: its quarter ellipse turns most of a right angle.
const SHAPED_PIECES: usize = 8;
/// How deep (mm) a point lies under another part's skin for the bead to be cut there.
const UNDER: f64 = 0.01;
/// How much (mm) is added round the points read along a part's edges for where the part is.
const HULL_MARGIN: f64 = 0.5;
/// Two faces of a part whose normals are within this cosine (3 degrees) at their shared edge
/// are one smooth skin.
const SMOOTH: f64 = 0.998_63;
/// A point read along a part's edges that stands no further than this (mm) off one of the part's
/// faces lies under that face.
const ON_BOUND: f64 = 1e-4;
/// The most notes one bead takes from its curves.
const MOST_NOTES: usize = 6;
/// How far a curve on a ball, a cone or a ring may leave it, as a share of the [`slack`] of the rows
/// ruled between such curves.
const ROW_CURVE: f64 = 0.1;
/// A bead that runs on past an end of its root into another part does so for this many times
/// its larger leg: as far as its section reaches twice over, which takes it wholly into a part
/// whose skin stands 27 degrees or more off the root.
const RUN_ON: f64 = 2.0;

/// The strips the root of a penetration is laid in from toe to toe, on any bead whose section is not one arc. It
/// lies inside the parts, where joins of 15 to 20 degrees do not show; each strip costs as much to sew as one of the face.
/// shortcut: strips, up to 0.05 mm inside the arc of a 3 with s 5 and 0.11 of a 5 with s 10 (8 strips: 0.11 and 0.24);
/// upgrade to one face when the sewing takes a patch.
pub const ROOT_STRIPS: usize = 12;

/// The joint one bead is laid in.
pub struct Joint<'a> {
    /// The part whose face rises off the other along the root.
    pub wall: &'a Body,
    /// That face.
    pub wall_face: usize,
    /// The root: an edge of `wall` round `wall_face`.
    pub edge: usize,
    /// The part the root lies on.
    pub seat: &'a Body,
    /// Its face under the root.
    pub seat_face: usize,
    /// The other parts at the joint: one the bead runs into or under cuts it off at its outer
    /// skin, and nothing is kept in its hollow.
    pub others: &'a [&'a Cover],
}

/// Another part at a joint, as what cuts a bead off: its outer skin over its real extent, that
/// is the part with its hollow closed. The closing is made the first time a bead comes near, and
/// kept: make one `Cover` to a part and use it for every root. Roots built at once on several
/// threads share it: what it keeps is made once, by whichever thread asks first.
pub struct Cover {
    /// (A body's copy is the same body: what the kernel keeps of it is shared.)
    pub body: Body,
    room: OnceLock<Option<[[f64; 2]; 3]>>,
    place: OnceLock<Place>,
    skin: OnceLock<Result<Body, String>>,
    /// The closed part as read, and its faces' boxes.
    skin_place: OnceLock<Place>,
    skin_boxes: OnceLock<Option<Vec<Aabb3>>>,
}

/// What is read of a part once: where it is, the faces the whole of it lies under, and each
/// face's surface where it is a plane or a cylinder. (The faces themselves are not kept: a
/// [`Part`] reads them through cells that one thread owns.)
struct Place {
    hull: Option<Hull>,
    bounds: Vec<Surf>,
    surfs: Vec<Option<Surf>>,
}

/// `body` as read: each face's surface and the points along its edges, and from them where it is and
/// what it lies under.
fn read_place(body: &Body) -> Place {
    let faces = 0..body.face_count();
    let surfs: Vec<Option<Surf>> = faces.clone().map(|f| stock::surface(body, f)).collect();
    let points: Vec<Vec3> = faces.flat_map(|f| stock::rims(body, f)).flat_map(|rim| rim.points().to_vec()).collect();
    Place { hull: hull_of(&surfs, &points), bounds: bounds_of(&surfs, &points), surfs }
}

/// Where a part is, for telling without the kernel that a point is not in it (the kernel takes
/// a quarter of a millisecond a point to say so): the box of its edges and, about the axis of
/// its largest outside cylinder (a tube's own direction), how far its edges reach from the axis
/// and along it.
#[derive(Clone, Copy)]
struct Hull {
    lo: Vec3,
    hi: Vec3,
    round: Option<(Vec3, Vec3, f64, [f64; 2])>,
}

impl Hull {
    /// Whether `p` may lie in the part.
    fn holds(&self, p: Vec3) -> bool {
        let boxed = p.x > self.lo.x && p.x < self.hi.x && p.y > self.lo.y && p.y < self.hi.y && p.z > self.lo.z && p.z < self.hi.z;
        boxed
            && self.round.is_none_or(|(origin, along, radius, [from, to])| {
                let h = lean(p - origin, along);
                h > from && h < to && off_line(p, origin, along).len() < radius
            })
    }
}

impl Cover {
    pub fn new(body: &Body) -> Self {
        Cover {
            body: body.clone(),
            room: OnceLock::new(),
            place: OnceLock::new(),
            skin: OnceLock::new(),
            skin_place: OnceLock::new(),
            skin_boxes: OnceLock::new(),
        }
    }

    /// Reads the part and closes its hollow now rather than at the first bead that comes near
    /// it. `Err` says why the hollow could not be closed: a bead under the part is then cut at
    /// its wall only.
    pub fn prepare(&self) -> Result<(), String> {
        self.place();
        self.skin().as_ref().map(|_| ()).map_err(String::clone)
    }

    /// The part as read, the first time it is asked for: each face's surface and the points
    /// along the part's edges, and from them where the part is and what it lies under.
    fn place(&self) -> &Place {
        self.place.get_or_init(|| read_place(&self.body))
    }

    /// The part's faces that the whole part lies under ([`bounds_of`]).
    fn bounds(&self) -> &[Surf] {
        &self.place().bounds
    }

    /// Whether `p` lies in the part's exact box, with room for all that [`Hull::holds`] takes (the
    /// box of the part's edges and [`HULL_MARGIN`]). A part clear of a point is told so without
    /// reading its faces: each weld read every face of every part of the model (W108).
    fn boxed(&self, p: Vec3) -> bool {
        let room = self.room.get_or_init(|| {
            let b = self.body.exact_bounds().ok()?;
            let spare = 2.0 * HULL_MARGIN;
            Some([[b.min.x - spare, b.max.x + spare], [b.min.y - spare, b.max.y + spare], [b.min.z - spare, b.max.z + spare]])
        });
        room.is_none_or(|room| room.iter().zip([p.x, p.y, p.z]).all(|([lo, hi], x)| x >= *lo && x <= *hi))
    }

    /// Whether `p` may lie in the part deeper than [`UNDER`]: by where the part is, and under
    /// every face the whole part lies under.
    fn may_hold(&self, p: Vec3) -> bool {
        self.boxed(p) && self.hull().is_some_and(|hull| hull.holds(p)) && self.bounds().iter().all(|s| s.off(p) < -UNDER)
    }

    /// Whether `p` may lie in the part or on its skin, by formula: where the part is, and under
    /// every face the whole of it lies under.
    fn near(&self, p: Vec3) -> bool {
        self.boxed(p) && self.hull().is_some_and(|hull| hull.holds(p)) && self.bounds().iter().all(|s| s.off(p) <= ON_BOUND)
    }

    /// How deep (mm) `p` lies under the nearest of the faces the whole part lies under.
    fn depth(&self, p: Vec3) -> f64 {
        self.bounds().iter().map(|s| -s.off(p)).fold(f64::INFINITY, f64::min)
    }

    /// Whether `p` lies in the part or on its skin, its hollow counted as the part: the kernel
    /// is asked only for a point that may ([`Cover::near`]).
    pub fn holds(&self, p: Vec3) -> bool {
        if !self.near(p) {
            return false;
        }
        let body = self.skin().as_ref().unwrap_or(&self.body);
        body.classify_points(&[p]).is_ok_and(|classes| classes.first().is_some_and(|class| *class != PointClass::Outside))
    }

    /// Whether the part holds any of `points` ([`Cover::holds`]), in one call: the kernel makes the part's search
    /// structures again for each.
    fn holds_any(&self, points: &[Vec3]) -> bool {
        let near: Vec<Vec3> = points.iter().copied().filter(|p| self.near(*p)).collect();
        if near.is_empty() {
            return false;
        }
        let body = self.skin().as_ref().unwrap_or(&self.body);
        // (one place that cannot be told fails them all: then each by itself)
        body.classify_points(&near)
            .map_or_else(|_| near.iter().any(|p| self.holds(*p)), |classes| classes.iter().any(|class| *class != PointClass::Outside))
    }

    /// Where the part is ([`hull_of`]).
    fn hull(&self) -> Option<Hull> {
        self.place().hull
    }

    /// The part with its hollow closed, or why it could not be closed: closed once for every
    /// weld and joint of the model ([`SKINS`]).
    pub fn skin(&self) -> &Result<Body, String> {
        self.skin.get_or_init(|| {
            let kept = SKINS.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((_, skin)) = kept.iter().find(|(part, _)| part.same_shape(&self.body)) {
                // (as the closing marks it: a Delete Face is of the offset family)
                solidcraft_kernel::result_versions::mark_family(solidcraft_kernel::result_versions::Family::Offset);
                return skin.clone();
            }
            // (not held while the hollow is closed: other threads close other parts meanwhile)
            drop(kept);
            let skin = closed(&Part::new(&self.body), &self.place().surfs);
            let mut kept = SKINS.lock().unwrap_or_else(PoisonError::into_inner);
            if kept.len() >= SKINS_KEPT {
                drop(kept.remove(0));
            }
            kept.push((self.body.clone(), skin.clone()));
            skin
        })
    }

    /// Whether the part's hollow was to be closed for a bead near it and could not be: what of the
    /// bead lies in the hollow is then left there.
    pub fn left_open(&self) -> bool {
        matches!(self.skin.get(), Some(Err(_)))
    }
}

/// The parts' closed skins made so far, with the parts they were made from (held, so that no
/// part's record is dropped and its address taken by another). Every weld and every joint of a
/// model reads its own [`Cover`]s of the same parts, and each closed every tube's hollow again: a
/// kernel Delete Face, slowest where it fails (F8, Test_Frame reopened since the 19 Dec merge).
static SKINS: Mutex<Vec<(Body, Result<Body, String>)>> = Mutex::new(Vec::new());

/// How many closed skins [`SKINS`] keeps: the parts of a large frame.
const SKINS_KEPT: usize = 64;

/// The start of a bead's notice where a part's hollow could not be closed ([`Cover::left_open`]):
/// what of the bead lies in that hollow is left there.
pub const HOLLOW_LEFT: &str = "not cut away in the hollow";

/// The faces of a part that the whole part lies under, from its faces' surfaces and the points
/// read along its edges: a tube's flats and round skin, its square or mitred ends. A point that
/// is not under every one of them is out of the part, hollow or not, and the kernel need not be
/// asked (run 2 spent 3.8 of its 14.8 s flat asking the kernel about beads that touch no other
/// part).
// shortcut: told from 25 points an edge, so a face that a round edge bows over by less than
// its sag between two points (0.16 mm on a 19 mm radius) passes too; ask the kernel for the
// part's convex hull if a part ever has such a face.
fn bounds_of(surfs: &[Option<Surf>], points: &[Vec3]) -> Vec<Surf> {
    let outside = |s: &Surf| !matches!(s, Surf::Cylinder { out, .. } if *out < 0.0);
    surfs.iter().flatten().copied().filter(outside).filter(|s| points.iter().all(|p| s.off(*p) <= ON_BOUND)).collect()
}

/// Where a part is: from the points read along its edges, with [`HULL_MARGIN`] to spare (a
/// round edge bows out between its points).
fn hull_of(surfs: &[Option<Surf>], points: &[Vec3]) -> Option<Hull> {
    let first = *points.first()?;
    let (lo, hi) = points.iter().fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    let spare = Vec3::new(HULL_MARGIN, HULL_MARGIN, HULL_MARGIN);
    let round = own_axis(surfs).map(|(_, along, origin)| {
        let (mut far, mut from, mut to) = (0.0_f64, f64::INFINITY, f64::NEG_INFINITY);
        for p in points {
            let h = lean(*p - origin, along);
            far = far.max(off_line(*p, origin, along).len());
            from = from.min(h);
            to = to.max(h);
        }
        (origin, along, far + HULL_MARGIN, [from - HULL_MARGIN, to + HULL_MARGIN])
    });
    Some(Hull { lo: lo - spare, hi: hi + spare, round })
}

/// The axis of a part's largest outside cylinder (a round tube's skin, a rectangular tube's
/// corners): its radius, its direction and a point of it.
fn own_axis(surfs: &[Option<Surf>]) -> Option<(f64, Vec3, Vec3)> {
    let outside = surfs.iter().flatten().filter_map(|s| match *s {
        Surf::Cylinder { origin, axis, radius, out } if out > 0.0 => Some((radius, axis, origin)),
        _ => None,
    });
    outside.max_by(|a, b| a.0.total_cmp(&b.0))
}

/// `body` with its hollow closed: a tube's bore faces deleted and the gap healed by the faces
/// round them (its ends, or the faces it is coped with), so the solid is the tube's outer skin
/// over its real extent. The tube's own direction is the axis of its largest outside cylinder
/// (a round tube's skin, a rectangular tube's corners); its bore is every cylinder hollowed along
/// that direction, with the faces that carry on smoothly from them (a rectangular bore's flats).
/// A part with no such face is solid already.
fn closed(part: &Part<'_>, surfs: &[Option<Surf>]) -> Result<Body, String> {
    let body = part.body;
    let Some((radius, along, origin)) = own_axis(surfs) else { return Ok(body.clone()) };
    let mut bore: Vec<usize> = surfs.iter().enumerate().filter_map(|(f, s)| s.is_some_and(|s| s.bored_along(along, 1e-6)).then_some(f)).collect();
    if bore.is_empty() {
        return Ok(body.clone());
    }
    let mut next = 0;
    while let Some(&f) = bore.get(next) {
        next += 1;
        let Some(Some(surf)) = surfs.get(f) else { continue };
        for rim in &part.face(f).rims {
            let (Some(g), Some(p)) = (rim.other, rim.middle()) else { continue };
            let Some(Some(beyond)) = surfs.get(g) else { continue };
            if surf.carries_on(beyond, p, SMOOTH) && !bore.contains(&g) {
                bore.push(g);
            }
        }
    }
    solidcraft_kernel::delete_faces(body, &bore).or_else(|e| {
        // A round tube whose bore will not heal over: the bar of its outer skin, as long as the
        // skin's faces reach along the axis. (It runs on past a coped end, into the parts the
        // tube is coped to: no bead is laid there.)
        let on_axis = |s: &Surf| s.about(origin, along, 1e-6);
        let round = bore.iter().all(|&f| surfs.get(f).is_some_and(|s| s.as_ref().is_some_and(on_axis)));
        let mut reach = [f64::INFINITY, f64::NEG_INFINITY];
        for (f, s) in surfs.iter().enumerate() {
            let Some(skin @ Surf::Cylinder { radius: r, out, .. }) = s else { continue };
            if *out > 0.0 && (r - radius).abs() < 1e-6 && on_axis(skin) {
                for p in part.face(f).rims.iter().flat_map(|rim| rim.points()) {
                    let h = lean(*p - origin, along);
                    reach = [reach[0].min(h), reach[1].max(h)];
                }
            }
        }
        if round && reach[1] > reach[0] {
            solidcraft_kernel::cylinder(origin + along * reach[0], along, radius, reach[1] - reach[0]).map_err(|_| e.to_string())
        } else {
            Err(e.to_string())
        }
    })
}

/// The bead's face between its toes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Finish {
    Flat,
    /// Dipping `depth` towards the root at its middle.
    Concave {
        depth: f64,
    },
    /// Standing `height` proud at its middle.
    Convex {
        height: f64,
    },
    /// Two halves, each an arc over its own half of the line between the toes, the wall's first: how
    /// far the middle of each stands proud, below 0 where it dips.
    Halves([f64; 2]),
}

/// A fillet's size: its leg up the wall and its leg along the seat, each as a leg gauge reads
/// it (the chord from the root to the toe), and its face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub legs: [f64; 2],
    pub finish: Finish,
}

/// What building a bead took and gave.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// The root's length (mm) and how much of it carries bead.
    pub length: f64,
    pub covered: f64,
    /// How much of it has nothing under it: an opening in the seat, or past the seat's end.
    pub bare: f64,
    /// Stretches built, the segments they are in, and the pieces of their curves.
    pub spans: usize,
    pub segments: usize,
    pub pieces: usize,
    /// Faces sewn, and sections read.
    pub faces: usize,
    pub sections: usize,
    /// The least and greatest angle (degrees) the two faces open to along the bead.
    pub open: [f64; 2],
    /// The least (mm) a concave face dips by anywhere along the bead but in its shaped ends, below 0 where
    /// it stands proud; none for any other face.
    pub dip: Option<f64>,
    /// The least throat (mm) anywhere along the bead but in its shaped ends and where a leg ends short of its size,
    /// and the root's point there.
    pub throat: Option<(f64, Vec3)>,
    /// Sewn without the penetration asked, whose root did not close with it.
    pub unfused: bool,
    /// Seconds reading and fitting, sewing, and cutting at covering tubes.
    pub trace: f64,
    pub sew: f64,
    pub trim: f64,
}

/// A built bead: one solid to each stretch of the root that carries one (more where a covering
/// tube cuts a stretch in two), what was left out or changed, and the numbers.
pub struct Bead {
    pub bodies: Vec<Body>,
    pub notices: Vec<String>,
    pub stats: Stats,
    /// The other parts, by their places in [`Joint::others`], cut out of it whole: nothing of it is
    /// left in one of them.
    pub cut: Vec<usize>,
}

/// Why no bead was built.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// A leg is not a size.
    Size,
    /// The root edge has no curve.
    Edge,
    /// The root is this short (mm): under the weld tolerance.
    Short(f64),
    /// The named face ("wall" or "seat") has a form no leg is laid on.
    Face(&'static str),
    /// No stretch of the root carries a bead: why the first one does not.
    Nowhere(String),
    /// The sections could not be followed along the root near `at`: `why` says what was met.
    Unsteady { at: [f64; 3], why: String },
    /// A curve would not stay on its part's cylinder: how far off it was (mm).
    Fit(f64),
    /// The kernel did not sew the faces.
    Sew(String),
    /// The faces could not be laid out (a fault in this builder).
    Layout(&'static str),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Size => write!(f, "each leg must be more than {THIN} mm"),
            Refusal::Edge => write!(f, "the root edge has no curve"),
            Refusal::Short(length) => write!(f, "the root is {length:.3} mm long, too short for a bead (under {SHORT} mm)"),
            Refusal::Face(which) => write!(f, "the {which} face is not flat, round, conical, a ball's or an elbow's"),
            Refusal::Nowhere(why) => write!(f, "no stretch of the root can carry the bead: {why}"),
            Refusal::Unsteady { at: [x, y, z], why } => write!(f, "the sections could not be followed near [{x:.2}, {y:.2}, {z:.2}]: {why}"),
            Refusal::Fit(off) => write!(f, "a curve of the bead stays {off:.2e} mm off its part's surface"),
            Refusal::Sew(why) => write!(f, "the kernel did not sew the bead: {why}"),
            Refusal::Layout(what) => write!(f, "the bead's faces could not be laid out ({what})"),
        }
    }
}

/// The fillet bead of `size` along `joint`'s root, cut off at the other parts.
pub fn fillet(joint: &Joint<'_>, size: Size) -> Result<Bead, Refusal> {
    Ok(fillet_sewn(joint, size)?.trimmed(joint.others))
}

/// A bead as sewn along its root, before it is cut off at the other parts: what can be shown at
/// once (what of it lies in another part is hidden in that part), with what [`Sewn::trimmed`]
/// needs to cut it.
pub struct Sewn {
    pub bead: Bead,
    /// Points of the bead, for telling which other parts it runs into.
    samples: Vec<Vec3>,
    /// Points of the root itself, for telling which piece of a cut bead is the bead.
    roots: Vec<Vec3>,
    /// The sections its stretches end on: what [`corner`] carries round to the next bead.
    tips: Vec<Section>,
    /// The bead in cells ([`Sewn::cells`]).
    cells: Option<Vec<Vec<Vec3>>>,
}

/// An outside corner of a standing part that a weld goes on round: the upright edge between the
/// walls of the two beads that end at its foot. Both end on a section that stands in that edge, and
/// [`corner`] makes the piece between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    /// The way up the edge from its foot (a unit vector).
    pub along: Vec3,
    /// How much longer than asked the two beads' wall legs are up the edge, so that neither is
    /// under its size square to its root: one over the cosine of the steeper root's slope there.
    pub lift: f64,
}

impl Sewn {
    /// The bead cut off at the outer skin of each of `others` it runs into. The kernel's cuts
    /// are three quarters of a joint's time (round 9: 14.6 of 19.9 s flat), and one cut of the
    /// simplest ring takes the kernel 0.2 s (the limit probe): they are a step of their own so
    /// that a bead need not wait for them to be shown.
    pub fn trimmed(&self, others: &[&Cover]) -> Bead {
        let _span = solidcraft_profile::span("weld", "bead cut at the other parts");
        let trimming = Instant::now();
        let mut notices = self.bead.notices.clone();
        let mut cut = Vec::new();
        let bodies = trimmed(self.bead.bodies.clone(), others, &self.samples, &self.roots, &mut notices, &mut cut);
        Bead { bodies, notices, stats: Stats { trim: trimming.elapsed().as_secs_f64(), ..self.bead.stats }, cut }
    }

    /// The bead as sewn in small cells, by their corners: all of it lies in them but for a dip of at
    /// most [`slack`] of its smaller leg. For proving it clear of a part, cell by cell. `None` for a
    /// bead that is not read so.
    pub fn cells(&self) -> Option<&[Vec<Vec3>]> {
        self.cells.as_deref()
    }
}

/// The fillet bead of `size` along `joint`'s root as sewn, not yet cut off at the other parts,
/// its two ends square.
pub fn fillet_sewn(joint: &Joint<'_>, size: Size) -> Result<Sewn, Refusal> {
    fillet_sewn_ended(joint, size, &Ends::both(End::Square))
}

/// How a bead ends at its root's start and end, and where the weld's other beads end on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Ends {
    /// Square, tapered (a long fade to a fine tip) or rounded (a round nose, a little domed);
    /// `None` where another bead of the weld goes on from there, which is no end of the weld.
    pub shapes: [Option<End>; 2],
    /// The points along the root where other beads of the weld end.
    pub meets: Vec<Vec3>,
    /// What the weld's next beads at the root's ends are laid on where that is another part than
    /// this bead's seat: its place in [`Joint::others`], and its face under their roots.
    pub seats: Vec<(usize, usize)>,
    /// The outside corners at the root's start and end that the weld goes on round.
    pub corners: [Option<Corner>; 2],
    /// The throat with penetration (mm, from the bead's face), of a bead fused past its legs.
    pub deep: Option<f64>,
    /// The seat's sharp edges are its own ends and none an opening: a leg ends at them, whole on both sides or not.
    pub own_edges: bool,
}

impl Ends {
    /// Both ends free, and shaped as `end`.
    pub fn both(end: End) -> Self {
        Ends { shapes: [Some(end); 2], meets: Vec::new(), seats: Vec::new(), corners: [None; 2], deep: None, own_edges: false }
    }
}

/// What one length of a weld (a From/To, an intermittent length) covers of a root.
#[derive(Clone, Copy, Debug)]
pub struct Length {
    /// The stretch it covers, by the root's parameters, the lesser first.
    pub on: [f64; 2],
    /// The length's tapered or rounded ends that lie on the stretch or reach onto it from the root beside
    /// it, at its start and at its end; `None` for a flat end there, square or one the bead goes on from.
    pub shapes: [Option<EndShape>; 2],
}

/// How long (mm) a tapered or rounded end is on `joint`'s root, its tip at the root's parameter `t`, where
/// the root has room for it, and the share of its legs the bead keeps at that tip. `None` where the joint is
/// all but flush there: a length has no shaped end there.
pub fn shaped_end(joint: &Joint<'_>, t: f64, legs: [f64; 2], end: End) -> Option<(f64, f64)> {
    let curve = joint.wall.edge_curve(joint.edge)?;
    let (wall, seat) = (Part::new(joint.wall).face(joint.wall_face).surf?, Part::new(joint.seat).face(joint.seat_face).surf?);
    section::shaped_end(&wall, &seat, curve.point(t)?, curve.tangent(t)?, legs, end)
}

/// One length of the bead [`fillet_sewn_ended`] sews with `ends`: the same bead there, but for the length's
/// own ends.
pub fn fillet_length_sewn(joint: &Joint<'_>, size: Size, ends: &Ends, length: &Length) -> Result<Sewn, Refusal> {
    sewn_along(joint, size, ends, Some(length))
}

/// [`fillet_sewn`] with its ends as `ends` say: a tapered one four and a half legs long, a rounded
/// one 1.4, each shorter where the root is. Where the joint runs out to flush the bead keeps its
/// width to its end, and a square end stops short of the flat. A root that closes has no ends.
pub fn fillet_sewn_ended(joint: &Joint<'_>, size: Size, ends: &Ends) -> Result<Sewn, Refusal> {
    sewn_along(joint, size, ends, None)
}

/// [`fillet_sewn_ended`], or `only` one length of it. A penetration whose root keeps all or a stretch of the bead from
/// being sewn (round a bend tighter than it reaches in behind the wall) is left out: the bead counts more.
fn sewn_along(joint: &Joint<'_>, size: Size, ends: &Ends, only: Option<&Length>) -> Result<Sewn, Refusal> {
    let missing = |sewn: &Result<Sewn, Refusal>| {
        sewn.as_ref().map_or(f64::INFINITY, |sewn| sewn.bead.stats.length - sewn.bead.stats.covered - sewn.bead.stats.bare)
    };
    let sewn = sewn_as(joint, size, ends, only);
    let left = missing(&sewn);
    if ends.deep.is_none() || left <= SHORT {
        return sewn;
    }
    let mut bare = sewn_as(joint, size, &Ends { deep: None, ..ends.clone() }, only);
    if missing(&bare) >= left - SHORT {
        return sewn;
    }
    if let Ok(bare) = &mut bare {
        bare.bead.stats.unfused = true;
    }
    bare
}

/// [`sewn_along`], as asked.
fn sewn_as(joint: &Joint<'_>, size: Size, ends: &Ends, only: Option<&Length>) -> Result<Sewn, Refusal> {
    let _span = solidcraft_profile::span("weld", "bead read, fitted and sewn");
    let started = Instant::now();
    if !size.legs.iter().all(|z| z.is_finite() && *z > THIN) {
        return Err(Refusal::Size);
    }
    let curve = joint.wall.edge_curve(joint.edge).ok_or(Refusal::Edge)?;
    let [a, b] = curve.interval();
    if !(b > a) {
        return Err(Refusal::Edge);
    }
    // The root's length, and whether it closes on itself.
    let along: Vec<Vec3> = (0..=64).filter_map(|k| curve.point(a + (b - a) * f64::from(k) / 64.0)).collect();
    let length: f64 = along.windows(2).map(|w| (w[1] - w[0]).len()).sum();
    if along.len() != 65 {
        return Err(Refusal::Edge);
    }
    if !(length > SHORT) {
        return Err(Refusal::Short(length));
    }
    let closed = along.first().zip(along.last()).is_some_and(|(p, q)| (*p - *q).len() < 1e-6);
    // No end runs on. Round 7 let a bead run on past an end of its root that had another part
    // just beyond it, to close the slit in the brace's ring. The slit stayed (the two beads
    // there gained 1.7 mm3 each: the wedge it filled is not what shows), a root that ends where
    // the next part lies flush ran on over it as a straight fin (the post's 0.8 mm arcs grew to
    // 130 mm3), and the cuts took twice as long. `Tracer::guide` still runs a bead on from an
    // end given here, for when the cause is known: an end must then be told by a point deep in
    // the other part, not on its skin.
    let runs_on: [Option<(Vec3, Vec3)>; 2] = [None, None];
    let mut tracer = Tracer {
        wall: Part::new(joint.wall),
        seat: Part::new(joint.seat),
        curve,
        edge: joint.edge,
        wall_face: joint.wall_face,
        seat_face: joint.seat_face,
        legs: size.legs,
        finish: size.finish,
        deep: ends.deep.filter(|deep| deep.is_finite() && *deep > 0.0),
        rows: [1; 2],
        strips: Cell::new(strips(&size)),
        count: Cell::new(0),
        bulged: Cell::new(false),
        notes: RefCell::new(Vec::new()),
        others: joint.others,
        span: [a, b],
        pace: length / (b - a),
        ends: runs_on,
        shapes: [None; 2],
        widest: None,
        over: Vec::new(),
        on_seat: Vec::new(),
        prouder: RefCell::new(None),
        upright: [None; 2],
        bare: Vec::new(),
        openings: RefCell::new(Vec::new()),
        running: Cell::new([false; 2]),
    };
    if tracer.wall.face(joint.wall_face).surf.is_none() {
        return Err(Refusal::Face("wall"));
    }
    if tracer.seat.face(joint.seat_face).surf.is_none() {
        return Err(Refusal::Face("seat"));
    }
    tracer.rows = [rows_on(&tracer.wall, joint.wall_face, &along, size.legs[0]), rows_on(&tracer.seat, joint.seat_face, &along, size.legs[1])];
    tracer.lie_over(&ends.seats);
    let [a, b] = if closed { [a, b] } else { tracer.end_as(ends) };
    if !closed {
        tracer.stand_upright(&ends.corners);
    }
    // (the whole root's stretch and ends, for what lies beside a length of it)
    let root = WholeRoot { on: [a, b], closed, shapes: tracer.shapes };
    let ([a, b], closed) = match only {
        Some(length) => (tracer.keep_to(length, [a, b])?, false),
        None => ([a, b], closed),
    };
    // (a square end stops short of a flush one: what is left out there is no gap in the bead)
    let along: Vec<Vec3> = (0..=64).filter_map(|k| tracer.curve.point(a + (b - a) * f64::from(k) / 64.0)).collect();
    let length: f64 = along.windows(2).map(|w| (w[1] - w[0]).len()).sum();
    if !(length > SHORT) {
        return Err(Refusal::Short(length));
    }
    let mut stats = Stats { length, open: [f64::INFINITY, f64::NEG_INFINITY], ..Stats::default() };
    let mut notices = Vec::new();

    // Sections along the whole root. A flat face that would cut into a part somewhere has to
    // stand proud there, which one strip cannot: the root is then read again in strips.
    let n = ((length / COARSE).ceil() as usize).clamp(16, 400);
    tracer.bare = tracer.open_under([a, b], n);
    // (measured along the root: a ring's parameter does not run evenly)
    let long = |&[from, to]: &[f64; 2]| -> f64 {
        let along: Vec<Vec3> = (0..=64).filter_map(|k| tracer.curve.point(from + (to - from) * f64::from(k) / 64.0)).collect();
        along.windows(2).map(|w| (w[1] - w[0]).len()).sum()
    };
    stats.bare = tracer.bare.iter().map(long).sum();
    // Past an end the bead runs on from, as many more sections as take it RUN_ON times its
    // larger leg further, and no further than the root's last direction can stand for the root
    // itself round a cylinder (three quarters of its radius).
    let room = |part: &Part<'_>, face: usize| match part.face(face).surf {
        Some(Surf::Cylinder { radius, .. }) => 0.75 * radius,
        _ => f64::INFINITY,
    };
    let past = (RUN_ON * size.legs[0].max(size.legs[1])).min(room(&tracer.wall, joint.wall_face)).min(room(&tracer.seat, joint.seat_face));
    let more = ((past * n as f64 / length).ceil() as usize).min(400);
    let (before, after) = (if tracer.ends[0].is_some() { more } else { 0 }, if tracer.ends[1].is_some() { more } else { 0 });
    // (the last one on the root at `b` itself: a sum rounded beside it is no end of the root, whose section takes the faces' own line)
    let at = |i: usize| if i == before + n { b } else { a + (b - a) * (i as f64 - before as f64) / n as f64 };
    let read_all = |tracer: &Tracer<'_>| -> Vec<Result<Section, Flaw>> { (0..=before + n + after).map(|i| tracer.section(at(i))).collect() };
    let mut read = read_all(&tracer);
    let mut whole: Vec<(f64, Option<[bool; 2]>)> = read.iter().enumerate().map(|(i, got)| (at(i), whole_legs(got))).collect();
    if only.is_some() {
        // (an opening a length starts, ends or lies in: on over it from both its ends)
        tracer.read_past(&root, &mut whole, (b - a) / n as f64);
    }
    let mut over = openings(&whole, closed, |whole, cut| tracer.steps(whole, cut));
    over.retain(|(_, which)| !(ends.own_edges && *which == 1));
    if !over.is_empty() {
        // (where that costs a section the bead stays as it was read; a face that stood proud for the cut leg alone does
        // not have to any more)
        let bulged = tracer.bulged.replace(false);
        *tracer.openings.borrow_mut() = over;
        let again = read_all(&tracer);
        if again.iter().zip(&read).all(|(now, before)| now.is_ok() || before.is_err()) {
            read = again;
        } else {
            tracer.openings.borrow_mut().clear();
            tracer.bulged.set(bulged);
        }
    }
    if tracer.bulged.get() && tracer.strips.get() < 2 {
        tracer.strips.set(PROUD_STRIPS);
        read = read_all(&tracer);
        // Then in no more strips than the face turns for: the sewing and the cuts take their
        // time by the face. A face in fewer strips may have to stand a hair prouder, so what it
        // turns is asked again; where a section is lost, or 16 are needed, the first reading
        // stays.
        let needs = |read: &[Result<Section, Flaw>]| strips_for(read.iter().flatten().map(|s| section::turn(&s.face)).fold(0.0, f64::max));
        let mut n = needs(&read);
        while n < PROUD_STRIPS {
            tracer.strips.set(n);
            let again = read_all(&tracer);
            if again.iter().zip(&read).any(|(now, before)| now.is_ok() != before.is_ok()) {
                n = PROUD_STRIPS;
                break;
            }
            let more = needs(&again);
            if more <= n {
                read = again;
                break;
            }
            n = more;
        }
        tracer.strips.set(n.min(PROUD_STRIPS));
        notices.push("the bead's face stands proud where a flat one would cut into a part".to_string());
    }
    if tracer.bulged.get() && tracer.strips.get() > 1 {
        // What the face stands prouder by where it has to, evened out along the root. (Where that
        // costs a section, the face stays as it was read.)
        let need: Vec<f64> = read.iter().map(|got| got.as_ref().map_or(0.0, |s| s.prouder)).collect();
        *tracer.prouder.borrow_mut() = Some(([at(0), at(before + n + after)], section::evened(&need)));
        let again = read_all(&tracer);
        if again.iter().zip(&read).all(|(now, before)| now.is_ok() == before.is_ok()) {
            read = again;
        } else {
            *tracer.prouder.borrow_mut() = None;
        }
    }
    // The stretches of the root that carry a bead (`spans`): in each, two sections next to each
    // other have the same faces under their legs, or are the two sides of one change of them, a
    // hair apart. Where the bead stops between two sections the stretch ends there and the next
    // starts after the hole (`gaps` says why and where).
    let mut spans: Vec<Vec<Section>> = Vec::new();
    let mut gaps: Vec<(Flaw, Vec3)> = Vec::new();
    let mut span: Vec<Section> = Vec::new();
    let mut bad: Option<f64> = None;
    for (i, got) in read.into_iter().enumerate() {
        match got {
            Err(flaw) => {
                if let Some(last) = span.last().cloned() {
                    let end = edge_of(&tracer, last, at(i));
                    carry(&tracer, &mut span, end, &mut spans, &mut gaps)?;
                    spans.push(std::mem::take(&mut span));
                }
                if gaps.last().is_none_or(|(last, _)| *last != flaw) {
                    gaps.push((flaw, tracer.guide(at(i)).map_or(Vec3::ZERO, |(p, ..)| p)));
                }
                bad = Some(at(i));
            }
            Ok(section) => {
                if span.is_empty() {
                    // Back to where the bead starts, after the last section that has none.
                    match bad {
                        Some(bad) => span.push(edge_of(&tracer, section.clone(), bad)),
                        None => {
                            span.push(section);
                            continue;
                        }
                    }
                }
                carry(&tracer, &mut span, section, &mut spans, &mut gaps)?;
            }
        }
    }
    if !span.is_empty() {
        spans.push(span);
    }
    spans.retain(|span| span.len() > 1);
    for (flaw, at) in &gaps {
        notices.push(match flaw {
            Flaw::Step(_) => format!("{flaw}, near [{:.2}, {:.2}, {:.2}]", at.x, at.y, at.z),
            _ => format!("no bead near [{:.2}, {:.2}, {:.2}]: {flaw}", at.x, at.y, at.z),
        });
    }
    if spans.is_empty() {
        return Err(Refusal::Nowhere(gaps.first().map_or_else(|| "no section could be read".to_string(), |(flaw, _)| flaw.to_string())));
    }

    // The largest coordinate: the sewing folds an edge onto a cylinder within 1e-7 of it.
    let reach =
        spans.iter().flatten().flat_map(|s| [s.r, s.wall.toe(), s.seat.toe()]).fold(1.0_f64, |m, p| m.max(p.x.abs()).max(p.y.abs()).max(p.z.abs()));
    let eps = RATE_STEP * (b - a) / length;
    let whole = closed && spans.len() == 1 && gaps.is_empty();
    let mut bodies = Vec::new();
    let mut samples: Vec<Vec3> = Vec::new();
    // Points of the root itself, for telling which piece of a cut bead is the bead: what a cut
    // leaves on the far side of a thin part the bead ran on into is none of it.
    let mut roots: Vec<Vec3> = Vec::new();
    let mut tips: Vec<Section> = Vec::new();
    // (a fused bead is in its parts on purpose: not proved clear of them)
    let mut cells: Option<Vec<Vec<Vec3>>> = tracer.deep.is_none().then(Vec::new);
    let mut first_refusal = None;
    for span in spans {
        let long: f64 = span.windows(2).map(|w| (w[1].r - w[0].r).len()).sum();
        // What of the stretch lies along the root, not past its ends.
        let within: f64 = span.windows(2).filter(|w| !w[0].beyond && !w[1].beyond).map(|w| (w[1].r - w[0].r).len()).sum();
        if long < SHORT {
            // (What is left past a step at the very end of a root is no stretch to speak of.)
            if long > MICRO {
                notices.push(format!("a stretch of {long:.3} mm is too short for a bead"));
            }
            continue;
        }
        if span.iter().any(|s| s.wall.short() || s.seat.short()) {
            notices.push("a leg ends at a sharp edge of its part, short of its size".to_string());
        }
        for s in &span {
            stats.open = [stats.open[0].min(s.open.to_degrees()), stats.open[1].max(s.open.to_degrees())];
        }
        let ring = whole && span.first().zip(span.last()).is_some_and(|(p, q)| p.sig() == q.sig());
        // Points of the bead for telling which other parts it runs into: of every section read
        // along the root, half a millimetre apart.
        samples.extend(span.iter().flat_map(Section::probes));
        roots.extend(span.iter().filter(|s| !s.beyond).map(|s| s.r));
        let stops = [span.first().cloned(), span.last().cloned()];
        // What of its ends lies out of sight in another part is not sewn.
        let outlines: Vec<Vec<Vec3>> = span.iter().map(|s| s.outline(&tracer)).collect();
        let kept = if ring { 0..span.len() } else { room::in_sight(&tracer, &span, &outlines, joint.others) };
        let span: Vec<Section> = span.into_iter().take(kept.end).skip(kept.start).collect();
        let whole_legs = span.iter().filter(|s| s.shaped.is_none() && !s.beyond && !s.wall.short() && !s.seat.short());
        stats.throat = stats.throat.into_iter().chain(whole_legs.map(|s| (s.throat(), s.r))).min_by(|a, b| a.0.total_cmp(&b.0));
        if matches!(size.finish, Finish::Concave { .. }) {
            let least = span.iter().filter(|s| s.shaped.is_none() && !s.beyond).map(|s| -s.sag).reduce(f64::min);
            stats.dip = [stats.dip, least].into_iter().flatten().reduce(f64::min);
        }
        cells = cells.zip(room::cells(&tracer, &span, slack(size.legs[0].min(size.legs[1])))).map(|(mut all, more)| {
            all.extend(more);
            all
        });
        // The curves' tolerance on a cylinder: well inside the fold above, and two fifths of
        // how far the kernel's check lets an edge stand off its face, which is half of what the
        // sewing takes for a solid of this size (a millionth of it, never under 1e-5 mm: `tol`
        // in sew.rs). A bead 50 mm long takes 1e-5 mm, one of 10 mm 2e-6. (Up to round 11 every
        // bead took 2e-6, in a third more pieces, and the sewing's time goes by the piece.)
        let first = span.first().map_or(Vec3::ZERO, |s| s.r);
        let (lo, hi) = span.iter().flat_map(|s| [s.r, s.wall.toe(), s.seat.toe()]).fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
        let tol = (4e-8 * reach).min(0.2 * (1e-6 * lo.dist(hi)).max(1e-5));
        // (round a bend tighter than it reaches in behind the wall a penetration's root runs back over itself)
        let folds = span.windows(2).any(|w| {
            let on = w[1].r - w[0].r;
            on.len() > MICRO && w[0].root.iter().zip(&w[1].root).any(|(p, q)| lean(*q - *p, on) < 0.0)
        });
        let built =
            if folds { Err(Refusal::Layout("a penetration's root runs back over itself")) } else { build(&tracer, span, ring, eps, tol, &mut stats) };
        match built {
            Ok(faces) => {
                stats.trace = started.elapsed().as_secs_f64() - stats.sew;
                let sewing = Instant::now();
                let sewn = solidcraft_kernel::sew(&faces);
                stats.sew += sewing.elapsed().as_secs_f64();
                match sewn {
                    Ok(body) => {
                        stats.spans += 1;
                        stats.covered += within;
                        stats.faces += faces.len();
                        bodies.push(body);
                        tips.extend(stops.into_iter().flatten());
                    }
                    Err(e) => {
                        let refusal = Refusal::Sew(e.to_string());
                        notices.push(format!("a stretch of {long:.1} mm was not built: {refusal}"));
                        first_refusal.get_or_insert(refusal);
                    }
                }
            }
            Err(refusal) => {
                notices.push(format!("a stretch of {long:.1} mm was not built: {refusal}"));
                first_refusal.get_or_insert(refusal);
            }
        }
    }
    stats.sections = tracer.count.get();
    stats.trace = started.elapsed().as_secs_f64() - stats.sew;
    notices.extend(tracer.notes.take());
    if bodies.is_empty() {
        return Err(first_refusal.unwrap_or_else(|| Refusal::Nowhere(notices.first().cloned().unwrap_or_default())));
    }
    let bead = Bead { bodies, notices, stats, cut: Vec::new() };
    Ok(Sewn { bead, samples, roots, tips, cells })
}

/// Writes a cut that took the kernel over 100 ms as two bodies, `cut-<ms>ms-<n>-bead.smb` and
/// `-tool.smb`, into the folder CUT_CASES names: cases for the kernel's own people. Nothing
/// where it is not set.
fn save_slow_cut(bead: &Body, tool: &Body, ms: f64) {
    static CASES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let Some(dir) = std::env::var_os("CUT_CASES").filter(|_| ms > 100.0) else { return };
    let n = CASES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    for (body, which) in [(bead, "bead"), (tool, "tool")] {
        let path = std::path::Path::new(&dir).join(format!("cut-{ms:05.0}ms-{n:02}-{which}.smb"));
        // the stub kernel build (no solidcore) holds no SMLib body to write
        #[cfg(feature = "solidcore")]
        let written = body.smlib().map_err(|e| e.to_string()).and_then(|b| b.write(&path, false).map_err(|e| e.to_string()));
        #[cfg(not(feature = "solidcore"))]
        let written: std::result::Result<(), String> = {
            let _ = body;
            Err(format!("{}: no SMLib body in the stub build", path.display()))
        };
        // a case that cannot be written is left out: these are kept for the kernel's people only
        let _ = written;
    }
}

/// How many strips a face of this size is ruled in: one when flat, else enough that the joins
/// between them turn less than [`JOIN`] on a right-angled joint.
fn strips(size: &Size) -> usize {
    let long = (size.legs[0] * size.legs[0] + size.legs[1] * size.legs[1]).sqrt();
    match size.finish {
        Finish::Flat => 1,
        Finish::Concave { depth } => arc_strips(depth, long),
        Finish::Convex { height } => arc_strips(height, long),
        // (as `section::halves` shares them out: a flat half is one)
        Finish::Halves(sags) => {
            let most = sags.map(|sag| arc_strips(sag.abs(), 0.5 * long)).into_iter().fold(1, usize::max);
            if sags.iter().any(|sag| section::is_flat(*sag)) { 1 + most } else { 2 * most }
        }
    }
}

/// [`strips`] of an arc that stands `sag` off a line `long` between its ends.
fn arc_strips(sag: f64, long: f64) -> usize {
    let sag = sag.clamp(0.0, 0.45 * long);
    if !(sag > 1e-6) {
        return 1;
    }
    let rho = (0.25 * long * long + sag * sag) / (2.0 * sag);
    strips_for(2.0 * (0.5 * long / rho).min(1.0).det_asin())
}

/// How many strips a face that turns by `turn` (radians) from toe to toe is ruled in, for its
/// joins to turn less than [`JOIN`].
fn strips_for(turn: f64) -> usize {
    ((turn / JOIN).ceil() as usize).clamp(2, 32)
}

/// The section nearest the root's parameter `bad` (where there is none) that still carries a
/// bead, from `good` (one that does).
fn edge_of(tracer: &Tracer<'_>, mut good: Section, mut bad: f64) -> Section {
    for _ in 0..48 {
        let mid = 0.5 * (good.t + bad);
        if mid == good.t || mid == bad {
            break;
        }
        match tracer.section(mid) {
            Ok(section) => good = section,
            Err(_) => bad = mid,
        }
    }
    good
}

/// The stretch of a root that its bead runs along, whether it closes on itself, and the bead's ends on it: what
/// [`Tracer::keep_to`] leaves a length of.
struct WholeRoot {
    on: [f64; 2],
    closed: bool,
    shapes: [Option<EndShape>; 2],
}

/// Whether a section's wall leg and its seat leg have their size, no sharp edge of their part cutting them short;
/// `None` for no section.
fn whole_legs(got: &Result<Section, Flaw>) -> Option<[bool; 2]> {
    got.as_ref().ok().map(|s| [!s.wall.short(), !s.seat.short()])
}

/// Where along a root a leg (0 the wall's, 1 the seat's) that a sharp edge of its part cuts short lies over an
/// opening in that part (a notch, a hole): between two sections of `read` (each at its parameter of the root, rising,
/// with [`whole_legs`]) that have it whole, round a `closed` root over its start too, and up to the end of an open one.
/// The bead runs on there at its size, as over any opening under its toe that leaves the joint whole (AlexanderMech, 24 Dec).
/// At such an end the wall may end by its own shape, at a slant (a cope): its leg runs on only where it is cut short all
/// at once, `steps` between a place that has it whole and the next that has not.
/// shortcut: a root cut short all along keeps the cut leg, though it lies over one opening with the roots it goes on
/// to; upgrade when a tight rounded corner of a post over a notch is asked for.
fn openings(read: &[(f64, Option<[bool; 2]>)], closed: bool, steps: impl Fn(f64, f64) -> bool) -> Vec<([f64; 2], usize)> {
    let mut out = Vec::new();
    for which in 0..2 {
        let whole: Vec<(f64, Option<bool>)> = read.iter().map(|&(t, is)| (t, is.map(|is| is[which]))).collect();
        let mut last: Option<(usize, f64)> = None;
        for (i, &(t, is)) in whole.iter().enumerate() {
            match (is, last) {
                (Some(true), before) => {
                    out.extend(before.filter(|(k, _)| k + 1 < i).map(|(_, from)| ([from, t], which)));
                    last = Some((i, t));
                }
                (Some(false), _) => {}
                (None, _) => last = None,
            }
        }
        // the sections cut short from the first one on, and up to the last, with the whole one next to them
        // (from just before the first section to just past the last)
        let run_out = |sections: &mut dyn Iterator<Item = &(f64, Option<bool>)>| -> Option<[f64; 2]> {
            let (mut end, mut cut) = (None, None);
            for &(t, is) in sections {
                if is? {
                    let (end, cut): (f64, f64) = (end?, cut?);
                    return (closed || which == 1 || steps(t, cut)).then_some([t, 2.0 * end - t]);
                }
                end.get_or_insert(t);
                cut = Some(t);
            }
            None
        };
        // (round a closed root the start itself lies in the opening)
        if !closed || whole.iter().all(|(_, is)| is.is_some()) {
            out.extend(run_out(&mut whole.iter()).map(|[first, before]| ([before, first], which)));
            out.extend(run_out(&mut whole.iter().rev()).map(|[last, past]| ([last, past], which)));
        }
    }
    out
}

/// Carries `span` on from its last section to `to`, a later section that carries a bead. Where
/// the faces under the legs change between the two, the last section before the change and the
/// first after it are put in (a hair apart: the two sides of one place). Where the bead stops
/// between them (a leg cut off by an edge of its part, say), the stretch so far goes to `done`,
/// the hole to `gaps`, and `span` starts again after the hole.
fn carry(
    tracer: &Tracer<'_>,
    span: &mut Vec<Section>,
    to: Section,
    done: &mut Vec<Vec<Section>>,
    gaps: &mut Vec<(Flaw, Vec3)>,
) -> Result<(), Refusal> {
    for _ in 0..MOST_CHANGES {
        let Some(from) = span.last().cloned() else {
            span.push(to);
            return Ok(());
        };
        if !(to.t > from.t) {
            return Ok(());
        }
        if from.sig() == to.sig() {
            // One look between them: a hole in the bead, or a change of faces and back, that
            // the two straddle is followed too.
            match tracer.section(0.5 * (from.t + to.t)) {
                Ok(between) if between.sig() == from.sig() => {
                    span.push(to);
                    return Ok(());
                }
                Ok(between) => {
                    carry(tracer, span, between, done, gaps)?;
                    continue;
                }
                // The search below finds where the bead stops.
                Err(_) => {}
            }
        }
        // The last section from `from` with its faces under the legs, and what comes after it.
        let (sig, started) = (from.sig(), from.t);
        let (mut lo, mut after, mut next): (Section, f64, Result<Section, Flaw>) = (from, to.t, Ok(to.clone()));
        for _ in 0..80 {
            let mid = 0.5 * (lo.t + after);
            if !(mid > lo.t && mid < after) {
                break;
            }
            match tracer.section(mid) {
                Ok(section) if section.sig() == sig => lo = section,
                other => (after, next) = (mid, other),
            }
        }
        let stopped = lo.r;
        // Where the two sides of the change do not meet (a leg cut off by an edge of its part
        // on one side and running on past that edge's end on the other), the bead steps: the
        // stretch ends here with a flat end and the next starts with one, at the same place.
        // Where the seat leg goes over onto another part the toes meet, but what lies between the
        // root and the toe need not: there too the stretch ends, with nothing to tell of.
        let jump = next.as_ref().ok().and_then(|section| if lo.on == section.on { step(&lo, section) } else { Some(apart(&lo, section)) });
        if lo.t > started {
            span.push(lo);
        }
        match (next, jump) {
            (Ok(section), None) => span.push(section),
            (Ok(section), Some(flaw)) => {
                done.push(std::mem::take(span));
                if sig.seat_part() == section.on || !matches!(flaw, Flaw::Step(far) if far.iter().all(|mm| *mm <= SNAP)) {
                    gaps.push((flaw, stopped));
                }
                span.push(section);
            }
            (Err(flaw), _) => {
                done.push(std::mem::take(span));
                gaps.push((flaw, stopped));
                span.push(edge_of(tracer, to.clone(), after));
            }
        }
    }
    let why = format!("more than {MOST_CHANGES} changes of the faces under the legs between two sections {COARSE} mm apart");
    Err(Refusal::Unsteady { at: to.r.into(), why })
}

/// What two sections at one place, the two sides of a change of the faces under the legs, differ
/// by where they do not meet; `None` where they do.
fn step(lo: &Section, hi: &Section) -> Option<Flaw> {
    let (mut moved, mut onto) = (lo.clone(), hi.clone());
    collapse(&mut onto);
    if snap(&mut moved, &onto) {
        return None;
    }
    Some(apart(lo, hi))
}

/// How far apart the toes and the faces of two sections at one place are.
fn apart(lo: &Section, hi: &Section) -> Flaw {
    let face = lo.face.iter().zip(&hi.face).map(|(p, q)| (*p - *q).len()).fold(0.0, f64::max);
    Flaw::Step([(lo.wall.toe() - hi.wall.toe()).len(), (lo.seat.toe() - hi.seat.toe()).len(), face])
}

/// A leg's points that lie within [`COLLAPSE`] of the one before are that one: a piece of no
/// length has no edge.
fn collapse(section: &mut Section) {
    for leg in [&mut section.wall, &mut section.seat] {
        for k in 1..leg.pts.len() {
            let Some(before) = leg.pts.get(k - 1).copied() else { continue };
            if let Some(here) = leg.pts.get_mut(k)
                && (*here - before).len() < COLLAPSE
            {
                *here = before;
            }
        }
    }
    let (wall, seat) = (section.wall.toe(), section.seat.toe());
    if let Some(first) = section.face.first_mut() {
        *first = wall;
    }
    if let Some(last) = section.face.last_mut() {
        *last = seat;
    }
    if let [first, .., last] = section.root.as_mut_slice() {
        (*first, *last) = (wall, seat);
    }
}

/// `section`'s points moved onto those of `onto`, a section at the same place with other faces
/// under its legs: both then share every vertex. False where they are not at the same place.
fn snap(section: &mut Section, onto: &Section) -> bool {
    section.r = onto.r;
    for (leg, other) in [(&mut section.wall, &onto.wall), (&mut section.seat, &onto.seat)] {
        for p in &mut leg.pts {
            let Some(near) = other.pts.iter().copied().min_by(|x, y| (*x - *p).len().total_cmp(&(*y - *p).len())) else { return false };
            if (near - *p).len() > SNAP {
                return false;
            }
            *p = near;
        }
    }
    if section.face.len() != onto.face.len() || section.face.iter().zip(&onto.face).any(|(p, q)| (*p - *q).len() > SNAP) {
        return false;
    }
    section.face.clone_from(&onto.face);
    // (the same arc, its toes being the same)
    section.root.clone_from(&onto.root);
    true
}

/// A segment of a bead: the sections at its two ends (sharing every vertex with the segments
/// next to it) and the faces under the legs between them.
struct Segment {
    first: Section,
    last: Section,
    /// How far the root turns along it (radians).
    turn: f64,
}

/// A segment's curves: one chain to each of its sections' points, and the section at their
/// middle with the points' rates there.
struct Fitted {
    first: Section,
    last: Section,
    mid: Section,
    mid_rates: Vec<Vec3>,
    chains: Vec<EdgeSpec>,
}

/// The faces of the bead along `span` (sections in order along the root, all carrying a bead):
/// `ring` for a root that closes on itself, whose bead has no ends.
fn build(tracer: &Tracer<'_>, span: Vec<Section>, ring: bool, eps: f64, tol: f64, stats: &mut Stats) -> Result<Vec<FaceSpec>, Refusal> {
    // How long a stretch of the root's parameter is (mm): `eps` of it is RATE_STEP mm of the
    // root, at its mean speed.
    let mm = |from: f64, to: f64| (to - from) / eps * RATE_STEP;
    // Segments: a new one wherever the faces under the legs change, and before the root has
    // turned too far for one face.
    let mut segments: Vec<Segment> = Vec::new();
    let mut sections = span.into_iter();
    let Some(mut first) = sections.next() else { return Err(Refusal::Layout("an empty stretch")) };
    let (mut here, mut turned) = (first.clone(), 0.0_f64);
    for next in sections {
        if here.sig() != next.sig() {
            // The two sides of one change of faces, a hair apart: one place, with every vertex
            // shared. (A section alone on its side of a change makes no segment.)
            let (mut lo, mut hi) = (here, next);
            collapse(&mut hi);
            let apart = (lo.r - hi.r).len();
            if !snap(&mut lo, &hi) {
                let why =
                    format!("the sections either side of a change of the faces under the legs do not meet (their roots are {apart:.2e} mm apart)");
                return Err(Refusal::Unsteady { at: hi.r.into(), why });
            }
            // Both legs changing faces at one place (two like tubes mitred corner to corner)
            // leave a segment between the two changes too short to follow: it is left out, and
            // the segment before it ends on the one after. That stretch may be one section alone:
            // the segment before ended on it and the one after started on the next, a billionth of
            // a millimetre on, and the two shared no edge (the mitre in the rails' bores).
            if !segments.is_empty() && mm(first.t, lo.t) < MICRO {
                if let Some(before) = segments.last_mut()
                    && !snap(&mut before.last, &hi)
                {
                    let why =
                        format!("the segments either side of two changes of the faces under the legs {:.1e} mm apart do not meet", mm(first.t, lo.t));
                    return Err(Refusal::Unsteady { at: hi.r.into(), why });
                }
            } else if lo.t > first.t {
                segments.push(Segment { first, last: lo, turn: turned });
            }
            (first, here, turned) = (hi.clone(), hi, 0.0);
            continue;
        }
        // How far the root turns, or swings round the cylinder under either leg, whichever is more.
        let swing = |part: &Part<'_>, face: usize| part.face(face).surf.map_or(0.0, |surf| surf.swing(here.r, next.r));
        turned += clamped_acos(lean(here.tan, next.tan)).max(swing(&tracer.wall, tracer.wall_face)).max(swing(&tracer.seat, tracer.seat_face));
        if turned > MOST_TURN {
            segments.push(Segment { first, last: next.clone(), turn: turned });
            (first, turned) = (next.clone(), 0.0);
        }
        here = next;
    }
    if here.t > first.t {
        segments.push(Segment { first, last: here, turn: turned });
    }
    // A segment too short to build at an end of the stretch is left off (the bead starts or
    // ends a hair later); between two others it was left out above.
    let along = |s: &Segment| mm(s.first.t, s.last.t);
    if !ring {
        while segments.first().is_some_and(|s| along(s) < MICRO) {
            segments.remove(0);
        }
        while segments.last().is_some_and(|s| along(s) < MICRO) {
            segments.pop();
        }
    }
    if segments.is_empty() {
        return Err(Refusal::Layout("a stretch too short to build"));
    }
    for segment in &mut segments {
        collapse(&mut segment.first);
        collapse(&mut segment.last);
        let long = along(segment);
        if long < MICRO {
            let why = format!("two changes of the faces under the legs are {long:.1e} mm apart along the root (under {MICRO} mm)");
            return Err(Refusal::Unsteady { at: segment.first.r.into(), why });
        }
    }
    if ring {
        // The bead closes: its last section is its first.
        let (Some(start), Some(end)) = (segments.first().map(|s| s.first.clone()), segments.last_mut()) else {
            return Err(Refusal::Layout("no segment"));
        };
        if !snap(&mut end.last, &start) {
            return Err(Refusal::Layout("a closed root that does not close"));
        }
    }
    if ring && segments.len() < 2 {
        return Err(Refusal::Layout("a closed root in one segment"));
    }

    let fitted: Vec<Fitted> = segments.iter().map(|s| fit_segment(tracer, s, eps, tol)).collect::<Result<_, _>>()?;
    stats.segments += fitted.len();
    stats.pieces += fitted.iter().map(|f| f.chains.first().map_or(0, pieces_of)).sum::<usize>();

    // The legs' edges across the bead at each segment end, made once for the segments both sides.
    let mut rings: Vec<Ring> = fitted.iter().map(|f| ring_of(tracer, &f.first, tol)).collect::<Result<_, _>>()?;
    match (ring, fitted.last(), rings.first().cloned()) {
        (true, _, Some(start)) => rings.push(start),
        (false, Some(last), _) => rings.push(ring_of(tracer, &last.last, tol)?),
        _ => return Err(Refusal::Layout("no segment")),
    }

    let mut faces: Vec<FaceSpec> = Vec::new();
    for (j, f) in fitted.iter().enumerate() {
        let (Some(start), Some(end)) = (rings.get(j), rings.get(j + 1)) else { return Err(Refusal::Layout("a ring is missing")) };
        // Each leg's pieces, on their parts' own surfaces; a fused bead has its root in their place.
        for (part, wall) in [(&tracer.wall, true), (tracer.seat_of(f.mid.on), false)].into_iter().filter(|_| f.mid.root.is_empty()) {
            let leg = |s: &Section| -> Leg { if wall { s.wall.clone() } else { s.seat.clone() } };
            let (at_first, at_mid, at_last) = (leg(&f.first), leg(&f.mid), leg(&f.last));
            for (k, &face) in at_mid.faces.iter().enumerate() {
                let rail = |k: usize| if wall { f.mid.wall_rail(k) } else { f.mid.seat_rail(k) };
                let (Some(inner), Some(outer)) = (f.chains.get(rail(k)), f.chains.get(rail(k + 1))) else {
                    return Err(Refusal::Layout("a leg's curve is missing"));
                };
                // A piece of no length all along (a root that runs on the edge between two of
                // its seat's faces) has no face: its two curves are one edge.
                if inner == outer {
                    continue;
                }
                let across = |ring: &Ring, leg: &Leg| -> Result<Option<EdgeSpec>, Refusal> {
                    let (Some(&from), Some(&to)) = (leg.pts.get(k), leg.pts.get(k + 1)) else {
                        return Err(Refusal::Layout("a leg's point is missing"));
                    };
                    if from == to {
                        return Ok(None);
                    }
                    ring.iter()
                        .find(|(a, b, _)| *a == from && *b == to)
                        .map(|(.., edge)| Some(edge.clone()))
                        .ok_or(Refusal::Layout("the segments either side of a change of faces do not share an edge"))
                };
                let mut edges = vec![inner.clone()];
                edges.extend(across(end, &at_last)?);
                edges.push(outer.reversed());
                edges.extend(across(start, &at_first)?.map(|e| e.reversed()));
                let surf = part.face(face).surf.ok_or(Refusal::Layout("a leg's face has no surface"))?;
                let (Some(&p), Some(&q)) = (at_mid.pts.get(k), at_mid.pts.get(k + 1)) else {
                    return Err(Refusal::Layout("a leg's point is missing"));
                };
                if surf.round() {
                    let probe = (p + q) * 0.5;
                    let outward = -surf.normal(probe).ok_or(Refusal::Layout("a leg's face has no normal"))?;
                    faces.push(shell::ruled(inner, outer, edges, probe, outward).ok_or(Refusal::Layout("a leg's face has no area"))?);
                    continue;
                }
                faces.push(shell::stock_face(&surf, edges, (p + q) * 0.5).ok_or(Refusal::Layout("a leg's face has no area"))?);
            }
        }
        // The bead's face, in strips, and a penetration's root; each with a point on its inner side.
        let between = (f.mid.wall.toe() + f.mid.seat.toe()) * 0.5;
        for (points, inner, root) in [(&f.mid.face, f.mid.r, false), (&f.mid.root, between, true)] {
            let rail = |q: usize| if root { f.mid.root_rail(q) } else { f.mid.face_rail(q) };
            for q in 0..points.len().saturating_sub(1) {
                let (ra, rb) = (rail(q), rail(q + 1));
                let (Some(a), Some(b), Some(&da), Some(&db), Some(&pa), Some(&pb)) =
                    (f.chains.get(ra), f.chains.get(rb), f.mid_rates.get(ra), f.mid_rates.get(rb), points.get(q), points.get(q + 1))
                else {
                    return Err(Refusal::Layout("a strip's curve is missing"));
                };
                let probe = (pa + pb) * 0.5;
                let outward = normal_towards((da + db) * 0.5, pb - pa, probe - inner).ok_or(Refusal::Layout("a strip of no width"))?;
                faces.push(shell::strip(a, b, probe, outward).ok_or(Refusal::Layout("a strip has no area"))?);
            }
        }
    }
    if !ring {
        let (Some(start), Some(end), Some(first), Some(last)) = (rings.first(), rings.last(), fitted.first(), fitted.last()) else {
            return Err(Refusal::Layout("no segment"));
        };
        faces.push(end_face(start, &first.first, -first.first.tan)?);
        faces.push(end_face(end, &last.last, last.last.tan)?);
    }
    Ok(faces)
}

/// How many pieces a chain has.
fn pieces_of(edge: &EdgeSpec) -> usize {
    match edge {
        EdgeSpec::Chain { degree, ctrl } => ctrl.len().saturating_sub(1) / (*degree).max(1),
        _ => 1,
    }
}

/// The edges across the bead that the legs make at one section: each piece's ends and its edge.
type Ring = Vec<(Vec3, Vec3, EdgeSpec)>;

fn ring_of(tracer: &Tracer<'_>, section: &Section, tol: f64) -> Result<Ring, Refusal> {
    let mut out = Ring::new();
    // (a fused bead has no faces along its legs)
    if !section.root.is_empty() {
        return Ok(out);
    }
    for (part, leg) in [(&tracer.wall, &section.wall), (tracer.seat_of(section.on), &section.seat)] {
        for (k, &face) in leg.faces.iter().enumerate() {
            let (Some(&from), Some(&to)) = (leg.pts.get(k), leg.pts.get(k + 1)) else { return Err(Refusal::Layout("a leg's point is missing")) };
            if from == to {
                continue;
            }
            let surf = part.face(face).surf.ok_or(Refusal::Layout("a leg's face has no surface"))?;
            let edge = leg_edge(&surf, section.r, section.tan, from, to, tol).ok_or(Refusal::Layout("a leg's edge across the bead"))?;
            out.push((from, to, edge));
        }
    }
    Ok(out)
}

/// A flat end of the bead at `section`, looking along `outward`: up the wall leg, across the
/// bead's face, back down the seat leg, or back round the root of a fused one.
fn end_face(ring: &Ring, section: &Section, outward: Vec3) -> Result<FaceSpec, Refusal> {
    if !section.root.is_empty() {
        let line = |w: &[Vec3]| EdgeSpec::Line { a: w[0], b: w[1] };
        let back = section.root.windows(2).rev().map(|w| line(w).reversed());
        return shell::cap(section.face.windows(2).map(line).chain(back).collect(), outward).ok_or(Refusal::Layout("an end has no area"));
    }
    let piece = |from: Vec3, to: Vec3| ring.iter().find(|(a, b, _)| *a == from && *b == to).map(|(.., edge)| edge.clone());
    let mut edges = Vec::new();
    for w in section.wall.pts.windows(2) {
        if w[0] != w[1] {
            edges.push(piece(w[0], w[1]).ok_or(Refusal::Layout("an end's wall leg"))?);
        }
    }
    for w in section.face.windows(2) {
        edges.push(EdgeSpec::Line { a: w[0], b: w[1] });
    }
    for w in section.seat.pts.windows(2).rev() {
        if w[0] != w[1] {
            edges.push(piece(w[0], w[1]).ok_or(Refusal::Layout("an end's seat leg"))?.reversed());
        }
    }
    shell::cap(edges, outward).ok_or(Refusal::Layout("an end has no area"))
}

/// One segment's curves, in as many pieces as keep them on their parts' cylinders within `tol`.
fn fit_segment(tracer: &Tracer<'_>, segment: &Segment, eps: f64, tol: f64) -> Result<Fitted, Refusal> {
    let (first, last) = (&segment.first, &segment.last);
    let sig = first.sig();
    let (t0, t1) = (first.t, last.t);
    // The surfaces each curve lies on: the root on both parts, a leg's point on the faces of the
    // pieces it ends; the points across the bead's face on none.
    let rails = first.rails().len();
    let mut on: Vec<Vec<Surf>> = vec![Vec::new(); rails];
    for (part, leg, wall) in [(&tracer.wall, &first.wall, true), (tracer.seat_of(first.on), &first.seat, false)] {
        for (k, &face) in leg.faces.iter().enumerate() {
            let Some(surf) = part.face(face).surf else { continue };
            for end in [k, k + 1] {
                let rail = if wall { first.wall_rail(end) } else { first.seat_rail(end) };
                if let Some(list) = on.get_mut(rail) {
                    list.push(surf);
                }
            }
        }
    }
    // Pieces to start with: one to 4 mm of chord and to 0.3 rad of the root's turn (the arms of
    // `fair` hold a circle's arc of that turn within its radius over 70 million); more where
    // the curves then stay off their surfaces.
    let long = (last.r - first.r).len();
    let mut n = ((long / 4.0).ceil() as usize).max((segment.turn / 0.3).ceil() as usize).clamp(2, 64);
    if first.shaped.is_some() {
        n = n.max(SHAPED_PIECES);
    }
    loop {
        let mut sections: Vec<Section> = Vec::with_capacity(n + 1);
        for (j, at) in tracer.stations(first.shaped, t0, t1, n).into_iter().enumerate() {
            sections.push(if j == 0 {
                first.clone()
            } else if j == n {
                last.clone()
            } else {
                let section = tracer.section(at).map_err(|flaw| Refusal::Unsteady {
                    at: first.r.into(),
                    why: format!("no section inside a segment, between two that carry a bead less than {COARSE} mm apart: {flaw}"),
                })?;
                if section.sig() != sig {
                    let why = format!("the faces under the legs change and change back between two sections less than {COARSE} mm apart");
                    return Err(Refusal::Unsteady { at: section.r.into(), why });
                }
                section
            });
        }
        let mut rates: Vec<Vec<Vec3>> = Vec::with_capacity(n + 1);
        for (j, section) in sections.iter().enumerate() {
            let side = if j == 0 {
                1
            } else if j == n {
                -1
            } else {
                0
            };
            let why = || format!("a section {RATE_STEP} mm along from one in a segment has other faces under its legs, or none");
            rates.push(rates_at(tracer, section.t, &sig, eps, side).ok_or_else(|| Refusal::Unsteady { at: section.r.into(), why: why() })?);
        }
        let points: Vec<Vec<Vec3>> = sections.iter().map(Section::rails).collect();
        if points.iter().chain(&rates).any(|row| row.len() != rails) {
            return Err(Refusal::Layout("sections of one segment differ"));
        }
        // (Run 5 moved the point where a curve turns back to the middle of its neighbours. The
        // curve turned back all the same, and two flat beads and one concave that had passed the
        // kernel's check with their hook failed it without: taken out again. The note below
        // says what the next try needs to know.)
        let mut chains = Vec::with_capacity(rails);
        let mut worst = 0.0_f64;
        for q in 0..rails {
            let along: Vec<Vec3> = points.iter().filter_map(|row| row.get(q).copied()).collect();
            let rate: Vec<Vec3> = rates.iter().filter_map(|row| row.get(q).copied()).collect();
            // A toe and a curve across the bead's face bound strips; the root and a leg's
            // points short of its toe bound only faces on the parts' own surfaces, but for a leg
            // in rows: a row is ruled as a strip is.
            let rounds = on.get(q).is_some_and(|surfs| surfs.iter().any(Surf::round));
            let (wall_toe, seat_toe) = (first.wall.faces.len(), first.wall.faces.len() + first.seat.faces.len());
            let edge = fair(&along, &rate, rounds || q == wall_toe || q >= seat_toe).ok_or(Refusal::Layout("a curve of fewer than two points"))?;
            // (of a fused bead only the toes bound a face, and that is on no part)
            let fused = !first.root.is_empty();
            for surf in on.get(q).into_iter().flatten().filter(|_| !fused || q == wall_toe || q == seat_toe) {
                // (no face lies on a ball, a cone or a ring itself, so the sewing asks nothing there)
                let eased = fused || surf.round();
                let ease = if eased { (tol / (ROW_CURVE * slack(tracer.legs[0].min(tracer.legs[1])))).min(1.0) } else { 1.0 };
                worst = worst.max(off_surface(&edge, surf) * ease);
            }
            chains.push(edge);
        }
        if worst <= tol {
            let mid = n / 2;
            let (Some(at_mid), Some(mid_rates)) = (sections.get(mid).cloned(), rates.get(mid).cloned()) else {
                return Err(Refusal::Layout("no middle section"));
            };
            // A curve that turns back on itself from one section to the next, or hardly moves
            // along a whole segment, is one the kernel's check may refuse: the notices say which
            // curve and where, for the next round.
            let mut notes = tracer.notes.borrow_mut();
            for q in 0..rails {
                let along: Vec<Vec3> = points.iter().filter_map(|row| row.get(q).copied()).collect();
                let Some(&start) = along.first() else { continue };
                let back = along.windows(3).enumerate().find_map(|(j, w)| {
                    let &[a, b, c] = w else { return None };
                    let (u, v) = (b - a, c - b);
                    (u.len() > 1e-9 && v.len() > 1e-9 && lean(u, v) < 0.0)
                        .then(|| (j, b, u.len(), v.len(), clamped_acos(lean(u, v) / (u.len() * v.len())).to_degrees()))
                });
                if let Some((j, at, before, after, turn)) = back
                    && notes.len() < MOST_NOTES
                {
                    // Where in the segment it turns, how far the curve's point lies from the
                    // root at the three sections there, and what the legs lie on: what the
                    // cause is read from.
                    let reach: Vec<String> = (j..j + 3)
                        .filter_map(|k| {
                            let row = points.get(k)?;
                            Some(format!("{:.4}", (*row.get(q)? - *row.first()?).len()))
                        })
                        .collect();
                    notes.push(format!(
                        "{} turns back on itself near [{:.2}, {:.2}, {:.2}]: {turn:.0} degrees between two pieces {before:.1e} and {after:.1e} mm long, at piece {j} of {n} in a segment {long:.3} mm long; there it lies {} mm from the root; the wall leg is on faces {:?} leaving by {:?}, the seat leg on {:?} leaving by {:?}",
                        first.rail_name(q),
                        at.x,
                        at.y,
                        at.z,
                        reach.join(", "),
                        first.wall.faces,
                        first.wall.exits,
                        first.seat.faces,
                        first.seat.exits
                    ));
                }
                let roams = along.iter().map(|p| (*p - start).len()).fold(0.0, f64::max);
                if q > 0 && roams > 0.0 && roams < 1e-3 && long > 100.0 * roams && notes.len() < MOST_NOTES {
                    notes.push(format!(
                        "{} stays within {roams:.1e} mm of [{:.2}, {:.2}, {:.2}] along {long:.2} mm of the root",
                        first.rail_name(q),
                        start.x,
                        start.y,
                        start.z
                    ));
                }
            }
            return Ok(Fitted { first: first.clone(), last: last.clone(), mid: at_mid, mid_rates, chains });
        }
        if n >= MOST_PIECES {
            return Err(Refusal::Fit(worst));
        }
        // A cubic piece half as long leaves its cylinder a sixteenth as far: as many pieces as
        // that law asks for and a tenth more, never more than twice as many. (Up to round 10 the
        // pieces were doubled each time: a curve that needed 33 got 64, and the kernel's sewing
        // takes 0.09 ms for every piece of every curve, two thirds of its time.)
        n = ((n as f64 * (worst / tol).det_powf(0.25) * 1.1).ceil() as usize).clamp(n + 1, (2 * n).min(MOST_PIECES));
    }
}

/// The rates (with the root's parameter) of a section's points at `t`, from sections a step
/// either side (`side` 0), or two steps inside a segment that starts (1) or ends (-1) at `t`.
/// `None` where a section there has other faces under its legs.
fn rates_at(tracer: &Tracer<'_>, t: f64, sig: &Sig, eps: f64, side: i32) -> Option<Vec<Vec3>> {
    let at = |t: f64| -> Option<Vec<Vec3>> {
        let section = tracer.section(t).ok()?;
        (section.sig() == *sig).then(|| section.rails())
    };
    let central = || -> Option<Vec<Vec3>> {
        let (ahead, behind) = (at(t + eps)?, at(t - eps)?);
        (ahead.len() == behind.len()).then(|| ahead.iter().zip(&behind).map(|(p, m)| (*p - *m) / (2.0 * eps)).collect())
    };
    let inward = |way: f64| -> Option<Vec<Vec3>> {
        let (f0, f1, f2) = (at(t)?, at(t + way * eps)?, at(t + 2.0 * way * eps)?);
        (f0.len() == f1.len() && f1.len() == f2.len())
            .then(|| f0.iter().zip(&f1).zip(&f2).map(|((p0, p1), p2)| (*p1 * 4.0 - *p0 * 3.0 - *p2) * (way / (2.0 * eps))).collect())
    };
    match side {
        0 => central().or_else(|| inward(1.0)).or_else(|| inward(-1.0)),
        1 => inward(1.0),
        _ => inward(-1.0),
    }
}

/// The beads cut off at the outer skin of each of `others` that a point of them lies under:
/// nothing is kept in another part, in its wall or in its hollow. `samples` are points of the
/// beads' curves; `cut_at` takes the places of the parts nothing of them is left in.
fn trimmed(
    mut bodies: Vec<Body>,
    others: &[&Cover],
    samples: &[Vec3],
    roots: &[Vec3],
    notices: &mut Vec<String>,
    cut_at: &mut Vec<usize>,
) -> Vec<Body> {
    // Whether a piece a cut leaves is of the bead: a point of the root lies in its box, a hair
    // to spare. (A bead that ran on past its root's end through a thin part comes out on that
    // part's far side: that piece is left out.)
    // shortcut: by the piece's box, so a far piece whose box reaches back over the root stays;
    // ask the kernel which piece holds the root if such a piece ever shows.
    let of_bead = |piece: &Body| match piece.exact_bounds() {
        Ok(bb) => roots.iter().any(|p| {
            let within = |x: f64, lo: f64, hi: f64| x > lo - UNDER && x < hi + UNDER;
            within(p.x, bb.min.x, bb.max.x) && within(p.y, bb.min.y, bb.max.y) && within(p.z, bb.min.z, bb.max.z)
        }),
        Err(_) => true,
    };
    // Every part is asked about before any cut is made: a bead that lies wholly in the last of
    // them needs no cut at the others. (Up to round 12 root 04 was cut first and then left out.)
    let mut cutters: Vec<(usize, &Body)> = Vec::new();
    for (i, cover) in others.iter().enumerate() {
        // The points that may lie in the part at all, by where it is and by the faces the whole
        // of it lies under: most roots have none in most parts, and the kernel is not asked.
        // The deepest by those faces first.
        let mut near: Vec<(f64, Vec3)> = samples.iter().copied().filter(|p| cover.may_hold(*p)).map(|p| (cover.depth(p), p)).collect();
        if near.is_empty() {
            continue;
        }
        near.sort_by(|a, b| b.0.total_cmp(&a.0));
        let near: Vec<Vec3> = near.into_iter().map(|(_, p)| p).collect();
        // The part with its hollow closed; where that cannot be made, the part as it is (its
        // wall still cuts the bead, what lies in its hollow stays, and the notice says so; the
        // kernel's own words are not told: `Cover::prepare` gives them to a probe).
        let skin = match cover.skin() {
            Ok(skin) => skin,
            Err(_) => {
                notices.push(format!("{HOLLOW_LEFT} of part {i}"));
                &cover.body
            }
        };
        // Whether each of `points` lies under the skin, deeper than on it.
        let deep = |points: &[Vec3]| -> Option<Vec<bool>> {
            let classes = skin.classify_points(points).ok()?;
            let inside: Vec<(usize, Vec3)> = points
                .iter()
                .copied()
                .enumerate()
                .zip(classes)
                .filter_map(|((k, p), class)| (class == PointClass::Inside).then_some((k, p)))
                .collect();
            let on_skin = skin.points_within_faces(&inside.iter().map(|(_, p)| *p).collect::<Vec<Vec3>>(), UNDER).ok()?;
            let mut out = vec![false; points.len()];
            for ((k, _), on) in inside.iter().zip(on_skin) {
                if let Some(slot) = out.get_mut(*k) {
                    *slot = !on;
                }
            }
            Some(out)
        };
        // Most are told by formula from one of them. The kernel is asked about the rest a few points
        // at a time, the deepest first: one deep point tells
        // that the bead is cut, and only a bead whose every point may lie in the part is asked
        // about to the last one. (Round 11 asked it about every point of a bead near a part at
        // once: a third of the cutting's time.)
        let told = cover.deep(&near);
        let open: Vec<Vec3> = near.iter().zip(&told).filter(|(_, told)| told.is_none()).map(|(p, _)| *p).collect();
        let (mut asked, mut enters) = (0usize, told.contains(&Some(true)));
        let mut whole = near.len() == samples.len() && !told.contains(&Some(false));
        for batch in [8, 64, usize::MAX] {
            if enters && !whole {
                break;
            }
            let Some(points) = open.get(asked..open.len().min(asked.saturating_add(batch))).filter(|points| !points.is_empty()) else { break };
            let Some(found) = deep(points) else {
                whole = false;
                break;
            };
            asked += points.len();
            enters |= found.iter().any(|d| *d);
            whole &= found.iter().all(|d| *d);
        }
        if !enters {
            continue;
        }
        // Every point of the bead deep in the part: nothing of it is left, and no cut is made.
        if whole {
            notices.push(format!("the bead lies wholly in part {i} and is left out"));
            return Vec::new();
        }
        cutters.push((i, skin));
    }
    for (i, skin) in cutters {
        let mut kept = Vec::new();
        let mut cut_any = false;
        let mut everywhere = true;
        for bead in bodies {
            let cutting = Instant::now();
            let made = solidcraft_kernel::boolean(&bead, skin, BoolOp::Cut);
            save_slow_cut(&bead, skin, cutting.elapsed().as_secs_f64() * 1e3);
            match made {
                Ok(Some(cut)) => {
                    cut_any = true;
                    match cut.lumps() {
                        // (Where no piece is told to be the bead's, every piece stays.)
                        Ok(lumps) if lumps.len() > 1 && !roots.is_empty() && lumps.iter().any(of_bead) => {
                            kept.extend(lumps.into_iter().filter(of_bead))
                        }
                        Ok(lumps) if lumps.len() > 1 => kept.extend(lumps),
                        _ => kept.push(cut),
                    }
                }
                Ok(None) => notices.push(format!("a stretch lies wholly in part {i} and is left out")),
                Err(e) => {
                    everywhere = false;
                    notices.push(format!("not cut at part {i}: {}", e.to_string().lines().next().unwrap_or("")));
                    kept.push(bead);
                }
            }
        }
        bodies = kept;
        if everywhere && others.get(i).is_some_and(|cover| cover.fills()) {
            cut_at.push(i);
        }
        if cut_any {
            notices.push(format!("cut off at the outer skin of part {i}"));
        }
    }
    bodies
}
