//! What a project holds, as the Hub panel lists it: folders, designs and files, each under the
//! folder it is in. A data source ([`super::source`]) builds the tree when it reads its project;
//! the panel only reads it, and asks the source for every change.

use std::time::SystemTime;

/// A folder or file in a project's tree, valid until the next read of the project.
pub type NodeId = u32;

/// Most characters in a folder's or file's name.
pub const MAX_NAME: usize = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    /// A SolidCraft design; its form is `None` until the source has read the file.
    Design {
        form: Option<Form>,
    },
    /// A drawing kept in a drawing file of its own (`.scdwg`).
    Drawing,
    /// A STEP or mesh file, which opens and inserts as an import.
    Import {
        format: Format,
    },
    /// Something the source installs rather than opens (a Workshop parts library).
    Package,
}

/// What a design is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Part,
    Assembly,
    /// Bodies of its own and components in one design.
    Unified,
}

/// An import's file format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Step,
    Mesh,
}

/// Where a file stands between this computer and the project's storage. A source without
/// synchronisation ([`super::source::Caps::sync_remote`]) leaves everything `Synced`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sync {
    #[default]
    Synced,
    /// Saved here, not sent yet.
    ToSend,
    /// Somebody else saved a newer version.
    ToReceive,
}

/// One saved version of a design. No source keeps versions yet ([`super::source::Caps::versions`]
/// is off everywhere): the panel shows the Versions tab disabled until one does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub number: u32,
    /// Who saved it; empty for the person using the app.
    pub author: String,
    pub saved: Option<SystemTime>,
    /// What its author wrote about it.
    pub note: String,
}

/// A drawing that draws a design: its name, and the design file it is kept in (the design itself,
/// or another design whose drawing takes this one as a source).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawingRef {
    pub name: String,
    pub design: NodeId,
}

/// What a source knows about a file beyond its name (the Workshop's listing).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub author: String,
    pub licence: String,
    pub summary: String,
    pub version: String,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub id: NodeId,
    /// The folder it is in; `None` at the top of the project.
    pub parent: Option<NodeId>,
    pub name: String,
    pub kind: Kind,
    /// The source's own key for it (a path relative to the project folder, a Workshop item id),
    /// which the source is handed back to act on it.
    pub location: String,
    pub modified: Option<SystemTime>,
    pub size: Option<u64>,
    pub sync: Sync,
    /// Every version, the oldest first; empty while no source keeps versions.
    pub versions: Vec<Version>,
    /// The designs and files an assembly places, found in the same project.
    pub uses: Vec<NodeId>,
    /// The drawings of this design.
    pub drawings: Vec<DrawingRef>,
    pub info: Option<Info>,
}

impl Node {
    pub fn is_folder(&self) -> bool {
        self.kind == Kind::Folder
    }

    /// A design or import: something that opens and can be placed in a design.
    pub fn is_model(&self) -> bool {
        matches!(self.kind, Kind::Design { .. } | Kind::Import { .. })
    }

    /// The version shown: the last one saved.
    pub fn latest(&self) -> Option<&Version> {
        self.versions.last()
    }
}

/// Why a name was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    Taken,
    /// A character no file name may hold (`/`, `\`, `:` …), or a name such as `..`.
    Invalid,
    /// A leading `.` or `~`: the hub leaves such files out, so it would not show what it made.
    Hidden,
}

/// Why something can't be moved to a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveError {
    /// It is there already.
    Here,
    /// The folder has another of its name.
    Taken,
}

/// One project's folders and files.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    /// Folders and entries the source saw but could not read: the tree may miss files, and the
    /// panel says so instead of showing them as empty.
    pub unread: usize,
    next: NodeId,
}

impl Tree {
    pub fn new() -> Self {
        Tree { nodes: Vec::new(), unread: 0, next: 1 }
    }

    /// Add a folder or file under `parent`, and give its id.
    pub fn push(&mut self, parent: Option<NodeId>, name: &str, kind: Kind, location: &str) -> NodeId {
        let id = self.next.max(1);
        self.next = id + 1;
        self.nodes.push(Node {
            id,
            parent,
            name: name.to_string(),
            kind,
            location: location.to_string(),
            modified: None,
            size: None,
            sync: Sync::Synced,
            versions: Vec::new(),
            uses: Vec::new(),
            drawings: Vec::new(),
            info: None,
        });
        id
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    /// The node the source knows as `location`.
    pub fn at(&self, location: &str) -> Option<NodeId> {
        self.nodes.iter().find(|n| n.location == location).map(|n| n.id)
    }

    /// The source's key of the folder `id`; `None` for the top of the project.
    pub fn location_of(&self, id: Option<NodeId>) -> Option<&str> {
        id.and_then(|id| self.node(id)).map(|n| n.location.as_str())
    }

    /// What `parent` holds: folders first, each by name.
    pub fn children(&self, parent: Option<NodeId>) -> Vec<NodeId> {
        let mut nodes: Vec<&Node> = self.nodes.iter().filter(|n| n.parent == parent).collect();
        nodes.sort_by_cached_key(|n| (!n.is_folder(), n.name.to_lowercase()));
        nodes.iter().map(|n| n.id).collect()
    }

    /// The folders from the top of the project down to `id`, itself included.
    pub fn path(&self, id: Option<NodeId>) -> Vec<NodeId> {
        let mut path = Vec::new();
        let mut at = id;
        while let Some(node) = at.and_then(|id| self.node(id)) {
            if path.contains(&node.id) {
                break;
            }
            path.push(node.id);
            at = node.parent;
        }
        path.reverse();
        path
    }

    /// `id` and everything under it.
    pub fn subtree(&self, id: NodeId) -> Vec<NodeId> {
        let mut found = vec![id];
        let mut next = 0;
        while let Some(parent) = found.get(next).copied() {
            found.extend(self.nodes.iter().filter(|n| n.parent == Some(parent) && !found.contains(&n.id)).map(|n| n.id).collect::<Vec<_>>());
            next += 1;
        }
        found
    }

    /// How many files a folder holds, those in its subfolders included.
    pub fn files_in(&self, folder: NodeId) -> usize {
        self.subtree(folder).into_iter().skip(1).filter(|id| self.node(*id).is_some_and(|n| !n.is_folder())).count()
    }

    /// Every folder and file of the project whose name holds `query`, folders first.
    pub fn search(&self, query: &str) -> Vec<NodeId> {
        let query = query.trim().to_lowercase();
        let mut found: Vec<&Node> = self.nodes.iter().filter(|n| n.name.to_lowercase().contains(&query)).collect();
        found.sort_by_cached_key(|n| (!n.is_folder(), n.name.to_lowercase()));
        found.iter().map(|n| n.id).collect()
    }

    /// The name as it would be kept, or why it can't be: names are told apart ignoring case, as
    /// files on Windows and macOS are. `but` is the node being renamed.
    ///
    /// The list shows a file without its extension, but the disk tells files apart by their whole
    /// name: `Plate.sc` may sit beside `Plate.step`. So the name is compared with the extension the
    /// node being renamed or moved keeps.
    pub fn checked_name(&self, parent: Option<NodeId>, name: &str, but: Option<NodeId>) -> Result<String, NameError> {
        let name = checked(name)?;
        let extension = but.and_then(|id| self.node(id)).filter(|n| !n.is_folder()).map_or("", |n| extension_of(&n.location));
        let key = format!("{name}{extension}").to_lowercase();
        let taken = self.nodes.iter().any(|n| n.parent == parent && Some(n.id) != but && file_name(n).to_lowercase() == key);
        if taken { Err(NameError::Taken) } else { Ok(name) }
    }

    /// `name`, with a number when `parent` has it already.
    pub fn free_name(&self, parent: Option<NodeId>, name: &str) -> String {
        let base = if name.trim().is_empty() { "Untitled" } else { name.trim() };
        let mut free = base.to_string();
        let mut n = 2;
        while self.checked_name(parent, &free, None) == Err(NameError::Taken) && n < 1000 {
            free = format!("{base} {n}");
            n += 1;
        }
        free
    }

    /// Whether `id` can go into `to`: not where it is already, not into itself, nor beside another
    /// of its name.
    pub fn can_move(&self, id: NodeId, to: Option<NodeId>) -> Result<(), MoveError> {
        let Some(node) = self.node(id) else { return Err(MoveError::Here) };
        if node.parent == to || self.path(to).contains(&id) {
            return Err(MoveError::Here);
        }
        self.checked_name(to, &node.name, Some(id)).map(|_| ()).map_err(|_| MoveError::Taken)
    }
}

/// The name a node has on its source: the last part of its location, extension included.
fn file_name(node: &Node) -> &str {
    node.location.rsplit(['/', '\\']).next().filter(|n| !n.is_empty()).unwrap_or(&node.name)
}

/// `.step` for `a/Plate.step`; empty without an extension.
fn extension_of(location: &str) -> &str {
    let name = location.rsplit(['/', '\\']).next().unwrap_or(location);
    name.rfind('.').filter(|&at| at > 0).map_or("", |at| &name[at..])
}

/// A name trimmed and shortened to [`MAX_NAME`], or why no file can have it.
pub fn checked(name: &str) -> Result<String, NameError> {
    let name: String = name.trim().chars().take(MAX_NAME).collect();
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    let bad = |c: char| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|');
    if name.chars().any(bad) || name == "." || name == ".." || name.ends_with('.') {
        return Err(NameError::Invalid);
    }
    if name.starts_with(['.', '~']) {
        return Err(NameError::Hidden);
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Top: Rover/ (Chassis/ (Base plate), Hinge), Bracket.
    fn sample() -> Tree {
        let mut tree = Tree::new();
        let rover = tree.push(None, "Rover", Kind::Folder, "Rover");
        let chassis = tree.push(Some(rover), "Chassis", Kind::Folder, "Rover/Chassis");
        tree.push(Some(chassis), "Base plate", Kind::Design { form: Some(Form::Part) }, "Rover/Chassis/Base plate.solidcraft");
        tree.push(Some(rover), "Hinge", Kind::Design { form: Some(Form::Assembly) }, "Rover/Hinge.solidcraft");
        tree.push(None, "Bracket", Kind::Import { format: Format::Step }, "Bracket.step");
        tree
    }

    #[test]
    fn names_are_told_apart_by_their_whole_file_name_and_hidden_ones_are_refused() {
        let mut tree = Tree::new();
        let step = tree.push(None, "Plate", Kind::Import { format: Format::Step }, "Plate.step");
        let lid = tree.push(None, "Lid", Kind::Design { form: Some(Form::Part) }, "Lid.sc");
        let jigs = tree.push(None, "Jigs", Kind::Folder, "Jigs");
        assert_eq!(tree.checked_name(None, "plate", Some(lid)), Ok("plate".into()), "Plate.sc beside Plate.step");
        assert_eq!(tree.can_move(step, Some(jigs)), Ok(()));
        tree.push(None, "Plate", Kind::Design { form: Some(Form::Part) }, "Plate.sc");
        assert_eq!(tree.checked_name(None, "PLATE", Some(lid)), Err(NameError::Taken));
        assert_eq!(tree.checked_name(None, "Jigs", None), Err(NameError::Taken));
        for hidden in [".Parts", "~Gear"] {
            assert_eq!(checked(hidden), Err(NameError::Hidden), "{hidden}");
        }
    }

    fn names(tree: &Tree, ids: Vec<NodeId>) -> Vec<&str> {
        ids.into_iter().map(|id| tree.node(id).unwrap().name.as_str()).collect()
    }

    #[test]
    fn a_folder_lists_its_folders_then_its_files_by_name() {
        let tree = sample();
        let rover = tree.at("Rover").unwrap();
        assert_eq!(names(&tree, tree.children(Some(rover))), ["Chassis", "Hinge"]);
        assert_eq!(names(&tree, tree.children(None)), ["Rover", "Bracket"]);
        assert_eq!(tree.path(tree.at("Rover/Chassis")), [rover, tree.at("Rover/Chassis").unwrap()]);
        assert_eq!(tree.files_in(rover), 2);
        assert_eq!(tree.location_of(Some(rover)), Some("Rover"));
    }

    #[test]
    fn names_are_trimmed_and_an_empty_taken_or_invalid_one_is_refused() {
        let tree = sample();
        assert_eq!(tree.checked_name(None, "  ", None), Err(NameError::Empty));
        assert_eq!(tree.checked_name(None, "rover", None), Err(NameError::Taken));
        assert_eq!(tree.checked_name(None, "a/b", None), Err(NameError::Invalid));
        assert_eq!(tree.checked_name(None, "..", None), Err(NameError::Invalid));
        assert_eq!(tree.checked_name(None, " Gearbox ", None), Ok("Gearbox".into()));
        let rover = tree.at("Rover");
        assert_eq!(tree.checked_name(None, "ROVER", rover), Ok("ROVER".into()), "a node may change its own name's case");
        assert_eq!(tree.free_name(None, "Rover"), "Rover 2");
    }

    #[test]
    fn the_search_looks_in_every_folder() {
        let tree = sample();
        assert_eq!(names(&tree, tree.search(" PLATE ")), ["Base plate"]);
        assert!(tree.search("no such part").is_empty());
    }

    #[test]
    fn a_move_is_refused_into_its_own_folder_and_into_itself() {
        let tree = sample();
        let (rover, chassis, hinge) = (tree.at("Rover"), tree.at("Rover/Chassis"), tree.at("Rover/Hinge.solidcraft").unwrap());
        assert_eq!(tree.can_move(hinge, rover), Err(MoveError::Here));
        assert_eq!(tree.can_move(rover.unwrap(), chassis), Err(MoveError::Here), "a folder can't go into itself");
        assert_eq!(tree.can_move(hinge, chassis), Ok(()));
        assert_eq!(tree.subtree(rover.unwrap()).len(), 4);
    }
}
