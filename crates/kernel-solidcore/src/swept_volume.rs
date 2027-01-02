//! The swept volume of a body (everything it passes through as a slide, a turn or a screw carries
//! it), built by solidcore-ops (`solidcore_ops::swept_volume`): the interface's motion handed to
//! it, its refusals made the kernel's own error.

use solidcore_ops::session::settling_crossings;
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
    swept(b, motion, |b, m| settling_crossings(|| solidcore_ops::swept_volume::swept_volume_direct(b, m))).and_then(|s| held(&s))
}

/// The parts of [`swept_volume`], apart (`solidcore_ops`' `swept_parts`): `b` where it starts and
/// what each of its leading faces sweeps, whether or not they join into one solid.
///
/// # Errors
/// As [`swept_volume`], but for joining the parts.
pub fn swept_parts(b: &Body, motion: &SolidMotion) -> Result<Vec<Body>> {
    swept(b, motion, |b, m| settling_crossings(|| solidcore_ops::swept_volume::swept_parts(b, m)))?.iter().map(held).collect()
}

/// `sweep` of `b` under `motion`, its refusals made the kernel's own error. Refused with a crossing
/// the kernel added, each `sweep` here is done once more without ([`settling_crossings`], which
/// `solidcore_ops`' `swept_volume` does itself): these calls do not go through `solidcraft_smlib`,
/// which does so for the others (#39214).
fn swept<T>(b: &Body, motion: &SolidMotion, sweep: impl Fn(&solidcore_ops::Body, &Motion) -> solidcore_ops::Result<T>) -> Result<T> {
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
    let along = || solidcore_ops::swept_volume::swept_volume_along_curve(ops, &curves);
    let swept = settling_crossings(along).map_err(|e| match e {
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

    /// A box turned a hair less than half a turn: refused with a crossing the kernel adds, built
    /// without it, and built by the other ways round as well. The way 0.71.0 took comes first: 16
    /// faces, where the motion taken back or halved divides the same solid into 22. A design saved
    /// with those 16 finds them again.
    #[test]
    fn a_turn_keeps_its_faces_where_it_builds_without_the_added_crossing() {
        let v = solidcore_record::Vec3::new;
        let [x, y, z] = [-12.092880237089158, -3.699951763203579, 6.071192542056156];
        let [l, w, h] = [3.5891469340385926, 5.580142940768555, 4.723224702999758];
        let b = crate::box_solid(v(x, y, z), v(x + l, y + w, z + h)).unwrap();
        let axis = v(0.05365046517286898, -1.3239887305355837, -0.05223460090771384);
        let motion = SolidMotion::Turn { point: v(0.0, 0.0, 0.0), axis, angle: 179.999_f64.to_radians() };
        let swept = crate::swept_volume(&b, &motion).unwrap();
        assert_eq!(swept.face_count(), 16);
        let volume = crate::measure(&swept).unwrap().volume;
        assert!((volume - 1447.72721).abs() < 1e-3, "{volume}");
    }

    /// Two boxes turned half a turn about an axis a degree or so off their edges (#39214). The union
    /// of the parts is refused with a crossing the kernel adds and builds without it, so the sweep
    /// is tried again as every other operation is. The volumes are what 0.71.0 gave before crossings
    /// were added, and agree with the integral of `r` times the angle covered over the axis' half
    /// plane.
    #[test]
    fn a_turn_refused_with_an_added_crossing_is_done_again_without() {
        let v = solidcore_record::Vec3::new;
        let cases = [
            (
                [-3.9968972089833947, 4.818733728233173, -6.101767896302659],
                [6.8381372904703, 3.068035653100324, 2.152381982814795],
                [-0.01157475597978666, 0.015178152500809838, -1.0330954467435935],
                236.836260,
            ),
            (
                [-8.669097966315691, -9.433309645108567, -12.449232802499376],
                [3.048371226847851, 1.9411685213141487, 3.177592141713339],
                [-0.03447443668315295, -0.0500340996767574, -0.8834519223562178],
                375.975095,
            ),
        ];
        std::thread::scope(|scope| {
            let handles: Vec<_> = cases
                .into_iter()
                .map(|(corner, size, axis, volume)| {
                    std::thread::Builder::new()
                        .stack_size(8 << 20)
                        .spawn_scoped(scope, move || {
                            let [x, y, z] = corner;
                            let [l, w, h] = size;
                            let [i, j, k] = axis;
                            let b = crate::box_solid(v(x, y, z), v(x + l, y + w, z + h)).unwrap();
                            let motion = SolidMotion::Turn { point: v(0.0, 0.0, 0.0), axis: v(i, j, k), angle: std::f64::consts::PI };
                            let swept = crate::swept_volume(&b, &motion).unwrap();
                            let measured = crate::measure(&swept).unwrap().volume;
                            assert!((measured - volume).abs() < 1e-5 * volume, "{measured}, before {volume}");
                        })
                        .unwrap()
                })
                .collect();
            for h in handles {
                h.join().unwrap();
            }
        });
    }

    /// #39912, two turns that 0.71.0 builds and that were refused for a while. A six-sided prism
    /// turned half a degree about a line 3.6 degrees off its own: some walls leave its sides at so
    /// small an angle that whether they cross there can be read either way. A box turned half a
    /// turn: a crossing ends beside a point where two faces touch. The volumes agree with the
    /// integral of `r` times the angle covered over the axis' half plane.
    #[test]
    fn a_prism_barely_turned_and_a_box_turned_by_half_build() {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        let v = solidcore_record::Vec3::new;
        let corners = [
            [-2.0409360540014703, -11.17782872201477],
            [-4.12517631682163, -7.567818691629543],
            [-8.29365684246195, -7.567818691629542],
            [-10.37789710528211, -11.17782872201477],
            [-8.293656842461951, -14.787838752399995],
            [-4.12517631682163, -14.787838752399995],
        ];
        let at = |i: usize| Vec2::new(corners[i % 6][0], corners[i % 6][1]);
        let outer = Loop2 { segs: (0..6).map(|i| Seg2::Line { a: at(i), b: at(i + 1) }).collect() };
        let plane = Plane { origin: v(0.0, 0.0, -9.370544855661388), ..Plane::XY };
        let prism = crate::extrude(&plane, &[Region2 { outer, holes: vec![] }], 0.0, 4.352245072170822).unwrap().remove(0);
        let [x, y, z] = [-9.134874684420163, -0.981397064132512, 9.419634131287669];
        let [l, w, h] = [3.8382992700545264, 2.6856626838307442, 5.889100546662163];
        let block = crate::box_solid(v(x, y, z), v(x + l, y + w, z + h)).unwrap();
        let off = v(-0.06236464738682151, -0.00991619716189536, 1.0);
        let across = v(-0.7733033999794424, 0.15119474250481918, -0.18454061399790334);
        let cases =
            [(prism, v(-6.2594165796417895, -11.16782872201477, 0.0), off, 0.5_f64, 197.02480), (block, v(0.0, 0.0, 0.0), across, 180.0, 1168.67464)];
        std::thread::scope(|scope| {
            let handles: Vec<_> = cases
                .into_iter()
                .map(|(body, point, axis, degrees, volume)| {
                    std::thread::Builder::new()
                        .stack_size(8 << 20)
                        .spawn_scoped(scope, move || {
                            let motion = SolidMotion::Turn { point, axis, angle: degrees.to_radians() };
                            let swept = crate::swept_volume(&body, &motion).unwrap();
                            let measured = crate::measure(&swept).unwrap().volume;
                            assert!((measured - volume).abs() < 1e-5 * volume, "{measured}, integrated {volume}");
                        })
                        .unwrap()
                })
                .collect();
            for h in handles {
                h.join().unwrap();
            }
        });
    }
}
