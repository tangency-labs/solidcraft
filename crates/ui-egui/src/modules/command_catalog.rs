use crate::SolveApp;
use crate::toolbar::{self, MenuPart, RibbonPlace};
use crate::ui_intent::*;
use crate::{toolbar_custom, workspace};
use solidcraft_engine::CommandSpec;
use solidcraft_engine::cmd::state::{StateOverlay, command_state, ribbon_pressed};
use std::collections::BTreeMap;
use std::sync::LazyLock;

pub(super) struct CommandCatalog(ModuleId);

impl CommandCatalog {
    pub(super) fn new() -> Result<Self, IdError> {
        ModuleId::new("catalog").map(Self)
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
    if solidcraft_ui_text::Msg::of(source).is_some() && std::ptr::eq(locale.text(source), resolved) {
        return Some(msg(source));
    }
    let candidates = IDS.get(source).into_iter().flatten().rev();
    candidates
        .clone()
        .find(|id| std::ptr::eq(locale.text(id), resolved))
        .or_else(|| candidates.into_iter().find(|id| locale.text(id) == resolved))
        .map(|id| msg(id))
}

/// Source labels without an English entry are themselves the final lookup key in Locale::label.
pub(super) fn label(source: &str, resolved: &str) -> Text {
    catalog_label(source, resolved).unwrap_or_else(|| msg(source))
}

fn heading(app: &SolveApp, name: &str) -> Text {
    let raw = workspace::tab_label(name);
    let cased = workspace::word_cased(raw);
    catalog_label(&cased, &toolbar::ribbon_label(app, name)).or_else(|| catalog_label(raw, app.tr_label(raw))).unwrap_or_else(|| msg(&cased))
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

struct Section<'a> {
    id: NodeId,
    app: &'a SolveApp,
    overlay: &'a StateOverlay,
    target: Option<&'a NodeId>,
    activation: Option<Activation>,
    sets: Vec<Node>,
}

impl<'a> Section<'a> {
    fn new(id: NodeId, app: &'a SolveApp, overlay: &'a StateOverlay, target: Option<&'a NodeId>) -> Self {
        Self { id, app, overlay, target, activation: None, sets: Vec::new() }
    }

    fn command(&mut self, command: &'static CommandSpec, place: RibbonPlace, owner: Option<&str>) -> Result<Node, IdError> {
        let mut key = segment(command.id);
        if let Some(owner) = owner {
            key.push(':');
            key.push_str(owner);
        }
        let action = CatalogCommand::new(self.app, command).action(self.app, self.overlay, place == RibbonPlace::Button);
        let id = self.id.child(&key)?;
        if self.target == Some(&id) && action.availability == Availability::Enabled {
            self.activation = Some(Activation::Command(command.id, place));
        }
        let priority = if place == RibbonPlace::Menu { Priority::Overflow } else { Priority::Essential };
        Ok(Node { id, kind: NodeKind::Action(action), hints: Hints { priority: Some(priority), ..Hints::default() } })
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

    fn split(&mut self, key: &str, title: &str, children: Vec<Node>, primary: bool) -> Result<(), IdError> {
        let Some(first) = children.first() else { return Ok(()) };
        let default = first.id.clone();
        let target = self.id.child(key)?;
        let mut children = children;
        let name = label(title, self.app.tr_label(title));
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
                self.split(&owner, workspace::ribbon_family_label(family), choices, true)?;
            } else {
                buttons.push(self.command(selected, RibbonPlace::Button, None)?);
            }
        }
        self.flush("buttons", plain.clone(), None, &mut buttons)?;
        self.set("gallery", ActionSetPurpose::Gallery, None, gallery)?;

        let mut overflow = Vec::new();
        let mut title = None;
        let menu = toolbar::panel_menu_commands(self.app, &commands, &shown, &visible, false);
        for part in toolbar::menu_parts(self.app, tab, panel, &menu) {
            match part {
                MenuPart::Command(c) => overflow.push(self.command(c, RibbonPlace::Menu, Some("menu"))?),
                MenuPart::Heading(_) | MenuPart::Separator => {
                    self.flush("menu", plain.clone(), title.take(), &mut overflow)?;
                    if let MenuPart::Heading(name) = part {
                        title = Some(label(name, self.app.tr_label(name)));
                    }
                }
                MenuPart::Family { key, label, variants, .. } => {
                    if !variants.is_empty() {
                        self.flush("menu", plain.clone(), title.take(), &mut overflow)?;
                        let owner = format!("menu-split:{}", segment(key));
                        let choices = variants.into_iter().map(|c| self.command(c, RibbonPlace::Menu, Some(&owner))).collect::<Result<_, _>>()?;
                        self.split(&owner, label, choices, false)?;
                    }
                }
            }
        }
        self.flush("menu", plain.clone(), title.take(), &mut overflow)?;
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
}

impl CommandCatalog {
    fn shows_render_jobs(app: &SolveApp) -> bool {
        crate::plugin_workspaces::active_id(app).is_none() && crate::render_workspace::active(app)
    }

    fn render_tab(&self, app: &SolveApp) -> Result<Node, IdError> {
        let tab = self.0.as_node_id().child("render")?;
        let jobs = tab.child("jobs")?;
        let mut actions = Vec::new();
        for (command, source) in toolbar::RENDER_JOBS.into_iter().zip(["Render", "Cancel"]) {
            let availability = match crate::render_workspace::job_ready(app, command) {
                Ok(()) => Availability::Enabled,
                Err(reason) => Availability::Disabled(Text::User(reason)),
            };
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

    fn tab(&self, app: &SolveApp, tab: &str, overlay: &StateOverlay) -> Result<Node, IdError> {
        let id = self.0.as_node_id().child(&segment(tab))?;
        let sections = toolbar::ribbon_panels(app, tab)
            .into_iter()
            .map(|list| {
                let id = id.child(&segment(list.0))?;
                Section::new(id, app, overlay, None).build(tab, list).map(|(node, _)| node)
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
        &self.0
    }

    fn role(&self) -> Role {
        Role::CommandCatalog
    }

    fn instance(&self) -> InstanceEpoch {
        InstanceEpoch { module: self.0.to_string(), instance: 0 }
    }

    fn describe(&self, app: &SolveApp) -> Node {
        let _language = solidcraft_ui_text::scope(&app.preferences.language);
        let overlay = toolbar::state_overlay(app);
        let tabs = if Self::shows_render_jobs(app) {
            self.render_tab(app).inspect_err(|err| log::error!("Invalid Render catalog ID: {err}")).into_iter().collect()
        } else {
            toolbar::builtin_ribbon_tabs(app)
                .into_iter()
                .filter_map(|tab| self.tab(app, tab, &overlay).inspect_err(|err| log::error!("Invalid catalog ID on {tab}: {err}")).ok())
                .collect()
        };
        group(self.0.as_node_id().clone(), GroupPurpose::Tabs, None, tabs)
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
        let Ok(id) = self.0.as_node_id().child(tab_key).and_then(|id| id.child(panel_key)) else { return Outcome::default() };
        let overlay = toolbar::state_overlay(app);
        let section = Section::new(id, app, &overlay, Some(&intent.node));
        match section.build(tab, list) {
            Ok((_, Some(Activation::Command(id, place)))) => place.activate(app, id),
            Ok((_, Some(Activation::Menu(effect)))) => return Outcome { effects: vec![effect], ..Outcome::default() },
            _ => {}
        }
        Outcome::default()
    }
}
