//! Identify the sheets left out of the import, using only links in the parsed exchange.
//! ISO 10303-442, WG12 N11521: a sheet revision is a presentation area. Its revision
//! identifier is independent of the drawing revision named by a sheet usage.

use super::{BTreeMap, BTreeSet, Entity, Exchange, Param, too_long};

// Bound the extra messages and reverse index, even for a file made entirely of sheets.
const MAX_SHEETS: usize = 4096;

// A simple usage carries its own references. A complex usage carries them in
// AREA_IN_SET. Keep every candidate even when one of those parts is repeated.
fn targets(usage: &Entity) -> impl Iterator<Item = u64> + '_ {
    usage.records.iter().filter_map(|r| match r.name.as_str() {
        "AREA_IN_SET" | "DRAWING_SHEET_REVISION_USAGE" => r.params.first().and_then(Param::as_ref_id),
        _ => None,
    })
}

// Keep only IDs from definitions the parser discards. One extra ID signals overflow.
#[derive(Default)]
pub(super) struct Discarded {
    sheets: BTreeSet<u64>,
    targets: BTreeSet<u64>,
}

impl Discarded {
    pub(super) fn record(&mut self, id: u64, e: &Entity) {
        if self.sheets.len() <= MAX_SHEETS && e.has("DRAWING_SHEET_REVISION") {
            self.sheets.insert(id);
        }
        if self.targets.len() <= MAX_SHEETS && e.has("DRAWING_SHEET_REVISION_USAGE") {
            for sheet in targets(e) {
                self.targets.insert(sheet);
                if self.targets.len() > MAX_SHEETS {
                    break;
                }
            }
        }
    }
}

pub(super) fn report(ex: &Exchange, discarded: Discarded, not_read: &mut Vec<String>) -> crate::Result<()> {
    let mut sheets = discarded.sheets;
    for (i, (&id, e)) in ex.entities.iter().enumerate() {
        if i.is_multiple_of(4096) && crate::watch::cancelled() {
            return Err(crate::watch::cancelled_error("STEP import"));
        }
        if e.has("DRAWING_SHEET_REVISION") {
            sheets.insert(id);
            if sheets.len() > MAX_SHEETS {
                break;
            }
        }
    }
    if sheets.is_empty() {
        return Ok(());
    }
    if sheets.len() > MAX_SHEETS || ex.duplicates.len() > MAX_SHEETS {
        not_read.push("drawing sheets: too many sheets or repeated record numbers to list them safely".into());
        return Ok(());
    }
    if discarded.targets.len() > MAX_SHEETS {
        not_read.push("drawing sheets: too many sheet usages to list them safely".into());
        return Ok(());
    }
    // The parser keeps the first definition of a duplicate ID. Entity::record likewise
    // returns only the first matching part of a complex instance. Neither is a tie-breaker.
    let mut duplicates: BTreeSet<_> = ex.duplicates.iter().copied().collect();
    let mut uses: BTreeMap<_, _> = discarded.targets.into_iter().map(|id| (id, None)).collect();
    let mut numbers = BTreeMap::new();
    for (i, (&id, e)) in ex.entities.iter().enumerate() {
        if i.is_multiple_of(4096) && crate::watch::cancelled() {
            return Err(crate::watch::cancelled_error("STEP import"));
        }
        if e.is_complex() && e.records.iter().enumerate().any(|(i, r)| e.records.iter().take(i).any(|p| p.name == r.name)) {
            duplicates.insert(id);
            if duplicates.len() > MAX_SHEETS {
                not_read.push("drawing sheets: too many repeated records to list them safely".into());
                return Ok(());
            }
        }
        let Some(usage) = e.record("DRAWING_SHEET_REVISION_USAGE") else { continue };
        // In a complex instance the two references are on AREA_IN_SET.
        let (area, number) = match e.record("AREA_IN_SET") {
            Some(area) => (area, usage),
            None => usage.split_at_checked(2).unwrap_or((usage, &[])),
        };
        let link = match (area, number) {
            ([Param::Ref(_), Param::Ref(rev)], [n]) if !duplicates.contains(&id) => identifier(n).map(|n| (*rev, n)),
            _ => None,
        };
        // A drawing revision cannot use the same sheet number twice. Nor can we pick
        // one of several uses of a sheet, even when only one of them reads.
        if let Some(key) = link {
            numbers.entry(key).and_modify(|unique| *unique = false).or_insert(true);
        }
        for sheet in targets(e) {
            uses.entry(sheet).and_modify(|one| *one = None).or_insert(link);
            if uses.len() > MAX_SHEETS || numbers.len() > MAX_SHEETS {
                not_read.push("drawing sheets: too many sheet usages to list them safely".into());
                return Ok(());
            }
        }
    }
    let source = Source { ex, duplicates };
    for id in sheets {
        let Some(sheet) = source.get(id) else {
            not_read.push(format!("drawing sheet #{id}: repeated record, revision and layout unresolved"));
            continue;
        };
        let (items, revision) = match (sheet.record("REPRESENTATION"), sheet.record("DRAWING_SHEET_REVISION")) {
            (Some([_, Param::List(items), _]), Some([rev])) | (None, Some([_, Param::List(items), _, rev])) => (items.as_slice(), identifier(rev)),
            _ => (&[][..], None),
        };
        let drawing = match uses.get(&id) {
            None => "drawing revision unresolved (no usage)".into(),
            Some(None) => "drawing revision unresolved (invalid or multiple usages)".into(),
            Some(Some(key)) if numbers.get(key) != Some(&true) => "drawing revision unresolved (repeated sheet number)".into(),
            Some(Some((rev, n))) => source.drawing(*rev, n).unwrap_or_else(|| format!("drawing revision unresolved (invalid reference #{rev})")),
        };
        let layout = match source.layout(items) {
            Ok(Some(layout)) => format!("layout #{layout}"),
            Ok(None) => "layout unresolved".into(),
            Err(why) => format!("layout unresolved ({why})"),
        };
        let revision = revision.unwrap_or("unresolved");
        not_read.push(format!("drawing sheet #{id}, sheet revision {revision}, {drawing}, {layout}: not brought in"));
    }
    Ok(())
}

// Never turn a truncated identifier into another sheet's number or let a label add a line.
fn identifier(value: &Param) -> Option<&str> {
    let s = value.as_str()?;
    (!too_long(s) && !s.trim().is_empty() && !s.chars().any(char::is_control)).then_some(s)
}

struct Source<'a> {
    ex: &'a Exchange,
    duplicates: BTreeSet<u64>,
}

impl Source<'_> {
    fn get(&self, id: u64) -> Option<&Entity> {
        self.ex.get(id).filter(|_| !self.duplicates.contains(&id))
    }

    fn drawing(&self, id: u64, sheet_number: &str) -> Option<String> {
        let [revision, Param::Ref(def), _] = self.get(id)?.record("DRAWING_REVISION")? else { return None };
        let [number, _] = self.get(*def)?.record("DRAWING_DEFINITION")? else { return None };
        Some(format!("sheet {sheet_number} of drawing {} revision {} (#{id})", identifier(number)?, identifier(revision)?))
    }

    // Follow only a sheet's own symbols, never a shared view, a sequence or a similar name.
    // A symbol occurrence wraps its symbol in STYLED_ITEM. ANNOTATION_SYMBOL inherits
    // MAPPED_ITEM, whose mapping source points to the map, not to the layout itself.
    fn layout(&self, items: &[Param]) -> Result<Option<u64>, &'static str> {
        let mut layout = None;
        let target = |p: &Param| p.as_ref_id().and_then(|id| self.get(id)).ok_or("missing or repeated reference");
        for item in items {
            let mut symbol = target(item)?;
            if let Some(occurrence) = symbol.record("ANNOTATION_SYMBOL_OCCURRENCE") {
                symbol = match (symbol.record("STYLED_ITEM"), occurrence) {
                    (Some([_, item]), []) | (None, [_, _, item]) => target(item)?,
                    _ => return Err("invalid symbol occurrence"),
                };
            }
            if !symbol.has("ANNOTATION_SYMBOL") {
                continue;
            }
            let map = match (symbol.record("MAPPED_ITEM"), symbol.record("ANNOTATION_SYMBOL")) {
                (Some([map, _]), Some([])) | (None, Some([_, map, _])) => target(map)?,
                _ => return Err("invalid symbol"),
            };
            let mapped = match (map.record("REPRESENTATION_MAP"), map.record("SYMBOL_REPRESENTATION_MAP")) {
                (Some([_, Param::Ref(id)]), Some([])) | (None, Some([_, Param::Ref(id)])) => *id,
                _ => return Err("invalid symbol map"),
            };
            let representation = self.get(mapped).ok_or("missing or repeated mapped representation")?;
            let Some(layout_record) = representation.record("DRAWING_SHEET_LAYOUT") else { continue };
            let fields = representation.record("REPRESENTATION").unwrap_or(layout_record);
            if !matches!(fields, [Param::Str(_), Param::List(_), Param::Ref(_)]) {
                return Err("invalid sheet layout");
            }
            if layout.replace(mapped).is_some_and(|previous| previous != mapped) {
                return Err("multiple layouts");
            }
        }
        Ok(layout)
    }
}
