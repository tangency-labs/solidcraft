//! Export…, Save As Mesh and Send to Slicer. Every menu that has them asks here what they take, so
//! the three never disagree, whatever kind of row the menu is for (#45414).

use std::collections::HashSet;

use serde_json::{Value, json};
use solidcraft_engine::Sel;

use super::{Item, Target, act, component_bodies, group, sel_bodies};
use crate::SolveApp;

/// The rows, in the order a flyout lists them.
const ROWS: [(&str, &str); 3] = [("ui.export", "Export…"), ("ui.saveMesh", "Save As Mesh"), ("ui.sendToSlicer", "Send to Slicer")];

/// What the export rows of a menu take.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Taken {
    /// The bodies, by the names the view gives them, each once.
    bodies: Vec<String>,
    /// The component, when it is one alone: `{component}` in the file name. 0 is the whole design.
    component: Option<u64>,
    /// What the file is called, where that isn't up to the bodies.
    name: Option<String>,
}

impl Taken {
    fn bodies(bodies: impl IntoIterator<Item = String>) -> Self {
        let mut seen = HashSet::new();
        Taken { bodies: bodies.into_iter().filter(|b| seen.insert(b.clone())).collect(), ..Self::default() }
    }

    /// The whole design, with every placement's bodies.
    fn design(app: &SolveApp) -> Self {
        Taken { component: Some(0), ..Self::bodies(crate::browser::bodies_of_component(app, 0)) }
    }

    /// A row that stands for several bodies under a name of its own: a group, a folder, a saved
    /// selection.
    pub(crate) fn named(name: &str, bodies: impl IntoIterator<Item = String>) -> Self {
        Taken { name: Some(name.to_owned()), ..Self::bodies(bodies) }
    }

    /// The Bodies folder that lists `bodies`, of a placed `component` or of the design (0). One
    /// body alone names the file itself.
    pub(crate) fn folder(app: &SolveApp, component: u64, bodies: Vec<String>) -> Self {
        let doc = &app.session.doc;
        let name = doc.components.iter().find(|c| c.id == component && component != 0).map_or(&doc.name, |c| &c.name);
        if bodies.len() == 1 { Self::bodies(bodies) } else { Self::named(name, bodies) }
    }

    /// The bodies and components the saved selection `name` holds.
    pub(crate) fn saved_selection(app: &SolveApp, name: &str) -> Self {
        Self::named(name, app.session.named_selection_parts(name).iter().flat_map(|part| bodies_of(app, part)))
    }

    /// The body, placement or component `target`, or the whole selection when the row is one of
    /// several selected ones. In the view it is always the selection.
    pub(crate) fn of(app: &SolveApp, target: &Target) -> Self {
        let selection = Selected::now(app);
        if matches!(target, Target::Viewport) || (selection.rows() > 1 && selection.has(target)) {
            return selection.taken(app);
        }
        match target {
            Target::Body { name } => Self::bodies([name.clone()]),
            Target::Occurrence { path } => placement(app, path),
            Target::Component { id: 0 } => Self::design(app),
            Target::Component { id } => Taken { component: Some(*id), ..Self::bodies(component_bodies(app, *id)) },
            _ => Self::default(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    fn params(&self, export: bool) -> Value {
        // The whole design names no bodies: it writes what File › Export does (#31156).
        let mut p = json!({ "bodies": if export && self.component == Some(0) { &[] } else { self.bodies.as_slice() } });
        if let Some(component) = self.component.filter(|_| export) {
            p["component"] = json!(component);
        }
        if let Some(name) = &self.name {
            p["name"] = json!(name);
        }
        p
    }

    /// Point `item` at these bodies if it is one of the export rows, greyed out without any.
    pub(crate) fn aim(&self, app: &SolveApp, item: &mut Item) {
        if ROWS.iter().any(|(id, _)| *id == item.id) {
            item.params = Some(self.params(item.id == "ui.export"));
            item.enabled = !self.is_empty() && (item.id != "ui.sendToSlicer" || crate::dialogs_save_mesh::available(app));
        }
    }

    /// The flyout with the three rows.
    pub(crate) fn flyout(&self, app: &SolveApp) -> Item {
        let rows = ROWS.map(|(id, label)| {
            let mut row = act(id, label, "export");
            self.aim(app, &mut row);
            row
        });
        group("Export", "export", rows.into())
    }
}

/// The selected rows that stand for bodies.
struct Selected {
    /// Bodies and placements, in the order they were selected.
    parts: Vec<Sel>,
    /// Components picked in the Browser, the design (0) among them.
    components: Vec<u64>,
}

impl Selected {
    fn now(app: &SolveApp) -> Self {
        let parts = if app.session.all_bodies_selected() {
            sel_bodies(app).into_iter().map(|name| Sel::Body { name }).collect()
        } else {
            app.session.selection.iter().filter(|s| matches!(s, Sel::Body { .. } | Sel::Occurrence { .. })).cloned().collect()
        };
        Selected { parts, components: app.tree.picked_components.clone() }
    }

    fn rows(&self) -> usize {
        self.parts.len() + self.components.len()
    }

    fn has(&self, target: &Target) -> bool {
        match target {
            Target::Body { name } => self.parts.iter().any(|s| matches!(s, Sel::Body { name: n } if n == name)),
            Target::Occurrence { path } => self.parts.iter().any(|s| matches!(s, Sel::Occurrence { path: p } if p == path)),
            Target::Component { id } => self.components.contains(id),
            _ => false,
        }
    }

    fn taken(&self, app: &SolveApp) -> Taken {
        if self.components.contains(&0) {
            return Taken::design(app);
        }
        let components = self.components.iter().flat_map(|id| crate::browser::bodies_of_component(app, *id));
        let all = Taken::bodies(self.parts.iter().flat_map(|part| bodies_of(app, part)).chain(components));
        // Bodies and components together have no name in common but the design's.
        let body = self.parts.iter().any(|s| matches!(s, Sel::Body { .. }));
        let component = !self.components.is_empty() || self.parts.iter().any(|s| matches!(s, Sel::Occurrence { .. }));
        Taken { name: (body && component).then(|| app.session.doc.name.clone()), ..all }
    }
}

fn placement(app: &SolveApp, path: &[u64]) -> Taken {
    let component = app.session.occurrence_placement(path).ok().map(|p| p.component);
    Taken { component, ..Taken::bodies(app.session.occurrence_bodies(path, true).unwrap_or_default()) }
}

/// The bodies of a selected body or placement.
fn bodies_of(app: &SolveApp, part: &Sel) -> Vec<String> {
    match part {
        Sel::Body { name } => vec![name.clone()],
        Sel::Occurrence { path } => app.session.occurrence_bodies(path, true).unwrap_or_default(),
        _ => Vec::new(),
    }
}
