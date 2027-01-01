//! A fillet round the point where two round bars cross (#24180 W142, AlexanderMech 21 Dec): they touch,
//! or almost, at one point between their ends, and the bead runs all the way round it.
//!
//! The two have no root edge. Seen along either bar the other lies on it as a round bar lies on a
//! plate, so the legs are read as they are there (`lying_run`): from the corner under the bar's
//! widest point, out along the one bar and up the side of the other. Between those four places the
//! toes run on over the bars as two closed curves, one on each, and the face spans from the one to
//! the other. The bead is a collar with that face, less both bars.

use std::f64::consts::{FRAC_PI_2, PI, SQRT_2, TAU};

use cad_geom::about_line::arc_under;
use cad_geom::det::DetMath;
use cad_geom::ring_passes::{PassPlace, RingSection, length_in_half, nose, ramp, square_size, way_out_of_half};
use cad_geom::round_toes::{RoundSkin, RunOut, rounded};
use cad_geom::track::{self, Skin};
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, BoolOp, EdgeSpec, FaceSpec, FaceSurface, SurfSpec, extrude_planar_regions, profiles, sew_touching_traced};
use solidcraft_weld_curved::ROOT_STRIPS;

use super::{
    BLEND_OVERLAP, BuiltWeld, END_FIT, Picked, ROOT_GAP, Result, TOUCH, WeldBuildRefusal, WeldNotice, arr, cross, dot, face_surface, fillet_faces,
    fillet_size, float_fill, lying, picked, row_of, toe_openings, toe_runs, vadd, vscale, vsub, vunit,
};
use crate::weld::WeldSettings;
use crate::weld_fillet::{ENDS_SHORTENED, FilletFace, FilletSize, PlacedSection, on_over_start, row_round};
use crate::weld_passes::{auto_layout, check_layout, pass_limits};
use crate::weld_tolerance::{Deviation, Joint, Sizes};

/// The least angle two bars cross at (its sine, 15 degrees): nearer in line they lie side by side.
const LEAST_CROSSING: f64 = 0.258_819_045_102_520_74;
/// Pieces of a toe curve over half the way round.
const PIECES: usize = 24;
/// Places round the crossing its toes are asked at whether they lie on their bars, and how many pieces lie between two
/// of them where a toe is drawn on its bar's skin.
const TOES: u32 = 64;
const DRAWN: u32 = 16;
/// Strips a convex or concave face is laid in, from toe to toe (over each half, where these differ).
const STRIPS: usize = 8;
/// Strips a blended toe is laid in.
const TOE_STRIPS: usize = 4;
/// How much of its last strip a blended toe is carried on past its end, and how far it is sunk there (mm): it
/// touches the bar there, and would else come out of it along a line the kernel cannot tell from the end itself.
const CARRY: f64 = 0.25;
const SUNK: f64 = 0.005;
/// How much a bar's skin still looks at the other bar where a blended toe ends (the cosine of 87 degrees, where the
/// [`LARGEST_LEG`] ends): from under its widest point the collar's straight side would come out of the bar.
const LEAST_UP: f64 = 0.05;
/// How far past each toe the face runs on into its bar, over its width.
const PAST: f64 = 0.1;

/// How far past each toe, over the face's width, a penetration's root starts on the face carried on: inside the bar,
/// so that the root comes to no edge of the bead a second time.
const TUCK: f64 = 0.02;
/// How far over the face's middle, over its width, the outer side of the root's tube runs, in the air.
const OVER: f64 = 0.25;

/// A half of the ring that is not there.
const NOT_ROUND: WeldBuildRefusal = WeldBuildRefusal::NotBuiltYet("a fillet round these bars");

/// Where round the crossing the passes' tubes have their seams: away from the bead's own, along the bars.
const PASS_SEAM: f64 = 0.3;

/// The largest leg, over the thinner bar's radius. Up to a leg of the whole radius (the toe where the
/// bar is widest) the collar lies in the bars past its toes; but the toe's curve, laid out by how far
/// across the bar it runs, gets a kink there, which its cubic pieces do not follow.
/// shortcut: to 0.95, worked out for bars of 1 to 1 up to 1 to 17 crossing at 15 to 90 degrees;
/// upgrade to toes laid out by the angle round the bar when a larger leg is asked for.
const LARGEST_LEG: f64 = 0.95;

/// A round bar's skin: a point of its axis, the axis, its radius.
pub(super) type Bar = ([f64; 3], [f64; 3], f64);

/// How far `p` lies outside a bar's skin (negative: in the bar).
pub(super) fn off_skin(&(o, a, r): &Bar, p: [f64; 3]) -> f64 {
    let w = vsub(p, o);
    let off = vsub(w, vscale(a, dot(w, a)));
    dot(off, off).sqrt() - r
}

/// Where two bars cross: the first bar's point nearest the second, the way from the first to the
/// second, how far apart they are there, and both bars.
pub(super) struct Crossing {
    at: [f64; 3],
    out: [f64; 3],
    gap: f64,
    bars: [Bar; 2],
    /// Their places among the parts.
    pub(super) parts: [usize; 2],
    /// The sine of the angle they cross at.
    sine: f64,
}

/// The crossing the round faces picked name: two bars' sides, or one and the bar it crosses
/// nearest the click. `None` for any other picks, bars that lie side by side, run into each other,
/// or cross past an end of one.
pub(super) fn crossing(line: &[Picked], parts: &[(&str, &Body)]) -> Option<Crossing> {
    crossings(line, parts).into_iter().next()
}

/// [`crossing`], and where the sides of more than two bars are picked every two of them that cross.
pub(super) fn crossings(line: &[Picked], parts: &[(&str, &Body)]) -> Vec<Crossing> {
    let bar = |part: usize, face: usize| match face_surface(parts.get(part)?.1, face)? {
        FaceSurface::Cylinder { origin, axis, radius } => Some((arr(origin), arr(axis.vec()), radius)),
        _ => None,
    };
    if line.iter().any(|p| p.edge) {
        return Vec::new();
    }
    let Some((first, one)) = line.first().and_then(|p| Some((p, bar(p.part, p.index)?))) else { return Vec::new() };
    if let Some(other) = line.iter().find(|p| p.part != first.part) {
        if bar(other.part, other.index).is_none() {
            return Vec::new();
        }
        let bars: Vec<(usize, Bar)> = line.iter().filter_map(|p| Some((p.part, bar(p.part, p.index)?))).collect();
        let mut found: Vec<Crossing> = Vec::new();
        for (i, &(a, one)) in bars.iter().enumerate() {
            for &(b, two) in bars.iter().skip(i + 1) {
                if a != b && !found.iter().any(|c| c.parts == [a, b] || c.parts == [b, a]) {
                    found.extend(crossed([one, two], [a, b], parts));
                }
            }
        }
        return found;
    }
    // one bar picked: how far a part lies from the click
    let far = |o: usize| first.at.map_or(0.0, |at| super::distance(parts[o].1, at));
    let nearest = (0..parts.len())
        .filter(|&o| o != first.part && !super::boxes_beyond(parts[first.part].1, parts[o].1, super::NEIGHBOUR_REACH))
        .flat_map(|o| (0..parts[o].1.face_count()).map(move |f| (o, f)))
        .filter_map(|(o, f)| crossed([one, bar(o, f)?], [first.part, o], parts))
        .filter(|c| c.gap <= super::NEIGHBOUR_REACH)
        .map(|c| (far(c.parts[1]), c))
        .min_by(|(d, a), (e, b)| d.total_cmp(e).then(a.gap.total_cmp(&b.gap)));
    // a click nearer another part its side makes a joint with (a post's, by the plate it stands on)
    // means that joint, not the bar that crosses farther up
    let elsewhere = |&(d, ref c): &(f64, Crossing)| {
        let joint = first.at.and_then(|at| super::face_as_faces(first, at, parts)).and_then(|[_, q]| super::face_at(parts, q));
        joint.is_some_and(|(o, ..)| o != c.parts[1] && far(o) < d)
    };
    nearest.filter(|found| !elsewhere(found)).map(|(_, c)| c).into_iter().collect()
}

/// [`crossing`] of two bars' skins.
fn crossed(bars: [Bar; 2], of: [usize; 2], parts: &[(&str, &Body)]) -> Option<Crossing> {
    let [(o1, a1, r1), (o2, a2, r2)] = bars;
    let square = cross(a1, a2);
    let sine = dot(square, square).sqrt();
    if sine < LEAST_CROSSING {
        return None;
    }
    let n = vscale(square, 1.0 / sine);
    let between = vsub(o2, o1);
    let out = if dot(between, n) < 0.0 { vscale(n, -1.0) } else { n };
    let gap = dot(between, out) - r1 - r2;
    if gap < -TOUCH {
        return None;
    }
    // the point of the first axis nearest the second
    let along = dot(cross(between, a2), n) / sine;
    let at = vadd(vadd(o1, vscale(a1, along)), vscale(out, r1));
    // there each bar has its skin (its end is not short of the crossing), and it is the outside
    let on = [(at, out), (vadd(at, vscale(out, gap)), vscale(out, -1.0))];
    let faces_other = |k: usize| {
        let (p, n) = on[k];
        let body = parts[of[k]].1;
        body.face_within(p.into(), 2.0 * TOUCH)
            .ok()
            .flatten()
            .and_then(|f| body.face_normal_at(f, p.into()).ok().flatten())
            .is_some_and(|m| dot(arr(m), n) > 0.99)
    };
    // (the second axis turned so that the way round from the first runs counter-clockwise about `out`)
    let bars = [bars[0], (o2, if dot(out, n) < 0.0 { vscale(a2, -1.0) } else { a2 }, r2)];
    (faces_other(0) && faces_other(1)).then_some(Crossing { at, out, gap: gap.max(0.0), bars, parts: of, sine })
}

/// The end of a bar beside the crossing, where the bead stops (a mesh's outer wire, B19-1): a point of
/// its flat end, the way out of it, the bar's axis that way, and which bar it is.
struct WireEnd {
    at: [f64; 3],
    n: [f64; 3],
    axis: [f64; 3],
    bar: usize,
}

impl WireEnd {
    /// How far past the end `p` lies.
    fn past(&self, p: [f64; 3]) -> f64 {
        dot(vsub(p, self.at), self.n)
    }
}

/// The bead's toes and size on a crossing, worked out once for its curves.
struct Collar<'c> {
    on: &'c Crossing,
    /// The leg on each bar.
    legs: [f64; 2],
    /// How far across each bar its toe lies down its side.
    sides: [f64; 2],
    /// How high the face bows over the line from toe to toe (negative: dips under it), or each half of it over
    /// its own half of that line, the first bar's first.
    bows: [f64; 2],
    halved: bool,
    /// How far each toe runs out over its bar; `None`: sharp.
    runs: toe_runs::RunOuts,
}

impl Collar<'_> {
    /// The point `across` the second bar and `other` across the first, `up` from the first's crest.
    fn place(&self, across: f64, other: f64, up: f64) -> [f64; 3] {
        let [(_, a1, _), (_, a2, _)] = self.on.bars;
        let flat = vadd(vscale(a1, across / self.on.sine), vscale(a2, other / self.on.sine));
        vadd(vadd(self.on.at, flat), vscale(self.on.out, up))
    }

    /// How far a bar's skin of radius `r` has dropped from its crest, `across` it.
    fn drop(r: f64, across: f64) -> f64 {
        r - (r * r - across * across).max(0.0).sqrt()
    }

    /// The two toes at `t` round the crossing (0 to a whole turn, from along the first bar).
    fn toes(&self, t: f64) -> [[f64; 3]; 2] {
        let [(_, _, r1), (_, _, r2)] = self.on.bars;
        let (sin, cos) = (t.det_sin(), t.det_cos());
        let (low, high) = (self.sides[0] * sin, self.sides[1] * cos);
        [
            self.place((r2 + self.legs[0]) * cos, low, -Self::drop(r1, low)),
            self.place(high, (r1 + self.legs[1]) * sin, self.on.gap + Self::drop(r2, high)),
        ]
    }

    /// Whether the face is flat from toe to toe.
    fn flat(&self) -> bool {
        self.bows == [0.0; 2]
    }

    /// How deep the face dips under the line from toe to toe.
    fn dip(&self) -> f64 {
        self.bows.iter().fold(0.0, |dip, &bow| dip.max(-bow))
    }

    /// How many strips the face between its toes is laid in.
    fn strips(&self) -> usize {
        match (self.flat(), self.halved) {
            (true, _) => 1,
            (_, true) => 2 * STRIPS,
            (_, false) => STRIPS,
        }
    }

    /// The face's point `v` of the way from the first bar's toe (0) to the second's (1), and past
    /// them, at `t`.
    fn face(&self, t: f64, v: f64) -> [f64; 3] {
        self.bowed(self.toes(t), if self.flat() { None } else { self.out(t) }, v)
    }

    /// [`Collar::face`] between `toes`, the way out of the bead there `out`.
    fn bowed(&self, [a, b]: [[f64; 3]; 2], out: Option<[f64; 3]>, v: f64) -> [f64; 3] {
        let chord = vadd(a, vscale(vsub(b, a), v));
        let (bow, of) = match (self.halved, v < 0.5) {
            (false, _) => (self.bows[0], v),
            (true, true) => (self.bows[0], 2.0 * v),
            (true, false) => (self.bows[1], 2.0 * v - 1.0),
        };
        if bow == 0.0 || !(0.0..=1.0).contains(&v) {
            return chord;
        }
        let Some(n) = out else { return chord };
        vadd(chord, vscale(n, 4.0 * bow * of * (1.0 - of)))
    }

    /// The skin of a bar, seen from the other.
    fn skin(&self, bar: usize) -> RoundSkin {
        let (_, axis, radius) = self.on.bars[bar];
        let (crest, up) =
            if bar == 0 { (self.on.at, self.on.out) } else { (vadd(self.on.at, vscale(self.on.out, self.on.gap)), vscale(self.on.out, -1.0)) };
        RoundSkin { crest: crest.into(), axis: axis.into(), up: up.into(), radius }
    }

    /// Where the toe on a bar ends at `t`, run out `run` over it.
    fn run_out(&self, bar: usize, t: f64, run: f64) -> Option<RunOut> {
        self.skin(bar).run_out(&|t| self.toes(t)[bar].into(), t, run)
    }

    /// The toe on a bar at `t`, blended into the face from `run` past it: its end, the points from there to where the
    /// face takes over, and how far over the face from that toe (0 to a half) that is. `None` where it does not fit.
    fn blended(&self, bar: usize, t: f64, run: f64) -> Option<(RunOut, Vec<Vec3>, f64)> {
        let end = self.run_out(bar, t, run)?;
        if dot(arr(end.normal), arr(self.skin(bar).up)) < LEAST_UP {
            return None;
        }
        let (toes, out) = (self.toes(t), if self.flat() { None } else { self.out(t) });
        let face = |v: f64| Vec3::from(self.bowed(toes, out, if bar == 0 { v } else { 1.0 - v }));
        let (points, from) = rounded(&end, &face, TOE_STRIPS)?;
        Some((end, points, from))
    }

    /// Where the bead ends on each bar at `t`: its toes, or where these have run out to.
    fn brims(&self, t: f64) -> [[f64; 3]; 2] {
        let toes = self.toes(t);
        [0, 1].map(|bar| self.runs[bar].and_then(|run| self.run_out(bar, t, run)).map_or(toes[bar], |end| arr(end.at)))
    }

    /// The face at `t` with its blended toes, from in the first bar to in the second.
    fn profile(&self, t: f64) -> Option<Vec<[f64; 3]>> {
        let [(_, _, r1), (_, _, r2)] = self.on.bars;
        // from in the bar to where the face takes over, and how far over it from that toe that is
        let side = |bar: usize| -> Option<(Vec<[f64; 3]>, f64)> {
            let Some(run) = self.runs[bar] else {
                let [past, toe] = if bar == 0 { [-PAST, 0.0] } else { [1.0 + PAST, 1.0] };
                return Some((vec![self.face(t, past), self.face(t, toe)], 0.0));
            };
            let (end, points, from) = self.blended(bar, t, run)?;
            let (at, into) = (arr(end.at), vscale(arr(end.normal), -1.0));
            let next = arr(*points.get(1)?);
            let over = vadd(vadd(at, vscale(vsub(at, next), CARRY)), vscale(into, SUNK));
            let mut side = vec![vadd(over, vscale(into, PAST * r1.min(r2))), over];
            side.extend(points.into_iter().skip(1).map(arr));
            Some((side, from))
        };
        let ((mut points, from), (far, to)) = (side(0)?, side(1)?);
        let strips = self.strips();
        // (one of its places is the middle, where two halves meet)
        points.extend((1..strips).map(|k| {
            let share = 2.0 * k as f64 / strips as f64;
            self.face(t, if share <= 1.0 { from + (0.5 - from) * share } else { 0.5 + (0.5 - to) * (share - 1.0) })
        }));
        points.extend(far.into_iter().rev());
        Some(points)
    }

    /// Whether an edge of `body`, the first bar (0) or the second, lies on its skin under the bead: an opening there,
    /// however narrow, whether the toe runs over it or not. (Not one between two faces of the skin itself: its seam.)
    fn opened(&self, bar: usize, body: &Body) -> bool {
        let (o, axis, r) = self.on.bars[bar];
        let toe: Vec<[f64; 3]> = (0..=TOES * DRAWN).map(|k| self.brims(TAU * f64::from(k) / f64::from(TOES * DRAWN))[bar]).collect();
        let Some((skin, toe)) = Skin::new(o, axis, Some(r)).and_then(|skin| Some((skin, skin.drawn(&toe, END_FIT)?))) else { return true };
        let own = |f: &u32| toe_openings::skin(body, *f as usize).is_some_and(|of| toe_openings::alike(&of, &skin));
        body.edge_faces_and_points().iter().filter(|(faces, _)| !faces.iter().all(own)).any(|(_, points)| {
            let points: Vec<[f64; 3]> = points.iter().map(|&p| arr(p)).collect();
            let Some(edge) = skin.drawn(&points, END_FIT) else { return false };
            let under = edge.first().is_some_and(|&p| track::encloses(&toe, p, skin.turn()));
            under || !track::crossed(&toe, &[edge], skin.turn(), TOUCH).is_empty()
        })
    }

    /// The way out of the bead at `t`: square to the line from toe to toe and to the way round.
    fn out(&self, t: f64) -> Option<[f64; 3]> {
        let step = 1.0e-3;
        let middle = |t: f64| {
            let [a, b] = self.toes(t);
            vscale(vadd(a, b), 0.5)
        };
        let round = vsub(middle(t + step), middle(t - step));
        let [a, b] = self.toes(t);
        let n = vunit(cross(round, vsub(b, a)))?;
        let away = vsub(middle(t), self.on.at);
        Some(if dot(n, away) < 0.0 { vscale(n, -1.0) } else { n })
    }

    /// The points of a penetration's root at `t`, from the first bar's toe to the second's ([`TUCK`] past both), its
    /// middle `deep` from the face square under the corner the legs are measured from: beside the crossing under each
    /// bar's widest point, and on from the one to the other between. The bars are nearer each other than it is deep
    /// further in, where the bead fills the space between them all the same.
    fn root(&self, t: f64, deep: f64) -> Option<Vec<[f64; 3]>> {
        let [a, b] = self.toes(t).map(Vec3::from);
        let past = (b - a) * TUCK;
        let arc = arc_under(a - past, b + past, self.corner(t).into(), self.out(t)?.into(), deep + self.dip(), ROOT_STRIPS)?;
        // (short of the crossing's middle, where it would run into the other side's)
        let outward = vsub(vscale(vadd(arr(a), arr(b)), 0.5), self.on.at);
        let points: Vec<[f64; 3]> = arc.into_iter().map(arr).collect();
        points.iter().all(|&p| dot(vsub(p, self.on.at), outward) > 0.0).then_some(points)
    }

    /// The corner the legs are measured from at `t`, under each bar's widest point.
    fn corner(&self, t: f64) -> [f64; 3] {
        let [(_, _, r1), (_, _, r2)] = self.on.bars;
        let (sin, cos) = (t.det_sin(), t.det_cos());
        self.place(r2 * cos, r1 * sin, self.on.gap * sin * sin)
    }

    /// The bead's section at `t`, as its passes and its ends are laid out in it.
    fn section(&self, t: f64) -> Option<RingSection> {
        let bow = self.bows.iter().fold(0.0_f64, |high, &bow| high.max(bow));
        Some(RingSection { toes: self.toes(t).map(Vec3::from), corner: self.corner(t).into(), out: self.out(t)?.into(), bow })
    }

    /// A tube all the way round the crossing with the outline of the pass at `place` for its section, open past the bead's
    /// own sides.
    fn pass_tube(&self, place: &PassPlace) -> Option<Body> {
        let spare = self.runs.iter().flatten().fold(0.0_f64, |run, &r| run.max(r));
        let around = |t: f64| self.section(t + PASS_SEAM)?.pass(place, spare);
        if !(0..4 * PIECES).all(|k| around(TAU * k as f64 / (4 * PIECES) as f64).is_some()) {
            return None;
        }
        let around = &around;
        let mut rails: Vec<Box<dyn Fn(f64) -> [f64; 3] + '_>> = Vec::new();
        // (the first again as the last: the outline is closed)
        for k in (0..PassPlace::CORNERS).chain([0]) {
            rails.push(Box::new(move |t| around(t).map_or(self.on.at, |points| arr(points[k]))));
        }
        Some(sew_touching_traced(&ruled(&rails).1).ok()?.0)
    }

    /// `beads` in the passes of `layout` (how many in each layer, the root's first), layers side by side with `upright`:
    /// a later pass laps over the ones before it, and together they are the bead. `None` where the kernel does not cut them.
    fn in_passes(&self, layout: &[u32], upright: bool, beads: &[Body]) -> Option<Vec<Body>> {
        let layers = layout.len();
        let places = layout.iter().enumerate().flat_map(|(layer, &of)| (0..of).map(move |at| PassPlace { layer, layers, at, of, upright }));
        // (the first pass is what the others leave)
        let tubes: Vec<Body> = places.skip(1).map(|place| self.pass_tube(&place)).collect::<Option<_>>()?;
        let mut all = Vec::new();
        for bead in beads {
            let (mut rest, mut laid) = (Some(bead.clone()), Vec::new());
            for tube in tubes.iter().rev() {
                let Some(now) = rest.take() else { break };
                let Some(pass) = solidcraft_kernel::boolean(&now, tube, BoolOp::Intersect).ok()? else {
                    rest = Some(now);
                    continue;
                };
                laid.push(pass);
                rest = solidcraft_kernel::boolean(&now, tube, BoolOp::Cut).ok()?;
            }
            laid.extend(rest);
            laid.reverse();
            super::keep_passes(&laid);
            all.extend(laid);
        }
        Some(all)
    }

    /// What a shaped `end` of a length takes off it: the length ends at `tip` and is whole from `inner` on (places round
    /// the crossing); `sector` is the room over both. A taper is a flat ramp up from the corner, a round end a quarter of an
    /// ellipsoid about the crossing.
    fn end_off(&self, sector: &Body, [tip, inner]: [f64; 2], end: End) -> Option<Body> {
        let (at, corner) = (self.section(tip)?, Vec3::from(self.corner(inner)));
        if end == End::Taper {
            let over = Plane::from_normal(at.corner, ramp(&at, corner)?)?;
            return solidcraft_kernel::half_space(sector, &over, true).ok()?.0;
        }
        // (the face's middle in the middle: the sector ends in the plane through it)
        let ([a, b], face) = (self.brims(inner), |v: f64| self.face(inner, v));
        let whole = [a, face(0.25), face(0.5), face(0.75), b].map(Vec3::from);
        let centre = vadd(self.on.at, vscale(self.on.out, 0.5 * self.on.gap));
        let [x, y, z] = nose(centre.into(), self.on.out.into(), &whole, at.corner)?;
        let row = |v: Vec3, w: f64| [v.x, v.y, v.z, w];
        let ball = profiles::ball([0.0; 3], 1.0, Some(&[row(x, 0.0), row(y, 0.0), row(z, 0.0), row(centre.into(), 1.0)])).ok()?;
        solidcraft_kernel::boolean(sector, &ball, BoolOp::Cut).ok()?
    }

    /// A tube all the way round the crossing whose inner side is the root of a penetration `deep` and whose outer side
    /// runs in the air over the face: what is taken off the bars, so that the bead is cut off at what is left of them.
    fn tube(&self, deep: f64) -> Option<Body> {
        // up over the face, and back under it to where it starts
        let around = |t: f64| -> Option<Vec<[f64; 3]>> {
            let root = self.root(t, deep)?;
            let (a, b) = (*root.first()?, *root.last()?);
            let wide = dot(vsub(b, a), vsub(b, a)).sqrt();
            let over = vadd(vscale(vadd(a, b), 0.5), vscale(self.out(t)?, OVER * wide));
            Some([a, over].into_iter().chain(root.into_iter().rev()).collect())
        };
        if !(0..4 * PIECES).all(|k| around(TAU * k as f64 / (4 * PIECES) as f64).is_some()) {
            return None;
        }
        let around = &around;
        let mut rails: Vec<Box<dyn Fn(f64) -> [f64; 3] + '_>> = Vec::new();
        for k in 0..ROOT_STRIPS + 3 {
            rails.push(Box::new(move |t| around(t).and_then(|p| p.get(k).copied()).unwrap_or(self.on.at)));
        }
        Some(sew_touching_traced(&ruled(&rails).1).ok()?.0)
    }

    /// Whether the round skin of `body`, the bar of `end`, goes on just past it somewhere over the width of its toe: the
    /// flat face is then a side of a slot or a notch in the bar, and not where the bar ends.
    fn goes_on(&self, end: &WireEnd, body: &Body) -> bool {
        const PLACES: i32 = 16;
        let (_, _, r) = self.on.bars[end.bar];
        let beyond = |k: i32| {
            let across = self.sides[end.bar] * f64::from(k) / f64::from(PLACES);
            let drop = Self::drop(r, across);
            let p = if end.bar == 0 { self.place(0.0, across, -drop) } else { self.place(across, 0.0, self.on.gap + drop) };
            // (farther past it than the faces are asked within)
            Vec3::from(vadd(p, vscale(end.axis, (4.0 * TOUCH - end.past(p)) / dot(end.axis, end.n))))
        };
        let points: Vec<Vec3> = (-PLACES..=PLACES).map(beyond).collect();
        body.points_within_faces(&points, 2.0 * TOUCH).unwrap_or_default().contains(&true)
    }

    /// The bars' ends that the toes run past: the flat faces across a bar that the line along its crest
    /// comes out at.
    fn ends(&self, parts: &[(&str, &Body)]) -> Vec<WireEnd> {
        let crests = [self.on.at, vadd(self.on.at, vscale(self.on.out, self.on.gap))];
        let toes: Vec<[f64; 3]> = (0..96).flat_map(|k| self.brims(TAU * f64::from(k) / 96.0)).collect();
        let mut ends = Vec::new();
        for bar in [0, 1] {
            let (body, (_, axis, _)) = (parts[self.on.parts[bar]].1, self.on.bars[bar]);
            for f in 0..body.face_count() {
                let Some((n, plane)) = body.face_plane_normal(f).ok().flatten().zip(body.planar_face(f)) else { continue };
                let (n, along) = (n.value, dot(axis, n.value));
                if along.abs() < 1e-6 {
                    continue;
                }
                let at = vadd(crests[bar], vscale(axis, dot(vsub(arr(plane.origin), crests[bar]), n) / along));
                let end = WireEnd { at, n, axis: vscale(axis, along.signum()), bar };
                if end.past(crests[bar]) < 0.0
                    && toes.iter().any(|&p| end.past(p) > TOUCH)
                    && body.point_lies_on_face(f, at.into(), TOUCH).ok().flatten().is_some()
                    && !self.goes_on(&end, body)
                {
                    ends.push(end);
                }
            }
        }
        ends
    }

    /// Whether the face between the toes stays off both bars.
    fn clears(&self) -> bool {
        (0..48).all(|k| {
            let t = TAU * f64::from(k) / 48.0;
            [0.1, 0.3, 0.5, 0.7, 0.9].into_iter().all(|v| {
                let p = self.face(t, v);
                self.on.bars.iter().all(|bar| off_skin(bar, p) > 0.0)
            })
        })
    }

    /// The collar: the solid inside the face, run on into both bars past the toes and from there
    /// straight on, to a flat end inside each, `more` farther in where there is room for it.
    fn tool(&self, more: f64) -> Result<Body> {
        let [(_, _, r1), (_, _, r2)] = self.on.bars;
        let strips = self.strips();
        let sharp = self.runs == [None; 2];
        // the face's places from in the first bar to in the second
        let places = if sharp {
            if strips == 1 { 2 } else { strips + 3 }
        } else {
            let places = self.profile(0.0).map_or(0, |p| p.len());
            if places == 0 || !(0..4 * PIECES).all(|k| self.profile(TAU * k as f64 / (4 * PIECES) as f64).is_some_and(|p| p.len() == places)) {
                return Err(WeldBuildRefusal::NotBuiltYet("blended toes on a fillet round these bars"));
            }
            places
        };
        let point = |t: f64, k: usize| {
            if !sharp {
                return self.profile(t).and_then(|p| p.get(k).copied()).unwrap_or(self.on.at);
            }
            let v = if k == 0 {
                -PAST
            } else if k + 1 == places {
                1.0 + PAST
            } else {
                (k - 1) as f64 / strips as f64
            };
            self.face(t, v)
        };
        // the flat ends: under all of the lower curve, over all of the upper one
        let up = |p: [f64; 3]| dot(vsub(p, self.on.at), self.on.out);
        let level_of = |place: usize| (0..4 * PIECES).map(move |k| (TAU * k as f64 / (4 * PIECES) as f64, place));
        let low = level_of(0).map(|(t, k)| up(point(t, k))).fold(f64::INFINITY, f64::min) - 0.1 * r1.min(r2);
        let high = level_of(places - 1).map(|(t, k)| up(point(t, k))).fold(f64::NEG_INFINITY, f64::max) + 0.1 * r1.min(r2);
        if low <= -2.0 * r1 || high >= self.on.gap + 2.0 * r2 {
            return Err(WeldBuildRefusal::NotBuiltYet("a fillet as large as the bars it runs round"));
        }
        // (as far under a bar's middle as it starts over it, the collar's straight side is still in the bar)
        let farther = |reach: f64, r: f64| reach + more.min(2.0 * (r - reach)).max(0.0);
        let (low, high) = (-farther(-low, r1), self.on.gap + farther(high - self.on.gap, r2));
        let level = |p: [f64; 3], to: f64| vadd(p, vscale(self.on.out, to - up(p)));
        let (point, level) = (&point, &level);
        let mut rails: Vec<Box<dyn Fn(f64) -> [f64; 3] + '_>> = Vec::new();
        rails.push(Box::new(move |t| level(point(t, 0), low)));
        for k in 0..places {
            rails.push(Box::new(move |t| point(t, k)));
        }
        rails.push(Box::new(move |t| level(point(t, places - 1), high)));
        let (halves, mut faces) = ruled(&rails);
        // the flat ends, each looking out of the collar
        let (Some([b1, b2]), Some([t1, t2])) = (halves.first(), halves.last()) else {
            return Err(WeldBuildRefusal::NotBuiltYet("a fillet round these bars"));
        };
        faces.push(FaceSpec { loops: vec![vec![b2.reversed(), b1.reversed()]], surface: SurfSpec::Plane, probe: None });
        faces.push(FaceSpec { loops: vec![vec![t1.clone(), t2.clone()]], surface: SurfSpec::Plane, probe: None });
        Ok(sew_touching_traced(&faces)?.0)
    }

    /// The radius round the crossing inside which the bars are nearer than a root gap: left out, for
    /// the bead would close to nothing there. None for bars that far apart already.
    fn core(&self) -> Option<f64> {
        let left = ROOT_GAP - self.on.gap;
        if left <= 0.0 {
            return None;
        }
        let [(_, a1, r1), (_, a2, r2)] = self.on.bars;
        // how fast they part, the slowest way: between the bars where they cross at a slant
        let beside = cross(self.on.out, a1);
        let slowest = (0..180)
            .map(|k| {
                let t = PI * f64::from(k) / 180.0;
                let d = vadd(vscale(a1, t.det_cos()), vscale(beside, t.det_sin()));
                let across = |a: [f64; 3]| 1.0 - dot(d, a) * dot(d, a);
                across(a1) / (2.0 * r1) + across(a2) / (2.0 * r2)
            })
            .fold(f64::INFINITY, f64::min);
        Some((left / slowest).sqrt())
    }
}

/// The strips from each of the closed curves `rails` to the next, looking out where these run round
/// counter-clockwise and up; and the curves, each in two halves, so every face has edges of its own.
fn ruled(rails: &[Box<dyn Fn(f64) -> [f64; 3] + '_>]) -> (Vec<[EdgeSpec; 2]>, Vec<FaceSpec>) {
    let halves: Vec<[EdgeSpec; 2]> = rails.iter().map(|rail| [half(rail.as_ref(), 0.0), half(rail.as_ref(), PI)]).collect();
    let mut faces = Vec::new();
    for (pair, rail) in halves.windows(2).zip(rails.windows(2)) {
        let ([low, high], [on_low, on_high]) = (pair, rail) else { continue };
        for (k, (a, b)) in low.iter().zip(high).enumerate() {
            let (from, to) = (PI * k as f64, PI * (k + 1) as f64);
            let end = |t: f64| (Vec3::from(on_low(t)), Vec3::from(on_high(t)));
            let ((a0, b0), (a1, b1)) = (end(from), end(to));
            faces.push(FaceSpec {
                loops: vec![vec![a.clone(), EdgeSpec::Line { a: a1, b: b1 }, b.reversed(), EdgeSpec::Line { a: b0, b: a0 }]],
                surface: SurfSpec::Ruled { a: a.clone(), b: b.clone() },
                probe: None,
            });
        }
    }
    (halves, faces)
}

/// Half a turn of the closed curve `rail` from `from`, in [`PIECES`] cubic pieces along its rates.
fn half(rail: &dyn Fn(f64) -> [f64; 3], from: f64) -> EdgeSpec {
    let h = PI / PIECES as f64;
    let step = 1.0e-4;
    // (the join of the two halves is one point, not two a rounding apart)
    let at = |k: usize| if from > 0.0 && k == PIECES { 0.0 } else { from + h * k as f64 };
    let arm = |k: usize| vscale(vsub(rail(at(k) + step), rail(at(k) - step)), h / 3.0 / (2.0 * step));
    let mut ctrl = vec![Vec3::from(rail(at(0)))];
    for k in 0..PIECES {
        let (p, q) = (rail(at(k)), rail(at(k + 1)));
        ctrl.extend([vadd(p, arm(k)), vsub(q, arm(k + 1)), q].map(Vec3::from));
    }
    EdgeSpec::Chain { degree: 3, ctrl: ctrl.into() }
}

/// The fillet of `s` round each crossing its picks name, with its From/To and intermittent lengths
/// laid along the middle of its face, from along the first bar picked. `None` where the picks name
/// no crossing ([`crossing`]).
/// shortcut: beads of crossings nearer each
/// other than they are wide are not joined, and the Weld panel edits the first one's lengths, as a
/// floating weld's first path's.
pub(super) fn fillet_round(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Result<BuiltWeld>> {
    round_each(s, parts, None)
}

/// A fillet on both sides whose other side is a fillet of its own, round each crossing its picks name (H71): the ring is
/// parted along the first bar, the arrow side where the click lies beside it, and each half has its own size, face and
/// passes, and its own From/To and intermittent lengths, both from the first bar's one end. `None` for any other weld.
pub(super) fn on_each_side(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Result<BuiltWeld>> {
    let (arrow, other) = s.sides_apart()?;
    if arrow.weld_type != "fillet" || other.weld_type != "fillet" {
        return None;
    }
    let half = |one: WeldSettings, far: bool| {
        // (the crossing the weld is picked at, whichever side)
        round_each(&WeldSettings { picks: s.picks.clone(), ..one }, parts, Some(far))
    };
    let near = half(arrow, false)?;
    let mut far = half(other, true)?;
    Some(near.map(|mut built| {
        if let Ok(far) = &mut far {
            super::sides_in_passes(&mut built.notices, &mut far.notices);
        }
        let own = built.notices.len();
        super::other_side_added(&mut built, far, false);
        super::other_side::as_behind(built.notices.iter_mut().skip(own));
        built
    }))
}

/// [`fillet_round`], of the ring round each crossing all of it, or the half on the arrow side (`false`) or the other.
fn round_each(s: &WeldSettings, parts: &[(&str, &Body)], half: Option<bool>) -> Option<Result<BuiltWeld>> {
    if s.weld_type != "fillet" {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let mut found = crossings(&line, parts);
    if found.is_empty() {
        return None;
    }
    // (two bars over and under a third cross as well, a bar apart: no weld there)
    if found.iter().any(|on| too_far(s, on).is_none()) {
        found.retain(|on| too_far(s, on).is_none());
    }
    let left = line.iter().filter(|p| !found.iter().any(|on| on.parts.contains(&p.part))).count();
    // (the first bar's click first)
    let parted = |on: &Crossing, other: bool| {
        let clicks = on.parts.iter().flat_map(|part| line.iter().filter(move |p| p.part == *part)).filter_map(|p| p.at);
        let (at, out) = (Vec3::from(on.at), Vec3::from(on.out));
        Plane::from_normal(at, way_out_of_half(at, out, on.bars[0].1.into(), clicks.map(Vec3::from), other)).ok_or(NOT_ROUND)
    };
    let one = |on: &Crossing| {
        let half = half.map(|other| parted(on, other).map(|plane| (plane, other))).transpose()?;
        build(s, parts, on, half.as_ref())
    };
    let beads: Result<Vec<BuiltWeld>> = found.iter().map(one).collect();
    Some(beads.map(|beads| {
        let mut all = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
        for (k, bead) in beads.into_iter().enumerate() {
            all.bodies.extend(bead.bodies);
            for notice in bead.notices {
                let told = matches!(
                    notice,
                    WeldNotice::FilletApart(_)
                        | WeldNotice::SizeReduced { .. }
                        | WeldNotice::Curved(_)
                        | WeldNotice::PenetrationNotDrawn
                        | WeldNotice::PenetrationTooSmall { .. }
                        | WeldNotice::PenetrationHeld { .. }
                        | WeldNotice::PassesNotShown
                );
                // (each crossing's own length: the weld list adds them up)
                let length = matches!(notice, WeldNotice::PathLength { .. });
                if k == 0 || length || (told && !all.notices.contains(&notice)) {
                    all.notices.push(notice);
                }
            }
        }
        if left > 0 {
            all.notices.push(WeldNotice::PicksSkipped { count: left });
        }
        all
    }))
}

/// The layout of the passes the bead of `collar` is laid in, and what the user is told of it, as [`super::passes_at`] has
/// them, its section read as between flat faces square to each other, as its legs are; `leg` the longer one asked. None for
/// one pass.
fn passes_laid(s: &WeldSettings, collar: &Collar, leg: f64, told: &mut Vec<WeldNotice>) -> Result<Option<(Vec<u32>, Vec<WeldNotice>)>> {
    let mut tell = Vec::new();
    let layout = if s.passes_shown && !s.passes.is_empty() {
        s.passes.clone()
    } else {
        let limits = pass_limits(s.process.as_deref(), s.position.as_deref(), true);
        let (high, wide, area) = square_size(collar.legs, collar.bows);
        let size = if s.passes_vertical { (wide, high, area) } else { (high, wide, area) };
        let Some(layout) = auto_layout(true, size.0, size.1, area, leg, limits.as_ref(), s.pass_height) else {
            if super::more_side_by_side(s, size, Some(leg)) {
                told.push(WeldNotice::MoreSideBySide);
            }
            return Ok(None);
        };
        if let (None, Some(l)) = (s.pass_height, limits) {
            tell.push(WeldNotice::PassesByThemselves { passes: layout.iter().sum(), limit: l.fillet, table: l.table });
        }
        layout
    };
    check_layout(&layout)?;
    if layout.iter().sum::<u32>() <= 1 {
        return Ok(None);
    }
    tell.push(WeldNotice::PassLayout { layout: layout.clone() });
    Ok(Some((layout, tell)))
}

/// The refusal of a fillet at a crossing whose bars lie farther apart than it may bridge.
fn too_far(s: &WeldSettings, on: &Crossing) -> Option<WeldBuildRefusal> {
    let [(_, _, r1), (_, _, r2)] = on.bars;
    // a bar is as thick as it is wide
    let limit = crate::weld_joints::max_gap(s, Some(2.0 * r1.min(r2)))?;
    (on.gap > limit.mm + super::GAP_SLACK).then_some(WeldBuildRefusal::TooFarApart {
        gap: on.gap,
        max: limit.mm,
        what: "a fillet weld",
        standard: limit.source,
    })
}

/// `half`: only the part of the ring that this plane's normal points out of, and whether it is the other side's.
fn build(s: &WeldSettings, parts: &[(&str, &Body)], on: &Crossing, half: Option<&(Plane, bool)>) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "fillet_round_crossing");
    let [(_, _, r1), (_, _, r2)] = on.bars;
    if let Some(refusal) = too_far(s, on) {
        return Err(refusal);
    }
    let bow = |face: FilletFace| match face {
        FilletFace::Flat => 0.0,
        FilletFace::Convex { height } => height,
        FilletFace::Concave { depth } => -depth,
    };
    let size = fillet_size(s)?;
    let mut told = Vec::new();
    // (each half as between flat faces square to each other, which the legs are read from)
    let (first, second) = fillet_faces(s);
    let halves = second.map(|second| float_fill::halves_that_fit(size, FRAC_PI_2, [first, second], &mut told));
    let bows = halves.map_or([bow(first); 2], |halves| halves.map(bow));
    let dip = bows.iter().fold(0.0_f64, |dip, &bow| dip.max(-bow));
    let legs = match size {
        FilletSize::Legs(legs) => legs,
        FilletSize::Throat(a) => {
            let own = halves.and_then(|halves| lying::legs_of_halves(size, FRAC_PI_2, halves));
            own.unwrap_or([(a + dip) * SQRT_2; 2])
        }
    };
    // a size past what the thinner bar takes is drawn at the size that fits, legs and face alike, the
    // user told
    let largest = LARGEST_LEG * r1.min(r2);
    let share = legs.iter().map(|z| largest / z).fold(1.0, f64::min);
    let (legs, bows) = (legs.map(|z| z * share), bows.map(|bow| bow * share));
    if share < 1.0 {
        let thinner = parts[on.parts[usize::from(r2 < r1)]].0;
        told.push(WeldNotice::SizeReduced { share });
        told.push(WeldNotice::Curved(format!("The legs are {largest:.2} mm, the most that fits on the round side of {thinner}.")));
    }
    let across = |r: f64, z: f64| (r * r - (r - z) * (r - z)).sqrt();
    // past the standard's silent band both legs grow by the gap, the user told, as between flat faces
    // ([`crate::weld_fillet_apart`]): out along each bar here, up its side they start past the gap
    let leg = super::fillet_leg(s).map(|leg| leg * share);
    let sizes = Sizes { t: 2.0 * r1.min(r2), a: super::fillet_throat(s).map(|a| a * share), ..Sizes::default() };
    let band = s.tolerance(Joint::Fillet, Deviation::Gap, sizes, super::level(s)).filter(|band| on.gap > band.silent + super::GAP_SLACK);
    let grown = band.zip(leg).map(|(band, leg)| {
        WeldNotice::FilletApart(crate::weld_fillet_apart::FilletNotice::Gap {
            smallest: on.gap,
            largest: on.gap,
            band: band.silent,
            standard: band.source,
            asked: leg,
            legs: leg + on.gap,
        })
    });
    let more = if grown.is_some() { on.gap } else { 0.0 };
    let sides = [across(r1, legs[0]), across(r2, legs[1])];
    let mut collar = Collar { on, legs: legs.map(|z| z + more), sides, bows, halved: halves.is_some(), runs: [None; 2] };
    if !collar.clears() {
        return Err(WeldBuildRefusal::NotBuiltYet("a face that dips into the bars it runs round: set a smaller depth"));
    }
    if s.blend_toes {
        let asked = s.overlap.unwrap_or(BLEND_OVERLAP);
        // each toe as far as asked, else the most that fits all the way round
        let runs = [0, 1]
            .map(|bar| toe_runs::longest(asked, |run| (0..TOES).all(|k| collar.blended(bar, TAU * f64::from(k) / f64::from(TOES), run).is_some())));
        if runs.iter().all(Option::is_some) {
            told.extend(toe_runs::told(asked, runs));
        } else {
            for (run, part) in runs.into_iter().zip(on.parts) {
                let name = parts[part].0;
                let text = match run {
                    Some(run) => format!("Blended toes: the one on {name} runs out {run:.2} mm."),
                    None => format!("Blended toes: the one on {name} is drawn sharp, nothing more fits on its round side beside this weld."),
                };
                told.push(WeldNotice::Curved(text));
            }
        }
        collar.runs = runs;
    }
    // both toes lie on their bars, but where a bar ends: there the bead stops with it. Over a hole or a slot in a bar
    // beside the crossing it runs on at its size, and is told ([`super::toe_openings`])
    let ends = collar.ends(parts);
    let toes = |side: usize, part: usize| {
        let toes = (0..TOES).map(|k| collar.toes(TAU * f64::from(k) / f64::from(TOES))[side]);
        let toes: Vec<Vec3> = toes.filter(|&p| ends.iter().all(|end| end.past(p) < 0.0)).map(Vec3::from).collect();
        parts[part].1.points_within_faces(&toes, 2.0 * TOUCH).unwrap_or_default()
    };
    let toes = [toes(0, on.parts[0]), toes(1, on.parts[1])];
    let opened = [0, 1].map(|bar| collar.opened(bar, parts[on.parts[bar]].1));
    if toes.iter().any(|on| !on.iter().any(|on| *on)) {
        return Err(WeldBuildRefusal::WrongJoint("a bar's round side is cut away beside the crossing, where the bead would lie: set a smaller size"));
    }
    let cut = |a: &Body, b: &Body| solidcraft_kernel::boolean(a, b, BoolOp::Cut)?.ok_or(WeldBuildRefusal::NotBuiltYet("a fillet round these bars"));
    let (deep, unfused) = penetration(s, parts, &collar);
    told.extend(unfused);
    // (a bar that ends here cut out by its skin carried on, and the bead then cut off in the end's own plane:
    // cut by the bar itself it would wrap over the end, and share that plane with it)
    // (with a penetration both bars by their skins too, less its root: a tube's bore would hold a piece of the collar
    // that the root joins to the bead)
    let ended = |bar: usize| ends.iter().any(|end| end.bar == bar);
    let stops: Vec<usize> = on.parts.into_iter().enumerate().filter(|(bar, _)| ended(*bar)).map(|(_, part)| part).collect();
    // a tube's bore, and the air past a bar's end just beyond a toe, hold a piece of the collar within
    // the bar's skin: no part of the bead, which comes out of both skins
    let outside = |lump: &Body| {
        let points: Vec<[f64; 3]> = lump.edge_faces_and_points().into_iter().flat_map(|(_, points)| points).map(arr).collect();
        on.bars.iter().all(|bar| points.iter().any(|&p| off_skin(bar, p) > TOUCH))
    };
    // the bead with its lengths: with a penetration that deep and its root, or without one
    let laid = |deep: f64, root: Option<&Body>| -> Result<BuiltWeld> {
        let mut bead = collar.tool(deep)?;
        if let Some(radius) = collar.core() {
            let reach = r1 + r2;
            let core = solidcraft_kernel::cylinder(vsub(on.at, vscale(on.out, reach)).into(), on.out.into(), radius, 2.0 * reach + on.gap)?;
            bead = cut(&bead, &core)?;
        }
        for (bar, part) in on.parts.into_iter().enumerate() {
            // (a bar with an opening there by its skin too: by itself it would leave the bead's metal in the opening)
            if root.is_none() && !stops.contains(&part) && !opened[bar] {
                bead = cut(&bead, parts[part].1)?;
                continue;
            }
            let (_, axis, r) = on.bars[bar];
            let centre = vadd(on.at, vscale(on.out, if bar == 0 { -r } else { on.gap + r }));
            let long = 2.0 * (r1 + r2 + collar.legs[0] + collar.legs[1]) / on.sine;
            let skin = solidcraft_kernel::cylinder(vsub(centre, vscale(axis, long)).into(), axis.into(), r, 2.0 * long)?;
            bead = cut(&bead, &if let Some(root) = root { cut(&skin, root)? } else { skin })?;
        }
        for end in &ends {
            let plane = Plane::from_normal(end.at.into(), end.n).ok_or(WeldBuildRefusal::NotBuiltYet("a fillet round these bars"))?;
            let kept = solidcraft_kernel::half_space(&bead, &plane, false)?.0;
            bead = kept.ok_or(WeldBuildRefusal::NotBuiltYet("a fillet round these bars"))?;
        }
        // (both bars are out of it: not cut a second time)
        let out_of: Vec<bool> = (0..parts.len()).map(|k| on.parts.contains(&k) && !stops.contains(&k) && root.is_none()).collect();
        super::keep_clear(std::slice::from_ref(&bead), parts, &out_of);
        let mut beads = bead.lumps()?;
        beads.retain(outside);
        if beads.is_empty() {
            return Err(WeldBuildRefusal::NotBuiltYet("a fillet round these bars"));
        }
        lengths(s, &collar, &ends, beads, half)
    };
    // (no bead is refused for its root: laid without it, and told)
    let fused = deep.and_then(|deep| laid(deep, Some(&collar.tube(deep)?)).ok());
    if deep.is_some() && fused.is_none() {
        told.push(WeldNotice::PenetrationNotDrawn);
    }
    let mut built = match fused {
        Some(fused) => fused,
        None => laid(0.0, None)?,
    };
    for &part in &stops {
        let name = parts[part].0;
        told.push(WeldNotice::Curved(format!("{name} ends beside the crossing: the bead stops level with its end.")));
    }
    if let Some(leg) = leg
        && let Some((layout, tell)) = passes_laid(s, &collar, leg, &mut told)?
    {
        match collar.in_passes(&layout, s.passes_vertical, &built.bodies) {
            Some(passes) => {
                built.bodies = passes;
                told.extend(tell);
            }
            None => told.push(WeldNotice::PassesNotShown),
        }
    }
    if let Some((half, _)) = half {
        let mut kept = Vec::new();
        for bead in &built.bodies {
            let piece = solidcraft_kernel::half_space(bead, half, false)?.0;
            super::keep_of_bead(bead, piece.as_slice());
            kept.extend(piece);
        }
        if kept.is_empty() {
            return Err(NOT_ROUND);
        }
        built.bodies = kept;
    }
    built.notices.extend(told.into_iter().chain(grown));
    Ok(built)
}

/// The throat with penetration the bead of `collar` is fused to, no deeper than its bars' walls hold, and what the user
/// is told of the one asked.
fn penetration(s: &WeldSettings, parts: &[(&str, &Body)], collar: &Collar) -> (Option<f64>, Option<WeldNotice>) {
    const OFF: f64 = 0.05;
    let Some(&asked) = s.size.get("s") else { return (None, None) };
    let on = collar.on;
    // how thick each bar is under the crossing, and how deep in it a root comes
    let walls = [(0, on.at, -1.0), (1, vadd(on.at, vscale(on.out, on.gap)), 1.0)].map(|(bar, crest, sign): (usize, [f64; 3], f64)| {
        let into = vscale(on.out, sign);
        super::comes_out(parts[on.parts[bar]].1, vadd(crest, vscale(into, OFF)), into).map_or(f64::INFINITY, |(far, ..)| far + OFF)
    });
    let holds = |deep: f64| {
        let points: Vec<[f64; 3]> = (0..24).filter_map(|k| collar.root(TAU * f64::from(k) / 24.0, deep)).flatten().collect();
        on.bars.iter().zip(walls).all(|(bar, wall)| points.iter().all(|&p| -off_skin(bar, p) <= wall))
    };
    let deep = super::deep::deepest(asked, holds);
    let thin = usize::from(walls[1] < walls[0]);
    let held = |built| WeldNotice::PenetrationHeld { asked, built, part: parts[on.parts[thin]].0.to_owned() };
    // (as the legs are beside the crossing, from the corner under a bar's widest point)
    let toes = [Vec2::new(0.0, collar.legs[1]), Vec2::new(collar.legs[0], 0.0)];
    let face = if collar.dip() > 0.0 { FilletFace::Concave { depth: collar.dip() } } else { FilletFace::Flat };
    let fits = |deep: f64| super::deep::under_legs(toes, Vec2::new(0.0, 0.0), face, deep);
    match (fits(asked), fits(deep)) {
        (Err(why), _) => (None, Some(why)),
        (_, Err(_)) => (None, Some(held(None))),
        _ => (Some(deep), (deep < asked).then(|| held(Some(deep)))),
    }
}

/// `beads` whole, or their From/To and intermittent lengths, with what the Weld panel shows of them.
/// Those of a `half` ([`build`]) lie along that half: the arrow side's on from along the first bar, the other side's back from
/// there. The beads come out whole or cut to them, not yet to the half.
fn lengths(s: &WeldSettings, collar: &Collar, ends: &[WireEnd], beads: Vec<Body>, half: Option<&(Plane, bool)>) -> Result<BuiltWeld> {
    const STEPS: usize = 144;
    // (past a bar's end the way round runs along that end)
    let middle = |k: usize| {
        let p = collar.face(TAU * k as f64 / STEPS as f64, 0.5);
        ends.iter().fold(p, |p, end| vsub(p, vscale(end.axis, end.past(p).max(0.0) / dot(end.axis, end.n))))
    };
    let mut course = vec![(0.0, middle(0))];
    for k in 1..=STEPS {
        if let Some(&(run, last)) = course.last() {
            let (next, step) = (middle(k), vsub(middle(k), last));
            course.push((run + dot(step, step).sqrt(), next));
        }
    }
    let length = course.last().map_or(0.0, |c| c.0);
    // where along the whole way round the path starts, how long it is, and whether it runs back
    let (start, long, back) = match half {
        None => (0.0, length, false),
        Some((half, other)) => {
            let middles: Vec<Vec3> = course.iter().map(|&(_, p)| p.into()).collect();
            let in_half = |points: &[Vec3]| length_in_half(points, half.origin, half.normal());
            let long = in_half(&middles);
            let first = in_half(middles.get(..=STEPS / 2).unwrap_or_default()) > long / 2.0;
            (if first { 0.0 } else { course.get(STEPS / 2).map_or(0.0, |c| c.0) }, long, *other)
        }
    };
    let run_at = |along: f64| if back { start + long - along } else { start + along };
    let mut notices = vec![WeldNotice::PathLength { length: long }];
    let Some(row) = row_of(s, 0.0, false) else {
        if half.is_none() {
            notices.extend([WeldNotice::AllAround, WeldNotice::PathCloses]);
        }
        return Ok(BuiltWeld { bodies: beads, notices });
    };
    let mut told = Vec::new();
    let laid = row_round(&row, length, true, 1, &mut told)?;
    // (a half has two ends)
    let laid = if half.is_some() {
        told.clear();
        row_round(&row, long, false, 1, &mut told)?
    } else {
        laid
    };
    let mut laid = laid;
    if half.is_none() {
        on_over_start(&row, length, 1, &mut laid, &mut told);
    }
    // the point `run` along the middle of the face (past its end, on from its start)
    let at = |run: f64| {
        let run = course.last().map_or(run, |&(whole, _)| if run > whole { run - whole } else { run });
        let k = course.partition_point(|c| c.0 < run).clamp(1, STEPS);
        let ((from, p), (to, q)) = (course[k - 1], course[k]);
        vadd(p, vscale(vsub(q, p), ((run - from) / (to - from).max(1e-12)).clamp(0.0, 1.0)))
    };
    let [(_, a1, r1), (_, _, r2)] = collar.on.bars;
    let (out, centre) = (collar.on.out, collar.on.at);
    let frame = Plane { origin: centre.into(), x: a1.into(), y: cross(out, a1).into() };
    let (tall, wide) = (2.0 * (r1 + r2) + collar.on.gap, 4.0 * (r1 + r2 + collar.on.gap) / collar.on.sine);
    let flat = |p: [f64; 3]| {
        let w = vsub(p, centre);
        let (x, y) = (dot(w, a1), dot(w, cross(out, a1)));
        let far = wide / (x * x + y * y).sqrt().max(1e-9);
        Vec2::new(x * far, y * far)
    };
    // a wedge out from the crossing over the runs `from` to `to`, its rim in steps shorter than a twelfth of the way round;
    // it may begin before the start or end past the end
    let wedge = |from: f64, to: f64| -> Result<Body> {
        let steps = ((to - from) / length * 24.0).ceil().max(1.0) as usize;
        let on = |run: f64| at(if (0.0..=length).contains(&run) { run } else { run.rem_euclid(length) });
        let mut rim = vec![Vec2::new(0.0, 0.0)];
        rim.extend((0..=steps).map(|k| flat(on(from + (to - from) * k as f64 / steps as f64))));
        let wedge = Region2 { outer: Loop2::polygon(&rim), holes: Vec::new() };
        Ok(extrude_planar_regions(&frame, &[wedge], -tall, tall)?)
    };
    // the place round the crossing `run` along
    let turn = |run: f64| {
        // (past the end of the way round, on from its start, as `at`)
        let run = if run > length { run - length } else { run };
        let k = course.partition_point(|c| c.0 < run).clamp(1, STEPS);
        let (from, to) = (course[k - 1].0, course[k].0);
        TAU * ((k - 1) as f64 + ((run - from) / (to - from).max(1e-12)).clamp(0.0, 1.0)) / STEPS as f64
    };
    // `piece`, of the length `from` to `to`, with its shaped ends, and whether they are shorter than they would be with room
    let shapes = super::end_shapes(s);
    let shaped = |piece: &Body, [from, to]: [f64; 2], ends: [End; 2]| -> Option<(Body, bool)> {
        let room = (to - from) / ends.iter().filter(|end| **end != End::Square).count().max(1) as f64;
        let (mut piece, mut shorter) = (piece.clone(), false);
        for (end, tip, way) in [(ends[0], from, 1.0), (ends[1], to, -1.0)] {
            let section = collar.section(turn(tip))?;
            // (a taper as long as the bead stands high, a round end as its toes lie from the corner, as on a straight joint)
            let wanted = match end {
                End::Square => continue,
                End::Taper => section.high()?,
                _ => section.reach(),
            };
            shorter |= wanted > room;
            let long = wanted.min(room);
            let inner = tip + way * long;
            // (a little past the tip, and on over a taper's foot: the ramp alone ends it there)
            let (before, past) = (tip - way * 0.1 * long, if end == End::Taper { inner + way * 0.5 * long } else { inner });
            let off = collar.end_off(&wedge(before.min(past), before.max(past)).ok()?, [turn(tip), turn(inner)], end)?;
            piece = solidcraft_kernel::boolean(&piece, &off, BoolOp::Cut).ok()??;
        }
        Some((piece, shorter))
    };
    let mut words: Vec<&str> = Vec::new();
    let mut bodies = Vec::new();
    for l in laid.iter().filter(|l| !l.skip) {
        let mut span = l.span.map(|f| run_at(f * long));
        // (a length's own end shapes, else the weld's)
        let mut ends = [l.ends[0].unwrap_or(shapes[0]), l.ends[1].unwrap_or(shapes[1])];
        if back {
            span.reverse();
            ends.reverse();
        }
        let [from, to] = span;
        // (a half with its ends shaped is not whole)
        if to - from > long - TOUCH && (half.is_none() || ends == [End::Square; 2]) {
            bodies.extend(beads.iter().cloned());
            continue;
        }
        // (a square end where the ring is parted goes on past it, to be cut off there with the half)
        let on_past = |end: End, at_end: bool| if half.is_some() && end == End::Square && at_end { 0.1 * long } else { 0.0 };
        let before = on_past(ends[0], from <= start + TOUCH);
        let after = on_past(ends[1], to >= start + long - TOUCH);
        let wedge = wedge(from - before, to + after)?;
        for bead in &beads {
            let Some(piece) = solidcraft_kernel::boolean(bead, &wedge, BoolOp::Intersect)? else { continue };
            if ends == [End::Square; 2] {
                bodies.push(piece);
                continue;
            }
            // (square where the kernel cuts no shaped ones, and told)
            let (piece, word) = match shaped(&piece, [from, to], ends) {
                Some((piece, shorter)) => (piece, shorter.then_some(ENDS_SHORTENED)),
                None => (piece, Some(lying::ENDS_SQUARE)),
            };
            words.extend(word.filter(|word| !words.contains(word)));
            bodies.push(piece);
        }
    }
    notices.extend(words.into_iter().map(|word| WeldNotice::Curved(word.to_owned())));
    if s.extent.is_some() {
        const PLACES: u32 = 36;
        let points = match half {
            None => course.iter().step_by(4).copied().collect(),
            Some(_) => (0..=PLACES).map(|k| long * f64::from(k) / f64::from(PLACES)).map(|along| (along, at(run_at(along)))).collect(),
        };
        notices.push(WeldNotice::PathCourse { points });
    }
    if s.spans.is_some() {
        let placed = laid.iter().map(|l| {
            let along = l.span.map(|f| f * long);
            PlacedSection { number: l.number, ends: along.map(|along| at(run_at(along))), skip: l.skip, other_side: false, along }
        });
        notices.push(super::sections_told([0.0, long].map(|along| at(run_at(along))), placed.collect(), false));
        notices.extend(told.into_iter().map(WeldNotice::Fillet));
    } else if !told.is_empty() {
        notices.push(WeldNotice::ExtentPastEnd { length: long });
    }
    Ok(BuiltWeld { bodies, notices })
}

/// Whether the picks of a fillet name two crossing bars, for the weld type the clicks mean and for
/// what the panel offers: such a weld runs closed round the crossing.
pub(super) fn closed_round(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    s.weld_type == "fillet" && row_of(s, 0.0, false).is_none() && picked(s, "line", parts).is_ok_and(|line| crossing(&line, parts).is_some())
}
