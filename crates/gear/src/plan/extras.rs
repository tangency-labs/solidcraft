//! Plans for chain sprockets, timing belt pulleys, involute splines and face gears (kept apart
//! from the gear types in `plan.rs`; they share its helpers).

use crate::det;
use std::f64::consts::{PI, TAU};

use super::{Body, Frame, Op, Plan, PreviewGear, Spec, Step, Unit, hub_steps, hub_steps_tip, name, tooth_warnings, wanted, with_bore};
use crate::axes::num;
use crate::face_gear::FaceGear;
use crate::geom::{Outline, Region, V2};
use crate::involute::{BasicRack, Involute, PROFILE_TOLERANCE, ToothFlank, external_outline};
use crate::pulley::{BELTS, Belt, BeltPreset, Pulley, belt_by_id, belt_preset};
use crate::sprocket::{Sprocket, chain_by_id, chain_preset, chamfer_profile, tooth_width};
use crate::wrap::{belt_length, belt_path, chain_center, chain_links, wrap_angle};

/// A spec whose module stands in for a pitch (`hub_steps` sizes its margins by the module).
fn with_module(s: &Spec, module: f64) -> Spec {
    Spec { module, ..s.clone() }
}

/// The chain the spec names: (label, pitch, roller Ø, inner width, transverse pitch). Name
/// lookup kept for the app PR; presets move to the app.
pub(crate) fn chain_of(s: &Spec) -> (String, f64, f64, f64, f64) {
    match chain_preset(s.chain) {
        Some(c) => (c.label.to_string(), c.chain.pitch, c.chain.roller, c.chain.inner_width, c.chain.strand_pitch),
        None => (format!("custom {} mm pitch", num(s.chain_pitch)), s.chain_pitch, s.roller_diameter, s.roller_width, s.strand_pitch),
    }
}

/// The belt the spec names (the first one offered when it names none). Name lookup kept for the
/// app PR; presets move to the app.
fn named_belt(s: &Spec) -> Option<&'static BeltPreset> {
    belt_preset(s.belt).or(BELTS.first())
}

/// The numbers of the belt the spec names. Name lookup kept for the app PR; presets move to the
/// app.
pub(crate) fn belt_of(s: &Spec) -> Belt {
    named_belt(s).map_or(
        Belt { pitch: 2.0, pld: 0.254, groove: crate::pulley::Groove::Curvilinear { depth: 0.75, tip_r: 0.555, flank_r: 1.0, fillet_r: 0.15 } },
        |b| b.belt,
    )
}

/// The nearest point of an outline to its centre (an elliptical gear's root at the minor axis).
fn min_radius(o: &Outline) -> f64 {
    o.polyline(0.01).iter().map(|q| q.len()).fold(f64::INFINITY, f64::min)
}

/// Validates the fields only these types use.
pub(super) fn check(s: &Spec) -> Result<(), String> {
    use super::Kind;
    match s.kind {
        Kind::Sprocket => {
            if chain_by_id(s.chain).is_none() {
                if s.chain != crate::sprocket::CUSTOM {
                    return Err(format!("unknown chain `{}`", s.chain));
                }
                for (v, what) in [(s.chain_pitch, "chain pitch"), (s.roller_diameter, "roller diameter"), (s.roller_width, "chain inner width")] {
                    if !(v.is_finite() && v > 0.0) {
                        return Err(format!("{what} must be greater than 0"));
                    }
                }
                if s.roller_diameter >= s.chain_pitch {
                    return Err("the roller diameter must be smaller than the pitch".into());
                }
                if s.strands > 1 && s.strand_pitch <= s.roller_width {
                    return Err("the strand pitch must be larger than the chain's inner width".into());
                }
            }
            if !(1..=4).contains(&s.strands) {
                return Err("strands must be between 1 and 4".into());
            }
            if s.teeth < 6 || s.teeth > 250 || (s.teeth2 != 0 && !(6..=250).contains(&s.teeth2)) {
                return Err("sprocket teeth must be between 6 and 250".into());
            }
        }
        Kind::Pulley => {
            if belt_by_id(s.belt).is_none() {
                return Err(format!("unknown belt `{}`", s.belt));
            }
            if s.teeth < 6 || s.teeth > 400 || (s.teeth2 != 0 && !(6..=400).contains(&s.teeth2)) {
                return Err("pulley teeth must be between 6 and 400".into());
            }
        }
        Kind::Spline => {
            if s.teeth < 6 {
                return Err("a spline needs at least 6 teeth".into());
            }
            if !(s.spline_diameter.is_finite() && s.spline_diameter >= 0.0) {
                return Err("the reference diameter must not be negative".into());
            }
            if !(20.0..=45.0).contains(&s.pressure_angle) {
                return Err("a spline's pressure angle must be between 20° and 45° (30° is standard; ANSI B92.1 also has 37.5° and 45°)".into());
            }
            if s.backlash >= PI * s.module / 8.0 {
                return Err(format!("the clearance must be under an eighth of the pitch ({} mm)", num(PI * s.module / 8.0)));
            }
            let sp = spline_of(s);
            let x = sp.shift();
            if !(-0.5..=1.0).contains(&x) {
                return Err(format!(
                    "a reference diameter of {} mm puts the profile shift at {}: for {} teeth of module {} use {} to {} mm",
                    num(s.spline_diameter),
                    num(x),
                    s.teeth,
                    num(s.module),
                    num(s.module * (f64::from(s.teeth) + 1.0)),
                    num(s.module * (f64::from(s.teeth) + 2.0))
                ));
            }
            // The cutter that makes the shaft's teeth must have a tip.
            let rack = sp.rack();
            if PI / 4.0 - rack.dedendum * det::tan(sp.pressure_angle) < 0.01 {
                return Err(format!(
                    "at {}° the shaft's {} root is too deep for its cutter to have a tip: use a {}smaller pressure angle",
                    num(s.pressure_angle),
                    if s.fillet_root { "fillet" } else { "flat" },
                    if s.fillet_root { "flat root or a " } else { "" }
                ));
            }
        }
        Kind::Elliptical => {
            if !(0.0..=0.7).contains(&s.ellipse_eccentricity) {
                return Err("the ellipse's eccentricity must be between 0 and 0.7".into());
            }
            if !(8..=200).contains(&s.teeth) {
                return Err("an elliptical gear needs 8 to 200 teeth".into());
            }
        }
        Kind::FaceGear if s.teeth2 < s.teeth + 2 => {
            return Err("the face gear needs more teeth than the pinion (at least 2 more)".into());
        }
        _ => {}
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------
// Chain sprockets

pub(super) fn sprocket(s: &Spec, p: &mut Plan) {
    let (label, pitch, roller, b1, pt) = chain_of(s);
    let strands = s.strands.clamp(1, 4);
    let bf1 = tooth_width(pitch, b1, strands);
    let width = f64::from(strands - 1) * pt + bf1;
    let sm = with_module(s, pitch / PI);
    p.preview_note = format!("{label} chain, {} strand{}", strands, if strands > 1 { "s" } else { "" });
    p.fact("chain pitch", pitch, Unit::Mm);
    p.fact("roller diameter", roller, Unit::Mm);
    p.fact("tooth width (one strand)", bf1, Unit::Mm);
    if strands > 1 {
        p.fact("transverse (strand) pitch", pt, Unit::Mm);
    }
    p.fact("width over the teeth", width, Unit::Mm);
    let (z1, z2) = (s.teeth, s.teeth2);
    let build = |z: u32, who: &str, bore: &crate::hub::Bore, phase: f64, p: &mut Plan| -> (Vec<Step>, Outline, f64) {
        let sp = Sprocket { teeth: z, pitch, roller };
        let t = sp.outline(phase, sp.tip_diameter() / 2.0);
        let pre = if z2 == 0 { String::new() } else { format!("{who} ") };
        let (lo, hi) = sp.tip_diameter_range();
        p.fact(format!("{pre}pitch diameter"), sp.pitch_diameter(), Unit::Mm);
        p.fact(format!("{pre}tip diameter (middle of {}…{})", num(lo), num(hi)), 2.0 * t.ra, Unit::Mm);
        p.fact(format!("{pre}root diameter"), sp.root_diameter(), Unit::Mm);
        let how = if z.checked_rem(2) == Some(0) { "over opposite roots" } else { "odd teeth: over the nearest opposite roots" };
        p.fact(format!("{pre}caliper diameter ({how})"), sp.caliper_diameter(), Unit::Mm);
        p.fact(format!("{pre}roller seating radius"), sp.seating_radius(), Unit::Mm);
        p.fact(format!("{pre}roller seating angle"), sp.seating_angle().to_degrees(), Unit::Deg);
        p.fact(format!("{pre}tooth flank radius"), sp.flank_radius(), Unit::Mm);
        p.fact(format!("{pre}largest hub (shroud) diameter"), sp.shroud_diameter(), Unit::Mm);
        if t.pointed {
            p.warn(format!("{who}: the teeth come to a point; the tip is lowered to Ø{}", num(2.0 * t.ra)));
        }
        if z < 9 {
            p.warn(format!("{who}: under 9 teeth the chain runs roughly (chordal action); 17 or more is usual"));
        } else if z > 150 {
            p.warn(format!("{who}: over 150 teeth a worn chain rides up the teeth"));
        }
        let dg = sp.shroud_diameter().min(2.0 * t.r_min - 0.1 * pitch);
        if s.hub_diameter > dg && s.hub_length > 0.0 {
            p.warn(format!("{who}: a hub over Ø{} fouls the chain's plates", num(dg)));
        }
        // One toothed disc a strand, joined by a core that clears the chain's plates.
        let teeth = Region { outer: vec![t.outline.clone()], holes: vec![] };
        let gap = pt - bf1;
        let core = (dg / 2.0).max(0.35 * t.r_min);
        if strands > 1 && gap > 1e-6 && core > dg / 2.0 + 1e-9 {
            p.warn(format!("{who}: too few teeth to leave a core between the strands that clears the chain's plates"));
        }
        let mut steps = vec![Step::Prism { region: teeth.clone(), z0: 0.0, height: if gap > 1e-6 { bf1 } else { width }, twist: 0.0, op: Op::New }];
        if gap > 1e-6 {
            for i in 1..strands {
                let z0 = f64::from(i) * pt;
                let disc = Region { outer: vec![Outline::circle(V2::ZERO, core)], holes: vec![] };
                steps.push(Step::Prism { region: disc, z0: z0 - gap, height: gap, twist: 0.0, op: Op::Join });
                steps.push(Step::Prism { region: teeth.clone(), z0, height: bf1, twist: 0.0, op: Op::Join });
            }
        }
        if s.side_chamfer {
            steps.push(Step::Revolve { profile: chamfer_profile(pitch, t.ra, bf1, strands, pt, core), op: Op::Intersect });
        }
        // (`sm` is a copy: hand over its own bore, so gear 2 still gets gear 2's shafts and hardware.)
        let bore = if std::ptr::eq(bore, &raw const s.bore2) { &sm.bore2 } else { &sm.bore };
        hub_steps(&sm, bore, t.r_min, width, &mut steps, p, who);
        (steps, t.outline, sp.pitch_diameter() / 2.0)
    };
    let (st1, o1, r1) = build(z1, "sprocket 1", &s.bore, 0.0, p);
    if z2 == 0 {
        if wanted(s, 1) {
            p.bodies.push(Body { name: name(s, &format!("Sprocket {label} z{z1}")), frame: Frame::at(s.origin), steps: st1 });
        }
        // A strand of chain lying on the upper half, turning with the sprocket.
        let rollers: Vec<Outline> = (0..z1)
            .map(|k| TAU * f64::from(k) / f64::from(z1))
            .filter(|a| det::sin(*a) > 0.05)
            .map(|a| Outline::circle(V2::polar(r1, a), roller / 2.0))
            .collect();
        p.preview.push(PreviewGear::turning("sprocket", with_bore(Region { outer: vec![o1], holes: vec![] }, &s.bore), V2::ZERO, 1.0, r1));
        if !rollers.is_empty() {
            p.preview.push(PreviewGear::turning("chain", Region { outer: rollers, holes: vec![] }, V2::ZERO, 1.0, 0.0));
        }
        return;
    }
    // A pair joined by the chain.
    let r2 = Sprocket { teeth: z2, pitch, roller }.pitch_diameter() / 2.0;
    let a_in = if s.center_distance > 0.0 { s.center_distance } else { 40.0 * pitch };
    let (zf1, zf2) = (f64::from(z1), f64::from(z2));
    let x0 = chain_links(zf1, zf2, a_in, pitch);
    let mut links = x0.ceil();
    if links % 2.0 != 0.0 {
        links += 1.0;
    }
    let a = chain_center(zf1, zf2, links, pitch).unwrap_or(a_in);
    p.fact("speed ratio", zf2 / zf1, Unit::None);
    p.fact("chain links (even, for the centre distance asked)", links, Unit::None);
    p.fact("chain length", links * pitch, Unit::Mm);
    p.fact("centre distance (taut chain)", a, Unit::Mm);
    let wrap = wrap_angle(r1.min(r2), r1.max(r2), a).to_degrees();
    p.fact("wrap on the smaller sprocket", wrap, Unit::Deg);
    if wrap < 120.0 {
        p.warn(format!("the chain wraps only {wrap:.0}° of the smaller sprocket (120° or more is usual)"));
    }
    if a < 30.0 * pitch || a > 80.0 * pitch {
        p.warn(format!("centre distance {} pitches: 30 to 50 is usual (80 at most without a guide)", num(a / pitch)));
    }
    let (st2, o2, _) = build(z2, "sprocket 2", &s.bore2, PI, p);
    let tip2 = Sprocket { teeth: z2, pitch, roller }.tip_diameter() / 2.0;
    let tip1 = Sprocket { teeth: z1, pitch, roller }.tip_diameter() / 2.0;
    if a <= tip1 + tip2 {
        p.warn("the sprockets overlap: lengthen the chain");
    }
    if wanted(s, 1) {
        p.bodies.push(Body { name: name(s, &format!("Sprocket {label} z{z1}")), frame: Frame::at(s.origin), steps: st1 });
    }
    if wanted(s, 2) {
        p.bodies.push(Body { name: name(s, &format!("Sprocket {label} z{z2}")), frame: Frame::at(s.origin).shifted([a, 0.0, 0.0]), steps: st2 });
    }
    if let (Some(outer), Some(inner)) = (belt_path(r1, r2, a, roller / 2.0), belt_path(r1, r2, a, -roller / 2.0)) {
        p.preview.push(PreviewGear::turning("chain", Region { outer: vec![outer], holes: vec![inner] }, V2::ZERO, 0.0, 0.0));
    }
    p.preview.push(PreviewGear::turning("sprocket 1", with_bore(Region { outer: vec![o1], holes: vec![] }, &s.bore), V2::ZERO, 1.0, r1));
    p.preview.push(PreviewGear::turning(
        "sprocket 2",
        with_bore(Region { outer: vec![o2], holes: vec![] }, &s.bore2),
        V2::new(a, 0.0),
        zf1 / zf2,
        r2,
    ));
}

// ------------------------------------------------------------------------------------------
// Timing belt pulleys

/// The centre distance at which an open belt of `length` (pitch line) is taut, if any.
pub(crate) fn belt_center(r1: f64, r2: f64, length: f64) -> Option<f64> {
    let lo = (r1 - r2).abs() + 1e-6;
    if belt_length(r1, r2, lo) > length {
        return None;
    }
    let mut hi = lo.max(1.0);
    while belt_length(r1, r2, hi) < length {
        hi *= 2.0;
        if hi > 1e9 {
            return None;
        }
    }
    let mut lo = lo;
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if belt_length(r1, r2, mid) < length {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(0.5 * (lo + hi))
}

pub(super) fn pulley(s: &Spec, p: &mut Plan) {
    let belt = belt_of(s);
    let depth = belt.groove.depth();
    let tooth_len = s.face_width + (0.1 * s.face_width).max(0.5);
    let tf = if s.flanges { (0.4 * belt.pitch).max(1.0) } else { 0.0 };
    let total = tooth_len + 2.0 * tf;
    let sm = with_module(s, belt.pitch / PI);
    p.fact("belt pitch", belt.pitch, Unit::Mm);
    p.fact("pitch line differential (PLD)", belt.pld, Unit::Mm);
    p.fact("groove depth", depth, Unit::Mm);
    p.fact("belt width", s.face_width, Unit::Mm);
    p.fact("toothed length", tooth_len, Unit::Mm);
    let (id, label) = named_belt(s).map_or(("gt2_2", "GT2 2 mm"), |b| (b.id, b.label));
    p.preview_note = format!("{label} groove approximated from published belt dimensions");
    if id.starts_with("gt2") || id.starts_with("htd") {
        p.warn(format!("{label}: the groove form is proprietary; this one is approximated from published belt tooth dimensions"));
    } else {
        p.warn(format!("{label}: the groove is approximated from the belt's standard tooth dimensions, not the standard's pulley gauge; check the fit on a test piece"));
    }
    let (z1, z2) = (s.teeth, s.teeth2);
    let build = |z: u32, who: &str, bore: &crate::hub::Bore, phase: f64, p: &mut Plan| -> (Vec<Step>, Outline, f64, f64) {
        let pu = Pulley { belt, teeth: z };
        let pre = if z2 == 0 { String::new() } else { format!("{who} ") };
        let (dp, od) = (pu.pitch_diameter(), pu.outside_diameter());
        p.fact(format!("{pre}pitch diameter"), dp, Unit::Mm);
        p.fact(format!("{pre}outside diameter (pitch Ø − 2·PLD)"), od, Unit::Mm);
        if pu.land() <= 0.05 * belt.pitch {
            p.warn(format!("{who}: the grooves leave no land between them: too few teeth for this belt"));
        } else if z < 12 {
            p.warn(format!("{who}: under 12 teeth bend the belt hard (makers advise 12 to 16 at least)"));
        }
        let o = pu.outline(phase);
        let mut steps =
            vec![Step::Prism { region: Region { outer: vec![o.clone()], holes: vec![] }, z0: 0.0, height: total, twist: 0.0, op: Op::New }];
        let mut reach = od / 2.0;
        if s.flanges {
            let rf = od / 2.0 + 1.5 * (depth + belt.pld) + 0.5;
            reach = reach.max(rf);
            p.fact(format!("{pre}flange diameter"), 2.0 * rf, Unit::Mm);
            for z0 in [0.0, tf + tooth_len] {
                steps.push(Step::Prism {
                    region: Region { outer: vec![Outline::circle(V2::ZERO, rf)], holes: vec![] },
                    z0,
                    height: tf,
                    twist: 0.0,
                    op: Op::Join,
                });
            }
        }
        // (`sm` is a copy: hand over its own bore, so gear 2 still gets gear 2's shafts and hardware.)
        let bore = if std::ptr::eq(bore, &raw const s.bore2) { &sm.bore2 } else { &sm.bore };
        hub_steps(&sm, bore, od / 2.0 - depth, total, &mut steps, p, who);
        (steps, o, dp / 2.0, reach)
    };
    let (st1, o1, r1, reach1) = build(z1, "pulley 1", &s.bore, 0.0, p);
    if z2 == 0 {
        if wanted(s, 1) {
            p.bodies.push(Body { name: name(s, &format!("Pulley {label} z{z1}")), frame: Frame::at(s.origin), steps: st1 });
        }
        p.preview.push(PreviewGear::turning("pulley", with_bore(Region { outer: vec![o1], holes: vec![] }, &s.bore), V2::ZERO, 1.0, r1));
        return;
    }
    let r2 = Pulley { belt, teeth: z2 }.pitch_diameter() / 2.0;
    let a_in = if s.center_distance > 0.0 { s.center_distance } else { 1.5 * (r1 + r2) * 2.0 };
    let teeth_belt = (belt_length(r1, r2, a_in) / belt.pitch).round().max(1.0);
    let a = belt_center(r1, r2, teeth_belt * belt.pitch).unwrap_or(a_in);
    p.fact("speed ratio", f64::from(z2) / f64::from(z1), Unit::None);
    p.fact("belt teeth (nearest the centre distance asked)", teeth_belt, Unit::None);
    p.fact("belt length (pitch line)", teeth_belt * belt.pitch, Unit::Mm);
    p.fact("centre distance (taut belt)", a, Unit::Mm);
    let (rs, rl) = (r1.min(r2), r1.max(r2));
    let wrap = wrap_angle(rs, rl, a);
    let zs = f64::from(z1.min(z2));
    let in_mesh = (zs * wrap / TAU).floor();
    p.fact("teeth in mesh on the smaller pulley", in_mesh, Unit::None);
    if in_mesh < 6.0 {
        p.warn(format!("only {in_mesh} teeth in mesh on the smaller pulley (6 or more is usual)"));
    }
    let (st2, o2, _, reach2) = build(z2, "pulley 2", &s.bore2, PI, p);
    // The whole belt teeth can pull the pulleys closer than asked: they must still clear.
    if reach1 + reach2 >= a {
        p.refuse(format!(
            "the pulleys overlap: {} mm apart on a {}-tooth belt, but they reach {} mm and {} mm from their axes{}; use a longer centre distance",
            num(a),
            num(teeth_belt),
            num(reach1),
            num(reach2),
            if s.flanges { " (flanges included)" } else { "" }
        ));
        return;
    }
    if wanted(s, 1) {
        p.bodies.push(Body { name: name(s, &format!("Pulley {label} z{z1}")), frame: Frame::at(s.origin), steps: st1 });
    }
    if wanted(s, 2) {
        p.bodies.push(Body { name: name(s, &format!("Pulley {label} z{z2}")), frame: Frame::at(s.origin).shifted([a, 0.0, 0.0]), steps: st2 });
    }
    if let (Some(outer), Some(inner)) = (belt_path(r1, r2, a, 1.5 * belt.pld), belt_path(r1, r2, a, -belt.pld - depth)) {
        p.preview.push(PreviewGear::turning("belt", Region { outer: vec![outer], holes: vec![inner] }, V2::ZERO, 0.0, 0.0));
    }
    p.preview.push(PreviewGear::turning("pulley 1", with_bore(Region { outer: vec![o1], holes: vec![] }, &s.bore), V2::ZERO, 1.0, r1));
    p.preview.push(PreviewGear::turning(
        "pulley 2",
        with_bore(Region { outer: vec![o2], holes: vec![] }, &s.bore2),
        V2::new(a, 0.0),
        f64::from(z1) / f64::from(z2),
        r2,
    ));
}

// ------------------------------------------------------------------------------------------
// Involute splines

/// The standard an involute spline's proportions come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SplineStandard {
    /// DIN 5480: 30°, sized by the reference diameter with the profile shift that sets.
    #[default]
    Din5480,
    /// ANSI B92.1 side fit: diametral pitch, no shift.
    AnsiB92,
}

impl SplineStandard {
    /// Every standard with its name and label.
    pub const ALL: [(SplineStandard, &'static str, &'static str); 2] =
        [(SplineStandard::Din5480, "din5480", "DIN 5480"), (SplineStandard::AnsiB92, "ansi_b92", "ANSI B92.1 (flat root side fit)")];
    /// The standard's name in [`Self::ALL`].
    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(k, _, _)| *k == self).map_or("din5480", |(_, n, _)| *n)
    }
    /// The standard's label in [`Self::ALL`].
    pub fn label(self) -> &'static str {
        Self::ALL.iter().find(|(k, _, _)| *k == self).map_or("DIN 5480", |(_, _, l)| *l)
    }
    /// The standard called `s`.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, n, _)| *n == s).map(|(k, _, _)| *k)
    }
    /// The proportions of the standard's flat root or fillet root splines. Name lookup kept for
    /// the app PR; presets move to the app (its `gear_presets.rs` cites where each number comes
    /// from).
    #[doc(hidden)]
    pub fn form(self, fillet_root: bool) -> SplineForm {
        let (shaft_dedendum, hub_dedendum, root_radius) = match (self, fillet_root) {
            (SplineStandard::Din5480, false) => (0.6, 0.55, 0.16),
            (SplineStandard::Din5480, true) => (0.84, 0.65, 0.54),
            (SplineStandard::AnsiB92, false) => (0.675, 0.675, 0.16),
            // The full round the cutter's tip allows (`Involute::external` caps it).
            (SplineStandard::AnsiB92, true) => (0.9, 0.9, 10.0),
        };
        let (reference_offset, addendum) = match self {
            SplineStandard::Din5480 => (1.1, 0.45),
            SplineStandard::AnsiB92 => (1.0, 0.5),
        };
        SplineForm { reference_offset, shaft_addendum: addendum, shaft_dedendum, hub_addendum: addendum, hub_dedendum, root_radius }
    }
}

/// An involute spline's proportions as plain numbers, in modules: what the shaft's and the hub's
/// diameters and the shaft's basic rack are made from.
///
/// The heights are measured from the pitch circle moved out by the profile shift x·m. The shift
/// follows from a reference diameter `d_ref` when one is given, x = (`d_ref` − m·z −
/// `reference_offset`·m) / 2m, and is 0 when none is: the reference diameter is then m·(z +
/// `reference_offset`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplineForm {
    /// The reference diameter of an unshifted spline, past the pitch diameter, in modules.
    pub reference_offset: f64,
    /// The shaft's addendum: its tip radius is r + x·m + `shaft_addendum`·m.
    pub shaft_addendum: f64,
    /// The shaft's dedendum: its root radius is r + x·m − `shaft_dedendum`·m.
    pub shaft_dedendum: f64,
    /// The hub's addendum: its tip (minor) radius is r + x·m − `hub_addendum`·m.
    pub hub_addendum: f64,
    /// The hub's dedendum: its root (major) radius is r + x·m + `hub_dedendum`·m.
    pub hub_dedendum: f64,
    /// The root radius of the shaft's cutter (a radius larger than its tip has room for is cut as
    /// the full round).
    pub root_radius: f64,
}

impl SplineForm {
    /// The proportions given, every number checked: the reference offset from 0 to
    /// [`crate::involute::MOST_RACK_HEIGHT`], the heights above 0 and at most that, the
    /// root radius from 0 to [`crate::involute::MOST_RACK_ROOT_RADIUS`].
    pub fn new(
        reference_offset: f64,
        shaft_addendum: f64,
        shaft_dedendum: f64,
        hub_addendum: f64,
        hub_dedendum: f64,
        root_radius: f64,
    ) -> crate::Result<SplineForm> {
        use crate::involute::{MOST_RACK_HEIGHT, MOST_RACK_ROOT_RADIUS};
        use solidcraft_feature_shaft_spline::{in_range, zero_up_to};
        let refuse = |f| crate::Error::teeth("gear::plan::extras::SplineForm::new", f);
        let height = |what, v| in_range(what, v, 0.0, MOST_RACK_HEIGHT).map_err(refuse);
        Ok(SplineForm {
            reference_offset: zero_up_to("reference offset", reference_offset, MOST_RACK_HEIGHT).map_err(refuse)?,
            shaft_addendum: height("shaft addendum", shaft_addendum)?,
            shaft_dedendum: height("shaft dedendum", shaft_dedendum)?,
            hub_addendum: height("hub addendum", hub_addendum)?,
            hub_dedendum: height("hub dedendum", hub_dedendum)?,
            root_radius: zero_up_to("root radius", root_radius, MOST_RACK_ROOT_RADIUS).map_err(refuse)?,
        })
    }
    /// The reference diameter of `teeth` teeth of `module`: `reference_diameter` when it is above
    /// 0, else m·(z + `reference_offset`).
    pub fn reference_diameter(&self, module: f64, teeth: u32, reference_diameter: f64) -> f64 {
        if reference_diameter > 0.0 { reference_diameter } else { module * (f64::from(teeth) + self.reference_offset) }
    }
    /// The profile shift coefficient the reference diameter sets (0 for none).
    pub fn shift(&self, module: f64, teeth: u32, reference_diameter: f64) -> f64 {
        if reference_diameter > 0.0 {
            (reference_diameter - module * f64::from(teeth) - self.reference_offset * module) / (2.0 * module)
        } else {
            0.0
        }
    }
    /// The pitch diameter moved out by the shift: the diameter the heights are measured from.
    fn shifted(&self, module: f64, teeth: u32, reference_diameter: f64) -> f64 {
        module * f64::from(teeth) + 2.0 * self.shift(module, teeth, reference_diameter) * module
    }
    /// The shaft's tip and root diameters.
    pub fn shaft_diameters(&self, module: f64, teeth: u32, reference_diameter: f64) -> (f64, f64) {
        let d = self.shifted(module, teeth, reference_diameter);
        (d + 2.0 * self.shaft_addendum * module, d - 2.0 * self.shaft_dedendum * module)
    }
    /// The hub's tip (minor) and root (major) diameters.
    pub fn hub_diameters(&self, module: f64, teeth: u32, reference_diameter: f64) -> (f64, f64) {
        let d = self.shifted(module, teeth, reference_diameter);
        (d - 2.0 * self.hub_addendum * module, d + 2.0 * self.hub_dedendum * module)
    }
    /// The basic rack whose cutter makes the shaft's tip and root diameters.
    pub fn rack(&self) -> BasicRack {
        BasicRack { addendum: self.shaft_addendum, dedendum: self.shaft_dedendum, root_radius: self.root_radius }
    }
}

/// An involute spline connection's numbers by its standard: the shaft generated like a gear by
/// its basic rack, the hub's spaces taking its teeth. The teeth themselves are
/// `solidcraft_feature_shaft_spline::involute`'s ([`solidcraft_feature_shaft_spline::involute::hub_for`] fits the hub).
///
/// Proportions (× module, from the pitch circle moved out by the shift x·m):
/// - DIN 5480 flat root: shaft addendum 0.45 and dedendum 0.60 (the standard's hobbed form,
///   root radius 0.16), hub tip 0.45 and root 0.55 (broached), so the hub's root diameter is the
///   reference diameter `d_B`. Fillet root: the shaft's dedendum 0.84 with root radius 0.54 (the
///   standard's cold-rolled form), the hub's root 0.65 (its shaped form).
/// - ANSI B92.1: major (N + 1)/P and minor (N − 1)/P; roots (N ∓ 1.35)/P flat, (N ∓ 1.8)/P
///   fillet. The 30° proportions are used at every pressure angle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spline {
    /// The standard.
    pub standard: SplineStandard,
    /// The module (mm).
    pub module: f64,
    /// The tooth count.
    pub teeth: u32,
    /// Pressure angle (radians; 30° for DIN 5480).
    pub pressure_angle: f64,
    /// DIN 5480 reference diameter `d_B` (0: module × (teeth + 1.1), no shift).
    pub reference_diameter: f64,
    /// A fillet root rather than a flat one.
    pub fillet_root: bool,
    /// Circular clearance between the flanks at the pitch circle (half off the shaft's teeth,
    /// half added to the hub's spaces).
    pub clearance: f64,
}

/// The least gap kept between the hub's tips and the start of the shaft's root fillets, in
/// modules: a hub whose minor diameter would come closer has it raised.
const SPLINE_FORM_CLEARANCE: f64 = 0.02;

/// The least width of a hub's space at its major diameter, in modules: spaces that would close
/// before it have the major diameter lowered.
const SPLINE_SPACE_LAND: f64 = 0.005;

/// A hub fitted to its shaft: the tooth module's spaces and what had to give way.
struct SplineHub {
    spaces: solidcraft_feature_shaft_spline::involute::Internal,
    /// The minor diameter was raised to clear the shaft's root fillets.
    raised: bool,
    /// The major diameter was lowered where the spaces come to a point.
    pointed: bool,
}

impl Spline {
    fn m(&self) -> f64 {
        self.module
    }
    fn z(&self) -> f64 {
        f64::from(self.teeth)
    }
    /// Pitch diameter m·z.
    pub fn pitch_diameter(&self) -> f64 {
        self.m() * self.z()
    }
    /// The proportions the spline is made with ([`SplineForm`]). Name lookup kept for the app
    /// PR; presets move to the app.
    #[doc(hidden)]
    pub fn form(&self) -> SplineForm {
        self.standard.form(self.fillet_root)
    }
    /// The reference diameter the spline gives its form (an ANSI spline's is never given: it has
    /// no shift).
    fn given_reference(&self) -> f64 {
        match self.standard {
            SplineStandard::Din5480 => self.reference_diameter,
            SplineStandard::AnsiB92 => 0.0,
        }
    }
    /// DIN 5480's reference diameter `d_B` (ANSI: the major diameter).
    pub fn reference_diameter(&self) -> f64 {
        self.form().reference_diameter(self.m(), self.teeth, self.given_reference())
    }
    /// Profile shift coefficient: DIN 5480's x = (`d_B` − m·z − 1.1·m) / 2m; ANSI none.
    pub fn shift(&self) -> f64 {
        self.form().shift(self.m(), self.teeth, self.given_reference())
    }
    /// The shaft's tip and root diameters.
    pub fn shaft_diameters(&self) -> (f64, f64) {
        self.form().shaft_diameters(self.m(), self.teeth, self.given_reference())
    }
    /// The hub's tip (minor) and root (major) diameters.
    pub fn hub_diameters(&self) -> (f64, f64) {
        self.form().hub_diameters(self.m(), self.teeth, self.given_reference())
    }
    /// The basic rack whose cutter makes the shaft's tip and root diameters.
    pub fn rack(&self) -> BasicRack {
        self.form().rack()
    }
    /// The shaft as a gear.
    pub fn shaft(&self) -> Involute {
        Involute {
            teeth: self.teeth,
            module: self.m(),
            pressure_angle: self.pressure_angle,
            helix: 0.0,
            shift: self.shift(),
            rack: self.rack(),
            backlash: self.clearance / 2.0,
            tip_shortening: 0.0,
            virtual_teeth: 0.0,
        }
    }
    /// The hub that fits the shaft `f` (its generated flank) with the clearance, by the tooth
    /// module ([`solidcraft_feature_shaft_spline::involute::hub_for`]): the standard's minor diameter, raised where the
    /// shaft's involute starts above it (to [`SPLINE_FORM_CLEARANCE`] modules above the start), and
    /// its major diameter, lowered where the spaces would come to a point (to
    /// [`SPLINE_SPACE_LAND`] modules of width). A fillet root has rounds at the root corners half
    /// as wide as the space is there. Refused as the tooth module refuses it.
    fn hub(&self, f: &ToothFlank) -> crate::Result<SplineHub> {
        let m = self.m();
        let shaft = self.shaft();
        let r = self.pitch_diameter() / 2.0;
        let (minor, major) = (self.hub_diameters().0 / 2.0, self.hub_diameters().1 / 2.0);
        let form = f.flank.first().map_or(f.rf, |q| q.0);
        // A nanometre per metre more than the clearance, for the rounding of the minor radius as
        // an addendum in modules.
        let clear = form + SPLINE_FORM_CLEARANCE * m + 1e-9 * r;
        let (minor, raised) = if clear > minor { (clear, true) } else { (minor, false) };
        let hub = Involute { backlash: -self.clearance / 2.0, ..shaft };
        let open = |rr: f64| hub.half_angle_at(rr) * rr > SPLINE_SPACE_LAND * m;
        let (major, pointed) = if open(major) || major <= minor {
            (major, false)
        } else {
            let (mut lo, mut hi) = (minor, major);
            for _ in 0..60 {
                let mid = 0.5 * (lo + hi);
                if open(mid) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            (lo, true)
        };
        let round = if self.fillet_root { 0.5 * hub.half_angle_at(major).max(0.0) * major } else { 0.0 };
        let fit = solidcraft_feature_shaft_spline::involute::Fit {
            side_clearance: self.clearance,
            // A hub whose minor circle is the pitch circle (DIN 5480) has none, and the tooth
            // module takes only more than none: a nanometre in, which no part can show.
            hub_addendum: ((r - minor) / m).max(1e-9),
            tip_clearance: major - f.ra,
            hub_fillet_radius: round,
            form_clearance: SPLINE_FORM_CLEARANCE * m,
        };
        let spaces = solidcraft_feature_shaft_spline::involute::hub_for(&shaft.cut_external(), &fit)?;
        Ok(SplineHub { spaces, raised, pointed })
    }
}

/// What to say of a hub the tooth module refused.
fn hub_words(e: &crate::Error) -> &'static str {
    use solidcraft_feature_shaft_spline::{TeethFailure, Why};
    match e.teeth_failure() {
        Some(TeethFailure::Invalid(Why::HubRoundsReachTips)) => {
            "the rounds at the hub's roots reach the shaft's tips: use a flat root or a larger clearance"
        }
        Some(TeethFailure::Invalid(Why::HubReachesFillet)) => "the hub's teeth reach the shaft's root fillets",
        Some(TeethFailure::Invalid(Why::SpacesMeetAtTips)) => "the hub's teeth come to a point",
        Some(TeethFailure::OutOfRange { what: "hub addendum", .. }) => {
            "the hub's teeth have no room between the shaft's roots and its pitch circle: use more teeth or another reference diameter"
        }
        Some(TeethFailure::OutOfRange { what: "tip clearance", .. }) => "the hub's roots don't clear the shaft's tips",
        _ => "no hub teeth are left between its minor and major diameters: check the diameters",
    }
}

pub(crate) fn spline_of(s: &Spec) -> Spline {
    Spline {
        standard: s.spline_standard,
        module: s.module,
        teeth: s.teeth,
        pressure_angle: s.pressure_angle.to_radians(),
        reference_diameter: s.spline_diameter,
        fillet_root: s.fillet_root,
        clearance: s.backlash,
    }
}

pub(super) fn spline(s: &Spec, p: &mut Plan) {
    let sp = spline_of(s);
    let m = s.module;
    let shaft = sp.shaft();
    let (o_shaft, f) = external_outline(&shaft, 0.0);
    if let Some(d) = f.defect() {
        p.refuse(format!("shaft: {d} ({} teeth, profile shift {}): use more teeth or another reference diameter", s.teeth, num(sp.shift())));
        return;
    }
    let hub = match sp.hub(&f) {
        Ok(hub) => hub,
        Err(e) => {
            p.refuse(format!("hub: {}", hub_words(&e)));
            return;
        }
    };
    let Some(hub_teeth) = hub.spaces.outline(PROFILE_TOLERANCE * m).ok().and_then(|o| Outline::from_teeth(&o, 0.0)) else {
        p.refuse("hub: its tooth spaces don't work out for these numbers: check the diameters");
        return;
    };
    let (da1, df1) = sp.shaft_diameters();
    let da2 = 2.0 * hub.spaces.minor_radius;
    let df2 = 2.0 * hub.spaces.major_radius;
    if hub.raised {
        p.warn(format!(
            "hub: the minor diameter is raised to Ø{} to clear the shaft's root fillets (more teeth or a larger reference diameter avoid it)",
            num(da2)
        ));
    }
    if hub.pointed {
        p.warn(format!("hub: the spaces come to a point; the major diameter is lowered to Ø{}", num(df2)));
    }
    let db = sp.reference_diameter();
    match s.spline_standard {
        SplineStandard::Din5480 => {
            p.preview_note = format!("DIN 5480 – {} × {} × {}", num(db), num(m), s.teeth);
            p.fact("reference diameter d_B", db, Unit::Mm);
            p.fact("profile shift x", sp.shift(), Unit::None);
            if !(-0.06..=0.46).contains(&sp.shift()) {
                p.warn(format!(
                    "profile shift {:.3}: DIN 5480 keeps it between about −0.05 and 0.45; choose the teeth to suit the diameter",
                    sp.shift()
                ));
            }
            if (s.pressure_angle - 30.0).abs() > 1e-6 {
                p.warn("DIN 5480 uses a 30° pressure angle");
            }
        }
        SplineStandard::AnsiB92 => {
            p.preview_note = format!("ANSI B92.1 – {} teeth, {}/{} pitch, {}°", s.teeth, num(25.4 / m), num(50.8 / m), num(s.pressure_angle));
            p.fact("diametral pitch P", 25.4 / m, Unit::None);
            if ![30.0, 37.5, 45.0].iter().any(|a| (s.pressure_angle - a).abs() < 1e-6) {
                p.warn("ANSI B92.1 uses 30°, 37.5° or 45° pressure angles");
            } else if (s.pressure_angle - 30.0).abs() > 1e-6 {
                p.warn("the 30° tooth proportions are used at this pressure angle (the standard's 37.5° and 45° teeth are shorter)");
            }
        }
    }
    p.fact("pitch diameter", sp.pitch_diameter(), Unit::Mm);
    p.fact("base diameter", 2.0 * shaft.rb(), Unit::Mm);
    p.fact("shaft major (tip) diameter", da1.min(2.0 * f.ra), Unit::Mm);
    p.fact("shaft minor (root) diameter", df1, Unit::Mm);
    p.fact("hub minor (tip) diameter", da2, Unit::Mm);
    p.fact("hub major (root) diameter", df2, Unit::Mm);
    p.fact("shaft tooth thickness (pitch)", shaft.thickness(), Unit::Mm);
    p.fact("hub space width (pitch)", hub.spaces.space_width, Unit::Mm);
    let (mp, dp) = shaft.over_pins(None);
    p.fact(format!("shaft over two Ø{} pins", num(dp)), mp, Unit::Mm);
    if f.pointed {
        p.warn(format!("shaft: the teeth come to a point; the tip is lowered to Ø{}", num(2.0 * f.ra)));
    }
    if da2 / 2.0 <= f.rf + 0.02 * m || df2 / 2.0 <= f.ra {
        p.warn("the hub's teeth touch the shaft's roots or tips: check the diameters");
    }
    let r_out = if s.hub_diameter > 0.0 { s.hub_diameter / 2.0 } else { df2 / 2.0 + if s.rim > 0.0 { s.rim } else { (3.0 * m).max(0.25 * db) } };
    if r_out < df2 / 2.0 + 0.1 * m {
        p.refuse(format!(
            "the hub's outside diameter must be over Ø{} (its major diameter and a wall); it is Ø{}",
            num(df2 + 0.2 * m),
            num(2.0 * r_out)
        ));
        return;
    }
    if r_out <= df2 / 2.0 + 0.5 * m {
        p.warn("the hub's wall is thinner than half a module");
    }
    if s.bore.outline().is_some() && s.bore.reach() >= f.rf - 0.05 * m {
        p.refuse(format!(
            "shaft: the bore (reaching Ø{}) cuts into the tooth roots (Ø{}); use a smaller bore",
            num(2.0 * s.bore.reach()),
            num(2.0 * f.rf)
        ));
        return;
    }
    p.fact("hub outside diameter", 2.0 * r_out, Unit::Mm);
    let face = s.face_width;
    let hub_region = Region { outer: vec![Outline::circle(V2::ZERO, r_out)], holes: vec![hub_teeth] };
    if wanted(s, 1) {
        let mut steps = vec![Step::Prism {
            region: Region { outer: vec![o_shaft.clone()], holes: vec![] },
            z0: -face / 2.0,
            height: 2.0 * face,
            twist: 0.0,
            op: Op::New,
        }];
        if let Some(b) = s.bore.outline() {
            if s.bore.reach() >= f.rf - m {
                p.warn("shaft: under one module of material between the bore and the tooth roots");
            }
            steps.push(Step::Prism {
                region: Region { outer: vec![b], holes: vec![] },
                z0: -face / 2.0 - 1.0,
                height: 2.0 * face + 2.0,
                twist: 0.0,
                op: Op::Cut,
            });
        }
        p.bodies.push(Body { name: name(s, &format!("Spline shaft z{}", s.teeth)), frame: Frame::at(s.origin), steps });
    }
    if wanted(s, 2) {
        let steps = vec![Step::Prism { region: hub_region.clone(), z0: 0.0, height: face, twist: 0.0, op: Op::New }];
        p.bodies.push(Body { name: name(s, &format!("Spline hub z{}", s.teeth)), frame: Frame::at(s.origin), steps });
    }
    p.preview.push(PreviewGear::turning("hub", hub_region, V2::ZERO, 1.0, 0.0));
    p.preview.push(PreviewGear::turning("shaft", with_bore(Region { outer: vec![o_shaft], holes: vec![] }, &s.bore), V2::ZERO, 1.0, shaft.r()));
}

// ------------------------------------------------------------------------------------------
// Face gears

/// A face gear set's pinion, its face gear, and the radius asked for the teeth's inner end (the
/// inner Ø, else where the pinion stops undercutting them).
fn face_gear_parts(s: &Spec) -> (Involute, FaceGear, f64) {
    // (The plain rack: the tooth tuning doesn't apply to a face gear, see `left_out`.)
    let plain = Spec { clearance: 0.0, xy_compensation: 0.0, tip_shortening: 0.0, ..s.clone() };
    let pinion = plain.involute(s.teeth, 0.0, 0.0);
    let fg = FaceGear::new(pinion, s.teeth2, s.backlash);
    let asked = if s.inner_diameter > 0.0 { s.inner_diameter / 2.0 } else { fg.undercut_radius() };
    (pinion, fg, asked)
}

/// How far from the face gear's axis its teeth, and its pinion's body, start (as
/// [`face_gear`] builds them).
pub(crate) fn face_gear_inner(s: &Spec) -> f64 {
    let (_, fg, asked) = face_gear_parts(s);
    asked.max(fg.undercut_radius())
}

pub(super) fn face_gear(s: &Spec, p: &mut Plan) {
    let m = s.module;
    let (pinion, fg, asked) = face_gear_parts(s);
    let (r_min, r_max) = (fg.undercut_radius(), fg.pointed_radius());
    let mut ri = asked;
    if ri < r_min - 1e-9 {
        p.warn(format!("the teeth's inner end is raised to Ø{}: inside it the pinion undercuts them", num(2.0 * r_min)));
        ri = r_min;
    }
    let mut ro = ri + s.face_width;
    if ro > r_max + 1e-9 {
        p.warn(format!("the teeth's outer end is held to Ø{}: past it they come to a point", num(2.0 * r_max)));
        ro = r_max;
    }
    if ro - ri < m {
        p.refuse(format!(
            "no room for teeth a module long between Ø{} (inside it the pinion undercuts them) and Ø{} (past it they come to a point): use more face gear teeth or fewer pinion teeth{}",
            num(2.0 * r_min),
            num(2.0 * r_max),
            if s.inner_diameter > 0.0 { ", or a smaller inner diameter" } else { "" }
        ));
        return;
    }
    let r1 = pinion.r();
    p.fact("ratio", fg.z2() / fg.z1(), Unit::None);
    p.fact("pinion pitch diameter", 2.0 * r1, Unit::Mm);
    p.fact("face gear pitch diameter (m·z₂)", 2.0 * fg.pitch_radius(), Unit::Mm);
    p.fact("undercut limit diameter", 2.0 * r_min, Unit::Mm);
    p.fact("pointing limit diameter", 2.0 * r_max, Unit::Mm);
    p.fact("teeth inner diameter", 2.0 * ri, Unit::Mm);
    p.fact("teeth outer diameter", 2.0 * ro, Unit::Mm);
    p.fact("tooth length", ro - ri, Unit::Mm);
    p.fact("pinion axis above the pitch plane", r1, Unit::Mm);
    let aw = |r: f64| det::acos((pinion.rb() / (r * fg.z1() / fg.z2())).clamp(-1.0, 1.0)).to_degrees();
    p.fact("pressure angle at the inner end", aw(ri), Unit::Deg);
    p.fact("pressure angle at the outer end", aw(ro), Unit::Deg);
    let (o1, f1) = external_outline(&pinion, PI / fg.z1());
    tooth_warnings(p, "pinion", &pinion, &f1);
    if s.bore.outline().is_some() && s.bore.reach() >= ri - 0.05 * m {
        p.refuse(format!(
            "face gear: the bore (reaching Ø{}) cuts into the teeth (from Ø{}); use a smaller bore",
            num(2.0 * s.bore.reach()),
            num(2.0 * ri)
        ));
        return;
    }
    let (top, bottom) = (fg.top(), fg.bottom());
    let below = bottom - 0.3 * m;
    let rim = if s.rim > 0.0 { s.rim } else { 2.5 * m };
    if wanted(s, 1) {
        // The teeth, cut at a few heights and lofted; their lowest section again below the
        // spaces' bottom, to stand in the base.
        let heights = fg.heights();
        let mut sections: Vec<(Outline, f64)> = fg.sections(&heights, ri, ro).into_iter().zip(heights).collect();
        if let Some(first) = sections.first().cloned() {
            sections.insert(0, (first.0, below));
        }
        let mut steps = vec![
            Step::Loft { sections, op: Op::New },
            Step::Prism {
                region: Region { outer: vec![Outline::circle(V2::ZERO, ro + m)], holes: vec![] },
                z0: bottom - rim,
                height: rim,
                twist: 0.0,
                op: Op::Join,
            },
        ];
        if let Some(b) = s.bore.outline() {
            steps.push(Step::Prism {
                region: Region { outer: vec![b], holes: vec![] },
                z0: bottom - rim - 1.0,
                height: top - bottom + rim + 2.0,
                twist: 0.0,
                op: Op::Cut,
            });
        }
        p.bodies.push(Body { name: name(s, &format!("Face gear z{}", s.teeth2)), frame: Frame::at(s.origin), steps });
    }
    if wanted(s, 2) {
        let len = ro - ri;
        let mut steps =
            vec![Step::Prism { region: Region { outer: vec![o1.clone()], holes: vec![] }, z0: 0.0, height: len, twist: 0.0, op: Op::New }];
        hub_steps(s, &s.bore2, f1.rf, len, &mut steps, p, "pinion");
        let o = s.origin;
        let frame = Frame { origin: [o[0] + ri, o[1], o[2] + r1], x: [0.0, 0.0, -1.0], z: [1.0, 0.0, 0.0] };
        p.bodies.push(Body { name: name(s, &format!("Face gear pinion z{}", s.teeth)), frame, steps });
    }
    // The preview: the pinion's transverse section and the face gear's section at the middle of
    // the teeth, a rack there, sliding as the pinion turns.
    let rm = 0.5 * (ri + ro);
    let period = TAU * rm / fg.z2();
    // An even count: the outline's own middle is a space, and the preview slides a sliding
    // member half a pitch back, which puts a tooth under the pinion's space.
    let rack = fg.unrolled(rm, 10, rim);
    let rw = rm * fg.z1() / fg.z2();
    p.preview_note = "pinion section, and the face gear's teeth at mid length unrolled as a rack".into();
    let pv = external_outline(&pinion, -PI / 2.0 + PI / fg.z1()).0;
    p.preview.push(PreviewGear::turning("pinion", Region { outer: vec![pv], holes: vec![] }, V2::ZERO, 1.0, rw));
    p.preview.push(PreviewGear {
        name: "face gear".into(),
        region: Region { outer: vec![rack], holes: vec![] },
        center: V2::ZERO,
        speed: 0.0,
        slide: rw,
        pitch_radius: 0.0,
        period,
        orbit: 0.0,
    });
}

// ------------------------------------------------------------------------------------------
// Elliptical pair

pub(super) fn elliptical(s: &Spec, p: &mut Plan) {
    use crate::elliptic::EllipticPair;
    let m = s.module;
    let e = EllipticPair {
        teeth: s.teeth,
        module: m,
        eccentricity: s.ellipse_eccentricity,
        pressure_angle: s.pressure_angle.to_radians(),
        addendum: s.rack.addendum,
        dedendum: s.rack.dedendum,
        backlash: s.backlash,
    };
    let pitch = e.pitch();
    let c1 = EllipticPair::curve1(&pitch);
    let period = PI * m;
    let o1 = e.teeth(&c1, 0.0);
    let o2 = e.teeth(&pitch.curve2, period / 2.0);
    let a = pitch.center;
    p.fact("centre distance", a, Unit::Mm);
    p.fact("ellipse semi-major axis", pitch.a, Unit::Mm);
    p.fact("ellipse semi-minor axis", pitch.b, Unit::Mm);
    p.fact("pitch curve length", period * f64::from(s.teeth), Unit::Mm);
    p.fact("smallest speed ratio ω₂/ω₁", pitch.ratio_min, Unit::None);
    p.fact("largest speed ratio ω₂/ω₁", pitch.ratio_max, Unit::None);
    // Where the ellipse bends most (the ends of its major axis) the teeth are like a small gear's.
    let rho = pitch.b * pitch.b / pitch.a;
    let z_local = 2.0 * rho / m;
    p.fact("teeth of the equivalent gear at the sharpest bend", z_local, Unit::None);
    if z_local < 17.0 * s.rack.addendum {
        p.warn(format!("the ends of the major axis bend like a {z_local:.0}-tooth gear: their teeth are undercut (less eccentricity or more teeth)"));
    }
    if wanted(s, 1) {
        let mut steps =
            vec![Step::Prism { region: Region { outer: vec![o1.clone()], holes: vec![] }, z0: 0.0, height: s.face_width, twist: 0.0, op: Op::New }];
        // Hub, bore, holes, shafts and hardware; no tooth chamfers (tip 0: the tips are no circle).
        hub_steps_tip(s, &s.bore, min_radius(&o1), 0.0, s.face_width, &mut steps, p, "gear 1");
        p.bodies.push(Body { name: name(s, &format!("Elliptical gear z{}", s.teeth)), frame: Frame::at(s.origin), steps });
    }
    if wanted(s, 2) {
        let mut steps =
            vec![Step::Prism { region: Region { outer: vec![o2.clone()], holes: vec![] }, z0: 0.0, height: s.face_width, twist: 0.0, op: Op::New }];
        hub_steps_tip(s, &s.bore2, min_radius(&o2), 0.0, s.face_width, &mut steps, p, "gear 2");
        p.bodies.push(Body { name: name(s, &format!("Conjugate gear z{}", s.teeth)), frame: Frame::at(s.origin).shifted([a, 0.0, 0.0]), steps });
    }
    p.preview_note = "shown still: the speed ratio changes through the turn".into();
    p.preview.push(PreviewGear::turning("gear 1", with_bore(Region { outer: vec![o1], holes: vec![] }, &s.bore), V2::ZERO, 0.0, 0.0));
    p.preview.push(PreviewGear::turning("gear 2", with_bore(Region { outer: vec![o2], holes: vec![] }, &s.bore2), V2::new(a, 0.0), 0.0, 0.0));
}
