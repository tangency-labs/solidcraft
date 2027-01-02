//! Finding things in the browser by name (#1413): every placement of a component, and the
//! bodies, sketches, construction planes, axes and points, joints, named joint origins, canvases, features and groups,
//! and the design's welds and their symbols,
//! as the browser lists them. The browser's search field and the `browser.find` command both use
//! it, so they always agree.

use std::collections::HashMap;

use schemars::JsonSchema;
use serde::Serialize;
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::weld::WeldRecord;
use solidcraft_doc::{Feature, FeatureKind};
use solidcraft_io::vfs::{is_combining_mark, name_key};

use crate::occurrences::OccurrencePlacement;
use crate::{Sel, Session};

/// The longest pattern taken, in characters.
pub const MAX_PATTERN_CHARS: usize = 256;
/// The most matches listed; `total` still counts every one.
pub const MAX_LISTED: usize = 10_000;
/// The most placements looked through (the bound isolating placements has too).
pub const MAX_PLACEMENTS: usize = 100_000;
/// Only this much of a name is matched: a hostile design's huge names can't make a search slow.
const MAX_NAME_CHARS: usize = 4096;
/// Placement paths are at most this deep (as in [`Session::occurrence_placement`]).
const MAX_DEPTH: usize = 64;

/// What a match is; ordered as the kind filter lists them ([`Kind::ALL`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A placement of a component.
    Component,
    Body,
    Sketch,
    Construction,
    Joint,
    Canvas,
    Feature,
    Group,
    /// A weld, in the Welds folder.
    Weld,
    /// A weld's symbol, in the Annotations folder's Weld Symbols.
    WeldSymbol,
}

impl Kind {
    pub const ALL: [Kind; 10] = [
        Kind::Component,
        Kind::Body,
        Kind::Sketch,
        Kind::Construction,
        Kind::Joint,
        Kind::Canvas,
        Kind::Feature,
        Kind::Group,
        Kind::Weld,
        Kind::WeldSymbol,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Kind::Component => "component",
            Kind::Body => "body",
            Kind::Sketch => "sketch",
            Kind::Construction => "construction",
            Kind::Joint => "joint",
            Kind::Canvas => "canvas",
            Kind::Feature => "feature",
            Kind::Group => "group",
            Kind::Weld => "weld",
            Kind::WeldSymbol => "weld_symbol",
        }
    }

    pub fn from_id(id: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.id() == id)
    }

    /// Its place in [`Kind::ALL`].
    fn index(self) -> usize {
        self as usize
    }
}

/// A name pattern: the text anywhere in the name, ignoring case and whether an accent is part of
/// its letter or a mark of its own (macOS often stores file names the second way). With `*` (any run of
/// characters) or `?` (any one character) in it, it is matched against the whole name instead,
/// so `*:1` is every name that ends in `:1`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern {
    /// Trimmed, as [`name_key`] spells it.
    text: String,
    /// The wildcard form, with runs of `*` made one; `None` for plain text.
    glob: Option<Vec<char>>,
}

impl Pattern {
    /// `None` for blank text or text longer than [`MAX_PATTERN_CHARS`]. Spaces around it don't
    /// count.
    pub fn new(text: &str) -> Option<Pattern> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > MAX_PATTERN_CHARS {
            return None;
        }
        let text = name_key(text);
        let glob = text.contains(['*', '?']).then(|| {
            let mut chars: Vec<char> = Vec::with_capacity(text.len());
            for c in text.chars() {
                if !(c == '*' && chars.last() == Some(&'*')) {
                    chars.push(c);
                }
            }
            chars
        });
        Some(Pattern { text, glob })
    }

    pub fn matches(&self, name: &str) -> bool {
        let name = name_key(&name.chars().take(MAX_NAME_CHARS).collect::<String>());
        match &self.glob {
            None => name.contains(self.text.as_str()),
            Some(glob) => whole(glob, &name.chars().collect::<Vec<char>>()),
        }
    }

    /// Where in `name` plain text first matches, in bytes of `name` and on whole characters (a
    /// letter together with any mark that composes with it), for the browser to emphasise; `None`
    /// for no match, or for a wildcard pattern, which matches the whole name. Each character is
    /// lower-cased on its own.
    pub fn span(&self, name: &str) -> Option<std::ops::Range<usize>> {
        if self.glob.is_some() {
            return None;
        }
        let pieces = pieces(name);
        let mut spelt = String::new();
        // Where each piece's spelling ends in `spelt`.
        let ends: Vec<usize> = pieces
            .iter()
            .map(|piece| {
                spelt.push_str(&piece.key);
                spelt.len()
            })
            .collect();
        let at = spelt.find(self.text.as_str())?;
        // A match may cover part of what one character spells: the whole character is marked.
        let first = pieces.get(ends.partition_point(|&end| end <= at))?;
        let last = pieces.get(ends.partition_point(|&end| end < at + self.text.len()))?;
        Some(first.start..last.end)
    }
}

/// A part of a name that [`name_key`] spells on its own: where it is, its lower case, and that
/// spelling.
struct Piece {
    start: usize,
    end: usize,
    lower: String,
    key: String,
}

/// `name` cut into characters, each letter keeping the marks after it, and characters that compose
/// into one kept together.
fn pieces(name: &str) -> Vec<Piece> {
    // Far more than any letter takes: it keeps a name of nothing but marks quick.
    const MAX_PIECE_BYTES: usize = 64;
    let mut pieces: Vec<Piece> = Vec::new();
    for (start, c) in name.char_indices().take(MAX_NAME_CHARS) {
        let end = start + c.len_utf8();
        let lower: String = c.to_lowercase().collect();
        let key = name_key(&lower);
        if let Some(last) = pieces.last_mut().filter(|last| last.lower.len() < MAX_PIECE_BYTES) {
            let joined = name_key(&format!("{}{lower}", last.lower));
            // Marks are put in one order, and may compose past one another: they stay together.
            if lower.starts_with(is_combining_mark) || joined != format!("{}{key}", last.key) {
                last.end = end;
                last.lower.push_str(&lower);
                last.key = joined;
                continue;
            }
        }
        pieces.push(Piece { start, end, lower, key });
    }
    pieces
}

/// `*` and `?` against the whole of `name`. On a mismatch it goes back only to the last `*`, so
/// it takes at most `glob.len() * name.len()` steps whatever the pattern.
fn whole(glob: &[char], name: &[char]) -> bool {
    let (mut g, mut n) = (0, 0);
    // After the last `*` seen: where the pattern goes on, and where in the name that try began.
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match glob.get(g) {
            Some('*') => {
                star = Some((g + 1, n));
                g += 1;
            }
            Some(&c) if c == '?' || name.get(n) == Some(&c) => {
                g += 1;
                n += 1;
            }
            _ => match star {
                Some((after, from)) => {
                    g = after;
                    n = from + 1;
                    star = Some((after, from + 1));
                }
                None => return false,
            },
        }
    }
    glob.get(g..).is_some_and(|rest| rest.iter().all(|c| *c == '*'))
}

/// One thing a search found, as the browser lists it.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Found {
    pub kind: Kind,
    /// The name it is listed under.
    pub name: String,
    /// The browser's key for it: a body's name in its component, a sketch's or construction
    /// feature's id, a placement's occurrence id, a joint's id, `joint-origin:<name>` for a named
    /// joint origin, a canvas's id, or a weld's id (a weld symbol's is its weld's).
    pub key: String,
    /// The placement it is listed in, or a component's own placement (empty: the design itself).
    pub path: Vec<u64>,
    /// The browser groups it is listed inside, outermost first (omitted when in none).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<u64>")]
    pub groups: Vec<ObjectId>,
    /// What `select.set` takes for it (named joint origins have an item; joints, canvases and welds do not).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<serde_json::Map<String, serde_json::Value>>")]
    pub item: Option<Sel>,
}

/// The groups `found` is listed inside, outermost first. `held` maps its component's grouped
/// items, by folder and key, to the group each is in.
fn holding_groups(s: &Session, held: &HashMap<(&str, &str), ObjectId>, found: &Found) -> Vec<ObjectId> {
    let folder = match found.kind {
        Kind::Body => "bodies",
        Kind::Sketch => "sketches",
        Kind::Construction => "construction",
        Kind::Weld => "welds",
        Kind::WeldSymbol => "weld_symbols",
        Kind::Group => "",
        _ => return Vec::new(),
    };
    let holder = if found.kind == Kind::Group {
        // A group's key is its id as text.
        found.key.parse().ok().and_then(|id| s.doc.browser_group(ObjectId::numbered(id))).and_then(|g| g.parent)
    } else {
        held.get(&(folder, found.key.as_str())).copied()
    };
    let mut ids: Vec<ObjectId> =
        std::iter::successors(holder, |id| s.doc.browser_group(*id).and_then(|g| g.parent)).take(solidcraft_doc::MAX_GROUP_NESTING + 1).collect();
    ids.reverse();
    ids
}

/// The name a weld is searched by, as its row in the Welds folder reads: its label or `W<number>`,
/// then its type, or its weld-on part and its size, in this thread's language (the type's id where no catalog is installed).
fn weld_name(w: &WeldRecord) -> String {
    let id = format!("ui.weld.type.{}", w.settings.kind_id());
    let kind = solidcraft_ui_text::tr_by_id(&id);
    format!("{} {}", w.name(), w.settings.kind_name(if kind == id { w.settings.kind_id() } else { kind }))
}

/// What a search found.
#[derive(Clone, Debug, Default, PartialEq, Serialize, JsonSchema)]
pub struct Search {
    /// The matches in browser order (canvases, folders, then joints, then placements, each
    /// placement's contents after it), at most 10000 (`MAX_LISTED`).
    pub found: Vec<Found>,
    /// Every match, listed or not.
    pub total: usize,
    /// The search stopped at 100000 placements (`MAX_PLACEMENTS`): there may be more.
    pub incomplete: bool,
    /// The matches of each kind, in [`Kind::ALL`]'s order, whichever kinds were asked for: the
    /// browser's kind list shows them. Not part of `browser.find`'s reply.
    #[serde(skip)]
    #[schemars(skip)]
    by_kind: [usize; 10],
}

impl Search {
    /// How many things of `kind` match, whether the search lists that kind or not.
    pub fn count(&self, kind: Kind) -> usize {
        self.by_kind.get(kind.index()).copied().unwrap_or_default()
    }

    /// Does `found` hold every match? Not when it stopped at `MAX_LISTED` matches or
    /// `MAX_PLACEMENTS` placements.
    pub fn complete(&self) -> bool {
        !self.incomplete && self.found.len() == self.total
    }
}

/// Everything in the browser whose name matches `pattern` (everything, without one), of the
/// `kinds` given (every kind when there are none).
pub fn find(s: &Session, pattern: Option<&Pattern>, kinds: &[Kind]) -> Search {
    find_within(s, pattern, kinds, MAX_LISTED, MAX_PLACEMENTS)
}

pub(crate) fn find_within(s: &Session, pattern: Option<&Pattern>, kinds: &[Kind], listed: usize, placements: usize) -> Search {
    let mut walk = Walk { s, pattern, kinds, max_listed: listed, placements_left: placements, out: Search::default() };
    for c in &s.doc.canvases {
        walk.hit(Kind::Canvas, &c.name, || (c.id.to_string(), None), &[]);
    }
    walk.folders(0, &[], None);
    for j in &s.doc.assembly.joints {
        walk.hit(Kind::Joint, &j.name, || (j.id.to_string(), None), &[]);
    }
    for origin in &s.doc.assembly.origins {
        let name = &origin.name;
        walk.hit(Kind::Joint, name, || (format!("joint-origin:{name}"), Some(Sel::JointOrigin { name: name.clone() })), &[]);
    }
    walk.placements(&[], 0);
    walk.out
}

/// What a construction feature (a plane, axis or point: `FeatureKind::is_construction`) selects.
/// The browser's Construction rows and the search both use it, so a found item selects as its row does.
pub fn construction_sel(f: &Feature) -> Sel {
    // With its id: another feature can share its name (#28984).
    let (name, feature) = (f.name.clone(), Some(f.id));
    match f.kind {
        FeatureKind::ConstructionPoint { .. } => Sel::ConstructionPoint { name, feature },
        FeatureKind::ConstructionAxis { .. } => Sel::Axis { name, feature },
        _ => Sel::Plane { name, feature },
    }
}

struct Walk<'a> {
    s: &'a Session,
    pattern: Option<&'a Pattern>,
    kinds: &'a [Kind],
    /// The most matches listed, and the placements still to look through.
    max_listed: usize,
    placements_left: usize,
    out: Search,
}

impl Walk<'_> {
    fn wants(&self, kind: Kind) -> bool {
        self.kinds.is_empty() || self.kinds.contains(&kind)
    }

    /// Counts `name` for its kind if it matches, and lists it if its kind is asked for; `rest` gives
    /// its key and item.
    fn hit(&mut self, kind: Kind, name: &str, rest: impl FnOnce() -> (String, Option<Sel>), path: &[u64]) {
        if self.pattern.is_none_or(|p| p.matches(name)) {
            self.add(kind, name, rest, path);
        }
    }

    /// [`Walk::hit`] for a weld or its symbol: by its row's name, and one with a label by its number too.
    fn weld(&mut self, kind: Kind, w: &WeldRecord) {
        let name = weld_name(w);
        if self.pattern.is_none_or(|p| p.matches(&name) || p.matches(&format!("W{}", w.number))) {
            self.add(kind, &name, || (w.id.to_string(), None), &[]);
        }
    }

    /// Counts a match for its kind, and lists it if its kind is asked for.
    fn add(&mut self, kind: Kind, name: &str, rest: impl FnOnce() -> (String, Option<Sel>), path: &[u64]) {
        if let Some(n) = self.out.by_kind.get_mut(kind.index()) {
            *n += 1;
        }
        if !self.wants(kind) {
            return;
        }
        self.out.total += 1;
        if self.out.found.len() < self.max_listed {
            let (key, item) = rest();
            self.out.found.push(Found { kind, name: name.to_string(), key, path: path.to_vec(), groups: Vec::new(), item });
        }
    }

    /// A component's Bodies, Sketches, Construction and Features folders, in the design itself or in one
    /// placement of it (whose bodies have their own names in the world).
    fn folders(&mut self, component: u64, path: &[u64], placed: Option<&OccurrencePlacement>) {
        let s = self.s;
        let first = self.out.found.len();
        // Welds belong to the design: its Welds folder comes first, its Weld Symbols after Features.
        let welds: &[WeldRecord] = if placed.is_none() { &s.doc.welds } else { &[] };
        for w in welds {
            self.weld(Kind::Weld, w);
        }
        // Bodies are walked whether they are asked for or not: every kind is counted (`Search::count`).
        let world: HashMap<&str, &str> = placed.map(|p| p.bodies.iter().map(|b| (b.source.as_str(), b.world.as_str())).collect()).unwrap_or_default();
        let state = s.model.state();
        for b in state.bodies.iter().filter(|b| s.doc.model_body_component(b) == component && !s.body_removed_later(&b.name)) {
            let item = || {
                let name = world.get(b.name.as_str()).map_or_else(|| b.name.clone(), |w| (*w).to_string());
                (b.name.clone(), Some(Sel::Body { name }))
            };
            self.hit(Kind::Body, &b.name, item, path);
        }
        // Features after the history marker are not in the browser's folders, so not found either.
        let before_marker = s.doc.marker.unwrap_or(s.doc.features.len());
        for f in s.doc.features.iter().take(before_marker).filter(|f| f.component == component) {
            if matches!(f.kind, FeatureKind::Sketch { .. }) {
                self.hit(Kind::Sketch, &f.name, || (f.id.to_string(), Some(Sel::Feature { id: f.id })), path);
            } else if f.kind.is_construction() {
                self.hit(Kind::Construction, &f.name, || (f.id.to_string(), Some(construction_sel(f))), path);
            }
        }
        for f in s.doc.features.iter().take(before_marker).filter(|f| f.component == component) {
            if !matches!(f.kind, FeatureKind::Sketch { .. }) && !f.kind.is_construction() {
                self.hit(Kind::Feature, &f.name, || (f.id.to_string(), Some(Sel::Feature { id: f.id })), path);
            }
        }
        // The welds the view draws a symbol for: one deleted, or of a weld that has none, has no row.
        for w in welds.iter().filter(|w| !w.symbol_deleted && (w.symbol.is_some() || w.settings.symbol().is_ok())) {
            self.weld(Kind::WeldSymbol, w);
        }
        for g in s
            .doc
            .browser_groups
            .iter()
            .filter(|g| g.component == component && matches!(g.folder.as_str(), "bodies" | "sketches" | "construction" | "components"))
        {
            self.hit(Kind::Group, &g.name, || (g.id.to_string(), None), path);
        }
        if first == self.out.found.len() {
            return;
        }
        // Which group holds each item, read once however many items are listed.
        let mut held: HashMap<(&str, &str), ObjectId> = HashMap::new();
        for g in s.doc.browser_groups.iter().filter(|g| g.component == component) {
            for key in g.item_keys() {
                held.entry((g.folder.as_str(), key)).or_insert(g.id);
            }
        }
        for found in self.out.found.iter_mut().skip(first) {
            found.groups = holding_groups(s, &held, found);
        }
    }

    /// The placements in `component` (placed at `parent`), each followed by its contents.
    fn placements(&mut self, parent: &[u64], component: u64) {
        let s = self.s;
        for o in s.doc.occurrences.iter().filter(|o| o.parent == component) {
            if self.placements_left == 0 {
                self.out.incomplete = true;
                return;
            }
            self.placements_left -= 1;
            let mut path = parent.to_vec();
            path.push(o.id);
            // A missing component or a placement inside itself has no placement.
            let Ok(placed) = s.occurrence_placement(&path) else { continue };
            self.hit(Kind::Component, &placed.name, || (o.id.to_string(), Some(Sel::Occurrence { path: path.clone() })), &path);
            self.folders(placed.component, &path, Some(&placed));
            if path.len() < MAX_DEPTH {
                self.placements(&path, placed.component);
            }
        }
    }
}
