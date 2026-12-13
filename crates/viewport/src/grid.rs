//! The workspace grid's rules for a view: its spacing and levels, their cross-fade, its plane,
//! where it is centred, how far it reaches and how it fades, and the snapping of a sketch's points
//! to it. One set of rules for every app that draws the grid (SolidCraft's viewport, and FieldCraft's
//! inside SolidCraft, #30799), so their grids at one view are the same grid.

use cad_geom::det::DetMath;
use cad_geom::prelude::*;
use cad_values::{Vec2, Vec3};

use crate::Camera;

/// Grid spacing (minor, major) for a view of the given half height: the minor step is 1, 2 or 5
/// times a power of ten near a tenth of it, the major five minor.
pub fn grid_step(half_height: f64) -> (f64, f64) {
    let raw = (half_height / 10.0).max(1e-3);
    let p = 10f64.powf(raw.log10().floor());
    let minor = if raw / p < 2.0 {
        p
    } else if raw / p < 5.0 {
        2.0 * p
    } else {
        5.0 * p
    };
    (minor, minor * 5.0)
}

/// The grid's half size for a view of the given half height, seen at the given slant (the cosine
/// of the angle between the view and the grid's plane): the grid reaches as far on its plane as
/// the view is wide, which stretches as the plane is seen at a slant (#3087).
///
/// The picture and the window share it, so that they draw the same grid (#4214).
pub fn grid_ext(half_height: f64, major: f64, slant: f64) -> f64 {
    let major = major.max(1e-3);
    let ext = (half_height * 3.0 / major).ceil() * major;
    (ext / slant.abs().max(0.25) / major).ceil() * major
}

/// The origin plane a grid lies on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GridPlane {
    /// The ground: the camera frame's XY.
    #[default]
    Ground,
    /// Upright, facing a view along ±Y (the Front or Back view): the frame's XZ.
    Xz,
    /// Upright, facing a view along ±X (the Left or Right view): the frame's YZ.
    Yz,
}

impl GridPlane {
    /// The plane's two axes, in the camera's Z-up frame.
    pub fn axes(self) -> (Vec3, Vec3) {
        match self {
            GridPlane::Ground => (Vec3::X, Vec3::Y),
            GridPlane::Xz => (Vec3::X, Vec3::Z),
            GridPlane::Yz => (Vec3::Y, Vec3::Z),
        }
    }
}

/// The plane to draw the grid on for a view whose direction toward the eye is `back` (in the
/// camera's Z-up frame), given the plane the last frame drew (`last`).
///
/// The ground (frame XY) unless it is seen nearly edge-on, as in the Front or Right view; then
/// the upright origin plane facing the view, so the grid stays visible (#1470). Both thresholds
/// are further for leaving than for entering, so a view hovering at one does not flicker the
/// grid, and the upright plane changes to the other only close to a side view, never at the 45°
/// crossing (#1993).
pub fn grid_plane(back: Vec3, last: GridPlane) -> GridPlane {
    // About 11.5° above or below the ground to leave it, and 15° to return.
    const EDGE_ON: f64 = 0.2;
    const EDGE_LEAVE: f64 = 0.26;
    // About 15° from the Front/Back or Left/Right view: only that close does the wall change.
    const SIDE_VIEW: f64 = 0.966;
    let horizontal = (back.x * back.x + back.y * back.y).sqrt();
    if !back.x.is_finite() || !back.y.is_finite() || !back.z.is_finite() || !horizontal.is_finite() {
        return GridPlane::Ground;
    }
    if last == GridPlane::Ground && back.z.abs() <= EDGE_ON && horizontal > 0.0 {
        return if back.y.abs() >= back.x.abs() { GridPlane::Xz } else { GridPlane::Yz };
    }
    if last != GridPlane::Ground && back.z.abs() <= EDGE_LEAVE && horizontal > 0.0 {
        if back.x.abs() / horizontal >= SIDE_VIEW {
            return GridPlane::Yz;
        }
        if back.y.abs() / horizontal >= SIDE_VIEW {
            return GridPlane::Xz;
        }
        return last;
    }
    GridPlane::Ground
}

/// How wide the cross-fade between two grid levels is, in powers of ten of the view's height
/// (#9570): about 19% of zoom either side of the switch. The switches are at least
/// `log10(2)` apart, so two cross-fades never overlap.
const GRID_LEVEL_BLEND: f64 = 0.15;

/// One level of the drawn grid: its spacing and how strongly it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLevel {
    pub minor: f64,
    pub major: f64,
    /// 0..1, the level's share of the cross-fade; the levels drawn at one zoom add up to 1. The
    /// lines only this level has may be drawn weaker than its share ([`grid_lines`]).
    pub weight: f32,
}

/// Where the view is in a cross-fade between two grid levels (#9570).
#[derive(Clone, Copy, Debug)]
struct GridBlend {
    /// The finer and the coarser level's minor steps.
    lo: f64,
    hi: f64,
    /// 0..1 through the cross-fade; the switch of [`grid_step`] is at 0.5.
    s: f64,
    /// Whether the coarser step is a whole multiple of the finer one (1 to 2, 5 to 10), so that
    /// every coarser line is also a finer one. From 2 to 5 it is not.
    nested: bool,
}

impl GridBlend {
    /// The coarser level's share of the cross-fade: a smoothstep through it.
    fn share_hi(&self) -> f32 {
        smoothstep(self.s) as f32
    }

    /// How strongly the lines only one of the two levels has are drawn (finer, coarser).
    ///
    /// Nested levels cross-fade as their shares do. Levels that do not nest (2 and 5: lines at
    /// 0, 2, 4, 5, 6, 8, 10 mm) look restless drawn together, so the finer level's own lines fade
    /// out over the first half of the cross-fade and the coarser level's own lines fade in over
    /// the second: the two are never seen at once. The lines both share (every 10 mm, the finer
    /// level's major lines) stay at full strength throughout, so the grid never goes blank.
    fn own(&self) -> (f32, f32) {
        if self.nested {
            let hi = self.share_hi();
            (1.0 - hi, hi)
        } else {
            (smoothstep(1.0 - 2.0 * self.s) as f32, smoothstep(2.0 * self.s - 1.0) as f32)
        }
    }
}

fn smoothstep(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The cross-fade the view of the given half height is in, if any (#9570).
fn grid_blend(half_height: f64) -> Option<GridBlend> {
    let (minor, _) = grid_step(half_height);
    let raw = half_height / 10.0;
    // grid_step's floor: no finer level is ever drawn, so there is nothing to fade to.
    if !raw.is_finite() || !minor.is_finite() || raw <= 1e-3 || minor <= 0.0 {
        return None;
    }
    let p = 10f64.det_powf((minor.det_log10() + 1e-9).floor());
    let mantissa = (minor / p).round();
    // The neighbouring steps of the 1, 2, 5 sequence.
    let (finer, coarser) = if mantissa < 1.5 {
        (minor * 0.5, minor * 2.0)
    } else if mantissa < 3.5 {
        (minor * 0.5, minor * 2.5)
    } else {
        (minor * 0.4, minor * 2.0)
    };
    let half = GRID_LEVEL_BLEND * 0.5;
    let l = raw.det_log10();
    // Zooming out, the switch into the coarser level comes at `log10(coarser)`; zooming in,
    // the switch into this level was at `log10(minor)`, below which the finer level returns.
    let (lo, hi) = if coarser.det_log10() - l < half {
        (minor, coarser)
    } else if l - minor.det_log10() < half && finer >= 1e-3 * (1.0 - 1e-9) {
        (finer, minor)
    } else {
        return None;
    };
    let s = ((l - hi.det_log10()) / GRID_LEVEL_BLEND + 0.5).clamp(0.0, 1.0);
    // The switch from 2 to 5 is the only one whose coarser step is not a whole multiple of the
    // finer one. It takes the same zoom range as the others, so the grid is cross-fading at the
    // same zooms as before; its two halves are each as long as half a nested cross-fade.
    let nested = ((hi / lo) - (hi / lo).round()).abs() < 1e-6;
    Some(GridBlend { lo, hi, s, nested })
}

/// The grid levels drawn for a view of the given half height (#9570).
///
/// [`grid_step`] switches the spacing in a step (1, 2, 5 times a power of ten), so the whole grid
/// used to swap at once as the view zoomed through a switch, popping over and over while
/// scrolling. Near a switch the drawn grid now cross-fades: the outgoing and incoming levels are
/// both drawn, weighted by how far the zoom is through the switch (from 2 to 5 one after the
/// other, see [`grid_lines`]). Away from a switch only the level [`grid_step`] gives is drawn, at
/// full strength, so the grid looks as it did. The level with the larger weight is always
/// [`grid_step`]'s, which sketch snapping, dash lengths and the tools keep using unchanged: only
/// the drawing fades.
pub fn grid_levels(half_height: f64) -> Vec<GridLevel> {
    let Some(b) = grid_blend(half_height) else {
        let (minor, major) = grid_step(half_height);
        return vec![GridLevel { minor, major, weight: 1.0 }];
    };
    let w_hi = b.share_hi();
    [GridLevel { minor: b.lo, major: b.lo * 5.0, weight: 1.0 - w_hi }, GridLevel { minor: b.hi, major: b.hi * 5.0, weight: w_hi }]
        .into_iter()
        .filter(|g| g.weight > 0.0)
        .collect()
}

/// One line of the drawn grid (#9570), across one of the grid's axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLineAt {
    /// Where the line crosses the axis, measured from the grid's centre.
    pub offset: f64,
    /// How strongly it is drawn (0..1), before the fade with the distance ([`GridFade`]).
    pub weight: f32,
    /// How much of that weight is a major line (0..1): the line's colour and width blend from
    /// the minor to the major ones by it.
    pub major: f32,
}

/// The lines of the grid across one axis, for a view of the given half height: every level of
/// [`grid_levels`], at the grid's own places on the plane (multiples of its step from the plane's
/// origin), so that a level fading in lies where it will stay once it is the only one. `at` is
/// the grid's centre on that axis, measured from the plane's origin; the lines reach `reach`
/// either side of it, at most `cap` steps of each level. A line two levels share is drawn once,
/// with their weights added; a line only one level has is drawn as strongly as that level's own
/// lines, which from 2 to 5 fade one after the other, never both at once.
pub fn grid_lines(half_height: f64, at: f64, reach: f64, cap: i64) -> Vec<GridLineAt> {
    if !at.is_finite() {
        return Vec::new();
    }
    // (minor step, share of the cross-fade, strength of its own lines) per level.
    let levels: Vec<(f64, f32, f32)> = match grid_blend(half_height) {
        Some(b) => {
            let (share_hi, (own_lo, own_hi)) = (b.share_hi(), b.own());
            vec![(b.lo, 1.0 - share_hi, own_lo), (b.hi, share_hi, own_hi)]
        }
        None => vec![(grid_step(half_height).0, 1.0, 1.0)],
    };
    // (line, own strength, shared by two levels)
    let mut out: Vec<(GridLineAt, f32, bool)> = Vec::new();
    for &(step, share, own) in &levels {
        let k0 = (at / step).round();
        if !k0.is_finite() {
            continue;
        }
        let n = ((reach / step) as i64).clamp(1, cap.max(1));
        for i in -n..=n {
            let k = (k0 as i64).saturating_add(i);
            let major = if k.rem_euclid(5) == 0 { 1.0 } else { 0.0 };
            out.push((GridLineAt { offset: k as f64 * step - at, weight: share, major }, own, false));
        }
    }
    out.sort_by(|a, b| a.0.offset.total_cmp(&b.0.offset));
    let tol = levels.iter().map(|l| l.0).fold(f64::INFINITY, f64::min) * 1e-6;
    let mut merged: Vec<(GridLineAt, f32, bool)> = Vec::with_capacity(out.len());
    for (line, own, _) in out {
        match merged.last_mut() {
            Some((last, _, shared)) if (line.offset - last.offset).abs() <= tol => {
                let weight = last.weight + line.weight;
                last.major = if weight > 0.0 { (last.major * last.weight + line.major * line.weight) / weight } else { last.major };
                last.weight = weight.min(1.0);
                *shared = true;
            }
            _ => merged.push((line, own, false)),
        }
    }
    merged.into_iter().map(|(line, own, shared)| if shared { line } else { GridLineAt { weight: own, ..line } }).filter(|l| l.weight > 0.0).collect()
}

/// The step of the grid's lines the viewport draws at this zoom (#9843).
///
/// Away from a cross-fade it is the step of the level the grid is drawn at. In a cross-fade that
/// level is the one with the bigger weight, and its lines are drawn as long as it has lines of
/// its own: the levels 2 and 5 do not nest, so each of them fades its own lines out over its
/// half of the cross-fade, and at the middle of it only the lines the two share (every 10 mm)
/// are drawn. The crossings the user can see are then those, and there is no crossing at 5 mm
/// to snap to.
fn grid_drawn_step(half_height: f64) -> f64 {
    let (minor, _) = grid_step(half_height);
    let Some(b) = grid_blend(half_height) else {
        return minor;
    };
    let (own_lo, own_hi) = b.own();
    // A nested level that still draws its own lines is drawn at its own step: the crossings the
    // user sees are the finer ones.
    if b.nested && own_lo > 0.0 {
        return b.lo;
    }
    // The level with the bigger weight is the one the grid is drawn at (`grid_step`).
    let (level, own) = if b.s >= 0.5 { (b.hi, own_hi) } else { (b.lo, own_lo) };
    if own > 0.0 { level } else { grid_shared_step(&b) }
}

/// The step of the lines two levels of a cross-fade share: the lines both of them draw.
///
/// The levels that nest (1 and 2, 5 and 10) share the lines of the coarser one. The levels that
/// do not nest (2 and 5) share only the lines every 10 mm, which is the finer level's major
/// step.
fn grid_shared_step(b: &GridBlend) -> f64 {
    if b.nested { b.hi } else { b.lo * 5.0 }
}

/// The grid a sketch's points snap to: the crossings of the lines the viewport draws, and the
/// finer lattice between them.
///
/// The crossings are the lines the viewport draws, so their step is the step of the lines that
/// are drawn ([`grid_drawn_step`]). The finer lattice is a tenth of the level the grid is drawn
/// at, so a value that is not on a crossing (an exact inch, say) can still be placed.
pub fn sketch_grid_step(half_height: f64) -> (f64, f64) {
    let (minor, _) = grid_step(half_height);
    (grid_drawn_step(half_height), minor / 10.0)
}

/// The crossing of the drawn grid's lines nearest `p`, when the pointer means that crossing:
/// the point the user can see and means (#7114).
///
/// The crossing takes the pointer when the pointer means it, and the finer lattice holds it
/// otherwise: the rule is in `sketch_grid_takes_crossing`.
pub fn sketch_grid_crossing(p: Vec2, minor: f64, fine: f64) -> Option<Vec2> {
    let crossing = Vec2::new((p.x / minor).round() * minor, (p.y / minor).round() * minor);
    let taken = sketch_grid_takes_crossing(crossing.dist(p), sketch_grid_lattice(p, fine).dist(p), fine);
    taken.then_some(crossing)
}

/// How close the pointer has to be to a point of the finer lattice for it to count as being on
/// it exactly: a thousandth of a fine step.
///
/// The pointer comes from the screen, so it is never exactly on a lattice point: the harness
/// leaves the pointer of the scenario `s12_pattern_bodies` at `14.000001516401388`, a millionth
/// and a half off. The tolerance is a thousandth of a fine step, so it swallows that noise and
/// the noise of any other view (both grow with the view), and it is still two hundred times
/// smaller than the quarter of a fine step the last clause measures.
const SKETCH_GRID_EXACT: f64 = 1e-3;

/// How many fine steps the crossing of the drawn grid may take the pointer (#9843).
///
/// The crossing is a point of the finer lattice too, so the pointer may land on it from two fine
/// steps away at most: the point does not move farther than that from where the pointer was.
const SKETCH_GRID_CROSSING_STEPS: f64 = 2.0;

/// Whether the crossing of the drawn grid's lines takes the pointer that is `d` away from it,
/// when the finer lattice's point is `l` away from it.
///
/// The rules, in order:
///
/// 1. **A pointer that is on a point of the finer lattice keeps that exact value.** The drawn
///    grid does not carry it off to the crossing beside it, so a value the user placed (`14`,
///    an exact radius) stays where it is.
/// 2. **The crossing takes the pointer when it is within a fine step of it.** That is the
///    crossing's own place on the finer lattice and the one right beside it, which is the case
///    the issue is about: the pointer is aimed at the crossing the user can see.
/// 3. **The crossing takes the pointer further out only when the finer lattice cannot hold
///    it, and only from two fine steps away.** A pointer that is more than a quarter of a fine
///    step away from any point of the lattice has no exact value to hold, so the crossing is
///    the better answer; but the crossing takes it only when it is no farther than two fine
///    steps, so that the point does not move more than two fine steps from where the pointer
///    was (#9843).
/// 4. Otherwise the finer lattice holds the pointer.
fn sketch_grid_takes_crossing(d: f64, l: f64, fine: f64) -> bool {
    // The exact value of a lattice point wins over the crossing beside it (rule 1).
    if l <= fine * SKETCH_GRID_EXACT && d > fine * SKETCH_GRID_EXACT {
        return false;
    }
    // The crossing takes the pointer within a fine step of it, or when the lattice cannot hold
    // it and the crossing is no farther than two fine steps (rules 2 and 3).
    d <= fine || (l > fine / 4.0 && d <= fine * SKETCH_GRID_CROSSING_STEPS)
}

/// The point of the finer lattice between the crossings nearest `p`.
pub fn sketch_grid_lattice(p: Vec2, fine: f64) -> Vec2 {
    Vec2::new(sketch_grid_lattice_axis(p.x, fine), sketch_grid_lattice_axis(p.y, fine))
}

/// The point of the finer lattice between the crossings nearest `v`.
pub fn sketch_grid_lattice_axis(v: f64, fine: f64) -> f64 {
    (v / fine).round() * fine
}

/// The point of the grid a sketch's point lands on: the crossing of the drawn grid's lines when
/// the pointer means one, and the finer lattice between the crossings otherwise (#7114).
pub fn sketch_grid_point(p: Vec2, minor: f64, fine: f64) -> Vec2 {
    match sketch_grid_crossing(p, minor, fine) {
        Some(crossing) => crossing,
        None => sketch_grid_lattice(p, fine),
    }
}

/// The free coordinate of a sketch's point that lines up with another point: the crossing of the
/// drawn grid's lines when the point can be on one, and on the finer lattice between the
/// crossings otherwise.
///
/// `free` is the coordinate the pointer gives and `fixed` the one the point lines up with, on the
/// other axis. The crossing has to run through `fixed`: a point that lines up with something off
/// the drawn grid is on no crossing of it, so there the finer lattice holds the point.
pub fn sketch_grid_free(free: f64, fixed: f64, minor: f64, fine: f64) -> f64 {
    let on_line = (fixed / minor).round() * minor;
    if (on_line - fixed).abs() > minor * 1e-6 {
        return sketch_grid_lattice_axis(free, fine);
    }
    let crossing = (free / minor).round() * minor;
    let lattice = sketch_grid_lattice_axis(free, fine);
    let taken = sketch_grid_takes_crossing((crossing - free).abs(), (lattice - free).abs(), fine);
    if taken { crossing } else { lattice }
}

/// How the grid fades out with the distance from the middle of the view (#4214).
///
/// The grid used to stop at a fixed distance, so its edge showed as a cut across the picture. It
/// now fades: at full strength near the middle of the view, and gone before the grid's own edge
/// and before the picture's far plane cuts the ground, so that neither of them shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridFade {
    /// The distance from the middle of the view where the grid starts to dim.
    pub start: f64,
    /// The distance from the middle of the view where the grid is gone.
    pub end: f64,
}

impl GridFade {
    /// The fade for a view of the given half height, seen at the given slant (the cosine of the
    /// angle between the view and the grid's plane), over a grid of the given half size, that
    /// reaches no further than `far_reach` before the picture's far plane cuts the ground.
    pub fn new(half_height: f64, slant: f64, ext: f64, far_reach: f64) -> Self {
        // The distance from the middle of the view to its edge, measured on the grid's plane: the
        // ground stretches as it is seen at a slant, as the grid's own size does (#3087).
        let reach = half_height / slant.abs().max(0.25);
        // The grid is gone before its own edge, and before the far plane cuts the ground, so that
        // neither of them shows as a cut.
        let end = (2.2 * reach).min(ext).min(far_reach);
        GridFade { start: 0.6 * reach.min(end), end }
    }

    /// How much of the grid is left at a distance from the middle of the view.
    pub fn alpha(&self, d: f64) -> f32 {
        if !d.is_finite() {
            return 0.0;
        }
        if d <= self.start {
            return 1.0;
        }
        if d >= self.end || self.end <= self.start {
            return 0.0;
        }
        ((self.end - d) / (self.end - self.start)) as f32
    }

    /// Visit each piece the grid's line at the given offset from the middle is drawn in, without
    /// allocating a vector per line: `(s0, s1, alpha)` along the grid's other axis.
    pub fn for_each_piece(&self, offset: f64, mut f: impl FnMut(f64, f64, f32)) {
        let off = offset.abs();
        if !(self.end > 0.0) || off >= self.end {
            return;
        }
        // Where the grid is still at full strength.
        let solid = if off < self.start { (self.start * self.start - off * off).max(0.0).sqrt() } else { 0.0 };
        if solid > 0.0 {
            f(-solid, solid, 1.0);
        }
        // The fading ends, in pieces whose distance from the middle grows evenly, so that the
        // grid dims evenly too.
        let from = off.max(self.start);
        for k in 0..GRID_FADE_STEPS {
            let (d0, d1) =
                (from + (self.end - from) * k as f64 / GRID_FADE_STEPS as f64, from + (self.end - from) * (k + 1) as f64 / GRID_FADE_STEPS as f64);
            let (s0, s1) = ((d0 * d0 - off * off).max(0.0).sqrt(), (d1 * d1 - off * off).max(0.0).sqrt());
            let alpha = self.alpha((d0 + d1) * 0.5);
            if alpha > 0.0 {
                f(s0, s1, alpha);
                f(-s1, -s0, alpha);
            }
        }
    }

    /// The pieces the grid's line at the given offset from the middle is drawn in: each with the
    /// alpha the fade gives it at the distance where it lies. The line runs along the grid's other
    /// axis; it is drawn whole where the grid is at full strength, and in pieces that fade
    /// towards its ends.
    pub fn pieces(&self, offset: f64) -> Vec<(f64, f64, f32)> {
        let mut out = Vec::new();
        self.for_each_piece(offset, |s0, s1, alpha| out.push((s0, s1, alpha)));
        out
    }
}

/// Where the ground grid is centred: where the view's axis (`back`, through the camera's target
/// `tf`) meets the plane through the origin with normal `n`, so the middle of the view has grid
/// (#3087). At a grazing slant, return smoothly toward the point under the target: the actual
/// intersection runs beyond the visible grid and jumps to the other side at the horizon.
pub fn grid_centre(tf: Vec3, back: Vec3, n: Vec3, ext: f64) -> Vec3 {
    let height = tf.dot(n);
    let under = tf - n * height;
    let slant = back.dot(n);
    // Use the same minimum slant as grid_ext and GridFade. Above it, this is the view-axis
    // intersection; below it, the offset tends continuously to zero instead of infinity.
    let reach_slant = slant.abs().max(0.25);
    let along = (back - n * slant) * (-height * slant / (reach_slant * reach_slant));
    let len = along.len();
    if len > ext && len > 0.0 { under + along * (ext / len) } else { under + along }
}

/// One straight piece of a drawn grid line, in the grid's coordinates ([`GridLayout`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridPiece {
    pub a: Vec3,
    pub b: Vec3,
    /// How much of the line is a major one (0..1): its colour blends from the minor to the major
    /// grid colour by it.
    pub major: f32,
    /// How strongly it is drawn (0..1): the line's weight, as faint as the fade makes it there.
    pub alpha: f32,
    /// Its width, in points.
    pub width: f32,
}

/// Where a drawn grid lies and how far it reaches: its middle `c` on the plane spanned by `u` and
/// `v` through `origin`, and its fade with the distance from `c`. Every app that draws the
/// workspace grid takes its lines from here ([`GridLayout::for_each_piece`]), so the grid at a
/// given view is the same grid in each (SolidCraft's viewport, FieldCraft's inside SolidCraft).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLayout {
    pub c: Vec3,
    pub u: Vec3,
    pub v: Vec3,
    pub origin: Vec3,
    pub fade: GridFade,
}

impl GridLayout {
    /// The workspace grid of `cam`'s view on origin plane `plane` of the camera's Z-up frame (the
    /// ground, or the upright plane facing the view: [`grid_plane`]), in that frame. Centred where
    /// the view's axis meets the plane (#3087), snapped to the major step, and faded out before
    /// its own edge and before the picture's far plane, `far` from the eye, cuts it (#4214).
    pub fn ground(cam: &Camera, far: f64, plane: GridPlane) -> GridLayout {
        let half_height = cam.half_height();
        let major = grid_step(half_height).1;
        let (u, v) = plane.axes();
        let tf = cam.to_frame(cam.target);
        let back = cam.to_frame(cam.back());
        let n = u.cross(v);
        let slant = back.dot(n);
        let ext = grid_ext(half_height, major, slant);
        let centre = grid_centre(tf, back, n, ext);
        let snap = |a: Vec3| a * ((centre.dot(a) / major).round() * major);
        let c = snap(u) + snap(v);
        let far_reach = grid_far_reach(cam, far, cam.from_frame(c), cam.from_frame(n));
        GridLayout { c, u, v, origin: Vec3::ZERO, fade: GridFade::new(half_height, slant, ext, far_reach) }
    }

    /// Visit each piece of the grid's lines for a view of the given half height: every level of
    /// [`grid_lines`] across both axes, each line in the pieces its fade draws it in.
    pub fn for_each_piece(&self, half_height: f64, mut f: impl FnMut(GridPiece)) {
        let (at_u, at_v) = ((self.c - self.origin).dot(self.u), (self.c - self.origin).dot(self.v));
        for (along, across, at) in [(self.v, self.u, at_u), (self.u, self.v, at_v)] {
            for line in grid_lines(half_height, at, self.fade.end, 300) {
                let base = self.c + across * line.offset;
                // A line two levels share with different kinds blends between the minor and the
                // major look.
                let width = 0.7 + 0.3 * line.major;
                self.fade.for_each_piece(line.offset, |s0, s1, alpha| {
                    f(GridPiece { a: base + along * s0, b: base + along * s1, major: line.major, alpha: alpha * line.weight, width });
                });
            }
        }
    }
}

/// How many pieces a grid line's fading end is drawn in: enough that the grid dims evenly, few
/// enough that the grid stays cheap to draw.
const GRID_FADE_STEPS: u32 = 12;

/// How far the grid reaches before the picture's far plane cuts the ground: the distance on the
/// grid's plane from the middle of the view to where the far plane ends it (#4214). Looking
/// straight down, the ground's depth does not grow and the far plane never cuts it.
///
/// `c` is the middle of the view and `n` the grid's normal, both in the world.
pub fn grid_far_reach(cam: &Camera, far: f64, c: Vec3, n: Vec3) -> f64 {
    let eye = cam.eye();
    // The direction the camera looks, and where it looks on the grid's plane: the ground's
    // forward direction, which the depth grows along.
    let view = -cam.back();
    let forward = view - n * view.dot(n);
    let len = forward.len();
    if len < 1e-9 {
        return f64::INFINITY;
    }
    let depth = (c - eye).dot(view);
    if far <= depth {
        return 0.0;
    }
    (far - depth) / len
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The minor step is 1, 2 or 5 times a power of ten near a tenth of the view's half height,
    /// the major five minor; a view with no height still has a step.
    #[test]
    fn the_grid_steps_by_one_two_and_five_with_the_view() {
        assert_eq!(grid_step(1000.0), (100.0, 500.0));
        assert_eq!(grid_step(300.0), (20.0, 100.0));
        assert_eq!(grid_step(600.0), (50.0, 250.0));
        assert_eq!(grid_step(10.0), (1.0, 5.0));
        let (minor, major) = grid_step(0.0);
        assert!(minor > 0.0 && major == minor * 5.0);
    }

    /// #4214: the grid's half size, the one the picture and the window share: the grid reaches as
    /// far on its plane as the view is wide, and further as the plane is seen at a slant.
    #[test]
    fn the_grid_reaches_further_as_its_plane_is_seen_at_a_slant() {
        let major = grid_step(40.0).1;
        let flat = grid_ext(40.0, major, 1.0);
        assert_eq!(flat, (40.0 * 3.0 / major).ceil() * major, "seen face on, the grid reaches as far as the view is wide");
        assert!(grid_ext(40.0, major, 0.5) > flat, "seen at a slant, the grid reaches further on its plane");
        // A plane seen edge-on keeps a usable size.
        assert!(grid_ext(40.0, major, 0.0).is_finite());
    }
}
