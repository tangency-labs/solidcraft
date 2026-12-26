//! The router's surface bodies made from curves (docs/design/kernel-layer.md §1): for each, the
//! router asks a registered kernel first, after solidcore's checks of the inputs
//! (`solidcraft_kernel_solidcore::checks`), and has the adapter adopt what it made; else solidcore
//! runs it.
//!
//! Extruded: [`extrude_sheet`], [`extrude_sheet_whole_curves`]. Revolved: [`revolve_sheet`],
//! [`revolve_sheet_whole_curves`], [`revolve_sheet_legacy_sides`]. Swept: [`sweep_sheet`],
//! [`sweep_sheet_with`], [`sweep_sheet_whole_curves`], [`sweep_sheet_points`],
//! [`sweep_sheet_points_with`], [`sweep_sheet_point_path_with`],
//! [`sweep_sheet_point_path_whole_curves`]. Lofted: [`loft_sheet`], [`loft_sheet_with_rails`].

use std::sync::Arc;

use solidcraft_kernel_api::record::{Plane, Seg2, Vec2, Vec3};
use solidcraft_kernel_api::{Axis2, BackendError, HeldBody, HeldKernel, JointMultiplicity, RailFit};

use crate::{Body, PathSeg, PointPath, Result, SweepOptions};
use solidcraft_kernel_solidcore as adapter;
use solidcraft_kernel_solidcore::{adopt, checks};

/// One curve of a sheet continuing another, as a caller's `one_curve` says.
type OneCurve<'a> = &'a dyn Fn(&Seg2, &Seg2) -> bool;

/// `what`, a sheet made from curves alone, made by the registered kernel the route asks first for
/// it when `check` takes the inputs, and adopted with no operands. `None` when no kernel is asked
/// or it does not take the operation: solidcore runs it then, checking the inputs itself.
fn held_sheet(
    what: &str,
    check: impl FnOnce() -> Result<()>,
    ask: impl FnOnce(&dyn HeldKernel) -> Option<std::result::Result<Arc<dyn HeldBody>, BackendError>>,
) -> Option<Result<Body>> {
    solidcraft_kernel_api::asked::active_for(what)?;
    if let Err(e) = check() {
        return Some(Err(e));
    }
    Some(crate::held_kernel::ask(what, ask)?.and_then(adopt::made_from_nothing))
}

/// The sheet extrusion a registered kernel makes of `chains` ([`held_sheet`]).
fn held_extrusion(plane: &Plane, chains: &[Vec<Seg2>], start: f64, end: f64) -> Option<Result<Body>> {
    let check = || checks::extrude_sheet(plane, chains, start, end).map(drop);
    held_sheet("extrude sheet", check, |k| k.extrude_sheet(plane, chains, start, end))
}

/// A surface extruded from chains of sketch segments on `plane` from `start` to `end` along its
/// normal ([`adapter::extrude_sheet`]).
///
/// # Errors
/// The kernel's refusal (a zero or unbounded distance, a chain with a gap).
pub fn extrude_sheet(plane: &Plane, chains: &[Vec<Seg2>], start: f64, end: f64) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Extrude);
    if let Some(made) = held_extrusion(plane, chains, start, end) {
        return made;
    }
    adapter::extrude_sheet(plane, chains, start, end)
}

/// [`extrude_sheet`] with each run of segments that `one_curve` says are pieces of one curve
/// swept into one face ([`adapter::extrude_sheet_whole_curves`]).
///
/// # Errors
/// As [`extrude_sheet`].
pub fn extrude_sheet_whole_curves(plane: &Plane, chains: &[Vec<Seg2>], start: f64, end: f64, one_curve: OneCurve<'_>) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Extrude);
    if let Some(made) = held_extrusion(plane, chains, start, end) {
        return made;
    }
    adapter::extrude_sheet_whole_curves(plane, chains, start, end, one_curve)
}

/// [`extrude_sheet_whole_curves`] preserving at least the interior knot multiplicity `joint_mult`
/// returns at each joined free-form joint ([`adapter::extrude_sheet_whole_curves_with_knots`]).
///
/// # Errors
/// As [`extrude_sheet`].
pub fn extrude_sheet_whole_curves_with_knots(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    start: f64,
    end: f64,
    joint_mult: JointMultiplicity<'_>,
) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Extrude);
    if let Some(made) = held_extrusion(plane, chains, start, end) {
        return made;
    }
    adapter::extrude_sheet_whole_curves_with_knots(plane, chains, start, end, joint_mult)
}

/// The sheet revolution a registered kernel makes of `chains` ([`held_sheet`]), its faces facing
/// the side the curves run when `faced`.
fn held_revolution(plane: &Plane, chains: &[Vec<Seg2>], axis: Axis2, start: f64, sweep: f64, faced: bool) -> Option<Result<Body>> {
    let check = || checks::revolve_sheet(plane, chains, axis.origin, axis.dir, start, sweep);
    held_sheet("revolve sheet", check, |k| k.revolve_sheet(plane, chains, axis, start, sweep, faced))
}

/// A surface turned from chains of sketch segments on `plane` about the axis through
/// `axis_origin` along `axis_dir`, from `start` round `sweep` (radians) ([`adapter::revolve_sheet`]).
///
/// # Errors
/// The kernel's refusal (a zero angle, curves crossing the axis).
pub fn revolve_sheet(plane: &Plane, chains: &[Vec<Seg2>], axis_origin: Vec2, axis_dir: Vec2, start: f64, sweep: f64) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Revolve);
    if let Some(made) = held_revolution(plane, chains, Axis2 { origin: axis_origin, dir: axis_dir }, start, sweep, true) {
        return made;
    }
    adapter::revolve_sheet(plane, chains, axis_origin, axis_dir, start, sweep)
}

/// [`revolve_sheet`] with each run of segments that `one_curve` says are pieces of one curve
/// turned into one face ([`adapter::revolve_sheet_whole_curves`]).
///
/// # Errors
/// As [`revolve_sheet`].
#[allow(clippy::too_many_arguments)]
pub fn revolve_sheet_whole_curves(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    axis_origin: Vec2,
    axis_dir: Vec2,
    start: f64,
    sweep: f64,
    one_curve: OneCurve<'_>,
) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Revolve);
    if let Some(made) = held_revolution(plane, chains, Axis2 { origin: axis_origin, dir: axis_dir }, start, sweep, true) {
        return made;
    }
    adapter::revolve_sheet_whole_curves(plane, chains, axis_origin, axis_dir, start, sweep, one_curve)
}

/// [`revolve_sheet_whole_curves`] preserving at least the interior knot multiplicity `joint_mult`
/// returns at each joined free-form joint ([`adapter::revolve_sheet_whole_curves_with_knots`]).
///
/// # Errors
/// As [`revolve_sheet`].
#[allow(clippy::too_many_arguments)]
pub fn revolve_sheet_whole_curves_with_knots(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    axis_origin: Vec2,
    axis_dir: Vec2,
    start: f64,
    sweep: f64,
    joint_mult: JointMultiplicity<'_>,
) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Revolve);
    if let Some(made) = held_revolution(plane, chains, Axis2 { origin: axis_origin, dir: axis_dir }, start, sweep, true) {
        return made;
    }
    adapter::revolve_sheet_whole_curves_with_knots(plane, chains, axis_origin, axis_dir, start, sweep, joint_mult)
}

/// [`revolve_sheet`] as designs saved before it faced its faces built it
/// ([`adapter::revolve_sheet_legacy_sides`]).
///
/// # Errors
/// As [`revolve_sheet`].
pub fn revolve_sheet_legacy_sides(plane: &Plane, chains: &[Vec<Seg2>], axis_origin: Vec2, axis_dir: Vec2, start: f64, sweep: f64) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Revolve);
    if let Some(made) = held_revolution(plane, chains, Axis2 { origin: axis_origin, dir: axis_dir }, start, sweep, false) {
        return made;
    }
    adapter::revolve_sheet_legacy_sides(plane, chains, axis_origin, axis_dir, start, sweep)
}

/// The sheet sweep a registered kernel makes of `chains` along `path` ([`held_sheet`]).
fn held_sweep(plane: &Plane, chains: &[Vec<Seg2>], path: &[PathSeg], ctl: &SweepOptions) -> Option<Result<Body>> {
    let check = || checks::sweep_sheet(plane, chains, path, ctl);
    held_sheet("sweep sheet", check, |k| k.sweep_sheet(plane, chains, &adopt::sweep_path(path), ctl))
}

/// A surface swept from chains of sketch segments on `plane` along a path that starts near them
/// ([`adapter::sweep_sheet`]).
///
/// # Errors
/// The kernel's refusal (an empty path, a chain with a gap).
pub fn sweep_sheet(plane: &Plane, chains: &[Vec<Seg2>], path: &[PathSeg]) -> Result<Body> {
    sweep_sheet_with(plane, chains, path, &SweepOptions::default())
}

/// [`sweep_sheet`] with sweep options ([`adapter::sweep_sheet_with`]).
///
/// # Errors
/// As [`sweep_sheet`], and options solidcore does not take.
pub fn sweep_sheet_with(plane: &Plane, chains: &[Vec<Seg2>], path: &[PathSeg], ctl: &SweepOptions) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Sweep);
    if let Some(made) = held_sweep(plane, chains, path, ctl) {
        return made;
    }
    adapter::sweep_sheet_with(plane, chains, path, ctl)
}

/// [`sweep_sheet_with`] with each run of segments that `one_curve` says are pieces of one curve
/// swept into one wall ([`adapter::sweep_sheet_whole_curves`]).
///
/// # Errors
/// As [`sweep_sheet_with`].
pub fn sweep_sheet_whole_curves(plane: &Plane, chains: &[Vec<Seg2>], path: &[PathSeg], ctl: &SweepOptions, one_curve: OneCurve<'_>) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Sweep);
    if let Some(made) = held_sweep(plane, chains, path, ctl) {
        return made;
    }
    adapter::sweep_sheet_whole_curves(plane, chains, path, ctl, one_curve)
}

/// [`sweep_sheet_whole_curves`] preserving at least the interior knot multiplicity `joint_mult`
/// returns at each joined free-form joint ([`adapter::sweep_sheet_whole_curves_with_knots`]).
///
/// # Errors
/// As [`sweep_sheet_with`].
pub fn sweep_sheet_whole_curves_with_knots(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    path: &[PathSeg],
    ctl: &SweepOptions,
    joint_mult: JointMultiplicity<'_>,
) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Sweep);
    if let Some(made) = held_sweep(plane, chains, path, ctl) {
        return made;
    }
    adapter::sweep_sheet_whole_curves_with_knots(plane, chains, path, ctl, joint_mult)
}

/// [`sweep_sheet_whole_curves`] along a path through 3D sketch curves.
///
/// # Errors
/// As [`sweep_sheet_with`], and a path that is not finite.
pub fn sweep_sheet_point_path_whole_curves(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    path: &PointPath,
    ctl: &SweepOptions,
    one_curve: OneCurve<'_>,
) -> Result<Body> {
    sweep_sheet_whole_curves(plane, chains, &adopt::point_path_segs(path)?, ctl, one_curve)
}

/// [`sweep_sheet_point_path_whole_curves`] preserving at least the interior knot multiplicity
/// `joint_mult` returns at each joined free-form joint.
///
/// # Errors
/// As [`sweep_sheet_with`], and a path that is not finite.
pub fn sweep_sheet_point_path_whole_curves_with_knots(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    path: &PointPath,
    ctl: &SweepOptions,
    joint_mult: JointMultiplicity<'_>,
) -> Result<Body> {
    sweep_sheet_whole_curves_with_knots(plane, chains, &adopt::point_path_segs(path)?, ctl, joint_mult)
}

/// A surface swept from chains of sketch segments on `plane` along the lines between the points
/// of a 3D polyline.
///
/// # Errors
/// As [`sweep_sheet`], and fewer than two points.
pub fn sweep_sheet_points(plane: &Plane, chains: &[Vec<Seg2>], path: &[Vec3]) -> Result<Body> {
    sweep_sheet_points_with(plane, chains, path, &SweepOptions::default())
}

/// [`sweep_sheet_points`] with sweep options.
///
/// # Errors
/// As [`sweep_sheet_points`].
pub fn sweep_sheet_points_with(plane: &Plane, chains: &[Vec<Seg2>], path: &[Vec3], ctl: &SweepOptions) -> Result<Body> {
    sweep_sheet_with(plane, chains, &adopt::polyline_path(path)?, ctl)
}

/// A surface swept from chains of sketch segments on `plane` along a path through 3D sketch
/// curves: each spline exactly, each polyline as its lines.
///
/// # Errors
/// As [`sweep_sheet_with`], and a path that is not finite.
pub fn sweep_sheet_point_path_with(plane: &Plane, chains: &[Vec<Seg2>], path: &PointPath, ctl: &SweepOptions) -> Result<Body> {
    sweep_sheet_with(plane, chains, &adopt::point_path_segs(path)?, ctl)
}

/// A surface lofted through two or more sections, each a chain of sketch segments on its plane
/// ([`adapter::loft_sheet`]).
///
/// # Errors
/// The kernel's refusal (one section, open and closed sections mixed, a chain with a gap).
pub fn loft_sheet(sections: &[(Plane, Vec<Seg2>)]) -> Result<Body> {
    loft_sheet_with_rails(sections, &[], RailFit::Scale)
}

/// [`loft_sheet`] following 1…16 guide rails, `fit` saying how they reshape the sections between
/// ([`adapter::loft_sheet_with_rails`]).
///
/// # Errors
/// As [`loft_sheet`], and rails that miss a section.
pub fn loft_sheet_with_rails(sections: &[(Plane, Vec<Seg2>)], rails: &[Vec<Vec3>], fit: RailFit) -> Result<Body> {
    let _ = crate::which(solidcraft_kernel_api::OpKind::Loft);
    if let Some(made) = held_sheet("loft sheet", || Ok(()), |k| k.loft_sheet(sections, rails, fit)) {
        return made;
    }
    adapter::loft_sheet_with_rails(sections, rails, fit)
}

#[cfg(all(test, feature = "backend-loopback"))]
mod tests {
    use super::*;
    use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};

    /// With the loopback registered, surface bodies made from curves (a line extruded, turned,
    /// swept and lofted) are made by it, held by it, with solidcore's faces and history
    /// renumbered.
    #[test]
    fn a_registered_kernel_makes_the_sheets() {
        let line = vec![Seg2::Line { a: Vec2::new(5.0, 0.0), b: Vec2::new(5.0, 10.0) }];
        let sheets = || {
            vec![
                ("extrude_sheet", extrude_sheet(&Plane::XY, std::slice::from_ref(&line), 0.0, 10.0).unwrap()),
                ("revolve_sheet", revolve_sheet(&Plane::XY, std::slice::from_ref(&line), Vec2::ZERO, Vec2::Y, 0.0, 1.5).unwrap()),
                (
                    "sweep_sheet",
                    sweep_sheet(&Plane::XY, std::slice::from_ref(&line), &[PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 10.0) }]).unwrap(),
                ),
                (
                    "loft_sheet",
                    loft_sheet(&[
                        (Plane::XY, line.clone()),
                        (
                            Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY },
                            vec![Seg2::Line { a: Vec2::new(8.0, 0.0), b: Vec2::new(8.0, 10.0) }],
                        ),
                    ])
                    .unwrap(),
                ),
                (
                    "revolve_sheet_legacy_sides",
                    revolve_sheet_legacy_sides(&Plane::XY, std::slice::from_ref(&line), Vec2::ZERO, Vec2::Y, 0.0, std::f64::consts::TAU).unwrap(),
                ),
            ]
        };
        let want = sheets();
        let got = crate::held_kernel::with(Arc::new(LoopbackKernel), sheets);
        assert_eq!(got.len(), want.len());
        for ((what, got), (_, want)) in got.iter().zip(&want) {
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the loopback holds the result");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
        }
    }

    /// A sheet input solidcore refuses is refused before the registered kernel is asked, with
    /// solidcore's words.
    #[test]
    fn a_registered_kernel_is_not_asked_for_a_sheet_solidcore_refuses() {
        let line = vec![Seg2::Line { a: Vec2::new(5.0, 0.0), b: Vec2::new(5.0, 10.0) }];
        let (held, ours) = crate::held_kernel::with(Arc::new(LoopbackKernel), || {
            (
                extrude_sheet(&Plane::XY, std::slice::from_ref(&line), 0.0, 0.0),
                adapter::extrude_sheet(&Plane::XY, std::slice::from_ref(&line), 0.0, 0.0),
            )
        });
        let (held, ours) = (held.err().map(|e| e.to_string()), ours.err().map(|e| e.to_string()));
        assert!(held.as_deref().is_some_and(|e| e.contains("extrude distance is zero")), "{held:?}");
        assert_eq!(held, ours);
    }
}
