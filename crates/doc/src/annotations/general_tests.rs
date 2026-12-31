use serde_json::{Value, json};
use solidcraft_geom::gdt::{Characteristic, DatumReference, Standard, Zone, ZoneShape};

use super::super::{Annotations, ModelControls, ModelDatum, PlaneSource};
use super::*;
use crate::drawing::gdt::Attention;
use crate::tolerance::RangeRow;

const DEGREE: f64 = std::f64::consts::PI / 180.0;

/// The table of the issue's design proposal, in `unit`: up to 6 ±0.1, up to 30 ±0.2, over 30 ±0.3.
fn table(unit: &str) -> GeneralTolerance {
    let row = |up_to, deviation| RangeRow { up_to, deviation };
    GeneralTolerance::ByRange { unit: unit.into(), ranges: vec![row(Some(6.0), 0.1), row(Some(30.0), 0.2), row(None, 0.3)], angle: Some(DEGREE) }
}

fn general(applies_to: &[Covers]) -> GeneralSpecification {
    GeneralSpecification {
        id: 31,
        component: 0,
        standard: None,
        sizes: Some(table("mm")),
        applies_to: applies_to.to_vec(),
        surface: None,
        text: "company standard 4711".into(),
    }
}

const ALL: [Covers; 3] = [Covers::Sizes, Covers::Distances, Covers::Angles];

fn length(covers: Covers, nominal: f64) -> Measured {
    Measured { nominal: Some(nominal), covers: Some(covers), role: Role::Normal, toleranced: false }
}

fn face(body: &str, name: &str) -> ModelFace {
    ModelFace { body: body.into(), origin_feature: 1, name: name.into(), path: Vec::new() }
}

fn profile(datums: &[&str], except: Vec<ModelFace>) -> GeneralSurface {
    GeneralSurface {
        zone: Zone { value_mm: 0.4, shape: ZoneShape::Width, material: None, projected_height_mm: None },
        datums: datums.iter().map(|d| DatumReference { identifier: (*d).into(), material: None }).collect(),
        except,
    }
}

#[test]
fn a_dimension_takes_the_range_its_length_is_in_and_keeps_a_tolerance_of_its_own() {
    let general = general(&ALL);
    general.validate().unwrap();
    // The proposal's own numbers: 30 mm is the end of the second range, 31 is over it.
    assert_eq!(general.dimension(&length(Covers::Sizes, 30.0)), Applies::General(0.2));
    assert_eq!(general.dimension(&length(Covers::Sizes, 31.0)), Applies::General(0.3));
    let own = |nominal| Measured { toleranced: true, ..length(Covers::Sizes, nominal) };
    assert_eq!(general.dimension(&own(30.0)), Applies::Own);
    assert_eq!(general.dimension(&own(31.0)), Applies::Own);
    // The ends: each belongs to the range below it, and a millionth of a millimetre over is the next.
    for (nominal, deviation) in [(0.0, 0.1), (6.0, 0.1), (6.000001, 0.2), (30.000001, 0.3), (-30.0, 0.2), (1e6, 0.3)] {
        assert_eq!(general.dimension(&length(Covers::Distances, nominal)), Applies::General(deviation), "{nominal}");
    }
    assert_eq!(general.dimension(&length(Covers::Angles, 0.5)), Applies::General(DEGREE));
    // Neither an exact nor an auxiliary dimension takes one.
    assert_eq!(general.dimension(&Measured { role: Role::Exact, ..length(Covers::Sizes, 30.0) }), Applies::Exact);
    assert_eq!(general.dimension(&Measured { role: Role::Auxiliary, ..length(Covers::Sizes, 30.0) }), Applies::Auxiliary);
    // One that isn't measured has no length to look up.
    assert_eq!(general.dimension(&Measured { nominal: None, ..length(Covers::Sizes, 0.0) }), Applies::Unchecked(Unknown::NotMeasured));
    assert_eq!(general.dimension(&length(Covers::Sizes, f64::NAN)), Applies::Unchecked(Unknown::NotMeasured));
}

#[test]
fn a_size_and_a_distance_of_the_same_length_differ_in_what_they_take() {
    let sizes = general(&[Covers::Sizes]);
    assert_eq!(sizes.dimension(&length(Covers::Sizes, 30.0)), Applies::General(0.2));
    assert_eq!(sizes.dimension(&length(Covers::Distances, 30.0)), Applies::Nothing(NotCovered::NotChosen(Covers::Distances)));
    assert_eq!(sizes.dimension(&length(Covers::Angles, 0.5)), Applies::Nothing(NotCovered::NotChosen(Covers::Angles)));
    // A length that can't be told to be either is said to be unchecked, unless both take the same.
    let unknown = Measured { covers: None, ..length(Covers::Sizes, 30.0) };
    assert_eq!(sizes.dimension(&unknown), Applies::Unchecked(Unknown::SizeOrDistance));
    assert_eq!(general(&[Covers::Distances]).dimension(&unknown), Applies::Unchecked(Unknown::SizeOrDistance));
    assert_eq!(general(&ALL).dimension(&unknown), Applies::General(0.2));
    assert_eq!(general(&[Covers::Angles]).dimension(&unknown), Applies::Nothing(NotCovered::NotChosen(Covers::Sizes)));
}

#[test]
fn a_range_is_found_at_its_end_in_inches_and_in_mixed_units() {
    let mut general = general(&[Covers::Sizes]);
    general.sizes = Some(table("in"));
    // 6 in is 152.4 mm. A length typed in inches and kept in millimetres is still at the end.
    for (nominal, deviation) in [(6.0 * 25.4, 0.1), (152.4, 0.1), (152.401, 0.2), (30.0 * 25.4, 0.2), (762.001, 0.3)] {
        assert_eq!(general.dimension(&length(Covers::Sizes, nominal)), Applies::General(deviation), "{nominal}");
    }
    // A table in millimetres in a design in inches: 30 mm typed as 1.1811023622047243 in.
    general.sizes = Some(table("mm"));
    let typed = 1.181_102_362_204_724_3 * 25.4;
    assert_eq!(general.dimension(&length(Covers::Sizes, typed)), Applies::General(0.2));
    assert_eq!(general.dimension(&length(Covers::Sizes, 1.1812 * 25.4)), Applies::General(0.3));
}

#[test]
fn an_edition_limits_what_is_covered() {
    for edition in [Edition::Iso2768Of2026, Edition::Iso22081Of2021] {
        let refused = GeneralSpecification { standard: Some(edition), ..general(&ALL) }.validate().unwrap_err().to_string();
        assert!(refused.contains(edition.name()) && refused.contains("distances"), "{refused}");
        GeneralSpecification { standard: Some(edition), ..general(&[Covers::Sizes, Covers::Angles]) }.validate().unwrap();
    }
    GeneralSpecification { standard: Some(Edition::Iso2768Part1Of1989), ..general(&ALL) }.validate().unwrap();
    // ISO 2768:2026 is for linear sizes from 0.5 mm to 4000 mm, both included.
    let new = GeneralSpecification { standard: Some(Edition::Iso2768Of2026), ..general(&[Covers::Sizes]) };
    for (nominal, inside) in [(0.499, false), (0.5, true), (4000.0, true), (4000.001, false)] {
        let applies = new.dimension(&length(Covers::Sizes, nominal));
        let outside = Applies::Nothing(NotCovered::OutsideStandard(nominal, Edition::Iso2768Of2026));
        assert_eq!(matches!(applies, Applies::General(_)), inside, "{nominal}: {applies:?}");
        assert!(inside || applies == outside, "{nominal}: {applies:?}");
    }
}

#[test]
fn a_text_is_no_table_and_a_component_without_a_general_tolerance_has_none() {
    let text = GeneralSpecification { sizes: None, applies_to: Vec::new(), text: "ISO 2768-mK".into(), ..general(&[]) };
    text.validate().unwrap();
    assert_eq!(text.dimension(&length(Covers::Sizes, 30.0)), Applies::Nothing(NotCovered::NoTable));
    let annotations = Annotations { general: vec![text], ..Annotations::default() };
    let own = Measured { toleranced: true, ..length(Covers::Sizes, 30.0) };
    assert_eq!(annotations.dimension_tolerance(4, &own), Applies::Own);
    assert_eq!(annotations.dimension_tolerance(4, &length(Covers::Sizes, 30.0)), Applies::Nothing(NotCovered::NoGeneral));
    assert_eq!(annotations.dimension_tolerance(0, &length(Covers::Sizes, 30.0)), Applies::Nothing(NotCovered::NoTable));
}

#[test]
fn the_saved_form_is_the_one_documented_and_an_older_design_gets_none() {
    let saved = json!({"general": [{
        "id": 31, "component": 0,
        "sizes": {"by_range": {"unit": "mm", "angle": 0.0174533, "ranges": [
            {"up_to": 6.0, "deviation": 0.1}, {"up_to": 30.0, "deviation": 0.2}, {"up_to": null, "deviation": 0.3}]}},
        "applies_to": ["sizes", "distances", "angles"],
        "text": "company standard 4711"}]});
    let read: Annotations = serde_json::from_value(saved.clone()).unwrap();
    read.validate().unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), saved);
    let mut doc = Document::new("Plate");
    doc.annotations = read;
    doc.annotations.general[0].surface = Some(profile(&["A"], vec![face("Plate", "F1:top")]));
    let back: Document = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    assert_eq!(back.annotations, doc.annotations);
    assert!(back.next_item_id().unwrap() > 31);
    // A design from before has no general tolerance, and saving it writes none.
    let old: Document = serde_json::from_str(&serde_json::to_string(&Document::new("Old")).unwrap()).unwrap();
    assert!(old.annotations.general.is_empty());
    assert_eq!(serde_json::to_value(&old).unwrap()["annotations"].get("general"), None);
}

#[test]
fn a_damaged_general_tolerance_is_refused() {
    let good = general(&ALL);
    let refused = |change: &dyn Fn(&mut GeneralSpecification)| {
        let mut bad = good.clone();
        change(&mut bad);
        assert!(bad.validate().is_err(), "{bad:?}");
    };
    refused(&|g| g.applies_to = vec![Covers::Angles, Covers::Sizes]);
    refused(&|g| g.applies_to = vec![Covers::Sizes, Covers::Sizes]);
    refused(&|g| g.applies_to.clear());
    refused(&|g| g.sizes = None);
    refused(&|g| g.sizes = Some(GeneralTolerance::None));
    refused(&|g| g.sizes = Some(GeneralTolerance::ByDecimals { unit: "mm".into(), linear: Vec::new(), angle: None }));
    refused(&|g| {
        g.sizes = Some(GeneralTolerance::ByRange { unit: "mm".into(), ranges: vec![RangeRow { up_to: None, deviation: 0.1 }], angle: None })
    });
    refused(&|g| g.text = "two\nlines".into());
    refused(&|g| g.text = "x".repeat(MAX_TEXT_BYTES + 1));
    refused(&|g| *g = GeneralSpecification { sizes: None, applies_to: Vec::new(), text: String::new(), ..g.clone() });
    refused(&|g| g.surface = Some(profile(&["A", "B", "C", "D"], Vec::new())));
    refused(&|g| g.surface = Some(profile(&["I"], Vec::new())));
    refused(&|g| g.surface = Some(profile(&[], vec![face("Plate", "")])));
    refused(&|g| g.surface = Some(GeneralSurface { zone: Zone { value_mm: f64::NAN, ..profile(&[], Vec::new()).zone }, ..profile(&[], Vec::new()) }));
    // Two for one component, and an id another annotation has.
    let two =
        |id, component| Annotations { general: vec![good.clone(), GeneralSpecification { id, component, ..good.clone() }], ..Annotations::default() };
    two(32, 7).validate().unwrap();
    assert!(two(32, 0).validate().is_err() && two(31, 7).validate().is_err() && two(0, 7).validate().is_err());
    let damaged: Value = json!({"general": [{"id": 31, "sizes": "none", "applies_to": ["sizes"], "text": "x"}]});
    assert!(serde_json::from_value::<Annotations>(damaged).unwrap().validate().is_err());
}

#[test]
fn a_general_profile_names_its_datums_and_follows_its_bodies_and_its_component() {
    let mut doc = Document::new("Plate");
    let part = doc.add_component(Some("Part"), 0).unwrap();
    let plane = |id, letters: &str| super::super::AnnotationPlane {
        id,
        component: 0,
        name: "Top".into(),
        on: PlaneSource::Plane { plane: crate::PlaneRef::Origin { name: "XY".into() } },
        sketch: solidcraft_sketch::Sketch::new(),
        frames: Vec::new(),
        datums: vec![ModelDatum {
            id: id + 1,
            controls: ModelControls::Face { face: face("Block", "F1:bottom"), at: cad_values::Vec3::ZERO },
            at: [0.0, 0.0],
            letters: letters.into(),
        }],
        hidden: false,
    };
    doc.annotations.planes.push(plane(40, "A"));
    let root = GeneralSpecification { surface: Some(profile(&["A", "B"], vec![face("Block", "F1:top")])), ..general(&ALL) };
    let of_part = GeneralSpecification { id: 32, component: part, ..root.clone() };
    doc.annotations.general = vec![root, of_part];
    doc.annotations.validate().unwrap();
    let missing = |doc: &Document, component| doc.annotations.general_of(component).unwrap().missing_datums(&doc.annotations);
    // The part has no datums of its own: the root's A is not its A.
    assert_eq!((missing(&doc, 0), missing(&doc, part)), (vec!["B".to_string()], vec!["A".to_string(), "B".to_string()]));
    let frame = doc.annotations.general[0].frame(Standard::Iso1101_2017Iso5459_2024).unwrap();
    assert_eq!(frame.characteristic, Characteristic::SurfaceProfile);
    frame.validate().unwrap();
    // The frames' findings are about frames.
    assert!(!doc.annotations.findings("mm").iter().any(|f| matches!(f, Attention::MissingDatum { .. })));
    doc.rename_body_keys("Block", "Plate");
    assert!(doc.annotations.general.iter().all(|g| g.surface.as_ref().unwrap().except[0].body == "Plate"));
    doc.remove_component_tree(part).unwrap();
    assert_eq!(doc.annotations.general.iter().map(|g| g.component).collect::<Vec<_>>(), [0]);
}

#[test]
fn any_table_gives_a_value_of_its_own_or_none() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let (mut general_value, mut none) = (0, 0);
    for _ in 0..20_000 {
        let applies_to = in_order(ALL.into_iter().filter(|_| random().is_multiple_of(2)));
        let standard = [None, Some(Edition::ALL[0]), Some(Edition::ALL[1]), Some(Edition::ALL[2])][(random() % 4) as usize];
        let spec = GeneralSpecification { standard, applies_to, ..general(&[]) };
        let nominal = match random() % 3 {
            0 => f64::from_bits(random()),
            1 => (random() % 40) as f64,
            _ => (random() % 100_000) as f64 / 10.0,
        };
        let covers = [None, Some(ALL[0]), Some(ALL[1]), Some(ALL[2])][(random() % 4) as usize];
        let role = [Role::Normal, Role::Normal, Role::Exact, Role::Auxiliary][(random() % 4) as usize];
        let measured = Measured { nominal: Some(nominal), covers, role, toleranced: random().is_multiple_of(4) };
        match spec.dimension(&measured) {
            Applies::General(d) => {
                general_value += 1;
                assert!([0.1, 0.2, 0.3, DEGREE].contains(&d) && role == Role::Normal && !measured.toleranced, "{measured:?}");
                assert!(covers.is_none_or(|c| spec.covers(c)), "{measured:?}");
            }
            Applies::Own => assert!(measured.toleranced),
            _ => none += 1,
        }
    }
    assert!(general_value > 1000 && none > 1000, "{general_value} {none}");
}
