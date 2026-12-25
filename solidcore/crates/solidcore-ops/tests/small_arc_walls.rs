//! Walls over arcs of a fraction of a degree, as a toothed wheel's root arcs are. The spline of
//! such an arc had its middle control point where the end tangents meet, which their rounding over
//! the sweep slides along the arc: the wall no longer evaluated as its cylinder, so the record held
//! a bare `RationalSpline` that `analytic_label` did not prove.
#![allow(clippy::unwrap_used, clippy::panic)] // test

#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

use std::f64::consts::PI;

use solidcore::kernel::Kernel;
use solidcore::math::det;
use solidcore::surface::face_surface::analytic_label;
use solidcore_ops::{prism::extrude_planar_regions, session, Body, CheckLevel};
use solidcore_record::brep::Surface;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

const ROOT: f64 = 58.3;
const TIP: f64 = 64.9;

fn radians(degrees: f64) -> f64 {
    degrees * PI / 180.0
}

#[allow(clippy::disallowed_methods)] // the test's own construction
fn at(r: f64, a: f64) -> Vec2 {
    Vec2::new(r * det::cos(a), r * det::sin(a))
}

fn arc(radius: f64, start: f64, sweep: f64) -> Seg2 {
    Seg2::Arc {
        center: Vec2::new(0.0, 0.0),
        radius,
        start,
        sweep,
    }
}

/// `teeth` teeth: a tip arc over 0.31 of the pitch, a root arc of `root_deg` degrees midway
/// between two tips, and the straight flanks that join them.
fn wheel(teeth: u32, root_deg: f64) -> Region2 {
    let (pitch, root) = (2.0 * PI / f64::from(teeth), radians(root_deg));
    let tip = pitch * 0.31;
    let mut segs = Vec::new();
    for k in 0..teeth {
        let a = pitch * f64::from(k);
        let low = a + (tip + pitch - root) / 2.0;
        let next = pitch * f64::from((k + 1) % teeth);
        segs.push(arc(TIP, a, tip));
        segs.push(Seg2::Line {
            a: at(TIP, a + tip),
            b: at(ROOT, low),
        });
        segs.push(arc(ROOT, low, root));
        segs.push(Seg2::Line {
            a: at(ROOT, low + root),
            b: at(TIP, next),
        });
    }
    Region2 {
        outer: Loop2 { segs },
        holes: vec![],
    }
}

/// The section by its corners' polygon and the segment each arc adds.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn wheel_area(teeth: u32, root_deg: f64) -> f64 {
    let (pitch, root) = (2.0 * PI / f64::from(teeth), radians(root_deg));
    let tip = pitch * 0.31;
    let flank = (pitch - tip - root) / 2.0;
    f64::from(teeth) * (TIP * TIP * tip + ROOT * ROOT * root + 2.0 * TIP * ROOT * det::sin(flank))
        / 2.0
}

/// One arc of `sweep_deg` degrees from `start_deg` and three lines behind it.
fn pad(r: f64, start_deg: f64, sweep_deg: f64) -> Region2 {
    let (a, w) = (radians(start_deg), radians(sweep_deg));
    let inner = 0.93 * r;
    let line = |a, b| Seg2::Line { a, b };
    Region2 {
        outer: Loop2 {
            segs: vec![
                arc(r, a, w),
                line(at(r, a + w), at(inner, a + w)),
                line(at(inner, a + w), at(inner, a)),
                line(at(inner, a), at(r, a)),
            ],
        },
        holes: vec![],
    }
}

fn extruded(region: Region2) -> Body {
    let plane = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 1.0, 0.0),
    };
    let body = extrude_planar_regions(&plane, &[region], 0.0, 11.7).unwrap();
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    body
}

/// The radii of the body's curved walls, each a cylinder of the record or proved one.
fn cylinders(body: &Body, what: &str) -> Vec<f64> {
    let k = Kernel {
        fixes: solidcraft_fixes::solidcraft_fixes(),
        ..Kernel::default()
    };
    let (record, _) = body.to_record().unwrap();
    let mut radii = Vec::new();
    for face in &record.faces {
        match &face.surface {
            Surface::Plane { .. } => {}
            Surface::Cylinder { radius, .. } => radii.push(*radius),
            spline => {
                let form = solidcore_convert::surface(spline).unwrap();
                let label = analytic_label(&k, &form, face.domain).unwrap();
                let Some(solidcore::eval::Surface::Cylinder { radius, .. }) = label else {
                    panic!("{what}: a wall over an arc is no cylinder");
                };
                radii.push(radius);
            }
        }
    }
    radii
}

/// The centre of a short arc is only as good as its chord's rounding over the sweep squared: 1e-7
/// at the 0.19 degrees and 212 mm here.
fn assert_radius(radii: &[f64], r: f64, n: usize, what: &str) {
    let near = radii.iter().filter(|x| (*x - r).abs() < 1e-6).count();
    assert_eq!(near, n, "{what}: walls of radius {r}");
}

#[test]
fn a_wheel_with_short_root_arcs_extrudes_with_cylinders_for_its_arcs() {
    for all_on in [true, false] {
        if all_on {
            session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
        } else {
            session::set_thread_fixes([]).unwrap();
        }
        for (teeth, root_deg) in [(23, 0.19), (47, 0.19), (91, 0.31)] {
            let what = format!("{teeth} teeth, fixes {all_on}");
            let body = extruded(wheel(teeth, root_deg));
            let (volume, exact) = (
                body.volume(1e-10).unwrap(),
                wheel_area(teeth, root_deg) * 11.7,
            );
            assert!(
                (volume - exact).abs() < 1e-8 * exact,
                "{what}: {volume}, exactly {exact}"
            );
            // without the fixes only the check is held: a few walls still prove no cylinder there
            if all_on {
                let radii = cylinders(&body, &what);
                assert_eq!(radii.len(), 2 * teeth as usize, "{what}");
                assert_radius(&radii, ROOT, teeth as usize, &what);
                assert_radius(&radii, TIP, teeth as usize, &what);
            }
        }
    }
}

#[test]
fn a_pad_with_one_short_arc_has_a_cylinder_for_it() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    for r in [ROOT, 211.7] {
        for sweep_deg in [0.19, 0.43, 0.87, 2.9, 13.0] {
            for k in 0..12 {
                let start_deg = 3.7 + 30.0 * f64::from(k);
                let what = format!("r {r}, {sweep_deg} degrees from {start_deg}");
                let radii = cylinders(&extruded(pad(r, start_deg, sweep_deg)), &what);
                assert_radius(&radii, r, 1, &what);
            }
        }
    }
}
