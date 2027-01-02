//! Fixtures for the golden records in `feature_walk_tests`: one feature per variant (and per
//! fillet style, pattern, hole kind and construction definition), each expression field holding
//! its own name, plus the reference fields `with_refs` sets.

use serde_json::{Value, json};

fn plane(chain: &str) -> Value {
    json!({"type": "at_angle", "angle": format!("{chain}.angle"), "axis_origin": [0, 0, 0], "axis_dir": [1, 0, 0],
        "base": {"type": "offset", "distance": format!("{chain}.offset"), "base": {"type": "construction", "feature": 8}}})
}

fn geo_plane(chain: &str) -> Value {
    json!({"type": "plane", "plane": plane(chain)})
}

fn along(chain: &str) -> Value {
    json!({"type": "along_path", "path": {"type": "edge", "at": [0, 0, 0]}, "t": format!("{chain}.t"), "distance": format!("{chain}.further")})
}

pub(super) fn fixtures() -> Vec<(&'static str, Value)> {
    let o = [0, 0, 0];
    let sk = serde_json::to_value(solidcraft_sketch::Sketch::new()).unwrap();
    let extent = |n: &str| {
        json!({"distance": format!("{n}.distance"), "distance2": format!("{n}.distance2"), "start_offset": format!("{n}.start_offset"),
            "taper": format!("{n}.taper"), "taper2": format!("{n}.taper2"), "to_offset": format!("{n}.to_offset"),
            "profile_offset": format!("{n}.profile_offset")})
    };
    let fillet = |style: Value| json!({"type": "fillet", "edges": [o], "radius": "fillet.radius", "style": style});
    let pattern = |p: Value| json!({"type": "pattern", "features": [7], "pattern": p});
    let hole =
        |h: Value| json!({"type": "hole", "position": o, "direction": [0, 0, 1], "diameter": "hole.diameter", "depth": "hole.depth", "hole": h});
    vec![
        ("newer_file_feature", json!({"type": "newer_file_feature", "raw": {"type": "gyroid_lattice", "cell": 2}})),
        (
            "frame_end_cap",
            json!({"type":"frame_end_cap","ends":[{"plane":plane("cap1"),"member":{"feature":7,"line":"l1"}}],"thickness":"cap.thickness","ratio":"cap.ratio","chamfer":"cap.chamfer","direction":"inward"}),
        ),
        (
            "frame_end_plate",
            json!({"type":"frame_end_plate","mark":"EP-1",
                "variant":{"profile":{"source":"library","profile":{"kind":"rect_tube","width":40,"height":40,"wall":3}},"tilt":0.0,"axis":"y"},
                "ends":[{"plane":plane("ep1"),"member":{"feature":7,"line":"l1"},"number":1}],
                "plate":{"x0":"ep.x0","x1":"ep.x1","y0":"ep.y0","y1":"ep.y1","thickness":"ep.thickness","hole":"ep.hole","edge_limit":"ep.edge_limit",
                    "chamfer":{"corner":"ep.corner","top":"ep.top","bottom":"ep.bottom","hole_top":"ep.hole_top","hole_bottom":"ep.hole_bottom"}},
                "holes":[{"x":"ep.hole1.x","y":"ep.hole1.y"},{"x":"ep.hole2.x","y":"ep.hole2.y","vertical":true}],
                "bolt":"ep.bolt","slot":"ep.slot",
                "face":{"plate":{"x0":"fp.x0","x1":"fp.x1","y0":"fp.y0","y1":"fp.y1","thickness":"fp.thickness","hole":"fp.hole","edge_limit":"fp.edge_limit",
                    "chamfer":{"corner":"fp.corner","top":"fp.top","bottom":"fp.bottom","hole_top":"fp.hole_top","hole_bottom":"fp.hole_bottom"}},"slot":"fp.slot"},
                "direction":"inward"}),
        ),
        (
            "frame_end_plate_mating",
            json!({"type":"frame_end_plate","mark":"EP-2",
                "variant":{"profile":{"source":"library","profile":{"kind":"rect_tube","width":40,"height":40,"wall":3}},"tilt":0.0,"axis":"y"},
                "ends":[{"plane":plane("ep2"),"member":{"feature":7,"line":"l1"},"number":1}],
                "plate":{"x0":"ep2.x0","x1":"ep2.x1","y0":"ep2.y0","y1":"ep2.y1","thickness":"ep2.thickness",
                    "chamfer":{"corner":"ep2.corner","top":"ep2.top","bottom":"ep2.bottom","hole_top":"ep2.hole_top","hole_bottom":"ep2.hole_bottom"}},
                "holes":[{"x":"ep2.hole1.x","y":"ep2.hole1.y"}],
                "bolt":"ep2.bolt","slot":"ep2.slot",
                "mating":{"hole":"mt.hole","slot":"mt.slot","hole_top":"mt.hole_top","hole_bottom":"mt.hole_bottom"},
                "direction":"outward"}),
        ),
        ("frame_member_turn", json!({"type":"frame_member_turn","member":{"feature":7,"line":"l1"},"angle":"turn.angle"})),
        (
            "form",
            json!({"type":"form","definition":{
                "placement":{"origin":[2,3,4],"axes":[[1,0,0],[0,1,0],[0,0,1]]},
                "cage":{"points":[[0,0,0],[10,0,0],[10,10,0],[0,10,0]],"faces":[[0,1,2,3]]},
                "parameters":{"kind":"face","dimensions":[10,10,10],"segments":[1,1,1]}},"tolerance":"form.tolerance","targets":["B"]}),
        ),
        (
            "surface_tspline",
            json!({"type":"surface_tspline","definition":{
                "placement":{"origin":[2,3,4],"axes":[[1,0,0],[0,1,0],[0,0,1]]},
                "degree":[1,1],"s":[0,1],"t":[0,1],"runs":[{"column":[0,0,1]},{"column":[1,0,1]},{"row":[0,0,1]},{"row":[1,0,1]}],
                "points":[[0,0,0],[10,0,0],[0,10,0],[10,10,0]],"weights":[1,1,1,1]},
                "attached":[{"side":"t0","body":"B","edges":[[5,0,0]],"order":"g1","pins":[{"edge":[5,0,0],"face":[5,-1,0]}]}]}),
        ),
        (
            "surface_tspline_curves",
            json!({"type":"surface_tspline","definition":{
                "placement":{"origin":[2,3,4],"axes":[[1,0,0],[0,1,0],[0,0,1]]},
                "degree":[1,1],"s":[0,1],"t":[0,1],"runs":[{"column":[0,0,1]},{"column":[1,0,1]},{"row":[0,0,1]},{"row":[1,0,1]}],
                "points":[[0,0,0],[10,0,0],[0,10,0],[10,10,0]],"weights":[1,1,1,1]},
                "attached":[{"side":"t1","curves":[{"sketch":1,"curve":"w1"}],"order":"g0"}]}),
        ),
        // A filled opening joined to its body: its rim's body, edges, own orders and marks.
        (
            "surface_tspline_fill",
            json!({"type":"surface_tspline","definition":{
                "placement":{"origin":[2,3,4],"axes":[[1,0,0],[0,1,0],[0,0,1]]},
                "degree":[1,1],"s":[0,1],"t":[0,1],"runs":[{"column":[0,0,1]},{"column":[1,0,1]},{"row":[0,0,1]},{"row":[1,0,1]}],
                "points":[[0,0,0],[10,0,0],[0,10,0],[10,10,0]],"weights":[1,1,1,1]},
                "sewn":{"body":"B"},
                "start":{"kind":"fill","spans":1,"offsets":[[0,0,1]],"rim":{"body":"B","edges":[[5,0,0],[5,10,0]],"order":"g1",
                    "edge_orders":[{"edge":[5,0,0],"order":"g0"}],"corners":[{"at":[0,0,0],"as":"corner"}]}}}),
        ),
        // A replaced face: the face it takes the place of, and an edge with its own order. The
        // offsets are displacements in the definition's frame, which its placement carries.
        (
            "surface_tspline_replace",
            json!({"type":"surface_tspline","definition":{
                "placement":{"origin":[2,3,4],"axes":[[1,0,0],[0,1,0],[0,0,1]]},
                "degree":[1,1],"s":[0,1],"t":[0,1],"runs":[{"column":[0,0,1]},{"column":[1,0,1]},{"row":[0,0,1]},{"row":[1,0,1]}],
                "points":[[0,0,0],[10,0,0],[0,10,0],[10,10,0]],"weights":[1,1,1,1]},
                "sewn":{"body":"B","face":{"name":"F1:top","at":[5,5,0]}},
                "start":{"kind":"replace","spans":1,"offsets":[[0,0,1]],"order":"g0","edge_orders":[{"edge":[5,0,0],"order":"g1"}]}}),
        ),
        (
            "dogbone",
            json!({"type": "dogbone", "edges": [o], "faces": [o], "diameter": "dogbone.diameter", "style": "minimal", "gap": "dogbone.gap",
                "max_angle": "dogbone.max_angle", "along": [0, 0, 1]}),
        ),
        (
            "frame_gusset",
            json!({"type":"frame_gusset","supports":[{"plane":plane("gusset1"),"member":{"feature":7,"line":"l1"}},{"plane":plane("gusset2"),"member":null}],"leg1":"gusset.leg1","leg2":"gusset.leg2","thickness":"gusset.thickness","relief":"gusset.relief","clip":"gusset.clip","offset":"gusset.offset","placement":"center"}),
        ),
        (
            "frame_joint_plate",
            json!({"type":"frame_joint_plate","joints":[{"plane":plane("jp1"),"members":[{"member":{"feature":7,"line":"l1"},"reach":"jp.member_reach"},{"member":{"feature":7,"line":"l2"}}]}],"reach":"jp.reach","fit_holes":3,"edges":"straight","thickness":"jp.thickness","sides":"one","cutback":"jp.cutback","setback":"jp.setback","lines":"two","pattern":"staggered","hole_diameter":"jp.hole_diameter","edge_distance":"jp.edge_distance","pitch":"jp.pitch","gauge":"jp.gauge","end_clearance":"jp.end_clearance","weld":{"prep":"bevel_top","leg":"jp.leg","angle":"jp.bevel_angle","land":"jp.land","top_chamfer":"jp.top_chamfer"},"hole_chamfer":"jp.hole_chamfer","fixing":"wood_screw","pilot_depth":"jp.pilot_depth","pilot_diameter":"jp.pilot_diameter"}),
        ),
        (
            "body_transfer",
            json!({"type": "body_transfer", "bodies": ["B"], "from": 0, "to": 1, "transform": [[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]]}),
        ),
        ("sketch", json!({"type": "sketch", "plane": plane("sketch"), "sketch": sk.clone()})),
        ("sketch_along_path", json!({"type": "sketch", "plane": along("sketch"), "sketch": sk})),
        ("extrude", json!({"type": "extrude", "sketch": 1, "profiles": {"type": "all"}, "extent": extent("extrude")})),
        (
            "extrude_thin",
            json!({"type": "extrude", "sketch": 1, "profiles": {"type": "all"}, "extent": extent("thin"),
                "thin": {"curves": ["c1"], "thickness": "thin.thickness", "side": "two_sides", "thickness2": "thin.thickness2"}}),
        ),
        (
            "revolve",
            json!({"type": "revolve", "sketch": 1, "profiles": {"type": "all"}, "axis": {"type": "world", "axis": "X"}, "angle": "revolve.angle", "angle2": "revolve.angle2"}),
        ),
        ("fillet_constant", fillet(json!({"type": "constant"}))),
        ("fillet_chord", fillet(json!({"type": "chord"}))),
        ("fillet_curvature", fillet(json!({"type": "curvature"}))),
        ("fillet_variable", fillet(json!({"type": "variable", "radius2": "fillet.radius2", "start": o, "mid": [[0.5, "fillet.mid"]]}))),
        ("fillet_spline", fillet(json!({"type": "spline", "start": o, "knots": [0.0, 1.0], "radii": ["fillet.r1", "fillet.r2", "fillet.r3"]}))),
        (
            "chamfer",
            json!({"type": "chamfer", "edges": [o], "distance": "chamfer.distance", "distance2": "chamfer.distance2", "angle": "chamfer.angle"}),
        ),
        (
            "vertex_chamfer",
            json!({"type": "vertex_chamfer", "vertices": [o], "distance": "vchamfer.distance", "distance2": "vchamfer.distance2", "distance3": "vchamfer.distance3"}),
        ),
        ("box", json!({"type": "box", "corner": ["box.x", "box.y", "box.z"], "length": "box.length", "width": "box.width", "height": "box.height"})),
        ("cylinder", json!({"type": "cylinder", "base": ["cyl.x", "cyl.y", "cyl.z"], "radius": "cyl.radius", "height": "cyl.height"})),
        (
            "cylinder_references",
            json!({"type": "cylinder", "base": o, "radius": "cyl.radius", "height": "cyl.height",
                "references": [{"edge": o, "distance": "cyl.reference1"}, {"edge": o, "distance": "cyl.reference2"}]}),
        ),
        ("sphere", json!({"type": "sphere", "center": ["sph.x", "sph.y", "sph.z"], "radius": "sph.radius"})),
        ("torus", json!({"type": "torus", "center": ["tor.x", "tor.y", "tor.z"], "major": "tor.major", "minor": "tor.minor"})),
        (
            "cone",
            json!({"type": "cone", "base": ["cone.x", "cone.y", "cone.z"], "radius": "cone.radius", "top_radius": "cone.top_radius", "height": "cone.height"}),
        ),
        (
            "cone_references",
            json!({"type": "cone", "base": o, "radius": "cone.radius", "top_radius": "cone.top_radius", "height": "cone.height",
                "references": [{"edge": o, "distance": "cone.reference1"}, {"edge": o, "distance": "cone.reference2"}]}),
        ),
        (
            "wedge",
            json!({"type": "wedge", "corner": ["wdg.x", "wdg.y", "wdg.z"], "length": "wdg.length", "width": "wdg.width", "height": "wdg.height",
                "top_x_min": "wdg.x0", "top_x_max": "wdg.x1", "top_z_min": "wdg.z0", "top_z_max": "wdg.z1"}),
        ),
        ("combine", json!({"type": "combine", "target": "A", "tools": ["B"], "operation": "join"})),
        (
            "finger_joint",
            json!({"type": "finger_joint", "bodies": ["A", "B"], "count": 4, "clearance": "joint.clearance",
                "inverted": true, "edge_offset": "joint.edge_offset"}),
        ),
        (
            "pattern_rectangular",
            pattern(
                json!({"type": "rectangular", "dir1": [1, 0, 0], "count1": "rect.count1", "spacing1": "rect.spacing1", "dir2": [0, 1, 0], "count2": "rect.count2", "spacing2": "rect.spacing2"}),
            ),
        ),
        ("pattern_circular", pattern(json!({"type": "circular", "origin": o, "axis": [0, 0, 1], "count": "circ.count", "angle": "circ.angle"}))),
        ("pattern_path", pattern(json!({"type": "path", "path_sketch": 1, "path": ["l1"], "count": "path.count", "spacing": "path.spacing"}))),
        ("mirror", json!({"type": "mirror", "features": [7], "plane": plane("mirror")})),
        ("hole_simple", hole(json!({"type": "simple"}))),
        ("hole_drilled", hole(json!({"type": "drilled", "tip_angle": "hole.tip_angle"}))),
        ("hole_counterbore", hole(json!({"type": "counterbore", "cb_diameter": "hole.cb_diameter", "cb_depth": "hole.cb_depth"}))),
        (
            "hole_countersink",
            hole(
                json!({"type": "countersink", "cs_diameter": "hole.cs_diameter", "cs_angle": "hole.cs_angle", "head_clearance": "hole.head_clearance"}),
            ),
        ),
        ("hole_references", {
            let mut h = hole(json!({"type": "simple"}));
            h["references"] = json!([{"edge": o, "distance": "hole.reference1"}, {"edge": o, "distance": "hole.reference2"}]);
            h
        }),
        ("hole_hardware", {
            let mut h = hole(json!({"type": "simple"}));
            h["hardware"] = json!({"kind": "stud", "thread": "M3", "length": "hole.hardware_length", "part": "stud.m3"});
            h
        }),
        // A print allowance (#36051) is walked after the inputs a build before it knew.
        ("hole_allowance", {
            let mut h = hole(json!({"type": "counterbore", "cb_diameter": "hole.cb_diameter", "cb_depth": "hole.cb_depth"}));
            h["allowance"] = json!("hole.allowance");
            h["clearance"] = json!({"size": "M3", "fit": "normal", "head": "ISO 4762", "head_diameter": "hole.cb_diameter"});
            h
        }),
        ("thread", json!({"type": "thread", "face": o, "length": "thread.length"})),
        // A clearance (#4087) is walked after the chamfer inputs: names and `dN` parameters go by
        // position, so the inputs a build before it knew keep theirs.
        (
            "thread_with_clearance",
            json!({"type": "thread", "face": o, "length": "thread.length", "tip": "start", "chamfer_angle": "thread.chamfer_angle",
                "chamfer_depth": "thread.chamfer_depth", "clearance": "thread.clearance"}),
        ),
        (
            "shaft_spline",
            json!({"type": "shaft_spline", "shaft": o, "shaft_start": o, "bore": o, "bore_start": o, "form": "involute",
                "teeth": "shaft_spline.teeth", "length": "shaft_spline.length",
                "module": "shaft_spline.module", "pressure_angle": "shaft_spline.pressure_angle", "addendum": "shaft_spline.addendum",
                "dedendum": "shaft_spline.dedendum", "root_fillet": "shaft_spline.root_fillet", "profile_shift": "shaft_spline.profile_shift",
                "thinning": "shaft_spline.thinning", "hub_addendum": "shaft_spline.hub_addendum", "tip_clearance": "shaft_spline.tip_clearance",
                "form_clearance": "shaft_spline.form_clearance", "major_diameter": "shaft_spline.major_diameter",
                "minor_diameter": "shaft_spline.minor_diameter", "tooth_width": "shaft_spline.tooth_width", "flank_angle": "shaft_spline.flank_angle",
                "root_round": "shaft_spline.root_round", "tip_size": "shaft_spline.tip_size", "major_clearance": "shaft_spline.major_clearance",
                "minor_clearance": "shaft_spline.minor_clearance", "hub_tip_round": "shaft_spline.hub_tip_round",
                "side_clearance": "shaft_spline.side_clearance", "hub_root_round": "shaft_spline.hub_root_round",
                "hub_diameter": "shaft_spline.hub_diameter", "master_angle": "shaft_spline.master_angle",
                "cutter_diameter": "shaft_spline.cutter_diameter", "end_chamfer": "shaft_spline.end_chamfer",
                "entry_chamfer": "shaft_spline.entry_chamfer", "end_chamfer_distance2": "shaft_spline.end_chamfer_distance2",
                "end_chamfer_angle": "shaft_spline.end_chamfer_angle", "entry_chamfer_distance2": "shaft_spline.entry_chamfer_distance2",
                "entry_chamfer_angle": "shaft_spline.entry_chamfer_angle"}),
        ),
        ("loft", json!({"type": "loft", "sections": []})),
        ("sweep", json!({"type": "sweep", "sketch": 1, "profiles": {"type": "all"}, "path_sketch": 2, "path": ["l1"]})),
        (
            "sweep_options",
            json!({"type": "sweep", "sketch": 1, "profiles": {"type": "all"}, "path_sketch": 2, "path": ["l1"],
                "orientation": {"direction": [0, 1, 0]}, "twist": "sweep.twist", "scale": "sweep.scale"}),
        ),
        (
            "sweep_square_to_faces",
            json!({"type": "sweep", "sketch": 1, "profiles": {"type": "all"}, "path_sketch": 2, "path": ["l1"],
                "orientation": {"faces": {"body": "B", "faces": [o, o], "angle": "sweep.angle"}}, "twist": "sweep.twist"}),
        ),
        ("shell", json!({"type": "shell", "faces": [o], "thickness": "shell.thickness"})),
        ("dome", json!({"type": "dome", "face": o, "height": "dome.height"})),
        ("draft", json!({"type": "draft", "faces": [o], "angle": "draft.angle", "neutral": plane("draft_neutral"), "pull": [0, 0, 1]})),
        (
            "parting_draft",
            json!({"type": "parting_draft", "plane": plane("parting_plane"), "angle": "parting_draft.angle", "normal": [0, 0, 1], "exclude": [o]}),
        ),
        ("construction_plane", json!({"type": "construction_plane", "plane": plane("cplane")})),
        (
            "construction_plane_square_to_line",
            json!({"type": "construction_plane", "plane": {"type": "square_to_line",
                "line": {"type": "edge", "at": [1.0, 2.0, 3.0]}, "point": {"type": "point", "p": [4.0, 5.0, 6.0]}, "distance": "square.distance"}}),
        ),
        ("split", json!({"type": "split", "body": "B", "plane": plane("split")})),
        ("split_line", json!({"type": "split", "body": "B", "plane": plane("split_line")})),
        (
            "construction_axis",
            json!({"type": "construction_axis", "def": {"type": "two_planes", "a": geo_plane("axis_a"), "b": geo_plane("axis_b")}}),
        ),
        (
            "construction_point_planes",
            json!({"type": "construction_point", "def": {"type": "three_planes", "a": geo_plane("pt_a"), "b": geo_plane("pt_b"), "c": geo_plane("pt_c")}}),
        ),
        (
            "construction_point_along",
            json!({"type": "construction_point", "def": {"type": "along_path", "path": {"type": "edge", "at": o}, "t": "pt.t"}}),
        ),
        ("split_face", json!({"type": "split_face", "faces": [o], "plane": plane("split_face")})),
        ("scale", json!({"type": "scale", "bodies": ["B"], "factor": "scale.factor", "factors": ["scale.x", "scale.y", "scale.z"]})),
        ("offset_face", json!({"type": "offset_face", "faces": [o], "distance": "offset_face.distance"})),
        (
            "transform_face",
            json!({"type": "transform_face", "face": o, "body": "B", "translate": ["tx", "ty", "tz"],
                "rotate_axis": [0, 0, 1], "origin": ["ox", "oy", "oz"], "angle": "turn"}),
        ),
        ("delete_face", json!({"type": "delete_face", "faces": [o]})),
        ("bounding_solid", json!({"type": "bounding_solid", "bodies": ["B"], "margin": "bounding.margin"})),
        ("pipe", json!({"type": "pipe", "path_sketch": 1, "path": ["l1"], "diameter": "pipe.diameter", "wall": "pipe.wall"})),
        ("cable_body", json!({"type": "cable_body", "route": 7})),
        (
            "solid_sweep",
            json!({"type": "solid_sweep", "tool": "B", "motion": "screw", "path_sketch": 1, "path": ["l1"], "axis": ["solid_sweep.ax", "0", "1"], "origin": ["solid_sweep.x", "solid_sweep.y", "solid_sweep.z"], "distance": "solid_sweep.distance", "angle": "solid_sweep.angle", "pitch": "solid_sweep.pitch"}),
        ),
        (
            "frame_member",
            json!({"type": "frame_member", "path_sketch": 1, "lines": ["l1"],
                "profile": {"source": "library", "profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}}, "angle": "frame_member.angle",
                "pairs": [{"id": "pair1", "a": {"type": "construct_point", "feature": 3}, "b": {"type": "vertex", "at": o}}], "next_pair": 2}),
        ),
        (
            "frame_member_sketch",
            json!({"type": "frame_member", "path_sketch": 1, "profile": {"source": "sketch", "sketch": 2, "profiles": {"type": "all"}},
                "anchor": "bottom_left", "mirror": true}),
        ),
        ("frame_cope", json!({"type": "frame_cope", "member": "B", "tools": ["B"], "end": "start"})),
        (
            "frame_trim",
            json!({"type": "frame_trim", "members": [{"feature": 3, "line": "l1"}],
                "to": [{"type": "member", "member": {"feature": 3, "line": "l2"}, "side": "left"}, {"type": "plane", "plane": plane("frame_trim")}],
                "end": "start", "gap": "frame_trim.gap"}),
        ),
        (
            "frame_plate",
            json!({"type":"frame_plate","member":{"feature":7,"line":"line1"},"plane":plane("plate"),"shape":{"shape":"rectangle","width":"plate.width","height":"plate.height"},"holes":{"pattern":"circle","diameter":"plate.hole","pitch_diameter":"plate.pitch","count":6,"angle":"plate.hole_angle"},"thickness":"plate.thickness","offset":"plate.offset","x_offset":"plate.x","y_offset":"plate.y","angle":"plate.angle"}),
        ),
        ("emboss", json!({"type": "emboss", "sketch": 1, "profiles": {"type": "all"}, "depth": "emboss.depth"})),
        ("rib", json!({"type": "rib", "sketch": 1, "curves": ["l1"], "thickness": "rib.thickness", "depth": "rib.depth"})),
        ("replace_face", json!({"type": "replace_face", "faces": [o], "target": plane("replace_face")})),
        ("align", json!({"type": "align", "bodies": ["B"], "from": o, "to": o})),
        (
            "coil",
            json!({"type": "coil", "base": ["coil.x", "coil.y", "coil.z"], "diameter": "coil.diameter", "pitch": "coil.pitch", "turns": "coil.turns", "section_size": "coil.section_size", "start_angle": "coil.start_angle"}),
        ),
        (
            "coil_profile",
            json!({"type": "coil", "base": ["coil_profile.x", "coil_profile.y", "coil_profile.z"], "sketch": 1, "profiles": {"type": "indices", "indices": [0]}, "pitch": "coil_profile.pitch", "turns": "coil_profile.turns"}),
        ),
        (
            "cell_grid",
            json!({"type": "cell_grid", "sketch": 1, "profiles": {"type": "indices", "indices": [0]}, "sides": "cell_grid.sides", "size": "cell_grid.size", "web": "cell_grid.web", "angle": "cell_grid.angle", "margin": "cell_grid.margin", "anchor": ["cell_grid.x", "cell_grid.y", "cell_grid.z"], "depth": "cell_grid.depth"}),
        ),
        (
            "living_hinge",
            json!({"type": "living_hinge", "sketch": 1, "profiles": {"type": "indices", "indices": [0]}, "slot_length": "living_hinge.slot_length", "bridge": "living_hinge.bridge", "row_spacing": "living_hinge.row_spacing", "slot_width": "living_hinge.slot_width", "angle": "living_hinge.angle", "margin": "living_hinge.margin", "anchor": ["living_hinge.x", "living_hinge.y", "living_hinge.z"], "clip": "shorten"}),
        ),
        (
            "tab_slot",
            json!({"type": "tab_slot", "tab_plates": [], "slot_plates": [], "next_plate_key": 3, "count": "tab_slot.count", "spacing": "tab_slot.spacing", "tab_width": "tab_slot.tab_width", "end_distance": "tab_slot.end_distance", "clearance": "tab_slot.clearance", "thickness_clearance": "tab_slot.thickness_clearance", "protrusion": "tab_slot.protrusion", "seed": "tab_slot.seed", "width_jitter": "tab_slot.width_jitter", "tip_chamfer": "tab_slot.tip_chamfer", "relief": "dogbone", "bit_diameter": "tab_slot.bit_diameter"}),
        ),
        ("sheet_base", json!({"type": "sheet_base", "sketch": 1, "profiles": {"type": "all"}})),
        ("sheet_contour", json!({"type": "sheet_contour", "sketch": 1, "curves": ["l1"], "distance": "contour.distance"})),
        (
            "sheet_flange",
            json!({"type": "sheet_flange", "edges": [{"point": o, "angle": "flange.e1_angle", "height": "flange.e1_height"}, {"point": o, "angle": null, "height": "flange.e2_height"}], "height": "flange.height", "angle": "flange.angle", "radius": "flange.radius", "corner_relief_shape": "round", "corner_relief": "flange.relief"}),
        ),
        (
            "sheet_flange_with_corners",
            json!({"type": "sheet_flange", "body": "B", "edges": [{"point": o, "angle": "flange.e1_angle", "height": "flange.e1_height"}, {"point": o, "angle": null, "height": "flange.e2_height"}], "height": "flange.height", "angle": "flange.angle", "radius": "flange.radius", "corner_relief_shape": "round", "corner_relief": "flange.relief",
            "corners": [
                {"covering": "F7:cap.surface|F7:bend.inner", "covered": "F8:cap.surface|F8:bend.inner", "kind": "partial_overlap", "overlap": "flange.corner_overlap", "gap": "flange.corner_gap"},
                {"covering": "F12:tab(F7:cap.surface)|F12:bend.inner", "covered": "F9:cap.surface|F9:bend.inner", "kind": "full_overlap", "overlap": "flange.inactive_overlap", "gap": "flange.second_corner_gap"}
            ]}),
        ),
        (
            "sheet_corner_join",
            json!({"type": "sheet_corner_join", "body": "B", "covering": "F7:cap.surface|F7:bend.inner", "covered": "F8:cap.surface|F8:bend.inner",
                "kind": "partial_overlap", "overlap": "corner.overlap", "gap": "corner.gap"}),
        ),
        ("sheet_hem", json!({"type": "sheet_hem", "edges": [o], "length": "hem.length", "gap": "hem.gap"})),
        (
            "sheet_perforate",
            json!({
                "type": "sheet_perforate", "diameter": "perforate.diameter", "pitch": "perforate.pitch", "margin": "perforate.margin",
                "sketch": 1, "profiles": {"type": "all"}
            }),
        ),
        (
            "sheet_fold",
            json!({"type": "sheet_fold", "a": o, "b": [1, 0, 0], "angle": "fold.angle", "radius": "fold.radius", "position": "centerline"}),
        ),
        ("sheet_path", json!({"type": "sheet_path", "edge": o, "sketch": 1, "curves": ["l1"], "radius": "path.radius"})),
        (
            "sheet_jog",
            json!({"type": "sheet_jog", "a": o, "b": [1, 0, 0], "offset": "jog.offset", "measure": "outside", "angle": "jog.angle", "radius": "jog.radius", "position": "start"}),
        ),
        ("sheet_tab", json!({"type": "sheet_tab", "sketch": 1, "profiles": {"type": "all"}})),
        (
            "sheet_bead",
            json!({
                "type": "sheet_bead", "sketch": 1, "curves": ["l1"], "depth": "bead.depth", "width": "bead.width", "angle": "bead.angle",
                "crown_width": "bead.crown", "base_radius": "bead.rb", "crown_radius": "bead.rc", "end_length": "bead.end", "margin": "bead.margin"
            }),
        ),
        ("sheet_unfold", json!({"type": "sheet_unfold"})),
        ("sheet_convert", json!({"type": "sheet_convert", "body": "B", "face": o, "engrave": [o]})),
        ("sheet_surface_convert", json!({"type": "sheet_surface_convert", "body": "B", "skip": [o], "engrave": [o]})),
        ("sheet_recognize", json!({"type": "sheet_recognize", "body": "B", "face": o, "skip": [o]})),
        (
            "boss",
            json!({"type": "boss", "position": o, "diameter": "boss.diameter", "height": "boss.height", "hole_diameter": "boss.hole_diameter", "hole_depth": "boss.hole_depth",
            "draft": "boss.draft", "fillet": "boss.fillet", "ribs": "boss.ribs", "rib_thickness": "boss.rib_thickness", "rib_length": "boss.rib_length", "rib_offset": "boss.rib_offset"}),
        ),
        ("lip", json!({"type": "lip", "face": o, "width": "lip.width", "height": "lip.height", "gap": "lip.gap"})),
        (
            "snap_fit",
            json!({"type": "snap_fit", "position": o, "hook": [1, 0, 0], "length": "snap.length", "thickness": "snap.thickness", "width": "snap.width", "catch_depth": "snap.catch_depth", "catch_length": "snap.catch_length"}),
        ),
        (
            "rest",
            json!({"type": "rest", "position": o, "width": "rest.width", "length": "rest.length", "height": "rest.height", "draft": "rest.draft", "thickness": "rest.thickness"}),
        ),
        ("boundary_fill", json!({"type": "boundary_fill", "tools": ["B"], "cells": [o]})),
        ("remove", json!({"type": "remove", "bodies": ["B"]})),
        ("patch", json!({"type": "patch"})),
        ("stitch", json!({"type": "stitch", "bodies": ["B"], "tolerance": "stitch.tolerance"})),
        ("thicken", json!({"type": "thicken", "bodies": ["B"], "thickness": "thicken.thickness", "operation": "new_body"})),
        (
            "thicken_varying",
            json!({"type": "thicken", "bodies": ["B"], "thickness": "thicken_varying.thickness", "operation": "new_body",
                "varying": {"at": [1, 1.5, 1.25], "then": [{"at": [2, 2.5, 2.25], "size": "thicken_varying.next"}]}, "places_on": "B"}),
        ),
        ("surface_extrude", json!({"type": "surface_extrude", "sketch": 1, "extent": extent("surface_extrude")})),
        (
            "surface_revolve",
            json!({"type": "surface_revolve", "sketch": 1, "axis": {"type": "world", "axis": "X"}, "angle": "srev.angle", "angle2": "srev.angle2"}),
        ),
        ("surface_sweep", json!({"type": "surface_sweep", "sketch": 1, "path_sketch": 2, "path": ["l1"]})),
        (
            "surface_sweep_options",
            json!({"type": "surface_sweep", "sketch": 1, "path_sketch": 2, "path": ["l1"],
                "orientation": "parallel", "twist": "surface_sweep.twist", "scale": "surface_sweep.scale"}),
        ),
        ("surface_loft", json!({"type": "surface_loft", "sections": []})),
        (
            "surface_blend",
            json!({"type": "surface_blend", "from": {"body": "B", "edges": [o]}, "to": {"body": "C", "edges": [o]}, "align": [o, o], "seam": [o, o]}),
        ),
        ("surface_offset", json!({"type": "surface_offset", "faces": [o], "distance": "soff.distance", "tolerance": "soff.tolerance"})),
        (
            "surface_midsurface",
            json!({"type": "surface_midsurface", "faces": [o, o], "max_thickness": "smid.max_thickness", "min_thickness": "smid.min_thickness",
                "suppress_holes_below": "smid.suppress_holes_below"}),
        ),
        (
            "surface_fillet",
            json!({"type": "surface_fillet", "a": {"body": "B", "point": o}, "b": {"body": "B", "point": o}, "radius": "sfil.radius"}),
        ),
        (
            "surface_chamfer",
            json!({"type": "surface_chamfer", "a": {"body": "B", "point": o}, "b": {"body": "B", "point": o}, "distance": "schm.distance",
                "distance2": "schm.distance2", "angle": "schm.angle"}),
        ),
        // The Class-A surface family (surface.blend/boundary/match/fair).
        (
            "surface_blend",
            json!({"type": "surface_blend", "from": {"body": "B", "edges": [o]}, "to": {"body": "C", "edges": [o]}, "align": [o, o], "seam": [o, o]}),
        ),
        ("surface_boundary", json!({"type": "surface_boundary", "sketch": 1, "curves": ["l1", "l2"]})),
        (
            "surface_network",
            json!({"type": "surface_network", "u": [{"sketch": 1, "curves": ["l1"]}, {"body": "B", "edges": [o], "continuity": "g1"}], "v": [{"sketch": 2, "curves": ["l1"]}, {"point": o}], "operation": "join"}),
        ),
        ("surface_match", json!({"type": "surface_match", "body": "B", "faces": [o], "target": "C", "edges": [o]})),
        ("surface_fair", json!({"type": "surface_fair", "body": "B", "faces": [o], "tolerance": "sfair.tolerance"})),
        (
            "surface_rebuild",
            json!({"type": "surface_rebuild", "body": "B", "faces": [o], "degree": {"u": 3, "v": 3}, "spans": {"u": 4, "v": 4},
                "tolerance": "srebuild.tolerance", "keeps_directions": true}),
        ),
        (
            "surface_insert_knot",
            json!({"type": "surface_insert_knot", "body": "B", "face": o, "direction": "u", "value": 0.5,
                "made_on": {"degree": {"u": 1, "v": 1}, "count": {"u": 2, "v": 2}, "same_sense": true,
                    "knots": {"u": [0.0, 0.0, 1.0, 1.0], "v": [0.0, 0.0, 1.0, 1.0]},
                    "runs": {"u": [1.0, 0.0, 0.0], "v": [0.0, 1.0, 0.0]}}}),
        ),
        (
            "surface_remove_knots",
            json!({"type": "surface_remove_knots", "body": "B", "face": o, "knots": [{"direction": "v", "value": 0.25, "times": 2}],
                "made_on": {"degree": {"u": 1, "v": 1}, "count": {"u": 2, "v": 4},
                    "knots": {"u": [0.0, 0.0, 1.0, 1.0], "v": [0.0, 0.0, 0.25, 0.25, 1.0, 1.0]},
                    "runs": {"u": [1.0, 0.0, 0.0], "v": [0.0, 1.0, 0.0]}},
                "tolerance": "sremk.tolerance"}),
        ),
        ("surface_convert_to_nurbs", json!({"type": "surface_convert_to_nurbs", "body": "B", "faces": [o]})),
        (
            "surface_from_net",
            json!({"type": "surface_from_net", "net": {"degree": {"u": 1, "v": 1},
                "control_points": [[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]], [[7.0, 8.0, 9.0], [10.0, 11.0, 12.0]]]}}),
        ),
        (
            "edit_face",
            json!({"type": "edit_face", "body": "B", "face": o,
                "field": {"degree": {"u": 1, "v": 1}, "count": {"u": 2, "v": 2}, "knots": {"u": [0.0, 0.0, 1.0, 1.0], "v": [0.0, 0.0, 1.0, 1.0]},
                    "vectors": [[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]]},
                "made_on": {"degree": {"u": 3, "v": 3}, "count": {"u": 4, "v": 4}, "same_sense": true}, "freeform": true, "keeps_directions": true,
                "driven": [{"by": ["eface.x", "eface.y", "eface.z"], "points": [{"at": [0, 1]}, {"at": [1, 1], "weight": 0.5}]}]}),
        ),
        (
            "surface_morph",
            json!({"type": "surface_morph", "body": "B", "faces": [o], "base": "B", "base_face": o,
                "control": "B", "control_face": o, "projection": {"kind": "direction", "dir": [1.0, 0.0, 0.0]},
                "scale": "smorph.scale", "tolerance": "smorph.tolerance"}),
        ),
        ("unstitch", json!({"type": "unstitch", "body": "B"})),
        ("reverse_normal", json!({"type": "reverse_normal", "body": "B"})),
        ("surface_untrim", json!({"type": "surface_untrim", "face": {"body": "B", "point": o}, "holes": [o], "outer": true})),
        ("surface_extend", json!({"type": "surface_extend", "body": "B", "edges": [o], "distance": "extend.distance"})),
        (
            "surface_extend_to_plane",
            json!({"type": "surface_extend", "body": "B", "edges": [o], "distance": "extend.distance", "mode": "curvature", "up_to": {"plane": plane("extend")}}),
        ),
        (
            "surface_extend_to_face",
            json!({"type": "surface_extend", "body": "B", "edges": [o], "distance": "extend.distance", "up_to": {"face": {"body": "B", "point": o}}, "neighbours": false}),
        ),
        (
            "surface_extend_law",
            json!({"type": "surface_extend", "body": "B", "edges": [o], "distance": "extend.distance", "mode": "law", "angle": "extend.law_angle",
                "face": [1, 0, 0]}),
        ),
        (
            "surface_ruled",
            json!({"type": "surface_ruled", "body": "B", "edges": [o], "distance": "ruled.distance", "mode": "angle", "angle": "ruled.angle",
                "direction": [0, 0, 1], "face": [1, 0, 0]}),
        ),
        ("surface_trim", json!({"type": "surface_trim", "body": "B", "plane": plane("trim"), "keep": o})),
        (
            "surface_trim_curves",
            json!({"type": "surface_trim", "body": "B", "plane": plane("trim"), "keep": o, "keep_more": [o],
                "curves": {"sketch": 1, "curves": ["l1"], "direction": [0, 0, 1]}}),
        ),
        (
            "surface_trim_mutual",
            json!({"type": "surface_trim", "body": "B", "plane": plane("trim"), "keep": o, "with": "B", "keep_with": [o, o], "stitch": true, "extend": true}),
        ),
        ("surface_inset", json!({"type": "surface_inset", "body": "B", "distance": "inset.distance", "keep": [o]})),
        ("move", json!({"type": "move", "bodies": ["B"], "translate": ["move.x", "move.y", "move.z"], "angle": "move.angle"})),
        (
            "capture_position",
            json!({
                "type": "capture_position",
                "moves": [{
                    "occurrence": 1,
                    "space": "local",
                    "translate": ["capture.x", "capture.y", "capture.z"],
                    "origin": ["capture.ox", "capture.oy", "capture.oz"],
                    "rotate_axis": [0.0, 1.0, 0.0],
                    "angle": "capture.angle"
                }],
                "joints": [{"joint": 2, "values": [0.5]}]
            }),
        ),
        ("import", json!({"type": "import", "file": "a.step", "step": ""})),
        ("mesh_convert", json!({"type": "mesh_convert", "body": "B", "tolerance": "mesh_convert.tolerance"})),
        ("mesh_reduce", json!({"type": "mesh_reduce", "body": "B", "triangle_count": 10})),
        ("mesh_import", json!({"type": "mesh_import", "file": "a.stl", "meshes": []})),
        ("repair", json!({"type": "repair", "body": "B", "gap": "repair.gap", "patch_holes": true})),
    ]
}

/// The reference fields a fixture leaves out (they don't change its expressions), set here so
/// every sketch, feature and body reference is exercised: sketches 1–8, feature `F`,
/// construction plane feature 8, body `B`.
pub(super) fn with_refs(name: &str, mut v: Value) -> Value {
    let o = [0, 0, 0];
    let tool = json!({"body": "B", "point": o});
    let extra = match name {
        "extrude"
        | "extrude_thin"
        | "revolve"
        | "sweep"
        | "sweep_options"
        | "sweep_square_to_faces"
        | "pipe"
        | "coil"
        | "cell_grid"
        | "solid_sweep" => {
            json!({"targets": ["B"], "target_features": [7]})
        }
        "thicken" => json!({"body_features": [7], "targets": ["B"], "target_features": [8]}),
        "living_hinge" => json!({"targets": ["B"], "target_features": [7]}),
        "fillet_constant" | "fillet_chord" | "fillet_curvature" | "fillet_variable" | "fillet_spline" | "chamfer" | "vertex_chamfer" | "shell"
        | "dome" | "draft" | "offset_face" | "delete_face" | "replace_face" | "sheet_flange" | "sheet_hem" | "sheet_perforate" | "sheet_path"
        | "sheet_tab" | "sheet_unfold" | "boss" | "lip" | "snap_fit" | "rest" | "surface_offset" | "surface_midsurface" => {
            json!({"body": "B"})
        }
        "sheet_bead" => json!({"body": "B"}),
        "tab_slot" => {
            json!({"tab_plates": [{"key": 1, "body": "B", "near": o}], "slot_plates": [{"key": 2, "body": "B"}], "sheet_picks": [{"kind": "joint", "key": 3, "name": "J"}]})
        }
        "combine" => json!({"target": "B", "tools": ["B"], "tool_features": [7]}),
        "boundary_fill" => json!({"tool_features": [7]}),
        "scale" | "bounding_solid" | "align" | "remove" | "stitch" | "move" => json!({"body_features": [7]}),
        "pattern_rectangular" | "pattern_circular" | "pattern_path" | "mirror" => json!({"bodies": ["B"]}),
        "hole_simple" | "hole_drilled" | "hole_counterbore" | "hole_countersink" => json!({"points": {"sketch": 3, "ids": ["p"]}}),
        "loft" => {
            json!({"sections": [{"sketch": 4, "profiles": {"type": "all"}}, {"sketch": 5, "profiles": {"type": "all"}}], "targets": ["B"], "target_features": [7],
            "rails": [{"sketch": 6, "curves": ["l1"]}], "centerline": {"sketch": 7, "curves": ["l2"]}})
        }
        "split" => json!({"tool": tool, "tool_body_features": [7]}),
        "surface_trim" => json!({"tool": tool}),
        "split_line" => json!({"sketch": 6, "line": "l1"}),
        "surface_loft" => json!({"sections": [{"sketch": 4}, {"sketch": 5}], "rails": [{"sketch": 6, "curves": ["l1"]}]}),
        "split_face" => json!({"body": "B", "tool": tool, "sketch": 6}),
        "emboss" => json!({"face": {"body": "B", "at": o}, "targets": ["B"], "target_features": [7]}),
        "sheet_fold" | "sheet_jog" => json!({"sketch": 7, "body": "B"}),
        "patch" => json!({"sketch": 8, "body": "B"}),
        "dogbone" => json!({"body": "B"}),
        _ => json!({}),
    };
    if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    // A flange's profile sketch (#3516), so the walks see that reference as well.
    if name == "sheet_flange"
        && let Some(o) = v.as_object_mut()
    {
        o.insert("profile".into(), json!(2));
    }
    v
}

/// The positions and directions a fixture leaves out (they don't change its expressions or
/// references), set here so every point, direction and axis the geometry walks read is present:
/// `to` / `from` picks, line axes, normals and origins. `hole_simple` places its hole at
/// `position` (no sketch points), the other holes at sketch points.
pub(super) fn with_points(name: &str, mut v: Value) -> Value {
    let p = |i: f64| json!([i, i + 0.5, i + 0.25]);
    let line = json!({"type": "line", "origin": p(9.0), "dir": [0.0, 0.6, 0.8]});
    let extra = match name {
        "extrude" | "surface_extrude" => {
            if let Some(e) = v.get_mut("extent").and_then(Value::as_object_mut) {
                e.insert("to".into(), p(1.0));
                e.insert("from".into(), p(2.0));
            }
            json!({})
        }
        "revolve" => json!({"to": p(3.0), "axis": line}),
        "surface_revolve" => json!({"axis": line}),
        "hole_simple" => json!({"points": null, "to": p(4.0)}),
        "hole_drilled" | "hole_counterbore" | "hole_countersink" => json!({"to": p(4.0)}),
        "cylinder_references" => {
            json!({"references": [{"edge": p(11.0), "distance": "cyl.reference1"}, {"edge": p(12.0), "distance": "cyl.reference2"}]})
        }
        "cone_references" => {
            json!({"references": [{"edge": p(11.0), "distance": "cone.reference1"}, {"edge": p(12.0), "distance": "cone.reference2"}]})
        }
        "hole_references" => {
            json!({"references": [{"edge": p(11.0), "distance": "hole.reference1"}, {"edge": p(12.0), "distance": "hole.reference2"}]})
        }
        "emboss" => json!({"face": {"body": "B", "at": p(5.0)}}),
        "sheet_convert" | "sheet_surface_convert" | "sheet_recognize" => json!({"bends": [p(6.0)]}),
        "sheet_fold" | "sheet_jog" => json!({"fixed": p(7.0)}),
        "rest" => json!({"along": [0.6, 0.8, 0.0]}),
        "align" => json!({"from_normal": [0.0, 0.0, 1.0], "to_normal": [1.0, 0.0, 0.0]}),
        "scale" => json!({"origin": p(8.0)}),
        "transform_face" => json!({"origin": p(8.0)}),
        "move" => json!({"rotate_axis": [0.0, 1.0, 0.0]}),
        "split_face" => json!({"wires": ["w1"], "direction": [0.0, 0.6, 0.8]}),
        "unstitch" => json!({"faces": [p(10.0)], "edges": [p(11.0)]}),
        "reverse_normal" => json!({"faces": [p(10.0)]}),
        _ => json!({}),
    };
    if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    v
}

/// The paths of the leaves that differ between two JSON values.
pub(super) fn changed(a: &Value, b: &Value, path: &str, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, v) in x {
                changed(v, y.get(k).unwrap_or(&Value::Null), &format!("{path}.{k}"), out);
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            for (i, v) in x.iter().enumerate() {
                changed(v, y.get(i).unwrap_or(&Value::Null), &format!("{path}[{i}]"), out);
            }
        }
        _ if a != b => out.push(path.trim_start_matches('.').to_string()),
        _ => {}
    }
}
