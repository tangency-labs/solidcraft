//! Point clouds that are Gaussian splats (a 3D Gaussian splatting PLY): their points carry a
//! size, a turn, an opacity and a colour as properties, which the PLY reader keeps like any
//! other. Coloured by the file's colours they are drawn as splats; coloured any other way, or
//! where the view can't draw splats, as the dots every cloud is.

use solidcraft_engine::doc::apply_vector;
use solidcraft_engine::doc::point_cloud::{ColorBy, On, PointCloud, unit_scale};
use solidcraft_viewport_gpu::view::splat_record;

use cad_geom::affine::quaternion_axes;
use cad_geom::covariance::{covariance_factor, covariance_of_axes};
use cad_geom::det::DetMath;
use cad_geom::vector::scaled;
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

/// Whether `c` is drawn as splats, by a viewport that can: it has their properties, is shown in the
/// file's colours and is points alone (segments and triangles are drawn with the dots).
pub(crate) fn drawn_as_splats(c: &PointCloud) -> bool {
    !cfg!(target_arch = "wasm32")
        && c.color_by == ColorBy::File
        && c.complex.segment_count() == 0
        && c.complex.triangle_count() == 0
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
    let filter = c.view_filter();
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
            let [x, y, z] = c.up.stand(scaled(*axis, long));
            let a = apply_vector(&c.transform, Vec3::new(x, y, z));
            *axis = [a.x, a.y, a.z];
        }
        let shape = covariance_factor(covariance_of_axes(placed));
        // The file's own colours where it has them, as the dots take them.
        let [r, g, b] = c.colors.get(i).unwrap_or_else(|| color.map(|v| solidcraft_engine::doc::point_cloud::byte(0.5 + SH0 * at(v))));
        let alpha = solidcraft_engine::doc::point_cloud::byte(alpha);
        splat_record(&mut out, [p.x as f32, p.y as f32, p.z as f32], shape, [r, g, b, alpha]);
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
        let part = |k: usize| f64::from(i16::from_le_bytes(r[16 + 2 * k..18 + 2 * k].try_into().unwrap())) / 32767.0 * f64::from(f(12));
        let columns = [[part(0), part(1), part(3)], [0.0, part(2), part(4)], [0.0, 0.0, part(5)]];
        ([f(0), f(4), f(8)], cad_geom::covariance::covariance_of_axes(columns).map(|v| v as f32), r[28..32].try_into().unwrap())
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

        // So does a device that can't draw splats, until one that can takes its place.
        h.app.run("pointcloud.edit", serde_json::json!({"cloud": id, "color_by": "file", "filters": []})).unwrap();
        let kinds = |h: &crate::scenario::Harness| {
            let drawn = crate::point_clouds::gpu_clouds(&h.app, &h.ctx);
            (drawn[0].splats.is_empty(), drawn[0].dots.is_empty())
        };
        h.app.viewport.no_splats = true;
        assert_eq!(kinds(&h), (true, false));
        h.app.viewport.no_splats = false;
        assert_eq!(kinds(&h), (false, true));

        // A filter that plays crops them where it is now.
        let mut c = h.app.session.doc.point_clouds[0].clone();
        c.filters = vec![solidcraft_engine::doc::point_cloud::Filter {
            property: "x".into(),
            keep: solidcraft_engine::doc::point_cloud::Keep::Range { range: [0.0, 0.0] },
        }];
        assert_eq!(super::records(&c).len(), SPLAT_SIZE);
        let live = crate::point_clouds::as_drawn(&c, |_| Some([0.0, 5000.0]));
        assert_eq!(super::records(&live).len(), 2 * SPLAT_SIZE);

        // The file's own colours come before its harmonics; with edges it is drawn as it was.
        let colored = HEADER.replace("end_header", "property uchar red\nproperty uchar green\nproperty uchar blue\nend_header");
        let rows = format!("0 0 0 0 0 0 20 {l} {s} {s} 1 0 0 0 10 20 30\n1 0 0 0 0 0 20 {l} {s} {s} 1 0 0 0 10 20 30\n");
        std::fs::write(&path, format!("{colored}{rows}")).unwrap();
        h.app.run("pointcloud.insert", serde_json::json!({"path": path.to_string_lossy()})).unwrap();
        let edge = colored.replace("end_header", "element edge 1\nproperty int vertex1\nproperty int vertex2\nend_header");
        std::fs::write(&path, format!("{edge}{rows}0 1\n")).unwrap();
        h.app.run("pointcloud.insert", serde_json::json!({"path": path.to_string_lossy()})).unwrap();
        let drawn = crate::point_clouds::gpu_clouds(&h.app, &h.ctx);
        assert_eq!(read(&drawn[1].splats[..SPLAT_SIZE]).2, [10, 20, 30, 255]);
        assert!(drawn[2].splats.is_empty() && !drawn[2].segments.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A needle 10,000 times as long as it is thick is as thin from its end once packed: the
    /// covariance's own numbers rounded to 16 bits made its variance there negative.
    #[test]
    fn a_needle_turned_any_way_keeps_its_thickness_when_packed() {
        use cad_geom::covariance::{covariance_factor, covariance_of_axes};
        use cad_geom::vector::{dot, non_negative_sqrt, scaled};
        for turn in [[1.0, 0.0, 0.0, 0.0], [0.9, -0.3, 0.5, 0.2], [0.1, 0.7, -0.4, 0.6]] {
            let [x, y, z] = cad_geom::affine::quaternion_axes(turn).unwrap();
            let c = covariance_of_axes([scaled(x, 100.0), scaled(y, 0.01), scaled(z, 0.01)]);
            let mut out = Vec::new();
            assert!(super::splat_record(&mut out, [0.0; 3], covariance_factor(c), [255; 4]));
            let part = |k: usize| f64::from(i16::from_le_bytes(out[16 + 2 * k..18 + 2 * k].try_into().unwrap())) / 32767.0;
            let size = f64::from(f32::from_le_bytes(out[12..16].try_into().unwrap()));
            for (across, thick) in [(y, 0.01), (z, 0.01), (x, 100.0)] {
                let seen = [[part(0), part(1), part(3)], [0.0, part(2), part(4)], [0.0, 0.0, part(5)]].map(|l| dot(l, across) * size);
                let got = non_negative_sqrt(dot(seen, seen));
                assert!((got - thick).abs() < 0.005 * (1.0 + thick / 10.0), "{turn:?}: {got} for {thick}");
            }
        }
    }
}
