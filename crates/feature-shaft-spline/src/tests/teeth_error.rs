//! The words and the kinds of the refusals: each reason, number and planner refusal has its own
//! words, and a refusal names the number to change.

use std::collections::{BTreeSet, HashSet};

use crate::teeth_error::{
    CHORD, ErrorKind, FILLET_SEPARATION, FIT_DISTANCE, PlanRefusal, ProfileWhy, RequiredUnit, SplineQuantity, TeethFailure, Why, plain,
};

/// How a refusal named its number before the numbers were typed: the first word in backticks,
/// when it is lowercase letters, digits and `_` (as the app's command read the parameter out
/// of the words).
fn old_key(words: &str) -> Option<&str> {
    let is_key = |k: &&str| !k.is_empty() && k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    words.split('`').nth(1).filter(is_key)
}

/// A quantity's name as the enum spells it, in lowercase words joined by `_`: the key the
/// refusals named it by before they were typed.
fn snake(q: SplineQuantity) -> String {
    let mut out = String::new();
    for c in format!("{q:?}").chars() {
        if c.is_ascii_uppercase() {
            if !out.is_empty() {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// Every form of the planner's refusals, with numbers chosen for each: the words each gave
/// before the refusals named their numbers in words, and the words each gives now.
fn forms() -> Vec<(PlanRefusal, &'static str, &'static str)> {
    vec![
        (
            PlanRefusal::Number { quantity: Some(SplineQuantity::Teeth), what: "teeth", value: 1.0, above: 2.0, up_to: 2000.0 },
            "`teeth` must be more than 2, not 1",
            "the count of teeth must be more than 2, not 1",
        ),
        (
            PlanRefusal::Number { quantity: None, what: "reach", value: f64::NAN, above: 0.0, up_to: 1e5 },
            "the reach must be a number",
            "the reach must be a number",
        ),
        (
            PlanRefusal::Number { quantity: Some(SplineQuantity::Module), what: "module", value: 2000.0, above: 0.0, up_to: 1000.0 },
            "`module` must be at most 1000, not 2000",
            "the module must be at most 1000, not 2000",
        ),
        (
            PlanRefusal::Number { quantity: Some(SplineQuantity::Module), what: "module", value: 1000.0, above: 0.0, up_to: 1000.0 },
            "`module` must be less than 1000",
            "the module must be less than 1000",
        ),
        (
            PlanRefusal::Number { quantity: None, what: "tip clearance", value: -0.5, above: 1e-9, up_to: 10.0 },
            "the tip clearance cannot be negative, not -0.5",
            "the tip clearance cannot be negative, not -0.5",
        ),
        (
            PlanRefusal::Reason { quantity: Some(SplineQuantity::ProfileShift), why: Why::CutThrough },
            "`profile_shift`: the undercut would cut the tooth through at its root: its two \
             root fillets would meet",
            "the profile shift: the undercut would cut the tooth through at its root: its two \
             root fillets would meet",
        ),
        (
            PlanRefusal::Reason { quantity: Some(SplineQuantity::RootFillet), why: Why::TipRoundsOverlap },
            "`root_fillet`: the root fillet is too large: its two rounds would overlap",
            "the root fillet: the root fillet is too large: its two rounds would overlap",
        ),
        (
            PlanRefusal::Reason { quantity: None, why: Why::TipRoundsOverlap },
            "the tool's tip radius is too large: its two rounds would overlap",
            "the tool's tip radius is too large: its two rounds would overlap",
        ),
        (
            PlanRefusal::Unproved { quantity: Some(SplineQuantity::RootFillet), what: FILLET_SEPARATION, asked: 0.0, reached: -1e-9 },
            "`root_fillet`: the separation of the root fillets cannot be proved within the \
             work allowed: asked 0e0, reached -1e-9",
            "the root fillet: the separation of the root fillets cannot be proved within the \
             work allowed: asked 0e0, reached -1e-9",
        ),
        (
            PlanRefusal::Unproved { quantity: None, what: CHORD, asked: 1e-6, reached: 3e-6 },
            "the chord error of a curve cannot be proved within the work allowed: asked \
             1e-6, reached 3e-6",
            "the chord error of a curve cannot be proved within the work allowed: asked \
             1e-6, reached 3e-6",
        ),
        (
            PlanRefusal::MasterToothOut,
            "`master_spline`: a tooth cannot be left out of these teeth: no corner of the \
             teeth lies on the smallest circle: no tooth or space can be closed there; make \
             a wide tooth instead (wide_tooth), or make the shaft's root rounds and the \
             hub's tip rounds smaller",
            "the master spline: a tooth cannot be left out of these teeth: no corner of the \
             teeth lies on the smallest circle: no tooth or space can be closed there; make \
             a wide tooth instead, or make the shaft's root rounds and the hub's tip rounds \
             smaller",
        ),
        (
            PlanRefusal::MasterWideTooth,
            "`master_spline`: a wide tooth cannot be made on these teeth: no corner of the \
             teeth lies on the largest circle: the tops of the teeth and the bottoms of the \
             spaces need a flat part to join; leave a tooth out instead (tooth_out), or use \
             plain or chamfered tip corners and smaller root rounds in the hub",
            "the master spline: a wide tooth cannot be made on these teeth: no corner of the \
             teeth lies on the largest circle: the tops of the teeth and the bottoms of the \
             spaces need a flat part to join; leave a tooth out instead, or use plain or \
             chamfered tip corners and smaller root rounds in the hub",
        ),
        (PlanRefusal::NotANumber { quantity: SplineQuantity::Length }, "`length` must be a number", "the splined length must be a number"),
        (
            PlanRefusal::Required { quantity: SplineQuantity::Module, unit: RequiredUnit::Mm },
            "`module` is required (mm)",
            "the module is required (mm)",
        ),
        (
            PlanRefusal::LengthRange { least: 1e-3, most: 1e5, value: 0.0 },
            "`length` must be from 0.001 to 100000 mm, not 0",
            "the splined length must be from 0.001 to 100000 mm, not 0",
        ),
        (
            PlanRefusal::HubDiameterWithoutHub,
            "`hub_diameter` is the hub's outside diameter: give it only when `make` is hub \
             or both",
            "the hub's outside diameter is for a hub that is made: give it only when a hub \
             is made",
        ),
        (
            PlanRefusal::HubDiameterRequired,
            "`hub_diameter` is required to make the hub (mm, its outside diameter)",
            "the hub's outside diameter is required to make the hub (mm)",
        ),
        (
            PlanRefusal::MasterAngleWithoutMaster,
            "`master_angle` is where the master spline sits: give it only with \
             `master_spline` tooth_out or wide_tooth",
            "the master spline's angle is where the master spline sits: give it only with a \
             master spline",
        ),
        (
            PlanRefusal::MasterAngleRange { value: 400.0 },
            "`master_angle` must be from -360 to 360 (degrees), not 400",
            "the master spline's angle must be from -360 to 360 (degrees), not 400",
        ),
        (
            PlanRefusal::ChamferRange { quantity: SplineQuantity::EndChamfer, most: 1e5, value: -1.0 },
            "`end_chamfer` must be from 0 to 100000 mm, not -1",
            "the end chamfer must be from 0 to 100000 mm, not -1",
        ),
        (
            PlanRefusal::CutterNotANumber { most: 1e5 },
            "`cutter_diameter` must be a number of at most 100000 mm",
            "the cutter's diameter must be a number of at most 100000 mm",
        ),
        (
            PlanRefusal::CutterTooSmall { at_least: 5.2 },
            "`cutter_diameter` must be more than 5.2 mm: the cutter's radius must reach past \
             the depth of the teeth",
            "the cutter's diameter must be more than 5.2 mm: the cutter's radius must reach \
             past the depth of the teeth",
        ),
        (
            PlanRefusal::HubDiameterTooLarge { most: 1e5, value: 2e5 },
            "`hub_diameter` must be at most 100000 mm, not 200000",
            "the hub's outside diameter must be at most 100000 mm, not 200000",
        ),
        (
            PlanRefusal::NoRim { at_least: 31.25 },
            "`hub_diameter` leaves no rim around the hub's teeth: it must be more than 31.25 \
             mm",
            "the hub's outside diameter leaves no rim around the hub's teeth: it must be more \
             than 31.25 mm",
        ),
        (
            PlanRefusal::ChamferShapeWithout { quantity: SplineQuantity::EndChamferAngle, chamfer: SplineQuantity::EndChamfer },
            "`end_chamfer_angle` shapes the chamfer `end_chamfer` sets: give it only with \
             `end_chamfer`",
            "the end chamfer's angle shapes the end chamfer: give it only with the end \
             chamfer",
        ),
        (
            PlanRefusal::ChamferBothShapes {
                distance2: SplineQuantity::EntryChamferDistance2,
                angle: SplineQuantity::EntryChamferAngle,
                chamfer: SplineQuantity::EntryChamfer,
            },
            "`entry_chamfer_distance2` and `entry_chamfer_angle` both set how far the chamfer \
             `entry_chamfer` reaches across the end: give one of them, not both",
            "the entry chamfer's second distance and the entry chamfer's angle both set how \
             far the entry chamfer reaches across the end: give one of them, not both",
        ),
        (
            PlanRefusal::ChamferDistanceRange { quantity: SplineQuantity::EndChamferDistance2, most: 1e5, value: -0.5 },
            "`end_chamfer_distance2` must be more than 0 and at most 100000 mm, not -0.5",
            "the end chamfer's second distance must be more than 0 and at most 100000 mm, not \
             -0.5",
        ),
        (
            PlanRefusal::ChamferAngleRange { quantity: SplineQuantity::EntryChamferAngle, value: 90.0 },
            "`entry_chamfer_angle` must be more than 0 and less than 90 (degrees), not 90",
            "the entry chamfer's angle must be more than 0 and less than 90 (degrees), not 90",
        ),
        (
            PlanRefusal::NotAProfile(ProfileWhy::Spline(Why::NotASpline)),
            "the spline's outline cannot be made into a profile: the knots and control \
             points do not describe a spline",
            "the spline's outline cannot be made into a profile: the knots and control \
             points do not describe a spline",
        ),
    ]
}

/// Every quantity is named once, in its own words, and its name as the enum spells it is the
/// key the refusals named it by before they were typed.
#[test]
fn every_quantity_has_its_own_words() {
    assert_eq!(SplineQuantity::ALL.len(), 33);
    for (i, q) in SplineQuantity::ALL.iter().enumerate() {
        assert_eq!(*q as usize, i, "{q:?}");
        assert!(q.words().starts_with("the "), "{q:?}");
        assert!(!q.words().contains('`') && !q.words().contains('_'), "{q:?}");
        assert_eq!(q.to_string(), q.words());
    }
    let words: BTreeSet<&str> = SplineQuantity::ALL.iter().map(|q| q.words()).collect();
    assert_eq!(words.len(), 33, "two quantities share their words");
    assert_eq!(snake(SplineQuantity::EndChamferDistance2), "end_chamfer_distance2");
    assert_eq!(snake(SplineQuantity::MasterSpline), "master_spline");
    let units = [
        RequiredUnit::Mm,
        RequiredUnit::MmBothSidesOnPitch,
        RequiredUnit::MmEachSideSquareToFlanks,
        RequiredUnit::MmDownTheFlank,
        RequiredUnit::MmRoundRadius,
    ];
    let unit_words: BTreeSet<&str> = units.iter().map(|u| u.words()).collect();
    assert_eq!(unit_words.len(), units.len());
    assert!(unit_words.iter().all(|w| w.starts_with("mm")));
}

/// A tooth outline that cannot be made into a profile says why, and a chamfer's second
/// distance or angle that is not a number says so.
#[test]
fn the_profile_and_chamfer_words() {
    assert_eq!(
        PlanRefusal::NotAProfile(ProfileWhy::NotFitted).to_string(),
        "the spline's outline cannot be made into a profile: a curve of the outline was not \
         fitted"
    );
    let distance = PlanRefusal::ChamferDistanceRange { quantity: SplineQuantity::EntryChamferDistance2, most: 1e5, value: f64::NAN };
    assert_eq!(
        distance.to_string(),
        "the entry chamfer's second distance must be a number of more than 0 and at most \
         100000 mm"
    );
    let angle = PlanRefusal::ChamferAngleRange { quantity: SplineQuantity::EndChamferAngle, value: f64::INFINITY };
    assert_eq!(angle.to_string(), "the end chamfer's angle must be a number of more than 0 and less than 90 (degrees)");
    assert_eq!(PlanRefusal::NotAProfile(ProfileWhy::NotFitted).quantity(), None);
}

#[test]
fn every_reason_has_its_own_words() {
    assert_eq!(Why::ALL.len(), 71);
    // In the order of the enum, each variant once.
    for (i, w) in Why::ALL.iter().enumerate() {
        assert_eq!(*w as usize, i, "{w:?}");
    }
    let variants: HashSet<Why> = Why::ALL.iter().copied().collect();
    assert_eq!(variants.len(), 71);
    let words: BTreeSet<&str> = Why::ALL.iter().copied().map(Why::words).collect();
    assert_eq!(words.len(), 71, "two reasons share their words");
    let renamed = [Why::RootAboveTipRound, Why::TipRoundsOverlap];
    for &w in Why::ALL {
        assert!(!w.words().is_empty(), "{w:?}");
        assert!(!w.words().contains('`'), "{w:?}");
        assert_eq!(w.to_string(), w.words(), "{w:?}");
        if renamed.contains(&w) {
            let replaced = w.words().replace("the tool's tip radius", "the root fillet");
            assert_eq!(w.planner_words(), replaced, "{w:?}");
            assert_ne!(w.planner_words(), w.words(), "{w:?}");
        } else {
            assert_eq!(w.planner_words(), w.words(), "{w:?}");
            assert!(!w.words().contains("the tool's tip radius"), "{w:?}");
        }
    }
}

/// Each refusal gives its words now, names the number the words before named, and names it
/// in words, not by a key: no word in backticks is left.
#[test]
fn the_words_name_the_numbers_the_words_before_named() {
    let out_of_range = TeethFailure::OutOfRange { what: "module", value: -1.0, above: 0.0, up_to: 1000.0 };
    assert_eq!(out_of_range.to_string(), "module is -1; it must be above 0 and at most 1000");
    assert_eq!(
        TeethFailure::Invalid(Why::CutThrough).to_string(),
        "the undercut would cut the tooth through at its root: its two root fillets would meet"
    );
    let unproved = TeethFailure::NotProved { what: CHORD, asked: 1e-6, reached: 3e-6 };
    assert_eq!(
        unproved.to_string(),
        "the chord error of a curve cannot be proved within the work allowed: asked 1e-6, \
         reached 3e-6"
    );
    let forms = forms();
    // Every one of the twenty-two forms is written out above.
    let kinds: HashSet<_> = forms.iter().map(|(r, _, _)| std::mem::discriminant(r)).collect();
    assert_eq!(kinds.len(), 22);
    for (refusal, before, now) in &forms {
        assert_eq!(refusal.to_string(), *now, "{refusal:?}");
        assert_eq!(TeethFailure::Refused(*refusal).to_string(), *now, "{refusal:?}");
        assert!(!now.contains('`'), "{refusal:?}");
        // The number named is the one the words before named.
        assert_eq!(refusal.quantity().map(snake).as_deref(), old_key(before), "{refusal:?}");
        // Where the words before named the number first, the words now name it first too.
        if let Some(q) = refusal.quantity()
            && before.starts_with('`')
        {
            assert!(now.starts_with(q.words()), "{q:?}: {now}");
        }
    }
    assert_eq!(plain(1e-9), "1e-9");
    assert_eq!(plain(-0.0), "0");
    assert_eq!(plain(2.5), "2.5");
}

#[test]
fn kinds_quantities_and_reasons() {
    let mut failures = vec![
        TeethFailure::OutOfRange { what: "module", value: -1.0, above: 0.0, up_to: 1000.0 },
        TeethFailure::NotProved { what: FIT_DISTANCE, asked: 1e-6, reached: f64::INFINITY },
    ];
    failures.extend(Why::ALL.iter().copied().map(TeethFailure::Invalid));
    failures.extend(forms().iter().map(|(r, _, _)| TeethFailure::Refused(*r)));
    for f in &failures {
        let unproved = matches!(f, TeethFailure::NotProved { .. } | TeethFailure::Refused(PlanRefusal::Unproved { .. }));
        let kind = if unproved { ErrorKind::Unsupported } else { ErrorKind::InvalidInput };
        assert_eq!(f.kind(), kind, "{f:?}");
        match f {
            TeethFailure::Refused(r) => {
                assert_eq!(f.quantity(), r.quantity(), "{r:?}");
                assert_eq!(f.why(), None, "{r:?}");
            }
            TeethFailure::Invalid(w) => {
                assert_eq!(f.why(), Some(*w));
                assert_eq!(f.quantity(), None);
            }
            _ => {
                assert_eq!(f.quantity(), None, "{f:?}");
                assert_eq!(f.why(), None, "{f:?}");
            }
        }
    }
    // Both forms of a bound not proved, with a quantity and without, are unsupported.
    for quantity in [Some(SplineQuantity::RootFillet), None] {
        let named = TeethFailure::Refused(PlanRefusal::Unproved { quantity, what: FILLET_SEPARATION, asked: 0.0, reached: -1e-12 });
        assert_eq!(named.kind(), ErrorKind::Unsupported, "{quantity:?}");
        assert_eq!(named.quantity(), quantity);
    }
}
