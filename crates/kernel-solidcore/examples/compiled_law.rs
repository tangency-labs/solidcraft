//! Diagnostic for the fitted route. Run in a fresh output directory.
//! Arguments are a versioned JSON recipe and its independent reference volume.
use cad_geom::law::Recipe;
use solidcraft_kernel_solidcore as kernel;
use std::{env, fs, io::Write};

fn verify(body: &kernel::Body, expected: f64) -> Result<(), String> {
    let faults = body.validity();
    if body.is_surface() || body.shell_count() != 1 || !faults.is_empty() {
        return Err(format!("expected one closed solid, got {} shells and faults {faults:?}", body.shell_count()));
    }
    let mass = kernel::measure_mass(body).map_err(|e| format!("{e:?}"))?;
    println!("faces={} shells={} volume_mm3={}", body.face_count(), body.shell_count(), mass.volume);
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
        _ => [32, 32],
    };
    let body = kernel::law_surface(recipe, counts).map_err(|e| format!("{e:?}"))?;
    let expected_faces = if matches!(recipe, Recipe::Torus { .. }) { 16 } else { 6 };
    if body.face_count() != expected_faces {
        return Err(format!("expected {expected_faces} fitted faces, got {}", body.face_count()));
    }
    eprintln!("Fitted {} faces", body.face_count());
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
    }
    eprintln!("Measuring sewn body");
    verify(&body, expected)?;
    for path in ["model.igs", "model.step"] {
        let step = path.ends_with(".step");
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
