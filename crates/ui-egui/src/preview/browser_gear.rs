//! Gear preview evaluation in the browser's existing compute worker.
//! Only display data returns; the worker never replaces the live document.
use super::*;
use serde::{Deserialize, Serialize};

pub type BrowserGearOutcome = Result<BrowserGearPreview, String>;

const TOO_LARGE: &str = "gear.preview_too_large";
const UNAVAILABLE: &str = "gear.preview_unavailable";

#[derive(solidcraft_derive::SerializeJson, Deserialize)]
struct Input {
    document: String,
    commands: Vec<(String, Value)>,
    colors: Colors,
    validation: solidcraft_engine::kernel::Validation,
    active_component: u64,
    active_occurrence_path: Option<Vec<u64>>,
    pending_moves: std::collections::BTreeMap<u64, solidcraft_engine::doc::Mat>,
    visibility: solidcraft_engine::Visibility,
    param_check: String,
}

/// CPU display buffers only, with their own palette and bounds.
#[derive(solidcraft_derive::SerializeJson, Deserialize)]
pub struct BrowserGearPreview {
    palette: Vec<[u8; 4]>,
    buffers: [Vec<u8>; 8],
    replaced: Vec<String>,
    outlines: Vec<Outline>,
    bounds: Aabb3,
    error: Option<String>,
    warning: Option<String>,
}

// These display flags are deliberately not part of Mesh's saved geometry JSON.
#[derive(solidcraft_derive::SerializeJson, Deserialize)]
struct Outline {
    name: String,
    mesh: Arc<Mesh>,
    display_only_edges: bool,
    smooth_edges: Vec<bool>,
    sharp_edges: Vec<bool>,
}

struct BoundedBytes {
    bytes: std::rc::Rc<std::cell::RefCell<Vec<u8>>>,
    limit: usize,
}
impl std::io::Write for BoundedBytes {
    fn write(&mut self, source: &[u8]) -> std::io::Result<usize> {
        let mut bytes = self.bytes.try_borrow_mut().map_err(|_| std::io::Error::other(TOO_LARGE))?;
        if source.len() > self.limit.saturating_sub(bytes.len()) {
            return Err(std::io::Error::other(TOO_LARGE));
        }
        bytes.extend_from_slice(source);
        Ok(source.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn encode(value: &impl Serialize, limit: usize) -> Result<Vec<u8>, String> {
    let bytes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let out = BoundedBytes { bytes: std::rc::Rc::clone(&bytes), limit };
    solidcraft_engine::doc::json_layout::stream_compact(Box::new(out), value)
        .map_err(|error| if error.is_io() { TOO_LARGE.to_owned() } else { error.to_string() })?;
    Ok(std::rc::Rc::into_inner(bytes).map(std::cell::RefCell::into_inner).unwrap_or_default())
}

impl BrowserGearPreview {
    pub const MAX_REQUEST: usize = 2 * 1024 * 1024;
    pub const MAX_REPLY: usize = 16 * 1024 * 1024;

    fn capture(session: &Session, commands: Vec<(String, Value)>, colors: Colors) -> Result<Vec<u8>, String> {
        // Plain document JSON omits binary plugin data and preserved newer-file fields.
        // Do not display a rebuild that silently lost either source; OK still uses the live session.
        if !session.doc.plugin_data.is_empty() || session.doc.newer_file.is_some() {
            return Err(UNAVAILABLE.into());
        }
        let document = solidcraft_engine::doc::json_layout::to_compact_json(session.doc.as_ref()).map_err(|error| error.to_string())?;
        if document.len() > Self::MAX_REQUEST {
            return Err(TOO_LARGE.into());
        }
        encode(
            &Input {
                document,
                commands,
                colors,
                validation: session.validation(),
                active_component: session.active_component,
                active_occurrence_path: session.active_occurrence_path.clone(),
                pending_moves: session.pending_moves.clone(),
                visibility: session.visibility.clone(),
                param_check: session.param_check.name().to_owned(),
            },
            Self::MAX_REQUEST,
        )
    }

    pub fn run(bytes: &[u8]) -> Result<Vec<u8>, String> {
        let result = Self::compute(bytes);
        encode(&result, Self::MAX_REPLY).or_else(|error| encode(&Err::<Self, _>(error), Self::MAX_REPLY))
    }

    fn compute(bytes: &[u8]) -> BrowserGearOutcome {
        if bytes.len() > Self::MAX_REQUEST {
            return Err(TOO_LARGE.into());
        }
        let input: Input = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        if input.commands.len() != 1 || !input.commands.iter().all(|(command, _)| matches!(command.as_str(), "gear.insert" | "gear.edit")) {
            return Err("expected one gear preview command".into());
        }
        let document: solidcraft_engine::doc::Document =
            solidcraft_engine::doc::json_budget::from_str_bounded_typed(&input.document, solidcraft_engine::doc::json_budget::MAX_VALUE_MEMORY_BYTES)
                .map_err(|error| error.to_string())?;
        let mut session = Session::opened_validating(document, None, input.validation);
        session.active_component = input.active_component;
        session.active_occurrence_path = input.active_occurrence_path;
        session.pending_moves = input.pending_moves;
        session.visibility = input.visibility;
        session.param_check = solidcraft_engine::schema::ParamCheck::parse(&input.param_check).ok_or("invalid gear preview parameter mode")?;
        let built = super::compute(&session, &input.commands, input.colors)?;
        let scene = built.scene;
        Ok(Self {
            palette: scene.palette.entries().to_vec(),
            buffers: [scene.tris, scene.open_tris, scene.trans, scene.glass, scene.cut_glass, scene.lines, scene.ghost, scene.xray],
            replaced: built.replaced,
            outlines: built
                .outlines
                .into_iter()
                .map(|(name, mesh)| Outline {
                    name,
                    display_only_edges: mesh.display_only_edges,
                    smooth_edges: mesh.smooth_edges.clone(),
                    sharp_edges: mesh.sharp_edges.clone(),
                    mesh,
                })
                .collect(),
            bounds: built.bounds,
            error: built.error,
            warning: built.warning,
        })
    }

    pub fn decode_reply(bytes: &[u8]) -> BrowserGearOutcome {
        if bytes.len() > Self::MAX_REPLY {
            return Err(TOO_LARGE.into());
        }
        serde_json::from_slice(bytes).map_err(|error| error.to_string())?
    }

    fn into_built(self, colors: Colors) -> Built {
        let [tris, open_tris, trans, glass, cut_glass, lines, ghost, xray] = self.buffers;
        let mut built = super::build(&ModelState::default(), &ModelState::default(), colors);
        built.scene = GpuScene {
            palette: Arc::new(crate::gpu::Palette::with_stable(self.palette)),
            tris,
            open_tris,
            trans,
            glass,
            cut_glass,
            lines,
            ghost,
            xray,
            ..GpuScene::default()
        };
        built.replaced = self.replaced;
        built.casts = None;
        built.outlines = self
            .outlines
            .into_iter()
            .map(|Outline { name, mut mesh, display_only_edges, smooth_edges, sharp_edges }| {
                let display = Arc::make_mut(&mut mesh);
                display.display_only_edges = display_only_edges;
                display.smooth_edges = smooth_edges;
                display.sharp_edges = sharp_edges;
                (name, mesh)
            })
            .collect();
        built.bounds = self.bounds;
        built.error = self.error;
        built.warning = self.warning;
        built
    }
}

#[cfg(target_arch = "wasm32")]
#[derive(Default)]
pub(super) struct State {
    pending: Option<Pending>,
}
#[cfg(target_arch = "wasm32")]
struct Pending {
    key: u64,
    cancelled: std::rc::Rc<std::cell::Cell<bool>>,
    done: Receiver<BrowserGearOutcome>,
}
#[cfg(target_arch = "wasm32")]
impl Drop for Pending {
    fn drop(&mut self) {
        self.cancelled.set(true);
    }
}
#[cfg(target_arch = "wasm32")]
impl State {
    pub(super) fn clear(&mut self) {
        self.pending = None;
    }
}

#[cfg(target_arch = "wasm32")]
fn localized_error(error: String) -> String {
    match error.as_str() {
        TOO_LARGE | UNAVAILABLE => solidcraft_ui_text::tr_by_id(&error).to_owned(),
        _ => error,
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn update(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    let gear = app.dialog.as_ref().is_some_and(|d| matches!(&d.kind, crate::dialogs::Kind::Gear(g) if g.helix_angle != 0.0) && d.preview_enabled);
    if !gear {
        app.preview.browser_gear.clear();
        return false;
    }
    app.preview.retain_joint_pose = false;
    let colors = super::colors(app);
    let commands = match app.dialog.as_ref().map(|d| crate::dialogs::preview_commands(app, d)) {
        Some(Ok(commands)) => commands,
        Some(Err(error)) => {
            app.preview.clear();
            app.preview.error = Some(error);
            return true;
        }
        None => return false,
    };
    let key = super::job_key(&commands, app.session.revision, colors);
    app.preview.set_source(app.dialog.as_ref().and_then(|dialog| dialog.command()), app.session.revision);
    app.preview.poll_at(key, None, crate::now_ms());
    if app.preview.browser_gear.pending.as_ref().is_some_and(|pending| pending.key != key) {
        app.preview.browser_gear.clear();
    }
    if let Some(pending) = &app.preview.browser_gear.pending {
        let result = match pending.done.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Disconnected) => Some(Err(UNAVAILABLE.into())),
            Err(TryRecvError::Empty) => None,
        };
        if let Some(result) = result {
            app.preview.browser_gear.clear();
            app.preview.apply(key, result.map(|preview| preview.into_built(colors)).map_err(localized_error));
        }
    }
    if app.preview.shown_key != Some(key) && app.preview.browser_gear.pending.is_none() {
        if let Some(host) = &app.browser_form_check {
            if !host.preview_busy() {
                let cancelled = std::rc::Rc::new(std::cell::Cell::new(false));
                let (finished, done) = std::sync::mpsc::channel();
                let submitted = BrowserGearPreview::capture(&app.session, commands, colors)
                    .and_then(|request| host.submit_gear_preview(request, cancelled.clone(), finished, ctx));
                match submitted {
                    Ok(()) => {
                        app.preview.started = crate::now_ms();
                        app.preview.browser_gear.pending = Some(Pending { key, cancelled, done });
                    }
                    Err(error) => app.preview.apply(key, Err(localized_error(error))),
                }
            }
        } else {
            app.preview.apply(key, Err(localized_error(UNAVAILABLE.into())));
        }
    }
    app.preview.busy = app.preview.browser_gear.pending.is_some() || app.preview.shown_key != Some(key);
    if app.preview.busy {
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_gear_preview_builds_twisted_teeth_without_changing_the_design() {
        let session = Session::default();
        let original = session.doc.clone();
        let colors = Colors::from_tokens(&Tokens::get());
        for params in [
            serde_json::json!({"module": 2, "teeth": 20, "face_width": 8, "helix_angle": 20}),
            serde_json::json!({"module": 2, "teeth": 20, "face_width": 8, "helix_angle": 20, "double_helical": true}),
        ] {
            let input = BrowserGearPreview::capture(&session, vec![("gear.insert".into(), params)], colors).unwrap();
            let result = BrowserGearPreview::decode_reply(&BrowserGearPreview::run(&input).unwrap()).unwrap().into_built(colors);
            assert!(result.error.is_none(), "{:?}", result.error);
            assert!(!result.scene.tris.is_empty() || !result.scene.trans.is_empty());
            assert_eq!(session.doc, original);
            assert!(session.undo.is_empty());
        }
    }

    #[test]
    fn browser_edit_preview_keeps_the_component_and_uncaptured_move() {
        let mut session = solidcraft_engine_app::session();
        let made = session.execute("gear.insert", &serde_json::json!({"module": 2, "teeth": 20, "face_width": 8})).unwrap();
        let component = made["component"].as_u64().unwrap();
        let occurrence = made["occurrence"].as_u64().unwrap();
        session
            .execute(
                "occurrence.move",
                &serde_json::json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "30 deg", "translate": [37, -12, 5], "capture": false}),
            )
            .unwrap();
        assert!(!session.pending_moves.is_empty());
        let original = session.doc.clone();
        let undo = session.undo.len();
        let commands = vec![("gear.edit".into(), serde_json::json!({"component": component, "helix_angle": 20}))];
        let colors = Colors::from_tokens(&Tokens::get());
        let expected = super::super::compute(&session, &commands, colors).unwrap();
        let input = BrowserGearPreview::capture(&session, commands, colors).unwrap();
        let actual = BrowserGearPreview::decode_reply(&BrowserGearPreview::run(&input).unwrap()).unwrap().into_built(colors);
        assert_eq!(actual.error, expected.error);
        assert_eq!(actual.replaced, expected.replaced);
        assert_eq!(actual.bounds, expected.bounds);
        assert_eq!(actual.scene.tris, expected.scene.tris);
        assert_eq!(actual.scene.lines, expected.scene.lines);
        assert_eq!(actual.outlines.len(), expected.outlines.len());
        for ((name, mesh), (expected_name, expected_mesh)) in actual.outlines.iter().zip(&expected.outlines) {
            assert_eq!(name, expected_name);
            assert_eq!(mesh.display_only_edges, expected_mesh.display_only_edges);
            assert_eq!(mesh.smooth_edges, expected_mesh.smooth_edges);
            assert_eq!(mesh.sharp_edges, expected_mesh.sharp_edges);
        }
        assert_eq!(session.doc, original);
        assert_eq!(session.undo.len(), undo);
    }

    #[test]
    fn browser_gear_preview_refuses_non_gear_commands_and_damaged_messages() {
        let colors = Colors::from_tokens(&Tokens::get());
        let input = BrowserGearPreview::capture(&Session::default(), vec![("solid.box".into(), serde_json::json!({}))], colors).unwrap();
        assert!(BrowserGearPreview::decode_reply(&BrowserGearPreview::run(&input).unwrap()).is_err());
        assert!(BrowserGearPreview::decode_reply(&BrowserGearPreview::run(b"invalid").unwrap()).is_err());
        assert!(BrowserGearPreview::decode_reply(&vec![0; BrowserGearPreview::MAX_REPLY + 1]).is_err());
    }
}
