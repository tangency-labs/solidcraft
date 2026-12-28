//! Made-up certificates against a weld, their days, and hostile ones refused.

use super::*;
use crate::weld_cover::worst;
use crate::weld_procedure::Limits;

/// A made-up certificate: MAG fillets in PA and PB, 3 mm and over, to the end of January 2028.
fn made_up() -> WelderCertificate {
    WelderCertificate {
        welder_id: "W-07".into(),
        certificate_no: "C-1".into(),
        cover: Cover {
            processes: vec!["135".into()],
            weld_kinds: vec!["fillet".into()],
            positions: vec!["PA".into(), "PB".into()],
            thickness_mm: Some(Limits { min: Some(3.0), max: None }),
            ..Default::default()
        },
        valid_until: Some("2028-01-31".into()),
        ..Default::default()
    }
}

#[test]
fn a_weld_is_compared_with_a_certificate_point_by_point() {
    let certificate = made_up();
    certificate.validate().unwrap();
    let weld = WeldSettings { weld_type: "fillet".into(), process: Some("135".into()), position: Some("PB".into()), ..Default::default() };
    let parts = [Part { name: "Base".into(), thickness_mm: Some(8.0), ..Default::default() }];
    let on = |points: &[Point]| points.iter().map(|p| p.on).collect::<Vec<_>>();
    // the part has no material, and the certificate says nothing of one
    let points = certificate.compare(&weld, &parts);
    assert_eq!((on(&points), worst(&points)), (vec!["processes", "weld_kinds", "positions", "thickness_mm"], Fit::Fits));
    let grouped = WelderCertificate { cover: Cover { material_group: Some("1.1".into()), ..certificate.cover.clone() }, ..certificate.clone() };
    assert_eq!(worst(&grouped.compare(&weld, &parts)), Fit::NotChecked);
    // what a weld does not hold is named, never passed over
    let more = WelderCertificate { backing: Some("with backing".into()), multiple_electrodes: Some(false), ..certificate.clone() };
    let points = more.compare(&weld, &parts);
    assert_eq!((&on(&points)[4..], worst(&points)), (&["backing", "multiple_electrodes"][..], Fit::NotChecked));
    let other = WeldSettings { position: Some("PF".into()), ..weld };
    assert_eq!(worst(&more.compare(&other, &parts)), Fit::Outside);
}

/// ISO 9606-1:2012 5.3 and Table 7: a test on a pipe of 114.3 covers from 57.15 mm and plates, one on a plate from 500 mm
/// and plates, one on a pipe of 20 covers 20 to 40 mm and no plates.
#[test]
fn a_range_of_pipes_that_covers_plates_is_no_open_point_between_plates_w72() {
    let weld = WeldSettings { weld_type: "fillet".into(), process: Some("135".into()), position: Some("PB".into()), ..Default::default() };
    let part = |plate: bool, across: Option<f64>| Part {
        name: "Base".into(),
        thickness_mm: Some(8.0),
        outside_diameter_mm: across,
        plate,
        ..Default::default()
    };
    let of = |standard: &str, min: f64, max: Option<f64>, parts: &[Part]| {
        let cover = Cover { outside_diameter_mm: Some(Limits { min: Some(min), max }), ..made_up().cover };
        worst(&WelderCertificate { standard: Some(standard.into()), cover, ..made_up() }.compare(&weld, parts))
    };
    let (plate, unknown, pipe) = (part(true, None), part(false, None), part(false, Some(48.3)));
    for min in [57.15, 500.0] {
        assert_eq!(of("EN ISO 9606-1", min, None, &[plate.clone(), plate.clone()]), Fit::Fits, "from {min}");
        assert_eq!(of("ISO 9606-1", min, None, &[plate.clone(), unknown.clone()]), Fit::NotChecked, "a hollow section");
        assert_eq!(of("ISO 9606-1", min, None, &[plate.clone(), pipe.clone()]), Fit::Outside, "48.3 is under {min}");
    }
    assert_eq!(of("ISO 9606-1", 20.0, Some(40.0), std::slice::from_ref(&plate)), Fit::NotChecked, "covers no plates");
    assert_eq!(of("AWS D1.1", 57.15, None, std::slice::from_ref(&plate)), Fit::NotChecked, "another standard's rule is not known");
}

/// ISO 9606-1:2012 Tables 2 and 3: FM1 covers FM1 and FM2 (ISO 14341, ISO 16834), FM5 (ISO 14343) not; FM4 covers FM3 too, so
/// ISO 21952 whichever it is, FM3 only one of the two. A filler named otherwise, and another standard's group, tell nothing.
#[test]
fn a_filler_s_standard_is_compared_with_the_certificate_s_group_w72() {
    let of = |standard: &str, groups: &str, filler: Option<&str>| {
        let certificate = WelderCertificate { standard: Some(standard.into()), filler_group: Some(groups.into()), ..made_up() };
        let weld = WeldSettings { filler: filler.map(str::to_owned), ..Default::default() };
        let points = certificate.compare(&weld, &[]);
        points.into_iter().find(|point| point.on == "filler_group").map(|point| point.fit).unwrap()
    };
    for (groups, filler, fit) in [
        ("FM1, FM2", "ISO 14341-A G 3Si1", Fit::Fits),
        ("FM1", "EN ISO 16834-A G Mn3Ni1Mo", Fit::Fits),
        ("FM1, FM2", "ISO 14343-A G 19 12 3 L Si", Fit::Outside),
        ("FM5, FM6", "ISO 14341-A G 3Si1", Fit::Outside),
        ("FM4", "ISO 21952-A G CrMo1Si", Fit::Fits),
        ("FM3", "ISO 21952-A G CrMo1Si", Fit::NotChecked),
        ("FM1", "ER70S-6", Fit::NotChecked),
        // (H65: the group written behind it; one its standard has not tells nothing)
        ("FM1", "ER70S-6 FM1", Fit::Fits),
        ("FM5", "ER70S-6 (FM1)", Fit::Outside),
        ("FM3", "ISO 21952-A G CrMo1Si FM3", Fit::Fits),
        ("FM3", "ISO 21952-A G CrMo5Si, FM4", Fit::Outside),
        ("FM1", "ISO 14341-A G 3Si1 FM5", Fit::NotChecked),
        ("F4", "ISO 2560-A E 42 4 B 32 H5", Fit::NotChecked),
    ] {
        assert_eq!(of("EN ISO 9606-1", groups, Some(filler)), fit, "{groups}: {filler}");
    }
    assert_eq!(of("EN ISO 9606-1", "FM1", None), Fit::NotChecked, "the weld names none");
    assert_eq!(of("AWS D1.1", "FM1", Some("ISO 14341-A G 3Si1")), Fit::NotChecked);
}

/// ISO 9606-1:2012 Table 11: no backing covers all but an insert; material backing covers itself and both sides; gas
/// backing not flux or none, so a weld that names no backing stays open. None of it for a fillet weld or another standard.
#[test]
fn a_butt_weld_s_backing_is_compared_with_the_certificate_s_w72() {
    let of = |standard: &str, backing: &str, change: &dyn Fn(&mut WeldSettings)| {
        let certificate = WelderCertificate { standard: Some(standard.into()), backing: Some(backing.into()), ..made_up() };
        let mut weld = WeldSettings { weld_type: "butt".into(), root: "as_welded".into(), ..Default::default() };
        change(&mut weld);
        certificate.compare(&weld, &[]).into_iter().find(|point| point.on == "backing").map(|point| point.fit)
    };
    let (plain, strip) = (|_: &mut WeldSettings| {}, |w: &mut WeldSettings| w.root = "backing_permanent".into());
    let (both, insert) = (|w: &mut WeldSettings| w.both_sides = true, |w: &mut WeldSettings| w.root_insert = Some("consumable".into()));
    let changes: [&dyn Fn(&mut WeldSettings); 4] = [&plain, &strip, &both, &insert];
    let iso = |backing: &str| changes.map(|change| of("ISO 9606-1", backing, change).unwrap());
    let (fits, outside, open) = (Fit::Fits, Fit::Outside, Fit::NotChecked);
    assert_eq!(iso("ss nb"), [fits, fits, fits, outside]);
    assert_eq!(iso("ss nb, ss mb, bs, ss gb, ss fb"), [fits, fits, fits, outside], "the proposed range is the same");
    assert_eq!(iso("ss mb"), [outside, fits, fits, outside]);
    assert_eq!(iso("ss gb"), [open, fits, fits, outside]);
    assert_eq!(iso("ci"), [outside, fits, fits, fits]);
    assert_eq!(iso("with a strip"), [open; 4]);
    assert_eq!(of("AWS D1.1", "ss nb", &plain), Some(open));
    assert_eq!(of("ISO 9606-1", "ss nb", &|w| w.weld_type = "fillet".into()), None);
}

/// ISO 9606-1:2012 Tables 4 and 5, by the filler's designation: rutile (RR) and basic (B) electrodes, `18` of ISO 2560-B
/// basic, `11` cellulosic; solid and metal cored wires cover each other, a rutile core (P) neither. In a root with no backing
/// only the one tested counts (b). Table 12: one layer covers one.
#[test]
fn a_filler_s_covering_and_a_fillet_s_layers_are_compared_h104() {
    let of = |change: &dyn Fn(&mut WelderCertificate, &mut WeldSettings), on: &str| {
        let mut certificate = WelderCertificate { standard: Some("ISO 9606-1".into()), ..made_up() };
        let mut weld = WeldSettings { weld_type: "fillet".into(), root: "as_welded".into(), ..Default::default() };
        change(&mut certificate, &mut weld);
        certificate.compare(&weld, &[]).into_iter().find(|point| point.on == on).map(|point| point.fit)
    };
    let (fits, outside, open) = (Some(Fit::Fits), Some(Fit::Outside), Some(Fit::NotChecked));
    let rutile = "A, RA, RB, RC, RR, R";
    let all = "A, RA, RB, RC, RR, R, B";
    for (types, process, filler, kind, fit) in [
        (rutile, "111", "ISO 2560-A E 42 0 RR 12", "fillet", fits),
        (rutile, "111", "ISO 2560-A E 42 4 B 32 H5", "fillet", outside),
        (all, "111", "EN ISO 2560-A E 46 3 1Ni B 54", "fillet", fits),
        (all, "111", "ISO 2560-B E4918", "fillet", fits),
        (all, "111", "ISO 2560-B E4311", "fillet", outside),
        (all, "111", "ISO 2560-A E 42 0 RR 12", "butt", open),
        ("C", "111", "ISO 2560-A E 38 3 C 21", "butt", fits),
        ("S, M", "135", "ISO 14341-A G 3Si1", "fillet", fits),
        ("S, M", "138", "ISO 17632-A T 46 6 M M 1 H5", "fillet", fits),
        ("S, M", "136", "ISO 17632-A T 46 3 P M 1 H5", "fillet", outside),
        ("B, R, P, V, W, Y, Z", "136", "ISO 17632-A T 42 Z 1Ni P M 1", "fillet", fits),
        ("S, M", "135", "ER70S-6", "fillet", open),
        ("solid wire", "135", "ISO 14341-A G 3Si1", "fillet", open),
    ] {
        let change = |c: &mut WelderCertificate, w: &mut WeldSettings| {
            c.filler_types = Some(types.into());
            (w.weld_type, w.process, w.filler) = (kind.into(), Some(process.into()), Some(filler.into()));
        };
        assert_eq!(of(&change, "filler_types"), fit, "{types}: {filler}, {kind}");
    }
    let layers = |text: &str, passes: &[u32], kind: &str| {
        of(&|c, w| (c.layers, w.passes, w.weld_type) = (Some(text.into()), passes.to_vec(), kind.into()), "layers")
    };
    assert_eq!([layers("sl", &[1], "fillet"), layers("sl", &[1, 2], "fillet"), layers("sl", &[], "fillet")], [fits, outside, open]);
    assert_eq!([layers("sl, ml", &[1, 2], "fillet"), layers("sl, ml", &[], "fillet"), layers("sl", &[1, 2], "butt")], [fits, fits, None]);
}

/// One certificate over a butt weld in PF, 3 to 20 mm, and the fillet welds of its supplementary test piece, PA, PB and PF from
/// 3 mm: each weld against its own range, a T with a butt weld and a fillet behind it against both. A fillet in PC is outside by
/// its position, not by its type.
#[test]
fn a_weld_is_compared_with_the_range_that_fits_it_h104() {
    let cover = |kind: &str, positions: &[&str], max: Option<f64>| Cover {
        weld_kinds: vec![kind.into()],
        positions: positions.iter().map(|own| (*own).to_owned()).collect(),
        thickness_mm: Some(Limits { min: Some(3.0), max }),
        ..made_up().cover
    };
    let certificate = WelderCertificate {
        standard: Some("ISO 9606-1".into()),
        cover: cover("butt", &["PA", "PF"], Some(20.0)),
        more: vec![FurtherRange { cover: cover("fillet", &["PA", "PB", "PF"], None), ..Default::default() }],
        ..made_up()
    };
    certificate.validate().unwrap();
    let parts = |mm: f64| [Part { name: "Base".into(), thickness_mm: Some(mm), plate: true, ..Default::default() }];
    let weld = |kind: &str, position: &str| WeldSettings {
        weld_type: kind.into(),
        process: Some("135".into()),
        position: Some(position.into()),
        ..Default::default()
    };
    assert_eq!(worst(&certificate.compare(&weld("fillet", "PB"), &parts(30.0))), Fit::Fits);
    assert_eq!(worst(&certificate.compare(&weld("butt", "PB"), &parts(10.0))), Fit::Outside);
    assert_eq!(worst(&certificate.compare(&weld("butt", "PF"), &parts(10.0))), Fit::Fits);
    assert_eq!(worst(&certificate.compare(&weld("butt", "PF"), &parts(30.0))), Fit::Outside);
    let points = certificate.compare(&weld("fillet", "PC"), &parts(10.0));
    let outside: Vec<&str> = points.iter().filter(|point| point.fit == Fit::Outside).map(|point| point.on).collect();
    assert_eq!(outside, ["positions"]);

    let mut wrong = certificate;
    wrong.more[0].cover.positions = vec!["PX".into()];
    assert!(wrong.validate().is_err(), "a further range is checked too");
}

#[test]
fn a_certificate_is_valid_on_its_last_day_and_not_after() {
    let certificate = made_up();
    let on = ["2027-12-31", "2028-01-31", "2028-02-01"].map(|day| certificate.expired(day));
    assert_eq!(on, [false, false, true]);
    assert!(!WelderCertificate { valid_until: None, ..certificate }.expired("2999-12-31"), "no end given");
    // leap years: every fourth, not 2100, but 2000
    for day in ["2028-02-29", "2000-02-29", "2026-12-31", "2026-04-30"] {
        assert!(day_valid(day), "{day}");
    }
    for day in ["2026-02-29", "2100-02-29", "2026-04-31", "2026-13-01", "2026-00-10", "2026-1-1", "31.01.2028", ""] {
        assert!(!day_valid(day), "{day}");
    }
}

#[test]
fn hostile_certificates_are_refused() {
    type Change = fn(&mut WelderCertificate);
    let wrong: [(&str, Change); 7] = [
        ("no welder", |c| c.welder_id.clear()),
        ("no number", |c| c.certificate_no = " ".into()),
        ("65 bytes", |c| c.certificate_no = "x".repeat(65)),
        ("two lines", |c| c.name = Some("a\nb".into())),
        ("no day", |c| c.valid_until = Some("2028-02-30".into())),
        ("no process", |c| c.cover.processes = vec!["MAG".into()]),
        ("min over max", |c| c.cover.thickness_mm = Some(Limits { min: Some(10.0), max: Some(3.0) })),
    ];
    for (what, change) in wrong {
        let mut certificate = made_up();
        change(&mut certificate);
        assert!(certificate.validate().is_err(), "{what}");
    }
}
