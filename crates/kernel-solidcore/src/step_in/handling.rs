//! What a file states about how it or its parts may be handled: its security classes
//! ([`solidcore_step::handling`]) with the names and placements of what they are given to, and how
//! many sections the parser passed over. The texts stay as the file writes them. Nothing is judged.

use std::collections::{BTreeMap, HashMap, HashSet};

use solidcore_step::handling::SecurityClass as Stated;
use solidcraft_kernel_api::import::{Handling, MarkedItem, MarkedKind, SecurityClass};

use super::p21::{Entity, Param};
use super::{MAX_ASSEMBLY_DEPTH, MAX_VISITS, Reader, usable_identifier};

/// How many classes are listed, and how many items of each.
const MAX_CLASSES: usize = 100;
const MAX_ITEMS: usize = 100;
/// How many bytes of the file's texts are kept in all, and how many characters of every text
/// whatever the others take. A text can be on every class and every item, so a small file could
/// otherwise fill the memory with copies of it.
const MAX_TEXT: usize = 1 << 20;
const MIN_CHARS: usize = 100;

/// Copies the file's texts, whole while [`MAX_TEXT`] lasts.
struct Texts {
    left: usize,
}

impl Texts {
    /// `text`, or its start and an ellipsis when too little is left for it; `shortened` is then set.
    fn keep(&mut self, text: &str, shortened: &mut bool) -> String {
        if let Some(left) = self.left.checked_sub(text.len()) {
            self.left = left;
            return text.to_string();
        }
        match text.char_indices().nth(MIN_CHARS) {
            Some((end, _)) => {
                *shortened = true;
                format!("{}…", text.get(..end).unwrap_or_default())
            }
            None => text.to_string(),
        }
    }
}

/// What an assignment points at, by the entity that stands for it, so a part marked through its
/// version, its definition and again through another record is one item.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Marked {
    /// A version of a product.
    Version(u64),
    /// A product, in all its versions.
    Product(u64),
    /// Placements of a version of a product.
    Placed(u64),
    Document(u64),
    Record(u64),
}

/// The file's products as the marks need them.
struct Products {
    /// The definitions of each version.
    definitions: BTreeMap<u64, Vec<u64>>,
    /// The versions of each product.
    versions: BTreeMap<u64, Vec<u64>>,
    /// How many times the product tree places each definition, and how many times each usage
    /// places its component.
    placed: HashMap<u64, usize>,
}

fn is_version(e: &Entity) -> bool {
    e.has("PRODUCT_DEFINITION_FORMATION") || e.has("PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE")
}

fn is_definition(e: &Entity) -> bool {
    e.has("PRODUCT_DEFINITION") || e.has("PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS")
}

impl Reader {
    /// What the file states about its handling. Its classes are borrowed from the file until the
    /// limits on their number and texts are applied. Nothing here is a warning: the import is no
    /// worse for what the file states.
    pub(super) fn handling(&self) -> Handling {
        let mut found = solidcore_step::handling::read(&self.ex);
        found.sort_by_key(Stated::is_bare);
        let more_security = found.len().saturating_sub(MAX_CLASSES);
        found.truncate(MAX_CLASSES);
        let mut texts = Texts { left: MAX_TEXT };
        // The classes' own texts come before the names of what they are on.
        let mut security: Vec<SecurityClass> = found
            .iter()
            .map(|class| {
                let mut shortened = false;
                let [level, name, purpose] = [class.level, class.name, class.purpose].map(|text| texts.keep(text, &mut shortened));
                SecurityClass { level, name, purpose, shortened, ..SecurityClass::default() }
            })
            .collect();
        if found.iter().any(|class| !class.items.is_empty()) {
            let products = self.products();
            for (class, stated) in security.iter_mut().zip(&found) {
                (class.items, class.more_items) = self.marked_items(&stated.items, &products, &mut texts, &mut class.shortened);
            }
        }
        let skipped = self.ex.skipped;
        Handling { security, more_security, signatures: skipped.signatures, anchors: skipped.anchors, references: skipped.references }
    }

    /// The things the entities `ids` stand for, each once in the order of its first entity, and
    /// how many more than [`MAX_ITEMS`] there are.
    fn marked_items(&self, ids: &[u64], products: &Products, texts: &mut Texts, shortened: &mut bool) -> (Vec<MarkedItem>, usize) {
        let mut order = Vec::new();
        // Each with the placements that have the mark themselves.
        let mut found: BTreeMap<Marked, usize> = BTreeMap::new();
        for id in ids {
            let Some((marked, times)) = self.marked(*id, products) else { continue };
            let placements = found.entry(marked).or_insert_with(|| {
                order.push(marked);
                0
            });
            *placements = placements.saturating_add(times);
        }
        let more = order.len().saturating_sub(MAX_ITEMS);
        let items = order.into_iter().take(MAX_ITEMS).map(|marked| {
            let usages = found.get(&marked).copied().unwrap_or(0);
            self.marked_item(marked, usages, products, |text| texts.keep(text, shortened))
        });
        (items.collect(), more)
    }

    /// What entity `id` stands for, and for a usage of a part how many placements that is. `None`
    /// when the file has no such entity.
    fn marked(&self, id: u64, products: &Products) -> Option<(Marked, usize)> {
        let e = self.ex.get(id)?;
        let version_of = |definition: u64| {
            let version = self.ex.get(definition).filter(|e| is_definition(e))?.params().get(2)?.as_ref_id()?;
            self.ex.get(version).is_some_and(is_version).then_some(version)
        };
        let whole = |marked| Some((marked, 0));
        if is_version(e) {
            return whole(Marked::Version(id));
        }
        if let Some(version) = version_of(id) {
            return whole(Marked::Version(version));
        }
        if e.has("PRODUCT") {
            return whole(Marked::Product(id));
        }
        if matches!(e.name(), "NEXT_ASSEMBLY_USAGE_OCCURRENCE" | "ASSEMBLY_COMPONENT_USAGE" | "SPECIFIED_HIGHER_USAGE_OCCURRENCE")
            && let Some(version) = e.params().get(4).and_then(Param::as_ref_id).and_then(version_of)
        {
            return Some((Marked::Placed(version), products.placed.get(&id).copied().unwrap_or(0)));
        }
        whole(if e.has("DOCUMENT") || e.has("DOCUMENT_FILE") { Marked::Document(id) } else { Marked::Record(id) })
    }

    fn marked_item(&self, marked: Marked, usages: usize, products: &Products, mut keep: impl FnMut(&str) -> String) -> MarkedItem {
        let placed = |version: &u64| -> usize {
            let definitions = products.definitions.get(version).into_iter().flatten();
            definitions.filter_map(|d| products.placed.get(d)).fold(0, |sum, n| sum.saturating_add(*n))
        };
        // The record it is called after when it has no name, and its name.
        let version_of = |version: u64| {
            let product = self.ex.get(version).and_then(|e| e.params().get(2)).and_then(Param::as_ref_id).filter(|id| self.ex.get(*id).is_some());
            // As the product tree shows it.
            let shown = products.definitions.get(&version).into_iter().flatten().find_map(|definition| self.given_product_name(*definition));
            (product.unwrap_or(version), shown.or_else(|| self.given_label(product?, "PRODUCT")))
        };
        let (kind, (id, given), revision, placements) = match marked {
            Marked::Version(version) => (MarkedKind::Part, version_of(version), self.revision(version), placed(&version)),
            Marked::Placed(version) => (MarkedKind::Placement, version_of(version), self.revision(version), usages),
            Marked::Product(product) => {
                let versions = products.versions.get(&product).into_iter().flatten();
                (MarkedKind::Part, (product, self.given_label(product, "PRODUCT")), "", versions.map(placed).fold(0, usize::saturating_add))
            }
            Marked::Document(document) => (MarkedKind::Document, (document, self.given_label(document, "DOCUMENT")), "", 0),
            Marked::Record(record) => (MarkedKind::Record, (record, None), "", 0),
        };
        // `CONTRACT #12` for what has no name.
        let name = match given {
            Some(name) => keep(name),
            None => format!("{} #{id}", keep(self.ex.get(id).map(Entity::name).unwrap_or_default())),
        };
        MarkedItem { kind, name, revision: keep(revision), placements }
    }

    /// The version's id where the file gives a real one.
    fn revision(&self, version: u64) -> &str {
        let id = self.ex.get(version).and_then(|e| e.params().first()).and_then(Param::as_str).map(str::trim);
        id.filter(|id| usable_identifier(id)).unwrap_or_default()
    }

    /// The name of a product or document, else its id.
    fn given_label(&self, id: u64, record: &str) -> Option<&str> {
        let e = self.ex.get(id)?;
        let params = e.record(record).unwrap_or_else(|| e.params());
        [1, 0].into_iter().filter_map(|i| params.get(i)?.as_str()).map(str::trim).find(|label| !label.is_empty())
    }

    fn products(&self) -> Products {
        let mut definitions: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        let mut versions: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for (&id, e) in &self.ex.entities {
            let of = || e.params().get(2).and_then(Param::as_ref_id);
            if is_definition(e) {
                definitions.entry(of().unwrap_or(0)).or_default().push(id);
            } else if is_version(e) {
                versions.entry(of().unwrap_or(0)).or_default().push(id);
            }
        }
        let placed = self.placed_definitions(definitions.values().flatten());
        Products { definitions, versions, placed }
    }

    /// How many times the product tree places each of `definitions`, once for a top-level one, and
    /// how many times each usage places its component: once for every placement of its assembly.
    /// What no top-level product leads to has no count.
    fn placed_definitions<'a>(&self, definitions: impl Iterator<Item = &'a u64>) -> HashMap<u64, usize> {
        let used: HashSet<u64> = self.children.values().flatten().filter_map(|usage| self.component(*usage)).collect();
        let roots: Vec<u64> = definitions.copied().filter(|definition| !used.contains(definition)).collect();
        // The usages of each component by the assemblies the roots lead to.
        let mut waiting: HashMap<u64, usize> = HashMap::new();
        let mut todo = roots.clone();
        while let Some(assembly) = todo.pop() {
            for component in self.children.get(&assembly).into_iter().flatten().filter_map(|usage| self.component(*usage)) {
                let uses = waiting.entry(component).or_insert_with(|| {
                    todo.push(component);
                    0
                });
                *uses += 1;
            }
        }
        // Each assembly once all its own usages are counted.
        let mut placed: HashMap<u64, usize> = roots.iter().map(|root| (*root, 1)).collect();
        let mut ready = roots.clone();
        while let Some(assembly) = ready.pop() {
            let times = placed.get(&assembly).copied().unwrap_or(0);
            for usage in self.children.get(&assembly).into_iter().flatten() {
                let Some(component) = self.component(*usage) else { continue };
                placed.insert(*usage, times);
                let count = placed.entry(component).or_default();
                *count = count.saturating_add(times);
                if let Some(left) = waiting.get_mut(&component) {
                    *left -= 1;
                    if *left == 0 {
                        waiting.remove(&component);
                        ready.push(component);
                    }
                }
            }
        }
        // Assemblies that contain one another never have all their usages counted.
        if waiting.is_empty() { placed } else { self.walked_placements(&roots) }
    }

    /// The same where assemblies contain one another: the product tree is walked as the import
    /// walks it ([`Reader::node`]), which leaves an assembly out where it is inside itself. Nothing
    /// is counted in a file with more than [`MAX_VISITS`] steps, which the import cuts too.
    fn walked_placements(&self, roots: &[u64]) -> HashMap<u64, usize> {
        let mut placed: HashMap<u64, usize> = HashMap::new();
        let mut steps = 0;
        for root in roots {
            *placed.entry(*root).or_default() += 1;
            // The assemblies the walk is in, each with its usages still to go through.
            let usages = |assembly: u64| self.children.get(&assembly).into_iter().flatten();
            let mut inside = vec![(*root, usages(*root))];
            while let Some((_, left)) = inside.last_mut() {
                let Some(usage) = left.next() else {
                    inside.pop();
                    continue;
                };
                steps += 1;
                if steps > MAX_VISITS {
                    return HashMap::new();
                }
                let Some(component) = self.component(*usage) else { continue };
                if inside.len() > MAX_ASSEMBLY_DEPTH || inside.iter().any(|(assembly, _)| *assembly == component) {
                    continue;
                }
                *placed.entry(*usage).or_default() += 1;
                *placed.entry(component).or_default() += 1;
                inside.push((component, usages(component)));
            }
        }
        placed
    }

    /// The definition that `usage` places.
    fn component(&self, usage: u64) -> Option<u64> {
        self.ex.get(usage)?.params().get(4)?.as_ref_id()
    }
}
