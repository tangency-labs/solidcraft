//! The size a reduced round was saved with. A fillet with `fit: reduce` gets the largest radius
//! that builds, which is this version's to find: another version may build a larger one. A design
//! another version saved holds the radii it used in its model cache, and reading the file puts
//! them on the fillet ([`Document::keep_saved_radii`]), so the round keeps its size, and what was
//! made on it after still fits, whatever this version could build.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::expr::Kind;
use crate::{Document, FeatureKind, FilletFit, FilletStyle};

/// The least radius a saved size is taken at (mm).
const LEAST: f64 = 1e-6;

/// The radii a reduced fillet was saved with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedRadii {
    /// The radius the fillet asked for then (mm). It keeps `used` while it asks for this one.
    pub asked: f64,
    /// The radius each rounded edge got (mm), in the order the fillet rounds them.
    pub used: Vec<f64>,
}

impl SavedRadii {
    /// `used` for a fillet asking for `asked`; `None` unless they are sizes a reduced round can
    /// have, at least one of them reduced.
    fn new(asked: f64, used: &[f64]) -> Option<Self> {
        let saved = SavedRadii { asked, used: used.to_vec() };
        saved.sound().then_some(saved)
    }

    /// Whether these are sizes a reduced round can have: a file can hold anything.
    fn sound(&self) -> bool {
        self.asked.is_finite() && self.used.iter().all(|r| *r > LEAST && *r <= self.asked) && self.used.iter().any(|r| *r < self.asked)
    }

    /// The radii for a fillet asking for `asked` that rounds `counts` edges on each of its bodies,
    /// body by body; none (an empty list) when they are for another radius or number of edges.
    pub(crate) fn for_groups(&self, asked: f64, counts: &[usize]) -> Vec<Option<&[f64]>> {
        let same = (self.asked - asked).abs() <= 1e-9 * asked.abs();
        let edges = counts.iter().fold(0usize, |n, c| n.saturating_add(*c));
        if !same || edges != self.used.len() || !self.sound() {
            return Vec::new();
        }
        let mut rest = self.used.as_slice();
        counts
            .iter()
            .map(|c| {
                let (own, after) = rest.split_at_checked(*c)?;
                rest = after;
                Some(own)
            })
            .collect()
    }
}

/// The radii each reduced fillet used, by feature id, as a saved model's records hold them
/// (`states[].fitted`).
pub fn radii_in_records(records: &Value) -> BTreeMap<u64, Vec<f64>> {
    let mut found = BTreeMap::new();
    for state in records.get("states").and_then(Value::as_array).into_iter().flatten() {
        for (id, radii) in state.get("fitted").and_then(Value::as_object).into_iter().flatten() {
            let Ok(id) = id.parse::<u64>() else { continue };
            if found.contains_key(&id) {
                continue;
            }
            if let Some(radii) = radii.as_array().and_then(|l| l.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>()) {
                found.insert(id, radii);
            }
        }
    }
    found
}

fn reduces(kind: &FeatureKind) -> bool {
    matches!(kind, FeatureKind::Fillet { fit: FilletFit::Reduce, style: FilletStyle::Constant, .. })
}

impl Document {
    /// The names of the fillets that reduce their radius to fit and keep no saved size.
    pub fn fillets_without_saved_radii(&self) -> Vec<&str> {
        let bare = |k: &FeatureKind| reduces(k) && matches!(k, FeatureKind::Fillet { saved_radii: None, .. });
        self.features.iter().filter(|f| !f.suppressed && bare(&f.kind)).map(|f| f.name.as_str()).collect()
    }

    /// Whether any fillet reduces its radius to fit.
    pub fn reduces_fillets(&self) -> bool {
        self.features.iter().any(|f| reduces(&f.kind))
    }

    /// Give each fillet that reduces its radius the radii in `used` (by feature id,
    /// [`radii_in_records`]): those it had in the model another version saved with this design.
    pub fn keep_saved_radii(&mut self, used: &BTreeMap<u64, Vec<f64>>) {
        if used.is_empty() || !self.reduces_fillets() {
            return;
        }
        let vals = self.evaluation_values();
        for f in &mut self.features {
            let Some(radii) = used.get(&f.id).filter(|_| reduces(&f.kind)) else { continue };
            if let FeatureKind::Fillet { radius, saved_radii, .. } = &mut f.kind
                && let Ok(asked) = Document::eval_as_features(&vals, radius, Kind::Length)
                && let Some(saved) = SavedRadii::new(asked, radii)
            {
                *saved_radii = Some(saved);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The records' radii are read by feature; what is not a list of numbers is left out.
    #[test]
    fn a_saved_models_radii_are_read_by_feature() {
        let records = json!({"states": [{}, {"fitted": {"9": [0.5, 1.0]}}, {"fitted": {"9": [0.5, 1.0], "x": [1.0], "12": ["a"]}}, 3]});
        assert_eq!(radii_in_records(&records), BTreeMap::from([(9, vec![0.5, 1.0])]));
        assert!(radii_in_records(&json!(null)).is_empty());
    }

    /// They are split over the fillet's bodies, and are for the radius and edges they were saved
    /// with only; a file's own numbers are not trusted.
    #[test]
    fn saved_radii_are_for_the_same_radius_and_edges() {
        let saved = SavedRadii::new(1.0, &[0.5, 1.0, 0.25]).unwrap();
        assert_eq!(saved.for_groups(1.0, &[1, 2]), [Some(&[0.5][..]), Some(&[1.0, 0.25][..])]);
        assert!(saved.for_groups(1.5, &[1, 2]).is_empty(), "another radius");
        assert!(saved.for_groups(1.0, &[2, 2]).is_empty(), "another number of edges");
        for used in [&[][..], &[1.0], &[0.0, 0.5], &[-1.0], &[2.0, 0.5], &[f64::NAN, 0.5]] {
            assert_eq!(SavedRadii::new(1.0, used), None, "{used:?}");
        }
        let hostile = SavedRadii { asked: 1.0, used: vec![5.0] };
        assert!(hostile.for_groups(1.0, &[1]).is_empty());
    }
}
