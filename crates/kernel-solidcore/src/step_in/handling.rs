//! What a file states about how it or its parts may be handled: its security classes
//! ([`solidcore_step::handling`]) with the names and placements of what they are given to, and how
//! many sections the parser passed over. The texts stay as the file writes them. Nothing is judged.

use std::collections::{BTreeMap, HashMap};

use solidcraft_kernel_api::import::{Handling, MarkedItem, MarkedKind, SecurityClass};

use super::p21::{Entity, Param};
use super::{Reader, text_param, usable_identifier};

/// How many classes are listed, how many items of each, and how many characters of each text.
const MAX_CLASSES: usize = 100;
const MAX_ITEMS: usize = 100;
const MAX_CHARS: usize = 1 << 16;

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
    /// How many times the product tree places each definition.
    placed: HashMap<u64, usize>,
}

fn is_version(e: &Entity) -> bool {
    e.has("PRODUCT_DEFINITION_FORMATION") || e.has("PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE")
}

fn is_definition(e: &Entity) -> bool {
    e.has("PRODUCT_DEFINITION") || e.has("PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS")
}

fn cut(text: String) -> String {
    match text.char_indices().nth(MAX_CHARS) {
        Some((end, _)) => format!("{}…", text.get(..end).unwrap_or_default()),
        None => text,
    }
}

impl Reader {
    /// What the file states about its handling. Classes past [`MAX_CLASSES`] are left out with a
    /// warning.
    pub(super) fn handling(&mut self) -> Handling {
        let mut found = solidcore_step::handling::read(&self.ex);
        found.sort_by_key(solidcore_step::handling::SecurityClass::is_bare);
        if let Some(more) = found.len().checked_sub(MAX_CLASSES).filter(|more| *more > 0) {
            self.warn(format!("the file states {more} more security classes than the {MAX_CLASSES} listed"));
            found.truncate(MAX_CLASSES);
        }
        let products = found.iter().any(|class| !class.items.is_empty()).then(|| self.products());
        let security = found
            .into_iter()
            .map(|class| {
                let (items, more_items) = products.as_ref().map(|products| self.marked_items(&class.items, products)).unwrap_or_default();
                SecurityClass { level: cut(class.level), name: cut(class.name), purpose: cut(class.purpose), items, more_items }
            })
            .collect();
        let skipped = self.ex.skipped;
        Handling { security, signatures: skipped.signatures, anchors: skipped.anchors, references: skipped.references }
    }

    /// The things the entities `ids` stand for, each once in the order of its first entity, and
    /// how many more than [`MAX_ITEMS`] there are.
    fn marked_items(&self, ids: &[u64], products: &Products) -> (Vec<MarkedItem>, usize) {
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
        let items = order.into_iter().take(MAX_ITEMS).map(|marked| self.marked_item(marked, found.get(&marked).copied().unwrap_or(0), products));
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
        if matches!(e.name(), "NEXT_ASSEMBLY_USAGE_OCCURRENCE" | "ASSEMBLY_COMPONENT_USAGE" | "SPECIFIED_HIGHER_USAGE_OCCURRENCE") {
            let definition = |i: usize| e.params().get(i).and_then(Param::as_ref_id);
            if let Some(version) = definition(4).and_then(version_of) {
                let parent = definition(3).and_then(|parent| products.placed.get(&parent)).copied().unwrap_or(0);
                return Some((Marked::Placed(version), parent));
            }
        }
        whole(if e.has("DOCUMENT") || e.has("DOCUMENT_FILE") { Marked::Document(id) } else { Marked::Record(id) })
    }

    fn marked_item(&self, marked: Marked, usages: usize, products: &Products) -> MarkedItem {
        let placed = |version: &u64| -> usize {
            let definitions = products.definitions.get(version).into_iter().flatten();
            definitions.filter_map(|d| products.placed.get(d)).fold(0, |sum, n| sum.saturating_add(*n))
        };
        let version_item = |version: u64, kind, placements| {
            let (name, revision) = self.version_name(version, products);
            MarkedItem { kind, name: cut(name), revision: cut(revision), placements }
        };
        let plain = |kind, name, placements| MarkedItem { kind, name: cut(name), revision: String::new(), placements };
        match marked {
            Marked::Version(version) => version_item(version, MarkedKind::Part, placed(&version)),
            Marked::Placed(version) => version_item(version, MarkedKind::Placement, usages),
            Marked::Product(product) => {
                let versions = products.versions.get(&product).into_iter().flatten();
                let placements = versions.map(placed).fold(0, usize::saturating_add);
                plain(MarkedKind::Part, self.labelled(product, "PRODUCT"), placements)
            }
            Marked::Document(document) => plain(MarkedKind::Document, self.labelled(document, "DOCUMENT"), 0),
            Marked::Record(record) => plain(MarkedKind::Record, self.record_name(record), 0),
        }
    }

    /// The name of the product `version` is a version of, as the product tree shows it, and the
    /// version's id where the file gives a real one.
    fn version_name(&self, version: u64, products: &Products) -> (String, String) {
        let params = self.ex.get(version).map(Entity::params).unwrap_or_default();
        let shown = products.definitions.get(&version).into_iter().flatten().find_map(|definition| self.given_product_name(*definition));
        let product = params.get(2).and_then(Param::as_ref_id).filter(|product| self.ex.get(*product).is_some());
        let name = shown.unwrap_or_else(|| product.map_or_else(|| self.record_name(version), |product| self.labelled(product, "PRODUCT")));
        (name, Some(text_param(params.first())).filter(|id| usable_identifier(id)).unwrap_or_default())
    }

    /// The name of a product or document, else its id, else its record's name.
    fn labelled(&self, id: u64, record: &str) -> String {
        let params = self.ex.get(id).map(|e| e.record(record).unwrap_or_else(|| e.params())).unwrap_or_default();
        let given = [1, 0].into_iter().map(|i| text_param(params.get(i))).find(|label| !label.is_empty());
        given.unwrap_or_else(|| self.record_name(id))
    }

    /// `CONTRACT #12`.
    fn record_name(&self, id: u64) -> String {
        format!("{} #{id}", self.ex.get(id).map(Entity::name).unwrap_or_default())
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

    /// How many times the product tree places each of `definitions`: once for a top-level one, and
    /// for a component once for every placement of each assembly that uses it. A definition in or
    /// under a loop, or under a missing one, has the count of the top-level products that lead to
    /// it.
    fn placed_definitions<'a>(&self, definitions: impl Iterator<Item = &'a u64>) -> HashMap<u64, usize> {
        let component = |usage: &u64| self.ex.get(*usage).and_then(|e| e.params().get(4)).and_then(Param::as_ref_id);
        // The usages of each component whose assembly is not counted yet.
        let mut waiting: HashMap<u64, usize> = HashMap::new();
        for used in self.children.values().flatten().filter_map(component) {
            *waiting.entry(used).or_default() += 1;
        }
        let mut ready: Vec<u64> = definitions.copied().filter(|definition| !waiting.contains_key(definition)).collect();
        let mut placed: HashMap<u64, usize> = ready.iter().map(|definition| (*definition, 1)).collect();
        while let Some(assembly) = ready.pop() {
            let times = placed.get(&assembly).copied().unwrap_or(0);
            for used in self.children.get(&assembly).into_iter().flatten().filter_map(component) {
                let count = placed.entry(used).or_default();
                *count = count.saturating_add(times);
                if let Some(left) = waiting.get_mut(&used) {
                    *left = left.saturating_sub(1);
                    if *left == 0 {
                        ready.push(used);
                    }
                }
            }
        }
        placed
    }
}
