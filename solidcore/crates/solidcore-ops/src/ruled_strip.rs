//! A ruled strip along a chain of edges, for an application's law extension (Surface › Extend,
//! law mode): the kernel's checks of its angle, folding, closeness and copies of a face
//! ([`solidcore::surface::ruled_strip`]), and the sequence that finds how long a strip up to a
//! target is ([`up_to_target`]). Ops converts the arrays and runs the attempts the application
//! builds; the kernel computes.

use solidcore::surface::ruled_strip as kernel;
use solidcore::Vec3;
use solidcore_convert::{record_vec3, vec3};
use solidcore_record::Vec3 as Point;

use crate::eval_surface::ExactSurface;

pub use solidcore::surface::ruled_strip::{Look, ANGLE_LIMIT, MAX_HALVINGS};

fn vec(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

/// The angle from the surface's normal a ruled surface takes for a law extension at `angle` to
/// the surface (0: tangent), `None` past `±`[`ANGLE_LIMIT`] or not finite
/// ([`kernel::ruling_angle`]).
#[must_use]
pub fn ruling_angle(angle: f64) -> Option<f64> {
    kernel::ruling_angle(angle)
}

/// How near its rulings' ends the far edge of a law strip `length` long, on a body of `size`,
/// must pass ([`kernel::far_tolerance`]).
#[must_use]
pub fn far_tolerance(size: f64, length: f64) -> f64 {
    kernel::far_tolerance(size, length)
}

/// Whether a strip folds anywhere along it, `at(f)` giving its edge's and its far edge's
/// tangents at the parameter `f` from 0 to 1 ([`kernel::strip_folds`]). `None` where `at`
/// cannot evaluate one.
pub fn strip_folds(mut at: impl FnMut(f64) -> Option<([f64; 3], [f64; 3])>) -> Option<bool> {
    kernel::strip_folds(|f| at(f).map(|(a, b)| (vec(a), vec(b))))
}

/// Whether the edge of a flat strip with all its rulings along `direction` turns back by more than
/// `tol`, so that the strip lies on itself from there on ([`kernel::turns_back`]): the edge the
/// B-spline on `knots` with homogeneous control points `ctrl` over `range`. `None` where it is not
/// a valid one.
#[must_use]
pub fn turns_back(
    knots: &[f64],
    ctrl: &[[f64; 4]],
    range: [f64; 2],
    direction: [f64; 3],
    tol: f64,
) -> Option<bool> {
    kernel::turns_back(knots, ctrl, range, vec(direction), tol)
}

/// Whether a strip along `direction` off the edge with homogeneous control points `ctrl` is flat
/// within `tol` ([`kernel::is_flat`]). `None` for no points, or a direction of no length.
#[must_use]
pub fn is_flat(ctrl: &[[f64; 4]], direction: [f64; 3], tol: f64) -> Option<bool> {
    kernel::is_flat(ctrl, vec(direction), tol)
}

/// Whether a strip along `direction`, not a flat one, turns back over itself: whether its edge, the spline on
/// `knots` with homogeneous control points `ctrl`, reverses as seen along the direction
/// ([`kernel::turns_past`]). `None` for an edge that is no positive-weight spline, or a direction
/// of no length.
#[must_use]
pub fn turns_past(knots: &[f64], ctrl: &[[f64; 4]], direction: [f64; 3]) -> Option<bool> {
    kernel::turns_past(knots, ctrl, vec(direction))
}

/// What [`passes_over_itself`] found ([`kernel::Passes`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Passes {
    /// Two points of the edge for each place, the one the strip starts lower at first.
    pub places: Vec<[[f64; 3]; 2]>,
    /// Whether the search came to its end. Where not, there may be more places than these.
    pub settled: bool,
}

/// Where a strip along `direction`, `length` long, off the edge with homogeneous control points
/// `ctrl` on `knots` crosses or covers itself within `tol`: at most `most` pairs of points of the
/// edge, the one the strip starts lower at first ([`kernel::passes_over_itself`]). `None` for an
/// edge that is no positive-weight spline, a direction of no length, or a length or tolerance that
/// is not positive.
#[must_use]
pub fn passes_over_itself(
    knots: &[f64],
    ctrl: &[[f64; 4]],
    direction: [f64; 3],
    length: f64,
    tol: f64,
    most: usize,
) -> Option<Passes> {
    let found = kernel::passes_over_itself(knots, ctrl, vec(direction), length, tol, most)?;
    let places = found.places.into_iter();
    Some(Passes {
        places: places.map(|pair| pair.map(Vec3::to_array)).collect(),
        settled: found.settled,
    })
}

/// The point just below `high`, clear of it, where a strip that starts at `low` is if it reaches
/// `high` ([`kernel::below_the_return`]): two places [`passes_over_itself`] gives. `None` where they
/// are too near each other to tell.
#[must_use]
pub fn below_the_return([low, high]: [[f64; 3]; 2], tol: f64) -> Option<[f64; 3]> {
    kernel::below_the_return([vec(low), vec(high)], tol).map(Vec3::to_array)
}

/// Whether a far edge strays more than `tol` from its rulings' ends, `at(f)` giving the far
/// edge's point and the ruling's end at the parameter `f` from 0 to 1 ([`kernel::strays`]).
/// `None` where `at` cannot evaluate one. Measured at sample parameters only, not bounded
/// between them: what is guaranteed is in [`kernel::strays`].
pub fn strays(tol: f64, mut at: impl FnMut(f64) -> Option<([f64; 3], [f64; 3])>) -> Option<bool> {
    kernel::strays(tol, |f| at(f).map(|(a, b)| (vec(a), vec(b))))
}

/// Whether a straight strip's corners leave no more than `eps` of it along its edge's direction
/// ([`kernel::cut_away`]).
#[must_use]
pub fn cut_away(step: [f64; 3], direction: [f64; 3], eps: f64) -> bool {
    kernel::cut_away(vec(step), vec(direction), eps)
}

/// Whether a strip `length` long still lies within `tol` of a face at its far edge, read at a
/// point of it `off` the face and `out` from the point `start` of its edge, `foot` the face's
/// point nearest `start` ([`kernel::stays_along`]).
#[must_use]
pub fn stays_along(
    [off, out]: [f64; 2],
    start: Point,
    foot: Option<Point>,
    length: f64,
    tol: f64,
) -> bool {
    kernel::stays_along([off, out], vec3(start), foot.map(vec3), length, tol)
}

/// `v` made unit ([`kernel::unit_direction`]); `None` where it has no length, or one that is not
/// finite.
#[must_use]
pub fn unit_direction(v: Point) -> Option<Point> {
    kernel::unit_direction(vec3(v)).map(record_vec3)
}

/// Which of `normals` is nearest `want` ([`kernel::nearest_normal`]).
#[must_use]
pub fn nearest_normal(want: Point, normals: impl Iterator<Item = Option<Point>>) -> Option<usize> {
    kernel::nearest_normal(vec3(want), normals.map(|n| n.map(vec3)))
}

/// Whether a strip runs on smoothly from the one before it, by the unit directions of their edges
/// and their unit rulings at the shared vertex ([`kernel::runs_on`]).
#[must_use]
pub fn runs_on(tangents: [Point; 2], rulings: [Point; 2], tol: f64) -> bool {
    kernel::runs_on(tangents.map(vec3), rulings.map(vec3), tol)
}

/// Whether the ruling from `p` along the unit `along`, `length` long, lies on the face of
/// `surface` that `on_face` says a point of it is on, wherever it is beside it
/// ([`kernel::ruling_copies_face`]).
///
/// # Errors
/// Those of `on_face`.
pub fn ruling_copies_face<E>(
    surface: &ExactSurface,
    [p, along]: [Point; 2],
    length: f64,
    look: &Look,
    mut on_face: impl FnMut(Point) -> Result<bool, E>,
) -> Result<Option<bool>, E> {
    let on_face = |q| on_face(record_vec3(q));
    kernel::ruling_copies_face(
        surface.eval(),
        [vec3(p), vec3(along)],
        length,
        look,
        on_face,
    )
}

/// The direction square to the normals of two different faces, where a round corner between a strip
/// off each turns its ruling about that one, and not about the normals' bisector
/// ([`kernel::corner_axis`]). Each strip as its face's unit normal and its unit ruling at the
/// corner.
#[must_use]
pub fn corner_axis(a: [[f64; 3]; 2], b: [[f64; 3]; 2]) -> Option<[f64; 3]> {
    let strip = |[normal, ruling]: [[f64; 3]; 2]| kernel::AtCorner {
        normal: vec(normal),
        ruling: vec(ruling),
    };
    kernel::corner_axis(strip(a), strip(b)).map(|axis| [axis.x, axis.y, axis.z])
}

/// Whether two strips overlap at a corner, from the unit direction of each edge there and its unit
/// ruling ([`kernel::overlap`]).
#[must_use]
pub fn overlap(
    along_a: [f64; 3],
    ruling_a: [f64; 3],
    along_b: [f64; 3],
    ruling_b: [f64; 3],
) -> bool {
    kernel::overlap(vec(along_a), vec(ruling_a), vec(along_b), vec(ruling_b))
}

/// Whether four unit directions lie in one plane ([`kernel::in_one_plane`]).
#[must_use]
pub fn in_one_plane(dirs: [[f64; 3]; 4]) -> bool {
    kernel::in_one_plane(dirs.map(vec))
}

/// Where the curve `first`, followed back from its end, meets `second`, followed on from its start:
/// both parameters (from 0 to 1) and the point ([`kernel::curves_meeting`]). `None` where they don't.
pub fn meeting(
    mut first: impl FnMut(f64) -> Option<[f64; 3]>,
    mut second: impl FnMut(f64) -> Option<[f64; 3]>,
) -> Option<([f64; 2], [f64; 3])> {
    let (s, t, p) = kernel::curves_meeting(|f| first(f).map(vec), |f| second(f).map(vec))?;
    Some(([s, t], [p.x, p.y, p.z]))
}

/// How far a strip lies off the one its rulings sweep when its far edge, from `ends[0]` to
/// `ends[1]`, runs over the part `over` of the rulings' ends only, `at(f)` giving the edge's point
/// and the ruling's end at the parameter `f` from 0 to 1 ([`kernel::tilt`]: sampled, not bounded).
pub fn tilt(
    mut at: impl FnMut(f64) -> Option<([f64; 3], [f64; 3])>,
    over: [f64; 2],
    ends: [[f64; 3]; 2],
) -> Option<f64> {
    kernel::tilt(
        |f| at(f).map(|(a, b)| (vec(a), vec(b))),
        over,
        ends.map(vec),
    )
}

/// The widest strip an edge takes before it folds, and the parameter where the edge bends that
/// tightly ([`kernel::fold_limit`]): `spans` the edge's parameter spans, `along(t)` its tangent
/// and `ruling(t)` its unit ruling. The width is infinite where the rulings close in nowhere;
/// `None` where one cannot be evaluated.
pub fn fold_limit(
    spans: &[(f64, f64)],
    mut along: impl FnMut(f64) -> Option<[f64; 3]>,
    mut ruling: impl FnMut(f64) -> Option<[f64; 3]>,
) -> Option<(f64, f64)> {
    kernel::fold_limit(spans, |t| along(t).map(vec), |t| ruling(t).map(vec))
}

/// Whether a flat strip `width` wide runs into itself, `edge` the points of its edge and
/// `rulings` its unit rulings there, `along` and `across` two directions its plane holds
/// ([`kernel::flat_strip_crosses`]).
#[must_use]
pub fn flat_strip_crosses(
    edge: &[[f64; 3]],
    rulings: &[[f64; 3]],
    width: f64,
    along: [f64; 3],
    across: [f64; 3],
    tol: f64,
) -> bool {
    let vecs = |p: &[[f64; 3]]| p.iter().copied().map(vec).collect::<Vec<_>>();
    kernel::flat_strip_crosses(
        &vecs(edge),
        &vecs(rulings),
        width,
        vec(along),
        vec(across),
        tol,
    )
}

/// Unit direction of `tangent`, or `None` when it is zero or non-finite.
#[must_use]
pub fn unit_tangent(tangent: [f64; 3]) -> Option<[f64; 3]> {
    kernel::unit_tangent(vec(tangent)).map(|u| [u.x, u.y, u.z])
}

/// Whether `tangent` runs opposite to `saved` ([`kernel::chain_tangent_reverses`]).
#[must_use]
pub fn chain_tangent_reverses(tangent: [f64; 3], saved: [f64; 3]) -> bool {
    kernel::chain_tangent_reverses(vec(tangent), vec(saved))
}

/// How many times a strip up to a target is halved while it folds ([`up_to_target`]).
pub const FOLD_HALVINGS: usize = 60;
/// How many times the length between the last strip that folded and the first that did not is
/// halved ([`up_to_target`]).
pub const FOLD_BISECTIONS: usize = 24;

/// What [`up_to_target`] found.
#[derive(Debug, Clone, PartialEq)]
pub enum Reach<T> {
    /// The strip cut at the target.
    Cut(T),
    /// No strip that does not fold reaches the target, and none folds: the target is missed.
    Missed,
    /// The strip folds before it reaches the target (or so near the fold it can't be built).
    Folded,
}

/// How [`up_to_target`] reads an attempt's failure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Refused {
    /// The strip or extension is too long (it folds, runs past a pole, a turn or its surface):
    /// a shorter one may build. `largest`: the longest the kernel names as building, if it
    /// names one.
    TooLong {
        /// The longest length the kernel names as building.
        largest: Option<f64>,
    },
    /// Not a matter of length: the search ends with the failure.
    Other,
}

/// The strip up to a target, found by building strips of several lengths: `attempt(length)`
/// builds the strip `length` long and cuts it at the target, `Ok(Some(cut))` where the target
/// cuts it, `Ok(None)` where the target misses it (wholly or in part), `Err(e)` where it fails,
/// `classify(&e)` telling a strip too long ([`Refused::TooLong`]) from any other failure.
///
/// The first strip is `first` long (the least length that can reach the target, with room: the
/// caller's measure), held under `longest` (the longest the caller builds). A strip the target
/// misses, short of any that was too long, is doubled, up to `longest`: the target missed at
/// `longest` is missed. A strip too long is shortened: to the length the kernel names, once,
/// when that lies between the longest strip missed and it; else halved (at most
/// [`FOLD_HALVINGS`] times) until one builds. One that the target misses short of a strip too
/// long is lengthened again by bisection between the two (at most [`FOLD_BISECTIONS`] times; a
/// strip that fails to build there, or at the length the kernel names, is nearly too long, and
/// is taken as too long). The length the kernel names is one it builds at, not always the
/// longest (found by halving, say): one the target misses is bisected from like any other. So
/// only a target the strip reaches before it is too long is accepted, and a first length past
/// the target costs nothing but the cut, one short of it a doubling or two. A `longest` that is
/// not a positive finite length builds nothing: the target is missed.
///
/// With `first` at `longest` this is the search from the longest strip down.
///
/// # Errors
/// The first error of `attempt` that is not too long, before any bisection or the length the
/// kernel names.
pub fn up_to_target<T, E>(
    first: f64,
    longest: f64,
    mut attempt: impl FnMut(f64) -> Result<Option<T>, E>,
    classify: impl Fn(&E) -> Refused,
) -> Result<Reach<T>, E> {
    if !(longest.is_finite() && longest > 0.0) {
        return Ok(Reach::Missed);
    }
    let mut length = if first.is_finite() && first > 0.0 && first < longest {
        first
    } else {
        longest
    };
    // the longest strip the target missed, and the shortest one too long
    let mut missed: Option<f64> = None;
    let mut too_long: Option<f64> = None;
    let mut named = false;
    let mut halvings = 0;
    loop {
        match attempt(length) {
            Ok(Some(cut)) => return Ok(Reach::Cut(cut)),
            Ok(None) => {
                missed = Some(length);
                if too_long.is_some() {
                    break;
                }
                if length >= longest {
                    return Ok(Reach::Missed);
                }
                length = kernel::doubled_length(length).min(longest);
            }
            Err(e) => {
                let largest = match classify(&e) {
                    Refused::TooLong { largest } => largest,
                    // a strip that fails at the length the kernel names is nearly too long
                    Refused::Other if named => None,
                    Refused::Other => return Err(e),
                };
                too_long = Some(length);
                let floor = missed.unwrap_or(0.0);
                match largest {
                    Some(l) if !named && l.is_finite() && l > floor && l < length => {
                        named = true;
                        length = l;
                    }
                    _ if missed.is_some() => break,
                    _ => {
                        named = false;
                        halvings += 1;
                        if halvings > FOLD_HALVINGS {
                            return Ok(Reach::Folded);
                        }
                        length = kernel::halved_length(length);
                    }
                }
            }
        }
    }
    let (Some(mut lo), Some(mut hi)) = (missed, too_long) else {
        return Ok(Reach::Folded);
    };
    for _ in 0..FOLD_BISECTIONS {
        let mid = kernel::length_between(lo, hi);
        match attempt(mid) {
            Ok(Some(cut)) => return Ok(Reach::Cut(cut)),
            Ok(None) => lo = mid,
            Err(_) => hi = mid,
        }
    }
    Ok(Reach::Folded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    enum Fail {
        Fold,
        Other,
    }

    /// A strip that folds from `fold` long on, and a target `target` out along it: the cut is
    /// the target's distance.
    fn strip(fold: f64, target: f64) -> impl FnMut(f64) -> Result<Option<f64>, Fail> {
        move |l| {
            if l >= fold {
                Err(Fail::Fold)
            } else {
                Ok((l >= target).then_some(target))
            }
        }
    }

    fn folds(e: &Fail) -> Refused {
        match e {
            Fail::Fold => Refused::TooLong { largest: None },
            Fail::Other => Refused::Other,
        }
    }

    /// A strip refused from `past` long on, naming `past` as the longest that builds (a pole, a
    /// turn), and a target `target` out along it.
    fn named(past: f64, target: f64) -> impl FnMut(f64) -> Result<Option<f64>, Option<f64>> {
        move |l| {
            if l > past {
                Err(Some(past))
            } else {
                Ok((l >= target).then_some(target))
            }
        }
    }

    #[allow(
        clippy::ref_option,
        reason = "the classifier's signature: `Fn(&E)` with `E` the refusal, here `Option<f64>`"
    )]
    fn too_long(e: &Option<f64>) -> Refused {
        Refused::TooLong { largest: *e }
    }

    /// `attempt`, counting its calls in `count`.
    fn counted<'a, E: 'a, A: FnMut(f64) -> Result<Option<f64>, E> + 'a>(
        count: &'a std::cell::Cell<usize>,
        mut attempt: A,
    ) -> impl FnMut(f64) -> Result<Option<f64>, E> + 'a {
        move |l| {
            count.set(count.get() + 1);
            attempt(l)
        }
    }

    /// The cylinder strip's arc leaning 60° in folds 10 / sin 60° = 11.547 out. From 2000 long,
    /// halved to 7.8125 (2000 / 2⁸), it reaches a target 4 out; a target 10 out (past 7.8125,
    /// short of the fold) is found by bisection toward 15.625; one 14 out (past the fold) is a
    /// fold. A strip that never folds and never reaches: missed. Always folding: a fold.
    #[test]
    fn a_target_short_of_the_fold_is_reached_and_one_past_it_folds() {
        let fold = 11.547_005_383_792_516; // 10 / sin 60° = 20 / sqrt 3 (ops computes no geometry: no sin here)
        assert_eq!(
            up_to_target(2000.0, 2000.0, strip(fold, 4.0), folds),
            Ok(Reach::Cut(4.0))
        );
        assert_eq!(
            up_to_target(2000.0, 2000.0, strip(fold, 10.0), folds),
            Ok(Reach::Cut(10.0))
        );
        assert_eq!(
            up_to_target(2000.0, 2000.0, strip(fold, 14.0), folds),
            Ok(Reach::Folded)
        );
        assert_eq!(
            up_to_target(2000.0, 2000.0, strip(f64::INFINITY, 5000.0), folds),
            Ok(Reach::Missed)
        );
        assert_eq!(
            up_to_target(2000.0, 2000.0, strip(0.0, 1.0), folds),
            Ok(Reach::<f64>::Folded)
        );
    }

    #[test]
    fn an_error_that_is_not_a_fold_is_passed_on() {
        let failing = |_: f64| -> Result<Option<f64>, Fail> { Err(Fail::Other) };
        assert_eq!(up_to_target(10.0, 10.0, failing, folds), Err(Fail::Other));
        // so too from a first length short of the longest
        let failing = |_: f64| -> Result<Option<f64>, Fail> { Err(Fail::Other) };
        assert_eq!(up_to_target(1.0, 10.0, failing, folds), Err(Fail::Other));
    }

    /// From 1 long the target 10 out is reached by doubling: 1, 2, 4, 8 miss, 16 cuts (5 tries).
    /// One past the longest, 2000, is missed after 1, 2, …, 1024 and 2000 (12 tries), never
    /// built longer. A first length past the longest, or not positive, starts at the longest.
    #[test]
    fn a_target_past_the_first_length_is_reached_by_lengthening() {
        let n = std::cell::Cell::new(0);
        let got = up_to_target(1.0, 2000.0, counted(&n, strip(f64::INFINITY, 10.0)), folds);
        assert_eq!((got, n.get()), (Ok(Reach::Cut(10.0)), 5));
        let n = std::cell::Cell::new(0);
        let longest = std::cell::Cell::new(0.0_f64);
        let got = up_to_target(
            1.0,
            2000.0,
            counted(&n, |l| {
                longest.set(longest.get().max(l));
                strip(f64::INFINITY, 5000.0)(l)
            }),
            folds,
        );
        assert_eq!(
            (got, n.get(), longest.get()),
            (Ok(Reach::Missed), 12, 2000.0)
        );
        for first in [5000.0, 0.0, -1.0, f64::NAN] {
            let n = std::cell::Cell::new(0);
            let got = up_to_target(
                first,
                2000.0,
                counted(&n, strip(f64::INFINITY, 10.0)),
                folds,
            );
            assert_eq!((got, n.get()), (Ok(Reach::Cut(10.0)), 1), "{first}");
        }
    }

    /// Lengthened past the fold at 11.547 (naming no length): 1, 2, 4, 8 miss, 16 folds, and
    /// the target 10 out is found by bisection between 8 and 16 (12 folds, 10 cuts); one 14 out
    /// is past the fold: folded.
    #[test]
    fn a_target_lengthened_past_a_fold_is_found_between() {
        let fold = 11.547_005_383_792_516;
        let n = std::cell::Cell::new(0);
        let got = up_to_target(1.0, 2000.0, counted(&n, strip(fold, 10.0)), folds);
        assert_eq!((got, n.get()), (Ok(Reach::Cut(10.0)), 7));
        assert_eq!(
            up_to_target(1.0, 2000.0, strip(fold, 14.0), folds),
            Ok(Reach::Folded)
        );
    }

    /// A strip refused past 11.5 that names 11.5 (a pole's arc, a turn): from 2000 the target 10
    /// out is cut at the length named (2 tries, no halving); one 14 out, missed at the length
    /// named, is bisected for between 11.5 and 2000, every length refused, and is past what
    /// builds (2 + 24 tries). From 1 long, lengthened to 16 and refused, the length named is
    /// tried before any bisection (6 tries). A named length past the strip refused, or short of
    /// one missed, is not tried: the search halves or bisects as for a fold.
    #[test]
    fn a_length_the_kernel_names_is_tried_once() {
        let n = std::cell::Cell::new(0);
        let got = up_to_target(2000.0, 2000.0, counted(&n, named(11.5, 10.0)), too_long);
        assert_eq!((got, n.get()), (Ok(Reach::Cut(10.0)), 2));
        let n = std::cell::Cell::new(0);
        let got = up_to_target(2000.0, 2000.0, counted(&n, named(11.5, 14.0)), too_long);
        assert_eq!((got, n.get()), (Ok(Reach::Folded), 2 + FOLD_BISECTIONS));
        let n = std::cell::Cell::new(0);
        let got = up_to_target(1.0, 2000.0, counted(&n, named(11.5, 10.0)), too_long);
        assert_eq!((got, n.get()), (Ok(Reach::Cut(10.0)), 6));
        // a strip that names a length past itself (3000) is halved from 2000, as a fold is
        let past = |l: f64| -> Result<Option<f64>, Option<f64>> {
            if l > 11.5 {
                Err(Some(3000.0))
            } else {
                Ok((l >= 10.0).then_some(10.0))
            }
        };
        assert_eq!(
            up_to_target(2000.0, 2000.0, past, too_long),
            Ok(Reach::Cut(10.0))
        );
    }

    /// The length the kernel names is one that builds, not always the longest (one found by
    /// halving): a strip refused past 13 that names 11.5 reaches a target 12 out, past the length
    /// named, by bisection between 11.5 (missed) and the length refused: from 2000, 2000 and 11.5
    /// then 1005.75, 508.625, ... 13.4419, 12.4709 (13 tries); from 1, lengthened 1 ... 16 then
    /// 11.5, 13.75, 12.625 (8 tries).
    #[test]
    fn a_target_past_the_length_the_kernel_names_is_bisected_for() {
        let under = |l: f64| -> Result<Option<f64>, Option<f64>> {
            if l > 13.0 {
                Err(Some(11.5))
            } else {
                Ok((l >= 12.0).then_some(12.0))
            }
        };
        let n = std::cell::Cell::new(0);
        let got = up_to_target(2000.0, 2000.0, counted(&n, under), too_long);
        assert_eq!((got, n.get()), (Ok(Reach::Cut(12.0)), 13));
        let n = std::cell::Cell::new(0);
        let got = up_to_target(1.0, 2000.0, counted(&n, under), too_long);
        assert_eq!((got, n.get()), (Ok(Reach::Cut(12.0)), 8));
    }

    /// A strip that fails to build at the length the kernel names (refused past 11.5, naming
    /// 11.5, and failing at 11.5 itself: a sheet closing on itself at a full turn) is nearly too
    /// long, as one failing in a bisection is: the target 11 out is bisected for below it. From 1:
    /// 1, 2, 4, 8, 16, 11.5, then 9.75, 10.625, 11.0625 (9 tries); from 2000: 2000, 11.5, halved
    /// to 5.75, then 8.625, 10.0625, 10.78125, 11.140625 (7 tries). Any other failure, at a
    /// length the kernel did not name, is the answer (1 try).
    #[test]
    fn a_failure_at_the_length_the_kernel_names_is_taken_as_too_long() {
        // Err(Some(named)): too long; Err(None): any other failure
        let edge = |l: f64| -> Result<Option<f64>, Option<f64>> {
            if l > 11.5 {
                Err(Some(11.5))
            } else if l == 11.5 {
                Err(None)
            } else {
                Ok((l >= 11.0).then_some(11.0))
            }
        };
        let classify = |e: &Option<f64>| match e {
            Some(l) => Refused::TooLong { largest: Some(*l) },
            None => Refused::Other,
        };
        let n = std::cell::Cell::new(0);
        let got = up_to_target(1.0, 2000.0, counted(&n, edge), classify);
        assert_eq!((got, n.get()), (Ok(Reach::Cut(11.0)), 9));
        let n = std::cell::Cell::new(0);
        let got = up_to_target(2000.0, 2000.0, counted(&n, edge), classify);
        assert_eq!((got, n.get()), (Ok(Reach::Cut(11.0)), 7));
        let n = std::cell::Cell::new(0);
        let other = |_: f64| -> Result<Option<f64>, Option<f64>> { Err(None) };
        let got = up_to_target(1.0, 2000.0, counted(&n, other), classify);
        assert_eq!((got, n.get()), (Err(None), 1));
    }

    /// A longest length that is not a positive finite length builds nothing: the target is
    /// missed, and no strip is tried (a NaN would otherwise double for ever).
    #[test]
    fn no_strip_is_tried_without_a_longest_length() {
        for longest in [f64::NAN, 0.0, -1.0, f64::INFINITY] {
            let n = std::cell::Cell::new(0);
            let got = up_to_target(1.0, longest, counted(&n, named(11.5, 10.0)), too_long);
            assert_eq!((got, n.get()), (Ok(Reach::Missed), 0), "{longest}");
        }
    }

    #[test]
    fn the_arrays_reach_the_kernel() {
        assert_eq!(ruling_angle(0.0), Some(std::f64::consts::FRAC_PI_2));
        assert!((far_tolerance(10.0, 5.0) - 1.5e-4).abs() < 1e-18);
        let x = [1.0, 0.0, 0.0];
        assert_eq!(strip_folds(|_| Some((x, [-1.0, 0.0, 0.0]))), Some(true));
        assert_eq!(strip_folds(|_| Some((x, x))), Some(false));
        let line = [[0.0, 0.0, 0.0, 1.0], [2.0, 0.0, 0.0, 1.0]];
        let knots = [0.0, 0.0, 1.0, 1.0];
        assert_eq!(turns_past(&knots, &line, [0.0, 1.0, 0.0]), Some(false));
        assert_eq!(turns_past(&knots, &line, x), Some(true));
        let bent = [
            [0.0, 0.0, 0.0, 1.0],
            [2.0, 2.0, 0.0, 1.0],
            [2.0, 0.0, 1.0, 1.0],
            [0.0, 2.0, 1.0, 1.0],
        ];
        let over = |length: f64| {
            let knots = [0.0, 0.0, 1.0, 2.0, 3.0, 3.0];
            let found = passes_over_itself(&knots, &bent, [0.0, 0.0, 1.0], length, 1e-6, 1);
            found.filter(|f| f.settled).map(|f| f.places)
        };
        // The first and the last of the three lines cross over (1, 1), at heights 0 and 1.
        assert_eq!(over(0.9), Some(Vec::new()));
        let found = over(1.1).unwrap();
        assert_eq!(found.len(), 1);
        let below = below_the_return(found[0], 1e-3).unwrap();
        assert!((below[2] - 0.968).abs() < 1e-5, "{below:?}");
        assert_eq!(is_flat(&line, [0.0, 1.0, 0.0], 1e-9), Some(true));
        assert_eq!(is_flat(&line, x, 1e-9), Some(false));
        assert_eq!(
            strays(1e-3, |f| Some(([f, 0.0, 0.0], [f, 0.0, 0.0]))),
            Some(false)
        );
        assert!(cut_away([0.0, 1.0, 0.0], x, 1e-9));
    }
}
