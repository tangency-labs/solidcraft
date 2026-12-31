//! Section and point-to-face queries on the fitted law fixtures. JSON lines
//! let the Python reference check geometry independently of the kernel.
use cad_geom::law::{Patch, Recipe, normal};
use serde_json::json;
use solidcore_record::{Plane, Vec3};
use solidcraft_kernel_solidcore as kernel;
use std::{env, error::Error};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> Result<()> {
    std::thread::Builder::new().stack_size(8 << 20).spawn(|| run().map_err(|e| e.to_string()))?.join().map_err(|_| "query worker failed")??;
    Ok(())
}

fn run() -> Result<()> {
    let mut args = env::args().skip(1);
    let recipe: Recipe = serde_json::from_str(&args.next().ok_or("missing recipe")?)?;
    let op = args.next().ok_or("missing query")?;
    let ring = matches!(recipe, Recipe::Torus { .. });
    let body = kernel::law_surface(recipe, if ring { [96, 64] } else { [32, 32] })?;
    match op.as_str() {
        "section" | "moved" => {
            let (shape, origin, x) = if op == "moved" {
                let shift = Vec3::new(2., -8., 4.);
                let rotated = kernel::transform(&body, shift, Vec3::ZERO, Vec3::Y, std::f64::consts::FRAC_PI_2)?;
                (rotated, shift, -Vec3::Z)
            } else {
                (body, Vec3::ZERO, Vec3::X)
            };
            let plane = Plane { origin, x, y: Vec3::Y };
            let fractions: Vec<_> = (0..=32).map(|i| f64::from(i) / 32.).collect();
            let sections = shape.plane_sections(&plane)?;
            if sections.is_empty() {
                return Err("missing plane section".into());
            }
            for (face, curve, range) in sections {
                let (length, samples) = solidcore_ops::curve::samples_at_fractions(&curve, Some(range), &fractions)?;
                let points: Vec<_> = samples.into_iter().map(|p| p.point).collect();
                println!("{}", json!({"face":face,"length":length,"points":points}));
            }
        }
        "project" => {
            let chart = recipe.chart(0).map_err(|e| format!("{e:?}"))?;
            let points = if ring { [(0.33, 0.28), (0., 1.1), (0., 0.)] } else { [(0.33, 0.28), (1., 0.23), (1., 1.)] };
            let faces: Vec<_> = (0..body.face_count()).collect();
            for (u, v) in points {
                let p = chart.derivatives(u, v).map_err(|e| format!("{e:?}"))?;
                let foot = p.map(|c| c.value);
                let n = normal(p).map_err(|e| format!("{e:?}"))?;
                let query = [0, 1, 2].map(|i| foot[i] + 0.1 * n[i]);
                let hit = body.closest_to_point(&faces, &[], query)?.ok_or("no foot point")?;
                println!("{}", json!({"uv":[u,v],"expected":foot,"normal":n,"query":query,"distance":hit.distance,"actual":hit.to}));
            }
        }
        _ => return Err("unknown query".into()),
    }
    Ok(())
}
