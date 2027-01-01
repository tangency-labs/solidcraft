//! Read a bounded curve or patch from standard input. Write a sampled
//! curve, a polynomial patch, or a checked multi-span surface net.

use cad_geom::law::{
    hermite,
    runtime::{Law, Parameter},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, Read};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    name: String,
    value: f64,
    bounds: [f64; 2],
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Surface {
        coordinates: [String; 3],
        u: [f64; 2],
        v: [f64; 2],
        parameters: Vec<Binding>,
        tolerance_mm: f64,
    },
    Patch {
        coordinates: [String; 3],
        u: [f64; 2],
        v: [f64; 2],
        parameters: Vec<Binding>,
    },
    Curve {
        coordinates: [String; 2],
        t: [f64; 2],
        parameters: Vec<Binding>,
    },
}

fn bindings(items: &[Binding]) -> Vec<Parameter<'_>> {
    items
        .iter()
        .map(|p| Parameter {
            name: &p.name,
            value: p.value,
            bounds: p.bounds,
        })
        .collect()
}

fn evaluate(request: Request) -> Result<Value, String> {
    match request {
        Request::Surface {
            coordinates,
            u,
            v,
            parameters,
            tolerance_mm,
        } => {
            let law = Law::parse(
                coordinates.each_ref().map(String::as_str),
                [u, v],
                &bindings(&parameters),
            )
            .map_err(|e| format!("{e:?}"))?;
            let chart = law.surface().map_err(|e| format!("{e:?}"))?;
            let fit = chart
                .fit(tolerance_mm)
                .map_err(|e| format!("Surface fit refused ({e:?})"))?;
            Ok(json!({
                "position_bound_mm":fit.position_bound, "spans":fit.spans,
                "net":{"control_points":fit.face.points, "degree":{"u":3,"v":3},
                       "knots":{"u":fit.face.u_knots,"v":fit.face.v_knots}}
            }))
        }
        Request::Patch {
            coordinates,
            u,
            v,
            parameters,
        } => {
            let law = Law::parse(
                coordinates.each_ref().map(String::as_str),
                [u, v],
                &bindings(&parameters),
            )
            .map_err(|e| format!("{e:?}"))?;
            if !law.is_bicubic() {
                return Err(
                    "A single patch requires polynomial degrees at most 3 in each variable".into(),
                );
            }
            let chart = law.surface().map_err(|e| format!("{e:?}"))?;
            let net = hermite(&chart, [u, v]).map_err(|e| format!("{e:?}"))?;
            Ok(json!({"control_points":net,"degree":{"u":3,"v":3}}))
        }
        Request::Curve {
            coordinates,
            t,
            parameters,
        } => {
            let law = Law::parse(
                coordinates.each_ref().map(String::as_str),
                [t],
                &bindings(&parameters),
            )
            .map_err(|e| format!("{e:?}"))?;
            law.validate_ranges().map_err(|e| format!("{e:?}"))?;
            let [start, end] = t;
            let mut samples = Vec::new();
            for i in 0..=120 {
                let at = match i {
                    0 => start,
                    120 => end,
                    _ => start + (end - start) * (f64::from(i) / 120.),
                };
                samples.push(law.point([at]).map_err(|e| format!("{e:?}"))?);
            }
            Ok(json!(samples))
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    io::stdin().take(16385).read_to_end(&mut bytes)?;
    if bytes.len() > 16384 {
        return Err("Request exceeds 16384 bytes".into());
    }
    let result = evaluate(serde_json::from_slice(&bytes)?)?;
    serde_json::to_writer(io::stdout().lock(), &result)?;
    Ok(())
}
