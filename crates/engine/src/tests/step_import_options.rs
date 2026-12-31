//! STEP files written by other CAD systems: Y up (`up`) and the names of the bodies (`names`)
//! on `file.insert_step` and `doc.open`.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, step_export_bodies, step_export_products};

use super::run;
use crate::schema::output_schema_for;
use crate::*;

/// A frame as a Y-up file has it, in a STEP file in a fresh temp directory: a plate 40 wide,
/// 4 high (Y) and 20 deep, with two posts 4 wide and 30 high standing on it. The solids are
/// named after the last feature that made them (`Cut-Extrude3`), and the posts are two
/// occurrences of one part. As written the frame spans x 0..40, y 0..34, z 0..20.
fn frame_file(tag: &str) -> String {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-options-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 4.0, 20.0)).unwrap();
    let post = box_solid(Vec3::ZERO, Vec3::new(4.0, 30.0, 4.0)).unwrap();
    let at = |x: f64, y: f64, z: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, z, 1.0]];
    let part = |name: &str, label: &str, body| ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: name.into(),
        bodies: vec![ExportBody { name: label.into(), body, color: None }],
        children: Vec::new(),
    };
    let products = vec![
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Frame".into(),
            bodies: Vec::new(),
            children: vec![
                (1, at(0.0, 0.0, 0.0), "Plate-1".into()),
                (2, at(10.0, 4.0, 8.0), "Post-1".into()),
                (2, at(26.0, 4.0, 8.0), "Post-2".into()),
            ],
        },
        part("Plate", "Cut-Extrude3", &plate),
        part("Post", "Boss-Extrude1", &post),
    ];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let path = dir.join("frame.step");
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().to_string()
}

/// The lowest and highest corner of everything the design shows.
fn extent(s: &Session) -> ([f64; 3], [f64; 3]) {
    let b = crate::view::bounds(s).unwrap();
    ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z])
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6)
}

fn body_names(s: &Session) -> Vec<String> {
    s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
}

fn kinds(s: &Session) -> Vec<&'static str> {
    s.doc.features.iter().map(|f| f.kind.type_name()).collect()
}

fn total_volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

/// A body the STEP file marks invisible starts hidden, and Show brings it back: the import
/// keeps the body, as the file does, rather than dropping it.
#[test]
fn a_step_body_the_file_marks_invisible_comes_in_hidden() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-hidden-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let body = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let products = vec![ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: "Part".into(),
        bodies: vec![ExportBody { name: "Hidden".into(), body: &body, color: Some([0.9, 0.3, 0.3]) }],
        children: Vec::new(),
    }];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let styled = text
        .lines()
        .find(|line| line.contains("=STYLED_ITEM("))
        .and_then(|line| line.split('=').next())
        .expect("the exported body has a styled item");
    let text = text.replace("ENDSEC;", &format!("#9999=INVISIBILITY(({styled}));\nENDSEC;"));
    let path = dir.join("hidden.step");
    std::fs::write(&path, text).unwrap();

    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    assert_eq!(r["created_bodies"], json!(["Hidden"]), "{r}");
    assert!(!s.body_visible("Hidden"), "the file's invisible body starts hidden");
    assert!(s.model.state().bodies.iter().any(|b| b.name == "Hidden"), "the body stays in the model");
    // Hiding is saved with the design, so reopening keeps it hidden.
    let design = dir.join("hidden.solidcraft");
    run(&mut s, "file.save_as", json!({"path": design.to_string_lossy()}));
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": design.to_string_lossy()}));
    assert!(!again.body_visible("Hidden"), "still hidden after reopening");
    run(&mut s, "browser.visibility", json!({"items": ["Hidden"], "visible": true}));
    assert!(s.body_visible("Hidden"), "Show brings it back");
}

/// #40822: a STEP export writes a hidden body as hidden and says how many, and the file read back
/// has one body shown and one hidden, of the same volumes. The flat file, a product for each body
/// and a choice of bodies do so alike; `visible_only` still leaves the body out. With nothing
/// hidden the reply has no count, and the file is the one from before the body was hidden.
#[test]
fn a_hidden_body_is_exported_hidden_and_comes_back_hidden() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-export-hidden-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("two.step").to_string_lossy().to_string();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Shown"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 10, "corner": [30, 0, 0], "operation": "new", "body_name": "Hidden"}));
    let export = |s: &mut Session, command: &str, more: Value| {
        let mut params = more;
        params["path"] = json!(path);
        let reply = run(s, command, params);
        (reply, std::fs::read_to_string(&path).unwrap())
    };
    let (reply, before) = export(&mut s, "file.export_step", json!({}));
    assert!(reply.get("hidden_in_file").is_none() && !before.contains("INVISIBILITY"), "{reply}");

    run(&mut s, "browser.visibility", json!({"items": ["Hidden"], "visible": false}));
    let ways = [
        ("file.export", json!({})),
        ("file.export_step", json!({})),
        ("file.export_step", json!({"structure": "products"})),
        ("file.export_step", json!({"persistent_face_names": true})),
        ("file.export_step", json!({"bodies": ["Shown", "Hidden"]})),
    ];
    for (command, more) in ways {
        let (reply, _) = export(&mut s, command, more.clone());
        assert_eq!(reply["hidden_in_file"], json!(1), "{command} {more}: {reply}");
        let mut read = Session::default();
        run(&mut read, "file.insert_step", json!({"path": path}));
        assert_eq!(read.model.state().bodies.len(), 2, "{command} {more}");
        assert!(read.body_visible("Shown") && !read.body_visible("Hidden"), "{command} {more}");
        let volume = total_volume(&mut read);
        assert!((volume - 3000.0).abs() < 1e-6, "{command} {more}: {volume}");
    }
    for more in [json!({"visible_only": true}), json!({"bodies": ["Shown"]})] {
        let (reply, text) = export(&mut s, "file.export_step", more.clone());
        assert!(reply.get("hidden_in_file").is_none() && !text.contains("INVISIBILITY"), "{more}: {reply}");
        assert_eq!(text.matches("MANIFOLD_SOLID_BREP(").count(), 1, "{more}");
    }

    run(&mut s, "browser.visibility", json!({"items": ["Hidden"], "visible": true}));
    let (reply, after) = export(&mut s, "file.export_step", json!({}));
    assert!(reply.get("hidden_in_file").is_none(), "{reply}");
    assert_eq!(after, before, "shown again: the same file, byte for byte");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #40822: a STEP assembly has a component's body once for all the component's placements. Hidden
/// in both placements, it goes out hidden and counts once; hidden in one, it goes out shown with a
/// warning that says so.
#[test]
fn a_component_body_is_exported_hidden_when_every_placement_hides_it() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-export-hidden-asm-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("pins.step").to_string_lossy().to_string();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5, "body_name": "Plate"}));
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 10, "corner": [5, 5, 5], "body_name": "Pin body", "operation": "new"}));
    run(&mut s, "occurrence.copy", json!({"component": "Pin", "translate": [20, 0, 0]}));
    let pin = s.doc.components.iter().find(|c| c.name == "Pin").map(|c| c.id).unwrap();
    let places: Vec<Vec<u64>> = s.doc.placements().into_iter().filter(|(component, ..)| *component == pin).map(|(_, path, _)| path).collect();
    let [first, second] = places.as_slice() else { panic!("{places:?}") };
    // How many bodies the reply says are hidden, its warnings on placements, and each body read
    // back with whether it is hidden.
    let export = |s: &mut Session| {
        let reply = run(s, "file.export_step", json!({"path": path}));
        let read = solidcraft_kernel::step_import(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let listed = reply["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let warnings: Vec<String> = listed.filter(|w| w.contains("placements of its component")).map(str::to_string).collect();
        let hidden: Vec<bool> = read.bodies.iter().map(|b| b.hidden).collect();
        (reply.get("hidden_in_file").cloned(), warnings, hidden)
    };
    assert_eq!(export(&mut s), (None, vec![], vec![false; 3]));

    run(&mut s, "browser.visibility", json!({"paths": [first], "visible": false}));
    let (count, warnings, hidden) = export(&mut s);
    assert_eq!((count, hidden), (None, vec![false; 3]), "hidden in one placement: shown in the file");
    assert!(matches!(warnings.as_slice(), [w] if w.contains("hidden in 1 of the 2 placements")), "{warnings:?}");

    run(&mut s, "browser.visibility", json!({"paths": [second], "visible": false}));
    let (count, warnings, mut hidden) = export(&mut s);
    hidden.sort_unstable();
    assert_eq!((count, hidden), (Some(json!(1)), vec![false, true, true]));
    assert!(warnings.is_empty(), "{warnings:?}");
    // Read into a design, the pin is hidden at both places, so that design exports the same again.
    for command in ["file.insert_step", "doc.open"] {
        let mut read = Session::default();
        run(&mut read, command, json!({"path": path}));
        let world = read.world_state().unwrap();
        let shown: Vec<&str> = world.bodies.iter().map(|b| b.name.as_str()).filter(|name| read.body_visible(name)).collect();
        assert_eq!((world.bodies.len(), shown), (3, vec!["Plate"]), "{command}");
        let again = run(&mut read, "file.export_step", json!({"path": dir.join("again.step").to_string_lossy()}));
        assert_eq!(again["hidden_in_file"], json!(1), "{command}: {again}");
    }

    // A body outside the components is hidden in the file by its own eye.
    run(&mut s, "browser.visibility", json!({"items": ["Plate"], "visible": false}));
    let (count, _, hidden) = export(&mut s);
    assert_eq!((count, hidden), (Some(json!(2)), vec![true; 3]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// #40822 review: a hidden body goes out hidden also where its component shows it mirrored, which
/// moves the body at once instead of when it is read: the file has it hidden, as the reply counts it.
#[test]
fn a_hidden_body_its_component_shows_mirrored_is_exported_hidden() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-export-hidden-offset-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("mirrored.step").to_string_lossy().to_string();
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Bracket"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Left"}));
    let mut mirror = solidcraft_doc::IDENTITY;
    mirror[0][0] = -1.0;
    s.doc_mut().body_offsets.insert("Left".into(), mirror);
    s.model.evaluate(&s.doc);
    for visible in [true, false] {
        run(&mut s, "browser.visibility", json!({"items": ["Left"], "visible": visible}));
        let reply = run(&mut s, "file.export_step", json!({"path": path}));
        let read = solidcraft_kernel::step_import(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let hidden: Vec<bool> = read.bodies.iter().map(|b| b.hidden).collect();
        assert_eq!((reply.get("hidden_in_file"), hidden), ((!visible).then_some(&json!(1)), vec![!visible]), "{reply}");
        let bounds = read.bodies[0].body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.1)).unwrap().bounds();
        assert!((bounds.min.x + 10.0).abs() < 1e-9 && bounds.max.x.abs() < 1e-9, "mirrored: {bounds:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #40822 review: two parts of one name share a body without a colour of its own, the first part red
/// and the second blue. Each is a component of its own, in its colour, not two places of the first.
#[test]
fn parts_of_one_name_that_share_a_body_keep_their_own_colours() {
    let body = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
    let text = solidcraft_kernel::step_export(&[&body], "Part").unwrap();
    let id = |record: &str| text.lines().find_map(|l| l.split_once(record).map(|(id, _)| id.to_string())).unwrap();
    let (first, solid) = (id("=SHAPE_REPRESENTATION("), id("=ADVANCED_BREP_SHAPE_REPRESENTATION("));
    let shape = text.lines().find(|l| l.starts_with(&format!("{first}="))).unwrap();
    let product = text.lines().find_map(|l| l.split_once("=PRODUCT(")).map(|(_, name)| name).unwrap();
    let context = id("=PRODUCT_DEFINITION_CONTEXT(");
    let style = |id: u64, item: &str, rgb: &str| {
        let [a, b, c, d, e, f, g] = [1, 2, 3, 4, 5, 6, 7].map(|i| id + i);
        format!(
            "#{id}=STYLED_ITEM('',(#{a}),{item});\n#{a}=PRESENTATION_STYLE_ASSIGNMENT((#{b}));\n#{b}=SURFACE_STYLE_USAGE(.BOTH.,#{c});\n\
             #{c}=SURFACE_SIDE_STYLE('',(#{d}));\n#{d}=SURFACE_STYLE_FILL_AREA(#{e});\n#{e}=FILL_AREA_STYLE('',(#{f}));\n\
             #{f}=FILL_AREA_STYLE_COLOUR('',#{g});\n#{g}=COLOUR_RGB('',{rgb});\n"
        )
    };
    let second = format!(
        "#9000=PRODUCT({product}\n#9001=PRODUCT_DEFINITION_FORMATION('','',#9000);\n#9002=PRODUCT_DEFINITION('design','',#9001,{context});\n\
         #9003=PRODUCT_DEFINITION_SHAPE('','',#9002);\n{}\n#9005=SHAPE_DEFINITION_REPRESENTATION(#9003,#9004);\n\
         #9006=SHAPE_REPRESENTATION_RELATIONSHIP('','',#9004,{solid});\n",
        shape.replacen(&first, "#9004", 1)
    );
    let end = text.rfind("ENDSEC;").unwrap();
    let file = format!("{}{second}{}{}{}", &text[..end], style(9100, &first, "1.,0.,0."), style(9200, "#9004", "0.,0.,1."), &text[end..]);
    let path = std::env::temp_dir().join(format!("solidcraft-step-shared-body-{}.step", std::process::id()));
    std::fs::write(&path, file).unwrap();
    for command in ["file.insert_step", "doc.open"] {
        let mut s = Session::default();
        run(&mut s, command, json!({"path": path.to_string_lossy()}));
        let world = s.world_state().unwrap();
        let colours: Vec<_> = world.bodies.iter().map(|b| b.body.color()).collect();
        assert_eq!(colours, [Some([1.0, 0.0, 0.0]), Some([0.0, 0.0, 1.0])], "{command}");
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn imported_rigid_groups_do_not_reuse_released_ids() {
    let path = frame_file("joint-ids");
    let mut s = Session::default();
    let first = run(&mut s, "file.insert_step", json!({"path": path}))["component"].clone();
    let first_group = s.doc.assembly.rigid_groups.first().map(|g| g.id).expect("a rigid group");
    run(&mut s, "component.unlock", json!({"component": first}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "file.insert_step", json!({"path": path}));
    let [group] = s.doc.assembly.rigid_groups.as_slice() else { panic!("{:?}", s.doc.assembly.rigid_groups) };
    assert_ne!(group.id, first_group, "import reused the released group's id");
    assert!(group.id < s.doc.next_id, "import did not reserve its group's id");
}

/// `doc.open {unlocked: true}` leaves an assembly's parts free: a post is dragged at once, and one
/// undo puts it back. Without it they are held as before, also when the import is taken from the
/// cache the unlocked open wrote (#25335).
#[test]
fn an_assembly_opened_unlocked_has_its_parts_free() {
    let path = frame_file("open-unlocked");
    let mut s = Session::default();
    let drag = json!({"occurrence": "Post-2", "at": [28, 20, 10], "point": [48, 20, 10]});
    for (unlocked, held) in [(Some(true), false), (None, true), (Some(false), true), (Some(true), false)] {
        let opened = run(&mut s, "doc.open", json!({"path": path, "unlocked": unlocked}));
        assert_eq!(opened["rigid_members"], if held { json!(3) } else { json!(null) }, "{opened}");
        assert_eq!(s.doc.assembly.rigid_groups.len(), usize::from(held));
        assert_eq!(json!(s.active_component), opened["component"], "the assembly is the active component");
        let moved = s.execute("occurrence.drag", &drag);
        assert_eq!(moved.is_err(), held, "{moved:?}");
        if !held {
            assert!(near(extent(&s).1, [50.0, 34.0, 20.0]), "the post went 20 mm along X: {:?}", extent(&s));
            run(&mut s, "edit.undo", json!({}));
            assert!(near(extent(&s).1, [40.0, 34.0, 20.0]), "and back: {:?}", extent(&s));
        }
    }
    let refused = s.execute("doc.open", &json!({"path": path, "unlocked": "yes"}));
    assert!(refused.is_err_and(|e| e.to_string().contains("unlocked")));
}

/// `up: "y"` turns the file's bodies a quarter turn about X, Y becoming Z: the frame's height
/// lies along Z, and what was its depth now runs towards -Y.
#[test]
fn a_y_up_step_file_comes_in_standing_up() {
    let path = frame_file("up");
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let (lo, hi) = extent(&s);
    assert!(near(lo, [0.0, 0.0, 0.0]) && near(hi, [40.0, 34.0, 20.0]), "as written: {lo:?} {hi:?}");
    assert_eq!(kinds(&s), ["BaseFeature"]);

    // An explicit z keeps the file's axes, in any case.
    for up in ["z", "Z"] {
        let mut d = Session::default();
        let r = run(&mut d, "file.insert_step", json!({"path": path, "up": up}));
        assert_eq!(kinds(&d), ["BaseFeature"], "{r}");
        assert!(r.get("stand_up").is_none(), "{r}");
        assert!(near(extent(&d).1, [40.0, 34.0, 20.0]));
    }

    // y: (x, y, z) goes to (x, -z, y), so the frame, 34 high in Y, stands 34 high in Z.
    let mut d = Session::default();
    let undo = d.undo.len();
    let r = run(&mut d, "file.insert_step", json!({"path": path, "up": "y"}));
    let (lo, hi) = extent(&d);
    assert!(near(lo, [0.0, -20.0, 0.0]) && near(hi, [40.0, 0.0, 34.0]), "stood up: {lo:?} {hi:?}");
    // The import's component is turned (#1386), so an assembly's instances turn with it.
    assert_eq!(kinds(&d), ["BaseFeature"]);
    assert_eq!(r["stand_up"], r["occurrence"], "{r}");
    assert_eq!(r["created_bodies"].as_array().unwrap().len(), 2, "the plate, and the post placed twice: {r}");
    assert!((total_volume(&mut d) - (40.0 * 4.0 * 20.0 + 2.0 * 4.0 * 30.0 * 4.0)).abs() < 1e-6);
    // The Import and the turn are one undo step.
    assert_eq!(d.undo.len(), undo + 1);
    run(&mut d, "edit.undo", json!({}));
    assert!(d.doc.features.is_empty());

    // Only the file's bodies turn, not the ones already in the design.
    let mut d = Session::default();
    run(&mut d, "solid.box", json!({"length": 5, "width": 6, "height": 7, "corner": [100, 100, 100]}));
    run(&mut d, "file.insert_step", json!({"path": path, "up": "Y"}));
    let (lo, hi) = extent(&d);
    assert!(near(lo, [0.0, -20.0, 0.0]) && near(hi, [105.0, 106.0, 107.0]), "{lo:?} {hi:?}");

    // The turn is the component's placement: the saved design has it.
    let design = std::path::Path::new(&path).with_file_name("frame.solidcraft");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "file.insert_step", json!({"path": path, "up": "y"}));
    run(&mut s, "file.save_as", json!({"path": design.to_string_lossy()}));
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": design.to_string_lossy()}));
    assert!(near(extent(&again).1, [40.0, 0.0, 34.0]));
}

/// `doc.open` takes the same options and starts a new design that has the turn in it.
#[test]
fn opening_a_y_up_step_file_can_stand_it_up() {
    let path = frame_file("open");
    let mut s = Session::default();
    let r = run(&mut s, "doc.open", json!({"path": path, "up": "y"}));
    assert_eq!(r["features"], 1, "{r}");
    assert!(near(extent(&s).1, [40.0, 0.0, 34.0]));
    assert!(s.undo.is_empty(), "a freshly opened design has no history");
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(kinds(&s), ["BaseFeature"]);

    // The options belong to STEP files: a design file does not take them.
    let design = std::path::Path::new(&path).with_file_name("kept.solidcraft");
    run(&mut s, "file.save_as", json!({"path": design.to_string_lossy()}));
    let before = s.doc.clone();
    for p in [json!({"up": "y"}), json!({"names": "product"})] {
        let mut params = p.clone();
        params["path"] = json!(design.to_string_lossy());
        assert!(s.execute("doc.open", &params).is_err(), "{params}");
    }
    assert!(std::sync::Arc::ptr_eq(&s.doc, &before));
}

/// A value that is not one of the choices is refused, and the design stays as it was.
#[test]
fn wrong_up_and_names_are_refused() {
    let path = frame_file("refused");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    let before = s.doc.clone();
    for p in [
        json!({"up": "x"}),
        json!({"up": "-y"}),
        json!({"up": 5}),
        json!({"up": ["y"]}),
        json!({"names": "label"}),
        json!({"names": 7}),
        json!({"up": "y", "names": "nope"}),
    ] {
        let mut params = p.clone();
        params["path"] = json!(path);
        for command in ["file.insert_step", "doc.open"] {
            let e = s.execute(command, &params).unwrap_err().to_string();
            assert!(e.contains("`up`") || e.contains("`names`"), "{command} {params}: {e}");
            assert!(std::sync::Arc::ptr_eq(&s.doc, &before), "{command} {params} changed the design");
        }
    }
    // Null means not given.
    run(&mut s, "file.insert_step", json!({"path": path, "up": null, "names": null}));
    assert_eq!(kinds(&s), ["BoxFeature", "BaseFeature"]);
}

/// Explicit naming choices select the solid, part or occurrence; automatic naming keeps
/// meaningful solid names.
#[test]
fn the_bodies_are_named_after_the_solid_the_product_or_the_instance() {
    let path = frame_file("names");
    let named = |params: Value| {
        let mut s = Session::default();
        let r = run(&mut s, "file.insert_step", params);
        assert_eq!(r["bodies"], json!(body_names(&s)), "{r}");
        assert_eq!(r["name"], "Frame", "the timeline entry is the root product's");
        body_names(&s)
    };
    // The post is placed twice: one component, two occurrences, its body built once (#1386).
    let solids = ["Cut-Extrude3", "Boss-Extrude1"];
    assert_eq!(named(json!({"path": path})), solids);
    assert_eq!(named(json!({"path": path, "names": "auto"})), solids);
    assert_eq!(named(json!({"path": path, "names": "solid"})), solids);
    assert_eq!(named(json!({"path": path, "names": "product"})), ["Plate", "Post"]);
    assert_eq!(named(json!({"path": path, "names": "Instance"})), ["Plate-1", "Post-1"]);

    // The names are stored with the import: a saved design keeps them, and `up` does not change them.
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path, "names": "instance", "up": "y"}));
    assert_eq!(body_names(&s), ["Plate-1", "Post-1"]);
    let design = std::path::Path::new(&path).with_file_name("frame-named.solidcraft");
    run(&mut s, "file.save_as", json!({"path": design.to_string_lossy()}));
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": design.to_string_lossy()}));
    assert_eq!(body_names(&again), ["Plate-1", "Post-1"]);
    // A feature finds them by those names.
    run(&mut again, "solid.move", json!({"bodies": ["Post-1"], "translate": [0, 0, 5]}));
    assert_eq!(body_names(&again), ["Plate-1", "Post-1"]);
}

/// A synthetic surface export with two separate bodies labelled `NONE`, whose face labels
/// carry the useful name. The duplicate label exercises normal body-name disambiguation.
fn face_labelled_surface_file() -> String {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-face-labels-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bodies: Vec<_> = (0..2).map(|i| box_solid(Vec3::new(i as f64 * 4.0, 0.0, 0.0), Vec3::new(i as f64 * 4.0 + 2.0, 3.0, 4.0)).unwrap()).collect();
    let exported: Vec<_> = bodies.iter().map(|body| ExportBody { name: "NONE".into(), body, color: None }).collect();
    let text = step_export_bodies(&exported, &StepHeader::default()).unwrap();
    let mut surfaces = String::new();
    for line in text.lines() {
        if let Some((before, after)) = line.split_once("MANIFOLD_SOLID_BREP(") {
            let (name, shell) = after.strip_suffix(");").unwrap().split_once(',').unwrap();
            surfaces += &format!("{before}SHELL_BASED_SURFACE_MODEL({name},({shell}));\n");
        } else {
            surfaces += line;
            surfaces.push('\n');
        }
    }
    assert_eq!(surfaces.matches("SHELL_BASED_SURFACE_MODEL").count(), 2);
    let named = surfaces.replace("ADVANCED_FACE('',", "ADVANCED_FACE('Inspection surface',");
    assert_ne!(named, surfaces, "the fixture has face labels");
    let path = dir.join("labelled-surfaces.step");
    std::fs::write(&path, named).unwrap();
    path.to_string_lossy().to_string()
}

#[test]
fn original_step_face_labels_name_none_bodies_when_opened_and_inserted() {
    let path = face_labelled_surface_file();
    let original = std::fs::read(&path).unwrap();
    let expected = ["Inspection surface", "Inspection surface (2)"];
    for command in ["doc.open", "file.insert_step"] {
        let mut s = Session::default();
        run(&mut s, command, json!({"path": path, "up": "z"}));
        assert_eq!(body_names(&s), expected, "ordinary {command} uses automatic names");
        assert_eq!(s.model.state().bodies.len(), 2);
        assert!(near(extent(&s).0, [0.0, 0.0, 0.0]));
        assert!(near(extent(&s).1, [6.0, 3.0, 4.0]));

        let design = std::path::Path::new(&path).with_file_name(format!("{command}.solidcraft"));
        run(&mut s, "file.save_as", json!({"path": design.to_string_lossy()}));
        let mut again = Session::default();
        run(&mut again, "doc.open", json!({"path": design.to_string_lossy()}));
        assert_eq!(body_names(&again), expected, "chosen names survive reopening");
        assert_eq!(std::fs::read(&path).unwrap(), original, "the original STEP is read only");
    }

    let mut exact = Session::default();
    run(&mut exact, "doc.open", json!({"path": path, "names": "solid", "up": "z"}));
    assert_eq!(body_names(&exact), ["NONE", "NONE (2)"], "explicit source names remain available");
}

/// `matrix` places the inserted file's component, after `up`, in the same command (one undo
/// step); a matrix that is not rigid is refused before anything is added.
#[test]
fn a_step_file_can_be_inserted_at_a_matrix() {
    let path = frame_file("matrix");
    let quarter = json!([0, -1, 0, 100, 1, 0, 0, 0, 0, 0, 1, 0]);
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "matrix": quarter}));
    // (x, y, z) goes to (100 - y, x, z): the frame (0..40, 0..34, 0..20) spans x 66..100, y 0..40.
    let (lo, hi) = extent(&s);
    assert!(near(lo, [66.0, 0.0, 0.0]) && near(hi, [100.0, 40.0, 20.0]), "{lo:?} {hi:?} {r}");
    assert_eq!(r["transform"][3][0], json!(100.0), "{r}");
    assert_eq!(s.undo.len(), 1);

    // Stood up first ((0..40, -20..0, 0..34)), then turned and moved.
    let mut d = Session::default();
    run(&mut d, "file.insert_step", json!({"path": path, "up": "y", "matrix": quarter}));
    let (lo, hi) = extent(&d);
    assert!(near(lo, [100.0, 0.0, 0.0]) && near(hi, [120.0, 40.0, 34.0]), "{lo:?} {hi:?}");

    let mut d = Session::default();
    let e = d.execute("file.insert_step", &json!({"path": path, "matrix": [2, 0, 0, 0, 0, 2, 0, 0, 0, 0, 2, 0]})).unwrap_err().to_string();
    assert!(e.contains("not rigid"), "{e}");
    assert!(d.doc.features.is_empty() && d.doc.occurrences.is_empty());
}

/// `translate` moves the inserted file's component, after `up`, in the same command (one undo
/// step) and with `split_to_files`; combining it with `matrix` or passing a malformed value is
/// refused before anything is added.
#[test]
fn a_step_file_can_be_inserted_with_translate() {
    let path = frame_file("translate");
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "translate": [100.0, -25.0, 10.0]}));
    // The frame (0..40, 0..34, 0..20) shifted by [100, -25, 10].
    let (lo, hi) = extent(&s);
    assert!(near(lo, [100.0, -25.0, 10.0]) && near(hi, [140.0, 9.0, 30.0]), "{lo:?} {hi:?} {r}");
    assert_eq!(r["transform"][3], json!([100.0, -25.0, 10.0, 1.0]), "{r}");
    assert_eq!(s.undo.len(), 1);

    // Stood up first ((0..40, -20..0, 0..34)), then translated.
    let mut d = Session::default();
    let r = run(&mut d, "file.insert_step", json!({"path": path, "up": "y", "translate": [10.0, 20.0, 30.0]}));
    let (lo, hi) = extent(&d);
    assert!(near(lo, [10.0, 0.0, 30.0]) && near(hi, [50.0, 20.0, 64.0]), "{lo:?} {hi:?} {r}");
    assert_eq!(r["transform"][3], json!([10.0, 20.0, 30.0, 1.0]), "{r}");

    // Object form `{x, y, z}` works as `component.insert_design` accepts it.
    let mut obj = Session::default();
    run(&mut obj, "file.insert_step", json!({"path": path, "translate": {"x": 5, "y": -3, "z": 2}}));
    let (lo, hi) = extent(&obj);
    assert!(near(lo, [5.0, -3.0, 2.0]) && near(hi, [45.0, 31.0, 22.0]), "{lo:?} {hi:?}");

    // Explicit `null` for the other placement parameter is treated as omitted.
    let mut m_null = Session::default();
    run(&mut m_null, "file.insert_step", json!({"path": path, "matrix": null, "translate": [10.0, 0.0, 0.0]}));
    let (lo, hi) = extent(&m_null);
    assert!(near(lo, [10.0, 0.0, 0.0]) && near(hi, [50.0, 34.0, 20.0]), "{lo:?} {hi:?}");

    let mut t_null = Session::default();
    run(&mut t_null, "file.insert_step", json!({"path": path, "matrix": [1, 0, 0, 10, 0, 1, 0, 0, 0, 0, 1, 0], "translate": null}));
    let (lo, hi) = extent(&t_null);
    assert!(near(lo, [10.0, 0.0, 0.0]) && near(hi, [50.0, 34.0, 20.0]), "{lo:?} {hi:?}");

    // `split_to_files` forwards the translation placement to `component.insert_design`.
    let parts = std::path::Path::new(&path).parent().unwrap().join("parts");
    let _ = std::fs::remove_dir_all(&parts);
    std::fs::create_dir_all(&parts).unwrap();
    let mut sp = Session::default();
    run(
        &mut sp,
        "file.insert_step",
        json!({
            "path": path,
            "split_to_files": true,
            "split_folder": parts.to_string_lossy(),
            "overwrite": true,
            "translate": [10.0, 20.0, 30.0],
        }),
    );
    let (lo, hi) = extent(&sp);
    assert!(near(lo, [10.0, 20.0, 30.0]) && near(hi, [50.0, 54.0, 50.0]), "{lo:?} {hi:?}");
    let _ = std::fs::remove_dir_all(&parts);

    // Combining `translate` and `matrix` is refused before anything is added.
    let mut both = Session::default();
    let e = both
        .execute("file.insert_step", &json!({"path": path, "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0], "translate": [10, 0, 0]}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("give either matrix or translate, not both"), "{e}");
    assert!(both.doc.features.is_empty() && both.doc.occurrences.is_empty());

    // Malformed `translate` values are refused cleanly before anything is added.
    for bad in [json!([1, 2]), json!("shift"), json!([1, "a", 2]), json!([1e9, 0, 0]), json!([7e8, 7e8, 7e8])] {
        let mut s = Session::default();
        let e = s.execute("file.insert_step", &json!({"path": path, "translate": bad})).unwrap_err().to_string();
        assert!(e.contains("`translate` must be [x, y, z] in mm"), "{bad}: {e}");
        assert!(s.doc.features.is_empty() && s.doc.occurrences.is_empty(), "{bad}");
    }
}

/// Generated body labels become part names, and the saved assembly retains its components
/// and repeated placements without needing the source file.
#[test]
fn automatic_part_names_and_assembly_survive_reopening() {
    let path = frame_file("automatic");
    let text = std::fs::read_to_string(&path).unwrap().replace("'Cut-Extrude3'", "'Body1'").replace("'Boss-Extrude1'", "'Body 2 (3)'");
    std::fs::write(&path, text).unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path}));
    assert_eq!(body_names(&s), ["Plate", "Post"]);
    let top = r["component"].as_u64().unwrap();
    let parts: Vec<_> = s.doc.components.iter().filter(|c| c.parent == top).collect();
    assert_eq!(parts.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Plate", "Post"]);
    assert_eq!(s.doc.occurrences.iter().filter(|o| o.component == parts[1].id && o.parent == top).count(), 2);
    let design = std::path::Path::new(&path).with_file_name("automatic.solidcraft");
    run(&mut s, "file.save_as", json!({"path": design.to_string_lossy()}));
    std::fs::remove_file(&path).unwrap();
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": design.to_string_lossy()}));
    assert_eq!(body_names(&again), ["Plate", "Post"]);
    assert_eq!(again.doc.components, s.doc.components);
    assert_eq!(again.doc.occurrences, s.doc.occurrences);
    assert!(near(extent(&again).0, [0.0, 0.0, 0.0]) && near(extent(&again).1, [40.0, 34.0, 20.0]));
    assert!((total_volume(&mut again) - (40.0 * 4.0 * 20.0 + 2.0 * 4.0 * 30.0 * 4.0)).abs() < 1e-6);
}

#[test]
fn step_replies_include_originating_system() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-system-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("box.step");
    let mut source = Session::default();
    source.execute("solid.box", &json!({"length": 10, "width": 40, "height": 5}))?;
    source.execute("file.export", &json!({"path": path.to_string_lossy()}))?;
    let text = std::fs::read_to_string(&path)?;
    assert!(text.contains("'SolidCraft','SolidCraft'"));
    for system in ["SolidCraft", "Example CAD"] {
        std::fs::write(&path, text.replace("'SolidCraft','SolidCraft'", &format!("'SolidCraft','{system}'")))?;
        for command in ["file.insert_step", "doc.open"] {
            let reply = Session::default().execute(command, &json!({"path": path.to_string_lossy()}))?;
            assert_eq!(reply.get("system").and_then(Value::as_str), Some(system), "{command}: {reply}");
        }
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// A header naming SolidWorks says the file has Y up; SolidCraft's own says Z; anything else
/// says nothing (synthetic headers only).
#[test]
fn step_replies_name_a_y_up_exporter() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-exporter-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("box.step");
    let mut source = Session::default();
    source.execute("solid.box", &json!({"length": 10, "width": 40, "height": 5}))?;
    source.execute("file.export", &json!({"path": path.to_string_lossy()}))?;
    let text = std::fs::read_to_string(&path)?;
    let header = "'SolidCraft','SolidCraft'";
    assert!(text.contains(header));
    for (preprocessor, system, want) in [
        ("SolidCraft", "SolidCraft", Some(("z", "SolidCraft"))),
        ("SolidWorks 2021", "SolidWorks 2021", Some(("y", "SolidWorks"))),
        ("Example CAD", "SOLIDWORKS 2019", Some(("y", "SolidWorks"))),
        ("Example CAD", "Example CAD", None),
    ] {
        std::fs::write(&path, text.replace(header, &format!("'{preprocessor}','{system}'")))?;
        for command in ["file.insert_step", "doc.open"] {
            let reply = Session::default().execute(command, &json!({"path": path.to_string_lossy()}))?;
            let got = reply.get("exporter_up").and_then(Value::as_str).zip(reply.get("exporter").and_then(Value::as_str));
            assert_eq!(got, want, "{command} {system}: {reply}");
        }
    }
    // The program may be named only in FILE_DESCRIPTION.
    std::fs::write(
        &path,
        text.replace("FILE_DESCRIPTION((", "FILE_DESCRIPTION(('SolidWorks export',").replace(header, "'Example CAD','Example CAD'"),
    )?;
    let reply = Session::default().execute("file.insert_step", &json!({"path": path.to_string_lossy()}))?;
    assert_eq!(reply.get("exporter_up").and_then(Value::as_str), Some("y"), "{reply}");
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// The index counts placed bodies, including the two occurrences of the same post.
fn check_step_body_index(command: &str, tag: &str) {
    let path = frame_file(tag);
    let mut full = Session::default();
    run(&mut full, command, json!({"path": path}));
    assert_eq!(body_names(&full), ["Cut-Extrude3", "Boss-Extrude1"]);
    assert!((total_volume(&mut full) - 4160.0).abs() < 1e-6);

    for (index, name, min, max, volume) in [
        (0, "Cut-Extrude3", [0.0, 0.0, 0.0], [40.0, 4.0, 20.0], 3200.0),
        (1, "Boss-Extrude1", [10.0, 4.0, 8.0], [14.0, 34.0, 12.0], 480.0),
        (2, "Boss-Extrude1", [26.0, 4.0, 8.0], [30.0, 34.0, 12.0], 480.0),
    ] {
        let mut s = Session::default();
        let reply = run(&mut s, command, json!({"path": path, "body_index": index}));
        assert_eq!(body_names(&s), [name], "{command}, body_index {index}: {reply}");
        let (lo, hi) = extent(&s);
        assert!(near(lo, min) && near(hi, max), "{command}, body_index {index}: {lo:?} {hi:?}");
        assert!((total_volume(&mut s) - volume).abs() < 1e-6, "{command}, body_index {index}");

        let point = [(min[0] + max[0]) / 2.0, max[1], (min[2] + max[2]) / 2.0];
        let selected = run(&mut s, "select.set", json!({"items": [{"type": "face", "body": name, "point": point}]}));
        assert_eq!(selected["selected"], 1, "{selected}");
        let selection = run(&mut s, "selection.get", json!({}));
        let face = &selection["items"][0];
        assert_eq!(face["surface"]["type"], "plane", "{selection}");
        let area = (max[0] - min[0]) * (max[2] - min[2]);
        assert!((face["area_mm2"].as_f64().unwrap() - area).abs() < 1e-6, "{selection}");
    }
}

#[test]
fn inserting_a_step_body_by_index_keeps_its_placement_and_faces() {
    check_step_body_index("file.insert_step", "body-index-insert");
}

#[test]
fn opening_a_step_body_by_index_keeps_its_placement_and_faces() {
    check_step_body_index("doc.open", "body-index-open");
}

#[test]
fn invalid_step_body_indices_leave_the_design_untouched() {
    let path = frame_file("body-index-refused");
    for command in ["file.insert_step", "doc.open"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
        let before = s.doc.clone();
        let undo = s.undo.len();
        for index in [json!(-1), json!(1.5), json!("1"), json!(true), json!(3)] {
            let result = s.execute(command, &json!({"path": path, "body_index": index}));
            let error = result.expect_err(&format!("{command} should refuse body_index {index}")).to_string();
            assert!(error.contains("body_index"), "{command}, body_index {index}: {error}");
            assert!(std::sync::Arc::ptr_eq(&s.doc, &before), "{command}, body_index {index} changed the design");
            assert_eq!(s.undo.len(), undo, "{command}, body_index {index} changed the undo history");
        }
    }
}

#[test]
fn the_indexed_step_body_rebuilds_without_the_source_file() {
    let path = frame_file("body-index-save");
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path, "body_index": 2}));
    let design = std::path::Path::new(&path).with_file_name("indexed.sc");
    run(&mut s, "file.save_as", json!({"path": design.to_string_lossy(), "cache": false}));
    std::fs::remove_file(&path).unwrap();

    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": design.to_string_lossy()}));
    assert_eq!(body_names(&reopened), ["Boss-Extrude1"]);
    let (lo, hi) = extent(&reopened);
    assert!(near(lo, [26.0, 4.0, 8.0]) && near(hi, [30.0, 34.0, 12.0]), "{lo:?} {hi:?}");
    assert!((total_volume(&mut reopened) - 480.0).abs() < 1e-6);
}

#[test]
fn a_timeline_edit_cannot_change_the_imported_step_body_index() {
    let path = frame_file("body-index-edit");
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path, "body_index": 2}));
    assert_eq!(body_names(&s), ["Boss-Extrude1"]);
    let (lo, hi) = extent(&s);
    assert!(near(lo, [26.0, 4.0, 8.0]) && near(hi, [30.0, 34.0, 12.0]), "{lo:?} {hi:?}");

    let before = s.doc.clone();
    let feature = s.doc.features[0].id;
    let result = s.execute("timeline.edit", &json!({"feature": feature, "set": {"body_index": 0}}));
    assert!(result.is_err(), "timeline.edit accepted a different STEP body index: {result:?}");
    assert!(std::sync::Arc::ptr_eq(&s.doc, &before));
    assert_eq!(body_names(&s), ["Boss-Extrude1"]);
    let (new_lo, new_hi) = extent(&s);
    assert!(near(new_lo, lo) && near(new_hi, hi), "{new_lo:?} {new_hi:?}");
}

/// Insert a linked STEP file with `options`, change the file and Update Links: the component
/// holds what the insert gave it, also after a save without linked bodies and a reopen.
fn check_linked_step_reread(tag: &str, options: Value) {
    let path = frame_file(tag);
    let mut s = Session::default();
    let mut params = options.clone();
    params["path"] = json!(path);
    run(&mut s, "file.insert_step", params);
    let kept = |s: &Session| {
        let records = matches!(&s.doc.features[0].kind, solidcraft_doc::FeatureKind::Import { records: Some(_), .. });
        (body_names(s), extent(s), s.doc.features[0].body_names.clone(), records)
    };
    let before = kept(&s);

    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push(char::from(10));
    std::fs::write(&path, text).unwrap();
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["failed"], json!([]), "{options}: {updated}");
    assert_eq!(kept(&s), before, "{options}");

    let design = std::path::Path::new(&path).with_file_name("linked.sc");
    run(&mut s, "file.save_as", json!({"path": design.to_string_lossy(), "linked_bodies": false}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": design.to_string_lossy()}));
    assert_eq!(kept(&reopened), before, "{options}, reopened");
}

#[test]
fn update_links_reads_only_the_step_body_the_link_took() {
    check_linked_step_reread("link-body-index", json!({"body_index": 2}));
    check_linked_step_reread("link-body-index-flat", json!({"body_index": 2, "flatten": true}));
}

#[test]
fn update_links_reads_a_step_file_with_the_reader_the_link_took() {
    check_linked_step_reread("link-reader", json!({"reader": "cadmpeg"}));
}

/// A file with independent products keeps each selected product below the import component.
#[test]
fn an_indexed_step_body_keeps_its_named_root_component() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-options-independent-roots-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("independent.step");
    let left = box_solid(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0)).unwrap();
    let right = box_solid(Vec3::new(12.0, 7.0, 5.0), Vec3::new(17.0, 13.0, 12.0)).unwrap();
    let product = |name: &str, label: &str, body| ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: name.into(),
        bodies: vec![ExportBody { name: label.into(), body, color: None }],
        children: Vec::new(),
    };
    let products = [
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Container".into(),
            bodies: Vec::new(),
            children: vec![(1, solidcraft_doc::IDENTITY, "Left occurrence".into()), (2, solidcraft_doc::IDENTITY, "Right occurrence".into())],
        },
        product("Left product", "Left block", &left),
        product("Right product", "Right block", &right),
    ];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    // Remove the assembly occurrences and their STEP relationships, leaving the products and
    // their shapes independently rooted. The exporter writes these relationships last.
    let first_link = text.lines().find(|line| line.contains("=NEXT_ASSEMBLY_USAGE_OCCURRENCE(")).unwrap();
    let (definitions, links) = text.split_once(first_link).unwrap();
    let (_, end) = links.split_once("ENDSEC;").unwrap();
    std::fs::write(&path, format!("{definitions}ENDSEC;{end}")).unwrap();

    for command in ["file.insert_step", "doc.open"] {
        let mut full = Session::default();
        let imported = run(&mut full, command, json!({"path": path}));
        let names = body_names(&full);
        assert_eq!(names.len(), 2, "{command}: {imported}");
        let full_tree = run(&mut full, "component.list", json!({}));
        let full_components = full_tree["components"].as_array().unwrap();
        let (index, _) = names.iter().enumerate().find(|(_, name)| *name == "Right block").unwrap();
        let full_product = full_components.iter().find(|node| node["name"] == "Right product").expect("independent product in full import");
        assert_eq!(full_product["parent"], imported["component"], "{command}: {full_tree}");
        assert_eq!(full_product["bodies"], json!(["Right block"]), "{command}: {full_tree}");

        let mut selected = Session::default();
        let imported = run(&mut selected, command, json!({"path": path, "body_index": index}));
        assert_eq!(body_names(&selected), ["Right block"], "{command}: {imported}");
        let (lo, hi) = extent(&selected);
        assert!(near(lo, [12.0, 7.0, 5.0]) && near(hi, [17.0, 13.0, 12.0]), "{command}: {lo:?} {hi:?}");
        assert!((total_volume(&mut selected) - 210.0).abs() < 1e-6, "{command}: {imported}");

        let selected_tree = run(&mut selected, "component.list", json!({}));
        let selected_components = selected_tree["components"].as_array().unwrap();
        let selected_product = selected_components.iter().find(|node| node["name"] == "Right product");
        let selected_product = selected_product.unwrap_or_else(|| panic!("{command}: selected product missing in {selected_tree}"));
        assert_eq!(selected_product["parent"], imported["component"], "{command}: {selected_tree}");
        assert_eq!(selected_product["bodies"], json!(["Right block"]), "{command}: {selected_tree}");
        assert!(selected_components.iter().all(|node| node["name"] != "Left product"), "{command}: {selected_tree}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A hand-written unit box. One face has a zero-support control row at u=0.
#[test]
fn step_box_with_zero_support_control_row_is_closed() {
    let mut entities = Vec::new();
    let mut add = |body: String| {
        entities.push(body);
        entities.len()
    };
    let corners = [[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.], [0., 0., 1.], [1., 0., 1.], [1., 1., 1.], [0., 1., 1.]];
    let mut points = Vec::new();
    let mut vertices = Vec::new();
    for [x, y, z] in corners {
        let p = add(format!("CARTESIAN_POINT('',({x},{y},{z}))"));
        points.push(p);
        vertices.push(add(format!("VERTEX_POINT('',#{p})")));
    }
    let ghost = add("CARTESIAN_POINT('',(99.,99.,99.))".into());
    let mut edges = std::collections::HashMap::new();
    let mut faces = Vec::new();
    for (fi, cycle) in [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]].iter().enumerate() {
        let mut uses = Vec::new();
        for j in 0..4 {
            let a = cycle[j];
            let b = cycle[(j + 1) % 4];
            let key = (a.min(b), a.max(b));
            let (edge, forward) = if let Some(&(edge, start)) = edges.get(&key) {
                (edge, start == a)
            } else {
                let d = [corners[b][0] - corners[a][0], corners[b][1] - corners[a][1], corners[b][2] - corners[a][2]];
                let dir = add(format!("DIRECTION('',({},{},{}))", d[0], d[1], d[2]));
                let v = add(format!("VECTOR('',#{dir},1.)"));
                let line = add(format!("LINE('',#{},#{v})", points[a]));
                let e = add(format!("EDGE_CURVE('',#{},#{},#{line},.T.)", vertices[a], vertices[b]));
                edges.insert(key, (e, a));
                (e, true)
            };
            uses.push(add(format!("ORIENTED_EDGE('',*,*,#{edge},.{}.)", if forward { "T" } else { "F" })));
        }
        let list = |ids: &[usize]| ids.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(",");
        let lp = add(format!("EDGE_LOOP('',({}))", list(&uses)));
        let bound = add(format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
        // Each square is S(u,v)=(1-u)(1-v)P0+u(1-v)P1+uvP2+(1-u)vP3.
        let [a, b, c, d] = cycle.map(|i| points[i]);
        let net = if fi == 1 { format!("(#{ghost},#{ghost}),(#{a},#{d}),(#{b},#{c})") } else { format!("(#{a},#{d}),(#{b},#{c})") };
        let m = if fi == 1 { 3 } else { 2 };
        let surf = add(format!("B_SPLINE_SURFACE_WITH_KNOTS('',1,1,({net}),.UNSPECIFIED.,.F.,.F.,.F.,({m},2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.)"));
        faces.push(add(format!("ADVANCED_FACE('',(#{bound}),#{surf},.T.)")));
    }
    let refs = faces.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(",");
    let shell = add(format!("CLOSED_SHELL('',({refs}))"));
    add(format!("MANIFOLD_SOLID_BREP('UnitBox',#{shell})"));
    let data = entities.iter().enumerate().map(|(i, e)| format!("#{}={e};", i + 1)).collect::<Vec<_>>().join("\n");
    let text = format!("ISO-10303-21;HEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;{data}ENDSEC;END-ISO-10303-21;");
    let dir = std::env::temp_dir().join(format!("solidcraft-zero-support-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("box.step");
    let imported = solidcraft_kernel::step_import(&text).unwrap();
    assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
    assert_eq!(imported.bodies.len(), 1);
    assert!(imported.bodies[0].closed);
    assert_eq!(imported.bodies[0].file_faces, 6);
    std::fs::write(&path, text).unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path":path.to_string_lossy()}));
    assert_eq!(r["created_bodies"].as_array().unwrap().len(), 1, "{r}");
    assert!((total_volume(&mut s) - 1.).abs() < 1e-10);
    std::fs::remove_dir_all(dir).unwrap();
}

/// SolidCraft 0.69.0 saved `necked-blocks-loose-rim-0.69.0.sc` with one inserted STEP file: blocks
/// of 12 x 12 x 5 and 8 x 8 x 5 joined through a round hole whose rim's two vertices lie
/// `1.3 / sqrt(2)` = 0.919 mm off its curves. It refused the rim, so the body came in as surfaces
/// without the two faces the rim lies on: 10 of its 12. The rim's vertices are now covered by
/// their tolerance (`exchange-vertex-gap-up-to-the-limit.txt`), so the design is shown as saved at
/// first, then the rebuild says it came out differently. An inserted file's body is its link's, so
/// it is shown as rebuilt, not kept as saved: the closed solid of
/// `12 * 12 * 5 + 8 * 8 * 5` = 1040 mm^3.
#[test]
fn a_loose_rim_inserted_by_0_69_0_says_it_came_out_differently() {
    let body = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "{m}");
        let b = &m["bodies"][0];
        (b["faces"].as_u64().unwrap(), b["closed"].as_bool().unwrap(), b["volume_mm3"].as_f64())
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/necked-blocks-loose-rim-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert_eq!(body(&mut opened), (10, false, None), "shown as 0.69.0 saved it");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("shown as rebuilt"), "{said}");
    let (faces, closed, volume) = body(&mut opened);
    assert!(faces == 12 && closed, "{faces} faces, closed: {closed}");
    assert!(volume.is_some_and(|v| (v - 1040.0).abs() < 1e-6 * 1040.0), "{volume:?} vs 1040");
}

/// `rounded-cylinder-0.69.0.step` is SolidCraft 0.69.0's export of a cylinder of radius 50 and
/// height 70 with its top rim rounded 10. One rim vertex at a time is moved 0.9 mm: 0.824 mm along
/// or across the axis and the rest round the rim. Such a part must never be refused as a whole: it
/// comes in closed, within 1 mm of the part (its area is about 36 300 mm^2, so its volume within
/// 36 500 mm^3), or as surfaces with a warning. The vertex where the cylinder meets the rounding
/// leaves the part's surfaces as they are, so there it also comes in closed with the part's own
/// volume, `pi (2500*60 + 1600*10 + 80*25 pi + 100*10 - 1000/3)` = 543 337.98 mm^3.
#[test]
fn a_rounded_cylinder_with_a_rim_vertex_0_9_mm_off_is_never_refused() {
    use std::f64::consts::PI;
    let exact = PI * (2500.0 * 60.0 + 1600.0 * 10.0 + 80.0 * 25.0 * PI + 100.0 * 10.0 - 1000.0 / 3.0);
    let text = include_str!("fixtures/rounded-cylinder-0.69.0.step");
    let dir = std::env::temp_dir().join(format!("solidcraft-step-loose-rim-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (c, s) = (0.8178681931579773, 0.5754056122601738);
    let (along, round) = (0.824, (0.81_f64 - 0.824 * 0.824).sqrt());
    let mut nearest = f64::INFINITY;
    // The rim vertices where the cylinder meets the rounding, the rounding the top, and the bottom
    // the cylinder: the vertex, its point's line and its height.
    for (vertex, point, z) in [(25, 24, 60.0), (73, 72, 70.0), (32, 31, 0.0)] {
        let r = if vertex == 73 { 40.0 } else { 50.0 };
        for (out, up) in [(along, 0.0), (-along, 0.0), (0.0, along), (0.0, -along)] {
            let line = format!("#{vertex}=VERTEX_POINT('',#{point});");
            assert!(text.contains(&line), "{line}");
            let p = [(r + out) * c - round * s, (r + out) * s + round * c, z + up];
            let moved = format!("#{vertex}=VERTEX_POINT('',#900);\n#900=CARTESIAN_POINT('',({:?},{:?},{:?}));", p[0], p[1], p[2]);
            let path = dir.join("rounded.step");
            std::fs::write(&path, text.replace(&line, &moved)).unwrap();
            let mut session = Session::default();
            let reply = run(&mut session, "file.insert_step", json!({"path": path.to_string_lossy()}));
            let m = run(&mut session, "inspect.measure", json!({}));
            assert_eq!(m["body_count"], 1, "#{vertex} {out} {up}: {reply} {m}");
            let body = &m["bodies"][0];
            if body["closed"] == json!(true) {
                let volume = body["volume_mm3"].as_f64().unwrap();
                assert!((volume - exact).abs() < 36_500.0, "#{vertex} {out} {up}: {volume} vs {exact}");
                if vertex == 25 {
                    nearest = nearest.min((volume - exact).abs());
                }
            } else {
                let warned = reply["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("surfaces"))));
                assert!(warned, "#{vertex} {out} {up}: {reply}");
            }
        }
    }
    assert!(nearest < 0.1, "{nearest} mm^3 off {exact}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// The same export with a rim vertex moved by (0.546912, -0.059196, 0.712308) mm, 0.9 mm in all. The
/// move takes each of its three vertices (cylinder to rounding, rounding to top, bottom to
/// cylinder) 0.824 mm off its rim circle, so each is moved in turn. None may be refused, and at
/// least one must come in closed as the part itself: its 4 faces (side, bottom, rounding, top), and
/// its volume. That is the cylinder, `pi 50^2 70`, less the ring the rounding takes off. The ring's
/// section is a 10 by 10 square less a quarter circle of radius 10. About the axis, the square's
/// area times its centroid radius is `100 * 45`, and the quarter circle's is
/// `25 pi (40 + 40 / (3 pi))` = `1000 pi + 1000 / 3`. So the volume is
/// `pi 50^2 70 - 2 pi (4500 - 1000 pi - 1000 / 3)` = 543 337.98 mm^3.
#[test]
fn a_rounded_cylinder_with_a_rim_vertex_moved_0_824_mm_off_its_rim_comes_in_closed() {
    use std::f64::consts::PI;
    let exact = PI * 2500.0 * 70.0 - 2.0 * PI * (4500.0 - 1000.0 * PI - 1000.0 / 3.0);
    let text = include_str!("fixtures/rounded-cylinder-0.69.0.step");
    let dir = std::env::temp_dir().join(format!("solidcraft-step-moved-rim-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (c, s) = (0.8178681931579773, 0.5754056122601738);
    let by = [0.546912, -0.059196, 0.712308];
    let mut as_the_part = Vec::new();
    let mut replies = Vec::new();
    for (vertex, point, r, z) in [(25, 24, 50.0, 60.0), (73, 72, 40.0, 70.0), (32, 31, 50.0, 0.0)] {
        let line = format!("#{vertex}=VERTEX_POINT('',#{point});");
        assert!(text.contains(&line), "{line}");
        let p = [r * c + by[0], r * s + by[1], z + by[2]];
        let moved = format!("#{vertex}=VERTEX_POINT('',#900);\n#900=CARTESIAN_POINT('',({:?},{:?},{:?}));", p[0], p[1], p[2]);
        let path = dir.join("rounded.step");
        std::fs::write(&path, text.replace(&line, &moved)).unwrap();
        let mut session = Session::default();
        let reply = run(&mut session, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let m = run(&mut session, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "#{vertex}: {reply} {m}");
        let body = &m["bodies"][0];
        if body["closed"] == json!(true) {
            let volume = body["volume_mm3"].as_f64().unwrap();
            if body["faces"] == json!(4) && (volume - exact).abs() < 0.1 {
                as_the_part.push(vertex);
            }
        } else {
            let warned = reply["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("surfaces"))));
            assert!(warned, "#{vertex}: {reply}");
        }
        replies.push(format!("#{vertex}: {reply} {m}"));
    }
    assert!(!as_the_part.is_empty(), "{replies:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// `ring-torus-step-0.67.1.sc` was saved by SolidCraft 0.67.1 from a STEP import of a complete ring
/// torus (major radius 7 mm, minor radius 2 mm: the face is a surface of revolution of a closed
/// rational spline profile whose knots start at 10, not 0). That release already brought the ring
/// in closed, and this build's exchange result number is higher than the one the file was saved
/// with, so the import is evaluated again on open. It must come out closed with volume
/// 2 pi^2 R r^2 = 2 pi^2 * 7 * 4 (Pappus: the profile circle's area pi r^2 times the path 2 pi R),
/// the same body the file kept, so the open has nothing to say about it.
#[test]
fn a_ring_torus_step_import_saved_by_0_67_1_opens_closed_with_nothing_to_say() {
    use std::f64::consts::PI;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ring-torus-step-0.67.1.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "the rebuilt ring matches the saved one: {said}");
    let measured = run(&mut s, "inspect.measure", json!({}));
    let bodies = measured["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{measured}");
    assert_eq!(bodies[0]["closed"], json!(true), "{measured}");
    let want = 2.0 * PI * PI * 7.0 * 4.0;
    let got = measured["total"]["volume_mm3"].as_f64().unwrap();
    assert!((got - want).abs() < 1e-6, "{got} against {want}");
}

/// `tiny-rounds-stepped-bar-0.70.0.sc`, saved by SolidCraft 0.70.0, is the import of
/// `tests/step-regressions/tiny_rounds_stepped_bar.step`: a stepped bar 1 mm deep with two of its
/// edges rounded 0.008 mm, in a file stating 0.01 mm. 0.70.0 left the two rounds out, so the
/// design holds 9 flat faces and no volume.
///
/// The design is first shown as saved, then read again from the STEP text it carries as the closed
/// solid of 11 faces: `8 + 3.5 u - u^2` with sharp corners, where `u = r (sqrt 2 - 1)`, less
/// `r^2 (tan(pi / 8) - pi / 8)` for each round.
#[test]
fn a_bar_with_tiny_rounds_saved_open_by_0_70_0_becomes_a_solid() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tiny-rounds-stepped-bar-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let bar = &m["bodies"][0];
    assert!(bar["closed"] == false && bar["faces"] == 9 && bar["volume_mm3"].is_null(), "shown as saved: {m}");
    s.settle_recheck(true);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = run(&mut s, "inspect.measure", json!({}));
    let bar = &m["bodies"][0];
    assert!(m["bodies"].as_array().unwrap().len() == 1 && bar["closed"] == true && bar["faces"] == 11, "{m}");
    let r = 0.008;
    let t = std::f64::consts::SQRT_2 - 1.0;
    let u = r * t;
    let volume = 8.0 + 3.5 * u - u * u - 2.0 * r * r * (t - std::f64::consts::FRAC_PI_8);
    let got = bar["volume_mm3"].as_f64().unwrap();
    assert!((got - volume).abs() < 1e-8, "{got} against {volume}");
}

/// `text` with a box of 12 triangles, between the corners `min` and `max`, as a shape `LOD_1` of
/// the part whose exact shape it holds; with `named`, the file names it an alternative of that shape.
fn with_box_mesh(text: &str, min: [f64; 3], max: [f64; 3], named: bool) -> String {
    with_part_mesh(text, 0, min, max, named)
}

/// [`with_box_mesh`] for the part whose exact shape is number `part` in the file, from 0: the
/// mesh is #9002 for the first, #9102 for the second and so on.
fn with_part_mesh(text: &str, part: usize, [x, y, z]: [f64; 3], [u, v, w]: [f64; 3], named: bool) -> String {
    let ids = |line: &str| -> Vec<u64> {
        line.split('#').skip(1).map(|t| t.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap()).collect()
    };
    let all = |start: &str| -> Vec<Vec<u64>> { text.lines().filter(|l| l.contains(start)).map(ids).collect() };
    let exact = all("=ADVANCED_BREP_SHAPE_REPRESENTATION(").remove(part);
    // The part's representation, which the exact one is linked to, and the shape it is given.
    let given_shape = all("=SHAPE_REPRESENTATION_RELATIONSHIP(").iter().find(|link| link[2] == exact[0]).unwrap()[1];
    let shape = all("=SHAPE_DEFINITION_REPRESENTATION(").iter().find(|given| given[2] == given_shape).unwrap()[1];
    let context = exact.last().unwrap();
    let corners = [[x, y, z], [u, y, z], [u, v, z], [x, v, z], [x, y, w], [u, y, w], [u, v, w], [x, v, w]];
    let points = corners.map(|[a, b, c]| format!("({a:?},{b:?},{c:?})")).join(",");
    let triangles = "(1,3,2),(1,4,3),(5,6,7),(5,7,8),(1,2,6),(1,6,5),(2,3,7),(2,7,6),(3,4,8),(3,8,7),(4,1,5),(4,5,8)";
    let id = |n: usize| 9000 + 100 * part + n;
    let name = if named { format!("#{}=NAME_ATTRIBUTE('alternative shape representation',#{});\n", id(5), id(4)) } else { String::new() };
    let mesh = format!(
        "#{0}=COORDINATES_LIST('',8,({points}));\n#{1}=TRIANGULATED_FACE('',#{0},8,(),$,(),({triangles}));\n#{2}=TESSELLATED_SOLID('',(#{1}),$);\n\
         #{3}=TESSELLATED_SHAPE_REPRESENTATION('LOD_1',(#{2}),#{context});\n#{4}=SHAPE_DEFINITION_REPRESENTATION(#{shape},#{3});\n{name}",
        id(0),
        id(1),
        id(2),
        id(3),
        id(4)
    );
    let end = text.rfind("ENDSEC;").unwrap();
    format!("{}{mesh}{}", &text[..end], &text[end..])
}

pub(super) fn with_cube_mesh(text: &str, named: bool) -> String {
    with_box_mesh(text, [0.0; 3], [10.0; 3], named)
}

/// The bodies' number, their volume in mm³ and their mass in g.
fn weighed(s: &mut Session) -> (usize, f64, f64) {
    let m = run(s, "inspect.measure", json!({}));
    (m["bodies"].as_array().unwrap().len(), m["total"]["volume_mm3"].as_f64().unwrap(), m["total"]["mass_g"].as_f64().unwrap())
}

/// #36644: a 10 mm cube given as an exact solid and as a mesh the file names an alternative of it
/// weighs what the cube alone weighs, and the reply lists both shapes. Without the name both come
/// in and a warning says that both count.
#[test]
fn a_part_with_an_alternative_mesh_weighs_once() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-shapes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cube = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let exact = step_export_bodies(&[ExportBody { name: "Cube".into(), body: &cube, color: None }], &StepHeader::default()).unwrap();
    let listed = json!([{"part": "Part", "name": "Part", "kind": "exact", "status": "used"}, {"part": "Part", "name": "LOD_1", "kind": "tessellated", "status": "left_out"}]);
    let path = dir.join("cube.step").to_string_lossy().to_string();
    for (text, bodies, representations) in
        [(exact.clone(), 1, Value::Null), (with_cube_mesh(&exact, true), 1, listed), (with_cube_mesh(&exact, false), 2, Value::Null)]
    {
        std::fs::write(&path, text).unwrap();
        let schemas = [
            ("file.insert_step", output_schema_for::<crate::schema::insert_step::StepInserted>()),
            ("doc.open", output_schema_for::<crate::schema::file::OpenResult>()),
        ];
        for (command, schema) in &schemas {
            let mut s = Session::default();
            let reply = run(&mut s, command, json!({"path": path}));
            assert_eq!(reply["representations"], representations, "{command}: {reply}");
            assert!(crate::schema::tests::conforms(schema.as_value(), schema.as_value(), &reply), "{command}: {reply}");
            let warned = reply["warnings"].to_string().contains("came in as an exact body and a mesh body, and both count towards its mass");
            assert_eq!(warned, bodies == 2, "{command}: {reply}");
            let (count, volume, mass) = weighed(&mut s);
            assert_eq!(count, bodies, "{command}: {reply}");
            assert!(
                (volume - 1000.0 * bodies as f64).abs() < 1e-6 && (mass - 1.29 * bodies as f64).abs() < 1e-9,
                "{command}: {volume} mm3, {mass} g"
            );
        }
        // Split into files, which takes no mesh body, the reply says the same.
        if bodies == 1 {
            let split = json!({"path": path, "split_to_files": true, "split_folder": dir.to_string_lossy(), "overwrite": true});
            let reply = run(&mut Session::default(), "file.insert_step", split);
            assert_eq!(reply["representations"], representations, "{reply}");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A pin of diameter 20 mm and height 30 mm given as an exact solid and as a coarse mesh, placed
/// twice: one component with two occurrences of one body, and one row of two in the bill of
/// materials. A pin is pi 10^2 30 = 9424.778 mm³.
#[test]
fn a_part_with_an_alternative_mesh_is_placed_twice_and_listed_once() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-pins-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pin = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 30.0).unwrap();
    let product =
        |name: &str, bodies, children| ExportProduct { part_number: String::new(), revision: String::new(), name: name.into(), bodies, children };
    let at = |x: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
    let products = [
        product("Pair", Vec::new(), vec![(1, at(0.0), "Pin-1".into()), (1, at(50.0), "Pin-2".into())]),
        product("Pin", vec![ExportBody { name: "Pin".into(), body: &pin, color: None }], Vec::new()),
    ];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let path = dir.join("pins.step").to_string_lossy().to_string();
    std::fs::write(&path, with_box_mesh(&text, [-7.0, -7.0, 0.0], [7.0, 7.0, 30.0], true)).unwrap();
    let mut s = Session::default();
    let reply = run(&mut s, "file.insert_step", json!({"path": path}));
    let shapes = json!([{"part": "Pin", "name": "Pin", "kind": "exact", "status": "used"}, {"part": "Pin", "name": "LOD_1", "kind": "tessellated", "status": "left_out"}]);
    assert_eq!((&reply["representations"], &reply["warnings"]), (&shapes, &json!([])), "{reply}");
    assert_eq!(body_names(&s), ["Pin"]);
    let (min, max) = extent(&s);
    assert!((min[0] + 10.0).abs() < 0.1 && (max[0] - 60.0).abs() < 0.1, "{min:?} {max:?}");
    let volume = total_volume(&mut s);
    assert!((volume - 2.0 * std::f64::consts::PI * 3000.0).abs() < 1e-3, "{volume}");
    let bom = run(&mut s, "assembly.bom", json!({}));
    let rows: Vec<_> = bom["rows"].as_array().unwrap().iter().map(|r| (r["definition"].to_string(), r["count"].as_u64())).collect();
    assert!(matches!(rows.as_slice(), [(name, Some(2))] if name.contains("Pin")), "{bom}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A design made of such a file when each shape came in as a body keeps both when it is opened and
/// rebuilt; the file inserted again, or read again by Update Links once it changed, gives one.
#[test]
fn a_design_with_both_shapes_of_a_part_keeps_them() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-both-shapes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cube = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let exact = step_export_bodies(&[ExportBody { name: "Cube".into(), body: &cube, color: None }], &StepHeader::default()).unwrap();
    // The file without the name is read as it was read with the name before the reader knew it:
    // the design then holds the bodies, tree and names an older one has.
    let path = dir.join("cube.step");
    std::fs::write(&path, with_cube_mesh(&exact, false)).unwrap();
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let named = with_cube_mesh(&exact, true);
    let feature = s.doc.features[0].id;
    let Some(solidcraft_doc::FeatureKind::Import { step, .. }) = s.doc_mut().feature_mut(feature).map(|f| &mut f.kind) else { panic!("an import") };
    *step = named.as_str().into();
    let design = dir.join("older.sc").to_string_lossy().to_string();
    run(&mut s, "file.save_as", json!({"path": design, "cache": false}));
    std::fs::remove_file(&path).unwrap();

    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": design}));
    opened.settle_recheck(true);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    let before = weighed(&mut opened);
    assert_eq!(before.0, 2);
    assert!((before.1 - 2000.0).abs() < 1e-6, "{before:?}");
    run(&mut opened, "solid.box", json!({"length": 5, "width": 5, "height": 5, "center": [50, 0, 0]}));
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(weighed(&mut opened), before);

    let warning = opened.model.results[0].warning.clone().unwrap_or_default();
    assert!(warning.contains("both count towards its mass"), "{warning}");

    // The same file inserted into the open design is read by today's rule.
    std::fs::write(&path, named).unwrap();
    let reply = run(&mut opened, "file.insert_step", json!({"path": path.to_string_lossy()}));
    assert_eq!(reply["bodies"].as_array().map(Vec::len), Some(1), "{reply}");
    let after = weighed(&mut opened);
    assert!(after.0 == 3 && (after.1 - 3000.0).abs() < 1e-6, "{after:?}");

    // So is a linked file that changed: one that names the mesh now leaves one body.
    std::fs::write(&path, with_cube_mesh(&exact, false)).unwrap();
    let mut linked = Session::default();
    run(&mut linked, "file.insert_step", json!({"path": path.to_string_lossy()}));
    assert_eq!(weighed(&mut linked).0, 2);
    std::fs::write(&path, with_cube_mesh(&exact, true)).unwrap();
    let updated = run(&mut linked, "component.update_links", json!({}));
    assert_eq!(updated["failed"], json!([]), "{updated}");
    assert_eq!(weighed(&mut linked).0, 1, "{updated}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// #36644: a design whose part came in as its mesh, because its exact shape could not be read then,
/// keeps the mesh once the exact shape reads: later steps work on its faces. A design that holds
/// the exact shape and gets the mesh in its place for a time has one body all along, with the name
/// it had, and its exact shape again after it.
#[test]
fn a_design_keeps_the_shape_it_holds_of_a_part() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-kept-shape-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cube = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let exact = step_export_bodies(&[ExportBody { name: "Cube".into(), body: &cube, color: None }], &StepHeader::default()).unwrap();
    let readable = with_cube_mesh(&exact, true);
    // The same file for a reader that cannot make a body of its exact shape.
    let brep = readable.lines().find(|l| l.contains("=MANIFOLD_SOLID_BREP(")).unwrap();
    let (head, shell) = brep.rsplit_once('#').unwrap();
    let unread =
        readable.replace(brep, &format!("{head}#9010{}\n#9010=CLOSED_SHELL('',());", shell.trim_start_matches(|c: char| c.is_ascii_digit())));
    let path = dir.join("cube.step");
    let design = dir.join("cube.sc").to_string_lossy().to_string();
    // The design saved holding `text` for its file, as another version's reader sees it, and opened.
    let reopened = |s: &mut Session, text: &str| -> (Session, Vec<String>, bool) {
        let feature = s.doc.features[0].id;
        let Some(solidcraft_doc::FeatureKind::Import { step, .. }) = s.doc_mut().feature_mut(feature).map(|f| &mut f.kind) else {
            panic!("an import")
        };
        *step = text.into();
        run(s, "file.save_as", json!({"path": design, "cache": false}));
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": design}));
        opened.settle_recheck(true);
        assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
        let (count, volume, _) = weighed(&mut opened);
        assert!(count == 1 && (volume - 1000.0).abs() < 1e-6, "{count} bodies, {volume} mm3");
        let (names, mesh) = (body_names(&opened), opened.model.state().bodies[0].body.is_mesh());
        (opened, names, mesh)
    };
    for (first, second, mesh) in [(&unread, &readable, [true; 3]), (&readable, &unread, [false, true, false])] {
        std::fs::write(&path, first).unwrap();
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let names = body_names(&s);
        assert_eq!((names.len(), s.model.state().bodies[0].body.is_mesh()), (1, mesh[0]));
        std::fs::remove_file(&path).unwrap();
        let (mut once, once_names, once_mesh) = reopened(&mut s, second);
        let (_, twice_names, twice_mesh) = reopened(&mut once, first);
        assert_eq!((once_names, once_mesh, twice_names, twice_mesh), (names.clone(), mesh[1], names, mesh[2]));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// #36644: where a mesh stands in for an exact shape that cannot be read, it takes the number and the
/// name of the stored body it is the shape of, and of no other. Two parts can share an exact solid
/// and have meshes of their own. Of several bodies of one part nothing says which mesh shows which,
/// so none takes a name: the names stay with the bodies they are of, for when these are read again.
#[test]
fn a_mesh_takes_the_name_of_the_body_it_stands_in_for_only() {
    let cube = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let body = |name: &str| ExportBody { name: name.into(), body: &cube, color: None };
    let product =
        |name: &str, bodies, children| ExportProduct { part_number: String::new(), revision: String::new(), name: name.into(), bodies, children };
    let at = |x: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
    let solids =
        |text: &str| -> Vec<String> { text.lines().filter_map(|l| l.split_once("=MANIFOLD_SOLID_BREP(")).map(|(id, _)| id.to_string()).collect() };
    let export = |products: &[ExportProduct]| step_export_products(products, 0, &StepHeader::default()).unwrap();
    let ends = ([0.0; 3], [10.0; 3]);
    // Two parts, the second one's exact shape made of the first one's solid.
    let pair = export(&[
        product("Pair", Vec::new(), vec![(1, at(0.0), "Block-1".into()), (2, at(50.0), "Cover-1".into())]),
        product("Block", vec![body("Block")], Vec::new()),
        product("Cover", vec![body("Cover")], Vec::new()),
    ]);
    let [block, cover] = solids(&pair).try_into().unwrap();
    let own = pair.lines().find(|l| l.contains("=ADVANCED_BREP_SHAPE_REPRESENTATION(") && l.contains(&format!("{cover},"))).unwrap();
    let pair = pair.replace(own, &own.replace(&format!("{cover},"), &format!("{block},")));
    let pair = with_part_mesh(&with_part_mesh(&pair, 0, ends.0, ends.1, true), 1, ends.0, ends.1, true);
    // One part of two solids, and its mesh of two, the other way round.
    let halves = export(&[product("Halves", vec![body("Left"), body("Right")], Vec::new())]);
    let halves = with_part_mesh(&halves, 0, ends.0, ends.1, true);
    let halves = halves.replace("'LOD_1',(#9002)", "'LOD_1',(#9010,#9002)");
    let halves = halves.replace("#9002=", "#9010=TESSELLATED_SOLID('',(#9001),$);\n#9002=");
    for (text, meshes, realigned) in [(pair, vec![9002, 9102], vec!["First", "Second"]), (halves, vec![9010, 9002], vec!["", "", "First", "Second"])]
    {
        let mut unread = text.clone();
        for solid in solids(&text) {
            let line = text.lines().find(|l| l.starts_with(&format!("{solid}="))).unwrap();
            unread = unread.replace(line, &format!("{solid}=MANIFOLD_SOLID_BREP('',#9999);"));
        }
        let end = unread.rfind("ENDSEC;").unwrap();
        unread.insert_str(end, "#9999=CLOSED_SHELL('',());\n");
        let path = std::env::temp_dir().join(format!("solidcraft-step-stand-in-{}.step", std::process::id()));
        std::fs::write(&path, &text).unwrap();
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        std::fs::remove_file(&path).unwrap();
        let mut read = |text: &str, names: Option<[&str; 2]>| -> (Vec<String>, Vec<u64>) {
            let feature = s.doc.features[0].id;
            let f = s.doc_mut().feature_mut(feature).unwrap();
            if let Some(names) = names {
                f.body_names = names.map(String::from).to_vec();
            }
            let solidcraft_doc::FeatureKind::Import { step, .. } = &mut f.kind else { panic!("an import") };
            *step = text.into();
            let imp = crate::cmd::realign_imports(s.doc_mut()).remove(0);
            (s.doc.features[0].body_names.clone(), imp.bodies.iter().map(|b| b.source_item).collect())
        };
        let exact = read(&text, Some(["First", "Second"]));
        assert_eq!((exact.0.as_slice(), exact.1.len()), (&["First", "Second"].map(String::from)[..], 2));
        let stood_in = (realigned.into_iter().map(String::from).collect(), meshes);
        for _ in 0..2 {
            assert_eq!(read(&unread, None), stood_in);
        }
        assert_eq!(read(&text, None), exact, "the exact bodies alone, with their names");
    }
}

/// A 20 mm cube with a 3 x 3 x 5 mm hollow at (3, 3, 3), in a STEP file that writes it as a surface
/// model: the cube's closed shell and the hollow's, which faces into its own space, beside each
/// other in one list (`hollow_first`: the hollow's before the cube's).
fn cube_with_a_hollow_as_a_surface_model(dir: &std::path::Path, hollow_first: bool) -> std::path::PathBuf {
    let path = dir.join(format!("hollow-{hollow_first}.step"));
    let order: &[usize] = if hollow_first { &[1, 0] } else { &[0, 1] };
    std::fs::write(&path, cube_with_hollows_as_a_surface_model(&[([3, 3, 3], 5)], false, order)).unwrap();
    path
}

/// The STEP text of a 20 mm cube with a hollow of 3 x 3 mm at the corner and of the height of each of
/// `hollows`, written as a surface model that lists its shells in `order`: 0 the cube's, then the
/// hollows'. `chamfered`: with a 2 mm chamfer on the cube's upright edge at (20, 20).
fn cube_with_hollows_as_a_surface_model(hollows: &[([i32; 3], i32)], chamfered: bool, order: &[usize]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("solid.step");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "P"}));
    for (corner, height) in hollows {
        run(&mut s, "solid.box", json!({"corner": corner, "length": 3, "width": 3, "height": height, "operation": "cut"}));
    }
    if chamfered {
        run(&mut s, "solid.chamfer", json!({"edges": [[20, 20, 10]], "distance": 2}));
    }
    run(&mut s, "file.export", json!({"path": path}));
    let text = std::fs::read_to_string(&path).unwrap();
    // `#n=BREP_WITH_VOIDS('P',#outer,(#oriented,...));`, each `#oriented` naming a hollow's own shell
    let between = |from: &str, a: &str, b: &str| {
        let rest = &from[from.find(a).unwrap_or_else(|| panic!("{a} in {from}")) + a.len()..];
        rest[..rest.find(b).unwrap()].to_string()
    };
    let solid = between(&text, "BREP_WITH_VOIDS('P',", ";");
    let mut shells = vec![between(&solid, "", ",")];
    for oriented in between(&solid, "(", ")").split(',') {
        shells.push(between(&between(&text, &format!("\n{oriented}=ORIENTED_CLOSED_SHELL("), ";"), "*,", ","));
    }
    assert_eq!((shells.len(), order.len()), (hollows.len() + 1, hollows.len() + 1), "{solid}");
    let listed: Vec<&str> = order.iter().map(|k| shells[*k].as_str()).collect();
    text.replace(&format!("BREP_WITH_VOIDS('P',{solid}"), &format!("SHELL_BASED_SURFACE_MODEL('P',({}))", listed.join(",")))
        .replace("ADVANCED_BREP_SHAPE_REPRESENTATION", "MANIFOLD_SURFACE_SHAPE_REPRESENTATION")
        // in a file of ours, a closed surface model is a surface body
        .replace("'SolidCraft','SolidCraft'", "'other','other'")
}

/// #42564: the hollow of a surface model is no material, so what is made of the part is what is
/// made of the same part written as a solid with a void: a Shell puts a wall round the hollow too,
/// a cut and a round build (both were refused), and an export and import again keeps it a hollow (it
/// was filled: 8045 for 7955 mm3).
#[test]
fn a_hollow_in_a_surface_model_stays_a_hollow_in_what_is_made_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let again = dir.path().join("again.step");
    let hollow = 45.0;
    let cut = |z: f64| json!({"corner": [-5, -5, z], "length": 30, "width": 30, "height": 30, "operation": "cut"});
    // the wall inside the cube is 8000 - 18^3, the one round the hollow 5 * 5 * 7 - 45 = 130
    let steps = [
        ("as opened", Vec::new(), 8000.0 - hollow),
        ("shell", vec![("solid.shell", json!({"faces": [], "thickness": 1}))], 2168.0 + 130.0),
        ("shell open on top", vec![("solid.shell", json!({"faces": [[10, 10, 20]], "thickness": 1}))], 1844.0 + 130.0),
        ("cut through the hollow", vec![("solid.box", cut(5.0))], 2000.0 - 18.0),
        ("cut above it", vec![("solid.box", cut(10.0))], 4000.0 - hollow),
        ("round", vec![("solid.fillet", json!({"edges": [[20, 20, 10]], "radius": 2}))], 8000.0 - hollow - 20.0 * (4.0 - std::f64::consts::PI)),
        ("out and in again", vec![("file.export", json!({"path": again})), ("file.new", json!({})), ("doc.open", json!({"path": again}))], 7955.0),
    ];
    for hollow_first in [false, true] {
        let path = cube_with_a_hollow_as_a_surface_model(dir.path(), hollow_first);
        for (what, made, want) in &steps {
            let mut s = Session::default();
            run(&mut s, "doc.open", json!({"path": path}));
            for (id, params) in made {
                run(&mut s, id, params.clone());
            }
            let measured = run(&mut s, "inspect.measure", json!({}));
            let got = measured["total"]["volume_mm3"].as_f64().unwrap();
            assert!((got - want).abs() < 1e-6, "{what}, hollow first {hollow_first}: {got} against {want}");
        }
    }
}

/// `text` with the faces of every closed shell listed the other way round.
fn faces_reversed(text: &str) -> String {
    let line = |line: &str| {
        let Some((head, faces)) = line.split_once("=CLOSED_SHELL(").and_then(|(id, rest)| Some((id, rest.split_once(",(")?))) else {
            return line.to_string();
        };
        let listed: Vec<&str> = faces.1.trim_end_matches("));").split(',').rev().collect();
        format!("{head}=CLOSED_SHELL({},({}));", faces.0, listed.join(","))
    };
    text.lines().map(line).collect::<Vec<_>>().join("\n")
}

/// The linked cube of [`cube_with_a_hollow_as_a_surface_model`] in versions that list the hollow
/// first or last (`true`: first) and the faces of each shell one way or the other (`true`: the other).
struct HollowLink {
    dir: tempfile::TempDir,
    s: Session,
}

impl HollowLink {
    fn path(&self) -> std::path::PathBuf {
        self.dir.path().join("linked.step")
    }

    fn text((hollow_first, reversed): (bool, bool)) -> String {
        let order: &[usize] = if hollow_first { &[1, 0] } else { &[0, 1] };
        let text = cube_with_hollows_as_a_surface_model(&[([3, 3, 3], 5)], false, order);
        if reversed { faces_reversed(&text) } else { text }
    }

    fn new(version: (bool, bool)) -> Self {
        Self::of(&Self::text(version))
    }

    /// A link to a file that holds `text`.
    fn of(text: &str) -> Self {
        let mut link = Self { dir: tempfile::tempdir().unwrap(), s: Session::default() };
        let path = link.path();
        std::fs::write(&path, text).unwrap();
        run(&mut link.s, "file.insert_step", json!({"path": path}));
        link
    }

    /// Update Links once the file holds `text`.
    fn update_to(&mut self, text: &str) -> Value {
        std::fs::write(self.path(), text).unwrap();
        run(&mut self.s, "component.update_links", json!({}))
    }

    /// Each body's name, a thousand times its volume in mm3, and the names of its faces.
    fn named(&self) -> Vec<(String, i64, Vec<String>)> {
        assert!(self.s.model.results.iter().all(|r| r.error.is_none()), "{:?}", self.s.model.results);
        let named = |b: &solidcraft_doc::ModelBody| {
            let mut names = solidcraft_doc::naming::face_names(b).to_vec();
            names.sort();
            (b.name.clone(), (b.body.volume_at(1e-6).unwrap() * 1000.0).round() as i64, names)
        };
        self.s.model.state().bodies.iter().map(named).collect()
    }

    /// A round on an outer edge, a block of 1 x 1 x 2 mm on the floor of the hollow, and a round on an
    /// upright edge of the hollow, which is saved by the names of both its faces.
    fn pick_outside_and_inside(&mut self) {
        run(&mut self.s, "solid.fillet", json!({"edges": [[20, 20, 10]], "radius": 2}));
        run(&mut self.s, "sketch.create", json!({"plane": {"face": [4.5, 4.5, 3]}, "name": "InHollow"}));
        run(&mut self.s, "sketch.rectangle.two_point", json!({"p0": [4, 4], "p1": [5, 5]}));
        run(&mut self.s, "sketch.finish", json!({}));
        run(&mut self.s, "solid.extrude", json!({"sketch": "InHollow", "distance": 2, "operation": "new"}));
        run(&mut self.s, "solid.fillet", json!({"edges": [[6, 6, 5.5]], "radius": 0.5}));
    }

    fn update(&mut self, version: (bool, bool)) -> Value {
        self.update_to(&Self::text(version))
    }

    /// The volume of the cube less its hollow and the outer round, the block in the hollow, and what the
    /// round fills in the hollow's corner.
    fn volume() -> f64 {
        let corner = 1.0 - std::f64::consts::FRAC_PI_4;
        8000.0 - 45.0 - 20.0 * 4.0 * corner + 2.0 + 5.0 * 0.25 * corner
    }

    /// The rounds and the block are where they were picked.
    fn check(&mut self, what: &str) {
        assert!(self.s.model.results.iter().all(|r| r.error.is_none()), "{what}: {:?}", self.s.model.results);
        let state = self.s.model.state();
        let inside = |p: [f64; 3]| state.bodies.iter().any(|b| matches!(b.body.classify_point(p.into()), Ok(solidcraft_kernel::PointClass::Inside)));
        assert!(!inside([19.8, 19.8, 10.0]), "{what}: the round");
        assert!(inside([19.8, 0.2, 10.0]) && inside([0.2, 19.8, 10.0]), "{what}: the sharp edges");
        let volume = run(&mut self.s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume - Self::volume()).abs() < 1e-6, "{what}: {volume} against {}", Self::volume());
        assert!(inside([5.95, 5.95, 5.5]), "{what}: the round in the hollow");
        assert!(!inside([3.05, 3.05, 5.5]) && !inside([5.95, 3.05, 5.5]) && !inside([3.05, 5.95, 5.5]), "{what}: the hollow's sharp edges");
        let block: Vec<_> = state.bodies.iter().map(|b| b.body.exact_bounds().unwrap()).filter(|b| b.max.x - b.min.x < 2.0).collect();
        assert!(block.len() == 1 && (block[0].min.z - 3.0).abs() < 1e-6 && (block[0].max.z - 5.0).abs() < 1e-6, "{what}: {block:?}");
    }
}

/// #39268 with #42564: what is picked on the outside and in the hollow of a linked surface model
/// stays on its face through one update after another, wherever each version lists the hollow and
/// in whatever order its faces.
#[test]
fn picks_on_a_linked_hollow_part_stay_when_the_file_lists_its_shells_and_faces_anew() {
    let (first, last) = (true, false);
    let versions = [
        // in one place, the faces the other way round and back
        vec![(first, false), (first, true), (first, false)],
        vec![(last, false), (last, true), (last, false)],
        // elsewhere, and a second update after that
        vec![(first, false), (last, false), (last, true), (first, true)],
        vec![(last, false), (first, false), (first, true), (last, true)],
        vec![(first, true), (last, false), (last, false), (first, false)],
    ];
    for versions in versions {
        let mut link = HollowLink::new(versions[0]);
        link.pick_outside_and_inside();
        link.check(&format!("{versions:?} as picked"));
        for (k, version) in versions.iter().enumerate().skip(1) {
            let update = link.update(*version);
            assert_eq!(update["warnings"], json!([]), "{versions:?}, update {k}: {update}");
            link.check(&format!("{versions:?}, update {k}"));
            link.s = Session::new(solidcraft_doc::Document::from_json(&link.s.doc.to_json()).unwrap());
            link.check(&format!("{versions:?}, update {k}, opened again"));
        }
    }
}

/// #39268 with #42564: a design that names the hollow's faces by their numbers alone, as releases
/// before `within:<number>` saved them, keeps its picks through an update too.
#[test]
fn a_pick_in_a_linked_hollow_saved_by_its_number_alone_stays_through_an_update() {
    let mut link = HollowLink::new((true, false));
    link.pick_outside_and_inside();
    let text = link.s.doc.to_json();
    assert!(text.contains(":within:"), "the floor of the hollow is named so");
    link.s = Session::new(solidcraft_doc::Document::from_json(&text.replace(":within:", ":face:")).unwrap());
    link.check("saved by number");
    for version in [(true, true), (false, false), (true, false)] {
        let update = link.update(version);
        assert_eq!(update["warnings"], json!([]), "{version:?}: {update}");
        link.check(&format!("{version:?}"));
    }
}

/// #39268 with #42564: a Shell also puts a wall round the hollow, a body of its own. After an update
/// that lists the hollow elsewhere the outside still keeps the part's name.
#[test]
fn a_shelled_linked_hollow_part_keeps_its_name_through_updates() {
    for start in [true, false] {
        let mut link = HollowLink::new((start, false));
        run(&mut link.s, "solid.shell", json!({"faces": [], "thickness": 1}));
        let bodies = |s: &mut Session| -> Vec<(String, i64)> {
            let measured = run(s, "inspect.measure", json!({}));
            let body = |b: &Value| (b["name"].as_str().unwrap().to_string(), b["volume_mm3"].as_f64().unwrap().round() as i64);
            measured["bodies"].as_array().unwrap().iter().map(body).collect()
        };
        let before = bodies(&mut link.s);
        assert_eq!(before.iter().map(|(_, volume)| *volume).collect::<Vec<_>>(), [2168, 130]);
        for version in [(!start, false), (!start, true), (start, true)] {
            link.update(version);
            assert_eq!(bodies(&mut link.s), before, "from {start} to {version:?}");
        }
    }
}

/// #39268 with #42564: a new face on the outside, whose number is past those of the hollow, renames
/// neither the wall a Shell put round the hollow nor the round on that wall.
#[test]
fn a_new_face_on_the_outside_of_a_shelled_linked_part_renames_nothing_round_its_hollow() {
    let text = |chamfered| cube_with_hollows_as_a_surface_model(&[([3, 3, 3], 5)], chamfered, &[0, 1]);
    let mut link = HollowLink::of(&text(false));
    run(&mut link.s, "solid.shell", json!({"faces": [], "thickness": 1}));
    run(&mut link.s, "solid.fillet", json!({"edges": [[7, 7, 5.5]], "radius": 0.5}));
    let before = link.named();
    // 5 x 5 x 7 round the hollow of 45, less the round on an edge 7 mm long
    let wall = ((130.0 - 7.0 * 0.25 * (1.0 - std::f64::consts::FRAC_PI_4)) * 1000.0_f64).round() as i64;
    assert_eq!(before.iter().map(|(_, volume, _)| *volume).collect::<Vec<_>>(), [2_168_000, wall]);
    for chamfered in [true, false, true] {
        let update = link.update_to(&text(chamfered));
        assert_eq!(update["warnings"], json!([]), "{update}");
        let now = link.named();
        assert_eq!(now[1..], before[1..], "chamfered {chamfered}");
        assert_eq!((now[0].0.as_str(), now[0].1 > 2_000_000), (before[0].0.as_str(), true), "chamfered {chamfered}");
    }
}

/// #39268 with #42564: two hollows a new version of the file lists the other way round, or before
/// the outside, keep the names of the walls a Shell put round them, and a round on one of these.
#[test]
fn two_hollows_of_a_shelled_linked_part_keep_their_names_in_any_order() {
    let text = |order: &[usize]| cube_with_hollows_as_a_surface_model(&[([3, 3, 3], 5), ([12, 12, 11], 4)], false, order);
    let orders: [[usize; 3]; 4] = [[0, 1, 2], [0, 2, 1], [2, 0, 1], [1, 2, 0]];
    for start in 0..orders.len() {
        let mut link = HollowLink::of(&text(&orders[start]));
        run(&mut link.s, "solid.shell", json!({"faces": [], "thickness": 1}));
        run(&mut link.s, "solid.fillet", json!({"edges": [[7, 7, 5.5]], "radius": 0.5}));
        let before = link.named();
        assert_eq!((before.len(), before[0].1), (3, 2_168_000), "{:?}", orders[start]);
        for step in 1..=orders.len() {
            let order = orders[(start + step) % orders.len()];
            let update = link.update_to(&text(&order));
            assert_eq!(update["warnings"], json!([]), "{:?} to {order:?}: {update}", orders[start]);
            assert_eq!(link.named(), before, "{:?} to {order:?}", orders[start]);
        }
    }
}

/// #39268: a copied import of a linked file keeps the numbers an update gave its faces, so the
/// round copied with it stays on its edge.
#[test]
fn a_copy_of_an_updated_linked_part_keeps_its_face_numbers() {
    let mut link = HollowLink::new((true, false));
    link.pick_outside_and_inside();
    link.update((false, true));
    let numbers = link.s.doc.features[0].link_face_numbers.clone();
    assert!(!numbers.is_empty());
    let (count, names) = (link.s.doc.features.len(), link.s.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>());
    run(&mut link.s, "timeline.copy", json!({"features": names}));
    run(&mut link.s, "timeline.paste", json!({}));
    let copy = &link.s.doc.features[count];
    assert_eq!(copy.link_face_numbers, numbers);
    assert!(link.s.model.results.iter().all(|r| r.error.is_none()), "{:?}", link.s.model.results);
    let volume = run(&mut link.s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let want = 2.0 * HollowLink::volume();
    assert!((volume - want).abs() < 1e-6, "{volume} against {want}");
}

/// #42564: `hollow-first-0.75.0.sc` was saved by SolidCraft 0.75.0: the import of the cube of
/// [`cube_with_a_hollow_as_a_surface_model`], its hollow written first, a Shell 1 mm thick, and a
/// box cut through the corner at (20, 20) of `P`. 0.75.0 read the hollow as a block of material and
/// left out the 130 mm3 of wall round it: 2168 - (5 * 5 * 20 - 4 * 4 * 18) = 1956 mm3. The hollow's
/// faces now come last in the body, but each keeps its number in the file, and the part keeps the
/// name `P`, so the cut still meets it; the new wall is a body of its own.
#[test]
fn a_design_saved_with_a_hollow_written_first_keeps_its_picks() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hollow-first-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume(&mut s) - 1956.0).abs() < 1e-6, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true);
    assert!(said.iter().any(|one| one.contains("130.000 mm³")), "the new wall is said: {said:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let built = run(&mut s, "inspect.measure", json!({}));
    let bodies: Vec<(&str, f64)> =
        built["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap())).collect();
    assert_eq!(bodies.iter().map(|(name, _)| *name).collect::<Vec<_>>(), ["P", "P (1)"], "{built}");
    assert!((bodies[0].1 - 1956.0).abs() < 1e-6 && (bodies[1].1 - 130.0).abs() < 1e-6, "{built}");
}

/// #42564: a colour on a wall of the hollow, its own or one per configuration, whichever shell the
/// file lists first, stays on that wall when the design is opened again, also where the wall is
/// saved by its number in the file alone, as 0.75.0 saves it.
#[test]
fn a_wall_of_a_hollow_keeps_its_colour() {
    // The walls painted on P: each one's lowest and highest x, and its height.
    let painted = |s: &Session| -> Vec<[f64; 3]> {
        let state = s.model.state();
        let body = state.body("P").unwrap();
        let boxes = body.body.face_boxes().unwrap();
        s.doc.face_colors(body).iter().map(|(face, _)| &boxes[*face]).map(|b| [b.min.x, b.max.x, b.max.z - b.min.z]).collect()
    };
    let wall = [3.0, 4.5, 5.0]; // on the hollow's wall at x = 3
    for (hollow_first, by_configuration) in [(false, false), (false, true), (true, false), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": cube_with_a_hollow_as_a_surface_model(dir.path(), hollow_first)}));
        if by_configuration {
            let table = run(&mut s, "config.configure", json!({"face_appearances": [{"body": "P", "point": wall}]}));
            let key = table["columns"][0].as_str().unwrap();
            run(&mut s, "config.row", json!({"name": "Painted", "values": {key: "ABS - Red"}}));
        } else {
            run(&mut s, "appearance.assign", json!({"faces": [wall], "color": "#ff0000"}));
        }
        let saved = s.doc.to_json();
        let by_number = saved.replace(":within:", ":face:");
        assert_eq!(by_number != saved, hollow_first, "only a hollow the file lists first is named so");
        for design in [saved, by_number] {
            let mut s = Session::new(solidcraft_doc::Document::from_json(&design).unwrap());
            if by_configuration {
                assert!(painted(&s).is_empty(), "{:?}", painted(&s));
                run(&mut s, "config.activate", json!({"row": "Painted"}));
            }
            let [[low, high, tall]] = painted(&s)[..] else { panic!("hollow first: {hollow_first}: {:?}", painted(&s)) };
            assert!((low - 3.0).abs() < 1e-3 && (high - 3.0).abs() < 1e-3 && (tall - 5.0).abs() < 1e-3, "{low} {high} {tall}");
        }
    }
}

/// #43651: one face of a torus (radii 12.934 and 0.551 mm) whose curve on the surface was trimmed at
/// both ends. The second trim asked for the start the first had moved up to a knot, 1.1e-9 outside
/// the curve, and the face was refused. It is 24.693 mm^2.
#[test]
fn a_torus_face_trimmed_a_hair_outside_its_curve_is_imported() {
    let dir = std::env::temp_dir().join(format!("solidcraft-step-torus-trim-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("face.step");
    std::fs::write(&path, include_str!("fixtures/torus-trim-a-hair-outside.step")).unwrap();
    let mut session = Session::default();
    let reply = run(&mut session, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let m = run(&mut session, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{reply} {m}");
    let area = m["bodies"][0]["area_mm2"].as_f64().unwrap();
    assert!((area - 24.693).abs() < 1e-2, "{reply} {m}");
    std::fs::remove_dir_all(dir).unwrap();
}
