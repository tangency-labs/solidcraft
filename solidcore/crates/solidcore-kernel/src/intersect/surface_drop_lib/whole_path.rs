//! (not upstream) A path dropped square onto a face, whole or not at all ([`drop_path`]).
//!
//! The drop of a curve ([`Surface::drop_and_trim_curve`]) gives the pieces it traced over the
//! face's parameter box. It says nothing of a stretch that left the box, nor of one it lost, so
//! its pieces alone do not tell a curve that lies on the face from the part of one that does. Here
//! the feet of points along the curve are found one by one and held against the pieces.

use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector3d::Point3;
use crate::kernel::Kernel;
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
/// How often a curve whose drop lost a stretch is halved and dropped again. The trace loses its way
/// where the feet all but stop and turn back (a near cusp); a half that holds no such place is
/// traced at once, so only the ones round it are halved on, down to a stretch that is its chord
/// ([`Onto::short`]).
const HALVINGS: u32 = 12;
/// How long, in tolerances, a stretch may be that is given as its chord: the drop makes no curve
/// of one that hardly moves.
const SHORT: f64 = 100.0;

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
/// lost a stretch is dropped again in halves.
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
        all.add(onto.drop(k, b, c, c.natural_interval(), spans, 0)?);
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

/// A foot on the face: its place on the curve, the point and the pieces it lies on.
struct Foot {
    t: f64,
    at: Point3,
    of: Vec<usize>,
}

/// The face dropped onto.
struct Onto {
    face: FaceId,
    /// Its surface, on its own.
    surface: Surface,
    tolerance: f64,
}

impl Onto {
    /// `c` over `interval`, dropped and held against its feet at `spans + 1` places.
    fn drop(
        &self,
        k: &Kernel,
        b: &mut Brep,
        c: &Curve,
        interval: Extent1d,
        spans: u32,
        halved: u32,
    ) -> Result<Dropped> {
        let mut out = Dropped {
            pieces: self.pieces(k, b, c, &interval)?,
            ..Dropped::default()
        };
        let mut last: Option<Foot> = None;
        for i in 0..=spans {
            let t = interval.evaluate(f64::from(i) / f64::from(spans));
            let Some(foot) = self.foot(k, b, c, t, &out.pieces)? else {
                out.off = true;
                last = None;
                continue;
            };
            out.on = true;
            out.lost |= foot.of.is_empty();
            if let Some(before) = last.filter(|_| !out.lost) {
                match self.joined(k, b, c, before, &foot, &out.pieces)? {
                    Joined::Yes => {}
                    Joined::Off => out.off = true,
                    Joined::Lost => out.lost = true,
                }
            }
            if out.on && out.off {
                return Ok(out);
            }
            last = Some(foot);
        }
        // (off as well: the last foot looked at)
        if !out.lost || out.off {
            return Ok(out);
        }
        if let Some(chord) = self.short(k, b, c, &interval, spans)? {
            return Ok(Dropped {
                pieces: chord,
                on: true,
                ..Dropped::default()
            });
        }
        if halved >= HALVINGS {
            return Ok(out);
        }
        let middle = interval.mid();
        let mut halves = Dropped::default();
        for half in [
            Extent1d::from_min_max(interval.min(), middle),
            Extent1d::from_min_max(middle, interval.max()),
        ] {
            halves.add(self.drop(k, b, c, half, spans.div_ceil(2).max(8), halved + 1)?);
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

    /// The kernel's drop of `c` over `interval`, lifted back to 3D.
    fn pieces(&self, k: &Kernel, b: &Brep, c: &Curve, interval: &Extent1d) -> Result<Vec<Curve>> {
        let domain = b.face(self.face)?.uv_domain;
        let dropped = self.surface.drop_and_trim_curve::<NoObject>(
            k,
            &domain,
            c,
            interval,
            self.tolerance,
            true,
            false,
            None,
        )?;
        dropped
            .uv_curves
            .iter()
            .map(|uv| {
                self.surface
                    .lift_curve(
                        k,
                        &domain,
                        uv,
                        &uv.natural_interval(),
                        self.tolerance,
                        false,
                    )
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
        match self
            .surface
            .evaluate_normal_at_singularity(k, dropped.result_uv, self.tolerance)
        {
            Ok(normal) if (away - normal * away.dot(normal)).length() > near => return Ok(None),
            Err(e) if e.is_cancelled() => return Err(e),
            _ => {}
        }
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
        Ok(Some(Foot { t, at, of }))
    }

    /// Whether the pieces run on from `a` to `b`, feet beside each other along `c`. Two feet on
    /// one piece are joined by it. Between two on different pieces the place where the one goes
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

/// What lies between two feet ([`Onto::joined`]).
enum Joined {
    Yes,
    /// A foot off the face.
    Off,
    /// A foot on no piece.
    Lost,
}
