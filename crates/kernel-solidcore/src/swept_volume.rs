//! The swept volume of a body (everything it passes through as a slide, a turn or a screw carries
//! it), built by solidcore-ops (`solidcore_ops::swept_volume`): the interface's motion handed to
//! it, its refusals made the kernel's own error.

use solidcore_ops::swept_volume::Motion;
use solidcraft_kernel_api::sweep::SolidMotion;

use crate::body::Body;
use crate::{KernelError, Result};

/// The swept volume of `b` under `motion`.
///
/// # Errors
/// [`KernelError::Invalid`] for a motion or a face solidcore refuses by name (its reason kept);
/// [`KernelError::Failed`] when the kernel cannot take the body or the build fails.
pub fn swept_volume(b: &Body, motion: &SolidMotion) -> Result<Body> {
    swept(b, motion, solidcore_ops::swept_volume::swept_volume).and_then(|s| held(&s))
}

/// [`swept_volume`] where the kernel joins it directly (`solidcore_ops`' `swept_volume_direct`):
/// refused where only a slower way round would join it.
///
/// # Errors
/// As [`swept_volume`].
pub fn swept_volume_direct(b: &Body, motion: &SolidMotion) -> Result<Body> {
    swept(b, motion, solidcore_ops::swept_volume::swept_volume_direct).and_then(|s| held(&s))
}

/// The parts of [`swept_volume`], apart (`solidcore_ops`' `swept_parts`): `b` where it starts and
/// what each of its leading faces sweeps, whether or not they join into one solid.
///
/// # Errors
/// As [`swept_volume`], but for joining the parts.
pub fn swept_parts(b: &Body, motion: &SolidMotion) -> Result<Vec<Body>> {
    swept(b, motion, solidcore_ops::swept_volume::swept_parts)?.iter().map(held).collect()
}

/// `sweep` of `b` under `motion`, its refusals made the kernel's own error.
fn swept<T>(b: &Body, motion: &SolidMotion, sweep: fn(&solidcore_ops::Body, &Motion) -> solidcore_ops::Result<T>) -> Result<T> {
    b.require_brep("swept volume")?;
    let form = b.ops_body().ok_or_else(|| KernelError::Failed("swept volume: the kernel could not take the body".into()))?;
    let (ops, _) = &*form;
    let xyz = |v: solidcore_record::Vec3| [v.x, v.y, v.z];
    let motion = match *motion {
        SolidMotion::Slide { by } => Motion::Slide { by: xyz(by) },
        SolidMotion::Turn { point, axis, angle } => Motion::Turn { point: xyz(point), axis: xyz(axis), angle },
        SolidMotion::Screw { point, axis, angle, rise } => Motion::Screw { point: xyz(point), axis: xyz(axis), angle, rise },
    };
    sweep(ops, &motion).map_err(|e| match e {
        solidcore_ops::Error::Unsupported(why) => KernelError::Invalid(why.into()),
        e => KernelError::Failed(format!("swept volume: {e}")),
    })
}

/// A swept body as the app holds it.
fn held(swept: &solidcore_ops::Body) -> Result<Body> {
    let (record, _) = swept.to_record().map_err(|e| KernelError::Failed(format!("swept volume: {e}")))?;
    Body::from_record(record)
}

/// The swept volume of `b` carried along `path` without turning (`solidcore_ops`'
/// `swept_volume_along_curve`: a ball's canal, a solid of revolution upright along a planar
/// path), each span handed over as solidcore's exact curve. solidcore certifies the path first:
/// one that bends tighter than the body or comes back within its size of itself is refused.
///
/// # Errors
/// [`KernelError::Invalid`] for a body, a path or a span solidcore refuses by name (its reason
/// kept); [`KernelError::Failed`] when the kernel cannot take the body or the build fails.
pub fn swept_volume_along(b: &Body, path: &[crate::PathSeg]) -> Result<Body> {
    b.require_brep("swept volume")?;
    let form = b.ops_body().ok_or_else(|| KernelError::Failed("swept volume: the kernel could not take the body".into()))?;
    let (ops, _) = &*form;
    let curves = path.iter().map(crate::smlib_sweeps::path_curve).collect::<Result<Vec<_>>>()?;
    let swept = solidcore_ops::swept_volume::swept_volume_along_curve(ops, &curves).map_err(|e| match e {
        solidcore_ops::Error::Unsupported(why) => KernelError::Invalid(why.into()),
        solidcore_ops::Error::Argument => {
            KernelError::Invalid("swept volume along a path: an empty path, or one whose start gives no direction".into())
        }
        e => KernelError::Failed(format!("swept volume: {e}")),
    })?;
    let (record, _) = swept.to_record().map_err(|e| KernelError::Failed(format!("swept volume: {e}")))?;
    Body::from_record(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box slid aslant through the interface: brep-bench's swept/box-slid-aslant (MIT OR
    /// Apache-2.0), 812 exactly.
    #[test]
    fn a_box_slid_aslant_through_the_interface() {
        let v = solidcore_record::Vec3::new;
        let b = crate::box_solid(v(0.0, 0.0, 0.0), v(10.0, 6.0, 4.0)).unwrap();
        let swept = crate::swept_volume(&b, &SolidMotion::Slide { by: v(8.0, 5.0, 3.0) }).unwrap();
        let volume = crate::measure(&swept).unwrap().volume;
        assert!((volume - 812.0).abs() < 1e-6, "{volume}");
    }

    /// A box from 5 to 6 off the axis and 1 wide, turned more than a whole turn: the ring of radii
    /// 5 and `√37`, 1 high. One 6 by 1 by 1 with an edge on the axis covers each radius up to `√37`
    /// over one arc, longer by the turn: `6 + 37 t / 2` for a turn of `t`, and the disc of that
    /// radius for a whole one. Turned about a line that meets it at a corner alone it is refused by
    /// name, the reason kept.
    #[test]
    fn a_whole_turn_and_a_corner_on_the_axis() {
        let v = solidcore_record::Vec3::new;
        let turn = |angle: f64| SolidMotion::Turn { point: v(0.0, 0.0, 0.0), axis: v(0.0, 0.0, 1.0), angle };
        let b = crate::box_solid(v(5.0, 0.0, 0.0), v(6.0, 1.0, 1.0)).unwrap();
        let volume = crate::measure(&crate::swept_volume(&b, &turn(7.0)).unwrap()).unwrap().volume;
        let ring = 12.0 * std::f64::consts::PI;
        assert!((volume - ring).abs() < 1e-6 * ring, "{volume}, closed form {ring}");
        let b = crate::box_solid(v(0.0, 0.0, 0.0), v(6.0, 1.0, 1.0)).unwrap();
        for (angle, closed) in [(1.0, 24.5), (7.0, 37.0 * std::f64::consts::PI)] {
            let volume = crate::measure(&crate::swept_volume(&b, &turn(angle)).unwrap()).unwrap().volume;
            assert!((volume - closed).abs() < 1e-6 * closed, "{angle}: {volume}, closed form {closed}");
        }
        let across = SolidMotion::Turn { point: v(0.0, 0.0, 0.0), axis: v(1.0, -1.0, 0.0), angle: 1.0 };
        let r = crate::swept_volume(&b, &across);
        assert!(matches!(&r, Err(KernelError::Invalid(why)) if why.contains("corner on the axis")), "{r:?}");
    }
}
