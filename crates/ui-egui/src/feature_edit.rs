//! Prepare the original and rollback models when transferring a sketch's history marker.

use solidcraft_engine::Session;

use crate::SolveApp;

pub(crate) struct PendingFeatureEdit {
    source: Session,
    done: std::sync::mpsc::Receiver<Result<(Session, Session), String>>,
    feature: Option<u64>,
    next_command: Option<String>,
    pub(crate) marker: Option<usize>,
    pub(crate) started: f64,
}

impl PendingFeatureEdit {
    pub(crate) fn cancel(&mut self) {
        self.feature = None;
        self.next_command = None;
    }

    /// The feature whose editor this prepares, until the preparation is cancelled.
    pub(crate) fn feature(&self) -> Option<u64> {
        self.feature
    }

    /// Whether the editor still opens once ready (not cancelled).
    pub(crate) fn opens(&self) -> bool {
        self.feature.is_some()
    }

    pub(crate) fn then_start(&mut self, command: &str) {
        self.cancel();
        self.next_command = Some(command.to_owned());
    }

    fn result(&self) -> Option<Result<(Session, Session), String>> {
        match self.done.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err("feature editor preparation ended without a result".into())),
        }
    }
}

impl SolveApp {
    /// A face of `body` double-clicked in the view at `point`: the dialog of the feature that made
    /// it opens, as a double-click on that feature's row does (a fillet's or chamfer's arrow sits
    /// by the face clicked). A face of a component other than the active one, or one no feature
    /// made (imported or lost), leaves everything as it was. Whether an editor was started.
    pub(crate) fn edit_feature_of_face(&mut self, body: &str, index: usize, point: cad_values::Vec3) -> bool {
        if self.pending_feature_edit.is_some() {
            return false;
        }
        let component = self.session.world_state().ok().and_then(|st| st.body(body).map(|b| b.component));
        if component != Some(self.session.active_component) {
            return false;
        }
        // Another placement of the component than the active one is activated first, not edited.
        if let Some(path) = self.session.active_occurrence_path.clone()
            && self.session.occurrence_bodies(&path, true).is_ok_and(|bodies| !bodies.iter().any(|b| b == body))
        {
            return false;
        }
        // The pick is in the world, the history's meshes in the component's own frame: a point of
        // a placed occurrence is taken back through where it is shown (a move not captured yet
        // included) first.
        let path = self.session.active_occurrence_path.clone().unwrap_or_else(|| self.session.doc.first_path(self.session.active_component));
        let at = self
            .session
            .occurrence_placement(&path)
            .ok()
            .and_then(|placed| solidcraft_engine::doc::mat_inverse(&placed.world))
            .map_or(point, |to_model| solidcraft_engine::doc::apply_point(&to_model, point));
        let Some(feature) =
            crate::dialogs::blend_feature(&self.session, body, index).or_else(|| crate::dialogs::feature_of_face(&self.session, body, index, at))
        else {
            return false;
        };
        // An imported body has no editor of its own: nothing to open.
        if self.session.doc.feature(feature).is_none_or(|f| {
            matches!(f.kind, solidcraft_engine::doc::FeatureKind::Import { .. } | solidcraft_engine::doc::FeatureKind::MeshImport { .. })
        }) {
            return false;
        }
        self.edit_feature_at(feature, Some(point));
        true
    }

    /// Construction plane, axis or point `id` double-clicked in the view: its editor opens, as a
    /// double-click on its History row does. One of a component other than the active one, or
    /// another kind of feature, leaves everything as it was. Whether an editor was started.
    pub(crate) fn edit_construction(&mut self, id: u64) -> bool {
        use solidcraft_engine::doc::FeatureKind;
        if self.pending_feature_edit.is_some() {
            return false;
        }
        let Some(f) = self.session.doc.feature(id) else { return false };
        if f.component != self.session.active_component
            || !matches!(f.kind, FeatureKind::ConstructionPlane { .. } | FeatureKind::ConstructionAxis { .. } | FeatureKind::ConstructionPoint { .. })
        {
            return false;
        }
        self.edit_feature(id);
        true
    }

    pub(crate) fn prepare_feature_edit(&mut self, feature: u64, index: usize, marker: Option<usize>) {
        let source = self.session.scratch();
        let mut original = source.scratch();
        let quality = solidcraft_engine::doc::display_quality::DisplayQuality::parse(&self.preferences.display_quality).unwrap_or_default();
        let compute = move || {
            let params = marker.map(|position| serde_json::json!({"position": position})).unwrap_or_else(|| serde_json::json!({}));
            original.execute("timeline.roll_to", &params).map_err(|error| error.to_string())?;
            let mut rolled = original.scratch();
            rolled.execute("timeline.roll_to", &serde_json::json!({"position": index})).map_err(|error| error.to_string())?;
            original.world_state().map_err(|error| error.to_string())?.warm_display_at(quality, || true);
            rolled.world_state().map_err(|error| error.to_string())?.warm_display_at(quality, || true);
            Ok((original, rolled))
        };
        let (tx, done) = std::sync::mpsc::channel();
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(error) = solidcraft_engine::kernel::kernel_thread("feature edit").spawn(move || {
            let _ = tx.send(compute());
        }) {
            self.set_localized_status(tr!(self, "feature_edit.failed", error = &error.to_string()), true);
            return;
        }
        #[cfg(target_arch = "wasm32")]
        let _ = tx.send(compute());
        self.pending_feature_edit =
            Some(PendingFeatureEdit { source, done, feature: Some(feature), next_command: None, marker, started: crate::now_ms() });
    }

    pub(crate) fn poll_feature_edit(&mut self, ctx: &egui::Context) {
        // A tab switch cancels opening the editor, but its original model still belongs
        // to that design. Finish its guarded restoration in its own inactive slot.
        let mut finished_background = false;
        for slot in self.docs.background_mut() {
            let Some(pending) = slot.pending_feature_edit.take() else { continue };
            match pending.result() {
                None => {
                    slot.pending_feature_edit = Some(pending);
                    ctx.request_repaint_after(std::time::Duration::from_millis(16));
                }
                Some(Ok((original, _))) => {
                    let _ = slot.session.restore_editor(&pending.source, original);
                    finished_background = true;
                }
                Some(Err(_)) => {
                    finished_background = true;
                }
            }
        }
        if finished_background {
            crate::documents::release_idle_background_forms(self);
        }
        let Some(mut pending) = self.pending_feature_edit.take() else { return };
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.esc_handled = true;
            pending.cancel();
        }
        let Some(result) = pending.result() else {
            self.pending_feature_edit = Some(pending);
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
            return;
        };
        use crate::operations::{Outcome, ended};
        match result {
            Ok((original, rolled)) => {
                // A stale result is discarded, never restarted against a newer design.
                // Adoption preserves the live history stacks and current selection.
                // Parameters changed meanwhile go into the design the editor opens on (#38464).
                // Their undo steps were taken before its rollback, on the whole design: they stay.
                let changed = !std::sync::Arc::ptr_eq(&self.session.doc, &pending.source.doc);
                let history = changed.then(|| (self.session.undo.clone(), self.session.redo.clone()));
                let prepared = self.session.with_changed_parameters(&pending.source, original).and_then(|original| {
                    let restore = if pending.feature.is_some() { rolled } else { original.scratch() };
                    self.session.restore_editor(&pending.source, restore).map(|()| original)
                });
                let original = match prepared {
                    Ok(original) => original,
                    Err(error) => {
                        ended(self, "feature_edit", Outcome::Failed(error.to_string()));
                        self.set_status(error.to_string(), true);
                        return;
                    }
                };
                if let Some((undo, redo)) = history {
                    (self.session.undo, self.session.redo) = (undo, redo);
                }
                ended(self, "feature_edit", if pending.opens() { Outcome::Done } else { Outcome::Cancelled });
                if let Some(feature) = pending.feature {
                    self.open_feature_edit(feature, pending.marker, original);
                } else if let Some(command) = pending.next_command {
                    self.start(&command);
                }
            }
            Err(error) => {
                ended(self, "feature_edit", Outcome::Failed(error.clone()));
                self.set_status(error, true);
            }
        }
    }
}
