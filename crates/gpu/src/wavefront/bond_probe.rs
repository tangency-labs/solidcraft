//! Native Wavefront retained-hit witness, not optical material admission.
use super::bonded_support::{BondHit, certify_bonded_support};
use super::{
    Device, ImageRequest, JobOptions, OpticalVolume, Studio, Triangle, V3, camera, device_error,
    scene_error,
};
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    job::{CancelToken, Result},
    optical_boundary::origin_crossing,
};

#[derive(Debug)]
pub struct BondProbe {
    pub certified_patch_primitives: usize,
    pub owned_native_hits: usize,
    pub nonpatch_native_hits: usize,
    pub combined_glass_first: usize,
    pub combined_carrier_first: usize,
    pub reversed_input_first_kind_matches: bool,
    pub both_orders_reconcile_to_same_certified_event: bool,
    pub both_orders_gpu_arbitrated_bond_hits: usize,
    pub gpu_nonbond_controls_per_order: usize,
    pub angled_patch_hits_per_order: [usize; 3],
    pub nearer_blocker_refusals_per_order: usize,
}
fn f64point(p: V3) -> [f64; 3] {
    p.map(f64::from)
}
fn numeric(p: V3) -> Vec3 {
    let [x, y, z] = f64point(p);
    Vec3::new(x, y, z)
}
fn fill(
    raw: &[[V3; 3]],
    occurrence: u32,
    ids: Option<&[f32]>,
    bond: Option<&super::bonded_support::BondedSupport>,
) -> Vec<Triangle> {
    raw.iter()
        .enumerate()
        .map(|(i, &t)| {
            let mut normals = [[0.; 3]; 3];
            normals[1][0] = f32::from(u8::from(bond.is_some_and(|b| b.contains_glass_ordinal(i))));
            normals[0][0] = (i + 1) as f32; // trace-only receipt, ignored by the transport for this diagnostic
            Triangle {
                capture_index: 0,
                occurrence,
                ggx_alpha: 0.,
                dielectric_f0: 0.,
                passive_stage: false,
                multiple_scattering: false,
                brush: [ids.map_or(0., |p| p[i]), 0., 0., 0.],
                vertices: t,
                color: [0.; 4],
                normals,
                optics_or_coat: if ids.is_some() {
                    [0., 0., 0., 1.5]
                } else {
                    [0.; 4]
                },
            }
        })
        .collect()
}

#[doc(hidden)]
pub fn probe_bonded_native_hits(
    glass: &[[V3; 3]],
    carrier: &[[V3; 3]],
    cancel: &CancelToken,
) -> Result<BondProbe> {
    if glass.len() > (1 << 24) || carrier.len() > (1 << 24) {
        return Err(scene_error(
            "Bonded probe primitive ordinals exceed exact Float32 storage",
        ));
    }
    let promote = |p: &[[V3; 3]]| p.iter().map(|p| p.map(f64point)).collect::<Vec<_>>();
    let certificate = certify_bonded_support(&promote(glass), &promote(carrier), cancel)?;
    let (axis, plane, high) = certificate.support_for_probe();
    let mut support = [0.; 12];
    support[..3].copy_from_slice(&[axis as f32, plane as f32, if high { 1. } else { -1. }]);
    for (out, v) in support[4..]
        .iter_mut()
        .zip(certificate.footprint_for_probe().into_iter().flatten())
    {
        *out = v as f32;
        if f64::from(*out) != v {
            return Err(scene_error(
                "Bonded support corner not exactly retained in Float32",
            ));
        }
    }
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in glass.iter().flatten() {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let mut eye = lo;
    eye[axis] -= 1.0;
    let planes: Vec<f32> =
        super::closed_mesh::certify_extended_placement(glass, eye, lo, hi, cancel)?;
    let world: Vec<_> = glass.iter().map(|t| t.map(numeric)).collect();
    let dir = std::array::from_fn(|k| {
        if k != axis {
            0.
        } else if high {
            1.
        } else {
            -1.
        }
    });
    let mut rays = Vec::new();
    let mut expected = Vec::new();
    let mut outside = 0usize;
    for (ordinal, t) in glass.iter().enumerate() {
        cancel.check()?;
        if t.iter().any(|p| f64::from(p[axis]) != plane) {
            continue;
        }
        let centre: V3 = std::array::from_fn(|k| {
            ((f64::from(t[0][k]) + f64::from(t[1][k]) + f64::from(t[2][k])) / 3.) as f32
        });
        let class = certificate.classify_hit(ordinal, f64point(centre));
        if class == BondHit::Boundary || (class == BondHit::Outside && outside >= 32) {
            continue;
        }
        let mut start = centre;
        start[axis] -= dir[axis] * 0.02;
        let winding = world.iter().try_fold(0i32, |acc, &f| {
            origin_crossing(f, numeric(start)).map(|n| acc + i32::from(n))
        });
        if !matches!(winding, Ok(1)) {
            if class == BondHit::Interior {
                return Err(scene_error("Bonded probe did not certify an inward origin"));
            }
            continue;
        }
        if class == BondHit::Outside {
            outside += 1;
        }
        rays.push((start, dir));
        expected.push((ordinal, class));
    }
    // An authored support can be fully covered by the carrier. Use other
    // real faces as nonpatch controls, not synthetic faces in the same mesh.
    if outside < 32 {
        for (ordinal, t) in glass.iter().enumerate() {
            cancel.check()?;
            if outside >= 32 {
                break;
            }
            let [a, b, c] = t.map(numeric);
            let centre = (a + b + c) * (1. / 3.);
            let [x, y, z] = [centre.x, centre.y, centre.z].map(|v| v as f32);
            if (f64::from([x, y, z][axis]) - plane).abs() < 0.1 {
                continue;
            }
            let Some(normal) = (b - a).cross(c - a).normalized() else {
                continue;
            };
            let origin = centre - normal * 0.02;
            let o = [origin.x, origin.y, origin.z].map(|v| v as f32);
            let d = [normal.x, normal.y, normal.z].map(|v| v as f32);
            let winding = world.iter().try_fold(0i32, |acc, &f| {
                origin_crossing(f, numeric(o)).map(|n| acc + i32::from(n))
            });
            if !matches!(winding, Ok(1)) {
                continue;
            }
            rays.push((o, d));
            expected.push((ordinal, BondHit::Outside));
            outside += 1;
        }
    }
    let inside = expected.len() - outside;
    if inside == 0 || outside == 0 {
        return Err(scene_error(
            "Bonded probe needs both strict inside and nonpatch controls",
        ));
    }
    let optical = OpticalVolume {
        body: 0,
        attenuation_ior: [0., 0., 0., 1.5],
        eye,
        indices: [1.5; 3],
        alpha: 0.,
        lo,
        hi,
        prism_planes: None,
        ideal_opaque_box: None,
        ideal_contact_mode: 0,
        rough_bond_material: None,
        crossing_opaque_occurrence: None,
        mesh: true,
        straight_shadow: false,
        finite_slab: false,
        authored_large: false,
        extended_placement: true,
        tiled_placement: false,
    };
    let mut c = solidcraft_viewport::Camera::default();
    c.fov = 0.6;
    let request = ImageRequest {
        studio_weights: None,
        environment: None,
        textures: None,
        integrator: Default::default(),
        raytrace: None,
        camera: c,
        width: 16,
        height: 16,
        background: [0; 3],
        transparent_background: false,
    };
    let params = camera(
        &request,
        JobOptions::default(),
        &Studio {
            environment: [0.; 3],
            lights: vec![],
            glossy_direct_mis: false,
        },
        [0., 0., 1.],
        [0.; 3],
        &[optical],
    )?;
    let gpu = Device::open_normal().map_err(device_error)?;
    let mut geometry = fill(glass, 1, Some(&planes), Some(&certificate));
    let native = gpu
        .capture_bond_diagnostic(&params, geometry.clone(), &rays, support)
        .map_err(device_error)?;
    for (hit, &(ordinal, kind)) in native.iter().zip(&expected) {
        if hit.occurrence != 1
            || hit.ordinal != ordinal
            || hit.bond_ordinal.is_some()
            || certificate.classify_hit(ordinal, f64point(hit.point)) != kind
        {
            return Err(scene_error(
                "Native nearest glass hit did not match the retained patch certificate",
            ));
        }
    }
    geometry.extend(fill(carrier, 2, None, None));
    let joint = gpu
        .capture_bond_diagnostic(&params, geometry.clone(), &rays, support)
        .map_err(device_error)?;
    geometry.reverse();
    let rev = gpu
        .capture_bond_diagnostic(&params, geometry.clone(), &rays, support)
        .map_err(device_error)?;
    let u = (axis + 1) % 3;
    let v = (axis + 2) % 3;
    let strict: Vec<_> = rays
        .iter()
        .zip(&expected)
        .filter_map(|(&ray, &(_, kind))| (kind == BondHit::Interior).then_some(ray))
        .take(16)
        .collect();
    let mut oblique = Vec::new();
    let mut angle_counts = [0; 3];
    for (angle, transverse) in [[0.35_f32, 0.1], [-0.60, 0.25], [0.85, -0.15]]
        .into_iter()
        .enumerate()
    {
        for (&(mut o, mut d), &(ordinal, kind)) in rays.iter().zip(&expected) {
            if kind != BondHit::Interior {
                continue;
            }
            let delta = plane - f64::from(o[axis]);
            o[u] = (f64::from(o[u]) - delta * f64::from(transverse[0] / d[axis])) as f32;
            o[v] = (f64::from(o[v]) - delta * f64::from(transverse[1] / d[axis])) as f32;
            d[u] = transverse[0];
            d[v] = transverse[1];
            let length = d.iter().map(|x| x * x).sum::<f32>().sqrt();
            d = d.map(|x| x / length);
            let travel = delta / f64::from(d[axis]);
            let mut projected = std::array::from_fn(|k| f64::from(o[k]) + travel * f64::from(d[k]));
            projected[axis] = plane;
            if certificate.classify_hit(ordinal, projected) != BondHit::Interior {
                continue;
            }
            let winding = world.iter().try_fold(0i32, |acc, &face| {
                origin_crossing(face, numeric(o)).map(|n| acc + i32::from(n))
            });
            if !matches!(winding, Ok(1)) {
                continue;
            }
            oblique.push(((o, d), ordinal));
            angle_counts[angle] += 1;
        }
    }
    if angle_counts.contains(&0) {
        return Err(scene_error(
            "No independent inside oblique witness for an angular stratum",
        ));
    }
    let oblique_rays: Vec<_> = oblique.iter().map(|(ray, _)| *ray).collect();
    let verify_oblique = |g: Vec<Triangle>| -> Result<()> {
        let hits = gpu
            .capture_bond_diagnostic(&params, g, &oblique_rays, support)
            .map_err(device_error)?;
        for (h, &(_, ordinal)) in hits.iter().zip(&oblique) {
            if h.bond_ordinal != Some(ordinal) {
                return Err(scene_error(format!(
                    "Unexpected oblique bond identity: expected {ordinal}, got {:?}",
                    h.bond_ordinal
                )));
            }
        }
        Ok(())
    };
    let blockers: Vec<_> = strict
        .iter()
        .map(|&(mut o, d)| {
            o[axis] += d[axis] * 0.01;
            let mut a = o;
            let mut b = o;
            let mut c = o;
            a[u] -= 0.003;
            a[v] -= 0.003;
            b[u] += 0.003;
            b[v] -= 0.003;
            c[v] += 0.003;
            [a, b, c]
        })
        .collect();
    let reject = |g: Vec<Triangle>, rays: &[(V3, V3)], need_blocker: bool| -> Result<()> {
        for hit in gpu
            .capture_bond_diagnostic(&params, g, rays, support)
            .map_err(device_error)?
        {
            if hit.bond_ordinal.is_some() || (hit.occurrence == 3) != need_blocker {
                return Err(scene_error(
                    "Unexpected bonded event in oblique or nearer-opaque witness",
                ));
            }
        }
        Ok(())
    };
    verify_oblique(geometry.clone())?;
    geometry.reverse();
    verify_oblique(geometry.clone())?;
    geometry.extend(fill(&blockers, 3, None, None));
    reject(geometry.clone(), &strict, true)?;
    geometry.reverse();
    reject(geometry, &strict, true)?;
    let reconcile = |hits: &[super::core::BondDiagnosticHit]| -> Result<(usize, usize)> {
        let mut first_glass = 0;
        let mut first_carrier = 0;
        for ((hit, baseline), &(ordinal, kind)) in hits.iter().zip(&native).zip(&expected) {
            let expected_event = (kind == BondHit::Interior).then_some(ordinal);
            if hit.bond_ordinal != expected_event {
                return Err(scene_error(format!(
                    "Shader bond event disagrees with exact retained support (expected {:?}, got {:?})",
                    expected_event, hit.bond_ordinal
                )));
            }
            if hit.point != baseline.point {
                return Err(scene_error(
                    "Native joint hit differs from the packed glass-only event",
                ));
            }
            if hit.occurrence == 1 && hit.ordinal == ordinal {
                first_glass += 1;
            } else if hit.occurrence == 2
                && kind == BondHit::Interior
                && certificate.classify_hit(ordinal, f64point(hit.point)) == BondHit::Interior
            {
                first_carrier += 1;
            } else {
                return Err(scene_error(
                    "Native joint probe left the certified support class",
                ));
            }
        }
        Ok((first_glass, first_carrier))
    };
    let (first_glass, first_carrier) = reconcile(&joint)?;
    reconcile(&rev)?;
    Ok(BondProbe {
        certified_patch_primitives: certificate.bonded_glass_primitive_count(),
        owned_native_hits: inside,
        nonpatch_native_hits: outside,
        combined_glass_first: first_glass,
        combined_carrier_first: first_carrier,
        both_orders_reconcile_to_same_certified_event: true,
        both_orders_gpu_arbitrated_bond_hits: 2 * inside,
        gpu_nonbond_controls_per_order: outside,
        angled_patch_hits_per_order: angle_counts,
        nearer_blocker_refusals_per_order: strict.len(),
        reversed_input_first_kind_matches: joint
            .iter()
            .zip(rev)
            .all(|(a, b)| a.occurrence == b.occurrence),
    })
}
