//! Tab and Slot: where the tabs go along each stretch of a plate joint, and the laser cut
//! outlines of the tabs and their slots.
//!
//! Upstream: no counterpart. Plain float maths on numbers the caller has read from exact faces
//! ([`crate::plate_contact`] finds the plate joints and their stretches); no contact code here.
//!
//! Words (design 6.1): a stretch `[a, b]` of length `L = b − a`; `W` the tab width; `e` the end
//! distance; `U = L − 2e` the usable length; `g` the space between neighbouring tabs; `q` the
//! spacing (tab start to tab start); `c` the slot clearance at each end of a tab, along the edge
//! (`c_t` the one across the tab plate's thickness); `g_min` the least space between two
//! tabs, from the rules of design 6.3 (for laser cuts [`laser_g_min`]). Tab `k` of a stretch runs
//! `u ∈ [u_k, u_k + W]`, numbered in increasing `u`.
//!
//! | Rust                         | Upstream |
//! |------------------------------|----------|
//! | [`LENGTH_SLACK`], [`MAX_TABS`] | none   |
//! | [`Layout`], [`StretchSkip`], [`place`] | none |
//! | [`laser_g_min`], [`router_g_min`], [`relief_reach`], [`varied_relief_reach`] | none |
//! | [`TabSkip`], [`tab_outline`] | none     |
//! | [`slot_outline`], [`slot_outline_split`], [`slot_outline_along`] | none |
//! | [`SlotRelief`], [`relieved_slot_outline`], [`relieved_slot_outline_along`] | none |
//! | [`apart`]                    | none     |
//! | [`vary`], [`stretch_seed`]    | none     |

use crate::dogbone;
use crate::{Refused, Result};
use cad_geom::det::DetMath;
use solidcraft_kernel::affine::{LoopPlacement, loop_distance, loop_holds, loop_placement, region_extent_along};
use solidcraft_math::prelude::*;
use solidcraft_math::{Loop2, Region2, Seg2, Vec2, Vec3};

/// The relative slack with which a spacing fits a whole number of times (design 5.1, 6.2): `n`
/// spacings fit in `U − W` when `n q ≤ U − W + LENGTH_SLACK · max(U − W, n q)`. Picked well over
/// the rounding of a few f64 sums and products of lengths and well under any length a person
/// types on purpose.
pub const LENGTH_SLACK: f64 = 1.0e-9;

/// The most tabs [`place`] lays out on one stretch; more is refused, not allocated. Far past
/// what the tool-face cap of design 6.4 lets one cut take.
pub const MAX_TABS: usize = 100_000;

/// The narrowest tab [`vary`] makes, as a fraction of the nominal width.
const VARY_FLOOR: f64 = 0.1;

const OP: &str = "tab_slot";

/// How the tabs of a stretch are laid out (design 6.2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layout {
    /// `N = max(1, round((U + 3W) / (4W)))`, then at most as many as `g_min` lets fit.
    Auto,
    /// This many tabs per stretch; one is centred, more run from end distance to end distance.
    Count(u32),
    /// The most tabs at this spacing (tab start to tab start) that fit, centred in `U`.
    Spacing(f64),
}

/// Why a stretch (or, for [`StretchSkip::SpacingTooSmall`], its plate joint) gets no tabs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StretchSkip {
    /// `too_short`: the stretch is `length` long and needs `need` (one tab and an end distance at
    /// each end, or the asked count with spaces of `g_min`); `most` tabs would fit (0 when not
    /// even one does).
    TooShort {
        /// The stretch's length `L`.
        length: f64,
        /// The length the asked layout needs.
        need: f64,
        /// The most tabs that fit with spaces of at least `g_min`.
        most: usize,
    },
    /// `spacing_too_small`: the spacing leaves `space = q − W` between tabs, less than `least`.
    SpacingTooSmall {
        /// The space the spacing leaves between neighbouring tabs.
        space: f64,
        /// The least space allowed, `g_min`.
        least: f64,
    },
}

impl StretchSkip {
    /// The skip's reason id of design v2 11.3: `too_short` (stretch) or `spacing_too_small`
    /// (pair).
    #[must_use]
    pub const fn reason_id(&self) -> &'static str {
        match self {
            Self::TooShort { .. } => "too_short",
            Self::SpacingTooSmall { .. } => "spacing_too_small",
        }
    }
}

/// The least space between two laser-cut tabs (design 6.3, laser row): the web of the slot plate
/// between two slots, `2c + min_land`.
///
/// # Errors
///
/// invalid input for a clearance or land that is not finite and non-negative.
pub fn laser_g_min(clearance: f64, min_land: f64) -> Result<f64> {
    if !(non_negative(clearance) && non_negative(min_land)) {
        return Err(invalid("clearance and land must be finite and non-negative"));
    }
    Ok(2.0 * clearance + min_land)
}

/// The least space between two router-cut tabs (relief design 6): [`laser_g_min`] with each
/// slot's clearance grown by its relief's reach `s` past the slot's short wall along `u`
/// ([`relief_reach`]), `2(c + s) + min_land`.
///
/// # Errors
///
/// Invalid input for a clearance, land or reach that is not finite and
/// non-negative, or a spacing that overflows to infinity.
pub fn router_g_min(clearance: f64, min_land: f64, reach: f64) -> Result<f64> {
    if !(non_negative(clearance) && non_negative(min_land) && non_negative(reach)) {
        return Err(invalid("clearance, land and relief reach must be finite and non-negative"));
    }
    let g = 2.0 * (clearance + reach) + min_land;
    if !g.is_finite() {
        return Err(invalid("the router tab spacing overflows"));
    }
    Ok(g)
}

/// The tab starts `u_k` of the stretch `[a, b]` (design 6.2, 6.3), in increasing order, or why
/// it gets none. Every `u_k` is computed from `k` in one expression, never by adding pitches.
///
/// # Errors
///
/// invalid input for a stretch whose ends are not finite and ordered, a tab width
/// or spacing that is not finite and positive, an end distance or `g_min` that is not finite and
/// non-negative, or a count of 0.
pub fn place(stretch: (f64, f64), layout: Layout, width: f64, end_distance: f64, g_min: f64) -> Result<std::result::Result<Vec<f64>, StretchSkip>> {
    let (a, b) = stretch;
    if !(a.is_finite() && b.is_finite() && a <= b) {
        return Err(invalid("a stretch's ends must be finite and ordered"));
    }
    if !(width.is_finite() && width > 0.0) {
        return Err(invalid("the tab width must be finite and positive"));
    }
    if !(non_negative(end_distance) && non_negative(g_min)) {
        return Err(invalid("the end distance and least space must be finite and non-negative"));
    }
    let length = b - a;
    if !length.is_finite() {
        return Err(invalid("a stretch's length must be finite"));
    }
    let usable = length - 2.0 * end_distance;
    // The most tabs with spaces of at least g_min: (N − 1) g_min + N W ≤ U.
    let most = if usable < width { 0 } else { whole((usable + g_min) / (width + g_min)).max(1) };
    let too_short = |need: f64| Ok(Err(StretchSkip::TooShort { length, need, most }));
    match layout {
        Layout::Count(0) => Err(invalid("the count must be at least 1")),
        Layout::Count(count) => {
            let n = count as usize;
            let need = (n as f64 - 1.0) * g_min + n as f64 * width + 2.0 * end_distance;
            if usable < width {
                return too_short(width + 2.0 * end_distance);
            }
            if n == 1 {
                return Ok(Ok(vec![a + (length - width) / 2.0]));
            }
            let space = (usable - n as f64 * width) / (n as f64 - 1.0);
            if space < g_min {
                return too_short(need);
            }
            let start = a + end_distance;
            starts(n, |k| start + k as f64 * (width + space))
        }
        Layout::Auto => {
            if usable < width {
                return too_short(width + 2.0 * end_distance);
            }
            let wanted = whole(((usable + 3.0 * width) / (4.0 * width)).round()).max(1);
            let n = wanted.min(most);
            if n == 1 {
                return Ok(Ok(vec![a + (length - width) / 2.0]));
            }
            let space = (usable - n as f64 * width) / (n as f64 - 1.0);
            let start = a + end_distance;
            starts(n, |k| start + k as f64 * (width + space))
        }
        Layout::Spacing(q) => {
            if !(q.is_finite() && q > 0.0) {
                return Err(invalid("the spacing must be finite and positive"));
            }
            if q - width < g_min {
                return Ok(Err(StretchSkip::SpacingTooSmall { space: q - width, least: g_min }));
            }
            if usable < width {
                return too_short(width + 2.0 * end_distance);
            }
            let room = usable - width;
            // room is finite and q positive and finite, so room / q is not NaN.
            if room / q > MAX_TABS as f64 {
                return Err(invalid("more tabs on one stretch than MAX_TABS"));
            }
            let fits = |m: usize| {
                let span = m as f64 * q;
                span <= room + LENGTH_SLACK * room.max(span)
            };
            let mut gaps = whole(room / q);
            while gaps > 0 && !fits(gaps) {
                gaps -= 1;
            }
            while fits(gaps + 1) {
                gaps += 1;
            }
            let group = gaps as f64 * q + width;
            let start = a + end_distance + (usable - group) / 2.0;
            starts(gaps.saturating_add(1), |k| start + k as f64 * q)
        }
    }
}

/// `n` starts from `at(k)`, or a refusal past [`MAX_TABS`].
fn starts(n: usize, at: impl Fn(usize) -> f64) -> Result<std::result::Result<Vec<f64>, StretchSkip>> {
    if n > MAX_TABS {
        return Err(invalid("more tabs on one stretch than MAX_TABS"));
    }
    Ok(Ok((0..n).map(at).collect()))
}

/// The seed of stretch `index` of a joint seeded `seed` (a splitmix64 step of both), so that each
/// stretch draws its own run of widths and one stretch's tab count does not shift another's.
/// Keyed on the index, so removing or reordering a stretch of the same plate pair reshuffles the
/// widths of the stretches after it. Keying on the stretch's position instead was rejected: any
/// resize moves a stretch's midpoint and so would reroll every tab.
#[must_use]
pub fn stretch_seed(seed: u64, index: usize) -> u64 {
    splitmix(seed ^ splitmix(index as u64 ^ 0xA5A5_5A5A_1234_5678))
}

/// One step of splitmix64: the next state and its output. Own small generator, so the widths of a
/// seed are the same on every platform and build.
fn splitmix(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The tabs of [`place`] (`starts`, each `width` wide) with their widths varied (request 3):
/// tab `k` gets `width + u · jitter`, `u ∈ [−1, 1]` drawn from a splitmix64 chain started at
/// `seed` and run along the stretch in order (so the same seed gives the same widths, and a tab
/// does not depend on those after it), but never under a tenth of `width`. A tab keeps its
/// centre where the room allows. Each tab's room is the usable length `[a + e, b − e]` at the
/// ends and, between two tabs, half of the space beyond `g_min` on each side, so the varied
/// layout never leaves the usable length and keeps `g_min` between neighbours, whatever the
/// draws. Returns `(start, width)` per tab. A `jitter` of 0 returns the tabs as placed. The slot
/// and the tab are cut from the same pair, so both plates see the same layout.
///
/// # Errors
///
/// invalid input for a `jitter` that is not finite and non-negative, a `seed`
/// aside (any is fine), or a stretch, width, end distance or `g_min` as [`place`] refuses.
pub fn vary(stretch: (f64, f64), starts: &[f64], width: f64, end_distance: f64, g_min: f64, seed: u64, jitter: f64) -> Result<Vec<(f64, f64)>> {
    if !non_negative(jitter) {
        return Err(invalid("the width jitter must be finite and non-negative"));
    }
    let (a, b) = stretch;
    if !(a.is_finite() && b.is_finite() && a <= b && width.is_finite() && width > 0.0) {
        return Err(invalid("a stretch and the tab width must be finite, ordered and positive"));
    }
    if !(non_negative(end_distance) && non_negative(g_min)) {
        return Err(invalid("the end distance and least space must be finite and non-negative"));
    }
    if jitter == 0.0 {
        return Ok(starts.iter().map(|&u| (u, width)).collect());
    }
    let mut state = seed;
    let mut out = Vec::with_capacity(starts.len());
    for (k, &start) in starts.iter().enumerate() {
        state = splitmix(state);
        // The top 53 bits as a fraction of [0, 1), then [-1, 1).
        let u = (state >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0;
        let wanted = (width + u * jitter).max(VARY_FLOOR * width);
        let lo = match k.checked_sub(1).and_then(|p| starts.get(p)) {
            None => a + end_distance,
            Some(&prev) => start - ((start - (prev + width)) - g_min).max(0.0) / 2.0,
        };
        let hi = match starts.get(k + 1) {
            None => b - end_distance,
            Some(&n) => start + width + ((n - (start + width)) - g_min).max(0.0) / 2.0,
        };
        // A tab laid out by place() sits inside its room; keep it so even past rounding.
        let (lo, hi) = (lo.min(start), hi.max(start + width));
        let w = wanted.min(hi - lo);
        let centre = start + width / 2.0;
        // `min` then `max`, not `clamp`: a width that fills the whole room can leave `hi - w` a
        // rounding below `lo`, and the tab then starts at `lo`.
        let s = (centre - w / 2.0).min(hi - w).max(lo);
        out.push((s, w));
    }
    Ok(out)
}

/// Why one tab is not made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TabSkip {
    /// `tab_too_short`: the tab's length `t_S + protrusion` is not positive (design 7.1).
    TooShort {
        /// The tab's length.
        length: f64,
    },
    /// `roots_meet`: the tab's two root reliefs meet across the tab (their bites add up to the
    /// tab's width at some depth), so cutting them would sever the tab from its plate (review
    /// of PR 24576). A smaller bit, a wider tab or root reliefs off builds.
    RootsMeet,
}

impl TabSkip {
    /// The skip's reason id of design v2 11.3: `tab_too_short`, or `roots_meet`.
    #[must_use]
    pub const fn reason_id(&self) -> &'static str {
        match self {
            Self::TooShort { .. } => "tab_too_short",
            Self::RootsMeet => "roots_meet",
        }
    }
}

/// Tab `k`'s outline in the tab plate's frame `(u, z)` (design 7.1): `u ∈ [u_k, u_k + W]`,
/// `z ∈ [−h, δ]`, with `h = t_S + protrusion` the tab's length and `δ` the level of T's end face
/// above P. Counter-clockwise.
///
/// # Errors
///
/// invalid input for a non-finite start, length or level, or a width that is not
/// finite and positive.
pub fn tab_outline(start: f64, width: f64, length: f64, level: f64) -> Result<std::result::Result<Region2, TabSkip>> {
    tab_outline_chamfered(start, width, length, level, 0.0)
}

/// [`tab_outline`] with the two outer corners of the tab's free end (`z = −h`) chamfered by
/// `chamfer` along both edges, so the tab enters its slot easily. The slot is not chamfered.
/// `chamfer` 0 is the plain rectangle.
///
/// # Errors
///
/// Those of [`tab_outline`], and invalid input for a chamfer that is negative or
/// not finite, or that is not less than half the width or not less than the tab's length.
pub fn tab_outline_chamfered(start: f64, width: f64, length: f64, level: f64, chamfer: f64) -> Result<std::result::Result<Region2, TabSkip>> {
    if !(start.is_finite() && length.is_finite() && level.is_finite()) {
        return Err(invalid("a tab's start, length and level must be finite"));
    }
    if !(width.is_finite() && width > 0.0) {
        return Err(invalid("the tab width must be finite and positive"));
    }
    if !non_negative(chamfer) {
        return Err(invalid("the tip chamfer must be finite and non-negative"));
    }
    if length <= 0.0 {
        return Ok(Err(TabSkip::TooShort { length }));
    }
    if chamfer == 0.0 {
        return Ok(Ok(rectangle((start, -length), (start + width, level))));
    }
    if chamfer >= width / 2.0 || chamfer >= length {
        return Err(invalid("the tip chamfer must be less than half the tab width and less than the tab's length"));
    }
    let (x0, x1, z) = (start, start + width, -length);
    let p = [
        Vec2::new(x0 + chamfer, z),
        Vec2::new(x1 - chamfer, z),
        Vec2::new(x1, z + chamfer),
        Vec2::new(x1, level),
        Vec2::new(x0, level),
        Vec2::new(x0, z + chamfer),
    ];
    Ok(Ok(Region2 { outer: Loop2 { segs: p.iter().zip(p.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect() }, holes: Vec::new() }))
}

/// [`tab_outline`] with the tab's length `h = t_S + protrusion` (design 6.1), `t_S` S's
/// thickness under P as [`crate::plate_contact::slot_thickness`] reads it.
///
/// # Errors
///
/// Those of [`tab_outline`], and invalid input when S has no face below P
/// (`slot_thickness` `None`) or a non-finite protrusion.
pub fn tab_outline_for(
    start: f64,
    width: f64,
    slot_thickness: Option<f64>,
    protrusion: f64,
    level: f64,
    chamfer: f64,
) -> Result<std::result::Result<Region2, TabSkip>> {
    let t_s = slot_thickness.ok_or_else(|| invalid("the slot plate has no face below P"))?;
    if !protrusion.is_finite() {
        return Err(invalid("the protrusion must be finite"));
    }
    tab_outline_chamfered(start, width, t_s + protrusion, level, chamfer)
}

/// Slot `k`'s laser outline in P's frame `(u, w)` (design 7.2): `u ∈ [u_k − c, u_k + W + c]`,
/// `w ∈ [w_A − c, w_B + c]`, with `w_A < w_B` the levels of the tab plate's faces A and B.
/// Counter-clockwise.
///
/// # Errors
///
/// invalid input for a negative or non-finite clearance (refused before
/// evaluation, design 7.2), a non-finite start, a width that is not finite and positive, or
/// faces that are not finite and ordered.
pub fn slot_outline(start: f64, width: f64, faces: (f64, f64), clearance: f64) -> Result<Region2> {
    slot_outline_split(start, width, faces, clearance, clearance)
}

/// [`slot_outline`] with its own room across the tab plate's thickness, `c_t` the thickness
/// clearance: `u ∈ [u_k − c, u_k + W + c]` along the edge and `w ∈ [w_A − c_t, w_B + c_t]`
/// across. Counter-clockwise.
///
/// # Errors
///
/// Those of [`slot_outline`], and invalid input for a thickness clearance that is
/// not finite and non-negative.
pub fn slot_outline_split(start: f64, width: f64, faces: (f64, f64), clearance: f64, thickness_clearance: f64) -> Result<Region2> {
    if !non_negative(thickness_clearance) {
        return Err(invalid("the thickness clearance must be finite and non-negative"));
    }
    if !non_negative(clearance) {
        return Err(invalid("the clearance must be finite and non-negative"));
    }
    if !(start.is_finite() && width.is_finite() && width > 0.0) {
        return Err(invalid("a slot's start must be finite and its width positive"));
    }
    let (wa, wb) = faces;
    if !(wa.is_finite() && wb.is_finite() && wa < wb) {
        return Err(invalid("the tab plate's faces must be finite and ordered"));
    }
    Ok(rectangle((start - clearance, wa - thickness_clearance), (start + width + clearance, wb + thickness_clearance)))
}

/// [`slot_outline_split`] for a strip running along `d` in P's frame `(x, y)`: the outline is laid out
/// in the strip's own `(u, w)`, `u` along `d` and `w` a quarter turn left of it (as
/// [`crate::plate_contact::strip_defects`] reads them), then turned into P's frame, still
/// counter-clockwise.
///
/// # Errors
///
/// Those of [`slot_outline_split`], and invalid input for a `d` that is not a finite
/// unit vector.
pub fn slot_outline_along(start: f64, width: f64, faces: (f64, f64), clearance: f64, thickness_clearance: f64, d: Vec2) -> Result<Region2> {
    check_unit(d)?;
    turn_along(&slot_outline_split(start, width, faces, clearance, thickness_clearance)?, d)
}

/// [`relieved_slot_outline`] for a strip running along `d` in P's frame `(x, y)`, turned as
/// [`slot_outline_along`] turns the plain outline: each line's ends and each arc's centre turn,
/// and each arc's start angle gains `atan2(d)` (relief design 8); radii and sweeps are kept, so
/// the outline stays counter-clockwise.
///
/// # Errors
///
/// Those of [`relieved_slot_outline`], and invalid input for a `d` that is not a
/// finite unit vector.
pub fn relieved_slot_outline_along(
    start: f64,
    width: f64,
    faces: (f64, f64),
    clearance: f64,
    thickness_clearance: f64,
    relief: &SlotRelief,
    d: Vec2,
) -> Result<std::result::Result<Region2, SlotSkip>> {
    check_unit(d)?;
    match relieved_slot_outline(start, width, faces, clearance, thickness_clearance, relief)? {
        Ok(region) => Ok(Ok(turn_along(&region, d)?)),
        Err(skip) => Ok(Err(skip)),
    }
}

/// Refuses a strip direction that is not a finite unit vector.
fn check_unit(d: Vec2) -> Result<()> {
    if d.x.is_finite() && d.y.is_finite() && (d.x.det_hypot(d.y) - 1.0).abs() <= 1e-9 {
        Ok(())
    } else {
        Err(invalid("the strip's direction is not unit"))
    }
}

/// A slot outline laid out in a strip's `(u, w)` turned into P's frame by the unit `d` (`u` onto
/// `d`): lines turn their ends, arcs their centre and their start angle (by `atan2(d)`). `d` is
/// normalised once, so a `d` within [`check_unit`]'s tolerance turns every point by the same
/// rotation the arcs' angles take and the arcs still meet their lines.
fn turn_along(region: &Region2, d: Vec2) -> Result<Region2> {
    let len = d.x.det_hypot(d.y);
    let (ux, uy) = (d.x / len, d.y / len);
    let turn = |p: Vec2| Vec2::new(p.x * ux - p.y * uy, p.x * uy + p.y * ux);
    let angle = uy.det_atan2(ux);
    let segs = region
        .outer
        .segs
        .iter()
        .map(|s| match *s {
            Seg2::Line { a, b } => Ok(Seg2::Line { a: turn(a), b: turn(b) }),
            Seg2::Arc { center, radius, start, sweep } => Ok(Seg2::Arc { center: turn(center), radius, start: start + angle, sweep }),
            _ => Err(invalid("a slot outline has only lines and arcs")),
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Region2 { outer: Loop2 { segs }, holes: Vec::new() })
}

/// The router reliefs of a joint (relief design 3, 7): how each inside corner of a slot (and,
/// with `tab_roots`, each tab's two roots on the tab plate) is relieved for a round bit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotRelief {
    /// Dogbone's options: the bit's radius, [`dogbone::Style::Normal`] or
    /// [`dogbone::Style::TBone`], and the largest corner angle (π/2 here).
    pub options: dogbone::Options,
    /// Whether the tab roots on the tab plate are relieved too.
    pub tab_roots: bool,
}

/// [`slot_outline_split`] with each of its 4 corners relieved for a round bit (relief design
/// 4.1): the clearance rectangle united with the circle [`dogbone::corner_centre`] places in each
/// corner. Each corner becomes one arc of the bit's radius, from the far end of the incoming
/// wall's chord ([`dogbone::wall_chord`]) round the outside to the far end of the outgoing
/// wall's, so the outline is 4 lines and 4 arcs, counter-clockwise, starting with corner
/// `(u_k − c, w_A − c_t)`'s arc. The corners are lifted to `(x, y, 0)` about `+z`, so a T-bone's
/// tie break between equal walls turns the same way round at every corner.
///
/// `Ok(Err(_))` skips the slot (relief design 4.1): [`SlotSkip::BitTooWide`] when the bit's
/// diameter is more than the slot's shorter side, [`SlotSkip::ReliefsMeet`] when two corners'
/// chords meet on a wall (no straight stretch of it left between them).
///
/// # Errors
///
/// Those of [`slot_outline_split`] and [`dogbone::Options::checked`];
/// Invalid input for a [`dogbone::Style::Minimal`] relief (its circle does not
/// pass through the corner) or a corner the options do not relieve.
pub fn relieved_slot_outline(
    start: f64,
    width: f64,
    faces: (f64, f64),
    clearance: f64,
    thickness_clearance: f64,
    relief: &SlotRelief,
) -> Result<std::result::Result<Region2, SlotSkip>> {
    let options = relief.options.checked()?;
    if matches!(options.style, dogbone::Style::Minimal { .. }) {
        return Err(invalid("a slot relief is a dogbone or a T-bone"));
    }
    let rect = slot_outline_split(start, width, faces, clearance, thickness_clearance)?;
    let corners: Vec<Vec2> = rect.outer.segs.iter().map(Seg2::start).collect();
    let n = corners.len();
    let r = options.radius;
    let shortest = corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&p, &q)| wall(p, q).1).fold(f64::INFINITY, f64::min);
    if 2.0 * r > shortest {
        return Ok(Err(SlotSkip::BitTooWide));
    }
    let axis = Vec3::new(0.0, 0.0, 1.0);
    let mut arcs = Vec::new();
    // Corner i: walls out to corner i + 1 (`a`) and back to corner i − 1 (`b`).
    let nexts = corners.iter().cycle().skip(1);
    let prevs = corners.iter().cycle().skip(n.saturating_sub(1));
    for ((&p, &next), &prev) in corners.iter().zip(nexts).zip(prevs) {
        let (a, la) = wall(p, next);
        let (b, lb) = wall(p, prev);
        let Ok(centre) = dogbone::corner_centre(a, b, axis, la, lb, &options)? else {
            return Err(invalid("a slot corner the relief options do not relieve"));
        };
        let miss = || invalid("a slot relief misses its corner's walls");
        let (_, far_a) = dogbone::wall_chord(centre, a, r).ok_or_else(miss)?;
        let (_, far_b) = dogbone::wall_chord(centre, b, r).ok_or_else(miss)?;
        if far_a + far_b <= 0.0 {
            return Err(miss());
        }
        let c = Vec2::new(p.x + centre.x, p.y + centre.y);
        let from = (b.y * far_b - centre.y).det_atan2(b.x * far_b - centre.x);
        let to = (a.y * far_a - centre.y).det_atan2(a.x * far_a - centre.x);
        // Counter-clockwise from the incoming wall round the outside to the outgoing wall.
        let sweep = (to - from).rem_euclid(std::f64::consts::TAU);
        if sweep <= 0.0 {
            return Err(miss());
        }
        arcs.push((Seg2::Arc { center: c, radius: r, start: from, sweep }, far_a, far_b, la));
    }
    let mut segs = Vec::new();
    for ((arc, far_a, _, la), (next, _, next_far_b, _)) in arcs.iter().zip(arcs.iter().cycle().skip(1)) {
        if la - far_a - next_far_b <= LENGTH_SLACK * la {
            return Ok(Err(SlotSkip::ReliefsMeet));
        }
        segs.push(*arc);
        segs.push(Seg2::Line { a: arc.end(), b: next.start() });
    }
    Ok(Ok(Region2 { outer: Loop2 { segs }, holes: Vec::new() }))
}

/// How far a slot's reliefs reach past its short walls along `u` (relief design 6): the most of
/// `max(0, r − centre · n)` over the 4 corners of [`slot_outline_split`]'s rectangle, `centre`
/// the circle's centre from the corner ([`dogbone::corner_centre`]) and `n` the unit direction
/// of the corner's wall along `u`, into the slot. For a 90° corner: a dogbone `r (1 − 1/√2)`, a
/// T-bone biting the walls along `u` 0, one biting the walls across `r`. The slot's place along
/// the strip does not change it, so it takes no start.
///
/// # Errors
///
/// Those of [`slot_outline_split`] and [`dogbone::Options::checked`];
/// Invalid input for a [`dogbone::Style::Minimal`] relief or a corner the options
/// do not relieve.
pub fn relief_reach(width: f64, faces: (f64, f64), clearance: f64, thickness_clearance: f64, relief: &SlotRelief) -> Result<f64> {
    let options = relief.options.checked()?;
    if matches!(options.style, dogbone::Style::Minimal { .. }) {
        return Err(invalid("a slot relief is a dogbone or a T-bone"));
    }
    let rect = slot_outline_split(0.0, width, faces, clearance, thickness_clearance)?;
    let corners: Vec<Vec2> = rect.outer.segs.iter().map(Seg2::start).collect();
    let n = corners.len();
    let axis = Vec3::new(0.0, 0.0, 1.0);
    let nexts = corners.iter().cycle().skip(1);
    let prevs = corners.iter().cycle().skip(n.saturating_sub(1));
    let mut reach = 0.0_f64;
    for ((&p, &next), &prev) in corners.iter().zip(nexts).zip(prevs) {
        let (a, la) = wall(p, next);
        let (b, lb) = wall(p, prev);
        let Ok(centre) = dogbone::corner_centre(a, b, axis, la, lb, &options)? else {
            return Err(invalid("a slot corner the relief options do not relieve"));
        };
        // The corner's wall along u: the one of `a`, `b` running more along x.
        let along = if a.x.abs() >= b.x.abs() { a } else { b };
        reach = reach.max(options.radius - centre.dot(along));
    }
    Ok(reach)
}

/// [`relief_reach`] for every width [`vary`] can give a tab of nominal `width` with `jitter`:
/// the most of the reach at the nominal width, the narrowest `max(width − jitter, width / 10)`
/// and the widest `width + jitter`. A narrower tab can turn a near-square slot so that a
/// [`dogbone::Side::Longer`] T-bone bites the walls across and reaches the bit's radius past
/// the slot's end; spacing the tabs for this reach ([`router_g_min`]) keeps `min_land` between
/// every pair of varied slots (review of PR 24576). A width whose corners the options do not
/// relieve adds nothing: its slot is skipped and cut nowhere. A `jitter` of 0 is the nominal
/// reach.
///
/// # Errors
///
/// Those of [`relief_reach`] at the nominal width; invalid input for a `jitter`
/// that is not finite and non-negative.
pub fn varied_relief_reach(width: f64, jitter: f64, faces: (f64, f64), clearance: f64, thickness_clearance: f64, relief: &SlotRelief) -> Result<f64> {
    if !non_negative(jitter) {
        return Err(invalid("the width jitter must be finite and non-negative"));
    }
    let nominal = relief_reach(width, faces, clearance, thickness_clearance, relief)?;
    if jitter == 0.0 {
        return Ok(nominal);
    }
    let narrowest = (width - jitter).max(VARY_FLOOR * width);
    let mut reach = nominal;
    for w in [narrowest, width + jitter] {
        if let Ok(s) = relief_reach(w, faces, clearance, thickness_clearance, relief) {
            reach = reach.max(s);
        }
    }
    Ok(reach)
}

/// The root reliefs of tab `k` on the tab plate (relief design 4.2), in T's frame `(u, z)`: one
/// full circle of the bit's radius (two half arcs, counter-clockwise) at each of the tab's roots
/// `(u_k, δ)` and `(u_k + W, δ)`, `δ = level`, placed by [`dogbone::corner_centre`] in the void
/// wedge between T's end face (`∓u`, `lands.0` long before the tab and `lands.1` after it, to the
/// next tab's root or the stretch's end) and the tab's side (`−z`, the tab's length `h + δ`).
/// The corners are lifted to `(x, y, 0)` about `+z`, as the slot's are. Left root first.
/// Empty when `relief.tab_roots` is off. The circles are cut from T only; they may overlap in a
/// short land, which only scallops T's end face, so no land is refused for it.
///
/// # Errors
///
/// [`dogbone::Options::checked`]'s; invalid input for a [`dogbone::Style::Minimal`]
/// relief, a start or level that is not finite, a width that is not finite and positive, lands
/// that are not finite and non-negative, a tab whose side `h + δ` is not finite and positive, or
/// a root the options do not relieve.
pub fn root_reliefs(start: f64, width: f64, level: f64, lands: (f64, f64), h: f64, relief: &SlotRelief) -> Result<Vec<Region2>> {
    let options = relief.options.checked()?;
    if matches!(options.style, dogbone::Style::Minimal { .. }) {
        return Err(invalid("a slot relief is a dogbone or a T-bone"));
    }
    if !(start.is_finite() && level.is_finite()) {
        return Err(invalid("a tab's start and level must be finite"));
    }
    if !(width.is_finite() && width > 0.0) {
        return Err(invalid("the tab width must be finite and positive"));
    }
    if !(non_negative(lands.0) && non_negative(lands.1)) {
        return Err(invalid("the lands beside a tab must be finite and non-negative"));
    }
    let side = h + level;
    if !(side.is_finite() && side > 0.0) {
        return Err(invalid("a relieved tab's side must be finite and positive"));
    }
    if !relief.tab_roots {
        return Ok(Vec::new());
    }
    let axis = Vec3::new(0.0, 0.0, 1.0);
    let down = Vec3::new(0.0, -1.0, 0.0);
    let r = options.radius;
    [(start, Vec3::new(-1.0, 0.0, 0.0), lands.0), (start + width, Vec3::new(1.0, 0.0, 0.0), lands.1)]
        .into_iter()
        .map(|(u, along, land)| {
            let Ok(centre) = dogbone::corner_centre(along, down, axis, land, side, &options)? else {
                return Err(invalid("a tab root the relief options do not relieve"));
            };
            let center = Vec2::new(u + centre.x, level + centre.y);
            Ok(Region2 {
                outer: Loop2 {
                    segs: vec![
                        Seg2::Arc { center, radius: r, start: 0.0, sweep: std::f64::consts::PI },
                        Seg2::Arc { center, radius: r, start: std::f64::consts::PI, sweep: std::f64::consts::PI },
                    ],
                },
                holes: Vec::new(),
            })
        })
        .collect()
}

/// [`root_reliefs`] of a planned tab, as [`tab_outline_for`] reads it: the tab's length `h` is
/// the slot plate's thickness under it plus the protrusion.
///
/// # Errors
///
/// Those of [`root_reliefs`], and invalid input for a protrusion that is not
/// finite.
pub fn root_reliefs_for(
    start: f64,
    width: f64,
    slot_thickness: f64,
    protrusion: f64,
    level: f64,
    lands: (f64, f64),
    relief: &SlotRelief,
) -> Result<Vec<Region2>> {
    if !protrusion.is_finite() {
        return Err(invalid("the protrusion must be finite"));
    }
    root_reliefs(start, width, level, lands, slot_thickness + protrusion, relief)
}

/// Whether the root reliefs of the tab `[start, start + width]` ([`root_reliefs`]' circles)
/// would sever it: [`TabSkip::RootsMeet`] when one circle spans the tab's whole width or the two
/// circles overlap or touch (their bites then add up to the tab's width at the depth where they
/// meet), `None` otherwise and when there are no circles (root reliefs off). A region that is
/// not a circle of arcs is ignored.
#[must_use]
pub fn roots_skip(start: f64, width: f64, roots: &[Region2]) -> Option<TabSkip> {
    let circle = |region: &Region2| match region.outer.segs.first() {
        Some(&Seg2::Arc { center, radius, .. }) => Some((center, radius)),
        _ => None,
    };
    let circles: Vec<(Vec2, f64)> = roots.iter().filter_map(circle).collect();
    let end = start + width;
    let spans = circles.iter().any(|&(c, r)| c.x - r <= start && c.x + r >= end);
    let meet = match circles.as_slice() {
        [(a, ra), (b, rb)] => (b.x - a.x).det_hypot(b.y - a.y) <= ra + rb,
        _ => false,
    };
    (spans || meet).then_some(TabSkip::RootsMeet)
}

/// [`roots_skip`] of a planned tab's [`root_reliefs_for`].
///
/// # Errors
///
/// Those of [`root_reliefs_for`].
pub fn roots_skip_for(
    start: f64,
    width: f64,
    slot_thickness: f64,
    protrusion: f64,
    level: f64,
    lands: (f64, f64),
    relief: &SlotRelief,
) -> Result<Option<TabSkip>> {
    let roots = root_reliefs_for(start, width, slot_thickness, protrusion, level, lands, relief)?;
    Ok(roots_skip(start, width, &roots))
}

/// The lands of T's end face beside each tab `(u_k, W_k)` of a stretch `[a, b]` (relief design
/// 4.2), in order along it: before the first tab back to `a`, between neighbours from one's end
/// to the next's start, after the last on to `b`. A land is never below 0.
///
/// # Errors
///
/// Invalid input for a stretch or a tab that is not finite.
pub fn tab_lands(stretch: (f64, f64), tabs: &[(f64, f64)]) -> Result<Vec<(f64, f64)>> {
    let finite = |(x, y): (f64, f64)| x.is_finite() && y.is_finite();
    if !(finite(stretch) && tabs.iter().all(|&t| finite(t))) {
        return Err(invalid("a stretch and its tabs must be finite"));
    }
    let ends = std::iter::once(stretch.0).chain(tabs.iter().map(|&(s, w)| s + w));
    let starts = tabs.iter().skip(1).map(|&(s, _)| s).chain(std::iter::once(stretch.1));
    Ok(tabs.iter().zip(ends).zip(starts).map(|((&(s, w), before), after)| ((s - before).max(0.0), (after - (s + w)).max(0.0))).collect())
}

/// The unit direction from `p` to `q` lifted to `(x, y, 0)`, and the distance.
fn wall(p: Vec2, q: Vec2) -> (Vec3, f64) {
    let (dx, dy) = (q.x - p.x, q.y - p.y);
    let len = dx.det_hypot(dy);
    (Vec3::new(dx / len, dy / len, 0.0), len)
}

/// Why one slot is not cut (design 7.4, the checks before cutting).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SlotSkip {
    /// `at_edge`: the slot is not held clear inside the outer loop of S's face (it would open
    /// S's outline).
    AtEdge,
    /// `over_hole`: the slot comes closer than `MIN_LAND` to a hole of S's face, holds it, or
    /// lies in it (v4 7.4). `web` is the least web of S left beside the hole (0 when they meet).
    OverHole {
        /// The least distance from the slot to the hole.
        web: f64,
    },
    /// `uneven_far_side`: S's far side under the slot is not one face (design 5.6, S steps or a
    /// pocket edge runs under the slot).
    UnevenFarSide,
    /// `no_far_side`: no far face of S lies under the slot (design 5.6).
    NoFarSide,
    /// `bit_too_wide`: the router bit is wider than the slot's shorter side, so it cannot cut
    /// the slot (relief design 4.1).
    BitTooWide,
    /// `reliefs_meet`: two corners' reliefs meet on a wall of the slot; a smaller bit or a
    /// T-bone on the other side may leave room (relief design 4.1).
    ReliefsMeet,
}

impl SlotSkip {
    /// The skip's reason id of design v2 11.3 (tab level): `at_edge`, `over_hole`,
    /// `uneven_far_side`, `no_far_side`, or relief design 4.1's `bit_too_wide` or
    /// `reliefs_meet`.
    #[must_use]
    pub const fn reason_id(&self) -> &'static str {
        match self {
            Self::AtEdge => "at_edge",
            Self::OverHole { .. } => "over_hole",
            Self::UnevenFarSide => "uneven_far_side",
            Self::NoFarSide => "no_far_side",
            Self::BitTooWide => "bit_too_wide",
            Self::ReliefsMeet => "reliefs_meet",
        }
    }
}

/// Design 7.4 for one slot (its outline with the clearance, and in PR B its dogbones) against
/// `face`, the region of S's face in P's frame: `at_edge` unless the slot is `Inside` the outer
/// loop at `tol`; `over_hole` when a hole is nearer than `min_land − tol` (the web the kernel's
/// Apart allows, design 5), or the slot holds a point of the hole or lies inside it. The first failing check
/// names the skip; `Ok(None)` cuts it.
///
/// # Errors
///
/// invalid input for a `tol` that is not finite and positive, a `min_land` not
/// finite and greater than `tol`, or loops the placement cannot decide.
pub fn check_slot(slot: &Region2, face: &Region2, min_land: f64, tol: f64) -> Result<Option<SlotSkip>> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(invalid("the tolerance must be finite and positive"));
    }
    if !(min_land.is_finite() && min_land > tol) {
        return Err(invalid("the least land must be finite and more than the tolerance"));
    }
    let undecided = || invalid("the slot's place on S's face cannot be decided");
    let outline = &slot.outer;
    match loop_placement(outline, &face.outer, tol).ok_or_else(undecided)? {
        LoopPlacement::Inside => {}
        _ => return Ok(Some(SlotSkip::AtEdge)),
    }
    for hole in &face.holes {
        let web = loop_nearest(outline, hole, tol).ok_or_else(undecided)?;
        let probe = hole.segs.first().ok_or_else(undecided)?.start();
        let holds = web > tol && loop_holds(outline, probe).ok_or_else(undecided)?;
        // A slot wholly inside the hole would cut where the plate has no material.
        let start = outline.segs.first().ok_or_else(undecided)?.start();
        let held = web > tol && loop_holds(hole, start).ok_or_else(undecided)?;
        if web < min_land - tol || holds || held {
            return Ok(Some(SlotSkip::OverHole { web: if holds || held { 0.0 } else { web } }));
        }
    }
    Ok(None)
}

/// Enclosing 2D AABB `[min_x, min_y, max_x, max_y]` computed by the kernel via
/// [`region_extent_along`], or `None` for any malformed region.
pub(crate) fn region_aabb(region: &Region2, tol: f64) -> Option<[f64; 4]> {
    let (min_x, max_x) = region_extent_along(region, Vec2::new(1.0, 0.0), tol)?;
    let (min_y, max_y) = region_extent_along(region, Vec2::new(0.0, 1.0), tol)?;
    (min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite()).then_some([min_x, min_y, max_x, max_y])
}

/// Union of two 2D AABBs.
pub(crate) fn union_aabb(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// Reflect a 2D AABB across the x-axis (`y -> -y`).
pub(crate) fn flip_y_aabb(b: [f64; 4]) -> [f64; 4] {
    [b[0], -b[3], b[2], -b[1]]
}

/// Validate `min_land` and `tol` for [`apart`] and [`pair_meets`].
pub(crate) fn check_apart_args(min_land: f64, tol: f64) -> Result<()> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(invalid("the tolerance must be finite and positive"));
    }
    if !(min_land.is_finite() && min_land > tol) {
        return Err(invalid("the least land must be finite and more than the tolerance"));
    }
    Ok(())
}

/// Whether two enclosing 2D AABBs (each end within `tol`) are strictly separated by more than
/// `min_land` along either axis, guaranteeing disjointness and Euclidean distance above `min_land`.
pub(crate) fn aabbs_apart(a: [f64; 4], b: [f64; 4], min_land: f64, tol: f64) -> bool {
    let threshold = min_land + 3.0 * tol;
    let dx = (a[0] - b[2]).max(b[0] - a[2]);
    let dy = (a[1] - b[3]).max(b[1] - a[3]);
    dx >= threshold || dy >= threshold
}

/// Whether two cut outlines `a` and `b` are not apart (without cloning either region).
pub(crate) fn pair_meets(a: &Region2, a_box: Option<[f64; 4]>, b: &Region2, b_box: Option<[f64; 4]>, min_land: f64, tol: f64) -> Result<bool> {
    check_apart_args(min_land, tol)?;
    if let (Some(ab), Some(bb)) = (a_box, b_box)
        && aabbs_apart(ab, bb, min_land, tol)
    {
        return Ok(false);
    }
    let undecided = || invalid("the cut outlines' places cannot be decided");
    let (a, b) = (&a.outer, &b.outer);
    let outside = loop_placement(a, b, tol).ok_or_else(undecided)? == LoopPlacement::Outside
        && loop_placement(b, a, tol).ok_or_else(undecided)? == LoopPlacement::Outside;
    Ok(!outside || loop_nearest(a, b, tol).ok_or_else(undecided)? < min_land - tol)
}

/// The first pair `(i, j)`, `i < j`, of `outlines` (one plate's cut outlines, all in one frame)
/// that are not apart: their outer loops cross, touch, hold one another, or come nearer than
/// `min_land` (design 5.7, v2 5.7 [M16]); `None` when every pair is apart, what makes one
/// plate's tools legal for `join_apart`.
///
/// # Errors
/// invalid input for a `tol` not finite and positive, a `min_land` not finite or
/// not more than `tol`, or a placement the loops do not decide.
pub fn apart(outlines: &[Region2], min_land: f64, tol: f64) -> Result<Option<(usize, usize)>> {
    check_apart_args(min_land, tol)?;
    let boxes: Vec<Option<[f64; 4]>> = outlines.iter().map(|r| region_aabb(r, tol)).collect();
    for (j, b) in outlines.iter().enumerate() {
        let b_box = boxes.get(j).copied().flatten();
        for (i, a) in outlines.iter().enumerate().take(j) {
            let a_box = boxes.get(i).copied().flatten();
            if pair_meets(a, a_box, b, b_box, min_land, tol)? {
                return Ok(Some((i, j)));
            }
        }
    }
    Ok(None)
}

/// The counter-clockwise rectangle with corners `lo` and `hi` (`lo < hi` both ways).
fn rectangle(lo: (f64, f64), hi: (f64, f64)) -> Region2 {
    let p = [Vec2::new(lo.0, lo.1), Vec2::new(hi.0, lo.1), Vec2::new(hi.0, hi.1), Vec2::new(lo.0, hi.1)];
    Region2 { outer: Loop2 { segs: p.iter().zip(p.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect() }, holes: Vec::new() }
}

/// The whole part of a non-negative finite `x`, saturating (a count no plate reaches).
fn whole(x: f64) -> usize {
    if x.is_finite() && x > 0.0 {
        // Saturating cast: x is finite and positive.
        x.floor().min(usize::MAX as f64) as usize
    } else {
        0
    }
}

fn non_negative(x: f64) -> bool {
    x.is_finite() && x >= 0.0
}

fn invalid(reason: &'static str) -> Refused {
    Refused::invalid(OP, reason)
}

/// The least distance between the closed loops `a` and `b`, within `tol`: `None` where it is
/// not decided.
fn loop_nearest(a: &Loop2, b: &Loop2, tol: f64) -> Option<f64> {
    loop_distance(a, b, tol)
}

#[cfg(test)]
mod tests;
