//! A small reflection table in a right-handed surface frame. See docs/surface-samples.md.
//! The probes read actual cells. No interpolation, completion by symmetry or renderer is involved.
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

type Rgb = [f64; 3];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Table {
    source: String,
    conditions: String,
    kind: String,
    permission: String,
    unit: String,
    frame: String,
    tangent_deg: u16,
    linear_srgb: [[Option<Rgb>; 8]; 8],
}

/// The source stays separate from every derived value, including after a file round trip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Sample(#[serde(deserialize_with = "read")] Table);

fn read<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Table, D::Error> {
    use serde::de::Error;
    let t = Table::deserialize(d)?;
    for s in [&t.source, &t.conditions] {
        if s.trim().is_empty() || s.len() > 256 || s.chars().any(char::is_control) {
            return Err(D::Error::custom(
                "surface source and conditions each need 1 to 256 bytes of text",
            ));
        }
    }
    if !matches!(t.kind.as_str(), "synthetic" | "measured")
        || t.permission != "embed_and_redistribute"
    {
        return Err(D::Error::custom(
            "declare synthetic or measured data and permission to embed_and_redistribute",
        ));
    }
    if t.frame != "z_up_30_60" || !matches!(t.tangent_deg, 0 | 90 | 180 | 270) || t.unit != "sr^-1"
    {
        return Err(D::Error::custom(
            "expected z_up_30_60, a tangent of 0, 90, 180 or 270 degrees and sr^-1",
        ));
    }
    let mut values = t.linear_srgb.iter().flatten().flatten();
    if values.clone().next().is_none() || values.any(|v| v.iter().any(|x| !(0.0..=1e6).contains(x)))
    {
        return Err(D::Error::custom(
            "supply at least one RGB reading, each channel finite in 0 through 1000000 per steradian",
        ));
    }
    Ok(t)
}

/// Linear RGB radiance for unit white illumination along the viewing ray.
#[derive(Debug, Serialize)]
pub struct Probe {
    /// Source index, used for both incident and outgoing directions.
    pub index: usize,
    /// Absent if the table has no reading at this angle.
    pub sample: Option<Rgb>,
    /// Lambertian prediction, independent of the source cell at this angle.
    pub diffuse: Option<Rgb>,
}

/// All indices refer to the unrotated table. Missing evidence is never a successful check.
#[derive(Debug, Serialize)]
pub struct Analysis {
    /// Incident and outgoing indices of cells without a reading.
    pub missing: Vec<[usize; 2]>,
    /// Number of distinct off-diagonal pairs with readings in both directions.
    pub reciprocal_pairs: usize,
    /// Largest absolute channel difference across those pairs, in inverse steradians.
    pub max_reciprocity_error: Option<f64>,
    /// Projected solid-angle integral for each complete incident row.
    pub hemispherical_reflectance: [Option<Rgb>; 8],
    /// Number of observed off-diagonal cells used for the diffuse fit.
    pub training_pairs: usize,
    /// Fitted Lambertian RGB reflectance clamped to the unit interval, if available.
    pub diffuse_reflectance: Option<Rgb>,
    /// Number of observed diagonal cells excluded from the fit.
    pub withheld_pairs: usize,
    /// Root mean square error across withheld RGB channels, in inverse steradians.
    pub withheld_rmse: Option<f64>,
    /// A flat coupon viewed at 30 degrees from four compass points.
    pub flat: [Probe; 4],
    /// Four normal tilts across a cylindrical edge, from −60 to +60 degrees.
    pub edge: [Probe; 4],
}

impl Sample {
    /// User-supplied origin of the reflection table.
    pub fn source(&self) -> &str {
        &self.0.source
    }
    /// Conditions under which the readings were taken or generated.
    pub fn conditions(&self) -> &str {
        &self.0.conditions
    }
    /// Whether the source declares generated readings.
    pub fn synthetic(&self) -> bool {
        self.0.kind == "synthetic"
    }
    /// Rotation of the surface tangent in degrees about the local positive Z axis.
    pub fn tangent_deg(&self) -> u16 {
        self.0.tangent_deg
    }

    /// The two rings partition sin²(theta) equally. For a constant response
    /// the eight projected solid angles sum to pi, the exact Lambertian integral.
    pub fn analyze(&self) -> Analysis {
        let grid = &self.0.linear_srgb;
        let mut missing = Vec::new();
        let mut reciprocal_pairs = 0;
        let mut worst = 0.0_f64;
        let mut energy = [None; 8];
        let mut sum = [0.0; 3];
        let mut training_pairs = 0;
        for (i, row) in grid.iter().enumerate() {
            let mut integral = [0.0; 3];
            for (j, cell) in row.iter().enumerate() {
                let Some(rgb) = cell else {
                    missing.push([i, j]);
                    continue;
                };
                for c in 0..3 {
                    integral[c] += rgb[c] * (PI / 8.0);
                    if i != j {
                        sum[c] += rgb[c];
                    }
                }
                if i != j {
                    training_pairs += 1;
                }
                if i < j
                    && let Some(back) = grid[j][i]
                {
                    reciprocal_pairs += 1;
                    for c in 0..3 {
                        worst = worst.max((rgb[c] - back[c]).abs());
                    }
                }
            }
            if row.iter().all(Option::is_some) {
                energy[i] = Some(integral);
            }
        }
        // Least squares over observed off-diagonal cells only. Hold out ALL probe directions.
        let rho = (training_pairs > 0)
            .then(|| sum.map(|v| (PI * v / training_pairs as f64).clamp(0.0, 1.0)));
        let mut withheld_pairs = 0;
        let mut squares = 0.0;
        for (i, row) in grid.iter().enumerate() {
            if let Some(rgb) = row[i] {
                withheld_pairs += 1;
                if let Some(fit) = rho {
                    for c in 0..3 {
                        let error = rgb[c] - fit[c] / PI;
                        squares += error * error;
                    }
                }
            }
        }
        let turn = usize::from(self.0.tangent_deg / 90);
        let probe = |world: usize| {
            let index = world / 4 * 4 + (world + 4 - turn) % 4;
            let cosine = if world < 4 { libm::sqrt(0.75) } else { 0.5 };
            Probe {
                index,
                sample: grid[index][index].map(|v| v.map(|c| c * cosine)),
                diffuse: rho.map(|v| v.map(|c| c * cosine / PI)),
            }
        };
        Analysis {
            missing,
            reciprocal_pairs,
            max_reciprocity_error: (reciprocal_pairs > 0).then_some(worst),
            hemispherical_reflectance: energy,
            training_pairs,
            diffuse_reflectance: rho,
            withheld_pairs,
            withheld_rmse: (rho.is_some() && withheld_pairs > 0)
                .then(|| libm::sqrt(squares / (3 * withheld_pairs) as f64)),
            flat: [0, 1, 2, 3].map(probe),
            edge: [4, 0, 2, 6].map(probe),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn diffuse() -> Value {
        let grid = [[[0.5 / PI; 3]; 8]; 8];
        json!({"source":"Analytic grey","conditions":"white light","kind":"synthetic","permission":"embed_and_redistribute",
            "unit":"sr^-1","frame":"z_up_30_60","tangent_deg":0,"linear_srgb":grid})
    }

    fn analyze(v: &Value) -> Analysis {
        serde_json::from_value::<Sample>(v.clone())
            .unwrap()
            .analyze()
    }

    #[test]
    fn half_reflecting_diffuser_is_invariant() {
        let mut v = diffuse();
        let a = analyze(&v);
        assert_eq!(
            (a.training_pairs, a.withheld_pairs, a.reciprocal_pairs),
            (56, 8, 28)
        );
        assert_eq!(a.max_reciprocity_error, Some(0.0));
        assert!(a.withheld_rmse.unwrap() < 1e-14);
        for row in a.hemispherical_reflectance {
            assert!(row.unwrap().iter().all(|v| (v - 0.5).abs() < 1e-14));
        }
        v["tangent_deg"] = json!(90);
        let b = analyze(&v);
        assert_eq!(a.edge.map(|p| p.sample), b.edge.map(|p| p.sample));
        assert_eq!(a.flat.map(|p| p.sample), b.flat.map(|p| p.sample));
    }

    #[test]
    fn rotating_the_tangent_moves_the_lobe_without_fitting_the_test_angles() {
        let mut v = diffuse();
        v["linear_srgb"][0][0] = json!([1.0, 1.0, 1.0]);
        let a = analyze(&v);
        v["tangent_deg"] = json!(90);
        let s: Sample = serde_json::from_value(v.clone()).unwrap();
        let b = s.analyze();
        assert_eq!(
            serde_json::to_value(s).unwrap()["linear_srgb"],
            v["linear_srgb"]
        );
        assert_eq!(a.flat[0].sample, b.flat[1].sample);
        assert!(a.flat[0].sample.unwrap()[0] > b.flat[0].sample.unwrap()[0]);
        assert!(a.edge[1].sample.unwrap()[0] > b.edge[1].sample.unwrap()[0]);
        assert!((a.diffuse_reflectance.unwrap()[0] - 0.5).abs() < 1e-14);
        assert!((a.withheld_rmse.unwrap() - (1.0 - 0.5 / PI) / libm::sqrt(8.0)).abs() < 1e-14);
    }

    #[test]
    fn missing_readings_are_neither_zero_nor_a_pass() {
        let mut v = diffuse();
        v["linear_srgb"][0][0] = Value::Null;
        v["linear_srgb"][1][2] = json!([4, 0, 0]);
        let a = analyze(&v);
        assert_eq!(a.missing, [[0, 0]]);
        assert!(a.hemispherical_reflectance[0].is_none() && a.flat[0].sample.is_none());
        assert!(a.hemispherical_reflectance[1].unwrap()[0] > 1.0);
        assert!(a.max_reciprocity_error.unwrap() > 3.0);
        let empty = [[Option::<Rgb>::None; 8]; 8];
        v["linear_srgb"] = json!(empty);
        assert!(serde_json::from_value::<Sample>(v.clone()).is_err());
        v["linear_srgb"][0][0] = json!([0, 0, 0]);
        let a = analyze(&v);
        assert!(
            a.diffuse_reflectance.is_none()
                && a.withheld_rmse.is_none()
                && a.max_reciprocity_error.is_none()
        );
    }

    #[test]
    fn rejects_bad_contracts_before_evaluation() {
        for (key, value) in [
            ("source", json!("  ")),
            ("conditions", json!("x".repeat(257))),
            ("kind", json!("unknown")),
            ("permission", json!("view_only")),
            ("unit", json!("lux")),
            ("frame", json!("left")),
            ("tangent_deg", json!(45)),
            ("linear_srgb", json!([])),
        ] {
            let mut v = diffuse();
            v[key] = value;
            assert!(serde_json::from_value::<Sample>(v).is_err(), "{key}");
        }
        for bad in [
            json!([-1, 0, 0]),
            json!([0, 0, 1000001]),
            json!([1, 2]),
            json!([1, "NaN", 2]),
        ] {
            let mut v = diffuse();
            v["linear_srgb"][0][0] = bad;
            assert!(serde_json::from_value::<Sample>(v).is_err());
        }
    }
}
