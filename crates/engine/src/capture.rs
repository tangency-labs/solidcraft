//! How headless pictures of the model are drawn: a renderer the host installs. The engine
//! describes what a picture shows ([`crate::view::scene`]); drawing it is a GPU job the engine
//! cannot do itself (the GPU crate sits above it), so the application, the CLI and the MCP
//! server install one ([`install`]) that draws with the viewport's own pipelines (or, as a last
//! resort the host chooses, the CPU rasterizer). Every picture names the renderer that drew it.
//! Without a renderer, a picture is an error and a save simply has no thumbnail.

mod body_labels;

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use solidcraft_viewport::{Camera, Rgb, Scene};

pub use self::body_labels::BodyLabels;
use self::body_labels::BodyRef;
use crate::{Session, view};

/// A picture: straight RGBA, rows top to bottom, and the renderer that drew it (`gpu`,
/// `gpu-software` or `cpu`).
pub struct Picture {
    pub rgba: Vec<u8>,
    pub renderer: &'static str,
}

/// A picture as PNG bytes, and the renderer that drew it.
pub struct Png {
    pub bytes: Vec<u8>,
    pub renderer: &'static str,
}

/// What a reply says when the CPU rasterizer drew the picture.
pub const CPU_WARNING: &str = "drawn by the CPU rasterizer (no GPU adapter qualified, or SOLIDCRAFT_GPU=cpu): surface analysis colours, highlights and legends are not drawn; `solidcraft-cli gpu` lists the adapters";

/// The warning that goes with a picture drawn by `renderer`, if any.
pub fn warning(renderer: &str) -> Option<&'static str> {
    (renderer == "cpu").then_some(CPU_WARNING)
}

/// Draws `scene` seen by `cam` at `width` × `height` pixels (`width * height * 4` bytes of RGBA),
/// or says why it could not.
pub type Renderer = dyn Fn(&Scene, &Camera, u32, u32) -> Result<Picture, String> + Send + Sync;

/// A rigid motion for one GPU motion-table slot (`slot`, row-major 3×4 affine matrix).
pub type SlotMotion = (u32, [[f32; 4]; 3]);

/// An active multi-frame render sequence reusing uploaded GPU scene buffers across frames.
pub trait Sequence: Send {
    /// Renders one frame at camera `cam` applying per-slot rigid `motions` and returns a straight-RGBA picture.
    fn render(&mut self, cam: &Camera, motions: &[SlotMotion]) -> Result<Picture, String>;
}

/// Starts a multi-frame [`Sequence`] for `scene` at `width` × `height`, or returns `Ok(None)` when
/// only single-frame rendering (such as the CPU rasterizer) is available.
pub type SequenceRenderer = dyn Fn(&Scene, u32, u32) -> Result<Option<Box<dyn Sequence>>, String> + Send + Sync;

static RENDERER: RwLock<Option<Arc<Renderer>>> = RwLock::new(None);
static SEQUENCE_RENDERER: RwLock<Option<Arc<SequenceRenderer>>> = RwLock::new(None);

/// Make `renderer` draw this process's headless pictures (replacing any installed before).
pub fn install(renderer: Arc<Renderer>) {
    if let Ok(mut r) = RENDERER.write() {
        *r = Some(renderer);
    }
    coming(false);
}

/// Install a multi-frame GPU sequence renderer alongside the single-frame [`Renderer`].
pub fn install_sequence(renderer: Arc<SequenceRenderer>) {
    if let Ok(mut r) = SEQUENCE_RENDERER.write() {
        *r = Some(renderer);
    }
}

/// Remove any installed sequence renderer (used when falling back to the CPU rasterizer).
pub fn clear_sequence() {
    if let Ok(mut r) = SEQUENCE_RENDERER.write() {
        *r = None;
    }
}

/// The installed sequence renderer, if any.
pub fn installed_sequence() -> Option<Arc<SequenceRenderer>> {
    SEQUENCE_RENDERER.read().ok().and_then(|r| r.clone())
}

/// Whether a renderer is being set up, and the waiters for it ([`wait_for_renderer`]).
static COMING: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// The host is setting up a renderer that [`install`] will put in use (the desktop app compiles
/// its pipelines beside the window while the start page already shows), or (`false`) gave up on
/// it. Pictures drawn off the window thread meanwhile wait for it ([`wait_for_renderer`]).
pub fn coming(on: bool) {
    let (lock, ready) = &COMING;
    if let Ok(mut c) = lock.lock() {
        *c = on;
    }
    ready.notify_all();
}

/// For a thread drawing a picture: wait up to `within` for a renderer the host is still setting
/// up ([`coming`]). → whether one is installed. Returns at once when none is coming, so it never
/// waits where no renderer will be (a browser, a CLI without a GPU). Not for the window's thread.
pub fn wait_for_renderer(within: Duration) -> bool {
    let (lock, ready) = &COMING;
    let Ok(mut c) = lock.lock() else { return installed().is_some() };
    if *c && installed().is_none() {
        let end = Instant::now() + within;
        while *c && installed().is_none() {
            let Some(left) = end.checked_duration_since(Instant::now()) else { break };
            match ready.wait_timeout(c, left) {
                Ok((next, _)) => c = next,
                Err(_) => return installed().is_some(),
            }
        }
    }
    installed().is_some()
}

/// Pictures being drawn, and whether the process has stopped drawing them: a picture still on
/// the GPU when the process exits can crash inside the graphics driver as it is torn down.
struct Gate {
    state: Mutex<(usize, bool)>,
    done: Condvar,
}

/// A picture being drawn, counted until it is dropped (also when the renderer panics).
struct Drawing<'a>(&'a Gate);

impl Drop for Drawing<'_> {
    fn drop(&mut self) {
        if let Ok(mut s) = self.0.state.lock() {
            s.0 = s.0.saturating_sub(1);
        }
        self.0.done.notify_all();
    }
}

impl Gate {
    const fn new() -> Gate {
        Gate { state: Mutex::new((0, false)), done: Condvar::new() }
    }

    /// One more picture being drawn; none once closed.
    fn enter(&self) -> Result<Drawing<'_>, String> {
        let mut s = self.state.lock().map_err(|_| "the picture gate is poisoned".to_string())?;
        if s.1 {
            return Err("the app is closing: no more pictures are drawn".into());
        }
        s.0 += 1;
        Ok(Drawing(self))
    }

    /// No new pictures; waits up to `within` for those being drawn. → whether they all finished.
    fn close(&self, within: Duration) -> bool {
        let end = Instant::now() + within;
        let Ok(mut s) = self.state.lock() else { return false };
        s.1 = true;
        while s.0 > 0 {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            match self.done.wait_timeout(s, left) {
                Ok((next, _)) => s = next,
                Err(_) => return false,
            }
        }
        true
    }
}

static GATE: Gate = Gate::new();

/// For a process about to exit: no more pictures are drawn, and those being drawn are waited
/// for, up to `within`. → whether they all finished.
pub fn close(within: Duration) -> bool {
    GATE.close(within)
}

/// The installed renderer, if any.
pub fn installed() -> Option<Arc<Renderer>> {
    RENDERER.read().ok().and_then(|r| r.clone())
}

/// `scene` drawn by the installed renderer.
pub fn rgba(scene: &Scene, cam: &Camera, width: u32, height: u32) -> Result<Picture, String> {
    rgba_with(installed().as_deref(), scene, cam, width, height)
}

/// `scene` drawn by the installed renderer, as PNG.
pub fn png(scene: &Scene, cam: &Camera, width: u32, height: u32) -> Result<Png, String> {
    png_with(installed().as_deref(), scene, cam, width, height)
}

/// Draw a model scene and identify the shown bodies in its image. The scene must come from
/// the model scene helpers in [`view`] for this session and camera.
pub fn png_with_body_labels(
    session: &Session,
    scene: &mut Scene,
    cam: &Camera,
    width: u32,
    height: u32,
    transparent: bool,
) -> Result<(Png, BodyLabels), String> {
    let world = session.world_state().map_err(|e| e.to_string())?;
    let bodies = snapshot_body_refs(session, &world)?;
    // The scene draws the welds' beads after the bodies. A bead is no body: it covers what is
    // behind it and gets no label.
    let drawn = session.drawn_world_state().map_err(|e| e.to_string())?;
    if view::visible_body_meshes(session, &drawn).count() != scene.meshes.len() {
        return Err("the scene meshes do not match the design's shown bodies".into());
    }
    let mut visibility = solidcraft_viewport::mesh_visibility(scene, cam, width as usize, height as usize)?;
    visibility.truncate(bodies.len());
    let renderer = installed();
    let Picture { mut rgba, renderer } = if transparent {
        rgba_transparent_with(renderer.as_deref(), scene, cam, width, height)?
    } else {
        rgba_with(renderer.as_deref(), scene, cam, width, height)?
    };
    let labels = body_labels::overlay(&mut rgba, width, height, bodies, &visibility)?;
    let bytes = solidcraft_viewport::png(width as usize, height as usize, rgba).ok_or_else(|| "PNG encoding failed".to_string())?;
    Ok((Png { bytes, renderer }, labels))
}

fn snapshot_body_refs(session: &Session, world: &solidcraft_doc::ModelState) -> Result<Vec<BodyRef>, String> {
    // The document walks the same placements in world body order. A move or pose changes
    // their transforms, while each body's path and the occurrence at its end stay the same.
    let paths = solidcraft_doc::world_body_paths(&session.doc, &session.model.state());
    if paths.len() != world.bodies.len() {
        return Err("the placement paths do not match the design's world bodies".into());
    }
    let names: HashMap<_, _> = session.doc.occurrences.iter().map(|occurrence| (occurrence.id, occurrence.name.as_str())).collect();
    view::visible_body_meshes(session, world)
        .map(|(index, body)| {
            let path = &paths[index];
            let name = path.last().map(|id| names.get(id).ok_or("the body's placement has no occurrence name")).transpose()?;
            Ok(BodyRef { body: body.name.clone(), occurrence: name.map(|_| path.clone()), occurrence_name: name.map(|name| (*name).to_owned()) })
        })
        .collect()
}

impl BodyLabels {
    /// Add the body-label metadata to a model render's JSON reply.
    pub fn write_to(&self, reply: &mut Value) {
        if let Some(fields) = reply.as_object_mut() {
            fields.insert("labels".into(), json!("bodies"));
            fields.insert("labelled".into(), json!(self.labelled));
            fields.insert("unlabelled".into(), json!(self.unlabelled));
            fields.insert("hidden".into(), json!(self.hidden));
        }
    }
}

/// [`rgba`] with `renderer` instead of the installed one.
pub fn rgba_with(renderer: Option<&Renderer>, scene: &Scene, cam: &Camera, width: u32, height: u32) -> Result<Picture, String> {
    let renderer = renderer.ok_or("no renderer is installed to draw pictures in this process")?;
    let drawing = GATE.enter()?;
    let picture = renderer(scene, cam, width, height)?;
    drop(drawing);
    validate_picture(picture, width, height)
}

/// Render one frame of an active [`Sequence`] with gate tracking and size validation.
pub fn render_sequence_frame(seq: &mut dyn Sequence, cam: &Camera, motions: &[SlotMotion], width: u32, height: u32) -> Result<Picture, String> {
    let drawing = GATE.enter()?;
    let picture = seq.render(cam, motions)?;
    drop(drawing);
    validate_picture(picture, width, height)
}

fn validate_picture(picture: Picture, width: u32, height: u32) -> Result<Picture, String> {
    if picture.rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 {
        return Err(format!("the renderer returned {} bytes for {width} × {height} pixels", picture.rgba.len()));
    }
    if let Some(w) = warning(picture.renderer) {
        log::warn!("{w}");
    }
    Ok(picture)
}

/// [`png`] with `renderer` instead of the installed one.
pub fn png_with(renderer: Option<&Renderer>, scene: &Scene, cam: &Camera, width: u32, height: u32) -> Result<Png, String> {
    let Picture { rgba, renderer } = rgba_with(renderer, scene, cam, width, height)?;
    let bytes = solidcraft_viewport::png(width as usize, height as usize, rgba).ok_or_else(|| "PNG encoding failed".to_string())?;
    Ok(Png { bytes, renderer })
}

/// [`rgba_with`] on a transparent background: `scene` drawn over black and over white, each
/// pixel's alpha recovered from the difference ([`solidcraft_viewport::unblend`]). Straight RGBA:
/// alpha 0 where nothing is drawn, 255 on an opaque body, in between on anti-aliased edges,
/// see-through bodies and faded lines. Any renderer, at the cost of two drawings.
/// `scene.background`, its middle colour and `scene.transparent` are put back as they were, also on
/// an error.
pub fn rgba_transparent_with(renderer: Option<&Renderer>, scene: &mut Scene, cam: &Camera, width: u32, height: u32) -> Result<Picture, String> {
    // A middle colour is painted over the plain backdrop, so it goes too.
    let keep = (scene.background, scene.background_middle.take(), scene.transparent);
    // A scene left marked transparent is drawn with no backdrop at all, so both drawings would be
    // over black and unblend to an opaque black background.
    scene.transparent = false;
    let drawn = over_black_and_white(renderer, scene, cam, width, height);
    (scene.background, scene.background_middle, scene.transparent) = keep;
    let (over_black, mut over_white) = drawn?;
    solidcraft_viewport::unblend(&mut over_white.rgba, &over_black.rgba);
    Ok(over_white)
}

/// `scene` drawn over plain black, then over plain white.
fn over_black_and_white(renderer: Option<&Renderer>, scene: &mut Scene, cam: &Camera, width: u32, height: u32) -> Result<(Picture, Picture), String> {
    let mut draw = |backdrop: Rgb| {
        scene.background = Some((backdrop, backdrop));
        rgba_with(renderer, scene, cam, width, height)
    };
    let over_black = draw(Rgb(0, 0, 0))?;
    let over_white = draw(Rgb(255, 255, 255))?;
    Ok((over_black, over_white))
}

/// [`rgba_transparent_with`] by the installed renderer, as PNG.
pub fn png_transparent(scene: &mut Scene, cam: &Camera, width: u32, height: u32) -> Result<Png, String> {
    let Picture { rgba, renderer } = rgba_transparent_with(installed().as_deref(), scene, cam, width, height)?;
    let bytes = solidcraft_viewport::png(width as usize, height as usize, rgba).ok_or_else(|| "PNG encoding failed".to_string())?;
    Ok(Png { bytes, renderer })
}

/// For tests: this test's turn with the process's renderer. A test holds it while it draws with one
/// it installed, or compares pictures drawn at different times: no other test then swaps the renderer
/// (#41068). The one from before is back when it is dropped, also by a panic. A thread that has it
/// can take it again; the others wait.
#[cfg(any(test, feature = "test-support"))]
#[must_use = "the renderer goes back when this is dropped"]
pub struct TestRenderer {
    before: (Option<Arc<Renderer>>, Option<Arc<SequenceRenderer>>),
    /// `None` where this thread already had the turn. Dropped after `before` is put back.
    turn: Option<std::sync::MutexGuard<'static, ()>>,
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// Whether this thread has the turn.
    static HAS_TURN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(any(test, feature = "test-support"))]
impl TestRenderer {
    /// Wait for the turn and leave the renderer as it is.
    pub fn hold() -> Self {
        static TURN: Mutex<()> = Mutex::new(());
        // A test that failed with it has put the renderer back: the next one goes on.
        let turn = (!HAS_TURN.replace(true)).then(|| TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        Self { before: (installed(), installed_sequence()), turn }
    }

    /// [`Self::hold`], with `renderer` drawing until it is dropped.
    pub fn install(renderer: Arc<Renderer>) -> Self {
        let held = Self::hold();
        install(renderer);
        held
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Drop for TestRenderer {
    fn drop(&mut self) {
        let (renderer, sequence) = std::mem::take(&mut self.before);
        *RENDERER.write().unwrap_or_else(std::sync::PoisonError::into_inner) = renderer;
        *SEQUENCE_RENDERER.write().unwrap_or_else(std::sync::PoisonError::into_inner) = sequence;
        if self.turn.is_some() {
            HAS_TURN.set(false);
        }
    }
}

/// For tests: a stand-in for the renderer the hosts install, a flat picture whose first byte
/// counts the scene's meshes.
#[cfg(test)]
fn flat_renderer() -> Arc<Renderer> {
    Arc::new(|scene: &Scene, _: &Camera, w: u32, h: u32| {
        let mut rgba = vec![200; (w * h * 4) as usize];
        if let Some(first) = rgba.first_mut() {
            *first = scene.meshes.len() as u8;
        }
        Ok(Picture { rgba, renderer: "gpu" })
    })
}

/// For tests: [`flat_renderer`] installed while the test runs.
#[cfg(test)]
pub(crate) fn install_test_renderer() -> TestRenderer {
    TestRenderer::install(flat_renderer())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_names_a_nested_body_beyond_ten_thousand_placements() {
        use solidcraft_doc::{Component, IDENTITY, Occurrence};

        let mut session = Session::default();
        session.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1, "body_name": "Root"})).unwrap();
        let outer = session.execute("component.create", &json!({"name": "Outer"})).unwrap()["occurrence"].as_u64().unwrap();
        let inner = session.execute("component.create", &json!({"name": "Inner"})).unwrap()["occurrence"].as_u64().unwrap();
        session.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1, "body_name": "Pin", "operation": "new"})).unwrap();
        let doc = session.doc_mut();
        let empty = 100_000;
        doc.components.push(Component { id: empty, name: "Empty".into(), ..Component::default() });
        doc.occurrences.splice(
            ..0,
            (1_000..11_000).map(|id| Occurrence {
                id,
                component: empty,
                parent: 0,
                name: format!("Empty {id}"),
                transform: IDENTITY,
                base_transform: None,
                grounded: false,
                bom_type: None,
                expressed_moves: Vec::new(),
            }),
        );

        let placement = session.occurrence_placement(&[outer, inner]).unwrap();
        let world = session.world_state().unwrap();
        let refs = snapshot_body_refs(&session, &world).unwrap();
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0], BodyRef { body: "Root".into(), occurrence: None, occurrence_name: None });
        assert_eq!(
            refs[1],
            BodyRef { body: placement.bodies[0].world.clone(), occurrence: Some(vec![outer, inner]), occurrence_name: Some(placement.name) },
        );
    }

    #[test]
    fn without_a_renderer_a_picture_is_an_error_not_a_crash() {
        let e = png_with(None, &Scene::default(), &Camera::default(), 16, 16).err().unwrap();
        assert!(e.contains("no renderer"), "{e}");
    }

    #[test]
    fn a_renderer_that_returns_the_wrong_size_is_an_error() {
        let short: &Renderer = &|_, _, _, _| Ok(Picture { rgba: vec![0; 3], renderer: "gpu" });
        assert!(rgba_with(Some(short), &Scene::default(), &Camera::default(), 2, 2).is_err());
        let plain: &Renderer = &|_, _, w, h| Ok(Picture { rgba: vec![255; (w * h * 4) as usize], renderer: "cpu" });
        let png = png_with(Some(plain), &Scene::default(), &Camera::default(), 2, 2).unwrap();
        assert!(png.bytes.starts_with(b"\x89PNG"));
        assert_eq!(png.renderer, "cpu");
        assert_eq!((warning("cpu"), warning("gpu"), warning("gpu-software")), (Some(CPU_WARNING), None, None));
    }

    /// A weld's bead is drawn after the bodies and is no body: a labelled picture of a welded
    /// design labels the two plates and nothing else.
    #[test]
    fn a_labelled_picture_of_a_welded_design_labels_the_bodies_and_not_the_bead() {
        let mut session = Session::default();
        for (name, corner, size) in [("Plate", [-50, -30, -8], [100, 60, 8]), ("Stem", [-50, -4, 0], [100, 8, 40])] {
            let [length, width, height] = size;
            let params = json!({"length": length, "width": width, "height": height, "corner": corner, "body_name": name, "operation": "new"});
            session.execute("solid.box", &params).unwrap();
        }
        let world = session.world_state().unwrap();
        let face = |name: &str, normal: [f64; 3], at: [f64; 3]| {
            let body = &world.body(name).unwrap().body;
            let level = |f| body.face_square_level(f, normal.into(), at.into()).unwrap();
            let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
            json!({"face": at, "body": name, "index": index})
        };
        let line = [face("Plate", [0.0, 0.0, 1.0], [0.0, -20.0, 0.0]), face("Stem", [0.0, -1.0, 0.0], [0.0, -4.0, 20.0])];
        session.execute("weld.create", &json!({"weld_type": "fillet", "size": {"a": 4}, "picks": {"line": line}})).unwrap();

        let cam = Camera::default();
        let mut scene = view::scene(&session, &cam).unwrap();
        assert_eq!(scene.meshes.len(), 3, "the two plates and the bead are drawn");
        install_test_renderer();
        let (_, labels) = png_with_body_labels(&session, &mut scene, &cam, 320, 200, false).unwrap();
        let mut named: Vec<&str> = labels.labelled.iter().map(|l| l.body.body.as_str()).collect();
        named.sort_unstable();
        assert_eq!(named, ["Plate", "Stem"]);
        assert_eq!((labels.unlabelled, labels.hidden), (Vec::new(), Vec::new()));
    }

    /// The desktop app shows its start page while its renderer is still being set up: a picture
    /// asked for meanwhile, off the window's thread, waits for it instead of failing (#1210).
    #[test]
    fn a_picture_thread_waits_for_a_renderer_that_is_coming() {
        let _turn = TestRenderer::hold();
        coming(true);
        let installer = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(50));
            install(flat_renderer());
        });
        assert!(wait_for_renderer(Duration::from_secs(10)), "the renderer installed meanwhile is found");
        installer.join().unwrap();
        assert!(!*COMING.0.lock().unwrap(), "installing it ends the wait for everyone");
        // Nothing coming: no wait at all, whatever is installed.
        let t = Instant::now();
        let _ = wait_for_renderer(Duration::from_secs(10));
        assert!(t.elapsed() < Duration::from_secs(5));
    }

    /// #41068: the renderer a test installs is gone when the test ends, and the one from before is
    /// back, sequence too, also when the test fails; the next test still gets its turn. Until then
    /// a test on another thread waits. Taken again on its own thread, it doesn't.
    #[test]
    fn a_tests_renderer_goes_back_when_the_test_ends_or_fails() {
        let same = |a: &Arc<Renderer>| installed().is_some_and(|now| Arc::ptr_eq(&now, a));
        let outer = TestRenderer::hold();
        let (first, second) = (flat_renderer(), flat_renderer());
        install(Arc::clone(&first));
        install_sequence(Arc::new(|_, _, _| Ok(None)));
        {
            let _inner = TestRenderer::install(Arc::clone(&second));
            clear_sequence();
            assert!(same(&second) && installed_sequence().is_none());
        }
        assert!(same(&first) && installed_sequence().is_some(), "both are back");

        let (waits, turns) = std::sync::mpsc::channel();
        let other = std::thread::spawn(move || {
            let _turn = TestRenderer::hold();
            waits.send(()).unwrap();
        });
        assert!(turns.recv_timeout(Duration::from_millis(100)).is_err(), "another test waits");
        drop(outer);
        assert!(turns.recv_timeout(Duration::from_secs(60)).is_ok(), "then it has its turn");
        other.join().unwrap();

        let failing = Arc::clone(&second);
        let failed = std::thread::spawn(move || {
            let _renderer = TestRenderer::install(failing);
            panic!("a test that fails while its renderer is installed");
        });
        assert!(failed.join().is_err());
        let _turn = TestRenderer::hold();
        assert!(!same(&first) && !same(&second), "nothing of them is left, and the next test has its turn");
    }

    #[test]
    fn closing_waits_for_pictures_being_drawn_and_refuses_new_ones() {
        let gate = Arc::new(Gate::new());
        let (started, go) = std::sync::mpsc::channel();
        let drawer = Arc::clone(&gate);
        let thread = std::thread::spawn(move || {
            let drawing = drawer.enter();
            let _ = started.send(());
            std::thread::sleep(Duration::from_millis(200));
            drop(drawing);
        });
        go.recv().unwrap();
        let t = Instant::now();
        assert!(gate.close(Duration::from_secs(10)));
        assert!(t.elapsed() >= Duration::from_millis(100), "it waited for the picture");
        assert!(gate.enter().is_err());
        thread.join().unwrap();
        // A picture that does not finish in time: closing gives up and says so.
        let stuck = Gate::new();
        let drawing = stuck.enter().unwrap();
        assert!(!stuck.close(Duration::from_millis(20)));
        drop(drawing);
        assert!(stuck.close(Duration::ZERO));
    }

    /// Over black and over white, unblended: nothing drawn is clear, the model keeps its colour at
    /// 255, a half-covered edge is half opaque in the model's colour, and the background comes back.
    #[test]
    fn a_transparent_picture_is_clear_around_an_opaque_model_and_puts_the_background_back() {
        let stand_in: &Renderer = &|scene, _, w, h| {
            if scene.background_middle.is_some() {
                return Err("the middle colour is still set".into());
            }
            // A transparent scene has no backdrop to the real renderers.
            let backdrop = scene.background.filter(|_| !scene.transparent);
            let Some((Rgb(r, g, b), _)) = backdrop else { return Err("no backdrop".into()) };
            let mut rgba = [r, g, b, 255].repeat((w * h) as usize);
            let half = |model: u8, backdrop: u8| ((u16::from(model) + u16::from(backdrop)) / 2) as u8;
            rgba[..8].copy_from_slice(&[200, 30, 30, 255, half(200, r), half(30, g), half(30, b), 255]);
            Ok(Picture { rgba, renderer: "gpu" })
        };
        let gradient = Some((Rgb(10, 20, 30), Rgb(40, 50, 60)));
        let middle = Some(Rgb(70, 80, 90));
        let mut scene = Scene { background: gradient, background_middle: middle, transparent: true, ..Default::default() };
        let picture = rgba_transparent_with(Some(stand_in), &mut scene, &Camera::default(), 4, 2).unwrap();
        assert_eq!(picture.renderer, "gpu");
        assert_eq!(picture.rgba[..4], [200, 30, 30, 255], "the model: opaque, its own colour");
        assert_eq!(picture.rgba[4..8], [199, 30, 30, 128], "the edge: half opaque, the model's colour");
        assert!(picture.rgba[8..].chunks(4).all(|p| p == [0, 0, 0, 0]), "nothing drawn: clear");
        assert_eq!((scene.background, scene.background_middle), (gradient, middle));
        assert!(scene.transparent);
        assert!(rgba_transparent_with(None, &mut scene, &Camera::default(), 4, 2).is_err());
        assert_eq!((scene.background, scene.background_middle), (gradient, middle), "put back after an error too");
    }
}
