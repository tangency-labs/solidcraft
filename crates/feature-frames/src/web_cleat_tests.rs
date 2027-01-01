use cad_values::{Plane, Vec3};

use super::*;

const M20_HEAD_R: f64 = 17.320_508_075_688_775;
const M20_NUT_R: f64 = 18.5;
const M20_HEAD_X: f64 = 12.5;
const M20_NUT_Y: f64 = 27.9;
const M20_SOCKET_R: f64 = 21.0;

/// EN 1993-1-8:2005 Table 3.3 limits for d0 = 22 mm (M20 normal clearance hole per EN 1090-2:2018 Table 11).
fn m20_limits(exposed_t: Option<f64>) -> FabricationLimits {
    FabricationLimits {
        min_end_distance: Some(1.2 * 22.0),
        min_edge_distance: Some(1.2 * 22.0),
        min_pitch: Some(2.2 * 22.0),
        min_gauge: Some(2.4 * 22.0),
        max_edge_distance: exposed_t.map(|t| 4.0 * t + 40.0),
        max_pitch: exposed_t.map(|t| (14.0 * t).min(200.0)),
    }
}

/// Reference case WC-A: IPE 300 beam bolted to HEB 300 flange with double RSA 90x90x10 cleats and M20 bolts.
fn wc_a_input() -> WebCleatInput {
    WebCleatInput {
        beam_web_thickness: 7.1,
        beam_web_straight_depth: 248.6,
        beam_width: 150.0,
        support_kind: SupportKind::Flange,
        support_thickness: 19.0,
        support_width: 300.0,
        support_web_thickness: 11.0,
        support_root_radius: 27.0,
        support_straight_depth: 208.0,
        support_height: Some(1000.0),
        angle_leg_web: 90.0,
        angle_leg_sup: 90.0,
        angle_thickness: 10.0,
        angle_root_radius: 11.0,
        sides: CleatSides::Both,
        n_rows: 3,
        pitch: 60.0,
        end_distance: 35.0,
        g_web: 55.0,
        g_sup: 55.0,
        gap: 10.0,
        hole_diameter: 22.0,
        web_bolt_radius: M20_NUT_R,
        sup_bolt_radius: M20_HEAD_R,
        sup_bolt_back_radius: M20_NUT_R,
        web_bolt_protrusion: M20_NUT_Y,
        sup_bolt_protrusion: M20_HEAD_X,
        socket_radius: Some(M20_SOCKET_R),
        limits: m20_limits(None),
    }
}

fn codes(p: &WebCleatPlan) -> Vec<CleatCheckCode> {
    p.findings.iter().map(|f| f.code).collect()
}

#[test]
fn wc_a_reference_flange_connection_is_clear_with_exact_values() {
    let p = plan(&wc_a_input()).unwrap();
    assert!(p.is_clear(), "{:?}", p.findings);
    assert!(!p.has_errors() && !p.has_warnings());
    assert!((p.cleat_length - 190.0).abs() < 1e-12);
    assert_eq!(p.row_z, vec![60.0, 0.0, -60.0]);
    assert!((p.support_gauge - 117.1).abs() < 1e-12);
    assert!((p.web_grip - 27.1).abs() < 1e-12);
    assert!((p.support_grip - 29.0).abs() < 1e-12);
    assert_eq!(p.web_holes.len(), 3);
    assert_eq!(p.support_holes.len(), 6);
    assert!((p.extents.overall.min.x - 0.0).abs() < 1e-12);
    assert!((p.extents.overall.max.x - 90.0).abs() < 1e-12);
    assert!((p.extents.overall.min.y + 93.55).abs() < 1e-12);
    assert!((p.extents.overall.max.y - 93.55).abs() < 1e-12);
    assert!((p.extents.overall.min.z + 95.0).abs() < 1e-12);
    assert!((p.extents.overall.max.z - 95.0).abs() < 1e-12);
    assert!((p.root_clearance_web - 15.5).abs() < 1e-12);
    assert!((p.root_clearance_sup - (55.0 - 21.0 - M20_HEAD_R)).abs() < 1e-12);
    assert!(!p.bolt_clash.clashes);
    assert!((p.bolt_clash.x_clearance - 14.0).abs() < 1e-12);
    let wc = p.wrench_clearance.unwrap();
    assert!(!wc.tight);
    assert!((wc.web_clearance - 11.5).abs() < 1e-12);
    assert!((wc.sup_clearance - 13.0).abs() < 1e-12);
}

#[test]
fn wc_b_support_web_connection_fits_inside_heb_300_web() {
    let mut input = wc_a_input();
    input.support_kind = SupportKind::Web;
    input.support_thickness = 11.0;
    let p = plan(&input).unwrap();
    assert!(p.is_clear(), "{:?}", p.findings);
    assert!((p.support_grip - 21.0).abs() < 1e-12);
    assert!((p.extents.overall_width - 187.1).abs() < 1e-12);
    assert!((p.support_gauge - 117.1).abs() < 1e-12);
}

#[test]
fn wc_c_single_cleat_updates_grip_holes_extents_and_skips_two_line_gauge() {
    let mut input = wc_a_input();
    input.sides = CleatSides::Positive;
    // Even with a large min_gauge, single cleat has only one support bolt line so GaugeTooSmall must not fire.
    input.limits.min_gauge = Some(200.0);
    let p = plan(&input).unwrap();
    assert!(p.is_clear(), "{:?}", p.findings);
    assert!((p.web_grip - 17.1).abs() < 1e-12);
    assert!((p.support_grip - 29.0).abs() < 1e-12);
    assert_eq!(p.web_holes.len(), 3);
    assert_eq!(p.support_holes.len(), 3);
    assert!(p.extents.positive.is_some() && p.extents.negative.is_none());
    assert!((p.extents.overall_width - 90.0).abs() < 1e-12);
    assert!((p.extents.lateral_reach - 93.55).abs() < 1e-12);

    // Negative single cleat on flange checks root fillet using single-side bolt offset and back radius.
    let mut tight_root = wc_a_input();
    tight_root.sides = CleatSides::Negative;
    tight_root.g_sup = 40.0; // bolt_offset = 43.55 < 5.5 + 27 + 18.5 = 51.0
    let p_root = plan(&tight_root).unwrap();
    let f = p_root.findings.iter().find(|f| f.code == CleatCheckCode::SupportFlangeRoot).unwrap();
    assert_eq!(f.severity, Severity::Error);
    assert!((f.measured - 43.55).abs() < 1e-12);
    assert!((f.required - 51.0).abs() < 1e-12);
}

#[test]
fn r1_five_rows_exceed_beam_web_straight_depth() {
    let mut input = wc_a_input();
    input.n_rows = 5;
    let p = plan(&input).unwrap();
    assert!(p.has_errors());
    assert!((p.cleat_length - 310.0).abs() < 1e-12);
    assert_eq!(codes(&p), vec![CleatCheckCode::CleatTooTall]);
    assert!((p.findings[0].measured - 310.0).abs() < 1e-12);
    assert!((p.findings[0].required - 248.6).abs() < 1e-12);
}

#[test]
fn r2_small_web_gauge_flags_root_fillet_and_beam_web_end() {
    let mut input = wc_a_input();
    input.g_web = 35.0; // root needs 39.5; beam web end = 25.0 < 1.2 * 22 = 26.4
    let p = plan(&input).unwrap();
    assert!(p.has_errors());
    let cs = codes(&p);
    assert!(cs.contains(&CleatCheckCode::RootRadiusWeb), "{cs:?}");
    assert!(cs.contains(&CleatCheckCode::BeamWebEndTooSmall), "{cs:?}");
    // Wrench clearance warning is suppressed when a root clash is already reported.
    assert!(!cs.contains(&CleatCheckCode::WrenchClearanceTight), "{cs:?}");
    assert!((p.root_clearance_web + 4.5).abs() < 1e-12);
}

#[test]
fn r3_bolt_clash_3d_triggers_even_when_root_fillets_are_clear() {
    let mut input = wc_a_input();
    input.g_web = 40.0; // clears root (39.5) and beam web end (30 >= 26.4), x_clearance = -1.0
    input.g_sup = 45.0; // clears root (38.32), y_clearance = -10.22
    // Keep support flange root clear so only BoltClash3d fires.
    input.support_root_radius = 10.0;
    let p = plan(&input).unwrap();
    assert!(p.bolt_clash.clashes);
    assert_eq!(codes(&p), vec![CleatCheckCode::BoltClash3d]);
    assert_eq!(p.findings[0].severity, Severity::Error);
    assert!((p.bolt_clash.x_clearance + 1.0).abs() < 1e-12);
}

#[test]
fn r4_advisory_and_support_fit_checks() {
    // Tight socket clearance only (no root clash, no 3D bolt clash): g_web = 42.0 < 43.5.
    let mut sock = wc_a_input();
    sock.g_web = 42.0;
    let p_sock = plan(&sock).unwrap();
    assert!(!p_sock.has_errors() && p_sock.has_warnings(), "{:?}", p_sock.findings);
    assert_eq!(codes(&p_sock), vec![CleatCheckCode::WrenchClearanceTight]);
    assert!((p_sock.findings[0].required - 43.5).abs() < 1e-12);

    // Support flange root fillet interference (two cleats, HEB 300 flange, g_sup = 40 -> w = 87.1 < 102.0).
    let mut col_root = wc_a_input();
    col_root.g_sup = 40.0;
    let p_root = plan(&col_root).unwrap();
    let cs_root = codes(&p_root);
    assert!(cs_root.contains(&CleatCheckCode::SupportFlangeRoot), "{cs_root:?}");
    let f = p_root.findings.iter().find(|f| f.code == CleatCheckCode::SupportFlangeRoot).unwrap();
    assert!((f.measured - 87.1).abs() < 1e-12);
    assert!((f.required - 102.0).abs() < 1e-12);

    // Support web too narrow + bolt does not fit inside support web straight depth.
    let mut narrow = wc_a_input();
    narrow.support_kind = SupportKind::Web;
    narrow.support_thickness = 9.0;
    narrow.support_straight_depth = 150.0; // overall_width 187.1 > 150, w 117.1 > 150 - 2*18.5 = 113.0
    let p_narrow = plan(&narrow).unwrap();
    let cs_narrow = codes(&p_narrow);
    assert!(cs_narrow.contains(&CleatCheckCode::SupportWebTooNarrow), "{cs_narrow:?}");
    assert!(cs_narrow.contains(&CleatCheckCode::SupportWebBoltFit), "{cs_narrow:?}");
    let f_bolt = p_narrow.findings.iter().find(|f| f.code == CleatCheckCode::SupportWebBoltFit).unwrap();
    assert!((f_bolt.required - 113.0).abs() < 1e-12);

    // Single cleat on support web where beam half-width dominates over cleat lateral reach.
    let mut wide_beam = wc_a_input();
    wide_beam.sides = CleatSides::Positive;
    wide_beam.support_kind = SupportKind::Web;
    wide_beam.support_thickness = 11.0;
    wide_beam.beam_width = 220.0; // half-width 110 > 104, while lateral_reach = 93.55 <= 104
    let p_wide = plan(&wide_beam).unwrap();
    let f_wide = p_wide.findings.iter().find(|f| f.code == CleatCheckCode::SupportWebTooNarrow).unwrap();
    assert!((f_wide.measured - 110.0).abs() < 1e-12);
    assert!((f_wide.required - 104.0).abs() < 1e-12);
    assert!(f_wide.message.contains("Beam and single-cleat half-width from centerline"), "{}", f_wide.message);

    // Support height shorter than cleat length (Warning).
    let mut short = wc_a_input();
    short.support_height = Some(150.0);
    let p_short = plan(&short).unwrap();
    assert!(!p_short.has_errors() && p_short.has_warnings());
    assert_eq!(codes(&p_short), vec![CleatCheckCode::SupportTooShort]);
    assert!((p_short.findings[0].measured - 150.0).abs() < 1e-12);
    assert!((p_short.findings[0].required - 190.0).abs() < 1e-12);

    // Exposed-steel maximum edge distance triggers EdgeTooLarge warning on support flange (91.45 > 80 for t=10).
    let mut exposed = wc_a_input();
    exposed.limits = m20_limits(Some(10.0));
    let p_exp = plan(&exposed).unwrap();
    assert!(!p_exp.has_errors() && p_exp.has_warnings(), "{:?}", p_exp.findings);
    assert!(codes(&p_exp).contains(&CleatCheckCode::EdgeTooLarge));

    // Geometric breakout checks even with FabricationLimits::default() (no rule set).
    let mut off = wc_a_input();
    off.limits = FabricationLimits::default();
    off.g_web = 85.0; // e2_web = 5 < hole_r = 11 -> HoleOffWebLeg
    off.g_sup = 85.0; // e2_sup = 5 < hole_r = 11 -> HoleOffSupportLeg
    off.gap = 80.0; // e_beam_end = 5 < hole_r = 11 -> HoleOffBeamWebEnd
    off.support_width = 180.0; // w = 177.1 -> e2_flange = 1.45 < hole_r = 11 -> HoleOffSupportFlange
    let p_off = plan(&off).unwrap();
    let cs_off = codes(&p_off);
    assert!(cs_off.contains(&CleatCheckCode::HoleOffWebLeg), "{cs_off:?}");
    assert!(cs_off.contains(&CleatCheckCode::HoleOffSupportLeg), "{cs_off:?}");
    assert!(cs_off.contains(&CleatCheckCode::HoleOffBeamWebEnd), "{cs_off:?}");
    assert!(cs_off.contains(&CleatCheckCode::HoleOffSupportFlange), "{cs_off:?}");
}

#[test]
fn support_back_radius_catches_flange_root_and_web_bolt_interference() {
    // On HEB 300 flange (tw=11, r1=27) with M20 washer d2/2 = 18.5 on the far side, w_root = 102.0 mm.
    // Both g_sup = 46.3 (w = 99.7) and g_sup = 47.0 (w = 101.1) must report SupportFlangeRoot.
    for (g_sup, want_w) in [(46.3, 99.7), (47.0, 101.1)] {
        let mut input = wc_a_input();
        input.g_sup = g_sup;
        let p = plan(&input).unwrap();
        assert_eq!(codes(&p), vec![CleatCheckCode::SupportFlangeRoot], "g_sup={g_sup}");
        assert!((p.findings[0].measured - want_w).abs() < 1e-12);
        assert!((p.findings[0].required - 102.0).abs() < 1e-12);
    }

    // Just outside the threshold (g_sup = 47.5 -> w = 102.1 >= 102.0) clears cleanly.
    let mut clear_flange = wc_a_input();
    clear_flange.g_sup = 47.5;
    assert!(plan(&clear_flange).unwrap().is_clear());

    // On HEB 300 web (d = 208.0), w_max = 208 - 2*18.5 = 171.0 mm.
    // At g_sup = 82.5 (w = 172.1 > 171.0) with leg_sup = 100 (overall_width = 207.1 <= 208), SupportWebBoltFit fires.
    let mut web_clash = wc_a_input();
    web_clash.support_kind = SupportKind::Web;
    web_clash.support_thickness = 11.0;
    web_clash.angle_leg_sup = 100.0;
    web_clash.g_sup = 82.5;
    web_clash.limits = FabricationLimits::default();
    let p_web = plan(&web_clash).unwrap();
    assert_eq!(codes(&p_web), vec![CleatCheckCode::SupportWebBoltFit]);
    assert!((p_web.findings[0].measured - 172.1).abs() < 1e-12);
    assert!((p_web.findings[0].required - 171.0).abs() < 1e-12);

    // At g_sup = 81.9 (w = 170.9 <= 171.0), the washer fits inside the HEB 300 straight web depth.
    web_clash.g_sup = 81.9;
    assert!(plan(&web_clash).unwrap().is_clear());
}

#[test]
fn wrench_clearance_reports_more_severe_leg_deficit() {
    // Both legs tight: g_web = 43.0 (deficit -0.5 mm) vs g_sup = 39.0 (deficit -3.0 mm) -> support leg reported.
    let mut sup_worse = wc_a_input();
    sup_worse.g_web = 43.0;
    sup_worse.g_sup = 39.0;
    sup_worse.support_root_radius = 10.0;
    let p_sup = plan(&sup_worse).unwrap();
    assert_eq!(codes(&p_sup), vec![CleatCheckCode::WrenchClearanceTight]);
    assert_eq!(p_sup.findings[0].severity, Severity::Warning);
    assert!((p_sup.findings[0].measured - 39.0).abs() < 1e-12);
    assert!((p_sup.findings[0].required - 42.0).abs() < 1e-12);

    // Both legs tight with web leg worse: g_web = 41.0 (deficit -2.5 mm) vs g_sup = 41.5 (deficit -0.5 mm).
    let mut web_worse = sup_worse;
    web_worse.g_web = 41.0;
    web_worse.g_sup = 41.5;
    let p_web = plan(&web_worse).unwrap();
    assert_eq!(codes(&p_web), vec![CleatCheckCode::WrenchClearanceTight]);
    assert!((p_web.findings[0].measured - 41.0).abs() < 1e-12);
    assert!((p_web.findings[0].required - 43.5).abs() < 1e-12);
}

#[test]
fn r5_hostile_and_degenerate_inputs_return_refused_without_panicking() {
    let with = |f: &dyn Fn(&mut WebCleatInput)| {
        let mut x = wc_a_input();
        f(&mut x);
        x
    };
    let bad_cases = [
        with(&|x| x.n_rows = 0),
        with(&|x| x.n_rows = MAX_ROWS + 1),
        with(&|x| x.n_rows = 1000),
        with(&|x| x.beam_web_thickness = 0.0),
        with(&|x| x.beam_web_thickness = -5.0),
        with(&|x| x.beam_web_thickness = f64::NAN),
        with(&|x| x.beam_web_straight_depth = f64::INFINITY),
        with(&|x| x.pitch = 0.0),
        with(&|x| x.pitch = -60.0),
        with(&|x| x.end_distance = 0.0),
        with(&|x| x.g_web = f64::NEG_INFINITY),
        with(&|x| x.g_sup = MAX_DIMENSION + 1.0),
        with(&|x| x.gap = -1.0),
        with(&|x| x.angle_root_radius = -2.0),
        with(&|x| x.angle_leg_web = x.angle_thickness),
        with(&|x| x.angle_leg_sup = x.angle_thickness - 1.0),
        with(&|x| x.hole_diameter = 0.5),
        with(&|x| x.web_bolt_radius = 0.0),
        with(&|x| x.web_bolt_radius = 10.0),
        with(&|x| x.sup_bolt_radius = 10.5),
        with(&|x| x.sup_bolt_back_radius = 0.0),
        with(&|x| x.sup_bolt_back_radius = f64::NAN),
        with(&|x| x.sup_bolt_back_radius = 10.9),
        with(&|x| x.sup_bolt_protrusion = -0.1),
        with(&|x| x.support_height = Some(0.0)),
        with(&|x| x.socket_radius = Some(f64::NAN)),
        with(&|x| {
            x.support_kind = SupportKind::Flange;
            x.support_width = 0.0;
        }),
        with(&|x| {
            x.support_kind = SupportKind::Web;
            x.support_straight_depth = 0.0;
        }),
        with(&|x| {
            x.support_kind = SupportKind::GirderWeb;
            x.support_straight_depth = 0.0;
        }),
        with(&|x| {
            x.limits.min_edge_distance = Some(50.0);
            x.limits.max_edge_distance = Some(40.0);
        }),
        with(&|x| {
            x.limits.min_pitch = Some(100.0);
            x.limits.max_pitch = Some(80.0);
        }),
    ];
    for case in &bad_cases {
        let err = plan(case).unwrap_err();
        assert_eq!(err.operation, "web_cleat");
        assert!(!err.reason.is_empty());
    }

    // Single row with pitch = 0 is valid.
    let single_row = with(&|x| {
        x.n_rows = 1;
        x.pitch = 0.0;
    });
    let p1 = plan(&single_row).unwrap();
    assert!((p1.cleat_length - 70.0).abs() < 1e-12);
    assert_eq!(p1.row_z, vec![0.0]);
}

#[test]
fn connection_frame_wrapper_accepts_orthogonal_and_refuses_parallel_planes() {
    let f = connection_frame(&Plane::XZ, &Plane::YZ, Some(Vec3::X), Some(Vec3::Z)).unwrap();
    assert!(f.is_orthonormal());
    assert_eq!(f, CleatFrame::STANDARD);

    let err = connection_frame(&Plane::XY, &Plane::XY, None, None).unwrap_err();
    assert_eq!(err.operation, "web_cleat");
}

#[test]
fn bolt_envelope_checks_cover_pitch_far_side_gauge_and_near_side_web_fit() {
    // Adjacent row bolt envelopes overlap even when holes clear and FabricationLimits are unset.
    let mut tight_pitch = wc_a_input();
    tight_pitch.limits = FabricationLimits::default();
    tight_pitch.pitch = 25.0; // > 22 mm hole diameter, < 2 * 18.5 = 37 mm washer envelope
    let p_pitch = plan(&tight_pitch).unwrap();
    let f = p_pitch.findings.iter().find(|f| f.code == CleatCheckCode::PitchTooSmall).expect("expected PitchTooSmall");
    assert_eq!(f.severity, Severity::Error);
    assert!((f.required - 37.0).abs() < 1e-12);

    // Far-side bearing envelopes overlap across a double cleat when sup_bolt_back_radius is large.
    let mut tight_gauge = wc_a_input();
    tight_gauge.support_kind = SupportKind::Web;
    tight_gauge.limits = FabricationLimits::default();
    tight_gauge.socket_radius = None;
    tight_gauge.angle_thickness = 6.0;
    tight_gauge.angle_root_radius = 0.0;
    tight_gauge.hole_diameter = 14.0;
    tight_gauge.web_bolt_radius = 12.0;
    tight_gauge.sup_bolt_radius = 12.0;
    tight_gauge.sup_bolt_back_radius = 25.0;
    tight_gauge.g_sup = 20.0; // w = 7.1 + 40 = 47.1 < 2 * 25 = 50.0
    let p_gauge = plan(&tight_gauge).unwrap();
    let f = p_gauge.findings.iter().find(|f| f.code == CleatCheckCode::GaugeTooSmall).expect("expected GaugeTooSmall");
    assert_eq!(f.severity, Severity::Error);
    assert!((f.required - 50.0).abs() < 1e-12);

    // Near-side support bolt radius larger than back radius still catches support-web flange interference.
    let mut near_web = wc_a_input();
    near_web.support_kind = SupportKind::Web;
    near_web.limits = FabricationLimits::default();
    near_web.support_thickness = 11.0;
    near_web.support_root_radius = 0.0;
    near_web.angle_leg_sup = 95.0;
    near_web.g_sup = 80.0; // offset = 3.55 + 80 = 83.55; half_depth = 104
    near_web.sup_bolt_radius = 25.0; // 83.55 + 25 = 108.55 > 104
    near_web.sup_bolt_back_radius = 18.5; // 83.55 + 18.5 = 102.05 <= 104
    let p_web = plan(&near_web).unwrap();
    let f = p_web.findings.iter().find(|f| f.code == CleatCheckCode::SupportWebBoltFit).expect("expected SupportWebBoltFit");
    assert_eq!(f.severity, Severity::Error);
    assert!((f.required - 158.0).abs() < 1e-12);
}

#[test]
fn girder_web_checks_cleat_length_and_vertical_bolts_without_lateral_width_limit() {
    // Girder web with straight depth 159 mm and 2-row reference cleats (187.1 mm wide, 130 mm long):
    // sideways width exceeds 159 mm, which is valid on a girder web because flanges sit above and below.
    let mut fits = wc_a_input();
    fits.support_kind = SupportKind::GirderWeb;
    fits.support_thickness = 11.0;
    fits.support_straight_depth = 159.0;
    fits.support_height = None;
    fits.n_rows = 2; // cleat_length = 60 + 70 = 130 <= 159; overall_width = 187.1 > 159
    let p_fits = plan(&fits).unwrap();
    assert!(p_fits.is_clear(), "{:?}", p_fits.findings);
    assert!((p_fits.cleat_length - 130.0).abs() < 1e-12);
    assert!((p_fits.extents.overall_width - 187.1).abs() < 1e-12);

    // 3-row reference cleats (190 mm long) on the same 159 mm girder web fail with GirderWebTooShallow
    // and never emit sideways SupportWebTooNarrow or SupportWebBoltFit (vertical span is 157 <= 159).
    let mut too_tall = fits;
    too_tall.n_rows = 3; // cleat_length = 190 > 159; vertical_bolt_span = 120 + 37 = 157 <= 159
    let p_tall = plan(&too_tall).unwrap();
    assert_eq!(codes(&p_tall), vec![CleatCheckCode::GirderWebTooShallow]);
    assert_eq!(p_tall.findings[0].severity, Severity::Error);
    assert!((p_tall.findings[0].measured - 190.0).abs() < 1e-12);
    assert!((p_tall.findings[0].required - 159.0).abs() < 1e-12);

    // With tight end distance and large far-side washers, a cleat whose length fits (150 <= 159)
    // still catches vertical washer interference against the girder's top/bottom root fillets (170 > 159).
    let mut bolt_overflow = fits;
    bolt_overflow.limits = FabricationLimits::default();
    bolt_overflow.n_rows = 2;
    bolt_overflow.pitch = 120.0;
    bolt_overflow.end_distance = 15.0; // cleat_length = 150 <= 159
    bolt_overflow.sup_bolt_back_radius = 25.0; // vertical_bolt_span = 120 + 50 = 170 > 159
    let p_bolt = plan(&bolt_overflow).unwrap();
    assert_eq!(codes(&p_bolt), vec![CleatCheckCode::SupportWebBoltFit]);
    assert_eq!(p_bolt.findings[0].severity, Severity::Error);
    assert!((p_bolt.findings[0].measured - 170.0).abs() < 1e-12);
    assert!((p_bolt.findings[0].required - 159.0).abs() < 1e-12);
}
