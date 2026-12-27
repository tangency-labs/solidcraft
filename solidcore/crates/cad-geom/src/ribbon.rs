//! A flat cable (a ribbon) laid along a path of lines and arcs: which way its face looks at every
//! point, how much it twists between the places its face is held, and how each arc bends it.
//!
//! A ribbon bends easily over its face (as a sheet of paper curls) and hardly at all in its own
//! plane (edgewise, as a ruler bent on its edge). Its frame is carried along the path by a
//! rotation-minimising frame, exact on lines (constant) and arcs (turned about the arc's axis);
//! the ribbon's *roll* is its face normal's angle about the tangent from that frame. Holds fix the
//! roll: at a joint between spans, or along a whole arc at one roll (a ribbon that twisted inside
//! a bend would bend edgewise there). Between holds the roll changes evenly with length, the
//! shorter way round; before the first hold and after the last it is held.

use crate::sort::SliceSort as _;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cad_values::Vec3;

use crate::path::{PathSpan, rotate_about};
use crate::sketch::{cross3, len3, unit3};

/// Where a ribbon's roll is held along its path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    /// At the start of span `span` (`span` equal to the path's span count: its end), the ribbon's
    /// face normal there (any length; its part square to the path is used).
    Joint {
        /// The span the joint starts.
        span: usize,
        /// The face normal.
        normal: Vec3,
    },
    /// Along the whole arc `span` at one roll: `normal` read at the arc's middle, or, `None`, flat
    /// on the bend (the face normal along the bend's inward direction, the sign nearer the roll
    /// held before it, else after it).
    Arc {
        /// The arc's span.
        span: usize,
        /// The face normal, or flat on the bend.
        normal: Option<Vec3>,
    },
}

/// Why a ribbon cannot be laid along a path ([`lay`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RibbonRefused {
    /// The path is empty, holds a span that is not a line or an arc or has no length or
    /// direction, or a hold names a span it does not have (an `Arc` hold on a line).
    Invalid,
    /// Nothing holds the roll: the ribbon has no orientation.
    Unheld,
    /// A hold's normal runs along the path.
    AlongPath {
        /// The hold's place in the list given.
        hold: usize,
    },
    /// Two holds at one place along the path hold the face two different ways.
    Conflicting {
        /// The later hold's place in the list given.
        hold: usize,
    },
}

/// How one arc bends the ribbon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArcBend {
    /// The arc's span.
    pub span: usize,
    /// Its radius, mm.
    pub radius: f64,
    /// The most the ribbon's face normal leans from the bend's plane along it, radians, 0…π/2: 0
    /// is a flat bend over its face, π/2 wholly edgewise.
    pub edgewise: f64,
}

/// The ribbon's twist between two consecutive holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Twist {
    /// The hold it runs from, its place in the list given.
    pub from: usize,
    /// The hold it runs to.
    pub to: usize,
    /// The roll's change, radians (right hand about the direction of travel), in (-π, π].
    pub angle: f64,
    /// The path's length between them, mm.
    pub length: f64,
}

/// The ribbon's frame at a point of the path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Station {
    /// How far along the path, mm.
    pub at: f64,
    /// The point of the path.
    pub point: Vec3,
    /// The unit direction of travel.
    pub tangent: Vec3,
    /// The unit face normal.
    pub normal: Vec3,
    /// The unit width direction, `normal × tangent`: (width, normal, tangent) is right-handed.
    pub width: Vec3,
}

/// A ribbon laid along a path: the roll at every joint, the arcs' bends and the twists.
#[derive(Clone, Debug, PartialEq)]
pub struct Lay {
    path: Vec<PathSpan>,
    /// Where each joint is along the path, mm (one more than the spans).
    joints: Vec<f64>,
    /// The rotation-minimising frame's reference at each span's start.
    frames: Vec<Vec3>,
    /// The roll pins, in order along the path: (mm along, roll).
    pins: Vec<(f64, f64)>,
    /// How each arc bends the ribbon, in path order.
    pub bends: Vec<ArcBend>,
    /// The twist between each two consecutive holds, in path order.
    pub twists: Vec<Twist>,
}

fn dot3(a: Vec3, b: Vec3) -> f64 {
    crate::vector::dot(a.into(), b.into())
}

/// `angle` wrapped into (-π, π].
fn wrapped(angle: f64) -> f64 {
    let a = angle.rem_euclid(TAU);
    if a > PI { a - TAU } else { a }
}

/// The roll of `normal` about `tangent` from the frame's reference `u`; `None` when the normal
/// runs along the tangent.
fn roll_of(normal: Vec3, tangent: Vec3, u: Vec3) -> Option<f64> {
    let size = len3(normal);
    let square = normal - tangent * dot3(normal, tangent);
    if !(size.is_finite() && size > 0.0 && len3(square) > 1e-9 * size) {
        return None;
    }
    let v = cross3(tangent, u);
    Some(crate::det::atan2(dot3(square, v), dot3(square, u)))
}

/// Span `span`'s point and tangent a fraction `f` along it, and the frame's reference there.
fn frame_at(path: &[PathSpan], frames: &[Vec3], span: usize, f: f64) -> Option<(Vec3, Vec3, Vec3)> {
    let seg = path.get(span)?;
    let u = *frames.get(span)?;
    let (point, tangent) = seg.along(f)?;
    let u = match *seg {
        PathSpan::Arc { axis, angle, .. } => {
            rotate_about(u, Vec3::ZERO, unit3(axis)?, angle * f.clamp(0.0, 1.0))
        }
        _ => u,
    };
    Some((point, tangent, u))
}

/// Where a joint is along the path.
fn joint(joints: &[f64], k: usize) -> Result<f64, RibbonRefused> {
    joints.get(k).copied().ok_or(RibbonRefused::Invalid)
}

/// A roll pin a hold makes before the flat arcs' signs are chosen.
enum Pin {
    /// (mm along, roll, hold).
    At(f64, f64, usize),
    /// An arc flat on its bend: (from mm, to mm, its flat roll, hold).
    Flat(f64, f64, f64, usize),
}

impl Pin {
    fn start(&self) -> f64 {
        match *self {
            Pin::At(at, ..) | Pin::Flat(at, ..) => at,
        }
    }
}

/// Each span's length and the rotation-minimising frame's reference at its start: any
/// perpendicular at the path's start, turned with each arc and carried across each joint.
fn path_frames(path: &[PathSpan]) -> Result<(Vec<f64>, Vec<Vec3>), RibbonRefused> {
    let mut joints = vec![0.0];
    let mut frames = Vec::with_capacity(path.len());
    let mut carried: Option<(Vec3, Vec3)> = None; // (reference, tangent) at the last span's end
    let mut along = 0.0;
    for (span, seg) in path.iter().enumerate() {
        if !matches!(seg, PathSpan::Line { .. } | PathSpan::Arc { .. }) {
            return Err(RibbonRefused::Invalid);
        }
        let length = seg.length().ok_or(RibbonRefused::Invalid)?;
        // The directions of travel at the ends: an arc turning the negative way about its axis
        // runs backwards round it, which `along` reads and `tangents` does not.
        let (_, start) = seg.along(0.0).ok_or(RibbonRefused::Invalid)?;
        let (_, end) = seg.along(1.0).ok_or(RibbonRefused::Invalid)?;
        if !(length > 0.0 && length.is_finite()) {
            return Err(RibbonRefused::Invalid);
        }
        let u = match carried {
            None => {
                let [_, y, _] = crate::vector::unit_ortho_vectors(start.into(), None)
                    .map_err(|_| RibbonRefused::Invalid)?;
                Vec3::from(y)
            }
            Some((u, before)) => Vec3::from(
                crate::frame::transport(u.into(), before.into(), start.into())
                    .map_err(|_| RibbonRefused::Invalid)?,
            ),
        };
        frames.push(u);
        along += length;
        joints.push(along);
        let (_, _, u_end) = frame_at(path, &frames, span, 1.0).ok_or(RibbonRefused::Invalid)?;
        carried = Some((u_end, end));
    }
    Ok((joints, frames))
}

/// Lay a ribbon along `path` (lines and arcs meeting tangent) with its roll held by `holds`.
///
/// # Errors
/// [`RibbonRefused`]: a path or hold it cannot read, no hold, or a normal along the path.
pub fn lay(path: &[PathSpan], holds: &[Hold]) -> Result<Lay, RibbonRefused> {
    if path.is_empty() || path.len() > 100_000 {
        return Err(RibbonRefused::Invalid);
    }
    if holds.is_empty() {
        return Err(RibbonRefused::Unheld);
    }
    let (joints, frames) = path_frames(path)?;
    // The pins each hold makes, in path order: a joint's one, an arc's two at one roll. A flat
    // arc's two signs are chosen once the others are known.
    let mut pins: Vec<Pin> = Vec::with_capacity(holds.len() * 2);
    for (i, hold) in holds.iter().enumerate() {
        match *hold {
            Hold::Joint { span, normal } => {
                let at = joint(&joints, span)?;
                let (_, tangent, u) = if span == path.len() {
                    frame_at(path, &frames, span - 1, 1.0)
                } else {
                    frame_at(path, &frames, span, 0.0)
                }
                .ok_or(RibbonRefused::Invalid)?;
                let roll =
                    roll_of(normal, tangent, u).ok_or(RibbonRefused::AlongPath { hold: i })?;
                pins.push(Pin::At(at, roll, i));
            }
            Hold::Arc { span, normal } => {
                let Some(PathSpan::Arc { center, .. }) = path.get(span).copied() else {
                    return Err(RibbonRefused::Invalid);
                };
                let (point, tangent, u) =
                    frame_at(path, &frames, span, 0.5).ok_or(RibbonRefused::Invalid)?;
                let (from, to) = (joint(&joints, span)?, joint(&joints, span + 1)?);
                if let Some(normal) = normal {
                    let roll =
                        roll_of(normal, tangent, u).ok_or(RibbonRefused::AlongPath { hold: i })?;
                    pins.push(Pin::At(from, roll, i));
                    pins.push(Pin::At(to, roll, i));
                } else {
                    let flat = roll_of(center - point, tangent, u).ok_or(RibbonRefused::Invalid)?;
                    pins.push(Pin::Flat(from, to, flat, i));
                }
            }
        }
    }
    pins.sort_by_erased(|a, b| a.start().total_cmp(&b.start()));
    // Resolve the flat arcs' signs: nearer the roll before, else the first explicit one after.
    let mut resolved: Vec<(f64, f64, usize)> = Vec::with_capacity(pins.len() + holds.len());
    for (k, pin) in pins.iter().enumerate() {
        match *pin {
            Pin::At(at, roll, hold) => resolved.push((at, roll, hold)),
            Pin::Flat(from, to, flat, hold) => {
                let near = resolved.last().map(|&(_, roll, _)| roll).or_else(|| {
                    pins.iter().skip(k).find_map(|p| match *p {
                        Pin::At(_, roll, _) => Some(roll),
                        Pin::Flat(..) => None,
                    })
                });
                let roll = match near {
                    Some(near) if wrapped(flat - near).abs() > FRAC_PI_2 => flat + PI,
                    _ => flat,
                };
                resolved.push((from, roll, hold));
                resolved.push((to, roll, hold));
            }
        }
    }
    // The roll made continuous along the path, each change the shorter way round.
    let mut before: Option<f64> = None;
    for pin in &mut resolved {
        if let Some(b) = before {
            pin.1 = b + wrapped(pin.1 - b);
        }
        before = Some(pin.1);
    }
    // Two holds at one place must agree: the face cannot turn over no length.
    let here = 1e-9 * joints.last().copied().unwrap_or(0.0).max(1.0);
    for w in resolved.windows(2) {
        match *w {
            [(a, ra, from), (b, rb, to)]
                if from != to && b - a <= here && (rb - ra).abs() > 1e-9 =>
            {
                return Err(RibbonRefused::Conflicting { hold: to });
            }
            _ => {}
        }
    }
    let twists = resolved
        .windows(2)
        .filter_map(|w| match *w {
            [(a, ra, from), (b, rb, to)] if from != to && b - a > here => Some(Twist {
                from,
                to,
                angle: rb - ra,
                length: b - a,
            }),
            _ => None,
        })
        .collect();
    let mut lay = Lay {
        path: path.to_vec(),
        joints,
        frames,
        pins: resolved.iter().map(|&(at, roll, _)| (at, roll)).collect(),
        bends: Vec::new(),
        twists,
    };
    lay.bends = lay.arc_bends()?;
    Ok(lay)
}

impl Lay {
    /// The path's length, mm.
    #[must_use]
    pub fn length(&self) -> f64 {
        self.joints.last().copied().unwrap_or(0.0)
    }

    /// The roll `at` mm along the path: linear between pins, held before the first and after the
    /// last.
    fn roll(&self, at: f64) -> f64 {
        let Some(&(first_at, first)) = self.pins.first() else {
            return 0.0;
        };
        if at <= first_at {
            return first;
        }
        for w in self.pins.windows(2) {
            match *w {
                [(a, ra), (b, rb)] if at <= b => {
                    return if b > a {
                        ra + (rb - ra) * (at - a) / (b - a)
                    } else {
                        rb
                    };
                }
                _ => {}
            }
        }
        self.pins.last().map_or(first, |&(_, r)| r)
    }

    /// Whether the ribbon twists anywhere (by more than 1e-9 rad).
    #[must_use]
    pub fn twisted(&self) -> bool {
        self.twists.iter().any(|t| t.angle.abs() > 1e-9)
    }

    /// Span `span`'s ends along the path, mm.
    fn span_ends(&self, span: usize) -> Option<(f64, f64)> {
        Some((*self.joints.get(span)?, *self.joints.get(span + 1)?))
    }

    /// The ribbon's frame a fraction `f` along span `span`.
    #[must_use]
    pub fn station(&self, span: usize, f: f64) -> Option<Station> {
        let (point, tangent, u) = frame_at(&self.path, &self.frames, span, f)?;
        let (from, to) = self.span_ends(span)?;
        let at = from + (to - from) * f.clamp(0.0, 1.0);
        let (s, c) = crate::det::sin_cos(self.roll(at));
        let normal = unit3(u * c + cross3(tangent, u) * s)?;
        Some(Station {
            at,
            point,
            tangent,
            normal,
            width: cross3(normal, tangent),
        })
    }

    /// The ribbon's frame `at` mm along the path (held to the path's ends).
    #[must_use]
    pub fn station_at(&self, at: f64) -> Option<Station> {
        let last = self.path.len().checked_sub(1)?;
        let span = self
            .joints
            .iter()
            .skip(1)
            .position(|&end| at <= end)
            .unwrap_or(last)
            .min(last);
        let (from, to) = self.span_ends(span)?;
        self.station(
            span,
            if to > from {
                (at - from) / (to - from)
            } else {
                0.0
            },
        )
    }

    /// Stations along the path for a body whose section is carried between them by the path's
    /// rotation-minimising frame: at both ends and wherever the roll is held, and between those
    /// as many more, evenly spaced, as keep the roll's change between neighbours at most `step`
    /// radians and their distance at most `spacing` mm (each above 0). A loft that interpolates
    /// its sections as one smooth law bends a held stretch towards the twist beside it when the
    /// stretch is spanned by few sections; evenly spaced ones keep that within the law's local
    /// overshoot.
    #[must_use]
    pub fn stations(&self, step: f64, spacing: f64) -> Option<Vec<Station>> {
        if !(step > 0.0 && step.is_finite() && spacing > 0.0 && spacing.is_finite()) {
            return None;
        }
        let length = self.length();
        let mut marks: Vec<f64> = vec![0.0];
        marks.extend(
            self.pins
                .iter()
                .map(|&(at, _)| at)
                .filter(|&at| at > 0.0 && at < length),
        );
        marks.push(length);
        marks.dedup_by(|b, a| (*b - *a).abs() <= 1e-9 * length.max(1.0));
        let mut out = Vec::new();
        for w in marks.windows(2) {
            let [a, b] = *w else { continue };
            let turned = (self.roll(b) - self.roll(a)).abs() / step;
            let pieces = turned.max((b - a) / spacing).ceil().clamp(1.0, 1e6) as usize;
            for k in 0..pieces {
                out.push(self.station_at(a + (b - a) * k as f64 / pieces as f64)?);
            }
        }
        out.push(self.station_at(length)?);
        Some(out)
    }

    /// How each arc bends the ribbon: the most its face normal leans from the bend's plane, read
    /// at the arc's ends and wherever the roll passes square to the bend between them (the roll
    /// is linear along an arc, and the flat roll is constant on it).
    fn arc_bends(&self) -> Result<Vec<ArcBend>, RibbonRefused> {
        let mut out = Vec::new();
        for (span, seg) in self.path.iter().enumerate() {
            let PathSpan::Arc { a, center, .. } = *seg else {
                continue;
            };
            let (point, tangent, u) =
                frame_at(&self.path, &self.frames, span, 0.5).ok_or(RibbonRefused::Invalid)?;
            let flat = roll_of(center - point, tangent, u).ok_or(RibbonRefused::Invalid)?;
            // The lean from the bend's plane: the roll's distance from the flat one, modulo a
            // half turn.
            let lean = |roll: f64| {
                let d = (roll - flat).rem_euclid(PI);
                d.min(PI - d)
            };
            let (from, to) = self.span_ends(span).ok_or(RibbonRefused::Invalid)?;
            let (r0, r1) = (self.roll(from), self.roll(to));
            let mut edgewise = lean(r0).max(lean(r1));
            // The roll passes square to the bend (flat ± π/2 + kπ) between the ends.
            let (lo, hi) = (r0.min(r1), r0.max(r1));
            let first = ((lo - flat - FRAC_PI_2) / PI).ceil();
            if flat + FRAC_PI_2 + first * PI <= hi {
                edgewise = FRAC_PI_2;
            }
            out.push(ArcBend {
                span,
                radius: len3(a - center),
                edgewise,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::f64::consts::FRAC_1_SQRT_2;

    const R: f64 = 5.0;

    /// 20 mm along +X, a quarter turn of radius [`R`] about Z to +Y, and 20 mm along +Y.
    fn corner() -> Vec<PathSpan> {
        let a = Vec3::new(20.0, 0.0, 0.0);
        let center = Vec3::new(20.0, R, 0.0);
        let end = Vec3::new(20.0 + R, R, 0.0);
        vec![
            PathSpan::Line {
                a: Vec3::ZERO,
                b: a,
            },
            PathSpan::Arc {
                a,
                center,
                axis: Vec3::Z,
                angle: FRAC_PI_2,
            },
            PathSpan::Line {
                a: end,
                b: end + Vec3::new(0.0, 20.0, 0.0),
            },
        ]
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn a_ribbon_takes_a_corner_flat_when_its_face_looks_into_the_bend() {
        // The bend turns in XY: a face normal in XY (square to Z) bends the ribbon over its face.
        let path = corner();
        let lay = lay(
            &path,
            &[
                Hold::Joint {
                    span: 0,
                    normal: Vec3::Y,
                },
                Hold::Arc {
                    span: 1,
                    normal: None,
                },
            ],
        )
        .unwrap();
        assert_eq!(lay.bends.len(), 1);
        assert!(close(lay.bends[0].edgewise, 0.0), "{:?}", lay.bends);
        assert!(close(lay.bends[0].radius, R));
        assert!(!lay.twisted(), "{:?}", lay.twists);
        // Along the last straight the face looks back along -X, its width along Z.
        let end = lay.station(2, 1.0).unwrap();
        assert!(close(end.normal.x.abs(), 1.0), "{end:?}");
        assert!(close(end.width.z.abs(), 1.0), "{end:?}");
    }

    #[test]
    fn a_ribbon_standing_on_its_edge_through_a_corner_bends_edgewise() {
        let path = corner();
        let on_edge = lay(
            &path,
            &[
                Hold::Joint {
                    span: 0,
                    normal: Vec3::Z,
                },
                Hold::Arc {
                    span: 1,
                    normal: Some(Vec3::Z),
                },
            ],
        )
        .unwrap();
        assert!(
            close(on_edge.bends[0].edgewise, FRAC_PI_2),
            "{:?}",
            on_edge.bends
        );
        // Held halfway between Z and the bend's inward direction, it leans by 45°.
        let inward = Vec3::new(-FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0);
        let leaning = lay(
            &path,
            &[Hold::Arc {
                span: 1,
                normal: Some(Vec3::Z + inward),
            }],
        )
        .unwrap();
        assert!(
            close(leaning.bends[0].edgewise, PI / 4.0),
            "{:?}",
            leaning.bends
        );
    }

    #[test]
    fn twist_between_two_held_normals_is_spread_evenly() {
        let path = vec![PathSpan::Line {
            a: Vec3::ZERO,
            b: Vec3::new(40.0, 0.0, 0.0),
        }];
        let lay = lay(
            &path,
            &[
                Hold::Joint {
                    span: 0,
                    normal: Vec3::Z,
                },
                Hold::Joint {
                    span: 1,
                    normal: Vec3::Y,
                },
            ],
        )
        .unwrap();
        assert_eq!(lay.twists.len(), 1);
        let twist = lay.twists[0];
        assert!(
            close(twist.angle.abs(), FRAC_PI_2) && close(twist.length, 40.0),
            "{twist:?}"
        );
        // A quarter of the way, the face has turned a quarter of the twist.
        let quarter = lay.station(0, 0.25).unwrap();
        let turned = PI / 8.0;
        assert!(
            close(quarter.normal.z, crate::det::cos(turned))
                && close(quarter.normal.y.abs(), crate::det::sin(turned)),
            "{quarter:?}"
        );
        // 10° stations: 9 pieces and both ends.
        assert_eq!(lay.stations(PI / 18.0, 100.0).unwrap().len(), 10);
        // At most 2 mm apart: 20 pieces.
        assert_eq!(lay.stations(PI / 18.0, 2.0).unwrap().len(), 21);
    }

    /// A quarter circle turning the negative way about +Z from +X, then a line along -X: the
    /// same path as the arc turning the positive way about -Z. Both lay alike, the joint read in
    /// the direction of travel.
    #[test]
    fn an_arc_turning_the_negative_way_lays_as_its_mirror_axis_does() {
        let end = Vec3::new(0.0, -1.0, 0.0) * R;
        let line = PathSpan::Line {
            a: end,
            b: end + Vec3::new(-20.0, 0.0, 0.0),
        };
        let hold = [Hold::Joint {
            span: 0,
            normal: Vec3::Z,
        }];
        let start = Vec3::new(R, 0.0, 0.0);
        let negative = [
            PathSpan::Arc {
                a: start,
                center: Vec3::ZERO,
                axis: Vec3::Z,
                angle: -FRAC_PI_2,
            },
            line,
        ];
        let mirrored = [
            PathSpan::Arc {
                a: start,
                center: Vec3::ZERO,
                axis: Vec3::Z * -1.0,
                angle: FRAC_PI_2,
            },
            line,
        ];
        let (a, b) = (
            lay(&negative, &hold).unwrap(),
            lay(&mirrored, &hold).unwrap(),
        );
        let (sa, sb) = (a.station(1, 1.0).unwrap(), b.station(1, 1.0).unwrap());
        assert!(len3(sa.normal - sb.normal) < 1e-9, "{sa:?} {sb:?}");
        assert!(close(sa.tangent.x, -1.0), "{sa:?}");
    }

    /// Two holds at one place: agreeing ones lay with no twist, disagreeing ones are refused.
    #[test]
    fn holds_at_one_place_must_agree() {
        let path = [PathSpan::Line {
            a: Vec3::ZERO,
            b: Vec3::new(40.0, 0.0, 0.0),
        }];
        let at = |normal| Hold::Joint { span: 0, normal };
        let end = Hold::Joint {
            span: 1,
            normal: Vec3::Y,
        };
        assert_eq!(
            lay(&path, &[at(Vec3::Z), at(Vec3::Y), end]),
            Err(RibbonRefused::Conflicting { hold: 1 })
        );
        let agreeing = lay(&path, &[at(Vec3::Z), at(Vec3::Z * 2.0), end]).unwrap();
        assert_eq!(agreeing.twists.len(), 1, "{:?}", agreeing.twists);
    }

    #[test]
    fn a_ribbon_needs_a_hold_and_a_normal_across_the_path() {
        let path = corner();
        assert_eq!(lay(&path, &[]), Err(RibbonRefused::Unheld));
        assert_eq!(
            lay(
                &path,
                &[Hold::Joint {
                    span: 0,
                    normal: Vec3::X
                }]
            ),
            Err(RibbonRefused::AlongPath { hold: 0 })
        );
        assert_eq!(
            lay(
                &path,
                &[Hold::Arc {
                    span: 0,
                    normal: None
                }]
            ),
            Err(RibbonRefused::Invalid)
        );
        assert_eq!(
            lay(
                &[],
                &[Hold::Joint {
                    span: 0,
                    normal: Vec3::Z
                }]
            ),
            Err(RibbonRefused::Invalid)
        );
    }
}
