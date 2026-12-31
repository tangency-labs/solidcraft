//! Diagnostic for the fitted route. Run in a fresh output directory.
//! Arguments are a versioned JSON recipe and its independent reference volume.
use cad_geom::{
    bezier::{HPoint, SpaceBezier},
    law::{Error, Recipe, visit_grid},
};
use solidcraft_kernel_solidcore::{self as kernel, EdgeSpec, FaceSpec, SurfSpec};
use std::{env, fs, io::Write};

fn span(row: [[f64; 3]; 4]) -> Result<SpaceBezier, Error> {
    SpaceBezier::new(&row.map(|x| HPoint::weighted(x.into(), 1.))).ok_or(Error::Parameters)
}
fn face(net: [[[f64; 3]; 4]; 4]) -> Result<FaceSpec, Error> {
    let [a, b, c, d] = net;
    let rows = vec![span(a)?, span(b)?, span(c)?, span(d)?];
    let [[a0, _, _, a3], [b0, _, _, b3], [c0, _, _, c3], [d0, _, _, d3]] = net;
    let edge = |s| EdgeSpec::Rational(Box::new(s));
    let boundary = vec![edge(span([a0, b0, c0, d0])?), edge(span(d)?), edge(span([a3, b3, c3, d3])?).reversed(), edge(span(a)?).reversed()];
    Ok(FaceSpec { loops: vec![boundary], surface: SurfSpec::Patch { rows }, probe: None })
}
fn verify(body: &kernel::Body, expected: f64) -> Result<(), String> {
    let mass = kernel::measure_mass(body).map_err(|e| format!("{e:?}"))?;
    println!("volume_mm3={}", mass.volume);
    if !mass.volume.is_finite() || (mass.volume / expected - 1.).abs() > 0.001 {
        return Err("volume outside CAD tolerance".into());
    }
    Ok(())
}
fn main() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let recipe: Recipe = serde_json::from_str(&args.next().ok_or("missing recipe")?).map_err(|e| e.to_string())?;
    let expected = args.next().ok_or("missing volume")?.parse::<f64>().map_err(|e| e.to_string())?;
    if !expected.is_finite() || expected <= 0. {
        return Err("invalid volume".into());
    }
    let counts = match recipe {
        Recipe::Torus { .. } => [96, 64],
        Recipe::Sphere { .. } => [32, 32],
    };
    let mut faces = Vec::new();
    visit_grid(recipe, counts, |_, _, net| {
        faces.push(face(net)?);
        Ok(())
    })
    .map_err(|e| format!("{e:?}"))?;
    eprintln!("Sewing {} faces", faces.len());
    let body = kernel::sew(&faces).map_err(|e| format!("{e:?}"))?;
    eprintln!("Measuring sewn body");
    verify(&body, expected)?;
    for path in ["model.igs", "model.step"] {
        eprintln!("Writing {path}");
        let step = path.ends_with(".step");
        let text = if step {
            kernel::step_export(&[&body], "SolidCraft")
        } else {
            let item = kernel::ExportBody { name: "Law".into(), body: &body, color: body.color() };
            kernel::iges_export_bodies(&[item], &kernel::StepHeader::default())
        }
        .map_err(|e| format!("{path} {e:?}"))?;
        fs::File::create_new(path).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| e.to_string())?;
        eprintln!("Reopening {path}");
        let data = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let read = if step { kernel::step_import(&data) } else { kernel::iges_import(&data) }.map_err(|e| format!("{path} {e:?}"))?;
        if !read.warnings.is_empty() {
            return Err(format!("{path} {:?}", read.warnings));
        }
        let [item] = read.bodies.as_slice() else { return Err(format!("{path} expected one body")) };
        verify(&item.body, expected)?;
    }
    Ok(())
}
