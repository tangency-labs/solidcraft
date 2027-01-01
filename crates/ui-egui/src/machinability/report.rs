//! Keep the command's judgement, including partial checks. A setup along a
//! corner (setup_index) alone says nothing about either face's reach.
use crate::{length_input, ui_kit::parse_number};
use serde_json::{Value, json};
use solidcraft_engine::doc::{Document, expr::Kind};

// Keep the physical defaults independent of the rounding in the field hints.
pub(super) const DEFAULT_MIN_MM: f64 = 1.5;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Inputs {
    pub body: String,
    pub machine: usize,
    pub directions: Vec<[f64; 3]>,
    pub tools: String,
    pub radius: String,
    pub depth: String,
    pub wall: String,
}

impl Inputs {
    pub fn new(body: String) -> Self {
        Self { body, machine: 0, directions: vec![[0., 0., 1.]], tools: String::new(), radius: String::new(), depth: "5".into(), wall: String::new() }
    }

    pub fn params(&self, doc: &Document) -> Option<Value> {
        let scale = crate::prefs::unit_scale(length_input::unit(doc)).0;
        let size = |text: &str| {
            let mm = if let Some(n) = parse_number(text) {
                n / scale
            } else {
                length_input::no_definition(text, "").ok()?;
                length_input::eval_optional(doc, text, Kind::Length)?.ok()?
            };
            (0.0..=1e6).contains(&mm).then_some(mm)
        };
        let minimum = |text: &str| if text.trim().is_empty() { Some(DEFAULT_MIN_MM) } else { size(text) };
        let depth_ratio = parse_number(&self.depth).filter(|v| *v > 0. && *v <= 1e6)?;
        let tools = self.tools.split_whitespace().take(257).map(|t| size(t).filter(|v| *v > 0.)).collect::<Option<Vec<_>>>()?;
        if tools.len() > 256 || self.body.is_empty() || !(1..=64).contains(&self.directions.len()) {
            return None;
        }
        let machine = ["3axis", "3plus2", "5axis"].get(self.machine)?;
        Some(json!({"body":self.body, "machine":machine, "setups":self.directions, "include_face_reach":true,
          "tool_diameters_mm":tools,"min_internal_radius_mm":minimum(&self.radius)?,"max_ld_ratio":depth_ratio,"min_wall_mm":minimum(&self.wall)?}))
    }
}

#[derive(Debug)]
pub(super) struct Report {
    pub data: Value,
    pub groups: [Vec<usize>; 4],
}

impl Report {
    pub fn new(data: Value) -> Option<Self> {
        let mut groups: [Vec<usize>; 4] = Default::default();
        for (i, item) in data["issues"].as_array()?.iter().enumerate() {
            let group = match item["kind"].as_str()? {
                "undercut" => 0,
                "sharp_internal_corner" | "small_internal_radius" | "high_ld_ratio" | "narrow_gap" | "no_matching_tool" => 1,
                "thin_wall" => 2,
                _ => return None,
            };
            groups[group].push(i);
        }
        groups[3] = (0..data["unjudged_faces"].as_array()?.len()).collect();
        Some(Self { data, groups })
    }

    pub fn finding(&self, group: usize, index: usize) -> Option<&Value> {
        let key = if group == 3 { "unjudged_faces" } else { "issues" };
        self.data[key].get(*self.groups.get(group)?.get(index)?)
    }
}

pub(super) fn faces(row: &Value) -> impl Iterator<Item = usize> + '_ {
    let pair = row["faces"].as_array();
    pair.into_iter().flatten().chain(row.get("face").filter(|_| pair.is_none())).filter_map(|v| usize::try_from(v.as_u64()?).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cutter_sizes_and_depth_go_to_the_check_without_rounding() {
        let doc = Document::new("Plate");
        let mut i = Inputs::new("Part".into());
        i.tools = "2.25 4 8".into();
        i.depth = "3.5".into();
        i.machine = 1;
        i.directions.push([0., -1., 0.]);
        let p = i.params(&doc).unwrap();
        assert_eq!(p["tool_diameters_mm"], json!([2.25, 4., 8.]));
        assert_eq!(p["machine"], "3plus2");
        assert_eq!(p["setups"][1], json!([0., -1., 0.]));
        assert_eq!(p["max_ld_ratio"], 3.5);
        for bad in ["2 -1", "2 0", "4 broken", "NaN", "1000001"] {
            i.tools = bad.into();
            assert!(i.params(&doc).is_none());
        }
    }

    #[test]
    fn milling_converts_sizes_but_keeps_depth_ratios_unitless() {
        crate::i18n::install();
        let mut doc = Document::new("Plate");
        doc.units = "in".into();
        let mut i = Inputs::new("Part".into());
        i.tools = "1/8 0.25 6mm".into();
        i.depth = "3.5".into();
        let p = i.params(&doc).unwrap();
        assert_eq!(p["tool_diameters_mm"], json!([3.175, 6.35, 6.0]));
        assert_eq!(p["max_ld_ratio"], 3.5);
        assert_eq!(p["min_internal_radius_mm"], 1.5);
        assert_eq!(p["min_wall_mm"], 1.5);
        i.wall = "1/8".into();
        i.radius = "0,25".into();
        let p = i.params(&doc).unwrap();
        assert_eq!(p["min_wall_mm"], 3.175);
        assert_eq!(p["min_internal_radius_mm"], 6.35);
        i.tools = "40000".into();
        assert!(i.params(&doc).is_none());
        let row = json!({"kind":"thin_wall","measured_mm":6.35,"limit":12.7});
        let note = |row: &Value, unit: &str| super::super::readout(row, "finding".into(), false, unit, 3).note.unwrap();
        let metric = note(&row, "mm");
        assert!(metric.contains("6.350 mm") && metric.contains("12.700 mm"));
        let inch = note(&row, "in");
        assert!(inch.contains("0.250 in") && inch.contains("0.500 in"));
        let deep = note(&json!({"kind":"high_ld_ratio","measured_mm":25.4,"ratio":6.0,"limit":5.0}), "in");
        assert!(deep.contains("1.000 in") && deep.contains("6.0000") && deep.contains("5.0000"));
        assert_eq!(deep.matches(" in").count(), 1);
    }

    #[test]
    fn invalidating_a_shared_check_discards_even_a_queued_reply() {
        use super::super::{Draft, Job};
        use std::sync::{Arc, Mutex, mpsc};

        let mut draft = Draft::new(&[]);
        let (send, reply) = mpsc::channel();
        let job = Arc::new(Job { progress: Default::default(), reply: Mutex::new(reply) });
        draft.job = Some(job.clone());
        let mut snapshot = draft.clone();
        send.send(Ok(json!({"issues":[], "unjudged_faces":[]}))).unwrap();
        draft.invalidate();
        assert!(job.progress.is_cancelled());
        assert!(draft.job.is_none());
        snapshot.poll();
        assert!(snapshot.job.is_none() && snapshot.report.is_none());
    }

    #[test]
    fn separate_tool_fit_from_unreachable_walls_and_unchecked_faces() {
        let report = Report::new(json!({"issues":[{"kind":"thin_wall","face":3,"faces":[3,7]},
            {"kind":"undercut","face":2},{"kind":"narrow_gap","faces":[8,9]},{"kind":"high_ld_ratio","face":1},
            {"kind":"small_internal_radius"},{"kind":"sharp_internal_corner"},{"kind":"no_matching_tool"}],
            "unjudged_faces":[{"face":5,"surface":"cone"}],"shadows_checked":false,"thin_walls_checked":true,"narrow_gaps_checked":false}))
        .unwrap();
        assert_eq!(report.groups.each_ref().map(Vec::len), [1, 5, 1, 1]);
        assert_eq!(faces(report.finding(2, 0).unwrap()).collect::<Vec<_>>(), [3, 7]);
        assert_eq!(faces(report.finding(3, 0).unwrap()).next(), Some(5));
        assert_eq!(report.finding(0, 0).unwrap()["face"], 2);
        assert!(report.finding(1, 5).is_none());
    }
}
