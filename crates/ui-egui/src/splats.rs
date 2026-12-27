//! Point clouds that are Gaussian splats (a 3D Gaussian splatting PLY): their points carry a
//! size, a turn, an opacity and a colour as properties, which the PLY reader keeps like any
//! other. Coloured by the file's colours they are drawn as splats; coloured any other way, or
//! where the view can't draw splats, as the dots every cloud is.

use solidcraft_engine::doc::apply_vector;
use solidcraft_engine::doc::point_cloud::{ColorBy, On, PointCloud, unit_scale};
use solidcraft_viewport_gpu::view::splat_record;

use cad_geom::affine::quaternion_axes;
use cad_geom::covariance::covariance_of_axes;
use cad_geom::det::DetMath;
use cad_values::Vec3;

/// The properties of a splat, as 3D Gaussian splatting files name them: the logarithm of its
/// standard deviation along each of its axes, its turn (a quaternion, w first), its opacity
/// (before the logistic function) and its colour (the constant spherical harmonic).
const SCALE: [&str; 3] = ["scale_0", "scale_1", "scale_2"];
const TURN: [&str; 4] = ["rot_0", "rot_1", "rot_2", "rot_3"];
const COLOR: [&str; 3] = ["f_dc_0", "f_dc_1", "f_dc_2"];
const OPACITY: &str = "opacity";

/// The constant spherical harmonic's value.
const SH0: f32 = 0.282_094_8;

fn columns<'a, const N: usize>(c: &'a PointCloud, names: [&str; N]) -> Option<[&'a [f32]; N]> {
    let mut out = [&[][..]; N];
    for (slot, name) in out.iter_mut().zip(names) {
        *slot = &c.complex.column(name, On::Point)?.values.0;
    }
    Some(out)
}

/// Whether `c` is drawn as splats: it has their properties and is shown in the file's colours.
pub(crate) fn drawn_as_splats(c: &PointCloud) -> bool {
    !cfg!(target_arch = "wasm32")
        && c.color_by == ColorBy::File
        && columns(c, SCALE).is_some()
        && columns(c, TURN).is_some()
        && columns(c, COLOR).is_some()
        && columns(c, [OPACITY]).is_some()
}

/// The splats of `c` that its filters keep, as the GPU draws them.
pub(crate) fn records(c: &PointCloud) -> Vec<u8> {
    let (Some(scale), Some(turn), Some(color), Some([opacity])) = (columns(c, SCALE), columns(c, TURN), columns(c, COLOR), columns(c, [OPACITY]))
    else {
        return Vec::new();
    };
    let mm = unit_scale(&c.units).unwrap_or(1.0);
    let filter = c.point_filter();
    let mut out = Vec::with_capacity(c.len() * solidcraft_viewport_gpu::view::SPLAT_SIZE);
    for i in 0..c.len() {
        let at = |v: &[f32]| v.get(i).copied().unwrap_or(0.0);
        let alpha = 1.0 / (1.0 + (-at(opacity)).det_exp());
        let Some(p) = c.world_point(i).filter(|_| alpha > 1.0 / 255.0) else { continue };
        if !filter.keeps(i, p) {
            continue;
        }
        let Some(axes) = quaternion_axes(turn.map(|v| f64::from(at(v)))) else { continue };
        // Its axes in the design, each as long as its standard deviation: turned as the file has
        // it, stood up as the points were, then placed with the cloud.
        let mut placed = axes;
        for (axis, s) in placed.iter_mut().zip(&scale) {
            let long = f64::from(at(s)).det_exp() * mm;
            let [x, y, z] = c.up.stand(axis.map(|v| v * long));
            let a = apply_vector(&c.transform, Vec3::new(x, y, z));
            *axis = [a.x, a.y, a.z];
        }
        let covariance = covariance_of_axes(placed);
        let [r, g, b] = color.map(|v| solidcraft_engine::doc::point_cloud::byte(0.5 + SH0 * at(v)));
        let alpha = solidcraft_engine::doc::point_cloud::byte(alpha);
        splat_record(&mut out, [p.x as f32, p.y as f32, p.z as f32], covariance, [r, g, b, alpha]);
    }
    out
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use solidcraft_viewport_gpu::view::SPLAT_SIZE;

    const HEADER: &str = "ply\nformat ascii 1.0\nelement vertex 2\nproperty float x\nproperty float y\nproperty float z\n\
        property float f_dc_0\nproperty float f_dc_1\nproperty float f_dc_2\nproperty float opacity\n\
        property float scale_0\nproperty float scale_1\nproperty float scale_2\n\
        property float rot_0\nproperty float rot_1\nproperty float rot_2\nproperty float rot_3\nend_header\n";

    /// Centre, covariance (xx, xy, xz, yy, yz, zz) and colour of a record.
    fn read(r: &[u8]) -> ([f32; 3], [f32; 6], [u8; 4]) {
        let f = |o: usize| f32::from_le_bytes(r[o..o + 4].try_into().unwrap());
        let part = |k: usize| f32::from(i16::from_le_bytes(r[16 + 2 * k..18 + 2 * k].try_into().unwrap())) / 32767.0 * f(12);
        ([f(0), f(4), f(8)], std::array::from_fn(part), r[28..32].try_into().unwrap())
    }

    #[test]
    fn a_splat_file_is_drawn_as_splats_in_its_own_units_axes_and_colours() {
        let mut h = crate::scenario::Harness::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-splat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("two.ply");
        // One 20 × 10 × 10 mm (standard deviations) along x, red; one the same turned a quarter
        // about z, so long along y, half opaque green. The file is in metres.
        let (l, s) = (0.02f32.det_ln(), 0.01f32.det_ln());
        let q = std::f32::consts::FRAC_1_SQRT_2;
        let rows = format!("0 0 0 1.7725 -1.7725 -1.7725 20 {l} {s} {s} 1 0 0 0\n1 2 3 -1.7725 1.7725 -1.7725 0 {l} {s} {s} {q} 0 0 {q}\n");
        std::fs::write(&path, format!("{HEADER}{rows}")).unwrap();
        let r = h.app.run("pointcloud.insert", serde_json::json!({"path": path.to_string_lossy(), "units": "m"})).unwrap();
        let id = r["cloud"].as_u64().unwrap();
        let close = |a: [f32; 6], b: [f32; 6]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.1);

        let drawn = crate::point_clouds::gpu_clouds(&h.app, &h.ctx);
        assert_eq!((drawn[0].splats.len(), drawn[0].dots.len()), (2 * SPLAT_SIZE, 0), "splats, not dots");
        let (p, cov, c) = read(&drawn[0].splats[..SPLAT_SIZE]);
        assert_eq!((p, c), ([0.0; 3], [255, 0, 0, 255]));
        assert!(close(cov, [400.0, 0.0, 0.0, 100.0, 0.0, 100.0]), "{cov:?}");
        let (p, cov, c) = read(&drawn[0].splats[SPLAT_SIZE..]);
        assert_eq!((p, c), ([1000.0, 2000.0, 3000.0], [0, 255, 0, 128]));
        assert!(close(cov, [100.0, 0.0, 0.0, 400.0, 0.0, 100.0]), "turned: {cov:?}");

        // Y up: what was long along y stands along z.
        h.app.run("pointcloud.edit", serde_json::json!({"cloud": id, "up": "y"})).unwrap();
        let up = crate::point_clouds::gpu_clouds(&h.app, &h.ctx);
        let (p, cov, _) = read(&up[0].splats[SPLAT_SIZE..]);
        assert_eq!(p, [1000.0, -3000.0, 2000.0]);
        assert!(close(cov, [100.0, 0.0, 0.0, 100.0, 0.0, 400.0]), "stood up: {cov:?}");

        // A filter crops the splats; any other colouring shows the dots.
        h.app.run("pointcloud.edit", serde_json::json!({"cloud": id, "filters": [{"property": "x", "range": [500, 2000]}]})).unwrap();
        assert_eq!(crate::point_clouds::gpu_clouds(&h.app, &h.ctx)[0].splats.len(), SPLAT_SIZE);
        h.app.run("pointcloud.edit", serde_json::json!({"cloud": id, "color_by": "height"})).unwrap();
        let dots = crate::point_clouds::gpu_clouds(&h.app, &h.ctx);
        assert!(dots[0].splats.is_empty() && !dots[0].dots.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
