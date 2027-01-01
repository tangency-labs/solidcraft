//! Reference mesh for comparison with the CAD export. Samples the compiled
//! formula directly. Coordinates are millimetres and endpoints wrap exactly.
use cad_geom::{
    law::{Patch, Recipe, fit},
    vector::{cross, unit},
};
use std::{
    env,
    f64::consts::TAU,
    fs::File,
    io::{BufWriter, Write},
};

fn triangle(w: &mut impl Write, [a, b, c]: [[f64; 3]; 3]) -> std::io::Result<()> {
    let diff = |[x, y, z]: [f64; 3], [i, j, k]: [f64; 3]| [x - i, y - j, z - k];
    let n = unit(cross(diff(b, a), diff(c, a)))
        .ok_or_else(|| std::io::Error::other("degenerate triangle"))?;
    for v in [n, a, b, c].into_iter().flatten() {
        w.write_all(&(v as f32).to_le_bytes())?;
    }
    w.write_all(&[0, 0])
}
fn main() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let recipe: Recipe =
        serde_json::from_str(&args.next().ok_or("missing recipe")?).map_err(|e| e.to_string())?;
    let out = args.next().ok_or("missing output")?;
    let ring = matches!(recipe, Recipe::Torus { .. });
    // Expose the pre-sewing nets for an independent check of the two CAD
    // writers. No topology, import, or interchange code participates here.
    if out == "--controls" {
        let counts = if ring { [96, 64] } else { [32, 32] };
        let faces = fit(recipe, counts).map_err(|e| format!("{e:?}"))?;
        let nets: Vec<_> = faces
            .into_iter()
            .map(|f| (f.u_knots, f.v_knots, f.points))
            .collect();
        let mut output = BufWriter::new(std::io::stdout().lock());
        serde_json::to_writer(&mut output, &nets).map_err(|e| e.to_string())?;
        return output.flush().map_err(|e| e.to_string());
    }
    let (faces, nu, nv): (u8, u32, u32) = if ring { (1, 384, 192) } else { (6, 128, 128) };
    recipe.chart(0).map_err(|e| format!("{e:?}"))?;
    let mut w = BufWriter::new(File::create_new(out).map_err(|e| e.to_string())?);
    w.write_all(&[0; 80])
        .and_then(|()| w.write_all(&(2 * u32::from(faces) * nu * nv).to_le_bytes()))
        .map_err(|e| e.to_string())?;
    for f in 0..faces {
        let p = recipe.chart(f).map_err(|e| format!("{e:?}"))?;
        let parameter = |i, n| {
            let q = f64::from(i) / f64::from(n);
            if ring {
                if i == n { 0. } else { TAU * q }
            } else {
                2. * q - 1.
            }
        };
        let pt = |i, j| {
            p.point(parameter(i, nu), parameter(j, nv))
                .map_err(|e| format!("{e:?}"))
        };
        for i in 0..nu {
            for j in 0..nv {
                let a = pt(i, j)?;
                let b = pt(i + 1, j)?;
                let c = pt(i + 1, j + 1)?;
                let d = pt(i, j + 1)?;
                triangle(&mut w, [a, b, c])
                    .and_then(|()| triangle(&mut w, [a, c, d]))
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    w.flush().map_err(|e| e.to_string())
}
