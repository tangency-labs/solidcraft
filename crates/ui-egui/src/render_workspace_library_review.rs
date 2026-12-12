//! Captured review plans. Preparing/closing never mutates the design.
use super::*;

#[derive(Clone, Debug)]
pub(in crate::render_workspace) enum Apply {
    Command { id: String, params: Value },
    Maps { id: String, target: materials::Target, plane: String, scale: f64, rotation_rad: f64 },
    Quality(Value),
    Physical(Value),
}

#[derive(Clone, Debug)]
pub(in crate::render_workspace) struct Draft {
    pub variant: &'static str,
    pub name: String,
    pub plan: Value,
    pub action: Apply,
    pub acknowledged: bool,
    pub bounds: bool,
    pub emitters_only: bool,
    pub enable_indirect: bool,
    pub center: [f64; 3],
    pub extent: f64,
    revision: u64,
    document: Weak<Document>,
    snapshot: Value,
    shot: String,
    method: ImageMethod,
}

impl Draft {
    fn current(&self, app: &SolveApp) -> bool {
        self.revision == app.session.revision
            && self.shot == app.render_workspace.view.name
            && self.method == app.render_workspace.view.method
            && Weak::ptr_eq(&self.document, &Arc::downgrade(&app.session.doc))
            && patch(app).ok().as_ref() == Some(&self.snapshot)
    }
}

pub(in crate::render_workspace) fn open(app: &mut SolveApp, variant: &'static str, name: String, plan: Value, action: Apply) -> Result<(), String> {
    let snapshot = patch(app)?;
    app.render_workspace.view.library.review = Some(Draft {
        variant,
        name,
        plan,
        action,
        acknowledged: false,
        bounds: true,
        emitters_only: false,
        enable_indirect: false,
        center: [0.0; 3],
        extent: 1000.0,
        revision: app.session.revision,
        document: Arc::downgrade(&app.session.doc),
        snapshot,
        shot: app.render_workspace.view.name.clone(),
        method: app.render_workspace.view.method,
    });
    Ok(())
}

pub(in crate::render_workspace) fn quality(app: &mut SolveApp, id: &str) -> Result<(), String> {
    if app.render_workspace.view.method != ImageMethod::GpuRaytrace {
        return Err(tr!(app, "render.stage_panels.gpu_required").into());
    }
    let plan = app.run("render.quality.prepare", json!({"id":id,"variant":"fixed_samples_png","acknowledge_omissions":true}))?;
    open(app, "quality", plan["name"].as_str().unwrap_or(id).into(), plan.clone(), Apply::Quality(plan))
}

pub(in crate::render_workspace) fn light(app: &mut SolveApp, view: &View, id: &str) -> Result<(), String> {
    if let Some(reason) = selected_light_reason(app, view) {
        return Err(reason);
    }
    let mut set = patch(app)?;
    if matches!(view.kind.as_str(), "native_scenes" | "rigs" | "hdr")
        && (app.session.doc.render.setups.contains_key(&app.render_workspace.view.name)
            || (app.render_workspace.view.method == ImageMethod::CpuRaytrace && view.kind != "hdr"))
    {
        // A lighting transaction preserves the saved shot camera; viewport
        // navigation is not an implicit camera-save action.
        if let Some(fields) = set.as_object_mut() {
            fields.remove("camera");
        }
    }
    let name = app.render_workspace.view.name.clone();
    let label = view.details.as_ref().and_then(|d| d["resource"]["name"].as_str()).unwrap_or(id).to_string();
    match view.kind.as_str() {
        "native_scenes" => {
            let mut params = json!({"id":id,"name":name,"set":set,"expected_revision":app.session.revision});
            let plan = app.run("render.preset.resolve", params.clone())?;
            params["replace_lighting_and_environment"] = json!(true);
            params["replace_stage"] = json!(true);
            open(app, "studio", label, plan, Apply::Command { id: "render.preset.apply".into(), params })
        }
        "hdr" => open(
            app,
            "environment",
            label,
            view.details.clone().unwrap_or_default(),
            Apply::Command {
                id: "render.library.environment.apply".into(),
                params: json!({"id":id,"name":name,"set":set,"replace_environment":true}),
            },
        ),
        "rigs" => {
            let rig = json!({"id":id,"variant":"complete","center_mm":view.center,"subject_extent_mm":view.extent});
            let mut prepare = rig.clone();
            if app.render_workspace.view.method == ImageMethod::CpuRaytrace {
                prepare["name"] = json!(name);
                prepare["set"] = set.clone();
            }
            let plan = app.run("render.library.studio.prepare", prepare)?;
            open(
                app,
                "rig",
                label,
                plan,
                Apply::Command {
                    id: "render.library.studio.apply".into(),
                    params: json!({"rig":rig,"name":name,"set":set,"expected_revision":app.session.revision,"replace_lighting_and_environment":true,"replace_stage":true}),
                },
            )?;
            if let Some(draft) = &mut app.render_workspace.view.library.review {
                draft.center = view.center;
                draft.extent = view.extent;
            }
            Ok(())
        }
        _ => Err(tr!(app, "render.library_specification_only").into()),
    }
}

#[cfg(test)]
pub(in crate::render_workspace) fn command(app: &mut SolveApp, id: &str, params: Value) {
    let result = open(app, "stage", tr!(app, "render.passive_stage").into(), Value::Null, Apply::Command { id: id.into(), params });
    if let Err(error) = result {
        app.set_status(error, true);
    }
}

fn apply(app: &mut SolveApp, draft: &mut Draft) -> Result<(), String> {
    if !draft.current(app) || !draft.acknowledged {
        return Err(tr!(app, "render.review_stale").into());
    }
    match &mut draft.action {
        Apply::Command { id, params } => {
            if draft.variant == "rig" {
                params["rig"]["center_mm"] = json!(draft.center);
                params["rig"]["subject_extent_mm"] = json!(draft.extent);
                params["rig"]["variant"] = json!(if draft.emitters_only { "emitters_only" } else { "complete" });
                let mut prepare = params["rig"].clone();
                if draft.method == ImageMethod::CpuRaytrace {
                    prepare["name"] = params["name"].clone();
                    prepare["set"] = params["set"].clone();
                    prepare["enable_indirect"] = json!(draft.enable_indirect);
                    params["enable_indirect"] = json!(draft.enable_indirect);
                }
                app.run("render.library.studio.prepare", prepare)?;
            }
            #[cfg(not(target_arch = "wasm32"))]
            let automatic_environment =
                id.as_str() == "render.preset.apply" && super::super::penumbra::can_keep_native_environment(app, &params["id"]);
            app.run(id, params.clone())?;
            if id.as_str() != "render.library.appearance.apply" {
                setups::load(app);
                #[cfg(not(target_arch = "wasm32"))]
                if automatic_environment {
                    super::super::penumbra::remember_native_environment(app);
                }
            }
        }
        Apply::Maps { id, target, plane, scale, rotation_rad } => {
            materials::install_library_surface(app, id, target.clone(), plane, *scale, *rotation_rad)?
        }
        Apply::Quality(plan) => super::super::inspector::apply_quality_transaction(app, plan)?,
        Apply::Physical(_) => {}
    }
    Ok(())
}

pub(in crate::render_workspace) fn dialog(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut draft) = app.render_workspace.view.library.review.take() else { return };
    let current = draft.current(app);
    let title = app.tr_by_id(&format!("render.stage_panels.review_{}", draft.variant)).to_string();
    let subtitle = if draft.variant == "rig" {
        let emitters = draft.plan["lighting"]["area_lights"].as_array().map_or(0, Vec::len) + usize::from(!draft.plan["lighting"]["sun"].is_null());
        let cards = draft.plan["stage"].as_array().map_or(0, Vec::len);
        tr!("render.stage_panels.rig_summary", emitters = &emitters.to_string(), cards = &cards.to_string())
    } else {
        app.tr_by_id(&format!("render.stage_panels.subtitle_{}", draft.variant)).to_string()
    };
    let replaces = app.tr_by_id(&format!("render.stage_panels.replaces_{}", draft.variant)).to_string();
    let kept = (if draft.variant == "quality" { tr!(app, "render.stage_panels.kept_quality") } else { tr!(app, "render.stage_panels.kept_fields") })
        .to_string();
    let acknowledgement = app
        .tr_by_id(match draft.variant {
            "studio" => "render.stage_panels.studio_ack",
            "rig" => "render.library_replace_studio",
            "physical" => "render.physical_acknowledge",
            "quality" => "render.stage_panels.quality_ack",
            "stage" => "render.replace_ground",
            _ => "render.stage_panels.acknowledge",
        })
        .to_string();
    let needs_indirect = draft.plan["requires_indirect"] == true;
    let apply_label = app
        .tr_by_id(if needs_indirect {
            "render.cpu_studio_enable_apply"
        } else {
            match draft.variant {
                "studio" => "render.stage_panels.apply_studio",
                "rig" => "render.stage_panels.fit_save",
                "physical" => "ui.close",
                "quality" => "render.stage_panels.use_budget",
                _ => "render.stage_panels.apply",
            }
        })
        .to_string();
    let physical_notice = tr!(app, "render.physical_plan_only").to_string();
    let review = ui_kit::ReviewAndApply {
        title: &title,
        name: &draft.name,
        subtitle: &subtitle,
        replaces_label: tr!("render.stage_panels.replaces"),
        replaces: &replaces,
        kept_label: tr!("render.stage_panels.kept"),
        kept: &kept,
        acknowledgement: &acknowledgement,
        acknowledge_handle: "render:review:acknowledge",
        apply: &apply_label,
        secondary: (draft.variant == "physical").then(|| tr!("render.physical_copy_plan")),
        notice: (draft.variant == "physical").then_some(physical_notice.as_str()),
    };
    let can_apply = current && (!needs_indirect || draft.enable_indirect);
    let (closed, answer) = review.show(ctx, can_apply, &mut draft.acknowledged, |ui| {
        if !current {
            ui_kit::text(ui, tr!(app, "render.review_stale"), ui_kit::Text::Error("review:stale"));
        }
        if needs_indirect {
            ui_kit::text(ui, tr!(app, "render.cpu_studio_indirect_help"), ui_kit::Text::Note("review:cpu-indirect"));
            let response = ui_kit::checkbox(ui, tr!(app, "render.cpu_studio_enable"), &mut draft.enable_indirect);
            crate::scenario::publish_target("render:review:enable-indirect", response.rect);
        }
        match draft.variant {
            "rig" => {
                let mut changed = false;
                ui_kit::row(ui, tr!(app, "render.stage_panels.centre"), |ui| {
                    ui.horizontal(|ui| {
                        for (axis, coordinate) in draft.center.iter_mut().enumerate() {
                            let field = ui_kit::number_field(ui, coordinate, -1e12..=1e12, 1.0, " mm");
                            changed |= field.changed();
                            crate::scenario::publish_target(&format!("render:review:center:{axis}"), field.rect);
                        }
                    });
                });
                ui_kit::row(ui, tr!(app, "render.stage_panels.extent"), |ui| {
                    let field = ui_kit::number_field(ui, &mut draft.extent, 0.001..=1e6, 1.0, " mm");
                    changed |= field.changed();
                    crate::scenario::publish_target("render:review:extent", field.rect);
                });
                let bounds = ui_kit::checkbox(ui, tr!(app, "render.stage_panels.captured_bounds"), &mut draft.bounds);
                crate::scenario::publish_target("render:review:bounds", bounds.rect);
                if bounds.changed() && draft.bounds {
                    let mut targets = View::default();
                    if let Err(error) = refresh_targets(app, &mut targets) {
                        app.set_status(error, true);
                    }
                    draft.center = targets.center;
                    draft.extent = targets.extent;
                }
                if changed {
                    draft.bounds = false;
                }
                let omit = ui_kit::checkbox(ui, tr!(app, "render.library_emitters_only_ack"), &mut draft.emitters_only);
                crate::scenario::publish_target("render:review:emitters-only", omit.rect);
            }
            "quality" => {
                ui_kit::text(ui, tr!(app, "render.quality_projection_help"), ui_kit::Text::Note("review:quality"));
                ui_kit::row(ui, tr!(app, "render.stage_panels.projects"), |ui| {
                    ui_kit::text(
                        ui,
                        &format!(
                            "{} × {} · {} spp · {} {}",
                            draft.plan["settings"]["width"],
                            draft.plan["settings"]["height"],
                            draft.plan["gpu_options"]["samples"],
                            tr!(app, "render.stage_panels.depth"),
                            draft.plan["gpu_options"]["max_depth"]
                        ),
                        ui_kit::Text::Inline,
                    );
                });
                ui_kit::row(ui, tr!(app, "render.children.seed"), |ui| {
                    ui_kit::text(ui, &draft.plan["gpu_options"]["seed"].to_string(), ui_kit::Text::Inline);
                });
                let denoise = if draft.plan["gpu_options"]["denoise"] == true { "render.quality_denoise_on" } else { "render.quality_denoise_off" };
                ui_kit::text(ui, app.tr_by_id(denoise), ui_kit::Text::Inline);
                ui_kit::text(ui, tr!(app, "render.stage_panels.omits"), ui_kit::Text::Note("review:omits"));
                ui_kit::text(ui, tr!(app, "render.stage_panels.quality_omissions"), ui_kit::Text::Note("review:omissions"));
            }
            "physical" => {
                ui_kit::row(ui, tr!(app, "render.stage_panels.reference"), |ui| {
                    ui_kit::text(ui, &draft.name, ui_kit::Text::Inline);
                });
                let count = draft.plan["extended_profile"]["properties"].as_array().map_or(0, Vec::len);
                let candidates = tr!("render.stage_panels.candidate_summary", count = &count.to_string());
                ui_kit::text(ui, &candidates, ui_kit::Text::Note("review:candidates"));
                ui_kit::text(ui, tr!(app, "render.stage_panels.partial_reference"), ui_kit::Text::Note("review:partial"));
            }
            _ => {}
        }
    });
    if answer == ui_kit::Action::Apply
        && let Apply::Physical(plan) = &draft.action
    {
        ctx.copy_text(serde_json::to_string_pretty(plan).unwrap_or_default());
    }
    if answer == ui_kit::Action::Ok {
        if let Err(error) = apply(app, &mut draft) {
            app.set_status(error, true);
            draft.acknowledged = false;
            app.render_workspace.view.library.review = Some(draft);
        }
    } else if !closed && answer != ui_kit::Action::Cancel {
        app.render_workspace.view.library.review = Some(draft);
    }
}

#[derive(Clone, Debug)]
pub(in crate::render_workspace) struct Removal {
    command: String,
    params: Value,
    revision: u64,
    document: Weak<Document>,
}
#[cfg(test)]
pub(in crate::render_workspace) fn remove(app: &mut SolveApp, command: &str, params: Value) {
    app.render_workspace.view.library.removal =
        Some(Removal { command: command.into(), params, revision: app.session.revision, document: Arc::downgrade(&app.session.doc) });
}
pub(in crate::render_workspace) fn confirmation(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(pending) = app.render_workspace.view.library.removal.take() else { return };
    if pending.revision != app.session.revision || !Weak::ptr_eq(&pending.document, &Arc::downgrade(&app.session.doc)) {
        return;
    }
    let stage = pending.command == "render.stage.clear";
    let title =
        (if stage { tr!(app, "render.stage_panels.remove_stage_title") } else { tr!(app, "render.stage_panels.remove_optics_title") }).to_string();
    let message =
        (if stage { tr!(app, "render.stage_panels.remove_stage_help") } else { tr!(app, "render.stage_panels.remove_optics_help") }).to_string();
    let label = (if stage { tr!(app, "render.stage_panels.remove_stage") } else { tr!(app, "render.stage_panels.remove_optics") }).to_string();
    let (closed, answer) = ui_kit::Confirm::new(egui::Id::unique("render_resource_removal"), "delete", &title)
        .tone(ui_kit::Tone::Danger)
        .actions(&label, tr!(app, "render.stage_panels.keep"), None)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &message, ui_kit::Text::Note("remove:message"));
        });
    if answer == ui_kit::Action::Ok {
        match app.run(&pending.command, pending.params) {
            Ok(_) => setups::load(app),
            Err(error) => app.set_status(error, true),
        }
    } else if !closed && answer != ui_kit::Action::Cancel {
        app.render_workspace.view.library.removal = Some(pending);
    }
}
