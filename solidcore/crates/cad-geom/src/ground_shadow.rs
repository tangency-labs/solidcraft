//! The soft shadow bodies cast on the ground, from their boxes seen from above (Z is up).
//!
//! Every body has an ellipse of its own, darkest in the middle, and where ellipses overlap the
//! darkest one counts. So a body that moves changes only its own share of the picture, and two
//! that pass each other never change from one wide shadow into two small ones. A body over or
//! under a larger one, whose ellipse lies well within the larger one's, has no shadow of its own:
//! it fades in as it or its ellipse comes out.
//!
//! Many bodies apart ([`MOST`]) would take too many ellipses. They are drawn in groups of bodies
//! near each other instead, and a group of groups fades in while its parts fade out.
//!
//! Everything here is a continuous function of the boxes, whatever their order: a small step of a
//! body is a small change of the picture. So where ellipses overlap each draws its part of the
//! darkness there, and none is drawn as what another one left.

use crate::det::DetMath as _;
use crate::values::Aabb3;

/// The most bodies with an ellipse each, and the most groups of them: beyond, one ellipse lies
/// under them all.
pub const MOST: usize = 64;

/// Past [`MOST`], how many more it takes until the coarser shadow has replaced the finer one.
const CROWDING: f64 = 8.0;

/// The most ellipses kept, however faint: as many as it takes until the coarser shadow is all
/// there. The same number of bodies, the largest, are looked at for covering another one.
const KEPT: usize = MOST + 8;

/// How faint the faintest of more than [`KEPT`] ellipses must be for the coarser shadow not to
/// have replaced them all.
const FAINT: f64 = 0.25;

/// The most pairs of ellipses that overlap, each of them drawn with a look at all the others over
/// it. Beyond, the coarser shadow replaces them over the next quarter as many.
const PAIRS: f64 = 400.0;

/// How much smaller ellipses are from one [`Class`] to the next.
const FINER: f64 = 1.5;

/// How near the rim of a larger ellipse, 1 being on it, a covered one comes until it fades in.
const WITHIN: f64 = 0.75;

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

    /// They are the same but for rounding.
    fn same(&self, other: &Ellipse) -> bool {
        let values = |e: &Ellipse| {
            let ([x, y], [rx, ry]) = (e.centre, e.radii);
            [x, y, rx, ry]
        };
        let [_, _, rx, ry] = values(self);
        let mut pairs = values(self).into_iter().zip(values(other));
        (self.share - other.share).abs() <= 1e-9
            && pairs.all(|(a, b)| (a - b).abs() <= 1e-9 * (rx + ry))
    }

    /// How far they overlap: 0 when the boxes round them meet at most, 1 from a tenth of the way
    /// to one middle lying on the other.
    fn overlap(&self, other: &Ellipse) -> f64 {
        let ([ax, ay], [arx, ary]) = (self.centre, self.radii);
        let ([bx, by], [brx, bry]) = (other.centre, other.radii);
        let apart = ((ax - bx).abs() / (arx + brx)).max((ay - by).abs() / (ary + bry));
        ((1.0 - apart) * 10.0).clamp(0.0, 1.0)
    }

    /// How far it lies within `by`: 1 well within, 0 as soon as it could reach over the rim. So
    /// what it darkens beyond `by` is never left out.
    fn within(&self, by: &Ellipse) -> f64 {
        let ([x, y], [rx, ry]) = (self.centre, self.radii);
        let ([bx, by_], [brx, bry]) = (by.centre, by.radii);
        let (u, v) = ((x - bx) / brx, (y - by_) / bry);
        let reach = (u * u + v * v).sqrt() + (rx / brx).max(ry / bry);
        1.0 - eased((reach - WITHIN) / (1.0 - WITHIN))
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

/// Which ellipses are drawn before others: those of a lower class, each class [`FINER`] times
/// finer than the one before. An ellipse between two classes belongs to both, `first` of it to
/// `class` and the rest to the next. So where a small one lies over a large one, its own fine
/// triangles draw what it is darker, and growing past each other two change places bit by bit.
#[derive(Clone, Copy, Debug)]
struct Class {
    class: f64,
    first: f64,
}

impl Class {
    fn of(e: &Ellipse) -> Class {
        let [rx, ry] = e.radii;
        let at = -0.5 * (rx.det_ln() + ry.det_ln()) / FINER.det_ln();
        let class = at.floor();
        Class {
            class,
            first: 1.0 - eased(at - class),
        }
    }

    /// How much of it belongs to `class`.
    fn part(&self, class: f64) -> f64 {
        self.reached(class) - self.reached(class - 1.0)
    }

    /// How much of it belongs to `class` and those before.
    fn reached(&self, class: f64) -> f64 {
        if class < self.class {
            0.0
        } else if class > self.class {
            1.0
        } else {
            self.first
        }
    }
}

/// An ellipse among those it overlaps. Of the darkest depth at a place each class draws what the
/// classes before have left, and each ellipse of a class the part its own depth is of them all.
/// One over the other, in any order, they let as much light through as the darkest alone.
struct Overlap {
    /// Of the ellipse: how much of it belongs to its class and the next.
    parts: [f64; 2],
    others: Vec<Other>,
}

struct Other {
    centre: [f64; 2],
    /// One over its radii.
    per: [f64; 2],
    share: f64,
    /// How much of it belongs to the class before the first ellipse's and those before that, and
    /// so for that class and the next.
    reached: [f64; 3],
    /// How much of it belongs to the first ellipse's class and the next.
    parts: [f64; 2],
}

impl Other {
    /// How dark it is at `p`: between the [`DEPTHS`] it gets lighter the faster the farther out,
    /// so it is the least of what the lines through each two of them give.
    fn depth(&self, [x, y]: [f64; 2]) -> f64 {
        let ([cx, cy], [px, py]) = (self.centre, self.per);
        let (u, v) = ((x - cx) * px, (y - cy) * py);
        let r = (u * u + v * v).sqrt();
        let line = |[(r0, d0), (r1, d1)]: [(f64, f64); 2]| d0 + (d1 - d0) / (r1 - r0) * (r - r0);
        let depth = RINGS.iter().map(|ring| line(*ring)).fold(1.0, f64::min);
        self.share * depth.max(0.0)
    }
}

impl Overlap {
    fn new<'a>(e: &Ellipse, others: impl Iterator<Item = &'a Ellipse>) -> Overlap {
        let own = Class::of(e);
        let other = |o: &Ellipse| {
            let (at, k) = (Class::of(o), own.class);
            Other {
                centre: o.centre,
                per: o.radii.map(f64::recip),
                share: o.share,
                reached: [at.reached(k - 1.0), at.reached(k), at.reached(k + 1.0)],
                parts: [at.part(k), at.part(k + 1.0)],
            }
        };
        Overlap {
            parts: [own.first, 1.0 - own.first],
            others: others.map(other).collect(),
        }
    }

    /// How opaque the ellipse is drawn at `p`, where it has the depth `depth` and the darkest
    /// place of all is `dark`.
    fn opacity(&self, p: [f64; 2], depth: f64, dark: f64) -> f64 {
        let [first, next] = self.parts.map(|part| part * depth);
        let (mut before, mut with, mut after) = (0.0_f64, first, depth);
        let (mut all_first, mut all_next) = (first, next);
        for o in &self.others {
            let there = o.depth(p);
            if there > 0.0 {
                let ([r0, r1, r2], [p1, p2]) = (o.reached, o.parts);
                before = before.max(there * r0);
                with = with.max(there * r1);
                after = after.max(there * r2);
                all_first += there * p1;
                all_next += there * p2;
            }
        }
        let own = |own: f64, all: f64| if own < all { own / all } else { 1.0 };
        let (first, next) = (own(first, all_first), own(next, all_next));
        let clear = [before, with, after].map(|depth| 1.0 - dark * depth);
        // What light each class lets through of what came to it, and the ellipse of that.
        let light = if first >= 1.0 && next >= 1.0 {
            clear[2] / clear[0]
        } else {
            let [l0, l1, l2] = clear.map(f64::det_ln);
            ((l1 - l0) * first + (l2 - l1) * next).det_exp()
        };
        (1.0 - light).clamp(0.0, 1.0)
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
    let (mut own, crowd) = bodies(&sound);
    // (bodies on top of each other, each as large as the other, draw one for them all)
    own.dedup_by(|b, a| b.same(a));
    let mut out = Vec::new();
    if crowd < 1.0 {
        for (i, e) in own.iter().enumerate() {
            let others = own
                .iter()
                .enumerate()
                .filter(|(k, o)| *k != i && o.overlap(e) > 0.0);
            let over = Overlap::new(e, others.map(|(_, o)| o));
            let opacity =
                |p: [f64; 2], depth: f64| part_of(over.opacity(p, depth, dark), 1.0 - crowd);
            let parts = if over.others.is_empty() { 1 } else { 2 };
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

/// The ellipse of each body that has one, the largest first, at most [`KEPT`], and how far there
/// are too many.
fn bodies(boxes: &[Aabb3]) -> (Vec<Ellipse>, f64) {
    let mut order: Vec<&Aabb3> = boxes.iter().collect();
    let place = |b: &Aabb3| {
        let height = b.max.z - b.min.z;
        [b.min.x, b.min.y, b.max.x, b.max.y, height, b.min.z]
    };
    order.sort_by(|a, b| {
        let places = place(a).into_iter().zip(place(b));
        let first = side(b).total_cmp(&side(a));
        places.fold(first, |o, (p, q)| o.then(p.total_cmp(&q)))
    });
    // The largest cover others, less the nearer they are in size to the first that does not.
    let least = order.get(KEPT).map_or(0.0, |b| side(b));
    let covers = |b: &Aabb3| {
        if least > 0.0 {
            eased((side(b) / least - 1.0) / BLEND)
        } else {
            1.0
        }
    };
    let whole = |b: &Aabb3| Some((covers(b), *b, Ellipse::under(b, 1.0)?));
    let large: Vec<_> = order.iter().take(KEPT).filter_map(|b| whole(b)).collect();
    let mut kept: Vec<Ellipse> = Vec::new();
    let mut count = 0.0;
    for b in order {
        let Some(mut e) = Ellipse::under(b, 1.0) else {
            continue;
        };
        let larger = large.iter().take_while(|(_, by, _)| side(by) > side(b));
        for (covers, by, ellipse) in larger {
            e.share = e
                .share
                .min(1.0 - covers * covered(b, by) * e.within(ellipse));
            if e.share <= 0.0 {
                break;
            }
        }
        if e.share > 0.0 {
            count += e.share;
            kept.push(e);
        }
        if crowding(count) >= 1.0 {
            break;
        }
    }
    let crowd = crowding(count).max(faintest(&mut kept) / FAINT);
    let crowd = crowd.max((overlaps(&kept) - PAIRS) / (PAIRS * BLEND));
    (kept, crowd.clamp(0.0, 1.0))
}

/// How many pairs of ellipses overlap, those that do so a little or are faint only in part.
fn overlaps(kept: &[Ellipse]) -> f64 {
    let there = |e: &Ellipse| (e.share / FAINT).min(1.0);
    let mut pairs = 0.0;
    for (i, a) in kept.iter().enumerate() {
        let after = kept.iter().skip(i + 1);
        pairs += there(a) * after.map(|b| there(b) * a.overlap(b)).sum::<f64>();
    }
    pairs
}

/// Keeps the [`KEPT`] ellipses with the largest shares, each less the largest share of those left
/// out, which is given back: one that comes in or goes out has no share then.
fn faintest(kept: &mut Vec<Ellipse>) -> f64 {
    if kept.len() <= KEPT {
        return 0.0;
    }
    let mut shares: Vec<f64> = kept.iter().map(|e| e.share).collect();
    shares.sort_unstable_by(|a, b| b.total_cmp(a));
    let out = shares.get(KEPT).copied().unwrap_or(0.0);
    for e in kept.iter_mut() {
        e.share -= out;
    }
    kept.retain(|e| e.share > 0.0);
    out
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

    /// Bodies well within a larger one's outline take no ellipse, and however many there are the
    /// shadow stays small; the order they come in makes no difference.
    #[test]
    fn the_shadow_stays_small_and_does_not_depend_on_the_order() {
        let housing = block(0.0, 0.0, [200.0, 100.0, 50.0]);
        let mut boxes = vec![housing];
        boxes.extend((0..300).map(|k| {
            block(
                f64::from(k % 20) * 6.0 - 57.0,
                f64::from(k / 20) * 4.0 - 28.0,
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

    /// The darkness of the darkest of the bodies' ellipses, each alone.
    fn darkest(boxes: &[Aabb3], reach: f64) -> Vec<f64> {
        let alone: Vec<_> = boxes.iter().map(|b| picture(&[*b], reach)).collect();
        (0..625)
            .map(|k| alone.iter().map(|a| a[k]).fold(0.0, f64::max))
            .collect()
    }

    /// Bodies that become larger than each other, and bodies as large as each other in any order.
    #[test]
    fn which_of_two_bodies_is_larger_makes_no_jump() {
        for (a, b) in [
            ([40.0, 40.0, 1.0], [40.0, 40.0, 100.0]),
            ([40.0, 20.0, 1.0], [20.0, 40.0, 60.0]),
            ([60.0, 8.0, 8.0], [34.0, 34.0, 10.0]),
        ] {
            for x in [0.0, 9.0] {
                let boxes = |more: f64| {
                    vec![
                        block(0.0, 0.0, a),
                        block(x, 2.0, [b[0] + more, b[1] + more, b[2]]),
                    ]
                };
                let (less, more) = (picture(&boxes(-1e-7), 60.0), picture(&boxes(1e-7), 60.0));
                let jump = change(&less, &more);
                assert!(jump < 1e-4, "{a:?} {b:?} at {x}: {jump}");
                let off = change(&less, &darkest(&boxes(-1e-7), 60.0));

                assert!(off < 0.06, "{a:?} {b:?} at {x}: {off} off the darker");
                let mut turned = boxes(0.0);
                turned.reverse();
                assert_eq!(triangles(&boxes(0.0), DARK), triangles(&turned, DARK));
            }
        }
    }

    /// Equal bodies on top of each other have one ellipse, and pushing one aside makes no jump.
    #[test]
    fn a_stack_has_the_shadow_of_one_body() {
        let stack = |aside: f64| -> Vec<Aabb3> {
            let plate = |k: u32| {
                let b = block(f64::from(k % 2) * aside, 0.0, [50.0, 30.0, 0.7]);
                let up = Vec3::new(0.0, 0.0, f64::from(k) * 0.7);
                Aabb3 {
                    min: b.min + up,
                    max: b.max + up,
                }
            };
            (0..20).map(plate).collect()
        };
        let one = triangles(&[block(0.0, 0.0, [50.0, 30.0, 0.7])], DARK);
        assert_eq!(triangles(&stack(0.0), DARK).len(), one.len());
        let jump = change(&picture(&stack(0.0), 40.0), &picture(&stack(1e-6), 40.0));
        assert!(jump < 0.012, "{jump}");
    }

    /// A tall body on a low larger one throws its shadow beyond the larger one's.
    #[test]
    fn a_larger_body_takes_no_shadow_from_beyond_its_own() {
        let low = block(0.0, 0.0, [60.0, 40.0, 10.0]);
        for (size, at) in [([20.0, 20.0, 300.0], 0.0), ([20.0, 20.0, 60.0], 18.0)] {
            let tall = block(at, 0.0, size);
            let (alone, both) = (picture(&[tall], 80.0), picture(&[low, tall], 80.0));
            let lost = alone.iter().zip(&both).map(|(a, b)| a - b);
            let lost = lost.fold(0.0, f64::max);
            assert!(lost < 0.03, "{size:?}: {lost}");
        }
        let tall = block(0.0, 0.0, [20.0, 20.0, 300.0]);
        let seen = seen(&triangles(&[low, tall], DARK), [43.1, 0.123]);
        assert!((seen - 0.277).abs() < 0.01, "{seen}");
        // A screw well within the plate it is in has none of its own.
        let screw = block(4.0, 3.0, [5.0, 5.0, 12.0]);
        assert_eq!(triangles(&[low, screw], DARK), triangles(&[low], DARK));
    }

    /// However many bodies have a faint ellipse, few are kept, and they give way to the coarser
    /// shadow bit by bit.
    #[test]
    fn many_faint_ellipses_are_few_and_show_no_jump() {
        let boxes = |t: f64, count: u32| {
            let mut all = vec![block(0.0, 0.0, [100.0, 100.0, 5.0])];
            all.extend((0..count).map(|k| {
                let side = 78.0 + t * 2.0 + f64::from(k % 7) * 0.1;
                block(f64::from(k) * 0.01, 0.0, [side, side, 5.0])
            }));
            all
        };
        for count in [71, 72, 73, 200, 1000] {
            for t in 0..12 {
                let (own, _) = bodies(&boxes(f64::from(t), count));
                assert!(own.len() <= KEPT, "{count} bodies at {t}: {}", own.len());
            }
        }
        let most = jump(11, 80.0, |t| boxes(t, 90));
        assert!(most < 0.012, "{most}");
    }

    /// Bodies that close in until they all lie over each other go over to the coarser shadow before
    /// too many pairs are to be looked at, bit by bit.
    #[test]
    fn many_bodies_over_each_other_show_no_jump() {
        let boxes = |t: f64| {
            let out = 1.2 - t * 0.1;
            let at = |k: u32| (f64::from(k % 7) - 3.0, f64::from(k / 7) - 3.0);
            let body = |k: u32| block(at(k).0 * 30.0 * out, at(k).1 * 30.0 * out, [30.0; 3]);
            (0..49).map(body).collect::<Vec<_>>()
        };
        let crowd: Vec<f64> = (0..=12).map(|t| bodies(&boxes(f64::from(t))).1).collect();
        assert!(crowd[0] == 0.0 && crowd[12] == 1.0, "{crowd:?}");
        for t in 0..=120 {
            let (kept, crowd) = bodies(&boxes(f64::from(t) * 0.1));
            assert!(crowd >= 1.0 || overlaps(&kept) < PAIRS * 1.25);
        }
        let most = jump(12, 140.0, boxes);
        assert!(most < 0.012, "{most}");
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
