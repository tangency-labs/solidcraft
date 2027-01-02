//! Observed clearance is a single signed contribution. Sample a complete mating,
//! never two independent marginal histograms unless explicitly requested.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use solidcraft_doc::expr::{Kind, unit_info};
use solidcraft_feature_tolerance::study::MAX_NAME;

use super::preview;
use crate::schema::tolerance_study::{MatingInput, StudyAcquisition, StudyMating, StudyMatingPolicy, StudyPopulation, StudyReadings};

fn identity(id: &str) -> bool {
    !id.is_empty() && id.trim() == id && id.chars().nth(MAX_NAME).is_none() && !id.chars().any(char::is_control)
}

// Escape the escape character first so a literal "%2F" stays distinct from a slash.
fn reading_id(row: &StudyAcquisition) -> String {
    let field = |s: &str| s.replace('%', "%25").replace('/', "%2F");
    format!("{}/{}", field(&row.report), field(&row.acquisition))
}

fn in_mm(value: f64, scale: f64, field: &str) -> Result<f64, String> {
    let mm = value * scale;
    if !mm.is_finite() {
        return Err(format!("{field} is out of range"));
    }
    if value != 0.0 && mm == 0.0 {
        return Err(format!("{field} is too small to resolve in mm"));
    }
    Ok(mm)
}

fn readings(source: &StudyReadings) -> Result<Cow<'_, [StudyAcquisition]>, String> {
    let (csv, column) = match source {
        StudyReadings::Records(rows) if rows.len() <= 4096 => return Ok(Cow::Borrowed(rows)),
        StudyReadings::Csv { csv, column } if csv.len() <= preview::MAX_BYTES && identity(column) => (csv, column),
        _ => return Err("give up to 4096 readings or a CSV of at most 256 KiB and a size column".into()),
    };
    let text = solidcraft_doc::csv::line_feeds(csv.strip_prefix('\u{feff}').unwrap_or(csv));
    let mut lines = text.lines();
    let header = lines.next().ok_or("missing acquisition header")?;
    let separator = solidcraft_doc::csv::separator(header);
    let headings = preview::fields(header, separator)?;
    let names = ["report", "acquisition", "assembly", "component", "revision", "operation", column.as_str()];
    if names.iter().collect::<BTreeSet<_>>().len() != names.len() {
        return Err("choose a size column apart from the identities".into());
    }
    let mut indices = [0; 7];
    for (index, name) in indices.iter_mut().zip(names) {
        let mut found = headings.iter().enumerate().filter(|(_, s)| s.trim() == name);
        *index = found.next().ok_or_else(|| format!("missing column {name}"))?.0;
        if found.next().is_some() {
            return Err(format!("ambiguous column {name}"));
        }
    }
    let [report, acquisition, assembly, component, revision, operation, value] = indices;
    let mut rows = Vec::new();
    for (i, line) in lines.enumerate() {
        if i >= 4096 {
            return Err("use at most 4096 acquisitions per side".into());
        }
        let cells = preview::fields(line, separator)?;
        if cells.len() != headings.len() {
            return Err(format!("line {}: wrong column count", i + 2));
        }
        let get = |j: usize| cells.get(j).cloned().ok_or("missing field");
        rows.push(StudyAcquisition {
            report: get(report)?,
            acquisition: get(acquisition)?,
            assembly: get(assembly)?,
            component: get(component)?,
            revision: get(revision)?,
            operation: get(operation)?,
            value: preview::size(&get(value)?, 1.0, 0.0).map_err(|why| format!("line {}: {why}", i + 2))?,
        });
    }
    Ok(Cow::Owned(rows))
}

fn records<'a>(
    input: &MatingInput,
    rows: &'a [StudyAcquisition],
    scale: f64,
    excluded: &mut Vec<String>,
) -> Result<BTreeMap<&'a str, &'a StudyAcquisition>, String> {
    let mut ids = BTreeMap::new();
    let mut chosen = BTreeMap::new();
    for row in rows {
        let StudyAcquisition { assembly, component, revision, operation, report, acquisition, value } = row;
        if ![assembly, component, revision, operation, report, acquisition].into_iter().all(|s| identity(s)) {
            return Err("give finite readings and nonempty, bounded identities".into());
        }
        let key = (report, acquisition);
        let label = reading_id(row);
        in_mm(*value, scale, "reading").map_err(|why| format!("{label}: {why}"))?;
        if let Some(first) = ids.insert(key, row) {
            if (first.assembly.as_str(), &first.component, &first.revision, &first.operation, first.value)
                != (assembly.as_str(), component, revision, operation, *value)
            {
                return Err(format!("{label}: conflicting replay"));
            }
            excluded.push(format!("{label}: replay"));
        } else if revision != &input.revision || operation != &input.operation {
            excluded.push(format!("{label}: wrong revision or operation"));
        } else if !input.links.iter().any(|link| link.assembly == *assembly) {
            excluded.push(format!("{label}: assembly outside the population"));
        } else {
            // One vote per component. Choose the least report and acquisition ids
            // so sorting files or replaying one changes nothing.
            if let Some(old) = chosen.insert(component.as_str(), row) {
                if old.assembly != *assembly {
                    return Err(format!("{label}: component in two assemblies"));
                }
                let (keep, omit) = if (&old.report, &old.acquisition) < key { (old, row) } else { (row, old) };
                chosen.insert(component, keep);
                excluded.push(format!("{}: repeat", reading_id(omit)));
            }
        }
    }
    Ok(chosen)
}

pub(super) fn population(input: &MatingInput) -> Result<StudyPopulation, String> {
    if input.links.is_empty() || input.links.len() > 64 || !identity(&input.operation) || !identity(&input.revision) {
        return Err("give a revision, operation, 1 to 64 assembly links and at most 4096 readings per side".into());
    }
    let Some((Kind::Length, scale)) = unit_info(input.unit.trim()) else { return Err("give a length unit for the mating".into()) };
    let mut excluded = Vec::new();
    let bore_rows = readings(&input.bores)?;
    let pin_rows = readings(&input.pins)?;
    let mut bores = records(input, &bore_rows, scale, &mut excluded)?;
    let mut pins = records(input, &pin_rows, scale, &mut excluded)?;
    let (mut assemblies, mut components) = (BTreeSet::new(), BTreeSet::new());
    let mut complete = BTreeMap::new();
    let mut pairs = Vec::new();
    let pair = |b: &StudyAcquisition, p: &StudyAcquisition, weight: f64| -> Result<StudyMating, String> {
        Ok(StudyMating {
            assembly: b.assembly.clone(),
            pin_assembly: p.assembly.clone(),
            bore_component: b.component.clone(),
            pin_component: p.component.clone(),
            bore: reading_id(b),
            pin: reading_id(p),
            clearance_mm: in_mm(b.value - p.value, scale, "clearance")?,
            weight,
        })
    };
    for link in &input.links {
        if ![&link.assembly, &link.bore, &link.pin].into_iter().all(|s| identity(s))
            || !assemblies.insert(&link.assembly)
            || !components.insert(&link.bore)
            || !components.insert(&link.pin)
        {
            return Err("give distinct assembly and component identities".into());
        }
        let members = (bores.remove(link.bore.as_str()), pins.remove(link.pin.as_str()));
        let (Some(b), Some(p)) = members else {
            if let Some(row) = members.0.or(members.1) {
                excluded.push(format!("{}: missing partner", reading_id(row)));
            }
            excluded.push(format!("{}: missing bore or pin", link.assembly));
            continue;
        };
        if b.assembly != link.assembly || p.assembly != link.assembly {
            excluded.push(format!("{}: broken membership", link.assembly));
            pairs.push(pair(b, p, 0.0)?);
            continue;
        }
        complete.insert(link.assembly.clone(), (b, p));
    }
    for row in bores.into_values().chain(pins.into_values()) {
        excluded.push(format!("{}: unlinked component", reading_id(row)));
    }
    let n = complete.len();
    let independent = input.policy == StudyMatingPolicy::Independent;
    let count = if independent { n * n } else { n };
    for &(b, p) in complete.values() {
        if independent {
            for &(_, mate) in complete.values() {
                pairs.push(pair(b, mate, 1.0 / count as f64)?);
            }
        } else {
            pairs.push(pair(b, p, 1.0 / count as f64)?);
        }
    }
    let interference = (count > 0).then(|| pairs.iter().filter(|p| p.clearance_mm < 0.0 && p.weight > 0.0).count() as f64 / count as f64);
    excluded.sort();
    Ok(StudyPopulation { policy: input.policy, eligible: complete.into_keys().collect(), excluded, pairs, interference })
}
