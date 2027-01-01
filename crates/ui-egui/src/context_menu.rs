//! Context menus, one look everywhere.
//!
//! The viewport's right-click opens a list of commands for the selection or the thing under the
//! cursor: faces, edges, bodies, sketch entities or empty space. The optional radial marking
//! menu adds eight commands around the cursor, with Repeat at the top. With that preference on,
//! holding the right button opens it too; releasing over a direction picks a command (a flick).
//! The browser's right-click
//! opens the same list styling for a body, sketch or component.
//!
//! Items are commands (by id, with parameters filled from the target) or `ui.*` actions on view
//! state; [`items`] lists them and [`run_item`] runs one, so the control channel (`ui.menu`,
//! `ui.menuPick`) and tests reach everything a click does.

#[cfg(test)]
use crate::ui_kit::LIST_W;
use crate::ui_kit::{Container, Item, Menu, MenuAnchor, Surface};
use egui::{Pos2, Rect};
#[cfg(test)]
use egui::{Vec2, pos2, vec2};
use serde::Serialize;
use serde_json::{Value, json};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::{
    Sel,
    doc::{FeatureKind, ModelBody},
    plugin::ContextPlace,
};

use crate::SolveApp;

mod submenus;
pub use crate::context_menu_selection::delete;

/// What a menu is about.
#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Target {
    /// The viewport: the selection, or empty space.
    #[default]
    Viewport,
    Body {
        name: String,
    },
    Sketch {
        id: u64,
    },
    /// Construction geometry (its feature id).
    Plane {
        id: u64,
    },
    /// A native feature row in a component's Features folder.
    Feature {
        id: u64,
    },
    /// An origin plane (XY, XZ or YZ).
    OriginPlane {
        name: String,
    },
    /// An origin axis (X, Y or Z).
    OriginAxis {
        name: String,
    },
    /// An origin point (O).
    OriginPoint {
        name: String,
    },
    Component {
        id: u64,
    },
    Occurrence {
        path: Vec<u64>,
    },
    /// A browser group of items, under the design (`scope` `c0`) or a placement (`o:<path>`).
    Group {
        id: solidcraft_engine::doc::ids::ObjectId,
        scope: String,
    },
    /// The Origin folder.
    Origin,
    /// Document Settings › Units.
    Units,
    /// Insert › Insert Design: the designs open in other tabs, and Browse… (#8570).
    InsertDesign,
    /// Model › Edit Sketch: choose an existing sketch when none is uniquely selected.
    EditSketch,
    /// Move to Folder started from the command search: the timeline folders to move the selected
    /// features and folders into.
    MoveToFolder,
    /// Assemble › Joint Limits: choose the joint when none, or more than one, is picked (#39151).
    JointLimits,
    /// Replace Sketch from a design file (#11125): the file's sketches, one of which takes the
    /// place of sketch `sketch`'s contents.
    ReplaceSketchFile {
        sketch: u64,
        path: String,
        sketches: Vec<(u64, String)>,
    },
    /// View › Visual style: the view's style and whether to use styles saved on bodies.
    VisualStyle,
    /// Drag scope started from command search: what a drag on a part moves, the current choice
    /// marked (the Navigation Bar's Drag menu has the same rows).
    DragScope,
    /// Restore Named View started from the toolbar: the views to choose from (#28025).
    RestoreView,
    /// Set View Orientation started from the command search or a shortcut: Set as Front or Top,
    /// or Reset (#29855).
    SetViewOrientation,
    /// View › Navigation tool: Orbit, Pan, Zoom; the latched one marked (#8868).
    ViewTool,
    /// Selection filter: Faces, Bodies, Components; the current one marked (#11505).
    SelectionFilter,
    /// Selection mode: what a click on the model picks, the current one marked (#4255).
    SelectionMode,
    /// Move to sheet or Copy to sheet in the Drawing ribbon: the open drawing's sheets, for the
    /// one view selected (#19027).
    ViewToSheet {
        copy: bool,
    },
    /// The mouse mappings (Preferences › Navigation), from the status bar (#7023).
    Navigation,
    /// An assembly joint.
    Joint {
        id: u64,
    },
    /// A named origin in the Joints folder.
    JointOrigin {
        name: String,
    },
    /// A motion link under the browser's Joints folder, as `joint.list` numbers them (#6825).
    Link {
        index: usize,
    },
    /// A command (toolbar button, panel drop-down row, S box row).
    ToolbarCommand {
        id: String,
    },
    /// The toolbar's empty space.
    Toolbar,
    /// An application-bar item, or empty space (None).
    AppBar {
        id: Option<String>,
    },
    /// The History controls (first, previous, next, last, and Play when shown).
    HistoryControls,
    /// The 2D Timeline's settings button: its options.
    Timeline2dOptions,
    /// The History folder, with History in the browser: the History controls as menu entries.
    HistoryFolder,
    /// A feature in the History bar.
    Timeline {
        feature: u64,
    },
    /// The workspace switcher.
    Workspace,
    /// The workspace switcher's right-click: the options of the workspace it shows.
    WorkspaceOptions,
    /// The view gizmo (axes or a custom body) at the viewport's corner.
    ViewGizmo,
    /// The Named Views folder, and one view (saved or standard) in it.
    NamedViews,
    NamedView {
        name: String,
    },
    /// One named selection in the Named Selections folder (#18716).
    NamedSelection {
        name: String,
    },
    /// The browser's Exploded Views folder, and one exploded view in it, by id (#26898).
    ExplodedViews,
    ExplodedView {
        id: u64,
    },
    /// A canvas (reference image).
    Canvas {
        id: solidcraft_engine::doc::ids::ObjectId,
    },
    /// A point cloud.
    PointCloud {
        id: solidcraft_engine::doc::ids::ObjectId,
    },
    /// A plane of the Section Analysis in the browser's Analysis folder (its id).
    Section {
        plane: u64,
    },
    /// The browser's Analysis folder.
    Analysis,
    /// A weld in the browser's Welds folder (its id).
    Weld {
        id: u64,
    },
    /// A weld's symbol in the browser's Annotations folder (its weld's id).
    WeldSymbol {
        id: u64,
    },
    /// A saved section in the browser's Analysis folder (its name).
    SavedSection {
        name: String,
    },
    /// The tubes picked in the Frame Member dialog: Remove Tube (#15705).
    FrameTubes,
    /// A part right-clicked in the 3D view while the Joint window is open, or the space beside the
    /// parts (`body` None).
    JointPart {
        body: Option<String>,
    },
    /// A section's outline in the Loft or Surface Loft dialog: Add Connector (#16528).
    LoftOutline,
    /// The cage of the T-spline Surface being edited: Split in Four, Finish, Cancel (#446).
    TsplineCage,
    /// A rim marker of a T-spline Fill, in the Opening tool or the cage editor: Corner, Straight,
    /// Remove.
    TsplineRimMark,
    /// A component's Bodies, Sketches or Construction folder, under the design (`scope` `c0`)
    /// or a placement (`o:<path>`), or the design's Canvases folder (`c0`).
    Folder {
        component: u64,
        folder: String,
        scope: String,
    },
    /// The quick menu at the cursor: the commands that take the selection (#5501).
    Quick,
    /// The Parts Library header's Sort by button: the card orders (#23334).
    PartsLibrarySort,
    /// A projection (link) listed under its sketch.
    SketchLink {
        sketch: u64,
        link: String,
    },
    /// A group listed under its sketch.
    SketchGroup {
        sketch: u64,
        group: String,
    },
    /// A note's callout in the view (#1631).
    Note {
        id: solidcraft_engine::doc::ids::ObjectId,
    },
    /// A frame's or datum's box on the model (RFC 0025).
    Annotation {
        id: u64,
    },
    /// An annotation plane's row in the Browser (RFC 0025).
    AnnotationPlane {
        id: u64,
    },
    /// An annotation plane's dimension, at its text on the model (RFC 0025; #29110).
    PlaneDimension {
        plane: u64,
        id: String,
    },
}

/// A command entry: label, icon, shortcut and enablement come from the registry.
/// Collision Shape ▸ a choice for `target` (a body, or a component's bodies).
fn collision_menu(app: &SolveApp, target: serde_json::Value) -> Item {
    let mut menu = cmd(app, "body.collision", "Collision Shape");
    // Each choice shows its own shape; the command's icon is the body.
    menu.children = [
        ("auto", "Automatic", "collision_auto"),
        ("mesh", "Full mesh", "mesh_body"),
        ("box", "Box", "box"),
        ("cylinder", "Cylinder", "cylinder"),
        ("sphere", "Sphere", "sphere"),
        ("none", "No collision", "contact_off"),
    ]
    .into_iter()
    .map(|(shape, label, icon)| {
        let mut p = target.clone();
        p["shape"] = json!(shape);
        let mut item = cmd(app, "body.collision", label).with(p);
        item.icon = icon.into();
        item
    })
    .collect();
    menu
}

pub(crate) fn cmd(app: &SolveApp, id: &str, label: &str) -> Item {
    let info = solidcraft_engine::find_command(id).map(|c| c.info(&app.session));
    let shortcut = match id {
        "edit.undo" | "edit.redo" => crate::keymap::keys(app, id).iter().map(|key| crate::ui_kit::chord_label(key)).collect::<Vec<_>>().join(", "),
        _ => key_of(app, id),
    };
    Item {
        id: id.into(),
        label: if info.as_ref().is_some_and(|info| info.label == label) {
            solidcraft_ui_text::tr_command(id, label)
        } else {
            solidcraft_ui_text::tr_label(label)
        }
        .into(),
        shortcut,
        enabled: info.as_ref().is_some_and(|i| i.enabled),
        icon: info.map(|i| i.icon).unwrap_or_default().into(),
        params: None,
        children: Vec::new(),
        swatch: None,
        tip: None,
        ..Default::default()
    }
}

/// The key a row standing for `command` shows: the one that runs it where the view is now, from
/// the shared lookup ([`crate::keymap::display_for`]); none when it has no key (#35620). A row never
/// names a key of its own: the user may have given that key to another command.
pub(crate) fn key_of(app: &SolveApp, command: &str) -> String {
    crate::keymap::display_for(app, command).unwrap_or_default()
}

/// Apply the engine's check for the argument represented by this row.
pub(crate) fn checked_choice(app: &SolveApp, mut item: Item, current: &Value) -> Item {
    item.checked =
        item.params.as_ref().and_then(|params| solidcraft_engine::cmd::state::command_choice_checked(&app.session, &item.id, params, current));
    item
}

fn choice(app: &SolveApp, id: &str, label: &str, params: Value, current: &Value) -> Item {
    let mut item = checked_choice(app, cmd(app, id, label).with(params), current);
    item.shortcut.clear();
    item
}

/// The styles a body can keep, as choices of command `id`.
fn body_style_choices(app: &SolveApp, id: &str, target: &Value, current: &Value) -> Vec<Item> {
    use solidcraft_engine::doc::BodyVisualStyle::{Shaded, ShadedWithEdges, ShadedWithHiddenEdges, Wireframe};
    [ShadedWithEdges, Shaded, Wireframe, ShadedWithHiddenEdges]
        .into_iter()
        .filter_map(|style| {
            let (_, label) = crate::navigation_slots::VISUAL_STYLES.get(usize::from(style.index()))?;
            let mut params = target.clone();
            params["style"] = json!(style.name());
            let mut item = choice(app, id, label, params, current).alias(&format!("menu:{id}:{}", style.name()));
            item.icon = crate::navigation_slots::visual_style_icon(style.index()).into();
            Some(item)
        })
        .collect()
}

/// Mark the saved choice even while the view ignores it. A mixed selection checks no row.
fn body_visual_style_menu(app: &SolveApp, bodies: &[String]) -> Item {
    let bodies = app.session.body_style_targets(bodies);
    let mut styles = bodies.iter().map(|name| app.session.doc.body_visual_styles.get(name).map_or("inherit", |style| style.name()));
    let current = json!(styles.next().filter(|first| styles.all(|style| style == *first)));
    let id = "body.visual_style";
    let mut menu = cmd(app, id, tr!(app, "navbar.visual_style"));
    let inherit = choice(app, id, tr!(app, "ui.use_view_style"), json!({"bodies":bodies,"style":"inherit"}), &current);
    menu.children.push(inherit.alias("menu:body.visual_style:inherit"));
    menu.children.push(Item::sep());
    menu.children.extend(body_style_choices(app, id, &json!({"bodies":bodies}), &current));
    menu
}

/// A view action (`ui.*`).
pub(crate) fn act(id: &str, label: &str, icon: &str) -> Item {
    Item::action(id, label, icon)
}

/// What the browser did with a right-click (#20011).
///
/// A browser may take a right-click for itself: Firefox takes a Shift+right-click, opens its own
/// menu and never offers the page its context menu event, which no page can stop. The browser
/// offers the event when the click is the page's, as Chrome, Edge and Safari always do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrowserMenu {
    /// The browser offered the page its context menu event: the click is the page's, and the app
    /// may open its own menu.
    #[default]
    Offered,
    /// The browser took the click and opened its own menu: the app opens no menu of its own
    /// under the browser's.
    Taken,
}

/// Menu state kept between frames. The anchor is `app.viewport.context_menu`.
#[derive(Default)]
pub struct MenuState {
    /// The radial tools editor is open; its menu can be edited without an active sketch.
    pub(crate) radial_editor: bool,
    pub(crate) radial_editor_sketch: bool,
    pub target: Target,
    /// The design the menu opened on ([`solidcraft_engine::Session::uid`]): its target's ids and
    /// names mean other things in another one (see [`close_if_another_design`]).
    session: u64,
    /// The radial ring is shown (viewport menus).
    pub radial: bool,
    /// The viewport menu shows as the pen wheel (a pen's right-click).
    pub(crate) wheel: Option<crate::pen_wheel::Wheel>,
    /// `ui.menu` asked to open at a point once the pointer got there, as a pen's right-click when
    /// the flag is set.
    pending: Option<(Pos2, Target, bool)>,
    /// An inline rename in progress.
    pub rename: Option<Rename>,
    /// The Custom Opacity card, asking for a percentage.
    pub(crate) opacity: Option<crate::opacity_menu::Prompt>,
    /// A delete waiting for its confirmation (it takes or breaks other features).
    pub confirm: Option<crate::delete::Pending>,
    /// A selected part has no free joint value for the explicit assembly Move command.
    pub(crate) joint_move_warning: Option<crate::joint_handles::Blocked>,
    /// Extract to File's full check for the open component menu.
    pub(crate) extract_trial: ExtractTrial,
    /// Identical copies Extract to File found, waiting to be linked too.
    pub link_copies: Option<crate::linked_source::Copies>,
    /// The Properties window: title and measurements.
    pub props: Option<(String, Value)>,
    /// Its measurement while it runs beside the window (#5203).
    pub props_measuring: Option<crate::design_properties::Measuring>,
    /// The selection the Properties window last looked at: it follows a new one.
    pub props_follows: Option<Vec<solidcraft_engine::Sel>>,
    /// What the Properties window measured (command, params, title) and the design it measured:
    /// the design changing measures it again.
    pub props_of: Option<crate::design_properties::Asked>,
    /// The viewport menu opened over something: it offers Select Other.
    pub over_geometry: bool,
    /// The plane under the cursor when the viewport menu opened: it offers a sketch on it.
    pub plane: Option<String>,
    /// The section plane whose cut face was under the cursor when the viewport menu opened: it
    /// offers to turn it off.
    pub section_plane: Option<u64>,
    /// The face under the cursor when the viewport menu opened: Section View cuts on its plane.
    pub face: Option<Sel>,
    /// The sketch of the profile under the cursor when the viewport menu opened. With several
    /// profiles selected, the sketch entries of the menu act on this one (#22106).
    pub(crate) profile_sketch: Option<u64>,
    /// The construction axis under the cursor when the viewport menu opened. A right-click leaves
    /// it unselected, as it does a plane; the menu offers Find in Browser for it (#15355).
    pub axis: Option<String>,
    /// The model line under the cursor when the sheet's menu opened: its view and the body that
    /// drew it, which Hide in This View leaves out of that view (#22107).
    pub drawing_line: Option<(u64, solidcraft_engine::drawing_view::Shown)>,
    /// The automatic centre mark or line a right-click on the sheet landed on (#34859).
    pub auto_mark: Option<solidcraft_engine::drawing_scene::AutoMarkState>,
    /// The parts list under the cursor when the sheet's menu opened. A table is not one of the
    /// selection's objects, so the menu is the list's, and Renumber numbers that list (#22861).
    pub(crate) parts_list: Option<u64>,
    /// The title block text cell under the cursor when the sheet's menu opened: its sheet, its name
    /// and whether it shows a logo, for Logo... and Remove Logo (#19031).
    pub(crate) title_cell: Option<(u64, String, bool)>,
    /// The sketch of the 3D Brush stroke under the right-click.
    ink_sketch: Option<u64>,
    /// The exact point of the model under the right-click: Add Note Here anchors a note there.
    pub(crate) note_at: Option<[f64; 3]>,
    /// The body that point is on, when the right-click was on one (Move/Copy starts its pivot there).
    pub(crate) note_body: Option<String>,
    /// [`Self::note_at`] snapped to the model's points in reach, for Move/Copy's pivot.
    pub(crate) move_point: Option<[f64; 3]>,
    /// Where the viewport menu opened and the keys held at that click (Select Other adds with
    /// them).
    pub(crate) opened: Option<(Pos2, crate::tool_modifiers::Held)>,
    /// The viewport menu's right-click selected what was under it: where the menu opened, the
    /// selection before and the one it made. Select Other puts the one before back.
    picked: Option<MenuSelection>,
    /// The selection the open menu is about; none when the right-click landed on something it
    /// leaves unselected, so what is selected is not what was clicked. Plugin rows act on the
    /// selection, so they are offered only while it is still this.
    about: Option<Vec<Sel>>,
    /// The button that opened the menu, when it toggles it: a press there is not a press outside,
    /// so its click closes the menu instead of closing and reopening it (#1522).
    opener: Option<Rect>,
    /// The menu was on screen in an earlier frame. Until then a press is the opening click's own.
    shown: bool,
    /// The OS window of a popped-out panel whose row opened the menu: only that window draws it
    /// (#19364). `None`: the window the app is drawn in.
    window: Option<egui::ViewportId>,
    /// A pick in a popped-out panel's menu, run once the frame's panel windows are drawn and the
    /// panel layout is back with the app (#19364).
    deferred: Option<(Item, Pos2)>,
    /// What the browser did with the last right-click (#20011): `Taken` when the browser opened
    /// its own menu, so the app opens none of its own under it.
    pub browser_menu: BrowserMenu,
    /// Clicks and selections the quick menu follows.
    pub(crate) quick: crate::quick_menu::Watch,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RenameWhat {
    Body(String),
    /// Several bodies renamed with one name, numbered after the first (#12341).
    Bodies(Vec<String>),
    Feature(u64),
    Component(u64),
    /// One placement, whose row shows a name of its own (#33891).
    Occurrence(u64),
    Group(solidcraft_engine::doc::ids::ObjectId),
    TimelineGroup(solidcraft_engine::doc::ids::ObjectId),
    Canvas(solidcraft_engine::doc::ids::ObjectId),
    View(String),
    /// A named selection, by name (#18716).
    Selection(String),
    Joint(u64),
    SavedSection(String),
}

#[derive(Clone, Debug)]
pub struct Rename {
    pub what: RenameWhat,
    pub text: String,
    pub at: Pos2,
    pub(crate) focused: bool,
    /// Edited in the browser row itself, not in the floating box.
    pub(crate) inline: bool,
    pub(crate) inline_id: Option<egui::Id>,
    /// The design it was begun in ([`solidcraft_engine::Session::uid`]): once another design is
    /// shown the rename is given up, as the same id there names something else.
    pub(crate) session: u64,
}

/// Radial slots, clockwise from the top.
#[cfg(test)]
const DIRS: usize = 8;
/// Half axes of the ring of radial items.
#[cfg(test)]
const RX: f32 = crate::ui_kit::RADIAL_RADIUS;
#[cfg(test)]
const RY: f32 = crate::ui_kit::RADIAL_RADIUS;

// ---------------------------------------------------------------------------------------------
// What the menus offer
// ---------------------------------------------------------------------------------------------

/// The bodies a body menu's Rename Selected Bodies renames together (#12341): the selection,
/// when it holds several bodies and the menu is for one or all of them. `None` leaves the item
/// out.
fn rename_selected(app: &SolveApp, bodies: &[String]) -> Option<Vec<String>> {
    let selected = sel_bodies(app);
    (selected.len() > 1 && !bodies.is_empty() && bodies.iter().all(|b| selected.contains(b))).then_some(selected)
}

pub(crate) fn sel_bodies(app: &SolveApp) -> Vec<String> {
    // A whole-body selection names every shown body: resolve it here, once per menu build (about
    // 5 ms at 56,000 bodies), never per frame.
    if app.session.all_bodies_selected() {
        return app
            .session
            .selected_items()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|s| if let Sel::Body { name } = s { Some(name) } else { None })
            .collect();
    }
    let mut v: Vec<String> = Vec::new();
    for s in &app.session.selection {
        if let Sel::Body { name } = s
            && !v.contains(name)
        {
            v.push(name.clone());
        }
    }
    v
}

/// The sketch a selected sketch curve or point belongs to. Geometry of a sketch that is not
/// being edited selects as `ExternalSketchCurve` or `ExternalSketchPoint`
/// (`viewport::hit_candidate`). Those two carry the owning sketch's feature id. The entities of
/// the sketch being edited are `SketchCurve` and `SketchPoint` instead. The sketch-editing menu
/// already covers that case.
fn sel_sketch(app: &SolveApp) -> Option<u64> {
    app.session.selection.iter().find_map(|s| match s {
        Sel::ExternalSketchCurve { sketch, .. } | Sel::ExternalSketchPoint { sketch, .. } => Some(*sketch),
        _ => None,
    })
}

/// Bodies the selection touches (bodies, and the bodies of selected faces and edges).
pub(crate) fn touched_bodies(app: &SolveApp) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for s in &app.session.selection {
        let b = match s {
            Sel::Body { name } => name,
            Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } if !body.is_empty() => body,
            _ => continue,
        };
        if !v.contains(b) {
            v.push(b.clone());
        }
    }
    v
}

/// Distinct non-empty occurrence paths in the current selection, preserving order.
fn sel_occurrence_paths(app: &SolveApp) -> Vec<Vec<u64>> {
    let mut paths: Vec<Vec<u64>> = Vec::new();
    for s in &app.session.selection {
        if let Sel::Occurrence { path } = s
            && !path.is_empty()
            && !paths.contains(path)
        {
            paths.push(path.clone());
        }
    }
    paths
}

/// Distinct non-empty bodies referenced by the current selection (faces, edges, vertices,
/// bodies, and occurrences), preserving selection order.
fn selected_viewport_bodies(app: &SolveApp) -> Vec<String> {
    let mut bodies: Vec<String> = Vec::new();
    let mut push = |name: &str| {
        if !name.is_empty() && !bodies.iter().any(|b| b == name) {
            bodies.push(name.to_string());
        }
    };
    for s in &app.session.selection {
        match s {
            Sel::Body { name } => push(name),
            Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => push(body),
            Sel::Occurrence { path } if !path.is_empty() => {
                if let Ok(occ_bodies) = app.session.occurrence_bodies(path, true) {
                    for body in occ_bodies {
                        push(&body);
                    }
                }
            }
            _ => {}
        }
    }
    bodies
}

/// Build the `Isolate` item for a viewport body selection.
///
/// When every selected body maps to a placed component occurrence, isolate those occurrences
/// so all bodies of each selected component stay visible. Otherwise isolate the bodies directly.
fn viewport_isolate_item(bodies: &[String], placements: &mut crate::dialogs::PlacementPaths) -> Option<Item> {
    if bodies.is_empty() {
        return None;
    }
    let mut paths: Vec<Vec<u64>> = Vec::new();
    let mut all_occurrences = true;
    for body in bodies {
        if let Some(path) = placements.occurrence_path_of_body(body) {
            if !paths.contains(&path) {
                paths.push(path);
            }
        } else {
            all_occurrences = false;
            break;
        }
    }
    if all_occurrences && !paths.is_empty() {
        Some(act("ui.isolateOccurrence", "Isolate", "body").with(json!({ "paths": paths })))
    } else {
        Some(act("ui.isolate", "Isolate", "body").with(json!({ "bodies": bodies })))
    }
}

/// Build `Show/Hide`, `Isolate` and, in a placement, `Disable` and `Select All Instances` items
/// for a viewport face or edge selection.
fn viewport_visibility_items(app: &SolveApp) -> Vec<Item> {
    // One table of placements for both.
    let mut placements = crate::dialogs::PlacementPaths::new(&app.session);
    let mut out = hide_and_isolate_items(app, &selected_viewport_bodies(app), &mut placements);
    let placed = viewport_selected_paths(app, &mut placements);
    out.extend(enable_item(app, &placed));
    if !placed.is_empty() {
        out.push(cmd(app, "select.components", "Select All Instances"));
    }
    out
}

/// `Show/Hide` and `Isolate` for `bodies`.
fn hide_and_isolate_items(app: &SolveApp, bodies: &[String], placements: &mut crate::dialogs::PlacementPaths) -> Vec<Item> {
    let all_hidden = !bodies.is_empty() && bodies.iter().all(|b| app.session.visibility.hidden_bodies.contains(b));
    let mut out = vec![act(if all_hidden { "ui.show" } else { "ui.hide" }, "Show/Hide", "eye").key("V").with(json!({ "bodies": bodies }))];
    out.extend(viewport_isolate_item(bodies, placements));
    out
}

/// The menu while the Joint window is open (#40808): the part under the pointer goes out of the way,
/// and beside the parts everything comes back. Nothing here changes the window or its picks.
fn joint_part_items(app: &SolveApp, body: Option<&str>) -> Vec<Item> {
    match body {
        Some(body) => hide_and_isolate_items(app, &[body.to_owned()], &mut crate::dialogs::PlacementPaths::new(&app.session)),
        None => vec![show_all_item(app), exit_isolation_item(app)],
    }
}

/// Anything of the bodies or placements is hidden.
fn parts_hidden(app: &SolveApp) -> bool {
    !app.session.visibility.hidden_bodies.is_empty() || !app.session.visibility.hidden_occurrences.is_empty()
}

/// The empty-space menus' Show All.
fn show_all_item(app: &SolveApp) -> Item {
    let vis = &app.session.visibility;
    // Swap Shown and Hidden can leave only Origin items, joints, joint origins, weld symbols or cable routes hidden; Show All shows them.
    let anything_hidden = parts_hidden(app)
        || !vis.hidden_sketches.is_empty()
        || !vis.hidden_sketch_copies.is_empty()
        || !vis.hidden_folders.is_empty()
        || !vis.hidden_origin.is_empty()
        || !vis.hidden_joints.is_empty()
        || !vis.hidden_joint_origins.is_empty()
        || !vis.hidden_weld_symbols.is_empty()
        || !vis.hidden_routes.is_empty();
    let key = crate::keymap::display_for(app, "browser.show_all").unwrap_or_default();
    // Even if the last item has been shown by hand, Show All still ends the swap.
    act("ui.showAll", "Show All", "eye").key(&key).on(anything_hidden || vis.swapped)
}

/// The empty-space menus' Exit Isolation: the same Unisolate as the toggled Isolate entry on the
/// item menus (#8120).
fn exit_isolation_item(app: &SolveApp) -> Item {
    let key = crate::keymap::display_for(app, "browser.unisolate").unwrap_or_default();
    act("ui.unisolate", "Exit Isolation", "eye").key(&key).on(parts_hidden(app) || isolating(app))
}

/// The placements the viewport's selection stands for: the placements selected, and the placement
/// a click on each selected body, face, edge or vertex picks ([`crate::dialogs::occurrence_path_of_body`]).
/// Bodies of the design itself have none.
fn viewport_selected_paths(app: &SolveApp, placements: &mut crate::dialogs::PlacementPaths) -> Vec<Vec<u64>> {
    let mut paths = sel_occurrence_paths(app);
    for s in &app.session.selection {
        let body = match s {
            Sel::Body { name } => name,
            Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => body,
            _ => continue,
        };
        if let Some(path) = placements.occurrence_path_of_body(body)
            && !paths.contains(&path)
        {
            paths.push(path);
        }
    }
    paths
}

/// Enable or Disable for the placements at `paths`: Enable when every one of them is turned off,
/// else Disable. None without a placement (a body of the design itself can't be turned off).
pub(crate) fn enable_item(app: &SolveApp, paths: &[Vec<u64>]) -> Option<Item> {
    if paths.is_empty() {
        return None;
    }
    let all_off = paths.iter().all(|p| app.session.occurrence_disabled(p));
    let label = if all_off { "Enable" } else { "Disable" };
    Some(cmd(app, "occurrence.enable", label).with(json!({ "paths": paths, "enabled": all_off })))
}

pub(crate) fn body_feature(app: &SolveApp, body: &str) -> Option<u64> {
    crate::open_meshing::session_world(&app.session).body(body).map(|b| b.feature)
}

/// Remove Tube ("Remove N Tubes") when every one of `bodies` is a member of one Frame Member; off
/// while any of them is locked (`frame.remove_member` doesn't look at locks).
fn remove_tube_item(app: &SolveApp, bodies: &[String]) -> Option<Item> {
    if bodies.len() > solidcraft_engine::doc::frame::MAX_MEMBERS {
        return None;
    }
    let id = body_feature(app, bodies.first()?)?;
    let f = app.session.doc.feature(id)?;
    let st = app.session.model.state_before(id);
    // ponytail: the feature's member ids are listed again for each body, each frame the menu is
    // open; list them once if a large selection of members makes the menu slow.
    let members = bodies
        .iter()
        .map(|b| {
            let line = solidcraft_engine::doc::frame::member_of_body(&app.session.doc, &st, f, b).ok()??;
            (body_feature(app, b)? == id).then(|| json!({ "feature": id, "line": line }))
        })
        .collect::<Option<Vec<_>>>()?;
    let label = crate::dialogs_frame::remove_tubes_label(members.len());
    let locked = bodies.iter().any(|b| app.session.visibility.locked_bodies.contains(b));
    Some(cmd(app, "frame.remove_member", &label).with(json!({ "members": members })).on(!locked))
}

/// Bodies in a component and its subcomponents.
pub fn component_bodies(app: &SolveApp, id: u64) -> Vec<String> {
    let doc = &app.session.doc;
    app.session.model.state().bodies.iter().filter(|b| doc.component_within(doc.model_body_component(b), id)).map(|b| b.name.clone()).collect()
}

/// An Isolate is in effect: one ran since the last Unisolate or Show All. Not kept in a saved
/// design, so a reopened one offers Isolate again (the empty-space Unisolate still shows all).
fn isolating(app: &SolveApp) -> bool {
    app.session.visibility.before_isolate.is_some()
}

/// The one Exit Isolation entry every menu shares: it puts back what the Isolates hid (#8120), and
/// shows `browser.unisolate`'s key (#3504).
fn unisolate_item(app: &SolveApp) -> Item {
    act("ui.unisolate", "Exit Isolation", "body").key(&crate::keymap::display_for(app, "browser.unisolate").unwrap_or_default())
}

/// `browser.isolate`'s key, for the menus' Isolate entries (#3504).
fn isolate_key(app: &SolveApp) -> String {
    crate::keymap::display_for(app, "browser.isolate").unwrap_or_default()
}

/// Isolate, as before: while isolating it narrows what stays on screen. [`items`] adds Exit Isolation
/// beside it (#8120).
pub fn isolate_bodies_item(app: &SolveApp, bodies: &[String]) -> Item {
    act("ui.isolate", "Isolate", "body").with(json!({ "bodies": bodies })).key(&isolate_key(app)).on(!bodies.is_empty())
}

/// Isolate this placement. [`items`] adds Exit Isolation beside it (#8120).
pub fn isolate_occurrence_item(app: &SolveApp, path: &[u64]) -> Item {
    act("ui.isolateOccurrence", "Isolate", "body").with(json!({ "path": path })).key(&isolate_key(app))
}

/// While an Isolate is in effect, Exit Isolation follows the menu's Isolate entry (#8120), unless
/// the menu offers it already, as the empty-space menu does. On what is already all that is on
/// screen Isolate would change nothing, so Exit Isolation takes its place there.
fn add_unisolate(app: &SolveApp, v: &mut Vec<Item>) {
    if !isolating(app) || v.iter().any(|item| item.id == "ui.unisolate") {
        return;
    }
    if let Some(at) = v.iter().position(|item| item.id == "ui.isolate" || item.id == "ui.isolateOccurrence") {
        if isolates_nothing(app, &v[at]) {
            v[at] = unisolate_item(app);
        } else {
            v.insert(at + 1, unisolate_item(app));
        }
    }
}

/// The exact placed bodies a Browser row would keep for isolation.
fn isolation_bodies(app: &SolveApp, item: &Item) -> Vec<String> {
    let params = item.params.as_ref();
    match item.id.as_str() {
        "ui.isolate" => params
            .and_then(|p| p.get("bodies"))
            .and_then(Value::as_array)
            .map(|names| names.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default(),
        "ui.isolateOccurrence" => {
            if let Some(paths) = params.and_then(|p| p.get("paths")).and_then(Value::as_array) {
                let mut bodies = Vec::new();
                for entry in paths {
                    let Some(ids) = entry.as_array() else { continue };
                    let path: Vec<u64> = ids.iter().filter_map(Value::as_u64).collect();
                    bodies.extend(app.session.occurrence_bodies(&path, true).unwrap_or_default());
                }
                bodies
            } else {
                let path: Vec<u64> = params
                    .and_then(|p| p.get("path"))
                    .and_then(Value::as_array)
                    .map(|ids| ids.iter().filter_map(Value::as_u64).collect())
                    .unwrap_or_default();
                app.session.occurrence_bodies(&path, true).unwrap_or_default()
            }
        }
        _ => Vec::new(),
    }
}

/// Whether Isolate entry `item` would change nothing: its bodies are exactly the ones shown.
fn isolates_nothing(app: &SolveApp, item: &Item) -> bool {
    let bodies = isolation_bodies(app, item);
    let Ok(world) = app.session.world_state() else { return false };
    let shown: std::collections::BTreeSet<&str> =
        world.bodies.iter().map(|body| body.name.as_str()).filter(|name| app.session.body_visible(name)).collect();
    !bodies.is_empty() && shown == bodies.iter().map(String::as_str).collect()
}

/// Returns an isolation menu item for a component. While an Isolate is in effect, the menu adds
/// Exit Isolation after it.
///
/// A part with no bodies yet (a new component, or one of sketches and surfaces only) is isolated
/// as its placement, so it can be built in with the rest of the assembly out of the way (#31979).
/// The root has no placement, and nothing to hide beside itself.
pub fn isolate_component_item(app: &SolveApp, id: u64, bodies: &[String]) -> Option<Item> {
    if id == 0 {
        return None;
    }
    if !bodies.is_empty() {
        return Some(isolate_bodies_item(app, bodies));
    }
    // The component's first placement stands in for it, as it does for its parents on the way up.
    let doc = &app.session.doc;
    let mut path = Vec::new();
    let mut at = doc.occurrence_of(id);
    for _ in 0..64 {
        let Some(occurrence) = at else { break };
        path.insert(0, occurrence.id);
        if occurrence.parent == 0 {
            break;
        }
        at = doc.occurrence_of(occurrence.parent);
    }
    (!path.is_empty() && app.session.occurrence_placement(&path).is_ok()).then(|| isolate_occurrence_item(app, &path))
}

/// The eight radial commands, clockwise from the top.
pub fn radial_items(app: &SolveApp) -> Vec<Item> {
    app.preferences.radial_tools.tools(app.session.active_sketch.is_some()).iter().filter_map(|id| crate::radial_context::item(app, id)).collect()
}

/// The rows of a menu as it is shown (under the ring for the viewport): [`items`], with the less
/// common rows of a face, an edge or a body in submenus.
pub(crate) fn shown(app: &SolveApp, target: &Target) -> Vec<Item> {
    let rows = items(app, target);
    if has_submenus(app, target) { submenus::arrange(rows) } else { rows }
}

/// Whether `target` is a face, an edge or a body whose menu [`submenus`] arranges.
fn has_submenus(app: &SolveApp, target: &Target) -> bool {
    match target {
        // The Render workspace's body menu is a few rows already.
        Target::Body { .. } => !crate::render_workspace::active(app),
        Target::Viewport => {
            !crate::drawing_workspace::active(app)
                && app.session.active_sketch.is_none()
                && (app.session.all_bodies_selected()
                    || app.session.selection.iter().any(|s| matches!(s, Sel::Face { .. } | Sel::Edge { .. } | Sel::Body { .. })))
        }
        _ => false,
    }
}

/// Every row a menu offers, in one list; [`shown`] puts some of them in submenus.
pub fn items(app: &SolveApp, target: &Target) -> Vec<Item> {
    let mut v = match target {
        Target::Viewport => viewport_items(app),
        Target::Annotation { id } => vec![
            act("ui.editAnnotation", tr!("ui.model_gdt.edit"), "edit").with(json!({ "annotation": id })),
            Item::sep(),
            act("ui.deleteAnnotation", "Delete", "delete").key("Del").with(json!({ "annotation": id })),
        ],
        Target::AnnotationPlane { id } => vec![
            act("ui.annotateOnPlane", "Annotate", "drawing_gdt").with(json!({ "plane": id })),
            Item::sep(),
            act("ui.deleteAnnotationPlane", "Delete", "delete").with(json!({ "plane": id })),
        ],
        Target::PlaneDimension { plane, id } => {
            vec![act("ui.deletePlaneDimension", "Delete", "delete").key("Del").with(json!({ "plane": plane, "dimension": id }))]
        }
        Target::Note { id } => vec![
            act("ui.editNote", "Edit Note", "edit").with(json!({ "note": id })),
            act("ui.hideNote", "Hide", "eye").with(json!({ "note": id })),
            Item::sep(),
            act("ui.deleteNote", "Delete", "delete").key("Del").with(json!({ "note": id })),
        ],
        Target::Body { name } if crate::render_workspace::active(app) => vec![
            cmd(app, "select.set", "Select").with(json!({"items":[Sel::Body {name:name.clone()}]})),
            cmd(app, "select.same_look", "Select Same Look").with(json!({"body":name})),
            Item::sep(),
            isolate_bodies_item(app, std::slice::from_ref(name)),
            act(if app.session.visibility.hidden_bodies.contains(name) { "ui.show" } else { "ui.hide" }, "Show/Hide", "eye")
                .with(json!({"bodies":[name]})),
        ],
        Target::Body { name } => {
            let mut v = body_items(app, std::slice::from_ref(name), true);
            // Commands that work on several bodies keep the selection when opened on one of its
            // rows. A row outside the selection still targets only that body.
            let selected = sel_bodies(app);
            if selected.len() > 1 && selected.contains(name) {
                let all_hidden = selected.iter().all(|b| app.session.visibility.hidden_bodies.contains(b));
                let all_edgeless = all_edgeless(app, &selected);
                let all_locked = selected.iter().all(|b| app.session.visibility.locked_bodies.contains(b));
                for item in &mut v {
                    match item.id.as_str() {
                        "ui.moveBodies" => {
                            item.enabled = !selected.iter().any(|b| app.session.visibility.locked_bodies.contains(b));
                            item.params = Some(json!({ "bodies": selected }));
                        }
                        "component.from_bodies"
                        | "ui.material"
                        | "ui.properties"
                        | "ui.export"
                        | "ui.saveMesh"
                        | "ui.sendToSlicer"
                        | "ui.isolate" => {
                            item.params = Some(json!({ "bodies": selected }));
                        }
                        "ui.lock" => {
                            item.label = if all_locked { "Unlock" } else { "Lock" }.into();
                            item.params = Some(json!({ "bodies": selected }));
                        }
                        "ui.hide" | "ui.show" => {
                            item.id = if all_hidden { "ui.show" } else { "ui.hide" }.into();
                            item.params = Some(json!({ "bodies": selected }));
                        }
                        "body.edge_lines" => {
                            item.label = if all_edgeless { "Show Edge Lines" } else { "Hide Edge Lines" }.into();
                            item.params = Some(json!({ "bodies": selected, "show": all_edgeless }));
                        }
                        _ => {}
                    }
                }
                // Remove takes every selected body that is not locked, as Delete leaves the locked
                // ones (#29449).
                let unlocked: Vec<&String> = selected.iter().filter(|b| !app.session.visibility.locked_bodies.contains(*b)).collect();
                if let Some(item) = v.iter_mut().find(|i| i.id == "solid.remove") {
                    item.enabled = !unlocked.is_empty();
                    item.params = Some(json!({ "bodies": unlocked }));
                }
                // Remove N Tubes, when the selection is all members of this Frame Member.
                // With a locked one among them, the row keeps Remove Tube for its own tube.
                if let Some(item) = v.iter_mut().find(|i| i.id == "frame.remove_member")
                    && let Some(all) = remove_tube_item(app, &selected).filter(|all| all.enabled)
                {
                    item.label = all.label;
                    item.params = all.params;
                }
            }
            if selected.contains(name) {
                delete_selected(app, &mut v);
            }
            v
        }
        Target::Sketch { id } => sketch_items(app, *id, false),
        Target::Feature { id } => feature_items(app, *id),
        Target::Plane { id } => plane_items(app, *id),
        Target::OriginPlane { name } => origin_plane_items(app, name),
        Target::OriginAxis { name } => origin_axis_items(app, name),
        Target::OriginPoint { name } => origin_point_items(app, name),
        Target::Component { id } => component_items(app, *id, None),
        Target::Occurrence { path } => occurrence_items(app, path),
        Target::Group { id, scope } => crate::browser::group_items(app, *id, scope),
        Target::Folder { component, folder, scope } => crate::browser::folder_items(app, *component, folder, scope),
        Target::Canvas { id } => crate::browser::canvas_items(app, *id),
        Target::PointCloud { id } => crate::browser::point_cloud_items(app, *id),
        Target::SketchLink { sketch, link } => sketch_link_items(app, *sketch, link),
        Target::SketchGroup { sketch, group } => sketch_group_row_items(app, *sketch, group),
        Target::Origin => crate::browser::origin_items(app),
        Target::NamedViews => vec![act("ui.newView", "New Named View", "perspective")],
        Target::ViewGizmo => view_gizmo_items(app),
        Target::Section { plane } => crate::browser::section_items(app, *plane),
        Target::Analysis => crate::browser::analysis_items(app),
        Target::Weld { id } => crate::browser::weld_items(app, *id),
        Target::WeldSymbol { id } => crate::browser::weld_symbol_items(app, *id),
        Target::SavedSection { name } => crate::browser::saved_section_items(app, name),
        Target::FrameTubes => crate::dialogs_frame::menu_items(app),
        Target::JointPart { body } => joint_part_items(app, body.as_deref()),
        Target::LoftOutline => crate::loft_handles::menu_items(app),
        Target::TsplineCage => crate::tspline_edit::menu_items(app),
        Target::TsplineRimMark => crate::tspline_rim::menu_items(app),
        Target::Joint { id } => joint_items(app, *id),
        Target::JointOrigin { name } => joint_origin_items(app, name),
        Target::Link { index } => link_items(app, *index),
        Target::ToolbarCommand { id } => crate::toolbar_custom::command_items(app, id),
        Target::Toolbar => crate::toolbar_custom::toolbar_items(app),
        Target::WorkspaceOptions => crate::workspace::options_items(app),
        Target::AppBar { id } => crate::app_bar_custom::items(app, id.as_deref()),
        Target::Quick => crate::quick_menu::items(app),
        Target::HistoryControls => crate::timeline::transport_items(app),
        Target::Timeline2dOptions => crate::timeline_2d::option_items(app),
        Target::PartsLibrarySort => crate::parts_library::sort_items(app),
        Target::HistoryFolder => crate::timeline::history_folder_items(app),
        Target::Timeline { feature } => crate::timeline::feature_items(app, *feature),
        Target::Workspace => {
            let rendering = crate::render_workspace::active(app);
            let drawing = crate::drawing_workspace::active(app) || crate::workspace::sheet_scope(app);
            // Design, then Drawing (the owner's order), then Render: the workspaces there are. Ones still
            // to come aren't listed.
            let plugin = crate::plugin_workspaces::active_id(app).is_some();
            let mut items = vec![
                act("ui.workspace.design", "Design", "ws_design").with(json!({"workspace":"design"})).key(if rendering || drawing || plugin {
                    ""
                } else {
                    "current"
                }),
                act("ui.workspace.drawing", "Drawing", "ws_drawing")
                    .with(json!({"workspace":"drawing"}))
                    .key(if drawing { "current" } else { "" })
                    .on(if app.preferences.workspace_follows_view {
                        crate::workspace::switcher_available(app)
                    } else {
                        app.session.active_sketch.is_none() && app.tool.is_none() && app.dialog.is_none() && !app.file_load.busy()
                    }),
                act("ui.workspace.render", "Render", "ws_render").with(json!({"workspace":"render"})).key(if rendering { "current" } else { "" }).on(
                    if app.preferences.workspace_follows_view {
                        crate::workspace::switcher_available(app)
                    } else {
                        crate::render_workspace::entry_open(app)
                    },
                ),
            ];
            items.extend(crate::plugin_workspaces::switcher_items(app));
            items
        }
        Target::Units => crate::prefs::UNITS
            .iter()
            .map(|u| {
                let mut item = checked_choice(app, cmd(app, "document.units", u).with(json!({ "units": u })), &Value::Null);
                if item.checked == Some(true) {
                    item.shortcut.clear();
                }
                item
            })
            .collect(),
        Target::Navigation => crate::prefs::NAV_PRESETS
            .iter()
            .map(|preset| {
                let item = act("ui.navPreset", preset.translated_label(), "").with(json!({ "preset": preset.id }));
                if app.preferences.navigation.nav == preset.id { item.key("current") } else { item }
            })
            .collect(),
        Target::NamedView { name } => crate::browser::view_items(app, name),
        Target::NamedSelection { name } => crate::browser::named_selection_items(app, name),
        Target::ExplodedViews => crate::browser::exploded_views_items(app),
        Target::ExplodedView { id } => crate::browser::exploded_view_items(app, *id),
        Target::InsertDesign => insert_design_items(app),
        Target::ReplaceSketchFile { sketch, path, sketches } => sketches
            .iter()
            .map(|(from, name)| cmd(app, "sketch.replace", name).with(json!({ "sketch": sketch, "from": from, "file": path })))
            .collect(),
        Target::EditSketch => {
            let items: Vec<Item> = app
                .session
                .doc
                .features
                .iter()
                .filter(|f| matches!(f.kind, FeatureKind::Sketch { .. }))
                .map(|f| act("ui.editSketch", &f.name, "sketch").with(json!({"sketch": f.id})))
                .collect();
            if items.is_empty() { vec![act("ui.editSketch", tr!(app, "ui.edit_sketch_empty"), "sketch").on(false)] } else { items }
        }
        Target::MoveToFolder => {
            crate::timeline_folders::destinations(app, &crate::timeline::selected_feature_ids(app), &app.tree.picked_timeline_groups)
        }
        Target::JointLimits => crate::dialogs_assembly::limit_choices(app)
            .into_iter()
            .map(|(id, name)| act(&format!("ui.editJointLimits:{id}"), &name, "joint"))
            .collect(),
        Target::RestoreView => crate::browser::STANDARD_VIEWS
            .iter()
            .map(|(label, _)| act("ui.restoreView", label, "home").with(json!({"view": label})))
            .chain(app.session.doc.named_views.iter().map(|v| act("ui.restoreView", &v.name, "camera").with(json!({"view": v.name, "saved": true}))))
            .collect(),
        Target::SetViewOrientation => vec![set_as_item(app), act("view.frame", tr!(app, "ui.reset"), "home").with(json!({"reset": true}))],
        Target::VisualStyle => {
            let menu = crate::navigation_slots::style_menu(app.ui.visual_style);
            let option = |row: crate::navigation_slots::StyleChoice| {
                let mut item = cmd(app, "view.visual_style", app.tr_by_id(row.label)).with(json!({"style":row.style}));
                item.shortcut.clear();
                item.icon = row.icon.into();
                item.checked = Some(row.checked);
                item.radio = true;
                item
            };
            let mut rows = Vec::from(menu.modes.map(option));
            if let Some((hidden, tangents)) = menu.edges {
                let mut toggle = option(hidden);
                toggle.radio = false;
                rows.push(Item::sep());
                rows.push(toggle);
                let icon = crate::navigation_slots::chosen_icon(&tangents);
                let mut group = group(tr!(app, "navbar.style.tangents"), icon, tangents.map(option).into());
                if let Some(active) = group.children.iter().find(|row| row.checked == Some(true)) {
                    group.shortcut.clone_from(&active.label);
                }
                rows.push(group);
            }
            let on = app.ui.use_body_styles;
            rows.push(Item::sep());
            rows.push(checked_choice(app, cmd(app, "view.body_styles", tr!(app, "ui.use_body_styles")).with(json!({"enabled": !on})), &json!(on)));
            rows
        }
        Target::DragScope => solidcraft_engine::schema::drag_scope::DragScope::ALL
            .into_iter()
            .map(|scope| {
                let current = json!(app.ui.drag_scope.name());
                let label = app.tr_by_id(crate::drag_scope::label_id(scope));
                let mut item = choice(app, crate::drag_scope::COMMAND, label, json!({"scope": scope.name()}), &current);
                item.icon = crate::drag_scope::icon(scope).into();
                item
            })
            .collect(),
        Target::SelectionMode => {
            let mut v: Vec<Item> = crate::navigation_slots::selection_mode_icons()
                .map(|(mode, icon)| {
                    let label = app.tr_by_id(crate::selection_mode::label_id(mode));
                    let mut item = choice(app, "select.mode", label, json!({"mode": mode}), &json!(app.ui.pick_mode));
                    item.icon = icon.into();
                    item
                })
                .collect();
            // What a plain click on a face also does: show the dimensions that made it (#6642).
            v.push(Item::sep());
            let on = app.preferences.dimensions_on_face_click;
            let label = app.tr_by_id("select.dimensions_on_click");
            let item = cmd(app, "select.dimensions_on_click", label).with(json!({ "on": !on }));
            v.push(checked_choice(app, item, &json!(on)));
            v
        }
        Target::ViewTool => {
            let latched = match app.viewport.nav {
                Some(crate::viewport::NavMode::Orbit) => "orbit",
                Some(crate::viewport::NavMode::Pan) => "pan",
                Some(crate::viewport::NavMode::Zoom) => "zoom",
                None => "",
            };
            [("orbit", "Orbit"), ("pan", "Pan"), ("zoom", "Zoom")]
                .into_iter()
                .map(|(tool, label)| {
                    let mut item = choice(app, "view.tool", label, json!({"tool": tool}), &json!(latched));
                    // Picking the latched tool again releases it, as its navigation-bar button does.
                    if item.checked == Some(true) {
                        item.params = Some(json!({"tool": "none"}));
                    }
                    item.icon = tool.into();
                    item
                })
                .collect()
        }
        Target::SelectionFilter => {
            let mode = app.pick_mode();
            [("face", "Faces"), ("body", "Bodies"), ("component", "Components")]
                .into_iter()
                .map(|(filter, label)| choice(app, "select.filter", label, json!({"mode": filter}), &json!(mode)))
                .collect()
        }
        Target::ViewToSheet { copy } => match crate::drawing_sheet_page::selected_drawing_view(app) {
            Some(view) => to_sheet_rows(app, view, *copy),
            None => Vec::new(),
        },
    };
    if !crate::render_workspace::active(app) {
        v.extend(crate::browser::folded_folder_items(app, target));
    }
    if crate::render_workspace::active(app) {
        let (bodies, selection) = match target {
            Target::Component { id } => {
                let bodies = component_bodies(app, *id);
                let selection: Vec<Sel> = bodies.iter().map(|name| Sel::Body { name: name.clone() }).collect();
                (bodies, selection)
            }
            Target::Occurrence { path } => {
                (app.session.occurrence_bodies(path, true).unwrap_or_default(), vec![Sel::Occurrence { path: path.clone() }])
            }
            _ => (Vec::new(), Vec::new()),
        };
        if let Some(body) = bodies.first() {
            v.insert(0, cmd(app, "select.set", "Select").with(json!({"items":selection})));
            v.insert(
                1,
                cmd(app, "select.same_look", "Select Same Look")
                    .with(json!({"body":body}))
                    .on(crate::render_workspace::scene::same_look(app, &bodies)),
            );
        }
    }
    if crate::render_workspace::active(app)
        && let Target::Body { name } = target
    {
        v.push(crate::render_workspace::assign::menu(app, name));
    }
    // A selected body stays a single body here even when Isolate would expand it
    // to the whole placement. A Browser row outside the selection stands alone.
    if matches!(target, Target::Viewport | Target::Body { .. } | Target::Component { .. } | Target::Occurrence { .. })
        && let Some(at) = v.iter().position(|item| matches!(item.id.as_str(), "ui.isolate" | "ui.isolateOccurrence"))
    {
        let bodies = match target {
            Target::Viewport if app.session.all_bodies_selected() => sel_bodies(app),
            Target::Viewport => selected_viewport_bodies(app),
            Target::Body { name } if app.session.selection.iter().any(|s| matches!(s, Sel::Body { name: picked } if name == picked)) => {
                selected_viewport_bodies(app)
            }
            Target::Occurrence { path } if app.session.selection.iter().any(|s| matches!(s, Sel::Occurrence { path: picked } if path == picked)) => {
                selected_viewport_bodies(app)
            }
            _ => isolation_bodies(app, &v[at]),
        };
        if !bodies.is_empty() {
            let row = cmd(app, "tab.view.preview_selection", "Preview Selection").with(json!({ "bodies": bodies }));
            // Never a row of the first list: beside Isolate in Inspect, or in a component's own flyout.
            if has_submenus(app, target) {
                let enable = v.get(at + 1).is_some_and(|item| item.id == "occurrence.enable");
                v.insert(at + 1 + usize::from(enable), row);
            } else if let Some(own) = v.iter_mut().find(|item| matches!(item.id.as_str(), "ui.group.component" | "ui.group.design")) {
                own.enabled |= row.enabled;
                own.children.push(row);
            } else {
                v.push(Item::submenu("ui.menu.inspect", tr!(app, "ui.inspect"), "measure", vec![row]));
            }
        }
    }
    add_unisolate(app, &mut v);
    // Several items of the folder selected: they can be grouped.
    if let Some(p) = crate::browser::selection_group(app, target) {
        v.push(Item::sep());
        v.push(act("ui.groupSelected", "Group Selected", "folder").with(p));
    }
    // Anything of the model selected: it can be kept as a named selection (#18716).
    if crate::browser::selection_savable(app, target) {
        v.push(Item::sep());
        v.push(cmd(app, "named_selection.save", solidcraft_ui_text::tr("cmd.named_selection_save")).with(json!({})));
    }
    each_item(&mut v, &mut |item: &mut Item| {
        if item.id != "ui.appearance" {
            return;
        }
        // A selected browser body keeps the selection for the editor and its quick choices.
        // A row outside the selection still targets only the body that was right-clicked.
        if let Target::Body { name } = target {
            let bodies = sel_bodies(app);
            if bodies.contains(name) {
                item.params = Some(json!({"bodies": bodies}));
            }
        }
        let original = item.clone();
        let params = item.params.clone().unwrap_or_else(|| {
            let faces: Vec<_> = app
                .session
                .selection
                .iter()
                .filter_map(|s| match s {
                    Sel::Face { body, point, .. } => Some(json!({"body":body,"point":[point.x, point.y, point.z]})),
                    _ => None,
                })
                .collect();
            if faces.is_empty() { json!({"bodies": touched_bodies(app)}) } else { json!({"faces":faces}) }
        });
        let targets = if let Some(component) = params.get("component").and_then(Value::as_u64).filter(|id| *id != 0) {
            json!({"components": [component.to_string()]})
        } else {
            params
        };
        item.children.push(original);
        if ["bodies", "components", "faces"].iter().any(|key| targets.get(key).and_then(Value::as_array).is_some_and(|v| !v.is_empty())) {
            for look in crate::dialogs_appearance::builtin() {
                let mut params = targets.clone();
                params["appearance"] = json!(look.name);
                params["color"] = json!(crate::dialogs_appearance::hex(look.color));
                params["opacity"] = json!(look.opacity);
                // The A key opens the editor, so only the editor's row shows it.
                let mut child = cmd(app, "appearance.assign", &look.name).key("").with(params);
                child.swatch = Some(look.color);
                item.children.push(child);
            }
            item.children.push(Item::sep());
            item.children.push(cmd(app, "appearance.assign", "Remove override").key("").with(targets));
        }
    });
    // Renders draw bodies as their appearances say.
    if crate::render_workspace::active(app) {
        v.retain(|item| !matches!(item.id.as_str(), "ui.opacity" | "body.visual_style"));
    }
    // Render's Fit frames the whole scene whatever is selected, so its component and
    // occurrence menus do not offer Zoom to Selection.
    if crate::render_workspace::active(app) {
        v.retain(|item| item.id != "ui.zoomTo");
    }
    v.extend(plugin_rows(app, target));
    v
}

/// The id of a plugin entry's row: this, then its `plugin_id.entry`.
const PLUGIN_ROW: &str = "plugin_slot:";
/// The id of the flyout that holds the plugin rows when there are many.
const PLUGIN_FLYOUT: &str = "ui.pluginRows";
/// More plugin rows than this fold into one Plugins flyout, so they never outweigh the menu's own.
const PLUGIN_ROWS_INLINE: usize = 3;

/// The plugin entries with a `context` slot for what `target`'s menu is about: always the menu's
/// last rows, whichever menu it is.
fn plugin_rows(app: &SolveApp, target: &Target) -> Vec<Item> {
    if app.viewport.context_menu.is_some() && app.menu.about.as_ref() != Some(&app.session.selection) {
        return Vec::new();
    }
    let mut rows: Vec<Item> = Vec::new();
    let places = context_places(app, target);
    for place in &places {
        for entry in crate::plugin_slots::items(app, crate::plugin_slots::Slot::Context(*place)) {
            let id = format!("{PLUGIN_ROW}{}", entry.command);
            // An entry can name several places, and a mixed selection is in several at once.
            if !rows.iter().any(|row| row.id == id) {
                rows.push(act(&id, &entry.label, &entry.icon).with(json!({ "places": places })));
            }
        }
    }
    if rows.len() > PLUGIN_ROWS_INLINE {
        let mut flyout = act(PLUGIN_FLYOUT, tr!("ui.plugins"), "prefs_plugins");
        flyout.children = rows;
        rows = vec![flyout];
    }
    if !rows.is_empty() {
        rows.insert(0, Item::sep());
    }
    rows
}

fn is_plugin_row(row: &Item) -> bool {
    row.id == PLUGIN_FLYOUT || row.id.starts_with(PLUGIN_ROW)
}

/// The places a plugin's `context` slot can name that `target`'s menu is about. An entry finds
/// what was clicked with `selection.get`, so a place counts only while the selection names it:
/// Select All on a design with too many bodies to list names none.
fn context_places(app: &SolveApp, target: &Target) -> Vec<ContextPlace> {
    if crate::render_workspace::active(app) || crate::drawing_workspace::active(app) {
        return Vec::new();
    }
    let selection = &app.session.selection;
    let sketch_of = |s: &Sel| match s {
        Sel::ExternalSketchCurve { sketch, .. }
        | Sel::ExternalSketchPoint { sketch, .. }
        | Sel::PlacedSketchPoint { sketch, .. }
        | Sel::Profile { sketch, .. } => Some(*sketch),
        // A point of a 3D sketch's curve is picked as `sketch:point`.
        Sel::SketchPoint { id } => Sel::point_sketch(id).map(|(sketch, _)| sketch),
        Sel::Feature { id } if app.session.doc.feature(*id).is_some_and(|f| matches!(f.kind, FeatureKind::Sketch { .. })) => Some(*id),
        _ => None,
    };
    match target {
        Target::Body { name } if selection.iter().any(|s| matches!(s, Sel::Body { name: selected } if selected == name)) => vec![ContextPlace::Body],
        Target::Sketch { id } | Target::Timeline { feature: id }
            if app.session.active_sketch != Some(*id) && selection.iter().any(|s| sketch_of(s) == Some(*id)) =>
        {
            vec![ContextPlace::Sketch]
        }
        Target::Viewport => {
            let Some(open) = app.session.active_sketch else {
                return distinct_places(selection.iter().map(|s| match s {
                    Sel::Body { .. } => Some(ContextPlace::Body),
                    Sel::Face { .. } => Some(ContextPlace::Face),
                    Sel::Edge { .. } => Some(ContextPlace::Edge),
                    _ => sketch_of(s).map(|_| ContextPlace::Sketch),
                }));
            };
            let world = crate::open_meshing::session_world(&app.session);
            let is_dimension =
                |id: &str| world.sketch(open).is_some_and(|s| s.sketch.constraints.iter().any(|c| c.id == id && c.kind.value().is_some()));
            let places = distinct_places(selection.iter().map(|s| match s {
                Sel::SketchCurve { sketch, .. } if sketch.is_none_or(|id| id == open) => Some(ContextPlace::SketchEntity),
                // A brush stroke of the open sketch is picked as this.
                Sel::ExternalSketchCurve { sketch, .. } if *sketch == open => Some(ContextPlace::SketchEntity),
                Sel::SketchPoint { .. } if sketch_of(s).is_none_or(|sketch| sketch == open) => Some(ContextPlace::SketchEntity),
                Sel::SketchMidpoint { .. } => Some(ContextPlace::SketchEntity),
                Sel::SketchConstraint { id } if is_dimension(id) => Some(ContextPlace::SketchDimension),
                _ => None,
            }));
            // The menu is still the open sketch's when a click inside a closed shape selected its profile.
            if places.is_empty() { vec![ContextPlace::OpenSketch] } else { places }
        }
        _ => Vec::new(),
    }
}

fn distinct_places(places: impl Iterator<Item = Option<ContextPlace>>) -> Vec<ContextPlace> {
    let mut distinct = Vec::new();
    for place in places.flatten() {
        if !distinct.contains(&place) {
            distinct.push(place);
        }
    }
    distinct
}

/// Resolve the picked face's creator, rather than the feature that first made its body.
fn picked_face_feature(app: &SolveApp) -> Option<u64> {
    let (body, index) = app.session.selection.iter().find_map(|s| match s {
        Sel::Face { body, index, .. } => Some((body, *index)),
        _ => None,
    })?;
    let state = crate::open_meshing::session_world(&app.session);
    face_feature(app, state.body(body)?, index)
}

/// The feature that made face `index` of this placed body.
pub(crate) fn face_feature(app: &SolveApp, body: &ModelBody, index: usize) -> Option<u64> {
    face_feature_named(app, body, index, &solidcraft_engine::doc::naming::face_names(body))
}

/// [`face_feature`] with the face names of `body` already in hand.
pub(crate) fn face_feature_named(app: &SolveApp, body: &ModelBody, index: usize, names: &[String]) -> Option<u64> {
    let name = names.get(index)?;
    let id = solidcraft_engine::doc::persistent_name::made_by(name)?;
    let owner = app.session.doc.feature(body.feature)?;
    if matches!(owner.kind, solidcraft_engine::doc::FeatureKind::Import { .. } | solidcraft_engine::doc::FeatureKind::MeshImport { .. })
        && id != owner.id
    {
        return None;
    }
    let doc = &app.session.doc;
    doc.feature(id).filter(|f| f.component == doc.model_body_component(body) || moved_from(doc, body.definition_name(), f.component)).map(|f| f.id)
}

/// Whether a transfer moves `body` out of `component`: its faces keep the names the features
/// there gave them (Create Components from Bodies moves a body, not its features). A transfer
/// that did not run leaves the body in `component`, which the caller accepts anyway.
fn moved_from(doc: &solidcraft_engine::doc::Document, body: &str, component: u64) -> bool {
    doc.features
        .iter()
        .any(|f| matches!(&f.kind, FeatureKind::BodyTransfer { bodies, from, .. } if *from == component && bodies.iter().any(|b| b == body)))
}

/// A feature and its profile sketch, if it has one.
pub(crate) fn feature_and_sketch(app: &SolveApp, f: Option<u64>) -> (Option<u64>, Option<u64>) {
    let feature = f.and_then(|f| app.session.doc.feature(f));
    // An edge flange's profile sketch is its `profile`, not a `sketch` field (#3516).
    let sketch = feature.and_then(|f| crate::timeline::TimelineKind::of(&f.kind).profile_sketch().map(|s| s.0)).or_else(|| {
        feature
            .and_then(|f| serde_json::to_value(&f.kind).ok())
            .and_then(|v| v.get("sketch").and_then(Value::as_u64).or_else(|| v.as_object()?.values().find_map(|x| x.get("sketch")?.as_u64())))
    });
    (f, sketch)
}

/// A browser feature row's menu: the timeline's feature actions, so the browser alone is enough
/// to edit, suppress and roll back. On several selected features an entry acts on them all or
/// cannot be used ([`crate::timeline::MenuRule`]).
fn feature_items(app: &SolveApp, id: u64) -> Vec<Item> {
    let feature = app.session.doc.feature(id);
    let exists = feature.is_some();
    let sketch = feature.and_then(|f| crate::timeline::TimelineKind::of(&f.kind).profile_sketch());
    let suppressed = feature.is_some_and(|f| f.suppressed);
    let targets = crate::timeline::menu_targets(app, id);
    let rule = crate::timeline::menu_rule(app, id);
    let is_construction = feature.is_some_and(|f| f.kind.is_construction());
    let visible = feature.is_some_and(|f| !app.session.visibility.hidden_origin.contains(&f.name));
    // Suppress for every selected feature, in the single entry's place.
    let suppress = match crate::timeline::suppress_selected(app, id).filter(|_| rule.many) {
        Some((label, params)) => act("timeline.suppress", &label, "suppress").with(params),
        None => act("timeline.suppress", if suppressed { "Unsuppress" } else { "Suppress" }, "suppress")
            .with(json!({"feature":id, "suppressed": !suppressed})),
    };
    // Every selected feature is found; `feature` names the row the menu was opened on.
    let find = if rule.many { json!({"feature": id, "features": targets}) } else { json!({"feature": id}) };
    let one = |item: Item| rule.one(item);
    let profile = act("ui.editSketch", "Edit Profile Sketch", "sketch").with(json!({"sketch": sketch.map(|s| s.0)})).on(sketch.is_some());
    let profile = crate::timeline::naming_profile_sketch(app, profile, sketch.map(|s| s.0));
    let values = sketch.is_some() || !crate::feature_dims::inputs(app, id).is_empty();
    let dimensions = act("ui.editDimensions", "Edit Dimensions", "dimension").with(json!({"sketch": sketch.map(|s| s.0), "feature": id})).on(values);
    let mut items = vec![
        one(act("ui.editFeature", "Edit Feature", "edit").with(json!({"feature":id})).on(exists)),
        // Off without a reason for a feature that has no profile sketch: selecting one feature
        // would not turn it on.
        if sketch.is_some() { one(profile) } else { profile },
        if values { one(dimensions) } else { dimensions },
        one(act("ui.rename", "Rename", "rename").key("F2").with(json!({"feature":id})).on(exists)),
    ];
    items.extend(feature.and_then(|f| feature_color_item(app, f, &rule)));
    // The timeline folders, as in the History's feature menu (#7221).
    if exists {
        items.extend(crate::timeline_folders::menu_items(app, &targets, &[]));
    }
    if is_construction {
        items.push(act("ui.originPart", "Show/Hide", "eye").key("V").with(json!({ "keys": [id], "show": !visible })));
    }
    items.extend([
        suppress.on(exists),
        one(act("timeline.roll_to", "Roll Back Here", "rollback").with(json!({"feature":id})).on(exists)),
        act("ui.cut", "Cut", "cut").key(&crate::ui_kit::chord_label("Ctrl+X")).on(exists && crate::edit_clipboard::can_cut(app)),
        act("ui.copy", "Copy", "copy").key(&crate::ui_kit::chord_label("Ctrl+C")).on(exists && crate::edit_clipboard::something_to_copy(app)),
        // The selected features when the row is among them, as Copy and Cut and both History
        // layouts' Delete act on (#5005).
        act("ui.delete", &crate::timeline::delete_label(targets.len()), "delete")
            .key("Del")
            .with(json!({"items": targets.iter().map(|id| json!({"type": "feature", "id": id})).collect::<Vec<_>>()}))
            .on(exists),
        Item::sep(),
        zoom_item(vec![Sel::Feature { id }], exists),
        act("ui.findTimeline", "Find in Timeline", "rollback").with(find).on(exists),
    ]);
    // In-place Fillet <-> Chamfer conversion (#31985) and body transfer links (#26732).
    if let Some(f) = feature.filter(|_| !rule.many) {
        items.extend(crate::timeline::convert_blend_items(&f.kind, id));
        items.extend(crate::timeline::transfer_items(&f.kind, id));
        items.extend(crate::timeline::kept_items(&app.session, id));
    }
    items
}

/// Zoom to Selection in a Browser menu: frames what the row stands for, or the whole selection
/// when the row is one of the selected (#18263).
fn zoom_item(items: Vec<Sel>, enabled: bool) -> Item {
    act("ui.zoomTo", "Zoom to Selection", "fit").with(json!({ "items": items })).on(enabled)
}

/// The canvas menus put Repeat on
/// top, then what fits the selection, our extras after a separator.
/// A Drawing tool's row: its icon and key from the registry, on when the ribbon's button for it
/// opens the tool (the registry's entry for it only reserves its place, and reads as off).
fn tool(app: &SolveApp, id: &str, label: &str, enabled: bool) -> Item {
    let mut item = cmd(app, id, label);
    item.enabled = enabled && crate::drawing_workspace::can_open_options(id);
    item
}

/// The sheet's menu in the Drawing workspace, laid out as a sketch's: what the selection takes
/// (Edit, Delete), the tools, then Undo and Redo.
fn drawing_items(app: &SolveApp) -> Vec<Item> {
    use solidcraft_engine::doc::drawing::view::ViewKind;
    use solidcraft_engine::doc::ids::encode;
    let mut v = Vec::new();
    if app.session.sheet_sketching() {
        v.extend(alignment_items(&app.session.selection));
        if !v.is_empty() {
            v.push(Item::sep());
        }
    }
    let drawing = app.session.drawing("drawing.inspect").ok();
    // An automatic centre mark or line under the right-click is hidden from its view (#34859).
    if let Some(mark) = &app.menu.auto_mark {
        let label = if mark.line { tr!(app, "ui.drawing_auto_mark.hide_line") } else { tr!(app, "ui.drawing_auto_mark.hide_mark") };
        let at = json!({"view": encode(mark.view), "reference": crate::drawing_sheet_page::auto_marks::reference(mark)});
        v.push(act(HIDE_AUTO_MARK, label, "eye").with(at).key("Del"));
        v.push(Item::sep());
    }
    // On a parts list the menu is the list's: Renumber numbers it, and the selection's rows stay out.
    let list = app.menu.parts_list.filter(|_| drawing.is_some());
    if let Some(table) = list {
        v.push(cmd(app, "drawing.parts_list.renumber", "Renumber").with(json!({"table": encode(table)})));
        v.push(Item::sep());
    }
    let chosen = if list.is_some() { Vec::new() } else { crate::drawing_workspace::selected_objects(app) };
    if let ([one], Some(drawing)) = (&chosen[..], drawing) {
        let object = json!({"object": encode(*one)});
        if drawing.view(*one).is_some() {
            v.push(act("ui.drawingEdit", "Edit View", "edit").with(object.clone()));
            v.push(act("ui.drawingRenameView", "Rename", "rename").with(object.clone()));
            v.push(
                tool(app, "drawing.view.projected.planned", "Projected View", drawing.can_project_from(*one).is_ok())
                    .with(json!({"parent": encode(*one)})),
            );
            v.push(
                tool(app, "drawing.view.section.planned", "Section View", drawing.can_section(*one).is_ok()).with(json!({"parent": encode(*one)})),
            );
            // What a section's menu (and its cutting line's) does to the line stands in one submenu.
            let mut cutting_line = Vec::new();
            // It flips as by a double-click on an arrow: one `drawing.view.edit` of the line (#32740).
            if let Some(ViewKind::Section { line, .. }) = drawing.view(*one).map(|view| &view.kind)
                && crate::drawing_workspace::kinds::grips(drawing, *one).is_some()
            {
                let flipped = line.flipped();
                let params = flipped.as_ref().map_or(json!({}), |line| crate::drawing_workspace::section::line_edit(*one, line));
                let mut item = cmd(app, "drawing.view.edit", tr!(app, "ui.drawing_panel.flip_direction")).with(params).on(flipped.is_ok());
                item.icon = "pattern_flip".into();
                cutting_line.push(item);
            }
            // A full section's straight cutting line lines up on the sheet (#33230), one undo step each.
            if let Some(ViewKind::Section { line, .. }) = drawing.view(*one).map(|view| &view.kind)
                && line.points().len() == 2
            {
                for (to, key, icon) in [
                    ("horizontal", "ui.drawing_section.make_horizontal", "c_horizontal"),
                    ("vertical", "ui.drawing_section.make_vertical", "c_vertical"),
                    ("parent_centre", "ui.drawing_section.through_view_centre", "c_midpoint"),
                ] {
                    let mut item = cmd(app, "drawing.view.edit", app.tr_by_id(key)).with(json!({"view": encode(*one), "set": {"line_align": to}}));
                    item.icon = icon.into();
                    cutting_line.push(item);
                }
            }
            if !cutting_line.is_empty() {
                v.push(Item::submenu("ui.menu.cutting_line", tr!(app, "ui.drawing_panel.cutting_line"), "drawing_section_view", cutting_line));
            }
            // A right-click on one of the view's model lines leaves that line's body out of it.
            if let Some((view, shown)) = app.menu.drawing_line.as_ref().filter(|(view, _)| view == one) {
                v.push(
                    act("ui.drawingHideBody", "Hide in This View", "eye")
                        .with(json!({"view": encode(*view), "path": shown.path, "body": shown.body})),
                );
            }
            // The automatic centre marks and lines hidden from the view come back together.
            if drawing.view(*one).and_then(|view| view.centre_marks.as_ref()).is_some_and(|rule| !rule.exclude.is_empty()) {
                v.push(act(SHOW_HIDDEN_AUTO_MARKS, tr!(app, "ui.drawing_auto_mark.show_hidden"), "eye").with(json!({"view": encode(*one)})));
            }
            for (copy, id, label) in [(false, MOVE_TO_SHEET, "Move View to Sheet"), (true, COPY_TO_SHEET, "Copy View to Sheet")] {
                let mut flyout = cmd(app, id, label);
                flyout.children = to_sheet_rows(app, *one, copy);
                v.push(flyout);
            }
        } else if drawing.dimension(*one).is_some() {
            v.push(act("ui.drawingEdit", "Edit Text", "edit").with(object));
        } else if drawing.notes.by_id(*one).is_some() {
            v.push(act("ui.drawingEdit", "Edit Note", "edit").with(object));
        } else if let Some(balloon) = drawing.balloons.by_id(*one) {
            v.push(act("ui.drawingEdit", "Edit Balloon", "edit").with(object));
            if balloon.tip.is_some() {
                let mut item = cmd(app, "drawing.balloon.edit", tr!(app, "ui.drawing_balloon.reset_arrow_tip"))
                    .with(json!({"balloon": encode(*one), "set": {"tip": null}}));
                item.icon = "restore".into();
                v.push(item);
            }
        }
    }
    // Selected centre marks turn to lie along a straight edge picked next, or go back on the
    // sheet's axes (#32487).
    if let Some(drawing) = drawing
        && !chosen.is_empty()
        && chosen.iter().all(|id| drawing.centre_mark(*id).is_some())
    {
        let marks: Vec<String> = chosen.iter().map(|id| encode(*id)).collect();
        v.push(act(ALIGN_MARKS, tr!(app, "ui.drawing_centre_mark_tool.align_to_edge"), "drawing_centre_mark").with(json!({"marks": marks})));
        if chosen.iter().any(|id| drawing.centre_mark(*id).is_some_and(|mark| mark.along.is_some())) {
            let mut item = cmd(app, "drawing.center_mark.align", tr!(app, "ui.drawing_centre_mark_tool.align_to_sheet"))
                .with(json!({"marks": marks, "edge": null}));
            item.icon = "restore".into();
            v.push(item);
        }
    }
    if !chosen.is_empty() {
        v.push(act("ui.delete", "Delete", "delete").key("Del"));
        v.push(Item::sep());
    }
    // Everything under the right-click, for what lies beneath something else (#37120).
    if app.menu.over_geometry {
        v.push(act("ui.selectOther", "Select Other…", "select"));
        v.push(Item::sep());
    }
    if drawing.is_some() {
        for (id, label) in [
            ("drawing.view.base.planned", "Base View"),
            ("drawing.dimension", "Dimension"),
            ("drawing.centre_mark", "Center Mark"),
            ("drawing.centre_line", "Center Line"),
            ("drawing.note", "Note"),
        ] {
            v.push(tool(app, id, label, true));
        }
        v.push(Item::sep());
    }
    // A title block text cell under the right-click takes a picture in place of its text (#19031).
    if let Some((sheet, cell, logo)) = &app.menu.title_cell {
        let at = json!({"sheet": encode(*sheet), "cell": cell});
        v.push(act(TITLE_LOGO, "Logo\u{2026}", "drawing_image").with(at.clone()));
        if *logo {
            v.push(act(TITLE_LOGO_REMOVE, "Remove Logo", "delete").with(at));
        }
        v.push(Item::sep());
    }
    v.push(cmd(app, "edit.undo", "Undo").on(!app.session.undo.is_empty()));
    v.push(cmd(app, "edit.redo", "Redo").on(!app.session.redo.is_empty()));
    v
}

pub(crate) const ALIGN_MARKS: &str = "ui.drawingAlignMarks";
pub(crate) const MOVE_TO_SHEET: &str = "drawing.view.move_to_sheet";
/// The sheet menu's Hide Center Mark (or Line) for an automatic one (#34859).
pub(crate) const HIDE_AUTO_MARK: &str = "ui.drawingHideAutoMark";
/// A view's menu's Show Hidden Center Marks.
pub(crate) const SHOW_HIDDEN_AUTO_MARKS: &str = "ui.drawingShowHiddenAutoMarks";
pub(crate) const TITLE_LOGO: &str = "ui.drawingTitleLogo";
pub(crate) const TITLE_LOGO_REMOVE: &str = "ui.drawingTitleLogoRemove";

/// The title block text cell under screen point `at` on the sheet shown: its sheet, its name and
/// whether it shows a logo.
fn title_cell_under(app: &SolveApp, at: Pos2) -> Option<(u64, String, bool)> {
    use solidcraft_engine::geom::title_block::CellKind;
    let (sheet, point) = crate::drawing_sheet_page::paper_under(app, at)?;
    let drawing = app.session.drawing("drawing.inspect").ok()?;
    let cell = crate::drawing_workspace::title_cell_at(drawing, sheet, point)?;
    Some((sheet, cell.name.clone(), matches!(&cell.kind, CellKind::Text(text) if text.image.is_some())))
}

/// Logo...: the app's file dialog asks for a PNG or JPEG, which cell `p["cell"]` of sheet `p["sheet"]`
/// then shows in place of its text; Remove Logo shows its text again. One undo step each.
pub(crate) fn title_logo(app: &mut SolveApp, remove: bool, p: Value) {
    let set = move |app: &mut SolveApp, file: Option<String>| {
        let params = json!({"cell": p["cell"], "file": file, "sheets": [p["sheet"]]});
        if let Err(error) = app.run("drawing.title_block.logo", params) {
            app.set_status(error, true);
        }
    };
    if remove {
        return set(app, None);
    }
    app.pick_file(tr!("ui.drawing_image_tool.files"), &["png", "jpg", "jpeg"], move |app, file| {
        if file.is_some() {
            set(app, file);
        }
    });
}
pub(crate) const COPY_TO_SHEET: &str = "drawing.view.copy_to_sheet";

/// One row per sheet of the open drawing: a pick moves (or copies) view `view` there. A view lined
/// up with its parent is placed apart when it moves, and a copy takes the views lined up with it
/// along. The sheet a view is on is off for a move.
fn to_sheet_rows(app: &SolveApp, view: u64, copy: bool) -> Vec<Item> {
    use solidcraft_engine::doc::ids::encode;
    let Ok(drawing) = app.session.drawing("drawing.inspect") else { return Vec::new() };
    let Some(on) = drawing.view(view).map(|record| record.sheet) else { return Vec::new() };
    let here = tr!(app, "ui.drawing_view_to_sheet.here").to_string();
    drawing
        .sheets
        .iter()
        .map(|sheet| {
            let (view, to) = (encode(view), encode(sheet.id));
            let name = crate::i18n::tr_sheet_name(&sheet.name);
            let mut row = if copy {
                cmd(app, COPY_TO_SHEET, &name).with(json!({"view": view, "sheet": to, "with_linked": true}))
            } else {
                cmd(app, MOVE_TO_SHEET, &name).with(json!({"view": view, "sheet": to, "break_alignment": true}))
            };
            row.icon = "".into();
            row.off_because((!copy && sheet.id == on).then(|| here.clone()))
        })
        .collect()
}

/// Run a Move or Copy to sheet row, and say on the status line where the view went, which views
/// now lie outside that sheet's drawing area, or why the drawing refused it, in its own words.
pub(crate) fn to_sheet(app: &mut SolveApp, id: &str, p: Value) {
    let out = match app.run(id, p) {
        Ok(out) => out,
        Err(error) => return app.set_status(error, true),
    };
    let sheet = out["sheet"].as_str().and_then(solidcraft_engine::doc::ids::decode);
    let name = app
        .session
        .drawing("drawing.inspect")
        .ok()
        .and_then(|drawing| drawing.sheets.iter().find(|record| Some(record.id) == sheet).map(|record| crate::i18n::tr_sheet_name(&record.name)))
        .unwrap_or_default();
    let outside = out["outside"].as_array().map_or(0, Vec::len);
    let message = if outside > 0 {
        tr!(app, "ui.drawing_view_to_sheet.outside", sheet = &name, count = &outside.to_string())
    } else if id == COPY_TO_SHEET {
        tr!(app, "ui.drawing_view_to_sheet.copied", sheet = &name)
    } else {
        tr!(app, "ui.drawing_view_to_sheet.moved", sheet = &name)
    };
    app.set_status(message, false);
}

/// The sketch whose entries the menu of selected profiles offers: the sketch of the profile under
/// the right-click when it is among them, else the first selected profile's sketch.
fn profile_menu_sketch(app: &SolveApp, sel: &[Sel]) -> Option<u64> {
    let mut sketches = sel.iter().filter_map(|s| if let Sel::Profile { sketch, .. } = s { Some(*sketch) } else { None });
    let first = sketches.next()?;
    let under = app.menu.profile_sketch.filter(|id| *id == first || sketches.any(|s| s == *id));
    Some(under.unwrap_or(first))
}

fn viewport_items(app: &SolveApp) -> Vec<Item> {
    if crate::drawing_workspace::active(app) {
        return drawing_items(app);
    }
    // After Select All the menu is the bodies' menu: the scope is named once, as the menu opens.
    let resolved: Vec<Sel>;
    let sel: &[Sel] = if app.session.all_bodies_selected() {
        resolved = app.session.selected_items().unwrap_or_default();
        &resolved
    } else {
        &app.session.selection
    };
    let has = |f: fn(&Sel) -> bool| sel.iter().any(f);
    let mut v = Vec::new();
    if let Some((id, label)) = &app.last_command {
        let key = crate::keymap::display_for(app, "edit.repeat").unwrap_or_default();
        let command_label = app.tr_command(id, label);
        let text = tr!(app, "ui.repeat_command", command = command_label);
        v.push(act("ui.repeat", &text, "redo").key(&key).on(app.repeat_refusal().is_none()));
        v.push(Item::sep());
    }
    // Everything under the cursor, for what lies beneath something else.
    if app.menu.over_geometry {
        v.push(act("ui.selectOther", "Select Other…", "select").key("Hold click"));
        // A note anchored at the exact point under the right-click (#1631).
        if let Some(at) = app.menu.note_at.filter(|_| app.session.active_sketch.is_none()) {
            v.push(act("ui.addNoteHere", "Add Note Here", "drawing_note").with(json!({ "anchor": at })));
        }
        v.push(Item::sep());
    }
    // A section's cut face: face it, edit its plane, or turn it off (the whole section when it has only
    // that one).
    if let Some(plane) = app.menu.section_plane.filter(|id| app.session.section.iter().any(|c| c.id == *id)) {
        // A name of its own: a flat face still selected has its Look At further down.
        v.push(act("ui.lookAtSection", "Look At Section", "lookat").with(json!({ "section": plane })));
        v.push(act("ui.editSectionView", "Edit Section View", "section").with(json!({ "plane": plane })));
        v.push(act("ui.sectionViewOff", "Turn Off Section View", "section").with(json!({ "plane": plane })));
        v.push(Item::sep());
    }
    let curve_owner = sel.iter().find_map(|s| match s {
        Sel::SketchCurve { sketch: Some(id), .. } | Sel::ExternalSketchCurve { sketch: id, .. } => Some(*id),
        _ => None,
    });
    let sketch = app.menu.ink_sketch.or_else(|| sel_sketch(app)).or(curve_owner);
    if (app.session.active_sketch.is_some() || sketch.is_none()) && crate::brush_3d::has_stroke_selection(app) {
        let direct = sel.iter().all(|s| matches!(s, Sel::ExternalSketchCurve { .. }));
        if direct {
            v.push(act("ui.copy", "Copy", "copy").key(&crate::ui_kit::chord_label("Ctrl+C")));
        }
        v.extend(stroke_edit_items(app));
        if let Some(sketch) = sketch {
            v.push(ink_item(app, sketch));
        }
        if direct {
            v.push(act("ui.delete", "Delete", "delete").key("Del"));
        }
        v.push(Item::sep());
    }
    if app.session.active_sketch.is_some() {
        // A dimension, circle or arc being placed: the one row that is about it, at the top of
        // the sketch's usual menu (#26649, #26227).
        if let Some(diameter) = crate::tools::placing_radial_switch(app) {
            let label =
                if diameter { tr!(app, "ui.dimension_placement.switch_to_radius") } else { tr!(app, "ui.dimension_placement.switch_to_diameter") };
            v.insert(0, act("ui.togglePlacementDiameter", label, "dimension"));
            v.insert(1, Item::sep());
            // The shape being drawn can be dropped here too, as Esc drops it (#38400).
            if let Some(arc) = app.tool.as_ref().and_then(crate::sketch_dims::radial_shape_is_arc) {
                let label = if arc { tr!(app, "ui.sketch_menu.cancel_arc") } else { tr!(app, "ui.sketch_menu.cancel_circle") };
                v.insert(1, act("ui.cancelShape", label, "close").key("Esc"));
            }
        }
        v.extend(sketch_entity_items(app));
        v.push(Item::sep());
        v.push(cmd(app, "sketch.trim", "Trim"));
        v.push(cmd(app, "sketch.offset", "Offset"));
        v.push(Item::sep());
        v.push(act("ui.finishSketch", "Finish Sketch", "finish"));
        v.push(act("ui.cancelSketch", "Cancel Sketch", "sketch_cancel"));
        v.push(Item::sep());
        v.push(cmd(app, "edit.undo", "Undo").on(!app.session.undo.is_empty()));
        v.push(cmd(app, "edit.redo", "Redo").on(!app.session.redo.is_empty()));
        return v;
    }
    // A sketch curve or point in the viewport gets the sketch's own menu, the one its browser row
    // opens, with Edit Sketch among it. Solid geometry in the selection keeps the body menu: a
    // right-click on a face still offers the face's commands. The picker already prefers a sketch
    // curve to the face it lies on (`pick_hits` offers curves before faces). A right-click that
    // resolved to a sketch curve therefore replaces any face in the selection with that curve.
    // The menu then follows the pick.
    let occ_paths = sel_occurrence_paths(app);
    let solid = has(|s| matches!(s, Sel::Face { .. } | Sel::Edge { .. } | Sel::Vertex { .. } | Sel::Body { .. })) || !occ_paths.is_empty();
    // Faces, edges or bodies selected: the others of their kind can be selected instead (#18107).
    if has(|s| matches!(s, Sel::Face { .. } | Sel::Edge { .. } | Sel::Body { .. })) {
        v.push(cmd(app, "select.invert", "Invert Selection"));
        v.push(Item::sep());
    }
    // Leave the camera to app.start so menu picks use Ctrl+8's visible-area centring.
    let normal_to = || cmd(app, "view.normal_to", "Normal to Selection");
    let look_at = |enabled| act("ui.lookAt", "Look At", "lookat").on(enabled);
    if let Some(sketch) = sketch.filter(|_| !solid) {
        let mut items = sketch_items(app, sketch, true);
        // Keep Look At for the entire sketch alongside the zoom-preserving curve action. The curve
        // can be of another sketch than the menu's, where a pick of that one came first.
        if curve_owner.is_some()
            && let Some(index) = items.iter().position(|i| i.id == "ui.lookAt")
        {
            items.insert(index + 1, normal_to());
        }
        v.extend(items);
    } else if has(|s| matches!(s, Sel::Face { .. })) {
        let face = sel.iter().find_map(|s| if let Sel::Face { body, .. } = s { Some(body.clone()) } else { None }).unwrap_or_default();
        let (feature, sketch) = feature_and_sketch(app, picked_face_feature(app));
        let normal = normal_to();
        let can_look_at = normal.enabled;
        if app.preferences.navigation.nav == "solidworks" {
            v.push(normal);
            v.push(Item::sep());
        }
        let planar = |s: &&Sel| matches!(s, Sel::Face { body, index, .. } if crate::dialogs::planar_face(&app.session, body, *index).is_some());
        let one_flat = matches!(sel, [face] if planar(&face));
        // A curved face, or several faces, have no one plane to sketch on, offset or extrude from;
        // Press Pull offsets them.
        if one_flat {
            v.push(cmd(app, "sketch.create", "Create Sketch"));
            v.push(cmd(app, "solid.extrude", "Extrude"));
            v.push(cmd(app, "construct.plane.offset", "Offset Plane"));
        } else {
            v.push(cmd(app, "solid.press_pull", "Press Pull"));
        }
        // A locked body's face is not moved from here, as the body's own Move/Copy is off.
        let locked = sel.iter().any(|s| matches!(s, Sel::Face { body, .. } if app.session.visibility.locked_bodies.contains(body)));
        // The row moves the face itself; the ring's Move/Copy moves its body.
        v.push(cmd(app, "solid.move", "Move/Copy").with(json!({ "face": true })).on(!locked));
        if matches!(sel, [Sel::Face { .. }]) {
            v.push(cmd(app, "solid.transform_face", "Transform Face"));
        }
        // Convert to freeform, asked for: the face's control net opens in Form mode (Edit Face),
        // an analytic face on its exact NURBS form. Never done without this pick.
        if matches!(sel, [Sel::Face { .. }]) {
            v.push(cmd(app, "form.edit_face", "Convert to Freeform").on(app.session.forms_prototype.is_none()));
        }
        v.push(cmd(app, "solid.shell", "Shell"));
        v.push(cmd(app, "solid.dome", "Dome"));
        if crate::joint_handles::selected_occurrence(app).is_some() {
            v.push(cmd(app, "occurrence.move", "Move/Copy"));
        }
        // A fillet's or chamfer's face: its editor opens with the arrow and value box on the edge
        // of the face right-clicked, as a double-click there opens it (#4986), not on the
        // feature's first edge, which can be out of view (#32697). The face under the pointer
        // first: with several of the fillet's faces selected, that is the one right-clicked.
        let at = app.menu.face.iter().chain(sel.iter()).find_map(|s| match s {
            Sel::Face { body, index, point } if feature.is_some() && crate::dialogs::blend_feature(&app.session, body, *index) == feature => {
                Some([point.x, point.y, point.z])
            }
            _ => None,
        });
        let edit = match at {
            Some(at) => json!({ "feature": feature, "at": at }),
            None => json!({ "feature": feature }),
        };
        v.push(act("ui.editFeature", "Edit Feature", "edit").with(edit).on(feature.is_some()));
        let profile = act("ui.editSketch", "Edit Profile Sketch", "sketch").with(json!({ "sketch": sketch })).on(sketch.is_some());
        v.push(crate::timeline::naming_profile_sketch(app, profile, sketch));
        let values = sketch.is_some() || feature.is_some_and(|f| !crate::feature_dims::inputs(app, f).is_empty());
        v.push(act("ui.editDimensions", "Edit Dimensions", "dimension").with(json!({ "sketch": sketch, "feature": feature })).on(values));
        v.push(look_at(can_look_at));
        let marked = matches!(sel, [Sel::Face { body, index, .. }] if crate::print_face_ui::is_print_face(app, body, *index));
        v.push(cmd(app, "body.print_face", if marked { "Clear Print Face" } else { "Print Face" }).on(one_flat));
        // The face right-clicked (else the last planar one selected) starts a section on its
        // plane, or its plane joins the one on show.
        let same_face =
            |a: &Sel, b: &Sel| matches!((a, b), (Sel::Face { body, index, .. }, Sel::Face { body: b2, index: i2, .. }) if body == b2 && index == i2);
        let under = app.menu.face.as_ref().filter(|f| sel.iter().any(|s| same_face(s, f)));
        if let Some(face) = under.map_or_else(|| sel.iter().rev().find(planar), |f| Some(f).filter(planar)) {
            v.push(act("ui.sectionView", "Section View", "section").with(json!({ "face": face })));
        }
        v.push(Item::sep());
        v.push(act("ui.appearance", "Appearance", "appearance").key(&key_of(app, "appearance.assign")));
        // The bodies of everything selected, as Show/Hide and Opacity take them.
        let touched = touched_bodies(app);
        v.push(act("ui.properties", "Properties", "mass_properties").with(json!({ "bodies": touched })));
        v.push(act("ui.saveMesh", "Save As Mesh", "export").with(json!({ "bodies": touched })));
        if let [Sel::Face { body, point, .. }] = sel
            && one_flat
            && crate::open_meshing::session_world(&app.session).body(body).is_some_and(|b| !b.body.is_mesh() && !b.is_surface())
        {
            v.push(act("ui.exportFaceDxf", "Export Face as DXF…", "export").with(json!({ "body": body, "point": point })));
        }
        v.push(Item::sep());
        v.push(act("ui.delete", "Delete", "delete").key("Del"));
        // A right-click on a tube selects a face: Remove Tube for the faces' members.
        let mut bodies: Vec<String> = Vec::new();
        for s in sel {
            if let Sel::Face { body, .. } = s
                && !bodies.contains(body)
            {
                bodies.push(body.clone());
            }
        }
        v.extend(remove_tube_item(app, &bodies));
        v.extend(viewport_visibility_items(app));
        crate::opacity_menu::add(app, &mut v, &crate::opacity_menu::Targets::bodies(bodies));
        v.push(Item::sep());
        v.push(act("ui.findBrowser", "Find in Browser", "list").with(json!({ "body": face })));
        v.push(act("ui.findTimeline", "Find in Timeline", "rollback").with(json!({ "feature": feature, "body": face })).on(feature.is_some()));
        v.extend(open_body_design_items(app, &touched));
        v.push(Item::sep());
        if one_flat {
            v.push(cmd(app, "solid.press_pull", "Press Pull"));
        }
        v.push(cmd(app, "select.boundary", "Select Boundary"));
        let on_mesh = |s: &Sel| matches!(s, Sel::Face { body, .. } if crate::open_meshing::session_world(&app.session).body(body).is_some_and(|b| b.body.is_mesh()));
        v.push(cmd(app, "select.same_surface", "Select Same Surface Type").on(!sel.iter().any(on_mesh)));
        v.push(cmd(app, "select.tangent_faces", "Select Tangent Faces"));
        v.push(cmd(app, "select.region", "Select Region"));
        v.push(cmd(app, "inspect.measure", "Measure"));
        // What cannot act on these faces is left out; Repeat stays, greyed (#28162).
        v.retain(|i| i.enabled || i.is_sep() || i.id == "ui.repeat");
    } else if has(|s| matches!(s, Sel::Edge { .. })) {
        let body = sel.iter().find_map(|s| if let Sel::Edge { body, .. } = s { Some(body.clone()) } else { None }).unwrap_or_default();
        let normal = normal_to();
        v.push(if app.preferences.navigation.nav == "solidworks" { normal } else { look_at(normal.enabled) });
        v.push(cmd(app, "solid.fillet", "Fillet"));
        v.push(cmd(app, "solid.chamfer", "Chamfer"));
        v.push(Item::sep());
        v.push(act("ui.delete", "Delete", "delete").key("Del"));
        v.extend(viewport_visibility_items(app));
        crate::opacity_menu::add(app, &mut v, &crate::opacity_menu::Targets::bodies(touched_bodies(app)));
        v.push(Item::sep());
        v.push(act("ui.findBrowser", "Find in Browser", "list").with(json!({ "body": body })));
        v.extend(open_body_design_items(app, &touched_bodies(app)));
        v.push(act("ui.saveMesh", "Save As Mesh", "export").with(json!({ "bodies": touched_bodies(app) })));
        v.push(Item::sep());
        v.push(act("ui.tangentChain", "Select Tangent Chain", "chain"));
        v.push(cmd(app, "select.edge_loop", "Select Edge Loop"));
        v.push(cmd(app, "select.parallel_edges", "Select Parallel Edges"));
        v.push(cmd(app, "inspect.measure", "Measure"));
    } else if has(|s| matches!(s, Sel::Body { .. })) {
        let mut items = body_items(app, &sel_bodies(app), false);
        let all_bodies = selected_viewport_bodies(app);
        let all_hidden = !all_bodies.is_empty() && all_bodies.iter().all(|b| app.session.visibility.hidden_bodies.contains(b));
        let mut placements = crate::dialogs::PlacementPaths::new(&app.session);
        let mut isolate = viewport_isolate_item(&all_bodies, &mut placements);
        for item in &mut items {
            match item.id.as_str() {
                "ui.hide" | "ui.show" => {
                    item.id = if all_hidden { "ui.show" } else { "ui.hide" }.into();
                    item.params = Some(json!({ "bodies": all_bodies }));
                }
                "ui.isolate" => {
                    if let Some(replacement) = isolate.take() {
                        *item = replacement;
                    }
                }
                _ => {}
            }
        }
        // Enable/Disable beside Isolate, as on a face or an edge.
        let placed = viewport_selected_paths(app, &mut placements);
        let at = items.iter().position(|item| item.id == "ui.isolate" || item.id == "ui.isolateOccurrence").map_or(items.len(), |i| i + 1);
        if !placed.is_empty() {
            items.insert(at, cmd(app, "select.components", "Select All Instances"));
        }
        if let Some(enable) = enable_item(app, &placed) {
            items.insert(at, enable);
        }
        v.extend(items);
    } else if !occ_paths.is_empty() {
        let all_hidden = occ_paths.iter().all(|path| app.session.occurrence_hidden(path));
        v.push(act("browser.visibility", "Show/Hide", "eye").key("V").with(json!({ "visible": all_hidden, "paths": occ_paths })));
        v.push(act("ui.isolateOccurrence", "Isolate", "body").with(json!({ "paths": occ_paths })));
        v.extend(enable_item(app, &occ_paths));
        v.push(submenus::select(vec![cmd(app, "select.components", "Select All Instances")]));
        if let [path] = occ_paths.as_slice()
            && let Ok(placement) = app.session.occurrence_placement(path)
        {
            let open = open_design_items(app, placement.component);
            if !open.is_empty() {
                v.push(Item::submenu("ui.menu.modify", tr!("ui.menu.modify"), "edit", open));
            }
        }
        v.push(zoom_item(occ_paths.into_iter().map(|path| Sel::Occurrence { path }).collect(), true));
    } else if let Some(sketch) = profile_menu_sketch(app, sel) {
        // Extrude and Revolve act on the selected profiles. The sketch's own menu follows, as on
        // a sketch curve, so the sketch can be edited or moved to another plane from here
        // (#22106). Its whole-sketch Extrude and Revolve are left out: the profile's ones
        // replace them.
        if app.preferences.navigation.nav == "solidworks" {
            v.push(cmd(app, "view.normal_to", "Normal to Selection").with(json!({"camera": app.cam})));
            v.push(Item::sep());
        }
        v.push(cmd(app, "solid.extrude", "Extrude"));
        v.push(cmd(app, "solid.revolve", "Revolve"));
        v.extend(sketch_items(app, sketch, true).into_iter().filter(|i| i.id != "ui.extrudeSketch" && i.id != "ui.revolveSketch"));
    } else {
        // Empty space, or a plane: both lead with Create Sketch (#3032). On a plane it sketches
        // there, with Look At and Section View (as on a face, #28448) beside it; on empty space
        // it is the toolbar's, which asks for the plane or face. A plane resized by hand offers
        // its size back.
        let sketch = cmd(app, "sketch.create", "Create Sketch");
        match &app.menu.plane {
            Some(plane) => {
                v.push(sketch.with(json!({ "plane": plane })));
                v.push(act("ui.lookAt", "Look At", "lookat").with(json!({ "plane": plane })));
                v.push(section_view_item(plane));
            }
            None => v.push(sketch),
        }
        if let Some(plane) = &app.menu.plane
            && let Some(f) = app.session.doc.find_feature(plane).filter(|f| app.session.doc.plane_extents.contains_key(&f.id))
        {
            v.push(reset_plane_size(app, f.id, plane));
        }
        // A construction plane or axis under the pointer, or one picked, or a construction point
        // picked, has a row in its component's Construction folder (#15355).
        let picked = match sel {
            [Sel::Plane { name, .. } | Sel::Axis { name, .. } | Sel::ConstructionPoint { name, .. }] => Some(name.as_str()),
            _ => None,
        };
        if let Some(id) = app.menu.plane.as_deref().or(app.menu.axis.as_deref()).or(picked).and_then(|name| construction_feature(app, name)) {
            v.push(act("ui.findBrowser", "Find in Browser", "list").with(json!({ "construction": id })));
        }
        if !app.copied_ink.is_empty() {
            v.push(act("ui.paste", "Paste", "paste").key(&crate::ui_kit::chord_label("Ctrl+V")));
        }
        v.push(Item::sep());
        // On empty space only: a plane under the pointer, or a picked plane, axis or point, keeps
        // its own list.
        if app.menu.plane.is_none() && app.menu.axis.is_none() && picked.is_none() {
            v.push(cmd(app, "solid.move", "Move/Copy"));
            v.push(Item::sep());
        }
        v.push(act("ui.nav", "Pan", "pan").with(json!({ "mode": "pan" })));
        v.push(act("ui.nav", "Zoom", "zoom").with(json!({ "mode": "zoom" })));
        v.push(act("ui.nav", "Orbit", "orbit").with(json!({ "mode": "orbit" })));
        v.push(act("ui.fit", "Fit", "fit"));
        v.push(act("ui.home", "Home View", "home"));
        v.push(Item::sep());
        v.push(show_all_item(app));
        // Flips what shows and what is hidden, for working on the hidden parts and back.
        v.push(cmd(app, "browser.swap_visibility", "Swap Shown and Hidden"));
        v.push(exit_isolation_item(app));
        // An empty view to work in, and the same bodies back (#36130).
        v.push(Item::submenu("ui.menu.inspect", tr!("ui.inspect"), "measure", vec![cmd(app, "browser.toggle_bodies", "Show/Hide All Bodies")]));
        v.push(Item::sep());
        v.push(cmd(app, "solid.extrude", "Extrude"));
        v.push(cmd(app, "solid.fillet", "Fillet"));
        // Measure opens with nothing picked and asks for what to measure; the face and edge menus
        // carry the same entry (#27137).
        v.push(cmd(app, "inspect.measure", "Measure"));
        v.push(Item::sep());
        v.push(cmd(app, "edit.undo", "Undo").on(!app.session.undo.is_empty()));
        v.push(cmd(app, "edit.redo", "Redo").on(!app.session.redo.is_empty()));
        v.push(Item::sep());
        v.push(act("ui.origin", if app.origin_shown() { "Hide Origin" } else { "Show Origin" }, "origin"));
        return v;
    }
    if !sel.is_empty() {
        if !v.iter().any(|item| item.id == "parts.resize")
            && let Some(component) = crate::dialogs_part_size::selected_component(app)
        {
            v.push(cmd(app, "parts.resize", "Change Part Size").with(json!({"component":component})));
        }
        if let Some(component) = crate::dialogs_gear::selected(app) {
            v.push(cmd(app, "gear.edit", "Edit Gear").with(json!({"component":component})));
        }
        v.push(Item::sep());
        v.push(act("ui.clear", "Clear Selection", "close").key("Esc"));
    }
    v
}

/// The construction plane, axis or point named `name` (a viewport pick names it so), by feature id.
/// The origin planes and axes are not features: they have none.
fn construction_feature(app: &SolveApp, name: &str) -> Option<u64> {
    app.session
        .doc
        .features
        .iter()
        .find(|f| {
            f.name == name
                && matches!(
                    f.kind,
                    solidcraft_engine::doc::FeatureKind::ConstructionPlane { .. }
                        | solidcraft_engine::doc::FeatureKind::ConstructionAxis { .. }
                        | solidcraft_engine::doc::FeatureKind::ConstructionPoint { .. }
                )
        })
        .map(|f| f.id)
}

/// Delete on a Browser row that is part of a selection of more than one acts on the selection,
/// with the parameters the Del key sends (#29449): locked bodies left out, a whole-body
/// selection as its scope, picked components as their placements.
fn delete_selected(app: &SolveApp, menu: &mut [Item]) {
    let several = app.session.all_bodies_selected() || app.session.selection.len() + app.tree.picked_components.len() > 1;
    if !several {
        return;
    }
    if let Some(item) = menu.iter_mut().find(|i| i.id == "ui.delete") {
        item.params = Some(crate::delete::selection_params(app));
        item.enabled = !crate::delete::nothing_to_delete(app);
    }
}

/// Whether every one of `bodies`, as the view names them, is set to draw no edge lines: a body
/// on another placement of its part is set as the part's own.
fn all_edgeless(app: &SolveApp, bodies: &[String]) -> bool {
    let edgeless = &app.session.doc.edgeless_bodies;
    if edgeless.is_empty() {
        return bodies.is_empty();
    }
    let world = crate::open_meshing::session_world(&app.session);
    let shown = world.bodies_by_name();
    bodies.iter().all(|b| edgeless.contains(shown.get(b.as_str()).map_or(b.as_str(), |m| m.definition_name())))
}

fn body_items(app: &SolveApp, bodies: &[String], browser: bool) -> Vec<Item> {
    let names = json!(bodies);
    let all_hidden = bodies.iter().all(|b| app.session.visibility.hidden_bodies.contains(b));
    // Hide Edge Lines draws the bodies without their outlines in every visual style (#21975);
    // once every one of them is set so, the item puts them back.
    let all_edgeless = all_edgeless(app, bodies);
    let one = bodies.len() == 1;
    let locked = bodies.iter().all(|b| app.session.visibility.locked_bodies.contains(b));
    // Delete takes a body from every placement of its part, so one locked on any of them stays.
    let kept = app.session.locked_on_any_placement(bodies.iter().map(String::as_str));
    let kept = bodies.iter().all(|b| kept.contains(b));
    let items = json!(bodies.iter().map(|b| json!({"type": "body", "name": b})).collect::<Vec<_>>());
    let several = rename_selected(app, bodies);
    // On a selected browser row, both visual style and opacity apply to the whole selection.
    let selected = sel_bodies(app);
    let targets = if browser && bodies.iter().all(|b| selected.contains(b)) { selected } else { bodies.to_vec() };
    let mut v = vec![
        act("ui.moveBodies", "Move/Copy", "move").key(&key_of(app, "solid.move")).with(json!({ "bodies": names })).on(!locked),
        cmd(app, "component.from_bodies", "Create Components from Bodies").with(json!({ "bodies": names })),
        Item::sep(),
        act("ui.material", "Physical Material", "material").with(json!({ "bodies": names })),
        act("ui.appearance", "Appearance", "appearance").key(&key_of(app, "appearance.assign")).with(json!({ "bodies": names })),
        act("ui.properties", "Properties", "mass_properties").with(json!({ "bodies": names })),
        Item::sep(),
        act("ui.saveMesh", "Save As Mesh", "export").with(json!({ "bodies": names })),
        act("ui.sendToSlicer", "Send to Slicer", "export").with(json!({ "bodies": names })).on(crate::dialogs_save_mesh::available(app)),
        act("ui.export", "Export…", "export").with(json!({ "bodies": names })),
        Item::sep(),
        // The clipboard beside Delete, Remove and Rename, as in every menu.
        act("ui.cut", "Cut", "cut").key(&crate::ui_kit::chord_label("Ctrl+X")).on(crate::edit_clipboard::can_cut(app)),
        act("ui.copy", "Copy", "copy").key(&crate::ui_kit::chord_label("Ctrl+C")).on(crate::edit_clipboard::something_to_copy(app)),
        act("ui.paste", "Paste", "paste").key(&crate::ui_kit::chord_label("Ctrl+V")).on(crate::edit_clipboard::can_paste(app)),
        act("ui.delete", "Delete", "delete").key("Del").with(json!({ "items": items })).on(!kept),
        cmd(app, "solid.remove", "Remove").with(json!({ "bodies": names })).on(!locked),
        // F2 renames the selection: with several bodies selected, it is Rename Selected Bodies.
        act("ui.rename", "Rename", "rename").key(if several.is_some() { "" } else { "F2" }).with(json!({ "body": bodies.first() })).on(one),
        Item::sep(),
        act(if all_hidden { "ui.show" } else { "ui.hide" }, "Show/Hide", "eye").key("V").with(json!({ "bodies": names })),
        body_visual_style_menu(app, &targets),
        act("ui.lock", if locked { "Unlock" } else { "Lock" }, "ground").with(json!({ "bodies": names })),
        cmd(app, "body.edge_lines", if all_edgeless { "Show Edge Lines" } else { "Hide Edge Lines" })
            .with(json!({ "bodies": names, "show": all_edgeless })),
        isolate_bodies_item(app, bodies),
    ];
    if let Some(at) = v.iter().position(|i| i.id == "component.from_bodies") {
        v.splice(at + 1..at + 1, open_body_design_items(app, bodies));
    }
    if let [name] = targets.as_slice()
        && !crate::render_workspace::active(app)
        && (browser || app.session.selection.len() == 1)
        && let Some(body) = crate::open_meshing::session_world(&app.session).body(name)
        && let Some(at) = v.iter().position(|i| i.id == "ui.appearance")
    {
        let tint = app.session.doc.identification_body(body.definition_name());
        v.insert(at + 1, identification_color_item(app, json!({"body": name}), tint));
    }
    crate::opacity_menu::add(app, &mut v, &crate::opacity_menu::Targets::bodies(targets));
    if browser {
        let at = v.len() - 1;
        v.insert(at + 1, zoom_item(bodies.iter().map(|name| Sel::Body { name: name.clone() }).collect(), true));
    }
    // Several selected bodies take one name, numbered after the first (#12341), as F2 renames
    // them. Rename itself still renames only the body the menu is for.
    if let Some(list) = several
        && let Some(at) = v.iter().position(|i| i.id == "ui.rename")
    {
        v.insert(at + 1, act("ui.rename", "Rename Selected Bodies", "rename").key("F2").with(json!({ "bodies": list })));
    }
    // Under Edge Lines, a mesh body's triangle edges: each side of its triangles as a faint line,
    // to inspect how it is triangulated.
    if let [b] = bodies
        && let Some(shown) = crate::open_meshing::session_world(&app.session)
            .body(b)
            .filter(|m| m.body.is_mesh())
            .map(|m| app.session.doc.triangle_edge_bodies.contains(m.definition_name()))
        && let Some(at) = v.iter().position(|i| i.id == "body.edge_lines")
    {
        v.insert(
            at + 1,
            cmd(app, "body.triangle_edges", if shown { "Hide Triangle Edges" } else { "Show Triangle Edges" })
                .with(json!({ "body": b, "show": !shown })),
        );
    }
    // Beside Remove, which adds a step hiding the bodies: this takes them out of their Frame Member.
    if let Some(item) = remove_tube_item(app, bodies)
        && let Some(at) = v.iter().position(|i| i.id == "solid.remove")
    {
        v.insert(at + 1, item.on(!locked));
    }
    if one {
        let b = bodies.first().cloned().unwrap_or_default();
        if crate::open_meshing::session_world(&app.session).body(&b).is_some_and(|m| m.body.is_mesh()) {
            v.push(Item::sep());
            v.push(cmd(app, "mesh.convert", "Convert Mesh").with(json!({ "body": b })).on(!locked));
            v.push(cmd(app, "mesh.reduce", "Reduce Mesh").with(json!({ "body": b })).on(!locked));
        }
        v.push(collision_menu(app, json!({ "body": b })));
        if let Some(component) = crate::dialogs_part_size::component_for_bodies(app, bodies) {
            v.push(cmd(app, "parts.resize", "Change Part Size").with(json!({"component":component})));
        }
        if let Some(component) = crate::dialogs_gear::of_bodies(app, bodies) {
            v.push(cmd(app, "gear.edit", "Edit Gear").with(json!({"component":component})));
        }
        v.push(Item::sep());
        if !browser {
            v.push(act("ui.findBrowser", "Find in Browser", "list").with(json!({ "body": b })));
        }
        v.push(act("ui.findTimeline", "Find in Timeline", "rollback").with(json!({ "body": b })));
        // Its features give way to one base feature holding the body as it is (#18698).
        let solid = crate::open_meshing::session_world(&app.session).body(&b).is_some_and(|m| !m.body.is_mesh());
        if solid {
            v.push(cmd(app, "body.remove_history", "Remove History").with(json!({ "body": b })).on(!locked));
        }
        // A part the modelling kernel refuses or flags as needing repair can be repaired.
        if crate::open_meshing::session_world(&app.session).body(&b).is_some_and(|m| crate::refused_part::needs_repair(&app.session.model, m)) {
            v.push(Item::sep());
            v.push(cmd(app, crate::refused_part::REPAIR, "Repair Part").with(json!({ "body": b })));
        }
    }
    v
}

fn ink_item(app: &SolveApp, sketch: u64) -> Item {
    act("ui.enterBrush3d", tr!(app, "cmd.sketch.brush_3d"), "spline").with(json!({"sketch": sketch}))
}

fn stroke_edit_items(app: &SolveApp) -> [Item; 2] {
    [cmd(app, crate::brush_3d::EDIT, "Edit Stroke"), cmd(app, crate::brush_3d::SCALE, "Scale Strokes")]
}

fn sketch_items(app: &SolveApp, id: u64, in_viewport: bool) -> Vec<Item> {
    let visible = crate::browser::sketch_visible(app, id);
    let profiles = !app.session.visibility.hidden_profiles.contains(&id);
    let dims = app.session.visibility.shown_dimensions.contains(&id);
    let editing = app.session.active_sketch == Some(id);
    let has_profiles = crate::open_meshing::session_world(&app.session).sketch(id).is_some_and(|s| !s.profiles.is_empty());
    // This sketch, or every selected sketch when it is one of them, to the part it is on (#10218).
    let selected: Vec<String> = app
        .session
        .selection
        .iter()
        .filter_map(|sel| match sel {
            solidcraft_engine::Sel::Feature { id }
                if app.session.doc.feature(*id).is_some_and(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Sketch { .. })) =>
            {
                Some(id.to_string())
            }
            _ => None,
        })
        .collect();
    let sketches = if selected.contains(&id.to_string()) { selected } else { vec![id.to_string()] };
    let targets = crate::timeline::menu_targets(app, id);
    let parts = !app.session.doc.components.is_empty();
    // With several features selected, the entries the feature menus have too follow their rule
    // ([`crate::timeline::MenuRule`]): Edit Sketch, Redefine Sketch Plane and Rename take one
    // sketch and are off with the reason; Find in Timeline finds them all. The sketch's own
    // entries (Extrude, Replace, Export, Look At, the Show/Hide toggles) act on this sketch.
    let rule = crate::timeline::menu_rule(app, id);
    let find = if rule.many { json!({ "feature": id, "features": targets }) } else { json!({ "feature": id }) };
    let ink = (in_viewport || app.session.selection.contains(&Sel::Feature { id })) && crate::brush_3d::has_stroke_selection(app);
    let direct = ink && in_viewport && app.session.selection.iter().all(|sel| matches!(sel, Sel::ExternalSketchCurve { .. }));
    // Right-clicking a stroke can reopen its sketch even when other sketches are selected.
    let draw = if in_viewport && app.menu.ink_sketch == Some(id) { ink_item(app, id) } else { rule.one(ink_item(app, id)) };
    let delete = if direct {
        act("ui.delete", "Delete", "delete").key("Del")
    } else {
        // Cut, Copy and Delete act on all the selected sketches.
        act("ui.delete", &crate::timeline::delete_label(targets.len()), "delete")
            .key("Del")
            .with(json!({ "items": targets.iter().map(|id| json!({"type": "feature", "id": id})).collect::<Vec<_>>() }))
    };
    let mut items = vec![
        act("ui.extrudeSketch", "Extrude", "extrude").key(&key_of(app, "solid.extrude")).with(json!({ "sketch": id })).on(has_profiles && !editing),
        act("ui.revolveSketch", "Revolve", "revolve").with(json!({ "sketch": id })).on(has_profiles && !editing),
        Item::sep(),
        rule.one(act("ui.editSketch", "Edit Sketch", "sketch").with(json!({ "sketch": id })).on(!editing)),
        rule.one(
            act("ui.editSketchInPlace", tr!(app, "sketch.edit_in_place"), "sketch")
                .with(json!({ "sketch": id }))
                .on(app.can_edit_sketch_in_place(id)),
        ),
        // Near the top, so its list has room beside it in a small window.
        used_by_item(app, id),
        draw,
        rule.one(act("ui.redefineSketch", "Redefine Sketch Plane", "plane").with(json!({ "sketch": id }))),
        replace_sketch_item(app, id).on(!editing),
        act("ui.exportDxf", "Export DXF…", "export").with(json!({ "sketch": id })),
        act("ui.exportSvg", "Export SVG…", "export").with(json!({ "sketch": id })),
        act("ui.exportSketchCurves", "Export STEP or IGES…", "export").with(json!({ "sketch": id })),
        Item::sep(),
        act("ui.cut", "Cut", "cut").key(&crate::ui_kit::chord_label("Ctrl+X")).on(crate::edit_clipboard::can_cut(app)),
        act("ui.copy", "Copy", "copy").key(&crate::ui_kit::chord_label("Ctrl+C")).on(crate::edit_clipboard::something_to_copy(app)),
        act("ui.paste", "Paste", "paste").key(&crate::ui_kit::chord_label("Ctrl+V")).on(crate::edit_clipboard::can_paste(app)),
        delete,
        rule.one(act("ui.rename", "Rename", "rename").key("F2").with(json!({ "feature": id }))),
        crate::browser::sketches_to_parts_item(sketches).on(parts && !editing),
        Item::sep(),
        act("ui.lookAt", "Look At", "lookat").with(json!({ "sketch": id })),
        act("ui.sketchProfile", if profiles { "Hide Profile" } else { "Show Profile" }, "sketch").with(json!({ "sketch": id })),
        act("ui.sketchDims", if dims { "Hide Dimension" } else { "Show Dimension" }, "dimension").with(json!({ "sketch": id })),
        act("ui.editDimensions", "Edit Dimensions", "dimension").with(json!({ "sketch": id })).on(!editing),
        act(if visible { "ui.hideSketch" } else { "ui.showSketch" }, "Show/Hide", "eye").key("V").with(json!({ "sketch": id })),
        sketch_color_item(app, id, |item| rule.one(item)),
        Item::sep(),
        zoom_item(vec![Sel::Feature { id }], true),
        act("ui.findTimeline", "Find in Timeline", "rollback").with(find),
    ];
    items.retain(|item| parts || item.id != "component.move_sketches.to_parts");
    if ink {
        items.splice(0..0, stroke_edit_items(app).into_iter().chain([Item::sep()]));
    }
    items
}

/// Used by (#20405): the features built from the sketch, one entry each, which selects it and
/// shows it in the Browser and the History as Find in Timeline does. Off when there are none.
fn used_by_item(app: &SolveApp, sketch: u64) -> Item {
    let mut item = act("ui.sketchUsedBy", "Used by", "rollback");
    for feature in crate::timeline::sketch_users(app, sketch).into_iter().filter_map(|id| app.session.doc.feature(id)) {
        let name = crate::i18n::tr_name(&feature.name);
        item.children.push(act("ui.findTimeline", &name, crate::timeline::icon_of(&feature.kind)).with(json!({ "feature": feature.id })));
    }
    let none = item.children.is_empty().then(|| tr!(app, "browser.sketch_used_by_none").to_string());
    item.off_because(none)
}

/// The Browser and both History layouts offer the same choices for a feature that can make faces.
pub(crate) fn feature_color_item(app: &SolveApp, feature: &solidcraft_engine::doc::Feature, rule: &crate::timeline::MenuRule) -> Option<Item> {
    if !feature.kind.can_supply_bodies() || crate::render_workspace::active(app) {
        return None;
    }
    let mut menu = rule.one(identification_color_item(app, json!({"feature": feature.id}), app.session.doc.identification_feature(feature.id)));
    if !menu.enabled {
        menu.children.iter_mut().for_each(|item| item.enabled = false);
    }
    Some(menu)
}

/// A short set of swatches for Component Colors. Keep a custom value or a previous theme's
/// body color in the list too, so the selected color always has a check mark.
fn identification_color_item(app: &SolveApp, target: Value, tint: Option<solidcraft_engine::doc::component_color::Tint>) -> Item {
    use solidcraft_engine::doc::component_color::PALETTE;
    let id = "appearance.identification_color";
    let mut menu = cmd(app, id, tr!(app, "cmd.appearance.identification_color"));
    let uniform = tint.is_some_and(|t| t.uniform);
    let own = tint.map(|t| t.color);
    menu.swatch = own;
    menu.tip = Some(tr!(app, "ui.identification_color.hint").to_string());
    let [r, g, b, _] = solidcraft_theme::Tokens::view().body.to_array();
    // Stock gray, then red, green, blue, cyan, magenta, yellow and orange.
    let mut colors = vec![[r, g, b], PALETTE[11], PALETTE[7], PALETTE[9], PALETTE[8], PALETTE[10], PALETTE[6], PALETTE[0]];
    if let Some(color) = own.filter(|c| !colors.contains(c)) {
        colors.push(color);
    }
    for color @ [r, g, b] in colors {
        let mut params = target.clone();
        params["color"] = json!(color);
        if uniform {
            params["uniform"] = json!(true);
        }
        let mut item = cmd(app, id, &format!("#{r:02X}{g:02X}{b:02X}")).key("").with(params).checked(own == Some(color));
        item.swatch = Some(color);
        item.radio = true;
        menu.children.push(item);
    }
    menu.children.push(Item::sep());
    if target.get("feature").is_none() {
        let mut params = target.clone();
        params["color"] = json!(own);
        params["uniform"] = json!(!uniform);
        let mut toggle = cmd(app, id, tr!(app, "ui.identification_color.uniform")).key("").with(params).checked(uniform).on(own.is_some());
        toggle.tip = Some(tr!(app, "ui.identification_color.uniform_hint").to_string());
        menu.children.push(toggle);
    }
    menu.children.push(cmd(app, id, tr!(app, "ui.sketch_clear_color")).key("").with(target).on(own.is_some()));
    menu
}

/// Sketch Color ▸ (#18115): the components' identification palette, with the sketch's own
/// colour marked, then Clear Color, which is off while the sketch has none. The colour shows
/// once the sketch is not being edited.
/// `one` is the menu's one-sketch rule: each choice colours only the sketch right-clicked, so
/// with several selected the submenu and its choices are off.
fn sketch_color_item(app: &SolveApp, id: u64, one: impl Fn(Item) -> Item) -> Item {
    let own = app.session.doc.sketch_color(id);
    let mut menu = one(cmd(app, "sketch.set_color", "Sketch Color"));
    menu.children = solidcraft_engine::doc::component_color::PALETTE
        .iter()
        .map(|&color| {
            let [r, g, b] = color;
            let mut item = cmd(app, "sketch.set_color", &format!("#{r:02X}{g:02X}{b:02X}")).with(json!({ "sketch": id, "color": color }));
            item.swatch = Some(color);
            item.radio = true;
            item.checked = Some(own == Some(color));
            item
        })
        .collect();
    menu.children.push(Item::sep());
    menu.children.push(cmd(app, "sketch.set_color", "Clear Color").with(json!({ "sketch": id })).on(own.is_some()));
    if !menu.enabled {
        menu.children.iter_mut().for_each(|item| item.enabled = false);
    }
    menu
}

/// Replace Sketch (#11125): each other sketch of the design, whose contents can take the place
/// of this one's, then a design file to take a sketch from.
fn replace_sketch_item(app: &SolveApp, id: u64) -> Item {
    let mut item = act("ui.replaceSketch", "Replace Sketch", "sketch");
    let others = app.session.doc.features.iter().filter(|f| f.id != id && matches!(f.kind, FeatureKind::Sketch { .. }));
    for f in others {
        item.children.push(cmd(app, "sketch.replace", &f.name).with(json!({ "sketch": id, "from": f.id })));
    }
    if !item.children.is_empty() {
        item.children.push(Item::sep());
    }
    item.children.push(act("ui.replaceSketchFromFile", tr!(app, "ui.replace_sketch.from_file"), "open").with(json!({ "sketch": id })));
    item
}

/// Construction geometry's row: edit, delete, rename, show or hide; sketch on planes.
fn plane_items(app: &SolveApp, id: u64) -> Vec<Item> {
    let Some(f) = app.session.doc.feature(id) else { return Vec::new() };
    // Delete takes every selected feature when this one is among them, as a sketch's menu does.
    let targets = crate::timeline::menu_targets(app, id);
    let mut items = Vec::new();
    if matches!(f.kind, solidcraft_engine::doc::FeatureKind::ConstructionPlane { .. }) {
        items.push(cmd(app, "sketch.create", "Create Sketch").with(json!({ "plane": f.name })));
        items.push(section_view_item(&f.name));
        items.push(Item::sep());
    }
    items.push(act("ui.editFeature", "Edit Feature", crate::timeline::icon_of(&f.kind)).with(json!({ "feature": id })));
    items.push(reset_plane_size(app, id, &f.name));
    items.push(Item::sep());
    items.extend([
        act("ui.delete", &crate::timeline::delete_label(targets.len()), "delete")
            .key("Del")
            .with(json!({ "items": targets.iter().map(|id| json!({"type": "feature", "id": id})).collect::<Vec<_>>() })),
        act("ui.rename", "Rename", "rename").key("F2").with(json!({ "feature": id })),
        Item::sep(),
        construction_visibility_item(app, id, &f.name),
        Item::sep(),
        zoom_item(vec![Sel::Feature { id }], true),
        act("ui.findTimeline", "Find in Timeline", "rollback").with(json!({ "feature": id })),
    ]);
    items
}

/// Back to a size that follows the zoom, for a construction plane dragged to a size of its own.
fn reset_plane_size(app: &SolveApp, id: u64, name: &str) -> Item {
    cmd(app, "view.plane_size", "Reset Size").with(json!({ "plane": name, "extent": null })).on(app.session.doc.plane_extents.contains_key(&id))
}

/// Section View on an origin or construction plane, named as the document names it: the
/// Section Analysis dialog on that plane, as on a planar face (#28448).
fn section_view_item(plane: &str) -> Item {
    act("ui.sectionView", "Section View", "section").with(json!({ "plane": plane }))
}

/// An origin plane's row in the browser: sketch on it, section on it, show or hide.
fn origin_plane_items(app: &SolveApp, name: &str) -> Vec<Item> {
    let visible = !app.session.visibility.hidden_origin.iter().any(|h| h == name);
    vec![
        cmd(app, "sketch.create", "Create Sketch").with(json!({ "plane": name })),
        section_view_item(name),
        Item::sep(),
        act("ui.originPart", "Show/Hide", "eye").key("V").with(json!({ "keys": [name], "show": !visible })),
    ]
}

/// An origin axis: Show/Hide, as on a plane (an axis takes no sketch) (#8382).
fn origin_axis_items(app: &SolveApp, name: &str) -> Vec<Item> {
    let visible = !app.session.visibility.hidden_origin.iter().any(|h| h == name);
    vec![act("ui.originPart", "Show/Hide", "eye").key("V").with(json!({ "keys": [name], "show": !visible }))]
}

/// An origin point: Show/Hide, as on an axis (#14554).
fn origin_point_items(app: &SolveApp, name: &str) -> Vec<Item> {
    let visible = !app.session.visibility.hidden_origin.iter().any(|h| h == name);
    vec![act("ui.originPart", "Show/Hide", "eye").key("V").with(json!({ "keys": [name], "show": !visible }))]
}

/// An assembly joint: edit, drive, suppress, delete.
fn joint_items(app: &SolveApp, id: u64) -> Vec<Item> {
    let Some(j) = app.session.doc.assembly.joints.iter().find(|j| j.id == id) else { return Vec::new() };
    let rigid = j.kind == solidcraft_engine::doc::joints::JointKind::Rigid;
    // Delete and Show/Hide act on every joint picked in the browser (this one among them).
    let mut joints = app.tree.picked_joints.clone();
    if !joints.contains(&id) {
        joints = vec![id];
    }
    let hidden = !joints.iter().any(|j| app.session.joint_visible(*j));
    vec![
        // A constraint is changed in Constrain, under its rule's icon (#6061).
        match j.constraint {
            Some(c) => act("ui.editJoint", "Edit Constraint", crate::dialogs_constrain::rule_icon(c)),
            None => act("ui.editJoint", "Edit Joint", "joint"),
        }
        .with(json!({ "joint": id })),
        act("ui.editJointLimits", "Edit Joint Limits", "joint").with(json!({ "joint": id })).on(!rigid),
        act("ui.driveJoint", "Drive Joint", "drive").with(json!({ "joint": id })).on(!rigid),
        act("ui.animateJoint", "Animate Joint", "play").with(json!({ "joint": id })).on(!rigid && !j.suppressed),
        act("ui.findJoint", "Find in Window", "fit").with(json!({ "joint": id })),
        cmd(app, "joint.edit", if j.suppressed { "Unsuppress" } else { "Suppress" }).with(json!({ "joint": id, "suppressed": !j.suppressed })),
        Item::sep(),
        act("ui.delete", "Delete", "delete").key("Del").with(json!({ "joints": joints })),
        act("ui.rename", "Rename", "rename").key("F2").with(json!({ "joint": id })),
        Item::sep(),
        // Hiding a joint hides only its glyph: it still constrains and moves the parts.
        act("browser.visibility", "Show/Hide", "eye").key("V").with(json!({ "joints": joints, "visible": hidden })),
    ]
}

fn selected_joint_origins(app: &SolveApp) -> Vec<&str> {
    app.session
        .selection
        .iter()
        .filter_map(|s| match s {
            Sel::JointOrigin { name } => Some(name.as_str()),
            _ => None,
        })
        .collect()
}

/// Origin names can also name joints, so always tell Show/Hide which one the row means.
fn joint_origin_items(app: &SolveApp, name: &str) -> Vec<Item> {
    let mut names = selected_joint_origins(app);
    if !names.contains(&name) {
        names = vec![name];
    }
    let show = !names.iter().any(|name| app.session.joint_origin_visible(name));
    let joints: Vec<Value> = names.iter().map(|name| json!({"origin": name})).collect();
    let items: Vec<Sel> = names.into_iter().map(|name| Sel::JointOrigin { name: name.to_string() }).collect();
    vec![
        act("ui.delete", "Delete", "delete").key("Del").with(json!({"items":items})),
        act("browser.visibility", "Show/Hide", "eye").key("V").with(json!({"joints":joints,"visible":show})),
    ]
}

/// The menu of a motion link's browser row: the Edit dialog opens on the link's kind with its
/// current values, and Delete runs `joint.delete` with the link's number (#6825).
fn link_items(app: &SolveApp, index: usize) -> Vec<Item> {
    if index >= app.session.doc.assembly.links.len() {
        return Vec::new();
    }
    vec![
        act("ui.editLink", "Edit Link", "edit").with(json!({ "link": index })),
        Item::sep(),
        cmd(app, "joint.delete", "Delete").key("Del").with(json!({ "link": index })),
    ]
}

/// The rows that open the design file component `id` comes from, for a linked component and for
/// one a linked design brought in. The second kind has two: the linked design, which says where
/// the component sits, and the component's own file, which that design may link in its turn
/// (#26482, #33740). Which file that is is read when the row is picked, not to draw the menu.
fn open_design_items(app: &SolveApp, id: u64) -> Vec<Item> {
    let doc = &app.session.doc;
    let open = |component: u64| act("ui.openLinkedDesign", "Open Linked Design", "open").with(json!({ "component": component }));
    if id != 0 && doc.links.get(&id).is_some_and(|link| link.is_design()) {
        vec![open(id)]
    } else if let Some(keeper) = doc.link_keeping_component(id) {
        vec![open(keeper), act("ui.openComponentDesign", "Open This Component's Design", "open").with(json!({ "component": id }))]
    } else {
        Vec::new()
    }
}

/// [`open_design_items`] of the component that holds the one body in `bodies`, for the menus of
/// a body, a face and an edge.
fn open_body_design_items(app: &SolveApp, bodies: &[String]) -> Vec<Item> {
    let ([name], false) = (bodies, app.session.doc.links.is_empty()) else { return Vec::new() };
    let world = crate::open_meshing::session_world(&app.session);
    world.body(name).map(|body| open_design_items(app, app.session.doc.model_body_component(body))).unwrap_or_default()
}

/// The menu of the placement at `path`: its component's menu, with the rows aimed at this
/// placement, and "Relink Source…" for it alone when the component is placed more than once.
fn occurrence_items(app: &SolveApp, path: &[u64]) -> Vec<Item> {
    let Ok(placement) = app.session.occurrence_placement(path) else { return Vec::new() };
    let mut entries = component_items(app, placement.component, Some(path));
    let shared_child = app.session.occurrence_scope_count(path).is_ok_and(|n| n > 1);
    if shared_child {
        entries.insert(0, Item::heading("Shared child: edits affect all copies of its parent"));
    }
    let bodies = app.session.occurrence_bodies(path, true).unwrap_or_default();
    // What this placement shows decides the rows that act on it. The component's own bodies don't:
    // a sub-assembly built from parts defined in another component owns none (#22710).
    let has_bodies = !bodies.is_empty();
    let selected_paths = crate::browser::selected_occurrence_paths(app, path);
    let show_selected = selected_paths.iter().all(|path| app.session.occurrence_hidden(path));
    // What Export and the mesh rows take: the bodies of every selected placement.
    let mut selected_bodies: Vec<String> = Vec::new();
    for path in &selected_paths {
        for body in app.session.occurrence_bodies(path, true).unwrap_or_default() {
            if !selected_bodies.contains(&body) {
                selected_bodies.push(body);
            }
        }
    }
    // Show All Bodies is for the selected placements, not for the component's first one.
    let at = entries.iter().position(|item| item.id == "ui.showAllBodies" || item.id == "ui.hide" || item.id == "ui.show");
    entries.retain(|item| item.id != "ui.showAllBodies");
    if let (Some(item), Some(at)) = (show_bodies_in(app, &selected_paths), at) {
        let after = if entries.get(at + 1).is_some_and(|item| item.id == "ui.opacity") { at + 2 } else { at + 1 };
        entries.insert(after.min(entries.len()), item);
    }
    // The component's menu asks its first placement; this row may be another one.
    let movable = !placement.grounded && app.session.held_by_rigid_group(placement.occurrence).is_none();
    each_item(&mut entries, &mut |item: &mut Item| match item.id.as_str() {
        "ui.activate" => {
            item.params = Some(json!({"component": placement.component, "occurrence": placement.occurrence, "path": path}));
            item.enabled = app.session.active_occurrence_path.as_deref() != Some(path);
        }
        "ui.editInPlace" => item.params = Some(json!({"component": placement.component, "path": path})),
        "appearance.identification_color" if selected_paths.len() > 1 => item.enabled = false,
        "ui.changeConfiguration" => item.enabled = !shared_child,
        "ui.zoomTo" => {
            item.params = Some(json!({ "items": [Sel::Occurrence { path: path.to_vec() }] }));
            item.enabled = has_bodies;
        }
        "occurrence.ground" => {
            item.label = if placement.grounded { "Unground" } else { "Ground" }.into();
            item.params = Some(json!({"occurrence": placement.occurrence, "grounded": !placement.grounded}));
        }
        "component.link_mode" => {
            if let Some((label, params)) = crate::linked_source::link_mode_item(&app.session.doc, placement.component, placement.occurrence) {
                item.label = label.into();
                item.params = Some(params);
            }
        }
        "ui.moveOccurrence" => {
            item.params = Some(json!({"occurrence": placement.occurrence, "path": path}));
            item.enabled = movable || selected_paths.len() > 1;
        }
        "ui.properties" => item.params = Some(json!({"occurrence": placement.occurrence, "path": path})),
        "ui.turnUpAxis" => item.enabled = movable,
        "occurrence.move" => {
            item.enabled = movable;
            if let Some(params) = item.params.as_mut() {
                params["occurrence"] = json!(placement.occurrence);
            }
        }
        "occurrence.copy" => item.params = Some(json!({"occurrence": placement.occurrence, "translate": [10,10,0]})),
        "ui.paste" | "ui.pasteNew" => item.params = Some(json!({"component": placement.component, "path": path})),
        "component.create" => item.params = Some(json!({"parent": placement.component, "parent_path": path})),
        "ui.delete" => item.params = Some(json!({"occurrences": [placement.occurrence]})),
        "ui.hide" | "ui.show" => {
            item.id = "browser.visibility".into();
            item.params = Some(json!({"visible": show_selected, "paths": selected_paths}));
            item.enabled = true;
        }
        // This placement's own Isolate, whatever the component's first placement shows; with
        // more than one placement selected, Isolate keeps all of them. An empty component's
        // entry is its first placement's (#31979), which may not be this one.
        "ui.isolate" | "ui.isolateOccurrence" => {
            *item = isolate_occurrence_item(app, path);
            if selected_paths.len() > 1 {
                item.params = Some(json!({"paths": selected_paths}));
            }
        }
        "ui.export" | "ui.saveMesh" | "ui.sendToSlicer" => {
            // The component names the exported file only while one placement is exported.
            item.params = Some(if item.id == "ui.export" && selected_paths.len() == 1 {
                json!({"bodies": bodies, "component": placement.component})
            } else {
                json!({"bodies": selected_bodies})
            });
            item.enabled = !selected_bodies.is_empty() && (item.id != "ui.sendToSlicer" || crate::dialogs_save_mesh::available(app));
        }
        // The new group shows under this placement's row, which may not be the component's first.
        "ui.newGroup" => item.params = Some(json!({"component": placement.component, "path": path})),
        // New Group makes a group for this component's bodies; no group holds placements. With
        // several placements selected it is left out, as it would read as grouping them (#27732).
        "ui.group.organize" if selected_paths.len() > 1 => {
            item.children.retain(|c| c.id != "ui.newGroup");
            item.enabled = item.children.iter().any(|c| c.enabled);
        }
        // A flyout's row is on while any of its entries is, as `group` made it; the entries
        // above may have changed (each row is visited after its entries).
        id if id.starts_with("ui.group.") && !item.children.is_empty() => item.enabled = item.children.iter().any(|c| c.enabled),
        // Expand Below, Expand Visible Below and Collapse Below fold this placement's branch;
        // Collapse All keeps the whole tree.
        "browser.expand_all" | "browser.expand_visible" | "browser.collapse_all"
            if item.params.as_ref().is_some_and(|p| p.get("component").is_some()) =>
        {
            item.params = Some(json!({"path": path}))
        }
        _ => {}
    });
    if app.session.selection.iter().any(|s| matches!(s, Sel::Occurrence { path: p } if p.as_slice() == path)) {
        delete_selected(app, &mut entries);
    }
    // Rename edits the name this row shows. Where that is the placement's own, the component's name
    // shows nowhere in the row, so it has a row of the menu to itself (#33891).
    if app.session.occurrence_has_own_name(placement.occurrence) {
        each_item(&mut entries, &mut |item: &mut Item| {
            if let Some(i) = item.children.iter().position(|c| c.id == "ui.rename") {
                item.children[i].params = Some(json!({ "occurrence": placement.occurrence }));
                let component = act("ui.rename", solidcraft_ui_text::tr_command("component.rename", "Rename Component"), "rename");
                item.children.insert(i + 1, component.with(json!({ "component": placement.component })));
            }
        });
    }
    if let Some(entry) = entries.iter_mut().find(|item| item.id == "ui.opacity") {
        *entry = crate::opacity_menu::menu(app, &crate::opacity_menu::Targets::paths(crate::browser::selected_occurrence_paths(app, path)));
    }
    // A placement can be isolated even when its component owns no body, as a sub-assembly of
    // parts defined elsewhere (#22710), and when it shows none at all, as a part still to be
    // built (#31979): its own Isolate goes before Zoom to Selection.
    let isolates = |item: &Item| item.id == "ui.isolate" || item.id == "ui.isolateOccurrence";
    if !entries.iter().any(isolates) {
        let mut isolate = isolate_occurrence_item(app, path);
        if selected_paths.len() > 1 {
            isolate.params = Some(json!({"paths": selected_paths}));
        }
        let at = entries.iter().position(|item| item.id == "ui.zoomTo").unwrap_or(entries.len());
        entries.insert(at, isolate);
    }
    // Enable/Disable this placement (or every selected one) right after its Isolate.
    if let Some(enable) = enable_item(app, &selected_paths) {
        let at = entries
            .iter()
            .position(isolates)
            .map_or_else(|| entries.iter().position(|item| item.id == "ui.zoomTo").unwrap_or(entries.len()), |i| i + 1);
        entries.insert(at, enable);
    }
    // Every placement of the same part, or of each selected one's, before Zoom to Selection.
    let instances = cmd(app, "select.components", "Select All Instances");
    let instances = if selected_paths.len() > 1 { instances } else { instances.with(json!({"component": placement.component})) };
    let at = entries.iter().position(|item| item.id == "ui.zoomTo").unwrap_or(entries.len());
    entries.insert(at, submenus::select(vec![instances]));
    // One placement of several can show another design on its own, above the row for all of them.
    if app.session.doc.links.contains_key(&placement.component)
        && app.session.doc.occurrences.iter().filter(|o| o.component == placement.component).count() > 1
    {
        let one =
            act("ui.relinkPlacement", "Relink Source…", "update").with(json!({"component": placement.component, "occurrence": placement.occurrence}));
        each_item(&mut entries, &mut |item: &mut Item| {
            if let Some(i) = item.children.iter().position(|c| c.id == "ui.relinkSource") {
                item.children.insert(i, one.clone());
            }
        });
    }
    entries
}

/// The view navigator's menu: Set as Front / Top (#6455) makes the principal axis nearest the
/// view that face for this design; then the navigator's own items (its type, Axes or Custom, and
/// Home).
fn view_gizmo_items(app: &SolveApp) -> Vec<Item> {
    let mut items = vec![set_as_item(app), Item::sep()];
    items.extend(crate::view_gizmo::menu_items(app));
    items
}

/// The Set as ▸ Front / Top entry, for the view as it is now.
fn set_as_item(app: &SolveApp) -> Item {
    // The view in the design's frame, as `view.frame` reads it: the camera can still be in
    // another frame (a named view saved before the design had one, until the next frame follows
    // it), and the item and the command must judge the same angles.
    let cam = app.cam.in_frame(app.session.doc.view_frame);
    // Midway between two faces, a Set as is refused, so its item is off too.
    let set = |face: &str, label: &str| {
        let which = if face == "front" { solidcraft_viewport::FrameFace::Front } else { solidcraft_viewport::FrameFace::Top };
        let ok = solidcraft_viewport::ViewFrame::set_from_view(&cam, which).is_some();
        act("view.frame", label, "camera").with(json!({"set": face, "camera": cam.captured()})).on(ok)
    };
    let mut set_as = act("ui.setAs", tr!(app, "ui.set_as"), "camera");
    set_as.children = vec![set("front", "Front"), set("top", "Top")];
    set_as
}

/// Visit every entry of a menu, each flyout's entries before the row that opens it, so a visit
/// may add entries to that row's flyout without seeing them.
fn each_item(items: &mut [Item], f: &mut dyn FnMut(&mut Item)) {
    for item in items {
        each_item(&mut item.children, f);
        f(item);
    }
}

/// "Turn Up Axis": a quarter turn about X of a component's occurrence for a file saved with the
/// other axis up, one `occurrence.move` (one undo step).
fn turn_up_axis(occurrence: u64, enabled: bool) -> Item {
    let mut item = act("ui.turnUpAxis", "Turn Up Axis", "move").on(enabled);
    item.children = [("Y up \u{2192} Z up", "90 deg"), ("Z up \u{2192} Y up", "-90 deg")]
        .into_iter()
        .map(|(label, angle)| {
            act("occurrence.move", label, "move").with(json!({"occurrence": occurrence, "axis": [1, 0, 0], "angle": angle})).on(enabled)
        })
        .collect();
    item
}

/// Show All Bodies would bring a body back: one hidden itself, a hidden placement, or a hidden
/// Bodies folder or group of bodies. The name of a body that is gone does not count.
fn bodies_hidden(app: &SolveApp) -> bool {
    let s = &app.session;
    let world = s.world_state().unwrap_or_default();
    let groups: Vec<String> =
        s.doc.browser_groups.iter().filter(|g| g.folder == "bodies" || g.folder == "components").map(|g| format!("/g{}", g.id)).collect();
    s.visibility.hidden_bodies.iter().any(|b| world.body(b).is_some())
        || !s.visibility.hidden_occurrences.is_empty()
        || s.visibility.hidden_folders.iter().any(|k| k.ends_with("/bodies") || groups.iter().any(|g| k.ends_with(g.as_str())))
}

/// Show All Bodies for the placements at `paths`: the bodies in them, and nothing else (#42087). None while no body in
/// them is hidden.
fn show_bodies_in(app: &SolveApp, paths: &[Vec<u64>]) -> Option<Item> {
    let hidden = paths.iter().any(|path| solidcraft_engine::cmd::bodies_hidden_in(&app.session, path));
    let mut item = hidden.then(|| act("ui.showAllBodies", "Show All Bodies", "eye").with(json!({ "paths": paths })))?;
    item.tip = Some(tr!(app, "browser.bodies_all_in_component_tip").to_string());
    Some(item)
}

/// Show All Sketches would bring a sketch back: one still here whose eye is off — hidden itself,
/// or used by a feature, which hides it until it is shown again (#9954), as the Sketches folder's
/// own eye already reads it (#29117) — or a Sketches folder or group of sketches hidden. The id of
/// a sketch that is gone does not count, nor one the history rolled back before: the command
/// restores the sketches the model holds now, so one it cannot target gets no entry that would
/// do nothing.
fn sketches_hidden(app: &SolveApp) -> bool {
    let s = &app.session;
    let groups: Vec<String> = s.doc.browser_groups.iter().filter(|g| g.folder == "sketches").map(|g| format!("/g{}", g.id)).collect();
    let held: std::collections::BTreeSet<u64> = s.model.state().sketches.iter().map(|x| x.feature).collect();
    s.visibility.hidden_sketch_copies.iter().any(|(id, paths)| held.contains(id) && !paths.is_empty())
        || s.doc
            .features
            .iter()
            .any(|f| matches!(f.kind, FeatureKind::Sketch { .. }) && held.contains(&f.id) && !crate::browser::sketch_visible(app, f.id))
        || s.visibility.hidden_folders.iter().any(|k| k.ends_with("/sketches") || groups.iter().any(|g| k.ends_with(g.as_str())))
}

/// A category row whose entries open in a flyout.
fn group(label: &str, icon: &str, children: Vec<Item>) -> Item {
    let mut item = act(&format!("ui.group.{}", label.to_lowercase()), label, icon).on(children.iter().any(|c| c.enabled));
    item.children = children;
    item
}

fn placement_order_items(app: &SolveApp, path: &[u64], organize: &mut Vec<Item>) {
    use solidcraft_engine::doc::placement_order::Order;
    let Some(current) = crate::browser::placement_order(app, path) else { return };
    organize.push(Item::sep());
    for (label, direction) in [
        (tr!(app, "browser.name_asc"), Order::Ascending),
        (tr!(app, "browser.name_desc"), Order::Descending),
        (tr!(app, "browser.manual_order"), Order::Manual),
    ] {
        let params = json!({"path": path, "direction": direction});
        organize.push(cmd(app, "browser.name_order", label).with(params).checked(current == direction));
    }
}

/// The everyday actions stay on the menu; the placement, what concerns the component itself,
/// export and organising the browser tree open in category flyouts.
fn component_items(app: &SolveApp, id: u64, path: Option<&[u64]>) -> Vec<Item> {
    let occurrence = path.and_then(|p| p.last()).copied();
    let doc = &app.session.doc;
    let occ = doc.occurrence_of(id);
    let active = app.session.active_component == id;
    let bodies = component_bodies(app, id);
    let visibility_bodies = crate::browser::selected_component_bodies(app, id);
    let hidden = !visibility_bodies.is_empty() && visibility_bodies.iter().all(|b| app.session.visibility.hidden_bodies.contains(b));
    let names = json!(bodies);
    // What Physical Material and the Export rows take: on a row among several picked components,
    // the bodies of every one of them, as Show/Hide does; otherwise this component's.
    let picked = &app.tree.picked_components;
    let several = id != 0 && picked.len() > 1 && picked.contains(&id);
    // Show/Hide's list reaches every placement of each picked component; this one's alone is `bodies`.
    let selected_bodies = if several { visibility_bodies.clone() } else { bodies.clone() };
    let selected_names = json!(selected_bodies);
    let has_selected_bodies = !selected_bodies.is_empty();
    // The clipboard: Copy takes the selection (the row right-clicked); Paste puts what was copied
    // inside this component (never a component inside itself or what it holds); Paste New pastes
    // copied components as independent copies.
    let into = json!({ "component": id, "path": app.session.doc.first_path(id) });
    let pastes_here = crate::edit_clipboard::can_paste_into(app, id);
    let mut v = Vec::new();
    if doc.parts.contains_key(&id) {
        v.push(cmd(app, "parts.resize", "Edit").with(json!({"component":id})));
    }
    if doc.gears.contains_key(&id) {
        v.push(cmd(app, "gear.edit", "Edit Gear").with(json!({"component":id})));
    }
    // What a double-click on the row does comes first.
    let activate = act("ui.activate", "Activate", "component").with(json!({ "component": id })).on(!active);
    let edits = crate::edit_in_place::edits_on_double_click(app, id);
    if !edits {
        v.push(activate.clone());
    }
    if id != 0 && doc.links.get(&id).is_some_and(|link| link.is_design()) {
        v.push(act("ui.editInPlace", "Edit in Place", "edit").with(json!({ "component": id })));
    }
    // Open Linked Design stays here; the component's own design opens from the Component submenu.
    let (own_design, linked): (Vec<Item>, Vec<Item>) = open_design_items(app, id).into_iter().partition(|row| row.id == "ui.openComponentDesign");
    v.extend(linked);
    if edits {
        v.push(activate);
    }
    if id != 0 {
        let grounded = occ.is_some_and(|o| o.grounded);
        let oid = occ.map(|o| o.id).unwrap_or(0);
        let movable = !grounded && occ.is_some() && app.session.held_by_rigid_group(oid).is_none();
        v.push(act("ui.moveOccurrence", "Move/Copy", "move").key(&key_of(app, "solid.move")).with(json!({ "occurrence": oid })).on(movable));
        let moved = app.session.moved_uncaptured();
        let joints = &app.session.doc.assembly.joints;
        let mut placement = vec![
            cmd(app, "occurrence.ground", if grounded { "Unground" } else { "Ground" }).with(json!({ "occurrence": oid, "grounded": !grounded })),
            turn_up_axis(oid, movable),
            // Capture Position also saves the joints' values, and Revert Position puts them back.
            cmd(app, "component.capture_position", "Capture Position")
                .on(moved || joints.iter().any(|j| j.kind != solidcraft_engine::doc::joints::JointKind::Rigid)),
            cmd(app, "component.revert_position", "Revert Position").on(moved
                || app.session.uncaptured_joint_count() > 0
                || joints.iter().any(|j| j.captured.is_some() && j.kind != solidcraft_engine::doc::joints::JointKind::Rigid)),
        ];
        // An imported assembly moves as one until its rigid group is released.
        if app.session.contents_held(id) {
            placement.push(cmd(app, "component.unlock", "Unlock Contents").with(json!({ "component": id })));
        }
        v.push(group("Placement", "move", placement));
    }
    v.push(Item::sep());
    let mut own = vec![cmd(app, "component.create", "New Component").with(json!({ "parent": id }))];
    if app.tree.links.get(id).is_some_and(|link| link.state == crate::browser_links::LinkState::Changed) {
        own.push(cmd(app, "component.update_links", "Update Links").with(json!({"component": id})));
    }
    own.extend(own_design);
    if id == 0 {
        own.push(cmd(app, "component.from_bodies", "Create Components from Bodies").with(json!({ "bodies": names })).on(!bodies.is_empty()));
    }
    if let Some(link) = doc.links.get(&id).filter(|link| link.is_design()) {
        own.push(act("ui.relinkSource", "Relink Source (All Instances)…", "update").with(json!({"component": id})));
        let configuration_target =
            occurrence.or_else(|| occ.filter(|_| doc.occurrences.iter().filter(|o| o.component == id).take(2).count() == 1).map(|o| o.id));
        if !link.path.is_empty()
            && let Some(occurrence) = configuration_target
        {
            own.push(act("ui.changeConfiguration", "ui.change_link_configuration", "edit").with(json!({"component": id, "occurrence": occurrence})));
        }
        own.push(cmd(app, "component.break_link", "Break Link").with(json!({ "component": id })));
        own.push(act("ui.relinkSourceNames", "Relink Source and Use Its Names…", "update").with(json!({"component": id})));
        // How the link keeps a design that has components: all in one, or as a subassembly
        // whose occurrences are each rigid or flexible. As Ground does, the component's menu
        // asks its first occurrence.
        let first = doc.occurrence_of(id).map_or(0, |o| o.id);
        if let Some((label, params)) = crate::linked_source::link_mode_item(doc, id, first) {
            own.push(cmd(app, "component.link_mode", label).with(params));
        }
    } else if id != 0 {
        // Offered even when the component can't go, greyed out with the reason (#18623).
        own.push(act("ui.extractComponent", "Extract to File…", "export").with(json!({"component": id})).off_because(extract_refusal(app, id)));
        // With components inside it, the link can keep them here too (#30404).
        if doc.occurrences.iter().any(|o| o.parent == id) {
            own.push(
                act("ui.extractComponentKeep", "ui.extract_component_keep", "export")
                    .with(json!({"component": id}))
                    .off_because(extract_refusal(app, id)),
            );
        }
        // The part file of a Linked design (`.scprt`), offered only at the top of the design.
        if doc.components.iter().any(|c| c.id == id && c.parent == 0) {
            own.push(act("ui.savePartFile", "Save as Part File…", "export").with(json!({"component": id})).off_because(extract_refusal(app, id)));
        }
    }
    if id == 0 {
        own.push(act("ui.splitPartFiles", "Split into Part Files", "export").off_because(crate::linked_source::split_refusal(app)));
    }
    own.push(Item::sep());
    own.push(
        act("ui.appearance", "Appearance", "appearance")
            .key(&key_of(app, "appearance.assign"))
            .with(if id == 0 { json!({ "bodies": names }) } else { json!({"component": id}) })
            .on(id != 0 || !bodies.is_empty()),
    );
    own.push(act("ui.material", "Physical Material", "material").with(json!({ "bodies": selected_names })).on(has_selected_bodies));
    if !several && !crate::render_workspace::active(app) {
        own.push(identification_color_item(app, json!({"component": id}), doc.identification_component(id)));
    }
    if id != 0 {
        own.push(cmd(app, "component.cycle_color", "Cycle Component Color").with(json!({"component": id})));
        // The way back from a colour of its own, which the Browser marks the component with
        // (#16677): the automatic colour, which only Component Colors shows.
        own.push(
            cmd(app, "component.set_color", "Automatic Component Color")
                .with(json!({"component": id}))
                .on(doc.components.iter().any(|c| c.id == id && c.identification_color.is_some())),
        );
    }
    own.push(Item::sep());
    own.push(act("ui.rename", "Rename", "rename").key("F2").with(json!({ "component": id })));
    own.push(act("ui.properties", "Properties", "mass_properties").with(json!({ "component": id })));
    if id != 0 {
        own.push(act("ui.partProperties", "ui.part_properties", "settings").with(json!({ "component": id })));
    } else {
        own.push(act("ui.designProperties", "Design Properties", "settings"));
    }
    v.push(group(if id == 0 { "Design" } else { "Component" }, "component", own));
    v.push(group(
        "Export",
        "export",
        vec![
            // The component names the exported file only while it is exported alone. The top row
            // is the whole design: no bodies named, so it writes what File > Export does, a STEP
            // assembly where there are components (#31156).
            act("ui.export", "Export…", "export")
                .with(if several {
                    json!({ "bodies": selected_names })
                } else if id == 0 {
                    json!({ "bodies": [], "component": id })
                } else {
                    json!({ "bodies": names, "component": id })
                })
                .on(has_selected_bodies),
            act("ui.saveMesh", "Save As Mesh", "export").with(json!({ "bodies": selected_names })).on(has_selected_bodies),
            act("ui.sendToSlicer", "Send to Slicer", "export")
                .with(json!({ "bodies": selected_names }))
                .on(has_selected_bodies && crate::dialogs_save_mesh::available(app)),
        ],
    ));
    v.push(Item::sep());
    // The clipboard, then Delete, in the same place for the design and its components (the design
    // is copied as a saved design to link, and is neither cut nor deleted).
    if id == 0 {
        v.push(act("ui.copyDesign", "Copy", "copy").key(&crate::ui_kit::chord_label("Ctrl+C")));
    } else {
        v.push(act("ui.cut", "Cut", "cut").key(&crate::ui_kit::chord_label("Ctrl+X")).on(crate::edit_clipboard::can_cut(app)));
        v.push(act("ui.copy", "Copy", "copy").key(&crate::ui_kit::chord_label("Ctrl+C")).on(crate::edit_clipboard::something_to_copy(app)));
    }
    v.push(act("ui.paste", "Paste", "paste").key(&crate::ui_kit::chord_label("Ctrl+V")).with(into.clone()).on(pastes_here));
    v.push(
        act("ui.pasteNew", "Paste New", "paste")
            .key(&crate::ui_kit::chord_label("Ctrl+Shift+V"))
            .with(into.clone())
            .on(pastes_here && crate::edit_clipboard::pasting_components(app)),
    );
    if id != 0 {
        v.push(act("ui.delete", "Delete", "delete").key("Del").with(json!({ "occurrences": [occ.map(|o| o.id)] })).on(occ.is_some()));
    }
    v.push(collision_menu(app, json!({ "component": id })));
    v.push(Item::sep());
    v.push(
        act(if hidden { "ui.show" } else { "ui.hide" }, "Show/Hide", "eye")
            .key("V")
            .with(json!({ "bodies": visibility_bodies }))
            .on(!visibility_bodies.is_empty()),
    );
    crate::opacity_menu::add(app, &mut v, &crate::opacity_menu::Targets::bodies(visibility_bodies));
    // On a component, the bodies in it (#42087); on the design, every body.
    let first = doc.first_path(id);
    if id == 0 || first.is_empty() {
        if bodies_hidden(app) {
            v.push(act("ui.showAllBodies", "Show All Bodies", "eye"));
        }
    } else {
        // On a row among several picked components, every placement of each, as Show/Hide reaches them.
        let paths = if several { picked.iter().flat_map(|c| doc.component_placement_paths(*c).unwrap_or_default()).collect() } else { vec![first] };
        v.extend(show_bodies_in(app, &paths));
    }
    if id == 0 {
        v.push(cmd(app, "browser.visibility", app.tr("ui.hide_all_sketches")).with(json!({ "folder": "sketches", "visible": false })));
        // The matching way back at the same scope, shown when a sketch is hidden (#31115).
        if sketches_hidden(app) {
            v.push(cmd(app, "browser.visibility", tr!(app, "ui.show_all_sketches")).with(json!({ "folder": "sketches", "visible": true })));
        }
    }
    if let Some(item) = isolate_component_item(app, id, &bodies) {
        v.push(item);
    }
    v.push(zoom_item(bodies.iter().map(|name| Sel::Body { name: name.clone() }).collect(), !bodies.is_empty()));
    v.push(Item::sep());
    // New Group makes a group for this component's bodies; no group holds components. With several
    // components selected, this one among them, it is left out: there it read as a way to group
    // the selection, and added an empty group to this component instead (#27732).
    if id != 0 && picked.contains(&id) {
        delete_selected(app, &mut v);
    }
    let mut organize = Vec::new();
    if !several {
        organize.push(act("ui.newGroup", "New Group", "folder").with(json!({ "component": id })));
    }
    if id != 0 {
        // Keep the component in the design but leave its features out of the History bar (#10393).
        let hidden = doc.component_history_hidden(id);
        organize.push(
            cmd(
                app,
                if hidden { "component.show_history" } else { "component.hide_history" },
                if hidden { "Show its History" } else { "Hide its History" },
            )
            .with(json!({ "component": id })),
        );
    }
    if let Some(path) = path.or_else(|| (id == 0).then_some(&[][..])) {
        placement_order_items(app, path, &mut organize);
    }
    organize.push(Item::sep());
    if id == 0 {
        organize.push(cmd(app, "browser.expand_all", "Expand All").with(json!({ "component": id })));
        organize.push(cmd(app, "browser.expand_visible", "Expand All Visible").with(json!({ "component": id })));
        organize.push(cmd(app, "browser.collapse_all", "Collapse All").with(json!({ "component": id })));
    } else {
        // A component folds its own branch; Collapse All still rolls up the whole tree, every
        // placement at every level, as it does from the design row (#11866).
        organize.push(cmd(app, "browser.expand_all", "Expand Below").with(json!({ "component": id })));
        organize.push(cmd(app, "browser.expand_visible", "Expand Visible Below").with(json!({ "component": id })));
        organize.push(cmd(app, "browser.collapse_all", "Collapse Below").with(json!({ "component": id })));
        organize.push(cmd(app, "browser.collapse_all", "Collapse All").with(json!({})));
    }
    v.push(group("Organize", "folder", organize));
    v
}

/// A projection's menu (its row under the sketch): update it where its source is now, freeze
/// or resume it, show or hide it, switch its curves between profile and construction lines,
/// remove it, or break it into normal geometry.
fn sketch_link_items(app: &SolveApp, sketch: u64, link: &str) -> Vec<Item> {
    let Ok(sk) = app.session.doc.sketch(sketch) else { return Vec::new() };
    let Some(l) = sk.link(link) else { return Vec::new() };
    let editing = app.session.active_sketch == Some(sketch);
    let curves: Vec<String> = sk.link_curves(link).iter().filter_map(|c| sk.curves.get(*c)).map(|c| c.id.clone()).collect();
    let one = json!({"sketch": sketch, "link": link});
    let mut v = vec![
        cmd(app, "sketch.update_references", "Update References").with(json!({"sketch": sketch})),
        if l.frozen {
            cmd(app, "sketch.resume_link", "Resume Link").with(one.clone())
        } else {
            cmd(app, "sketch.freeze_link", "Freeze Link").with(one.clone())
        },
        cmd(app, "sketch.link_visibility", if l.hidden { "Show" } else { "Hide" }).with(json!({"sketch": sketch, "link": link, "visible": l.hidden})),
    ];
    // A lost projection (as the model shows it) takes a new source, picked in the model.
    let lost = app.session.model.result(sketch).and_then(|r| r.state.sketch(sketch)).and_then(|ss| ss.sketch.link(link).map(|l| l.lost));
    if lost.unwrap_or(l.lost) {
        v.insert(0, act("ui.repairLink", "Repair Link…", "project").with(json!({"link": link})).on(editing));
    }
    // Line type and Break Link work on the sketch being edited.
    v.push(cmd(app, "sketch.construction", "Normal/Construction").with(json!({"curves": curves})).on(editing && !curves.is_empty()));
    v.push(Item::sep());
    v.push(cmd(app, "sketch.remove_link", "Remove Projection").with(one));
    v.push(cmd(app, "sketch.break_link", "Break Link").with(json!({"link": link})).on(editing));
    v
}

/// A group's row in the Browser: Group Properties opens its sketch if need be; the others work on the
/// sketch being edited. Delete Group deletes its members, which takes the group and its axis (an
/// open group is closed first, so the curves drawn in it go too).
fn sketch_group_row_items(app: &SolveApp, sketch: u64, group: &str) -> Vec<Item> {
    let Ok(sk) = app.session.doc.sketch(sketch) else { return Vec::new() };
    let Some(b) = sk.groups.iter().find(|b| b.id == group) else { return Vec::new() };
    let editing = app.session.active_sketch == Some(sketch);
    let mut v = Vec::new();
    if editing {
        for pattern in &sk.patterns {
            if !sk.is_closed_group_pattern(&pattern.id)
                && (pattern.groups.iter().any(|g| g == group)
                    || pattern.instances.iter().any(|i| i.groups.iter().any(|(s, c)| s == group || c == group)))
            {
                let icon = match pattern.kind {
                    solidcraft_engine::sketch::SketchPatternKind::Rectangular { .. } => "sketch_rect_pattern",
                    solidcraft_engine::sketch::SketchPatternKind::Circular { .. } => "sketch_circ_pattern",
                };
                v.push(act("ui.editSketchPattern", "Edit Sketch Pattern", icon).with(json!({"pattern": pattern.id})));
            }
        }
    }
    v.extend(group_items(app, sketch, group, editing));
    v.push(Item::sep());
    v.push(cmd(app, "sketch.delete", "Delete Group").with(json!({"entities": b.curves})).on(editing));
    v
}

/// Group Properties, Edit Group Contents (Close Group while it is open), Select Group, Show or Hide its
/// constraints and dimensions, and Ungroup for group `group` of `sketch`.
fn group_items(app: &SolveApp, sketch: u64, group: &str, editing: bool) -> Vec<Item> {
    let one = json!({"sketch": sketch, "group": group});
    let sk = app.session.doc.sketch(sketch).ok();
    let found = sk.and_then(|sk| sk.groups.iter().find(|b| b.id == group));
    let open = found.is_some_and(|b| b.is_open());
    let is_copy = sk.is_some_and(|sk| sk.pattern_copy_group(group).is_some());
    let shown = found.is_some_and(|b| b.show_held);
    let mut show = cmd(app, "sketch.group.properties", if shown { "Hide Constraints and Dimensions" } else { "Show Constraints and Dimensions" })
        .with(json!({"sketch": sketch, "group": group, "show_constraints": !shown}))
        .on(editing);
    show.icon = "dimension".into();
    let contents = if open {
        act("ui.closeGroup", "Close Group", "c_group").with(one.clone()).on(editing)
    } else {
        act("ui.editContents", "Edit Group Contents", "c_group").with(one.clone()).on(!is_copy)
    };
    vec![
        act("ui.groupProperties", "Group Properties", "c_group").with(one.clone()).on(!open && !is_copy),
        contents,
        act("ui.selectGroup", "Select Group", "c_group").with(one).on(editing),
        show,
        cmd(app, "sketch.group.ungroup", "Ungroup").with(json!({"group": group})).on(editing),
    ]
}

/// The links (projections, not text) owning the selected sketch entities.
fn selected_links(sk: &solidcraft_engine::sketch::Sketch, ents: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in ents {
        let link = sk
            .curves
            .iter()
            .find(|c| c.id == *e)
            .and_then(|c| c.link.clone())
            .or_else(|| sk.points.iter().find(|p| p.id == *e).and_then(|p| p.link.clone()));
        if let Some(link) = link.filter(|l| sk.link(l).is_some_and(|l| l.kind != solidcraft_engine::sketch::LinkKind::Text))
            && !out.contains(&link)
        {
            out.push(link);
        }
    }
    out
}

/// Explode Text (#1842): the selected text's outlines become normal sketch lines, arcs and
/// curves, no longer tied to the text, so they can be picked, trimmed and edited one by one.
fn explode_text(app: &SolveApp) -> Option<Item> {
    let link = crate::sketch_text::selected_link(app)?;
    Some(cmd(app, "sketch.break_link", "Explode Text").with(json!({ "link": link })))
}

/// Break Link (#10417): projected geometry among the selection (a model edge or vertex, another
/// sketch's curve) becomes normal sketch geometry, which Trim, drags and dimensions change like
/// any other. Messages already send people here ("use Break Link on it"); text has Explode Text.
fn break_link(app: &SolveApp, sk: &solidcraft_engine::sketch::Sketch, ents: &[String]) -> Option<Item> {
    let projected = |link: Option<&String>| {
        link.and_then(|l| sk.link(l)).is_some_and(|l| !matches!(l.source, solidcraft_engine::sketch::LinkSource::Text { .. }))
    };
    let linked: Vec<&str> = ents
        .iter()
        .filter_map(|id| match sk.curves.iter().find(|c| &c.id == id) {
            Some(c) => projected(c.link.as_ref()).then_some(c.id.as_str()),
            None => sk.resolve_point(id).and_then(|i| sk.points.get(i)).filter(|p| projected(p.link.as_ref())).map(|p| p.id.as_str()),
        })
        .collect();
    (!linked.is_empty()).then(|| cmd(app, "sketch.break_link", "Break Link").with(json!({ "entities": linked })))
}

fn alignment_items(selection: &[Sel]) -> Vec<Item> {
    // A selected constraint glyph does not change which sketch points alignment takes.
    let geometry: Vec<_> = selection.iter().filter(|s| !matches!(s, Sel::SketchConstraint { .. })).cloned().collect();
    let Some(points) = crate::selection::alignment_points(&geometry) else { return Vec::new() };
    vec![
        act("ui.horizontalConstraint", "Horizontal Constraint", "c_hv")
            .with(json!({"points": points, "mode": "horizontal", "if_redundant": "refuse"})),
        act("ui.verticalConstraint", "Vertical Constraint", "c_hv").with(json!({"points": points, "mode": "vertical", "if_redundant": "refuse"})),
    ]
}

/// Selected letters can span several text links in one group. A crossing line
/// splits a letter into profiles but never determines which group owns it.
fn selected_letter_group<'a>(app: &SolveApp, ss: &'a solidcraft_engine::doc::SolvedSketch) -> Option<&'a str> {
    let mut group = None;
    let mut letters = std::collections::HashSet::new();
    for selection in &app.session.selection {
        let Sel::Profile { sketch, index } = selection else { return None };
        if *sketch != ss.feature {
            return None;
        }
        if letters.contains(index) {
            continue;
        }
        let owner = ss
            .profiles
            .get(*index)?
            .curve_ids()
            .iter()
            .filter(|id| ss.sketch.curve_index(id).is_some_and(|ci| ss.sketch.is_text_curve(ci)))
            .find_map(|id| ss.sketch.group_of(id))?;
        if group.is_some_and(|id| id != owner.id.as_str()) {
            return None;
        }
        group = Some(owner.id.as_str());
        letters.extend(crate::sketch_text::text_profiles(&app.session, *sketch, *index)?);
    }
    group
}

/// Sketch entity items: construction, fix, delete, dimension and the constraints the selection
/// can take.
fn sketch_entity_items(app: &SolveApp) -> Vec<Item> {
    use solidcraft_engine::sketch::{ConstraintKind, CurveKind};
    let Some(sid) = app.session.active_sketch else { return Vec::new() };
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = st.sketch(sid) else { return Vec::new() };
    if app.session.selection.iter().any(|sel| matches!(sel, Sel::SketchMidpoint { .. })) {
        // A midpoint with a point or curve can also be made coincident with it (#10311).
        let coincident = crate::selection::coincident_operands(&app.session.selection)
            .map(|operands| cmd(app, "sketch.constraint.coincident", "Coincident").with(operands));
        return coincident.into_iter().chain(alignment_items(&app.session.selection)).collect();
    }
    let mut lines = Vec::new();
    let mut rounds = Vec::new();
    let mut curves = Vec::new();
    let mut points = Vec::new();
    // Selection order: a two-entity constraint keeps the first and moves the second.
    let mut picked: Vec<String> = Vec::new();
    for s in &app.session.selection {
        match s {
            Sel::SketchCurve { id, sketch } if sketch.is_none_or(|s| s == sid) => {
                picked.push(id.clone());
                curves.push(id.clone());
                match ss.sketch.curve_index(id).and_then(|i| ss.sketch.curves.get(i)).map(|c| &c.kind) {
                    Some(CurveKind::Line { .. }) => lines.push(id.clone()),
                    Some(CurveKind::Circle { .. } | CurveKind::Arc { .. }) => rounds.push(id.clone()),
                    _ => {}
                }
            }
            Sel::SketchPoint { id } => {
                picked.push(id.clone());
                points.push(id.clone());
            }
            _ => {}
        }
    }
    // Dimensions (#320): a selected dimension switches between driving and driven through the
    // engine's `sketch.toggle_driven`, which takes one constraint, so the item appears for a
    // single selected dimension. Non-dimension constraints (coincident, tangent, ...) have no
    // driven state and get no item.
    let dims: Vec<String> = app
        .session
        .selection
        .iter()
        .filter_map(|s| match s {
            Sel::SketchConstraint { id } => Some(id.clone()),
            _ => None,
        })
        .filter(|id| ss.sketch.constraints.iter().any(|c| &c.id == id && c.kind.value().is_some()))
        .collect();
    let mut v = Vec::new();
    if curves.is_empty() && points.is_empty() {
        if dims.len() == 1 {
            v.push(cmd(app, "sketch.toggle_driven", "Toggle Driven Dimension").with(json!({ "constraint": dims[0] })));
            // A driven dimension without a name gets one here, so another sketch can use what it
            // measures (#28554).
            if crate::dim_view::unnamed_driven(app, &dims[0]) {
                v.push(act("ui.nameDimension", tr!("ui.name_dimension"), "rename").with(json!({ "constraint": dims[0] })));
            }
            // A circle's, an arc's or a round's radius or diameter switches to the other one (#7499).
            let round = |c: usize| ss.sketch.curves.get(c).is_some_and(|c| c.kind.is_round());
            // So does a distance from a construction line, centreline or axis (#20660).
            let reference = |l: usize| {
                ss.sketch.curves.get(l).is_some_and(|c| {
                    matches!(c.kind, CurveKind::Line { .. })
                        && (c.construction
                            || c.centerline
                            || c.link.as_deref().and_then(|k| ss.sketch.link(k)).is_some_and(|k| {
                                matches!(
                                    k.source,
                                    solidcraft_engine::sketch::LinkSource::Axis { .. }
                                        | solidcraft_engine::sketch::LinkSource::ConstructionAxis { .. }
                                        | solidcraft_engine::sketch::LinkSource::SketchAxis { .. }
                                )
                            }))
                })
            };
            if ss.sketch.constraints.iter().any(|k| {
                k.id == dims[0]
                    && match k.kind {
                        ConstraintKind::Radius { c, .. } | ConstraintKind::Diameter { c, .. } => round(c),
                        ConstraintKind::PointLineDistance { l, .. } => reference(l),
                        ConstraintKind::LinearDiameter { .. } => true,
                        _ => false,
                    }
            }) {
                v.push(cmd(app, "sketch.toggle_diameter", "Toggle Radius / Diameter").with(json!({ "constraint": dims[0] })));
            }
        }
        if app.session.selection.iter().any(|s| matches!(s, Sel::SketchConstraint { .. })) {
            v.push(act("ui.delete", "Delete", "delete").key("Del"));
            v.push(Item::sep());
        }
        if let Some(group) = selected_letter_group(app, ss) {
            v.extend(group_items(app, sid, group, true));
        }
        if let Some(entity) = crate::sketch_text::selected_entity(app) {
            let in_group = ss.sketch.group_of(&entity);
            if !in_group.is_some_and(|g| !g.is_open()) {
                v.push(cmd(app, "sketch.edit_text", "Edit Text"));
                v.extend(explode_text(app));
            }
            if in_group.is_none() {
                v.push(cmd(app, "sketch.group.make", "Make Group"));
            }
        }
        v.push(cmd(app, "sketch.line", "Line"));
        v.push(cmd(app, "sketch.rectangle.two_point", "Rectangle"));
        v.push(cmd(app, "sketch.circle.center", "Circle"));
        v.push(cmd(app, "sketch.dimension", "Sketch Dimension"));
        v.push(Item::sep());
        v.push(act("ui.paste", "Paste", "paste").key(&crate::ui_kit::chord_label("Ctrl+V")).on(crate::edit_clipboard::can_paste_sketch(app)));
        v.push(
            act("ui.pasteInPlace", "Paste in Place", "paste")
                .key(&crate::ui_kit::chord_label("Ctrl+Shift+V"))
                .on(crate::edit_clipboard::can_paste_sketch(app)),
        );
        return v;
    }
    let ents: Vec<String> = curves.iter().chain(points.iter()).cloned().collect();
    for pattern in &ss.sketch.patterns {
        if ss.sketch.is_closed_group_pattern(&pattern.id) {
            continue;
        }
        if ents.iter().any(|id| pattern.contains(id))
            || app.session.selection.iter().filter_map(|sel| crate::sketch_modify_ui::point_id(&app.session, sel)).any(|id| pattern.contains(id))
        {
            let icon = match pattern.kind {
                solidcraft_engine::sketch::SketchPatternKind::Rectangular { .. } => "sketch_rect_pattern",
                solidcraft_engine::sketch::SketchPatternKind::Circular { .. } => "sketch_circ_pattern",
            };
            v.push(act("ui.editSketchPattern", "Edit Sketch Pattern", icon).with(json!({"pattern":pattern.id})));
        }
    }
    // The group of the selected members, axis line, or text entity (when members of more than one
    // group are selected, offer the first group's items once).
    let text_entity = crate::sketch_text::selected_entity(app);
    let mut touched_groups = Vec::new();
    for g in curves.iter().filter_map(|c| ss.sketch.group_of(c)).chain(text_entity.as_deref().and_then(|e| ss.sketch.group_of(e))) {
        if !touched_groups.iter().any(|old: &&solidcraft_engine::sketch::SketchGroup| old.id == g.id) {
            touched_groups.push(g);
        }
    }
    let any_group = !touched_groups.is_empty();
    let in_group = touched_groups.first().copied();
    if let Some(group) = in_group {
        v.extend(group_items(app, sid, &group.id, true));
    }
    if !touched_groups.iter().any(|g| !g.is_open()) && text_entity.is_some() {
        v.push(cmd(app, "sketch.edit_text", "Edit Text"));
        v.extend(explode_text(app));
    }
    // Break Link belongs with the projection's actions; a selection that has none keeps
    // the menu as it is.
    if selected_links(&ss.sketch, &ents).is_empty() {
        v.extend(break_link(app, &ss.sketch, &ents));
    }
    if let Some(curve) = crate::sketch_modify_ui::selected_equation(app) {
        v.push(act("ui.editEquationCurve", "Edit Equation Curve", "equation_curve").with(json!({ "curve": curve })));
    }
    // An offset curve is a link of the sketch (#22414): its dialog reopens with the link's values.
    if let Some(link) = crate::dialogs_offset_curve::selected(app) {
        v.push(act("ui.editOffsetCurve", "Edit Offset Curve", "surface_offset_curve").with(json!({ "link": link })));
    }
    // A helix is a link of the sketch too: its dialog reopens with the link's values.
    if let Some(link) = crate::dialogs_helix::selected(app) {
        v.push(act("ui.editHelix", "ui.edit_helix", "helix").with(json!({ "link": link })));
    }
    v.push(cmd(app, "sketch.move", "Move/Copy"));
    v.push(cmd(app, "sketch.transform", "Transform"));
    // Points switch too (#18448): a construction point is reference geometry a Hole leaves out.
    // The origin is the sketch's own and is not offered.
    let construction_points: Vec<&str> =
        app.session.selection.iter().filter_map(|sel| crate::sketch_modify_ui::point_id(&app.session, sel)).filter(|id| *id != "origin").collect();
    if !curves.is_empty() || !construction_points.is_empty() {
        let mut params = json!({});
        if !curves.is_empty() {
            params["curves"] = json!(curves);
        }
        if !construction_points.is_empty() {
            params["points"] = json!(construction_points);
        }
        v.push(cmd(app, "sketch.construction", "Normal / Construction").with(params));
    }
    // Centerlines and infinite lines (#1359, #24827): the selected lines switch together, so the
    // menu offers the same line types as the sketch panel's Line Type buttons.
    let lines: Vec<String> = curves
        .iter()
        .filter(|id| {
            ss.sketch
                .curve_index(id)
                .and_then(|i| ss.sketch.curves.get(i))
                .is_some_and(|c| matches!(c.kind, solidcraft_engine::sketch::CurveKind::Line { .. }))
        })
        .cloned()
        .collect();
    if !lines.is_empty() {
        v.push(cmd(app, "sketch.centerline", "Centerline").with(json!({ "curves": lines })));
        v.push(cmd(app, "sketch.infinite", "Infinite Line").with(json!({ "curves": lines })));
    }
    // Curves in no group (or any curve of a text or sketch pattern) can make one: Make Group as
    // the ribbon starts it, with the selection.
    if !any_group
        && (curves.len() >= 2
            || curves
                .iter()
                .any(|c| ss.sketch.curve_index(c).is_some_and(|i| ss.sketch.is_text_curve(i)) || ss.sketch.patterns.iter().any(|p| p.owns_curve(c))))
    {
        v.push(cmd(app, "sketch.group.make", "Make Group"));
    }
    // #20317: lines joined end to end on one straight line become one. The whole selection goes,
    // so an arc in it is refused rather than left out.
    if lines.len() >= 2 {
        v.push(cmd(app, "sketch.merge_lines", "Merge Lines").with(json!({ "curves": curves })));
    }
    // Projected geometry: the whole projection, or just the selected members (Delete).
    let links = selected_links(&ss.sketch, &ents);
    if !links.is_empty() {
        let frozen = links.iter().all(|l| ss.sketch.link(l).is_some_and(|l| l.frozen));
        let p = json!({"links": links});
        v.push(Item::heading("Projection"));
        v.push(cmd(app, "sketch.update_references", "Update References").with(json!({"sketch": sid})));
        v.push(if frozen { cmd(app, "sketch.resume_link", "Resume Link") } else { cmd(app, "sketch.freeze_link", "Freeze Link") }.with(p.clone()));
        if let [link] = links.as_slice()
            && ss.sketch.link(link).is_some_and(|l| l.lost)
        {
            v.push(act("ui.repairLink", "Repair Link…", "project").with(json!({"link": link})));
        }
        v.push(cmd(app, "sketch.link_visibility", "Hide Projection").with(json!({"links": links, "visible": false})));
        v.push(cmd(app, "sketch.remove_link", "Remove Projection").with(p));
        // Break Link frees every member of the projection, not only the ones selected.
        let partial = links.iter().any(|l| ss.sketch.link_curves(l).iter().filter_map(|c| ss.sketch.curves.get(*c)).any(|c| !ents.contains(&c.id)));
        v.push(cmd(app, "sketch.break_link", if partial { "Break Link (whole projection)" } else { "Break Link" }).with(json!({"entities": ents})));
        v.push(Item::sep());
    }
    if curves.len() == 1 && ss.sketch.offset_distance(&curves[0]).is_some() {
        v.push(cmd(app, "sketch.offset.break", "Break Offset Association").with(json!({"curve":curves[0]})));
    }
    // #6533: a fit point on a fit point spline, where the menu was opened over it.
    if let [curve] = curves.as_slice()
        && ss
            .sketch
            .curve_index(curve)
            .and_then(|i| ss.sketch.curves.get(i))
            .is_some_and(|c| matches!(c.kind, CurveKind::Spline { control: false, .. }))
        && let Some(at) = menu_sketch_point(app, &ss.plane)
    {
        v.push(cmd(app, "sketch.spline.insert_point", "Add Spline Point").with(json!({"curve": curve, "at": [at.x, at.y]})));
    }
    // #8224: any spline of the sketch's own runs the other way.
    if let [curve] = curves.as_slice()
        && ss
            .sketch
            .curve_index(curve)
            .and_then(|i| ss.sketch.curves.get(i))
            .is_some_and(|c| matches!(c.kind, CurveKind::Spline { .. }) && c.link.is_none())
    {
        v.push(cmd(app, "sketch.spline.reverse", "Reverse Spline Direction").with(json!({ "curve": curve })));
    }
    if let [curve] = curves.as_slice()
        && ss
            .sketch
            .curve_index(curve)
            .and_then(|index| ss.sketch.curves.get(index))
            .is_some_and(|c| c.link.is_none() && matches!(c.kind, CurveKind::Spline { control: true, .. }))
        && !ss.sketch.curves.iter().any(|c| c.spline_control_polygon_of.as_deref() == Some(curve.as_str()))
    {
        v.push(cmd(app, "sketch.spline.control_polygon", tr!("cmd.sketch_spline_control_polygon")).with(json!({ "curve": curve })));
    }
    // #6502: a selected fit point spline shows its tangent handles and a drag stores them; the
    // spline, or one of its tangent guides, puts edited handles back where they started.
    if let [curve] = curves.as_slice()
        && let Some(c) = ss.sketch.curve_index(curve).and_then(|i| ss.sketch.curves.get(i))
        && let Some(spline) = match &c.kind {
            CurveKind::Spline { handles, .. } if !handles.is_empty() => Some(c.id.clone()),
            _ => c.spline_handle_of.clone(),
        }
    {
        v.push(cmd(app, "sketch.spline.reset_handles", "Reset Tangent Handles").with(json!({ "curve": spline })));
    }
    // #10783: a point of one spline of the sketch's own, alone, comes out of that spline.
    if let ([], [point]) = (curves.as_slice(), points.as_slice())
        && let Some(at) = ss.sketch.resolve_point(point)
        && let [spline] = ss
            .sketch
            .curves
            .iter()
            .filter(|c| c.link.is_none() && matches!(&c.kind, CurveKind::Spline { pts, .. } if pts.contains(&at)))
            .collect::<Vec<_>>()
            .as_slice()
    {
        v.push(cmd(app, "sketch.spline.remove_point", "Remove Spline Point").with(json!({ "curve": spline.id, "point": point })));
    }
    // #8131: a point that curves share, or that a coincident constraint holds, alone, detaches
    // here too, not only from the badge that shows beside it while one of its curves is
    // selected. Each click detaches one curve, the last drawn, and moves its end 10 px along it
    // so the gap shows. An offset's output is passed over, as `sketch.detach_point` refuses it.
    if let ([], [point]) = (curves.as_slice(), points.as_slice())
        && let Some(pi) = ss.sketch.resolve_point(point)
        && let Some(curve) = ss.sketch.curves.iter().enumerate().rev().find_map(|(ci, c)| {
            (!ss.sketch.is_linked_curve(ci)
                && ss.sketch.group_refusal(&c.id).is_none()
                && !ss.sketch.offsets.iter().any(|o| o.outputs.iter().any(|id| id == &c.id))
                && !ss.sketch.is_freeform_offset_output(&c.id)
                && crate::sketch_tools::point_is_detachable_for_curve(&ss.sketch, ci, pi))
            .then(|| c.id.clone())
        })
    {
        let mut params = json!({ "curve": curve, "point": point });
        if let Some(rect) = app.viewport.rect
            && let Some(px_per_mm) = crate::sketch_tools::sketch_px_per_mm(&ss.plane, &crate::viewport::projection(app, rect))
        {
            params["distance"] = json!(10.0 / f64::from(px_per_mm.max(1e-3)));
        }
        v.push(cmd(app, "sketch.detach_point", "Detach Sketch Point").with(params));
    }
    // Projected geometry is fixed by its source already.
    let projected = ents.iter().all(|e| {
        ss.sketch.curve_index(e).map_or_else(
            || ss.sketch.point_index(e).is_some_and(|i| ss.sketch.points.get(i).is_some_and(|p| p.link.is_some())),
            |c| ss.sketch.is_linked_curve(c),
        )
    });
    v.push(act("ui.fix", "Fix/Unfix", "c_fix").with(json!({ "entities": ents })).on(!projected));
    // The clipboard beside Delete, as in every menu.
    v.push(act("ui.cut", "Cut", "cut").key(&crate::ui_kit::chord_label("Ctrl+X")));
    v.push(act("ui.copy", "Copy", "copy").key(&crate::ui_kit::chord_label("Ctrl+C")));
    v.push(act("ui.paste", "Paste", "paste").key(&crate::ui_kit::chord_label("Ctrl+V")).on(crate::edit_clipboard::can_paste_sketch(app)));
    v.push(
        act("ui.pasteInPlace", "Paste in Place", "paste")
            .key(&crate::ui_kit::chord_label("Ctrl+Shift+V"))
            .on(crate::edit_clipboard::can_paste_sketch(app)),
    );
    v.push(act("ui.delete", "Delete", "delete").key("Del"));
    let mut dimension = json!({ "entities": ents });
    crate::dim_view::ellipse_as_before(app.preferences.ellipse_axes, &mut dimension);
    v.push(cmd(app, "sketch.dimension", "Sketch Dimension").with(dimension).on(ents.len() <= 2));
    // One arc alone: Sketch Dimension gives its radius, this its length along the curve (#6039).
    if let [arc] = ents.as_slice()
        && ss.sketch.curve_index(arc).and_then(|i| ss.sketch.curves.get(i)).is_some_and(|c| matches!(c.kind, CurveKind::Arc { .. }))
    {
        // D is Sketch Dimension's key, which gives the radius: this row has no key of its own (#31378).
        let mut length = cmd(app, "sketch.dimension", "Arc Length Dimension").with(json!({ "entities": [arc], "type": "arc_length" }));
        length.shortcut.clear();
        v.push(length);
    }
    if curves.len() == 1
        && points.is_empty()
        && dims.is_empty()
        && let Some(cid) = crate::dim_view::single_radial_dimension(&ss.sketch, &curves[0])
    {
        v.push(cmd(app, "sketch.toggle_diameter", "Toggle Radius / Diameter").with(json!({ "constraint": cid })));
    }
    // The constraints whose commands take this selection (`CommandSpec::for_selection`, #5501).
    // Fix/Unfix has its own row above. The rules read only the selection's sketch geometry: a
    // box that also took constraint icons still offers what its lines and points take.
    let geometry: Vec<Sel> = app.session.selection.iter().filter(|s| !matches!(s, Sel::SketchConstraint { .. })).cloned().collect();
    let n = ents.len();
    let (l, p) = (lines.len(), points.len());
    // Points, or a point and a line, align horizontally or vertically: one row for each.
    let mut align = Vec::new();
    if p >= 2 && p == n {
        align.extend(alignment_items(&geometry));
    }
    if p == 1
        && l == 1
        && n == 2
        && let Some(points) = crate::tools::point_line_points(&ss.sketch, &json!(points[0]), &lines[0])
    {
        // #617: the point can also be aligned with the line (a circle's centre with a square's edge).
        align.push(
            act("ui.horizontalConstraint", "Horizontal Constraint", "c_hv")
                .with(json!({"points": points, "mode": "horizontal", "if_redundant": "refuse"})),
        );
        align.push(
            act("ui.verticalConstraint", "Vertical Constraint", "c_hv").with(json!({"points": points, "mode": "vertical", "if_redundant": "refuse"})),
        );
    }
    let mut c: Vec<Item> = solidcraft_engine::command_specs()
        .into_iter()
        .filter(|spec| spec.tab == "SKETCH" && spec.panel == "CONSTRAINTS" && spec.id != "sketch.constraint.fix")
        // Points, or a point and a line, have their own Horizontal and Vertical rows (`align`).
        .filter(|spec| {
            align.is_empty()
                || !matches!(spec.id, "sketch.constraint.horizontal_vertical" | "sketch.constraint.horizontal" | "sketch.constraint.vertical")
        })
        .filter(|spec| spec.selection.is_some() && spec.disabled_refusal(&app.session).is_none())
        .filter_map(|spec| {
            solidcraft_engine::sketch_selection::params_for(spec.id, &app.session, &geometry).map(|params| cmd(app, spec.id, spec.label).with(params))
        })
        .collect();
    c.extend(align);
    // The rows this menu had before #5501 keep their order; the ones it adds follow, in
    // toolbar order.
    let before = legacy_constraint_order(l, rounds.len(), p, curves.len(), n);
    let rank = |item: &Item| before.iter().position(|id| *id == item.id.as_str()).unwrap_or(before.len());
    c.sort_by_key(rank);
    if !c.is_empty() {
        v.push(Item::heading("Constraints"));
        v.extend(c);
    }
    v
}

/// The constraint rows the sketch menu offered before it took them from the commands (#5501),
/// in their order then, for `l` lines, `r` circles or arcs, `p` points and `curves` curves out of
/// `n` entities.
fn legacy_constraint_order(l: usize, r: usize, p: usize, curves: usize, n: usize) -> Vec<&'static str> {
    const ALIGN: [&str; 2] = ["ui.horizontalConstraint", "ui.verticalConstraint"];
    let mut order = Vec::new();
    if l == 1 && n == 1 {
        order.push("sketch.constraint.horizontal_vertical");
    }
    if p == 2 && n == 2 {
        order.push("sketch.constraint.coincident");
        order.extend(ALIGN);
    }
    if p == 1 && curves == 1 && n == 2 {
        order.push("sketch.constraint.coincident");
        if l == 1 {
            order.push("sketch.constraint.midpoint");
            order.extend(ALIGN);
        }
    }
    if l == 2 && n == 2 {
        order.extend([
            "sketch.constraint.parallel",
            "sketch.constraint.perpendicular",
            "sketch.constraint.collinear",
            "sketch.constraint.equal",
            "sketch.constraint.midpoint",
        ]);
    }
    if r == 2 && n == 2 {
        order.extend(["sketch.constraint.concentric", "sketch.constraint.equal", "sketch.constraint.tangent"]);
    }
    if r == 1 && p == 1 && n == 2 {
        order.push("sketch.constraint.concentric");
    }
    if l == 1 && r == 1 && n == 2 {
        order.push("sketch.constraint.tangent");
    }
    if p == 2 && l == 1 && n == 3 {
        order.push("sketch.constraint.symmetry");
    }
    order
}

/// Where on the active sketch's plane the viewport menu was opened (sketch coordinates).
fn menu_sketch_point(app: &SolveApp, plane: &cad_values::Plane) -> Option<cad_values::Vec2> {
    let (at, _) = app.menu.opened?;
    let proj = crate::viewport::projection(app, app.viewport.rect?);
    let (o, d) = proj.ray(at);
    Some(plane.to_local(plane.intersect_ray(o, d)?))
}

/// Insert Design's list (#8570): each design open in another tab, inserted with one click (its
/// file name beside it; one not saved yet greyed out, as there is no file to link), then
/// Browse… for a file, as the button did before.
fn insert_design_items(app: &SolveApp) -> Vec<Item> {
    let mut v = vec![Item::heading("Open designs")];
    for d in crate::documents::other_designs(app) {
        let file = d.path.as_deref().map(|p| std::path::Path::new(p).file_name().map_or(p.to_string(), |f| f.to_string_lossy().into_owned()));
        let note = match (&file, d.unsaved) {
            (None, _) => "Not saved yet".to_string(),
            (Some(_), true) => "Unsaved changes".to_string(),
            (Some(file), false) => file.clone(),
        };
        v.push(
            act("ui.insertOpenDesign", &d.name, "component")
                .key(&note)
                .on(d.path.is_some())
                .with(json!({"path": d.path, "name": d.name, "unsaved": d.unsaved})),
        );
    }
    v.push(Item::sep());
    v.push(act("ui.insertBrowse", "Browse…", "open"));
    v
}

// ---------------------------------------------------------------------------------------------
// Running an item
// ---------------------------------------------------------------------------------------------

pub(crate) fn strs(p: &Value, k: &str) -> Vec<String> {
    p.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

pub(crate) fn id_of(p: &Value, k: &str) -> Option<u64> {
    p.get(k).and_then(Value::as_u64)
}

/// Run a menu item (what a click on it does). `at` places a rename box.
pub fn run_item(app: &mut SolveApp, item: &Item, at: Pos2) {
    if !item.enabled || item.is_sep() || item.is_heading() {
        return;
    }
    if let Some(command) = item.id.strip_prefix(PLUGIN_ROW) {
        let places: Vec<ContextPlace> = item.params.as_ref().and_then(|p| serde_json::from_value(p["places"].clone()).ok()).unwrap_or_default();
        crate::plugin_slots::begin_in_context(app, command, &places);
        return;
    }
    let p = item.params.as_ref().unwrap_or(&Value::Null);
    let bodies = strs(p, "bodies");
    if crate::context_menu_view::run(app, item, p, &bodies, at)
        || crate::context_menu_browser::run(app, item, p, &bodies, at)
        || crate::context_menu_history::run(app, item, p, &bodies, at)
        || crate::context_menu_selection::run(app, item, p, &bodies, at)
    {
        return;
    }
    let p = p.clone();
    match item.id.as_str() {
        "appearance.library" if crate::render_workspace::active(app) => {
            app.start("appearance.library");
        }
        "ui.appBarEdit" => crate::app_bar_custom::run(app, &p),
        "ui.appBarCustomize" | "ui.appBarReset" => app.start(&item.id),
        "ui.repeat" => {
            app.repeat_last();
        }
        "ui.insertOpenDesign" => {
            let (Some(path), name) = (p.get("path").and_then(Value::as_str), p.get("name").and_then(Value::as_str).unwrap_or_default()) else {
                return;
            };
            // The design is open here, so its file's place is already the user's choice. Its saved
            // file is read beside the window, as a picked one is (#11593).
            let note = (p.get("unsaved").and_then(Value::as_bool) == Some(true)).then(|| tr!("ui.insert_design.saved_file", name = name));
            crate::dialogs_insert_design::open(app, path, note);
        }
        "ui.insertBrowse" => app.pick_design_to_insert(),
        "ui.weldEdit" => {
            if let Some(id) = p.get("weld").and_then(Value::as_u64) {
                crate::dialogs_weld::edit(app, id);
            }
        }
        // a weld folder listed by type and size, or by the user's groups again (W41)
        "ui.weldsByKind" => {
            if let Some(folder) = p.get("folder").and_then(Value::as_str)
                && !app.tree.weld_kind_folders.remove(folder)
            {
                app.tree.weld_kind_folders.insert(folder.to_string());
            }
        }
        // every weld picked with the one clicked (W87): all shown when any was hidden, else all hidden
        "ui.weldVisible" => {
            let ids: Vec<u64> = p.get("welds").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64).collect();
            let hide = ids.iter().all(|id| !app.session.weld_hidden(*id));
            for id in ids {
                app.session.set_weld_hidden(id, hide);
            }
        }
        // welds as bodies (W78); the ones left as they are say why. No weld named is none here, where
        // the command takes every one.
        "ui.weldToBodies" if p.get("welds").and_then(Value::as_array).is_none_or(Vec::is_empty) => {}
        "ui.weldToBodies" => match app.run("weld.to_bodies", json!({ "ids": p.get("welds") })) {
            Ok(made) => {
                let text = |w: &Value, key: &str| w.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
                let left: Vec<String> = made
                    .get("skipped")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|w| format!("{}: {}", text(w, "name"), crate::i18n::tr_diagnostic(&text(w, "why"))))
                    .collect();
                if !left.is_empty() {
                    app.set_localized_status(tr!("ui.weld.not_converted", welds = &left.join("; ")), true);
                }
            }
            Err(why) => app.set_status(why, true),
        },
        "ui.weldDelete" => {
            let ids: Vec<u64> = p.get("welds").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64).collect();
            if !ids.is_empty() {
                app.tree.selected_weld = None;
                if let Err(why) = app.run("weld.delete", json!({ "ids": ids })) {
                    app.set_status(why, true);
                }
            }
        }
        "ui.toolbarPin"
        | "ui.toolbarRemove"
        | "ui.toolbarSize"
        | "ui.toolbarReset"
        | "ui.toolbarCustomize"
        | "ui.toolbarTab"
        | "ui.shortcutPin"
        | "ui.shortcutKey"
        | "ui.quickAccessAdd"
        | "ui.quickAccessRemove" => crate::toolbar_custom::run(app, &item.id, &p),
        "layout.apply" | "layout.reset" | "ui.workspaceSaveLayout" | "ui.workspaceLayoutPreferences" => {
            crate::workspace::run_option(app, &item.id, p);
        }
        "ui.librarySort" => {
            // Picked here, an order sets what the Parts Library's Sort by menu sets.
            if let Some(sort) = p.get("sort").and_then(Value::as_str).and_then(crate::prefs::LibrarySort::from_id) {
                crate::prefs::remember_send_choice(app, |p| p.library_sort = sort);
            }
        }
        id if matches!(id, "ui.workspace" | "ui.workspace.design" | "ui.workspace.render" | "ui.workspace.drawing")
            || id.starts_with("ui.workspace.plugin:") =>
        {
            let result = p.get("workspace").and_then(Value::as_str).map_or(Ok(()), |workspace| crate::workspace::enter(app, workspace));
            if let Err(error) = result {
                app.set_status(error, true);
            }
        }
        "solid.move" => {
            // Starting takes the selection, so what the menu was about is read first: a selected
            // body moves as a body, wherever on it the click was.
            let on_face = p.get("face").and_then(Value::as_bool) == Some(true)
                && !app.session.selection.is_empty()
                && app.session.selection.iter().all(|s| matches!(s, Sel::Face { .. }));
            app.start("solid.move");
            if !(on_face && crate::dialogs_move::start_on_face(app)) {
                crate::dialogs_move::start_at_menu_point(app);
            }
        }
        // Moving features into or out of a folder can rebuild them.
        id @ ("solid.convert_blend" | "timeline.move_to_group") => {
            let _ = app.run_heavy(id, p);
        }
        crate::paste_job::FEATURES => {
            crate::paste_job::features(app, None, p, None);
        }
        crate::break_links::COMMAND if p.get("component").is_some_and(Value::is_u64) => {
            crate::break_links::start(app, p.get("component").and_then(Value::as_u64).into_iter().collect(), true);
        }
        id if item.params.is_some() => {
            let _ = app.run(id, p);
        }
        id => app.start(id),
    }
}

/// What Remove History did, in the status line: what went, what stayed and any reference that broke.
pub(crate) fn remove_history_report(app: &mut SolveApp, out: &Value) {
    let names = |key: &str| -> Vec<String> {
        out.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.get("feature").and_then(Value::as_str).or(v.as_str()))
            .map(str::to_string)
            .collect()
    };
    let (removed, kept, broken) = (names("removed"), names("kept"), names("broken"));
    let count = removed.len().to_string();
    let notes: Vec<String> = out.get("notes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    let message = if !broken.is_empty() {
        tr!("browser.remove_history_broken", removed = &count, features = &broken.join(", "))
    } else if !notes.is_empty() {
        tr!("browser.remove_history_unmoved", removed = &count, notes = &notes.join("; "))
    } else if !kept.is_empty() {
        tr!("browser.remove_history_kept", removed = &count, features = &kept.join(", "))
    } else {
        tr!("browser.remove_history_done", removed = &count)
    };
    app.set_status(message, !broken.is_empty() || !notes.is_empty());
}

/// A shortcut key pressed while a menu is open: the row of that menu or of one of its flyouts
/// showing `key` runs on the menu's target, as a click on it would, and the menu closes. A
/// folder, the Origin folder or an origin plane is not selected by the right-click that opens its
/// menu, so the key's own action (V on the selection) would miss it. Returns whether the open
/// menu has a row for the key; a disabled row takes the key and does nothing, as a click on it
/// does.
pub fn press_shortcut(app: &mut SolveApp, key: &str) -> bool {
    let Some(at) = app.viewport.context_menu else { return false };
    let target = app.menu.target.clone();
    // "V" is the tag of Show/Hide rows, which run on Show/Hide's own key: a command row showing V
    // has V bound to it and is not what that key means (#13241).
    let Some(item) = entries(app, &target).into_iter().find(|i| i.shortcut == key && i.children.is_empty() && (key != "V" || i.label == "Show/Hide"))
    else {
        return false;
    };
    if item.enabled {
        close(app);
        run_item(app, &item, at);
    }
    true
}

/// The key a menu row shows for its `shortcut` tag: Show/Hide rows are tagged "V" and show the
/// key Show/Hide has now (#13241), or none.
pub fn shortcut_shown(app: &SolveApp, tag: &str) -> String {
    if tag == "V" { crate::keymap::display_for(app, "ui.toggle_visibility").unwrap_or_default() } else { tag.to_string() }
}

/// Only Show/Hide rows carry the `V` tag for that command: another row showing V has V bound to it.
pub(crate) fn show_current_keys(app: &SolveApp, list: &mut [Item]) {
    for item in list {
        if item.label == "Show/Hide" {
            item.shortcut = shortcut_shown(app, &item.shortcut);
        }
        show_current_keys(app, &mut item.children);
    }
}

/// The construction and origin planes, axes and points in the selection, by name.
fn selected_origin_names(app: &SolveApp) -> Vec<String> {
    app.session
        .selection
        .iter()
        .filter_map(|s| match s {
            Sel::Plane { name, .. } | Sel::Axis { name, .. } | Sel::ConstructionPoint { name, .. } => Some(name.clone()),
            Sel::Vertex { body, .. } if body.is_empty() => Some("O".to_string()),
            Sel::Feature { id } => app.session.doc.feature(*id).filter(|f| f.kind.is_construction()).map(|f| f.name.clone()),
            _ => None,
        })
        .collect()
}

/// A name of [`selected_origin_names`] as `browser.visibility` takes it: a construction item goes
/// by its feature id, as its name may also be a body's (#28152).
fn origin_item(app: &SolveApp, name: &str) -> Value {
    match app.session.doc.features.iter().find(|f| f.kind.is_construction() && f.name == name) {
        Some(f) => json!(f.id),
        None => json!(name),
    }
}

/// Show/Hide on the menu of construction item `id`: every selected construction and origin item
/// when this one is among them, as V takes them.
fn construction_visibility_item(app: &SolveApp, id: u64, name: &str) -> Item {
    let hidden = &app.session.visibility.hidden_origin;
    let selected = selected_origin_names(app);
    // By id for a picked feature: another component may have a plane of the same name.
    let among = app.session.selection.iter().any(|s| match s {
        Sel::Feature { id: picked } => *picked == id,
        Sel::Plane { name: picked, feature } | Sel::Axis { name: picked, feature } | Sel::ConstructionPoint { name: picked, feature } => {
            feature.map_or(picked == name, |f| f == id)
        }
        _ => false,
    });
    let (keys, show) = if among {
        (selected.iter().map(|n| origin_item(app, n)).collect(), selected.iter().all(|n| hidden.contains(n)))
    } else {
        (vec![json!(id)], hidden.iter().any(|n| n == name))
    };
    act("ui.originPart", "Show/Hide", "eye").key("V").with(json!({ "keys": keys, "show": show }))
}

/// Show/Hide (the V key): what is selected in the viewport or picked in the browser flips its
/// visibility (bodies, faces' and edges' bodies, sketches and profiles' sketches, construction and origin planes and
/// axes, components' bodies, canvases, joints' glyphs, named joint origins' triads). When some are shown and
/// some hidden, all are hidden.
/// A clicked folder takes precedence, and toggles its own visibility without changing its items.
pub fn toggle_visibility(app: &mut SolveApp) {
    use solidcraft_engine::doc::FeatureKind;
    if crate::browser::toggle_picked_folder(app) || crate::section_look_at::toggle_picked(app) {
        return;
    }
    let paths: Vec<Vec<u64>> =
        app.session.selection.iter().filter_map(|s| if let Sel::Occurrence { path } = s { Some(path.clone()) } else { None }).collect();
    if !paths.is_empty() {
        let visible = !paths.iter().any(|p| !app.session.occurrence_hidden(p));
        let _ = app.run("browser.visibility", json!({"visible": visible, "paths": paths}));
    }
    let mut bodies: Vec<String> = touched_bodies(app);
    for c in app.tree.picked_components.clone() {
        // The component's world bodies through every placement (#30679), as the row's eye and
        // the menu's Show/Hide name them, not only the design-state names.
        bodies.extend(crate::browser::bodies_of_component(app, c));
    }
    // A picked feature row stands for the bodies it made, as its eye does (#5099): V on an
    // Extrude or Fillet row used to do nothing. Sketches and construction items have their own.
    let made: Vec<u64> = app
        .session
        .selection
        .iter()
        .filter_map(|s| match s {
            Sel::Feature { id } => Some(*id),
            _ => None,
        })
        .filter(|id| app.session.doc.feature(*id).is_some_and(|f| !matches!(f.kind, FeatureKind::Sketch { .. }) && !f.kind.is_construction()))
        .collect();
    if !made.is_empty() {
        for name in app.session.feature_bodies(&made, None) {
            if !bodies.contains(&name) {
                bodies.push(name);
            }
        }
    }
    // A picked profile, curve or point stands for its sketch, as a picked face stands for its body (#13026).
    let mut sketches: Vec<u64> = app
        .session
        .selection
        .iter()
        .filter_map(|s| match s {
            Sel::Feature { id }
            | Sel::Profile { sketch: id, .. }
            | Sel::ExternalSketchCurve { sketch: id, .. }
            | Sel::ExternalSketchPoint { sketch: id, .. } => Some(*id),
            _ => None,
        })
        .filter(|id| app.session.doc.feature(*id).is_some_and(|f| matches!(f.kind, FeatureKind::Sketch { .. })))
        .collect();
    sketches.sort_unstable();
    sketches.dedup();
    let origin = selected_origin_names(app);
    let canvases = app.tree.picked_canvases.clone();
    let joint_origins = selected_joint_origins(app);
    let any_visible = bodies.iter().any(|b| !app.session.visibility.hidden_bodies.contains(b))
        || app.tree.picked_joints.iter().any(|j| app.session.joint_visible(*j))
        || joint_origins.iter().any(|name| app.session.joint_origin_visible(name))
        || sketches.iter().any(|s| crate::browser::sketch_visible(app, *s))
        || origin.iter().any(|o| !app.session.visibility.hidden_origin.contains(o))
        || app.session.doc.canvases.iter().any(|c| canvases.contains(&c.id) && c.visible);
    let hide = any_visible;
    let mut joints: Vec<Value> = app.tree.picked_joints.iter().map(|id| json!(id)).collect();
    joints.extend(joint_origins.into_iter().map(|name| json!({"origin":name})));
    // One command for the picked bodies, construction items and sketches: the same step the
    // menus run, so hiding from the viewport (V) is undone like any other hide (#2219).
    let mut items: Vec<Value> = bodies.iter().map(|b| json!(b)).collect();
    items.extend(origin.iter().map(|name| origin_item(app, name)));
    items.extend(sketches.iter().map(|s| json!(s)));
    if !items.is_empty() {
        let _ = app.run("browser.visibility", json!({ "items": items, "visible": !hide }));
    }
    if !joints.is_empty() {
        let _ = app.run("browser.visibility", json!({ "joints": joints, "visible": !hide }));
    }
    for c in canvases {
        let _ = app.run("canvas.edit", json!({ "canvas": c, "visible": !hide }));
    }
}

/// Rename what is selected (F2): one body, sketch or feature, construction plane, component,
/// canvas or joint picked in the browser, or a group, saved view, named selection or saved section whose Browser row was clicked.
pub fn rename_selection(app: &mut SolveApp, at: Pos2) -> bool {
    // A clicked group, saved view, named selection or saved section row takes precedence, as it
    // does for V: they have no selection of their own.
    if let Some(g) = crate::browser::picked_group(app) {
        start_rename(app, RenameWhat::Group(g), at);
        return true;
    }
    if let Some(what) = crate::browser::picked_named(app) {
        start_rename(app, what, at);
        return true;
    }
    // A clicked History folder too, as a double-click on it does: folders are not in the
    // selection either (#16213).
    if let ([], [g]) = (app.session.selection.as_slice(), app.tree.picked_timeline_groups.as_slice()) {
        start_rename(app, RenameWhat::TimelineGroup(*g), at);
        return true;
    }
    // One joint picked in the browser or the History, with nothing else selected.
    if app.session.selection.is_empty()
        && app.tree.picked_components.is_empty()
        && app.tree.picked_canvases.is_empty()
        && let [j] = app.tree.picked_joints.as_slice()
    {
        start_rename(app, RenameWhat::Joint(*j), at);
        return true;
    }
    let what = match (app.session.selection.as_slice(), app.tree.picked_components.as_slice(), app.tree.picked_canvases.as_slice()) {
        ([Sel::Body { name }], [], []) => RenameWhat::Body(name.clone()),
        // F2 on several selected bodies renames them all, numbered after the first (#12341).
        (sel, [], []) if sel.len() > 1 && sel.iter().all(|s| matches!(s, Sel::Body { .. })) => RenameWhat::Bodies(
            sel.iter()
                .filter_map(|s| match s {
                    Sel::Body { name } => Some(name.clone()),
                    _ => None,
                })
                .collect(),
        ),
        ([Sel::Feature { id }], [], []) => RenameWhat::Feature(*id),
        ([Sel::Occurrence { path }], [], []) => match app.session.occurrence_placement(path) {
            Ok(p) => placement_rename(app, p.component, p.occurrence),
            Err(_) => return false,
        },
        ([Sel::Plane { name, feature } | Sel::Axis { name, feature } | Sel::ConstructionPoint { name, feature }], [], []) => {
            match app.session.doc.find_feature(&Sel::pick_key(name, *feature)) {
                Some(f) => RenameWhat::Feature(f.id),
                None => return false,
            }
        }
        ([], [c], []) => RenameWhat::Component(*c),
        ([], [], [c]) => RenameWhat::Canvas(*c),
        _ => return false,
    };
    start_rename(app, what, at);
    true
}

/// What renaming the row of placement `occurrence` of `component` changes: the name the row
/// shows. That is the placement's own where it has one, as an import gives it, and otherwise the
/// component's, which `Block:2` follows (#33891).
pub(crate) fn placement_rename(app: &SolveApp, component: u64, occurrence: u64) -> RenameWhat {
    if app.session.occurrence_has_own_name(occurrence) { RenameWhat::Occurrence(occurrence) } else { RenameWhat::Component(component) }
}

pub fn start_rename(app: &mut SolveApp, what: RenameWhat, at: Pos2) {
    let doc = &app.session.doc;
    let text = match &what {
        RenameWhat::Body(b) => b.clone(),
        RenameWhat::Bodies(list) => list.first().cloned().unwrap_or_default(),
        RenameWhat::Feature(f) => doc.feature(*f).map(|f| f.name.clone()).unwrap_or_default(),
        RenameWhat::Component(0) => doc.name.clone(),
        RenameWhat::Component(c) => doc.components.iter().find(|x| x.id == *c).map(|x| x.name.clone()).unwrap_or_default(),
        RenameWhat::Occurrence(o) => doc.occurrences.iter().find(|x| x.id == *o).map(|x| x.name.clone()).unwrap_or_default(),
        RenameWhat::Group(g) => crate::browser::group_name(app, *g).unwrap_or_default(),
        RenameWhat::TimelineGroup(g) => doc.timeline_groups.iter().find(|group| group.id == *g).map(|group| group.name.clone()).unwrap_or_default(),
        RenameWhat::Canvas(c) => doc.canvases.iter().find(|x| x.id == *c).map(|x| x.name.clone()).unwrap_or_default(),
        RenameWhat::View(v) => v.clone(),
        RenameWhat::Selection(v) => v.clone(),
        RenameWhat::SavedSection(s) => s.clone(),
        RenameWhat::Joint(j) => doc.assembly.joints.iter().find(|x| x.id == *j).map(|x| x.name.clone()).unwrap_or_default(),
    };
    app.menu.rename = Some(Rename { what, text, at, focused: false, inline: false, inline_id: None, session: app.session.uid });
}

pub(crate) fn start_inline_rename(app: &mut SolveApp, what: RenameWhat, at: Pos2, row_id: egui::Id) {
    start_rename(app, what, at);
    if let Some(rename) = app.menu.rename.as_mut() {
        rename.inline = true;
        rename.inline_id = Some(row_id);
    }
}

pub(crate) fn commit_rename(app: &mut SolveApp, r: &Rename) -> Result<(), String> {
    let name = r.text.trim().to_string();
    if name.is_empty() {
        return Ok(());
    }
    let result = match &r.what {
        RenameWhat::Body(old) => {
            // One body goes the way several do: a name another body has becomes the next free
            // `name (2)`, `name (3)`… (#25147, #12341). The command renames the body where it is
            // hidden or locked too.
            app.run_heavy("body.rename", json!({ "bodies": [old], "name": name })).map(|_| ())
        }
        RenameWhat::Bodies(list) => app.run_heavy("body.rename", json!({ "bodies": list, "name": name })).map(|_| ()),
        RenameWhat::Feature(f) => app.run("timeline.rename", json!({ "feature": f, "name": name })).map(|_| ()),
        RenameWhat::Component(c) => {
            // A name another component has takes the next free number: `Bracket` → `Bracket (2)`.
            let c = *c;
            let doc = &app.session.doc;
            let taken = |n: &str| doc.components.iter().any(|k| k.id != c && k.name == n);
            let name = if taken(&name) { solidcraft_engine::doc::copy_name(&name, taken) } else { name };
            app.run("component.rename", json!({ "component": c, "name": name })).map(|_| ())
        }
        RenameWhat::Occurrence(o) => app.run("occurrence.rename", json!({ "occurrence": o, "name": name })).map(|_| ()),
        RenameWhat::Group(g) => app.run("browser.rename_group", json!({ "group": g, "name": name })).map(|_| ()),
        RenameWhat::TimelineGroup(g) => app.run("timeline.rename_group", json!({ "group": g, "name": name })).map(|_| ()),
        RenameWhat::Canvas(c) => app.run("canvas.edit", json!({ "canvas": c, "name": name })).map(|_| ()),
        RenameWhat::View(v) => {
            let renamed = app.run("view.rename", json!({ "view": v, "name": name })).map(|_| ());
            if renamed.is_ok() {
                crate::browser::follow_renamed_row(app, &r.what, RenameWhat::View(name.clone()));
            }
            renamed
        }
        RenameWhat::Selection(v) => {
            let renamed = app.run("named_selection.rename", json!({ "selection": v, "name": name })).map(|_| ());
            if renamed.is_ok() {
                crate::browser::follow_renamed_row(app, &r.what, RenameWhat::Selection(name.clone()));
            }
            renamed
        }
        RenameWhat::SavedSection(s) => {
            let renamed = app.run("inspect.section.rename", json!({ "section": s, "name": name })).map(|_| ());
            if renamed.is_ok() {
                crate::browser::follow_renamed_row(app, &r.what, RenameWhat::SavedSection(name.clone()));
                crate::section_look_at::follow_rename(app, s, &name);
            }
            renamed
        }
        RenameWhat::Joint(j) => app.run("joint.edit", json!({ "joint": j, "name": name })).map(|_| ()),
    };
    // The command's own status line explains a refusal; the caller decides whether to keep the
    // editor open on it.
    result
}

// ---------------------------------------------------------------------------------------------
// Opening and showing
// ---------------------------------------------------------------------------------------------

/// Right-clicking the MID of an already selected edge keeps that geometry selection.
fn context_target_selected(selection: &[Sel], target: &Sel) -> bool {
    selection.iter().any(|selected| {
        crate::selection::same_item(selected, target)
            || matches!((selected, target), (Sel::SketchCurve { id: a, .. }, Sel::SketchMidpoint { id: b }) if a == b)
    })
}

/// The body a viewport pick belongs to: a face, edge or vertex carries its body's name. The
/// origin point is a vertex of no body, so an empty name is not a body.
fn pick_body(sel: &Sel) -> Option<&str> {
    match sel {
        Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } if !body.is_empty() => Some(body),
        _ => None,
    }
}

/// Is the pick already part of the selection? Beside the item itself (and an edge's midpoint,
/// above), a face, edge or vertex of a selected body counts, whether the body is selected on its
/// own or through an occurrence: the menu is then about the bodies, and the right-click leaves
/// the selection alone (#5849).
fn in_selection(app: &SolveApp, sel: &Sel) -> bool {
    context_target_selected(&app.session.selection, sel)
        || crate::brush_3d::selected_by_sketch(app, sel)
        || pick_body(sel).is_some_and(|body| crate::selection::holds_body(&app.session, body))
}

/// The browser took the right-click and opened its own menu: the app opens no menu of its own
/// under the browser's, and tells the user what to do instead (#20011).
fn browser_took_the_click(app: &mut SolveApp) -> bool {
    if app.menu.browser_menu != BrowserMenu::Taken {
        return false;
    }
    app.set_status(tr!(app, "ui.context_menu_browser_took").to_owned(), false);
    true
}

/// Open the viewport menu at a screen position. A right-click on something not selected
/// selects it first, so the menu is about what is under the cursor; a face or edge already in a
/// multi-selection keeps the whole selection (#3733), as does one of a selected body (#5849). `held`: the keys held at that click.
/// On the view gizmo it opens the gizmo's own menu and leaves the selection alone.
pub fn open(app: &mut SolveApp, at: Pos2, held: crate::tool_modifiers::Held) {
    if browser_took_the_click(app) {
        return;
    }
    if crate::drawing_workspace::active(app) {
        use crate::drawing_sheet_page::{Under, auto_marks};
        // A parts list lies over the marks: the menu is the list's there.
        let list = crate::drawing_sheet_page::parts_list_under(app);
        let all = crate::drawing_sheet_page::everything_under(app, at);
        // What Select Other chose here before stays what the menu is about (#37120). Otherwise an
        // automatic centre mark or line under the pointer is picked on its own: the menu is its. Its
        // ends reach past the view, so it is looked for off the view too, as a click does.
        let (mark, chosen) = match crate::drawing_sheet_page::chosen_from(app, &all) {
            Some(Under::AutoMark(which)) => (auto_marks::find(app, &which), None),
            Some(Under::Object(object)) => (None, Some(object)),
            None => match all.first() {
                Some(Under::AutoMark(which)) if list.is_none() && !crate::drawing_sheet_page::over_placed(app) => {
                    (auto_marks::find(app, which), None)
                }
                _ => (None, None),
            },
        };
        let list = list.filter(|list| chosen.is_none_or(|object| object == *list));
        let chosen =
            chosen.and_then(|id| app.session.selection.iter().find(|sel| matches!(sel, Sel::Drawing { object, .. } if *object == id)).cloned());
        let under = chosen.or_else(|| crate::drawing_sheet_page::hovered(app));
        // Over a view on the sheet, the model line under the cursor (Hide in This View, #22107).
        let over_view = match &under {
            Some(Sel::Drawing { object, .. }) => app.session.drawing("drawing.inspect").is_ok_and(|drawing| drawing.view(*object).is_some()),
            _ => false,
        };
        let line = if over_view && mark.is_none() { crate::drawing_sheet_page::line_under(app, at) } else { None };
        let cell = title_cell_under(app, at);
        let before = app.session.selection.clone();
        let picks = mark.as_ref().is_some_and(|mark| !auto_marks::is_picked(app, &auto_marks::Which::of(mark)));
        if let Some(mark) = &mark {
            auto_marks::pick(app, mark.clone());
        }
        open_on_sheet(app, at, held, if mark.is_some() { None } else { under });
        // The mark took the selection's place: Select Other goes back to what was selected before.
        if picks {
            app.menu.picked = Some(MenuSelection { at, before, made: app.session.selection.clone(), ink_paths: Default::default() });
        }
        app.menu.drawing_line = line;
        app.menu.auto_mark = mark;
        app.menu.parts_list = list;
        app.menu.over_geometry = !all.is_empty();
        app.menu.title_cell = cell;
        return;
    }
    if crate::viewport::view_gizmo_at(app, at) {
        return open_for(app, at, Target::ViewGizmo);
    }
    // A note's callout lies over the model: the menu is the note's, and the note is selected.
    if app.session.active_sketch.is_none()
        && let Some(id) = crate::model_notes::callout_at(app, at)
    {
        crate::model_notes::select(app, Some(id));
        return open_for(app, at, Target::Note { id });
    }
    // So does a frame's or datum's box.
    if app.session.active_sketch.is_none()
        && app.dialog.is_none()
        && let Some(id) = crate::model_annotations::drawn_at(at)
    {
        return open_for(app, at, Target::Annotation { id });
    }
    // And an annotation plane's dimension text: its menu deletes it (#29110).
    if app.session.active_sketch.is_none()
        && app.dialog.is_none()
        && let Some((plane, id)) = crate::dim_view::plane_dimension_at(at)
    {
        return open_for(app, at, Target::PlaneDimension { plane, id });
    }
    app.menu.opened = Some((at, held));
    app.menu.picked = None;
    let before = app.session.selection.clone();
    // What a section cuts has Select Other and the section's own entries, and leaves the
    // selection as it is.
    let hover = app.viewport.hover.as_ref().filter(|h| !h.is_cut());
    app.menu.over_geometry = app.viewport.hover.is_some();
    app.menu.note_at =
        match &app.viewport.hover {
            Some(
                crate::viewport::Hit::Face { point, .. } | crate::viewport::Hit::Edge { point, .. } | crate::viewport::Hit::Vertex { point, .. },
            ) if app.session.active_sketch.is_none() && point.is_finite() => Some([point.x, point.y, point.z]),
            _ => None,
        };
    app.menu.move_point = None;
    app.menu.note_body = match &app.viewport.hover {
        Some(crate::viewport::Hit::Face { body, .. } | crate::viewport::Hit::Edge { body, .. } | crate::viewport::Hit::Vertex { body, .. })
            if app.session.active_sketch.is_none() && !body.is_empty() =>
        {
            Some(body.clone())
        }
        _ => None,
    };
    app.menu.section_plane = crate::view_pick::section_plane_at(app, at).map(|c| c.id);
    let (hit, under) = hover.and_then(|hit| crate::viewport::candidate(app, std::slice::from_ref(hit))).unzip();
    app.menu.face = under.as_ref().filter(|s| matches!(s, Sel::Face { .. })).cloned();
    app.menu.profile_sketch = match &under {
        Some(Sel::Profile { sketch, .. }) => Some(*sketch),
        _ => None,
    };
    // A right-click leaves a plane unselected, but the menu offers a sketch on it.
    app.menu.plane = under.as_ref().and_then(|sel| match sel {
        Sel::Plane { name, .. } => Some(name.clone()),
        _ => None,
    });
    app.menu.axis = match &under {
        Some(Sel::Axis { name, .. }) => Some(name.clone()),
        _ => None,
    };
    app.menu.ink_sketch = under.as_ref().and_then(|sel| crate::brush_3d::stroke_sketch(app, sel));
    // Inside a sketch the model behind it is only a backdrop: the menu is still the sketch's there.
    let passed_over = app.session.active_sketch.is_none()
        && match (&under, &app.viewport.hover) {
            (Some(sel @ (Sel::Plane { .. } | Sel::Axis { .. })), _) => !in_selection(app, sel),
            (_, Some(crate::viewport::Hit::CutFace { body, .. })) => !crate::selection::holds_body(&app.session, body),
            _ => under.is_none() && app.menu.section_plane.is_some(),
        };
    crate::select_other::close(app);
    if let Some(sel) = crate::viewport::sketch_constraint_at(app, at, app.viewport.hover.as_ref()) {
        select_under(app, at, before, sel);
    } else if let Some(sketch) = app.session.active_sketch
        && let Some(group) = crate::viewport::sketch_group_glyph_at(app, at, app.viewport.hover.as_ref())
    {
        // A group's glyph opens the group's menu, as its Browser row does.
        return open_for(app, at, Target::SketchGroup { sketch, group });
    } else if let Some(sel) = under {
        let takes = if app.session.active_sketch.is_none() {
            !matches!(sel, Sel::Plane { .. } | Sel::Axis { .. })
        } else {
            matches!(sel, Sel::SketchCurve { .. } | Sel::SketchPoint { .. } | Sel::SketchMidpoint { .. })
                || app.menu.ink_sketch.is_some()
                || crate::sketch_text::entity_for_selection(app, &sel).is_some()
                || matches!(sel, Sel::Profile { sketch, index } if Some(sketch) == app.session.active_sketch && crate::sketch_text::is_letter(&app.session, sketch, index))
        };
        if takes {
            select_under(app, at, before, sel);
            if let Some(hit) = hit {
                crate::brush_3d::remember_pick(app, &hit);
            }
        }
    }
    open_for(app, at, Target::Viewport);
    if passed_over {
        app.menu.about = None;
    }
}

/// A right-click on something not selected selects it first, so the menu is about what is under
/// the cursor; something already in the selection keeps the whole selection.
fn select_under(app: &mut SolveApp, at: Pos2, before: Vec<Sel>, sel: Sel) {
    if !in_selection(app, &sel) {
        let ink_paths = app
            .viewport
            .ink_selected_paths
            .iter()
            .filter(|((uid, _, _), _)| *uid == app.session.uid)
            .map(|(key, path)| (key.clone(), path.clone()))
            .collect();
        let items = crate::sketch_group_tree::whole_groups(&app.session, vec![sel]);
        let _ = app.run("select.set", json!({ "items": items }));
        app.menu.picked = Some(MenuSelection { at, before, made: app.session.selection.clone(), ink_paths });
    }
}

struct MenuSelection {
    at: Pos2,
    before: Vec<Sel>,
    made: Vec<Sel>,
    ink_paths: crate::brush_3d::InkPickPaths,
}

/// [`open`] in the Drawing workspace: `under` is what the sheet page found under the pointer, or
/// the object whose row in the browser was right-clicked, selected first unless it is already part
/// of the selection. Empty paper keeps the selection, as empty space does in a sketch.
pub(crate) fn open_on_sheet(app: &mut SolveApp, at: Pos2, held: crate::tool_modifiers::Held, under: Option<Sel>) {
    if browser_took_the_click(app) {
        return;
    }
    app.menu.opened = Some((at, held));
    app.menu.picked = None;
    app.menu.over_geometry = false;
    app.menu.note_at = None;
    app.menu.section_plane = None;
    app.menu.face = None;
    app.menu.profile_sketch = None;
    app.menu.plane = None;
    app.menu.drawing_line = None;
    app.menu.auto_mark = None;
    app.menu.parts_list = None;
    app.menu.title_cell = None;
    crate::select_other::close(app);
    if let Some(sel) = under {
        let before = app.session.selection.clone();
        select_under(app, at, before, sel);
    }
    open_for(app, at, Target::Viewport);
    // The ring holds the model's commands: the sheet's menu is the list.
    app.menu.radial = false;
}

/// Restore the selection made automatically when opening a right-click menu at `at`.
pub(crate) fn restore_picked(app: &mut SolveApp, at: Pos2) {
    if let Some(picked) = app.menu.picked.take()
        && picked.at == at
        && app.session.selection == picked.made
        && app.run("select.set", json!({ "items": picked.before })).is_ok()
    {
        app.viewport.ink_selected_paths.extend(picked.ink_paths);
        if app.menu.auto_mark.is_some() && crate::drawing_workspace::active(app) {
            crate::drawing_sheet_page::auto_marks::clear(app);
        }
    }
}

/// If post-release confirmation reports that the browser swallowed `contextmenu` (#21229),
/// dismiss any right-click menu that opened on release and restore its pre-click selection.
pub fn dismiss_if_browser_took(app: &mut SolveApp) {
    if app.menu.browser_menu != BrowserMenu::Taken {
        return;
    }
    let Some(at) = app.viewport.context_menu else { return };
    if app.menu.opener.is_some() {
        return;
    }
    restore_picked(app, at);
    close(app);
    app.set_status(tr!(app, "ui.context_menu_browser_took").to_owned(), false);
}

fn radial_active(app: &SolveApp) -> bool {
    app.menu.radial && app.preferences.navigation.radial_context_menu && !crate::mouse_gesture::active(app)
}

/// Whether the view's right-click menu is open while a dimension on a circle or arc is being
/// placed: the dimension's value box stays open under it and leaves it the pointer and the keys.
pub(crate) fn open_while_placing_radial(app: &SolveApp) -> bool {
    app.viewport.context_menu.is_some() && app.menu.target == Target::Viewport && crate::dim_view::placing_radial(app).is_some()
}

fn open_target(app: &mut SolveApp, at: Pos2, target: Target) {
    app.menu.radial = target == Target::Viewport && app.preferences.navigation.radial_context_menu && !crate::mouse_gesture::active(app);
    app.menu.wheel = None;
    app.menu.target = target;
    app.menu.session = app.session.uid;
    app.menu.about = Some(app.session.selection.clone());
    app.menu.opener = None;
    app.menu.shown = false;
    app.menu.window = None;
    app.viewport.context_menu = Some(at);
}

/// Close a menu opened on another design than the one shown: a program or a second launch changed
/// designs under it, and its rows would act on the same ids there.
fn close_if_another_design(app: &mut SolveApp) {
    if app.viewport.context_menu.is_some() && app.menu.session != app.session.uid {
        close(app);
    }
}

/// Open a menu a row of a popped-out panel asked for, in that panel's own OS window (#19364).
pub(crate) fn open_in_window(app: &mut SolveApp, window: egui::ViewportId, at: Pos2, target: Target) {
    open_for(app, at, target);
    if app.viewport.context_menu == Some(at) {
        app.menu.window = Some(window);
    }
}

/// Draw the open menu in a popped-out panel's OS window when one of its rows opened it (#19364).
/// True when it is that window's menu.
pub(crate) fn show_in_window(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    close_if_another_design(app);
    if app.viewport.context_menu.is_none() {
        return false;
    }
    if app.menu.window != Some(ctx.viewport_id()) {
        close_on_input_elsewhere(app, ctx);
        return false;
    }
    show_menu(app, ctx);
    true
}

/// Another window draws the open menu: a click or Esc in this one closes it, as a click outside
/// the menu does in its own window.
fn close_on_input_elsewhere(app: &mut SolveApp, ctx: &egui::Context) {
    if ctx.input(|i| i.pointer.any_pressed() || i.key_pressed(egui::Key::Escape)) {
        close(app);
    }
}

/// Run what was picked in a popped-out panel's menu (#19364). Its window is drawn while the app
/// has lent out its panel layout, which commands such as Find in Timeline need to reveal a panel.
pub(crate) fn run_deferred(app: &mut SolveApp) {
    if let Some((item, at)) = app.menu.deferred.take() {
        run_item(app, &item, at);
    }
}

/// Close a popped-out panel's menu whose window was not drawn this frame: it closed or docked again.
pub(crate) fn close_unshown_window(app: &mut SolveApp, drawn: &[egui::ViewportId]) {
    if app.menu.window.is_some_and(|window| !drawn.contains(&window)) {
        close(app);
    }
}

/// Open a menu for a target (the radial ring only for the viewport).
pub fn open_for(app: &mut SolveApp, at: Pos2, target: Target) {
    if browser_took_the_click(app) {
        return;
    }
    open_target(app, at, target);
}

/// A button's menu: a click opens it, and a click on the same button while it is open closes it.
pub fn toggle_for(app: &mut SolveApp, opener: Rect, at: Pos2, target: Target) {
    if open_from(app, opener, &target) {
        close(app);
    } else {
        open_target(app, at, target);
        app.menu.opener = Some(opener);
    }
}

/// The button's menu is open, so the button can show it pressed.
pub fn open_from(app: &SolveApp, opener: Rect, target: &Target) -> bool {
    app.viewport.context_menu.is_some() && app.menu.target == *target && app.menu.opener == Some(opener)
}

pub fn close(app: &mut SolveApp) {
    app.viewport.context_menu = None;
    app.menu.wheel = None;
    app.menu.ink_sketch = None;
    app.menu.profile_sketch = None;
    app.menu.opener = None;
    app.menu.window = None;
}

/// Open the menu at a point for automation: the pointer moves there first so what is under it
/// counts, then the menu opens on a later frame. `pen`: as a pen's right-click, so the view's
/// menu opens as the pen wheel.
pub fn request_open(app: &mut SolveApp, at: Pos2, target: Target, pen: bool) {
    app.synthetic.push(egui::Event::PointerMoved(at));
    app.menu.pending = Some((at, target, pen));
}

/// What a right-click can open a menu on is there (for `ui.menu`'s `target`): a body, feature,
/// component, joint… that the design doesn't have has no menu.
pub fn check_target(app: &SolveApp, target: &Target) -> Result<(), String> {
    let doc = &app.session.doc;
    let feature = |id: u64| doc.feature(id).is_some();
    let component = |id: u64| id == 0 || doc.components.iter().any(|c| c.id == id);
    let found = match target {
        Target::Viewport
        | Target::Origin
        | Target::Units
        | Target::InsertDesign
        | Target::EditSketch
        | Target::JointLimits
        | Target::MoveToFolder
        | Target::VisualStyle
        | Target::DragScope
        | Target::RestoreView
        | Target::SetViewOrientation
        | Target::ViewTool
        | Target::SelectionFilter
        | Target::SelectionMode
        | Target::Navigation
        | Target::Toolbar
        | Target::AppBar { .. }
        | Target::HistoryControls
        | Target::Timeline2dOptions
        | Target::PartsLibrarySort
        | Target::Workspace
        | Target::WorkspaceOptions
        | Target::NamedViews
        | Target::ViewGizmo
        | Target::Quick => true,
        Target::Body { name } => crate::open_meshing::session_world(&app.session).body(name).is_some(),
        Target::Sketch { id } | Target::ReplaceSketchFile { sketch: id, .. } => {
            doc.feature(*id).is_some_and(|f| matches!(f.kind, FeatureKind::Sketch { .. }))
        }
        Target::SketchLink { sketch, link } => doc.sketch(*sketch).is_ok_and(|sk| sk.link(link).is_some()),
        Target::Note { id } => doc.notes.iter().any(|n| n.id == *id),
        Target::Annotation { id } => {
            doc.annotations.planes.iter().any(|p| p.frames.iter().any(|f| f.id == *id) || p.datums.iter().any(|d| d.id == *id))
        }
        Target::AnnotationPlane { id } => doc.annotations.plane(*id).is_some(),
        Target::PlaneDimension { plane, id } => doc.annotations.plane(*plane).is_some_and(|p| p.sketch.constraints.iter().any(|c| &c.id == id)),
        Target::SketchGroup { sketch, group } => doc.sketch(*sketch).is_ok_and(|sk| sk.groups.iter().any(|b| &b.id == group)),
        // Construction geometry, as the browser's Construction folder lists it.
        Target::Plane { id } => doc.feature(*id).is_some_and(|f| f.kind.is_construction()),
        Target::Feature { id } => feature(*id),
        // The browser lists History while it is docked there and the design has features.
        Target::HistoryFolder => app.preferences.history_in_browser && !doc.features.is_empty(),
        Target::Timeline { feature: id } => feature(*id),
        Target::OriginPlane { name } => crate::prefs::OriginPlaneNames::PLANES.contains(&name.as_str()),
        Target::OriginAxis { name } => ["X", "Y", "Z"].contains(&name.as_str()),
        Target::OriginPoint { name } => name == "O" || solidcraft_engine::origins::item(name).is_some_and(|(_, item)| item == "O"),
        Target::Component { id } => component(*id),
        Target::Occurrence { path } => app.session.occurrence_placement(path).is_ok(),
        // The scope is the row it is under: the component's own, or one of its placements.
        Target::Group { id, scope } => doc.browser_groups.iter().any(|g| g.id == *id && crate::browser::scope_shows(app, scope, g.component)),
        Target::Folder { component: id, folder, scope } => {
            // The Annotations folder (RFC 0025) is there while the component has an annotation plane.
            // Notes alone show the root's (they are design-wide).
            let annotations =
                folder == "annotations" && (doc.annotations.planes.iter().any(|p| p.component == *id) || (*id == 0 && !doc.notes.is_empty()));
            // the design's weld folders are there while it has a weld (W41)
            let welds = ["welds", "weld_symbols"].contains(&folder.as_str()) && *id == 0 && !doc.welds.is_empty();
            let canvases = folder == "canvases" && *id == 0 && !doc.canvases.is_empty();
            component(*id)
                && (["bodies", "sketches", "construction"].contains(&folder.as_str()) || annotations || welds || canvases)
                && crate::browser::scope_shows(app, scope, *id)
        }
        Target::Joint { id } => doc.assembly.joints.iter().any(|j| j.id == *id),
        Target::JointOrigin { name } => doc.assembly.origins.iter().any(|o| o.name == *name),
        Target::Link { index } => *index < doc.assembly.links.len(),
        Target::ToolbarCommand { id } => solidcraft_engine::find_command(id).is_some(),
        Target::NamedView { name } => {
            doc.named_views.iter().any(|v| v.name == *name) || crate::browser::STANDARD_VIEWS.iter().any(|(label, _)| label == name)
        }
        Target::NamedSelection { name } => doc.named_selections.iter().any(|x| x.name == *name),
        Target::ExplodedViews => crate::browser::has_exploded_views_folder(app),
        Target::ExplodedView { id } => doc.assembly.exploded.iter().any(|v| v.id == *id),
        Target::Canvas { id } => doc.canvases.iter().any(|c| c.id == *id),
        Target::PointCloud { id } => doc.point_clouds.iter().any(|c| c.id == *id),
        // Shown or hidden, the browser lists it, in the Analysis folder while it has any plane.
        Target::Section { plane } => app.session.section.iter().chain(&app.session.section_hidden).any(|c| c.id == *plane),
        Target::Analysis => !app.session.section.is_empty() || !app.session.section_hidden.is_empty() || !doc.saved_sections.is_empty(),
        Target::Weld { id } => doc.welds.iter().any(|w| w.id == *id),
        Target::WeldSymbol { id } => doc.welds.iter().any(|w| w.id == *id && !w.symbol_deleted),
        Target::SavedSection { name } => doc.saved_sections.iter().any(|s| s.name == *name),
        Target::FrameTubes => matches!(app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Frame(m)) if !m.picked_tubes.is_empty()),
        Target::JointPart { body } => {
            crate::dialogs_assembly::joint_window_open(app)
                && body.as_ref().is_none_or(|name| crate::open_meshing::session_world(&app.session).body(name).is_some())
        }
        // The list is the one selected view's: it goes with that selection.
        Target::ViewToSheet { .. } => crate::drawing_sheet_page::selected_drawing_view(app).is_some(),
        Target::LoftOutline => crate::loft_handles::menu_valid(app),
        Target::TsplineCage => crate::tspline_edit::active(app),
        Target::TsplineRimMark => crate::tspline_rim::menu_valid(app),
    };
    if found {
        return Ok(());
    }
    // A folder or group is found by more than one field: name them all.
    match target {
        Target::Folder { component, folder, scope } => return Err(format!("no `{folder}` folder of component {component} under `{scope}`")),
        Target::Group { id, scope } => return Err(format!("no group {id} under `{scope}`")),
        _ => {}
    }
    let what = serde_json::to_value(target).ok();
    // A History item is a feature.
    let kind = match target {
        Target::Timeline { .. } => "feature".to_string(),
        _ => what.as_ref().and_then(|v| v.get("type")).and_then(Value::as_str).unwrap_or("target").replace('_', " "),
    };
    let key = what
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|o| o.iter().find(|(k, _)| *k != "type").map(|(_, v)| v.as_str().map_or_else(|| v.to_string(), str::to_string)));
    Err(match key {
        Some(key) => format!("no {kind} `{key}`"),
        None => format!("no {kind}"),
    })
}

/// The open menu as JSON (for `ui.menu`).
pub fn describe(app: &SolveApp) -> Value {
    let Some(at) = app.viewport.context_menu.filter(|_| app.menu.session == app.session.uid) else {
        return json!({ "open": false, "pending": app.menu.pending.is_some() });
    };
    let mut radial = if radial_active(app) { radial_items(app) } else { Vec::new() };
    show_current_keys(app, &mut radial);
    let mut rows = shown(app, &app.menu.target);
    show_current_keys(app, &mut rows);
    /// A row with its `placeholder` flag, and a flyout's rows likewise.
    fn describe_items(items: Vec<Item>) -> Vec<Value> {
        items
            .into_iter()
            .map(|mut item| {
                let placeholder = !item.icon.is_empty() && crate::icon_svg::resolve(&item.icon).placeholder;
                let children = describe_items(std::mem::take(&mut item.children));
                let mut value = json!(item);
                value["placeholder"] = json!(placeholder);
                if !children.is_empty() {
                    value["children"] = json!(children);
                }
                value
            })
            .collect()
    }
    json!({
        "open": true,
        "at": [at.x, at.y],
        "target": app.menu.target,
        "radial": describe_items(radial),
        "wheel": app.menu.wheel.is_some(),
        "items": describe_items(rows),
        // A rename begun in another design is given up at the next frame; never reported for this one.
        "rename": app.menu.rename.as_ref().filter(|r| r.session == app.session.uid).map(|r| r.text.clone()),
    })
}

/// Extract to File's full check for the component menu last opened: what was asked (the session,
/// its revision and the component), the answer on its way, and the answer.
#[derive(Default)]
pub(crate) struct ExtractTrial {
    asked: Option<(u64, u64, u64)>,
    job: Option<std::sync::mpsc::Receiver<Option<String>>>,
    why: Option<String>,
}

impl ExtractTrial {
    #[cfg(test)]
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some()
    }
}

/// Once a frame: while a component's menu is open, ask the full check beside the window, once for
/// each revision of the design, and take its answer. A change to the design drops both.
pub(crate) fn refresh_extract_trial(app: &mut SolveApp, ctx: &egui::Context) {
    let now = (app.session.uid, app.session.revision);
    if app.menu.extract_trial.asked.is_some_and(|(uid, revision, _)| (uid, revision) != now) {
        app.menu.extract_trial = ExtractTrial::default();
    }
    if app.viewport.context_menu.is_some()
        && let Target::Component { id } = app.menu.target
        && id != 0
        && app.menu.extract_trial.asked != Some((now.0, now.1, id))
    {
        // The cheap check's reason needs no trial.
        let job = if app.session.extract_refusal(id).is_none() { try_extract_beside(&app.session, id) } else { None };
        app.menu.extract_trial = ExtractTrial { asked: Some((now.0, now.1, id)), job, why: None };
    }
    let trial = &mut app.menu.extract_trial;
    let Some(job) = &trial.job else { return };
    match job.try_recv() {
        Ok(why) => {
            trial.why = why;
            trial.job = None;
            ctx.request_repaint();
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
        Err(std::sync::mpsc::TryRecvError::Disconnected) => trial.job = None,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn try_extract_beside(session: &solidcraft_engine::Session, id: u64) -> Option<std::sync::mpsc::Receiver<Option<String>>> {
    let mut copy = session.scratch();
    // The trial reads the design's links from its folder.
    copy.path = session.path.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    solidcraft_engine::kernel::kernel_thread("extract-trial")
        .spawn(move || {
            let _ = tx.send(copy.extract_trial_refusal(id));
        })
        .ok()?;
    Some(rx)
}

/// No threads on the web: the trial would hold the window, so the entry keeps the cheap check.
#[cfg(target_arch = "wasm32")]
fn try_extract_beside(_session: &solidcraft_engine::Session, _id: u64) -> Option<std::sync::mpsc::Receiver<Option<String>>> {
    None
}

/// Why Extract to File and Save as Part File are off for component `id`, or `None`: the cheap
/// check, then the full one once it has answered for the design as it is.
fn extract_refusal(app: &SolveApp, id: u64) -> Option<String> {
    let trial = &app.menu.extract_trial;
    app.session.extract_refusal(id).or_else(|| trial.why.clone().filter(|_| trial.asked == Some((app.session.uid, app.session.revision, id))))
}

/// Every entry of a target's menu, its rows first and then what their flyouts hold, level by
/// level.
pub fn entries(app: &SolveApp, target: &Target) -> Vec<Item> {
    let mut all = Vec::new();
    let mut level = shown(app, target);
    while !level.is_empty() {
        let next = level.iter().flat_map(|item| item.children.iter().cloned()).collect();
        all.append(&mut level);
        level = next;
    }
    all
}

/// Pick an item of the open menu by id or label (for `ui.menuPick`).
pub fn pick(app: &mut SolveApp, key: &str) -> Result<Value, String> {
    close_if_another_design(app);
    let Some(at) = app.viewport.context_menu else { return Err("no menu is open".into()) };
    let target = app.menu.target.clone();
    let mut all = if radial_active(app) { radial_items(app) } else { Vec::new() };
    all.extend(entries(app, &target));
    let item =
        all.into_iter().find(|i| !i.is_sep() && !i.is_heading() && (i.id == key || i.label == key)).ok_or_else(|| format!("no menu item `{key}`"))?;
    if !item.enabled {
        return Err(format!("`{}` is disabled", item.label));
    }
    if !item.children.is_empty() && !item.submenu_action && item.id != "ui.appearance" {
        return Err(format!("`{}` only opens a flyout: pick one of its entries", item.label));
    }
    close(app);
    run_item(app, &item, at);
    Ok(json!({ "ran": item.id, "label": item.label }))
}

pub use crate::ui_kit::menu::place;

#[cfg(test)]
fn radial_center(at: Pos2, screen: Rect) -> Pos2 {
    Menu::marking_center(at, screen)
}
#[cfg(test)]
fn sector(offset: Vec2) -> Option<usize> {
    Menu::marking_sector(offset)
}
#[cfg(test)]
fn list_place(center: Pos2, height: f32, screen: Rect) -> Pos2 {
    Menu::marking_list_place(center, height, screen)
}

/// Show the open menu, the rename box and the Properties window.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    dismiss_if_browser_took(app);
    if let Some((at, target, pen)) = app.menu.pending.clone()
        && app.synthetic.is_empty()
    {
        app.menu.pending = None;
        let held = crate::tool_modifiers::Held::default();
        match target {
            Target::Viewport if pen && app.preferences.pen_wheel => crate::pen_wheel::open(app, at, held, false),
            Target::Viewport => open(app, at, held),
            target => open_for(app, at, target),
        }
    }
    let marking = app.preferences.navigation.radial_context_menu && !crate::mouse_gesture::active(app);
    let can_start = app.tool.is_none()
        && app.dialog.is_none()
        && app.preferences.navigation.nav != crate::prefs::OPENSCAD_NAV
        && app.viewport.context_menu.is_none()
        && app.viewport.mouse.is_some();
    if let Some(at) = Menu::marking_trigger(ctx, egui::Id::unique("sc_context_menu"), marking, can_start) {
        open(app, at, crate::tool_modifiers::Held::from_modifiers(ctx.input(|input| input.modifiers)));
    }
    if !marking {
        app.menu.radial = false;
    }
    show_rename(app, ctx);
    crate::design_properties::show_object(app, ctx);
    crate::quick_menu::watch(app, ctx);
    close_if_another_design(app);
    if app.viewport.context_menu.is_none() {
        return;
    }
    if app.menu.window.is_some_and(|window| window != ctx.viewport_id()) {
        // A popped-out panel's window draws its menu (`show_in_window`).
        close_on_input_elsewhere(app, ctx);
        return;
    }
    show_menu(app, ctx);
}

/// Draw the open menu in `ctx`'s window and act on its picks and on clicks outside it.
fn show_menu(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(at) = app.viewport.context_menu else { return };
    if !app.preferences.navigation.radial_context_menu || crate::mouse_gesture::active(app) {
        app.menu.radial = false;
    }
    let target = app.menu.target.clone();
    // The pen wheel is learned by direction: its wedges come from the one list, whatever stands in
    // a submenu.
    let mut list = if app.menu.wheel.is_some() { items(app, &target) } else { shown(app, &target) };
    show_current_keys(app, &mut list);
    each_item(&mut list, &mut |item: &mut Item| item.submenu_action = item.id == "ui.appearance" && !item.children.is_empty());
    if target == Target::Workspace {
        list = workspace_rows(list);
    }
    let pointer = ctx.pointer_hover_pos();
    let just_opened = !std::mem::replace(&mut app.menu.shown, true);
    let id = egui::Id::unique("sc_context_menu");
    if app.menu.wheel.is_some() {
        if let Some(item) = crate::pen_wheel::show(app, ctx, at, &list) {
            run_item(app, &item, at);
        }
        // More… shows the list from the next frame on.
        app.menu.shown = false;
        return;
    }
    let output = if app.menu.radial {
        Menu::marking_popup(ctx, id, at, &list, &radial_items(app), just_opened)
    } else {
        Menu::popup(ctx, id, app.menu.opener.map_or(MenuAnchor::Point(at), MenuAnchor::Rect), &list, just_opened)
    };
    if target == Target::Quick && output.depth == 0 && output.rect.is_some_and(|rect| crate::quick_menu::left(rect, pointer)) {
        close(app);
        return;
    }
    let popped_out = app.menu.window.is_some();
    if output.close {
        close(app);
    }
    if let Some(item) = output.picked {
        if !item.keep_open {
            close(app);
        }
        if popped_out {
            app.menu.deferred = Some((item, at));
        } else {
            run_item(app, &item, at);
        }
    }
}

fn show_rename(app: &mut SolveApp, ctx: &egui::Context) {
    // Feature-history folders own their editor inside the row. Keep the shared rename state so
    // automation and keyboard handling still use the same path, but do not draw the floating box.
    if app.preferences.timeline_left && matches!(app.menu.rename.as_ref().map(|rename| &rename.what), Some(RenameWhat::TimelineGroup(_))) {
        return;
    }
    if app.menu.rename.as_ref().is_some_and(|r| r.inline) {
        return;
    }
    let Some(mut r) = app.menu.rename.take() else { return };
    let mut done: Option<bool> = None;
    let resp =
        Container::new(ctx, Surface::Popup).area(egui::Id::unique("sc_rename")).fixed_pos(r.at).constrain(true).order(egui::Order::Foreground).show(
            ctx,
            |ui| {
                done = crate::ui_kit::rename_menu(ui, &mut r.text, &mut r.focused);
            },
        );
    if ctx.input(|i| i.pointer.any_pressed()) && !resp.response.contains_pointer() && r.focused {
        done = Some(true);
    }
    match done {
        // A refused name keeps the box open, focused with the name selected; the status line says
        // why.
        Some(true) => {
            if commit_rename(app, &r).is_err() {
                r.focused = false;
                app.menu.rename = Some(r);
            }
        }
        Some(false) => {}
        None => app.menu.rename = Some(r),
    }
}

/// Finish a rename from automation: commit (true) or cancel. A refused name is the error and
/// leaves the rename in progress, as the box stays open for a person.
pub fn finish_rename(app: &mut SolveApp, text: Option<&str>, commit: bool) -> Result<(), String> {
    crate::documents::give_up_renames_of_other_designs(app);
    let Some(mut r) = app.menu.rename.take() else { return Err("no rename in progress".into()) };
    if let Some(s) = text {
        r.text = s.to_string();
    }
    if commit && let Err(e) = commit_rename(app, &r) {
        // The box takes the keyboard again with the name selected, as after a refused Enter.
        r.focused = false;
        app.menu.rename = Some(r);
        return Err(e);
    }
    Ok(())
}

/// How the workspace menu shows one of SolidCraft's workspaces ([`Target::Workspace`]): the slug of
/// its handle (`workspace:menu:<slug>`), the message ids of its description and of its tab list,
/// and its accent ramp (`None`: the main accent).
struct WorkspaceStyle {
    slug: &'static str,
    description: &'static str,
    tabs: &'static str,
    ramp: Option<solidcraft_theme::AccentRamp>,
}

fn workspace_style(item: &Item) -> Option<WorkspaceStyle> {
    if item.params.as_ref().and_then(|params| params.get("workspace")).and_then(Value::as_str).is_some_and(|id| id.starts_with("plugin:")) {
        return Some(WorkspaceStyle {
            slug: "plugin",
            description: if item.enabled { "ui.plugin_workspace.description" } else { "ui.plugin_workspace.unavailable" },
            tabs: "ui.plugin_workspace.tabs",
            ramp: None,
        });
    }
    let (slug, description, tabs, ramp) = match item.label.as_str() {
        "Design" => ("design", "ui.workspace_design_description", "ui.workspace_design_tabs", None),
        "Render" => ("render", "ui.workspace_render_description", "ui.workspace_render_tabs", Some(solidcraft_theme::AccentRamp::Render)),
        "Drawing" => ("drawing", "ui.workspace_drawing_description", "ui.workspace_drawing_tabs", None),
        _ => return None,
    };
    Some(WorkspaceStyle { slug, description, tabs, ramp })
}

/// The workspace menu's rows: its heading, then each workspace as a large row with its
/// description, its ribbon tabs and a Current badge on the one you are in.
fn workspace_rows(list: Vec<Item>) -> Vec<Item> {
    let mut rows = vec![Item::heading(tr!("ui.ribbon_workspace"))];
    rows.extend(list.into_iter().map(|mut item| {
        let Some(style) = workspace_style(&item) else { return item };
        item.aliases.push(format!("workspace:menu:{}", style.slug));
        // Translate each tab even when this composed message falls back to English.
        let tabs = solidcraft_ui_text::tr_by_id(style.tabs)
            .split('·')
            .map(|label| solidcraft_ui_text::tr_label(label.trim()))
            .collect::<Vec<_>>()
            .join(" · ");
        let badge = (item.shortcut == "current").then(|| tr!("ui.workspace_current").to_string());
        item.detail(crate::ui_kit::ItemDetail {
            lines: vec![solidcraft_ui_text::tr_by_id(style.description).to_string(), tabs],
            badge,
            ramp: style.ramp,
        })
    }));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    /// Installs one plugin per manifest `entries` list, as the folder scan finds them.
    fn with_plugins(h: &mut crate::scenario::Harness, plugins: &[(&str, Value)]) {
        let root = h.dir.join("context-plugins");
        let _ = std::fs::remove_dir_all(&root);
        for (id, entries) in plugins {
            let package = root.join(id);
            std::fs::create_dir_all(&package).unwrap();
            std::fs::write(package.join("entry.wasm"), []).unwrap();
            let manifest = json!({"id":id,"name":id,"version":"1","capabilities":["commands@0.1"],
                "runtime":{"module":"entry.wasm","commands":[],"entries":entries}});
            std::fs::write(package.join("plugin.json"), manifest.to_string()).unwrap();
        }
        h.app.session.plugin_state.plugins_dir = Some(root);
        crate::plugin_slots::invalidate(&mut h.app);
        crate::plugin_slots::refresh(&mut h.app);
        crate::plugin_slots::wait_for_discovery(&mut h.app);
    }

    fn ids(menu: &[Item]) -> Vec<String> {
        menu.iter().map(|i| i.id.clone()).collect()
    }

    /// The places whose entries `target`'s menu offers, from [`one_entry_per_place`].
    fn offered(app: &SolveApp, target: &Target) -> Vec<String> {
        let all = entries(app, target);
        all.iter().filter_map(|i| i.id.strip_prefix("plugin_slot:places.")).map(str::to_owned).collect()
    }

    fn one_entry_per_place(h: &mut crate::scenario::Harness) {
        let places = ["body", "face", "edge", "sketch", "open_sketch", "sketch_entity", "sketch_dimension"];
        let entries: Vec<Value> = places.iter().map(|p| json!({"name": p.replace('_', "-"), "slots":[{"kind":"context","name":p}]})).collect();
        with_plugins(h, &[("places", json!(entries))]);
    }

    #[test]
    fn a_plugins_context_slot_adds_its_row_only_to_the_menu_of_its_place() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A"})).unwrap();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[20,0,0],"body_name":"B"})).unwrap();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let line = h.app.run("sketch.line", json!({"points":[[0,40],[20,47]],"connect":false,"infer":false})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        h.app.run("sketch.dimension", json!({"entities":[line],"value":30})).unwrap();
        let glyphs = h.app.run("sketch.glyphs", json!({})).unwrap();
        let dimension = glyphs["glyphs"].as_array().unwrap().iter().find(|g| g["param"].is_string()).unwrap()["id"].as_str().unwrap().to_owned();
        let level = h.app.run("sketch.constrainer", json!({"entities":[line]})).unwrap()["constraint"].as_str().unwrap().to_owned();
        one_entry_per_place(&mut h);

        // In the open sketch.
        let curve = Sel::SketchCurve { id: line.clone(), sketch: None };
        let dimension = Sel::SketchConstraint { id: dimension };
        for (selection, places) in [
            (vec![], vec!["open-sketch"]),
            (vec![curve.clone()], vec!["sketch-entity"]),
            (vec![dimension.clone()], vec!["sketch-dimension"]),
            (vec![dimension, curve], vec!["sketch-dimension", "sketch-entity"]),
            (vec![Sel::ExternalSketchCurve { sketch, id: line.clone() }], vec!["sketch-entity"]),
            (vec![Sel::SketchConstraint { id: level }], vec!["open-sketch"]),
            (vec![Sel::Profile { sketch, index: 0 }], vec!["open-sketch"]),
        ] {
            h.app.session.selection = selection.clone();
            assert_eq!(offered(&h.app, &Target::Viewport), places, "{selection:?}");
        }

        // Outside it.
        h.app.session.selection.clear();
        h.app.run("sketch.finish", json!({})).unwrap();
        let body = |name: &str| Sel::Body { name: name.into() };
        let face = Sel::Face { body: "A".into(), index: 0, point: cad_values::Vec3::new(5.0, 5.0, 0.0) };
        let edge = Sel::Edge { body: "A".into(), index: 0, point: cad_values::Vec3::new(5.0, 0.0, 0.0) };
        for (selection, places) in [
            (vec![], vec![]),
            (vec![body("A"), body("B")], vec!["body"]),
            (vec![face.clone()], vec!["face"]),
            (vec![edge.clone()], vec!["edge"]),
            (vec![face, edge], vec!["face", "edge"]),
            (vec![Sel::ExternalSketchCurve { sketch, id: line.clone() }], vec!["sketch"]),
            (vec![Sel::Feature { id: sketch }], vec!["sketch"]),
        ] {
            h.app.session.selection = selection.clone();
            assert_eq!(offered(&h.app, &Target::Viewport), places, "{selection:?}");
        }

        // A row of the Browser or History, only while the selection holds what the row is.
        let (row_a, row_sketch, step) = (Target::Body { name: "A".into() }, Target::Sketch { id: sketch }, Target::Timeline { feature: sketch });
        h.app.session.selection = vec![body("A")];
        assert_eq!(offered(&h.app, &row_a), ["body"]);
        assert!(offered(&h.app, &row_sketch).is_empty() && offered(&h.app, &step).is_empty());
        h.app.session.selection = vec![body("B"), Sel::Feature { id: sketch }];
        assert!(offered(&h.app, &row_a).is_empty());
        assert_eq!((offered(&h.app, &row_sketch), offered(&h.app, &step)), (vec!["sketch".into()], vec!["sketch".into()]));
        for part in [Sel::ExternalSketchCurve { sketch, id: line }, Sel::Profile { sketch, index: 0 }] {
            h.app.session.selection = vec![part];
            assert_eq!(offered(&h.app, &row_sketch), ["sketch"], "its row stays selected while a part of it is");
        }
        h.app.run("select.all", json!({})).unwrap();
        assert_eq!(offered(&h.app, &row_a), ["body"]);
    }

    /// Opens the menu with a real right-click `at` a place and gives the places it offers.
    fn right_clicked(h: &mut crate::scenario::Harness, at: &Value) -> Vec<String> {
        close(&mut h.app);
        h.frames(1);
        h.step(&json!({"click": at, "button": "right"})).unwrap();
        assert!(h.app.viewport.context_menu.is_some(), "a menu opened at {at}");
        offered(&h.app, &h.app.menu.target)
    }

    /// A right-click leaves a section's cut face, a plane and an axis unselected, so what is still
    /// selected elsewhere is not what the menu is about: no plugin row acts on it.
    #[test]
    fn a_right_click_on_what_it_leaves_unselected_offers_no_plugin_rows() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"corner":[0,40,0],"body_name":"A"})).unwrap();
        h.app.run("inspect.section", json!({"plane":"XZ","at":55,"flip":true})).unwrap();
        h.app.session.visibility.origin_hidden = Some(false);
        one_entry_per_place(&mut h);
        h.call("ui.view", json!({"view":"fit"}));
        h.settle();
        let (top, cut) = (json!({"world": [20, 65, 20]}), json!({"world": [20, 55, 10]}));
        assert_eq!(right_clicked(&mut h, &top), ["face"]);
        let face = h.app.session.selection.clone();
        assert_eq!(right_clicked(&mut h, &cut), Vec::<String>::new(), "on the cut face");
        assert!(h.app.menu.section_plane.is_some(), "the pointer was on the cut face");
        assert_eq!(h.app.session.selection, face, "it keeps the selection");
        assert_eq!(right_clicked(&mut h, &json!({"plane": "XZ"})), Vec::<String>::new(), "on the plane");
        assert_eq!((h.app.menu.plane.as_deref(), &h.app.session.selection), (Some("XZ"), &face));
        assert_eq!(right_clicked(&mut h, &top), ["face"], "and on the face again, its rows are back");
        h.app.session.selection = vec![Sel::Body { name: "A".into() }];
        assert_eq!(right_clicked(&mut h, &cut), ["body"], "a selected body's cut face is part of it");
    }

    /// The rows are for what the menu opened on: a selection a program changes under the open menu
    /// takes them away, so a pick never acts on something the user did not click.
    #[test]
    fn a_selection_changed_under_the_open_menu_takes_its_plugin_rows_away() {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 20)] {
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"body_name":name})).unwrap();
        }
        one_entry_per_place(&mut h);
        h.app.session.selection = vec![Sel::Body { name: "A".into() }];
        let target = Target::Body { name: "A".into() };
        for target in [target, Target::Viewport] {
            h.app.session.selection = vec![Sel::Body { name: "A".into() }];
            open_for(&mut h.app, egui::pos2(300.0, 300.0), target.clone());
            assert_eq!(offered(&h.app, &target), ["body"]);
            h.app.session.selection = vec![Sel::Body { name: "A".into() }, Sel::Body { name: "B".into() }];
            assert!(offered(&h.app, &target).is_empty(), "{target:?}");
            assert!(pick(&mut h.app, "plugin_slot:places.body").is_err());
        }
    }

    /// The packages are found by a scan and read again when a row is picked: one replaced in
    /// between, whose entry no longer names the place, doesn't run from the row the old one had.
    #[test]
    fn a_row_of_a_replaced_package_runs_only_while_it_still_names_the_place() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A"})).unwrap();
        let slots = |place: &str| json!([{"name":"run","slots":[{"kind":"context","name":place}]}]);
        with_plugins(&mut h, &[("tidy", slots("body"))]);
        let manifest = h.dir.join("context-plugins/tidy/plugin.json");
        let was = std::fs::read_to_string(&manifest).unwrap();
        for (now, opens) in [(was.replace("\"body\"", "\"face\""), 0), (was.replace("\"version\":\"1\"", "\"version\":\"2\""), 1)] {
            assert_ne!(now, was);
            std::fs::write(&manifest, now).unwrap();
            h.app.session.selection = vec![Sel::Body { name: "A".into() }];
            open_for(&mut h.app, egui::pos2(300.0, 300.0), Target::Viewport);
            pick(&mut h.app, "plugin_slot:tidy.run").unwrap();
            assert_eq!(h.app.plugin_menu.dialogs.len(), opens);
        }
    }

    /// A 3D sketch's points are picked by an id that names their sketch.
    #[test]
    fn a_right_click_on_a_3d_sketchs_point_is_about_that_sketch() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let mut sketch = |at: [i32; 3]| {
            let id = h.app.run("sketch.create3d", json!({})).unwrap()["sketch"].as_u64().unwrap();
            h.app.run("sketch.point3d", json!({"point": at})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            id
        };
        let (first, _) = (sketch([0, 0, 0]), sketch([30, 20, 10]));
        h.app.preferences.select_3d_curve_points = true;
        one_entry_per_place(&mut h);
        h.call("ui.view", json!({"view":"fit"}));
        h.settle();
        assert_eq!(right_clicked(&mut h, &json!({"world": [30, 20, 10]})), ["sketch"], "{:?}", h.app.session.selection);
        let other = h.app.session.selection.clone();
        assert!(matches!(&other[..], [Sel::SketchPoint { id }] if id.contains(':')), "{other:?}");
        // While the first is edited, its own point is an entity of it and the other's is not.
        close(&mut h.app);
        h.app.run("sketch.edit", json!({"sketch": first})).unwrap();
        h.app.session.selection = vec![Sel::SketchPoint { id: format!("{first}:p:0") }];
        assert_eq!(offered(&h.app, &Target::Viewport), ["sketch-entity"]);
        h.app.session.selection = other;
        assert_eq!(offered(&h.app, &Target::Viewport), ["open-sketch"]);
    }

    #[test]
    fn plugin_rows_come_after_the_menus_own_and_only_from_enabled_plugins_with_the_slot() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A"})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "A".into() }];
        let own = ids(&items(&h.app, &Target::Viewport));
        with_plugins(&mut h, &[("older", json!([{"name":"make","slots":[{"kind":"menu","name":"File"},{"kind":"ribbon","name":"Inspect"}]}]))]);
        assert_eq!(ids(&items(&h.app, &Target::Viewport)), own, "a plugin without the slot changes no menu");

        with_plugins(&mut h, &[("tidy", json!([{"name":"run","slots":[{"kind":"context","name":"body","label":"Tidy up"}]}]))]);
        let menu = items(&h.app, &Target::Viewport);
        let (kept, added) = menu.split_at(own.len());
        assert_eq!(ids(kept), own);
        assert_eq!(ids(added), ["-", "plugin_slot:tidy.run"]);
        assert!(ids(&shown(&h.app, &Target::Viewport)).ends_with(&ids(added)), "last below the submenus too");
        assert_eq!(added[1].label, "tidy · Tidy up");
        assert_eq!(&*added[1].icon, crate::plugin_slots::items(&h.app, crate::plugin_slots::Slot::Context(ContextPlace::Body))[0].icon);

        h.app.preferences.disabled_plugins.insert("tidy".into());
        assert_eq!(ids(&items(&h.app, &Target::Viewport)), own);
    }

    #[test]
    fn more_than_three_plugin_rows_fold_into_one_flyout() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A"})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "A".into() }];
        let own = items(&h.app, &Target::Viewport).len();
        let entries = |n: usize| -> Value {
            (0..n).map(|i| json!({"name":format!("e{i}"),"slots":[{"kind":"context","name":"body"},{"kind":"context","name":"face"}]})).collect()
        };
        let added = |h: &crate::scenario::Harness| items(&h.app, &Target::Viewport).split_off(own);
        with_plugins(&mut h, &[("few", entries(3))]);
        assert_eq!(added(&h).len(), 4, "a separator and three rows");
        with_plugins(&mut h, &[("few", entries(3)), ("more", entries(1))]);
        let rows = added(&h);
        assert_eq!((rows.len(), rows[1].children.len()), (2, 4), "a separator and one flyout");
        assert!(ids(&shown(&h.app, &Target::Viewport)).ends_with(&ids(&rows)), "last below the submenus too");
    }

    #[test]
    fn repeat_item_translates_the_command_and_template() {
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.last_command = Some(("solid.fillet".into(), "Fillet".into()));
        {
            let _german = solidcraft_ui_text::scope("de");
            h.app.preferences.language = "de".into();
            let menu = items(&h.app, &Target::Viewport);
            let repeat = menu.iter().find(|i| i.id == "ui.repeat").expect("Repeat item");
            assert_eq!(repeat.label, "Wiederholen: Verrunden");
        }
        {
            let _english = solidcraft_ui_text::scope("en");
            h.app.preferences.language = "en".into();
            let menu = items(&h.app, &Target::Viewport);
            let repeat = menu.iter().find(|i| i.id == "ui.repeat").expect("Repeat item");
            assert_eq!(repeat.label, "Repeat Fillet");
        }
    }

    /// #28152: Show/Hide on a construction row changes only the plane when a body has its name,
    /// from the plane's own menu and from its Features row menu.
    #[test]
    fn show_hide_on_a_plane_sharing_a_bodys_name_changes_only_the_plane() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Top Plate"})).unwrap();
        let plane = h.app.run("construct.plane.offset", json!({"base": {"face": [5, 5, 10]}, "offset": 2, "name": "Top Plate"})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        for menu in [plane_items(&h.app, plane), feature_items(&h.app, plane)] {
            let item = menu.into_iter().find(|i| i.id == "ui.originPart").expect("a Show/Hide item");
            run_item(&mut h.app, &item, Pos2::ZERO);
            assert_eq!(h.app.session.visibility.hidden_origin, ["Top Plate"]);
            assert!(h.app.session.body_visible("Top Plate"), "the body stays shown");
            let item = plane_items(&h.app, plane).into_iter().find(|i| i.id == "ui.originPart").unwrap();
            run_item(&mut h.app, &item, Pos2::ZERO);
            assert!(h.app.session.visibility.hidden_origin.is_empty());
        }
    }

    /// Swap Shown and Hidden from the viewport's menu and from its key, with Show All's key beside
    /// it; started by the key, it counts an Origin the preference hides as hidden.
    #[test]
    fn swap_shown_and_hidden_from_the_menu_and_its_key() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Hidden;
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "A"})).unwrap();
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "body_name": "B"})).unwrap();
        h.app.run("browser.visibility", json!({"items": ["A"], "visible": false})).unwrap();
        assert!(!h.app.origin_shown());
        let menu = items(&h.app, &Target::Viewport);
        let show_all = menu.iter().find(|i| i.id == "ui.showAll").expect("Show All");
        assert_eq!(show_all.shortcut, crate::ui_kit::chord_label("Ctrl+Shift+U"));
        let swap = menu.iter().find(|i| i.id == "browser.swap_visibility").expect("Swap Shown and Hidden").clone();
        assert_eq!(swap.shortcut, crate::ui_kit::chord_label("Ctrl+Shift+B"));
        run_item(&mut h.app, &swap, Pos2::ZERO);
        assert!(h.app.session.visibility.swapped);
        assert!(h.app.session.body_visible("A") && !h.app.session.body_visible("B"));
        assert!(h.app.origin_shown(), "the Origin the preference hid shows");
        // The key starts the same command: swapped back, exactly as before.
        h.app.start("browser.swap_visibility");
        assert!(!h.app.session.visibility.swapped);
        assert!(!h.app.session.body_visible("A") && h.app.session.body_visible("B"));
        assert!(!h.app.origin_shown());
        h.app.start("browser.show_all");
        assert!(h.app.session.body_visible("A") && h.app.session.body_visible("B"));
    }

    /// Show/Hide All Bodies from the viewport's menu, with nothing selected and no key of its own
    /// (#36130): the second time, the body hidden before stays hidden.
    #[test]
    fn all_bodies_hide_and_come_back_from_the_menu() {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("A", 0), ("B", 20), ("C", 40)] {
            h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [x, 0, 0], "body_name": name})).unwrap();
        }
        h.app.run("browser.visibility", json!({"items": ["B"], "visible": false})).unwrap();
        h.app.session.clear_selection();
        let shown = |h: &crate::scenario::Harness| ["A", "B", "C"].map(|name| h.app.session.body_visible(name));
        for expected in [[false; 3], [true, false, true]] {
            let item = items(&h.app, &Target::Viewport)
                .into_iter()
                .find(|i| i.id == "ui.menu.inspect")
                .and_then(|menu| menu.children.into_iter().find(|i| i.id == "browser.toggle_bodies"))
                .expect("Inspect > Show/Hide All Bodies");
            assert_eq!(item.shortcut, "");
            run_item(&mut h.app, &item, Pos2::ZERO);
            assert_eq!(shown(&h), expected);
        }
        // Started by a key a user gives it, it is the same command.
        h.app.start("browser.toggle_bodies");
        assert_eq!(shown(&h), [false; 3]);
    }

    #[test]
    fn view_family_handles_its_menu_items() {
        let mut h = crate::scenario::Harness::new();
        for id in [
            "ui.hide",
            "ui.show",
            "ui.showAll",
            "ui.showAllBodies",
            "ui.isolate",
            "ui.unisolate",
            "ui.findBrowser",
            "ui.findTimeline",
            "ui.origin",
            "ui.unsection",
            "ui.analysisVisible",
            "ui.sectionView",
            "ui.sectionViewOff",
            "ui.removeSectionPlane",
            "ui.editSection",
            "ui.editSectionView",
            "ui.sectionVisible",
            "ui.fit",
            "ui.zoomTo",
            "ui.home",
            "ui.hideSketch",
            "ui.showSketch",
            "ui.sketchDims",
            "ui.sketchProfile",
            "ui.isolateOccurrence",
            "ui.setHome",
            "ui.navigatorStyle",
            "ui.navigatorPosition",
            "ui.navigatorSize",
            "ui.navPreset",
            "ui.findJoint",
            "ui.newView",
            "ui.saveSection",
            "ui.editSavedSection",
            "ui.savedSectionVisible",
            "ui.deleteSavedSection",
            "ui.restoreView",
            "ui.updateView",
            "ui.folderVisible",
            "ui.groupContentsVisible",
            "ui.bodiesFolderVisible",
            "ui.sketchesFolderVisible",
            "ui.canvasesFolderVisible",
            "ui.originAll",
            "ui.originPart",
            "ui.lookAt",
            "ui.lookAtSection",
            "ui.nav",
            "ui.customOpacity",
        ] {
            assert!(crate::context_menu_view::run(&mut h.app, &act(id, id, ""), &Value::Null, &[], Pos2::ZERO), "{id}");
        }
        assert!(!crate::context_menu_view::run(&mut h.app, &act("ui.clear", "Clear", ""), &Value::Null, &[], Pos2::ZERO));
    }

    #[test]
    fn radial_customization_keeps_defaults_and_saves_independent_menu_orders() {
        let mut config = crate::radial_context::Config::default();
        assert_eq!(
            config.tools(false),
            ["repeat", "delete", "solid.press_pull", "solid.hole", "sketch.create", "solid.extrude", "undo", "solid.move"]
        );
        let sketch = config.tools(true);
        config.set_tools(false, vec!["solid.hole".into(), "undo".into()]);
        let saved = serde_json::to_value(&config).unwrap();
        let restored: crate::radial_context::Config = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.tools(false), ["solid.hole", "undo"]);
        assert_eq!(restored.tools(true), sketch);
        config.set_tools(false, Vec::new());
        assert!(config.tools(false).is_empty(), "removing the last tool is an explicit empty menu");
        config.reset(false);
        assert_eq!(config, crate::radial_context::Config::default());
    }

    #[test]
    fn radial_customization_bounds_unknown_duplicate_and_excessive_tools() {
        let config: crate::radial_context::Config = serde_json::from_value(json!({"model":["missing.command", "undo", "undo", "delete", "repeat", "view.front", "view.back", "view.top", "view.bottom", "view.left", "view.right"]})).unwrap();
        let tools = config.tools(false);
        assert_eq!(tools.len(), 8);
        assert_eq!(&tools[..3], ["undo", "delete", "repeat"]);
        assert!(!tools.contains(&"missing.command".to_string()));
    }

    #[test]
    fn customized_radial_items_keep_dynamic_enablement_and_repeat_shortcut() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.radial_tools.set_tools(false, vec!["undo".into(), "repeat".into(), "delete".into()]);
        let items = radial_items(&h.app);
        assert_eq!(items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["edit.undo", "ui.repeat", "ui.delete"]);
        assert!(items.iter().all(|i| !i.enabled));
        assert_eq!(items[1].shortcut, crate::keymap::display_for(&h.app, "edit.repeat").unwrap_or_default());
    }

    #[test]
    fn radial_customization_editor_removes_reorders_adds_and_restores_tools() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1280,"height":720}));
        h.call("ui.prefs", json!({"open":"Navigation"}));
        h.app.menu.radial_editor = true;
        h.settle();
        let restore = crate::scenario::rect_of("radial:restore").expect("editor restore button");
        assert_eq!(
            h.ctx.layer_id_at(restore.center()),
            Some(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("sc_radial_editor"))),
            "the editor must be above Preferences, not merely registered behind it"
        );
        let defaults = h.app.preferences.radial_tools.tools(false);
        h.step(&json!({"click":{"handle":"radial:remove:0"}})).unwrap();
        assert_eq!(h.app.preferences.radial_tools.tools(false), defaults[1..]);
        h.step(&json!({"click":{"handle":"radial.down:0"}})).unwrap();
        assert_eq!(h.app.preferences.radial_tools.tools(false).first(), defaults.get(2));
        h.step(&json!({"click":{"handle":"radial:add"}})).unwrap();
        assert_eq!(h.app.preferences.radial_tools.tools(false).len(), 8);
        h.step(&json!({"click":{"handle":"radial:restore"}})).unwrap();
        assert_eq!(h.app.preferences.radial_tools, crate::radial_context::Config::default());
    }

    #[test]
    fn radial_customization_button_opens_the_editor_from_home() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = true;
        h.call("ui.prefs", json!({"open":"Navigation"}));
        for _ in 0..16 {
            let page = crate::scenario::rect_of("dialog:page_body").expect("Navigation page body");
            if crate::scenario::rect_of("prefs:radial_customize").is_some_and(|rect| page.contains(rect.center())) {
                break;
            }
            h.call("ui.scroll", json!({"x":page.center().x,"y":page.center().y,"delta":-100}));
            h.frames(20);
        }
        h.step(&json!({"click":{"handle":"prefs:radial_customize"}})).unwrap();
        assert!(h.app.menu.radial_editor);
        assert!(crate::scenario::rect_of("radial:restore").is_some(), "the editor is drawn on Home as well as the model");
        h.step(&json!({"click":{"handle":"radial:remove:0"}})).unwrap();
        assert_ne!(h.app.preferences.radial_tools, crate::radial_context::Config::default());
        h.call("ui.prefs", json!({"button":"cancel"}));
        h.frames(2);
        assert!(!h.app.menu.radial_editor, "Cancel closes the child editor");
        assert_eq!(h.app.preferences.radial_tools, crate::radial_context::Config::default());
    }

    #[test]
    fn customized_radial_workspace_action_returns_to_design() {
        let mut h = crate::scenario::Harness::new();
        crate::render_workspace::enter(&mut h.app, true).unwrap();
        assert!(crate::render_workspace::active(&h.app));
        let item = crate::radial_context::item(&h.app, "ui.workspace.design").unwrap();
        run_item(&mut h.app, &item, Pos2::ZERO);
        assert!(!crate::render_workspace::active(&h.app));
        assert!(!crate::radial_context::item(&h.app, "ui.finishSketch").unwrap().enabled);
    }

    /// #320: a selected sketch dimension gets the Toggle Driven Dimension item, it round-trips
    /// driving -> driven -> driving, and non-dimension selections get no such item.
    #[test]
    fn dimension_menu_toggles_driving_driven_and_other_selections_get_no_item() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let sid = h.app.session.active_sketch.unwrap();
        let l = h.app.run("sketch.line", json!({"points":[[0,0],[20,0]],"connect":false,"infer":false})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let dparam = h.app.run("sketch.dimension", json!({"entities":[l],"value":10})).unwrap()["param"].as_str().unwrap().to_owned();
        let dim = h.app.run("sketch.glyphs", json!({})).unwrap()["glyphs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["param"].as_str() == Some(dparam.as_str()))
            .and_then(|x| x["id"].as_str())
            .expect("the dimension glyph carries its constraint id")
            .to_owned();
        let horiz = h.app.run("sketch.constrainer", json!({"entities":[l]})).unwrap()["constraint"].as_str().unwrap().to_owned();
        let is_driven = |h: &crate::scenario::Harness| {
            crate::open_meshing::session_world(&h.app.session).sketch(sid).unwrap().sketch.constraints.iter().any(|c| c.id == dim && c.driven)
        };

        // A selected dimension offers the toggle, aimed at that constraint.
        h.app.session.selection = vec![Sel::SketchConstraint { id: dim.clone() }];
        let menu = items(&h.app, &Target::Viewport);
        let item = menu.iter().find(|i| i.id == "sketch.toggle_driven").expect("a selected dimension must offer Toggle Driven Dimension");
        assert!(item.enabled);
        assert_eq!(item.params, Some(json!({"constraint": dim})));

        // Running it flips the state both ways.
        run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
        assert!(is_driven(&h), "the dimension is driven now");
        let menu = items(&h.app, &Target::Viewport);
        let item = menu.iter().find(|i| i.id == "sketch.toggle_driven").expect("a driven dimension still offers the toggle");
        run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
        assert!(!is_driven(&h), "and driving again");

        // A non-dimension constraint, and a plain curve, get no toggle item.
        h.app.session.selection = vec![Sel::SketchConstraint { id: horiz }];
        assert!(!items(&h.app, &Target::Viewport).iter().any(|i| i.id == "sketch.toggle_driven"), "a horizontal constraint is not a dimension");
        h.app.session.selection = vec![Sel::SketchCurve { id: l, sketch: None }];
        assert!(!items(&h.app, &Target::Viewport).iter().any(|i| i.id == "sketch.toggle_driven"));
    }

    /// #17189: Toggle Driven Dimension started from a shortcut or the command search (no params)
    /// acts on the selected dimension, as the menu item does; with nothing selected it says what to
    /// pick instead of failing with "`constraint` must be a dimension id".
    #[test]
    fn toggle_driven_from_a_shortcut_acts_on_the_selected_dimension() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let sid = h.app.session.active_sketch.unwrap();
        let l = h.app.run("sketch.line", json!({"points":[[0,0],[20,0]],"connect":false,"infer":false})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let dparam = h.app.run("sketch.dimension", json!({"entities":[l],"value":10})).unwrap()["param"].as_str().unwrap().to_owned();
        let dim = h.app.run("sketch.glyphs", json!({})).unwrap()["glyphs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["param"].as_str() == Some(dparam.as_str()))
            .and_then(|x| x["id"].as_str())
            .expect("the dimension glyph carries its constraint id")
            .to_owned();
        let is_driven = |h: &crate::scenario::Harness| {
            crate::open_meshing::session_world(&h.app.session).sketch(sid).unwrap().sketch.constraints.iter().any(|c| c.id == dim && c.driven)
        };
        // Nothing selected: a hint, and no error naming a missing parameter.
        h.app.session.selection.clear();
        h.app.start("sketch.toggle_driven");
        let (text, _, error) = h.app.status.clone().expect("a message");
        assert!(!error && !text.contains("must be a dimension id"), "{text}");
        assert!(!is_driven(&h));
        // The selected dimension flips, both ways, as it does from the menu.
        h.app.session.selection = vec![Sel::SketchConstraint { id: dim.clone() }];
        h.app.start("sketch.toggle_driven");
        assert!(is_driven(&h), "the dimension is driven now");
        h.app.start("sketch.toggle_driven");
        assert!(!is_driven(&h), "and driving again");
    }

    /// #17189: Toggle Radius / Diameter started from a shortcut acts on the selected circle's
    /// dimension, as the menu item does.
    #[test]
    fn toggle_diameter_from_a_shortcut_acts_on_the_selected_dimension() {
        use solidcraft_engine::sketch::ConstraintKind;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let sid = h.app.session.active_sketch.unwrap();
        let c = h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":10})).unwrap()["curves"][0].as_str().unwrap().to_owned();
        let pc = h.app.run("sketch.dimension", json!({"entities":[c]})).unwrap()["param"].as_str().unwrap().to_owned();
        let dimension = |h: &crate::scenario::Harness| {
            crate::open_meshing::session_world(&h.app.session)
                .sketch(sid)
                .unwrap()
                .sketch
                .constraints
                .iter()
                .find(|k| matches!(k.kind, ConstraintKind::Radius { .. } | ConstraintKind::Diameter { .. }))
                .unwrap()
                .clone()
        };
        let before = dimension(&h);
        assert!(matches!(before.kind, ConstraintKind::Diameter { .. }), "{pc}: a circle is dimensioned by its diameter first");
        h.app.session.selection = vec![Sel::SketchConstraint { id: before.id.clone() }];
        h.app.start("sketch.toggle_diameter");
        assert!(matches!(dimension(&h).kind, ConstraintKind::Radius { .. }), "the diameter became a radius");
        h.app.start("sketch.toggle_diameter");
        assert!(matches!(dimension(&h).kind, ConstraintKind::Diameter { .. }), "and a diameter again");
    }

    /// #7499: a selected circle's dimension offers Toggle Radius / Diameter, which switches it
    /// both ways; a line's length does not.
    #[test]
    fn a_circle_dimension_menu_toggles_radius_and_diameter() {
        use solidcraft_engine::sketch::ConstraintKind;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let sid = h.app.session.active_sketch.unwrap();
        let c = h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":10})).unwrap()["curves"][0].as_str().unwrap().to_owned();
        let l = h.app.run("sketch.line", json!({"points":[[30,0],[50,0]],"connect":false,"infer":false})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let pc = h.app.run("sketch.dimension", json!({"entities":[c]})).unwrap()["param"].as_str().unwrap().to_owned();
        let pl = h.app.run("sketch.dimension", json!({"entities":[l],"value":20})).unwrap()["param"].as_str().unwrap().to_owned();
        let dim = |h: &crate::scenario::Harness, p: &str| {
            crate::open_meshing::session_world(&h.app.session)
                .sketch(sid)
                .unwrap()
                .sketch
                .constraints
                .iter()
                .find(|c| c.param.as_deref() == Some(p))
                .unwrap()
                .clone()
        };
        let did = dim(&h, &pc).id;

        h.app.session.selection = vec![Sel::SketchConstraint { id: did.clone() }];
        let menu = items(&h.app, &Target::Viewport);
        let item = menu.iter().find(|i| i.id == "sketch.toggle_diameter").expect("a circle's dimension must offer Toggle Radius / Diameter");
        assert!(item.enabled);
        assert_eq!(item.params, Some(json!({"constraint": did})));
        run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
        assert!(matches!(dim(&h, &pc).kind, ConstraintKind::Radius { .. }), "the diameter is a radius now");
        let menu = items(&h.app, &Target::Viewport);
        let item = menu.iter().find(|i| i.id == "sketch.toggle_diameter").expect("a radius still offers the toggle");
        run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
        assert!(matches!(dim(&h, &pc).kind, ConstraintKind::Diameter { .. }), "and a diameter again");

        h.app.session.selection = vec![Sel::SketchConstraint { id: dim(&h, &pl).id }];
        let menu = items(&h.app, &Target::Viewport);
        assert!(menu.iter().any(|i| i.id == "sketch.toggle_driven"));
        assert!(!menu.iter().any(|i| i.id == "sketch.toggle_diameter"), "a length is no radius");
    }

    /// #18107: with faces, edges or bodies selected, the view's menu offers Invert Selection, and
    /// running it selects the other faces of the body; with nothing selected it is not offered.
    #[test]
    fn the_view_menu_inverts_a_face_selection() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A"})).unwrap();
        h.app.session.selection.clear();
        assert!(!items(&h.app, &Target::Viewport).iter().any(|i| i.id == "select.invert"), "nothing to invert");
        h.app.run("select.set", json!({"items":[{"type":"face","body":"A","index":0}]})).unwrap();
        let menu = items(&h.app, &Target::Viewport);
        let item = menu.iter().find(|i| i.id == "select.invert").expect("faces offer Invert Selection");
        assert!(item.enabled);
        run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
        let faces: Vec<usize> =
            h.app.session.selection.iter().filter_map(|s| if let Sel::Face { index, .. } = s { Some(*index) } else { None }).collect();
        assert_eq!(faces, [1, 2, 3, 4, 5]);
    }

    /// #18097: the Select submenu of a face has Tangent Faces and Region beside Select Boundary, and
    /// the menu has no row for them outside it. Tangent Faces on one wall of a block with a rounded
    /// upright edge selects that wall, the round and the next wall.
    #[test]
    fn the_face_menu_selects_tangent_faces() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A"})).unwrap();
        h.app.run("solid.fillet", json!({"edges":[[0,0,5]],"radius":2})).unwrap();
        h.app.run("select.set", json!({"items":[{"type":"face","body":"A","point":[6,0,5]}]})).unwrap();
        let menu = shown(&h.app, &Target::Viewport);
        assert!(!menu.iter().any(|i| i.id.starts_with("select.")), "only in the submenu");
        let select = menu.iter().find(|i| i.id == "ui.menu.select").expect("a face offers Select");
        let rows: Vec<_> = select.children.iter().map(|i| (i.id.as_str(), i.label.to_string(), i.enabled)).collect();
        let at = rows.iter().position(|row| row.0 == "select.boundary").expect("Select Boundary");
        let row = |id: &'static str, label: &str| (id, label.to_string(), true);
        assert_eq!(
            rows[at..at + 3],
            [row("select.boundary", "Select Boundary"), row("select.tangent_faces", "Select Tangent Faces"), row("select.region", "Select Region")]
        );
        let item = select.children.iter().find(|i| i.id == "select.tangent_faces").expect("Select Tangent Faces");
        run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
        let faces = h.app.session.selection.iter().filter(|s| matches!(s, Sel::Face { body, .. } if body == "A")).count();
        assert_eq!((faces, h.app.session.selection.len()), (3, 3));
    }

    /// #20660: a point's distance from a construction line offers Toggle Radius / Diameter; the
    /// distance between two ordinary lines does not.
    #[test]
    fn a_distance_from_a_construction_line_offers_the_diameter_toggle() {
        use solidcraft_engine::sketch::ConstraintKind;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let sid = h.app.session.active_sketch.unwrap();
        let axis = h.app.run("sketch.line", json!({"points":[[0,0],[0,40]],"construction":true})).unwrap()["curves"][0].as_str().unwrap().to_owned();
        h.app.run("sketch.point", json!({"point":[5,10],"id":"rim"})).unwrap();
        let pr = h.app.run("sketch.dimension", json!({"entities":["rim", axis],"type":"distance"})).unwrap()["param"].as_str().unwrap().to_owned();
        let dim = |h: &crate::scenario::Harness, p: &str| {
            crate::open_meshing::session_world(&h.app.session)
                .sketch(sid)
                .unwrap()
                .sketch
                .constraints
                .iter()
                .find(|c| c.param.as_deref() == Some(p))
                .unwrap()
                .clone()
        };
        h.app.session.selection = vec![Sel::SketchConstraint { id: dim(&h, &pr).id }];
        let menu = items(&h.app, &Target::Viewport);
        let item = menu.iter().find(|i| i.id == "sketch.toggle_diameter").expect("a distance from a construction line offers the toggle");
        run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
        assert!(matches!(dim(&h, &pr).kind, ConstraintKind::LinearDiameter { .. }), "now a diameter");
        let menu = items(&h.app, &Target::Viewport);
        assert!(menu.iter().any(|i| i.id == "sketch.toggle_diameter"), "and it offers the way back");

        let l1 = h.app.run("sketch.line", json!({"points":[[30,0],[30,40]]})).unwrap()["curves"][0].as_str().unwrap().to_owned();
        let l2 = h.app.run("sketch.line", json!({"points":[[40,0],[40,40]]})).unwrap()["curves"][0].as_str().unwrap().to_owned();
        let p2 = h.app.run("sketch.dimension", json!({"entities":[l1, l2],"type":"distance"})).unwrap()["param"].as_str().unwrap().to_owned();
        h.app.session.selection = vec![Sel::SketchConstraint { id: dim(&h, &p2).id }];
        let menu = items(&h.app, &Target::Viewport);
        assert!(!menu.iter().any(|i| i.id == "sketch.toggle_diameter"), "two ordinary lines have no diameter");
    }

    /// A menu's rows act by ids and names that every design reuses. One still open when a program
    /// shows another design closes, so its Delete cannot take that design's feature.
    #[test]
    fn a_menu_closes_when_another_design_is_shown() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        crate::documents::new_design(&mut h.app);
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        h.frames(2);
        let id = h.app.session.doc.features[0].id;
        let at = egui::pos2(400.0, 300.0);
        open_for(&mut h.app, at, Target::Feature { id });
        h.frames(2);
        assert_eq!(describe(&h.app)["open"], true);

        assert_eq!(h.call("engine.execute", json!({"command": "view.next_tab"}))["ok"], true);
        // A pick before the next frame is refused too.
        let picked = h.call("ui.menuPick", json!({"item": "ui.delete"}));
        h.frames(2);
        assert_eq!(h.app.session.doc.features.len(), 1, "the other design keeps its box: {picked}");
        assert!(h.app.viewport.context_menu.is_none());

        // The same when the design is replaced in its tab.
        let id = h.app.session.doc.features[0].id;
        open_for(&mut h.app, at, Target::Feature { id });
        h.frames(2);
        assert_eq!(h.call("engine.execute", json!({"command": "file.new"}))["ok"], true);
        h.frames(2);
        assert!(h.app.viewport.context_menu.is_none());
    }

    #[test]
    fn units_toolbar_start_offers_choices_and_one_undo_step() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.start", json!({"command":"document.units"}));
        assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
        assert_eq!(h.app.menu.target, Target::Units);
        assert!(h.app.viewport.context_menu.is_some());
        let menu = describe(&h.app);
        let choices = menu["items"].as_array().unwrap();
        assert_eq!(choices.iter().map(|item| item["label"].as_str().unwrap()).collect::<Vec<_>>(), crate::prefs::UNITS);
        assert!(choices.iter().all(|item| item["enabled"] == true));
        assert!(h.app.session.undo.is_empty());
        h.call("ui.menuPick", json!({"item":"in"}));
        assert_eq!(h.app.session.doc.units, "in");
        assert!(h.app.viewport.context_menu.is_none());
        assert_eq!(h.app.session.undo.len(), 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.units, "mm");
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.units, "in");
    }

    #[test]
    fn units_toolbar_menu_is_anchored_and_programmatic_calls_stay_headless() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let missing = h.call("engine.execute", json!({"command":"document.units","params":{}}));
        assert_eq!(missing["ok"], false);
        assert!(h.app.viewport.context_menu.is_none());
        let changed = h.call("engine.execute", json!({"command":"document.units","params":{"units":"cm"}}));
        assert_eq!(changed["ok"], true);
        assert_eq!(h.app.session.doc.units, "cm");
        assert!(h.app.viewport.context_menu.is_none());
        h.app.status = None;
        h.step(&json!({"click":{"handle":"tab:MANAGE"}})).unwrap();
        let button = crate::scenario::rect_of("button:document.units").unwrap();
        h.step(&json!({"click":{"handle":"button:document.units"}})).unwrap();
        assert_eq!(h.app.viewport.context_menu, Some(button.left_bottom()));
        assert_eq!(h.app.menu.target, Target::Units);
        assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
        assert_eq!(items(&h.app, &Target::Units).iter().find(|item| item.label == "cm").unwrap().checked, Some(true));
        h.step(&json!({"click":{"handle":"button:document.units"}})).unwrap();
        assert!(h.app.viewport.context_menu.is_none());
    }

    #[test]
    fn visual_style_toolbar_start_offers_the_styles_not_an_error() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let error = |h: &crate::scenario::Harness| h.app.status.as_ref().is_some_and(|(_, _, error)| *error);
        h.app.status = None;
        h.call("ui.start", json!({"command":"view.visual_style"}));
        assert!(!error(&h), "{:?}", h.app.status);
        assert_eq!(h.app.menu.target, Target::VisualStyle);
        assert!(h.app.viewport.context_menu.is_some());
        let menu = describe(&h.app);
        let labels: Vec<_> = menu["items"].as_array().unwrap().iter().take(3).map(|i| i["label"].as_str().unwrap()).collect();
        assert_eq!(labels, ["Shaded", "Shaded with edges", "Wireframe"]);
        let rows = items(&h.app, &Target::VisualStyle);
        assert_eq!(
            rows.iter().filter(|i| i.checked == Some(true)).map(|i| i.label.as_str()).collect::<Vec<_>>(),
            ["Shaded with edges", "Use body styles"]
        );
        let tangents = &rows.iter().find(|row| row.label == "Tangent edges").unwrap().children;
        assert_eq!(
            tangents.iter().map(|i| (i.label.as_str(), &*i.icon)).collect::<Vec<_>>(),
            [("Visible", "style_visible_tangents"), ("Faint", "style_faint_tangents"), ("Hidden", "style_sharp_edges")]
        );
        // The row that opens them shows the chosen one's icon; hidden edges come with visible tangents.
        for (label, style, icon) in [
            ("Faint", 5, "style_faint_tangents"),
            ("Hidden", 4, "style_sharp_edges"),
            ("Visible", 0, "style_visible_tangents"),
            ("Show hidden edges", 3, "style_visible_tangents"),
            ("Show hidden edges", 0, "style_visible_tangents"),
        ] {
            h.call("ui.menuPick", json!({"item":label}));
            assert_eq!(h.app.ui.visual_style, style, "{label}");
            h.call("ui.start", json!({"command":"view.visual_style"}));
            assert_eq!(items(&h.app, &Target::VisualStyle).iter().find(|row| row.label == "Tangent edges").unwrap().icon, icon, "{label}");
        }
        h.call("ui.menuPick", json!({"item":"Wireframe"}));
        assert_eq!(h.app.ui.visual_style, 2);
        assert!(h.app.viewport.context_menu.is_none());
        assert!(!error(&h));
        assert!(h.app.session.undo.is_empty(), "a display style is not a design edit");
        // The real ribbon path: the VIEW tab's panel drop-down, then the Visual style row.
        h.step(&json!({"click":{"handle":"tab:VIEW"}})).unwrap();
        h.step(&json!({"click":{"handle":"panel:VIEW:VIEWS"}})).unwrap();
        h.step(&json!({"click":{"handle":"toolbar:view.visual_style"}})).unwrap();
        assert!(!error(&h), "{:?}", h.app.status);
        assert_eq!(h.app.menu.target, Target::VisualStyle);
        assert!(h.app.viewport.context_menu.is_some());
        // A wireframe has no edge options: the three modes, then the switch for the bodies' own styles.
        let labels: Vec<_> = items(&h.app, &Target::VisualStyle).into_iter().map(|i| i.label).collect();
        assert_eq!(labels, ["Shaded", "Shaded with edges", "Wireframe", "", "Use body styles"]);
        assert_eq!(items(&h.app, &Target::VisualStyle).iter().find(|i| i.label == "Wireframe").unwrap().checked, Some(true));
        // The drop-down closes on a pick, so the toggle is checked with the opener's rect directly.
        let button = egui::Rect::from_min_size(egui::pos2(40.0, 60.0), egui::vec2(28.0, 28.0));
        h.app.start_at("view.visual_style", Some(button));
        assert_eq!(h.app.viewport.context_menu, Some(button.left_bottom()));
        h.app.start_at("view.visual_style", Some(button));
        assert!(h.app.viewport.context_menu.is_none(), "a second click closes the menu");
        let missing = h.call("engine.execute", json!({"command":"view.visual_style","params":{}}));
        assert_eq!(missing["ok"], false);
        assert!(h.app.viewport.context_menu.is_none());
    }

    /// Restore Named View from the toolbar sent `view.apply` with nothing to restore and showed
    /// its refusal (#28025): it offers the views to choose from instead.
    #[test]
    fn restore_named_view_toolbar_start_offers_the_views_not_an_error() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("view.save", json!({"name": "Photo", "camera": h.app.cam})).unwrap();
        let error = |h: &crate::scenario::Harness| h.app.status.as_ref().is_some_and(|(_, _, error)| *error);
        h.app.status = None;
        h.call("ui.start", json!({"command":"view.apply"}));
        assert!(!error(&h), "{:?}", h.app.status);
        assert_eq!(h.app.menu.target, Target::RestoreView);
        let labels: Vec<_> = items(&h.app, &Target::RestoreView).iter().map(|i| i.label.clone()).collect();
        assert_eq!(labels, ["Top", "Front", "Right", "Home", "Photo"]);
        h.call("ui.menuPick", json!({"item":"Photo"}));
        assert!(!error(&h), "{:?}", h.app.status);
        assert!(h.app.viewport.context_menu.is_none());
        // A view saved under a standard view's name restores its own camera, not the standard one.
        let mut camera = h.app.cam;
        camera.yaw = 0.7;
        camera.pitch = 0.3;
        h.app.run("view.save", json!({"name": "Top", "camera": camera})).unwrap();
        let rows = items(&h.app, &Target::RestoreView);
        let saved = rows.iter().filter(|i| i.label == "Top").nth(1).expect("the saved Top row");
        run_item(&mut h.app, saved, egui::pos2(0.0, 0.0));
        assert!(!error(&h), "{:?}", h.app.status);
        // The view turns there: the end of the animation, or the camera itself without one.
        let applied = h.app.cam_anim.map_or(h.app.cam, |a| a.to);
        assert!((applied.yaw - 0.7).abs() < 1e-9 && (applied.pitch - 0.3).abs() < 1e-9, "{applied:?}");
    }

    /// Set View Orientation started on its own sent `view.frame` with no options and showed its
    /// refusal (#29855): it offers Set as and Reset instead.
    #[test]
    fn set_view_orientation_start_offers_its_choices_not_an_error() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.status = None;
        h.call("ui.start", json!({"command":"view.frame"}));
        let error = |h: &crate::scenario::Harness| h.app.status.as_ref().is_some_and(|(_, _, error)| *error);
        assert!(!error(&h), "{:?}", h.app.status);
        assert_eq!(h.app.menu.target, Target::SetViewOrientation);
        let rows = items(&h.app, &Target::SetViewOrientation);
        assert_eq!(rows.len(), 2);
        run_item(&mut h.app, &rows[1], Pos2::ZERO);
        assert!(!error(&h), "{:?}", h.app.status);
    }

    #[test]
    fn browser_component_row_activates_its_component_through_run_item() {
        let mut h = crate::scenario::Harness::new();
        let component = h.app.run("component.create", json!({"name": "Bracket", "activate": false})).unwrap()["component"].as_u64().unwrap();
        assert_ne!(h.app.session.active_component, component);
        let activate = items(&h.app, &Target::Component { id: component }).into_iter().find(|item| item.id == "ui.activate").unwrap();
        run_item(&mut h.app, &activate, Pos2::ZERO);
        assert_eq!(h.app.session.active_component, component);
    }

    #[test]
    fn viewport_clear_row_clears_the_selection_through_run_item() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let body = h.app.session.model.state().bodies[0].name.clone();
        h.app.run("select.set", json!({"items": [Sel::Body { name: body }]})).unwrap();
        assert!(!h.app.session.selection.is_empty());
        let clear = items(&h.app, &Target::Viewport).into_iter().find(|item| item.id == "ui.clear").unwrap();
        run_item(&mut h.app, &clear, Pos2::ZERO);
        assert!(h.app.session.selection.is_empty());
    }

    #[test]
    fn history_controls_toggle_hidden_entries_through_run_item() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("component.create", json!({"name": "Bracket", "activate": false})).unwrap();
        h.app.run("component.hide_history", json!({"component": "Bracket"})).unwrap();
        for show in [true, false] {
            let toggle = items(&h.app, &Target::HistoryControls).into_iter().find(|item| item.id == "ui.historyShowHidden").unwrap();
            run_item(&mut h.app, &toggle, Pos2::ZERO);
            assert_eq!(h.app.tree.history_show_hidden, show);
        }
    }

    /// #18263: a Browser row's menu frames that row, whichever bodies were selected before.
    #[test]
    fn browser_menu_zoom_to_selection_frames_the_right_clicked_row() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[500,0,0],"operation":"new"})).unwrap();
        let bodies = h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        assert!(bodies.len() >= 2, "{bodies:?}");
        let far = bodies[1].clone();
        h.app.run("select.set", json!({"items":[Sel::Body { name: bodies[0].clone() }]})).unwrap();
        h.frames(2);
        let zoom = items(&h.app, &Target::Body { name: far.clone() })
            .into_iter()
            .find(|i| i.id == "ui.zoomTo")
            .expect("Zoom to Selection in the Browser menu");
        assert_eq!(zoom.label, "Zoom to Selection");
        assert!(zoom.enabled);
        run_item(&mut h.app, &zoom, Pos2::ZERO);
        h.frames(2);
        assert_eq!(h.app.session.selection, vec![Sel::Body { name: far }]);
        assert!(h.app.cam.target.x > 400.0, "{:?}", h.app.cam.target);
        // The viewport's own body menu keeps its entries.
        assert!(!body_items(&h.app, &bodies[..1], false).iter().any(|i| i.id == "ui.zoomTo"));
    }

    /// #18263 review: a sketch or construction plane row frames that sketch or plane, not the
    /// whole scene, when other geometry lies far from it.
    #[test]
    fn browser_menu_zoom_to_selection_frames_an_isolated_sketch_and_plane() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[800,0],[820,10]],"infer":false})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let sketch = h.app.session.doc.features.last().map(|f| f.id).unwrap();
        h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 25, "name": "Far"})).unwrap();
        let plane = h.app.session.doc.find_feature("Far").map(|f| f.id).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
        h.frames(3);
        let whole = crate::viewport::view_bounds(&h.app);
        assert!(whole.max.x > 700.0, "the sketch is part of the whole scene: {whole:?}");

        let zoom =
            items(&h.app, &Target::Sketch { id: sketch }).into_iter().find(|i| i.id == "ui.zoomTo").expect("Zoom to Selection in the sketch menu");
        run_item(&mut h.app, &zoom, Pos2::ZERO);
        h.frames(2);
        let framed = crate::viewport::selection_bounds(&h.app).expect("the sketch has bounds");
        assert!(framed.min.x > 700.0 && framed.max.x < 830.0, "{framed:?}");
        assert!(h.app.cam.target.x > 700.0, "{:?}", h.app.cam.target);

        h.app.run("select.clear", json!({})).unwrap();
        h.app.run("view.home", json!({})).unwrap();
        h.frames(3);
        let zoom =
            items(&h.app, &Target::Plane { id: plane }).into_iter().find(|i| i.id == "ui.zoomTo").expect("Zoom to Selection in the plane menu");
        run_item(&mut h.app, &zoom, Pos2::ZERO);
        h.frames(2);
        let framed = crate::viewport::selection_bounds(&h.app).expect("the plane has bounds");
        assert!((framed.min.z - 25.0).abs() < 1e-6 && (framed.max.z - 25.0).abs() < 1e-6, "{framed:?}");
        assert!(framed.max.x < whole.max.x, "the plane square is not the whole scene: {framed:?} {whole:?}");
    }

    /// #18263 review: Render's Fit frames every visible body, so its component menu offers no
    /// Zoom to Selection.
    #[test]
    fn render_component_menu_has_no_zoom_to_selection() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        assert!(items(&h.app, &Target::Component { id: 0 }).iter().any(|i| i.id == "ui.zoomTo"));
        h.app.ui.tab = "RENDER".into();
        assert!(crate::render_workspace::active(&h.app));
        assert!(!items(&h.app, &Target::Component { id: 0 }).iter().any(|i| i.id == "ui.zoomTo"));
    }

    #[test]
    fn view_tool_toolbar_start_offers_orbit_pan_zoom_and_releases_the_latched_one() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.status = None;
        let error = |h: &crate::scenario::Harness| h.app.status.as_ref().is_some_and(|(_, _, error)| *error);
        h.call("ui.start", json!({"command":"view.tool"}));
        assert!(!error(&h), "{:?}", h.app.status);
        assert_eq!(h.app.menu.target, Target::ViewTool);
        let menu = describe(&h.app);
        let labels: Vec<_> = menu["items"].as_array().unwrap().iter().map(|i| i["label"].as_str().unwrap().to_owned()).collect();
        assert_eq!(labels, ["Orbit", "Pan", "Zoom"]);
        assert!(items(&h.app, &Target::ViewTool).iter().all(|i| i.checked != Some(true)));
        h.call("ui.menuPick", json!({"item":"Pan"}));
        assert_eq!(h.app.viewport.nav, Some(crate::viewport::NavMode::Pan));
        h.call("ui.start", json!({"command":"view.tool"}));
        assert_eq!(items(&h.app, &Target::ViewTool).iter().find(|i| i.label == "Pan").unwrap().checked, Some(true));
        h.call("ui.menuPick", json!({"item":"Pan"}));
        assert_eq!(h.app.viewport.nav, None, "picking the latched tool releases it, as its navigation-bar button does");
        assert!(!error(&h));
    }

    #[test]
    fn selection_filter_from_command_search_offers_its_modes_not_a_missing_mode_error() {
        // #11505: command search started select.filter with no parameters, which could only fail.
        use solidcraft_engine::PickMode;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.status = None;
        let error = |h: &crate::scenario::Harness| h.app.status.as_ref().is_some_and(|(_, _, error)| *error);
        h.app.start("select.filter");
        assert!(!error(&h), "{:?}", h.app.status);
        assert_eq!(h.app.menu.target, Target::SelectionFilter);
        assert!(h.app.viewport.context_menu.is_some());
        let menu = describe(&h.app);
        let labels: Vec<_> = menu["items"].as_array().unwrap().iter().map(|i| i["label"].as_str().unwrap().to_owned()).collect();
        assert_eq!(labels, ["Faces", "Bodies", "Components"]);
        let current = |h: &crate::scenario::Harness| {
            items(&h.app, &Target::SelectionFilter).into_iter().filter(|i| i.checked == Some(true)).map(|i| i.label).collect::<Vec<_>>()
        };
        assert_eq!(current(&h), ["Faces"]);
        h.call("ui.menuPick", json!({"item":"Bodies"}));
        assert_eq!(h.app.ui.pick_mode, PickMode::Bodies);
        assert!(h.app.viewport.context_menu.is_none());
        assert!(!error(&h), "{:?}", h.app.status);
        h.call("ui.start", json!({"command":"select.filter"}));
        assert_eq!(current(&h), ["Bodies"]);
        h.call("ui.menuPick", json!({"item":"Components"}));
        assert_eq!(h.app.ui.pick_mode, PickMode::Parts, "the filter's Components picks the innermost placement");
        h.app.start("select.filter");
        h.call("ui.menuPick", json!({"item":"Faces"}));
        assert_eq!(h.app.ui.pick_mode, PickMode::Faces);
        assert!(!error(&h), "{:?}", h.app.status);
        // Programmatic calls keep their contract: no parameters is still refused, and opens no menu.
        let missing = h.call("engine.execute", json!({"command":"select.filter","params":{}}));
        assert_eq!(missing["ok"], false);
        assert!(h.app.viewport.context_menu.is_none());
    }

    /// Direct Trim undoes back to the association; the explicit Break menu still makes the offset editable.
    #[test]
    fn selection_mode_start_offers_the_six_modes_not_an_error() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.status = None;
        let error = |h: &crate::scenario::Harness| h.app.status.as_ref().is_some_and(|(_, _, error)| *error);
        h.call("ui.start", json!({"command":"select.mode"}));
        assert!(!error(&h), "{:?}", h.app.status);
        assert_eq!(h.app.menu.target, Target::SelectionMode);
        let menu = describe(&h.app);
        let labels: Vec<_> =
            menu["items"].as_array().unwrap().iter().filter_map(|i| i["label"].as_str().filter(|l| !l.is_empty()).map(str::to_owned)).collect();
        // The six modes, then whether a click on a face also shows its dimensions (#6642).
        assert_eq!(labels, ["Faces & edges", "Bodies", "Features", "Parts", "Components", "Sketch geometry", "Show dimensions on click"]);
        let current = |h: &crate::scenario::Harness| {
            items(&h.app, &Target::SelectionMode).iter().filter(|i| i.checked == Some(true)).map(|i| i.label.clone()).collect::<Vec<_>>()
        };
        assert_eq!(current(&h), ["Faces & edges"]);
        h.call("ui.menuPick", json!({"item":"Parts"}));
        assert_eq!(h.app.ui.pick_mode, solidcraft_engine::PickMode::Parts);
        assert!(h.app.viewport.context_menu.is_none());
        h.call("ui.start", json!({"command":"select.mode"}));
        assert_eq!(current(&h), ["Parts"]);
        assert!(!error(&h));
        // The row switches it, off by default, and is ticked while it is on.
        assert!(!h.app.preferences.dimensions_on_face_click);
        h.call("ui.menuPick", json!({"item":"Show dimensions on click"}));
        assert!(h.app.preferences.dimensions_on_face_click);
        h.call("ui.start", json!({"command":"select.mode"}));
        assert_eq!(current(&h), ["Parts", "Show dimensions on click"]);
        assert!(h.app.session.undo.is_empty(), "what a click picks is not a design edit");
    }

    #[test]
    fn line_offset_context_menu_breaks_association_and_allows_trim() {
        use cad_values::Vec2;
        use solidcraft_engine::sketch::Shape;

        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let source = h.app.run("sketch.line", json!({"points":[[0,0],[20,0]],"connect":false,"infer":false})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let output =
            h.app.run("sketch.offset", json!({"curves":[source],"distance":2,"chain":false})).unwrap()["curves"][0].as_str().unwrap().to_owned();
        h.app.run("sketch.line", json!({"points":[[10,-5],[10,5]],"connect":false,"infer":false})).unwrap();
        let sid = h.app.session.active_sketch.unwrap();
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(sid).unwrap().sketch;
        let Shape::Line { a, b } = sk.shape(sk.curve_index(&output).unwrap()).unwrap() else { panic!("offset must be a line") };
        let cut = Vec2::new(15.0, a.y);
        assert!((a.dist(b) - 20.0).abs() < 1e-6);
        let before = h.app.session.doc.to_json();
        let trimmed = h.app.run("sketch.trim", json!({"curve":output,"at":[cut.x,cut.y]})).unwrap();
        assert_eq!(trimmed["sketch"]["solved"], true);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before, "Undo restores the association before the explicit Break menu check");

        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 60.0;
        h.settle();
        h.step(&json!({"click":{"world":[cut.x,cut.y,0]},"button":"right"})).unwrap();
        assert_eq!(h.app.session.selection, vec![Sel::SketchCurve { id: output.clone(), sketch: None }]);
        let menu = items(&h.app, &Target::Viewport);
        let item = menu.iter().find(|item| item.id == "sketch.offset.break").expect("offset line must offer Break Offset Association");
        assert_eq!(item.label, "Break Offset Association");
        assert!(item.enabled);
        assert_eq!(item.params, Some(json!({"curve":output})));
        h.step(&json!({"click":{"handle":"menu:sketch.offset.break"}})).unwrap();
        assert!(crate::open_meshing::session_world(&h.app.session).sketch(sid).unwrap().sketch.offset_distance(&output).is_none());
        h.app.run("sketch.trim", json!({"curve":output,"at":[cut.x,cut.y]})).unwrap();
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(sid).unwrap().sketch;
        let remaining = sk.shape(sk.curve_index(&output).unwrap()).unwrap();
        assert!(matches!(remaining, Shape::Line { a, b } if (a.dist(b) - 10.0).abs() < 1e-6), "{remaining:?}");
        assert!(remaining.dist(cut) > 1.0);
    }

    /// #10417: a projected edge's context menu offers Break Link in the Projection section, and
    /// the item makes it normal sketch geometry that Trim then cuts. A line drawn in the sketch
    /// is offered no Break Link.
    #[test]
    fn projected_geometry_context_menu_breaks_its_link_and_allows_trim() {
        use cad_values::Vec2;

        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":20,"width":20,"height":10})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.project", json!({"refs":[{"body":"Body1"}],"projection_link":true})).unwrap();
        let drawn = h.app.run("sketch.line", json!({"points":[[10,-5],[10,5]],"connect":false,"infer":false})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let sid = h.app.session.active_sketch.unwrap();
        let cut = Vec2::new(15.0, 0.0);
        let edge = {
            let state = h.app.session.world_state().unwrap();
            let sk = &state.sketch(sid).unwrap().sketch;
            (0..sk.curves.len())
                .find(|i| sk.curves[*i].link.is_some() && sk.shape(*i).is_some_and(|shape| shape.dist(cut) < 1e-6))
                .map(|i| sk.curves[i].id.clone())
        }
        .expect("the box's edge along y = 0 is projected");
        // Trim cuts a live copy of a projected edge and hides the edge itself (#8979); undo brings
        // the edge back so Break Link below starts from the whole projection.
        let live = h.app.run("sketch.trim", json!({"curve":edge,"at":[cut.x,cut.y]})).unwrap();
        assert_eq!(live["result"]["follows"], json!(edge), "a linked edge is trimmed live: {live}");
        h.app.run("edit.undo", json!({})).unwrap();

        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.0;
        h.settle();
        h.step(&json!({"click":{"world":[10,3,0]},"button":"right"})).unwrap();
        assert_eq!(h.app.session.selection, vec![Sel::SketchCurve { id: drawn.clone(), sketch: None }]);
        assert!(!items(&h.app, &Target::Viewport).iter().any(|item| item.id == "sketch.break_link"), "a drawn line has no link to break");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"click":{"world":[cut.x,cut.y,0]},"button":"right"})).unwrap();
        assert_eq!(h.app.session.selection, vec![Sel::SketchCurve { id: edge.clone(), sketch: None }]);
        let menu = items(&h.app, &Target::Viewport);
        let item = menu.iter().find(|item| item.id == "sketch.break_link").expect("a projected edge must offer Break Link");
        // The body's outline is one projection: breaking it frees every edge, not only this one.
        assert_eq!(item.label, "Break Link (whole projection)");
        assert_eq!(menu.iter().filter(|item| item.id == "sketch.break_link").count(), 1, "one Break Link");
        let break_at = menu.iter().position(|item| item.id == "sketch.break_link").unwrap();
        let move_at = menu.iter().position(|item| item.id == "sketch.move").unwrap();
        assert!(break_at > move_at, "Break Link sits in the Projection section, after Move");
        assert!(!menu.iter().find(|item| item.id == "ui.fix").unwrap().enabled, "Fix is off on projected geometry its link already fixes");
        for command in ["sketch.update_references", "sketch.freeze_link", "sketch.link_visibility", "sketch.remove_link"] {
            assert!(menu.iter().any(|item| item.id == command && item.enabled), "{command} remains available");
        }
        assert!(item.enabled);
        assert_eq!(item.params, Some(json!({"entities":[edge]})));
        h.step(&json!({"click":{"handle":"menu:sketch.break_link"}})).unwrap();
        let unlinked =
            h.app.session.world_state().unwrap().sketch(sid).unwrap().sketch.curves.iter().find(|c| c.id == edge).is_some_and(|c| c.link.is_none());
        assert!(unlinked, "Break Link makes the edge normal sketch geometry");
        h.app.run("sketch.trim", json!({"curve":edge,"at":[cut.x,cut.y]})).unwrap();
    }

    /// #6533: a right-click on a fit point spline offers Add Spline Point at the clicked spot, and
    /// the item puts a fit point there. A control point spline is not offered it. Every spline is
    /// offered Reverse Spline Direction (#8224), which runs it the other way.
    #[test]
    fn spline_context_menu_adds_a_fit_point_where_it_was_clicked() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let fit = h.app.run("sketch.spline.fit_point", json!({"points":[[0,0],[10,8],[20,0],[30,6]],"connect":false})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let control = h.app.run("sketch.spline.control_point", json!({"points":[[0,-12],[10,-4],[20,-12]],"connect":false})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let sid = h.app.session.active_sketch.unwrap();
        let spot = |h: &crate::scenario::Harness, id: &str, piece: usize| {
            let state = crate::open_meshing::session_world(&h.app.session);
            let sk = &state.sketch(sid).unwrap().sketch;
            sk.exact_segs(sk.curve_index(id).unwrap()).unwrap()[piece].point_at(0.5)
        };
        let count = |h: &crate::scenario::Harness, id: &str| {
            let state = crate::open_meshing::session_world(&h.app.session);
            let sk = &state.sketch(sid).unwrap().sketch;
            // Its fit points, not their tangent handles (#6502).
            match &sk.curves[sk.curve_index(id).unwrap()].kind {
                solidcraft_engine::sketch::CurveKind::Spline { pts, .. } => pts.len(),
                kind => kind.point_ids().len(),
            }
        };
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.0;
        h.settle();

        let c = spot(&h, &control, 0);
        h.step(&json!({"click":{"world":[c.x,c.y,0]},"button":"right"})).unwrap();
        assert_eq!(h.app.session.selection, vec![Sel::SketchCurve { id: control.clone(), sketch: None }]);
        assert!(items(&h.app, &Target::Viewport).iter().all(|item| item.id != "sketch.spline.insert_point"));
        let menu = items(&h.app, &Target::Viewport);
        let item = menu.iter().find(|item| item.id == "sketch.spline.reverse").expect("a control point spline offers Reverse Spline Direction");
        assert_eq!((item.label.as_str(), item.params.clone()), ("Reverse Spline Direction", Some(json!({"curve": control}))));
        let points = |h: &crate::scenario::Harness, id: &str| {
            let state = crate::open_meshing::session_world(&h.app.session);
            let sk = &state.sketch(sid).unwrap().sketch;
            sk.curves[sk.curve_index(id).unwrap()].kind.point_ids()
        };
        let mut reversed = points(&h, &control);
        reversed.reverse();
        h.step(&json!({"click":{"handle":"menu:sketch.spline.reverse"}})).unwrap();
        assert_eq!(points(&h, &control), reversed);
        close(&mut h.app);

        let at = spot(&h, &fit, 1);
        h.step(&json!({"click":{"world":[at.x,at.y,0]},"button":"right"})).unwrap();
        assert_eq!(h.app.session.selection, vec![Sel::SketchCurve { id: fit.clone(), sketch: None }]);
        let menu = items(&h.app, &Target::Viewport);
        let item = menu.iter().find(|item| item.id == "sketch.spline.insert_point").expect("a fit spline offers Add Spline Point");
        assert_eq!(item.label, "Add Spline Point");
        assert!(item.enabled);
        let p = item.params.clone().unwrap();
        assert_eq!(p["curve"], json!(fit));
        let clicked = cad_values::Vec2::new(p["at"][0].as_f64().unwrap(), p["at"][1].as_f64().unwrap());
        assert!(clicked.dist(at) < 0.5, "the item carries the clicked spot: {clicked:?} for {at:?}");
        h.step(&json!({"click":{"handle":"menu:sketch.spline.insert_point"}})).unwrap();
        assert_eq!(count(&h, &fit), 5);
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(sid).unwrap().sketch;
        let added = sk.point(sk.curves[sk.curve_index(&fit).unwrap()].kind.point_ids()[2]).unwrap();
        assert!(added.dist(at) < 0.5, "the new fit point is where the menu was opened: {added:?}");
    }

    /// #10783: a right-click on one of a spline's points offers Remove Spline Point, and the item
    /// takes that point out: the spline stays, through its other points. A line's end isn't
    /// offered it.
    #[test]
    fn spline_context_menu_removes_the_clicked_point() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let fit = h.app.run("sketch.spline.fit_point", json!({"points":[[0,0],[10,8],[20,0],[30,6]],"connect":false})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        h.app.run("sketch.line", json!({"points":[[0,-12],[20,-12]],"connect":false})).unwrap();
        let sid = h.app.session.active_sketch.unwrap();
        let places = |h: &crate::scenario::Harness| {
            let state = h.app.session.world_state().unwrap();
            let sk = &state.sketch(sid).unwrap().sketch;
            // Its fit points, not their tangent handles (#6502), which go with a removed point.
            let solidcraft_engine::sketch::CurveKind::Spline { pts, .. } = &sk.curves[sk.curve_index(&fit).unwrap()].kind else { panic!("a spline") };
            pts.iter().map(|i| sk.point(*i).unwrap()).collect::<Vec<_>>()
        };
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.0;
        h.settle();

        h.step(&json!({"click":{"world":[20,-12,0]},"button":"right"})).unwrap();
        assert!(matches!(h.app.session.selection.as_slice(), [Sel::SketchPoint { .. }]), "{:?}", h.app.session.selection);
        assert!(items(&h.app, &Target::Viewport).iter().all(|item| item.id != "sketch.spline.remove_point"), "a line's end");
        close(&mut h.app);

        let mut left = places(&h);
        left.remove(1);
        h.step(&json!({"click":{"world":[10,8,0]},"button":"right"})).unwrap();
        let [Sel::SketchPoint { id }] = h.app.session.selection.as_slice() else { panic!("{:?}", h.app.session.selection) };
        let id = id.clone();
        let menu = items(&h.app, &Target::Viewport);
        let item = menu.iter().find(|item| item.id == "sketch.spline.remove_point").expect("a spline's point offers Remove Spline Point");
        assert_eq!((item.label.as_str(), item.params.clone()), ("Remove Spline Point", Some(json!({"curve": fit, "point": id}))));
        assert!(item.enabled);
        h.step(&json!({"click":{"handle":"menu:sketch.spline.remove_point"}})).unwrap();
        assert_eq!(places(&h), left, "the spline runs through its other points");
    }

    /// #8131: a right-click on the point two lines share offers Detach Sketch Point, which
    /// detaches the last drawn line there and leaves a gap that shows. A free end isn't offered it.
    #[test]
    fn shared_point_context_menu_detaches_the_last_line() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let drawn = h.app.run("sketch.line", json!({"points":[[5,5],[25,5],[25,20]]})).unwrap();
        let lines: Vec<String> = drawn["curves"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_owned()).collect();
        let [first, last] = lines.as_slice() else { panic!("two lines: {drawn}") };
        let sid = h.app.session.active_sketch.unwrap();
        let ends = |h: &crate::scenario::Harness, line: &str| {
            let state = h.app.session.world_state().unwrap();
            let sk = &state.sketch(sid).unwrap().sketch;
            let ids = sk.curves[sk.curve_index(line).unwrap()].kind.point_ids();
            (ids[0], ids[1], sk.point(ids[0]).unwrap(), sk.point(ids[1]).unwrap())
        };
        let (_, shared, _, corner) = ends(&h, first);
        assert_eq!(ends(&h, last).0, shared, "the lines share their corner");
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.0;
        h.settle();

        h.step(&json!({"click":{"world":[5,5,0]},"button":"right"})).unwrap();
        assert!(matches!(h.app.session.selection.as_slice(), [Sel::SketchPoint { .. }]), "{:?}", h.app.session.selection);
        assert!(items(&h.app, &Target::Viewport).iter().all(|item| item.id != "sketch.detach_point"), "a free end");
        close(&mut h.app);

        h.step(&json!({"click":{"world":[25,5,0]},"button":"right"})).unwrap();
        assert!(matches!(h.app.session.selection.as_slice(), [Sel::SketchPoint { .. }]), "{:?}", h.app.session.selection);
        let menu = items(&h.app, &Target::Viewport);
        let item = menu.iter().find(|item| item.id == "sketch.detach_point").expect("a shared point offers Detach Sketch Point");
        assert_eq!(item.label, "Detach Sketch Point");
        assert_eq!(item.params.as_ref().and_then(|p| p["curve"].as_str()), Some(last.as_str()), "the last drawn line goes");
        assert!(item.enabled);
        h.step(&json!({"click":{"handle":"menu:sketch.detach_point"}})).unwrap();

        let (_, kept, _, still) = ends(&h, first);
        let (start, _, moved, _) = ends(&h, last);
        assert_eq!((kept, still), (shared, corner), "the first line keeps its corner");
        assert_ne!(start, shared, "the last line has its own end now");
        let gap = moved.dist(corner);
        assert!(gap > 0.1 && gap < 10.0, "its end moved a few pixels along it: {gap} mm");
        assert!((moved.x - 25.0).abs() < 1e-6 && moved.y > 5.0, "along the line, toward its other end: {moved:?}");
    }

    /// #8131: `sketch.detach_point` refuses an offset's output, so the corner two offset lines
    /// share offers no Detach Sketch Point, while the corner of the lines they follow still does.
    #[test]
    fn offset_corner_context_menu_offers_no_detach() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let drawn = h.app.run("sketch.line", json!({"points":[[5,5],[25,5],[25,20]]})).unwrap();
        let lines: Vec<String> = drawn["curves"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_owned()).collect();
        let offset = h.app.run("sketch.offset", json!({"curves":lines,"distance":3,"chain":true})).unwrap();
        let outputs: Vec<String> = offset["curves"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_owned()).collect();
        let sid = h.app.session.active_sketch.unwrap();
        let state = h.app.session.world_state().unwrap();
        let sk = &state.sketch(sid).unwrap().sketch;
        let ids = |line: &str| sk.curves[sk.curve_index(line).unwrap()].kind.point_ids();
        let [a, b] = outputs.as_slice() else { panic!("two offset lines: {offset}") };
        let corner = ids(a).into_iter().find(|p| ids(b).contains(p)).expect("the offset lines share their corner");
        let corner = sk.point(corner).unwrap();
        assert!((corner.x - 25.0).det_hypot(corner.y - 5.0) > 2.0, "the offset corner is apart: {corner:?}");
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.0;
        h.settle();

        h.step(&json!({"click":{"world":[corner.x,corner.y,0]},"button":"right"})).unwrap();
        assert!(matches!(h.app.session.selection.as_slice(), [Sel::SketchPoint { .. }]), "{:?}", h.app.session.selection);
        assert!(items(&h.app, &Target::Viewport).iter().all(|item| item.id != "sketch.detach_point"), "an offset corner");
        close(&mut h.app);

        h.step(&json!({"click":{"world":[25,5,0]},"button":"right"})).unwrap();
        let menu = items(&h.app, &Target::Viewport);
        let item = menu.iter().find(|item| item.id == "sketch.detach_point").expect("the lines' own corner still offers it");
        assert_eq!(item.params.as_ref().and_then(|p| p["curve"].as_str()), Some(lines[1].as_str()));
    }

    #[test]
    fn transform_face_menu_accepts_a_single_curved_or_planar_face() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.cylinder", json!({"diameter":30,"height":20})).unwrap();
        let state = crate::open_meshing::session_world(&h.app.session);
        let body = &state.bodies[0];
        let offered = |app: &SolveApp| items(app, &Target::Viewport).iter().any(|i| i.id == "solid.transform_face" && i.enabled);
        let mut all = Vec::new();
        for f in body.body.faces(0.1).unwrap() {
            let sel = Sel::Face { body: body.name.clone(), index: f.index, point: f.centroid };
            all.push(sel.clone());
            h.app.session.selection = vec![sel];
            assert!(offered(&h.app));
        }
        h.app.session.selection = all;
        assert!(!offered(&h.app));
    }

    #[test]
    fn solidworks_face_menu_runs_normal_to_selection_and_rejects_curved_faces() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.cylinder", json!({"diameter":30,"height":20})).unwrap();
        let state = crate::open_meshing::session_world(&h.app.session);
        let body = state.bodies.first().unwrap();
        let faces = body.body.faces(0.1).unwrap();
        let flat = faces.iter().find(|f| f.plane_normal.is_some()).unwrap();
        let curved = faces.iter().find(|f| f.plane_normal.is_none()).unwrap();
        h.app.session.selection = vec![Sel::Face { body: body.name.clone(), index: flat.index, point: flat.centroid }];
        assert!(items(&h.app, &Target::Viewport).iter().all(|i| i.id != "view.normal_to"));
        h.app.preferences.navigation.nav = "solidworks".into();
        h.app.preferences.language = "ja".into();
        h.settle();
        let before = h.app.cam;
        open_for(&mut h.app, pos2(800.0, 400.0), Target::Viewport);
        h.settle();
        assert!(items(&h.app, &Target::Viewport).iter().any(|i| i.id == "view.normal_to" && i.enabled));
        h.step(&json!({"click":{"handle":"menu:view.normal_to"}})).unwrap();
        h.frames(90);
        assert!(h.app.cam.back().dist(flat.plane_normal.unwrap()) < 2e-6);
        assert_eq!((h.app.cam.distance, h.app.cam.fov), (before.distance, before.fov));
        assert!(h.app.viewport.context_menu.is_none());
        assert_eq!(solidcraft_ui_text::Locale::for_language("ja").label("Normal to Selection"), "選択アイテムに垂直");
        // Ctrl+8 and the context menu share Look At, including its repeat-to-flip behavior.
        h.step(&json!({"key":"8","cmd":true})).unwrap();
        h.frames(90);
        assert!(h.app.cam.back().dist(-flat.plane_normal.unwrap()) < 2e-6);
        open_for(&mut h.app, pos2(800.0, 400.0), Target::Viewport);
        h.settle();
        h.step(&json!({"click":{"handle":"menu:view.normal_to"}})).unwrap();
        h.frames(90);
        assert!(h.app.cam.back().dist(flat.plane_normal.unwrap()) < 2e-6);
        h.app.session.selection = vec![Sel::Face { body: body.name.clone(), index: curved.index, point: curved.centroid }];
        assert!(!items(&h.app, &Target::Viewport).iter().any(|i| i.id == "view.normal_to"));
    }

    /// A sketch over a face takes the click, so its profile's menu offers what the face's does
    /// (#33732).
    #[test]
    fn solidworks_profile_menu_runs_normal_to_selection() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("sketch.create", json!({"plane":"XZ"})).unwrap();
        let sketch = h.app.session.active_sketch.unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.session.selection = vec![Sel::Profile { sketch, index: 0 }];
        assert!(items(&h.app, &Target::Viewport).iter().all(|i| i.id != "view.normal_to"));
        h.app.preferences.navigation.nav = "solidworks".into();
        h.settle();
        open_for(&mut h.app, pos2(800.0, 400.0), Target::Viewport);
        h.settle();
        assert!(items(&h.app, &Target::Viewport).iter().any(|i| i.id == "view.normal_to" && i.enabled));
        h.step(&json!({"click":{"handle":"menu:view.normal_to"}})).unwrap();
        h.settle();
        let normal = crate::open_meshing::session_world(&h.app.session).sketch(sketch).unwrap().plane.normal();
        assert!(h.app.cam.back().dist(normal) < 2e-6, "{:?}", h.app.cam.back());
    }

    #[test]
    fn viewport_right_click_keeps_list_menu_and_radial_is_opt_in() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.settle();
        let point = h.at(&json!({"world":[0,0,0]})).unwrap();
        h.step(&json!({"click":point,"button":"right"})).unwrap();
        assert!(h.app.viewport.context_menu.is_some(), "ordinary right click must still open a menu");
        let list = describe(&h.app);
        assert!(list["radial"].as_array().unwrap().is_empty());
        assert!(list["items"].as_array().unwrap().iter().any(|item| item["id"] == "ui.origin" && item["enabled"] == true));
        h.step(&json!({"click":{"handle":"menu:ui.origin"}})).unwrap();
        assert!(!h.app.origin_shown() && h.app.viewport.context_menu.is_none(), "the ordinary menu must execute Hide Origin and close");
        h.call("ui.prefs", json!({"radial_context_menu":true}));
        h.step(&json!({"click":point,"button":"right"})).unwrap();
        assert_eq!(describe(&h.app)["radial"].as_array().unwrap().len(), DIRS);
        open_for(&mut h.app, pos2(point[0] as f32, point[1] as f32), Target::Origin);
        assert!(!h.app.menu.radial, "browser menus remain lists when radial menus are enabled");
    }

    /// A pen's right-click (here its barrel button set to Right-click) opens the view's menu as
    /// the pen wheel on the press. Let go where it pressed and it stays for a tap; a tap on More
    /// opens the usual list, a flick to More does too, and Esc closes the wheel. With the setting
    /// on Menu, or from a mouse, the list opens as before.
    #[test]
    fn a_pen_right_click_opens_the_pen_wheel_and_a_mouse_keeps_the_menu() {
        use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
        use crate::pen_buttons::{PenButton, PenJob};
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.pen_buttons.insert(PenButton::Barrel, PenJob::RightClick);
        h.settle();
        let point = h.at(&json!({"world":[0,0,0]})).unwrap();
        let at = pos2(point[0] as f32, point[1] as f32);
        let input = |source: Source, phase: Phase, pos: Pos2, buttons: u16| {
            let mut frame = PointerFrame::default();
            frame.push(PointerEvent { buttons, on_canvas: true, ..PointerEvent::new(source, 1, phase, pos, 0.0) });
            frame
        };
        let button = |button: egui::PointerButton, pos: Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        // The barrel pressed and let go in place: the platform reports it as the middle button.
        let barrel = |h: &mut crate::scenario::Harness, to: Pos2| {
            h.frame_with_input(
                vec![egui::Event::PointerMoved(at), button(egui::PointerButton::Middle, at, true)],
                input(Source::Pen, Phase::Down, at, 2),
            );
            assert!(crate::pen_wheel::is_open(&h.app) || !h.app.preferences.pen_wheel, "the wheel opens on the press");
            h.frame_with_input(vec![egui::Event::PointerMoved(to)], input(Source::Pen, Phase::Move, to, 2));
            h.frame_with_input(vec![button(egui::PointerButton::Middle, to, false)], input(Source::Pen, Phase::Up, to, 0));
            h.frame();
        };
        let tap = |h: &mut crate::scenario::Harness, to: Pos2| {
            h.frame_with_input(
                vec![egui::Event::PointerMoved(to), button(egui::PointerButton::Primary, to, true)],
                input(Source::Pen, Phase::Down, to, 1),
            );
            h.frame_with_input(vec![button(egui::PointerButton::Primary, to, false)], input(Source::Pen, Phase::Up, to, 0));
            h.frame();
        };

        barrel(&mut h, at);
        assert!(crate::pen_wheel::is_open(&h.app), "let go in place: the wheel stays for a tap");
        assert_eq!(describe(&h.app)["wheel"], true);
        let more = h.at(&json!({"handle": format!("radial:{}", crate::pen_wheel::MORE)})).unwrap();
        let more = pos2(more[0] as f32, more[1] as f32);
        tap(&mut h, more);
        assert!(h.app.viewport.context_menu.is_some() && h.app.menu.wheel.is_none(), "More opens the list");
        close(&mut h.app);
        h.frame();

        // A flick toward More and a release there opens the list too.
        barrel(&mut h, more);
        assert!(h.app.viewport.context_menu.is_some() && h.app.menu.wheel.is_none(), "a flick to More opens the list");
        close(&mut h.app);
        h.frame();

        // Esc closes the wheel and leaves the selection alone.
        barrel(&mut h, at);
        assert!(crate::pen_wheel::is_open(&h.app));
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.viewport.context_menu.is_none(), "Esc closes the wheel");

        // A tap in the wheel's hole closes it.
        barrel(&mut h, at);
        let hole = Menu::marking_center(at, h.ctx.content_rect());
        tap(&mut h, hole);
        assert!(h.app.viewport.context_menu.is_none(), "a tap in the hole closes the wheel");

        // Pen right-click opens: Menu.
        h.app.preferences.pen_wheel = false;
        barrel(&mut h, at);
        assert!(h.app.viewport.context_menu.is_some() && h.app.menu.wheel.is_none(), "the setting on Menu opens the list");
        close(&mut h.app);
        h.frame();

        // A mouse's right-click opens the list, whatever the setting.
        h.app.preferences.pen_wheel = true;
        h.frame_with_input(vec![egui::Event::PointerMoved(at)], input(Source::Mouse, Phase::Move, at, 0));
        h.step(&json!({"click":point,"button":"right"})).unwrap();
        assert!(h.app.viewport.context_menu.is_some() && h.app.menu.wheel.is_none(), "a mouse keeps the list");
    }

    /// The wheel's wedges are the first rows of the one list, not of the list with submenus (#32469):
    /// a direction learned by hand keeps its command, and a body has no Delete on it.
    #[test]
    fn the_pen_wheel_keeps_its_directions_whatever_is_in_a_submenu() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":20,"width":10,"height":5,"body_name":"Body1"})).unwrap();
        for (what, picked, delete) in [
            ("face", json!({"type":"face","body":"Body1","point":[10,5,5]}), false),
            ("edge", json!({"type":"edge","body":"Body1","point":[10,0,5]}), true),
            ("body", json!({"type":"body","name":"Body1"}), false),
        ] {
            h.app.run("select.set", json!({"items":[picked]})).unwrap();
            h.settle();
            let at = h.ctx.content_rect().center();
            crate::pen_wheel::open(&mut h.app, at, Default::default(), false);
            h.app.menu.over_geometry = true;
            h.app.menu.note_at = Some([10.0, 5.0, 5.0]);
            h.frame();
            h.frame();
            let wedges = crate::pen_wheel::wedges(&items(&h.app, &Target::Viewport), "More");
            assert_eq!(wedges.len(), 8, "{what}");
            assert_eq!(wedges.iter().any(|wedge| wedge.id == "ui.delete"), delete, "{what}");
            let center = Menu::marking_center(at, h.ctx.content_rect());
            for (slot, wedge) in wedges.iter().enumerate() {
                let on = h.at(&json!({"handle":format!("radial:{}", wedge.id)})).unwrap();
                let on = pos2(on[0] as f32, on[1] as f32);
                assert_eq!(Menu::marking_sector(on - center), Some(slot), "{what}: {}", wedge.id);
            }
            close(&mut h.app);
            h.frame();
        }
    }

    #[test]
    fn an_open_pen_wheel_blocks_delete_and_backspace_from_the_design() {
        for key in ["Delete", "Backspace"] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("solid.box", json!({"length":20,"width":10,"height":5,"body_name":"Body1"})).unwrap();
            h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
            h.settle();
            let at = h.ctx.content_rect().center();
            crate::pen_wheel::open(&mut h.app, at, Default::default(), false);
            h.frame();
            assert!(Menu::any_open(&h.ctx));
            let before = h.app.session.doc.to_json();
            let selected = h.app.session.selection.clone();
            h.step(&json!({"key":key})).unwrap();
            assert_eq!(h.app.session.doc.to_json(), before, "{key} must belong to the wheel");
            assert_eq!(h.app.session.selection, selected);
            assert!(crate::pen_wheel::is_open(&h.app));
            // Keyboard handling runs before the list draws in the first frame after More.
            let more = h.at(&json!({"handle":format!("radial:{}", crate::pen_wheel::MORE)})).unwrap();
            let more = pos2(more[0] as f32, more[1] as f32);
            let button =
                |pressed| egui::Event::PointerButton { pos: more, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            h.frame_with(vec![egui::Event::PointerMoved(more), button(true)]);
            assert!(h.app.viewport.context_menu.is_some() && h.app.menu.wheel.is_none());
            h.frame_with(vec![
                button(false),
                egui::Event::Key {
                    key: if key == "Delete" { egui::Key::Delete } else { egui::Key::Backspace },
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            assert_eq!(h.app.session.doc.to_json(), before, "{key} must stay with More's list");
            assert_eq!(h.app.session.selection, selected);
            assert!(h.app.viewport.context_menu.is_some());
        }
    }

    #[test]
    fn a_pen_wheel_press_leaves_the_simulated_break_off_glyph_its_click() {
        use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
        use crate::pen_buttons::{PenButton, PenJob};
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.pen_buttons.insert(PenButton::Barrel, PenJob::RightClick);
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let line = h.app.run("sketch.line", json!({"points":[[-20,0],[5,5],[5,20]],"connect":false,"infer":false})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        h.app.session.selection = vec![Sel::SketchCurve { id: line, sketch: None }];
        h.call("ui.view", json!({"view":"top"}));
        h.settle();
        let shared = h.at(&json!({"world":[5,5,0]})).unwrap();
        let shared = pos2(shared[0] as f32, shared[1] as f32);
        h.frame_with(vec![egui::Event::PointerMoved(shared)]);
        h.frames(2);
        let glyph = (-40..=40)
            .flat_map(|x| (-40..=40).map(move |y| shared + egui::vec2(x as f32, y as f32)))
            .find(|p| crate::sketch_tools::detach_simulated_hit(&h.app, *p))
            .expect("the rendered break-off glyph");
        let before = h.app.session.doc.to_json();
        for (phase, pressed, buttons) in [(Phase::Down, true, 2), (Phase::Up, false, 0)] {
            let mut input = PointerFrame::default();
            input.push(PointerEvent { buttons, on_canvas: true, ..PointerEvent::new(Source::Pen, 1, phase, glyph, 0.0) });
            h.frame_with_input(
                vec![
                    egui::Event::PointerMoved(glyph),
                    egui::Event::PointerButton { pos: glyph, button: egui::PointerButton::Middle, pressed, modifiers: egui::Modifiers::NONE },
                ],
                input,
            );
            assert!(!crate::pen_wheel::is_open(&h.app), "the glyph owns the press and release");
        }
        assert_ne!(h.app.session.doc.to_json(), before, "the existing right-click handler detaches the endpoint");
    }

    /// #20011: in the browser, Firefox takes a Shift+right-click for itself: it opens its own
    /// menu and never offers the page its context menu event, which no page can stop. SolidCraft
    /// must open no menu of its own under the browser's, and the user is told what to do.
    #[test]
    fn a_right_click_the_browser_took_opens_no_menu() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.settle();
        let point = h.at(&json!({"world":[0,0,0]})).unwrap();
        h.step(&json!({"click":point,"button":"right"})).unwrap();
        assert!(h.app.viewport.context_menu.is_some(), "an ordinary right-click opens the menu");
        close(&mut h.app);
        // The browser took this click for itself and opened its own menu.
        h.app.menu.browser_menu = BrowserMenu::Taken;
        h.step(&json!({"click":point,"button":"right"})).unwrap();
        assert!(h.app.viewport.context_menu.is_none(), "the browser's menu is open: ours must not open under it");
        let status = h.app.status.as_ref().map(|(text, _, _)| text.clone()).unwrap_or_default();
        assert!(status.contains("browser"), "the user is told why: {status:?}");
    }

    /// #21229: on Windows, `pointerup` opens SolidCraft's menu before the browser confirms whether
    /// `contextmenu` was swallowed. When post-release confirmation reports `Taken`, the next frame
    /// closes the menu, restores any auto-picked selection, and tells the user why.
    #[test]
    fn windows_post_release_browser_take_dismisses_menu_and_restores_selection() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,-12],[20,-12]],"connect":false})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 80.0;
        h.settle();
        assert!(h.app.session.selection.is_empty());

        h.step(&json!({"click":{"world":[10,-12,0]},"button":"right"})).unwrap();
        assert!(h.app.viewport.context_menu.is_some(), "menu opens on pointerup before confirmation");
        assert!(!h.app.session.selection.is_empty(), "right-click picked the curve under the pointer");

        h.app.menu.browser_menu = BrowserMenu::Taken;
        h.frames(1);
        h.app.menu.browser_menu = BrowserMenu::Offered;

        assert!(h.app.viewport.context_menu.is_none(), "post-release confirmation dismisses our menu");
        assert!(h.app.session.selection.is_empty(), "auto-picked selection is restored when dismissed");
        let status = h.app.status.as_ref().map(|(text, _, _)| text.clone()).unwrap_or_default();
        assert!(status.contains("browser"), "the user is told why: {status:?}");
    }

    /// #21229: `Taken` with no open menu (for example after a right-drag orbit) does not post a
    /// status message, and left-click toolbar/button dropdowns (`toggle_for`) are never dismissed.
    #[test]
    fn browser_took_without_open_menu_stays_silent_and_spares_button_dropdown() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.settle();
        h.app.status = None;

        h.app.menu.browser_menu = BrowserMenu::Taken;
        dismiss_if_browser_took(&mut h.app);
        assert!(h.app.status.is_none(), "no menu open: must not post a false browser-took notice");

        let opener = egui::Rect::from_min_size(pos2(40.0, 60.0), egui::vec2(28.0, 28.0));
        toggle_for(&mut h.app, opener, opener.left_bottom(), Target::Units);
        assert_eq!(h.app.viewport.context_menu, Some(opener.left_bottom()));
        assert_eq!(h.app.menu.opener, Some(opener));

        dismiss_if_browser_took(&mut h.app);
        assert_eq!(h.app.viewport.context_menu, Some(opener.left_bottom()), "left-click dropdown stays open");
        assert!(h.app.status.is_none());
    }

    #[test]
    fn disabled_radial_menu_does_not_capture_right_button_hold() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let ctx = crate::fonts::test_context();
        let point = pos2(600.0, 400.0);
        app.viewport.mouse = Some(point);
        for (time, events) in [
            (
                0.0,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Secondary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            ),
            (1.0, vec![]),
        ] {
            let mut output = ctx.run_ui(egui::RawInput { time: Some(time), events, ..Default::default() }, |_| {
                assert!(Menu::marking_trigger(&ctx, egui::Id::unique("sc_context_menu"), false, true).is_none());
            });
            output.textures_delta.clear();
        }
        assert!(app.viewport.context_menu.is_none());
    }

    /// #25764: pressing a SpaceMouse Compact side button mapped to Fit/Home with radial menus
    /// disabled must only run the mapped view action and never open a radial or context menu, even
    /// if an emulated Secondary click arrives alongside it.
    #[test]
    fn spacemouse_side_button_with_radial_disabled_runs_action_without_opening_menu() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.settle();
        assert!(!h.app.preferences.navigation.radial_context_menu, "radial context menu stays off by default");

        let device = "hid 256f:c635";
        h.app.space_mouse.device = Some(device.into());
        h.app.preferences.space_mouse_buttons.insert(
            device.into(),
            [(1, crate::space_mouse::ButtonJob::View("fit".into())), (2, crate::space_mouse::ButtonJob::View("home".into()))].into(),
        );
        let point = h.at(&json!({"world":[0,0,0]})).unwrap();
        let pos = pos2(point[0] as f32, point[1] as f32);

        for (mask, label) in [(0b01, "Button 1 Fit"), (0b10, "Button 2 Home")] {
            h.app.cam.distance = 500.0;
            let before = h.app.cam;
            let now = h.ctx.input(|i| i.time) + 1.0;
            let mut raw = egui::RawInput {
                focused: true,
                time: Some(now),
                events: vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: true, modifiers: egui::Modifiers::NONE },
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: false, modifiers: egui::Modifiers::NONE },
                ],
                ..Default::default()
            };
            let seen = crate::space_mouse::Buttons {
                device: Some(device.into()),
                down: crate::space_mouse::ButtonSet::from_mask(mask),
                taps: crate::space_mouse::ButtonSet::from_mask(mask),
                ..Default::default()
            };
            crate::space_mouse::buttons_hook(&mut h.app, &h.ctx, seen, &mut raw);
            h.frame_with(raw.events);
            assert_ne!(h.app.cam, before, "{label} changed the camera");
            assert!(h.app.viewport.context_menu.is_none(), "{label} must not open a context menu");
            assert!(!h.app.menu.radial, "{label} must keep radial menu off");
        }

        // Even if `radial` was somehow latched while the preference is off, `open_target` / `describe` keep it off.
        h.app.menu.radial = true;
        open_for(&mut h.app, pos, Target::Viewport);
        assert!(!h.app.menu.radial);
        assert!(describe(&h.app)["radial"].as_array().unwrap().is_empty());
    }

    #[test]
    fn sectors_go_clockwise_from_the_top() {
        assert_eq!(sector(vec2(0.0, -50.0)), Some(0));
        assert_eq!(sector(vec2(50.0, -50.0)), Some(1));
        assert_eq!(sector(vec2(50.0, 0.0)), Some(2));
        assert_eq!(sector(vec2(0.0, 50.0)), Some(4));
        assert_eq!(sector(vec2(-50.0, 0.0)), Some(6));
        assert_eq!(sector(vec2(-50.0, -50.0)), Some(7));
        assert_eq!(sector(vec2(3.0, 3.0)), None);
    }

    #[test]
    fn list_goes_beside_the_ring_near_the_bottom() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0));
        let c = radial_center(pos2(800.0, 300.0), screen);
        assert!(list_place(c, 300.0, screen).y > c.y + RY, "room below");
        for at in [pos2(800.0, 900.0), pos2(1590.0, 900.0), pos2(10.0, 990.0)] {
            let c = radial_center(at, screen);
            let p = list_place(c, 400.0, screen);
            let r = Rect::from_min_size(p, vec2(LIST_W, 400.0));
            assert!(screen.contains_rect(r), "{at:?}: {r:?}");
            let ring = Rect::from_center_size(c, vec2(2.0 * RX, 2.0 * RY));
            assert!(!ring.intersects(r), "{at:?}: list {r:?} over ring {ring:?}");
        }
    }

    #[test]
    fn list_menus_flip_to_stay_in_the_window() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0));
        let size = vec2(LIST_W, 300.0);
        assert_eq!(place(pos2(100.0, 100.0), Vec2::ZERO, size, screen), pos2(100.0, 100.0), "room right and below");
        assert_eq!(place(pos2(1500.0, 900.0), Vec2::ZERO, size, screen), pos2(1500.0 - LIST_W, 600.0), "ends at the cursor");
        assert_eq!(place(pos2(1500.0, 900.0), vec2(12.0, 12.0), size, screen), pos2(1488.0 - LIST_W, 588.0), "the gap both ways");
        let tall = vec2(LIST_W, 700.0);
        assert_eq!(place(pos2(100.0, 500.0), Vec2::ZERO, tall, screen).y, 300.0, "room on neither side: against the bottom");
        assert_eq!(place(pos2(100.0, 500.0), Vec2::ZERO, vec2(LIST_W, 1200.0), screen).y, 0.0, "taller than the window: from the top");
    }

    #[test]
    fn radial_menu_stays_on_screen() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0));
        for at in [pos2(2.0, 2.0), pos2(1199.0, 799.0), pos2(600.0, 400.0), pos2(-50.0, 900.0)] {
            let c = radial_center(at, screen);
            assert!(screen.contains_rect(Rect::from_center_size(c, vec2(2.0 * RX, 2.0 * RY))));
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Remove Tube on a frame member's menu (#15705)

    use crate::scenario::Harness;

    /// A Frame Member `Rail` of 40 mm tubes on the four lines of a 600 × 400 rectangle on XY, a
    /// second one `Post` on a 3D line, and a box `Box` away from both.
    fn framed() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
        for (id, p) in [
            ("sketch.create", json!({"plane": "XY", "name": "Frame"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [600, 400]})),
            ("sketch.finish", json!({})),
            ("frame.member", json!({"sketch": "Frame", "name": "Rail", "body_name": "Rail", "profile": tube})),
            ("sketch.create", json!({"plane": "XY", "name": "Post path"})),
            ("sketch.options", json!({"sketch_3d": true})),
            ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 500]]})),
            ("sketch.finish", json!({})),
            ("frame.member", json!({"sketch": "Post path", "name": "Post", "body_name": "Post", "profile": tube})),
            ("solid.box", json!({"length": 100, "width": 100, "height": 100, "center": [1000, 1000, 50], "operation": "new", "body_name": "Box"})),
        ] {
            h.app.run(id, p).unwrap();
        }
        h
    }

    /// Feature `name`'s id and the bodies it made.
    fn made_by(h: &Harness, name: &str) -> (u64, Vec<String>) {
        let id = h.app.session.doc.find_feature(name).unwrap().id;
        let world = crate::open_meshing::session_world(&h.app.session);
        (id, world.bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect())
    }

    /// The member (line) id the Frame Member keeps for `body`.
    fn line_of(h: &Harness, feature: u64, body: &str) -> String {
        let FeatureKind::FrameMember { names, .. } = &h.app.session.doc.feature(feature).unwrap().kind else { panic!("not a Frame Member") };
        names.iter().find(|(_, b)| *b == body).map(|(line, _)| line.clone()).unwrap()
    }

    fn select_bodies(h: &mut Harness, bodies: &[&str]) {
        h.app.session.selection = bodies.iter().map(|b| Sel::Body { name: (*b).into() }).collect();
    }

    fn remove_tube(menu: &[Item]) -> Option<&Item> {
        menu.iter().find(|i| i.id == "frame.remove_member")
    }

    #[test]
    fn a_member_body_has_remove_tube_in_the_viewport_and_browser_menus() {
        let mut h = framed();
        let (rail, bodies) = made_by(&h, "Rail");
        assert_eq!(bodies.len(), 4, "{bodies:?}");
        let body = bodies[1].clone();
        let want = json!({"members": [{"feature": rail, "line": line_of(&h, rail, &body)}]});
        select_bodies(&mut h, &[&body]);
        let viewport = items(&h.app, &Target::Viewport);
        let browser = items(&h.app, &Target::Body { name: body.clone() });
        for (menu, what) in [(&viewport, "viewport"), (&browser, "browser")] {
            let item = remove_tube(menu).unwrap_or_else(|| panic!("the {what} menu offers Remove Tube"));
            assert_eq!(item.label, "Remove Tube", "{what}");
            assert_eq!(item.icon, "delete", "{what}");
            assert!(item.enabled, "{what}");
            assert_eq!(item.params, Some(want.clone()), "{what}");
            // Beside Remove, which stays: it hides the body in a step of its own.
            let at = menu.iter().position(|i| i.id == "solid.remove").unwrap_or_else(|| panic!("{what} keeps Remove"));
            assert_eq!(menu.get(at + 1).map(|i| i.id.as_str()), Some("frame.remove_member"), "{what}");
        }
    }

    #[test]
    fn remove_tube_from_the_menu_takes_out_that_member_in_one_undo_step() {
        let mut h = framed();
        let (rail, bodies) = made_by(&h, "Rail");
        let body = bodies[2].clone();
        select_bodies(&mut h, &[&body]);
        let item = remove_tube(&items(&h.app, &Target::Viewport)).cloned().unwrap();
        let undo = h.app.session.undo.len();
        run_item(&mut h.app, &item, egui::pos2(0.0, 0.0));
        let (_, after) = made_by(&h, "Rail");
        assert_eq!(after.len(), 3, "{after:?} {:?}", h.app.status);
        assert!(!after.contains(&body), "{body} is gone: {after:?}");
        assert!(bodies.iter().filter(|b| **b != body).all(|b| after.contains(b)), "the others keep their names: {after:?}");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(made_by(&h, "Rail"), (rail, bodies), "undo puts it back");
    }

    #[test]
    fn two_selected_members_say_remove_2_tubes() {
        let mut h = framed();
        let (rail, bodies) = made_by(&h, "Rail");
        select_bodies(&mut h, &[&bodies[0], &bodies[3]]);
        let item = remove_tube(&items(&h.app, &Target::Viewport)).cloned().unwrap();
        assert_eq!(item.label, "Remove 2 Tubes");
        let members: Vec<Value> = [&bodies[0], &bodies[3]].iter().map(|b| json!({"feature": rail, "line": line_of(&h, rail, b)})).collect();
        assert_eq!(item.params, Some(json!({ "members": members })));
        run_item(&mut h.app, &item, egui::pos2(0.0, 0.0));
        assert_eq!(made_by(&h, "Rail").1, vec![bodies[1].clone(), bodies[2].clone()], "{:?}", h.app.status);
    }

    /// A Browser row in a selection of members offers Remove N Tubes for the selection, as the
    /// mesh items do; a row outside it, Remove Tube for that body alone.
    #[test]
    fn a_browser_row_in_a_member_selection_says_remove_n_tubes() {
        let mut h = framed();
        let (rail, bodies) = made_by(&h, "Rail");
        select_bodies(&mut h, &[&bodies[0], &bodies[3]]);
        let item = remove_tube(&items(&h.app, &Target::Body { name: bodies[3].clone() })).cloned().unwrap();
        assert_eq!(item.label, "Remove 2 Tubes");
        let members: Vec<Value> = [&bodies[0], &bodies[3]].iter().map(|b| json!({"feature": rail, "line": line_of(&h, rail, b)})).collect();
        assert_eq!(item.params, Some(json!({ "members": members })));
        let item = remove_tube(&items(&h.app, &Target::Body { name: bodies[1].clone() })).cloned().unwrap();
        assert_eq!(item.label, "Remove Tube");
        assert_eq!(item.params, Some(json!({"members": [{"feature": rail, "line": line_of(&h, rail, &bodies[1])}]})));
    }

    #[test]
    fn a_plain_body_has_no_remove_tube() {
        let mut h = framed();
        let (_, rails) = made_by(&h, "Rail");
        let (_, posts) = made_by(&h, "Post");
        assert_eq!(posts.len(), 1, "{posts:?}");
        select_bodies(&mut h, &["Box"]);
        assert!(remove_tube(&items(&h.app, &Target::Viewport)).is_none(), "a plain body");
        assert!(remove_tube(&items(&h.app, &Target::Body { name: "Box".into() })).is_none(), "a plain body in the Browser");
        assert!(items(&h.app, &Target::Viewport).iter().any(|i| i.id == "solid.remove"), "Remove stays");
        select_bodies(&mut h, &[&rails[0], "Box"]);
        assert!(remove_tube(&items(&h.app, &Target::Viewport)).is_none(), "a member with a plain body");
        select_bodies(&mut h, &[&rails[0], &posts[0]]);
        assert!(remove_tube(&items(&h.app, &Target::Viewport)).is_none(), "members of two Frame Members");
    }

    /// A right-click on a tube selects its face (the default filter): that menu offers Remove
    /// Tube for the face's member too.
    #[test]
    fn a_member_face_has_remove_tube() {
        let mut h = framed();
        let (rail, bodies) = made_by(&h, "Rail");
        let face = |body: &str| Sel::Face { body: body.into(), index: 0, point: cad_values::Vec3::new(0.0, 0.0, 0.0) };
        h.app.session.selection = vec![face(&bodies[1]), face(&bodies[1]), face(&bodies[2])];
        let item = remove_tube(&items(&h.app, &Target::Viewport)).cloned().expect("the face menu offers Remove Tube");
        assert_eq!(item.label, "Remove 2 Tubes");
        let members: Vec<Value> = [&bodies[1], &bodies[2]].iter().map(|b| json!({"feature": rail, "line": line_of(&h, rail, b)})).collect();
        assert_eq!(item.params, Some(json!({ "members": members })));
        h.app.session.selection = vec![face("Box")];
        assert!(remove_tube(&items(&h.app, &Target::Viewport)).is_none(), "a plain body's face");
    }

    /// A locked tube is never taken out from a menu: Remove Tube is off while any selected member
    /// is locked, and a Browser row in such a selection offers its own tube alone.
    #[test]
    fn a_locked_member_is_not_removed_from_a_menu() {
        let mut h = framed();
        let (rail, bodies) = made_by(&h, "Rail");
        h.app.session.visibility.locked_bodies.push(bodies[0].clone());
        select_bodies(&mut h, &[&bodies[0], &bodies[3]]);
        assert!(!remove_tube(&items(&h.app, &Target::Viewport)).unwrap().enabled, "the viewport's");
        let item = remove_tube(&items(&h.app, &Target::Body { name: bodies[3].clone() })).cloned().unwrap();
        assert!(item.enabled);
        assert_eq!(item.params, Some(json!({"members": [{"feature": rail, "line": line_of(&h, rail, &bodies[3])}]})), "the row's own tube");
    }

    /// Collision Shape ▸ each choice shows its own shape, a drawn icon and not the body's cube
    /// the command has, nor the placeholder.
    #[test]
    fn each_collision_shape_choice_has_its_own_icon() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
        let menu = items(&h.app, &Target::Body { name: "Block".into() });
        let shapes = menu.iter().find(|i| i.id == "body.collision").expect("a body offers Collision Shape");
        let icons: Vec<&str> = shapes.children.iter().map(|c| &*c.icon).collect();
        assert_eq!(icons, ["collision_auto", "mesh_body", "box", "cylinder", "sphere", "contact_off"]);
        for icon in icons {
            assert!(!crate::icon_svg::resolve(icon).placeholder, "{icon} is drawn");
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Viewport and multi-selection Isolate / Show/Hide

    /// Assembly with three sibling components: `CompA` and `CompB` each contain two bodies, and
    /// `CompC` contains one body. Returns `(harness, [occ_a, occ_b, occ_c])` with root active.
    fn three_component_assembly() -> (Harness, [u64; 3]) {
        let mut h = Harness::new();
        h.app.home.open = false;
        let mut occs = [0u64; 3];
        for (i, (name, x, bodies)) in [("CompA", 0, 2), ("CompB", 40, 2), ("CompC", 80, 1)].into_iter().enumerate() {
            h.app.run("component.activate", json!({ "component": "root" })).unwrap();
            occs[i] = h.app.run("component.create", json!({ "name": name })).unwrap()["occurrence"].as_u64().unwrap();
            for j in 0..bodies {
                h.app
                    .run(
                        "solid.box",
                        json!({
                            "length": 10,
                            "width": 10,
                            "height": 10,
                            "corner": [x, j * 30, 0],
                            "operation": "new_body",
                            "body_name": format!("{name}_{j}"),
                        }),
                    )
                    .unwrap();
            }
        }
        h.app.run("component.activate", json!({ "component": "root" })).unwrap();
        (h, occs)
    }

    /// Three separate root-level bodies (`BoxA`, `BoxB`, `BoxC`).
    fn three_root_boxes() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        for (name, x) in [("BoxA", 0), ("BoxB", 30), ("BoxC", 60)] {
            h.app
                .run(
                    "solid.box",
                    json!({
                        "length": 10,
                        "width": 10,
                        "height": 10,
                        "corner": [x, 0, 0],
                        "operation": "new_body",
                        "body_name": name,
                    }),
                )
                .unwrap();
        }
        h
    }

    /// Preview Selection of a menu, which offers it once, in a submenu and never in the first list.
    fn preview_row(h: &crate::scenario::Harness, target: &Target) -> Item {
        let is_preview = |item: &Item| item.id == "tab.view.preview_selection";
        assert!(!shown(&h.app, target).iter().any(is_preview), "{target:?}");
        let mut found: Vec<Item> = entries(&h.app, target).into_iter().filter(is_preview).collect();
        assert_eq!(found.len(), 1, "{target:?}");
        found.remove(0)
    }

    #[test]
    fn selection_preview_in_the_viewport_and_browser_keeps_the_picked_bodies() {
        let mut h = three_root_boxes();
        select_bodies(&mut h, &["BoxA", "BoxC"]);
        for (target, names) in [
            (Target::Viewport, json!(["BoxA", "BoxC"])),
            (Target::Body { name: "BoxC".into() }, json!(["BoxA", "BoxC"])),
            (Target::Body { name: "BoxB".into() }, json!(["BoxB"])),
        ] {
            let item = preview_row(&h, &target);
            assert!(item.enabled);
            assert_eq!(item.params, Some(json!({"bodies": names})));
            run_item(&mut h.app, &item, Pos2::ZERO);
            assert!(h.app.docs.selection_preview.is_some());
            h.app.run("tab.view.preview_selection", json!({"close":true})).unwrap();
        }
    }

    #[test]
    fn selection_preview_resolves_only_the_chosen_copy_of_a_component() {
        let (mut h, [first, second, _]) = three_component_assembly();
        let copy = h.app.run("occurrence.copy", json!({"occurrence": first, "translate": [120,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
        let placed = h.app.session.occurrence_bodies(&[copy], true).unwrap();
        assert_eq!(placed.len(), 2);
        let target = Target::Occurrence { path: vec![copy] };
        let row = preview_row(&h, &target);
        assert_eq!(row.params, Some(json!({"bodies": placed})));
        let occurrence = |id| Sel::Occurrence { path: vec![id] };
        h.app.session.selection = vec![occurrence(copy), occurrence(second)];
        let mut expected = placed;
        expected.extend(h.app.session.occurrence_bodies(&[second], true).unwrap());
        expected.sort();
        for target in [target, Target::Viewport] {
            let row = preview_row(&h, &target);
            let reply = h.app.run(&row.id, row.params.unwrap()).unwrap();
            assert_eq!(reply["bodies"], json!(expected));
        }
        let reply = h.app.run("tab.view.preview_selection", json!({})).unwrap();
        assert_eq!(reply["bodies"], json!(expected));
        let mut camera = h.app.cam;
        let scene =
            solidcraft_engine::view::selection_scene(&h.app.session, &mut camera, &expected, &solidcraft_engine::view::Palette::DEFAULT).unwrap();
        assert_eq!(scene.meshes.len(), 4);
        assert!(scene.grid.is_empty());
        assert!((camera.target.x - 85.0).abs() < 1e-6, "fit spans the selected placements at x=40..130");
    }

    #[test]
    fn viewport_face_isolate_keeps_all_bodies_of_selected_components() {
        let (mut h, [occ_a, occ_b, occ_c]) = three_component_assembly();
        let a_bodies = h.app.session.occurrence_bodies(&[occ_a], true).unwrap();
        let b_bodies = h.app.session.occurrence_bodies(&[occ_b], true).unwrap();
        let c_bodies = h.app.session.occurrence_bodies(&[occ_c], true).unwrap();
        assert_eq!((a_bodies.len(), b_bodies.len(), c_bodies.len()), (2, 2, 1));

        let face = |body: &str| Sel::Face { body: body.into(), index: 0, point: cad_values::Vec3::new(0.0, 0.0, 0.0) };
        h.app.session.selection = vec![face(&a_bodies[0]), face(&b_bodies[0])];

        let menu = items(&h.app, &Target::Viewport);
        let hide = menu.iter().find(|i| i.label == "Show/Hide").expect("face menu offers Show/Hide");
        assert_eq!(hide.id, "ui.hide");
        assert_eq!(hide.params, Some(json!({ "bodies": [a_bodies[0], b_bodies[0]] })));

        let isolate = menu.iter().find(|i| i.label == "Isolate").cloned().expect("face menu offers Isolate");
        assert_eq!(isolate.id, "ui.isolateOccurrence");
        assert_eq!(isolate.params, Some(json!({ "paths": [[occ_a], [occ_b]] })));

        run_item(&mut h.app, &isolate, Pos2::ZERO);
        assert!(h.app.session.occurrence_hidden(&[occ_c]), "unselected component is hidden");
        assert!(!h.app.session.occurrence_hidden(&[occ_a]) && !h.app.session.occurrence_hidden(&[occ_b]));
        assert!(a_bodies.iter().all(|b| h.app.session.body_visible(b)), "every body of CompA stays visible");
        assert!(b_bodies.iter().all(|b| h.app.session.body_visible(b)), "every body of CompB stays visible");
        assert!(!h.app.session.body_visible(&c_bodies[0]), "CompC body is hidden");
    }

    #[test]
    fn viewport_face_and_edge_isolate_uses_bodies_for_root_selection() {
        let mut h = three_root_boxes();
        let face = |body: &str| Sel::Face { body: body.into(), index: 0, point: cad_values::Vec3::new(0.0, 0.0, 0.0) };
        let edge = |body: &str| Sel::Edge { body: body.into(), index: 0, point: cad_values::Vec3::new(0.0, 0.0, 0.0) };

        h.app.session.selection = vec![face("BoxA"), face("BoxB")];
        let menu = items(&h.app, &Target::Viewport);
        let hide = menu.iter().find(|i| i.label == "Show/Hide").expect("face menu offers Show/Hide");
        assert_eq!(hide.id, "ui.hide");
        assert_eq!(hide.params, Some(json!({ "bodies": ["BoxA", "BoxB"] })));

        let isolate = menu.iter().find(|i| i.label == "Isolate").cloned().expect("face menu offers Isolate");
        assert_eq!(isolate.id, "ui.isolate");
        assert_eq!(isolate.params, Some(json!({ "bodies": ["BoxA", "BoxB"] })));

        run_item(&mut h.app, &isolate, Pos2::ZERO);
        assert!(h.app.session.body_visible("BoxA") && h.app.session.body_visible("BoxB"));
        assert!(!h.app.session.body_visible("BoxC"), "unselected root body is hidden");

        h.app.run("browser.visibility", json!({ "folder": "all", "visible": true })).unwrap();
        h.app.session.selection = vec![edge("BoxA"), edge("BoxB")];
        let edge_menu = items(&h.app, &Target::Viewport);
        let edge_hide = edge_menu.iter().find(|i| i.label == "Show/Hide").expect("edge menu offers Show/Hide");
        assert_eq!(edge_hide.params, Some(json!({ "bodies": ["BoxA", "BoxB"] })));
        let edge_isolate = edge_menu.iter().find(|i| i.label == "Isolate").cloned().expect("edge menu offers Isolate");
        assert_eq!(edge_isolate.id, "ui.isolate");
        assert_eq!(edge_isolate.params, Some(json!({ "bodies": ["BoxA", "BoxB"] })));
        run_item(&mut h.app, &edge_isolate, Pos2::ZERO);
        assert!(h.app.session.body_visible("BoxA") && h.app.session.body_visible("BoxB"));
        assert!(!h.app.session.body_visible("BoxC"));
    }

    /// Every menu of a placement, in the Browser and in the view, selects all of its part's (#30151).
    #[test]
    fn a_placements_menus_select_every_instance_of_its_part() {
        let (mut h, [occ_a, occ_b, occ_c]) = three_component_assembly();
        let part = h.app.session.occurrence_placement(&[occ_a]).unwrap().component;
        let copy = h.app.run("occurrence.copy", json!({"component": part, "translate": [0, 90, 0]})).unwrap()["occurrence"].as_u64().unwrap();
        let placed = |ids: &[u64]| ids.iter().map(|id| Sel::Occurrence { path: vec![*id] }).collect::<Vec<_>>();
        let row = |h: &Harness, target: &Target| {
            // One submenu away, never in the first list.
            let select: Vec<Item> = shown(&h.app, target).into_iter().filter(|i| i.id == "ui.menu.select").collect();
            assert_eq!(select.len(), 1);
            assert!(!shown(&h.app, target).iter().any(|i| i.id == "select.components"));
            let row = select[0].children.iter().find(|i| i.id == "select.components").expect("Select offers Select All Instances").clone();
            assert_eq!(row.label, "Select All Instances");
            assert!(row.enabled);
            row
        };

        // The Browser row alone, whatever else is selected.
        h.app.session.selection = placed(&[occ_c]);
        let browser = row(&h, &Target::Occurrence { path: vec![occ_a] });
        run_item(&mut h.app, &browser, Pos2::ZERO);
        assert_eq!(h.app.session.selection, placed(&[occ_a, copy]));
        assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some("Instances selected: 2"));

        // Several selected rows: the parts of all of them.
        h.app.session.selection = placed(&[copy, occ_b]);
        let several = row(&h, &Target::Occurrence { path: vec![occ_b] });
        run_item(&mut h.app, &several, Pos2::ZERO);
        assert_eq!(h.app.session.selection, placed(&[occ_a, occ_b, copy]));

        // In the view: a body of a placement, one of its faces, and the placement itself.
        let body = h.app.session.occurrence_bodies(&[occ_a], true).unwrap()[0].clone();
        let face = Sel::Face { body: body.clone(), index: 0, point: cad_values::Vec3::new(0.0, 0.0, 0.0) };
        for picked in [Sel::Body { name: body }, face, Sel::Occurrence { path: vec![copy] }] {
            h.app.session.selection = vec![picked.clone()];
            let view = row(&h, &Target::Viewport);
            run_item(&mut h.app, &view, Pos2::ZERO);
            assert_eq!(h.app.session.selection, placed(&[occ_a, copy]), "{picked:?}");
        }

        // A component picked in the Browser before is let go of: Delete takes the instances only.
        h.app.tree.picked_components = vec![h.app.session.occurrence_placement(&[occ_c]).unwrap().component];
        h.app.run("select.components", json!({"component": part})).unwrap();
        let delete = crate::delete::selection_params(&h.app);
        assert_eq!((delete["items"].as_array().map(Vec::len), &delete["occurrences"]), (Some(2), &json!([])), "{delete}");
    }

    #[test]
    fn occurrence_selection_isolates_multiple_occurrences_from_viewport_and_browser() {
        let (mut h, [occ_a, occ_b, occ_c]) = three_component_assembly();
        let a_bodies = h.app.session.occurrence_bodies(&[occ_a], true).unwrap();
        let b_bodies = h.app.session.occurrence_bodies(&[occ_b], true).unwrap();
        let c_bodies = h.app.session.occurrence_bodies(&[occ_c], true).unwrap();

        h.app.session.selection = vec![Sel::Occurrence { path: vec![occ_a] }, Sel::Occurrence { path: vec![occ_b] }];

        // Viewport context menu with selected occurrences
        let vp_menu = items(&h.app, &Target::Viewport);
        let vp_hide = vp_menu.iter().find(|i| i.label == "Show/Hide").expect("viewport occurrence menu offers Show/Hide");
        assert_eq!(vp_hide.id, "browser.visibility");
        assert_eq!(vp_hide.params, Some(json!({ "visible": false, "paths": [[occ_a], [occ_b]] })));
        assert!(vp_menu.iter().any(|i| i.id == "ui.zoomTo"), "viewport occurrence menu offers Zoom to Selection");

        let vp_isolate = vp_menu.iter().find(|i| i.label == "Isolate").cloned().expect("viewport occurrence menu offers Isolate");
        assert_eq!(vp_isolate.id, "ui.isolateOccurrence");
        assert_eq!(vp_isolate.params, Some(json!({ "paths": [[occ_a], [occ_b]] })));

        run_item(&mut h.app, &vp_isolate, Pos2::ZERO);
        assert!(h.app.session.occurrence_hidden(&[occ_c]));
        assert!(!h.app.session.occurrence_hidden(&[occ_a]) && !h.app.session.occurrence_hidden(&[occ_b]));
        assert!(a_bodies.iter().all(|b| h.app.session.body_visible(b)));
        assert!(b_bodies.iter().all(|b| h.app.session.body_visible(b)));
        assert!(!h.app.session.body_visible(&c_bodies[0]));

        // Browser context menu on a selected occurrence row
        h.app.run("browser.visibility", json!({ "folder": "all", "visible": true })).unwrap();
        let browser_menu = items(&h.app, &Target::Occurrence { path: vec![occ_a] });
        let browser_isolate = browser_menu.iter().find(|i| i.label == "Isolate").cloned().expect("browser occurrence menu offers Isolate");
        assert_eq!(browser_isolate.id, "ui.isolateOccurrence");
        assert_eq!(browser_isolate.params, Some(json!({ "paths": [[occ_a], [occ_b]] })));

        run_item(&mut h.app, &browser_isolate, Pos2::ZERO);
        assert!(h.app.session.occurrence_hidden(&[occ_c]));
        assert!(!h.app.session.occurrence_hidden(&[occ_a]) && !h.app.session.occurrence_hidden(&[occ_b]));

        // Legacy single-path parameter fallback on ui.isolateOccurrence
        h.app.run("browser.visibility", json!({ "folder": "all", "visible": true })).unwrap();
        let legacy = act("ui.isolateOccurrence", "Isolate", "body").with(json!({ "path": [occ_a] }));
        run_item(&mut h.app, &legacy, Pos2::ZERO);
        assert!(!h.app.session.occurrence_hidden(&[occ_a]));
        assert!(h.app.session.occurrence_hidden(&[occ_b]) && h.app.session.occurrence_hidden(&[occ_c]));
    }

    #[test]
    fn identification_color_menus_keep_the_feature_color_when_a_body_or_design_uses_one_color() {
        let mut h = three_root_boxes();
        let id = h.app.session.doc.features[0].id;
        let feature = Target::Feature { id };
        let timeline = Target::Timeline { feature: id };
        let body = Target::Body { name: "BoxA".into() };
        let design = Target::Component { id: 0 };
        let menu = |h: &Harness, target| entries(&h.app, target).into_iter().find(|i| i.id == "appearance.identification_color");
        let red = solidcraft_engine::doc::component_color::PALETTE[11];
        let colors = menu(&h, &timeline).unwrap();
        assert!(!colors.children.iter().any(|i| i.checked.is_some() && !i.radio));
        let swatch = colors.children.iter().find(|i| i.swatch == Some(red)).unwrap();
        run_item(&mut h.app, swatch, Pos2::ZERO);
        assert!(h.app.session.colored_components.is_some());
        assert!(menu(&h, &feature).unwrap().children.iter().any(|i| i.swatch == Some(red) && i.checked == Some(true)));

        for target in [&body, &design] {
            let colors = menu(&h, target).unwrap();
            let stock = colors.children.iter().find(|i| i.swatch.is_some() && i.swatch != Some(red)).unwrap();
            run_item(&mut h.app, stock, Pos2::ZERO);
            for uniform in [false, true] {
                let colors = menu(&h, target).unwrap();
                let toggle = colors.children.iter().find(|i| i.checked.is_some() && !i.radio).unwrap();
                assert_eq!(toggle.checked, Some(uniform));
                run_item(&mut h.app, toggle, Pos2::ZERO);
                assert_eq!(h.app.session.doc.identification_feature(id).unwrap().color, red);
            }
            let colors = menu(&h, target).unwrap();
            let clear = colors.children.iter().find(|i| i.label == "Clear Color").unwrap();
            run_item(&mut h.app, clear, Pos2::ZERO);
            assert!(menu(&h, target).unwrap().children.iter().all(|i| i.checked != Some(true)));
        }

        select_bodies(&mut h, &["BoxA", "BoxB"]);
        assert!(menu(&h, &body).is_none());
        let other = h.app.session.doc.features[1].id;
        h.app.session.selection = vec![Sel::Feature { id }, Sel::Feature { id: other }];
        for target in [&timeline, &feature] {
            let colors = menu(&h, target).unwrap();
            assert!(!colors.enabled && colors.children.iter().all(|i| !i.enabled));
        }
        h.app.session.selection.clear();
        h.app.ui.tab = "RENDER".into();
        for target in [&body, &design, &timeline, &feature] {
            assert!(menu(&h, target).is_none());
        }
    }

    #[test]
    fn body_style_menus_mark_the_common_choice_and_restore_inheritance() {
        let mut h = three_root_boxes();
        let browser = Target::Body { name: "BoxA".into() };
        let rows = |h: &Harness, target: &Target| items(&h.app, target).into_iter().find(|i| i.id == "body.visual_style").unwrap().children;
        let checked =
            |h: &Harness, target: &Target| rows(h, target).into_iter().filter(|i| i.checked == Some(true)).map(|i| i.label).collect::<Vec<_>>();
        assert_eq!(checked(&h, &browser), ["Use view style"]);
        let menu = rows(&h, &browser);
        assert_eq!(
            menu.iter().filter(|i| !i.is_sep()).map(|i| i.label.as_str()).collect::<Vec<_>>(),
            ["Use view style", "Shaded with edges", "Shaded", "Wireframe", "Shaded with hidden edges"]
        );
        run_item(&mut h.app, menu.iter().find(|i| i.label == "Shaded").unwrap(), Pos2::ZERO);
        assert_eq!(checked(&h, &browser), ["Shaded"]);
        select_bodies(&mut h, &["BoxA", "BoxB"]);
        assert!(checked(&h, &browser).is_empty());
        let wire = rows(&h, &browser).into_iter().find(|i| i.label == "Wireframe").unwrap();
        assert_eq!(wire.params, Some(json!({"bodies":["BoxA","BoxB"],"style":"wireframe"})));
        run_item(&mut h.app, &wire, Pos2::ZERO);
        assert_eq!(checked(&h, &Target::Viewport), ["Wireframe"]);
        assert_eq!(checked(&h, &Target::Body { name: "BoxC".into() }), ["Use view style"]);
        let inherit = rows(&h, &Target::Viewport).into_iter().find(|i| i.label == "Use view style").unwrap();
        run_item(&mut h.app, &inherit, Pos2::ZERO);
        assert!(h.app.session.doc.body_visual_styles.is_empty());
        assert_eq!(h.app.ui.visual_style, 0);
    }

    #[test]
    fn browser_body_menu_multi_selection_isolates_and_toggles_visibility() {
        let mut h = three_root_boxes();
        select_bodies(&mut h, &["BoxA", "BoxB"]);

        let menu = items(&h.app, &Target::Body { name: "BoxA".into() });
        let isolate = menu.iter().find(|i| i.label == "Isolate").cloned().expect("body menu offers Isolate");
        assert_eq!(isolate.id, "ui.isolate");
        assert_eq!(isolate.params, Some(json!({ "bodies": ["BoxA", "BoxB"] })));

        run_item(&mut h.app, &isolate, Pos2::ZERO);
        assert!(h.app.session.body_visible("BoxA") && h.app.session.body_visible("BoxB"));
        assert!(!h.app.session.body_visible("BoxC"));

        // Mixed visibility across the multi-selection hides all selected bodies, then shows all.
        h.app.run("browser.visibility", json!({ "folder": "all", "visible": true })).unwrap();
        h.app.run("browser.visibility", json!({ "items": ["BoxA"], "visible": false })).unwrap();

        let hide =
            items(&h.app, &Target::Body { name: "BoxA".into() }).into_iter().find(|i| i.label == "Show/Hide").expect("body menu offers Show/Hide");
        assert_eq!(hide.id, "ui.hide");
        assert_eq!(hide.params, Some(json!({ "bodies": ["BoxA", "BoxB"] })));
        run_item(&mut h.app, &hide, Pos2::ZERO);
        assert!(!h.app.session.body_visible("BoxA") && !h.app.session.body_visible("BoxB"));

        let show =
            items(&h.app, &Target::Body { name: "BoxA".into() }).into_iter().find(|i| i.label == "Show/Hide").expect("body menu offers Show/Hide");
        assert_eq!(show.id, "ui.show");
        assert_eq!(show.params, Some(json!({ "bodies": ["BoxA", "BoxB"] })));
        run_item(&mut h.app, &show, Pos2::ZERO);
        assert!(h.app.session.body_visible("BoxA") && h.app.session.body_visible("BoxB"));

        // Edge lines (#21975) also go to the whole selection, and the label reads all of it: with
        // only BoxB drawn without them, the row offers to hide them on both.
        h.app.run("body.edge_lines", json!({ "body": "BoxB", "show": false })).unwrap();
        let edge_item = |h: &Harness| {
            items(&h.app, &Target::Body { name: "BoxA".into() }).into_iter().find(|i| i.id == "body.edge_lines").expect("body menu offers Edge Lines")
        };
        let hide_edges = edge_item(&h);
        assert_eq!(hide_edges.label, "Hide Edge Lines");
        assert_eq!(hide_edges.params, Some(json!({ "bodies": ["BoxA", "BoxB"], "show": false })));
        run_item(&mut h.app, &hide_edges, Pos2::ZERO);
        assert!(["BoxA", "BoxB"].iter().all(|b| h.app.session.doc.edgeless_bodies.contains(*b)));
        let show_edges = edge_item(&h);
        assert_eq!(show_edges.label, "Show Edge Lines");
        assert_eq!(show_edges.params, Some(json!({ "bodies": ["BoxA", "BoxB"], "show": true })));

        // A body outside the selection still targets only itself.
        let other =
            items(&h.app, &Target::Body { name: "BoxC".into() }).into_iter().find(|i| i.label == "Isolate").expect("other body menu offers Isolate");
        assert_eq!(other.params, Some(json!({ "bodies": ["BoxC"] })));
    }

    /// Edge lines hidden from one placement of a part are hidden on every placement, and each
    /// placement's menu then offers to show them again.
    #[test]
    fn edge_lines_hidden_on_a_copy_are_offered_again_on_every_placement() {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "K"})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Lid"})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app.run("occurrence.copy", json!({"component": "K", "translate": [20, 0, 0]})).unwrap();
        let item = |h: &Harness, name: &str| {
            items(&h.app, &Target::Body { name: name.into() }).into_iter().find(|i| i.id == "body.edge_lines").expect("body menu offers Edge Lines")
        };
        let hide = item(&h, "Lid (K:2)");
        assert_eq!(hide.label, "Hide Edge Lines");
        run_item(&mut h.app, &hide, Pos2::ZERO);
        for name in ["Lid", "Lid (K:2)"] {
            assert_eq!(item(&h, name).label, "Show Edge Lines", "{name}");
        }
        let show = item(&h, "Lid (K:2)");
        run_item(&mut h.app, &show, Pos2::ZERO);
        assert!(h.app.session.doc.edgeless_bodies.is_empty(), "shown again");
    }

    /// A body locked on one placement of its part is deleted from no other: Delete is off in the
    /// other's menu too, and a picked copy, or a face of a locked mesh, is left out of what the
    /// Delete key takes.
    #[test]
    fn a_body_locked_on_one_placement_is_not_deleted_from_another() {
        let mut h = crate::preselect_tests::mesh_conversion_harness();
        h.app.run("component.create", json!({"name": "K"})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "body_name": "Lid"})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app.run("occurrence.copy", json!({"component": "K", "translate": [20, 0, 0]})).unwrap();
        let picks = [json!({"type": "body", "name": "Lid (K:2)"}), json!({"type": "face", "body": "Mesh", "index": 0, "point": [0, 0, 0]})];
        for (pick, name) in picks.iter().zip(["Lid", "Mesh"]) {
            h.app.run("select.set", json!({"items": [pick]})).unwrap();
            let taken = |h: &Harness| crate::delete::selection_params(&h.app)["items"].as_array().map(Vec::len);
            assert_eq!(taken(&h), Some(1), "{name} unlocked");
            h.app.session.visibility.locked_bodies = vec![name.into()];
            assert_eq!(taken(&h), Some(0), "{name} locked");
            h.app.session.visibility.locked_bodies.clear();
        }
        let delete = |h: &Harness| {
            items(&h.app, &Target::Body { name: "Lid (K:2)".into() })
                .into_iter()
                .find(|i| i.id == "ui.delete")
                .expect("body menu offers Delete")
                .enabled
        };
        assert!(delete(&h));
        h.app.session.visibility.locked_bodies = vec!["Lid".into()];
        assert!(!delete(&h), "locked on the first placement");
    }

    /// A mesh body's menu turns its triangle edges on and off (`body.triangle_edges`); a solid's
    /// menu has no such row, as a solid has no triangles of its own.
    #[test]
    fn a_mesh_body_menu_shows_and_hides_its_triangle_edges() {
        let mut h = crate::preselect_tests::mesh_conversion_harness();
        h.app
            .run("solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [40, 0, 5], "body_name": "Block", "operation": "new"}))
            .unwrap();
        let item = |h: &Harness| items(&h.app, &Target::Body { name: "Mesh".into() }).into_iter().find(|i| i.id == "body.triangle_edges");
        let ids: Vec<String> = items(&h.app, &Target::Body { name: "Mesh".into() }).into_iter().map(|i| i.id).collect();
        let edge_lines = ids.iter().position(|id| id == "body.edge_lines").expect("Edge Lines");
        assert_eq!(ids.get(edge_lines + 1).map(String::as_str), Some("body.triangle_edges"), "right under Edge Lines");
        let show = item(&h).expect("a mesh body's menu offers its triangle edges");
        assert_eq!(show.label, "Show Triangle Edges");
        assert_eq!(show.params, Some(json!({ "body": "Mesh", "show": true })));
        run_item(&mut h.app, &show, Pos2::ZERO);
        assert!(h.app.session.doc.triangle_edge_bodies.contains("Mesh"));
        let hide = item(&h).expect("still offered once shown");
        assert_eq!(hide.label, "Hide Triangle Edges");
        assert_eq!(hide.params, Some(json!({ "body": "Mesh", "show": false })));
        run_item(&mut h.app, &hide, Pos2::ZERO);
        assert!(h.app.session.doc.triangle_edge_bodies.is_empty());
        assert!(
            items(&h.app, &Target::Body { name: "Block".into() }).iter().all(|i| i.id != "body.triangle_edges"),
            "a solid's menu has no triangle edges"
        );
    }

    #[test]
    fn viewport_body_isolate_keeps_sibling_bodies_of_occurrence() {
        let (mut h, [occ_a, occ_b, occ_c]) = three_component_assembly();
        let a_bodies = h.app.session.occurrence_bodies(&[occ_a], true).unwrap();
        let b_bodies = h.app.session.occurrence_bodies(&[occ_b], true).unwrap();
        let c_bodies = h.app.session.occurrence_bodies(&[occ_c], true).unwrap();
        assert_eq!(a_bodies.len(), 2);

        h.app.session.selection = vec![Sel::Body { name: a_bodies[0].clone() }];

        // Viewport Isolate promotes occurrence body selection to occurrence isolation so sibling
        // bodies of the same component stay visible.
        let vp_menu = items(&h.app, &Target::Viewport);
        let vp_isolate = vp_menu.iter().find(|i| i.label == "Isolate").cloned().expect("viewport body menu offers Isolate");
        assert_eq!(vp_isolate.id, "ui.isolateOccurrence");
        assert_eq!(vp_isolate.params, Some(json!({ "paths": [[occ_a]] })));

        // Browser body row keeps body-level Isolate behavior.
        let browser_isolate = items(&h.app, &Target::Body { name: a_bodies[0].clone() })
            .into_iter()
            .find(|i| i.label == "Isolate")
            .expect("browser body menu offers Isolate");
        assert_eq!(browser_isolate.id, "ui.isolate");
        assert_eq!(browser_isolate.params, Some(json!({ "bodies": [a_bodies[0]] })));

        run_item(&mut h.app, &vp_isolate, Pos2::ZERO);
        assert!(!h.app.session.occurrence_hidden(&[occ_a]));
        assert!(h.app.session.occurrence_hidden(&[occ_b]) && h.app.session.occurrence_hidden(&[occ_c]));
        assert!(a_bodies.iter().all(|b| h.app.session.body_visible(b)), "sibling body of CompA stays visible");
        assert!(b_bodies.iter().all(|b| !h.app.session.body_visible(b)));
        assert!(!h.app.session.body_visible(&c_bodies[0]));
    }

    #[test]
    fn viewport_mixed_root_body_and_occurrence_visibility_and_isolate_include_both() {
        let (mut h, [occ_a, occ_b, occ_c]) = three_component_assembly();
        for (name, x) in [("RootKeep", 120), ("RootOther", 160)] {
            h.app
                .run(
                    "solid.box",
                    json!({
                        "length": 10,
                        "width": 10,
                        "height": 10,
                        "corner": [x, 0, 0],
                        "operation": "new_body",
                        "body_name": name,
                    }),
                )
                .unwrap();
        }
        let a_bodies = h.app.session.occurrence_bodies(&[occ_a], true).unwrap();
        let b_bodies = h.app.session.occurrence_bodies(&[occ_b], true).unwrap();
        let mut expected_bodies = vec!["RootKeep".to_string()];
        expected_bodies.extend(a_bodies.iter().cloned());

        h.app.session.selection = vec![Sel::Body { name: "RootKeep".into() }, Sel::Occurrence { path: vec![occ_a] }];

        // Show/Hide includes both the root body and the occurrence's bodies.
        let vp_menu = items(&h.app, &Target::Viewport);
        let hide = vp_menu.iter().find(|i| i.label == "Show/Hide").cloned().expect("viewport menu offers Show/Hide");
        assert_eq!(hide.id, "ui.hide");
        assert_eq!(hide.params, Some(json!({ "bodies": expected_bodies })));

        let isolate = vp_menu.iter().find(|i| i.label == "Isolate").cloned().expect("viewport menu offers Isolate");
        assert_eq!(isolate.id, "ui.isolate");
        assert_eq!(isolate.params, Some(json!({ "bodies": expected_bodies })));

        run_item(&mut h.app, &hide, Pos2::ZERO);
        assert!(!h.app.session.body_visible("RootKeep"));
        assert!(a_bodies.iter().all(|b| !h.app.session.body_visible(b)));
        assert!(h.app.session.body_visible("RootOther"));
        assert!(b_bodies.iter().all(|b| h.app.session.body_visible(b)));

        let show = items(&h.app, &Target::Viewport)
            .into_iter()
            .find(|i| i.label == "Show/Hide")
            .expect("viewport menu offers Show/Hide when all selected bodies are hidden");
        assert_eq!(show.id, "ui.show");
        assert_eq!(show.params, Some(json!({ "bodies": expected_bodies })));
        run_item(&mut h.app, &show, Pos2::ZERO);
        assert!(h.app.session.body_visible("RootKeep"));
        assert!(a_bodies.iter().all(|b| h.app.session.body_visible(b)));

        // Isolate keeps the root body and every body of CompA visible while hiding the rest.
        run_item(&mut h.app, &isolate, Pos2::ZERO);
        assert!(h.app.session.body_visible("RootKeep"));
        assert!(a_bodies.iter().all(|b| h.app.session.body_visible(b)));
        assert!(!h.app.session.body_visible("RootOther"));
        assert!(h.app.session.occurrence_hidden(&[occ_b]) && h.app.session.occurrence_hidden(&[occ_c]));
    }
}

#[cfg(test)]
mod workspace_menu_tests {
    use super::*;
    use crate::scenario::{Harness, rect_of};

    #[test]
    fn plugin_workspace_rows_are_drawn_with_the_host_workspace_style() {
        let ctx = crate::fonts::test_context();
        let item = act("ui.workspace.plugin:manufacture/cam", "Machining", "ws_design").with(json!({"workspace":"plugin:manufacture/cam"}));
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            Menu::items(ui, egui::Id::unique("plugin-workspace-test"), std::slice::from_ref(&item), false);
        });
        output.textures_delta.clear();
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Machining")));
        assert!(rect_of("menu:ui.workspace.plugin:manufacture/cam").is_some());
    }

    #[test]
    fn workspace_titles_use_one_shared_label_text_run() {
        let ctx = crate::fonts::test_context();
        let app = SolveApp::new(Default::default(), Default::default());
        let list = items(&app, &Target::Workspace);
        let draw = |just_opened| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                Menu::popup(ui.ctx(), egui::Id::unique("workspace-test"), MenuAnchor::Point(pos2(0.0, 0.0)), &list, just_opened);
            });
            output.textures_delta.clear();
            output
        };
        // The shared popup measures its first frame before painting visible rows.
        draw(true);
        let output = draw(false);
        let titles: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(text) if text.galley.text() == "Design" => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(titles.len(), 1, "workspace titles must never be drawn twice");
        assert_eq!(titles[0].galley.job.sections[0].format.font_id, egui::FontId::proportional(solidcraft_theme::Tokens::get().font_label));
    }

    #[test]
    fn workspace_rows_keep_switching_handles_and_disabled_render_behavior() {
        let mut h = Harness::new();
        // The classic switcher, which this test covers: since #19655 the default lets the focused
        // view choose the workspace (`workspace_follows_view`).
        h.app.preferences.workspace_follows_view = false;
        h.call("ui.resize", json!({"width":1200,"height":1000}));
        h.step(&json!({"click":{"handle":"ribbon:workspace"}})).unwrap();
        let opener = rect_of("ribbon:workspace").unwrap();
        // Design, Drawing (the owner's order), Render: no planned workspaces are listed.
        let rows: Vec<_> = ["design", "drawing", "render"].iter().map(|slug| rect_of(&format!("workspace:menu:{slug}")).unwrap()).collect();
        assert!(rows.windows(2).all(|pair| pair[0].bottom() <= pair[1].top()));
        assert!(rows[0].top() > opener.bottom());
        let menu = Menu::level_rect(&h.ctx, egui::Id::unique("sc_context_menu"), 0).unwrap();
        let width = menu.width() - Menu::frame().total_margin().sum().x;
        assert!(rows.iter().all(|row| (row.width() - width).abs() <= 1.0), "workspace rows use the shared measured menu width");
        // Each workspace is a large row with its description and tabs, not a compact list row.
        let large = crate::ui_kit::ItemDetail::row_height(2);
        assert!(rows.iter().all(|row| (row.height() - large).abs() <= 0.5), "workspace rows are large rows: {rows:?}");
        assert_eq!(items(&h.app, &Target::Workspace).len(), 3, "only the workspaces there are");
        assert!(rect_of("workspace:menu:animation").is_none(), "a planned workspace has no row");
        h.step(&json!({"click":{"handle":"workspace:menu:render"}})).unwrap();
        assert!(crate::render_workspace::active(&h.app));
        h.step(&json!({"click":{"handle":"ribbon:workspace"}})).unwrap();
        h.step(&json!({"click":{"handle":"workspace:menu:design"}})).unwrap();
        assert!(!crate::render_workspace::active(&h.app));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.frames(2);
        h.step(&json!({"click":{"handle":"ribbon:workspace"}})).unwrap();
        assert!(!items(&h.app, &Target::Workspace).iter().find(|i| i.id == "ui.workspace.render").unwrap().enabled);
        h.step(&json!({"click":{"handle":"workspace:menu:render"}})).unwrap();
        assert!(!crate::render_workspace::active(&h.app));
        assert!(h.app.viewport.context_menu.is_some());
    }

    fn layouts_harness() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1100}));
        h.call("ui.panel_fixture", json!({"preset":"docks","remember":true}));
        h.frames(2);
        h
    }

    /// A right-click on the workspace switcher opens the shown workspace's options (its panel
    /// layouts, the ribbon's options, Preferences › Layout); a left click still opens the workspace
    /// menu.
    #[test]
    fn right_click_on_the_switcher_opens_the_workspace_options() {
        let mut h = layouts_harness();
        h.step(&json!({"click":{"handle":"ribbon:workspace"},"button":"right"})).unwrap();
        assert!(h.app.viewport.context_menu.is_some());
        assert_eq!(h.app.menu.target, Target::WorkspaceOptions);
        assert!(rect_of("workspace:menu:design").is_none(), "a right-click is not the workspace menu");
        let list = items(&h.app, &Target::WorkspaceOptions);
        let ids: Vec<_> = list.iter().map(|i| i.id.as_str()).collect();
        for id in [
            "ui.group.workspace_layouts",
            "ui.workspaceSaveLayout",
            "layout.reset",
            "view.ribbon_tabs_only",
            "ui.toolbarCustomize",
            "ui.workspaceLayoutPreferences",
        ] {
            assert!(ids.contains(&id), "{id} missing from {ids:?}");
        }
        let layouts = &list[0].children;
        assert!(!layouts.is_empty() && layouts.iter().all(|i| i.id == "layout.apply" && i.enabled), "{layouts:?}");
        assert_eq!(layouts.iter().filter(|i| i.checked == Some(true)).count(), 1, "the layout in use is ticked");
        assert!(!list.iter().any(|i| i.id == "layout.reset" && i.enabled), "already the default arrangement");
        close(&mut h.app);
        h.step(&json!({"click":{"handle":"ribbon:workspace"}})).unwrap();
        assert_eq!(h.app.menu.target, Target::Workspace, "a left click still switches workspaces");
    }

    /// Save Layout As… opens Preferences › Layout with its save popover, as the Save as tile does;
    /// the saved layout is then offered in the switcher's Panel Layout.
    #[test]
    fn save_layout_as_from_the_switcher_saves_and_lists_the_layout() {
        let mut h = layouts_harness();
        let save = items(&h.app, &Target::WorkspaceOptions).into_iter().find(|i| i.id == "ui.workspaceSaveLayout").unwrap();
        run_item(&mut h.app, &save, Pos2::ZERO);
        h.frames(3);
        assert!(h.app.prefs_window.shell.open);
        assert_eq!(h.app.prefs_window.shell.section, crate::prefs::PAGE_LAYOUT);
        assert!(rect_of("prefs:panel_layout:save_popover").is_some(), "the save popover is open");
        assert!(!h.app.prefs_window.save_layout_requested, "asked for once");
        h.step(&json!({"text":"Bench setup"})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(2);
        assert_eq!(crate::panel_runtime::user_preset_names(&h.app), ["Bench setup"]);
        let list = items(&h.app, &Target::WorkspaceOptions);
        assert!(list[0].children.iter().any(|i| i.label == "Bench setup"), "the saved layout is offered");
        // Saved unchanged, it sits as the default does: the first that matches is ticked, as in Preferences.
        assert_eq!(list[0].children.iter().filter(|i| i.checked == Some(true)).count(), 1);
        // Applying a layout from the menu reports it as Preferences does.
        let other = list[0].children.iter().find(|i| i.label != "Bench setup").unwrap().clone();
        run_item(&mut h.app, &other, Pos2::ZERO);
        let status = h.app.status.clone().unwrap_or_default();
        assert!(!status.2 && status.0.starts_with("Applied"), "{status:?}");
    }

    /// Isocurve Analysis leaves its face-picking tool running. That tool edits nothing, so the
    /// Render row stays enabled; choosing it ends the tool and keeps the curves (#14993). A
    /// modelling operation still holds the workspace switcher.
    #[test]
    fn render_row_opens_while_isocurve_analysis_is_on() {
        let mut h = Harness::new();
        // The classic switcher, which this test covers: since #19655 the default lets the focused
        // view choose the workspace (`workspace_follows_view`).
        h.app.preferences.workspace_follows_view = false;
        h.call("ui.resize", json!({"width":1200,"height":1000}));
        h.app.run("solid.cylinder", json!({"radius": 10, "height": 30})).unwrap();
        h.settle();
        let render_row = |app: &SolveApp| items(app, &Target::Workspace).iter().any(|i| i.id == "ui.workspace.render" && i.enabled);
        h.step(&json!({"start": "inspect.isocurve"})).unwrap();
        h.step(&json!({"click": {"world": [10, 0, 15]}})).unwrap();
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("inspect.isocurve"));
        assert_eq!(h.app.session.isocurves.len(), 1, "{:?}", h.app.status);
        assert!(render_row(&h.app), "a look-only Inspect tool does not lock Render");
        h.step(&json!({"click":{"handle":"ribbon:workspace"}})).unwrap();
        h.step(&json!({"click":{"handle":"workspace:menu:render"}})).unwrap();
        assert!(crate::render_workspace::active(&h.app), "{:?}", h.app.status);
        assert!(h.app.tool.is_none(), "the picking tool ended");
        assert_eq!(h.app.session.isocurves.len(), 1, "the curves stay on");
        crate::render_workspace::enter(&mut h.app, false).unwrap();
        h.step(&json!({"start": "solid.fillet"})).unwrap();
        assert!(h.app.tool.is_some() || h.app.dialog.is_some());
        assert!(!render_row(&h.app), "a modelling operation still locks Render");
        assert!(crate::render_workspace::enter(&mut h.app, true).is_err());
    }

    /// #6455: the navigator's menu offers Set as with Front and Top.
    #[test]
    fn the_navigator_menu_offers_set_as_front_and_top() {
        let mut h = crate::scenario::Harness::new();
        h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 20, "width": 10, "height": 5}}));
        let rows = items(&h.app, &Target::ViewGizmo);
        let set_as = rows.iter().find(|i| i.label == "Set as").expect("a Set as row");
        let faces: Vec<_> = set_as.children.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(faces, ["Front", "Top"]);
        // Looking straight at a face Set as is on; midway between two faces (Home is one) it is off.
        let mut face = h.app.cam;
        face.set_view(solidcraft_viewport::StandardView::Front);
        h.app.cam = face;
        let rows = items(&h.app, &Target::ViewGizmo);
        let set_as = rows.iter().find(|i| i.label == "Set as").expect("a Set as row");
        assert!(set_as.children.iter().all(|c| c.enabled), "on at a face");
        h.app.cam = solidcraft_viewport::Camera::default();
        let rows = items(&h.app, &Target::ViewGizmo);
        let set_as = rows.iter().find(|i| i.label == "Set as").expect("a Set as row");
        assert!(set_as.children.iter().all(|c| !c.enabled), "off midway between faces");
    }

    #[test]
    fn body_menu_shows_repair_part_when_import_warns_needs_repair() {
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-repair-menu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block.step");
        std::fs::write(&path, include_str!("../../../tests/step-regressions/block_edge_off_its_face.step")).unwrap();

        let mut h = Harness::new();
        h.app.home.open = false;
        let imported = h.app.run("file.insert_step", json!({"path": path.to_string_lossy()})).unwrap();
        let id = imported["feature"].as_u64().unwrap();
        h.app.session.model.result(id).and_then(|r| r.import_report.clone()).expect("import report").settled().expect("check finishes");
        h.app.session.model.settle_import_checks();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Clean", "operation": "new"})).unwrap();
        h.frames(2);

        let st = h.app.session.model.state();
        let bloco = st.body("Bloco").expect("imported body");
        assert!(bloco.body.smlib_refused().is_none());
        assert!(crate::browser_defects::body_tip(&h.app.session.model, bloco).is_some());
        assert!(crate::refused_part::needs_repair(&h.app.session.model, bloco));
        assert_eq!(crate::refused_part::needs_repair_among(&h.app.session.model, &st, ["Bloco"]), Some("Bloco".to_string()));
        assert_eq!(crate::refused_part::needs_repair_among(&h.app.session.model, &st, ["Clean"]), None);
        // When placement fails (`session_world` returns an empty state), root bodies still fall back to `model.state()`.
        assert_eq!(
            crate::refused_part::needs_repair_among(&h.app.session.model, &solidcraft_engine::doc::ModelState::default(), ["Bloco"]),
            Some("Bloco".to_string())
        );

        for in_browser in [true, false] {
            let bloco_menu = body_items(&h.app, &["Bloco".to_string()], in_browser);
            let repair = bloco_menu.iter().find(|i| i.id == crate::refused_part::REPAIR).expect("Repair Part in menu");
            assert_eq!(repair.label, "Repair Part");
            let clean_menu = body_items(&h.app, &["Clean".to_string()], in_browser);
            assert!(clean_menu.iter().all(|i| i.id != crate::refused_part::REPAIR), "clean box should not offer Repair Part");
        }

        // A second placement of a needs-repair body exists only in the placed world state.
        h.app.run("component.from_bodies", json!({"bodies": ["Bloco"]})).unwrap();
        let comp = h.app.session.doc.components.last().unwrap().id;
        h.app.run("occurrence.copy", json!({"component": comp, "translate": [20, 0, 0]})).unwrap();
        let model_st = h.app.session.model.state();
        let world = crate::open_meshing::session_world(&h.app.session);
        let placed = world
            .bodies
            .iter()
            .find(|b| b.name.starts_with("Bloco ("))
            .map(|b| b.name.as_str())
            .expect("second placement of imported body in world state");
        assert_eq!(crate::refused_part::needs_repair_among(&h.app.session.model, &model_st, [placed]), None);
        assert_eq!(crate::refused_part::needs_repair_among(&h.app.session.model, &world, [placed]), Some(placed.to_string()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Set as from a camera still in another frame than the design's (a named view saved before
    /// the design had one, applied, until the next frame follows it): the menu sends the view in the
    /// design's frame, so the face set is the one on screen, and the item judges the same view.
    #[test]
    fn set_as_from_a_camera_in_another_frame_sets_the_face_on_screen() {
        use cad_values::Vec3;
        use solidcraft_viewport::{Camera, StandardView};
        let mut h = crate::scenario::Harness::new();
        h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 20, "width": 10, "height": 5}}));
        let mut right = Camera::default();
        right.set_view(StandardView::Right);
        right.pitch = 0.2;
        h.call("engine.execute", json!({"command": "view.frame", "params": {"set": "front", "camera": right}}));
        let frame = h.app.session.doc.view_frame;
        assert!(frame.is_some());
        // Looking from +Y about the up axis, no design frame: the Back view there.
        let mut back = Camera::default();
        back.set_view(StandardView::Back);
        h.app.cam = back;
        assert!(h.app.cam.back().dist(Vec3::Y) < 1e-9 && h.app.cam.frame.is_none());
        let rows = items(&h.app, &Target::ViewGizmo);
        let set_as = rows.iter().find(|i| i.label == "Set as").expect("a Set as row");
        let front = set_as.children.iter().find(|c| c.label == "Front").expect("a Front row");
        assert!(front.enabled);
        let params = front.params.clone().expect("the row's parameters");
        assert_eq!(params["camera"]["frame"], serde_json::to_value(frame).unwrap(), "{params}");
        let r = h.app.run("view.frame", params).expect("Set as Front");
        assert_eq!(r["front"], json!([0.0, 1.0, 0.0]), "the face on screen becomes FRONT: {r}");
    }

    /// #26227: selecting a circle or arc with exactly one radial dimension offers Toggle Radius /
    /// Diameter in its context menu and via shortcut/command search; 0 or 2+ radial dimensions
    /// never guess.
    #[test]
    fn selected_circle_or_arc_toggles_unique_radial_dimension() {
        use solidcraft_engine::sketch::ConstraintKind;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        let sid = h.app.session.active_sketch.unwrap();
        let c = h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap()["curves"][0].as_str().unwrap().to_owned();
        let a = h.app.run("sketch.arc.center_point", json!({"center": [40, 0], "start": [50, 0], "end": [40, 10]})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();

        let dim_for = |h: &crate::scenario::Harness, param: &str| {
            crate::open_meshing::session_world(&h.app.session)
                .sketch(sid)
                .unwrap()
                .sketch
                .constraints
                .iter()
                .find(|k| k.param.as_deref() == Some(param))
                .unwrap()
                .clone()
        };

        // 0 radial dimensions on circle: menu omits toggle and shortcut asks to select a dimension.
        h.app.session.selection = vec![Sel::SketchCurve { id: c.clone(), sketch: None }];
        assert!(!items(&h.app, &Target::Viewport).iter().any(|i| i.id == "sketch.toggle_diameter"));
        h.app.start("sketch.toggle_diameter");
        assert!(h.app.status.is_some());

        // 1 radial dimension on circle: both menu and shortcut toggle Diameter <-> Radius.
        let pc = h.app.run("sketch.dimension", json!({"entities": [c.clone()]})).unwrap()["param"].as_str().unwrap().to_owned();
        assert!(matches!(dim_for(&h, &pc).kind, ConstraintKind::Diameter { .. }));
        h.app.session.selection = vec![Sel::SketchCurve { id: c.clone(), sketch: None }];
        let item = items(&h.app, &Target::Viewport)
            .into_iter()
            .find(|i| i.id == "sketch.toggle_diameter")
            .expect("circle with 1 radial dimension offers Toggle Radius / Diameter");
        run_item(&mut h.app, &item, egui::pos2(0.0, 0.0));
        assert!(matches!(dim_for(&h, &pc).kind, ConstraintKind::Radius { .. }));
        h.app.start("sketch.toggle_diameter");
        assert!(matches!(dim_for(&h, &pc).kind, ConstraintKind::Diameter { .. }));

        // So does a curvature-continuous round, by its curve and by its dimension.
        let corner = h.app.run("sketch.line", json!({"points": [[100, 0], [140, 0], [140, 40]]})).unwrap()["curves"].clone();
        let fillet = json!({"a": corner[0], "b": corner[1], "radius": 5, "type": "curvature"});
        let round = h.app.run("sketch.fillet", fillet).unwrap();
        let pr = round["param"].as_str().unwrap().to_owned();
        assert!(matches!(dim_for(&h, &pr).kind, ConstraintKind::Radius { .. }));
        let by_curve = Sel::SketchCurve { id: round["curves"][0].as_str().unwrap().to_owned(), sketch: None };
        let by_dimension = Sel::SketchConstraint { id: dim_for(&h, &pr).id };
        for (selected, diameter) in [(by_curve, true), (by_dimension, false)] {
            h.app.session.selection = vec![selected];
            let offered = items(&h.app, &Target::Viewport).into_iter().find(|i| i.id == "sketch.toggle_diameter").expect("a round offers it too");
            run_item(&mut h.app, &offered, egui::pos2(0.0, 0.0));
            assert_eq!(matches!(dim_for(&h, &pr).kind, ConstraintKind::Diameter { .. }), diameter);
        }

        // 1 radial dimension on arc: shortcut and menu toggle Radius <-> Diameter.
        let pa = h.app.run("sketch.dimension", json!({"entities": [a.clone()]})).unwrap()["param"].as_str().unwrap().to_owned();
        assert!(matches!(dim_for(&h, &pa).kind, ConstraintKind::Radius { .. }));
        h.app.session.selection = vec![Sel::SketchCurve { id: a.clone(), sketch: None }];
        assert!(items(&h.app, &Target::Viewport).iter().any(|i| i.id == "sketch.toggle_diameter"));
        h.app.start("sketch.toggle_diameter");
        assert!(matches!(dim_for(&h, &pa).kind, ConstraintKind::Diameter { .. }));

        // 2 radial dimensions on the same circle: ambiguous, so never toggle or offer in menu.
        let _pc2 = h.app.run("sketch.dimension", json!({"entities": [c.clone()], "type": "radius", "driven": true})).unwrap();
        h.app.session.selection = vec![Sel::SketchCurve { id: c, sketch: None }];
        assert!(!items(&h.app, &Target::Viewport).iter().any(|i| i.id == "sketch.toggle_diameter"));
        h.app.start("sketch.toggle_diameter");
        assert!(matches!(dim_for(&h, &pc).kind, ConstraintKind::Diameter { .. }));
    }

    #[test]
    fn body_menu_keeps_repair_part_after_partial_repair_and_clears_when_fully_repaired() {
        let step = include_str!("../../../tests/step-regressions/block_edge_off_its_face.step")
            .replace("LENGTH_MEASURE(1.E-6)", "LENGTH_MEASURE(1.E-5)")
            .replace(
                "#200=CARTESIAN_POINT('',(0.00000000000000000E0,0.00000000000000000E0,0.00000000000000000E0));",
                "#200=CARTESIAN_POINT('',(4.00000000000000019E-4,0.00000000000000000E0,0.00000000000000000E0));",
            )
            .replace(
                "#206=CARTESIAN_POINT('',(2.00000000000000000E1,3.00000000000000000E1,1.00000000000000000E1));",
                "#206=CARTESIAN_POINT('',(2.00000000000000000E1,3.00000000000000000E1,1.00080000000000000E1));",
            )
            .replace("2.00000000000000004E-3", "0.00000000000000000E0")
            .replace("#320=EDGE_CURVE('',#220,#228,#300,.T.);", "#320=EDGE_CURVE('',#220,#221,#300,.T.);")
            .replace("#403=ORIENTED_EDGE('',#332,.F.);", "")
            .replace(",#403,", ",")
            .replace("#403=ORIENTED_EDGE('',*,*,#332,.F.);", "")
            .replace("#441=ORIENTED_EDGE('',*,*,#332,.T.);", "")
            .replace(",#441,", ",");
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-partial-repair-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("block_two_gaps.step");
        std::fs::write(&path, step).unwrap();

        let mut h = Harness::new();
        h.app.home.open = false;
        let imported = h.app.run("file.insert_step", json!({"path": path.to_string_lossy()})).unwrap();
        let id = imported["feature"].as_u64().unwrap();
        h.app.session.model.result(id).and_then(|r| r.import_report.clone()).expect("import report").settled().expect("check finishes");
        h.app.session.model.settle_import_checks();

        h.app.run("body.repair", json!({"body": "Bloco", "gap": "0.002 mm"})).unwrap();
        h.frames(2);
        let st = h.app.session.model.state();
        let bloco = st.body("Bloco").expect("partially repaired body");
        assert!(crate::browser_defects::body_tip(&h.app.session.model, bloco).is_some());
        assert!(crate::refused_part::needs_repair(&h.app.session.model, bloco));
        for in_browser in [true, false] {
            let menu = body_items(&h.app, &["Bloco".to_string()], in_browser);
            assert!(menu.iter().any(|i| i.id == crate::refused_part::REPAIR), "partial repair should still offer Repair Part");
        }

        h.app.run("body.repair", json!({"body": "Bloco", "gap": "0.2 mm"})).unwrap();
        h.frames(2);
        let st = h.app.session.model.state();
        let bloco = st.body("Bloco").expect("fully repaired body");
        assert!(crate::browser_defects::body_tip(&h.app.session.model, bloco).is_none());
        assert!(!crate::refused_part::needs_repair(&h.app.session.model, bloco));
        for in_browser in [true, false] {
            let menu = body_items(&h.app, &["Bloco".to_string()], in_browser);
            assert!(menu.iter().all(|i| i.id != crate::refused_part::REPAIR), "fully repaired body should not offer Repair Part");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #31156: the top row's Export… names no bodies, so a STEP keeps the assembly; a
    /// component's names its own.
    #[test]
    fn the_top_rows_export_names_no_bodies() {
        fn params(items: &[Item]) -> Option<Value> {
            items.iter().find_map(|i| if i.id == "ui.export" { i.params.clone() } else { params(&i.children) })
        }
        let mut h = crate::scenario::Harness::new();
        let part = h.app.run("component.create", json!({"name": "Part"})).unwrap()["component"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.frames(2);
        assert_eq!(params(&component_items(&h.app, 0, None)).unwrap()["bodies"], json!([]));
        assert_eq!(params(&component_items(&h.app, part, None)).unwrap()["bodies"].as_array().map(Vec::len), Some(1));
    }
}
