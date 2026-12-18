//! Robustness checks on random inputs (`solidcraft-cli fuzz`, docs/robustness.md): a small
//! seeded random generator, and the boolean volume identity on random pairs of primitives
//! placed on a coarse grid, so coincident faces and tangencies come up often.

use solidcore_record::Vec3;

/// The generator, the primitives and a check's findings: kernel-api's values, so a build with no
/// kernel names them too.
pub use solidcraft_kernel_api::fuzz::{BoolCase, Rng, Shape, boolean_shapes};

use crate::{Body, BoolOp, boolean, box_solid, cylinder, measure, sphere, torus};

/// `shape` built as a body.
fn shape_body(shape: &Shape) -> crate::Result<Body> {
    let v = |p: &[f64; 3]| Vec3::new(p[0], p[1], p[2]);
    match shape {
        Shape::Box { a, b } => box_solid(v(a), v(b)),
        Shape::Cylinder { base, axis, radius, height } => cylinder(v(base), v(axis), *radius, *height),
        Shape::Sphere { center, radius } => sphere(v(center), *radius),
        Shape::Torus { center, major, minor } => torus(v(center), *major, *minor),
    }
}

fn vol(b: &Option<Body>) -> crate::Result<f64> {
    match b {
        Some(b) => Ok(measure(b)?.volume),
        None => Ok(0.0),
    }
}

/// Union, intersection and cut of two random primitives: each result is a sound solid, and
/// V(A∪B) + V(A∩B) = V(A) + V(B) and V(A−B) = V(A) − V(A∩B), within 0.2 %.
pub fn boolean_case(seed: u64) -> BoolCase {
    let (a, b) = boolean_shapes(seed);
    let mut case = BoolCase { seed, a: a.clone(), b: b.clone(), outcome: "ok".into(), detail: String::new() };
    let fail = |c: &mut BoolCase, kind: &str, d: String| {
        c.outcome = kind.into();
        c.detail = d;
    };
    let (Ok(ba), Ok(bb)) = (shape_body(&a), shape_body(&b)) else {
        fail(&mut case, "error", "a primitive could not be built".into());
        return case;
    };
    let mut res = Vec::new();
    for op in [BoolOp::Union, BoolOp::Intersect, BoolOp::Cut] {
        let result = boolean(&ba, &bb, op);
        match result {
            Ok(x) => {
                if let Some(body) = &x {
                    let bad = body.validity();
                    if !bad.is_empty() {
                        fail(&mut case, "invalid", format!("{op:?}: {}", bad.join("; ")));
                        return case;
                    }
                }
                res.push(x);
            }
            Err(e) => {
                fail(&mut case, "error", format!("{op:?}: {e}"));
                return case;
            }
        }
    }
    let v = |b: &Option<Body>| vol(b).unwrap_or(f64::NAN);
    let (va, vb) = (v(&Some(ba)), v(&Some(bb)));
    let [u, i, c] = &res[..] else { return case };
    let (vu, vi, vc) = (v(u), v(i), v(c));
    let tol = 2e-3 * (va + vb);
    let e1 = (vu + vi - va - vb).abs();
    let e2 = (vc - (va - vi)).abs();
    if !(e1 <= tol && e2 <= tol) {
        fail(&mut case, "identity", format!("A {va:.3}, B {vb:.3}, A∪B {vu:.3}, A∩B {vi:.3}, A−B {vc:.3}: off by {e1:.3} and {e2:.3}"));
    }
    case
}
