//! The soft shadow bodies cast on the ground, from their boxes seen from above (Z is up).
//!
//! Every body has an ellipse of its own, darkest in the middle, and where ellipses overlap the
//! darkest one counts. So a body that moves changes only its own share of the picture, and two
//! that pass each other never change from one wide shadow into two small ones. A body over or
//! under a larger one has no shadow of its own there: it fades in as it comes out from it.
//!
//! Many bodies apart ([`MOST`]) would take too many ellipses. They are drawn in groups of bodies
//! near each other instead, and a group of groups fades in while its parts fade out.
//!
//! Everything here is a continuous function of the boxes, whatever their order: a small step of a
//! body is a small change of the picture.

use crate::det::DetMath as _;
use crate::values::Aabb3;

/// The most bodies with an ellipse each, and the most groups of them: beyond, one ellipse lies
/// under them all.
pub const MOST: usize = 64;

/// Past [`MOST`], how many more it takes until the coarser shadow has replaced the finer one.
const CROWDING: f64 = 8.0;

/// The gap over which two groups blend into one, and how far a body comes out from a larger one
/// until its own shadow is there, as a share of their mean side.
const BLEND: f64 = 0.25;

/// Groups compared with each other at most, one ellipse lying under them all beyond; it fades in
/// over the last [`FADED`].
const COMPARED: usize = 128;
const FADED: f64 = 32.0;

/// How dark an ellipse is from its middle (0) to its rim (1), its middle being 1.
const DEPTHS: [(f64, f64); 4] = [(0.0, 1.0), (0.55, 0.75), (0.85, 1.0 / 3.0), (1.0, 0.0)];

/// The rings between them, each from its inner to its outer rim.
const RINGS: [[(f64, f64); 2]; 3] = [
    [DEPTHS[0], DEPTHS[1]],
    [DEPTHS[1], DEPTHS[2]],
    [DEPTHS[2], DEPTHS[3]],
];

/// Corners of an ellipse's outline.
const CORNERS: u8 = 48;

/// What is less opaque than half a step of an eight bit colour is not there.
const UNSEEN: f64 = 0.5 / 255.0;

/// A corner of a shadow's triangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    /// Where it is on the ground.
    pub at: [f64; 2],
    /// 0 clear, 1 black.
    pub opacity: f64,
}

#[derive(Clone, Copy, Debug)]
struct Ellipse {
    centre: [f64; 2],
    radii: [f64; 2],
    /// How much of it is there, 1 all.
    share: f64,
}

/// The half-axes of the ellipse under a box.
#[must_use]
pub fn radii(b: &Aabb3) -> [f64; 2] {
    let size = b.size();
    [size.x * 0.62 + size.z * 0.15, size.y * 0.62 + size.z * 0.15]
}

impl Ellipse {
    fn under(b: &Aabb3, share: f64) -> Option<Ellipse> {
        let (radii, c) = (radii(b), b.center());
        let sound = radii.iter().all(|r| *r > 0.0 && r.is_finite());
        (sound && c.x.is_finite() && c.y.is_finite()).then_some(Ellipse {
            centre: [c.x, c.y],
            radii,
            share,
        })
    }

    /// How dark it is at `p`.
    fn depth(&self, [x, y]: [f64; 2]) -> f64 {
        let ([cx, cy], [rx, ry]) = (self.centre, self.radii);
        let (u, v) = ((x - cx) / rx, (y - cy) / ry);
        let r = (u * u + v * v).sqrt();
        let ring = RINGS.iter().find(|[_, (r1, _)]| r < *r1);
        let depth = ring.map_or(0.0, |[(r0, d0), (r1, d1)]| {
            d0 + (d1 - d0) * (r - r0) / (r1 - r0)
        });
        self.share * depth
    }

    fn meets(&self, other: &Ellipse) -> bool {
        let ([ax, ay], [arx, ary]) = (self.centre, self.radii);
        let ([bx, by], [brx, bry]) = (other.centre, other.radii);
        (ax - bx).abs() < arx + brx && (ay - by).abs() < ary + bry
    }

    /// Its triangles, each ring in `parts`. `opacity` is asked for a place and how dark the
    /// ellipse is there.
    fn triangles(
        &self,
        turns: &[[f64; 2]],
        parts: u8,
        opacity: impl Fn([f64; 2], f64) -> f64,
        out: &mut Vec<[Corner; 3]>,
    ) {
        let ([cx, cy], [rx, ry]) = (self.centre, self.radii);
        let circle = |ring: f64, depth: f64| -> Vec<Corner> {
            let corner = |[cos, sin]: &[f64; 2]| {
                let at = [cx + rx * ring * cos, cy + ry * ring * sin];
                Corner {
                    at,
                    opacity: opacity(at, depth * self.share),
                }
            };
            turns.iter().map(corner).collect()
        };
        let mut push = |t: [Corner; 3]| {
            if t.iter().any(|c| c.opacity > UNSEEN) {
                out.push(t);
            }
        };
        let mut middle = true;
        let mut inner = circle(0.0, 1.0);
        for [(r0, d0), (r1, d1)] in RINGS {
            for part in 1..=parts {
                let t = f64::from(part) / f64::from(parts);
                let outer = circle(r0 + (r1 - r0) * t, d0 + (d1 - d0) * t);
                for ((p00, p01), (p10, p11)) in sides(&inner).zip(sides(&outer)) {
                    push([p00, p10, p11]);
                    if !middle {
                        push([p00, p11, p01]);
                    }
                }
                inner = outer;
                middle = false;
            }
        }
    }
}

/// Each corner of a closed ring with the next.
fn sides(ring: &[Corner]) -> impl Iterator<Item = (Corner, Corner)> + '_ {
    let next = ring.iter().cycle().skip(1);
    ring.iter().copied().zip(next.copied())
}

/// The triangles of the shadow under `boxes`, `dark` (0 to 1) being how opaque its darkest places
/// are. Drawn one over the other in this order, they make the shadow.
#[must_use]
pub fn triangles(boxes: &[Aabb3], dark: f64) -> Vec<[Corner; 3]> {
    let dark = if dark.is_finite() {
        dark.clamp(0.0, 0.99)
    } else {
        0.0
    };
    let step = std::f64::consts::TAU / f64::from(CORNERS);
    let turns: Vec<_> = (0..CORNERS)
        .map(|k| f64::from(k) * step)
        .map(|a| [a.det_cos(), a.det_sin()])
        .collect();
    let sound: Vec<Aabb3> = boxes.iter().filter(|b| !b.is_empty()).copied().collect();
    let (own, crowd) = bodies(&sound);
    let mut out = Vec::new();
    if crowd < 1.0 {
        for (i, e) in own.iter().enumerate() {
            // Drawn over the larger ones, it adds what is missing to the darkest of them all.
            let under: Vec<&Ellipse> = own.iter().take(i).filter(|o| o.meets(e)).collect();
            let opacity = |p: [f64; 2], depth: f64| {
                let there = under.iter().map(|o| o.depth(p)).fold(0.0, f64::max);
                let more = (dark * (depth - there)).max(0.0) / (1.0 - dark * there);
                part_of(more, 1.0 - crowd)
            };
            let parts = if under.is_empty() { 1 } else { 2 };
            e.triangles(&turns, parts, opacity, &mut out);
        }
    }
    if crowd > 0.0 {
        for (b, share) in groups(sound) {
            if let Some(e) = Ellipse::under(&b, 1.0) {
                let opacity = |_: [f64; 2], depth: f64| part_of(dark * depth, share * crowd);
                e.triangles(&turns, 1, opacity, &mut out);
            }
        }
    }
    out
}

/// `opacity` with only a `share` of it there. Layers whose shares add up to 1 let as much light
/// through as one whole layer, when they are equally opaque.
fn part_of(opacity: f64, share: f64) -> f64 {
    if share >= 1.0 {
        return opacity;
    }
    1.0 - (1.0 - opacity).max(0.0).det_powf(share.max(0.0))
}

/// From 0 to 1 as `t` does, level at both ends.
fn eased(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The mean side of a box seen from above.
fn side(b: &Aabb3) -> f64 {
    let size = b.size();
    (size.x + size.y) * 0.5
}

/// How far the coarser shadow has replaced the finer one of `count` ellipses.
fn crowding(count: f64) -> f64 {
    ((count - MOST as f64) / CROWDING).clamp(0.0, 1.0)
}

/// The ellipse of each body that has one, the largest first, and how far there are too many.
fn bodies(boxes: &[Aabb3]) -> (Vec<Ellipse>, f64) {
    let mut order: Vec<&Aabb3> = boxes.iter().collect();
    let place = |b: &Aabb3| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y];
    order.sort_by(|a, b| {
        let places = place(a).into_iter().zip(place(b));
        let first = side(b).total_cmp(&side(a));
        places.fold(first, |o, (p, q)| o.then(p.total_cmp(&q)))
    });
    let mut kept: Vec<(&Aabb3, Ellipse)> = Vec::new();
    let mut count = 0.0;
    for b in order {
        let covered = kept.iter().map(|(o, _)| covered(b, o)).fold(0.0, f64::max);
        if covered >= 1.0 {
            continue;
        }
        let Some(e) = Ellipse::under(b, 1.0 - covered) else {
            continue;
        };
        kept.push((b, e));
        count += e.share;
        if crowding(count) >= 1.0 {
            break;
        }
    }
    (kept.into_iter().map(|(_, e)| e).collect(), crowding(count))
}

/// How far the body in `b` is within the larger one in `by`, seen from above: 1 all within.
fn covered(b: &Aabb3, by: &Aabb3) -> f64 {
    let out = [
        by.min.x - b.min.x,
        by.min.y - b.min.y,
        b.max.x - by.max.x,
        b.max.y - by.max.y,
    ];
    let out = out.into_iter().fold(0.0, f64::max);
    let (small, large) = (side(b), side(by));
    if small <= 0.0 || out >= small * BLEND {
        return 0.0;
    }
    // Of two as large as each other neither covers the other.
    (1.0 - eased(out / (small * BLEND))) * eased((large / small - 1.0) / BLEND)
}

/// The box round each group of bodies near each other, with the share of its ellipse. Where a
/// group is coming together both it and its parts have a share, 1 in all at each body.
fn groups(boxes: Vec<Aabb3>) -> Vec<(Aabb3, f64)> {
    let all = boxes.iter().fold(Aabb3::EMPTY, |a, b| a.union(b));
    let Some(touching) = touching(boxes) else {
        return vec![(all, 1.0)];
    };
    // Merge the two nearest again and again. Each group is there from the gap it came together
    // at to the gap it joined another at.
    let count = touching.len() as f64;
    let mut open: Vec<(Aabb3, f64)> = touching.into_iter().map(|b| (b, 0.0)).collect();
    let mut out = Vec::new();
    let mut at = 0.0;
    loop {
        let mut nearest = (1.0, None);
        for (i, (a, _)) in open.iter().enumerate() {
            for (j, (b, _)) in open.iter().enumerate().skip(i + 1) {
                let gap = gap(a, b);
                if gap < nearest.0 {
                    nearest = (gap, Some((i, j)));
                }
            }
        }
        let (gap, Some((i, j))) = nearest else { break };
        at = gap.max(at);
        let (b, from_b) = open.swap_remove(j);
        let (a, from_a) = open.swap_remove(i);
        out.push((a, eased(at) - eased(from_a)));
        out.push((b, eased(at) - eased(from_b)));
        open.push((a.union(&b), at));
    }
    out.extend(open.into_iter().map(|(b, from)| (b, 1.0 - eased(from))));
    out.retain(|(_, share)| *share > 0.0);
    let crowd = crowding(out.iter().map(|(_, share)| share).sum());
    let crowd = crowd.max(1.0 - (COMPARED as f64 - count) / FADED);
    if crowd >= 1.0 {
        return vec![(all, 1.0)];
    }
    if crowd > 0.0 {
        for (_, share) in &mut out {
            *share *= 1.0 - crowd;
        }
        out.push((all, crowd));
    }
    out
}

/// The gap between two boxes seen from above, 1 where they begin to blend; none below 0.
fn gap(a: &Aabb3, b: &Aabb3) -> f64 {
    let out = [
        a.min.x - b.max.x,
        b.min.x - a.max.x,
        a.min.y - b.max.y,
        b.min.y - a.max.y,
    ];
    let out = out.into_iter().fold(0.0, f64::max);
    if out > 0.0 {
        out / (BLEND * (side(a) + side(b)) * 0.5)
    } else {
        0.0
    }
}

/// The boxes round the bodies that meet seen from above; none when there are too many groups.
fn touching(mut boxes: Vec<Aabb3>) -> Option<Vec<Aabb3>> {
    // Until no two groups meet: a merged box can reach a group it missed before.
    loop {
        let before = boxes.len();
        let mut out: Vec<Aabb3> = Vec::new();
        for b in boxes {
            match out.iter_mut().find(|o| gap(o, &b) <= 0.0) {
                Some(o) => *o = o.union(&b),
                None => out.push(b),
            }
            if out.len() > COMPARED {
                return None;
            }
        }
        if out.len() == before {
            return Some(out);
        }
        boxes = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_rng::Rng;
    use cad_values::Vec3;

    const DARK: f64 = 150.0 / 255.0;

    fn block(x: f64, y: f64, size: [f64; 3]) -> Aabb3 {
        let half = Vec3::new(size[0] * 0.5, size[1] * 0.5, 0.0);
        let at = Vec3::new(x, y, 0.0);
        Aabb3 {
            min: at - half,
            max: at + half + Vec3::new(0.0, 0.0, size[2]),
        }
    }

    /// How opaque the triangles are at `p`, drawn one over the other.
    fn seen(shadow: &[[Corner; 3]], p: [f64; 2]) -> f64 {
        let mut clear = 1.0;
        for t in shadow {
            let [a, b, c] = t.map(|c| c.at);
            let apart = |i: usize| {
                let (q, t) = (p[i], [a[i], b[i], c[i]]);
                t.iter().all(|v| *v < q) || t.iter().all(|v| *v > q)
            };
            if apart(0) || apart(1) {
                continue;
            }
            let area = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
                (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
            };
            let whole = area(a, b, c);
            let w = [
                area(p, b, c) / whole,
                area(a, p, c) / whole,
                area(a, b, p) / whole,
            ];
            // Half open, so a shared side counts once: the samples are off every side anyway.
            if w.iter().all(|w| *w > 0.0) {
                let o: f64 = t.iter().zip(w).map(|(c, w)| c.opacity * w).sum();
                clear *= 1.0 - o;
            }
        }
        1.0 - clear
    }

    /// The darkness on a grid of samples off every symmetry line.
    fn picture(boxes: &[Aabb3], reach: f64) -> Vec<f64> {
        let shadow = triangles(boxes, DARK);
        let at = |k: u8| (f64::from(k) / 12.0 - 1.0) * reach + reach * 0.003_71;
        (0..25)
            .flat_map(|i| (0..25).map(move |j| [at(i), at(j) * 1.01 + reach * 0.001_3]))
            .map(|p| seen(&shadow, p))
            .collect()
    }

    fn change(a: &[f64], b: &[f64]) -> f64 {
        a.iter()
            .zip(b)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max)
    }

    #[test]
    fn one_body_has_one_ellipse_darkest_in_the_middle() {
        let shadow = triangles(&[block(0.0, 0.0, [20.0, 10.0, 0.0])], DARK);
        assert_eq!(shadow.len(), 48 * 5);
        let outline = shadow.iter().flatten().map(|c| c.at[0]).fold(0.0, f64::max);
        assert!((outline - 12.4).abs() < 1e-9);
        for (x, depth) in [(0.0, 1.0), (0.55, 0.75), (0.85, 1.0 / 3.0)] {
            let at = seen(&shadow, [x * 12.4 + 1e-7, 1e-7]);
            assert!((at - DARK * depth).abs() < 1e-5, "{x}: {at}");
        }
        for none in [vec![], vec![Aabb3::EMPTY], vec![block(0.0, 0.0, [0.0; 3])]] {
            assert!(triangles(&none, DARK).is_empty());
        }
    }

    /// A body that turns or moves leaves the shadow of the one that stays as it was.
    #[test]
    fn a_moving_body_only_adds_its_own_shadow() {
        let base = block(0.0, 0.0, [60.0, 40.0, 10.0]);
        let alone = picture(&[base], 80.0);
        for x in [0.0, 12.0, 25.0, 31.0, 50.0] {
            let arm = block(x, 7.0, [40.0, 8.0, 30.0]);
            let arm_alone = picture(&[arm], 80.0);
            let both = picture(&[base, arm], 80.0);
            for ((b, a), both) in alone.iter().zip(&arm_alone).zip(&both) {
                assert!(
                    *both > b - 0.01,
                    "never lighter than under the base: {both} {b}"
                );
                assert!(
                    *both < b.max(*a) + 0.04,
                    "never darker than the darker: {both} {b} {a}"
                );
            }
        }
    }

    /// #10442: the gap between two bodies side by side is not the darkest place.
    #[test]
    fn the_gap_between_two_bodies_is_lighter_than_under_them() {
        for gap in [0.5, 2.0, 5.0, 10.0, 20.0, 40.0] {
            let half = 20.0 + gap * 0.5;
            let size = [40.0, 60.0, 20.0];
            let shadow = triangles(&[block(-half, 0.0, size), block(half, 0.0, size)], DARK);
            let (middle, under) = (
                seen(&shadow, [1e-7, 1e-7]),
                seen(&shadow, [half + 0.3, 0.2]),
            );
            assert!(
                middle < under * 0.6,
                "gap {gap}: {middle} in it, {under} under them"
            );
        }
    }

    /// The largest jump of the picture while `boxes` go from step 0 to step `steps`: each step is
    /// halved towards its larger change until nothing but a jump is left of it.
    fn jump(steps: u32, reach: f64, boxes: impl Fn(f64) -> Vec<Aabb3>) -> f64 {
        let show = |t: f64| picture(&boxes(t), reach);
        let mut most: f64 = 0.0;
        let mut last = show(0.0);
        for k in 1..=steps {
            let (mut from, mut to) = (f64::from(k) - 1.0, f64::from(k));
            let (mut a, mut b) = (last, show(to));
            last = b.clone();
            while to - from > 1e-4 {
                let middle = (from + to) * 0.5;
                let m = show(middle);
                if change(&a, &m) > change(&m, &b) {
                    (to, b) = (middle, m);
                } else {
                    (from, a) = (middle, m);
                }
            }
            most = most.max(change(&a, &b));
        }
        most
    }

    /// Two bodies moved past each other, one turning as it goes.
    #[test]
    fn bodies_passing_each_other_show_no_jump() {
        let bodies = [
            ([40.0, 40.0, 10.0], 3.0),
            ([60.0, 8.0, 8.0], 0.0),
            ([12.0, 12.0, 40.0], 20.0),
        ];
        for (size, y) in bodies {
            let boxes = |t: f64| {
                let (cos, sin) = ((t * 0.1).det_cos().abs(), (t * 0.1).det_sin().abs());
                let turned = [
                    size[0] * cos + size[1] * sin,
                    size[0] * sin + size[1] * cos,
                    size[2],
                ];
                vec![
                    block(0.0, 0.0, [40.0, 40.0, 10.0]),
                    block(t * 4.0 - 50.0, y, turned),
                ]
            };
            let most = jump(25, 70.0, boxes);
            assert!(most < 0.012, "{size:?}: {most}");
        }
    }

    /// Very many bodies, drawn in groups: closing in, they go from too many groups to fewer, and
    /// from groups apart to groups that meet.
    #[test]
    fn many_bodies_drawn_in_groups_show_no_jump() {
        let mut rng = Rng::new(46160);
        for count in [70, 140] {
            let places: Vec<[f64; 4]> = (0..count)
                .map(|_| {
                    let place = [rng.range(-90.0, 90.0), rng.range(-90.0, 90.0)];
                    [place[0], place[1], rng.range(2.0, 9.0), rng.range(2.0, 9.0)]
                })
                .collect();
            let boxes = |t: f64| {
                let out = 1.6 - t * 0.2;
                let body = |[x, y, w, d]: &[f64; 4]| block(x * out, y * out, [*w, *d, 5.0]);
                places.iter().map(body).collect()
            };
            let most = jump(6, 150.0, boxes);
            assert!(most < 0.012, "{count} bodies: {most}");
        }
    }

    /// Bodies within a larger one's outline take no ellipse, and however many there are the shadow
    /// stays small; the order they come in makes no difference.
    #[test]
    fn the_shadow_stays_small_and_does_not_depend_on_the_order() {
        let housing = block(0.0, 0.0, [200.0, 100.0, 50.0]);
        let mut boxes = vec![housing];
        boxes.extend((0..300).map(|k| {
            block(
                f64::from(k % 20) * 9.0 - 86.0,
                f64::from(k / 20) * 6.0 - 42.0,
                [5.0; 3],
            )
        }));
        let whole = triangles(&boxes, DARK);
        assert_eq!(whole, triangles(&[housing], DARK));
        let crowd: Vec<_> = (0..3000)
            .map(|k| block(f64::from(k) * 100.0, 0.0, [40.0, 60.0, 5.0]))
            .collect();
        assert_eq!(triangles(&crowd, DARK).len(), 48 * 5);
        let some: Vec<_> = (0..30)
            .map(|k| {
                block(
                    f64::from(k) * 11.0,
                    f64::from(k % 4) * 9.0,
                    [12.0, 10.0, 5.0],
                )
            })
            .collect();
        let mut turned = some.clone();
        turned.reverse();
        assert_eq!(triangles(&some, DARK), triangles(&turned, DARK));
    }

    #[test]
    fn hostile_boxes_and_opacities_are_harmless() {
        let far = Aabb3 {
            min: Vec3::new(-1e308, 0.0, 0.0),
            max: Vec3::new(1e308, 1.0, 1.0),
        };
        let nan = Aabb3 {
            min: Vec3::new(f64::NAN, 0.0, 0.0),
            max: Vec3::new(1.0, 1.0, 1.0),
        };
        let flat = block(0.0, 0.0, [0.0, 0.0, 5.0]);
        for dark in [f64::NAN, -1.0, 0.0, 0.5, 1.0, f64::INFINITY] {
            let shadow = triangles(&[far, nan, flat, block(0.0, 0.0, [1.0; 3]), flat], dark);
            assert!(shadow.iter().flatten().all(|c| (0.0..=1.0).contains(&c.opacity) && c.at.iter().all(|v| v.is_finite())));
        }
    }
}
