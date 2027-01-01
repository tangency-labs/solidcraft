//! Weld-on parts as the design saves them (W207): a standard part, the one weld that holds all its placements, and how
//! they were set out. The part itself is in [`crate::Document::parts`]; its weld is an ordinary weld.
use std::collections::BTreeMap;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

/// The most places one weld-on part is put at.
pub const MAX_PLACES: usize = 1000;
/// The most typed sizes of a part, and the longest key of one, in bytes.
const MAX_TYPED: usize = 64;
const MAX_KEY_BYTES: usize = 32;
/// The longest size or distance, mm.
const MAX_MM: f64 = 100_000.0;

/// One weld-on part: a component of the design's standard parts with the weld that holds it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WeldPart {
    /// Its weld; none once that is deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weld: Option<u64>,
    /// The sizes typed in place of the listed ones, by key, mm.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub typed: BTreeMap<String, f64>,
    /// The process it is welded by (ISO 4063).
    pub process: String,
    /// The places asked for, in the design's space, mm.
    pub at: Vec<[f64; 3]>,
    /// How several are set out from the one place; none: one part at each place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
}

/// How several parts are set out from one place.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    /// A row from the place.
    Row(Row),
    /// Rows and columns from the place, their first corner.
    Grid(Grid),
    /// A circle about the place.
    Circle(Circle),
}

/// Parts in a row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    /// How many.
    pub count: u32,
    /// From one to the next, mm.
    pub pitch: f64,
    /// The way the row runs, laid into the face; none: along the face's longest edge.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "direction")]
    pub along: Option<[f64; 3]>,
}

/// Parts in rows and columns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grid {
    /// How many along and across.
    pub count: [u32; 2],
    /// From one to the next along and across, mm.
    pub pitch: [f64; 2],
    /// The way the first count runs, laid into the face; none: along the face's longest edge.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "direction")]
    pub along: Option<[f64; 3]>,
}

/// Parts evenly on a circle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Circle {
    /// How many.
    pub count: u32,
    /// The circle's diameter, mm.
    pub diameter: f64,
    /// Where the first stands, degrees; none: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_deg: Option<f64>,
}

/// A direction as commands take it: `[x, y, z]` or `{x, y, z}`.
fn direction<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[f64; 3]>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Written {
        List([f64; 3]),
        Named { x: f64, y: f64, z: f64 },
    }
    Ok(Option::<Written>::deserialize(d)?.map(|way| match way {
        Written::List(list) => list,
        Written::Named { x, y, z } => [x, y, z],
    }))
}

/// A design's weld-on parts as its file has them, each checked.
///
/// # Errors
/// A part that [`WeldPart::validate`] refuses.
pub fn checked<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<u64, WeldPart>, D::Error> {
    let parts = BTreeMap::<u64, WeldPart>::deserialize(d)?;
    for part in parts.values() {
        part.validate().map_err(D::Error::custom)?;
    }
    Ok(parts)
}

fn length(v: f64) -> bool {
    v > 0.0 && v <= MAX_MM
}

impl Layout {
    /// How many parts it sets out.
    pub fn places(&self) -> u64 {
        match self {
            Self::Row(row) => u64::from(row.count),
            Self::Grid(grid) => u64::from(grid.count[0]) * u64::from(grid.count[1]),
            Self::Circle(circle) => u64::from(circle.count),
        }
    }

    /// # Errors
    /// No part or too many, a spacing, diameter or angle out of range, a direction that points nowhere.
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_PLACES as u64).contains(&self.places()) {
            return Err(format!("a layout sets out 1 to {MAX_PLACES} parts"));
        }
        let (distances, along) = match self {
            Self::Row(row) => (vec![row.pitch], row.along),
            Self::Grid(grid) => (grid.pitch.to_vec(), grid.along),
            Self::Circle(circle) => (vec![circle.diameter], None),
        };
        if !distances.into_iter().all(length) {
            return Err(format!("a layout's spacing or diameter must be above 0 and at most {MAX_MM} mm"));
        }
        if along.is_some_and(|way| way.iter().any(|v| !v.is_finite()) || way.iter().all(|v| *v == 0.0)) {
            return Err("a layout's `along` must point somewhere".into());
        }
        if matches!(self, Self::Circle(Circle { start_deg: Some(start), .. }) if !start.is_finite()) {
            return Err("a layout's `start_deg` must be a number".into());
        }
        Ok(())
    }
}

impl WeldPart {
    /// # Errors
    /// A process that is no ISO 4063 number, a size or place out of range, a layout without exactly one place.
    pub fn validate(&self) -> Result<(), String> {
        if !crate::weld::process_valid(&self.process) {
            return Err("a weld-on part's process must be an ISO 4063 number".into());
        }
        let key = |key: &str| {
            !key.is_empty() && key.len() <= MAX_KEY_BYTES && key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        };
        // (0: the part is without that detail)
        if self.typed.len() > MAX_TYPED || self.typed.iter().any(|(k, v)| !key(k) || !(0.0..=MAX_MM).contains(v)) {
            return Err("a weld-on part has a typed size out of range".into());
        }
        if !(1..=MAX_PLACES).contains(&self.at.len()) || self.at.iter().flatten().any(|v| !v.is_finite()) {
            return Err(format!("a weld-on part stands at 1 to {MAX_PLACES} places"));
        }
        if let Some(layout) = &self.layout {
            if self.at.len() != 1 {
                return Err("a weld-on part's layout starts from exactly one place".into());
            }
            layout.validate()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::Document;
    use crate::weld::{MeltedSpots, OnPart, OnPartWhat, Outside, Under, WeldSettings};

    fn part() -> WeldPart {
        WeldPart {
            weld: Some(3),
            typed: BTreeMap::from([("foot".to_owned(), 9.0)]),
            process: "784".into(),
            at: vec![[10.0, 0.0, 5.0]],
            layout: Some(Layout::Row(Row { count: 12, pitch: 25.0, along: Some([1.0, 0.0, 0.0]) })),
        }
    }

    /// A design with a weld-on part keeps it through its file; one without says nothing of them, so it reads as before.
    #[test]
    fn weld_on_parts_come_back_from_the_file_w901() {
        let mut doc = Document::new("t");
        let bare = doc.to_json();
        assert!(!bare.contains("weld_parts"));
        assert!(Document::from_json(&bare).unwrap().weld_parts.is_empty());
        let before = doc.clone();
        doc.weld_parts.insert(7, part());
        assert!(doc != before, "a design with a weld-on part is another design");
        assert_eq!(Document::from_json(&doc.to_json()).unwrap().weld_parts, doc.weld_parts);
    }

    /// The layouts read what `weld.part.place` takes: a direction either way or none, an angle or none.
    #[test]
    fn weld_on_layouts_read_what_the_command_takes_w901() {
        let read = |v: Value| serde_json::from_value::<Layout>(v).unwrap();
        let way = Some([0.0, 1.0, 0.0]);
        assert_eq!(read(json!({"row": {"count": 3, "pitch": 20, "along": [0, 1, 0]}})), Layout::Row(Row { count: 3, pitch: 20.0, along: way }));
        assert_eq!(
            read(json!({"row": {"count": 3, "pitch": 20, "along": {"x": 0, "y": 1, "z": 0}}})),
            Layout::Row(Row { count: 3, pitch: 20.0, along: way })
        );
        let grid = read(json!({"grid": {"count": [3, 4], "pitch": [20, 30]}}));
        assert_eq!(grid, Layout::Grid(Grid { count: [3, 4], pitch: [20.0, 30.0], along: None }));
        // 3 along, 4 across
        assert_eq!(grid.places(), 12);
        let circle = read(json!({"circle": {"count": 6, "diameter": 80}}));
        assert_eq!(circle, Layout::Circle(Circle { count: 6, diameter: 80.0, start_deg: None }));
        assert_eq!(serde_json::to_value(&circle).unwrap(), json!({"circle": {"count": 6, "diameter": 80.0}}));
    }

    #[test]
    fn weld_on_parts_that_make_no_sense_are_refused_w901() {
        assert_eq!(part().validate(), Ok(()));
        let refused = |change: fn(&mut WeldPart)| {
            let mut bad = part();
            change(&mut bad);
            assert!(bad.validate().is_err(), "{bad:?}");
        };
        refused(|p| p.process = "stud".into());
        refused(|p| p.at.clear());
        refused(|p| p.at.push([0.0; 3])); // two places with a row
        refused(|p| p.at[0][1] = f64::NAN);
        refused(|p| {
            p.typed.insert("foot".into(), -1.0);
        });
        refused(|p| p.layout = Some(Layout::Row(Row { count: 0, pitch: 25.0, along: None })));
        refused(|p| p.layout = Some(Layout::Row(Row { count: 2, pitch: 0.0, along: None })));
        refused(|p| p.layout = Some(Layout::Row(Row { count: 2, pitch: 5.0, along: Some([0.0; 3]) })));
        // 40 x 26 = 1040, over 1000
        refused(|p| p.layout = Some(Layout::Grid(Grid { count: [40, 26], pitch: [5.0, 5.0], along: None })));
        // and so is a file that holds one
        assert!(checked(json!({"7": {"process": "784", "at": [[0, 0, 0]]}})).is_ok());
        assert!(checked(json!({"7": {"process": "stud", "at": [[0, 0, 0]]}})).is_err());
    }

    /// What a weld saves of its part: a nut on 3 melted spots with nothing outside, a stud with a ring and a layer. A weld
    /// without a part says nothing of it.
    #[test]
    fn weld_on_a_weld_keeps_what_its_part_needs_w901() {
        assert!(serde_json::to_value(WeldSettings::default()).unwrap().get("on_part").is_none());
        let size = BTreeMap::from([("d".to_owned(), 9.0)]);
        let spots = Under::Spots(MeltedSpots { count: 3, circle: 13.33, size: [2.6, 1.1] });
        let nut = OnPart { what: OnPartWhat::Nut, name: "M8 DIN 929".into(), outside: Outside::None, under: Some(spots) };
        let mut weld = WeldSettings { weld_type: "stud".into(), size, on_part: Some(nut), ..WeldSettings::default() };
        assert_eq!(weld.validate(), Ok(()));
        let written = serde_json::to_value(&weld).unwrap();
        let on_part =
            json!({"what": "nut", "name": "M8 DIN 929", "outside": "none", "under": {"spots": {"count": 3, "circle": 13.33, "size": [2.6, 1.1]}}});
        assert_eq!(written["on_part"], on_part);
        assert_eq!(serde_json::from_value::<WeldSettings>(written).unwrap(), weld);
        let stud: OnPart =
            serde_json::from_value(json!({"what": "stud", "name": "M8 ISO 13918 PT", "outside": {"ring": [0.2, 0.45]}, "under": {"layer": 0.3}}))
                .unwrap();
        assert_eq!((stud.outside, stud.under), (Outside::Ring([0.2, 0.45]), Some(Under::Layer(0.3))));
        assert_eq!(stud.validate(), Ok(()));
        let usual: OnPart = serde_json::from_value(json!({"what": "stud", "name": "M8"})).unwrap();
        assert_eq!((usual.outside, usual.under), (Outside::Usual, None));
        assert!(OnPart { name: "two\nlines".into(), ..usual.clone() }.validate().is_err());
        assert!(OnPart { outside: Outside::Ring([0.0, 0.45]), ..usual.clone() }.validate().is_err());
        assert!(OnPart { under: Some(Under::Spots(MeltedSpots { count: 0, circle: 13.33, size: [2.6, 1.1] })), ..usual }.validate().is_err());
        // only a stud weld holds a part
        weld.weld_type = "spot".into();
        assert!(weld.validate().is_err());
    }
}
