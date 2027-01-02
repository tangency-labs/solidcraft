//! Local Weld form; the dialog adapter saves its settings and supported symbol through commands.
//! The hidden public module is solely the native preview's entry point.

use cad_geom::det::DetMath;
use egui::{Rect, Ui};
use solidcraft_theme::Tokens;

#[path = "weld_panel/limits.rs"]
pub(crate) mod limits;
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

// One source of type metadata; the four quick choices and the family picker share it. The icons
// are the welds' elementary symbols (ISO 2553) on a reference line; a groove weld's follows its
// groove ([`groove_icon`]).
macro_rules! types {
    ($( $variant:ident, $id:literal, $icon:literal, $kind:ident, $visible:literal, $soon:literal, $tbd:literal, $family:literal; )*) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub enum WeldType { #[default] Fillet, $($variant,)* }
        pub const TYPES: &[TypeInfo] = &[
            TypeInfo { weld_type: WeldType::Fillet, label: "ui.weld.type.fillet", icon: "weld_symbol_fillet", kind: WhereKind::Line, visible: true, soon: false, look_tbd: false, family: 0 },
            $(TypeInfo { weld_type: WeldType::$variant, label: concat!("ui.weld.type.", $id), icon: $icon, kind: WhereKind::$kind, visible: $visible, soon: $soon, look_tbd: $tbd, family: $family },)*
        ];
    }
}
types! {
    Butt, "butt", "weld_symbol_v", Line, true, false, false, 0;
    Edge, "edge", "weld_symbol_edge", Line, false, false, false, 0;
    Plug, "plug", "weld_symbol_plug", Hole, false, false, false, 1;
    Spot, "spot", "weld_symbol_spot", Point, true, false, false, 2;
    Seam, "seam", "weld_symbol_seam", Line, false, false, false, 0;
    Stud, "stud", "weld_symbol_stud", Ring, false, false, false, 3;
    Surfacing, "surfacing", "weld_symbol_surfacing", Area, false, false, false, 4;
    Tack, "tack", "weld_symbol_tack", Line, true, false, false, 0;
    Interface, "interface", "weld_symbol_interface", Area, false, false, false, 4;
}

/// The processes a saved weld of type `weld_type` can be made with: each its ISO 4063 number and its name.
pub(crate) fn processes_of(weld_type: &str) -> Vec<(&'static str, &'static str)> {
    let info = TYPES.iter().find(|info| info.label.strip_prefix("ui.weld.type.") == Some(weld_type));
    info.map(|info| sections::look::named(info.weld_type)).unwrap_or_default()
}

impl WeldType {
    /// Whether the type floats on sketch curves with no part (T79): spot and seam welds join
    /// sheets and plug and stud welds stand on a part, so a sketch only guides them.
    pub fn floats(self) -> bool {
        matches!(self, WeldType::Fillet | WeldType::Butt | WeldType::Edge | WeldType::Tack | WeldType::Surfacing)
    }

    pub fn info(self) -> &'static TypeInfo {
        // Exhaustive table above; use a safe fallback if a future variant omits its row.
        TYPES.iter().find(|t| t.weld_type == self).unwrap_or(&TYPES[0])
    }
}

/// The icon of a groove weld made with the groove at `groove` in the document's list
/// (`solidcraft_engine::doc::weld::ALL_GROOVES`): that groove's elementary symbol.
fn groove_icon(groove: usize) -> &'static str {
    const ICONS: &[&str] = &[
        "weld_symbol_square",
        "weld_symbol_v",
        "weld_symbol_bevel",
        "weld_symbol_u",
        "weld_symbol_j",
        "weld_symbol_y",
        "weld_symbol_hy",
        "weld_symbol_x",
        "weld_symbol_k",
        "weld_symbol_uu",
        "weld_symbol_jj",
        "weld_symbol_flare_bevel",
        "weld_symbol_flare_v",
    ];
    ICONS.get(groove).copied().unwrap_or("weld_symbol_v")
}

pub use solidcraft_ui_intent::form::weld::Face;

/// A face with a height to give: flat has none, nor has the standard one, which is built flat.
pub(crate) fn curved(face: Face) -> bool {
    matches!(face, Face::Convex | Face::Concave)
}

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
/// How deep (mm) a partial butt weld opens, but in thinner sheet.
pub const PARTIAL_DEPTH: f64 = 3.0;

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
    /// How far in from its edge a row of spots lies ([`WeldPanelState::spot_row`]).
    pub o: String,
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
            t: "3.0".into(),
            w: "6.0".into(),
            o: String::new(),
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
    blend_toes: bool,
    process: String,
    overlap: String,
    spot_look: usize,
    tolerances: std::collections::BTreeMap<String, String>,
}

/// A length of an intermittent row on its run (6d): `start` mm from the run's first end and
/// `length` long, between `room` (the previous length's end, or the run's first end, and the next
/// one's start, or the run's last end); `of` lengths on its side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SectionSpan {
    pub run: [[f64; 3]; 2],
    pub start: f64,
    pub length: f64,
    pub room: [f64; 2],
    pub of: usize,
}

/// How a spot weld's row along an edge is laid out (#24180 W48).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpotRow {
    /// One spot every `e`.
    Pitch,
    /// `n` spots spread evenly.
    Count,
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
    /// The depths of a partial butt weld at places along its joint, each its place and its depth as typed
    /// (W25). Empty: one depth, the size `s`.
    pub depths: Vec<[String; 2]>,
    /// The weld previewed may have such depths, as its builder tells it.
    pub depth_may_change: bool,
    pub root: usize,
    /// When a backing run is welded: 0 before the groove, 1 after it (W51).
    pub back_run_after: usize,
    pub root_gap: String,
    pub add_fillet: bool,
    pub focus_dimension: Option<&'static str>,
    pub picks: Picks,
    /// The box each pick of the list the type shows is in (0: the joint; a butt weld's backing
    /// strip or a stud's plate: 1), in the same order. The dialog fills it.
    pub pick_roles: Vec<usize>,
    /// The pick whose row is under the pointer, lit in the view.
    pub pick_hovered: Option<usize>,
    /// The rows of the pick list whose part is gone, in the error colour (W40).
    pub picks_lost: Vec<usize>,
    /// The parts the weld joins, each with whether it was found and not picked (W40), and whether the
    /// found ones are known yet.
    pub joins: Vec<(String, bool)>,
    pub joins_read: bool,
    /// Size up to's box was clicked: the next pick in the view is what the weld reaches.
    pub size_target_active: bool,
    /// Surfacing rows: the edge picked for them to run along, as its chip names it; none: the face's longest edge.
    pub rows_along: Option<String>,
    /// A flat face is picked, on which rows can run along an edge: round a round one they are rings.
    pub rows_on_flat: bool,
    pub size: SizeValues,
    /// What the boxes of a weld type not shown before open with, in the panel's unit, a tack's
    /// length and spacing with them.
    pub opening: SizeValues,
    /// The fillet size the panel last set itself (its default, then the picked sheets' thickness, W111) with the
    /// picks it was set for: a size the user typed differs, and stays. The dialog fills it.
    pub auto_size: Option<(String, String)>,
    pub size_by_leg: bool,
    /// How many times a fillet's throat its equal legs are in the corner previewed: the square root of 2
    /// where that is square, or not read.
    pub leg_per_throat: f64,
    /// The same in the corner on the other side, for a weld on both ([`Self::other_in_step`]).
    pub other_leg_per_throat: f64,
    /// A fillet sized by its two legs z1 and z2 (the a or z box is then hidden, its value kept).
    pub unequal_legs: bool,
    /// 0: arrow side, 1: other side. Both sides is `both_sides`, with the arrow side here.
    pub side: usize,
    pub face: Face,
    /// The second half's face, with `different_halves` on a fillet.
    pub face2: Face,
    /// A groove weld's convex cap running out smoothly over the plates (`face` is then convex).
    pub blend_toes: bool,
    /// A surfacing layer laid as separate rows of width w (else one smooth layer: no w, no overlap).
    pub surfacing_rows: bool,
    /// How one smooth surfacing layer's edges are chosen, a place in `LAYER_EDGES`; none: as it is built with none.
    pub smooth_edges: Option<usize>,
    /// The row width a surfacing layer opens with, in the panel's unit (`w` of the others is a seam's).
    pub opening_row: String,
    pub sheet_picked: bool,
    pub tangent_chain: bool,
    /// Intermittent lengths (6b): how many (empty: as many as fit along the path), each
    /// `span_length` long, `span_pitch` apart centre to centre or `span_gap` apart end to start
    /// (`span_by_gap`).
    pub span_count: String,
    pub span_pitch: String,
    pub span_length: String,
    pub span_gap: String,
    pub span_by_gap: usize,
    pub spans: bool,
    /// From/To (6a): the weld covers part of its path, `extent_length` long from `extent_start`
    /// (mm, expressions) after the path's start.
    pub extent: bool,
    pub extent_start: String,
    pub extent_length: String,
    /// What it runs from and to (W32), each in place of the number typed there.
    pub limits: limits::LimitPicks,
    /// The length of the weld's path (mm), as its preview's builder tells it; none before a
    /// preview, or where the builder does not tell it.
    pub path_length: Option<f64>,
    /// That path runs closed (a ring), as the builder tells it.
    pub path_closes: bool,
    /// A count was typed before the path's length was known: the gap is fitted to it once it is
    /// ([`WeldPanelState::fit_typed_count`]).
    pub fit_when_told: bool,
    /// The weld previewed runs along no path (a relief filled): From/To and Intermittent mean
    /// nothing on it and are not shown (W126).
    pub no_path: bool,
    /// The straight run From/To is laid along, from the end its start is measured from, as the
    /// preview's builder tells it: the drag arrows for the start and the length stand on it.
    pub path_run: Option<[[f64; 3]; 2]>,
    /// The same for a sketch path that turns (arcs, corners): points along it, each with how far
    /// along it is (mm); empty for the others.
    pub path_course: Vec<(f64, [f64; 3])>,
    /// The lengths of each side's paths, the arrow side's first: one, or several where its joints do not
    /// meet. From/To and intermittent lengths start anew on each, and `path_length` is the longest. One
    /// list alone is both sides'.
    pub joint_paths: Vec<Vec<f64>>,
    /// The lengths of an intermittent row in space, per side built, with the run they are laid
    /// along from the end they are measured from, as the preview's builder tells them (6d).
    pub section_runs: Vec<([[f64; 3]; 2], Vec<solidcraft_engine::doc::weld_fillet::PlacedSection>)>,
    /// The lengths set on their own (6d), saved with the weld.
    pub sections: Vec<solidcraft_engine::doc::weld::WeldSection>,
    /// The length picked in the view, as (other side, number): its drag arrows are shown.
    pub section_picked: Option<(bool, u32)>,
    /// The Instances to skip field is active: each length has a checkbox in the view.
    pub skipping: bool,
    pub both_sides: bool,
    /// With `both_sides`: the other side's own weld where it differs from the arrow side (set in
    /// the symbol editor: its type, groove, finish and sizes are read from here, the rest is this
    /// panel's). None: the same weld on both sides.
    pub other: Option<Box<WeldPanelState>>,
    /// Type, Size and Finish show the other side's own weld (`other`), not the arrow side's.
    pub editing_other: bool,
    /// This is the panel of the other side's own weld: it has only what that side has of its own.
    pub is_other: bool,
    pub staggered: bool,
    /// The start end's shape and the last end's (6c): square, tapered, rounded.
    pub ends: usize,
    pub last_end: usize,
    pub sharp_mitre: bool,
    /// How an edge weld's cap turns its path's corners, by its place in
    /// [`solidcraft_engine::doc::weld::CORNERS`]: mitred (the default), rounded, wrapped.
    pub corners: usize,
    /// How a fillet's beads meet round an outside corner of its path: wrapped (0, the default)
    /// or mitred (1). Rounded is wrapped on a fillet, whose root runs on the corner.
    pub fillet_corners: usize,
    /// Corners clicked in the view to turn on their own, against the Corners choice (pg2 W2),
    /// saved with the weld.
    pub corners_at: Vec<solidcraft_engine::doc::weld::CornerAt>,
    /// The path's corners as the preview's builder tells them: each one's point, how it turns
    /// (mitred, rounded or wrapped), whether it can turn another way, and whether rounded is one
    /// of its ways. Drawn in the view to be clicked.
    pub preview_corners: Vec<([f64; 3], &'static str, bool, bool)>,
    /// How deep (mm) a partial butt weld goes with its box empty.
    pub depth_opens: f64,
    /// Why the joint last built takes no concave face (a seam with no groove, a flush tab's rim): the
    /// finish is greyed with it.
    pub no_hollow: Option<&'static str>,
    /// The bead previewed turns no corner (a straight run, a pipe, a box section's rounded
    /// corners): Corners is not offered (W116).
    pub no_corners: bool,
    pub merge_crossing: bool,
    pub different_halves: bool,
    pub field_weld: bool,
    /// It runs round three sides of a part, a mark on the symbol (`WeldSettings::three_sides`).
    pub three_sides: bool,
    pub all_around: bool,
    /// A fillet's run is closed round its joint, as read from the parts (a ring round a stud, a
    /// rod or a tube): all around by itself, so no ends and no other side are offered.
    pub closed_run: bool,
    /// A fillet that goes round with no corner on its path, as read from the parts (a ring, a tube
    /// 0.5 mm off its plate, a cone's foot): no corners are offered, and no ends but in lengths.
    pub round_gap: bool,
    /// A seam weld is a stake weld, as read from the parts (its pick on a skin with a web
    /// standing under it): its own size sketch and its depth into the web.
    pub stake: bool,
    /// A stake weld's width at the faying surface, as read from the parts: the size its symbol
    /// carries (ISO 2553:2019 5.13). None for any other weld, or no width yet.
    pub stake_size: Option<f64>,
    /// A plug weld only fills its hole shut, as read from the parts (none lies under it): its symbol
    /// is drawn without the plug's sign (W135).
    pub hole_shut: bool,
    /// How wide a plug weld's hole is where the parts meet, whether it is a slot and how long a slot is, as read
    /// from the parts: the d or c of its symbol (ISO 2553:2019 5.6, 5.7) and its length. None for any other weld.
    pub plug_hole: Option<(f64, bool, Option<f64>)>,
    /// The groove depths given with the symbol of the weld edited, which no field here shows
    /// ([`solidcraft_feature_weld::symbol_drawing::Weld::groove_depths`]): its symbol keeps them.
    pub groove_depths: [Option<(solidcraft_feature_weld::symbol_drawing::Kind, f64)>; 2],
    /// Why the parts give this weld no other side, as read from them (a fillet with no corner
    /// behind its standing part, an edge weld all around): the side is not offered then (W116).
    pub no_other_side: Option<&'static str>,
    /// The types a weld of its own on the other side can have on the joint picked, as read from the
    /// parts; `None` until they are read.
    pub other_types: Option<Vec<&'static str>>,
    /// The side (and Both) chosen before All around took the choice, its bead being on both sides of the
    /// part already: back when All around is taken off ([`Self::side_back`], B18-U6).
    pub side_kept: Option<(usize, bool)>,
    /// All around would lay nothing past the joint picked, as read from the parts: not offered
    /// (W116) unless it is on.
    pub no_way_around: bool,
    /// A fillet's other side lies inside a tube or a box section, as read from the parts: its hint says so.
    pub other_inside: bool,
    /// The joint picked is still being read: its side, All around and ends are greyed until it is known
    /// which of them it has (B16-U1). The dialog fills it.
    pub joint_unread: bool,
    /// No bead of the joint picked has come back yet: the same for Corners, told by the bead.
    pub bead_unread: bool,
    /// A butt weld joins a T whose stem is cut from one face only, as read from the parts: its
    /// side is offered (the bead stays in the cut, the other side is where the arrow points), and
    /// Both is that bead and a fillet of its own behind the stem ([`Self::other`]).
    pub t_one_face: bool,
    /// Whether a fillet can lie on top of a butt weld's groove, as read from the parts: "Fillet on top" is offered
    /// there. `None`: not read yet.
    pub takes_fillet: Option<bool>,
    /// A butt weld whose face can only be level, as read from the parts (a tube as wide as the round one it stands on): no
    /// convex, concave or blended finish is offered.
    pub level_only: bool,
    /// A point of a sketch is among the picks: "All points of this sketch" is offered.
    pub sketch_points: bool,
    pub process: String,
    pub process_search: String,
    pub spot_look: usize,
    /// A resistance seam's nugget depth as typed, in % of each sheet; empty: half.
    pub nugget_depth: String,
    /// How deep a fusion spot or seam reaches into the last of its sheets, in % of it.
    pub fusion_depth: String,
    /// The shape of its melted zone: by its process, straight, tapered.
    pub fusion_shape: usize,
    /// How many sheets the picked resistance spot or seam goes through, once read.
    pub stack_sheets: Option<usize>,
    /// The sheets read cannot take a seam's nugget: more than two, or curved some other way than round
    /// along or across the seam.
    pub nugget_unbuilt: bool,
    /// How a resistance seam is laid: 0 one band, 1 a row of spots, [`Self::seam_pitch`] apart (Q110).
    pub seam_row: usize,
    /// That pitch as typed, in the panel's unit.
    pub seam_pitch: String,
    /// The pitch the panel set itself from the sheets picked: one the user typed differs, and stays.
    pub seam_pitch_proposed: String,
    /// The sheets read cannot take a row of spots: a seam all the way round two tubes.
    pub row_unbuilt: bool,
    /// The spot diameter the panel set itself from the sheets picked: a size the user typed
    /// differs, and stays. None: still the one it opens with.
    pub spot_proposed: Option<String>,
    /// The spot near an edge that holds [`Self::spot_proposed`] under the size its sheets take.
    pub spot_held: Option<solidcraft_engine::doc::weld_build::Held>,
    /// The spots labelled once, d ○ n (e), where they lie evenly in a row; else one symbol each. Studs and round plugs the
    /// same, on the weld's one symbol.
    pub spots_grouped: bool,
    /// The edited spot weld is a row along a picked edge, with its inset `o` and its pitch or count.
    /// None: a spot at each click, as every spot weld made in the panel.
    pub spot_row: Option<SpotRow>,
    /// Where the picked spots are, in pick order (set with the picks), for the symbol of a row.
    pub spot_points: Vec<[f64; 3]>,
    /// The 3D symbol's own font, size and line width (W79); unset parts take the design's.
    pub symbol_look: solidcraft_engine::doc::weld_symbol_place::Look,
    /// Whether the design's own look puts a tail's items below one another (W550), for a weld that says nothing.
    pub design_tail_lines: bool,
    /// The design's own symbol look, which every weld takes where its own leaves a part unset.
    pub design_look: solidcraft_engine::doc::weld_symbol_place::Look,
    /// The 3D symbol's own colour as typed, #RRGGBB; empty: the design's.
    pub symbol_colour: String,
    /// What is typed to find a font for the 3D symbol.
    pub symbol_font_search: String,
    /// The colour of beads without one of their own, from the settings; none: weld blue. Not the
    /// weld's: nothing of it is saved.
    pub standard_bead: Option<[u8; 3]>,
    /// The beads' own colour as typed, #RRGGBB (W68); empty: weld blue.
    pub bead_colour: String,
    /// The beads without their process's texture (W73).
    pub plain_texture: bool,
    pub passes_shown: bool,
    /// Passes per layer, root first, as typed ("1, 2, 3"); empty: one pass.
    pub passes_layout: String,
    /// How high a melt-through root's bead is asked, as typed (mm); empty: as high as it is built with none asked.
    pub root_height: String,
    /// What is asked in a groove's root, one of `ROOT_INSERTS`; empty: nothing. It counts where the weld can have it
    /// ([`Self::root_insert`]).
    pub root_insert: String,
    /// Its material and dimensions, as typed.
    pub root_insert_note: String,
    /// Each layer of passes no taller than this, as typed (mm); empty: from the standard.
    pub pass_height: String,
    /// How the layers lie: 0 stacked up out of the joint, 1 side by side across it.
    pub passes_vertical: usize,
    /// The Multiple passes section's rows are shown.
    pub passes_open: bool,
    pub penetration_shown: bool,
    pub advanced_open: bool,
    /// The weld's own tolerance values as typed, by the name each is saved under (lengths, a tilt in degrees); one
    /// that is empty or not there: the standard's (W645).
    pub tolerances: std::collections::BTreeMap<String, String>,
    /// The Tolerances section's rows are shown.
    pub tolerances_open: bool,
    pub density: String,
    pub overlap: String,
    pub reference_plane: usize,
    pub notices: Vec<WeldNotice>,
    /// What the builder told of the bead previewed: the symbol shows what is built. The dialog fills it.
    pub built: std::sync::Arc<[solidcraft_engine::doc::weld_build::WeldNotice]>,
    /// How the layers lie changes the weld as last built (more than one pass, stacked or side by side): Layers is
    /// offered. Kept while the preview is refused ([`Self::layers_told`]).
    pub layers_matter: bool,
    pub type_picker_open: bool,
    pub tack_mode: usize,
    /// A projection weld's projections: their shape, and the sizes beside `d` as typed (W15).
    pub projection: sections::projection::ProjectionDraft,
    /// A stud weld's stud is picked by its own part (its foot edge or side), which gives its size.
    pub stud_picked: bool,
    /// Beside the stud picked more places are clicked, each a stud of the size typed.
    pub stud_places: bool,
    /// The stud weld holds a weld-on part, whose kind sets the process and the collar.
    pub of_weld_on_part: bool,
    /// A butt weld's picks are two cut faces touching on a mitre (B18): its toes' width `w` is
    /// asked for and Concave is not offered.
    pub mitre_joint: bool,
    /// A butt weld's picks lie on a hollow section's end, which it can run all around.
    pub hollow_joint: bool,
    /// The Symbol section's rows are shown.
    pub symbol_open: bool,
    /// What is set on the symbol alone, in the symbol editor; the rest of it shows what is built.
    pub by_hand: solidcraft_feature_weld::weld_symbol_by_hand::SymbolByHand,
    /// The boxes of [`Self::by_hand`] as typed, by row, and whether they can be read.
    pub by_hand_drafts: std::collections::BTreeMap<String, (String, bool)>,
    /// The rows of [`Self::by_hand`] are shown.
    pub by_hand_open: bool,
    /// Set by a click on the pinned symbol, which only reads the panel: the next pass opens the
    /// Symbol section and gives its size box the keyboard.
    pub symbol_requested: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Quality level kept with the weld, `<standard>-<B|C|D>` ("ISO 5817-C"); empty: none.
    pub quality: String,
    /// ISO 6947 welding position (PA..PK); empty: none.
    pub position: String,
    /// Filler metal designation; empty: none.
    pub filler: String,
    /// Welding procedure specification reference; empty: none.
    pub wps: String,
    /// The user's own weld papers, and the procedure taken from them.
    pub papers: sections::papers::Papers,
    /// Free text for the symbol's tail; empty: none.
    pub tail_text: String,
    /// The joint standard's number and the weld's code in it, for a symbol written as text; empty: not given.
    pub joint_standard: String,
    pub weld_code: String,
    /// How the face is finished after welding, by its saved name (`WeldSettings::finishing`); empty: none.
    pub finishing: String,
    /// Pre-heat, interpass temperature and post-weld heat treatment in the user's words; empty: none. Low hydrogen is asked for.
    pub preheat: String,
    pub interpass: String,
    pub pwht: String,
    pub low_hydrogen: bool,
    /// The treatment the weld opened here was saved with.
    pub(crate) treatment_saved: Option<solidcraft_engine::doc::weld::WeldTreatment>,
    /// The rows of the treatment and the testing note are shown.
    pub data_open: bool,
    /// The testing note; empty: none.
    pub ndt_note: String,
    /// What the extent suggested for its tests goes by.
    pub testing: sections::testing::Testing,
    /// The testing methods planned, with their extents in per cent.
    pub ndt_methods: std::collections::BTreeMap<String, f64>,
    /// The welds placed with this panel while it is open, listed in it: id, name ("W2 Fillet")
    /// and whether it is the one edited now. The dialog fills it.
    pub made: Vec<(u64, String, bool)>,
    /// A saved weld is edited (its 3D symbol can be reset, W17). The dialog fills it.
    pub editing: bool,
    /// Picks of several types (#24180 W7): the welds one OK makes, each row's text ("W5 Fillet ·
    /// …") and whether it is the one shown; empty for picks of one type. The dialog fills it.
    pub will_create: Vec<(String, bool)>,
    /// The sizes of the welds the preview shows on the one joint, beside a plate that steps back at an end of it; none
    /// where it is one weld. The dialog fills it.
    pub steps: Vec<String>,
    /// The picks of those that no weld takes, each with why.
    pub left_out: Vec<String>,
    /// The picks are sketch curves: a floating weld along them (T79). The dialog fills it.
    pub floating: bool,
    /// A floating weld's angle as typed, degrees: a fillet's between its legs, a groove's α or β;
    /// empty: 90 for a fillet, ISO 9692-1's for a groove.
    pub float_angle: String,
    /// A floating weld's second leg, or its groove, below the sketch's plane.
    pub flip_up: bool,
    /// Tangent Chain while sketch curves are picked: whether a curve picked brings every curve that
    /// carries it on smoothly. None: no curve is picked. The dialog fills it.
    pub sketch_chain: Option<bool>,
    /// A floating groove's root face c and root radius R as typed, mm; empty: ISO 9692-1's.
    pub root_face: String,
    pub root_radius: String,
    /// How wide a floating groove opens at the top, W, mm: what its other sizes give, or as typed,
    /// which sets its angle; with the sizes it was last worked out from.
    pub groove_width: String,
    pub width_from: String,
    /// The groove was read from the plates picked. The dialog fills it.
    pub groove_read: bool,
    /// The groove the plates of the last preview were read as (a butt weld), to see them read as another. The dialog
    /// fills it, and the next one.
    pub read_groove: Option<&'static str>,
    /// Both sides was turned on by that groove, cut from both faces, not chosen: it goes with it.
    pub both_by_groove: bool,
    /// The design's length unit when the panel opened, its name and its length in mm (item 18):
    /// the boxes show and send bare lengths in it, as weld.create reads them.
    pub unit: (String, f64),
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
            depths: Vec::new(),
            depth_may_change: false,
            root: 0,
            back_run_after: 0,
            root_gap: String::new(),
            add_fillet: false,
            focus_dimension: None,
            picks: Picks::default(),
            pick_roles: Vec::new(),
            pick_hovered: None,
            picks_lost: Vec::new(),
            joins: Vec::new(),
            joins_read: false,
            size_target_active: false,
            rows_along: None,
            rows_on_flat: true,
            size: SizeValues::default(),
            opening: SizeValues { l: "5".into(), e: "40".into(), ..SizeValues::default() },
            auto_size: None,
            size_by_leg: false,
            leg_per_throat: std::f64::consts::SQRT_2,
            other_leg_per_throat: std::f64::consts::SQRT_2,
            unequal_legs: false,
            side: 0,
            face: Face::Standard,
            face2: Face::Convex,
            blend_toes: false,
            // separate rows, as a surfacing job lays them (pg2 group 5, 12 Dec)
            surfacing_rows: true,
            smooth_edges: None,
            opening_row: "10.0".into(),
            sheet_picked: false,
            tangent_chain: false,
            span_count: String::new(),
            span_pitch: "40".into(),
            span_length: "10".into(),
            span_gap: "30".into(),
            // as ISO 2553:2019 writes them, n × l (e): the space between two lengths
            span_by_gap: 1,
            spans: false,
            extent: false,
            extent_start: "0".into(),
            extent_length: "100".into(),
            limits: Default::default(),
            path_length: None,
            path_closes: false,
            fit_when_told: false,
            no_path: false,
            path_run: None,
            path_course: Vec::new(),
            joint_paths: Vec::new(),
            section_runs: Vec::new(),
            sections: Vec::new(),
            section_picked: None,
            skipping: false,
            both_sides: false,
            other: None,
            editing_other: false,
            is_other: false,
            staggered: false,
            ends: 0,
            last_end: 0,
            sharp_mitre: false,
            corners: 0,
            fillet_corners: 0,
            corners_at: Vec::new(),
            preview_corners: Vec::new(),
            depth_opens: PARTIAL_DEPTH,
            no_hollow: None,
            no_corners: false,
            merge_crossing: true,
            different_halves: false,
            field_weld: false,
            three_sides: false,
            all_around: false,
            closed_run: false,
            round_gap: false,
            stake: false,
            stake_size: None,
            hole_shut: false,
            plug_hole: None,
            groove_depths: [None; 2],
            no_other_side: None,
            other_types: None,
            side_kept: None,
            no_way_around: false,
            other_inside: false,
            joint_unread: false,
            bead_unread: false,
            t_one_face: false,
            takes_fillet: None,
            level_only: false,
            sketch_points: false,
            process: "135".into(),
            process_search: String::new(),
            spot_look: 0,
            nugget_depth: "50".into(),
            fusion_depth: "50".into(),
            fusion_shape: 0,
            stack_sheets: None,
            nugget_unbuilt: false,
            seam_row: 0,
            seam_pitch: String::new(),
            seam_pitch_proposed: String::new(),
            row_unbuilt: false,
            spot_proposed: None,
            spot_held: None,
            spots_grouped: false,
            spot_row: None,
            spot_points: Vec::new(),
            symbol_look: Default::default(),
            design_tail_lines: false,
            design_look: Default::default(),
            symbol_colour: String::new(),
            symbol_font_search: String::new(),
            standard_bead: None,
            bead_colour: String::new(),
            plain_texture: false,
            passes_shown: false,
            passes_layout: String::new(),
            root_height: String::new(),
            root_insert: String::new(),
            root_insert_note: String::new(),
            pass_height: String::new(),
            passes_vertical: 0,
            passes_open: false,
            penetration_shown: false,
            advanced_open: false,
            tolerances: std::collections::BTreeMap::new(),
            tolerances_open: false,
            density: String::new(),
            overlap: String::new(),
            reference_plane: 0,
            notices: Vec::new(),
            built: std::sync::Arc::from([]),
            layers_matter: false,
            type_picker_open: false,
            tack_mode: 0,
            projection: Default::default(),
            stud_picked: false,
            stud_places: false,
            of_weld_on_part: false,
            mitre_joint: false,
            hollow_joint: false,
            symbol_open: false,
            by_hand: Default::default(),
            by_hand_drafts: Default::default(),
            by_hand_open: false,
            symbol_requested: std::sync::Arc::default(),
            quality: String::new(),
            position: String::new(),
            filler: String::new(),
            wps: String::new(),
            papers: Default::default(),
            tail_text: String::new(),
            joint_standard: String::new(),
            weld_code: String::new(),
            finishing: String::new(),
            preheat: String::new(),
            interpass: String::new(),
            pwht: String::new(),
            low_hydrogen: false,
            treatment_saved: None,
            data_open: false,
            ndt_note: String::new(),
            testing: Default::default(),
            ndt_methods: std::collections::BTreeMap::new(),
            made: Vec::new(),
            editing: false,
            will_create: Vec::new(),
            steps: Vec::new(),
            left_out: Vec::new(),
            floating: false,
            float_angle: String::new(),
            flip_up: false,
            sketch_chain: None,
            root_face: String::new(),
            root_radius: String::new(),
            groove_width: String::new(),
            width_from: String::new(),
            groove_read: false,
            read_groove: None,
            both_by_groove: false,
            unit: ("mm".into(), 1.0),
        }
    }
}

/// The colour of a box of picks in the panel and of its picks in the view: the joint's in the
/// selection colour, a second part's (a backing strip, a stud's plate) and Size up to's each in
/// a colour of its own (theme tokens, no new ones).
pub(crate) fn pick_colour(role: usize) -> egui::Color32 {
    crate::tool_form::pick_colour(pick_ink(role))
}

/// The view colour of a box's picks by its role: the first box's, the second's, any later one's.
pub(crate) fn pick_ink(role: usize) -> solidcraft_ui_intent::form::PickColour {
    use solidcraft_ui_intent::form::PickColour;
    match role {
        0 => PickColour::Selection,
        1 => PickColour::FirstAxis,
        _ => PickColour::ThirdAxis,
    }
}

impl WeldPanelState {
    /// The symbol says again what is built: nothing is set on it alone.
    pub fn clear_by_hand(&mut self) {
        self.by_hand = Default::default();
        self.by_hand_drafts.clear();
    }

    /// Whether Layers does something ([`Self::layers_matter`]), read from what the weld built now tells.
    pub fn layers_told(&mut self) {
        use solidcraft_engine::doc::weld_build::WeldNotice as Told;
        self.layers_matter = self.built.iter().any(|n| matches!(n, Told::PassLayout { .. } | Told::OtherSidePasses { .. } | Told::MoreSideBySide));
    }

    /// The list of picks (chips) the weld type shows.
    pub(crate) fn pick_list(&mut self) -> &mut Vec<String> {
        sections::picks(self)
    }

    /// A length box's text in mm: a bare number in the panel's unit, or numbers added or with
    /// their unit written (the view's drag arrows write one). None for anything else, a
    /// parameter's name too: the panel has no design to read it from.
    pub fn mm(&self, text: &str) -> Option<f64> {
        match crate::ui_kit::parse_number(text.trim()) {
            Some(v) => Some(v * self.unit.1),
            None => crate::prefs::parse_length_mm(text, 1.0 / self.unit.1),
        }
    }

    /// A length in mm as a box shows it: a bare number in the panel's unit, to a millionth of it.
    pub fn shown(&self, mm: f64) -> String {
        format!("{}", (mm / self.unit.1 * 1e6).round() / 1e6)
    }

    /// A box's text for a key read in mm whatever the design (the spans' `length_mm`,
    /// `pitch_mm`): a bare number gets the panel's unit written, numbers added go worked out;
    /// anything else goes as typed.
    pub fn sent(&self, text: &str) -> String {
        if self.unit.0 == "mm" {
            text.to_owned()
        } else if crate::ui_kit::parse_number(text).is_some() {
            format!("{} {}", text.trim(), self.unit.0)
        } else {
            self.mm(text).map_or_else(|| text.to_owned(), |mm| format!("{mm} mm"))
        }
    }

    /// The boxes of a weld type not shown before: a tack's own are empty until it is picked.
    fn opening_sizes(&self) -> SizeValues {
        SizeValues { l: String::new(), e: String::new(), ..self.opening.clone() }
    }

    /// The panel set to the design's unit `unit` (name, mm per unit) on a new weld: its starting
    /// lengths (mm) become round numbers of that unit, as other dialogs' defaults do.
    pub fn in_unit(&mut self, unit: (String, f64), round: impl Fn(&str) -> String) {
        if unit.0 == "mm" {
            return;
        }
        self.unit = unit;
        let s = &mut self.opening;
        for text in [
            &mut s.a,
            &mut s.h,
            &mut s.d,
            &mut s.t,
            &mut s.w,
            &mut s.l,
            &mut s.e,
            &mut self.span_pitch,
            &mut self.span_length,
            &mut self.span_gap,
            &mut self.extent_length,
            &mut self.opening_row,
        ] {
            if !text.trim().is_empty() {
                *text = round(text);
            }
        }
        // the leg of that throat: rounded on its own it was another weld (0.1 opened at 0.2, B5-U8)
        if let Some(a) = crate::ui_kit::parse_number(&self.opening.a) {
            self.opening.z = format!("{}", (a * std::f64::consts::SQRT_2 * 1e6).round() / 1e6);
        }
        self.size = self.opening_sizes();
        // the pitch from the round length and gap, which the panel shows (Gap is the default)
        if let (Some(length), Some(gap)) = (crate::ui_kit::parse_number(&self.span_length), crate::ui_kit::parse_number(&self.span_gap)) {
            self.span_pitch = format!("{}", ((length + gap) * 1e6).round() / 1e6);
        }
    }

    /// Why the other side alone is not built in the groove shown, a single one (W97).
    pub(crate) fn no_groove_behind(&self) -> Option<&'static str> {
        sections::cut_one_way(self).then_some(sections::CUT_ONE_WAY)
    }

    /// The groove's name in the document's list.
    pub fn groove_name(&self) -> &'static str {
        solidcraft_engine::doc::weld::ALL_GROOVES.get(self.groove).copied().unwrap_or("v")
    }

    /// A floating groove's depth: its plates' thickness (the one its empty box stands for where
    /// none is typed), or how deep a partial one goes. None while its box holds no number.
    pub fn float_depth(&self) -> Option<f64> {
        let (text, basic) = if self.partial_penetration {
            (&self.size.s, self.depth_opens)
        } else {
            (&self.size.t, solidcraft_engine::doc::weld_float::basic_depth(self.groove_name()))
        };
        if text.trim().is_empty() { Some(basic) } else { self.mm(text) }
    }

    /// A floating groove's preparation as typed (mm, the angle in degrees), an empty or unread
    /// box left out.
    pub fn groove_asked(&self) -> solidcraft_engine::doc::weld_float::GrooveAsked {
        solidcraft_engine::doc::weld_float::GrooveAsked {
            gap: self.mm(&self.root_gap),
            angle: crate::ui_kit::parse_number(&self.float_angle),
            root_face: self.mm(&self.root_face),
            radius: self.mm(&self.root_radius),
        }
    }

    /// A floating groove's dimensions, its empty boxes filled in; None for another weld, or a
    /// groove that cannot be cut so.
    pub fn groove_dims(&self) -> Option<solidcraft_engine::doc::weld_float::GrooveDims> {
        if !(self.floating && self.weld_type == WeldType::Butt) {
            return None;
        }
        solidcraft_engine::doc::weld_float::groove_dims(self.groove_name(), self.float_depth()?, &self.groove_asked()).ok()
    }

    pub fn where_kind(&self) -> WhereKind {
        if self.weld_type == WeldType::Tack && self.tack_mode == 2 { WhereKind::Point } else { self.weld_type.info().kind }
    }

    /// What holds the spots' size under the one proposed, while the size is the panel's own: a size
    /// typed is the user's.
    pub fn held_spot(&self) -> Option<solidcraft_engine::doc::weld_build::Held> {
        self.spot_held.filter(|_| self.weld_type == WeldType::Spot && self.spot_proposed.as_ref() == Some(&self.size.d))
    }

    /// Whether this is a spot or a seam that builds as a resistance weld (ultrasonic too).
    pub fn presses_sheets(&self) -> bool {
        sections::look::builds_as(self.weld_type, &self.process) == Some("ui.weld.builds_as.resistance")
    }

    /// What is said in the look's place where a resistance seam cannot show its nugget. English for now, as the row itself.
    pub fn nugget_told(&self) -> Option<&'static str> {
        (self.weld_type == WeldType::Seam && self.presses_sheets() && self.nugget_unbuilt).then_some(
            "Look: marks only here. A nugget is drawn between two sheets that are flat, or round with the seam straight along or square \
             round them. A seam a little askew has none: click its ends level.",
        )
    }

    /// Whether a seam's nugget can be drawn: a resistance seam's, between two sheets that take it.
    pub fn nugget_offered(&self) -> bool {
        self.weld_type == WeldType::Seam && self.presses_sheets() && !self.nugget_unbuilt
    }

    /// Whether a resistance seam can be laid as a row of spots: not into the edge of a web, nor all the way round two tubes.
    pub fn row_offered(&self) -> bool {
        self.weld_type == WeldType::Seam && self.presses_sheets() && !self.stake && !self.row_unbuilt
    }

    /// Whether the seam's look draws its nugget (B or C of the spot's).
    pub fn nugget_drawn(&self) -> bool {
        self.nugget_offered() && matches!(self.spot_look, 1 | 2)
    }

    /// Whether this is a spot or a seam that melts through its sheets, a stake weld too: its zone's shape is chosen.
    pub fn melts_sheets(&self) -> bool {
        matches!(sections::look::builds_as(self.weld_type, &self.process), Some("ui.weld.builds_as.fusion" | "ui.weld.builds_as.fusion_seam"))
    }

    /// Whether it has a depth into the last of its sheets (a stake weld's is its size `s`, into the web).
    pub fn fusion_depth_offered(&self) -> bool {
        self.melts_sheets() && !(self.weld_type == WeldType::Seam && self.stake)
    }

    /// That depth as the fraction the design keeps; None for a box that holds no percentage over 0 and at most 100.
    pub fn fusion_fraction(&self) -> Option<f64> {
        let text = self.fusion_depth.trim().trim_end_matches('%');
        if text.trim().is_empty() {
            return Some(solidcraft_engine::doc::weld_fusion::DEPTH);
        }
        crate::ui_kit::parse_number(text).map(|percent| percent / 100.0).filter(|f| *f > 0.0 && *f <= 1.0)
    }

    /// The nugget's depth as the fraction of each sheet the design keeps; None for a box that
    /// holds no percentage over 0 and under 100.
    pub fn nugget_fraction(&self) -> Option<f64> {
        let text = self.nugget_depth.trim().trim_end_matches('%');
        if text.trim().is_empty() {
            return Some(solidcraft_engine::doc::weld_seam::NUGGET_DEPTH);
        }
        crate::ui_kit::parse_number(text).map(|percent| percent / 100.0).filter(|f| *f > 0.0 && *f < 1.0)
    }

    /// The weld types built on the arrow side, the other side or both of a joint. The others are built where they are
    /// picked, on one side of the line at most.
    pub fn takes_sides(&self) -> bool {
        matches!(self.weld_type, WeldType::Fillet | WeldType::Butt | WeldType::Edge)
    }

    /// One intermittent length is asked for: there is no next one for a gap or a pitch to lead to. Not with the other
    /// side staggered, whose own lies half a pitch on, nor while the spacing cannot be read.
    pub fn one_length_asked(&self) -> bool {
        self.span_count.trim().parse() == Ok(1_u32) && self.span_pitch_value().is_some() && !(self.staggered && self.staggered_shown())
    }

    /// The weld types whose bead From/To cuts (6a), but for a weld along no path; a fillet closed round its joint too, laid
    /// from where its ring starts (#24180 W10).
    pub fn extent_built(&self) -> bool {
        !self.no_path && matches!(self.weld_type, WeldType::Fillet | WeldType::Butt | WeldType::Edge | WeldType::Seam)
    }

    /// The welds laid in intermittent lengths where asked: those From/To cuts, and a surfacing layer's
    /// separate rows (W89).
    pub fn spans_built(&self) -> bool {
        self.extent_built() || self.rows_separate()
    }

    /// The weld previewed fills a box corner's relief as if it were not cut ([`Self::no_path`]): its
    /// size, its depth and its ends are the relief's own, so none of those is asked for.
    pub fn fills_relief(&self) -> bool {
        self.no_path && matches!(self.weld_type, WeldType::Fillet | WeldType::Butt | WeldType::Edge)
    }

    /// The side All around took ([`Self::side_kept`]) back as it was, unless one was chosen since.
    pub fn side_back(&mut self) {
        if self.weld_type != WeldType::Fillet {
            return;
        }
        if let Some(kept) = self.side_kept.take()
            && self.side == 0
            && !self.both_sides
        {
            (self.side, self.both_sides) = kept;
            // (what was read with All around on: the next preview reads it again)
            self.no_other_side = None;
        }
    }

    /// Why a relief filled flush has no other side.
    pub fn fill_is_flush(&self) -> Option<&'static str> {
        // (one as deep as asked lies on the side clicked, or on the other: w611)
        (self.fills_relief() && !self.fills_to_a_depth() && !self.blend_toes && !curved(self.face))
            .then_some("No other side here: the weld fills the corner through the sheet, flush on both of its faces.")
    }

    /// Whether that weld fills the relief from one side as deep as asked: a butt weld with partial penetration.
    pub fn fills_to_a_depth(&self) -> bool {
        self.fills_relief() && self.weld_type == WeldType::Butt && self.partial_penetration
    }

    /// On a relief filled, the settings it has none of go back to none, so neither the weld saved nor
    /// its symbol says what is not there.
    pub fn keep_what_a_fill_has(&mut self) {
        if !self.fills_relief() {
            return;
        }
        (self.all_around, self.unequal_legs, self.different_halves) = (false, false, false);
        (self.ends, self.last_end) = (0, 0);
        for size in [&mut self.size.z1, &mut self.size.z2] {
            size.clear();
        }
        // (a butt weld goes as deep as asked there: w611)
        if self.weld_type != WeldType::Butt {
            self.partial_penetration = false;
            self.size.s.clear();
        }
        if self.weld_type == WeldType::Edge {
            self.size.w.clear();
        }
    }

    /// The weld types whose tacks or spots are numbered for Instances to skip, with no row of
    /// lengths (pg2-4).
    pub fn instances_built(&self) -> bool {
        matches!(self.weld_type, WeldType::Tack | WeldType::Spot)
    }

    /// The length `number` of a side's row as set on its own (6d), added with nothing set when it
    /// has no edit yet.
    pub fn section_mut(&mut self, other_side: bool, number: u32) -> &mut solidcraft_engine::doc::weld::WeldSection {
        let at = match self.sections.iter().position(|s| s.number == number && s.other_side == other_side) {
            Some(at) => at,
            None => {
                self.sections.push(solidcraft_engine::doc::weld::WeldSection { number, other_side, ..Default::default() });
                self.sections.len() - 1
            }
        };
        &mut self.sections[at]
    }

    /// How a corner not clicked turns: the Corners choice of the weld type shown.
    pub fn corner_default(&self) -> &'static str {
        if self.weld_type == WeldType::Edge {
            solidcraft_engine::doc::weld::CORNERS.get(self.corners).copied().unwrap_or("mitred")
        } else if self.fillet_corners == 1 {
            "mitred"
        } else {
            "wrapped"
        }
    }

    /// How a click turns a corner that turns `now` (pg2 W2): a fillet's swaps between mitred and
    /// wrapped, an edge weld's goes on through mitred, rounded (where it `rounds`) and wrapped.
    pub fn corner_next(&self, now: &str, rounds: bool) -> &'static str {
        let shapes = solidcraft_engine::doc::weld::CORNERS;
        if self.weld_type == WeldType::Edge && rounds {
            let k = shapes.iter().position(|c| *c == now).unwrap_or(0);
            shapes.get((k + 1) % shapes.len()).copied().unwrap_or("mitred")
        } else if now == "mitred" {
            "wrapped"
        } else {
            "mitred"
        }
    }

    /// A click on the corner at `at`, which turns `now`: it turns the next way from then on. A
    /// corner turned back to the Corners choice is no longer kept on its own, but for an edge weld's
    /// mitre: a very sharp corner is mitred only where it was clicked so.
    pub fn turn_corner(&mut self, at: [f64; 3], now: &str, rounds: bool) {
        let same = |c: &solidcraft_engine::doc::weld::CornerAt| {
            (0..3).all(|k| (c.at[k] - at[k]).abs() <= solidcraft_engine::doc::weld_build::CORNER_SAME_MM)
        };
        let next = self.corner_next(now, rounds);
        self.corners_at.retain(|c| !same(c));
        if next != self.corner_default() || (self.weld_type == WeldType::Edge && next == "mitred") {
            self.corners_at.push(solidcraft_engine::doc::weld::CornerAt { at, corners: next.to_owned() });
        }
    }

    /// "Wrap all corners": the clicked corners forgotten and the Corners choice set to wrapped.
    pub fn wrap_all_corners(&mut self) {
        self.corners_at.clear();
        if self.weld_type == WeldType::Edge {
            self.corners = 2;
        } else {
            self.fillet_corners = 0;
        }
    }

    /// Where the length `number` of a side's row stands on its run (6d), its own start and length
    /// where set: see [`SectionSpan`].
    pub fn section_span(&self, other_side: bool, number: u32) -> Option<SectionSpan> {
        let (run, row) = self.section_runs.iter().find(|(_, row)| row.first().is_some_and(|s| s.other_side == other_side))?;
        // the last one's room ends at the path's end (a row over corners: its whole length)
        let run_end = self.path_length.unwrap_or_else(|| (0..3).map(|k| (run[1][k] - run[0][k]).det_powi(2)).sum::<f64>().sqrt());
        // where along the row the joint of a length starts, and how long that joint is: it is measured
        // from there, as it is built and saved
        let paths = match self.joint_paths.as_slice() {
            [both] => Some(both),
            sides => sides.get(usize::from(other_side)),
        };
        let joint_of = |s: &solidcraft_engine::doc::weld_fillet::PlacedSection| {
            let (mut joint, mut from) = ([0.0, run_end], 0.0);
            for &length in paths.into_iter().flatten() {
                if from <= s.along[0] + 1e-6 {
                    joint = [from, length];
                }
                from += length;
            }
            joint
        };
        let placed = row.iter().find(|s| s.number == number)?;
        let joint = joint_of(placed);
        let mut spans: Vec<(u32, [f64; 2])> = row
            .iter()
            .filter(|s| joint_of(s)[0] == joint[0])
            .map(|s| {
                let edit = self.sections.iter().find(|e| e.number == s.number && e.other_side == other_side);
                let start = edit.and_then(|e| e.start).unwrap_or(s.along[0] - joint[0]);
                let length = edit.and_then(|e| e.length).unwrap_or(s.along[1] - s.along[0]);
                (s.number, [start, length])
            })
            .collect();
        spans.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
        let k = spans.iter().position(|(n, _)| *n == number)?;
        let [start, length] = spans[k].1;
        let low = k.checked_sub(1).map_or(0.0, |j| spans[j].1[0] + spans[j].1[1]);
        let high = spans.get(k + 1).map_or(joint[1], |(_, s)| s[0]);
        // (the run told is the first joint's; a later one's is read on from the length itself, straight)
        let run = if joint[0] > 0.0 {
            let ([from, to], [a, b]) = (placed.along.map(|along| along - joint[0]), placed.ends);
            [0.0, joint[1]].map(|at| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * (at - from) / (to - from)))
        } else {
            *run
        };
        Some(SectionSpan { run, start, length, room: [low, high], of: row.len() })
    }

    /// The Multiple passes section is offered: fillet and butt welds.
    pub fn passes_shown_for(&self) -> bool {
        matches!(self.weld_type, WeldType::Fillet | WeldType::Butt)
    }

    /// Whether the weld may have depths along its joint: a partial butt weld between plates.
    pub(crate) fn depths_shown(&self) -> bool {
        self.weld_type == WeldType::Butt && self.partial_penetration && !self.floating && !self.is_other
    }

    /// The text of the weld's depth `s`: its first one along the joint, where it has several.
    pub(crate) fn depth_text(&self) -> &String {
        self.depths.first().filter(|_| self.depths_shown()).map_or(&self.size.s, |[_, depth]| depth)
    }

    /// Whether Type, Size and Finish are the other side's own weld's now.
    pub fn edits_other(&self) -> bool {
        self.editing_other && self.both_sides && self.other.is_some()
    }

    /// The weld whose Type, Size and Finish are shown: this one, or the other side's own.
    pub fn side_edited(&self) -> &Self {
        self.other.as_deref().filter(|_| self.edits_other()).unwrap_or(self)
    }

    /// The other side's own weld with what it shares with this one as it is now (the unit, the joint
    /// as read, the process, the overlap, From/To): it was copied when it was made. What is its own
    /// stays, its intermittent lengths too.
    pub fn other_in_step(&mut self) {
        let Some(own) = self.other.take() else { return };
        let own = *own;
        self.other = Some(Box::new(Self {
            weld_type: own.weld_type,
            type_drafts: own.type_drafts,
            groove: own.groove,
            partial_penetration: own.partial_penetration,
            size: own.size,
            size_by_leg: own.size_by_leg,
            unequal_legs: own.unequal_legs,
            face: own.face,
            blend_toes: own.blend_toes,
            spans: own.spans,
            span_count: own.span_count,
            span_length: own.span_length,
            span_pitch: own.span_pitch,
            span_gap: own.span_gap,
            span_by_gap: own.span_by_gap,
            fit_when_told: own.fit_when_told,
            is_other: true,
            // (behind a leaning part the corner has another angle, W479)
            leg_per_throat: self.other_leg_per_throat,
            editing_other: false,
            both_sides: false,
            side: 0,
            different_halves: own.different_halves,
            face2: own.face2,
            advanced_open: false,
            ..self.clone()
        }));
    }

    /// The weld and, where the other side is built as a weld of its own, that one: each with its own
    /// intermittent lengths.
    fn sides(&self) -> impl Iterator<Item = &Self> {
        let both = self.both_sides && matches!(self.weld_type, WeldType::Fillet | WeldType::Butt | WeldType::Edge);
        std::iter::once(self).chain(self.other.as_deref().filter(|_| both))
    }

    /// The treatment as its boxes have it; none where nothing is asked for.
    pub(crate) fn treatment(&self) -> Option<solidcraft_engine::doc::weld::WeldTreatment> {
        let line = |text: &str, saved: Option<&str>| {
            if saved == Some(text) {
                return Some(text.to_owned());
            }
            Some(text.trim().to_owned()).filter(|text| !text.is_empty())
        };
        let saved = self.treatment_saved.as_ref();
        let asked = solidcraft_engine::doc::weld::WeldTreatment {
            preheat: line(&self.preheat, saved.and_then(|t| t.preheat.as_deref())),
            interpass: line(&self.interpass, saved.and_then(|t| t.interpass.as_deref())),
            pwht: line(&self.pwht, saved.and_then(|t| t.pwht.as_deref())),
            low_hydrogen: self.low_hydrogen,
        };
        (asked != Default::default()).then_some(asked)
    }

    /// Whether a weld by `process` has a consumable, to be low in hydrogen: one by resistance or under pressure has
    /// none (ISO 4063, groups 2 and 4).
    pub(crate) fn has_consumable(process: &str) -> bool {
        !process.starts_with(['2', '4'])
    }

    /// The boxes filled from a saved weld.
    pub(crate) fn set_treatment(&mut self, saved: Option<&solidcraft_engine::doc::weld::WeldTreatment>) {
        self.treatment_saved = saved.cloned();
        let saved = saved.cloned().unwrap_or_default();
        self.preheat = saved.preheat.unwrap_or_default();
        self.interpass = saved.interpass.unwrap_or_default();
        self.pwht = saved.pwht.unwrap_or_default();
        self.low_hydrogen = saved.low_hydrogen;
    }

    /// The own tolerance values that mean something on the weld shown, each with the type and the groove of the side
    /// judged by it (W645): a face's by the face it has; none where no parts stand to each other (a sketch, a relief
    /// filled), where the plates meet at an angle, or a stud's own fit where no stud is picked.
    pub fn tolerances_asked(&self) -> Vec<(solidcraft_engine::doc::weld_tolerance::Deviation, &'static str, &'static str)> {
        use solidcraft_engine::doc::weld_tolerance::Deviation as D;
        if self.floating || self.fills_relief() {
            return Vec::new();
        }
        let side_of = |deviation: D| {
            self.sides().find_map(|side| {
                let (kind, groove) = (side.weld_type.info().label.strip_prefix("ui.weld.type.")?, side.groove_name());
                let has = |face: Face| side.face == face || (side.different_halves && side.face2 == face);
                let means = match deviation {
                    D::Convexity => has(Face::Convex),
                    D::Concavity => has(Face::Concave),
                    D::Tilt | D::Misalignment if side.weld_type == WeldType::Butt => !self.mitre_joint && !self.t_one_face,
                    D::Gap | D::Overlap | D::Tilt if side.weld_type == WeldType::Stud => self.stud_picked,
                    _ => true,
                };
                (means && D::judged(kind, groove).contains(&deviation)).then_some((deviation, kind, groove))
            })
        };
        D::ALL.into_iter().filter_map(side_of).collect()
    }

    /// The own tolerance values weld.create gets: what is typed in the boxes shown, and what is kept of the others that
    /// can be read (a text left in a box no longer shown must not stop OK).
    pub fn tolerances_sent(&self) -> std::collections::BTreeMap<&String, &String> {
        let asked = self.tolerances_asked();
        let shown = |key: &str| asked.iter().any(|(deviation, ..)| deviation.key() == key);
        let kept = |text: &str| self.mm(text).is_some_and(|v| v >= 0.0);
        self.tolerances.iter().filter(|(key, text)| !text.trim().is_empty() && (shown(key) || kept(text))).collect()
    }

    /// Whether a side is laid in intermittent lengths: the other one by its own weld's, where that is
    /// a type that has them, else both by the weld's.
    pub fn in_rows(&self, other: bool) -> bool {
        let side = self.sides().skip(1).find(|own| other && own.extent_built()).unwrap_or(self);
        side.spans && side.spans_built()
    }

    /// Whether the lengths typed for a side leave no gap between them.
    pub fn no_gap_left(&self) -> bool {
        self.sides().any(|side| side.spans_problem().is_some())
    }

    /// Staggered is offered: intermittent lengths on both sides (6b), the same weld on each, of a fillet, an edge
    /// weld or a butt weld in a groove open to both sides (w691).
    pub fn staggered_shown(&self) -> bool {
        // (a groove cut from one side has only a run on its root behind it; a mitre's seam that closes is one bead)
        let open = || {
            let shape = self.groove_name();
            (matches!(shape, "square" | "x" | "k" | "uu" | "jj") || solidcraft_engine::doc::weld::FLARE_GROOVES.contains(&shape))
                && !self.t_one_face
                && !(self.mitre_joint && self.path_closes)
        };
        let laid = match self.weld_type {
            WeldType::Fillet | WeldType::Edge => true,
            WeldType::Butt => open(),
            _ => false,
        };
        self.spans && self.both_sides && self.other.is_none() && laid && self.extent_built()
    }

    /// Where From/To starts on the path, mm; 0 with no From/To, or while its box holds no number.
    fn extent_from(&self) -> f64 {
        if self.extent { self.mm(&self.extent_start).filter(|v| *v > 0.0).unwrap_or(0.0) } else { 0.0 }
    }

    /// How much of its path, `path` mm long, the weld covers: all of it, or its From/To.
    pub fn covered_length(&self, path: f64) -> f64 {
        let length = self.mm(&self.extent_length).filter(|v| self.extent && *v > 0.0);
        length.map_or(path, |l| l.min(path - self.extent_from()).max(path.min(0.1)))
    }

    /// Cover `length` mm of the path, `path` mm long, from where the weld starts now: the From/To
    /// moves toward the path's start where it would run past its end, and the whole path is none.
    pub fn cover_length(&mut self, path: f64, length: f64) {
        let from = self.extent_from().min((path - length).max(0.0));
        // (an open From/To stays open at the whole path: its boxes do not come and go)
        self.extent |= length < path - 1e-9;
        if self.extent {
            (self.extent_start, self.extent_length) = (self.shown(from), self.shown(length));
        }
    }

    /// The preview's path is `path` mm long. A From/To still as ticking it filled it in, 0 and the
    /// whole path, covers all of a path that has another length now: ticked before the edges a
    /// Tangent Chain brought were built, it kept the first edge's length (B9-U3).
    pub fn path_told(&mut self, path: Option<f64>) {
        let whole = |old: f64| self.extent && self.extent_from() <= 0.0 && self.extent_length == self.shown(old);
        // (between limits the preview's own numbers are filled in: `limits_told`)
        let follows = !self.limits.any() && self.path_length.is_some_and(whole);
        self.path_length = path;
        if let Some(path) = path.filter(|_| follows) {
            self.cover_length(path, path);
        }
    }

    /// The spacing chosen the other way (pitch or gap): the same lengths, its box filled in to say
    /// so, as far as the boxes hold numbers.
    pub fn respaced(&mut self) {
        let number = crate::ui_kit::parse_number;
        let text = |v: f64| format!("{}", (v * 1e6).round() / 1e6);
        let Some(length) = number(&self.span_length) else { return };
        if self.span_by_gap == 1 {
            if let Some(gap) = number(&self.span_pitch).map(|pitch| pitch - length).filter(|gap| *gap > 0.0) {
                self.span_gap = text(gap);
            }
        } else if let Some(gap) = number(&self.span_gap) {
            self.span_pitch = text(length + gap);
        }
    }

    /// Why the intermittent lengths typed leave no gap between them, in words; none where they do,
    /// or a box holds no number.
    pub fn spans_problem(&self) -> Option<String> {
        if !(self.spans && self.spans_built()) || self.span_count.trim() == "1" {
            return None;
        }
        let length = self.mm(&self.span_length)?;
        if self.span_pitch_value()? > length {
            return None;
        }
        Some(if self.span_by_gap == 1 {
            "The gap between two lengths must be more than 0.".to_owned()
        } else {
            format!(
                "A pitch is from centre to centre: make it more than the weld length ({} {}), or choose Gap and type the space between them.",
                self.shown(length),
                self.unit.0
            )
        })
    }

    /// The intermittent lengths' pitch as saved (an expression): typed, or the length plus the
    /// gap (6b), each bare number with the panel's unit written, as `pitch_mm` reads it.
    pub fn span_pitch_text(&self) -> String {
        if self.span_by_gap == 1 {
            format!("({}) + ({})", self.sent(self.span_length.trim()), self.sent(self.span_gap.trim()))
        } else {
            self.sent(&self.span_pitch)
        }
    }

    /// The intermittent lengths' pitch in mm, where the boxes hold numbers.
    pub fn span_pitch_value(&self) -> Option<f64> {
        if self.span_by_gap == 1 { Some(self.mm(&self.span_length)? + self.mm(&self.span_gap)?) } else { self.mm(&self.span_pitch) }
    }

    /// How much of the path the intermittent lengths have (mm): all of it, or its From/To.
    fn spans_room(&self) -> Option<f64> {
        let path = self.path_length?;
        if !self.extent {
            return Some(path);
        }
        let start = if self.extent_start.trim().is_empty() { 0.0 } else { self.mm(&self.extent_start)? };
        Some(self.mm(&self.extent_length)?.min(path - start))
    }

    /// The count typed, two or more, with the length of each and the pitches its row takes: one
    /// fewer than the count, and half of one more where the other side is staggered.
    fn spans_counted(&self) -> Option<(u32, f64, f64)> {
        let count: u32 = self.span_count.trim().parse().ok().filter(|n| *n >= 2)?;
        let length = self.mm(&self.span_length).filter(|l| *l > 0.0)?;
        let half = if self.staggered && self.staggered_shown() { 0.5 } else { 0.0 };
        Some((count, length, f64::from(count - 1) + half))
    }

    /// Fit the gap to a count typed before a preview had told the path's length, once one has
    /// (B11-U7). A count no one typed here, a saved weld's, keeps its gap.
    pub fn fit_typed_count(&mut self) {
        if self.fit_when_told && self.path_length.is_some() {
            self.fit_spans();
        }
    }

    /// The widest pitch at which `count` lengths of `length`, `pitches` pitches from the first one's
    /// start to the last one's, fit in `room` (mm). Round a closed path the last one keeps its gap from
    /// the first too, as the builder lays them: N lengths take N pitches there (B27-10).
    fn widest_pitch(&self, count: u32, length: f64, pitches: f64, room: f64) -> f64 {
        let open = (room - length) / pitches;
        self.path_length.filter(|_| self.path_closes).map_or(open, |path| open.min(path / f64::from(count)))
    }

    /// No count is typed and the preview has not told the path the lengths are counted along.
    pub fn path_awaited(&self) -> bool {
        self.path_length.is_none() && self.sides().any(|side| side.spans && side.spans_built() && side.span_count.trim().is_empty())
    }

    /// Why there is no count of intermittent lengths where none is typed, in words; none where there
    /// is one.
    pub fn count_unknown(&self) -> Option<&'static str> {
        let unknown = |side: &Self| side.spans && side.spans_built() && side.span_count.trim().is_empty() && side.span_count_value().is_none();
        if !self.sides().any(unknown) {
            return None;
        }
        Some(if self.path_awaited() {
            "The intermittent lengths are counted along the weld's path, which is not known: pick the joint, or type a count."
        } else {
            "The intermittent lengths are counted from their length, their spacing and From/To: type each as a number, or type a count."
        })
    }

    /// Make the gap between the intermittent lengths small enough for the count typed, where it is
    /// too wide for the path: as many are built as are asked for.
    pub fn fit_spans(&mut self) {
        self.fit_when_told = self.path_length.is_none();
        let (Some((count, length, pitches)), Some(room), Some(pitch)) = (self.spans_counted(), self.spans_room(), self.span_pitch_value()) else {
            return;
        };
        // (down to a micrometre, so the last one never runs past the end)
        let widest = (self.widest_pitch(count, length, pitches, room) * 1e3).floor() / 1e3;
        if pitch <= widest || widest <= length {
            return;
        }
        (self.span_pitch, self.span_gap) = (self.shown(widest), self.shown(widest - length));
    }

    /// That fewer intermittent lengths are built than the count typed, in words, and what would
    /// build them all; none where they all fit.
    pub fn spans_short(&self) -> Option<String> {
        let ((count, length, pitches), room, pitch) = (self.spans_counted()?, self.spans_room()?, self.span_pitch_value()?);
        let widest = self.widest_pitch(count, length, pitches, room);
        if !self.spans || pitch <= length || (pitch - widest) * pitches <= 1e-6 {
            return None;
        }
        let widest = widest - length;
        // in the panel's unit, to a tenth of a millimetre or a thousandth of an inch
        let unit = &self.unit.0;
        let places = if self.unit.1 > 1.0 { 1000.0 } else { 10.0 };
        let at = |mm: f64| format!("{}", (mm / self.unit.1 * places).round() / places);
        Some(if widest > 0.0 {
            let (what, most) = if self.span_by_gap == 1 { ("gap", widest) } else { ("pitch", widest + length) };
            format!("{count} do not fit in {} {unit}: the {what} can be at most {} {unit}.", at(room), at(most))
        } else {
            format!("{count} lengths of {} {unit} do not fit in {} {unit}.", self.shown(length), at(room))
        })
    }

    /// How many intermittent lengths: the count typed, else as many whole ones as fit along the
    /// path (within From/To), as long as the preview has told the path's length (6b).
    pub fn span_count_value(&self) -> Option<u32> {
        if !self.span_count.trim().is_empty() {
            return self.span_count.trim().parse().ok();
        }
        let (length, pitch, room) = (self.mm(&self.span_length)?, self.span_pitch_value()?, self.spans_room()?);
        if !(length > 0.0 && pitch > 0.0 && room.is_finite()) {
            return None;
        }
        // a length ending within a hair of the path's end fits
        let more = ((room - length) / pitch + 1e-9).floor().clamp(0.0, 9999.0);
        // (round a closed path no more than it has pitches)
        let round = self.path_length.filter(|_| self.path_closes).map(|path| (path / pitch + 1e-9).floor().clamp(1.0, 10000.0) as u32);
        Some(round.unwrap_or(u32::MAX).min(more as u32 + 1))
    }

    /// A fillet sized by two legs: chosen in the panel, or a leg has a value (a saved weld's).
    pub fn legs_unequal(&self) -> bool {
        self.weld_type == WeldType::Fillet && (self.unequal_legs || !self.size.z1.trim().is_empty() || !self.size.z2.trim().is_empty())
    }

    /// How a smooth surfacing layer's edges are built, a place in `LAYER_EDGES`: as chosen, else square on a sketch and
    /// rounded on a part.
    pub fn smooth_edges_built(&self) -> usize {
        self.smooth_edges.unwrap_or(if self.floating { 0 } else { 2 })
    }

    /// A surfacing layer laid as separate rows (else one smooth layer).
    pub fn rows_separate(&self) -> bool {
        self.weld_type == WeldType::Surfacing && self.surfacing_rows
    }

    /// Whether the angle can be read from a plane or a direction (`angle_from`): a floating fillet's, or a floating
    /// groove's that has one.
    pub fn angle_from_offered(&self) -> bool {
        self.floating
            && match self.weld_type {
                WeldType::Fillet => true,
                WeldType::Butt => self.groove_dims().is_none_or(|dims| dims.angle.is_some()),
                _ => false,
            }
    }

    /// What can lie in the root of the weld as it is set, as weld.create allows it: a spacer in a groove welded from both
    /// sides, a consumable insert in one welded through from one side with no backing and no root height asked (ISO
    /// 2553:2019 Table 3 No. 8 and 9).
    pub fn root_insert_offered(&self) -> Option<&'static str> {
        if self.weld_type != WeldType::Butt || self.is_other {
            return None;
        }
        // (on a sketch a double groove is welded on both faces)
        if self.both_sides || (self.floating && matches!(self.groove_name(), "x" | "k" | "uu" | "jj")) {
            return Some("spacer");
        }
        let bare = self.root == 0 || (self.root == 1 && self.root_height.trim().is_empty());
        (bare && !self.partial_penetration).then_some("consumable")
    }

    /// What lies in the root: what is asked, where the weld can have it.
    pub fn root_insert(&self) -> Option<&'static str> {
        self.root_insert_offered().filter(|offered| self.root_insert == *offered)
    }

    /// Whether the bead takes blended toes: a fillet's, a groove weld's, and an edge weld's on a mitre,
    /// which is the groove weld's bead there (AlexanderMech, 19 Dec).
    pub fn blends(&self) -> bool {
        matches!(self.weld_type, WeldType::Fillet | WeldType::Butt) || (self.weld_type == WeldType::Edge && self.mitre_joint)
    }

    /// Whether the weld is a groove weld with a fillet on top.
    pub fn fillet_on_top(&self) -> bool {
        self.weld_type == WeldType::Butt && self.add_fillet && !self.floating && self.takes_fillet != Some(false)
    }

    /// The sizes the Size section has a box for as the weld is set now, by letter, in the order
    /// they are listed. The sketch dimensions exactly these.
    pub fn size_letters(&self) -> Vec<&'static str> {
        let curved = curved(self.face);
        let mut letters = Vec::new();
        if self.fills_relief() {
            if curved {
                letters.push("h");
            }
            if self.blend_toes {
                letters.push("o");
            }
            if self.fills_to_a_depth() {
                letters.push("s");
            }
            return letters;
        }
        match self.weld_type {
            WeldType::Fillet => {
                if self.legs_unequal() {
                    letters.extend(["z1", "z2"]);
                } else {
                    letters.push(if self.size_by_leg { "z" } else { "a" });
                }
                // a face set on each half has its heights under Advanced
                if curved && !self.different_halves {
                    letters.push("h");
                }
                if self.blend_toes {
                    letters.push("o");
                }
            }
            WeldType::Butt => {
                if curved || self.blend_toes {
                    letters.push("h");
                }
                // a touching mitre's toes stand w apart (B18)
                if self.mitre_joint && (curved || self.blend_toes) {
                    letters.push("w");
                }
                if self.blend_toes {
                    letters.push("o");
                }
                if self.partial_penetration {
                    // (with depths along the joint each has a box of its own)
                    if !self.depths_shown() || self.depths.is_empty() {
                        letters.push("s");
                    }
                } else if self.floating {
                    // a floating groove has no plates: their thickness is its depth
                    letters.push("t");
                }
                if self.fillet_on_top() {
                    letters.push(if self.size_by_leg { "z" } else { "a" });
                }
            }
            WeldType::Spot | WeldType::Stud => {
                // a stud picked by its own part has that part's size
                if self.weld_type == WeldType::Spot || !self.stud_picked || self.stud_places {
                    letters.push("d");
                }
            }
            // a plug's width comes from its hole; only a curved face has a size to give
            WeldType::Plug => {
                if curved {
                    letters.push("h");
                }
                // the depth of filling of a hole not filled full
                if self.partial_penetration {
                    letters.push("s");
                }
            }
            WeldType::Surfacing => {
                letters.extend(["t", "n"]);
                if self.rows_separate() {
                    letters.extend(["w", "o"]);
                }
            }
            WeldType::Tack => {
                letters.push("l");
                match self.tack_mode {
                    0 => letters.push("e"),
                    1 => letters.push("n"),
                    _ => {}
                }
            }
            // (the parts give its area)
            WeldType::Interface => {}
            // an edge weld's width: empty, each plate edge melted at most 2 mm (EDGE_MELT)
            WeldType::Edge => {
                letters.push("w");
                let blended = self.blend_toes && self.blends();
                if curved || blended {
                    letters.push("h");
                }
                if blended {
                    letters.push("o");
                }
                // the thickness of its weld metal: the number on its symbol (ISO 2553:2019 5.10)
                letters.push("s");
            }
            WeldType::Seam => {
                letters.push("w");
                // a stake weld's depth into the web
                if self.stake {
                    letters.push("s");
                }
            }
        }
        letters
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
    /// Whether the second half's height, while none is typed, is one typed for the first half: in
    /// the panel's unit, where [`HALF_HEIGHT`] is mm.
    pub fn second_follows_first(&self) -> bool {
        curved(self.face) && !self.size.h1.trim().is_empty()
    }
    /// The second half's height before one is typed: the first half's where that half has a
    /// height (not flat), else [`HALF_HEIGHT`], so a flat first half's leftover draft is not
    /// carried over.
    pub fn second_height_default(&self) -> &str {
        if curved(self.face) { self.first_height() } else { HALF_HEIGHT }
    }
    pub fn pick_type(&mut self, weld_type: WeldType) {
        if self.weld_type == weld_type {
            return;
        }
        self.type_drafts.push(WeldTypeDraft {
            kind: self.weld_type,
            size: std::mem::take(&mut self.size),
            face: self.face,
            blend_toes: std::mem::take(&mut self.blend_toes),
            process: std::mem::take(&mut self.process),
            overlap: std::mem::take(&mut self.overlap),
            spot_look: std::mem::take(&mut self.spot_look),
            tolerances: std::mem::take(&mut self.tolerances),
        });
        // tacks and spots are numbered on their own, not as a row's lengths: no skip carries
        // over to or from them (pg2-4); nor to a layer's rows, whose lengths are not set one by one
        if self.instances_built() || matches!(weld_type, WeldType::Tack | WeldType::Spot | WeldType::Surfacing) {
            self.sections.clear();
            self.skipping = false;
        }
        self.weld_type = weld_type;
        // (set for the sign of the type before)
        self.clear_by_hand();
        self.focus_dimension = None;
        self.process_search.clear();
        if let Some(i) = self.type_drafts.iter().position(|draft| draft.kind == weld_type) {
            let draft = self.type_drafts.swap_remove(i);
            self.size = draft.size;
            self.face = draft.face;
            self.blend_toes = draft.blend_toes;
            self.process = draft.process;
            self.overlap = draft.overlap;
            self.spot_look = draft.spot_look;
            self.tolerances = draft.tolerances;
            return;
        }
        self.size = self.opening_sizes();
        // An edge weld's width is asked only when typed: left empty, the cap spans the stack.
        if weld_type == WeldType::Edge {
            self.size.w.clear();
        }
        // one layer, in rows of their own width (the 4 and the width the sizes open with are a tack
        // count's and a seam's: a click laid 8 mm of build-up, B27-U10)
        if weld_type == WeldType::Surfacing {
            self.size.n = "1".into();
            self.size.w = self.opening_row.clone();
        }
        // A floating groove's plates: empty, their box stands for what its shape is made for; the
        // 3 mm the sizes open with is a layer's.
        if weld_type == WeldType::Butt {
            self.size.t.clear();
        }
        if weld_type == WeldType::Tack {
            (self.size.l, self.size.e) = (self.opening.l.clone(), self.opening.e.clone());
        }
        // "Standard" (no surface finish given) is every type's default (30 Nov, weld playground);
        // an edge weld's is flat, flush with the plates (7 Dec).
        self.face = if weld_type == WeldType::Edge { Face::Flat } else { Face::Standard };
        self.process = match weld_type {
            WeldType::Edge => "141",
            WeldType::Spot => "21",
            WeldType::Seam => "22",
            WeldType::Stud => "78",
            WeldType::Interface => "42",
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
    /// Tangent Chain ticked or unticked, for the sketch curves picked.
    SketchChain(bool),
    UseFit(usize),
    PickAgain(usize),
    InspectNotice(usize),
    WeldStretch(usize, usize),
    /// The fillet's size measured up to the last pick; of surfacing rows, the box for the edge they run along.
    SizeUpTo,
    /// The edge the surfacing rows run along taken out again.
    RowsAlongOff,
    /// Every lone point of the sketch a point was picked from, as places of their own.
    AllSketchPoints,
    /// A weld of the "Welds made" list (its id) opened in the panel to be edited.
    EditMade(u64),
    /// The weld's 3D symbol back to its default place, as dragging left it (W17).
    SymbolPlaceReset,
    /// The symbol's look made the design's, for every weld without its own (`symbol::look_for_all`).
    SymbolLookAll,
    /// A row of the "Will create" list (its place) shown in the panel to be edited (#24180 W7).
    EditRow(usize),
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
    sections::fields(host, state, true)
}

/// Bounded tool card, 344 points wide in the standard app metrics.
pub fn show(ui: &mut Ui, state: &mut WeldPanelState, tokens: &Tokens) -> WeldPanelEvent {
    sections::show_measured(ui, state, tokens).0
}

/// Height and renderer of the welding symbol shown by the feature panel's fixed diagram slot.
/// The weld symbol's editor, a window of its own next to the panel: open after a click on the
/// pinned symbol, until it is closed. Gives what the user did in it. `found`: what the preview
/// found the parts cannot build, said in the editor's corner.
pub(crate) fn symbol_window(ctx: &egui::Context, state: &mut WeldPanelState, found: &[String]) -> WeldPanelEvent {
    if state.symbol_requested.swap(false, std::sync::atomic::Ordering::Relaxed) {
        state.symbol_open = true;
    }
    if !state.symbol_open {
        return WeldPanelEvent::None;
    }
    sections::symbol_window(ctx, state, found)
}

pub(crate) fn diagram_height(t: &Tokens) -> f32 {
    sections::chrome::symbol_band_height(t)
}

/// The pinned symbol. A click on it opens the panel's Symbol section on the next pass (this
/// drawing only reads the panel). True when its Reset position button was clicked (W17).
pub(crate) fn diagram(ui: &mut Ui, state: &WeldPanelState, t: &Tokens) -> bool {
    let (open, reset) = sections::chrome::symbol_band(ui, diagram_height(t), state, t, &mut Measurements::default());
    if open {
        state.symbol_requested.store(true, std::sync::atomic::Ordering::Relaxed);
        ui.ctx().request_repaint();
    }
    reset
}
