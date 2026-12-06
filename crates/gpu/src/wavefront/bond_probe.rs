//! Native Wavefront retained-hit witness, not optical material admission.
use super::bonded_support::{BondHit, certify_bonded_support};
use super::{
    Device, ImageRequest, JobOptions, OpticalVolume, RoughBondConductor, Studio, Triangle, V3,
    camera, device_error, scene_error,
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
    pub optics: Option<BondOpticsProbe>,
}
/// Report for an explicitly selected reference material; never an authored
/// material assignment or authority to admit the whole scene.
#[derive(Debug, Default)]
pub struct BondOpticsProbe {
    pub checked_samples: usize,
    pub zero_weight_samples: usize,
    pub max_linear_rgb_error: f64,
    pub max_segment_mm_error: f64,
    pub verified_glass_exits: usize,
    pub max_glass_exit_mm_error: f64,
    pub escaped_rays: usize,
    pub internally_reflected_rays: usize,
    pub total_internal_reflections: usize,
    pub max_exit_direction_error: f64,
    pub max_two_leg_rgb_error: f64,
    pub reflected_opaque_refusals_per_order: usize,
}

#[derive(Clone, Copy)]
struct ReferenceOptics {
    conductor: RoughBondConductor,
    ior: f32,
    sigma: V3,
}

impl ReferenceOptics {
    fn verify(
        self,
        ray: (V3, V3),
        value: [f32; 8],
        axis: usize,
        plane: f64,
        outward: f32,
        result: &mut BondOpticsProbe,
    ) -> Result<()> {
        let ((origin, incoming), [x, y, z, segment, r, g, b, _]) = (ray, value);
        let distance = (plane - f64::from(origin[axis])) / f64::from(incoming[axis]);
        let segment_error = (distance - f64::from(segment)).abs();
        if segment_error > 1.0e-7 {
            return Err(scene_error(
                "Bond optics used an incorrect incident segment",
            ));
        }
        let rgb = [r, g, b];
        let l = [x, y, z];
        result.checked_samples += 1;
        result.max_segment_mm_error = result.max_segment_mm_error.max(segment_error);
        if l == [0.; 3] && rgb == [0.; 3] {
            result.zero_weight_samples += 1;
            return Ok(());
        }
        let reflected = numeric(l);
        let view = -numeric(incoming);
        let Some(half) = (reflected + view).normalized() else {
            return Err(scene_error("Malformed rough bond microfacet direction"));
        };
        let norm_error = (reflected.dot(reflected) - 1.).abs();
        let nl = f64::from(-outward * l[axis]);
        let vh = view.dot(half);
        if norm_error > 2.0e-6
            || nl <= 0.
            || vh <= 0.
            || rgb.into_iter().any(|x| !(x > 0. && x <= 1.))
        {
            return Err(scene_error(
                "Non-passive or wrong-side rough bond reflection",
            ));
        }
        let [n, k] = self.conductor.gpu_planes();
        let alpha = f64::from(n[3]);
        let smith = 2. * nl / (nl + (alpha * alpha + (1. - alpha * alpha) * nl * nl).sqrt());
        for i in 0..3 {
            let ior = f64::from(self.ior);
            let f = fresnel_reference(
                vh.clamp(0., 1.),
                f64::from(n[i]) / ior,
                f64::from(k[i]) / ior,
            );
            let expected = smith * f * (-f64::from(self.sigma[i]) * distance).exp();
            let error = (expected - f64::from(rgb[i])).abs();
            result.max_linear_rgb_error = result.max_linear_rgb_error.max(error);
            if error > 6.0e-6 {
                return Err(scene_error(
                    "Rough bonded optical sample disagreed with the f64 Fresnel/Smith/Beer reference",
                ));
            }
        }
        Ok(())
    }
}

// Direct s/p Fresnel with complex Snell cosine, written independently of
// the shader's normal-component form. Principal root for passive n+i*k.
fn fresnel_reference(c: f64, n: f64, k: f64) -> f64 {
    let (a, b) = (n * n - k * k, 2. * n * k);
    let s = 1. - c * c;
    let (x, y) = (1. - s * a / (a * a + b * b), s * b / (a * a + b * b));
    let magnitude = x.hypot(y);
    let [u, v] = [
        ((magnitude + x) * 0.5).sqrt(),
        ((magnitude - x) * 0.5).sqrt(),
    ];
    let (mu, mv) = (n * u - k * v, n * v + k * u);
    let ratio = |p: f64, q: f64, r: f64, t: f64| {
        ((p - r).powi(2) + (q - t).powi(2)) / ((p + r).powi(2) + (q + t).powi(2))
    };
    0.5 * (ratio(c, 0., mu, mv) + ratio(n * c, k * c, u, v))
}

// Independent FP64 Möller–Trumbore reference for the reflected ray on
// the exact represented payload; no call into the packed GPU predicates.
// This bounded diagnostic does not authorize an ambiguous endpoint.
fn first_reflected_exit(shell: &[[Vec3; 3]], origin: Vec3, ray: Vec3) -> Result<(usize, f64)> {
    let mut best = None::<(usize, f64, bool)>;
    let mut ambiguous = false;
    for (i, &[a, b, c]) in shell.iter().enumerate() {
        let e = b - a;
        let f = c - a;
        let p = ray.cross(f);
        let det = e.dot(p);
        if det.abs() < 1.0e-14 {
            continue;
        }
        let s = origin - a;
        let q = s.cross(e);
        let (u, v, t) = (s.dot(p) / det, ray.dot(q) / det, f.dot(q) / det);
        if t <= 1.0e-8 || u < 0. || v < 0. || u + v > 1. {
            continue;
        }
        match best {
            Some((_, distance, _)) if (t - distance).abs() <= 1.0e-8 => ambiguous = true,
            Some((_, distance, _)) if t > distance => {}
            _ => {
                best = Some((i, t, det < 0.));
                ambiguous = false;
            }
        }
    }
    let Some((ordinal, t, true)) = best else {
        return Err(scene_error(
            "Reflected ray lacks an outward certified shell crossing",
        ));
    };
    if ambiguous {
        return Err(scene_error(
            "Reflected continuation has an ambiguous positive endpoint",
        ));
    }
    Ok((ordinal, t))
}

// Independent outward-normal formulation of Snell and dielectric Fresnel.
fn exit_reference(d: Vec3, n: Vec3, ior: f64, u: f64) -> Result<(Vec3, bool, bool, f64)> {
    let ci = d.dot(n).clamp(0., 1.);
    let transmitted_sin2 = ior * ior * (1. - ci * ci);
    let reflect = (d - n * (2. * ci))
        .normalized()
        .ok_or_else(|| scene_error("Invalid reflected interface direction"))?;
    if (transmitted_sin2 - 1.).abs() < 4.0e-6 {
        return Err(scene_error(
            "Exit draw too close to the critical-angle guard",
        ));
    }
    if transmitted_sin2 > 1. {
        return Ok((reflect, false, true, 1.));
    }
    let ct = (1. - transmitted_sin2).sqrt();
    let (a, b) = (ior * ci, ior * ct);
    let fresnel = 0.5 * (((a - ct) / (a + ct)).powi(2) + ((ci - b) / (ci + b)).powi(2));
    if (u - fresnel).abs() < 4.0e-6 {
        return Err(scene_error(
            "Exit draw too close to the Fresnel decision guard",
        ));
    }
    if u < fresnel {
        return Ok((reflect, false, false, 1.));
    }
    let transmit = ((d - n * ci) * ior + n * ct)
        .normalized()
        .ok_or_else(|| scene_error("Invalid transmitted interface direction"))?;
    Ok((transmit, true, false, ior * ior))
}

fn verify_exit_shading(
    h: &super::core::BondDiagnosticHit,
    reflected: Vec3,
    triangle: [Vec3; 3],
    distance: f64,
    material: ReferenceOptics,
    result: &mut BondOpticsProbe,
) -> Result<()> {
    let [x, y, z, medium, red, green, blue, u] = h.exit_shading;
    if !(0.0..1.0).contains(&u) {
        return Err(scene_error(
            "Invalid independent random word in the next interface",
        ));
    }
    let [a, b, c] = triangle;
    let n = (b - a)
        .cross(c - a)
        .normalized()
        .ok_or_else(|| scene_error("Invalid outward shell normal"))?;
    let (d, transmitted, tir, weight) =
        exit_reference(reflected, n, f64::from(material.ior), f64::from(u))?;
    if medium != if transmitted { 1. } else { material.ior } {
        return Err(scene_error(
            "Exit branch changed dielectric ownership incorrectly",
        ));
    }
    let delta = numeric([x, y, z]) - d;
    let error = delta.dot(delta).sqrt();
    if error > 9.0e-5 {
        return Err(scene_error(format!(
            "Reflected path exit disagrees with FP64 Snell direction: {error}"
        )));
    }
    result.escaped_rays += usize::from(transmitted);
    result.internally_reflected_rays += usize::from(!transmitted);
    result.total_internal_reflections += usize::from(tir);
    result.max_exit_direction_error = result.max_exit_direction_error.max(error);
    for (i, rgb) in [red, green, blue].into_iter().enumerate() {
        let expected =
            f64::from(h.optical[4 + i]) * (-f64::from(material.sigma[i]) * distance).exp() * weight;
        let error = (expected - f64::from(rgb)).abs();
        if error > 3.0e-6 {
            return Err(scene_error(
                "Two-leg Beer weight disagrees with the independent reference",
            ));
        }
        result.max_two_leg_rgb_error = result.max_two_leg_rgb_error.max(error);
    }
    Ok(())
}

fn verify_continuation(
    h: &super::core::BondDiagnosticHit,
    ray: (V3, V3),
    axis: usize,
    plane: f64,
    shell: &[[Vec3; 3]],
    material: ReferenceOptics,
    result: &mut BondOpticsProbe,
) -> Result<()> {
    let ([x, y, z, travel], [owner, ordinal, error]) = h.continuation;
    let [rx, ry, rz, _, _, _, _, _] = h.optical;
    if [rx, ry, rz] == [0.; 3] {
        if h.continuation != ([0.; 4], [0; 3]) || h.exit_shading != [0.; 8] {
            return Err(scene_error("A zero-weight event continued a ray"));
        }
        return Ok(());
    }
    if owner != 1 || ordinal == 0 || error != 0 || travel <= 0. {
        return Err(scene_error(format!(
            "Reflected path did not retain the certified glass occurrence: owner={owner}, error={error}"
        )));
    }
    let o = [x, y, z];
    let (a, d) = ray;
    let inc = (plane - f64::from(a[axis])) / f64::from(d[axis]);
    if f64::from(o[axis]) != plane
        || (0..3)
            .any(|k| (f64::from(o[k]) - f64::from(a[k]) - inc * f64::from(d[k])).abs() > 5.0e-5)
    {
        return Err(scene_error(
            "Reflected origin moved away from certified support",
        ));
    }
    let reflected = numeric([rx, ry, rz]);
    let (expected, exact) = first_reflected_exit(shell, numeric(o), reflected)?;
    let delta = (exact - f64::from(travel)).abs();
    if expected != ordinal as usize - 1 || delta > 5.0e-5 {
        return Err(scene_error(format!(
            "Reflected exit mismatch with independent retained triangle reference: ordinal match={}, travel error={delta}",
            expected == ordinal as usize - 1
        )));
    }
    result.verified_glass_exits += 1;
    result.max_glass_exit_mm_error = result.max_glass_exit_mm_error.max(delta);
    verify_exit_shading(h, reflected, shell[expected], exact, material, result)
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
                receiver: crate::wavefront::core::ReceiverTag::None,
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
    probe(glass, carrier, cancel, None)
}

/// Fixed Cu70Zn30 measured reference, with S2 medium and GGX parameters.
/// These are not measured optical constants for the model's authored alloy.
#[doc(hidden)]
pub fn probe_bonded_brass_reference(
    glass: &[[V3; 3]],
    carrier: &[[V3; 3]],
    cancel: &CancelToken,
) -> Result<BondProbe> {
    let conductor = RoughBondConductor::new(
        [0.44462725, 0.46195056, 0.77245783],
        [3.74706175, 3.134618, 2.10671373],
        0.1024,
    )?;
    probe(
        glass,
        carrier,
        cancel,
        Some(ReferenceOptics {
            conductor,
            ior: 1.51,
            sigma: [0.0004, 0.00025, 0.0001],
        }),
    )
}

fn probe(
    glass: &[[V3; 3]],
    carrier: &[[V3; 3]],
    cancel: &CancelToken,
    optical: Option<ReferenceOptics>,
) -> Result<BondProbe> {
    if glass.len() > (1 << 24) || carrier.len() > (1 << 24) {
        return Err(scene_error(
            "Bonded probe primitive ordinals exceed exact Float32 storage",
        ));
    }
    let promote = |p: &[[V3; 3]]| p.iter().map(|p| p.map(f64point)).collect::<Vec<_>>();
    let certificate = certify_bonded_support(&promote(glass), &promote(carrier), cancel)?;
    let (axis, plane, high) = certificate.support_for_probe();
    let mut support = [0.; 24];
    if let Some(o) = optical {
        let [n, mut k] = o.conductor.gpu_planes();
        k[3] = o.ior;
        support[3] = 1.;
        support[12..16].copy_from_slice(&n);
        support[16..20].copy_from_slice(&k);
        support[20..23].copy_from_slice(&o.sigma);
    }
    let optics_enabled = optical.is_some();
    let mut optics = optical.map(|_| BondOpticsProbe::default());
    let world: Vec<_> = glass.iter().map(|t| t.map(numeric)).collect();
    let mut verify_optical = |h: &super::core::BondDiagnosticHit, ray| -> Result<()> {
        if let (Some(material), Some(result), Some(_)) = (optical, optics.as_mut(), h.bond_ordinal)
        {
            material.verify(
                ray,
                h.optical,
                axis,
                plane,
                if high { 1. } else { -1. },
                result,
            )?;
            verify_continuation(h, ray, axis, plane, &world, material, result)
        } else if h.optical != [0.; 8]
            || h.continuation != ([0.; 4], [0; 3])
            || h.exit_shading != [0.; 8]
        {
            Err(scene_error(
                "Uncertified bond emitted a rough optical receipt",
            ))
        } else {
            Ok(())
        }
    };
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
        curved_opaque_occurrence: None,
        mesh: true,
        straight_shadow: false,
        physical_area_shadow: false,
        delta_witness_active: false,
        delta_witness_distinct: false,
        delta_witness_aim: None,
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
    for ((hit, &(ordinal, kind)), &ray) in native.iter().zip(&expected).zip(&rays) {
        verify_optical(hit, ray)?;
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
    let mut verify_oblique =
        |g: Vec<Triangle>| -> Result<Vec<([f32; 8], super::core::BondContinuation, [f32; 8])>> {
            let hits = gpu
                .capture_bond_diagnostic(&params, g, &oblique_rays, support)
                .map_err(device_error)?;
            for (h, &(ray, ordinal)) in hits.iter().zip(&oblique) {
                verify_optical(h, ray)?;
                if h.bond_ordinal != Some(ordinal) {
                    return Err(scene_error(format!(
                        "Unexpected oblique bond identity: expected {ordinal}, got {:?}",
                        h.bond_ordinal
                    )));
                }
            }
            Ok(hits
                .iter()
                .map(|h| (h.optical, h.continuation, h.exit_shading))
                .collect())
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
            if hit.optical != [0.; 8]
                || hit.continuation != ([0.; 4], [0; 3])
                || hit.exit_shading != [0.; 8]
                || hit.bond_ordinal.is_some()
                || (hit.occurrence == 3) != need_blocker
            {
                return Err(scene_error(
                    "Unexpected bonded event in oblique or nearer-opaque witness",
                ));
            }
        }
        Ok(())
    };
    let optical_order = verify_oblique(geometry.clone())?;
    geometry.reverse();
    if verify_oblique(geometry.clone())? != optical_order {
        return Err(scene_error(
            "Rough oblique optical receipt depends on traversal order",
        ));
    }
    let clean_geometry = optics_enabled.then(|| geometry.clone());
    geometry.extend(fill(&blockers, 3, None, None));
    reject(geometry.clone(), &strict, true)?;
    geometry.reverse();
    reject(geometry, &strict, true)?;
    let mut reconcile = |hits: &[super::core::BondDiagnosticHit]| -> Result<(usize, usize)> {
        let mut first_glass = 0;
        let mut first_carrier = 0;
        for (((hit, baseline), &(ordinal, kind)), &ray) in
            hits.iter().zip(&native).zip(&expected).zip(&rays)
        {
            verify_optical(hit, ray)?;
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
    if !joint.iter().zip(&rev).all(|(a, b)| {
        a.optical == b.optical
            && a.continuation == b.continuation
            && a.exit_shading == b.exit_shading
    }) {
        return Err(scene_error(
            "Rough normal optical receipt depends on traversal order",
        ));
    }
    if let Some(result) = &mut optics {
        let required = inside.min(4);
        let clean_geometry = clean_geometry
            .ok_or_else(|| scene_error("Missing clean reflected control geometry"))?;
        for (i, (baseline, &(incident, _))) in joint.iter().zip(&rays).enumerate() {
            cancel.check()?;
            let ([x, y, z, travel], [owner, _, _]) = baseline.continuation;
            if owner != 1 || travel < 0.01 {
                continue;
            }
            let start = [x, y, z];
            let ray: V3 = std::array::from_fn(|k| baseline.optical[k]);
            let mut center: V3 = std::array::from_fn(|k| start[k] + travel * 0.5 * ray[k]);
            // Compare the represented blocker plane against the independent
            // incident line. Avoid any witness that could change the first hit.
            let t = (f64::from(center[axis]) - f64::from(incident[axis])) / f64::from(dir[axis]);
            let incident_clearance = [u, v]
                .into_iter()
                .map(|k| (f64::from(center[k]) - f64::from(incident[k])).abs())
                .fold(0., f64::max);
            if t > 0. && incident_clearance < 0.008 {
                continue;
            }
            if ray[axis].abs() < 0.02 {
                continue;
            }
            let expected_travel =
                (f64::from(center[axis]) - f64::from(start[axis])) / f64::from(ray[axis]);
            if expected_travel <= 0. || expected_travel >= f64::from(travel) {
                continue;
            }
            for k in [u, v] {
                center[k] = (f64::from(start[k]) + expected_travel * f64::from(ray[k])) as f32;
            }
            let mut triangle = [center; 3];
            for (p, du, dv) in [(0, -0.002, -0.002), (1, 0.004, -0.002), (2, -0.002, 0.004)] {
                triangle[p][u] += du;
                triangle[p][v] += dv;
            }
            let mut with_blocker = clean_geometry.clone();
            with_blocker.extend(fill(&[triangle], 3, None, None));
            for reverse in [false, true] {
                if reverse {
                    with_blocker.reverse();
                }
                // Keep the original dispatch index, which seeds the GGX draw.
                let hits = gpu
                    .capture_bond_diagnostic(&params, with_blocker.clone(), &rays[..=i], support)
                    .map_err(device_error)?;
                let hit = hits
                    .get(i)
                    .ok_or_else(|| scene_error("Missing reflected blocker receipt"))?;
                let ([ox, oy, oz, found], [next_owner, next_ordinal, error]) = hit.continuation;
                if hit.point != baseline.point
                    || hit.bond_ordinal != baseline.bond_ordinal
                    || hit.optical != baseline.optical
                    || [ox, oy, oz] != start
                    || next_owner != 3
                    || next_ordinal != 1
                    || error != 0
                    || (f64::from(found) - expected_travel).abs() > 5.0e-5
                    || hit.exit_shading != [0.; 8]
                {
                    return Err(scene_error(format!(
                        "Reflected opaque witness did not suppress the glass exit: owner={next_owner}, ordinal={next_ordinal}, error={error}, travel={found}, expected={expected_travel}"
                    )));
                }
            }
            result.reflected_opaque_refusals_per_order += 1;
            if result.reflected_opaque_refusals_per_order == required {
                break;
            }
        }
        if result.reflected_opaque_refusals_per_order != required || required == 0 {
            return Err(scene_error(
                "Not enough independent reflected opaque witnesses",
            ));
        }
        let all_certified = 2 * (inside + angle_counts.into_iter().sum::<usize>());
        if result.checked_samples != all_certified
            || result.zero_weight_samples > all_certified / 4
            || result.verified_glass_exits + result.zero_weight_samples != all_certified
            || result.escaped_rays + result.internally_reflected_rays != result.verified_glass_exits
            || result.escaped_rays == 0
            || result.internally_reflected_rays == 0
            || (all_certified >= 400
                && result.internally_reflected_rays == result.total_internal_reflections)
        {
            return Err(scene_error(
                "Bond optics receipt lost or suppressed certified reflection samples",
            ));
        }
    }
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
        optics,
        reversed_input_first_kind_matches: joint
            .iter()
            .zip(rev)
            .all(|(a, b)| a.occurrence == b.occurrence),
    })
}
