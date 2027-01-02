//! (not upstream) A path dropped square onto a face, whole or not at all ([`drop_path`]).
//!
//! The drop of a curve ([`Surface::drop_and_trim_curve`]) gives the pieces it traced over the
//! face's parameter box. It says nothing of a stretch that left the box, nor of one it lost, so
//! its pieces alone do not tell a curve that lies on the face from the part of one that does. Here
//! the feet of points along the curve are found one by one and held against the pieces.

use crate::blend::fillet_section::form::{
    hermite_knots_held, hermite_points_sided, without_double,
};
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::math::CPoint;
use crate::query::face::p1::point_on_face;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::{Brep, FaceId};

/// How far, in tolerances, a foot may be from the piece it belongs to: the piece is within one
/// tolerance of the curve's feet in the drop and one more in the lift, and the foot itself is
/// solved on its own.
const NEAR: f64 = 10.0;
/// The most stretches looked at along one curve, and along a whole path.
const MOST: [u32; 2] = [512, 4096];
/// How far, in tolerances, a piece may be off the surface between its ends: one in the drop and one
/// more in the lift. Further off, what is made of it is not taken for a curve on the face.
const OFF: f64 = 3.0;
/// How often a curve whose drop lost a stretch is halved and dropped again. The trace loses its way
/// where the feet all but stop and turn back (a near cusp); a half that holds no such place is
/// traced at once, so only the ones round it are halved on, down to a stretch that is its chord
/// ([`Onto::short`]).
const HALVINGS: u32 = 12;
/// How long, in tolerances, a stretch may be that is given as its chord: the drop makes no curve
/// of one that hardly moves.
const SHORT: f64 = 100.0;
/// How many times further than the curve its feet may move between two places before the ones
/// between are looked at too: beside a cylinder's axis they run round the wall while the curve
/// hardly moves.
const FAST: f64 = 4.0;
/// The cosine of the angle between the normals of two feet over which the ones between are looked at
/// too, however far the curve moves (20 degrees): a long line past a thin body has the whole way
/// round it, or a jump over its axis, between two places far apart.
const TURNED: f64 = 0.94;
/// How much longer than the way of their feet the pieces may be, over that way and [`NEAR`] tolerances.
/// The drop holds a curve to its feet's normals: right beside an axis those let it run on round the
/// wall and back.
const LONGER: f64 = 5e-4;
/// The same for a curve taken without another look, over [`FINER`] of those tolerances: one longer
/// than this is made a chord where it is short enough, or dropped finer where that comes out whole.
const HARDLY_LONGER: f64 = 5e-5;
/// How finely such a run is looked at, over the distance of its first two feet.
const PART: f64 = 1.0 / 16.0;
/// Where the feet are still apart when the curve has moved no more than this, in tolerances, they
/// jump: the curve goes through a place with more than one foot (an axis, a ball's middle).
const JUMP: f64 = 0.01;
/// The furthest the curve moves over a jump, however wide the tolerance: a line as little as a
/// millionth of a millimetre beside an axis has feet that run round the wall, all of them within a
/// few times that, and turn by no more than 6 degrees over this. The way round is not to be left
/// out as the line's that goes through the axis is.
const AT_ONCE: f64 = 1e-7;
/// How much finer than the tolerance a curve is dropped beside a jump. The drop holds the curve to
/// its feet's normals, and `d` from the axis one that is `e` off it turns its foot by `e / d`:
/// [`NEAR`] tolerances away a whole tolerance is a tenth of a radian round the wall.
const FINER: f64 = 1.0 / 64.0;
/// How often the stretch between the last two places at the ends of such a curve is halved for more.
const CLOSER: u32 = 10;
/// The parts each piece is looked at in between, to see that it keeps to the surface.
const LOOKS: u32 = 32;
/// The most feet looked at in one such run.
const MOST_IN_RUN: usize = 2048;
/// How far, in tolerances, a curve made through the feet ([`Onto::through_feet`]) may be from the one
/// between two of them.
const THROUGH: f64 = 0.1;
/// The cosine of the angle the feet's way may turn by between two that such a curve goes through (25
/// degrees).
const BENT: f64 = 0.9;
/// The most feet looked at for such a curve.
const MOST_THROUGH: usize = 16384;

/// What [`drop_path`] makes of a path.
#[derive(Debug)]
pub enum DroppedPath {
    /// The path's feet, as the curves made of them; none when no point looked at has its foot on
    /// the face and the drop gives no curve either. They run over the face's parameter box: a trim
    /// of the face can still cut them.
    Whole(Vec<Curve>),
    /// Some of the path's feet lie on the face and others do not.
    RunsOff,
    /// The feet lie on the face, but the drop gives no curve through some of them.
    Incomplete,
}

/// The `path`'s curves dropped onto face `face` of `b` square to its surface, each within
/// `tolerance`, and checked against the feet of points along each of them. A curve whose drop
/// lost a stretch is dropped again in halves, and one that is lost in those too, as right beside an
/// axis, is made through its feet.
///
/// # Errors
///
/// `InvalidInput` for a face without a surface; those of the drop and the lift
/// ([`Surface::drop_and_trim_curve`], [`Surface::lift_curve`]), the point solves and the
/// classification ([`point_on_face`]).
pub fn drop_path(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    path: &[Curve],
    tolerance: f64,
) -> Result<DroppedPath> {
    // a standalone copy (its owner not copied): a face-owned surface's solves would ask for the
    // face's trimmed cache
    let surface = match b.face(face)?.surface.as_ref() {
        Some(owned) => owned.copy(k)?,
        None => return Err(SolidError::invalid_input(OP, "face without surface")),
    };
    let curves = u32::try_from(path.len()).unwrap_or(u32::MAX).max(1);
    let most = (MOST[1] / curves).clamp(4, MOST[0]);
    let onto = Onto {
        face,
        surface,
        tolerance,
    };
    let mut all = Dropped::default();
    for c in path {
        let points = c
            .number_control_points()
            .map_or(MOST[0], |n| u32::try_from(n).unwrap_or(MOST[0]));
        let spans = points.saturating_mul(4).max(32).min(most);
        all.add(onto.drop_or_follow(k, b, c, spans)?);
        if all.on && all.off {
            return Ok(DroppedPath::RunsOff);
        }
    }
    Ok(if all.lost {
        DroppedPath::Incomplete
    } else {
        DroppedPath::Whole(all.pieces)
    })
}

/// The name errors carry.
const OP: &str = "drop_path";

/// The drop of a curve or a part of one.
#[derive(Default)]
struct Dropped {
    pieces: Vec<Curve>,
    /// Whether a foot was found on the face, and whether one was found off it (or none at all).
    on: bool,
    off: bool,
    /// Whether a foot on the face lies on no piece, or two pieces do not meet.
    lost: bool,
}

impl Dropped {
    fn add(&mut self, other: Self) {
        self.pieces.extend(other.pieces);
        self.on |= other.on;
        self.off |= other.off;
        self.lost |= other.lost;
    }
}

/// A foot on the face: its place on the curve, the curve's point there, the foot and the pieces it
/// lies on.
#[derive(Clone)]
struct Foot {
    t: f64,
    from: Point3,
    at: Point3,
    /// The surface's unit normal there, where it has one.
    normal: Option<Vec3>,
    of: Vec<usize>,
}

/// How closely a curve, or a part of one, is looked at.
#[derive(Clone, Copy)]
struct Look {
    /// The even steps it is held against its feet in.
    spans: u32,
    /// How often the curve was halved for this part.
    halved: u32,
    /// Whether it is one of [`Onto::between_jumps`] or a part of one: dropped finer ([`FINER`]) and
    /// held against more feet at its ends ([`places`]).
    beside: bool,
}

impl Look {
    fn over(spans: u32) -> Self {
        Self {
            spans,
            halved: 0,
            beside: false,
        }
    }

    /// The look at a half: half the steps, rounded up, and no fewer than 8.
    fn halved(self) -> Self {
        Self {
            spans: ((self.spans >> 1) + (self.spans & 1)).max(8),
            halved: self.halved + 1,
            ..self
        }
    }
}

/// The face dropped onto.
struct Onto {
    face: FaceId,
    /// Its surface, on its own.
    surface: Surface,
    tolerance: f64,
}

impl Onto {
    /// How far the curve moves over a jump of the feet, at most.
    fn at_once(&self) -> f64 {
        (JUMP * self.tolerance).min(AT_ONCE)
    }

    /// All of `c`, dropped and held against its feet in `spans` steps ([`Self::drop`]); where the drop
    /// fails or loses a stretch, the curve made through the feet themselves, held against them alike.
    /// Beside an axis the feet run round the wall thousands of times faster than the curve moves, and
    /// the drop, which goes by steps along the curve, does not follow them however finely it is cut.
    fn drop_or_follow(&self, k: &Kernel, b: &mut Brep, c: &Curve, spans: u32) -> Result<Dropped> {
        let over = c.natural_interval();
        let dropped = self.drop(k, b, c, over, Look::over(spans));
        match &dropped {
            Err(e) if e.is_cancelled() => return dropped,
            Ok(made) if !made.lost || made.off => return dropped,
            _ => {}
        }
        match self.follow(k, b, c, &over, spans) {
            Err(e) if e.is_cancelled() => Err(e),
            Ok(Some(made)) => Ok(made),
            _ => dropped,
        }
    }

    /// `c` over `interval` as the curve through its feet ([`Self::through_feet`]), where that holds
    /// every foot, lies on the surface and is no longer than their way; `None` where it does not.
    fn follow(
        &self,
        k: &Kernel,
        b: &mut Brep,
        c: &Curve,
        interval: &Extent1d,
        spans: u32,
    ) -> Result<Option<Dropped>> {
        let Some(made) = self.through_feet(k, b, c, interval, spans)? else {
            return Ok(None);
        };
        let (out, feet) = self.against_feet(k, b, c, interval, vec![made], &places(spans, true))?;
        let whole = out.on
            && !out.off
            && !out.lost
            && self.no_longer_than_feet(k, b, c, &feet, &out.pieces, (LONGER, 1.0))?;
        Ok(whole.then_some(out))
    }

    /// The curve through the feet of `c` over `interval`: cubics from foot to foot, each with the
    /// direction of the feet's way at its ends, and the feet so close that the one halfway between
    /// two lies within [`THROUGH`] tolerances of their cubic. `None` where a foot is off the face, or
    /// they jump, stand still or turn back.
    fn through_feet(
        &self,
        k: &Kernel,
        b: &mut Brep,
        c: &Curve,
        interval: &Extent1d,
        spans: u32,
    ) -> Result<Option<Curve>> {
        let mut runs = Vec::new();
        let mut last: Option<(Foot, Vec3)> = None;
        for i in 0..=spans {
            let t = interval.evaluate(f64::from(i) / f64::from(spans));
            let Some(next) = self.foot_and_way(k, b, c, t)? else {
                return Ok(None);
            };
            if let Some(before) = last.replace(next.clone()) {
                runs.push((before, next));
            }
        }
        runs.reverse();
        let Some((first, way)) = runs.last().map(|(first, _)| first.clone()) else {
            return Ok(None);
        };
        let (mut at, mut points, mut ways) = (vec![0.0], vec![first.at], vec![way]);
        let mut along = 0.0;
        for _ in 0..MOST_THROUGH {
            let Some((one, other)) = runs.pop() else {
                return through(&at, &points, &ways);
            };
            let straight = (other.0.at - one.0.at).length();
            if straight > self.tolerance && (other.0.from - one.0.from).length() <= self.at_once() {
                return Ok(None);
            }
            let t = 0.5 * (one.0.t + other.0.t);
            let Some(middle) = self.foot_and_way(k, b, c, t)? else {
                return Ok(None);
            };
            let (near, far) = (
                (middle.0.at - one.0.at).length(),
                (other.0.at - middle.0.at).length(),
            );
            let both = near + far;
            // (feet that hardly move: the next ones are joined to the last one kept)
            let still = both <= JUMP * self.tolerance;
            let length = both + (both - straight) / 3.0;
            let close = near.min(far) > 0.1 * both
                && one.1.dot(other.1) > BENT
                && off_cubic(&one, &other, length, middle.0.at, near / both)
                    <= THROUGH * self.tolerance;
            if !(still || close) {
                runs.push((middle.clone(), other));
                runs.push((one, middle));
                continue;
            }
            along += length;
            if close && !still {
                at.push(along);
                points.push(other.0.at);
                ways.push(other.1);
            }
        }
        Ok(None)
    }

    /// The foot of `c` at `t` ([`Self::foot`]) and the unit direction its feet run in there. With
    /// `h` the height over the surface `S`, along its normal `n`, and `c'` the curve's derivative,
    /// the foot `S(u, v)` stays square under the curve where
    /// `(S_i . S_j - h n . S_ij) (u', v') = c' . S_i`. `None` where the foot is off the face, the
    /// surface has no normal, or the feet stand still or run any way at all.
    fn foot_and_way(
        &self,
        k: &Kernel,
        b: &mut Brep,
        c: &Curve,
        t: f64,
    ) -> Result<Option<(Foot, Vec3)>> {
        let Some(foot) = self.foot(k, b, c, t, &[])? else {
            return Ok(None);
        };
        let Some(normal) = foot.normal else {
            return Ok(None);
        };
        let domain = b.face(self.face)?.uv_domain;
        let options = DropPointOptions::default();
        let uv = self
            .surface
            .drop_point::<NoObject>(k, foot.from, &domain, &options)?
            .result_uv;
        let [_, du, dv, duv, duu, dvv] =
            self.surface.evaluate_2nd_derivatives(k, uv, false, false)?;
        let mut over = [Vec3::ZERO; 2];
        c.evaluate_into(k, t, false, false, &mut over)?;
        let moves = over[1];
        let away = normal * (foot.from - foot.at).dot(normal);
        let (e, f, g) = (
            du.dot(du) - away.dot(duu),
            du.dot(dv) - away.dot(duv),
            dv.dot(dv) - away.dot(dvv),
        );
        let (x, y) = (moves.dot(du), moves.dot(dv));
        // (the way alone: the determinant only says which of the two it runs)
        let turned = e * g - f * f;
        let way = du * (x * g - y * f) + dv * (y * e - x * f);
        let way = if turned < 0.0 { way * -1.0 } else { way };
        Ok(way.unitize().ok().map(|way| (foot, way)))
    }

    /// `c` over `interval`, dropped and held against its feet as `look` says.
    fn drop(
        &self,
        k: &Kernel,
        b: &mut Brep,
        c: &Curve,
        interval: Extent1d,
        look: Look,
    ) -> Result<Dropped> {
        let Look {
            spans,
            halved,
            beside,
        } = look;
        let fit = self.tolerance * if beside { FINER } else { 1.0 };
        let pieces = match self.pieces(k, b, c, &interval, fit) {
            Ok(pieces) => pieces,
            Err(e) if e.is_cancelled() || halved > 0 => return Err(e),
            // (the drop can fail over a jump of the feet, and not on either side of it)
            Err(e) => {
                return match self.between_jumps(k, b, c, &interval, spans)? {
                    Some(parts) => self.parts(
                        k,
                        b,
                        c,
                        parts,
                        Look {
                            beside: true,
                            ..look
                        },
                    ),
                    None => Err(e),
                }
            }
        };
        let (mut out, feet) =
            self.against_feet(k, b, c, &interval, pieces, &places(spans, beside))?;
        if out.on && out.off {
            return Ok(out);
        }
        let mut long = false;
        if !out.lost {
            out.pieces = self.each_once(k, &feet, out.pieces)?;
            if out.on && !out.off {
                let [hardly, most] = [
                    (if beside { LONGER } else { HARDLY_LONGER }, FINER),
                    (LONGER, 1.0),
                ];
                long = !self.no_longer_than_feet(k, b, c, &feet, &out.pieces, hardly)?;
                out.lost = long && !self.no_longer_than_feet(k, b, c, &feet, &out.pieces, most)?;
            }
        }
        // (off as well: the last foot looked at)
        if !(out.lost || long) || out.off {
            return Ok(out);
        }
        if let Some(chord) = self.short(k, b, c, &interval, spans)? {
            return Ok(Dropped {
                pieces: chord,
                on: true,
                ..Dropped::default()
            });
        }
        // (right beside an axis a drop within the tolerance can turn back on the wall)
        if long && !beside {
            let finer = Look {
                beside: true,
                ..look
            };
            return match self.drop(k, b, c, interval, finer) {
                Err(e) if out.lost || e.is_cancelled() => Err(e),
                Ok(made) if out.lost || (made.on && !made.off && !made.lost) => Ok(made),
                // (no finer one, and this one is no longer than it may be)
                _ => Ok(out),
            };
        }
        if !out.lost {
            return Ok(out);
        }
        if halved >= HALVINGS {
            return Ok(out);
        }
        // (once, over all of the curve: its halves have no jump that it has not)
        if halved == 0 {
            if let Some(parts) = self.between_jumps(k, b, c, &interval, spans)? {
                return self.parts(
                    k,
                    b,
                    c,
                    parts,
                    Look {
                        beside: true,
                        ..look
                    },
                );
            }
        }
        let middle = interval.mid();
        let parts = vec![
            Extent1d::from_min_max(interval.min(), middle),
            Extent1d::from_min_max(middle, interval.max()),
        ];
        self.parts(k, b, c, parts, look)
    }

    /// `pieces` held against the feet of `c` at the `places` of `interval`, and those feet: whether each
    /// lies on a piece, the pieces run on from one to the next, and all of them lie on the surface.
    fn against_feet(
        &self,
        k: &Kernel,
        b: &mut Brep,
        c: &Curve,
        interval: &Extent1d,
        pieces: Vec<Curve>,
        places: &[f64],
    ) -> Result<(Dropped, Vec<Foot>)> {
        let mut out = Dropped {
            pieces,
            ..Dropped::default()
        };
        let mut feet: Vec<Foot> = Vec::new();
        for &at in places {
            let t = interval.evaluate(at);
            let Some(foot) = self.foot(k, b, c, t, &out.pieces)? else {
                out.off = true;
                feet.clear();
                continue;
            };
            out.on = true;
            out.lost |= foot.of.is_empty();
            if let Some(before) = feet.last().filter(|_| !out.lost) {
                match self.joined(k, b, c, before.clone(), &foot, &out.pieces)? {
                    Joined::Yes => {}
                    Joined::Off => out.off = true,
                    Joined::Lost => out.lost = true,
                }
            }
            if out.on && out.off {
                return Ok((out, feet));
            }
            feet.push(foot);
        }
        out.lost |= out.on && !self.all_on_surface(k, b, &out.pieces)?;
        Ok((out, feet))
    }

    /// [`Self::drop`] over each of `parts` of an interval that `look` was for.
    fn parts(
        &self,
        k: &Kernel,
        b: &mut Brep,
        c: &Curve,
        parts: Vec<Extent1d>,
        look: Look,
    ) -> Result<Dropped> {
        let mut halves = Dropped::default();
        for part in parts {
            let made = self.drop(k, b, c, part, look.halved())?;
            // (the feet stand still on one side of a jump: a point there, that no curve gives)
            halves.lost |=
                look.beside && look.halved == 0 && made.on && !self.any_moves(k, &made.pieces)?;
            halves.add(made);
            if halves.lost {
                break;
            }
        }
        Ok(halves)
    }

    /// `c` over `interval` as the chord of its feet, where the feet of `spans + 1` places all lie
    /// within the tolerance of a chord no longer than [`SHORT`]; no curve at all where that chord
    /// is a point. `None` where they do not.
    fn short(
        &self,
        k: &Kernel,
        b: &mut Brep,
        c: &Curve,
        interval: &Extent1d,
        spans: u32,
    ) -> Result<Option<Vec<Curve>>> {
        let mut feet = Vec::new();
        for i in 0..=spans {
            let t = interval.evaluate(f64::from(i) / f64::from(spans));
            let Some(foot) = self.foot(k, b, c, t, &[])? else {
                return Ok(None);
            };
            feet.push(foot.at);
        }
        let (Some(&start), Some(&end)) = (feet.first(), feet.last()) else {
            return Ok(None);
        };
        let along = end - start;
        let square = along.dot(along);
        if square.sqrt() > SHORT * self.tolerance {
            return Ok(None);
        }
        // (a chord far below the tolerance is a point)
        let point = square.sqrt() <= 1e-3 * self.tolerance;
        for at in feet {
            let from = at - start;
            let s = if point {
                0.0
            } else {
                (from.dot(along) / square).clamp(0.0, 1.0)
            };
            if (from - along * s).length() > self.tolerance {
                return Ok(None);
            }
        }
        Ok(Some(if point {
            Vec::new()
        } else {
            vec![Curve::from(Line::create_line_segment(3, start, end, None)?)]
        }))
    }

    /// The kernel's drop of `c` over `interval` within `fit`, lifted back to 3D.
    fn pieces(
        &self,
        k: &Kernel,
        b: &Brep,
        c: &Curve,
        interval: &Extent1d,
        fit: f64,
    ) -> Result<Vec<Curve>> {
        let domain = b.face(self.face)?.uv_domain;
        let dropped = self
            .surface
            .drop_and_trim_curve::<NoObject>(k, &domain, c, interval, fit, true, false, None)?;
        dropped
            .uv_curves
            .iter()
            .map(|uv| {
                self.surface
                    .lift_curve(k, &domain, uv, &uv.natural_interval(), fit, false)
                    .map(|l| l.curve)
            })
            .collect()
    }

    /// The foot of `c` at `t`, where it lies on the face: the point of the surface nearest the
    /// curve's, square under it (the nearest point of the parameter box to one past its side is on
    /// the side, not under it) and within the face's trims.
    fn foot(
        &self,
        k: &Kernel,
        b: &mut Brep,
        c: &Curve,
        t: f64,
        pieces: &[Curve],
    ) -> Result<Option<Foot>> {
        let from = c.evaluate_point(k, t)?;
        let domain = b.face(self.face)?.uv_domain;
        let options = DropPointOptions::default();
        let dropped = self
            .surface
            .drop_point::<NoObject>(k, from, &domain, &options)?;
        if !dropped.success {
            return Ok(None);
        }
        let near = NEAR * self.tolerance;
        let at = self.surface.evaluate_point(k, dropped.result_uv)?;
        let away = from - at;
        // (a point with no normal, an apex, is under every point round it)
        let normal =
            match self
                .surface
                .evaluate_normal_at_singularity(k, dropped.result_uv, self.tolerance)
            {
                Ok(normal) if (away - normal * away.dot(normal)).length() > near => {
                    return Ok(None)
                }
                Ok(normal) => Some(normal),
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => None,
            };
        if point_on_face(k, b, self.face, at, near)?.is_none() {
            return Ok(None);
        }
        let mut of = Vec::new();
        for (i, piece) in pieces.iter().enumerate() {
            let on = piece.drop_point(
                k,
                &piece.natural_interval(),
                at,
                None,
                self.tolerance,
                None,
                SolverOperation::Minimize,
            )?;
            if on.success && on.distance <= near {
                of.push(i);
            }
        }
        Ok(Some(Foot {
            t,
            from,
            at,
            normal,
            of,
        }))
    }

    /// Whether one of `pieces` is more than a point.
    fn any_moves(&self, k: &Kernel, pieces: &[Curve]) -> Result<bool> {
        for piece in pieces {
            let over = piece.natural_interval();
            let start = piece.evaluate_point(k, over.min())?;
            for t in [over.mid(), over.max()] {
                if (piece.evaluate_point(k, t)? - start).length() > self.tolerance {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// `pieces` without the ones that run along another the same way: a stretch within the tolerance
    /// of a closed surface's seam is given from either side of it. Of two that run along each other
    /// the one nearer the `feet` is kept, which its neighbours meet.
    fn each_once(&self, k: &Kernel, feet: &[Foot], mut pieces: Vec<Curve>) -> Result<Vec<Curve>> {
        let mut i = 0;
        while let Some(piece) = pieces.get(i) {
            let mut again = false;
            for (j, other) in pieces.iter().enumerate() {
                if i == j || !self.runs_along(k, piece, other)? {
                    continue;
                }
                again = !self.runs_along(k, other, piece)?
                    || self.away_from_feet(k, feet, piece)?
                        >= self.away_from_feet(k, feet, other)?;
                if again {
                    break;
                }
            }
            if again {
                pieces = pieces
                    .into_iter()
                    .enumerate()
                    .filter_map(|(j, piece)| (j != i).then_some(piece))
                    .collect();
            } else {
                i += 1;
            }
        }
        Ok(pieces)
    }

    /// Whether all of `piece` runs along `other`, the same way: places along it lie within [`NEAR`]
    /// tolerances of ones on `other` that are as far apart. (One that goes on from the end of `other`
    /// has that end for all its nearest places; the way back over a cusp runs the other way.)
    fn runs_along(&self, k: &Kernel, piece: &Curve, other: &Curve) -> Result<bool> {
        let (over, along) = (piece.natural_interval(), other.natural_interval());
        let mut last: Option<(Point3, Point3, f64)> = None;
        for i in 0..=4_u32 {
            let at = piece.evaluate_point(k, over.evaluate(0.25 * f64::from(i)))?;
            let on = other.drop_point(
                k,
                &along,
                at,
                None,
                self.tolerance,
                None,
                SolverOperation::Minimize,
            )?;
            if !on.success || on.distance > NEAR * self.tolerance {
                return Ok(false);
            }
            let foot = other.evaluate_point(k, on.parameter)?;
            if let Some((before, foot_before, t)) = last {
                if on.parameter <= t || (foot - foot_before).length() < 0.5 * (at - before).length()
                {
                    return Ok(false);
                }
            }
            last = Some((at, foot, on.parameter));
        }
        Ok(true)
    }

    /// How far the `feet` that lie on `piece` are from it, the furthest of them.
    fn away_from_feet(&self, k: &Kernel, feet: &[Foot], piece: &Curve) -> Result<f64> {
        let mut far: f64 = 0.0;
        for foot in feet {
            let on = piece.drop_point(
                k,
                &piece.natural_interval(),
                foot.at,
                None,
                self.tolerance,
                None,
                SolverOperation::Minimize,
            )?;
            if on.success && on.distance <= NEAR * self.tolerance {
                far = far.max(on.distance);
            }
        }
        Ok(far)
    }

    /// Whether every one of `pieces` lies on the surface. One fitted across a jump of the feet runs
    /// straight through the body.
    fn all_on_surface(&self, k: &Kernel, b: &Brep, pieces: &[Curve]) -> Result<bool> {
        let domain = b.face(self.face)?.uv_domain;
        let options = DropPointOptions::default();
        for piece in pieces {
            let over = piece.natural_interval();
            // (closer at the ends: beside a jump the feet run on fastest there)
            for part in places(LOOKS, true) {
                let at = piece.evaluate_point(k, over.evaluate(part))?;
                let foot = self
                    .surface
                    .drop_point::<NoObject>(k, at, &domain, &options)?;
                if !foot.success {
                    continue;
                }
                let on = self.surface.evaluate_point(k, foot.result_uv)?;
                if (at - on).length() > OFF * self.tolerance {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// The place [`NEAR`] tolerances along `c` from its place `t`, on the way to `end`, or `end`
    /// where that is nearer. `step` is a small step in the parameter.
    fn clear_of(&self, k: &Kernel, c: &Curve, t: f64, step: f64, end: f64) -> Result<f64> {
        let far = NEAR * self.tolerance;
        let from = c.evaluate_point(k, t)?;
        let mut step = if end < t { -step.abs() } else { step.abs() };
        while step.abs() < (end - t).abs() {
            let moved = (c.evaluate_point(k, t + step)? - from).length();
            if moved >= far {
                // (as good as straight over so short a way)
                return Ok(t + step * (far / moved));
            }
            step *= 2.0;
            if step == 0.0 {
                break;
            }
        }
        Ok(end)
    }

    /// The parts of `interval` between the places where the feet of `c` jump, each up to
    /// [`NEAR`] tolerances from the place; `None` where they jump nowhere. Nearer to it the feet
    /// on either side are as near to the curve as each other within the tolerance, and the drop
    /// takes the one or the other. A part no longer than that (a foot found right at the place,
    /// which can be any of its feet) is left out.
    fn between_jumps(
        &self,
        k: &Kernel,
        b: &mut Brep,
        c: &Curve,
        interval: &Extent1d,
        spans: u32,
    ) -> Result<Option<Vec<Extent1d>>> {
        let mut parts = Vec::new();
        let (mut start, mut jumped) = (interval.min(), false);
        let mut last: Option<Foot> = None;
        for i in 0..=spans {
            let t = interval.evaluate(f64::from(i) / f64::from(spans));
            let foot = self.foot(k, b, c, t, &[])?;
            if let (Some(before), Some(after)) = (last, &foot) {
                if let Some((from, to)) = self.jump(k, b, c, before, after.clone())? {
                    let step = to - from;
                    let until = self.clear_of(k, c, from, step, start)?;
                    parts.push((start, until));
                    let past = self.clear_of(k, c, to, step, interval.max())?;
                    (start, jumped) = (past, true);
                }
            }
            last = foot;
        }
        if !jumped {
            return Ok(None);
        }
        parts.push((start, interval.max()));
        let mut long = Vec::new();
        for (from, to) in parts {
            let part = Extent1d::from_min_max(from, to);
            let (a, m, z) = (
                c.evaluate_point(k, from)?,
                c.evaluate_point(k, part.mid())?,
                c.evaluate_point(k, to)?,
            );
            if (m - a).length().max((z - a).length()) > NEAR * self.tolerance {
                long.push(part);
            }
        }
        Ok(Some(long))
    }

    /// The places beside each other between which the feet of `c` jump, between two of them; `None`
    /// where they run on.
    fn jump(
        &self,
        k: &Kernel,
        brep: &mut Brep,
        c: &Curve,
        mut a: Foot,
        mut b: Foot,
    ) -> Result<Option<(f64, f64)>> {
        let whole = (b.at - a.at).length();
        while Self::fast(&a, &b) && (b.at - a.at).length() > 0.5 * whole {
            if (b.from - a.from).length() <= self.at_once() {
                return Ok(Some((a.t, b.t)));
            }
            let t = 0.5 * (a.t + b.t);
            if t <= a.t || t >= b.t {
                return Ok(None);
            }
            let Some(middle) = self.foot(k, brep, c, t, &[])? else {
                return Ok(None);
            };
            if (middle.at - a.at).length() >= (b.at - middle.at).length() {
                b = middle;
            } else {
                a = middle;
            }
        }
        Ok(None)
    }

    /// Whether the feet move much further from `a` to `b` than the curve does, or the surface turns
    /// between them.
    fn fast(a: &Foot, b: &Foot) -> bool {
        (b.at - a.at).length() > FAST * (b.from - a.from).length()
            || a.normal
                .zip(b.normal)
                .is_some_and(|(a, b)| a.dot(b) < TURNED)
    }

    /// The way of the feet from `a` to `b`, a jump of them left out; `None` where it is not found.
    fn way(
        &self,
        k: &Kernel,
        brep: &mut Brep,
        c: &Curve,
        a: &Foot,
        b: &Foot,
    ) -> Result<Option<f64>> {
        let mut way = 0.0;
        let mut runs = vec![(a.clone(), b.clone())];
        for _ in 0..MOST_IN_RUN {
            let Some((a, b)) = runs.pop() else {
                return Ok(Some(way));
            };
            let straight = (b.at - a.at).length();
            if straight > self.tolerance && (b.from - a.from).length() <= self.at_once() {
                continue;
            }
            let Some(middle) = self.foot(k, brep, c, 0.5 * (a.t + b.t), &[])? else {
                return Ok(None);
            };
            let (one, other) = ((middle.at - a.at).length(), (b.at - middle.at).length());
            let both = one + other;
            // (a jump lies in one of the halves, however near the two are to the straight way)
            let even = one.min(other) > 0.25 * both;
            if both <= JUMP * self.tolerance || (even && both - straight <= 0.2 * LONGER * both) {
                // (the rest falls to a quarter with each halving)
                way += both + (both - straight) / 3.0;
                continue;
            }
            runs.push((a, middle.clone()));
            runs.push((middle, b));
        }
        Ok(None)
    }

    /// Whether the `pieces`, each given once, are together no longer than the way of all the `feet`,
    /// a share of that way ([`LONGER`]) and of [`NEAR`] tolerances aside. One that runs on round the
    /// wall and back lies on the surface and holds every foot all the same. (Taken one by one, two
    /// that meet between two feet far apart, at a seam, would each be allowed the whole way between
    /// those.)
    fn no_longer_than_feet(
        &self,
        k: &Kernel,
        b: &mut Brep,
        c: &Curve,
        feet: &[Foot],
        pieces: &[Curve],
        (longer, slack): (f64, f64),
    ) -> Result<bool> {
        let mut length = 0.0;
        for piece in pieces {
            length += piece.length(k, &piece.natural_interval(), self.tolerance)?;
        }
        let within = |way: f64| length <= way * (1.0 + longer) + slack * NEAR * self.tolerance;
        // First by the straight way between two feet, which is no longer.
        for closely in [false, true] {
            let mut way = 0.0;
            for (one, other) in feet.iter().zip(feet.iter().skip(1)) {
                way += if closely || Self::fast(one, other) {
                    match self.way(k, b, c, one, other)? {
                        Some(way) => way,
                        None => return Ok(false),
                    }
                } else {
                    (other.at - one.at).length()
                };
            }
            if within(way) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether the feet between `a` and `b`, where they move fast, all lie on pieces. A piece
    /// that holds both `a` and `b` can still leave the face between them.
    fn followed(
        &self,
        k: &Kernel,
        brep: &mut Brep,
        c: &Curve,
        a: &Foot,
        b: &Foot,
        pieces: &[Curve],
    ) -> Result<Joined> {
        let fine = (PART * (b.at - a.at).length()).max(NEAR * self.tolerance);
        let mut runs = vec![(a.clone(), b.clone())];
        for _ in 0..MOST_IN_RUN {
            let Some((a, b)) = runs.pop() else {
                return Ok(Joined::Yes);
            };
            if !Self::fast(&a, &b) || (b.at - a.at).length() <= fine {
                continue;
            }
            // the feet jump here: a piece on both sides runs through the body between them
            if (b.from - a.from).length() <= self.at_once() {
                if a.of.iter().any(|i| b.of.contains(i)) {
                    return Ok(Joined::Lost);
                }
                continue;
            }
            let Some(middle) = self.foot(k, brep, c, 0.5 * (a.t + b.t), pieces)? else {
                return Ok(Joined::Off);
            };
            if middle.of.is_empty() {
                return Ok(Joined::Lost);
            }
            runs.push((a, middle.clone()));
            runs.push((middle, b));
        }
        Ok(Joined::Lost)
    }

    /// Whether the pieces run on from `a` to `b`, feet beside each other along `c`. Two feet on
    /// one piece are joined by it, unless the feet between them are elsewhere
    /// ([`Self::followed`]). Between two on different pieces the place where the one goes
    /// over into the other is searched by halving: a stretch missing there is found, and pieces
    /// that end apart where the feet themselves jump (the curve goes through a ball's middle) are
    /// all there is.
    fn joined(
        &self,
        k: &Kernel,
        brep: &mut Brep,
        c: &Curve,
        mut a: Foot,
        b: &Foot,
        pieces: &[Curve],
    ) -> Result<Joined> {
        match self.followed(k, brep, c, &a, b, pieces)? {
            Joined::Yes => {}
            other => return Ok(other),
        }
        let first = a.of.clone();
        let (mut to, mut over) = (b.t, b.of.clone());
        for _ in 0..40 {
            if a.of.iter().any(|i| over.contains(i)) {
                return Ok(Joined::Yes);
            }
            let Some(middle) = self.foot(k, brep, c, 0.5 * (a.t + to), pieces)? else {
                return Ok(Joined::Off);
            };
            if middle.of.is_empty() {
                return Ok(Joined::Lost);
            }
            if middle.of.iter().any(|i| first.contains(i)) {
                a = middle;
            } else {
                (to, over) = (middle.t, middle.of);
            }
        }
        // a jump of the feet, or two pieces that meet
        Ok(Joined::Yes)
    }
}

/// How far `p` is from the cubic between two feet that is `length` long with their ways at its ends:
/// from its point nearest `p`, looked for from the part `s` of it on.
fn off_cubic(one: &(Foot, Vec3), other: &(Foot, Vec3), length: f64, p: Point3, s: f64) -> f64 {
    let (a, d) = (one.0.at, other.0.at);
    let (b, c) = (a + one.1 * (length / 3.0), d - other.1 * (length / 3.0));
    let on = |s: f64| {
        let r = 1.0 - s;
        let at = (a - p) * (r * r * r)
            + (b - p) * (3.0 * r * r * s)
            + (c - p) * (3.0 * r * s * s)
            + (d - p) * (s * s * s);
        let along = (b - a) * (3.0 * r * r) + (c - b) * (6.0 * r * s) + (d - c) * (3.0 * s * s);
        (at, along)
    };
    let mut s = s;
    for _ in 0..3 {
        let (at, along) = on(s);
        let step = at.dot(along) / along.dot(along);
        if !step.is_finite() {
            break;
        }
        s = (s - step).clamp(0.0, 1.0);
    }
    on(s).0.length()
}

/// The cubics from point to point, `ways` their unit directions there and `at` how far along each
/// point is, as one curve; `None` for fewer than two points.
fn through(at: &[f64], points: &[Point3], ways: &[Vec3]) -> Result<Option<Curve>> {
    if points.len() < 2 {
        return Ok(None);
    }
    let smooth = vec![true; points.len()];
    let rows = hermite_points_sided(at, points, ways, ways);
    let rows: Vec<CPoint> = without_double(&rows, 1, &smooth)
        .into_iter()
        .map(CPoint::from_point)
        .collect();
    let (knots, held) = hermite_knots_held(at, &smooth);
    let knots: Vec<f64> = knots
        .iter()
        .zip(held)
        .flat_map(|(&knot, held)| std::iter::repeat_n(knot, held))
        .collect();
    let (n, m) = (rows.len().saturating_sub(1), knots.len().saturating_sub(1));
    let made = BSplineCurve::from_data(3, n, m, 3, &rows, &knots)?;
    Ok(Some(Curve::from(made)))
}

/// The places a curve is looked at, as fractions of its interval: `spans + 1` evenly, and `beside` a
/// jump ever closer ones at both ends.
fn places(spans: u32, beside: bool) -> Vec<f64> {
    let step = 1.0 / f64::from(spans);
    let mut out = vec![0.0];
    let closer = || (1..=CLOSER).map(|i| step / f64::from(1_u32 << i));
    if beside {
        out.extend(closer().rev());
    }
    out.extend((1..spans).map(|i| f64::from(i) * step));
    if beside {
        out.extend(closer().map(|d| 1.0 - d));
    }
    out.push(1.0);
    out
}

/// What lies between two feet ([`Onto::joined`]).
enum Joined {
    Yes,
    /// A foot off the face.
    Off,
    /// A foot on no piece.
    Lost,
}
