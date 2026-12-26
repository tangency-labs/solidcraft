use serde_json::{Value, json};

use crate::DocError;
use crate::display_units::{DecimalMarker, DimensionValue, MAX_DECIMALS, NumberFormat, format_dimension, format_number};
use crate::drafting_profile::{DraftingProfile, WeldSymbols};
use crate::expr::Kind;
use crate::tolerance::{DecimalsRow, GeneralTolerance, Indicator, RangeRow, Repeat, Role, Tolerance, TolerancePresentation};

fn profile(id: &str) -> DraftingProfile {
    DraftingProfile::library().into_iter().find(|p| p.id == id).unwrap()
}

/// 40 ±0.05, `count` times, as a diameter when counted.
fn dimension(profile: &DraftingProfile, count: u32) -> String {
    let value = DimensionValue {
        nominal: 40.0,
        kind: Kind::Length,
        tolerance: Tolerance::Symmetric { deviation: 0.05 },
        presentation: TolerancePresentation::Deviations,
        role: Role::Normal,
        indicator: (count > 1).then_some(Indicator::Diameter),
        count,
        not_to_scale: false,
    };
    format_dimension(&value, &profile.style(Kind::Length, "mm").unwrap()).unwrap().plain()
}

fn refused(p: &DraftingProfile, fragment: &str) {
    match p.validate() {
        Err(DocError::Invalid(message)) => assert!(message.contains(fragment), "{message:?} does not name {fragment:?}"),
        other => panic!("{p:?}: expected a refusal naming {fragment:?}, got {other:?}"),
    }
}

/// The built-ins: the default first (ISO's rules with a decimal point), ISO 129-1 with its
/// decimal comma, and ASME with a point, no trailing zeros and `4X`; each valid, ids unique. A
/// length takes 2 decimals, as a new dimension and a hole callout do, so a sheet reads alike.
#[test]
fn the_built_ins_write_their_numbers_their_own_way() {
    let library = DraftingProfile::library();
    let ids: Vec<&str> = library.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["iso_decimal_point", "iso_129_1", "asme_y14_5"]);
    assert_eq!(library[0], DraftingProfile::default());
    for p in &library {
        p.validate().unwrap();
        // ASME is at version 2 since it gives the border's zones.
        assert_eq!(p.version, if p.id == "asme_y14_5" { 2 } else { 1 });
    }
    assert_eq!(profile("iso_129_1").number.marker, DecimalMarker::Comma);
    assert_eq!(dimension(&DraftingProfile::default(), 1), "40.00 ±0.05");
    assert_eq!(dimension(&DraftingProfile::default(), 4), "4× ⌀40.00 ±0.05");
    assert_eq!(dimension(&profile("iso_129_1"), 1), "40,00 ±0,05");
    for p in &library {
        assert_eq!((p.length_decimals, p.angle_decimals, p.tolerance_decimals), (2, 2, 2), "{}", p.id);
    }
    assert_eq!(dimension(&profile("asme_y14_5"), 1), "40 ±0.05");
    assert_eq!(dimension(&profile("asme_y14_5"), 4), "4X ⌀40 ±0.05");
}

/// A length takes the length decimals and an angle the angle decimals; a number with no unit is
/// no dimension.
#[test]
fn a_dimension_takes_its_kinds_decimals() {
    let p = DraftingProfile { length_decimals: 3, angle_decimals: 0, tolerance_decimals: 4, ..DraftingProfile::default() };
    let length = p.style(Kind::Length, "in").unwrap();
    assert_eq!((length.unit.as_str(), length.decimals, length.tolerance_decimals, length.repeat), ("in", 3, 4, Repeat::Times));
    assert_eq!(p.style(Kind::Angle, "deg").unwrap().decimals, 0);
    assert!(p.style(Kind::Unitless, "").is_err());
}

/// A profile is saved whole and read back the same; a field this version doesn't know is refused,
/// not dropped.
#[test]
fn a_profile_is_saved_whole() {
    for p in DraftingProfile::library() {
        let saved = serde_json::to_value(&p).unwrap();
        assert_eq!(serde_json::from_value::<DraftingProfile>(saved.clone()).unwrap(), p);
        let mut newer = saved;
        newer["leader_style"] = json!("curved");
        assert!(serde_json::from_value::<DraftingProfile>(newer).is_err(), "{}", p.id);
    }
    let saved = serde_json::to_value(profile("asme_y14_5")).unwrap();
    assert_eq!(saved["repeat"], "x");
}

/// A built-in that changed after a drawing took its copy is reported with both versions, and
/// the copy keeps its own rules; a copy as the library has it, or a house profile, reports
/// nothing.
#[test]
fn a_changed_built_in_is_reported_and_never_applied() {
    let copy = profile("iso_129_1");
    assert_eq!(copy.differs_from_library(), None);
    let mut older = copy.clone();
    older.tolerance_decimals = 3;
    assert_eq!(older.differs_from_library(), Some((1, 1)));
    assert_eq!(older.style(Kind::Length, "mm").unwrap().tolerance_decimals, 3, "the copy keeps its own rules");
    let house = DraftingProfile { id: "workshop".into(), name: "Workshop".into(), edition: String::new(), ..copy };
    house.validate().unwrap();
    assert_eq!(house.differs_from_library(), None);
}

/// Every field's limits.
#[test]
fn a_profile_out_of_its_limits_is_refused() {
    let ok = DraftingProfile::default();
    for id in ["", "A", "1st", "_x", "iso-129", "iso 129", "é", &"a".repeat(65)] {
        refused(&DraftingProfile { id: id.into(), ..ok.clone() }, "id");
    }
    DraftingProfile { id: "a".repeat(64), ..ok.clone() }.validate().unwrap();
    refused(&DraftingProfile { version: 0, ..ok.clone() }, "version");
    for name in ["", "  ", "tab\there", &"n".repeat(129)] {
        refused(&DraftingProfile { name: name.into(), ..ok.clone() }, "name");
    }
    DraftingProfile { name: "ü".repeat(128), edition: "e".repeat(128), ..ok.clone() }.validate().unwrap();
    refused(&DraftingProfile { edition: "e".repeat(129), ..ok.clone() }, "edition");
    refused(&DraftingProfile { edition: "line\nbreak".into(), ..ok.clone() }, "edition");
    DraftingProfile { length_decimals: 8, angle_decimals: 8, tolerance_decimals: 8, ..ok.clone() }.validate().unwrap();
    refused(&DraftingProfile { length_decimals: 9, ..ok.clone() }, "8 decimals");
    refused(&DraftingProfile { angle_decimals: 9, ..ok.clone() }, "8 decimals");
    refused(&DraftingProfile { tolerance_decimals: u8::MAX, ..ok.clone() }, "8 decimals");
}

/// A profile gives as many decimals as the formatter takes, and no more: one cap for both
/// ([`MAX_DECIMALS`]), so no profile names a number of decimals that fails when a value is written.
#[test]
fn a_profile_gives_as_many_decimals_as_the_formatter_takes() {
    let most = DraftingProfile { length_decimals: MAX_DECIMALS, tolerance_decimals: MAX_DECIMALS, ..DraftingProfile::default() };
    most.validate().unwrap();
    assert_eq!(dimension(&most, 1), "40.00000000 ±0.05000000");
    refused(&DraftingProfile { length_decimals: MAX_DECIMALS + 1, ..DraftingProfile::default() }, "8 decimals");
    assert!(format_number(40.0, MAX_DECIMALS + 1, &NumberFormat::default()).is_err(), "the formatter's cap is the profile's");
}

fn random(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// Profiles as a file might hold them (each field replaced by something hostile in turn, or
/// several together): reading and checking never panics, and every profile that reads and
/// passes the check is saved and read back the same.
#[test]
fn hostile_profiles_never_panic() {
    let mut seed = 0x4896_d09d_1a2b_3c4d;
    let hostile = [
        json!(null),
        json!(-1),
        json!(255),
        json!(256),
        json!(1e300),
        json!(f64::MIN_POSITIVE),
        json!(""),
        json!("\u{0}"),
        json!("x".repeat(70)),
        json!([]),
        json!({}),
        json!({"marker": "semicolon"}),
        json!(true),
        json!(u64::MAX),
        json!("none"),
        json!({"by_decimals": {"unit": "mm", "linear": [{"decimals": 9, "deviation": -1}], "angle": null}}),
        json!({"by_range": {"unit": "mm", "ranges": [{"up_to": null, "deviation": 1}, {"up_to": 5, "deviation": 1}], "angle": 1e300}}),
        json!({"by_range": {"unit": "in", "ranges": [{"up_to": 4, "deviation": 0.1}], "angle": null}}),
    ];
    let fields = [
        "id",
        "version",
        "name",
        "edition",
        "number",
        "length_decimals",
        "angle_decimals",
        "tolerance_decimals",
        "repeat",
        "general_tolerance",
        "weld_symbols",
    ];
    let base = serde_json::to_value(DraftingProfile::default()).unwrap();
    let (mut read, mut accepted) = (0, 0);
    for _ in 0..20_000 {
        let mut v = base.clone();
        for _ in 0..1 + random(&mut seed) % 3 {
            let field = fields[(random(&mut seed) % fields.len() as u64) as usize];
            let value = if random(&mut seed).is_multiple_of(4) {
                Value::from(random(&mut seed) % 12)
            } else {
                hostile[(random(&mut seed) % hostile.len() as u64) as usize].clone()
            };
            if random(&mut seed).is_multiple_of(10) {
                v.as_object_mut().unwrap().remove(field);
            } else {
                v[field] = value;
            }
        }
        let Ok(p) = serde_json::from_value::<DraftingProfile>(v) else { continue };
        read += 1;
        if p.validate().is_ok() {
            accepted += 1;
            assert_eq!(serde_json::from_value::<DraftingProfile>(serde_json::to_value(&p).unwrap()).unwrap(), p);
            let _ = p.style(Kind::Length, "mm");
        }
    }
    assert!(read > 1_000 && accepted > 500, "read {read}, accepted {accepted}");
}

/// A profile's general tolerance is checked with it: a decimal-places block needs the trailing
/// zeros the ASME built-in leaves off (a range block doesn't), and a bad block is refused; each
/// block is saved and read back the same, a field this version doesn't know refused; the
/// built-ins have none. A built-in's copy given a block still matches the built-in.
#[test]
fn a_profiles_general_tolerance_is_checked_and_saved_with_it() {
    assert!(DraftingProfile::library().iter().all(|p| p.general_tolerance == GeneralTolerance::None));
    let parts = GeneralTolerance::ByDecimals {
        unit: "mm".into(),
        linear: vec![DecimalsRow { decimals: 0, deviation: 0.5 }, DecimalsRow { decimals: 1, deviation: 0.1 }],
        angle: Some(0.3_f64.to_radians()),
    };
    let fabrication = GeneralTolerance::ByRange {
        unit: "mm".into(),
        ranges: vec![RangeRow { up_to: Some(100.0), deviation: 1.0 }, RangeRow { up_to: None, deviation: 2.0 }],
        angle: None,
    };
    let house = DraftingProfile { id: "workshop".into(), name: "Workshop".into(), general_tolerance: parts.clone(), ..DraftingProfile::default() };
    house.validate().unwrap();
    refused(&DraftingProfile { general_tolerance: parts, ..profile("asme_y14_5") }, "trailing zeros");
    let asme_fabrication = DraftingProfile { general_tolerance: fabrication, ..profile("asme_y14_5") };
    asme_fabrication.validate().unwrap();
    // A template's own general tolerance is no change to the built-in it copies; a changed version still is.
    assert_eq!(asme_fabrication.differs_from_library(), None);
    assert_eq!(DraftingProfile { version: 0, ..asme_fabrication.clone() }.differs_from_library(), Some((0, 2)));
    let bad = GeneralTolerance::ByRange { unit: "deg".into(), ranges: vec![RangeRow { up_to: None, deviation: 1.0 }], angle: None };
    refused(&DraftingProfile { general_tolerance: bad, ..DraftingProfile::default() }, "length unit");
    for p in [house, asme_fabrication] {
        let saved = serde_json::to_value(&p).unwrap();
        assert_eq!(serde_json::from_value::<DraftingProfile>(saved.clone()).unwrap(), p);
        let mut newer = saved;
        let rows = newer["general_tolerance"].as_object_mut().and_then(|block| block.values_mut().next()).unwrap();
        rows.as_object_mut().unwrap().insert("note".into(), json!("by agreement"));
        assert!(serde_json::from_value::<DraftingProfile>(newer).is_err(), "{}", p.id);
    }
}

/// A profile saved before general tolerances existed (no `general_tolerance` field) still reads,
/// with none, so a drawing that kept such a copy opens unchanged.
#[test]
fn a_profile_saved_before_general_tolerances_reads_with_none() {
    for p in DraftingProfile::library() {
        let mut saved = serde_json::to_value(&p).unwrap();
        assert!(saved.get("general_tolerance").is_none(), "{} saves as before, with no general tolerance", p.id);
        saved.as_object_mut().unwrap().remove("general_tolerance");
        let read = serde_json::from_value::<DraftingProfile>(saved).unwrap();
        assert_eq!(read.general_tolerance, GeneralTolerance::None);
        assert_eq!(read, p, "{}", p.id);
    }
}

/// A profile names the standard its weld symbols follow, and a copy keeps it under any id (#40775).
/// One saved without it (0.73.0 saved none) takes what that release drew by the id alone, a copy of
/// the ASME profile under another id included, and is no change to the built-in it copies.
#[test]
fn a_profile_names_its_weld_symbols_and_one_saved_without_them_goes_by_its_id() {
    let read = |saved: Value| serde_json::from_value::<DraftingProfile>(saved);
    for p in DraftingProfile::library() {
        let (own, word) = if p.id == "asme_y14_5" { (WeldSymbols::AwsA2_4, "aws_a2_4") } else { (WeldSymbols::Iso2553, "iso2553") };
        assert_eq!(p.weld_symbols, own, "{}", p.id);
        let mut copy = serde_json::to_value(&p).unwrap();
        assert_eq!(copy["weld_symbols"], word, "{}", p.id);
        copy["id"] = json!("shop");
        assert_eq!(read(copy).unwrap(), DraftingProfile { id: "shop".into(), ..p.clone() });

        let mut old = serde_json::to_value(&p).unwrap();
        old.as_object_mut().unwrap().remove("weld_symbols");
        let opened = read(old.clone()).unwrap();
        assert_eq!((opened.differs_from_library(), &opened), (None, &p));
        old["id"] = json!("shop");
        assert_eq!(read(old).unwrap().weld_symbols, WeldSymbols::Iso2553, "{} under another id", p.id);
    }
    // The field decides, not the id: ISO 2553 under the ASME profile's id is saved and read back.
    let iso = DraftingProfile { weld_symbols: WeldSymbols::Iso2553, ..profile("asme_y14_5") };
    assert_eq!(read(serde_json::to_value(&iso).unwrap()).unwrap(), iso);
    assert_eq!(iso.differs_from_library(), Some((2, 2)));
    for bad in [json!(null), json!("jis_z_3021"), json!("iso2553_2019_a"), json!(2)] {
        let mut hostile = serde_json::to_value(&iso).unwrap();
        hostile["weld_symbols"] = bad.clone();
        assert!(read(hostile).is_err(), "{bad}");
    }
}
