//! Rigid links joined by pins and slots: how many independent inputs a planar linkage has, and how
//! a part with pins of its own takes a link's place.

use cad_values::Vec2;

use crate::affine::{Matrix, apply_point, frame_axes, match_frames};
use crate::vector::{add, clamped_acos, cross, dot, length_and_unit, scaled, sub};

/// Links and ties [`freedoms`] takes at most: its work grows with the cube of them.
pub const MAX_TIES: usize = 256;

/// Two links tied at a point of the plane. `None` is the ground, which does not move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tie {
    /// The first link, by its number from 0.
    pub a: Option<usize>,
    /// The second link.
    pub b: Option<usize>,
    /// Where they are tied.
    pub at: Vec2,
    /// `None`: a pin. A direction: `b`'s point slides along it on `a`, and turns there.
    pub along: Option<Vec2>,
}

/// How a planar linkage can still move where it stands ([`freedoms`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Freedoms {
    /// Its independent inputs.
    pub count: usize,
    /// Ties whose turn (`false`) or slide (`true`), held one after the other in the ties' order,
    /// take up every input: driving these drives the linkage.
    pub inputs: Vec<(usize, bool)>,
}

/// Rows of a linear system, kept as an orthonormal basis: whether another row adds to them.
struct Rows(Vec<Vec<f64>>);

impl Rows {
    /// What is left of a unit row in the basis' span is rounding: a fraction of this.
    const DEPENDENT: f64 = 1e-9;

    /// Take `row`: how much of it the rows before do not say, 1 for all of it. 0 when they say it
    /// already; it is not taken then.
    fn add(&mut self, mut row: Vec<f64>) -> f64 {
        let size = |row: &[f64]| row.iter().map(|x| x * x).sum::<f64>().sqrt();
        let whole = size(&row);
        if !(whole.is_finite() && whole > 0.0) {
            return 0.0;
        }
        for x in &mut row {
            *x /= whole;
        }
        // Twice: one pass leaves the rounding of a nearly dependent row.
        for _ in 0..2 {
            for base in &self.0 {
                let along: f64 = row.iter().zip(base).map(|(x, y)| x * y).sum();
                row.iter_mut().zip(base).for_each(|(x, y)| *x -= along * y);
            }
        }
        let left = size(&row);
        if left <= Self::DEPENDENT {
            return 0.0;
        }
        for x in &mut row {
            *x /= left;
        }
        self.0.push(row);
        left
    }
}

/// The conditions `ties` set on the velocities of `links` links (three motions each).
struct Velocities {
    links: usize,
    /// The ties' middle and how far they reach from it: lengths are in units of the linkage's
    /// size, so turns and travels weigh alike.
    middle: Vec2,
    size: f64,
}

impl Velocities {
    fn of(links: usize, ties: &[Tie]) -> Option<Velocities> {
        if links > MAX_TIES || ties.len() > MAX_TIES {
            return None;
        }
        let mut middle = Vec2::new(0.0, 0.0);
        for t in ties {
            let known = |link: Option<usize>| link.is_none_or(|k| k < links);
            if !(known(t.a) && known(t.b) && t.at.x.is_finite() && t.at.y.is_finite()) {
                return None;
            }
            middle = Vec2::new(
                middle.x + t.at.x / ties.len() as f64,
                middle.y + t.at.y / ties.len() as f64,
            );
        }
        let size = ties
            .iter()
            .map(|t| (t.at.x - middle.x).abs().max((t.at.y - middle.y).abs()))
            .fold(0.0, f64::max);
        let size = if size > 0.0 { size } else { 1.0 };
        Some(Velocities {
            links,
            middle,
            size,
        })
    }

    /// How fast `b` moves past `a` at the tie, along `d` and (`turn`) about the point.
    fn row(&self, t: &Tie, d: Vec2, turn: f64) -> Vec<f64> {
        let mut row = vec![0.0; 3 * self.links];
        let (x, y) = (
            (t.at.x - self.middle.x) / self.size,
            (t.at.y - self.middle.y) / self.size,
        );
        for (link, sign) in [(t.a, -1.0), (t.b, 1.0)] {
            let Some(at) = link.and_then(|k| row.get_mut(3 * k..3 * k + 3)) else {
                continue;
            };
            for (value, term) in at.iter_mut().zip([d.x, d.y, d.y * x - d.x * y + turn]) {
                *value += sign * term;
            }
        }
        row
    }

    /// The rows that keep a tie together, two for a pin and one for a slot.
    fn kept(&self, t: &Tie) -> Option<Vec<Vec<f64>>> {
        Some(match t.along {
            None => vec![
                self.row(t, Vec2::new(1.0, 0.0), 0.0),
                self.row(t, Vec2::new(0.0, 1.0), 0.0),
            ],
            Some(d) => {
                let d = direction(d)?;
                vec![self.row(t, Vec2::new(-d.y, d.x), 0.0)]
            }
        })
    }

    /// The row of a tie's turn, or of its slide.
    fn moved(&self, t: &Tie, slides: bool) -> Option<Vec<f64>> {
        if slides {
            return Some(self.row(t, direction(t.along?)?, 0.0));
        }
        Some(self.row(t, Vec2::new(0.0, 0.0), 1.0))
    }
}

/// The unit direction of a slot, `None` for one without a direction.
fn direction(d: Vec2) -> Option<Vec2> {
    let (_, d) = length_and_unit([d.x, d.y, 0.0])?;
    Some(Vec2::new(d[0], d[1]))
}

/// The independent inputs of `links` rigid links in a plane, tied by `ties`, where they stand:
/// three motions for each link, less the independent conditions the ties set on their velocities.
/// `None` for a link number past `links`, a value that is not finite, a slot without a direction,
/// or more than [`MAX_TIES`] links or ties.
///
/// At a dead point (a crank and its rod in line) the linkage is momentarily freer than elsewhere,
/// and the count says so.
#[must_use]
pub fn freedoms(links: usize, ties: &[Tie]) -> Option<Freedoms> {
    let velocities = Velocities::of(links, ties)?;
    let mut rows = Rows(Vec::new());
    for t in ties {
        for row in velocities.kept(t)? {
            rows.add(row);
        }
    }
    let count = (3 * links).checked_sub(rows.0.len())?;
    let mut inputs = Vec::new();
    for (k, t) in ties.iter().enumerate() {
        for slides in [false, true] {
            if inputs.len() < count
                && (!slides || t.along.is_some())
                && rows.add(velocities.moved(t, slides)?) > 0.0
            {
                inputs.push((k, slides));
            }
        }
    }
    Some(Freedoms { count, inputs })
}

/// How far a planar linkage is from a dead point with its inputs `held` (a tie's turn, or with
/// `true` its slide): 1 at most, and 0 where links are in line so that it can go on in more than
/// one way from there. It is the part of each condition that the ones before do not say,
/// multiplied. `None` as [`freedoms`], and for an input that is not a tie's.
///
/// A linkage with a condition too many (a third arm on a parallelogram) has 0 everywhere, though
/// it moves: nothing is told of it.
#[must_use]
pub fn steadiness(links: usize, ties: &[Tie], held: &[(usize, bool)]) -> Option<f64> {
    let velocities = Velocities::of(links, ties)?;
    let mut rows = Rows(Vec::new());
    let mut left = 1.0;
    for t in ties {
        for row in velocities.kept(t)? {
            left *= rows.add(row);
        }
    }
    for (k, slides) in held {
        left *= rows.add(velocities.moved(ties.get(*k)?, *slides)?);
    }
    Some(left)
}

/// One pin of a part that takes a link's place, against the link's ([`fit_pins`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PinFit {
    /// How far the part's pin is from the link's, once placed.
    pub gap: f64,
    /// How far of that is along the link's pin axis.
    pub step: f64,
    /// The angle between the two pins' axes, 0 to π.
    pub lean: f64,
    /// The direction in the part that stands as the x of the link's pin frame does.
    pub x: [f64; 3],
    /// Where the part's pin comes to.
    pub at: [f64; 3],
    /// Which way its axis points there, a unit direction.
    pub axis: [f64; 3],
}

/// A part in a link's place ([`fit_pins`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    /// The distance between the link's first two pin axes.
    pub link_span: f64,
    /// The same distance on the part.
    pub part_span: f64,
    /// The part's placement: its first pin on the link's, its axis the same way, its second
    /// pin in the direction of the link's.
    pub placement: Matrix,
    /// Every pin, in the order given.
    pub pins: Vec<PinFit>,
}

/// A frame's x, y, z and origin.
fn parts(m: &Matrix) -> [[f64; 3]; 4] {
    m.map(|[x, y, z, _]| [x, y, z])
}

/// The frame of a flat link: on `from`, z along `normal`, x toward `to`; and the distance from
/// `from` to the axis through `to`. `None` when `to` is over `from` (nearer than `1e-6`).
#[must_use]
pub fn link_frame(from: [f64; 3], to: [f64; 3], normal: [f64; 3]) -> Option<(Matrix, f64)> {
    let on = |[x, y, z]: [f64; 3]| {
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [normal[0], normal[1], normal[2], 0.0],
            [x, y, z, 1.0],
        ]
    };
    span_frame(&on(from), &on(to))
}

/// A pin's frame with its axis taken the other way, its x kept.
#[must_use]
pub fn axis_reversed([x, y, z, at]: &Matrix) -> Matrix {
    [*x, y.map(|v| -v), z.map(|v| -v), *at]
}

/// The frame on the pin `first` with x toward the pin `second`, and the distance between their
/// axes. `None` when they share one axis (nearer than `1e-6`): the part could turn about it.
fn span_frame(first: &Matrix, second: &Matrix) -> Option<(Matrix, f64)> {
    let [_, _, z, from] = parts(first);
    let [_, _, _, to] = parts(second);
    let (_, z) = length_and_unit(z)?;
    let across = sub(to, from);
    let across = sub(across, scaled(z, dot(across, z)));
    let (span, x) = length_and_unit(across).filter(|(span, _)| *span > 1e-6)?;
    let y = cross(z, x);
    let row = |v: [f64; 3], w: f64| [v[0], v[1], v[2], w];
    Some((
        [row(x, 0.0), row(y, 0.0), row(z, 0.0), row(from, 1.0)],
        span,
    ))
}

/// Put a part in a link's place by their pin frames, z along each pin's axis: `link` in the world,
/// `part` in the part, in the same order. The part's first pin comes onto the link's, its second
/// one as near the link's as the part's own length lets it. `None` without two pins on two axes on
/// both, with a different number of pins, or with a value that is not finite.
#[must_use]
pub fn fit_pins(link: &[Matrix], part: &[Matrix]) -> Option<Fit> {
    let ([first, second, ..], [own_first, own_second, ..]) = (link, part) else {
        return None;
    };
    if link.len() != part.len() {
        return None;
    }
    let (to, link_span) = span_frame(first, second)?;
    let (from, part_span) = span_frame(own_first, own_second)?;
    let placement = match_frames(&from, &to, true, 0.0, [true; 6]).ok()?;
    let turned = |v: [f64; 3]| {
        let [x, y, z, _] = parts(&placement);
        add(add(scaled(x, v[0]), scaled(y, v[1])), scaled(z, v[2]))
    };
    let pins = link
        .iter()
        .zip(part)
        .map(|(link, part)| {
            let [x, _, z, at] = parts(link);
            let [_, _, own_z, own_at] = parts(part);
            let (_, z) = length_and_unit(z)?;
            let (_, axis) = length_and_unit(turned(own_z))?;
            let placed = apply_point(&placement, own_at);
            let off = sub(placed, at);
            // Back into the part, square to its own pin: a rotation's inverse is its transpose.
            let back = parts(&placement);
            let x = [back[0], back[1], back[2]].map(|row| dot(row, x));
            let (_, own_axis) = length_and_unit(own_z)?;
            let [_, x] = frame_axes(own_axis, x)?;
            Some(PinFit {
                gap: length_and_unit(off).map_or(0.0, |(d, _)| d),
                step: dot(off, z),
                lean: clamped_acos(dot(z, axis)),
                x,
                at: placed,
                axis,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Fit {
        link_span,
        part_span,
        placement,
        pins,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::affine::{IDENTITY, concat, rotation, translation};
    use crate::det::DetMath;

    fn pin(a: Option<usize>, b: Option<usize>, x: f64, y: f64) -> Tie {
        Tie {
            a,
            b,
            at: Vec2::new(x, y),
            along: None,
        }
    }

    fn at(x: f64, y: f64) -> Matrix {
        translation([x, y, 0.0]).unwrap()
    }

    /// A four-bar has 3 · 3 − 4 · 2 = 1 input, its first pin. The same links without the last pin
    /// are an open chain of three: 3 · 3 − 3 · 2 = 3. A fifth link and pin add one.
    #[test]
    fn a_four_bar_has_one_input_and_an_open_chain_one_for_each_pin() {
        let four = [
            pin(None, Some(0), 0.0, 0.0),
            pin(Some(0), Some(1), 0.0, 20.0),
            pin(Some(1), Some(2), 60.0, 20.0),
            pin(Some(2), None, 60.0, 0.0),
        ];
        let f = freedoms(3, &four).unwrap();
        assert_eq!((f.count, f.inputs), (1, vec![(0, false)]));
        let f = freedoms(3, &four[..3]).unwrap();
        assert_eq!(
            (f.count, f.inputs),
            (3, vec![(0, false), (1, false), (2, false)])
        );
        // A link no pin holds moves three ways, and no tie drives it.
        let f = freedoms(4, &four).unwrap();
        assert_eq!((f.count, f.inputs), (4, vec![(0, false)]));
        // Three links in a triangle on two ground pins do not move.
        let truss = [
            pin(None, Some(0), 0.0, 0.0),
            pin(Some(0), Some(1), 30.0, 20.0),
            pin(Some(1), None, 60.0, 0.0),
        ];
        assert_eq!(freedoms(2, &truss).unwrap().count, 0);
    }

    /// A slider-crank: crank and rod, three pins of which one slides on the ground.
    /// 2 · 3 − 2 · 2 − 1 = 1 input. A block free on its line and to turn has two.
    #[test]
    fn a_slot_leaves_a_turn_and_a_slide() {
        let slot = |b: usize, x: f64| Tie {
            along: Some(Vec2::new(2.0, 0.0)),
            ..pin(None, Some(b), x, 0.0)
        };
        let ties = [
            pin(None, Some(0), 0.0, 0.0),
            pin(Some(0), Some(1), 0.0, 20.0),
            slot(1, 50.0),
        ];
        assert_eq!(
            freedoms(2, &ties).unwrap(),
            Freedoms {
                count: 1,
                inputs: vec![(0, false)]
            }
        );
        assert_eq!(
            freedoms(1, &[slot(0, 50.0)]).unwrap(),
            Freedoms {
                count: 2,
                inputs: vec![(0, false), (0, true)]
            }
        );
    }

    /// The parallelogram with its first arm held: steady with the arms up, at a dead point with
    /// all pins in line (arms level), steady again past it on either branch: the second arm turned
    /// with the first, or back. Without the arm held it is one input short everywhere.
    #[test]
    fn a_linkage_in_line_is_at_a_dead_point() {
        let bars = |first: f64, second: f64| {
            let tip = |x: f64, angle: f64| {
                let a = angle.to_radians();
                (x - 20.0 * a.det_sin(), 20.0 * a.det_cos())
            };
            let ((ax, ay), (bx, by)) = (tip(0.0, first), tip(60.0, second));
            [
                pin(None, Some(0), 0.0, 0.0),
                pin(Some(0), Some(1), ax, ay),
                pin(Some(1), Some(2), bx, by),
                pin(Some(2), None, 60.0, 0.0),
            ]
        };
        let held = |first, second| steadiness(3, &bars(first, second), &[(0, false)]).unwrap();
        let up = held(0.0, 0.0);
        assert!(up > 1e-3 && up <= 1.0, "{up}");
        assert!(held(90.0, 90.0) < 1e-6 * up);
        assert!(held(89.0, 89.0) > 1e-3 * up && held(80.0, 80.0) > held(89.0, 89.0));
        assert!(held(100.0, 100.0) > 1e-2 * up);
        assert!(steadiness(3, &bars(0.0, 0.0), &[(4, false)]).is_none());
        // A pin does not slide.
        assert!(steadiness(3, &bars(0.0, 0.0), &[(0, true)]).is_none());
        // A second coupler between the same arms is a condition too many: nothing is told.
        let mut braced = bars(0.0, 0.0).to_vec();
        braced.push(pin(Some(0), Some(3), 0.0, 10.0));
        braced.push(pin(Some(3), Some(2), 60.0, 10.0));
        assert_eq!(steadiness(4, &braced, &[(0, false)]), Some(0.0));
    }

    #[test]
    fn hostile_ties_are_refused() {
        assert!(freedoms(1, &[pin(None, Some(1), 0.0, 0.0)]).is_none());
        assert!(freedoms(1, &[pin(None, Some(0), f64::NAN, 0.0)]).is_none());
        let slot = Tie {
            along: Some(Vec2::new(0.0, 0.0)),
            ..pin(None, Some(0), 0.0, 0.0)
        };
        assert!(freedoms(1, &[slot]).is_none());
        assert!(freedoms(MAX_TIES + 1, &[]).is_none());
        assert_eq!(freedoms(0, &[]).unwrap().count, 0);
    }

    /// A rod drawn along Y with its pins 60 apart takes the place of a link along X that is 60
    /// long: it is turned by −90° and every pin meets. One 59 long misses the second by 1.
    #[test]
    fn a_part_is_laid_on_the_links_pins() {
        let link = [at(0.0, 20.0), at(60.0, 20.0)];
        for (length, gap) in [(60.0, 0.0), (59.0, 1.0)] {
            let fit = fit_pins(&link, &[at(5.0, 5.0), at(5.0, 5.0 + length)]).unwrap();
            assert!((fit.link_span - 60.0).abs() < 1e-12 && (fit.part_span - length).abs() < 1e-12);
            assert!(fit.pins[0].gap < 1e-12, "{fit:?}");
            assert!((fit.pins[1].gap - gap).abs() < 1e-12, "{fit:?}");
            assert!(
                fit.pins
                    .iter()
                    .all(|p| p.lean < 1e-7 && p.step.abs() < 1e-12)
            );
            // The world's X, the link's frame x, is the rod's Y.
            assert!(
                fit.pins.iter().all(|p| (p.x[1] - 1.0).abs() < 1e-12),
                "{fit:?}"
            );
            let [x, y, z] = apply_point(&fit.placement, [5.0, 5.0 + length, 0.0]);
            assert!((x - length).abs() < 1e-12 && (y - 20.0).abs() < 1e-12 && z.abs() < 1e-12);
        }
    }

    /// A pin whose axis points the other way, one square to the first and one 5 further along the
    /// axis are told by their angle and their step.
    #[test]
    fn a_turned_axis_and_a_step_are_told() {
        let link = [at(0.0, 0.0), at(60.0, 0.0)];
        let turned = |angle: f64| {
            let turn = rotation([0.0; 3], [1.0, 0.0, 0.0], angle).unwrap();
            concat(&turn, &at(60.0, 0.0))
        };
        for angle in [std::f64::consts::PI, std::f64::consts::FRAC_PI_2] {
            let fit = fit_pins(&link, &[IDENTITY, turned(angle)]).unwrap();
            assert!((fit.pins[1].lean - angle).abs() < 1e-7, "{fit:?}");
            assert!(fit.pins[1].gap < 1e-12, "{fit:?}");
        }
        let fit = fit_pins(&link, &[IDENTITY, translation([60.0, 0.0, 5.0]).unwrap()]).unwrap();
        assert!((fit.part_span - 60.0).abs() < 1e-12, "{fit:?}");
        assert!((fit.pins[1].step - 5.0).abs() < 1e-12 && (fit.pins[1].gap - 5.0).abs() < 1e-12);
        // Two pins on one axis leave the part free to turn; a pin too few matches nothing.
        let over = translation([0.0, 0.0, 5.0]).unwrap();
        assert!(fit_pins(&link, &[IDENTITY, over]).is_none());
        assert!(fit_pins(&link, &[IDENTITY]).is_none());
        assert!(fit_pins(&link, &[IDENTITY, IDENTITY, IDENTITY]).is_none());
        let mut broken = IDENTITY;
        broken[3][0] = f64::NAN;
        assert!(fit_pins(&link, &[broken, at(60.0, 0.0)]).is_none());
    }
}
