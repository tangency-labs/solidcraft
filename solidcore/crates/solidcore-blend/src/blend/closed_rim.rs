//! (not upstream) A closed circular rim whose radius law turns where the rim closes (#29647): the
//! rim's one vertex moved to a place where the law runs smoothly, for the round, and put back
//! after it.
//!
//! Upstream: none. A variable round of a closed edge joins its two ends in one section at the
//! edge's vertex, so its law must run on smoothly there. Where the law turns there (1 -> 2 -> 1
//! round a cylinder's rim), the round's ends are two circles of one ball, a corner like one
//! inside the edge, which is built as two pieces (`blend::law_corners`). The vertex is no
//! feature of the body: it lies where the seam of the wall beside the rim ends, and a seam is
//! the surface's parameterisation (#2864). So the wall's seam is turned about its axis until the
//! rim's vertex lies where the law is smooth, and the law is read on from there
//! ([`FilletLaw::radii_from`]): the corner then lies inside the edge, and the round is built as
//! any round with corners inside its edge. After it the seam goes back to its ruling
//! ([`TurnedRim::seams_back`]), where a later round of the wall's other rim starts its law.
//!
//! The same turn starts a law where it is asked to start ([`start_rim_at`]): a variable round of a
//! closed edge runs its law from its start point where that lies on the edge, within the edge's
//! tolerance, as it runs from the end nearest the start point on an open edge. A circle's rim is
//! read along its axis: a start point on the cylinder through it about its axis starts the law at
//! the rim's point at its angle, so that a rim moved along its axis, a part made taller, keeps its
//! start. Laid from the edge's vertex, the law began where the seam happened to be (a cylinder's at
//! 35.1 degrees from its X axis), whatever start was given. So the seams are turned until the
//! vertex lies at the start, and the law is laid from there unchanged, in the edge's own direction
//! and the rim's own parameter, turned with it, as on a body whose seam lies there. A start point
//! off the edge asks for no place on it: one start serves every edge a fillet takes, and the Fillet
//! window fills in a point of the first, and a start is a fixed point, which a part moved since has
//! left. Such a rim's law is laid from its vertex as it was, and so are a law of one radius, an
//! open edge, and a start so near the vertex that the law started there changes no radius by more
//! than the vertex's tolerance: turned by a hair, the wall's seam would go back a hair from the
//! round's own vertex. A rim turned so builds a round no earlier version built, so there is no
//! round to keep by trying it as it closes first: a law that turns where it closes is turned on
//! first ([`turn_rim`]: by a quarter where it has a corner inside the rim, half a turn where it has
//! none), its corner where it closes built inside the edge as any other, and joined as it closes
//! only where that fails. Joined in one
//! section where the round's two ends nearly coincide, the round as it closes builds at some places
//! of a rim and not at others, and where it builds it is off its balls by up to some hundredths of
//! a mm3.
//!
//! | Rust                      | What                                                       |
//! |---------------------------|------------------------------------------------------------|
//! | [`turn_rim`]              | the seams beside a rim turned, and the rim with its law    |
//! | [`start_rim_at`], [`RimStart`] | the seams turned so the law starts at the start point |
//! | [`smooth_quarter`]        | where [`turn_rim`] puts the vertex for a law               |
//! | [`TurnedRim`]             | the rim after the turn, and the surfaces to put back       |
//! | `turned_to` (private)     | the seams turned so the vertex lies at a point of the rim  |
//! | `steepest_slope` (private) | a bound on a law's slope, the share it is turned by       |
//! | `smooth_place` (private)  | where on the edge the vertex goes                          |
//! | `along_the_rim` (private) | a smooth law along the rim's length, in its parameter      |
//! | `one_placed` (private)    | whether two surfaces are one, their seams on one ruling    |
//!
//! Circles only. A law with corners runs in its edge curve's own parameter
//! ([`FilletLaw::along_arc_length`] declines it), so the rim must have the same parameter after
//! the turn as before it. A circle's is that of its rational form, four quarter arcs: a turn by
//! quarters gives it exactly, by any other angle it does not. So only quarters are taken, and a
//! law with a corner on each of them is declined. (A law started at the start point turns by any
//! angle: it is laid along the turned rim's own parameter from the new vertex, as on a body whose
//! seam lies there.) The turned rim is read back from the body and must be the whole circle, or
//! the turn is declined.
//!
//! A law with no corner inside the edge (a smooth law, 1 -> 2 -> 1 with slopes that differ where
//! the rim closes) has its vertex moved half a turn on. The round reads such a law along the rim's
//! length where it can ([`FilletLaw::along_arc_length`]), and a law with a corner in its edge's
//! own parameter, so the law read on from there would be another round than the one asked for (for
//! the parabola 2 + 2 u (1 - u), up to 0.0046 off). So the law is first taken along the rim's
//! length as the round takes it, a law of the rim's own parameter, and that law is read on: the
//! turned law runs in the turned rim's parameter, the same at every point of the rim. It goes round
//! the rim twice, from half a turn back, so the round's run-on past the turned rim's vertex reads
//! the law as it goes on round the rim. A law the round does not take along the length keeps the
//! rim's parameter, and is read on from half a turn as any other.
//!
//! Open (#29647): the round of the turned rim does not build on every rim. It is refused on some
//! rims of revolved arcs, and on a revolved spline wall's, though the same law started a quarter
//! round on builds.
//!
//! Deviations: none (not a port). No recursion.

use crate::blend::chain_seams::uv_exchanged;
use crate::blend::fillet_law::{FilletLaw, FilletLawKind};
use crate::blend::fillet_standard_solver::p2::LAW_RUN_ON;
use crate::curve::curve::CurveKind;
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::query::edge::closest_point;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::seam_turn::{angle_about, turn_seam, turned_by};
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// A radius law as [`FilletLaw::of_radii`] takes it.
#[derive(Debug, Clone, Copy)]
pub struct RadiiLaw<'a> {
    /// The degree.
    pub degree: usize,
    /// The knots, from 0 to 1.
    pub knots: &'a [f64],
    /// The control radii.
    pub radii: &'a [f64],
    /// The law runs from the edge's end.
    pub reversed: bool,
}

/// A rim after [`turn_rim`].
#[derive(Debug)]
pub struct TurnedRim {
    /// The rim's edge: the one it was, or a piece of it that took over the rest.
    pub edge: EdgeId,
    /// The law along it: at every point of the rim the radius it had there ([`turn_rim`]), or
    /// the law as given, from the turned vertex on ([`start_rim_at`]).
    pub law: FilletLaw,
    /// The law runs from the turned edge's end ([`FilletLaw::of_radii`]): the edge runs the other
    /// way round from the rim it was, or the law did from the rim's end.
    pub reversed: bool,
    /// The turns made.
    turns: Vec<Turn>,
}

/// A face's seam turned for the round.
#[derive(Debug)]
struct Turn {
    /// The surface the face had.
    was: Surface,
    /// That surface turned, as the face was given it.
    turned: Surface,
    /// The other faces that lay on the turned surface already: their seams were not turned.
    others: Vec<FaceId>,
}

impl TurnedRim {
    /// The seams put back once the round is built: each face on a turned surface is given the
    /// surface it had ([`turn_seam`]). The faces are found by that surface (`one_placed`), as
    /// `chain_seams::seams_back` finds a cylinder's: the round cuts the wall along its rail and
    /// deletes a piece, so what is left of the wall need not be the face that was turned.
    ///
    /// Each surface goes back facing the way its face faces now, as `chain_seams::seams_back`
    /// gives it (tangency-labs/solidcraft#39473): the blend's stitch reverses the wall of a hole,
    /// whose surface then has U and V exchanged against the one kept from before the blend. Given
    /// that one as it was, the face would be read inside out, and its seam be made on the parts of
    /// the surface past the wall's ends, not on the wall.
    ///
    /// # Errors
    /// Those of [`turn_seam`], of reversing a surface and of comparing them. After an error the
    /// caller gives the body up.
    pub fn seams_back(&self, k: &mut Kernel, b: &mut Brep) -> Result<()> {
        for turn in &self.turns {
            for f in b.face_list().to_vec() {
                let Some(now) = b.face(f)?.surface.as_ref() else {
                    continue;
                };
                if turn.others.contains(&f) || !one_placed(k, now, &turn.turned)? {
                    continue;
                }
                let reversed = uv_exchanged(now) != uv_exchanged(&turn.turned);
                let mut was = turn.was.clone();
                if reversed {
                    was.swap_uv(k)?;
                }
                turn_seam(k, b, f, was)?;
            }
        }
        Ok(())
    }
}

/// The seams that end at the vertex of `rim`, a closed edge whose curve is a whole circle,
/// turned so that the vertex lies where `law` runs smoothly (`smooth_place`; half a turn on for a
/// law with no corner inside the edge), and the law read on from there. `None`, with nothing
/// changed, where the rim is not such a circle, the law has a corner on every quarter of it (see
/// the module), an edge that is not such a seam ends at its vertex, or a seam's surface is not
/// one of revolution; `None` also
/// where the turned rim read back is not the same circle whole, the body then left turned: the
/// caller runs this under a rollback, as it must for an error.
///
/// # Errors
/// Those of reading the rim, of the turns and of the law.
pub fn turn_rim(
    k: &mut Kernel,
    b: &mut Brep,
    rim: EdgeId,
    law: RadiiLaw<'_>,
) -> Result<Option<TurnedRim>> {
    let RadiiLaw {
        degree,
        knots,
        radii,
        reversed,
    } = law;
    let (Some(before), Some(v)) = (Circle::of(k, b, rim)?, edge::start_vertex(b, rim)?) else {
        return Ok(None);
    };
    let unit = Extent1d::from_min_max(0.0, 1.0);
    let laid = FilletLaw::of_radii(degree, knots, radii, reversed)?;
    let corners = laid.corner_parameters(&unit, false)?;
    // a law with no corner inside the edge goes half a turn on, as the round reads it: along the
    // rim's length where it can, else in the rim's parameter (see the module)
    let (at, along_its_length) = if corners.is_empty() {
        (HALF, along_the_rim(k, b, rim, &laid)?)
    } else {
        let Some(at) = smooth_place(&corners) else {
            return Ok(None);
        };
        (at, None)
    };
    let (to, along) = before.at(k, b, rim, at)?;
    let Some((edge, backwards, turns)) = turned_to(k, b, rim, &before, v, (to, along))? else {
        return Ok(None);
    };
    let law = if let Some(along) = along_its_length {
        // the law round the rim twice, from half a turn back: on the turned rim it runs from -1/2
        // to 3/2, the rim's share 0 to 1 at the turned rim's share 1/2 on (the edge map is the
        // turned rim, 0 to 1)
        let mut twice: Vec<f64> = along
            .knots
            .iter()
            .take(along.knots.len().saturating_sub(1))
            .map(|&u| u - HALF)
            .collect();
        twice.extend(along.knots.iter().skip(along.degree + 1).map(|&u| u + HALF));
        let mut round = along.radii.clone();
        round.extend(along.radii.iter().skip(1));
        FilletLaw::of_radii(along.degree, &twice, &round, backwards)?.keeping_parameter()
    } else {
        let (knots, radii) = FilletLaw::radii_from(degree, knots, radii, reversed, at)?;
        FilletLaw::of_radii(degree, &knots, &radii, backwards)?
    };
    Ok(Some(TurnedRim {
        edge,
        law,
        reversed: backwards,
        turns,
    }))
}

/// The share of a closed edge at which [`turn_rim`] puts the edge's vertex for `law`
/// (`smooth_place`): the quarter farthest from the law's corners inside the edge and where it
/// closes, half a turn on for a law with no corner inside the edge. `None` where it has a corner
/// within [`CLEAR`] of every quarter, and [`turn_rim`] does not turn the rim. The rim itself is
/// not read.
///
/// # Errors
/// Those of the law and of its corners.
pub fn smooth_quarter(law: RadiiLaw<'_>) -> Result<Option<f64>> {
    let unit = Extent1d::from_min_max(0.0, 1.0);
    let corners = FilletLaw::of_radii(law.degree, law.knots, law.radii, law.reversed)?
        .corner_parameters(&unit, false)?;
    Ok(if corners.is_empty() {
        Some(HALF)
    } else {
        smooth_place(&corners)
    })
}

/// Where a closed rim's radius law starts ([`start_rim_at`]).
#[derive(Debug)]
pub enum RimStart {
    /// Laid as it is, from the edge's vertex: an open edge, a law of one radius, a start point that
    /// does not lie on the edge (on a circle's, seen along its axis), within its tolerance, or one
    /// so near the vertex that the law started there changes no radius by more than the vertex's
    /// tolerance.
    AsLaid,
    /// Laid from the start point on the rim, where the turned seams put its vertex.
    Turned(Box<TurnedRim>),
    /// Not laid: the start point asks for another place than the vertex, and the edge is no
    /// whole circle whose seams can be turned there (see [`turn_rim`]).
    Unturned,
}

/// Where the variable round of `rim` by `law` starts: a closed edge's law starts at `start` where
/// that lies on the edge, within its tolerance (a circle's seen along its axis, at the circle's
/// point at the start's angle), and from its vertex as laid where it does not (see the module). Where that is another place than the vertex, the seams that end at the vertex are
/// turned so that it lies there ([`TurnedRim`], with the law laid from it in the rim's own
/// direction), the caller to put them back after the round ([`TurnedRim::seams_back`]);
/// [`RimStart::Unturned`], with the body left turned or not, where they cannot be: the caller runs
/// this under a rollback, as it must for an error.
///
/// # Errors
/// Those of reading the rim and its point nearest the start, of the turns and of the law.
pub fn start_rim_at(
    k: &mut Kernel,
    b: &mut Brep,
    rim: EdgeId,
    start: Point3,
    law: RadiiLaw<'_>,
) -> Result<RimStart> {
    let RadiiLaw {
        degree,
        knots,
        radii,
        reversed,
    } = law;
    // a law of one radius is the same from every place
    let (_, kept) = FilletLaw::without_idle_ends(degree, knots, radii);
    let one_radius = kept.iter().all(|&r| Some(&r) == kept.first());
    if !edge::is_closed(b, rim)? || one_radius {
        return Ok(RimStart::AsLaid);
    }
    let Some(v) = edge::start_vertex(b, rim)? else {
        return Ok(RimStart::Unturned);
    };
    let Some(nearest) = closest_point(k, b, rim, start)? else {
        return Ok(RimStart::AsLaid);
    };
    let Some(curve) = edge::curve(b, rim)? else {
        return Ok(RimStart::Unturned);
    };
    let values = curve.evaluate(k, nearest.parameter, 1, false, false)?;
    let (Some(&to), Some(&along)) = (values.first(), values.get(1)) else {
        return Ok(RimStart::Unturned);
    };
    // a start point off the rim asks for no place on it: a point of another rim rounded with it,
    // or one the part has moved away from since. A circle's rim is read along its axis, so that a
    // rim moved along it (a part made taller) keeps its start
    let circle = Circle::of(k, b, rim)?;
    let off = match &circle {
        Some(c) => (c.off_axis(start) - c.radius).abs(),
        None => to.distance(start),
    };
    if off > edge::tolerance(b, rim)?.max(k.tolerances.zone_tol_3d) {
        return Ok(RimStart::AsLaid);
    }
    let within = vertex::tolerance(b, v)?.max(k.tolerances.zone_tol_3d);
    if vertex::point(b, v)?.distance(to) <= within {
        return Ok(RimStart::AsLaid);
    }
    // the law started there is the law laid from the vertex turned by the share of the rim between
    // them, the short way round, which changes no radius by more than the law's steepest slope times
    // that share: within the vertex's tolerance it is the same round
    let interval = b.edge(rim)?.interval;
    let share = (nearest.parameter - interval.min()) / interval.length();
    let laid = FilletLaw::of_radii(degree, knots, radii, reversed)?;
    if steepest_slope(&laid)? * share.min(1.0 - share) <= within {
        return Ok(RimStart::AsLaid);
    }
    let Some(before) = circle else {
        return Ok(RimStart::Unturned);
    };
    let Some((edge, backwards, turns)) = turned_to(k, b, rim, &before, v, (to, along))? else {
        return Ok(RimStart::Unturned);
    };
    let reversed = reversed != backwards;
    Ok(RimStart::Turned(Box::new(TurnedRim {
        edge,
        law: FilletLaw::of_radii(degree, knots, radii, reversed)?,
        reversed,
        turns,
    })))
}

/// A bound on how steeply `law` changes its radius along the share of its edge: the largest of its
/// derivative's control radii, `degree (r[i + 1] - r[i]) / (t[i + degree + 1] - t[i + 1])`, which
/// the derivative, a B-spline too, lies between. They are read off the law curve as it is built
/// (`FilletLaw::of_radii`), whose construction takes the mean of the radii at a knot held more
/// than the degree times: what the round is built with, not the radii given. Two radii that differ
/// over knots that coincide, a law that is no B-spline and a knot the curve lacks are an unbounded
/// slope; a radius or a knot that is not finite makes it not a number. Neither lays a law as it was.
///
/// # Errors
/// Those of reading the law curve's degree, knots and control points.
fn steepest_slope(law: &FilletLaw) -> Result<f64> {
    let FilletLawKind::BSpline { law_curve, .. } = &law.kind else {
        return Ok(f64::INFINITY);
    };
    let degree = law_curve.degree()?;
    let (unique, mults) = law_curve.knots(None)?;
    let knots: Vec<f64> = unique
        .iter()
        .zip(&mults)
        .flat_map(|(&u, &m)| std::iter::repeat_n(u, m))
        .collect();
    let radii: Vec<f64> = law_curve
        .control_polygon()?
        .0
        .iter()
        .map(|point| point.x)
        .collect();
    let p = degree as f64;
    Ok(radii
        .iter()
        .zip(radii.iter().skip(1))
        .enumerate()
        .map(|(i, (r0, r1))| {
            let last = i.checked_add(degree).and_then(|j| j.checked_add(1));
            let first = i.checked_add(1);
            let (Some(hi), Some(lo)) = (
                last.and_then(|j| knots.get(j)),
                first.and_then(|j| knots.get(j)),
            ) else {
                return f64::INFINITY;
            };
            let span = hi - lo;
            if span != 0.0 {
                (p * (r1 - r0) / span).abs()
            } else if r0 == r1 {
                0.0
            } else {
                f64::INFINITY
            }
        })
        .fold(0.0, |most, slope| {
            if slope.is_nan() || slope > most {
                slope
            } else {
                most
            }
        }))
}

/// The seams that end at the vertex `v` of `rim`, the whole circle `before`, turned so that the
/// vertex lies at `to`, the rim's point there running along `along`: the rim as the body then has
/// it, whether it runs the other way round from `along` there, and the turns made. `None` where
/// the seams cannot be turned so ([`seams_through`]), or the turned rim read back is not the same
/// circle whole, starting at `to`, the body then left turned.
fn turned_to(
    k: &mut Kernel,
    b: &mut Brep,
    rim: EdgeId,
    before: &Circle,
    v: VertexId,
    (to, along): (Point3, Vec3),
) -> Result<Option<(EdgeId, bool, Vec<Turn>)>> {
    let Some(turns) = seams_through(k, b, rim, v, to)? else {
        return Ok(None);
    };
    let mut faces = edge::faces(b, rim, None)?;
    faces.sort();
    let mut made = Vec::new();
    for (f, was, turned) in turns {
        let mut others = Vec::new();
        for &g in b.face_list() {
            if let Some(s) = b.face(g)?.surface.as_ref() {
                if g != f && one_placed(k, s, &turned)? {
                    others.push(g);
                }
            }
        }
        turn_seam(k, b, f, turned.clone())?;
        made.push(Turn {
            was,
            turned,
            others,
        });
    }
    // the rim as the body now has it: the closed edge between the same faces at the new vertex
    let mut found = None;
    for e in b.edge_list().to_vec() {
        if !edge::is_closed(b, e)? {
            continue;
        }
        let Some(v) = edge::start_vertex(b, e)? else {
            continue;
        };
        let within = vertex::tolerance(b, v)?.max(k.tolerances.zone_tol_3d);
        let mut beside = edge::faces(b, e, None)?;
        beside.sort();
        if beside == faces && vertex::point(b, v)?.distance(to) <= within {
            found = Some((e, within));
        }
    }
    let Some((e, within)) = found else {
        return Ok(None);
    };
    let Some(after) = Circle::of(k, b, e)? else {
        return Ok(None);
    };
    let (start, direction) = after.at(k, b, e, 0.0)?;
    if after.centre.distance(before.centre) > within
        || (after.radius - before.radius).abs() > within
        || start.distance(to) > within
    {
        return Ok(None);
    }
    Ok(Some((e, direction.dot(along) < 0.0, made)))
}

/// Half a turn of a closed edge, where the vertex goes for a law with no corner inside it.
const HALF: f64 = 0.5;

/// A law as [`FilletLaw::of_radii`] takes it: its degree, knots and control radii.
struct LawOfRadii {
    degree: usize,
    knots: Vec<f64>,
    radii: Vec<f64>,
}

/// The law `laid` of the closed edge `rim` (from 0 to 1 along the edge, no corner inside it) as
/// the round reads it along the rim's length ([`FilletLaw::along_arc_length`], as the solver
/// takes it, with its run-on past the edge's ends): a law of the rim's own parameter, its degree,
/// knots and control radii over the rim alone, 0 to 1, clamped. `None` where the round reads the
/// law in the rim's parameter: the law fitted to the length is refused, or ends no joint at the
/// rim's ends.
///
/// The fitted law joins its pieces at knots held `degree` times, the rim's ends among them, and
/// passes through its control radius at each: the one before the knot's first copy (the curve's
/// first at its clamped start).
///
/// # Errors
/// Those of the fit and of reading its curve.
fn along_the_rim(
    k: &Kernel,
    b: &Brep,
    rim: EdgeId,
    laid: &FilletLaw,
) -> Result<Option<LawOfRadii>> {
    let interval = b.edge(rim)?.interval;
    let Some(curve) = edge::curve(b, rim)? else {
        return Ok(None);
    };
    let Some(fitted) = laid.along_arc_length(k, curve, &interval, false, LAW_RUN_ON)? else {
        return Ok(None);
    };
    let FilletLawKind::BSpline { law_curve, .. } = &fitted.kind else {
        return Ok(None);
    };
    let degree = law_curve.degree()?;
    let (unique, mults) = law_curve.knots(None)?;
    let points = law_curve.control_polygon()?.0;
    // the first copy of the knots at the rim's two ends, each held at least `degree` times
    let (mut first, mut ends) = (0_usize, [None, None]);
    for (&u, &m) in unique.iter().zip(&mults) {
        for (end, slot) in [0.0, 1.0].into_iter().zip(ends.iter_mut()) {
            if (u - end).abs() <= EFF_ZERO && m >= degree {
                *slot = Some((first, m));
            }
        }
        first += m;
    }
    let [Some((from, held)), Some((to, _))] = ends else {
        return Ok(None);
    };
    let all: Vec<f64> = unique
        .iter()
        .zip(&mults)
        .flat_map(|(&u, &m)| std::iter::repeat_n(u, m))
        .collect();
    let mut knots = vec![0.0; degree + 1];
    knots.extend(all.get(from + held..to).into_iter().flatten().copied());
    knots.extend(std::iter::repeat_n(1.0, degree + 1));
    let radii: Vec<f64> = points
        .get(from.saturating_sub(1)..to)
        .into_iter()
        .flatten()
        .map(|p| p.x)
        .collect();
    // (a B-spline of `degree` has as many knots as control radii and `degree + 1` more)
    Ok(
        (knots.len() == radii.len() + degree + 1).then_some(LawOfRadii {
            degree,
            knots,
            radii,
        }),
    )
}

/// A closed edge's whole circle.
struct Circle {
    centre: Point3,
    radius: f64,
    /// The unit normal of its plane, along its axis.
    axis: Vec3,
}

impl Circle {
    /// The circle closed edge `e` runs once round, `None` for another edge.
    fn of(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<Self>> {
        if !edge::is_closed(b, e)? {
            return Ok(None);
        }
        let interval = b.edge(e)?.interval;
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(None);
        };
        let CurveKind::Ellipse(c) = curve.kind() else {
            return Ok(None);
        };
        let turn = curve.convert_t_from_nurbs_to_step(k, interval.max())?
            - curve.convert_t_from_nurbs_to_step(k, interval.min())?;
        let whole = (turn.abs() - 360.0).abs() <= k.tolerances.ang_tol_deg;
        Ok((c.is_circle() && whole).then(|| Self {
            centre: c.position().origin(),
            radius: c.x_radius(),
            axis: c.position().z_axis(),
        }))
    }

    /// How far `p` lies from the circle's axis: the length of the part of `p - centre` square to
    /// the axis. (Taken as the difference of two squares, `|d|^2 - along^2`, it loses the radius to
    /// rounding far along the axis: 1.29998 for a point 1e6 along a radius of 1.3.)
    fn off_axis(&self, p: Point3) -> f64 {
        let d = p - self.centre;
        (d - self.axis * d.dot(self.axis)).length()
    }

    /// The point and the direction of the edge `e`'s curve at the share `s` of its interval.
    fn at(&self, k: &Kernel, b: &Brep, e: EdgeId, s: f64) -> Result<(Point3, Vec3)> {
        let interval = b.edge(e)?.interval;
        let values = match edge::curve(b, e)? {
            Some(curve) => curve.evaluate(k, interval.evaluate(s), 1, false, false)?,
            None => Vec::new(),
        };
        let or_centre = |i: usize, other: Vec3| values.get(i).copied().unwrap_or(other);
        Ok((or_centre(0, self.centre), or_centre(1, Vec3::ZERO)))
    }
}

/// The faces with a seam that ends at the vertex `v` of `rim`, each with its surface and that
/// surface turned about its axis so that the seam runs through `to`. `None` where another edge
/// ends at `v` too, no seam does, or a seam's surface is not one of revolution.
fn seams_through(
    k: &Kernel,
    b: &mut Brep,
    rim: EdgeId,
    v: VertexId,
    to: Point3,
) -> Result<Option<Vec<(FaceId, Surface, Surface)>>> {
    let mut others = vertex::edges(b, v, None)?;
    others.retain(|&e| e != rim);
    let from = vertex::point(b, v)?;
    let mut turns = Vec::new();
    for f in edge::faces(b, rim, None)? {
        for e in face4::edges(b, f, None, false, None)? {
            if !others.contains(&e)
                || edge::faces(b, e, None)?.as_slice() != [f]
                || !edge::is_seam(k, b, e)?
            {
                continue;
            }
            others.retain(|&other| other != e);
            let Some(own) = b.face(f)?.surface.clone() else {
                return Ok(None);
            };
            let Some(axis) = axis_of(&own) else {
                return Ok(None);
            };
            let (Some(was), Some(now)) = (angle_about(&axis, from), angle_about(&axis, to)) else {
                return Ok(None);
            };
            let turned = turned_by(k, &own, &axis, now - was)?;
            turns.push((f, own, turned));
        }
    }
    Ok((others.is_empty() && !turns.is_empty()).then_some(turns))
}

/// The placement a surface of revolution turns about, `None` for another surface.
fn axis_of(s: &Surface) -> Option<Axis2Placement> {
    match s.kind() {
        SurfaceKind::Cone(c) => Some(*c.rev().position()),
        SurfaceKind::Torus(t) => Some(*t.base().position()),
        SurfaceKind::Sphere(s) => Some(*s.base().position()),
        SurfaceKind::SurfOfRevolution(r) => Some(*r.position()),
        _ => None,
    }
}

/// Whether `a` and `b` are one surface of revolution placed alike, to the bit: the same
/// placement, and so the same seam, and the same radii or, for a surface with no more to go by,
/// the same generating curve. Their domains are not compared.
fn one_placed(k: &Kernel, a: &Surface, b: &Surface) -> Result<bool> {
    if axis_of(a).is_none() || axis_of(a) != axis_of(b) {
        return Ok(false);
    }
    let same = |x: f64, y: f64| x.to_bits() == y.to_bits();
    Ok(match (a.kind(), b.kind()) {
        (SurfaceKind::Cone(a), SurfaceKind::Cone(b)) => {
            same(a.base_radius(), b.base_radius()) && same(a.semi_angle_deg(), b.semi_angle_deg())
        }
        (SurfaceKind::Torus(a), SurfaceKind::Torus(b)) => {
            same(a.major_radius(), b.major_radius()) && same(a.minor_radius(), b.minor_radius())
        }
        (SurfaceKind::Sphere(a), SurfaceKind::Sphere(b)) => same(a.radius(), b.radius()),
        (SurfaceKind::SurfOfRevolution(a), SurfaceKind::SurfOfRevolution(b)) => {
            match (a.gen_curve(), b.gen_curve()) {
                (Some(a), Some(b)) => a.approx_eq(k, b)?,
                _ => false,
            }
        }
        _ => false,
    })
}

/// The quarter of a closed edge at which its vertex lies farthest from the law's corners: those
/// inside the edge at the shares `corners` (ascending), and the one where it closes. `None` where
/// a corner lies within [`CLEAR`] of every quarter, or none lies inside the edge ([`turn_rim`]
/// takes such a law half a turn on, as the round reads it: see the module).
fn smooth_place(corners: &[f64]) -> Option<f64> {
    if corners.is_empty() {
        return None;
    }
    let clear = |at: f64| {
        corners
            .iter()
            .fold(at.min(1.0 - at), |c, e| c.min((at - e).abs()))
    };
    let farthest = |best: f64, at: f64| if clear(at) > clear(best) { at } else { best };
    let quarter = [0.5, 0.75].into_iter().fold(0.25, farthest);
    (clear(quarter) > CLEAR).then_some(quarter)
}

/// The least share of the edge between its vertex and a corner of the law: a hundredth, below
/// which the round's piece between the two would be a sliver.
const CLEAR: f64 = 0.01;

#[cfg(test)]
mod tests {
    use super::{smooth_place, Circle};
    use crate::math::{Point3, Vec3};

    /// A point on the cylinder through a circle of radius 1.3 about +Z, a million along the axis,
    /// lies the radius from the axis, to rounding: (0.5, 1.2) is 1.3 from it, the square of its
    /// distance being 0.25 + 1.44 = 1.69. The difference of the squares, 1e12 + 1.69 - 1e12, gave
    /// the distance as 1.29998.
    #[test]
    fn a_point_far_along_the_axis_lies_the_radius_from_it() {
        let circle = Circle {
            centre: Point3::new(0.0, 0.0, 0.0),
            radius: 1.3,
            axis: Vec3::new(0.0, 0.0, 1.0),
        };
        let off = circle.off_axis(Point3::new(0.5, 1.2, 1.0e6));
        assert!(
            (off - circle.radius).abs() <= 1e-12 * circle.radius,
            "{off}"
        );
    }

    /// The vertex goes to the quarter farthest from the corners, and nowhere where each has one
    /// or there is none.
    #[test]
    fn the_vertex_goes_where_the_law_is_smooth() {
        // the closure alone: the law runs along the rim's length, which a turn would change
        assert_eq!(smooth_place(&[]), None);
        assert_eq!(smooth_place(&[0.5]), Some(0.25));
        assert_eq!(smooth_place(&[0.25, 0.75]), Some(0.5));
        // thirds: a half is 1/6 from both, as far as any place is
        assert_eq!(smooth_place(&[1.0 / 3.0, 2.0 / 3.0]), Some(0.5));
        // a corner on every quarter, or a hair beside one
        assert_eq!(smooth_place(&[0.25, 0.5, 0.75]), None);
        assert_eq!(smooth_place(&[0.25, 0.501, 0.75]), None);
    }
}
