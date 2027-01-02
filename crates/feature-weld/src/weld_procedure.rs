//! Welding procedures (#24180 W38): what a shop's own procedure specification says, in the user's
//! words, and what it gives a weld. The fields are those of ISO 15609-1:2019 clause 4 (arc welding),
//! which may be extended or reduced (4.1). A number is kept only where the app compares it
//! (thickness, diameter); nothing here is derived, and nothing says a procedure is qualified.
//!
//! A weld names its procedure by its `wps` text; the design keeps its own copy of the procedure, so
//! it reads the same on another computer.
use crate::weld::{POSITIONS, TYPES, WeldSettings, WeldTreatment, dimension, plain, process_valid};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The most procedures, and the most fillers, a design or a library holds: as many as a design's welds.
pub const MAX_PROCEDURES: usize = crate::weld::MAX_WELDS;
/// The most entries of one list in a procedure (its materials, its runs): as many as a weld's picks.
pub const MAX_LISTED: usize = crate::weld::MAX_PICKS;

/// A range as the document prints it, both ends included; an end left out is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// The smallest, mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// The largest, mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

/// What a procedure covers. An empty list, or a range left out, says nothing about that point.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cover {
    /// ISO 4063 processes as a weld saves them (`135`, `131-D`); the first is the one a weld takes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub processes: Vec<String>,
    /// Weld types, of [`TYPES`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub weld_kinds: Vec<String>,
    /// ISO 6947 positions, of [`POSITIONS`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub positions: Vec<String>,
    /// Material names, as the design's materials are named.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<String>,
    /// The material group, as printed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material_group: Option<String>,
    /// Material thickness, mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thickness_mm: Option<Limits>,
    /// Outside diameter of pipes, mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outside_diameter_mm: Option<Limits>,
}

/// The form a filler comes in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FillerForm {
    /// A rod (ISO/TR 25901-1:2016 2.1.10.5).
    Rod,
    /// A wire (2.1.10.7).
    Wire,
    /// A covered electrode (ISO 2560:2020).
    CoveredElectrode,
}

/// A filler, alone or in a procedure (ISO 15609-1:2019 4.4.8).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filler {
    /// Its designation, the weld's `filler`: e.g. `ISO 14341-A G 3Si1`.
    pub designation: String,
    /// The form it comes in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<FillerForm>,
    /// Maker and trade name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
    /// Its diameter, mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diameter_mm: Option<f64>,
    /// Drying, storage and handling.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handling: Option<String>,
    /// Density of the deposited metal, kg/m³: the weld's `density`, for its mass.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub density: Option<f64>,
}

/// One run of a procedure, or several alike (ISO 15609-1:2019 Annex A's table), as printed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    /// Which run: `1`, `2 to n`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// Its ISO 4063 process.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
    /// Size of its filler.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filler_size: Option<String>,
    /// Current.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// Voltage.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voltage: Option<String>,
    /// Type of current and polarity.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub polarity: Option<String>,
    /// Wire feed speed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wire_feed: Option<String>,
    /// Travel speed, or the run-out length.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub travel_speed: Option<String>,
    /// Heat input or arc energy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heat_input: Option<String>,
    /// Mode of metal transfer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transfer_mode: Option<String>,
    /// Tungsten electrode, type and size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tungsten: Option<String>,
}

/// A welding procedure as the user's document gives it (ISO 15609-1:2019 clause 4).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeldProcedure {
    /// Its number, the weld's `wps`: e.g. `WPS-017`.
    pub number: String,
    /// The manufacturer it belongs to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    /// The qualification record or other document it rests on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wpqr: Option<String>,
    /// A preliminary procedure (pWPS), not yet qualified.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub preliminary: bool,
    /// What it covers.
    pub cover: Cover,
    /// Its filler.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filler: Option<Filler>,
    /// Backing: method, material and size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backing: Option<String>,
    /// Back gouging.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub back_gouging: Option<String>,
    /// Weld preparation and cleaning.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preparation: Option<String>,
    /// Shielding gas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shielding_gas: Option<String>,
    /// Backing gas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backing_gas: Option<String>,
    /// Pre-heating temperature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preheat: Option<String>,
    /// Interpass temperature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interpass: Option<String>,
    /// Pre-heat maintenance temperature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preheat_maintenance: Option<String>,
    /// Post-heating for hydrogen release.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub postheat: Option<String>,
    /// Post-weld heat treatment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pwht: Option<String>,
    /// Its runs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<Run>,
    /// The quality level its welds take, as a weld's `quality`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// Anything else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A design's own copy of a procedure, and what it gave its welds once and gives no more.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KeptProcedure {
    /// The procedure as it is now.
    #[serde(flatten)]
    pub procedure: WeldProcedure,
    /// By the setting's name ([`held`]), the values earlier forms of the procedure gave welds that
    /// still have them, and it gives no more: such a weld is not as the procedure says, while any
    /// other value there is the weld's own. Left out of the file when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub taken_out: BTreeMap<String, BTreeSet<String>>,
    /// Where it was taken from the user's own library: that library's mark of the procedure
    /// ([`origin_valid`]), random, which names nobody. None: it is the design's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

/// Whether `text` is a library's mark of a procedure: 32 hexadecimal digits, so it can hold no name.
pub fn origin_valid(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The settings a procedure can give a weld, by name, and what `weld` has there, as text.
fn held(weld: &WeldSettings) -> [(&'static str, Option<String>); 8] {
    let treatment = weld.treatment.as_ref();
    [
        ("process", weld.process.clone()),
        ("position", weld.position.clone()),
        ("quality", weld.quality.clone()),
        ("filler", weld.filler.clone()),
        ("density", weld.density.map(|density| density.to_string())),
        ("preheat", treatment.and_then(|t| t.preheat.clone())),
        ("interpass", treatment.and_then(|t| t.interpass.clone())),
        ("pwht", treatment.and_then(|t| t.pwht.clone())),
    ]
}

/// The setting `name` of [`held`] taken from `weld`.
fn clear(weld: &mut WeldSettings, name: &str) {
    match name {
        "process" => weld.process = None,
        "position" => weld.position = None,
        "quality" => weld.quality = None,
        "filler" => weld.filler = None,
        "density" => weld.density = None,
        "preheat" => weld.treatment.iter_mut().for_each(|t| t.preheat = None),
        "interpass" => weld.treatment.iter_mut().for_each(|t| t.interpass = None),
        "pwht" => weld.treatment.iter_mut().for_each(|t| t.pwht = None),
        _ => {}
    }
}

/// `list` bounded, each entry valid and there once.
fn listed(name: &str, list: &[String], valid: impl Fn(&str) -> bool) -> Result<(), String> {
    if list.len() > MAX_LISTED {
        return Err(format!("{name}: at most {MAX_LISTED}"));
    }
    if let Some(n) = list.iter().position(|entry| !valid(entry)) {
        return Err(format!("{name}: entry {} is not valid", n + 1));
    }
    let mut seen = BTreeSet::new();
    match list.iter().position(|entry| !seen.insert(entry)) {
        Some(n) => Err(format!("{name}: entry {} is there twice", n + 1)),
        None => Ok(()),
    }
}

/// `text`, the name of a record: one plain line with no space round it.
pub(crate) fn named(name: &str, text: &str, max: usize) -> Result<(), String> {
    plain(name, Some(text), max)?;
    if text.trim() != text { Err(format!("{name} must have no space before or after it")) } else { Ok(()) }
}

impl Limits {
    fn validate(self, name: &str) -> Result<(), String> {
        if [self.min, self.max].into_iter().flatten().any(|v| !dimension(v))
            || (self.min.is_none() && self.max.is_none())
            || self.min.zip(self.max).is_some_and(|(min, max)| min > max)
        {
            return Err(format!("{name} needs a min, a max or both, min not over max, each between 10⁻⁶ and 100000 mm"));
        }
        Ok(())
    }
}

impl Cover {
    pub(crate) fn validate(&self) -> Result<(), String> {
        listed("processes", &self.processes, process_valid)?;
        listed("weld_kinds", &self.weld_kinds, |kind| TYPES.contains(&kind))?;
        listed("positions", &self.positions, |position| POSITIONS.contains(&position))?;
        listed("materials", &self.materials, |material| named("material", material, 128).is_ok())?;
        plain("material_group", self.material_group.as_deref(), 128)?;
        for (name, range) in [("thickness_mm", self.thickness_mm), ("outside_diameter_mm", self.outside_diameter_mm)] {
            range.map_or(Ok(()), |range| range.validate(name))?;
        }
        Ok(())
    }
}

impl Filler {
    /// Its texts one plain line each, its numbers positive and finite.
    pub fn validate(&self) -> Result<(), String> {
        named("filler designation", &self.designation, 128)?;
        plain("filler product", self.product.as_deref(), 128)?;
        plain("filler handling", self.handling.as_deref(), 128)?;
        if [self.diameter_mm, self.density].into_iter().flatten().any(|v| !dimension(v)) {
            return Err("a filler's diameter and density must be finite and between 10⁻⁶ and 100000".into());
        }
        Ok(())
    }
}

impl Run {
    fn validate(&self) -> Result<(), String> {
        if self.process.as_deref().is_some_and(|p| !process_valid(p)) {
            return Err("process must be ISO 4063 numbers, e.g. 135 or 131-D".into());
        }
        for (name, text) in [
            ("run", &self.run),
            ("filler_size", &self.filler_size),
            ("current", &self.current),
            ("voltage", &self.voltage),
            ("polarity", &self.polarity),
            ("wire_feed", &self.wire_feed),
            ("travel_speed", &self.travel_speed),
            ("heat_input", &self.heat_input),
            ("transfer_mode", &self.transfer_mode),
            ("tungsten", &self.tungsten),
        ] {
            plain(name, text.as_deref(), 64)?;
        }
        Ok(())
    }
}

impl WeldProcedure {
    /// Every text one plain line, every list bounded, every number positive and finite, and what it
    /// gives a weld ([`WeldProcedure::applied`]) a weld takes.
    pub fn validate(&self) -> Result<(), String> {
        named("number", &self.number, 64)?;
        for (name, text, max) in [
            ("manufacturer", &self.manufacturer, 128),
            ("wpqr", &self.wpqr, 128),
            ("backing", &self.backing, 128),
            ("back_gouging", &self.back_gouging, 128),
            ("preparation", &self.preparation, 256),
            ("shielding_gas", &self.shielding_gas, 128),
            ("backing_gas", &self.backing_gas, 128),
            ("preheat", &self.preheat, 64),
            ("interpass", &self.interpass, 64),
            ("preheat_maintenance", &self.preheat_maintenance, 128),
            ("postheat", &self.postheat, 128),
            ("pwht", &self.pwht, 128),
            ("note", &self.note, 256),
        ] {
            plain(name, text.as_deref(), max)?;
        }
        self.cover.validate()?;
        if let Some(filler) = &self.filler {
            filler.validate()?;
        }
        if self.runs.len() > MAX_LISTED {
            return Err(format!("runs: at most {MAX_LISTED}"));
        }
        for (n, run) in self.runs.iter().enumerate() {
            run.validate().map_err(|why| format!("run {}: {why}", n + 1))?;
        }
        // everything it gives a weld must be valid weld settings
        self.applied(&WeldSettings::default()).validate()
    }

    /// The single combined `preheat` text an older SolidCraft wrote when `self` had an `interpass`
    /// temperature; none when it has no `interpass`.
    fn legacy_preheat(&self) -> Option<String> {
        match (&self.preheat, &self.interpass) {
            (Some(preheat), Some(interpass)) => Some(format!("{preheat}, interpass {interpass}")),
            (None, Some(interpass)) => Some(format!("interpass {interpass}")),
            _ => None,
        }
    }

    /// `weld` as this procedure gives it: its `wps`, process, filler and density, treatment and quality,
    /// each only where the procedure says it, and its position where the procedure has just one. A
    /// weld in one of several processes keeps it, another takes the first. Low hydrogen stays the
    /// weld's own.
    pub fn applied(&self, weld: &WeldSettings) -> WeldSettings {
        let mut weld = weld.clone();
        weld.wps = Some(self.number.clone());
        if let Some(first) = self.cover.processes.first()
            && !weld.process.as_ref().is_some_and(|own| self.cover.processes.contains(own))
        {
            weld.process = Some(first.clone());
        }
        if let [position] = self.cover.positions.as_slice() {
            weld.position = Some(position.clone());
        }
        if let Some(filler) = &self.filler {
            weld.filler = Some(filler.designation.clone());
            weld.density = filler.density.or(weld.density);
        }
        if self.quality.is_some() {
            weld.quality.clone_from(&self.quality);
        }
        if self.preheat.is_some() || self.interpass.is_some() || self.pwht.is_some() {
            let treatment = weld.treatment.get_or_insert_default();
            treatment.preheat = self.preheat.clone().or(treatment.preheat.take());
            treatment.interpass = self.interpass.clone().or(treatment.interpass.take());
            treatment.pwht = self.pwht.clone().or(treatment.pwht.take());
        }
        weld
    }
}

impl KeptProcedure {
    /// Whether `weld` holds the single combined `preheat` text an older SolidCraft gave it from
    /// this procedure.
    fn has_legacy_preheat(&self, weld: &WeldSettings) -> bool {
        weld.wps.as_ref() == Some(&self.procedure.number)
            && weld.treatment.as_ref().is_some_and(|t| t.preheat.is_some() && t.preheat == self.procedure.legacy_preheat())
    }

    /// If `weld` holds a legacy combined `preheat` string from any procedure in `primary` (or, if
    /// none there matches, `fallback`), splits it into separate `preheat` and `interpass` fields
    /// while preserving any `interpass` already set on `weld`.
    ///
    /// When `weld` already names `applying` and `applying` itself recognizes `weld`'s `preheat`
    /// (as its own legacy combined rendering or in its `taken_out["preheat"]`), nothing is split
    /// here so [`KeptProcedure::applied`] can handle or clear it directly — even if another
    /// procedure happens to share the same temperatures.
    pub fn split_legacy_preheat_from<'a>(
        primary: &[KeptProcedure],
        fallback: impl IntoIterator<Item = &'a KeptProcedure>,
        applying: &KeptProcedure,
        weld: &mut WeldSettings,
    ) {
        let Some(preheat) = weld.treatment.as_ref().and_then(|t| t.preheat.as_deref()) else { return };
        let wps = weld.wps.as_deref();
        if wps == Some(applying.procedure.number.as_str())
            && (applying.procedure.legacy_preheat().as_deref() == Some(preheat)
                || applying.taken_out.get("preheat").is_some_and(|gone| gone.contains(preheat)))
        {
            return;
        }
        let find_in = |list: &[&KeptProcedure]| {
            let mut ordered = list.to_vec();
            ordered.sort_by_key(|kept| wps != Some(kept.procedure.number.as_str()));
            ordered
                .iter()
                .find_map(|kept| {
                    (kept.procedure.legacy_preheat().as_deref() == Some(preheat))
                        .then(|| (kept.procedure.preheat.clone(), kept.procedure.interpass.clone()))
                })
                .or_else(|| {
                    ordered.iter().find_map(|kept| {
                        kept.taken_out
                            .get("preheat")
                            .is_some_and(|gone| gone.contains(preheat))
                            .then(|| Self::parse_legacy_preheat(preheat))
                            .flatten()
                            .map(|(p, i)| (p, Some(i)))
                    })
                })
        };
        let primary_refs: Vec<&KeptProcedure> = primary.iter().collect();
        let split = find_in(&primary_refs).or_else(|| {
            let fallback_refs: Vec<&KeptProcedure> = fallback.into_iter().collect();
            find_in(&fallback_refs)
        });
        let Some((new_preheat, new_interpass)) = split else { return };
        if let Some(treatment) = &mut weld.treatment {
            treatment.preheat = new_preheat;
            if treatment.interpass.is_none() {
                treatment.interpass = new_interpass;
            }
        }
        weld.treatment = weld.treatment.take().filter(|t| *t != WeldTreatment::default());
    }

    /// Splits an unambiguous legacy combined `preheat` string recorded in `taken_out["preheat"]`
    /// back into its pre-heat and interpass parts. Leaves ambiguous strings (containing both a
    /// leading `"interpass "` and `", interpass "`, or multiple `", interpass "` delimiters) intact.
    fn parse_legacy_preheat(text: &str) -> Option<(Option<String>, String)> {
        let sep_count = text.matches(", interpass ").count();
        if let Some(interpass) = text.strip_prefix("interpass ") {
            return (sep_count == 0 && !interpass.trim().is_empty()).then(|| (None, interpass.to_owned()));
        }
        if sep_count == 1
            && let Some((preheat, interpass)) = text.split_once(", interpass ")
            && !preheat.trim().is_empty()
            && !interpass.trim().is_empty()
        {
            return Some((Some(preheat.to_owned()), interpass.to_owned()));
        }
        None
    }

    /// This copy once `procedure` takes its place, where the design's welds are `welds`. What this one
    /// gave the welds that name it, and what an earlier form had given them, is remembered as long as
    /// they still have it: a weld not applied since keeps such a text over several changes. A value the
    /// procedure never gave is the weld's own, whatever the procedure says or stops saying there.
    pub fn replaced_by<'a>(&self, procedure: WeldProcedure, welds: impl Iterator<Item = &'a WeldSettings>) -> Self {
        if procedure == self.procedure {
            return self.clone();
        }
        let bare = WeldSettings::default();
        let given = |p: &WeldProcedure| held(&p.applied(&bare)).map(|(_, value)| value);
        let (gave, gives) = (given(&self.procedure), given(&procedure));
        let (legacy_gave, legacy_gives) = (self.procedure.legacy_preheat(), procedure.legacy_preheat());
        let mut taken_out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for weld in welds.filter(|w| w.wps.as_ref() == Some(&self.procedure.number)) {
            for (((name, value), gave), gives) in held(weld).into_iter().zip(&gave).zip(&gives) {
                let earlier = |value: &String| self.taken_out.get(name).is_some_and(|gone| gone.contains(value));
                let was_given =
                    |value: &String| gave.as_ref() == Some(value) || earlier(value) || (name == "preheat" && legacy_gave.as_ref() == Some(value));
                let still_given = |value: &String| gives.as_ref() == Some(value) || (name == "preheat" && legacy_gives.as_ref() == Some(value));
                if let Some(value) = value.filter(|value| was_given(value) && !still_given(value)) {
                    taken_out.entry(name.to_owned()).or_default().insert(value);
                }
            }
        }
        // (changed in the design, it is no library's; one taken from a library is marked by the caller)
        Self { procedure, taken_out, origin: None }
    }

    /// `weld` as the procedure gives it now ([`WeldProcedure::applied`]), without what an earlier form of
    /// it had given a weld that names it.
    pub fn applied(&self, weld: &WeldSettings) -> WeldSettings {
        let mut weld = weld.clone();
        if weld.wps.as_ref() == Some(&self.procedure.number) {
            if self.has_legacy_preheat(&weld) {
                clear(&mut weld, "preheat");
            }
            // (of several processes or positions a weld keeps the one it is in)
            let cover = &self.procedure.cover;
            let listed = |name: &str, value: &String| match name {
                "process" => cover.processes.contains(value),
                "position" => cover.positions.contains(value),
                _ => false,
            };
            for (name, value) in held(&weld) {
                let gone = |value: String| !listed(name, &value) && self.taken_out.get(name).is_some_and(|gone| gone.contains(&value));
                if value.is_some_and(gone) {
                    clear(&mut weld, name);
                }
            }
            // a treatment that says nothing is none
            weld.treatment = weld.treatment.filter(|t| *t != WeldTreatment::default());
        }
        self.procedure.applied(&weld)
    }

    /// The settings in which `weld` differs from what the procedure gives it, by their names.
    pub fn differs(&self, weld: &WeldSettings) -> Vec<&'static str> {
        let given = self.applied(weld);
        let treatment_differs = if self.has_legacy_preheat(weld) && weld.treatment.as_ref().is_none_or(|t| t.interpass.is_none()) {
            // An older design's combined `preheat` from this procedure is not a difference in
            // pre-heat or interpass, though PWHT or low hydrogen can still differ.
            let mut comparable = weld.treatment.clone().unwrap_or_default();
            comparable.preheat.clone_from(&self.procedure.preheat);
            comparable.interpass.clone_from(&self.procedure.interpass);
            given.treatment != Some(comparable).filter(|t| *t != WeldTreatment::default())
        } else {
            given.treatment != weld.treatment
        };
        [
            ("process", given.process != weld.process),
            ("position", given.position != weld.position),
            ("quality", given.quality != weld.quality),
            ("filler", given.filler != weld.filler),
            ("density", given.density != weld.density),
            ("treatment", treatment_differs),
        ]
        .into_iter()
        .filter_map(|(name, differs)| differs.then_some(name))
        .collect()
    }
}

/// A design's saved procedures. One this build cannot read, or a number there twice, is an error, as a
/// weld's record is ([`crate::weld::deserialize_records`]): of a newer build's file the whole list is
/// then left out, named and kept for its next save, never one procedure lost without a word.
pub fn deserialize_procedures<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<KeptProcedure>, D::Error> {
    struct Procedures;
    impl<'de> serde::de::Visitor<'de> for Procedures {
        type Value = Vec<KeptProcedure>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a list of weld procedures")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut kept: Vec<KeptProcedure> = Vec::new();
            let mut numbers = BTreeSet::new();
            while let Some(own) = seq.next_element::<KeptProcedure>()? {
                let wrong = |why: String| -> A::Error { serde::de::Error::custom(format!("weld procedure {}: {why}", kept.len() + 1)) };
                own.procedure.validate().map_err(wrong)?;
                // no more values than there can be welds
                if own.taken_out.values().any(|values| values.len() > crate::weld::MAX_WELDS) {
                    return Err(wrong("too many values in taken_out".into()));
                }
                if own.origin.as_deref().is_some_and(|origin| !origin_valid(origin)) {
                    return Err(wrong("its origin is no library's mark".into()));
                }
                if kept.len() >= MAX_PROCEDURES || !numbers.insert(own.procedure.number.clone()) {
                    return Err(serde::de::Error::custom("too many weld procedures or a repeated number"));
                }
                kept.push(own);
            }
            Ok(kept)
        }
    }
    d.deserialize_seq(Procedures)
}

#[cfg(test)]
#[path = "weld_procedure_tests.rs"]
mod tests;
