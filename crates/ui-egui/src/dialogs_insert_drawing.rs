//! Insert SVG / Insert DXF: once the file is picked, the drawing is placed on the sketch (where
//! its middle or the file's origin goes, its size in millimetres or as a factor, and an angle)
//! with a live preview, and OK adds it (#2605, #3443, #22057).

use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::{Accessory, Field, Numeric};
use cad_values::{Seg2, Vec2};
use serde_json::{Value, json};
use solidcraft_engine::geom::{Seg2Geom as _, Similarity2};
use std::sync::mpsc::{Receiver, TryRecvError};

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};

/// Largest scale the insert commands take.
pub(crate) const MAX_SCALE: f64 = 1e5;

/// The smallest join tolerance the insert commands take (mm): the preview imports with it, so it
/// never joins ends the confirmed sketch might keep apart (see [`preview_placement`]).
const MIN_TOLERANCE_MM: f64 = 1e-9;

/// Largest Simplify distance the window offers, in mm (the command brings a bigger one inside
/// this too).
pub(crate) const MAX_SIMPLIFY_MM: f64 = 100.0;

/// What X and Y place, and what the drawing scales and turns about (#22057).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    /// The drawing's middle, as it always was.
    #[default]
    Middle,
    /// The file's own origin: at X 0, Y 0, scale 1 and angle 0 the drawing keeps its coordinates.
    Origin,
}

impl Align {
    /// The insert command's `align` value.
    fn word(self) -> &'static str {
        match self {
            Align::Middle => "center",
            Align::Origin => "origin",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Destination {
    Insert,
    Open { from_home: bool },
}

/// The drawing being placed: the insert command, its file, and where, how big and how turned
/// it goes. `x` and `y` are where the drawing's middle lands, or the file's origin with
/// [`Align::Origin`]; it scales and turns about that point.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub command: String,
    pub path: String,
    pub(crate) destination: Destination,
    pub x: f64,
    pub y: f64,
    /// How far the 3D import's heights are moved up (mm), as X and Y move it across.
    pub z: f64,
    /// The drawing's text goes in a sketch of its own (`text_sketch`).
    pub text_sketch: bool,
    pub scale: f64,
    /// Degrees, counter-clockwise.
    pub angle: f64,
    /// Mirror left to right about the anchor before turning (SVG only).
    pub flip_x: bool,
    /// Mirror top to bottom about the anchor before turning (SVG only).
    pub flip_y: bool,
    /// The drawing's own width and height in the file, when it could be read (at `dpi`).
    pub natural: Option<(f64, f64)>,
    /// The dots per inch an SVG's pixels are read at; 96 is CSS's, and what the command does
    /// without one. Not used for a DXF (#20240).
    pub dpi: f64,
    /// The resolution `natural` and `middle` were read at; it trails `dpi` while the file is
    /// being measured again.
    pub measured_dpi: f64,
    /// How far, in mm, a removed edge may lie from the outline kept: lines that meet end to end
    /// are followed with fewer edges (see `sketch.insert_svg`'s `simplify`). 0 keeps every edge as
    /// drawn.
    pub simplify: f64,
    /// Simplify is Auto: the engine works out the smallest distance at which the drawing fits the
    /// sketch (`sketch.drawing_bounds`'s `fit`), and [`Place::auto_value`] holds it. Turning Auto
    /// off keeps the number it set and lets it be changed.
    pub auto: bool,
    /// The engine's fit distance for this drawing: 0 when it fits as drawn, `None` when no
    /// distance up to the cap does (Auto is then unavailable).
    pub auto_value: Option<f64>,
    /// A DXF comes in as 3D lines in 3D sketches, keeping its Z (`sketch.insert_dxf`'s `three_d`).
    /// Offered for a DXF only.
    pub three_d: bool,
    /// The middle of the drawing's box in the file's own coordinates, when it could be read.
    pub middle: Option<(f64, f64)>,
    pub align: Align,
    /// The drawing comes in as one group (`sketch.insert_svg`'s `group`): its curves keep their
    /// shape about an origin at the placed point, its axis along the angle.
    pub group: bool,
    /// The file was dropped on the window, not picked: while it is placed, another drop is refused
    /// (`SolveApp::drop_paths`). It stays with the window when the design's work is put aside.
    pub(crate) dropped: bool,
}

impl Place {
    pub(crate) fn opens_design(&self) -> bool {
        matches!(self.destination, Destination::Open { .. })
    }
}

/// The dots per inch an SVG's pixels are read at unless the dialog says otherwise.
pub(crate) const DEFAULT_DPI: f64 = 96.0;

/// A drawing being read for the placement window, on a worker thread: the file's size, the box
/// around it and its edge count, which is quick for a drawing of a few hundred segments and not
/// for one of half a million. It shows in the operations panel while it runs, and the window opens
/// when it is done (`tick`). Read-only: it changes nothing in the design.
pub struct InsertRead {
    /// The file's name, for the operations row.
    pub name: String,
    /// Its place in the operations panel's keys.
    pub serial: u64,
    command: String,
    path: String,
    destination: Destination,
    done: Receiver<Result<Value, String>>,
    /// Cancelled from the operations panel: the answer is dropped and no window opens.
    pub cancelled: bool,
    progress: std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
    /// The sketch being edited and the design the picker ran in: the window opens only for them.
    sketch: Option<u64>,
    session: u64,
    /// The file was dropped on the window (see [`Place::dropped`]).
    pub(crate) dropped: bool,
}

impl InsertRead {
    /// Ask the read to stop: its answer is dropped, the window does not open. The thread itself
    /// cannot cut a file read short, so it finishes and its result goes.
    pub fn cancel(&mut self) {
        self.cancelled = true;
        self.progress.cancel();
    }
}

/// The file a drop is placing, while it is read for its placement window or placed in the window
/// shown: another drop is refused meanwhile (`SolveApp::drop_paths`). A read cancelled from the
/// operations panel opens no window, so it refuses nothing while its worker finishes.
pub(crate) fn dropped_placing(app: &SolveApp) -> Option<&str> {
    if let Some(read) = app.insert_read.as_ref().filter(|read| read.dropped && !read.cancelled) {
        return Some(&read.path);
    }
    match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::InsertDrawing(p)) if p.dropped => Some(&p.path),
        _ => None,
    }
}

/// The name the operations panel shows for a drawing being read.
pub fn reading_label(name: &str) -> String {
    tr!("operations.reading_drawing", name = name)
}

/// Open the placement for `path`, picking it for `command` (`sketch.insert_svg` / `_dxf`), with
/// the drawing read beside the window: the operations panel shows it while it takes, and the
/// window opens when it is done. With no thread to read on (the browser), the file is read here.
pub fn start(app: &mut SolveApp, command: &str, path: String) {
    start_read(app, command, path, Destination::Insert);
}

/// File Open uses the same placement controls, with its own new design as the destination.
pub(crate) fn start_open(app: &mut SolveApp, path: String) {
    let started_from_home = std::mem::take(&mut app.file_load.home_at_start);
    let from_home = app.home.open || started_from_home;
    app.home.open = from_home;
    start_read(app, "sketch.insert_svg", path, Destination::Open { from_home });
}

fn start_read(app: &mut SolveApp, command: &str, path: String, destination: Destination) {
    let dropped = app.starting_drop;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut copy = app.session.scratch();
        let given = json!({"path": path.clone(), "format": if command.ends_with("dxf") { "dxf" } else { "svg" }, "fit": true});
        let (tx, done) = std::sync::mpsc::channel();
        let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        let watching = progress.clone();
        let worker = solidcraft_engine::kernel::kernel_thread("drawing bounds").spawn(move || {
            let r = solidcraft_engine::doc::progress::watch(watching, || copy.execute("sketch.drawing_bounds", &given));
            let _ = tx.send(r.map_err(|e| e.to_string()));
        });
        if worker.is_ok() {
            let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone());
            let (sketch, session) = (crate::workspace::focused_sketch(app), app.session.uid);
            // A second pick replaces the read still under way: it never opens a window, so it is
            // taken and recorded as cancelled before its row goes, like a cancelled one.
            if let Some(mut old) = app.insert_read.take() {
                old.cancel();
                crate::operations::record_ended(
                    app,
                    &format!("insert_read:{}", old.serial),
                    reading_label(&old.name),
                    crate::operations::Outcome::Cancelled,
                );
            }
            app.insert_read = Some(InsertRead {
                name,
                serial: crate::operations::serial(),
                command: command.to_string(),
                path,
                destination,
                done,
                cancelled: false,
                progress,
                sketch,
                session,
                dropped,
            });
            return;
        }
    }
    read_here(app, command, path, destination, dropped);
}

/// Takes up a read that finished: opens the window on the file's size, or drops the answer when
/// the read was cancelled. Called once a frame.
pub fn tick(app: &mut SolveApp) {
    let Some(read) = &app.insert_read else { return };
    let asked = app.session.uid == read.session && crate::workspace::focused_sketch(app) == read.sketch;
    // A File Open chosen while a modeling dialog is up can wait for its turn.
    if matches!(read.destination, Destination::Open { .. }) && asked && !read.cancelled && app.dialog.is_some() {
        return;
    }
    let job = match read.done.try_recv() {
        Ok(job) => job,
        Err(TryRecvError::Empty) => {
            // Keeps the frame clock running so the row's stripe moves.
            return;
        }
        // The worker stopped without an answer (it panicked): open on what the command can read
        // here, which is the slow path this change removes, or nothing for a lost file.
        Err(TryRecvError::Disconnected) => Err(String::new()),
    };
    let Some(read) = app.insert_read.take() else { return };
    let key = format!("insert_read:{}", read.serial);
    let label = reading_label(&read.name);
    // The window is for the sketch and design the picker ran in, and only when nothing opened
    // meanwhile: an answer that arrives after the sketch is finished, another sketch is picked or
    // a dialog opens is dropped rather than put over what the person is doing.
    if read.cancelled || !asked || app.dialog.is_some() {
        crate::operations::record_ended(app, &key, label, crate::operations::Outcome::Cancelled);
        return;
    }
    match &job {
        Ok(_) => crate::operations::record_ended(app, &key, label, crate::operations::Outcome::Done),
        Err(e) => {
            let why = if e.is_empty() { "the read stopped".to_string() } else { e.clone() };
            crate::operations::record_ended(app, &key, label, crate::operations::Outcome::Failed(why));
        }
    }
    let bounds = job.ok();
    open_with_bounds(app, &read.command, read.path, read.destination, bounds.as_ref(), read.dropped);
}

#[cfg(test)]
fn open(app: &mut SolveApp, command: &str, path: String) {
    read_here(app, command, path, Destination::Insert, false);
}

/// Open the placement for `path` after reading it synchronously when no worker is available.
fn read_here(app: &mut SolveApp, command: &str, path: String, destination: Destination, dropped: bool) {
    let bounds = app
        .session
        .execute("sketch.drawing_bounds", &json!({"path": path, "format": if command.ends_with("dxf") { "dxf" } else { "svg" }, "fit": true}))
        .ok();
    open_with_bounds(app, command, path, destination, bounds.as_ref(), dropped);
}

/// The placement window for `path`, with what `sketch.drawing_bounds` answered (`None`: the file
/// could not be read, and the window opens without a size).
fn open_with_bounds(app: &mut SolveApp, command: &str, path: String, destination: Destination, bounds: Option<&Value>, dropped: bool) {
    let (natural, middle, _edges, auto_value) = measured(bounds);
    // Auto is on when the drawing needs simplifying to fit: the engine's smallest distance that
    // does (measured on the drawing, so it means the same at any scale).
    let auto = auto_value.is_some_and(|d| d > 0.0);
    let simplify = if auto { auto_value.unwrap_or(0.0) } else { 0.0 };
    let place = Place {
        command: command.to_string(),
        path,
        destination,
        x: 0.0,
        y: 0.0,
        z: 0.0,
        text_sketch: false,
        scale: 1.0,
        angle: 0.0,
        flip_x: false,
        flip_y: false,
        natural,
        dpi: DEFAULT_DPI,
        measured_dpi: DEFAULT_DPI,
        simplify,
        auto,
        auto_value,
        middle,
        align: match destination {
            Destination::Insert => Align::Middle,
            Destination::Open { .. } => Align::Origin,
        },
        group: false,
        three_d: false,
        dropped,
    };
    if matches!(destination, Destination::Open { .. }) {
        app.home.open = false;
    }
    app.dialog = Some(Dialog::new(Kind::InsertDrawing(place), Vec::new()));
}

/// Return to Home when a placement asked from there is dismissed.
pub(crate) fn cancel_open(app: &mut SolveApp, p: &Place) {
    if matches!(p.destination, Destination::Open { from_home: true }) {
        app.home.open = true;
    }
}

/// The drawing's own width and height, the middle of its box and how many edges it has, from what
/// `sketch.drawing_bounds` answered.
fn measured(bounds: Option<&Value>) -> (Option<(f64, f64)>, Option<(f64, f64)>, u64, Option<f64>) {
    let natural = bounds
        .and_then(|b| Some((b.get("width")?.as_f64()?, b.get("height")?.as_f64()?)))
        .filter(|(w, h)| w.is_finite() && h.is_finite() && *w > 1e-9 && *h > 1e-9);
    let edges = bounds.and_then(|b| b.get("edges")?.as_u64()).unwrap_or(0);
    let corner = |b: &Value, key: &str| -> Option<(f64, f64)> { Some((b.get(key)?.get(0)?.as_f64()?, b.get(key)?.get(1)?.as_f64()?)) };
    let middle = bounds
        .and_then(|b| Some((corner(b, "min")?, corner(b, "max")?)))
        .map(|(lo, hi)| ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0))
        .filter(|(x, y)| x.is_finite() && y.is_finite());
    let auto_value = bounds.and_then(|b| b.get("auto_simplify")).and_then(Value::as_f64).filter(|d| d.is_finite() && *d >= 0.0);
    (natural, middle, edges, auto_value)
}

/// The file being measured again beside the window, for a new Resolution.
pub struct Remeasure {
    path: String,
    dpi: f64,
    done: Receiver<Result<Value, String>>,
}

/// Keeps `natural` and `middle` at the Resolution row's value: the file is measured on a worker
/// thread, one read at a time, so dragging the value reads only the latest one once the read under
/// way is done. An answer for another file or resolution is dropped. With no thread to read on
/// (the browser), the file is read here.
fn remeasure(app: &mut SolveApp, p: &mut Place) {
    if let Some(job) = app.insert_remeasure.take() {
        let answer = match job.done.try_recv() {
            Err(TryRecvError::Empty) => {
                app.insert_remeasure = Some(job);
                return;
            }
            answer => answer.ok().and_then(Result::ok),
        };
        if job.path == p.path && job.dpi == p.dpi {
            take_measure(p, job.dpi, answer.as_ref());
        }
    }
    if p.dpi == p.measured_dpi || !(1.0..=10000.0).contains(&p.dpi) {
        return;
    }
    let given = json!({"path": p.path, "format": "svg", "dpi": p.dpi, "fit": true});
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut copy = app.session.scratch();
        let asked = given.clone();
        let (tx, done) = std::sync::mpsc::channel();
        let worker = solidcraft_engine::kernel::kernel_thread("drawing bounds").spawn(move || {
            let _ = tx.send(copy.execute("sketch.drawing_bounds", &asked).map_err(|e| e.to_string()));
        });
        if worker.is_ok() {
            app.insert_remeasure = Some(Remeasure { path: p.path.clone(), dpi: p.dpi, done });
            return;
        }
    }
    let answer = app.session.execute("sketch.drawing_bounds", &given).ok();
    take_measure(p, p.dpi, answer.as_ref());
}

fn take_measure(p: &mut Place, dpi: f64, bounds: Option<&Value>) {
    (p.natural, p.middle, _, p.auto_value) = measured(bounds);
    // At another Resolution the drawing's own size, and so its fit, can change: Auto follows it.
    if p.auto {
        match p.auto_value {
            Some(d) => p.simplify = d,
            None => p.auto = false,
        }
    }
    p.measured_dpi = dpi;
}

pub fn title(p: &Place) -> &'static str {
    if p.command.ends_with("dxf") { "INSERT DXF" } else { "INSERT SVG" }
}

pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, p: &mut Place) {
    let name = std::path::Path::new(&p.path).file_name().map(|n| n.to_string_lossy()).unwrap_or_else(|| p.path.as_str().into());
    let mut selected = usize::from(p.align == Align::Origin);
    let labels = [tr!("ui.insert_drawing.middle"), tr!("ui.insert_drawing.file_origin")];
    let targets = ["dialog:insert:middle", "dialog:insert:origin"];
    let opens_design = p.opens_design();
    let mut fields = vec![
        Field::value("file", "File", &name).with_help(&p.path),
        Field::segments("anchor", tr!("ui.insert_drawing.place_by"), &mut selected, &labels, &targets),
        number("dialog:insert:x", "X", &mut p.x, -1e9..=1e9, 0.5, " mm", true),
        number("dialog:insert:y", "Y", &mut p.y, -1e9..=1e9, 0.5, " mm", true),
    ];
    if p.three_d {
        fields.push(number("dialog:insert:z", "Z", &mut p.z, -1e9..=1e9, 0.5, " mm", true));
    }
    let measured = p.dpi == p.measured_dpi;
    let svg = !p.command.ends_with("dxf");
    if svg {
        fields.push(number("dialog:insert:dpi", tr!("ui.insert_drawing.resolution"), &mut p.dpi, 1.0..=10000.0, 1.0, " dpi", true));
    }
    let natural = p.natural.map_or([0.0, 0.0], |(width, height)| [width, height]);
    let initial_size = natural.map(|length| length * p.scale);
    let mut size = initial_size;
    for (((handle, label), length), mm) in
        [("dialog:insert:width", "Width"), ("dialog:insert:height", "Height")].into_iter().zip(natural).zip(&mut size)
    {
        if length > 0.0 {
            fields.push(number(handle, label, mm, 0.001..=(length * MAX_SCALE).max(0.001), 0.5, " mm", measured));
        }
    }
    fields.push(number("dialog:insert:scale", "Scale", &mut p.scale, 0.0001..=MAX_SCALE, 0.01, "", true));
    fields.push(number("dialog:insert:angle", "Angle", &mut p.angle, -360.0..=360.0, 1.0, "°", true));
    if svg {
        fields.push(
            Field::toggle("flip_x", tr!("ui.insert_drawing.flip_horizontal"), &mut p.flip_x)
                .with_help(tr!("ui.insert_drawing.flip_horizontal_tip"))
                .target("dialog:insert:flip_x"),
        );
        fields.push(
            Field::toggle("flip_y", tr!("ui.insert_drawing.flip_vertical"), &mut p.flip_y)
                .with_help(tr!("ui.insert_drawing.flip_vertical_tip"))
                .target("dialog:insert:flip_y"),
        );
    }
    let flat = !p.three_d;
    // A File Open makes a new design: there is nothing to group the drawing apart from.
    if !opens_design {
        fields.push(
            Field::toggle("group", tr!("ui.insert_as_group"), &mut p.group)
                .enabled(flat)
                .with_help(tr!("ui.insert_as_group_tip"))
                .target("dialog:insert:group"),
        );
    }
    if p.command.ends_with("dxf") {
        fields.push(
            Field::toggle("three_d", tr!("ui.insert_keep_z"), &mut p.three_d).with_help(tr!("ui.insert_keep_z_tip")).target("dialog:insert:three_d"),
        );
    }
    if p.command.ends_with("dxf") {
        fields.push(
            Field::toggle("text_sketch", tr!("ui.insert_text_sketch"), &mut p.text_sketch)
                .with_help(tr!("ui.insert_text_sketch_tip"))
                .target("dialog:insert:text_sketch"),
        );
    }
    let was_auto = p.auto;
    let previous_simplify = p.simplify;
    fields.push(
        Field::accessory("auto", Accessory::LabeledToggle { label: "Auto", caption: "", value: &mut p.auto })
            .enabled(p.auto_value.is_some() && flat)
            .with_help(tr!("ui.insert_simplify_auto_tip"))
            .target("dialog:insert:auto"),
    );
    fields.push(
        number("dialog:insert:simplify", tr!("ui.insert_simplify"), &mut p.simplify, 0.0..=MAX_SIMPLIFY_MM, 0.01, " mm", flat)
            .with_help(tr!("ui.insert_simplify_tip")),
    );
    host.show(fields);

    p.align = if selected == 1 { Align::Origin } else { Align::Middle };
    for ((value, old), length) in size.into_iter().zip(initial_size).zip(natural) {
        if value != old && value.is_finite() && value > 0.0 && length > 0.0 {
            p.scale = (value / length).clamp(0.0001, MAX_SCALE);
        }
    }
    if was_auto != p.auto && p.auto {
        p.simplify = p.auto_value.unwrap_or(0.0);
    } else if previous_simplify != p.simplify {
        p.auto = false;
    }
    if svg {
        remeasure(app, p);
        if app.insert_remeasure.is_some() {
            host.request_frame_after(std::time::Duration::from_millis(50));
        }
    }
}

fn number<'a>(
    handle: &'static str,
    label: &'a str,
    value: &'a mut f64,
    range: std::ops::RangeInclusive<f64>,
    step: f64,
    suffix: &'a str,
    enabled: bool,
) -> Field<'a> {
    Field::numeric(handle, Numeric::Number(label, value, range, step, suffix)).enabled(enabled).target(handle)
}

/// The window's placement as the geometry layer's similarity: scale, then turn, then move. The
/// preview and the insert therefore move a drawing with one implementation.
pub fn placement(p: &Place) -> Option<Similarity2> {
    Similarity2::new(p.scale, p.angle.to_radians(), Vec2::new(p.x, p.y))
}

/// Where the drawing's point `q` — as the preview has it, with its anchor at the sketch's origin
/// — goes when [`Place`] puts it down. The confirm command applies the same flip and similarity to
/// the file's coordinates.
pub fn placed(q: Vec2, p: &Place) -> Vec2 {
    let q = Vec2::new(if p.flip_x { -q.x } else { q.x }, if p.flip_y { -q.y } else { q.y });
    placement(p).map_or(q, |m| m.apply(q))
}

/// A point of a Keep Z drawing, as the preview has it (placed at the origin, at scale 1), where
/// [`Place`] puts it: scaled, turned about Z and moved by X, Y and the Z box, as the import does.
pub fn placed_3d(q: cad_values::Vec3, p: &Place) -> cad_values::Vec3 {
    // The import's own placement (solidcore's `place_points`), with the drawing's anchor at the origin.
    let mut at = q;
    cad_geom::placement3::place_points([&mut at], [0.0; 3], p.scale, p.angle.to_radians(), [p.x, p.y, p.z]);
    at
}

/// A piece of the drawing, as the preview has it, where [`Place`] puts it: the flip and similarity
/// keep every piece's own kind, so lines stay lines and arcs keep their mirrored sweep (exactly).
pub fn placed_seg(seg: Seg2, place: &Place) -> Seg2 {
    let Some(m) = placement(place) else { return seg };
    if !place.flip_x && !place.flip_y {
        return seg.similar(&m);
    }
    let (flip_x, flip_y) = (place.flip_x, place.flip_y);
    let arc_angle = if flip_x { m.angle() + std::f64::consts::PI } else { m.angle() };
    seg.mapped(
        |q| m.apply(Vec2::new(if flip_x { -q.x } else { q.x }, if flip_y { -q.y } else { q.y })),
        solidcraft_engine::geom::ArcMap { angle: arc_angle, mirrored: flip_x != flip_y, scale: m.scale() },
    )
}

/// Place a text glyph point relative to its link `anchor`: a single-axis flip mirrors `anchor`
/// while keeping the letters scaled and turned without mirroring their shapes, matching
/// `sketch.insert_svg`.
pub fn placed_text_point(q: Vec2, anchor: Vec2, p: &Place) -> Vec2 {
    let Some(m) = placement(p) else { return q };
    if p.flip_x == p.flip_y {
        return placed(q, p);
    }
    m.apply(q) + (placed(anchor, p) - m.apply(anchor))
}

/// Place a text glyph segment relative to its link `anchor`, matching [`placed_text_point`].
pub fn placed_text_seg(seg: Seg2, anchor: Vec2, p: &Place) -> Seg2 {
    let Some(m) = placement(p) else { return seg };
    if p.flip_x == p.flip_y {
        return placed_seg(seg, p);
    }
    let shift = placed(anchor, p) - m.apply(anchor);
    seg.similar(&m).mapped(|q| q + shift, solidcraft_engine::geom::ArcMap::turn(0.0, false))
}

/// The command the live preview runs: the drawing as it is drawn, its middle at the sketch's
/// origin, whatever the window's position, size and angle are. The preview is then computed once
/// and moved for each value ([`placed`]) instead of reading, adding and evaluating the whole
/// drawing again (a 5,000-segment drawing cost 59-120 ms per change; see `docs/perf.md`).
pub fn preview_placement(p: &Place, cmds: &mut [(String, Value)]) {
    for (command, params) in cmds.iter_mut() {
        if *command != p.command || !params.is_object() {
            continue;
        }
        params["at"] = json!([0.0, 0.0]);
        params["scale"] = json!(1.0);
        params["angle"] = json!(0.0);
        // The window imports the drawing at scale 1, so the confirmed command's join tolerance (in
        // placed mm) cannot be reproduced exactly there: at another scale it joins a different
        // file-unit gap. The preview keeps every end as drawn instead, rather than showing a
        // join the confirmed sketch may not make; the gaps it shows are at most the tolerance.
        // A Keep Z import does not read `tolerance` at all: the engine joins its ends at a fixed
        // 1e-9 mm, in file units here and in placed mm there, so the two differ only for gaps
        // far below any DXF's precision (a Place scale of 1e5 or more, or well under 1).
        params["tolerance"] = json!(MIN_TOLERANCE_MM);
        // The preview is the drawing alone: a group's axis takes its length from the placed size.
        // A Keep Z import stays a 3D import: its lines and points are drawn with their heights,
        // at the height the file has and moved by the Z box like X and Y ([`placed_3d`]).
        if params.get("three_d").is_some() {
            params["at_z"] = json!(0.0);
        }
        if let Some(map) = params.as_object_mut() {
            map.remove("group");
            map.remove("flip_x");
            map.remove("flip_y");
            // The preview is the drawing's curves; its text goes where it goes on OK.
            map.remove("text_sketch");
        }
    }
}

/// The command OK runs (and the preview shows).
pub fn commands(p: &Place) -> Result<Vec<(String, Value)>, String> {
    let mut params = params(p)?;
    params.insert("path".into(), json!(p.path));
    if p.group && !p.opens_design() && !(p.three_d && p.command.ends_with("dxf")) {
        params.insert("group".into(), json!(true));
    }
    Ok(vec![(p.command.clone(), Value::Object(params))])
}

/// Confirmed placement for a File Open request. The regular open worker builds and lands the
/// new design, keeping the current design intact on failure.
pub(crate) fn apply_open(app: &mut SolveApp, p: &Place) -> Result<(), String> {
    let mut request = crate::file_load::Request::new(&p.path, crate::file_load::Kind::Open);
    request.options.insert("svg_placement".into(), Value::Object(params(p)?));
    crate::file_load::begin_request(app, request)
}

fn params(p: &Place) -> Result<serde_json::Map<String, Value>, String> {
    if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
        return Err("the position must be a number".into());
    }
    if !(p.scale.is_finite() && p.scale > 1e-9 && p.scale <= MAX_SCALE) {
        return Err("the scale must be above 0".into());
    }
    if !p.angle.is_finite() {
        return Err("the angle must be a number".into());
    }
    let mut params = serde_json::Map::from_iter([
        ("at".into(), json!([p.x, p.y])),
        ("scale".into(), json!(p.scale)),
        ("angle".into(), json!(p.angle)),
        ("align".into(), json!(p.align.word())),
        ("simplify".into(), json!(p.simplify)),
    ]);
    if p.text_sketch && p.command.ends_with("dxf") {
        params.insert("text_sketch".into(), json!(true));
    }
    if p.three_d && p.command.ends_with("dxf") {
        // The 3D lines come in as drawn and ungrouped: neither option applies.
        params.insert("three_d".into(), json!(true));
        params.insert("at_z".into(), json!(p.z));
        params.remove("simplify");
    }
    if !p.command.ends_with("dxf") {
        if p.flip_x {
            params.insert("flip_x".into(), json!(true));
        }
        if p.flip_y {
            params.insert("flip_y".into(), json!(true));
        }
        if p.dpi != DEFAULT_DPI {
            if !(p.dpi.is_finite() && (1.0..=10000.0).contains(&p.dpi)) {
                return Err("the resolution must be from 1 to 10000 dpi".into());
            }
            params.insert("dpi".into(), json!(p.dpi));
        }
    }
    Ok(params)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::{Harness, handle_at};
    use cad_geom::det::DetMath;
    use solidcraft_engine::geom::prelude::*;

    fn svg_file(name: &str) -> String {
        svg_text_file(
            name,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10"><rect x="0" y="0" width="20" height="10"/></svg>"#,
        )
    }

    fn svg_text_file(name: &str, text: &str) -> String {
        let dir = std::env::temp_dir().join(format!("solidcraft-insert-place-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path.to_string_lossy().to_string()
    }

    /// A half circle of radius 10 mm as `n` straight chords: dense enough that Simplify takes
    /// most of them away.
    fn dense_arc_svg_n(name: &str, n: usize) -> String {
        let mut path = String::from("M 10 0");
        for k in 1..=n {
            let a = std::f64::consts::PI * k as f64 / n as f64;
            path.push_str(&format!(" L {:.5} {:.5}", 10.0 * a.det_cos(), 10.0 * a.det_sin()));
        }
        svg_text_file(
            name,
            &format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20mm\" height=\"10mm\" viewBox=\"-10 0 20 10\"><path d=\"{path}\"/></svg>"),
        )
    }

    fn lines(h: &Harness) -> Vec<(cad_values::Vec2, cad_values::Vec2)> {
        let st = h.app.session.world_state().unwrap();
        let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        (0..sk.curves.len())
            .filter_map(|i| match sk.shape(i) {
                Some(solidcraft_engine::sketch::Shape::Line { a, b }) => Some((a, b)),
                _ => None,
            })
            .collect()
    }

    /// Insert SVG asks for the file, then places it: X, Y and Scale move and size the drawing
    /// before OK adds it, in one undo step.
    #[test]
    fn a_picked_svg_is_placed_and_scaled_before_it_is_added() {
        let mut h = Harness::new();
        let path = svg_file("plate.svg");
        let picked = path.clone();
        h.app.services.pick_open = Some(Box::new(move |_| Box::pin(std::future::ready(Some(picked.clone())))));
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        h.app.start("sketch.insert_svg");
        // The drawing is read beside the window: wait for it, bounded, so a lost answer still fails.
        for _ in 0..500 {
            h.frame();
            if h.app.dialog.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("no placement: {:?}", h.app.status) };
        assert_eq!((p.path.as_str(), p.x, p.y, p.scale, p.angle, p.natural), (path.as_str(), 0.0, 0.0, 1.0, 0.0, Some((20.0, 10.0))));
        h.settle();
        let scale = "dialog:insert:scale";
        if handle_at(scale).is_none() {
            let body = crate::scenario::rect_of("dialog:body:viewport").expect("tool body");
            let field = crate::scenario::rect_of(scale).expect("the scale is drawn");
            let point = body.center();
            let delta = if field.center().y < point.y { 200 } else { -200 };
            h.call("ui.scroll", json!({"x":point.x,"y":point.y,"delta":delta}));
        }
        h.step(&json!({"until":{"shown_handles":[scale]}})).expect("the Scale control can be reached by scrolling");
        assert!(lines(&h).is_empty(), "nothing is added before OK");
        // The drawing is previewed where it would go.
        h.step(&json!({"until": {"count": {"name": "sketch_preview_curves", "value": 4}}})).unwrap();
        if let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            (p.x, p.y, p.scale) = (5.0, -3.0, 2.0);
        }
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let pts: Vec<_> = lines(&h).into_iter().flat_map(|(a, b)| [a, b]).collect();
        assert_eq!(pts.len(), 8, "the rectangle's four lines");
        let (lo_x, hi_x) = pts.iter().fold((f64::MAX, f64::MIN), |(l, u), p| (l.min(p.x), u.max(p.x)));
        let (lo_y, hi_y) = pts.iter().fold((f64::MAX, f64::MIN), |(l, u), p| (l.min(p.y), u.max(p.y)));
        assert!((hi_x - lo_x - 40.0).abs() < 1e-6 && (hi_y - lo_y - 20.0).abs() < 1e-6, "twice its size: {lo_x}..{hi_x} × {lo_y}..{hi_y}");
        assert!(((lo_x + hi_x) / 2.0 - 5.0).abs() < 1e-6, "its middle is at X: {lo_x}..{hi_x}");
        assert!(((lo_y + hi_y) / 2.0 + 3.0).abs() < 1e-6, "its middle is at Y: {lo_y}..{hi_y}");
        h.app.run("edit.undo", json!({})).unwrap();
        h.settle();
        assert!(lines(&h).is_empty(), "one undo removes the drawing");
    }

    /// The preview is imported once, as drawn with its middle at the sketch's origin, and put
    /// down by the window's placement as it is drawn: changing X, Y, scale or angle starts no
    /// import and no evaluation, and the drawing moves at once (docs/perf.md).
    #[test]
    fn the_preview_is_imported_once_and_moved_to_the_placement() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_svg", svg_file("placed-once.svg"));
        h.frames(4);
        h.step(&json!({"until": {"count": {"name": "sketch_preview_curves", "value": 4}}})).unwrap();
        h.frame();
        let bounds = h.app.preview.bounds;
        assert!((bounds.min.x + 10.0).abs() < 1e-6 && (bounds.max.x - 10.0).abs() < 1e-6, "as drawn, about the origin: {bounds:?}");
        assert!((bounds.min.y + 5.0).abs() < 1e-6 && (bounds.max.y - 5.0).abs() < 1e-6, "as drawn, about the origin: {bounds:?}");
        let last = h.app.preview.ms;
        if let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            (p.x, p.y, p.scale, p.angle) = (5.0, -3.0, 2.0, 90.0);
        }
        h.frame();
        assert!(!h.app.preview.busy, "the preview is not imported again");
        assert_eq!(h.app.preview.ms, last, "no preview was computed for the new placement");
        assert_eq!(h.app.preview.sketches.len(), 1, "the drawing it has stays up");
        assert_eq!(h.app.preview.sketches[0].curves.len(), 4);
        // Twice its size, turned a quarter, its middle at (5, -3): 40 x 20 mm about the origin
        // then moved there.
        let bounds = h.app.preview.bounds;
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(near(bounds.min.x, -5.0) && near(bounds.max.x, 15.0), "placed: {bounds:?}");
        assert!(near(bounds.min.y, -23.0) && near(bounds.max.y, 17.0), "placed: {bounds:?}");
        // OK adds the drawing there, the same placement the preview showed.
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        let pts: Vec<_> = lines(&h).into_iter().flat_map(|(a, b)| [a, b]).collect();
        let (lo_x, hi_x) = pts.iter().fold((f64::MAX, f64::MIN), |(l, u), p| (l.min(p.x), u.max(p.x)));
        let (lo_y, hi_y) = pts.iter().fold((f64::MAX, f64::MIN), |(l, u), p| (l.min(p.y), u.max(p.y)));
        assert!(near(hi_x - lo_x, 20.0) && near(hi_y - lo_y, 40.0), "turned: {lo_x}..{hi_x} x {lo_y}..{hi_y}");
        assert!(near((lo_x + hi_x) / 2.0, 5.0) && near((lo_y + hi_y) / 2.0, -3.0), "placed: {lo_x}..{hi_x}, {lo_y}..{hi_y}");
    }

    /// The preview's command imports the drawing as drawn (its middle at the sketch's origin),
    /// while OK's keeps the placement: the window moves the preview instead of importing again.
    #[test]
    fn the_preview_command_imports_the_drawing_as_drawn() {
        let p = Place {
            command: "sketch.insert_svg".into(),
            destination: Destination::Insert,
            path: "x.svg".into(),
            x: 5.0,
            y: -3.0,
            z: 0.0,
            text_sketch: false,
            scale: 2.0,
            angle: 90.0,
            flip_x: false,
            flip_y: false,
            natural: Some((20.0, 10.0)),
            middle: Some((10.0, 5.0)),
            align: Align::Middle,
            dpi: DEFAULT_DPI,
            measured_dpi: DEFAULT_DPI,
            simplify: 0.0,
            group: false,
            three_d: false,
            dropped: false,
            auto: false,
            auto_value: None,
        };
        let mut p = p;
        p.simplify = 0.2;
        let mut shown = commands(&p).unwrap();
        assert_eq!(shown[0].1["at"], json!([5.0, -3.0]));
        preview_placement(&p, &mut shown);
        assert_eq!(shown[0].1["at"], json!([0.0, 0.0]));
        assert_eq!(shown[0].1["scale"], json!(1.0));
        assert_eq!(shown[0].1["angle"], json!(0.0));
        assert_eq!(shown[0].1["align"], json!("center"));
        // Simplifying is not a placement: the preview imports the drawing at the window's
        // distance, as OK does (measured on the drawing, so the same at any scale).
        assert_eq!(shown[0].1["simplify"], json!(0.2));
        // The preview imports at scale 1, where the confirmed command's placed-mm join tolerance
        // cannot be reproduced: it keeps every end as drawn instead of showing a join the sketch
        // may not make.
        assert_eq!(shown[0].1["tolerance"], json!(MIN_TOLERANCE_MM));
        // The command OK runs is untouched.
        let ok = commands(&p).unwrap();
        assert_eq!(ok[0].1["at"], json!([5.0, -3.0]));
        assert_eq!(ok[0].1["scale"], json!(2.0));
        assert_eq!(ok[0].1["angle"], json!(90.0));
        assert!(ok[0].1.get("tolerance").is_none(), "OK keeps the command's own default: {}", ok[0].1);
    }

    /// A point of the drawing moves exactly as `sketch.insert_svg`'s placement moves it, and a
    /// piece keeps its kind (an arc's sweep, a conic's weight).
    #[test]
    fn the_placement_moves_a_point_and_a_piece_as_the_import_does() {
        use cad_values::Seg2;
        let p = Place {
            command: "sketch.insert_svg".into(),
            destination: Destination::Insert,
            path: "x.svg".into(),
            x: 5.0,
            y: -3.0,
            z: 0.0,
            text_sketch: false,
            scale: 2.0,
            angle: 90.0,
            flip_x: false,
            flip_y: false,
            natural: None,
            middle: None,
            align: Align::Middle,
            dpi: DEFAULT_DPI,
            measured_dpi: DEFAULT_DPI,
            simplify: 0.0,
            group: false,
            three_d: false,
            dropped: false,
            auto: false,
            auto_value: None,
        };
        let q = placed(cad_values::Vec2::new(10.0, 5.0), &p);
        assert!((q.x + 5.0).abs() < 1e-9 && (q.y - 17.0).abs() < 1e-9, "twice, a quarter turn, then moved: {q:?}");
        let arc = Seg2::Arc { center: cad_values::Vec2::new(0.0, 0.0), radius: 3.0, start: 0.0, sweep: 1.5 };
        match placed_seg(arc, &p) {
            Seg2::Arc { center, radius, start, sweep } => {
                assert!((center.x - 5.0).abs() < 1e-9 && (center.y + 3.0).abs() < 1e-9);
                assert!((radius - 6.0).abs() < 1e-9 && (start - std::f64::consts::FRAC_PI_2).abs() < 1e-9 && (sweep - 1.5).abs() < 1e-9);
            }
            other => panic!("an arc stays an arc: {other:?}"),
        }
        let conic = Seg2::Conic { a: cad_values::Vec2::ZERO, apex: cad_values::Vec2::new(1.0, 1.0), b: cad_values::Vec2::new(2.0, 0.0), w: 0.5 };
        match placed_seg(conic, &p) {
            Seg2::Conic { w, .. } => assert!((w - 0.5).abs() < 1e-12, "a conic keeps its weight"),
            other => panic!("a conic stays a conic: {other:?}"),
        }
    }

    fn dense_arc_svg(name: &str) -> String {
        dense_arc_svg_n(name, 800)
    }

    /// The drawing is read beside the window: the operations panel shows it, and the placement
    /// window opens on the file's size when it is done.
    #[test]
    fn the_drawing_is_read_beside_the_window() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        start(&mut h.app, "sketch.insert_svg", dense_arc_svg("read-beside.svg"));
        assert!(h.app.dialog.is_none(), "the window waits for the read");
        let read = h.app.insert_read.as_ref().expect("the read is under way");
        let key = format!("insert_read:{}", read.serial);
        let rows = crate::operations::current(&h.app);
        assert!(rows.iter().any(|r| r.key == key && r.label.contains("read-beside.svg")), "the operations panel shows it: {rows:?}");
        for _ in 0..900 {
            h.frame();
            if h.app.dialog.is_some() {
                break;
            }
        }
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("no placement: {:?}", h.app.status) };
        assert_eq!(p.natural, Some((20.0, 10.0)), "the window opens on the file's size");
        assert!(h.app.insert_read.is_none(), "the row is gone once the window opens");
    }

    /// A read cancelled from the operations panel only drops its answer: no window opens.
    #[test]
    fn a_cancelled_read_opens_no_window() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        start(&mut h.app, "sketch.insert_svg", dense_arc_svg("read-cancel.svg"));
        let key = format!("insert_read:{}", h.app.insert_read.as_ref().expect("under way").serial);
        let reply = h.call("ui.operations", json!({"cancel": key}));
        assert_eq!(reply["result"]["cancelled"], json!(key), "{reply}");
        // `call` settles the app: the worker finished meanwhile, and its answer must have been
        // dropped rather than opening the window.
        assert!(h.app.insert_read.is_none(), "the read finished and left");
        assert!(h.app.dialog.is_none(), "a cancelled read opens no window");
    }

    /// A second pick replaces the read still under way: the first is recorded as cancelled and
    /// only the second opens a window.
    #[test]
    fn a_second_pick_records_the_first_read_as_cancelled() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        start(&mut h.app, "sketch.insert_svg", dense_arc_svg("first-pick.svg"));
        let first = format!("insert_read:{}", h.app.insert_read.as_ref().expect("under way").serial);
        start(&mut h.app, "sketch.insert_svg", dense_arc_svg("second-pick.svg"));
        let reply = h.call("ui.operations", json!({}));
        let finished = reply["result"]["finished"].as_array().cloned().unwrap_or_default();
        let ended: Vec<(String, String)> = finished
            .iter()
            .map(|f| (f["key"].as_str().unwrap_or_default().to_string(), f["outcome"].as_str().unwrap_or_default().to_string()))
            .collect();
        assert!(ended.iter().any(|(key, outcome)| *key == first && outcome == "cancelled"), "the replaced read says it ended: {finished:?}");
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("the second pick opens a window") };
        assert_eq!(p.path, svg_file("second-pick.svg"), "the window is the second pick's");
    }

    /// Typing a distance is the person's: Auto lets go of it, and its value is the one typed.
    #[test]
    fn typing_a_distance_turns_auto_off() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_svg", dense_arc_svg_n("typed-distance.svg", 25_000));
        h.frames(2);
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("no placement") };
        assert!(p.auto && p.simplify > 0.0, "Auto opens on: {}", p.simplify);
        h.step(&json!({"click": {"handle": "dialog:insert:simplify"}})).unwrap();
        h.frame();
        h.step(&json!({"text": "0.5"})).unwrap();
        h.frame();
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("the window stays") };
        assert!(!p.auto, "the typed distance is not Auto's");
        assert!((p.simplify - 0.5).abs() < 1e-9, "the distance typed: {}", p.simplify);
    }

    /// OK waits while another Resolution is being measured: the distance shown is fitted at the
    /// old one until the file is read again at the new one.
    #[test]
    fn ok_waits_for_a_new_resolutions_fit() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_svg", dense_arc_svg_n("resolution-fit.svg", 25_000));
        h.frames(2);
        let measured = |h: &Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::InsertDrawing(p)) => Some((p.dpi, p.measured_dpi)),
            _ => None,
        };
        assert_eq!(measured(&h), Some((DEFAULT_DPI, DEFAULT_DPI)), "measured at 96 dpi to start");
        if let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            p.dpi = 72.0;
        }
        h.frame();
        assert_eq!(crate::scenario::count_of("dialog:ok:enabled"), Some(0.0), "OK waits for the fit at 72 dpi");
        for _ in 0..600 {
            h.frame();
            if measured(&h) == Some((72.0, 72.0)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frame();
        assert_eq!(measured(&h), Some((72.0, 72.0)), "the file was measured at 72 dpi");
        assert_eq!(crate::scenario::count_of("dialog:ok:enabled"), Some(1.0), "OK is back with the new fit");
    }

    /// A read whose sketch was finished meanwhile opens nothing: the answer arrives after the
    /// interaction it was for is over.
    #[test]
    fn a_read_that_finishes_after_the_sketch_opens_no_window() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        start(&mut h.app, "sketch.insert_svg", dense_arc_svg("read-then-finish.svg"));
        h.app.run("sketch.finish", json!({})).unwrap();
        h.settle();
        for _ in 0..500 {
            h.frame();
            if h.app.insert_read.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frames(2);
        assert!(h.app.insert_read.is_none(), "the read finished and left");
        assert!(h.app.dialog.is_none(), "the finished sketch's read opens no window");
    }

    /// A read that finishes while another dialog is open keeps that dialog: it is dropped, not
    /// put over it.
    #[test]
    fn a_read_that_finishes_beside_another_dialog_keeps_that_dialog() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        start(&mut h.app, "sketch.insert_svg", dense_arc_svg("read-beside-dialog.svg"));
        open(&mut h.app, "sketch.insert_svg", svg_file("other.svg"));
        let before = h.app.dialog.as_ref().map(|d| d.kind.clone());
        for _ in 0..500 {
            h.frame();
            if h.app.insert_read.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frames(2);
        assert!(h.app.insert_read.is_none(), "the read finished and left");
        let after = h.app.dialog.as_ref().map(|d| d.kind.clone());
        let Some(Kind::InsertDrawing(p)) = after else { panic!("the other window was lost") };
        assert_eq!(p.path, svg_file("other.svg"), "the window open is the one that was there");
        assert!(matches!(before, Some(Kind::InsertDrawing(_))));
    }

    /// A drawing with more edges than the largest sketch takes opens with a Simplify distance
    /// the window shows, so it can come in without a person guessing one.
    #[test]
    fn a_drawing_past_the_sketch_limit_opens_with_a_simplify_distance() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_svg", dense_arc_svg_n("dense-past-limit.svg", 25_000));
        h.frames(2);
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("no placement: {:?}", h.app.status) };
        assert!(p.simplify > 0.0 && p.simplify <= MAX_SIMPLIFY_MM, "a Simplify distance is offered: {}", p.simplify);
        assert!(p.auto && p.auto_value == Some(p.simplify), "it is the engine's Auto distance: {}", p.simplify);
        assert!(handle_at("dialog:insert:auto").is_some(), "the Auto box is drawn");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let n = lines(&h).len();
        assert!(n > 0 && n <= solidcraft_engine::sketch::limits::DEFAULT_POINTS, "the drawing comes in: {n}");
    }

    /// Auto owns the distance: turning it off keeps the number the engine set and lets it be
    /// lowered by hand; turning it back on restores the engine's fit.
    #[test]
    fn turning_auto_off_keeps_the_distance_it_set() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_svg", dense_arc_svg_n("auto-off.svg", 25_000));
        h.frames(2);
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("no placement: {:?}", h.app.status) };
        let auto = p.simplify;
        assert!(p.auto && auto > 0.0, "Auto opens on: {}", p.simplify);
        h.step(&json!({"click": {"handle": "dialog:insert:auto"}})).unwrap();
        h.frame();
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("the window stays") };
        assert!(!p.auto, "Auto is off");
        assert_eq!(p.simplify, auto, "the distance it set is kept");
        if let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            p.simplify = 0.5;
        }
        h.frame();
        h.step(&json!({"click": {"handle": "dialog:insert:auto"}})).unwrap();
        h.frame();
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("the window stays") };
        assert!(p.auto && p.simplify == auto, "Auto back on restores the fit: {} vs {auto}", p.simplify);
    }

    /// The Simplify distance starts at 0 for a drawing the sketch takes as drawn, is drawn as a
    /// field, and reaches the import: OK then follows the outline with fewer edges.
    #[test]
    fn the_simplify_distance_reaches_the_import() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_svg", dense_arc_svg("dense-arc.svg"));
        h.frames(4);
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("no placement: {:?}", h.app.status) };
        assert_eq!(p.simplify, 0.0, "800 edges fit a sketch as drawn");
        assert!(handle_at("dialog:insert:simplify").is_some(), "the Simplify field is drawn");
        if let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            p.simplify = 0.05;
        }
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let n = lines(&h).len();
        assert!(n > 1 && n < 100, "the dense arc comes in with far fewer edges: {n}");
    }

    /// #22057: placed by its file origin, a drawing keeps the coordinates it was drawn at: a
    /// rectangle drawn at x 30 to 50 lands at x 30 to 50, not centred on the sketch origin.
    #[test]
    fn placed_by_the_file_origin_a_drawing_keeps_its_coordinates() {
        let dir = std::env::temp_dir().join(format!("solidcraft-insert-origin-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("offset.svg");
        std::fs::write(&path, r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="30" y="20" width="20" height="10"/></svg>"#)
            .unwrap();
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_svg", path.to_string_lossy().to_string());
        h.frames(2);
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the placement is open") };
        assert_eq!(p.align, Align::Middle, "it opens on the middle, as before");
        assert_eq!(commands(p).unwrap()[0].1["align"], "center");
        h.step(&json!({"click": {"handle": "dialog:insert:origin"}})).unwrap();
        h.frames(2);
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("still open") };
        assert_eq!(p.align, Align::Origin);
        assert_eq!(commands(p).unwrap()[0].1["align"], "origin");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let pts: Vec<_> = lines(&h).into_iter().flat_map(|(a, b)| [a, b]).collect();
        let (lo_x, hi_x) = pts.iter().fold((f64::MAX, f64::MIN), |(l, u), p| (l.min(p.x), u.max(p.x)));
        assert!((lo_x - 30.0).abs() < 1e-6 && (hi_x - 50.0).abs() < 1e-6, "where it was drawn: {lo_x}..{hi_x}");
    }

    /// The width in millimetres sets the scale, and the angle turns the drawing about its middle.
    #[test]
    fn a_width_and_an_angle_size_and_turn_the_drawing_about_its_middle() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_svg", svg_file("turned.svg"));
        h.frames(2);
        assert!(handle_at("dialog:insert:width").is_some() && handle_at("dialog:insert:angle").is_some(), "the new fields are drawn");
        if let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            let (nw, _) = p.natural.unwrap();
            // 40 mm wide, as the Width field sets it, turned a quarter, middle at (5, -3).
            p.scale = 40.0 / nw;
            (p.x, p.y, p.angle) = (5.0, -3.0, 90.0);
        }
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none());
        let pts: Vec<_> = lines(&h).into_iter().flat_map(|(a, b)| [a, b]).collect();
        let (lo_x, hi_x) = pts.iter().fold((f64::MAX, f64::MIN), |(l, u), p| (l.min(p.x), u.max(p.x)));
        let (lo_y, hi_y) = pts.iter().fold((f64::MAX, f64::MIN), |(l, u), p| (l.min(p.y), u.max(p.y)));
        assert!((hi_x - lo_x - 20.0).abs() < 1e-6 && (hi_y - lo_y - 40.0).abs() < 1e-6, "turned: {lo_x}..{hi_x} x {lo_y}..{hi_y}");
        assert!(((lo_x + hi_x) / 2.0 - 5.0).abs() < 1e-6 && ((lo_y + hi_y) / 2.0 + 3.0).abs() < 1e-6, "about its middle");
    }

    /// The Keep Z box is offered for a DXF only, opens off, and makes OK ask for a 3D import; the
    /// preview asks for the same 3D import, at the origin, and [`placed_3d`] moves it.
    #[test]
    fn keep_z_asks_for_a_3d_import_of_a_dxf() {
        let mut h = Harness::new();
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n30\n0\n11\n10\n21\n0\n31\n7\n0\nENDSEC\n0\nEOF\n";
        open(&mut h.app, "sketch.insert_dxf", svg_text_file("keep-z.dxf", dxf));
        h.frames(4);
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the placement is open") };
        assert!(!p.three_d, "it opens off");
        assert!(commands(p).unwrap()[0].1.get("three_d").is_none(), "and asks for no 3D import");
        assert!(handle_at("dialog:insert:z").is_none(), "a flat import has no Z field");
        h.step(&json!({"click": {"handle": "dialog:insert:three_d"}})).unwrap();
        h.frames(2);
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("still open") };
        assert!(p.three_d, "the box is ticked");
        assert!(handle_at("dialog:insert:z").is_some(), "Keep Z offers a Z field");
        let mut with_z = p.clone();
        with_z.z = -1978.0;
        assert_eq!(commands(&with_z).unwrap()[0].1["at_z"], json!(-1978.0));
        let mut shown = commands(&p).unwrap();
        assert_eq!(shown[0].1["three_d"], json!(true));
        preview_placement(&p, &mut shown);
        assert_eq!(shown[0].1["three_d"], json!(true), "the preview is the 3D import: {}", shown[0].1);
        assert_eq!(shown[0].1["at_z"], json!(0.0), "imported where the drawing is, moved by the Z box: {}", shown[0].1);
        // The preview draws the 3D line with its height, then puts it where the window has it.
        h.step(&json!({"until": {"count": {"name": "sketch_preview_curves", "value": 1}}})).unwrap();
        assert!(h.app.preview.sketches.iter().any(|s| s.wires.len() == 1), "the 3D line is previewed");
        let mut moved = p.clone();
        (moved.x, moved.y, moved.z, moved.scale) = (5.0, -3.0, -100.0, 2.0);
        let end = placed_3d(cad_values::Vec3::new(10.0, 0.0, 7.0), &moved);
        assert!((end.x - 25.0).abs() < 1e-9 && (end.y + 3.0).abs() < 1e-9 && (end.z + 86.0).abs() < 1e-9, "{end:?}");
        // An SVG has no Z: no box.
        h.step(&json!({"key": "Escape"})).unwrap();
        open(&mut h.app, "sketch.insert_svg", svg_file("no-keep-z.svg"));
        h.frames(4);
        assert!(handle_at("dialog:insert:three_d").is_none(), "an SVG offers no Keep Z box");
    }

    /// The text box is offered for a DXF only, opens off, makes OK ask for the text in a sketch of
    /// its own, and leaves the preview as it was.
    #[test]
    fn text_in_its_own_sketch_is_asked_for_by_a_box_of_a_dxf() {
        let mut h = Harness::new();
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n10\n21\n0\n0\nENDSEC\n0\nEOF\n";
        open(&mut h.app, "sketch.insert_dxf", svg_text_file("own-text.dxf", dxf));
        h.frames(4);
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the placement is open") };
        assert!(!p.text_sketch, "it opens off");
        assert!(commands(p).unwrap()[0].1.get("text_sketch").is_none());
        h.step(&json!({"click": {"handle": "dialog:insert:text_sketch"}})).unwrap();
        h.frames(2);
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("still open") };
        assert!(p.text_sketch, "the box is ticked");
        let mut shown = commands(&p).unwrap();
        assert_eq!(shown[0].1["text_sketch"], json!(true));
        preview_placement(&p, &mut shown);
        assert!(shown[0].1.get("text_sketch").is_none(), "the preview is the drawing's curves: {}", shown[0].1);
        h.step(&json!({"key": "Escape"})).unwrap();
        open(&mut h.app, "sketch.insert_svg", svg_file("no-own-text.svg"));
        h.frames(4);
        assert!(handle_at("dialog:insert:text_sketch").is_none(), "an SVG offers no such box");
    }

    /// #22102: the Insert as group box makes OK bring the drawing in as one group, its origin at
    /// X and Y and its axis along the angle; the preview still shows the drawing alone and moves
    /// it without importing it again.
    #[test]
    fn insert_as_group_brings_the_drawing_in_as_one_group() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_svg", svg_file("as-group.svg"));
        h.frames(4);
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the placement is open") };
        assert!(!p.group, "it opens off");
        assert!(commands(p).unwrap()[0].1.get("group").is_none(), "and asks for no group");
        h.step(&json!({"click": {"handle": "dialog:insert:group"}})).unwrap();
        h.frames(2);
        let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("still open") };
        assert!(p.group, "the box is ticked");
        let mut shown = commands(&p).unwrap();
        assert_eq!(shown[0].1["group"], json!(true));
        preview_placement(&p, &mut shown);
        assert!(shown[0].1.get("group").is_none(), "the preview is the drawing alone: {}", shown[0].1);
        h.step(&json!({"until": {"count": {"name": "sketch_preview_curves", "value": 4}}})).unwrap();
        h.frame();
        let last = h.app.preview.ms;
        if let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            (p.x, p.y, p.angle) = (5.0, -3.0, 30.0);
        }
        h.frame();
        assert!(!h.app.preview.busy && h.app.preview.ms == last, "the preview is moved, not imported again");
        assert_eq!(h.app.preview.sketches[0].curves.len(), 4);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let st = h.app.session.world_state().unwrap();
        let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert_eq!(sk.groups.len(), 1);
        assert_eq!(sk.groups[0].curves.len(), 4, "the rectangle's four lines");
        let axis = sk.curve_index(&sk.groups[0].axis).unwrap();
        let Some(solidcraft_engine::sketch::Shape::Line { a, b }) = sk.shape(axis) else { panic!("the axis is a line") };
        assert!(a.dist(Vec2::new(5.0, -3.0)) < 1e-6, "the origin is the drawing's middle, at X and Y: {a:?}");
        assert!(((b - a).angle() - 30f64.to_radians()).abs() < 1e-9, "along the angle: {:?}", b - a);
        h.app.run("edit.undo", json!({})).unwrap();
        h.settle();
        assert!(lines(&h).is_empty(), "one undo removes the drawing and its group");
    }

    /// The drawing's handles in the viewport edit the same values: a corner scales about the
    /// opposite one, the box moves, and the knob turns.
    #[test]
    fn the_handles_in_the_viewport_scale_move_and_turn_the_drawing() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_svg", svg_file("handles.svg"));
        h.frames(4);
        let place = |h: &Harness| match h.app.dialog.as_ref().map(|d| d.kind.clone()) {
            Some(Kind::InsertDrawing(p)) => p,
            other => panic!("no placement: {other:?}"),
        };
        // The corner at (+10, +5) dragged to (+30, +15): twice the size, the corner at (-10, -5) stays.
        h.step(&json!({"drag": [{"handle": "insert:handle:3"}, {"world": [30, 15, 0]}]})).unwrap();
        h.frames(3);
        let p = place(&h);
        assert!((p.scale - 2.0).abs() < 0.05, "scaled: {}", p.scale);
        assert!((p.x - 10.0).abs() < 0.5 && (p.y - 5.0).abs() < 0.5, "about the far corner: {}, {}", p.x, p.y);
        // The box dragged by its middle by (+5, -4).
        let (x, y) = (p.x, p.y);
        h.step(&json!({"drag": [{"world": [x, y, 0]}, {"world": [x + 5.0, y - 4.0, 0]}]})).unwrap();
        h.frames(3);
        let p = place(&h);
        assert!((p.x - x - 5.0).abs() < 0.5 && (p.y - y + 4.0).abs() < 0.5, "moved: {}, {}", p.x, p.y);
        // The knob above the box, dragged to the left of the middle: a quarter turn.
        h.step(&json!({"drag": [{"handle": "insert:handle:5"}, {"world": [p.x - 30.0, p.y, 0]}]})).unwrap();
        h.frames(3);
        assert!((place(&h).angle - 90.0).abs() < 2.0, "turned: {}", place(&h).angle);
    }

    #[test]
    fn camera_drags_over_a_dxf_preview_keep_its_placement() {
        use solidcraft_engine::geom::Vec3Geom as _;

        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        let path = h.dir.join("diagonal.dxf");
        std::fs::write(&path, "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n20\n21\n10\n0\nENDSEC\n0\nEOF\n").unwrap();
        open(&mut h.app, "sketch.insert_dxf", path.to_string_lossy().into_owned());
        h.frames(4);
        let placement = |h: &Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::InsertDrawing(p)) => (p.x, p.y, p.scale, p.angle),
            other => panic!("no placement: {other:?}"),
        };
        let before = placement(&h);
        for (button, modifier) in [("middle", "shift"), ("left", "ctrl"), ("left", "space")] {
            h.step(&json!({"camera": {"yaw": 0.0, "pitch": 1.2}})).unwrap();
            h.settle();
            let camera = h.app.cam;
            let at = handle_at("insert:handle:3").expect("DXF corner");
            if modifier == "space" {
                h.step(&json!({"key": "Space", "pressed": true})).unwrap();
            }
            h.step(&json!({"call": "ui.drag", "params": {
                "x0": at.x, "y0": at.y, "x1": at.x + 60.0, "y1": at.y + 40.0,
                "button": button, "shift": modifier == "shift", "ctrl": modifier == "ctrl", "steps": 12
            }}))
            .unwrap();
            if modifier == "space" {
                h.step(&json!({"key": "Space", "pressed": false})).unwrap();
                assert!(h.app.cam.target.dist(camera.target) > 1.0, "Space + drag pans");
            } else {
                assert!(h.app.cam.back().dist(camera.back()) > 0.01, "{modifier} + {button} orbits");
            }
            assert_eq!(placement(&h), before, "camera drag changed the DXF placement");
        }
    }

    /// An SVG is read at 96 dpi unless the Resolution row says otherwise, and only an SVG has the
    /// row (#20240): the command carries `dpi` only when it is not the default.
    #[test]
    fn an_svg_is_placed_at_the_resolution_it_was_drawn_at() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_svg", svg_file("dpi.svg"));
        h.frames(2);
        assert!(handle_at("dialog:insert:dpi").is_some(), "the resolution is drawn for an SVG");
        let svg = Place {
            command: "sketch.insert_svg".into(),
            destination: Destination::Insert,
            path: "a.svg".into(),
            x: 0.0,
            y: 0.0,
            z: 0.0,
            text_sketch: false,
            scale: 1.0,
            angle: 0.0,
            flip_x: false,
            flip_y: false,
            natural: None,
            dpi: DEFAULT_DPI,
            measured_dpi: DEFAULT_DPI,
            simplify: 0.0,
            auto: false,
            auto_value: None,
            middle: None,
            align: Align::Middle,
            group: false,
            three_d: false,
            dropped: false,
        };
        assert!(commands(&svg).unwrap()[0].1.get("dpi").is_none(), "96 dpi is what the command does without one");
        assert_eq!(commands(&Place { dpi: 72.0, ..svg.clone() }).unwrap()[0].1["dpi"], json!(72.0));
        for bad in [0.0, 0.5, 20000.0, f64::NAN] {
            assert!(commands(&Place { dpi: bad, ..svg.clone() }).is_err(), "{bad}");
        }
        let dxf = Place { command: "sketch.insert_dxf".into(), dpi: 72.0, ..svg };
        assert!(commands(&dxf).unwrap()[0].1.get("dpi").is_none(), "a DXF has no pixels");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_dxf", svg_file("dpi.dxf"));
        h.frames(2);
        assert!(handle_at("dialog:insert:dpi").is_none(), "no resolution for a DXF");
    }

    /// A new Resolution measures the file again, beside the window.
    #[test]
    fn flip_toggles_preview_and_send_flags_for_svg_only() {
        use cad_values::Seg2;
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_svg", svg_file("flip.svg"));
        h.frames(2);
        assert!(handle_at("dialog:insert:flip_x").is_some(), "flip horizontal is drawn for an SVG");
        assert!(handle_at("dialog:insert:flip_y").is_some(), "flip vertical is drawn for an SVG");
        let base = Place {
            command: "sketch.insert_svg".into(),
            destination: Destination::Insert,
            path: "a.svg".into(),
            x: 5.0,
            y: -3.0,
            z: 0.0,
            text_sketch: false,
            scale: 2.0,
            angle: 30.0,
            flip_x: false,
            flip_y: false,
            natural: Some((20.0, 10.0)),
            middle: Some((10.0, 5.0)),
            align: Align::Middle,
            dpi: DEFAULT_DPI,
            measured_dpi: DEFAULT_DPI,
            simplify: 0.0,
            auto: false,
            auto_value: None,
            group: false,
            three_d: false,
            dropped: false,
        };
        assert!(commands(&base).unwrap()[0].1.get("flip_x").is_none());
        assert!(commands(&base).unwrap()[0].1.get("flip_y").is_none());
        let flipped = Place { flip_x: true, flip_y: true, ..base.clone() };
        let ok = commands(&flipped).unwrap();
        assert_eq!(ok[0].1["flip_x"], json!(true));
        assert_eq!(ok[0].1["flip_y"], json!(true));
        let mut shown = ok.clone();
        preview_placement(&flipped, &mut shown);
        assert!(shown[0].1.get("flip_x").is_none() && shown[0].1.get("flip_y").is_none(), "preview flips without re-importing");
        let dxf = Place { command: "sketch.insert_dxf".into(), ..flipped };
        assert!(commands(&dxf).unwrap()[0].1.get("flip_x").is_none());
        assert!(commands(&dxf).unwrap()[0].1.get("flip_y").is_none());

        // Check point and arc transforms for all 4 flip combinations at angle = 30°.
        let arc = Seg2::Arc { center: cad_values::Vec2::ZERO, radius: 3.0, start: 0.0, sweep: std::f64::consts::FRAC_PI_2 };
        let rot = 30.0_f64.to_radians();
        for (fx, fy, want_mid_angle) in [
            (false, false, rot + std::f64::consts::FRAC_PI_4),
            (true, false, rot + 3.0 * std::f64::consts::FRAC_PI_4),
            (false, true, rot - std::f64::consts::FRAC_PI_4),
            (true, true, rot + 5.0 * std::f64::consts::FRAC_PI_4),
        ] {
            let p = Place { flip_x: fx, flip_y: fy, ..base.clone() };
            let q = placed(cad_values::Vec2::new(2.0, 1.0), &p);
            let want_local = cad_values::Vec2::new(if fx { -4.0 } else { 4.0 }, if fy { -2.0 } else { 2.0 });
            let (s, c) = rot.det_sin_cos();
            let want = cad_values::Vec2::new(5.0 + want_local.x * c - want_local.y * s, -3.0 + want_local.x * s + want_local.y * c);
            assert!(q.dist(want) < 1e-9, "flip=({fx},{fy}): {q:?} vs {want:?}");
            match placed_seg(arc, &p) {
                Seg2::Arc { center, radius, start, sweep } => {
                    assert!(center.dist(cad_values::Vec2::new(5.0, -3.0)) < 1e-9);
                    assert!((radius - 6.0).abs() < 1e-9);
                    let mid = start + sweep * 0.5;
                    let diff = (mid - want_mid_angle).rem_euclid(std::f64::consts::TAU);
                    assert!(diff < 1e-9 || (std::f64::consts::TAU - diff) < 1e-9, "flip=({fx},{fy}): mid={mid} want={want_mid_angle}");
                }
                other => panic!("expected arc, got {other:?}"),
            }
        }

        // Off-axis text anchor mirrors on single-axis flips while keeping glyph offsets unmirrored.
        let text_svg = svg_text_file(
            "flip-text.svg",
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20"><rect x="0" y="0" width="40" height="20"/><text x="30" y="5" font-size="6">Hi</text></svg>"#,
        );
        let mut s = solidcraft_engine::Session::default();
        let preview_r = s.execute("sketch.insert_svg", &json!({"path": text_svg, "align": "center", "at": [0, 0]})).unwrap();
        let preview_sk = preview_r["sketch"].as_u64().unwrap();
        let preview_anchor = {
            let st = s.model.state();
            let sk = &st.sketch(preview_sk).unwrap().sketch;
            sk.links
                .iter()
                .find_map(|l| match l.source {
                    solidcraft_engine::sketch::LinkSource::Text { at, .. } => Some(at),
                    _ => None,
                })
                .expect("preview text link")
        };
        let glyph_offset = cad_values::Vec2::new(3.0, 2.0);
        for (fx, fy) in [(true, false), (false, true), (true, true)] {
            let p = Place { path: text_svg.clone(), flip_x: fx, flip_y: fy, ..base.clone() };
            s.execute("sketch.finish", &json!({})).unwrap();
            let conf_r = s.execute("sketch.insert_svg", &commands(&p).unwrap()[0].1).unwrap();
            let conf_sk = conf_r["sketch"].as_u64().unwrap();
            let (conf_anchor, conf_angle) = {
                let st = s.model.state();
                let sk = &st.sketch(conf_sk).unwrap().sketch;
                sk.links
                    .iter()
                    .find_map(|l| match l.source {
                        solidcraft_engine::sketch::LinkSource::Text { at, angle, .. } => Some((at, angle)),
                        _ => None,
                    })
                    .expect("confirmed text link")
            };
            let prev_at = placed_text_point(preview_anchor, preview_anchor, &p);
            assert!(prev_at.dist(conf_anchor) < 1e-6, "flip=({fx},{fy}): preview anchor {prev_at:?} vs confirmed {conf_anchor:?}");
            let prev_tip = placed_text_point(preview_anchor + glyph_offset, preview_anchor, &p);
            let (sin, cos) = conf_angle.det_sin_cos();
            let want_tip = conf_anchor
                + cad_values::Vec2::new(glyph_offset.x * cos - glyph_offset.y * sin, glyph_offset.x * sin + glyph_offset.y * cos) * p.scale;
            assert!(prev_tip.dist(want_tip) < 1e-6, "flip=({fx},{fy}): preview tip {prev_tip:?} vs confirmed {want_tip:?}");
        }

        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_dxf", svg_file("flip.dxf"));
        h.frames(2);
        assert!(handle_at("dialog:insert:flip_x").is_none(), "no flip horizontal for a DXF");
        assert!(handle_at("dialog:insert:flip_y").is_none(), "no flip vertical for a DXF");
    }

    /// A new Resolution measures the file again, beside the window.
    #[test]
    fn a_new_resolution_measures_the_file_again() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        let px = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 144 72"><rect width="144" height="72"/></svg>"#;
        open(&mut h.app, "sketch.insert_svg", svg_text_file("pixels.svg", px));
        let place = |h: &mut Harness| match h.app.dialog.as_mut().map(|d| &mut d.kind) {
            Some(Kind::InsertDrawing(p)) => p.clone(),
            other => panic!("{other:?}"),
        };
        if let Some(Kind::InsertDrawing(p)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            p.dpi = 72.0;
        }
        let started = std::time::Instant::now();
        while place(&mut h).measured_dpi != 72.0 {
            assert!(started.elapsed().as_secs() < 30, "the file was never measured again");
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (w, height) = place(&mut h).natural.expect("a size");
        assert!((w - 50.8).abs() < 1e-6 && (height - 25.4).abs() < 1e-6, "{w} x {height}");
        assert!(h.app.insert_remeasure.is_none());
    }

    /// Cancel adds nothing; a bad scale is refused.
    #[test]
    fn cancelling_the_placement_adds_nothing() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        open(&mut h.app, "sketch.insert_svg", svg_file("cancel.svg"));
        h.frames(2);
        let bad = Place {
            command: "sketch.insert_svg".into(),
            destination: Destination::Insert,
            path: "x.svg".into(),
            x: 0.0,
            y: 0.0,
            z: 0.0,
            text_sketch: false,
            scale: 0.0,
            angle: 0.0,
            flip_x: false,
            flip_y: false,
            natural: None,
            dpi: DEFAULT_DPI,
            measured_dpi: DEFAULT_DPI,
            auto: false,
            auto_value: None,
            middle: None,
            align: Align::Middle,
            simplify: 0.0,
            group: false,
            three_d: false,
            dropped: false,
        };
        assert!(commands(&bad).is_err());
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none());
        assert!(lines(&h).is_empty(), "nothing added");
    }
}
