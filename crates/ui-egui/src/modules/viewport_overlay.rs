use super::notices::message;
use crate::SolveApp;
use crate::ui_intent::*;

pub(crate) struct ViewportOverlay(ModuleId);

impl ViewportOverlay {
    pub(super) fn new() -> Result<Self, IdError> {
        Ok(Self(ModuleId::new("viewport_overlay")?))
    }
}

fn anchored(id: NodeId, kind: NodeKind, corner: Corner) -> Node {
    Node { id, kind, hints: Hints { anchor: Some(Anchor::Viewport(corner)), ..Default::default() } }
}

pub(crate) fn gpu_note(app: &SolveApp) -> Option<Node> {
    if app.viewport.gpu.is_some() {
        return None;
    }
    let (key, label) = if app.viewport.gpu_unavailable {
        ("unavailable", "starting.view_unavailable")
    } else if app.viewport.gpu_preparing {
        ("preparing", "starting.view")
    } else {
        return None;
    };
    Some(anchored(
        NodeId::new(format!("viewport_overlay/{key}")).ok()?,
        NodeKind::Text { role: TextRole::Note, text: message(label) },
        Corner::Centre,
    ))
}

pub(crate) fn placement_note(app: &SolveApp) -> Option<Node> {
    if crate::viewport::joint_motions::world(app).is_some() {
        return None;
    }
    let why = crate::open_meshing::placement_error(&app.session)?;
    let mut node = anchored(
        NodeId::new("viewport_overlay/placement").ok()?,
        NodeKind::Text { role: TextRole::Note, text: Text::User(format!("The model cannot be placed: {why}")) },
        Corner::BottomCentre,
    );
    node.hints.tint = Some(Tint(AccentRamp("error".into())));
    Some(node)
}

pub(crate) fn status_node(id: &str, label: Text, value: Text, attention: bool, fixture: bool) -> Option<Node> {
    let source = if fixture { "fixture" } else { "status" };
    let id = NodeId::new(format!("viewport_overlay/{source}/{}", id.to_ascii_lowercase())).ok()?;
    Some(anchored(id, NodeKind::StatusItem { label, value, severity: if attention { Severity::Warning } else { Severity::Info } }, Corner::TopCentre))
}

impl Module<SolveApp> for ViewportOverlay {
    fn id(&self) -> &ModuleId {
        &self.0
    }
    fn role(&self) -> Role {
        Role::ViewportOverlay
    }
    fn instance(&self) -> InstanceEpoch {
        InstanceEpoch { module: self.0.to_string(), instance: 0 }
    }
    fn describe(&self, app: &SolveApp) -> Node {
        let mut children: Vec<_> = gpu_note(app).into_iter().chain(placement_note(app)).collect();
        children.extend(crate::viewport_status::described(app));
        children.extend(crate::viewport_status_fixture::described(app));
        Node {
            id: self.0.as_node_id().clone(),
            kind: NodeKind::Group { purpose: GroupPurpose::Section, label: None, children },
            hints: Default::default(),
        }
    }
    fn handle(&mut self, _: &mut SolveApp, _: Intent) -> Outcome {
        Outcome::default()
    }
}
