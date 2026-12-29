//! Each material's section hatch (#30410): a section view hatches a cut part of a material that
//! has one with that material's pattern, instead of the plain lines picked by the part's name. A
//! furniture shop's plywood, MDF and solid wood then read differently in a section.
//!
//! - **The list lives in the drawing and travels with its template** (commands
//!   `drawing.material_hatch.*`, Drawing settings › Section hatches): a shop sets its materials'
//!   hatches once in its template and every new drawing starts with them. Each entry keeps a whole
//!   copy of its pattern, as a sheet fill's pattern snapshot does, so it never points at a record
//!   that can go.
//! - **Built-in patterns** for woodwork, metal, glass and DIN 201 materials ship with SolidCraft
//!   (`assets/hatches/section-hatches.pat`) and are offered by name, so none needs importing.
//! - **A material is matched by name**, ignoring case and the spaces around it, as the design's
//!   materials are ([`crate::Document::material_name`]). A part with no material, or one not on the
//!   list, keeps the plain lines.
//! - **Scale and angle** turn and stretch the pattern on paper, about the paper's origin. Pattern
//!   lengths are paper millimetres, so a section at 1:10 and one at 1:2 hatch with the same spacing.
//! - **The quarter turn only tells touching parts apart.** Parts of one material start from the
//!   same hatch, so where two of them touch, the section draws one a quarter turn further, or with
//!   its spacing changed, as it does for plain hatches. The turn says nothing else about the part.
//!
//! Validate after deserialization and before use: serde does not call [`MaterialHatch::validate`].

use cad_geom::det::DetMath;
use serde::{Deserialize, Serialize};
use solidcraft_kernel::api::record::profile::line_family::LineFamily;

use super::hatch::Pattern;

/// The most materials one drawing gives a hatch.
pub const MAX_MATERIAL_HATCHES: usize = 256;
/// The longest material name, in bytes: a design's material names are as long at most.
pub const MAX_MATERIAL_BYTES: usize = 64;
/// The smallest and largest scale a pattern takes.
pub const SCALE_RANGE: (f64, f64) = (0.01, 100.0);

/// One material's hatch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialHatch {
    /// The material's name, as the design names it.
    pub material: String,
    /// The whole pattern, copied from a built-in or one of the drawing's patterns when set.
    pub pattern: Pattern,
    /// How much the pattern is stretched on paper: 2 draws its lines twice as far apart.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub scale: f64,
    /// How far the pattern is turned on paper, in radians, anticlockwise.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub angle: f64,
}

fn one() -> f64 {
    1.0
}

fn is_one(v: &f64) -> bool {
    *v == 1.0
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// Two material names name the same material: equal ignoring case and the spaces around them.
pub fn same_material(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

impl MaterialHatch {
    /// `Err` with the reason for an empty or overlong material name, a pattern that breaks its
    /// rules, or a scale or angle that isn't a usable number.
    pub fn validate(&self) -> Result<(), String> {
        let name = self.material.trim();
        if name.is_empty() || name != self.material {
            return Err("a material hatch names its material, with no spaces around it".into());
        }
        if self.material.len() > MAX_MATERIAL_BYTES || self.material.chars().any(char::is_control) {
            return Err(format!("a material's name has at most {MAX_MATERIAL_BYTES} bytes and no control characters"));
        }
        self.pattern.validate().map_err(|e| format!("the hatch of {}: {e}", self.material))?;
        let (low, high) = SCALE_RANGE;
        if !(self.scale.is_finite() && (low..=high).contains(&self.scale)) {
            return Err(format!("the hatch of {} has a scale from {low} to {high}", self.material));
        }
        if !self.angle.is_finite() || self.angle.abs() > std::f64::consts::TAU {
            return Err(format!("the hatch of {} turns by at most a full turn", self.material));
        }
        Ok(())
    }

    /// The pattern as it is drawn: stretched by the scale and turned by the angle, then turned a
    /// further quarter turn when `quarter` (a touching part of the same material), and its line
    /// spacing multiplied by `spacing` (how the section tells apart touching parts it can't turn).
    pub fn drawn(&self, quarter: bool, spacing: f64) -> Pattern {
        let turn = self.angle + if quarter { std::f64::consts::FRAC_PI_2 } else { 0.0 };
        let (sin, cos) = turn.det_sin_cos();
        let families = self
            .pattern
            .families
            .iter()
            .map(|family| {
                let origin = family.origin * self.scale;
                LineFamily {
                    angle: family.angle + turn,
                    origin: cad_values::Vec2::new(origin.x * cos - origin.y * sin, origin.x * sin + origin.y * cos),
                    delta_x: family.delta_x * self.scale * spacing,
                    delta_y: family.delta_y * self.scale * spacing,
                    dashes: family.dashes.iter().map(|d| d * self.scale).collect(),
                }
            })
            .collect();
        Pattern { families, ..self.pattern.clone() }
    }

    /// The narrowest spacing between the drawn pattern's lines, in paper millimetres: a cut face
    /// narrower than this everywhere is painted solid, as it is with plain lines.
    pub fn spacing_mm(&self, spacing: f64) -> f64 {
        self.pattern.families.iter().map(|f| f.delta_y.abs() * self.scale * spacing).fold(f64::INFINITY, f64::min)
    }
}

/// The hatch `list` gives `material`, if it has one.
pub fn for_material<'a>(list: &'a [MaterialHatch], material: &str) -> Option<&'a MaterialHatch> {
    list.iter().find(|h| same_material(&h.material, material))
}

/// `Err` with the reason for a list that is too long, names one material twice, or has an entry
/// that breaks [`MaterialHatch::validate`].
pub fn validate_list(list: &[MaterialHatch]) -> Result<(), String> {
    if list.len() > MAX_MATERIAL_HATCHES {
        return Err(format!("a drawing gives at most {MAX_MATERIAL_HATCHES} materials a hatch"));
    }
    for (at, hatch) in list.iter().enumerate() {
        hatch.validate()?;
        if list.iter().take(at).any(|before| same_material(&before.material, &hatch.material)) {
            return Err(format!("the drawing gives {} two hatches", hatch.material));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

    use super::*;

    fn plywood() -> MaterialHatch {
        MaterialHatch { material: "Plywood".into(), pattern: Pattern::lines_45(), scale: 3.0, angle: 0.0 }
    }

    #[test]
    fn a_material_is_found_by_name_whatever_its_case() {
        let list = vec![plywood(), MaterialHatch { material: "MDF".into(), ..plywood() }];
        assert_eq!(for_material(&list, "plywood").map(|h| h.material.as_str()), Some("Plywood"));
        assert_eq!(for_material(&list, " mdf ").map(|h| h.material.as_str()), Some("MDF"));
        assert!(for_material(&list, "Oak").is_none());
    }

    #[test]
    fn the_drawn_pattern_is_scaled_and_turned() {
        let drawn = plywood().drawn(false, 1.0);
        assert_eq!(drawn.families.len(), 1);
        assert!((drawn.families[0].angle - FRAC_PI_4).abs() < 1e-12);
        assert!((drawn.families[0].delta_y - 3.0).abs() < 1e-12);
        let turned = MaterialHatch { angle: FRAC_PI_4, ..plywood() }.drawn(true, 1.6);
        assert!((turned.families[0].angle - (FRAC_PI_2 + FRAC_PI_2)).abs() < 1e-12);
        assert!((turned.families[0].delta_y - 4.8).abs() < 1e-12);
        assert!((plywood().spacing_mm(0.6) - 1.8).abs() < 1e-12);
        assert!(drawn.validate().is_ok());
    }

    #[test]
    fn hostile_entries_are_refused_without_panic() {
        let bad = [
            MaterialHatch { material: String::new(), ..plywood() },
            MaterialHatch { material: " Plywood".into(), ..plywood() },
            MaterialHatch { material: "x".repeat(MAX_MATERIAL_BYTES + 1), ..plywood() },
            MaterialHatch { material: "Ply\u{0}".into(), ..plywood() },
            MaterialHatch { scale: 0.0, ..plywood() },
            MaterialHatch { scale: f64::NAN, ..plywood() },
            MaterialHatch { scale: 1e6, ..plywood() },
            MaterialHatch { angle: f64::INFINITY, ..plywood() },
            MaterialHatch { angle: 10.0, ..plywood() },
            MaterialHatch { pattern: Pattern { families: Vec::new(), ..Pattern::lines_45() }, ..plywood() },
        ];
        for hatch in bad {
            assert!(hatch.validate().is_err(), "{hatch:?}");
        }
        assert!(validate_list(&[plywood(), MaterialHatch { material: "PLYWOOD".into(), ..plywood() }]).is_err());
        assert!(validate_list(&vec![plywood(); MAX_MATERIAL_HATCHES + 1]).is_err());
        assert!(validate_list(&[plywood()]).is_ok());
    }

    #[test]
    fn it_saves_only_what_isnt_the_default() {
        let plain = MaterialHatch { scale: 1.0, ..plywood() };
        let saved = serde_json::to_value(&plain).unwrap();
        assert!(saved.get("scale").is_none() && saved.get("angle").is_none(), "{saved}");
        let read: MaterialHatch = serde_json::from_value(saved).unwrap();
        assert_eq!(read, plain);
        let mut unknown = serde_json::to_value(plywood()).unwrap();
        unknown["colour"] = serde_json::json!(1);
        assert!(serde_json::from_value::<MaterialHatch>(unknown).is_err());
    }
}
