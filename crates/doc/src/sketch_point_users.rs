//! What holds a point of a sketch by its id from outside that sketch, and what uses a measurement
//! of one: asked by a command that takes points away and must not leave a later feature without
//! the point, or an expression without the measurement, it was given.

use std::collections::BTreeSet;

use solidcraft_sketch::{LinkSource, Sketch};

use crate::annotations::PlaneSource;
use crate::joints::{AxisRef, AxisTarget, JointOrigin, Size, Snap};
use crate::walk::PickOn;
use crate::{AlignFrame, Document, FeatureKind, ParamUser};

type Hit<'a> = &'a dyn Fn(PickOn<'_>) -> bool;

impl Document {
    /// The names of everything that holds a point of sketch `sketch` whose id is `gone`: features
    /// (a To Object, a construction, a hole's points, a loft's end, the frames of an Align or a
    /// Combine, the seat of an Amalgam Tag), the sketches it is projected into, joints, joint
    /// origins, motion links, motion traces, images that follow it, occurrences mirrored across a
    /// plane through it and annotation planes on one. A reference nested too deep to read counts as one. A new kind of reference to
    /// a sketch point belongs here too (`each_saved_place_for_a_sketch_point_is_known`).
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
        for t in assembly.traces.iter().filter(|t| origin_on(&t.point, &hit)) {
            users.push(self.feature(t.sketch).map_or_else(|| "a motion trace".to_string(), |f| f.name.clone()));
        }
        for m in assembly.mirrors.iter().filter(|m| m.plane.stands_on(&hit, 0)) {
            users.push(self.occurrences.iter().find(|o| o.id == m.occurrence).map_or_else(|| m.occurrence.to_string(), |o| o.name.clone()));
        }
        let follows = |c: &crate::canvas::Canvas| {
            c.anchor.as_ref().is_some_and(|a| {
                a.sketch == sketch && [Some(&a.bottom_left), Some(&a.bottom_right), a.top_left.as_ref()].into_iter().flatten().any(|p| gone(p))
            })
        };
        users.extend(self.canvases.iter().filter(|c| follows(c) || c.plane.stands_on(&hit, 0)).map(|c| c.name.clone()));
        users.extend(
            self.annotations
                .planes
                .iter()
                .filter(|a| matches!(&a.on, PlaneSource::Plane { plane } if plane.stands_on(&hit, 0)) || projects(&a.sketch, &hit))
                .map(|a| a.name.clone()),
        );
        users
    }

    /// The points of `sketch` placed by an expression that reads the coordinate (`p1.x`) of a point
    /// whose id is `gone`.
    pub fn points_placed_from(sketch: &Sketch, gone: &dyn Fn(&str) -> bool) -> Vec<String> {
        let reads = |i: usize| crate::point_expr::reads(sketch, i).iter().any(|name| gone(name));
        sketch.points.iter().enumerate().filter(|(i, _)| reads(*i)).map(|(_, p)| p.id.clone()).collect()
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
        FeatureKind::Loft { sections, .. } => {
            sections.iter().any(|s| s.point.as_deref().is_some_and(|point| hit(PickOn::SketchPoint { sketch: s.sketch.0, point })))
        }
        FeatureKind::Align { from_frame, to_frame, .. } => from_frame.iter().chain(to_frame).any(|frame| frame_on(frame, hit)),
        FeatureKind::AmalgamTag { seat, .. } => seat.as_ref().is_some_and(|frame| frame_on(frame, hit)),
        FeatureKind::Combine { placement, .. } => placement.iter().any(|rule| origin_on(&rule.target, hit) || origin_on(&rule.tool, hit)),
        FeatureKind::Sketch { sketch, .. } => projects(sketch, hit),
        _ => false,
    };
    own || kind.stands_on(hit)
}

fn frame_on(frame: &AlignFrame, hit: Hit<'_>) -> bool {
    match frame {
        AlignFrame::Origin { origin } => origin_on(origin, hit),
        AlignFrame::SketchPoint { sketch, point } => hit(PickOn::SketchPoint { sketch: sketch.0, point }),
        AlignFrame::SketchCurve { .. } => false,
    }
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

/// Whether a projection of the sketch reads a `hit`.
fn projects(sketch: &Sketch, hit: Hit<'_>) -> bool {
    sketch.links.iter().any(|link| source_on(&link.source, hit, 0))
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

    /// What a command does not easily make: joints, motion links, a motion trace, the origins that
    /// place a Combine's tool, the seat of an Amalgam Tag, a mirror plane, an annotation plane and a
    /// projection inside a projection. Each holds point `p2` of sketch 3, and none of them point
    /// `p1`, nor `p2` of another sketch.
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
        let trace = json!({"sketch": 9, "wire": "w1", "occurrence": [], "point": origin,
            "motion": {"type": "joint", "joint": 1, "index": 0, "from": 0.0, "to": 90.0}, "samples": null, "seeds": []});
        let mut doc = Document::default();
        doc.assembly.traces.push(read(trace));
        cases.push(("a motion trace", doc));
        let mut doc = Document::default();
        doc.annotations.planes.push(read(json!({"id": 8, "name": "Notes", "on": {"plane": {"plane": through}}})));
        cases.push(("Notes", doc));
        let mut doc = Document::default();
        doc.assembly.mirrors.push(OccurrenceMirror { occurrence: 7, source: 6, plane: read(through), frame: 0, local: crate::IDENTITY });
        cases.push(("7", doc));
        let mut doc = Document::default();
        let combine = json!({"type": "combine", "target": "A", "tools": ["B"], "operation": "cut",
            "placement": [{"type": "concentric", "target": away, "tool": origin}]});
        doc.add_feature(read(combine), Some("Fit")).unwrap();
        cases.push(("Fit", doc));
        for seat in [json!({"type": "origin", "origin": origin}), json!({"type": "sketch_point", "sketch": 3, "point": "p2"})] {
            let mut doc = Document::default();
            doc.add_feature(read(json!({"type": "amalgam_tag", "remove": ["A"], "seat": seat})), Some("Tool")).unwrap();
            cases.push(("Tool", doc));
        }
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

    /// Every place in a saved type that can name a sketch point, as [`places`] finds them, by what
    /// reads it for [`Document::sketch_point_users`], or why nothing has to.
    const KNOWN: [(&str, &str); 6] = [
        (
            "read by the walks over geometry (`stands_on`), as are the picks of every type that derives `Walk`",
            "PlaneRef GeoRef AxisDef PointDef ScaleAbout.Pick.at MemberPair.a MemberPair.b PatternEnd.target \
             FeatureKind.Revolve.axis FeatureKind.SurfaceRevolve.axis FeatureKind.Coil.axis_ref \
             PlaneAttachment AttachmentDirection Revolve.axis",
        ),
        (
            "read by `feature_on`",
            "FeatureKind.Hole.points SketchPoints.ids FeatureKind.Loft.sections LoftSection.point FeatureKind.Align.from_frame \
             FeatureKind.Align.to_frame AlignFrame.Origin.origin AlignFrame.SketchPoint.point FeatureKind.AmalgamTag.seat \
             FeatureKind.Combine.placement CombineConstraint.target CombineConstraint.tool FeatureKind.Sketch.sketch",
        ),
        (
            "read by `snap_on` and `source_on`",
            "JointOrigin.snap Snap.Plane.plane Snap.BetweenFaces.snap Snap.Axis.axis Snap.SketchPoint.point AxisRef.Target \
             AxisTarget.Geo.geo Link.source LinkSource.SketchPoint.point LinkSource.Intersection.a LinkSource.Intersection.b \
             LinkSource.FaceOffset.from",
        ),
        (
            "read by `Document::sketch_point_users` itself",
            "Joint.a Joint.b NamedOrigin.origin Coupling.Gear.ra Coupling.Gear.rb Coupling.RackPinion.radius Coupling.Screw.pitch \
             Coupling.Cam Cam.tip Follower.Roller.radius Size.Circle MotionTrace.point OccurrenceMirror.plane Canvas.plane \
             Canvas.anchor CanvasAnchor.bottom_left CanvasAnchor.bottom_right CanvasAnchor.top_left PlaneSource.Plane.plane \
             AnnotationPlane.sketch",
        ),
        (
            "a point of a Hole feature, which holds it itself (a callout, a member of a pattern)",
            "HoleRef.point PatternMemberIdentity.SketchPoint.point PatternMemberKey.Stable",
        ),
        (
            "names no sketch point: another name or an option, a face's fixed plane, a drawing's own sketch (it has no projections)",
            "AnnotationPlane.name ModelDimension.Sketch.constraint Loop3d.last LinkSource.OnSurface.body \
             BoundCurve.endpoint_vertices LinkedCanvasFace.plane SheetSketch.name SheetSketch.sketch \
             ParamUser.SheetSketch.drawing_name ParamUser.SheetSketch.name FeatureKind.Split.line \
             FeatureKind.FrameMember.body_name FeatureKind.FrameMember.names FeatureKind.FrameMember.turns \
             FeatureKind.SheetBase.rule FeatureKind.SheetBead.shape FeatureKind.SheetContour.orientation \
             FeatureKind.SheetContour.rule FeatureKind.SheetFlange.bend_relief_shape FeatureKind.SheetFlange.corner_relief_shape \
             FeatureKind.SheetFlange.height_from FeatureKind.SheetFlange.position FeatureKind.SheetFold.position \
             FeatureKind.SheetJog.measure FeatureKind.SheetJog.position FeatureKind.SheetPerforate.cut \
             FeatureKind.SheetPerforate.pattern FeatureKind.Patch.spatial_loops",
        ),
    ];

    /// The places in the saved types (`derive(Serialize)`) of a source file that can name a sketch
    /// point, as `Type.field` or `Type.Variant.field`: a field of a type that holds a point some
    /// other way than the geometry walk reads, a plane or a pick in a type that does not derive
    /// `Walk`, a text called a point, and a text beside a sketch that is not called a curve. Read
    /// from the source as rustfmt leaves it, since the types do not say it themselves.
    fn places(source: &str) -> BTreeSet<String> {
        const HOLDERS: [&str; 16] = [
            "JointOrigin",
            "Snap",
            "AxisRef",
            "AxisTarget",
            "LinkSource",
            "Link",
            "Sketch",
            "SketchPoints",
            "LoftSection",
            "AlignFrame",
            "CombineConstraint",
            "CanvasAnchor",
            "PatternMemberIdentity",
            "HoleRef",
            "Size",
            "Cam",
        ];
        const CURVES: [&str; 9] = ["curve", "curves", "path", "lines", "wire", "wires", "loop_3d", "outer", "holes"];
        let words = |text: &str| -> Vec<String> {
            text.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()).map(str::to_string).collect()
        };
        let mut found = BTreeSet::new();
        // the type being read: its name, whether it is an enum and whether it derives `Walk`
        let mut item: Option<(String, bool, bool)> = None;
        let mut derives: Vec<String> = Vec::new();
        let (mut variant, mut fields) = (String::new(), Vec::<(String, Vec<String>)>::new());
        let source = source.replace("\r\n", "\n");
        for line in source.split("\n#[cfg(test)]\nmod ").next().unwrap_or_default().lines() {
            let code = line.split("//").next().unwrap_or_default().trim_end();
            let text = code.trim_start();
            let Some((name, is_enum, walked)) = item.clone() else {
                let declared = words(text);
                let at = declared.iter().take(3).position(|w| w == "struct" || w == "enum");
                if text.starts_with("#[derive(") {
                    derives = declared;
                } else if let Some(name) = at.and_then(|at| declared.get(at + 1)).filter(|_| code == text && code.ends_with('{')) {
                    let derived = |what: &str| derives.iter().any(|d| d == what);
                    if derived("Serialize") {
                        item = Some((name.clone(), at.and_then(|at| declared.get(at)).is_some_and(|w| w == "enum"), derived("Walk")));
                    }
                    variant.clear();
                    fields.clear();
                } else if !text.is_empty() && !text.starts_with('#') {
                    derives.clear();
                }
                continue;
            };
            let ends = code == "}";
            let opens = is_enum && code.len() == text.len() + 4 && text.starts_with(char::is_uppercase);
            if ends || opens {
                let sketch = fields.iter().any(|(field, of)| field == "sketch" || of.iter().any(|w| w == "SketchId"));
                for (field, of) in fields.drain(..) {
                    let has = |what: &[&str]| of.iter().any(|w| what.contains(&w.as_str()));
                    let point = field.contains("point") || (sketch && !CURVES.contains(&field.as_str()));
                    if has(&HOLDERS) || (!walked && has(&["PlaneRef", "GeoRef"])) || (point && has(&["String"])) {
                        found.insert(
                            [name.as_str(), variant.as_str(), field.as_str()]
                                .into_iter()
                                .filter(|part| !part.is_empty())
                                .collect::<Vec<_>>()
                                .join("."),
                        );
                    }
                }
                if ends {
                    item = None;
                    derives.clear();
                    continue;
                }
                variant = words(text).into_iter().next().unwrap_or_default();
            }
            let inner = match text.find(['(', '{']) {
                Some(at) if opens && text[at..].starts_with('(') => {
                    fields.push((String::new(), words(&text[at..])));
                    continue;
                }
                Some(at) if opens => &text[at + 1..],
                _ if opens || text.starts_with('#') => continue,
                _ => text,
            };
            for (field, of) in inner.split(", ").filter_map(|piece| piece.split_once(": ")) {
                fields.push((words(field).pop().unwrap_or_default(), words(of)));
            }
        }
        found
    }

    /// A saved reference to a sketch point that `sketch_point_users` does not read lets a command
    /// take the point away under it, and nothing else says so. Each place in the saved types that can
    /// name one is listed in [`KNOWN`] with what reads it, so a new one fails here until it is.
    #[test]
    fn each_saved_place_for_a_sketch_point_is_known() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let (mut stack, mut scanned) = (vec![src.clone()], 1);
        let mut found = places(&std::fs::read_to_string(src.join("../../sketch/src/link.rs")).unwrap());
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
                if path.is_dir() {
                    // the readers of old files, whose types are not the design's
                    stack.extend((name != "format" && !name.ends_with("tests")).then_some(path));
                } else if name.ends_with(".rs") && !name.ends_with("tests.rs") {
                    scanned += 1;
                    found.extend(places(&std::fs::read_to_string(&path).unwrap()));
                }
            }
        }
        assert!(scanned > 100, "the design's types were scanned ({scanned} files)");
        // a known name covers the place it names and every place in the type it names
        let covers = |known: &str, place: &str| {
            place.strip_prefix(known).is_some_and(|rest| rest.is_empty() || (!known.contains('.') && rest.starts_with('.')))
        };
        let known: Vec<&str> = KNOWN.iter().flat_map(|(_, names)| names.split_whitespace()).collect();
        let new: Vec<&String> = found.iter().filter(|place| !known.iter().any(|k| covers(k, place))).collect();
        assert!(new.is_empty(), "these can name a sketch point: read them in `sketch_point_users`, then list them in `KNOWN`: {new:?}");
        let gone: Vec<&&str> = known.iter().filter(|k| !found.iter().any(|place| covers(k, place))).collect();
        assert!(gone.is_empty(), "no such place any more; take it out of `KNOWN`: {gone:?}");
    }

    /// The scan finds a reference in each form the design's types use, and only in a saved type.
    #[test]
    fn a_new_place_for_a_sketch_point_is_found() {
        let of = |derive: &str, body: &str| Vec::from_iter(places(&format!("/// A type.\n#[derive({derive})]\n#[serde(default)]\n{body}\n}}\n")));
        let saved = "Clone, Serialize, Deserialize";
        assert_eq!(of(saved, "pub struct Tip {\n    pub sketch: SketchId,\n    /// Its end.\n    pub apex: Option<String>,"), ["Tip.apex"]);
        assert_eq!(of(saved, "pub enum End {\n    Free,\n    At { sketch: u64, point: String },"), ["End.At.point"]);
        assert_eq!(of(saved, "pub enum End {\n    At {\n        sketch: u64,\n        end: String,\n    },\n    Free,"), ["End.At.end"]);
        assert_eq!(of(saved, "enum End {\n    On(JointOrigin),"), ["End.On"]);
        assert_eq!(of(saved, "pub struct Tip {\n    plane: Option<PlaneRef>,\n    pub name: String,"), ["Tip.plane"]);
        assert!(of(&format!("{saved}, solidcraft_derive::Walk"), "pub struct Tip {\n    pub plane: PlaneRef,").is_empty());
        assert!(of("Clone", "pub struct Tip {\n    pub sketch: u64,\n    pub apex: String,").is_empty());
        assert!(of(saved, "pub struct Tip {\n    pub sketch: u64,\n    pub curve: String,").is_empty());
    }
}
