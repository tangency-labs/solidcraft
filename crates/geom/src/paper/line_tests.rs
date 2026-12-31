//! Kinds of line: widths by ISO 128-20, checked against its series.

use super::*;
use crate::paper::{Group, Item, ObjectKind, Scene};
use cad_values::{Seg2, Vec2};

const GROUPS: [LineGroup; 7] =
    [LineGroup::Mm0_25, LineGroup::Mm0_35, LineGroup::Mm0_5, LineGroup::Mm0_7, LineGroup::Mm1, LineGroup::Mm1_4, LineGroup::Mm2];
const KINDS: [LineKind; 4] = [LineKind::Visible, LineKind::Hidden, LineKind::Centre, LineKind::Thin];

/// Each group's wide line is its name, and its narrow line two steps down the standard's series;
/// the default group is 0.5 mm, whose wide line today's views draw.
#[test]
fn widths_come_from_the_series_wide_and_narrow() {
    let series = [0.13, 0.18, 0.25, 0.35, 0.5, 0.7, 1.0, 1.4, 2.0];
    for (i, group) in GROUPS.into_iter().enumerate() {
        assert_eq!(LineKind::Visible.width_mm(group), series[i + 2], "{group:?}");
        for narrow in [LineKind::Hidden, LineKind::Centre, LineKind::Thin] {
            assert_eq!(narrow.width_mm(group), series[i], "{narrow:?} {group:?}");
        }
    }
    assert_eq!((LineKind::Visible.width_mm(LineGroup::DEFAULT), LineKind::Thin.width_mm(LineGroup::DEFAULT)), (0.5, 0.25));
}

/// A hidden line is dashed 12 line widths on and 3 off, whatever its group: 3 and 0.75 mm in the
/// default group, 4.2 and 1.05 in the 0.7 mm one. The other kinds stay solid.
#[test]
fn hidden_dashes_are_12_and_3_line_widths_in_any_group() {
    for group in GROUPS {
        let d = LineKind::Hidden.width_mm(group);
        assert_eq!(LineKind::Hidden.dashes_mm(group), Some([12.0 * d, 3.0 * d]), "{group:?}");
        for solid in [LineKind::Visible, LineKind::Centre, LineKind::Thin] {
            assert_eq!(solid.dashes_mm(group), None, "{solid:?} {group:?}");
        }
    }
    assert_eq!(LineKind::Hidden.dashes_mm(LineGroup::DEFAULT), Some([3.0, 0.75]));
    let [dash, gap] = LineKind::Hidden.dashes_mm(LineGroup::Mm0_7).unwrap();
    assert!((dash - 4.2).abs() < 1e-12 && (gap - 1.05).abs() < 1e-12, "{dash} {gap}");
}

/// Every kind in every group is a stroke the scene accepts, on a line across an A0 sheet.
#[test]
fn every_kind_is_a_stroke_the_scene_takes() {
    let path = vec![Seg2::Line { a: Vec2::new(10.0, 10.0), b: Vec2::new(1180.0, 830.0) }];
    for group in GROUPS {
        let items = KINDS.map(|kind| Item::Stroke { path: path.clone(), closed: false, width_mm: kind.width_mm(group), pattern: None, layer: None });
        let scene = Scene::new(Vec2::new(1189.0, 841.0), vec![Group { object: 1, kind: ObjectKind::View, items: items.to_vec() }]);
        scene.validate().unwrap_or_else(|e| panic!("{group:?}: {e}"));
    }
}

/// A group is saved by its wide line's width as text, and read only by one of the seven names; its
/// default is the 0.5 mm group.
#[test]
fn a_line_group_is_saved_by_its_wide_line() {
    for (group, name) in GROUPS.into_iter().zip(LineGroup::NAMES) {
        assert_eq!(serde_json::to_value(group).unwrap(), serde_json::json!(name));
        assert_eq!(serde_json::from_value::<LineGroup>(serde_json::json!(name)).unwrap(), group);
    }
    for bad in [serde_json::json!("0.6"), serde_json::json!(0.5), serde_json::json!("Mm0_5"), serde_json::json!(""), serde_json::json!(null)] {
        assert!(serde_json::from_value::<LineGroup>(bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(LineGroup::default(), LineGroup::DEFAULT);
}

/// With no weights, every layer draws as its kind does in the line group, so a drawing without
/// weights looks as before (#25625); a tangent edge as wide as a visible one, a section line,
/// hatching and dimensions narrow, sheet sketches wide.
#[test]
fn pens_without_weights_draw_the_line_groups_widths() {
    for group in GROUPS {
        let pens = Pens::from(group);
        for pen in Pen::ALL {
            assert_eq!(pens.width_mm(pen), pen.kind().width_mm(group), "{pen:?} {group:?}");
        }
        assert_eq!(pens.width_mm(Pen::Tangent), LineKind::Visible.width_mm(group));
        assert_eq!(pens.width_mm(Pen::Sketch), LineKind::Visible.width_mm(group));
        assert_eq!(pens.width_mm(Pen::Dimension), LineKind::Thin.width_mm(group));
    }
}

/// A weight sets its layer's width alone, any width from 0.05 to 2.11 mm; a sheet's are over the
/// drawing's, layer by layer.
#[test]
fn a_weight_sets_its_layer_alone_and_a_sheets_are_over_the_drawings() {
    let drawing = LineWeights { visible: Some(Weight::mm(0.6).unwrap()), dimension: Some(Weight::mm(0.18).unwrap()), ..LineWeights::default() };
    let pens = Pens::new(LineGroup::Mm0_5, drawing);
    assert_eq!((pens.width_mm(Pen::Visible), pens.width_mm(Pen::Dimension), pens.width_mm(Pen::Hidden)), (0.6, 0.18, 0.25));
    let sheet = LineWeights { visible: Some(Weight::mm(0.4).unwrap()), ..LineWeights::default() };
    let both = sheet.over(drawing);
    assert_eq!((both.visible, both.dimension), (sheet.visible, drawing.dimension));
    for bad in [0.0, 0.049, 2.12, f64::NAN, f64::INFINITY, -0.5] {
        assert!(Weight::mm(bad).is_err(), "{bad}");
    }
    assert!(Weight::mm(MIN_WEIGHT_MM).is_ok() && Weight::mm(MAX_WEIGHT_MM).is_ok());
}

/// A weight is typed in millimetres or inches, and saved as a plain number of millimetres, only the
/// layers set; a layer's name or an unknown key is refused.
#[test]
fn weights_are_typed_in_mm_or_inches_and_saved_as_millimetres() {
    for (text, mm) in [("0.35", 0.35), ("0.35mm", 0.35), (" 0.35 mm ", 0.35), ("0.014 in", 0.3556), ("0.02\"", 0.508)] {
        let weight = Weight::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        assert!((weight.get() - mm).abs() < 1e-12, "{text}");
    }
    for bad in ["", "thick", "0.5 pt", "1 in"] {
        assert!(Weight::parse(bad).is_err(), "{bad}");
    }
    let weights = LineWeights { hidden: Some(Weight::mm(0.3).unwrap()), ..LineWeights::default() };
    assert_eq!(serde_json::to_value(weights).unwrap(), serde_json::json!({"hidden": 0.3}));
    assert_eq!(serde_json::from_value::<LineWeights>(serde_json::json!({"hidden": 0.3})).unwrap(), weights);
    assert!(serde_json::from_value::<LineWeights>(serde_json::json!({"hidden": 3.0})).is_err());
    assert!(serde_json::from_value::<LineWeights>(serde_json::json!({"border": 0.3})).is_err());
    assert_eq!(serde_json::to_value(LineWeights::default()).unwrap(), serde_json::json!({}));
    for (pen, name) in Pen::ALL.into_iter().zip(Pen::NAMES) {
        assert_eq!((Pen::named(name), pen.name()), (Some(pen), name));
        assert_eq!(serde_json::to_value(pen).unwrap(), serde_json::json!(name));
    }
}

/// A line's own choice is a layer, drawn at that layer's width, or a width of its own; saved as
/// the layer's name or the number of millimetres.
#[test]
fn a_lines_choice_is_a_layer_or_a_width() {
    let pens = Pens::new(LineGroup::Mm0_7, LineWeights { centre: Some(Weight::mm(0.2).unwrap()), ..LineWeights::default() });
    assert_eq!(LineChoice::parse("centre").unwrap().width_mm(&pens), 0.2);
    assert_eq!(LineChoice::parse("hidden").unwrap().width_mm(&pens), 0.35);
    assert_eq!(LineChoice::parse("0.5").unwrap().width_mm(&pens), 0.5);
    assert!(LineChoice::parse("border").is_err());
    assert_eq!(serde_json::to_value(LineChoice::parse("section_line").unwrap()).unwrap(), serde_json::json!("section_line"));
    assert_eq!(serde_json::to_value(LineChoice::parse("0.25 mm").unwrap()).unwrap(), serde_json::json!(0.25));
    assert_eq!(serde_json::from_value::<LineChoice>(serde_json::json!(0.25)).unwrap(), LineChoice::Width(Weight::mm(0.25).unwrap()));
}

/// Colours are saved by layer name, only the layers set (#33220); a name that is no layer and a value
/// that is no colour are refused, and a colour taken off leaves nothing behind.
#[test]
fn layer_colours_are_saved_by_name() {
    let mut colours = LayerColours::default();
    assert!(colours.is_empty() && serde_json::to_value(colours).unwrap() == serde_json::json!({}));
    for (i, layer) in Layer::ALL.iter().copied().enumerate() {
        assert_eq!((layer.index(), Layer::named(layer.name())), (i, Some(layer)));
        colours.set(layer, Some([i as u8, 2, 3]));
    }
    let saved = serde_json::to_value(colours).unwrap();
    assert_eq!((&saved["visible"], &saved["title_block"]), (&serde_json::json!([0, 2, 3]), &serde_json::json!([15, 2, 3])));
    assert_eq!(serde_json::from_value::<LayerColours>(saved).unwrap(), colours);
    for &layer in Layer::ALL {
        colours.set(layer, None);
    }
    assert_eq!(colours, LayerColours::default());
    for bad in [serde_json::json!({"border": [0, 0, 0]}), serde_json::json!({"text": [0, 0, 256]}), serde_json::json!({"text": "red"})] {
        assert!(serde_json::from_value::<LayerColours>(bad.clone()).is_err(), "{bad}");
    }
}
