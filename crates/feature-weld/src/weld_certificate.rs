//! Welder certificates (#24180 W72): what a welder's own certificate says, in the user's words, and how
//! a weld stands to it. The fields are the variables AWS D1.1/D1.1M:2025 has a performance
//! qualification record list (6.20, 6.21 and Table 6.13; weld types 6.19). The ranges are typed as the
//! certificate prints them, or as [`iso9606`] proposes them; nothing says a welder is qualified.
//!
//! They are data about people: kept in the user's own library alone, never in a design.
pub mod iso9606;

use crate::weld::{WeldSettings, plain};
use crate::weld_cover::{Fit, Part, Point};
use crate::weld_procedure::{Cover, MAX_LISTED, named};
use serde::{Deserialize, Serialize};

/// One more range of a certificate: of another test piece, of the fillet welds tested with a butt weld, or of one process of
/// several (ISO 9606-1:2012 clause 10, 5.4 and Table 1).
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FurtherRange {
    /// What it covers.
    pub cover: Cover,
    /// With or without backing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backing: Option<String>,
    /// The filler or electrode group.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filler_group: Option<String>,
    /// The coverings or cores of the filler.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filler_types: Option<String>,
    /// The layers of fillet welds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layers: Option<String>,
}

impl std::fmt::Debug for FurtherRange {
    /// Nothing of it, as of the certificate: a text typed here may name a person.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FurtherRange").finish_non_exhaustive()
    }
}

/// A welder's certificate as it is printed. A welder has one of each number.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WelderCertificate {
    /// The welder's identity or stamp.
    pub welder_id: String,
    /// The certificate's or record's number.
    pub certificate_no: String,
    /// The welder's name, where the user wants it kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The standard it is to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standard: Option<String>,
    /// Its designation, as printed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// What it covers (Table 6.13 (1), (3) and (4); weld types 6.19).
    pub cover: Cover,
    /// Vertical progression, up or down (Table 6.13 (5)).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progression: Option<String>,
    /// With or without backing (Table 6.13 (6)).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backing: Option<String>,
    /// The filler or electrode group (Table 6.13 (2)).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filler_group: Option<String>,
    /// The coverings or cores of the filler, by their letters (ISO 9606-1:2012 Tables 4 and 5): `S, M`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filler_types: Option<String>,
    /// The layers of fillet welds, `sl` or `sl, ml` (ISO 9606-1:2012 Table 12).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layers: Option<String>,
    /// Its further ranges.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<FurtherRange>,
    /// Whether for multiple electrodes (Table 6.13 (7)).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multiple_electrodes: Option<bool>,
    /// The last day it is valid, `YYYY-MM-DD`, where the certificate prints one (D1.1 6.2.3.1 gives
    /// none).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<String>,
    /// Anything else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl std::fmt::Debug for WelderCertificate {
    /// Nothing of it: such text ends in logs and problem reports.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WelderCertificate").finish_non_exhaustive()
    }
}

/// Whether `text` is a day of the calendar written `YYYY-MM-DD`: two such texts are in the order of
/// their days.
pub fn day_valid(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes.iter().enumerate().any(|(at, b)| if at == 4 || at == 7 { *b != b'-' } else { !b.is_ascii_digit() }) {
        return false;
    }
    let number = |digits: &[u8]| digits.iter().fold(0u32, |n, digit| n * 10 + u32::from(digit - b'0'));
    let (year, month, day) = (number(&bytes[..4]), number(&bytes[5..7]), number(&bytes[8..]));
    let days = match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    (1..=days).contains(&day)
}

impl WelderCertificate {
    /// Every text one plain line, the cover valid, the day a real one.
    pub fn validate(&self) -> Result<(), String> {
        named("welder_id", &self.welder_id, 64)?;
        named("certificate_no", &self.certificate_no, 64)?;
        for (name, text, max) in [
            ("name", &self.name, 128),
            ("standard", &self.standard, 128),
            ("code", &self.code, 256),
            ("progression", &self.progression, 64),
            ("backing", &self.backing, 128),
            ("filler_group", &self.filler_group, 128),
            ("filler_types", &self.filler_types, 128),
            ("layers", &self.layers, 64),
            ("note", &self.note, 256),
        ] {
            plain(name, text.as_deref(), max)?;
        }
        if self.valid_until.as_deref().is_some_and(|day| !day_valid(day)) {
            return Err("valid_until must be a day as YYYY-MM-DD".into());
        }
        if self.more.len() > MAX_LISTED {
            return Err(format!("more: at most {MAX_LISTED}"));
        }
        for own in &self.more {
            for (name, text, max) in [
                ("backing", &own.backing, 128),
                ("filler_group", &own.filler_group, 128),
                ("filler_types", &own.filler_types, 128),
                ("layers", &own.layers, 64),
            ] {
                plain(name, text.as_deref(), max)?;
            }
            own.cover.validate()?;
        }
        self.cover.validate()
    }

    /// Whether it is no longer valid on the day `on` ([`day_valid`]); the day it is valid until is its
    /// last.
    pub fn expired(&self, on: &str) -> bool {
        self.valid_until.as_deref().is_some_and(|last| last < on)
    }

    /// Whether its range of pipes takes in plates: ISO 9606-1:2012 5.3 a, a test on a pipe over 25 mm, whose range has
    /// no end (Table 7: up to 25 mm it ends at twice the pipe's), and 5.3 b, one on a plate, from 500 mm.
    fn covers_plates(&self) -> bool {
        self.standard.as_ref().is_some_and(|own| own.contains("9606-1"))
            && self.cover.outside_diameter_mm.is_some_and(|range| range.max.is_none() && range.min.is_some_and(|min| min >= 25.0))
    }

    /// `weld`, which joins `parts`, against what the certificate covers, point by point. A weld does not
    /// hold its progression or number of electrodes, so what the certificate says of those is for a
    /// person to tell, and of its filler group where the weld's filler does not tell its own. Backing is compared for a
    /// butt weld and ISO 9606-1 (Table 11), and is none for a fillet weld there. The material is a point only where the certificate names one:
    /// Table 6.13 has none. The pipe diameter is none between plates where the certificate covers those too. With further
    /// ranges it is the one that fits the weld best, for each side of it where the two are different welds.
    pub fn compare(&self, weld: &WeldSettings, parts: &[Part]) -> Vec<Point> {
        if self.more.is_empty() {
            return self.compare_first(weld, parts);
        }
        let Some((near, far)) = weld.sides_apart() else { return self.compare_best(weld, parts) };
        let mut points = self.compare_best(&near, parts);
        for other in self.compare_best(&far, parts) {
            match points.iter_mut().find(|own| own.on == other.on) {
                Some(own) if own.fit < other.fit => *own = other,
                Some(_) => {}
                None => points.push(other),
            }
        }
        points
    }

    /// [`Self::compare`] with the one of its ranges that fits `weld` best: its weld type and process first.
    fn compare_best(&self, weld: &WeldSettings, parts: &[Part]) -> Vec<Point> {
        let count = |points: &[Point], fit: Fit, only: &[&str]| {
            points.iter().filter(|point| point.fit == fit && (only.is_empty() || only.contains(&point.on))).count()
        };
        let further = self.more.iter().map(|own| {
            let own = own.clone();
            let alone = Self {
                standard: self.standard.clone(),
                cover: own.cover,
                progression: self.progression.clone(),
                backing: own.backing,
                filler_group: own.filler_group,
                filler_types: own.filler_types,
                layers: own.layers,
                multiple_electrodes: self.multiple_electrodes,
                ..Self::default()
            };
            alone.compare_first(weld, parts)
        });
        let all = std::iter::once(self.compare_first(weld, parts)).chain(further);
        let worse = |points: &Vec<Point>| {
            (count(points, Fit::Outside, &["weld_kinds", "processes"]), count(points, Fit::Outside, &[]), count(points, Fit::NotChecked, &[]))
        };
        all.min_by_key(worse).unwrap_or_default()
    }

    /// [`Self::compare`] with its first range alone.
    fn compare_first(&self, weld: &WeldSettings, parts: &[Part]) -> Vec<Point> {
        let mut points = self.cover.compare(weld, parts);
        if self.cover.materials.is_empty() && self.cover.material_group.is_none() {
            points.retain(|point| point.on != "materials");
        }
        if self.covers_plates() && !parts.is_empty() && parts.iter().all(|part| part.plate) {
            points.retain(|point| point.on != "outside_diameter_mm");
        }
        let unknown = [
            ("progression", self.progression.is_some()),
            ("backing", self.backing.is_some()),
            ("filler_group", self.filler_group.is_some()),
            ("filler_types", self.filler_types.is_some()),
            ("layers", self.layers.is_some()),
            ("multiple_electrodes", self.multiple_electrodes.is_some()),
        ];
        let point = |on| Point { on, fit: Fit::NotChecked, found: Vec::new(), sizes: Vec::new() };
        points.extend(unknown.into_iter().filter(|(_, said)| *said).map(|(on, _)| point(on)));
        if self.standard.as_ref().is_some_and(|own| own.contains("9606-1"))
            && let (Some(groups), Some(filler)) = (&self.filler_group, &weld.filler)
            && let Some(covers) = iso9606::covers_filler(groups, filler)
            && let Some(own) = points.iter_mut().find(|point| point.on == "filler_group")
        {
            (own.fit, own.found) = (if covers { Fit::Fits } else { Fit::Outside }, vec![filler.clone()]);
        }
        if self.standard.as_ref().is_some_and(|own| own.contains("9606-1")) && weld.other_side.is_none() {
            if weld.weld_type == "fillet" {
                points.retain(|point| point.on != "backing");
            } else if weld.weld_type == "butt"
                && let Some((covers, has)) = self.backing.as_deref().and_then(|text| iso9606::covers_backing(text, weld))
                && let Some(own) = points.iter_mut().find(|point| point.on == "backing")
            {
                (own.fit, own.found) = (if covers { Fit::Fits } else { Fit::Outside }, vec![has.to_owned()]);
            }
        }
        if self.standard.as_ref().is_some_and(|own| own.contains("9606-1")) {
            // (Table 12 is for fillet welds)
            if weld.weld_type != "fillet" {
                points.retain(|point| point.on != "layers");
            }
            let types = self.filler_types.as_deref().and_then(|text| iso9606::covers_type(text, weld));
            let layers = self.layers.as_deref().and_then(|text| iso9606::covers_layers(text, weld));
            let told = types.map(|(covers, has)| ("filler_types", covers, has.to_owned())).into_iter();
            for (on, covers, has) in told.chain(layers.map(|(covers, has)| ("layers", covers, has))) {
                if let Some(own) = points.iter_mut().find(|point| point.on == on) {
                    own.fit = if covers { Fit::Fits } else { Fit::Outside };
                    own.found = Some(has).filter(|has| !has.is_empty()).into_iter().collect();
                }
            }
        }
        points
    }
}

#[cfg(test)]
#[path = "weld_certificate_tests.rs"]
mod tests;
