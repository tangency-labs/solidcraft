//! The layups imported STEP files describe (`inspect.layups` and the `file_layups` of an import's
//! reply), over the washer of `tests/step-conformance` with a ply table written here by hand after
//! the published schemas. Every expected value is one the text states, or a sum of such values.

use serde_json::{Value, json};

use crate::Session;

/// The washer: the part #12 of the formation #11 with the solid #99, millimetres (#1), radians (#2)
/// and the context #5 of both.
const WASHER: &str = include_str!("../../../../../tests/step-conformance/washer.step");

/// The washer's ply table (#500), its direction (#510, the frame "rosette" with its x axis along
/// +X) and the material "Carbon tape".
const TABLE: &str = "\
#500=PLY_LAMINATE_TABLE('ply table','',#11,#9);
#501=MAKE_FROM_USAGE_OPTION('','','',#12,#500,1,'',#502);
#502=MEASURE_WITH_UNIT(COUNT_MEASURE(1.),#503);
#503=( NAMED_UNIT(#504) SI_UNIT($,.RADIAN.) );
#504=DIMENSIONAL_EXPONENTS(0.,0.,0.,0.,0.,0.,0.);
#510=REINFORCEMENT_ORIENTATION_BASIS('',(#511),#5);
#511=( AXIS2_PLACEMENT_3D(#15,#16) CARTESIAN_11() GEOMETRIC_REPRESENTATION_ITEM() PLACEMENT(#14) REPRESENTATION_ITEM('rosette') );
#512=PROPERTY_DEFINITION('orientation','',#500);
#513=PROPERTY_DEFINITION_REPRESENTATION(#512,#510);
#520=PRODUCT('M-1','Carbon tape','',(#8));
#521=PRODUCT_DEFINITION_FORMATION('','',#520);
#522=PRODUCT_DEFINITION('','',#521,#9);
#530=( CONVERSION_BASED_UNIT('DEGREE',#531) NAMED_UNIT(#504) PLANE_ANGLE_UNIT() );
#531=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925199433),#2);
";

/// Layer `n` with one ply of 0.125 mm at `degrees`, after `#before`.
fn layer(n: u64, before: u64, degrees: f64) -> String {
    let at = 1000 * n;
    let link = at + 1;
    format!(
        "#{at}=PLY_LAMINATE_SEQUENCE_DEFINITION('L{n}','',#11,#9);\n#{link}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#{before},#{at},$);\n\
         #{n}102=PRODUCT('PLY-{n}','Ply {n}','',(#8));\n#{n}103=PRODUCT_DEFINITION_FORMATION('','',#{n}102);\n\
         #{n}104=PRODUCT_DEFINITION('','',#{n}103,#9);\n#{n}105=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#{at},#{n}104,$);\n\
         #{n}106=MAKE_FROM_USAGE_OPTION('','','',#{n}104,#522,1,'',#502);\n\
         #{n}107=PROPERTY_DEFINITION('thickness','',#{n}104);\n#{n}108=REPRESENTATION('thickness',(#{n}109),#5);\n\
         #{n}109=MEASURE_REPRESENTATION_ITEM('thickness',LENGTH_MEASURE(0.125),#1);\n\
         #{n}110=PROPERTY_DEFINITION_REPRESENTATION(#{n}107,#{n}108);\n\
         #{n}111=PROPERTY_DEFINITION('orientation','',#{n}104);\n#{n}112=PLY_ANGLE_REPRESENTATION('',(#{n}113),#5);\n\
         #{n}113=MEASURE_REPRESENTATION_ITEM('angle',PLANE_ANGLE_MEASURE({degrees:?}),#530);\n\
         #{n}114=PROPERTY_DEFINITION_REPRESENTATION(#{n}111,#{n}112);\n#{n}115=PLY_ORIENTATION_ANGLE('','',#510,#{n}112);\n"
    )
}

/// The washer's table with four plies at `angles`.
fn laminate(angles: [f64; 4]) -> String {
    let mut out = TABLE.to_string();
    for (n, degrees) in (1..).zip(angles) {
        out.push_str(&layer(n, if n == 1 { 500 } else { 1000 * (n - 1) }, degrees));
    }
    out
}

/// The file states `value` as the washer's number of plies.
fn stated_plies(value: u64) -> String {
    format!(
        "#600=PROPERTY_DEFINITION('composite validation property','',#12);\n#601=PROPERTY_DEFINITION_REPRESENTATION(#600,#602);\n\
         #602=REPRESENTATION('',(#603),#5);\n#603=INTEGER_REPRESENTATION_ITEM('number of plies',{value});\n"
    )
}

/// A folder of `tag`'s own and in it the washer's file with `entities` added.
fn washer_file(tag: &str, entities: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("solidcraft-file-layups-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let end = WASHER.rfind("ENDSEC;").unwrap();
    let path = dir.join("washer.step");
    std::fs::write(&path, format!("{}{entities}{}", &WASHER[..end], &WASHER[end..])).unwrap();
    (dir, path.to_string_lossy().to_string())
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// The washer with `entities` in a new design, the reply of its import and the name of its body.
fn inserted(tag: &str, entities: &str) -> (Session, Value, String) {
    let (dir, path) = washer_file(tag, entities);
    let mut s = crate::session();
    let reply = run(&mut s, "file.insert_step", json!({"path": path}));
    let _ = std::fs::remove_dir_all(dir);
    let body = reply["bodies"][0].as_str().unwrap().to_string();
    (s, reply, body)
}

fn angles(part: &Value) -> Vec<f64> {
    part["tables"][0]["plies"].as_array().unwrap().iter().map(|p| p["angle_deg"].as_f64().unwrap()).collect()
}

fn finding_kinds(of: &Value) -> Vec<&str> {
    of["findings"].as_array().into_iter().flatten().map(|f| f["kind"].as_str().unwrap()).collect()
}

/// Four plies of 0.125 mm at 0°, 45°, -45° and 90° come back in their order from the import and
/// from `inspect.layups`, 0.5 mm thick, each with its material and the direction of its angle.
/// Asking changes nothing in the design.
#[test]
fn a_files_plies_are_listed_in_order_with_the_import_and_later() {
    let (mut s, reply, body) = inserted("order", &laminate([0.0, 45.0, -45.0, 90.0]));
    let ply = |n: u64, angle: f64| {
        json!({
            "layer": n, "layer_name": format!("L{n}"), "id": n * 1000 + 104, "name": format!("Ply {n}"), "kind": "ply",
            "material": {"name": "Carbon tape", "number": "M-1"}, "thickness": 0.125, "angle_deg": angle,
            "reference": {"id": 510, "name": "rosette", "kind": "frame", "origin": [0.0, 0.0, 0.0], "direction": [1.0, 0.0, 0.0], "normal": [0.0, 0.0, 1.0]},
        })
    };
    let want = json!({"parts": [{
        "part": "washer", "id": 12, "bodies": [body], "source": "file",
        "tables": [{
            "id": 500, "name": "ply table", "kind": "plies", "record": "PLY_LAMINATE_TABLE", "layers": 4, "thickness": 0.5,
            "plies": [ply(1, 0.0), ply(2, 45.0), ply(3, -45.0), ply(4, 90.0)],
        }],
    }]});
    assert_eq!(reply["file_layups"], want);
    let before = serde_json::to_value(&s.doc).unwrap();
    assert_eq!(run(&mut s, "inspect.layups", json!({}))["parts"][0]["tables"], want["parts"][0]["tables"]);
    assert_eq!(serde_json::to_value(&s.doc).unwrap(), before);
}

/// With the middle plies swapped the list is another one, and as thick. A stated count of 5 for
/// these 4 plies is a finding, and a stated 4 is none.
#[test]
fn a_swapped_ply_and_a_wrong_count_show() {
    let (_, reply, _) = inserted("swapped", &(laminate([0.0, -45.0, 45.0, 90.0]) + stated_plies(5).as_str()));
    let part = &reply["file_layups"]["parts"][0];
    assert_eq!((angles(part), part["tables"][0]["thickness"].as_f64()), (vec![0.0, -45.0, 45.0, 90.0], Some(0.5)));
    assert_eq!(part["counts"], json!([{"what": "plies", "stated": 5, "read": 4}]));
    assert_eq!(part["findings"], json!([{"kind": "count_differs", "detail": "the file states 5 plies, and 4 were read"}]));
    let (_, reply, _) = inserted("counted", &(laminate([0.0, -45.0, 45.0, 90.0]) + stated_plies(4).as_str()));
    assert_eq!(finding_kinds(&reply["file_layups"]["parts"][0]), Vec::<&str>::new());
}

/// A no-splice area on ply 2 at a point, with the number of its document, and a strategy point
/// without a place: two entries, each with its kind.
#[test]
fn areas_with_a_rule_are_listed_with_their_places() {
    let areas = "\
#700=PRODUCT('NS-1','Hole edge','',(#8));
#701=PRODUCT_DEFINITION_FORMATION('','',#700);
#702=NO_SPLICE_AREA('','',#701,#9);
#703=PRODUCT_DEFINITION_RELATIONSHIP('','','',#2104,#702);
#704=PRODUCT_DEFINITION_SHAPE('','',#702);
#705=SHAPE_ASPECT('hole','',#704,.F.);
#706=PRODUCT_DEFINITION_SHAPE('','',#705);
#707=SHAPE_REPRESENTATION('',(#23),#5);
#708=SHAPE_DEFINITION_REPRESENTATION(#706,#707);
#710=PRODUCT('DOC-7','Splice rules','',(#8));
#711=PRODUCT_DEFINITION_FORMATION('','',#710);
#712=NO_SPLICE_AREA_LLAI_SPECIFICATION('','',#711,#9);
#713=PRODUCT_DEFINITION_RELATIONSHIP('','','',#702,#712);
#720=STRATEGY_POINT('start here','',#11,#9);
";
    let (_, reply, _) = inserted("areas", &(laminate([0.0, 45.0, -45.0, 90.0]) + areas));
    let want = json!([
        {
            "id": 702, "name": "Hole edge", "kind": "no_splice_area", "record": "NO_SPLICE_AREA", "extent": "area", "table": 500, "layer": 2, "ply": 2104,
            "places": [{"id": 705, "name": "hole", "geometry": ["CARTESIAN_POINT"], "point": [5.0, 0.0, 0.0]}],
            "documents": [{"number": "DOC-7", "name": "Splice rules"}],
        },
        {
            "id": 720, "name": "start here", "kind": "strategy_point", "record": "STRATEGY_POINT", "extent": "point", "table": 500,
            "findings": [{"kind": "no_place", "detail": "no place given"}],
        },
    ]);
    assert_eq!(reply["file_layups"]["parts"][0]["areas"], want);
}

/// The body that the command `id` adds to the design.
fn added(s: &mut Session, id: &str, p: Value) -> String {
    let names = |s: &mut Session| s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let before = names(s);
    run(s, id, p);
    let new: Vec<String> = names(s).into_iter().filter(|n| !before.contains(n)).collect();
    assert_eq!(new.len(), 1, "{id}: {new:?}");
    new[0].clone()
}

/// The mirror image of a part gets a message and no table, asked for alone or beside its original,
/// which keeps its own. A copy that is only moved has the table too, and so has a second mirror
/// image, which turns as the original does.
#[test]
fn a_mirrored_part_gets_a_message_and_no_table() {
    let (mut s, _, body) = inserted("mirrored", &laminate([0.0, 45.0, -45.0, 90.0]));
    let mirror = |of: &str, origin: [f64; 3], normal: [f64; 3]| json!({"bodies": [of], "plane": {"origin": origin, "normal": normal}});
    let image = added(&mut s, "solid.mirror", mirror(&body, [50.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    let both = run(&mut s, "inspect.layups", json!({}));
    let part = &both["parts"][0];
    assert_eq!((&part["bodies"], angles(part)), (&json!([body]), vec![0.0, 45.0, -45.0, 90.0]), "{both}");
    assert_eq!(finding_kinds(part), ["mirrored_part"]);
    assert!(part["findings"][0]["detail"].as_str().unwrap().contains(&image), "{part}");
    let alone = run(&mut s, "inspect.layups", json!({"body": image}));
    let part = &alone["parts"][0];
    assert_eq!((&part["tables"], &part["bodies"], finding_kinds(part)), (&json!([]), &json!([image]), vec!["mirrored_part"]));
    let twice = added(&mut s, "solid.mirror", mirror(&image, [0.0, 50.0, 0.0], [0.0, 1.0, 0.0]));
    let moved = added(&mut s, "solid.move", json!({"bodies": [body], "translate": [0.0, 0.0, 30.0], "copy": true}));
    for copy in [twice, moved] {
        let alone = run(&mut s, "inspect.layups", json!({"body": copy}));
        assert_eq!((angles(&alone["parts"][0]), finding_kinds(&alone["parts"][0])), (vec![0.0, 45.0, -45.0, 90.0], vec![]), "{copy}");
    }
}

/// The list is made from the file's text in the design, so it is there after saving and opening,
/// and the design holds no word of it but that text. `doc.open` of the STEP file lists it too.
#[test]
fn the_list_is_there_after_saving_and_opening() {
    let entities = laminate([0.0, 45.0, -45.0, 90.0]);
    let (dir, path) = washer_file("saved", &entities);
    let mut s = crate::session();
    let opened = run(&mut s, "doc.open", json!({"path": path, "reuse_import": false}));
    assert_eq!(angles(&opened["file_layups"]["parts"][0]), [0.0, 45.0, -45.0, 90.0]);
    let listed = run(&mut s, "inspect.layups", json!({}));
    let mut doc = serde_json::to_value(&s.doc).unwrap();
    for f in doc["features"].as_array_mut().unwrap() {
        f.as_object_mut().unwrap().retain(|_, v| !v.to_string().contains("ISO-10303-21"));
    }
    assert!(!doc.to_string().contains("rosette") && !doc.to_string().contains("layup"));
    let saved = dir.join("washer.sc").to_string_lossy().to_string();
    run(&mut s, "file.save", json!({"path": saved}));
    let mut again = crate::session();
    run(&mut again, "doc.open", json!({"path": saved}));
    assert_eq!(run(&mut again, "inspect.layups", json!({})), listed);
    let _ = std::fs::remove_dir_all(dir);
}

/// A file without a layup adds nothing to the import's reply, and the list of a design without one
/// is empty. A body the design does not have is refused.
#[test]
fn a_design_without_a_layup_has_an_empty_list() {
    let (mut s, reply, body) = inserted("plain", "");
    assert!(reply.get("file_layups").is_none());
    assert_eq!(run(&mut s, "inspect.layups", json!({})), json!({"parts": []}));
    assert_eq!(run(&mut s, "inspect.layups", json!({"body": body})), json!({"parts": []}));
    assert!(s.execute("inspect.layups", &json!({"body": "no such body"})).unwrap_err().to_string().contains("no such body"));
    assert!(s.execute("inspect.layups", &json!({"body": 3})).is_err());
    assert_eq!(run(&mut crate::session(), "inspect.layups", json!({})), json!({"parts": []}));
}
