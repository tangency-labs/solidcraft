//! The native Knurl form. Its face and measurements come from the command's exact input state.

use crate::{
    SolveApp,
    dialogs::tool_body::ToolBody,
    dialogs::{Dialog, Kind, shown_expr},
    selection::{FACES, SelInput, items},
    tool_form::{Content, Field},
};
use serde_json::{Value, json};
use solidcraft_engine::{
    Sel, Session,
    cmd::{KnurlFace, knurl_face},
    doc::{Feature, FeatureKind, KnurlReport, expr::Kind as ValueKind, knurl::KnurlPattern},
};
use solidcraft_ui_intent::form::Quantity;
use std::cell::RefCell;

pub(crate) const COMMAND: &str = "solid.knurl";
const ONE_FACE: &str = "knurl.ui.one_face";
const PRESETS: [&str; 6] = ["0.5 mm", "0.6 mm", "0.8 mm", "1.0 mm", "1.2 mm", "1.6 mm"];

#[derive(Clone, Debug)]
pub struct Knurl {
    pub(crate) pattern: KnurlPattern,
    pub(crate) pitch: String,
    pub(crate) depth: String,
    pub(crate) angle: String,
    pub(crate) full_length: bool,
    pub(crate) offset: String,
    pub(crate) length: String,
    preset: Option<usize>,
    length_initialized: bool,
    saved: Option<SavedExpressions>,
    face_check: RefCell<Option<FaceCheck>>,
}

/// Keep the unchanged input texts exactly as the native feature stored them, including bare
/// numbers and arithmetic saved in millimetres before the design switched display units.
#[derive(Clone, Debug)]
struct SavedExpressions {
    pitch: String,
    depth: String,
    angle: String,
    offset: String,
    length: Option<String>,
}

#[derive(Clone, Debug)]
struct FaceCheck {
    revision: u64,
    body: String,
    index: usize,
    language: &'static str,
    result: Result<KnurlFace, String>,
}

impl Default for Knurl {
    fn default() -> Self {
        Self {
            pattern: KnurlPattern::default(),
            pitch: PRESETS[3].into(),
            depth: "0.3 mm".into(),
            angle: "90 deg".into(),
            full_length: true,
            offset: "0 mm".into(),
            length: String::new(),
            preset: Some(3),
            length_initialized: false,
            saved: None,
            face_check: RefCell::default(),
        }
    }
}

pub(crate) fn start(id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == COMMAND).then(|| (Kind::Knurl(Box::default()), vec![SelInput::new("knurl.ui.face", FACES, false).tip("knurl.ui.face_tip")]))
}

impl Knurl {
    /// The viewport uses exact face indices on the displayed world bodies. Inspect a face
    /// once per pick and revision, since both OK and the calculated rows ask for it.
    fn selected_face(&self, session: &Session, inputs: &[SelInput]) -> Result<KnurlFace, String> {
        let [Sel::Face { body, index, .. }] = items(inputs, 0) else {
            return Err(solidcraft_ui_text::tr_by_id(ONE_FACE).into());
        };
        let language = solidcraft_ui_text::language();
        let mut cached = self.face_check.borrow_mut();
        if let Some(cached) =
            cached.as_ref().filter(|c| c.revision == session.revision && c.body == *body && c.index == *index && c.language == language)
        {
            return cached.result.clone();
        }
        let state = crate::open_meshing::session_world(session);
        let result = state
            .body(body)
            .ok_or_else(|| tr!("knurl.ui.missing_face").to_string())
            .and_then(|owner| knurl_face(owner, *index).map_err(|error| crate::i18n::tr_engine_error(&error.to_string())));
        *cached = Some(FaceCheck { revision: session.revision, body: body.clone(), index: *index, language, result: result.clone() });
        result
    }

    fn params(&self, session: &Session, face: &KnurlFace) -> Value {
        let expression = |text: &str, saved: Option<&str>, kind| {
            if let Some(saved) = saved.filter(|saved| shown_expr(saved, kind) == text) {
                return saved.to_owned();
            }
            crate::length_input::expression(&session.doc, text, kind)
        };
        let saved = self.saved.as_ref();
        let length = |text: &str, saved: Option<&str>| expression(text, saved, ValueKind::Length);
        let mut params = json!({
            "body": face.body,
            "face": face.face,
            "pattern": self.pattern.id(),
            "pitch": length(&self.pitch, saved.map(|s| s.pitch.as_str())),
            "depth": length(&self.depth, saved.map(|s| s.depth.as_str())),
            "angle": expression(&self.angle, saved.map(|s| s.angle.as_str()), ValueKind::Angle),
        });
        if self.full_length {
            params["full_length"] = json!(true);
            params["offset"] = json!(saved.filter(|s| s.length.is_none()).map_or("0 mm", |s| s.offset.as_str()));
        } else {
            params["offset"] = json!(length(&self.offset, saved.map(|s| s.offset.as_str())));
            params["length"] = json!(if self.length.is_empty() && !self.length_initialized {
                format!("{} mm", face.length)
            } else {
                length(&self.length, saved.and_then(|s| s.length.as_deref()))
            });
        }
        params
    }

    fn measure(&self, session: &Session, face: &KnurlFace, params: &Value) -> Result<KnurlReport, String> {
        if let Some(label) = self.pattern.unavailable_label_key() {
            return Err(solidcraft_ui_text::tr_by_id(label).into());
        }
        face.measure(session, params).map_err(|error| crate::i18n::tr_engine_error(&error.to_string()))
    }
}

pub(crate) fn commands(app: &SolveApp, draft: &Knurl, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let face = draft.selected_face(&app.session, inputs)?;
    let params = draft.params(&app.session, &face);
    draft.measure(&app.session, &face, &params)?;
    Ok(vec![(COMMAND.into(), params)])
}

pub(crate) fn rows(app: &SolveApp, host: &mut impl ToolBody, draft: &mut Knurl, inputs: &[SelInput]) -> bool {
    let face = draft.selected_face(&app.session, inputs);
    let doc = &app.session.doc;
    let shown = |mm| solidcraft_engine::doc::display_units::format_length(mm, crate::length_input::unit(doc), app.preferences.length_decimals);
    let diameter = face.as_ref().map(|face| shown(face.diameter)).unwrap_or_default();

    let patterns = KnurlPattern::ALL.map(|pattern| {
        let text = solidcraft_ui_text::tr_by_id(pattern.label_key());
        let unavailable = pattern.unavailable_label_key().map(solidcraft_ui_text::tr_by_id);
        (pattern.id(), text, unavailable)
    });
    let mut pattern = KnurlPattern::ALL.iter().position(|p| *p == draft.pattern).unwrap_or_default();
    host.show([
        Field::value("knurl_diameter", "ui.diameter", &diameter).target("dialog:knurl_diameter"),
        Field::content("knurl_pattern_group", Content::Heading(tr!("knurl.ui.pattern_group"))),
        Field::content("knurl_pattern", Content::AvailableChoice { label: tr!("knurl.ui.pattern"), selected: &mut pattern, options: &patterns })
            .target("dialog:knurl_pattern"),
        Field::content("knurl_geometry", Content::Heading(tr!("knurl.ui.geometry"))),
    ]);
    if let Some(&choice) = KnurlPattern::ALL.get(pattern).filter(|p| p.is_available()) {
        draft.pattern = choice;
    }

    let mut presets = PRESETS.to_vec();
    presets.push(tr!("knurl.ui.custom"));
    let mut preset = draft.preset.filter(|&p| PRESETS.get(p).is_some_and(|&s| s == draft.pitch)).unwrap_or(PRESETS.len());
    let mut picked = false;
    host.show([
        Field::pick_choice("knurl_pitch_preset", "knurl.ui.pitch_preset", &mut preset, &presets, &mut picked).target("dialog:knurl_pitch_preset")
    ]);
    if picked {
        draft.preset = PRESETS.get(preset).map(|&pitch| {
            draft.pitch = pitch.into();
            preset
        });
    }
    let mut enter = host.show([
        Field::expr("knurl_pitch", "knurl.ui.pitch", &mut draft.pitch, "")
            .with_quantity(Quantity::Length)
            .target("dialog:knurl_pitch")
            .with_help(tr!("knurl.ui.pitch_tip")),
        Field::expr("knurl_depth", "ui.depth", &mut draft.depth, "")
            .with_quantity(Quantity::Length)
            .target("dialog:knurl_depth")
            .with_help(tr!("knurl.ui.depth_tip")),
        Field::expr("knurl_angle", "knurl.ui.angle", &mut draft.angle, "")
            .with_quantity(Quantity::Angle)
            .target("dialog:knurl_angle")
            .with_help(tr!("knurl.ui.angle_tip")),
    ]);
    if draft.preset.is_some_and(|p| PRESETS.get(p).is_some_and(|&s| s != draft.pitch)) {
        draft.preset = None;
    }
    host.show([
        Field::content("knurl_extent", Content::Heading(tr!("knurl.ui.extent"))),
        Field::toggle("knurl_full_length", "knurl.ui.full_length", &mut draft.full_length)
            .with_help(tr!("knurl.ui.full_length_tip"))
            .target("dialog:knurl_full_length"),
    ]);
    if !draft.full_length {
        if let Ok(face) = &face
            && !draft.length_initialized
        {
            if draft.length.is_empty() {
                draft.length = format!("{} mm", face.length);
            }
            draft.length_initialized = true;
        }
        enter |= host.show([
            Field::expr("knurl_offset", "ui.offset", &mut draft.offset, "")
                .with_quantity(Quantity::Length)
                .target("dialog:knurl_offset")
                .with_help(tr!("knurl.ui.offset_tip")),
            Field::expr("knurl_length", "ui.length", &mut draft.length, "").with_quantity(Quantity::Length).target("dialog:knurl_length"),
        ]);
        draft.length_initialized |= !draft.length.is_empty();
    }

    let measured = face.and_then(|face| draft.measure(&app.session, &face, &draft.params(&app.session, &face)));
    let (count, pitch, root) =
        measured.as_ref().map(|m| (m.groove_count.to_string(), shown(m.effective_pitch), shown(m.root_diameter))).unwrap_or_default();
    host.show([
        Field::content("knurl_calculated", Content::Heading(tr!("knurl.ui.calculated"))),
        Field::value("knurl_count", "knurl.ui.count", &count).target("dialog:knurl_count"),
        Field::value("knurl_effective_pitch", "knurl.ui.effective_pitch", &pitch).target("dialog:knurl_effective_pitch"),
        Field::value("knurl_root_diameter", "knurl.ui.root_diameter", &root).target("dialog:knurl_root_diameter"),
    ]);
    if let Err(error) = measured {
        host.show([Field::error_status("knurl_validation", &error).target("dialog:knurl_validation")]);
    }
    enter
}

/// Edit Feature rolls the marker back before calling this. A saved persistent name must resolve
/// on its own input body. Legacy point-only picks also resolve on that body alone.
pub(crate) fn reopen(dialog: &mut Dialog, session: &Session, feature: &Feature) {
    let FeatureKind::Knurl { body, face, pattern, pitch, depth, angle, offset, length } = &feature.kind else { return };
    let Kind::Knurl(draft) = &mut dialog.kind else { return };
    let shown_length = |expr: &solidcraft_engine::doc::Expr| shown_expr(expr, ValueKind::Length);
    draft.pattern = *pattern;
    draft.pitch = shown_length(pitch);
    draft.preset = PRESETS.iter().position(|&p| p == draft.pitch);
    draft.depth = shown_length(depth);
    draft.angle = shown_expr(angle, ValueKind::Angle);
    draft.offset = shown_length(offset);
    draft.full_length = length.is_none();
    if let Some(length) = length {
        draft.length = shown_length(length);
        draft.length_initialized = true;
    }
    draft.saved = Some(SavedExpressions {
        pitch: pitch.to_string(),
        depth: depth.to_string(),
        angle: angle.to_string(),
        offset: offset.to_string(),
        length: length.as_ref().map(ToString::to_string),
    });

    let state = session.model.state();
    let placed = session.placed_document();
    let restored = state.body(body).and_then(|owner| {
        let component = placed.model_body_component(owner);
        let path = session.active_occurrence_path.as_deref().filter(|_| session.active_component == component);
        let first_path = path.is_none().then(|| placed.first_path(component));
        let path = path.or(first_path.as_deref())?;
        let frame = placed.body_frame_at(owner, path).ok()?;
        let body = placed.world_body_name(&state, &owner.name, component, path);
        let (index, point) = match feature.face_names.first().filter(|n| !n.is_empty()) {
            Some(name) => solidcraft_engine::doc::naming::face_on_body(owner, name, face.0)?,
            None => (owner.body.face_at_point(face.0).ok().flatten()?, face.0),
        };
        Some(Sel::Face { body, index, point: solidcraft_engine::doc::apply_point(&frame, point) })
    });
    if let Some(input) = dialog.inputs.first_mut() {
        input.items = restored.into_iter().collect();
    }
}
