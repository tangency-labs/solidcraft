//! Centralised modifier-key binding types for sketch and selection behaviours.
//!
//! [`ModifierCombo`] is a serialisable set of modifier keys. Modifier state that
//! must cross the boundary between the viewport event-loop and rendering helpers
//! (gizmo, canvas) that do not carry `&SolveApp` is communicated through
//! per-frame thread-local flags — the same pattern as [`crate::drag_snap`] —
//! so that neither gizmo nor canvas needs access to application state.
//!
//! Strategy: bindings name a chord; call sites ask whether the chord matches the
//! held keys (`held` / `matches`) instead of reading `Modifiers` fields
//! directly. Platform primary is Ctrl on Windows/Linux and Cmd on macOS; the
//! physical Ctrl key on macOS is never treated as primary.

use std::borrow::Cow;
use std::cell::Cell;

use egui::Modifiers;
use serde::{Deserialize, Serialize};

/// Runtime platform for labels and primary-key normalisation.
/// Prefer [`Platform::of`] over `cfg!(target_os)` so wasm on a Mac still says Cmd.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Other,
}

impl Platform {
    pub fn of(ctx: &egui::Context) -> Self {
        match ctx.os() {
            egui::os::OperatingSystem::Mac | egui::os::OperatingSystem::IOS => Self::Mac,
            _ => Self::Other,
        }
    }

    /// Compile-time fallback for unit tests and call sites without a context.
    pub fn host() -> Self {
        if cfg!(target_os = "macos") { Self::Mac } else { Self::Other }
    }
}

/// Held keys, normalised for binding matches.
///
/// `primary` is Ctrl on Windows/Linux and Cmd on macOS (`Modifiers::command`).
/// On macOS, physical Ctrl (`Modifiers::ctrl`) is `other` and never counts as primary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Held {
    pub shift: bool,
    pub primary: bool,
    pub alt: bool,
    /// A key no chord names (physical Ctrl on macOS). Fails exact matches.
    pub other: bool,
}

impl Held {
    pub fn new(m: Modifiers, platform: Platform) -> Self {
        // On Windows and Linux, Ctrl is primary even when an event sets only `ctrl`
        // (`Modifiers::CTRL`). On macOS, primary is Command; physical Ctrl is a different key.
        let primary = m.command || (platform != Platform::Mac && m.ctrl);
        Self { shift: m.shift, primary, alt: m.alt, other: platform == Platform::Mac && m.ctrl && !m.command }
    }

    /// Host-platform normalisation without an egui context (tests, prefs helpers).
    pub fn from_modifiers(m: Modifiers) -> Self {
        Self::new(m, Platform::host())
    }

    /// Preview matching preserves physical Control even when Command is also held.
    pub fn for_preview(m: Modifiers, platform: Platform) -> Self {
        Self { other: platform == Platform::Mac && m.ctrl, ..Self::new(m, platform) }
    }
}

/// How a chord matches held keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    /// Exactly these keys and no others.
    Exact,
    /// At least these keys; extras allowed.
    AtLeast,
}

/// A set of modifier keys for a binding.
///
/// `ctrl` is the persisted field name for **primary** (Ctrl on Windows/Linux, Cmd on macOS).
/// Matching uses [`Held::primary`] (`Modifiers::command`), not physical Ctrl on macOS.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ModifierCombo {
    pub shift: bool,
    /// Primary: Ctrl (Windows/Linux) or Cmd (macOS). Serde key stays `ctrl` for prefs stability.
    pub ctrl: bool,
    pub alt: bool,
}

impl ModifierCombo {
    pub const NONE: Self = Self { shift: false, ctrl: false, alt: false };
    pub const SHIFT: Self = Self { shift: true, ctrl: false, alt: false };
    pub const CTRL: Self = Self { shift: false, ctrl: true, alt: false };
    pub const ALT: Self = Self { shift: false, ctrl: false, alt: true };
    pub const CTRL_ALT: Self = Self { shift: false, ctrl: true, alt: true };

    pub const fn key_count(self) -> u8 {
        self.shift as u8 + self.ctrl as u8 + self.alt as u8
    }

    pub fn matches(self, held: Held, how: Match) -> bool {
        match how {
            Match::Exact => !held.other && self.shift == held.shift && self.ctrl == held.primary && self.alt == held.alt,
            Match::AtLeast => (!self.shift || held.shift) && (!self.ctrl || held.primary) && (!self.alt || held.alt),
        }
    }

    /// True if **at least** these modifiers are held (subset / "held" match).
    pub fn held(self, m: Modifiers) -> bool {
        self.matches(Held::from_modifiers(m), Match::AtLeast)
    }

    /// Human-readable display label for the host platform.
    pub fn label(self) -> String {
        self.label_for(Platform::host())
    }

    /// Human-readable display label for a specific platform.
    pub fn label_for(self, platform: Platform) -> String {
        // Classic default: either primary or Alt/Option suppresses snap.
        if self == Self::CTRL_ALT {
            return format!("{} or {}", ctrl_name_for(platform), alt_name_for(platform));
        }
        let mut parts: Vec<&str> = Vec::new();
        if self.shift {
            parts.push("Shift");
        }
        if self.ctrl {
            parts.push(ctrl_name_for(platform));
        }
        if self.alt {
            parts.push(alt_name_for(platform));
        }
        if parts.is_empty() {
            return "None".into();
        }
        parts.join("+")
    }

    /// The display label in the user's language, for the host platform: "Cmd or Option" reads
    /// "Cmd oder Option" in German. Key names stay as the keyboard prints them.
    pub fn shown_label(self) -> String {
        let platform = Platform::host();
        if self == Self::CTRL_ALT {
            return tr!("ui.modifiers_either", first = ctrl_name_for(platform), second = alt_name_for(platform));
        }
        if self == Self::NONE {
            return solidcraft_ui_text::tr_label("None").to_string();
        }
        self.label_for(platform)
    }

    /// Combos offered by the sketch snap-suppress picker (classic OR first).
    pub const SNAP_SUPPRESS_CHOICES: [Self; 4] = [Self::CTRL_ALT, Self::CTRL, Self::ALT, Self::SHIFT];
}

/// "Ctrl/Cmd" on Windows/Linux, "Cmd" on macOS.
pub fn ctrl_name_for(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "Cmd",
        Platform::Other => "Ctrl/Cmd",
    }
}

/// "Alt" on Windows/Linux, "Option" on macOS.
pub fn alt_name_for(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => "Option",
        Platform::Other => "Alt",
    }
}

/// A hint written with the Ctrl and Alt key names, with the keys a Mac has for them: Cmd and
/// Option. Every language's text is rewritten, German Strg and Basque Ktrl too. Only for text
/// whose keys really are Cmd and Option on a Mac: the camera drags take the Control key there, and
/// their help keeps saying Ctrl.
pub fn mac_key_names<'a>(ctx: &egui::Context, text: &'a str) -> Cow<'a, str> {
    if Platform::of(ctx) != Platform::Mac {
        return Cow::Borrowed(text);
    }
    let latin = |c: char| c.is_alphabetic() && c < '\u{250}';
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    for c in text.chars().map(Some).chain([None]) {
        if let Some(c) = c.filter(|c| latin(*c)) {
            word.push(c);
            continue;
        }
        out.push_str(match word.as_str() {
            "Ctrl" | "Strg" | "Ktrl" => ctrl_name_for(Platform::Mac),
            "Alt" => alt_name_for(Platform::Mac),
            other => other,
        });
        word.clear();
        out.extend(c);
    }
    Cow::Owned(out)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewModifier {
    Control,
    Primary,
    #[default]
    PrimaryAtLeast,
    Alt,
    Shift,
    Disabled,
}

impl PreviewModifier {
    pub const CHOICES: [Self; 6] = [Self::Control, Self::Primary, Self::PrimaryAtLeast, Self::Alt, Self::Shift, Self::Disabled];

    pub fn label(self, platform: Platform) -> &'static str {
        match self {
            Self::Control => "Control",
            Self::Primary => ctrl_name_for(platform),
            Self::PrimaryAtLeast => match platform {
                Platform::Mac => "Cmd + modifiers",
                Platform::Other => "Ctrl + modifiers",
            },
            Self::Alt => alt_name_for(platform),
            Self::Shift => "Shift",
            Self::Disabled => "None",
        }
    }

    pub fn shown_label(self, platform: Platform, app: &crate::SolveApp) -> &'static str {
        if self == Self::PrimaryAtLeast {
            match platform {
                Platform::Mac => tr!(app, "prefs.preview_reselect_primary_at_least_mac"),
                Platform::Other => tr!(app, "prefs.preview_reselect_primary_at_least"),
            }
        } else {
            app.tr_label(self.label(platform))
        }
    }

    pub fn matches(self, held: Held, platform: Platform) -> bool {
        match self {
            Self::Control if platform == Platform::Mac => held.other && !held.primary && !held.alt && !held.shift,
            Self::Control | Self::Primary => ModifierCombo::CTRL.matches(held, Match::Exact),
            Self::PrimaryAtLeast => ModifierCombo::CTRL.matches(held, Match::AtLeast),
            Self::Alt => ModifierCombo::ALT.matches(held, Match::Exact),
            Self::Shift => ModifierCombo::SHIFT.matches(held, Match::Exact),
            Self::Disabled => false,
        }
    }
}

thread_local! {
    /// Set once per frame from the viewport event-loop; read by gizmo and canvas
    /// helpers that do not receive `&SolveApp`. Communicates whether the current
    /// modifier state enables free (unsnapped) manipulator drags.
    static MANIPULATOR_FREE: Cell<bool> = const { Cell::new(false) };
    /// Shift while sketching forces midpoint targeting (see [`ModAction::TargetMidpoint`]).
    static TARGET_MIDPOINT: Cell<bool> = const { Cell::new(false) };
    /// Shift while drawing a rectangle makes it a square (see [`ModAction::SquareRectangle`]).
    static SQUARE_RECTANGLE: Cell<bool> = const { Cell::new(false) };
    /// True while a canvas / gizmo manipulator drag is active this frame (or last frame until cleared).
    static MANIPULATOR_DRAGGING: Cell<bool> = const { Cell::new(false) };
}

/// Set whether manipulator drags are free (no snap) this frame.
///
/// Call from the viewport *before* canvas / gizmo rendering, passing the result of
/// [`crate::prefs::manipulator_free_held`].
pub fn set_manipulator_free(on: bool) {
    MANIPULATOR_FREE.with(|c| c.set(on));
}

/// Whether manipulator drags are free this frame (set by [`set_manipulator_free`]).
pub fn manipulator_free() -> bool {
    MANIPULATOR_FREE.with(Cell::get)
}

/// Set whether sketch refine-snap should target midpoints only this frame.
pub fn set_target_midpoint(on: bool) {
    TARGET_MIDPOINT.with(|c| c.set(on));
}

/// Whether sketch refine-snap is in midpoint-only mode.
pub fn target_midpoint() -> bool {
    TARGET_MIDPOINT.with(Cell::get)
}

/// Set whether the rectangle being drawn is forced to a square this frame.
pub fn set_square_rectangle(on: bool) {
    SQUARE_RECTANGLE.with(|c| c.set(on));
}

/// Whether the rectangle being drawn is forced to a square (see [`set_square_rectangle`]).
pub fn square_rectangle() -> bool {
    SQUARE_RECTANGLE.with(Cell::get)
}

/// Set whether a manipulator (arrow / gizmo) drag is active.
pub fn set_manipulator_dragging(on: bool) {
    MANIPULATOR_DRAGGING.with(|c| c.set(on));
}

/// Whether a manipulator drag is active (see [`set_manipulator_dragging`]).
pub fn manipulator_dragging() -> bool {
    MANIPULATOR_DRAGGING.with(Cell::get)
}

/// Semantic modifier actions. `id()` is persisted in prefs: never rename one, only add.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ModAction {
    SuppressSnap = 0,
    FreeManipulatorDrag = 1,
    SelectToggle = 2,
    SelectAdd = 3,
    TargetMidpoint = 4,
    Cycle3dSketchPlane = 5,
    PreviewReselect = 6,
    TextSingleLetter = 7,
    TextHandleConstrain = 8,
    IsoCurveAlternate = 9,
    ExtendPair = 10,
    KeepSnapPoints = 11,
    SquareRectangle = 12,
    TraceTolerance = 13,
}

impl ModAction {
    pub const ALL: &'static [Self] = &[
        Self::SuppressSnap,
        Self::FreeManipulatorDrag,
        Self::SelectToggle,
        Self::SelectAdd,
        Self::TargetMidpoint,
        Self::Cycle3dSketchPlane,
        Self::PreviewReselect,
        Self::TextSingleLetter,
        Self::TextHandleConstrain,
        Self::IsoCurveAlternate,
        Self::ExtendPair,
        Self::KeepSnapPoints,
        Self::SquareRectangle,
        Self::TraceTolerance,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::SuppressSnap => "suppress_snap",
            Self::FreeManipulatorDrag => "free_manipulator_drag",
            Self::SelectToggle => "select_toggle",
            Self::SelectAdd => "select_add",
            Self::TargetMidpoint => "target_midpoint",
            Self::Cycle3dSketchPlane => "cycle_3d_sketch_plane",
            Self::PreviewReselect => "preview_reselect",
            Self::TextSingleLetter => "text_single_letter",
            Self::TextHandleConstrain => "text_handle_constrain",
            Self::IsoCurveAlternate => "isocurve_alternate",
            Self::ExtendPair => "extend_pair",
            Self::KeepSnapPoints => "keep_snap_points",
            Self::SquareRectangle => "square_rectangle",
            Self::TraceTolerance => "trace_tolerance",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|a| a.id() == id)
    }

    pub const fn group(self) -> Option<Group> {
        match self {
            Self::SelectToggle | Self::SelectAdd => Some(Group::SelectionClick),
            _ => None,
        }
    }
}

/// Actions that cannot both apply to one gesture: the most specific matching chord wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    SelectionClick,
}

/// When a binding is sampled relative to a pointer gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// Re-evaluated every frame (snap suppression, free drag).
    Live,
    /// Sampled at primary press and latched until release (click selection).
    Press,
}

/// Whether a tool's modifier bindings have been reviewed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audit {
    Unaudited,
    /// No tool-specific bindings beyond inherited scopes.
    VerifiedNoOp,
    Implemented,
    /// A behaviour was considered and deliberately left out.
    Declined,
}

/// One binding: an action, default chords, match mode, and rebind flag.
#[derive(Clone, Copy, Debug)]
pub struct Binding {
    pub action: ModAction,
    /// Any one of these activates the action; empty means off by default.
    pub defaults: &'static [ModifierCombo],
    pub matching: Match,
    pub trigger: Trigger,
    pub rebindable: bool,
}

/// Bindings shared by every tool active in that context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Selection,
    SketchDraw,
    SketchDrag,
    Manipulator,
    /// Feature dialogs with a live preview (reselect uses the preview modifier preference).
    FeaturePreview,
    /// Point inputs that take snap points (Move, Align, Measure, joints): a held key keeps the
    /// shown points while the pointer moves.
    PointPick,
    /// Transient image-region tracing controls.
    CanvasTrace,
}

impl Scope {
    pub const fn bindings(self) -> &'static [Binding] {
        match self {
            Self::Selection => SELECTION_BINDINGS,
            Self::SketchDraw | Self::SketchDrag => SKETCH_SNAP_BINDINGS,
            Self::Manipulator => MANIPULATOR_BINDINGS,
            Self::FeaturePreview => FEATURE_PREVIEW_BINDINGS,
            Self::PointPick => POINT_PICK_BINDINGS,
            Self::CanvasTrace => TRACE_BINDINGS,
        }
    }
}

const TRACE_BINDINGS: &[Binding] = &[Binding {
    action: ModAction::TraceTolerance,
    defaults: &[ModifierCombo::ALT],
    matching: Match::Exact,
    trigger: Trigger::Live,
    rebindable: true,
}];

const SELECTION_BINDINGS: &[Binding] = &[
    Binding { action: ModAction::SelectAdd, defaults: &[ModifierCombo::SHIFT], matching: Match::AtLeast, trigger: Trigger::Press, rebindable: true },
    Binding {
        action: ModAction::SelectToggle,
        defaults: &[ModifierCombo::CTRL],
        matching: Match::AtLeast,
        trigger: Trigger::Press,
        rebindable: true,
    },
];

const SKETCH_SNAP_BINDINGS: &[Binding] = &[
    Binding {
        action: ModAction::SuppressSnap,
        // Classic SolidCraft: Ctrl/Cmd or Alt/Option each suppress snap.
        defaults: &[ModifierCombo::CTRL, ModifierCombo::ALT],
        matching: Match::AtLeast,
        trigger: Trigger::Live,
        rebindable: true,
    },
    Binding {
        // Shift while sketching / coincident targeting prefers a line midpoint.
        action: ModAction::TargetMidpoint,
        defaults: &[ModifierCombo::SHIFT],
        matching: Match::AtLeast,
        trigger: Trigger::Live,
        rebindable: true,
    },
];

const MANIPULATOR_BINDINGS: &[Binding] = &[Binding {
    action: ModAction::FreeManipulatorDrag,
    defaults: &[ModifierCombo::CTRL, ModifierCombo::ALT],
    matching: Match::AtLeast,
    trigger: Trigger::Live,
    rebindable: true,
}];

const FEATURE_PREVIEW_BINDINGS: &[Binding] =
    &[Binding { action: ModAction::PreviewReselect, defaults: &[], matching: Match::Exact, trigger: Trigger::Live, rebindable: true }];

const POINT_PICK_BINDINGS: &[Binding] = &[Binding {
    // Hold Shift to keep the shown snap points while the pointer crosses other edges and faces.
    action: ModAction::KeepSnapPoints,
    defaults: &[ModifierCombo::SHIFT],
    matching: Match::AtLeast,
    trigger: Trigger::Live,
    rebindable: true,
}];

/// One entry per interactive command id.
#[derive(Clone, Copy, Debug)]
pub struct ToolModifiers {
    pub tool: &'static str,
    pub scopes: &'static [Scope],
    /// Overrides scope bindings for the same action.
    pub bindings: &'static [Binding],
    pub audit: Audit,
}

/// Host slices filled by each tool module.
pub const HOSTS: &[&[ToolModifiers]] =
    &[crate::tools::MODIFIERS, crate::sketch_tools::MODIFIERS, crate::sketch_modify_ui::MODIFIERS, crate::dialogs::MODIFIERS];

pub fn descriptor(tool: &str) -> Option<&'static ToolModifiers> {
    HOSTS.iter().flat_map(|h| h.iter()).find(|t| t.tool == tool)
}

/// Bit set of active [`ModAction`]s for the current frame or press.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActionSet(u64);

impl ActionSet {
    pub fn insert(&mut self, a: ModAction) {
        self.0 |= 1 << (a as u8);
    }

    pub fn contains(self, a: ModAction) -> bool {
        self.0 & (1 << (a as u8)) != 0
    }
}

/// Selection click flags from held modifiers and the shift-add-only preference.
///
/// Returns `(add, allow_toggle)`. When `shift_add_only`, Shift is pure-add and Primary toggles.
pub fn selection_click(held: Held, shift_add_only: bool) -> (bool, bool) {
    let actions = resolve(&[Scope::Selection], None, held, Trigger::Press);
    let toggle = actions.contains(ModAction::SelectToggle);
    let add = toggle || actions.contains(ModAction::SelectAdd);
    let allow_toggle = if shift_add_only { toggle } else { add };
    (add, allow_toggle)
}

/// [`selection_click`] for a click in the view under the user's settings: in Add mode
/// (`selection_click_adds`, #24826) a click without a selection modifier adds and may take an
/// item off, as Ctrl/Cmd+click does. The keys keep their meaning in both modes.
pub fn selection_click_for(held: Held, prefs: &crate::prefs::Prefs) -> (bool, bool) {
    in_add_mode(selection_click(held, prefs.selection_shift_add_only), prefs)
}

/// The Add-mode fallback (#24826) of a click's `(add, allow_toggle)` from [`selection_click`]:
/// with no selection key held, a click adds and may take an item off; a key keeps its meaning.
/// Apply it once, to the keys of every event of the click combined: Select Other combines the
/// keys held when its list opened with those of the pick, so a Shift pick stays add-only.
pub fn in_add_mode((add, allow_toggle): (bool, bool), prefs: &crate::prefs::Prefs) -> (bool, bool) {
    if prefs.selection_click_adds && !add { (true, true) } else { (add, allow_toggle) }
}

/// Whether the configured preview modifier is held without a manipulator drag.
pub fn preview_reselect(binding: PreviewModifier, held: Held, platform: Platform, manipulator_dragging: bool) -> bool {
    !manipulator_dragging && binding.matches(held, platform)
}

/// Whether the held keys keep the shown snap points where they are (Shift by default).
pub fn keep_snap_points(held: Held) -> bool {
    resolve(&[Scope::PointPick], None, held, Trigger::Live).contains(ModAction::KeepSnapPoints)
}

/// Resolve which actions are active for `held` under the given scopes and optional tool.
pub fn resolve(context: &[Scope], tool: Option<&ToolModifiers>, held: Held, trigger: Trigger) -> ActionSet {
    let mut set = ActionSet::default();
    let mut bindings: Vec<&Binding> = context.iter().flat_map(|s| s.bindings()).collect();
    if let Some(t) = tool {
        for s in t.scopes {
            bindings.extend(s.bindings());
        }
        for b in t.bindings {
            // Tool-specific bindings replace earlier ones with the same action.
            bindings.retain(|x| x.action != b.action);
            bindings.push(b);
        }
    }
    // Most specific chord wins within a group.
    let mut best_group: [Option<(u8, ModAction)>; 1] = [None];
    for b in bindings {
        if b.trigger != trigger {
            continue;
        }
        if b.defaults.is_empty() {
            continue;
        }
        let matched = b.defaults.iter().any(|c| {
            if matches!(b.matching, Match::AtLeast) && c.key_count() == 0 {
                return false;
            }
            c.matches(held, b.matching)
        });
        if !matched {
            continue;
        }
        if let Some(g) = b.action.group() {
            let idx = match g {
                Group::SelectionClick => 0,
            };
            let specificity = b.defaults.iter().map(|c| c.key_count()).max().unwrap_or(0);
            match best_group[idx] {
                Some((s, _)) if s > specificity => {}
                Some((s, prev)) if s == specificity => {
                    // Tie: earlier ModAction::ALL order wins.
                    let prev_i = ModAction::ALL.iter().position(|a| *a == prev).unwrap_or(0);
                    let cur_i = ModAction::ALL.iter().position(|a| *a == b.action).unwrap_or(0);
                    if cur_i < prev_i {
                        best_group[idx] = Some((specificity, b.action));
                    }
                }
                _ => best_group[idx] = Some((specificity, b.action)),
            }
        } else {
            set.insert(b.action);
        }
    }
    for slot in best_group.into_iter().flatten() {
        set.insert(slot.1);
    }
    set
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_modifier_uses_physical_control_and_leaves_screenshot_chords_alone() {
        let control = Modifiers { ctrl: true, ..Default::default() };
        let command = Modifiers { command: true, mac_cmd: true, ..Default::default() };
        let screenshot = Modifiers { shift: true, ..command };
        let binding = PreviewModifier::Control;
        assert!(binding.matches(Held::for_preview(control, Platform::Mac), Platform::Mac));
        for modifiers in [Modifiers::default(), command, screenshot] {
            assert!(!binding.matches(Held::for_preview(modifiers, Platform::Mac), Platform::Mac));
        }
        assert!(binding.matches(Held::for_preview(control, Platform::Other), Platform::Other));
        assert!(PreviewModifier::Primary.matches(Held::new(command, Platform::Mac), Platform::Mac));
        assert!(!PreviewModifier::Primary.matches(Held::new(screenshot, Platform::Mac), Platform::Mac));
        assert!(PreviewModifier::Alt.matches(Held::new(Modifiers::ALT, Platform::Mac), Platform::Mac));
        assert!(PreviewModifier::Shift.matches(Held::new(Modifiers::SHIFT, Platform::Mac), Platform::Mac));
        assert!(!PreviewModifier::Disabled.matches(Held::new(control, Platform::Mac), Platform::Mac));
    }

    #[test]
    fn preview_modifier_default_preserves_legacy_primary_matching() {
        assert_eq!(PreviewModifier::default(), PreviewModifier::PrimaryAtLeast);
        assert_eq!(serde_json::to_value(PreviewModifier::PrimaryAtLeast).unwrap(), "primary_at_least");
        assert_eq!(serde_json::from_value::<PreviewModifier>(serde_json::json!("primary_at_least")).unwrap(), PreviewModifier::PrimaryAtLeast);
        for platform in [Platform::Mac, Platform::Other] {
            for bits in 0..16 {
                let modifiers = Modifiers {
                    ctrl: bits & 1 != 0,
                    shift: bits & 2 != 0,
                    alt: bits & 4 != 0,
                    command: bits & 8 != 0,
                    mac_cmd: platform == Platform::Mac && bits & 8 != 0,
                };
                let held = Held::for_preview(modifiers, platform);
                assert_eq!(
                    PreviewModifier::default().matches(held, platform),
                    ModifierCombo::CTRL.matches(Held::new(modifiers, platform), Match::AtLeast)
                );
                assert_eq!(PreviewModifier::Primary.matches(held, platform), ModifierCombo::CTRL.matches(held, Match::Exact));
            }
        }
        let screenshot = Modifiers { command: true, mac_cmd: true, shift: true, ..Default::default() };
        let held = Held::new(screenshot, Platform::Mac);
        assert!(PreviewModifier::PrimaryAtLeast.matches(held, Platform::Mac));
        assert!(PreviewModifier::default().matches(held, Platform::Mac));
        assert!(!PreviewModifier::PrimaryAtLeast.matches(Held::new(Modifiers::CTRL, Platform::Mac), Platform::Mac));
    }

    #[test]
    fn preview_modifier_primary_rejects_command_with_physical_control() {
        let command = Modifiers { command: true, mac_cmd: true, ..Default::default() };
        let command_control = Modifiers { ctrl: true, ..command };
        let primary = Held::for_preview(command, Platform::Mac);
        let combined = Held::for_preview(command_control, Platform::Mac);
        assert!(PreviewModifier::Primary.matches(primary, Platform::Mac));
        assert!(combined.other, "physical Control survives Command normalisation");
        assert!(!PreviewModifier::Primary.matches(combined, Platform::Mac));
        assert!(!PreviewModifier::Control.matches(combined, Platform::Mac));
        assert!(PreviewModifier::default().matches(combined, Platform::Mac), "legacy matching permits extra modifiers");
        assert!(!preview_reselect(PreviewModifier::Primary, combined, Platform::Mac, false));
        assert!(!preview_reselect(PreviewModifier::default(), combined, Platform::Mac, true));
    }

    fn mods(shift: bool, ctrl: bool, alt: bool) -> Modifiers {
        Modifiers { shift, ctrl, alt, command: ctrl, ..Default::default() }
    }

    #[test]
    fn exact_match_requires_no_extra_keys() {
        let ctrl = ModifierCombo::CTRL;
        assert!(ctrl.matches(Held::from_modifiers(mods(false, true, false)), Match::Exact));
        assert!(!ctrl.matches(Held::from_modifiers(mods(true, true, false)), Match::Exact), "extra shift must fail");
        assert!(!ctrl.matches(Held::from_modifiers(mods(false, false, false)), Match::Exact));
    }

    #[test]
    fn held_match_allows_extra_keys() {
        let ctrl = ModifierCombo::CTRL;
        assert!(ctrl.held(mods(false, true, false)));
        assert!(ctrl.held(mods(true, true, false)), "shift+ctrl is fine for a ctrl binding");
        assert!(!ctrl.held(mods(false, false, false)));
    }

    #[test]
    fn physical_ctrl_is_primary_off_mac() {
        let ctrl_only = Modifiers::CTRL;
        assert!(ModifierCombo::CTRL.matches(Held::new(ctrl_only, Platform::Other), Match::AtLeast));
        assert!(!ModifierCombo::CTRL.matches(Held::new(ctrl_only, Platform::Mac), Match::AtLeast));
        assert_eq!(selection_click(Held::new(ctrl_only, Platform::Other), false), (true, true));
    }

    #[test]
    fn cmd_normalises_to_ctrl() {
        let ctrl = ModifierCombo::CTRL;
        let cmd_mods = Modifiers { command: true, ..Default::default() };
        assert!(ctrl.held(cmd_mods), "Cmd on macOS should match a ctrl binding");
        assert!(ctrl.matches(Held::from_modifiers(cmd_mods), Match::Exact), "exact match also normalises command");
    }

    #[test]
    fn mac_physical_ctrl_is_not_primary() {
        let ctrl = ModifierCombo::CTRL;
        let physical = Modifiers { ctrl: true, command: false, ..Default::default() };
        let held = Held::new(physical, Platform::Mac);
        assert!(!held.primary && held.other);
        assert!(!ctrl.matches(held, Match::AtLeast));
        assert!(!ctrl.matches(held, Match::Exact));
        let win = Held::new(Modifiers { ctrl: true, command: true, ..Default::default() }, Platform::Other);
        assert!(ctrl.matches(win, Match::AtLeast));
    }

    #[test]
    fn label_formats_correctly() {
        assert_eq!(ModifierCombo::CTRL.label_for(Platform::Other), "Ctrl/Cmd");
        assert_eq!(ModifierCombo::CTRL.label_for(Platform::Mac), "Cmd");
        assert_eq!(ModifierCombo::NONE.label_for(Platform::Other), "None");
        assert_eq!(ModifierCombo::CTRL_ALT.label_for(Platform::Other), "Ctrl/Cmd or Alt");
        assert_eq!(ModifierCombo::CTRL_ALT.label_for(Platform::Mac), "Cmd or Option");
        assert_eq!(ModifierCombo { shift: true, ctrl: true, alt: false }.label_for(Platform::Other), "Shift+Ctrl/Cmd");
    }

    #[test]
    fn manipulator_free_thread_local_roundtrip() {
        set_manipulator_free(true);
        assert!(manipulator_free());
        set_manipulator_free(false);
        assert!(!manipulator_free());
    }

    #[test]
    fn target_midpoint_live_resolves_from_sketch_scopes() {
        set_target_midpoint(false);
        let shift = Held { shift: true, ..Default::default() };
        let set = resolve(&[Scope::SketchDraw], None, shift, Trigger::Live);
        assert!(set.contains(ModAction::TargetMidpoint));
        assert!(!set.contains(ModAction::SuppressSnap));
        set_target_midpoint(true);
        assert!(target_midpoint());
        set_target_midpoint(false);
        assert!(!target_midpoint());
    }

    #[test]
    fn preview_reselect_has_no_hardcoded_primary_binding() {
        let primary = Held { primary: true, ..Default::default() };
        let set = resolve(&[Scope::FeaturePreview], None, primary, Trigger::Live);
        assert!(!set.contains(ModAction::PreviewReselect));
        let press = resolve(&[Scope::FeaturePreview], None, primary, Trigger::Press);
        assert!(!press.contains(ModAction::PreviewReselect));
    }

    #[test]
    fn preview_reselect_skips_while_manipulator_dragging() {
        let primary = Held { primary: true, ..Default::default() };
        for binding in PreviewModifier::CHOICES {
            assert!(!preview_reselect(binding, primary, Platform::Other, true), "free-drag must not hide the preview");
        }
        assert!(preview_reselect(PreviewModifier::Control, primary, Platform::Other, false));
        set_manipulator_dragging(true);
        assert!(manipulator_dragging());
        set_manipulator_dragging(false);
        assert!(!manipulator_dragging());
    }

    #[test]
    fn selection_scope_resolves_shift_add_and_primary_toggle() {
        let shift = Held { shift: true, ..Default::default() };
        let primary = Held { primary: true, ..Default::default() };
        let both = Held { shift: true, primary: true, ..Default::default() };
        let add = resolve(&[Scope::Selection], None, shift, Trigger::Press);
        assert!(add.contains(ModAction::SelectAdd));
        assert!(!add.contains(ModAction::SelectToggle));
        let toggle = resolve(&[Scope::Selection], None, primary, Trigger::Press);
        assert!(toggle.contains(ModAction::SelectToggle));
        assert!(!toggle.contains(ModAction::SelectAdd));
        // Shift+Primary: single-key tie → SelectToggle wins (earlier in ModAction::ALL).
        let combo = resolve(&[Scope::Selection], None, both, Trigger::Press);
        assert!(combo.contains(ModAction::SelectToggle));
        assert!(!combo.contains(ModAction::SelectAdd));
    }

    /// Add mode turns only the plain click into an adding, toggling one: Shift still adds
    /// without removing when that setting is on, and with Add mode off every chord is as before.
    #[test]
    fn add_mode_makes_a_plain_click_add_and_leaves_the_chords_alone() {
        let plain = Held::default();
        let shift = Held { shift: true, ..Default::default() };
        let primary = Held { primary: true, ..Default::default() };
        let mut prefs = crate::prefs::Prefs::default();
        for held in [plain, shift, primary] {
            assert_eq!(selection_click_for(held, &prefs), selection_click(held, false), "off: as before for {held:?}");
        }
        prefs.selection_click_adds = true;
        assert_eq!(selection_click_for(plain, &prefs), (true, true), "a plain click adds and may take off");
        assert_eq!(selection_click_for(shift, &prefs), (true, true));
        assert_eq!(selection_click_for(primary, &prefs), (true, true));
        prefs.selection_shift_add_only = true;
        assert_eq!(selection_click_for(shift, &prefs), (true, false), "Shift still only adds");
        assert_eq!(selection_click_for(plain, &prefs), (true, true));
    }

    #[test]
    fn selection_click_respects_shift_add_only_pref() {
        let shift = Held { shift: true, ..Default::default() };
        let primary = Held { primary: true, ..Default::default() };
        assert_eq!(selection_click(shift, true), (true, false));
        assert_eq!(selection_click(shift, false), (true, true));
        assert_eq!(selection_click(primary, true), (true, true));
        assert_eq!(selection_click(Held::default(), true), (false, false));
    }

    #[test]
    fn isocurve_shift_resolves_via_descriptor() {
        let held = Held { shift: true, ..Default::default() };
        let set = resolve(&[], descriptor("sketch.isoparametric_curve"), held, Trigger::Press);
        assert!(set.contains(ModAction::IsoCurveAlternate));
        let bare = resolve(&[], None, held, Trigger::Press);
        assert!(!bare.contains(ModAction::IsoCurveAlternate));
    }

    #[test]
    fn extend_shift_is_the_pair_action_and_not_a_midpoint_snap() {
        let held = Held { shift: true, ..Default::default() };
        let press = resolve(&[], descriptor("sketch.extend"), held, Trigger::Press);
        assert!(press.contains(ModAction::ExtendPair));
        let plain = resolve(&[], descriptor("sketch.extend"), Held::default(), Trigger::Press);
        assert!(!plain.contains(ModAction::ExtendPair));
        // Sketch scopes give Shift the midpoint snap while drawing; Extend's own entry turns it off.
        let live = resolve(&[Scope::SketchDraw, Scope::SketchDrag], descriptor("sketch.extend"), held, Trigger::Live);
        assert!(!live.contains(ModAction::TargetMidpoint));
        let drawing = resolve(&[Scope::SketchDraw, Scope::SketchDrag], descriptor("sketch.line"), held, Trigger::Live);
        assert!(drawing.contains(ModAction::TargetMidpoint));
    }

    #[test]
    fn rectangle_shift_is_the_square_action_and_not_a_midpoint_snap() {
        let held = Held { shift: true, ..Default::default() };
        let scopes = [Scope::SketchDraw, Scope::SketchDrag];
        for tool in ["sketch.rectangle.two_point", "sketch.rectangle.center"] {
            let live = resolve(&scopes, descriptor(tool), held, Trigger::Live);
            assert!(live.contains(ModAction::SquareRectangle), "{tool}");
            assert!(!live.contains(ModAction::TargetMidpoint), "{tool}");
            let plain = resolve(&scopes, descriptor(tool), Held::default(), Trigger::Live);
            assert!(!plain.contains(ModAction::SquareRectangle), "{tool}");
        }
        let line = resolve(&scopes, descriptor("sketch.line"), held, Trigger::Live);
        assert!(!line.contains(ModAction::SquareRectangle));
    }

    #[test]
    fn rounded_and_three_point_rectangles_share_the_square_action() {
        let held = Held { shift: true, ..Default::default() };
        let scopes = [Scope::SketchDraw, Scope::SketchDrag];
        for tool in ["sketch.rectangle.rounded", "sketch.rectangle.three_point"] {
            let live = resolve(&scopes, descriptor(tool), held, Trigger::Live);
            assert!(live.contains(ModAction::SquareRectangle), "{tool}");
            assert!(!live.contains(ModAction::TargetMidpoint), "{tool}");
            let plain = resolve(&scopes, descriptor(tool), Held::default(), Trigger::Live);
            assert!(!plain.contains(ModAction::SquareRectangle), "{tool}");
        }
        let edge_center = resolve(&scopes, descriptor("sketch.rectangle.edge_center"), held, Trigger::Live);
        assert!(!edge_center.contains(ModAction::SquareRectangle));
    }

    #[test]
    fn canvas_trace_alt_wheel_leaves_selection_and_zoom_combinations_alone() {
        let action = |held| resolve(&[Scope::CanvasTrace], None, held, Trigger::Live).contains(ModAction::TraceTolerance);
        assert!(action(Held { alt: true, ..Default::default() }));
        for held in [
            Held::default(),
            Held { primary: true, ..Default::default() },
            Held { alt: true, primary: true, ..Default::default() },
            Held { alt: true, shift: true, ..Default::default() },
        ] {
            assert!(!action(held));
        }
    }

    #[test]
    fn action_ids_are_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for a in ModAction::ALL {
            assert!(seen.insert(a.id()), "duplicate id {}", a.id());
            assert_eq!(ModAction::from_id(a.id()), Some(*a));
        }
    }

    #[test]
    fn tools_host_covers_interactive_sketch_create_commands() {
        for entry in crate::tools::MODIFIERS {
            assert!(crate::tools::Tool::for_command(entry.tool).is_some(), "orphan descriptor {}", entry.tool);
            assert_eq!(descriptor(entry.tool).map(|d| d.tool), Some(entry.tool));
        }
        // Every command owned directly by tools.rs (not sketch_tools) has a descriptor.
        for id in ["sketch.line", "sketch.rectangle.two_point", "sketch.circle.center", "sketch.constraint.coincident", "sketch.dimension"] {
            assert!(descriptor(id).is_some(), "missing descriptor for {id}");
        }
    }

    #[test]
    fn hosts_have_unique_tool_ids_and_cover_seeded_commands() {
        let mut seen = std::collections::BTreeSet::new();
        for entry in HOSTS.iter().flat_map(|h| h.iter()) {
            assert!(seen.insert(entry.tool), "duplicate tool id {}", entry.tool);
        }
        for id in ["sketch.isoparametric_curve", "sketch.pattern.rectangular", "solid.pattern.circular", "solid.extrude", "sketch.move"] {
            assert!(descriptor(id).is_some(), "missing descriptor for {id}");
        }
        assert_eq!(descriptor("sketch.pattern.rectangular").unwrap().audit, Audit::VerifiedNoOp);
        assert_eq!(descriptor("solid.pattern.circular").unwrap().audit, Audit::VerifiedNoOp);
        assert_eq!(descriptor("sketch.isoparametric_curve").unwrap().audit, Audit::Implemented);
        assert_eq!(descriptor("sketch.line").unwrap().audit, Audit::Implemented);
        // Seeded hosts: no Unaudited leftovers once scopes are assigned.
        for entry in HOSTS.iter().flat_map(|h| h.iter()) {
            assert_ne!(entry.audit, Audit::Unaudited, "{} still Unaudited", entry.tool);
        }
    }

    /// A hint that names Ctrl or Alt names Cmd or Option on a Mac, in every language.
    #[test]
    fn hints_name_cmd_and_option_on_a_mac_in_every_language() {
        const HINTS: [&str; 8] = [
            "ui.agent_chat_placeholder_busy",
            "ui.agent_chat_send_now_tip",
            "ui.ai_toolbar_button_note",
            "ui.browser_search_tip",
            "ui.frame_arrow_a_tip",
            "ui.frame_rotate_tip",
            "forms.prototype.short_help",
            "render.pick_help",
        ];
        let ctx = egui::Context::default();
        ctx.set_os(egui::os::OperatingSystem::Mac);
        let _h = crate::scenario::Harness::new();
        assert!(solidcraft_ui_text::locales().len() >= 20, "the catalogs are installed");
        for catalog in solidcraft_ui_text::locales() {
            let language = catalog.id;
            let _scope = solidcraft_ui_text::scope(language);
            for key in HINTS {
                let shown = mac_key_names(&ctx, solidcraft_ui_text::tr_by_id(key)).into_owned();
                assert!(shown.contains("Cmd"), "{language} {key}: {shown}");
                for other in ["Ctrl", "Strg", "Ktrl"] {
                    assert!(!shown.contains(other), "{language} {key}: {shown}");
                }
            }
        }
    }

    #[test]
    fn mac_key_names_rewrite_whole_words_only() {
        let ctx = egui::Context::default();
        ctx.set_os(egui::os::OperatingSystem::Mac);
        assert_eq!(mac_key_names(&ctx, "Alt+Left, Ctrl-click, Altitude, とCtrlを"), "Option+Left, Cmd-click, Altitude, とCmdを");
        ctx.set_os(egui::os::OperatingSystem::Nix);
        assert_eq!(mac_key_names(&ctx, "Alt or Ctrl"), "Alt or Ctrl");
    }

    /// The app bar's editor says Option+Left/Right on a Mac, the keys that move an item there.
    #[test]
    fn the_app_bar_editor_names_option_on_a_mac() {
        let mut h = crate::scenario::Harness::new();
        h.ctx.set_os(egui::os::OperatingSystem::Mac);
        h.app.home.open = false;
        h.app.toolbar_custom.app_bar_customizing = true;
        h.frames(4);
        let mut texts = Vec::new();
        for clipped in &h.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Text(text) = shape {
                    texts.push(text.galley.text().to_string());
                }
            });
        }
        let hint = texts.iter().find(|t| t.contains("Left/Right")).unwrap_or_else(|| panic!("the editor's key hint: {texts:?}"));
        assert!(hint.contains("Option+Left/Right"), "{hint}");
    }
}
