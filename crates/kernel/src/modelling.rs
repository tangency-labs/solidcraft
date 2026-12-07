//! The router's body-making operations ([`solidcraft_kernel_api::Modelling`]) whose dispatch
//! moved up from solidcore's adapter, family by family (docs/design/kernel-layer.md §1): for each,
//! the router asks a registered kernel first ([`crate::held_kernel`]) and has the adapter adopt
//! what it made (`solidcraft_kernel_solidcore::adopt`), else runs the kernel [`which`] names.
//!
//! The primitives: [`box_solid`], [`cylinder`], [`sphere`], [`torus`], [`wedge`].

use solidcraft_kernel_api::record::Vec3;
use solidcraft_kernel_api::{Modelling, OpKind, Primitive};

use crate::{Body, Result, Which, which};
use solidcraft_kernel_solidcore::adopt;
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The axis-aligned box between two opposite corners.
///
/// # Errors
/// The kernel's refusal (a box with no volume).
pub fn box_solid(a: Vec3, b: Vec3) -> Result<Body> {
    primitive(&Primitive::Box { a, b })
}

/// A cylinder standing on `base`, along `axis`, `height` long.
///
/// # Errors
/// The kernel's refusal (a zero radius or height, a zero axis).
pub fn cylinder(base: Vec3, axis: Vec3, radius: f64, height: f64) -> Result<Body> {
    primitive(&Primitive::Cylinder { base, axis, radius, height })
}

/// A sphere.
///
/// # Errors
/// The kernel's refusal (a radius not finite and positive).
pub fn sphere(center: Vec3, radius: f64) -> Result<Body> {
    primitive(&Primitive::Sphere { center, radius })
}

/// A ring torus about the z axis through `center`; needs `major > minor > 0`.
///
/// # Errors
/// The kernel's refusal (radii out of that order).
pub fn torus(center: Vec3, major: f64, minor: f64) -> Result<Body> {
    primitive(&Primitive::Torus { center, major, minor })
}

/// The wedge of the axis-aligned box `size` from `corner`. Its face at y = `size.y` spans x in
/// `top_x` and z in `top_z`, each `[low, high]` measured from `corner`; a span past the box flares
/// that face outward, and a collapsed span makes it an edge ([`Primitive::Wedge`]).
///
/// # Errors
/// The kernel's refusal (a box with no volume, spans out of order).
pub fn wedge(corner: Vec3, size: Vec3, top_x: [f64; 2], top_z: [f64; 2]) -> Result<Body> {
    primitive(&Primitive::Wedge { corner, size, top_x, top_z })
}

/// Primitive `p`: made by the registered kernel the route asks first for it and adopted as
/// solidcore names its own primitives, else by the kernel [`which`] names.
fn primitive(p: &Primitive) -> Result<Body> {
    let op = OpKind::of_primitive(p);
    if let Some(made) = crate::held_kernel::ask(op.name(), |k| k.primitive(p)) {
        return made.and_then(|made| adopt::primitive(p, made));
    }
    #[cfg(feature = "backend-occt")]
    if let Some(made) = solidcraft_kernel_solidcore::foreign::primitive(p) {
        return made;
    }
    match which(op) {
        Which::Solidcore => Solidcore.primitive(p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With no kernel registered, every routed primitive is solidcore's own.
    #[test]
    fn routed_primitives_are_solidcores() {
        let o = Vec3::new(1.0, 2.0, 3.0);
        let records = |b: Result<Body>| b.map(|b| b.record().clone());
        let same = |p: Primitive, routed: Result<Body>| assert_eq!(records(routed), records(Solidcore.primitive(&p)), "{p:?}");
        same(Primitive::Box { a: o, b: Vec3::new(4.0, 6.0, 8.0) }, box_solid(o, Vec3::new(4.0, 6.0, 8.0)));
        same(
            Primitive::Cylinder { base: o, axis: Vec3::new(0.0, 0.0, 1.0), radius: 2.0, height: 5.0 },
            cylinder(o, Vec3::new(0.0, 0.0, 1.0), 2.0, 5.0),
        );
        same(Primitive::Sphere { center: o, radius: 2.5 }, sphere(o, 2.5));
        same(Primitive::Torus { center: o, major: 5.0, minor: 1.0 }, torus(o, 5.0, 1.0));
        let (size, tx, tz) = (Vec3::new(4.0, 3.0, 2.0), [1.0, 3.0], [0.0, 2.0]);
        same(Primitive::Wedge { corner: o, size, top_x: tx, top_z: tz }, wedge(o, size, tx, tz));
        // a refusal is solidcore's, word for word
        same(Primitive::Sphere { center: o, radius: -1.0 }, sphere(o, -1.0));
    }

    /// A kernel the composition root hands the router makes the primitives it takes, adopted with
    /// the construction sources solidcore's own box gives; one it does not take is solidcore's,
    /// counted, or refused in a run that takes no fallback. Outside its scope the router is
    /// solidcore alone again.
    #[test]
    fn a_registered_kernel_makes_the_primitives_it_takes() {
        use solidcraft_kernel_api::asked::{Fallback, with_fallback};
        use solidcraft_kernel_probe::{NAME, ProbeKernel};
        let probe = || std::sync::Arc::new(ProbeKernel);
        let held_by_probe = |b: &Body| b.held_body().is_some_and(|h| h.backend().0 == NAME);
        let (o, far) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0));
        let (boxed, ball) = crate::held_kernel::with(probe(), || (box_solid(o, far).unwrap(), sphere(o, 4.0).unwrap()));
        assert!(held_by_probe(&boxed), "the probe kernel holds the box");
        let want = Solidcore.primitive(&Primitive::Box { a: o, b: far }).unwrap();
        let (got, want) = (boxed.face_sources().unwrap(), want.face_sources().unwrap());
        assert_eq!(got.len(), 6);
        assert!(got.iter().all(|s| s.is_some() && want.contains(s)), "{got:?}");
        assert!(!held_by_probe(&ball), "a sphere is solidcore's");
        let fallbacks = crate::held_kernel::fallbacks();
        assert!(fallbacks.iter().any(|(what, n)| what.contains("sphere: probe does not take it") && *n > 0), "{fallbacks:?}");
        let refused = with_fallback(Fallback::Refuse, || crate::held_kernel::with(probe(), || sphere(o, 4.0)));
        assert_eq!(refused.unwrap_err(), crate::KernelError::Refused { op: "sphere".into(), kernel: NAME.into(), why: "does not take it".into() });
        assert!(!held_by_probe(&box_solid(o, Vec3::new(1.0, 1.0, 1.0)).unwrap()));
    }

    /// With the loopback registered, its primitives carry the history and construction sources
    /// solidcore gives its own: a box whose far corner is a sum that does not come out exact
    /// (`2.4 + 4.0`, whose top face the kernel puts at 6.3999999999999995), a cylinder and a
    /// sphere. A box cut from a lid flush with its top then names its faces as solidcore's does.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_loopbacks_primitives_carry_construction_sources() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let v = Vec3::new;
        let make = || {
            let lid = box_solid(v(100.0, 0.0, 0.0), v(176.8, 89.3, 2.4)).unwrap();
            let window = box_solid(v(127.4, 84.0, 2.4), v(127.4 + 22.0, 84.0 + 6.0, 2.4 + 4.0)).unwrap();
            let cut = crate::boolean(&lid, &window, crate::BoolOp::Cut).unwrap().unwrap();
            let rod = cylinder(v(1.0, 2.0, 0.3), v(0.0, 0.6, 0.8), 1.7, 9.1).unwrap();
            let ball = sphere(v(0.1, 0.2, 0.3), 2.9).unwrap();
            [window, cut, rod, ball]
        };
        let want = make();
        let got = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), make);
        for (what, got, want) in ["box", "cut flush", "cylinder", "sphere"].into_iter().zip(&got).zip(&want).map(|((w, g), x)| (w, g, x)) {
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.face_sources(), want.face_sources(), "{what}: solidcore's construction sources");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history");
        }
        assert!(got[0].held_body().is_some_and(|b| b.backend().0 == NAME), "the loopback holds the box");
        assert!(want[0].face_sources().is_some_and(|s| s.iter().all(Option::is_some)), "solidcore names every face of its box");
    }
}
