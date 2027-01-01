//! Exercise one fitted-body operation in isolation. Pass recipe JSON, the
//! independent volume in mm^3 and an operation. Probe fixtures are T1 and S1.
use cad_geom::law::Recipe;
use solidcore_record::Vec3;
use solidcraft_kernel_solidcore as kernel;
use std::{env, error::Error, f64::consts::PI, fs};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn check(body: &kernel::Body, volume: f64, shells: usize) -> Result<f64> {
    let faults = body.validity();
    let actual = kernel::measure_mass(body)?.volume;
    println!("faces={} shells={} volume_mm3={actual} faults={faults:?}", body.face_count(), body.shell_count());
    if body.is_surface() || body.shell_count() != shells || !faults.is_empty() || !actual.is_finite() || (actual / volume - 1.).abs() > 0.001 {
        return Err("solid failed topology or volume checks".into());
    }
    Ok(actual)
}

fn ray(body: &kernel::Body, x: f64, expected: &[f64]) -> Result<()> {
    let hits = body.face_hits_by_ray([x, 0., -80.], [0., 0., 1.])?;
    let mut heights: Vec<_> = hits.iter().map(|h| h.point[2]).collect();
    println!("vertical at x={x} heights={heights:?}");
    // Coincident hits on incident faces of a seam denote a single point.
    heights.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
    if heights.len() != expected.len() || heights.iter().zip(expected).any(|(a, b)| !a.is_finite() || (a - b).abs() > 0.005) {
        return Err("wrong ray intersections".into());
    }
    Ok(())
}

fn main() -> Result<()> {
    // Match the stack reserved for SolidCraft's Windows desktop and CLI.
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(|| run().map_err(|e| e.to_string()))?
        .join()
        .map_err(|_| "operation worker failed")??;
    Ok(())
}

fn run() -> Result<()> {
    let mut args = env::args().skip(1);
    let recipe: Recipe = serde_json::from_str(&args.next().ok_or("missing recipe")?)?;
    let volume: f64 = args.next().ok_or("missing reference volume")?.parse()?;
    let op = args.next().ok_or("missing probe")?;
    if !volume.is_finite() || volume <= 0. {
        return Err("invalid reference volume".into());
    }
    let torus = matches!(recipe, Recipe::Torus { .. });
    let faces = if torus { 16 } else { 6 };
    if op == "igs" || op == "step" {
        let data = fs::read_to_string(format!("model.{op}"))?;
        let incoming = if op == "igs" { kernel::iges_import(&data)? } else { kernel::step_import(&data)? };
        let [item] = incoming.bodies.as_slice() else { return Err("expected one solid".into()) };
        if !incoming.warnings.is_empty() || item.body.face_count() != faces {
            return Err(format!("unexpected topology or warnings {:?}", incoming.warnings).into());
        }
        check(&item.body, volume, 1)?;
        return Ok(());
    }
    let body = kernel::law_surface(recipe, if torus { [96, 64] } else { [32, 32] })?;
    let center = if torus { Vec3::new(30., 0., 0.) } else { Vec3::ZERO };
    match op.as_str() {
        "ray" if torus => {
            ray(&body, 0., &[])?;
            ray(&body, 30., &[-7., 7.])?;
        }
        "ray" => ray(&body, 0., &[-25., 25.])?,
        "rigid" => {
            let moved = kernel::transform(&body, Vec3::new(2., -8., 4.), Vec3::ZERO, Vec3::Y, 0.37)?;
            check(&moved, volume, 1)?;
        }
        "cavity" => {
            let original = check(&body, volume, 1)?;
            let cutter = kernel::sphere(center, 2.)?;
            let cut = kernel::boolean(&body, &cutter, kernel::BoolOp::Cut)?.ok_or("missing cut result")?;
            let removed = 32. * PI / 3.;
            let after = check(&cut, volume - removed, 2)?;
            let class = cut.classify_point(center)?;
            println!("removed_mm3={} cutter_center={class:?}", original - after);
            if (original - after - removed).abs() > 0.001 * removed || !matches!(class, kernel::PointClass::Outside) {
                return Err("cavity did not remove the expected material".into());
            }
        }
        "cap" if !torus => {
            let cutter = kernel::box_solid(Vec3::new(-60., -60., 0.), Vec3::new(60., 60., 60.))?;
            let cut = kernel::boolean(&body, &cutter, kernel::BoolOp::Cut)?.ok_or("missing half sphere")?;
            check(&cut, volume / 2., 1)?;
            let mut caps = 0;
            for index in 0..cut.face_count() {
                if cut.face_plane_normal(index)?.is_some() {
                    caps += 1;
                }
            }
            if caps != 1 {
                return Err(format!("expected one cap, found {caps}").into());
            }
        }
        _ => return Err("unknown operation or fixture".into()),
    }
    Ok(())
}
