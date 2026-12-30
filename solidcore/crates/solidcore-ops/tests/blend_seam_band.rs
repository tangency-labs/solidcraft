//! A round or chamfer on a hole's opening through a closed face whose seam runs beside the
//! opening, in the band the blend covers, without meeting it (solidcore#3459): the same solid
//! with the seam turned elsewhere is the reference. A seam is the surface's parameterisation, so
//! the two blends are one result: the same volume and the same faces. A pin that is a true cone,
//! and a ball, keep main's refusal: the seam is turned on cylinders only.
//! A round of a bore's rim that builds with the seam where it is keeps that result (#20532).
//! And the round at the foot of a pipe that touches the circle between a tank and its dome, however
//! the seams lie (SolidCraft #41861).
#![allow(
    clippy::disallowed_methods, // closed-form placements, not ops geometry
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::expect_used
)] // test helpers

mod common;

use common::*;

use solidcore::blend::chain_seams::seam_turns_off_chain;
use solidcore::math::det;
use solidcore::topology::edge;
use solidcore_ops::affine::{rotation, scaling, then, translation};
use solidcore_ops::boolean::boolean;
use solidcore_ops::session::certifying;
use solidcore_ops::{
    blend, blend_with, make_box, make_cone, make_cylinder, make_sphere, make_torus, Blend,
    BlendOptions, Body, BooleanOp, CheckLevel, Corners, Error, FitKind,
};

/// The pin's seam ruling the subjects are built with (any off the gap's middle), in degrees from
/// +X toward +Z about the pin.
const SEAM: f64 = 35.12;

/// The angle in degrees about +Z of the middle of `b`'s seam edge (both its sides on one face).
fn seam_angle(b: &Body) -> f64 {
    let (k, mut brep) = kernel_copy(b);
    let seams: Vec<_> = brep
        .edge_list()
        .to_vec()
        .into_iter()
        .filter(|&e| {
            edge::faces(&brep, e, None).unwrap().len() == 1
                && edge::is_seam(&k, &mut brep, e).unwrap()
        })
        .collect();
    assert_eq!(seams.len(), 1, "one seam edge");
    let e = seams[0];
    let interval = brep.edge(e).unwrap().interval;
    let mid = edge::curve(&brep, e)
        .unwrap()
        .unwrap()
        .evaluate_point(&k, 0.5 * (interval.min() + interval.max()))
        .unwrap();
    mid.y.atan2(mid.x).to_degrees()
}

/// `b`, made about +Z at the origin, spun about +Z so that its seam is at `at` degrees, laid
/// along -Y (+Z to -Y, +X kept: the seam then `at` degrees from +X toward +Z) and moved to
/// `to`.
fn placed(b: Body, at: f64, to: [f64; 3]) -> Body {
    let turn = (at - seam_angle(&b)).to_radians();
    let spin = rotation([0.0; 3], [0.0, 0.0, 1.0], turn).unwrap();
    let lay = rotation([0.0; 3], [1.0, 0.0, 0.0], std::f64::consts::FRAC_PI_2).unwrap();
    let map = then(&then(&spin, &lay).unwrap(), &translation(to).unwrap()).unwrap();
    b.transform(&map).unwrap();
    b
}

/// The stand-in: a 40 x 40 x 10 plate, the pin (`pin`, along -Y from (20, 0, 5), its seam at
/// `seam` degrees) joined, a vertical through hole r 1 at (20 + `dx`, -10) cut.
fn cross_hole(pin: Body, seam: f64, dx: f64) -> Body {
    let plate = make_box([0.0; 3], [40.0, 40.0, 10.0]).unwrap();
    let pin = placed(pin, seam, [20.0, 0.0, 5.0]);
    let joined = boolean(plate, pin, BooleanOp::Union).unwrap().unwrap();
    let hole = make_cylinder([20.0 + dx, -10.0, -5.0], 1.0, 20.0).unwrap();
    boolean(joined, hole, BooleanOp::Subtract).unwrap().unwrap()
}

/// The stand-in's pin: r 3, 20 long.
fn pin() -> Body {
    make_cylinder([0.0; 3], 3.0, 20.0).unwrap()
}

/// The index of the edge of `b` nearest `p`, which lies within 1e-6 of it: the opening is the
/// two cylinders' intersection curve, which the edge holds within its tolerance.
fn edge_near(b: &Body, p: [f64; 3]) -> usize {
    edge_within(b, p, 1e-6)
}

/// The index of the edge of `b` nearest `p`, which lies within `tol` of it.
fn edge_within(b: &Body, p: [f64; 3], tol: f64) -> usize {
    let (k, brep) = kernel_copy(b);
    let q = solidcore::Vec3::new(p[0], p[1], p[2]);
    let distances: Vec<f64> = brep
        .edge_list()
        .iter()
        .map(|&e| {
            solidcore::query::api_queries::edge_closest_point(&k, &brep, e, q)
                .unwrap()
                .closest
                .distance
        })
        .collect();
    let (i, d) = distances
        .iter()
        .enumerate()
        .min_by(|a, z| a.1.total_cmp(z.1))
        .unwrap();
    assert!(*d < tol, "no edge through {p:?}: the nearest is {d} off");
    i
}

/// `kind` of `size` on the edge of `b` through `at`: its volume and its face count.
fn blended(b: &Body, kind: Blend, size: f64, at: [f64; 3]) -> Result<(f64, usize), String> {
    blended_edge(b, kind, size, edge_near(b, at))
}

/// `kind` of `size` on edge `e` of `b`: its volume and its face count.
fn blended_edge(b: &Body, kind: Blend, size: f64, e: usize) -> Result<(f64, usize), String> {
    blend(b, kind, &[e], &[size], &[], Corners::Filled).map_err(|e| format!("{e:?}"))?;
    b.check_solid().map_err(|e| format!("{e:?}"))?;
    if !b.check(CheckLevel::All).unwrap().is_valid() {
        return Err("invalid".into());
    }
    Ok((volume(b), b.counts().unwrap()[0]))
}

/// `kind` of `size` on the edges `edges` of `b`, a valid solid: its volume and its counts.
fn blended_counts(
    b: &Body,
    kind: Blend,
    size: f64,
    edges: &[usize],
) -> Result<(f64, Vec<usize>), String> {
    blend(b, kind, edges, &[size], &[], Corners::Filled).map_err(|e| format!("{e:?}"))?;
    b.check_solid().map_err(|e| format!("{e:?}"))?;
    if !b.check(CheckLevel::All).unwrap().is_valid() {
        return Err("invalid".into());
    }
    Ok((volume(b), b.counts().unwrap().to_vec()))
}

/// The angles in degrees about the stand-in's pin (from +X toward +Z about (20, y, 5)) of the
/// middles of `b`'s seam edges on the pin (both sides on one face, the middle 3 from the axis).
fn pin_seams(b: &Body) -> Vec<f64> {
    let (k, mut brep) = kernel_copy(b);
    let mut at = Vec::new();
    for e in brep.edge_list().to_vec() {
        if edge::faces(&brep, e, None).unwrap().len() != 1
            || !edge::is_seam(&k, &mut brep, e).unwrap()
        {
            continue;
        }
        let interval = brep.edge(e).unwrap().interval;
        let m = edge::curve(&brep, e)
            .unwrap()
            .unwrap()
            .evaluate_point(&k, 0.5 * (interval.min() + interval.max()))
            .unwrap();
        let (x, z) = (m.x - 20.0, m.z - 5.0);
        if ((x * x + z * z).sqrt() - 3.0).abs() < 1e-6 {
            at.push(z.atan2(x).to_degrees());
        }
    }
    at
}

/// Whether the pin's seam in `b` is on its ruling at `seam` degrees: the turn put back.
fn pin_seam_back(b: &Body, seam: f64) -> bool {
    let at = pin_seams(b);
    !at.is_empty()
        && at
            .iter()
            .all(|a| ((a - seam).rem_euclid(360.0) + 1e-6).rem_euclid(360.0) < 2e-6)
}

/// How many seam turns the blend of the edge of `b` through `at` takes ([`seam_turns_off_chain`]):
/// none for a twin, whose seam is already in the gap's middle (its blend is main's, not one
/// through the turn under test), one for a body whose seam is off the gap's middle.
fn turns(b: &Body, at: [f64; 3]) -> usize {
    let i = edge_near(b, at);
    let (k, mut brep) = kernel_copy(b);
    let e = brep.edge_list()[i];
    seam_turns_off_chain(&k, &mut brep, &[e]).unwrap().len()
}

/// The blend on the stand-in with the pin's seam at `seam` equals the one with the seam in the
/// middle of the gap the opening leaves on the pin (the twin, which takes no turn): the
/// opening's sides on the pin r 3 are where 3 cos(angle) is `dx` - 1 and `dx` + 1.
fn equals_twin(dx: f64, kind: Blend, size: f64, seam: f64) {
    all_fixes();
    let sides = (((dx + 1.0) / 3.0).acos() + ((dx - 1.0) / 3.0).acos()).to_degrees();
    let twin = 0.5 * sides - 180.0;
    // the opening's +Y point, on the pin r 3 about (20, y, 5)
    let at = [20.0 + dx, -9.0, 5.0 + (9.0 - dx * dx).sqrt()];
    let twin_body = cross_hole(pin(), twin, dx);
    assert_eq!(turns(&twin_body, at), 0, "the twin takes no seam turn");
    let reference = blended(&twin_body, kind, size, at)
        .unwrap_or_else(|e| panic!("the twin (seam at {twin}) builds: {e}"));
    let body = cross_hole(pin(), seam, dx);
    assert_eq!(turns(&body, at), 1, "the seam at {seam} is turned");
    let got = blended(&body, kind, size, at).unwrap_or_else(|e| panic!("seam at {seam}: {e}"));
    assert!(
        pin_seam_back(&body, seam),
        "the pin's seam is put back at {seam}: {:?}",
        pin_seams(&body)
    );
    assert!(
        rel(got.0, reference.0) < 1e-7,
        "volume {} against the twin's {}",
        got.0,
        reference.0
    );
    assert_eq!(got.1, reference.1, "face count");
}

#[test]
fn round_r0_6_beside_the_pins_seam_equals_its_twin() {
    equals_twin(0.5, Blend::Round, 0.6, SEAM);
}

#[test]
fn round_r0_4_beside_the_pins_seam_equals_its_twin() {
    equals_twin(1.0, Blend::Round, 0.4, SEAM);
}

#[test]
fn round_r0_5_of_a_centred_hole_beside_the_pins_seam_equals_its_twin() {
    // the opening's sides on the pin r 3 are at acos(1 / 3) = 70.5 and 109.5 degrees
    let build = |seam| cross_hole(pin(), seam, 0.0);
    // the twin's seam at -90 crosses the bottom opening (-70.5 to -109.5), off the chain: its
    // edge counts are not the others', so only the volume and face count are compared
    let seams = [56.0, 60.0, 64.0, 68.0, 112.0, 116.0, 120.0, 124.0];
    sweep(&build, [20.0, -9.0, 8.0], 0.5, &seams, -90.0);
}

#[test]
fn chamfer_0_8_beside_the_pins_seam_equals_its_twin() {
    equals_twin(0.5, Blend::Chamfer, 0.8, SEAM);
}

#[test]
fn chamfer_0_3_beside_the_pins_seam_equals_its_twin() {
    equals_twin(1.0, Blend::Chamfer, 0.3, SEAM);
}

/// The distance of `p` from the edge `i` of `b`.
fn off_edge(b: &Body, i: usize, p: [f64; 3]) -> f64 {
    let (k, brep) = kernel_copy(b);
    let q = solidcore::Vec3::new(p[0], p[1], p[2]);
    solidcore::query::api_queries::edge_closest_point(&k, &brep, brep.edge_list()[i], q)
        .unwrap()
        .closest
        .distance
}

/// Whether the refusal `got` of the round on edge `e` of `body` is `want`, its twin's on edge
/// `twin_e` of `twin`: the same `Debug` text, or for a size that fits, the same size, what it
/// sizes and why, each named at a point on its own edge (the turned seam reparameterises the
/// opening, so its middle moves along it).
fn same_refusal(
    got: &Error,
    (body, e): (&Body, usize),
    want: &Error,
    (twin, twin_e): (&Body, usize),
) -> bool {
    match (got, want) {
        (
            Error::TooLarge {
                size,
                kind,
                at: Some(p),
                face,
                why,
                ..
            },
            Error::TooLarge {
                size: size_b,
                kind: kind_b,
                at: Some(q),
                face: face_b,
                why: why_b,
                ..
            },
        ) => {
            size == size_b
                && kind == kind_b
                && face == face_b
                && why == why_b
                && off_edge(body, e, *p) < 1e-6
                && off_edge(twin, twin_e, *q) < 1e-6
        }
        _ => format!("{got:?}") == format!("{want:?}"),
    }
}

/// A round too large for the opening, beside the pin's seam: the blend that takes the turn is
/// refused as its twin's, which takes none, is ([`same_refusal`]), and the body is given
/// back as it was: its counts, volume and validity, its seam on its ruling. (The public blend
/// works on a copy, so this holds with or without the pass's own rollback; that rollback is
/// `Brep::with_rollback`'s, tested with it.)
#[test]
fn a_refused_round_beside_the_pins_seam_refuses_as_its_twin_and_leaves_the_body() {
    all_fixes();
    let dx: f64 = 0.5;
    let sides = (((dx + 1.0) / 3.0).acos() + ((dx - 1.0) / 3.0).acos()).to_degrees();
    let twin = 0.5 * sides - 180.0;
    let at = [20.0 + dx, -9.0, 5.0 + (9.0 - dx * dx).sqrt()];
    let twin_body = cross_hole(pin(), twin, dx);
    assert_eq!(turns(&twin_body, at), 0, "the twin takes no seam turn");
    let twin_e = edge_near(&twin_body, at);
    let Err(want) = blend(
        &twin_body,
        Blend::Round,
        &[twin_e],
        &[3.0],
        &[],
        Corners::Filled,
    ) else {
        panic!("the twin's round of 3 builds")
    };
    let body = cross_hole(pin(), SEAM, dx);
    assert_eq!(turns(&body, at), 1, "the seam at {SEAM} is turned");
    let (given, counts) = (volume(&body), body.counts().unwrap());
    let e = edge_near(&body, at);
    match blend(&body, Blend::Round, &[e], &[3.0], &[], Corners::Filled) {
        Ok(_) => panic!("the round of 3 builds"),
        Err(why) => assert!(
            same_refusal(&why, (&body, e), &want, (&twin_body, twin_e)),
            "{why:?} against {want:?}"
        ),
    }
    assert_eq!(body.counts().unwrap(), counts, "counts");
    assert!(rel(volume(&body), given) < 1e-12, "volume");
    assert!(body.check(CheckLevel::All).unwrap().is_valid(), "valid");
    assert!(
        pin_seam_back(&body, SEAM),
        "the seam at {SEAM}: {:?}",
        pin_seams(&body)
    );
}

/// A cylinder r 10, h 20 about +Z, its seam the line at +X (y = 0), with a blind radial hole r 2
/// from its wall in to 6 from the axis at z = 10: the hole's axis turned `turn` degrees about +Z
/// from +X and `off` to its left. At `turn` 0 and `off` 2 + 1e-5 the hole's wall passes 1e-5
/// from the seam (solidcore#3474); the same hole a quarter turn round is the same solid, its
/// seam far from the hole.
fn radial_hole(turn: f64, off: f64) -> Body {
    let body = make_cylinder([0.0; 3], 10.0, 20.0).unwrap();
    boolean(body, hole_tool(turn, off, 10.0), BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The tool [`radial_hole`] cuts: a cylinder r 2, 8 long, from 2 outside a cylinder r 10 about
/// +Z in to 6 from its axis at height `z`, its axis turned `turn` degrees about +Z from +X and
/// `off` to its left.
fn hole_tool(turn: f64, off: f64, z: f64) -> Body {
    let (s, c) = turn.to_radians().sin_cos();
    let hole = make_cylinder([0.0; 3], 2.0, 8.0).unwrap();
    // z to the hole's axis (c, s, 0), y to its left (-s, c, 0), x to -z: a rotation
    hole.transform(&[
        [0.0, 0.0, -1.0, 0.0],
        [-s, c, 0.0, 0.0],
        [c, s, 0.0, 0.0],
        [6.0 * c - off * s, 6.0 * s + off * c, z, 1.0],
    ])
    .unwrap();
    hole
}

/// The top of the mouth of [`radial_hole`]'s hole, where its wall at z 12 meets the cylinder.
fn mouth_top(turn: f64, off: f64) -> [f64; 3] {
    mouth_top_at(turn, off, 10.0)
}

/// The top of the mouth of [`hole_tool`]'s hole at height `z`, where its wall at `z` + 2 meets
/// the cylinder r 10.
fn mouth_top_at(turn: f64, off: f64, z: f64) -> [f64; 3] {
    let (s, c) = turn.to_radians().sin_cos();
    let x = (100.0 - off * off).sqrt();
    [x * c - off * s, x * s + off * c, z + 2.0]
}

/// A round or chamfer of 0.3 on the mouth of a blind radial hole whose wall passes 1e-5 from the
/// cylinder's seam builds the solid its twin a quarter turn round builds (solidcore#3474: all four
/// were refused as `NoRoom`): a valid body with the twin's counts (faces, edges, vertices) and
/// volume. The cut leaves the mouth touching the seam within the body's tolerance, split there
/// in two: picked by its top piece alone (the session runs it on into the other across the
/// hole's own seam, #2864) or by both.
#[test]
fn a_blend_on_a_hole_s_mouth_a_hair_off_the_seam_equals_its_twin() {
    all_fixes();
    let off = 2.0 + 1e-5;
    let mut failed = Vec::new();
    for kind in [Blend::Round, Blend::Chamfer] {
        let twin = radial_hole(90.0, off);
        let picked = edge_within(&twin, mouth_top(90.0, off), 1e-5);
        let reference = blended_counts(&twin, kind, 0.3, &[picked])
            .unwrap_or_else(|e| panic!("{kind:?} on the twin a quarter turn round: {e}"));
        for whole in [false, true] {
            let body = radial_hole(0.0, off);
            let top = edge_within(&body, mouth_top(0.0, off), 1e-5);
            let picks = if whole {
                solidcore_ops::tangent_chain(&body, None, &[top], &[], 2f64.to_radians())
                    .unwrap()
                    .members
            } else {
                vec![top]
            };
            assert_eq!(picks.len(), usize::from(whole) + 1, "the mouth's pieces");
            match blended_counts(&body, kind, 0.3, &picks) {
                Ok(got) if rel(got.0, reference.0) < 1e-7 && got.1 == reference.1 => {}
                Ok(got) => failed.push(format!(
                    "{kind:?} on {picks:?}: {got:?} against the twin's {reference:?}"
                )),
                Err(e) => failed.push(format!("{kind:?} on {picks:?}: {e}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Two of [`radial_hole`]'s holes at z 8 and z 22 of a cylinder r 10, h 30, both walls 1e-5
/// from its seam, so that both mouths touch the seam (solidcore#3474). A round or chamfer on
/// the first mouth at 0.3 and on the second mouth's two pieces at 0.3 and 0.5 is refused or
/// keeps both sizes: its body is neither the one with the second mouth at 0.3 all round nor
/// the one at 0.5, which both build. Turning the seam off the first mouth joins the pieces at
/// every vertex the seam ended at, and an edge joined of two pieces takes one size.
#[test]
fn a_seam_turn_leaves_a_touching_mouth_s_pieces_of_two_sizes_apart() {
    all_fixes();
    let off = 2.0 + 1e-5;
    let two = || {
        let body = make_cylinder([0.0; 3], 10.0, 30.0).unwrap();
        let one = boolean(body, hole_tool(0.0, off, 8.0), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        boolean(one, hole_tool(0.0, off, 22.0), BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    // each mouth's pieces, by its top piece's tangent chain
    let mouths = |b: &Body| {
        [8.0, 22.0].map(|z| {
            let top = edge_within(b, mouth_top_at(0.0, off, z), 1e-5);
            solidcore_ops::tangent_chain(b, None, &[top], &[], 2f64.to_radians())
                .unwrap()
                .members
        })
    };
    // `kind` on the first mouth at 0.3 and the second's pieces at `second`: volume and counts
    let blended_at = |kind: Blend, second: [f64; 2]| -> Result<(f64, Vec<usize>), String> {
        let b = two();
        let [first, other] = mouths(&b);
        assert_eq!(
            (first.len(), other.len()),
            (2, 2),
            "each mouth in two pieces"
        );
        let mut sizes = vec![0.3; first.len()];
        sizes.extend(second);
        let edges: Vec<usize> = first.iter().chain(&other).copied().collect();
        blend(&b, kind, &edges, &sizes, &[], Corners::Filled).map_err(|e| format!("{e:?}"))?;
        b.check_solid().map_err(|e| format!("{e:?}"))?;
        if !b.check(CheckLevel::All).unwrap().is_valid() {
            return Err("invalid".into());
        }
        Ok((volume(&b), b.counts().unwrap().to_vec()))
    };
    let mut failed = Vec::new();
    for kind in [Blend::Round, Blend::Chamfer] {
        // the second mouth at one size all round: both mouths' seams are turned off the chain
        let all = [0.3, 0.5].map(|one| {
            let got = blended_at(kind, [one; 2]);
            if let Err(e) = &got {
                failed.push(format!(
                    "{kind:?} with the second mouth at {one} all round: {e}"
                ));
            }
            (one, got)
        });
        let Ok(mixed) = blended_at(kind, [0.3, 0.5]) else {
            continue;
        };
        for (one, got) in all {
            if let Ok(all) = got {
                if rel(mixed.0, all.0) < 1e-7 && mixed.1 == all.1 {
                    failed.push(format!(
                        "{kind:?}: the second mouth at 0.3 and 0.5 built {mixed:?}, as at {one} all round"
                    ));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A sweep of the seam through the band beside the opening: every placement builds the blend of
/// the placement `twin`, far from it. The failures, listed.
fn sweep(build: &dyn Fn(f64) -> Body, at: [f64; 3], size: f64, seams: &[f64], twin: f64) {
    all_fixes();
    let twin_body = build(twin);
    assert_eq!(turns(&twin_body, at), 0, "the twin takes no seam turn");
    let reference = blended(&twin_body, Blend::Round, size, at)
        .unwrap_or_else(|e| panic!("the twin (seam at {twin}) builds: {e}"));
    let mut failed = Vec::new();
    for &seam in seams {
        let body = build(seam);
        if turns(&body, at) != 1 {
            failed.push(format!("{seam}: no seam turn"));
            continue;
        }
        match blended(&body, Blend::Round, size, at) {
            Ok(_) if !pin_seam_back(&body, seam) => {
                failed.push(format!("{seam}: the seam is at {:?}", pin_seams(&body)));
            }
            Ok(got) if rel(got.0, reference.0) < 1e-7 && got.1 == reference.1 => {}
            Ok(got) => failed.push(format!("{seam}: {got:?} against {reference:?}")),
            Err(e) => failed.push(format!("{seam}: {e}")),
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The refusal main gives a round on a true cone's opening beside its seam (a sphere's is status
/// 1006): the pre-turn takes cylinders only (a turned cone or sphere builds an invalid blend,
/// #3459).
/// The corner step that fails names itself by its kind (`CornerEdgesNotComputed`).
const CORNER_EDGE: &str = concat!(
    "BlendFailed { class: CornerEdgesNotComputed, status: 1001, phrase: \"corner_edges_not_computed: ",
    "the fillet executive could not compute the edges of a corner (the error info says which): ",
    "Fillet Corner Error: Corner Edge Computation Failure\" }"
);

/// A sweep of the seam through the band beside the opening: every placement refuses a round of
/// `size` with `want` (its `Debug` text) and leaves the body as it was given, valid and of its
/// volume (the public blend's rollback: no seam is turned on these faces). The placements that
/// do otherwise, listed.
fn refuses(build: &dyn Fn(f64) -> Body, at: [f64; 3], size: f64, seams: &[f64], want: &str) {
    all_fixes();
    let mut failed = Vec::new();
    for &seam in seams {
        let b = build(seam);
        if turns(&b, at) != 0 {
            failed.push(format!("{seam}: a seam turn"));
            continue;
        }
        let given = volume(&b);
        let e = edge_near(&b, at);
        match blend(&b, Blend::Round, &[e], &[size], &[], Corners::Filled) {
            Ok(_) => failed.push(format!("{seam}: built")),
            Err(got) if format!("{got:?}") != want => failed.push(format!("{seam}: {got:?}")),
            Err(_) => {
                let valid = b.check(CheckLevel::All).unwrap().is_valid();
                if !valid || rel(volume(&b), given) > 1e-12 {
                    failed.push(format!("{seam}: the body changed (valid {valid})"));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn round_of_a_hole_through_a_cone_beside_its_seam_refuses_as_on_main() {
    // a frustum pin, r 3 at the plate to r 2 at its end: r 2.55 where the opening's +Y point is
    let r = 3.0 - 9.0 / 20.0;
    let build = |seam| cross_hole(make_cone([0.0; 3], 3.0, 2.0, 20.0).unwrap(), seam, 0.0);
    let seams = [54.0, 56.0, 58.0, 60.0, 62.0, 64.0];
    refuses(&build, [20.0, -9.0, 5.0 + r], 0.5, &seams, CORNER_EDGE);
}

#[test]
fn round_of_a_hole_through_a_sphere_beside_its_seam_refuses_as_on_main() {
    // a ball r 5 at the origin, a vertical through hole r 1 at x 2.5; its top opening spans
    // asin(1 / 2.5) = 23.6 degrees either side of +X
    let build = |seam: f64| {
        let ball = make_sphere([0.0; 3], 5.0).unwrap();
        let spin = (seam - seam_angle(&ball)).to_radians();
        ball.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], spin).unwrap())
            .unwrap();
        let hole = make_cylinder([2.5, 0.0, -10.0], 1.0, 20.0).unwrap();
        boolean(ball, hole, BooleanOp::Subtract).unwrap().unwrap()
    };
    let seams = [25.0, 27.0, 29.0, 31.0, 33.0];
    refuses(
        &build,
        [2.5, 1.0, 17.75_f64.sqrt()],
        0.5,
        &seams,
        "Status(1006)",
    );
}

/// What a blend takes off the plate (round a pocket) or puts on it (round a boss) along the rim
/// of one round form at the plate's top where another, its axis `apart` from the first's, cuts
/// the rim: at each distance to `deep` from the top, the disc the blend opens to (radius `cut`)
/// less the form's own (radius `wall`), both without the other form's disc (radius `other`).
fn along_cut_rim(
    apart: f64,
    deep: f64,
    wall: impl Fn(f64) -> f64,
    cut: impl Fn(f64) -> f64,
    other: impl Fn(f64) -> f64,
) -> f64 {
    let shared = |r: f64, s: f64| {
        let half = |r: f64, s: f64| {
            let a = (apart * apart + r * r - s * s) / (2.0 * apart * r);
            let a = a.clamp(-1.0, 1.0).acos();
            r * r * (a - 0.5 * (2.0 * a).sin())
        };
        half(r, s) + half(s, r)
    };
    let free = |r: f64, z: f64| std::f64::consts::PI * r * r - shared(r, other(z));
    // Simpson in t, the distance deep t^2 (a round's section starts level with the top)
    let n = 4000;
    let sum: f64 = (0..=n)
        .map(|i| {
            let t = f64::from(i) / f64::from(n);
            let z = deep * t * t;
            let weight = match i {
                0 => 1.0,
                i if i == n => 1.0,
                i if i % 2 == 1 => 4.0,
                _ => 2.0,
            };
            weight * (free(cut(z), z) - free(wall(z), z)) * 2.0 * deep * t
        })
        .sum();
    sum / (3.0 * f64::from(n))
}

/// A cylinder about +Z from `base`, its seam 35 degrees from +X.
fn upright(base: [f64; 3], radius: f64, height: f64) -> Body {
    let b = seam_at(make_cylinder([0.0; 3], radius, height).unwrap(), 35.0);
    b.transform(&translation(base).unwrap()).unwrap();
    b
}

/// `kind` of `size` on the whole rim, radius `r` about (0, 0) on the top of a 60 x 60 x 20
/// plate, of the first of `forms`, each in turn cut out of the plate or joined to it: the volume
/// taken off (cut) or added (joined).
fn cut_rim_blended(
    forms: Vec<Body>,
    op: BooleanOp,
    kind: Blend,
    size: f64,
    r: f64,
) -> Result<f64, String> {
    let mut b = make_box([-30.0, -30.0, 0.0], [60.0, 60.0, 20.0]).unwrap();
    for form in forms {
        b = boolean(b, form, op).unwrap().unwrap();
    }
    let before = volume(&b);
    let (k, brep) = kernel_copy(&b);
    // the rim's pieces: the edges through its points half way between whole degrees, where no
    // other edge ends
    let mut rim = Vec::new();
    for deg in 0..360 {
        let (sin, cos) = (f64::from(deg) + 0.5).to_radians().sin_cos();
        let q = solidcore::Vec3::new(r * cos, r * sin, 20.0);
        for (i, &e) in brep.edge_list().iter().enumerate() {
            let near = solidcore::query::api_queries::edge_closest_point(&k, &brep, e, q).unwrap();
            if near.closest.distance < 1e-6 && !rim.contains(&i) {
                rim.push(i);
            }
        }
    }
    let (after, _) = blended_counts(&b, kind, size, &rim)?;
    Ok(match op {
        BooleanOp::Subtract => before - after,
        _ => after - before,
    })
}

/// Each of `got` within 1e-3 of its volume, or a list of those that are not.
fn all_near(got: Vec<(String, Result<f64, String>, f64)>) {
    let failed: Vec<String> = got
        .into_iter()
        .filter(|(_, v, want)| !matches!(v, Ok(v) if (v - want).abs() < 1e-3))
        .map(|(what, v, want)| format!("{what}: {v:?} for {want}"))
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A ball pocket's own rim, cut by a bore just past one of the two points that split it: the
/// piece left there is shorter than the blend reaches, and is one edge with the next
/// (solidcraft#32241).
#[test]
fn a_ball_pockets_rim_cut_just_past_its_split_point_blends() {
    all_fixes();
    let (ball, bore) = (5.0_f64, 8.0);
    let mut got = Vec::new();
    for [x, y] in [
        [10.0, 7.0],
        [10.0, -7.0],
        [-7.0, 10.0],
        [-10.0, 7.0],
        [10.0, 6.4],
    ] {
        // 3 wide, the chamfer's foot passes behind the bore and closes there
        for (kind, size) in [
            (Blend::Chamfer, 2.0),
            (Blend::Chamfer, 3.0),
            (Blend::Round, 2.0),
        ] {
            let forms = vec![
                make_sphere([0.0, 0.0, 20.0], ball).unwrap(),
                upright([x, y, 10.0], bore, 11.0),
            ];
            // a chamfer's foot lies `size` from the rim on the ball; a round touches the ball on
            // the line of their centres
            let turn = 2.0 * (size / (2.0 * ball)).asin();
            let centre = ((ball + size).powi(2) - size * size).sqrt();
            let deep = match kind {
                Blend::Chamfer => ball * turn.sin(),
                _ => size * ball / (ball + size),
            };
            let want = along_cut_rim(
                x.hypot(y),
                deep,
                |z| (ball * ball - z * z).sqrt(),
                |z| match kind {
                    Blend::Chamfer => ball + size - (ball + size - ball * turn.cos()) * z / deep,
                    _ => centre - (z * (2.0 * size - z)).sqrt(),
                },
                |_| bore,
            );
            let v = cut_rim_blended(forms, BooleanOp::Subtract, kind, size, ball);
            got.push((format!("bore at {x}, {y}, {kind:?} {size}"), v, want));
        }
    }
    all_near(got);
}

/// The rim of a bore or a boss cut by a smaller one, blended just past the smaller one's seam,
/// by less than the smaller one's rim is long up to it (solidcraft#32239).
#[test]
fn a_rim_cut_by_a_smaller_cylinder_blends_past_its_seam() {
    all_fixes();
    let mut got = Vec::new();
    for (op, kind, large, small, apart, sizes) in [
        (
            BooleanOp::Subtract,
            Blend::Chamfer,
            9.0,
            4.0,
            8.0,
            [1.81, 2.0, 2.31],
        ),
        (
            BooleanOp::Union,
            Blend::Round,
            8.0,
            3.0,
            6.0,
            [0.64, 0.8, 1.0],
        ),
    ] {
        for [x, y] in [[apart, 0.0], [0.0, apart], [-apart, 0.0], [0.0, -apart]] {
            for size in sizes {
                // this round's foot just touches the smaller boss's, and the trace of it across
                // that boss's wall ends where they touch: refused on main too (solidcraft#33231)
                if size == 1.0 && y < 0.0 {
                    continue;
                }
                let (z, h) = match op {
                    BooleanOp::Subtract => (10.0, 11.0),
                    _ => (20.0, 10.0),
                };
                let forms = vec![
                    upright([0.0, 0.0, z], large, h),
                    upright([x, y, z], small, h),
                ];
                let want = along_cut_rim(
                    apart,
                    size,
                    |_| large,
                    |z| match kind {
                        Blend::Chamfer => large + size - z,
                        _ => large + size - (z * (2.0 * size - z)).sqrt(),
                    },
                    |_| small,
                );
                let v = cut_rim_blended(forms, op, kind, size, large);
                got.push((format!("{small} at {x}, {y}, {kind:?} {size}"), v, want));
            }
        }
    }
    all_near(got);
}

/// Rotating the cut around the stock's axis changes its position relative to the seam,
/// while leaving the volume of the cut and rounded part invariant (#24782).
#[test]
fn a_swept_cut_rounds_at_the_cylinder_seam() {
    use solidcore_ops::sweep::{extrude, sweep_placed, Curve, DraftCorner, SweepFrame};
    use solidcore_ops::tangent_chain;
    use std::f64::consts::PI;

    all_fixes();
    for (seam, angle) in [
        (0.0_f64, 10.0_f64),
        (0.0, 0.0),
        (0.0, 5.0),
        (90.0, 0.0),
        (90.0, 90.0),
        (90.0, 95.0),
    ] {
        let (seam_sin, seam_cos) = seam.to_radians().sin_cos();
        let (sin, cos) = angle.to_radians().sin_cos();
        let rotate = |[x, y, z]: [f64; 3]| [cos * x - sin * y, sin * x + cos * y, z];
        let line = |start, end| Curve::Line {
            start: rotate(start),
            end: rotate(end),
        };
        let stock = extrude(
            &[Curve::Arc {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                reference: [seam_cos, seam_sin, 0.0],
                radius: 10.0,
                start: 0.0,
                end: 2.0 * PI,
            }],
            [0.0, 0.0, -1.0],
            20.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let [a, b, c, d, e] = [
            [0.0, 1.25, -10.5],
            [0.0, -1.25, -10.5],
            [0.0, -1.25, -6.25],
            [0.0, 0.0, -5.0],
            [0.0, 1.25, -6.25],
        ];
        let profile = [line(a, b), line(b, c), line(c, d), line(d, e), line(e, a)];
        let path = [
            line([0.0, 0.0, -12.0], [7.25, 0.0, -12.0]),
            Curve::Arc {
                center: rotate([7.25, -1.5, -12.0]),
                axis: [0.0, 0.0, -1.0],
                reference: rotate([0.0, 1.0, 0.0]),
                radius: 1.5,
                start: 0.0,
                end: PI / 2.0,
            },
            line([8.75, -1.5, -12.0], [8.75, -9.5, -12.0]),
        ];
        let (cut, _, _) = sweep_placed(&profile, &path, SweepFrame::Follow, true).unwrap();
        let part = boolean(stock, cut, BooleanOp::Subtract).unwrap().unwrap();
        let cut_volume = part.volume(1e-8).unwrap();
        assert!(
            (cut_volume - 6_128.769_529_474).abs() < 1e-5,
            "cut at {angle}°: {cut_volume}"
        );
        let pick = edge_at(&part, rotate([9.951_362_435, -0.985_081_565, -8.0]));
        let edges = tangent_chain(&part, None, &[pick], &[], 2.0_f64.to_radians())
            .unwrap()
            .members;
        let made = blend(&part, Blend::Round, &edges, &[0.25], &[], Corners::Filled)
            .unwrap_or_else(|err| panic!("fillet at {angle}° with seam at {seam}°: {err:?}"));
        assert!(made.dropped.iter().all(|&dropped| !dropped));
        assert!(part.check(CheckLevel::All).unwrap().is_valid());
        let fillet_volume = part.volume(1e-8).unwrap();
        assert!(
            (fillet_volume - 6_128.069_499_031).abs() < 1e-5,
            "fillet at {angle}° with seam at {seam}°: {fillet_volume}"
        );

        let (k, mut body) = kernel_copy(&part);
        let mut stock_seams = 0;
        for edge_id in body.edge_list().to_vec() {
            if !edge::is_seam(&k, &mut body, edge_id).unwrap() {
                continue;
            }
            let on = edge::interval(&body, edge_id).unwrap();
            let middle = edge::curve(&body, edge_id)
                .unwrap()
                .unwrap()
                .evaluate_point(&k, on.evaluate(0.5))
                .unwrap();
            if (middle.x.hypot(middle.y) - 10.0).abs() < 1e-7 {
                assert!((middle.x - 10.0 * seam_cos).abs() < 1e-7);
                assert!((middle.y - 10.0 * seam_sin).abs() < 1e-7);
                stock_seams += 1;
            }
        }
        assert!(stock_seams > 0, "stock seam at {seam}°");
    }
}

/// `b`, a cylinder made about +Z, spun about its axis so that its seam is at `seam` degrees from
/// +X.
fn seam_at(b: Body, seam: f64) -> Body {
    let turn = (seam - seam_angle(&b)).to_radians();
    b.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], turn).unwrap())
        .unwrap();
    b
}

/// The X-pin of #3459's part B: a 20 x 30 x 30 block at (-20, -15, -15), a pin r 2.5 along +X
/// from (-5, 0, 0), 20 long, joined, and a vertical through hole r 1 at (10, `y`) cut. Half the
/// pin's wall beside the hole at its thinnest is 0.75 at `y` 0 (on both sides) and 0.35 at `y`
/// 0.8 (on one). Both seams are turned away from the openings: the pin's to its -Y side, the
/// hole's to -X.
fn x_pin(y: f64) -> Body {
    let block = make_box([-20.0, -15.0, -15.0], [20.0, 30.0, 30.0]).unwrap();
    // +Z laid onto +X (+X onto -Z, +Y kept): the seam at -Y stays at the pin's -Y side
    let pin = seam_at(make_cylinder([0.0; 3], 2.5, 20.0).unwrap(), -90.0);
    let lay = rotation([0.0; 3], [0.0, 1.0, 0.0], std::f64::consts::FRAC_PI_2).unwrap();
    let map = then(&lay, &translation([-5.0, 0.0, 0.0]).unwrap()).unwrap();
    pin.transform(&map).unwrap();
    let joined = boolean(block, pin, BooleanOp::Union).unwrap().unwrap();
    let hole = seam_at(make_cylinder([0.0, 0.0, -5.0], 1.0, 10.0).unwrap(), 180.0);
    hole.transform(&translation([10.0, y, 0.0]).unwrap())
        .unwrap();
    boolean(joined, hole, BooleanOp::Subtract).unwrap().unwrap()
}

/// The X-pin's opening edges through the points SolidCraft picks them at, (11, `y`, +-z) on the
/// pin; each is asserted the whole closed opening.
fn openings(b: &Body, y: f64, top: bool, bottom: bool) -> Vec<usize> {
    let z = (6.25 - y * y).sqrt();
    let mut picked = Vec::new();
    for (on, z) in [(top, z), (bottom, -z)] {
        if !on {
            continue;
        }
        let i = edge_near(b, [11.0, y, z]);
        let (_, brep) = kernel_copy(b);
        let e = brep.edge_list()[i];
        assert!(
            edge::is_closed(&brep, e).unwrap(),
            "the opening at z {z} is one closed edge"
        );
        picked.push(i);
    }
    picked
}

/// A round of `size` on the X-pin's openings: the size named when it is refused as too large.
fn round_x_pin(y: f64, top: bool, bottom: bool, size: f64) -> Result<f64, String> {
    let b = x_pin(y);
    let edges = openings(&b, y, top, bottom);
    match blend(&b, Blend::Round, &edges, &[size], &[], Corners::Filled) {
        Err(Error::TooLarge {
            size,
            kind: FitKind::Radius,
            ..
        }) => Ok(size),
        Err(e) => Err(format!("{size}: {e:?}")),
        Ok(_) => Err(format!("{size}: built")),
    }
}

/// The X-pin's round of `size` builds a valid solid.
fn x_pin_builds(y: f64, top: bool, bottom: bool, size: f64) {
    let b = x_pin(y);
    let edges = openings(&b, y, top, bottom);
    blend(&b, Blend::Round, &edges, &[size], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("{size} builds: {e:?}"));
    assert!(
        b.check(CheckLevel::All).unwrap().is_valid(),
        "{size}: valid"
    );
}

/// Rounds past the off-centre X-pin's fold (its thin wall 0.35 half-thick) are refused as too
/// large, at the fold less the fit margin, and that size builds. On main the stations miss the
/// fold, narrower than their spacing, and above the radius where the ball's contacts' offsets
/// touch no section is found in the plane at the thin wall: 0.36 to 1.0 gave a bare 1001.
#[test]
fn rounds_past_an_off_centre_cross_holes_fold_name_the_fold() {
    all_fixes();
    let mut named = Vec::new();
    for size in [0.34, 0.36, 0.5, 1.0] {
        match round_x_pin(0.8, true, false, size) {
            Ok(got) if (got - 0.308).abs() < 5e-3 => named.push(got),
            other => panic!("{size}: {other:?}"),
        }
    }
    assert!(
        named.iter().all(|got| (got - named[0]).abs() < 1e-6),
        "one size at every size asked: {named:?}"
    );
    x_pin_builds(0.8, true, false, named[0]);
    x_pin_builds(0.8, true, false, 0.3);
}

/// The centred X-pin: at 0.7 the scan finds the fold at its thin walls, as on main; past the
/// radius where the ball's contacts' offsets touch (0.75), main found no section there and gave
/// a bare 1001. Now every size names what 0.7 names, and that size builds.
#[test]
fn rounds_past_a_centred_cross_holes_fold_name_the_fold() {
    all_fixes();
    let at_07 = round_x_pin(0.0, true, false, 0.7).unwrap();
    // main 09703ede111's size, kept to its digits
    assert!((at_07 - 0.662_843_764_671_733_7).abs() < 1e-12, "{at_07}");
    for size in [0.76, 1.0, 1.2] {
        let got = round_x_pin(0.0, true, false, size).unwrap();
        assert!((got - at_07).abs() < 1e-6, "{size}: {got} against {at_07}");
    }
    x_pin_builds(0.0, true, false, at_07);
    x_pin_builds(0.0, true, false, 0.6);
}

/// Both openings together are sized as one alone.
#[test]
fn both_openings_of_a_cross_hole_name_the_fold() {
    all_fixes();
    let centred = round_x_pin(0.0, true, true, 1.0).unwrap();
    assert!((centred - 0.6628).abs() < 5e-3, "{centred}");
    let off = round_x_pin(0.8, true, true, 0.5).unwrap();
    assert!((off - 0.308).abs() < 5e-3, "{off}");
}

/// A block 40 x 40 x 30 with a bore r 10 along Z, a keyway 3 wide and 3 deep running out from
/// the bore in the top face to a half circle r 1.5 at (20, 33), and a hole r 1.19 through the
/// block at (20, 33.3), 0.01 from the keyway's end. The keyway floor's edge on the bore,
/// rounded 0.3, builds where the bore's seam is: 0.05816 comes off the part, and the bore stays
/// a bore (#20532).
#[test]
fn a_bore_rim_round_that_builds_beside_the_seam_keeps_the_bore() {
    all_fixes();
    let sub = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let mut part = make_box([0.0; 3], [40.0, 40.0, 30.0]).unwrap();
    part = sub(part, make_cylinder([20.0, 20.0, 0.0], 10.0, 30.0).unwrap());
    part = sub(
        part,
        make_box([18.5, 18.0, 27.0], [3.0, 15.0, 3.0]).unwrap(),
    );
    part = sub(part, make_cylinder([20.0, 33.0, 27.0], 1.5, 3.0).unwrap());
    part = sub(part, make_cylinder([20.0, 33.3, 0.0], 1.19, 30.0).unwrap());
    let before = part.volume(1e-8).unwrap();
    assert!((before - 38_417.162_663).abs() < 1e-5, "{before}");
    let edge = edge_at(&part, [20.0, 30.0, 27.0]);
    blend(&part, Blend::Round, &[edge], &[0.3], &[], Corners::Filled).unwrap();
    assert!(part.check(CheckLevel::All).unwrap().is_valid());
    let after = part.volume(1e-8).unwrap();
    assert!((after - 38_417.104_504).abs() < 1e-5, "{after}");
}

/// What a blend takes off a round opening's rim on a plate's top, the opening running out through
/// the plate's side `side` from its axis: at each depth to `deep`, the disc the blend opens to
/// (radius `cut`) less the opening's own (radius `wall`), each cut off at the side.
fn off_open_rim(side: f64, deep: f64, wall: impl Fn(f64) -> f64, cut: impl Fn(f64) -> f64) -> f64 {
    let inside = |r: f64| {
        r * r * (std::f64::consts::PI - (side / r).min(1.0).acos())
            + side * (r * r - side * side).max(0.0).sqrt()
    };
    // Simpson in t, the depth deep t^2 (a ball's section starts level with the top)
    let n = 4000;
    let sum: f64 = (0..=n)
        .map(|i| {
            let t = f64::from(i) / f64::from(n);
            let z = deep * t * t;
            let weight = match i {
                0 => 1.0,
                i if i == n => 1.0,
                i if i % 2 == 1 => 4.0,
                _ => 2.0,
            };
            weight * (inside(cut(z)) - inside(wall(z))) * 2.0 * deep * t
        })
        .sum();
    sum / (3.0 * f64::from(n))
}

/// Countersinks whose flat bottom's circle just touches the plate's side, their mouth open
/// there: the same chamfer or round of the rim on each of the plate's sides. Facing Y the
/// cone's seam splits its wall into two faces, which meet again where the bottom touches the
/// side: they go all the way round and leave no gap, and joined across the seam they were
/// refused as too small for the blend (solidcraft#32170).
#[test]
fn an_open_countersink_that_touches_the_side_takes_its_rim_s_blend_on_every_side() {
    all_fixes();
    let mut failed = Vec::new();
    // the radii at the plate's top and at the bottom, the depth, the blend and its size
    for (top, bottom, deep, kind, size) in [
        (4.0, 2.0, 4.0, Blend::Chamfer, 2.5),
        (4.0, 2.0, 4.0, Blend::Chamfer, 3.0),
        (4.0, 2.0, 4.0, Blend::Round, 2.0),
        (2.0, 1.0, 4.0, Blend::Chamfer, 1.5),
        (2.0, 1.0, 4.0, Blend::Round, 2.0),
        (3.0, 1.0, 8.0, Blend::Chamfer, 2.0),
        (3.0, 1.0, 8.0, Blend::Round, 2.0),
        (3.0, 0.5, 11.0, Blend::Chamfer, 0.8),
    ] {
        let slant = f64::hypot(deep, top - bottom);
        let (sin, cos) = ((top - bottom) / slant, deep / slant);
        let wall = |z: f64| top - z * sin / cos;
        let off = if matches!(kind, Blend::Chamfer) {
            off_open_rim(bottom, size * cos, wall, |z| {
                top + size - z * (1.0 + sin) / cos
            })
        } else {
            off_open_rim(bottom, size * (1.0 - sin), wall, |z| {
                top + size * (1.0 - sin) / cos - (z * (2.0 * size - z)).sqrt()
            })
        };
        for facing in [0.0, 90.0, 180.0, 270.0_f64] {
            // the side the mouth is open to, `facing` degrees from +X; the rim's two ends lie
            // `end` degrees either side of it
            let end = (bottom / top).acos().to_degrees();
            let at = |r: f64, deg: f64| {
                let (sin, cos) = deg.to_radians().sin_cos();
                [r * cos, r * sin]
            };
            let [x, y] = at(30.0 - bottom, facing);
            let plate = make_box([-30.0, -30.0, 0.0], [60.0, 60.0, 20.0]).unwrap();
            let sink = make_cone([x, y, 20.0 - deep], bottom, top, deep).unwrap();
            let b = boolean(plate, sink, BooleanOp::Subtract).unwrap().unwrap();
            let given = volume(&b);
            let mut edges: Vec<usize> = [end + 1.0, 180.0, 359.0 - end]
                .map(|deg| {
                    let [u, v] = at(top, facing + deg);
                    edge_near(&b, [x + u, y + v, 20.0])
                })
                .to_vec();
            edges.dedup();
            match blended_counts(&b, kind, size, &edges) {
                Ok((got, _)) if (given - got - off).abs() < 1e-3 => {}
                Ok((got, _)) => {
                    failed.push(format!(
                        "{kind:?} {size} on {top}, {bottom}, {deep} facing {facing}: {} for {off}",
                        given - got
                    ));
                }
                Err(e) => failed.push(format!(
                    "{kind:?} {size} on {top}, {bottom}, {deep} facing {facing}: {e}"
                )),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A cylinder r 15 along X (x -30 to 30), its seam at `xseam` degrees about X from +Y toward
/// +Z, joined with a cylinder r 10 along Z (z -30 to 30), its seam at `zseam` degrees about Z
/// from +X. The two intersection curves are mirror images under z -> -z. The X seam at 90
/// crosses the top one at (+-10, 0, 15) and splits it in two, at -90 the bottom one, at 0
/// neither; the Z seam puts each curve's vertex at its angle (#25530).
fn crossed_cylinders(xseam: f64, zseam: f64) -> Body {
    let x = make_cylinder([0.0; 3], 15.0, 60.0).unwrap();
    let turn = (xseam + 90.0 - seam_angle(&x)).to_radians();
    let spin = rotation([0.0; 3], [0.0, 0.0, 1.0], turn).unwrap();
    let lay = rotation([0.0; 3], [0.0, 1.0, 0.0], std::f64::consts::FRAC_PI_2).unwrap();
    let map = then(
        &then(&spin, &lay).unwrap(),
        &translation([-30.0, 0.0, 0.0]).unwrap(),
    )
    .unwrap();
    x.transform(&map).unwrap();
    let z = make_cylinder([0.0, 0.0, -30.0], 10.0, 60.0).unwrap();
    let spin = (zseam - seam_angle(&z)).to_radians();
    z.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], spin).unwrap())
        .unwrap();
    boolean(x, z, BooleanOp::Union).unwrap().unwrap()
}

/// A blend of the cylinders' intersection curve is the same solid wherever either cylinder's
/// seam lies: across the curve, splitting it in two, or at another point of it (#25530: a
/// chamfer 1 across the X seam, or with the Z seam at 90 or 45, added 84.48 or 33.82 mm3
/// against 16.92, a valid body). Each piece the seams' vertices cut the curve into takes a blend
/// face, as a round's does.
#[test]
fn a_blend_across_the_other_cylinders_seam_equals_its_twin() {
    all_fixes();
    // the curves' points at 20 degrees about Z, off every seam placed below
    let (c, s) = (
        10.0 * 20f64.to_radians().cos(),
        10.0 * 20f64.to_radians().sin(),
    );
    let h = (225.0 - s * s).sqrt();
    let (top, bottom) = ([c, s, h], [c, s, -h]);
    for (kind, size) in [(Blend::Chamfer, 1.0), (Blend::Round, 1.0)] {
        let plain = crossed_cylinders(0.0, 0.0);
        let given = volume(&plain);
        // the intersection curves are fitted: their edges hold the exact curve within 1e-5
        let reference = blended_edge(&plain, kind, size, edge_within(&plain, top, 1e-5))
            .unwrap_or_else(|e| panic!("{kind:?} with the seams off the curves' middles: {e}"));
        let mut failed = Vec::new();
        // `more`: the pieces the seams' vertices add to the curve, a blend face each, as the
        // round's are today (deliberately exact: a change in that is to be seen)
        for (xseam, zseam, at, more) in [
            (0.0, 0.0, bottom, 0),
            (90.0, 0.0, top, 1),
            (90.0, 0.0, bottom, 0),
            (-90.0, 0.0, bottom, 1),
            (-90.0, 0.0, top, 0),
            (0.0, 90.0, top, 0),
            (0.0, 45.0, bottom, 0),
            (90.0, 45.0, top, 2),
        ] {
            let b = crossed_cylinders(xseam, zseam);
            let faces = reference.1 + more;
            match blended_edge(&b, kind, size, edge_within(&b, at, 1e-5)) {
                Ok(got) if rel(got.0, reference.0) < 1e-7 && got.1 == faces => {}
                Ok(got) => failed.push(format!(
                    "seams {xseam}, {zseam} at z {:.3}: added {:.4} with {} faces against {:.4} with {faces}",
                    at[2],
                    got.0 - given,
                    got.1,
                    reference.0 - given,
                )),
                Err(e) => failed.push(format!("seams {xseam}, {zseam} at z {:.3}: {e}", at[2])),
            }
        }
        assert!(failed.is_empty(), "{kind:?}: {failed:#?}");
    }
}

/// The station where the faces' wedge is narrowest along a curve whose wedge varies: with the
/// Z seam at 90 the top curve's middle is at (0, -10, 11.18), where the faces open to 131.8
/// degrees, and the station is where they meet square, at (+-10, 0, 15) (#25530).
#[test]
fn the_narrowest_wedge_of_the_crossing_curve_is_off_its_middle() {
    use solidcore::blend::chamfer_side::{narrowest_wedge_station, wedge_at_middle};
    all_fixes();
    let b = crossed_cylinders(0.0, 90.0);
    let (c, s) = (
        10.0 * 20f64.to_radians().cos(),
        10.0 * 20f64.to_radians().sin(),
    );
    let i = edge_within(&b, [c, s, (225.0 - s * s).sqrt()], 1e-5);
    let (k, mut brep) = kernel_copy(&b);
    let e = brep.edge_list()[i];
    let middle = wedge_at_middle(&k, &mut brep, e).unwrap().to_degrees();
    // the outward normals there are 48.19 degrees apart (the faces open to 131.81), not square
    assert!(
        (middle - 90.0).abs() > 30.0,
        "the middle's normals {middle}"
    );
    let t = narrowest_wedge_station(&k, &mut brep, e, 1e-9).unwrap();
    let p = edge::curve(&brep, e)
        .unwrap()
        .unwrap()
        .evaluate_point(&k, t)
        .unwrap();
    assert!(
        (p.x.abs() - 10.0).abs() < 1e-3 && p.y.abs() < 1e-3 && (p.z - 15.0).abs() < 1e-3,
        "the station {p:?}"
    );
}

/// The stock of solidcraft#26811: a cylinder r 100, 100 tall, its seam at `seam` degrees from
/// +X, with everything past the plane y + 0.4 z = 60 cut off. The slanted flat meets the
/// cylinder along two edges, mirror images in the plane x = 0, through (+-91.652, 40, 50);
/// its lower corners are (+-80, 60, 0), at 36.87 and 143.13 degrees.
fn slanted_flat(seam: f64) -> Body {
    let stock = seam_at(make_cylinder([0.0; 3], 100.0, 100.0).unwrap(), seam);
    // the half space y >= 0 leant about +X so that +Y is the flat's normal (0, 1, 0.4), and
    // moved along that normal onto the flat
    let tool = make_box([-200.0, 0.0, -300.0], [400.0, 300.0, 600.0]).unwrap();
    let lean = rotation([0.0; 3], [1.0, 0.0, 0.0], 0.4_f64.atan()).unwrap();
    let onto = translation([0.0, 60.0 / 1.16, 0.4 * 60.0 / 1.16]).unwrap();
    tool.transform(&then(&lean, &onto).unwrap()).unwrap();
    boolean(stock, tool, BooleanOp::Subtract).unwrap().unwrap()
}

/// solidcraft#26811: a round on the slanted flat's +X edge with the cylinder's seam at 35.128
/// degrees, 1.74 degrees short of the flat's lower corner. The seam's ruling runs from the
/// bottom rim up to the edge at z = 6.149, and splits the cylinder's face there: a wedge
/// between 6.86 of the edge, 3.04 of the rim and the seam is a face of its own, and the edge is
/// two pieces. The round's contact line on the cylinder passes the seam's foot from radius
/// 4.903 ((100 - r) sin 35.128 = 60 - r sqrt 1.16), where the wedge has no edge left for the
/// rail to end on. A seam is the surface's parameterisation, so the round is the one the same
/// stock gives with its seam at 180 degrees, away from both edges, and (the stock is its own
/// mirror image in x = 0) the one on the -X edge.
/// - Both pieces picked: refused as larger than its faces allow at every radius from 4.91.
///   The split was not read as one, because the cylinder's rim is an arc of 252 degrees and
///   only edges under half a turn were enclosed.
/// - One piece picked, the long or the short: refused at every radius, the corner's edges not
///   computed. The other piece is the same edge past the seam, and no round ends in the
///   middle of a smooth edge.
///
/// Radius 3.5 is where the wedge's rim piece (3.04) is first no longer than the round reaches
/// while the rail still ends on it; 4.91 lies between the seam's foot and the short
/// piece's length; 10 is past both.
#[test]
fn a_round_beside_a_seam_that_ends_on_its_edge_equals_its_twin() {
    all_fixes();
    let (at, mirror, on_short) = (
        [91.652, 40.0, 50.0],
        [-91.652, 40.0, 50.0],
        [80.903, 58.777, 3.057],
    );
    for r in [3.5, 4.91, 10.0] {
        let twin = slanted_flat(180.0);
        let reference = blended_edge(&twin, Blend::Round, r, edge_within(&twin, at, 1e-2))
            .unwrap_or_else(|e| panic!("r {r}: the twin (seam at 180) builds: {e}"));
        let b = slanted_flat(35.128);
        let mirrored = blended_edge(&b, Blend::Round, r, edge_within(&b, mirror, 1e-2))
            .unwrap_or_else(|e| panic!("r {r}: the -X edge builds: {e}"));
        assert!(
            rel(mirrored.0, reference.0) < 1e-9,
            "r {r}: the -X edge's volume {} against the twin's {}",
            mirrored.0,
            reference.0
        );
        let b = slanted_flat(35.128);
        let (long, short) = (edge_within(&b, at, 1e-2), edge_within(&b, on_short, 1e-2));
        assert_ne!(long, short, "the seam splits the +X edge in two");
        for (what, picks) in [
            ("both pieces", vec![long, short]),
            ("the long piece", vec![long]),
            ("the short piece", vec![short]),
        ] {
            let b = slanted_flat(35.128);
            let got = blended_counts(&b, Blend::Round, r, &picks)
                .unwrap_or_else(|e| panic!("r {r}, {what}: {e}"));
            assert!(
                rel(got.0, reference.0) < 1e-9,
                "r {r}, {what}: volume {} against the twin's {}",
                got.0,
                reference.0
            );
        }
    }
}

/// solidcraft#36895: a chamfer on an edge of the slanted flat holds its setback all along it
/// wherever the cylinder's seam is. The wedge turns along the edge, so one offset for all of it
/// is another size (0.02 % of the part on the issue's), which is what a seam gave in two places:
/// - on the edge (11.5 to 36.9 degrees for the +X one), where it is two pieces, which were a
///   chain of two edges and kept one offset;
/// - on the wall that stays (180 to 360), where the seam splits the wall's rims: the far piece of
///   a rim comes back to the flat at its other edge, where a ball of size 0 touches both, and
///   that was read, or not, as the largest chamfer there is room for.
///
/// The stock with its seam at 90 degrees, cut away, has neither, and is its own mirror image.
#[test]
fn a_chamfer_on_a_slanted_flat_has_one_size_wherever_the_seam_is() {
    all_fixes();
    let edges = [[91.652, 40.0, 50.0], [-91.652, 40.0, 50.0]];
    let chamfered = |seam: f64, at: [f64; 3], both: bool| {
        let b = slanted_flat(seam);
        let mut picks = vec![edge_within(&b, at, 1e-2)];
        if both {
            picks.push(edge_within(&b, [80.903, 58.777, 3.057], 1e-2));
        }
        blended_counts(&b, Blend::Chamfer, 3.5, &picks)
            .unwrap_or_else(|e| panic!("seam at {seam}, {at:?}: {e}"))
            .0
    };
    let twin = chamfered(90.0, edges[0], false);
    let check = |got: f64, what: &str| {
        // the chamfer takes some 700 of the part's two million
        assert!(
            (got - twin).abs() < 1e-3,
            "{what}: volume {got} against the twin's {twin}"
        );
    };
    for seam in [
        4.5, 5.0, 5.5, 15.0, 20.0, 28.0, 35.128, 60.0, 150.0, 185.0, 190.0, 205.0, 215.0, 230.0,
        252.0, 275.0, 295.0, 315.0, 335.0, 350.0, 352.5, 353.0, 353.5,
    ] {
        for at in edges {
            check(
                chamfered(seam, at, false),
                &format!("seam at {seam}, {at:?}"),
            );
        }
    }
    check(
        chamfered(35.128, edges[0], true),
        "both pieces of the split edge",
    );
}

/// The volume the ball of radius `r` fills at the foot of a pipe of radius `a` along x, its axis
/// `a` above the circle where the wall of a tank of radius `big` along z runs on into a half ball,
/// integrated from the closed form of the ball's envelope, not from a body.
///
/// The ball's centre keeps `r` from both: at angle `t` from straight down round the pipe's axis
/// it lies `a + r` from that axis and at the x of the tank `r` larger. In the half plane at `phi`
/// round the pipe's axis, `rho` from it, the ball's reach toward the tank is the least x of its
/// near side over all `t`, and the fillet is what lies between the tank and that reach, from the
/// pipe out to where the two meet (the ball touches the tank). `rho = a + r (1 - cos u)` takes the
/// reach's upright start at the pipe out of the integrand.
fn touching_pipe_foot_round(big: f64, a: f64, r: f64) -> f64 {
    use std::f64::consts::{FRAC_PI_2, TAU};
    /// The least value of `f` between `lo` and `hi` and where it is.
    fn least(f: &dyn Fn(f64) -> f64, mut lo: f64, mut hi: f64) -> (f64, f64) {
        let g = 0.5 * (5.0_f64.sqrt() - 1.0);
        for _ in 0..45 {
            let (m, n) = (hi - g * (hi - lo), lo + g * (hi - lo));
            if f(m) < f(n) {
                hi = n;
            } else {
                lo = m;
            }
        }
        let at = 0.5 * (lo + hi);
        (f(at), at)
    }
    // the tank grown by `by`, at `rho` from the pipe's axis at the angle `t` round it
    let tank = |rho: f64, t: f64, by: f64| {
        let (y, z) = (rho * det::sin(t), a - rho * det::cos(t));
        let z = z.max(0.0);
        ((big + by) * (big + by) - y * y - z * z).sqrt()
    };
    let out = a + r;
    let gap = |phi: f64, rho: f64| {
        let near = |t: f64| {
            let off = rho * rho + out * out - 2.0 * rho * out * det::cos(phi - t);
            if off >= r * r {
                f64::MAX
            } else {
                tank(out, t, r) - (r * r - off).sqrt()
            }
        };
        let half = det::acos(((rho * rho + out * out - r * r) / (2.0 * rho * out)).min(1.0));
        least(&near, phi - half, phi + half).0 - tank(rho, phi, 0.0)
    };
    let (turns, steps) = (120, 32);
    let mut volume = 0.0;
    for i in 0..turns {
        let phi = TAU * f64::from(i) / f64::from(turns);
        let at = |u: f64| gap(phi, a + r * (1.0 - det::cos(u)));
        let end = least(&at, 0.05, 1.3 * FRAC_PI_2).1;
        // Simpson's rule; the integrand is zero at both ends
        for j in 1..steps {
            let u = end * f64::from(j) / f64::from(steps);
            let weight = if j % 2 == 1 { 4.0 } else { 2.0 };
            let rho = a + r * (1.0 - det::cos(u));
            volume += weight * at(u) * rho * r * det::sin(u) * end / f64::from(steps) / 3.0 * TAU
                / f64::from(turns);
        }
    }
    volume
}

/// SolidCraft #41861: a tank of radius 20 with a half ball on top and a pipe through its side at
/// the height where its foot, on the ball, just touches the circle at which wall and ball meet.
/// The Join gives the foot and the circle one vertex there, which no corner of a round takes, so
/// the round of the foot was refused at every length of the pipe (but one, where the Join left an
/// edge 0.0004 long), however the tank's and the pipe's seams lay. The ball rolls past the point
/// onto the wall and back: the round is one closed band, its volume the integral's, whichever
/// piece of the foot is picked, at the issue's radii and at 2.5 and 10 times the size.
#[test]
fn the_foot_of_a_pipe_that_touches_the_circle_under_a_dome_is_rounded() {
    all_fixes();
    // the size, the pipe's radius and length, the round's radius, the tank's and the pipe's turns
    let cases = [
        (1.0, 5.0, 59.0, 2.0, 0.0, 0.0),
        (1.0, 5.0, 45.0, 1.0, 0.0, 90.0),
        (1.0, 4.0, 60.0, 2.0, 0.0, 35.0),
        (1.0, 5.0, 80.0, 1.0, 35.0, 35.0),
        (1.0, 4.0, 58.0, 1.0, 180.0, 0.0),
        (1.0, 5.0, 59.0, 2.0, 180.0, 35.0),
        (2.5, 5.0, 59.0, 1.0, 0.0, 180.0),
        (10.0, 5.0, 59.0, 2.0, 90.0, 270.0),
    ];
    for (size, a, length, r, tank_turn, pipe_turn) in cases {
        let (tank_turn, pipe_turn): (f64, f64) = (tank_turn, pipe_turn);
        let what =
            format!("size {size}, pipe {a} x {length}, r {r}, turns {tank_turn} {pipe_turn}");
        let z = [0.0, 0.0, 1.0];
        let wall = make_cylinder([0.0; 3], 20.0 * size, 30.0 * size).unwrap();
        let ball = make_sphere([0.0, 0.0, 30.0 * size], 20.0 * size).unwrap();
        let tank = boolean(wall, ball, BooleanOp::Union).unwrap().unwrap();
        tank.transform(&rotation([0.0; 3], z, tank_turn.to_radians()).unwrap())
            .unwrap();
        let pipe = make_cylinder([0.0; 3], a * size, length * size).unwrap();
        let along = then(
            &rotation([0.0; 3], z, pipe_turn.to_radians()).unwrap(),
            &rotation([0.0; 3], [0.0, 1.0, 0.0], std::f64::consts::FRAC_PI_2).unwrap(),
        )
        .unwrap();
        let placed = then(&along, &translation([0.0, 0.0, (30.0 + a) * size]).unwrap()).unwrap();
        pipe.transform(&placed).unwrap();
        let part = boolean(tank, pipe, BooleanOp::Union).unwrap().unwrap();
        let before = part.volume(1e-8).unwrap();
        // a point of the foot on the ball, a radian from its highest one, where a seam may end
        let (y, z) = (a * det::sin(2.0), a - a * det::cos(2.0));
        let x = (400.0 - y * y - z * z).sqrt();
        let foot = edge_within(&part, [x * size, y * size, (30.0 + z) * size], 1e-4 * size);
        blend(
            &part,
            Blend::Round,
            &[foot],
            &[r * size],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(part.check(CheckLevel::All).unwrap().is_valid(), "{what}");
        let added = (part.volume(1e-8).unwrap() - before) / (size * size * size);
        let want = touching_pipe_foot_round(20.0, a, r);
        assert!(
            (added - want).abs() < 2e-5 * want,
            "{what}: {added}, {want}"
        );
    }
}

/// SolidCraft #41861, the same foot with a radius for each of its three pieces: at the two seams'
/// ends and at the touch the kernel's vertices cut it into pieces between the same two faces. Two
/// radii there are refused, the part as it was, where the second one was lost without a word (1,
/// 2 and 1 mm gave the round of 1 mm all the way round). Of one radius the three make one round.
#[test]
fn two_radii_on_a_foot_that_touches_the_circle_are_not_made_one() {
    all_fixes();
    let (big, a) = (20.0, 5.0);
    let wall = make_cylinder([0.0; 3], big, 30.0).unwrap();
    let ball = make_sphere([0.0, 0.0, 30.0], big).unwrap();
    let tank = boolean(wall, ball, BooleanOp::Union).unwrap().unwrap();
    let pipe = make_cylinder([0.0; 3], a, 59.0).unwrap();
    // the pipe's seam to the side, a quarter round from the touch and from the tank's seam
    let along = then(
        &rotation([0.0; 3], [0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_2).unwrap(),
        &rotation([0.0; 3], [0.0, 1.0, 0.0], std::f64::consts::FRAC_PI_2).unwrap(),
    )
    .unwrap();
    let placed = then(&along, &translation([0.0, 0.0, 30.0 + a]).unwrap()).unwrap();
    pipe.transform(&placed).unwrap();
    let part = boolean(tank, pipe, BooleanOp::Union).unwrap().unwrap();
    let before = part.volume(1e-8).unwrap();
    // the foot at 45 and 135 degrees round the pipe on both sides, straight down being 0
    let mut pieces: Vec<usize> = Vec::new();
    for turn in [45.0_f64, 135.0, 225.0, 315.0] {
        let (y, z) = (
            a * det::sin(turn.to_radians()),
            a - a * det::cos(turn.to_radians()),
        );
        let x = (big * big - y * y - z * z).sqrt();
        let piece = edge_within(&part, [x, y, 30.0 + z], 1e-4);
        if !pieces.contains(&piece) {
            pieces.push(piece);
        }
    }
    assert_eq!(pieces.len(), 3);
    for other in 0..3 {
        let radii: Vec<f64> = (0..3).map(|i| if i == other { 2.0 } else { 1.0 }).collect();
        let done = blend(&part, Blend::Round, &pieces, &radii, &[], Corners::Filled);
        assert!(done.is_err(), "{radii:?}");
        assert!(
            (part.volume(1e-8).unwrap() - before).abs() < 1e-6,
            "{radii:?}"
        );
    }
    blend(
        &part,
        Blend::Round,
        &pieces,
        &[1.0; 3],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let added = part.volume(1e-8).unwrap() - before;
    let want = touching_pipe_foot_round(big, a, 1.0);
    assert!((added - want).abs() < 2e-5 * want, "{added}, {want}");
}

/// solidcraft#37468: a chamfer of 0.147 on the slanted edge of a cylinder r 20.64, 35.36 tall, with
/// everything past the plane x = 2.618 - 10.508 z / 35.36 cut off, has one size wherever the seam
/// is. The section at the edge's lower end does not lie on both faces, so its solve moved off to
/// another station of the edge, 11 along the rim for a chamfer of 0.147, and the chamfer's end was
/// looked for from there: it was not found with the seam at -84 to 12 degrees, and the chamfer
/// was made with one offset for all of the edge, 5 % too large.
///
/// To first order it takes `size^2 / 2` times the sine of the angle between the faces, along the
/// edge: 0.3921. The faces curve in under the chamfer, by some `size / r` of it, 1 %.
#[test]
fn a_small_chamfer_on_a_steep_flat_has_one_size_wherever_the_seam_is() {
    all_fixes();
    let (r, h, x0) = (20.64_f64, 35.36, 2.618);
    let slope = 10.508 / h;
    let part = |seam: f64| {
        let stock = seam_at(make_cylinder([0.0; 3], r, h).unwrap(), seam);
        // the half space x >= 0 leant about +Y so that +X is the flat's normal (1, 0, slope), and
        // moved along that normal onto the flat
        let tool = make_box([0.0, -50.0, -150.0], [150.0, 100.0, 300.0]).unwrap();
        let lean = rotation([0.0; 3], [0.0, 1.0, 0.0], -slope.atan()).unwrap();
        let along = x0 / (1.0 + slope * slope);
        let onto = translation([along, 0.0, along * slope]).unwrap();
        tool.transform(&then(&lean, &onto).unwrap()).unwrap();
        boolean(stock, tool, BooleanOp::Subtract).unwrap().unwrap()
    };
    let z = 0.37 * h;
    let x = x0 - slope * z;
    for seam in [
        180.0, -88.0, -84.0, -60.0, -40.0, 0.0, 8.0, 12.0, 16.0, 60.0,
    ] {
        let b = part(seam);
        let whole = volume(&b);
        let picks = [edge_within(&b, [x, (r * r - x * x).sqrt(), z], 1e-2)];
        let got = blended_counts(&b, Blend::Chamfer, 0.147, &picks)
            .unwrap_or_else(|e| panic!("seam at {seam}: {e}"));
        let taken = whole - got.0;
        assert!(
            (taken - 0.3921).abs() < 0.004,
            "seam at {seam}: {taken} taken"
        );
    }
}

/// solidcraft#40887: a tank (a cylinder r 20 up to z = 30, half a ball r 20 on it) with a pipe r 5
/// along +X at height `h` through the smooth circle where the two meet, joined; the pipe's seam
/// at `seam` degrees from straight down. The edge round the pipe is in four pieces, split at the
/// circle (twice), at the ball's seam and at the pipe's.
fn pipe_through_a_dome_s_circle(h: f64, seam: f64) -> Body {
    let wall = seam_at(make_cylinder([0.0; 3], 20.0, 30.0).unwrap(), 90.0);
    let dome = seam_at(make_sphere([0.0, 0.0, 30.0], 20.0).unwrap(), 0.0);
    let tank = boolean(wall, dome, BooleanOp::Union).unwrap().unwrap();
    let pipe = seam_at(make_cylinder([0.0; 3], 5.0, 40.0).unwrap(), seam);
    // +Z to +X, +X to -Z
    let lay = rotation([0.0; 3], [0.0, 1.0, 0.0], std::f64::consts::FRAC_PI_2).unwrap();
    let up = translation([0.0, 0.0, h]).unwrap();
    pipe.transform(&then(&lay, &up).unwrap()).unwrap();
    boolean(tank, pipe, BooleanOp::Union).unwrap().unwrap()
}

/// solidcraft#40887: a round of 2 round the pipe of [`pipe_through_a_dome_s_circle`], the pipe's
/// seam within the round's reach of the circle, so that the seam is moved off the short piece it
/// leaves. The edge goes all the way round the pipe and leaves no gap for it, but the rounding of
/// the pieces' ends left one of 2e-12 degrees between two of them: the seam went there, through
/// the vertex on the circle, and the round was refused ("Corner Edge Computation Failure") or
/// built, as the rounding fell.
///
/// The volume the round adds is the same wherever the seam is. It is the space between the ball
/// and the two walls, integrated in the planes square to the path of the ball's centre (a point
/// 22 from the tank's axis or the dome's centre and 7 from the pipe's axis), each plane's area
/// weighted by its distance from the path's axis of curvature, to 2e-6.
#[test]
fn a_round_all_the_way_round_a_pipe_does_not_move_its_seam_onto_a_vertex() {
    all_fixes();
    // the circle's vertices are at 154.16, 143.13, 134.43 and 126.87 degrees each way
    for (h, seam, want) in [
        (25.5, 145.0, 20.00327),
        (25.5, -153.0, 20.00327),
        (26.0, 138.0, 19.70208),
        (26.0, -144.0, 19.70208),
        (26.5, -135.0, 19.38722),
        (27.0, 125.13, 19.06503),
    ] {
        let b = pipe_through_a_dome_s_circle(h, seam);
        let (k, brep) = kernel_copy(&b);
        let picks: Vec<usize> = brep
            .edge_list()
            .iter()
            .enumerate()
            .filter(|&(_, &e)| {
                let interval = brep.edge(e).unwrap().interval;
                let curve = edge::curve(&brep, e).unwrap().unwrap();
                [0.0, 0.3, 0.7, 1.0].into_iter().all(|t| {
                    let p = curve.evaluate_point(&k, interval.evaluate(t)).unwrap();
                    (p.y.hypot(p.z - h) - 5.0).abs() < 1e-4 && p.x < 21.0
                })
            })
            .map(|(i, _)| i)
            .collect();
        assert_eq!(picks.len(), 4, "height {h}, seam {seam}: the edge's pieces");
        let before = volume(&b);
        let (after, _) = blended_counts(&b, Blend::Round, 2.0, &picks)
            .unwrap_or_else(|e| panic!("height {h}, seam {seam}: {e}"));
        let added = after - before;
        assert!(
            (added - want).abs() < 1e-5,
            "height {h}, seam {seam}: adds {added}, not {want}"
        );
    }
}

/// A ring (a torus of `major` and `minor` radius) with its top cut flat at `flat` and a notch
/// `width` wide and `depth` deep cut across the flat, its middle at `at` degrees from the ring's
/// seam.
fn notched_ring([major, minor, flat]: [f64; 3], [width, depth]: [f64; 2], at: f64) -> Body {
    let ring = make_torus([0.0; 3], major, minor).unwrap();
    let wide = 4.0 * (major + minor);
    let above = make_box([-0.5 * wide, -0.5 * wide, flat], [wide, wide, 20.0]).unwrap();
    let ring = boolean(ring, above, BooleanOp::Subtract).unwrap().unwrap();
    let corner = [major - 1.4 * minor, -0.5 * width, flat - depth];
    let notch = make_box(corner, [2.8 * minor, width, 20.0]).unwrap();
    let turn = rotation([0.0; 3], [0.0, 0.0, 1.0], at.to_radians()).unwrap();
    notch.transform(&turn).unwrap();
    boolean(ring, notch, BooleanOp::Subtract).unwrap().unwrap()
}

/// What a round of `r` takes off the outer rim of the flat of [`notched_ring`]. Its section, the
/// same all round, lies between the flat, the tube's circle and the ball's, whose centre is
/// `minor - r` from the tube's and `r` under the flat: its area and its moment about the ring's
/// axis are integrals over the two arcs. Pappus gives the whole ring's volume; the notch, whose
/// walls are parallel, leaves out `width` times the area (to `width^2 / 24` of its square radius,
/// under 1e-6 of it here).
fn round_off_the_rim([major, minor, flat]: [f64; 3], width: f64, r: f64) -> f64 {
    let up = flat - r;
    let out = ((minor - r).powi(2) - up * up).sqrt();
    // the integrals of x dz and x^2 / 2 dz along an arc about (cx, _) from angle `a` to `z`
    let arc = |cx: f64, rad: f64, a: f64, z: f64| {
        let at = |t: f64| {
            let (sin, cos) = t.sin_cos();
            let square = 0.5 * (t + sin * cos);
            let cube = sin - sin.powi(3) / 3.0;
            [
                rad * (cx * sin + rad * square),
                0.5 * rad * (cx * cx * sin + 2.0 * cx * rad * square + rad * rad * cube),
            ]
        };
        [at(z)[0] - at(a)[0], at(z)[1] - at(a)[1]]
    };
    let touch = up.atan2(out);
    let tube = arc(0.0, minor, touch, (flat / minor).asin());
    let ball = arc(out, r, touch, std::f64::consts::FRAC_PI_2);
    let (area, moment) = (tube[0] - ball[0], tube[1] - ball[1]);
    std::f64::consts::TAU * (major * area + moment) - width * area
}

/// solidcraft#40887: the flat rim of a ring with a narrow notch (0.1 to 0.6 degrees) on the ring's
/// seam or a little past it. The notch is the only gap the rim leaves, and the seam goes into it
/// where a piece the seam cuts off the rim is too short for the round. Passed over as too narrow,
/// the seam stayed across the rim 0.0016 from the notch and the round of the larger ring was
/// refused (`TooLarge`). A notch off the seam gives the same volume.
#[test]
fn a_ring_s_seam_goes_into_a_narrow_notch_of_its_rim() {
    all_fixes();
    let small = [17.543_f64, 4.704, 3.142272];
    let large = [29.936, 7.123, 2.306];
    for (ring, notch, at, r) in [
        (large, [0.064, 2.146], 0.0525, 1.965),
        (large, [0.064, 2.146], 100.0, 1.965),
        (small, [0.091854828, 0.754], 0.15, 1.34),
        (small, [0.091854828, 0.754], 100.0, 1.34),
        (small, [0.2, 0.754], 0.0, 1.34),
    ] {
        let rim = ring[0] + (ring[1] * ring[1] - ring[2] * ring[2]).sqrt();
        let b = notched_ring(ring, notch, at);
        let (k, brep) = kernel_copy(&b);
        let picks: Vec<usize> = brep
            .edge_list()
            .iter()
            .enumerate()
            .filter(|&(_, &e)| {
                let interval = brep.edge(e).unwrap().interval;
                let curve = edge::curve(&brep, e).unwrap().unwrap();
                [0.0, 0.3, 0.7, 1.0].into_iter().all(|t| {
                    let p = curve.evaluate_point(&k, interval.evaluate(t)).unwrap();
                    (p.x.hypot(p.y) - rim).abs() < 1e-4 && (p.z - ring[2]).abs() < 1e-4
                })
            })
            .map(|(i, _)| i)
            .collect();
        let before = volume(&b);
        let (after, _) = blended_counts(&b, Blend::Round, r, &picks)
            .unwrap_or_else(|e| panic!("ring {ring:?}, notch {notch:?} at {at}: {e}"));
        let (off, want) = (before - after, round_off_the_rim(ring, notch[0], r));
        assert!(
            (off - want).abs() < 1e-5,
            "ring {ring:?}, notch {notch:?} at {at}: takes {off} off, not {want}"
        );
    }
}

/// The socket of solidcraft#21939: a 10 x 5 x 10 block at (-5, 0, 0), a channel r 0.9 cut 6 up
/// from (0, -`d`, 5), its seam at `seam` degrees from +X, and a sphere r 1 about (0, 0, 5) cut.
/// The channel leaves the face y = 0 at x = +-sqrt(0.81 - d^2) and runs over the socket's top.
fn socket_under_channel(d: f64, seam: f64) -> Body {
    let block = make_box([-5.0, 0.0, 0.0], [10.0, 5.0, 10.0]).unwrap();
    let channel = seam_at(make_cylinder([0.0; 3], 0.9, 6.0).unwrap(), seam);
    channel
        .transform(&translation([0.0, -d, 5.0]).unwrap())
        .unwrap();
    let b = boolean(block, channel, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let socket = make_sphere([0.0, 0.0, 5.0], 1.0).unwrap();
    boolean(b, socket, BooleanOp::Subtract).unwrap().unwrap()
}

/// solidcraft#21939: a round of 0.2 on the socket's rim (its edges on the face y = 0) with the
/// channel's seam at 35.128 degrees. For `d` below 0.9 sin 35.128 = 0.5179 the seam's ruling
/// lies inside the block, just past where the channel leaves the face, and splits the channel
/// into its face and a sliver beside the rim's +X end: at d = 0.5 the sliver's edge on the
/// socket is 0.025 long, and the round's end runs on along the channel past it. A seam is the
/// surface's parameterisation, so the round is the one the same part gives with the channel's
/// seam at 180 degrees, outside the block.
#[test]
fn a_round_ending_beside_a_seam_sliver_equals_its_twin() {
    all_fixes();
    let rim = |degrees: f64| {
        let t = degrees.to_radians();
        [t.cos(), 0.0, 5.0 + t.sin()]
    };
    for d in [0.497, 0.5, 0.51] {
        let pieces = |b: &Body| {
            let mut edges = Vec::new();
            for p in [rim(-90.0), rim(-155.0), rim(20.0), rim(200.0)] {
                let e = edge_within(b, p, 1e-6);
                if !edges.contains(&e) {
                    edges.push(e);
                }
            }
            edges
        };
        let twin = socket_under_channel(d, 180.0);
        let reference = blended_counts(&twin, Blend::Round, 0.2, &pieces(&twin))
            .unwrap_or_else(|e| panic!("d {d}: the twin (seam at 180) builds: {e}"));
        let b = socket_under_channel(d, 35.128);
        let got = blended_counts(&b, Blend::Round, 0.2, &pieces(&b))
            .unwrap_or_else(|e| panic!("d {d}: {e}"));
        assert!(
            rel(got.0, reference.0) < 1e-9,
            "d {d}: volume {} against the twin's {}",
            got.0,
            reference.0
        );
    }
}

/// solidcraft#40918: an oval blade joined to a hub of radius `hub` about +Z, its seam `seam`
/// degrees from +X. The blade's outline is one closed spline through eight points, 18 across and
/// 5 along the hub, drawn on the plane x = 6 and extruded 45 along +X; everything is `scale`
/// times that.
fn blade_on_hub(hub: f64, seam: f64, scale: f64) -> Body {
    const OUTLINE: [[f64; 2]; 9] = [
        [9.0, 0.0],
        [6.364, 1.768],
        [0.0, 2.5],
        [-6.364, 1.768],
        [-9.0, 0.0],
        [-6.364, -1.768],
        [0.0, -2.5],
        [6.364, -1.768],
        [9.0, 0.0],
    ];
    oval_on_hub(&OUTLINE, [6.0, 45.0], [hub, 18.0], seam, scale)
}

/// A blade with the closed outline through `outline`, drawn on the plane x = `from` and extruded
/// `long` along +X, joined to a hub of radius `hub` that reaches `half` either way along Z, its
/// seam `seam` degrees from +X; everything `scale` times.
fn oval_on_hub(
    outline: &[[f64; 2]; 9],
    [from, long]: [f64; 2],
    [hub, half]: [f64; 2],
    seam: f64,
    scale: f64,
) -> Body {
    use solidcore_ops::sweep::{extrude, join_profile_pieces, Curve, DraftCorner};
    use solidcore_record::{Plane, Seg2, Vec2, Vec3};
    let points = outline.map(|[x, y]| Vec2::new(x * scale, y * scale));
    let plane = Plane {
        origin: Vec3::new(from * scale, 0.0, 0.0),
        x: Vec3::Y,
        y: Vec3::Z,
    };
    let pieces: Vec<Curve> = solidcore_ops::fit_projection::fit_beziers(&points, true)
        .unwrap()
        .into_iter()
        .map(|[p0, p1, p2, p3]| Curve::from_seg2(&Seg2::Cubic { p0, p1, p2, p3 }, &plane).unwrap())
        .collect();
    let blade = extrude(
        &[join_profile_pieces(&pieces).unwrap()],
        [1.0, 0.0, 0.0],
        long * scale,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let hub = seam_at(
        make_cylinder([0.0, 0.0, -half * scale], hub * scale, 2.0 * half * scale).unwrap(),
        seam,
    );
    boolean(hub, blade, BooleanOp::Union).unwrap().unwrap()
}

/// The seam of the hub as SolidCraft makes a cylinder's, 0.6131 rad from +X, in degrees. On a hub
/// of radius 15.6 to 16.25 it lies between the end of the blade's foot (9 from the middle) and
/// the contact line of a round of 1.
const HUB_SEAM: f64 = 35.128;

/// solidcraft#40918: the foot of the blade rounded or chamfered where the contact line only just
/// crosses the hub's seam and comes back: refused with status 1005 or as no solid, whichever step met the
/// crossing first. The twin has the hub's seam on the blade's other side.
#[test]
fn a_blend_of_a_blade_s_foot_just_over_the_hub_s_seam_equals_its_twin() {
    all_fixes();
    for (hub, kind, size, scale) in [
        (16.0, Blend::Round, 0.8, 1.0),
        (16.0, Blend::Round, 1.0, 1.0),
        (16.0, Blend::Round, 1.2, 1.0),
        (16.0, Blend::Round, 1.5, 1.0),
        (16.0, Blend::Round, 2.0, 1.0),
        (16.0, Blend::Round, 3.0, 1.0),
        (15.7, Blend::Round, 1.0, 1.0),
        (16.45, Blend::Round, 1.0, 1.0),
        (16.0, Blend::Round, 1.0, 0.01),
        (16.0, Blend::Round, 1.0, 1000.0),
        (15.8, Blend::Chamfer, 1.0, 1.0),
        (16.0, Blend::Chamfer, 2.0, 1.0),
    ] {
        let row = format!("hub {hub}, {kind:?} {size}, times {scale}");
        let at = [hub * scale, 0.0, 2.5 * scale];
        let blade = |seam: f64| {
            let b = blade_on_hub(hub, seam, scale);
            let e = edge_within(&b, at, 1e-5);
            let before = volume(&b);
            let made = blended_edge(&b, kind, size * scale, e);
            (b, before, made)
        };
        let (_, bare, twin) = blade(145.0);
        let (volume, faces) = twin.unwrap_or_else(|e| panic!("{row}: the twin builds: {e}"));
        assert!(volume > bare, "{row}: the blend fills the foot");
        let (b, _, made) = blade(HUB_SEAM);
        let got = made.unwrap_or_else(|e| panic!("{row}: {e}"));
        assert!(
            rel(got.0, volume) < 1e-9 && got.1 == faces,
            "{row}: {got:?}, the twin {volume} with {faces} faces"
        );
        // the hub's seam is back where it was
        let (k, mut brep) = kernel_copy(&b);
        let mut on_hub = 0;
        for e in brep.edge_list().to_vec() {
            if !edge::is_seam(&k, &mut brep, e).unwrap() {
                continue;
            }
            let on = edge::interval(&brep, e).unwrap();
            let m = edge::curve(&brep, e)
                .unwrap()
                .unwrap()
                .evaluate_point(&k, on.evaluate(0.5))
                .unwrap();
            if (m.x.hypot(m.y) / (hub * scale) - 1.0).abs() < 1e-9 {
                assert!(
                    (m.y.atan2(m.x).to_degrees() - HUB_SEAM).abs() < 1e-6,
                    "{row}: a seam at {m:?}"
                );
                on_hub += 1;
            }
        }
        assert!(on_hub > 0, "{row}: the hub has a seam");
    }
}

/// solidcraft#40918: the middle of the gap the blade's foot leaves round the hub is opposite the
/// blade's middle, where its outline has a knot, so a seam there puts a quarter line of the hub
/// on that knot. [`seam_turns_off_chain_knots`] turns it on until each quarter line is well off
/// every knot, and stays in the gap.
#[test]
fn a_seam_turned_off_a_chain_keeps_its_quarter_lines_off_the_chain_s_knots() {
    use solidcore::blend::chain_seams::seam_turns_off_chain_knots;
    use solidcore::surface::surface::SurfaceKind;
    all_fixes();
    let b = blade_on_hub(16.0, HUB_SEAM, 1.0);
    let i = edge_within(&b, [16.0, 0.0, 2.5], 1e-5);
    let (k, mut brep) = kernel_copy(&b);
    let foot = brep.edge_list()[i];
    let seam_of = |turns: Vec<(_, solidcore::blend::chain_seams::TurnedSeam)>| {
        assert_eq!(turns.len(), 1, "the hub alone is turned");
        let SurfaceKind::Cone(c) = turns[0].1.turned.kind() else {
            panic!("the hub is a cylinder");
        };
        let x = c.rev().position().x_axis();
        x.y.atan2(x.x).to_degrees()
    };
    // how far, in degrees, the nearest quarter line from `seam` is from the direction `at`
    let off = |seam: f64, at: f64| {
        let d = (at - seam).rem_euclid(90.0);
        d.min(90.0 - d)
    };
    let middle = seam_of(seam_turns_off_chain(&k, &mut brep, &[foot]).unwrap());
    assert!(off(middle, 0.0) < 1e-4, "the middle of the gap: {middle}");
    let clear = seam_of(seam_turns_off_chain_knots(&k, &mut brep, &[foot]).unwrap());
    // the outline's points, as angles round the hub
    for y in [0.0_f64, 6.364, 9.0, -6.364, -9.0] {
        let at = (y / 16.0).asin().to_degrees();
        assert!(off(clear, at) > 1.0, "a quarter line of {clear} at {at}");
    }
    assert!(
        clear.abs() > 45.0 + 34.3,
        "the seam {clear} is off the foot"
    );
}

/// solidcraft#40918: the try with the hub's seam turned is for the size asked. A search for the
/// largest size that fits goes by the first try of each of its sizes: a try more for every one of
/// them nearly doubled the time of a blade that stays refused.
#[test]
fn a_size_search_makes_no_try_with_the_hub_s_seam_turned() {
    all_fixes();
    let b = blade_on_hub(16.0, HUB_SEAM, 1.0);
    let foot = edge_within(&b, [16.0, 0.0, 2.5], 1e-5);
    let bare = volume(&b);
    let round = || blended_edge(&b, Blend::Round, 1.0, foot);
    let (searched, spent) =
        solidcore_ops::fuel::counting(|| solidcore_ops::with_estimated_sizes(round));
    assert!(searched.is_err(), "the first try is refused: {searched:?}");
    assert_eq!(volume(&b), bare, "and leaves the body as it was");
    let (asked, more) = solidcore_ops::fuel::counting(round);
    assert!(asked.is_ok(), "the size asked builds: {asked:?}");
    assert!(more > spent, "the try more: {more} steps, not {spent}");
}

/// solidcraft#40918: a round so wide that its ball rolls past the blade's outer end, its rail on
/// the hub across the seam: it needs the seam turned and its overflow trimmed at that end. The
/// twin has the hub's seam on the far side.
#[test]
fn a_round_past_a_blade_s_end_and_over_the_hub_s_seam_equals_its_twin() {
    const OUTLINE: [[f64; 2]; 9] = [
        [9.281, 0.0],
        [6.563, 5.152],
        [0.0, 7.669],
        [-6.563, 5.152],
        [-9.281, 0.0],
        [-6.563, -5.152],
        [0.0, -7.669],
        [6.563, -5.152],
        [9.281, 0.0],
    ];
    const HUB: f64 = 12.5485;
    all_fixes();
    let made = |seam: f64| {
        let b = oval_on_hub(&OUTLINE, [3.765, 25.097], [HUB, 60.0], seam, 1.0);
        let foot = edge_within(&b, [HUB, 0.0, 7.669], 1e-5);
        (volume(&b), blended_edge(&b, Blend::Round, 16.547, foot))
    };
    let (bare, twin) = made(188.0);
    let (volume, faces) = twin.unwrap_or_else(|e| panic!("the twin builds: {e}"));
    assert!(volume > bare, "the round fills the foot");
    let got = made(50.33).1.unwrap_or_else(|e| panic!("{e}"));
    assert!(
        rel(got.0, volume) < 1e-6 && got.1 == faces,
        "{got:?}, the twin {volume} with {faces} faces"
    );
}

/// solidcraft#40918: [`seam_turns_opposite_chain`] keeps the ruling opposite the hub's seam within
/// the foot, however narrow the blade is for its hub, and the quarter lines off the foot's knots.
#[test]
fn a_seam_turned_opposite_a_chain_keeps_its_opposite_ruling_within_the_chain() {
    use solidcore::blend::chain_seams::seam_turns_opposite_chain;
    use solidcore::surface::surface::SurfaceKind;
    all_fixes();
    for hub in [11.0_f64, 16.0, 25.0, 45.0] {
        let b = blade_on_hub(hub, 145.0, 1.0);
        let i = edge_within(&b, [hub, 0.0, 2.5], 1e-5);
        let (k, mut brep) = kernel_copy(&b);
        let foot = brep.edge_list()[i];
        let turns = seam_turns_opposite_chain(&k, &mut brep, &[foot]).unwrap();
        assert_eq!(turns.len(), 1, "hub {hub}: the hub alone is turned");
        let SurfaceKind::Cone(c) = turns[0].1.turned.kind() else {
            panic!("the hub is a cylinder");
        };
        let x = c.rev().position().x_axis();
        let opposite = (-x.y).atan2(-x.x).to_degrees();
        let end = (9.0 / hub).asin().to_degrees();
        assert!(opposite.abs() < end, "hub {hub}: {opposite} within {end}");
        // the outline's points, as angles round the hub
        for y in [0.0_f64, 6.364, 9.0, -6.364, -9.0] {
            let d = ((y / hub).asin().to_degrees() - opposite).rem_euclid(90.0);
            let off = d.min(90.0 - d);
            assert!(off > 0.03 * end, "hub {hub}: a quarter line {off} off {y}");
        }
    }
}

/// solidcraft#40918: the seam is turned on from the gap's middle only where no other face lies on
/// the cylinder as it would be turned, as the blend finds the turned faces again by that surface.
#[test]
fn a_seam_turned_off_a_chain_stays_in_the_middle_where_another_face_has_its_place() {
    use solidcore::blend::chain_seams::seam_turns_off_chain_knots;
    use solidcore::surface::surface::SurfaceKind;
    all_fixes();
    let b = blade_on_hub(16.0, HUB_SEAM, 1.0);
    let i = edge_within(&b, [16.0, 0.0, 2.5], 1e-5);
    let (k, mut brep) = kernel_copy(&b);
    let foot = brep.edge_list()[i];
    let place = |s: &solidcore::surface::surface::Surface| {
        let SurfaceKind::Cone(c) = s.kind() else {
            panic!("the hub is a cylinder");
        };
        *c.rev().position()
    };
    let middle = seam_turns_off_chain(&k, &mut brep, &[foot]).unwrap();
    let on = seam_turns_off_chain_knots(&k, &mut brep, &[foot]).unwrap();
    assert_ne!(place(&on[0].1.turned), place(&middle[0].1.turned));
    // a face away from the foot, given the surface the hub would be turned onto
    let beside = edge::faces(&brep, foot, None).unwrap();
    let other = *brep
        .face_list()
        .iter()
        .find(|f| !beside.contains(f))
        .unwrap();
    brep.face_mut(other).unwrap().surface = Some(on[0].1.turned.clone());
    let kept = seam_turns_off_chain_knots(&k, &mut brep, &[foot]).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(place(&kept[0].1.turned), place(&middle[0].1.turned));
}

/// A disc r 50 and 40 high about +Z, its seam at 35.13 degrees from +X, with both rims rounded 6,
/// and a pipe r 12 joined that runs 90 along +Y from (35, 0, 20): the pipe's foot crosses the
/// disc's seam, and the rounds of the rims have their seams on the same meridian. The pipe's own
/// seam lies at `seam` degrees round its axis from +X, towards the disc's bottom.
fn pipe_on_a_rounded_disc(seam: f64) -> Body {
    let disc = seam_at(make_cylinder([0.0; 3], 50.0, 40.0).unwrap(), 35.13);
    let rims = [
        edge_near(&disc, [0.0, 50.0, 0.0]),
        edge_near(&disc, [0.0, 50.0, 40.0]),
    ];
    blend(&disc, Blend::Round, &rims, &[6.0], &[], Corners::Filled).unwrap();
    let pipe = seam_at(make_cylinder([0.0; 3], 12.0, 90.0).unwrap(), seam);
    let lay = rotation([0.0; 3], [1.0, 0.0, 0.0], -std::f64::consts::FRAC_PI_2).unwrap();
    let onto = translation([35.0, 0.0, 20.0]).unwrap();
    pipe.transform(&then(&lay, &onto).unwrap()).unwrap();
    boolean(disc, pipe, BooleanOp::Union).unwrap().unwrap()
}

/// solidcraft#41240: the round of the pipe's foot rolls over the disc's smooth rims, onto the rims'
/// rounds, and from 5.4 to 6.3 its contact there crosses the rounds' own seams; it was refused as
/// leaving its face. Expected: the volume between the ball rolled round the pipe and the two
/// bodies, integrated along the ball's path (Gauss points, 1e-8 mm3). 5.0 stays off the seams.
/// The pipe's own seam, where the ball has rolled off the disc's side (-54.87) or just beside
/// that (15.13), changes nothing: the round was refused at every size there.
#[test]
fn a_round_that_rolls_over_a_rim_past_the_rims_seam_builds() {
    all_fixes();
    for (r, seam, added) in [
        (5.0, -144.87, 503.240_741_1),
        (5.5, -144.87, 595.299_096_6),
        (6.3, -144.87, 753.052_240_4),
        (5.5, -54.87, 595.299_096_6),
        (6.0, 15.13, 692.470_586_2),
    ] {
        let b = pipe_on_a_rounded_disc(seam);
        let whole = volume(&b);
        let mut foot = Vec::new();
        for i in 0..12 {
            let (s, c) = (30.0 * f64::from(i) + 7.0).to_radians().sin_cos();
            let x = 35.0 + 12.0 * c;
            let e = edge_within(&b, [x, (2500.0 - x * x).sqrt(), 20.0 + 12.0 * s], 1e-5);
            if !foot.contains(&e) {
                foot.push(e);
            }
        }
        // as the app runs a fillet first: the fits measured, not proved
        certifying(false, || {
            blend(&b, Blend::Round, &foot, &[r], &[], Corners::Filled)
        })
        .unwrap_or_else(|e| panic!("{r} at {seam}: {e:?}"));
        b.check_solid().unwrap();
        let made = volume(&b) - whole;
        assert!(
            (made - added).abs() < 1e-3,
            "{r} at {seam}: {made} added, expected {added}"
        );
    }
}

/// A 60 x 40 x 40 block about the X axis with a bore r 8 along it, its seam at `seam` degrees
/// from +Y toward +Z, and a hole r `hole` along +Z from the bore's axis at x = 30 out through the
/// block's top.
fn crossed_bore(hole: f64, seam: f64) -> Body {
    let sub = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let block = make_box([0.0, -20.0, -20.0], [60.0, 40.0, 40.0]).unwrap();
    let bore = seam_at(make_cylinder([0.0; 3], 8.0, 60.0).unwrap(), seam);
    // x to +Y, y to +Z, z to +X: a rotation
    bore.transform(&[
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let across = seam_at(make_cylinder([0.0; 3], hole, 20.0).unwrap(), 35.128);
    across
        .transform(&translation([30.0, 0.0, 0.0]).unwrap())
        .unwrap();
    sub(sub(block, bore), across)
}

/// The angles in degrees from +Y toward +Z of the middles of the seam edges of [`crossed_bore`]'s
/// bore.
fn bore_seams(b: &Body) -> Vec<f64> {
    let (k, mut brep) = kernel_copy(b);
    let mut at = Vec::new();
    for e in brep.edge_list().to_vec() {
        if edge::faces(&brep, e, None).unwrap().len() != 1
            || !edge::is_seam(&k, &mut brep, e).unwrap()
        {
            continue;
        }
        let interval = brep.edge(e).unwrap().interval;
        let m = edge::curve(&brep, e)
            .unwrap()
            .unwrap()
            .evaluate_point(&k, 0.5 * (interval.min() + interval.max()))
            .unwrap();
        if (m.y.hypot(m.z) - 8.0).abs() < 1e-6 {
            at.push(m.z.atan2(m.y).to_degrees());
        }
    }
    at
}

/// What a round of `size` takes off the mouth of a hole r `hole` that meets a bore r `bore`
/// square, axis to axis. The ball's centre runs where the two cylinders `size` larger cross. The
/// volume is the flux of (x, 0, 0), x along the hole, through what bounds it: none through the
/// hole's wall, and through the round and the strip of the bore under it the integral of x over
/// the plane square to the hole.
fn off_crossed_mouth(bore: f64, hole: f64, size: f64) -> f64 {
    // the round's point at `turn` about the hole and `part` of the way from the hole's wall to
    // the bore's, as [along the hole, along the bore, across both]
    let round = |turn: f64, part: f64| -> [f64; 3] {
        let (sin, cos) = turn.sin_cos();
        let (z, y) = ((hole + size) * cos, (hole + size) * sin);
        let x = ((bore + size).powi(2) - y * y).sqrt();
        let to_hole = [0.0, -cos, -sin];
        let to_bore = [-x / (bore + size), 0.0, -y / (bore + size)];
        let between = (to_hole[2] * to_bore[2]).acos();
        let [a, b] = [(1.0 - part) * between, part * between].map(|t| t.sin() / between.sin());
        [
            x + size * (a * to_hole[0] + b * to_bore[0]),
            z + size * (a * to_hole[1] + b * to_bore[1]),
            y + size * (a * to_hole[2] + b * to_bore[2]),
        ]
    };
    // the bore's strip under it, between the same two rims
    let strip = |turn: f64, part: f64| -> [f64; 3] {
        let ([_, z0, y0], [_, z1, y1]) = (round(turn, 0.0), round(turn, 1.0));
        let (z, y) = (z0 + part * (z1 - z0), y0 + part * (y1 - y0));
        [(bore * bore - y * y).sqrt(), z, y]
    };
    let flux = |at: &dyn Fn(f64, f64) -> [f64; 3]| {
        // whole turns by equal steps, the parts by Simpson
        let (turns, parts, h) = (240, 200, 1e-5);
        let mut sum = 0.0;
        for i in 0..turns {
            let turn = f64::from(i) / f64::from(turns) * std::f64::consts::TAU;
            for j in 0..=parts {
                let part = f64::from(j) / f64::from(parts);
                let weight = match j {
                    0 => 1.0,
                    j if j == parts => 1.0,
                    j if j % 2 == 1 => 4.0,
                    _ => 2.0,
                };
                let slope = |[_, z0, y0]: [f64; 3], [_, z1, y1]: [f64; 3]| {
                    [(z1 - z0) / (2.0 * h), (y1 - y0) / (2.0 * h)]
                };
                let [zt, yt] = slope(at(turn - h, part), at(turn + h, part));
                let [zp, yp] = slope(at(turn, part - h), at(turn, part + h));
                sum += weight * at(turn, part)[0] * (zp * yt - yp * zt);
            }
        }
        sum * std::f64::consts::TAU / f64::from(turns) / (3.0 * f64::from(parts))
    };
    flux(&round) - flux(&strip)
}

/// A hole that opens into a crossing bore, its mouth rounded so far that the round's rail on the
/// bore passes the bore's seam, which the mouth itself does not reach (solidcraft#40888: 3 on a
/// hole r 6 in a bore r 8 was refused as not a closed solid, 2.95 built). The rail reaches
/// asin((`hole` + size) / (8 + size)) either side of the hole's axis, 54.9 degrees at 3; the seam
/// of SolidCraft's cylinders is 35.128 degrees from +Y, 54.872 from it. The pass with the seam
/// turned away built, and the seam was put back on a face reversed since. The volume is
/// [`off_crossed_mouth`]'s, and the bore's seam is back on its ruling.
#[test]
fn a_mouth_in_a_bore_rounded_past_the_bore_s_seam_builds() {
    all_fixes();
    let mut failed = Vec::new();
    for (hole, size, seam) in [
        (6.0, 2.95, 35.128),
        (6.0, 3.0, 35.128),
        (6.0, 3.0, 38.0),
        (6.0, 5.0, 35.128),
        (6.5, 3.0, 35.128),
    ] {
        let b = crossed_bore(hole, seam);
        let before = volume(&b);
        let at = [30.0, hole, (64.0 - hole * hole).sqrt()];
        let want = off_crossed_mouth(8.0, hole, size);
        match blended(&b, Blend::Round, size, at) {
            Ok((after, _)) if (before - after - want).abs() > 1e-5 => failed.push(format!(
                "hole {hole}, round {size}, seam {seam}: {} off for {want}",
                before - after
            )),
            Ok(_) => {
                let back = bore_seams(&b);
                if back.is_empty() || back.iter().any(|a| (a - seam).abs() > 1e-6) {
                    failed.push(format!("hole {hole}, round {size}: seam at {back:?}"));
                }
            }
            Err(e) => failed.push(format!("hole {hole}, round {size}, seam {seam}: {e}")),
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The chamfer past that seam ([`a_mouth_in_a_bore_rounded_past_the_bore_s_seam_builds`]) is the
/// one the same part gives with the seam on the bore's far side.
#[test]
fn a_mouth_in_a_bore_chamfered_past_the_bore_s_seam_equals_its_twin() {
    all_fixes();
    let at = [30.0, 6.0, 28.0_f64.sqrt()];
    let off = |seam: f64| {
        let b = crossed_bore(6.0, seam);
        let before = volume(&b);
        blended(&b, Blend::Chamfer, 2.0, at).map(|(after, _)| before - after)
    };
    let twin = off(-90.0).unwrap_or_else(|e| panic!("the twin (seam at -90) builds: {e}"));
    let got = off(35.128).unwrap_or_else(|e| panic!("seam at 35.128: {e}"));
    assert!((got - twin).abs() < 1e-5, "{got} against the twin's {twin}");
}

/// Part A of solidcraft#41231: a floor 60 x 40 x 20 and a wall 60 x 10 x 50 at its back edge, with
/// a bore r 10 through both, its centre `off` in front of the wall and its seam at `seam` degrees
/// from +X. The bore cuts the inside corner in two halves.
fn bore_beside_a_wall(off: f64, seam: f64) -> Body {
    let floor = make_box([-30.0, -30.0, 0.0], [60.0, 40.0, 20.0]).unwrap();
    let wall = make_box([-30.0, 10.0, 0.0], [60.0, 10.0, 50.0]).unwrap();
    let b = boolean(floor, wall, BooleanOp::Union).unwrap().unwrap();
    let bore = seam_at(make_cylinder([0.0; 3], 10.0, 60.0).unwrap(), seam);
    bore.transform(&translation([0.0, 10.0 - off, -5.0]).unwrap())
        .unwrap();
    boolean(b, bore, BooleanOp::Subtract).unwrap().unwrap()
}

/// The volume of [`bore_beside_a_wall`] with the halves of its inside corner rounded at `radii`,
/// from its cross-sections: the bore takes its circle's part in front of the wall 20 high and the
/// part under it 50 high, and a round of radius r fills r (1 - cos t) over the floor at
/// r sin t past the line its ball's centre runs on, from the bore's wall to the end 30 out.
fn bore_beside_a_wall_volume(off: f64, radii: &[f64]) -> f64 {
    let half = (100.0 - off * off).sqrt();
    let under = 100.0 * (off / 10.0).acos() - off * half;
    let bore = (100.0 * std::f64::consts::PI - under) * 20.0 + under * 50.0;
    let round = |r: f64| {
        let n = 400;
        let step = std::f64::consts::FRAC_PI_2 / f64::from(n);
        let at = |i: i32| {
            let (s, c) = (f64::from(i) * step).sin_cos();
            // the distance from the bore's axis, along Y
            let y = off - r + r * s;
            r * (1.0 - c) * (30.0 - (100.0 - y * y).sqrt()) * r * c
        };
        // Simpson's rule: the integrand is smooth
        let inner: f64 = (1..n)
            .map(|i| at(i) * if i % 2 == 1 { 4.0 } else { 2.0 })
            .sum();
        (at(0) + inner + at(n)) * step / 3.0
    };
    78_000.0 - bore + radii.iter().map(|&r| round(r)).sum::<f64>()
}

/// solidcraft#41231, part A: rounds of the inside corner on one side of the bore, and on both, are
/// the size the part's cross-sections give wherever the bore's seam is. The ball's contact on the
/// floor ends on the bore's rim up to 34 degrees before the corner; with the seam in that
/// stretch the rim is in two pieces there, and the round was refused as too large.
#[test]
fn a_round_that_ends_on_a_bore_has_one_size_wherever_the_bores_seam_is() {
    all_fixes();
    let right = [20.0, 10.0, 20.0];
    let left = [-20.0, 10.0, 20.0];
    for (off, seam, sizes) in [
        (9.0, 35.128, &[3.3][..]),
        (9.0, 35.128, &[4.0]),
        (9.0, 55.0, &[4.0]),
        (9.0, 35.128, &[4.5, 4.5]),
        (9.0, 140.0, &[4.0, 4.0]),
        // one size a half
        (9.0, 35.128, &[4.0, 2.5]),
        (9.5, 35.128, &[6.0]),
        (8.5, 35.128, &[2.8]),
        // clear of the seam: built before too
        (9.0, 35.128, &[3.2]),
        (9.0, 270.0, &[4.0, 4.0]),
    ] {
        let name = format!("bore {off} off, seam at {seam}, sizes {sizes:?}");
        let b = bore_beside_a_wall(off, seam);
        let edges: Vec<usize> = [right, left]
            .iter()
            .take(sizes.len())
            .map(|&p| edge_near(&b, p))
            .collect();
        let made = blend(&b, Blend::Round, &edges, sizes, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(made.dropped.iter().all(|gone| !gone), "{name}");
        assert_eq!(made.dropped.len(), sizes.len(), "{name}");
        // the part's 10 faces and one for each round
        assert_eq!(b.counts().unwrap()[0], 10 + sizes.len(), "{name}: faces");
        b.check_solid().unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{name}");
        let (got, want) = (volume(&b), bore_beside_a_wall_volume(off, sizes));
        assert!(rel(got, want) < 1e-8, "{name}: volume {got}, not {want}");
    }
}

/// The same rounds on the part a thousand times and a hundredth of its size, and turned and moved
/// 800 out.
#[test]
fn a_round_that_ends_on_a_bore_builds_huge_tiny_and_far_out() {
    all_fixes();
    let turned = then(
        &rotation([0.0; 3], [0.6, 0.48, 0.64], 0.7).unwrap(),
        &translation([800.0, -560.0, 320.0]).unwrap(),
    )
    .unwrap();
    let scaled = |by: f64| scaling([0.0; 3], by).unwrap();
    for (name, map, by) in [
        ("huge", scaled(1000.0), 1000.0),
        ("tiny", scaled(0.01), 0.01),
        ("far", turned, 1.0),
    ] {
        let b = bore_beside_a_wall(9.0, 35.128);
        let e = edge_near(&b, [20.0, 10.0, 20.0]);
        b.transform(&map).unwrap();
        let (got, _) =
            blended_edge(&b, Blend::Round, 4.0 * by, e).unwrap_or_else(|e| panic!("{name}: {e}"));
        let want = bore_beside_a_wall_volume(9.0, &[4.0]);
        let got = got / (by * by * by);
        assert!(rel(got, want) < 1e-7, "{name}: volume {got}, not {want}");
    }
}

/// A round no seam is in the way of is refused as before, and the part is left as it was: one of
/// 45 in the corner under the wall's 30 over the floor.
#[test]
fn a_round_too_large_beside_a_bore_is_refused_and_leaves_the_body() {
    all_fixes();
    let b = bore_beside_a_wall(9.0, 35.128);
    let (before, counts) = (volume(&b), b.counts().unwrap());
    let e = edge_near(&b, [20.0, 10.0, 20.0]);
    let refused = blend(&b, Blend::Round, &[e], &[45.0], &[], Corners::Filled);
    assert!(
        matches!(refused, Err(Error::TooLarge { .. })),
        "{refused:?}"
    );
    assert_eq!(b.counts().unwrap(), counts);
    assert_eq!(volume(&b), before);
}

/// solidcraft#43145: a round that builds only with the bore's seam turned, and that the caller's
/// own check fails, is refused as it was before the seam was turned, and the part is left as it was.
/// Taken, it was refused by that check later, when the caller no longer looked for a smaller radius.
/// Where that check fails the part itself too, the round is kept, for the caller to judge.
#[test]
fn a_round_past_a_turned_seam_the_caller_would_not_keep_is_refused() {
    use solidcore_ops::body::FinishJudge;
    // the part has 10 faces, and one more with the round
    #[allow(clippy::needless_pass_by_value, clippy::unnecessary_wraps)]
    fn fails_the_round(b: Body) -> Option<bool> {
        Some(b.counts().ok()?[0] == 10)
    }
    #[allow(clippy::needless_pass_by_value, clippy::unnecessary_wraps)]
    fn fails_both(_: Body) -> Option<bool> {
        Some(false)
    }
    all_fixes();
    let round = |seam: f64, judge: Option<FinishJudge>| {
        let b = bore_beside_a_wall(9.0, seam);
        let e = edge_near(&b, [20.0, 10.0, 20.0]);
        let options = BlendOptions {
            judge,
            ..BlendOptions::default()
        };
        let made = blend_with(
            &b,
            Blend::Round,
            &[e],
            &[4.0],
            &[],
            Corners::Filled,
            options,
        );
        (made.map(|_| ()), volume(&b), b.counts().unwrap()[0])
    };
    let plain = volume(&bore_beside_a_wall(9.0, 35.128));
    let want = bore_beside_a_wall_volume(9.0, &[4.0]);

    let (made, v, faces) = round(35.128, Some(FinishJudge(fails_the_round)));
    assert!(matches!(made, Err(Error::TooLarge { .. })), "{made:?}");
    assert_eq!((v, faces), (plain, 10));

    for judge in [None, Some(FinishJudge(fails_both))] {
        let (made, v, faces) = round(35.128, judge);
        assert!(made.is_ok(), "{judge:?}: {made:?}");
        assert_eq!(faces, 11, "{judge:?}");
        assert!(rel(v, want) < 1e-8, "{judge:?}: volume {v}, not {want}");
    }

    // with the seam out of the way the first try builds, and its result is taken as before
    let (made, v, _) = round(270.0, Some(FinishJudge(fails_the_round)));
    assert!(made.is_ok(), "{made:?}");
    assert!(rel(v, want) < 1e-8, "volume {v}, not {want}");
}

/// Part B of solidcraft#41231: a ball r 30 with a pipe r 18 along +X, 70 long, and one r 15, 55
/// long, leaning `lean` degrees from +Z towards it, its seam at `seam` degrees; with the edges of
/// the second pipe's foot on the ball.
fn leaning_pipe(lean: f64, seam: f64) -> (Body, Vec<usize>) {
    let quarter = std::f64::consts::FRAC_PI_2;
    let pipe = make_cylinder([0.0; 3], 18.0, 70.0).unwrap();
    pipe.transform(&rotation([0.0; 3], [0.0, 1.0, 0.0], quarter).unwrap())
        .unwrap();
    let ball = make_sphere([0.0; 3], 30.0).unwrap();
    let b = boolean(ball, pipe, BooleanOp::Union).unwrap().unwrap();
    let tilt = lean.to_radians();
    let second = seam_at(make_cylinder([0.0; 3], 15.0, 55.0).unwrap(), seam);
    second
        .transform(&rotation([0.0; 3], [0.0, 1.0, 0.0], tilt).unwrap())
        .unwrap();
    let b = boolean(b, second, BooleanOp::Union).unwrap().unwrap();
    let (s, c) = tilt.sin_cos();
    let up = 675.0_f64.sqrt();
    let mut edges = Vec::new();
    for i in 0..72 {
        let (v, u) = (f64::from(i) * 5.0 + 1.0).to_radians().sin_cos();
        let p = [up * s + 15.0 * u * c, 15.0 * v, up * c - 15.0 * u * s];
        // the foot's part on the ball, clear of the first pipe
        if p[0] > 0.0 && p[1].hypot(p[2]) < 18.1 {
            continue;
        }
        let e = edge_within(&b, p, 1e-5);
        if !edges.contains(&e) {
            edges.push(e);
        }
    }
    (b, edges)
}

/// solidcraft#41231, part B: the round of the leaning pipe's foot is one solid wherever the pipe's
/// seam is. At 25 degrees the first pipe cuts the foot off, and a seam near an end of what is left
/// gave a loop turned over, or a refusal as too large; at 22 degrees the foot closes just clear of
/// the first pipe, and a seam on that side was in the way of the round's passing over it.
#[test]
fn a_round_of_a_pipes_foot_beside_another_equals_its_twin() {
    all_fixes();
    for (lean, seams) in [(25.0, &[0.0, 10.0, 35.128, 325.0][..]), (22.0, &[0.0])] {
        let (twin, edges) = leaning_pipe(lean, 180.0);
        let (want, _) = blended_counts(&twin, Blend::Round, 4.0, &edges)
            .unwrap_or_else(|e| panic!("lean {lean}: the twin builds: {e}"));
        for &seam in seams {
            let (b, edges) = leaning_pipe(lean, seam);
            let (got, _) = blended_counts(&b, Blend::Round, 4.0, &edges)
                .unwrap_or_else(|e| panic!("lean {lean}, seam at {seam}: {e}"));
            assert!(
                rel(got, want) < 1e-9,
                "lean {lean}, seam at {seam}: volume {got}, not {want}"
            );
        }
    }
}

/// Part C of solidcraft#41231: a 60 x 60 x 30 block with its top edge at x = 30 rounded with 4, and
/// a boss r 10, 45 high, reaching `reach` on to that round, its seam at `seam` degrees; with the
/// edges of the boss's foot.
fn boss_on_a_round(reach: f64, seam: f64) -> (Body, Vec<usize>) {
    let b = make_box([-30.0, -30.0, 0.0], [60.0, 60.0, 30.0]).unwrap();
    let e = edge_near(&b, [30.0, 0.0, 30.0]);
    blend(&b, Blend::Round, &[e], &[4.0], &[], Corners::Filled).unwrap();
    let boss = seam_at(make_cylinder([0.0; 3], 10.0, 45.0).unwrap(), seam);
    boss.transform(&translation([16.0 + reach, 0.0, 0.0]).unwrap())
        .unwrap();
    let b = boolean(b, boss, BooleanOp::Union).unwrap().unwrap();
    let mut edges = Vec::new();
    for i in 0..120 {
        let (v, u) = (f64::from(i) * 3.0 + 1.0).to_radians().sin_cos();
        let x = 16.0 + reach + 10.0 * u;
        let past = (x - 26.0).max(0.0);
        let p = [x, 10.0 * v, 26.0 + (16.0 - past * past).sqrt()];
        let e = edge_within(&b, p, 1e-5);
        if !edges.contains(&e) {
            edges.push(e);
        }
    }
    (b, edges)
}

/// solidcraft#41231, part C: the round of a boss's foot that runs from a block's top on to its
/// rounded edge is one solid wherever the boss's seam is. With the seam's end on the foot's part on
/// the rounded edge the round's face could not be made.
#[test]
fn a_round_of_a_boss_on_a_rounded_edge_equals_its_twin() {
    all_fixes();
    for (reach, size, seams) in [
        (2.0, 3.0, &[35.128, 55.128][..]),
        (2.0, 5.0, &[35.128]),
        (0.25, 3.0, &[35.128]),
        (1.5, 3.0, &[35.128]),
    ] {
        let (twin, edges) = boss_on_a_round(reach, 180.0);
        let (want, _) = blended_counts(&twin, Blend::Round, size, &edges)
            .unwrap_or_else(|e| panic!("reach {reach}, size {size}: the twin builds: {e}"));
        for &seam in seams {
            let (b, edges) = boss_on_a_round(reach, seam);
            let (got, _) = blended_counts(&b, Blend::Round, size, &edges)
                .unwrap_or_else(|e| panic!("reach {reach}, size {size}, seam at {seam}: {e}"));
            assert!(
                rel(got, want) < 1e-9,
                "reach {reach}, size {size}, seam at {seam}: volume {got}, not {want}"
            );
        }
    }
}

/// A 60 x 40 x 20 floor with a block 30 deep and 10 higher at its back edge, and a boss r 10, 10
/// higher still, whose axis is 2 behind the block's face, its seam at `seam` degrees: less than
/// half of its foot is free. With the edges of that arc, from its left end to its right.
fn boss_in_a_wall(seam: f64) -> (Body, Vec<usize>) {
    let floor = make_box([-30.0, -30.0, 0.0], [60.0, 40.0, 20.0]).unwrap();
    let wall = make_box([-30.0, 10.0, 0.0], [60.0, 30.0, 30.0]).unwrap();
    let b = boolean(floor, wall, BooleanOp::Union).unwrap().unwrap();
    let boss = seam_at(make_cylinder([0.0; 3], 10.0, 40.0).unwrap(), seam);
    boss.transform(&translation([0.0, 12.0, 0.0]).unwrap())
        .unwrap();
    let b = boolean(b, boss, BooleanOp::Union).unwrap().unwrap();
    let mut edges = Vec::new();
    for i in 0..30 {
        let (s, c) = (195.0 + f64::from(i) * 5.0 + 1.0).to_radians().sin_cos();
        let e = edge_within(&b, [10.0 * c, 12.0 + 10.0 * s, 20.0], 1e-5);
        if !edges.contains(&e) {
            edges.push(e);
        }
    }
    (b, edges)
}

/// The seam splits that arc, and is in the way of the round's end. Turned into the block, it
/// leaves the arc in one piece: a round asked with one size for both pieces is the round of the
/// whole, and one asked with two is refused, whichever of the two pieces' edges is kept for it.
#[test]
fn two_sizes_on_the_pieces_of_an_arc_a_seam_splits_are_not_made_one() {
    all_fixes();
    let (whole, edge) = boss_in_a_wall(90.0);
    assert_eq!(edge.len(), 1);
    let (want, _) = blended_counts(&whole, Blend::Round, 4.0, &edge).unwrap();
    for seam in [200.0, 230.0, 340.0] {
        let (b, edges) = boss_in_a_wall(seam);
        assert_eq!(edges.len(), 2, "seam at {seam}");
        for sizes in [[4.0, 4.5], [4.5, 4.0], [2.0, 9.0]] {
            for turned in [false, true] {
                let mut edges = edges.clone();
                if turned {
                    edges.reverse();
                }
                let (before, counts) = (volume(&b), b.counts().unwrap());
                let refused = blend(&b, Blend::Round, &edges, &sizes, &[], Corners::Filled);
                assert!(
                    matches!(refused, Err(Error::TooLarge { .. })),
                    "seam at {seam}, sizes {sizes:?}: {refused:?}"
                );
                assert_eq!((volume(&b), b.counts().unwrap()), (before, counts));
            }
        }
        let made = blend(&b, Blend::Round, &edges, &[4.0; 2], &[], Corners::Filled).unwrap();
        assert_eq!(made.dropped, [false; 2]);
        assert!(rel(volume(&b), want) < 1e-9, "seam at {seam}");
    }
}
