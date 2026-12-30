//! Frame Member (`frame.member`): structural members along the lines of a frame sketch and between
//! pairs of points. Lines and points are picked in the view into the path, where consecutive points
//! pair up in pick order; the section is a built-in profile with its dimensions, or the profiles
//! picked in another sketch. Anchor, angle, mirror and the up axis place the section on each member.
//!
//! Trim/Extend (`frame.trim`): members picked in the view trimmed or extended to other members
//! (butt joints), planar faces or planes, with the end that moves and a weld gap.

use crate::dialogs::tool_body::{PickLayout, ToolBody, picks_range, render};
use crate::tool_form::Field;
use cad_values::Vec2;
use serde_json::{Map, Value, json};
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::frame::{self, Anchor, CornerType, MemberProfile, SectionView, TrimEnd, TrimMemberRef, TrimTarget};
use solidcraft_engine::doc::frame_corners::CORNER_TOL;
use solidcraft_engine::doc::frame_library;
use solidcraft_engine::doc::{FeatureKind, PlaneRef, ProfileSel};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::io::catalog::Definition;
use solidcraft_engine::io::library::{PlaceRow, Status};
use solidcraft_engine::sketch::CurveKind;
use solidcraft_engine::{Sel, Session};
use std::collections::BTreeMap;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind, curves_sketch, profile_indices, put, shown_expr};
use crate::selection::{
    AXES, BODIES, CONSTRUCTION_POINTS, EDGES, EXTERNAL_POINTS, FACES, ORIGIN, PLANES, POINTS, PROFILES, SKETCH_LINES, SNAP_POINTS, SelInput,
    SelectionExt as _, VERTICES, is_point,
};
use crate::viewport::Hit;

/// The anchors as `frame.member` names them, and their labels, in `frame::Anchor::ALL` order
/// (the hot points in the view, `place_gizmo::frame_anchor`, go by it).
pub(crate) const ANCHORS: &[(&str, &str)] = &[
    ("origin", "Origin"),
    ("center", "Center"),
    ("centroid", "Centroid"),
    ("top_left", "Top Left"),
    ("top", "Top Middle"),
    ("top_right", "Top Right"),
    ("left", "Left Middle"),
    ("right", "Right Middle"),
    ("bottom_left", "Bottom Left"),
    ("bottom", "Bottom Middle"),
    ("bottom_right", "Bottom Right"),
];

/// The corner types as `frame.member` names them, and their labels.
pub(crate) const CORNER_TYPES: [(&str, &str); 4] = [("auto", "Auto"), ("none", "None"), ("mitre", "Mitre"), ("butt", "Butt")];
/// [`CORNER_TYPES`]' Auto and None.
const AUTO: usize = 0;
const NONE: usize = 1;

/// Whether the frame's Flip means anything for the corner type `index`: which member runs through.
/// Not under Auto, which has no one corner to act on.
fn flips(index: usize) -> bool {
    matches!(CORNER_TYPES.get(index), Some(("butt", _)))
}

/// Whether a frame of type `frame` cuts tubes where they cross (every type but None, #4003): a
/// crossing is then a corner an override may name, by Auto's rules.
fn splits(frame: usize) -> bool {
    frame != NONE
}

/// Whether an override row's Flip means anything for its type `index`: Auto's flip swaps the two
/// tubes' roles at its corner.
fn override_flips(index: usize) -> bool {
    index == AUTO || flips(index)
}

/// The types an override row offers on a frame of type `frame`: Auto only on an Auto frame (on any
/// other an Auto override builds as the frame's type, spec A6).
pub(crate) fn override_choices(frame: usize) -> &'static [(&'static str, &'static str)] {
    if frame == AUTO { &CORNER_TYPES } else { CORNER_TYPES.get(NONE..).unwrap_or_default() }
}

/// What an override of type `corner` builds as on a frame of type `frame` (spec A6).
fn override_type(corner: usize, frame: usize) -> usize {
    if corner == AUTO && frame != AUTO { frame } else { corner }
}

fn corner_name(index: usize) -> &'static str {
    CORNER_TYPES.get(index).map_or("none", |c| c.0)
}

fn corner_index(corner: &CornerType) -> usize {
    let name = serde_json::to_value(corner).ok();
    CORNER_TYPES.iter().position(|c| name.as_ref().and_then(Value::as_str) == Some(c.0)).unwrap_or(NONE)
}

/// The up axes as `frame.member` names them, and their labels: world +Z (the default) first.
const UP_AXES: &[(&str, &str)] = &[("Z", "Z"), ("Y", "Y"), ("X", "X"), ("-Z", "-Z"), ("-Y", "-Y"), ("-X", "-X")];

/// The anchor at `index` in [`ANCHORS`], whose order is `Anchor::ALL`'s.
pub(crate) fn anchor_at(index: usize) -> Option<Anchor> {
    Anchor::ALL.get(index).copied()
}

/// The index of `anchor` in [`ANCHORS`] (the inverse of [`anchor_at`]).
pub(crate) fn anchor_index(anchor: Anchor) -> Option<usize> {
    Anchor::ALL.iter().position(|a| *a == anchor)
}

/// How near (mm) a `locate` worked out again from the offsets must come to the one the dialog
/// holds for that one to stay: float noise does not rewrite a feature's located point.
const SAME_LOCATE: f64 = 1e-5;

/// A group of lines and how its members sit on them, while another group is shown.
#[derive(Clone, Debug, Default)]
pub struct Group {
    card: crate::tool_form::draft_id::DraftId,
    pub lines: Vec<Sel>,
    pub anchor: usize,
    /// The located profile point (`frame.member`'s `locate`), shown as Offset A and B while the
    /// group is shown: kept with its group so an edit leaves the group's members where they are
    /// attached.
    pub locate: Option<[f64; 2]>,
    /// The offset from its anchor the group is placed by (`frame.member`'s `offset`), sent in
    /// place of `locate`.
    pub from_anchor: Option<[f64; 2]>,
    pub point: Option<String>,
    pub angle: String,
    pub mirror: bool,
    pub name: String,
}

/// The Frame Member dialog's values (the picks are its selection inputs).
#[derive(Clone, Debug)]
pub struct Member {
    /// Every line of the frame sketch, now and as lines are added, not only the lines picked.
    pub all: bool,
    /// The picked curves, in pick order, make one continuous member along a tangent path.
    pub continuous: bool,
    /// The built-in profile (an index into `frame::profile_kinds`), used when no section is picked.
    pub kind: usize,
    /// Each built-in profile's dimensions, its required ones then its optional ones; kept per
    /// profile so switching back finds them again. An empty optional one takes its default.
    pub dims: Vec<Vec<String>>,
    /// A profile sketch whose whole drawn section is the member's (nested loops alternating), as
    /// a feature made that way keeps it while no section is picked.
    pub whole: Option<u64>,
    /// Where the cross-section comes from: built-in library, a sketch in this design, or a DXF /
    /// SolidCraft file.
    pub section_source: crate::frame_section_picker::SectionSource,
    /// Companion 2D Section Picker sheet state (used by both `Sketch` and `From File`).
    /// Boxed so `Kind::Frame` does not enlarge the `Dialog::kind` enum.
    pub picker: Box<crate::frame_section_picker::SectionPicker>,
    pub anchor: usize,
    pub locate: Option<[f64; 2]>,
    /// Offset A and B: how far the section is moved from its anchor, along its own axes as drawn
    /// (A its width, B its height; not the world's X and Y; both empty: none). The user's
    /// intention: saved as the member's `offset` (`from_anchor`), and worked out (`sync_offset`)
    /// into the shown group's `locate`, again when the profile, Anchor, Mirror or Angle change.
    pub offset: [String; 2],
    /// Offset A and B in mm as applied: sent as the member's `offset`, which stays measured from
    /// the anchor when a parameter changes the section, in place of `locate`. None: the member
    /// sits at its anchor, or at a `locate` it was made with.
    pub from_anchor: Option<[f64; 2]>,
    /// The offset text `locate` was last worked out from (or shown from): a different text is an
    /// edit to apply.
    offset_applied: [String; 2],
    /// The `locate` this dialog last wrote or showed as offsets: a different one was set
    /// elsewhere (Edit Feature, a script, another group shown) and shows as the offsets from the
    /// anchor.
    locate_written: Option<[f64; 2]>,
    /// The parameters without `locate` (`base_params`) `locate` was last worked out for: other
    /// ones (a dimension, the Anchor, Mirror) work it out again from the offsets.
    params_applied: Option<String>,
    /// A library profile, used when no section is picked: the design's own by its id, or a library
    /// entry by its id (`<library id>/<entry id>`), which the design copies when the member is made.
    pub library: Option<String>,
    /// The library folder browsed (its category levels, outermost first); `None` is the built-in
    /// profiles, an empty folder the profiles without a category.
    pub folder: Option<Vec<String>>,
    /// The name Save to Library gives the section; empty names it after the profile.
    pub save_name: String,
    /// The category Save to Library files the section under, levels split by `/`; empty files it
    /// under the profile's kind.
    pub save_category: String,
    /// Save to Library was pressed: the section is added once the window can change the design
    /// ([`save_requested`]).
    pub save_requested: bool,
    /// The Save as and Category rows are shown (Save to Library was pressed once).
    pub save_open: bool,
    /// A placement point by name beyond the anchors (a kind's own points, a library profile's), or
    /// with a library profile any point the member names instead of the profile's default.
    pub point: Option<String>,
    pub angle: String,
    pub mirror: bool,
    /// The world axis that is up for the profile (an index into `UP_AXES`; 0, Z, is the default).
    pub up: usize,
    pub name: String,
    pub groups: Vec<Group>,
    pub current: usize,
    /// The path's items as last synced ([`Member::sync`]); `refs` and `pair_ids` are parallel to it.
    pub path: Vec<Sel>,
    /// For each path item, the lasting point reference (GeoRef JSON) sent back verbatim: the one an
    /// edit loaded it from, or the one a pick was turned into when it was taken, so a point is
    /// never found again from a pick (a snap point is forgotten as others wake); `None` for lines
    /// and for points that came in otherwise (`commands` turns those then). Change the path's
    /// items, then [`Member::sync`] realigns this to them.
    pub refs: Vec<Option<Value>>,
    /// For each path item, the id of the pair an edit loaded it in: a pair whose two points are
    /// still those two keeps its id.
    pub pair_ids: Vec<Option<String>>,
    /// Ghost Frame Members: every frame member and End Cap body is drawn see-through while the
    /// dialog is open, its faces and edges left out of picks, so the points behind and its own
    /// vertices and centreline ends can be picked. Unticked whenever the dialog opens.
    pub ghost: bool,
    /// The tubes clicked in the view (their centrelines' ids, [`Centreline::id`]), for Remove Tube.
    pub picked_tubes: Vec<String>,
    /// How the corners are finished (an index into [`CORNER_TYPES`]), and for Butt whether the
    /// other member runs through.
    pub corner: usize,
    pub flip: bool,
    /// Fit Ends to Earlier Frames: fit this Frame Member's free ends to earlier Frame Members' tubes
    /// (under every corner type but None).
    pub fit_ends: bool,
    /// Coped (#17854): every butt joint of the frame cut to the other tube's real shape (under every type but None).
    pub coped: bool,
    /// The weld gap at every welded end (#17854; under every type but None): empty or 0 sends none.
    pub gap: String,
    /// Each corner picked in Corner Overrides with its own settings.
    pub overrides: Vec<Override>,
    /// The feature's `next_pair` (0 for a new one): the number its next new pair's id takes, at the least.
    pub next_pair: u32,
    /// Each line's own turn about itself, in degrees, by its curve id (`frame.member`'s `turns`): added to its
    /// group's Angle. Set from the Path list's rows; a line no longer picked sends none.
    pub turns: BTreeMap<String, f64>,
    /// Whether the Corner Overrides rows show (the arrow on its line folds them; a new pick
    /// opens them). For this dialog only: not saved.
    pub overrides_open: bool,
    /// The last pick that completed a tube, until the live preview of the path it made is in ([`settle_pick`]).
    pub pending: Option<Box<Pending>>,
}

/// A corner picked into Corner Overrides, with its own settings.
#[derive(Clone, Debug)]
pub struct Override {
    pub pick: Sel,
    /// Its type (an index into [`CORNER_TYPES`]).
    pub corner: usize,
    pub flip: bool,
    /// Its own weld gap; empty: the frame's.
    pub gap: String,
    /// Whether its butt is coped, once chosen on its row; none: the frame's Coped.
    pub coped: Option<bool>,
    /// An edit's: the members in their saved order, and the Flip the row showed for it. While the row's Flip is
    /// unchanged they go back in that order, so OK leaves an order today's rules wouldn't give as it was.
    pub saved: Option<(Vec<String>, bool)>,
}

impl Override {
    /// A new pick: the frame's type `corner`, unflipped, the frame's gap.
    fn new(pick: Sel, corner: usize) -> Override {
        Override { pick, corner, flip: false, gap: String::new(), coped: None, saved: None }
    }
}

/// A pick into the path that completed a tube onto a path that built: taken back if the live
/// preview of the path it made fails ([`settle_pick`]).
#[derive(Clone, Debug)]
pub struct Pending {
    /// The path the pick made, and the commands it sent: a preview of anything else (the path or
    /// a value changed since) is not the pick's.
    after: Vec<Sel>,
    cmds: Vec<(String, Value)>,
    /// What taking it back restores ([`take_back`]).
    back: Back,
}

/// The path's items before a pick, and the member's `path`, `refs` and `pair_ids` with them.
type Back = (Vec<Sel>, Vec<Sel>, Vec<Option<Value>>, Vec<Option<String>>);

/// A member of the Frame Member the dialog previews, as its live preview made it: its id (a
/// sketch line's, or a pair's as the preview numbered it), which of the path's pairs it is (none
/// for a line), the frame sketch of a line, and its centreline's ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Centreline {
    pub id: String,
    pub pair: Option<usize>,
    pub sketch: Option<u64>,
    pub a: cad_values::Vec3,
    pub b: cad_values::Vec3,
}

/// How near the pointer a centreline lights up and takes a click, in points.
const TUBE_PX: f32 = 8.0;

/// The centrelines of the Frame Members a preview's commands made or changed (the features its
/// replies name).
pub(crate) fn centrelines(p: &solidcraft_engine::Preview) -> Vec<Centreline> {
    p.replies.iter().filter_map(|r| r.get("feature").and_then(Value::as_u64)).flat_map(|id| feature_centrelines(p, id)).collect()
}

/// The centrelines of Frame Member feature `id` among a preview's features, in member order:
/// its lines', then its pairs', as the document's own segments place them.
fn feature_centrelines(p: &solidcraft_engine::Preview, id: u64) -> Vec<Centreline> {
    let Some(f) = p.doc.feature(id) else { return Vec::new() };
    let FeatureKind::FrameMember { path_sketch, pairs, .. } = &f.kind else { return Vec::new() };
    let Ok(segments) = frame::member_segments(&p.doc, &p.model.state_before(id), f) else { return Vec::new() };
    // The pairs' members come last, in the pairs' order, which is the order of the path's pairs.
    let first_pair = segments.len().saturating_sub(pairs.len());
    segments
        .into_iter()
        .enumerate()
        .map(|(k, (id, a, b))| {
            let pair = k.checked_sub(first_pair);
            Centreline { id, pair, sketch: path_sketch.filter(|_| pair.is_none()).map(|s| s.0), a, b }
        })
        .collect()
}

/// The bodies of the Frame Members a preview's commands made or changed, each with its member's
/// id (a line's, a pair's, or a piece's `L>X`, [`frame::members_of_bodies`]) and its mesh: a Path
/// row and its member light together.
pub(crate) fn member_bodies(p: &solidcraft_engine::Preview) -> Vec<(String, String, std::sync::Arc<solidcraft_engine::geom::Mesh>)> {
    let features = p.replies.iter().filter_map(|r| r.get("feature").and_then(Value::as_u64)).filter_map(|id| p.doc.feature(id));
    let mut out = Vec::new();
    for f in features.filter(|f| matches!(f.kind, FeatureKind::FrameMember { .. })) {
        let bodies: Vec<_> = p.after.bodies.iter().filter(|b| b.feature == f.id).collect();
        let names: Vec<&str> = bodies.iter().map(|b| b.name.as_str()).collect();
        let Ok(ids) = frame::members_of_bodies(&p.doc, &p.after, f, &names) else { continue };
        out.extend(bodies.iter().zip(ids).filter_map(|(b, id)| Some((id?, b.name.clone(), b.mesh()))));
    }
    out
}

/// The member id of a Path row: a line's own, a pair's as the preview numbered it.
fn row_member<'a>(centrelines: &'a [Centreline], items: &'a [Sel], row: PathRow) -> Option<&'a str> {
    match row {
        PathRow::Line(i) => line_id(items.get(i)),
        PathRow::Pair { number, .. } => {
            let k = number.checked_sub(1)?;
            centrelines.iter().find(|c| c.pair == Some(k)).map(|c| c.id.as_str())
        }
    }
}

/// The line or pair a member id is of: a piece split off where another tube overlaps it (`L>X`)
/// is its line's.
fn member_root(id: &str) -> &str {
    id.split('>').next().unwrap_or(id)
}

/// The bodies of the members of the Path row under the pointer, or of the row a click marked:
/// the view lights them (`viewport::build_highlight`). None while the preview computes: its pairs
/// may be numbered for another path ([`tubes`]).
pub(crate) fn hovered_members(app: &SolveApp) -> Vec<&str> {
    let Some(d) = app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Frame(_)) && !app.preview.busy) else { return Vec::new() };
    let Some((0, hovered)) = d.list_hover.as_ref().or(d.marked.as_ref()) else { return Vec::new() };
    let items = crate::selection::items(&d.inputs, 0);
    let row = path_entries(items).into_iter().find(|r| items.get(r.first()) == Some(hovered));
    let Some(id) = row.and_then(|r| row_member(&app.preview.centrelines, items, r)) else { return Vec::new() };
    app.preview.members.iter().filter(|(m, ..)| member_root(m) == id).map(|(_, b, _)| b.as_str()).collect()
}

/// The Path row that has the member `body`, by its place in the list ([`path_rows`]), with the
/// row's first pick: the row lit when the pointer is on it, and the one a click there takes out
/// (two pairs may start at one point). None while the preview computes, as for
/// [`hovered_members`].
pub(crate) fn row_of_body(app: &SolveApp, body: &str) -> Option<(usize, Sel)> {
    let d = app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Frame(_)) && !app.preview.busy)?;
    let (id, ..) = app.preview.members.iter().find(|(_, b, _)| b == body)?;
    let items = crate::selection::items(&d.inputs, 0);
    let rows = path_entries(items);
    let at = rows.iter().position(|r| row_member(&app.preview.centrelines, items, *r) == Some(member_root(id)))?;
    Some((at, items.get(rows.get(at)?.first())?.clone()))
}

/// The centrelines shown and picked: the open Frame Member dialog's, while its preview is up to
/// date with the path (a preview still computing may be of another path).
fn tubes(app: &SolveApp) -> &[Centreline] {
    let open = app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Frame(_)));
    if open && !app.preview.busy { &app.preview.centrelines } else { &[] }
}

/// What the view's picks take from the dialog, for its pick cache: whether Ghost Frame Members
/// is ticked and the centrelines shown.
pub(crate) fn hash_picks(app: &SolveApp, h: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Frame(m)) if m.ghost).hash(h);
    for c in tubes(app) {
        c.id.hash(h);
        [c.a.x, c.a.y, c.a.z, c.b.x, c.b.y, c.b.z].map(f64::to_bits).hash(h);
    }
}

/// The nearest centreline within [`TUBE_PX`] of `pos`.
pub(crate) fn tube_near(app: &SolveApp, proj: &crate::viewport::Proj, pos: egui::Pos2) -> Option<Hit> {
    tubes(app)
        .iter()
        .filter_map(|c| Some((crate::viewport::seg_dist(pos, proj.to_screen(c.a)?, proj.to_screen(c.b)?), c)))
        .filter(|(d, _)| *d < TUBE_PX)
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, c)| Hit::Centreline { line: c.id.clone() })
}

/// The centreline under the cursor, unless the click would pick something else there (a point,
/// a pair's end, the sketch line a line member lies on): that wins, as it did before tubes could
/// be picked.
pub(crate) fn tube_hover(app: &SolveApp, hits: &[Hit]) -> Option<Hit> {
    let tube = hits.iter().find(|h| matches!(h, Hit::Centreline { .. }))?;
    // Only where a click would pick nothing else: a line or point under it is picked as before.
    crate::viewport::candidate(app, hits).is_none().then(|| tube.clone())
}

fn frame_member(app: &mut SolveApp) -> Option<&mut Member> {
    match app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Frame(m)) => Some(m),
        _ => None,
    }
}

/// A click on a centreline: its tube goes into the picked tubes, or out again.
pub(crate) fn click_tube(app: &mut SolveApp, hit: &Hit) -> bool {
    let Hit::Centreline { line } = hit else { return false };
    let Some(m) = frame_member(app) else { return false };
    match m.picked_tubes.iter().position(|t| t == line) {
        Some(i) => drop(m.picked_tubes.remove(i)),
        None => m.picked_tubes.push(line.clone()),
    }
    true
}

/// A right-click on a centreline: its tube is picked, unless it already is, and the Remove Tube
/// menu opens. False when the click is not on one.
pub(crate) fn open_menu(app: &mut SolveApp, at: egui::Pos2) -> bool {
    // With Right-click confirms on, a right-click confirms the input there as before.
    if app.preferences.right_click_confirms {
        return false;
    }
    let Some(Hit::Centreline { line }) = app.viewport.hover.clone() else { return false };
    let Some(m) = frame_member(app) else { return false };
    if !m.picked_tubes.contains(&line) {
        m.picked_tubes = vec![line];
    }
    crate::context_menu::open_for(app, at, crate::context_menu::Target::FrameTubes);
    true
}

/// The Remove Tube menu: one item for the picked tubes.
pub(crate) fn menu_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
    let n = match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Frame(m)) => m.picked_tubes.len(),
        _ => return Vec::new(),
    };
    vec![crate::context_menu::act("ui.removeTubes", &remove_tubes_label(n), "delete").key("Del").on(n > 0)]
}

/// "Remove Tube", or "Remove N Tubes" for `n` of them.
pub(crate) fn remove_tubes_label(n: usize) -> String {
    let key = if n == 1 { "frame.remove_tubes_one" } else { "frame.remove_tubes_other" };
    solidcraft_ui_text::format(key, &[("count", &n.to_string())])
}

/// Remove Tube on the picked tubes (the menu's item, the Delete key). False with none picked.
pub(crate) fn remove_picked(app: &mut SolveApp) -> bool {
    let Some(picked) = frame_member(app).map(|m| std::mem::take(&mut m.picked_tubes)).filter(|p| !p.is_empty()) else { return false };
    remove_tubes(app, &picked);
    true
}

/// Take tubes `ids` out of the path: a pair's two entries (only this pair's, so a point another
/// pair shares stays), a line's pick. Each other entry keeps its reference and pair id. With All
/// Lines, the lines kept are listed from then on, so the one taken out stays out.
pub(crate) fn remove_tubes(app: &mut SolveApp, ids: &[String]) {
    // While OK computes, the path holds.
    if app.applying.is_some() {
        return;
    }
    // The last finished preview's, busy or not: tubes are picked again whenever the path
    // changes, so a preview still computing is of this same path.
    let all = app.preview.centrelines.clone();
    // A corner override naming a tube taken out (its line or pair id) goes with it, as
    // `frame.remove_member` drops it: a kept one, and a picked corner whose members, as OK would
    // send them now, name it.
    let removed: std::collections::BTreeSet<&str> = all.iter().filter(|t| ids.contains(&t.id)).map(|t| t.id.as_str()).collect();
    let names_removed = |o: &Value| read_override(o).is_some_and(|o| o.lines().any(|m| removed.contains(m)));
    let mut gone_corners = Vec::new();
    if let Some(d) = app.dialog.as_ref()
        && let Kind::Frame(m) = &d.kind
        && let Ok(cmds) = commands(app, m, &d.inputs, &d.extra)
        && let Some(sent) = cmds.first().and_then(|c| c.1.get("corners")).and_then(Value::as_array)
    {
        // The picked corners come first, in order, each a frame sketch point.
        let points = crate::selection::items(&d.inputs, 2).iter().filter(|p| matches!(p, Sel::ExternalSketchPoint { .. }));
        gone_corners = points.zip(sent).filter(|(_, o)| names_removed(o)).map(|(p, _)| p.clone()).collect();
    }
    let Some(d) = app.dialog.as_mut() else { return };
    let (Some(path), Kind::Frame(m)) = (d.inputs.first_mut(), &mut d.kind) else { return };
    m.sync(&path.items);
    let Ok((lines, pairs, _)) = pair_indices(&path.items) else { return };
    let mut gone = std::collections::BTreeSet::new();
    for t in all.iter().filter(|t| ids.contains(&t.id)) {
        match t.pair {
            Some(k) => gone.extend(pairs.get(k).into_iter().flat_map(|(a, b)| [*a, *b])),
            None if m.continuous && t.id == "$path" => gone.extend(lines.iter().copied()),
            None => gone.extend(lines.iter().filter(|i| line_id(path.items.get(**i)) == Some(t.id.as_str()))),
        }
    }
    // The entries and what is kept for each go together, so each keeps its own.
    drop_at(&mut path.items, &gone);
    drop_at(&mut m.path, &gone);
    drop_at(&mut m.refs, &gone);
    drop_at(&mut m.pair_ids, &gone);
    if m.all && all.iter().any(|t| t.pair.is_none() && ids.contains(&t.id)) {
        m.all = false;
        let missing: Vec<Sel> = all
            .iter()
            .filter(|t| t.pair.is_none() && !ids.contains(&t.id))
            .filter(|t| !path.items.iter().any(|s| line_id(Some(s)) == Some(t.id.as_str())))
            .filter_map(|t| Some(Sel::ExternalSketchCurve { sketch: t.sketch?, id: t.id.clone() }))
            .collect();
        path.items.splice(0..0, missing);
    }
    if let Some(corners) = d.inputs.get_mut(2) {
        corners.items.retain(|p| !gone_corners.contains(p));
    }
    if let Some(Value::Array(kept)) = d.extra.get_mut("corners") {
        kept.retain(|o| !names_removed(o));
        if kept.is_empty() {
            d.extra.remove("corners");
        }
    }
    m.picked_tubes.clear();
    prompt(d);
}

/// A sketch line's id, when `item` is one.
fn line_id(item: Option<&Sel>) -> Option<&str> {
    match item? {
        Sel::SketchCurve { id, .. } | Sel::ExternalSketchCurve { id, .. } => Some(id),
        _ => None,
    }
}

/// `v` without the entries at `gone`.
fn drop_at<T>(v: &mut Vec<T>, gone: &std::collections::BTreeSet<usize>) {
    let mut i = 0;
    v.retain(|_| {
        i += 1;
        !gone.contains(&(i - 1))
    });
}

/// The previewed members' centrelines, lit when hovered and when picked for Remove Tube.
pub(crate) fn draw_tubes(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    let t = solidcraft_theme::Tokens::get();
    let picked = match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Frame(m)) => &m.picked_tubes[..],
        _ => &[],
    };
    for c in tubes(app) {
        let (Some(a), Some(b)) = (proj.to_screen(c.a), proj.to_screen(c.b)) else { continue };
        let hovered = matches!(&app.viewport.hover, Some(Hit::Centreline { line }) if *line == c.id);
        let stroke = if hovered {
            egui::Stroke::new(3.0, t.hover_edge)
        } else if picked.contains(&c.id) {
            egui::Stroke::new(2.5, t.sel_edge)
        } else {
            egui::Stroke::new(1.5, t.construction_geom)
        };
        painter.line_segment([a, b], stroke);
    }
}

/// A profile kind's dimension names, in the order its rows (and `Member::dims`) hold them.
fn dim_names(k: &frame::ProfileKind) -> impl Iterator<Item = &'static str> + '_ {
    k.required.iter().chain(k.optional).copied()
}

/// On a Profile switch from kind `from` to `to`, a dimension both show (a width, a height, a
/// wall) keeps what was typed for it, instead of the other kind's own value (owner, 2026-12-17).
/// A dimension still at its kind's default, or left empty, is not carried.
fn carry_typed_dims(kinds: &[frame::ProfileKind], dims: &mut [Vec<String>], from: usize, to: usize) {
    let (Some(old), Some(new)) = (kinds.get(from), kinds.get(to)) else { return };
    let defaults = Member::new().dims;
    let typed: Vec<(&str, String)> = dim_names(old)
        .zip(dims.get(from).into_iter().flatten())
        .zip(defaults.get(from).into_iter().flatten())
        .filter(|((_, v), default)| !v.trim().is_empty() && v != default)
        .map(|((name, v), _)| (name, v.clone()))
        .collect();
    let Some(values) = dims.get_mut(to) else { return };
    for (name, slot) in dim_names(new).zip(values.iter_mut()) {
        if let Some((_, v)) = typed.iter().find(|(n, _)| *n == name) {
            *slot = v.clone();
        }
    }
}

impl Member {
    fn new() -> Member {
        let dims = frame::profile_kinds()
            .iter()
            .map(|k| {
                let example = serde_json::to_value(&k.example).unwrap_or(Value::Null);
                let given = k.required.iter().map(|d| example.get(*d).and_then(Value::as_f64).map(|v| format!("{v} mm")).unwrap_or_default());
                given.chain(k.optional.iter().map(|_| String::new())).collect()
            })
            .collect();
        // A rectangular tube is the most common member.
        let kind = frame::profile_kinds().iter().position(|k| k.kind == "rect_tube").unwrap_or(0);
        Member {
            all: false,
            continuous: false,
            kind,
            dims,
            whole: None,
            section_source: crate::frame_section_picker::SectionSource::Builtin,
            picker: Box::default(),
            anchor: 0,
            locate: None,
            offset: Default::default(),
            from_anchor: None,
            offset_applied: Default::default(),
            locate_written: None,
            params_applied: None,
            library: None,
            folder: None,
            save_name: String::new(),
            save_category: String::new(),
            save_requested: false,
            save_open: false,
            point: None,
            angle: String::new(),
            mirror: false,
            up: 0,
            name: String::new(),
            groups: vec![Group::default()],
            current: 0,
            path: Vec::new(),
            refs: Vec::new(),
            pair_ids: Vec::new(),
            ghost: false,
            picked_tubes: Vec::new(),
            corner: NONE,
            flip: false,
            fit_ends: true,
            coped: false,
            gap: String::new(),
            overrides: Vec::new(),
            next_pair: 0,
            turns: BTreeMap::new(),
            overrides_open: true,
            pending: None,
        }
    }

    /// Realign `refs` and `pair_ids` to the path's `items` after they changed: each point keeps
    /// what it was loaded with, matched in order (a point taken out leaves the others theirs).
    pub fn sync(&mut self, items: &[Sel]) {
        if self.path != items {
            (self.refs, self.pair_ids) = self.aligned(items);
            self.path = items.to_vec();
            // Tubes picked for another path may now be other members.
            self.picked_tubes.clear();
        }
    }

    /// Take entry `at` out of the path `items` with what is kept for it, so each other entry
    /// keeps its own reference and pair id (matching by value would give a shared point's
    /// remaining occurrence the wrong pair's).
    pub fn remove_at(&mut self, items: &mut Vec<Sel>, at: usize) {
        self.remove(items, &std::collections::BTreeSet::from([at]));
    }

    /// Take the Path list's row `row` ([`path_rows`]) out of the path `items`: a pair's row takes
    /// both its points.
    pub fn remove_row(&mut self, items: &mut Vec<Sel>, row: usize) {
        let gone = path_rows(items).into_iter().nth(row).unwrap_or_default().into_iter().collect();
        self.remove(items, &gone);
    }

    /// Take the entries at `gone` out of the path `items`, with what is kept for each.
    fn remove(&mut self, items: &mut Vec<Sel>, gone: &std::collections::BTreeSet<usize>) {
        self.sync(items);
        drop_at(items, gone);
        drop_at(&mut self.path, gone);
        drop_at(&mut self.refs, gone);
        drop_at(&mut self.pair_ids, gone);
        self.picked_tubes.clear();
    }

    /// `refs` and `pair_ids` for `items`, matched against `path` in order.
    fn aligned(&self, items: &[Sel]) -> (Vec<Option<Value>>, Vec<Option<String>>) {
        let mut from = 0;
        items
            .iter()
            .map(|item| {
                let found = if is_point(item) { self.path.iter().skip(from).position(|p| p == item) } else { None };
                let Some(j) = found.map(|k| from + k) else { return (None, None) };
                from = j + 1;
                (self.refs.get(j).cloned().flatten(), self.pair_ids.get(j).cloned().flatten())
            })
            .unzip()
    }
    /// The shown group as it stands, its lines from the Lines input.
    fn shown(&self, inputs: &[SelInput], card: crate::tool_form::draft_id::DraftId) -> Group {
        let lines = crate::selection::items(inputs, 0).to_vec();
        Group {
            card,
            lines,
            anchor: self.anchor,
            locate: self.locate,
            from_anchor: self.from_anchor,
            point: self.point.clone(),
            angle: self.angle.clone(),
            mirror: self.mirror,
            name: self.name.clone(),
        }
    }

    /// Every group as it stands, the shown one included (none is while `current` is past the end).
    pub fn all_groups(&self, inputs: &[SelInput]) -> Vec<Group> {
        let mut groups = self.groups.clone();
        if let Some(g) = groups.get_mut(self.current) {
            *g = self.shown(inputs, g.card);
        }
        groups
    }

    /// Show group `k`: the shown one is kept, `k`'s lines go into the Lines input.
    pub fn show(&mut self, k: usize, inputs: &mut [SelInput]) {
        let groups = self.all_groups(inputs);
        let Some(g) = groups.get(k).cloned() else { return };
        self.groups = groups;
        self.current = k;
        self.pending = None;
        self.anchor = g.anchor;
        self.locate = g.locate;
        self.from_anchor = g.from_anchor;
        self.point = g.point;
        self.angle = g.angle;
        self.mirror = g.mirror;
        self.name = g.name;
        // Offset A and B are read again from this group's placement (`sync_offset`), so the
        // last group's typed offset is not applied to this one.
        self.offset = Default::default();
        self.offset_applied = Default::default();
        self.locate_written = None;
        self.params_applied = None;
        if let Some(i) = inputs.first_mut() {
            i.items = g.lines;
            self.sync(&i.items);
        }
    }

    /// A new, empty group after the others, shown.
    pub fn add_group(&mut self, inputs: &mut [SelInput]) {
        self.groups = self.all_groups(inputs);
        self.groups.push(Group::default());
        self.all = false;
        self.show(self.groups.len() - 1, inputs);
    }

    /// The shown group taken out (never the last one), its neighbour shown.
    pub fn remove_group(&mut self, inputs: &mut [SelInput]) {
        let mut groups = self.all_groups(inputs);
        if groups.len() < 2 || self.current >= groups.len() {
            return;
        }
        groups.remove(self.current);
        let k = self.current.min(groups.len() - 1);
        self.groups = groups;
        // The removed group must not be written back over its neighbour.
        self.current = usize::MAX;
        self.show(k, inputs);
    }
}

/// What the path takes: sketch lines, and the points pairs join.
const PATH: crate::selection::Accept = SKETCH_LINES | VERTICES | POINTS | CONSTRUCTION_POINTS | SNAP_POINTS | ORIGIN;
const NEEDS_PARTNER: &str = "A point needs another point after it";
const PICK_SECOND: &str = "Pick the second point";

/// The dialog for Frame Member or Trim/Extend.
pub fn start(_app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    if id == "frame.trim" {
        return Some((
            Kind::FrameTrim(Trim::default()),
            vec![SelInput::new("Members", BODIES, true), SelInput::new("ui.frame_trim.to", TRIM_TO, true)],
        ));
    }
    (id == "frame.member").then(|| {
        let inputs = vec![
            SelInput::new("Path", PATH, true).ordered_points(),
            SelInput::new("Section (optional)", PROFILES, true),
            // The frame sketch isn't being edited: the view offers its points only to an input
            // that takes other sketches' points alone (`SKETCH_POINTS` would offer the active
            // sketch's instead).
            SelInput::new("Corner Overrides", EXTERNAL_POINTS, true),
        ];
        (Kind::Frame(Member::new()), inputs)
    })
}

/// The pairing rule: consecutive points pair in pick order, and a line between them ends a run.
/// Returns the lines, the pairs and a last point still waiting for its partner; a point followed
/// by a line has none, and is refused.
pub fn pairs_of(items: &[Sel]) -> Result<(Vec<Sel>, Vec<(Sel, Sel)>, Option<Sel>), String> {
    let at = |i: usize| items.get(i).cloned();
    let (lines, pairs, waiting) = pair_indices(items)?;
    Ok((lines.into_iter().filter_map(at).collect(), pairs.into_iter().filter_map(|(a, b)| at(a).zip(at(b))).collect(), waiting.and_then(at)))
}

/// One displayed path row. Paired points expose their tube number in path order.
#[derive(Clone, Copy, Debug)]
pub(super) enum PathRow {
    Line(usize),
    Pair { first: usize, second: usize, number: usize },
}

impl PathRow {
    pub(super) fn first(self) -> usize {
        match self {
            Self::Line(i) => i,
            Self::Pair { first, .. } => first,
        }
    }
    pub(super) fn label(self, label: impl Fn(usize) -> String) -> String {
        match self {
            Self::Line(i) => label(i),
            Self::Pair { first, second, number } => tr!("frame.path_pair_row", n = &number.to_string(), a = &label(first), b = &label(second)),
        }
    }
}

/// A line cannot interrupt a point awaiting its partner. A trailing point is not a displayed row.
fn visit_path_rows(items: &[Sel], mut visit: impl FnMut(PathRow)) -> Result<Option<usize>, ()> {
    let (mut waiting, mut number) = (None, 0);
    for (i, item) in items.iter().enumerate() {
        if is_point(item) {
            if let Some(first) = waiting.take() {
                number += 1;
                visit(PathRow::Pair { first, second: i, number });
            } else {
                waiting = Some(i);
            }
        } else if matches!(item, Sel::SketchCurve { .. } | Sel::ExternalSketchCurve { .. }) {
            if waiting.is_some() {
                return Err(());
            }
            visit(PathRow::Line(i));
        }
    }
    Ok(waiting)
}

fn pair_indices(items: &[Sel]) -> Result<(Vec<usize>, Vec<(usize, usize)>, Option<usize>), String> {
    let (mut lines, mut pairs) = (Vec::new(), Vec::new());
    let waiting = visit_path_rows(items, |row| match row {
        PathRow::Line(i) => lines.push(i),
        PathRow::Pair { first, second, .. } => pairs.push((first, second)),
    })
    .map_err(|()| NEEDS_PARTNER.to_owned())?;
    Ok((lines, pairs, waiting))
}

pub(super) fn path_count(items: &[Sel]) -> usize {
    let mut count = 0;
    visit_path_rows(items, |_| count += 1).map_or(items.len(), |_| count)
}

pub(super) fn path_entries(items: &[Sel]) -> Vec<PathRow> {
    let mut rows = Vec::new();
    if visit_path_rows(items, |row| rows.push(row)).is_err() {
        rows.clear();
        rows.extend((0..items.len()).map(PathRow::Line));
    }
    rows
}

/// Entry indices used when removing a line or an entire pair from a Frame Member path.
pub(crate) fn path_rows(items: &[Sel]) -> Vec<Vec<usize>> {
    path_entries(items)
        .into_iter()
        .map(|row| match row {
            PathRow::Line(i) => vec![i],
            PathRow::Pair { first, second, .. } => vec![first, second],
        })
        .collect()
}

/// A pick of `sel` as [`pick_hit`] takes it, from no particular hit.
#[cfg(test)]
pub(crate) fn pick(app: &SolveApp, d: &mut Dialog, sel: Sel) {
    pick_as(app, d, sel, None);
}

/// [`pick_hit`], a new point taking `given` as its lasting reference when there is one.
fn pick_as(app: &SolveApp, d: &mut Dialog, sel: Sel, given: Option<Value>) {
    // A Trim/Extend point target's reference is fixed as it is taken, as a path point's is.
    if let Kind::FrameTrim(t) = &mut d.kind
        && d.active == 1
        && is_point(&sel)
        && !t.point_refs.iter().any(|(s, _)| *s == sel)
        && let Some(r) = given.clone().or_else(|| point_ref(app, &sel).ok())
    {
        t.point_refs.push((sel.clone(), r));
    }
    let mut before = (matches!(d.kind, Kind::Frame(_)) && d.active == 0).then(|| crate::selection::items(&d.inputs, 0).to_vec());
    // What is kept for each entry goes back with the entries when the pick is refused.
    let back: Option<Back> = match (&before, &d.kind) {
        (Some(items), Kind::Frame(m)) => Some((items.clone(), m.path.clone(), m.refs.clone(), m.pair_ids.clone())),
        _ => None,
    };
    // A point waiting for its partner: clicked again it is taken out, and a line clicked instead
    // takes its place.
    if let Some(at) = before.as_deref().and_then(|b| pair_indices(b).ok()).and_then(|(_, _, waiting)| waiting) {
        let again = is_point(&sel) && before.as_ref().and_then(|b| b.get(at)) == Some(&sel);
        if again || line_id(Some(&sel)).is_some() {
            if let (Some(path), Kind::Frame(m)) = (d.inputs.first_mut(), &mut d.kind) {
                m.remove_at(&mut path.items, at);
            }
            d.error = None;
            prompt(d);
            if again {
                return;
            }
            before = Some(crate::selection::items(&d.inputs, 0).to_vec());
        }
    }
    let picks = match before.as_deref().and_then(|b| other_sketch_ends(app, b, &sel)) {
        Some(ends) => ends.map(|(end, r)| (end, Some(r))).to_vec(),
        None => vec![(sel, given)],
    };
    let mut given = Vec::new();
    for (sel, r) in picks {
        d.pick(&app.session, sel);
        given.push(r);
    }
    let mut given = given.into_iter().flatten();
    let (Some(before), Some(back)) = (before, back) else { return };
    let check = match refusal(app, d, &before) {
        Ok(check) => check,
        Err(why) => return take_back(d, back, &why),
    };
    prompt(d);
    // Each new point's reference is fixed as it is taken: a snap point is known only while it
    // stays among the woken ones (`snap_wake::snapped`), which a long session of picks outlives.
    let items = crate::selection::items(&d.inputs, 0);
    if let Kind::Frame(m) = &mut d.kind {
        for (i, item) in items.iter().enumerate().skip(before.len()).filter(|(_, item)| is_point(item)) {
            if let Some(r) = m.refs.get_mut(i).filter(|r| r.is_none()) {
                *r = given.next().or_else(|| point_ref(app, item).ok());
            }
        }
        if let Some(cmds) = check {
            m.pending = Some(Box::new(Pending { after: items.to_vec(), cmds, back }));
        }
    }
}

/// Take a pick back: the path and what is kept for its entries as they were before it, and the
/// dialog says why.
fn take_back(d: &mut Dialog, (items, path, refs, pair_ids): Back, why: &str) {
    if let Some(input) = d.inputs.first_mut() {
        input.items = items;
    }
    if let Kind::Frame(m) = &mut d.kind {
        (m.path, m.refs, m.pair_ids) = (path, refs, pair_ids);
    }
    d.error = Some(tr!("frame.pick_refused", reason = tr(why)));
}

/// After the live preview is updated: the pick that completed a tube ([`refusal`]) is taken back
/// when the preview of the path it made is in and failed, as the dialog refuses a pick. A preview
/// of any other path, an older one still computing included, takes nothing back.
pub(crate) fn settle_pick(app: &mut SolveApp) {
    // While computing, the preview shows an older path; once done, the dialog's path now.
    if app.preview.busy {
        return;
    }
    let error = app.preview.error.clone();
    if !matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Frame(m)) if m.pending.is_some()) {
        return;
    }
    let now = app.dialog.as_ref().and_then(|d| crate::dialogs::apply_commands(app, d).ok());
    let Some(d) = app.dialog.as_mut() else { return };
    let Kind::Frame(m) = &mut d.kind else { return };
    let Some(pending) = m.pending.take() else { return };
    if let Some(why) = error
        && crate::selection::items(&d.inputs, 0) == pending.after.as_slice()
        && now.as_ref() == Some(&pending.cmds)
    {
        take_back(d, pending.back, &why);
    }
}

/// A pick of `sel`, clicked on `hit`, for the dialog's active input. A pick into Frame Member's
/// path is tried as the live preview builds it: one that would make the feature fail is taken
/// back, and the dialog says why. A ghosted member's centreline end goes in as the point that end
/// is built on ([`end_pick`]), its reference copied rather than found again.
pub(crate) fn pick_hit(app: &SolveApp, d: &mut Dialog, hit: &Hit, sel: Sel) {
    pick_as(app, d, sel, end_pick(&app.session, hit).map(|(_, r)| r));
}

/// The centreline ends of the members Ghost Frame Members draws see-through, as picks offer them:
/// both ends of each shown member of every evaluated Frame Member but the one being edited (whose
/// members are the preview). None while the dialog isn't open with the box ticked.
pub(crate) fn member_ends(app: &SolveApp) -> Vec<Hit> {
    let Some(d) = app.dialog.as_ref().filter(|d| matches!(&d.kind, Kind::Frame(m) if m.ghost)) else { return Vec::new() };
    let s = &app.session;
    let editing = d.editing.map(|(id, _)| id);
    let mut out = Vec::new();
    // ponytail: worked out again each call (each pick and frame while the dialog is open); cache
    // by document and state if a large frame makes that show.
    for f in s.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::FrameMember { .. }) && Some(f.id) != editing) {
        if !s.model.result(f.id).is_some_and(|r| !r.skipped && r.error.is_none()) {
            continue;
        }
        let before = s.model.state_before(f.id);
        let Ok(segments) = frame::member_segments(&s.doc, &before, f) else { continue };
        let FeatureKind::FrameMember { names, .. } = &f.kind else { continue };
        // A copy names its bodies by position among its members (under Auto, each line's pieces), as
        // `end_cap::member` finds them. When they don't pair up (a piece left with no body), they
        // aren't looked up: every end is offered.
        let Some(state) = s.model.result(f.id).map(|r| &r.state) else { continue };
        let made: Vec<&String> = state.bodies.iter().filter(|b| b.feature == f.id).map(|b| &b.name).collect();
        let members = if f.body_names.is_empty() { None } else { frame::copy_line_ids(state, f).ok().flatten() };
        for (line, a, b) in segments {
            // A hidden member (its body, component or occurrence) offers no end to pick: the
            // markers are drawn over everything and would take a click meant for what is shown.
            // Its body: by its member id, or a copy's by position.
            let visible = |body: Option<&String>| body.is_some_and(|b| app.body_visible(b));
            let shown = if f.body_names.is_empty() {
                visible(names.get(&line))
            } else {
                members.as_ref().is_none_or(|ids| visible(ids.iter().position(|id| *id == line).and_then(|k| made.get(k).copied())))
            };
            if !shown {
                continue;
            }
            out.push(Hit::MemberEnd { feature: f.id, line: line.clone(), end: 0, point: a });
            out.push(Hit::MemberEnd { feature: f.id, line, end: 1, point: b });
        }
    }
    out
}

/// What a centreline end is built on, as the path picks it and the reference it keeps: for a
/// sketch line's member, the line's end point (a 3D line's end node); for a pair's, a copy of
/// that pair's first or second point.
pub(crate) fn end_pick(s: &Session, hit: &Hit) -> Option<(Sel, Value)> {
    let Hit::MemberEnd { feature, line, end, .. } = hit else { return None };
    let FeatureKind::FrameMember { path_sketch, pairs, .. } = &s.doc.feature(*feature)?.kind else { return None };
    if let Some(p) = pairs.iter().find(|p| p.id == *line) {
        let g = if *end == 0 { &p.a } else { &p.b };
        return Some((crate::dialogs::point_pick(s, g), serde_json::to_value(g).ok()?));
    }
    let [a, b] = line_ends(s, path_sketch.as_ref()?.0, line, false)?;
    Some(if *end == 0 { a } else { b })
}

/// Line `line` of sketch `sketch`'s two end points, as the path picks them and the references
/// they keep: a sketch line's points, a 3D line's end nodes. With `straight`, only a straight
/// line's (a 3D spline or arc between its ends is not the member its two ends would make).
fn line_ends(s: &Session, sketch: u64, line: &str, straight: bool) -> Option<[(Sel, Value); 2]> {
    let sk = s.doc.sketch(sketch).ok()?;
    let [a, b] = match sk.wire_index(line).and_then(|i| sk.wires.get(i)) {
        Some(w) if straight && (w.fit.len() != 2 || w.arc.is_some()) => return None,
        Some(w) => [format!("{}:0", w.id), format!("{}:{}", w.id, w.fit.len().checked_sub(1)?)],
        None => {
            let CurveKind::Line { a, b } = sk.curves.get(sk.curve_index(line)?)?.kind else { return None };
            [sk.points.get(a)?.id.clone(), sk.points.get(b)?.id.clone()]
        }
    };
    let end = |point: String| (Sel::SketchPoint { id: format!("{sketch}:{point}") }, json!({"sketch": sketch, "point": point}));
    Some([end(a), end(b)])
}

/// A line clicked in another sketch than the path's lines: one Frame Member's lines are one
/// sketch's, so it goes in as its two end points, a pair, unless a point is waiting for its
/// partner (which a line can't be).
fn other_sketch_ends(app: &SolveApp, before: &[Sel], sel: &Sel) -> Option<[(Sel, Value); 2]> {
    let (Sel::ExternalSketchCurve { sketch, id } | Sel::SketchCurve { id, sketch: Some(sketch) }) = sel else { return None };
    let path_sketch = before.iter().find_map(|x| match x {
        Sel::ExternalSketchCurve { sketch, .. } | Sel::SketchCurve { sketch: Some(sketch), .. } => Some(*sketch),
        _ => None,
    })?;
    if path_sketch == *sketch || !pairs_of(before).is_ok_and(|(_, _, waiting)| waiting.is_none()) {
        return None;
    }
    line_ends(&app.session, *sketch, id, true)
}

/// Ctrl+click on a point of the path: its last occurrence goes. False when the click is not that.
pub(crate) fn take_out(app: &mut SolveApp, sel: &Sel) -> bool {
    // While OK computes, the path holds.
    if app.applying.is_some() {
        return false;
    }
    let Some(d) = app.dialog.as_mut().filter(|d| matches!(d.kind, Kind::Frame(_)) && d.active == 0) else { return false };
    if !is_point(sel) || !d.inputs.first_mut().is_some_and(|path| path.ordered_points && path.remove_last(sel)) {
        return false;
    }
    d.focus = true;
    d.error = None;
    prompt(d);
    true
}

/// Is this the dialog's word that it took a pick back? Guidance, not a failure to report.
pub(crate) fn refused_pick(error: &str) -> bool {
    error.starts_with(&tr!("frame.pick_refused", reason = ""))
}

/// After the path changed: a last point waiting for its partner asks for it.
pub(crate) fn prompt(d: &mut Dialog) {
    let waiting = pairs_of(crate::selection::items(&d.inputs, 0)).is_ok_and(|(_, _, w)| w.is_some());
    if waiting {
        d.error = Some(PICK_SECOND.into());
    } else if d.error.as_deref() == Some(PICK_SECOND) {
        d.error = None;
    }
    let items = crate::selection::items(&d.inputs, 0);
    if let Kind::Frame(m) = &mut d.kind {
        m.sync(items);
    }
}

/// Why the path's newest picks (those after `before`) make the feature fail, where that shows
/// without building it; `Ok(Some(commands))` when they complete a tube onto a path that built, for
/// the live preview of those commands to check ([`settle_pick`]).
fn refusal(app: &SolveApp, d: &Dialog, before: &[Sel]) -> Result<Option<Vec<(String, Value)>>, String> {
    let items = crate::selection::items(&d.inputs, 0);
    if items.len() <= before.len() {
        return Ok(None);
    }
    let (lines, pairs, _) = pairs_of(items)?;
    let had = pairs_of(before).map(|(l, p, _)| (l.len(), p.len())).unwrap_or_default();
    // A point now waiting for its partner builds nothing new.
    if (lines.len(), pairs.len()) == had {
        return Ok(None);
    }
    // Defer preview/geometry refusal while the user has chosen Sketch or From File mode but has
    // not yet selected an enclosed area, so valid path picks are kept instead of rolled back.
    if let Kind::Frame(m) = &d.kind {
        let section_pending = match m.section_source {
            crate::frame_section_picker::SectionSource::Builtin => false,
            crate::frame_section_picker::SectionSource::Sketch => crate::selection::items(&d.inputs, 1).profiles().is_empty() && m.whole.is_none(),
            crate::frame_section_picker::SectionSource::File => m.picker.file_selected_regions().is_empty(),
        };
        if section_pending {
            return Ok(None);
        }
    }
    // What fails already (a value, a point gone) is not this pick's doing: its own error shows.
    // Nor is a failure whose path before isn't known to build yet (its preview still computing).
    if had != (0, 0) {
        let mut was = d.clone();
        if let Some(path) = was.inputs.first_mut() {
            path.items = before.to_vec();
        }
        if app.preview.error.is_some() || crate::dialogs::apply_commands(app, &was).is_err() {
            return Ok(None);
        }
    }
    let cmds = crate::dialogs::apply_commands(app, d)?;
    Ok((had == (0, 0) || !app.preview.busy).then_some(cmds))
}

fn tr(text: &str) -> &str {
    solidcraft_ui_text::tr_label(text)
}

/// The dialog's own rows (after the Lines and Section inputs), then under a separator the corner
/// settings with Corner Overrides and a row for each overridden corner; true when Enter was
/// pressed in a value.
pub fn rows(app: &SolveApp, host: &mut impl ToolBody, d: &mut Dialog) -> bool {
    let Kind::Frame(m) = &mut d.kind else { return false };
    let mut enter = member_rows(app, host, m, &mut d.inputs, &d.extra);
    host.separator();
    let labels = CORNER_TYPES.map(|c| c.1);
    render(host, [Field::choice("frame_corner", "Corner Type", &mut m.corner, &labels)]);
    if flips(m.corner) {
        render(host, [Field::toggle("flip", "Flip", &mut m.flip)]);
    }
    // Fit Ends to Earlier Frames, and Coped to the right of its box; the weld Gap under them (a row of its own: beside
    // Coped the card has no room for it). None fits, copes and welds nothing: no Fit Ends, and Coped and Gap greyed.
    let none = m.corner == NONE;
    let mut coped = m.coped && !none;
    let mut items = Vec::new();
    if !none {
        items.push(("", &mut m.fit_ends));
    }
    items.push((solidcraft_ui_text::tr_label("Coped"), &mut coped));
    render(
        host,
        [Field::accessory("fit_ends", crate::tool_form::Accessory::CheckRow { label: if none { "" } else { "Fit Ends to Earlier Frames" }, items })
            .enabled(!none)],
    );
    if !none {
        m.coped = coped;
    }
    enter |= render(host, [Field::expr("gap", "Gap", &mut m.gap, "0 mm").enabled(!none)]);
    // The overridden corner under the pointer in the view lights its row, or the Corner Overrides
    // line while the rows are folded.
    let hovered = match &app.viewport.hover {
        Some(crate::viewport::Hit::SketchPoint { sketch, id, .. }) => Some(Sel::ExternalSketchPoint { sketch: *sketch, id: id.clone() }),
        _ => None,
    };
    let lit = hovered.and_then(|h| crate::selection::items(&d.inputs, 2).iter().position(|p| *p == h));
    let folded = matches!(&d.kind, Kind::Frame(m) if !m.overrides_open);
    let layout = if lit.is_some() && folded { PickLayout::Highlighted("Corner Overrides") } else { PickLayout::Inline };
    picks_range(host, d, &app.session, 2..3, layout);
    let mut crossings: Vec<bool> = crate::selection::items(&d.inputs, 2).iter().map(|p| crossing(&app.session, &d.kind, &d.inputs, p)).collect();
    crossings.extend(kept_crossings(&app.session, d));
    enter | corner_rows(host, d, lit, &crossings)
}

/// Whether input `input` of the dialog folds rows of its own (Frame Member's Corner Overrides)
/// rather than listing its picks: `Some(open)`.
pub(crate) fn folds_own_rows(kind: &Kind, input: usize) -> Option<bool> {
    match kind {
        Kind::Frame(m) if input == 2 => Some(m.overrides_open),
        _ => None,
    }
}

/// The own turn (degrees) the Path list's row for `item` shows: each straight line of a Frame Member that is not one
/// continuous member has one (0 until turned). None for any other row: an arc's, as `frame.member` turns only straight
/// members.
pub(crate) fn row_turn(s: &Session, kind: &Kind, input: usize, item: &Sel) -> Option<f64> {
    let curve = match item {
        Sel::SketchCurve { id, sketch } => Some((id, *sketch)),
        Sel::ExternalSketchCurve { id, sketch } => Some((id, Some(*sketch))),
        _ => None,
    };
    let (Kind::Frame(m), Some((id, sketch))) = (kind, curve) else { return None };
    if input != 0 || m.continuous {
        return None;
    }
    let sketch = sketch.or_else(|| crate::dialogs::curves_sketch_in(s, std::slice::from_ref(id), None));
    let straight = sketch.and_then(|k| s.doc.sketch(k).ok()).is_some_and(|sk| frame::is_straight_curve(sk, id));
    straight.then(|| m.turns.get(id).copied().unwrap_or(0.0))
}

/// Set the own turn of the line `item` of the Path list to `degrees` (0, or a whole turn: none).
pub(crate) fn set_row_turn(kind: &mut Kind, input: usize, item: &Sel, degrees: f64) {
    let (Kind::Frame(m), Sel::SketchCurve { id, .. } | Sel::ExternalSketchCurve { id, .. }) = (kind, item) else { return };
    if input != 0 || !degrees.is_finite() {
        return;
    }
    // Within one turn, as the command takes it: 400 typed is 40.
    let degrees = degrees.rem_euclid(360.0);
    if degrees == 0.0 || degrees >= 360.0 {
        m.turns.remove(id);
    } else {
        m.turns.insert(id.clone(), degrees);
    }
}

/// Fold or open input `input`'s own rows; false when it has none.
pub(crate) fn toggle_own_rows(kind: &mut Kind, input: usize) -> bool {
    match kind {
        Kind::Frame(m) if input == 2 => {
            m.overrides_open = !m.overrides_open;
            true
        }
        _ => false,
    }
}

/// "Corner n", the label of the n-th override row (from 1).
/// What a kept override's row says: the type of one where a point-to-point member ends (Corner
/// Overrides can't pick that corner, but it is no less there), Crossing for one of lines crossing
/// where no sketch point is (`crossing`, [`frame::members_cross`]: it still applies), else Missing
/// corner.
fn kept_corner_text(o: &Value, crossing: bool) -> &str {
    if crossing {
        return tr("Crossing");
    }
    let o = read_override(o);
    let names_pair = o.as_ref().is_some_and(|o| o.lines().any(|id| frame::parse_pair_id(id).is_some()));
    let corner = o.and_then(|o| CORNER_TYPES.get(corner_index(&o.kind)));
    tr(corner.filter(|_| names_pair).map_or("Missing corner", |c| c.1))
}

/// A corner override as the dialog keeps or sends it, read in either shape (`frame.member`'s).
fn read_override(o: &Value) -> Option<frame::CornerOverride> {
    serde_json::from_value(o.clone()).ok()
}

/// The rows that set every corner of `picks` at once, above their own rows: a type (a dash while they differ), a Gap
/// (empty while they differ; the frame's gap as the hint) and Coped. Each sets that value on every one of them
/// ([`set_corners`]). `frame`, `skip` and `labels` as [`corner_rows`] shows a row's type. True when Enter was pressed
/// in the Gap.
fn corners_together(
    host: &mut impl ToolBody,
    m: &mut Member,
    picks: &[Sel],
    (frame, skip, labels): (usize, usize, &[&str]),
    (frame_coped, frame_gap): (bool, &str),
) -> bool {
    let rows: Vec<&Override> = m.overrides.iter().filter(|o| picks.contains(&o.pick)).collect();
    let same = |values: Vec<String>| -> Option<String> {
        let first = values.first().cloned()?;
        values.iter().all(|v| *v == first).then_some(first)
    };
    let title = solidcraft_ui_text::format("ui.frame_corners_together", &[("count", &rows.len().to_string())]);
    let mut options: Vec<&str> = labels.to_vec();
    options.push("—");
    let shown = same(rows.iter().map(|o| override_type(o.corner, frame).saturating_sub(skip).to_string()).collect());
    let mut chosen = shown.and_then(|s| s.parse::<usize>().ok()).unwrap_or(labels.len());
    let before = chosen;
    let mut gap = same(rows.iter().map(|o| o.gap.trim().to_string()).collect()).unwrap_or_default();
    let typed = gap.clone();
    // Ticked when each of the corners it sets is coped: a mitre among them, which has no Coped, doesn't count.
    let copes: Vec<&&Override> = rows.iter().filter(|o| takes_coped(o, frame)).collect();
    let can = !copes.is_empty();
    let was = can && copes.iter().all(|o| o.coped.unwrap_or(frame_coped));
    let mut on = was;
    let fields = vec![
        Field::choice("type", "Corner Type", &mut chosen, &options),
        Field::expr("gap", "Gap", &mut gap, frame_gap),
        Field::toggle("coped", "Coped", &mut on).enabled(can),
    ];
    let enter = render(host, [Field::reference_card("frame_corners_together", &title, "frame_member", true, fields)]);
    let corner = (chosen != before && chosen < labels.len()).then_some(chosen + skip);
    set_corners(m, picks, corner, (gap != typed).then_some(gap.as_str()), (on != was).then_some(on));
    enter
}

/// Whether override `o` can have a Coped of its own on a frame of type `frame`: a butt, or Auto's.
fn takes_coped(o: &Override, frame: usize) -> bool {
    frame != NONE && override_flips(override_type(o.corner, frame))
}

/// Give each of the corners `picks` type `corner`, gap `gap` (empty: the frame's) and Coped `coped`, each when given.
/// A Coped equal to the frame's is the frame's: those corners follow it. Only a corner whose type can be coped (a butt,
/// or Auto's) takes it, as its own tick does.
fn set_corners(m: &mut Member, picks: &[Sel], corner: Option<usize>, gap: Option<&str>, coped: Option<bool>) {
    let (frame, frame_coped) = (m.corner, m.coped);
    for o in m.overrides.iter_mut().filter(|o| picks.contains(&o.pick)) {
        if let Some(c) = corner {
            o.corner = c;
        }
        if let Some(g) = gap {
            o.gap = g.to_string();
        }
        if let Some(c) = coped.filter(|_| takes_coped(o, frame)) {
            o.coped = (c != frame_coped).then_some(c);
        }
    }
}

fn corner_label(n: usize) -> String {
    tr!("ui.frame_corner_number", n = &n.to_string())
}

/// Each picked corner owns its treatment, flip and gap. Viewport hover highlights the same
/// corner in the panel. Unmatched saved overrides remain listed until removed.
fn corner_rows(host: &mut impl ToolBody, d: &mut Dialog, lit: Option<usize>, crossings: &[bool]) -> bool {
    let Kind::Frame(m) = &mut d.kind else { return false };
    let picks = crate::selection::items(&d.inputs, 2).to_vec();
    // A corner taken out forgets its own type and flip: picked again, it starts afresh.
    m.overrides.retain(|o| picks.contains(&o.pick));
    for pick in &picks {
        if !m.overrides.iter().any(|o| o.pick == *pick) {
            // A new pick starts as the feature's type, unflipped, and shows its row.
            m.overrides.push(Override::new(pick.clone(), m.corner));
            m.overrides_open = true;
        }
    }
    let kept: Vec<Value> = d.extra.get("corners").and_then(Value::as_array).cloned().unwrap_or_default();
    if !m.overrides_open && !picks.is_empty() {
        return false;
    }
    let frame = m.corner;
    let frame_coped = m.coped;
    let frame_gap = if m.gap.trim().is_empty() { "0 mm".to_string() } else { m.gap.clone() };
    let mut enter = false;
    let choices = override_choices(frame);
    let skip = CORNER_TYPES.len() - choices.len();
    let labels: Vec<&str> = choices.iter().map(|c| c.1).collect();
    // Two or more picked corners (not crossings, which have only Flip): one type, gap and Coped for them all.
    let together: Vec<Sel> = picks.iter().enumerate().filter(|(n, _)| !crossings.get(*n).copied().unwrap_or(false)).map(|(_, p)| p.clone()).collect();
    if together.len() >= 2 {
        enter |= corners_together(host, m, &together, (frame, skip, &labels), (frame_coped, &frame_gap));
    }
    let mut drop = None;
    for (n, pick) in picks.iter().enumerate() {
        let Some(Override { corner, flip, gap, coped, .. }) = m.overrides.iter_mut().find(|o| o.pick == *pick) else { continue };
        let label = corner_label(n + 1);
        let crossed = crossings.get(n).copied().unwrap_or(false);
        let Sel::ExternalSketchPoint { sketch, id } = pick else { continue };
        let card = format!("frame_corner:{sketch}:{id}");
        let before = override_type(*corner, frame).saturating_sub(skip);
        let mut shown = before;
        let enabled = crossed || override_flips(override_type(*corner, frame));
        let mut shown_flip = *flip && enabled;
        // A butt (or Auto's) here coped on its own; unchosen, it follows the frame's Coped.
        let can_cope = !crossed && override_flips(override_type(*corner, frame)) && frame != NONE;
        let coped_before = coped.unwrap_or(frame_coped);
        let mut shown_coped = coped_before;
        let mut remove = false;
        let remove_tip = solidcraft_ui_text::tr_label("Remove this corner");
        let remove_target = format!("dialog:button:{label}:×");
        let mut fields = vec![
            if crossed {
                Field::value("type", "Corner Type", solidcraft_ui_text::tr_label("Crossing"))
            } else {
                Field::choice("type", "Corner Type", &mut shown, &labels)
            },
            Field::toggle("flip", "Flip", &mut shown_flip).enabled(enabled),
            Field::expr("gap", "Gap", gap, &frame_gap),
        ];
        if !crossed {
            fields.push(Field::toggle("coped", "Coped", &mut shown_coped).enabled(can_cope));
        }
        enter |= host.highlighted(
            &label,
            lit == Some(n),
            [Field::reference_card(&card, &label, "frame_member", true, fields).with_card_delete(solidcraft_ui_intent::form::CardDelete {
                tooltip: remove_tip,
                target: &remove_target,
                clicked: &mut remove,
            })],
        );
        if remove {
            drop = Some(pick.clone());
        }
        if shown != before {
            *corner = shown + skip;
        }
        if enabled {
            *flip = shown_flip;
        }
        // Ticked back to the frame's own Coped, the row follows the frame again.
        if can_cope && shown_coped != coped_before {
            *coped = (shown_coped != frame_coped).then_some(shown_coped);
        }
    }
    if let Some(pick) = drop
        && let Some(input) = d.inputs.get_mut(2)
    {
        input.items.retain(|x| *x != pick);
    }
    let mut gone = None;
    for (k, o) in kept.iter().enumerate() {
        let label = corner_label(picks.len() + k + 1);
        let text = kept_corner_text(o, crossings.get(picks.len() + k).copied().unwrap_or(false));
        let mut remove = false;
        render(
            host,
            [Field::accessory(
                &format!("missing_corner_{k}"),
                crate::tool_form::Accessory::Removable {
                    label: &label,
                    summary: text,
                    tip: solidcraft_ui_text::tr_label("Remove this corner"),
                    remove: &mut remove,
                },
            )],
        );
        if remove {
            gone = Some(k);
        }
    }
    if let Some(k) = gone
        && let Some(Value::Array(list)) = d.extra.get_mut("corners")
    {
        let mut i = 0;
        list.retain(|_| {
            i += 1;
            i != k + 1
        });
        if list.is_empty() {
            d.extra.remove("corners");
        }
    }
    enter
}

/// Why a point picked into Corner Overrides is not taken: no two members end there alone. `None`
/// takes it (or, already picked, takes it out).
pub(crate) fn refused_corner(s: &Session, m: &Member, inputs: &[SelInput], pick: &Sel) -> Option<String> {
    if crate::selection::items(inputs, 2).contains(pick) {
        return None;
    }
    let Sel::ExternalSketchPoint { sketch, id } = pick else { return None };
    let (st, lines) = (s.model.state(), path_lines(m, inputs, *sketch));
    let crossed = splits(m.corner) && frame::is_crossing(&st, *sketch, &lines, id);
    frame::corner_at_point(&st, *sketch, &lines, id, m.corner == AUTO || crossed).err().map(|e| e.to_string())
}

/// The path's lines of sketch `sketch`, among which a corner is looked for: none (every line) under All Lines.
/// With groups, every group's lines, as OK reads the corners over all of them.
fn path_lines(m: &Member, inputs: &[SelInput], sketch: u64) -> Vec<String> {
    if m.all {
        return Vec::new();
    }
    let every: Vec<Sel>;
    let picked: &[Sel] = if m.groups.len() > 1 {
        every = m.all_groups(inputs).into_iter().flat_map(|g| g.lines).collect();
        &every
    } else {
        crate::selection::items(inputs, 0)
    };
    picked
        .iter()
        .filter_map(|x| match x {
            Sel::ExternalSketchCurve { sketch: k, id } | Sel::SketchCurve { id, sketch: Some(k) } => (*k == sketch).then(|| id.clone()),
            Sel::SketchCurve { id, sketch: None } => Some(id.clone()),
            _ => None,
        })
        .collect()
}

/// Whether the corner picked as `pick` is a crossing of the frame's lines on a frame that cuts
/// crossings ([`splits`]): its row reads Crossing.
fn crossing(s: &Session, kind: &Kind, inputs: &[SelInput], pick: &Sel) -> bool {
    let (Kind::Frame(m), Sel::ExternalSketchPoint { sketch, id }) = (kind, pick) else { return false };
    splits(m.corner) && frame::is_crossing(&s.model.state(), *sketch, &path_lines(m, inputs, *sketch), id)
}

/// For each override an edit keeps ([`kept_corner_text`]), whether it is the override of a frame
/// that cuts crossings ([`splits`]) of lines of its path crossing where no sketch point is.
fn kept_crossings(s: &Session, d: &Dialog) -> Vec<bool> {
    let Some(Value::Array(kept)) = d.extra.get("corners") else { return Vec::new() };
    let auto = matches!(&d.kind, Kind::Frame(m) if splits(m.corner));
    let path = d.editing.and_then(|(id, _)| s.doc.feature(id)).and_then(|f| match &f.kind {
        FeatureKind::FrameMember { path_sketch, .. } => *path_sketch,
        _ => None,
    });
    let st = s.model.state();
    kept.iter()
        .map(|o| {
            let members: Vec<String> = read_override(o).map(|o| o.lines().map(String::from).collect()).unwrap_or_default();
            auto && path.is_some_and(|ps| frame::members_cross(&st, ps.0, &members))
        })
        .collect()
}

pub(super) fn group_rows(host: &mut impl ToolBody, dialog: &mut Dialog) {
    let Kind::Frame(m) = &mut dialog.kind else { return };
    let inputs = &mut dialog.inputs;
    m.sync(crate::selection::items(inputs, 0));
    let count = m.groups.len().max(1);
    let mut chosen = m.current;
    let labels: Vec<_> = (0..count).map(|k| tr!("ui.frame_member.group", number = &(k + 1).to_string())).collect();
    let options: Vec<_> = labels.iter().map(String::as_str).collect();
    let (mut add, mut remove) = (false, false);
    let mut buttons = vec![("dialog:frame_group:add", tr!("ui.frame_member.add_path_group"), true, &mut add)];
    if count > 1 {
        buttons.push(("dialog:frame_group:remove", tr!("ui.frame_member.remove_group"), true, &mut remove));
    }
    render(
        host,
        [
            Field::choice("frame_group", "ui.frame_member.path_group", &mut chosen, &options).target("dialog:frame_group:select"),
            Field::control("frame_group_actions", crate::tool_form::Control::Actions { buttons }),
        ],
    );
    if chosen != m.current {
        m.show(chosen, inputs);
    } else if add {
        m.add_group(inputs);
    } else if remove {
        m.remove_group(inputs);
    }
}

/// The Frame Member rows proper: the section, its placement and the name.
fn member_rows(app: &SolveApp, host: &mut impl ToolBody, m: &mut Member, inputs: &mut [SelInput], extra: &Map<String, Value>) -> bool {
    let mut enter = false;
    m.sync(crate::selection::items(inputs, 0));
    if m.groups.len() == 1 {
        render(host, [Field::toggle("all_lines", "All Lines", &mut m.all)]);
    }
    let continuous_label = tr!(app, "ui.frame.continuous").to_string();
    render(host, [Field::toggle("m_continuous", &continuous_label, &mut m.continuous)]);
    use crate::frame_section_picker::SectionSource;
    let picked = !crate::selection::items(inputs, 1).is_empty();
    // Picking a profile directly in the 3D view switches to Sketch mode automatically.
    if (picked || m.whole.is_some()) && m.section_source == SectionSource::Builtin {
        m.section_source = SectionSource::Sketch;
    }

    let src_labels = [
        tr!(app, "ui.frame_section.source_builtin").to_string(),
        tr!(app, "ui.frame_section.source_sketch").to_string(),
        tr!(app, "ui.frame_section.source_file").to_string(),
    ];
    let src_refs: Vec<&str> = src_labels.iter().map(String::as_str).collect();
    let mut src_idx = m.section_source.index();
    let src_targets = ["dialog:frame_section:builtin", "dialog:frame_section:sketch", "dialog:frame_section:file"];
    render(
        host,
        [
            Field::hint("frame_section_source_label", tr!(app, "ui.frame_section.source")),
            Field::control(
                "frame_section_source",
                crate::tool_form::Control::FullWidthSegments { selected: &mut src_idx, options: &src_refs, targets: &src_targets },
            )
            .target("dialog:frame_section:source"),
        ],
    );
    let new_src = SectionSource::from_index(src_idx);
    if new_src != m.section_source {
        m.section_source = new_src;
        match new_src {
            SectionSource::Builtin => {
                m.picker.open = false;
                m.whole = None;
                if let Some(slot) = inputs.get_mut(1) {
                    slot.items.clear();
                }
            }
            SectionSource::Sketch | SectionSource::File => {
                m.picker.open = true;
            }
        }
    }

    match m.section_source {
        // The built-in kinds, and the libraries' profiles beside them.
        SectionSource::Builtin => {
            enter |= library_rows(app, host, m);
            if m.library.is_none() {
                let kinds = frame::profile_kinds();
                let labels: Vec<&str> = kinds.iter().map(|k| k.label).collect();
                let before = m.kind;
                render(host, [Field::choice("frame_profile", "Profile", &mut m.kind, &labels)]);
                if m.kind != before {
                    carry_typed_dims(&kinds, &mut m.dims, before, m.kind);
                    m.point = None;
                }
                if let (Some(k), Some(values)) = (kinds.get(m.kind), m.dims.get_mut(m.kind)) {
                    for (i, (name, v)) in k.required.iter().chain(k.optional).zip(values.iter_mut()).enumerate() {
                        let id = format!("profile:{}:{name}", k.kind);
                        let hint = if i < k.required.len() { "" } else { solidcraft_ui_text::tr_label("default") };
                        enter |= render(host, [Field::expr(&id, frame::dimension_label(name), v, hint)]);
                    }
                }
            }
        }
        SectionSource::Sketch | SectionSource::File => {
            let mut whole_row_shown = false;
            if m.section_source == SectionSource::Sketch
                && let Some(sketch) = m.whole.filter(|_| !picked)
            {
                let name = app.session.doc.feature(sketch).map(|f| f.name.clone()).unwrap_or_default();
                let mut on = true;
                render(
                    host,
                    [Field::accessory(
                        "whole_section",
                        crate::tool_form::Accessory::LabeledToggle { label: "Section", caption: &name, value: &mut on },
                    )],
                );
                whole_row_shown = true;
                if !on {
                    m.whole = None;
                    m.section_source = SectionSource::Builtin;
                    m.picker.open = false;
                }
            }
            let (title, count, overall) = m.picker.summary(app, m.section_source, inputs, m.whole);
            let readout = if let Some(bb) = overall {
                let sz = bb.size();
                let w = crate::frame_section_picker::format_dim(&app.session.doc, sz.x);
                let h = crate::frame_section_picker::format_dim(&app.session.doc, sz.y);
                tr!(app, "ui.frame_section.selected_summary", count = &count.to_string(), width = &w, height = &h).to_string()
            } else {
                tr!(app, "ui.frame_section.none_selected").to_string()
            };
            if whole_row_shown {
                render(host, [Field::hint("frame_section_dims", &readout)]);
            } else {
                render(host, [Field::value("frame_section_summary", "Section", &title), Field::hint("frame_section_dims", &readout)]);
            }
            let mut toggle_sheet = false;
            let mut pick_file = false;
            let sheet_label = if m.picker.open {
                tr!(app, "ui.frame_section.hide_picker").to_string()
            } else {
                tr!(app, "ui.frame_section.choose_areas").to_string()
            };
            let file_label = if m.picker.loaded.is_some() {
                tr!(app, "ui.frame_section.change_file").to_string()
            } else {
                tr!(app, "ui.frame_section.choose_file").to_string()
            };
            let mut buttons: Vec<(&str, &str, bool, &mut bool)> = vec![("dialog:frame_section:picker", &sheet_label, true, &mut toggle_sheet)];
            if m.section_source == SectionSource::File {
                buttons.push(("dialog:frame_section:browse", &file_label, true, &mut pick_file));
            }
            render(host, [Field::control("frame_section_actions", crate::tool_form::Control::Actions { buttons })]);
            if toggle_sheet {
                m.picker.open = !m.picker.open;
            }
            if pick_file {
                m.picker.request_file_pick = true;
            }
        }
    }
    // Only a section the window has whole: not a library profile, nor one still to be picked, nor
    // one from a file.
    let can_save = match m.section_source {
        SectionSource::Builtin => m.library.is_none(),
        SectionSource::Sketch => m.whole.is_some() || !crate::selection::items(inputs, 1).is_empty(),
        SectionSource::File => false,
    };
    if can_save {
        // Save to Library opens its name and category first; pressed again, it saves.
        if m.save_open {
            let (name, category) = save_defaults(app, m, inputs);
            enter |= render(
                host,
                [
                    Field::text("frame_save_name", "ui.frame_save_name", &mut m.save_name, &name),
                    Field::text("frame_save_category", "ui.frame_category", &mut m.save_category, &category),
                ],
            );
        }
        let mut save = false;
        render(host, [Field::action("frame_save_to_library", "ui.frame_save_to_library", true, &mut save)]);
        if save {
            if m.save_open {
                m.save_requested = true;
            }
            m.save_open = !m.save_open;
        }
    }
    // The Point row: which placement point sits on each line (the anchors, the profile kind's own
    // points, a library profile's named points); a named point takes no Offset A or B.
    let (names, offset, point_labels, mut point_index) = point_choices(app, m, own_section(m, inputs));
    let point_before = point_index;
    let shown: Vec<&str> = point_labels.iter().map(String::as_str).collect();
    let named = m.point.is_some() || default_point_holds(app, m, inputs);
    let [a, b] = &mut m.offset;
    if let Some(group) = m.groups.get(m.current) {
        let title = tr!("ui.frame_member.group", number = &(m.current + 1).to_string());
        let id = group.card.key("frame_group");
        let mut fields = vec![Field::choice("frame_point", "Point", &mut point_index, &shown)];
        if !named {
            fields.push(Field::expr("offset_a", "ui.frame_offset_a", a, "0 mm"));
            fields.push(Field::expr("offset_b", "ui.frame_offset_b", b, "0 mm"));
        }
        fields.extend([
            Field::expr("angle", "Angle", &mut m.angle, "0 deg"),
            Field::toggle("mirror", "Mirror", &mut m.mirror),
            Field::text("name", "Name", &mut m.name, solidcraft_ui_text::tr_label("from the profile")),
        ]);
        enter |= render(host, [Field::reference_card(&id, &title, "frame_member", true, fields)]);
    }
    choose_point(m, &names, offset, point_index, point_before);
    let ups: Vec<&str> = UP_AXES.iter().map(|a| a.1).collect();
    render(host, [Field::choice("frame_up", "Up Axis", &mut m.up, &ups)]);
    render(host, [Field::toggle("ghost_frame_members", "Ghost Frame Members", &mut m.ghost)]);
    sync_offset(app, m, inputs, extra);
    enter
}

/// The keys of a Frame Member's corners and finishing, which a frame of several groups takes for
/// the whole frame, not per group.
const FINISHING: [&str; 6] = ["corner", "corners", "flip", "coped", "gap", "fit_ends"];

/// Keep Offset A and B and the shown group's `locate` in step. The offsets are the user's
/// intention: typed (or set by an arrow or the marker in the view), they set `locate` (the
/// anchor's point minus the offset; both empty: none), and a later change of the profile, Anchor,
/// Mirror or Angle works `locate` out again from them. A `locate` set otherwise (Edit Feature, a
/// script, another group shown) shows as the offsets from the anchor. A click on a hot point
/// empties both.
fn sync_offset(app: &SolveApp, m: &mut Member, inputs: &[SelInput], extra: &Map<String, Value>) {
    if default_point_holds(app, m, inputs) {
        // The profile's own point sits on the line: there is no anchor to measure from.
        m.offset = Default::default();
        m.offset_applied = Default::default();
        m.locate_written = None;
        m.params_applied = base_key(app, m, inputs, extra);
        return;
    }
    let held = m.locate;
    // A saved offset not shown yet (Edit Feature, another group shown): applied like a typed one.
    if m.offset == m.offset_applied
        && m.locate_written.is_none()
        && let Some(off) = m.from_anchor
    {
        m.offset = off.map(|v| crate::length_input::model(&app.session.doc, nanometre(v)));
    }
    let edited = m.offset != m.offset_applied;
    // Within float noise of the `locate` written: not set elsewhere (an arrow's move must not
    // rewrite the other offset's text from it).
    let elsewhere = match (held, m.locate_written) {
        (Some(h), Some(w)) => !same_locate(h, w),
        (h, w) => h.is_some() != w.is_some(),
    };
    if !edited && elsewhere {
        let offset = match held {
            None => Some(Default::default()),
            Some(at) => base_view(app, m, inputs, extra)
                .and_then(|v| offset_of(&v, m.anchor, at))
                .map(|o| o.map(|v| crate::length_input::model(&app.session.doc, nanometre(v)))),
        };
        // No section to read it on yet: tried again as values change.
        if let Some(offset) = offset {
            m.offset_applied = offset.clone();
            m.offset = offset;
            m.locate_written = held;
            m.from_anchor = None;
            m.params_applied = base_key(app, m, inputs, extra);
        }
        return;
    }
    let key = base_key(app, m, inputs, extra);
    if !edited && key == m.params_applied {
        return;
    }
    let off = match offset_mm(app, m) {
        // Half typed: `locate` stays as it was, and with it the section in the view; OK refuses.
        Err(_) => return,
        Ok(off) => off,
    };
    let at = match off {
        None => None,
        // No section yet (no line, an unfinished value), or an offset too large: tried
        // again as values change, rather than taken as applied and later wiped; OK refuses.
        Some(off) => match base_view(app, m, inputs, extra).and_then(|v| locate_for(&v, m.anchor, off)) {
            Some(at) => Some(at),
            None => return,
        },
    };
    let changed = !matches!((held, at), (Some(h), Some(a)) if same_locate(h, a));
    match at {
        Some(at) if !held.is_some_and(|h| same_locate(h, at)) => m.locate = Some(at),
        Some(_) => {}
        None => m.locate = None,
    }
    // A `locate` the member was made with stays one until its offsets are typed or move it. The
    // shown text can be rounded: a saved offset it stands for stays as it was saved.
    if (edited || changed || m.from_anchor.is_some()) && !off.zip(m.from_anchor).is_some_and(|(new, saved)| same_locate(new, saved)) {
        m.from_anchor = off;
    }
    m.offset_applied = m.offset.clone();
    m.locate_written = m.locate;
    m.params_applied = key;
}

/// Whether the section is a sketch's or a file's, chosen or still to be picked: then a library
/// profile picked before isn't the member's.
fn own_section(m: &Member, inputs: &[SelInput]) -> bool {
    m.section_source != crate::frame_section_picker::SectionSource::Builtin || m.whole.is_some() || !crate::selection::items(inputs, 1).is_empty()
}

/// Whether a library profile's default point, one other than its origin, is what sits on the line:
/// no point or anchor chosen, and the section not moved by an offset or a `locate`, which are
/// measured from the origin instead.
fn default_point_holds(app: &SolveApp, m: &Member, inputs: &[SelInput]) -> bool {
    !own_section(m, inputs)
        && m.point.is_none()
        && m.anchor == 0
        && m.locate.is_none()
        && m.from_anchor.is_none()
        && m.library
            .as_ref()
            .and_then(|id| library_profile(app, id))
            .and_then(|e| e.default_point.as_deref())
            .is_some_and(|point| !point.eq_ignore_ascii_case("origin"))
}

/// Two `locate`s within [`SAME_LOCATE`] of each other.
fn same_locate(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() <= SAME_LOCATE && (a[1] - b[1]).abs() <= SAME_LOCATE
}

/// `v` (mm) rounded to a nanometre, without a negative zero: an offset worked out from a
/// `locate` shows as `50 mm`, not as the float noise of the section's layout (`49.99999999 mm`).
fn nanometre(v: f64) -> f64 {
    (v * 1e6).round() / 1e6 + 0.0
}

/// Offset A and B in mm; none when both are empty (an empty one is 0).
fn offset_mm(app: &SolveApp, m: &Member) -> Result<Option<[f64; 2]>, String> {
    let [a, b] = [m.offset[0].trim(), m.offset[1].trim()];
    if a.is_empty() && b.is_empty() {
        return Ok(None);
    }
    let mm = |t: &str| -> Result<f64, String> {
        if t.is_empty() {
            return Ok(0.0);
        }
        crate::length_input::eval(&app.session.doc, t, ValueKind::Length)
            .ok()
            // Their limit is checked where they are applied (`locate_for`).
            .filter(|v| v.is_finite())
            .ok_or_else(|| "Offset A and Offset B must be lengths".to_string())
    };
    Ok(Some([mm(a)?, mm(b)?]))
}

/// The shown group's parameters without a located point: what the anchors are read from (they do
/// not move with one).
fn base_params(app: &SolveApp, m: &Member, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Value, String> {
    let mut p = shown_params(app, m, inputs, extra)?;
    if let Value::Object(o) = &mut p {
        o.remove("locate");
        o.remove("offset");
    }
    Ok(p)
}

/// What the anchors are worked out from: the dialog's values and the design's parameters and units
/// (a profile dimension may name a parameter that changes while the dialog is open).
fn base_key(app: &SolveApp, m: &Member, inputs: &[SelInput], extra: &Map<String, Value>) -> Option<String> {
    let doc = &app.session.doc;
    base_params(app, m, inputs, extra).ok().map(|p| format!("{p} {} {:?}", doc.units, doc.param_values().0))
}

/// The section the shown group's values make without a located point, from the section cache the
/// view's hot points share.
fn base_view(app: &SolveApp, m: &Member, inputs: &[SelInput], extra: &Map<String, Value>) -> Option<SectionView> {
    crate::place_gizmo::frame_anchor::section_view(app, &base_params(app, m, inputs, extra).ok()?).ok()
}

/// The `locate` that moves the section by Offset A and B (`a`, `b`) from anchor `anchor`: the
/// anchor's point minus the offset is the point on the line. None for an offset the engine refuses.
pub(crate) fn locate_for(v: &SectionView, anchor: usize, [a, b]: [f64; 2]) -> Option<[f64; 2]> {
    let p = frame::anchor_point(&v.regions, anchor_at(anchor)?);
    (frame::within_offset(a) && frame::within_offset(b)).then(|| v.locate_of(Vec2::new(p.x - a, p.y - b)))
}

/// How far `locate` moves the section from anchor `anchor` (the inverse of `locate_for`).
fn offset_of(v: &SectionView, anchor: usize, at: [f64; 2]) -> Option<[f64; 2]> {
    let (p, q) = (frame::anchor_point(&v.regions, anchor_at(anchor)?), v.locate_point(at));
    let off = [p.x - q.x, p.y - q.y];
    off.iter().all(|c| c.is_finite()).then_some(off)
}

/// The `locate` typed Offset A and B (`off`) give the shown group with the dialog's values now;
/// refused, naming the fields, when they cannot be applied, so OK never runs a `locate` left from
/// other values.
fn applied_locate(app: &SolveApp, m: &Member, inputs: &[SelInput], extra: &Map<String, Value>, off: [f64; 2]) -> Result<[f64; 2], String> {
    let view = crate::place_gizmo::frame_anchor::section_view(app, &base_params(app, m, inputs, extra)?)
        .map_err(|e| format!("Offset A and Offset B cannot be applied: {e}"))?;
    locate_for(&view, m.anchor, off).ok_or_else(|| format!("Offset A and Offset B must be within {} mm", 2.0 * frame::MAX_PROFILE_SIZE))
}
/// A profile the library rows offer.
#[derive(Clone, Copy)]
struct Choice<'a> {
    /// What the member names it by ([`Member::library`]).
    id: &'a str,
    profile: &'a frame_library::LibraryProfile,
    /// The library an entry is in; none for a profile of the design.
    library: Option<&'a str>,
}

/// The design's own profiles, then the profiles of every library in the library places. An entry
/// the design has a copy of is offered as that copy, which its members follow.
fn choices(app: &SolveApp) -> Vec<Choice<'_>> {
    let own = &app.session.doc.frame_profiles;
    let copied: std::collections::BTreeSet<&str> = own.iter().filter_map(|p| p.origin.as_ref()).map(|o| o.entry()).collect();
    let entries = app.session.libraries.set().entries().filter_map(|(library, listed)| {
        let entry = listed.entry().ok().filter(|e| !copied.contains(e.id.as_str()))?;
        match &entry.definition {
            Definition::Profile(profile) => Some(Choice { id: &entry.id, profile, library: library.name() }),
            _ => None,
        }
    });
    own.iter().map(|profile| Choice { id: &profile.id, profile, library: None }).chain(entries).collect()
}

/// The profile `id` names ([`Member::library`]): the design's, or a library entry's.
fn library_profile<'a>(app: &'a SolveApp, id: &str) -> Option<&'a frame_library::LibraryProfile> {
    app.session.doc.library_profile(id).or_else(|| match &app.session.libraries.set().get(id)?.definition {
        Definition::Profile(profile) => Some(profile),
        _ => None,
    })
}

/// The Size row's names; one that several profiles share says which library each is in.
fn size_labels(entries: &[Choice]) -> Vec<String> {
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for e in entries {
        *count.entry(e.profile.name.to_lowercase()).or_default() += 1;
    }
    let shared = |e: &Choice| count.get(&e.profile.name.to_lowercase()).is_some_and(|n| *n > 1);
    entries
        .iter()
        .map(|e| match e.library {
            Some(library) if shared(e) => format!("{} ({library})", e.profile.name),
            _ => e.profile.name.clone(),
        })
        .collect()
}

/// The library's rows: Type (Built-in or a top-level category), a Group row for each level of
/// subcategories, and Size (the profiles in the chosen folder and below). Choosing a folder picks
/// its first profile, so a library profile is always chosen unless Type is Built-in.
fn library_rows(app: &SolveApp, host: &mut impl ToolBody, m: &mut Member) -> bool {
    let library = &choices(app);
    if library.is_empty() {
        (m.library, m.folder) = (None, None);
        return false;
    }
    // A member edited or a profile just saved names its profile: open the profile's folder.
    if m.folder.is_none()
        && let Some(e) = m.library.as_ref().and_then(|id| library.iter().find(|e| e.id == id))
    {
        m.folder = Some(e.profile.category.clone());
    }
    let tops = subfolders(library, &[]);
    let uncategorised = library.iter().any(|e| e.profile.category.is_empty());
    let mut labels: Vec<&str> = vec![tr("Built-in")];
    labels.extend(tops.iter().map(String::as_str));
    if uncategorised {
        labels.push(tr("ui.frame_uncategorised"));
    }
    let mut index = match &m.folder {
        None => 0,
        Some(f) => match f.first() {
            Some(top) => tops.iter().position(|t| t == top).map_or(0, |i| i + 1),
            None if uncategorised => tops.len() + 1,
            None => 0,
        },
    };
    let before = index;
    render(host, [Field::choice("frame_library", "Type", &mut index, &labels)]);
    if index != before {
        m.folder = index.checked_sub(1).map(|i| tops.get(i).map(|t| vec![t.clone()]).unwrap_or_default());
    }
    let Some(mut folder) = m.folder.clone() else {
        if m.library.take().is_some() {
            (m.point, m.anchor) = (None, 0);
        }
        return false;
    };
    for level in 1..frame_library::MAX_CATEGORY_LEVELS {
        if folder.len() < level {
            break;
        }
        let subs = subfolders(library, &folder[..level]);
        if subs.is_empty() {
            break;
        }
        let mut labels: Vec<&str> = vec![tr("All")];
        labels.extend(subs.iter().map(String::as_str));
        let mut index = folder.get(level).and_then(|g| subs.iter().position(|s| s == g)).map_or(0, |i| i + 1);
        let before = index;
        let id = format!("frame_library_group_{level}");
        render(host, [Field::choice(&id, "ui.frame_group", &mut index, &labels)]);
        if index != before {
            folder.truncate(level);
            if let Some(g) = index.checked_sub(1).and_then(|i| subs.get(i)) {
                folder.push(g.clone());
            }
        }
    }
    let entries = profiles_in(library, &folder);
    let Some(first) = entries.first() else {
        // The folder is gone (its profiles were removed or moved): back to the built-in profiles.
        (m.library, m.folder) = (None, None);
        return false;
    };
    let labels = size_labels(&entries);
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let mut index = m.library.as_ref().and_then(|id| entries.iter().position(|e| e.id == id)).unwrap_or(0);
    render(host, [Field::choice("frame_library_size", "Size", &mut index, &labels)]);
    let chosen = entries.get(index).unwrap_or(first).id.to_string();
    if m.library.as_ref() != Some(&chosen) {
        // Another profile has other points: start from its default again.
        m.point = None;
        m.anchor = 0;
        m.library = Some(chosen);
    }
    m.folder = Some(folder);
    false
}

/// The folders one level below `folder`, in natural order (`50x25` before `100x50`).
fn subfolders(library: &[Choice], folder: &[String]) -> Vec<String> {
    let mut subs: Vec<String> = library.iter().filter_map(|e| e.profile.category.strip_prefix(folder)?.first().cloned()).collect();
    subs.sort_by(|a, b| natural(a, b));
    subs.dedup();
    subs
}

/// The profiles in `folder` and its subfolders, in natural order by name; an empty folder holds the
/// profiles without a category.
fn profiles_in<'a>(library: &[Choice<'a>], folder: &[String]) -> Vec<Choice<'a>> {
    let within = |category: &[String]| if folder.is_empty() { category.is_empty() } else { category.starts_with(folder) };
    let mut entries: Vec<Choice<'a>> = library.iter().copied().filter(|e| within(&e.profile.category)).collect();
    entries.sort_by(|a, b| natural(&a.profile.name, &b.profile.name));
    entries
}

/// Natural order: numbers compare by value (`63.5x38` after `50x25`, before `100x50`), the rest
/// ignoring case.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    fn tokens(s: &str) -> Vec<Result<f64, char>> {
        let mut out = Vec::new();
        let chars: Vec<char> = s.chars().collect();
        let mut i = 0;
        while let Some(&c) = chars.get(i) {
            if c.is_ascii_digit() {
                let start = i;
                while chars.get(i).is_some_and(|c| c.is_ascii_digit())
                    || (chars.get(i) == Some(&'.') && chars.get(i + 1).is_some_and(char::is_ascii_digit) && !chars[start..i].contains(&'.'))
                {
                    i += 1;
                }
                let number: String = chars[start..i].iter().collect();
                out.push(number.parse::<f64>().map_err(|_| c));
            } else {
                out.extend(c.to_lowercase().map(Err));
                i += 1;
            }
        }
        out
    }
    let order = |x: &Result<f64, char>, y: &Result<f64, char>| match (x, y) {
        (Ok(x), Ok(y)) => x.total_cmp(y),
        (Ok(_), Err(_)) => std::cmp::Ordering::Less,
        (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
        (Err(x), Err(y)) => x.cmp(y),
    };
    let (ta, tb) = (tokens(a), tokens(b));
    ta.iter().zip(&tb).map(|(x, y)| order(x, y)).find(|o| o.is_ne()).unwrap_or_else(|| ta.len().cmp(&tb.len())).then_with(|| a.cmp(b))
}

/// What Save to Library names and files the section as when its name and category are empty: the
/// built-in profile's description (`RHS 100 × 50 × 3`) under its kind, or the section sketch's name
/// under Custom. The name gets ` (2)`… when the library has it already.
fn save_defaults(app: &SolveApp, m: &Member, inputs: &[SelInput]) -> (String, String) {
    let doc = &app.session.doc;
    let section = crate::selection::items(inputs, 1).profiles();
    let (base, category) = match section.first().map(|x| x.0).or(m.whole) {
        Some(sketch) => (doc.feature(sketch).map(|f| f.name.clone()).unwrap_or_else(|| "Profile".into()), "Custom".to_string()),
        None => {
            let category = frame::profile_kinds().get(m.kind).map(|k| k.label.to_string()).unwrap_or_default();
            let name = builtin_profile(m)
                .ok()
                .and_then(|p| serde_json::from_value::<frame::ProfileSpec>(p).ok())
                .and_then(|spec| spec.resolve(|_, e, kind| doc.eval(&doc.with_design_unit(e, kind), kind)).ok())
                .map(|p| p.description())
                .unwrap_or_else(|| category.clone());
            (name, category)
        }
    };
    let offered = choices(app);
    let taken = |n: &str| offered.iter().any(|e| e.profile.name.eq_ignore_ascii_case(n));
    let name = std::iter::once(base.clone()).chain((2..1000).map(|i| format!("{base} ({i})"))).find(|n| !taken(n)).unwrap_or(base);
    (name, category)
}

/// The library Save to Library writes to: the first in My Library that can be changed. None when
/// there is none yet, and [`save_to_library`] makes it.
fn own_library(app: &SolveApp, mine: &PlaceRow) -> Option<String> {
    let set = app.session.libraries.set();
    let scan = set.places().iter().find(|scan| *scan.place() == mine.place)?;
    let usable = |id: &str| set.libraries().any(|(l, status)| l.id() == Some(id) && l.read_only().is_none() && *status == Status::Available);
    scan.libraries().iter().filter_map(|l| l.id()).find(|id| usable(id)).map(str::to_string)
}

/// Saves the dialog's section as a profile of My Library (`library.entry.add`), so every design
/// can use it: the built-in profile with its dimensions, or the section sketch (its picked
/// profiles), named and filed as Save As and Category say (`Steel/RHS` is two levels), else as
/// [`save_defaults`] does. A size that reads a parameter is saved as the number it is now. Without
/// a My Library folder it goes in the design's own profiles (`frame.library.add`). Returns the new
/// profile's id.
fn save_to_library(app: &mut SolveApp, m: &Member, inputs: &[SelInput]) -> Result<String, String> {
    let section = crate::selection::items(inputs, 1).profiles();
    let sketch = section.first().map(|x| x.0).or(m.whole);
    let picked: Vec<usize> = section.iter().map(|x| x.1).collect();
    let (name, category) = save_defaults(app, m, inputs);
    let name = Some(m.save_name.trim()).filter(|n| !n.is_empty()).map_or(name, str::to_string);
    let category = Some(m.save_category.trim()).filter(|c| !c.is_empty()).map_or(category, str::to_string);
    let category: Vec<String> = category.split('/').map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
    let Some(mine) = app.session.libraries.my_library().cloned() else {
        let mut p = match sketch {
            Some(sketch) if picked.is_empty() => json!({"profile_sketch": sketch}),
            Some(sketch) => json!({"profile_sketch": sketch, "profiles": picked}),
            None => json!({"profile": builtin_profile(m)?}),
        };
        (p["name"], p["category"]) = (json!(name), json!(category));
        let out = app.run("frame.library.add", p)?;
        return out["profile"]["id"].as_str().map(str::to_string).ok_or_else(|| "the library profile has no id".to_string());
    };
    let section = match sketch {
        Some(sketch) => {
            let sel = if picked.is_empty() { ProfileSel::All } else { ProfileSel::Indices { indices: picked } };
            let regions = frame::sketch_section(&app.session.doc, &app.session.model.state(), solidcraft_engine::doc::SketchId(sketch), &sel)
                .map_err(|e| e.to_string())?;
            frame_library::LibrarySection::Drawn { regions }
        }
        None => frame_library::LibrarySection::BuiltIn { profile: serde_json::from_value(builtin_profile(m)?).map_err(|e| e.to_string())? },
    };
    let profile = frame_library::LibraryProfile {
        id: String::new(),
        name,
        category,
        section,
        points: Vec::new(),
        default_point: None,
        material: None,
        description: None,
        stock_length: None,
        origin: None,
    };
    let doc = &app.session.doc;
    let profile = profile.with_numbers(|e, kind| doc.eval(&doc.with_design_unit(e, kind), kind)).map_err(|e| e.to_string())?;
    let library = match own_library(app, &mine) {
        Some(library) => library,
        None => {
            let made = app.run("library.create", json!({"place": mine.place.path(), "name": tr("ui.frame_my_library")}))?;
            made["library"].as_str().map(str::to_string).ok_or("the new library has no id")?
        }
    };
    let has = |e: &Choice| e.id.split_once('/').is_some_and(|(l, _)| l == library) && e.profile.name.eq_ignore_ascii_case(&profile.name);
    if choices(app).iter().any(has) {
        return Err(tr("ui.frame_profile_taken").replace("{name}", &profile.name));
    }
    let out = app.run("library.entry.add", json!({"library": library, "definition": {"kind": "profile", "value": profile}}))?;
    out["entry"].as_str().map(str::to_string).ok_or_else(|| "the library profile has no id".to_string())
}

/// The built-in profile the dialog's values describe, as `frame.member` takes it.
fn builtin_profile(m: &Member) -> Result<Value, String> {
    let kinds = frame::profile_kinds();
    let (k, values) = kinds.get(m.kind).zip(m.dims.get(m.kind)).ok_or("choose a profile")?;
    let mut profile = json!({"kind": k.kind});
    for (name, v) in k.required.iter().chain(k.optional).zip(values) {
        if !v.trim().is_empty() {
            profile[*name] = json!(v);
        }
    }
    Ok(profile)
}

/// The placement points the dialog offers, by name: the anchors, then the points the profile's kind
/// generates, then the points a library profile names. A sketch section has the anchors only.
fn point_names(app: &SolveApp, m: &Member, sketch_section: bool) -> Vec<String> {
    let mut names: Vec<String> = ANCHORS.iter().map(|a| a.0.to_string()).collect();
    if sketch_section {
        return names;
    }
    let kinds = frame::profile_kinds();
    let (kind, named) = match m.library.as_ref().and_then(|id| library_profile(app, id)) {
        Some(e) => {
            let kind = match &e.section {
                frame_library::LibrarySection::BuiltIn { profile } => Some(profile.kind.as_str()),
                frame_library::LibrarySection::Drawn { .. } => None,
            };
            (kind, e.points.iter().map(|p| p.name.clone()).collect())
        }
        None => (kinds.get(m.kind).map(|k| k.kind), Vec::new()),
    };
    if let Some(example) = kind.and_then(|kind| kinds.iter().find(|k| k.kind == kind)).map(|k| &k.example) {
        names.extend(frame_library::generated_points(example).into_iter().map(|(n, _)| n.to_string()));
    }
    names.extend(named);
    names
}

/// A placement point's label: an anchor's own, else its name with spaces (`heel_inside` → `Heel
/// inside`).
fn point_label(name: &str) -> String {
    if let Some((_, label)) = ANCHORS.iter().find(|a| a.0 == name) {
        return tr(label).to_string();
    }
    let spaced = name.replace(['_', '-'], " ");
    let mut chars = spaced.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// The Point row's choices: the point names, how many entries come before them (a library
/// profile's Default), the labels, and the entry shown now. With a library profile the first choice
/// is its default point; otherwise it is the origin.
fn point_choices(app: &SolveApp, m: &Member, sketch_section: bool) -> (Vec<String>, usize, Vec<String>, usize) {
    let names = point_names(app, m, sketch_section);
    let mut labels: Vec<String> = Vec::new();
    if let Some(e) = m.library.as_ref().filter(|_| !sketch_section).and_then(|id| library_profile(app, id)) {
        let default = e.default_point.as_deref().unwrap_or("origin");
        labels.push(format!("{} ({})", tr("Default"), point_label(default)));
    }
    let offset = labels.len();
    labels.extend(names.iter().map(|n| point_label(n)));
    // A library member placed by an anchor (no named point) shows that anchor, not Default: the
    // origin too, once an offset or a `locate` is measured from it.
    let moved = m.locate.is_some() || m.from_anchor.is_some();
    let anchor_entry =
        || ANCHORS.get(m.anchor).filter(|_| m.anchor != 0 || moved).and_then(|a| names.iter().position(|x| x == a.0)).map(|i| i + offset);
    let index = match &m.point {
        Some(n) => names.iter().position(|x| x == n).map_or(0, |i| i + offset),
        None if offset > 0 => anchor_entry().unwrap_or(0),
        None => m.anchor,
    };
    (names, offset, labels, index)
}

/// Takes the Point row's entry: only a choice the user makes moves the member (drawing the row
/// changes nothing), and a named point the profile no longer has is let go, as before.
fn choose_point(m: &mut Member, names: &[String], offset: usize, index: usize, before: usize) {
    let stale = m.point.as_ref().is_some_and(|n| !names.contains(n));
    if index == before && !stale {
        return;
    }
    // Only a library profile's Default comes before the names.
    let library = offset > 0;
    match index.checked_sub(offset).and_then(|i| names.get(i)) {
        // With a library profile, any point it names wins over its default.
        Some(name) if library => (m.anchor, m.point) = (0, Some(name.clone())),
        Some(name) => match ANCHORS.iter().position(|a| a.0 == name) {
            Some(anchor) => (m.anchor, m.point) = (anchor, None),
            None => (m.anchor, m.point) = (0, Some(name.clone())),
        },
        None => (m.anchor, m.point) = (0, None),
    }
    if library {
        // The point chosen sits on the line, so what an offset moved the section by goes.
        m.offset = Default::default();
        m.offset_applied = Default::default();
        (m.locate, m.locate_written, m.from_anchor) = (None, None, None);
    }
}

/// Save to Library, pressed while the window was drawn: saves the dialog's section to My Library and
/// picks it.
pub(crate) fn save_requested(app: &mut SolveApp) {
    let Some(d) = app.dialog.as_mut() else { return };
    let Kind::Frame(m) = &mut d.kind else { return };
    if !std::mem::take(&mut m.save_requested) {
        return;
    }
    let (m, inputs) = (m.clone(), d.inputs.clone());
    let saved = save_to_library(app, &m, &inputs);
    match saved {
        Ok(id) => {
            let folder = library_profile(app, &id).map(|e| e.category.clone());
            if let Some(d) = app.dialog.as_mut()
                && let Kind::Frame(m) = &mut d.kind
            {
                m.folder = folder;
                m.library = Some(id);
                m.whole = None;
                m.section_source = crate::frame_section_picker::SectionSource::Builtin;
                m.picker.open = false;
                m.save_name.clear();
                m.save_category.clear();
                // The picked section goes too, or OK would still make the member from the sketch
                // instead of the library profile it was just saved as.
                if let Some(section) = d.inputs.get_mut(1) {
                    section.items.clear();
                    section.from_face.clear();
                }
            }
        }
        Err(e) => app.set_status(e, true),
    }
}

/// The command the dialog's OK runs (`extra`: parameters kept from the feature being edited).
/// Group placement uses the same path/profile reader as an ordinary frame, one group at a time;
/// the corners and finishing are read once over every group's lines, since a corner override can
/// name a line of each of two groups.
pub fn commands(app: &SolveApp, m: &Member, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    // Offset A and B typed for the group shown are applied as the values are now; a named placement
    // point hides them and takes none, so what they hold is neither read nor checked.
    let applied;
    let offsets = if m.point.is_some() || default_point_holds(app, m, inputs) { None } else { offset_mm(app, m)? };
    let m = match offsets {
        Some(off) => {
            let at = applied_locate(app, m, inputs, extra, off)?;
            if m.locate.is_some_and(|h| same_locate(h, at)) {
                m
            } else {
                applied = Member { locate: Some(at), from_anchor: Some(off), ..m.clone() };
                &applied
            }
        }
        None => m,
    };
    if m.groups.len() <= 1 {
        return flat_commands(app, m, inputs, extra);
    }
    if m.continuous {
        return Err("not supported yet: continuous members cannot be combined with groups; use separate Frame Members".into());
    }
    if extra.get("pairs").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
        return Err("not supported yet: frame member groups with point pairs; use a separate Frame Member for pairs".into());
    }
    let mut common: Option<Value> = None;
    let mut grouped = Vec::new();
    for group in m.all_groups(inputs) {
        if group.lines.iter().any(is_point) {
            return Err("not supported yet: frame member groups with point pairs; use a separate Frame Member for pairs".into());
        }
        let mut shown = m.clone();
        shown.all = false;
        shown.groups = vec![Group::default()];
        shown.current = 0;
        shown.anchor = group.anchor;
        shown.locate = group.locate;
        shown.from_anchor = group.from_anchor;
        shown.point = group.point;
        shown.angle = group.angle;
        shown.mirror = group.mirror;
        shown.name = group.name;
        // Placement only: the corners are the whole frame's, read below.
        shown.corner = NONE;
        shown.overrides.clear();
        shown.flip = false;
        let mut picks = inputs.to_vec();
        if let Some(corners) = picks.get_mut(2) {
            corners.items.clear();
        }
        let path = picks.first_mut().ok_or("select lines for the path first")?;
        path.items = group.lines;
        shown.sync(&path.items);
        let mut kept = extra.clone();
        kept.remove("locate");
        kept.remove("offset");
        for key in FINISHING {
            kept.remove(key);
        }
        let mut flat = flat_commands(app, &shown, &picks, &kept)?.into_iter().next().ok_or("select lines for the path first")?.1;
        let mut placement = Map::new();
        for key in ["lines", "anchor", "locate", "offset", "point", "angle", "mirror", "body_name"] {
            if let Some(value) = flat.as_object_mut().and_then(|o| o.remove(key)) {
                placement.insert(key.into(), value);
            }
        }
        if let Some(before) = &common {
            if before.get("sketch") != flat.get("sketch") {
                return Err("the groups' lines must be in one sketch".into());
            }
        } else {
            common = Some(flat);
        }
        grouped.push(Value::Object(placement));
    }
    let mut p = common.ok_or("select lines for the path first")?;
    p["groups"] = json!(grouped);
    // The corners and finishing, over every group's lines.
    let mut whole = m.clone();
    whole.all = false;
    whole.groups = vec![Group::default()];
    whole.current = 0;
    let mut picks = inputs.to_vec();
    let path = picks.first_mut().ok_or("select lines for the path first")?;
    path.items = m.all_groups(inputs).into_iter().flat_map(|g| g.lines).collect();
    whole.sync(&path.items);
    let flat = flat_commands(app, &whole, &picks, extra)?.into_iter().next().ok_or("select lines for the path first")?.1;
    if let Some(o) = p.as_object_mut() {
        // The lines' own turns, over every group's lines.
        for &key in FINISHING.iter().chain(&["turns"]) {
            match flat.get(key) {
                Some(v) => o.insert(key.into(), v.clone()),
                None => o.remove(key),
            };
        }
    }
    Ok(vec![("frame.member".into(), p)])
}

/// The `frame.member` parameters of the group shown alone (its lines, anchor, `locate`, angle and
/// mirror, as one flat member): what the hot points in the view and Offset A and B lay out.
pub(crate) fn shown_params(app: &SolveApp, m: &Member, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Value, String> {
    let mut kept = extra.clone();
    kept.remove("groups");
    kept.remove("locate");
    kept.remove("offset");
    let (_, p) = flat_commands(app, m, inputs, &kept)?.into_iter().next().ok_or("select lines for the path first")?;
    Ok(p)
}

fn flat_commands(app: &SolveApp, m: &Member, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    let section = crate::selection::items(inputs, 1).profiles();
    let section_sketch = section.first().map(|x| x.0).or(m.whole);
    if section.iter().any(|x| Some(x.0) != section_sketch) {
        return Err("the section's profiles must be in one sketch".into());
    }
    // A line picked in the view comes with its sketch (line ids are a sketch's own); a line
    // selected before the dialog opened is looked for in the newest sketch with it, not the
    // section's.
    let picks = crate::selection::items(inputs, 0);
    let (line_picks, pair_picks, _) = pair_indices(picks)?;
    let mut lines = Vec::new();
    let mut known = None;
    for pick in line_picks.iter().filter_map(|i| picks.get(*i)) {
        match pick {
            Sel::ExternalSketchCurve { sketch, id } | Sel::SketchCurve { id, sketch: Some(sketch) } => {
                if known.is_some_and(|k| k != *sketch) {
                    return Err("the lines must be in one sketch".into());
                }
                known = Some(*sketch);
                lines.push(id.clone());
            }
            Sel::SketchCurve { id, sketch: None } => lines.push(id.clone()),
            _ => {}
        }
    }
    // A point goes back as the reference it was loaded or picked as, and a pair whose two points
    // an edit loaded together keeps its id.
    let (refs, ids) = m.aligned(picks);
    let end = |i: usize| match refs.get(i).cloned().flatten() {
        Some(r) => Ok(r),
        None => point_ref(app, picks.get(i).ok_or("the path changed")?),
    };
    let mut pairs = Vec::with_capacity(pair_picks.len());
    let mut pair_ends = Vec::with_capacity(pair_picks.len());
    for (a, b) in pair_picks {
        let mut pair = json!({"a": end(a)?, "b": end(b)?});
        let mut kept = None;
        if let (Some(Some(x)), Some(Some(y))) = (ids.get(a), ids.get(b))
            && x == y
        {
            pair["id"] = json!(x);
            kept = Some(x.clone());
        }
        pairs.push(pair);
        pair_ends.push((kept, [picks.get(a), picks.get(b)]));
    }
    // Each pair's id as `frame.member` gives it: the one it keeps, else, in order, the next number past the feature's
    // `next_pair` and every id kept (as the command and Edit Feature number new pairs).
    let past = pair_ends.iter().filter_map(|(id, _)| frame::parse_pair_id(id.as_deref()?)).max().map_or(1, |n| n.saturating_add(1));
    let mut next = m.next_pair.max(past);
    let pair_ends: Vec<(String, [Option<&Sel>; 2])> = pair_ends
        .into_iter()
        .map(|(id, ends)| {
            let id = id.unwrap_or_else(|| {
                let id = frame::pair_id(next);
                next = next.saturating_add(1);
                id
            });
            (id, ends)
        })
        .collect();
    if lines.is_empty() && pairs.is_empty() {
        return Err("select lines or points for the path first".into());
    }
    let mut p = json!({});
    let sketch = match lines.is_empty() {
        true => None,
        false => Some(known.or_else(|| curves_sketch(app, &lines, section_sketch)).ok_or("the lines must be in one sketch, not the section's")?),
    };
    if let Some(sketch) = sketch {
        p["sketch"] = json!(sketch);
        if !m.all {
            p["lines"] = json!(lines);
        }
    }
    if !pairs.is_empty() {
        p["pairs"] = json!(pairs);
    }
    if m.continuous {
        if m.all {
            return Err(tr!(app, "ui.frame.continuous_requires_selection").into());
        }
        p["continuous"] = json!(true);
    }
    match m.section_source {
        crate::frame_section_picker::SectionSource::File => {
            p["profile_custom"] = m.picker.custom_profile_param()?;
        }
        crate::frame_section_picker::SectionSource::Sketch => {
            let ps = section_sketch.ok_or("select at least one enclosed area in the Section Picker")?;
            p["profile_sketch"] = json!(ps);
            if !section.is_empty() {
                p["profiles"] = json!(section.iter().map(|x| x.1).collect::<Vec<_>>());
            }
        }
        crate::frame_section_picker::SectionSource::Builtin => {
            if let Some(ps) = section_sketch {
                p["profile_sketch"] = json!(ps);
                if !section.is_empty() {
                    p["profiles"] = json!(section.iter().map(|x| x.1).collect::<Vec<_>>());
                }
            } else if let Some(id) = &m.library {
                p["library"] = json!(id);
            } else {
                p["profile"] = builtin_profile(m)?;
            }
        }
    }
    if m.anchor != 0
        && let Some((anchor, _)) = ANCHORS.get(m.anchor)
    {
        p["anchor"] = json!(anchor);
    }
    if let Some(point) = &m.point {
        p["point"] = json!(point);
    }
    put(&mut p, &[("angle", &m.angle), ("body_name", m.name.trim())]);
    if let Some(offset) = m.from_anchor {
        p["offset"] = json!(offset);
    } else if let Some(locate) = m.locate {
        p["locate"] = json!(locate);
    }
    if m.mirror {
        p["mirror"] = json!(true);
    }
    if m.corner != NONE {
        p["corner"] = json!(corner_name(m.corner));
        // Fit Ends to Earlier Frames applies under every type but None (ruling A10).
        if m.fit_ends {
            p["fit_ends"] = json!(true);
        }
        if m.coped {
            p["coped"] = json!(true);
        }
        if !no_gap(&app.session, &m.gap) {
            p["gap"] = json!(m.gap.trim());
        }
    }
    if m.flip && flips(m.corner) {
        p["flip"] = json!(true);
    }
    // Each picked corner, saved by the lines that end there (two, or under Auto two or more).
    let mut corners = Vec::new();
    let picks = crate::selection::items(inputs, 2);
    if !picks.is_empty() {
        let st = app.session.model.state();
        let members: &[String] = if m.all { &[] } else { &lines };
        for pick in picks {
            let Sel::ExternalSketchPoint { sketch: at, id } = pick else { continue };
            let sketch = sketch.filter(|s| s == at).ok_or("the corner overrides must be corners of the frame sketch")?;
            // A crossing is named by the lines crossing there alone (a pair's tube is never cut).
            let crossed = splits(m.corner) && frame::is_crossing(&st, sketch, members, id);
            let mut ends = frame::corner_at_point(&st, sketch, members, id, m.corner == AUTO || crossed).map_err(|e| e.to_string())?;
            // Under Auto the build counts every member ending at the corner, the pairs' too (ruling A16).
            if m.corner == AUTO
                && !crossed
                && let Some(at) = path_point(&app.session, pick)
            {
                let here = |p: &Option<&Sel>| p.and_then(|p| path_point(&app.session, p)).is_some_and(|q| q.dist(at) <= CORNER_TOL);
                ends.extend(pair_ends.iter().filter(|(_, e)| e.iter().any(here)).map(|(id, _)| id.clone()));
            }
            let o = m.overrides.iter().find(|o| o.pick == *pick);
            let (corner, flip) = o.map_or((m.corner, false), |o| (o.corner, o.flip));
            let corner = override_type(corner, m.corner);
            // A crossing's Flip keeps the other tube whole, whatever the type.
            let flips = crossed || override_flips(corner);
            let mut entry = json!({"kind": corner_name(corner)});
            // A row whose Flip was not touched goes back in its saved order, as long as it names the same members;
            // any other row as `corner_at_point` lists them with its Flip (unset where greyed), which the command
            // applies to today's order: so a Mitre or None row is saved in today's order too, and reopens unflipped.
            let same = |order: &Vec<String>| order.len() == ends.len() && ends.iter().all(|e| order.contains(e));
            match o.and_then(|o| o.saved.as_ref()).filter(|(order, was)| *was == flip && same(order)) {
                Some((order, _)) => entry["members"] = json!(order),
                None => {
                    entry["flip"] = json!(flip && flips);
                    entry["members"] = json!(ends);
                }
            }
            if let Some(gap) = o.map(|o| o.gap.trim()).filter(|g| !g.is_empty()) {
                entry["gap"] = json!(gap);
            }
            // Its own Coped, where it has one: an override's Coped that equals the frame's stays its own, so a
            // later change to the frame's Coped leaves this corner as it is.
            if let Some(c) = o.and_then(|o| o.coped) {
                entry["coped"] = json!(c);
            }
            corners.push(entry);
        }
    }
    // Overrides whose corner has gone stay until removed (the feature then says so).
    if let Some(Value::Array(kept)) = extra.get("corners") {
        corners.extend(kept.iter().cloned());
    }
    if !corners.is_empty() {
        p["corners"] = json!(corners);
    }
    if m.up != 0
        && let Some((up, _)) = UP_AXES.get(m.up)
    {
        p["up"] = json!(up);
    }
    // Each picked line's and kept pair's own turn, and a continuous member's (`$path`); a pair's or a continuous
    // member's comes from the feature or a script, as its rows show none. A member no longer in the path sends none.
    let member = |k: &String| lines.contains(k) || pair_ends.iter().any(|(id, _)| id == k) || (m.continuous && k == "$path");
    let turns: Map<String, Value> =
        m.turns.iter().filter(|(k, d)| member(k) && d.rem_euclid(360.0) != 0.0).map(|(k, d)| (k.clone(), json!(d))).collect();
    if !turns.is_empty() {
        p["turns"] = Value::Object(turns);
    }
    if let Value::Object(o) = &mut p {
        for (key, v) in extra {
            o.entry(key.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(vec![("frame.member".into(), p)])
}

/// Whether a weld gap typed as `g` is none: empty, or a plain 0 (`0`, `0 mm`; a parameter that is 0 now is kept).
fn no_gap(s: &Session, g: &str) -> bool {
    g.trim().is_empty() || (solidcraft_engine::doc::expr::is_literal(g) && s.doc.eval(g, ValueKind::Length).is_ok_and(|v| v == 0.0))
}

/// Where a point picked into the path is in the world, as the view shows it: a sketch point picked across sketches
/// (`<sketch>:<point>`) where its sketch puts it, a construction point where it is built, any other pick as
/// [`crate::primitive_placement::world_point`] finds it.
fn path_point(s: &Session, sel: &Sel) -> Option<cad_values::Vec3> {
    match sel {
        Sel::SketchPoint { id } if id.contains(':') => {
            let (sketch, point) = id.split_once(':')?;
            crate::primitive_placement::world_point(s, &Sel::ExternalSketchPoint { sketch: sketch.parse().ok()?, id: point.to_string() })
        }
        // The point picked, by its feature id when the pick carries one (#28984).
        Sel::ConstructionPoint { name, feature } => {
            match s.world_state().ok()?.construct.iter().find(|c| feature.map_or(c.name == *name, |id| c.feature == id))?.geom {
                solidcraft_engine::doc::construct::ConstructGeom::Point(p) => Some(p),
                _ => None,
            }
        }
        _ => crate::primitive_placement::world_point(s, sel),
    }
}

/// A point picked into the path as `frame.member` takes it; the origin stays the origin.
fn point_ref(app: &SolveApp, sel: &Sel) -> Result<Value, String> {
    match sel {
        Sel::Vertex { body, point }
            if body.is_empty() && [point.x, point.y, point.z].iter().all(|v| v.abs() < 1e-9) && crate::snap_wake::snapped(app, *point).is_none() =>
        {
            Ok(json!({"type": "origin"}))
        }
        _ => crate::dialogs::construct_ref(app, sel),
    }
}

/// The dialog editing a frame member feature, filled from it: the path holds its lines, then each
/// pair's two points, each point keeping the reference it was saved as.
pub fn for_feature(app: &SolveApp, feature: &solidcraft_engine::doc::Feature) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let kind = &feature.kind;
    let FeatureKind::FrameMember {
        path_sketch,
        lines,
        continuous,
        pairs,
        groups,
        profile,
        anchor,
        locate,
        offset,
        angle,
        mirror,
        up,
        body_name,
        corner,
        flip,
        corners,
        fit_ends,
        coped,
        gap,
        next_pair,
        turns,
        ..
    } = kind
    else {
        return None;
    };
    let (_, mut inputs) = start(app, "frame.member")?;
    let st = app.session.model.state();
    let mut m = Member::new();
    m.all = lines.is_empty() && path_sketch.is_some();
    m.continuous = *continuous;
    // The sketch's lines (without the pairs' ids, which come after them, or an Auto frame's later pieces).
    let ids = if m.all {
        let (ids, later) = frame::member_parts(&st, kind).unwrap_or_default();
        ids.into_iter().zip(later).filter(|(_, piece)| piece.is_none()).map(|(id, _)| id).collect()
    } else {
        lines.clone()
    };
    let ids = ids.into_iter().filter(|id| !pairs.iter().any(|p| p.id == *id));
    let mut items: Vec<Sel> = path_sketch.map(|ps| ids.map(|id| Sel::ExternalSketchCurve { sketch: ps.0, id }).collect()).unwrap_or_default();
    m.refs = vec![None; items.len()];
    m.pair_ids = vec![None; items.len()];
    for pair in pairs {
        for end in [&pair.a, &pair.b] {
            items.push(crate::dialogs::point_pick(&app.session, end));
            m.refs.push(serde_json::to_value(end).ok());
            m.pair_ids.push(Some(pair.id.clone()));
        }
    }
    m.path.clone_from(&items);
    if let Some(i) = inputs.get_mut(0) {
        i.items = items;
    }
    match profile {
        MemberProfile::Library { profile } => {
            let kinds = frame::profile_kinds();
            if let Some((index, k)) = kinds.iter().enumerate().find(|(_, k)| k.kind == profile.kind)
                && let Some(values) = m.dims.get_mut(index)
            {
                m.kind = index;
                for (name, v) in k.required.iter().chain(k.optional).zip(values.iter_mut()) {
                    *v = profile.dims.get(*name).map(|e| shown_expr(e, frame::dimension_kind(name))).unwrap_or_default();
                }
            }
        }
        MemberProfile::LibraryProfile { id } => m.library = Some(id.clone()),
        MemberProfile::Sketch { sketch, profiles: ProfileSel::All } => {
            m.whole = Some(sketch.0);
            m.picker.design_sketch = Some(sketch.0);
        }
        MemberProfile::Sketch { sketch, profiles } => {
            m.section_source = crate::frame_section_picker::SectionSource::Sketch;
            m.picker.design_sketch = Some(sketch.0);
            let picks = st.sketch(sketch.0).map(|ss| profile_indices(ss, profiles)).unwrap_or_default();
            if let Some(i) = inputs.get_mut(1) {
                i.items = picks.into_iter().map(|index| Sel::Profile { sketch: sketch.0, index }).collect();
            }
        }
        MemberProfile::Custom { regions, label, origin } => {
            m.section_source = crate::frame_section_picker::SectionSource::File;
            m.picker.load_saved_custom(regions, label, origin.as_ref(), app.session.path.as_deref());
        }
    }
    m.anchor = anchor_index(*anchor).unwrap_or(0);
    if let FeatureKind::FrameMember { point, .. } = kind {
        m.point = point.clone();
    }
    m.angle = angle.as_deref().map(|a| shown_expr(a, ValueKind::Angle)).unwrap_or_default();
    m.mirror = *mirror;
    let up = serde_json::to_value(up).ok();
    m.up = UP_AXES.iter().position(|(a, _)| up.as_ref().and_then(Value::as_str) == Some(*a)).unwrap_or(0);
    m.locate = *locate;
    // Where a file holds both, the member is built from its `locate`, so the dialog shows that one.
    m.from_anchor = offset.filter(|_| locate.is_none());
    m.name = body_name.clone().unwrap_or_default();
    // A located point stays as the feature has it (`m.locate`: the member stays where it is
    // attached); Offset A and B show it from the anchor, worked out once below (or once a section
    // can be laid out, `sync_offset`).
    let mut extra = Map::new();
    m.corner = corner_index(corner);
    m.flip = *flip;
    m.fit_ends = *fit_ends;
    m.coped = *coped;
    m.gap = gap.as_deref().map(|g| shown_expr(g, ValueKind::Length)).unwrap_or_default();
    m.next_pair = *next_pair;
    m.turns.clone_from(turns);
    // Each override shows as the point of its corner; one whose lines no longer end there alone
    // (one has gone, or another now ends there too), or one of a corner where a point-to-point
    // member ends (not a sketch point the input can show), is kept as it is, listed with a bin so
    // that it can be removed ([`kept_corner_text`]).
    let path_lines: Vec<String> = if m.all { Vec::new() } else { lines.iter().filter(|id| !pairs.iter().any(|p| p.id == **id)).cloned().collect() };
    let auto = m.corner == AUTO;
    let matched = |ps: u64, members: &[String]| {
        let id = frame::corner_point(&st, ps, members)?;
        let crossed = splits(m.corner) && frame::is_crossing(&st, ps, &path_lines, &id);
        let ends = frame::corner_at_point(&st, ps, &path_lines, &id, auto || crossed).ok()?;
        (ends.len() == members.len() && ends.iter().all(|e| members.contains(e))).then_some((ps, id))
    };
    // Flip shows an override whose members run in another order than today's rules give them (saved as an order),
    // worked out on the model before this feature (as the command applies a Flip).
    let before = app.session.model.state_before(feature.id);
    let flipped = |lines: &[String]| frame::default_order(&app.session.doc, &before, feature, lines).is_ok_and(|d| d.get(..2) != lines.get(..2));
    let mut missing = Vec::new();
    for o in corners {
        let lines: Vec<String> = o.lines().map(str::to_string).collect();
        match path_sketch.and_then(|ps| matched(ps.0, &lines)) {
            Some((sketch, id)) => {
                let pick = Sel::ExternalSketchPoint { sketch, id };
                if let Some(i) = inputs.get_mut(2) {
                    i.items.push(pick.clone());
                }
                let flip = flipped(&lines);
                let gap = o.gap.as_deref().map(|g| shown_expr(g, ValueKind::Length)).unwrap_or_default();
                m.overrides.push(Override { flip, gap, coped: o.coped, saved: Some((lines, flip)), ..Override::new(pick, corner_index(&o.kind)) });
            }
            None => missing.push(o),
        }
    }
    if !missing.is_empty() {
        extra.insert("corners".into(), json!(missing));
    }
    if !groups.is_empty() {
        let path = path_sketch.as_ref()?;
        // Keep unsupported saved settings visible to command validation rather than dropping
        // them when the shown group's line picks replace the flat path input.
        if !pairs.is_empty() {
            extra.insert("pairs".into(), json!(pairs));
            extra.insert("next_pair".into(), json!(next_pair));
        }
        m.groups = groups
            .iter()
            .map(|g| {
                let ids = if g.lines.is_empty() { frame::member_line_ids(&st, kind).unwrap_or_default() } else { g.lines.clone() };
                Group {
                    card: Default::default(),
                    lines: ids.into_iter().map(|id| Sel::ExternalSketchCurve { sketch: path.0, id }).collect(),
                    anchor: anchor_index(g.anchor).unwrap_or(0),
                    locate: g.locate,
                    from_anchor: g.offset.filter(|_| g.locate.is_none()),
                    point: g.point.clone(),
                    angle: g.angle.as_deref().map(|a| shown_expr(a, ValueKind::Angle)).unwrap_or_default(),
                    mirror: g.mirror,
                    name: g.body_name.clone().unwrap_or_default(),
                }
            })
            .collect();
        m.current = usize::MAX;
        m.all = matches!(groups.as_slice(), [one] if one.lines.is_empty());
        m.show(0, &mut inputs);
    }
    if m.locate.is_some() || m.from_anchor.is_some() {
        sync_offset(app, &mut m, &inputs, &extra);
    }
    Some((Kind::Frame(m), inputs, extra))
}

/// What Trim/Extend's targets accept: members, planes and faces (flat or curved), bodies to cope
/// to, and points and straight lines (edges, sketch lines, axes) to extend a member to.
const TRIM_TO: crate::selection::Accept =
    BODIES | FACES | PLANES | EDGES | AXES | SKETCH_LINES | VERTICES | POINTS | CONSTRUCTION_POINTS | SNAP_POINTS | ORIGIN;

/// Which end of each member moves, as `frame.trim` names it, and its label.
const ENDS: [(&str, &str); 3] = [("auto", "ui.frame_trim.nearer_end"), ("start", "ui.frame_trim.start"), ("end", "ui.frame_trim.end")];

/// The Trim/Extend dialog's values (the members and targets are its selection inputs).
#[derive(Clone, Debug, Default)]
pub struct Trim {
    /// An index into [`ENDS`].
    pub end: usize,
    pub gap: String,
    /// Targets of the feature being edited that a pick can't show (a member's chosen side, a
    /// face or plane kept as the design saved it), passed back as they are while kept.
    pub kept: Vec<Value>,
    pub keep: bool,
    /// Each point target's reference, fixed as it was picked (or as the feature saved it): a
    /// snap point is known only while it stays among the woken ones, and a component's origin
    /// shows as the design's.
    pub point_refs: Vec<(Sel, Value)>,
}

/// The Trim/Extend rows (after the selection inputs); true when Enter was pressed in a value.
pub fn trim_rows(host: &mut impl ToolBody, t: &mut Trim) -> bool {
    let ends: Vec<&str> = ENDS.iter().map(|e| e.1).collect();
    render(host, [Field::choice("frame_trim_end", "ui.frame_trim.end", &mut t.end, &ends)]);
    let enter = render(host, [Field::expr("gap", "Gap", &mut t.gap, "0 mm")]);
    if !t.kept.is_empty() {
        let label = tr!("ui.frame_trim.more_targets", count = &t.kept.len().to_string());
        render(
            host,
            [Field::accessory(
                "keep_targets",
                crate::tool_form::Accessory::LabeledToggle { label: "ui.frame_trim.keep", caption: &label, value: &mut t.keep },
            )],
        );
    }
    enter
}

/// The body a pick names, when it is a member's: the member, a face of it, or an edge or corner
/// of it (a click near its edge, or a window over it, still names the member to trim).
fn member_body(app: &SolveApp, pick: &Sel) -> Option<String> {
    let body = match pick {
        Sel::Body { name } => name,
        Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => body,
        _ => return None,
    };
    app.session.model.state().frame_member(body).is_some().then(|| body.clone())
}

/// Whether `body` is a frame member nothing has changed since it was made, so its line and
/// profile still describe it and a pick on it can butt it.
fn unchanged_member(s: &Session, body: &str) -> bool {
    let st = s.model.state();
    st.frame_member(body).zip(st.body(body)).is_some_and(|(r, b)| !b.transferred && r.is_unchanged(&b.body))
}

/// A window in Trim/Extend's To: the edges it takes of an unchanged member, when there are
/// several, are that member (a window means "these members"); a lone edge stays its line.
pub(crate) fn trim_window(s: &Session, sels: Vec<Sel>) -> Vec<Sel> {
    let mut edges: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for x in &sels {
        if let Sel::Edge { body, .. } = x {
            *edges.entry(body.as_str()).or_default() += 1;
        }
    }
    let mut out: Vec<Sel> = Vec::new();
    for x in &sels {
        let pick = match x {
            Sel::Edge { body, .. } if edges.get(body.as_str()).is_some_and(|n| *n > 1) && unchanged_member(s, body) => {
                Sel::Body { name: body.clone() }
            }
            _ => x.clone(),
        };
        if !out.contains(&pick) {
            out.push(pick);
        }
    }
    out
}

/// The command Trim/Extend's OK runs (`extra`: parameters kept from the feature being edited).
pub fn trim_commands(app: &SolveApp, t: &Trim, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    let mut members: Vec<String> = Vec::new();
    for pick in crate::selection::items(inputs, 0) {
        let body = member_body(app, pick).ok_or_else(|| tr!("ui.frame_trim.pick_members").to_string())?;
        if !members.contains(&body) {
            members.push(body);
        }
    }
    if members.is_empty() {
        return Err(tr!("ui.frame_trim.pick_members_first").to_string());
    }
    let mut to: Vec<Value> = Vec::new();
    for pick in crate::selection::items(inputs, 1) {
        // A member's body or a face of it butts the member; a straight edge of it is that edge's
        // line and a corner that point, as on any other body. A curved edge has no line: it
        // butts the member. (A window's edges of one member arrive as its body: `trim_window`.)
        let member = member_body(app, pick).filter(|name| match pick {
            // Picking the whole body of a changed member still gives the refusal.
            Sel::Body { .. } => true,
            // A face picked on a changed member follows that actual face, rather than using
            // a stale sketch/profile side.
            Sel::Face { .. } => unchanged_member(&app.session, name),
            Sel::Edge { .. } => !crate::dialogs::is_straight_edge(&app.session, pick) && unchanged_member(&app.session, name),
            _ => false,
        });
        let target = match (member, pick) {
            // A member, or a face of one: a butt joint against it.
            (Some(body), _) => json!(body),
            // A curved face: the end coped to its surface.
            (None, face @ Sel::Face { body, index, .. })
                if app.session.world_state().ok().and_then(|st| st.body(body).map(|b| b.body.planar_face(*index).is_none())).unwrap_or(false) =>
            {
                json!({"surface": crate::dialogs::construct_ref(app, face)?})
            }
            // A body that isn't a member: the end coped to it.
            (None, Sel::Body { name }) => json!({"body": name}),
            // The exact face (its body, index and path), as Start Sketch picks one.
            (None, face @ Sel::Face { point, .. }) => json!({
                "plane": crate::sketch_attachment_ui::face_plane(app, face).unwrap_or_else(|| json!({"face": [point.x, point.y, point.z]}))
            }),
            (None, Sel::Plane { name, feature }) => json!({"plane": Sel::pick_key(name, *feature)}),
            // A point: the end square to the member through it.
            (None, pick) if is_point(pick) => {
                let fixed = t.point_refs.iter().find(|(s, _)| s == pick).map(|(_, r)| r.clone());
                json!({"point": fixed.map_or_else(|| point_ref(app, pick), Ok)?})
            }
            // A sketch line picked with its sketch.
            (None, Sel::ExternalSketchCurve { sketch, id }) => json!({"line": {"sketch": sketch, "curve": id}}),
            // A straight edge, sketch line or axis: the end in the plane through it nearest square to the member.
            (None, pick @ (Sel::Edge { .. } | Sel::SketchCurve { .. } | Sel::Axis { .. })) => {
                json!({"line": crate::dialogs::construct_ref(app, pick)?})
            }
            _ => return Err(tr!("ui.frame_trim.target_kinds").to_string()),
        };
        if !to.contains(&target) {
            to.push(target);
        }
    }
    if t.keep {
        to.extend(t.kept.iter().cloned());
    }
    if to.is_empty() {
        return Err(tr!("ui.frame_trim.pick_targets").to_string());
    }
    let mut p = json!({"members": members, "to": to});
    if let Some((end, _)) = ENDS.get(t.end).filter(|_| t.end != 0) {
        p["end"] = json!(end);
    }
    put(&mut p, &[("gap", &t.gap)]);
    if let Value::Object(o) = &mut p {
        for (key, v) in extra {
            o.entry(key.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(vec![("frame.trim".to_string(), p)])
}

/// The body of a member in the current model, by its feature and line.
fn body_of(app: &SolveApp, r: &TrimMemberRef) -> Option<String> {
    let id = app.session.doc.feature(r.feature.0)?.id;
    let st = app.session.model.state();
    let record = st.frame_members.iter().find(|m| m.feature == id && m.line == r.line)?;
    st.body(&record.body).filter(|b| b.feature == id).map(|b| b.name.clone())
}

/// The Trim/Extend dialog editing a trim feature, filled from it.
pub fn trim_for_feature(app: &SolveApp, kind: &FeatureKind) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let FeatureKind::FrameTrim { members, to, end, gap } = kind else { return None };
    let (_, mut inputs) = start(app, "frame.trim")?;
    let mut t = Trim::default();
    if let Some(i) = inputs.get_mut(0) {
        i.items = members.iter().filter_map(|m| body_of(app, m)).map(|name| Sel::Body { name }).collect();
    }
    let mut picks = Vec::new();
    for target in to {
        match target {
            // A member's body as a cope target (`{"body": ..}`): picked, it would butt the member.
            TrimTarget::Body { body } if app.session.model.state().frame_member(body.0.as_str()).is_some() => t.kept.push(json!({"body": body.0})),
            TrimTarget::Member { member, side: None } if let Some(name) = body_of(app, member) => picks.push(Sel::Body { name }),
            TrimTarget::Plane { plane: PlaneRef::Origin { name } } => picks.push(Sel::Plane { name: name.clone(), feature: None }),
            TrimTarget::Plane { plane: PlaneRef::Construction { feature, placement: None } } if let Some(f) = app.session.doc.feature(feature.0) => {
                picks.push(Sel::Plane { name: f.name.clone(), feature: Some(f.id) })
            }
            TrimTarget::Member { member, side } => {
                t.kept.push(json!({"member": {"feature": member.feature.to_string(), "line": member.line}, "side": side}))
            }
            TrimTarget::Plane { plane } => t.kept.push(json!({"plane_ref": plane})),
            // Shown as the point they stand for, as a pair's points are.
            TrimTarget::Point { point } => {
                let pick = crate::dialogs::point_pick(&app.session, &point.0);
                if let Ok(r) = serde_json::to_value(&point.0) {
                    t.point_refs.push((pick.clone(), r));
                }
                picks.push(pick);
            }
            // A line or face kept as saved until a new pick replaces it.
            TrimTarget::Line { line } => t.kept.push(json!({"line": line.0})),
            TrimTarget::Surface { surface } => t.kept.push(json!({"surface": surface.0})),
            TrimTarget::Body { body } => picks.push(Sel::Body { name: body.0.clone() }),
        }
    }
    if let Some(i) = inputs.get_mut(1) {
        i.items = picks;
    }
    t.keep = !t.kept.is_empty();
    t.end = match end {
        TrimEnd::Auto => 0,
        TrimEnd::Start => 1,
        TrimEnd::End => 2,
    };
    t.gap = gap.as_deref().map(|g| shown_expr(g, ValueKind::Length)).unwrap_or_default();
    Some((Kind::FrameTrim(t), inputs, Map::new()))
}

#[cfg(test)]
#[path = "dialogs_frame_tests.rs"]
mod tests;
