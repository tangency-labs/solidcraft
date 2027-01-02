//! #2906: rounds and chamfers on the rim of a shallow loft cut, refused (1001, or an unported
//! trim cache) since the End's trace seeds (#2500). SolidCraft's operand
//! (`data/issue_2906_slab_less_loft.smb`, its failing blend's dump): a 900 x 480 x 160 slab less
//! a loft from a 556.68 x 99 rectangle on its top face down 4 mm to an 80 x 80 square. The loft's
//! sides are ruled patches whose rows fan out, so a first-order step across a side lands far
//! along the edge: the seed of a trace with no through point, in the plane through that guess,
//! was a section 100 mm or more from the edge's end, clamped to the face's domain, and the rail
//! ran the wrong way. The section at an edge's end is in the plane through that end.
//! Its own test binary: the fix set is the process kernel's.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::print_stdout,
    clippy::disallowed_methods
)] // test: the closed forms use trigonometry
use solidcore::math::det;

mod common;

use common::{edge_at, volume};
use solidcore_ops::{blend, session, Blend, Body, CheckLevel, Corners};

/// The slab less the loft's frustum, by the prismoidal formula.
fn slab_less_loft() -> f64 {
    let (top, bottom) = (556.68 * 99.0, 80.0 * 80.0);
    let middle = (556.68 + 80.0) / 2.0 * (99.0 + 80.0) / 2.0;
    900.0 * 480.0 * 160.0 - 4.0 / 6.0 * (top + 4.0 * middle + bottom)
}

/// SolidCraft's set: every fix.
fn fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

fn operand() -> Body {
    Body::from_smb(
        include_bytes!("data/issue_2906_slab_less_loft.smb").to_vec(),
        false,
    )
    .unwrap()
}

/// `kind` size 8 on the edge through `p`, built and valid; its volume.
fn blended(kind: Blend, p: [f64; 3]) -> f64 {
    let b = operand();
    let e = edge_at(&b, p);
    blend(&b, kind, &[e], &[8.0], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{p:?}");
    volume(&b)
}

/// SolidCraft's `loft_cut_beside_round_hole`: the same cut from a pocket's floor, a hole beside it.
fn beside_a_hole() -> Body {
    Body::from_smb(
        include_bytes!("data/issue_2906_loft_cut_beside_hole.smb").to_vec(),
        false,
    )
    .unwrap()
}

/// The operand's volume to 1e-8, so the closed forms are held to 2e-10 of the body (0.014 mm3).
const TOL: f64 = 2e-10;

/// The long sides meet the floor at atan(4 / 9.5) along 80 mm. The edge runs on within the
/// tangency tolerance into the rim between two sides, so each blend ends square to its edge at
/// the smooth vertex, and adds a prism: the section between the blend and the corner.
#[test]
fn the_floor_edges_of_the_long_sides_take_their_closed_forms() {
    fixes();
    let v = slab_less_loft();
    let phi = det::atan(4.0_f64 / 9.5);
    let round = 80.0 * 64.0 * (det::tan(phi / 2.0) - phi / 2.0);
    let chamfer = 80.0 * 32.0 * det::sin(phi);
    for y in [418.84, 338.84] {
        let p = [450.0, y, 156.0];
        let r = blended(Blend::Round, p);
        assert!((r - (v + round)).abs() <= TOL * v, "{r}");
        let c = blended(Blend::Chamfer, p);
        assert!((c - (v + chamfer)).abs() <= TOL * v, "{c}");
    }
}

/// The rest of the rim's picks build, each more material than the operand: the floor's short
/// edges, and the rounds of the rim between two sides, which the same seeds stopped.
#[test]
fn the_rest_of_the_rim_builds() {
    fixes();
    let v = slab_less_loft();
    for (p, kinds) in [
        ([410.0, 378.84, 156.0], &[Blend::Round, Blend::Chamfer][..]),
        ([490.0, 378.84, 156.0], &[Blend::Round, Blend::Chamfer][..]),
        ([290.83, 423.59, 158.0], &[Blend::Round][..]),
        ([290.83, 334.09, 158.0], &[Blend::Round][..]),
        ([609.17, 423.59, 158.0], &[Blend::Round][..]),
        ([609.17, 334.09, 158.0], &[Blend::Round][..]),
    ] {
        for &kind in kinds {
            let made = blended(kind, p);
            println!("RIM {p:?} {kind:?}: {made:.6}");
            assert!(made > v, "{p:?}");
        }
    }
}

/// The same floor edges from a pocket's floor: the same closed forms on the operand's volume.
#[test]
fn the_cut_from_a_pocket_floor_takes_the_same_closed_forms() {
    fixes();
    let v = volume(&beside_a_hole());
    let phi = det::atan(4.0_f64 / 9.5);
    let round = 80.0 * 64.0 * (det::tan(phi / 2.0) - phi / 2.0);
    let chamfer = 80.0 * 32.0 * det::sin(phi);
    for y in [-61.16, -141.16] {
        for (kind, added) in [(Blend::Round, round), (Blend::Chamfer, chamfer)] {
            let b = beside_a_hole();
            let e = edge_at(&b, [450.0, y, 726.0]);
            blend(&b, kind, &[e], &[8.0], &[], Corners::Filled).unwrap();
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{y}");
            let made = volume(&b);
            assert!((made - (v + added)).abs() <= TOL * v, "{made}");
        }
    }
    for p in [[290.83, -56.41, 728.0], [609.17, -145.91, 728.0]] {
        let b = beside_a_hole();
        let e = edge_at(&b, p);
        blend(&b, Blend::Round, &[e], &[8.0], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{p:?}");
    }
}

/// tangency-labs/solidcraft#44221: a block whose corner a loft cuts, the loft's upper section
/// tangent to the block's two faces, so each edge along the loft turns smooth at its upper end
/// (0, 28, 10) or (10, 28, 15.757): the round narrows to nothing there. Its trace ran toward
/// that end, where the faces' offsets touch, and stopped short: every radius was refused.
///
/// The edge on the bottom face is the segment from (6.024695, 17, 10) of length
/// `hypot(6.024695, 11)`. At a fraction `s` of it from the top the loft leaves the face at
/// `theta = atan(v / (h cos))`, `(h, v)` its section's derivative (the lower arc's tangent
/// (0.98114, 0.19334) at 2.561 mm per section, the upper's (1, 0) at 6.0543), and a small
/// round takes `r^2 (tan(theta/2) - theta/2)` of the section; the loft's bend adds a share
/// of the order of the radius (16 % at 1 mm, 0.1 % at 0.1 mm).
#[test]
fn an_edge_that_turns_smooth_at_its_end_takes_a_round_that_narrows_to_nothing() {
    fixes();
    let operand = || {
        Body::from_smb(
            include_bytes!("data/issue_44221_loft_cut_tangent_to_faces.smb").to_vec(),
            false,
        )
        .unwrap()
    };
    let before = volume(&operand());
    let length = det::hypot(6.024695, 11.0);
    let steps = 2000_u32;
    let share: f64 = (0..steps)
        .map(|i| {
            let s = (f64::from(i) + 0.5) / f64::from(steps);
            let h = s * 2.561 * 0.98114 + (1.0 - s) * 6.0543;
            let half = det::atan(s * 2.561 * 0.19334 / (h * 11.0 / length)) / 2.0;
            det::tan(half) - half
        })
        .sum::<f64>()
        * length
        / f64::from(steps);
    for r in [0.1, 0.2, 1.0] {
        for (p, on_bottom) in [
            ([3.0123475, 22.5, 10.0], true),
            ([10.0, 22.5, 14.599382], false),
        ] {
            let b = operand();
            let e = edge_at(&b, p);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{p:?} r {r}");
            let took = before - volume(&b);
            assert!(took > 0.0, "{p:?} r {r}: {took}");
            if on_bottom {
                let want = share * r * r;
                assert!(
                    (took / want - 1.0).abs() < 0.01 + 0.2 * r,
                    "r {r}: {took} {want}"
                );
            }
        }
    }
}

/// tangency-labs/solidcraft#44221, the outline of the same cut on the block's back face: a line,
/// the loft's two arcs and a line, each tangent to the next. The side edges at (0, 28, 10) and
/// (10, 28, 15.757) start tangent and open to 11 and 19 degrees at the loft's other end, so
/// the rounds beside each end apart on it, a ten-thousandth of a millimetre at 0.2 mm and more
/// at larger sizes. Rounds from 0.13 mm were refused.
///
/// A small round takes `r^2 (cot(a / 2) - (pi - a) / 2)` of the section square to the outline, `a` the
/// angle inside the block between the back face and the wall: a right angle along the lines, and
/// along the arcs `pi / 2 - atan(m)`, `m` the wall's move into the block per unit of depth on
/// the loft's rulings. Summed over the outline (its arcs through the sketches' points) that is
/// `7.380681 r^2`; the arcs' bend takes a share of the order of the radius (0.92 % at 1 mm).
#[test]
fn the_outline_of_a_loft_cut_tangent_to_the_faces_is_rounded_past_its_corners() {
    fixes();
    let operand = || {
        Body::from_smb(
            include_bytes!("data/issue_44221_loft_cut_tangent_to_faces.smb").to_vec(),
            false,
        )
        .unwrap()
    };
    let before = volume(&operand());
    for r in [0.05, 0.1, 0.13, 0.15, 0.2, 0.35, 0.4, 1.0, 2.0] {
        let b = operand();
        let edges = [
            [-5.0, 28.0, 10.0],
            [3.020348, 28.0, 10.175591],
            [8.879102, 28.0, 12.532893],
            [10.0, 28.0, 21.878302],
        ]
        .map(|p| edge_at(&b, p));
        blend(&b, Blend::Round, &edges, &[r; 4], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        let share = (before - volume(&b)) / (7.380681 * r * r);
        assert!((1.0 - 0.0125 * r..1.0).contains(&share), "r {r}: {share}");
    }
}

/// tangency-labs/solidcraft#44221 on a real part, whose sketch leaves the loft's upper section 1.3e-5
/// radians off the bottom face's tangent at (0, 28, 9.3333): the faces cross twice there, 8e-5 mm
/// apart, so the rails ended at two places and the trace turned back 1.6e-3 mm before the end.
/// Every radius was refused.
///
/// The volume is that of the exactly tangent loft above, `r^2 (tan(theta / 2) - theta / 2)` summed
/// along the edge, with this loft's sections: the lower arc through (6.081122, 9.333333),
/// (7.069495, 9.685567) and (7.970872, 10.222661), so of tangent (0.970178, 0.242394) and length
/// 2.101852, the upper 6.054308 long from (1, 0).
#[test]
fn an_edge_that_ends_a_hair_off_smooth_takes_the_same_round() {
    fixes();
    let operand = || {
        Body::from_smb(
            include_bytes!("data/issue_44221_loft_cut_a_hair_off_tangent.smb").to_vec(),
            false,
        )
        .unwrap()
    };
    let before = volume(&operand());
    let length = det::hypot(6.081122, 11.0);
    let steps = 2000_u32;
    let share: f64 = (0..steps)
        .map(|i| {
            let s = (f64::from(i) + 0.5) / f64::from(steps);
            let h = s * 2.101852 * 0.970178 + (1.0 - s) * 6.054308;
            let half = det::atan(s * 2.101852 * 0.242394 / (h * 11.0 / length)) / 2.0;
            det::tan(half) - half
        })
        .sum::<f64>()
        * length
        / f64::from(steps);
    for r in [0.02, 0.1, 0.2, 0.5, 1.0, 2.0] {
        let b = operand();
        let e = edge_at(&b, [3.0405612, 22.5, 9.3333333]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        let took = before - volume(&b);
        assert!(took > 0.0, "r {r}: {took}");
        // (at 0.02 mm the volume's own rounding is a few hundredths of what the round takes)
        if (0.1..=1.0).contains(&r) {
            let want = share * r * r;
            assert!(
                (took / want - 1.0).abs() < 0.01 + 0.2 * r,
                "r {r}: {took} {want}"
            );
        }
    }
}

/// Writes the operand and each blended body for the PR's pictures, when asked.
#[test]
#[ignore = "writes the bodies for the PR's pictures"]
fn bodies_for_the_pictures() {
    fixes();
    let dir = std::env::var("ISSUE_2906_OUT").unwrap();
    let write = |name: &str, b: &Body| {
        std::fs::write(format!("{dir}/{name}.smb"), b.to_smb(false).unwrap()).unwrap();
    };
    write("before", &operand());
    for (name, kind, p) in [
        ("round", Blend::Round, [450.0, 418.84, 156.0]),
        ("chamfer", Blend::Chamfer, [450.0, 418.84, 156.0]),
        ("side", Blend::Round, [290.83, 423.59, 158.0]),
    ] {
        let b = operand();
        let e = edge_at(&b, p);
        blend(&b, kind, &[e], &[8.0], &[], Corners::Filled).unwrap();
        write(name, &b);
    }
}
