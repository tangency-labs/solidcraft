//! What came of the values a STEP file states to check an import with (its validation properties:
//! a part's volume, surface area and centre, …), for the import's report: each value as a row that
//! matches, differs or was not checked ([`StatedChecks`]), and a warning for what differs or was
//! not checked. solidcore reads and compares them ([`solidcore_step::validation`]); here they get
//! the names of the parts and their words.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use solidcore_step::validation::{
    Compared, Kind, Measured, Outcome, Part, PartItem, Quantity, RELATIVE, Reason, Row, Stated, Subject, check, covered,
};
use solidcraft_kernel_api::import::{
    IssueKind, StatedCheck, StatedChecks, StatedParts, StatedQuantity, StatedReason, StatedScope, StatedStatus, StatedValue,
};

use super::p21::Param;
use super::{IDENTITY, M4, Reader, placement_inverse, tessellated};
use crate::body::Body;

/// The most warnings that name a part whose value was not checked, and the most kinds of value a
/// warning lists: a file can leave thousands unreadable the same way. The report has every row.
const MAX_NAMED: usize = 100;
const MAX_KINDS: usize = 6;
/// The most bytes the rows of a report hold as paths (each row has its own copy).
const MAX_PATHS: usize = 1 << 25;
/// The most characters of a part's name a warning gives.
const MAX_NAME: usize = 200;

/// The room left for paths ([`MAX_PATHS`]), and what the path to each product and its own name take:
/// a file can state thousands of values for a part with a very long path, and one that does not fit
/// is never put together.
struct Paths {
    room: usize,
    to: HashMap<u64, usize>,
    own: HashMap<u64, usize>,
}

impl Reader {
    /// The values the file states checked against the bodies read, for the import's report, each
    /// part at the first place the walk read it: a row for each value, and a warning for each part
    /// that measures otherwise, or whose values could not be checked. Bodies the file hides are not
    /// counted. A file cut short at [`super::MAX_BODIES`] is not checked: its parts may be missing
    /// bodies unsaid. `None` for a read of one body, a piece of the file.
    pub(super) fn check_stated(&mut self) -> Option<StatedChecks> {
        let values = self.stated.take()?;
        let not_stated = self.places.keys().filter(|pd| !values.products.contains(pd)).count();
        let mut rows = if self.bodies_cut && !values.stated.is_empty() {
            self.note(
                IssueKind::StatedNotChecked,
                None,
                0,
                "the volume, area and centre the file states for its parts were not checked: not all of its bodies were read",
            );
            let not_read = |s: &Stated| Row {
                subject: Subject::Product(s.definition),
                kind: s.quantity.kind(),
                stated: Some(s.quantity),
                outcome: Outcome::NotChecked(Reason::NotImported),
                count: 1,
            };
            values.stated.iter().map(not_read).collect()
        } else {
            let rows = self.compared(&values.stated);
            self.note_stated(&rows);
            rows
        };
        self.note_stated(&values.unchecked);
        rows.extend(values.unchecked);
        let parts = self.stated_parts(&rows);
        let mut paths = Paths { room: MAX_PATHS, to: HashMap::new(), own: HashMap::new() };
        Some(StatedChecks { rows: rows.iter().map(|r| self.stated_check(r, &mut paths)).collect(), not_stated, limit: RELATIVE, parts })
    }

    /// The parts the walk read and how many of them have a value of each kind among `rows`. A value
    /// for an assembly is a total over the parts it places, so it is none for the bodies the
    /// assembly has itself.
    fn stated_parts(&self, rows: &[Row]) -> StatedParts {
        // A solid planned again stands for one planned before it, which holds what became of it.
        let bodies = || self.plan.iter().enumerate().filter(|(i, p)| !self.again.contains_key(i) && self.is_body(p.item));
        let (mut volume, mut area, mut centre) = (HashSet::new(), HashSet::new(), HashSet::new());
        for row in rows {
            let Subject::Product(pd) = row.subject else { continue };
            let Some(solid) = self.shaped.get(&pd).filter(|_| !self.places_parts(pd)) else { continue };
            match row.kind {
                Kind::Volume if *solid => volume.insert(pd),
                Kind::Area | Kind::WettedArea | Kind::SheetArea => area.insert(pd),
                Kind::Centre | Kind::SheetCentre => centre.insert(pd),
                _ => false,
            };
        }
        StatedParts {
            all: self.shaped.len(),
            with_solids: self.shaped.values().filter(|solid| **solid).count(),
            volume: volume.len(),
            area: area.len(),
            centre: centre.len(),
            loose_bodies: bodies().filter(|(_, p)| self.batches.get(p.batch).is_some_and(|b| b.owner.is_none())).count(),
            missing_bodies: bodies().filter(|(i, _)| self.made.get(*i).copied().flatten().is_none()).count().saturating_add(self.lost),
        }
    }

    /// Whether the file's item is a body its part is not whole without: neither triangles that only
    /// show an exact body of the file, nor an annotation or curves drawn as triangles.
    fn is_body(&self, item: u64) -> bool {
        !self.shown_exactly.contains_key(&item) && !self.ex.get(item).is_some_and(tessellated::is_no_body)
    }

    /// What came of the figures `stated`. Only the bodies they cover are measured, each taken back
    /// into its part's coordinates by the inverse of the place's world placement (so a placement
    /// that scales is undone too).
    fn compared(&self, stated: &[Stated]) -> Vec<Row> {
        if stated.is_empty() {
            return Vec::new();
        }
        let mut worlds: HashMap<u64, M4> = HashMap::new();
        let parts: Vec<Part> = self
            .read_parts
            .iter()
            .map(|(pd, assembly, world, planned)| {
                worlds.entry(*pd).or_insert(*world);
                let (bodies, items, left_out) = self.remap(planned);
                let shown = bodies
                    .iter()
                    .zip(items)
                    .filter(|(b, _)| !self.bodies.get(**b).is_some_and(|b| b.hidden))
                    .map(|(b, item)| PartItem { item, body: Some(*b) });
                let left_out = left_out.iter().filter(|l| self.is_body(l.item));
                let items = shown.chain(left_out.map(|l| PartItem { item: l.item, body: None })).collect();
                Part { definition: *pd, assembly: *assembly, items }
            })
            .collect();
        // Each covered body in its part's coordinates (its part's first place is the one checked).
        let mut world_of: HashMap<usize, M4> = HashMap::new();
        for part in &parts {
            let Some(world) = worlds.get(&part.definition) else { continue };
            for k in part.items.iter().filter_map(|i| i.body) {
                world_of.entry(k).or_insert(*world);
            }
        }
        let wanted = covered(stated, &parts);
        let back: Vec<(usize, Option<Body>)> = wanted
            .iter()
            .filter_map(|k| Some((*k, self.bodies.get(*k)?)))
            .map(|(k, b)| {
                let world = world_of.get(&k).copied().unwrap_or(IDENTITY);
                let own = if world == IDENTITY { Some(b.body.clone()) } else { crate::transform_matrix(&b.body, placement_inverse(&world)).ok() };
                (k, own)
            })
            .collect();
        let shown: Vec<(usize, &Body)> = back.iter().filter_map(|(k, b)| Some((*k, b.as_ref()?))).collect();
        let masses = crate::measure_mass_many(&shown.iter().map(|(_, b)| *b).collect::<Vec<_>>());
        let measured: BTreeMap<usize, Measured> = shown
            .iter()
            .zip(masses)
            .filter_map(|((k, b), m)| {
                let m = m.ok()?;
                let closed = self.bodies.get(*k).is_some_and(|i| i.closed);
                let centroid = [m.centroid.x, m.centroid.y, m.centroid.z];
                Some((*k, Measured { volume: m.volume, area: m.area, shells: b.shell_count(), centroid, closed }))
            })
            .collect();
        check(&self.ex, stated, &parts, &measured)
    }

    /// Warns about each of `rows` that differs or was not checked. The values that are not checked
    /// yet, whatever the file, share one warning.
    fn note_stated(&mut self, rows: &[Row]) {
        let (mut unsupported, mut kinds) = (0usize, BTreeSet::new());
        let mut labels: BTreeMap<Subject, String> = BTreeMap::new();
        let (mut named, mut more) = (0usize, 0usize);
        for row in rows {
            match row.outcome {
                Outcome::Matches(_) => {}
                Outcome::Differs(compared) => {
                    let label = labels.entry(row.subject).or_insert_with(|| self.stated_label(row.subject));
                    if let Some(text) = row.stated.map(|stated| differs(label, stated, compared)) {
                        self.note(IssueKind::StatedDiffers, None, 0, text);
                    }
                }
                Outcome::NotChecked(Reason::Kind | Reason::Subject) => {
                    unsupported = unsupported.saturating_add(row.count);
                    kinds.insert(self.unsupported(row));
                }
                Outcome::NotChecked(Reason::TooMany) => {
                    self.note(
                        IssueKind::StatedNotChecked,
                        None,
                        0,
                        format!("the file states more values than are read: {} of them were not checked", row.count),
                    );
                }
                Outcome::NotChecked(_) if named >= MAX_NAMED => more = more.saturating_add(row.count),
                Outcome::NotChecked(reason) => {
                    named += 1;
                    let (what, why) = (what(&row.kind), why(reason, &row.kind));
                    let text = if row.subject == Subject::Unknown {
                        format!("the {what} the file states was not checked: {why}")
                    } else {
                        format!("{}: its {what} the file states was not checked: {why}", self.stated_label(row.subject))
                    };
                    self.note(IssueKind::StatedNotChecked, None, 0, text);
                }
            }
        }
        if more > 0 {
            self.note(IssueKind::StatedNotChecked, None, 0, format!("{more} more values the file states were not checked"));
        }
        if unsupported > 0 {
            let values =
                if unsupported == 1 { "1 value the file states was".to_string() } else { format!("{unsupported} values the file states were") };
            let list: Vec<&str> = kinds.iter().take(MAX_KINDS).map(String::as_str).collect();
            let rest = if kinds.len() > MAX_KINDS { ", …" } else { "" };
            self.note(IssueKind::StatedNotChecked, None, 0, format!("{values} not checked, as this is not supported yet: {}{rest}", list.join(", ")));
        }
    }

    /// How a warning names what a value is stated for.
    fn stated_label(&self, subject: Subject) -> String {
        let (thing, product) = match subject {
            Subject::Product(pd) | Subject::Geometry(pd) => ("part", Some(pd)),
            Subject::Placement(nauo) => ("placement of", self.placed(nauo).1),
            Subject::Unknown => ("part", None),
        };
        let name: String = product.and_then(|pd| self.given_product_name(pd)).unwrap_or_default().trim().chars().take(MAX_NAME).collect();
        match (name.is_empty(), subject) {
            (false, _) => format!("{thing} '{name}'"),
            (true, Subject::Placement(_)) => "a placement".into(),
            (true, _) => "a part".into(),
        }
    }

    /// The assembly occurrence `nauo` places a product in, and that product.
    fn placed(&self, nauo: u64) -> (Option<u64>, Option<u64>) {
        let p = self.ex.get(nauo).map(|e| e.params()).unwrap_or_default();
        (p.get(3).and_then(Param::as_ref_id), p.get(4).and_then(Param::as_ref_id))
    }

    pub(super) fn places_parts(&self, pd: u64) -> bool {
        self.children.get(&pd).is_some_and(|c| !c.is_empty())
    }

    /// How a warning names a value that is not checked in any file yet.
    fn unsupported(&self, row: &Row) -> String {
        let what = what(&row.kind);
        match row.subject {
            _ if matches!(row.outcome, Outcome::NotChecked(Reason::Kind)) => what,
            Subject::Product(_) => format!("{what} of an assembly"),
            Subject::Placement(_) => format!("{what} of a placement"),
            Subject::Geometry(_) | Subject::Unknown => format!("{what} of a single solid or face"),
        }
    }

    /// The names from the root to product `pd` at the first place the walk read it.
    fn path_to(&self, pd: u64) -> Vec<String> {
        // Each product was first read below one read before it, so this ends at a root.
        let mut names: Vec<String> =
            std::iter::successors(Some(pd), |pd| self.places.get(pd).copied().flatten()).map(|pd| self.product_name(pd)).collect();
        names.reverse();
        names
    }

    /// The bytes the name of product `pd` takes in a path.
    fn name_size(&self, pd: u64, paths: &mut Paths) -> usize {
        *paths.own.entry(pd).or_insert_with(|| self.product_name(pd).len().saturating_add(size_of::<String>()))
    }

    /// The bytes [`Self::path_to`] `pd` takes.
    fn path_size(&self, pd: u64, paths: &mut Paths) -> usize {
        // Up to a product whose path is known, or to the root, and down again.
        let mut above = vec![pd];
        let mut size = 0usize;
        while let Some(at) = above.last() {
            if let Some(known) = paths.to.get(at) {
                size = *known;
                above.pop();
                break;
            }
            let Some(parent) = self.places.get(at).copied().flatten() else { break };
            above.push(parent);
        }
        for at in above.into_iter().rev() {
            size = size.saturating_add(self.name_size(at, paths));
            paths.to.insert(at, size);
        }
        size
    }

    /// The report's entry for `row`; its path is left out when there is no room for it in `paths`.
    fn stated_check(&self, row: &Row, paths: &mut Paths) -> StatedCheck {
        let of = |pd: u64| if self.places_parts(pd) { StatedScope::Assembly } else { StatedScope::Part };
        let (scope, to, child) = match row.subject {
            Subject::Product(pd) => (of(pd), Some(pd), None),
            Subject::Geometry(pd) => (StatedScope::Geometry, Some(pd), None),
            Subject::Placement(nauo) => {
                let (parent, child) = self.placed(nauo);
                (StatedScope::Placement, parent, child)
            }
            Subject::Unknown => (StatedScope::Unknown, None, None),
        };
        let size = to.map_or(0, |pd| self.path_size(pd, paths)).saturating_add(child.map_or(0, |pd| self.name_size(pd, paths)));
        let mut path = Vec::new();
        if let Some(left) = paths.room.checked_sub(size) {
            paths.room = left;
            path = to.map(|pd| self.path_to(pd)).unwrap_or_default();
            path.extend(child.map(|pd| self.product_name(pd)));
        }
        let (status, compared, reason) = match row.outcome {
            Outcome::Matches(c) => (StatedStatus::Matches, Some(c), None),
            Outcome::Differs(c) => (StatedStatus::Differs, Some(c), None),
            Outcome::NotChecked(reason) => (StatedStatus::NotChecked, None, Some(reason)),
        };
        let quantity = match &row.kind {
            Kind::Volume => StatedQuantity::Volume,
            Kind::Area => StatedQuantity::SurfaceArea,
            Kind::WettedArea => StatedQuantity::OuterSurfaceArea,
            Kind::SheetArea => StatedQuantity::SheetArea,
            Kind::Centre => StatedQuantity::Centre,
            Kind::SheetCentre => StatedQuantity::SheetCentre,
            Kind::Children => StatedQuantity::ChildCount,
            Kind::NotionalCentre => StatedQuantity::NotionalCentre,
            Kind::Other(_) => StatedQuantity::Other,
        };
        StatedCheck {
            scope,
            path,
            quantity,
            name: if let Kind::Other(name) = &row.kind { name.clone() } else { String::new() },
            stated: row.stated.map(value),
            measured: compared.map(|c| value(c.measured)),
            deviation: compared.map(|c| c.deviation),
            limit: compared.map(|c| c.limit),
            status,
            reason: reason.map(|reason| match reason {
                Reason::Unit => StatedReason::UnitNotRead,
                Reason::Value => StatedReason::ValueNotRead,
                Reason::NoPart => StatedReason::NoPart,
                Reason::Kind => StatedReason::KindNotSupported,
                Reason::Subject => StatedReason::ScopeNotSupported,
                Reason::NotImported => StatedReason::PartNotImported,
                Reason::NoBody => StatedReason::NoBody,
                Reason::Open => StatedReason::BodyOpen,
                Reason::Mesh => StatedReason::MeshBody,
                Reason::InnerShells => StatedReason::InnerShells,
                Reason::Unmeasured => StatedReason::NotMeasured,
                Reason::TooMany => StatedReason::TooMany,
            }),
            count: row.count,
        }
    }
}

fn value(quantity: Quantity) -> StatedValue {
    match quantity {
        Quantity::Volume(v) | Quantity::Area(v) | Quantity::WettedArea(v) | Quantity::SheetArea(v) => StatedValue::Number(v),
        Quantity::Centre(c) | Quantity::SheetCentre(c) => StatedValue::Point(c),
    }
}

/// How a warning names a kind of value.
fn what(kind: &Kind) -> String {
    match kind {
        Kind::Volume => "volume".into(),
        Kind::Area => "surface area".into(),
        Kind::WettedArea => "outer surface area".into(),
        Kind::SheetArea => "sheet area".into(),
        Kind::Centre => "centre".into(),
        Kind::SheetCentre => "sheet centre".into(),
        Kind::Children => "number of children".into(),
        Kind::NotionalCentre => "notional solids centre".into(),
        Kind::Other(name) if name.is_empty() => "value without a name".into(),
        Kind::Other(name) => format!("`{name}`"),
    }
}

/// Why a value of `kind` was not checked, after a colon.
fn why(reason: Reason, kind: &Kind) -> &'static str {
    match reason {
        Reason::Unit => "its unit could not be read",
        Reason::Value => "it has no value that could be read",
        Reason::NoPart => "the file does not say which part it is for",
        Reason::NotImported => "some of its bodies were not imported",
        Reason::NoBody if matches!(kind, Kind::SheetArea | Kind::SheetCentre) => "no visible surface body of it came in",
        Reason::NoBody => "no visible solid of it came in",
        Reason::Open => "some of its solids came in as open surfaces",
        Reason::Mesh => "some of its bodies are meshes",
        Reason::InnerShells => "some of its solids have inner shells",
        Reason::Unmeasured => "some of its bodies could not be measured",
        Reason::Kind | Reason::Subject => "this is not supported yet",
        Reason::TooMany => "the file states more values than are read",
    }
}

/// The warning for a value `label`'s bodies do not match.
fn differs(label: &str, stated: Quantity, compared: Compared) -> String {
    let (what, off) = (what(&stated.kind()), compared.deviation);
    match (value(stated), value(compared.measured)) {
        (StatedValue::Point([sx, sy, sz]), StatedValue::Point([x, y, z])) => format!(
            "{label}: the file states its {what} at ({sx:.4}, {sy:.4}, {sz:.4}) mm; it imported at ({x:.4}, {y:.4}, {z:.4}) mm, {off:.4} mm away"
        ),
        (StatedValue::Number(stated), StatedValue::Number(measured)) => {
            let unit = if what == "volume" { "mm³" } else { "mm²" };
            let percent = if stated == 0.0 { String::new() } else { format!(" ({:.3}% off)", 100.0 * off / stated.abs()) };
            format!("{label}: the file states its {what} as {stated:.6} {unit}; it imported as {measured:.6} {unit}{percent}")
        }
        // The two are figures of one kind.
        _ => format!("{label}: its {what} is not what the file states"),
    }
}
