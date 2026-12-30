use serde_json::json;
use solidcraft_geom::drawing_sheet::{Orientation, PaperSize, Sheet};
use solidcraft_geom::gdt::Standard;

use super::*;
use crate::drawing::Drawing;
use crate::format;

const ISO_FRAMES: Standard = Standard::Iso1101_2017Iso5459_2024;
const ASME_FRAMES: Standard = Standard::AsmeY14_5_2018;

/// A design in millimetres with a drawing on A4.
fn design() -> Document {
    let mut doc = Document::new("Bracket");
    let mut ids = crate::ids::IdSource::seeded(40777);
    let a4 = Sheet::standard(PaperSize::A4, Orientation::Landscape);
    let drawing = Drawing::new("Bracket", "en", "Sheet 1", a4, None, &Default::default(), &mut ids).unwrap();
    doc.put_drawing(drawing.into());
    doc
}

fn choose(doc: &mut Document, id: &str) {
    doc.design_standard = DesignStandard::built_in(id);
    doc.share_design_standard();
}

fn saved(doc: &Document) -> Value {
    serde_json::from_str(&serde_json::to_string(doc).unwrap()).unwrap()
}

#[test]
fn a_design_that_never_chose_saves_nothing_and_reads_by_units_and_paper() {
    let mut doc = design();
    let before = serde_json::to_string(&doc).unwrap();
    assert!(!before.contains("design_standard"));
    assert_eq!((doc.model_standard(), doc.first_choice()), (ISO_FRAMES, FirstChoice::Metric));
    choose(&mut doc, ASME);
    assert_ne!(serde_json::to_string(&doc).unwrap(), before);
    choose(&mut doc, AUTOMATIC);
    assert_eq!(serde_json::to_string(&doc).unwrap(), before, "byte for byte");
    doc.units = "in".into();
    assert_eq!((doc.model_standard(), doc.first_choice()), (ASME_FRAMES, FirstChoice::Inch));
}

/// The record as the issue has it: each area with its edition, and the drawing with none of it.
#[test]
fn the_choice_is_saved_with_its_editions_and_read_back() {
    let mut doc = design();
    choose(&mut doc, ASME);
    let file = saved(&doc);
    let record = &file["design_standard"];
    assert_eq!((&record["id"], &record["revision"]), (&json!("asme"), &json!(1)));
    let areas = &record["areas"];
    assert_eq!(areas["model_tolerances"], "asme_y14_5_2018");
    assert_eq!(areas["drawing_tolerances"], "asme_y14_5_2018");
    assert_eq!((&areas["drawing_numbers"]["id"], &areas["drawing_numbers"]["version"]), (&json!("asme_y14_5"), &json!(2)));
    assert_eq!(areas["first_choice"], "inch");
    let drawing = &file["drawings"][0];
    assert!(drawing.get("design_standard").is_none() && drawing.get("gdt_standard").is_none() && drawing.get("drafting_profile").is_none());

    let back = format::read(&file.to_string()).unwrap();
    assert_eq!(back.design_standard, doc.design_standard);
    let read = |doc: &Document| {
        (doc.model_standard(), doc.drawings[0].gdt_standard_in_use(), doc.drawings[0].drafting_profile().id.clone(), doc.first_choice())
    };
    assert_eq!(read(&back), (ASME_FRAMES, ASME_FRAMES, "asme_y14_5".to_owned(), FirstChoice::Inch));
    assert!(back.shares_design_standard());
}

/// What was chosen for one component or one drawing comes before the design's standard.
#[test]
fn a_component_and_a_drawing_keep_the_standard_chosen_for_them() {
    let mut doc = design();
    doc.annotations.standards.insert(7, ISO_FRAMES);
    choose(&mut doc, ASME);
    assert_eq!((doc.annotation_standard(0), doc.annotation_standard(7)), (ASME_FRAMES, ISO_FRAMES));
    let own = |change: &dyn Fn(&mut Drawing)| {
        let mut drawing = (*doc.drawings[0]).clone();
        change(&mut drawing);
        (drawing.gdt_standard_in_use(), drawing.drafting_profile().id.clone())
    };
    assert_eq!(own(&|_| ()), (ASME_FRAMES, "asme_y14_5".to_owned()));
    // The numbers go with a standard of the drawing's own, and stay with a profile of its own.
    let iso = DraftingProfile::default().id;
    assert_eq!(own(&|d| d.gdt_standard = Some(ISO_FRAMES)), (ISO_FRAMES, iso.clone()));
    assert_eq!(own(&|d| d.drafting_profile = Some(DraftingProfile::default())), (ASME_FRAMES, iso));
}

/// Paper and units decide only while nobody chose: the drawing's border follows a choice as well.
#[test]
fn units_and_paper_do_not_change_a_chosen_standard() {
    let mut doc = design();
    choose(&mut doc, ISO);
    doc.units = "in".into();
    assert_eq!((doc.model_standard(), doc.first_choice()), (ISO_FRAMES, FirstChoice::Metric));
    let before = (*doc.drawings[0]).clone();
    let mut letter = before.clone();
    letter.dimensions.clear();
    std::sync::Arc::make_mut(&mut letter.sheets[0]).sheet = Sheet::standard(PaperSize::Letter, Orientation::Landscape);
    assert_eq!(letter.gdt_standard_in_use(), ISO_FRAMES);
    letter.keep_standard(&before);
    assert_eq!(letter.gdt_standard, None, "nothing to keep: the design's standard doesn't follow the paper");
}

/// A standard, an edition and an area of a newer SolidCraft keep their names and are written back.
#[test]
fn what_a_newer_version_saved_is_kept_and_named() {
    let mut file = saved(&design());
    let record = json!({
        "id": "jis", "revision": 4, "note": {"by": "newer"},
        "areas": {
            "model_tolerances": "jis_b_0021_2030",
            "drawing_tolerances": "asme_y14_5_2018",
            "drawing_numbers": {"id": "jis_z_8317", "version": 1, "digits": "half"},
            "weld_symbols": "jis_z_3021",
            "first_choice": "jis",
            "surface_texture": "jis_b_0031",
        },
    });
    file["design_standard"] = record.clone();
    let doc = format::read(&file.to_string()).unwrap();
    assert_eq!(saved(&doc)["design_standard"], record, "as it came");
    let areas = doc.standard_areas().unwrap();
    assert_eq!(areas.model_tolerances.as_ref().unwrap().newer_name(), Some("jis_b_0021_2030"));
    assert_eq!(areas.drawing_numbers.as_ref().unwrap().newer_name(), Some("jis_z_8317"));
    assert_eq!(doc.weld_standard_in_use(), None);
    // What it can read of such a record still counts.
    assert_eq!(doc.drawings[0].gdt_standard_in_use(), ASME_FRAMES);
    assert!(DesignStandard::built_in("jis").is_none());

    // A name that can't be one is damage, never a panic.
    for id in [json!(""), json!(" "), json!("x".repeat(65)), json!("a\nb"), json!(3), json!(null)] {
        file["design_standard"]["id"] = id.clone();
        assert!(format::read(&file.to_string()).is_err(), "{id}");
    }
}
