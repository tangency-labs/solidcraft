use crate::SolveApp;
use crate::toolbar::{self, MenuPart, RibbonPlace};
use crate::ui_intent::*;
use crate::{toolbar_custom, workspace};
use solidcraft_engine::CommandSpec;
use solidcraft_engine::cmd::state::{StateOverlay, command_state, ribbon_pressed};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

pub(super) struct CommandCatalog {
    id: ModuleId,
    displayed: RefCell<Option<CachedTab>>,
}

impl CommandCatalog {
    pub(super) fn new() -> Result<Self, IdError> {
        ModuleId::new("catalog").map(|id| Self { id, displayed: RefCell::default() })
    }
}

/// Internal ribbon names use capitals and spaces. Keep command punctuation, turn spaces
/// into underscores and escape other bytes (for example the ampersand in Drawing's GD&T).
fn segment(key: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for byte in key.bytes() {
        match byte {
            b' ' => out.push('_'),
            b':' | b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.' | b'-' => out.push(char::from(byte.to_ascii_lowercase())),
            _ => {
                let _ = write!(out, ":{byte:02x}");
            }
        }
    }
    out
}

fn msg(id: &str) -> Text {
    Text::Msg { id: MessageId(id.into()), args: Default::default() }
}

/// Legacy ribbon labels are translated by source text. Recover the ID of the actual
/// catalog entry selected by that lookup, including compact labels shared by several commands.
fn catalog_label(source: &str, resolved: &str) -> Option<Text> {
    static IDS: LazyLock<BTreeMap<&str, Vec<&str>>> = LazyLock::new(|| {
        let english = solidcraft_ui_text::Locale::for_language("en").catalog();
        let mut ids = BTreeMap::<_, Vec<_>>::new();
        for (id, value) in english.messages() {
            ids.entry(value.as_str()).or_default().push(id.as_str());
        }
        ids
    });
    let locale = solidcraft_ui_text::locale();
    if solidcraft_ui_text::Msg::of(source).is_some() && locale.text(source) == resolved {
        return Some(msg(source));
    }
    let candidates = IDS.get(source).into_iter().flatten().rev();
    candidates
        .clone()
        .find(|id| std::ptr::eq(locale.text(id), resolved))
        .or_else(|| candidates.into_iter().find(|id| locale.text(id) == resolved))
        .map(|id| msg(id))
}

/// A computed caption may have no message ID (for example after word-casing a translation).
/// Preserve the displayed text when no catalog entry produces it.
pub(super) fn label(source: &str, resolved: &str) -> Text {
    catalog_label(source, resolved).unwrap_or_else(|| Text::User(resolved.into()))
}

fn heading(app: &SolveApp, name: &str) -> Text {
    // A tab the person renamed reads as its tab does.
    if let Some(given) = app.toolbar_custom.tab_names.get(name) {
        return Text::User(given.clone());
    }
    let raw = workspace::tab_label(name);
    let caption = toolbar::ribbon_label(app, name);
    catalog_label(&workspace::word_cased(raw), &caption).unwrap_or_else(|| label(raw, &caption))
}

fn group(id: NodeId, purpose: GroupPurpose, label: Option<Text>, children: Vec<Node>) -> Node {
    Node { id, kind: NodeKind::Group { purpose, label, children }, hints: Hints::default() }
}

/// A command before the ribbon places it in a section. Search also describes commands
/// that have no ribbon button (including commands found only by exact id).
pub(super) struct CatalogCommand {
    pub spec: &'static CommandSpec,
    pub info: solidcraft_engine::CommandInfo,
}

impl CatalogCommand {
    fn new(app: &SolveApp, spec: &'static CommandSpec) -> Self {
        Self { spec, info: crate::render_workspace::interactive_command_info(app, spec) }
    }

    pub(super) fn matching<'a>(app: &'a SolveApp, include: impl Fn(&CommandSpec) -> bool + 'a) -> impl Iterator<Item = Self> + 'a {
        solidcraft_engine::command_specs().into_iter().filter(move |spec| include(spec)).map(|spec| Self::new(app, spec))
    }

    pub(super) fn action(&self, app: &SolveApp, overlay: &StateOverlay, compact: bool) -> Action {
        let command = self.spec;
        let info = &self.info;
        let source = if compact { toolbar::button_label(command, info.label) } else { info.label };
        let icon = if compact { toolbar::button_icon(command.id, info.icon) } else { info.icon };
        let availability = if toolbar::can_start(app, info) {
            Availability::Enabled
        } else {
            let why = toolbar::ribbon_disabled_reason(app, command, info.disabled_reason.as_deref()).unwrap_or_default();
            Availability::Disabled(catalog_label(why, app.tr_label(why)).unwrap_or_else(|| Text::User(why.into())))
        };
        Action {
            label: label(source, app.tr_command(command.id, source)),
            icon: Some(IconRef(icon.into())),
            action: ActionRef::Command { id: command.id.into(), params: None },
            availability,
            checked: command_state(&app.session, overlay, command.id).checked,
            pressed: ribbon_pressed(&app.session, overlay, command.id, app.preferences.viewport_section_status),
            busy: false,
            help: None,
            shortcut: crate::keymap::display_starting(app, command.id),
        }
    }
}

enum Activation {
    Command(&'static str, RibbonPlace),
    Menu(Effect),
}

/// Read the live engine and host predicates even on a cache hit. Their results
/// depend on more than the document revision (selection, tools, windows, etc.).
#[derive(PartialEq)]
struct CommandFacts {
    label: &'static str,
    icon: &'static str,
    disabled: Option<String>,
    checked: Option<bool>,
    pressed: bool,
}

impl CommandFacts {
    fn read(app: &SolveApp, overlay: &StateOverlay, command: &CommandSpec) -> Self {
        let info = crate::render_workspace::interactive_command_info(app, command);
        let disabled = (!toolbar::can_start(app, &info))
            .then(|| toolbar::ribbon_disabled_reason(app, command, info.disabled_reason.as_deref()).unwrap_or_default().to_owned());
        Self {
            label: info.label,
            icon: info.icon,
            disabled,
            checked: command_state(&app.session, overlay, command.id).checked,
            pressed: ribbon_pressed(&app.session, overlay, command.id, app.preferences.viewport_section_status),
        }
    }
}

type Commands = BTreeMap<&'static str, (&'static CommandSpec, CommandFacts)>;

/// Inputs to the selected tab's structure. Width only fits the resulting row;
/// the same snapshot contains both its pinned and its overflow placements.
#[derive(PartialEq)]
struct TabLayout {
    tab: Option<&'static str>,
    active_component: bool,
    editing: bool,
    /// Annotate mode is open: the Annotate tab's Finish and Cancel show (#28812).
    annotating: bool,
    sheet_views: bool,
    legacy_surface: bool,
    construction_lines: bool,
    small_icons: bool,
    pinned_constraints: bool,
    skip_pinned: bool,
    construct_groups: bool,
    shortcut_starts_listed_tool: bool,
    render_jobs: Option<[Option<String>; 2]>,
    /// A search result the ribbon points out (its attention node), while it is active.
    reveal: Option<(&'static str, bool)>,
}

impl TabLayout {
    fn read(app: &SolveApp) -> Self {
        let render = CommandCatalog::shows_render_jobs(app);
        let tab = if render { Some("RENDER") } else { toolbar::builtin_ribbon_tabs(app).into_iter().find(|t| *t == app.ui.tab) };
        let p = &app.preferences;
        Self {
            tab,
            active_component: toolbar::panel_shown(app, "MODEL", "ACTIVE COMPONENT"),
            editing: toolbar::panel_shown(app, "MODEL", "FINISH EDITING"),
            annotating: toolbar::panel_shown(app, "ANNOTATE", "FINISH ANNOTATE"),
            sheet_views: tab == Some("DRAWING LAYOUT") && workspace::sheet_body(app).is_some(),
            legacy_surface: p.legacy_surface_toolbar,
            construction_lines: p.sketch_construction_lines,
            small_icons: p.ribbon_small_icons,
            pinned_constraints: p.pinned_constraints_in_grid,
            skip_pinned: p.ribbon_menus_skip_pinned,
            construct_groups: p.construct_menu_groups,
            shortcut_starts_listed_tool: p.shortcut_starts_listed_tool,
            render_jobs: render.then(|| toolbar::RENDER_JOBS.map(|id| crate::render_workspace::job_ready(app, id).err())),
            reveal: app
                .sbox
                .reveal
                .as_ref()
                .filter(|r| r.preview || app.now - r.since < crate::shortcut_box::REVEAL_PULSE)
                .map(|r| (r.id, r.preview)),
        }
    }
}

struct CachedTab {
    layout: TabLayout,
    language: String,
    profile: String,
    variants: crate::sketch_families::Choices,
    bindings: BTreeMap<String, Vec<String>>,
    /// Where the view is and the shortcut preferences the shown keys depend on (#35620).
    keys: crate::keymap::KeyContext,
    customization: toolbar_custom::ToolbarCustom,
    commands: Commands,
    description: Arc<Described>,
}

impl CachedTab {
    fn matches(&self, app: &SolveApp, layout: &TabLayout, overlay: &StateOverlay) -> bool {
        self.layout == *layout
            && self.language == app.preferences.language
            && self.profile == app.preferences.keyboard_profile
            && self.variants == app.preferences.sketch_variants
            && self.bindings == app.keymap.custom
            && self.keys == crate::keymap::KeyContext::read(app)
            && self.customization.panels == app.toolbar_custom.panels
            && self.customization.small == app.toolbar_custom.small
            && self.customization.menus == app.toolbar_custom.menus
            && self.commands.values().all(|(command, facts)| &CommandFacts::read(app, overlay, command) == facts)
    }
}

struct Section<'a> {
    id: NodeId,
    app: &'a SolveApp,
    overlay: &'a StateOverlay,
    target: Option<&'a NodeId>,
    activation: Option<Activation>,
    sets: Vec<Node>,
    commands: &'a mut Commands,
}

impl<'a> Section<'a> {
    fn new(id: NodeId, app: &'a SolveApp, overlay: &'a StateOverlay, target: Option<&'a NodeId>, commands: &'a mut Commands) -> Self {
        Self { id, app, overlay, target, activation: None, sets: Vec::new(), commands }
    }

    fn command(&mut self, command: &'static CommandSpec, place: RibbonPlace, owner: Option<&str>) -> Result<Node, IdError> {
        let mut key = segment(command.id);
        if let Some(owner) = owner {
            key.push(':');
            key.push_str(owner);
        }
        let (_, info) = self.commands.entry(command.id).or_insert_with(|| (command, CommandFacts::read(self.app, self.overlay, command)));
        let source = if place == RibbonPlace::Button { toolbar::button_label(command, info.label) } else { info.label };
        let icon = if place == RibbonPlace::Button { toolbar::button_icon(command.id, info.icon) } else { info.icon };
        let availability =
            if let Some(why) = &info.disabled { Availability::Disabled(label(why, self.app.tr_label(why))) } else { Availability::Enabled };
        let priority = if place == RibbonPlace::Menu { Priority::Overflow } else { Priority::Essential };
        let id = self.id.child(&key)?;
        if self.target == Some(&id) && availability == Availability::Enabled {
            self.activation = Some(Activation::Command(command.id, place));
        }
        Ok(Node {
            id,
            kind: NodeKind::Action(Action {
                label: label(source, self.app.tr_command(command.id, source)),
                icon: Some(IconRef(icon.into())),
                action: ActionRef::Command { id: command.id.into(), params: None },
                availability,
                checked: info.checked,
                pressed: info.pressed,
                busy: false,
                // The compact button face can omit part of the command name. Its
                // tooltip and accessible name still identify the complete command.
                help: (source != info.label).then(|| label(info.label, self.app.tr_command(command.id, info.label))),
                // A split button's primary action follows the remembered sketch variant.
                // Show the key that starts it, just as its menu row does.
                shortcut: if place == RibbonPlace::Menu || (place == RibbonPlace::Button && owner.is_some()) {
                    crate::keymap::display_starting(self.app, command.id)
                } else {
                    crate::keymap::display_for(self.app, command.id)
                },
            }),
            hints: Hints { priority: Some(priority), ..Hints::default() },
        })
    }

    fn set(&mut self, key: &str, purpose: ActionSetPurpose, label: Option<Text>, children: Vec<Node>) -> Result<(), IdError> {
        if !children.is_empty() {
            self.sets.push(Node {
                id: self.id.child(key)?,
                kind: NodeKind::ActionSet { purpose, label, children, reorder: None },
                hints: Hints::default(),
            });
        }
        Ok(())
    }

    fn split(&mut self, key: &str, name: Text, children: Vec<Node>, primary: bool) -> Result<(), IdError> {
        let Some(first) = children.first() else { return Ok(()) };
        let default = first.id.clone();
        let target = self.id.child(key)?;
        let mut children = children;
        let priority = if primary { Priority::Essential } else { Priority::Overflow };
        let dropdown = target.child("dropdown")?;
        if self.target == Some(&dropdown) {
            let choices = children.get(usize::from(primary)..).unwrap_or_default();
            self.activation = Some(Activation::Menu(Effect::OpenMenu { target: target.clone(), context: serde_json::json!({"children": choices}) }));
        }
        children.push(Node {
            id: dropdown,
            kind: NodeKind::Action(Action {
                label: name.clone(),
                icon: None,
                action: ActionRef::Ui(UiAction::OpenMenu { target: target.clone() }),
                // The arrow opens independently of the primary command.
                availability: Availability::Enabled,
                checked: None,
                pressed: false,
                busy: false,
                help: None,
                shortcut: None,
            }),
            hints: Hints { priority: Some(priority), ..Hints::default() },
        });
        self.set(key, ActionSetPurpose::Split { default }, Some(name), children)
    }

    fn flush(&mut self, prefix: &str, purpose: ActionSetPurpose, label: Option<Text>, nodes: &mut Vec<Node>) -> Result<(), IdError> {
        let Some(first) = nodes.first() else { return Ok(()) };
        let key = first.id.as_str().rsplit('/').next().unwrap_or_default();
        self.set(&format!("{prefix}:{key}"), purpose, label, std::mem::take(nodes))
    }

    fn build(mut self, tab: &str, (panel, commands, shown): toolbar::PanelList) -> Result<(Node, Option<Activation>), IdError> {
        let exit = toolbar::exit_panel(tab, panel);
        let visible: Vec<_> = shown.iter().map(|pin| pin.id).collect();
        let mut buttons = Vec::new();
        let mut gallery = Vec::new();
        let plain = if exit { ActionSetPurpose::Exit } else { ActionSetPurpose::Plain };
        for &c in &shown {
            if toolbar_custom::in_gallery(self.app, tab, panel, c.id) {
                gallery.push(self.command(c, RibbonPlace::Gallery, Some("gallery"))?);
                continue;
            }
            let (family, selected) = toolbar::ribbon_button(self.app, tab, panel, c);
            if let Some(family) = family {
                self.flush("buttons", plain.clone(), None, &mut buttons)?;
                let owner = format!("split:{}", segment(c.id));
                let button = self.command(selected, RibbonPlace::Button, Some(&format!("{owner}:primary")))?;
                let mut choices = vec![button];
                for variant in family.commands.iter().filter_map(|id| solidcraft_engine::find_command(id)) {
                    choices.push(self.command(variant, RibbonPlace::Menu, Some(&owner))?);
                }
                let title = workspace::ribbon_family_label(family);
                self.split(&owner, label(title, self.app.tr_label(title)), choices, true)?;
            } else {
                buttons.push(self.command(selected, RibbonPlace::Button, None)?);
            }
        }
        self.flush("buttons", plain.clone(), None, &mut buttons)?;
        self.set("gallery", ActionSetPurpose::Gallery, None, gallery)?;

        let menu = toolbar::panel_menu_commands(self.app, &commands, &shown, &visible, false);
        self.menu(tab, panel, &menu, &plain)?;
        // A narrow host can move any pin (including pins from another section)
        // into a menu. Those placements use menu labels and remember variants.
        let all = toolbar::menu_commands(&commands, &shown);
        if !menu.iter().map(|c| c.id).eq(all.iter().map(|c| c.id)) {
            let mut expanded = Section::new(self.id.child("overflow")?, self.app, self.overlay, self.target, self.commands);
            expanded.menu(tab, panel, &all, &plain)?;
            self.activation = self.activation.or(expanded.activation);
            self.sets.push(Node {
                id: expanded.id,
                kind: NodeKind::Menu { label: heading(self.app, panel), icon: None, children: expanded.sets },
                hints: Hints::default(),
            });
        }
        if self.app.ui.tab == tab
            && let Some(reveal) = &self.app.sbox.reveal
            && (reveal.preview || self.app.now - reveal.since < crate::shortcut_box::REVEAL_PULSE)
        {
            let action = self
                .sets
                .iter()
                .filter_map(|set| match &set.kind {
                    NodeKind::ActionSet { children, .. } => Some(children),
                    _ => None,
                })
                .flatten()
                .find(|node| matches!(&node.kind, NodeKind::Action(Action { action: ActionRef::Command {id, ..}, .. }) if id == reveal.id));
            if let Some(action) = action {
                let target = if !reveal.preview && action.hints.priority == Some(Priority::Overflow) { self.id.clone() } else { action.id.clone() };
                self.sets.push(Node {
                    id: self.id.child("attention")?,
                    kind: NodeKind::Attention { target, kind: if reveal.preview { AttentionKind::Reveal } else { AttentionKind::Pulse } },
                    hints: Hints::default(),
                });
            }
        }
        let name = if exit { msg("ui.ribbon_exit") } else { heading(self.app, panel) };
        Ok((group(self.id, GroupPurpose::Section, Some(name), self.sets), self.activation))
    }

    fn menu(&mut self, tab: &str, panel: &str, commands: &[&'static CommandSpec], plain: &ActionSetPurpose) -> Result<(), IdError> {
        let mut overflow = Vec::new();
        for part in toolbar::menu_parts(self.app, tab, panel, commands) {
            match part {
                MenuPart::Command(c) => overflow.push(self.command(c, RibbonPlace::Menu, Some("menu"))?),
                MenuPart::Heading(_) | MenuPart::Separator => {
                    self.flush("menu", plain.clone(), None, &mut overflow)?;
                    let kind = if let MenuPart::Heading(name) = part {
                        NodeKind::Text { role: TextRole::Heading, text: label(name, toolbar::group_heading_text(name)) }
                    } else {
                        NodeKind::Separator
                    };
                    self.sets.push(Node { id: self.id.child(&format!("menu-group:{}", self.sets.len()))?, kind, hints: Hints::default() });
                }
                MenuPart::Family { key, label: title, variants, .. } => {
                    if !variants.is_empty() {
                        self.flush("menu", plain.clone(), None, &mut overflow)?;
                        let owner = format!("menu-split:{}", segment(key));
                        let choices = variants.into_iter().map(|c| self.command(c, RibbonPlace::Menu, Some(&owner))).collect::<Result<_, _>>()?;
                        self.split(&owner, label(title, toolbar::group_heading_text(title)), choices, false)?;
                    }
                }
            }
        }
        self.flush("menu", plain.clone(), None, &mut overflow)
    }
}

impl CommandCatalog {
    fn shows_render_jobs(app: &SolveApp) -> bool {
        crate::plugin_workspaces::active_id(app).is_none() && crate::render_workspace::active(app)
    }

    fn render_tab(&self, app: &SolveApp, disabled: &[Option<String>; 2]) -> Result<Node, IdError> {
        let tab = self.id.as_node_id().child("render")?;
        let jobs = tab.child("jobs")?;
        let mut actions = Vec::new();
        for ((command, source), why) in toolbar::RENDER_JOBS.into_iter().zip(["Render", "Cancel"]).zip(disabled) {
            let availability = why.as_ref().map_or(Availability::Enabled, |why| Availability::Disabled(Text::User(why.clone())));
            actions.push(Node {
                id: jobs.child(command)?,
                kind: NodeKind::Action(Action {
                    label: label(source, app.tr_label(source)),
                    icon: (command == "render.start").then(|| IconRef("play".into())),
                    action: ActionRef::Command { id: command.into(), params: None },
                    availability,
                    checked: None,
                    pressed: false,
                    busy: false,
                    help: None,
                    shortcut: crate::keymap::display_starting(app, command),
                }),
                hints: Hints { priority: Some(Priority::Essential), ..Hints::default() },
            });
        }
        let set = Node {
            id: jobs.child("buttons")?,
            kind: NodeKind::ActionSet { purpose: ActionSetPurpose::Plain, label: None, children: actions, reorder: None },
            hints: Hints::default(),
        };
        Ok(group(
            tab,
            GroupPurpose::Section,
            Some(label("Render", app.tr_label("Render"))),
            vec![group(jobs, GroupPurpose::Section, None, vec![set])],
        ))
    }

    fn tab(&self, app: &SolveApp, tab: &str, overlay: &StateOverlay, commands: &mut Commands) -> Result<Node, IdError> {
        let id = self.id.as_node_id().child(&segment(tab))?;
        let sections = toolbar::ribbon_panels(app, tab)
            .into_iter()
            .map(|list| {
                let id = id.child(&segment(list.0))?;
                Section::new(id, app, overlay, None, commands).build(tab, list).map(|(node, _)| node)
            })
            .collect::<Result<_, _>>()?;
        let mut node = group(id, GroupPurpose::Section, Some(heading(app, tab)), sections);
        if toolbar::contextual_tab(app, tab) || app.ui.tab == tab {
            let ramp = workspace::TAB_ACCENTS.ramp(tab);
            node.hints.tint = Some(Tint(AccentRamp(format!("{ramp:?}").to_ascii_lowercase())));
        }
        Ok(node)
    }
}

impl Module<SolveApp> for CommandCatalog {
    fn id(&self) -> &ModuleId {
        &self.id
    }

    fn role(&self) -> Role {
        Role::CommandCatalog
    }

    fn instance(&self) -> InstanceEpoch {
        InstanceEpoch { module: self.id.to_string(), instance: 0 }
    }

    fn describe(&self, app: &SolveApp) -> Node {
        let _language = solidcraft_ui_text::scope(&app.preferences.language);
        let overlay = toolbar::state_overlay(app);
        let mut commands = Commands::new();
        let tabs = if Self::shows_render_jobs(app) {
            self.render_tab(app, &toolbar::RENDER_JOBS.map(|id| crate::render_workspace::job_ready(app, id).err()))
                .inspect_err(|err| log::error!("Invalid Render catalog ID: {err}"))
                .into_iter()
                .collect()
        } else {
            toolbar::builtin_ribbon_tabs(app)
                .into_iter()
                .filter_map(|tab| {
                    self.tab(app, tab, &overlay, &mut commands).inspect_err(|err| log::error!("Invalid catalog ID on {tab}: {err}")).ok()
                })
                .collect()
        };
        group(self.id.as_node_id().clone(), GroupPurpose::Tabs, None, tabs)
    }

    fn placement(&self, app: &SolveApp) -> Arc<Described> {
        let _language = solidcraft_ui_text::scope(&app.preferences.language);
        let layout = TabLayout::read(app);
        let overlay = toolbar::state_overlay(app);
        let mut cache = self.displayed.borrow_mut();
        if let Some(cached) = cache.as_ref()
            && cached.matches(app, &layout, &overlay)
        {
            return cached.description.clone();
        }
        let mut commands = Commands::new();
        let tab = layout.tab.and_then(|tab| {
            let node = match &layout.render_jobs {
                Some(jobs) => self.render_tab(app, jobs),
                None => self.tab(app, tab, &overlay, &mut commands),
            };
            node.inspect_err(|err| log::error!("Invalid catalog ID on {tab}: {err}")).ok()
        });
        let root = group(self.id.as_node_id().clone(), GroupPurpose::Tabs, None, tab.into_iter().collect());
        let description = Arc::new(Described { module: self.id.clone(), role: self.role(), instance: self.instance(), root });
        *cache = Some(CachedTab {
            layout,
            commands,
            description: description.clone(),
            language: app.preferences.language.clone(),
            profile: app.preferences.keyboard_profile.clone(),
            variants: app.preferences.sketch_variants.clone(),
            bindings: app.keymap.custom.clone(),
            keys: crate::keymap::KeyContext::read(app),
            customization: app.toolbar_custom.clone(),
        });
        description
    }

    fn handle(&mut self, app: &mut SolveApp, intent: Intent) -> Outcome {
        if intent.act != Act::Activate || intent.phase != Phase::Commit {
            return Outcome::default();
        }
        // Re-read the addressed section. An earlier intent in this batch may have
        // changed the workspace, the primary variant, or the command's availability.
        let _language = solidcraft_ui_text::scope(&app.preferences.language);
        let mut path = intent.node.as_str().split('/').skip(1);
        let (Some(tab_key), Some(panel_key)) = (path.next(), path.next()) else { return Outcome::default() };
        if Self::shows_render_jobs(app) {
            if (tab_key, panel_key) == ("render", "jobs")
                && let Some(id) = path.next()
                && path.next().is_none()
                && toolbar::RENDER_JOBS.contains(&id)
                && crate::render_workspace::job_ready(app, id).is_ok()
            {
                app.start(id);
            }
            return Outcome::default();
        }
        let Some(tab) = toolbar::builtin_ribbon_tabs(app).into_iter().find(|t| segment(t) == tab_key) else { return Outcome::default() };
        let Some(list) = toolbar::ribbon_panels(app, tab).into_iter().find(|p| segment(p.0) == panel_key) else { return Outcome::default() };
        let Ok(id) = self.id.as_node_id().child(tab_key).and_then(|id| id.child(panel_key)) else { return Outcome::default() };
        let overlay = toolbar::state_overlay(app);
        let mut commands = Commands::new();
        let section = Section::new(id, app, &overlay, Some(&intent.node), &mut commands);
        match section.build(tab, list) {
            Ok((_, Some(Activation::Command(id, place)))) => place.activate(app, id, &intent.node),
            Ok((_, Some(Activation::Menu(effect)))) => return Outcome { effects: vec![effect], ..Outcome::default() },
            _ => {}
        }
        Outcome::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    #[derive(Default)]
    struct Observed {
        descriptions: Cell<usize>,
        intents: RefCell<Vec<Intent>>,
    }

    struct Probe(CommandCatalog, Rc<Observed>);

    impl Module<SolveApp> for Probe {
        fn id(&self) -> &ModuleId {
            self.0.id()
        }
        fn role(&self) -> Role {
            self.0.role()
        }
        fn instance(&self) -> InstanceEpoch {
            self.0.instance()
        }
        fn describe(&self, app: &SolveApp) -> Node {
            self.1.descriptions.set(self.1.descriptions.get() + 1);
            self.0.describe(app)
        }
        fn handle(&mut self, app: &mut SolveApp, intent: Intent) -> Outcome {
            self.1.intents.borrow_mut().push(intent.clone());
            self.0.handle(app, intent)
        }
    }

    fn observed() -> (Harness, Rc<Observed>) {
        let mut h = Harness::new();
        h.app.home.open = false;
        let observed = Rc::new(Observed::default());
        h.app.ui_runtime.register(Box::new(Probe(CommandCatalog::new().unwrap(), observed.clone())));
        (h, observed)
    }

    fn next_ribbon(h: &mut Harness) -> Arc<Described> {
        h.frames(1);
        h.app.painted_ribbon().unwrap().clone()
    }

    fn find<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
        if node.id.as_str() == id { Some(node) } else { toolbar::children(node).iter().find_map(|child| find(child, id)) }
    }

    fn action<'a>(ribbon: &'a Described, id: &str) -> &'a Action {
        let NodeKind::Action(a) = &find(&ribbon.root, id).unwrap().kind else { panic!("missing action {id}") };
        a
    }

    #[test]
    fn ribbon_reuses_the_selected_tab_until_its_content_changes() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.frames(2);
        let initial = next_ribbon(&mut h);
        assert!(Arc::ptr_eq(&initial, &next_ribbon(&mut h)));
        assert_eq!(toolbar::children(&initial.root).len(), 1);
        let id = "catalog/model/sketch/sketch.create";
        assert!(!action(&initial, id).pressed);
        h.app.start("sketch.create");
        assert!(action(&next_ribbon(&mut h), id).pressed);
        h.app.dialog = None;
        assert!(!action(&next_ribbon(&mut h), id).pressed);
        h.app.preferences.language = "de".into();
        let german = next_ribbon(&mut h);
        let NodeKind::Group { label: Some(title), .. } = &find(&german.root, "catalog/model/modify").unwrap().kind else { panic!("Modify caption") };
        let _language = solidcraft_ui_text::scope("de");
        let shown = match title {
            Text::Msg { id, .. } => solidcraft_ui_text::locale().text(&id.0).to_owned(),
            Text::User(text) => text.clone(),
        };
        assert_eq!(shown, "Ändern");
        h.app.keymap.custom.insert("sketch.create".into(), vec!["F9".into()]);
        assert_eq!(action(&next_ribbon(&mut h), id).shortcut.as_deref(), Some("F9"));
        h.app.ui.tab = "INSPECT".into();
        let inspect = next_ribbon(&mut h);
        assert!(find(&inspect.root, "catalog/inspect").is_some());
        assert!(find(&inspect.root, "catalog/model").is_none());
        let full = h.app.ui_runtime.describe_matching(&h.app, |id| id.as_str() == "catalog");
        assert!(find(&full.modules[0].root, "catalog/model").is_some());
        workspace::enter(&mut h.app, "render").unwrap();
        assert!(find(&next_ribbon(&mut h).root, "catalog/render/jobs/render.start").is_some());
    }

    /// #35620: the keys the ribbon shows depend on where the view is and on Keep model keys out of
    /// sketches, so the cached tab is rebuilt when either changes, as it is for a rebinding.
    #[test]
    fn ribbon_keys_follow_the_open_sketch_and_the_keep_model_keys_preference() {
        let mut h = Harness::new();
        h.app.home.open = false;
        let id = "catalog/model/create/solid.extrude";
        assert_eq!(action(&next_ribbon(&mut h), id).shortcut.as_deref(), Some("E"));
        h.app.run("sketch.create", serde_json::json!({"plane":"XY"})).unwrap();
        h.app.ui.tab = "MODEL".into();
        assert_eq!(action(&next_ribbon(&mut h), id).shortcut.as_deref(), Some("E"), "E still extrudes from a sketch");
        h.app.preferences.sketch_keys_only = true;
        assert_eq!(action(&next_ribbon(&mut h), id).shortcut, None, "the preference keeps E out of the sketch");
        h.app.preferences.sketch_keys_only = false;
        assert_eq!(action(&next_ribbon(&mut h), id).shortcut.as_deref(), Some("E"));
    }

    #[test]
    fn ribbon_split_tooltip_follows_the_key_that_starts_the_selected_variant() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", serde_json::json!({"plane":"XY"})).unwrap();
        h.settle();
        let first = "sketch.rectangle.two_point";
        let selected = "sketch.rectangle.three_point";
        h.app.preferences.sketch_variants.remember(selected);
        let id = "catalog/sketch/create/sketch.rectangle.three_point:split:sketch.rectangle.two_point:primary";
        assert_eq!(action(&next_ribbon(&mut h), id).shortcut.as_deref(), Some("R"));
        h.app.keymap.custom.insert(first.into(), vec!["F9".into()]);
        assert_eq!(action(&next_ribbon(&mut h), id).shortcut.as_deref(), Some("F9"));
        h.app.preferences.shortcut_starts_listed_tool = true;
        assert_eq!(action(&next_ribbon(&mut h), id).shortcut, None);
        h.app.preferences.shortcut_starts_listed_tool = false;
        crate::keymap::bind(&mut h.app, selected, "G", true).unwrap();
        assert_eq!(action(&next_ribbon(&mut h), id).shortcut.as_deref(), Some("G"));
    }

    #[test]
    fn ribbon_snapshot_shows_and_drops_a_search_reveal_on_the_next_frame() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.frames(2);
        let attention = "catalog/model/create/attention";
        assert!(find(&next_ribbon(&mut h).root, attention).is_none());
        let back = h.app.ui.tab.clone();
        h.app.sbox.reveal = Some(crate::shortcut_box::Reveal { id: "solid.extrude", since: h.app.now, preview: true, back });
        let revealed = next_ribbon(&mut h);
        let NodeKind::Attention { target, kind } = &find(&revealed.root, attention).expect("reveal attention").kind else { panic!("attention") };
        assert_eq!(target.as_str(), "catalog/model/create/solid.extrude");
        assert_eq!(*kind, AttentionKind::Reveal);
        h.app.sbox.reveal = None;
        assert!(find(&next_ribbon(&mut h).root, attention).is_none());
    }

    #[test]
    fn ribbon_refreshes_availability_on_the_next_frame_of_the_same_tab() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.sketch_tab_always = true;
        h.app.run("sketch.create", serde_json::json!({"plane":"XY"})).unwrap();
        let id = "catalog/sketch/finish_sketch/sketch.finish";
        assert_eq!(action(&next_ribbon(&mut h), id).availability, Availability::Enabled);
        h.app.run("sketch.finish", serde_json::json!({})).unwrap();
        h.app.ui.tab = "SKETCH".into();
        assert!(matches!(action(&next_ribbon(&mut h), id).availability, Availability::Disabled(_)));
    }

    #[test]
    fn desktop_ribbon_describes_catalog_once_per_frame_including_activation() {
        let (mut h, observed) = observed();
        h.frames(3);
        assert_eq!(observed.descriptions.get(), 3);
        let before = h.ctx.cumulative_frame_nr();
        h.step(&serde_json::json!({"click":{"handle":"button:solid.extrude"}})).unwrap();
        assert_eq!(observed.descriptions.get() - 3, (h.ctx.cumulative_frame_nr() - before) as usize);
        assert_eq!(h.app.dialog.as_ref().and_then(|d| d.command()), Some("solid.extrude"));
        let intent = &observed.intents.borrow()[0];
        assert_eq!(intent.node.as_str(), "catalog/model/create/solid.extrude");
        assert_eq!((&intent.act, intent.phase), (&Act::Activate, Phase::Commit));
        assert_eq!(observed.intents.borrow().len(), 1);
    }

    #[test]
    fn desktop_ribbon_split_opens_variant_menu_through_catalog() {
        let (mut h, observed) = observed();
        h.app.run("sketch.create", serde_json::json!({"plane":"XY"})).unwrap();
        h.frames(3);
        h.step(&serde_json::json!({"click":{"handle":"family:Rectangle"}})).unwrap();
        assert_eq!(observed.intents.borrow().len(), 1);
        let arrow = &observed.intents.borrow()[0];
        assert_eq!(arrow.node.as_str(), "catalog/sketch/create/split:sketch.rectangle.two_point/dropdown");
        assert_eq!((&arrow.act, arrow.phase), (&Act::Activate, Phase::Commit));
        assert!(crate::scenario::rect_of("menu:sketch.rectangle.center").is_some());
    }

    #[test]
    fn disabled_render_ribbon_button_posts_no_catalog_intent() {
        let (mut h, observed) = observed();
        workspace::enter(&mut h.app, "render").unwrap();
        assert!(crate::render_workspace::job_ready(&h.app, "render.cancel").is_err());
        h.frames(3);
        let render = crate::scenario::rect_of("render:stage:render.start").unwrap();
        let cancel = crate::scenario::rect_of("render:stage:render.cancel").unwrap();
        assert!(render.right() <= cancel.left());
        // Sequence numbers also catch a post to an invalid ID that never
        // reaches the catalog's handle method.
        let sink = h.app.ui_runtime.post();
        let marker = Intent {
            node: NodeId::new("status/units").unwrap(),
            instance: InstanceEpoch { module: "status".into(), instance: 0 },
            act: Act::Activate,
            phase: Phase::Cancel,
        };
        let before = sink.post_tracked(marker.clone()).unwrap();
        h.step(&serde_json::json!({"click":{"handle":"render:stage:render.cancel"}})).unwrap();
        assert_eq!(sink.post_tracked(marker).unwrap(), before + 1);
        assert!(observed.intents.borrow().is_empty());
    }
}
