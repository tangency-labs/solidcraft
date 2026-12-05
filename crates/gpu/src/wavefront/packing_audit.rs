//! Geometry-only offline inspection. Does not confer optical or job admission.
use super::{bounded, cross, dot, opaque_source_area, stable_narrow_triangle, sub};
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel_api::Vec3;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Finding {
    SourceNonFinite,
    SourceBelowAreaBound,
    OutsidePackingExtent,
    PackedBelowAreaBound,
    CrossCancellationRecoverableByCycle,
    CrossCancellationUnrecoverable,
    AreaVectorDistorted,
    Sound,
}

pub fn inspect(source: [Vec3; 3], origin: Vec3) -> Finding {
    use Finding::*;
    if source
        .iter()
        .any(|p| [p.x, p.y, p.z].iter().any(|x| !x.is_finite()))
    {
        return SourceNonFinite;
    }
    let Some((retained, area_sq)) = opaque_source_area(source) else {
        return SourceBelowAreaBound;
    };
    let [Ok(a), Ok(b), Ok(c)] = source.map(|p| bounded(p - origin)) else {
        return OutsidePackingExtent;
    };
    let retained_packed = [a, b, c].map(|p| Vec3::new(p[0].into(), p[1].into(), p[2].into()));
    if opaque_source_area(retained_packed).is_none() {
        return PackedBelowAreaBound;
    }
    let shader = cross(sub(b, a), sub(c, a));
    if dot(shader, shader) <= 1e-20 {
        return if stable_narrow_triangle([a, b, c], source, [0, 1, 2]).is_some() {
            CrossCancellationRecoverableByCycle
        } else {
            CrossCancellationUnrecoverable
        };
    }
    let drift = Vec3::new(shader[0].into(), shader[1].into(), shader[2].into()) - retained;
    if drift.dot(drift) > area_sq / 64.0 {
        AreaVectorDistorted
    } else {
        Sound
    }
}

#[cfg(test)]
mod tests {
    use super::{Finding::*, *};

    #[test]
    fn separates_source_failure_from_gpu_collapse_and_area_drift() {
        let v = |x, y| Vec3::new(x, y, 0.0);
        let in_source = [Vec3::ZERO, v(1., 0.), v(0., 1e-6)];
        assert_eq!(inspect(in_source, Vec3::ZERO), Sound);
        assert_eq!(inspect(in_source, v(0., 400.)), PackedBelowAreaBound);
        let nonzero_but_inaccurate = [Vec3::ZERO, v(1., 0.), v(0., 0.00004)];
        assert_eq!(
            inspect(nonzero_but_inaccurate, v(0., 400.)),
            AreaVectorDistorted
        );
        assert_eq!(
            inspect([Vec3::ZERO, v(1., 0.), v(0.5, 0.)], Vec3::ZERO),
            SourceBelowAreaBound
        );
        assert_eq!(
            inspect([Vec3::ZERO, v(1., 0.), v(f64::NAN, 1.)], Vec3::ZERO),
            SourceNonFinite
        );
        assert_eq!(inspect(in_source, v(0., 12000.)), OutsidePackingExtent);
    }
}
