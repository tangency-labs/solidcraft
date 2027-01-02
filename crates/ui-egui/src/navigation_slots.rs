//! SolidCraft's navigation bar slots: what each slot shows, says and runs, and the bar a new
//! preferences file starts with. The bar component (`navigation_bar`) reads this catalogue once
//! [`install`] has run.
use crate::navigation_bar::{Catalogue, Slot};
use crate::ui_kit::NavigationKind;
use solidcraft_engine::PickMode;
use solidcraft_engine::schema::drag_scope::DragScope;

macro_rules! slot {
    ($id:literal, $kind:ident, $icon:literal, $command:expr) => {
        slot!($id, $kind, $icon, $command, orbit: false, pick: false)
    };
    ($id:literal, $kind:ident, $icon:literal, $command:expr, orbit: $orbit:literal, pick: $pick:literal) => {
        slot!($id, $kind, $icon, $command, orbit: $orbit, pick: $pick, icons: &[])
    };
    ($id:literal, $kind:ident, $icon:literal, $command:expr, orbit: $orbit:literal, pick: $pick:literal, icons: $icons:expr) => {
        Slot {
            id: $id,
            kind: NavigationKind::$kind,
            icon: $icon,
            label: concat!("navbar.", $id),
            description: concat!("navbar.description.", $id),
            command: $command,
            needs_orbit: $orbit,
            needs_pick: $pick,
            value_icons: $icons,
        }
    };
}

/// The engine's style ids in index order (`ui.visual_style` 0..5), with the menu label.
/// The legacy labels and the new message ids both resolve through `tr_label`.
pub(crate) const VISUAL_STYLES: [(&str, &str); 6] = [
    ("shaded_with_edges", "Shaded with edges"),
    ("shaded", "Shaded"),
    ("wireframe", "Wireframe"),
    ("shaded_with_hidden_edges", "Shaded with hidden edges"),
    ("shaded_with_sharp_edges", "navbar.style.shaded_with_sharp_edges"),
    ("shaded_with_faint_tangents", "navbar.style.shaded_with_faint_tangents"),
];

/// The navigation and ribbon menus share the same six saved styles. Showing hidden
/// edges and changing the tangent stroke are alternatives, not independent layers.
pub(crate) struct StyleChoice {
    pub key: &'static str,
    pub label: &'static str,
    pub style: &'static str,
    pub icon: &'static str,
    pub checked: bool,
}

pub(crate) struct StyleMenu {
    pub modes: [StyleChoice; 3],
    pub edges: Option<(StyleChoice, [StyleChoice; 3])>,
}

pub(crate) fn style_menu(current: u8) -> StyleMenu {
    use solidcraft_engine::schema::view_navigation::VisualStyle::*;
    let edged = ![Shaded.index(), Wireframe.index()].contains(&current);
    let hidden = current == ShadedWithHiddenEdges.index();
    let row = |key, label, style: solidcraft_engine::schema::view_navigation::VisualStyle, checked| StyleChoice {
        key,
        label,
        style: VISUAL_STYLES[usize::from(style.index())].0,
        icon: visual_style_icon(style.index()),
        checked,
    };
    let modes = [
        row("shaded", "navbar.style.shaded", Shaded, current == Shaded.index()),
        row("shaded_with_edges", "navbar.style.shaded_with_edges", ShadedWithEdges, edged),
        row("wireframe", "navbar.style.wireframe", Wireframe, current == Wireframe.index()),
    ];
    let edges = edged.then(|| {
        let mut toggle = row("shaded_with_hidden_edges", "navbar.style.show_hidden", ShadedWithHiddenEdges, hidden);
        if hidden {
            toggle.style = VISUAL_STYLES[usize::from(ShadedWithEdges.index())].0;
        }
        let visible = row("tangents_visible", "navbar.style.tangents_visible", ShadedWithEdges, current == ShadedWithEdges.index() || hidden);
        let tangents = [
            StyleChoice { icon: "style_visible_tangents", ..visible },
            row("shaded_with_faint_tangents", "navbar.style.tangents_faint", ShadedWithFaintTangents, current == ShadedWithFaintTangents.index()),
            row("shaded_with_sharp_edges", "navbar.style.tangents_hidden", ShadedWithSharpEdges, current == ShadedWithSharpEdges.index()),
        ];
        (toggle, tangents)
    });
    StyleMenu { modes, edges }
}

/// The icon of the chosen row of `choices`, for the row that opens them.
pub(crate) fn chosen_icon(choices: &[StyleChoice]) -> &'static str {
    choices.iter().find(|choice| choice.checked).map_or("", |choice| choice.icon)
}

/// Each visual style's icon, in [`VISUAL_STYLES`] order.
const VISUAL_STYLE_ICONS: [&str; VISUAL_STYLES.len()] =
    ["style_shaded_edges", "style_shaded", "style_wireframe", "style_hidden_edges", "style_sharp_edges", "style_faint_tangents"];

/// The translated labels and icons of the Visual style dropdown.
pub(crate) fn visual_style_options() -> [(&'static str, &'static str); VISUAL_STYLES.len()] {
    std::array::from_fn(|i| (solidcraft_ui_text::tr_label(VISUAL_STYLES[i].1), VISUAL_STYLE_ICONS[i]))
}

/// The icon of visual style `style`; the first style's for an unknown one.
pub(crate) fn visual_style_icon(style: u8) -> &'static str {
    let [first, ..] = VISUAL_STYLE_ICONS;
    VISUAL_STYLE_ICONS.get(usize::from(style)).copied().unwrap_or(first)
}

/// Each selection mode's icon, in [`PickMode::ALL`] order (the selection-mode menu's).
pub(crate) const SELECTION_MODE_ICONS: [&str; 6] =
    ["select_faces_edges", "select_bodies", "select_features", "select_parts", "select_components", "select_sketch"];

/// Each drag scope's icon on the Navigation Bar, in [`DragScope::ALL`] order: a flat robot arm
/// with the parts that move filled (`crate::drag_scope::bar_icon`). The ribbon has its own.
pub(crate) const DRAG_SCOPE_ICONS: [&str; 5] = ["drag_assembly", "drag_subassembly", "drag_joint", "drag_active", "drag_none"];

/// The selection modes with their icons, in the menu's order.
pub(crate) fn selection_mode_icons() -> impl Iterator<Item = (PickMode, &'static str)> {
    PickMode::ALL.into_iter().zip(SELECTION_MODE_ICONS)
}

/// The value a menu slot shows its icon by ([`Slot::current_icon`]): the visual style, the
/// selection mode's place in [`PickMode::ALL`], or the drag scope's in [`DragScope::ALL`]; 0 for a
/// slot that holds no value.
pub(crate) fn value(ui: &crate::UiState, slot: &Slot) -> u8 {
    match slot.id {
        "visual_style" => ui.visual_style,
        "selection_mode" => PickMode::ALL.iter().position(|mode| *mode == ui.pick_mode).and_then(|i| u8::try_from(i).ok()).unwrap_or(0),
        DRAG_SCOPE => DragScope::ALL.iter().position(|scope| *scope == ui.drag_scope).and_then(|i| u8::try_from(i).ok()).unwrap_or(0),
        _ => 0,
    }
}

/// The drag scope slot: what a left drag on a part moves (`crate::drag_scope`).
pub(crate) const DRAG_SCOPE: &str = "drag_scope";

/// The zoom slot's command: the drag-zoom tool, which a key held down also starts.
pub(crate) const ZOOM_TOOL: &str = "view.tool.zoom";

/// The slots, in the order the customiser lists them. Orbiting slots leave flat canvases;
/// looking at a face, the selection mode and the visual style also need something to pick.
pub(crate) const CATALOGUE: &[Slot] = &[
    slot!("orbit", Tool, "orbit", Some("view.tool"), orbit: true, pick: false),
    slot!("pan", Tool, "pan", Some("view.tool")),
    slot!("zoom", Tool, "zoom", Some(ZOOM_TOOL)),
    Slot {
        id: "sheet_zoom",
        kind: NavigationKind::Menu,
        icon: "zoom",
        label: "ui.sheet_page.zoom",
        description: "navbar.description.sheet_zoom",
        command: None,
        needs_orbit: false,
        needs_pick: false,
        value_icons: &[],
    },
    slot!("spin", Toggle, "spin", Some("view.spin"), orbit: true, pick: false),
    slot!("fit", Action, "fit", Some("view.fit")),
    slot!("look_at", Action, "lookat", Some("view.normal_to"), orbit: true, pick: true),
    slot!("home", Action, "home", Some("view.home")),
    // The standard views and the design's saved ones (#42875). Never on a new bar.
    slot!("views", Menu, "views", Some("view.apply"), orbit: true, pick: false),
    // On a drawing sheet the bar view places this beside Home. Icon only. One click switches
    // paper width and true-size width. Hidden off a sheet.
    slot!("line_width", Toggle, "line", None),
    slot!("selection_mode", Menu, "select_faces_edges", Some("select.mode"), orbit: false, pick: true, icons: &SELECTION_MODE_ICONS),
    slot!("drag_scope", Menu, "drag_assembly", Some("assembly.drag_scope"), orbit: false, pick: true, icons: &DRAG_SCOPE_ICONS),
    slot!("visual_style", Menu, "style_shaded_edges", Some("view.visual_style"), orbit: true, pick: true, icons: &VISUAL_STYLE_ICONS),
    slot!("projection", Toggle, "perspective", None, orbit: true, pick: false),
    slot!("display", Menu, "display", None),
    slot!("grid", Toggle, "grid", Some("view.grid")),
    slot!("ground_shadow", Toggle, "ground_shadow", Some("view.ground_shadow")),
    slot!("ambient_occlusion", Toggle, "ambient_occlusion", Some("view.ambient_occlusion")),
    // Isolates the selection; on while an Isolate is in effect, when a click brings the rest back
    // (#8120). Never on a new bar; the bar view runs it.
    slot!("isolate", Toggle, "isolate", None, orbit: true, pick: true),
    slot!("separator", Separator, "", None),
];

/// SolidCraft's bar: its slots, the bar a new preferences file holds, the menus that show their
/// value until the user chooses (the render mode once it is a slot, and the sheet zoom), the View
/// menu, which only ever shows its icon, and Isolate, which stands out while the rest of the model
/// is hidden. The selection mode is a small icon like its neighbours; its tooltip names the mode,
/// and Preferences can still show the name beside it.
static HOST: Catalogue = Catalogue {
    slots: CATALOGUE,
    default_bar: &["orbit", "pan", "zoom", "separator", "fit", "look_at", "home", "separator", "selection_mode", "visual_style", "display"],
    value_menus: &["render_mode", "sheet_zoom"],
    icon_menus: &["display"],
    strong: &["isolate"],
};

/// Add the selection menu only to the stock layout shipped before it existed.
pub(super) fn upgrade_legacy_bar(bar: &mut crate::navigation_bar::NavigationBar) {
    const OLD_BAR: &[&str] = &["orbit", "pan", "zoom", "separator", "fit", "look_at", "home", "separator", "visual_style", "display"];
    if bar.slots == OLD_BAR {
        bar.slots.insert(8, "selection_mode".to_owned());
    }
}

/// Installs SolidCraft's catalogue, once per process, before preferences are read or the first
/// frame; later calls find it installed.
pub fn install() {
    crate::navigation_bar::install_catalogue(&HOST);
}
