//! A drawing's views (W17a, #4816): each a view of one of the drawing's designs, on one of its
//! sheets. A **base view** draws a source from a direction ([`ViewDirection`]). A **projected
//! view** sits on one side of its parent and looks from that side, or from the side away from it
//! in first angle ([`Drawing::projection`], [`projected_basis`]); lined up with its parent, it saves
//! only its place along the free axis, as the other comes from the parent ([`Drawing::view_centre`]).
//! A **section view** (#13046) is cut along a [`CuttingLine`] drawn in its parent's plane, and looks
//! the line's arrows' way ([`CuttingLine::basis`]); it is always placed at a point, and named by its
//! letter. The views lined up with a view go where it goes: across its sheet
//! ([`Drawing::move_view`]), or beside it on another ([`Drawing::places_beside`]).
//!
//! A **pictorial view** sits on one of its parent's four diagonals ([`Diagonal`]) and looks at it
//! from that corner, or from the opposite one in first angle: isometric, dimetric or at three scales
//! of its own ([`Axonometry`], [`pictorial_basis`]). It is placed at a point, never lined up. Where a view made from a parent sits by it, of the eight, is a
//! [`Beside`], and [`Beside::of_offset`] says which a point that far from the parent's centre gives.
//! An **auxiliary view** is folded from its parent toward a side of its own, `toward`, a direction
//! on the parent's paper, so it looks square to an edge or a face the parent shows as a line, or
//! from the side away in first angle ([`auxiliary_basis`]); it is placed at a point, never lined up.
//! Only the side is saved, never the edge or face it was made for: it is a direction on paper.
//!
//! What a view sets itself is in [`ViewOverrides`]: each setting it leaves out follows its parent,
//! then the default, and [`Drawing::resolve_view`] is that one rule for every reader. A projected
//! view's source and basis come from its chain of parents, so neither is saved. Which occurrences it
//! draws is such a setting too, and the paths aren't checked against the design: deleting an
//! occurrence must never refuse the file, so what is left to draw is the reader's to say.
//!
//! The rules, beside the record's: a view is on one of the drawing's sheets; a base view draws one
//! of its sources, has a scale or its sheet does, and looks from a direction that makes a view; every
//! parent is a view of the drawing, no chain of parents loops, and a chain is at most
//! [`MAX_VIEW_DEPTH`] views; no view is made from a pictorial or flat pattern view yet
//! ([`Drawing::can_project_from`]); a pictorial or auxiliary view is placed at a point; an
//! auxiliary view's side is a direction of about unit length; a view
//! lined up with its parent is on the parent's sheet; a section view is placed at a point, and its
//! cutting line keeps [`CuttingLine::new`]'s rules; a view's place is on paper
//! ([`is_paper_coordinate`]); a view's occurrence paths keep [`check_occurrence_paths`], and its hidden
//! bodies [`check_hidden_bodies`]; a view's turn is 0 up to 360 degrees in steps of 0.01° ([`kept_turn`]), a
//! turned view is placed at a point, no view lines up with a turned view, and no section or auxiliary view
//! is made from one yet; at most [`MAX_VIEWS`] views, listed by id ([`Drawing::add_views`]).

use cad_geom::det::DetMath;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::Arc;

use cad_values::{Plane, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::PlaneGeom;
use solidcraft_geom::cell::{PaperText, Projection, check_label};
use solidcraft_geom::drawing_break::{Band, BreakMap, MAX_BREAKS};
use solidcraft_geom::drawing_detail::Boundary;
use solidcraft_geom::drawing_sheet::view_letter;
use solidcraft_geom::drawing_view::{NamedView, ProjectedSide, Scale, is_paper_coordinate, projected_basis};
use solidcraft_geom::paper::MAX_SIDE_MM;
use solidcraft_geom::paper::line::{LineGroup, LineWeights, Pens};
use solidcraft_render::VisualStyle;

use super::cutting_line::{CuttingLine, PARALLEL, SectionKind};
use super::dimension::{DimensionKind, ModelEdge, TextPlace, check_edge};
use super::fold::{Axonometry, auxiliary_basis, looking_basis, pictorial_basis};
use super::gdt::{AxisPick, Controls};
use super::{Drawing, add_by_id, in_id_order, require};
use crate::drawing_view::{
    Exploded, HiddenBodies, HiddenBody, MAX_JOINT_VALUES, MAX_OVERLAYS, MAX_POSE_JOINTS, MAX_POSE_VALUE, MAX_REFERENCE_SHOWN_PERCENT,
    OccurrencePaths, Pose, Shows, TangentEdges, ViewConfiguration, ViewDirection, ViewOverrides, ViewSettings,
};
use crate::{DocError, MAX_PLACEMENT_DEPTH, Result, ids};

/// The most views a drawing may have.
pub const MAX_VIEWS: usize = 4096;
/// The most views in a chain, from a base view down through the views projected from it.
pub const MAX_VIEW_DEPTH: usize = 32;
/// The most edge references excluded from automatic centre marks on one view.
pub const MAX_MARK_EXCLUSIONS: usize = 10_000;
/// Occurrence paths a view's `occurrences` or `hide` may hold, each.
pub const MAX_PATHS: usize = 1_000;
/// Ids a view's `occurrences` and `hide` may hold in all.
pub const MAX_PATH_IDS: usize = 4_096;
/// Characters a body name in a view's `hide_bodies` may hold, as a body's own name does.
pub const MAX_BODY_NAME: usize = 128;

/// One view of a drawing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    #[serde(with = "crate::ids")]
    pub id: u64,
    /// The sheet it is on.
    #[serde(with = "crate::ids")]
    pub sheet: u64,
    pub kind: ViewKind,
    /// Where its centre sits on its sheet.
    pub place: ViewPlace,
    /// What it sets itself; each setting left out follows its parent, then the default.
    #[serde(default, skip_serializing_if = "ViewOverrides::is_empty")]
    pub settings: ViewOverrides,
    /// How far its boundary grows from the model's box towards the box that also holds its reference
    /// parts, each side on its own: 0 to [`MAX_REFERENCE_SHOWN_PERCENT`], each view its own.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub reference_shown_percent: f64,
    /// An opt-in rule for automatic centre marks, with persistent exclusions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub centre_marks: Option<AutoMarks>,
    /// Its label (#13044), from when it is first placed apart from its projection place
    /// ([`Drawing::give_letter`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<ViewLabel>,
    /// How far it is turned on its sheet about its centre, in degrees anticlockwise, 0 up to 360
    /// ([`kept_turn`], #13044): its picture and what is placed on it turn, the way it looks doesn't, and
    /// the views made from it don't ([`ResolvedView::drawn`]). Its notes and balloons keep their places
    /// as paper offsets from its centre, so an edit of its turn turns those offsets with it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: f64,
    /// Its own presentation breaks, never inherited by a view projected from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breaks: Option<ViewBreaks>,
    /// What the person named it (#24734): one line of at most [`MAX_VIEW_NAME_BYTES`], shown
    /// wherever the app names the view, in place of the name it would get. Empty: none. A label it
    /// shows prints it as its name line, unless the label has a name line of its own
    /// ([`ViewLabel::name`]); a view with no label prints it nowhere.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

/// Parallel breaks owned by one view. Coordinates are absolute model millimetres on its
/// unbroken, unturned view plane, before scaling and sheet placement. Gaps are paper millimetres
/// along `shortening_axis`; neither model measurements nor a child's projection change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewBreaks {
    /// Cut-line angle, anticlockwise in radians on the unbroken plane.
    pub line_angle: f64,
    pub shortening_axis: [f64; 2],
    #[serde(deserialize_with = "read_break_bands")]
    pub bands: Vec<Band>,
}

impl ViewBreaks {
    /// Validate the saved definition at the view's resolved scale and make its presentation map.
    pub fn map(&self, scale: Scale) -> Result<BreakMap> {
        require(!self.bands.is_empty(), || "a broken view has at least one break band".into())?;
        BreakMap::new(self.line_angle, Vec2::from(self.shortening_axis), scale, &self.bands).map_err(|error| DocError::Invalid(error.to_string()))
    }
}

/// Refuse an oversized saved list before growing its typed allocation past the break cap.
fn read_break_bands<'de, D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Vec<Band>, D::Error> {
    struct Bands;
    impl<'de> serde::de::Visitor<'de> for Bands {
        type Value = Vec<Band>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("at most 64 view break bands")
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut sequence: A) -> std::result::Result<Self::Value, A::Error> {
            use serde::de::Error as _;
            if sequence.size_hint().is_some_and(|size| size > MAX_BREAKS) {
                return Err(A::Error::custom("a view has at most 64 break bands"));
            }
            let mut bands = Vec::new();
            while let Some(band) = sequence.next_element::<Band>()? {
                if bands.len() >= MAX_BREAKS {
                    return Err(A::Error::custom("a view has at most 64 break bands"));
                }
                bands.push(band);
            }
            Ok(bands)
        }
    }
    deserializer.deserialize_seq(Bands)
}

/// Automatic centre marks on a view. Only the rule and exclusions are saved; the marks are derived.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoMarks {
    /// Persistent source edges excluded from this view. Lost references remain here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<ModelEdge>,
    /// The kinds and sizes of marks it draws, its own; none: its parent's, then the drawing's
    /// ([`Drawing::auto_kinds`]). Saved only when set, so a view without saves as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<super::auto_marks::AutoKinds>,
}

/// The most bytes a view's name has, as a sheet's name has.
pub const MAX_VIEW_NAME_BYTES: usize = super::MAX_NAME_BYTES;

/// The most letters a view's letter has: `ZZZ` is the last one given.
pub const MAX_LETTERS: usize = 3;
/// The built-in message a new label prints before its letter (`VIEW` in English), in its drawing's
/// language as a new parts list's headings are, until typed over.
pub const VIEW_WORDS: &str = "drawing.paper.view_label.view";
/// What a label made before its words were a message saved in their place.
const SAVED_VIEW_WORDS: &str = "VIEW";
/// The built-in message a detail view's label prints before its letter when made (`DETAIL`).
pub const DETAIL_WORDS: &str = "drawing.paper.view_label.detail";
/// The built-in message a new label prints before its scale (`SCALE`).
pub const SCALE_WORDS: &str = "drawing.paper.view_label.scale";

/// A view's label (#13044): its letter, which a section line, a detail's circle or a note names the
/// view by, and what it prints. Made when the view is given its letter, then typed over; drawn while
/// the view needs it ([`View::needs_letter`]) and it is `shown`, above the view unless moved (below
/// it when the drawing says so, [`LabelSide`]). A view that needs no letter may still have one as its
/// title ([`ViewLabel::title`]): a label with no letter, which prints the view's name and scale.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewLabel {
    /// One to [`MAX_LETTERS`] capitals A to Z; empty for a title ([`ViewLabel::is_title`]).
    pub letter: String,
    /// What it prints before its letter, [`VIEW_WORDS`] when made; empty: the letter alone.
    pub words: PaperText,
    /// What it prints before its scale, [`SCALE_WORDS`] when made.
    pub scale_words: PaperText,
    /// A name, on a line of its own under its letter's; empty: its view's name ([`View::name`]), if any.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub show_letter: bool,
    /// Whether a section view's cutting line is drawn on its parent, its arrows and letters with it.
    /// Only a section view's label sets it; a label that isn't `shown` hides the line too.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub show_cutting_line: bool,
    /// Its view's scale, shown when it isn't its sheet's ([`Drawing::sheet_scale`]).
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub show_scale: bool,
    /// Whether it is on the sheet: a hidden label keeps the view's letter.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub shown: bool,
    /// Where its middle sits from its view's centre, in paper millimetres, so it moves with the view;
    /// none: on its drawing's side of the view ([`LabelSide`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 2]>,
    /// Whether it began as a title ([`ViewLabel::title`]): placed apart, its view takes a letter
    /// ([`Drawing::give_letter`]), and lined up again it gives the letter up and is a title again. A
    /// label made with its letter keeps it, hidden, while its view is lined up.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub titled: bool,
}

impl ViewLabel {
    /// A new label of `letter`, printing the built-in [`VIEW_WORDS`] and [`SCALE_WORDS`].
    pub fn given(letter: String) -> ViewLabel {
        ViewLabel {
            letter,
            words: PaperText::built_in(VIEW_WORDS),
            scale_words: PaperText::built_in(SCALE_WORDS),
            name: String::new(),
            show_letter: true,
            show_cutting_line: true,
            show_scale: true,
            shown: true,
            offset: None,
            titled: false,
        }
    }

    /// A label of `letter` printing `VIEW` and `SCALE` as typed text, as labels were made before
    /// their words were built-in messages (#19884): what the drawing format's v2 step gives an older
    /// drawing's views, whose words it saved in English. That step's output never changes.
    pub fn new(letter: String) -> ViewLabel {
        ViewLabel { words: PaperText::typed(SAVED_VIEW_WORDS), scale_words: PaperText::typed("SCALE"), ..ViewLabel::given(letter) }
    }

    /// A title for a view that needs no letter (a base view, or one in its projection place): a label
    /// with no letter, taking none from the drawing's sequence, which prints the view's name, and its
    /// scale when that isn't its sheet's.
    pub fn title() -> ViewLabel {
        ViewLabel { show_letter: false, titled: true, ..ViewLabel::given(String::new()) }
    }

    /// Whether it is a title ([`ViewLabel::title`]): it has no letter.
    pub fn is_title(&self) -> bool {
        self.letter.is_empty()
    }
}

/// Which side of their views a drawing puts the labels that aren't moved by hand: above, as ISO
/// 128-30 places a view's letter (the default), or below, as many drafting offices title a view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelSide {
    #[default]
    Above,
    Below,
}

impl LabelSide {
    pub fn is_default(&self) -> bool {
        *self == LabelSide::default()
    }
}

fn yes() -> bool {
    true
}

fn is_yes(v: &bool) -> bool {
    *v
}

/// How a drawing gives its views their letters ([`Drawing::give_letter`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ViewLetters {
    /// Whether a letter a deleted view held is given again (the default), or never.
    pub reuse: bool,
    /// How far along the sequence letters have been given: a letter is given past this when letters
    /// aren't reused. Counted either way, so stopping reuse later still skips what was given before.
    pub given: u32,
}

impl Default for ViewLetters {
    fn default() -> ViewLetters {
        ViewLetters { reuse: true, given: 0 }
    }
}

impl ViewLetters {
    pub fn is_default(&self) -> bool {
        *self == ViewLetters::default()
    }

    /// The next [`view_letter`] that none of `used` is: the first, or the first
    /// past those given when letters aren't reused. It counts as given. Only as many places as `used`
    /// holds, and one more, are looked at: at most that many can be taken. Refused past
    /// [`MAX_LETTERS`] letters.
    pub fn next<'a>(&mut self, used: impl IntoIterator<Item = &'a str>) -> Result<String> {
        let used: BTreeSet<&str> = used.into_iter().collect();
        let start = if self.reuse { 0 } else { self.given };
        let place = |k: usize| {
            let i = start.checked_add(u32::try_from(k).ok()?)?;
            Some((i, view_letter(usize::try_from(i).ok()?)?))
        };
        match (0..=used.len()).filter_map(place).find(|(_, letter)| !used.contains(letter.as_str())) {
            Some((i, letter)) if letter.len() <= MAX_LETTERS => {
                self.given = self.given.max(i.saturating_add(1));
                Ok(letter)
            }
            _ => Err(DocError::Invalid("every view letter up to ZZZ has been given".into())),
        }
    }
}

/// What a view draws, and from where.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ViewKind {
    /// The design of `source`, seen from `view`.
    Base {
        #[serde(with = "crate::ids")]
        source: u64,
        view: ViewDirection,
    },
    /// Projected from `parent`, on `side` of it.
    Projected {
        #[serde(with = "crate::ids")]
        parent: u64,
        side: ProjectedSide,
    },
    /// `parent` cut along `line`, drawn in `parent`'s plane, seen the way its arrows point.
    Section {
        #[serde(with = "crate::ids")]
        parent: u64,
        line: CuttingLine,
    },
    /// A view of `parent` from `diagonal` of it in `axonometry` (isometric unless written), at its
    /// scale and settings, placed apart ([`pictorial_basis`]).
    Pictorial {
        #[serde(with = "crate::ids")]
        parent: u64,
        diagonal: Diagonal,
        #[serde(default, skip_serializing_if = "Axonometry::is_isometric")]
        axonometry: Axonometry,
    },
    /// A view of `parent` folded toward the side `toward` of it (a unit along the parent's paper x
    /// and y), at its scale and settings, placed apart ([`auxiliary_basis`]).
    Auxiliary {
        #[serde(with = "crate::ids")]
        parent: u64,
        toward: [f64; 2],
    },
    /// A view of `parent` that looks along `look` (a unit in the design's frame: an edge's direction,
    /// or into a face, against its outward normal, read exactly from the model), its paper x
    /// horizontal in the parent, at its scale and settings, placed apart on the side `toward` of it
    /// ([`looking_basis`]). An edge along `look` is seen end-on and a face square to it at its true
    /// shape.
    Looking {
        #[serde(with = "crate::ids")]
        parent: u64,
        toward: [f64; 2],
        look: [f64; 3],
    },
    /// A region of `parent` inside `boundary`, drawn again at its own scale and placed apart: the
    /// parent shows the boundary and the detail's letter, the detail what lies inside it.
    Detail {
        #[serde(with = "crate::ids")]
        parent: u64,
        boundary: DetailBoundary,
        /// Whether the region's outline is drawn round the detail itself, thin (#25423); saved only
        /// when it is.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        border: bool,
    },
    /// The flat pattern of sheet-metal body `body` of the design of `source` (#13030), turned `turn`.
    Flat {
        #[serde(with = "crate::ids")]
        source: u64,
        body: String,
        turn: QuarterTurn,
    },
}

impl ViewKind {
    /// Keeps what it saves on its parent's plane on the same part of the model, once the parent, seen on
    /// `was`, is seen on `now`: a detail's region, a section's cutting line, the side an auxiliary view is
    /// on. Nothing for a kind that saves none.
    fn carry(&mut self, was: &Plane, now: &Plane) {
        match self {
            ViewKind::Detail { boundary, .. } => *boundary = boundary.carried(was, now),
            ViewKind::Section { line, .. } => {
                if let Ok(carried) = line.carried(was, now) {
                    *line = carried;
                }
            }
            ViewKind::Auxiliary { toward, .. } | ViewKind::Looking { toward, .. } => {
                let side = now.dir_to_local(was.dir_to_world(Vec2::from(*toward)));
                // Rounding can take a unit's part just past 1, which the view's rule refuses.
                *toward = [side.x.clamp(-1.0, 1.0), side.y.clamp(-1.0, 1.0)];
            }
            ViewKind::Base { .. } | ViewKind::Projected { .. } | ViewKind::Pictorial { .. } | ViewKind::Flat { .. } => {}
        }
    }

    /// Its name in replies: `base`, `projected`, `section`, `pictorial`, `auxiliary` or `flat`.
    pub fn name(&self) -> &'static str {
        match self {
            ViewKind::Base { .. } => "base",
            ViewKind::Projected { .. } => "projected",
            ViewKind::Section { .. } => "section",
            ViewKind::Pictorial { .. } => "pictorial",
            ViewKind::Auxiliary { .. } | ViewKind::Looking { .. } => "auxiliary",
            ViewKind::Detail { .. } => "detail",
            ViewKind::Flat { .. } => "flat",
        }
    }

    /// The view it comes from: none for a base or flat pattern view. The one place a view's parent is
    /// read, so every rule about parents (the chain, deleting, copying, listing) holds for each kind
    /// with one.
    pub fn parent(&self) -> Option<u64> {
        match self {
            ViewKind::Base { .. } | ViewKind::Flat { .. } => None,
            ViewKind::Projected { parent, .. }
            | ViewKind::Section { parent, .. }
            | ViewKind::Pictorial { parent, .. }
            | ViewKind::Auxiliary { parent, .. }
            | ViewKind::Looking { parent, .. }
            | ViewKind::Detail { parent, .. } => Some(*parent),
        }
    }

    /// Where it sits by its parent, of the eight names `drawing.view.projected` takes: none for a base
    /// or flat pattern view, and none for a section or an auxiliary view, which is placed wherever its
    /// command puts it.
    pub fn beside(&self) -> Option<Beside> {
        match self {
            ViewKind::Base { .. }
            | ViewKind::Flat { .. }
            | ViewKind::Section { .. }
            | ViewKind::Auxiliary { .. }
            | ViewKind::Looking { .. }
            | ViewKind::Detail { .. } => None,
            ViewKind::Projected { side, .. } => Some(Beside::Side(*side)),
            ViewKind::Pictorial { diagonal, .. } => Some(Beside::Diagonal(*diagonal)),
        }
    }

    /// What a view of this kind is called in messages, when it has no parent.
    pub fn unparented(&self) -> Option<&'static str> {
        match self {
            ViewKind::Base { .. } => Some("a base view"),
            ViewKind::Flat { .. } => Some("a flat pattern view"),
            ViewKind::Projected { .. }
            | ViewKind::Section { .. }
            | ViewKind::Pictorial { .. }
            | ViewKind::Auxiliary { .. }
            | ViewKind::Looking { .. }
            | ViewKind::Detail { .. } => None,
        }
    }
}

/// The diagonal of its parent a pictorial view sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Diagonal {
    AboveRight,
    AboveLeft,
    BelowRight,
    BelowLeft,
}

impl Diagonal {
    pub const ALL: [Diagonal; 4] = [Diagonal::AboveRight, Diagonal::AboveLeft, Diagonal::BelowRight, Diagonal::BelowLeft];

    /// Which way along the parent's paper x and y it sits, each ±1: `(1, 1)` above right.
    pub fn signs(self) -> (f64, f64) {
        match self {
            Diagonal::AboveRight => (1.0, 1.0),
            Diagonal::AboveLeft => (-1.0, 1.0),
            Diagonal::BelowRight => (1.0, -1.0),
            Diagonal::BelowLeft => (-1.0, -1.0),
        }
    }
}

/// Where a view made from a parent sits by it, by the eight names `drawing.view.projected` takes:
/// a side (a projected view) or a diagonal (a pictorial view). Read and written as the plain name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Beside {
    Side(ProjectedSide),
    Diagonal(Diagonal),
}

/// `tan 22.5°`: the slope halfway between a side and a diagonal.
const EIGHTH: f64 = std::f64::consts::SQRT_2 - 1.0;

impl Beside {
    /// Which of the eight a paper offset from the parent's centre points to, the nearest of eight
    /// equal sectors: a side when the offset is within 22.5° of its axis (on that line, the side, so
    /// a view lined up wins a tie), else the diagonal of its signs. None on the centre, or for an
    /// offset not finite.
    pub fn of_offset(offset: Vec2) -> Option<Beside> {
        let (dx, dy) = (offset.x, offset.y);
        if !(dx.is_finite() && dy.is_finite()) || (dx == 0.0 && dy == 0.0) {
            return None;
        }
        let (right, up) = (dx > 0.0, dy > 0.0);
        Some(if dy.abs() <= EIGHTH * dx.abs() {
            Beside::Side(if right { ProjectedSide::Right } else { ProjectedSide::Left })
        } else if dx.abs() <= EIGHTH * dy.abs() {
            Beside::Side(if up { ProjectedSide::Above } else { ProjectedSide::Below })
        } else {
            Beside::Diagonal(match (right, up) {
                (true, true) => Diagonal::AboveRight,
                (false, true) => Diagonal::AboveLeft,
                (true, false) => Diagonal::BelowRight,
                (false, false) => Diagonal::BelowLeft,
            })
        })
    }

    /// The basis of the view made here of a view whose basis is `parent`, in `projection`, a
    /// diagonal's pictorial view in `axonometry` (a side's view has none): the one rule for a child's
    /// basis ([`projected_basis`], [`pictorial_basis`]).
    pub fn basis(self, parent: &Plane, projection: Projection, axonometry: Axonometry) -> Result<Plane> {
        match self {
            Beside::Side(side) => projected_basis(parent, side, projection).map_err(|e| DocError::Invalid(e.to_string())),
            Beside::Diagonal(diagonal) => pictorial_basis(parent, diagonal.signs(), projection, axonometry),
        }
    }
}

/// The longest body name a flat pattern view saves, in bytes.
pub const MAX_BODY_BYTES: usize = 255;

/// A flat pattern view's body and turn, as it draws ([`ResolvedView::flat`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FlatOf {
    pub body: String,
    pub turn: QuarterTurn,
}

/// How far a flat pattern view turns its flat on paper, anticlockwise: a quarter turn at a time, so
/// its points map exactly. Saved as its degrees, 0, 90, 180 or 270.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub enum QuarterTurn {
    #[default]
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

impl QuarterTurn {
    pub const ALL: [QuarterTurn; 4] = [QuarterTurn::None, QuarterTurn::Quarter, QuarterTurn::Half, QuarterTurn::ThreeQuarters];

    /// The basis that draws a flat lying on its own plane's x and y (z = 0) turned so: its axes are
    /// signed unit axes, so each point's paper coordinates are its own, swapped or negated.
    pub fn basis(self) -> Plane {
        let (x, y) = match self {
            QuarterTurn::None => (Vec3::X, Vec3::Y),
            QuarterTurn::Quarter => (Vec3::new(0.0, -1.0, 0.0), Vec3::X),
            QuarterTurn::Half => (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
            QuarterTurn::ThreeQuarters => (Vec3::Y, Vec3::new(-1.0, 0.0, 0.0)),
        };
        Plane { origin: Vec3::ZERO, x, y }
    }
}

impl From<QuarterTurn> for u16 {
    fn from(turn: QuarterTurn) -> u16 {
        match turn {
            QuarterTurn::None => 0,
            QuarterTurn::Quarter => 90,
            QuarterTurn::Half => 180,
            QuarterTurn::ThreeQuarters => 270,
        }
    }
}

impl TryFrom<u16> for QuarterTurn {
    type Error = &'static str;

    fn try_from(degrees: u16) -> std::result::Result<QuarterTurn, &'static str> {
        QuarterTurn::ALL.into_iter().find(|turn| u16::from(*turn) == degrees).ok_or("a turn is 0, 90, 180 or 270 degrees")
    }
}

/// What body name a flat pattern view may draw, saved or asked for: 1 to [`MAX_BODY_BYTES`] bytes,
/// with no control characters.
pub fn check_flat_body(body: &str) -> Result<()> {
    require((1..=MAX_BODY_BYTES).contains(&body.len()), || format!("its body is 1 to {MAX_BODY_BYTES} bytes"))?;
    require(!body.chars().any(char::is_control), || "its body has no control characters".into())
}

/// Where a view's centre sits on its sheet, in paper millimetres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ViewPlace {
    /// At this point of the sheet.
    At([f64; 2]),
    /// Lined up with its parent, this far along the free axis: across for a view to the left or
    /// right of it, up for one above or below. A projected view only.
    Aligned(f64),
}

/// Who gave a resolved setting its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetBy {
    /// The view itself.
    This,
    /// The parent of this id, the nearest that sets it.
    Parent(u64),
    /// No view of the chain: the view's sheet.
    Sheet,
    /// No view of the chain nor its sheet: the drawing.
    Drawing,
    /// No view of the chain: the default.
    Default,
}

/// A setting's value and who gave it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Setting<T> {
    pub value: T,
    pub set_by: SetBy,
}

/// A section view id in [`Drawing::thin_section_hatches`] and [`Drawing::cut_only_sections`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct HatchedSection(#[serde(with = "crate::ids")] pub u64);

/// Where a section view that shows its cut faces alone, with nothing of what lies behind them, puts
/// them (#37702). Any other section view shows the whole part behind its cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutOnly {
    /// Turned into the parent view about its cutting line, their middle on the line. It stays there as
    /// the parent moves and the part changes. As ISO 128 draws one, its outline is thin and it needs
    /// no letter.
    Revolved,
    /// Placed at a point of its own, named by its cutting line's letter as any section is.
    Removed,
}

impl CutOnly {
    pub const ALL: [CutOnly; 2] = [CutOnly::Revolved, CutOnly::Removed];

    /// Its name in files, commands and messages.
    pub fn name(self) -> &'static str {
        match self {
            CutOnly::Revolved => "revolved",
            CutOnly::Removed => "removed",
        }
    }
}

/// A section's cut faces alone, as the view draws them.
#[derive(Clone, Debug, PartialEq)]
pub struct CutFaceView {
    pub place: CutOnly,
    /// The cut of the parent, when that is a section view itself: the parent's middle, which a revolved
    /// section is placed from, is then the middle of what that cut keeps.
    pub parent_cut: Option<Arc<Cut>>,
}

/// What a section view cuts with: its cutting line, and the plane it is drawn in, its parent's basis.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    pub line: CuttingLine,
    pub parent: Plane,
    /// A detail of the section keeps its hatching, too.
    pub hatch_thin_faces: bool,
    /// Set when the view shows the cut faces alone, as a detail of it does too.
    pub faces_only: Option<CutFaceView>,
}

impl Cut {
    /// Whether the cut faces are turned into the parent view.
    pub fn revolved(&self) -> bool {
        self.faces_only.as_ref().is_some_and(|only| only.place == CutOnly::Revolved)
    }
}

/// A view as it draws: the source it draws, which way it looks, and each setting with who gave it.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedView {
    pub source: u64,
    pub basis: Plane,
    /// A section view's cut, which a detail of it keeps too: none for any other view.
    pub cut: Option<Cut>,
    pub scale: Setting<Scale>,
    pub visual_style: Setting<VisualStyle>,
    pub reference_style: Setting<VisualStyle>,
    pub reference_hides_model: Setting<bool>,
    /// Whether it draws tangent edges: the chain's, else the drawing's, else the default (hide).
    pub tangent_edges: Setting<TangentEdges>,
    /// The subtrees it draws: every body when None.
    pub occurrences: Setting<Option<OccurrencePaths>>,
    /// The subtrees it leaves out: none when None.
    pub hide: Setting<Option<OccurrencePaths>>,
    /// The bodies of its parts it leaves out, each on its own: none when None.
    pub hide_bodies: Setting<Option<HiddenBodies>>,
    /// Which bodies it draws: every one, or only those the design shows (#22107).
    pub shows: Setting<Shows>,
    /// The line group its lines are drawn in: the chain's, else its sheet's, else the drawing's.
    pub line_group: Setting<LineGroup>,
    /// The line weights its lines are drawn with (#25625): its sheet's over the drawing's.
    pub line_weights: LineWeights,
    pub reference_shown_percent: f64,
    /// The state of its assembly it draws: assembled, or an exploded view of the design.
    pub exploded: Setting<Exploded>,
    /// The position of its assembly it draws: the design's, or its joints at values of its own.
    pub pose: Setting<Pose>,
    /// The other positions of its assembly it draws over its own, in phantom lines: none by default.
    pub overlays: Setting<Arc<[Pose]>>,
    /// The configuration of the design it draws: the active one, or a row of its table.
    pub configuration: Setting<ViewConfiguration>,
    /// A flat pattern view's body and turn; none for a view of the model.
    pub flat: Option<FlatOf>,
    /// A detail view's region of its parent, on the parent's plane: none for any other view.
    pub detail: Option<Boundary>,
    /// Whether a detail view draws its region's outline round itself: never inherited.
    pub border: bool,
    /// How far the view itself is turned on its sheet, in degrees anticlockwise: never inherited.
    pub rotation: f64,
    /// Presentation breaks of this view alone; included in resolved-view cache identity.
    pub breaks: Option<ViewBreaks>,
}

impl ResolvedView {
    /// What its lines are drawn with: its line group and its line weights.
    pub fn pens(&self) -> Pens {
        Pens::new(self.line_group.value, self.line_weights)
    }

    /// Its basis turned anticlockwise on paper by its rotation, about the basis's normal: what its
    /// picture, its box and its place on paper are drawn through. `basis` stays the model's: its
    /// dimensions measure on it and the views made from it fold from it. Unturned, `basis` itself; a
    /// quarter turn, exact axes, as [`QuarterTurn::basis`] gives.
    pub fn drawn(&self) -> Plane {
        if self.rotation == 0.0 {
            return self.basis;
        }
        let (sin, cos) = turn_sin_cos(self.rotation);
        // A point's paper coordinates turn anticlockwise, so the axes they are read along turn back.
        let Plane { origin, x, y } = self.basis;
        Plane { origin, x: x * cos - y * sin, y: x * sin + y * cos }
    }
}

/// The sine and cosine of a view's turn of `degrees`: exact at the quarter turns, so a view turned
/// so draws on exact axes. The one rule its picture and what is placed on it turn by.
pub fn turn_sin_cos(degrees: f64) -> (f64, f64) {
    match degrees {
        0.0 => (0.0, 1.0),
        90.0 => (1.0, 0.0),
        180.0 => (0.0, -1.0),
        270.0 => (-1.0, 0.0),
        d => d.to_radians().det_sin_cos(),
    }
}

/// A turn of `degrees` as a view keeps it: 0 up to 360, to 0.01° as its label prints it, so a view
/// drawn turned never reads 0° or 360°; one that rounds to a whole turn isn't turned, nor is one that
/// isn't a number. The one rule the edit keeps a turn by and a saved drawing is checked against.
pub fn kept_turn(degrees: f64) -> f64 {
    let kept = (degrees.rem_euclid(360.0) * 100.0).round() / 100.0;
    if kept < 360.0 { kept } else { 0.0 }
}

/// A detail view's region of its parent, in the parent's plane coordinates (model millimetres
/// along the view's x and y), as saved.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DetailBoundary {
    /// The disc of `radius` round `centre`.
    Circle { centre: [f64; 2], radius: f64 },
    /// The rectangle from corner `min` to corner `max`, its sides along the view's x and y.
    Rectangle { min: [f64; 2], max: [f64; 2] },
}

impl DetailBoundary {
    /// The other shape with the same centre and size: a circle of radius r becomes the square of
    /// side 2r, and a rectangle the circle of radius half its longer side, so a square switches back
    /// and forth exactly.
    pub fn switched(self) -> DetailBoundary {
        match self {
            DetailBoundary::Circle { centre: [x, y], radius: r } => DetailBoundary::Rectangle { min: [x - r, y - r], max: [x + r, y + r] },
            DetailBoundary::Rectangle { min, max } => DetailBoundary::Circle {
                centre: [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5],
                radius: (max[0] - min[0]).abs().max((max[1] - min[1]).abs()) * 0.5,
            },
        }
    }

    /// The region round the same model point once the view it is drawn on, seen on `was`, is seen on
    /// `now`: its centre goes with the model and its size stays.
    fn carried(self, was: &Plane, now: &Plane) -> DetailBoundary {
        let to = |x: f64, y: f64| now.to_local(was.to_world(Vec2::new(x, y)));
        match self {
            DetailBoundary::Circle { centre: [x, y], radius } => DetailBoundary::Circle { centre: to(x, y).into(), radius },
            DetailBoundary::Rectangle { min, max } => {
                let centre = to((min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5);
                let half = Vec2::new(max[0] - min[0], max[1] - min[1]) * 0.5;
                DetailBoundary::Rectangle { min: (centre - half).into(), max: (centre + half).into() }
            }
        }
    }

    /// The region as geometry, refused when it isn't one ([`Boundary`]'s rules).
    pub fn geometry(&self) -> Result<Boundary> {
        // A design file holds no number larger than `MAX_REAL`: a region given with one was taken, and
        // the drawing then saved but did not open again.
        let held = |name: &str, x: f64| {
            if x.abs() > crate::format::MAX_REAL {
                return Err(DocError::Invalid(format!(
                    "a detail view's boundary: `{name}` is {x:e}, past what a design file holds ({:e} either way); a design with it would not open again",
                    crate::format::MAX_REAL
                )));
            }
            Ok(())
        };
        match *self {
            DetailBoundary::Circle { centre, radius } => {
                held("centre[0]", centre[0])?;
                held("centre[1]", centre[1])?;
                held("radius", radius)?;
            }
            DetailBoundary::Rectangle { min, max } => {
                held("min[0]", min[0])?;
                held("min[1]", min[1])?;
                held("max[0]", max[0])?;
                held("max[1]", max[1])?;
            }
        }
        let made = match *self {
            DetailBoundary::Circle { centre, radius } => Boundary::circle(Vec2::from(centre), radius),
            DetailBoundary::Rectangle { min, max } => Boundary::rectangle(Vec2::from(min), Vec2::from(max)),
        };
        made.map_err(|e| DocError::Invalid(format!("a detail view's boundary: {e}")))
    }
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

impl View {
    /// The saved name used by the Browser, when the view has one.
    pub fn saved_name(&self) -> Option<&str> {
        (!self.name.is_empty()).then_some(self.name.as_str())
    }

    /// Its own break map at the resolved scale. Children keep their independent projections.
    pub fn break_map(&self, scale: Scale) -> Result<Option<BreakMap>> {
        let Some(breaks) = &self.breaks else { return Ok(None) };
        require(matches!(self.kind, ViewKind::Base { .. }), || "not supported yet: breaks on a view other than a base view".into())?;
        require(self.rotation == 0.0, || "not supported yet: breaks on a turned view".into())?;
        breaks.map(scale).map(Some)
    }

    /// Whether its label names it: it stands apart from its projection place, a projected view placed
    /// at a point, or it is a section view, which its cutting line names (`A–A`). A base view is the
    /// principal view and a view lined up with its parent is where its projection puts it, so neither
    /// needs one (ISO 128-30). A pictorial view needs none either: no arrow or cutting line points at
    /// it, so nothing names it by its letter. An auxiliary view needs one: it is placed at a point,
    /// apart from any of the four projection places. Each later kind of view placed apart (detail)
    /// adds its arm here. A turned view needs one ([`Self::shows_turn`]): its label is where its angle is read.
    pub fn needs_letter(&self) -> bool {
        self.shows_turn()
            || matches!(
                (&self.kind, self.place),
                (ViewKind::Projected { .. }, ViewPlace::At(_))
                    | (ViewKind::Section { .. } | ViewKind::Auxiliary { .. } | ViewKind::Looking { .. } | ViewKind::Detail { .. }, _)
            )
    }

    /// Whether its label gives its turn: when it is turned, unless it is a flat pattern view. A blank
    /// has no natural orientation, so its angle on the sheet says nothing, and a turned flat pattern
    /// view reads as an unturned one (#23254).
    pub fn shows_turn(&self) -> bool {
        self.rotation != 0.0 && !matches!(self.kind, ViewKind::Flat { .. })
    }

    /// What its label calls it: its words and letter (`VIEW B`), its words as `words(text)` prints
    /// them (built-in ones in the drawing's language). A section is named by its cutting line, so its
    /// letter reads twice about a dash (`B-B`, #26386): the words a made label carries are not its name
    /// and read as none, and words of its own read before it. None without a label, or with a title,
    /// which has no letter. The sheet label and every list that names the view read this, so they agree (#28975).
    pub fn called(&self, words: &dyn Fn(&PaperText) -> Cow<'_, str>) -> Option<String> {
        let label = self.label.as_ref().filter(|label| !label.is_title())?;
        let section = matches!(self.kind, ViewKind::Section { .. });
        // The words every made label has: the message now, the string itself in a drawing saved before.
        let made = label.words.message() == Some(VIEW_WORDS) || label.words.typed_text() == Some(SAVED_VIEW_WORDS);
        let printed = if section && made { Cow::Borrowed("") } else { words(&label.words) };
        let named = if section { format!("{}-{}", label.letter, label.letter) } else { label.letter.clone() };
        Some(if printed.is_empty() { named } else { format!("{printed} {named}") })
    }
}

/// What occurrence paths a view may choose, saved or asked for: at most [`MAX_PATHS`] in each list
/// and [`MAX_PATH_IDS`] ids in all, none deeper than an assembly goes, with `[]` (the design's own
/// bodies) in `occurrences` only.
pub fn check_occurrence_paths(occurrences: &[Vec<u64>], hide: &[Vec<u64>]) -> Result<()> {
    let ids = occurrences.iter().chain(hide).map(Vec::len).fold(0usize, usize::saturating_add);
    require(occurrences.len() <= MAX_PATHS && hide.len() <= MAX_PATHS && ids <= MAX_PATH_IDS, || {
        format!("at most {MAX_PATHS} occurrence paths in source.occurrences and in hide, and {MAX_PATH_IDS} ids in all")
    })?;
    require(occurrences.iter().chain(hide).all(|path| path.len() <= MAX_PLACEMENT_DEPTH), || {
        format!("an occurrence path is 1..{MAX_PLACEMENT_DEPTH} ids")
    })?;
    require(hide.iter().all(|path| !path.is_empty()), || "hide [] would leave out the design's own bodies: give source instead".into())
}

/// What bodies a view's `hide_bodies` may leave out, saved or asked for: at most [`MAX_PATHS`]
/// entries and [`MAX_PATH_IDS`] ids in all, no path deeper than an assembly goes, each body named in
/// 1 to [`MAX_BODY_NAME`] characters. The bodies aren't checked against the design here: one deleted
/// or renamed later matches nothing, and the view draws what is left.
pub fn check_hidden_bodies(bodies: &[HiddenBody]) -> Result<()> {
    let ids = bodies.iter().map(|b| b.path.len()).fold(0usize, usize::saturating_add);
    require(bodies.len() <= MAX_PATHS && ids <= MAX_PATH_IDS, || {
        format!("at most {MAX_PATHS} bodies in hide_bodies, and {MAX_PATH_IDS} ids in all")
    })?;
    require(bodies.iter().all(|b| b.path.len() <= MAX_PLACEMENT_DEPTH), || format!("a hide_bodies path is 0..{MAX_PLACEMENT_DEPTH} ids"))?;
    require(bodies.iter().all(|b| !b.body.is_empty() && b.body.chars().count() <= MAX_BODY_NAME), || {
        format!("a hide_bodies body is named in 1 to {MAX_BODY_NAME} characters")
    })
}

/// What a view's position may hold, saved or asked for: 1 to [`MAX_POSE_JOINTS`] joints, each once,
/// each with 1 to [`MAX_JOINT_VALUES`] values, finite and at most [`MAX_POSE_VALUE`] either way; or
/// any study step, which its types bound. It isn't checked against the design: a joint or study the
/// design no longer has is skipped where it draws.
pub fn check_pose(pose: &Pose) -> Result<()> {
    let Pose::Joints(joints) = pose else { return Ok(()) };
    require(!joints.is_empty(), || "a position sets at least one joint: give \"designed\" instead".into())?;
    require(joints.len() <= MAX_POSE_JOINTS, || format!("a position sets at most {MAX_POSE_JOINTS} joints"))?;
    require(joints.iter().all(|j| (1..=MAX_JOINT_VALUES).contains(&j.values.len())), || {
        format!("a joint in a position has 1..{MAX_JOINT_VALUES} values")
    })?;
    require(joints.iter().flat_map(|j| &j.values).all(|v| v.is_finite() && v.abs() <= MAX_POSE_VALUE), || {
        format!("a position's values are at most {MAX_POSE_VALUE} either way")
    })?;
    let listed: BTreeSet<u64> = joints.iter().map(|j| j.joint).collect();
    require(listed.len() == joints.len(), || "a position lists each joint once".into())
}

/// What a view's overlays may hold, saved or asked for: at most [`MAX_OVERLAYS`] positions, each one
/// a view's position may be ([`check_pose`]).
pub fn check_overlays(overlays: &[Pose]) -> Result<()> {
    require(overlays.len() <= MAX_OVERLAYS, || format!("a view has at most {MAX_OVERLAYS} overlays"))?;
    overlays.iter().try_for_each(check_pose)
}

/// The views from `id` up to its base view, nearest first, each found by `find`: refused when a
/// parent isn't one, the chain loops, or it is longer than [`MAX_VIEW_DEPTH`].
fn chain<'a>(id: u64, find: impl Fn(u64) -> Option<&'a View>) -> Result<Vec<&'a View>> {
    let mut chain: Vec<&View> = Vec::new();
    let mut at = id;
    loop {
        let view = find(at).ok_or_else(|| match chain.as_slice() {
            [] => DocError::Invalid(format!("the drawing has no view {}", ids::encode(at))),
            [_] => DocError::Invalid(format!("its parent {} isn't one of the drawing's views", ids::encode(at))),
            // Further up, the view whose parent is missing is named: it is that view's parent.
            [.., child] => DocError::Invalid(format!(
                "its chain of parents reaches view {}, whose parent {} isn't one of the drawing's views",
                ids::encode(child.id),
                ids::encode(at)
            )),
        })?;
        require(chain.iter().all(|v| v.id != at), || "its chain of parents loops".into())?;
        chain.push(view);
        match view.kind.parent() {
            None => return Ok(chain),
            Some(parent) => at = parent,
        }
        require(chain.len() < MAX_VIEW_DEPTH, || format!("a chain of views is at most {MAX_VIEW_DEPTH} views"))?;
    }
}

/// The nearest view of `chain` (the view first) that sets a setting `field` reads, with its value.
fn inherited<T>(chain: &[&View], field: impl Fn(&ViewOverrides) -> Option<T>) -> Option<Setting<T>> {
    chain.iter().enumerate().find_map(|(i, view)| {
        let set_by = if i == 0 { SetBy::This } else { SetBy::Parent(view.id) };
        field(&view.settings).map(|value| Setting { value, set_by })
    })
}

/// [`inherited`], or the default `value` when no view of the chain sets it.
fn or_default<T>(chain: &[&View], field: impl Fn(&ViewOverrides) -> Option<T>, value: T) -> Setting<T> {
    inherited(chain, field).unwrap_or(Setting { value, set_by: SetBy::Default })
}

impl Drawing {
    /// Adds `views`, each where its id puts it: a drawing lists its views by id, never in the order
    /// they were added in, so the same views always save as the same bytes. Every edit keeps the
    /// order ([`Drawing::validate`]), and reading puts a file's views in it.
    pub fn add_views(&mut self, views: impl IntoIterator<Item = Arc<View>>) {
        add_by_id(&mut self.views, views, |v| v.id);
    }

    /// View `id`, found by halves in the views' id order.
    pub fn view(&self, id: u64) -> Option<&View> {
        self.view_index(id).and_then(|i| self.views.get(i)).map(|v| &**v)
    }

    /// `views` and every view projected or cut from them, directly or through others.
    pub fn with_projected(&self, views: &BTreeSet<u64>) -> BTreeSet<u64> {
        self.down_chains(views, |_| true)
    }

    /// The views lined up with view `id`, directly or through others, in id order: the views that go
    /// where it goes. A view placed apart ends the line. A revolved section is drawn on its parent, so
    /// it goes along too.
    pub fn lined_up_with(&self, id: u64) -> Vec<u64> {
        let mut lined = self.down_chains(&BTreeSet::from([id]), |view| matches!(view.place, ViewPlace::Aligned(_)) || self.is_revolved(view.id));
        lined.remove(&id);
        lined.into_iter().collect()
    }

    /// `views` and every view projected or cut from them that `follows` takes, directly or through others it
    /// takes. A parent can sort after its child, so each pass over the views finds at least one more
    /// level of a chain, which is at most [`MAX_VIEW_DEPTH`] views.
    fn down_chains(&self, views: &BTreeSet<u64>, follows: impl Fn(&View) -> bool) -> BTreeSet<u64> {
        let mut all = views.clone();
        for _ in 0..MAX_VIEW_DEPTH {
            let before = all.len();
            for view in &self.views {
                if view.kind.parent().is_some_and(|parent| all.contains(&parent)) && follows(view) {
                    all.insert(view.id);
                }
            }
            if all.len() == before {
                break;
            }
        }
        all
    }

    /// Makes `change`, an edit of view `id`, and keeps each view made from it, directly or through other
    /// views, on the same part of the model when the edit turns the view it is made from round
    /// ([`PlaneGeom::shown_turned_round`]): a section flipped to look the other way (#32740), a front view
    /// made the back view. A detail's region, a section's cutting line and an auxiliary view's side are
    /// saved on that view's plane, so left as they were they would show another part ([`ViewKind::carry`]).
    /// What is placed on a view whose own picture turns round goes with the picture ([`Drawing::carry_placed`]).
    ///
    /// # Errors
    ///
    /// Only `change`'s own.
    pub fn keeping_children<T, E>(&mut self, id: u64, change: impl FnOnce(&mut Drawing) -> std::result::Result<T, E>) -> std::result::Result<T, E> {
        let plane = |d: &Drawing, child: u64| match d.view(child)?.kind {
            ViewKind::Detail { parent, .. }
            | ViewKind::Section { parent, .. }
            | ViewKind::Auxiliary { parent, .. }
            | ViewKind::Looking { parent, .. } => Some(d.resolve_view(parent).ok()?.basis),
            _ => None,
        };
        let mut below: Vec<u64> = self.with_projected(&BTreeSet::from([id])).into_iter().collect();
        // Each before those made from it, whose plane follows from where it was carried.
        below.sort_by_key(|view| self.chain_of(*view).map_or(0, |chain| chain.len()));
        let pictures: Vec<(u64, ResolvedView)> = below.iter().filter_map(|view| Some((*view, self.resolve_view(*view).ok()?))).collect();
        let before: Vec<(u64, Plane)> = below.into_iter().filter_map(|view| Some((view, plane(self, view)?))).collect();
        let made = change(self)?;
        for (child, was) in before {
            let Some(now) = plane(self, child).filter(|now| was.shown_turned_round(now, PARALLEL)) else { continue };
            if let Some(view) = self.view_index(child).and_then(|at| self.views.get_mut(at)).map(Arc::make_mut) {
                view.kind.carry(&was, &now);
            }
        }
        // Turned about its own line of sight by another angle than half round, the view `id` is only set
        // another way on the paper: an upright dimension on it, and on what is made from it, stays upright
        // there (#28319).
        let set_another_way = pictures
            .iter()
            .find(|(view, _)| *view == id)
            .is_some_and(|(_, was)| self.resolve_view(id).is_ok_and(|now| was.basis.shown_turned_part_way(&now.basis, PARALLEL)));
        for (view, was) in pictures {
            let now = self.resolve_view(view).ok().filter(|now| was.basis.shown_turned_round(&now.basis, PARALLEL));
            if let Some(now) = now {
                self.carry_placed(view, was, &now, !set_another_way);
            }
        }
        Ok(made)
    }

    /// Keeps what is placed on view `id` on the same part of its picture, once the view, resolved as `was`
    /// before, is `now`, parallel to it: a dimension reads the same way across the model, from the same
    /// side of it, where `dimensions` go with it ([`Dimension::carry`]), what has a place on paper from the
    /// view's centre goes with the picture ([`Drawing::move_placed_on`]), a leader's end and a balloon's tip
    /// with it, and a centre mark's arms keep their lengths where they point ([`CentreMark::carry_arms`]).
    fn carry_placed(&mut self, id: u64, was: ResolvedView, now: &ResolvedView, dimensions: bool) {
        let to = |p: Vec2| now.basis.dir_to_local(was.basis.dir_to_world(p));
        for dimension in self.dimensions.iter_mut().filter(|dimension| dimensions && dimension.view == id) {
            Arc::make_mut(dimension).carry(to);
        }
        // A turn on the sheet in the same edit has moved these already (`drawing.view.edit`), so both
        // pictures are turned as the view is now.
        let (was, now) = (ResolvedView { rotation: now.rotation, ..was }.drawn(), now.drawn());
        let on_sheet = |p: Vec2| now.dir_to_local(was.dir_to_world(p));
        self.move_placed_on(id, |at| on_sheet(at.into()).into());
        // A mark's arms are the sheet's axes', on a turned view too.
        for mark in self.centre_marks.iter_mut().filter(|mark| mark.view == id && mark.end_overshoot_mm.is_some()) {
            Arc::make_mut(mark).carry_arms(on_sheet);
        }
    }

    /// Slides what has a place on paper from view `id`'s centre `by` millimetres on the sheet, a dimension's
    /// placed text with it, and says whether anything has one: for a picture that moves on its centre, as a
    /// section's does when its cutting line slides past a part of the model (#32741).
    pub fn slide_placed_on(&mut self, id: u64, by: Vec2) -> bool {
        let mut any = self.move_placed_on(id, |at| (Vec2::from(at) + by).into());
        // A dimension's text is placed on the view's own axes, before the view's turn on its sheet.
        let own = self.resolve_view(id).map_or(by, |view| view.basis.dir_to_local(view.drawn().dir_to_world(by)));
        for dimension in self.dimensions.iter_mut().filter(|dimension| dimension.view == id && matches!(dimension.text, TextPlace::At(_))) {
            any = true;
            if let TextPlace::At(at) = &mut Arc::make_mut(dimension).text {
                *at = (Vec2::from(*at) + own).into();
            }
        }
        any
    }

    /// Moves the notes, balloons, feature control frames, datum features, weld annotations and placed
    /// symbols on view `id` by `to`, and says whether there are any: their places, a balloon's tip and a face's leader end are
    /// paper offsets from the view's centre. The one list of what has such a place, for a view turned on its
    /// sheet, one shown from behind and one whose picture slides on its centre
    /// ([`Drawing::slide_placed_on`]). A note or a symbol on the sheet stays; a symbol keeps its own angle.
    pub fn move_placed_on(&mut self, id: u64, to: impl Fn([f64; 2]) -> [f64; 2]) -> bool {
        let mut any = false;
        for note in self.notes.iter_mut().filter(|note| note.anchor.view() == Some(id)) {
            any = true;
            let note = Arc::make_mut(note);
            note.at = to(note.at);
        }
        for balloon in self.balloons.iter_mut().filter(|balloon| balloon.view == id) {
            any = true;
            let balloon = Arc::make_mut(balloon);
            balloon.at = to(balloon.at);
            balloon.tip = balloon.tip.map(&to);
        }
        // A face's leader, and an axis's picked by its wall, ends at a place on paper from the view's centre too.
        let move_end = |controls: &mut Controls| {
            if let Controls::Face { end, .. } | Controls::Axis(AxisPick::Face { end, .. }) = controls {
                *end = to(*end);
            }
        };
        for frame in self.feature_frames.iter_mut().filter(|frame| frame.view == id) {
            any = true;
            let frame = Arc::make_mut(frame);
            frame.at = to(frame.at);
            move_end(&mut frame.controls);
        }
        for datum in self.datum_features.iter_mut().filter(|datum| datum.view == id) {
            any = true;
            let datum = Arc::make_mut(datum);
            datum.at = to(datum.at);
            move_end(&mut datum.controls);
        }
        for weld in self.weld_annotations.iter_mut().filter(|weld| weld.view == id) {
            any = true;
            let weld = Arc::make_mut(weld);
            weld.at = to(weld.at);
            move_end(&mut weld.controls);
        }
        for placed in self.placed_symbols.iter_mut().filter(|placed| placed.anchor.view() == Some(id)) {
            any = true;
            let placed = Arc::make_mut(placed);
            placed.at = to(placed.at);
        }
        any
    }

    /// Where view `id` is in [`Drawing::views`].
    pub fn view_index(&self, id: u64) -> Option<usize> {
        self.views.binary_search_by_key(&id, |v| v.id).ok()
    }

    /// Only a section can choose this. Offset legs share a common pattern phase.
    pub fn hatch_thin_faces(&self, id: u64) -> Option<bool> {
        match &self.view(id)?.kind {
            ViewKind::Section { line, .. } if line.kind() != SectionKind::Offset => Some(self.thin_section_hatches.contains(&HatchedSection(id))),
            _ => None,
        }
    }

    /// Where section view `id` puts its cut faces, when it shows them alone ([`CutOnly`]).
    pub fn cut_only(&self, id: u64) -> Option<CutOnly> {
        self.cut_only_sections.get(&HatchedSection(id)).copied()
    }

    /// Whether view `id` is a section turned into its parent view, which it stays in.
    pub fn is_revolved(&self, id: u64) -> bool {
        self.cut_only(id) == Some(CutOnly::Revolved)
    }

    /// Whether `view` draws its label, when that is shown: it needs its letter ([`Self::needs_letter`]),
    /// or it needs none and is given a title ([`ViewLabel::title`]).
    pub fn draws_label(&self, view: &View) -> bool {
        self.needs_letter(view) || view.label.as_ref().is_some_and(ViewLabel::is_title)
    }

    /// Whether `view`'s label names it ([`View::needs_letter`]): never a revolved section, which sits at
    /// its cutting line, so there is nothing to find by a letter.
    pub fn needs_letter(&self, view: &View) -> bool {
        view.needs_letter() && !self.is_revolved(view.id)
    }

    /// The rules of a section view that shows its cut faces alone. A revolved one is part of its
    /// parent's picture, so it draws the parent's parts, in the parent's state and size.
    fn check_cut_only(&self, id: u64, only: CutOnly) -> Result<()> {
        let Some((view, ViewKind::Section { parent, line })) = self.view(id).map(|view| (view, &view.kind)) else {
            return Err(DocError::Invalid(format!("only a section view can show its cut faces alone, and {} is not one", ids::encode(id))));
        };
        let what = only.name();
        require(line.kind() == SectionKind::Full, || format!("a {what} section has a straight cutting line, of kind full"))?;
        if only == CutOnly::Removed {
            return Ok(());
        }
        require(self.view(*parent).is_some_and(|parent| parent.sheet == view.sheet), || {
            "a revolved section is drawn in its parent view, so it stays on its parent's sheet".into()
        })?;
        require(view.rotation == 0.0, || "a revolved section is turned about its cutting line only: it has no rotation of its own".into())?;
        let own = &view.settings;
        let set = [
            ("scale", own.scale.is_some()),
            ("source", own.occurrences.is_some()),
            ("hide", own.hide.is_some()),
            ("hide_bodies", own.hide_bodies.is_some()),
            ("shows", own.shows.is_some()),
            ("exploded", own.exploded.is_some()),
            ("pose", own.pose.is_some()),
            ("configuration", own.configuration.is_some()),
        ];
        match set.into_iter().find(|(_, set)| *set) {
            Some((name, _)) => Err(DocError::Invalid(format!("a revolved section is drawn in its parent view, so it takes `{name}` from it"))),
            None => Ok(()),
        }
    }

    /// The views' rules (the module's notes).
    pub(super) fn check_views(&self) -> Result<()> {
        require(self.views.len() <= MAX_VIEWS, || format!("a drawing has at most {MAX_VIEWS} views"))?;
        // In id order, so each view after this is found by halves.
        require(in_id_order(&self.views, |v| v.id), || "a drawing lists its views by id".into())?;
        for &HatchedSection(id) in &self.thin_section_hatches {
            require(matches!(self.view(id).map(|v| &v.kind), Some(ViewKind::Section { .. })), || {
                format!("only a section view can hatch thin faces, and {} is not one", ids::encode(id))
            })?;
        }
        for (&HatchedSection(id), &only) in &self.cut_only_sections {
            self.check_cut_only(id, only)?;
        }
        let mut broken = Vec::new();
        for view in &self.views {
            self.check_view(view).map_err(|e| DocError::Invalid(format!("view {}: {e}", ids::encode(view.id))))?;
            if view.breaks.is_some() {
                broken.push(view.id);
            }
        }
        self.check_broken_view_contents(broken)
    }

    fn check_view(&self, view: &View) -> Result<()> {
        let on = |sheet: u64| format!("it is on sheet {}, which the drawing doesn't have", ids::encode(sheet));
        require(self.sheets.iter().any(|s| s.id == view.sheet), || on(view.sheet))?;
        let percent = view.reference_shown_percent;
        require(percent.is_finite() && (0.0..=MAX_REFERENCE_SHOWN_PERCENT).contains(&percent), || {
            format!("its reference_shown_percent is 0 to {MAX_REFERENCE_SHOWN_PERCENT}")
        })?;
        if let Some(rule) = &view.centre_marks {
            require(rule.exclude.len() <= MAX_MARK_EXCLUSIONS, || format!("a view has at most {MAX_MARK_EXCLUSIONS} centre mark exclusions"))?;
            let mut seen = BTreeSet::new();
            for edge in &rule.exclude {
                check_edge(edge)?;
                require(seen.insert((&edge.body, edge.origin_feature, &edge.path, &edge.name)), || "a centre mark exclusion is listed twice".into())?;
            }
            rule.kinds.as_ref().map_or(Ok(()), super::auto_marks::AutoKinds::check)?;
        }
        let place = match view.place {
            ViewPlace::At([x, y]) => is_paper_coordinate(x) && is_paper_coordinate(y),
            ViewPlace::Aligned(along) => is_paper_coordinate(along),
        };
        require(place, || format!("its place is at most {MAX_SIDE_MM} mm from the sheet's origin"))?;
        // Refused, not rounded, as a turn out of range is: every turn the edit keeps passes as saved.
        require(view.rotation == kept_turn(view.rotation), || "its rotation is 0 up to 360 degrees, kept to 0.01°".into())?;
        let apart = view.rotation == 0.0 || matches!(view.place, ViewPlace::At(_));
        require(apart, || "a turned view is placed at a point: it no longer lines up with its parent".into())?;
        check_occurrence_paths(view.settings.occurrences.as_deref().unwrap_or_default(), view.settings.hide.as_deref().unwrap_or_default())?;
        check_hidden_bodies(view.settings.hide_bodies.as_deref().unwrap_or_default())?;
        view.settings.pose.as_ref().map_or(Ok(()), check_pose)?;
        view.settings.overlays.as_deref().map_or(Ok(()), check_overlays)?;
        self.check_view_breaks(view)?;
        let name = view.name.len() <= MAX_VIEW_NAME_BYTES && !view.name.chars().any(char::is_control) && view.name.trim() == view.name;
        require(name, || format!("its name is one line of at most {MAX_VIEW_NAME_BYTES} bytes, with no space at either end"))?;
        if let Some(label) = &view.label {
            let letter = if label.is_title() {
                !view.needs_letter()
            } else {
                label.letter.len() <= MAX_LETTERS && label.letter.bytes().all(|b| b.is_ascii_uppercase())
            };
            require(letter, || "its letter is one to three capital letters A to Z, or none on a view that needs none (a title)".into())?;
            let checked = [label.words.check(), label.scale_words.check(), check_label(&label.name)];
            checked.into_iter().collect::<std::result::Result<(), _>>().map_err(|e| DocError::Invalid(e.to_string()))?;
            let offset = label.offset.is_none_or(|[x, y]| is_paper_coordinate(x) && is_paper_coordinate(y));
            require(offset, || format!("its label's offset is at most {MAX_SIDE_MM} mm from the view's centre"))?;
        }
        match &view.kind {
            ViewKind::Base { source, view: direction } => {
                self.check_unparented(view, *source)?;
                direction.basis().map(|_| ()).map_err(|e| DocError::Invalid(e.to_string()))
            }
            ViewKind::Flat { source, body, .. } => {
                self.check_unparented(view, *source)?;
                check_flat_body(body)
            }
            ViewKind::Projected { parent, .. } => {
                self.chain_of(view.id)?;
                self.can_project_from(*parent)?;
                let parent = self.view(*parent);
                let lined_up = matches!(view.place, ViewPlace::Aligned(_));
                require(!lined_up || parent.map(|p| p.sheet) == Some(view.sheet), || {
                    "a view lined up with its parent is on its parent's sheet".into()
                })?;
                // Lined up, both draw the model's box middle on one line: a turned box's isn't.
                require(!lined_up || parent.is_some_and(|p| p.rotation == 0.0), || "a view lined up with its parent: its parent isn't turned".into())
            }
            ViewKind::Section { parent, .. } => {
                self.chain_of(view.id)?;
                self.can_section(*parent)?;
                require(matches!(view.place, ViewPlace::At(_)), || "a section view is placed at a point: it has no side to line up on".into())
            }
            ViewKind::Pictorial { parent, axonometry, .. } => {
                self.chain_of(view.id)?;
                self.can_project_from(*parent)?;
                // The rule the view resolves with. Whether its corner has a horizontal depends only on
                // the axonometry, not on the parent or the diagonal, so one unit frame decides it.
                pictorial_basis(&NamedView::Front.basis(), (1.0, 1.0), self.projection, *axonometry)?;
                require(matches!(view.place, ViewPlace::At(_)), || "a pictorial view is placed at a point: it isn't lined up with its parent".into())
            }
            ViewKind::Auxiliary { parent, toward } => {
                self.chain_of(view.id)?;
                self.can_project_from(*parent)?;
                self.drawn_on_unturned(*parent)?;
                // A unit, as the command makes it, or near one: never so short that no fold is found.
                let unit = toward.iter().all(|c| c.is_finite() && c.abs() <= 1.0) && toward.iter().any(|c| c.abs() >= 0.5);
                require(unit, || {
                    "an auxiliary view's toward is a direction of about unit length: each number at most 1 either way, one at least 0.5".into()
                })?;
                require(matches!(view.place, ViewPlace::At(_)), || "an auxiliary view is placed at a point: it isn't lined up with its parent".into())
            }
            ViewKind::Looking { parent, toward, look } => {
                self.chain_of(view.id)?;
                self.can_project_from(*parent)?;
                self.drawn_on_unturned(*parent)?;
                let unit = |v: &[f64]| v.iter().all(|c| c.is_finite() && c.abs() <= 1.0) && v.iter().any(|c| c.abs() >= 0.5);
                require(unit(toward) && unit(look), || {
                    "a view looking along a reference has a toward and a look of about unit length: each number at most 1 either way, one at least 0.5".into()
                })?;
                // The rule the view resolves with: a look the parent's frame can't hold up is refused here.
                looking_basis(&NamedView::Front.basis(), *look)?;
                require(matches!(view.place, ViewPlace::At(_)), || {
                    "a view looking along a reference is placed at a point: it isn't lined up with its parent".into()
                })
            }
            ViewKind::Detail { parent, boundary, .. } => {
                self.chain_of(view.id)?;
                self.can_detail(*parent)?;
                self.drawn_on_unturned(*parent)?;
                // Its region is saved on its parent's unturned plane, so it draws on unturned axes.
                require(view.rotation == 0.0, || "not supported yet: a turned detail view".into())?;
                boundary.geometry()?;
                require(view.settings.scale.is_some(), || "a detail view has a scale of its own".into())?;
                require(matches!(view.place, ViewPlace::At(_)), || "a detail view is placed at a point: it isn't lined up with its parent".into())
            }
        }
    }

    /// Temporary presentation limits until each dependent mark has a break-aware layout.
    fn check_view_breaks(&self, view: &View) -> Result<()> {
        if view.breaks.is_none() {
            return Ok(());
        }
        let resolved = self.resolve_view(view.id)?;
        view.break_map(resolved.scale.value)?;
        let lines_only = |style: VisualStyle| matches!(style, VisualStyle::Visible | VisualStyle::VisibleHidden);
        require(lines_only(resolved.visual_style.value) && lines_only(resolved.reference_style.value), || {
            "not supported yet: broken views with shading".into()
        })?;
        require(resolved.overlays.value.is_empty(), || "not supported yet: overlays on a broken view".into())?;
        require(view.centre_marks.is_none(), || "not supported yet: automatic centre marks on a broken view".into())
    }

    /// Walk annotation and child records once, even when a drawing contains many broken views.
    fn check_broken_view_contents(&self, broken: Vec<u64>) -> Result<()> {
        if broken.is_empty() {
            return Ok(());
        }
        let marked_child = self.views.iter().any(|child| {
            matches!(child.kind, ViewKind::Section { .. } | ViewKind::Detail { .. })
                && child.kind.parent().is_some_and(|id| broken.binary_search(&id).is_ok())
        });
        require(!marked_child, || "not supported yet: a section trace or detail marker on a broken parent view".into())?;
        let mapped = self.dimensions.iter().filter(|dimension| broken.binary_search(&dimension.view).is_ok()).all(|dimension| {
            // Each of these is laid out between its anchors, which the break moves with the
            // geometry; a shaft's length between its end faces and its diameter between its
            // silhouettes are among them. An angle is laid out on its two edges' lines, which a
            // break moves without turning while neither crosses it at a slant: the commands that
            // add a dimension or a break check that on the model (#34337).
            matches!(
                dimension.kind,
                DimensionKind::Linear { .. }
                    | DimensionKind::Length { .. }
                    | DimensionKind::Angle { .. }
                    | DimensionKind::Faces { .. }
                    | DimensionKind::Silhouettes { .. }
                    | DimensionKind::Cylinder { .. }
            )
        });
        require(mapped, || "not supported yet: a radial, sphere, cone, chain, baseline or ordinate dimension on a broken view".into())?;
        let mut contents = self.with_contents(broken);
        contents.views.clear();
        contents.dimensions.clear();
        require(contents.is_empty(), || {
            "a broken view can only have linear and angle dimensions for now: remove its other annotations and sketches first".into()
        })
    }

    /// Whether a view can be made from view `parent`, the one rule a new view, a saved one and a
    /// preview of one keep: `parent` is one of the drawing's views, its chain of parents has room for
    /// one more view ([`MAX_VIEW_DEPTH`]), and it isn't a pictorial view or made from a flat pattern
    /// view (neither supported yet; a flat pattern's plane isn't a model view, #13030).
    pub fn can_project_from(&self, parent: u64) -> Result<()> {
        self.can_make_from(parent)?;
        // Its box is its cut faces', so nothing made beside it would line up with the part.
        require(self.cut_only(parent).is_none(), || {
            "not supported yet: a view made from a revolved or removed section, other than a detail view".into()
        })
    }

    /// [`Self::can_project_from`], whether or not `parent` shows its cut faces alone: a detail view only
    /// enlarges what its parent draws.
    fn can_make_from(&self, parent: u64) -> Result<()> {
        let chain = self.chain_of(parent)?;
        require(chain.len() < MAX_VIEW_DEPTH, || format!("a chain of views is at most {MAX_VIEW_DEPTH} views"))?;
        let pictorial = matches!(chain.first().map(|view| &view.kind), Some(ViewKind::Pictorial { .. }));
        require(!pictorial, || "not supported yet: a view projected from a pictorial view".into())?;
        let flat = matches!(chain.last().map(|end| &end.kind), Some(ViewKind::Flat { .. }));
        require(!flat, || "not supported yet: a view made from a flat pattern view".into())?;
        let detail = matches!(chain.first().map(|view| &view.kind), Some(ViewKind::Detail { .. }));
        require(!detail, || "not supported yet: a view made from a detail view".into())
    }

    /// Whether a detail view can be made of view `parent`: one a view can be made from
    /// ([`Self::can_project_from`]). A detail of a section view keeps its cut ([`Self::resolve_view`]).
    /// One of a pictorial view is refused in its own words: nothing is projected from it.
    pub fn can_detail(&self, parent: u64) -> Result<()> {
        let pictorial = matches!(self.view(parent).map(|view| &view.kind), Some(ViewKind::Pictorial { .. }));
        require(!pictorial, || "not supported yet: a detail view of a pictorial view; one of a base view that looks the same way works".into())?;
        self.can_make_from(parent)
    }

    /// Whether a section view can be made of view `parent`: one a view can be made from
    /// ([`Self::can_project_from`]), but not a turned view yet, on whose paper its line is drawn.
    pub fn can_section(&self, parent: u64) -> Result<()> {
        self.can_project_from(parent)?;
        self.drawn_on_unturned(parent)
    }

    /// Whether a section, auxiliary, looking or detail view can be made from view `parent`: its cutting line,
    /// its side or its region is drawn on the parent's paper, which a turned parent turns, so not from a
    /// turned view yet.
    fn drawn_on_unturned(&self, parent: u64) -> Result<()> {
        let turned = self.view(parent).is_some_and(|p| p.rotation != 0.0);
        require(!turned, || "not supported yet: a section, auxiliary, looking or detail view of a turned view".into())
    }

    /// The rules of a view that ends a chain, a base or flat pattern view: it draws one of the
    /// drawing's sources, has a scale of its own or its sheet's, and is placed at a point.
    fn check_unparented(&self, view: &View, source: u64) -> Result<()> {
        let what = view.kind.unparented().unwrap_or("a view");
        let drawn = || format!("it draws source {}, which the drawing doesn't have", ids::encode(source));
        require(self.sources.iter().any(|s| s.id == source), drawn)?;
        require(view.settings.scale.or(self.own_scale(view.sheet)).is_some(), || format!("{what} has a scale"))?;
        require(matches!(view.place, ViewPlace::At(_)), || format!("{what} is placed at a point: it has no parent to line up with"))
    }

    /// View `id` as it draws: its base view's source, its basis turned down its chain of parents
    /// ([`Beside::basis`] and [`auxiliary_basis`], in the drawing's projection; [`CuttingLine::basis`]
    /// at a section view), and each setting from the nearest view of the chain that sets it, then the
    /// default. Its scale comes after its chain's from the sheet its base view is on, so a view
    /// projected onto another sheet keeps its parent's size. A section view, and a detail of one, also
    /// gives its cut. One rule for every reader of a view.
    pub fn resolve_view(&self, id: u64) -> Result<ResolvedView> {
        let chain = self.chain_of(id)?;
        let (source, mut basis, flat) = match chain.last().map(|end| &end.kind) {
            Some(ViewKind::Base { source, view: direction }) => (*source, direction.basis().map_err(|e| DocError::Invalid(e.to_string()))?, None),
            // A flat lies on its own plane, so the turn alone says which way it looks.
            Some(ViewKind::Flat { source, body, turn }) => (*source, turn.basis(), Some(FlatOf { body: body.clone(), turn: *turn })),
            _ => return Err(DocError::Invalid(format!("view {} has no base view", ids::encode(id)))),
        };
        let mut cut = None;
        let mut detail = None;
        // A detail draws a region of its parent as the parent draws it, so a detail of a section view
        // keeps the section's cut (#30348).
        let detailed = match chain.first().map(|view| &view.kind) {
            Some(ViewKind::Detail { parent, .. }) => Some(*parent),
            _ => None,
        };
        // The cut of the view just above in the chain, when that is a section view.
        let mut section_above: Option<Cut> = None;
        for view in chain.iter().rev() {
            let parent_cut = section_above.take();
            match &view.kind {
                ViewKind::Base { .. } | ViewKind::Flat { .. } => {}
                // The parent's basis: only the view itself shows the region.
                ViewKind::Detail { boundary, .. } => detail = (view.id == id).then(|| boundary.geometry()).transpose()?,
                ViewKind::Projected { side, .. } => basis = Beside::Side(*side).basis(&basis, self.projection, Axonometry::Isometric)?,
                ViewKind::Pictorial { diagonal, axonometry, .. } => {
                    basis = Beside::Diagonal(*diagonal).basis(&basis, self.projection, *axonometry)?
                }
                ViewKind::Section { line, .. } => {
                    let parent = basis;
                    basis = line.basis(&parent)?;
                    // Only the view itself and a detail of it are cut: a view projected from a section view isn't.
                    let whole = Cut { line: line.clone(), parent, hatch_thin_faces: false, faces_only: None };
                    cut = (view.id == id || detailed == Some(view.id)).then(|| Cut {
                        hatch_thin_faces: self.hatch_thin_faces(view.id).unwrap_or(false),
                        faces_only: self
                            .cut_only(view.id)
                            .map(|place| CutFaceView { place, parent_cut: parent_cut.filter(|_| place == CutOnly::Revolved).map(Arc::new) }),
                        ..whole.clone()
                    });
                    section_above = Some(whole);
                }
                ViewKind::Auxiliary { toward: [x, y], .. } => basis = auxiliary_basis(&basis, Vec2::new(*x, *y), self.projection)?,
                ViewKind::Looking { look, .. } => basis = looking_basis(&basis, *look)?,
            }
        }
        let sheet_scale = || chain.last().and_then(|base| self.own_scale(base.sheet)).map(|value| Setting { value, set_by: SetBy::Sheet });
        let scale =
            inherited(&chain, |s| s.scale).or_else(sheet_scale).ok_or_else(|| DocError::Invalid(format!("view {} has no scale", ids::encode(id))))?;
        let defaults = ViewSettings::default();
        let sheet = chain.first().and_then(|view| self.sheets.iter().find(|sheet| sheet.id == view.sheet));
        let line_group = inherited(&chain, |s| s.line_group).unwrap_or(match sheet.and_then(|sheet| sheet.line_group) {
            Some(value) => Setting { value, set_by: SetBy::Sheet },
            None => Setting { value: self.line_group, set_by: SetBy::Drawing },
        });
        Ok(ResolvedView {
            source,
            basis,
            cut,
            scale,
            visual_style: or_default(&chain, |s| s.visual_style, defaults.visual_style),
            reference_style: or_default(&chain, |s| s.reference_style, defaults.reference_style),
            reference_hides_model: or_default(&chain, |s| s.reference_hides_model, defaults.reference_hides_model),
            tangent_edges: inherited(&chain, |s| s.tangent_edges).unwrap_or(match self.tangent_edges {
                Some(value) => Setting { value, set_by: SetBy::Drawing },
                None => Setting { value: defaults.tangent_edges, set_by: SetBy::Default },
            }),
            occurrences: or_default(&chain, |s| s.occurrences.clone().map(Some), None),
            hide: or_default(&chain, |s| s.hide.clone().map(Some), None),
            hide_bodies: or_default(&chain, |s| s.hide_bodies.clone().map(Some), None),
            shows: or_default(&chain, |s| s.shows, Shows::All),
            line_group,
            line_weights: sheet.map_or(self.line_weights, |sheet| sheet.line_weights.over(self.line_weights)),
            reference_shown_percent: chain.first().map_or(0.0, |view| view.reference_shown_percent),
            exploded: or_default(&chain, |s| s.exploded, Exploded::Assembled),
            pose: or_default(&chain, |s| s.pose.clone(), Pose::Designed),
            overlays: or_default(&chain, |s| s.overlays.clone(), Arc::from([])),
            configuration: or_default(&chain, |s| s.configuration, ViewConfiguration::Active),
            flat,
            detail,
            border: matches!(chain.first().map(|view| &view.kind), Some(ViewKind::Detail { border: true, .. })),
            // The view's own, as its cut is: the views made from it aren't turned.
            rotation: chain.first().map_or(0.0, |view| view.rotation),
            breaks: chain.first().and_then(|view| view.breaks.clone()),
        })
    }

    /// Where view `id`'s centre sits on its sheet, in paper millimetres. A view placed at a point
    /// is there. One lined up with its parent takes its own place along the free axis and its
    /// parent's centre across it ([`ProjectedSide::on_free_axis`]): both draw the same model, so
    /// their extents share that axis's middle, and they line up whatever their scales. A revolved
    /// section ([`CutOnly::Revolved`]) is drawn on its parent's paper, so its parent's centre is its
    /// own, whatever place it was saved with: where its cut faces fall from there is the model's to say.
    pub fn view_centre(&self, id: u64) -> Result<Vec2> {
        let mut centre = Vec2::ZERO;
        // From the base view down to this one, each lined up with the one before or placed apart.
        for view in self.chain_of(id)?.iter().rev() {
            centre = match (view.place, &view.kind) {
                (_, ViewKind::Section { .. }) if self.is_revolved(view.id) => centre,
                (ViewPlace::At([x, y]), _) => Vec2::new(x, y),
                (ViewPlace::Aligned(along), ViewKind::Projected { side, .. }) => side.on_free_axis(centre, along),
                (
                    ViewPlace::Aligned(_),
                    ViewKind::Base { .. }
                    | ViewKind::Flat { .. }
                    | ViewKind::Section { .. }
                    | ViewKind::Pictorial { .. }
                    | ViewKind::Auxiliary { .. }
                    | ViewKind::Looking { .. }
                    | ViewKind::Detail { .. },
                ) => {
                    return Err(DocError::Invalid(format!("{} view {} isn't placed at a point", view.kind.name(), ids::encode(view.id))));
                }
            };
        }
        Ok(centre)
    }

    /// Moves view `id` across its sheet to `to`, one rule for a drag and its preview (which runs it on
    /// a copy of the drawing). A view lined up with its parent takes only its free axis, and with
    /// `break_alignment` is placed apart there, with its letter ([`Self::give_letter`]); a view placed
    /// at a point goes there. The views lined up with it follow by [`Self::view_centre`]'s rule, with
    /// no change to their records. Answers the views that moved: it, then those lined up with it whose
    /// centres changed, in id order.
    pub fn move_view(&mut self, id: u64, to: Vec2, break_alignment: bool) -> Result<Vec<u64>> {
        let unknown = || DocError::Unknown(format!("view {}", ids::encode(id)));
        let at = self.view_index(id).ok_or_else(unknown)?;
        require(!self.is_revolved(id), || "a revolved section stays at its cutting line: move its parent view, or the line itself".into())?;
        let lined = self.lined_up_with(id);
        let centres = |d: &Drawing| lined.iter().map(|v| d.view_centre(*v).ok()).collect::<Vec<_>>();
        let before = centres(self);
        let view = Arc::make_mut(self.views.get_mut(at).ok_or_else(unknown)?);
        view.place = match (view.place, &view.kind) {
            (ViewPlace::Aligned(_), ViewKind::Projected { side, .. }) if !break_alignment => ViewPlace::Aligned(side.along(to)),
            _ => ViewPlace::At([to.x, to.y]),
        };
        // Placed apart, it needs a letter: the drag and its preview show the same label.
        self.give_letter(id)?;
        let went = lined.iter().zip(before.into_iter().zip(centres(self))).filter(|(_, (b, a))| b != a).map(|(v, _)| *v);
        Ok(std::iter::once(id).chain(went).collect())
    }

    /// The view `object` sits on, which a move of the view takes it along with: a dimension's, a
    /// balloon's, a centre mark's, line's or circle's, a GD&T frame's or datum feature's, a weld
    /// symbol's, a note's or placed symbol's anchored to a view, and a view's sketch. None for a view and for what is placed
    /// on the sheet.
    pub fn view_under(&self, object: u64) -> Option<u64> {
        self.dimension(object)
            .map(|d| d.view)
            .or_else(|| self.balloons.by_id(object).map(|b| b.view))
            .or_else(|| self.centre_mark(object).map(|m| m.view))
            .or_else(|| self.centre_line(object).map(|l| l.view))
            .or_else(|| self.centre_circle(object).map(|c| c.view))
            .or_else(|| self.feature_frame(object).map(|f| f.view))
            .or_else(|| self.datum_feature(object).map(|f| f.view))
            .or_else(|| self.weld_annotation(object).map(|w| w.view))
            .or_else(|| self.notes.by_id(object).and_then(|n| n.anchor.view()))
            .or_else(|| self.placed_symbols.by_id(object).and_then(|p| p.anchor.view()))
            .or_else(|| self.sketches.iter().find(|sketch| sketch.id == object).and_then(|sketch| sketch.owner.view()))
    }

    /// Whether `object` is one a move never takes by itself, as `drawing.object.move` refuses it: a
    /// centre mark, line or circle sits on what it marks, and a sketch or a fill moves by editing it.
    /// One on a view still goes with its view ([`Self::view_under`]).
    pub fn never_moved_alone(&self, object: u64) -> bool {
        self.centre_mark(object).is_some()
            || self.centre_line(object).is_some()
            || self.centre_circle(object).is_some()
            || self.sketches.iter().any(|sketch| sketch.id == object)
            || self.fills.iter().any(|fill| fill.id == object)
    }

    /// View `id` placed apart at `to`, and the views lined up with it where they keep their places
    /// beside it, each moved along its free axis as `id` moved: it first, then them in id order. The
    /// places for a view and its line-up put on another sheet, or copied there.
    pub fn places_beside(&self, id: u64, to: Vec2) -> Result<Vec<(u64, ViewPlace)>> {
        let by = to - self.view_centre(id)?;
        let lined = self.lined_up_with(id).into_iter().filter_map(|v| match self.view(v).map(|view| (view.place, &view.kind)) {
            Some((ViewPlace::Aligned(along), ViewKind::Projected { side, .. })) => Some((v, ViewPlace::Aligned(along + side.along(by)))),
            Some((ViewPlace::At(at), ViewKind::Section { .. })) => Some((v, ViewPlace::At((Vec2::from(at) + by).into()))),
            _ => None,
        });
        Ok(std::iter::once((id, ViewPlace::At([to.x, to.y]))).chain(lined).collect())
    }

    /// The views from `id` up to its base view, nearest first ([`chain`]).
    fn chain_of(&self, id: u64) -> Result<Vec<&View>> {
        chain(id, |id| self.view(id))
    }

    /// Gives view `id` its letter when it needs one ([`View::needs_letter`]) and has none (or a title),
    /// or holds one another view holds (a copy): the next of [`ViewLetters::next`], the one rule every
    /// command that places or lines up a view calls. Its label's words, name and place are kept; a
    /// title's letter is shown from then on, and taken back when the view is lined up again
    /// ([`ViewLabel::titled`]). Nothing for a view the drawing hasn't.
    pub fn give_letter(&mut self, id: u64) -> Result<()> {
        let Some(view) = self.view(id) else { return Ok(()) };
        // Lined up again, a label that began as a title gives its letter up and is one again.
        if !view.needs_letter() && view.label.as_ref().is_some_and(|label| label.titled && !label.is_title()) {
            let Some(label) = self.view_index(id).and_then(|at| self.views.get_mut(at)).map(Arc::make_mut).and_then(|view| view.label.as_mut())
            else {
                return Ok(());
            };
            label.letter.clear();
            label.show_letter = false;
            return Ok(());
        }
        let held = |letter: &str| self.views.iter().any(|other| other.id != id && other.label.as_ref().is_some_and(|label| label.letter == letter));
        if !self.needs_letter(view) || view.label.as_ref().is_some_and(|label| !label.is_title() && !held(&label.letter)) {
            return Ok(());
        }
        let mut given = self.view_letters;
        let letter = given.next(self.views.iter().filter_map(|v| v.label.as_ref()).map(|label| label.letter.as_str()))?;
        let Some(view) = self.view_index(id).and_then(|at| self.views.get_mut(at)).map(Arc::make_mut) else { return Ok(()) };
        match &mut view.label {
            Some(label) => {
                label.show_letter |= label.is_title();
                label.letter = letter;
            }
            None => view.label = Some(ViewLabel::given(letter)),
        }
        self.view_letters = given;
        Ok(())
    }

    /// Names detail view `id`'s label the built-in [`DETAIL_WORDS`] in place of the built-in
    /// [`VIEW_WORDS`], as ISO 128-30 names a detail (`DETAIL A`); a label with words of its own,
    /// typed, keeps them.
    pub fn name_detail(&mut self, id: u64) {
        let Some(view) = self.view_index(id).and_then(|at| self.views.get_mut(at)) else { return };
        if !matches!(view.kind, ViewKind::Detail { .. }) {
            return;
        }
        if let Some(label) = Arc::make_mut(view).label.as_mut().filter(|label| label.words.message() == Some(VIEW_WORDS)) {
            label.words = PaperText::built_in(DETAIL_WORDS);
        }
    }

    /// What view `id`'s label reads, a line for each part shown: its words and letter (`VIEW B`) and
    /// its turn when it gives it ([`View::shows_turn`]; `VIEW B 30°`, to two decimals at most), its name (else the view's), then its scale
    /// when that isn't its sheet's ([`Drawing::sheet_scale`]), written as the sheet's scale field writes
    /// it (`SCALE 2:1`). `words(text)` is what its words print: built-in ones in the drawing's
    /// language. A section is named by its cutting line, so its letter reads twice about a dash
    /// (`B-B`, #26386): the words a made label carries are not its name and print as none, and words
    /// of its own print before it. A title prints no letter. None when it draws no label: it has
    /// none, doesn't need one and isn't a title ([`Self::draws_label`]), is hidden, or shows no part.
    pub fn label_text(&self, id: u64, words: &dyn Fn(&PaperText) -> Cow<'_, str>) -> Option<String> {
        let view = self.view(id).filter(|view| self.draws_label(view))?;
        let label = view.label.as_ref().filter(|label| label.shown)?;
        let after = |text: &PaperText, what: String| {
            let printed = words(text);
            if printed.is_empty() { what } else { format!("{printed} {what}") }
        };
        let scale = self.resolve_view(id).ok().map(|resolved| resolved.scale.value).filter(|scale| self.sheet_scale(view.sheet) != Some(*scale));
        // Its numbers with the drawing's decimal mark, its profile's.
        let marker = self.decimal_marker();
        let turn = view.shows_turn().then(|| format!("{}°", format!("{:.2}", view.rotation).trim_end_matches('0').trim_end_matches('.')));
        let turn = turn.map(|turn| marker.written(&turn).into_owned());
        let letter = label.show_letter.then(|| view.called(words)).flatten();
        let lines: Vec<String> = [
            match (letter, turn) {
                (Some(letter), Some(turn)) => Some(format!("{letter} {turn}")),
                (letter, turn) => letter.or(turn),
            },
            // The label's own name line, else the view's name (#24734).
            [&label.name, &view.name].into_iter().find(|name| !name.is_empty()).cloned(),
            scale.filter(|_| label.show_scale).map(|scale| after(&label.scale_words, marker.written(&scale.to_string()).into_owned())),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// The scale set on sheet `sheet` ([`super::Sheet::scale`]).
    pub fn own_scale(&self, sheet: u64) -> Option<Scale> {
        self.sheets.iter().find(|s| s.id == sheet)?.scale
    }

    /// Gives each base and flat pattern view on sheet `sheet` that has no scale of its own the scale
    /// `scale`: the one the sheet had, when the sheet stops having one, so every view keeps its size.
    pub fn keep_scale(&mut self, sheet: u64, scale: Scale) {
        for view in self.views.iter_mut().filter(|v| v.sheet == sheet && v.kind.unparented().is_some() && v.settings.scale.is_none()) {
            Arc::make_mut(view).settings.scale = Some(scale);
        }
    }

    /// The scale sheet `sheet`'s views draw at, as its scale field reads it: the sheet's own
    /// ([`Drawing::own_scale`]), else ISO 5455's main scale, the one most of its base views draw at (a
    /// view at a scale of its own carries that in its label). With no base view, the one most of its
    /// views other than details draw at, and with only details, the one most of them draw at: a detail
    /// enlarges its parent, and its label always gives its scale. None when two scales are drawn by
    /// as many views, or it has no view.
    pub fn sheet_scale(&self, sheet: u64) -> Option<Scale> {
        if let Some(own) = self.own_scale(sheet) {
            return Some(own);
        }
        let on_sheet = || self.views.iter().filter(move |v| v.sheet == sheet);
        let drawn = |v: &View| self.resolve_view(v.id).ok().map(|r| r.scale.value);
        let mut base = on_sheet().filter(|v| matches!(v.kind, ViewKind::Base { .. })).peekable();
        if base.peek().is_some() {
            return most(base.map(|v| v.settings.scale));
        }
        let mut not_detail = on_sheet().filter(|v| !matches!(v.kind, ViewKind::Detail { .. })).peekable();
        if not_detail.peek().is_some() {
            return most(not_detail.map(|v| drawn(v)));
        }
        most(on_sheet().map(|v| drawn(v)))
    }
}

/// The scale more of `scales` are than any other, so neither the order the views were placed in
/// nor their ids decide it: none when there are none, when one is unknown, or when two scales are
/// as many.
fn most(scales: impl Iterator<Item = Option<Scale>>) -> Option<Scale> {
    let mut counts: Vec<(Scale, usize)> = Vec::new();
    for scale in scales {
        let scale = scale?;
        match counts.iter_mut().find(|(seen, _)| *seen == scale) {
            Some((_, count)) => *count += 1,
            None => counts.push((scale, 1)),
        }
    }
    let top = counts.iter().map(|(_, count)| *count).max()?;
    let mut tops = counts.iter().filter(|(_, count)| *count == top);
    match (tops.next(), tops.next()) {
        (Some((scale, _)), None) => Some(*scale),
        _ => None,
    }
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
