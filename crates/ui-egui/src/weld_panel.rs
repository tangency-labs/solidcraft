//! Local Weld form; the dialog adapter saves its settings and supported symbol through commands.
//! The hidden public module is solely the native preview's entry point.

use egui::{Rect, Ui};
use solidcraft_theme::Tokens;

#[path = "weld_panel_sections.rs"]
mod sections;
#[path = "weld_panel/symbol.rs"]
pub(crate) mod symbol;
#[cfg(test)]
#[path = "weld_panel_tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhereKind {
    Line,
    Point,
    Hole,
    Ring,
    Area,
}

#[derive(Clone, Copy, Debug)]
pub struct TypeInfo {
    pub weld_type: WeldType,
    pub label: &'static str,
    pub icon: &'static str,
    pub kind: WhereKind,
    pub visible: bool,
    pub soon: bool,
    pub look_tbd: bool,
    pub family: usize,
}

// One source of type metadata; the four quick choices and the family picker share it.
macro_rules! types {
    ($( $variant:ident, $id:literal, $icon:literal, $kind:ident, $visible:literal, $soon:literal, $tbd:literal, $family:literal; )*) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub enum WeldType { #[default] Fillet, $($variant,)* }
        pub const TYPES: &[TypeInfo] = &[
            TypeInfo { weld_type: WeldType::Fillet, label: "ui.weld.type.fillet", icon: "weld_type_fillet", kind: WhereKind::Line, visible: true, soon: false, look_tbd: false, family: 0 },
            $(TypeInfo { weld_type: WeldType::$variant, label: concat!("ui.weld.type.", $id), icon: $icon, kind: WhereKind::$kind, visible: $visible, soon: $soon, look_tbd: $tbd, family: $family },)*
        ];
    }
}
types! {
    Butt, "butt", "weld_type_groove", Line, true, false, false, 0;
    Edge, "edge", "weld_type_edge", Line, false, true, false, 0;
    Plug, "plug", "weld_type_plug_slot", Hole, false, true, false, 1;
    Spot, "spot", "weld_type_spot", Point, true, false, false, 2;
    Seam, "seam", "weld_type_resistance_seam", Line, false, true, false, 0;
    Stud, "stud", "weld_type_stud", Ring, false, true, false, 3;
    Surfacing, "surfacing", "weld_type_overlay", Area, false, true, false, 4;
    Tack, "tack", "weld_flag_tack", Line, true, true, false, 0;
}

impl WeldType {
    pub fn info(self) -> &'static TypeInfo {
        // Exhaustive table above; use a safe fallback if a future variant omits its row.
        TYPES.iter().find(|t| t.weld_type == self).unwrap_or(&TYPES[0])
    }
}

pub use solidcraft_ui_intent::form::weld::Face;

#[derive(Clone, Debug, Default)]
pub struct Picks {
    pub line: Vec<String>,
    pub groove: Vec<String>,
    pub point: Vec<String>,
    pub hole: Vec<String>,
    pub ring: Vec<String>,
    pub area: Vec<String>,
}

/// A half's face height when none is typed, with "Different shape per half" on (design owner,
/// #29353).
pub const HALF_HEIGHT: &str = "0.5";

#[derive(Clone, Debug)]
pub struct SizeValues {
    pub a: String,
    pub z: String,
    pub z1: String,
    pub z2: String,
    pub h: String,
    /// The first half's face height (fillet, "Different shape per half"), as typed in this panel:
    /// empty is [`HALF_HEIGHT`].
    pub h1: String,
    /// The second half's face height (fillet, "Different shape per half"), as typed: empty takes
    /// the first half's.
    pub h2: String,
    pub s: String,
    pub d: String,
    pub n: String,
    pub l: String,
    pub e: String,
    pub t: String,
    pub w: String,
}
impl Default for SizeValues {
    fn default() -> Self {
        Self {
            a: "3.0".into(),
            z: "4.2".into(),
            z1: String::new(),
            z2: String::new(),
            h: "1.0".into(),
            h1: String::new(),
            h2: String::new(),
            s: String::new(),
            d: "5.0".into(),
            n: "4".into(),
            l: String::new(),
            e: String::new(),
            t: "2.0".into(),
            w: "6.0".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Warn,
    Clash,
    Refusal,
    Lost,
    Info,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoticeAction {
    UseFit(String),
    PickAgain,
    Stretches(Vec<String>),
}

#[derive(Clone, Debug)]
pub struct WeldNotice {
    pub kind: NoticeKind,
    /// A catalog id, never an untranslated sentence.
    pub message: &'static str,
    /// `message` already worded with its numbers in the app's language (a built weld's notice,
    /// #24180 W19); none: `message`'s own words.
    pub text: Option<String>,
    pub action: Option<NoticeAction>,
}

impl WeldNotice {
    pub fn fillet_samples() -> Vec<Self> {
        vec![
            Self { kind: NoticeKind::Warn, message: "ui.weld.notice.tight", text: None, action: None },
            Self { kind: NoticeKind::Refusal, message: "ui.weld.notice.fit", text: None, action: Some(NoticeAction::UseFit("6.2".into())) },
        ]
    }
    pub fn all_samples() -> Vec<Self> {
        let mut items = Self::fillet_samples();
        items.extend([
            Self { kind: NoticeKind::Clash, message: "ui.weld.notice.clash", text: None, action: None },
            Self {
                kind: NoticeKind::Refusal,
                message: "ui.weld.notice.section",
                text: None,
                action: Some(NoticeAction::Stretches(vec!["ui.weld.stretch.first".into(), "ui.weld.stretch.second".into()])),
            },
            Self { kind: NoticeKind::Warn, message: "ui.weld.notice.iso", text: None, action: None },
            Self { kind: NoticeKind::Lost, message: "ui.weld.notice.lost", text: None, action: Some(NoticeAction::PickAgain) },
            Self { kind: NoticeKind::Info, message: "ui.weld.notice.depth", text: None, action: None },
        ]);
        items
    }
}

/// Dimensions with the same letter can mean different things for each weld type.
#[derive(Clone, Debug)]
pub struct WeldTypeDraft {
    kind: WeldType,
    size: SizeValues,
    face: Face,
    process: String,
    overlap: String,
}

/// The command adapter consumes the active draft.
#[derive(Clone, Debug)]
pub struct WeldPanelState {
    pub number: String,
    pub weld_type: WeldType,
    pub type_drafts: Vec<WeldTypeDraft>,
    pub symbol_standard: String,
    pub groove: usize,
    pub partial_penetration: bool,
    pub root: usize,
    pub root_gap: String,
    pub add_fillet: bool,
    pub focus_dimension: Option<&'static str>,
    pub picks: Picks,
    pub picks_expanded: bool,
    pub size: SizeValues,
    pub size_by_leg: bool,
    pub side: usize,
    pub face: Face,
    /// The second half's face, with `different_halves` on a fillet.
    pub face2: Face,
    pub blend_toes: bool,
    pub sheet_picked: bool,
    pub tangent_chain: bool,
    pub span_count: String,
    pub span_pitch: String,
    pub span_length: String,
    pub spans: bool,
    pub both_sides: bool,
    pub staggered: bool,
    pub ends: usize,
    pub sharp_mitre: bool,
    /// An edge weld's cap wrapped round its path's corners instead of following the material.
    pub wrap_corners: bool,
    pub merge_crossing: bool,
    pub different_halves: bool,
    pub field_weld: bool,
    pub all_around: bool,
    pub process: String,
    pub process_search: String,
    pub spot_look: usize,
    pub passes_shown: bool,
    pub penetration_shown: bool,
    pub advanced_open: bool,
    pub density: String,
    pub overlap: String,
    pub reference_plane: usize,
    pub notices: Vec<WeldNotice>,
    pub type_picker_open: bool,
    pub tack_mode: usize,
}

impl Default for WeldPanelState {
    fn default() -> Self {
        Self {
            number: "W1".into(),
            weld_type: WeldType::Fillet,
            type_drafts: Vec::new(),
            symbol_standard: "iso2553_2019_a".into(),
            groove: 1,
            partial_penetration: false,
            root: 0,
            root_gap: String::new(),
            add_fillet: false,
            focus_dimension: None,
            picks: Picks::default(),
            picks_expanded: false,
            size: SizeValues::default(),
            size_by_leg: false,
            side: 0,
            face: Face::Convex,
            face2: Face::Convex,
            blend_toes: false,
            sheet_picked: false,
            tangent_chain: false,
            span_count: "4".into(),
            span_pitch: "40".into(),
            span_length: "10".into(),
            spans: false,
            both_sides: false,
            staggered: false,
            ends: 0,
            sharp_mitre: false,
            wrap_corners: false,
            merge_crossing: true,
            different_halves: false,
            field_weld: false,
            all_around: false,
            process: "135".into(),
            process_search: String::new(),
            spot_look: 0,
            passes_shown: false,
            penetration_shown: false,
            advanced_open: false,
            density: String::new(),
            overlap: String::new(),
            reference_plane: 0,
            notices: Vec::new(),
            type_picker_open: false,
            tack_mode: 0,
        }
    }
}

impl WeldPanelState {
    pub fn where_kind(&self) -> WhereKind {
        if self.weld_type == WeldType::Tack && self.tack_mode == 2 { WhereKind::Point } else { self.weld_type.info().kind }
    }
    /// The first half's height: the one typed (the last used in this panel), else [`HALF_HEIGHT`].
    pub fn first_height(&self) -> &str {
        Some(self.size.h1.trim()).filter(|v| !v.is_empty()).unwrap_or(HALF_HEIGHT)
    }
    /// The second half's height: the one typed (the last used in this panel), else
    /// [`Self::second_height_default`].
    pub fn second_height(&self) -> &str {
        Some(self.size.h2.trim()).filter(|v| !v.is_empty()).unwrap_or_else(|| self.second_height_default())
    }
    /// The second half's height before one is typed: the first half's where that half has a
    /// height (not flat), else [`HALF_HEIGHT`], so a flat first half's leftover draft is not
    /// carried over.
    pub fn second_height_default(&self) -> &str {
        if self.face == Face::Flat { HALF_HEIGHT } else { self.first_height() }
    }
    pub fn pick_type(&mut self, weld_type: WeldType) {
        if self.weld_type == weld_type {
            return;
        }
        self.type_drafts.push(WeldTypeDraft {
            kind: self.weld_type,
            size: std::mem::take(&mut self.size),
            face: self.face,
            process: std::mem::take(&mut self.process),
            overlap: std::mem::take(&mut self.overlap),
        });
        self.weld_type = weld_type;
        self.focus_dimension = None;
        self.process_search.clear();
        if let Some(i) = self.type_drafts.iter().position(|draft| draft.kind == weld_type) {
            let draft = self.type_drafts.swap_remove(i);
            self.size = draft.size;
            self.face = draft.face;
            self.process = draft.process;
            self.overlap = draft.overlap;
            return;
        }
        // An edge weld's width is asked only when typed: left empty, the cap spans the stack.
        if weld_type == WeldType::Edge {
            self.size.w.clear();
        }
        if weld_type == WeldType::Tack {
            if self.size.l.trim().is_empty() {
                self.size.l = "5".into();
            }
            if self.size.e.trim().is_empty() {
                self.size.e = "40".into();
            }
        }
        self.face = match weld_type {
            WeldType::Butt | WeldType::Plug => Face::Flat,
            _ => Face::Convex,
        };
        self.process = match weld_type {
            WeldType::Edge => "141",
            WeldType::Spot => "21",
            WeldType::Seam => "22",
            WeldType::Stud => "78",
            _ => "135",
        }
        .into();
    }

    /// Board specimens; real callers supply their own references and notices.
    pub fn specimen(weld_type: WeldType, advanced: bool) -> Self {
        let labels = |ids: &[&str]| ids.iter().map(|id| tr(id).to_owned()).collect();
        let mut state = Self {
            weld_type,
            advanced_open: advanced,
            sheet_picked: advanced,
            picks: Picks {
                line: labels(&["ui.weld.pick.edge1", "ui.weld.pick.edge2"]),
                groove: labels(&["ui.weld.pick.plate_a", "ui.weld.pick.plate_b"]),
                point: labels(&["ui.weld.pick.point1", "ui.weld.pick.point2", "ui.weld.pick.point3"]),
                hole: labels(&["ui.weld.pick.slot1"]),
                ring: labels(&["ui.weld.pick.foot"]),
                area: labels(&["ui.weld.pick.face1", "ui.weld.pick.face2"]),
            },
            ..Self::default()
        };
        state.pick_type(weld_type);
        match weld_type {
            WeldType::Fillet => state.notices = WeldNotice::fillet_samples(),
            WeldType::Butt => {
                state.notices = vec![
                    WeldNotice {
                        kind: NoticeKind::Refusal,
                        message: "ui.weld.notice.section",
                        text: None,
                        action: Some(NoticeAction::Stretches(vec!["ui.weld.stretch.first".into(), "ui.weld.stretch.second".into()])),
                    },
                    WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.depth", text: None, action: None },
                ];
            }
            WeldType::Spot => {
                state.notices.push(WeldNotice { kind: NoticeKind::Refusal, message: "ui.weld.notice.sheets", text: None, action: None })
            }
            _ => {}
        }
        state
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum WeldPanelEvent {
    #[default]
    None,
    Done,
    Cancel,
    DefineSymbol,
    NewBead,
    TypePicked(WeldType),
    Pick(WhereKind),
    PicksChanged,
    UseFit(usize),
    PickAgain(usize),
    InspectNotice(usize),
    WeldStretch(usize, usize),
}

pub(super) fn tr(id: &str) -> &str {
    solidcraft_ui_text::tr_by_id(id)
}

#[cfg(test)]
pub(super) struct ChoiceMeasurements {
    pub button: Rect,
    pub icon: Rect,
    pub label: Rect,
    pub lines: usize,
}

#[derive(Default)]
pub(super) struct Measurements {
    pub card: Option<Rect>,
    #[cfg(test)]
    pub sections: Vec<(&'static str, Rect)>,
    #[cfg(test)]
    pub content: Option<Rect>,
    #[cfg(test)]
    pub figure: Option<Rect>,
    #[cfg(test)]
    pub fields: Vec<Rect>,
    #[cfg(test)]
    pub field_column: Option<Rect>,
    pub widgets: Vec<Rect>,
    #[cfg(test)]
    pub notice_actions: Vec<(usize, Rect)>,
    #[cfg(test)]
    pub type_choices: Vec<ChoiceMeasurements>,
    #[cfg(test)]
    pub more_button: Option<Rect>,
    pub header: Option<Rect>,
    pub body: Option<Rect>,
    pub preview: Option<Rect>,
    pub footer: Option<Rect>,
    pub define: Option<Rect>,
    pub cancel: Option<Rect>,
    pub ok: Option<Rect>,
    pub apply: Option<Rect>,
}

/// Scrollable content only; the host supplies the shared tool-panel chrome.
pub(crate) fn show_body(host: &mut impl crate::dialogs::tool_body::ToolBody, state: &mut WeldPanelState) -> WeldPanelEvent {
    sections::fields(host, state, false)
}

/// Bounded tool card, 344 points wide in the standard app metrics.
pub fn show(ui: &mut Ui, state: &mut WeldPanelState, tokens: &Tokens) -> WeldPanelEvent {
    sections::show_measured(ui, state, tokens).0
}

/// Height and renderer of the welding symbol shown by the feature panel's fixed diagram slot.
pub(crate) fn diagram_height(t: &Tokens) -> f32 {
    sections::chrome::symbol_band_height(t)
}

pub(crate) fn diagram(ui: &mut Ui, state: &WeldPanelState, t: &Tokens) -> bool {
    sections::chrome::symbol_band(ui, diagram_height(t), state, t, &mut Measurements::default())
}
