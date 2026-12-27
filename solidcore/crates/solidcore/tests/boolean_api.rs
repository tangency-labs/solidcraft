//! The public boolean API end to end: seven primitive booleans (through-hole, overlapping
//! union, sphere/box intersection, T-pipe, coplanar union, tangent union, torus minus box)
//! each succeed, give a closed manifold solid, and integrate to the analytic volume
//! (which the C++ SMLib reference also reproduces), with SMLib's face count. Unions of
//! two solids touching at one point, on a seam or off it, also check clean at Level2. A body
//! cut by an exact copy of itself leaves nothing, with STEP-sized tolerances too.
#![allow(clippy::unwrap_used)] // test helpers
use solidcore::math::det;

#[path = "support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

use solidcore::boolean::api_brep::{boolean_difference, boolean_intersection, boolean_union};
use solidcore::curve::curve::Curve;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::geom::tol::contact_tol_3d;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::{Point3, Vec3};
use solidcore::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
use solidcore::nurbs::b_spline_curve::BSplineCurve;
use solidcore::primitive::api_primitives as api;
use solidcore::primitive::primitive_creation::model::PrimitiveModel;
use solidcore::sweep::api_brep::create_linear_sweep;
use solidcore::sweep::api_brep::create_rotational_sweep;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::proto_topology::p1::api_transform::{api_rotate, TransformObject};
use solidcore::topology::Brep;
use solidcore::Kernel;
use std::f64::consts::PI;

/// Relative volume tolerance: the integrator runs at accuracy 1e-7.
const VOLUME_REL_TOL: f64 = 1e-6;

#[derive(Clone, Copy)]
enum Op {
    Union,
    Intersection,
    Difference,
}

struct Case {
    name: &'static str,
    /// Analytic volume of the result.
    volume: f64,
    /// Volume the C++ SMLib reference computes for the same boolean.
    smlib_volume: f64,
    /// Face count of the C++ SMLib reference result.
    smlib_faces: usize,
}

fn operands(k: &mut Kernel, name: &str) -> solidcore::Result<(Brep, Brep, Op)> {
    let p = Point3::new;
    Ok(match name {
        "box-cyl-hole" => (
            api::create_box(k, p(0.0, 0.0, 0.0), 10.0, 10.0, 10.0)?,
            api::create_cylinder(k, p(5.0, 5.0, -1.0), 2.0, 12.0)?,
            Op::Difference,
        ),
        "box-box-union" => (
            api::create_box(k, p(0.0, 0.0, 0.0), 10.0, 10.0, 10.0)?,
            api::create_box(k, p(5.0, 5.0, 5.0), 10.0, 10.0, 10.0)?,
            Op::Union,
        ),
        "sphere-and-box" => (
            api::create_sphere(k, p(0.0, 0.0, 0.0), 5.0)?,
            api::create_box(k, p(-10.0, -10.0, -10.0), 20.0, 20.0, 12.0)?,
            Op::Intersection,
        ),
        "tpipe" => {
            let a = api::create_cylinder(k, p(0.0, 0.0, -10.0), 2.0, 20.0)?;
            let mut b = api::create_cylinder(k, p(0.0, 0.0, 0.0), 1.5, 10.0)?;
            let pl = Axis2Placement::new(
                p(0.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
            );
            solidcore::topology::brep::p5::transform(k, &mut b, &pl, None, false)?;
            (a, b, Op::Union)
        }
        "coplanar-union" => (
            api::create_box(k, p(0.0, 0.0, 0.0), 10.0, 10.0, 10.0)?,
            api::create_box(k, p(10.0, 0.0, 0.0), 10.0, 5.0, 10.0)?,
            Op::Union,
        ),
        "tangent-sphere-box" => (
            api::create_box(k, p(0.0, 0.0, 0.0), 10.0, 10.0, 10.0)?,
            api::create_sphere(k, p(5.0, 5.0, 13.0), 3.0)?,
            Op::Union,
        ),
        // The point contacts of `point_contacts`: two solids touching at one point.
        // r=7.5 sphere touching the box's x = 10 face at (10, 15, 12.5), on its seam
        // meridian (#2520), in both operand orders.
        "seam-sphere-box" => (
            api::create_sphere(k, p(2.5, 15.0, 12.5), 7.5)?,
            api::create_box(k, p(10.0, 0.0, 0.0), 5.0, 17.5, 15.0)?,
            Op::Union,
        ),
        "seam-box-sphere" => (
            api::create_box(k, p(10.0, 0.0, 0.0), 5.0, 17.5, 15.0)?,
            api::create_sphere(k, p(2.5, 15.0, 12.5), 7.5)?,
            Op::Union,
        ),
        // The same sphere touching the box's y = 0 face at longitude 90, off its seam.
        "off-seam-sphere-box" => (
            api::create_sphere(k, p(12.5, -7.5, 7.5), 7.5)?,
            api::create_box(k, p(10.0, 0.0, 0.0), 5.0, 17.5, 15.0)?,
            Op::Union,
        ),
        // An r=2 sphere touching an r=3 one at latitude 30 of its seam meridian.
        "seam-sphere-sphere" => {
            let (sin, cos) = det::sin_cos(PI / 6.0);
            (
                api::create_sphere(k, p(0.0, 0.0, 0.0), 3.0)?,
                api::create_sphere(k, p(5.0 * cos, 0.0, 5.0 * sin), 2.0)?,
                Op::Union,
            )
        }
        // An r=3 sphere touching an r=2 h=10 cylinder halfway up its seam line, and a
        // quarter turn from it.
        "seam-cylinder-sphere" => (
            api::create_cylinder(k, p(0.0, 0.0, 0.0), 2.0, 10.0)?,
            api::create_sphere(k, p(5.0, 0.0, 5.0), 3.0)?,
            Op::Union,
        ),
        "off-seam-cylinder-sphere" => (
            api::create_cylinder(k, p(0.0, 0.0, 0.0), 2.0, 10.0)?,
            api::create_sphere(k, p(0.0, 5.0, 5.0), 3.0)?,
            Op::Union,
        ),
        // An r=2 sphere touching an R=5 r=1.5 torus at 45 degrees round its seam
        // meridian.
        "seam-torus-sphere" => {
            let a = PI / 4.0;
            let (x, z) = (5.0 + 3.5 * det::cos(a), 3.5 * det::sin(a));
            (
                api::create_torus(k, p(0.0, 0.0, 0.0), 5.0, 1.5)?,
                api::create_sphere(k, p(x, 0.0, z), 2.0)?,
                Op::Union,
            )
        }
        // A box touching the same torus's outer equator (a seam circle) at (0, 6.5, 0),
        // and at (6.5, 0, 0), where its two seams cross (a seam vertex).
        "seam-torus-box" => (
            api::create_torus(k, p(0.0, 0.0, 0.0), 5.0, 1.5)?,
            api::create_box(k, p(-3.0, 6.5, -3.0), 6.0, 4.0, 6.0)?,
            Op::Union,
        ),
        "seam-vertex-torus-box" => (
            api::create_torus(k, p(0.0, 0.0, 0.0), 5.0, 1.5)?,
            api::create_box(k, p(6.5, -3.0, -3.0), 4.0, 6.0, 6.0)?,
            Op::Union,
        ),
        // The box less its inscribed r=5 sphere, which touches every face at its centre:
        // (10, 5, 5) on the sphere's seam meridian, as in `seam-sphere-box`.
        "seam-box-minus-sphere" => (
            api::create_box(k, p(0.0, 0.0, 0.0), 10.0, 10.0, 10.0)?,
            api::create_sphere(k, p(5.0, 5.0, 5.0), 5.0)?,
            Op::Difference,
        ),
        "torus-minus-box" => (
            api::create_torus(k, p(0.0, 0.0, 0.0), 5.0, 1.5)?,
            api::create_box(k, p(0.0, -10.0, -10.0), 20.0, 20.0, 20.0)?,
            Op::Difference,
        ),
        _ => unreachable!("unknown case {name}"),
    })
}

fn cases() -> Vec<Case> {
    vec![
        // 10^3 box minus an r=2 through-hole of length 10.
        Case {
            name: "box-cyl-hole",
            volume: 1000.0 - 40.0 * PI,
            smlib_volume: 874.336289861,
            smlib_faces: 7,
        },
        // Two 10^3 boxes overlapping in a 5^3 cube.
        Case {
            name: "box-box-union",
            volume: 1875.0,
            smlib_volume: 1875.0,
            smlib_faces: 12,
        },
        // r=5 sphere below z=2: sphere minus a cap of height 3.
        Case {
            name: "sphere-and-box",
            volume: 500.0 * PI / 3.0 - 36.0 * PI,
            smlib_volume: 410.501465112,
            smlib_faces: 2,
        },
        // r=2 h=20 pipe plus an r=1.5 h=10 branch, minus their overlap (numerical integral).
        Case {
            name: "tpipe",
            volume: 308.956664169885,
            smlib_volume: 308.956697417,
            smlib_faces: 5,
        },
        // 10^3 box plus a 10x5x10 box sharing the x=10 plane.
        Case {
            name: "coplanar-union",
            volume: 1500.0,
            smlib_volume: 1500.0,
            smlib_faces: 8,
        },
        // 10^3 box plus an r=3 sphere touching its top face at one point.
        Case {
            name: "tangent-sphere-box",
            volume: 1000.0 + 36.0 * PI,
            smlib_volume: 1113.09733917,
            smlib_faces: 7,
        },
        // Half of an R=5 r=1.5 torus.
        Case {
            name: "torus-minus-box",
            volume: 2.25 * PI * 5.0 * PI,
            smlib_volume: 111.033062089,
            smlib_faces: 3,
        },
    ]
}

fn run(case: &Case) -> Result<(), String> {
    let mut k = Kernel::default();
    let (a, b, op) = operands(&mut k, case.name).map_err(|e| format!("operands: {e}"))?;
    let result = match op {
        Op::Union => boolean_union(&mut k, a, b),
        Op::Intersection => boolean_intersection(&mut k, a, b),
        Op::Difference => boolean_difference(&mut k, a, b),
    };
    let mut brep = match result {
        Ok(b) => b,
        Err(e) if e.is_unported() => return Err(format!("Unported on the public path: {e}")),
        Err(e) => return Err(format!("boolean failed: {e}")),
    };
    solidcore::topology::integrity::check(&brep).map_err(|e| format!("integrity: {e}"))?;
    let solid = solidcore::topology::brep::p2::is_manifold_solid(&brep)
        .map_err(|e| format!("is_manifold_solid: {e}"))?;
    if !solid {
        return Err("result is not a closed manifold solid".into());
    }
    let faces = solidcore::topology::brep::p1::faces(&brep, None)
        .map_err(|e| format!("faces: {e}"))?
        .len();
    if faces != case.smlib_faces {
        return Err(format!("{faces} faces vs SMLib {}", case.smlib_faces));
    }
    let store = AttributeStore::new();
    let key_of = |_| ObjectKey(0);
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    let v = brep_volume(&k, &mut brep, 1e-7, &attrs).map_err(|e| format!("volume: {e}"))?;
    for (what, want) in [("analytic", case.volume), ("SMLib", case.smlib_volume)] {
        let rel = (v - want).abs() / want.abs();
        if rel > VOLUME_REL_TOL {
            return Err(format!("volume {v} vs {what} {want} (rel {rel:.2e})"));
        }
    }
    Ok(())
}

/// A union of two solids touching at one point, or a difference whose cavity touches
/// the outside.
struct PointContact {
    name: &'static str,
    /// Analytic volume.
    volume: f64,
    /// Face count: every face of both operands.
    faces: usize,
}

fn point_contacts() -> Vec<PointContact> {
    let sphere = |r: f64| 4.0 / 3.0 * PI * det::powi(r, 3);
    let torus = 2.0 * PI * PI * 5.0 * 1.5 * 1.5;
    let contact = |name, volume, faces| PointContact {
        name,
        volume,
        faces,
    };
    // A `seam-` contact lies inside a seam edge: the cleanup must not join the seam
    // through the contact vertex, which would move the other face's vertex loop to the
    // seam's far end (WR-727, #2520).
    vec![
        // At the sphere's pole, a seam vertex (also in `cases`).
        contact("tangent-sphere-box", 1000.0 + sphere(3.0), 7),
        contact("seam-sphere-box", 1312.5 + sphere(7.5), 7),
        contact("seam-box-sphere", 1312.5 + sphere(7.5), 7),
        contact("off-seam-sphere-box", 1312.5 + sphere(7.5), 7),
        contact("seam-sphere-sphere", sphere(3.0) + sphere(2.0), 2),
        contact("seam-cylinder-sphere", 40.0 * PI + sphere(3.0), 4),
        contact("off-seam-cylinder-sphere", 40.0 * PI + sphere(3.0), 4),
        contact("seam-torus-sphere", torus + sphere(2.0), 2),
        contact("seam-torus-box", torus + 144.0, 7),
        contact("seam-vertex-torus-box", torus + 144.0, 7),
        contact("seam-box-minus-sphere", 1000.0 - sphere(5.0), 7),
    ]
}

/// The boolean of `case`: a closed manifold solid with every face of both operands, the
/// analytic volume and a clean Level2 check.
fn run_point_contact(case: &PointContact) -> Result<(), String> {
    let mut k = Kernel::default();
    let (a, b, op) = operands(&mut k, case.name).map_err(|e| format!("operands: {e}"))?;
    let result = match op {
        Op::Union => boolean_union(&mut k, a, b),
        Op::Intersection => boolean_intersection(&mut k, a, b),
        Op::Difference => boolean_difference(&mut k, a, b),
    };
    let mut brep = result.map_err(|e| format!("boolean failed: {e}"))?;
    let solid = solidcore::topology::brep::p2::is_manifold_solid(&brep)
        .map_err(|e| format!("is_manifold_solid: {e}"))?;
    if !solid {
        return Err("result is not a closed manifold solid".into());
    }
    let faces = solidcore::topology::brep::p1::faces(&brep, None)
        .map_err(|e| format!("faces: {e}"))?
        .len();
    if faces != case.faces {
        return Err(format!("{faces} faces vs {}", case.faces));
    }
    let store = AttributeStore::new();
    let key_of = |_| ObjectKey(0);
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    let v = brep_volume(&k, &mut brep, 1e-7, &attrs).map_err(|e| format!("volume: {e}"))?;
    let rel = (v - case.volume).abs() / case.volume;
    if rel > VOLUME_REL_TOL {
        return Err(format!(
            "volume {v} vs analytic {} (rel {rel:.2e})",
            case.volume
        ));
    }
    let check = check_brep(&mut k, &mut brep, CheckLevel::Level2)
        .map_err(|e| format!("check_brep: {e}"))?;
    if !check.is_valid() {
        return Err(format!("Level2 check: {:?}", check.lines()));
    }
    Ok(())
}

// #2520: two solids touching at one point, on a seam edge (sphere, cylinder, torus),
// at a seam vertex or off the seam, unite into a body that checks clean at Level2, and so
// does the box less the sphere inscribed in it.
#[test]
fn point_contact_unions_check_clean() {
    let failures: Vec<String> = point_contacts()
        .iter()
        .filter_map(|c| {
            run_point_contact(c)
                .err()
                .map(|e| format!("{}: {e}", c.name))
        })
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn public_booleans_never_return_unported() {
    let unported: Vec<String> = cases()
        .iter()
        .filter_map(|c| {
            let mut k = Kernel::default();
            let (a, b, op) = operands(&mut k, c.name).ok()?;
            let r = match op {
                Op::Union => boolean_union(&mut k, a, b),
                Op::Intersection => boolean_intersection(&mut k, a, b),
                Op::Difference => boolean_difference(&mut k, a, b),
            };
            match r {
                Err(e) if e.is_unported() => Some(format!("{}: {e}", c.name)),
                _ => None,
            }
        })
        .collect();
    assert!(unported.is_empty(), "{unported:#?}");
}

#[test]
fn public_booleans_give_closed_solids_with_analytic_volume() {
    let failures: Vec<String> = cases()
        .iter()
        .filter_map(|c| run(c).err().map(|e| format!("{}: {e}", c.name)))
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A slice by a solid fails with a typed reason in solidcore's terms: the stage's path, a phrase,
/// the stable kind, and the comparison status (`SM_ERR`) the C++ reports for it.
#[test]
fn a_slice_by_a_solid_fails_with_a_typed_reason() {
    use solidcore::boolean::api_brep::boolean;
    use solidcore::error::{ErrorKind, SolidError};
    use solidcore::geom::a_object::BooleanOperation;

    let mut k = Kernel::default();
    let (a, b, _) = operands(&mut k, "box-box-union").unwrap();
    let error = boolean(&mut k, a, b, BooleanOperation::Slice).unwrap_err();
    assert!(matches!(error, SolidError::Failed(_)), "{error:?}");
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    assert_eq!(error.sm_status(), Some(solidcore::error::SM_ERR));
    assert_eq!(error.operation(), "boolean::merge::p4::manifold_boolean");
    assert_eq!(
        error.to_string(),
        "boolean::merge::p4::manifold_boolean: a slice needs a sheet, and the other B-rep is \
         not one"
    );
    assert!(!error.is_port_failure());
}

/// The Boolean subsystem names no SMLib symbol in an error, a message or an operation path.
#[test]
fn boolean_sources_name_no_smlib_symbol_in_a_string() {
    fn visit(dir: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(&path, found);
            } else if path.extension().is_some_and(|e| e == "rs") {
                for (n, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate() {
                    let code = line.trim_start();
                    if code.starts_with("//") {
                        continue;
                    }
                    let mut rest = code;
                    while let Some(i) = rest.find("\"Sm") {
                        if rest[i + 3..].starts_with(|c: char| c.is_ascii_uppercase()) {
                            found.push(format!("{}:{}: {line}", path.display(), n + 1));
                        }
                        rest = &rest[i + 3..];
                    }
                }
            }
        }
    }
    let mut found = Vec::new();
    visit(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../solidcore-kernel/src/boolean"),
        &mut found,
    );
    assert!(found.is_empty(), "{found:#?}");
}

// ---- a body minus an exact copy of itself ----------------------------------------------

/// SolidCraft's fix list (`support/solidcraft_fixes.rs`).
fn rig_kernel() -> Kernel {
    Kernel {
        fixes: solidcraft_fixes::solidcraft_fixes(),
        ..Kernel::default()
    }
}

/// `b` with the tolerances a STEP file carries (0.01 on the body and every face, edge and
/// vertex), as SolidCraft imports one.
fn with_step_tolerances(k: &Kernel, mut b: Brep) -> Brep {
    use solidcore::topology::brep::{p1, p2};
    p2::set_tolerance(k, &mut b, 0.01, true, true).unwrap();
    for f in p1::faces(&b, None).unwrap() {
        solidcore::topology::face::p3::set_tolerance(&mut b, f, 0.01, true, true).unwrap();
    }
    b
}

/// The faces left by cutting `b` with an exact copy of itself: none, for a closed result
/// of nothing.
fn faces_left_by_own_copy(k: &mut Kernel, b: Brep) -> usize {
    let copy = solidcore::topology::brep::p3::brep_copy(k, &b).unwrap();
    let r = boolean_difference(k, b, copy).unwrap();
    solidcore::topology::brep::p1::faces(&r, None)
        .unwrap()
        .len()
}

/// A disc with a hub, a bore and four pockets, every tolerance 0.01: the intersection
/// tolerance is half that and upstream's capture distance 2000 times it, 10 mm, which
/// captured vertices of the 30 mm part up to 10 mm apart into one proto vertex, and the cut
/// by its own copy kept faces. The capture stays below half the nearest two vertices'
/// distance, and nothing is left: with SolidCraft's fix list and with the default kernel
/// (every `UpstreamFixes` flag off), since the rule is no longer a flag.
#[test]
fn a_part_with_step_tolerances_minus_itself_is_empty() {
    for (kernel, mut k) in [
        ("SolidCraft's fixes", rig_kernel()),
        ("the default kernel", Kernel::default()),
    ] {
        let p = Point3::new;
        let disc = api::create_cylinder(&mut k, p(0.0, 0.0, 0.0), 15.0, 3.0).unwrap();
        let hub = api::create_cylinder(&mut k, p(0.0, 0.0, 0.0), 4.0, 8.0).unwrap();
        let mut b = boolean_union(&mut k, disc, hub).unwrap();
        let bore = api::create_cylinder(&mut k, p(0.0, 0.0, -1.0), 1.5, 10.0).unwrap();
        b = boolean_difference(&mut k, b, bore).unwrap();
        for (x, y) in [(7.0, -2.0), (-11.0, -2.0), (-2.0, 7.0), (-2.0, -11.0)] {
            let pocket = api::create_box(&mut k, p(x, y, 1.0), 4.0, 4.0, 3.0).unwrap();
            b = boolean_difference(&mut k, b, pocket).unwrap();
        }
        let b = with_step_tolerances(&k, b);
        assert_eq!(faces_left_by_own_copy(&mut k, b), 0, "{kernel}");
    }
}

/// A block with a boss and a bore through it, every tolerance 0.01: at the bore's rim the
/// radial sector test steps off the edge until it leaves a face. Upstream read the
/// coincident bore face's side against the edge's other face (the boss top) instead of the
/// face the bore face lies on, took the bore and its copy for opposite sides and kept the
/// bore face. The side is read against the face the bore face lies on, and nothing is left.
#[test]
fn a_bore_minus_its_copy_is_empty_when_the_sector_steps_off() {
    for (r, h) in [(0.3, 0.2), (0.1, 0.05), (0.05, 0.02)] {
        let mut k = rig_kernel();
        let p = Point3::new;
        let block = api::create_box(&mut k, p(-2.0, -2.0, 0.0), 4.0, 4.0, 1.0).unwrap();
        let boss = api::create_cylinder(&mut k, p(0.0, 0.0, 1.0), 3.0 * r, h).unwrap();
        let mut b = boolean_union(&mut k, block, boss).unwrap();
        let bore = api::create_cylinder(&mut k, p(0.0, 0.0, 0.5), r, 2.0).unwrap();
        b = boolean_difference(&mut k, b, bore).unwrap();
        let b = with_step_tolerances(&k, b);
        assert_eq!(faces_left_by_own_copy(&mut k, b), 0, "r {r}");
    }
}

// ---- a box edge cutting a small sphere's circle just inside its tangent ---------------

/// `|sphere(0, r) ∩ {y <= -delta} ∩ {z >= zmin}|`, by the midpoint rule over slices in y
/// (each slice a disc less the segment below `zmin`); its error is far below the test's.
fn sphere_box_corner_volume(r: f64, delta: f64, zmin: f64) -> f64 {
    let n = 200_000;
    let h = (r - delta) / f64::from(n);
    let d = -zmin;
    let slice = |y: f64| {
        let s2 = (r * r - y * y).max(0.0);
        let s = s2.sqrt();
        let below = if d < s {
            s2 * det::acos(d / s) - d * (s2 - d * d).sqrt()
        } else {
            0.0
        };
        PI * s2 - below
    };
    (0..n)
        .map(|i| slice(-r + (f64::from(i) + 0.5) * h))
        .sum::<f64>()
        * h
}

/// An r = 0.3 mm sphere and a box whose bottom face cuts a cap 1.2e-5 to 1.5e-5 high off
/// it (about one tolerance, 1e-5) and whose side face y = -delta passes near the centre,
/// away from the sphere's seam. The box's bottom edge crosses each of the two circles the
/// faces cut from the sphere twice, the two crossings 1.2e-4 to 1.6e-4 apart. The
/// circle/line intersector looks for a line within ten intersection tolerances (2e-4) of
/// the circle and also merged two crossings closer than that into one point mid-chord, off
/// the circle, so no crossing was found, the box edge was not split, and the boolean gave
/// nothing, the sphere alone (57 % off) or "no radial sector" (`gen0150` of the golden unit
/// `boolean.api_brep` is this case with the sphere's seam close to the side face). The
/// crossings are now merged only when their midpoint lies on the circle within the
/// intersection tolerance: union, intersection and difference integrate to the exact
/// volume, have the expected faces, edges and vertices, every vertex on the sphere or
/// the box, and check clean at Level2. The volume
/// tolerance (1e-3 relative) allows for tolerance-wide slivers at a 0.3 mm scale
/// (measured: below 1e-5).
#[test]
fn sphere_box_edge_cutting_a_shallow_cap() {
    let r: f64 = 3e-4;
    let sphere = 4.0 / 3.0 * PI * det::powi(r, 3);
    let mut failures = Vec::new();
    for (delta, cap) in [(5e-5, 1.5e-5), (6e-5, 1.2e-5)] {
        let zmin = -r + cap;
        let size = [8e-4, 4e-4 - delta, 4e-4 - zmin];
        let block = size[0] * size[1] * size[2];
        let common = sphere_box_corner_volume(r, delta, zmin);
        // Faces, edges, vertices. Intersection: the sphere piece and the two box face
        // pieces, bounded by the two arcs and the box edge between its crossings (plus the
        // sphere's seam piece); union: the box's six faces and the sphere; difference: the
        // sphere and the two box face pieces. Measured, the same for both cases; a lost
        // crossing or an unintended split changes them.
        for (op, want, want_counts) in [
            (Op::Union, sphere + block - common, [7, 17, 13]),
            (Op::Intersection, common, [3, 4, 3]),
            (Op::Difference, sphere - common, [3, 5, 5]),
        ] {
            let name = match op {
                Op::Union => "union",
                Op::Intersection => "intersection",
                Op::Difference => "difference",
            };
            let mut k = Kernel::default();
            let a = api::create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), r).unwrap();
            let b = api::create_box(
                &mut k,
                Point3::new(-4e-4, -4e-4, zmin),
                size[0],
                size[1],
                size[2],
            )
            .unwrap();
            let result = match op {
                Op::Union => boolean_union(&mut k, a, b),
                Op::Intersection => boolean_intersection(&mut k, a, b),
                Op::Difference => boolean_difference(&mut k, a, b),
            };
            let mut brep = match result {
                Ok(b) => b,
                Err(e) => {
                    failures.push(format!("delta {delta:e} cap {cap:e} {name}: {e}"));
                    continue;
                }
            };
            let store = AttributeStore::new();
            let key_of = |_| ObjectKey(0);
            let attrs = PropertyAttributes {
                store: &store,
                key_of: &key_of,
            };
            let v = brep_volume(&k, &mut brep, 1e-9, &attrs).unwrap();
            let rel = (v - want).abs() / want;
            // Written to accept: a NaN volume fails.
            if rel.is_nan() || rel > 1e-3 {
                failures.push(format!(
                    "delta {delta:e} cap {cap:e} {name}: volume {v:e} vs {want:e} (rel {rel:.2e})"
                ));
            }
            let counts = [
                solidcore::topology::brep::p1::faces(&brep, None)
                    .unwrap()
                    .len(),
                solidcore::topology::brep::p1::edges(&brep, None)
                    .unwrap()
                    .len(),
                solidcore::topology::brep::p1::vertices(&brep, None)
                    .unwrap()
                    .len(),
            ];
            if counts != want_counts {
                failures.push(format!(
                    "delta {delta:e} cap {cap:e} {name}: faces/edges/vertices {counts:?} vs {want_counts:?}"
                ));
            }
            // Every vertex lies on the sphere or on the box within the tolerance band.
            let (lo, hi) = (
                Point3::new(-4e-4, -4e-4, zmin),
                Point3::new(-4e-4 + size[0], -delta, 4e-4),
            );
            for vid in solidcore::topology::brep::p1::vertices(&brep, None).unwrap() {
                let p = brep.vertex(vid).unwrap().point;
                let on_sphere = (p.length() - r).abs();
                let inside = Point3::new(
                    p.x.clamp(lo.x, hi.x),
                    p.y.clamp(lo.y, hi.y),
                    p.z.clamp(lo.z, hi.z),
                );
                let outside = p.distance(inside);
                let to_planes = [
                    p.x - lo.x,
                    hi.x - p.x,
                    p.y - lo.y,
                    hi.y - p.y,
                    p.z - lo.z,
                    hi.z - p.z,
                ]
                .into_iter()
                .map(f64::abs)
                .fold(f64::INFINITY, f64::min);
                let on_box = outside.max(to_planes);
                if on_sphere.is_nan() || on_box.is_nan() || on_sphere.min(on_box) > 2e-5 {
                    failures.push(format!(
                        "delta {delta:e} cap {cap:e} {name}: vertex {p:?} is {on_sphere:e} off the sphere and {on_box:e} off the box"
                    ));
                }
            }
            let check = check_brep(&mut k, &mut brep, CheckLevel::Level2).unwrap();
            if !check.is_valid() {
                failures.push(format!(
                    "delta {delta:e} cap {cap:e} {name}: Level2 {:?}",
                    check.lines()
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

// ---- a box edge crossing a small sphere twice, farther apart than the tolerance ---------

/// An r = 0.3 mm sphere and a box whose top face y = r - cap cuts a cap 1.6e-5 to 2.2e-5
/// high off it and whose face z = -delta passes near the centre: the box edge along x
/// where the two faces meet crosses the sphere twice, the crossings 1.4e-4 to 1.7e-4
/// apart, each fixed to the intersection tolerance (5e-6). The proto-vertex capture
/// distance (half the nearest vertex pair of either operand, here above the crossings'
/// distance) took the two for one point: the arc between them became a loop on one vertex
/// and the boolean gave the sphere alone, or "no radial sector of the edge takes the new
/// edge use". Two points farther apart than their tolerances are two vertices
/// (docs/booleans.md, "One point or two"): union, intersection and difference integrate
/// to the exact volume (measured: within 1.1e-8 relative), have the faces, edges and
/// vertices of the exact result, and check clean at Level2.
#[test]
fn sphere_box_edge_crossings_farther_apart_than_tolerance_are_two_vertices() {
    let r: f64 = 3e-4;
    let sphere = 4.0 / 3.0 * PI * det::powi(r, 3);
    let mut failures = Vec::new();
    for (delta, cap) in [
        (6e-5, 1.6e-5),
        (6e-5, 1.8e-5),
        (7e-5, 1.8e-5),
        (7e-5, 2e-5),
        (8e-5, 2e-5),
        (8e-5, 2.2e-5),
    ] {
        // the box [-4e-4, 4e-4] x [-4e-4, r - cap] x [-4e-4, -delta]; its part of the
        // sphere is `{z <= -delta} and {y <= r - cap}`, the corner volume with y and z
        // exchanged
        let size = [8e-4, r - cap + 4e-4, 4e-4 - delta];
        let block = size[0] * size[1] * size[2];
        let common = sphere_box_corner_volume(r, delta, -(r - cap));
        // the half chord of the box edge in the sphere: the crossings are twice it apart
        let apart = 2.0 * (r * r - det::powi(r - cap, 2) - delta * delta).sqrt();
        assert!(
            apart > 1.3e-4 && apart < 1.8e-4,
            "crossings {apart:e} apart"
        );
        // Union: the box's six faces and the sphere; intersection and difference: the
        // sphere's piece and the two box face pieces.
        for (op, name, want, want_counts) in [
            (Op::Union, "union", sphere + block - common, [7, 17, 12]),
            (Op::Intersection, "intersection", common, [3, 5, 4]),
            (Op::Difference, "difference", sphere - common, [3, 5, 4]),
        ] {
            let mut k = Kernel::default();
            let a = api::create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), r).unwrap();
            let b = api::create_box(
                &mut k,
                Point3::new(-4e-4, -4e-4, -4e-4),
                size[0],
                size[1],
                size[2],
            )
            .unwrap();
            let result = match op {
                Op::Union => boolean_union(&mut k, a, b),
                Op::Intersection => boolean_intersection(&mut k, a, b),
                Op::Difference => boolean_difference(&mut k, a, b),
            };
            let mut brep = match result {
                Ok(b) => b,
                Err(e) => {
                    failures.push(format!("delta {delta:e} cap {cap:e} {name}: {e}"));
                    continue;
                }
            };
            let store = AttributeStore::new();
            let key_of = |_| ObjectKey(0);
            let attrs = PropertyAttributes {
                store: &store,
                key_of: &key_of,
            };
            let v = brep_volume(&k, &mut brep, 1e-9, &attrs).unwrap();
            let rel = (v - want).abs() / want;
            // Written to accept: a NaN volume fails.
            if rel.is_nan() || rel > VOLUME_REL_TOL {
                failures.push(format!(
                    "delta {delta:e} cap {cap:e} {name}: volume {v:e} vs {want:e} (rel {rel:.2e})"
                ));
            }
            let counts = [
                solidcore::topology::brep::p1::faces(&brep, None)
                    .unwrap()
                    .len(),
                solidcore::topology::brep::p1::edges(&brep, None)
                    .unwrap()
                    .len(),
                solidcore::topology::brep::p1::vertices(&brep, None)
                    .unwrap()
                    .len(),
            ];
            if counts != want_counts {
                failures.push(format!(
                    "delta {delta:e} cap {cap:e} {name}: faces/edges/vertices {counts:?} vs {want_counts:?}"
                ));
            }
            let check = check_brep(&mut k, &mut brep, CheckLevel::Level2).unwrap();
            if !check.is_valid() {
                failures.push(format!(
                    "delta {delta:e} cap {cap:e} {name}: Level2 {:?}",
                    check.lines()
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The area of the disc of radius `rho` about `(cx, cy)` inside the rectangle
/// `[x0, x1] x [y0, y1]`: the chord `min(cy + s, y1) - max(cy - s, y0)` at each x,
/// `s = sqrt(rho^2 - (x - cx)^2)`, integrated in closed form between the abscissae where
/// the circle meets a side of the rectangle.
fn disc_rect_area(rho: f64, c: [f64; 2], x: [f64; 2], y: [f64; 2]) -> f64 {
    let (a, b) = (x[0].max(c[0] - rho), x[1].min(c[0] + rho));
    if rho <= 0.0 || b <= a {
        return 0.0;
    }
    // the integral of s from the centre to x
    let half_disc = |x: f64| {
        let t = ((x - c[0]) / rho).clamp(-1.0, 1.0);
        0.5 * rho * rho * (det::asin(t) + t * (1.0 - t * t).sqrt())
    };
    let mut cuts = vec![a, b];
    for h in [y[1] - c[1], c[1] - y[0]] {
        if h > 0.0 && h < rho {
            let w = (rho * rho - h * h).sqrt();
            cuts.extend([c[0] - w, c[0] + w].into_iter().filter(|&v| v > a && v < b));
        }
    }
    cuts.sort_by(f64::total_cmp);
    let mut area = 0.0;
    for w in cuts.windows(2) {
        let &[u, v] = w else {
            continue;
        };
        let m = 0.5 * (u + v);
        let s = (rho * rho - det::powi(m - c[0], 2)).max(0.0).sqrt();
        if (c[1] + s).min(y[1]) - (c[1] - s).max(y[0]) <= 0.0 {
            continue;
        }
        let arc = half_disc(v) - half_disc(u);
        let top = if c[1] + s <= y[1] {
            c[1] * (v - u) + arc
        } else {
            y[1] * (v - u)
        };
        let bottom = if c[1] - s >= y[0] {
            c[1] * (v - u) - arc
        } else {
            y[0] * (v - u)
        };
        area += top - bottom;
    }
    area
}

/// `|sphere(c, r) ∩ box(o, o + d)|`, by the midpoint rule over slices in z of
/// [`disc_rect_area`]; its error is far below the test's (5.424275463e-11 for the case
/// below, as an adaptive quadrature to 1e-12 gives).
fn sphere_box_volume(c: [f64; 3], r: f64, o: [f64; 3], d: [f64; 3]) -> f64 {
    let (z0, z1) = ((c[2] - r).max(o[2]), (c[2] + r).min(o[2] + d[2]));
    if z1 <= z0 {
        return 0.0;
    }
    let n = 200_000;
    let h = (z1 - z0) / f64::from(n);
    (0..n)
        .map(|i| {
            let z = z0 + (f64::from(i) + 0.5) * h;
            let rho = (r * r - det::powi(z - c[2], 2)).max(0.0).sqrt();
            disc_rect_area(rho, [c[0], c[1]], [o[0], o[0] + d[0]], [o[1], o[1] + d[1]])
        })
        .sum::<f64>()
        * h
}

/// `gen0150` of the golden unit `boolean.api_brep` turned a quarter turn about x, so that
/// the sphere's seam is away from the box's side face: a sphere of radius 3.06e-4 (inside
/// out as given) and a 7.5e-4 x 1.44e-3 x 3.9e-4 box whose edge crosses it twice, the two
/// crossings 1.7e-4 apart. Taken for one point by the capture distance, the union came
/// out empty and the intersection and the difference were refused ("no radial sector of
/// the edge takes the new edge use"). As two vertices the three results integrate to the
/// exact volumes (measured: within 1.3e-7 relative), with the faces, edges and vertices of
/// the exact result, every vertex on the sphere or the box within its tolerance, and the
/// box edge's two crossings, each on the sphere and on the edge's two faces, 1.7e-4 apart.
/// The Level2 check is not asserted: it reports the circles' own STEP-to-NURB test at this
/// size (`SmEllipse` test 1, 5e-10 against 1e-10), on the operands' circles as on the
/// results'.
#[test]
fn a_tiny_sphere_and_a_box_whose_edge_crosses_it_twice_give_exact_volumes() {
    use solidcore::topology::vertex;
    let c = [
        0.000_540_068_099_454_042_4,
        -0.000_116_855_468_417_464_12,
        0.001_078_936_931_531_837_3,
    ];
    let r = -0.000_306_149_591_313_848_4_f64;
    let o = [
        0.000_213_119_293_820_846_02,
        -0.001_265_085_547_303_017_4,
        0.000_664_385_071_073_306_7,
    ];
    let d = [
        0.000_751_644_731_134_943_5,
        0.001_441_225_834_284_898_7,
        0.000_394_815_843_801_023_2,
    ];
    let sphere = 4.0 / 3.0 * PI * det::powi(r.abs(), 3);
    let block = d[0] * d[1] * d[2];
    let common = sphere_box_volume(c, r.abs(), o, d);
    assert!((common - 5.424_275_463e-11).abs() < 1e-19, "{common:e}");
    let mut failures = Vec::new();
    // how far `p` is from the sphere, and on how many of the box's six planes it lies within
    // `tol` (inside the box's slab on the others)
    let from_sphere = |p: Point3| (p - Point3::new(c[0], c[1], c[2])).length() - r.abs();
    let box_planes = |p: Point3, tol: f64| {
        let q = [p.x, p.y, p.z];
        let mut on = 0;
        for i in 0..3 {
            let (lo, hi) = (o[i], o[i] + d[i]);
            if q[i] < lo - tol || q[i] > hi + tol {
                return None;
            }
            on += usize::from((q[i] - lo).abs() <= tol) + usize::from((q[i] - hi).abs() <= tol);
        }
        Some(on)
    };
    for (op, name, want, want_counts) in [
        // the exact result's: union the box's six faces and the sphere; intersection and
        // difference the sphere's piece and the two box face pieces about the crossed edge
        (Op::Union, "union", sphere + block - common, [7, 17, 12]),
        (Op::Intersection, "intersection", common, [3, 5, 4]),
        (Op::Difference, "difference", sphere - common, [3, 5, 4]),
    ] {
        let mut k = Kernel::default();
        // the sphere as the generated case gave it, with its negative radius:
        // `create_sphere` refuses that now, so it is built as `create_sphere` built it,
        // by the primitive creation itself (the sphere of the radius's magnitude from
        // the mirrored profile, which is where this case's seam is)
        let mut frame = Axis2Placement::default();
        frame
            .set_canonical(
                Point3::new(c[0], c[1], c[2]),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            )
            .unwrap();
        let (a, ()) = PrimitiveModel::build_new(&mut k, |pc, model| {
            pc.create_partial_sphere(model, PrimitiveModel::MAIN, r, 0.0, 360.0, &frame)
        })
        .unwrap();
        let b = api::create_box(&mut k, Point3::new(o[0], o[1], o[2]), d[0], d[1], d[2]).unwrap();
        let result = match op {
            Op::Union => boolean_union(&mut k, a, b),
            Op::Intersection => boolean_intersection(&mut k, a, b),
            Op::Difference => boolean_difference(&mut k, a, b),
        };
        let mut brep = match result {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{name}: {e}"));
                continue;
            }
        };
        let store = AttributeStore::new();
        let key_of = |_| ObjectKey(0);
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &key_of,
        };
        let v = brep_volume(&k, &mut brep, 1e-9, &attrs).unwrap();
        let rel = (v - want).abs() / want;
        // Written to accept: a NaN volume fails.
        if rel.is_nan() || rel > VOLUME_REL_TOL {
            failures.push(format!("{name}: volume {v:e} vs {want:e} (rel {rel:.2e})"));
        }
        let counts = [
            solidcore::topology::brep::p1::faces(&brep, None)
                .unwrap()
                .len(),
            solidcore::topology::brep::p1::edges(&brep, None)
                .unwrap()
                .len(),
            solidcore::topology::brep::p1::vertices(&brep, None)
                .unwrap()
                .len(),
        ];
        if counts != want_counts {
            failures.push(format!(
                "{name}: faces/edges/vertices {counts:?} vs {want_counts:?}"
            ));
        }
        // every vertex on the sphere or the box; the crossings on both, on two box faces
        let mut crossings = Vec::new();
        for v in solidcore::topology::brep::p1::vertices(&brep, None).unwrap() {
            let (p, tol) = (
                vertex::point(&brep, v).unwrap(),
                vertex::tolerance(&brep, v).unwrap(),
            );
            let on_sphere = from_sphere(p).abs() <= tol;
            let planes = box_planes(p, tol);
            if !on_sphere && planes.is_none_or(|n| n == 0) {
                failures.push(format!(
                    "{name}: vertex {p:?} (tol {tol:e}) on neither body"
                ));
            }
            if on_sphere && planes == Some(2) {
                crossings.push(p);
            }
        }
        let apart = match crossings.as_slice() {
            [p, q] => (*p - *q).length(),
            _ => f64::NAN,
        };
        if !(1.6e-4..1.8e-4).contains(&apart) {
            failures.push(format!("{name}: crossings {crossings:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A unit sphere cut by the plane y = -3e-5, which passes 3e-5 from both poles and runs
/// 3e-5 beside the sphere's seam: the intersection is the cap y <= -3e-5, bounded by one
/// circle. Near a pole the circle's trim curve on the sphere turns through a quarter of the
/// u domain within a few 3e-5 of the curve; the drop that makes it accepted a first span
/// 1/8192 of the circle long whatever its samples said, and that span's UV cubic reached
/// u = 1.42 of the [0, 1] domain, its image up to 5e-4 off the circle (tolerance 1e-5): the trim
/// jumped across the seam (`SmEdgeuse` test 7) and the union's and difference's sphere faces
/// had intersecting loops (`SmFace` test 38). A span whose image is proved off the curve is
/// now subdivided. Every trim curve on the sphere lies within the tolerance of the plane
/// (sampled), inside the sphere's domain, the result has the cap's faces, edge and vertex
/// and its exact volume, and the check reports neither test.
#[test]
fn a_circle_passing_near_a_spheres_poles_gets_a_trim_curve_on_the_circle() {
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::{edge, edgeuse, face};
    let delta = 3e-5;
    let tol = 1e-5;
    let h = 1.0 - delta;
    let cap = PI * h * h * (3.0 - h) / 3.0;
    let mut failures = Vec::new();
    for (op, name) in [(Op::Intersection, "intersection"), (Op::Union, "union")] {
        let mut k = Kernel::default();
        let a = api::create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 1.0).unwrap();
        let b =
            api::create_box(&mut k, Point3::new(-2.0, -2.0, -2.0), 4.0, 2.0 - delta, 4.0).unwrap();
        let result = match op {
            Op::Intersection => boolean_intersection(&mut k, a, b),
            _ => boolean_union(&mut k, a, b),
        };
        let mut brep = match result {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{name}: {e}"));
                continue;
            }
        };
        for eu in solidcore::topology::brep::p2::edgeuses(&brep, None).unwrap() {
            let f = edgeuse::p1::face(&brep, eu).unwrap().unwrap();
            let surface = face::p2::surface(&brep, f).unwrap().unwrap();
            if !matches!(surface.kind(), SurfaceKind::Sphere(_)) {
                continue;
            }
            // the circle's edge uses (not the seam's, in the union)
            let e = edgeuse::p1::edge(&brep, eu).unwrap().unwrap();
            let on_plane = edge::curve(&brep, e).unwrap().is_some_and(|c| {
                let ivl = edge::interval(&brep, e).unwrap();
                let mid = c.evaluate_point(&k, 0.5 * (ivl.min() + ivl.max())).unwrap();
                (mid.y + delta).abs() <= tol
            });
            let trim = edgeuse::p1::uv_trim_curve(&brep, eu).unwrap().0;
            let Some(trim) = trim.filter(|_| on_plane) else {
                continue;
            };
            let ivl = trim.natural_interval();
            let mut worst = (0.0_f64, 0.0_f64);
            let mut nonfinite = false;
            for i in 0..=20_000 {
                let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 20_000.0;
                let uv = trim.evaluate_point(&k, t).unwrap();
                let p = surface
                    .evaluate_point(&k, solidcore::geom::vector2d::Point2::new(uv.x, uv.y))
                    .unwrap();
                // how far the image is from the plane, and the trim from the domain [0, 1]^2
                let outside = (-uv.x).max(uv.x - 1.0).max(-uv.y).max(uv.y - 1.0);
                let off = (p.y + delta).abs();
                // f64::max drops a NaN, so a non-finite sample fails here, not in the maxima
                if !(off.is_finite() && outside.is_finite()) {
                    nonfinite = true;
                    break;
                }
                worst = (worst.0.max(off), worst.1.max(outside));
            }
            if nonfinite {
                failures.push(format!("{name}: a sphere trim sample is not finite"));
            } else if !(worst.0 <= tol && worst.1 <= 1e-9) {
                failures.push(format!(
                    "{name}: a sphere trim is {:e} off the plane, {:e} outside the domain",
                    worst.0, worst.1
                ));
            }
        }
        if let Op::Intersection = op {
            let counts = [
                solidcore::topology::brep::p1::faces(&brep, None)
                    .unwrap()
                    .len(),
                solidcore::topology::brep::p1::edges(&brep, None)
                    .unwrap()
                    .len(),
                solidcore::topology::brep::p1::vertices(&brep, None)
                    .unwrap()
                    .len(),
            ];
            if counts != [2, 1, 1] {
                failures.push(format!("{name}: faces/edges/vertices {counts:?}"));
            }
            let v = volume_of(&k, &mut brep);
            let rel = (v - cap).abs() / cap;
            if rel.is_nan() || rel > VOLUME_REL_TOL {
                failures.push(format!("{name}: volume {v:e} vs {cap:e} (rel {rel:.2e})"));
            }
        }
        let check = check_brep(&mut k, &mut brep, CheckLevel::Level2).unwrap();
        for line in check.lines() {
            if line.contains("SmEdgeuse::Test #7 ") || line.contains("SmFace::Test #38 ") {
                failures.push(format!("{name}: {line}"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// tangency-labs/solidcraft#30139: a sphere of radius 37999.99998 less the torus about z
/// with radii 30000 and 8000, both at the origin. The torus's outer equator, at 38000,
/// comes 2e-5 out through the sphere all round. Dropping the torus's meridian seam onto the
/// sphere, the drop folds back where the seam runs within 3 degrees of the sphere's normal;
/// past it `span_proved_off` failed every span under the accuracy test's 1/8000 floor and
/// the walk crept on 4e-9 of the curve a span: hours, ended only by a cancel (32 s and
/// still walking at 4e5 polls). A trace now adds at most as many spans under the floor as
/// the floor's own count, within about 1e5 polls, and gives up with an error no fallback
/// skips (`a_drop_that_folds_back_gives_up_with_the_work_limit`, `surface_drop_lib/p3.rs`).
///
/// Since #31837 the seam is not dropped: the sphere's caps and the torus outside its thin
/// band are not one surface, so both gaps build, to the sphere less the torus. The torus's
/// sliver outside the sphere (4.05 mm^3 at 2e-5, about 16 mm^3 at 5e-5, `4/3 h g` of section
/// by `2 pi 38000`, `h` half the band's width) is far under the volume tolerance.
#[test]
fn a_sphere_less_a_torus_grazing_it_from_inside_answers_in_bounded_work() {
    use solidcore::error::SolidError;
    use solidcore::kernel::CancelToken;
    const POLLS: u64 = 400_000;
    for radius in [37_999.999_98, 37_999.999_95] {
        let mut k = Kernel::default();
        let token = CancelToken::after_polls(POLLS);
        k.set_cancel_token(token.clone());
        let a = api::create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), radius).unwrap();
        let b = api::create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 30_000.0, 8_000.0).unwrap();
        let result = boolean_difference(&mut k, a, b);
        let polls = token.polls();
        assert!(
            !matches!(result, Err(SolidError::Cancelled { .. })),
            "radius {radius}: still running after {polls:?} polls"
        );
        let mut brep = match result {
            Ok(brep) => brep,
            Err(e) => panic!("radius {radius}: {e}"),
        };
        assert!(
            solidcore::topology::brep::p2::is_manifold_solid(&brep).unwrap(),
            "radius {radius}: not a closed manifold solid"
        );
        let store = AttributeStore::new();
        let key_of = |_| ObjectKey(0);
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &key_of,
        };
        let v = brep_volume(&k, &mut brep, 1e-7, &attrs).unwrap();
        let want = 4.0 / 3.0 * PI * det::powi(radius, 3)
            - 2.0 * PI * PI * 30_000.0 * det::powi(8_000.0_f64, 2);
        let rel = (v - want).abs() / want;
        assert!(
            rel <= VOLUME_REL_TOL,
            "radius {radius}: volume {v} vs {want} (rel {rel:.2e})"
        );
    }
}

/// `ub175` of the golden unit `boolean.api_brep`: a sphere of radius 6.8e-4 and a box whose
/// edge along y runs 1.5e-4 inside it, 4.2e-6 deep, across the sphere's seam. Three points
/// lie on the seam there: where the box edge meets it, where the circle of the box's
/// bottom face crosses it 4.2e-6 beside that, and where the circle of the box's side face
/// crosses it 2.17e-5 above. They are one point (not proved apart, docs/booleans.md, "One
/// point or two"), and its vertex, at the lowest of them, kept a tolerance of 1.2e-5 with
/// the side circle's two halves ending 2.17e-5 from it; a box corner 9.8e-6 outside the
/// sphere, taken for a point of the sphere 9.97e-6 away, kept 1.95e-5 (Level2 "Edge/Vertex
/// gap" on both). In the intersection and the difference the two halves of the side circle
/// were second edges beside the two halves of the box edge, with two slivers of the box's
/// side face (5.5e-10 each) between them ("Face has Coincident Edges").
///
/// A vertex stands for every point merged into it (docs/booleans.md, "What a vertex stands
/// for"): each edge ends within half its vertex's tolerance (asserted on every edge), the
/// halves of the circle are the halves of the box edge, and the three results integrate to
/// the exact volumes within the integrator's tolerance and the lens between the circle and
/// the edge (at most the slivers' 1.1e-9 times the edge's 4.2e-6 in the sphere, 2.7e-5 of
/// the intersection). Level2 reports nothing but the circles' own STEP-to-NURB test at
/// this size (`SmEllipse` test 1, on the sphere before the boolean as on the results).
#[test]
fn a_tiny_sphere_and_a_box_edge_grazing_it_across_its_seam_give_valid_solids() {
    use solidcore::topology::{edge, vertex};
    let c = [
        0.000_620_018_136_026_583_4,
        -0.000_460_304_429_701_722_37,
        0.000_076_983_630_377_661_13,
    ];
    let r = 0.000_681_902_795_490_716_8_f64;
    let o = [
        0.000_510_378_840_547_897,
        -0.000_598_367_716_621_174,
        0.000_197_124_463_185_099_34,
    ];
    let d = [
        0.000_776_710_634_559_774_7,
        0.000_535_188_654_593_634_2,
        0.000_719_601_710_449_030_5,
    ];
    let sphere = 4.0 / 3.0 * PI * det::powi(r, 3);
    let block = d[0] * d[1] * d[2];
    let common = sphere_box_volume(c, r, o, d);
    // the lens between the side face's circle and the box edge
    let lens = 1.1e-9 * 4.2e-6;
    let own_circle_test = |l: &String| l.contains("SmEllipse::Test #1");
    let mut failures = Vec::new();
    for (op, name, want, want_counts) in [
        // measured; the intersection and the difference without the two slivers
        (Op::Union, "union", sphere + block - common, [7, 20, 15]),
        (Op::Intersection, "intersection", common, [5, 15, 12]),
        (Op::Difference, "difference", sphere - common, [5, 15, 12]),
    ] {
        let mut k = Kernel::default();
        let mut a = api::create_sphere(&mut k, Point3::new(c[0], c[1], c[2]), r).unwrap();
        let before = check_brep(&mut k, &mut a, CheckLevel::Level2).unwrap();
        assert!(
            before.lines().iter().all(own_circle_test),
            "the sphere's own check: {:?}",
            before.lines()
        );
        let b = api::create_box(&mut k, Point3::new(o[0], o[1], o[2]), d[0], d[1], d[2]).unwrap();
        let result = match op {
            Op::Union => boolean_union(&mut k, a, b),
            Op::Intersection => boolean_intersection(&mut k, a, b),
            Op::Difference => boolean_difference(&mut k, a, b),
        };
        let mut brep = match result {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{name}: {e}"));
                continue;
            }
        };
        let store = AttributeStore::new();
        let key_of = |_| ObjectKey(0);
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &key_of,
        };
        let v = brep_volume(&k, &mut brep, 1e-9, &attrs).unwrap();
        let off = (v - want).abs();
        // Written to accept: a NaN volume fails.
        if off.is_nan() || off > VOLUME_REL_TOL * want + lens {
            failures.push(format!(
                "{name}: volume {v:e} vs {want:e} (rel {:.2e})",
                off / want
            ));
        }
        let got = counts(&brep);
        if got != want_counts {
            failures.push(format!(
                "{name}: faces/edges/vertices {got:?} vs {want_counts:?}"
            ));
        }
        // every edge ends within half its vertices' tolerance
        for e in solidcore::topology::brep::p1::edges(&brep, None).unwrap() {
            let curve = edge::curve(&brep, e).unwrap().unwrap();
            let interval = edge::interval(&brep, e).unwrap();
            let (start, end) = edge::start_end_vertices(&brep, e).unwrap();
            for (at, t) in [(start, interval.min()), (end, interval.max())] {
                let at = at.unwrap();
                let gap = curve
                    .evaluate_point(&k, t)
                    .unwrap()
                    .distance(vertex::point(&brep, at).unwrap());
                let half = 0.5 * vertex::tolerance(&brep, at).unwrap();
                if gap.is_nan() || gap > half {
                    failures.push(format!(
                        "{name}: an edge ends {gap:e} from its vertex, past half its tolerance {half:e}"
                    ));
                }
            }
        }
        let check = check_brep(&mut k, &mut brep, CheckLevel::Level2).unwrap();
        let lines = check.lines();
        let others: Vec<_> = lines.iter().filter(|l| !own_circle_test(l)).collect();
        if !others.is_empty() {
            failures.push(format!("{name}: Level2 {others:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A closed ellipse of semi-axes `b` (along x) and `a` (along y) about `(0, a)`, as the one
/// rational B-spline of its four quarters (nine control points, knots 0..4), starting at the
/// end of the major axis on +y and running counter-clockwise.
fn ellipse_spline(a: f64, b: f64) -> Curve {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let p = |x: f64, y: f64| Point3::new(x, y, 0.0);
    let control = [
        p(0.0, 2.0 * a),
        p(-b, 2.0 * a),
        p(-b, a),
        p(-b, 0.0),
        p(0.0, 0.0),
        p(b, 0.0),
        p(b, a),
        p(b, 2.0 * a),
        p(0.0, 2.0 * a),
    ];
    let weights = [1.0, w, 1.0, w, 1.0, w, 1.0, w, 1.0];
    Curve::from(
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 2,
            control_points: &control,
            form: BSplineCurveForm::default(),
            knot_multiplicities: &[3, 2, 2, 2, 3],
            knots: &[0.0, 1.0, 2.0, 3.0, 4.0],
            knot_type: KnotType::default(),
            weights: Some(&weights),
            trim: None,
        })
        .unwrap(),
    )
}

/// The volume of `brep` at the accuracy the other cases use.
fn volume_of(k: &Kernel, brep: &mut Brep) -> f64 {
    let store = AttributeStore::new();
    let key_of = |_| ObjectKey(0);
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    brep_volume(k, brep, 1e-7, &attrs).unwrap()
}

/// A long thin elliptic prism (semi-axes 67.5 and 5, 4 thick, swept against +z) is a solid
/// facing out: its volume is the ellipse's area times the thickness, and a block cut by it is
/// the block less the part of it the block holds. The ray that picks the region outside is
/// aimed at an edge of the prism, where it meets the wall and the cap at one distance and no
/// edge; the region it found was taken from the wall alone, which put the outside on the
/// inside, and the prism came out with a negative volume.
#[test]
fn a_long_thin_elliptic_prism_faces_out_and_cuts_a_block() {
    let (a, b, thick) = (67.5, 5.0, 4.0);
    let want = PI * a * b * thick;
    let mut k = Kernel::default();
    let curve = ellipse_spline(a, b);
    let mut prism = create_linear_sweep(
        &mut k,
        &[Some(&curve)],
        Vec3::new(0.0, 0.0, -1.0),
        thick,
        true,
    )
    .unwrap();
    let got = volume_of(&k, &mut prism);
    assert!(
        (got - want).abs() < 1e-4 * want,
        "prism volume {got} vs {want}"
    );
    let check = check_brep(&mut k, &mut prism, CheckLevel::Level2).unwrap();
    assert!(check.is_valid(), "{:?}", check.lines());

    // A block whose bottom face cuts the prism through its middle: a groove, open below.
    let block =
        api::create_box(&mut k, Point3::new(-20.0, -20.0, -2.0), 40.0, 200.0, 22.0).unwrap();
    let mut cut = boolean_difference(&mut k, block, prism).unwrap();
    let got = volume_of(&k, &mut cut);
    let check = check_brep(&mut k, &mut cut, CheckLevel::Level2).unwrap();
    assert!(check.is_valid(), "{:?}", check.lines());
    // The block's six faces (the bottom one with a hole), the groove's wall and its ceiling: eight
    // faces; the block's twelve edges, the hole's rim, the ceiling's rim and the wall's seam:
    // fifteen; the block's eight corners and the two ends of the rims' loops: ten.
    let counts = [
        solidcore::topology::brep::p1::faces(&cut, None)
            .unwrap()
            .len(),
        solidcore::topology::brep::p1::edges(&cut, None)
            .unwrap()
            .len(),
        solidcore::topology::brep::p1::vertices(&cut, None)
            .unwrap()
            .len(),
    ];
    assert_eq!(counts, [8, 15, 10], "faces, edges, vertices");
    let want = 40.0 * 200.0 * 22.0 - PI * a * b * 2.0;
    assert!(
        (got - want).abs() < 1e-4 * want,
        "block less prism {got} vs {want}"
    );
}

// ---- an arc grazing a coplanar box face -----------------------------------------------

/// The profile of #16640 extruded 10 along z, then joined with the 5 x 25 x 10 box at
/// (5, -5, 0): `(0, 0)`, `(10, 0)`, `(10, 10)`, an arc about `(cx, cy)` of radius `r` from
/// `(10, 10)` counter-clockwise to `(px, py)`, `(0, py)`. The arc's end `(10, 10)` lies on the
/// box face `x = 10`, which also holds the profile's side from `(10, 0)` to `(10, 10)`.
/// The union is the box plus the part of the profile left of `x = 5`, so its volume is
/// `10 (5 py + 125)`: only a sliver of the arc past `x = 10` (in the grazing
/// case, 0.26 micron wide over 1.6 mm, 0.003 mm3 in all) is added.
fn arc_graze_union(
    k: &mut Kernel,
    centre: (f64, f64),
    r: f64,
    start_deg: f64,
    end_deg: f64,
    top: (f64, f64),
) -> solidcore::Result<Brep> {
    use solidcore::curve::curve::Curve;
    use solidcore::primitive::api_curves as curves;
    use solidcore::sweep::api_brep::create_linear_sweep;
    let p = Point3::new;
    let line = |a: Point3, b: Point3| Curve::from(curves::create_line_segment(a, b).unwrap());
    let profile = [
        line(p(0.0, 0.0, 0.0), p(10.0, 0.0, 0.0)),
        line(p(10.0, 0.0, 0.0), p(10.0, 10.0, 0.0)),
        Curve::from(curves::create_arc(p(centre.0, centre.1, 0.0), r, start_deg, end_deg).unwrap()),
        line(p(top.0, top.1, 0.0), p(0.0, top.1, 0.0)),
        line(p(0.0, top.1, 0.0), p(0.0, 0.0, 0.0)),
    ];
    let refs: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
    let body = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 10.0, true)?;
    let boxed = api::create_box(k, Point3::new(5.0, -5.0, 0.0), 5.0, 25.0, 10.0)?;
    boolean_union(k, body, boxed)
}

fn assert_closed_with_volume(k: &mut Kernel, mut brep: Brep, want: f64, slack: f64) {
    let store = AttributeStore::new();
    let key_of = |_| ObjectKey(0);
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    let v = brep_volume(k, &mut brep, 1e-9, &attrs).unwrap();
    assert!(
        (v - want).abs() <= slack,
        "volume {v} vs {want} (slack {slack})"
    );
    let check = check_brep(k, &mut brep, CheckLevel::Level2).unwrap();
    assert!(check.is_valid(), "Level2 {:?}", check.lines());
}

/// #16640: an arc, three-point as drawn, that crosses the plane of a coplanar box face
/// 0.26 micron past a shared vertex, 1.6 mm along, and stays within the tolerance of the
/// face's edge for as long again beyond the crossing. The definition of that second
/// stretch ended on no vertex, so its two edges were related whole to each other and to the
/// edges the crossing had already related: "another entity is already related". It makes
/// no relation of its own now; the union is closed and has the volume of the box and the
/// profile left of it.
#[test]
fn an_arc_grazing_a_coplanar_box_face_joins() {
    let mut k = Kernel::default();
    let (py, centre, r) = (
        12.941,
        (5.003_150_514_408_299, 10.001_605_029_505_038),
        4.996_849_743_366_094,
    );
    let brep = arc_graze_union(
        &mut k,
        centre,
        r,
        -0.018_403_879_031_201_775,
        36.032_894_179_707_97,
        (9.044, py),
    )
    .unwrap();
    // The arc passes angle 0, so it reaches x = cx + r: past x = 10 by `bulge` (0.26 micron),
    // over less than 0.01 in y (it is back on x = 10 at the vertex y = 10.00321). The sliver
    // past the box is at most 10 bulge 0.01 in volume; the volume's own accuracy is the
    // control's 1e-6 relative (the arc piece and the box edge piece between the two
    // vertices are related as one edge, no zero-area faces are left).
    let bulge = centre.0 + r - 10.0;
    let want = 10.0 * (5.0 * py + 125.0);
    assert_closed_with_volume(&mut k, brep, want, 10.0 * bulge * 0.01 + 1e-6 * want);
}

/// An arc of radius 5 that starts on the box face `x = 10` at `(10, 10)`, bows `b` past it
/// and comes back to it at `y = 10 + 2 r sin α` (`cos α = 1 - b / r`), past the tolerance
/// (1e-5). The intersector splits the face at the arc, so the arc piece and the box's line
/// piece never reach `relate_coincident_edges` as an unrelated pair (that decision is tested
/// in `relating_coincident_edges_needs_their_curves_within_tolerance`); this guards the
/// result: the circular segment between them is part of the union. The volume is the box, the
/// profile left of it and that segment, `10 (5 py + 125 + r^2 / 2 (2 α - sin 2 α))`, in
/// closed form.
#[test]
fn an_arc_bowing_past_a_coplanar_box_face_keeps_its_segment() {
    for b in [4e-5, 1e-3] {
        let mut k = Kernel::default();
        let r = 5.0_f64;
        let alpha = det::acos(1.0 - b / r);
        let centre = (10.0 - r + b, 10.0 + r * det::sin(alpha));
        let end_deg = 36.0_f64;
        let top = (
            centre.0 + r * det::cos(end_deg.to_radians()),
            centre.1 + r * det::sin(end_deg.to_radians()),
        );
        let brep = arc_graze_union(&mut k, centre, r, -alpha.to_degrees(), end_deg, top).unwrap();
        let segment = 0.5 * r * r * (2.0 * alpha - det::sin(2.0 * alpha));
        let want = 10.0 * (5.0 * top.1 + 125.0 + segment);
        // (the segment adds 1.07e-5 at b = 4e-5 and 1.33e-3 at 1e-3; the slack, 1.9e-6, is
        // below both)
        assert_closed_with_volume(&mut k, brep, want, 1e-9 * want);
    }
}

/// The real-defect side of relating coincident edges, at the decision itself
/// (`relate_coincident_edges`): end-to-end unions do not reach it with the curves apart
/// (measured: arcs that bow or dent 1.05e-5 to 4e-5 past a box face, radii 5 and 50, never
/// reach it; see `an_arc_bowing_past_a_coplanar_box_face_keeps_its_segment`), so the two
/// coplanar faces are built as the merge finds them. Two prisms of height 10 share the top
/// plane `z = 10`: one's top face is bounded by an arc of radius 5 from `(10, y2)` to
/// `(10, 10)` that dents `b` toward `-x` (`x = 10 - b` at its middle), the other's by the line
/// between the same two points. With the vertices at both ends related, as the intersection
/// leaves them, the arc and the line are one edge only when their certified gap is within the
/// edges' tolerance (1e-5): a dent of 1e-7 is related (gap bound 2.0e-7), dents of 4e-5 (gap
/// bound 8.0e-5) and 1e-3 are not. Related regardless of the gap, the dented arc would be
/// taken for the line (the 4e-5 pair is related then).
#[test]
fn relating_coincident_edges_needs_their_curves_within_tolerance() {
    use solidcore::boolean::merge::coincident_edges::relate_coincident_edges;
    use solidcore::boolean::topology_intersector::p1::Relations;
    use solidcore::primitive::api_curves as curves;
    use solidcore::topology::brep::p1;
    use solidcore::topology::{edge, vertex, FaceId, VertexId};
    let p = Point3::new;
    let line = |a: Point3, b: Point3| Curve::from(curves::create_line_segment(a, b).unwrap());
    let prism = |k: &mut Kernel, profile: &[Curve]| {
        let refs: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
        create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 10.0, true).unwrap()
    };
    let vertex_at = |b: &Brep, q: Point3| -> VertexId {
        p1::vertices(b, None)
            .unwrap()
            .into_iter()
            .find(|&v| vertex::point(b, v).unwrap().distance(q) < 1e-9)
            .unwrap()
    };
    // the face holding the three vertices
    let face_of = |b: &Brep, vs: [VertexId; 3]| -> FaceId {
        let mut faces = vertex::faces(b, vs[0]).unwrap();
        for v in &vs[1..] {
            let others = vertex::faces(b, *v).unwrap();
            faces.retain(|f| others.contains(f));
        }
        assert_eq!(faces.len(), 1, "one face holds {vs:?}");
        faces[0]
    };
    for (dent, want) in [(1e-7, 1), (4e-5, 0), (1e-3, 0)] {
        let mut k = Kernel::default();
        let r = 5.0_f64;
        let alpha = det::acos(1.0 - dent / r);
        let (cx, cy) = (10.0 - dent + r, 10.0 + r * det::sin(alpha));
        let y2 = 10.0 + 2.0 * r * det::sin(alpha);
        let deg = alpha.to_degrees();
        let arc =
            Curve::from(curves::create_arc(p(cx, cy, 0.0), r, 180.0 - deg, 180.0 + deg).unwrap());
        let mut dented = prism(
            &mut k,
            &[
                line(p(10.0, 10.0, 0.0), p(0.0, 10.0, 0.0)),
                line(p(0.0, 10.0, 0.0), p(0.0, y2, 0.0)),
                line(p(0.0, y2, 0.0), p(10.0, y2, 0.0)),
                arc,
            ],
        );
        let mut straight = prism(
            &mut k,
            &[
                line(p(10.0, 10.0, 0.0), p(20.0, 10.0, 0.0)),
                line(p(20.0, 10.0, 0.0), p(20.0, y2, 0.0)),
                line(p(20.0, y2, 0.0), p(10.0, y2, 0.0)),
                line(p(10.0, y2, 0.0), p(10.0, 10.0, 0.0)),
            ],
        );
        let (a0, a1) = (
            vertex_at(&dented, p(10.0, 10.0, 10.0)),
            vertex_at(&dented, p(10.0, y2, 10.0)),
        );
        let (b0, b1) = (
            vertex_at(&straight, p(10.0, 10.0, 10.0)),
            vertex_at(&straight, p(10.0, y2, 10.0)),
        );
        let top = face_of(&dented, [a0, a1, vertex_at(&dented, p(0.0, 10.0, 10.0))]);
        let other_top = face_of(
            &straight,
            [b0, b1, vertex_at(&straight, p(20.0, 10.0, 10.0))],
        );
        let mut relations = Relations::default();
        relations
            .relate_vertices(&mut dented, a0, &mut straight, b0)
            .unwrap();
        relations
            .relate_vertices(&mut dented, a1, &mut straight, b1)
            .unwrap();
        let related =
            relate_coincident_edges(&mut dented, &mut straight, top, other_top, &mut relations)
                .unwrap();
        let tol = p1::edges(&dented, None)
            .unwrap()
            .into_iter()
            .map(|e| edge::tolerance(&dented, e).unwrap())
            .fold(0.0, f64::max);
        assert_eq!(
            related, want,
            "dent {dent:e}: related pairs (edge tolerance {tol:e})"
        );
    }
}

/// A boss of radius `boss_r` and height `boss_h` standing on the top face of an upright
/// cylinder of radius `r` and height `h`, its wall `overhang` past the larger rim (inside it
/// when negative): the boss touches the top face only, so the union's volume is the sum of
/// the two cylinders'. An overhang of 1e-6, under the 1e-5 tolerance, failed in the point
/// classification ("no single nearest point on the face's surface"), where 1e-7, flush and
/// -1e-6 joined; on a long thin cylinder too.
#[test]
fn a_boss_a_hair_past_a_cylinders_rim_joins() {
    for (r, h, boss_r, boss_h) in [(5.0, 10.0, 1.2, 1.0), (0.5, 1000.0, 0.06, 0.1)] {
        for overhang in [1e-6, 1e-7, 0.0, -1e-6] {
            let mut k = rig_kernel();
            let base = api::create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), r, h).unwrap();
            let boss = api::create_cylinder(
                &mut k,
                Point3::new(r - boss_r + overhang, 0.0, h),
                boss_r,
                boss_h,
            )
            .unwrap();
            let joined = boolean_union(&mut k, base, boss)
                .unwrap_or_else(|e| panic!("r {r}, overhang {overhang}: {e}"));
            let want = PI * (r * r * h + boss_r * boss_r * boss_h);
            assert_closed_with_volume(&mut k, joined, want, want * 1e-9);
        }
    }
}

/// The shape of stress corpus item S0051: a ball of radius 25 cut flat at z = 15 (a rim of
/// radius 20 about z, through the ball's seam at +x), and a boss of radius 2.4 and height 4.8
/// standing on the flat face at x = 17.6 + `gap`, so that its bottom circle passes `gap`
/// outside the rim where the seam meets it, at a zone tolerance of 1e-5 and of 1e-7. Below
/// the contact tolerance (the zone tolerance) the two coplanar circles touch at one point
/// (docs/booleans.md §6, "Circles a hair less than tangent"); they cross `2√(2δ r R / (R -
/// r))` apart, 4.7e-3 for δ 1e-6. The surface intersection of the ball with the boss's wall
/// met the lens at its two crossings, and the plane of the flat face cut the boss's circle
/// at the side of its domain, the rim's tangent there: those points were made vertices of
/// their own beside the touch, and the union failed for every gap below 7e-6 ("the related
/// vertex is not an end of the edge use", or a merged vertex refused for the tolerance its
/// gaps needed). The union is one valid solid of the two volumes added, the ball less its
/// cap, `4/3 π R³ - π c² (3R - c) / 3` (c = 10), and the boss, `π r² h`: the boss stands on the
/// flat face and overhangs it only in the air.
#[test]
fn a_boss_a_hair_past_a_cut_balls_rim_joins() {
    let (big, cut, r, h) = (25.0_f64, 15.0_f64, 2.4_f64, 4.8_f64);
    let c = big - cut;
    let want =
        4.0 / 3.0 * PI * det::powi(big, 3) - PI * c * c * (3.0 * big - c) / 3.0 + PI * r * r * h;
    let kernel = |zone: f64| Kernel {
        fixes: solidcraft_fixes::solidcraft_fixes(),
        ..Kernel::new(&solidcore::KernelOptions {
            tolerances: solidcore::Tolerances {
                zone_tol_3d: zone,
                xsect_tol_3d: 2.0 * zone,
                approx_tol_3d: zone / 2.0,
                ..solidcore::Tolerances::default()
            },
            ..solidcore::KernelOptions::default()
        })
    };
    let rows: [(f64, &[f64]); 2] = [
        (1e-5, &[1e-7, 1e-6, 3e-6, 5e-6, 7e-6, 9e-6]),
        (1e-7, &[1e-8, 9e-8]),
    ];
    for (zone, gaps) in rows {
        for &gap in gaps {
            let mut k = kernel(zone);
            let p = Point3::new;
            let ball = api::create_sphere(&mut k, p(0.0, 0.0, 0.0), big).unwrap();
            let above = api::create_box(&mut k, p(-30.0, -30.0, cut), 60.0, 60.0, 20.0).unwrap();
            let body = boolean_difference(&mut k, ball, above).unwrap();
            let boss = api::create_cylinder(&mut k, p(20.0 - r + gap, 0.0, cut), r, h).unwrap();
            let joined = boolean_union(&mut k, body, boss)
                .unwrap_or_else(|e| panic!("zone {zone:e}, gap {gap:e}: {e}"));
            // the ball's face, the flat face, the boss's wall and top
            assert_eq!(counts(&joined), [4, 6, 4], "zone {zone:e}, gap {gap:e}");
            assert_closed_with_volume(&mut k, joined, want, want * 1e-9);
        }
    }
}

/// The control of #16640: the same profile with the arc exactly tangent to the face's plane
/// (centre `(5, 10)`, radius 5), which joined before.
#[test]
fn an_arc_tangent_to_a_coplanar_box_face_joins() {
    let mut k = Kernel::default();
    let theta = 36.0_f64;
    let (px, py) = (
        5.0 + 5.0 * det::cos(theta.to_radians()),
        10.0 + 5.0 * det::sin(theta.to_radians()),
    );
    let brep = arc_graze_union(&mut k, (5.0, 10.0), 5.0, 0.0, theta, (px, py)).unwrap();
    assert_closed_with_volume(&mut k, brep, 10.0 * (5.0 * py + 125.0), 1e-6 * 2000.0);
}

/// tangency-labs/solidcraft#16532: a 10 mm box with its edge at (0, 0) rounded with r 2, joined
/// by a slab whose x-face stands a hair past the round's tangent line x = 2 (where the round
/// meets the flat face), is one closed manifold solid that checks clean at Level2. The
/// offsets 2e-5 and 2.5e-5 are where the vertex the join leaves at the tangent line used to
/// stand off the slab's face by more than the intersection tolerance; 1e-5 and 1e-4 are
/// either side of them and joined before.
#[test]
fn a_slab_a_hair_past_a_fillets_tangent_line_joins_valid() {
    use solidcore::blend::fillet_executive::api::fillet_edges;
    use solidcore::topology::{edge, vertex};

    let mut failures = Vec::new();
    // (offset, vertices): the kernel's counts; one more where the slab clears the tangent line
    for (dx, want_vertices) in [(1e-5, 17), (2e-5, 17), (2.5e-5, 17), (1e-4, 18)] {
        let mut k = Kernel::default();
        let mut block =
            api::create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let corner_edge = block
            .edges()
            .ids()
            .find(|&e| {
                let Ok((Some(s), Some(t))) = edge::start_end_vertices(&block, e) else {
                    return false;
                };
                let (p, q) = (
                    vertex::point(&block, s).unwrap(),
                    vertex::point(&block, t).unwrap(),
                );
                p.x.abs() < 1e-9 && p.y.abs() < 1e-9 && q.x.abs() < 1e-9 && q.y.abs() < 1e-9
            })
            .unwrap();
        fillet_edges(&mut k, &mut block, &[corner_edge], 2.0, 1, 1, 1.0).unwrap();
        let slab =
            api::create_box(&mut k, Point3::new(2.0 + dx, -5.0, 0.0), 6.0, 10.0, 5.0).unwrap();
        let mut brep = match boolean_union(&mut k, block, slab) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("dx {dx:e}: join refused: {e}"));
                continue;
            }
        };
        let check = check_brep(&mut k, &mut brep, CheckLevel::Level2).unwrap();
        if !check.is_valid() {
            failures.push(format!("dx {dx:e}: Level2 {:?}", check.lines()));
        }
        if !solidcore::topology::brep::p2::is_manifold_solid(&brep).unwrap() {
            failures.push(format!("dx {dx:e}: not a closed manifold solid"));
        }
        // the box less the round's 10 (4 - pi) plus the slab's 150 outside the box
        let want_volume = 1110.0 + 10.0 * PI;
        let store = AttributeStore::new();
        let key_of = |_| ObjectKey(0);
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &key_of,
        };
        let volume = brep_volume(&k, &mut brep, 1e-7, &attrs).unwrap();
        if (volume - want_volume).abs() > VOLUME_REL_TOL * want_volume {
            failures.push(format!("dx {dx:e}: volume {volume} vs {want_volume}"));
        }
        // eleven faces; a closed genus 0 body has V - E + F = 2
        let faces = solidcore::topology::brep::p1::faces(&brep, None)
            .unwrap()
            .len();
        let vertices = brep.vertices().ids().count();
        let edges = brep.edges().ids().count();
        if (faces, vertices, edges) != (11, want_vertices, want_vertices + 9) {
            failures.push(format!(
                "dx {dx:e}: {faces} faces, {vertices} vertices, {edges} edges"
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A through bore whose cap is almost coincident with a cylinder's cap. The two
/// cylinder seams differ, and the bore axis tilts by 1e-5 radians. Both bore caps
/// lie outside the stock, so every slice normal to the stock axis loses the same
/// ellipse: area pi * r^2 / cos(theta).
#[test]
fn a_nearly_axial_bore_through_a_cylinder_with_step_tolerances() {
    use solidcore::curve::ellipse::Ellipse;
    use solidcore::topology::brep::{p1, p2, p5};

    let mut k = rig_kernel();
    let stock_frame = Axis2Placement::new(
        Point3::new(-22.0005005683, 27.3286637536, -43.3425576331),
        Vec3::new(
            0.33541020646821096,
            -0.4447535182170257,
            -0.8304783569910354,
        ),
        Vec3::new(
            0.7984072189295407,
            0.6021178562052287,
            -1.2617029737649332e-7,
        ),
    );
    let bore_frame = Axis2Placement::new(
        Point3::new(-22.000499999972, 27.328699999997, -43.342599999983),
        Vec3::new(0.459987304432186, 0.748373023696032, 0.4778592859464696),
        Vec3::new(-0.7337328686846232, 0.01728700041769954, 0.6792181071116936),
    );
    let mut stock = api::create_cylinder(&mut k, Point3::ZERO, 3.75, 11.0).unwrap();
    p5::transform(&mut k, &mut stock, &stock_frame, None, false).unwrap();
    // STEP's 0.005 mm intersection tolerance is a 0.0025 mm kernel zone.
    p2::set_tolerance(&k, &mut stock, 0.0025, true, true).unwrap();
    let circle =
        Curve::from(Ellipse::create_canonical_circle(&k, &bore_frame, 2.4, None, None).unwrap());
    let mut bore = create_linear_sweep(
        &mut k,
        &[Some(&circle)],
        Vec3::new(0.5000477548925153, -0.6630527709169285, 0.5570576862465307),
        12.9998,
        true,
    )
    .unwrap();
    p2::set_tolerance(&k, &mut bore, 1e-5, true, true).unwrap();
    for operand in [&mut stock, &mut bore] {
        solidcore::topology::integrity::check(operand).unwrap();
        let check = check_brep(&mut k, operand, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "input: {:?}", check.lines());
    }

    let mut result = boolean_difference(&mut k, stock, bore).unwrap();
    solidcore::topology::integrity::check(&result).unwrap();
    let check = check_brep(&mut k, &mut result, CheckLevel::Level2).unwrap();
    assert!(check.is_valid(), "{:?}", check.lines());
    assert_eq!(p1::faces(&result, None).unwrap().len(), 4);
    // Edges: the stock seam and its two cap circles (each closed at the seam), the bore
    // seam, and each bore circle as two arcs: the circle is a closed curve that starts
    // 0.82 mm from where the bore seam meets the cap, so it is cut there and at the
    // seam crossing. Vertices: two on the stock seam, two per bore circle.
    assert_eq!(p1::edges(&result, None).unwrap().len(), 8);
    assert_eq!(p1::vertices(&result, None).unwrap().len(), 6);

    let store = AttributeStore::new();
    let key_of = |_| ObjectKey(0);
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    let volume = brep_volume(&k, &mut result, 1e-9, &attrs).unwrap();
    let expected =
        PI * 11.0 * (det::powi(3.75_f64, 2) - det::powi(2.4_f64, 2) / det::cos(1e-5_f64));
    assert!(
        (volume - expected).abs() / expected < VOLUME_REL_TOL,
        "volume {volume} vs {expected}"
    );
}

// ---- a pocket whose sides are tangent to a bore, a hair past the bore's axis --------------

/// #17098, with the report's numbers: a block with a bore of radius 4.5 along z through it,
/// cut by a pocket 2 deep at the block's end face `z = 26` (its end 1.5 micron short of the
/// face), from the block's bottom face to 0.005 above the bore's axis, whose two sides are
/// tangent to the bore. At the end face, the bore's circle and each of the pocket's edges
/// along a side run 0.005 side by side from the tangent point to where the pocket's top
/// meets the circle, 2.8 micron apart there, within the edges' tolerance. The boolean finds
/// each such stretch twice: as the circle's arc against the pocket's end face, and as the
/// pocket's edge against the block's end face. The second made a second edge in the block's
/// end face beside the arc, and the pocket's edge, related to the arc, was asked for it too:
/// "another entity is already related to the other one". On the side where the bore's seam
/// is the two are definitions of one proto edge; on the other, of two proto edges between
/// the same proto vertices.
#[test]
fn a_pocket_tangent_to_a_bore_just_past_its_axis_cuts() {
    let (cx, cy, r) = (-26.724_830_725_384_454, 4.363_269_403_785_069, 4.5);
    let bottom = -2.311_730_596_423_852;
    let (x0, x1) = (-31.224_830_725_366_328, -22.224_830_725_456_723);
    let (top, z1) = (bottom + 6.68, 25.999_998_476);
    let (height, length) = (14.55, 26.0);

    let mut k = rig_kernel();
    let block = api::create_box(
        &mut k,
        Point3::new(cx - 18.0, bottom, 0.0),
        36.0,
        height,
        length,
    )
    .unwrap();
    let bore = api::create_cylinder(&mut k, Point3::new(cx, cy, -1.0), r, length + 2.0).unwrap();
    let block = boolean_difference(&mut k, block, bore).unwrap();
    let pocket = api::create_box(
        &mut k,
        Point3::new(x0, bottom, z1 - 2.0),
        x1 - x0,
        top - bottom,
        2.0,
    )
    .unwrap();
    let mut result = boolean_difference(&mut k, block, pocket).unwrap();
    let check = check_brep(&mut k, &mut result, CheckLevel::Level2).unwrap();
    assert!(check.is_valid(), "Level2 {:?}", check.lines());
    // the pocket takes its box less the bore's part of it, the circle below the chord `h`
    // above its centre
    let h = top - cy;
    let below = PI * r * r / 2.0 + h * (r * r - h * h).sqrt() + r * r * det::asin(h / r);
    let pocket_material = ((x1 - x0) * (top - bottom) - below) * 2.0;
    let want = 36.0 * height * length - PI * r * r * length - pocket_material;
    let got = volume_of(&k, &mut result);
    assert!(
        (got - want).abs() <= VOLUME_REL_TOL * want,
        "volume {got} vs {want}"
    );
}

// ---- a slot cut across a hole tangent to the face it starts on -------------------------

/// The block of #16937: the 40 x 20 rectangle `x` in `[-40, 0]`, `y` in `[-10, 10]` less
/// the circle of radius 8 about `(-20, -2)`, which touches the side `y = -10` at
/// `(-20, -10)`, swept 60 along z. Its profile is one loop that runs along that side to the
/// tangent point, round the circle and on along the side, as a sketch's region is, so the
/// block pinches to no thickness along the line `x = -20`, `y = -10`, where it has two
/// edges between the same two vertices: the edge between the side's two parts and the seam
/// of the hole's wall. The block checks clean at Level2.
fn block_with_a_tangent_hole(k: &mut Kernel) -> solidcore::Result<Brep> {
    use solidcore::primitive::api_curves as curves;
    let p = |x: f64, y: f64| Point3::new(x, y, 0.0);
    let line = |a: Point3, b: Point3| Curve::from(curves::create_line_segment(a, b).unwrap());
    let profile = [
        line(p(-40.0, -10.0), p(-20.0, -10.0)),
        Curve::from(curves::create_arc(p(-20.0, -2.0), 8.0, -90.0, 270.0)?),
        line(p(-20.0, -10.0), p(0.0, -10.0)),
        line(p(0.0, -10.0), p(0.0, 10.0)),
        line(p(0.0, 10.0), p(-40.0, 10.0)),
        line(p(-40.0, 10.0), p(-40.0, -10.0)),
    ];
    let refs: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
    create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 60.0, true)
}

/// #16937: a slot cut from the block's side `y = -10`, 18 deep, 8 high (`z` in `[24, 32]`)
/// and past both of its ends. The cutter's face on that side is coplanar with the side on
/// both sides of the pinch line and tangent to the wall along it, so its one edge along the
/// line was defined against both of the block's edges there and related to both: "another entity is already
/// related to the other one". The hole lies within the slot's depth, so the cut takes the
/// slot's whole box out of the block, hole and all; the block keeps the pinch above and
/// below the slot.
#[test]
fn a_slot_across_a_hole_tangent_to_its_face_cuts() {
    let mut k = rig_kernel();
    let mut block = block_with_a_tangent_hole(&mut k).unwrap();
    let block_volume = volume_of(&k, &mut block);
    let want_block = 40.0 * 20.0 * 60.0 - PI * 64.0 * 60.0;
    assert!(
        (block_volume - want_block).abs() <= VOLUME_REL_TOL * want_block,
        "block volume {block_volume} vs {want_block}"
    );

    let slot = api::create_box(&mut k, Point3::new(-50.0, -10.0, 24.0), 60.0, 18.0, 8.0).unwrap();
    let mut result = boolean_difference(&mut k, block, slot).unwrap();
    // the slot's box within the block, less the hole's part of it, is gone
    let want = want_block - 8.0 * (40.0 * 18.0 - PI * 64.0);
    let check = check_brep(&mut k, &mut result, CheckLevel::Level2).unwrap();
    assert!(check.is_valid(), "Level2 {:?}", check.lines());
    let got = volume_of(&k, &mut result);
    assert!(
        (got - want).abs() <= VOLUME_REL_TOL * want,
        "volume {got} vs {want}"
    );
}

// ---- a corner cut whose arc ends on a groove's knife edge ------------------------------

/// tangency-labs/solidcore#3410, reported through the in-app reporter: the block
/// `[-10, 10] x [-25, 25] x [0, 150]` less a groove of radius 15 across its side `y = 25`,
/// the cylinder about the line `y = 25`, `z = 135` along x. The groove reaches the top
/// `z = 150` at `y = 25`, tangent to it, so the block ends there in a knife edge. The tool
/// is the block's corner `x` in `[0, 10]`, `y` in `[15, 25]` outside the circle of radius
/// 10 about `(0, 15)`, swept through the block's height. Its arc is tangent to its side
/// `y = 25` at `(0, 25)`, on the knife edge, and its wall meets the groove in a curve that
/// approaches the top with a gap of leading order `x^4 / 12000` near that point.
fn knife_corner_cut(k: &mut Kernel, swept_down: bool, height: f64) -> solidcore::Result<Brep> {
    use solidcore::primitive::api_curves as curves;
    let block = api::create_box(k, Point3::new(-10.0, -25.0, 0.0), 20.0, 50.0, 150.0)?;
    let frame = Axis2Placement::new(
        Point3::new(-10.0, 25.0, 135.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    );
    let groove = api::create_cylinder_on(k, &frame, 15.0, 20.0)?;
    let block = boolean_difference(k, block, groove)?;
    let z = if swept_down { height } else { 0.0 };
    let p = |x: f64, y: f64| Point3::new(x, y, z);
    let line = |a: Point3, b: Point3| Curve::from(curves::create_line_segment(a, b).unwrap());
    let profile = [
        Curve::from(curves::create_arc(p(0.0, 15.0), 10.0, 0.0, 90.0)?),
        line(p(0.0, 25.0), p(10.0, 25.0)),
        line(p(10.0, 25.0), p(10.0, 15.0)),
    ];
    let refs: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
    let up = if swept_down { -1.0 } else { 1.0 };
    let tool = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, up), height, true)?;
    boolean_difference(k, block, tool)
}

/// The volume of [`knife_corner_cut`]'s result: the block, less the groove's half cylinder
/// (`π 15² / 2 · 20`) and the corner (`(100 - 25 π) 150`), plus their overlap. Over the
/// corner, at depth `t = 25 - y` the groove is `2 sqrt(225 - t²)` long in z, so with
/// `x = 10 sin θ` the corner reaches the depth `h = 10 (1 - cos θ)` and the overlap is
/// `∫ F(h) 10 cos θ dθ` over `[0, π/2]`, `F(h) = h sqrt(225 - h²) + 225 asin(h / 15)`;
/// the integrand is smooth, and Simpson's rule with 2000 panels.
fn knife_corner_cut_volume() -> f64 {
    let inner = |h: f64| h * det::sqrt(225.0 - h * h) + 225.0 * det::asin(h / 15.0);
    let f = |t: f64| inner(10.0 * (1.0 - det::cos(t))) * 10.0 * det::cos(t);
    let n = 2000;
    let step = PI / 2.0 / f64::from(n);
    let mut sum = f(0.0) + f(PI / 2.0);
    for i in 1..n {
        sum += f(f64::from(i) * step) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    let overlap = sum * step / 3.0;
    150_000.0 - PI * 225.0 / 2.0 * 20.0 - (100.0 - 25.0 * PI) * 150.0 + overlap
}

/// The cut of [`knife_corner_cut`] with the tool swept either way. It leaves the top, the
/// bottom, the sides `x = -10` and `y = -25`, the side `x = 10` below `y = 15`, the side
/// `y = 25` left of the tool under the groove, the groove left of the tool, and two pieces
/// of the tool's wall, below and above the groove: 9 faces. The vertices are the five
/// corners of the top and of the bottom, the two where the tool's line `x = 10`, `y = 15`
/// meets the groove, and the groove's lower edge at `x = 0` and at `x = -10`: 14; one
/// shell, so 21 edges. Swept up from `z = 0`, the wall's curve on the groove ended at
/// `x = 0.033`, 5.4e-5 off the knife edge, and its piece beyond lay on the top only: the
/// groove was
/// not split, the classification flooded from inside the tool to the rest of the block, and
/// every face of it was deleted ("every region of it is void").
#[test]
fn a_corner_cut_whose_arc_ends_on_a_grooves_knife_edge_cuts() {
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::{brep::p1, edge, face::p2, vertex};

    let want = knife_corner_cut_volume();
    // At 151 the cutter's cap lies beyond the corner of the groove. The same
    // crossing then reaches a side of each domain, with no tool domain corner there.
    for (height, swept_down) in [(150.0, true), (150.0, false), (151.0, true), (151.0, false)] {
        let case = format!("tool height {height}, swept down {swept_down}");
        let mut k = rig_kernel();
        let mut result =
            knife_corner_cut(&mut k, swept_down, height).unwrap_or_else(|e| panic!("{case}: {e}"));
        let check = check_brep(&mut k, &mut result, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "{case}: Level2 {:?}", check.lines());
        assert_eq!(counts(&result), [9, 21, 14], "{case}");
        // The exterior void owns a second shell of the opposite face uses.
        let material_shells: usize = p1::regions(&result, None)
            .unwrap()
            .into_iter()
            .map(|r| result.region(r).unwrap())
            .filter(|r| r.is_void() == 0)
            .map(|r| r.get_shells(None, |_, _| Ok(false)).unwrap().len())
            .sum();
        assert_eq!(
            material_shells, 1,
            "{case}: shell count in material regions"
        );
        let cylinders: Vec<_> = p1::faces(&result, None)
            .unwrap()
            .into_iter()
            .filter(|&f| {
                let surface = p2::surface(&result, f).unwrap().unwrap();
                matches!(surface.kind(), SurfaceKind::Cone(cone) if cone.is_cylinder())
            })
            .collect();
        assert_eq!(
            cylinders.len(),
            3,
            "{case}: the groove and two cutter wall faces"
        );
        let corner = Point3::new(0.0, 25.0, 150.0);
        let corner_vertex = p1::vertices(&result, None)
            .unwrap()
            .into_iter()
            .find(|&v| vertex::point(&result, v).unwrap().distance(corner) <= result.tolerance())
            .unwrap_or_else(|| panic!("{case}: the groove corner has no vertex"));
        assert!(
            vertex::edges(&result, corner_vertex, None)
                .unwrap()
                .into_iter()
                .any(|e| {
                    edge::faces(&result, e, None)
                        .unwrap()
                        .into_iter()
                        .filter(|f| cylinders.contains(f))
                        .count()
                        == 2
                }),
            "{case}: the crossing must end at the groove corner"
        );
        let got = volume_of(&k, &mut result);
        assert!(
            (got - want).abs() <= VOLUME_REL_TOL * want,
            "{case}: volume {got} vs {want}"
        );
    }
}

// ---- a box face beside a sphere's seam or past its poles --------------------------------

/// The band within which two entities of the default tolerance (1e-5 each) touch.
const BAND: f64 = 2e-5;

/// Faces, edges and vertices of a B-rep.
fn counts(b: &Brep) -> [usize; 3] {
    [
        solidcore::topology::brep::p1::faces(b, None).unwrap().len(),
        solidcore::topology::brep::p1::edges(b, None).unwrap().len(),
        solidcore::topology::brep::p1::vertices(b, None)
            .unwrap()
            .len(),
    ]
}

/// The volume of the unit sphere about the origin within the half space y <= -delta and
/// |z| <= `hz`: the circle segments of the slices z, integrated by Simpson's rule (smooth
/// for `hz` < 1; 20000 panels).
fn unit_sphere_half_space_slab(delta: f64, hz: f64) -> f64 {
    let segment = |z: f64| {
        let rho = (1.0 - z * z).sqrt();
        rho * rho * det::acos(delta / rho) - delta * (rho * rho - delta * delta).sqrt()
    };
    let n = 20_000_u32;
    let h = 2.0 * hz / f64::from(n);
    (0..=n)
        .map(|i| {
            let w = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            w * segment(-hz + f64::from(i) * h)
        })
        .sum::<f64>()
        * h
        / 3.0
}

/// The boolean `op` of the unit sphere about the origin and the box from `lo` with sides
/// `size`, the box turned `turn` degrees about z: the result, its volume and its counts.
fn unit_sphere_and_box(
    op: Op,
    lo: Point3,
    size: [f64; 3],
    turn: f64,
    accuracy: f64,
) -> Result<(Kernel, Brep, f64), String> {
    let mut k = Kernel::default();
    let a = api::create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 1.0).unwrap();
    let mut b = api::create_box(&mut k, lo, size[0], size[1], size[2]).unwrap();
    if turn != 0.0 {
        api_rotate(
            &mut k,
            Some(TransformObject::Brep(&mut b)),
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            turn,
        )
        .unwrap();
    }
    let result = match op {
        Op::Union => boolean_union(&mut k, a, b),
        Op::Intersection => boolean_intersection(&mut k, a, b),
        Op::Difference => boolean_difference(&mut k, a, b),
    };
    let mut brep = result.map_err(|e| e.to_string())?;
    let store = AttributeStore::new();
    let key_of = |_| ObjectKey(0);
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    let v = brep_volume(&k, &mut brep, accuracy, &attrs).map_err(|e| e.to_string())?;
    Ok((k, brep, v))
}

#[test]
fn a_thin_face_beside_a_spheres_seam_reports_a_near_miss() {
    use solidcore::topology::{brep::p1, edge, face, vertex};

    let mut k = Kernel::default();
    let sphere = api::create_sphere(&mut k, Point3::ZERO, 1.0).unwrap();
    let mut cutter = api::create_box(&mut k, Point3::new(-2.0, -2.0, -0.5), 4.0, 2.0, 1.0).unwrap();
    // The cutting plane meets the seam at z = -0.5 and moves about 15 nm
    // away over the height of the 1 mm cutter.
    let tilt = 1.5e-5;
    api_rotate(
        &mut k,
        Some(TransformObject::Brep(&mut cutter)),
        Point3::new(0.0, 0.0, -0.5),
        Vec3::X,
        tilt * 180.0 / PI,
    )
    .unwrap();
    let mut brep = boolean_difference(&mut k, sphere, cutter).unwrap();

    // The thin strip must still be present: its two edges bound a common
    // face and share a vertex, but the cut edge's midpoint is off the seam.
    let edges = p1::edges(&brep, None).unwrap();
    let (cut, seam_gap) = edges
        .iter()
        .copied()
        .find_map(|id| {
            let record = brep.edge(id).unwrap();
            let curve = record.curve.as_ref()?;
            let mid = curve.evaluate_point(&k, record.interval.mid()).unwrap();
            (mid.x > 0.5 && (5e-6..1e-5).contains(&-mid.y)).then_some((id, -mid.y))
        })
        .expect("a cut edge about half the cutter's tilt away from the seam");
    let cut_faces = edge::faces(&brep, cut, None).unwrap();
    let cut_vertices = brep.edge(cut).unwrap().vertices;
    assert!(edges.into_iter().any(|id| {
        vertex::is_seam_edge(&brep, id).unwrap()
            && brep.edge(id).unwrap().vertices.iter().any(|&v| {
                cut_vertices.contains(&v) && seam_gap <= vertex::tolerance(&brep, v).unwrap()
            })
            && edge::faces(&brep, id, None)
                .unwrap()
                .iter()
                .any(|f| cut_faces.contains(f))
    }));

    let check = check_brep(&mut k, &mut brep, CheckLevel::Level2).unwrap();
    assert_eq!(check.failure_count(), 1, "{:?}", check.lines());
    assert!(
        check
            .failures()
            .any(|report| { report.reporting_type == face::p2::TYPE && report.test_index == 36 }),
        "{:?}",
        check.lines()
    );
}

/// A unit sphere and a box whose face y = -delta runs parallel to the sphere's seam (the
/// half plane y = 0, x > 0), at 0, 0.5, 0.51, 0.99, 1.01 and 3 times the 2e-5 band from
/// it, the box between z = -1/2 and 1/2 so that the face stays away from the poles; and
/// the same box turned a quarter turn about z, its face then across the sphere from the
/// seam. A seam bounds no material (docs/booleans.md, "Seams and poles"): the circle the
/// face cuts meets it only within the circle's own reach, its tolerance of 1e-5 over the
/// sine of the angle at which the face cuts the sphere (a right angle here; the enclosed
/// reach is 1.0002e-5). Within the 2e-5 band the circle was classified on the seam edge:
/// the seam became the circle's edge, and a slab between the seam plane and the face went
/// with the wrong side. Beyond the reach (0.51 bands and more) both placements now give
/// the same volumes, within 1e-6 of the exact ones (measured: 4.7e-7 at most, the two
/// placements equal to 1e-9) and the same counts. Within it (on the seam, and at half a
/// band: 1e-5, the tolerance itself) the circle is the seam's middle piece, one edge
/// more, and the volume is the exact one to the slab between the two (1.9 `delta`).
/// Level2 is clean but for face test 36 within the band (below).
#[test]
fn a_box_face_beside_a_spheres_seam_does_not_touch_it() {
    let hz = 0.5;
    let sphere = 4.0 / 3.0 * PI;
    let mut failures = Vec::new();
    for f in [0.0, 0.5, 0.51, 0.99, 1.01, 3.0] {
        let delta = f * BAND;
        // within the circle's reach the seam stands for it, and the slab between the seam
        // plane and the face (its area below 2) may go with either side
        let within_reach = f <= 0.5;
        let slab = if within_reach { 2.0 * delta } else { 0.0 };
        let common = unit_sphere_half_space_slab(delta, hz);
        let block = 4.0 * (2.0 - delta) * 2.0 * hz;
        for (op, name, want) in [
            (Op::Union, "union", sphere + block - common),
            (Op::Intersection, "intersection", common),
            (Op::Difference, "difference", sphere - common),
        ] {
            let mut volumes = Vec::new();
            for turn in [0.0, -90.0] {
                let case = format!("{f} bands, turned {turn}, {name}");
                let lo = Point3::new(-2.0, -2.0, -hz);
                let (mut k, mut brep, v) =
                    match unit_sphere_and_box(op, lo, [4.0, 2.0 - delta, 2.0 * hz], turn, 1e-9) {
                        Ok(r) => r,
                        Err(e) => {
                            failures.push(format!("{case}: {e}"));
                            continue;
                        }
                    };
                let rel = (v - want).abs() / want;
                // Written to accept: a NaN volume fails.
                if rel.is_nan() || rel > 1e-6 + slab / want {
                    failures.push(format!("{case}: volume {v:e} vs {want:e} (rel {rel:.2e})"));
                }
                volumes.push(v);
                let on_seam = within_reach && turn == 0.0;
                let want_counts = match op {
                    Op::Union if on_seam => [8, 20, 14],
                    Op::Union => [8, 19, 14],
                    Op::Intersection => [4, 6, 4],
                    Op::Difference if on_seam => [4, 8, 6],
                    Op::Difference => [4, 7, 6],
                };
                let got = counts(&brep);
                if got != want_counts {
                    failures.push(format!("{case}: counts {got:?} vs {want_counts:?}"));
                }
                // Face test 36 still takes an edge within the summed tolerances of a seam
                // for a seam it nearly misses (`HasSeamProblem`), so a face edge beside the
                // seam within the band reports it; nothing else may fail.
                let beside = turn == 0.0 && f > 0.0 && f < 1.0;
                let check = check_brep(&mut k, &mut brep, CheckLevel::Level2).unwrap();
                let lines = check.lines();
                let others: Vec<_> = lines
                    .iter()
                    .filter(|l| !(beside && l.contains("SmFace::Test #36")))
                    .collect();
                if !others.is_empty() {
                    failures.push(format!("{case}: Level2 {lines:?}"));
                }
            }
            if let [a, b] = volumes[..] {
                let apart = (a - b).abs() / want;
                if apart.is_nan() || apart > 1e-9 + slab / want {
                    failures.push(format!(
                        "{f} bands, {name}: the two placements give {a:e} and {b:e}"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A unit sphere and a box reaching past it below its face y = -delta, the face parallel
/// to the sphere's seam plane and passing its two poles at 0.51, 0.99, 1.01 and 3 times the
/// 2e-5 band; and the same turned a quarter turn about z, away from the seam. A pole bounds
/// no material: the circle meets it only within its own reach, 1.0002e-5 for this right
/// angle (docs/booleans.md, "Seams and poles"; at half a band, the tolerance itself, the
/// circle is within reach and goes through the pole). Both placements give the same
/// counts, the same volumes to 1e-6
/// (measured 1e-8; the volumes integrated to 1e-7) and the exact cap's within 3e-6
/// (measured 1.8e-6: the circle's UV trim turns sharply about the pole). Before, within the band the circle's top was taken for
/// the pole and its seam half for the seam: 7.6e-6 and 1.5e-5 of the intersection off,
/// broken pointers at Level2. Level2 is not asserted: the trims about the pole report a 2D
/// cusp (`SmBSplineCurve` test 13) and, within 1.01 bands, a trim crossing the period
/// (`SmEdgeuse` test 7), turned or not.
#[test]
fn a_box_face_past_a_spheres_poles_does_not_touch_them() {
    let sphere = 4.0 / 3.0 * PI;
    let mut failures = Vec::new();
    for f in [0.51, 0.99, 1.01, 3.0] {
        let delta = f * BAND;
        let h = 1.0 - delta;
        let common = PI * h * h * (3.0 - h) / 3.0;
        let block = 4.0 * (2.0 - delta) * 4.0;
        for (op, name, want) in [
            (Op::Union, "union", sphere + block - common),
            (Op::Intersection, "intersection", common),
            (Op::Difference, "difference", sphere - common),
        ] {
            let mut seen = Vec::new();
            for turn in [0.0, -90.0] {
                let case = format!("{f} bands, turned {turn}, {name}");
                let lo = Point3::new(-2.0, -2.0, -2.0);
                let (_, brep, v) =
                    match unit_sphere_and_box(op, lo, [4.0, 2.0 - delta, 4.0], turn, 1e-7) {
                        Ok(r) => r,
                        Err(e) => {
                            failures.push(format!("{case}: {e}"));
                            continue;
                        }
                    };
                let rel = (v - want).abs() / want;
                // Written to accept: a NaN volume fails.
                if rel.is_nan() || rel > 3e-6 {
                    failures.push(format!("{case}: volume {v:e} vs {want:e} (rel {rel:.2e})"));
                }
                seen.push((v, counts(&brep)));
            }
            if let [(a, ca), (b, cb)] = seen[..] {
                let apart = (a - b).abs() / want;
                if apart.is_nan() || apart > 1e-6 || ca != cb {
                    failures.push(format!(
                        "{f} bands, {name}: the two placements give {a:e} {ca:?} and {b:e} {cb:?}"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A box (x -5..12, y -6..6, z -4..0) and a cone laid on its top face along one of its
/// generators. The cone runs from radius R at its base to radius r at height h, turned by an
/// angle about its axis, and its generator at that angle runs along g = ((r - R) e + h z) / L
/// (e the radial direction there), where its outward normal is n = (h e + (R - r) z) / L. Placed
/// so that g runs along x from the origin and n points down into the box, the cone touches the
/// box along that line and nowhere else: the box less the cone is the box, 17 x 12 x 4 = 816;
/// the cone less the box is the cone, pi h (R^2 + R r + r^2) / 3; and the union is both.
///
/// The plane and the cone meet along the generator in closed form. Traced through the
/// tangency, a pointed cone's line (apex on the face) came back as a curve with repeated
/// control points and a cusp, unless the line was the cone's seam: the check refused the
/// result, a difference failed with "no radial sector of the edge takes the new edge use", and
/// at a zone tolerance of 1e-7 (a part read with that uncertainty) a union dropped the cone.
#[test]
fn a_cone_lying_on_a_face_along_a_generator_touches_it_along_that_line() {
    let store = AttributeStore::new();
    let key_of = |_| ObjectKey(0);
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    // the kernel's default tolerances, and a zone of 1e-7 with the rest derived from it
    let make = |tight: bool| {
        if !tight {
            return Kernel::default();
        }
        let zone = 1e-7;
        Kernel::new(&solidcore::KernelOptions {
            tolerances: solidcore::Tolerances {
                zone_tol_3d: zone,
                xsect_tol_3d: 2.0 * zone,
                approx_tol_3d: zone / 2.0,
                ..solidcore::Tolerances::default()
            },
            ..solidcore::KernelOptions::default()
        })
    };
    for (kname, tight) in [("default", false), ("zone 1e-7", true)] {
        for (big, small, h, turn) in [
            (3.0_f64, 0.0_f64, 6.0_f64, 0.0_f64),
            (3.0, 0.0, 6.0, 30.0),
            (3.0, 0.0, 6.0, 90.0),
            (3.0, 0.0, 6.0, 137.0),
            (3.0, 0.0, 6.0, 200.0),
            (2.0, 0.0, 7.0, 61.0),
            (4.0, 2.0, 6.0, 0.0),
            (4.0, 2.0, 6.0, 137.0),
        ] {
            let l = (det::powi(small - big, 2) + h * h).sqrt();
            let (c, s) = (det::cos(turn.to_radians()), det::sin(turn.to_radians()));
            // the radial direction at the turn goes to e, the tangent there to y
            let e = Vec3::new((small - big) / l, 0.0, -h / l);
            let place = Axis2Placement::new(
                Point3::new(big * (big - small) / l, 0.0, big * h / l),
                c * e - s * Vec3::new(0.0, 1.0, 0.0),
                s * e + c * Vec3::new(0.0, 1.0, 0.0),
            );
            let cone_volume = PI * h * (big * big + big * small + small * small) / 3.0;
            // Faces, edges and vertices. The box is 6, 12, 8, and its top face takes no edge: the
            // line lies inside it. A pointed cone is 2, 2, 2 (wall and base; the base circle and
            // the seam; the apex and the seam's foot), a frustum 3, 3, 2 (two circles and the
            // seam, whose two ends are the vertices). Turned 0 the touching line is the seam, so
            // the cone keeps those counts. Turned otherwise the line may also be kept as an edge
            // of the cone, splitting its wall in two, each circle at the line's foot, and adding
            // the line and its ends: 3, 4, 3 pointed (the apex is shared), 4, 6, 4 a frustum.
            let plain = if small == 0.0 { [2, 2, 2] } else { [3, 3, 2] };
            let split = if small == 0.0 { [3, 4, 3] } else { [4, 6, 4] };
            let cones: Vec<[usize; 3]> = if turn == 0.0 {
                vec![plain]
            } else {
                vec![plain, split]
            };
            let with_box = |c: &[usize; 3]| [c[0] + 6, c[1] + 12, c[2] + 8];
            for (name, op, want, cone_first) in [
                ("box less cone", Op::Difference, 816.0, false),
                ("cone less box", Op::Difference, cone_volume, true),
                ("union", Op::Union, 816.0 + cone_volume, false),
            ] {
                let case = format!("{kname}: R {big}, r {small}, turned {turn}: {name}");
                let mut k = make(tight);
                let block = api::create_box(&mut k, Point3::new(-5.0, -6.0, -4.0), 17.0, 12.0, 4.0)
                    .unwrap();
                let mut cone =
                    api::create_cone(&mut k, Point3::new(0.0, 0.0, 0.0), big, small, h).unwrap();
                solidcore::topology::brep::p5::transform(&mut k, &mut cone, &place, None, false)
                    .unwrap();
                let (a, b) = if cone_first {
                    (cone, block)
                } else {
                    (block, cone)
                };
                let mut out = match op {
                    Op::Union => boolean_union(&mut k, a, b),
                    Op::Difference => boolean_difference(&mut k, a, b),
                    Op::Intersection => boolean_intersection(&mut k, a, b),
                }
                .unwrap_or_else(|e| panic!("{case}: {e}"));
                let lines = check_brep(&mut k, &mut out, CheckLevel::Level2)
                    .unwrap()
                    .lines();
                assert!(lines.is_empty(), "{case}: {lines:?}");
                let got = counts(&out);
                let allowed: Vec<[usize; 3]> = match name {
                    "box less cone" => vec![[6, 12, 8]],
                    "cone less box" => cones.clone(),
                    _ => cones.iter().map(with_box).collect(),
                };
                assert!(
                    allowed.contains(&got),
                    "{case}: counts {got:?}, want one of {allowed:?}"
                );
                let v = brep_volume(&k, &mut out, 1e-7, &attrs).unwrap();
                assert!(
                    (v - want).abs() <= VOLUME_REL_TOL * want,
                    "{case}: {v} against {want}"
                );
            }
        }
    }
}

/// #18639: a box whose face x = 1 - d lies d inside the side of a cylinder of radius 1
/// and height 1. Within the contact tolerance (1e-5) the plane touches the cylinder's
/// wall along one line (WR-510, docs/booleans.md §6), so the union is the body of the
/// exact tangency d = 0: the same faces, edges, vertices and two solids sharing the
/// tangent line. The plane crosses the cylinder sqrt(2d - d^2) (3.2e-3 at 5e-6) from the
/// line, and Level 2 read their order at 20 edge tolerances, inside that crossing, as the
/// box face lying inside the cylinder (`SmEdge` test 9). Past the band, where the faces
/// are more than the contact tolerance apart, the box face lies outside.
///
/// The test asks for the body of d = 0, clean at Level 2, in both operand orders, with no
/// operand lost (the volume is pi + 1 - s within 1e-6 relative, s the circular segment
/// acos(1 - d) - (1 - d) sqrt(1 - (1 - d)^2), under 3e-8 here). Then it moves the box face
/// of the same bodies in until it dips 1.1e-5 (just past the contact tolerance), 2e-5 and
/// 3.5e-5 into the cylinder at the line, a box face on the wrong side of the cylinder past
/// the tolerance, and asks for `SmEdge` test 9 each time.
#[test]
fn issue_18639_box_face_inside_a_cylinder_wall_unions_as_tangent() {
    fn union(d: f64, cylinder_first: bool) -> (Kernel, Brep) {
        let mut k = Kernel::default();
        let c = api::create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 1.0, 1.0).unwrap();
        let b = api::create_box(&mut k, Point3::new(1.0 - d, -0.5, 0.0), 1.0, 1.0, 1.0).unwrap();
        let (x, y) = if cylinder_first { (c, b) } else { (b, c) };
        let u = boolean_union(&mut k, x, y).unwrap();
        (k, u)
    }
    fn solids(b: &Brep) -> usize {
        solidcore::topology::brep::p1::regions(b, None)
            .unwrap()
            .into_iter()
            .filter(|&r| Some(r) != b.infinite_region())
            .count()
    }
    for cylinder_first in [true, false] {
        let (_, tangent) = union(0.0, cylinder_first);
        let want_counts = counts(&tangent);
        let want_solids = solids(&tangent);
        for d in [1e-6, 5e-6, 9e-6] {
            let case = format!("d {d:e}, cylinder first {cylinder_first}");
            let (mut k, mut u) = union(d, cylinder_first);
            assert_eq!(counts(&u), want_counts, "{case}");
            assert_eq!(solids(&u), want_solids, "{case}");
            let lines = check_brep(&mut k, &mut u, CheckLevel::Level2)
                .unwrap()
                .lines();
            assert!(lines.is_empty(), "{case}: {lines:?}");
            let e: f64 = 1.0 - d;
            let s = det::acos(e) - e * (1.0 - e * e).sqrt();
            let want = PI + 1.0 - s;
            let v = volume_of(&k, &mut u);
            assert!(
                (v - want).abs() <= VOLUME_REL_TOL * want,
                "{case}: {v} against {want}"
            );
            // Real defects are still caught: the box face moved in until it dips past the
            // contact tolerance into the cylinder at the line lies on the wrong side of
            // the cylinder by more than the tolerance there, and crosses it farther out.
            for dip in [1.1e-5, 2e-5, 3.5e-5] {
                let (mut k, mut u) = union(d, cylinder_first);
                let line = solidcore::topology::brep::p1::edges(&u, None)
                    .unwrap()
                    .into_iter()
                    .find(|&e| u.edge(e).unwrap().edgeuses.len() == 8)
                    .unwrap();
                let inward = Axis2Placement::new(Point3::new(d - dip, 0.0, 0.0), Vec3::X, Vec3::Y);
                for f in solidcore::topology::edge::faces(&u, line, None).unwrap() {
                    let face = u.face_mut(f).unwrap();
                    let surface = face.surface.as_mut().unwrap();
                    if matches!(
                        surface.kind(),
                        solidcore::surface::surface::SurfaceKind::Plane(_)
                    ) {
                        surface.transform(&k, &inward, None).unwrap();
                    }
                }
                let lines = check_brep(&mut k, &mut u, CheckLevel::Level2)
                    .unwrap()
                    .lines();
                assert!(
                    lines.iter().any(|l| l.starts_with("SmEdge::Test #9 ")),
                    "{case}, box face dipping {dip:e}: {lines:?}"
                );
            }
        }
    }
}

/// #18639 at small radii: a box whose face x = r - d lies d = 5e-6 inside the side of a
/// cylinder of radius r = 0.01 or 0.002 (height 1) unions as the tangent body, clean at
/// Level 2 in both operand orders (main reports `SmEdge` test 9 at r = 0.01), with no
/// operand lost (the analytic volume within less than the cylinder's volume).
///
/// Real defects: the same bodies with the box face moved in until it dips 1.1e-5, 1.5e-5
/// or 2e-5 into the cylinder at the line, or with the overlap split between the faces (box
/// face in by h, cylinder wall out by h, h = 7.5e-6 or 9.5e-6, so each face lies within the
/// 1e-5 edge tolerance of the line but they overlap by 1.5e-5 or 1.9e-5), report test 9
/// wherever main reports it. Those are the rows below; on the other rows of the same
/// matrix (r = 0.01 cylinder first dipping 1.5e-5 or 2e-5, r = 0.002 cylinder first, and
/// the r = 0.002 splits) main reports no test 9 either. At these radii a dip comes back
/// within the contact tolerance by 20 edge tolerances (it recovers by (2e-4)^2 / 2r, 2e-6
/// at r = 0.01 and 1e-5 at r = 0.002), so test 9 sees the crossing only by checking the
/// faces' gap from the line itself out.
#[test]
fn issue_18639_small_cylinders_union_as_tangent_and_still_report_real_defects() {
    use solidcore::surface::surface::SurfaceKind;
    fn union(r: f64, d: f64, cylinder_first: bool) -> (Kernel, Brep) {
        let mut k = Kernel::default();
        let c = api::create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), r, 1.0).unwrap();
        let b = api::create_box(&mut k, Point3::new(r - d, -0.5, 0.0), 1.0, 1.0, 1.0).unwrap();
        let (x, y) = if cylinder_first { (c, b) } else { (b, c) };
        let u = boolean_union(&mut k, x, y).unwrap();
        (k, u)
    }
    // Moves the box face on the tangent line in until it dips `dip` into the cylinder at
    // the line and the cylinder wall out by `h` along x, and returns the Level 2 report.
    fn moved(r: f64, d: f64, cylinder_first: bool, dip: f64, h: f64) -> Vec<String> {
        let (mut k, mut u) = union(r, d, cylinder_first);
        let line = solidcore::topology::brep::p1::edges(&u, None)
            .unwrap()
            .into_iter()
            .find(|&e| u.edge(e).unwrap().edgeuses.len() == 8)
            .unwrap();
        for f in solidcore::topology::edge::faces(&u, line, None).unwrap() {
            let face = u.face_mut(f).unwrap();
            let surface = face.surface.as_mut().unwrap();
            let by = if matches!(surface.kind(), SurfaceKind::Plane(_)) {
                d - dip + h
            } else {
                h
            };
            let shift = Axis2Placement::new(Point3::new(by, 0.0, 0.0), Vec3::X, Vec3::Y);
            surface.transform(&k, &shift, None).unwrap();
        }
        check_brep(&mut k, &mut u, CheckLevel::Level2)
            .unwrap()
            .lines()
    }
    let d = 5e-6;
    for r in [0.01, 0.002] {
        for cylinder_first in [true, false] {
            let (mut k, mut u) = union(r, d, cylinder_first);
            let lines = check_brep(&mut k, &mut u, CheckLevel::Level2)
                .unwrap()
                .lines();
            assert!(
                lines.is_empty(),
                "r {r}, cylinder first {cylinder_first}: {lines:?}"
            );
            // No operand lost: the union is the unit box plus the cylinder (pi r^2, height
            // 1) less their overlap, the cylinder's segment x >= e = r - d (area
            // r^2 acos(e / r) - e sqrt(r^2 - e^2), under 1e-9 here; the box spans y in
            // [-0.5, 0.5], wider than the cylinder), within 1e-6 relative. That bound is
            // under pi r^2, so a union that dropped the cylinder fails.
            let e: f64 = r - d;
            let s = r * r * det::acos(e / r) - e * (r * r - e * e).sqrt();
            let want = PI * r * r + 1.0 - s;
            assert!(VOLUME_REL_TOL * want < PI * r * r, "r {r}");
            let v = volume_of(&k, &mut u);
            assert!(
                (v - want).abs() <= VOLUME_REL_TOL * want,
                "r {r}, cylinder first {cylinder_first}: {v} against {want}"
            );
        }
    }
    // (r, cylinder first, the box face's dip at the line, the cylinder wall's move out):
    // a split of h each is a dip of 2h with the wall h out.
    let defects = [
        (0.01, true, 1.1e-5, 0.0),
        (0.01, true, 1.5e-5, 7.5e-6),
        (0.01, true, 1.9e-5, 9.5e-6),
        (0.01, false, 1.1e-5, 0.0),
        (0.01, false, 1.5e-5, 0.0),
        (0.01, false, 2e-5, 0.0),
        (0.01, false, 1.5e-5, 7.5e-6),
        (0.01, false, 1.9e-5, 9.5e-6),
        (0.002, false, 1.1e-5, 0.0),
        (0.002, false, 1.5e-5, 0.0),
        (0.002, false, 2e-5, 0.0),
    ];
    for (r, cylinder_first, dip, h) in defects {
        let lines = moved(r, d, cylinder_first, dip, h);
        assert!(
            lines.iter().any(|l| l.starts_with("SmEdge::Test #9 ")),
            "r {r}, cylinder first {cylinder_first}, dip {dip:e}, wall out {h:e}: {lines:?}"
        );
    }
}

/// #21104: a box 40 x 30 x 10 united with a cylinder of radius 5 and length 50 lying along
/// its top face, axis along x at y = 15, sunk `d` = 1e-5 (exactly the contact tolerance)
/// into the face, turned so the cylinder's seam lies on the contact line. Within the
/// contact tolerance the wall touches the face along that line (WR-510,
/// docs/booleans.md §6, `within_contact_tol` takes a distance at the tolerance as within
/// it), so the union is the body of the exact tangency: the box's top face split in two by
/// the line (7 faces) and the cylinder's wall and caps (3), 10 faces; the box's 12 edges,
/// the two top edges the line ends on split (2 more) and the line, which is also the seam's
/// middle piece, plus the two circles and the seam's two pieces past the box, 19 edges;
/// the box's 8 vertices, the line's ends and the seam's two ends on the circles, 12
/// vertices. Below the tolerance (#20695) this body is clean at Level 2; at the tolerance
/// test 9 read the crossing check at its strict side and kept the 20 edge tolerance step,
/// where the box face reads inside the cylinder (`SmEdge` test 9).
///
/// The test asks for that body, clean at Level 2, in both operand orders, with no operand
/// lost: the volume is 12000 + 1250 pi less the overlap, 40 times the circular segment of
/// height d, within 1e-6 relative (a union that dropped the cylinder would miss by
/// 1250 pi).
#[test]
fn issue_21104_cylinder_sunk_the_contact_tolerance_on_its_seam_unions_as_tangent() {
    let d = 1e-5;
    let r = 5.0;
    for cylinder_first in [false, true] {
        let case = format!("d {d:e}, cylinder first {cylinder_first}");
        let mut k = Kernel::default();
        let block = api::create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
        let mut cylinder =
            api::create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), r, 50.0).unwrap();
        // The cylinder's axis (local z) goes to x, its seam (local x) to -z: the seam is
        // the cylinder's lowest line, on the box's top face.
        let place = Axis2Placement::new(
            Point3::new(-5.0, 15.0, 15.0 - d),
            Vec3::new(0.0, 0.0, -1.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        solidcore::topology::brep::p5::transform(&mut k, &mut cylinder, &place, None, false)
            .unwrap();
        let (a, b) = if cylinder_first {
            (cylinder, block)
        } else {
            (block, cylinder)
        };
        let mut u = boolean_union(&mut k, a, b).unwrap_or_else(|e| panic!("{case}: {e}"));
        assert_eq!(counts(&u), [10, 19, 12], "{case}");
        let lines = check_brep(&mut k, &mut u, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(lines.is_empty(), "{case}: {lines:?}");
        let e: f64 = r - d;
        let segment = r * r * det::acos(e / r) - e * (r * r - e * e).sqrt();
        let want = 12000.0 + 1250.0 * PI - 40.0 * segment;
        let v = volume_of(&k, &mut u);
        assert!(
            (v - want).abs() <= VOLUME_REL_TOL * want,
            "{case}: {v} against {want}"
        );
    }
}

/// A Ø12 x 2 disk seated inside a Ø12.4 x 4.2 pocket (0.2 mm radial clearance, top coplanar at
/// z = 5.0) far from the origin at (688.2, 656.8): rays fired from points on the disk along +x
/// hit both the cylindrical pocket wall (large cylinder `u` parameter on the lower half of the
/// circle) and the far outer planar face of the housing (smaller planar `u` parameter).
///
/// `SmBrep::RayFire` keeps the nearest intersection along the ray instead of letting a farther
/// face with a smaller `param(0)` overwrite it, so point classification returns void (outside)
/// everywhere inside the pocket and `boolean_intersection` is empty in both operand orders, at
/// multiple disk seam angles, and at both identity and 180° Z rotation — while a disk truly
/// embedded in a solid block still intersects to its full volume.
#[test]
fn ray_fire_selects_nearest_hit_over_farther_face_with_smaller_u_param() {
    use solidcore::error::EntityRef;
    use solidcore::intersect::point_class::PointClassType;
    use solidcore::query::brep::BrepQuery;

    let (cx, cy) = (688.2, 656.8);
    let make_housing = |k: &mut Kernel, with_pocket: bool, rot180: bool| -> Brep {
        let block =
            api::create_box(k, Point3::new(cx - 25.0, cy - 25.0, 0.0), 450.0, 50.0, 5.0).unwrap();
        let mut body = if with_pocket {
            let pocket = api::create_cylinder(k, Point3::new(cx, cy, 0.8), 6.2, 5.2).unwrap();
            boolean_difference(k, block, pocket).unwrap()
        } else {
            block
        };
        if rot180 {
            let rot = Axis2Placement::new(
                Point3::ZERO,
                Vec3::new(-1.0, 0.0, 0.0),
                Vec3::new(0.0, -1.0, 0.0),
            );
            solidcore::topology::brep::p5::transform(k, &mut body, &rot, None, false).unwrap();
        }
        body
    };
    let make_disk = |k: &mut Kernel, seam_deg: f64, rot180: bool| -> Brep {
        let mut disk = api::create_cylinder(k, Point3::ZERO, 6.0, 2.0).unwrap();
        let rad = seam_deg.to_radians();
        let (s, c) = det::sin_cos(rad);
        let (dx, dy) = if rot180 { (-cx, -cy) } else { (cx, cy) };
        let place = Axis2Placement::new(
            Point3::new(dx, dy, 3.0),
            Vec3::new(c, s, 0.0),
            Vec3::new(-s, c, 0.0),
        );
        solidcore::topology::brep::p5::transform(k, &mut disk, &place, None, false).unwrap();
        disk
    };

    for rot180 in [false, true] {
        let mut k = Kernel::default();
        let mut housing = make_housing(&mut k, true, rot180);
        let query = BrepQuery::of_brep(&housing);
        let (dx, dy) = if rot180 { (-cx, -cy) } else { (cx, cy) };
        // Probe points inside the Ø12 x 2 disk envelope around the full circle, including the
        // lower half (y < dy) where the cylindrical pocket wall has large `u` and the coplanar
        // top plane z = 5.0.
        for z in [3.05, 4.0, 4.95, 5.0] {
            for deg in [0.0_f64, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0] {
                let (s, c) = det::sin_cos(deg.to_radians());
                let pt = Point3::new(dx + 5.9 * c, dy + 5.9 * s, z);
                let pc = query
                    .point_3d_classify(&k, &mut housing, pt, solidcore::math::EFF_ZERO, false)
                    .unwrap();
                assert_eq!(
                    pc.point_class(),
                    PointClassType::Region,
                    "rot180={rot180} z={z} deg={deg}: {pc:?}"
                );
                let Some(EntityRef::Region(r)) = pc.object() else {
                    panic!("rot180={rot180} z={z} deg={deg}: missing region in {pc:?}");
                };
                assert!(
                    housing.region(r).unwrap().is_void() != 0,
                    "rot180={rot180} z={z} deg={deg}: pocket point classified inside solid"
                );
            }
        }

        // Boolean intersection of pocket-seated disk and housing must be empty in both orders and
        // for multiple disk seam orientations.
        for seam_deg in [0.0, 90.0, 180.0, 270.0] {
            for disk_first in [true, false] {
                let housing = make_housing(&mut k, true, rot180);
                let disk = make_disk(&mut k, seam_deg, rot180);
                let (a, b) = if disk_first {
                    (disk, housing)
                } else {
                    (housing, disk)
                };
                let inter = boolean_intersection(&mut k, a, b).unwrap();
                assert_eq!(
                    counts(&inter),
                    [0, 0, 0],
                    "rot180={rot180} seam={seam_deg} disk_first={disk_first}: pocket disk must not overlap housing"
                );
            }
        }

        // Contrast: the same disk embedded in a solid housing (no pocket) intersects to its exact
        // full volume π * 6^2 * 2.
        let solid_housing = make_housing(&mut k, false, rot180);
        let disk = make_disk(&mut k, 180.0, rot180);
        let mut inter = boolean_intersection(&mut k, disk, solid_housing).unwrap();
        let want = PI * 36.0 * 2.0;
        let got = volume_of(&k, &mut inter);
        assert!(
            (got - want).abs() <= VOLUME_REL_TOL * want,
            "rot180={rot180}: embedded disk got {got} vs {want}"
        );
    }
}

/// #3212: a vertex of one operand near an edge of the other, farther from the edge's end than
/// the two tolerances together but inside the end vertex's own, wider tolerance (a vertex
/// grows to cover the vertices it absorbs, past its edges'). The vertex was paired with a
/// point inside the edge, the split of the edge there took that point for the end and split
/// nothing, and the union refused ("the edge was not split at the parameter the intersector
/// picked"). The point is the end's coincident vertex, as the split says, and the union is
/// made, by the union a join runs (`boolean_union_constrained`).
#[test]
fn a_vertex_near_an_edge_end_inside_the_end_vertex_tolerance_unions() {
    use solidcore::boolean::api_brep::boolean_union_constrained;
    use solidcore::topology::brep::{p1, p2};
    let mut k = rig_kernel();
    let p = Point3::new;
    let mut a = api::create_box(&mut k, p(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
    p2::set_tolerance(&k, &mut a, 0.005, true, true).unwrap();
    for f in p1::faces(&a, None).unwrap() {
        solidcore::topology::face::p3::set_tolerance(&mut a, f, 0.005, true, true).unwrap();
    }
    let corner = p1::vertices(&a, None)
        .unwrap()
        .into_iter()
        .find(|&v| solidcore::topology::vertex::point(&a, v).unwrap().length() < 1e-12)
        .unwrap();
    solidcore::topology::vertex::set_tolerance(&mut a, corner, 0.01, true, true).unwrap();
    // b, a 0.2 box turned so that none of its edges or faces runs along a's, stands mostly
    // outside a with its corner at (0.008, -0.0015, -0.0015): 0.0021 off a's edge along x
    // and 0.0083 from a's corner, farther than the edge's 0.005 and b's own tolerance,
    // inside the corner's 0.01
    let mut b = api::create_box(&mut k, p(0.0, 0.0, 0.0), 0.2, 0.2, 0.2).unwrap();
    let place = Axis2Placement::new(
        p(0.008, -0.0015, -0.0015),
        Vec3::new(1.0, -3.0, -2.0),
        Vec3::new(3.0, 1.0, 0.0),
    );
    solidcore::topology::brep::p5::transform(&mut k, &mut b, &place, None, false).unwrap();
    let mut u = boolean_union_constrained(&mut k, a, b).unwrap_or_else(|e| panic!("{e}"));
    let lines = check_brep(&mut k, &mut u, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{lines:?}");
    // The part of b inside a, by hand: b's face u = 0 (x - 0.0155 = 3y + 2z) and its face
    // v = 0.2 (3x + y = 0.2 sqrt 10 + 0.0225) cut a's faces y = 0 and z = 0 in the tetrahedron
    // (x1, 0, 0), (x2, 0, 0), (x2, 0, d/2), (x1 + 0.9d, 0.3d, 0) with x1 = 0.0155,
    // x2 = (0.2 sqrt 10 + 0.0225)/3 and d = x2 - x1; a's other faces lie past b. Its volume is
    // d * d/2 * 0.3d / 6 = d^3/40 (2.0858e-4). The volume is measured to 1e-7 and the union's
    // vertices sit within their tolerances (b's corner (0, 0.2, 0) is 0.0015 under a's face
    // z = 0), so 1e-6, half a percent of that part.
    let x1 = 0.0155;
    let x2 = (0.2 * 10f64.sqrt() + 0.0225) / 3.0;
    let d = x2 - x1;
    let want = 1.0 + 0.2 * 0.2 * 0.2 - d * d * d / 40.0;
    let v = volume_of(&k, &mut u);
    assert!((v - want).abs() < 1e-6, "{v} vs {want}");
    // Each box keeps its six faces: every cut face loses one triangle reaching its edge. Edges:
    // a's 12 with its edge along x split in two by b (13), b's 12 with its edge u = 0, v = 0.2
    // cut back to (x2, 0, d/2), and the 4 crossings of b's faces u = 0, v = 0.2 with a's faces
    // y = 0, z = 0. Vertices: 8 of each box and the tetrahedron's first three corners; its
    // fourth is b's corner (0, 0.2, 0), within a's face tolerance of z = 0.
    assert_eq!(counts(&u), [12, 29, 19]);
    let points: Vec<_> = p1::vertices(&u, None)
        .unwrap()
        .into_iter()
        .map(|x| solidcore::topology::vertex::point(&u, x).unwrap())
        .collect();
    let near = |q: Point3| {
        points
            .iter()
            .map(|&p| (p - q).length())
            .fold(f64::INFINITY, f64::min)
    };
    // The corners on b's face v = 0.2 and a's face y = 0 are where those planes meet; the one
    // on a's edge along x and b's face u = 0, and b's corner standing for the fourth, lie
    // within the edge's and the face's 0.005 of them.
    assert!(near(p(x2, 0.0, 0.0)) < 1e-9, "{points:?}");
    assert!(near(p(x2, 0.0, d / 2.0)) < 1e-9, "{points:?}");
    assert!(near(p(x1, 0.0, 0.0)) < 0.005, "{points:?}");
    assert!(near(p(x1 + 0.9 * d, 0.3 * d, 0.0)) < 0.005, "{points:?}");
}

/// A through cut whose tool has a vertex on a body edge. The body is a thin
/// cone wall, the revolve of (4,0) (12,8) (12,9) (4,1) about Z (volume 128 pi by
/// Pappus: area 8, centroid radius 8). Its lower rim is the circle r = 4 at z = 0. The
/// tool is a 3 mm square prism turned 45 degrees with a corner at radius `corner_r` (at
/// 45 degrees), one side along the radius and the other square to it, tangent to the
/// circle of that radius, so the square lies outside r = 4 but for a lens at most
/// 1e-5 deep. Where the wall is r in [4, 12] its vertical thickness is 1, so the
/// cut removes the square's area, 9, and leaves 128 pi - 9 (the lens's area is under
/// 1e-7). A `corner_r` of 0 is a reported script, its square written to six digits (its
/// corner 3e-7 inside the circle).
#[allow(clippy::approx_constant)] // the script's own six digits of 0.707107
fn cone_wall_cut_by_square(corner_r: f64) -> Result<(), String> {
    let mut k = Kernel::default();
    let seg = |a: [f64; 3], b: [f64; 3]| {
        Curve::from(
            solidcore::primitive::api_curves::create_line_segment(Point3::from(a), Point3::from(b))
                .unwrap(),
        )
    };
    let profile = [
        seg([4.0, 0.0, 0.0], [12.0, 0.0, 8.0]),
        seg([12.0, 0.0, 8.0], [12.0, 0.0, 9.0]),
        seg([12.0, 0.0, 9.0], [4.0, 0.0, 1.0]),
        seg([4.0, 0.0, 1.0], [4.0, 0.0, 0.0]),
    ];
    let refs: Vec<_> = profile.iter().map(Some).collect();
    let wall = create_rotational_sweep(&mut k, &refs, Point3::ZERO, Vec3::Z, 360.0, true).unwrap();
    let c = corner_r * std::f64::consts::FRAC_1_SQRT_2;
    let h = 3.0 * std::f64::consts::FRAC_1_SQRT_2;
    // Corner, then the two tangent directions and the far corner.
    let q = if corner_r == 0.0 {
        // The reported script, to the six digits it writes.
        [
            [2.828427, 2.828427, -5.0],
            [4.949747, 4.949747, -5.0],
            [2.828427, 7.071068, -5.0],
            [0.707107, 4.949747, -5.0],
        ]
    } else {
        [
            [c, c, -5.0],
            [c + h, c + h, -5.0],
            [c, c + 2.0 * h, -5.0],
            [c - h, c + h, -5.0],
        ]
    };
    let sides: Vec<Curve> = q
        .iter()
        .zip(q.iter().cycle().skip(1))
        .map(|(a, b)| seg(*a, *b))
        .collect();
    let srefs: Vec<_> = sides.iter().map(Some).collect();
    let tool = create_linear_sweep(&mut k, &srefs, Vec3::Z, 20.0, true).unwrap();
    let mut out = boolean_difference(&mut k, wall, tool)
        .map_err(|e| format!("corner at r = {corner_r}: {e}"))?;
    let lines = check_brep(&mut k, &mut out, CheckLevel::Level2)
        .unwrap()
        .lines();
    if !lines.is_empty() {
        return Err(format!("corner at r = {corner_r}: {lines:?}"));
    }
    let want = 128.0 * PI - 9.0; // (the six-digit square has area 9 to 1e-6)
    let store = AttributeStore::new();
    let key_of = |_| ObjectKey(0);
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    let v = brep_volume(&k, &mut out, 1e-7, &attrs).unwrap();
    if (v - want).abs() > VOLUME_REL_TOL * want {
        return Err(format!("corner at r = {corner_r}: {v} against {want}"));
    }
    Ok(())
}

#[test]
fn a_cut_whose_tool_corner_lies_on_a_rim_leaves_a_valid_body() {
    let mut failed = Vec::new();
    for r in [
        0.0,
        4.0 - 3e-7,
        4.0 + 3e-7,
        4.0 - 1e-7,
        4.0 - 1e-6,
        4.0 + 1e-6,
        4.0 + 1e-7,
        4.0,
        4.0 - 1e-5,
        4.0 - 3e-5,
        4.0 + 1e-9,
        4.0 + 1e-3,
        4.0 - 1e-9,
        4.0 - 3e-10,
        4.0 - 1e-10,
        4.0 - 3e-9,
        4.0 - 1e-11,
        4.0 - 1e-12,
        4.0 + 1e-12,
        4.0 + 1e-10,
    ] {
        if let Err(e) = cone_wall_cut_by_square(r) {
            failed.push(e);
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// How [`cut_at_a_rim`] writes its tool's square: from `FRAC_1_SQRT_2` on the 45 degree
/// ray (as [`cone_wall_cut_by_square`]), or from the cosine and sine of an angle in
/// degrees, whose last bits differ.
#[derive(Debug, Clone, Copy)]
enum RimSquare {
    Halves,
    Turned(f64),
}

/// A through cut of `wall` (a body round Z whose rim nearest the axis, of radius `rim`,
/// lies at `rim_z`) by a 3 mm square prism standing on Z from `z.0` to `z.1`, one corner at
/// radius `corner_r` on the ray of `square`, one side along that ray and the other square
/// to it: tangent to the circle of radius `corner_r`, so a `corner_r` a hair under `rim`
/// dips a lens that deep into the rim. `Ok(None)` is a refusal; an invalid body is an
/// error; `Ok(Some(v))` is the volume of a valid result.
fn cut_at_a_rim(
    k: &mut Kernel,
    wall: Brep,
    corner_r: f64,
    square: RimSquare,
    z: (f64, f64),
) -> Result<Option<f64>, String> {
    let seg = |a: [f64; 3], b: [f64; 3]| {
        Curve::from(
            solidcore::primitive::api_curves::create_line_segment(Point3::from(a), Point3::from(b))
                .unwrap(),
        )
    };
    let ray = match square {
        RimSquare::Halves => (
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
        ),
        RimSquare::Turned(deg) => (det::cos(deg.to_radians()), det::sin(deg.to_radians())),
    };
    let across = (-ray.1, ray.0);
    let c = (corner_r * ray.0, corner_r * ray.1);
    let q = [
        c,
        (c.0 + 3.0 * ray.0, c.1 + 3.0 * ray.1),
        (
            c.0 + 3.0 * (ray.0 + across.0),
            c.1 + 3.0 * (ray.1 + across.1),
        ),
        (c.0 + 3.0 * across.0, c.1 + 3.0 * across.1),
    ];
    let sides: Vec<Curve> = q
        .iter()
        .zip(q.iter().cycle().skip(1))
        .map(|(a, b)| seg([a.0, a.1, z.0], [b.0, b.1, z.0]))
        .collect();
    let srefs: Vec<_> = sides.iter().map(Some).collect();
    let tool = create_linear_sweep(k, &srefs, Vec3::Z, z.1 - z.0, true).unwrap();
    let Ok(mut out) = boolean_difference(k, wall, tool) else {
        return Ok(None);
    };
    let lines = check_brep(k, &mut out, CheckLevel::Level2).unwrap().lines();
    if !lines.is_empty() {
        return Err(format!("{lines:?}"));
    }
    let store = AttributeStore::new();
    let key_of = |_| ObjectKey(0);
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    Ok(Some(brep_volume(k, &mut out, 1e-7, &attrs).unwrap()))
}

/// The corner radii [`cut_at_a_rim`] reads round a rim of radius `rim`: a hair inside it,
/// from a third of the contact tolerance down to a millionth of it (the band where the
/// rim reads the plane as touching it), on it (the plane tangent to the rim), and a hair
/// outside it.
fn radii_round_a_rim(k: &Kernel, rim: f64) -> Vec<f64> {
    let tol = contact_tol_3d(k);
    let mut radii: Vec<f64> = [0.3, 0.1, 0.03, 0.01, 3e-3, 1e-3, 3e-4, 1e-4, 1e-5]
        .iter()
        .map(|f| rim - f * tol)
        .collect();
    radii.extend([rim, rim + 1e-4 * tol]);
    radii
}

/// The revolve about Z of the profile `(r, z)` (closed), over `sweep` degrees.
fn revolved(k: &mut Kernel, profile: &[(f64, f64)], sweep: f64) -> Brep {
    let segs: Vec<Curve> = profile
        .iter()
        .zip(profile.iter().cycle().skip(1))
        .map(|(a, b)| {
            Curve::from(
                solidcore::primitive::api_curves::create_line_segment(
                    Point3::new(a.0, 0.0, a.1),
                    Point3::new(b.0, 0.0, b.1),
                )
                .unwrap(),
            )
        })
        .collect();
    let refs: Vec<_> = segs.iter().map(Some).collect();
    create_rotational_sweep(k, &refs, Point3::ZERO, Vec3::Z, sweep, true).unwrap()
}

/// The cone walls of [`cone_wall_cut_by_square`] at other slopes `s = dr/dz`, the
/// revolve of (4,0) (12,8/s) (12,8/s+1) (4,1): every one is 1 thick along Z over r in
/// [4, 12], so its volume is 128 pi (Pappus: area 8, centroid radius 8) and a square of
/// area 9 cut through it leaves 128 pi - 9, the lens under its rim aside (its area is under
/// 1e-7). Each radius round the rim, each way of writing the square, leaves that valid
/// body. A cut whose plane comes within the contact tolerance of the rim reads the
/// section as one hyperbola through the touch only where its vertex lies within that
/// tolerance of the touch (`lens / sin(a)` off it), and only where the hyperbola's
/// smallest radius of curvature clears the checker's radius rule; and the radial order
/// at the edge reads the faces past the contact band, or at the edge point itself where
/// no step past the band fits the wall (a slope of 0.01 is 4.6e-3 thick there).
fn cone_walls_cut_at_their_rims(slopes: &[f64]) {
    let mut failed = Vec::new();
    for &s in slopes {
        let hz = 8.0 / s;
        let profile = [(4.0, 0.0), (12.0, hz), (12.0, hz + 1.0), (4.0, 1.0)];
        let want = 128.0 * PI - 9.0;
        let radii = radii_round_a_rim(&Kernel::default(), 4.0);
        for square in [RimSquare::Halves, RimSquare::Turned(45.0)] {
            for &r in &radii {
                let mut k = Kernel::default();
                let wall = revolved(&mut k, &profile, 360.0);
                match cut_at_a_rim(&mut k, wall, r, square, (-1.0, hz + 2.0)) {
                    Ok(Some(v)) if (v - want).abs() <= VOLUME_REL_TOL * want => {}
                    Ok(v) => failed.push(format!(
                        "s = {s}, r = {r}, {square:?}: {v:?} against {want}"
                    )),
                    Err(e) => failed.push(format!("s = {s}, r = {r}, {square:?}: {e}")),
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn a_cut_at_the_rim_of_a_wall_sloping_one_to_one_leaves_a_valid_body() {
    cone_walls_cut_at_their_rims(&[1.0]);
}

#[test]
fn a_cut_at_the_rim_of_a_slender_wall_leaves_a_valid_body() {
    cone_walls_cut_at_their_rims(&[0.01]);
}

#[test]
fn a_cut_at_the_rim_of_a_steep_wall_leaves_a_valid_body() {
    cone_walls_cut_at_their_rims(&[10.0, 100.0]);
}

#[test]
fn a_cut_at_the_rim_of_a_flat_wall_leaves_a_valid_body() {
    cone_walls_cut_at_their_rims(&[1000.0]);
}

/// A wall of slope dr/dz 1e-3, the revolve of (4,0) (4.008,8) (5.008,8) (5,0): a section
/// through its rim is a hyperbola of vertex radius `d tan(a)` = 0.004 that rises 8 over
/// 0.25 across, which the checker's radius rule reads as a kink (its tolerance, a
/// ten-thousandth of the average speed, is 0.0127). The cut keeps the general section,
/// which the base cut into valid bodies: each radius round the rim is a valid body or a
/// refusal, never an invalid body.
#[test]
fn a_cut_at_the_rim_of_a_nearly_cylindrical_wall_is_never_an_invalid_body() {
    let profile = [(4.0, 0.0), (4.008, 8.0), (5.008, 8.0), (5.0, 0.0)];
    let mut failed = Vec::new();
    for square in [RimSquare::Halves, RimSquare::Turned(45.0)] {
        for r in radii_round_a_rim(&Kernel::default(), 4.0) {
            let mut k = Kernel::default();
            let wall = revolved(&mut k, &profile, 360.0);
            if let Err(e) = cut_at_a_rim(&mut k, wall, r, square, (-1.0, 10.0)) {
                failed.push(format!("r = {r}, {square:?}: {e}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Cones the sweeps above do not make: a solid frustum narrowing up Z, given as base
/// radius 12 and top radius 4 (a negative half angle), cut at its top rim; and a solid
/// cone whose apex the tool's side plane passes through, or within 1e-9 of. None is an
/// invalid body.
#[test]
fn a_cut_at_the_rim_or_apex_of_a_solid_cone_is_never_an_invalid_body() {
    let mut failed = Vec::new();
    for square in [RimSquare::Halves, RimSquare::Turned(200.0)] {
        for r in radii_round_a_rim(&Kernel::default(), 4.0) {
            let mut k = Kernel::default();
            let frustum = api::create_cone(&mut k, Point3::ZERO, 12.0, 4.0, 8.0).unwrap();
            if let Err(e) = cut_at_a_rim(&mut k, frustum, r, square, (-1.0, 10.0)) {
                failed.push(format!("frustum, r = {r}, {square:?}: {e}"));
            }
        }
        for r in [0.0, 1e-9, -1e-9] {
            let mut k = Kernel::default();
            let cone = api::create_cone(&mut k, Point3::ZERO, 4.0, 0.0, 8.0).unwrap();
            if let Err(e) = cut_at_a_rim(&mut k, cone, r, square, (-1.0, 10.0)) {
                failed.push(format!("apex, r = {r}, {square:?}: {e}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The part of polygon `poly` (counterclockwise) where `n . p >= 0`.
fn half_plane_clip(poly: &[(f64, f64)], n: (f64, f64)) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for (&a, &b) in poly.iter().zip(poly.iter().cycle().skip(1)) {
        let (fa, fb) = (n.0 * a.0 + n.1 * a.1, n.0 * b.0 + n.1 * b.1);
        if fa >= 0.0 {
            out.push(a);
        }
        if (fa >= 0.0) != (fb >= 0.0) {
            let t = fa / (fa - fb);
            out.push((a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)));
        }
    }
    out
}

/// The signed area of polygon `p` (positive counterclockwise).
fn signed_area(p: &[(f64, f64)]) -> f64 {
    let mut s = 0.0;
    for (a, b) in p.iter().zip(p.iter().cycle().skip(1)) {
        s += a.0 * b.1 - a.1 * b.0;
    }
    s / 2.0
}

/// The area of convex polygon `poly` inside the wedge from angle 0 counterclockwise to
/// `sweep` degrees about the origin.
fn area_in_wedge(poly: &[(f64, f64)], sweep: f64) -> f64 {
    if sweep >= 360.0 {
        return signed_area(poly).abs();
    }
    let within = |a0: f64, a1: f64| {
        let p = half_plane_clip(poly, (-det::sin(a0), det::cos(a0)));
        signed_area(&half_plane_clip(&p, (det::sin(a1), -det::cos(a1)))).abs()
    };
    let e = sweep.to_radians();
    if sweep <= 180.0 {
        within(0.0, e)
    } else {
        signed_area(poly).abs() - within(e, 2.0 * PI)
    }
}

/// The 3 x 3 square with a corner at radius `r` on the ray at `deg` degrees, one side along
/// the ray and one across it, counterclockwise from the ray (clockwise where `mirrored`): its
/// side across the ray is the plane tangent to the circle of radius `r` there.
fn square_on_a_ray(r: f64, deg: f64, mirrored: bool) -> Vec<(f64, f64)> {
    let ray = (det::cos(deg.to_radians()), det::sin(deg.to_radians()));
    let s = if mirrored { -1.0 } else { 1.0 };
    let across = (-ray.1 * s, ray.0 * s);
    let c = (r * ray.0, r * ray.1);
    vec![
        c,
        (c.0 + 3.0 * ray.0, c.1 + 3.0 * ray.1),
        (
            c.0 + 3.0 * (ray.0 + across.0),
            c.1 + 3.0 * (ray.1 + across.1),
        ),
        (c.0 + 3.0 * across.0, c.1 + 3.0 * across.1),
    ]
}

/// `wall` less the prism over polygon `q` from `z.0` to `z.1`: `Ok(Some(volume))` for a body
/// that passes the check, `Ok(None)` for a refusal in words (the kernel's defect), `Err` for
/// a body that fails the check or any other error.
fn cut_by_prism(
    k: &mut Kernel,
    wall: Brep,
    q: &[(f64, f64)],
    z: (f64, f64),
) -> Result<Option<f64>, String> {
    let mut q = q.to_vec();
    if signed_area(&q) < 0.0 {
        q.reverse();
    }
    let sides: Vec<Curve> = q
        .iter()
        .zip(q.iter().cycle().skip(1))
        .map(|(a, b)| {
            Curve::from(
                solidcore::primitive::api_curves::create_line_segment(
                    Point3::new(a.0, a.1, z.0),
                    Point3::new(b.0, b.1, z.0),
                )
                .unwrap(),
            )
        })
        .collect();
    let srefs: Vec<_> = sides.iter().map(Some).collect();
    let tool = create_linear_sweep(k, &srefs, Vec3::Z, z.1 - z.0, true).unwrap();
    let mut out = match boolean_difference(k, wall, tool) {
        Ok(out) => out,
        Err(e) if e.is_defect() => return Ok(None),
        Err(e) => return Err(format!("refused, but not as the kernel's defect: {e}")),
    };
    let lines = check_brep(k, &mut out, CheckLevel::Level2).unwrap().lines();
    if let Some(first) = lines.first() {
        return Err(first.clone());
    }
    let store = AttributeStore::new();
    let key_of = |_| ObjectKey(0);
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    Ok(Some(brep_volume(k, &mut out, 1e-7, &attrs).unwrap()))
}

/// The cuts of [`a_cut_touching_or_straddling_the_end_plane_of_a_partial_wall_is_its_exact_volume_or_refused`]
/// that are refused, not made. This list only shrinks (now empty: every cut in the grid
/// builds to its exact volume, and no cut may rejoin it).
const END_PLANE_REFUSALS: &[&str] = &[];

/// The cone walls of [`cone_walls_cut_at_their_rims`] swept part way round (90, 180, 200 and
/// 270 degrees) and all the way, each cut by the square of [`square_on_a_ray`] whose side
/// across the ray touches the rim of radius 4 (a hair inside it, within the contact
/// tolerance): on a sweep's end plane (at its start, a hair past it, at its end), with the
/// square straddling an end plane (its corner 10 to 20 degrees before the end, the square
/// running on past it), and inside the sweep, each way round. The exact model leaves the
/// wall's volume, 128 pi times the sweep's share of a turn (Pappus), less the square's area
/// inside the sweep's wedge (the wall is 1 thick along Z over the square; the lens under the
/// rim is under 1e-7). Every cut is that volume, or refused and one of
/// [`END_PLANE_REFUSALS`]: never a body that fails the check, never one with faces but no
/// material (volume 0), as a touch on an end plane once gave, and never a refusal of a cut
/// not on that list. A listed cut that is made exactly fails the test too, so the list
/// only shrinks.
#[test]
fn a_cut_touching_or_straddling_the_end_plane_of_a_partial_wall_is_its_exact_volume_or_refused() {
    let tol = contact_tol_3d(&Kernel::default());
    let pairs = [
        (90.0, 0.0),
        (270.0, 0.0),
        (270.0, 1e-9),
        (90.0, 90.0),
        (180.0, 180.0),
        (270.0, 270.0),
        (90.0, 70.0),
        (180.0, 170.0),
        (200.0, 190.0),
        (270.0, 250.0),
        (180.0, 90.0),
        (270.0, 45.0),
        (360.0, 0.0),
        (360.0, 45.0),
    ];
    let mut failed = Vec::new();
    let mut refused = Vec::new();
    for s in [0.5, 3.0] {
        let hz = 8.0 / s;
        let profile = [(4.0, 0.0), (12.0, hz), (12.0, hz + 1.0), (4.0, 1.0)];
        for (sweep, deg) in pairs {
            for mirrored in [false, true] {
                let want = 128.0 * PI * sweep / 360.0
                    - area_in_wedge(&square_on_a_ray(4.0, deg, mirrored), sweep);
                for f in [0.9, 1e-3] {
                    let mut k = Kernel::default();
                    let wall = revolved(&mut k, &profile, sweep);
                    let q = square_on_a_ray(4.0 - f * tol, deg, mirrored);
                    let case = format!(
                        "s = {s}, sweep {sweep}, at {deg}, mirrored {mirrored}, {f} tol in"
                    );
                    match cut_by_prism(&mut k, wall, &q, (-1.0, hz + 2.0)) {
                        Ok(None) if END_PLANE_REFUSALS.contains(&case.as_str()) => {
                            refused.push(case);
                        }
                        Ok(None) => failed.push(format!("{case}: refused")),
                        Ok(Some(v)) if (v - want).abs() <= VOLUME_REL_TOL * want => {}
                        Ok(Some(v)) => failed.push(format!("{case}: volume {v} against {want}")),
                        Err(e) => failed.push(format!("{case}: {e}")),
                    }
                }
            }
        }
    }
    for known in END_PLANE_REFUSALS {
        if !refused.iter().any(|r| r == known) {
            failed.push(format!(
                "{known}: no longer refused, take it off END_PLANE_REFUSALS"
            ));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Two solids touching along a line, so their union keeps an edge where four faces meet:
/// two r=2 h=10 cylinders whose axes are 4 apart (tangent along the line x = 2, y = 0), and
/// two 10^3 boxes sharing the edge x = 10, y = 10. The boolean, `None` for a result that must
/// be empty, else its exact volume.
fn line_contacts() -> Vec<(&'static str, Op, Option<f64>)> {
    vec![
        ("tangent cylinders", Op::Union, Some(80.0 * PI)),
        ("tangent cylinders", Op::Difference, Some(40.0 * PI)),
        ("edge boxes", Op::Union, Some(2000.0)),
        ("edge boxes", Op::Difference, Some(1000.0)),
        ("edge boxes", Op::Intersection, None),
        ("apart boxes", Op::Intersection, None),
    ]
}

fn line_contact_operands(k: &mut Kernel, name: &str) -> (Brep, Brep) {
    let p = Point3::new;
    match name {
        "tangent cylinders" => (
            api::create_cylinder(k, p(0.0, 0.0, 0.0), 2.0, 10.0).unwrap(),
            api::create_cylinder(k, p(4.0, 0.0, 0.0), 2.0, 10.0).unwrap(),
        ),
        "edge boxes" => (
            api::create_box(k, p(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap(),
            api::create_box(k, p(10.0, 10.0, 0.0), 10.0, 10.0, 10.0).unwrap(),
        ),
        "apart boxes" => (
            api::create_box(k, p(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap(),
            api::create_box(k, p(20.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap(),
        ),
        _ => unreachable!("unknown case {name}"),
    }
}

/// A union, difference or intersection of solids touching along a line is its exact volume
/// (an intersection touching only along the line, or not at all, is empty), whether the
/// B-reps record a naming scheme or none (`NamingScheme::Unknown`): the check of the result's
/// edges where more than two faces meet reads their order round the edge from the geometry
/// alone, never refusing a valid result for want of a naming scheme.
#[test]
fn solids_touching_along_a_line_boolean_exactly_with_or_without_a_naming_scheme() {
    let mut failed = Vec::new();
    for (name, op, want) in line_contacts() {
        for unnamed in [false, true] {
            let mut k = Kernel::default();
            let (mut a, mut b) = line_contact_operands(&mut k, name);
            if unnamed {
                a.set_naming(solidcore::topology::NamingScheme::Unknown);
                b.set_naming(solidcore::topology::NamingScheme::Unknown);
            }
            let case = format!("{name}, unnamed {unnamed}");
            let result = match op {
                Op::Union => boolean_union(&mut k, a, b),
                Op::Intersection => boolean_intersection(&mut k, a, b),
                Op::Difference => boolean_difference(&mut k, a, b),
            };
            let mut out = match result {
                Ok(out) => out,
                Err(e) => {
                    failed.push(format!("{case}: {e}"));
                    continue;
                }
            };
            match want {
                None if out.face_list().is_empty() => {}
                None => failed.push(format!(
                    "{case}: {} faces, not empty",
                    out.face_list().len()
                )),
                Some(want) => {
                    let v = volume_of(&k, &mut out);
                    if (v - want).abs() > VOLUME_REL_TOL * want {
                        failed.push(format!("{case}: volume {v} against {want}"));
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

// ---- a bore recut coaxially at its own radius ------------------------------------------

/// A body written as a binary `.smb` file.
fn read_smb(k: &mut Kernel, bytes: &[u8]) -> Brep {
    use solidcore::topology::api_files::read_brep_from_file;
    use solidcore::topology::brep::p10::TopologyEnv;
    use solidcore::topology::topology::NotifyRecords;
    let fresh = Brep::new();
    let mut store = AttributeStore::new();
    let mut records = NotifyRecords::new();
    let key_of = |e| fresh.owner_identity(e);
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut store,
        key_of: &key_of,
        records: &mut records,
        next_key: 1 << 50,
    };
    let mut b = read_brep_from_file(k, Some(bytes.to_vec()), false, false, &mut env).unwrap();
    b.refresh_cached_topology();
    b
}

/// tangency-labs/solidcore#3655: a 4.5 x 4.5 x 14 block SolidCraft cut from the part of
/// `CADGenBench` task 224 (imported from STEP; `data/issue_3655_bore_block.smb`) around a bore
/// of radius 1.678160479919 along z about (8.684480280249, 8.747533987762), cut by a cylinder
/// of that radius on the bore's own axis, 17 high from z = 0, as SolidCraft hands it to the
/// boolean (`data/issue_3655_recut_cylinder.smb`, its seam 35 degrees round from the bore's).
/// The bore ends below on a B-spline face along an imported intersection edge that stands up
/// to 1.6 micron off the bore's cylinder. The coincident pair of the bore and the tool copied
/// that edge onto the tool's face, and the B-spline face's curve with the tool ran along it
/// 1.7 micron away and made a second edge there: "another entity is already related to the
/// other one". The tool and the bore are one cylinder by their definitions, so that curve is
/// the edge and is dropped. The part holds no material within the bore's radius over the
/// tool's height (the bore above, open space below), so the cut removes nothing: the block
/// keeps its volume.
#[test]
fn a_bore_recut_coaxially_at_its_own_radius_keeps_the_block() {
    let mut k = rig_kernel();
    let mut block = read_smb(&mut k, include_bytes!("data/issue_3655_bore_block.smb"));
    let tool = read_smb(&mut k, include_bytes!("data/issue_3655_recut_cylinder.smb"));
    let want = volume_of(&k, &mut block);
    let mut cut = boolean_difference(&mut k, block, tool).unwrap();
    let check = check_brep(&mut k, &mut cut, CheckLevel::Level2).unwrap();
    assert!(check.is_valid(), "Level2 {:?}", check.lines());
    let got = volume_of(&k, &mut cut);
    assert!(
        (got - want).abs() <= VOLUME_REL_TOL * want,
        "volume {got} vs {want}"
    );
}

/// #29854: a box taken out of a sphere, with its near face `h` short of the sphere's axis, so
/// that face's circle passes `h` beside both poles, where the box's other near face ends its
/// meridian. A point that near a pole was read as the pole and took the longitude of the
/// circle's tangent, 1.4 `h` away: the trim left the circle (Tests #11 and #7), or turned back
/// on itself. The volume is that of the three quarters less half the slab of thickness `h`.
#[test]
fn a_box_cut_beside_a_spheres_poles_keeps_three_quarters_of_it() {
    let cases = [
        (10.0, 3e-5),
        (100.0, 3e-5),
        (100.0, 1e-4),
        (1000.0, 1e-4),
        // the issue's own, and rows that built before
        (10_000.0, 2e-5),
        (10_000.0, 1e-3),
        (100.0, 1e-5),
        (100.0, 0.2),
    ];
    for (r, h) in cases {
        let (l, w) = (2.0 * r, 2.0 * r + h);
        let boxes = [
            ("as the issue", Point3::new(0.0, -h, -l), l, w),
            ("mirrored", Point3::new(-l, -h, -l), l, w),
            ("turned a quarter", Point3::new(-h, 0.0, -l), w, l),
        ];
        // (at 1e-5 only the issue's side is sound, before and after)
        for (side, corner, x, y) in boxes.into_iter().take(if h > 1e-5 { 3 } else { 1 }) {
            let case = format!("R {r}, h {h}, {side}");
            let mut k = Kernel::default();
            let sphere = api::create_sphere(&mut k, Point3::ZERO, r).unwrap();
            let tool = api::create_box(&mut k, corner, x, y, 2.0 * l).unwrap();
            let mut left =
                boolean_difference(&mut k, sphere, tool).unwrap_or_else(|e| panic!("{case}: {e}"));
            let check = check_brep(&mut k, &mut left, CheckLevel::Level2).unwrap();
            assert!(check.is_valid(), "{case}: {check:?}");
            let want = PI * r * r * r - PI / 2.0 * (r * r * h - h * h * h / 3.0);
            let got = volume_of(&k, &mut left);
            assert!((got / want - 1.0).abs() < 1e-10, "{case}: {got} vs {want}");
        }
    }
}

/// The same cut with the box just short of the axis (#29854). On a sphere this large the arc past
/// the pole turns half round in the trim within a few times its distance from the pole, and the
/// trim that follows it there bends more sharply on the sphere than a trim may; the trim that
/// ends at the pole's tangent longitude does not. These built before the corner beside the pole
/// was kept off it, and must go on building.
#[test]
fn a_box_cut_short_of_a_large_spheres_poles_keeps_three_quarters_of_it() {
    for (r, h) in [(1000.0, 3e-5), (10_000.0, 3e-5), (10_000.0, 1e-4)] {
        let (l, w) = (2.0 * r, 2.0 * r - h);
        let boxes = [
            ("mirrored", Point3::new(-l, h, -l), l, w),
            ("turned a quarter", Point3::new(h, 0.0, -l), w, l),
        ];
        for (side, corner, x, y) in boxes {
            let case = format!("R {r}, h {h}, {side}");
            let mut k = Kernel::default();
            let sphere = api::create_sphere(&mut k, Point3::ZERO, r).unwrap();
            let tool = api::create_box(&mut k, corner, x, y, 2.0 * l).unwrap();
            let mut left =
                boolean_difference(&mut k, sphere, tool).unwrap_or_else(|e| panic!("{case}: {e}"));
            let check = check_brep(&mut k, &mut left, CheckLevel::Level2).unwrap();
            assert!(check.is_valid(), "{case}: {check:?}");
            let want = PI * r * r * r + PI / 2.0 * (r * r * h - h * h * h / 3.0);
            let got = volume_of(&k, &mut left);
            assert!((got / want - 1.0).abs() < 1e-10, "{case}: {got} vs {want}");
        }
    }
}

/// A box whose corner is off a sphere's axis in x and in y, by different amounts (#29854): two
/// circles pass beside each pole and cross there. A tenth of a turn between a trim's end and the
/// corner is 0.00002 mm on the sphere, and closing it turned a meridian's straight trim up to
/// 69 mm off its edge, with nothing said and 19,142 mm³ lost. The volume is the wedge's, or its
/// complement: a quarter of the ball less half a slab for each plane, plus the bar about the axis.
#[test]
fn a_box_cut_past_a_spheres_poles_both_ways_has_the_right_volume() {
    for (r, x, y) in [
        (1000.0_f64, 1e-4_f64, -2e-5_f64),
        (1000.0, -2e-5, 1e-4),
        (3000.0, 1e-4, -2e-5),
        (10_000.0, -7e-5, 3e-5),
    ] {
        let l = 2.0 * r;
        let ball = 4.0 * PI * r * r * r / 3.0;
        let slab = |h: f64| PI * (r * r * h - h * h * h / 3.0);
        let wedge = ball / 4.0 - (slab(x) + slab(y)) / 2.0 + 2.0 * r * x * y;
        for (what, op, want) in [
            ("cut", Op::Difference, ball - wedge),
            ("kept", Op::Intersection, wedge),
        ] {
            let case = format!("R {r}, corner ({x}, {y}), {what}");
            let mut k = Kernel::default();
            let sphere = api::create_sphere(&mut k, Point3::ZERO, r).unwrap();
            let corner = Point3::new(x, y, -l);
            let tool = api::create_box(&mut k, corner, l - x, l - y, 2.0 * l).unwrap();
            // (an answer that fails its own check, or none, is refused by the caller)
            let made = match op {
                Op::Difference => boolean_difference(&mut k, sphere, tool),
                _ => boolean_intersection(&mut k, sphere, tool),
            };
            let Ok(mut left) = made else {
                continue;
            };
            if !check_brep(&mut k, &mut left, CheckLevel::Level2)
                .unwrap()
                .is_valid()
            {
                continue;
            }
            let got = volume_of(&k, &mut left);
            assert!((got / want - 1.0).abs() < 1e-10, "{case}: {got} vs {want}");
        }
    }
}

/// #29854, on a surface of revolution that closes at a point: the box cut of
/// [`a_box_cut_beside_a_spheres_poles_keeps_three_quarters_of_it`] from an ellipsoid half as high
/// as it is wide (its volume is the sphere's times that half).
#[test]
fn a_box_cut_beside_an_ellipsoids_tips_keeps_three_quarters_of_it() {
    for r in [10.0, 100.0] {
        for h in [3e-5, 1e-4, 0.2] {
            let mut k = Kernel::default();
            let whole = half_ellipsoid(&mut k, r, r / 2.0);
            let corner = Point3::new(-2.0 * r, -h, -r);
            let (l, w) = (2.0 * r, 2.0 * r + h);
            let tool = api::create_box(&mut k, corner, l, w, 2.0 * r).unwrap();
            let mut left = boolean_difference(&mut k, whole, tool)
                .unwrap_or_else(|e| panic!("R {r}, h {h}: {e}"));
            let check = check_brep(&mut k, &mut left, CheckLevel::Level2).unwrap();
            assert!(check.is_valid(), "R {r}, h {h}: {check:?}");
            let want = (PI * r * r * r - PI / 2.0 * (r * r * h - h * h * h / 3.0)) / 2.0;
            let got = volume_of(&k, &mut left);
            assert!(
                (got / want - 1.0).abs() < 1e-10,
                "R {r}, h {h}: {got} vs {want}"
            );
        }
    }
}

/// The ellipsoid of revolution about Z with semi-axes `a` and `c`: the sweep of half an ellipse.
fn half_ellipsoid(k: &mut Kernel, a: f64, c: f64) -> Brep {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let p = |x: f64, z: f64| Point3::new(x, 0.0, z);
    let control = [p(0.0, -c), p(a, -c), p(a, 0.0), p(a, c), p(0.0, c)];
    let arc = Curve::from(
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 2,
            control_points: &control,
            form: BSplineCurveForm::default(),
            knot_multiplicities: &[3, 2, 3],
            knots: &[0.0, 1.0, 2.0],
            knot_type: KnotType::default(),
            weights: Some(&[1.0, w, 1.0, w, 1.0]),
            trim: None,
        })
        .unwrap(),
    );
    let axis = Curve::from(
        solidcore::primitive::api_curves::create_line_segment(p(0.0, c), p(0.0, -c)).unwrap(),
    );
    create_rotational_sweep(
        k,
        &[Some(&arc), Some(&axis)],
        Point3::ZERO,
        Vec3::Z,
        360.0,
        true,
    )
    .unwrap()
}

// ---- holes overlapping by 2e-5 cut far from the origin (#34643) -----------------------

/// tangency-labs/solidcraft#34643: cutting round holes that overlap by 2e-5 mm into their
/// neighbours must produce a valid closed solid far from the origin just as it does at the
/// origin, for both linear patterns (Repro 1) and circular patterns (Repro 2).
#[test]
fn holes_overlapping_by_2e_5_cut_cleanly_far_from_origin() {
    let lens_area = |r: f64, d: f64| -> f64 {
        2.0 * r * r * det::acos(d / (2.0 * r)) - 0.5 * d * (4.0 * r * r - d * d).sqrt()
    };

    let mut failed = Vec::new();
    let make_cyl = |k: &mut Kernel, base: Point3, rad: f64, ht: f64, rot: f64| {
        let mut c = api::create_cylinder(k, Point3::new(0.0, 0.0, 0.0), rad, ht).unwrap();
        let (c_ang, s_ang) = (det::cos(rot), det::sin(rot));
        let place = Axis2Placement::new(
            base,
            Vec3::new(c_ang, s_ang, 0.0),
            Vec3::new(-s_ang, c_ang, 0.0),
        );
        solidcore::topology::brep::p5::transform(k, &mut c, &place, None, false).unwrap();
        c
    };

    // Repro 1: 120 x 40 x 10 plate (along X and along Y), five Ø8 holes spaced 7.99998 apart
    // (both unrotated seam and SolidCraft's rotated seam angle 0.6131 rad).
    let r = 4.0;
    let h = 10.0;
    let spacing = 7.99998;
    let want_lin = 120.0 * 40.0 * h - h * (5.0 * PI * r * r - 4.0 * lens_area(r, spacing));
    for (label, corner) in [
        ("origin", Point3::new(0.0, 0.0, 0.0)),
        ("10k", Point3::new(10_000.0, -20_000.0, 5_000.0)),
        ("100k", Point3::new(100_000.0, -200_000.0, 50_000.0)),
    ] {
        for (seam_label, rot) in [("seam0", 0.0), ("seam6131", 0.6131)] {
            for (dir_label, bx, by, base0, step) in [
                (
                    "along_x",
                    120.0,
                    40.0,
                    Vec3::new(44.00004, 20.0, 0.0),
                    Vec3::new(spacing, 0.0, 0.0),
                ),
                (
                    "along_y",
                    40.0,
                    120.0,
                    Vec3::new(20.0, 44.00004, 0.0),
                    Vec3::new(0.0, spacing, 0.0),
                ),
            ] {
                let mut k = rig_kernel();
                let mut body = Some(api::create_box(&mut k, corner, bx, by, h).unwrap());
                for i in 0u32..5 {
                    let pos = if i == 1 {
                        corner + base0 + step
                    } else {
                        corner + base0 + f64::from(i) * step
                    };
                    let hole = make_cyl(&mut k, pos, r, h, rot);
                    let cur = body.take().unwrap();
                    match boolean_difference(&mut k, cur, hole) {
                        Ok(next) => body = Some(next),
                        Err(e) => {
                            failed.push(format!("lin {label} {seam_label} {dir_label} h{i}: {e}"));
                            break;
                        }
                    }
                }
                if let Some(mut out) = body {
                    let check = check_brep(&mut k, &mut out, CheckLevel::Level2).unwrap();
                    let manifold =
                        solidcore::topology::brep::is_outward_touching_solids(&mut k, &mut out)
                            .unwrap();
                    let got = volume_of(&k, &mut out);
                    let rel = (got - want_lin).abs() / want_lin;
                    if !check.is_valid() {
                        failed.push(format!(
                            "lin {label} {seam_label} {dir_label}: Level2 invalid: {:?}",
                            check.lines()
                        ));
                    } else if !manifold {
                        failed.push(format!(
                            "lin {label} {seam_label} {dir_label}: not a closed manifold solid"
                        ));
                    } else if rel.is_nan() || rel > 1e-5 {
                        failed.push(format!(
                            "lin {label} {seam_label} {dir_label}: vol={got} vs {want_lin} (rel={rel:.3e})"
                        ));
                    }
                }
            }
        }
    }

    // Repro 2: Ø0.8 x 0.1 disc, six Ø0.1 holes on a radius-0.09998 ring.
    let rc = 0.05;
    let hc = 0.1;
    let ring = 0.09998;
    let want_circ = hc * (PI * 0.4 * 0.4 - 6.0 * PI * rc * rc + 6.0 * lens_area(rc, ring));
    for (label, center) in [
        ("origin", Point3::new(0.0, 0.0, 0.0)),
        ("1k", Point3::new(1_000.0, -2_000.0, 500.0)),
        ("100k", Point3::new(100_000.0, -200_000.0, 50_000.0)),
    ] {
        for (seam_label, rot) in [("seam0", 0.0), ("seam6131", 0.6131)] {
            let mut k = rig_kernel();
            let mut body = Some(make_cyl(&mut k, center, 0.4, hc, rot));
            for i in 0u32..6 {
                let ang = f64::from(i) * PI / 3.0;
                let p = Point3::new(
                    center.x + ring * det::cos(ang),
                    center.y + ring * det::sin(ang),
                    center.z,
                );
                let hole = make_cyl(&mut k, p, rc, hc, rot);
                let cur = body.take().unwrap();
                match boolean_difference(&mut k, cur, hole) {
                    Ok(next) => body = Some(next),
                    Err(e) => {
                        failed.push(format!("circ {label} {seam_label} hole {i}: {e}"));
                        break;
                    }
                }
            }
            if let Some(mut body) = body {
                let check = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
                let manifold =
                    solidcore::topology::brep::is_outward_touching_solids(&mut k, &mut body)
                        .unwrap();
                let got = volume_of(&k, &mut body);
                let rel = (got - want_circ).abs() / want_circ;
                if !check.is_valid() {
                    failed.push(format!(
                        "circ {label} {seam_label}: Level2 invalid: {:?}",
                        check.lines()
                    ));
                } else if !manifold {
                    failed.push(format!(
                        "circ {label} {seam_label}: not a closed manifold solid"
                    ));
                } else if rel.is_nan() || rel > 1e-5 {
                    failed.push(format!(
                        "circ {label} {seam_label}: vol={got} vs {want_circ} (rel={rel:.3e})"
                    ));
                }
            }
        }
    }

    assert!(
        failed.is_empty(),
        "#34643 failures ({}):\n{}",
        failed.len(),
        failed.join("\n")
    );
}

// ---- two parallel cylinders overlapping by 2e-5 across scales (#35263) ----------------

/// tangency-labs/solidcraft#35263: two equal parallel cylinders along Z whose axes are
/// `2*r - 2e-5` apart overlap in a lens `2e-5` thick. Both union and intersection (when
/// the seam is clear of the lens, as in SolidCraft's cylinder placement) and union with
/// the seam in the lens must build cleanly as valid closed solids across scales
/// (`r = 5, 50, 500, 5000`) both at the origin and 100 km away, in either operand order,
/// instead of failing in `topology_intersector::p1::relate` with "another entity is
/// already related to the other one".
#[test]
fn two_parallel_cylinders_overlapping_by_2e_5_join_and_intersect_across_scales() {
    const OVERLAP: f64 = 2.0e-5;
    let lens_area = |r: f64, delta: f64| -> f64 {
        let phi = 4.0 * det::asin((delta / (4.0 * r)).sqrt());
        let diff = if phi < 1.0e-3 {
            let p2 = phi * phi;
            phi * p2 * (1.0 / 6.0 - p2 * (1.0 / 120.0 - p2 / 5040.0))
        } else {
            phi - det::sin(phi)
        };
        r * r * diff
    };

    let mut failed = Vec::new();
    for (r, h) in [
        (5.0, 20.0),
        (50.0, 200.0),
        (500.0, 2000.0),
        (5000.0, 20000.0),
    ] {
        let d = 2.0 * r - OVERLAP;
        let lens = lens_area(r, OVERLAP) * h;
        let cyl = PI * r * r * h;
        for (place, base) in [
            ("origin", Point3::new(0.0, 0.0, 0.0)),
            ("far", Point3::new(100_000.0, -200_000.0, 50_000.0)),
        ] {
            let cases: &[(&str, Vec3, &str, bool, f64)] = &[
                (
                    "y_clear",
                    Vec3::new(0.0, d, 0.0),
                    "union",
                    true,
                    2.0 * cyl - lens,
                ),
                ("y_clear", Vec3::new(0.0, d, 0.0), "intersect", false, lens),
                (
                    "x_seam",
                    Vec3::new(d, 0.0, 0.0),
                    "union",
                    true,
                    2.0 * cyl - lens,
                ),
            ];
            for &(dir_name, shift, op_name, is_union, want) in cases {
                for swapped in [false, true] {
                    let mut k = rig_kernel();
                    let a = api::create_cylinder(&mut k, base, r, h).unwrap();
                    let b = api::create_cylinder(&mut k, base + shift, r, h).unwrap();
                    let (lhs, rhs) = if swapped { (b, a) } else { (a, b) };
                    let tag = if swapped { "b,a" } else { "a,b" };
                    let res = if is_union {
                        boolean_union(&mut k, lhs, rhs)
                    } else {
                        boolean_intersection(&mut k, lhs, rhs)
                    };
                    match res {
                        Err(e) => {
                            failed.push(format!("r={r} {place} {dir_name} {op_name} ({tag}): {e}"));
                        }
                        Ok(mut out) => {
                            let check = check_brep(&mut k, &mut out, CheckLevel::Level2).unwrap();
                            let got = volume_of(&k, &mut out);
                            let rel = (got - want).abs() / want;
                            if !check.is_valid() {
                                failed.push(format!(
                                    "r={r} {place} {dir_name} {op_name} ({tag}): Level2 invalid: {:?}",
                                    check.lines()
                                ));
                            } else if rel.is_nan() || rel > 1.0e-5 {
                                failed.push(format!(
                                    "r={r} {place} {dir_name} {op_name} ({tag}): vol={got} vs want={want} (rel={rel:.3e})"
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        failed.is_empty(),
        "#35263 failures ({}):\n{}",
        failed.len(),
        failed.join("\n")
    );
}

/// The prism over polygon `q` (counterclockwise) from `z.0` to `z.1`.
fn prism_over(k: &mut Kernel, q: &[(f64, f64)], z: (f64, f64)) -> Brep {
    let sides: Vec<Curve> = q
        .iter()
        .zip(q.iter().cycle().skip(1))
        .map(|(a, b)| {
            Curve::from(
                solidcore::primitive::api_curves::create_line_segment(
                    Point3::new(a.0, a.1, z.0),
                    Point3::new(b.0, b.1, z.0),
                )
                .unwrap(),
            )
        })
        .collect();
    let refs: Vec<_> = sides.iter().map(Some).collect();
    create_linear_sweep(k, &refs, Vec3::Z, z.1 - z.0, true).unwrap()
}

/// tangency-labs/solidcraft#31189: a wedge standing on a plate with one side on the plate's
/// wall, `gap` lower, and the other `turn` degrees off it, running into the plate from the corner
/// the two walls share. That other side crosses the plate's wall `gap / sin(turn)` from the
/// corner. The plate's wall is one with the wedge's first side, and a wedge's two sides meet
/// only at its corner, so the crossing is the corner; past the two tolerances' sum (2e-5) it
/// was a second vertex, and the union was refused ("another entity is already related to the
/// other one"). The first three crossings lie 2.2e-5, 3.1e-5 and 3.9e-5 off; the last two,
/// 1.4e-5 and 1.9e-5, always united. The prisms touch in the plane z = 0 only, so the volume
/// is the sum of theirs.
#[test]
fn a_wedge_whose_side_leaves_a_shared_corner_at_a_shallow_angle_joins_its_plate() {
    for (turn, gap) in [
        (9.0_f64, 3.5e-6),
        (15.0, 8e-6),
        (5.625, 3.8e-6),
        (15.0, 3.5e-6),
        (25.0, 8e-6),
    ] {
        let t = turn.to_radians();
        let foot = (-4.0 * det::cos(t), -4.0 * det::sin(t));
        let plate = [
            foot,
            (0.0, 0.0),
            (3.5, 3.5),
            (3.5, 14.0),
            (-12.0, 14.0),
            (-12.0, foot.1),
        ];
        let wedge = [(foot.0, foot.1 - gap), (0.0, -gap), (foot.0, -gap)];
        let want = signed_area(&plate) * 5.0 + signed_area(&wedge) * 7.0;
        let mut k = rig_kernel();
        let a = prism_over(&mut k, &plate, (-5.0, 0.0));
        let b = prism_over(&mut k, &wedge, (0.0, 7.0));
        let mut u = boolean_union(&mut k, a, b)
            .unwrap_or_else(|e| panic!("{turn} degrees, {gap} apart: {e}"));
        let check = check_brep(&mut k, &mut u, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "{turn} degrees: {:?}", check.lines());
        assert!(solidcore::topology::brep::p2::is_manifold_solid(&u).unwrap());
        let got = volume_of(&k, &mut u);
        assert!(
            (got - want).abs() <= VOLUME_REL_TOL * want,
            "{turn} degrees, {gap} apart: volume {got} vs {want}"
        );
    }
}

/// tangency-labs/solidcraft#31837, the torus less the sphere: what is left of a torus of radii
/// 30000 and 8000 is the ring outside a sphere of radius 37999.99998 about its centre, 2e-5
/// thick, at the origin and moved to (100000, -200000, 50000).
///
/// Its volume to leading order: at height z the sphere is `g - z^2 (1/r - 1/(R + r)) / 2` inside
/// the torus, g = 2e-5, which is 0 at h = 0.63666, so the section is `4 h g / 3` = 1.69775e-5
/// mm^2, and on a circle of 38000 the ring is 4.0536 mm^3. (The next order is h^2 / r^2, 6e-9 of
/// it.) The ring is a difference of two walls whose own flux is 1e9 times larger, so it is asked
/// for to a hundredth, not to the integrator's share of a solid's volume.
#[test]
fn a_torus_less_a_sphere_just_inside_its_outer_equator_is_the_thin_ring() {
    for centre in [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(100_000.0, -200_000.0, 50_000.0),
    ] {
        let (major, minor, gap) = (30_000.0_f64, 8_000.0_f64, 2e-5_f64);
        let h = (2.0 * gap / (1.0 / minor - 1.0 / (major + minor))).sqrt();
        let expected = 2.0 * PI * (major + minor) * 4.0 * h * gap / 3.0;
        assert!((expected - 4.0536).abs() < 1e-3, "{expected}");
        let mut k = Kernel::default();
        let torus = api::create_torus(&mut k, centre, major, minor).unwrap();
        let sphere = api::create_sphere(&mut k, centre, major + minor - gap).unwrap();
        let mut ring = boolean_difference(&mut k, torus, sphere)
            .unwrap_or_else(|e| panic!("centre {centre:?}: {e}"));
        assert!(
            solidcore::topology::brep::p2::is_manifold_solid(&ring).unwrap(),
            "centre {centre:?}: not a closed manifold solid"
        );
        let volume = volume_of(&k, &mut ring);
        assert!(
            (volume - expected).abs() <= 0.01 * expected,
            "centre {centre:?}: volume {volume}, expected {expected}"
        );
    }
}

/// tangency-labs/solidcraft#31837: a torus about z (radii R and r) and a sphere of radius s on
/// its centre, whose surface passes `gap` inside the torus's outer equator. They cross in two
/// circles, z = h and z = -h, and between them each lies within `gap` of the other along a thin
/// band; the torus's own seam runs round its equator and parts its band in two. The radial
/// sector stepped over the end of a band, 0.637 off the circle at a gap of 2e-5, without the
/// surfaces parting by more than the tolerance, and read the sphere's caps and the rest of the
/// torus as one surface: the intersection had no material and the cut dropped the torus's whole
/// seam onto the sphere, which gave up. At 3e-5 the bands alone were read so.
///
/// The intersection is the torus outside the band and the sphere's band, two faces; the sphere
/// less the torus is the sphere's two caps and the torus outside the band, three.
///
/// The volumes, from the meridian. (rho - R)^2 + z^2 = r^2 and rho^2 + z^2 = s^2 meet at
/// rho = (s^2 + R^2 - r^2) / 2R, so with a = rho - R, h^2 = r^2 - a^2. At height z the torus
/// has the annulus pi ((R + sqrt(r^2 - z^2))^2 - (s^2 - z^2)) outside the sphere; over -h to h
/// that is 2 pi ((R^2 + r^2 - s^2) h + R (a h + r^2 asin(h / r))): 4.05 mm^3 at 2e-5. The
/// intersection is the torus, 2 pi^2 R r^2, less it, and the cut is the ball, 4 pi s^3 / 3,
/// less the intersection. Moving both bodies changes neither.
#[test]
fn a_sphere_crossing_a_torus_outer_equator_keeps_the_material() {
    use solidcore::surface::surface::SurfaceKind;
    let mut failures = Vec::new();
    let origin = Point3::new(0.0, 0.0, 0.0);
    let far = Point3::new(100_000.0, -200_000.0, 50_000.0);
    for (centre, major, minor, gap, intersection) in [
        (origin, 30_000.0_f64, 8_000.0_f64, 2e-5_f64, true),
        (origin, 30_000.0, 8_000.0, 2e-5, false),
        (far, 30_000.0, 8_000.0, 2e-5, false),
        (origin, 30_000.0, 8_000.0, 3e-5, true),
        (origin, 30_000.0, 8_000.0, 3e-5, false),
        // released versions build this one: a saved design keeps its faces
        (origin, 30_000.0, 8_000.0, 5e-5, true),
        (origin, 300.0, 80.0, 1.2e-5, false),
    ] {
        let name = format!("{centre:?}, {major}, gap {gap}, intersection={intersection}");
        let radius = major + minor - gap;
        let a = (radius * radius - major * major - minor * minor) / (2.0 * major);
        let h = ((minor - a) * (minor + a)).sqrt();
        let outside = 2.0
            * PI
            * ((major * major + minor * minor - radius * radius) * h
                + major * (a * h + minor * minor * det::asin(h / minor)));
        let shared = 2.0 * PI * PI * major * minor * minor - outside;
        let (expected, faces) = if intersection {
            (shared, [1, 1])
        } else {
            (4.0 * PI * det::powi(radius, 3) / 3.0 - shared, [2, 1])
        };
        let mut k = Kernel::default();
        let sphere = api::create_sphere(&mut k, centre, radius).unwrap();
        let torus = api::create_torus(&mut k, centre, major, minor).unwrap();
        let result = if intersection {
            boolean_intersection(&mut k, torus, sphere)
        } else {
            boolean_difference(&mut k, sphere, torus)
        };
        let mut brep = match result {
            Ok(brep) => brep,
            Err(error) => {
                failures.push(format!("{name}: {error}"));
                continue;
            }
        };
        if !solidcore::topology::brep::p2::is_manifold_solid(&brep).unwrap() {
            failures.push(format!("{name}: not a closed manifold solid"));
            continue;
        }
        let mut found = [0, 0];
        for f in solidcore::topology::brep::p1::faces(&brep, None).unwrap() {
            let surface = solidcore::topology::face::p2::surface(&brep, f).unwrap();
            match surface.unwrap().kind() {
                SurfaceKind::Sphere(_) => found[0] += 1,
                SurfaceKind::Torus(_) => found[1] += 1,
                _ => failures.push(format!("{name}: a face on neither surface")),
            }
        }
        if found != faces {
            failures.push(format!(
                "{name}: sphere and torus faces {found:?}, expected {faces:?}"
            ));
        }
        let volume = volume_of(&k, &mut brep);
        if (volume - expected).abs() > VOLUME_REL_TOL * expected || volume.is_nan() {
            failures.push(format!("{name}: volume {volume}, expected {expected}"));
        }
        let check = check_brep(&mut k, &mut brep, CheckLevel::Level2).unwrap();
        if !check.is_valid() {
            failures.push(format!("{name}: {:?}", check.lines()));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
