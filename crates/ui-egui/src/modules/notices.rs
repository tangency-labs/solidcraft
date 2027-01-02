use crate::SolveApp;
use crate::ui_intent::*;

pub(crate) struct Notices(ModuleId);

pub(super) fn message(key: &str) -> Text {
    Text::Msg { id: MessageId(key.into()), args: Default::default() }
}

struct Notice {
    id: NodeId,
    text: Text,
    severity: Severity,
    lifetime: Lifetime,
    anchor: Anchor,
    actions: Vec<Node>,
}

impl Notice {
    fn action(&mut self, key: &str, label: Text, action: ActionRef, emphasis: Option<Emphasis>, help: Option<Text>) {
        if let Ok(id) = self.id.child(key) {
            self.actions.push(Node {
                id,
                kind: NodeKind::Action(Action {
                    label,
                    action,
                    help,
                    icon: None,
                    availability: Availability::Enabled,
                    checked: None,
                    pressed: false,
                    busy: false,
                    shortcut: None,
                }),
                hints: Hints { emphasis, ..Default::default() },
            });
        }
    }

    fn respond(&mut self, key: &str, label: Text, emphasis: Option<Emphasis>, help: Option<Text>) {
        self.action(key, label, ActionRef::Ui(UiAction::RespondToNotice { notice: self.id.clone() }), emphasis, help);
    }

    fn dismiss(&mut self) {
        self.action("dismiss", message("ui.close"), ActionRef::Ui(UiAction::Dismiss { node: self.id.clone() }), None, None);
    }

    fn node(self) -> Node {
        Node {
            id: self.id,
            hints: Hints { anchor: Some(self.anchor), ..Default::default() },
            kind: NodeKind::Notice { text: self.text, severity: self.severity, lifetime: self.lifetime, actions: self.actions },
        }
    }
}

impl Notices {
    pub(super) fn new() -> Result<Self, IdError> {
        Ok(Self(ModuleId::new("notices")?))
    }

    fn entries(&self, app: &SolveApp) -> Vec<Node> {
        let frame = &app.notice_frame;
        let mut entries = Vec::new();
        let anchor = match app.preferences.toast_place {
            crate::viewport::ToastPlace::Corner => Corner::BottomTrailing,
            crate::viewport::ToastPlace::Centre => Corner::BottomCentre,
        };
        let mut add = |key: &str, text, lifetime, build: &dyn Fn(&mut Notice)| {
            if let Ok(id) = self.0.as_node_id().child(key) {
                let mut notice = Notice { id, text, severity: Severity::Info, lifetime, anchor: Anchor::Viewport(anchor), actions: Vec::new() };
                build(&mut notice);
                entries.push(notice.node());
            }
        };
        let primary = Some(Emphasis::Accent);
        let timed = |seconds: f64| Lifetime::Timed { ms: (1000.0 * seconds) as u64 };
        use Lifetime::Persistent;
        if let Some(line) = crate::safe_graphics::line(app) {
            let (text, button) = crate::safe_graphics::line_keys(app, line);
            add(&format!("safe_graphics:{text}"), message(text), Persistent, &|n| {
                if let Some(button) = button {
                    n.respond("respond", message(button), None, None);
                }
                n.dismiss();
            });
        }
        if let Some(label) = crate::stand_up::note_message(app) {
            add(&format!("stand_up:{}", app.session.uid), message(label), timed(crate::stand_up::NOTE_SECONDS), &|n| {
                let [stand, never] = crate::stand_up::NOTE_LABELS;
                n.respond("stand", message(stand), primary, None);
                n.respond("never", message(never), None, None);
                n.dismiss();
            });
        }
        #[cfg(feature = "usage-stats")]
        if crate::usage_stats::notice_pending(app) {
            add("usage_stats", message("usage.notice"), Persistent, &|n| {
                if app.home.open {
                    n.anchor = Anchor::Screen;
                }
                n.respond("settings", message("usage.settings"), None, None);
                n.respond("ok", message("usage.ok"), primary, None);
                n.dismiss();
            });
        }
        if let Some(offer) = &frame.mouse_offer
            && crate::space_mouse_offer::offerable(app).as_ref() == Some(&offer.device)
            && !crate::space_mouse_offer::status_up(app)
        {
            use crate::space_mouse_offer::Action::*;
            add(
                &format!("space_mouse_offer:{}", frame.mouse_revision),
                message("ui.3d_mouse_offer"),
                timed(crate::space_mouse_offer::SHOW_SECONDS),
                &|n| {
                    for action in &offer.actions {
                        let (key, emphasis) = match action {
                            Calibrate => ("calibrate", primary),
                            Swap => ("swap", None),
                            Never => ("never", None),
                            Close => continue,
                        };
                        n.respond(key, message(action.label()), emphasis, action.tip().map(message));
                    }
                    n.dismiss();
                },
            );
        }
        if frame.pen && crate::pen_offer::offerable(app) && !crate::space_mouse_offer::status_up(app) {
            add("pen_offer", message("ui.pen_navigation_offer"), timed(crate::space_mouse_offer::SHOW_SECONDS), &|n| {
                n.respond("turn_on", message(crate::pen_offer::Action::TurnOn.label()), primary, None);
                n.dismiss();
            });
        }
        if frame.wheel && crate::wheel_hint::pending(app) {
            add("wheel_hint", message("ui.browser_wheel_hint"), timed(crate::wheel_hint::SHOW_SECONDS), &|n| {
                n.respond("zoom", message(crate::wheel_hint::Action::Zoom.label()), primary, None);
                n.respond("never", message(crate::wheel_hint::Action::Dismiss.label()), None, None);
                n.dismiss();
            });
        }
        if let Some(tool) = app.tool.as_ref().filter(|tool| matches!(tool.cmd, "canvas.insert" | "canvas.decal")) {
            add(&format!("placement:{}:{}", app.session.uid, tool.cmd), Text::User(crate::tools::hint(tool.cmd)), Persistent, &Notice::dismiss);
        }
        if let Some((text, at, error)) = &app.status
            && (*error || !app.status_is_tool_hint || (app.preferences.sketch_tool_hints && crate::workspace::tool_receives_input(app)))
        {
            let lifetime = if app.status_sticky_at == Some(*at) { Persistent } else { Lifetime::Timed { ms: crate::notice_host::STATUS_MS } };
            let key = format!("status:{}:{}:{}", app.session.uid, frame.status_revision, at.to_bits());
            let import = crate::prefs::import_limit_notice(app);
            let offer_settings = import.is_some();
            add(&key, Text::User(import.unwrap_or_else(|| text.clone())), lifetime, &|n| {
                if *error {
                    n.severity = Severity::Error;
                }
                if let Some(action) = &app.status_action {
                    n.respond("host", Text::User(action.label.clone()), primary, None);
                } else if app.offers_undo() {
                    n.action("undo", message("Undo"), ActionRef::Command { id: "edit.undo".into(), params: Some(serde_json::json!({})) }, None, None);
                } else {
                    if let Some(offer) = crate::dim_view::DrivingOffer::current(app) {
                        let label =
                            Text::Msg { id: MessageId("sketch.make_driving".into()), args: [("name".into(), Arg::Text(offer.name.clone()))].into() };
                        n.respond("make_driving", label, primary, Some(message("sketch.make_driving_tip")));
                    } else if app.offers_rebuilt() {
                        // (a weld's bead is kept by no features)
                        let tip = (!app.session.kept_as_saved().is_empty()).then(|| message("kept_body.use_rebuilt_tip"));
                        n.respond("use_rebuilt", message("cmd.timeline.use_rebuilt"), primary, tip);
                    } else if app.offers_save_sc() {
                        n.respond("save", message("document.save_as_sc"), primary, None);
                    } else if offer_settings {
                        n.respond("import_settings", message("prefs.open_import_settings"), primary, None);
                    } else if *error && app.offers_convert_mesh().is_some() {
                        n.respond("convert_mesh", message("cmd.mesh_convert"), primary, None);
                    } else if *error && crate::issue_report::toast_offers_report(app) {
                        n.respond("report", message("report.report_action"), None, None);
                    }
                    // Without this action the card takes no click, so one on it reaches the view beneath.
                    if !tip_over_running_tool(app, *error) {
                        let open = ActionRef::Ui(UiAction::OpenPanel { panel: "messages".into() });
                        n.action("messages", message("messages.chip_hint"), open, None, None);
                    }
                }
                n.dismiss();
            });
        }
        for (key, text) in crate::drawing_workspace::projection_notices(app) {
            add(&key, Text::User(text), Persistent, &Notice::dismiss);
        }
        if let Some(since) = app.computing_shown_since().filter(|_| !(app.preferences.operations_panel && app.operations.rect.is_some())) {
            let seconds = ((frame.now_ms - since) / 1000.0).floor().max(0.0);
            let seconds = ("seconds".to_string(), Arg::Text(format!("{seconds:.0}")));
            let text = match crate::weld_wait::first(app) {
                Some((name, weld)) => {
                    let (name, weld) = (("name".to_string(), Arg::Text(name)), ("weld".to_string(), Arg::Text(weld)));
                    Text::Msg { id: MessageId("ui.weld.move_waits".into()), args: [name, weld, seconds].into() }
                }
                None => Text::Msg { id: MessageId("dialog.computing".into()), args: [seconds].into() },
            };
            add(&format!("computing:{}:{}", app.session.uid, since.to_bits()), text, Persistent, &|n| {
                if app.can_cancel_computing() {
                    n.respond("cancel", message("ui.cancel"), None, None);
                }
                n.dismiss();
            });
        }
        // weld beads built off the window thread after a change: the welds drawn meanwhile are the old ones
        if app.computing_since().is_none() && app.session.weld_beads_building() {
            add(&format!("welds_rebuilding:{}", app.session.uid), message("ui.weld.beads_rebuilding"), Persistent, &|_| {});
        }
        for (window, event) in app.sketch_notices.entries(app.session.uid) {
            let text = Text::Msg { id: MessageId("sketch_finish.finished".into()), args: [("name".into(), Arg::Text(event.name.clone()))].into() };
            add(&crate::sketch_notice::key(app.session.uid, window, event), text, Lifetime::Timed { ms: crate::notice_host::STATUS_MS }, &|n| {
                n.anchor = Anchor::Viewport(Corner::BottomCentre);
                n.respond("edit", message("sketch_finish.edit"), None, None);
                n.dismiss();
            });
        }
        if !app.preferences.operations_panel
            && let Some((done, total)) = crate::open_meshing::progress(app)
        {
            add(&format!("meshing:{}", app.session.uid), Text::User(format!("Loading parts {done}/{total}")), Persistent, &|n| {
                n.anchor = Anchor::Viewport(Corner::BottomLeading);
                n.dismiss();
            });
        }
        if let Some((key, text)) = crate::view_windows::returned_notice(app) {
            add(&key, text, timed(crate::notice_host::RETURNED_SECONDS), &|n| {
                n.anchor = Anchor::Screen;
                n.respond("undo", message("Undo"), None, None);
                n.dismiss();
            });
        }
        if app.home.open {
            entries.retain(|node| {
                node.id.as_str() == "notices/usage_stats"
                    || (app.status_action.is_some() && node.id.as_str().starts_with("notices/status:"))
                    || node.id.as_str().starts_with("notices/returned:")
                    || node.id.as_str().starts_with("notices/meshing:")
            });
        }
        entries.retain(|n| {
            frame.dismissed_placement.as_ref() != Some(&n.id)
                && frame.dismissed_computing.as_ref() != Some(&n.id)
                && frame.dismissed_meshing.as_ref() != Some(&n.id)
        });
        entries
    }
}

/// Whether the status is the running tool's own hint. It lies over the view the tool takes its points
/// in, so a click there is the tool's; only the × is the hint's. Results and errors open Messages.
fn tip_over_running_tool(app: &SolveApp, error: bool) -> bool {
    app.status_is_tool_hint && !error && app.tool.is_some()
}

impl Module<SolveApp> for Notices {
    fn id(&self) -> &ModuleId {
        &self.0
    }
    fn role(&self) -> Role {
        Role::Notices
    }
    fn instance(&self) -> InstanceEpoch {
        InstanceEpoch { module: self.0.to_string(), instance: 0 }
    }
    fn describe(&self, app: &SolveApp) -> Node {
        Node {
            id: self.0.as_node_id().clone(),
            kind: NodeKind::Feed { entries: self.entries(app) },
            hints: Hints { flow: Some(Flow::Stack), ..Default::default() },
        }
    }
    fn handle(&mut self, app: &mut SolveApp, intent: Intent) -> Outcome {
        if intent.phase != Phase::Commit {
            return Outcome::default();
        }
        for node in self.entries(app) {
            let NodeKind::Notice { actions, .. } = node.kind else { continue };
            let key = match intent.act {
                Act::Dismiss if intent.node == node.id => "dismiss",
                Act::Activate if actions.iter().any(|a| a.id == intent.node) => intent.node.as_str().rsplit('/').next().unwrap_or_default(),
                _ => continue,
            };
            return respond(app, &node.id, key);
        }
        Outcome::default()
    }
}
fn respond(app: &mut SolveApp, id: &NodeId, button: &str) -> Outcome {
    let source = id.as_str().split('/').nth(1).unwrap_or_default().split(':').next().unwrap_or_default();
    let mut undo = UndoClass::Ui;
    match (source, button) {
        ("safe_graphics", "dismiss") => app.safe_graphics_dismissed = true,
        ("safe_graphics", "respond") => {
            if let Some(line) = crate::safe_graphics::line(app) {
                crate::safe_graphics::act(app, line);
            }
        }
        ("stand_up", "stand") => {
            crate::stand_up::note_act(app, 0);
            undo = UndoClass::Document;
        }
        ("stand_up", "never") => crate::stand_up::note_act(app, 1),
        ("stand_up", "dismiss") => crate::stand_up::leave(app),
        #[cfg(feature = "usage-stats")]
        ("usage_stats", key) => {
            use crate::usage_stats::NoticeAction;
            let act = match key {
                "ok" => NoticeAction::Ok,
                "settings" => NoticeAction::Settings,
                "dismiss" => NoticeAction::Close,
                _ => return Outcome::default(),
            };
            crate::usage_stats::act(app, act);
        }
        ("space_mouse_offer", key) => {
            use crate::space_mouse_offer::Action;
            let act = match key {
                "calibrate" => Action::Calibrate,
                "swap" => Action::Swap,
                "never" => Action::Never,
                "dismiss" => Action::Close,
                _ => return Outcome::default(),
            };
            crate::notice_host::mouse_action(app, act);
        }
        ("pen_offer", key) => {
            use crate::pen_offer::Action;
            let act = match key {
                "turn_on" => Action::TurnOn,
                "dismiss" => Action::Close,
                _ => return Outcome::default(),
            };
            crate::notice_host::pen_action(app, act);
        }
        ("wheel_hint", "zoom") => crate::wheel_hint::act(app, crate::wheel_hint::Action::Zoom),
        ("wheel_hint", "never" | "dismiss") => crate::wheel_hint::act(app, crate::wheel_hint::Action::Dismiss),
        ("status", "messages") => app.messages.open = true,
        ("status", "host") => {
            if let Some(action) = &app.status_action {
                (action.activate)();
            }
        }
        ("status", "import_settings") => crate::prefs::open_import_limit(app),
        ("status", "convert_mesh") => {
            let body = app.offers_convert_mesh().map(str::to_owned);
            app.status = None;
            app.status_refused_mesh = None;
            if let Some(body) = body {
                crate::mesh_refusal::open_on(app, crate::mesh_refusal::CONVERT, &body);
            }
        }
        ("status", "undo") => {
            app.status = None;
            app.status_undo = false;
            // (the step this message is about, not a command that waits for a weld's bead)
            if app.run_now("edit.undo", serde_json::json!({})).is_ok() {
                undo = UndoClass::Document;
            }
        }
        ("status", "save") => {
            let offered = app.offers_save_sc();
            app.status = None;
            app.status_save_sc = false;
            if offered {
                let name = app.session.save_as_name();
                crate::toolbar::save_as_named(app, &name, solidcraft_engine::io::DESIGN_EXT);
            }
        }
        ("status", "make_driving") => match crate::dim_view::DrivingOffer::accept(app) {
            Ok(()) => undo = UndoClass::Document,
            Err(error) => app.set_status(error, true),
        },
        ("status", "use_rebuilt") => {
            let offered = app.offers_rebuilt();
            app.status = None;
            app.status_use_rebuilt = false;
            let bodies = std::mem::take(&mut app.status_rebuilt_bodies);
            let params = if bodies.is_empty() { serde_json::json!({}) } else { serde_json::json!({ "bodies": bodies }) };
            if offered && app.run_heavy("timeline.use_rebuilt", params).is_ok() {
                undo = UndoClass::Document;
            }
        }
        ("status", "report") => {
            crate::notice_host::report_status(app);
        }
        ("status", "dismiss") => {
            app.status = None;
            app.status_action = None;
            app.status_undo = false;
            app.status_save_sc = false;
            app.status_use_rebuilt = false;
            app.status_refused_mesh = None;
            app.status_sticky_at = None;
        }
        ("other_projection", "dismiss") => crate::drawing_workspace::close_projection_notice(app, id.as_str()),
        ("placement", "dismiss") => app.notice_frame.dismissed_placement = Some(id.clone()),
        ("computing", "dismiss") => app.notice_frame.dismissed_computing = Some(id.clone()),
        ("computing", "cancel") => {
            app.cancel_computing();
        }
        ("sketch_finish", "edit" | "dismiss") => {
            if let Some(event) = app.sketch_notices.take(app.session.uid, id)
                && button == "edit"
            {
                crate::sketch_view::reopen_finished(app, event);
            }
        }
        ("meshing", "dismiss") => app.notice_frame.dismissed_meshing = Some(id.clone()),
        ("returned", "undo" | "dismiss") => crate::view_windows::respond_returned(app, button == "undo"),
        _ => return Outcome::default(),
    }
    Outcome { undo, ..Default::default() }
}
