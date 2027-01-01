//! The engine's mesh messages in the interface language. The commands are run, so an English wording
//! that changes in the engine fails here instead of showing up untranslated.

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::{Document, FeatureKind, MeshData};
use solidcraft_ui_text::{Catalog, Locale, locales, scope};

use super::{ALONE, WITHIN, own_words};
use crate::i18n::{LocaleNames, install, tr_diagnostic, tr_engine_error};

type Facet = [[f64; 3]; 3];

const HINT: &str = "„Netz zuerst reparieren“ (unter „Optionen“) schließt dieses Netz, füllt seine Löcher und entfernt doppelte Dreiecke: einschalten und erneut umwandeln";

/// The twelve facets of the box from `lo` to `hi`, outward: bottom, top, then the four sides.
fn box_facets(lo: [f64; 3], hi: [f64; 3]) -> Vec<Facet> {
    let at = |x: usize, y: usize, z: usize| [[lo[0], hi[0]][x], [lo[1], hi[1]][y], [lo[2], hi[2]][z]];
    let [a, b, c, d] = [at(0, 0, 0), at(1, 0, 0), at(1, 1, 0), at(0, 1, 0)];
    let [e, f, g, h] = [at(0, 0, 1), at(1, 0, 1), at(1, 1, 1), at(0, 1, 1)];
    let sides = [[a, d, c, b], [e, f, g, h], [a, b, f, e], [b, c, g, f], [c, d, h, g], [d, a, e, h]];
    sides.iter().flat_map(|[p, q, r, s]| [[*p, *q, *r], [*p, *r, *s]]).collect()
}

/// A 4 x 4 mm sheet in 32 facets, its inner corners at uneven heights: some can go, most cannot.
fn bumpy_sheet() -> Vec<Facet> {
    let at = |x: u32, y: u32| {
        let inside = (1..4).contains(&x) && (1..4).contains(&y);
        [f64::from(x), f64::from(y), if inside { f64::from((x * 5 + y * 3) % 7) * 0.4 } else { 0.0 }]
    };
    let squares = (0..16).map(|k| (k % 4, k / 4));
    squares
        .flat_map(|(x, y)| {
            let [a, b, c, d] = [at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1)];
            [[a, b, c], [a, c, d]]
        })
        .collect()
}

/// A design whose one body, the mesh `name`, is made of `facets`.
fn mesh_design(name: &str, facets: &[Facet]) -> Session {
    let mut corners: Vec<[f64; 3]> = Vec::new();
    let mut triangles = Vec::new();
    for corner in facets.iter().flatten() {
        let at = corners.iter().position(|c| c == corner).unwrap_or_else(|| {
            corners.push(*corner);
            corners.len() - 1
        });
        triangles.push(u32::try_from(at).unwrap());
    }
    let mesh = MeshData {
        name: name.into(),
        positions: corners.into_iter().flatten().collect(),
        triangles: triangles.into(),
        color: None,
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
    };
    let mut doc = Document::default();
    doc.add_feature(FeatureKind::MeshImport { file: "mesh.stl".into(), meshes: vec![mesh] }, Some("Imported mesh")).unwrap();
    solidcraft_engine_app::session_new(doc)
}

fn refused(s: &mut Session, command: &str, params: Value) -> String {
    match s.execute(command, &params) {
        Ok(reply) => panic!("{command} {params} was not refused: {reply}"),
        Err(error) => error.to_string(),
    }
}

/// `english` as a command's error, a timeline error and a dialog's refusal show it in German, and
/// unchanged in English.
#[track_caller]
fn assert_german(english: &str, german: &str) {
    {
        let _scope = scope("de");
        assert_eq!(tr_engine_error(english), german, "{english}");
        let plain = english.strip_prefix("invalid parameters for `").and_then(|rest| rest.split_once("`: ")).map_or(english, |(_, text)| text);
        assert_eq!(tr_diagnostic(plain), german, "{english}");
    }
    for language in ["en", "en-GB"] {
        assert_eq!(Locale::for_language(language).diagnostic(english), english, "{language}");
    }
}

#[test]
fn convert_mesh_says_what_it_needs_in_the_interface_language() {
    install();
    let cube = box_facets([0.; 3], [10.; 3]);
    let mut s = mesh_design("Mesh", &cube);
    s.execute("solid.box", &json!({"corner": [50, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Block"})).unwrap();
    s.selection.clear();
    assert_german(&refused(&mut s, "mesh.convert", json!({})), "Einen Netzkörper auswählen");
    s.selection = ["Mesh", "Block"].map(|name| solidcraft_engine::Sel::Body { name: name.into() }).to_vec();
    assert_german(&refused(&mut s, "mesh.convert", json!({})), "Nur einen Netzkörper auswählen");
    let solid = refused(&mut s, "mesh.convert", json!({"body": "Block"}));
    assert_german(&solid, "„Block“ ist bereits ein Volumenkörper, es gibt nichts umzuwandeln");
    let solid = refused(&mut s, "mesh.reduce", json!({"body": "Block", "percentage": 50}));
    assert_german(&solid, "„Block“ ist ein Volumenkörper, kein Netzkörper");
}

#[test]
fn a_mesh_convert_mesh_refuses_is_described_in_the_interface_language() {
    install();
    let cube = box_facets([0.; 3], [10.; 3]);
    let open: Vec<Facet> = cube.iter().enumerate().filter(|(k, _)| !matches!(k, 2 | 3)).map(|(_, f)| *f).collect();
    let doubled: Vec<Facet> = cube.iter().chain([&cube[4]]).copied().collect();
    let overlapping: Vec<Facet> = cube.iter().copied().chain(box_facets([0.; 3], [5., 5., 10.])).collect();
    let sheet = [[[0., 0., 0.], [10., 0., 0.], [10., 10., 0.]], [[0., 0., 0.], [10., 10., 0.], [0., 10., 0.]]];
    let must = "Das Netz muss geschlossen und einheitlich ausgerichtet sein, mit zwei Dreiecken an jeder Kante. Gefunden:";
    let flipped = "Kanten mit entgegengesetzt ausgerichteten Dreiecken. Die erste fehlerhafte Kante verläuft von";
    let one_facet =
        "Das Netz ist nicht geschlossen: An 4 Kanten liegt nur ein Dreieck (Löcher oder Stellen, an denen ein Dreieck mitten auf eine Kante trifft)";
    let cases: [(&str, &[Facet], &str, String); 7] = [
        (
            "standard",
            &open,
            "an open box",
            format!("{must} 4 offene Kanten, 0 Kanten mit mehr als zwei Dreiecken, 0 {flipped} [10.0, 0.0, 10.0] bis [0.0, 0.0, 10.0]. {HINT}"),
        ),
        ("reconstruct", &open, "an open box", format!("{one_facet}. {HINT}")),
        // The repair cannot close a lone sheet, so there is no hint and the refusal ends itself.
        (
            "standard",
            &sheet,
            "a sheet",
            format!("{must} 4 offene Kanten, 0 Kanten mit mehr als zwei Dreiecken, 0 {flipped} [0.0, 0.0, 0.0] bis [10.0, 0.0, 0.0]."),
        ),
        ("reconstruct", &sheet, "a sheet", one_facet.into()),
        (
            "standard",
            &doubled,
            "a facet given twice",
            format!("{must} 0 offene Kanten, 3 Kanten mit mehr als zwei Dreiecken, 0 {flipped} [0.0, 0.0, 0.0] bis [10.0, 0.0, 0.0]. {HINT}"),
        ),
        (
            "reconstruct",
            &doubled,
            "a facet given twice",
            format!("Das Netz ist fehlerhaft: An einer Kante sind zwei Dreiecke entgegengesetzt ausgerichtet. {HINT}"),
        ),
        (
            "reconstruct",
            &overlapping,
            "two boxes over one edge",
            format!("Das Netz ist fehlerhaft: Dreiecke an einer gemeinsamen Kante überlappen sich. {HINT}"),
        ),
    ];
    for (method, facets, what, german) in cases {
        let mut s = mesh_design("Mesh", facets);
        let english = refused(&mut s, "mesh.convert", json!({"body": "Mesh", "method": method}));
        println!("{what}, {method}: {english}");
        assert_german(&english, &german);
    }
}

#[test]
fn face_groups_a_mesh_cannot_have_are_described_in_the_interface_language() {
    install();
    let mut s = mesh_design("Mesh", &box_facets([0.; 3], [10.; 3]));
    let mut wants = |runs: Value, becomes: &str| {
        let groups = json!({"edits": [{"triangles": runs, "as": becomes}]});
        refused(&mut s, "mesh.convert", json!({"body": "Mesh", "method": "reconstruct", "groups": groups}))
    };
    let pieces = wants(json!([[0, 3]]), "fit");
    assert_german(&pieces, "Die gewählten Dreiecke sind 2 Stücke ohne gemeinsame Kante. Eine Fläche braucht ein zusammenhängendes Stück.");
    // The bottom and a side of the cube, over their edge.
    let german = |english: &str| {
        let _scope = scope("de");
        tr_engine_error(english)
    };
    let over = wants(json!([[0, 1], [4, 5]]), "plane");
    println!("{over}");
    let over = german(&over);
    println!("{over}");
    let said = over.strip_prefix(
        "Die gewählten Dreiecke liegen nicht innerhalb von 0.0500 mm auf einer gemeinsamen Fläche (Ebene). Am nächsten kommt: Ebene, Abweichung bis ",
    );
    assert!(said.is_some_and(|rest| rest.ends_with(" mm. Die schärfste Kante zwischen ihnen knickt um 90.0° ab.")), "{over}");
    let round = wants(json!([[0, 1], [4, 5]]), "fit");
    println!("{round}");
    let round = german(&round);
    assert!(round.contains("(Ebene, Zylinder, Kegel, Kugel oder Torus)") && round.contains("90.0° ab."), "{round}");
    let across = "the chosen triangles are not on one plane: their corners are within 0.0500 mm of a cone, but they do not lie along it (the sharpest edge between them turns by 80.0°)";
    assert!(german(across).starts_with("Die gewählten Dreiecke liegen nicht auf einer gemeinsamen Fläche (Ebene)."), "{}", german(across));
    assert_german(
        solidcraft_engine::doc::mesh_reconstruct::MESH_CHANGED,
        "Das Netz hat sich geändert, seit seine Flächengruppen bearbeitet wurden. Die Nummern der Dreiecke meinen jetzt andere. Die Umwandlung bearbeiten und die Dreiecke neu gruppieren oder die Gruppen zurücksetzen.",
    );
}

#[test]
fn reduce_mesh_says_why_it_stops_in_the_interface_language() {
    install();
    let mut s = mesh_design("Mesh", &box_facets([0.; 3], [10.; 3]));
    for (params, german) in [
        (json!({"body": "Mesh", "triangle_count": 0}), "Die Dreiecksanzahl muss eine ganze Zahl größer als 0 sein"),
        (json!({"body": "Mesh", "percentage": 100}), "Der Prozentsatz muss größer als 0 und kleiner als 100 sein"),
        (json!({"body": "Mesh", "triangle_count": 500}), "Das Ziel (500 Dreiecke) muss kleiner sein als die ursprüngliche Anzahl (12 Dreiecke)"),
        (
            json!({"body": "Mesh", "triangle_count": 4}),
            "Es ließ sich kein Dreieck entfernen, ohne die Form oder den Aufbau des Netzes zu beschädigen",
        ),
    ] {
        assert_german(&refused(&mut s, "mesh.reduce", params), german);
    }
    // One facet of no area beside the sheet is dropped, and the uneven middle keeps the rest above two.
    for (extra, cleaned) in [(None, ""), (Some([[20., 0., 0.], [21., 0., 0.], [22., 0., 0.]]), "Dreiecke ohne Fläche aus der Kopie entfernt: 1. ")] {
        let facets: Vec<Facet> = bumpy_sheet().into_iter().chain(extra).collect();
        let mut s = mesh_design("Mesh", &facets);
        let reply = s.execute("mesh.reduce", &json!({"body": "Mesh", "triangle_count": 1})).unwrap();
        let achieved = reply["achieved_triangles"].as_u64().unwrap();
        let german =
            format!("{cleaned}Das Vereinfachen endete bei {achieved} Dreiecken, gewünscht waren 1. Mehr lassen Form und Aufbau des Netzes nicht zu.");
        assert_german(reply["warning"].as_str().unwrap(), &german);
    }
}

#[test]
fn reduce_mesh_counts_the_edges_at_fault_in_the_interface_language() {
    install();
    // Two boxes that share an edge, and a band closed with half a turn, which has no outer side: the
    // app turns the facets of any other mesh the same way round when it reads them.
    let boxes: Vec<Facet> = box_facets([0.; 3], [10.; 3]).into_iter().chain(box_facets([10., 10., 0.], [20., 20., 10.])).collect();
    let post = |k: usize| [([30., 0., 0.], [30., 0., 10.]), ([50., 0., 0.], [50., 0., 10.]), ([40., 20., 0.], [40., 20., 10.])][k];
    let sides = [(post(0), post(1)), (post(1), post(2)), (post(2), (post(0).1, post(0).0))];
    let band: Vec<Facet> = sides.iter().flat_map(|((a, b), (c, d))| [[*a, *c, *d], [*a, *d, *b]]).collect();
    let both: Vec<Facet> = band.iter().chain(&boxes).copied().collect();
    let (many, opposite) = ("Kanten mit mehr als zwei Dreiecken: 1.", "Kanten mit entgegengesetzt ausgerichteten Dreiecken: 1.");
    for (facets, counts) in [(boxes, many.to_string()), (band, opposite.to_string()), (both, format!("{many} {opposite}"))] {
        let mut s = mesh_design("Mesh", &facets);
        let english = refused(&mut s, "mesh.reduce", json!({"body": "Mesh", "percentage": 50}));
        println!("{english}");
        let (_, ends) = english.split_once(" from ").unwrap();
        let (start, end) = ends.trim_end_matches(" mm").split_once(" to ").unwrap();
        assert_german(&english, &format!("Das Netz lässt sich nicht vereinfachen. {counts} Die erste verläuft von {start} bis {end} mm."));
    }
}

/// A cut or an intersect that meets a mesh body names it, whatever it is called.
#[test]
fn a_cut_that_meets_a_mesh_names_convert_mesh_in_the_interface_language() {
    install();
    for name in ["Mesh", "Teil 1: \"links\" is a mesh body, and", "triangle_count must be a positive integer"] {
        for (operation, need) in [("cut", "Zum Ausschneiden"), ("intersect", "Für eine Schnittmenge")] {
            let mut s = mesh_design(name, &box_facets([0.; 3], [10.; 3]));
            let tool = json!({"corner": [2, 2, 2], "length": 3, "width": 3, "height": 20, "operation": operation});
            let german = format!("„{name}“ ist ein Netzkörper. {need} wird ein Volumenkörper gebraucht: zuerst „Netz umwandeln“ verwenden");
            assert_german(&refused(&mut s, "solid.box", tool), &german);
        }
    }
    // With a solid elsewhere the mesh is left alone, and the warning says so after its own words.
    let mut s = mesh_design("Mesh", &box_facets([0.; 3], [10.; 3]));
    s.execute("solid.box", &json!({"corner": [50, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Block"})).unwrap();
    s.execute("sketch.create", &json!({"plane": "XY", "name": "Cut"})).unwrap();
    s.execute("sketch.rectangle.two_point", &json!({"p0": [2, 2], "p1": [8, 8]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    let reply = s.execute("solid.extrude", &json!({"sketch": "Cut", "distance": "5 mm", "operation": "cut"})).unwrap();
    let english = reply["warning"].as_str().unwrap();
    let (own, _) = english.split_once("it comes near a mesh").unwrap();
    let german = "Ein Netz in der Nähe bleibt unverändert: „Mesh“ ist ein Netzkörper. Zum Ausschneiden wird ein Volumenkörper gebraucht: zuerst „Netz umwandeln“ verwenden";
    assert_german(english, &format!("{own}{german}"));
}

/// The rest, which take a damaged or an older design to reach. The engine's tests hold the English
/// of the three warnings (`a_conversion_without_the_repair_also_says_what_became_of_overlapping_parts`).
#[test]
fn the_messages_of_rarer_meshes_are_in_the_interface_language() {
    install();
    let without = "The repaired mesh still had open edges, so the mesh was converted as it is, without the repair.";
    let kept = "Parts of the mesh may overlap, so the body's volume may be too high. The body is kept as an older version made it; a new Convert Mesh tries to unite the parts.";
    let left = "Parts of the mesh may still overlap and couldn't be united, so the body's volume may be too high.";
    let ohne = "Das reparierte Netz hatte noch offene Kanten. Deshalb wurde das Netz ohne die Reparatur umgewandelt.";
    let bleibt = "Teile des Netzes überlappen sich möglicherweise. Das Volumen des Körpers kann deshalb zu hoch sein. Der Körper bleibt so, wie ihn eine ältere Version erzeugt hat. Ein neues „Netz umwandeln“ versucht, die Teile zu vereinen.";
    let noch =
        "Teile des Netzes überlappen sich möglicherweise noch und ließen sich nicht vereinen. Das Volumen des Körpers kann deshalb zu hoch sein.";
    for (english, german) in [
        (without.to_string(), ohne.to_string()),
        (kept.to_string(), bleibt.to_string()),
        (left.to_string(), noch.to_string()),
        (format!("{without} {kept}"), format!("{ohne} {bleibt}")),
        (format!("{without} {left}"), format!("{ohne} {noch}")),
        ("`A` is already a surface body: there is nothing to convert".into(), "„A“ ist bereits ein Flächenkörper, es gibt nichts umzuwandeln".into()),
        ("`A` is a surface body, not a mesh body".into(), "„A“ ist ein Flächenkörper, kein Netzkörper".into()),
        ("activate component 'Halter' first".into(), "Zuerst die Komponente „Halter“ aktivieren".into()),
        ("activate the mesh body's component before converting it".into(), "Vor dem Umwandeln die Komponente des Netzkörpers aktivieren".into()),
        ("activate the mesh body's component before reducing it".into(), "Vor dem Vereinfachen die Komponente des Netzkörpers aktivieren".into()),
        (
            "invalid input: the mesh is not manifold (an edge's facets do not pair)".into(),
            "Das Netz ist fehlerhaft: An einer Kante passen die Dreiecke nicht paarweise zusammen".into(),
        ),
        (
            "invalid input: the mesh's bodies cannot be turned outward (facets touching along an edge overlap)".into(),
            "Innen und außen lassen sich beim Netz nicht unterscheiden: Dreiecke an einer gemeinsamen Kante überlappen sich".into(),
        ),
    ] {
        assert_german(&english, &german);
    }
}

/// A name that reads like one of these messages keeps its words, and other texts stay as they are.
#[test]
fn names_and_other_texts_keep_their_words() {
    install();
    let hint = "the mesh is not closed: 4 edges have one facet (holes, or T-junctions where facets meet mid-edge); Repair mesh first (under Options) closes this mesh, filling its holes and dropping repeated facets: turn it on and convert again";
    for name in ["triangle_count must be a positive integer", "`A` is a solid body, not a mesh body", hint] {
        assert_german(&format!("`{name}` is a solid body, not a mesh body"), &format!("„{name}“ ist ein Volumenkörper, kein Netzkörper"));
        for (verb, need) in [("a cut", "Zum Ausschneiden"), ("an intersect", "Für eine Schnittmenge")] {
            assert_german(
                &format!("{name} is a mesh body, and {verb} needs a solid: use Convert Mesh to make it a solid first"),
                &format!("„{name}“ ist ein Netzkörper. {need} wird ein Volumenkörper gebraucht: zuerst „Netz umwandeln“ verwenden"),
            );
        }
    }
    assert_german(
        "`A` is a solid body, not a mesh body` is a solid body, not a mesh body",
        "„A` is a solid body, not a mesh body“ ist ein Volumenkörper, kein Netzkörper",
    );
    assert_german("activate component 'Bob's first' first", "Zuerst die Komponente „Bob's first“ aktivieren");
    for text in [
        "select a mesh body or a solid",
        "Part: select a mesh body",
        "activate component 'Halter' (or the design's top level) first: the sections are sketched in the active component",
        "the mesh is not closed: many edges have one facet (holes, or T-junctions where facets meet mid-edge)",
        "target 5 mm must be less than the original 12 triangles",
        "the mesh can't be reduced: 1 edge is missing; it runs from (0, 0, 0) to (1, 0, 0) mm",
        "the mesh can't be reduced: 1 edge belongs to more than two triangles; it runs from here to (1, 0, 0) mm",
        "mesh conversion: another reason",
        "",
    ] {
        assert_german(text, text);
    }
}

/// A body and a component are named as the browser names them: a default name in the interface
/// language, and a right-to-left name in the order egui draws (`LocaleNames::given_name`).
#[test]
fn names_are_shown_as_the_browser_shows_them() {
    install();
    let hebrew = "מכסה עליון";
    let drawn = solidcraft_ui_text::bidi::visual(hebrew);
    assert_ne!(drawn, hebrew, "the words change places");
    for language in ["de", "he", "ar"] {
        let locale = Locale::for_language(language);
        for name in ["Body1", hebrew] {
            let shown = locale.given_name(name);
            for (english, id, value) in [
                (format!("`{name}` is a solid body, not a mesh body"), "diagnostic.mesh_is_solid", "body"),
                (
                    format!("{name} is a mesh body, and a cut needs a solid: use Convert Mesh to make it a solid first"),
                    "diagnostic.mesh_cut_needs_solid",
                    "body",
                ),
                (format!("activate component '{name}' first"), "diagnostic.mesh_activate_component", "component"),
            ] {
                assert_eq!(locale.diagnostic(&english), locale.format(id, &[(value, &shown)]), "{language}");
            }
        }
        assert_eq!(locale.given_name(hebrew), drawn, "{language}");
    }
    assert_german("`Body1` is a solid body, not a mesh body", "„Körper 1“ ist ein Volumenkörper, kein Netzkörper");
}

/// Every language of the app shows each message, the right-to-left ones too, with the values in it.
#[test]
fn every_message_is_found_and_shown_in_every_language() {
    install();
    let english = Locale::for_language("en");
    let values = [("body", "Mesh"), ("component", "Halter"), ("start", "[1.5, 0.0, 0.0]"), ("end", "[0.0, 2.5, 0.0]")]
        .into_iter()
        .chain(["open", "crowded", "flipped", "target", "original", "achieved", "count"].map(|name| (name, "37")))
        .chain([("tolerance", "0.0500"), ("distance", "1.2500"), ("angle", "30.0")]);
    let values: Vec<_> = values.collect();
    let with_kinds = |kind, kinds| [&values[..], &[("kind", kind), ("kinds", kinds)]].concat();
    let in_english = with_kinds("torus", "plane, cylinder, cone, sphere or torus");
    for catalog in locales().iter().filter(|catalog| !catalog.id.starts_with("en")) {
        let (language, locale) = (catalog.id, Locale::new(catalog));
        let values = with_kinds(locale.text("ui.kernel_kind_torus"), locale.text("diagnostic.mesh_groups_kinds"));
        // The hint is checked below, with a refusal in it.
        for id in ALONE.iter().chain(WITHIN).filter(|id| **id != "diagnostic.mesh_repair_first") {
            // A new message waits for the languages a change need not bring, and shows in English there.
            let required = ["ar", "de", "he", "ja", "ko", "vi", "zh"].contains(&language);
            if !required && id.starts_with("diagnostic.mesh_groups_") && own_words(locale, id).is_none() {
                continue;
            }
            let (said, expected) = (english.format(id, &in_english), locale.format(id, &values));
            assert_ne!(said, expected, "{language} has no {id}");
            assert_eq!(locale.diagnostic(&said), expected, "{language} {id}");
        }
        let refusal = "invalid input: the mesh is not closed: 37 edges have one facet (holes, or T-junctions where facets meet mid-edge)";
        let hint = english.format("diagnostic.mesh_repair_first", &[("message", refusal)]);
        let refusal = locale.format("diagnostic.mesh_not_closed", &values);
        assert_eq!(locale.diagnostic(&hint), locale.format("diagnostic.mesh_repair_first", &[("message", &refusal)]), "{language}");
        for (id, edges) in [
            ("diagnostic.mesh_reduce_crowded", "37 edges belong to more than two triangles"),
            ("diagnostic.mesh_reduce_flipped", "37 edges join two triangles that face opposite ways"),
            (
                "diagnostic.mesh_reduce_crowded_flipped",
                "37 edges belong to more than two triangles and 37 edges join two triangles that face opposite ways",
            ),
        ] {
            let said = format!("the mesh can't be reduced: {edges}; the first runs from [1.5, 0.0, 0.0] to [0.0, 2.5, 0.0] mm");
            assert_eq!(locale.diagnostic(&said), locale.format(id, &values), "{language} {id}");
            assert!(locale.diagnostic(&said).contains("[1.5, 0.0, 0.0]"), "{language} {id}");
        }
    }
    // A language without these texts keeps the engine's words, all of them.
    let said = "the mesh can't be reduced: 1 edge belongs to more than two triangles; it runs from (0, 0, 0) to (1, 0, 0) mm";
    static NOT_TRANSLATED: Catalog = Catalog::new("xx", "No texts", "{}");
    assert_eq!(Locale::new(&NOT_TRANSLATED).diagnostic(said), said);
}

/// The status line of a refused command and the timeline's note of a step, as the app shows them.
#[test]
fn the_app_shows_a_mesh_refusal_in_its_language() {
    let mut h = crate::scenario::Harness::new();
    h.app.session = mesh_design("Mesh", &box_facets([0.; 3], [10.; 3]));
    h.app.preferences.language = "de".into();
    h.app.run("solid.box", json!({"corner": [50, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Block"})).unwrap();
    let said = h.app.run("mesh.convert", json!({"body": "Block"})).unwrap_err();
    assert!(said.contains("`Block` is already a solid body"), "a caller still reads the engine's words: {said}");
    let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    assert_eq!(status, "Netz umwandeln: „Block“ ist bereits ein Volumenkörper, es gibt nichts umzuwandeln");

    let _scope = scope("de");
    let warning = "mesh reduction removed 2 zero-area triangle(s) from the copy";
    let tip = crate::timeline::status_tip("Reduce", "MeshReduce", None, Some(warning)).plain();
    assert!(tip.contains("Dreiecke ohne Fläche aus der Kopie entfernt: 2"), "{tip}");
}
