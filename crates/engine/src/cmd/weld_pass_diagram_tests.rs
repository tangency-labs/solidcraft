use super::*;
use solidcraft_derive::json;
use solidcraft_doc::weld::WeldRecord;

fn run(s: &mut Session, command: &str, p: Value) -> Value {
    s.execute(command, &p).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    s.execute(CMD, &p).unwrap_err().to_string()
}

/// Two plates `t` thick (a parameter), `gap` mm apart on a strip, the right one bevelled 35°: the
/// session, and weld.create's parameters for the weld in their groove laid in `passes`.
fn plates(t: f64, gap: f64, passes: Value) -> (Session, Value) {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "t", "expression": format!("{t}"), "unit": "mm"}));
    let plate = |name: &str, x: f64, length: f64| json!({"length": length, "width": 60, "height": "t", "corner": [x, 0, 0], "operation": "new", "body_name": name});
    run(&mut s, "solid.box", plate("Left", -80.0, 80.0));
    run(&mut s, "solid.box", plate("Right", gap, 100.0));
    let strip = json!({"length": 40.0 + gap, "width": 60, "height": 9, "corner": [-20, 0, -9], "operation": "new", "body_name": "Strip"});
    run(&mut s, "solid.box", strip);
    // the bevel, whatever the thickness: from the root's edge at 35 degrees, 80 up (the front
    // plane's sketch y runs down)
    let top = gap + 80.0 * TAN_35;
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Wedge"}));
    run(&mut s, "sketch.line", json!({"points": [[gap, 0], [top, -80], [gap, -80]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Wedge", "distance": 200, "symmetric": true, "operation": "cut", "targets": ["Right"]}));
    let half = t / 2.0;
    let groove = [pick(&s, "Left", [0.0, 30.0, half]), pick(&s, "Right", [gap + half * TAN_35, 30.0, half])];
    let weld = json!({
        "weld_type": "butt", "groove": "bevel", "face": "flat", "process": "135", "position": "PA",
        "passes_shown": true, "passes": passes, "picks": {"groove": groove},
    });
    (s, weld)
}

const TAN_35: f64 = 0.700_207_538_209_709_8;

fn pick(s: &Session, name: &str, p: [f64; 3]) -> Value {
    let (_, index) = s.world_state().unwrap().body(name).unwrap().body.nearest_face(p.into()).unwrap();
    json!({"body": name, "index": index, "face": p})
}

/// A weld saved on the strip across a 7 mm gap, as designs made before the root on a backing strip
/// was taken off weld.create have it: they open and draw as they were.
fn bevel(t: f64, passes: Value) -> (Session, u64) {
    let (mut s, mut weld) = plates(t, 7.0, passes);
    weld["root"] = json!("backing_permanent");
    weld["picks"]["backing"] = json!([pick(&s, "Strip", [3.5, 30.0, 0.0])]);
    let settings = crate::cmd::weld::settings_of(&s, &weld).unwrap();
    let id = s.doc_mut().allocate_id().unwrap();
    s.doc_mut().welds.push(WeldRecord {
        id,
        number: 1,
        label: None,
        settings,
        symbol: None,
        symbol_place: None,
        suppressed: false,
        symbol_deleted: false,
    });
    (s, id)
}

/// A weld made now, across the widest gap weld.create takes for a single bevel.
fn bevel_made(t: f64, passes: Value) -> (Session, u64) {
    let (mut s, weld) = plates(t, 4.0, passes);
    run(&mut s, "weld.create", weld);
    let id = s.doc.welds[0].id;
    (s, id)
}

fn passes_in(layout: &[u32]) -> u32 {
    layout.iter().sum()
}

/// Layers about 5 mm high: one pass up to the fourth, two up to the ninth, three over it.
fn layout_for(t: f64) -> Vec<u32> {
    (1..=(t / 5.0).round() as u32)
        .map(|layer| {
            if layer <= 4 {
                1
            } else if layer <= 9 {
                2
            } else {
                3
            }
        })
        .collect()
}

fn section_of(s: &Session) -> GrooveSection {
    let state = s.world_state().unwrap();
    let parts: Vec<_> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    groove_section(&s.doc.welds[0].settings, &parts, None).unwrap()
}

/// The layout asked for is drawn pass by pass, root first, from 19 to 60 mm plate: each number once,
/// inside its own pass's region and no other's, by exact region booleans.
#[test]
fn every_pass_is_numbered_inside_itself_in_the_order_welded() {
    let mut told = Vec::new();
    for t in [19.0, 22.0, 25.0, 28.0, 32.0, 36.0, 40.0, 45.0, 50.0, 60.0] {
        let layout = layout_for(t);
        let (mut s, id) = bevel(t, json!(layout));
        let reply = run(&mut s, CMD, json!({"id": id}));
        assert_eq!((&reply["layout"], &reply["layout_from"], &reply["thickness_mm"]), (&json!(layout), &json!("saved"), &json!([t, t])), "{reply}");
        let layers = layout.iter().enumerate().flat_map(|(j, &m)| std::iter::repeat_n(j + 1, m as usize));
        let passes: Vec<Value> = layers.enumerate().map(|(k, layer)| json!({"number": k + 1, "layer": layer})).collect();
        assert_eq!(reply["passes"], json!(passes));
        let section = section_of(&s);
        let sum: f64 = section.passes.iter().flat_map(|p| &p.regions).map(|r| r.area()).sum();
        let whole: f64 = section.weld.iter().map(|r| r.area()).sum();
        assert!((sum - whole).abs() <= 1e-6 * whole, "t {t}: the passes add up to {sum} of {whole}");
        let (scene, _) = picture(&section, [0x2F, 0x6F, 0xBF]).unwrap();
        // where the drawing went on the page: the weld's lower left corner, from its light fill
        let place = |regions: &[Region2]| regions.iter().map(|r| r.bounds()).fold(Aabb2::default(), |a, b| a.union(&b));
        let root = scene.groups.iter().find(|g| g.object == Mark::LightLayers as u64).unwrap();
        let [Item::Fill { region }, ..] = root.items.as_slice() else { panic!("no root pass") };
        let onto = Rigid2::shifted(place(std::slice::from_ref(region)).min - place(&section.passes[0].regions).min);
        let lettering = scene.groups.iter().find(|g| g.object == Mark::Lettering as u64).unwrap();
        let runs: Vec<&TextRun> = lettering.items.iter().filter_map(|i| if let Item::Text(run) = i { Some(run) } else { None }).collect();
        assert_eq!(runs.len(), section.passes.len() + 1, "t {t}: a number a pass and the caption");
        for pass in &section.passes {
            let run = runs.iter().find(|run| run.text == pass.number.to_string()).unwrap();
            let glyphs = glyphs_of(run, &scene.fonts);
            let own: Vec<Region2> = pass.regions.iter().map(|r| onto.region(r)).collect();
            let out = solidcraft_kernel::planar_regions_boolean(&[glyphs], &own, solidcraft_kernel::BoolOp::Cut, 1e-7).unwrap();
            assert!(out.is_empty(), "t {t}: number {} leaves its pass", pass.number);
        }
        told.push(passes_in(&layout));
    }
    assert_eq!((told[0], told[9]), (4, 23));
}

/// The box round a run's figures on the page: from its origin, as wide as its glyphs, as high as
/// its capitals.
fn glyphs_of(run: &TextRun, fonts: &[Font]) -> Region2 {
    let font = fonts.iter().find(|f| f.id == run.font).unwrap();
    let mut all = Aabb2::default();
    for placed in &run.glyphs {
        for ring in &font.glyphs[&placed.id].outline {
            for seg in &ring.segs {
                let b = seg.bounds();
                all.add(run.origin + Vec2::new(placed.x, placed.rise) + b.min * run.scale);
                all.add(run.origin + Vec2::new(placed.x, placed.rise) + b.max * run.scale);
            }
        }
    }
    let (lo, hi) = (all.min, all.max);
    Region2 { outer: cad_values::Loop2::polygon(&[lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]), holes: Vec::new() }
}

/// Passes too small for their numbers are numbered beside the drawing, each once.
#[test]
fn a_number_that_does_not_fit_its_pass_stands_beside_the_drawing() {
    let (mut s, id) = bevel(19.0, json!([1, 2, 4, 6, 8, 8, 8, 8]));
    let reply = run(&mut s, CMD, json!({"id": id}));
    assert_eq!(reply["passes"].as_array().unwrap().len(), 45);
    let (scene, _) = picture(&section_of(&s), [0x2F, 0x6F, 0xBF]).unwrap();
    let mut numbers: Vec<usize> =
        scene.groups.iter().flat_map(|g| &g.items).filter_map(|i| if let Item::Text(run) = i { run.text.parse().ok() } else { None }).collect();
    numbers.sort_unstable();
    assert_eq!(numbers, (1..=45).collect::<Vec<_>>());
    let page = Aabb2 { min: Vec2::ZERO, max: scene.size_mm };
    for run in scene.groups.iter().flat_map(|g| &g.items).filter_map(|i| if let Item::Text(run) = i { Some(run) } else { None }) {
        assert!(page.contains(run.origin), "{} off the page", run.text);
    }
}

/// The picture follows the plates: thicker plates, a new picture, with nothing else changed by it.
#[test]
fn a_changed_thickness_is_drawn_at_the_next_export_and_the_design_stays_as_it_was() {
    let (mut s, id) = bevel_made(19.0, json!([1, 1, 1, 1]));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("w1.svg");
    let before = (s.is_dirty(), s.undo.len(), (*s.doc).clone());
    let reply = run(&mut s, CMD, json!({"id": id, "path": path}));
    assert!(reply.get("svg").is_none() && reply["path"] == json!(path), "{reply}");
    let first = std::fs::read_to_string(&path).unwrap();
    // a layout given is drawn and not saved
    let given = run(&mut s, CMD, json!({"id": id, "passes": [1, 2]}));
    assert_eq!((&given["layout_from"], given["passes"].as_array().unwrap().len()), (&json!("given"), 3));
    assert_eq!((s.is_dirty(), s.undo.len(), (*s.doc).clone()), before, "nothing changed");

    run(&mut s, "parameters.change", json!({"name": "t", "expression": "25"}));
    let reply = run(&mut s, CMD, json!({"id": id, "path": path}));
    assert_eq!(reply["thickness_mm"], json!([25.0, 25.0]), "{reply}");
    assert_ne!(std::fs::read_to_string(&path).unwrap(), first);
}

/// A model left behind the design (a sketch dragged live, say) is evaluated before it is drawn.
#[test]
fn a_model_behind_the_design_is_brought_up_to_it_before_it_is_drawn() {
    let (mut s, id) = bevel_made(19.0, json!([1, 1, 1, 1]));
    run(&mut s, "parameters.change", json!({"name": "t", "expression": "25"}));
    let thicker = s.doc.clone();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, CMD, json!({"id": id}))["thickness_mm"], json!([19.0, 19.0]));
    s.doc = thicker;
    s.model.results.iter_mut().for_each(|r| r.stale = true);
    assert_eq!(run(&mut s, CMD, json!({"id": id}))["thickness_mm"], json!([25.0, 25.0]));
}

/// Cancelled before the file is replaced, the file there stays; cancelled once it is written, the
/// reply still says it was.
#[test]
fn a_cancelled_picture_leaves_the_file_there_and_a_written_one_is_told() {
    use solidcraft_kernel::watch::{Watch, watching};
    struct CancelWhen<F>(F);
    impl<F: Fn() -> bool + Send + Sync> Watch for CancelWhen<F> {
        fn cancelled(&self) -> bool {
            (self.0)()
        }
        fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
    }
    let (mut s, id) = bevel_made(19.0, json!([1, 1]));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("w1.svg");
    std::fs::write(&path, b"the last picture").unwrap();
    let r = watching(std::sync::Arc::new(CancelWhen(|| true)), || s.execute(CMD, &json!({"id": id, "path": path})));
    assert!(r.is_err(), "{r:?}");
    assert_eq!(std::fs::read(&path).unwrap(), b"the last picture");
    std::fs::remove_file(&path).unwrap();
    let there = path.clone();
    let reply = watching(std::sync::Arc::new(CancelWhen(move || there.exists())), || s.execute(CMD, &json!({"id": id, "path": path})));
    assert_eq!(reply.unwrap()["path"], json!(path));
}

/// A weld no picture is drawn of is refused with the reason, and no file is written.
#[test]
fn a_weld_not_drawn_is_refused_with_the_reason_and_writes_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("w1.svg");
    let (mut s, id) = bevel_made(19.0, json!([1, 1]));
    type Edit = fn(&mut WeldRecord);
    let edits: [(&str, Edit); 5] = [
        ("prepared from both sides", |w| w.settings.groove = "x".into()),
        ("prepared from both sides", |w| w.settings.groove = "k".into()),
        ("made from both sides", |w| w.settings.both_sides = true),
        ("groove (butt) weld only", |w| w.settings.weld_type = "fillet".into()),
        ("suppressed", |w| w.suppressed = true),
    ];
    let kept = s.doc.welds[0].clone();
    for (why, edit) in edits {
        edit(&mut s.doc_mut().welds[0]);
        let told = refused(&mut s, json!({"id": id, "path": path}));
        assert!(told.contains(why) && told.contains("W1"), "{why}: {told}");
        s.doc_mut().welds[0] = kept.clone();
    }
    for (p, why) in [
        (json!({"id": id + 9, "path": path}), "no weld"),
        (json!({"id": id, "path": path, "passes": []}), "layout"),
        (json!({"id": id, "path": path, "passes": [1, 0]}), "layout"),
        (json!({"id": id, "path": path, "passes": [4_000_000_000_u32]}), "layout"),
        (json!({"id": id, "path": dir.path().join("w1.png")}), ".svg"),
        (json!({"id": id, "path": path, "colour": true}), "colour"),
    ] {
        let told = refused(&mut s, p);
        assert!(told.contains(why), "{why}: {told}");
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "a file was written");
}

/// Another program reads the picture at its real size, and on a black and white copy the numbers
/// and the lines between passes still stand on white.
#[test]
fn the_svg_is_one_to_one_and_reads_in_black_and_white() {
    let (mut s, id) = bevel(25.0, json!([1, 1, 1, 1, 2]));
    let reply = run(&mut s, CMD, json!({"id": id}));
    let svg = reply["svg"].as_str().unwrap();
    const DPI: f64 = 200.0;
    let options = resvg::usvg::Options { dpi: DPI as f32, ..Default::default() };
    let tree = resvg::usvg::Tree::from_str(svg, &options).unwrap();
    let across = f64::from(tree.size().width()) / DPI * 25.4;
    assert!((across - reply["size_mm"][0].as_f64().unwrap()).abs() < 1e-3, "{across} mm wide");
    let size = tree.size().to_int_size();
    let mut paper = resvg::tiny_skia::Pixmap::new(size.width(), size.height()).unwrap();
    paper.fill(resvg::tiny_skia::Color::WHITE);
    resvg::render(&tree, resvg::tiny_skia::Transform::default(), &mut paper.as_mut());
    // the weld's own two tints and the parts' grey fall on the white side of half
    for (_, rgb) in picture(&section_of(&s), [0, 0, 0]).unwrap().1.iter().filter(|(mark, _)| [1, 3, 4].contains(*mark)) {
        assert!(rgb.iter().all(|&c| c > 135), "{rgb:?} copies black");
    }
    // so what copies black is the lines and figures alone, a small part of the paper
    let black = paper.pixels().iter().filter(|p| p.green() < 128).count() as f64 / paper.pixels().len() as f64;
    assert!((0.02..0.15).contains(&black), "{black} of the paper copies black");
}
