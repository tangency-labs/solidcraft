//! Involute gears in the transverse plane: external teeth, internal (ring) teeth and racks, and
//! the mesh of two gears.
//!
//! The teeth are `solidcraft_feature_shaft_spline::involute`'s. An external tooth is what [`External`] cuts: the
//! involute flank, the true trochoid root fillet the rounded tip of the rack cutter leaves, and the
//! undercut where the rack reaches too deep, every chord of a flank or fillet proved within the
//! tolerance asked ([`PROFILE_TOLERANCE`]). [`Involute`] is the gear's own description of the
//! tooth (normal module and pressure angle, helix, profile shift, basic rack, backlash): it says
//! the tooth in the tooth module's terms ([`Involute::external`]) and keeps what only a gear has,
//! its mesh with another gear. The spaces of a ring gear are [`solidcraft_feature_shaft_spline::involute::Internal`]'s.
//!
//! A tooth is handed on as a [`ToothFlank`]: one side as (radius, half angle) pairs, which the
//! sketches draw as fit point splines ([`teeth_outline`]).
//!
//! Not upstream: SolidCraft's gear library.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing range tests, kept as written

use crate::det;
use std::f64::consts::{PI, TAU};

use crate::geom::{Outline, Seg, V2, inv, inv_inv};
use solidcraft_feature_shaft_spline::involute::{External, Internal as Spaces, Tips, Tooth};
use solidcraft_feature_shaft_spline::{Piece, Point, Role, in_range, zero_up_to};
use solidcraft_feature_shaft_spline::{TeethFailure, Why};

/// The basic rack: tooth proportions in multiples of the normal module.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BasicRack {
    /// Addendum coefficient ha* (1.0 full depth, 0.8 stub).
    pub addendum: f64,
    /// Dedendum coefficient hf* = ha* + c* (1.25 for ISO 53 profile A/B).
    pub dedendum: f64,
    /// Root (cutter tip) radius coefficient ρf* (0.38 for ISO 53 A).
    pub root_radius: f64,
}

impl Default for BasicRack {
    fn default() -> Self {
        Self { addendum: 1.0, dedendum: 1.25, root_radius: 0.38 }
    }
}

/// The largest addendum or dedendum coefficient a basic rack may have, as the tooth module
/// accepts it.
pub const MOST_RACK_HEIGHT: f64 = 5.0;

/// The largest root radius coefficient a basic rack may have. A radius larger than the rack's
/// tooth has room for is cut as the full round ([`Involute::external`]).
pub const MOST_RACK_ROOT_RADIUS: f64 = 10.0;

impl BasicRack {
    /// The basic rack of addendum coefficient `addendum`, dedendum coefficient `dedendum` and
    /// root radius coefficient `root_radius` (all in normal modules), every number checked: the
    /// addendum and the dedendum above 0 and at most [`MOST_RACK_HEIGHT`], the root radius from 0
    /// to [`MOST_RACK_ROOT_RADIUS`].
    pub fn new(addendum: f64, dedendum: f64, root_radius: f64) -> crate::Result<BasicRack> {
        let refuse = |f| crate::Error::teeth("gear::involute::BasicRack::new", f);
        let addendum = in_range("addendum", addendum, 0.0, MOST_RACK_HEIGHT).map_err(refuse)?;
        let dedendum = in_range("dedendum", dedendum, 0.0, MOST_RACK_HEIGHT).map_err(refuse)?;
        let root_radius = zero_up_to("root radius", root_radius, MOST_RACK_ROOT_RADIUS).map_err(refuse)?;
        Ok(BasicRack { addendum, dedendum, root_radius })
    }

    /// ISO 53 profiles, AGMA full depth and stub: (name, rack). Name lookup kept for the app PR;
    /// presets move to the app (its `gear_presets.rs` cites where each number comes from).
    #[doc(hidden)]
    pub const STANDARDS: &'static [(&'static str, BasicRack)] = &[
        ("iso53_a", BasicRack { addendum: 1.0, dedendum: 1.25, root_radius: 0.38 }),
        ("iso53_b", BasicRack { addendum: 1.0, dedendum: 1.25, root_radius: 0.3 }),
        ("iso53_c", BasicRack { addendum: 1.0, dedendum: 1.25, root_radius: 0.25 }),
        ("iso53_d", BasicRack { addendum: 1.0, dedendum: 1.4, root_radius: 0.39 }),
        ("agma_full_depth", BasicRack { addendum: 1.0, dedendum: 1.25, root_radius: 0.3 }),
        ("stub", BasicRack { addendum: 0.8, dedendum: 1.0, root_radius: 0.3 }),
        // For FDM printing: a little more root clearance so tips never bottom in a rough root,
        // and the largest root fillet the cutter allows (stronger, prints cleaner).
        ("print_fdm", BasicRack { addendum: 1.0, dedendum: 1.3, root_radius: 0.38 }),
    ];

    /// The rack of [`Self::STANDARDS`] called `name`. Name lookup kept for the app PR; presets
    /// move to the app.
    #[doc(hidden)]
    pub fn standard(name: &str) -> Option<BasicRack> {
        Self::STANDARDS.iter().find(|(n, _)| *n == name).map(|(_, r)| *r)
    }
}

/// An involute gear's tooth data in the transverse plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Involute {
    /// Tooth count (positive).
    pub teeth: u32,
    /// Normal module mn (mm).
    pub module: f64,
    /// Normal pressure angle αn (radians).
    pub pressure_angle: f64,
    /// Helix angle β at the pitch circle (radians, 0 for spur; the sign is the hand).
    pub helix: f64,
    /// Profile shift coefficient x (shift = x·mn, positive away from the centre).
    pub shift: f64,
    /// The basic rack the teeth are cut by.
    pub rack: BasicRack,
    /// Circular backlash at the pitch circle (mm): the tooth is thinner by this much.
    pub backlash: f64,
    /// Tip shortening (mm off the tip radius), for example to keep tip clearance after shifting.
    pub tip_shortening: f64,
    /// A non-integer tooth count used for the geometry instead of `teeth` (a bevel gear's
    /// virtual spur gear); 0 for none.
    pub virtual_teeth: f64,
}

impl Default for Involute {
    fn default() -> Self {
        Self {
            teeth: 20,
            module: 2.0,
            pressure_angle: 20f64.to_radians(),
            helix: 0.0,
            shift: 0.0,
            rack: BasicRack::default(),
            backlash: 0.0,
            tip_shortening: 0.0,
            virtual_teeth: 0.0,
        }
    }
}

/// How much of the round the rack cutter's tip has room for is used at most: a little less than a
/// full round root, so that the two root fillets of a space stay apart.
const FULL_ROUND: f64 = 0.999;

/// The least land (tooth thickness on the tip circle) a generated tooth keeps, in modules: a tooth
/// that would be thinner has its tip lowered to where it is this thick.
const LEAST_LAND: f64 = 0.02;

impl Involute {
    /// The tooth count the geometry uses: `virtual_teeth` when there is one, else `teeth`.
    pub fn z(&self) -> f64 {
        if self.virtual_teeth > 0.0 { self.virtual_teeth } else { f64::from(self.teeth) }
    }
    /// Transverse module mt = mn / cos β.
    pub fn mt(&self) -> f64 {
        self.module / det::cos(self.helix)
    }
    /// Transverse pressure angle αt.
    pub fn alpha_t(&self) -> f64 {
        det::atan(det::tan(self.pressure_angle) / det::cos(self.helix))
    }
    /// Pitch (reference) radius.
    pub fn r(&self) -> f64 {
        self.mt() * self.z() / 2.0
    }
    /// Base radius.
    pub fn rb(&self) -> f64 {
        self.r() * det::cos(self.alpha_t())
    }
    /// External tip radius.
    pub fn ra(&self) -> f64 {
        self.r() + (self.rack.addendum + self.shift) * self.module - self.tip_shortening
    }
    /// External root radius.
    pub fn rf(&self) -> f64 {
        self.r() - (self.rack.dedendum - self.shift) * self.module
    }
    /// Transverse tooth thickness on the pitch circle (arc length).
    pub fn thickness(&self) -> f64 {
        PI * self.mt() / 2.0 + 2.0 * self.shift * self.module * det::tan(self.alpha_t()) - self.backlash
    }
    /// Half the tooth's angular thickness at radius `rr` (on the involute; radians).
    pub fn half_angle_at(&self, rr: f64) -> f64 {
        let r = self.r();
        let rb = self.rb();
        let at = self.alpha_t();
        let ar = det::acos((rb / rr.max(rb)).clamp(-1.0, 1.0));
        self.thickness() / (2.0 * r) + inv(at) - inv(ar)
    }
    /// The tooth's transverse thickness (arc) at radius `rr`.
    pub fn thickness_at(&self, rr: f64) -> f64 {
        2.0 * rr * self.half_angle_at(rr)
    }
    /// Smallest tooth count without undercut for this rack and shift.
    pub fn min_teeth_no_undercut(&self) -> f64 {
        2.0 * (self.rack.addendum - self.shift) * det::cos(self.helix) / det::powi(det::sin(self.alpha_t()), 2)
    }
    /// Whether the rack's straight flank, ending on the addendum line, reaches past the
    /// interference point (the textbook rule for undercut; [`ToothFlank::undercut`] is the
    /// generated tooth's own, with the cutter's tip round).
    pub fn undercut(&self) -> bool {
        let reach = (self.rack.addendum - self.shift) * self.module;
        reach > self.r() * det::powi(det::sin(self.alpha_t()), 2) + 1e-9
    }
    /// The tip radius at which the tooth becomes pointed.
    pub fn pointed_radius(&self) -> f64 {
        let v = self.thickness() / (2.0 * self.r()) + inv(self.alpha_t());
        self.rb() / det::cos(inv_inv(v))
    }
    /// The base pitch (transverse).
    pub fn base_pitch(&self) -> f64 {
        PI * self.mt() * det::cos(self.alpha_t())
    }
    /// Span (base tangent) measurement over k teeth, with the k whose anvils touch the flanks
    /// nearest mid height (the usual tables' rule; for a shifted gear that is the circle through
    /// r + x·mn, so k grows with the shift).
    pub fn span(&self) -> (u32, f64) {
        let an = self.pressure_angle;
        let at = self.alpha_t();
        let z = self.z();
        let (sb, cb) = det::sin_cos(self.helix);
        let f = self.shift / z;
        let q = cb * cb + det::powi(det::tan(an), 2);
        let reach = (q * det::powi(1.0 / cb + 2.0 * f, 2) - 1.0).max(0.0).sqrt();
        let ideal = z / PI * ((1.0 + sb * sb / q) * reach - inv(at) - 2.0 * f * det::tan(an)) + 0.5;
        let k = if ideal.is_finite() { ideal.round().min((z - 1.0).max(1.0)).max(1.0) } else { 1.0 };
        let w = self.module * det::cos(an) * (PI * (k - 0.5) + z * inv(at)) + 2.0 * self.shift * self.module * det::sin(an)
            - self.backlash * det::cos(an) * det::cos(self.helix);
        (k as u32, w)
    }
    /// Measurement over two pins (balls for helical) of diameter `dp`; returns (M, pin diameter).
    pub fn over_pins(&self, dp: Option<f64>) -> (f64, f64) {
        let dp = dp.unwrap_or(1.728 * self.module);
        let at = self.alpha_t();
        let z = self.z();
        // Involute angle where the pin centre lies (ISO 21771, transverse).
        let v = self.thickness() / (2.0 * self.r()) + inv(at) + dp / (self.module * z * det::cos(self.pressure_angle)) - PI / z;
        let am = inv_inv(v);
        let rm = self.rb() / det::cos(am);
        let m = if self.teeth.is_multiple_of(2) { 2.0 * rm + dp } else { 2.0 * rm * det::cos(PI / (2.0 * z)) + dp };
        (m, dp)
    }

    /// The external tooth in `solidcraft_feature_shaft_spline::involute`'s terms: in the transverse plane (the
    /// transverse module and pressure angle, the heights and the shift in transverse modules),
    /// the backlash taken off the tooth's thickness, the tip shortening off its addendum. The
    /// rack cutter's tip round is the basic rack's, made no larger than the cutter's tip has room
    /// for ([`FULL_ROUND`] of a full round root).
    pub fn external(&self) -> External {
        let (mn, mt) = (self.module, self.mt());
        let plain = External {
            module: mt,
            teeth: self.teeth,
            pressure_angle: self.alpha_t().to_degrees(),
            addendum: (self.rack.addendum * mn - self.tip_shortening) / mt,
            dedendum: self.rack.dedendum * mn / mt,
            shift: self.shift * mn / mt,
            tool_tip_radius: self.rack.root_radius * mn / mt,
            thinning: self.backlash,
        };
        let room = plain.largest_tool_tip_radius_typed().map_or(plain.tool_tip_radius, |r| FULL_ROUND * r);
        // The tip round's centre must stay under the line of rolling (the tooth module refuses it
        // above): a large profile shift leaves the rack's tip only `dedendum - shift` under it,
        // so the round is made smaller there. Where no depth is left at all the tooth module
        // refuses the tooth as before.
        let depth = plain.dedendum - plain.shift;
        let under_line = if depth > 0.0 { FULL_ROUND * depth } else { plain.tool_tip_radius };
        External { tool_tip_radius: plain.tool_tip_radius.min(room).min(under_line), ..plain }
    }

    /// The external tooth as it is cut: [`Self::external`] of this gear with its tip lowered where
    /// it would come to a point, as [`external_flank`] lowers it.
    pub fn cut_external(&self) -> External {
        self.unpointed().0.external()
    }

    /// This gear with its tip lowered to where the involute tooth is [`LEAST_LAND`] thick, when it
    /// would be thinner on its tip circle; and whether it was lowered. A tooth that is too thin
    /// even on its base circle is left as it is, for the tooth module to refuse.
    fn unpointed(&self) -> (Involute, bool) {
        let land = LEAST_LAND * self.module;
        let (ra, low) = (self.ra(), self.rb().max(self.rf()));
        let thick = |rr: f64| self.thickness_at(rr) > land;
        if !(ra > low) || thick(ra) || !thick(low) {
            return (*self, false);
        }
        let top = boundary(low, ra, &thick);
        (Involute { tip_shortening: self.tip_shortening + (ra - top), ..*self }, true)
    }
}

/// The generated tooth of `g` on its geometry's tooth count ([`Involute::z`]), its tip lowered
/// where it would come to a point ([`Involute::unpointed`]): the gear as cut, the tooth, and
/// whether the tip was lowered.
fn generated(g: &Involute) -> (Involute, Result<Tooth, TeethFailure>, bool) {
    let (g, pointed) = g.unpointed();
    let tooth = g.external().tooth_typed(g.z());
    (g, tooth, pointed)
}

/// The most a working flank's fit points may stray from the exact curve, in modules (0.6 µm per
/// mm of module): every chord between neighbouring points of a flank or a root fillet is proved
/// within it.
pub const PROFILE_TOLERANCE: f64 = 6e-4;
/// The most a root fillet's fit points may stray from the generated trochoid, in modules, where
/// a fillet is drawn apart from its flank (a worm wheel's, a bevel's sections).
pub const FILLET_TOLERANCE: f64 = 2e-3;

/// A generated tooth: one side (from the root up) as the tooth's half angle against radius, split
/// where the fillet meets the involute. The other side is its mirror image.
#[derive(Clone, Debug, PartialEq)]
pub struct ToothFlank {
    /// Root radius.
    pub rf: f64,
    /// Tip radius actually used (lowered when the tooth would be pointed).
    pub ra: f64,
    /// Half angle of the tooth at the root.
    pub root_half: f64,
    /// Half angle of the tooth at the tip (where the land starts).
    pub tip_half: f64,
    /// (radius, half angle) from the root to where the fillet ends.
    pub fillet: Vec<(f64, f64)>,
    /// (radius, half angle) from there to the tip.
    pub flank: Vec<(f64, f64)>,
    /// The flank is cut away near its base (undercut).
    pub undercut: bool,
    /// The tooth came to a point before its tip radius.
    pub pointed: bool,
    /// Why no tooth could be made, when the tooth module refused it.
    pub refusal: Option<&'static str>,
}

impl ToothFlank {
    /// What makes these teeth unbuildable, if anything.
    pub fn defect(&self) -> Option<&'static str> {
        if let Some(why) = self.refusal {
            return Some(why);
        }
        let finite = [self.rf, self.ra, self.root_half, self.tip_half].iter().all(|v| v.is_finite())
            && self.fillet.iter().chain(&self.flank).all(|(r, h)| r.is_finite() && h.is_finite());
        if !finite {
            return Some("the tooth geometry doesn't work out (check the inputs)");
        }
        if self.rf <= 0.0 {
            return Some("the root circle reaches the centre");
        }
        if self.ra <= self.rf || self.fillet.len() + self.flank.len() < 2 || self.root_half * self.rf <= 0.0 {
            return Some("no tooth is left between the root and tip circles");
        }
        if self.pointed && self.flank.len() < 2 {
            return Some("the undercut cuts through the teeth");
        }
        None
    }

    /// A tooth the tooth module refused: the circles of `g`, no sides, and why.
    fn refused(g: &Involute, e: TeethFailure, pointed: bool) -> ToothFlank {
        ToothFlank {
            rf: g.rf(),
            ra: g.ra(),
            root_half: 0.0,
            tip_half: 0.0,
            fillet: Vec::new(),
            flank: Vec::new(),
            undercut: g.undercut(),
            pointed,
            refusal: Some(refusal_words(e, pointed)),
        }
    }
}

/// What to say of a tooth the tooth module refused (`pointed`: its tip was lowered first).
fn refusal_words(e: TeethFailure, pointed: bool) -> &'static str {
    match e {
        TeethFailure::Invalid(Why::RootInsideAxis) => "the root circle reaches the centre",
        TeethFailure::Invalid(Why::CutThrough | Why::FilletsCross) => "the undercut cuts through the teeth",
        TeethFailure::Invalid(Why::NoFlankLeft | Why::PointedBelowTip | Why::ToothThickness) => {
            if pointed {
                "the undercut cuts through the teeth"
            } else {
                "no tooth is left between the root and tip circles"
            }
        }
        TeethFailure::Invalid(Why::RootAboveTipRound) => {
            "the cutter's tip round reaches past the root (too much profile shift for the rack's dedendum and root radius)"
        }
        TeethFailure::OutOfRange { what: "teeth", .. } => "the tooth count is out of range (3 to 2000)",
        _ => "the tooth geometry doesn't work out (check the inputs)",
    }
}

/// Points of the upper side of a tooth centred on the x axis as (radius, half angle) pairs.
fn polar_side(points: &[Point]) -> Vec<(f64, f64)> {
    points.iter().map(|&[x, y]| (det::hypot(x, y), det::atan2(y, x))).collect()
}

/// Bisection for the boundary of `inside` between `lo` (inside) and `hi` (not): the last
/// inside value found.
fn boundary(mut lo: f64, mut hi: f64, inside: &dyn Fn(f64) -> bool) -> f64 {
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if inside(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

/// Fit points (radius, half angle) along `half` from `r0` to `r1` by `grade`, or none when the
/// side is too short to be a curve of its own (under `min_gap` end to end).
pub(crate) fn side_points(half: &dyn Fn(f64) -> f64, grade: &dyn Fn(f64) -> f64, tol: f64, min_gap: f64) -> Vec<(f64, f64)> {
    let (a, b) = (grade(0.0), grade(1.0));
    let length = V2::polar(a, half(a)).dist(V2::polar(b, half(b)));
    if !(length > 2.0 * min_gap) {
        return Vec::new();
    }
    let pts = crate::geom::fit_profile(half, grade, tol, 3, 24);
    // Drop points that crowd the previous one (the last point stays, in place of the one before).
    let mut out: Vec<(f64, f64)> = Vec::new();
    let count = pts.len();
    for (i, p) in pts.iter().enumerate() {
        let q = V2::polar(p.0, p.1);
        let last = i + 1 == count;
        if let Some(prev) = out.last()
            && q.dist(V2::polar(prev.0, prev.1)) < min_gap
        {
            if last
                && out.len() > 1
                && let Some(slot) = out.last_mut()
            {
                *slot = *p;
            }
            continue;
        }
        out.push(*p);
    }
    if out.len() < 2 {
        return Vec::new();
    }
    out
}

/// The generated external tooth's half angle against radius, root fillet and flank alike, from
/// the root circle to the tip circle (none outside them, or when no tooth can be cut): for
/// measuring the tooth (root thickness, fillet curvature). Measured on the true curves.
pub fn tooth_half_sampler(g: &Involute) -> impl Fn(f64) -> Option<f64> {
    let tooth = generated(g).1.ok();
    move |rr: f64| tooth.as_ref().and_then(|t| t.half_angle_at(rr).ok())
}

/// The flank of an external involute tooth with its trochoidal root fillet, as the rack cutter
/// generates it (`solidcraft_feature_shaft_spline::involute`): the fillet from the root circle, the flank above it,
/// every chord between neighbouring points within [`PROFILE_TOLERANCE`] of the true curve. A tooth
/// that would come to a point has its tip lowered to keep a land of [`LEAST_LAND`] modules; one
/// the tooth module refuses comes back with no sides and the reason ([`ToothFlank::defect`]).
pub fn external_flank(g: &Involute) -> ToothFlank {
    let (g, tooth, pointed) = generated(g);
    let sides = tooth.and_then(|t| Ok((t, t.upper_side(PROFILE_TOLERANCE * g.module)?)));
    match sides {
        Ok((t, (fillet, flank))) => {
            let mut fillet = polar_side(&fillet);
            let flank = polar_side(&flank);
            // One point where the fillet hands over to the flank.
            if let (Some(a), Some(b)) = (fillet.last_mut(), flank.first()) {
                *a = *b;
            }
            ToothFlank {
                rf: t.root_radius(),
                ra: t.tip_radius(),
                root_half: t.root_half_angle(),
                tip_half: t.tip_half_angle(),
                fillet,
                flank,
                undercut: t.is_undercut(),
                pointed,
                refusal: None,
            }
        }
        Err(e) => ToothFlank::refused(&g, e, pointed),
    }
}

/// Teeth placed round the centre, tooth 0 centred at `phase` (radians from +x).
pub fn external_outline(g: &Involute, phase: f64) -> (Outline, ToothFlank) {
    let f = external_flank(g);
    (teeth_outline(&f, g.teeth, phase), f)
}

/// The closed outline of `n` teeth with flank `f`, counter-clockwise; empty for a tooth the
/// tooth module refused (its root arcs alone would make a plain circle).
pub fn teeth_outline(f: &ToothFlank, n: u32, phase: f64) -> Outline {
    if f.refusal.is_some() {
        return Outline::default();
    }
    let pitch = TAU / f64::from(n);
    let mut segs = Vec::new();
    // One tooth centred on +x: up its clockwise side (negative angles), across the tip, down the
    // other side, then the root arc to the next tooth.
    let side = |pts: &[(f64, f64)], sign: f64| -> Vec<V2> { pts.iter().map(|(rr, h)| V2::polar(*rr, sign * h)).collect() };
    let lower_fillet = side(&f.fillet, -1.0);
    let lower_flank = side(&f.flank, -1.0);
    let upper_flank: Vec<V2> = side(&f.flank, 1.0).into_iter().rev().collect();
    let upper_fillet: Vec<V2> = side(&f.fillet, 1.0).into_iter().rev().collect();
    let root_gap = pitch - 2.0 * f.root_half;
    let near = 1e-4 * f.rf.max(1.0);
    for k in 0..n {
        let a = phase + pitch * f64::from(k);
        let rot = |p: &[V2]| -> Vec<V2> { p.iter().map(|q| q.rot(a)).collect() };
        let start = V2::polar(f.rf, a - f.root_half);
        let mut lf = rot(&lower_fillet);
        let has_fillet = lf.len() >= 2;
        if has_fillet {
            if let Some(first) = lf.first_mut() {
                *first = start;
            }
            segs.push(Seg::Spline(lf));
        }
        if lower_flank.len() >= 2 {
            let mut lo = rot(&lower_flank);
            // No fillet: the flank itself starts on the root circle, so the root arc on either
            // side is a true arc (the sampled flank can end a hair off it).
            if let Some(first) = lo.first_mut()
                && !has_fillet
                && first.dist(start) < near
            {
                *first = start;
            }
            segs.push(Seg::Spline(lo));
        }
        let (ta, tb) = (V2::polar(f.ra, a - f.tip_half), V2::polar(f.ra, a + f.tip_half));
        // Rounded tip corners ([`shape_tips`]): the flank stops short of the tip circle and an
        // arc, tangent to the tip circle where the land starts, joins the two.
        let round = lower_flank.last().and_then(|q| tip_round_centre(q.rot(a), ta));
        if let (Some(c), Some(q)) = (round, lower_flank.last()) {
            segs.push(Seg::Arc { c, a: q.rot(a), b: ta, ccw: true });
        }
        if f.tip_half > 1e-9 {
            segs.push(Seg::Arc { c: V2::ZERO, a: ta, b: tb, ccw: true });
        }
        if let (Some(_), Some(q)) = (round, upper_flank.first())
            && let Some(c) = tip_round_centre(q.rot(a), tb)
        {
            segs.push(Seg::Arc { c, a: tb, b: q.rot(a), ccw: true });
        }
        let mut uf = rot(&upper_fillet);
        let end = V2::polar(f.rf, a + f.root_half);
        let fillet_after = uf.len() >= 2;
        if upper_flank.len() >= 2 {
            let mut up = rot(&upper_flank);
            if let Some(last) = up.last_mut()
                && !fillet_after
                && last.dist(end) < near
            {
                *last = end;
            }
            segs.push(Seg::Spline(up));
        }
        if fillet_after {
            if let Some(last) = uf.last_mut() {
                *last = end;
            }
            segs.push(Seg::Spline(uf));
        }
        if root_gap > 1e-6 {
            segs.push(Seg::Arc { c: V2::ZERO, a: end, b: V2::polar(f.rf, a + pitch - f.root_half), ccw: true });
        }
    }
    join_ends(&mut segs);
    Outline { segs }
}

/// A tooth whose two sides differ (a spiral bevel's on a flat section, a throated worm wheel's
/// off its mid plane): each side from the root circle up to the tip circle as one or more
/// splines' fit points, (radius, angle from the tooth's centre line). The lower side is the
/// clockwise one. Every side of every tooth has the same pieces, so outlines made from sides
/// with the same piece and point counts correspond segment for segment (a loft's sections).
#[derive(Clone, Debug, PartialEq)]
pub struct ToothSides {
    /// Root radius.
    pub rf: f64,
    /// Tip radius.
    pub ra: f64,
    /// The clockwise side's pieces, each from the root up.
    pub lower: Vec<Vec<(f64, f64)>>,
    /// The counter-clockwise side's pieces, each from the root up.
    pub upper: Vec<Vec<(f64, f64)>>,
}

/// The closed outline of `n` teeth with sides `t`, counter-clockwise, tooth 0's centre line at
/// `phase`.
pub fn sided_outline(t: &ToothSides, n: u32, phase: f64) -> Outline {
    let pitch = TAU / f64::from(n);
    let mut segs = Vec::new();
    let end_of = |side: &[Vec<(f64, f64)>], tip: bool| -> (f64, f64) {
        let piece = if tip { side.last() } else { side.first() };
        piece.and_then(|p| if tip { p.last() } else { p.first() }).copied().unwrap_or((if tip { t.ra } else { t.rf }, 0.0))
    };
    for k in 0..n {
        let a = phase + pitch * f64::from(k);
        let at = |q: &(f64, f64)| V2::polar(q.0, a + q.1);
        // An empty fit piece adds nothing (and has no ends to join).
        for piece in t.lower.iter().filter(|p| !p.is_empty()) {
            segs.push(Seg::Spline(piece.iter().map(at).collect()));
        }
        let (lo, hi) = (end_of(&t.lower, true), end_of(&t.upper, true));
        if (hi.1 - lo.1) * t.ra > 1e-9 {
            segs.push(Seg::Arc { c: V2::ZERO, a: V2::polar(t.ra, a + lo.1), b: V2::polar(t.ra, a + hi.1), ccw: true });
        }
        for piece in t.upper.iter().rev().filter(|p| !p.is_empty()) {
            segs.push(Seg::Spline(piece.iter().rev().map(at).collect()));
        }
        let (from, to) = (end_of(&t.upper, false), end_of(&t.lower, false));
        if (pitch + to.1 - from.1) * t.rf > 1e-9 {
            segs.push(Seg::Arc { c: V2::ZERO, a: V2::polar(t.rf, a + from.1), b: V2::polar(t.rf, a + pitch + to.1), ccw: true });
        }
    }
    join_ends(&mut segs);
    Outline { segs }
}

/// The centre of the arc that rounds a tip corner: through the flank's end `p`, tangent to the
/// tip circle at `t`. None when the flank runs up to the tip circle (no rounding).
fn tip_round_centre(p: V2, t: V2) -> Option<V2> {
    let ra = t.len();
    if !(p.len() < ra * (1.0 - 1e-7)) {
        return None;
    }
    let out = t.norm();
    let d = t - p;
    let along = d.dot(out);
    if !(along > 0.0) {
        return None;
    }
    let rho = d.dot(d) / (2.0 * along);
    (rho.is_finite() && rho > 0.0 && rho < ra).then(|| t - out * rho)
}

impl ToothFlank {
    /// The same tooth with each side turned `d` radians towards its middle (thinner by 2·d of
    /// angle at every radius): piece for piece the same outline, for lofting between the two.
    #[must_use]
    pub fn thinned(&self, d: f64) -> ToothFlank {
        let side = |pts: &[(f64, f64)]| -> Vec<(f64, f64)> { pts.iter().map(|(r, h)| (*r, h - d)).collect() };
        ToothFlank {
            root_half: self.root_half - d,
            tip_half: self.tip_half - d,
            fillet: side(&self.fillet),
            flank: side(&self.flank),
            ..self.clone()
        }
    }
}

/// Tip relief and tip rounding on a generated external tooth (`f` from [`external_flank`] of
/// `g`), as the tooth module finishes the tips (`solidcraft_feature_shaft_spline::involute`).
///
/// - Tip relief: over the top `relief_height` (mm of radius) the flank falls away from the
///   involute, linearly with radius, to `relief` (mm, normal to the flank) at the tip, so a tooth
///   deflected under load (or printed a little fat) comes into mesh gently. No deeper than leaves
///   the tip a land of half [`LEAST_LAND`].
/// - Tip rounding: each tip corner becomes an arc of radius `round` (mm), tangent to the flank
///   and to the tip circle. The flank then ends below the tip circle and `tip_half` is where the
///   land starts; [`teeth_outline`] draws the arcs. The round is no larger than 0.45 of the
///   flank's height, touches the flank above its lowest twentieth, and leaves the same land.
///
/// Returns the rounding radius used: less than asked when the tooth is too thin or too short for
/// it (the largest that fits; 0 when there is none, or under a hundredth of a module).
pub fn shape_tips(f: &mut ToothFlank, g: &Involute, relief: f64, relief_height: f64, round: f64) -> f64 {
    let Some(&(r0, _)) = f.flank.first() else {
        return 0.0;
    };
    if f.pointed || f.flank.len() < 2 || !(relief > 0.0 || round > 0.0) {
        return 0.0;
    }
    let (g, tooth, _) = generated(g);
    let Ok(tooth) = tooth else {
        return 0.0;
    };
    let m = g.module;
    let ra = tooth.tip_radius();
    if !(ra > r0) {
        return 0.0;
    }
    // Half the least land, as an angle each side of the tooth's middle.
    let land = LEAST_LAND / 2.0 * m / ra;
    // A relief turns the flank back by relief / rb at the tip.
    let most_relief = ((tooth.tip_half_angle() - land) * g.rb()).max(0.0);
    let mut tips = Tips { relief: relief.max(0.0).min(most_relief), relief_height: relief_height.max(0.0), round: 0.0 };
    let asked = round.min(0.45 * (ra - r0));
    let largest = if asked >= 0.01 * m { tooth.largest_tip_round(&tips, asked, r0 + 0.05 * (ra - r0), land).unwrap_or(0.0) } else { 0.0 };
    let used = if largest >= 0.01 * m { largest } else { 0.0 };
    tips.round = used;
    if used == 0.0 && !(tips.relief > 0.0) {
        return 0.0;
    }
    let Ok(side) = tooth.shaped_side(&tips, PROFILE_TOLERANCE * m) else {
        return 0.0;
    };
    let flank = polar_side(&side.flank);
    if flank.len() < 2 {
        return 0.0;
    }
    if let (Some(a), Some(b)) = (f.fillet.last_mut(), flank.first()) {
        *a = *b;
    }
    f.flank = flank;
    f.tip_half = side.tip_half_angle;
    if side.round_centre.is_some() { used } else { 0.0 }
}

/// Snap each segment's start onto the previous one's end (sampling leaves tiny gaps).
pub(crate) fn join_ends(segs: &mut [Seg]) {
    let ends: Vec<V2> = segs.iter().map(Seg::end).collect();
    let Some(&last) = ends.last() else {
        return;
    };
    let before = std::iter::once(last).chain(ends.iter().copied());
    for (seg, prev_end) in segs.iter_mut().zip(before) {
        match seg {
            Seg::Line(a, _) | Seg::Arc { a, .. } => *a = prev_end,
            Seg::Spline(p) => {
                if let Some(first) = p.first_mut() {
                    *first = prev_end;
                }
            }
            Seg::Circle(..) => {}
        }
    }
}

/// An internal (ring) gear's teeth: the tooth spaces are involute "teeth" pointing outwards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Internal {
    /// The tooth data the ring's spaces share with its pinion (shift, backlash and tip
    /// shortening as the ring's own).
    pub gear: Involute,
}

impl Internal {
    /// Internal tip radius (the teeth's inner ends): the basic rack's addendum, but no deeper
    /// than a rack-cut pinion has involute for. A ring's tip reaches further down a pinion's
    /// flank than the rack that cut the pinion did, so a full addendum would dig into the
    /// pinion's root fillets; the limit here is for a pinion without undercut and with the
    /// ring's own shift (for 20° it comes to about 1 − 7.5 / z modules of addendum).
    pub fn r_tip(&self) -> f64 {
        let g = &self.gear;
        let at = g.alpha_t();
        let reach = (g.rack.addendum - g.shift) * g.module;
        let clear = det::hypot(g.rb(), (g.r() * det::sin(at) - reach / det::sin(at)).max(0.0));
        // (A tip circle that has no radius at all stays that way, for the plan to refuse.)
        let standard = g.r() - reach;
        if standard > 0.0 { standard.max(clear) + g.tip_shortening } else { standard + g.tip_shortening }
    }
    /// The smallest inner tip radius that stays on the involute of this pinion: `form_radius`
    /// where the pinion's involute starts (its flank's first radius), at `mesh`'s centre distance.
    pub fn r_tip_clear(&self, pinion: &Involute, form_radius: f64, mesh: &Mesh) -> f64 {
        let rb1 = pinion.rb();
        let along = (form_radius * form_radius - rb1 * rb1).max(0.0).sqrt();
        det::hypot(self.gear.rb(), mesh.center_distance * det::sin(mesh.working_pressure_angle) + along)
    }
    /// Internal root radius (outer).
    pub fn r_root(&self) -> f64 {
        let g = &self.gear;
        g.r() + (g.rack.dedendum + g.shift) * g.module
    }
    /// Space width on the pitch circle (arc). A positive shift moves the teeth outwards, so the
    /// pitch circle meets them nearer their (inner) tips, where they are thinner: the space
    /// widens (ISO 21771; it is what makes `mesh_internal`'s working pressure angle hold).
    pub fn space(&self) -> f64 {
        let g = &self.gear;
        PI * g.mt() / 2.0 + 2.0 * g.shift * g.module * det::tan(g.alpha_t()) + g.backlash
    }
    /// The space's half angle at radius `rr` (the involute, radial below the base circle).
    pub fn space_half_at(&self, rr: f64) -> f64 {
        let g = &self.gear;
        let rb = g.rb();
        let ar = det::acos(rb / rr.max(rb));
        self.space() / (2.0 * g.r()) + inv(g.alpha_t()) - inv(ar)
    }
    /// The tooth spaces as the teeth of a virtual external gear (its root on the ring's tip
    /// circle, its tip on the ring's root circle). Teeth that would come to a point at their
    /// inner tips have the tips raised to keep a land (`rf` is then above `r_tip`); spaces that
    /// would close before the root circle have the root lowered (`pointed`).
    ///
    /// The involute sides are those of the tooth module's spaces
    /// ([`solidcraft_feature_shaft_spline::involute::Internal`], sharp root corners), every chord within
    /// [`PROFILE_TOLERANCE`]; below the base circle a space's sides run straight in, radially.
    pub fn space_flank(&self) -> ToothFlank {
        let g = &self.gear;
        let m = g.module;
        let (mut r0, mut r1) = (self.r_tip(), self.r_root());
        // Half of the least land, the least half-width of a tooth or a space.
        let half_land = LEAST_LAND * m / 2.0;
        let pitch_half = PI / g.z();
        let space = |rr: f64| self.space_half_at(rr);
        let tooth_ok = |rr: f64| (pitch_half - space(rr)) * rr >= half_land;
        let space_ok = |rr: f64| space(rr) * rr >= half_land;
        if r0 > 0.0 && r1 > r0 && !tooth_ok(r0) && tooth_ok(r1) {
            r0 = boundary(r1, r0, &tooth_ok);
        }
        let mut pointed = false;
        if r1 > r0 && r0 > 0.0 && !space_ok(r1) && space_ok(r0) {
            r1 = boundary(r0, r1, &space_ok);
            pointed = true;
        }
        let rb = g.rb();
        let min_gap = 5e-6 * r1.abs().max(m);
        let lo = r0.max(rb);
        // Below the base circle the space's sides run straight in, radially.
        let radial = if r0 < lo && lo - r0 > min_gap { vec![(r0, space(r0)), (lo, space(lo))] } else { Vec::new() };
        let spaces = Spaces {
            module: g.mt(),
            teeth: g.teeth,
            pressure_angle: g.alpha_t().to_degrees(),
            space_width: self.space(),
            minor_radius: lo,
            major_radius: r1,
            fillet_radius: 0.0,
        };
        let flank = match space_side(&spaces, PROFILE_TOLERANCE * m) {
            Ok(flank) => flank,
            Err(e) => {
                return ToothFlank {
                    rf: r0,
                    ra: r1,
                    root_half: 0.0,
                    tip_half: 0.0,
                    fillet: Vec::new(),
                    flank: Vec::new(),
                    undercut: false,
                    pointed,
                    refusal: Some(ring_words(&e)),
                };
            }
        };
        let root_half = radial.first().or_else(|| flank.first()).map_or(0.0, |p| p.1);
        let tip_half = flank.last().map_or(0.0, |p| p.1).max(0.0);
        ToothFlank { rf: r0, ra: r1, root_half, tip_half, fillet: radial, flank, undercut: false, pointed, refusal: None }
    }
    /// The toothed boundary, counter-clockwise; tooth 0 (material) centred at `phase`.
    pub fn outline(&self, phase: f64, root_fillet: f64) -> Outline {
        let _ = root_fillet;
        teeth_outline(&self.space_flank(), self.gear.teeth, phase + PI / self.gear.z())
    }
}

/// One side of a ring's tooth space from its tip circle out to its root circle, as (radius,
/// space half angle) pairs: the tooth module's lower flank, mirrored onto the upper side.
fn space_side(spaces: &Spaces, tolerance: f64) -> crate::Result<Vec<(f64, f64)>> {
    let outline = spaces.outline(tolerance)?;
    let lower = outline.tooth().iter().find_map(|p| match p {
        Piece::Curve { points, role: Role::Flank } => Some(points),
        _ => None,
    });
    Ok(lower.map_or_else(Vec::new, |points| points.iter().map(|&[x, y]| (det::hypot(x, y), det::atan2(-y, x))).collect()))
}

/// What to say of ring spaces the tooth module refused.
fn ring_words(e: &crate::Error) -> &'static str {
    match e.teeth_failure() {
        Some(TeethFailure::Invalid(Why::SpacesMeetAtTips)) => "the ring's teeth come to a point at their tips",
        Some(TeethFailure::Invalid(Why::RootRoundsOverlap | Why::SpacesAsWideAsPitch)) => "the ring's tooth spaces close before the root circle",
        Some(TeethFailure::Invalid(Why::RootsInsideRound)) => "no tooth is left between the root and tip circles",
        _ => "the tooth geometry doesn't work out (check the inputs)",
    }
}

/// A straight-toothed rack's outline in the plane: teeth along +x, pitch line at y = 0, teeth
/// pointing +y, from x = 0 for `count` teeth, body down to y = −`depth_below`.
pub fn rack_outline(g: &Involute, count: u32, depth_below: f64) -> Outline {
    let p = PI * g.mt();
    let at = g.alpha_t();
    let ha = (g.rack.addendum + g.shift) * g.module - g.tip_shortening;
    let hf = (g.rack.dedendum - g.shift) * g.module;
    // Tooth thickness on the line y = 0. A shift moves the whole profile up by x·mn (tips and
    // roots with it), so the datum line, where tooth and space are equal, is at y = x·mn and the
    // tooth is thicker on y = 0.
    let s = p / 2.0 + 2.0 * g.shift * g.module * det::tan(at) - g.backlash;
    let half_tip = s / 2.0 - ha * det::tan(at);
    let half_root = s / 2.0 + hf * det::tan(at);
    let mut pts = vec![V2::new(0.0, -depth_below)];
    let x_end = p * f64::from(count);
    pts.push(V2::new(x_end, -depth_below));
    let mut top = Vec::new();
    for k in 0..count {
        let c = p * (f64::from(k) + 0.5);
        top.push(V2::new(c - half_root.min(p / 2.0), -hf));
        top.push(V2::new(c - half_tip.max(0.0), ha));
        top.push(V2::new(c + half_tip.max(0.0), ha));
        top.push(V2::new(c + half_root.min(p / 2.0), -hf));
    }
    pts.push(V2::new(x_end, -hf));
    pts.extend(top.into_iter().rev());
    pts.push(V2::new(0.0, -hf));
    let mut clean: Vec<V2> = Vec::new();
    for q in pts {
        if clean.last().is_none_or(|l: &V2| l.dist(q) > 1e-9) {
            clean.push(q);
        }
    }
    let after = clean.iter().cycle().skip(1);
    let segs = clean.iter().zip(after).map(|(a, b)| Seg::Line(*a, *b)).collect();
    Outline { segs }
}

/// Contact ratio and geometry of two external (or external with internal) involute gears in mesh.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Mesh {
    /// Working transverse pressure angle (radians).
    pub working_pressure_angle: f64,
    /// Reference centre distance (no shift).
    pub center_distance_ref: f64,
    /// Working centre distance.
    pub center_distance: f64,
    /// Transverse contact ratio.
    pub contact_ratio: f64,
    /// Overlap (face) contact ratio.
    pub overlap_ratio: f64,
    /// Total contact ratio.
    pub total_contact_ratio: f64,
    /// Tip clearance at gear 1's root (mm).
    pub clearance_1: f64,
    /// Tip clearance at gear 2's root (mm).
    pub clearance_2: f64,
    /// Gear ratio z2 / z1.
    pub ratio: f64,
}

/// Mesh of two external gears (same module, pressure angle and opposite helix), `face` wide.
pub fn mesh_external(g1: &Involute, g2: &Involute, face: f64) -> Mesh {
    let at = g1.alpha_t();
    let (z1, z2) = (g1.z(), g2.z());
    let inv_w = 2.0 * det::tan(g1.pressure_angle) * (g1.shift + g2.shift) / (z1 + z2) + inv(at);
    let aw_t = inv_inv(inv_w);
    let a0 = g1.r() + g2.r();
    let aw = a0 * det::cos(at) / det::cos(aw_t);
    let (ra1, ra2) = (g1.ra(), g2.ra());
    let (rb1, rb2) = (g1.rb(), g2.rb());
    let ea = ((ra1 * ra1 - rb1 * rb1).max(0.0).sqrt() + (ra2 * ra2 - rb2 * rb2).max(0.0).sqrt() - aw * det::sin(aw_t)) / g1.base_pitch();
    let eb = face * det::sin(g1.helix.abs()) / (PI * g1.module);
    Mesh {
        working_pressure_angle: aw_t,
        center_distance_ref: a0,
        center_distance: aw,
        contact_ratio: ea,
        overlap_ratio: eb,
        total_contact_ratio: ea + eb,
        clearance_1: aw - ra2 - g1.rf(),
        clearance_2: aw - ra1 - g2.rf(),
        ratio: z2 / z1,
    }
}

/// Mesh of an external pinion inside an internal gear.
pub fn mesh_internal(pinion: &Involute, ring: &Internal, face: f64) -> Mesh {
    let at = pinion.alpha_t();
    let (z1, z2) = (pinion.z(), ring.gear.z());
    let inv_w = 2.0 * det::tan(pinion.pressure_angle) * (ring.gear.shift - pinion.shift) / (z2 - z1) + inv(at);
    let aw_t = inv_inv(inv_w);
    let a0 = ring.gear.r() - pinion.r();
    let aw = a0 * det::cos(at) / det::cos(aw_t);
    let (ra1, ra2) = (pinion.ra(), ring.r_tip());
    let (rb1, rb2) = (pinion.rb(), ring.gear.rb());
    let ea = ((ra1 * ra1 - rb1 * rb1).max(0.0).sqrt() - (ra2 * ra2 - rb2 * rb2).max(0.0).sqrt() + aw * det::sin(aw_t)) / pinion.base_pitch();
    let eb = face * det::sin(pinion.helix.abs()) / (PI * pinion.module);
    Mesh {
        working_pressure_angle: aw_t,
        center_distance_ref: a0,
        center_distance: aw,
        contact_ratio: ea,
        overlap_ratio: eb,
        total_contact_ratio: ea + eb,
        clearance_1: ring.r_root() - aw - ra1,
        clearance_2: ra2 - aw - pinion.rf(),
        ratio: z2 / z1,
    }
}

/// The total profile shift (x1 + x2) that brings two external gears to centre distance `aw`.
pub fn shift_sum_for_center(g1: &Involute, g2: &Involute, aw: f64) -> Option<f64> {
    let at = g1.alpha_t();
    let a0 = g1.r() + g2.r();
    let c = a0 * det::cos(at) / aw;
    if !(-1.0..=1.0).contains(&c) {
        return None;
    }
    let aw_t = det::acos(c);
    Some((inv(aw_t) - inv(at)) * (g1.z() + g2.z()) / (2.0 * det::tan(g1.pressure_angle)))
}

/// How gear 2 must be turned to mesh with gear 1: gear 1 at the origin with tooth 0 at `phase1`,
/// gear 2's centre in direction `dir` from it. External mesh. Returns gear 2's tooth-0 angle.
pub fn mesh_phase(z1: u32, phase1: f64, z2: u32, dir: f64) -> f64 {
    let (z1, z2) = (f64::from(z1), f64::from(z2));
    // A tooth of gear 1 on the line of centres (phase1 = dir) meets a space of gear 2 there.
    // Gear 1's tooth an angle d short of the line is an arc r1·d short of the pitch point; seen
    // from gear 2's centre, which faces the other way, the same arc is r1·d / r2 past it.
    dir + PI + PI / z2 + (z1 / z2) * (dir - phase1)
}

/// How an internal gear must be turned to mesh with a pinion inside it: the ring at the origin,
/// the pinion's centre in direction `dir` from it with its tooth 0 at `phase_pinion`. Returns the
/// ring's tooth-0 angle (see [`Internal::outline`]).
pub fn mesh_phase_internal(z_pinion: u32, phase_pinion: f64, z_ring: u32, dir: f64) -> f64 {
    let (zp, zr) = (f64::from(z_pinion), f64::from(z_ring));
    // Both turn the same way: the pinion's tooth an angle d past the line of centres sits in a
    // ring space d·zp / zr past it, and the ring's tooth is half a pitch on from its space.
    dir + (phase_pinion - dir) * zp / zr + PI / zr
}

/// The transverse contact ratio of an external pair counting only the involute that is really
/// there: from each gear's form radius (where its fillet or undercut ends, `flank[0]`) to its
/// actual tip. Undercut pinions lose the start of the path of contact, which [`mesh_external`]
/// does not see.
pub fn contact_ratio_external(g1: &Involute, f1: &ToothFlank, g2: &Involute, f2: &ToothFlank, mesh: &Mesh) -> f64 {
    let (rb1, rb2) = (g1.rb(), g2.rb());
    let along = |rr: f64, rb: f64| (rr * rr - rb * rb).max(0.0).sqrt();
    let form = |f: &ToothFlank| f.flank.first().map_or(f.rf, |p| p.0);
    // Along the line of action, from gear 1's base circle tangent point.
    let l = mesh.center_distance * det::sin(mesh.working_pressure_angle);
    let start = (l - along(f2.ra, rb2)).max(along(form(f1), rb1));
    let end = along(f1.ra, rb1).min(l - along(form(f2), rb2));
    (end - start) / g1.base_pitch()
}

/// Does the pinion's tip run into the ring's tip as the teeth come out of mesh (trochoid
/// interference: too few teeth between an internal gear and its pinion)? `ra1`: the pinion's tip
/// radius, at centre distance and working pressure angle of `mesh`.
pub fn internal_tip_interference(pinion: &Involute, ra1: f64, ring: &Internal, mesh: &Mesh) -> bool {
    let (a, aw) = (mesh.center_distance, mesh.working_pressure_angle);
    let ra2 = ring.r_tip();
    let (rb1, rb2) = (pinion.rb(), ring.gear.rb());
    if a <= 1e-9 || ra2 <= rb2 || ra1 <= rb1 {
        return ra2 < rb2;
    }
    let (aa1, aa2) = (det::acos(rb1 / ra1), det::acos(rb2 / ra2));
    let th1 = det::acos(((ra2 * ra2 - ra1 * ra1 - a * a) / (2.0 * a * ra1)).clamp(-1.0, 1.0)) + inv(aa1) - inv(aw);
    let th2 = det::acos(((a * a + ra2 * ra2 - ra1 * ra1) / (2.0 * a * ra2)).clamp(-1.0, 1.0));
    th1 * pinion.z() / ring.gear.z() + inv(aw) - inv(aa2) < th2
}
