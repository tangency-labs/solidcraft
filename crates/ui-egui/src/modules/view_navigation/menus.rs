use super::*;

/// A menu's semantic rows. Separators have distinct paths even when a group is conditional.
struct Rows {
    id: NodeId,
    children: Vec<Node>,
}

impl Rows {
    fn new(id: NodeId) -> Self {
        Self { id, children: Vec::new() }
    }

    fn push(&mut self, key: &str, kind: NodeKind) -> Result<(), IdError> {
        self.children.push(node(self.id.child(key)?, kind));
        Ok(())
    }

    fn heading(&mut self, key: &str, label: &str) -> Result<(), IdError> {
        self.push(key, NodeKind::Text { role: TextRole::Heading, text: message(label) })
    }

    fn separator(&mut self) -> Result<(), IdError> {
        self.push(&format!("separator:{}", self.children.len()), NodeKind::Separator)
    }

    fn row(&mut self, key: &str, a: Action) -> Result<(), IdError> {
        self.push(key, NodeKind::Action(a))
    }

    fn toggle(&mut self, key: &str, label: &str, on: bool) -> Result<(), IdError> {
        self.push(
            key,
            NodeKind::Value(ValueNode {
                label: Some(message(label)),
                ty: ValueType::Bool,
                value: ValueData::Bool(on),
                revision: u64::from(on),
                availability: Availability::Enabled,
                commit: CommitPolicy::OnChange,
                help: None,
            }),
        )
    }

    fn value_tip(&mut self, app: &SolveApp, name: &str) -> Result<(), IdError> {
        let value = self.children.iter().find_map(|row| match &row.kind {
            NodeKind::Action(Action { checked: Some(true), label: Text::Msg { id, .. }, .. }) => Some(app.tr_by_id(&id.0)),
            _ => None,
        });
        if let Some(value) = value {
            let args = BTreeMap::from([("name".into(), Arg::Text(app.tr_by_id(name).into())), ("value".into(), Arg::Text(value.into()))]);
            self.push("tooltip", NodeKind::Text { role: TextRole::Hint, text: Text::Msg { id: MessageId("navbar.value_tip".into()), args } })?;
        }
        Ok(())
    }

    fn finish(self, label: &str, icon: &str) -> NodeKind {
        NodeKind::Menu { label: message(label), icon: (!icon.is_empty()).then(|| IconRef(icon.into())), children: self.children }
    }
}

/// The row of the saved view `name` (its FNV-1a hash), the same whichever place it has in the list.
pub(crate) fn saved_view_key(name: &str) -> String {
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3));
    format!("saved:{hash:016x}")
}

fn choice(label: &str, icon: &str, target: ActionRef, on: bool) -> Action {
    Action { checked: Some(on), pressed: on, ..action(label, icon, target) }
}

pub(super) fn slot_menu(app: &SolveApp, state: &ViewState, slot: &Slot, id: &NodeId) -> Result<NodeKind, IdError> {
    let mut rows = Rows::new(id.clone());
    match slot.id {
        SELECTION_MODE => {
            rows.heading("heading", "navbar.selection.heading")?;
            for (mode, icon) in crate::navigation_slots::selection_mode_icons() {
                if mode == solidcraft_engine::PickMode::Sketch {
                    rows.separator()?;
                }
                let key = crate::selection_mode::id(mode);
                rows.row(
                    &key,
                    choice(crate::selection_mode::label_id(mode), icon, command("select.mode", json!({"mode":key})), state.pick_mode == mode),
                )?;
            }
            // The bar shows the selection filter module's rows; these name the current mode.
            rows.value_tip(app, slot.label)?;
        }
        // What a drag on a part moves: the whole assembly, its subassembly, its own joint,
        // what sits in the active component, or nothing (the drag selects).
        crate::navigation_slots::DRAG_SCOPE => {
            use solidcraft_engine::schema::drag_scope::DragScope;
            rows.heading("heading", "navbar.drag_scope.heading")?;
            for scope in DragScope::ALL {
                if scope == DragScope::Nothing {
                    rows.separator()?;
                }
                let target = command(crate::drag_scope::COMMAND, json!({ "scope": scope.name() }));
                rows.row(
                    scope.name(),
                    choice(crate::drag_scope::label_id(scope), crate::drag_scope::bar_icon(scope), target, state.drag_scope == scope),
                )?;
            }
            rows.value_tip(app, slot.label)?;
        }
        "visual_style" => {
            let menu = crate::navigation_slots::style_menu(state.visual_style);
            let add = |rows: &mut Rows, item: crate::navigation_slots::StyleChoice| {
                let target = command("view.visual_style", json!({"style":item.style}));
                rows.row(item.key, choice(item.label, item.icon, target, item.checked))
            };
            for mode in menu.modes {
                add(&mut rows, mode)?;
            }
            if let Some((hidden, tangents)) = menu.edges {
                rows.separator()?;
                add(&mut rows, hidden)?;
                let icon = crate::navigation_slots::chosen_icon(&tangents);
                let mut options = Rows::new(rows.id.child("tangent_edges")?);
                for tangent in tangents {
                    add(&mut options, tangent)?;
                }
                rows.push("tangent_edges", options.finish("navbar.style.tangents", icon))?;
            }
            rows.separator()?;
            let mut later = action("navbar.translucent", "style_translucent", command("view.visual_style", json!({"style":"translucent"})));
            later.availability = Availability::Disabled(message("navbar.later"));
            rows.row("translucent", later)?;
            rows.separator()?;
            rows.toggle("body_styles", "ui.use_body_styles", state.use_body_styles)?;
            rows.value_tip(app, slot.label)?;
        }
        VIEWS => {
            for (view, label, id, icon) in crate::browser::VIEW_CHOICES {
                let mut a = action(label, icon, navigation(NavigationAction::StandardView { view: view.into() }));
                a.shortcut = crate::keymap::display_for(app, id);
                rows.row(view, a)?;
            }
            rows.separator()?;
            // By a number made of its name, which can hold anything: saving a view again moves it to the
            // end, and a recorded row has to stay the same view's. A name met twice is restored as the first.
            let mut listed = std::collections::HashSet::new();
            for name in state.saved_views.iter().filter(|name| listed.insert(name.as_str())) {
                let mut a = action(slot.label, slot.icon, navigation(NavigationAction::SavedView { name: name.clone() }));
                a.label = Text::User(name.clone());
                rows.row(&saved_view_key(name), a)?;
            }
            rows.row("save", action("cmd.view_save", "perspective", navigation(NavigationAction::SaveView)))?;
        }
        "display" => display(app, state, &mut rows)?,
        SHEET_ZOOM => {
            let percent = f64::from(state.sheet_percent.unwrap_or(100.0));
            rows.push(
                "percent",
                NodeKind::Value(ValueNode {
                    label: Some(message("ui.sheet_page.zoom")),
                    ty: ValueType::Number { unit: Some("%".into()), min: Some(5.0), max: Some(3200.0), step: None },
                    value: ValueData::Number(percent),
                    revision: percent.to_bits(),
                    availability: Availability::Enabled,
                    commit: CommitPolicy::OnChange,
                    help: None,
                }),
            )?;
            rows.row("actual", action("ui.sheet_page.actual_size", "zoom", navigation(NavigationAction::SheetActualSize)))?;
            rows.row("fit", action("ui.sheet_page.fit", "fit", navigation(NavigationAction::SheetFit)))?;
        }
        _ => {}
    }
    Ok(rows.finish(slot.label, slot_icon(app, slot)))
}

fn display(app: &SolveApp, state: &ViewState, rows: &mut Rows) -> Result<(), IdError> {
    rows.heading("graphics", "navbar.graphics")?;
    let current = state.preset;
    let mut preset = Rows::new(rows.id.child("preset")?);
    for id in ["default", "performance", "quality"] {
        preset.row(id, choice(&format!("ui.graphics_{id}"), "", command("view.graphics_preset", json!({"preset":id})), current == id))?;
    }
    if current == "custom" {
        preset.push("current", NodeKind::Text { role: TextRole::Caption, text: message("ui.graphics_custom") })?;
    }
    rows.push("preset", preset.finish("navbar.preset", ""))?;
    rows.separator()?;
    rows.heading("show", "navbar.show")?;
    for id in ["grid", "ground_shadow", "ambient_occlusion"] {
        if let Some(slot) = navigation_bar::find(id)
            && let Some(mut a) = slot_action(app, state, slot)
        {
            a.checked = Some(a.pressed);
            a.shortcut = None;
            a.help = None;
            rows.row(id, a)?;
        }
    }
    let mode = state.shadow;
    let mut style = Rows::new(rows.id.child("ground_shadow_style")?);
    for id in ["off", "ellipse", "projected"] {
        style.row(id, choice(&format!("ui.ground_shadow_{id}"), "", command("view.ground_shadow", json!({"mode":id})), mode == id))?;
    }
    rows.push("ground_shadow_style", style.finish("ui.ground_shadow_style", ""))?;
    for (id, label, icon, cmd, params, on, help) in [
        (
            "origin_axes_across_view",
            "prefs.origin_axes_across_view",
            "origin",
            "view.origin_axes_across_view",
            json!({"enabled":!state.axes}),
            state.axes,
            "prefs.origin_axes_across_view_help",
        ),
        ("scale_bar", "view.scale_bar", "measure", "view.scale_bar", json!({"enabled":!state.scale_bar}), state.scale_bar, "view.scale_bar_help"),
        (
            "quick_measure",
            "prefs.graphics_page.quick_measure",
            "measure",
            "view.quick_measure",
            json!({"on":!state.quick_measure}),
            state.quick_measure,
            "help.view.quick_measure",
        ),
        ("browser_tree", "cmd.view_browser", "list", "view.browser", json!({}), state.browser, "help.view.browser"),
        ("timeline", "cmd.view_timeline", "list", "view.timeline", json!({}), state.timeline, "help.view.timeline"),
    ] {
        let mut a = choice(label, icon, command(cmd, params), on);
        a.help = Some(message(help));
        rows.row(id, a)?;
    }
    rows.separator()?;
    rows.heading("projection_heading", "navbar.projection_heading")?;
    for (perspective, key, label) in [(false, "orthographic", "navbar.orthographic"), (true, "perspective", "navbar.perspective")] {
        let mut a = choice(
            label,
            "perspective",
            navigation(NavigationAction::SetProjection { perspective }),
            !state.auto_ortho && state.perspective_setting == perspective,
        );
        if state.projection_locked {
            a.help = Some(message("nav.perspective.sketch"));
            a.availability = Availability::Disabled(message("nav.perspective.sketch"));
        }
        rows.row(key, a)?;
    }
    rows.separator()?;
    rows.toggle("auto_ortho_faces", "view.auto_ortho_faces", state.auto_ortho)?;
    rows.toggle("tool_cursor", "Show tool at cursor", state.tool_cursor)?;
    let mut angles = choice("ui.view_angles", "select", command("view.angle_readout", json!({"enabled":!state.view_angles})), state.view_angles);
    angles.help = Some(message("ui.view_angles_help"));
    rows.row("view_angles", angles)?;
    if crate::drawing_workspace::active(app) && crate::drawing_sheet_page::active_sheet(app).is_some() {
        rows.separator()?;
        let value = crate::drawing_sheet_page::line_width_scale_now(app) * 100.0;
        rows.push(
            "line_width_scale",
            NodeKind::Value(ValueNode {
                label: Some(message("navbar.line_width.scale")),
                ty: ValueType::Number { unit: Some("%".into()), min: Some(25.0), max: Some(400.0), step: Some(5.0) },
                value: ValueData::Number(value),
                revision: value.to_bits(),
                availability: Availability::Enabled,
                commit: CommitPolicy::OnChange,
                help: Some(message("navbar.line_width.scale_help")),
            }),
        )?;
    }
    rows.separator()?;
    rows.heading("assistant", "navbar.assistant")?;
    rows.toggle("agent_cursor", "navbar.agent_cursor", state.agent_cursor)?;
    if let Some(open) = state.chat {
        rows.toggle("agent_chat", "navbar.agent_chat", open)?;
    }
    Ok(())
}

pub(super) fn isolate(state: &ViewState, id: NodeId) -> Result<Node, IdError> {
    let mut rows = Rows::new(id.clone());
    for (show, key, label) in crate::viewport::ISOLATE_SHOWS {
        rows.row(key, choice(label, "", command("view.isolate_others", json!({"show":key})), state.isolate_others == show))?;
    }
    if state.isolate_others != solidcraft_engine::schema::view_navigation::IsolateShow::Hidden {
        for (pick, key, label) in [(true, "pick:select", "ui.isolate_pick_select_row"), (false, "pick:through", "ui.isolate_pick_through_row")] {
            rows.row(key, choice(label, "", command("view.isolate_others", json!({"pick":pick})), state.isolate_pick == pick))?;
        }
    }
    Ok(node(id, rows.finish("navbar.isolate", "isolate")))
}
