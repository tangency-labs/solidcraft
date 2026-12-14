//! A look's procedural pattern as a design saves it: one parameterised model (a field of noise,
//! rings or bands, bent by layered noise, coloured through stops, with detail layers and a fibre
//! relief), a direction and a scale. Wood, marble or brushed metal are parameter sets of it:
//! nothing here knows a material. Reading one checks every number, so a hostile file cannot
//! hand the display a value it was not written for.

use serde::{Deserialize, Serialize};

/// The most bends, colour stops and detail layers a pattern has.
pub const MAX_WARPS: usize = 2;
pub const MAX_STOPS: usize = 4;
pub const MAX_LAYERS: usize = 3;

/// What the pattern's base field is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Field {
    /// Smooth noise, stretched along the direction.
    #[default]
    Noise,
    /// Rings about the direction.
    Rings,
    /// Flat bands stacked across the direction.
    Bands,
}

/// How a pattern is laid on a body, where it is not laid in the body's own frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// Along the longest side of the body's box, about the box's middle: the pattern's
    /// direction is that side, and `direction` is not read.
    Longest,
}

/// A bend of the field: noise that moves each point across the direction.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Warp {
    /// How far a point moves, mm.
    pub amount_mm: f64,
    /// The size of one bend across the direction, mm.
    pub size_mm: f64,
    /// How many times longer a bend is along the direction.
    #[serde(default = "one")]
    pub stretch: f64,
}

/// A colour of the field at a position through its period (0: start, 1: end).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stop {
    pub color: [u8; 3],
    pub at: f64,
}

/// A detail layer: flecks of one colour laid over the field.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    pub color: [u8; 3],
    /// How strongly the layer shows, 0…1.
    pub strength: f64,
    /// The size of one fleck across the direction, mm.
    pub size_mm: f64,
    /// How many times longer a fleck is along the direction.
    #[serde(default = "one")]
    pub stretch: f64,
    /// How much of the surface the layer covers, 0…1.
    pub cover: f64,
}

/// A procedural pattern on a look. Lengths are in mm at `scale` 1, in the body's own frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Wire")]
pub struct Pattern {
    pub field: Field,
    /// 0…16777215.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub seed: u32,
    /// The field's period (rings, bands) or feature size (noise), mm.
    pub period_mm: f64,
    /// 0: the field rises and falls evenly through a period; 1: it climbs late and drops at once.
    #[serde(default)]
    pub edge: f64,
    /// How many times longer the pattern's features are along its direction.
    #[serde(default = "one")]
    pub stretch: f64,
    /// How uneven the periods are, 0…1.
    #[serde(default)]
    pub jitter: f64,
    /// The fibre relief's depth, mm (0: a smooth surface).
    #[serde(default)]
    pub relief_mm: f64,
    /// The size of one fibre across the direction, mm.
    #[serde(default = "one")]
    pub fibre_mm: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warps: Vec<Warp>,
    /// One to four, in rising `at`.
    pub stops: Vec<Stop>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<Layer>,
    /// Roughness at the field's start and at its end.
    #[serde(default = "even_roughness")]
    pub roughness: [f64; 2],
    /// The direction the pattern runs along, in the body's own frame (any length but zero).
    #[serde(default = "along_x")]
    pub direction: [f64; 3],
    /// How many times larger than its lengths the pattern is drawn.
    #[serde(default = "one")]
    pub scale: f64,
    /// Laid on each body by its box (`None`: in the body's own frame, along `direction`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<Fit>,
    /// Where the pattern's own origin lies from the frame's (the body's own, or its box's
    /// middle), mm along the pattern's axes: its direction, then the two across it.
    #[serde(default, skip_serializing_if = "is_origin")]
    pub origin_mm: [f64; 3],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    field: Field,
    #[serde(default)]
    seed: u32,
    period_mm: f64,
    #[serde(default)]
    edge: f64,
    #[serde(default = "one")]
    stretch: f64,
    #[serde(default)]
    jitter: f64,
    #[serde(default)]
    relief_mm: f64,
    #[serde(default = "one")]
    fibre_mm: f64,
    #[serde(default)]
    warps: Vec<Warp>,
    stops: Vec<Stop>,
    #[serde(default)]
    layers: Vec<Layer>,
    #[serde(default = "even_roughness")]
    roughness: [f64; 2],
    #[serde(default = "along_x")]
    direction: [f64; 3],
    #[serde(default = "one")]
    scale: f64,
    #[serde(default)]
    fit: Option<Fit>,
    #[serde(default)]
    origin_mm: [f64; 3],
}

fn one() -> f64 {
    1.0
}

fn is_origin(v: &[f64; 3]) -> bool {
    *v == [0.0; 3]
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

fn even_roughness() -> [f64; 2] {
    [0.5, 0.5]
}

fn along_x() -> [f64; 3] {
    [1.0, 0.0, 0.0]
}

/// `value` when it is a number from `low` to `high`, else what is wrong with `name`.
fn within(name: &str, value: f64, low: f64, high: f64) -> Result<f64, String> {
    if value.is_finite() && (low..=high).contains(&value) { Ok(value) } else { Err(format!("`pattern.{name}` must be from {low} to {high}")) }
}

impl TryFrom<Wire> for Pattern {
    type Error = String;
    fn try_from(w: Wire) -> Result<Self, Self::Error> {
        Pattern {
            field: w.field,
            seed: w.seed,
            period_mm: w.period_mm,
            edge: w.edge,
            stretch: w.stretch,
            jitter: w.jitter,
            relief_mm: w.relief_mm,
            fibre_mm: w.fibre_mm,
            warps: w.warps,
            stops: w.stops,
            layers: w.layers,
            roughness: w.roughness,
            direction: w.direction,
            scale: w.scale,
            fit: w.fit,
            origin_mm: w.origin_mm,
        }
        .checked()
    }
}

impl Pattern {
    /// The pattern when every number of it is one the display takes, else what is wrong.
    pub fn checked(self) -> Result<Self, String> {
        if self.seed > 0x00ff_ffff {
            return Err("`pattern.seed` must be from 0 to 16777215".into());
        }
        within("period_mm", self.period_mm, 0.01, 10_000.0)?;
        within("edge", self.edge, 0.0, 1.0)?;
        within("stretch", self.stretch, 0.01, 1000.0)?;
        within("jitter", self.jitter, 0.0, 1.0)?;
        within("relief_mm", self.relief_mm, 0.0, 5.0)?;
        within("fibre_mm", self.fibre_mm, 0.01, 100.0)?;
        within("scale", self.scale, 0.001, 1000.0)?;
        for along in self.origin_mm {
            within("origin_mm", along, -1e6, 1e6)?;
        }
        if self.warps.len() > MAX_WARPS {
            return Err(format!("`pattern.warps` holds at most {MAX_WARPS}"));
        }
        for warp in &self.warps {
            within("warps.amount_mm", warp.amount_mm, 0.0, 1000.0)?;
            within("warps.size_mm", warp.size_mm, 0.01, 10_000.0)?;
            within("warps.stretch", warp.stretch, 0.01, 1000.0)?;
        }
        if self.stops.is_empty() || self.stops.len() > MAX_STOPS {
            return Err(format!("`pattern.stops` holds 1 to {MAX_STOPS} colours"));
        }
        let mut last = 0.0;
        for stop in &self.stops {
            if within("stops.at", stop.at, 0.0, 1.0)? < last {
                return Err("`pattern.stops` must be in rising `at`".into());
            }
            last = stop.at;
        }
        if self.layers.len() > MAX_LAYERS {
            return Err(format!("`pattern.layers` holds at most {MAX_LAYERS}"));
        }
        for layer in &self.layers {
            within("layers.strength", layer.strength, 0.0, 1.0)?;
            within("layers.size_mm", layer.size_mm, 0.01, 10_000.0)?;
            within("layers.stretch", layer.stretch, 0.01, 1000.0)?;
            within("layers.cover", layer.cover, 0.0, 1.0)?;
        }
        for roughness in self.roughness {
            within("roughness", roughness, 0.0, 1.0)?;
        }
        let length = self.direction.iter().map(|v| v * v).sum::<f64>().sqrt();
        if !length.is_finite() || !(1e-9..=1e9).contains(&length) {
            return Err("`pattern.direction` must be a direction: three numbers, not all zero".into());
        }
        Ok(self)
    }

    /// The pattern's frame: its direction and two directions square to it and to each other,
    /// each one long. The same direction always gives the same frame.
    pub fn frame(&self) -> [[f64; 3]; 3] {
        Self::frame_along(self.direction)
    }

    /// The frame of a pattern that runs along `direction`.
    pub fn frame_along(direction: [f64; 3]) -> [[f64; 3]; 3] {
        let [x, y, z] = direction;
        let length = (x * x + y * y + z * z).sqrt();
        let along = if length.is_finite() && length > 0.0 { [x / length, y / length, z / length] } else { along_x() };
        // Square to the direction: from the axis the direction leans on least.
        let least = if along[0].abs() <= along[1].abs() && along[0].abs() <= along[2].abs() {
            [1.0, 0.0, 0.0]
        } else if along[1].abs() <= along[2].abs() {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let side = cross(along, least);
        let side_length = (side[0] * side[0] + side[1] * side[1] + side[2] * side[2]).sqrt().max(1e-12);
        let side = side.map(|v| v / side_length);
        [along, side, cross(along, side)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn plain() -> serde_json::Value {
        json!({ "field": "rings", "period_mm": 4.0, "stops": [{ "color": [200, 160, 110], "at": 0.0 }, { "color": [120, 80, 40], "at": 1.0 }] })
    }

    #[test]
    fn a_pattern_round_trips_and_leaves_its_defaults_out() {
        let pattern: Pattern = serde_json::from_value(plain()).unwrap();
        assert_eq!(pattern.direction, [1.0, 0.0, 0.0]);
        assert_eq!(pattern.scale, 1.0);
        let saved = serde_json::to_value(&pattern).unwrap();
        assert!(saved.get("warps").is_none() && saved.get("layers").is_none() && saved.get("seed").is_none());
        assert!(saved.get("fit").is_none() && saved.get("origin_mm").is_none());
        assert_eq!(serde_json::from_value::<Pattern>(saved).unwrap(), pattern);
    }

    #[test]
    fn a_hostile_pattern_is_refused() {
        let with = |key: &str, value: serde_json::Value| {
            let mut v = plain();
            v[key] = value;
            serde_json::from_value::<Pattern>(v)
        };
        for (key, value) in [
            ("period_mm", json!(0.0)),
            ("period_mm", json!(1e300)),
            ("period_mm", json!(-4.0)),
            ("edge", json!(2.0)),
            ("stretch", json!(0.0)),
            ("jitter", json!(-1.0)),
            ("relief_mm", json!(1e9)),
            ("fibre_mm", json!(0.0)),
            ("scale", json!(0.0)),
            ("seed", json!(16_777_216)),
            ("direction", json!([0.0, 0.0, 0.0])),
            ("direction", json!([1e300, 1e300, 1e300])),
            ("roughness", json!([0.5, 7.0])),
            ("stops", json!([])),
            ("stops", json!([{ "color": [0, 0, 0], "at": 0.9 }, { "color": [0, 0, 0], "at": 0.1 }])),
            ("stops", json!(vec![json!({ "color": [0, 0, 0], "at": 0.0 }); 5])),
            ("warps", json!([{ "amount_mm": 1.0, "size_mm": 0.0 }])),
            ("warps", json!(vec![json!({ "amount_mm": 1.0, "size_mm": 5.0 }); 3])),
            ("layers", json!([{ "color": [0, 0, 0], "strength": 2.0, "size_mm": 1.0, "cover": 0.5 }])),
            ("layers", json!(vec![json!({ "color": [0, 0, 0], "strength": 0.5, "size_mm": 1.0, "cover": 0.5 }); 4])),
            ("fit", json!("widest")),
            ("origin_mm", json!([0.0, 1e300, 0.0])),
            ("unknown", json!(1)),
        ] {
            assert!(with(key, value.clone()).is_err(), "{key}: {value}");
        }
    }

    #[test]
    fn a_frame_is_square_whatever_the_direction() {
        for direction in [[1.0, 0.0, 0.0], [0.0, 0.0, -3.0], [1.0, 1.0, 1.0], [1e-6, 2.0, -1e-6], [0.3, -0.2, 9.0]] {
            let mut pattern: Pattern = serde_json::from_value(plain()).unwrap();
            pattern.direction = direction;
            let [a, b, c] = pattern.frame();
            let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
            for (u, v, want) in [(a, a, 1.0), (b, b, 1.0), (c, c, 1.0), (a, b, 0.0), (a, c, 0.0), (b, c, 0.0)] {
                assert!((dot(u, v) - want).abs() < 1e-9, "{direction:?}");
            }
        }
    }
}
