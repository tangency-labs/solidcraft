use super::*;
use crate::symbol_drawing::{Contour, Drawing, Intermittent, Size, Style, Weld, WeldSide};
use crate::weld::{SYMBOL_STANDARDS, WeldSettings};
use cad_values::Seg2;
use solidcraft_geom::paper::Item;

/// All a drawing's numbers in one: each times its place in the drawing, added up. Another line, letter
/// or order gives another sum.
fn sum(d: &Drawing) -> f64 {
    let mut all = vec![d.reference_length_mm];
    for item in &d.items {
        let path = match item {
            Item::Stroke { path, closed, width_mm, pattern, .. } => {
                all.extend([1.0, f64::from(u8::from(*closed)), *width_mm]);
                if let Some(dashes) = pattern {
                    all.extend(&dashes.lengths_mm);
                    all.push(dashes.phase_mm);
                }
                path
            }
            Item::Fill { region } => {
                all.push(2.0);
                &region.outer.segs
            }
            _ => panic!("a symbol draws lines and fills"),
        };
        for seg in path {
            match seg {
                Seg2::Line { a, b } => all.extend([a.x, a.y, b.x, b.y]),
                Seg2::Arc { center, radius, start, sweep } => all.extend([center.x, center.y, *radius, *start, *sweep]),
                _ => panic!("a symbol's lines are straight or round"),
            }
        }
    }
    for t in &d.text {
        let letters: u32 = t.text.chars().map(u32::from).sum();
        all.extend([t.baseline.x, t.baseline.y, t.height_mm, t.width_mm, f64::from(letters)]);
    }
    all.iter().enumerate().map(|(at, v)| (at + 1) as f64 * v).sum()
}

fn side(kind: Kind, size: Option<Size>, length_mm: Option<f64>) -> WeldSide {
    WeldSide { kind, size, groove_depth_mm: None, length_mm, intermittent: None, contour: None, gap_mm: None, angle_deg: None, fillet: None }
}

/// Every kind of weld, and every way of writing one, is drawn in ISO 2553 A and B and in AWS A2.4 as
/// before the standards were rows of a table. The sums are of the drawings of that code, worked out
/// apart from it; each letter is 0.6 of its height wide.
#[test]
fn the_three_standards_draw_every_weld_as_before_they_were_rows() {
    use Kind::*;
    let mut notes = Vec::new();
    for (kind, before) in [
        (Fillet, [155282.916585, 142921.710866, 108201.264503]),
        (SquareButt, [131372.318147, 122438.607526, 116722.378581]),
        (SingleVButt, [125354.791104, 115714.005455, 113345.709020]),
        (SingleBevelButt, [124927.791104, 115396.380455, 109318.209020]),
        (VBroadRootButt, [142624.391344, 134253.583791, 129428.622417]),
        (BevelBroadRootButt, [131285.609745, 122638.103460, 116636.998051]),
        (SingleUButt, [155206.720531, 147820.030718, 144165.478828]),
        (SingleJButt, [143091.294655, 135175.008431, 130227.994517]),
        (FlareVButt, [139152.426201, 129261.685262, 123760.037329]),
        (FlareBevelButt, [134623.535325, 124985.036099, 119134.135161]),
        (Edge, [153162.755559, 145297.293974, 126197.564078]),
        (Plug, [133999.403449, 124910.567707, 107671.051768]),
        (Spot, [117056.027940, 107467.854334, 90196.932353]),
        (ResistanceSpot, [107159.854334, 107159.854334, 90116.932353]),
        (Seam, [151855.876754, 143612.651463, 124344.321567]),
        (ResistanceSeam, [142898.651463, 142898.651463, 123894.321567]),
        (Stake, [135426.713449, 126610.827707, 124344.321567]),
        (Stud, [151825.176249, 143581.950958, 124300.463703]),
        (Surfacing, [137471.637303, 127658.769335, 109836.421403]),
        (BackingRun, [103795.605856, 95289.376922, 79666.154941]),
        (BackingStrip, [132395.044655, 124487.758431, 107804.394517]),
    ] {
        let size = match kind {
            Fillet => Some(Size::Leg(5.0)),
            _ if kind.is_butt() => Some(Size::ButtPenetration(4.0)),
            BackingRun | BackingStrip => None,
            _ => Some(Size::Nominal(6.0)),
        };
        // on both sides, with every mark there is: a convex face, toes blended behind, circle, flag, tail
        let arrow = WeldSide { contour: Some(Contour::Convex), ..side(kind, size, Some(50.0)) };
        let other = WeldSide { contour: Some(Contour::ToesBlended), ..side(kind, None, None) };
        let note = Weld { arrow_side: Some(arrow), other_side: Some(other), all_round: true, field: true, tail: Some("135/WPS 7".into()) };
        notes.push((kind.name(), note, before));
    }
    let row = |count, pitch_mm, staggered| Some(Intermittent { count, pitch_mm, staggered });
    let fillet = |size| side(Fillet, Some(size), Some(50.0));
    let short = |leg| WeldSide { intermittent: row(Some(3), 40.0, true), ..side(Fillet, Some(Size::Leg(leg)), Some(10.0)) };
    let groove = |angle| WeldSide { contour: Some(Contour::Flush), gap_mm: Some(2.0), angle_deg: Some(angle), ..side(SingleVButt, None, None) };
    let throat = WeldSide { intermittent: row(Some(3), 100.0, false), contour: Some(Contour::Concave), ..fillet(Size::Throat(5.0)) };
    let total = Size::DeepPenetrationThroat { total_mm: 8.0, nominal_mm: 5.0 };
    let deep = WeldSide { intermittent: row(None, 100.0, false), contour: Some(Contour::Flush), ..fillet(total) };
    let legs = fillet(Size::UnequalLegs { first_mm: 6.0, second_mm: 8.0 });
    let spots = WeldSide { intermittent: row(Some(5), 25.0, false), ..side(Spot, Some(Size::Nominal(6.0)), None) };
    for (name, arrow_side, other_side, before) in [
        ("throat", Some(throat), None, [44648.099429, 33652.705926, 22038.084606]),
        ("deep", None, Some(deep), [39993.980037, 31836.391309, 23022.748298]),
        ("legs", Some(legs), Some(fillet(Size::Leg(5.0))), [944648.650000, 766502.050000, 42810.550000]),
        ("spots", Some(spots), None, [14560.887818, 9620.655965, 9606.455965]),
        ("staggered", Some(short(5.0)), Some(short(5.0)), [124431.675000, 124431.675000, 40647.250000]),
        ("staggered, two sizes", Some(short(5.0)), Some(short(4.0)), [143633.475000, 124363.675000, 40594.250000]),
        ("groove", Some(groove(50.0)), Some(groove(60.0)), [48033.105238, 40739.448473, 42497.700641]),
    ] {
        notes.push((name, Weld { arrow_side, other_side, all_round: false, field: false, tail: None }, before));
    }
    let tail = ["135".to_owned(), "WPS 7".to_owned()];
    for (name, note, before) in notes {
        for (standard, before) in STANDARDS.iter().zip(before) {
            let c = standard.convention;
            let measure = |text: &str, height: f64| text.chars().count() as f64 * height * 0.6;
            let drawn = note.shown(c, 1.0).draw_tail_lines(c, Style::default(), &tail, |v| Ok((v.to_string(), v)), measure).unwrap();
            let now = sum(&drawn);
            assert!((now - before).abs() < 1e-5, "{name} in {}: {now}, before {before}: {drawn:?}", standard.name);
        }
    }
}

/// Where the table says an edge weld's sign is open on top it is three lines standing on the reference line,
/// 1.05 apart and 3.5 high; every other sign is as it is elsewhere.
#[test]
fn an_edge_sign_open_on_top_is_three_lines() {
    let mut items = Vec::new();
    crate::symbol_drawing::open_edge(&mut items, Kind::Edge, 10.0, 0.0, 2.1, -3.5, 0.35);
    let mut lines = Vec::new();
    for item in &items {
        let Item::Stroke { path, .. } = item else { panic!("{item:?}") };
        for seg in path {
            let Seg2::Line { a, b } = seg else { panic!("{seg:?}") };
            lines.push([a.x, a.y, b.x, b.y]);
        }
    }
    let want = [[10.0, 0.0, 10.0, -3.5], [11.05, 0.0, 11.05, -3.5], [12.1, 0.0, 12.1, -3.5]];
    assert!(lines.len() == 3 && lines.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9), "{lines:?}");
    items.clear();
    crate::symbol_drawing::open_edge(&mut items, Kind::Plug, 10.0, 0.0, 4.2, -2.1, 0.35);
    assert_eq!(items.len(), 1, "a plug's outline");
}

/// A standard is found by its saved name alone, and one that is not known is an error in each place
/// that asks: it was drawn as ISO 2553 A.
#[test]
fn an_unknown_standard_is_an_error_not_iso() {
    for standard in STANDARDS {
        assert_eq!(Convention::named(standard.name), Ok(standard.convention));
        assert_eq!(standard.convention.standard().name, standard.name);
        assert_eq!(standard.dashed.is_some(), standard.convention.identification().is_some(), "{}", standard.name);
    }
    // the names saved in designs, in the order of the lists
    assert_eq!(SYMBOL_STANDARDS, ["iso2553_2019_a", "iso2553_2019_b", "aws_a2_4_2020", "jis_z_3021_2016", "gb_t_324_2008", "gost_2_312_72"]);
    for name in ["", "iso", "ISO2553_2019_A", "aws", "aws_a2_4_2012", "not_a_standard"] {
        assert!(Convention::named(name).is_err(), "{name}");
        let s = WeldSettings { weld_type: "fillet".into(), size: [("a".to_owned(), 3.0)].into(), symbol_standard: name.into(), ..Default::default() };
        assert!(s.validate().is_err() && s.convention().is_err() && s.symbol().is_err(), "{name}");
        // (a design that holds it opens, and its bead is built)
        assert!(s.as_known().validate().is_ok() && s.unknown_standard().is_some(), "{name}");
    }
}
