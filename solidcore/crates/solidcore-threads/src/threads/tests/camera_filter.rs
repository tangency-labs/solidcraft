//! Tests for [`crate::threads::camera_filter`] (ISO 1948:1987 / JIS B 7111:2019 photographic lens filter threads).

use super::common::{HOSTILE_F64, HOSTILE_TEXT, HOSTILE_U64};
use crate::threads::camera_filter::{self, Series, Thread, SIZES};
use crate::threads::catalogue::{self, Class, FitRule, Item, Misread, Pitch};
use crate::threads::metric;
use crate::threads::types::Side;

#[test]
fn size_table_matches_iso_1948_and_jis_b_7111() {
    assert_eq!(SIZES.len(), 28);
    assert_eq!(Series::ALL, [Series::CameraFilter]);
    assert_eq!(Series::CameraFilter.threads().len(), 28);
    assert_eq!(camera_filter::all_threads().len(), 28);

    // Strictly sorted by (diameter, pitch) and unique.
    for pair in SIZES.windows(2) {
        assert!(pair[0] < pair[1], "{pair:?} must be strictly ascending");
    }

    let p05: Vec<u32> = SIZES
        .iter()
        .filter(|&&(_, p)| p == 50)
        .map(|&(d, _)| d)
        .collect();
    let p075: Vec<u32> = SIZES
        .iter()
        .filter(|&&(_, p)| p == 75)
        .map(|&(d, _)| d)
        .collect();
    let p10: Vec<u32> = SIZES
        .iter()
        .filter(|&&(_, p)| p == 100)
        .map(|&(d, _)| d)
        .collect();

    assert_eq!(
        p05,
        [1350, 1650, 1950, 2250, 2550, 2700, 3050, 3400, 3550, 3750, 4050]
    );
    assert_eq!(
        p075,
        [4300, 4600, 4900, 5200, 5500, 5800, 6000, 6200, 6700, 7200, 7700, 8200]
    );
    assert_eq!(p10, [8600, 9500, 10000, 11200, 12200]);

    assert_eq!(
        Series::from_name("  camera filter (iso 1948)  "),
        Some(Series::CameraFilter)
    );
    assert_eq!(Series::from_name("unknown"), None);
}

#[test]
fn no_size_overlaps_iso_metric() {
    for t in camera_filter::all_threads() {
        assert!(
            metric::find(metric::Profile::M, t.diameter(), t.pitch()).is_err(),
            "{t} must not collide with ISO 261 coarse/fine"
        );
    }

    // Coarse designation without explicit pitch continues to mean ISO 261 coarse M27x3.
    let coarse_m27 = catalogue::find("M27").unwrap();
    assert_eq!(coarse_m27.item(), Item::IsoMetricCoarse);
    assert_eq!(coarse_m27.dimensions().unwrap().pitch, 3.0);

    // Filter designation with explicit pitch 0.5 mm resolves to CameraFilter.
    let filter_m27 = catalogue::find("M27x0.5").unwrap();
    assert_eq!(filter_m27.item(), Item::CameraFilter);
    assert_eq!(filter_m27.dimensions().unwrap().pitch, 0.5);

    // Camera filter reader refuses bare "M27" without pitch.
    assert!(Thread::from_designation("M27").is_err());
}

#[test]
fn basic_dimensions_and_limits_follow_iso_724_and_iso_965() {
    for t in camera_filter::all_threads() {
        let d = t.diameter();
        let p = t.pitch();
        let b = t.basic().unwrap();
        assert!((b.major - d).abs() < 1e-12, "{t}: major");
        assert!((b.pitch - p).abs() < 1e-12, "{t}: pitch");
        assert!(
            (b.pitch_diameter - (d - metric::K_PITCH * p)).abs() < 1e-12,
            "{t}: pitch diameter"
        );
        assert!(
            (b.minor_internal - (d - metric::K_MINOR_INTERNAL * p)).abs() < 1e-12,
            "{t}: minor internal"
        );
        assert!(
            (b.minor_external - (d - metric::K_MINOR_EXTERNAL * p)).abs() < 1e-12,
            "{t}: minor external"
        );

        let classes = t.classes();
        assert!(
            classes.iter().any(|c| c.name() == "6g"),
            "{t}: missing 6g external class"
        );
        assert!(
            classes.iter().any(|c| c.name() == "6H"),
            "{t}: missing 6H internal class"
        );
        for c in classes {
            let cl = t.limits(c).unwrap();
            assert!(cl.limits.checked_as_thread().is_ok(), "{t} {c}");
        }
    }

    // Representative spot checks and non-recommended ISO 965-1 class via catalogue.
    for (name, d, p) in [
        ("M40.5x0.5", 40.5, 0.5),
        ("M52x0.75", 52.0, 0.75),
        ("M77x0.75", 77.0, 0.75),
        ("M122x1", 122.0, 1.0),
    ] {
        let found = catalogue::find(name).unwrap();
        assert_eq!(found.item(), Item::CameraFilter);
        assert_eq!(Item::CameraFilter.find(d, Pitch::Length(p)).unwrap(), found);
        assert_eq!(found.designation(), name);
    }

    let m52 = catalogue::find("M52x0.75").unwrap();
    let custom_class = Class::Metric(metric::Class::from_name("5H6H").unwrap());
    assert!(m52.limits(custom_class).is_ok());
}

#[test]
fn designations_classes_and_misreads_work_as_iso_metric() {
    for input in [
        "M52x0.75",
        "M52x0.75-6g",
        "M52x0.75-6H",
        "M52x0.75-LH",
        "M40,5 × 0,5",
        "M52xPh1.5P0.75",
    ] {
        let reading = catalogue::read_as_written(input).unwrap();
        assert_eq!(reading.thread.item(), Item::CameraFilter, "{input}");
    }

    let r_6g = catalogue::read("M52x0.75-6g").unwrap();
    assert_eq!(r_6g.class.as_deref(), Some("6g"));
    assert!(!r_6g.left_hand);

    let r_lh = catalogue::read("M52x0.75-LH").unwrap();
    assert!(r_lh.left_hand);

    let r_two_start = catalogue::read("M52xPh1.5P0.75").unwrap();
    assert_eq!(r_two_start.starts, 2);

    assert_eq!(
        catalogue::read_as_written("M52x0.75-5g"),
        Err(Misread::NotAClass("5g".to_string()))
    );
    assert_eq!(
        catalogue::read_as_written("M52x0.75-6g6g"),
        Err(Misread::RepeatedClass("6g6g".to_string()))
    );
}

#[test]
fn fit_and_tap_drills_stay_isolated_from_iso_metric_coarse() {
    for d in [77.0, 112.0] {
        let fitted = Item::IsoMetricCoarse
            .fit(d, Side::External, FitRule::Nominal)
            .unwrap();
        assert_ne!(
            fitted.item(),
            Item::CameraFilter,
            "IsoMetricCoarse at {d} mm must not pick CameraFilter"
        );
    }

    assert_eq!(
        Item::CameraFilter.fit(150.0, Side::External, FitRule::Nominal),
        None
    );

    let m52 = catalogue::find("M52x0.75").unwrap();
    assert_eq!(
        Item::CameraFilter.fit(52.0, Side::External, FitRule::Nominal),
        Some(m52)
    );
    assert_eq!(
        Item::CameraFilter.fit(51.2, Side::Internal, FitRule::DrillOnly),
        Some(m52)
    );
    assert_eq!(
        Item::CameraFilter.fit(51.25, Side::Internal, FitRule::DrillOnly),
        Some(m52)
    );
    assert!((m52.default_tap_drill().unwrap() - 51.2).abs() < 1e-12);
}

#[test]
fn hostile_inputs_never_panic() {
    for d in HOSTILE_F64 {
        for p in HOSTILE_F64 {
            if let Ok(t) = camera_filter::find(d, p) {
                assert!(t.diameter().is_finite() && t.pitch().is_finite());
            }
        }
    }
    for n in HOSTILE_U64 {
        if let Ok(u) = u32::try_from(n) {
            let _ = Thread::new(u, 50);
            let _ = Thread::new(5200, u);
        }
    }
    for text in HOSTILE_TEXT {
        let _ = Thread::from_designation(text);
        let _ = Series::from_name(text);
    }
    let long = format!("M52x0.75{}", " ".repeat(300));
    assert!(Thread::from_designation(&long).is_ok());
    let oversized = format!("M52x0.75{}", "0".repeat(300));
    assert!(Thread::from_designation(&oversized).is_err());
}
