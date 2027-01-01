//! The glow of a look: the colour a surface gives off by itself, as a lit LED does, and how strongly.

use serde::{Deserialize, Serialize};

/// The strongest glow a look takes.
pub const MAX_STRENGTH: f64 = 10_000.0;

/// A glow: an sRGB colour and a strength above 0, where 1 gives off exactly that colour. A look
/// without a glow has none of these. Construction and deserialization share one check.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Parameters", into = "Parameters")]
pub struct Emissive {
    color: [u8; 3],
    strength: f64,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameters {
    color: [u8; 3],
    strength: f64,
}

impl Emissive {
    /// The glow of `color` at `strength`: `None` for strength 0, which is off.
    ///
    /// # Errors
    /// A strength that is not a number from 0 to [`MAX_STRENGTH`].
    pub fn new(color: [u8; 3], strength: f64) -> Result<Option<Self>, String> {
        if !strength.is_finite() || !(0.0..=MAX_STRENGTH).contains(&strength) {
            return Err(format!("`emissive.strength` must be a number from 0 (off) to {MAX_STRENGTH}"));
        }
        Ok((strength > 0.0).then_some(Self { color, strength }))
    }
    pub fn color(self) -> [u8; 3] {
        self.color
    }
    pub fn strength(self) -> f64 {
        self.strength
    }
}

impl TryFrom<Parameters> for Emissive {
    type Error = String;
    fn try_from(p: Parameters) -> Result<Self, Self::Error> {
        Self::new(p.color, p.strength)?.ok_or_else(|| "a saved glow needs a strength above 0".into())
    }
}
impl From<Emissive> for Parameters {
    fn from(e: Emissive) -> Self {
        Self { color: e.color, strength: e.strength }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_glow_is_checked_the_same_when_made_and_when_read() {
        let glow = Emissive::new([255, 40, 0], 2.5).unwrap().unwrap();
        let saved = serde_json::to_value(glow).unwrap();
        assert_eq!(saved, json!({"color": [255, 40, 0], "strength": 2.5}));
        assert_eq!(serde_json::from_value::<Emissive>(saved.clone()).unwrap(), glow);
        assert_eq!(Emissive::new([255; 3], 0.0), Ok(None));
        assert!(Emissive::new([255; 3], MAX_STRENGTH).unwrap().is_some());
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, MAX_STRENGTH * 1.001, f64::MAX] {
            assert!(Emissive::new([255; 3], bad).is_err(), "{bad}");
        }
        for (key, value) in
            [("strength", json!(0)), ("strength", json!(-1)), ("strength", json!(1e300)), ("color", json!([256, 0, 0])), ("extra", json!(1))]
        {
            let mut bad = saved.clone();
            bad[key] = value;
            assert!(serde_json::from_value::<Emissive>(bad.clone()).is_err(), "{bad}");
        }
    }
}
