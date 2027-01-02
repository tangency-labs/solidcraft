//! Weld beads (#15131): display only, for the Welds folder, built and drawn by the engine
//! (`solidcraft_engine::weld_beads`) where each weld's picks' names find its parts, through the
//! one builder ([`crate::weld_build::build_weld`]). The model's state never holds them, so mass
//! properties, assembly mass and exports leave them out; they become bodies of the model only
//! through "Convert to Bodies" (`weld.to_bodies`, #24180 W78), when the user asks for it.
//!
//! What the design itself knows of them: the
//! rigid motion that carries a weld's beads along with its parts moved as one, a weldment moved
//! with no build ([`carried_motion`]), and the finished beads its file keeps beside the model, as
//! exact B-rep, so that opening it builds no weld again ([`SavedBeads`]).

use std::collections::BTreeSet;

use crate::weld::WeldSettings;
use crate::weld_build::WeldNotice;
use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_geom::Aabb3;
use solidcraft_kernel::Body;

use crate::{Mat, ModelBody, ModelState, SavedModel};

/// The finished beads of weld `weld` as the design's file keeps them (W206): the solids, and what telling
/// whether they still stand, and what the user is told of them, would take a build for.
pub struct SavedBeads {
    pub weld: u64,
    pub bodies: Vec<Body>,
    /// What the builder told of them: the weld's symbol and status follow it.
    pub notices: Vec<WeldNotice>,
    /// The boxes of the weld's parts, its fixed points and its beads.
    pub region: Vec<Aabb3>,
    /// The parts the beads touch besides the picked ones.
    pub touches: BTreeSet<String>,
    /// Another build made them, and this file keeps them as they were saved: they are compared again when it opens.
    pub as_saved: bool,
}

/// [`SavedBeads`] among a saved model's records: its solids by their place in [`SavedModel::bodies`].
#[derive(Serialize, Deserialize)]
struct BeadRecord {
    weld: u64,
    bodies: Vec<usize>,
    notices: Vec<WeldNotice>,
    region: Vec<Aabb3>,
    touches: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    as_saved: bool,
}

/// The records' list of [`BeadRecord`]s. No state holds these solids, so a model thinned to fit its file
/// ([`SavedModel::thinned`]) keeps neither: beads are the first thing a file without room leaves out.
pub(crate) const RECORDS: &str = "weld_beads";

/// The whole numbers in `told` (counts, places in a list), all added up.
fn counts(told: &serde_json::Value) -> u64 {
    match told {
        serde_json::Value::Number(n) => n.as_u64().unwrap_or(0),
        serde_json::Value::Array(list) => list.iter().map(counts).fold(0, u64::saturating_add),
        serde_json::Value::Object(fields) => fields.values().map(counts).fold(0, u64::saturating_add),
        _ => 0,
    }
}

impl SavedModel {
    /// This model with the finished beads of the design's welds, after its own bodies.
    #[must_use]
    pub fn with_weld_beads(mut self, beads: Vec<SavedBeads>) -> SavedModel {
        let mut list = Vec::new();
        for SavedBeads { weld, bodies, notices, region, touches, as_saved } in beads {
            let first = self.bodies.len();
            let record = BeadRecord { weld, bodies: (first..first + bodies.len()).collect(), notices, region, touches, as_saved };
            if let Ok(record) = serde_json::to_value(record) {
                self.bodies.extend(bodies);
                list.push(record);
            }
        }
        if !list.is_empty()
            && let Some(records) = self.records.as_object_mut()
        {
            records.insert(RECORDS.into(), list.into());
        }
        self
    }

    /// The finished beads this model keeps. A weld whose record cannot be read is left out: it is built.
    pub fn weld_beads(&self) -> Vec<SavedBeads> {
        self.bead_records().filter_map(|r| self.beads_of(r)).collect()
    }

    /// This model without the beads of the welds that hold a solid marked in `unusable` (by its place in
    /// [`SavedModel::bodies`]): one that cannot be stored exactly costs its own weld a build, never the
    /// model a state. With it, the places its solids have in this one. `None` when no weld holds one.
    pub fn without_weld_beads(&self, unusable: &[bool]) -> Option<(SavedModel, Vec<usize>)> {
        let lost = |r: &BeadRecord| r.bodies.iter().any(|i| unusable.get(*i) == Some(&true));
        let (lost, stay): (Vec<BeadRecord>, Vec<BeadRecord>) = self.bead_records().partition(lost);
        if lost.is_empty() {
            return None;
        }
        let first = lost.iter().chain(&stay).flat_map(|r| r.bodies.iter().copied()).min()?;
        let kept = (0..first).chain(stay.iter().flat_map(|r| r.bodies.iter().copied())).collect();
        let mut records = self.records.clone();
        records.as_object_mut()?.remove(RECORDS);
        let bodies = self.bodies.get(..first)?.to_vec();
        let beads = stay.into_iter().filter_map(|r| self.beads_of(r)).collect();
        Some((SavedModel { records, bodies }.with_weld_beads(beads), kept))
    }

    /// The records of beads that can be read, of a file nothing vouches for. Each solid is one weld's bead,
    /// once: a record that repeats one, or names one that is not there, is refused. So is one whose counts
    /// added up are past a `u32`: what is told of a weld adds some of them, or one to them, in a `u32` or a
    /// `usize`, which is no wider in the browser.
    fn bead_records(&self) -> impl Iterator<Item = BeadRecord> + '_ {
        crate::weld_build::start_reading();
        let mut free = vec![true; self.bodies.len()];
        let list = self.records.get(RECORDS).and_then(serde_json::Value::as_array);
        list.into_iter()
            .flatten()
            .filter(|r| r.get("notices").is_some_and(|told| counts(told) < u64::from(u32::MAX)))
            .filter_map(|r| BeadRecord::deserialize(r).ok())
            .filter(move |r| r.bodies.iter().all(|i| free.get_mut(*i).is_some_and(std::mem::take)))
    }

    fn beads_of(&self, record: BeadRecord) -> Option<SavedBeads> {
        let BeadRecord { weld, bodies, notices, region, touches, as_saved } = record;
        let bodies: Vec<Body> = bodies.into_iter().map(|i| self.bodies.get(i).cloned()).collect::<Option<_>>()?;
        (!bodies.is_empty()).then_some(SavedBeads { weld, bodies, notices, region, touches, as_saved })
    }
}

/// The one rigid motion that took every part weld `settings` names from `was` to `now`, each the
/// same part moved and its shape as it was: the weld's beads moved by it are its beads on `now`,
/// with no build (#24180: a weldment moved as one). `None` when a pick names no part, a part is
/// missing or changed, or the parts moved apart, and for a weld between limits (W32), which may not have
/// moved along: it is built.
pub fn carried_motion(settings: &WeldSettings, was: &ModelState, now: &ModelState) -> Option<Mat> {
    if settings.limits.is_some() {
        return None;
    }
    let names: BTreeSet<&str> = settings.picks.values().flatten().map(|p| p.body.as_deref()).collect::<Option<_>>()?;
    let mut motion: Option<Mat> = None;
    for name in names {
        let m = moved_from(now.body(name)?, was.body(name)?)?;
        match &motion {
            None => motion = Some(m),
            Some(first) if same_motion(first, &m) => {}
            Some(_) => return None,
        }
    }
    motion
}

/// The rigid motion that takes part `was` to `now` when `now` is `was` moved and nothing else: a
/// placement of the same solid elsewhere ([`ModelBody::display_moved_from`]), or a body a Move
/// moved in place (the Move carries its support frame), every vertex checked to lie where the
/// motion takes `was`'s and its faces to be the same shape: the same volume, area and centre
/// (moved), so an edit of a face's surface alone (a spline's inner point, its ends kept) is not
/// taken for a move.
fn moved_from(now: &ModelBody, was: &ModelBody) -> Option<Mat> {
    if let Some(m) = now.display_moved_from(was) {
        return Some(m);
    }
    let m = crate::mat_mul(&now.support_frame(), &crate::mat_inverse(&was.support_frame())?);
    let (a, b) = (&was.body, &now.body);
    let n = a.vertex_count();
    if n == 0 || n != b.vertex_count() || a.face_count() != b.face_count() {
        return None;
    }
    let lies_at = |p: Vec3, q: Vec3| {
        let p = crate::apply_point(&m, p);
        [(p.x, q.x), (p.y, q.y), (p.z, q.z)].iter().all(|(u, v)| (u - v).abs() <= SAME * (1.0 + v.abs()))
    };
    if !(0..n).all(|i| a.vertex_point(i).zip(b.vertex_point(i)).is_some_and(|(p, q)| lies_at(p, q))) {
        return None;
    }
    // the very record moved: nothing to integrate (a mass took 60 ms a part of a frame)
    if b.is_moved_from(a, &m) {
        return Some(m);
    }
    let (Ok(before), Ok(after)) = (solidcraft_kernel::measure_mass(a), solidcraft_kernel::measure_mass(b)) else { return None };
    let size = before.bbox.diagonal().max(1.0);
    let same = |u: f64, v: f64, unit: f64| (u - v).abs() <= SAME_SHAPE * unit;
    let centre = crate::apply_point(&m, before.centroid);
    let centred = [(centre.x, after.centroid.x), (centre.y, after.centroid.y), (centre.z, after.centroid.z)].iter().all(|(u, v)| same(*u, *v, size));
    (centred && same(before.volume, after.volume, size * size * size) && same(before.area, after.area, size * size)).then_some(m)
}

/// How near a moved part's volume, area and centre count as the same as before, relative to its
/// size (its box's diagonal, cubed and squared): numerical integration of the same solid in
/// another place, far below a changed surface's difference.
const SAME_SHAPE: f64 = 1e-7;

/// How near two coordinates or matrix entries count as the same, relative to their size: rounding
/// of one rigid motion worked out two ways, far below any bead's accuracy.
const SAME: f64 = 1e-9;

/// Whether `a` and `b` are one motion, but for rounding.
pub fn same_motion(a: &Mat, b: &Mat) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= SAME * (1.0 + x.abs()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weld::WeldSettings;
    use crate::weld_groove::{HighLow, WeldNote};
    use solidcraft_feature_weld::weld_grade::Grade;

    /// Shows what v0.80.0 does when opening a design and saved weld bead carrying `WeldNote::high_low`:
    /// 1. In v0.80.0, `BeadRecord`, `WeldNotice` and `WeldNote` derive `Deserialize` without
    ///    `deny_unknown_fields`, so serde ignores the new optional `high_low` field while keeping
    ///    `text`, `warning` and the cached bead intact (it does not drop the `BeadRecord`).
    /// 2. v0.80.0's `counts` guard passes cleanly on float values in `high_low`.
    /// 3. Grading the note v0.80.0 recovered (`high_low: None`) uses the text fallback (`Notice`),
    ///    whereas this build preserves `high_low` and grades the 3.004 mm / 0.884 mm joint as `Fault`.
    /// 4. Plain groove notes without `high_low` serialize identically to v0.80.0.
    /// 5. The design JSON itself carries no new fields on `Document::welds`, so an older reader opens
    ///    the design with only the newer-format warning and zero unreadable welds or fields.
    #[test]
    fn v0_80_0_opens_design_and_saved_bead_with_high_low() {
        /// Exact `WeldNote` schema from tag `v0.80.0` (`crates/feature-weld/src/weld_groove.rs`).
        #[derive(Debug, PartialEq, Deserialize)]
        struct V080WeldNote {
            text: String,
            warning: bool,
        }

        /// Exact `WeldNotice` groove variant schema from tag `v0.80.0` (`crates/feature-weld/src/weld_build.rs`).
        #[derive(Debug, PartialEq, Deserialize)]
        enum V080WeldNotice {
            Groove(V080WeldNote),
        }

        /// Exact `BeadRecord` schema from tag `v0.80.0` (`crates/doc/src/weld_beads.rs`).
        #[derive(Deserialize)]
        struct V080BeadRecord {
            weld: u64,
            bodies: Vec<usize>,
            notices: Vec<V080WeldNotice>,
            region: Vec<Aabb3>,
            touches: BTreeSet<String>,
            #[serde(default)]
            as_saved: bool,
        }

        let text = "the plates are offset by 0.88 mm on the arrow side: linear misalignment (ISO 6520-1 no. 507) \
                    past ISO 5817:2023 Table 1 row 3.1, level C, 0.45 mm for plates 3.00 mm thick";
        let hl = HighLow { by: 0.884, thickness: 3.004, tube: false };
        let bead_body = solidcraft_kernel::box_solid([0.0, 0.0, 0.0].into(), [10.0, 3.004, 1.0].into()).unwrap();
        let saved = SavedModel { records: serde_json::json!({}), bodies: Vec::new() }.with_weld_beads(vec![SavedBeads {
            weld: 7,
            bodies: vec![bead_body],
            notices: vec![WeldNotice::Groove(WeldNote::high_low(text, hl)), WeldNotice::Groove(WeldNote::plain("the root is filled through"))],
            region: Vec::new(),
            touches: BTreeSet::new(),
            as_saved: false,
        }]);

        // Verify the new field is written on the misalignment note and omitted on the plain note.
        let raw_record = &saved.records[RECORDS][0];
        let raw_notices = raw_record["notices"].as_array().unwrap();
        assert_eq!(raw_notices[0]["Groove"]["high_low"], serde_json::json!({"by": 0.884, "thickness": 3.004}));
        assert!(raw_notices[1]["Groove"].get("high_low").is_none(), "plain note stays byte-compatible with v0.80.0");

        // v0.80.0's `counts` filter and `BeadRecord::deserialize` both accept the record.
        assert!(counts(&raw_record["notices"]) < u64::from(u32::MAX));
        let v80: V080BeadRecord = V080BeadRecord::deserialize(raw_record).expect("v0.80.0 must read BeadRecord ignoring unknown high_low");
        assert_eq!((v80.weld, v80.bodies.as_slice(), v80.region.len(), v80.touches.len(), v80.as_saved), (7, &[0][..], 0, 0, false));
        assert_eq!(
            v80.notices,
            vec![
                V080WeldNotice::Groove(V080WeldNote { text: text.into(), warning: false }),
                V080WeldNotice::Groove(V080WeldNote { text: "the root is filled through".into(), warning: false }),
            ]
        );

        // Compare grading: v0.80.0 only sees `text` (falls back to rounded 3.00 mm -> Notice),
        // while this build reads `high_low` (3.004 mm / 0.884 mm -> Fault).
        let settings = WeldSettings { symbol_standard: "iso2553_2019_a".into(), quality: Some("ISO 5817-C".into()), ..WeldSettings::default() };
        let V080WeldNotice::Groove(v80_note) = &v80.notices[0];
        let as_v80_sees_it = WeldNotice::Groove(WeldNote { text: v80_note.text.clone(), warning: v80_note.warning, ..WeldNote::default() });
        assert_eq!(as_v80_sees_it.grade(&settings), Grade::Notice);
        let current = saved.weld_beads();
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].notices[0].grade(&settings), Grade::Fault);

        // Document JSON: an older reader sees only the newer format / pending name, with every weld intact.
        let mut doc = crate::Document::new("Butt");
        doc.welds.push(crate::weld::WeldRecord {
            id: 7,
            number: 1,
            label: None,
            settings: WeldSettings { weld_type: "butt".into(), ..settings },
            symbol: None,
            symbol_place: None,
            suppressed: false,
            symbol_deleted: false,
            tests: Vec::new(),
            review: None,
        });
        assert_eq!(doc.format_pending, crate::format::pending_names());
        let mut newer_json: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
        newer_json["format"] = serde_json::json!(crate::format::format_string(crate::format::FORMAT + 1));
        let opened = crate::Document::from_json(&newer_json.to_string()).unwrap();
        let report = opened.newer_file.as_ref().unwrap();
        assert!(report.not_understood.is_empty(), "{:?}", report.not_understood);
        assert_eq!(opened.welds, doc.welds);
    }
}
