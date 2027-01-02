//! Drawing views of the session's model (W07, #5866): what a view shows and how far it reaches,
//! and where a saved view sits on its sheet (#4816). The snapshot command and saved views use it;
//! their pictures (W17b) will too.
//!
//! A view shows the bodies the design places, where its occurrences place it ([`shown`]), less what
//! it chooses to leave out ([`ShownSet::of_view`]): subtrees, and single bodies of a part ([`Filter`]).
//! By default the browser's eye counts for nothing: hiding a part in the model never changes a drawing.
//! A view set to show only what the design shows (`shows: "design"`, #22107) leaves out what the
//! browser hides too ([`DrawnView`]).
//! A body placed through a reference occurrence is a reference part: it doesn't set the view's extents
//! when model parts are there too ([`measure`]).

use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::sync::{Arc, Weak};

use cad_values::{Plane, Vec2};
use solidcraft_doc::config::RowKey;
use solidcraft_doc::drawing::cutting_line::SectionKind;
use solidcraft_doc::drawing::view::{Cut, ResolvedView, SetBy};
use solidcraft_doc::drawing::{Drawing, Sheet};
use solidcraft_doc::drawing_view::{Exploded, HiddenBody, Pose, Shows, StudyStep, ViewConfiguration};
use solidcraft_doc::sheet::BendWords;
use solidcraft_doc::{MAX_PLACEMENT_DEPTH, MAX_PLACEMENTS, ModelBody, ModelState, ids};
use solidcraft_geom::drawing_detail::{Boundary, Shape};
use solidcraft_geom::drawing_view::{Scale, ViewFrame};
use solidcraft_geom::{Aabb2, EPS};
use solidcraft_kernel::hlr::Source;
use solidcraft_render::VisualStyle;

use crate::mesh_lines::EdgeClip;
use crate::occurrences::DesignHidden;
use crate::params::bad;
use crate::{Result, Session};

#[path = "drawing_view_exact.rs"]
mod exact;
#[path = "drawing_view_hatch.rs"]
mod hatch;

/// A piece of an edge as exact segments, none where a free-form curve has no exact ones.
pub(crate) fn edge_piece_segs(piece: &solidcraft_kernel::PlanarPiece) -> Option<Vec<solidcraft_kernel::api::Seg2>> {
    hatch::piece_segs(piece, true)
}
#[cfg(test)]
pub(crate) use hatch::part_names_made;
pub(crate) use hatch::polygonal;
#[path = "drawing_view_lines.rs"]
mod lines;
#[path = "drawing_view_threads.rs"]
mod threads;

pub(crate) use exact::KeptKind;
pub use exact::{Fallback, PreparedBodies};
pub use hatch::{BodyHatch, CutFaces, FLATTEN_MM, Hatching, hatches};
pub use lines::{
    CHORD_MM, CHORD_RANGE, LineRequest, Lines, MIN_MODEL_CHORD_MM, Made, Piece, Stats, ViewLine, lines, paper_group, paper_lines, phantom_items,
};
pub(crate) use lines::{centred as centred_dashes, chain_line, flatten_paper_arc, paper_arc_fits};
pub use threads::ThreadLine;

#[path = "drawing_view_flat.rs"]
mod flat;

pub use flat::{Flat, bend_dashes_mm, bend_note_items, flat, flat_from, flat_group};
pub(crate) use flat::{hole_items, holes_fit, holes_left_out, holes_near};

/// The paper millimetres each way of a view's boundary when there's nothing to measure, round its
/// centre, so it can still be picked, moved and deleted.
pub const PLACEHOLDER_MM: f64 = 20.0;

/// How far a view reaches on its own plane, in model millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extents {
    /// The bodies' box in the plane's own coordinates ([`Plane::to_local`]).
    pub model: Aabb2,
    /// How far a curved face may lie outside its display mesh: the largest display tolerance. For a
    /// section's cut faces alone, how far a free-form edge may lie outside the box: 0 when exact.
    pub error_mm: f64,
    pub bodies: usize,
    /// The point of the plane on the view's centre, when it isn't the middle of `model`: a revolved
    /// section's, whose centre is its parent's ([`Drawing::view_centre`]).
    pub about: Option<Vec2>,
}

impl Extents {
    /// The point of the plane the view puts on its centre.
    pub fn middle(&self) -> Vec2 {
        self.about.unwrap_or_else(|| self.model.center())
    }
}

/// Why a view has nothing to measure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unmeasured {
    /// The assembly places more than a view walks, so a view of it would leave parts out.
    PastWalkLimit,
    NoBodies,
    /// The bodies of the assembly can't be placed.
    NotPlaced,
    /// The view's `source` and `hide` leave nothing, as when the occurrences it drew were deleted.
    NothingChosen,
    /// A shaded view chose bodies, but none supplied a mesh.
    TessellationFailed,
    /// The exploded view it draws is no longer in the design.
    NoExplodedView,
    /// Its joints can't be driven to the position it draws.
    NotPosed,
    /// The row of the configuration table it draws is no longer in the design.
    NoConfiguration,
    /// The row of the configuration table it draws can't be put on the design: its values don't
    /// apply (a hostile file), or a sketch would collapse with them.
    NotConfigured,
    /// A flat pattern view's body has no flat pattern ([`flat`] says why).
    NoFlat,
    /// It is a section view whose cutting line keeps none of its parts.
    CutAway,
    /// It is a section view that shows its cut faces alone, and its cutting line crosses no part.
    NotCut,
    /// It is a section view that shows its cut faces alone, and no part it crosses has any: a mesh has no
    /// faces to cut, and a cut can fail.
    NoCutFaces,
}

/// Why a choice of occurrences that draws nothing is refused.
pub const NOTHING_CHOSEN: &str = "a view must show at least one body";

impl Unmeasured {
    /// Its name in replies.
    pub fn name(self) -> &'static str {
        match self {
            Unmeasured::PastWalkLimit => "past_walk_limit",
            Unmeasured::NoBodies => "no_bodies",
            Unmeasured::NotPlaced => "not_placed",
            Unmeasured::NothingChosen => "nothing_chosen",
            Unmeasured::TessellationFailed => "tessellation_failed",
            Unmeasured::NoExplodedView => "no_exploded_view",
            Unmeasured::NotPosed => "not_posed",
            Unmeasured::NoConfiguration => "no_configuration",
            Unmeasured::NotConfigured => "not_configured",
            Unmeasured::NoFlat => "no_flat",
            Unmeasured::CutAway => "cut_away",
            Unmeasured::NotCut => "not_cut",
            Unmeasured::NoCutFaces => "no_cut_faces",
        }
    }
}

impl fmt::Display for Unmeasured {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unmeasured::PastWalkLimit => write!(
                f,
                "the assembly is deeper than {MAX_PLACEMENT_DEPTH} levels or has more than {MAX_PLACEMENTS} placements: a view of it would leave parts out"
            ),
            Unmeasured::NoBodies => f.write_str("the view's source has no bodies"),
            Unmeasured::NotPlaced => f.write_str("the assembly's bodies can't be placed"),
            Unmeasured::NothingChosen => write!(f, "{NOTHING_CHOSEN}: the occurrences it chose may have been deleted"),
            Unmeasured::TessellationFailed => f.write_str("tessellation failed for every chosen body"),
            Unmeasured::NoExplodedView => f.write_str("the exploded view it draws is no longer in the design"),
            Unmeasured::NotPosed => f.write_str("its position can't be placed"),
            Unmeasured::NoConfiguration => f.write_str("the configuration it draws is no longer in the design"),
            Unmeasured::NotConfigured => f.write_str("its configuration can't be applied to the design"),
            Unmeasured::NoFlat => f.write_str("the view's body has no flat pattern"),
            Unmeasured::CutAway => f.write_str("its cutting line keeps none of the parts"),
            Unmeasured::NotCut => f.write_str("its cutting line crosses none of the parts"),
            Unmeasured::NoCutFaces => f.write_str("none of the parts could be cut to show its cut face: a mesh has no faces to cut"),
        }
    }
}

/// One body a view shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// Its index among the world state's bodies: the body in place, with its mesh.
    pub index: usize,
    /// The occurrences that place it, from the design's root.
    pub path: Vec<u64>,
    /// Its definition's body name.
    pub body: String,
    /// It is placed through a reference occurrence ([`solidcraft_doc::Document::reference_occurrences`]).
    pub reference: bool,
    /// The view leaves its lines out, as the design hides its edge lines ([`DrawnView::edgeless`]):
    /// it still hides what is behind it.
    pub edgeless: bool,
}

/// How a view draws its two kinds of part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Styles {
    pub display: VisualStyle,
    pub reference: VisualStyle,
    pub reference_hides_model: bool,
}

impl From<&ResolvedView> for Styles {
    fn from(view: &ResolvedView) -> Styles {
        Styles { display: view.visual_style.value, reference: view.reference_style.value, reference_hides_model: view.reference_hides_model.value }
    }
}

impl Styles {
    /// Leaves out the lines of a part shaded with no lines: its picture draws it, and it still
    /// hides what lies behind it. A part shaded with its edges keeps its exact lines (visible, and
    /// hidden too for shaded with hidden edges), drawn over its picture, so where the picture's
    /// tessellated outline and the exact lines differ, the lines win.
    pub fn leave_shaded_to_pictures(&self, lines: &mut Lines) {
        let shaded = |reference: bool| (if reference { self.reference } else { self.display }) == VisualStyle::Shaded;
        lines.lines.retain(|l| !shaded(l.reference));
        lines.threads.retain(|t| !shaded(t.reference));
    }
}

/// What a view shows, worked out once per request: the world state and each body it shows, in the
/// world state's order. The extents and the lines read it.
#[derive(Clone)]
pub struct ShownSet {
    pub state: Arc<ModelState>,
    pub bodies: Vec<Shown>,
    /// Parts a section draws uncut or leaves out of a cut-only view, and why ([`measured`]).
    pub uncut: Option<String>,
    /// Only placements shown whole. A cut-only section omits them and keeps just the reason.
    uncut_placements: Vec<UncutPlacement>,
    /// In an offset section view, that a step of its line was closed, and which
    /// ([`ModelBody::section_note`]): a closed step is never silent.
    pub closed: Option<String>,
    /// In a section view, the cut bodies, by their index among the state's bodies (the
    /// ones it hatches), and how each tells its cut faces ([`CutFaces`]).
    pub cut: BTreeMap<usize, CutFaces>,
    /// Section-specific edge visibility, by body index in the state.
    section_edges: BTreeMap<usize, SectionEdges>,
    /// In a section view, what each cut body's lines name on the part it was cut from, by body index
    /// in the state ([`ShownSet::part_source`]). Shared, so a clone of the set copies no map, and one
    /// pointer wide: a view's job holds a set inside the drawing scene's `Work`, whose variants clippy keeps alike in size.
    part_names: Arc<BTreeMap<usize, Arc<hatch::PartNames>>>,
}

#[derive(Clone)]
struct UncutPlacement {
    /// Index among the section's shown bodies, as in a projected line.
    shown: usize,
    /// A failed cut's reason, or none for a mesh.
    failure: Option<String>,
}

/// Both kinds of section explain a skipped cut. Only a section that shows the
/// original body also needs its placement for the warning on the sheet.
#[derive(Default)]
struct SkippedCuts {
    meshes: usize,
    failed: usize,
    why_failed: Option<String>,
}

impl SkippedCuts {
    fn record(&mut self, failure: Option<&str>) {
        if let Some(why) = failure {
            self.failed += 1;
            self.why_failed.get_or_insert_with(|| why.to_owned());
        } else {
            self.meshes += 1;
        }
    }

    fn reason(self, whole_too: bool) -> Option<String> {
        let count = |n: usize, what: &str| if n == 1 { format!("1 {what}body is") } else { format!("{n} {what}bodies are") };
        let uncut = if whole_too { "drawn uncut" } else { "left out" };
        let meshes = (self.meshes > 0).then(|| format!("{} {uncut}: a mesh has no faces to cut", count(self.meshes, "mesh ")));
        let failed = self.why_failed.map(|why| format!("{} {uncut}: {why}", count(self.failed, "")));
        match (meshes, failed) {
            (Some(meshes), Some(failed)) => Some(format!("{meshes}; {failed}")),
            (meshes, failed) => meshes.or(failed),
        }
    }
}

/// A section's skipped placements. The total counts occurrences, even when several
/// share the same definition. Keep only a few example names for the sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UncutBodies {
    pub count: usize,
    pub names: String,
}

#[derive(Default)]
struct UncutNames<'a>(Vec<(Cow<'a, str>, usize)>);

impl<'a> UncutNames<'a> {
    fn add(&mut self, name: &'a str) {
        let name = if name.chars().any(char::is_control) {
            Cow::Owned(name.chars().filter(|c| !c.is_control()).collect::<String>())
        } else {
            Cow::Borrowed(name)
        };
        if let Some((_, n)) = self.0.iter_mut().find(|(seen, _)| *seen == name) {
            *n += 1;
        } else if self.0.len() < 3 {
            self.0.push((name, 1));
        }
    }

    fn summary(self, count: usize) -> Option<Arc<UncutBodies>> {
        if count == 0 {
            return None;
        }
        let mut names = Vec::new();
        let mut shown = 0;
        for (name, copies) in self.0 {
            let mut chars = name.chars();
            let mut label: String = chars.by_ref().take(32).collect();
            if label.trim().is_empty() || chars.next().is_some() {
                label.push('…');
            }
            names.push(if copies > 1 { format!("{label} ×{copies}") } else { label });
            shown += copies;
        }
        if shown < count {
            names.push("…".into());
        }
        Some(Arc::new(UncutBodies { count, names: names.join(", ") }))
    }
}

/// Edges of a section that draw differently from edges of a plain model view.
#[derive(Clone, Default)]
struct SectionEdges {
    /// Whole or partial edges to omit where an offset cutting line joins two cut faces.
    omitted: BTreeSet<usize>,
    partial: BTreeMap<usize, EdgeClip>,
    faces: BTreeSet<[u32; 2]>,
    /// Edges the cut left between a wall and a hatched face.
    wall_edges: Vec<usize>,
    silhouettes: Vec<solidcraft_kernel::hlr::SilhouetteClip>,
}

impl SectionEdges {
    /// A material/wall boundary draws as an ordinary model edge even where both faces have
    /// the same normal and the shaded view therefore suppresses the edge as a smooth join.
    fn show_wall_edges(&self, drawn: &mut [bool], tangent: &mut [bool]) {
        for &edge in &self.wall_edges {
            if let Some((drawn, tangent)) = drawn.get_mut(edge).zip(tangent.get_mut(edge)) {
                *drawn = true;
                *tangent = false;
            }
        }
    }
}

impl ShownSet {
    /// A detail only reports the placements whose lines survived its window. Count a
    /// placement once, even if the window kept several pieces of the same line.
    pub(crate) fn uncut_summary(&self, kept: Option<&BTreeSet<usize>>) -> (Option<String>, Option<Arc<UncutBodies>>) {
        if self.uncut_placements.is_empty() {
            return (self.uncut.clone(), None);
        }
        let mut names = UncutNames::default();
        let mut skipped = SkippedCuts::default();
        let mut count = 0;
        for part in &self.uncut_placements {
            if kept.is_none_or(|shown| shown.contains(&part.shown))
                && let Some(shown) = self.bodies.get(part.shown)
            {
                names.add(&shown.body);
                if kept.is_some() {
                    skipped.record(part.failure.as_deref());
                }
                count += 1;
            }
        }
        let reason = if kept.is_some() { skipped.reason(true) } else { self.uncut.clone() };
        (reason, names.summary(count))
    }

    /// The shown body in place.
    pub fn body(&self, shown: &Shown) -> Option<&ModelBody> {
        self.state.bodies.get(shown.index)
    }

    /// What a line of shown body `shown` (its index among [`ShownSet::bodies`]) drawing `source` names
    /// on the part: the part's own edge or face, as a pick names it and every command reads it
    /// (#33758). A section draws a cut body numbered afresh ([`hatch::PartNames`]); any other body is
    /// the part itself. `None` for a line of a cut with nothing of the part to name.
    pub fn part_source(&self, shown: usize, source: Source) -> Option<Source> {
        match self.bodies.get(shown).and_then(|b| self.part_names.get(&b.index)) {
            Some(names) => names.of(source),
            None => Some(source),
        }
    }

    /// The bodies `filter` keeps, in the same order.
    pub fn keep(mut self, filter: &Filter) -> ShownSet {
        self.bodies.retain(|b| filter.keeps(&b.path, &b.body));
        self
    }

    /// What saved view `view` shows of the set: [`ShownSet::keep`] by its [`Filter`], which a view
    /// that leaves nothing out skips. Paths no occurrence makes any more, and bodies no part has any
    /// more, match no body. A view that shows only what the design shows leaves out what the
    /// browser hides too ([`DrawnView`]), and one that follows the design's edge lines marks the
    /// bodies it draws none of ([`Shown::edgeless`]).
    pub fn of_view(&self, view: &DrawnView) -> Cow<'_, ShownSet> {
        let mut set = self.kept_by(&Filter::of_view(view));
        let edgeless = |shown: &Shown| view.edgeless.contains(&shown.body);
        if !view.edgeless.is_empty() && set.bodies.iter().any(edgeless) {
            set.to_mut().bodies.iter_mut().for_each(|shown| shown.edgeless = edgeless(shown));
        }
        set
    }

    /// What saved view `view`'s own choices keep of the set (its source, hide and hide_bodies),
    /// whatever the design hides.
    pub fn keep_own(&self, view: &ResolvedView) -> Cow<'_, ShownSet> {
        self.kept_by(&Filter::own(view))
    }

    /// [`ShownSet::keep`] by `filter`, skipped when it keeps every body.
    fn kept_by(&self, filter: &Filter) -> Cow<'_, ShownSet> {
        if filter.keeps_all() { Cow::Borrowed(self) } else { Cow::Owned(self.clone().keep(filter)) }
    }
}

/// Which bodies a view draws, built once per view and asked once per body (#22107): under a
/// `source` path (every body when there is none; `[]` only for the design's own bodies), under no
/// `hide` path, and not one of `hide_bodies`, each a body by the occurrences that place it and its
/// definition's body name, the pair [`Shown`] carries. Each of a path's heads is one look-up, so a
/// body costs at most 64 of them however many paths there are, and one more for its name.
#[derive(Debug, Default)]
pub struct Filter<'a> {
    source: Option<HashSet<&'a [u64]>>,
    hide: HashSet<&'a [u64]>,
    hide_bodies: HashSet<(&'a [u64], &'a str)>,
    /// What the design hides, for a view that shows only what the design shows ([`DrawnView`]).
    design: Option<&'a DesignHidden>,
}

impl<'a> Filter<'a> {
    /// The filter of `source`, `hide` and `hide_bodies`, as a view or a snapshot gives them.
    pub fn new(source: Option<&'a [Vec<u64>]>, hide: &'a [Vec<u64>], hide_bodies: &'a [HiddenBody]) -> Filter<'a> {
        Filter {
            source: source.map(|paths| paths.iter().map(Vec::as_slice).collect()),
            hide: hide.iter().map(Vec::as_slice).collect(),
            hide_bodies: hide_bodies.iter().map(|b| (b.path.as_slice(), b.body.as_str())).collect(),
            design: None,
        }
    }

    /// It, leaving out what `design` hides too: none for a view that draws every body.
    pub fn with_design(self, design: Option<&'a DesignHidden>) -> Filter<'a> {
        Filter { design: design.filter(|d| !d.is_empty()), ..self }
    }

    /// Saved view `view`'s filter, by what its settings resolve to and, when it shows only what the
    /// design shows, what the design hides.
    pub fn of_view(view: &'a DrawnView) -> Filter<'a> {
        Filter::own(&view.view).with_design(view.design.as_deref())
    }

    /// Saved view `view`'s own filter: its source, hide and hide_bodies, whatever the design hides.
    pub fn own(view: &'a ResolvedView) -> Filter<'a> {
        Filter::new(
            view.occurrences.value.as_deref(),
            view.hide.value.as_deref().unwrap_or_default(),
            view.hide_bodies.value.as_deref().unwrap_or_default(),
        )
    }

    /// Whether it keeps every body: nothing chosen and nothing left out.
    pub fn keeps_all(&self) -> bool {
        self.source.is_none() && self.hide.is_empty() && self.hide_bodies.is_empty() && self.design.is_none()
    }

    /// Whether it keeps body `body` placed by `path` ([`Filter::left_out`] finds nothing).
    pub fn keeps(&self, path: &[u64], body: &str) -> bool {
        self.why(path, body).is_none()
    }

    /// Why it leaves body `body` placed by `path` out, if it does: a `hide` path covering it first,
    /// then no `source` path taking it, then the body itself in `hide_bodies`, then the design hiding
    /// it: the view's own choices are named first.
    fn why<'p>(&self, path: &'p [u64], body: &str) -> Option<Why<'p>> {
        let mut heads = (1..=path.len()).filter_map(|n| path.get(..n));
        if let Some(by) = heads.clone().find(|h| self.hide.contains(h)) {
            return Some(Why::Hidden(by));
        }
        let wanted = self.source.as_ref().is_none_or(|set| if path.is_empty() { set.contains(path) } else { heads.any(|h| set.contains(h)) });
        if !wanted {
            return Some(Why::NotChosen);
        }
        if self.hide_bodies.contains(&(path, body)) {
            return Some(Why::BodyHidden);
        }
        self.design.is_some_and(|design| design.hides(path, body)).then_some(Why::InDesign)
    }
}

/// The entries of `hide_bodies` that name no body `all` places at their path, in their order: every
/// entry when there are no bodies to read. A body renamed or deleted since it was hidden is one.
pub fn unmatched<'b>(all: &std::result::Result<ShownSet, Unmeasured>, hide_bodies: &'b [HiddenBody]) -> Vec<&'b HiddenBody> {
    if hide_bodies.is_empty() {
        return Vec::new();
    }
    let placed: HashSet<(&[u64], &str)> = match all {
        Ok(set) => set.bodies.iter().map(|b| (b.path.as_slice(), b.body.as_str())).collect(),
        Err(_) => HashSet::new(),
    };
    hide_bodies.iter().filter(|b| !placed.contains(&(b.path.as_slice(), b.body.as_str()))).collect()
}

/// What [`Filter::why`] found, before the view says who set it.
enum Why<'p> {
    Hidden(&'p [u64]),
    NotChosen,
    BodyHidden,
    InDesign,
}

/// A saved view as it draws (#22107): its settings, and what the design hides when it shows only
/// what the design shows (none when it draws every body). Every reader that draws or measures a view,
/// or refuses what points at a part it leaves out, takes one, so none can miss the design's eyes. The
/// set is the session's ([`Session::design_hidden`]), shared by every view drawn from it, and compared
/// by address first: a view drawn from it is up to date while the design hides the same bodies.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnView {
    pub view: ResolvedView,
    pub design: Option<Arc<DesignHidden>>,
    /// The bodies whose edge lines the design hides, by their definitions' names, for a view that
    /// follows them (#37057); none for any other view, so a change to them draws only those that do.
    pub edgeless: BTreeSet<String>,
    /// A flat pattern view's bend notes, with the drawing's lettering ([`FlatNotes`]); none for any
    /// other view, or a flat whose bends have no notes.
    pub bend_notes: Option<Arc<FlatNotes>>,
    /// The perforation fields of a flat pattern view's body; none for any other view. A field that
    /// isn't cut into the solid (`cut: annotate`) leaves the body as it was, so the view keeps the
    /// fields themselves: a change to one draws it again.
    pub perforations: Vec<solidcraft_doc::sheet::SheetPerforation>,
}

/// What a flat pattern view writes along its bend lines (RFC 0025 §4.6): the text of each bend
/// that has a shown bend note in the model, by the bend's number, its radius in the drawing's units
/// ([`solidcraft_doc::Document::flat_bend_notes`]), and the drawing's font and language, so a change to any of them draws the view again.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatNotes {
    pub notes: Vec<(usize, String)>,
    pub font: String,
    pub language: String,
}

impl std::ops::Deref for DrawnView {
    type Target = ResolvedView;
    fn deref(&self) -> &ResolvedView {
        &self.view
    }
}

impl DrawnView {
    /// Shaded pictures use the placed bodies. Section and flat views only draw lines.
    pub(crate) fn uses_picture_meshes(&self) -> bool {
        self.flat.is_none() && self.cut.is_none() && (self.visual_style.value.is_shaded() || self.reference_style.value.is_shaded())
    }

    /// `view` as it draws from `s`, the design as it places its parts on the window's thread: a view
    /// that shows only what the design shows takes what `s`'s browser hides.
    pub fn new(s: &Session, view: ResolvedView) -> DrawnView {
        let design = (view.shows.value == Shows::Design).then(|| s.design_hidden());
        let edgeless = if view.follow_edge_lines.value { s.doc.edgeless_bodies.clone() } else { BTreeSet::new() };
        DrawnView { view, design, edgeless, bend_notes: None, perforations: Vec::new() }
    }

    /// [`DrawnView::new`] for a view of `d`: a flat pattern view takes the bend notes its body has in
    /// `s`'s design ([`FlatNotes`]), and its perforation fields.
    pub fn of(s: &Session, d: &Drawing, view: ResolvedView) -> DrawnView {
        let bend_notes = view.flat.as_ref().and_then(|of| {
            let notes = flat_bend_notes(s, d, &of.body);
            (!notes.is_empty()).then(|| Arc::new(FlatNotes { notes, font: d.font.clone(), language: d.language.clone() }))
        });
        let sheet = |body: &str| s.model.state().surface_sheets.iter().find(|sheet| sheet.body == body).map(|sheet| sheet.perforations.clone());
        let perforations = view.flat.as_ref().and_then(|of| sheet(&of.body)).unwrap_or_default();
        DrawnView { bend_notes, perforations, ..DrawnView::new(s, view) }
    }

    /// `view` with its own choices alone, whatever the design hides: what a view is refused for
    /// leaving nothing to draw by (hiding everything in the browser gives its placeholder instead).
    pub fn own(view: ResolvedView) -> DrawnView {
        DrawnView { view, design: None, edgeless: BTreeSet::new(), bend_notes: None, perforations: Vec::new() }
    }
}

/// [`solidcraft_doc::Document::flat_bend_notes`] of `body` in `s`'s design, in `d`'s units and words, kept on each
/// thread for the last few (design, model state) pairs: a sheet asks for it for each flat view every
/// time it is read, and finding a note's bend folds the sheet. A body without notes asks nothing.
fn flat_bend_notes(s: &Session, d: &Drawing, body: &str) -> Vec<(usize, String)> {
    struct Kept {
        doc: std::sync::Weak<solidcraft_doc::Document>,
        model: std::sync::Weak<solidcraft_doc::ModelState>,
        body: String,
        units: String,
        words: BendWords,
        notes: Vec<(usize, String)>,
    }
    thread_local! {
        static KEPT: std::cell::RefCell<Vec<Kept>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    if !s.doc.bend_notes.iter().any(|note| note.face.body == body) {
        return Vec::new();
    }
    let (units, words) = (s.doc.drawing_units(d), crate::paper_words::bend_words(d));
    let state = s.model.state();
    // A weak handle keeps its allocation, so an address seen again is the same design and state.
    let same = |kept: &Kept| {
        let model = kept.doc.as_ptr() == Arc::as_ptr(&s.doc) && kept.model.as_ptr() == Arc::as_ptr(&state);
        model && kept.body == body && kept.units == units && kept.words == words
    };
    if let Some(notes) = KEPT.with_borrow(|kept| kept.iter().find(|one| same(one)).map(|one| one.notes.clone())) {
        return notes;
    }
    let notes = s.doc.flat_bend_notes(&s.model, body, units, &words);
    KEPT.with_borrow_mut(|kept| {
        let (doc, model) = (Arc::downgrade(&s.doc), Arc::downgrade(&state));
        kept.insert(0, Kept { doc, model, body: body.to_string(), units: units.to_string(), words, notes: notes.clone() });
        kept.truncate(4);
    });
    notes
}

/// View `id` of `d` as it draws from `s` ([`DrawnView::new`]).
pub fn drawn_view(s: &Session, d: &Drawing, id: u64) -> solidcraft_doc::Result<DrawnView> {
    d.resolve_view(id).map(|view| DrawnView::of(s, d, view))
}

/// Why a saved view doesn't draw a body ([`left_out`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeftOut {
    /// A `hide` path covers it: that path, and the view that set it.
    Hidden { by: Vec<u64>, set_by: SetBy },
    /// No `source` path takes it: the view that set the source.
    NotChosen { set_by: SetBy },
    /// `hide_bodies` names it (#22107): the body, the occurrences that place it, and the view that
    /// set it.
    BodyHidden { body: String, path: Vec<u64>, set_by: SetBy },
    /// The design hides it, and the view shows only what the design shows (#22107): the view that
    /// set that.
    InDesign { set_by: SetBy },
}

/// [`left_out`] for the bodies that picks and saved references name in a design. An empty path there
/// means the placement the design gives the body's component, its first one, so the view is asked
/// about that occurrence: its `hide` and `source` name a component's body by its occurrences
/// (#44553, #44554). The placement is the one in the configuration the view draws, which can keep
/// the body in another component; a body that configuration leaves out keeps its place in the design.
/// That session is made once, when the first such body needs it.
pub struct NamedBodies<'a> {
    pub view: &'a DrawnView,
    placed: &'a Session,
    sessions: RefCell<ViewSessions<'a>>,
}

impl<'a> NamedBodies<'a> {
    /// The bodies the design of `s` names, on saved view `view`.
    pub fn new(s: &'a Session, view: &'a DrawnView) -> NamedBodies<'a> {
        NamedBodies { view, placed: s, sessions: RefCell::new(ViewSessions::new(s)) }
    }

    /// Why the view doesn't draw body `body` named through occurrence path `path`, if it doesn't.
    pub fn left_out(&self, path: &[u64], body: &str) -> Option<LeftOut> {
        if !path.is_empty() || Filter::of_view(self.view).keeps_all() {
            return left_out(self.view, path, body);
        }
        let mut sessions = self.sessions.borrow_mut();
        let from = sessions.of(self.view).unwrap_or(self.placed);
        let first = [from, self.placed]
            .into_iter()
            .find_map(|s| s.model.state().body(body).map(|placed| s.doc.first_path(s.doc.model_body_component(placed))));
        left_out(self.view, first.as_deref().unwrap_or_default(), body)
    }
}

/// Why saved view `view` doesn't draw body `body` (its definition's body name) placed by occurrence
/// path `path`, if it doesn't: its [`Filter`] asked about one body. No model is read.
pub fn left_out(view: &DrawnView, path: &[u64], body: &str) -> Option<LeftOut> {
    Some(match Filter::of_view(view).why(path, body)? {
        Why::Hidden(by) => LeftOut::Hidden { by: by.to_vec(), set_by: view.hide.set_by },
        Why::NotChosen => LeftOut::NotChosen { set_by: view.occurrences.set_by },
        Why::BodyHidden => LeftOut::BodyHidden { body: body.to_string(), path: path.to_vec(), set_by: view.hide_bodies.set_by },
        Why::InDesign => LeftOut::InDesign { set_by: view.shows.set_by },
    })
}

/// The state of the design a view draws (#13048): its configuration, its exploded choice and its
/// position, the one key of the session it draws from. A configuration is its row's id, so views of one
/// row share one copy. A position's values are kept as their bits, by joint, so views with the same
/// position share one copy (`-0.0` is kept as `0.0`); a study step as itself, so views of one step
/// share one copy. A step and the values it gives, typed as joints, make two copies that draw alike.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Choice {
    configuration: Option<u64>,
    exploded: Exploded,
    pose: Vec<(u64, Vec<u64>)>,
    study: Option<StudyStep>,
    study_evaluates: bool,
    /// Its modelled threads as thread symbols (#30710).
    thread_symbols: bool,
}

/// Position `pose` as a key holds it: its joints' values as their bits, by joint, or its study step.
fn pose_key(pose: &Pose) -> (Vec<(u64, Vec<u64>)>, Option<StudyStep>) {
    let mut joints: Vec<(u64, Vec<u64>)> = match pose {
        Pose::Designed | Pose::Study(_) => Vec::new(),
        Pose::Joints(joints) => joints.iter().map(|j| (j.joint, j.values.iter().map(|v| (v + 0.0).to_bits()).collect())).collect(),
    };
    joints.sort();
    let study = if let Pose::Study(at) = pose { Some(*at) } else { None };
    (joints, study)
}

impl Choice {
    /// What saved view `view` draws, as it saves it. The key of the session it draws from is
    /// [`ViewSessions::choice`].
    pub fn of(view: &ResolvedView) -> Choice {
        let (pose, study) = pose_key(&view.pose.value);
        let configuration = match view.configuration.value {
            ViewConfiguration::Active => None,
            ViewConfiguration::Row(row) => Some(row),
        };
        Choice { configuration, exploded: view.exploded.value, pose, study, study_evaluates: false, thread_symbols: view.thread_symbols.value }
    }

    /// The same choice in position `pose` instead of its own. The key of the session an overlay draws from is
    /// [`ViewSessions::choice_in`].
    pub fn with_pose(&self, pose: &Pose) -> Choice {
        let (pose, study) = pose_key(pose);
        Choice { pose, study, ..self.clone() }
    }

    /// Whether it draws the design as it places its parts, as the default choice does.
    pub fn is_placed(&self) -> bool {
        self.configuration.is_none() && self.exploded == Exploded::Assembled && self.pose.is_empty() && self.study.is_none() && !self.thread_symbols
    }

    /// Whether making its copy evaluates the design, so only its view's job makes it, off the window's
    /// thread ([`crate::drawing_scene::Job::run`]). A row of the configuration table or a motion
    /// study with configuration/parameter keyframes does: on a key ([`ViewSessions::choice`]) it
    /// changes configuration or parameter values and rebuilds the design. So do thread symbols, whose
    /// copy is built without the threads' grooves. A plain position,
    /// joint-only study, or exploded view doesn't: it only moves parts already built (0.02-0.38 ms
    /// a copy on the test assemblies), so any reader makes it, the window's frame paths included.
    pub fn evaluates(&self) -> bool {
        self.row().is_some() || self.study_evaluates || self.thread_symbols
    }

    /// The row of the configuration table its copy is put in, if any; on a key, see
    /// [`Choice::evaluates`].
    pub fn row(&self) -> Option<u64> {
        self.configuration
    }
}

/// A copy of the design a view draws from ([`copy_for`]), and the features it fails to build, in its
/// configuration row or with its threads as symbols, that the design builds, each as `name: error`,
/// as `config.activate` says them.
pub struct ViewCopy {
    pub session: Session,
    pub failing: Vec<String>,
}

/// The sessions the views of one read of a drawing draw from (#13048): the design as it places its
/// parts, and a copy for each other state a view draws ([`Choice`]), made the first time a view asks
/// for it and shared by every view that draws it. A copy costs what placing every body again costs
/// (its world state misses the session's cache), and a copy of another configuration an evaluation of
/// the design, so one read makes each at most once. The design is never changed.
pub struct ViewSessions<'a> {
    placed: &'a Session,
    /// Whether the design still matches its active row ([`ViewSessions::matches`]).
    matches: OnceCell<bool>,
    copies: BTreeMap<Choice, std::result::Result<ViewCopy, Unmeasured>>,
}

impl<'a> ViewSessions<'a> {
    /// The views' sessions, where `placed` is the design as it places its parts.
    pub fn new(placed: &'a Session) -> ViewSessions<'a> {
        ViewSessions { placed, matches: OnceCell::new(), copies: BTreeMap::new() }
    }

    /// The key of the session saved view `view` draws from: what it draws ([`Choice::of`]), less a row
    /// that is the design's active row while the design still matches it ([`ViewSessions::matches`]),
    /// which draws the design itself, with no copy. A row that isn't the active one, or that the design
    /// no longer has, never asks. Thread symbols count only where what the view shows can have a modelled
    /// thread, whatever the active row has (#46919). Every map of views by what they draw is keyed by it.
    pub fn choice(&self, view: &ResolvedView) -> Choice {
        let choice = Choice::of(view);
        let own = |row: &u64| self.placed.doc.configs.active_row().is_some_and(|active| active.id == *row) && self.matches();
        let study_evaluates = choice.study.and_then(|at| at.drawn(&self.placed.doc.assembly.studies)).is_some_and(|(m, _)| m.has_model_keys());
        let configuration = choice.configuration.filter(|row| !own(row));
        let thread_symbols = choice.thread_symbols && self.threads_in(configuration, choice.study);
        Choice { configuration, study_evaluates, thread_symbols, ..choice }
    }

    /// The key of the session saved view `view` draws position `pose` from instead of its own, as an overlay
    /// does ([`overlays`]): its own choice in that position. Whether thread symbols count is asked again, as
    /// the position's motion study can switch to another configuration than the view shows (#46919).
    pub fn choice_in(&self, view: &ResolvedView, pose: &Pose) -> Choice {
        let choice = self.choice(view).with_pose(pose);
        let thread_symbols = view.thread_symbols.value && self.threads_in(choice.configuration, choice.study);
        Choice { thread_symbols, ..choice }
    }

    /// Whether the design can have a modelled thread in row `configuration` of its table, or as it is, and at
    /// step `study` of a motion study: one that changes the model can switch to another row, and its
    /// parameters can turn a rule of the table.
    fn threads_in(&self, configuration: Option<u64>, study: Option<StudyStep>) -> bool {
        let doc = &self.placed.doc;
        let study = study.and_then(|at| at.drawn(&doc.assembly.studies)).filter(|(study, _)| study.has_model_keys());
        if configuration.is_none() && study.is_none() {
            return doc.has_modelled_threads();
        }
        let switched = study
            .and_then(|(study, step)| study.active_config_at(f64::from(step)))
            .and_then(|name| doc.configs.row(RowKey::Name(name)))
            .map(|row| row.id);
        doc.can_have_modelled_threads(switched.or(configuration))
    }

    /// Whether the design is still in its active row ([`solidcraft_doc::Document::configuration_matches`]):
    /// asked once, the first time a view needs it.
    pub fn matches(&self) -> bool {
        *self.matches.get_or_init(|| self.placed.doc.configuration_matches())
    }

    /// The session saved view `view` draws from, or why it can't be drawn ([`copy_for`]).
    pub fn of(&mut self, view: &ResolvedView) -> std::result::Result<&Session, Unmeasured> {
        let choice = self.choice(view);
        self.drawing(&choice).map(|(from, _)| from)
    }

    /// The session the views whose key is `choice` ([`ViewSessions::choice`]) draw from, and the
    /// features it fails to build that the design builds ([`ViewCopy`]).
    pub fn drawing(&mut self, choice: &Choice) -> std::result::Result<(&Session, &[String]), Unmeasured> {
        if choice.is_placed() {
            return Ok((self.placed, &[]));
        }
        let placed = self.placed;
        let copy = self.copies.entry(choice.clone()).or_insert_with(|| copy_for(placed, choice));
        copy.as_ref().map(|copy| (&copy.session, copy.failing.as_slice())).map_err(|why| *why)
    }

    /// [`ViewSessions::drawing`] for a session already made: none when its copy wasn't made yet. With
    /// nothing to make, several sessions can be held at once.
    pub fn made(&self, choice: &Choice) -> Option<std::result::Result<(&Session, &[String]), Unmeasured>> {
        if choice.is_placed() {
            return Some(Ok((self.placed, &[])));
        }
        self.copies.get(choice).map(|copy| copy.as_ref().map(|copy| (&copy.session, copy.failing.as_slice())).map_err(|why| *why))
    }

    /// How many copies it made.
    pub fn copies(&self) -> usize {
        self.copies.values().filter(|copy| copy.is_ok()).count()
    }

    /// The session view `view` of `d` draws from, where its dimensions, balloons and notes on its model
    /// are read, so they measure its parts where it draws them (#13048). A view whose copy can't be
    /// made draws its placeholder, so the sheet draws none of its records: they read as the design
    /// places its parts, as they did before each view read its own.
    pub fn of_view(&mut self, d: &Drawing, view: u64) -> &Session {
        let placed = self.placed;
        match d.resolve_view(view) {
            Ok(view) => {
                let choice = self.choice(&view);
                self.drawing(&choice).map_or(placed, |(from, _)| from)
            }
            Err(_) => placed,
        }
    }

    /// What `read` (a resolver: [`solidcraft_doc::Document::resolve_dimensions`], `resolve_notes`
    /// or `resolve_balloons`) gives for `records` of `d`, each its id and its view's, each read on
    /// the session its view draws from ([`ViewSessions::of_view`]), in `records`' order. One call per
    /// state of the assembly, so each body's names are worked out once per state, not per record.
    pub fn read_on<T>(
        &mut self,
        d: &Drawing,
        records: &[(u64, u64)],
        read: impl Fn(&solidcraft_doc::Document, &solidcraft_doc::Model, &Drawing, &[u64]) -> solidcraft_doc::Result<Vec<T>>,
    ) -> solidcraft_doc::Result<Vec<T>> {
        let mut states: BTreeMap<Choice, Vec<usize>> = BTreeMap::new();
        for (at, (_, view)) in records.iter().enumerate() {
            let choice = d.resolve_view(*view).map(|view| self.choice(&view)).unwrap_or_default();
            states.entry(choice).or_default().push(at);
        }
        let mut out: Vec<Option<T>> = records.iter().map(|_| None).collect();
        let placed = self.placed;
        for (choice, ats) in states {
            let from = self.drawing(&choice).map_or(placed, |(from, _)| from);
            let ids: Vec<u64> = ats.iter().filter_map(|at| records.get(*at)).map(|(id, _)| *id).collect();
            for (at, one) in ats.into_iter().zip(read(&from.doc, &from.model, d, &ids)?) {
                if let Some(slot) = out.get_mut(at) {
                    *slot = Some(one);
                }
            }
        }
        Ok(out.into_iter().flatten().collect())
    }
}

/// A copy of `placed` as a view drawing `choice` draws it ([`made_for`]), or why it can't be.
///
/// Thread symbols change its lines, not where its parts are (#46919). A joint can stand on a thread's groove, or
/// on an end that the groove runs out of, and without the groove it is in error or elsewhere. So a design with
/// joints has its parts placed with the grooves cut, and then rebuilt without them; any other is made without
/// them from the start. The other way is taken where the first is refused, as by a sketch on a groove, or leaves
/// more joints in error, as one on the side that a thread is cut into.
pub fn copy_for(placed: &Session, choice: &Choice) -> std::result::Result<ViewCopy, Unmeasured> {
    let on_grooves = choice.thread_symbols && !placed.doc.assembly.joints.is_empty();
    let made = made_for(placed, choice, on_grooves);
    let in_error = match &made {
        Ok((_, joints)) => *joints,
        Err(Unmeasured::NotConfigured | Unmeasured::NotPosed) => usize::MAX,
        Err(_) => 0,
    };
    if choice.thread_symbols
        && in_error > 0
        && let Ok((other, joints)) = made_for(placed, choice, !on_grooves)
        && joints < in_error
    {
        return Ok(other);
    }
    made.map(|(copy, _)| copy)
}

/// A copy of `placed` as a view drawing `choice` draws it: with thread symbols, its modelled threads
/// only listed, not cut ([`solidcraft_doc::Document::threads_as_symbols`]), `on_grooves` only once its
/// parts are placed with them cut; its configuration row put on it as
/// `config.activate` puts one ([`crate::cmd::put_row`]: the row's values and rules, the design
/// evaluated), then its position's joints driven to their values as `joint.drive` drives them (the
/// limits, closed loops, motion links and contact sets alike), or to a study step's as `motion.play`
/// drives them (a step past the study's end at its last), skipping a joint or study the design no
/// longer has, then its exploded view's parts moved out from there, as `explode.show` shows them,
/// written into the copy's own design so every reader of where the parts are sees them. Or why it
/// can't be: the row is no longer in the design (found before anything is evaluated) or can't be put
/// on it, the exploded view is no longer in the design or moves a part out of range (a hostile file),
/// or the joints can't be driven. And how many joints are in error where the row, the step or the position
/// placed the parts again, which leaves theirs where they were.
fn made_for(placed: &Session, choice: &Choice, on_grooves: bool) -> std::result::Result<(ViewCopy, usize), Unmeasured> {
    use crate::cmd::motion::{drive_with_contact, explode_moves, exploded_at, keyed, values_at};
    // From where the design places its parts: an occurrence move not captured yet is left out.
    let mut copy = placed.scratch();
    copy.clear_pending_moves();
    // (another model's weld beads are built apart from the design's, which stay)
    if choice.evaluates() {
        copy.on_own_beads(&mut None);
    }
    // The configuration first: the position and the explode start from the geometry it builds.
    let bare = choice.thread_symbols && !on_grooves;
    if bare {
        copy.doc_mut().threads_as_symbols = true;
    }
    if let Some(row) = choice.configuration {
        copy.doc.configs.row(RowKey::Id(row)).ok_or(Unmeasured::NoConfiguration)?;
        // Whatever keeps it off is said as `NotConfigured`: the message, and the command it names, are dropped.
        crate::cmd::put_row(&mut copy, RowKey::Id(row), crate::drawing_scene::CMD, crate::cmd::Failures::Refuse)
            .map_err(|_| Unmeasured::NotConfigured)?;
    } else if bare {
        copy.refresh();
    }
    // A study sets the values it keys, and the joints' other values follow the solve; joint values
    // set every value they give.
    let study = choice.study.and_then(|at| at.drawn(&copy.doc.assembly.studies)).map(|(m, step)| (m.clone(), step));
    let (want, given): (Vec<(u64, Vec<f64>)>, BTreeSet<(u64, usize)>) = match study {
        Some((m, step)) => {
            if m.has_model_keys() {
                crate::cmd::motion::apply_study_model_step(&mut copy, &m, f64::from(step), crate::drawing_scene::CMD)
                    .map_err(|_| Unmeasured::NotPosed)?;
            }
            let m = crate::cmd::motion::resolve_study(&copy, &m, crate::drawing_scene::CMD).map_err(|_| Unmeasured::NotPosed)?;
            (values_at(&copy, &m, f64::from(step), crate::drawing_scene::CMD).map_err(|_| Unmeasured::NotPosed)?, keyed(&m))
        }
        None => {
            let want: Vec<(u64, Vec<f64>)> =
                choice.pose.iter().map(|(joint, bits)| (*joint, bits.iter().map(|b| f64::from_bits(*b)).collect())).collect();
            let given = want.iter().flat_map(|(joint, values)| (0..values.len()).map(move |i| (*joint, i))).collect();
            (want, given)
        }
    };
    // Rebuilt here, before a position or the explode: those only move parts, and rebuild none.
    let without_grooves = (choice.thread_symbols && on_grooves).then(|| {
        let (mut doc, mut model) = ((*copy.doc).clone(), copy.model.clone());
        doc.threads_as_symbols = true;
        model.evaluate(&doc);
        model
    });
    let placed_again = choice.configuration.is_some() || choice.study_evaluates;
    let mut in_error = if placed_again { copy.joint_issues().errors.len() } else { 0 };
    let joints = &copy.doc.assembly.joints;
    let want: Vec<(u64, Vec<f64>)> = want.into_iter().filter(|(joint, _)| joints.iter().any(|j| j.id == *joint)).collect();
    if !want.is_empty() {
        // (a weld holds there what its beads touch there: H71)
        if choice.evaluates() {
            copy.tie_welds_to_step();
        }
        let (_, solved) = drive_with_contact(&mut copy, &want, &given).map_err(|_| Unmeasured::NotPosed)?;
        in_error = solved.errors.len();
    }
    if let Exploded::View(id) = choice.exploded {
        let view = copy.doc.assembly.exploded.iter().find(|v| v.id == id).ok_or(Unmeasured::NoExplodedView)?;
        let moves = exploded_at(&explode_moves(&copy, view), 1.0);
        if !moves.values().all(solidcraft_doc::is_placement) {
            return Err(Unmeasured::NotPlaced);
        }
        // What `world_state` would do with them as pending moves, once, in the copy's design.
        for o in &mut copy.doc_mut().occurrences {
            if let Some(m) = moves.get(&o.id) {
                o.transform = *m;
            }
        }
    }
    // The joints aren't solved again: one on a groove would lose its part.
    if let Some(model) = without_grooves {
        copy.doc_mut().threads_as_symbols = true;
        copy.model = model;
    }
    // Read off the copy as it is handed out: a study's step may have set right what the row or the
    // symbols broke.
    let rebuilt = choice.thread_symbols || choice.configuration.is_some();
    let failing = if rebuilt { new_failures(&placed.model.results, &copy.model.results) } else { Vec::new() };
    Ok((ViewCopy { session: copy, failing }, in_error))
}

/// Whether what saved view `view` of drawing `d` shows of its design, this one or a linked one that is read,
/// has a modelled thread the view can draw as a symbol, whether or not it is set to: in the configuration it
/// shows or one an overlay of it switches to, by the rule their copies are made by ([`ViewSessions::choice`]).
pub fn has_modelled_threads(s: &Session, d: &Drawing, view: &ResolvedView) -> bool {
    s.drawn(d, view.source).is_ok_and(|from| {
        // Most designs have none in any row: then the table isn't read, each time the panel is drawn.
        if from.doc.modelled_threads().next().is_none() {
            return false;
        }
        let mut symbols = view.clone();
        symbols.thread_symbols.value = true;
        let sessions = ViewSessions::new(from);
        let mut overlays = view.overlays.value.iter();
        sessions.choice(&symbols).thread_symbols || overlays.any(|pose| sessions.choice_in(&symbols, pose).thread_symbols)
    })
}

/// Each feature that fails in `now` with an error it doesn't have in `before`, as `name: error`.
fn new_failures(before: &[solidcraft_doc::FeatureResult], now: &[solidcraft_doc::FeatureResult]) -> Vec<String> {
    use crate::schema::parameters::FailedFeature;
    let had: BTreeMap<u64, String> = before.iter().filter_map(|r| Some((r.id, FailedFeature::message(r)?))).collect();
    let failing = now.iter().filter_map(|r| Some((r, FailedFeature::message(r)?)));
    failing.filter(|(r, error)| had.get(&r.id) != Some(error)).map(|(r, error)| format!("{}: {error}", r.name)).collect()
}

/// The joints position `pose` names that `s`'s design no longer has, in its order. A view draws with
/// the rest ([`copy_for`]).
pub fn gone_joints(s: &Session, pose: &Pose) -> Vec<u64> {
    let Pose::Joints(joints) = pose else { return Vec::new() };
    joints.iter().map(|j| j.joint).filter(|id| !s.doc.assembly.joints.iter().any(|joint| joint.id == *id)).collect()
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// What the sheet says of position `pose`, called `what`, drawn from `s`: that it names joints or a
/// motion study `s`'s design no longer has. With none of its joints left, or its study gone, it
/// draws the design's placement.
fn position_reason(s: &Session, pose: &Pose, what: &str) -> Option<String> {
    match pose {
        Pose::Study(at) => at.drawn(&s.doc.assembly.studies).is_none().then(|| format!("{what} names a motion study the design no longer has")),
        _ => Some(gone_joints(s, pose).len())
            .filter(|gone| *gone > 0)
            .map(|gone| format!("{what} names {gone} joint{} the design no longer has", plural(gone))),
    }
}

/// What the sheet says beside saved view `view`, drawn from `s` (#13048), as a drawn note says why:
/// that its configuration row, or the design with its threads as symbols, rebuilds with `failing`
/// features that the design builds ([`ViewCopy`]),
/// and that its position, or one of its overlays, names joints or a motion study `s`'s design no
/// longer has ([`position_reason`]).
pub fn state_reason(s: &Session, view: &ResolvedView, failing: &[String]) -> Option<String> {
    let configuration = match view.configuration.value {
        ViewConfiguration::Row(id) if !failing.is_empty() => {
            let row = s.doc.configs.row(RowKey::Id(id)).map_or("", |row| row.name.as_str());
            let symbols = if view.thread_symbols.value { ", with its threads as symbols," } else { "" };
            Some(format!("its configuration `{row}`{symbols} rebuilds with {} failing feature{}", failing.len(), plural(failing.len())))
        }
        _ if view.thread_symbols.value && !failing.is_empty() => {
            Some(format!("with its threads as symbols it rebuilds with {} failing feature{}", failing.len(), plural(failing.len())))
        }
        _ => None,
    };
    let position = position_reason(s, &view.pose.value, "its position");
    let overlays = view.overlays.value.iter().enumerate().filter_map(|(at, pose)| position_reason(s, pose, &format!("its overlay {}", at + 1)));
    let said: Vec<String> = configuration.into_iter().chain(position).chain(overlays).collect();
    (!said.is_empty()).then(|| said.join("; "))
}

/// Each of saved view `view`'s overlays (#13048), in its order, from `sessions`: the parts its position
/// moves from where `own`, what the view itself shows ([`measured`]), places them ([`moved`]), or why
/// it can't be drawn. Each is the view's own choice in another position ([`ViewSessions::choice_in`]), so
/// views drawing the same position share its copy, and an overlay of the view's own position moves
/// nothing. Each copy keeps what `view` keeps of its own ([`ShownSet::of_view`]), the design's eyes
/// included, so a body the view leaves out draws in no overlay either.
pub fn overlays(sessions: &mut ViewSessions, view: &DrawnView, own: &ShownSet) -> Vec<(Choice, std::result::Result<ShownSet, Unmeasured>)> {
    let mut out = Vec::with_capacity(view.overlays.value.len());
    for pose in view.overlays.value.iter() {
        let choice = sessions.choice_in(view, pose);
        let set = sessions.drawing(&choice).and_then(|(from, _)| shown(from)).map(|all| moved(own, all.of_view(view).into_owned()));
        out.push((choice, set));
    }
    out
}

/// The bodies of `other`, what a view shows of another position of its assembly, that it places
/// elsewhere than `own` does, or that `own` doesn't show: what an overlay draws. A body is matched by
/// the occurrences that place it and its body's name, and stays put when each entry of its placement
/// is within [`EPS`] of `own`'s: exact placements, not meshes, decide it.
pub fn moved(own: &ShownSet, mut other: ShownSet) -> ShownSet {
    let placed: BTreeMap<(&[u64], &str), &ModelBody> =
        own.bodies.iter().filter_map(|b| Some(((b.path.as_slice(), b.body.as_str()), own.body(b)?))).collect();
    let same = |a: &ModelBody, b: &ModelBody| {
        a.source_transform.iter().flatten().zip(b.source_transform.iter().flatten()).all(|(x, y)| (x - y).abs() <= EPS)
    };
    let keep: Vec<bool> = other
        .bodies
        .iter()
        .map(|b| other.body(b).is_some_and(|body| placed.get(&(b.path.as_slice(), b.body.as_str())).is_none_or(|was| !same(was, body))))
        .collect();
    let mut keep = keep.into_iter();
    other.bodies.retain(|_| keep.next().unwrap_or(false));
    other
}

/// What a view shows with its overlays: `around` grown to hold the parts each of `overlays` draws, on
/// `basis`. The view stays centred on its own parts ([`frame`]), as it does with its reference parts.
pub fn reach<'a>(around: Aabb2, overlays: impl IntoIterator<Item = &'a ShownSet>, basis: &Plane) -> Aabb2 {
    let bodies = overlays.into_iter().flat_map(|set| set.bodies.iter().filter_map(|b| set.body(b)));
    bodies.fold(around, |all, body| all.union(&body.mesh_bounds_in(basis)))
}

/// What saved view `view` draws from `sessions`: every body its session places ([`shown`]), or why
/// there's nothing to show.
pub fn shown_by(sessions: &mut ViewSessions, view: &ResolvedView) -> std::result::Result<ShownSet, Unmeasured> {
    shown(sessions.of(view)?)
}

/// Every body the design places, or why there's nothing to show: the assembly places more than a
/// view walks, or it has no bodies.
pub fn shown(s: &Session) -> std::result::Result<ShownSet, Unmeasured> {
    if !s.doc.placements_complete() {
        return Err(Unmeasured::PastWalkLimit);
    }
    let state = s.world_state().map_err(|_| Unmeasured::NotPlaced)?;
    // The world state names each placed body as this walk does, so its name finds its path.
    let mut placed: BTreeMap<String, (Vec<u64>, String)> =
        s.doc.body_frames_with_source(&s.model.state()).into_iter().map(|(name, body, _, path, _)| (name, (path, body))).collect();
    let references = s.doc.reference_occurrences();
    let bodies: Vec<Shown> = state
        .bodies
        .iter()
        .enumerate()
        .map(|(index, b)| {
            let (path, body) = placed.remove(&b.name).unwrap_or_else(|| (Vec::new(), b.definition_name().to_string()));
            let reference = path.iter().any(|occurrence| references.contains(occurrence));
            Shown { index, path, body, reference, edgeless: false }
        })
        .collect();
    if bodies.is_empty() {
        Err(Unmeasured::NoBodies)
    } else {
        Ok(ShownSet {
            state,
            bodies,
            uncut: None,
            uncut_placements: Vec::new(),
            closed: None,
            cut: BTreeMap::new(),
            section_edges: BTreeMap::new(),
            part_names: Default::default(),
        })
    }
}

/// A saved view on its sheet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OnSheet {
    /// Its box on the sheet, in paper millimetres.
    pub boundary: Aabb2,
    /// Its design's extents on its plane; with nothing to measure, the placeholder's box there,
    /// [`PLACEHOLDER_MM`] each way on paper round the plane's origin.
    pub extents: Extents,
    /// Why there's nothing to measure, when there isn't.
    pub unmeasured: Option<Unmeasured>,
}

/// Centre references still read the design's active geometry and placement. Other view states
/// must omit them rather than put that geometry on a different configuration or position.
/// A view with thread symbols keeps them: its bodies stand where the design's do.
pub fn unsupported_centre_view(d: &Drawing, id: u64) -> Option<&'static str> {
    let view = d.resolve_view(id).ok()?;
    if d.own_source() != Some(view.source) {
        Some("a view of another design")
    } else if no_model_edges(d, id).is_some() {
        Some("a flat pattern view")
    } else if view.exploded.value != Exploded::Assembled {
        Some("an exploded view")
    } else if view.pose.value != Pose::Designed {
        Some("a view in a position of its own")
    } else if view.configuration.value != ViewConfiguration::Active {
        Some("a view of a configuration of its own")
    } else {
        None
    }
}

/// Whether a centre annotation's view names another design than the references can read.
pub(crate) fn centre_on_another_design(d: &Drawing, id: u64) -> bool {
    d.resolve_view(id).is_ok_and(|view| d.own_source() != Some(view.source))
}

/// Refuses reading or editing host references as if they belonged to another design.
pub(crate) fn check_centre_source(d: &Drawing, view: u64, what: &str, cmd: &str) -> Result<()> {
    if centre_on_another_design(d, view) { Err(bad(cmd, format!("not supported yet: {what} on a view of another design"))) } else { Ok(()) }
}

/// Refuses a new centre annotation that would read another state than its view draws.
pub fn check_centre_view(d: &Drawing, view: u64, what: &str, cmd: &str) -> Result<()> {
    match unsupported_centre_view(d, view) {
        Some(view) => Err(bad(cmd, format!("not supported yet: {what} on {view}"))),
        None => Ok(()),
    }
}

/// Why a cutting line of `kind` can't be cut yet, if it can't (#13046): full, half and offset
/// sections are cut so far.
pub fn not_cut_yet_kind(kind: SectionKind) -> Option<&'static str> {
    match kind {
        SectionKind::Full | SectionKind::Half | SectionKind::Offset => None,
        SectionKind::Aligned => Some("not supported yet: an aligned section"),
    }
}

/// Full, half and offset sections use the same cut for lines and shaded pictures. One of its cut
/// faces alone draws no picture of them yet.
pub fn not_cut_yet(view: &ResolvedView) -> Option<&'static str> {
    let cut = view.cut.as_ref()?;
    let shaded = view.visual_style.value.is_shaded() || view.reference_style.value.is_shaded();
    not_cut_yet_kind(cut.line.kind())
        .or_else(|| (shaded && cut.faces_only.is_some()).then_some("not supported yet: a shaded section view of its cut faces alone"))
}

/// Whether one of views `a` and `b` is a section turned into the other: it is drawn over its parent
/// on purpose.
pub(crate) fn turned_into(d: &Drawing, a: u64, b: u64) -> bool {
    let within = |view: u64, parent: u64| d.is_revolved(view) && d.view(view).and_then(|v| v.kind.parent()) == Some(parent);
    within(a, b) || within(b, a)
}

/// Why section view `id` of `drawing` cuts nothing, if it doesn't (#19405): its cutting line, carried
/// on past its ends, crosses none of the parts its parent shows, so the exact cut ([`measured`])
/// hatches nothing and keeps each part whole or takes it all away. A section is refused for it as
/// it is made; a model change that leaves a saved line cutting nothing draws the placeholder. A view
/// with nothing to measure for another reason, or with a part it can't cut (a mesh, a failed cut),
/// is not judged here.
pub fn cuts_nothing(s: &Session, drawing: &Drawing, id: u64) -> Option<&'static str> {
    let view = drawn_view(s, drawing, id).ok()?;
    let shown = shown_by(&mut ViewSessions::new(s), &view);
    cut_miss_reason(&measured(&shown, &view))
}

/// Check a staged section without intersecting its bodies again for placement.
pub(crate) fn cut_miss_reason(measured: &std::result::Result<(Cow<'_, ShownSet>, Extents), Unmeasured>) -> Option<&'static str> {
    let misses = match measured {
        Err(Unmeasured::CutAway | Unmeasured::NotCut) => true,
        Ok((set, _)) => cuts_no_part(set),
        Err(_) => false,
    };
    misses.then_some(CUT_MISSES)
}

/// What is said of a cutting line that crosses no part.
pub(crate) const CUT_MISSES: &str = "the cutting line doesn't cross any part of the parent view: draw it across the view";

/// Whether a section's measured set, which keeps its parts, has cut none of those it could have.
pub(crate) fn cuts_no_part(set: &ShownSet) -> bool {
    set.cut.is_empty() && set.uncut.is_none() && set.bodies.iter().any(|b| !b.reference)
}

/// Why saved view `view` can't be drawn yet, if it can't, as it draws its parts apart (#13048): its
/// shaded parts' pictures are rendered from the design as it builds and places its parts. Its lines
/// alone draw. Exploded comes first, as an exploded view of a position is still exploded, then posed,
/// as a position of a row is still a position. Overlays are drawn over a whole, assembled view's
/// lines only: not over a section's, nor an exploded view's.
pub fn not_drawable_apart(view: &ResolvedView) -> Option<&'static str> {
    let overlaid = !view.overlays.value.is_empty();
    if overlaid && view.cut.is_some() {
        Some("not supported yet: a section view with overlays")
    } else if overlaid && view.exploded.value != Exploded::Assembled {
        Some("not supported yet: an exploded view with overlays")
    } else if !(view.visual_style.value.is_shaded() || view.reference_style.value.is_shaded()) {
        None
    } else if overlaid {
        Some("not supported yet: a shaded view with overlays")
    } else if view.exploded.value != Exploded::Assembled {
        Some("not supported yet: a shaded view of an exploded view")
    } else if view.pose.value != Pose::Designed {
        Some("not supported yet: a shaded view in a position of its own")
    } else if view.configuration.value != ViewConfiguration::Active {
        Some("not supported yet: a shaded view of a configuration of its own")
    } else if view.thread_symbols.value {
        Some("not supported yet: a shaded view with its threads as symbols")
    } else {
        None
    }
}

/// Why flat pattern view `view` can't be drawn, if it can't: it draws one body's flat, so it is never
/// exploded or posed and doesn't follow the browser's eyes, and a configuration of its own needs that
/// configuration's flat, not read yet.
/// Nothing for a view of the model.
pub fn not_drawable_flat(view: &ResolvedView) -> Option<&'static str> {
    if view.flat.is_none() {
        None
    } else if view.exploded.value != Exploded::Assembled {
        Some("a flat pattern view is never exploded: it draws one body's flat")
    } else if view.pose.value != Pose::Designed {
        Some("a flat pattern view has no position: it draws one body's flat")
    } else if !view.overlays.value.is_empty() {
        Some("a flat pattern view has no overlays: it draws one body's flat")
    } else if view.configuration.value != ViewConfiguration::Active {
        Some("not supported yet: a flat pattern view of a configuration of its own")
    } else if view.thread_symbols.value {
        Some("a flat pattern view draws its body's flat, which shows no threads")
    } else if view.shows.value == Shows::Design {
        Some("a flat pattern view draws its body's flat whatever the browser shows: it can't show only what the design shows")
    } else if view.follow_edge_lines.value {
        Some("a flat pattern view draws its body's flat whatever the design hides: it can't follow its hidden edge lines")
    } else {
        None
    }
}

/// Why nothing on saved view `id` of `d` can point at the model, if nothing can (#13030): a flat pattern
/// view, or a detail of one, draws its body's flat, whose edges aren't the model's, so no dimension,
/// balloon or note leader has a place on it. A note on it that points at nothing is drawn.
pub fn no_model_edges(d: &Drawing, id: u64) -> Option<&'static str> {
    let why = "a flat pattern view draws its body's flat, not the model's edges: nothing on it points at the model";
    d.flat_body_of(id).map(|_| why)
}

/// What saved view `view` shows of `shown`, with its extents on its plane, or why there's nothing to
/// measure: the one rule its boundary, its fitted scale and its lines are worked out by.
pub fn measured<'a>(
    shown: &'a std::result::Result<ShownSet, Unmeasured>,
    view: &DrawnView,
) -> std::result::Result<(Cow<'a, ShownSet>, Extents), Unmeasured> {
    measured_with_section(shown, view, None, |_| {})
}

/// A section already cut from one world state and one selection of visible bodies, with what each
/// body's cut came to ([`EarlierCut`]): a later world state that holds a body unchanged takes its
/// cut from here, so the cut body is the same and what was prepared of it is kept.
pub(crate) struct MeasuredSection {
    source: Weak<ModelState>,
    visible: Vec<Shown>,
    cut: ShownSet,
    cuts: Vec<EarlierCut>,
}

/// What one body's cut came to: the body by its display cell (held weakly, so a cell that went is
/// never matched) and its name, and the outcome. The same display cell is the same geometry at the
/// same place with the same edges, so its cut by the same line is this one.
#[derive(Clone)]
struct EarlierCut {
    cell: Weak<dyn std::any::Any + Send + Sync>,
    name: String,
    outcome: SectionCut,
}

impl EarlierCut {
    /// Whether this is `body`'s cut: the same display cell, still held, and the same name.
    fn of(&self, body: &ModelBody) -> bool {
        self.name == body.name && self.cell.upgrade().is_some_and(|cell| Arc::ptr_eq(&cell, &body.display_identity()))
    }
}

/// Like [`measured`], reusing a cut when its source and filtered bodies still match.
/// The caller keeps the entry only while the cut specification is unchanged.
pub(crate) fn measured_with_section<'a>(
    shown: &'a std::result::Result<ShownSet, Unmeasured>,
    view: &DrawnView,
    section: Option<&'a mut Option<MeasuredSection>>,
    mut omitted: impl FnMut(&ModelBody),
) -> std::result::Result<(Cow<'a, ShownSet>, Extents), Unmeasured> {
    let mut set = shown.as_ref().map_err(|why| *why)?.of_view(view);
    if set.bodies.is_empty() {
        return Err(Unmeasured::NothingChosen);
    }
    // A shaded view prepares lines before its picture. Give both the same drawable
    // parts, so line projection cannot retry a failed part at another tolerance
    // and refuse the whole view. Keep each remaining part's original world index.
    if view.uses_picture_meshes() && !warm_mesh_in_place(set.bodies.iter().filter_map(|b| set.body(b))) {
        let set = set.to_mut();
        set.bodies.retain(|part| {
            let Some(body) = set.state.bodies.get(part.index) else { return false };
            if body.reference_ready() {
                return true;
            }
            omitted(body);
            false
        });
        if set.bodies.is_empty() {
            return Err(Unmeasured::TessellationFailed);
        }
    }
    let Some(cut) = view.cut.as_ref().filter(|cut| not_cut_yet_kind(cut.line.kind()).is_none()) else {
        let extents = measure(&set, &view.drawn())?;
        return Ok((set, extents));
    };
    // Read before the cut: a revolved section is placed from what its parent shows.
    let parent = if cut.revolved() { Some(parent_middle(&set, cut)?) } else { None };
    let set = match section {
        Some(kept) => retained_section(&set, cut, kept)?,
        None => Cow::Owned(sectioned(&set, cut)?),
    };
    let extents = match &cut.faces_only {
        Some(_) => measure_cut_faces(&set, cut, view, parent)?,
        None => measure(&set, &view.drawn())?,
    };
    Ok((set, extents))
}

/// The middle of what the parent of a section along `cut` shows of `set`, on the parent's plane: the
/// point on the parent's centre. A revolved section takes every setting that chooses its parts from its
/// parent, so `set` is the parent's own; a parent that is a section too shows what its cut keeps.
fn parent_middle(set: &ShownSet, cut: &Cut) -> std::result::Result<Vec2, Unmeasured> {
    let above = cut.faces_only.as_ref().and_then(|only| only.parent_cut.as_deref());
    let extents = match above {
        Some(above) => measure(&sectioned(set, above)?, &cut.parent)?,
        None => measure(set, &cut.parent)?,
    };
    Ok(extents.model.center())
}

/// The extents of the cut faces of `set`, a section along `cut` that `view` shows alone: their exact
/// outlines' box, with no display mesh read. `parent` is the point on the parent's centre, for a
/// revolved section.
fn measure_cut_faces(set: &ShownSet, cut: &Cut, view: &ResolvedView, parent: Option<Vec2>) -> std::result::Result<Extents, Unmeasured> {
    let (faces, _) = hatch::face_outlines(set, cut, &view.drawn(), CHORD_MM / view.scale.value.factor());
    let model = faces.iter().fold(Aabb2::EMPTY, |all, face| all.union(&face.bounds));
    if model.is_empty() {
        return Err(Unmeasured::NoCutFaces);
    }
    let runs = faces.iter().flat_map(|face| &face.edges);
    let error_mm = runs.filter_map(|(_, run)| run.sampled_mm).fold(0.0, f64::max);
    // The turn about the cutting line keeps what runs along the line and takes the depth square to it
    // ([`CuttingLine::basis`]), so on the parent's plane the faces only shift, square to the line,
    // until their middle is on it.
    let about = match (parent, cut.line.points()) {
        (Some(parent), &[a, b]) => cad_geom::loop_lines::stood_off_as(parent, model.center(), [a, b]),
        _ => None,
    };
    Ok(Extents { model, error_mm, bodies: faces.len(), about })
}

/// What a section that shows its cut faces alone draws, but for its hatching.
pub(crate) struct CutFaceLines {
    pub lines: Lines,
    /// Outlines with no edge of the cut body under them, each on its cutting plane.
    pub merged: Vec<(Plane, cad_values::Seg2)>,
    /// Bodies left out, by their index among the set's, and why.
    pub refused: Vec<(usize, String)>,
}

/// The outlines of the cut faces of `set`, a section along `cut` that shows them alone, through
/// `frame`, on paper within `chord_mm`.
pub(crate) fn cut_face_lines(set: &ShownSet, cut: &Cut, frame: &ViewFrame, chord_mm: f64) -> CutFaceLines {
    let (faces, refused) = hatch::face_outlines(set, cut, &frame.basis(), chord_mm / frame.scale().factor());
    let lines = lines::of_cut_faces(set, frame, &faces, chord_mm);
    CutFaceLines { lines, merged: faces.into_iter().flat_map(|face| face.merged).collect(), refused }
}

fn retained_section<'a>(set: &ShownSet, cut: &Cut, kept: &'a mut Option<MeasuredSection>) -> std::result::Result<Cow<'a, ShownSet>, Unmeasured> {
    let source = Arc::downgrade(&set.state);
    if !kept.as_ref().is_some_and(|entry| Weak::ptr_eq(&entry.source, &source) && entry.visible == set.bodies) {
        // A body the change left as it was takes its earlier cut.
        let earlier = kept.take().map(|entry| entry.cuts).unwrap_or_default();
        let (cut, cuts) = sectioned_reusing(set, cut, &earlier)?;
        // Uncut parts can report an interrupted or failed cut, so measure them again next time.
        if cut.uncut.is_some() {
            return Ok(Cow::Owned(cut));
        }
        *kept = Some(MeasuredSection { source, visible: set.bodies.clone(), cut, cuts });
    }
    kept.as_ref().map(|entry| Cow::Borrowed(&entry.cut)).ok_or(Unmeasured::NothingChosen)
}

/// Outcome of cutting one model body along a section plane.
#[derive(Clone)]
enum SectionCut {
    /// Kept (whole or cut) on the kept side, with how its cut faces are told.
    Kept(Box<ModelBody>, Option<CutFaces>, SectionEdges, Arc<hatch::PartNames>),
    /// Nothing of the body lies on the kept side.
    Away,
    /// The cut failed or was cancelled: drawn uncut, with the reason.
    Failed(String),
}

/// A conservative subset of the kernel's half-space shortcut, before constructing its tool.
/// Tangencies and near misses still need the original history and cut-face classification.
fn clear_of_plane(body: &ModelBody, plane: &Plane) -> Option<SectionCut> {
    // For retained bodies the regular section constructor resets placement-dependent mesh
    // sharing and creates the two-operand history. Reusing the original body instead can
    // change which tessellation supplies an occurrence, even when the plane misses it.
    solidcraft_kernel::measure::box_clear_behind_plane(&body.body, plane).ok()?.then_some(SectionCut::Away)
}

/// Pre-warms the display meshes of unmeshed bodies in parallel so measuring extents across
/// many-body assemblies does not tessellate serially on one thread. Rigid placements of one
/// definition share one lazy source mesh, so each definition is warmed once.
/// Returns whether every definition supplied its mesh.
fn warm_mesh_in_place<'a>(bodies: impl Iterator<Item = &'a ModelBody>) -> bool {
    let mut seen = HashSet::new();
    let cold: Vec<&ModelBody> = bodies
        .filter(|b| {
            !b.reference_ready() && seen.insert(b.placed_definition().unwrap_or_else(|| Arc::as_ptr(&b.display_identity()) as *const () as usize))
        })
        .collect();
    if let [body] = cold.as_slice() {
        let _ = body.mesh_in_place();
    } else if cold.len() > 1 {
        solidcraft_kernel::map_on_threads(&cold, 16, |&b| {
            let _ = b.mesh_in_place();
        });
    }
    cold.iter().all(|b| b.reference_ready())
}

/// What a section view along `cut` shows of `set`: each model body cut along the line (by its plane
/// for a full section, by its kept region for a half or offset one; [`ModelBody::section`] and
/// [`ModelBody::offset_section`] remember it), the side its arrows point to kept, and a body with nothing
/// on that side left out. Reference parts show whole around the cut, as context. Mesh bodies have no
/// faces to cut, so they show whole, and so does a body whose cut fails: [`ShownSet::uncut`] says
/// which. A section of its cut faces alone shows only the bodies its line cuts, and leaves out those it
/// can't. Each body keeps its place among the state's bodies, so picking a line still finds its part.
fn sectioned(set: &ShownSet, cut: &Cut) -> std::result::Result<ShownSet, Unmeasured> {
    sectioned_reusing(set, cut, &[]).map(|(set, _)| set)
}

// Count whole section passes on the calling thread, including those that find warm body caches.
#[cfg(test)]
thread_local! {
    pub(crate) static SECTION_RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// [`sectioned`], taking the cut of a body `earlier` holds unchanged ([`EarlierCut::of`]) instead of
/// cutting it again; with what each body's cut came to now, for the next.
fn sectioned_reusing(set: &ShownSet, cut: &Cut, earlier: &[EarlierCut]) -> std::result::Result<(ShownSet, Vec<EarlierCut>), Unmeasured> {
    #[cfg(test)]
    SECTION_RUNS.set(SECTION_RUNS.get() + 1);
    let offset = cut.line.kind().cuts_by_region();
    // A section of its cut faces alone shows no body it doesn't cut.
    let whole_too = cut.faces_only.is_none();
    let planes = cut.line.planes(&cut.parent).map_err(|e| e.to_string());
    let mut state = ModelState::clone(&set.state);
    let mut bodies = Vec::new();
    let mut uncut_placements = Vec::new();
    let mut skipped = SkippedCuts::default();
    let mut cut_bodies = BTreeMap::new();
    let to_cut: Vec<&ModelBody> = match &planes {
        Ok(_) => set.bodies.iter().filter(|s| !s.reference).filter_map(|s| set.body(s)).filter(|b| !b.body.is_mesh()).collect(),
        Err(_) => Vec::new(),
    };
    let cut_one = |body: &ModelBody, planes: &[Plane]| -> SectionCut {
        if solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled()) {
            return SectionCut::Failed("cancelled".into());
        }
        if cut.line.kind() == SectionKind::Full
            && let [plane] = planes
            && let Some(outcome) = clear_of_plane(body, plane)
        {
            return outcome;
        }
        let section = if offset {
            body.offset_section(&cut.line, &cut.parent)
        } else {
            match planes.first() {
                Some(plane) => body.section(plane),
                None => return SectionCut::Failed("no plane".into()),
            }
        };
        // An offset line's steps shorter than the body's tolerance are closed, for its cut as
        // for its cut faces.
        let own;
        let planes = if offset {
            match body.section_line(&cut.line).and_then(|line| line.planes(&cut.parent)) {
                Ok(closed) => {
                    own = closed;
                    own.as_slice()
                }
                Err(e) => return SectionCut::Failed(e.to_string()),
            }
        } else {
            planes
        };
        match section {
            Ok(Some(section)) => {
                // A body that only touches the plane is shown whole, and nothing of it is hatched.
                let telling = hatch::cut_faces(&body.body, &section.body, planes);
                let mut edges = if offset { hatch::offset_joins(&section.body, planes, telling.as_ref()) } else { SectionEdges::default() };
                if telling.is_some() {
                    edges.wall_edges = hatch::shared_wall_edges(&section.body, planes);
                }
                let names = match hatch::part_names(&body.body, &section.body) {
                    Ok(names) => Arc::new(names),
                    Err(solidcraft_kernel::KernelError::Stopped(_)) => return SectionCut::Failed("cancelled".into()),
                    Err(e) => return SectionCut::Failed(e.to_string()),
                };
                SectionCut::Kept(Box::new(section), telling, edges, names)
            }
            Ok(None) => SectionCut::Away,
            Err(e) => SectionCut::Failed(e.to_string()),
        }
    };
    // Each body's earlier cut where it is unchanged; only the others are cut.
    let reused: Vec<Option<SectionCut>> = to_cut.iter().map(|body| earlier.iter().find(|e| e.of(body)).map(|e| e.outcome.clone())).collect();
    let fresh: Vec<&ModelBody> = to_cut.iter().zip(&reused).filter(|(_, r)| r.is_none()).map(|(body, _)| *body).collect();
    let mut cut_now = match &planes {
        Ok(planes) if fresh.len() > 1 => {
            // These are exact cuts, not tessellations. On a mesher's local Rayon
            // thread each nested Boolean starts fresh workers. Plain kernel threads
            // can use the shared pool and still return cuts in input order.
            solidcraft_kernel::map_on_threads(&fresh, crate::mesh_lines::WORKERS, |&body| {
                solidcraft_kernel::guard("section worker", || Ok(cut_one(body, planes)))
            })
            .into_iter()
            .map(|r| match r {
                Some(Ok(cut)) => cut,
                Some(Err(e)) => SectionCut::Failed(e.to_string()),
                None => SectionCut::Failed("section worker failed".into()),
            })
            .collect::<Vec<_>>()
            .into_iter()
        }
        Ok(planes) => fresh.iter().map(|&body| cut_one(body, planes)).collect::<Vec<_>>().into_iter(),
        Err(_) => Vec::new().into_iter(),
    };
    let outcomes: Vec<SectionCut> = reused
        .into_iter()
        .map(|r| r.unwrap_or_else(|| cut_now.next().unwrap_or_else(|| SectionCut::Failed("missing section result".into()))))
        .collect();
    let cuts: Vec<EarlierCut> = to_cut
        .iter()
        .zip(&outcomes)
        .filter(|(_, outcome)| !matches!(outcome, SectionCut::Failed(_)))
        .map(|(body, outcome)| EarlierCut { cell: Arc::downgrade(&body.display_identity()), name: body.name.clone(), outcome: outcome.clone() })
        .collect();
    let mut results = outcomes.into_iter();
    let mut section_edges = BTreeMap::new();
    let mut part_names = BTreeMap::new();
    let mut closed: Option<String> = None;
    for shown in &set.bodies {
        let Some(body) = set.body(shown) else { continue };
        if shown.reference {
            bodies.extend(whole_too.then(|| shown.clone()));
            continue;
        }
        if body.body.is_mesh() {
            skipped.record(None);
            if whole_too {
                uncut_placements.push(UncutPlacement { shown: bodies.len(), failure: None });
                bodies.push(shown.clone());
            }
            continue;
        }
        let outcome = match &planes {
            Ok(_) => results.next().unwrap_or_else(|| SectionCut::Failed("missing section result".into())),
            Err(why) => SectionCut::Failed(why.clone()),
        };
        match outcome {
            SectionCut::Kept(_, None, ..) if !whole_too => {}
            SectionCut::Kept(section, telling, edges, names) => {
                if offset && closed.is_none() {
                    closed = body.section_note(&cut.line).ok().flatten();
                }
                if let Some(slot) = state.bodies.get_mut(shown.index) {
                    if !edges.omitted.is_empty() || !edges.partial.is_empty() || !edges.silhouettes.is_empty() || !edges.wall_edges.is_empty() {
                        section_edges.insert(shown.index, edges);
                    }
                    if let Some(telling) = telling {
                        cut_bodies.insert(shown.index, telling);
                    }
                    part_names.insert(shown.index, names);
                    *slot = *section;
                }
                bodies.push(shown.clone());
            }
            SectionCut::Away => {}
            SectionCut::Failed(why) => {
                skipped.record(Some(&why));
                if whole_too {
                    uncut_placements.push(UncutPlacement { shown: bodies.len(), failure: Some(why) });
                    bodies.push(shown.clone());
                }
            }
        }
    }
    if !whole_too && bodies.is_empty() {
        return Err(if skipped.meshes + skipped.failed > 0 { Unmeasured::NoCutFaces } else { Unmeasured::NotCut });
    }
    if set.bodies.iter().any(|b| !b.reference) && !bodies.iter().any(|b| !b.reference) {
        return Err(Unmeasured::CutAway);
    }
    let uncut = skipped.reason(whole_too);
    Ok((
        ShownSet {
            state: Arc::new(state),
            bodies,
            uncut,
            uncut_placements,
            closed,
            cut: cut_bodies,
            section_edges,
            part_names: Arc::new(part_names),
        },
        cuts,
    ))
}

/// The extents of the bodies `shown` holds, seen on `basis`, or that they have nothing to measure:
/// of its model parts when it has any, as a reference part only shows around them, else of its
/// reference parts.
pub fn measure(shown: &ShownSet, basis: &Plane) -> std::result::Result<Extents, Unmeasured> {
    let has_model = shown.bodies.iter().any(|b| !b.reference);
    let bodies: Vec<&ModelBody> = shown.bodies.iter().filter(|b| !(has_model && b.reference)).filter_map(|b| shown.body(b)).collect();
    warm_mesh_in_place(bodies.iter().copied());
    let extents = bodies.into_iter().fold(Extents { model: Aabb2::EMPTY, error_mm: 0.0, bodies: 0, about: None }, |e, body| Extents {
        model: e.model.union(&body.mesh_bounds_in(basis)),
        error_mm: e.error_mm.max(body.display_tol()),
        bodies: e.bodies + 1,
        about: None,
    });
    if extents.model.is_empty() { Err(Unmeasured::NoBodies) } else { Ok(extents) }
}

/// What a view of `shown` shows on `basis`: its `extents`, each side grown on its own towards the box
/// that also holds its reference parts, `percent` of the way. A side no reference part passes stays
/// exactly where it is, and at 0 no reference part is measured.
pub fn shows(shown: &ShownSet, basis: &Plane, extents: &Extents, percent: f64) -> Aabb2 {
    if percent <= 0.0 {
        return extents.model;
    }
    let references: Vec<&ModelBody> = shown.bodies.iter().filter(|b| b.reference).filter_map(|b| shown.body(b)).collect();
    warm_mesh_in_place(references.iter().copied());
    let all = references.into_iter().fold(extents.model, |all, body| all.union(&body.mesh_bounds_in(basis)));
    let part = percent / 100.0;
    let side = |from: f64, to: f64| if from == to { from } else { from * (1.0 - part) + to * part };
    let model = extents.model;
    Aabb2 {
        min: Vec2::new(side(model.min.x, all.min.x), side(model.min.y, all.min.y)),
        max: Vec2::new(side(model.max.x, all.max.x), side(model.max.y, all.max.y)),
    }
}

/// The view through `basis` at `scale` on paper, with the middle of the model's box (model mm on its
/// plane) at `centre`, however far reference parts grow what it shows, so it stays lined up with its
/// projected views: the one rule the snapshot and saved views are placed by.
pub fn frame(basis: Plane, scale: Scale, model: &Aabb2, centre: Vec2, cmd: &str) -> Result<ViewFrame> {
    ViewFrame::new(basis, scale, model.center(), centre).map_err(|e| bad(cmd, e.to_string()))
}

/// The frame saved view `view` draws through, its middle ([`Extents::middle`]) at `centre` on paper:
/// the model's middle, except a detail view's, whose boundary's centre is there, so the region
/// it shows sits on its place whatever else the model holds, and a revolved section's, which has its
/// parent's middle there, so it sits at its cutting line. Through its basis turned
/// ([`ResolvedView::drawn`]); a detail view is never turned, nor drawn from a turned view.
pub fn view_frame(view: &ResolvedView, extents: &Extents, centre: Vec2, cmd: &str) -> Result<ViewFrame> {
    let (basis, middle) = match view.detail {
        Some(boundary) => (view.basis, boundary.centre()),
        None => (view.drawn(), extents.middle()),
    };
    ViewFrame::new(basis, view.scale.value, middle, centre).map_err(|e| bad(cmd, e.to_string()))
}

/// A detail view's boundary as `frame` draws it: the window its lines are cut to, on paper.
pub fn detail_window(boundary: &Boundary, frame: &ViewFrame) -> Shape {
    let map = frame.paper_map();
    match boundary.shape() {
        Shape::Circle { centre, radius } => Shape::Circle { centre: map.apply(centre), radius: radius * map.scale() },
        Shape::Rectangle(b) => {
            let (a, c) = (map.apply(b.min), map.apply(b.max));
            Shape::Rectangle(Aabb2 { min: Vec2::new(a.x.min(c.x), a.y.min(c.y)), max: Vec2::new(a.x.max(c.x), a.y.max(c.y)) })
        }
    }
}

/// Saved view `id` of `drawing`, one of `s`'s design's drawings, on its sheet: the extents of what it
/// shows on its plane ([`measured`]; a view's source is the design the drawing is in), grown by
/// [`shows`] and its overlays' [`reach`], at its scale, with the model's middle on its centre ([`Drawing::view_centre`]); with nothing to
/// measure, a placeholder [`PLACEHOLDER_MM`] each way round its centre. It reads the model as it
/// is evaluated: no model is evaluated, but a view of another configuration evaluates a copy of the
/// design ([`copy_for`]); the design is unchanged.
pub fn on_sheet(s: &Session, drawing: &Drawing, id: u64, cmd: &str) -> Result<OnSheet> {
    on_sheet_from(&mut ViewSessions::new(s), drawing, id, cmd)
}

/// Where a saved view puts what it draws on its sheet ([`view_on_sheet`]).
pub(crate) struct ViewOnSheet {
    pub breaks: Option<solidcraft_geom::drawing_break::BreakMap>,
    /// The frame its records are laid out through, centred on the view.
    pub frame: ViewFrame,
    /// The middle of what it draws, on the frame's plane: on the view's centre, but for a revolved
    /// section, which is at its cutting line ([`Extents::about`]), and a detail.
    pub middle: Vec2,
    /// The view's centre, in paper mm from the sheet's lower-left corner.
    pub centre: Vec2,
    /// Its sheet's size, in paper mm.
    pub size: Vec2,
    /// What its lines and records are drawn with: its line group and line weights.
    pub line_group: solidcraft_geom::paper::line::Pens,
    /// Its turn on its sheet, in degrees anticlockwise: what is laid out on its own axes turns by it.
    pub rotation: f64,
}

/// Where view `id` of `d` puts what it draws on its sheet, as the sheet draws it, for a dimension or a
/// note on the view: its frame, centre, sheet size and line group, measured from where the design
/// places its parts ([`on_sheet`]; an occurrence move not captured yet is left out), its frame from the
/// page while the page would draw it so ([`crate::drawing_scene::page_frame`]). A full section places what points at the model
/// as any view does; the edges its cut makes have no model references (#13046).
/// A missing or unsupported view, or one with nothing to measure, returns
/// [`crate::drawing_scene::NOT_DRAWN`]. A view that draws no model edges, a flat
/// pattern view ([`no_model_edges`]), has no place for what points at the model
/// ([`crate::drawing_scene::NO_PLACE`]). `points_at_model` says whether what asks does, as the
/// sheet's rule reads it: a dimension always, a note when it has leaders.
pub(crate) fn view_on_sheet(s: &Session, d: &Drawing, id: u64, points_at_model: bool, cmd: &str) -> std::result::Result<ViewOnSheet, &'static str> {
    use crate::drawing_scene::{NO_PLACE, NOT_DRAWN, designed};
    let copy = (!s.pending_moves.is_empty()).then(|| designed(s));
    let s = copy.as_ref().unwrap_or(s);
    let view = d.resolve_view(id).map_err(|_| NOT_DRAWN)?;
    if points_at_model && no_model_edges(d, id).is_some() {
        return Err(NO_PLACE);
    }
    if not_drawable_apart(&view).is_some() || not_cut_yet(&view).is_some() {
        return Err(NOT_DRAWN);
    }
    // The page measured the view to draw it: measured again only if it would draw it otherwise now.
    let (through, middle) = match crate::drawing_scene::page_frame(s, d, id, &view) {
        Some(drawn) => drawn,
        None => {
            #[cfg(test)]
            VIEWS_MEASURED.set(VIEWS_MEASURED.get() + 1);
            let on = on_sheet(s, d, id, cmd).ok().filter(|on| on.unmeasured.is_none()).ok_or(NOT_DRAWN)?;
            (view_frame(&view, &on.extents, Vec2::ZERO, cmd).map_err(|_| NOT_DRAWN)?, on.extents.model.center())
        }
    };
    let sheet = d.views.iter().find(|v| v.id == id).and_then(|v| d.sheets.iter().find(|sheet| sheet.id == v.sheet));
    let (Ok(centre), Some(Ok(size))) = (d.view_centre(id), sheet.map(|sheet| sheet.sheet.size_mm())) else {
        return Err(NOT_DRAWN);
    };
    let breaks = d.view(id).ok_or(NOT_DRAWN)?.break_map(view.scale.value).map_err(|_| NOT_DRAWN)?;
    Ok(ViewOnSheet { frame: through, middle, centre, size, line_group: view.pens(), rotation: view.rotation, breaks })
}

#[cfg(test)]
thread_local! {
    /// How many views [`view_on_sheet`] measured on this thread rather than reading them off the page (tests).
    pub(crate) static VIEWS_MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// [`on_sheet`], drawn from `sessions`: one read of several views makes each copy once.
pub fn on_sheet_from(sessions: &mut ViewSessions, drawing: &Drawing, id: u64, cmd: &str) -> Result<OnSheet> {
    let view = drawn_view(sessions.placed, drawing, id).map_err(|e| bad(cmd, e.to_string()))?;
    if let Some(of) = &view.flat {
        return flat_on_sheet(drawing, id, &flat(sessions.placed, of, view.rotation, cmd), cmd);
    }
    let centre = drawing.view_centre(id).map_err(|e| bad(cmd, e.to_string()))?;
    let shown = shown_by(sessions, &view);
    let measured = measured(&shown, &view).map(|(set, e)| (e, drawn_box(sessions, &view, &set, &e)));
    placed(&view, measured, centre, cmd)
}

/// The box view `view` draws on its plane: what [`shows`] grows `extents` of `set`, the parts it
/// measured ([`measured`]), to, grown by its overlays' [`reach`], each made from `sessions`. What a
/// view is placed by, and fitted to when it is made without a scale.
pub fn drawn_box(sessions: &mut ViewSessions, view: &DrawnView, set: &ShownSet, extents: &Extents) -> Aabb2 {
    let turned = view.drawn();
    let around = shows(set, &turned, extents, view.reference_shown_percent);
    let overlays = overlays(sessions, view, set);
    reach(around, overlays.iter().filter_map(|(_, set)| set.as_ref().ok()), &turned)
}

/// Flat pattern view `id` of `drawing` on its sheet, from its `flat` as already read: [`on_sheet`] for
/// a flat view, so a command that has read the flat doesn't read it again.
pub fn flat_on_sheet(drawing: &Drawing, id: u64, flat: &Result<Flat>, cmd: &str) -> Result<OnSheet> {
    let view = drawing.resolve_view(id).map_err(|e| bad(cmd, e.to_string()))?;
    let centre = drawing.view_centre(id).map_err(|e| bad(cmd, e.to_string()))?;
    placed(&view, flat_measured(flat), centre, cmd)
}

/// A flat pattern view's extents and what it shows, from its [`flat`]: [`placed`]'s input.
pub fn flat_measured(flat: &Result<Flat>) -> std::result::Result<(Extents, Aabb2), Unmeasured> {
    let flat = flat.as_ref().map_err(|_| Unmeasured::NoFlat)?;
    Ok((flat.extents(), flat.model))
}

/// A view drawing as `view` does on its sheet, from what [`measure`] and [`shows`] said of it, with the
/// model's middle on `centre`; with nothing to measure, the placeholder.
pub fn placed(view: &ResolvedView, measured: std::result::Result<(Extents, Aabb2), Unmeasured>, centre: Vec2, cmd: &str) -> Result<OnSheet> {
    let (mut placed, frame) = unbroken_placement(view, measured, centre, cmd)?;
    if placed.unmeasured.is_none()
        && let Some(breaks) = &view.breaks
    {
        let map = breaks.map(view.scale.value).map_err(|e| bad(cmd, e.to_string()))?;
        placed.boundary = solidcraft_feature_drawing::view_break::boundary(&frame, &map, placed.boundary).map_err(|e| bad(cmd, e.to_string()))?;
    }
    Ok(placed)
}

/// The original view on the sheet, before a saved break is applied to its contents.
pub(crate) fn unbroken_placement(
    view: &ResolvedView,
    measured: std::result::Result<(Extents, Aabb2), Unmeasured>,
    centre: Vec2,
    cmd: &str,
) -> Result<(OnSheet, ViewFrame)> {
    let scale = view.scale.value;
    let (extents, shows, unmeasured) = match measured {
        Ok((extents, shows)) => (extents, shows, None),
        Err(why) => {
            let half = PLACEHOLDER_MM / 2.0 / scale.factor();
            let model = Aabb2 { min: Vec2::new(-half, -half), max: Vec2::new(half, half) };
            (Extents { model, error_mm: 0.0, bodies: 0, about: None }, model, Some(why))
        }
    };
    // A detail view's boundary is its region's: it shows nothing past it.
    let shows = view.detail.map_or(shows, |region| region.shape().bounds());
    let frame = view_frame(view, &extents, centre, cmd)?;
    let boundary = frame.boundary(&shows).map_err(|e| bad(cmd, e.to_string()))?;
    Ok((OnSheet { boundary, extents, unmeasured }, frame))
}

/// Each of `views` of `drawing` (one of `s`'s design's) whose boundary leaves its sheet's drawing
/// space ([`Sheet::drawing_space`]), sides included, or lies over its title block, with where it
/// sits: what a change of paper or block, or a move to another sheet, leaves outside. Nothing is moved.
pub fn outside(s: &Session, drawing: &Drawing, views: &[u64], cmd: &str) -> Result<Vec<(u64, OnSheet)>> {
    let (mut out, mut sessions) = (Vec::new(), ViewSessions::new(s));
    for &id in views {
        let view = drawing.view(id).ok_or_else(|| bad(cmd, format!("no view {}", ids::encode(id))))?;
        let placed = on_sheet_from(&mut sessions, drawing, id, cmd)?;
        if leaves(paper(drawing, view.sheet, cmd)?.as_ref(), &placed, cmd)? {
            out.push((id, placed));
        }
    }
    Ok(out)
}

/// Sheet `id` of `drawing`.
pub fn sheet<'a>(drawing: &'a Drawing, id: u64, cmd: &str) -> Result<&'a Sheet> {
    drawing.sheets.iter().find(|s| s.id == id).map(|s| &**s).ok_or_else(|| bad(cmd, format!("no sheet {}", ids::encode(id))))
}

/// The sheet's drawing context with its drafting border resolved for layout.
pub(crate) fn paper<'a>(drawing: &'a Drawing, id: u64, cmd: &str) -> Result<std::borrow::Cow<'a, Sheet>> {
    drawing.resolved_sheet(sheet(drawing, id, cmd)?).map_err(|error| bad(cmd, error.to_string()))
}

/// Where a sheet's views belong: inside `space` and off `block`. One rule for the views [`outside`]
/// lists, the views `drawing.check` lists and the scale a view is fitted at.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    pub space: Aabb2,
    pub block: Option<Aabb2>,
}

impl Room {
    /// `sheet`'s: its drawing space ([`Sheet::drawing_space`]) and its title block.
    pub fn on(sheet: &Sheet, cmd: &str) -> Result<Room> {
        let space = sheet.drawing_space().map_err(|e| bad(cmd, e.to_string()))?;
        let block = sheet.title_block_outline().map_err(|e| bad(cmd, e.to_string()))?;
        Ok(Room { space, block })
    }

    /// Whether `boundary` is off the block: drawn up to it, a side on its outline, it is.
    pub fn clear_of_block(&self, boundary: &Aabb2) -> bool {
        self.block.is_none_or(|block| !block.inflated(-EPS).overlaps(boundary))
    }

    /// Whether `boundary` is where a view belongs. Drawn up to the border, its sides on it, it is
    /// inside: the margin takes rounding.
    pub fn holds(&self, boundary: &Aabb2) -> bool {
        let space = self.space.inflated(EPS);
        space.contains(boundary.min) && space.contains(boundary.max) && self.clear_of_block(boundary)
    }

    /// The room that keeps `by` from this one's border and block: the space pulled in by `by` on every side and
    /// the block grown by `by`. A view this room holds is `by` clear of both.
    pub fn inset(&self, by: f64) -> Room {
        Room { space: self.space.inflated(-by), block: self.block.map(|block| block.inflated(by)) }
    }
}

/// Whether a view `placed` on `sheet` isn't where its [`Room`] says: [`outside`]'s rule.
pub fn leaves(sheet: &Sheet, placed: &OnSheet, cmd: &str) -> Result<bool> {
    Ok(!Room::on(sheet, cmd)?.holds(&placed.boundary))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `source` path takes everything under it, `[]` only the design's own bodies, and a `hide`
    /// path wins over a `source` path above it.
    #[test]
    fn a_body_is_drawn_under_a_source_path_and_no_hide_path() {
        let list = |paths: &[&[u64]]| paths.iter().map(|p| p.to_vec()).collect::<Vec<Vec<u64>>>();
        let paths: [&[u64]; 5] = [&[], &[1], &[1, 2], &[1, 2, 3], &[4]];
        let cases: [(Option<Vec<Vec<u64>>>, Vec<Vec<u64>>, [bool; 5]); 4] = [
            (None, list(&[&[1, 2]]), [true, true, false, false, true]),
            (Some(list(&[&[1, 2]])), list(&[]), [false, false, true, true, false]),
            (Some(list(&[&[]])), list(&[]), [true, false, false, false, false]),
            (Some(list(&[&[1], &[4]])), list(&[&[1, 2]]), [false, true, false, false, true]),
        ];
        for (source, hide, want) in cases {
            let filter = Filter::new(source.as_deref(), &hide, &[]);
            let got = paths.map(|p| filter.keeps(p, "Body"));
            assert_eq!(got, want, "{source:?} {hide:?}");
        }
    }

    /// `hide_bodies` leaves out one body by its path and its name, and no other: not its namesake at
    /// another path, nor another body at its path. A hide path or an unchosen source says why first.
    #[test]
    fn a_hidden_body_is_left_out_by_its_path_and_name() {
        let hidden = [HiddenBody { path: vec![], body: "Door".into() }, HiddenBody { path: vec![1, 2], body: "Door".into() }];
        let filter = Filter::new(None, &[], &hidden);
        assert!(!filter.keeps_all());
        let kept = [(&[][..], "Door"), (&[][..], "Carcass"), (&[1][..], "Door"), (&[1, 2][..], "Door"), (&[1, 2][..], "Shelf")]
            .map(|(path, body)| filter.keeps(path, body));
        assert_eq!(kept, [false, true, true, false, true]);
        let (hide, source) = (vec![vec![1]], vec![vec![4]]);
        assert!(matches!(Filter::new(None, &hide, &hidden).why(&[1, 2], "Door"), Some(Why::Hidden(&[1]))));
        assert!(matches!(Filter::new(Some(&source), &[], &hidden).why(&[], "Door"), Some(Why::NotChosen)));
        assert!(Filter::new(None, &[], &[]).keeps_all());
    }

    /// Seeded paths and choices: the filter always agrees with the rule worked out the long way.
    #[test]
    fn seeded_choices_agree_with_the_rule() {
        let pick = |seed: u64, salt: u64, n: u64| ((seed ^ salt).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33) % n;
        let path = |seed: u64, salt: u64| -> Vec<u64> { (0..pick(seed, salt, 4)).map(|i| 1 + pick(seed, salt + 10 + i, 3)).collect() };
        for seed in 1..=500u64 {
            let sources: Vec<Vec<u64>> = (0..pick(seed, 1, 3)).map(|i| path(seed, 100 + i * 20)).collect();
            let hides: Vec<Vec<u64>> = (0..pick(seed, 2, 3)).map(|i| path(seed, 200 + i * 20)).filter(|p| !p.is_empty()).collect();
            let hidden: Vec<HiddenBody> =
                (0..pick(seed, 5, 3)).map(|i| HiddenBody { path: path(seed, 300 + i * 20), body: format!("B{}", pick(seed, 400 + i, 2)) }).collect();
            let (body, name) = (path(seed, 3), format!("B{}", pick(seed, 6, 2)));
            let source = (pick(seed, 4, 2) == 0).then_some(sources.as_slice());
            let under = |p: &Vec<u64>| if p.is_empty() { body.is_empty() } else { body.starts_with(p) };
            let long_way = (source.is_none() || sources.iter().any(under))
                && !hides.iter().any(under)
                && !hidden.iter().any(|h| h.path == body && h.body == name);
            let filter = Filter::new(source, &hides, &hidden);
            assert_eq!(filter.keeps(&body, &name), long_way, "seed {seed}: {body:?} {name} {sources:?} {hides:?} {hidden:?}");
        }
    }

    #[test]
    fn full_section_skips_only_boxes_clear_of_the_plane() {
        let mut s = Session::default();
        s.execute("solid.box", &serde_json::json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "A"})).unwrap();
        let set = shown(&s).unwrap();
        let body = set.body(&set.bodies[0]).unwrap();
        let plane = |z| Plane { origin: cad_values::Vec3::new(0.0, 0.0, z), ..Plane::XY };
        assert!(clear_of_plane(body, &plane(-1.0)).is_none(), "retained bodies need their section history");
        assert!(matches!(clear_of_plane(body, &plane(11.0)), Some(SectionCut::Away)));
        for z in [-1e-12, 0.0, 5.0, 10.0, 10.0 + 1e-12] {
            assert!(clear_of_plane(body, &plane(z)).is_none(), "z = {z}");
        }
    }

    /// Parallel section cuts, extents measurement and reference growth match sequential per-body
    /// sectioning in exact body order, cut-face map, extents and repeated determinism.
    #[test]
    fn parallel_section_cut_preserves_order_and_matches_serial() {
        use solidcraft_doc::drawing::cutting_line::{ArrowSide, CuttingLine};
        use solidcraft_geom::drawing_view::NamedView;

        let mut s = Session::default();
        // 10 boxes: 2 wholly below z = 10, 6 spanning z = 10, 2 wholly above z = 10.
        for i in 0..10 {
            let (z0, h) = match i {
                0 | 1 => (0.0, 5.0),
                8 | 9 => (15.0, 10.0),
                _ => (0.0, 20.0),
            };
            s.execute(
                "solid.box",
                &serde_json::json!({
                    "length": 15,
                    "width": 15,
                    "height": h,
                    "corner": [25 * i, 0, z0],
                    "body_name": format!("Part {i}"),
                    "operation": "new",
                }),
            )
            .unwrap();
        }
        let set = shown(&s).unwrap();
        let parent = NamedView::Front.basis();
        let line = CuttingLine::new(SectionKind::Full, vec![Vec2::new(-10.0, 10.0), Vec2::new(300.0, 10.0)], ArrowSide::Left).unwrap();
        let cut = Cut { parent, line, hatch_thin_faces: false, faces_only: None };
        let plane = cut.line.planes(&cut.parent).unwrap().into_iter().next().unwrap();

        let par_a = sectioned(&set, &cut).unwrap();
        let par_b = sectioned(&set, &cut).unwrap();
        assert_eq!(par_a.bodies, par_b.bodies);
        assert_eq!(par_a.cut, par_b.cut);
        assert_eq!(par_a.uncut, par_b.uncut);

        let mut serial_bodies = Vec::new();
        let mut serial_cut = BTreeMap::new();
        for item in &set.bodies {
            let body = set.body(item).unwrap();
            if let Some(section) = body.section(&plane).unwrap() {
                if let Some(telling) = hatch::cut_faces(&body.body, &section.body, std::slice::from_ref(&plane)) {
                    serial_cut.insert(item.index, telling);
                }
                serial_bodies.push(item.clone());
            }
        }
        assert_eq!(par_a.bodies, serial_bodies);
        assert_eq!(par_a.cut, serial_cut);
        assert_eq!(par_a.uncut, None);
        assert_eq!(par_a.cut.len(), 6);

        let extents = measure(&par_a, &plane).unwrap();
        let serial_model = par_a.bodies.iter().filter_map(|b| par_a.body(b)).fold(Aabb2::EMPTY, |acc, b| acc.union(&b.mesh_bounds_in(&plane)));
        assert_eq!(extents.model, serial_model);
        assert_eq!(extents.bodies, par_a.bodies.len());
        assert_eq!(shows(&par_a, &plane, &extents, 50.0), extents.model);
    }

    /// A cancelled kernel watch stops parallel section cuts without cutting remaining bodies.
    #[test]
    fn section_cut_respects_watch_cancellation() {
        use solidcraft_doc::drawing::cutting_line::{ArrowSide, CuttingLine};
        use solidcraft_geom::drawing_view::NamedView;

        struct Cancelled;
        impl solidcraft_kernel::watch::Watch for Cancelled {
            fn cancelled(&self) -> bool {
                true
            }
            fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
        }

        let mut s = Session::default();
        for i in 0..4 {
            s.execute(
                "solid.box",
                &serde_json::json!({
                    "length": 10,
                    "width": 10,
                    "height": 20,
                    "corner": [20 * i, 0, 0],
                    "body_name": format!("Block {i}"),
                    "operation": "new",
                }),
            )
            .unwrap();
        }
        let set = shown(&s).unwrap();
        let parent = NamedView::Front.basis();
        let line = CuttingLine::new(SectionKind::Full, vec![Vec2::new(-10.0, 10.0), Vec2::new(100.0, 10.0)], ArrowSide::Left).unwrap();
        let cut = Cut { parent, line, hatch_thin_faces: false, faces_only: None };
        let result = solidcraft_kernel::watch::watching(Arc::new(Cancelled), || sectioned(&set, &cut)).unwrap();
        assert!(result.cut.is_empty());
        assert!(result.uncut.as_deref().is_some_and(|why| why.contains("cancelled")), "{:?}", result.uncut);
        let summary = result.uncut_summary(None).1.unwrap();
        assert_eq!((summary.count, summary.names.as_str()), (4, "Block 0, Block 1, Block 2, …"));
        assert_eq!(result.bodies, set.bodies);
        for shown in &result.bodies {
            assert!(result.body(shown).unwrap().body.same(&set.body(shown).unwrap().body));
        }

        // Both occurrences of a single definition remain whole. The name on the
        // sheet belongs to the part, not either occurrence's generated world name.
        let (assembly, _) = crate::drawing_scene::tests::two_cubes();
        let copies = shown(&assembly).unwrap();
        let result = solidcraft_kernel::watch::watching(Arc::new(Cancelled), || sectioned(&copies, &cut)).unwrap();
        let summary = result.uncut_summary(None).1.unwrap();
        assert_eq!((summary.count, summary.names.as_str()), (2, "Cube ×2"));
        let (why, summary) = result.uncut_summary(Some(&BTreeSet::from([1])));
        let summary = summary.unwrap();
        assert_eq!((summary.count, summary.names.as_str()), (1, "Cube"));
        assert_eq!(why.as_deref(), Some("1 body is drawn uncut: cancelled"));
        assert_eq!(result.bodies, copies.bodies);
    }

    /// The same part at two placements counts twice, including a later copy after the
    /// examples have filled up. A long name is shortened only for display.
    #[test]
    fn uncut_warning_counts_placements_and_bounds_the_names() {
        let mut names = UncutNames::default();
        let long = "長".repeat(50);
        for name in ["Pin", "Cover\n", "Co\tver", &long, "Omitted", "Pin"] {
            names.add(name);
        }
        let summary = names.summary(6).unwrap();
        assert_eq!(summary.count, 6);
        assert_eq!(summary.names, format!("Pin ×2, Cover ×2, {}…, …", "長".repeat(32)));
        assert!(UncutNames::default().summary(0).is_none());
    }

    /// A half section keeps three quarters (#13046). On the front view (paper x is model X, paper y
    /// is model Z) the line runs along Z = 10 to X = 20, then turns up, away from its arrows below
    /// it: the 40 x 20 x 20 box loses its upper left quarter (X < 20, Z > 10), 4 000 of 16 000 mm³.
    /// Only the first part cuts, so the box's one cut face is hatched, and the whole half still
    /// reaches the box's far end.
    #[test]
    fn a_half_section_keeps_three_quarters() {
        use solidcraft_doc::drawing::cutting_line::{ArrowSide, CuttingLine};
        use solidcraft_geom::drawing_view::NamedView;

        let mut s = Session::default();
        s.execute("solid.box", &serde_json::json!({"length": 40, "width": 20, "height": 20})).unwrap();
        let set = shown(&s).unwrap();
        let points = vec![Vec2::new(-10.0, 10.0), Vec2::new(20.0, 10.0), Vec2::new(20.0, 30.0)];
        let cut = Cut {
            parent: NamedView::Front.basis(),
            hatch_thin_faces: false,
            faces_only: None,
            line: CuttingLine::new(SectionKind::Half, points, ArrowSide::Right).unwrap(),
        };
        assert_eq!(not_cut_yet_kind(SectionKind::Half), None);

        let half = sectioned(&set, &cut).unwrap();
        assert_eq!((half.bodies.len(), half.cut.len(), half.uncut.as_deref()), (1, 1, None));
        let kept = half.body(&half.bodies[0]).unwrap();
        assert!((kept.volume().unwrap() - 12_000.0).abs() < 1e-6, "{:?}", kept.volume());
        let bounds = kept.body.exact_bounds().unwrap();
        assert!((bounds.max.x - 40.0).abs() < 1e-9 && (bounds.max.z - 20.0).abs() < 1e-9, "{bounds:?}");
    }

    /// H71: a spot picked on Top holds Under, the sheet below it, but not in the configuration that has Under 5 mm
    /// lower. A view with Top slid 5 mm along x draws Under slid along with it in the design, and where it is in the other
    /// configuration. The design keeps its own ties.
    #[test]
    fn a_view_of_another_configuration_holds_parts_by_its_own_welds_h71() {
        use serde_json::json;
        let mut s = Session::default();
        s.execute("parameters.add", &json!({"name":"gap","expression":"0 mm"})).unwrap();
        for (name, height, z) in [("Under", 1.5, "-1.5 mm - gap"), ("Top", 1.0, "0 mm")] {
            s.execute("component.activate", &json!({"component":"root"})).unwrap();
            s.execute("component.create", &json!({"name":name,"grounded":false})).unwrap();
            s.execute("solid.box", &json!({"length":60,"width":40,"height":height,"corner":[-30, -20, z],"body_name":name})).unwrap();
        }
        s.execute("component.activate", &json!({"component":"root"})).unwrap();
        s.execute("config.configure", &json!({"params":["gap"]})).unwrap();
        for (row, gap) in [("Far", "5 mm"), ("Near", "0 mm")] {
            s.execute("config.row", &json!({"name":row,"values":{"param:gap":gap}})).unwrap();
        }
        s.execute("config.activate", &json!({"row":"Near"})).unwrap();
        let (_, face) = s.world_state().unwrap().body("Top").unwrap().body.nearest_face([0.0, 0.0, 1.0].into()).unwrap();
        let picks = json!({"point":[{"body":"Top","index":face,"face":[0.0,0.0,1.0]}]});
        s.execute("weld.create", &json!({"weld_type":"spot","size":{"d":5},"picks":picks})).unwrap();
        let _ = s.with_weld_beads(s.world_state().unwrap());
        let at = json!({"point":[0,0,0],"z":[1,0,0]});
        s.execute("joint.as_built", &json!({"type":"slider","name":"Slide","a":0,"b":"Top","at":at})).unwrap();

        let (joint, far) = (s.doc.assembly.joints[0].id, s.doc.configs.rows.iter().find(|row| row.name == "Far").unwrap().id);
        let ties = s.doc.weld_touches.lock().unwrap().clone();
        let corner = |configuration: Option<u64>, slid: Option<f64>, name: &str| {
            let pose = slid.map(|by| (joint, vec![by.to_bits()])).into_iter().collect();
            let copy = copy_for(&s, &Choice { configuration, pose, ..Choice::default() }).unwrap_or_else(|_| panic!("{configuration:?} {slid:?}"));
            copy.session.world_state().unwrap().body(name).unwrap().body.exact_bounds().unwrap().min
        };
        for (configuration, along, z) in [(None, true, -1.5), (Some(far), false, -6.5)] {
            let slid = |name: &str| corner(configuration, Some(5.0), name).x - corner(configuration, None, name).x;
            let (top, under) = (slid("Top"), slid("Under"));
            assert!((top.abs() - 5.0).abs() < 1e-6, "{configuration:?}: Top slid {top}");
            assert!((under - if along { top } else { 0.0 }).abs() < 1e-6, "{configuration:?}: Under slid {under}");
            assert!((corner(configuration, Some(5.0), "Under").z - z).abs() < 1e-6, "{configuration:?}");
        }
        assert_eq!(*s.doc.weld_touches.lock().unwrap(), ties, "the design's own ties stay");
    }

    #[test]
    fn copy_for_config_only_study_applies_model_keys_and_evaluates() {
        let mut s = Session::default();
        s.execute("parameters.add", &serde_json::json!({"name": "len", "expression": "50 mm"})).unwrap();
        s.execute("component.create", &serde_json::json!({"name": "Part"})).unwrap();
        s.execute("solid.box", &serde_json::json!({"length": "len", "width": 10, "height": 10})).unwrap();
        s.execute("component.activate", &serde_json::json!({"component": "root"})).unwrap();
        s.execute("config.configure", &serde_json::json!({"params": ["len"]})).unwrap();
        s.execute("config.row", &serde_json::json!({"name": "Small", "values": {"param:len": "20 mm"}})).unwrap();
        s.execute("motion.study", &serde_json::json!({"name": "ModelOnly", "steps": 10, "configs": [{"step": 0, "config": "Small"}]})).unwrap();
        s.execute("motion.study", &serde_json::json!({"name": "NoModel", "steps": 10, "configs": []})).unwrap();

        let drw = s.execute("drawing.create", &serde_json::json!({})).unwrap();
        let sheet = drw["sheets"][0]["id"].clone();
        let view_str = s.execute("drawing.view.base", &serde_json::json!({"sheet": sheet, "scale": "1:1"})).unwrap()["view"].clone();
        s.execute("drawing.view.edit", &serde_json::json!({"view": view_str, "set": {"pose": {"study": "ModelOnly", "step": 5}}})).unwrap();
        let view_id = s.doc.drawings[0].views[0].id;
        let view = s.doc.drawings[0].resolve_view(view_id).unwrap();

        let choice = ViewSessions::new(&s).choice(&view);
        assert!(choice.evaluates(), "model-keyed study should require evaluation");
        let copy = copy_for(&s, &choice).unwrap();
        assert_eq!(copy.session.doc.param("len").map(|p| p.expr.as_str()), Some("20 mm"));
        let bounds = copy.session.model.state().bodies[0].outline_bounds();
        assert!((bounds.max.x - bounds.min.x - 20.0).abs() < 1e-6, "expected 20 mm rebuilt box, got {bounds:?}");

        s.execute("drawing.view.edit", &serde_json::json!({"view": view_str, "set": {"pose": {"study": "NoModel", "step": 5}}})).unwrap();
        let plain_view = s.doc.drawings[0].resolve_view(view_id).unwrap();
        assert!(!ViewSessions::new(&s).choice(&plain_view).evaluates(), "joint/non-model study stays lightweight");
    }
}
