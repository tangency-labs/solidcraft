//! A row per layer, followed by lone holes and bodies the command could not inspect.
//! Keep the command's grouping. Two holes of the same diameter need not be the same bore.

use crate::ui_kit::parse_number;
use cad_geom::{affine::translated_point, vector::scaled};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Options {
    pub(super) selected: bool,
    pub(super) lo: String,
    pub(super) hi: String,
    pub(super) offset: String,
    pub(super) gap: String,
    pub(super) slots: bool,
}

impl Options {
    pub(super) fn params(&self, bodies: &[String]) -> Option<Value> {
        let mm = |text: &str| parse_number(text.trim()).filter(|x| *x >= 0.0);
        let mut p = json!({"slots": self.slots, "axis_tolerance": mm(&self.offset)?, "touching": mm(&self.gap)?});
        if self.selected {
            if bodies.is_empty() {
                return None;
            }
            p["bodies"] = json!(bodies);
        }
        if !self.lo.trim().is_empty() || !self.hi.trim().is_empty() {
            let (lo, hi) = (mm(&self.lo)?, mm(&self.hi)?);
            if lo > hi {
                return None;
            }
            p["diameters"] = json!([[lo, hi]]);
        }
        Some(p)
    }
}

pub(super) type Point = [f64; 3];

#[derive(Debug)]
pub(super) struct Bore {
    pub body: String,
    pub diameter: f64,
    pub depth: f64,
    pub slot: bool,
    pub span: [Point; 2],
}

#[derive(Debug)]
pub(super) struct Group {
    pub grip: Option<f64>,
    pub layers: Vec<Bore>,
}

#[derive(Debug)]
pub(super) struct Report {
    pub groups: Vec<Group>,
    pub unchecked: Vec<(String, String)>,
}

fn point(value: &Value) -> Option<Point> {
    serde_json::from_value(value.clone()).ok()
}

fn bore(v: &Value, origin: Point, axis: Point, from: f64, to: f64) -> Option<Bore> {
    Some(Bore {
        body: v.get("body")?.as_str()?.to_owned(),
        diameter: v.get("d_mm")?.as_f64()?,
        depth: (to - from).abs(),
        slot: v.get("slot").is_some_and(|s| !s.is_null()),
        span: [from, to].map(|t| translated_point(origin, scaled(axis, t))),
    })
}

pub(super) fn report(value: &Value) -> Option<Report> {
    let mut groups = Vec::new();
    for stack in value.get("stacks")?.as_array()? {
        let start = point(stack.get("start")?)?;
        let axis = point(stack.get("axis")?)?;
        let mut layers = Vec::new();
        for layer in stack.get("layers")?.as_array()? {
            let [from, to]: [f64; 2] = serde_json::from_value(layer.get("t")?.clone()).ok()?;
            layers.push(bore(layer, start, axis, from, to)?);
        }
        if layers.len() < 2 {
            return None;
        }
        groups.push(Group { grip: Some(stack.get("grip_mm")?.as_f64()?), layers });
    }
    for lone in value.get("lone")?.as_array()? {
        let layer = bore(lone, point(lone.get("at")?)?, point(lone.get("axis")?)?, 0.0, lone.get("depth_mm")?.as_f64()?)?;
        groups.push(Group { grip: None, layers: vec![layer] });
    }
    let mut unchecked = Vec::new();
    for item in value.get("unchecked")?.as_array()? {
        unchecked.push((item.get("body")?.as_str()?.to_owned(), item.get("reason")?.as_str()?.to_owned()));
    }
    Some(Report { groups, unchecked })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_scope_and_filters_reach_the_command() {
        let mut o = Options { selected: true, lo: "4".into(), hi: "6,5".into(), offset: "0.10".into(), gap: "0.05".into(), slots: false };
        let names = ["Base".into(), "Lid".into()];
        assert_eq!(
            o.params(&names),
            Some(json!({"bodies":["Base","Lid"],"diameters":[[4.0,6.5]],"slots":false,"axis_tolerance":0.1,"touching":0.05}))
        );
        assert!(o.params(&[]).is_none());
        o.selected = false;
        o.hi.clear();
        assert!(o.params(&names).is_none());
        o.hi = "3".into();
        assert!(o.params(&names).is_none());
        o.lo.clear();
        o.hi.clear();
        let all = o.params(&names).unwrap();
        assert!(all.get("bodies").is_none() && all.get("diameters").is_none());
        o.offset = "-1".into();
        assert!(o.params(&names).is_none());
    }

    #[test]
    fn layers_follow_the_world_axis_and_keep_the_gap() {
        let r = report(&json!({
            "stacks":[{"start":[2,40,5], "axis":[0,-1,0], "grip_mm":30,
                "layers":[{"body":"Top", "d_mm":6, "t":[0,10]},
                          {"body":"Base", "d_mm":7, "t":[10.02,30], "slot":{"length_mm":9}}]}],
            "lone":[{"body":"Block","at":[8,0,9],"axis":[0,1,0],"d_mm":12,"depth_mm":40}],
            "unchecked":[{"body":"Scan","reason":"mesh"}]
        }))
        .unwrap();
        assert_eq!(r.groups.len(), 2);
        let stack = &r.groups[0];
        assert_eq!(stack.grip, Some(30.0));
        assert_eq!(stack.layers[0].span, [[2., 40., 5.], [2., 30., 5.]]);
        assert_eq!(stack.layers[1].body, "Base");
        assert!(stack.layers[1].slot);
        assert!((stack.layers[1].depth - 19.98).abs() < 1e-12);
        assert_eq!(r.groups[1].grip, None);
        assert_eq!(r.groups[1].layers[0].diameter, 12.);
        assert_eq!(r.groups[1].layers[0].span, [[8., 0., 9.], [8., 40., 9.]]);
        assert_eq!(r.unchecked, [("Scan".into(), "mesh".into())]);
    }

    #[test]
    fn tilted_layers_take_both_offsets_from_the_stack_start() {
        // Each 25 mm along this unit axis moves 9 mm in X, −12 in Y and 20 in Z.
        let r = report(&json!({
            "stacks":[{"start":[10,20,-30], "axis":[0.36,-0.48,0.8], "grip_mm":50,
                "layers":[{"body":"Top", "d_mm":6, "t":[0,25]},
                          {"body":"Base", "d_mm":6, "t":[25,50]}]}],
            "lone":[], "unchecked":[]
        }))
        .unwrap();
        let layers = &r.groups[0].layers;
        assert_eq!(layers[0].span, [[10., 20., -30.], [19., 8., -10.]]);
        assert_eq!(layers[1].span, [[19., 8., -10.], [28., -4., 10.]]);
    }

    #[test]
    fn no_matches_still_lists_unchecked_bodies() {
        let r = report(&json!({"stacks":[],"lone":[],"unchecked":[{"body":"Scan","reason":"mesh"}]})).unwrap();
        assert!(r.groups.is_empty());
        assert_eq!(r.unchecked.len(), 1);
        assert!(report(&json!({"stacks":[],"lone":[{}],"unchecked":[]})).is_none());
    }
}
