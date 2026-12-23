//! The rounds that overflow go first, and the rounds that go second meet them as one blend:
//! [`solidcore_ops::blend`] hands its second pass the faces its first made (the kernel's
//! `FilletSession::add_earlier_pass_face`), so a round running on into a first round's end
//! is not capped at a smooth vertex. On SolidCraft's own inputs (the kernel's issue 2364
//! files, its rig's blend-call dumps): the plate (fillets/5158) and the notched block
//! (fillets/1080). Each value is the kernel's own two-pass build of the same rounds
//! (`crates/solidcore/tests/issue_2364_alpha1_ends.rs`); with the cap the plate has 2 pi - 16/3
//! more and the block 15 faces. Its own test binary: the fix set is the process kernel's.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test helpers

/// #16735's leak checks on a body read into the kernel: test code measuring geometry, which
/// this crate itself does not (docs/layers.md §4).
#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

#[path = "../../solidcore/tests/support/volume_leak.rs"]
#[allow(clippy::disallowed_methods)]
mod volume_leak;

use solidcore::geom::attribute::AttributeStore;
use solidcore::kernel::Kernel;
use solidcore::query::api_queries::edge_closest_point;
use solidcore::topology::api_files::read_brep_from_file;
use solidcore::topology::brep::p10::TopologyEnv;
use solidcore::topology::loopuse;
use solidcore::topology::topology::NotifyRecords;
use solidcore::Vec3;
use solidcore_ops::{blend, session, Blend, Body, CheckLevel, Corners};

const PLATE: &[u8] =
    include_bytes!("../../solidcore/tests/data/issue_2364_solidcraft_5158_plate.smb");
const NOTCHED: &[u8] =
    include_bytes!("../../solidcore/tests/data/issue_2364_solidcraft_1080_notched_block.smb");

/// SolidCraft's rig set at the time of the kernel's check: every fix but those listed.
fn fixes() {
    let off = ["fillet_round_on_round_as_definition"];
    let on = solidcore::kernel::UpstreamFixes::NAMES
        .iter()
        .copied()
        .filter(|n| !off.contains(n));
    session::set_thread_fixes(on).unwrap();
}

/// The index of the edge nearest each point, read as `Body::from_smb` reads the file (the same
/// order).
fn edges_at(bytes: &[u8], at: &[[f64; 3]]) -> Vec<usize> {
    let mut k = Kernel::default();
    let mut attributes = AttributeStore::default();
    let mut records = NotifyRecords::new();
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut attributes,
        key_of: &loopuse::notify_ref,
        records: &mut records,
        next_key: 1 << 50,
    };
    let b = read_brep_from_file(&mut k, Some(bytes.to_vec()), false, false, &mut env).unwrap();
    at.iter()
        .map(|p| {
            let q = Vec3::new(p[0], p[1], p[2]);
            let d =
                |e| edge_closest_point(&k, &b, e, q).map_or(f64::INFINITY, |c| c.closest.distance);
            let list = b.edge_list();
            (0..list.len())
                .min_by(|&i, &j| d(list[i]).total_cmp(&d(list[j])))
                .unwrap()
        })
        .collect()
}

/// The tolerance of the edge at index `i`, read as [`edges_at`] reads the file.
fn edge_tolerance(bytes: &[u8], i: usize) -> f64 {
    let mut k = Kernel::default();
    let mut attributes = AttributeStore::default();
    let mut records = NotifyRecords::new();
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut attributes,
        key_of: &loopuse::notify_ref,
        records: &mut records,
        next_key: 1 << 50,
    };
    let b = read_brep_from_file(&mut k, Some(bytes.to_vec()), false, false, &mut env).unwrap();
    solidcore::topology::edge::tolerance(&b, b.edge_list()[i]).unwrap()
}

fn rounded(bytes: &[u8], at: &[[f64; 3]], r: f64) -> (usize, f64, Vec<bool>) {
    fixes();
    let edges = edges_at(bytes, at);
    let b = Body::from_smb(bytes.to_vec(), false).unwrap();
    let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    (
        b.counts().unwrap()[0],
        b.volume(1e-8).unwrap(),
        made.dropped,
    )
}

/// The plate's two top edges rounded r 2 in one call: the hole-side edge (-15, 0, 2)
/// overflows and goes first, the other's round meets it as one blend. 8 faces, the kernel's
/// two passes' 1681.903764986 (the closed form 1681.903758348; capped, 1682.853610631) until
/// `brep_volume` closed tolerant edges' gaps (#16735): the 2.0e-8 excess was its leak, and the
/// body is now the closed form to 1.2e-11 (MEASURED).
#[test]
fn the_plate_s_second_round_meets_the_first() {
    let (faces, v, dropped) = rounded(PLATE, &[[-15.0, 0.0, 2.0], [0.0, 15.5, 2.0]], 2.0);
    assert_eq!(faces, 8, "8 as one blend; 10 with the smooth-vertex caps");
    assert!((v - 1_681.903_758_348).abs() <= 1e-10 * v, "{v}");
    assert_eq!(dropped, vec![false, false]);
}

/// The notched block's top outline R8 in one call: the front and right edges (over the
/// notch) go first, then the back and left meet them. 13 faces, 10198.718249145 (capped, 15
/// faces and 10320.299091700) until `brep_volume` closed tolerant edges' gaps (#16735): the
/// 2.1e-8 excess was its leak, and the body is now the closed form 10198.718038816 to 5.8e-12
/// (MEASURED, `issue_2364_alpha1_ends`).
#[test]
fn the_notched_block_s_second_rounds_meet_the_first() {
    let at = [
        [20.0, 0.0, 10.0],
        [40.0, 15.0, 10.0],
        [20.0, 30.0, 10.0],
        [0.0, 15.0, 10.0],
    ];
    let (faces, v, dropped) = rounded(NOTCHED, &at, 8.0);
    assert_eq!(faces, 13, "13 as one blend; 15 with the smooth-vertex caps");
    assert!((v - 10_198.718_038_816).abs() <= 1e-10 * v, "{v}");
    assert_eq!(dropped, vec![false; 4]);
}

/// A 60 x 40 plate with corners of radius 8, `h` thick, and its top outline: its four sides and
/// four corner arcs, one tangent chain (tangency-labs/solidcraft#10843: a mask's 1.1 rim with a
/// 1.3 round round its top).
fn rounded_plate(h: f64) -> (Body, Vec<usize>) {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    };
    let arc = |c: [f64; 2], start: f64| Curve::Arc {
        center: [c[0], c[1], 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 8.0,
        start,
        end: start + FRAC_PI_2,
    };
    let profile = [
        line([-22.0, -20.0], [22.0, -20.0]),
        arc([22.0, -12.0], -FRAC_PI_2),
        line([30.0, -12.0], [30.0, 12.0]),
        arc([22.0, 12.0], 0.0),
        line([22.0, 20.0], [-22.0, 20.0]),
        arc([-22.0, 12.0], FRAC_PI_2),
        line([-30.0, 12.0], [-30.0, -12.0]),
        arc([-22.0, -12.0], PI),
    ];
    let b = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        h,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let s = 8.0 * FRAC_1_SQRT_2;
    let at: Vec<[f64; 3]> = [
        [0.0, -20.0],
        [30.0, 0.0],
        [0.0, 20.0],
        [-30.0, 0.0],
        [22.0 + s, -12.0 - s],
        [22.0 + s, 12.0 + s],
        [-22.0 - s, 12.0 + s],
        [-22.0 - s, -12.0 - s],
    ]
    .iter()
    .map(|p| [p[0], p[1], h])
    .collect();
    let edges = edges_at(&b.to_smb(false).unwrap(), &at);
    (b, edges)
}

/// The section a round of radius `r` takes off a right-angled edge of a wall `h` high, its
/// area and its first moment about the wall: the region between the edge and the arc, whose
/// distance from the wall at height `w` is `r - sqrt(r^2 - t^2)`, `t = w - h + r`, over the
/// wall (`t >= 0`). Past `r = h` the arc runs below the wall's foot and is cut there. With
/// `F(t) = (t sqrt(r^2 - t^2) + r^2 asin(t / r)) / 2` (the integral of `sqrt(r^2 - t^2)`) and
/// `a = max(r - h, 0)`, the area is `r (r - a) - (pi r^2 / 4 - F(a))` and the moment half the
/// integral of the distance squared, `2 r^2 (r - a) - (r^3 - a^3) / 3 - 2 r (pi r^2 / 4 -
/// F(a))`.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn round_section(r: f64, h: f64) -> (f64, f64) {
    let a = (r - h).max(0.0);
    let f = |t: f64| (t * (r * r - t * t).sqrt() + r * r * (t / r).asin()) / 2.0;
    let under = std::f64::consts::PI * r * r / 4.0 - f(a);
    let area = r * (r - a) - under;
    let moment = (2.0 * r * r * (r - a) - (r * r * r - a * a * a) / 3.0 - 2.0 * r * under) / 2.0;
    (area, moment)
}

/// The plate `h` thick with its whole top outline rounded `r`: the sides, 2 (44 + 24) = 136
/// long, each lose the section; the corner arcs, a whole circle of radius 8 about their axes
/// together, lose it turned about them (Pappus: 2 pi (8 area - moment)).
fn rounded_plate_volume(r: f64, h: f64) -> f64 {
    use std::f64::consts::PI;
    let (area, moment) = round_section(r, h);
    h * (2400.0 - (4.0 - PI) * 64.0) - 136.0 * area - 2.0 * PI * (8.0 * area - moment)
}

/// tangency-labs/solidcraft#10843: the 1.1 plate's top outline rounded past its thickness in one
/// call. Each round overflows the wall below it, whose foot is a cliff: the round is built on the
/// walls continued and trimmed where it crosses the bottom face, so the walls go and the sharp
/// edge moves down to the bottom (generic-blend.md §3.4). Each of the eight edges is first
/// classified alone, and a corner arc alone, its ends running on into unrounded sides, fails in
/// its trace (no section points, status 1001): that failure was the answer for the whole outline,
/// "Fillet Surface Computation Failure", though the outline together builds. An edge that cannot
/// be classified alone now goes as the first call found it, here with the others, in one pass. At
/// 1.0 and 1.1 the round stays on the walls and builds as before. The volume is the closed form
/// at each radius (`rounded_plate_volume`; MEASURED within 1e-15 of it).
#[test]
fn a_plate_s_whole_top_rounded_past_its_thickness_is_trimmed_at_its_bottom() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let h = 1.1;
    for r in [1.0, 1.1, 1.3, 2.0] {
        let (b, edges) = rounded_plate(h);
        let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        assert_eq!(made.dropped, vec![false; 8], "r {r}");
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        assert_eq!(b.solid_count().unwrap(), 1, "r {r}");
        let (v, want) = (b.volume(1e-8).unwrap(), rounded_plate_volume(r, h));
        assert!((v - want).abs() <= 1e-10 * want, "r {r}: {v}, want {want}");
    }
}

/// A plate 60 x 40 x 20 with a ball of radius `r` cut out of its top, the ball's centre in the
/// top face `gap` from the plate's side at `side` degrees about z (a multiple of 90), and the
/// indices of the pocket's rim's arcs.
#[allow(clippy::disallowed_methods)] // the test's own set-up, not ops computing geometry
fn open_ball_pocket(r: f64, gap: f64, side: f64) -> (Body, Vec<usize>) {
    let (sin, cos) = side.to_radians().sin_cos();
    let centre = [(30.0 - gap) * cos.round(), (20.0 - gap) * sin.round(), 20.0];
    let plate = solidcore_ops::make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 20.0]).unwrap();
    let ball = solidcore_ops::make_sphere(centre, r).unwrap();
    let b = solidcore_ops::boolean::boolean(plate, ball, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let at: Vec<[f64; 3]> = (0..72)
        .map(|i| {
            let (s, c) = f64::from(5 * i + 2).to_radians().sin_cos();
            [centre[0] + r * c, centre[1] + r * s, 20.0]
        })
        .filter(|p| p[0].abs() < 30.0 && p[1].abs() < 20.0)
        .collect();
    let mut edges = edges_at(&b.to_smb(false).unwrap(), &at);
    edges.sort_unstable();
    edges.dedup();
    (b, edges)
}

/// What a chamfer `d` takes off the rim of [`open_ball_pocket`]: at the depth `z` the chamfer's
/// cone has a circle that runs from `r + d` on the face to `r cos(t)` at `r sin(t)`, the chord
/// `d` from the rim round the ball (`t = 2 asin(d / 2r)`), and the ball one of radius
/// `sqrt(r^2 - z^2)`; both are cut off at the side, `gap` from the centre. Simpson's rule over
/// the depth.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn open_ball_pocket_chamfer(r: f64, gap: f64, d: f64) -> f64 {
    let inside = |rho: f64| {
        let past = if rho > gap {
            rho * rho * (gap / rho).acos() - gap * (rho * rho - gap * gap).sqrt()
        } else {
            0.0
        };
        std::f64::consts::PI * rho * rho - past
    };
    let (sin, cos) = (2.0 * (d / (2.0 * r)).asin()).sin_cos();
    let n = 20_000;
    let step = r * sin / f64::from(n);
    (0..=n)
        .map(|i| {
            let weight = match i {
                0 => 1.0,
                _ if i == n => 1.0,
                _ if i % 2 == 1 => 4.0,
                _ => 2.0,
            };
            let z = step * f64::from(i);
            let cone = r + d + (r * cos - r - d) * z / (r * sin);
            weight * step / 3.0 * (inside(cone) - inside((r * r - z * z).sqrt()))
        })
        .sum()
}

/// Chamfers the pocket's rim by `d` and holds the result to the closed form, with one face more
/// for each of the rim's arcs and no other.
fn chamfer_open_ball_pocket(r: f64, gap: f64, side: f64, d: f64) {
    let case = format!("ball {r}, {gap} from the side at {side} degrees, chamfer {d}");
    let (b, edges) = open_ball_pocket(r, gap, side);
    let (faces, before) = (b.counts().unwrap()[0], b.volume(1e-10).unwrap());
    let sizes = vec![d; edges.len()];
    let refused = blend(&b, Blend::Chamfer, &edges, &sizes, &[], Corners::Filled).err();
    assert!(refused.is_none(), "{case}: {refused:?}");
    assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{case}");
    let (taken, want) = (
        before - b.volume(1e-10).unwrap(),
        open_ball_pocket_chamfer(r, gap, d),
    );
    assert!(
        (taken - want).abs() <= 1e-6 * want,
        "{case}: it took off {taken}, not {want}"
    );
    assert_eq!(b.counts().unwrap()[0], faces + edges.len(), "{case}");
}

/// The rim of a ball's pocket that opens through a plate's side, chamfered so wide that the
/// chamfer's edge on the ball no longer reaches the side while the ball still does (#32020): the
/// chamfer takes the whole edge between the ball and the side, and its two ends meet past it.
/// Each end was closed with a flat cap where its edge on the ball comes nearest the side: a thin
/// piece of wall between the two caps stayed, or a wall of no thickness where they coincide. On
/// the sides away from the ball's seam; at every side, as the app builds it:
/// `kernel-solidcore`'s `a_chamfer_past_a_ball_pocket_s_opening_leaves_no_wall_in_it`.
#[test]
fn a_chamfer_past_a_ball_pocket_s_opening_leaves_no_wall_in_it() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    for side in [90.0, 180.0, 270.0] {
        for d in [3.3, 3.5, 3.8] {
            chamfer_open_ball_pocket(5.0, 4.0, side, d);
        }
    }
}

/// The same plate's front side alone, rounded 1.3, is refused naming the radius that fits: its
/// round would overflow the wall and run on past its ends onto the corners' cylindrical walls,
/// which do not cut it (an open end is cut only by a plane). A radius that fits keeps its rail
/// on the wall, so is under the thickness: the kernel's estimate is the thickness less the fit
/// margin (a thousand of the edge's tolerances, 0.01 here), 1.09, and the size named is the
/// one next under the thickness that a search for the largest takes (its steps are 0.001 for
/// a round asked at 1.3), 1.099, which builds (#27832: the refusal named 1.09 and the search
/// then built 1.099).
#[test]
fn a_plate_s_side_alone_rounded_past_its_thickness_is_refused_naming_its_thickness() {
    use solidcore_ops::{Error, FitKind};
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let h = 1.1;
    let (b, edges) = rounded_plate(h);
    let front = edges[0];
    let size = match blend(&b, Blend::Round, &[front], &[1.3], &[], Corners::Filled) {
        Err(Error::TooLarge {
            size,
            kind: FitKind::Radius,
            ..
        }) => size,
        other => panic!("{other:?}"),
    };
    let margin = 1000.0 * edge_tolerance(&b.to_smb(false).unwrap(), front);
    let step = solidcore_ops::fit_step(1.3);
    assert!(step < margin, "{step} {margin}");
    assert!(
        (size - (h - step)).abs() <= 1e-10,
        "{size} against {}",
        h - step
    );
    blend(&b, Blend::Round, &[front], &[size], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(b.solid_count().unwrap(), 1);
}

/// A single corner arc on the same plate should give the usable radius when the
/// rolling ball would carry its rail past the bottom.
#[test]
fn a_plate_s_corner_arc_alone_reports_the_radius_that_fits() {
    use solidcore_ops::{Error, FitKind, RoomReason};
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let h = 1.1;
    let (b, edges) = rounded_plate(h);
    let arc = edges[4];
    let size = match blend(&b, Blend::Round, &[arc], &[1.3], &[], Corners::Filled) {
        Err(Error::TooLarge {
            size,
            kind: FitKind::Radius,
            why: Some(RoomReason::RailLeavesFace),
            ..
        }) => size,
        other => panic!("{other:?}"),
    };
    // under the thickness by a step of a search for the largest (0.001 for a round asked at
    // 1.3), not by the kernel's margin (0.01), which that search then passed (#27832)
    let margin = 1000.0 * edge_tolerance(&b.to_smb(false).unwrap(), arc);
    assert!(size > h - margin && size < h, "size {size}");
    assert!((size - 1.099).abs() <= 1e-12, "size {size}");
    let made = blend(&b, Blend::Round, &[arc], &[size], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, vec![false]);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(b.solid_count().unwrap(), 1);
}

#[test]
fn a_bore_near_the_corner_blocks_the_wall_height_certificate() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{make_cylinder, BooleanOp, Error, FitKind};

    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let (plate, _) = rounded_plate(1.1);
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    let z = 7.4 * diagonal;
    let bore = make_cylinder([22.0 + z, -12.0 - z, -1.0], 0.18, 3.0).unwrap();
    let plate = boolean(plate, bore, BooleanOp::Subtract).unwrap().unwrap();
    let corner = [22.0 + 8.0 * diagonal, -12.0 - 8.0 * diagonal, 1.1];
    let arc = edges_at(&plate.to_smb(false).unwrap(), &[corner])[0];
    let refusal = blend(&plate, Blend::Round, &[arc], &[1.3], &[], Corners::Filled).unwrap_err();
    if let Error::TooLarge {
        size,
        kind: FitKind::Radius,
        ..
    } = refusal
    {
        assert!(
            (size - 1.09).abs() > 1e-9,
            "the cap rail meets the bore before the wall's foot sets its limit"
        );
    }
}

/// A round whose G^n section certificate starts with every first span unproved builds within
/// its work budget (SolidCraft's fuzz `atomic_commands`, seed 2: its body `b27` as the rig's
/// export gives it, edges 28 and 22 of the five-edge tangent chain at their record indices,
/// rounded 2.99). Edge 28's face is a 3 mm round already in the body, so the ball's offset tube
/// is 0.01 across, near the focal distance. Before the certificate kept the offset's
/// cancellation there (#16652), its spans stayed unproved: without a budget it certified after
/// 1,271 halvings (about 450 s, measured 2026-11-11) and the operation then failed with status
/// 1001; with this budget it was refused at 123 halvings (165 stations). It now certifies
/// within the budget, and the round builds a valid body. No real round is refused end to end
/// any more: the refusal itself is covered by the kernel's tests on synthetic rounds
/// (`blend::fillet_section::section`, `work_budget_case` and `budget_round`) and by
/// `blend::tests::a_certificate_past_its_budget_is_refused_as_not_certified`. A guard
/// cancels the round after five minutes, so a certificate that stops being held to its budget
/// fails the test instead of running on.
#[test]
fn the_fuzz_round_near_a_focal_distance_builds_within_its_budget() {
    use solidcore_ops::blend::{blend_ordered, BlendOptions};
    use std::io::Read;
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let gz: &[u8] = include_bytes!("data/atomic_seed2_b27.bodies.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(gz)
        .read_to_string(&mut text)
        .unwrap();
    let mut records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: solidcore_record::brep::Brep =
        serde_json::from_value(records["b27"].take()).unwrap();
    let (input, order) = Body::from_record(&record, true).unwrap();
    let v0 = input.volume(1e-8).unwrap();
    // 5,577.325354466 with the integrator before #16735, which leaked through the tolerant
    // edges' gaps; with them closed it reads 1.3e-5 lower (MEASURED: no closed form). The move
    // is checked on the body: within its old leak bound, and origin-free.
    assert!((v0 - 5_577.325_341_277_863).abs() <= 1e-9 * v0, "{v0}");
    {
        let mut k = Kernel::default();
        let mut b = volume_leak::read_smb(&mut k, &input.to_smb(false).unwrap(), false);
        volume_leak::assert_moved_by_the_old_leak(&k, &mut b, 5_577.325_354_466, v0, 1e-8);
    }
    let (body, order) = input.copy_with_order(&order).unwrap();
    // a guard: a certificate that is not held to its budget is cancelled after five minutes
    // (and the test fails, Cancelled), instead of running on for hours. Held to it, the round
    // built in 74 to 85 s (goldens profile, a loaded 32-thread box, 2026-11-15)
    let token = solidcore_ops::cancel::CancelToken::default();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let guard = {
        let token = token.clone();
        std::thread::spawn(move || {
            if done_rx
                .recv_timeout(std::time::Duration::from_secs(300))
                .is_err()
            {
                token.cancel();
            }
        })
    };
    let r = solidcore_ops::cancel::within(&token, || {
        blend_ordered(
            &body,
            &order,
            Blend::Round,
            &[28, 22],
            &[2.99],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        )
    });
    let _ = done_tx.send(());
    guard.join().unwrap();
    r.unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(body.counts().unwrap()[0], 16);
    // the round removes 26.371 of 5,577.325. Tolerance chosen, not derived: 1e-6 of the
    // volume (0.0056), far above the volume integral's 1e-8 accuracy and small station moves
    // a later certificate may make, and some 5,000 times below what the round removes
    let v = body.volume(1e-8).unwrap();
    assert!((v - 5_550.953_986_400).abs() <= 1e-6 * v, "{v}");
}

/// tangency-labs/solidcraft#37198: a bar 30 long (x from -15 to 15) whose side leans out, turns up
/// through an arc of radius 4.35 and goes on as an upright wall at y = 20.35; with `stepped`, its
/// end x = 15 is cut back above z = 32, across the arc, by a step leaning 45 degrees.
#[allow(clippy::disallowed_methods)] // the test's own set-up, not ops computing geometry
fn bar_with_a_narrow_round(stepped: bool) -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    let along_x = |points: &[[f64; 2]]| -> Vec<Curve> {
        points
            .windows(2)
            .map(|w| Curve::Line {
                start: [-15.0, w[0][0], w[0][1]],
                end: [-15.0, w[1][0], w[1][1]],
            })
            .collect()
    };
    let mut profile = along_x(&[[-4.0, 9.0], [-0.85, 9.0], [19.15, 30.0]]);
    profile.push(Curve::Arc {
        center: [-15.0, 16.0, 33.0],
        axis: [1.0, 0.0, 0.0],
        reference: [0.0, 1.0, 0.0],
        radius: 4.35,
        start: -(3.0_f64.atan2(3.15)),
        end: 0.0,
    });
    profile.extend(along_x(&[
        [20.35, 33.0],
        [20.35, 56.0],
        [-4.0, 56.0],
        [-4.0, 9.0],
    ]));
    let bar = extrude(
        &profile,
        [1.0, 0.0, 0.0],
        30.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    if stepped {
        cut_step(bar)
    } else {
        bar
    }
}

/// `bar` ([`bar_with_a_narrow_round`]) with its step cut.
fn cut_step(bar: Body) -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    let corners = [
        [10.0, 37.0],
        [10.0, 57.0],
        [16.0, 57.0],
        [16.0, 31.0],
        [10.0, 37.0],
    ];
    let profile: Vec<Curve> = corners
        .windows(2)
        .map(|w| Curve::Line {
            start: [w[0][0], -5.0, w[0][1]],
            end: [w[1][0], -5.0, w[1][1]],
        })
        .collect();
    let step = extrude(
        &profile,
        [0.0, 1.0, 0.0],
        27.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    solidcore_ops::boolean::boolean(bar, step, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// tangency-labs/solidcraft#37198: the end edges of the leaning side and of the arc over it, rounded
/// together. The leaning side's round overflows its face and goes first; carried on straight past the
/// arc's edge into the step, it takes that edge whole. At 1 one pass over both builds, so both are
/// rounded and neither is `dropped`: the same volume as the bar without its step, its whole end
/// outline rounded on that side, and the step cut after. At 2.3 and 2.4 the arc's own round does not
/// fit, so the leaning side's round stands as it is built alone, and the arc's pick is `dropped`.
#[test]
fn a_round_that_runs_on_into_an_arc_rounds_it_too_where_that_builds() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let leaning = [15.0, 9.15, 19.5];
    let on_arc = [15.0, 19.825, 30.928];
    for r in [2.3, 2.4] {
        let volumes: Vec<f64> = [&[on_arc, leaning][..], &[leaning][..]]
            .into_iter()
            .map(|picks| {
                let b = bar_with_a_narrow_round(true);
                let edges = edges_at(&b.to_smb(false).unwrap(), picks);
                let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
                let taken: Vec<bool> = picks.iter().map(|&p| p == on_arc).collect();
                assert_eq!(made.dropped, taken, "r {r}");
                assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
                b.volume(1e-8).unwrap()
            })
            .collect();
        let (v, alone) = (volumes[0], volumes[1]);
        assert!(
            (v - alone).abs() <= 1e-10 * alone,
            "r {r}: {v}, alone {alone}"
        );
    }
    let b = bar_with_a_narrow_round(true);
    let edges = edges_at(&b.to_smb(false).unwrap(), &[on_arc, leaning]);
    let made = blend(&b, Blend::Round, &edges, &[1.0], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, vec![false, false]);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let whole = bar_with_a_narrow_round(false);
    let outline = edges_at(
        &whole.to_smb(false).unwrap(),
        &[on_arc, leaning, [15.0, 20.35, 45.0]],
    );
    blend(&whole, Blend::Round, &outline, &[1.0], &[], Corners::Filled).unwrap();
    let (v, want) = (
        b.volume(1e-8).unwrap(),
        cut_step(whole).volume(1e-8).unwrap(),
    );
    assert!((v - want).abs() <= 1e-8 * want, "{v}, want {want}");
}

/// tangency-labs/solidcraft#38050: a 60 x 30 x 10 block with a slot cut through it along y, leaning
/// `deg` degrees up from x (`sin`, `cos` its direction), `w` wide, the centres of its two round ends
/// at `low` and `high` in the front plane. The slot cuts the top front edge in two.
#[allow(clippy::disallowed_methods)] // the test's own set-up, not ops computing geometry
fn block_with_a_leaning_slot(
    [low, high]: [[f64; 2]; 2],
    [sin, cos]: [f64; 2],
    deg: f64,
    w: f64,
) -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    use std::f64::consts::{FRAC_PI_2, PI};
    let h = 0.5 * w;
    let lean = deg.to_radians();
    // `side` 1 is the wall over the slot's middle line, -1 the one under it
    let at = |c: [f64; 2], side: f64| [c[0] - side * h * sin, 40.0, c[1] + side * h * cos];
    let round_end = |c: [f64; 2], start: f64| Curve::Arc {
        center: [c[0], 40.0, c[1]],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: h,
        start,
        end: start + PI,
    };
    let profile = [
        Curve::Line {
            start: at(low, -1.0),
            end: at(high, -1.0),
        },
        round_end(high, lean - FRAC_PI_2),
        Curve::Line {
            start: at(high, 1.0),
            end: at(low, 1.0),
        },
        round_end(low, lean + FRAC_PI_2),
    ];
    let slot = extrude(
        &profile,
        [0.0, -1.0, 0.0],
        50.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let block = solidcore_ops::make_box([0.0; 3], [60.0, 30.0, 10.0]).unwrap();
    solidcore_ops::boolean::boolean(block, slot, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// tangency-labs/solidcraft#38050: both pieces of an edge a leaning slot cuts in two, rounded
/// together and one at a time. At 45 degrees the right piece ends on the slot's upper round end,
/// whose axis is at z = 11.121 and which the flat wall takes over from at z = 9.707. A round of 1
/// touches the front face at z = 9, under that round end's lowest point (z = 9.121): its contact
/// line never meets the round end's surface, but ends on the flat wall the round end runs on into.
/// The same holds for a round of 2 at 30 and 45 degrees, and for none of the others.
///
/// The volumes are integrals over z of the slot's outline. With `a(z)` and `b(z)` where the slot
/// begins and ends at height z (on a round end's circle or a flat wall), the slot takes
/// `30 (b - a)`, and a round `r` takes `d(z) a(z)` from the left piece and `d(z) (60 - b(z))` from
/// the right one over `10 - r <= z <= 10`, `d = r - sqrt(r^2 - (z - 10 + r)^2)`. The two pieces
/// share nothing, so what both rounds take is the sum: 17282.009097 for the 45 degree block,
/// less 5.997736 and 5.667802, is 17270.343559.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own set-up, not ops computing geometry
fn both_pieces_of_an_edge_a_leaning_slot_cuts_are_rounded_together() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let left = [2.0, 0.0, 10.0];
    let right = [58.0, 0.0, 10.0];
    let half = std::f64::consts::FRAC_1_SQRT_2;
    // sin 60 = cos 30, and sin 15 = (sqrt 6 - sqrt 2) / 4, cos 15 = (sqrt 6 + sqrt 2) / 4
    let long = 0.5 * 3.0_f64.sqrt();
    let (six, two) = (6.0_f64.sqrt(), 2.0_f64.sqrt());
    let at_15 = [0.25 * (six - two), 0.25 * (six + two)];
    // the round ends' centres 3 either way of (30, 9)
    let about = |[sin, cos]: [f64; 2]| {
        [
            [30.0 - 3.0 * cos, 9.0 - 3.0 * sin],
            [30.0 + 3.0 * cos, 9.0 + 3.0 * sin],
        ]
    };
    let at_45 = ([[27.879, 6.879], [32.121, 11.121]], [half, half], 45.0);
    let at_15 = (about(at_15), at_15, 15.0);
    let at_30 = (about([0.5, long]), [0.5, long], 30.0);
    let at_60 = (about([long, 0.5]), [long, 0.5], 60.0);
    let both = &[left, right][..];
    for ((centres, lean, deg), r, picks, want) in [
        (at_45, 1.0, both, 17_270.343_559),
        (at_45, 1.0, &[left][..], 17_276.011_361),
        (at_45, 1.0, &[right][..], 17_276.341_295),
        (at_45, 2.0, both, 17_235.352_711),
        (at_45, 2.0, &[right][..], 17_259.151_926),
        (at_30, 2.0, both, 17_183.542_206),
        (at_15, 1.0, both, 17_163.219_880),
        (at_15, 2.0, both, 17_130.519_335),
        (at_60, 1.0, both, 17_301.055_469),
        (at_60, 2.0, both, 17_265.400_749),
    ] {
        let b = block_with_a_leaning_slot(centres, lean, deg, 4.0);
        let edges = edges_at(&b.to_smb(false).unwrap(), picks);
        let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled);
        let made = made.unwrap_or_else(|e| panic!("{deg} degrees, r {r}, {picks:?}: {e}"));
        assert_eq!(
            made.dropped,
            vec![false; picks.len()],
            "{deg} degrees, r {r}"
        );
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "{deg} degrees, r {r}, {picks:?}"
        );
        let v = b.volume(1e-8).unwrap();
        assert!(
            (v - want).abs() <= 1e-7 * want,
            "{deg} degrees, r {r}, {picks:?}: {v}, want {want}"
        );
    }
}

/// tangency-labs/solidcraft#38235: the edge pieces a leaning slot leaves, chamfered. The left piece
/// ends in a thin edge over the slot's upper flat wall, and the chamfer reaches below that wall's
/// lower end, where the wall runs on into the slot's round end. The chamfer was cut off along the
/// flat wall carried on past there, inside the material, and a wedge under it stayed standing.
///
/// Each case is the slot's width, its lean in degrees, the chamfer, the height of the slot's middle
/// (at x = 30) and the length between the centres of its round ends. The volumes are the block's
/// with the slot, `30 (60 - (b - a))` over z, less `(d - (10 - z)) a` for the left piece and
/// `(d - (10 - z)) (60 - b)` for the right one over the chamfer's height, with `a(z)` and `b(z)`
/// where the slot begins and ends: the midpoint rule with 2,000,000 steps.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own set-up, not ops computing geometry
fn an_edge_a_leaning_slot_cuts_is_chamfered_down_to_the_slot_s_round_end() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let left = [2.0, 0.0, 10.0];
    let right = [58.0, 0.0, 10.0];
    for (w, deg, d, z, l, alone, both) in [
        (4.0, 15.0, 2.0, 9.0, 10.0, 16_798.819_221, 16_751.756_954),
        (4.0, 25.0, 2.0, 10.0, 10.0, 17_162.988_324, 17_109.593_788),
        (6.0, 15.0, 2.0, 8.0, 10.0, 15_774.389_588, 15_729.973_183),
        (4.0, 40.0, 2.0, 10.0, 6.0, 17_399.003_016, 17_343.636_907),
        (6.0, 40.0, 2.0, 9.0, 6.0, 16_714.962_619, 16_664.508_438),
        (
            3.41,
            -18.2,
            3.28,
            10.16,
            13.31,
            17_082.091_187,
            16_960.947_269,
        ),
        (2.25, 10.1, 3.08, 9.1, 13.24, 17_075.521_358, 16_956.114_852),
        (2.87, 18.8, 3.34, 8.54, 6.63, 17_170.689_484, 17_024.967_107),
    ] {
        let (sin, cos) = f64::to_radians(deg).sin_cos();
        let end = |s: f64| [30.0 + s * 0.5 * l * cos, z + s * 0.5 * l * sin];
        for (picks, want) in [(&[left][..], alone), (&[left, right][..], both)] {
            let b = block_with_a_leaning_slot([end(-1.0), end(1.0)], [sin, cos], deg, w);
            let edges = edges_at(&b.to_smb(false).unwrap(), picks);
            let made = blend(&b, Blend::Chamfer, &edges, &[d], &[], Corners::Filled);
            made.unwrap_or_else(|e| panic!("{w} wide, {deg} degrees, {d}, {picks:?}: {e}"));
            assert!(
                b.check(CheckLevel::All).unwrap().is_valid(),
                "{w} wide, {deg} degrees, {d}, {picks:?}"
            );
            let v = b.volume(1e-8).unwrap();
            assert!(
                (v - want).abs() <= 1e-7 * want,
                "{w} wide, {deg} degrees, {d}, {picks:?}: {v}, want {want}"
            );
        }
    }
}
