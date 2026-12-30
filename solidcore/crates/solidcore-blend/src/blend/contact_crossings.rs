//! (not upstream) A round's edge split where its ball's contact crosses a tangent seam of the
//! faces it rolls on, so that each piece rolls on one face on each side.
//!
//! Upstream: none. A round whose contact line runs from one face onto the next across a seam
//! where the two meet tangentially (a loft held as two pieces; a wall running on into a curved
//! face) needs a change of support partway along its edge. Rossignac and Requicha [37] (in
//! `docs/generic-blend.md`) define the rolling ball's centre as a point of the boundary of the
//! union of the supports' offsets: across a seam where the two faces are tangent, their offsets
//! are tangent too, and the ball touching the seam's line touches both faces there with one
//! normal. The section through that point is one ball on either support, so the edge split
//! there gives two rounds, each on one face of each side, that meet on that one section, the
//! Join of `docs/generic-blend.md` §3.2. Choi and Ju [6] march the same ball across patches by
//! switching the patch where the contact leaves it; here the switch is found before the session
//! (a vertex on the edge, no geometry changed), so each round rolls over its faces whole
//! (`session/tangent_rollover.rs`).
//!
//! The ball is solved at each station of the edge as Choi and Ju solve it, by Newton's method on
//! the faces' tangent planes: the centre in the plane through the edge's point square to it, its
//! distance from each side's contact the radius, each contact the foot of the centre on the
//! nearest face of that side that holds it. A side's faces are the face of the edge, the faces
//! across its edges that a round rolls over (tangent within the roll-over's angle,
//! [`ROLL_TANGENCY_DEG`], or across a crease turning less than half the round's own turn: a
//! side's contact normal stays on its side of the plane halving that turn, where the ball's centre
//! is), and those across their seams that are tangent within the Join's budget
//! (`blend_corner::join_within_xsect_tolerance_deg`): only those last seams are split at, and
//! only where the two faces' normals at the contact where it crosses are within that budget
//! too (the seam's tangency is tested at one parameter of it; its turn may vary along it). A
//! face both sides reach is the side's that reaches it across fewer edges ([`keep_apart`]), and
//! a face whose box is too far from the ball's centre to hold a nearer foot than one found is not
//! evaluated ([`nearest_contact`]): rounds made before join their faces tangentially, and their
//! seams may lead right round the body. A
//! contact that changes face across any other edge (a sliver turned a quarter of a degree off
//! the face beyond) is no seam the ball crosses exactly, and the edge is left whole.
//!
//! The pieces are built in a session of their own (`FilletSession::set_seam_split`, the ops
//! blend's pass again after a first pass that does not build): only that session's roll-over
//! and corners take a piece's end on the seam (`FilletSolver::seam_split`), so every other
//! round, and Move/Offset Faces' put-back, rolls over and builds its corners as before.
//! Where a contact lies past a crease steeper than the roll-over's angle, that session takes that
//! crease, and only it, as tangent up to its turn, measured as the roll-over's tangency test
//! measures it ([`SeamSplit::rolled_creases`], `Kernel::rolled_creases`): every other crease of
//! the round's faces (a wall's own crease at a corner of the round) stays a crease. The
//! corners at the rolled rails' ends ask the same test, and take the same creases as tangent.
//!
//! | Rust                       | What                                                         |
//! |----------------------------|--------------------------------------------------------------|
//! | [`contact_crossings`]      | the edge parameters where a contact crosses such a seam      |
//! | [`split_at_contact_crossings`] | each edge split at its crossings, the pieces in order    |
//! | [`split_at_junction_crossings`] | the same, at those by the edges' junctions too          |
//!
//! Deviations: none of upstream's; no recursion (the bisection and the Newton steps are
//! bounded loops, [`BISECTIONS`] and [`NEWTON_STEPS`]).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::PoisonError;

use crate::curve::curve::Curve;
use crate::error::EntityRef;
use crate::error::Result;
use crate::geom::content::ContentId;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::object::ObjectRef;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, EFF_ZERO};
use crate::query::api_queries::{face_normal_at_uv, whole_face_box};
use crate::query::face::{key_of_faces, FacesKey};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::{edge, Brep, EdgeId, FaceId, FaceuseId};

/// The roll-over's angle (degrees): a face across an edge of the round's face tangent to it
/// within this is one the round may roll onto (the solvers' tangency tolerance,
/// `FilletSolver::tangency_tolerance`, 10 degrees by default).
pub const ROLL_TANGENCY_DEG: f64 = 10.0;

/// Stations along an edge at which the ball is solved before any crossing is bisected.
const STATIONS: u32 = 64;

/// Halvings of a station interval holding a crossing.
const BISECTIONS: u32 = 48;

/// The most half a round's own turn can be (radians): [`crease_turn`] is at most a right angle.
const HALF_OWN_MOST: f64 = core::f64::consts::FRAC_PI_4;

/// Newton steps of one ball solve.
const NEWTON_STEPS: u32 = 40;

/// Cap on kept balls ([`Balls`]); cleared on overflow so memory stays bounded.
const MOST_BALLS: usize = 1 << 16;

/// The faces a side's contact may lie on, and which of their edges are seams the ball crosses
/// exactly (tangent within the Join budget).
struct Side {
    faces: Vec<FaceId>,
    /// For each of `faces`, how far it is from the edge's own face (0): two for each edge it was
    /// reached across, and one more where the first of them is no seam.
    steps: Vec<u32>,
    /// For each of `faces`, the box no point of it is outside ([`whole_face_box`]), `None` where
    /// it is not found; empty until [`Side::find_boxes`].
    boxes: Vec<Option<Extent3d>>,
    seams: Vec<(EdgeId, [FaceId; 2])>,
    /// The creases of the round's face steeper than [`ROLL_TANGENCY_DEG`] a contact may lie
    /// past: each edge, a face past it (the face across it, or one reached from that across
    /// seams) and its turn (radians, [`crease_turn`]).
    creases: Vec<(EdgeId, FaceId, f64)>,
}

/// Some of a face's edges, in its order, each with the face across it.
type AcrossSeams = Rc<[(EdgeId, FaceId)]>;

/// What lies across the edges of the faces the rounds roll on, each face's edges measured once:
/// every round along a face asks the same of all its edges, so a flat face with `n` rounded
/// edges takes `n` measures, not `n` squared. Holds for one body while it is not edited.
#[derive(Default)]
struct Neighbours {
    /// For each face, in its edges' order, what a contact on it may roll on to
    /// ([`Neighbours::rolls`]).
    rolls: BTreeMap<FaceId, Rc<[Across]>>,
    /// For each face and Join budget (degrees, as its bits), in its edges' order, the seams
    /// tangent within the budget with the face across each.
    seams: BTreeMap<(FaceId, u64), AcrossSeams>,
}

/// A face across an edge that a contact may roll on to.
struct Across {
    edge: EdgeId,
    beyond: FaceId,
    /// The crease's turn (radians), `None` where the two are tangent within
    /// [`ROLL_TANGENCY_DEG`].
    crease: Option<f64>,
}

impl Neighbours {
    /// The faces across `face`'s edges tangent to it within [`ROLL_TANGENCY_DEG`], or across a
    /// crease turning less than [`HALF_OWN_MOST`], the most half a round's own turn can be.
    ///
    /// # Errors
    /// Those of the topology queries and the tangency tests.
    fn rolls(&mut self, k: &Kernel, b: &mut Brep, face: FaceId) -> Result<Rc<[Across]>> {
        if let Some(known) = self.rolls.get(&face) {
            return Ok(Rc::clone(known));
        }
        let mut found = Vec::new();
        for edge in crate::topology::face::p4::edges(b, face, None, false, None)? {
            if let Some(beyond) = tangent_beyond(k, b, edge, face, ROLL_TANGENCY_DEG)? {
                found.push(Across {
                    edge,
                    beyond,
                    crease: None,
                });
            } else if let Some((beyond, turn)) = crease_beyond(k, b, edge, face)? {
                found.push(Across {
                    edge,
                    beyond,
                    crease: Some(turn),
                });
            }
        }
        let found: Rc<[Across]> = found.into();
        self.rolls.insert(face, Rc::clone(&found));
        Ok(found)
    }

    /// The edges of `face` tangent within `budget_deg`, each with the face across it.
    ///
    /// # Errors
    /// Those of the topology queries and the tangency tests.
    fn seams(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        face: FaceId,
        budget_deg: f64,
    ) -> Result<AcrossSeams> {
        let key = (face, budget_deg.to_bits());
        if let Some(known) = self.seams.get(&key) {
            return Ok(Rc::clone(known));
        }
        let mut found = Vec::new();
        for g in crate::topology::face::p4::edges(b, face, None, false, None)? {
            if let Some(beyond) = tangent_beyond(k, b, g, face, budget_deg)? {
                found.push((g, beyond));
            }
        }
        let found: Rc<[(EdgeId, FaceId)]> = found.into();
        self.seams.insert(key, Rc::clone(&found));
        Ok(found)
    }
}

impl Side {
    /// Finds the faces' boxes ([`Side::boxes`]).
    ///
    /// # Errors
    /// A cancellation; any other error leaves that face without a box.
    fn find_boxes(&mut self, k: &Kernel, b: &Brep) -> Result<()> {
        self.boxes.clear();
        for &f in &self.faces {
            self.boxes.push(match whole_face_box(k, b, f) {
                Ok(x) => Some(x),
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => None,
            });
        }
        Ok(())
    }
}

/// Takes from each side the faces the other reaches across fewer edges ([`Side::steps`]; its own
/// face in none): where the sides' seams lead round the body to each other's faces, a face is on
/// the side of the edge it is nearer to. One reached across as many from both stays on both,
/// unless the edge itself is `smooth` (it turns by less than [`ROLL_TANGENCY_DEG`]): then one side
/// can reach across a crease of that same turn what the other reaches across seams alone, and
/// both contacts could be the one point on it. It is then the side's that crosses seams alone.
fn keep_apart(sides: &mut [Side; 2], smooth: bool) {
    let [s0, s1] = sides;
    let reach = |s: &Side| -> Vec<(FaceId, u32)> {
        s.faces
            .iter()
            .copied()
            .zip(s.steps.iter().map(|&n| if smooth { n } else { n / 2 }))
            .collect()
    };
    let (r0, r1) = (reach(s0), reach(s1));
    let kept = |mine: &[(FaceId, u32)], other: &[(FaceId, u32)]| -> (Vec<FaceId>, Vec<u32>) {
        mine.iter()
            .filter(|&&(f, n)| !other.iter().any(|&(g, m)| g == f && m < n))
            .copied()
            .unzip()
    };
    (s0.faces, s0.steps) = kept(&r0, &r1);
    (s1.faces, s1.steps) = kept(&r1, &r0);
}

/// A round's edges split at their contact crossings ([`split_at_contact_crossings`]).
pub struct SeamSplit {
    /// Each edge's pieces, in the order of its parameter (the edge alone where it is not split).
    pub pieces: Vec<Vec<EdgeId>>,
    /// The creases steeper than [`ROLL_TANGENCY_DEG`] between a round's face and a face across
    /// one of its edges that a contact of the ball lies on, over all the edges, split or not:
    /// each edge with its turn (radians, as the roll-over's tangency test measures it). The
    /// pieces roll over them, which the roll-over takes as tangent while the pass runs
    /// (`Kernel::rolled_creases`); empty where no contact lies past such a crease.
    pub rolled_creases: Vec<(EdgeId, f64)>,
}

/// Where a round's ball leaves the faces of its edges ([`rolled_faces`]).
#[derive(Default)]
pub struct Rolled {
    /// The faces beyond the edges' own that its contacts lie on.
    pub onto: Vec<RolledFace>,
    /// The edges' own faces meanwhile: the contacts on the one still rolled on, and the edges'
    /// own points for the one rolled off.
    pub beside: Vec<RolledFace>,
}

/// A face that a round's contacts lie on, and where.
pub struct RolledFace {
    /// The face.
    pub face: FaceId,
    /// How far the ball reaches from a contact (its radius, the largest where rounds differ).
    pub reach: f64,
    /// The contacts at each two neighbouring stations of an edge that both lie on the face, and
    /// a contact there with no neighbour on it as two equal points.
    pub contacts: Vec<[Point3; 2]>,
}

/// Where a side's contact crosses a seam: the edge's parameter there, and the faces the contact
/// crosses from and to.
type Crossing = (f64, FaceId, FaceId);

/// A crease a contact lies past: its edge and its turn (radians).
type RolledCrease = (EdgeId, f64);

/// One contact of a solved ball: its face and point.
#[derive(Clone, Copy)]
struct Contact {
    face: FaceId,
    point: Point3,
}

/// The parameters along `e` (ascending, strictly inside its interval) where the contact of a
/// ball of radius `radius` rolling along `e` crosses, on either side, a seam between two of that
/// side's faces tangent within the Join budget, and only such seams: `None` where the ball is
/// not solved at some station, or a contact changes face across any other edge; empty where
/// no contact crosses a seam.
///
/// # Errors
/// Those of the topology queries, the tangency tests, the evaluations, drops and
/// classifications.
pub fn contact_crossings(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    radius: f64,
) -> Result<Option<Vec<f64>>> {
    let (crossings, _) = crossings_and_roll(k, b, e, radius, &mut Neighbours::default())?;
    Ok(crossings.map(|found| found.into_iter().map(|(t, _, _)| t).collect()))
}

/// [`contact_crossings`] with the creases its contacts lie past ([`SeamSplit::rolled_creases`]).
///
/// # Errors
/// As [`contact_crossings`].
fn crossings_and_roll(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    radius: f64,
    neighbours: &mut Neighbours,
) -> Result<(Option<Vec<Crossing>>, Vec<RolledCrease>)> {
    let walk = match rolling(k, b, e, radius, neighbours)? {
        Rolling::Undecided => return Ok((None, Vec::new())),
        Rolling::NoSeam => return Ok((Some(Vec::new()), Vec::new())),
        Rolling::Along(walk) => walk,
    };
    let Walk {
        curve,
        ivl,
        sides,
        budget_deg,
        ..
    } = &*walk;
    let (t0, t1) = (ivl.min(), ivl.max());
    let ball = |b: &mut Brep, t: f64| walk.ball(k, b, t);
    let mut out = Vec::new();
    let mut rolled: Vec<(EdgeId, f64)> = Vec::new();
    let mut previous: Option<(f64, [Contact; 2])> = None;
    // whether the ball touched both sides at stations before, and no longer does
    let mut past_the_faces = false;
    for i in 0..=STATIONS {
        let t = ivl.evaluate(f64::from(i) / f64::from(STATIONS));
        // at the edge's ends a contact may lie past the sides' faces, where the body ends on a
        // face that leans over them: the ball is followed where it touches both
        let contacts = match walk.at(k, b, t)? {
            Ball::Touches(contacts) => contacts,
            Ball::PastTheFaces => {
                past_the_faces = previous.is_some();
                continue;
            }
            Ball::Unsolved => return Ok((None, rolled)),
        };
        if past_the_faces {
            return Ok((None, rolled));
        }
        // a contact on a face across a crease steeper than the default roll-over angle: the
        // pieces roll over that crease
        for (side, contact) in sides.iter().zip(&contacts) {
            for &(g, face, turn) in &side.creases {
                if face == contact.face && !rolled.iter().any(|&(h, _)| h == g) {
                    rolled.push((g, turn));
                }
            }
        }
        if let Some((tp, before)) = previous {
            for (rail, (side, (was, now))) in sides
                .iter()
                .zip(before.iter().zip(contacts.iter()))
                .enumerate()
            {
                // the contact may cross more than one face between two stations, each at a seam
                let (mut from, mut start) = (was.face, tp);
                for _ in 0..side.faces.len() {
                    if from == now.face {
                        break;
                    }
                    // the crossing: the last parameter whose contact is still on that face, and
                    // the face it is on next
                    let (mut lo, mut hi, mut next) = (start, t, now.face);
                    for _ in 0..BISECTIONS {
                        let mid = 0.5 * (lo + hi);
                        let Some(at) = ball(b, mid)? else {
                            return Ok((None, rolled));
                        };
                        match at.get(rail).map(|c| c.face) {
                            Some(on) if on != from => (hi, next) = (mid, on),
                            _ => lo = mid,
                        }
                    }
                    // a face holds a contact up to the tolerance past its edge: the crossing is
                    // where the contact is on the seam
                    let shared: Vec<EdgeId> = side
                        .seams
                        .iter()
                        .filter(|(_, fs)| fs.contains(&from) && fs.contains(&next))
                        .map(|&(g, _)| g)
                        .collect();
                    if shared.is_empty() {
                        return Ok((None, rolled));
                    }
                    let left = hi;
                    if let Some(on) = crossing_on_seam(k, b, &ball, rail, &shared, (start, t))? {
                        (lo, hi) = (on, on);
                    }
                    // the seam's turn where the contact crosses it, not only where the tangency
                    // test samples it: the two faces' normals at the last contact on the earlier
                    // face, within the Join's budget
                    if !seam_within_budget_at(k, b, &ball, lo, rail, from, next, *budget_deg)? {
                        return Ok((None, rolled));
                    }
                    out.push((0.5 * (lo + hi), from, next));
                    (from, start) = (next, left);
                }
                if from != now.face {
                    return Ok((None, rolled));
                }
            }
        }
        previous = Some((t, contacts));
    }
    if previous.is_none() {
        return Ok((None, rolled));
    }
    // a crossing within the tolerance of an end is the end's own section, and so is one so near
    // it that the piece up to it could not be proved on its face
    let speed = curve
        .evaluate(k, 0.5 * (t0 + t1), 1, true, false)?
        .get(1)
        .map_or(1.0, |d| d.length().max(EFF_ZERO));
    let tol = b.tolerance().max(1e-7) / speed;
    let fit = 4.0 * edge::tolerance(b, e)?;
    let mut apart = Vec::new();
    for (t, was, now) in out {
        // the piece at the start lies on the face crossed from, the one at the end on the other
        let (near, on) = if t - t0 <= t1 - t {
            (t - t0, was)
        } else {
            (t1 - t, now)
        };
        let least = shortest_piece(fit + 2.0 * face_zone(b, on)?) / speed;
        if near > tol && near > least {
            apart.push((t, was, now));
        }
    }
    let mut out = apart;
    out.sort_by(|a, c| a.0.total_cmp(&c.0));
    out.dedup_by(|a, c| (a.0 - c.0).abs() <= tol);
    Ok((Some(out), rolled))
}

/// A ball rolled along an edge between its two faces, and on over the smooth edges beside them.
struct Walk {
    curve: Curve,
    /// The edge's interval on `curve`.
    ivl: Extent1d,
    /// The edge's own faces.
    faces: [FaceId; 2],
    /// What the ball may roll on to on each side.
    sides: [Side; 2],
    radius: f64,
    convex: bool,
    /// How far, in degrees, a seam may turn within the Join's budget.
    budget_deg: f64,
    /// The key of what a ball along the edge is solved from ([`roll_key`]).
    key: RefCell<Option<FacesKey>>,
}

/// The balls found, by what they were solved from ([`Walk::key`]) and the bits of the edge's
/// parameter. A refused round is tried again in several ways, each of which asks two or three
/// times where its ball rolls, mostly on the body as it was (tangency-labs/solidcraft#44970).
type Balls = HashMap<(ContentId, u64), Ball>;

/// `f` on the balls `k` holds, made empty where it holds none yet: the kernel's own layer cannot
/// name them.
fn with_balls<R>(k: &Kernel, f: impl FnOnce(&mut Balls) -> R) -> R {
    let mut slot = k
        .caches
        .ball_memo
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut fresh = Balls::new();
    let balls = slot
        .get_or_insert_with(|| Box::new(Balls::new()))
        .downcast_mut::<Balls>()
        .unwrap_or(&mut fresh);
    f(balls)
}

/// The key of everything [`ball_at`] reads of a ball of radius `radius` along `curve` on `sides`
/// but the parameter; `None` where nothing is kept.
fn roll_key(
    k: &Kernel,
    b: &Brep,
    curve: &Curve,
    radius: f64,
    convex: bool,
    sides: &[Side; 2],
) -> Option<FacesKey> {
    let [s0, s1] = sides;
    let first = f64::from(u32::try_from(s0.faces.len()).ok()?);
    let faces: Option<Vec<(FaceId, FaceuseId)>> = s0
        .faces
        .iter()
        .chain(&s1.faces)
        .map(|&f| Some((f, void_faceuse(b, f).ok()??)))
        .collect();
    let numbers = [radius, f64::from(u8::from(convex)), first];
    key_of_faces(k, b, faces?, curve, &numbers)
}

impl Walk {
    /// [`roll_key`] for the body as it is now.
    fn key_now(&self, k: &Kernel, b: &Brep) -> Option<FacesKey> {
        roll_key(k, b, &self.curve, self.radius, self.convex, &self.sides)
    }

    /// The key kept, where it still is the body's ([`FacesKey::of`]).
    fn key_kept(&self, k: &Kernel, b: &Brep) -> Option<ContentId> {
        let key = self.key.borrow();
        key.as_ref()?.of(b, || self.key_now(k, b))
    }

    /// The key for the body as it is: taken anew where a ball solved since made a trim of one of
    /// the faces.
    fn key(&self, k: &Kernel, b: &Brep) -> Option<ContentId> {
        self.key_kept(k, b).or_else(|| {
            let mut key = self.key.borrow_mut();
            // (none before: a face or the edge has no digest)
            key.as_ref()?;
            *key = self.key_now(k, b);
            key.as_ref().map(FacesKey::id)
        })
    }

    /// The ball at parameter `t` ([`ball_at`]), solved once for the faces as they are. One whose
    /// solve writes to the body is not kept, so taking a kept one leaves nothing undone.
    fn at(&self, k: &Kernel, b: &mut Brep, t: f64) -> Result<Ball> {
        let key = self.key(k, b).map(|key| (key, t.to_bits()));
        if let Some(ball) = key.and_then(|key| with_balls(k, |balls| balls.get(&key).copied())) {
            return Ok(ball);
        }
        k.work_counters.add_ball_solved();
        let ball = ball_at(k, b, &self.curve, t, self.radius, self.convex, &self.sides)?;
        let untouched = self.key_kept(k, b);
        // (a drop can take a stop for a failure of its own)
        if let Some(key) = key.filter(|&(key, _)| untouched == Some(key) && !k.is_cancelled()) {
            with_balls(k, |balls| {
                if balls.len() >= MOST_BALLS {
                    balls.clear();
                }
                balls.insert(key, ball);
            });
        }
        Ok(ball)
    }

    /// The ball's two contacts at parameter `t` ([`Walk::at`]).
    fn ball(&self, k: &Kernel, b: &mut Brep, t: f64) -> Result<Option<[Contact; 2]>> {
        Ok(match self.at(k, b, t)? {
            Ball::Touches(contacts) => Some(contacts),
            Ball::PastTheFaces | Ball::Unsolved => None,
        })
    }

    /// The edge's point at parameter `t`.
    fn edge_point(&self, k: &Kernel, t: f64) -> Result<Option<Point3>> {
        let at = self.curve.evaluate(k, t, 0, true, false)?;
        Ok(at.first().copied())
    }
}

/// What [`rolling`] finds of an edge.
enum Rolling {
    /// No ball to roll: the radius, the edge's faces or its curve do not give one.
    Undecided,
    /// No smooth edge beside the edge's faces to roll over.
    NoSeam,
    Along(Box<Walk>),
}

/// The ball of radius `radius` to roll along edge `e`.
///
/// # Errors
/// As [`contact_crossings`].
fn rolling(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    radius: f64,
    neighbours: &mut Neighbours,
) -> Result<Rolling> {
    if !(radius.is_finite() && radius > 0.0) {
        return Ok(Rolling::Undecided);
    }
    let faces = edge::faces(b, e, None)?;
    let &[f0, f1] = faces.as_slice() else {
        return Ok(Rolling::Undecided);
    };
    let budget_deg = crate::blend::blend_corner::join_within_xsect_tolerance_deg(
        radius,
        crate::topology::vertex::corner::xsect_tol_3d_of_brep(k, b),
        ROLL_TANGENCY_DEG,
    );
    let mut sides = [
        side_of(k, b, e, f0, budget_deg, neighbours)?,
        side_of(k, b, e, f1, budget_deg, neighbours)?,
    ];
    if sides
        .iter()
        .all(|s| s.seams.is_empty() && s.creases.is_empty())
    {
        return Ok(Rolling::NoSeam);
    }
    let smooth = tangent_beyond(k, b, e, f0, ROLL_TANGENCY_DEG)?.is_some();
    keep_apart(&mut sides, smooth);
    for side in &mut sides {
        side.find_boxes(k, b)?;
    }
    let convex = !crate::blend::fillet_solver::p5::is_concave_edge(k, b, e)?;
    let Some(curve) = edge::evaluation_curve(b, e)? else {
        return Ok(Rolling::Undecided);
    };
    let ivl = edge::interval(b, e)?;
    if !(ivl.min().is_finite() && ivl.max().is_finite() && ivl.min() < ivl.max()) {
        return Ok(Rolling::Undecided);
    }
    let key = RefCell::new(roll_key(k, b, &curve, radius, convex, &sides));
    Ok(Rolling::Along(Box::new(Walk {
        curve,
        ivl,
        faces: [f0, f1],
        sides,
        radius,
        convex,
        budget_deg,
        key,
    })))
}

/// The faces beyond the own ones of the edges `edges` that the contacts of a ball rolled along
/// each, at the edge's radius of `radii`, lie on, at the stations where the ball is found, and
/// where the edges' own faces lie there.
///
/// # Errors
/// As [`contact_crossings`].
pub fn rolled_faces(k: &Kernel, b: &mut Brep, edges: &[EdgeId], radii: &[f64]) -> Result<Rolled> {
    let mut neighbours = Neighbours::default();
    let mut rolled = Rolled::default();
    for (&e, &radius) in edges.iter().zip(radii) {
        let Rolling::Along(walk) = rolling(k, b, e, radius, &mut neighbours)? else {
            continue;
        };
        // where the ball touched at the last station, and its points on the edge's own faces if
        // it was off one of them
        let mut previous: Option<([Contact; 2], Option<[Point3; 2]>)> = None;
        for i in 0..=STATIONS {
            let t = walk.ivl.evaluate(f64::from(i) / f64::from(STATIONS));
            let Some(contacts) = walk.ball(k, b, t)? else {
                previous = None;
                continue;
            };
            let off = contacts.iter().any(|c| !walk.faces.contains(&c.face));
            let edge = if off { walk.edge_point(k, t)? } else { None };
            let mut own = None;
            if let Some(edge) = edge {
                let [c0, c1] = &contacts;
                let [f0, f1] = walk.faces;
                let on = |c: &Contact, f: FaceId| if c.face == f { c.point } else { edge };
                let points = [on(c0, f0), on(c1, f1)];
                let before = previous
                    .as_ref()
                    .and_then(|(_, own)| *own)
                    .unwrap_or(points);
                for (face, (was, now)) in walk.faces.into_iter().zip(before.into_iter().zip(points))
                {
                    note_rolled(&mut rolled.beside, face, radius, [was, now]);
                }
                own = Some(points);
            }
            for (rail, c) in contacts.iter().enumerate() {
                if walk.faces.contains(&c.face) {
                    continue;
                }
                let was = previous
                    .as_ref()
                    .and_then(|(before, _)| before.get(rail))
                    .filter(|was| was.face == c.face)
                    .map_or(c.point, |was| was.point);
                note_rolled(&mut rolled.onto, c.face, radius, [was, c.point]);
            }
            previous = Some((contacts, own));
        }
    }
    Ok(rolled)
}

/// Adds the contacts `on` of a ball of radius `radius` on `face` to `rolled`.
fn note_rolled(rolled: &mut Vec<RolledFace>, face: FaceId, radius: f64, on: [Point3; 2]) {
    if let Some(known) = rolled.iter_mut().find(|r| r.face == face) {
        known.reach = known.reach.max(radius);
        known.contacts.push(on);
    } else {
        rolled.push(RolledFace {
            face,
            reach: radius,
            contacts: vec![on],
        });
    }
}

/// The parameter within `span` at which rail `rail`'s contact of the ball `ball` is on the one of
/// the edges `seams` it passes: where its offset from the seam, square to it, turns round. `None`
/// where a ball or a nearest point is not found, or the contact is on the same side of the seam at
/// both ends of `span`.
///
/// # Errors
/// Those of the ball, the drops and the evaluations.
fn crossing_on_seam(
    k: &Kernel,
    b: &mut Brep,
    ball: &impl Fn(&mut Brep, f64) -> Result<Option<[Contact; 2]>>,
    rail: usize,
    seams: &[EdgeId],
    span: (f64, f64),
) -> Result<Option<f64>> {
    let (mut lo, mut hi) = span;
    let contact = |b: &mut Brep, t: f64| -> Result<Option<Point3>> {
        Ok(ball(b, t)?.and_then(|at| at.get(rail).map(|c| c.point)))
    };
    let (Some(first), Some(last)) = (contact(b, lo)?, contact(b, hi)?) else {
        return Ok(None);
    };
    for &seam in seams {
        let Some(before) = offset_from_edge(k, b, seam, first)? else {
            continue;
        };
        let Some(after) = offset_from_edge(k, b, seam, last)? else {
            continue;
        };
        if before.dot(after) >= 0.0 {
            continue;
        }
        for _ in 0..BISECTIONS {
            let mid = 0.5 * (lo + hi);
            let Some(p) = contact(b, mid)? else {
                return Ok(None);
            };
            let Some(offset) = offset_from_edge(k, b, seam, p)? else {
                return Ok(None);
            };
            if offset.dot(before) > 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        return Ok(Some(0.5 * (lo + hi)));
    }
    Ok(None)
}

/// The offset of `p` from its nearest point on edge `e`, square to the edge there; `None` where
/// the drop fails, the edge has no direction there, or `p` lies past an end of the edge.
///
/// # Errors
/// Those of the drop and the evaluation.
fn offset_from_edge(k: &Kernel, b: &Brep, e: EdgeId, p: Point3) -> Result<Option<Vec3>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let near = curve.drop_point(
        k,
        &edge::interval(b, e)?,
        p,
        None,
        crate::math::BIG_DOUBLE,
        None,
        crate::geom::global_solver::SolverOperation::Minimize,
    )?;
    if !near.success {
        return Ok(None);
    }
    let at = curve.evaluate(k, near.parameter, 1, true, false)?;
    let (Some(&q), Some(&d)) = (at.first(), at.get(1)) else {
        return Ok(None);
    };
    let Ok(along) = d.unitize() else {
        return Ok(None);
    };
    // only past an end does the nearest point leave an offset along the edge
    let offset = p - q;
    let past = offset.dot(along);
    if past.abs() > b.tolerance() {
        return Ok(None);
    }
    Ok(Some(offset - along * past))
}

/// How far, in gaps, a piece's rail must come clear of the face it ends on before the rest of it
/// is held off that face, in the proof that the rail lies on its own face
/// (`fillet_executive::session::tangent_rollover`, `end_inset_clear_of`).
pub(crate) const END_CLEARANCE: f64 = 1.5;

/// The part of a piece's rail, from its end, that proof looks for that clearance in.
pub(crate) const END_STUB: f64 = 0.9;

/// The length a piece of a split edge must exceed for its rails to be provable on their faces, at
/// the gap `gap` the proof holds them off the faces beside (the round's fit and twice the zone of
/// the face's edges): a rail no longer than this cannot be [`END_CLEARANCE`] gaps from its end
/// within [`END_STUB`] of its length. A ball that crosses a seam nearer an edge's end than this
/// is still within the section the blends share there: over that length the seam's faces, tangent
/// within the Join's budget, stand apart by far less than the fit.
fn shortest_piece(gap: f64) -> f64 {
    END_CLEARANCE * gap / END_STUB
}

/// The largest tolerance of `face`'s edges, at least the body's: how far an edge's curve may lie
/// from it.
///
/// # Errors
/// The kernel's, reading the topology.
fn face_zone(b: &Brep, face: FaceId) -> Result<f64> {
    let mut zone = b.tolerance();
    for g in crate::topology::face::p4::edges(b, face, None, false, None)? {
        zone = zone.max(edge::tolerance(b, g)?);
    }
    Ok(zone)
}

/// The parameters of `crossings` (each with the faces its contact crosses from and to) at which
/// `e` is split: all but those across the seam between a face of `e` and a face of another edge
/// of `edges` sharing `e`'s end nearer the crossing. Where two edges of one round meet at a
/// vertex, the seam between their own faces runs into it, and near it the ball of one touches
/// the other's face: that crossing is the two edges' junction, which the pass builds as it
/// builds the chain (each rolls on its own faces up to their common section at the vertex), and
/// a piece of `e` up to it would be a sliver at that junction with nothing to roll over. A
/// crossing of any other seam (between faces beyond `e`'s own, one of them the other edge's
/// face, as where a seam climbs to meet the rim) is the ball's crossing of a seam of its sides,
/// split at.
///
/// # Errors
/// The kernel's, reading the topology.
fn crossings_off_junctions(
    b: &Brep,
    e: EdgeId,
    edges: &[EdgeId],
    crossings: Vec<Crossing>,
) -> Result<Vec<f64>> {
    if crossings.is_empty() {
        return Ok(Vec::new());
    }
    let ivl = edge::interval(b, e)?;
    let ends = edge::vertices(b, e, None)?;
    let own = crate::query::edge::edge_faces(b, e)?;
    let mut out = Vec::new();
    for (t, was, now) in crossings {
        // the end nearer the crossing: the start vertex at the interval's lower end
        let near_start = t - ivl.min() <= ivl.max() - t;
        let end = if near_start {
            ends.first().copied().flatten()
        } else {
            ends.last().copied().flatten()
        };
        let mut junction = false;
        if let Some(end) = end {
            for &g in edges {
                if g == e || !edge::vertices(b, g, None)?.contains(&Some(end)) {
                    continue;
                }
                let theirs = crate::query::edge::edge_faces(b, g)?;
                // the seam between `e`'s own face and the other edge's own face
                let between = |mine: FaceId, other: FaceId| {
                    own.contains(&mine) && !own.contains(&other) && theirs.contains(&other)
                };
                if between(was, now) || between(now, was) {
                    junction = true;
                    break;
                }
            }
        }
        if !junction {
            out.push(t);
        }
    }
    Ok(out)
}

/// Whether a side of some edge of `edges`, rounded at the matching radius of `radii`, has a seam
/// tangent within the Join budget among its faces ([`contact_crossings`]'s sides): where none
/// has, no contact crosses one, and [`contact_crossings`] answers empty without solving a ball.
///
/// # Errors
/// Those of the topology queries and the tangency tests.
pub fn may_cross_seams(k: &Kernel, b: &mut Brep, edges: &[EdgeId], radii: &[f64]) -> Result<bool> {
    if edges.len() != radii.len() {
        return Ok(false);
    }
    let mut neighbours = Neighbours::default();
    for (&e, &radius) in edges.iter().zip(radii) {
        if !(radius.is_finite() && radius > 0.0) {
            continue;
        }
        let budget_deg = crate::blend::blend_corner::join_within_xsect_tolerance_deg(
            radius,
            crate::topology::vertex::corner::xsect_tol_3d_of_brep(k, b),
            ROLL_TANGENCY_DEG,
        );
        for f in edge::faces(b, e, None)? {
            if !side_of(k, b, e, f, budget_deg, &mut neighbours)?
                .seams
                .is_empty()
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Each edge of `edges` split at its contact crossings for a round of the matching size of
/// `radii` ([`contact_crossings`]): for each, the pieces in the order of its parameter, or the
/// edge alone where it has none (or where they are not found). `None` where no edge is split,
/// a crossing the split takes as an end vertex's own included.
///
/// # Errors
/// Those of [`contact_crossings`] and of the split.
pub fn split_at_contact_crossings(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    radii: &[f64],
) -> Result<Option<SeamSplit>> {
    split_at_crossings(k, b, edges, radii, Junctions::Whole)
}

/// [`split_at_contact_crossings`] at the crossings it leaves to the edges' junctions too
/// ([`crossings_off_junctions`]). On an edge short beside its round the ball can cross the seam
/// into the next edge's own face well before their junction, and the edge's rail lies past its
/// own face from there on (solidcraft#20018). `None` where no edge has such a crossing.
///
/// # Errors
/// As [`split_at_contact_crossings`].
pub fn split_at_junction_crossings(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    radii: &[f64],
) -> Result<Option<SeamSplit>> {
    split_at_crossings(k, b, edges, radii, Junctions::Split)
}

/// What becomes of the crossings [`crossings_off_junctions`] leaves out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Junctions {
    /// The edge is not split at them.
    Whole,
    /// It is, and nothing is split where there is none.
    Split,
}

/// The two splits, [`split_at_contact_crossings`] and [`split_at_junction_crossings`].
///
/// # Errors
/// Those of [`contact_crossings`] and of the split.
fn split_at_crossings(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    radii: &[f64],
    junctions: Junctions,
) -> Result<Option<SeamSplit>> {
    if edges.len() != radii.len() {
        return Ok(None);
    }
    let mut found = Vec::new();
    let mut at_a_junction = false;
    let mut rolled_creases: Vec<(EdgeId, f64)> = Vec::new();
    // the body is split only once every edge's crossings are found
    let mut neighbours = Neighbours::default();
    for (&e, &r) in edges.iter().zip(radii) {
        // every edge of the pass is rolled over in its session, split or not: the creases any
        // of them rolls over
        // an edge whose crossings are not decided is not split, but the creases its solved
        // stations' contacts lie past are rolled over all the same
        let (crossings, creases) = crossings_and_roll(k, b, e, r, &mut neighbours)?;
        let crossings = crossings.unwrap_or_default();
        let all: Vec<f64> = crossings.iter().map(|&(t, _, _)| t).collect();
        let off = crossings_off_junctions(b, e, edges, crossings)?;
        at_a_junction |= off.len() < all.len();
        let ts = match junctions {
            Junctions::Whole => off,
            Junctions::Split => all,
        };
        for (g, turn) in creases {
            if !rolled_creases.iter().any(|&(h, _)| h == g) {
                rolled_creases.push((g, turn));
            }
        }
        found.push(ts);
    }
    if found.iter().all(Vec::is_empty) || (junctions == Junctions::Split && !at_a_junction) {
        return Ok(None);
    }
    let mut out = Vec::new();
    // whether the editor made any split: a crossing it took as the end vertex's own makes none
    let mut any_split = false;
    for (&e, ts) in edges.iter().zip(&found) {
        let pieces = split_edge_at(k, b, e, ts)?;
        any_split |= pieces.len() > 1;
        out.push(pieces);
    }
    Ok(any_split.then_some(SeamSplit {
        pieces: out,
        rolled_creases,
    }))
}

/// Edge `e` split at each of `ts` (ascending parameters of it), a vertex there and no geometry
/// changed: its pieces in the order of its parameter. A parameter outside `e`'s interval, or one
/// the editor takes as an end vertex's own, makes no split.
///
/// # Errors
/// Those of the split.
pub(crate) fn split_edge_at(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    ts: &[f64],
) -> Result<Vec<EdgeId>> {
    let mut pieces = vec![e];
    // split the last piece at each parameter in turn: it is the one holding the rest
    for &t in ts {
        let Some(&last) = pieces.last() else {
            break;
        };
        let ivl = edge::interval(b, last)?;
        if !(ivl.min() < t && t < ivl.max()) {
            continue;
        }
        // the split edits the body: its editing state on for it, put back after
        let editing = b.editing_enabled();
        b.set_editing_enabled(true);
        let split = crate::topology::brep::p3::with_kernel_callbacks(k, b, |k, b, env| {
            let key_of = env.key_of;
            let curve_ref = |e: EdgeId, kind: i64| ObjectRef {
                key: key_of(EntityRef::Edge(e)).key,
                type_code: kind,
            };
            crate::topology::brep::p9::make_vertex_split_edge(k, b, last, t, env, &curve_ref)
        });
        b.set_editing_enabled(editing);
        let split = split?;
        let (true, Some([a, c])) = (split.split, split.edges) else {
            continue;
        };
        // the piece holding the lower parameters first
        let (low, high) = if edge::interval(b, a)?.min() <= edge::interval(b, c)?.min() {
            (a, c)
        } else {
            (c, a)
        };
        pieces.pop();
        pieces.push(low);
        pieces.push(high);
    }
    Ok(pieces)
}

/// The faces of `face`'s side of the round along `e`: `face`, the faces across its other edges
/// tangent to it within [`ROLL_TANGENCY_DEG`] or across a crease turning less than half the
/// round's own turn at `e` ([`crease_turn`], recorded as creases), and, from those, the faces
/// across seams tangent within `budget_deg`, recorded as seams.
fn side_of(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    face: FaceId,
    budget_deg: f64,
    neighbours: &mut Neighbours,
) -> Result<Side> {
    let mut faces = vec![face];
    let mut steps = vec![0_u32];
    // a side's contact normal stays on its side of the plane halving the round's own turn
    // (where the ball touches both its faces its centre is on that plane): a face across a
    // crease turning half that or more holds no contact of this side
    let rolls = neighbours.rolls(k, b, face)?;
    let half_own = if rolls.iter().any(|a| a.edge != e && a.crease.is_some()) {
        crease_turn(k, b, e, None)?.map_or(0.0, |t| 0.5 * t)
    } else {
        0.0
    };
    let mut creases = Vec::new();
    let smooth = neighbours.seams(k, b, face, budget_deg)?;
    for across in rolls.iter().filter(|a| a.edge != e) {
        let beyond = across.beyond;
        let reached = across.crease.is_none_or(|turn| turn < half_own);
        if !reached || faces.contains(&beyond) {
            continue;
        }
        faces.push(beyond);
        steps.push(if smooth.iter().any(|&(g, _)| g == across.edge) {
            2
        } else {
            3
        });
        if let Some(turn) = across.crease {
            creases.push((across.edge, beyond, turn));
        }
    }
    let mut seams = Vec::new();
    // the nearest face first, as a first step may count more than one across a seam: each face
    // then keeps the least steps to it
    let mut done = Vec::new();
    while let Some((at, f, step)) = faces
        .iter()
        .zip(&steps)
        .enumerate()
        .filter(|(at, _)| !done.contains(at))
        .min_by_key(|(at, (_, step))| (**step, *at))
        .map(|(at, (&f, &step))| (at, f, step))
    {
        done.push(at);
        let next_step = step.saturating_add(2);
        for &(g, beyond) in neighbours.seams(k, b, f, budget_deg)?.iter() {
            if g == e || seams.iter().any(|&(s, _)| s == g) {
                continue;
            }
            seams.push((g, [f, beyond]));
            let known = faces.iter().position(|&x| x == beyond);
            if let Some(step) = known.and_then(|i| steps.get_mut(i)) {
                *step = next_step.min(*step);
            } else if faces.len() < 16 {
                faces.push(beyond);
                steps.push(next_step);
                // a face reached across a seam from one past a crease lies past that crease
                // too: a contact on it rolls the pieces over the crease
                let past: Vec<(EdgeId, f64)> = creases
                    .iter()
                    .filter(|&&(_, c, _)| c == f)
                    .map(|&(h, _, turn)| (h, turn))
                    .collect();
                for (h, turn) in past {
                    creases.push((h, beyond, turn));
                }
            }
        }
    }
    Ok(Side {
        faces,
        steps,
        boxes: Vec::new(),
        seams,
        creases,
    })
}

/// The face across `g` from `face`, with the crease's turn ([`crease_turn`]), where the two
/// faces turn by less than [`HALF_OWN_MOST`] all along `g` as the roll-over's tangency test
/// measures it: a crease turning more is past half of any round's own turn ([`side_of`]).
/// `None` for one turning more (a box's edge), and for an edge with no other face. Whether a
/// contact of the ball lies on the face beyond is the ball's solve's to say ([`ball_at`]).
fn crease_beyond(
    k: &Kernel,
    b: &mut Brep,
    g: EdgeId,
    face: FaceId,
) -> Result<Option<(FaceId, f64)>> {
    let Some(turn) = crease_turn(k, b, g, Some(HALF_OWN_MOST))? else {
        return Ok(None);
    };
    Ok(edge::faces(b, g, None)?
        .into_iter()
        .find(|&f| f != face)
        .map(|f| (f, turn)))
}

/// The most the faces at `g` turn (radians) at the middles of [`STATIONS`] even spans of it
/// (not its ends, where an edge's binormal may not be defined) and at the one the roll-over's
/// tangency test reads (`test_manifold_tangent_rollover`, 0.34 of the way),
/// each as that test measures it (`manifold_turn_at`): a roll-over whose tangency tolerance is
/// at least this takes the faces as tangent there. `None` where the measure fails (an edge
/// with no mate), and, given `under`, where the turn is not under it: the first station that
/// turns as much answers.
fn crease_turn(k: &Kernel, b: &mut Brep, g: EdgeId, under: Option<f64>) -> Result<Option<f64>> {
    let ivl = edge::interval(b, g)?;
    let mut most = 0.0_f64;
    let params = (0..STATIONS)
        .map(|i| (f64::from(i) + 0.5) / f64::from(STATIONS))
        .chain(core::iter::once(0.34));
    for s in params {
        k.work_counters.add_crease_turn_station();
        match crate::blend::fillet_solver::p1::manifold_turn_at(k, b, g, ivl.evaluate(s)) {
            Ok(turn) if turn.is_finite() => most = most.max(turn),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(_) | Err(_) => return Ok(None),
        }
        if under.is_some_and(|under| most >= under) {
            return Ok(None);
        }
    }
    Ok(Some(most))
}

/// The face across `g` from `face` where the two are tangent along it within `deg` degrees
/// (`test_manifold_tangent_rollover`): `None` for a sharper edge or one with no other face.
fn tangent_beyond(
    k: &Kernel,
    b: &mut Brep,
    g: EdgeId,
    face: FaceId,
    deg: f64,
) -> Result<Option<FaceId>> {
    if !(deg.is_finite() && deg > 0.0) {
        return Ok(None);
    }
    let tangent = match crate::blend::fillet_solver::p1::test_manifold_tangent_rollover(
        k,
        b,
        g,
        deg.to_radians(),
    ) {
        Ok((t, _)) => t,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => false,
    };
    if !tangent {
        return Ok(None);
    }
    Ok(edge::faces(b, g, None)?.into_iter().find(|&f| f != face))
}

/// The ball at one parameter of an edge ([`ball_at`]).
#[derive(Clone, Copy)]
enum Ball {
    /// It touches a face of each side.
    Touches([Contact; 2]),
    /// One side has no face that holds its contact: none holds a foot of the ball's centre, or the
    /// ball does not reach the nearest foot held.
    PastTheFaces,
    /// It is not found: the solve does not converge, or an edge or a face has no direction there.
    Unsolved,
}

/// The ball of radius `radius` at `t` along `curve`, on `sides`, by Newton's method on the
/// contacts' tangent planes.
#[allow(clippy::too_many_arguments)]
fn ball_at(
    k: &Kernel,
    b: &mut Brep,
    curve: &Curve,
    t: f64,
    radius: f64,
    convex: bool,
    sides: &[Side; 2],
) -> Result<Ball> {
    let pv = curve.evaluate(k, t, 1, true, false)?;
    let (Some(&p), Some(&d)) = (pv.first(), pv.get(1)) else {
        return Ok(Ball::Unsolved);
    };
    let Ok(tangent) = d.unitize() else {
        return Ok(Ball::Unsolved);
    };
    let tol = b.tolerance().max(1e-9);
    // the ball's centre stands into the material from a convex edge, out of it from a concave
    let s = if convex { -1.0 } else { 1.0 };
    // start: each side's face normal at the edge's point
    let mut normals = [Vec3::default(); 2];
    let mut feet = [p; 2];
    for (rail, side) in sides.iter().enumerate() {
        let Some(&face) = side.faces.first() else {
            return Ok(Ball::Unsolved);
        };
        let Some((foot, n)) = foot_on(k, b, face, p)? else {
            return Ok(Ball::Unsolved);
        };
        if let (Some(fs), Some(ns)) = (feet.get_mut(rail), normals.get_mut(rail)) {
            *fs = foot.0;
            *ns = n;
        }
    }
    let mut centre = p;
    let mut contacts: Option<[Contact; 2]> = None;
    for _ in 0..NEWTON_STEPS {
        let [n0, n1] = normals;
        let [q0, q1] = feet;
        // n_i . c = n_i . q_i + s r, tangent . c = tangent . p
        let Some(next) = solve3(
            [n0, n1, tangent],
            [
                n0.dot(q0 - Point3::default()) + s * radius,
                n1.dot(q1 - Point3::default()) + s * radius,
                tangent.dot(p - Point3::default()),
            ],
        ) else {
            return Ok(Ball::Unsolved);
        };
        let moved = (next - centre).length();
        centre = next;
        let mut found = [None, None];
        for (rail, side) in sides.iter().enumerate() {
            let Some((contact, n)) = nearest_contact(k, b, side, centre, radius)? else {
                return Ok(Ball::PastTheFaces);
            };
            if let (Some(slot), Some(fs), Some(ns)) = (
                found.get_mut(rail),
                feet.get_mut(rail),
                normals.get_mut(rail),
            ) {
                *slot = Some(contact);
                *fs = contact.point;
                *ns = n;
            }
        }
        let [Some(c0), Some(c1)] = found else {
            return Ok(Ball::Unsolved);
        };
        contacts = Some([c0, c1]);
        if moved <= 1e-3 * tol {
            break;
        }
    }
    let Some(cs) = contacts else {
        return Ok(Ball::Unsolved);
    };
    for c in &cs {
        if ((centre - c.point).length() - radius).abs() > tol {
            // the nearest foot held is out of the ball's reach, or the ball cuts into a face
            return Ok(if (centre - c.point).length() > radius {
                Ball::PastTheFaces
            } else {
                Ball::Unsolved
            });
        }
    }
    Ok(Ball::Touches(cs))
}

/// The contact of the ball of radius `radius` about `centre` on `side`, and its face's normal
/// there: of the feet of `centre` on the side's faces that hold them, the one whose distance
/// misses the radius least (the first of equals); `None` where no face holds its foot. The faces
/// are taken nearest box first, and one is passed over once its box ([`whole_face_box`]) is further from `centre` than the radius by
/// more than the least miss found: every foot it holds is within the body's tolerance of the
/// face, so none of them misses by less.
///
/// # Errors
/// Those of the drops, the normals and the classifications.
fn nearest_contact(
    k: &Kernel,
    b: &mut Brep,
    side: &Side,
    centre: Point3,
    radius: f64,
) -> Result<Option<(Contact, Vec3)>> {
    let slack = b.tolerance();
    let mut at_least: Vec<(f64, usize, FaceId)> = side
        .faces
        .iter()
        .enumerate()
        .map(|(i, &face)| {
            let gap = side.boxes.get(i).and_then(Option::as_ref).map_or(0.0, |x| {
                x.min_distance(&Extent3d::from_points(centre, centre))
            });
            (gap - radius - slack, i, face)
        })
        .collect();
    at_least.sort_by(|a, c| a.0.total_cmp(&c.0).then(a.1.cmp(&c.1)));
    let mut best: Option<(f64, usize, Contact, Vec3)> = None;
    for (least, i, face) in at_least {
        if best.as_ref().is_some_and(|&(miss, ..)| least > miss) {
            break;
        }
        let Some((foot, n)) = foot_on(k, b, face, centre)? else {
            continue;
        };
        if !holds(k, b, face, foot)? {
            continue;
        }
        let miss = ((centre - foot.0).length() - radius).abs();
        if best
            .as_ref()
            .is_none_or(|&(m, j, ..)| miss < m || (miss <= m && i < j))
        {
            let point = foot.0;
            best = Some((miss, i, Contact { face, point }, n));
        }
    }
    Ok(best.map(|(_, _, contact, n)| (contact, n)))
}

/// Whether the seam between `was` and `now` turns by at most `budget_deg` where rail `rail`'s
/// contact crosses it: the ball at `t` (`ball`, its contact still on `was`), and the two faces'
/// normals at the feet of that contact, the angle between them taken with `det::acos`. `false`
/// where the ball or a foot is not found.
///
/// # Errors
/// Those of the ball, the drops and the normals.
#[allow(clippy::too_many_arguments)]
fn seam_within_budget_at(
    k: &Kernel,
    b: &mut Brep,
    ball: &impl Fn(&mut Brep, f64) -> Result<Option<[Contact; 2]>>,
    t: f64,
    rail: usize,
    was: FaceId,
    now: FaceId,
    budget_deg: f64,
) -> Result<bool> {
    let Some(at) = ball(b, t)? else {
        return Ok(false);
    };
    let Some(contact) = at.get(rail) else {
        return Ok(false);
    };
    let (Some((_, n_was)), Some((_, n_now))) = (
        foot_on(k, b, was, contact.point)?,
        foot_on(k, b, now, contact.point)?,
    ) else {
        return Ok(false);
    };
    let (Ok(n_was), Ok(n_now)) = (n_was.unitize(), n_now.unitize()) else {
        return Ok(false);
    };
    let cos = n_was.dot(n_now).clamp(-1.0, 1.0);
    let turn_deg = crate::math::det::acos(cos).to_degrees();
    Ok(turn_deg.is_finite() && turn_deg <= budget_deg)
}

/// Whether the foot `foot` (its point and parameters) on `face`'s surface lies on the face
/// (inside it or on its boundary).
fn holds(k: &Kernel, b: &mut Brep, face: FaceId, foot: (Point3, Point2)) -> Result<bool> {
    let tolerance = b.tolerance();
    let mut class = PointClassification::<EntityRef>::new(tolerance);
    crate::query::face::p2::point_classify(
        k,
        b,
        face,
        foot.1,
        &mut class,
        crate::query::face::p2::PointClassifyOptions {
            src_zone_tol_3d: tolerance,
            do_boundary_intersections: true,
            use_uv_classification: true,
            ..crate::query::face::p2::PointClassifyOptions::default()
        },
    )?;
    Ok(matches!(
        class.point_class(),
        PointClassType::Face
            | PointClassType::Edge
            | PointClassType::Edgeuse
            | PointClassType::Vertex
    ))
}

/// The foot of `point` on `face`'s surface (its point and parameters) and the face's outward
/// normal there; `None` where the drop fails.
pub(crate) fn foot_on(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    point: Point3,
) -> Result<Option<((Point3, Point2), Vec3)>> {
    let Some(surface) = crate::topology::face::p2::surface(b, face)? else {
        return Ok(None);
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped =
        surface.drop_point::<NoObject>(k, point, &domain, &DropPointOptions::default())?;
    if !dropped.success {
        return Ok(None);
    }
    let uv = dropped.result_uv;
    let foot = surface.evaluate_point(k, uv)?;
    let Some(away) = void_faceuse(b, face)? else {
        return Ok(None);
    };
    let n = face_normal_at_uv(k, b, face, uv, away)?.value;
    Ok(Some(((foot, uv), n)))
}

/// The face use of `face` that faces the void: its normal points out of the material.
pub(crate) fn void_faceuse(b: &Brep, face: FaceId) -> Result<Option<FaceuseId>> {
    let (first, mate) = crate::topology::face::p2::faceuses(b, face)?;
    for faceuse in [first, mate].into_iter().flatten() {
        let Some(shell) = b.faceuse(faceuse)?.shell else {
            continue;
        };
        let Some(region) = crate::topology::shell::shell_region(b, shell)? else {
            continue;
        };
        if b.region(region)?.is_void() != 0 {
            return Ok(Some(faceuse));
        }
    }
    Ok(None)
}

/// The solution of the 3x3 system with rows `rows` and right side `rhs` (Cramer's rule), as a
/// point; `None` where it is singular.
fn solve3(rows: [Vec3; 3], rhs: [f64; 3]) -> Option<Point3> {
    let [a, b, c] = rows;
    let det = a.dot(b.cross(c));
    if !det.is_finite() || det.abs() <= EFF_ZERO {
        return None;
    }
    let [r0, r1, r2] = rhs;
    let x = (b.cross(c) * r0 + c.cross(a) * r1 + a.cross(b) * r2) * (1.0 / det);
    let p = Point3::default() + x;
    (p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A face quadratic in U and linear in V with an interior V knot at 0.5, its 3 x 3 net flat
    /// at z = 0 but for the middle point at z = 2: it reaches z = 1 at (0.5, 0.5) (the quadratic
    /// Bernstein weight 1/2 of 2) while its four edges stay at z = 0, so a box of its edges stops
    /// short of it. The box a side rules faces out by holds that point: a ball touching the
    /// bulge does not pass the face over.
    #[test]
    fn a_side_s_box_holds_a_face_that_bulges_between_its_edges() {
        use crate::geom::extent2d::Extent2d;
        use crate::geom::tol::USE_DEFAULT;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        use crate::surface::surface::Surface;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p3::new_brep;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::brep_cache::{arena_identity, CacheObject};
        use crate::topology::topology_traverser::Marks;
        let point =
            |i: u32, j: u32, z: f64| CPoint::new(f64::from(i) / 2.0, f64::from(j) / 2.0, z, 1.0);
        let rows: Vec<Vec<CPoint>> = (0..3u32)
            .map(|i| {
                (0..3u32)
                    .map(|j| point(i, j, if i == 1 && j == 1 { 2.0 } else { 0.0 }))
                    .collect()
            })
            .collect();
        let net = NlSurface::new(
            rows,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(net, false));
        let mut k = Kernel::default();
        let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let mut state = ArenaNotifyState::new(&b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let keys = |f| arena_identity(CacheObject::Face(f));
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &keys,
        };
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let face =
            create_face_from_surface(&mut k, &mut b, Some(surface), &domain, &mut fenv).unwrap();
        let top = Extent3d::from_point(Point3::new(0.5, 0.5, 1.0));
        let mut side = Side {
            faces: vec![face],
            steps: vec![0],
            boxes: Vec::new(),
            seams: Vec::new(),
            creases: Vec::new(),
        };
        side.find_boxes(&k, &b).unwrap();
        let held = side.boxes[0].as_ref().unwrap();
        assert!(held.min_distance(&top) <= 0.0, "{held:?}");
    }

    /// The walk of a ball of radius 1 along the convex edge `e`, each side its face alone.
    fn walk_along(k: &Kernel, b: &Brep, e: EdgeId) -> Walk {
        let faces: [FaceId; 2] = edge::faces(b, e, None).unwrap().try_into().unwrap();
        let sides = faces.map(|f| Side {
            faces: vec![f],
            steps: vec![0],
            boxes: Vec::new(),
            seams: Vec::new(),
            creases: Vec::new(),
        });
        let curve = edge::evaluation_curve(b, e).unwrap().unwrap();
        let key = RefCell::new(roll_key(k, b, &curve, 1.0, true, &sides));
        Walk {
            curve,
            ivl: edge::interval(b, e).unwrap(),
            faces,
            sides,
            radius: 1.0,
            convex: true,
            budget_deg: ROLL_TANGENCY_DEG,
            key,
        }
    }

    /// The balls solved for the one asked for midway along `walk`.
    fn solved_midway(k: &Kernel, b: &mut Brep, walk: &Walk) -> u64 {
        let before = k.work_counters.balls_solved();
        let middle = 0.5 * (walk.ivl.min() + walk.ivl.max());
        let ball = walk.at(k, b, middle).unwrap();
        assert!(matches!(ball, Ball::Touches(_)));
        k.work_counters.balls_solved() - before
    }

    /// A ball whose solve writes to the body is not kept: taken from the kept ones, it would leave
    /// the write undone. On a box whose faces lost their trims the solve makes those of the edge's
    /// two faces, and does so again when they are lost again.
    #[test]
    fn a_ball_whose_solve_writes_to_the_body_is_not_kept() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(0.0, 0.0, 0.0), 8.0, 8.0, 8.0).unwrap();
        let walk = walk_along(&k, &b, b.edge_list()[0]);
        let trims = |b: &Brep| {
            let uses = b.edgeuses().iter();
            uses.filter(|(_, u)| u.uv_trim_curve.is_some()).count()
        };
        let solved = |b: &mut Brep| (solved_midway(&k, b, &walk), trims(b));
        assert_eq!(solved(&mut b), (1, 24));
        assert_eq!(solved(&mut b), (0, 24));
        for _ in 0..2 {
            let uses: Vec<_> = b.edgeuses().ids().collect();
            for u in uses {
                b.edgeuse_mut(u).unwrap().uv_trim_curve = None;
            }
            assert_eq!(solved(&mut b), (1, 8));
            assert_eq!(solved(&mut b), (0, 8));
        }
    }

    /// A curve on a surface keeps an approximation of itself, which a drop onto it makes without a
    /// write to the body, and the next drop reads. A ball solved before it was there is not taken
    /// for one asked for after: on a cylinder whose foot is given as its trim, the ball beside the
    /// top edge is solved again once a drop onto the foot has made one during the walk.
    #[test]
    fn a_ball_is_solved_again_after_an_approximation_was_made() {
        use crate::curve::crv_on_surf::CrvOnSurf;
        use crate::curve::curve::CurveKind;
        use crate::geom::global_solver::SolverOperation::Minimize;
        use crate::primitive::api_primitives::create_cylinder;
        use crate::surface::surface::SurfaceKind;
        use crate::topology::edgeuse::p1::face;
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Vec3::new(0.0, 0.0, 0.0), 8.0, 8.0).unwrap();
        let edge_at = |height: f64| {
            let at = |&e: &EdgeId| {
                let ivl = edge::interval(&b, e).unwrap();
                let curve = edge::evaluation_curve(&b, e).unwrap().unwrap();
                let middle = curve.evaluate_point(&k, 0.5 * (ivl.min() + ivl.max()));
                (middle.unwrap().z - height).abs() < 1e-9
            };
            b.edge_list().iter().copied().find(at).unwrap()
        };
        let (foot, top) = (edge_at(0.0), edge_at(8.0));
        let uses = b.edgeuses().iter().filter(|(_, u)| u.edge == Some(foot));
        let on_the_side = uses
            .filter_map(|(id, u)| {
                let surface = b.face(face(&b, id).unwrap()?).unwrap().surface.clone()?;
                Some((u.uv_trim_curve.clone()?, surface))
            })
            .find(|(_, surface)| !matches!(surface.kind(), SurfaceKind::Plane(_)));
        let (trim, side) = on_the_side.unwrap();
        let lifted = CrvOnSurf::new(&k, trim, side, None, 2).unwrap();
        b.edge_mut(foot).unwrap().curve = Some(Curve::from(lifted));
        let walk = walk_along(&k, &b, top);
        assert_eq!(solved_midway(&k, &mut b, &walk), 1);
        assert_eq!(solved_midway(&k, &mut b, &walk), 0);
        let on_foot = b.edge(foot).unwrap();
        let curve = on_foot.curve.as_ref().unwrap();
        let CurveKind::CrvOnSurf(kept) = curve.kind() else {
            panic!("not a curve on a surface");
        };
        assert!(kept.bs_approx().is_none());
        let point = Point3::new(9.0, 0.0, 0.0);
        let dropped = curve.drop_point(&k, &on_foot.interval, point, None, 1e-3, None, Minimize);
        assert!(dropped.unwrap().success);
        assert!(kept.bs_approx().is_some());
        assert_eq!(solved_midway(&k, &mut b, &walk), 1);
        assert_eq!(solved_midway(&k, &mut b, &walk), 0);
    }
}
