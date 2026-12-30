//! Point-cloud options staged until Insert or Reload. No file access from the form.
use serde_json::{Map, Value, json};
use solidcraft_engine::doc::point_cloud::{MAX_POINTS, PointCloud, UNITS, Up};
use solidcraft_engine::io::{DEFAULT_MAX_POINTS, formats};

use crate::ui_kit;

const AXES: [Up; 2] = [Up::Z, Up::Y];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CloudOptions {
    pub(super) limit: String,
    unit: usize,
    axis: usize,
}

impl CloudOptions {
    pub(super) fn insert(path: &str) -> Self {
        Self::new(DEFAULT_MAX_POINTS as u64, formats::default_unit(path).0, Up::default())
    }

    pub(crate) fn saved(cloud: &PointCloud) -> Self {
        Self::new(cloud.max_points.unwrap_or(DEFAULT_MAX_POINTS as u64), &cloud.units, cloud.up)
    }

    fn new(limit: u64, unit: &str, up: Up) -> Self {
        Self {
            limit: limit.to_string(),
            unit: UNITS.iter().position(|(name, _)| name.eq_ignore_ascii_case(unit)).unwrap_or_default(),
            axis: AXES.iter().position(|&a| a == up).unwrap_or_default(),
        }
    }

    fn count(&self) -> Option<usize> {
        self.limit.trim().parse().ok().filter(|n| (1..=MAX_POINTS).contains(n))
    }

    pub(crate) fn valid(&self) -> bool {
        self.count().is_some() && self.unit < UNITS.len() && self.axis < AXES.len()
    }

    pub(crate) fn params(&self) -> Option<Map<String, Value>> {
        let count = self.count()?;
        let (unit, _) = UNITS.get(self.unit)?;
        let axis = AXES.get(self.axis)?;
        Some(Map::from_iter([("max_points".into(), json!(count)), ("units".into(), json!(unit)), ("up".into(), json!(axis.name()))]))
    }

    pub(crate) fn rows(&mut self, ui: &mut egui::Ui) {
        let label = tr!("cloud_import.limit");
        let eval = |s: &str| s.trim().parse::<u32>().ok().map(f64::from);
        let limits = ui_kit::Count { min: 1, max: MAX_POINTS as i64, eval: &eval };
        ui_kit::count_row(ui, label, &mut self.limit, &limits);
        if self.count().is_none() {
            ui_kit::text(ui, &tr!("cloud_import.invalid", max = &MAX_POINTS.to_string()), ui_kit::Text::Error("cloud_limit"));
        }
        let units = UNITS.map(|(u, _)| u);
        for (key, label, index, choices) in [
            ("import_options:units", tr!("ui.point_cloud_units"), &mut self.unit, units.as_slice()),
            ("import_options:up", tr!("ui.point_cloud_up"), &mut self.axis, &["Z", "Y"][..]),
        ] {
            let response = ui_kit::choice_row(ui, label, key, index, choices);
            crate::scenario::publish_handle(key, response.rect.center());
        }
        ui_kit::text(ui, tr!("cloud_import.method"), ui_kit::Text::Note("cloud_method"));
    }
}

/// A missing point can also be an unreadable record. Counts alone never prove a stride.
pub(crate) fn summary(kept: u64, source: u64) -> String {
    if source < kept || source == 0 {
        tr!("cloud_import.kept", kept = &kept.to_string())
    } else {
        tr!("cloud_import.counts", kept = &kept.to_string(), source = &source.to_string())
    }
}

pub(crate) fn warning(reply: &Value) -> Option<String> {
    let source = reply.get("source_points")?.as_u64()?;
    let kept = reply.get("points")?.as_u64()?;
    (source > kept).then(|| tr!("cloud_import.loss", kept = &kept.to_string(), source = &source.to_string()))
}
