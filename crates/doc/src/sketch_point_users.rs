//! What holds a point of a sketch by its id from outside that sketch, and what uses a measurement
//! of one: asked by a command that takes points away and must not leave a later feature without
//! the point, or an expression without the measurement, it was given.

use std::collections::BTreeSet;

use solidcraft_sketch::LinkSource;

use crate::joints::{AxisRef, AxisTarget, JointOrigin, Size, Snap};
use crate::walk::PickOn;
use crate::{AlignFrame, Document, FeatureKind, ParamUser};

type Hit<'a> = &'a dyn Fn(PickOn<'_>) -> bool;

impl Document {
    /// The names of everything that holds a point of sketch `sketch` whose id is `gone`: features
    /// (a To Object, a construction, a hole's points, the frames of an Align or a Combine), the
    /// sketches it is projected into, joints, joint origins, motion links, images that follow it
    /// and occurrences mirrored across a plane through it. A reference nested too deep to read
    /// counts as one.
    pub fn sketch_point_users(&self, sketch: u64, gone: &dyn Fn(&str) -> bool) -> Vec<String> {
        let hit = |on: PickOn<'_>| matches!(on, PickOn::SketchPoint { sketch: of, point } if of == sketch && gone(point));
        let mut users: Vec<String> = self.features.iter().filter(|f| feature_on(&f.kind, &hit)).map(|f| f.name.clone()).collect();
        let assembly = &self.assembly;
        users.extend(assembly.joints.iter().filter(|j| origin_on(&j.a, &hit) || origin_on(&j.b, &hit)).map(|j| j.name.clone()));
        users.extend(assembly.origins.iter().filter(|o| origin_on(&o.origin, &hit)).map(|o| o.name.clone()));
        let linked = assembly.links.iter().filter_map(|l| l.coupling.as_ref()).any(|c| {
            c.sizes().iter().any(|size| matches!(size, Size::Circle(o) if origin_on(o, &hit)))
                || matches!(c, crate::joints::Coupling::Cam(cam) if cam.tip.as_ref().is_some_and(|o| origin_on(o, &hit)))
        });
        users.extend(linked.then(|| "a motion link".to_string()));
        for m in assembly.mirrors.iter().filter(|m| m.plane.stands_on(&hit, 0)) {
            users.push(self.occurrences.iter().find(|o| o.id == m.occurrence).map_or_else(|| m.occurrence.to_string(), |o| o.name.clone()));
        }
        let follows = |c: &crate::canvas::Canvas| {
            c.anchor.as_ref().is_some_and(|a| {
                a.sketch == sketch && [Some(&a.bottom_left), Some(&a.bottom_right), a.top_left.as_ref()].into_iter().flatten().any(|p| gone(p))
            })
        };
        users.extend(self.canvases.iter().filter(|c| follows(c) || c.plane.stands_on(&hit, 0)).map(|c| c.name.clone()));
        users
    }

    /// What would be left without the parameter `name` when it goes together with the dimensions
    /// of sketch `sketch` whose id is `gone`, as [`ParamUser::describe`] words it. A feature input
    /// and a dimension keep their expression in a parameter of their own (`d4`), which says
    /// nothing to who reads it: the input is given as its feature's, and such a parameter of a
    /// dimension as what uses it in turn, so a dimension that is `gone` is none.
    pub fn users_left_without(&self, name: &str, sketch: u64, gone: &dyn Fn(&str) -> bool) -> Vec<String> {
        let input_of = |name: &str| {
            self.features.iter().find_map(|f| {
                let k = f.param_names.iter().position(|n| n == name)?;
                let (label, ..) = f.kind.inputs().into_iter().nth(k)?;
                Some(ParamUser::Feature { feature: f.id, name: f.name.clone(), input: label.to_string() })
            })
        };
        let mut users = Vec::new();
        let (mut seen, mut pending) = (BTreeSet::from([name.to_string()]), vec![name.to_string()]);
        while let Some(used) = pending.pop() {
            for user in self.param_users(&used) {
                let user = match user {
                    ParamUser::Dimension { feature, ref constraint, .. } if feature == sketch && gone(constraint) => continue,
                    ParamUser::Parameter { name } => match input_of(&name) {
                        Some(input) => input,
                        None if self.param(&name).is_some_and(|p| p.model) => {
                            if seen.insert(name.clone()) {
                                pending.push(name);
                            }
                            continue;
                        }
                        None => ParamUser::Parameter { name },
                    },
                    user => user,
                };
                let user = user.describe();
                if !users.contains(&user) {
                    users.push(user);
                }
            }
        }
        users
    }
}

/// Whether the feature holds a `hit`: a pick in its definition, or a point or joint origin it
/// names in a form of its own, which the geometry walk does not give.
fn feature_on(kind: &FeatureKind, hit: Hit<'_>) -> bool {
    let own = match kind {
        FeatureKind::Hole { points: Some(points), .. } => points.ids.iter().any(|point| hit(PickOn::SketchPoint { sketch: points.sketch.0, point })),
        FeatureKind::Align { from_frame, to_frame, .. } => from_frame.iter().chain(to_frame).any(|frame| match frame {
            AlignFrame::Origin { origin } => origin_on(origin, hit),
            AlignFrame::SketchPoint { sketch, point } => hit(PickOn::SketchPoint { sketch: sketch.0, point }),
            AlignFrame::SketchCurve { .. } => false,
        }),
        FeatureKind::Combine { placement, .. } => placement.iter().any(|rule| origin_on(&rule.target, hit) || origin_on(&rule.tool, hit)),
        FeatureKind::Sketch { sketch, .. } => sketch.links.iter().any(|link| source_on(&link.source, hit, 0)),
        _ => false,
    };
    own || kind.stands_on(hit)
}

fn origin_on(origin: &JointOrigin, hit: Hit<'_>) -> bool {
    snap_on(&origin.snap, hit, 0)
}

fn snap_on(snap: &Snap, hit: Hit<'_>, depth: usize) -> bool {
    match snap {
        _ if depth >= 64 => true,
        Snap::SketchPoint { sketch, point, .. } => hit(PickOn::SketchPoint { sketch: *sketch, point }),
        Snap::Plane { plane, .. } => plane.stands_on(hit, 0),
        Snap::Axis { axis, .. } => matches!(&**axis, AxisRef::Target(AxisTarget::Geo { geo }) if geo.stands_on(hit, 0)),
        Snap::BetweenFaces { snap: Some(inner), .. } => snap_on(inner, hit, depth + 1),
        _ => false,
    }
}

/// Whether a projection reads a `hit` (alone, or inside an intersection or a face offset).
fn source_on(source: &LinkSource, hit: Hit<'_>, depth: usize) -> bool {
    match source {
        _ if depth >= 64 => true,
        LinkSource::SketchPoint { sketch, point } => hit(PickOn::SketchPoint { sketch: *sketch, point }),
        LinkSource::Intersection { a, b } => source_on(a, hit, depth + 1) || source_on(b, hit, depth + 1),
        LinkSource::FaceOffset { from, .. } => source_on(from, hit, depth + 1),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use serde::de::DeserializeOwned;
    use serde_json::json;

    use super::*;
    use crate::occurrence_mirror::OccurrenceMirror;

    fn read<T: DeserializeOwned>(v: serde_json::Value) -> T {
        serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("{v}: {e}"))
    }

    /// What a command does not easily make: joints, motion links, the origins that place a
    /// Combine's tool, a mirror plane and a projection inside a projection. Each holds point `p2` of
    /// sketch 3, and none of them point `p1`, nor `p2` of another sketch.
    #[test]
    fn what_holds_a_sketch_point_by_its_id_is_named() {
        let origin = json!({"occurrence": 0, "snap": {"type": "sketch_point", "sketch": 3, "point": "p2"}});
        let between = json!({"occurrence": 0, "snap": {"type": "between_faces",
            "a": {"pick": [0, 0, 0], "face": "A"}, "b": {"pick": [0, 0, 9], "face": "B"},
            "snap": {"type": "sketch_point", "sketch": 3, "point": "p2"}}});
        let away = json!({"occurrence": 0, "snap": {"type": "frame", "origin": [0, 0, 0], "z": [0, 0, 1]}});
        let through = json!({"type": "through_point", "base": {"type": "origin", "name": "XY"},
            "point": {"type": "sketch_point", "sketch": 3, "point": "p2"}});
        let on_plane = json!({"occurrence": 0, "snap": {"type": "plane", "plane": through}});
        let joint = |a: &serde_json::Value, b: &serde_json::Value| json!({"id": 1, "name": "Turn", "kind": "revolute", "a": a, "b": b});
        let link = |coupling: serde_json::Value| json!({"a": 1, "b": 2, "ratio": 1.0, "coupling": coupling});
        let cam = json!({"type": "cam", "profile": {"type": "sketch", "sketch": 5}, "tip": origin});

        let mut cases: Vec<(&str, Document)> = Vec::new();
        for j in [joint(&origin, &away), joint(&away, &between), joint(&on_plane, &away)] {
            let mut doc = Document::default();
            doc.assembly.joints.push(read(j));
            cases.push(("Turn", doc));
        }
        for l in [link(json!({"type": "gear", "ra": origin, "rb": 2.0})), link(cam)] {
            let mut doc = Document::default();
            doc.assembly.links.push(read(l));
            cases.push(("a motion link", doc));
        }
        let mut doc = Document::default();
        doc.assembly.mirrors.push(OccurrenceMirror { occurrence: 7, source: 6, plane: read(through), frame: 0, local: crate::IDENTITY });
        cases.push(("7", doc));
        let mut doc = Document::default();
        let combine = json!({"type": "combine", "target": "A", "tools": ["B"], "operation": "cut",
            "placement": [{"type": "concentric", "target": away, "tool": origin}]});
        doc.add_feature(read(combine), Some("Fit")).unwrap();
        cases.push(("Fit", doc));
        let mut doc = Document::default();
        let nested = json!({"type": "intersection", "a": {"type": "origin"}, "b": {"type": "sketch_point", "sketch": 3, "point": "p2"}});
        let mut copy = solidcraft_sketch::Sketch::new();
        copy.links.push(read(json!({"id": "k1", "source": nested})));
        let plane = read(json!({"type": "origin", "name": "XY"}));
        doc.add_feature(FeatureKind::Sketch { plane, sketch: copy }, Some("Copy")).unwrap();
        cases.push(("Copy", doc));

        for (name, doc) in &cases {
            assert_eq!(doc.sketch_point_users(3, &|p| p == "p2"), [*name]);
            assert!(doc.sketch_point_users(3, &|p| p == "p1").is_empty(), "{name}");
            assert!(doc.sketch_point_users(5, &|p| p == "p2").is_empty(), "{name}");
        }
    }
}
