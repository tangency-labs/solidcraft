//! Identification Color in the menus of bodies, features and components
//! (`appearance.identification_color`): the short palette that applies at once, and More Colors's
//! card asking for any other. One menu acts on everything selected, whatever the kinds.

use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::component_color::{PALETTE, Tint};

use crate::SolveApp;
use crate::context_menu::{act, cmd};
use crate::ui_kit::{self, Item};

const COMMAND: &str = "appearance.identification_color";
/// The names a menu's tooltip and the card spell out; the rest are counted.
const NAMED: usize = 4;

/// What a colour is for. Bodies are named as the view names them, one placement of each part.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Targets {
    bodies: Vec<String>,
    features: Vec<u64>,
    components: Vec<u64>,
}

/// More Colors, waiting for its answer.
#[derive(Clone, Debug)]
pub(crate) struct Prompt {
    session: u64,
    params: Value,
    names: String,
    pub(crate) color: [u8; 3],
}

impl Targets {
    pub(crate) fn feature(id: u64) -> Targets {
        Targets { features: vec![id], ..Default::default() }
    }

    pub(crate) fn component(id: u64) -> Targets {
        Targets { components: vec![id], ..Default::default() }
    }

    /// `bodies` by name, a part's placements counted once: they share its colour.
    pub(crate) fn bodies(app: &SolveApp, bodies: &[String]) -> Targets {
        let world = crate::open_meshing::session_world(&app.session);
        let shown = world.bodies_by_name();
        let mut seen = std::collections::HashSet::new();
        let once = |name: &&String| shown.get(name.as_str()).is_some_and(|body| seen.insert(body.definition_name()));
        Targets { bodies: bodies.iter().filter(once).cloned().collect(), ..Default::default() }
    }

    /// Everything selected that can have a colour. `faces` lets a picked face or edge stand for
    /// its body, as a right-click in the view does.
    pub(crate) fn selected(app: &SolveApp, faces: bool) -> Targets {
        let doc = &app.session.doc;
        // Select All names no body in a large design: it stands for every shown one.
        let touched = faces && !app.session.all_bodies_selected();
        let bodies = if touched { crate::context_menu::touched_bodies(app) } else { crate::context_menu::sel_bodies(app) };
        let mut targets = Targets::bodies(app, &bodies);
        targets.features = crate::timeline::selected_feature_ids(app)
            .into_iter()
            .filter(|id| doc.feature(*id).is_some_and(|f| f.kind.can_supply_bodies()))
            .collect();
        let placed = app.session.selection.iter().filter_map(|s| match s {
            Sel::Occurrence { path } => app.session.occurrence_placement(path).ok().map(|placement| placement.component),
            _ => None,
        });
        for id in placed.chain(crate::browser::selected_components(app)) {
            if !targets.components.contains(&id) {
                targets.components.push(id);
            }
        }
        targets
    }

    fn count(&self) -> usize {
        self.bodies.len() + self.features.len() + self.components.len()
    }

    /// The command's targets: a single one by its own key, several as lists.
    fn params(&self) -> Value {
        match (self.bodies.as_slice(), self.features.as_slice(), self.components.as_slice()) {
            ([body], [], []) => return json!({ "body": body }),
            ([], [feature], []) => return json!({ "feature": feature }),
            ([], [], [component]) => return json!({ "component": component }),
            _ => {}
        }
        let mut p = json!({});
        if !self.bodies.is_empty() {
            p["bodies"] = json!(self.bodies);
        }
        if !self.features.is_empty() {
            p["features"] = json!(self.features);
        }
        if !self.components.is_empty() {
            p["components"] = json!(self.components);
        }
        p
    }

    /// Each target's own colour, `None` for one without.
    fn tints(&self, app: &SolveApp) -> Vec<Option<Tint>> {
        let doc = &app.session.doc;
        let world = crate::open_meshing::session_world(&app.session);
        let shown = world.bodies_by_name();
        let body = |name: &String| shown.get(name.as_str()).and_then(|body| doc.identification_body(body.definition_name()));
        let bodies = self.bodies.iter().map(body);
        let features = self.features.iter().map(|id| doc.identification_feature(*id));
        bodies.chain(features).chain(self.components.iter().map(|id| doc.identification_component(*id))).collect()
    }

    /// The targets by name, the first few of many.
    fn names(&self, app: &SolveApp) -> String {
        let doc = &app.session.doc;
        let features = self.features.iter().filter_map(|id| doc.feature(*id)).map(|f| crate::i18n::tr_name(&f.name).to_string());
        let components = self.components.iter().map(|id| match doc.components.iter().find(|c| c.id == *id) {
            Some(c) => c.name.clone(),
            None => solidcraft_ui_text::tr_label("Design").to_string(),
        });
        let names = self.bodies.iter().cloned().chain(features).chain(components).take(NAMED).collect::<Vec<_>>().join(", ");
        match self.count().saturating_sub(NAMED) {
            0 => names,
            more => tr!(app, "ui.identification_color.names_more", names = &names, count = &more.to_string()).to_string(),
        }
    }
}

/// The menu for `targets`; `None` where there is nothing to colour, and in Render, which never
/// shows these colours.
pub(crate) fn item(app: &SolveApp, targets: &Targets) -> Option<Item> {
    let count = targets.count();
    if count == 0 || crate::render_workspace::active(app) {
        return None;
    }
    let label = match count {
        1 => tr!(app, "cmd.appearance.identification_color").to_string(),
        n => tr!(app, "ui.identification_color.many", count = &n.to_string()).to_string(),
    };
    Some(menu(app, targets, &label))
}

/// The menu for the bodies of picked faces, which says that it colours the whole bodies.
pub(crate) fn body_of_face_item(app: &SolveApp, targets: &Targets) -> Option<Item> {
    let mut item = item(app, targets)?;
    if targets.count() == targets.bodies.len() {
        item.label = match targets.bodies.len() {
            1 => tr!(app, "ui.identification_color.body").to_string(),
            n => tr!(app, "ui.identification_color.bodies", count = &n.to_string()).to_string(),
        };
    }
    Some(item)
}

/// A short set of swatches for Component Colors. Keep a custom value or a previous theme's
/// body color in the list too, so the selected color always has a check mark.
fn menu(app: &SolveApp, targets: &Targets, label: &str) -> Item {
    let target = targets.params();
    let tints = targets.tints(app);
    let first = tints.first().copied().flatten();
    let mixed = tints.iter().any(|t| t.map(|t| t.color) != first.map(|t| t.color));
    // The colour all of them have. Different ones are never shown as if they were the first.
    let own = first.filter(|_| !mixed).map(|t| t.color);
    let uniform = tints.iter().all(|t| t.is_some_and(|t| t.uniform));
    let mut menu = cmd(app, COMMAND, label);
    menu.swatch = own;
    let hint = tr!(app, "ui.identification_color.hint");
    menu.tip = Some(format!("{}\n{hint}", targets.names(app)));
    if mixed {
        menu.children.push(Item::heading(tr!(app, "ui.identification_color.mixed")));
    }
    let [r, g, b, _] = solidcraft_theme::Tokens::view().body.to_array();
    // Stock gray, then red, green, blue, cyan, magenta, yellow and orange.
    let mut colors = vec![[r, g, b], PALETTE[11], PALETTE[7], PALETTE[9], PALETTE[8], PALETTE[10], PALETTE[6], PALETTE[0]];
    if let Some(color) = own.filter(|c| !colors.contains(c)) {
        colors.push(color);
    }
    let mut params = target.clone();
    if uniform {
        params["uniform"] = json!(true);
    }
    for color @ [r, g, b] in colors {
        let mut params = params.clone();
        params["color"] = json!(color);
        let mut item = cmd(app, COMMAND, &format!("#{r:02X}{g:02X}{b:02X}")).key("").with(params).checked(own == Some(color));
        item.swatch = Some(color);
        item.radio = true;
        menu.children.push(item);
    }
    params["color"] = json!(own.unwrap_or(PALETTE[11]));
    let mut more = act("ui.identificationColor", tr!(app, "ui.identification_color.more"), "appearance").with(params);
    more.tip = Some(tr!(app, "ui.identification_color.more_hint").to_string());
    menu.children.push(more);
    menu.children.push(Item::sep());
    if targets.features.is_empty() {
        let mut params = target.clone();
        params["color"] = json!(own);
        params["uniform"] = json!(!uniform);
        let mut toggle = cmd(app, COMMAND, tr!(app, "ui.identification_color.uniform")).key("").with(params).checked(uniform).on(own.is_some());
        toggle.tip = Some(tr!(app, "ui.identification_color.uniform_hint").to_string());
        menu.children.push(toggle);
    }
    menu.children.push(cmd(app, COMMAND, tr!(app, "ui.sketch_clear_color")).key("").with(target).on(tints.iter().any(Option::is_some)));
    menu
}

/// More Colors: the card with the colour picker, starting at `params`' colour.
pub(crate) fn ask(app: &mut SolveApp, params: &Value) {
    if crate::render_workspace::active(app) {
        return;
    }
    fn list<T: serde::de::DeserializeOwned>(p: &Value, one: &str, many: &str) -> Vec<T> {
        let read = |key: &str| p.get(key).cloned();
        let single = read(one).and_then(|v| serde_json::from_value(v).ok()).into_iter();
        single.chain(read(many).and_then(|v| serde_json::from_value::<Vec<T>>(v).ok()).unwrap_or_default()).collect()
    }
    let targets = Targets {
        bodies: list(params, "body", "bodies"),
        features: list(params, "feature", "features"),
        components: list(params, "component", "components"),
    };
    if targets.count() == 0 {
        return;
    }
    let color = params.get("color").and_then(|c| serde_json::from_value(c.clone()).ok()).unwrap_or(PALETTE[11]);
    app.menu.identification = Some(Prompt { session: app.session.uid, names: targets.names(app), params: params.clone(), color });
}

/// Whether the card is open: the keyboard is its.
pub(crate) fn asking(app: &SolveApp) -> bool {
    app.menu.identification.is_some()
}

/// Draw the card. The design changes only on OK.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut prompt) = app.menu.identification.take().filter(|p| p.session == app.session.uid) else { return };
    if crate::render_workspace::active(app) || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        return;
    }
    let title = tr!(app, "cmd.appearance.identification_color");
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_identification_color"), "colored_components", title)
        .actions("OK", "Cancel", None)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &prompt.names, ui_kit::Text::Report("identification_color_targets", false));
            ui_kit::color_popover(ui, &mut prompt.color);
        });
    if closed || action == ui_kit::Action::Cancel {
        return;
    }
    if action != ui_kit::Action::Ok {
        app.menu.identification = Some(prompt);
        return;
    }
    let mut params = prompt.params;
    params["color"] = json!(prompt.color);
    if let Err(error) = app.run(COMMAND, params) {
        app.set_status(crate::friendly_error(COMMAND, &error), true);
    }
}
