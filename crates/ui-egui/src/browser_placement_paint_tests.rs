//! A placement row's appearance, colour bar and cut outline are worked out for a row on screen
//! only (#28118): on screen, and for a search, they are what they were; off screen nothing reads
//! them.
use super::*;
use crate::render_workspace::scene::Decoration;
use crate::scenario::Harness;

/// The paint of a placement row as `occurrence_rows_inner` worked it out before #28118, for every
/// row on screen or not: the reference.
fn reference_paint(app: &SolveApp, path: &[u64], placement: &mut cache::Node) -> (Decoration, Option<Color32>, bool) {
    // A cut component has a dashed outline until Paste moves it.
    let cut = app.cut.placements.iter().any(|p| p.as_slice() == path);
    let appearance = if crate::render_workspace::active(app) {
        let bodies = placement.hover_bodies.get_or_insert_with(|| app.session.occurrence_bodies(path, true).unwrap_or_default());
        crate::render_workspace::scene::decoration(app, bodies)
    } else {
        crate::render_workspace::scene::Decoration::default()
    };
    let colour_bar = component_colour_bar(app, placement.component);
    (appearance, colour_bar, cut)
}

/// What a row shows of a decoration.
fn shown(d: &Decoration) -> (Option<Color32>, String, String) {
    (d.swatch, d.name.clone(), d.count.clone())
}

/// A row's paint and the bodies it left remembered for its hover, the reference's or the new one's.
type Painted = ((Option<Color32>, String, String), Option<Color32>, bool, Option<Vec<String>>);

fn reference(app: &SolveApp, path: &[u64], component: u64) -> Painted {
    let mut node = cache::Node { component, ..Default::default() };
    let (appearance, colour_bar, cut) = reference_paint(app, path, &mut node);
    (shown(&appearance), colour_bar, cut, node.hover_bodies)
}

fn painted(app: &SolveApp, path: &[u64], component: u64, on_screen: bool, searching: bool) -> Painted {
    let mut hover_bodies = None;
    let (appearance, colour_bar, cut) = placement_paint(app, path, component, &mut hover_bodies, on_screen, searching);
    (shown(&appearance), colour_bar, cut, hover_bodies)
}

/// The new paint against the reference: the same on screen; while searching off screen, the same
/// appearance (a search matches its name); otherwise nothing, since nothing paints it. The bodies
/// remembered for the hover are the same in every case.
fn check(app: &SolveApp, path: &[u64], component: u64, on_screen: bool, searching: bool) {
    let old = reference(app, path, component);
    let new = painted(app, path, component, on_screen, searching);
    assert_eq!(new.3, old.3, "{path:?}: the bodies remembered for the hover");
    if on_screen {
        assert_eq!(new, old, "{path:?} on screen, searching {searching}");
    } else {
        let appearance = if searching { old.0 } else { shown(&Decoration::default()) };
        assert_eq!((new.0, new.1, new.2), (appearance, None, false), "{path:?} off screen, searching {searching}");
    }
}

/// A fixed-seed xorshift, so the random cases are the same on every run.
struct Seeded(u64);

impl Seeded {
    fn step(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn chance(&mut self, one_in: u64) -> bool {
        self.step().is_multiple_of(one_in)
    }
}

/// Two components, Block and Pin, placed `copies` more times at the top of the design: a long
/// list of closed placement rows, most of them below the Browser's bottom edge.
fn assembly(copies: usize) -> (Harness, [u64; 2]) {
    let (mut h, block, first) = crate::test_support::component_box();
    let pin = h.app.run("component.create", json!({"name":"Pin","grounded":false})).unwrap();
    let (pin, second) = (pin["component"].as_u64().unwrap(), pin["occurrence"].as_u64().unwrap());
    h.app.run("solid.box", json!({"length":4,"width":4,"height":20,"corner":[20,0,0]})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    for i in 0..copies {
        let from = if i % 2 == 0 { first } else { second };
        h.app.run("occurrence.copy", json!({"occurrence":from,"translate":[0, 30 * (i + 1), 0]})).unwrap();
    }
    h.settle();
    (h, [block, pin])
}

/// The top placements, with their components.
fn placements(app: &SolveApp) -> Vec<(Vec<u64>, u64)> {
    app.session.doc.occurrences.iter().filter(|o| o.parent == 0).map(|o| (vec![o.id], o.component)).collect()
}

fn reset_work() {
    PLACEMENT_ROW_WORK.with(|w| w.set(PlacementRowWork::default()));
}

fn work() -> PlacementRowWork {
    PLACEMENT_ROW_WORK.with(std::cell::Cell::get)
}

#[test]
fn placement_paint_matches_the_old_rows_on_random_cases() {
    let (mut h, components) = assembly(12);
    let all = placements(&h.app);
    let mut rng = Seeded(0x2811_8D1A_5EED_0001);
    for round in 0..6 {
        // A random set of cut placements, Component Colors on or off, a colour of its own or not.
        h.app.cut.placements = all.iter().filter(|_| rng.chance(3)).map(|(path, _)| path.clone()).collect();
        h.app.run("inspect.colored_components", json!({"enabled": rng.chance(2)})).unwrap();
        let own = rng.chance(2).then(|| [rng.step() as u8, rng.step() as u8, rng.step() as u8]);
        let colour = own.map_or_else(|| json!({"component": components[0]}), |rgb| json!({"component": components[0], "color": rgb}));
        h.app.run("component.set_color", colour).unwrap();
        if round == 3 {
            h.call("ui.workspace", json!({"workspace": "render"}));
        }
        h.frames(2);
        for (path, component) in &all {
            check(&h.app, path, *component, rng.chance(2), rng.chance(2));
        }
    }
}

#[test]
fn placement_paint_matches_the_old_rows_on_edge_cases() {
    let (mut h, [block, pin]) = assembly(2);
    let all = placements(&h.app);
    let (first, first_component) = all[0].clone();
    let mut inside = first.clone();
    inside.push(u64::MAX);
    let flags = [(true, false), (true, true), (false, false), (false, true)];
    // Nothing cut, Component Colors off and no colour of its own: no colour bar, no outline.
    for (path, component) in &all {
        for (on_screen, searching) in flags {
            check(&h.app, path, *component, on_screen, searching);
        }
    }
    // The same placement cut twice, a path that is no placement, an empty path, a path inside
    // the placement: only an exact path is cut.
    h.app.run("component.set_color", json!({"component": pin, "color": [0, 0, 0]})).unwrap();
    h.app.run("inspect.colored_components", json!({"enabled": true})).unwrap();
    h.app.cut.placements = vec![first.clone(), first.clone(), vec![u64::MAX], Vec::new(), inside];
    h.frames(2);
    for (path, component) in all.iter().map(|(p, c)| (p.as_slice(), *c)).chain([(&[][..], block), (&[u64::MAX][..], 0), (&[u64::MAX][..], pin)]) {
        for (on_screen, searching) in flags {
            check(&h.app, path, component, on_screen, searching);
        }
    }
    assert!(painted(&h.app, &first, first_component, true, false).2, "the cut placement still has its outline on screen");
    assert_eq!(painted(&h.app, &[], 0, true, false).1, None, "the design itself has no colour bar");
    // In Render: the appearance on screen and for a search, a placement with no bodies, and the
    // bodies remembered off screen too.
    h.call("ui.workspace", json!({"workspace": "render"}));
    h.frames(2);
    assert!(crate::render_workspace::active(&h.app));
    for (path, component) in all.iter().map(|(p, c)| (p.as_slice(), *c)).chain([(&[u64::MAX][..], block)]) {
        for (on_screen, searching) in flags {
            check(&h.app, path, component, on_screen, searching);
        }
    }
    let (appearance, ..) = painted(&h.app, &first, first_component, true, false);
    assert!(appearance.0.is_some(), "a placement with a body shows its swatch in Render");
}

/// Three frames of the Browser: the placement rows' work, and the rows on screen in the last one.
fn frame_work(h: &mut Harness) -> (PlacementRowWork, usize) {
    reset_work();
    h.frames(3);
    (work(), drawn_occurrences().len())
}

#[test]
fn off_screen_placement_rows_skip_their_paint() {
    let copies = 150;
    let (mut h, _) = assembly(copies);
    h.app.run("inspect.colored_components", json!({"enabled": true})).unwrap();
    h.app.cut.placements = placements(&h.app).into_iter().map(|(path, _)| path).collect();
    h.settle();
    let (design, drawn) = frame_work(&mut h);
    assert!(drawn > 0 && drawn < copies, "a part of the rows is on screen: {drawn}");
    assert!(design.rows >= 3 * (copies + 2), "every placement row is emitted at every frame: {design:?}");
    // Before #28118 every emitted row worked its paint out: `painted` was `rows`.
    assert!(design.painted >= 3 * drawn, "every row on screen is painted: {design:?}, {drawn} drawn");
    assert!(design.painted * 3 <= design.rows, "rows off screen are not painted: {design:?}");
    assert_eq!(design.decorated, 0, "no appearance outside Render");
    h.call("ui.workspace", json!({"workspace": "render"}));
    h.settle();
    let (render, drawn) = frame_work(&mut h);
    assert!(drawn > 0 && render.rows >= 3 * (copies + 2), "{render:?}, {drawn} drawn");
    assert!(render.decorated >= 3 * drawn && render.decorated * 3 <= render.rows, "rows off screen have no look: {render:?}");
}

#[test]
#[ignore = "bench: prints the placement rows' paint work before and after #28118"]
fn bench_placement_row_paint() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for copies in [100, 400] {
        let (mut h, _) = assembly(copies);
        h.app.run("inspect.colored_components", json!({"enabled": true})).unwrap();
        h.app.cut.placements = placements(&h.app).into_iter().map(|(path, _)| path).collect();
        h.settle();
        let (design, _) = frame_work(&mut h);
        h.call("ui.workspace", json!({"workspace": "render"}));
        h.settle();
        let (render, _) = frame_work(&mut h);
        // Before, each placement row emitted worked out its colour bar and cut outline, and in
        // Render its appearance: one paint per row.
        for (scenario, before, after) in [
            (format!("{} placements, colour bar + cut, 3 frames", copies + 2), design.rows, design.painted),
            (format!("{} placements, Render appearance, 3 frames", copies + 2), render.rows, render.decorated),
        ] {
            let speedup = before as f64 / after.max(1) as f64;
            println!("| {scenario} | {before} | {after} | {speedup:.1}x |");
        }
    }
}
