//! Cutting tools.

use cad_geom::det::DetMath;
use serde::{Deserialize, Serialize};

use crate::{Result, invalid};

/// Largest tool number a post processor is asked to write.
pub const MAX_TOOL_NUMBER: u32 = 9999;
/// Largest tool diameter (mm).
pub const MAX_TOOL_DIAMETER: f64 = 1000.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    FlatEndmill,
    BallEndmill,
    Drill,
    /// A conical engraving bit with an included angle and, usually, a flat tip.
    VBit,
}

impl ToolKind {
    pub fn label(self) -> &'static str {
        match self {
            ToolKind::FlatEndmill => "flat end mill",
            ToolKind::BallEndmill => "ball end mill",
            ToolKind::Drill => "drill",
            ToolKind::VBit => "v bit",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    /// The pocket the machine holds it in (`T` word).
    pub number: u32,
    pub kind: ToolKind,
    /// Cutting diameter (mm).
    pub diameter: f64,
    /// Length of the cutting edges (mm).
    pub flute_length: f64,
    #[serde(default)]
    pub description: String,
    /// Number of cutting edges.
    #[serde(default = "two")]
    pub flutes: u32,
    /// The included angle of a V bit (degrees); `None` on tools of other kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub included_angle: Option<f64>,
    /// The diameter of a V bit's flat tip (mm); 0 is a sharp point. `None` on other kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip_diameter: Option<f64>,
    /// The cutting data operations start from: spindle speed (rev/min) and feeds (mm/min).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spindle_rpm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feed: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plunge_feed: Option<f64>,
    /// The depth per pass and the distance between passes operations start from (mm).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stepdown: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stepover: Option<f64>,
}

fn two() -> u32 {
    2
}

impl Tool {
    pub fn new(number: u32, kind: ToolKind, diameter: f64, flute_length: f64) -> Tool {
        Tool {
            number,
            kind,
            diameter,
            flute_length,
            description: String::new(),
            flutes: 2,
            spindle_rpm: None,
            feed: None,
            plunge_feed: None,
            stepdown: None,
            stepover: None,
            included_angle: None,
            tip_diameter: None,
        }
    }
    pub fn radius(&self) -> f64 {
        self.diameter * 0.5
    }
    pub fn validate(&self) -> Result<()> {
        if self.number > MAX_TOOL_NUMBER {
            return invalid(format!("tool number {} is above {MAX_TOOL_NUMBER}", self.number));
        }
        if !(self.diameter > 0.0) || !(self.diameter <= MAX_TOOL_DIAMETER) {
            return invalid("the tool diameter must be above 0 and at most 1000 mm");
        }
        if !(self.flute_length > 0.0) || !self.flute_length.is_finite() {
            return invalid("the tool's flute length must be above 0");
        }
        if !(1..=100).contains(&self.flutes) {
            return invalid("a tool has 1 to 100 flutes");
        }
        if self.kind == ToolKind::VBit {
            // The cone's flank is a right triangle: at the top of the flutes (a `flute_length`
            // above the tip) it has widened by `flute_length · tan(half angle)` past the tip's
            // radius. It must still fit inside the stated maximum cutting diameter.
            let Some(angle) = self.included_angle else {
                return invalid("a V bit needs its included angle");
            };
            if !(angle > 1.0) || !(angle < 179.0) {
                return invalid("a V bit's included angle must be between 1 and 179 degrees");
            }
            let tip = self.tip_diameter.unwrap_or(0.0);
            if !(tip >= 0.0) || !(tip < self.diameter) {
                return invalid("a V bit's tip diameter must be 0 or more and below its cutting diameter");
            }
            let half = (angle * 0.5).to_radians();
            let reach = tip * 0.5 + self.flute_length * half.det_tan();
            if reach > self.radius() + 1e-9 {
                let longest = (self.diameter - tip) / (2.0 * half.det_tan());
                return invalid(format!(
                    "a V bit's cone must stay inside its cutting diameter over the flutes: tip diameter/2 + flute length × tan(half angle) must be at most diameter/2; at this angle and tip the longest flute length is {longest:.3} mm",
                ));
            }
        } else if self.included_angle.is_some() || self.tip_diameter.is_some() {
            return invalid("only a V bit has an included angle and a tip diameter");
        }
        if [self.spindle_rpm, self.feed, self.plunge_feed, self.stepdown, self.stepover].iter().flatten().any(|v| !(*v > 0.0) || !(*v <= 1.0e6)) {
            return invalid("a tool's spindle speed, feeds, stepdown and stepover must be above 0");
        }
        Ok(())
    }
}
