//! Pairs of involute parts, checked by placing them and measuring the gap: a splined shaft in its
//! hub.
use cad_geom::det::DetMath;
use std::f64::consts::TAU;

use crate::involute::{External, Fit, hub_for};
use crate::mesh::{Body, Gap, Material, gap};

/// How far the chords of the outlines may be from the curves: the gaps below are good to a few
/// times this.
const TOLERANCE: f64 = 1e-7;

fn body(e: &External) -> crate::Result<Body> {
    Body::new(e.outline(TOLERANCE)?.points(), Material::Inside)
}

// -------------------------------------------------------------------------------------------------
// A splined shaft in its hub
// -------------------------------------------------------------------------------------------------

fn shaft() -> External {
    External { module: 1.5, teeth: 20, pressure_angle: 30.0, addendum: 0.5, dedendum: 0.85, shift: 0.0, tool_tip_radius: 0.4, thinning: 0.0 }
}

fn fit(side_clearance: f64) -> Fit {
    Fit { side_clearance, hub_addendum: 0.5, tip_clearance: 0.2, hub_fillet_radius: 0.3, form_clearance: 0.05 }
}

#[test]
fn a_shaft_sits_in_its_hub_with_the_clearance_asked_for() -> crate::Result<()> {
    // Between flanks the play asked for on the pitch circle appears turned by the pressure angle,
    // half on each side.
    let s = shaft();
    let (shaft_body, hubs) = std::thread::scope(|sc| {
        let h_shaft = sc.spawn(|| body(&s));
        let h_hubs: Vec<_> = [0.06, 0.02, 0.2, 0.0]
            .into_iter()
            .map(|side| {
                sc.spawn(move || -> crate::Result<(f64, Body)> {
                    let hub = hub_for(&s, &fit(side))?;
                    let hub_body = Body::new(hub.outline(TOLERANCE)?.points(), Material::Outside)?;
                    Ok((side, hub_body))
                })
            })
            .collect();
        let shaft_body = h_shaft.join().unwrap();
        let hubs: crate::Result<Vec<_>> = h_hubs.into_iter().map(|h| h.join().unwrap()).collect();
        (shaft_body, hubs)
    });
    let shaft_body = shaft_body?;
    let hubs = hubs?;
    let results: crate::Result<Vec<_>> = std::thread::scope(|sc| {
        let handles: Vec<_> = hubs
            .iter()
            .map(|(side, hub_body)| {
                let shaft_body = &shaft_body;
                sc.spawn(move || -> crate::Result<(f64, Option<Gap>)> { Ok((*side, gap(&shaft_body.placed(0.0, [0.0, 0.0]), hub_body, 0.5)?)) })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (side, found) in results? {
        if side == 0.0 {
            // No clearance: the flanks touch on both sides and nothing overlaps.
            let tight = found.expect("touching");
            assert!(tight.distance.abs() < 2e-6, "{}", tight.distance);
        } else {
            let each_side = side * (30f64.to_radians()).det_cos() / 2.0;
            let found = found.expect("within reach");
            assert!((found.distance - each_side).abs() < 2e-6, "gap {} for {each_side}", found.distance);
        }
    }
    Ok(())
}

#[test]
fn a_shaft_turns_in_its_hub_by_half_the_play_and_no_further() -> crate::Result<()> {
    let s = shaft();
    let (side, pitch_radius) = (0.06, s.pitch_radius()?);
    let half_play = side / 2.0 / pitch_radius; // the angle
    let (shaft_body, hub_body) = std::thread::scope(|sc| {
        let h_hub = sc.spawn(|| -> crate::Result<Body> {
            let hub = hub_for(&s, &fit(side))?;
            Body::new(hub.outline(TOLERANCE)?.points(), Material::Outside)
        });
        let shaft_body = body(&s);
        (shaft_body, h_hub.join().unwrap())
    });
    let (shaft_body, hub_body) = (shaft_body?, hub_body?);
    let angles = [half_play, 0.5 * half_play, 1.5 * half_play, TAU / 20.0];
    let gaps: crate::Result<Vec<Option<Gap>>> = std::thread::scope(|sc| {
        let handles: Vec<_> = angles
            .into_iter()
            .map(|turned| {
                let shaft_body = &shaft_body;
                let hub_body = &hub_body;
                sc.spawn(move || gap(&shaft_body.placed(turned, [0.0, 0.0]), hub_body, 0.5))
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let [touching, free, jammed, next] = gaps?.try_into().unwrap();
    let touching = touching.expect("touching");
    assert!(touching.distance.abs() < 2e-6, "{}", touching.distance);
    let free = free.expect("within reach");
    assert!(free.distance > 0.005);
    let jammed = jammed.expect("overlapping");
    assert!(jammed.distance < -0.005, "{}", jammed.distance);
    // Turned by a whole pitch it is the same fit again.
    let next = next.expect("within reach");
    assert!((next.distance - side * (30f64.to_radians()).det_cos() / 2.0).abs() < 2e-6);
    Ok(())
}

#[test]
fn bodies_and_reach_are_checked() -> crate::Result<()> {
    let square = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let clockwise: Vec<[f64; 2]> = square.iter().rev().copied().collect();
    assert!(Body::new(clockwise, Material::Inside).is_err());
    assert!(Body::new(vec![[0.0, 0.0], [1.0, 0.0]], Material::Inside).is_err());
    assert!(Body::new(vec![[0.0, 0.0], [1.0, f64::NAN], [0.0, 1.0]], Material::Inside).is_err());
    let a = Body::new(square.clone(), Material::Inside)?;
    assert!(gap(&a, &a, 0.0).is_err() && gap(&a, &a, f64::NAN).is_err());
    // Two squares a quarter apart, corner regions included; then overlapping; then out of reach.
    let apart = gap(&a, &a.placed(0.0, [1.25, 0.0]), 0.5)?.expect("within reach");
    assert!((apart.distance - 0.25).abs() < 1e-12);
    let diagonal = gap(&a, &a.placed(0.0, [1.3, 1.4]), 1.0)?.expect("within reach");
    assert!((diagonal.distance - 0.5).abs() < 1e-12);
    let overlapping = gap(&a, &a.placed(0.0, [0.9, 0.2]), 0.5)?.expect("overlapping");
    assert!((overlapping.distance + 0.1).abs() < 1e-12, "{}", overlapping.distance);
    assert_eq!(gap(&a, &a.placed(0.0, [3.0, 0.0]), 0.5)?, None);
    // A square in a square hole, 0.1 clear all round.
    let hole = Body::new(vec![[-0.1, -0.1], [1.1, -0.1], [1.1, 1.1], [-0.1, 1.1]], Material::Outside)?;
    assert!((gap(&a, &hole, 0.5)?.expect("within reach").distance - 0.1).abs() < 1e-12);
    assert!((gap(&a.placed(0.0, [0.15, 0.0]), &hole, 0.5)?.expect("overlapping").distance + 0.05).abs() < 1e-12);
    Ok(())
}
