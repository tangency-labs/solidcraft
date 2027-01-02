//! Stable browser data, indexed once for an evaluated document and borrowed on redraw.
use super::*;
use solidcraft_engine::doc::{Document, ModelState};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Weak};

#[derive(Default)]
struct Component {
    definition: Option<usize>,
    first: Option<Vec<u64>>,
}

#[derive(Default)]
pub(super) struct Node {
    pub component: u64,
    pub occurrence: u64,
    pub name: String,
    pub label: String,
    pub key: String,
    pub tooltip: String,
    pub grounded: bool,
    /// A linked design placed it: it stays where that design has it.
    pub kept: bool,
    pub first: bool,
    /// A further placement of its component: the component's name and the placement path of its
    /// first placement (#21458).
    pub instance_of: Option<(String, String)>,
    pub children: Vec<Vec<u64>>,
    pub component_rows: Vec<ComponentRow>,
    pub(super) view: placement_order::View,
    pub component_top_order: Vec<solidcraft_engine::doc::BrowserEntry>,
    pub hover_bodies: Option<Vec<String>>,
    pub folders: [Option<Folder>; 3],
}

impl Node {
    pub(super) fn display_rows<'a>(&'a self, folder: Option<&'a ComponentGroup>) -> impl Iterator<Item = &'a ComponentRow> {
        let rows = folder.map_or(&self.component_rows, |g| &g.rows);
        self.view.rows(rows, folder.map(|g| g.id))
    }
}

/// A row in a component's placed children: a placement path, or a `"components"` browser group.
pub(super) enum ComponentRow {
    Placement(Vec<u64>),
    Group(ComponentGroup),
}

impl ComponentRow {
    pub fn count(&self) -> usize {
        match self {
            ComponentRow::Placement(_) => 1,
            ComponentRow::Group(g) => g.count,
        }
    }
}

pub(super) struct ComponentGroup {
    pub id: solidcraft_engine::doc::ids::ObjectId,
    pub key: String,
    pub label: String,
    /// How many placements it holds, groups inside it included.
    pub count: usize,
    pub rows: Vec<ComponentRow>,
}

fn collect_placements<'a>(rows: &'a [ComponentRow], out: &mut Vec<&'a [u64]>) {
    for r in rows {
        match r {
            ComponentRow::Placement(p) => out.push(p.as_slice()),
            ComponentRow::Group(g) => collect_placements(&g.rows, out),
        }
    }
}

impl ComponentGroup {
    pub fn placements(&self) -> Vec<&[u64]> {
        let mut all = Vec::new();
        collect_placements(&self.rows, &mut all);
        all
    }

    pub fn any_placement(&self, test: &impl Fn(&[u64]) -> bool) -> bool {
        self.rows.iter().any(|r| match r {
            ComponentRow::Placement(p) => test(p),
            ComponentRow::Group(g) => g.any_placement(test),
        })
    }

    pub fn any_group(&self, test: &impl Fn(solidcraft_engine::doc::ids::ObjectId) -> bool) -> bool {
        self.rows.iter().any(|r| match r {
            ComponentRow::Placement(_) => false,
            ComponentRow::Group(g) => test(g.id) || g.any_group(test),
        })
    }
}

fn arrange_components(
    doc: &Document,
    comp: u64,
    prefix: &str,
    children: &[Vec<u64>],
) -> (Vec<ComponentRow>, Vec<solidcraft_engine::doc::BrowserEntry>) {
    use solidcraft_engine::doc::BrowserEntry;
    let order = doc.ordered_entries(comp, "components", None);
    // With no groups or saved order, every child stays loose in document order.
    // Skip the string index and the pool of paths used to take children out of order.
    if order.is_empty() {
        let rows = children.iter().cloned().map(ComponentRow::Placement).collect();
        let top = children.iter().filter_map(|path| path.last().map(|id| BrowserEntry::Item(id.to_string()))).collect();
        return (rows, top);
    }
    let mut index: HashMap<String, usize> = HashMap::with_capacity(children.len());
    for (i, path) in children.iter().enumerate() {
        if let Some(id) = path.last() {
            index.entry(id.to_string()).or_insert(i);
        }
    }
    let mut pool: Vec<Option<Vec<u64>>> = children.iter().cloned().map(Some).collect();
    let mut take = |key: &str| index.get(key).and_then(|i| pool.get_mut(*i)?.take()).map(ComponentRow::Placement);
    fn build(
        doc: &Document,
        comp: u64,
        prefix: &str,
        id: solidcraft_engine::doc::ids::ObjectId,
        left: usize,
        take: &mut dyn FnMut(&str) -> Option<ComponentRow>,
    ) -> Option<ComponentGroup> {
        let g = doc.browser_group(id)?;
        let mut rows = Vec::new();
        for e in doc.ordered_entries(comp, "components", Some(id)) {
            match e {
                BrowserEntry::Item(k) => rows.extend(take(&k)),
                BrowserEntry::Group(c) if left > 0 => rows.extend(build(doc, comp, prefix, c, left - 1, take).map(ComponentRow::Group)),
                BrowserEntry::Group(_) => {}
            }
        }
        let count = rows.iter().map(ComponentRow::count).sum();
        Some(ComponentGroup { id, key: format!("{prefix}/g{id}"), label: g.name.clone(), count, rows })
    }
    // Groups first, so a placement inside a group is never also listed loose.
    let mut groups: HashMap<solidcraft_engine::doc::ids::ObjectId, ComponentGroup> = HashMap::new();
    for e in &order {
        if let BrowserEntry::Group(id) = e {
            groups.extend(build(doc, comp, prefix, *id, solidcraft_engine::doc::MAX_GROUP_NESTING, &mut take).map(|g| (*id, g)));
        }
    }
    let mut rows = Vec::new();
    for e in order {
        match e {
            BrowserEntry::Group(id) => rows.extend(groups.remove(&id).map(ComponentRow::Group)),
            BrowserEntry::Item(k) => rows.extend(take(&k)),
        }
    }
    rows.extend(pool.into_iter().flatten().map(ComponentRow::Placement));
    let top_order = rows
        .iter()
        .filter_map(|r| match r {
            ComponentRow::Placement(p) => p.last().map(|id| BrowserEntry::Item(id.to_string())),
            ComponentRow::Group(g) => Some(BrowserEntry::Group(g.id)),
        })
        .collect();
    (rows, top_order)
}

#[test]
fn component_rows_keep_placement_paths_and_follow_saved_groups() {
    use solidcraft_engine::doc::{BrowserEntry, BrowserGroup, ids::ObjectId};
    let mut doc = Document::new("assembly");
    let children = vec![vec![8, 31], vec![8, 12], vec![8, 17]];
    let (rows, top) = arrange_components(&doc, 4, "test", &children);
    let mut paths = Vec::new();
    collect_placements(&rows, &mut paths);
    assert_eq!(paths, children);
    let item = BrowserEntry::item;
    assert_eq!(top, vec![item("31"), item("12"), item("17")]);

    let id = ObjectId::numbered(22);
    doc.browser_groups.push(BrowserGroup { id, component: 4, folder: "components".into(), items: vec![item("12")], ..Default::default() });
    let (rows, top) = arrange_components(&doc, 4, "test", &children);
    assert_eq!(top, vec![BrowserEntry::Group(id), item("31"), item("17")]);
    let mut paths = Vec::new();
    collect_placements(&rows, &mut paths);
    assert_eq!(paths, [&children[1], &children[0], &children[2]]);

    doc.browser_groups.clear();
    doc.browser_order.insert("4/components".into(), vec![item("17"), item("12"), item("99")]);
    let (_, top) = arrange_components(&doc, 4, "test", &children);
    assert_eq!(top, vec![item("17"), item("12"), item("31")]);
}

/// A row of a folder or group: an item, or a group with its own rows.
pub(super) enum Row {
    Item(Box<Entry>),
    Group(Group),
}

impl Row {
    pub fn count(&self) -> usize {
        match self {
            Row::Item(_) => 1,
            Row::Group(g) => g.count,
        }
    }
}

pub(super) struct Group {
    pub id: solidcraft_engine::doc::ids::ObjectId,
    pub key: String,
    pub label: String,
    /// How many items it holds, groups inside it included.
    pub count: usize,
    pub rows: Vec<Row>,
}

fn collect<'a>(rows: &'a [Row], out: &mut Vec<&'a Entry>) {
    for r in rows {
        match r {
            Row::Item(e) => out.push(e),
            Row::Group(g) => collect(&g.rows, out),
        }
    }
}

impl Group {
    /// Everything in the group, groups inside it included, in display order.
    pub fn entries(&self) -> Vec<&Entry> {
        let mut all = Vec::new();
        collect(&self.rows, &mut all);
        all
    }

    /// Does `test` hold for anything in the group, groups inside it included? Allocates nothing:
    /// a search asks this of a group each frame.
    pub fn any_entry(&self, test: &impl Fn(&Entry) -> bool) -> bool {
        self.rows.iter().any(|r| match r {
            Row::Item(e) => test(e),
            Row::Group(g) => g.any_entry(test),
        })
    }

    /// Does `test` hold for any subgroup inside this group (at any nesting depth)?
    pub fn any_group(&self, test: &impl Fn(solidcraft_engine::doc::ids::ObjectId) -> bool) -> bool {
        self.rows.iter().any(|r| match r {
            Row::Item(_) => false,
            Row::Group(g) => test(g.id) || g.any_group(test),
        })
    }
}

#[derive(Default)]
pub(super) struct Folder {
    pub key: String,
    pub rows: Vec<Row>,
    /// The top-level rows as drawn: the order a drop among them keeps.
    pub top_order: Vec<solidcraft_engine::doc::BrowserEntry>,
    /// How many items the folder holds, groups included.
    pub count: usize,
}

impl Folder {
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        let mut all = Vec::new();
        collect(&self.rows, &mut all);
        all.into_iter()
    }
}

#[derive(Default)]
pub(super) struct Cache {
    doc: Weak<Document>,
    model: Weak<ModelState>,
    sketch: Option<u64>,
    /// The Form feature open in Form mode, whose bodies read "(editing)".
    form: Option<u64>,
    colors: [Color32; 2],
    /// The interface language the defect tips are worded in.
    language: &'static str,
    components: BTreeMap<u64, Component>,
    ids: BTreeMap<u64, usize>,
    /// The linked component that keeps an occurrence for its linked design, by the occurrence:
    /// looked up for every row, where asking the design each time would search every link.
    kept_by: HashMap<u64, u64>,
    scheduled: usize,
    pub root: Node,
    pub root_bodies: Vec<String>,
    pub occurrences: HashMap<Vec<u64>, Node>,
    /// What each component's row says about the parts of it its import could not bring in.
    pub defects: BTreeMap<u64, crate::ui_kit::StatusTip>,
}

impl Cache {
    pub(super) fn prepare_order(&self, app: &SolveApp, path: &[u64], node: &mut Node) {
        if matches!(node.component_rows.as_slice(), [] | [ComponentRow::Placement(_)]) {
            return;
        }
        let order = app.session.visibility.placement_orders.get(path);
        node.view.prepare(&node.component_rows, order, |id| {
            let o = app.session.doc.occurrences.get(*self.ids.get(&id)?)?;
            Some(crate::dialogs_part_size::browser_label(app, o.component, &o.name))
        });
    }

    /// Indexes the design for the rows, once for each evaluated design: nothing is done while the
    /// design, its model, the sketch being edited and the two theme colours are the ones the cache
    /// was made for.
    pub fn prepare(&mut self, app: &SolveApp) {
        let state = app.session.model.state();
        let t = Tokens::get();
        let colors = [t.error, t.sketch_accent];
        let language = solidcraft_ui_text::locale().catalog().id;
        let form = crate::forms_prototype::editing(app);
        if self.sketch == app.session.active_sketch
            && self.form == form
            && self.colors == colors
            && self.language == language
            && ((std::ptr::eq(self.doc.as_ptr(), Arc::as_ptr(&app.session.doc)) && std::ptr::eq(self.model.as_ptr(), Arc::as_ptr(&state)))
                || self.follow_body_rename(app, &state))
        {
            // A Save As can move the design to a new file without changing the document;
            // the top row follows the file's name (#7267).
            let name = component_name(app, 0);
            if self.root.name != name {
                self.root.name = name;
            }
            return;
        }
        self.components.clear();
        self.ids.clear();
        self.occurrences.clear();
        self.kept_by.clear();
        for (top, link) in &app.session.doc.links {
            for occurrence in link.tree.iter().flat_map(|tree| tree.occurrences.values()) {
                self.kept_by.insert(*occurrence, *top);
            }
        }
        for (i, component) in app.session.doc.components.iter().enumerate() {
            self.components.entry(component.id).or_default().definition = Some(i);
        }
        for (i, occurrence) in app.session.doc.occurrences.iter().enumerate() {
            self.ids.insert(occurrence.id, i);
        }
        let root_children = self.children(app, 0, &[], solidcraft_engine::doc::MAX_PLACEMENTS);
        let (component_rows, component_top_order) = arrange_components(&app.session.doc, 0, "c0", &root_children);
        self.root = Node {
            name: component_name(app, 0),
            key: "c0".into(),
            children: root_children,
            component_rows,
            component_top_order,
            ..Default::default()
        };
        self.scheduled = self.root.children.len();
        self.root_bodies = crate::context_menu::component_bodies(app, 0);
        self.defects = crate::browser_defects::component_tips(&app.session.doc, &app.session.model);
        // Weak snapshot identities catch replacement and reevaluation without retaining a
        // closed design's geometry while the browser is collapsed.
        self.doc = Arc::downgrade(&app.session.doc);
        self.model = Arc::downgrade(&state);
        self.sketch = app.session.active_sketch;
        self.form = form;
        self.colors = colors;
        self.language = language;
    }

    fn follow_body_rename(&mut self, app: &SolveApp, state: &Arc<ModelState>) -> bool {
        let Some(change) = app.session.body_name_change().filter(|change| self.sketch.is_none() && change.follows(&self.doc, &self.model)) else {
            return false;
        };
        if let Some(name) = self.root_bodies.iter_mut().find(|name| **name == change.old) {
            name.clone_from(&change.new);
        }
        if change.component == 0 {
            if let Some(bodies) = self.root.folders.first_mut() {
                *bodies = None;
            }
        } else {
            for node in self.occurrences.values_mut() {
                if node.component == change.component
                    && let Some(bodies) = node.folders.first_mut()
                {
                    *bodies = None;
                }
                for name in node.hover_bodies.iter_mut().flatten() {
                    if let Some(new) = change.placed_names.get(name) {
                        name.clone_from(new);
                    }
                }
            }
        }
        self.doc = Arc::downgrade(&app.session.doc);
        self.model = Arc::downgrade(state);
        true
    }

    fn children(&self, app: &SolveApp, component: u64, path: &[u64], remaining: usize) -> Vec<Vec<u64>> {
        let Some(children) = app.tree.model.as_ref().and_then(|model| model.children.get(&component)) else { return Vec::new() };
        if path.len() >= 64 {
            return Vec::new();
        }
        children
            .iter()
            .filter(|id| !path.contains(id))
            .take(remaining)
            .map(|id| {
                let mut child = Vec::with_capacity(path.len() + 1);
                child.extend_from_slice(path);
                child.push(*id);
                child
            })
            .collect()
    }

    /// Index of `component` in `app.session.doc.components`, cached once per document snapshot.
    pub fn component_index(&self, component: u64) -> Option<usize> {
        self.components.get(&component).and_then(|c| c.definition)
    }

    /// The row of the placement at `path`, taken out of the cache for the caller to put back, and
    /// made first when the cache has not got it. `None` when `path` leads to no placement of the
    /// design.
    pub fn take_occurrence(&mut self, app: &mut SolveApp, path: &[u64]) -> Option<(Vec<u64>, Node)> {
        if let Some(cached) = self.occurrences.remove_entry(path) {
            return Some(cached);
        }
        if path.is_empty() || path.len() > 64 {
            return None;
        }
        let doc = self.doc.upgrade()?;
        let component = model_placement(app, path)?.component;
        let occurrence = doc.occurrences.get(*self.ids.get(path.last()?)?)?;
        let index = self.components.get_mut(&component)?;
        let definition = doc.components.get(index.definition?)?;
        let first_path = index.first.get_or_insert_with(|| doc.first_path(component));
        let first = first_path == path;
        // A placement path as the tooltip names it: `Frame:1 / Bracket:2`.
        let placement_name = |path: &[u64]| -> Option<String> {
            let names: Option<Vec<&str>> = path.iter().map(|id| Some(doc.occurrences.get(*self.ids.get(id)?)?.name.as_str())).collect();
            Some(names?.join(" / "))
        };
        // A component whose first placement can't be named (none, or a broken path) has no
        // placement to point to: its rows stay as they were. Every placement of a linked
        // component is a copy of the other file and none is its original, so those keep their
        // link badge alone (#21458).
        let linked = doc.links.contains_key(&component);
        let instance_of =
            if first || linked || first_path.is_empty() { None } else { placement_name(first_path).map(|p| (definition.name.clone(), p)) };
        let mut tooltip = format!("Component: {}\nPlacement: ", definition.name);
        tooltip.push_str(&placement_name(path)?);
        tooltip.push_str("\nGeometry edits apply to every instance of this component.");
        // A placement a linked design made says so: it is changed in that design.
        let keeper = self.kept_by.get(&occurrence.id).and_then(|top| doc.components.iter().find(|c| c.id == *top));
        if let Some(keeper) = keeper {
            tooltip.push('\n');
            tooltip.push_str(&solidcraft_ui_text::format("browser.kept_by_link", &[("name", &keeper.name)]));
        }
        let children = self.children(app, component, path, solidcraft_engine::doc::MAX_PLACEMENTS.saturating_sub(self.scheduled));
        self.scheduled += children.len();
        let key = occurrence_key(path);
        let (component_rows, component_top_order) = arrange_components(&doc, component, &key, &children);
        Some((
            path.to_vec(),
            Node {
                component,
                occurrence: occurrence.id,
                name: occurrence.name.clone(),
                label: crate::dialogs_part_size::browser_label(app, component, &occurrence.name),
                key,
                tooltip,
                grounded: occurrence.grounded,
                kept: keeper.is_some(),
                first,
                instance_of,
                children,
                component_rows,
                view: Default::default(),
                component_top_order,
                hover_bodies: None,
                folders: Default::default(),
            },
        ))
    }

    pub fn folder(&self, app: &SolveApp, component: u64, path: Option<&[u64]>, folder: &str) -> Folder {
        let Some(model) = &app.tree.model else { return Folder::default() };
        let Some(state) = self.model.upgrade() else { return Folder::default() };
        let Some(doc) = self.doc.upgrade() else { return Folder::default() };
        let prefix = path.map(occurrence_key).unwrap_or_else(|| format!("c{component}"));
        let indices = match folder {
            "bodies" => &model.bodies,
            "sketches" => &model.sketches,
            _ => &model.planes,
        };
        // A folder that holds only groups (a New Group made before anything is in it) is still
        // drawn, or the group can't be seen or filled (#10526).
        let grouped = doc.browser_groups.iter().any(|g| g.component == component && g.folder == folder);
        let none = Vec::new();
        let indices = match indices.get(&component) {
            Some(indices) => indices,
            None if grouped => &none,
            None => return Folder::default(),
        };
        let mut all = Vec::with_capacity(indices.len());
        for i in indices {
            let entry = match folder {
                "bodies" => state.bodies.get(*i).filter(|b| !app.session.body_removed_later(&b.name)).map(|b| {
                    let world = path.map_or_else(|| b.name.clone(), |p| doc.world_body_name(&state, &b.name, component, p));
                    Entry::body(app, b, world)
                }),
                "sketches" => doc.features.get(*i).map(|f| Entry::sketch(app, f)),
                _ => doc.features.get(*i).map(|f| Entry::plane(app, f)),
            };
            if let Some(mut entry) = entry {
                if path.is_some() && folder != "bodies" {
                    entry.row_key = format!("{prefix}/{}", entry.row_key);
                    if let Some(key) = &mut entry.patterns {
                        *key = format!("{prefix}/{key}");
                    }
                }
                all.push(entry);
            }
        }
        if all.is_empty() && !grouped {
            return Folder::default();
        }
        let rows = arrange(&doc, component, folder, &prefix, all);
        let top_order = rows
            .iter()
            .map(|r| match r {
                Row::Item(e) => solidcraft_engine::doc::BrowserEntry::item(&e.key),
                Row::Group(g) => solidcraft_engine::doc::BrowserEntry::Group(g.id),
            })
            .collect();
        let count = rows.iter().map(Row::count).sum();
        Folder { key: format!("{prefix}/{folder}"), rows, top_order, count }
    }
}
