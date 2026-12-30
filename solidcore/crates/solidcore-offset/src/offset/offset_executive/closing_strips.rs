//! Strips whose inset closes along a part of their length, split there on the private copy a
//! cavity is made from (solidcraft#34749).
//!
//! Not upstream. A strip is a face of four edges, each shared with one other face, between two
//! opposite ones (its rails) on two kept neighbours N1 and N2: the low upright band a loft's
//! straight foot leaves under its curved wall. Its inset P' lies between the lines P' ∩ N1' and
//! P' ∩ N2', and is as wide there as the strip less what the wall takes at its two rails. Where
//! the wall above a 3 mm foot leans, that width changes along the foot, and a wall about as thick
//! as the foot is high closes the inset along one part of the strip and leaves it open along the
//! rest. The offset cannot tell the two apart in one face: the inset's loop crosses itself at the
//! end of the open part, at a fraction of a degree, and the walls beside the closed part, which
//! meet each other there, were trimmed to a face that does not exist.
//!
//! **What is done.** In each section across the strip the two corners P' ∩ N1' and P' ∩ N2' are
//! worked out from the surfaces ([`Shape::width`]). The sections are square to the rail along it
//! and lean onto the strip's two ends ([`End`]), so they run over its inset, no less and no more.
//! The closed parts are where the width is at most the body's tolerance. The strip is split
//! across at each end of such a part, on the private copy only, so each piece is closed along its
//! whole length or open along it. A closed piece gets no offset face: its neighbours' offsets are
//! mated across it, as across a plane strip that closes whole (`eliminated_strip`). The open
//! pieces are offset as any face. A strip closed along its whole length is not split.
//!
//! The split lies in the section of its corner, on the strip's own surface: it only says which
//! neighbours meet across the piece. At the corner where the open part ends the three insets
//! cross at a fraction
//! of a degree, so the point is worked out from all three here ([`Splits::corners`]) and every
//! edge there ends at it. Where a face at a strip's end is a strip between the same two neighbours
//! too, as the four-sided end of a three-sided prism with one corner cut off is, both close at the
//! edge between them; that is one event, and only the strip whose rails run side by side is split
//! there ([`count_once`]). A part so short, or so narrow, that the neighbours' insets run on past
//! it meet within the tolerance of the strip's has no face of its own and counts as closed
//! ([`Shape::is_thin`]). The body the cavity is taken from keeps its strip in one piece.
//!
//! **When.** For an inward shell of a body with a strip that closes along a part of its length
//! ([`any`]), told from its faces before anything is offset (#40644). A body whose strips each close
//! whole or not at all is left alone: the offset has its own ways for a face with no inset
//! (`eliminated_strip`, `extinct_branches`). The strip is judged by its own two neighbours alone, so what
//! lies beyond them can still make the shell wrong: a round hole whose wall, moved in, comes back
//! out past a pocket's next side loses that part of its wall (`short_wall` leaves such a strip to
//! the refusal). A shell made here is therefore taken only where its cavity keeps the wall's
//! distance from every face that is not open. The sections only propose what is closed, too: a strip
//! that opens for less than the space between two of them shows as a cavity that comes nearer to it
//! than the wall. Both are proved on the cavity itself, over the whole of its edges and faces
//! ([`keeps_wall`]).
//!
//! References: O. Aichholzer, F. Aurenhammer, D. Alberts, B. Gärtner, "A novel type of skeleton
//! for polygons", J. UCS 1(12) (1995) 752–761 (the edge event; see `eliminated_strip`).
//!
//! Bounds: no recursion; [`SECTIONS`] sections a strip (its two ends where the strip and its
//! neighbours are planes: the width then changes evenly along it), [`STEPS`] steps a corner,
//! [`HALVINGS`] halvings an end. A closed part shorter than the space between two sections can
//! be missed: such a shell is refused as before.

use super::cavity::material_told;
use super::p1::ignored_unless_defect;
use super::p2::select_offset_faceuse;
use super::round_end::RoundEnds;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::heal::stitch::p1::make_vertex_split_edge;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType};
use crate::query::api_queries::brep_is_manifold_solid;
use crate::query::brep::BrepClassifier;
use crate::query::contact::{Clear, FaceClearance, FaceInside};
use crate::query::distance_bound::face_distance_lower_bound;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::surface::exact_pieces::trim_unsnapped;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p2::create_missing_uv_trim_curves;
use crate::topology::brep::p5::{make_edge_in_face_with_uv_curve, EdgeInFace};
use crate::topology::edgeuse::{p1 as eu, p2 as eu2, p3 as eu3};
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const OP: &str = "offset::offset_executive::closing_strips";

/// The sections a strip's width is worked out in, evenly spaced along it.
const SECTIONS: u32 = 64;
/// The most steps the point at the wall's distance from two faces is worked out in.
const STEPS: usize = 48;
/// The steps of a corner that follow the tangent planes alone. Where a wall is about as thick as the
/// radius of a hollow face, or thicker, such steps go round the foot and never settle: the ones after
/// these take the face's curvature in.
const TANGENT_STEPS: usize = 8;
/// The halvings that find where between two sections a strip closes.
const HALVINGS: usize = 40;
/// The sections the part of a strip between its end and a closed run is looked at in.
const THIN_SECTIONS: u32 = 8;
/// The sine under which two faces are parallel in a section: the corner of their offsets then
/// lies far from the strip, or nowhere.
const PARALLEL: f64 = 1e-7;
/// The pieces of a rail that are each looked at for where it crosses a section. A rail that runs
/// round an axis crosses it twice, and an eighth of a turn never does.
const PIECES: u32 = 8;
/// The part of the body's tolerance a corner may still move by when its steps have settled.
const SETTLED: f64 = 1e-3;
/// The cosine between a strip's rail and the normal of the face at its end under which the strip
/// does not end on that face: it runs on into it.
const ENDS: f64 = 0.1;
/// The cosine of the angle between two opposite edges of a face, at either end, under which they do
/// not run side by side and are no rails: an eighth of a turn.
const SIDE_BY_SIDE: f64 = core::f64::consts::FRAC_1_SQRT_2;
/// The sine of the angle up to which a plane counts as along a cylinder's axis.
const ALONG_AXIS: f64 = 1e-9;
/// How many times the body's tolerance long a part at a strip's end must be to be a piece of its
/// own. A shorter one is no wider than the tolerance unless its rails part at once.
const SHORTEST: f64 = 10.0;

/// What the splits of a copy's closing strips leave to its offset.
#[derive(Default)]
pub(super) struct Splits {
    /// Each piece closed along its whole length, and its rails: the edges its neighbours'
    /// offsets are mated across.
    pub(super) closed: Vec<(FaceId, [EdgeId; 2])>,
    /// For the two ends of each split, the point inside at the wall's distance from the strip
    /// and from both its neighbours: the one corner where the offsets of the three meet. They
    /// cross there at a fraction of a degree, so a crossing found from two of them alone lies
    /// up to hundredths of a millimetre along the edge from the other two's.
    pub(super) corners: Vec<(VertexId, Point3)>,
}

/// A strip that may close: its face, its two rails, and the two edges at its ends.
struct Strip {
    face: FaceId,
    rails: [Rail; 2],
    ends: [Rail; 2],
}

/// An edge of a strip, and the face across it.
#[derive(Clone, Copy)]
struct Rail {
    edge: EdgeId,
    /// The edge's use on the strip, and its use on the face across it.
    uses: [EdgeuseId; 2],
    beside: FaceId,
}

/// The surface of a face of the copy, and the way the inset moves it along its own normal.
pub(super) struct Side {
    surface: Surface,
    domain: Extent2d,
    inward: f64,
}

impl Side {
    /// The point at `uv`, the surface's two directions there and its unit normal, turned the way
    /// the inset moves it. `None` where the normal vanishes.
    fn at(&self, k: &Kernel, uv: Point2) -> Result<Option<(Point3, [Vec3; 2], Vec3)>> {
        let d = self
            .surface
            .evaluate(k, uv, 1, 1, EvaluateFlags::default())?;
        let get = |i: usize, j: usize| d.get(i).and_then(|row| row.get(j)).copied();
        let (Some(s), Some(su), Some(sv)) = (get(0, 0), get(1, 0), get(0, 1)) else {
            return Ok(None);
        };
        Ok(su
            .cross(sv)
            .unitize()
            .ok()
            .map(|n| (s, [su, sv], n * self.inward)))
    }

    /// One step from the foot `uv` towards that of `p`, held in the surface's domain: past its
    /// boundary the surface goes on along its tangent plane there, as an offset face is extended.
    /// `bend`: what the surface's curvature adds to the square of the way ([`Self::bend`]).
    fn step(
        &self,
        uv: Point2,
        s: Point3,
        [su, sv]: [Vec3; 2],
        p: Point3,
        bend: [f64; 3],
    ) -> Point2 {
        let r = p - s;
        let flat = [su.dot(su), su.dot(sv), sv.dot(sv)];
        let [uu, both, vv] = bend;
        let [e, f, g] = [flat[0] - uu, flat[1] - both, flat[2] - vv];
        // (past the face's own centre the way has no least length there: along the tangent plane)
        let [e, f, g] = if e > 0.0 && e * g - f * f > 0.0 {
            [e, f, g]
        } else {
            flat
        };
        let det = e * g - f * f;
        if det.is_nan() || det <= 0.0 {
            return uv;
        }
        let (a, b) = (r.dot(su), r.dot(sv));
        self.domain.clamp_point(Point2::new(
            uv.x + (a * g - b * f) / det,
            uv.y + (b * e - a * f) / det,
        ))
    }
}

impl Side {
    /// The surface's second derivatives at `uv`, along `uu`, `uv` and `vv`, each times `r`, the way
    /// from the surface's point there; nought where it has none.
    fn bend(&self, k: &Kernel, uv: Point2, r: Vec3) -> Result<[f64; 3]> {
        let d = self
            .surface
            .evaluate(k, uv, 2, 2, EvaluateFlags::default())?;
        Ok([(2, 0), (1, 1), (0, 2)].map(|(i, j)| {
            let second = d.get(i).and_then(|row| row.get(j));
            second
                .map(|s| s.dot(r))
                .filter(|x| x.is_finite())
                .unwrap_or(0.0)
        }))
    }
}

/// A section across a strip: the plane through `through` square to the unit `along`.
#[derive(Clone, Copy)]
pub(super) struct Section {
    pub(super) through: Point3,
    pub(super) along: Vec3,
}

/// The point of `section` at `wall` inside both `sides`, by Newton's method on their signed
/// distances (whose gradients are the normals at the feet) from the feet `from`. The feet follow
/// the tangent planes first, and the faces' curvature where that does not settle
/// ([`TANGENT_STEPS`]; pinned by `the_corner_of_two_curved_offsets_is_where_they_meet`). `None` where the
/// sides are parallel in the section and do not run on into each other, or the steps do not
/// settle.
pub(super) fn corner(
    k: &Kernel,
    sides: [&Side; 2],
    from: [Point2; 2],
    section: Section,
    wall: f64,
    tol: f64,
) -> Result<Option<Point3>> {
    let Section { through, along } = section;
    let [side_a, side_b] = sides;
    let [mut uv_a, mut uv_b] = from;
    let mut last: Option<(Point3, Point3, Point3)> = None;
    for step in 0..STEPS {
        let (Some((s_a, d_a, n_a)), Some((s_b, d_b, n_b))) =
            (side_a.at(k, uv_a)?, side_b.at(k, uv_b)?)
        else {
            return Ok(None);
        };
        let det = n_a.dot(n_b.cross(along));
        if det.is_nan() || det.abs() <= PARALLEL {
            // faces that run on smoothly into each other here: the corner is the rail's offset
            let (a, b) = (s_a + n_a * wall, s_b + n_b * wall);
            return Ok((a.distance(b) <= tol).then_some((a + b) * 0.5));
        }
        let c_a = wall + n_a.dot(s_a - through);
        let c_b = wall + n_b.dot(s_b - through);
        let p = through + (n_b.cross(along) * c_a + along.cross(n_a) * c_b) / det;
        if ![p.x, p.y, p.z].iter().all(|x| x.is_finite()) {
            return Ok(None);
        }
        // (feet that step to and fro can give one point again and again, which is over neither: they
        // have to stay as well, #40645 review; pinned by `feet_that_step_to_and_fro_are_no_corner`)
        let stays = |(q, a, b): (Point3, Point3, Point3)| {
            q.distance(p) <= tol * SETTLED && a.distance(s_a) <= tol && b.distance(s_b) <= tol
        };
        if last.is_some_and(stays) {
            return Ok(Some(p));
        }
        last = Some((p, s_a, s_b));
        let [bend_a, bend_b] = if step < TANGENT_STEPS {
            [[0.0; 3]; 2]
        } else {
            [
                side_a.bend(k, uv_a, p - s_a)?,
                side_b.bend(k, uv_b, p - s_b)?,
            ]
        };
        uv_a = side_a.step(uv_a, s_a, d_a, p, bend_a);
        uv_b = side_b.step(uv_b, s_b, d_b, p, bend_b);
    }
    Ok(None)
}

/// The strip of face `f` of the copy `b`: four edges of one loop, each shared with one other
/// face, two opposite ones with two different faces that are not `open`, neither tangent to `f`.
/// Both pairs can be such; each is a strip of its own to look at. Empty for any other face.
fn strips(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    open: &[FaceId],
    tan_tol: f64,
) -> Result<Vec<Strip>> {
    let mut found = Vec::new();
    if open.contains(&f) {
        return Ok(found);
    }
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(found);
    };
    let [lu] = b.faceuse(fu)?.loopuses.clone()[..] else {
        return Ok(found);
    };
    let uses = eu::loopuse_edgeuses(b, lu)?;
    let mut rails = Vec::new();
    for &u in &uses {
        let Some(e) = eu::edge(b, u)? else {
            return Ok(found);
        };
        let faces = edge::faces(b, e, None)?;
        let beside = match faces.as_slice() {
            [g, h] if *g == f && *h != f => *h,
            [g, h] if *h == f && *g != f => *g,
            _ => return Ok(found),
        };
        let Some(across) = eu::radial(b, u)? else {
            return Ok(found);
        };
        rails.push(Rail {
            edge: e,
            uses: [u, across],
            beside,
        });
    }
    let [r0, r1, r2, r3] = rails[..] else {
        return Ok(found);
    };
    for (pair, ends) in [([r0, r2], [r1, r3]), ([r1, r3], [r0, r2])] {
        let [p, q] = pair;
        if p.edge == q.edge
            || p.beside == q.beside
            || open.contains(&p.beside)
            || open.contains(&q.beside)
            || eu2::is_tangent_sector(k, b, p.uses[0], tan_tol, false, true)?
            || eu2::is_tangent_sector(k, b, q.uses[0], tan_tol, false, true)?
        {
            continue;
        }
        found.push(Strip {
            face: f,
            rails: pair,
            ends,
        });
    }
    Ok(found)
}

/// The surface of a face of the copy: a copy of its own, so that the body can be split while the
/// strip is read.
pub(super) fn side(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Side>> {
    let Some(surface) = face2::surface(b, f)?.cloned() else {
        return Ok(None);
    };
    // the sign `OffsetGeometryCreation` offsets the surface with
    let faceuse = select_offset_faceuse(b, f, true, true, OP)?;
    let inward = if eu::faceuse_orientation(b, faceuse)? == OrientType::Opposite {
        -1.0
    } else {
        1.0
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    Ok(Some(Side {
        surface,
        domain,
        inward,
    }))
}

/// A rail's curve and the part of it the rail runs over.
struct Path {
    curve: Curve,
    span: Extent1d,
}

impl Path {
    fn of(b: &Brep, e: EdgeId) -> Result<Option<Self>> {
        let span = edge::interval(b, e)?;
        Ok(edge::curve(b, e)?.map(|curve| Self {
            curve: curve.clone(),
            span,
        }))
    }

    /// The point and the direction at `t`.
    fn at(&self, k: &Kernel, t: f64) -> Result<Option<(Point3, Vec3)>> {
        let d = self
            .curve
            .evaluate(k, t, 1, self.span.t_left_eval(t), true)?;
        Ok(match d.as_slice() {
            [p, d, ..] => Some((*p, *d)),
            _ => None,
        })
    }

    /// Where the rail crosses `section`, within `tol`; its nearer end where it does not reach it.
    ///
    /// A rail that runs more than half a turn round an axis crosses the section again on the far side
    /// of it, so the crossing nearest to the section's own point is taken. The far one made the strip
    /// look closed where it is widest: a chamfer round a hole was split for nothing (#40644), pinned
    /// by `a_section_meets_a_rail_on_its_own_side_of_the_axis`.
    fn meets(&self, k: &Kernel, section: Section, tol: f64) -> Result<f64> {
        let Section { through, along } = section;
        let off = |t: f64| -> Result<f64> {
            Ok(self
                .at(k, t)?
                .map_or(f64::NAN, |(p, _)| (p - through).dot(along)))
        };
        let part = |i: u32| self.span.evaluate(f64::from(i) / f64::from(PIECES));
        let mut nearest: Option<(f64, f64)> = None;
        for i in 0..PIECES {
            let (t, crosses) = crossing(Extent1d::from_min_max(part(i), part(i + 1)), off)?;
            if !crosses && off(t)?.abs() > tol {
                continue;
            }
            let Some((p, _)) = self.at(k, t)? else {
                continue;
            };
            let gap = p.distance(through);
            if nearest.is_none_or(|(least, _)| gap < least) {
                nearest = Some((gap, t));
            }
        }
        match nearest {
            Some((_, t)) => Ok(t),
            None => Ok(crossing(self.span, off)?.0),
        }
    }
}

/// The parameter in `span` where `f` changes its sign, by halving; the end where it is smaller
/// when it has one sign at both, with `false`.
fn crossing(span: Extent1d, mut f: impl FnMut(f64) -> Result<f64>) -> Result<(f64, bool)> {
    let (mut lo, mut hi) = (span.min(), span.max());
    let (at_lo, at_hi) = (f(lo)?, f(hi)?);
    if (at_lo > 0.0) == (at_hi > 0.0) {
        return Ok((if at_lo.abs() <= at_hi.abs() { lo } else { hi }, false));
    }
    for _ in 0..HALVINGS {
        let mid = 0.5 * (lo + hi);
        if (f(mid)? > 0.0) == (at_hi > 0.0) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Ok((0.5 * (lo + hi), true))
}

/// The feet of the point of `rail` at its parameter `t`, on the strip and on the face across.
fn feet(k: &Kernel, b: &mut Brep, rail: &Rail, t: f64) -> Result<[Point2; 2]> {
    let [own, across] = rail.uses;
    let options = eu3::BinormalOptions::default();
    let on_strip = eu3::evaluate_binormal(k, b, own, t, false, &options)?.uv;
    let beside = eu3::evaluate_binormal(k, b, across, t, false, &options)?.uv;
    Ok([on_strip, beside])
}

/// Where a strip's inset ends, at one end of its first rail: on the face across the strip's end
/// there, read as its tangent plane at the rail's end, which the wall moves in unless the shell
/// opens the face. Where the rail meets that face at a slant, the section square to the rail
/// leaves out a part of the inset beside the face, or runs past it.
#[derive(Clone, Copy)]
struct End {
    /// The plane's normal, on the rail's side, less the rail's own direction there.
    lean: Vec3,
    /// How far a wall 1 thick moves the plane.
    moved: Vec3,
    /// The strip's edge on that face; `None` where the section square to the rail stands for it.
    edge: Option<EdgeId>,
}

impl End {
    /// The end of a strip that runs on into the face at its end ([`ENDS`]): the section square to
    /// the rail stands for it.
    const SQUARE: Self = Self {
        lean: Vec3::ZERO,
        moved: Vec3::ZERO,
        edge: None,
    };

    /// The end of `strip` at the start of its first rail `path`, or at its end (`last`).
    fn of(
        k: &Kernel,
        b: &mut Brep,
        strip: &Strip,
        path: &Path,
        last: bool,
        open: &[FaceId],
    ) -> Result<Self> {
        let at = if last {
            path.span.max()
        } else {
            path.span.min()
        };
        let Some((p, d)) = path.at(k, at)? else {
            return Ok(Self::SQUARE);
        };
        let Ok(direction) = d.unitize() else {
            return Ok(Self::SQUARE);
        };
        // the end edge, and its end, nearest to the rail's
        let mut nearest: Option<(f64, Rail, f64)> = None;
        for end in strip.ends {
            let Some(across) = Path::of(b, end.edge)? else {
                continue;
            };
            for s in [across.span.min(), across.span.max()] {
                let Some((q, _)) = across.at(k, s)? else {
                    continue;
                };
                let gap = p.distance(q);
                if nearest.is_none_or(|(least, ..)| gap < least) {
                    nearest = Some((gap, end, s));
                }
            }
        }
        let Some((_, end, s)) = nearest else {
            return Ok(Self::SQUARE);
        };
        let [_, uv] = feet(k, b, &end, s)?;
        let Some(face) = side(k, b, end.beside)? else {
            return Ok(Self::SQUARE);
        };
        let Some((_, _, inward)) = face.at(k, uv)? else {
            return Ok(Self::SQUARE);
        };
        let normal = if last { -inward } else { inward };
        if normal.dot(direction) > ENDS {
            Ok(Self {
                lean: normal - direction,
                moved: if open.contains(&end.beside) {
                    Vec3::ZERO
                } else {
                    inward
                },
                edge: Some(end.edge),
            })
        } else {
            Ok(Self::SQUARE)
        }
    }
}

/// What a strip's inset is worked out from.
struct Shape {
    strip: Strip,
    own: Side,
    beside: [Side; 2],
    rails: [Path; 2],
    /// Where the inset starts along the first rail, and where it ends.
    ends: [End; 2],
}

/// A strip's inset in one section.
struct Inset {
    /// Where the section crosses the first rail.
    on_first: f64,
    /// Its corners with the insets of the faces across the first rail and across the second;
    /// `None` for one that is not found, as between two insets that are nearly parallel.
    corners: [Option<Point3>; 2],
    /// The strip's own direction from the first rail to the second.
    across: Vec3,
    /// Where the insets of those two faces, run on past the strip's, meet; `None` where they do
    /// not.
    meet: Option<Point3>,
}

/// Where a strip is split across: the corner of the three insets there, the parameters on the
/// strip's two rails, and the line of its surface between the two points: the parameter it
/// keeps, the value kept and those it runs between.
struct Cut {
    corner: Point3,
    on_rails: [f64; 2],
    kept: SurfParamType,
    value: f64,
    from_to: [f64; 2],
}

/// A piece of a strip, and its part of each rail.
#[derive(Clone, Copy)]
struct Piece {
    face: FaceId,
    rails: [EdgeId; 2],
}

impl Shape {
    /// `strip` of the copy `b`, for a shell open at `open`. `None` where a face of it has no
    /// surface, or a rail no curve.
    fn of(k: &Kernel, b: &mut Brep, strip: Strip, open: &[FaceId]) -> Result<Option<Self>> {
        let [first, second] = &strip.rails;
        let (Some(own), Some(n1), Some(n2), Some(r1), Some(r2)) = (
            side(k, b, strip.face)?,
            side(k, b, first.beside)?,
            side(k, b, second.beside)?,
            Path::of(b, first.edge)?,
            Path::of(b, second.edge)?,
        ) else {
            return Ok(None);
        };
        let ends = [
            End::of(k, b, &strip, &r1, false, open)?,
            End::of(k, b, &strip, &r1, true, open)?,
        ];
        Ok(Some(Self {
            strip,
            own,
            beside: [n1, n2],
            rails: [r1, r2],
            ends,
        }))
    }

    /// The section at `u`, from 0 where the strip's inset by `wall` starts along the first rail to
    /// 1 where it ends: square to the rail, but for the lean that brings it onto the strip's two
    /// ends. `None` where the rail has no direction.
    fn section(&self, k: &Kernel, wall: f64, u: f64) -> Result<Option<Section>> {
        let [first, _] = &self.rails;
        let [start, end] = &self.ends;
        let Some((p, d)) = first.at(k, first.span.evaluate(u))? else {
            return Ok(None);
        };
        let Ok(direction) = d.unitize() else {
            return Ok(None);
        };
        let leaning = direction + start.lean * (1.0 - u) + end.lean * u;
        Ok(leaning.unitize().ok().map(|along| Section {
            through: p + (start.moved * (1.0 - u) + end.moved * u) * wall,
            along,
        }))
    }

    /// The inset by `wall` in the section at `u`. `None` where the strip has none to measure, and
    /// where the section passes the second rail by: a rail may end up to about the wall short of it,
    /// but one further from it than from the first rail's point, in the section, is not across from
    /// that point. So it is on a cone round a hole, between two lines down its side: square to the
    /// one, the section misses the other, 67 away round the hole, and measured to its end the cone
    /// looked closed. Pinned by
    /// `cube_with_fillet_punctured_by_chamfered_hole_shells_closed_and_open` (solidcore-ops).
    fn inset(
        &self,
        k: &Kernel,
        b: &mut Brep,
        wall: f64,
        u: f64,
        tol: f64,
    ) -> Result<Option<Inset>> {
        let [first, second] = &self.rails;
        let [n1, n2] = &self.beside;
        let [rail1, rail2] = &self.strip.rails;
        let Some(section) = self.section(k, wall, u)? else {
            return Ok(None);
        };
        let (t, s) = (
            first.meets(k, section, tol)?,
            second.meets(k, section, tol)?,
        );
        let (Some((p, _)), Some((q, _))) = (first.at(k, t)?, second.at(k, s)?) else {
            return Ok(None);
        };
        let (r, along) = (q - p, section.along);
        let wide = r - along * along.dot(r);
        if (q - section.through).dot(along).abs() > wall.abs() + wide.length() {
            return Ok(None);
        }
        let Ok(across) = wide.unitize() else {
            return Ok(None);
        };
        let at_first = feet(k, b, rail1, t)?;
        let at_second = feet(k, b, rail2, s)?;
        let a = corner(k, [&self.own, n1], at_first, section, wall, tol)?;
        let c = corner(k, [&self.own, n2], at_second, section, wall, tol)?;
        let ([_, beside1], [_, beside2]) = (at_first, at_second);
        let meet = corner(k, [n1, n2], [beside1, beside2], section, wall, tol)?;
        Ok(Some(Inset {
            on_first: t,
            corners: [a, c],
            across,
            meet,
        }))
    }

    /// How wide the inset by `wall` is in that section; negative where its corners have changed
    /// sides, `None` where one of them is not found.
    fn width(&self, k: &Kernel, b: &mut Brep, wall: f64, u: f64, tol: f64) -> Result<Option<f64>> {
        Ok(match self.inset(k, b, wall, u, tol)? {
            Some(Inset {
                corners: [Some(a), Some(c)],
                across,
                ..
            }) => Some((c - a).dot(across)),
            _ => None,
        })
    }

    /// The parts of the strip, in the sections' `u` ([`Self::inset`]), along which its inset by
    /// `wall` is closed: no wider than `tol`.
    fn closed(&self, k: &Kernel, b: &mut Brep, wall: f64, tol: f64) -> Result<Vec<Extent1d>> {
        let mut runs = Vec::new();
        // the walls at the strip's two ends meet before its inset starts: it has none
        let (Some(start), Some(end)) = (self.section(k, wall, 0.0)?, self.section(k, wall, 1.0)?)
        else {
            return Ok(runs);
        };
        if (end.through - start.through).dot(start.along) <= 0.0 {
            return Ok(runs);
        }
        let mut from: Option<f64> = None;
        let mut last: Option<(f64, bool)> = None;
        let sections = if self.is_flat() { 1 } else { SECTIONS };
        for i in 0..=sections {
            k.check_cancelled(OP)?;
            let u = f64::from(i) / f64::from(sections);
            let now = self.is_closed(k, b, wall, u, tol)?;
            match last {
                None if now => from = Some(u),
                Some((before, was)) if was != now => {
                    let end = self.end(k, b, wall, [before, u], now, tol)?;
                    if now {
                        from = Some(end);
                    } else if let Some(start) = from.take() {
                        runs.push(Extent1d::from_min_max(start, end));
                    }
                }
                _ => {}
            }
            last = Some((u, now));
        }
        if let Some(start) = from {
            runs.push(Extent1d::from_min_max(start, 1.0));
        }
        // the open parts at the strip's ends, before the first run and after the last
        if let Some(run) = runs.first_mut() {
            if run.min() > 0.0 && self.is_nothing(k, b, wall, [0.0, run.min()], tol)? {
                *run = Extent1d::from_min_max(0.0, run.max());
            }
        }
        if let Some(run) = runs.last_mut() {
            if run.max() < 1.0 && self.is_nothing(k, b, wall, [run.max(), 1.0], tol)? {
                *run = Extent1d::from_min_max(run.min(), 1.0);
            }
        }
        // a run too short to be a piece is left in the open part beside it
        let mut kept = Vec::new();
        for run in runs {
            if !self.is_short(k, wall, [run.min(), run.max()], tol)? {
                kept.push(run);
            }
        }
        Ok(kept)
    }

    /// Whether the open part of the strip between the sections `from` and `to` has no face of its
    /// own in the inset: it is too short ([`Self::is_short`]) or too thin ([`Self::is_thin`]).
    fn is_nothing(
        &self,
        k: &Kernel,
        b: &mut Brep,
        wall: f64,
        part: [f64; 2],
        tol: f64,
    ) -> Result<bool> {
        Ok(self.is_short(k, wall, part, tol)? || self.is_thin(k, b, wall, part, tol)?)
    }

    /// Whether two sections are no further than [`SHORTEST`] tolerances apart along the strip.
    fn is_short(&self, k: &Kernel, wall: f64, [from, to]: [f64; 2], tol: f64) -> Result<bool> {
        let sections = (self.section(k, wall, from)?, self.section(k, wall, to)?);
        let (Some(from), Some(to)) = sections else {
            return Ok(false);
        };
        Ok(from.through.distance(to.through) < SHORTEST * tol)
    }

    /// Whether the strip and both its neighbours are planes: its inset's width is then linear
    /// along the rail, and closes between two sections only where it is closed in one of them.
    fn is_flat(&self) -> bool {
        let [n1, n2] = &self.beside;
        [&self.own, n1, n2]
            .into_iter()
            .all(|side| matches!(side.surface.kind(), SurfaceKind::Plane(_)))
    }

    /// Whether a strip between planes ([`Self::is_flat`]) has an inset by `wall` whose width at one
    /// end is another than at the other end, by more than the body's tolerance.
    fn is_askew(&self, k: &Kernel, b: &mut Brep, wall: f64) -> Result<bool> {
        if !self.is_flat() {
            return Ok(false);
        }
        let tol = b.tolerance();
        let ends = (
            self.width(k, b, wall, 0.0, tol)?,
            self.width(k, b, wall, 1.0, tol)?,
        );
        Ok(matches!(ends, (Some(from), Some(to)) if (from - to).abs() > tol))
    }

    /// Whether the strip is a crest: a cylinder between two planes along its axis, as an arc between
    /// the straight sides of an extruded section, that the inset moves towards the axis. The wall of
    /// a hole or a groove moves away from it, and the offset has its own ways for a piece of one
    /// that the sides beside it pass. Pinned by
    /// `a_cylinder_wall_split_beside_a_flat_shells_alike_modelled_and_read_back` and
    /// `a_piece_of_a_hole_at_the_corner_of_another_pockets_wall_is_no_reason_to_refuse`
    /// (solidcore-ops): split as crests, both are refused.
    fn is_crest(&self, k: &Kernel) -> Result<bool> {
        let Some(AnalyticSupport::Cylinder { placement, .. }) =
            AnalyticSupport::of(&self.own.surface)
        else {
            return Ok(false);
        };
        let axis = placement.z_axis();
        let Some((at, _, inward)) = self.own.at(k, self.own.domain.mid())? else {
            return Ok(false);
        };
        let out = at - placement.origin();
        if inward.dot(out - axis * out.dot(axis)) >= 0.0 {
            return Ok(false);
        }
        Ok(self.beside.iter().all(|side| match side.surface.kind() {
            SurfaceKind::Plane(p) => p
                .evaluate_normal()
                .unitize()
                .is_ok_and(|n| n.dot(axis).abs() <= ALONG_AXIS),
            _ => false,
        }))
    }

    /// How nearly the strip's two rails run side by side at the end of the first, or at its start:
    /// the cosine of the angle between them there, 0 where one has no direction.
    fn side_by_side(&self, k: &Kernel, last: bool) -> Result<f64> {
        let [first, second] = &self.rails;
        let at = if last {
            first.span.max()
        } else {
            first.span.min()
        };
        let (Some((p, along)), Some((q0, d0)), Some((q1, d1))) = (
            first.at(k, at)?,
            second.at(k, second.span.min())?,
            second.at(k, second.span.max())?,
        ) else {
            return Ok(0.0);
        };
        let beside = if p.distance(q0) <= p.distance(q1) {
            d0
        } else {
            d1
        };
        Ok(match (along.unitize(), beside.unitize()) {
            (Ok(a), Ok(b)) => a.dot(b).abs(),
            _ => 0.0,
        })
    }

    /// Whether the strip is still one of the copy `b`: a strip split before may have taken an edge
    /// of it in two.
    fn is_whole(&self, k: &Kernel, b: &mut Brep, open: &[FaceId], tan_tol: f64) -> Result<bool> {
        let edges = |strip: &Strip| (strip.rails.map(|r| r.edge), strip.ends.map(|r| r.edge));
        let now = strips(k, b, self.strip.face, open, tan_tol)?;
        Ok(now.iter().any(|strip| edges(strip) == edges(&self.strip)))
    }

    /// Whether the strip's inset by `wall` is no wider than a sliver between the sections `from`
    /// and `to`: its neighbours' insets, run on past it, meet within `tol` of it all along. A
    /// strip that closes beside its end leaves such a sliver there, as narrow as the wall is
    /// thinner than the strip is high.
    fn is_thin(
        &self,
        k: &Kernel,
        b: &mut Brep,
        wall: f64,
        [from, to]: [f64; 2],
        tol: f64,
    ) -> Result<bool> {
        let part = Extent1d::from_min_max(from, to);
        for i in 0..=THIN_SECTIONS {
            let u = part.evaluate(f64::from(i) / f64::from(THIN_SECTIONS));
            let Some(Inset {
                corners: [a, c],
                meet: Some(meet),
                ..
            }) = self.inset(k, b, wall, u, tol)?
            else {
                return Ok(false);
            };
            // one corner beside that point is enough: the other, between two insets that are
            // nearly parallel, may be anywhere along them
            let beside = |p: Option<Point3>| p.is_some_and(|p| p.distance(meet) <= tol);
            if beside(a) || beside(c) {
                continue;
            }
            let (Some(a), Some(c)) = (a, c) else {
                return Ok(false);
            };
            let run = c - a;
            let s = (meet - a).dot(run) / run.dot(run);
            let on = s > 0.0 && s < 1.0 && (a + run * s).distance(meet) <= tol;
            if !on {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn is_closed(&self, k: &Kernel, b: &mut Brep, wall: f64, u: f64, tol: f64) -> Result<bool> {
        Ok(self.width(k, b, wall, u, tol)?.is_some_and(|w| w <= tol))
    }

    /// Where between two sections, one closed and one open, the strip closes; `closes` where the
    /// second is the closed one.
    fn end(
        &self,
        k: &Kernel,
        b: &mut Brep,
        wall: f64,
        [mut lo, mut hi]: [f64; 2],
        closes: bool,
        tol: f64,
    ) -> Result<f64> {
        for _ in 0..HALVINGS {
            let mid = 0.5 * (lo + hi);
            if self.is_closed(k, b, wall, mid, tol)? == closes {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        Ok(0.5 * (lo + hi))
    }

    /// The split across the strip at the section `u`, where its inset by `wall` closes: along the
    /// line of its surface that keeps the parameter the rails run along. `None` where that line
    /// does not reach the second rail.
    fn cut(&self, k: &Kernel, b: &mut Brep, wall: f64, u: f64, tol: f64) -> Result<Option<Cut>> {
        let Some(Inset {
            on_first: t,
            corners: [Some(a), Some(c)],
            ..
        }) = self.inset(k, b, wall, u, tol)?
        else {
            return Ok(None);
        };
        let [first, second] = &self.rails;
        let [rail1, rail2] = &self.strip.rails;
        let [start, _] = feet(k, b, rail1, first.span.min())?;
        let [end, _] = feet(k, b, rail1, first.span.max())?;
        let domain = &self.own.domain;
        let along_u = (end.x - start.x).abs() * domain.v_interval().length()
            >= (end.y - start.y).abs() * domain.u_interval().length();
        // the parameter along the rails, and the one across
        let read = |p: Point2| if along_u { (p.x, p.y) } else { (p.y, p.x) };
        let [at_first, _] = feet(k, b, rail1, t)?;
        let (value, from) = read(at_first);
        let (s, met) = crossing(second.span, |s| {
            let [p, _] = feet(k, b, rail2, s)?;
            Ok(read(p).0 - value)
        })?;
        if !met {
            return Ok(None);
        }
        let [at_second, _] = feet(k, b, rail2, s)?;
        let (_, to) = read(at_second);
        Ok(Some(Cut {
            corner: (a + c) * 0.5,
            on_rails: [t, s],
            kept: if along_u {
                SurfParamType::U
            } else {
                SurfParamType::V
            },
            value,
            from_to: [from, to],
        }))
    }

    /// Splits the strip across at the ends of its closed `runs` and adds to `out` the pieces
    /// closed along their whole length and the corners at the splits. `false` where it cannot be
    /// split so: the copy may then hold a part of the split, and is no use.
    fn split(
        &self,
        k: &mut Kernel,
        b: &mut Brep,
        wall: f64,
        runs: &[Extent1d],
        out: &mut Splits,
    ) -> Result<bool> {
        let tol = b.tolerance();
        let [rail1, rail2] = &self.strip.rails;
        let ends = runs.iter().flat_map(|r| [r.min(), r.max()]);
        let at: Vec<f64> = ends.filter(|&u| u > 0.0 && u < 1.0).collect();
        let mut cuts = Vec::new();
        for &u in &at {
            let Some(cut) = self.cut(k, b, wall, u, tol)? else {
                return Ok(false);
            };
            cuts.push(cut);
        }
        let mut rest = Piece {
            face: self.strip.face,
            rails: [rail1.edge, rail2.edge],
        };
        let mut pieces = Vec::new();
        for cut in &cuts {
            let editing = b.editing_enabled();
            b.set_editing_enabled(true);
            let made = self.split_piece(k, b, rest, cut);
            b.set_editing_enabled(editing);
            let Some(([before, after], at)) = ignored_unless_defect(made)?.flatten() else {
                return Ok(false);
            };
            pieces.push(before);
            rest = after;
            out.corners.extend(at.map(|v| (v, cut.corner)));
        }
        pieces.push(rest);
        // the pieces lie one after another between the splits
        let starts = core::iter::once(0.0).chain(at.iter().copied());
        let stops = at.iter().copied().chain(core::iter::once(1.0));
        for (piece, (start, stop)) in pieces.into_iter().zip(starts.zip(stops)) {
            let middle = 0.5 * (start + stop);
            if runs.iter().any(|r| r.contains_value(middle, 0.0)) {
                out.closed.push((piece.face, piece.rails));
            }
        }
        Ok(true)
    }

    /// Splits `piece` across at `cut`: the piece before it along the first rail and the one after,
    /// and the vertices the split runs between.
    fn split_piece(
        &self,
        k: &mut Kernel,
        b: &mut Brep,
        piece: Piece,
        cut: &Cut,
    ) -> Result<Option<([Piece; 2], [VertexId; 2])>> {
        let tol = b.tolerance();
        let ([e1, e2], [t, s]) = (piece.rails, cut.on_rails);
        let (Some(a1), Some(a2), Some(v1)) = make_vertex_split_edge(k, b, e1, t)? else {
            return Ok(None);
        };
        let (Some(c1), Some(c2), Some(v2)) = make_vertex_split_edge(k, b, e2, s)? else {
            return Ok(None);
        };
        let mut line = self.own.surface.create_iso_parametric_curve(
            k,
            cut.kept,
            cut.value,
            tol,
            Some(&self.own.domain),
            true,
        )?;
        let [from, to] = cut.from_to;
        let between = Extent1d::from_min_max(from.min(to), from.max(to));
        // The line between the rails alone. A plane's runs on across its whole chart, and an
        // offset face's loop is copied from the trims of its face: it would run out along such a
        // line and back.
        for part in core::iter::once(&mut line.curve).chain(line.uv_iso_curve.as_mut()) {
            trim_unsnapped(k, part, between, OP)?;
        }
        let ends = if from < to { [v1, v2] } else { [v2, v1] };
        let [start, end] = ends;
        let mut made = EdgeInFace::default();
        make_edge_in_face_with_uv_curve(
            k,
            b,
            true,
            Some(piece.face),
            Some(start),
            Some(end),
            line.curve,
            line.uv_iso_curve,
            between,
            OrientType::Same,
            tol.max(line.max_gap_3d),
            &mut made,
            None,
        )?;
        let Some(other) = made.face else {
            return Ok(None);
        };
        let on = |b: &Brep, e: EdgeId, f: FaceId| -> Result<bool> {
            Ok(edge::faces(b, e, None)?.contains(&f))
        };
        // the part of the first rail before the split
        let (before, after) = if edge::interval(b, a1)?.mid() < t {
            (a1, a2)
        } else {
            (a2, a1)
        };
        let (near, far) = if on(b, before, piece.face)? {
            (piece.face, other)
        } else {
            (other, piece.face)
        };
        let (near_edge, far_edge) = if on(b, c1, near)? { (c1, c2) } else { (c2, c1) };
        if !(on(b, before, near)?
            && on(b, after, far)?
            && on(b, near_edge, near)?
            && on(b, far_edge, far)?)
        {
            return Ok(None);
        }
        let pieces = [
            Piece {
                face: near,
                rails: [before, near_edge],
            },
            Piece {
                face: far,
                rails: [after, far_edge],
            },
        ];
        Ok(Some((pieces, [v1, v2])))
    }
}

/// Splits each strip of the copy `b` whose inset by `wall` closes along a part of its length
/// (`open`: the shell's open faces), and names the strips closed along all of it. `None` where no
/// strip closes, or one that does cannot be split: the copy is then no use, and the shell would
/// be refused as it was without the splits.
///
/// # Errors
///
/// Those of reading the body; a cancellation.
pub(super) fn split(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
    tan_tol: f64,
) -> Result<Option<Splits>> {
    let mut found = Vec::new();
    for f in faces_that_stay(k, b, open, wall, tan_tol)? {
        for strip in strips(k, b, f, open, tan_tol)? {
            k.check_cancelled(OP)?;
            if let Some((shape, runs)) = closing(k, b, strip, open, wall)? {
                if is_split_here(k, b, &shape, &runs, wall)? {
                    found.push((shape, runs));
                }
            }
        }
    }
    count_once(k, &mut found)?;
    let mut out = Splits::default();
    // a face is split along one of its two pairs of rails
    let mut done = BTreeSet::new();
    for (shape, runs) in &found {
        let face = shape.strip.face;
        if runs.is_empty() || done.contains(&face) || !shape.is_whole(k, b, open, tan_tol)? {
            continue;
        }
        if !shape.split(k, b, wall, runs, &mut out)? {
            return Ok(None);
        }
        done.insert(face);
    }
    Ok((!out.closed.is_empty()).then_some(out))
}

/// The faces of `b` without those the offset leaves out as a whole, as the last pieces of a round
/// within its end's wall ([`RoundEnds`]). Such a piece looks closed along parts of its length too: a
/// round whose radius changes by 0.15 mm within 0.75 mm of its end was split there into three at a
/// wall of 0.776 mm, no part was the last piece any more, and the shell was refused.
/// Pinned by `a_shell_passes_the_last_piece_of_a_varying_round` (solidcore-ops).
fn faces_that_stay(
    k: &Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
    tan_tol: f64,
) -> Result<Vec<FaceId>> {
    let gone = RoundEnds::find(k, b, wall, open, tan_tol)?.faces;
    let mut faces = b.face_list().to_vec();
    faces.retain(|f| !gone.contains(f));
    Ok(faces)
}

/// Takes the closed parts out of `found` that tell an event another strip tells too (#39522).
///
/// Where the edge between two strips closes to nothing between the insets of the same two
/// neighbours, those meet in its place: one event of the straight skeleton's kind (the edge event of
/// the module's description), and a closed part that ends at that edge in both strips. In a prism on
/// a triangle with one upright corner cut off, the cut is one strip and the prism's end, a face of
/// four edges, the other: its inset is a triangle, closed from the cut's to the point where the
/// neighbours' meet. Split in both, the neighbours were mated twice across the same place, and the
/// shell was refused with a gap in its loops.
///
/// The ridge the neighbours' insets meet in runs along the strip whose rails run more nearly side
/// by side ([`Shape::side_by_side`]), so that one keeps its part; of two alike the first does. A
/// strip closed along its whole length has no inset at all and keeps its part too.
/// Pinned by `an_edge_that_closes_between_two_strips_is_split_in_one`.
fn count_once(k: &Kernel, found: &mut [(Shape, Vec<Extent1d>)]) -> Result<()> {
    let mut held: BTreeMap<(EdgeId, [FaceId; 2]), (f64, usize)> = BTreeMap::new();
    let mut told = Vec::new();
    for (i, (shape, runs)) in found.iter().enumerate() {
        let [p, q] = shape.strip.rails.map(|r| r.beside);
        let beside = [p.min(q), p.max(q)];
        let [start, end] = shape.ends;
        let from_start = runs.first().is_some_and(|r| r.min() <= 0.0);
        let to_end = runs.last().is_some_and(|r| r.max() >= 1.0);
        for (at, closed, last) in [(start, from_start, false), (end, to_end, true)] {
            let (true, Some(edge)) = (closed, at.edge) else {
                continue;
            };
            let along = shape.side_by_side(k, last)?;
            let best = held.entry((edge, beside)).or_insert((along, i));
            if along > best.0 {
                *best = (along, i);
            }
            told.push((i, last, (edge, beside)));
        }
    }
    for (i, last, event) in told {
        if held.get(&event).is_none_or(|&(_, keeps)| keeps == i) {
            continue;
        }
        if let Some((_, runs)) = found.get_mut(i) {
            runs.retain(|r| {
                let (from_start, to_end) = (r.min() <= 0.0, r.max() >= 1.0);
                let ends_there = if last { to_end } else { from_start };
                !ends_there || (from_start && to_end)
            });
        }
    }
    Ok(())
}

/// Whether the inset by `wall` of a strip of `original` closes where the offset cannot tell it
/// itself (`open`: the shell's open faces).
///
/// - Closed along a part of its length and not all of it: the offset leaves a face out or keeps it,
///   never half of it.
/// - Closed along all of it, between planes and wider at one end than at the other: the neighbours'
///   insets then meet in a line that runs askew to the strip, and the offset, which mates them
///   straight across it, refused every chamfer of a block that an oblique plane had cut.
/// - Closed along all of it, a crest ([`Shape::is_crest`]): the offset leaves a round out by its
///   radius, and that of a crest can be far more than the wall that closes it (20 mm at 2.5). Pinned
///   by `a_closed_shell_whose_crest_closes_builds_without_the_crest` (kernel-solidcore).
/// - Closed along all of it, on a B-spline that keeps no definition ([`is_free`]): the foot of the
///   dome of #25995 from a 3.75 mm wall up. The offset leaves out by itself a plane, a band round an
///   axis or a ball's strip (`eliminated_strip`), as the chamfers of a block at a wall 1.71 times as
///   wide, and bridges the gap at a chamfer kept as one by its definition (#20432).
///
/// Pinned by `closed_shells_tell_a_strip_from_a_side_whose_edges_lean_apart` (the engine's
/// `shell_regressions`), by
/// `a_shell_thicker_than_a_chamfer_drops_the_chamfer_from_its_cavity` and
/// `a_coiled_rounded_square_with_a_chamfered_rim_shells_three_millimetres` (solidcore-ops): split for
/// those strips too, both are refused with a gap in their loops; and by
/// `the_dome_of_25995_shells_at_every_wall` (the engine's `shell_regressions`).
///
/// # Errors
///
/// Those of [`split`], and of copying `original`.
pub(super) fn any(
    k: &mut Kernel,
    original: &Brep,
    open: &[FaceId],
    wall: f64,
    tan_tol: f64,
) -> Result<bool> {
    let mut b = original.clone_standing_for_self_keeping_definitions()?;
    for f in faces_that_stay(k, &mut b, open, wall, tan_tol)? {
        for strip in strips(k, &mut b, f, open, tan_tol)? {
            k.check_cancelled(OP)?;
            let Some((shape, runs)) = closing(k, &mut b, strip, open, wall)? else {
                continue;
            };
            if is_split_here(k, &mut b, &shape, &runs, wall)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether a strip closing over `runs` is left out here: one that closes along a part of its length, on
/// a free-form face, at a crest or askew. Any other the ordinary offset leaves out itself, also where
/// another strip of the body is split (#40645 review).
fn is_split_here(
    k: &Kernel,
    b: &mut Brep,
    shape: &Shape,
    runs: &[Extent1d],
    wall: f64,
) -> Result<bool> {
    Ok(runs.iter().any(|r| r.min() > 0.0 || r.max() < 1.0)
        || is_free(b, shape.strip.face)
        || shape.is_crest(k)?
        || shape.is_askew(k, b, wall)?)
}

/// Whether face `f` lies on a B-spline that says nothing of what it was made as.
fn is_free(b: &Brep, f: FaceId) -> bool {
    let surface = b.face(f).ok().and_then(|f| f.surface.as_ref());
    surface.is_some_and(|s| {
        matches!(s.kind(), SurfaceKind::BSpline(_)) && s.procedural_definition().is_none()
    })
}

/// The part of the wall that a proof of it leaves open: a wall of 3 mm is proved to 2.997 mm, and one
/// that is 3 um thinner in some place is not told from it.
///
/// An inset lies the wall from its own face all over, by its making, so no bound of a distance has
/// room to prove all of the wall: every hull says a little less than what it holds. With a room of
/// `e` pieces of about `(8 r e)^(1/2)` do, at a radius `r` of the face, however its net is written.
/// And what the proof is for is far thicker than this: the walls that came out thin lacked 4.6 % and
/// 5.6 % (5 mm asked for, 4.77 and 4.72 made), and a lost inset lacks all of its wall.
const THINNER: f64 = 1e-3;

/// Whether the `cavity` of `source`, made without the strips that close, is proved to keep `wall`
/// from every face that is not `open`, and to hold none of them. What is not proved counts as
/// nearer. `made_from`: the faces of `source` each face of the cavity is the inset of.
///
/// (#34749 review) Two things can bring it nearer. A piece is found closed in sections
/// ([`Shape::closed`]) and its neighbours' insets are then mated across all of it: where it is open
/// between two sections, by a bulge of the strip or of a neighbour, its own inset cuts off the corner
/// those two meet in there. A 5 mm wall came out 4.72 mm beside a bulge 6 mm long. And a strip is
/// judged by its two neighbours alone, so an inset past them can be lost: a hole whose wall then
/// passes through a face of the cavity, beside all its edges.
///
/// The nearest point of a cavity to a face lies on one of its edges or inside one of its faces.
/// - Every edge is proved the wall away from every face, less `body`, over its whole length
///   ([`FaceClearance::proves`]). A vertex that ends no edge, a loop of its own, is a nearest
///   point of its own: its distance is bounded by itself.
/// - The inside of every face is proved so too ([`FaceClearance::proves_inside`]), whether its
///   inset and the other's meet at an edge or not: that they meet says nothing of a second place
///   where one passes the other. The face it is the inset of is no exception, nor one that runs on
///   smoothly from that.
/// - A face proved so up to its edges and with them leaves nothing to ask of its edges, but for one
///   whose curve may lie farther from it than the body's tolerance, as a seam that was mended: that
///   one is proved by itself, since the face's proof has spent all that a wall may be thinner by
///   (#35649 review). Pinned by `a_mended_seam_nearer_than_the_wall_is_told`.
///
/// The wall is proved to [`THINNER`], and less `body`, the tolerance of the body the cavity was made
/// in. No more is allowed for, however much more an edge of the cavity states for itself: its
/// tolerance says how far its curve may lie from its faces, as that of any edge does, not how much
/// nearer to a wall it may come. A face of
/// the cavity is held as the exact offset of its own here, before a net is fitted to it, and what
/// the sums of a proof may be off by is in the proof ([`FaceClearance`]).
///
/// The distance does not tell the two sides of the cavity's boundary apart. But the cavity is closed
/// (asked for in [`outside`]), and a face that keeps clear of all its boundary lies on one side of
/// it, as it is connected: one point of each tells.
///
/// It reads the cavity before it is joined to the body, so every point of it counts: none can be
/// taken for one of the body's own skin. Pinned by
/// `a_strip_that_opens_between_two_sections_is_not_left_out` and
/// `a_cavity_nearer_to_a_face_than_the_wall_is_told`.
///
/// # Errors
///
/// Those of reading the bodies; a cancellation.
pub(super) fn keeps_wall(
    k: &Kernel,
    source: &mut Brep,
    cavity: &mut Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<bool> {
    // (its faces can come without trim curves, and a piece off a face is told by them; on copies,
    // so that neither body changes with it)
    let (source, cavity) = (
        &mut source.clone_standing_for_self_keeping_definitions()?,
        &mut cavity.clone_standing_for_self_keeping_definitions()?,
    );
    for b in [&mut *source, &mut *cavity] {
        create_missing_uv_trim_curves(k, b)?;
    }
    let origin = match cavity.vertex_list().first() {
        Some(&v) => vertex::point(cavity, v)?,
        None => Point3::ZERO,
    };
    let gap = wall * (1.0 - THINNER) - source.tolerance();
    let on_its_face = source.tolerance().max(cavity.tolerance());
    let mut insides = Vec::new();
    for &f in cavity.face_list() {
        match ignored_unless_defect(FaceInside::of(k, cavity, f, origin))? {
            Some(inside) => insides.push((f, inside)),
            None => return Ok(false),
        }
    }
    let mut edges = Vec::new();
    let mut tips: BTreeSet<_> = cavity.vertex_list().iter().copied().collect();
    for &e in cavity.edge_list() {
        if let Some(curve) = edge::curve(cavity, e)? {
            edges.push((e, curve.clone(), edge::interval(cavity, e)?));
            let (from, to) = edge::start_end_vertices(cavity, e)?;
            for v in from.into_iter().chain(to) {
                tips.remove(&v);
            }
        }
    }
    for f in source.face_list().to_vec() {
        if open.contains(&f) {
            continue;
        }
        k.check_cancelled(OP)?;
        let Some(face) = ignored_unless_defect(FaceClearance::of(k, source, f, origin))? else {
            return Ok(false);
        };
        let mut wholes = BTreeSet::new();
        for (inset, inside) in &insides {
            // (first with room for how far an edge may lie off the face, which then needs no proof of
            // its own, #40645 review; a face without that room is asked for the wall alone)
            let mut proves = |gap: f64| {
                let clear = face.proves_inside(k, source, (&mut *cavity, inside), gap);
                Ok(ignored_unless_defect(clear)?.unwrap_or(Clear::Nothing))
            };
            match proves(gap + on_its_face)? {
                Clear::Whole => {
                    wholes.insert(*inset);
                }
                Clear::Inside => {}
                Clear::Nothing => {
                    if matches!(proves(gap)?, Clear::Nothing) {
                        return Ok(false);
                    }
                }
            }
        }
        for (e, curve, part) in &edges {
            // (one face it bounds proved with its edges and that much more is proof for it too, where
            // its curve lies on that face to the body's tolerance: any other is proved itself)
            if edge::tolerance(cavity, *e)? <= on_its_face
                && edge::faces(cavity, *e, None)?
                    .iter()
                    .any(|f| wholes.contains(f))
            {
                continue;
            }
            if ignored_unless_defect(face.proves(k, source, curve, *part, gap))? != Some(true) {
                return Ok(false);
            }
        }
        for &v in &tips {
            let far = face_distance_lower_bound(k, source, f, vertex::point(cavity, v)?, gap);
            if ignored_unless_defect(far)?.is_none_or(|far| far < gap) {
                return Ok(false);
            }
        }
    }
    outside(k, source, cavity, open)
}

/// Whether every face of `source` that is not `open` lies outside `cavity`, whose boundary keeps
/// clear of them all: the start of one of its edges is told ([`material_told`]). `false` for a cavity
/// that is not closed, for a point that is not told or told to be on the boundary, and for a face
/// without an edge.
fn outside(k: &Kernel, source: &Brep, cavity: &Brep, open: &[FaceId]) -> Result<bool> {
    if !brep_is_manifold_solid(cavity)? {
        return Ok(false);
    }
    let mut hollow = BrepClassifier::of_brep(cavity);
    let zone = brep_zone_tol_3d(k, cavity, SmallTopoType::NormalSize);
    for f in source.face_list().iter().filter(|f| !open.contains(f)) {
        k.check_cancelled(OP)?;
        let mut at = None;
        for e in face4::edges(source, *f, None, false, None)? {
            if let Some(curve) = edge::curve(source, e)? {
                at = Some(curve.evaluate_point(k, edge::interval(source, e)?.min())?);
                break;
            }
        }
        let held = at.map(|p| material_told(k, &mut hollow, zone, p));
        if held.transpose()?.flatten() != Some(false) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The shape of `strip` and the parts of it that close at `wall`. `None` where none does, and for
/// a strip that cannot be measured: it is then left as it is.
fn closing(
    k: &Kernel,
    b: &mut Brep,
    strip: Strip,
    open: &[FaceId],
    wall: f64,
) -> Result<Option<(Shape, Vec<Extent1d>)>> {
    let tol = b.tolerance();
    let Some(shape) = ignored_unless_defect(Shape::of(k, b, strip, open))?.flatten() else {
        return Ok(None);
    };
    // Two opposite edges that lean away from each other bound no strip: a section square to the one
    // need not come near the other, and its width there says nothing. The slanted sides of a
    // triangle extruded with a taper, 53 mm wide between edges 89 degrees apart, looked closed
    // beside their foot at any wall, and the shell was split there and refused. Pinned by
    // `closed_shells_tell_a_strip_from_a_side_whose_edges_lean_apart` (the engine's
    // `shell_regressions`).
    if shape
        .side_by_side(k, false)?
        .max(shape.side_by_side(k, true)?)
        < SIDE_BY_SIDE
    {
        return Ok(None);
    }
    let runs = ignored_unless_defect(shape.closed(k, b, wall, tol))?.unwrap_or_default();
    Ok((!runs.is_empty()).then_some((shape, runs)))
}

#[cfg(test)]
pub(super) mod tests {
    use super::{any, keeps_wall, split, Path, Section, Splits};
    use crate::boolean::api_brep::boolean_difference;
    use crate::curve::curve::Curve;
    use crate::geom::attribute::AttributeStore;
    use crate::kernel::Kernel;
    use crate::math::{det, Point3, Vec3};
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::primitive::api_curve_ops::create_curve_interp_points;
    use crate::primitive::api_curves::{create_arc, create_line_segment};
    use crate::primitive::api_primitives::{create_box, create_cone};
    use crate::sweep::api_brep::create_linear_sweep;
    use crate::topology::brep::p1 as bp1;
    use crate::topology::brep::p9::make_vertex_loop;
    use crate::topology::edge::NotifyEnv;
    use crate::topology::face::p4 as face4;
    use crate::topology::loopuse::notify_ref;
    use crate::topology::topology::NotifyRecords;
    use crate::topology::{edge, Brep, FaceId};

    /// The chamfer's legs at `x = 0`, and what they gain over each millimetre of `x`.
    const LEGS: f64 = 2.0;
    pub(in crate::offset) const GAIN: f64 = 0.05;
    /// The angle, in degrees, up to which an edge is smooth (the shell's own default).
    const SMOOTH: f64 = 0.5;

    /// (#40645 review) The corner of the offsets by 1.25 of the wall `x = -1.25` and of the parabola
    /// `y = x^2 / 2` on its outer side is `(0, -1.25)`. From the foot `x = 0.75` a step along the tangent
    /// plane leads to `x = -0.75` and the next one back, and the two tangent planes give one point,
    /// `(0, -1.84375)`, 0.59 away: that was taken for the corner.
    #[test]
    fn feet_that_step_to_and_fro_are_no_corner() {
        use super::{corner, Side};
        use crate::geom::extent2d::Extent2d;
        use crate::math::Point2;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::surface::surface::Surface;
        let k = Kernel::default();
        let side = |outline: &[[f64; 2]], degree: usize, knots: &[f64]| {
            let row = |&[x, y]: &[f64; 2]| {
                let at = |z: f64| CPoint::new(x, y, z, 1.0);
                vec![at(0.0), at(1.0)]
            };
            let net = outline.iter().map(row).collect();
            let net = crate::nurbs::srf_basic::Surface::new(
                net,
                degree,
                1,
                knots.to_vec(),
                vec![0.0, 0.0, 1.0, 1.0],
            );
            Side {
                surface: Surface::from(BSplineSurface::from_nurb(net.unwrap(), false)),
                domain: Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
                inward: 1.0,
            }
        };
        let bent = [[-2.0, 2.0], [0.0, -2.0], [2.0, 2.0]];
        let bent = side(&bent, 2, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        let flat = [[-1.25, -5.0], [-1.25, 5.0]];
        let flat = side(&flat, 1, &[0.0, 0.0, 1.0, 1.0]);
        let from = [Point2::new(0.6875, 0.5), Point2::new(0.5, 0.5)];
        let section = Section {
            through: Point3::new(0.0, 0.0, 0.5),
            along: Vec3::new(0.0, 0.0, 1.0),
        };
        let p = corner(&k, [&bent, &flat], from, section, 1.25, 1e-5).unwrap();
        let p = p.expect("the two offsets meet");
        assert!(p.distance(Point3::new(0.0, -1.25, 0.5)) < 1e-6, "{p:?}");
    }

    /// A 40 x 30 x 30 block whose edge along `x` is cut off by the plane `y + z = 2 + x / 20`:
    /// a flat strip between the faces `y = 0` and `z = 0` that widens from `x = 0` to `x = 40`.
    pub(in crate::offset) fn widening_chamfer(k: &mut Kernel) -> Brep {
        let block = create_box(k, Point3::ZERO, 40.0, 30.0, 30.0).unwrap();
        // the corner cut off: a triangle in the plane x = -1, swept along the chamfer
        let legs = LEGS - GAIN;
        let outline = [
            Point3::new(-1.0, -10.0, -10.0),
            Point3::new(-1.0, legs + 10.0, -10.0),
            Point3::new(-1.0, -10.0, legs + 10.0),
        ];
        let sides: Vec<Curve> = (0..3)
            .map(|i| Curve::from(create_line_segment(outline[i], outline[(i + 1) % 3]).unwrap()))
            .collect();
        let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        let along = Vec3::new(1.0, 0.5 * GAIN, 0.5 * GAIN);
        let cutter = create_linear_sweep(
            k,
            &refs,
            along.unitize().unwrap(),
            42.0 * along.length(),
            true,
        )
        .unwrap();
        boolean_difference(k, block, cutter).unwrap()
    }

    /// #34749: a cavity nearer to a face than the wall is told, on every side of it and inside its
    /// faces, and one that keeps the wall is not. The block of 40 x 30 x 30, open at `z = 30`, with a
    /// box for its cavity: 5 from each face; then 4.95 from the face at `x = 0`, and from the bottom,
    /// alone, 1 % too thin; and 4.99, 0.2 %. 4.9975, 0.05 % too thin, passes: the wall is proved to a
    /// thousandth. Then out through the face at `x = 0`, with its corners and every quarter of its edges
    /// more than 5 from it. And 5 from each again, with a blind hole of radius 2 drilled from the
    /// bottom: up to
    /// `z = 8` it runs into the cavity through the middle of its floor, 8 from its nearest edge, and
    /// up to `z = 0.03` it ends 4.97 below that floor, which is no inset of the hole's.
    #[test]
    fn a_cavity_nearer_to_a_face_than_the_wall_is_told() {
        let keeps = |x: f64, z: f64, drilled: f64| {
            let mut k = Kernel::default();
            let mut block = create_box(&mut k, Point3::ZERO, 40.0, 30.0, 30.0).unwrap();
            if drilled > 0.0 {
                let below = Point3::new(20.0, 15.0, -1.0);
                let drill = create_cone(&mut k, below, 2.0, 2.0, 1.0 + drilled).unwrap();
                block = boolean_difference(&mut k, block, drill).unwrap();
            }
            let open = [face_at(&block, 30.0)];
            let corner = Point3::new(x, 5.0, z);
            let mut cavity = create_box(&mut k, corner, 35.0 - x, 20.0, 30.0 - z).unwrap();
            keeps_wall(&k, &mut block, &mut cavity, &open, 5.0).unwrap()
        };
        assert!(keeps(5.0, 5.0, 0.0), "a wall of 5 all round");
        assert!(keeps(6.0, 7.0, 0.0), "thicker on two sides");
        assert!(!keeps(4.95, 5.0, 0.0), "1 % too thin at x = 0");
        assert!(!keeps(5.0, 4.95, 0.0), "1 % too thin at the bottom");
        assert!(keeps(4.9975, 5.0, 0.0), "0.05 % too thin at x = 0");
        assert!(keeps(5.0, 4.9975, 0.0), "0.05 % too thin at the bottom");
        assert!(!keeps(4.99, 5.0, 0.0), "4.99 at x = 0");
        assert!(!keeps(5.0, 4.99, 0.0), "4.99 at the bottom");
        assert!(!keeps(-20.0, 5.0, 0.0), "out through the wall at x = 0");
        assert!(!keeps(5.0, 5.0, 8.0), "a hole through the floor");
        assert!(!keeps(5.0, 5.0, 0.03), "a hole 4.97 from the floor");
        assert!(keeps(5.0, 5.1, 0.03), "and 5.07 from a higher one");
    }

    /// #35649 (review): a seam that was mended counts by where its curve is. The block of 40 x 30 x 30,
    /// open at `z = 30`, with a box for its cavity 4.997 above the bottom, within what a wall of 5 may be
    /// thinner by. One edge of its floor is then 0.004 lower, 4.993 from the bottom, with a tolerance of
    /// 0.004 that says so: too thin, also where the cavity has that tolerance for all of it, which let
    /// the proof of the floor stand for the edge (#40645 review). The same tolerance alone, its curve
    /// in place, is no reason to refuse.
    #[test]
    fn a_mended_seam_nearer_than_the_wall_is_told() {
        let keeps = |lower: f64, loose: bool| {
            let mut k = Kernel::default();
            let mut block = create_box(&mut k, Point3::ZERO, 40.0, 30.0, 30.0).unwrap();
            let open = [face_at(&block, 30.0)];
            let corner = Point3::new(5.0, 5.0, 4.997);
            let mut cavity = create_box(&mut k, corner, 30.0, 20.0, 25.003).unwrap();
            let floor = face_at(&cavity, 4.997);
            let seam = face4::edges(&cavity, floor, None, false, None).unwrap()[0];
            let (from, to) = edge::start_end_vertices(&cavity, seam).unwrap();
            let [from, to] = [from, to].map(|v| {
                let at = cavity.vertex(v.unwrap()).unwrap().point;
                Point3::new(at.x, at.y, at.z - lower)
            });
            let line = Curve::from(create_line_segment(from, to).unwrap());
            let part = line.natural_interval();
            let edge = cavity.edge_mut(seam).unwrap();
            (edge.curve, edge.interval, edge.tolerance) = (Some(line), part, 0.004);
            if loose {
                cavity.set_tolerance(0.004);
            }
            keeps_wall(&k, &mut block, &mut cavity, &open, 5.0).unwrap()
        };
        for loose in [false, true] {
            assert!(keeps(0.0, loose), "in its place, all loose: {loose}");
            assert!(!keeps(0.004, loose), "4.993 off, all loose: {loose}");
        }
    }

    /// (#34749 review) A nearest point inside no face is told: the block of 40 x 30 x 30, open at
    /// `z = 30`, with a cone for its cavity that stands on its tip over the middle of the bottom, 5
    /// from it and then 4.99, told by the seam that ends in the tip. And with a box for its cavity, 5
    /// from each face, that has a vertex over the middle of its floor which ends no edge: in the
    /// floor, and then 0.01 below it, told by itself.
    #[test]
    fn a_tip_nearer_to_a_face_than_the_wall_is_told() {
        let keeps = |z: f64| {
            let mut k = Kernel::default();
            let mut block = create_box(&mut k, Point3::ZERO, 40.0, 30.0, 30.0).unwrap();
            let open = [face_at(&block, 30.0)];
            let tip = Point3::new(20.0, 15.0, z);
            let mut cavity = create_cone(&mut k, tip, 0.0, 9.0, 30.0 - z).unwrap();
            keeps_wall(&k, &mut block, &mut cavity, &open, 5.0).unwrap()
        };
        assert!(keeps(5.0), "5 from the bottom");
        assert!(!keeps(4.99), "4.99 from the bottom");

        let alone = |z: f64| {
            let mut k = Kernel::default();
            let mut block = create_box(&mut k, Point3::ZERO, 40.0, 30.0, 30.0).unwrap();
            let open = [face_at(&block, 30.0)];
            let corner = Point3::new(5.0, 5.0, 5.0);
            let mut cavity = create_box(&mut k, corner, 30.0, 20.0, 25.0).unwrap();
            let floor = face_at(&cavity, 5.0);
            let mut env = NotifyEnv {
                records: &mut NotifyRecords::new(),
                attributes: &mut AttributeStore::default(),
                context: None,
                key_of: &notify_ref,
            };
            let at = Point3::new(20.0, 15.0, z);
            cavity.set_editing_enabled(true);
            make_vertex_loop(&mut cavity, floor, at, OrientType::Opposite, &mut env).unwrap();
            assert_eq!(cavity.vertex_list().len(), 9);
            keeps_wall(&k, &mut block, &mut cavity, &open, 5.0).unwrap()
        };
        assert!(alone(5.0), "a vertex in the floor");
        assert!(!alone(4.99), "a vertex below the floor");
    }

    /// (#34749 review) A cavity that holds a face of the body is told, however far its own faces lie
    /// from it: the block of 40 x 30 x 30, open at `z = 30`, with a cavity 10 outside it all round;
    /// and with a hollow of 2 x 2 x 2 in its middle, the cavity 5 from each of its faces, 9 from the
    /// hollow's, whose inset is missing.
    #[test]
    fn a_cavity_that_holds_a_face_is_told() {
        let mut k = Kernel::default();
        let mut block = create_box(&mut k, Point3::ZERO, 40.0, 30.0, 30.0).unwrap();
        let open = [face_at(&block, 30.0)];
        let round = Point3::new(-10.0, -10.0, -10.0);
        let mut around = create_box(&mut k, round, 60.0, 50.0, 50.0).unwrap();
        assert!(!keeps_wall(&k, &mut block, &mut around, &open, 5.0).unwrap());

        let middle = Point3::new(19.0, 14.0, 14.0);
        let hollow = create_box(&mut k, middle, 2.0, 2.0, 2.0).unwrap();
        let mut hollowed = boolean_difference(&mut k, block, hollow).unwrap();
        assert_eq!(hollowed.face_list().len(), 12);
        let open = [face_at(&hollowed, 30.0)];
        let mut inset = create_box(&mut k, Point3::new(5.0, 5.0, 5.0), 30.0, 20.0, 25.0).unwrap();
        assert!(!keeps_wall(&k, &mut hollowed, &mut inset, &open, 5.0).unwrap());
    }

    /// The face of the block in the plane `z`.
    fn face_at(b: &Brep, z: f64) -> FaceId {
        bp1::faces(b, None)
            .unwrap()
            .into_iter()
            .find(|&f| corners_of(b, f).iter().all(|p| (p.z - z).abs() < 1e-9))
            .unwrap()
    }

    /// The bar 400 x 30 x 30 whose edge along `x` is cut off by a strip `middle(x)` from it, the
    /// strip's sections square to `x` at 45 degrees to both sides. `middle` closes under a 5 mm
    /// wall's `5 (sqrt(2) - 1)` up to `x = 200` and opens from there, and has a bulge of `high` over
    /// the 6 mm about `BULGE`, half way between two of the 64 sections of its inset, `x = 5..400`.
    fn bulging_bar(k: &mut Kernel, high: f64) -> Brep {
        use crate::nurbs::crv_fit::p1::ParamMethod;
        let bar = create_box(k, Point3::ZERO, 400.0, 30.0, 30.0).unwrap();
        let middle = |x: f64| {
            let off = x - BULGE;
            let part = if off.abs() < 3.0 {
                det::cos(std::f64::consts::PI * off / 6.0)
            } else {
                0.0
            };
            5.0 * (2.0_f64.sqrt() - 1.0) + SLOPE * (x - 200.0) + high * part * part
        };
        let half = 0.5_f64.sqrt();
        let point = |x: f64, m: f64| Point3::new(x, half * m - 20.0, half * m + 20.0);
        let mut along: Vec<f64> = vec![-10.0, 0.0, 40.0, 80.0, 110.0, 120.0];
        along.extend((-10..=10).map(|i| BULGE + 0.5 * f64::from(i)));
        along.extend([145.0, 160.0]);
        along.extend((5..=10).map(|i| 40.0 * f64::from(i)));
        along.push(410.0);
        let top: Vec<Point3> = along.iter().map(|&x| point(x, middle(x))).collect();
        let curve = create_curve_interp_points(&top, ParamMethod::ChordLength).unwrap();
        let corners = [
            top[top.len() - 1],
            point(410.0, -20.0),
            point(-10.0, -20.0),
            top[0],
        ];
        let mut sides = vec![Curve::from(curve)];
        sides.extend(
            corners
                .windows(2)
                .map(|w| Curve::from(create_line_segment(w[0], w[1]).unwrap())),
        );
        let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        let across = Vec3::new(0.0, half, -half);
        let cutter = create_linear_sweep(k, &refs, across, 40.0 * 2.0_f64.sqrt(), true).unwrap();
        boolean_difference(k, bar, cutter).unwrap()
    }

    /// Where [`bulging_bar`]'s bulge is, and what its strip gains over each millimetre of `x`.
    const BULGE: f64 = 5.0 + 395.0 * 20.5 / 64.0;
    const SLOPE: f64 = 0.004;

    /// (#34749 review) A strip that closes in every section and opens between two of them is not left
    /// out of the shell. The bar's strip closes up to `x = 200` under a 5 mm wall, and the shell open
    /// at `x = 400` has the cavity its planes give: `20^2 395` less the open part's
    /// `SLOPE^2 200^3 / 3`. With a bulge of 0.55 mm at `x = 131.5`, 3.09 mm from the next section on
    /// each side, the strip is 4.72 mm from the edge `y = z = 5` there: leaving it out makes the
    /// wall 4.72 mm and the cavity 0.183 mm3 too large (the square of what the bulge's own offset
    /// takes from the corner, along it). So the shell is built with the bulge, or refused: the bulge
    /// curves with a radius of 3.3 mm, so its inset folds, and with the strip split the loops there
    /// leave a gap. No other failure passes, so a fault of the kernel does not count as the refusal.
    #[test]
    fn a_strip_that_opens_between_two_sections_is_not_left_out() {
        use crate::error::offset::OffsetFailure;
        use crate::geom::extent1d::Extent1d;
        use crate::mass::integrator::properties::brep_volume_default;
        use crate::offset::offset_executive::p2::{shell_brep_simple, OffsetOptions, ShellOptions};
        use crate::query::contact::FaceClearance;

        let options = ShellOptions {
            offset: OffsetOptions {
                distance: -5.0,
                extend_convex_edges: true,
                merge_results: true,
            },
            create_offset_solid: false,
            merge_sheet_side_walls: false,
        };
        let cavity = 400.0 * 395.0 - SLOPE * SLOPE * 8.0e6 / 3.0;
        for (high, bulge) in [(0.0, 0.0), (0.55, 0.183)] {
            let mut k = Kernel::default();
            let mut b = bulging_bar(&mut k, high);
            let open = [end_face(&b, 400.0)];
            let solid = brep_volume_default(&k, &mut b, 1e-9).unwrap();
            match shell_brep_simple(&mut k, &b, options, &open) {
                Ok(mut made) => {
                    let got = solid - brep_volume_default(&k, &mut made, 1e-9).unwrap();
                    let want = cavity - bulge;
                    assert!((got - want).abs() < 0.02, "{high}: {got} against {want}");
                }
                Err(e) => {
                    let of_the_bulge = matches!(
                        e.offset_failure(),
                        Some(
                            OffsetFailure::Folds { .. } | OffsetFailure::LoopGapUncertified { .. }
                        )
                    );
                    assert!(
                        high > 0.0 && of_the_bulge,
                        "{high}: not the bulge's fold: {e}"
                    );
                }
            }
            // the strip against the edge its neighbours' insets meet in, where it is closed
            let is_strip = |f: &FaceId| {
                let corners = corners_of(&b, *f);
                corners.iter().all(|p| p.y < 5.0 && p.z < 5.0)
            };
            let strip = bp1::faces(&b, None).unwrap().into_iter().find(is_strip);
            let ready = FaceClearance::of(&k, &b, strip.unwrap(), Point3::ZERO).unwrap();
            let met = [Point3::new(5.0, 5.0, 5.0), Point3::new(200.0, 5.0, 5.0)];
            let edge = Curve::from(create_line_segment(met[0], met[1]).unwrap());
            let whole: Extent1d = edge.natural_interval();
            let mut proves = |gap: f64| ready.proves(&k, &mut b, &edge, whole, gap).unwrap();
            let least = if high > 0.0 { 4.724 } else { 5.0 };
            assert!(proves(least - 0.01), "{high}");
            assert!(!proves(least + 0.01), "{high}");
        }
    }

    /// Where along `x` the chamfer's inset by `wall` closes: its neighbours' insets meet in the
    /// line `y = z = wall`, and its own is `y + z = 2 + x / 20 + wall sqrt(2 + 1 / 400)`.
    pub(in crate::offset) fn closes_at(wall: f64) -> f64 {
        (wall * (2.0 - (2.0 + GAIN * GAIN).sqrt()) - LEGS) / GAIN
    }

    /// The wall that closes the chamfer's inset at `x`: [`closes_at`] the other way round.
    fn wall_closing_at(x: f64) -> f64 {
        (LEGS + GAIN * x) / (2.0 - (2.0 + GAIN * GAIN).sqrt())
    }

    fn corners_of(b: &Brep, f: FaceId) -> Vec<Point3> {
        let mut out = Vec::new();
        for e in face4::edges(b, f, None, false, None).unwrap() {
            let (start, end) = edge::start_end_vertices(b, e).unwrap();
            out.extend([start, end].map(|v| b.vertex(v.unwrap()).unwrap().point));
        }
        out
    }

    /// The face in the plane `x = at`.
    pub(in crate::offset) fn end_face(b: &Brep, at: f64) -> FaceId {
        bp1::faces(b, None)
            .unwrap()
            .into_iter()
            .find(|&f| corners_of(b, f).iter().all(|p| (p.x - at).abs() < 1e-9))
            .unwrap()
    }

    /// What `split` makes of the chamfered block, and how many faces, edges and vertices the
    /// block gains; `any` must say beforehand whether it finds a piece that closes: in part, or all
    /// of the chamfer, which is wider at one end than at the other.
    fn split_at(wall: f64, open_at: f64) -> (Option<Splits>, Brep, [usize; 3]) {
        let mut k = Kernel::default();
        let b = widening_chamfer(&mut k);
        let open = [end_face(&b, open_at)];
        let count = |b: &Brep| {
            [
                bp1::faces(b, None).unwrap().len(),
                bp1::edges(b, None).unwrap().len(),
                bp1::vertices(b, None).unwrap().len(),
            ]
        };
        let before = count(&b);
        assert_eq!(before, [7, 15, 10], "a block with one edge cut off");
        let closes = any(&mut k, &b, &open, wall, SMOOTH).unwrap();
        assert_eq!(count(&b), before, "`any` leaves the body alone");
        let mut copy = b.clone_standing_for_self_keeping_definitions().unwrap();
        let made = split(&mut k, &mut copy, &open, wall, SMOOTH).unwrap();
        let found = made.as_ref().is_some_and(|m| !m.closed.is_empty());
        assert_eq!(found, closes, "wall {wall}");
        let after = count(&copy);
        let gained = [0, 1, 2].map(|i| after[i] - before[i]);
        (made, copy, gained)
    }

    /// #34749: a flat strip is split where its inset closes. A 5 mm wall closes the chamfer's
    /// inset from the narrow end to `x = 18.4903`; there the insets of the chamfer and of its two
    /// neighbours meet in one point, `(18.4903, 5, 5)`. The narrow part is the one closed piece,
    /// and both ends of the split take that point: within the tolerance over the strip's
    /// widening, since a strip counts as closed while it is no wider than the tolerance.
    #[test]
    fn a_strip_is_split_where_its_inset_closes() {
        let wall = 5.0;
        let x = closes_at(wall);
        assert!((x - 18.4903).abs() < 1e-4, "{x}");
        let (made, b, gained) = split_at(wall, 40.0);
        let made = made.unwrap();
        // the new edge and its two ends, which halve the two rails
        assert_eq!(gained, [1, 3, 2]);
        assert_eq!(made.closed.len(), 1);
        let (piece, _) = made.closed[0];
        let corners = corners_of(&b, piece);
        assert!(corners.iter().any(|p| p.x.abs() < 1e-9), "{corners:?}");
        assert!(corners.iter().all(|p| p.x < x + 0.5), "{corners:?}");
        assert_eq!(made.corners.len(), 2);
        let want = Point3::new(x, wall, wall);
        for &(v, corner) in &made.corners {
            assert!(corner.distance(want) < 20.0 * b.tolerance(), "{corner:?}");
            let at = b.vertex(v).unwrap().point;
            assert!((at.x - x).abs() < 0.5, "{at:?}");
        }
    }

    /// #39522: the block with its widening chamfer, cut off by the plane `y + z = 30`, is a prism on a
    /// triangle, and its ends are faces of four edges, between the same two faces `y = 0` and `z = 0`
    /// as the chamfer. Where a 5 mm wall closes the chamfer's inset at the end `x = 0`, it closes
    /// that end's inset from the chamfer to `y = z = 5` too: one edge that closes, told by both. The
    /// chamfer alone is split, at the corner `(18.4903, 5, 5)`, and the end stays whole. At 8 mm
    /// the chamfer closes along all of it, at both ends, and nothing is split.
    #[test]
    fn an_edge_that_closes_between_two_strips_is_split_in_one() {
        for (wall, gained, corners) in [(5.0, [1, 3, 2], 2), (8.0, [0; 3], 0)] {
            let mut k = Kernel::default();
            let b = widening_chamfer(&mut k);
            let outline = [
                Point3::new(-1.0, 40.0, -10.0),
                Point3::new(-1.0, 40.0, 40.0),
                Point3::new(-1.0, -10.0, 40.0),
            ];
            let [p, q, r] = outline;
            let sides = [(p, q), (q, r), (r, p)]
                .map(|(a, b)| Curve::from(create_line_segment(a, b).unwrap()));
            let refs = [0, 1, 2].map(|i| Some(&sides[i]));
            let along = Vec3::new(1.0, 0.0, 0.0);
            let cutter = create_linear_sweep(&mut k, &refs, along, 42.0, true).unwrap();
            let b = boolean_difference(&mut k, b, cutter).unwrap();
            let count = |b: &Brep| {
                [
                    bp1::faces(b, None).unwrap().len(),
                    bp1::edges(b, None).unwrap().len(),
                    bp1::vertices(b, None).unwrap().len(),
                ]
            };
            assert_eq!(count(&b), [6, 12, 8], "a prism with one corner cut off");
            let mut copy = b.clone_standing_for_self_keeping_definitions().unwrap();
            let made = split(&mut k, &mut copy, &[], wall, SMOOTH)
                .unwrap()
                .unwrap();
            let [f, e, v] = count(&copy);
            assert_eq!([f - 6, e - 12, v - 8], gained, "wall {wall}");
            assert_eq!((made.closed.len(), made.corners.len()), (1, corners));
            let want = Point3::new(closes_at(wall), wall, wall);
            for &(_, corner) in &made.corners {
                assert!(corner.distance(want) < 20.0 * b.tolerance(), "{corner:?}");
            }
        }
    }

    /// #40645 (review): a strip that the ordinary offset leaves out itself stays with it where another
    /// strip of the body is split. The block with its widening chamfer gets a second one, of 2 mm all
    /// along the edge across from it: a 5 mm wall closes the first up to `x = 18.4903`, and the second
    /// along its whole length. Alone the second asks for no split, and beside the first the closed
    /// piece is the first one's only.
    #[test]
    fn a_strip_left_to_the_offset_stays_so_beside_one_that_is_split() {
        let mut k = Kernel::default();
        let outline = [
            Point3::new(-1.0, 18.0, 40.0),
            Point3::new(-1.0, 40.0, 18.0),
            Point3::new(-1.0, 40.0, 40.0),
        ];
        let sides: Vec<Curve> = (0..3)
            .map(|i| Curve::from(create_line_segment(outline[i], outline[(i + 1) % 3]).unwrap()))
            .collect();
        let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        let along = Vec3::new(1.0, 0.0, 0.0);
        let cut_off = |k: &mut Kernel, b: Brep| {
            let cutter = create_linear_sweep(k, &refs, along, 42.0, true).unwrap();
            boolean_difference(k, b, cutter).unwrap()
        };
        let block = create_box(&mut k, Point3::ZERO, 40.0, 30.0, 30.0).unwrap();
        let alone = cut_off(&mut k, block);
        let open = [end_face(&alone, 40.0)];
        assert!(!any(&mut k, &alone, &open, 5.0, SMOOTH).unwrap());

        let widening = widening_chamfer(&mut k);
        let mut both = cut_off(&mut k, widening);
        assert_eq!(bp1::faces(&both, None).unwrap().len(), 8);
        let open = [end_face(&both, 40.0)];
        assert!(any(&mut k, &both, &open, 5.0, SMOOTH).unwrap());
        let made = split(&mut k, &mut both, &open, 5.0, SMOOTH)
            .unwrap()
            .unwrap();
        assert_eq!(made.closed.len(), 1);
        let corners = corners_of(&both, made.closed[0].0);
        assert!(corners.iter().all(|p| p.y + p.z < 10.0), "{corners:?}");
    }

    /// A strip that stays open along its whole length, or closes along all of it, is not split:
    /// at 3 mm the chamfer's inset is open everywhere (it would close at `x = -4.9`), and nothing
    /// is to do; at 8 mm it is closed everywhere (`x = 53.6`), and the chamfer itself is the one
    /// closed piece, with no corner.
    #[test]
    fn a_strip_open_or_closed_along_its_whole_length_is_not_split() {
        assert!(closes_at(3.0) < 0.0 && closes_at(8.0) > 40.0);
        let (open, _, gained) = split_at(3.0, 40.0);
        assert!(open.is_none());
        assert_eq!(gained, [0; 3]);
        let (closed, _, gained) = split_at(8.0, 40.0);
        let closed = closed.unwrap();
        assert_eq!((closed.closed.len(), closed.corners.len()), (1, 0));
        assert_eq!(gained, [0; 3]);
    }

    /// A strip's inset ends on the insets of the faces at its ends, or on the faces the shell
    /// opens, not in a section square to its rail, which meets the end plane at a slant here (the
    /// chamfer's rail turns 1 mm in 20).
    ///
    /// - 3.6 mm closes the chamfer up to `x = 2.1`. With the narrow end closed the inset starts at
    ///   `x = 3.6`, so nothing of it closes; with that end open it starts at 0 and is split.
    /// - The wall that closes it up to `x = 39.95` leaves 0.05 mm open at an open wide end, past
    ///   the last section square to the rail (`x = 39.86` at the corner): it is split there too.
    ///   With the wide end closed the inset ends at `x = 33.2`, and is closed all along.
    #[test]
    fn a_strip_is_measured_over_its_inset_and_no_further() {
        let x = closes_at(3.6);
        assert!((x - 2.113).abs() < 1e-3, "{x}");
        assert!(split_at(3.6, 40.0).0.is_none());
        let (made, b, _) = split_at(3.6, 0.0);
        let made = made.unwrap();
        assert_eq!((made.closed.len(), made.corners.len()), (1, 2));
        for (_, corner) in made.corners {
            let want = Point3::new(x, 3.6, 3.6);
            assert!(corner.distance(want) < 20.0 * b.tolerance(), "{corner:?}");
        }

        let wall = wall_closing_at(39.95);
        let (made, b, _) = split_at(wall, 40.0);
        let made = made.unwrap();
        assert_eq!((made.closed.len(), made.corners.len()), (1, 2));
        for (_, corner) in made.corners {
            let want = Point3::new(39.95, wall, wall);
            assert!(corner.distance(want) < 20.0 * b.tolerance(), "{corner:?}");
        }
        let (made, _, gained) = split_at(wall, 0.0);
        assert_eq!(made.unwrap().corners.len(), 0);
        assert_eq!(gained, [0; 3]);
    }

    /// A section across a chamfer that runs 197 degrees round a hole meets its outer rail (radius 35)
    /// beside the point of its inner one (radius 25), at the same angle, 10 away: never on the far
    /// side of the hole, 60 away, where the plane of the section crosses the arc again for the first
    /// 17 degrees and the last. The whole-body pin is
    /// `cube_with_fillet_punctured_by_chamfered_hole_shells_closed_and_open` (solidcore-ops).
    #[test]
    fn a_section_meets_a_rail_on_its_own_side_of_the_axis() {
        let k = Kernel::default();
        let curve = Curve::from(create_arc(Point3::ZERO, 35.0, 0.0, 197.0).unwrap());
        let span = curve.natural_interval();
        let rail = Path { curve, span };
        for degrees in [0.0_f64, 5.0, 16.0, 60.0, 98.5, 140.0, 181.0, 192.0, 197.0] {
            let angle = degrees.to_radians();
            let (sin, cos) = (det::sin(angle), det::cos(angle));
            let section = Section {
                through: Point3::new(25.0 * cos, 25.0 * sin, 0.0),
                along: Vec3::new(-sin, cos, 0.0),
            };
            let t = rail.meets(&k, section, 1.0e-5).unwrap();
            let (met, _) = rail.at(&k, t).unwrap().unwrap();
            let want = Point3::new(35.0 * cos, 35.0 * sin, 0.0);
            assert!(met.distance(want) < 1.0e-6, "{degrees} degrees: {met:?}");
        }
    }

    /// An open part at the end of a strip whose inset is thinner than the tolerance has no face of
    /// its own: its neighbours' insets, run on past it, meet within the tolerance of it. The
    /// chamfer's inset `d` past the point where it closes is `d / (20 sqrt 2)` from the line where
    /// its neighbours meet, so 26 tolerances of `x` leave a sliver (0.92 of a tolerance) and 100
    /// leave a face (3.5 tolerances).
    #[test]
    fn a_sliver_at_the_end_of_a_strip_counts_as_closed() {
        let tol = widening_chamfer(&mut Kernel::default()).tolerance();
        for (left, corners) in [(26.0, 0), (100.0, 2)] {
            let (made, _, _) = split_at(wall_closing_at(40.0 - left * tol), 40.0);
            let made = made.unwrap();
            assert_eq!(made.closed.len(), 1, "{left}");
            assert_eq!(made.corners.len(), corners, "{left} tolerances open");
        }
    }
}
