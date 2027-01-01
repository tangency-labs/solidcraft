//! The stations of a sweep that keeps its profile at a fixed angle to the faces its path lies on:
//! where they stand along the path, the direction of travel and the faces' normal at each
//! ([`stations_on_faces`]), and what a sweep reads from them. At every station the section's frame
//! is the direction of travel, the normal made square to it, and the two crossed
//! ([`SweepStation::frame`]), so a section carried from one station's frame to another's keeps
//! whatever angle it has to the faces.
//!
//! The faces are asked through a caller's function (their nearest points and normals are a
//! kernel's to find); where to ask, which face counts where several meet, how close the stations
//! stand and when the path is not one such a sweep can follow are decided here.
//!
//! **Between the points asked about.** A point says nothing of the path beside it: a slot in the
//! face, or a wave of its normal, fits between any two. So the path is covered by pieces
//! ([`cover`]), each known all along from its middle `m`, `r` long either way:
//! - *It stays on the faces.* Either a border of the face runs beside it, as near as the reach.
//!   Or: a distance changes no faster than one goes, so the piece is within `d + r`, with `d` the
//!   distance at `m`, which needs pieces as short as the reach. A longer one is held where no
//!   border is as near `m` as its feet can be ([`Foot::room`]): the foot then slides over the face
//!   as the path goes, and the distance changes by the sine between the direction of travel and
//!   the face, at most the lean at `m` and what the path and the normal turn over the piece:
//!   `d + r (lean + path + normal)`.
//! - *The normal does not swing.* The caller bounds what the normal turns over the feet
//!   ([`Foot::turn`]).
//!
//! The feet are at most `r + min(d + r, reach)` from `m`: a foot is as far from its point of the
//! path as that is from the face, and up to the first point further off than the reach, that is
//! the most.
//!
//! A piece that is not known is cut into shorter ones.

use std::ops::Range;

use cad_values::{Plane, Vec3};

use crate::bezier::{ByLength, SpaceBezier, split};
use crate::det::DetMath;
use crate::path::{PathSpan, rotate_about};
use crate::vec_geom::Vec3Geom;

/// The most the section turns from one station to the next, where the station limit allows it.
const STEP: f64 = std::f64::consts::PI / 180.0;
/// Fewest steps between the stations of one run.
const MIN_STEPS: usize = 16;
/// Most steps between the stations of one run.
const MAX_STEPS: usize = 2048;
/// A step is at most this many times as long as the one beside it, so a cubic skin through the
/// sections does not swing where close stations end.
const STEP_RATIO: f64 = 2.0;
/// Two normals this far apart (radians), and a section this far from where a corner takes it, are
/// apart: the turn below which a path runs on smoothly through a joint.
const APART: f64 = 1e-3;
/// Faces no further than this (mm) behind the nearest one meet it at the point asked about.
const MEET: f64 = 1e-6;
/// The path is first looked over against the faces at points this far apart (mm), within
/// [`CHECKS`] points in all: a path off them is refused with its furthest point.
const CHECK_STEP: f64 = 0.1;
/// Fewest and most points of that first look.
const CHECKS: [usize; 2] = [256, 2048];
/// The normal turns by no more than this (radians) over a piece of the path it is known on from
/// its middle.
const SWAY: f64 = 2.0 * STEP;
/// Most parts a piece of the path is cut into at once.
const MOST_PARTS: f64 = 16.0;
/// The shortest piece of the path, as a share of the reach: one this short is within the reach
/// and half of this share where its middle is within the reach.
const LEAST_PIECE: f64 = 0.1;
/// How often a free-form span is halved for what its pieces turn.
const BEND_HALVINGS: usize = 4;
/// Most pieces of a path asked about. One that runs along a border of the faces, where every
/// piece is short, is covered over 5 m by as many with a reach of 0.01 mm.
const PIECES: usize = 1 << 19;

/// One station of a sweep over faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SweepStation {
    /// How far along the path it stands, by length.
    pub along: f64,
    /// The point of the path.
    pub at: Vec3,
    /// The unit direction of travel there.
    pub tangent: Vec3,
    /// The unit normal of the face the path lies on there.
    pub normal: Vec3,
}

impl SweepStation {
    /// The section's frame: the direction of travel, the normal made square to it, and the two
    /// crossed. `None` where the normal runs along the path.
    #[must_use]
    pub fn frame(&self) -> Option<[Vec3; 3]> {
        let t = self.tangent.normalized()?;
        let across = self.normal - t * t.dot(self.normal);
        if across.len() < APART {
            return None;
        }
        let n = across.normalized()?;
        Some([t, n, t.cross(n)])
    }

    /// The angle (radians) of the turn from this station's frame to `next`'s.
    fn turn_to(&self, next: &SweepStation) -> Option<f64> {
        let (a, b) = (self.frame()?, next.frame()?);
        // The axes' squared moves add up to 8 sin² of half the turn.
        let moved: f64 = a.iter().zip(&b).map(|(p, q)| (*p - *q).len2()).sum();
        Some(2.0 * (moved / 8.0).sqrt().min(1.0).det_asin())
    }
}

/// A stretch of the path the faces are asked about, by its middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    /// The point in its middle.
    pub at: Vec3,
    /// The unit direction of travel there.
    pub tangent: Vec3,
    /// How far (mm) it runs either way of the point; 0 for the point alone.
    pub half: f64,
}

/// What one of the faces says about a stretch of the path: how far its middle is, the face's
/// outward unit normal at the point of it nearest (the foot), and what holds all along the stretch
/// (not read for a point alone). The feet of the stretch are at most `half + min(distance + half,
/// reach)` from its middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Foot {
    /// The distance to the face.
    pub distance: f64,
    /// The face's unit normal there; `None` where it has none (an apex, a pole).
    pub normal: Option<Vec3>,
    /// No edge where the face ends (a seam, where it meets itself, is none) is nearer the middle
    /// than this; infinite for a face without one.
    pub room: f64,
    /// No point of the straight line `half` long either way of the middle along the tangent is
    /// further from the edges where the face ends than this; infinite where that is not known.
    pub beside: f64,
    /// The most any two normals of the face at the stretch's feet differ (radians); half a turn
    /// where nothing is known.
    pub turn: f64,
}

/// Why a sweep cannot keep its profile at an angle to the faces along a path. Each place is the
/// path's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NormalsRefused {
    /// The path has no length, or a segment of it no direction.
    Path,
    /// The path is off the faces: its point furthest from them, and how far that is.
    Off {
        /// The point.
        at: Vec3,
        /// Its distance from the faces.
        distance: f64,
    },
    /// The face has no normal there, or one that runs along the path.
    NoNormal {
        /// Where.
        at: Vec3,
    },
    /// The path runs along an edge where two of the faces meet at an angle: the normal of either
    /// would do.
    AlongEdge {
        /// A point of it.
        at: Vec3,
    },
    /// The normal jumps where the path has no corner.
    Jump {
        /// Where.
        at: Vec3,
        /// By how much, radians.
        angle: f64,
    },
    /// The path took more pieces than are asked about to be followed on the faces: it runs too long
    /// along their border, or their normal turns too tightly.
    TooFine {
        /// Where the first piece left open is.
        at: Vec3,
    },
    /// The path crosses a sharp edge at a slant: turned round the path's corner there, the section
    /// is not at its angle to the next face.
    Slant {
        /// The corner.
        at: Vec3,
        /// How far it is off, radians.
        angle: f64,
    },
}

/// [`stations_on_faces`] stopped: refused, or the caller's own failure asking the faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StationsError<E> {
    /// The path or the faces do not allow it.
    Refused(NormalsRefused),
    /// The caller's function failed.
    Faces(E),
}

/// The length-measured path.
struct Along<'a> {
    path: &'a [PathSpan],
    /// Free-form segments by length, in path order. Lines and arcs use their closed forms.
    curves: Vec<Option<ByLength>>,
    /// Where each segment starts by length, and at the end the whole length.
    marks: Vec<f64>,
    /// The path's bends in order, one after the other over the whole length.
    bends: Vec<Bend>,
}

/// A stretch of the path and the most its direction turns there.
struct Bend {
    from: f64,
    to: f64,
    /// Radians.
    turn: f64,
    /// Whether it turns evenly over the stretch, as an arc does.
    even: bool,
}

/// The most the direction of a rational Bézier of positive weights turns: its derivative at every
/// point is a sum, with positive factors, of the legs of its control polygon, so it points into any
/// cone that holds them all.
fn legs_turn(ctrl: &[Vec3]) -> f64 {
    let legs: Vec<Vec3> = ctrl
        .windows(2)
        .filter_map(|w| (*w.last()? - *w.first()?).normalized())
        .collect();
    let sum = legs.iter().fold(Vec3::new(0.0, 0.0, 0.0), |a, l| a + *l);
    let Some(axis) = sum.normalized() else {
        return std::f64::consts::PI;
    };
    let widest = legs
        .iter()
        .map(|l| axis.cross(*l).len().det_atan2(axis.dot(*l)))
        .fold(0.0, f64::max);
    if widest < std::f64::consts::FRAC_PI_2 {
        2.0 * widest
    } else {
        std::f64::consts::PI
    }
}

/// The bends of `span`, which is `length` long and starts at `from` along the path.
fn span_bends(span: &PathSpan, from: f64, length: f64) -> Option<Vec<Bend>> {
    let bend = |turn: f64| {
        vec![Bend {
            from,
            to: from + length,
            turn,
            even: true,
        }]
    };
    let flat = match span {
        PathSpan::Curve { plane, seg } => PathSpan::of_sketch(plane, seg),
        other => *other,
    };
    let curve: SpaceBezier = match flat {
        PathSpan::Line { .. } => return Some(bend(0.0)),
        PathSpan::Arc { angle, .. } => return Some(bend(angle.abs())),
        PathSpan::Curve { .. } | PathSpan::Bezier(_) => flat.space_bezier()?,
    };
    // Halves of halves, so the stretches are of the span's own parameter and follow its bends.
    let mut pieces = vec![curve.ctrl().to_vec()];
    for _ in 0..BEND_HALVINGS {
        pieces = pieces
            .iter()
            .flat_map(|c| {
                let (a, b) = split(c, 0.5);
                [a, b]
            })
            .collect();
    }
    let mut out = Vec::with_capacity(pieces.len());
    let mut at = from;
    for c in &pieces {
        let points: Vec<Vec3> = c.iter().map(|q| q.project()).collect::<Option<_>>()?;
        let to = at + SpaceBezier::new(c)?.length()?;
        out.push(Bend {
            from: at,
            to,
            turn: legs_turn(&points),
            even: false,
        });
        at = to;
    }
    Some(out)
}

impl<'a> Along<'a> {
    fn new(path: &'a [PathSpan]) -> Option<Self> {
        let mut marks = vec![0.0];
        let mut bends = Vec::new();
        let mut curves = Vec::new();
        let mut total = 0.0;
        for s in path {
            let curve = match s.space_bezier() {
                Some(span) => Some(span.by_length()?),
                None => None,
            };
            let length = match &curve {
                Some(c) => c.length()?,
                None => s.length()?,
            };
            curves.push(curve);
            bends.extend(span_bends(s, total, length)?);
            total += length;
            marks.push(total);
        }
        (total > 1e-9 && total.is_finite()).then_some(Along {
            path,
            curves,
            marks,
            bends,
        })
    }

    /// The most the direction of travel turns between two points of the path from `from` to `to`
    /// along it, with no corner between: what the bends there turn, and what the segments' joints
    /// there may on top, which run on smoothly.
    fn turned(&self, from: f64, to: f64) -> f64 {
        let first = self.bends.partition_point(|b| b.to <= from);
        let bends = self.bends.get(first..).unwrap_or_default();
        let bent: f64 = bends
            .iter()
            .take_while(|b| b.from < to)
            .map(|b| {
                let long = b.to - b.from;
                if b.even && long > 0.0 {
                    b.turn * ((to.min(b.to) - from.max(b.from)) / long).clamp(0.0, 1.0)
                } else {
                    b.turn
                }
            })
            .sum();
        let joint = self.marks.partition_point(|m| *m <= from);
        let joints = self.marks.get(joint..).unwrap_or_default();
        bent + APART * joints.iter().take_while(|m| **m < to).count() as f64
    }

    fn mark(&self, i: usize) -> f64 {
        self.marks.get(i).copied().unwrap_or(0.0)
    }

    fn total(&self) -> f64 {
        self.marks.last().copied().unwrap_or(0.0)
    }

    /// The point and the direction of travel `s` along the path, on a segment of `run`.
    fn at(&self, run: &Range<usize>, s: f64) -> Option<(Vec3, Vec3)> {
        // The first segment whose end reaches s, keeping the incoming tangent at a joint.
        let ends = self.marks.get(run.start + 1..run.end)?;
        let k = run.start + ends.partition_point(|end| *end < s);
        let (from, to) = (self.mark(k), self.mark(k + 1));
        let f = if to > from {
            (s - from) / (to - from)
        } else {
            0.0
        };
        match self.curves.get(k)? {
            Some(curve) => curve.along(f),
            None => self.path.get(k)?.along(f),
        }
    }
}

/// A point of a run with the normals the faces give there.
struct Asked {
    along: f64,
    at: Vec3,
    tangent: Vec3,
    /// The normals of the faces the path can lie on there.
    normals: Vec<Vec3>,
    /// Whether a section stands there; else the point only shows what the faces do between two.
    station: bool,
}

/// A piece of a run, from its middle.
#[derive(Clone, Copy)]
struct Piece {
    middle: f64,
    half: f64,
}

impl Asked {
    /// Whether the faces agree on the normal.
    fn settled(&self) -> bool {
        let Some(first) = self.normals.first() else {
            return false;
        };
        self.normals.iter().all(|n| !apart(*first, *n))
    }
}

/// Whether two unit directions are [`APART`].
fn apart(a: Vec3, b: Vec3) -> bool {
    a.cross(b).len() > APART || a.dot(b) < 0.0
}

/// The normals the path can turn with at a point it passes along `tangent`, each with its face's
/// [`Foot::turn`]: of the faces that meet there, those the path lies on, which is not the far face
/// of an edge it only crosses. `Err` is the distance of the nearest face, infinite for none.
fn normals_at(tangent: Vec3, feet: &[Foot], reach: f64) -> Result<Vec<(Vec3, f64)>, f64> {
    let near = feet
        .iter()
        .map(|f| f.distance)
        .fold(f64::INFINITY, f64::min);
    if near.is_nan() || near > reach {
        return Err(near);
    }
    let mut here: Vec<(f64, f64, (Vec3, f64))> = feet
        .iter()
        .filter(|f| f.distance <= near + MEET)
        .filter_map(|f| {
            f.normal
                .map(|n| (n.dot(tangent).abs(), f.distance, (n, f.turn)))
        })
        .collect();
    here.sort_by(|a, b| a.1.total_cmp(&b.1));
    let lean = here.iter().map(|h| h.0).fold(f64::INFINITY, f64::min);
    Ok(here
        .into_iter()
        .filter(|h| h.0 <= lean + APART)
        .map(|h| h.2)
        .collect())
}

/// How many parts to cut the piece `half` long either way of the point `feet` are of into, for each
/// to be known all along (see the module); 1 where the piece is. The path runs along `tangent` at
/// the point and turns by `bend` over the piece, and the normals it can turn with there turn by
/// `turn` at most.
fn parts(feet: &[Foot], turn: f64, tangent: Vec3, half: f64, bend: f64, reach: f64) -> f64 {
    let stays = |f: &Foot| {
        if f.beside + half * bend <= reach || f.distance + half <= reach {
            return 1.0;
        }
        if f.room <= half + reach.min(f.distance + half) {
            return 2.0;
        }
        let lean = f.normal.map_or(1.0, |n| n.dot(tangent).abs());
        let away = (lean + f.turn + bend).min(1.0);
        // The turns shorten with the piece and the lean does not: a part may be cut again.
        half * away / (reach - f.distance)
    };
    let on = feet
        .iter()
        .filter(|f| f.distance < reach)
        .map(stays)
        .fold(MOST_PARTS, f64::min);
    let turned = if turn < 1.0 { turn / SWAY } else { 2.0 };
    if on <= 1.0 && turned <= 1.0 {
        1.0
    } else {
        on.max(turned).ceil().clamp(2.0, MOST_PARTS)
    }
}

/// Asks the faces at the middle of each of `pieces` of `run`, in order, and gives the points with
/// their normals and how many [`parts`] each piece is to be cut into, 1 for one known all along: on
/// the faces within `reach`, with a normal that turns by no more than [`SWAY`]. Pieces of no length
/// are points, and known.
fn asked<E>(
    along: &Along<'_>,
    run: &Range<usize>,
    pieces: &[Piece],
    reach: f64,
    faces: &mut impl FnMut(&[Stretch]) -> Result<Vec<Vec<Foot>>, E>,
) -> Result<Vec<(Asked, f64)>, StationsError<E>> {
    let refused = StationsError::Refused;
    let on_path: Vec<(Vec3, Vec3)> = pieces
        .iter()
        .map(|p| along.at(run, p.middle))
        .collect::<Option<_>>()
        .ok_or_else(|| refused(NormalsRefused::Path))?;
    let stretches: Vec<Stretch> = on_path
        .iter()
        .zip(pieces)
        .map(|((at, tangent), p)| Stretch {
            at: *at,
            tangent: *tangent,
            half: p.half,
        })
        .collect();
    let feet = faces(&stretches).map_err(StationsError::Faces)?;
    let mut out = Vec::with_capacity(pieces.len());
    let mut worst: Option<(Vec3, f64)> = None;
    for (i, ((at, tangent), piece)) in on_path.iter().zip(pieces).enumerate() {
        let feet = feet.get(i).map_or(&[][..], Vec::as_slice);
        match normals_at(*tangent, feet, reach) {
            Ok(normals) if normals.is_empty() => {
                return Err(refused(NormalsRefused::NoNormal { at: *at }));
            }
            Ok(normals) => {
                let Piece { middle, half } = *piece;
                let cut = if half > 0.0 {
                    let bend = along.turned(middle - half, middle + half);
                    let turn = normals.iter().map(|n| n.1).fold(0.0, f64::max);
                    parts(feet, turn, *tangent, half, bend, reach)
                } else {
                    1.0
                };
                let asked = Asked {
                    along: middle,
                    at: *at,
                    tangent: *tangent,
                    normals: normals.into_iter().map(|n| n.0).collect(),
                    station: half <= 0.0,
                };
                out.push((asked, cut));
            }
            Err(d) if worst.is_none_or(|(_, w)| d > w) => worst = Some((*at, d)),
            Err(_) => {}
        }
    }
    match worst {
        Some((at, distance)) => Err(refused(NormalsRefused::Off { at, distance })),
        None => Ok(out),
    }
}

/// [`asked`] at points.
fn asked_at<E>(
    along: &Along<'_>,
    run: &Range<usize>,
    places: &[f64],
    reach: f64,
    faces: &mut impl FnMut(&[Stretch]) -> Result<Vec<Vec<Foot>>, E>,
) -> Result<Vec<Asked>, StationsError<E>> {
    let points: Vec<Piece> = places
        .iter()
        .map(|s| Piece {
            middle: *s,
            half: 0.0,
        })
        .collect();
    let found = asked(along, run, &points, reach, faces)?;
    Ok(found.into_iter().map(|(a, _)| a).collect())
}

/// Covers `run` with pieces that are known all along (see the module), cutting those that are not
/// down to [`LEAST_PIECE`] of the reach, and gives the points asked about, in no order.
/// `left` is how many pieces may still be asked about.
fn cover<E>(
    along: &Along<'_>,
    run: &Range<usize>,
    reach: f64,
    left: &mut usize,
    faces: &mut impl FnMut(&[Stretch]) -> Result<Vec<Vec<Foot>>, E>,
) -> Result<Vec<Asked>, StationsError<E>> {
    let (from, to) = (along.mark(run.start), along.mark(run.end));
    let half = 0.5 * (to - from) / MIN_STEPS as f64;
    let least = (0.5 * LEAST_PIECE * reach).max(along.total() * 1e-9);
    let mut open: Vec<Piece> = (0..MIN_STEPS)
        .map(|i| Piece {
            middle: from + half * (2 * i + 1) as f64,
            half,
        })
        .collect();
    let mut out = Vec::new();
    while let Some(first) = open.first() {
        if open.len() > *left {
            let (at, _) = along
                .at(run, first.middle)
                .ok_or(StationsError::Refused(NormalsRefused::Path))?;
            return Err(StationsError::Refused(NormalsRefused::TooFine { at }));
        }
        *left -= open.len();
        let found = asked(along, run, &open, reach, faces)?;
        let mut shorter = Vec::new();
        for (piece, (_, parts)) in open.iter().zip(&found) {
            let parts = parts.min((piece.half / least).floor());
            if parts < 2.0 {
                continue;
            }
            let half = piece.half / parts;
            shorter.extend((0..parts as usize).map(|i| Piece {
                middle: piece.middle - piece.half + half * (2 * i + 1) as f64,
                half,
            }));
        }
        out.extend(found.into_iter().map(|(a, _)| a));
        open = shorter;
    }
    Ok(out)
}

/// Each asked point with one normal: where the faces that meet there disagree (the path touches
/// an edge), the one nearest the normal of the closest point where they agree.
fn settled(asked: &[Asked]) -> Result<Vec<SweepStation>, NormalsRefused> {
    // The settled point nearest each by position in the list: the one before it, or the one after
    // where that is nearer.
    let sure = |i: usize, a: &Asked| a.settled().then(|| a.normals.first().map(|n| (i, *n)));
    let mut last = None;
    let mut before = Vec::with_capacity(asked.len());
    for (i, a) in asked.iter().enumerate() {
        last = sure(i, a).flatten().or(last);
        before.push(last);
    }
    let mut next = None;
    let mut after = vec![None; asked.len()];
    for ((i, a), slot) in asked.iter().enumerate().zip(&mut after).rev() {
        next = sure(i, a).flatten().or(next);
        *slot = next;
    }
    let near = |i: usize| {
        let before = before.get(i).copied().flatten();
        let after = after.get(i).copied().flatten();
        match (before, after) {
            (Some((b, _)), Some((a, n))) if a - i < i - b => Some(n),
            (Some((_, n)), _) | (None, Some((_, n))) => Some(n),
            (None, None) => None,
        }
    };
    asked
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let like = near(i).ok_or(NormalsRefused::AlongEdge { at: a.at })?;
            let normal = a
                .normals
                .iter()
                .copied()
                .max_by(|p, q| p.dot(like).total_cmp(&q.dot(like)))
                .ok_or(NormalsRefused::NoNormal { at: a.at })?;
            let station = SweepStation {
                along: a.along,
                at: a.at,
                tangent: a.tangent,
                normal,
            };
            station
                .frame()
                .map(|_| station)
                .ok_or(NormalsRefused::NoNormal { at: a.at })
        })
        .collect()
}

/// The steps between the stations among `points` (`stands` tells which those are): how long each
/// is, and the most the section turns from its start to any point of it, its end or one between.
fn steps(points: &[SweepStation], stands: &[bool]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut from: Option<&SweepStation> = None;
    let mut most: f64 = 0.0;
    for (p, station) in points.iter().zip(stands) {
        if let Some(a) = from {
            most = most.max(a.turn_to(p).unwrap_or(0.0));
            if *station {
                out.push((p.along - a.along, most));
            }
        }
        if *station {
            (from, most) = (Some(p), 0.0);
        }
    }
    out
}

/// Which of `steps` to halve: those over which the section turns by more than `most` (`twist`
/// radians a millimetre on top of the frames' own turn), and those more than [`STEP_RATIO`] times
/// as long as a step beside them.
fn too_long(steps: &[(f64, f64)], twist: f64, most: f64) -> Vec<bool> {
    let mut long: Vec<bool> = steps.iter().map(|s| s.1 + twist * s.0 > most).collect();
    // A halved step may leave the one beside it too long in turn.
    loop {
        let size = |i: usize| {
            let s = steps.get(i)?.0;
            Some(if *long.get(i)? { s / 2.0 } else { s })
        };
        let more: Vec<usize> = (0..steps.len())
            .filter(|&i| long.get(i) == Some(&false))
            .filter(|&i| {
                let beside = [i.checked_sub(1), Some(i + 1)].into_iter().flatten();
                let least = beside.filter_map(size).fold(f64::INFINITY, f64::min);
                size(i).is_some_and(|s| s > least * STEP_RATIO * (1.0 + 1e-9))
            })
            .collect();
        if more.is_empty() {
            return long;
        }
        for i in more {
            if let Some(l) = long.get_mut(i) {
                *l = true;
            }
        }
    }
}

/// The stations of one run of the path. `left` as [`cover`] takes it.
fn run_stations<E>(
    along: &Along<'_>,
    run: &Range<usize>,
    twist: f64,
    reach: f64,
    left: &mut usize,
    faces: &mut impl FnMut(&[Stretch]) -> Result<Vec<Vec<Foot>>, E>,
) -> Result<Vec<SweepStation>, StationsError<E>> {
    let refused = StationsError::Refused;
    let (from, to) = (along.mark(run.start), along.mark(run.end));
    let place = |i: usize| from + (to - from) * i as f64 / MIN_STEPS as f64;
    let places: Vec<f64> = (0..=MIN_STEPS).map(place).collect();
    let mut points = asked_at(along, run, &places, reach, faces)?;
    // A run with no normal of its own is refused before it is followed closely.
    settled(&points).map_err(refused)?;
    points.extend(cover(along, run, reach, left, faces)?);
    // Shorter than this, a step the section still turns over is where the normal jumps.
    let least = (along.total() * 1e-7).max(1e-7);
    loop {
        points.sort_by(|a, b| a.along.total_cmp(&b.along));
        let seen = settled(&points).map_err(refused)?;
        let stands: Vec<bool> = points.iter().map(|p| p.station).collect();
        let steps = steps(&seen, &stands);
        let stations: Vec<SweepStation> = seen
            .into_iter()
            .zip(&stands)
            .filter_map(|(s, station)| station.then_some(s))
            .collect();
        let turned: f64 = steps.iter().map(|s| s.1).sum::<f64>() + twist * (to - from);
        let mut most = STEP.max(turned / (MAX_STEPS as f64 / 2.0));
        let mut long = too_long(&steps, twist, most);
        while stations.len() + long.iter().filter(|l| **l).count() > MAX_STEPS + 1 {
            most *= 1.5;
            long = too_long(&steps, twist, most);
        }
        if !long.contains(&true) {
            return Ok(stations);
        }
        let mut halves = Vec::new();
        for ((w, step), _) in stations
            .windows(2)
            .zip(&steps)
            .zip(&long)
            .filter(|(_, l)| **l)
        {
            let [a, b] = w else { continue };
            if b.along - a.along < least {
                return Err(refused(NormalsRefused::Jump {
                    at: a.at,
                    angle: step.1,
                }));
            }
            halves.push(0.5 * (a.along + b.along));
        }
        points.extend(asked_at(along, run, &halves, reach, faces)?);
    }
}

/// The stations of a sweep that keeps its profile at a fixed angle to the faces `path` lies on,
/// one list for each of `runs` (the stretches of the path between its corners). `faces` gives, for
/// each stretch it is asked about (a point and a length either way of it, 0 for the point alone),
/// what each face near the point says ([`Foot`]); a face left out counts as further than
/// `reach`. `twist` is what the section is turned about the path over its whole length on top
/// (radians), which brings the stations closer together.
///
/// A station stands at each end of a run and wherever the section has turned by a degree (more
/// only where that would take over 2048 of them), a turn there and back between two stations
/// included: over the pieces the path is followed by, the normal turns by no more than two degrees.
///
/// # Errors
/// A path further than `reach` from the faces anywhere, not only at the points asked about (past it
/// by a twentieth is let through where the path keeps nearly that far off them), and the others of
/// [`NormalsRefused`]; the first failure of `faces`.
pub fn stations_on_faces<E>(
    path: &[PathSpan],
    runs: &[Range<usize>],
    twist: f64,
    reach: f64,
    mut faces: impl FnMut(&[Stretch]) -> Result<Vec<Vec<Foot>>, E>,
) -> Result<Vec<Vec<SweepStation>>, StationsError<E>> {
    let refused = StationsError::Refused;
    let along = Along::new(path).ok_or_else(|| refused(NormalsRefused::Path))?;
    let total = along.total();
    if !(twist.is_finite() && reach.is_finite()) || runs.is_empty() {
        return Err(refused(NormalsRefused::Path));
    }
    // The whole path first, so that one off the faces is refused with its furthest point.
    let [fewest, most] = CHECKS;
    let checks = ((total / CHECK_STEP).ceil() as usize).clamp(fewest, most);
    let whole = 0..path.len();
    let places: Vec<f64> = (0..=checks)
        .map(|i| total * i as f64 / checks as f64)
        .collect();
    asked_at(&along, &whole, &places, reach, &mut faces)?;
    let mut left = PIECES;
    let mut out = Vec::with_capacity(runs.len());
    for run in runs {
        if run.start >= run.end || run.end > path.len() {
            return Err(refused(NormalsRefused::Path));
        }
        let twist = (twist / total).abs();
        out.push(run_stations(
            &along, run, twist, reach, &mut left, &mut faces,
        )?);
    }
    let first = out.first().and_then(|r| r.first());
    let last = out.last().and_then(|r| r.last());
    let closing = last
        .zip(first)
        .filter(|(a, b)| a.at.dist(b.at) <= 1e-6 && apart(a.tangent, b.tangent));
    let corners = out
        .windows(2)
        .filter_map(|w| w.first()?.last().zip(w.last()?.first()));
    for (before, after) in corners.chain(closing) {
        let angle = corner_offset(before, after).ok_or_else(|| refused(NormalsRefused::Path))?;
        if angle.abs() > APART {
            return Err(refused(NormalsRefused::Slant {
                at: before.at,
                angle,
            }));
        }
    }
    Ok(out)
}

/// At a corner of the path between the last station of one run and the first of the next, how far
/// the section turned through the corner is about the next run's direction (radians, right-handed)
/// from the next station's frame: none where the path crosses an edge squarely or turns on one
/// smooth face.
#[must_use]
pub fn corner_offset(before: &SweepStation, after: &SweepStation) -> Option<f64> {
    let ([t1, n1, _], [t2, n2, b2]) = (before.frame()?, after.frame()?);
    let carried = match t1.cross(t2).normalized() {
        Some(axis) => {
            let turn = t1.cross(t2).len().det_atan2(t1.dot(t2));
            rotate_about(n1, Vec3::new(0.0, 0.0, 0.0), axis, turn)
        }
        None => n1,
    };
    Some(carried.dot(b2).det_atan2(carried.dot(n2)))
}

/// The one normal every station has, where the path lies on flat faces of one direction.
#[must_use]
pub fn one_normal(runs: &[Vec<SweepStation>]) -> Option<Vec3> {
    let first = runs.first()?.first()?.normal;
    runs.iter()
        .flatten()
        .all(|s| s.normal.dist(first) <= 1e-9)
        .then_some(first)
}

/// The station of `run` nearest the share `f` (0 to 1) of its length.
#[must_use]
pub fn station_at_share(run: &[SweepStation], f: f64) -> Option<usize> {
    let (from, to) = (run.first()?.along, run.last()?.along);
    let s = from + (to - from) * f;
    (0..run.len()).min_by(|a, b| {
        let off = |i: &usize| run.get(*i).map_or(f64::INFINITY, |x| (x.along - s).abs());
        off(a).total_cmp(&off(b))
    })
}

/// The station `along` the path, between those of the run it is on: the cubic through the four
/// nearest.
fn station_between(runs: &[Vec<SweepStation>], along: f64) -> Option<SweepStation> {
    let run = runs
        .iter()
        .find(|r| r.last().is_some_and(|l| along <= l.along))
        .or_else(|| runs.last())?;
    let next = run.partition_point(|s| s.along < along);
    let from = next.saturating_sub(2).min(run.len().saturating_sub(4));
    let near: Vec<&SweepStation> = run.iter().skip(from).take(4).collect();
    let mut out = [Vec3::new(0.0, 0.0, 0.0); 3];
    for (i, a) in near.iter().enumerate() {
        let others = near.iter().enumerate().filter(|(j, _)| *j != i);
        let w: f64 = others
            .map(|(_, b)| (along - b.along) / (a.along - b.along))
            .product();
        for (sum, v) in out.iter_mut().zip([a.at, a.tangent, a.normal]) {
            *sum += v * w;
        }
    }
    let [at, tangent, normal] = out;
    Some(SweepStation {
        along,
        at,
        tangent: tangent.normalized()?,
        normal: normal.normalized()?,
    })
}

/// `plane`, standing `along` the path, carried back to where the path starts the way the sweep
/// over the faces carries it forward: from the frame there to the first station's.
#[must_use]
pub fn plane_at_start(plane: &Plane, along: f64, runs: &[Vec<SweepStation>]) -> Option<Plane> {
    let first = runs.first()?.first()?;
    let here = station_between(runs, along)?;
    let ([t0, n0, b0], [t, n, b]) = (first.frame()?, here.frame()?);
    let back = |v: Vec3| t0 * t.dot(v) + n0 * n.dot(v) + b0 * b.dot(v);
    let carried = Plane {
        origin: first.at + back(plane.origin - here.at),
        x: back(plane.x),
        y: back(plane.y),
    };
    (carried.origin.is_finite() && carried.x.is_finite() && carried.y.is_finite())
        .then_some(carried)
}

#[cfg(test)]
#[path = "normal_frames_tests.rs"]
mod tests;
