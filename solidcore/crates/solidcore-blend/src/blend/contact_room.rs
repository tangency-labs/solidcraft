//! Whether a round or a chamfer has room along the edges it is asked for, told from where it
//! would touch the two faces beside each edge, before anything is built.
//!
//! [`band_room`](crate::blend::band_room) answers this, certified, for a straight edge between
//! two flat faces, as the largest radius at a station. Here the faces are of any kind and the
//! edges of any shape: the contact lines themselves are followed from one end of each edge to
//! the other, against the outline of the face each lies on ([`edges_have_room`]).
//!
//! **The contacts.** A ball's centre stands off both faces by the radius in the plane square to
//! the edge, found by Newton's method on the faces' tangent planes, as
//! [`contact_crossings`](crate::blend::contact_crossings) finds it. The faces are read untrimmed
//! ([`UntrimmedSurface`]), a surface with an end run on straight past it: a face that narrows
//! beside the edge would otherwise pull the ball towards the edge and the contact on the *other*
//! face with it. The ball is grown from a quarter of its radius, so that the centre found is the
//! one that rolls up out of the edge, not another place the same ball touches both faces. A
//! chamfer's contacts are its sizes read as the fillet executive reads them
//! ([`chamfer_section`](crate::blend::chamfer_section)).
//!
//! **Following a contact line.** Between two stations the line is taken for its chord, which it
//! strays from by about what its middle station does (its bow). Where the exact distance from
//! the chord to the face's outline is more than twice the bow, no edge of the face comes between
//! the line and its chord, so the line stays on the face there; anywhere else the stretch is
//! halved. So a slot is found however narrow it is and wherever it lies: a contact line that
//! crosses it has a chord that does. On flat faces the line is straight, the bow nothing, and
//! one chord answers for the whole edge.
//!
//! **The ends.** A contact line may run off the face over the side that starts at the end of the
//! edge, where the blend is cut off too: at each end once. Over any other edge it has no room.
//!
//! Limits: the bow is measured, not proved, so a line that waves between two stations and lies
//! straight at all three read there is taken for straight; and whether the blend's own ends and
//! corners can be built is not asked.
//!
//! Not upstream. No recursion: the stretches are a list, of a bounded number.

use std::cell::Cell;

use crate::blend::chamfer_section::{self, Section};
use crate::blend::contact_crossings::solve3;
use crate::blend::fillet_executive::session::{section_bends, section_is_exact};
use crate::curve::curve::Curve;
use crate::geom::extent1d::Extent1d;
use crate::intersect::point_class::PointClassType;
use crate::math::{det, Point3, Vec3, PI};
use crate::primitive::api_curves::create_line_segment;
use crate::query::api_queries as q;
use crate::query::{SurfaceFoot, UntrimmedSurface};
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::{edge, topology_traverser, vertex, BrepId, EdgeId, EdgeuseId, FaceId};
use crate::{Brep, Kernel, Result, SolidError};

const OP: &str = "blend::contact_room";

/// The even pieces an edge is first followed in.
const PIECES: u32 = 4;

/// The most stations read along one edge. A line at a grazing angle to an outline, or beside a
/// bow, takes a few tens; one that runs along an outline would never end.
const MOST_STATIONS: usize = 4096;

/// How far, in touch distances, the first and last stations stand in from the edge's ends, so
/// that a contact there is told apart from one on the side that starts at the end.
const IN_FROM_THE_END: f64 = 20.0;

/// The parts of the radius a ball is grown through.
const GROWN: [f64; 3] = [0.25, 0.5, 1.0];

/// Newton steps of one ball solve.
const NEWTON_STEPS: u32 = 40;

/// The least cosine between the edge's directions at the two ends of a stretch taken whole.
const LEAST_TURN: f64 = 0.7;

/// The least cosine between two edges of a face's outline where one carries the other straight on
/// (within 0.26 degrees).
const STRAIGHT_ON: f64 = 0.999_99;

/// The sine of the angle between the faces below which they fold onto each other or run on
/// smoothly, and the edge takes no blend.
const FLAT: f64 = 1e-6;

/// What an edge is to be blended by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BlendSize {
    /// A round of this radius.
    Round(f64),
    /// A chamfer of these sizes, the first along the face `first`; `None` where either face may
    /// be the first, and room is asked for both ways round.
    Chamfer {
        /// The chamfer's sizes.
        size: ChamferSize,
        /// The face its first size is along.
        first: Option<FaceId>,
    },
}

/// An edge and what it is to be blended by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlendedEdge {
    /// The edge.
    pub edge: EdgeId,
    /// Its blend's size.
    pub size: BlendSize,
}

/// A face that goes on past an end of a blended edge, along a free edge of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GoesOn {
    /// The face.
    pub face: FaceId,
    /// The blended edge that ends there.
    pub edge: EdgeId,
    /// The edge's end.
    pub end: Point3,
    /// The unit direction in which the edge leaves its end.
    pub leaving: Vec3,
    /// Whether the face goes straight on along the edge, rather than leaning back from it.
    pub straight: bool,
}

/// A point of a face to be left clear by the blends, picked on it or off it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picked {
    /// The face.
    pub face: FaceId,
    /// The point as picked.
    pub point: Point3,
}

fn invalid(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

/// Whether the blends of `chains` (each the edges of one blend, joined end to end) lie on the
/// faces beside their edges: every contact line on its face from one end of the edge to the
/// other, clear of the face's other edges, of the strips the other chains' blends take of the
/// same face, and of those its own chain takes where it doubles back over the face. `touch` is
/// the distance within which two things touch.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `touch` that is not finite and positive;
/// [`SolidError::Unsupported`] for a contact line that runs along an edge of its face, so that
/// it cannot be told on which side; those of the evaluations and the distance solves.
pub fn edges_have_room(
    k: &mut Kernel,
    b: &mut Brep,
    id: BrepId,
    chains: &[Vec<BlendedEdge>],
    touch: f64,
) -> Result<bool> {
    let chains = read(k, b, chains, touch)?;
    for (own, chain) in chains.iter().enumerate() {
        for rail in chain {
            if !Follow::new(b, &chains, own, rail, id, touch)?.stays_on(k, b)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether the blends of `chains` can end where both faces beside an edge go on past its end
/// (`goes_on`): both straight on, where they are cut square, or both along a side the contact
/// line meets, where the blend runs out to the two. Where one contact line meets a side and the
/// other runs on past the end, no blend ends.
///
/// # Errors
/// As [`edges_have_room`].
pub fn ends_have_room(
    k: &Kernel,
    b: &mut Brep,
    chains: &[Vec<BlendedEdge>],
    goes_on: &[GoesOn],
    touch: f64,
) -> Result<bool> {
    for rail in read(k, b, chains, touch)?.iter().flatten() {
        let mut here = goes_on.iter().filter(|x| x.edge == rail.edge);
        while let Some(x) = here.next() {
            let across = |y: &&GoesOn| y.face != x.face && y.end.distance(x.end) <= touch;
            let Some(y) = here.clone().find(across) else {
                continue;
            };
            if x.straight && y.straight {
                continue;
            }
            if !(rail.runs_out(k, b, x, touch)? && rail.runs_out(k, b, y, touch)?) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The first of `points` that one of the blends of `chains` covers: the point of the face
/// nearest it lies between an edge and the contact line beside it, or a chamfer passes nearer
/// it than the face does. Past an edge's end a face in `goes_on` is covered where its side leans
/// back as far as the contact line, so that the blend runs out to it; where the face goes
/// straight on, or its side ends short of that line, the blend ends square there.
///
/// # Errors
/// As [`edges_have_room`].
pub fn first_covered(
    k: &mut Kernel,
    b: &mut Brep,
    id: BrepId,
    chains: &[Vec<BlendedEdge>],
    goes_on: &[GoesOn],
    points: &[Picked],
    touch: f64,
) -> Result<Option<usize>> {
    let chains = read(k, b, chains, touch)?;
    for (at, pick) in points.iter().enumerate() {
        let on = q::closest_to_members(k, b, id, &[pick.face], &[], q::Probe::Point(pick.point))?
            .on_members;
        for chain in &chains {
            // Every edge of the chain, not the nearest alone: where the strips differ, a wide
            // one reaches past a corner to points nearer the edge of a narrow one.
            let beside: Vec<&Rail> = chain.iter().filter(|r| r.beside(pick.face)).collect();
            for rail in &beside {
                if rail.ends_before(k, b, goes_on, (pick.face, on), touch)?
                    || !rail.covers(k, b, pick, on, touch)?
                {
                    continue;
                }
                let round_the_corner =
                    match rail.past_a_corner(k, b, &beside, pick.face, on, touch)? {
                        Some(next) => next.covers(k, b, pick, on, touch)?,
                        None => true,
                    };
                if round_the_corner {
                    return Ok(Some(at));
                }
            }
        }
    }
    Ok(None)
}

/// How far a blend reaches along the faces.
enum Reach {
    /// A ball of this radius.
    Ball(f64),
    /// A chamfer the same straight distance from the edge on both faces.
    Setback(f64),
    /// A chamfer of these offsets off the two faces, read at the edge's middle as the fillet
    /// executive reads it: two pairs where either face may be the first, none where the edge
    /// has no chamfer of the sizes asked.
    Offsets(Vec<[f64; 2]>),
}

/// A blended edge read for its contacts, its two faces in one order throughout.
struct Rail {
    edge: EdgeId,
    faces: [FaceId; 2],
    uses: [EdgeuseId; 2],
    curve: Curve,
    interval: Extent1d,
    surfaces: [UntrimmedSurface; 2],
    reach: Reach,
}

/// A contact: the point, and the point of the untrimmed surface under it (the same but past an
/// end of the surface, run on straight).
#[derive(Clone, Copy)]
struct Foot {
    point: Point3,
    on: SurfaceFoot,
}

/// A blend's contacts at a point of its edge.
#[derive(Clone, Copy)]
struct Contact {
    at: Point3,
    tangent: Vec3,
    /// The unit direction into each face, square to the edge.
    into: [Vec3; 2],
    feet: [Foot; 2],
}

impl Contact {
    /// `p` as seen from the edge's point, in the plane square to the edge.
    fn square(&self, p: Point3) -> Vec3 {
        let d = p - self.at;
        d - self.tangent * d.dot(self.tangent)
    }
}

/// `chains` read for their contacts. An edge not between two faces takes no blend and is left
/// out.
fn read(
    k: &Kernel,
    b: &mut Brep,
    chains: &[Vec<BlendedEdge>],
    touch: f64,
) -> Result<Vec<Vec<Rail>>> {
    if !(touch.is_finite() && touch > 0.0) {
        return Err(invalid("the touch distance is finite and positive"));
    }
    let bounds = q::brep_bounding_box(k, b, false)?;
    let ends = [bounds.min(), bounds.max()];
    let mut corners = Vec::new();
    for x in ends {
        for y in ends {
            corners.extend(ends.map(|z| Point3::new(x.x, y.y, z.z)));
        }
    }
    let mut out = Vec::new();
    for chain in chains {
        let mut rails = Vec::new();
        for x in chain {
            rails.extend(Rail::read(k, b, x, &corners)?);
        }
        out.push(rails);
    }
    Ok(out)
}

impl Rail {
    /// `x` read, its surfaces continued over the box `corners`; `None` for an edge not between
    /// two faces.
    fn read(k: &Kernel, b: &mut Brep, x: &BlendedEdge, corners: &[Point3]) -> Result<Option<Self>> {
        let faces = edge::faces(b, x.edge, None)?;
        let [f0, f1] = faces.as_slice() else {
            return Ok(None);
        };
        let faces = [*f0, *f1];
        let (Some(u0), Some(u1)) = (
            edge::edgeuse_of_face(b, x.edge, Some(faces[0]))?,
            edge::edgeuse_of_face(b, x.edge, Some(faces[1]))?,
        ) else {
            return Err(invalid("a face of the edge has no use of it"));
        };
        let uses = [u0, u1];
        let curve = edge::evaluation_curve(b, x.edge)?
            .ok_or_else(|| invalid("an edge to blend has no curve"))?;
        let interval = edge::interval(b, x.edge)?;
        let surfaces = [
            UntrimmedSurface::new(k, b, faces[0], corners)?,
            UntrimmedSurface::new(k, b, faces[1], corners)?,
        ];
        let reach = match x.size {
            BlendSize::Round(radius) => Reach::Ball(radius),
            BlendSize::Chamfer {
                size: ChamferSize::Distances([d, e]),
                ..
            } if d == e => Reach::Setback(d),
            BlendSize::Chamfer { size, first } => {
                let middle = interval.evaluate(0.5);
                Reach::Offsets(offsets_at(
                    k,
                    b,
                    (x.edge, uses),
                    faces,
                    middle,
                    size,
                    first,
                )?)
            }
        };
        Ok(Some(Rail {
            edge: x.edge,
            faces,
            uses,
            curve,
            interval,
            surfaces,
            reach,
        }))
    }

    fn beside(&self, face: FaceId) -> bool {
        self.faces.contains(&face)
    }

    /// The edge's point and unit direction at parameter `t`, and the length of the derivative.
    fn point(&self, k: &Kernel, t: f64) -> Result<(Point3, Vec3, f64)> {
        point_on(k, &self.curve, t)
    }

    /// The edge's end (its second with `far`) and the unit direction in which it leaves it.
    fn leaving(&self, k: &Kernel, far: bool) -> Result<(Point3, Vec3)> {
        let (p, d, _) = self.point(k, self.interval.evaluate(if far { 1.0 } else { 0.0 }))?;
        Ok((p, if far { -d } else { d }))
    }

    /// The unit direction into each face, square to the edge, at parameter `t`.
    fn into_faces(&self, k: &Kernel, b: &mut Brep, t: f64) -> Result<[Vec3; 2]> {
        directions(k, b, self.uses, t)
    }

    /// Where the blend touches the faces at parameter `t`; `None` where it does not: no ball of
    /// the radius rolls there, or the chamfer's line misses a face.
    fn contact(&self, k: &Kernel, b: &mut Brep, t: f64, touch: f64) -> Result<Option<Contact>> {
        let (at, tangent, _) = self.point(k, t)?;
        let into = self.into_faces(k, b, t)?;
        if into[0].cross(into[1]).length() <= FLAT {
            return Ok(None);
        }
        let feet = match &self.reach {
            Reach::Ball(radius) => self.ball(k, at, tangent, into, *radius, touch)?,
            Reach::Setback(_) | Reach::Offsets(_) => self.chamfer(k, b, t, at, into)?,
        };
        Ok(feet.map(|feet| Contact {
            at,
            tangent,
            into,
            feet,
        }))
    }

    /// The contacts of the ball of `radius` whose centre is in the plane square to the edge
    /// (`tangent`) at `at`, between the faces that leave it along `into`.
    fn ball(
        &self,
        k: &Kernel,
        at: Point3,
        tangent: Vec3,
        into: [Vec3; 2],
        radius: f64,
        touch: f64,
    ) -> Result<Option<[Foot; 2]>> {
        let [d0, d1] = into;
        let bisector = (d0 + d1).unitize()?;
        // Each face's normal on the ball's side.
        let mut normals = [
            (bisector - d0 * d0.dot(bisector)).unitize()?,
            (bisector - d1 * d1.dot(bisector)).unitize()?,
        ];
        // The centre from the edge's point for a ball of radius 1, on the faces' tangent planes:
        // the radius over the sine of half the angle between them.
        let half = (0.5 * (1.0 - d0.dot(d1))).max(0.0).sqrt();
        let mut out = bisector * (1.0 / half);
        let mut feet = None;
        for part in GROWN {
            let r = radius * part;
            let start = out * r;
            let Some((centre, settled)) =
                self.settle(k, at, tangent, &mut normals, start, r, touch)?
            else {
                return Ok(None);
            };
            out = centre * (1.0 / r);
            feet = Some(settled);
        }
        // A contact behind the edge is another place the ball fits.
        Ok(feet.filter(|feet| {
            feet.iter()
                .zip(into)
                .all(|(f, d)| (f.point - at).dot(d) > 0.0)
        }))
    }

    /// The centre of a ball of radius `r`, from the edge's point `at`, by Newton's method from
    /// `start`, and its feet; `normals` go from each face's normal at the start's feet, on the
    /// ball's side, to the ones at its own. `None` where it does not settle.
    #[allow(clippy::too_many_arguments)]
    fn settle(
        &self,
        k: &Kernel,
        at: Point3,
        tangent: Vec3,
        normals: &mut [Vec3; 2],
        start: Vec3,
        r: f64,
        touch: f64,
    ) -> Result<Option<(Vec3, [Foot; 2])>> {
        let mut centre = start;
        for _ in 0..NEWTON_STEPS {
            let mut under = [None, None];
            let mut offsets = [0.0; 2];
            for (((slot, off), n), surface) in under
                .iter_mut()
                .zip(&mut offsets)
                .zip(normals.iter_mut())
                .zip(&self.surfaces)
            {
                let Some((foot, normal)) = surface.nearest(k, at + centre)? else {
                    return Ok(None);
                };
                *n = normal.unitize()? * if normal.dot(*n) < 0.0 { -1.0 } else { 1.0 };
                *off = n.dot(foot.point - at) + r;
                *slot = Some(foot);
            }
            let ([n0, n1], [Some(f0), Some(f1)]) = (*normals, under) else {
                return Ok(None);
            };
            // n . c = n . (foot - at) + r on each side, in the plane square to the edge
            let Some(next) = solve3([n0, n1, tangent], [offsets[0], offsets[1], 0.0]) else {
                return Ok(None);
            };
            let moved = next.distance(centre);
            centre = next;
            if moved <= 0.1 * touch {
                let foot = |n: Vec3, on: SurfaceFoot| Foot {
                    point: at + centre - n * r,
                    on,
                };
                return Ok(Some((centre, [foot(n0, f0), foot(n1, f1)])));
            }
        }
        Ok(None)
    }

    /// The chamfer's contacts at the edge's point `at`, parameter `t`, between the faces that
    /// leave it along `into`: on each face, the farther where either may be the first.
    fn chamfer(
        &self,
        k: &Kernel,
        b: &mut Brep,
        t: f64,
        at: Point3,
        into: [Vec3; 2],
    ) -> Result<Option<[Foot; 2]>> {
        let [d0, d1] = into;
        let wedge = det::acos(d0.dot(d1).clamp(-1.0, 1.0));
        let bends = section_bends(k, b, self.uses[0], self.uses[1], t)?.unwrap_or_default();
        let arcs = match &self.reach {
            Reach::Ball(_) => return Ok(None),
            Reach::Setback(d) => [
                chamfer_section::arc_at(bends[0], *d),
                chamfer_section::arc_at(bends[1], *d),
            ],
            Reach::Offsets(pairs) => {
                if pairs.is_empty() {
                    return Ok(None);
                }
                let farthest = |on: usize| {
                    pairs
                        .iter()
                        .map(|&r| chamfer_section::foot_of_offsets(wedge, bends, r, on))
                        .try_fold(0.0_f64, |far, arc| arc.map(|a| far.max(a)))
                };
                [farthest(0), farthest(1)]
            }
        };
        let [Some(a0), Some(a1)] = arcs else {
            return Ok(None);
        };
        let mut feet = [None, None];
        for (((slot, surface), (own, other)), (bend, arc)) in feet
            .iter_mut()
            .zip(&self.surfaces)
            .zip([(d0, d1), (d1, d0)])
            .zip([(bends[0], a0), (bends[1], a1)])
        {
            let [along, towards] = chamfer_section::point_along(bend, arc);
            let p = at + own * along + (other - own * own.dot(other)).unitize()? * towards;
            let Some((on, normal)) = surface.nearest(k, p)? else {
                return Ok(None);
            };
            let point = p.project_point_to_plane(on.point, normal);
            *slot = Some(Foot { point, on });
        }
        Ok(match feet {
            [Some(f0), Some(f1)] => Some([f0, f1]),
            _ => None,
        })
    }

    /// Whether the blend ends before `on`, a point of `face` past an end of the edge
    /// ([`first_covered`]).
    fn ends_before(
        &self,
        k: &Kernel,
        b: &mut Brep,
        goes_on: &[GoesOn],
        (face, on): (FaceId, Point3),
        touch: f64,
    ) -> Result<bool> {
        for x in goes_on {
            let past = (on - x.end).dot(x.leaving) < -touch;
            if x.edge == self.edge && x.face == face && past && !self.runs_out(k, b, x, touch)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether the contact line on the face that goes on at `x` meets the face's side there: the
    /// side, with the edges that carry it straight on, leads as far from the edge as the line
    /// lies. True too where the blend has no contact there, which is no room.
    fn runs_out(&self, k: &Kernel, b: &mut Brep, x: &GoesOn, touch: f64) -> Result<bool> {
        if x.straight {
            return Ok(false);
        }
        let far =
            self.leaving(k, true)?.0.distance(x.end) < self.leaving(k, false)?.0.distance(x.end);
        let t = self.interval.evaluate(if far { 1.0 } else { 0.0 });
        let Some(there) = self.contact(k, b, t, touch)? else {
            return Ok(true);
        };
        let strip = self.faces.iter().zip(there.into.iter().zip(&there.feet));
        let Some((_, (into, foot))) = strip.into_iter().find(|(f, _)| **f == x.face) else {
            return Ok(false);
        };
        let back = there.square(foot.point).dot(*into) - touch;
        let mut rest = topology_traverser::face_edges(b, x.face)?;
        rest.retain(|e| *e != self.edge);
        let (mut from, mut heading) = (x.end, None);
        while let Some((at, to, onward)) = next_side(k, b, &rest, from, heading, x.leaving, touch)?
        {
            if there.square(to).dot(*into) >= back {
                return Ok(true);
            }
            rest.retain(|e| *e != at);
            (from, heading) = (to, Some(onward));
        }
        Ok(false)
    }

    /// Whether the blend covers the point `on` of the face beside the edge where `pick` was
    /// picked: read in the plane square to the edge at its point nearest `on`, where `on` lies no
    /// farther from the edge than the blend touches the face, or `pick`, off the face, comes
    /// nearer a chamfer than the face. (A ball touches the face, so a point nearer the ball's
    /// near side than the face lies over the strip.) It does too where the blend has no contact.
    fn covers(
        &self,
        k: &Kernel,
        b: &mut Brep,
        pick: &Picked,
        on: Point3,
        touch: f64,
    ) -> Result<bool> {
        let t = q::edge_closest_point(k, b, self.edge, on)?.parameter;
        let Some(there) = self.contact(k, b, t, touch)? else {
            return Ok(true);
        };
        let back = there.square(on);
        let strip = self
            .faces
            .iter()
            .zip(there.into.iter().zip(&there.feet))
            .find(|(f, _)| **f == pick.face);
        if let Some((_, (into, foot))) = strip {
            if back.dot(*into) >= -touch
                && back.length() <= there.square(foot.point).length() + touch
            {
                return Ok(true);
            }
        }
        if matches!(self.reach, Reach::Ball(_)) {
            return Ok(false);
        }
        let [p0, p1] = there.feet.map(|f| there.square(f.point));
        let past = off_segment(there.square(pick.point), p0, p1);
        Ok(past <= pick.point.distance(on) + touch)
    }

    /// Where `on`, a point of `face`, lies past an end of the edge from which another edge of the
    /// chain (`beside` the face) goes on, and the face's corner there is a half turn or more, that
    /// other edge: round such a corner the blends cover only what both strips do, while in a
    /// corner of less than a half turn each strip runs on to the other's.
    fn past_a_corner<'a>(
        &self,
        k: &Kernel,
        b: &mut Brep,
        beside: &[&'a Rail],
        face: FaceId,
        on: Point3,
        touch: f64,
    ) -> Result<Option<&'a Rail>> {
        for far in [false, true] {
            let (end, leaving) = self.leaving(k, far)?;
            if (on - end).dot(leaving) >= -touch {
                continue;
            }
            let t = self.interval.evaluate(if far { 1.0 } else { 0.0 });
            let into = self.into_faces(k, b, t)?;
            let Some(into) = self.faces.iter().zip(into).find(|(f, _)| **f == face) else {
                continue;
            };
            for next in beside.iter().filter(|r| r.edge != self.edge) {
                for theirs in [false, true] {
                    let (from, on_from) = next.leaving(k, theirs)?;
                    if from.distance(end) <= touch && into.1.dot(on_from) <= FLAT {
                        return Ok(Some(*next));
                    }
                }
            }
        }
        Ok(None)
    }
}

/// The point and unit direction of `curve` at `t`, and the length of the derivative.
fn point_on(k: &Kernel, curve: &Curve, t: f64) -> Result<(Point3, Vec3, f64)> {
    let at = curve.evaluate(k, t, 1, true, false)?;
    let (Some(&p), Some(&d)) = (at.first(), at.get(1)) else {
        return Err(invalid("an edge beside a blend has no direction"));
    };
    Ok((p, d.unitize()?, d.length()))
}

/// The edge of `edges` that leaves `from` straight on along `heading`, or with none the one that
/// leans back the farthest from `leaving`: the edge, its other end and its direction there.
fn next_side(
    k: &Kernel,
    b: &Brep,
    edges: &[EdgeId],
    from: Point3,
    heading: Option<Vec3>,
    leaving: Vec3,
    touch: f64,
) -> Result<Option<(EdgeId, Point3, Vec3)>> {
    let mut best = None;
    let mut most = if heading.is_some() { STRAIGHT_ON } else { 0.0 };
    for &e in edges {
        let Some(curve) = edge::evaluation_curve(b, e)? else {
            continue;
        };
        let interval = edge::interval(b, e)?;
        let (p, d, _) = point_on(k, &curve, interval.evaluate(0.0))?;
        let (q, f, _) = point_on(k, &curve, interval.evaluate(1.0))?;
        for (start, out, to, onward) in [(p, d, q, f), (q, -f, p, -d)] {
            let along = heading.map_or_else(|| -out.dot(leaving), |h| out.dot(h));
            if start.distance(from) <= touch && along > most {
                most = along;
                best = Some((e, to, onward));
            }
        }
    }
    Ok(best)
}

/// The unit direction into the face of each of an edge's `uses`, square to the edge, at its
/// parameter `t`.
fn directions(k: &Kernel, b: &mut Brep, uses: [EdgeuseId; 2], t: f64) -> Result<[Vec3; 2]> {
    let mut one = |u| -> Result<Vec3> {
        evaluate_binormal(k, b, u, t, true, &BinormalOptions::default())?
            .binormal
            .unitize()
    };
    Ok([one(uses[0])?, one(uses[1])?])
}

/// The offsets off the faces (in the order of `uses`) of a chamfer of `size` along `edge` at
/// parameter `t`: on the faces' curves there where they are circles or lines all along the edge, and
/// where they are not, or take none of these sizes, on the straight section, as the fillet executive
/// measures them. Both ways round where `first` is not told; none where a
/// way has no chamfer.
fn offsets_at(
    k: &Kernel,
    b: &mut Brep,
    (edge, uses): (EdgeId, [EdgeuseId; 2]),
    faces: [FaceId; 2],
    t: f64,
    size: ChamferSize,
    first: Option<FaceId>,
) -> Result<Vec<[f64; 2]>> {
    let [d0, d1] = directions(k, b, uses, t)?;
    if d0.cross(d1).length() <= FLAT {
        return Ok(Vec::new());
    }
    let wedge = det::acos(d0.dot(d1).clamp(-1.0, 1.0));
    if let ChamferSize::DistanceAngle { angle, .. } = size {
        if angle + wedge >= PI {
            return Ok(Vec::new());
        }
    }
    let bends = if section_is_exact(k, b, edge, uses[0], uses[1])? {
        section_bends(k, b, uses[0], uses[1], t)?.unwrap_or_default()
    } else {
        [0.0; 2]
    };
    let mut out = Vec::new();
    for (face, swapped) in faces.into_iter().zip([false, true]) {
        if first.is_some_and(|f| f != face) {
            continue;
        }
        let along = |bends: [f64; 2]| if swapped { [bends[1], bends[0]] } else { bends };
        let offsets = match chamfer_section::offsets(wedge, along(bends), size)? {
            Section::Fits(r) => Ok(r),
            // One of the straight section's may be 0 or less, where a foot lies square under the
            // other: distances 1 and 2 at 60 degrees, or any angle of 90.
            Section::NoChamfer(_) => {
                ChamferDefinition::new(size, wedge).and_then(|straight| straight.offsets())
            }
        };
        match offsets {
            Ok(r) => out.push(along(r)),
            Err(_) => return Ok(Vec::new()),
        }
    }
    Ok(out)
}

/// The distance from `p` to the segment from `a` to `b`.
fn off_segment(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let along = b - a;
    let long = along.length_squared();
    let t = if long > 0.0 {
        ((p - a).dot(along) / long).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance(a + along * t)
}

/// Where a contact stands on its face.
#[derive(Clone, Copy, PartialEq)]
enum Stand {
    /// On the face, off its outline, and this far outside the strips of the other blended edges
    /// that count (infinite where none does).
    On(f64),
    /// Over or on a side that starts at an end of the edge, or past it.
    Past,
}

/// A point of the edge with its two contacts.
#[derive(Clone, Copy)]
struct Station {
    fraction: f64,
    tangent: Vec3,
    points: [Point3; 2],
    stands: [Stand; 2],
}

/// The outline of the face on one side of a blended edge, without the edge.
struct Outline {
    /// The edges that start at an end of the blended edge.
    sides: Vec<EdgeId>,
    /// The face's other edges, less those of the same chain.
    others: Vec<EdgeId>,
    /// All of them.
    all: Vec<EdgeId>,
}

impl Outline {
    fn read(b: &Brep, edge: EdgeId, chain: &[Rail], face: FaceId) -> Result<Self> {
        let ends = edge::vertices(b, edge, None)?;
        let (mut sides, mut others) = (Vec::new(), Vec::new());
        for g in topology_traverser::face_edges(b, face)? {
            // A closed face's own seam is no edge of the face.
            if g == edge || sides.contains(&g) || others.contains(&g) || vertex::is_seam_edge(b, g)?
            {
                continue;
            }
            if edge::vertices(b, g, None)?
                .iter()
                .any(|v| v.is_some() && ends.contains(v))
            {
                sides.push(g);
            } else if !chain.iter().any(|r| r.edge == g) {
                others.push(g);
            }
        }
        let all = sides.iter().chain(&others).copied().collect();
        Ok(Outline { sides, others, all })
    }
}

/// A blended edge's two contact lines being followed along it.
struct Follow<'a> {
    chains: &'a [Vec<Rail>],
    own: usize,
    rail: &'a Rail,
    outlines: [Outline; 2],
    id: BrepId,
    touch: f64,
    /// How many stations have been read, all the work there is.
    stations: Cell<usize>,
}

impl<'a> Follow<'a> {
    fn new(
        b: &Brep,
        chains: &'a [Vec<Rail>],
        own: usize,
        rail: &'a Rail,
        id: BrepId,
        touch: f64,
    ) -> Result<Self> {
        let chain = chains.get(own).map_or(&[][..], Vec::as_slice);
        let [f0, f1] = rail.faces;
        Ok(Follow {
            chains,
            own,
            rail,
            outlines: [
                Outline::read(b, rail.edge, chain, f0)?,
                Outline::read(b, rail.edge, chain, f1)?,
            ],
            id,
            touch,
            stations: Cell::new(0),
        })
    }

    /// Whether both contact lines stay on their faces and clear, from one end of the edge to the
    /// other but where each runs off over a side at the edge's ends.
    fn stays_on(&self, k: &mut Kernel, b: &mut Brep) -> Result<bool> {
        let middle = self.rail.interval.evaluate(0.5);
        let long = self.rail.point(k, middle)?.2 * self.rail.interval.length();
        // An edge no longer than a few of those steps is read at its quarters.
        let near = if long > 4.0 * IN_FROM_THE_END * self.touch {
            IN_FROM_THE_END * self.touch / long
        } else {
            0.25
        };
        let mut stretches = Vec::new();
        let Some(first) = self.station(k, b, near)? else {
            return Ok(false);
        };
        let mut from = first;
        for i in 1..=PIECES {
            let part = f64::from(i) / f64::from(PIECES);
            let Some(to) = self.station(k, b, near + (1.0 - 2.0 * near) * part)? else {
                return Ok(false);
            };
            stretches.push((from, to));
            from = to;
        }
        stretches.reverse();
        let mut line = vec![first];
        while let Some((from, to)) = stretches.pop() {
            if self.is_a_point(&from, &to) {
                line.push(to);
                continue;
            }
            if self.stations.get() >= MOST_STATIONS {
                return Err(SolidError::Unsupported {
                    operation: OP,
                    reason: "a contact line runs along an edge of the face it lies on",
                });
            }
            let Some(middle) = self.station(k, b, 0.5 * (from.fraction + to.fraction))? else {
                return Ok(false);
            };
            if self.clear_between(k, b, &from, &middle, &to)? {
                line.push(middle);
                line.push(to);
            } else {
                stretches.push((middle, to));
                stretches.push((from, middle));
            }
        }
        // On the face in one stretch: off it at the ends alone.
        let one_stretch = |on: &dyn Fn(&Station) -> bool| {
            let first = line.iter().position(on);
            let last = line.iter().rposition(on);
            match (first, last) {
                (Some(first), Some(last)) => {
                    line.get(first..=last).is_some_and(|x| x.iter().all(on))
                }
                _ => false,
            }
        };
        let on = |s: Stand| matches!(s, Stand::On(_));
        Ok(one_stretch(&|s| on(s.stands[0])) && one_stretch(&|s| on(s.stands[1])))
    }

    /// The contacts at `fraction` of the edge; `None` where the blend has no room there: no
    /// contact, or one on an edge of the face that is no side, or in another chain's strip.
    fn station(&self, k: &mut Kernel, b: &mut Brep, fraction: f64) -> Result<Option<Station>> {
        self.stations.set(self.stations.get().saturating_add(1));
        let t = self.rail.interval.evaluate(fraction);
        let Some(there) = self.rail.contact(k, b, t, self.touch)? else {
            return Ok(None);
        };
        let mut stands = [Stand::Past; 2];
        for ((slot, foot), (face, outline)) in stands
            .iter_mut()
            .zip(there.into.into_iter().zip(&there.feet))
            .zip(self.rail.faces.iter().zip(&self.outlines))
        {
            let Some(stand) = self.stand(k, b, *face, outline, (there.at, foot.0, foot.1))? else {
                return Ok(None);
            };
            *slot = stand;
        }
        Ok(Some(Station {
            fraction,
            tangent: there.tangent,
            points: there.feet.map(|f| f.point),
            stands,
        }))
    }

    /// How `foot`, `into` the face from the edge's point `at`, stands on `face`; `None` where it
    /// has no room ([`Follow::station`]).
    fn stand(
        &self,
        k: &mut Kernel,
        b: &mut Brep,
        face: FaceId,
        outline: &Outline,
        (at, into, foot): (Point3, Vec3, &Foot),
    ) -> Result<Option<Stand>> {
        let touch = self.touch;
        if off_edges(k, b, &outline.sides, foot.point)? <= touch {
            return Ok(Some(Stand::Past));
        }
        if off_edges(k, b, &outline.others, foot.point)? <= touch {
            return Ok(None);
        }
        let on_the_surface = foot.point.distance(foot.on.point) <= touch;
        if !on_the_surface || !holds(q::face_classify_uv(k, b, face, foot.on.uv)?) {
            return Ok(Some(Stand::Past));
        }
        // Where the edge bends in over its own strip, the blend would run through itself.
        let setback = foot.point.distance(at);
        let own = q::edge_closest_point(k, b, self.rail.edge, foot.point)?;
        if own.closest.distance < setback - touch {
            return Ok(None);
        }
        let mut clear = f64::INFINITY;
        let on_the_face = |r: &&Rail| r.beside(face) && r.edge != self.rail.edge;
        for (j, chain) in self.chains.iter().enumerate() {
            for rail in chain.iter().filter(on_the_face) {
                let near = q::edge_closest_point(k, b, rail.edge, foot.point)?;
                // Of its own chain, an edge counts that faces this one over the face. One that goes
                // on from this one doesn't: their strips meet at the corner.
                if j == self.own {
                    if outline.sides.contains(&rail.edge) {
                        continue;
                    }
                    let theirs = rail.into_faces(k, b, near.parameter)?;
                    let mut beside = rail.faces.iter().zip(theirs);
                    if !beside.any(|(f, d)| *f == face && d.dot(into) < -FLAT)
                        || self.round_the_corner(k, b, outline, foot.point, setback)?
                    {
                        continue;
                    }
                }
                let Some(there) = rail.contact(k, b, near.parameter, touch)? else {
                    return Ok(None);
                };
                for (f, theirs) in rail.faces.iter().zip(&there.feet) {
                    if *f == face {
                        clear = clear.min(near.closest.distance - theirs.point.distance(there.at));
                    }
                }
            }
        }
        Ok((clear > touch).then_some(Stand::On(clear)))
    }

    /// Whether `p`, `setback` from the edge, lies nearer one that goes on from it: past the line
    /// where the two edges' strips meet, the other's blend takes over.
    fn round_the_corner(
        &self,
        k: &Kernel,
        b: &Brep,
        outline: &Outline,
        p: Point3,
        setback: f64,
    ) -> Result<bool> {
        let chain = self.chains.get(self.own).map_or(&[][..], Vec::as_slice);
        let mut next = Vec::new();
        for e in &outline.sides {
            if chain.iter().any(|r| r.edge == *e) {
                next.push(*e);
            }
        }
        Ok(off_edges(k, b, &next, p)? < setback)
    }

    /// Whether the stretch from `a` to `b` is too short to tell its ends apart.
    fn is_a_point(&self, a: &Station, b: &Station) -> bool {
        a.points
            .iter()
            .zip(&b.points)
            .all(|(p, q)| p.distance(*q) <= self.touch)
    }

    /// Whether neither contact line meets its face's outline, or another chain's strip, between
    /// `from` and `to`, `middle` halfway between them.
    fn clear_between(
        &self,
        k: &mut Kernel,
        b: &mut Brep,
        from: &Station,
        middle: &Station,
        to: &Station,
    ) -> Result<bool> {
        if from.tangent.dot(to.tangent) < LEAST_TURN {
            return Ok(false);
        }
        let [p0, p1] = from.points;
        let [m0, m1] = middle.points;
        let [q0, q1] = to.points;
        let [s0, s1] = from.stands;
        let [t0, t1] = middle.stands;
        let [u0, u1] = to.stands;
        for ((p, m, q), stands, outline) in [
            ((p0, m0, q0), [s0, t0, u0], &self.outlines[0]),
            ((p1, m1, q1), [s1, t1, u1], &self.outlines[1]),
        ] {
            let margins = match stands {
                [Stand::Past, Stand::Past, Stand::Past] => continue,
                [Stand::On(a), Stand::On(c), Stand::On(e)] => [a, c, e],
                _ if p.distance(q) <= self.touch => continue,
                _ => return Ok(false),
            };
            let bow = off_segment(m, p, q);
            if chord_off(k, b, self.id, &outline.all, (p, q), self.touch)? <= self.touch + 2.0 * bow
            {
                return Ok(false);
            }
            // Beside another strip over a part of the stretch: until that is told apart.
            let beside = margins.iter().filter(|m| m.is_finite()).count();
            if beside > 0 && beside < 3 && p.distance(q) > self.touch {
                return Ok(false);
            }
            let [a, c, e] = margins;
            // The margin's own bow, twice: it is straight between straight edges.
            if beside == 3 && a.min(c).min(e) <= self.touch + 2.0 * (c - 0.5 * (a + e)).abs() {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Whether a point classified so against a face lies on it.
fn holds(class: PointClassType) -> bool {
    matches!(
        class,
        PointClassType::Face
            | PointClassType::Edge
            | PointClassType::Edgeuse
            | PointClassType::Vertex
    )
}

/// The distance from `p` to the nearest of `edges`; infinite for none.
fn off_edges(k: &Kernel, b: &Brep, edges: &[EdgeId], p: Point3) -> Result<f64> {
    let mut off = f64::INFINITY;
    for &e in edges {
        off = off.min(q::edge_closest_point(k, b, e, p)?.closest.distance);
    }
    Ok(off)
}

/// The distance from the segment between `p` and `r` to the nearest of `edges`; infinite for
/// none.
fn chord_off(
    k: &mut Kernel,
    b: &mut Brep,
    id: BrepId,
    edges: &[EdgeId],
    (p, r): (Point3, Point3),
    touch: f64,
) -> Result<f64> {
    if edges.is_empty() {
        return Ok(f64::INFINITY);
    }
    // One point but for the rounding: a line shrunk to the middle of a round face.
    if p.distance(r) <= touch {
        return off_edges(k, b, edges, p);
    }
    let curve = Curve::from(create_line_segment(p, r)?);
    let interval = curve.natural_interval();
    let probe = q::Probe::Curve {
        curve: &curve,
        interval,
    };
    Ok(q::closest_to_members(k, b, id, &[], edges, probe)?.distance)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::boolean::api_brep::boolean;
    use crate::geom::a_object::BooleanOperation;
    use crate::primitive::api_primitives::{create_box, create_cylinder, create_wedge};

    const TOUCH: f64 = 1e-5;

    fn joined(k: &mut Kernel, a: Brep, b: Brep, how: BooleanOperation) -> Brep {
        boolean(k, a, b, how).unwrap().result
    }

    /// The edge whose middle is `at`, and the faces beside it.
    fn edge_at(k: &Kernel, b: &Brep, at: Point3) -> (EdgeId, Vec<FaceId>) {
        let e = b
            .edges()
            .ids()
            .find(|&e| {
                let curve = edge::evaluation_curve(b, e).unwrap().unwrap();
                let t = edge::interval(b, e).unwrap().evaluate(0.5);
                curve.evaluate_point(k, t).unwrap().distance(at) < 1e-6
            })
            .unwrap();
        (e, edge::faces(b, e, None).unwrap())
    }

    /// A step, 15 along y: a floor z = 3 from x = 4 to 10 and a wall x = 4 from z = 3 to 8, their
    /// edge between them; with a slot through the floor from x = 8 out, y 5.1 to 5.3.
    fn step(k: &mut Kernel, slot: bool) -> (Brep, EdgeId, [FaceId; 2]) {
        let base = create_box(k, Point3::ZERO, 10.0, 15.0, 3.0).unwrap();
        let tower = create_box(k, Point3::ZERO, 4.0, 15.0, 8.0).unwrap();
        let mut b = joined(k, base, tower, BooleanOperation::Union);
        if slot {
            let cutter = create_box(k, Point3::new(8.0, 5.1, -1.0), 3.0, 0.2, 5.0).unwrap();
            b = joined(k, b, cutter, BooleanOperation::Difference);
        }
        let (e, faces) = edge_at(k, &b, Point3::new(4.0, 7.5, 3.0));
        let [f, g] = faces[..] else {
            panic!("{faces:?}")
        };
        let floor_first = q::closest_to_members(
            k,
            &mut b,
            BrepId::from_index(0),
            &[f],
            &[],
            q::Probe::Point(Point3::new(9.0, 1.0, 3.0)),
        )
        .unwrap()
        .distance
            < 1e-6;
        let faces = if floor_first { [f, g] } else { [g, f] };
        (b, e, faces)
    }

    fn fits(k: &mut Kernel, b: &mut Brep, edge: EdgeId, size: BlendSize) -> bool {
        let chains = [vec![BlendedEdge { edge, size }]];
        edges_have_room(k, b, BrepId::from_index(0), &chains, TOUCH).unwrap()
    }

    /// Whether a blend has room along `edge`, and the stations read to tell.
    fn stations(k: &mut Kernel, b: &mut Brep, edge: EdgeId, size: BlendSize) -> (bool, usize) {
        let chains = read(k, b, &[vec![BlendedEdge { edge, size }]], TOUCH).unwrap();
        let follow =
            Follow::new(b, &chains, 0, &chains[0][0], BrepId::from_index(0), TOUCH).unwrap();
        let stays = follow.stays_on(k, b).unwrap();
        (stays, follow.stations.get())
    }

    /// Between square faces a round of r touches each r from the edge, a chamfer at its own
    /// distances, one of distance d and angle a at d and d tan a: so the 5 high wall is the least
    /// for a round, and 5.5 fits on the 6 wide floor alone (5.5 tan 30° = 3.175, 5.5 tan 45° = 5.5).
    #[test]
    fn a_blend_has_room_up_to_the_far_edges_of_its_faces() {
        let mut k = Kernel::default();
        let (mut b, e, [floor, wall]) = step(&mut k, false);
        let sized = |size, first| BlendSize::Chamfer { size, first };
        let two = ChamferSize::Distances([5.5, 4.5]);
        let lean = |angle: f64| ChamferSize::DistanceAngle {
            distance: 5.5,
            angle: angle.to_radians(),
        };
        for (size, want) in [
            (BlendSize::Round(4.9), true),
            (BlendSize::Round(5.1), false),
            (sized(ChamferSize::Distances([4.9; 2]), None), true),
            (sized(ChamferSize::Distances([5.1; 2]), None), false),
            (sized(two, Some(floor)), true),
            (sized(two, Some(wall)), false),
            (sized(two, None), false),
            (sized(lean(30.0), Some(floor)), true),
            (sized(lean(45.0), Some(floor)), false),
        ] {
            assert_eq!(fits(&mut k, &mut b, e, size), want, "{size:?}");
        }
        // The ends of the four even pieces and their middles answer for straight lines.
        assert_eq!(
            stations(&mut k, &mut b, e, BlendSize::Round(4.9)),
            (true, 9)
        );
    }

    /// A block whose side, 12 long, leans over its foot, 10 wide, at 60 degrees. A chamfer of distances
    /// 1 and 2 there has the offsets (2 - 1 cos 60°) / sin 60° = √3 and (1 - 2 cos 60°) / sin 60° = 0:
    /// one foot lies square under the other. One of distance d at 90° is the same, d and
    /// d / cos 60° = 2d. Both have room, up to 2d = 10, the foot's width.
    #[test]
    fn a_chamfer_square_to_one_of_its_faces_has_room() {
        let mut k = Kernel::default();
        let lean = PI / 3.0;
        let (up, over) = (12.0 * det::sin(lean), 12.0 * det::cos(lean));
        let dims = [10.0, up, 15.0];
        let mut b =
            create_wedge(&mut k, Point3::ZERO, dims, [over, 10.0 + over], [0.0, 15.0]).unwrap();
        let (edge, faces) = edge_at(&k, &b, Point3::new(0.0, 0.0, 7.5));
        let square = |distance: f64| ChamferSize::DistanceAngle {
            distance,
            angle: 0.5 * PI,
        };
        let sizes = [
            (ChamferSize::Distances([1.0, 2.0]), true),
            (square(1.0), true),
            (square(4.9), true),
            (square(6.1), false),
        ];
        for (size, want) in sizes {
            for first in [None, Some(faces[0]), Some(faces[1])] {
                let size = BlendSize::Chamfer { size, first };
                assert_eq!(fits(&mut k, &mut b, edge, size), want, "{size:?}");
            }
        }
    }

    /// The slot starts 4 from the edge and is 0.2 of its 15 wide: a round touches the floor before
    /// it up to a radius of 4, and beyond that along a line that crosses it.
    #[test]
    fn a_contact_line_that_crosses_a_narrow_slot_has_no_room() {
        let mut k = Kernel::default();
        let (mut b, e, _) = step(&mut k, true);
        assert!(fits(&mut k, &mut b, e, BlendSize::Round(3.9)));
        assert!(!fits(&mut k, &mut b, e, BlendSize::Round(4.1)));
    }

    /// A boss of radius 10, 15 high, on a round plate of radius 20: a round of r along its foot, a
    /// closed edge, touches the plate on the circle of radius 10 + r, on it up to r = 10, and the
    /// boss r up, below its top. It covers what is nearer the boss than that circle.
    #[test]
    fn a_round_about_a_boss_has_room_up_to_the_rim_of_its_plate() {
        let mut k = Kernel::default();
        let plate = create_cylinder(&mut k, Point3::ZERO, 20.0, 5.0).unwrap();
        let boss = create_cylinder(&mut k, Point3::ZERO, 10.0, 20.0).unwrap();
        let mut b = joined(&mut k, plate, boss, BooleanOperation::Union);
        let foot = |b: &Brep, p: Point3| {
            let on = |e: &EdgeId| {
                let there = q::edge_closest_point(&Kernel::default(), b, *e, p).unwrap();
                there.closest.distance < 1e-6
            };
            b.edges().ids().find(on).unwrap()
        };
        let e = foot(&b, Point3::new(0.0, 10.0, 5.0));
        assert!(fits(&mut k, &mut b, e, BlendSize::Round(9.9)));
        assert!(fits(&mut k, &mut b, e, BlendSize::Round(9.999)));
        assert!(!fits(&mut k, &mut b, e, BlendSize::Round(10.1)));
        // A stretch of angle a on the circle of radius R strays R a^2 / 8 from its chord, a quarter
        // of that at half the length, so with 20 - R to the rim it is taken whole from
        // a = 2 sqrt((20 - R) / R): pi sqrt(R / (20 - R)) stretches, 13.7, 44.3 and 444, or the next
        // of 4, 8, 16, ... Each asks its middle, and so did each it was halved from.
        for (radius, stretches) in [(9.0, 16), (9.9, 64), (9.999, 512)] {
            let read = 5 + 2 * stretches - 4;
            assert_eq!(
                stations(&mut k, &mut b, e, BlendSize::Round(radius)),
                (true, read),
                "{radius}"
            );
        }

        let rim = foot(&b, Point3::new(0.0, 20.0, 5.0));
        let beside = edge::faces(&b, rim, None).unwrap();
        let faces = edge::faces(&b, e, None).unwrap();
        let top = *faces.iter().find(|f| beside.contains(f)).unwrap();
        let picked = |out: f64| Picked {
            face: top,
            point: Point3::new(0.0, -out, 5.0),
        };
        let size = BlendSize::Round(3.0);
        let chains = [vec![BlendedEdge { edge: e, size }]];
        let id = BrepId::from_index(0);
        let picks = [picked(13.1), picked(12.9)];
        let covered = first_covered(&mut k, &mut b, id, &chains, &[], &picks, TOUCH).unwrap();
        assert_eq!(covered, Some(1));
    }

    /// The mouth of a slot 2.5 wide and 5 deep in the side of a wall 8 high, on a floor: the seam of
    /// slot and floor runs in, across and out again, so the floor between the two long edges takes
    /// two strips of r: 1.2 each fits, 1.3 doesn't, though each contact line lies on the floor.
    #[test]
    fn a_seam_that_doubles_back_needs_room_for_both_its_strips() {
        let mut k = Kernel::default();
        let floor = create_box(&mut k, Point3::ZERO, 20.0, 15.0, 3.0).unwrap();
        let wall = create_box(&mut k, Point3::ZERO, 10.0, 15.0, 8.0).unwrap();
        let mut b = joined(&mut k, floor, wall, BooleanOperation::Union);
        let slot = create_box(&mut k, Point3::new(5.0, 6.0, 3.0), 6.0, 2.5, 6.0).unwrap();
        b = joined(&mut k, b, slot, BooleanOperation::Difference);
        let middles = [[7.5, 6.0, 3.0], [5.0, 7.25, 3.0], [7.5, 8.5, 3.0]];
        let seam = middles.map(|[x, y, z]| edge_at(&k, &b, Point3::new(x, y, z)).0);
        for (radius, want) in [(1.2, true), (1.3, false)] {
            let size = BlendSize::Round(radius);
            let chains = [seam.map(|edge| BlendedEdge { edge, size }).to_vec()];
            let id = BrepId::from_index(0);
            assert_eq!(
                edges_have_room(&mut k, &mut b, id, &chains, TOUCH).unwrap(),
                want,
                "{radius}"
            );
        }
    }
}
