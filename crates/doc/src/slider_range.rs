//! What the slider of a key parameter covers: its smallest and largest value and its step
//! (#28295). It bounds the slider alone; a typed value or a script may still go past it.

use serde::{Deserialize, Serialize};

use crate::{DocError, Document, Result, expr};

/// The numbers are in `unit`, so they read back as they were typed whatever unit the design has now.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SliderRange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
}

impl SliderRange {
    fn check(&self) -> Result<()> {
        let numbers = [self.min, self.max, self.step];
        if numbers.iter().all(Option::is_none) {
            return Err(DocError::Invalid("a slider's range needs `min`, `max` or `step`".into()));
        }
        if numbers.iter().flatten().any(|v| !v.is_finite()) {
            return Err(DocError::Invalid("a slider's `min`, `max` and `step` must be finite numbers".into()));
        }
        if self.step.is_some_and(|step| step <= 0.0) {
            return Err(DocError::Invalid("a slider's `step` must be more than 0".into()));
        }
        if let (Some(min), Some(max)) = (self.min, self.max) {
            if min >= max {
                return Err(DocError::Invalid("a slider's `min` must be less than its `max`".into()));
            }
            if self.step.is_some_and(|step| step > max - min) {
                return Err(DocError::Invalid("a slider's `step` must not be more than its `max` less its `min`".into()));
            }
        }
        Ok(())
    }

    /// Whether the range's unit measures what `unit` does.
    pub fn unit_measures(&self, unit: &str) -> bool {
        self.unit == unit || expr::unit_info(&self.unit).zip(expr::unit_info(unit)).is_some_and(|((from, _), (to, _))| from == to)
    }

    /// The same range with its numbers in `unit`; `None` when that measures something else (the
    /// parameter was made again as an angle, say), or when the numbers are too large or too small
    /// to be told apart in it.
    pub fn in_unit(&self, unit: &str) -> Option<SliderRange> {
        if self.unit == unit {
            return Some(self.clone());
        }
        let ((from, a), (to, b)) = (expr::unit_info(&self.unit)?, expr::unit_info(unit)?);
        let scale = a / b;
        let [min, max, step] = [self.min, self.max, self.step].map(|v| v.map(|v| v * scale));
        let usable = [min, max, step].iter().flatten().all(|v| v.is_finite())
            && step.is_none_or(|step| step > 0.0)
            && min.zip(max).is_none_or(|(min, max)| min < max);
        (from == to && usable).then(|| SliderRange { min, max, step, unit: unit.to_owned() })
    }
}

impl Document {
    /// Set the range of parameter `name`'s slider, or with `None` take it off. Refused for a text
    /// and for a read-only driven dimension, which have no slider.
    pub fn set_slider_range(&mut self, name: &str, range: Option<SliderRange>) -> Result<()> {
        if !self.has_parameter(name) {
            return Err(DocError::Unknown(format!("parameter `{name}`")));
        }
        let Some(range) = range else {
            self.slider_ranges.remove(name);
            return Ok(());
        };
        if self.is_driven_param(name) || self.text_params.iter().any(|p| p.name == name) {
            return Err(DocError::Invalid(format!("`{name}` has no slider: only a parameter with a number that can be changed has one")));
        }
        range.check()?;
        self.slider_ranges.insert(name.to_owned(), range);
        Ok(())
    }

    /// Drop the marks of the key parameter `name`: its star and its slider's range.
    pub(crate) fn forget_key_marks(&mut self, name: &str) {
        self.favorites.remove(name);
        self.slider_ranges.remove(name);
    }
}
