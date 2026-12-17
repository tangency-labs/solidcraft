use std::collections::BTreeSet;
use std::sync::Arc;

use super::*;
use crate::drawing::OnSheet;
use crate::drawing::Source;
use crate::drawing::view::{View, ViewKind, ViewPlace};
use crate::drawing_view::{ViewDirection, ViewOverrides};
use crate::ids::IdSource;
use solidcraft_geom::drawing_sheet::{Orientation, PaperSize, Sheet};
use solidcraft_geom::drawing_view::NamedView;

fn drawing() -> (Drawing, u64, IdSource) {
    let mut ids = IdSource::seeded(24180);
    let mut d =
        Drawing::new("Frame", "en", "Sheet 1", Sheet::standard(PaperSize::A3, Orientation::Landscape), None, &BTreeSet::new(), &mut ids).unwrap();
    let source = d.allocate_id(&mut ids).unwrap();
    d.sources.push(Source { id: source, path: None });
    let view = d.allocate_id(&mut ids).unwrap();
    d.add_views([Arc::new(View {
        id: view,
        sheet: d.sheets[0].id,
        kind: ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) },
        place: ViewPlace::At([100.0, 100.0]),
        settings: ViewOverrides { scale: Some("1:1".parse().unwrap()), ..ViewOverrides::default() },
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    (d, view, ids)
}

fn symbol(d: &mut Drawing, ids: &mut IdSource, view: u64, along: Option<f64>) -> u64 {
    let id = d.allocate_id(ids).unwrap();
    d.weld_symbols.add([Arc::new(WeldSymbol { id, view, weld: 7, at: [40.0, 25.0], along })]);
    id
}

/// A weld symbol saves only where it sits (its view, its weld by id, its elbow and where its arrow
/// lands), reads back the same, and an older drawing saves none.
#[test]
fn a_weld_symbol_saves_its_place_and_reads_back_and_an_old_drawing_saves_none() {
    let (mut d, view, mut ids) = drawing();
    assert!(!d.to_json().unwrap().contains("weld_symbols"));
    let id = symbol(&mut d, &mut ids, view, Some(0.25));
    d.validate().unwrap();
    let json = d.to_json().unwrap();
    let saved: serde_json::Value = serde_json::from_str(&json).unwrap();
    let record = &saved["weld_symbols"][0];
    let keys: BTreeSet<&str> = record.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, BTreeSet::from(["id", "view", "weld", "at", "along"]), "{record}");
    let read = Drawing::from_json(&json).unwrap();
    assert_eq!(read.weld_symbols, d.weld_symbols);
    assert!(read.has_object(id));
}

/// The rules: on one of the drawing's views, `along` from 0 to 1, its place on paper. A weld id is
/// the design's to answer, never refused here.
#[test]
fn a_weld_symbol_off_its_view_along_or_paper_is_refused() {
    let (d, view, mut ids) = drawing();
    let id = d.allocate_id(&mut ids).unwrap();
    let bad = |w: WeldSymbol| {
        let mut d = d.clone();
        d.weld_symbols.add([Arc::new(w)]);
        d.validate().unwrap_err().to_string()
    };
    let ok = WeldSymbol { id, view, weld: u64::MAX, at: [0.0, 0.0], along: None };
    let mut fine = d.clone();
    fine.weld_symbols.add([Arc::new(ok.clone())]);
    fine.validate().unwrap();
    assert!(bad(WeldSymbol { view: view ^ 1, ..ok.clone() }).contains("which the drawing doesn't have"));
    assert!(bad(WeldSymbol { along: Some(1.5), ..ok.clone() }).contains("from 0 to 1"));
    assert!(bad(WeldSymbol { along: Some(f64::NAN), ..ok.clone() }).contains("from 0 to 1"));
    assert!(bad(WeldSymbol { at: [1e9, 0.0], ..ok }).contains("on paper"));
}

/// A weld symbol is in its view: it goes with the view, and alone when it is deleted.
#[test]
fn a_weld_symbol_goes_with_its_view() {
    let (mut d, view, mut ids) = drawing();
    let a = symbol(&mut d, &mut ids, view, None);
    let b = symbol(&mut d, &mut ids, view, None);
    d.remove_objects(&OnSheet { weld_symbols: vec![a], ..Default::default() });
    assert_eq!(d.weld_symbols.iter().map(|w| w.id).collect::<Vec<_>>(), [b]);
    let on = d.with_contents(vec![view]);
    assert_eq!(on.weld_symbols, [b]);
    d.remove_objects(&on);
    assert!(d.weld_symbols.is_empty());
}

/// The drafting profile picks the convention (RFC 0025 4.6): ISO 2553 on an ISO profile, system B
/// for a weld saved as B and system A for any other, its identification line below for a weld on
/// the other side only; AWS A2.4 on the ASME profile, whatever the weld was saved in.
#[test]
fn the_drafting_profile_picks_the_convention() {
    let [iso_point, iso_comma, asme] = DraftingProfile::built_ins().clone();
    for iso in [&iso_point, &iso_comma] {
        assert_eq!(convention(iso, "iso2553_2019_a", false), Convention::Iso2553_2019A { identification: IdentificationLine::Above });
        assert_eq!(convention(iso, "iso2553_2019_a", true), Convention::Iso2553_2019A { identification: IdentificationLine::Below });
        assert_eq!(convention(iso, "aws_a2_4_2020", false), Convention::Iso2553_2019A { identification: IdentificationLine::Above });
        assert_eq!(convention(iso, "iso2553_2019_b", true), Convention::Iso2553_2019B);
    }
    for standard in ["iso2553_2019_a", "iso2553_2019_b", "aws_a2_4_2020"] {
        assert_eq!(convention(&asme, standard, true), Convention::AwsA2_4_2020);
    }
}
