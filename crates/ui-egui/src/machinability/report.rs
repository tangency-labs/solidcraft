//! Keep the command's judgement, including partial checks. A setup along a
//! corner (setup_index) alone says nothing about either face's reach.
use crate::ui_kit::parse_number;
use serde_json::{Value, json};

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
        Self { body, machine: 0, directions: vec![[0., 0., 1.]], tools: String::new(), radius: "1.5".into(), depth: "5".into(), wall: "1.5".into() }
    }

    pub fn params(&self) -> Option<Value> {
        let size = |s: &str| parse_number(s.trim()).filter(|v| (0.0..=1e6).contains(v));
        let positive = |s: &str| size(s).filter(|v| *v > 0.);
        let tools = self.tools.split_whitespace().take(257).map(positive).collect::<Option<Vec<_>>>()?;
        if tools.len() > 256 || self.body.is_empty() || !(1..=64).contains(&self.directions.len()) {
            return None;
        }
        let machine = ["3axis", "3plus2", "5axis"].get(self.machine)?;
        Some(json!({"body":self.body, "machine":machine, "setups":self.directions, "include_face_reach":true,
          "tool_diameters_mm":tools,"min_internal_radius_mm":size(&self.radius)?,"max_ld_ratio":positive(&self.depth)?,"min_wall_mm":size(&self.wall)?}))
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
        let mut i = Inputs::new("Part".into());
        i.tools = "2.25 4 8".into();
        i.depth = "3.5".into();
        i.machine = 1;
        i.directions.push([0., -1., 0.]);
        let p = i.params().unwrap();
        assert_eq!(p["tool_diameters_mm"], json!([2.25, 4., 8.]));
        assert_eq!(p["machine"], "3plus2");
        assert_eq!(p["setups"][1], json!([0., -1., 0.]));
        assert_eq!(p["max_ld_ratio"], 3.5);
        for bad in ["2 -1", "2 0", "4 broken", "NaN", "1000001"] {
            i.tools = bad.into();
            assert!(i.params().is_none());
        }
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
