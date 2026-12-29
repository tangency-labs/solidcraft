//! Joint plate rule sets (#21885): the built-in sets as data, the resolved snapshot a plate
//! stores, the limit functions and the spacing presets. Every value, clause, edition and
//! confidence mark comes from the design's Appendix A (`docs/design/joint-plate.md`); none is
//! signed off against a bought copy of the standards yet, so every set is a draft.
use serde::{Deserialize, Deserializer, Serialize};

/// A built-in rule set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Set {
    /// Geometry only.
    None,
    /// EN 1993-1-8:2005 + EN 1090-2:2018.
    Eurocode,
    /// AISC 360-22 + AWS D1.1:2025.
    Aisc,
    /// AS 4100:2020 + AS/NZS 5131.
    As,
    /// EN 1995-1-1:2004 + A1 + A2: screws and bolts into solid timber.
    Timber,
}

/// What a rule set does with a value outside its limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Refused.
    Enforce,
    /// Kept and marked.
    Warn,
}

/// Where the spacings came from (for display; a rebuild never re-applies it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    Minimum,
    Typical,
    Custom,
}

/// EN 1090-2 execution class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Exc {
    Exc1,
    Exc2,
    Exc3,
    Exc4,
}

/// ISO 8501-3 edge preparation grade.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeGrade {
    P1,
    P2,
    P3,
}

/// How the holes are made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoleMaking {
    Drilled,
    Punched,
}

/// How the plate's edges are cut, which sets AS 4100 9.5.2's least edge distance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeCut {
    /// Sheared or hand flame-cut (ruling 7: the largest, so the default).
    #[default]
    Sheared,
    /// Machine flame-cut, sawn or planed.
    Machine,
    /// Rolled.
    Rolled,
}

/// What a set's spacing factors multiply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    /// The hole d₀ (Eurocode).
    D0,
    /// The bolt d (AISC, AS).
    D,
}

/// Bolt property class (EN), ASTM grade (AISC) or bolting category (AS).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BoltGrade {
    #[serde(rename = "4.6")]
    G4_6,
    #[serde(rename = "5.6")]
    G5_6,
    #[serde(rename = "8.8")]
    G8_8,
    #[serde(rename = "10.9")]
    G10_9,
    #[serde(rename = "a307")]
    A307,
    #[serde(rename = "a325")]
    A325,
    #[serde(rename = "a490")]
    A490,
    #[serde(rename = "4.6/s")]
    G4_6S,
    #[serde(rename = "8.8/s")]
    G8_8S,
    #[serde(rename = "8.8/tb")]
    G8_8TB,
    #[serde(rename = "8.8/tf")]
    G8_8TF,
}

/// The members' steel grade, which the setscrew engagement limit (EN) and the greatest pitch
/// (AISC's A847) depend on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SteelGrade {
    S235,
    S275,
    /// The usual EN 10219 hollow-section grade.
    #[default]
    S355,
    S420,
    S460,
    #[serde(rename = "a500c")]
    A500C,
    #[serde(rename = "a1085")]
    A1085,
    /// Weathering steel, taken as bare (ruling 6).
    #[serde(rename = "a847")]
    A847,
    #[serde(rename = "c250l0")]
    C250L0,
    #[serde(rename = "c350l0")]
    C350L0,
    #[serde(rename = "c450l0")]
    C450L0,
}

impl SteelGrade {
    /// Every steel grade, by set.
    pub const ALL: &[SteelGrade] = &[
        SteelGrade::S235,
        SteelGrade::S275,
        SteelGrade::S355,
        SteelGrade::S420,
        SteelGrade::S460,
        SteelGrade::A500C,
        SteelGrade::A1085,
        SteelGrade::A847,
        SteelGrade::C250L0,
        SteelGrade::C350L0,
        SteelGrade::C450L0,
    ];

    pub fn name(self) -> &'static str {
        match self {
            SteelGrade::S235 => "S235",
            SteelGrade::S275 => "S275",
            SteelGrade::S355 => "S355",
            SteelGrade::S420 => "S420",
            SteelGrade::S460 => "S460",
            SteelGrade::A500C => "A500C",
            SteelGrade::A1085 => "A1085",
            SteelGrade::A847 => "A847",
            SteelGrade::C250L0 => "C250L0",
            SteelGrade::C350L0 => "C350L0",
            SteelGrade::C450L0 => "C450L0",
        }
    }

    /// The set the grade belongs to.
    pub fn set(self) -> Set {
        match self {
            SteelGrade::S235 | SteelGrade::S275 | SteelGrade::S355 | SteelGrade::S420 | SteelGrade::S460 => Set::Eurocode,
            SteelGrade::A500C | SteelGrade::A1085 | SteelGrade::A847 => Set::Aisc,
            SteelGrade::C250L0 | SteelGrade::C350L0 | SteelGrade::C450L0 => Set::As,
        }
    }

    /// The grade a plate under `set` takes unless told otherwise (ruling 13).
    pub fn default_for(set: Set) -> Self {
        match set {
            // Timber has no steel rule: the grade isn't checked.
            Set::None | Set::Eurocode | Set::Timber => SteelGrade::S355,
            Set::Aisc => SteelGrade::A500C,
            Set::As => SteelGrade::C350L0,
        }
    }
}

impl BoltGrade {
    /// Every bolt grade, by set.
    pub const ALL: &[BoltGrade] = &[
        BoltGrade::G4_6,
        BoltGrade::G5_6,
        BoltGrade::G8_8,
        BoltGrade::G10_9,
        BoltGrade::A307,
        BoltGrade::A325,
        BoltGrade::A490,
        BoltGrade::G4_6S,
        BoltGrade::G8_8S,
        BoltGrade::G8_8TB,
        BoltGrade::G8_8TF,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BoltGrade::G4_6 => "4.6",
            BoltGrade::G5_6 => "5.6",
            BoltGrade::G8_8 => "8.8",
            BoltGrade::G10_9 => "10.9",
            BoltGrade::A307 => "A307",
            BoltGrade::A325 => "A325",
            BoltGrade::A490 => "A490",
            BoltGrade::G4_6S => "4.6/S",
            BoltGrade::G8_8S => "8.8/S",
            BoltGrade::G8_8TB => "8.8/TB",
            BoltGrade::G8_8TF => "8.8/TF",
        }
    }

    /// The set the grade belongs to.
    pub fn set(self) -> Set {
        match self {
            BoltGrade::G4_6 | BoltGrade::G5_6 | BoltGrade::G8_8 | BoltGrade::G10_9 => Set::Eurocode,
            BoltGrade::A307 | BoltGrade::A325 | BoltGrade::A490 => Set::Aisc,
            BoltGrade::G4_6S | BoltGrade::G8_8S | BoltGrade::G8_8TB | BoltGrade::G8_8TF => Set::As,
        }
    }

    /// The grade a plate under `set` takes unless told otherwise (ruling 13).
    pub fn default_for(set: Set) -> Self {
        match set {
            // Timber has no bolt grade rule: the grade isn't checked.
            Set::None | Set::Eurocode | Set::Timber => BoltGrade::G8_8,
            Set::Aisc => BoltGrade::A325,
            Set::As => BoltGrade::G8_8S,
        }
    }
}

/// Appendix A's confidence mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    /// ✓: checked against the standard's text or a public source quoting it.
    Checked,
    /// ?: no public source found.
    Unconfirmed,
}

/// One limit: its value (a factor, an addend or a cap), and where it comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    pub value: f64,
    pub clause: String,
    pub edition: String,
    pub confidence: Confidence,
}

/// A bolt a set takes: its designation and diameter, its normal round hole (`hole.value` is d₀ in
/// mm) and, where the set tabulates one (AISC), its least edge distance in mm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoltRow {
    pub name: String,
    pub d: f64,
    pub hole: Limit,
    pub edge: Option<Limit>,
}

/// Most rows a snapshot's bolt table holds.
pub const MAX_BOLTS: usize = 32;
/// Longest bolt designation in a stored table, in characters: a longer, hostile name is shown cut
/// to it.
pub const MAX_BOLT_NAME_CHARS: usize = 16;

/// A stored bolt table, refused unless it has at most [`MAX_BOLTS`] rows, each named once in 1 to
/// 16 characters with no control characters, with a finite positive diameter, hole and edge.
fn bounded_bolts<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<BoltRow>, D::Error> {
    let rows = Vec::<BoltRow>::deserialize(de)?;
    if rows.len() > MAX_BOLTS {
        return Err(serde::de::Error::custom(format!("a rule set's bolts list at most {MAX_BOLTS}, not {}", rows.len())));
    }
    let positive = |v: f64| v.is_finite() && v > 0.0;
    for (i, b) in rows.iter().enumerate() {
        let n = b.name.chars().count();
        if n == 0 || n > MAX_BOLT_NAME_CHARS || b.name.chars().any(hidden_char) {
            return Err(serde::de::Error::custom(format!(
                "a rule set's bolt names are 1 to {MAX_BOLT_NAME_CHARS} characters without control characters"
            )));
        }
        if !(positive(b.d) && positive(b.hole.value) && b.edge.as_ref().is_none_or(|e| positive(e.value))) {
            return Err(serde::de::Error::custom(format!("bolt {}: its diameter, hole and edge distance must be finite and positive", b.name)));
        }
        if rows.iter().take(i).any(|x| x.name == b.name) {
            return Err(serde::de::Error::custom(format!("a rule set's bolts list {} twice", b.name)));
        }
    }
    Ok(rows)
}

/// A rule set's resolved numbers, as a plate stores them: a later edition of the built-in set
/// doesn't change a plate already made. The steel limits (the `Option`s a steel set must have,
/// [`Snapshot::validate`]) are absent under Timber, whose limits are their own block (`timber`):
/// no steel limit is stored for it as a made-up number.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub set: Set,
    pub edition: String,
    pub draft: bool,
    /// What the spacing factors multiply: d₀ or d (Timber's multiply d).
    pub basis: Basis,
    /// The bolts the set takes (ruling 2), at most [`MAX_BOLTS`].
    #[serde(deserialize_with = "bounded_bolts")]
    pub bolts: Vec<BoltRow>,
    /// e₁, e₂ ≥ factor × basis, for a bolt the set has no tabulated edge distance for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_min: Option<Limit>,
    /// The edge factor by how the edge is cut (AS 4100 9.5.2): sheared, machine-cut, rolled. In
    /// place of `edge_min`'s factor when there is one.
    pub edge_min_cut: Option<[Limit; 3]>,
    /// Distance to a member's end ≥ factor × basis (e₁ to the adjacent end of any part).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_min: Option<Limit>,
    /// p₁ ≥ factor × basis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_min: Option<Limit>,
    /// p₂ ≥ factor × basis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gauge_min: Option<Limit>,
    /// p ≤ min(factor × t, cap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_max_factor: Option<Limit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_max_cap: Option<Limit>,
    /// For bare weathering steel (AISC A847), the factor and cap in place of the two above.
    pub pitch_max_weathering: Option<[Limit; 2]>,
    /// e ≤ factor × t + add, at most cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_max_factor: Option<Limit>,
    pub edge_max_add: Option<Limit>,
    pub edge_max_cap: Option<Limit>,
    /// The greatest edge distance holds only when exposed (Eurocode), else always.
    pub edge_max_exposed_only: bool,
    /// Staggered rows: gauge ≥ factor × basis (none: no gauge minimum) …
    pub stagger_gauge: Option<Limit>,
    /// … with every pair ≥ factor × basis apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stagger_pair: Option<Limit>,
    /// Punching allowed when t ≤ factor × d₀; none: no thickness limit.
    pub punch: Option<Limit>,
    /// Edge grade P3's least edge radius, mm; none where the set gives none.
    pub p3_radius: Option<Limit>,
    /// A setscrew's thread engagement in the tapped wall ≥ factor × d, for 8.8 in S355 only (the
    /// only pair Appendix A confirms). Snapshots made before setscrews have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setscrew_engagement: Option<Limit>,
    /// The company set that tightens these limits, if any: its factors scale the minimums and
    /// its restrictions are checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company: Option<Company>,
    /// The Timber set's own limits (EN 1995-1-1); none under a steel set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timber: Option<Timber>,
}

/// One EN 1995-1-1 rule family's least spacings, each a factor × d, the grain along the member
/// (ruling 7).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimberSpacing {
    /// a₁: between holes along the grain.
    pub a1: Limit,
    /// a₂: between lines across the grain.
    pub a2: Limit,
    /// a₃,t: to a loaded end.
    pub end_loaded: Limit,
    /// a₃,c: to an unloaded end.
    pub end_unloaded: Limit,
    /// a₄: to the timber's side.
    pub side: Limit,
    /// a₂ across the grain (α = 90°), which a member running through the joint takes: its
    /// fasteners carry the other members' force across its grain.
    pub a2_through: Limit,
    /// a₄,t across the grain for d under 5 mm, then from 5 mm (Table 8.2: (3 + 2 sin α) d and
    /// (3 + 4 sin α) d; Table 8.4: max((2 + 2 sin α) d, 3 d)), on a member running through.
    pub side_through: [Limit; 2],
}

/// The Timber set's limits (Appendix A, Timber), as a plate stores them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timber {
    /// The wood screws the set takes, named "4 mm" … "12 mm", each with its plate hole (ISO 273
    /// medium); at most [`MAX_BOLTS`].
    #[serde(deserialize_with = "bounded_bolts")]
    pub screws: Vec<BoltRow>,
    /// A screw of d up to this, mm, takes the nail rules; a larger one, and a bolt, the bolt
    /// rules (8.7.1 + A2).
    pub nail_max_d: Limit,
    /// The nail rules, pre-drilled (Table 8.2).
    pub nail: TimberSpacing,
    /// The bolt rules (Table 8.4).
    pub bolt: TimberSpacing,
    /// The bolt rules' least loaded end, mm: a₃,t = max(factor × d, this).
    pub bolt_end_floor: Limit,
    /// A steel plate's factor on the nail rules' a₁ and a₂ (8.3.1.4).
    pub steel_plate: Limit,
    /// A plywood plate's factor on the nail rules' a₁ and a₂ (8.3.1.3).
    pub plywood_plate: Limit,
    /// A plywood plate's least edge distance × d at a loaded member, (3 + 4 sin α) d taken at
    /// sin α = 1 (8.3.1.3, ruling 6) …
    pub plywood_edge_loaded: Limit,
    /// … and at an unloaded one.
    pub plywood_edge_unloaded: Limit,
    /// A wood screw's pilot hole × d (10.4.5).
    pub pilot: Limit,
}

/// What the plate is made of, which the Timber set's nail rules are factored by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlateMaterial {
    #[default]
    Steel,
    Plywood,
}

impl PlateMaterial {
    fn is_steel(&self) -> bool {
        *self == PlateMaterial::Steel
    }
}

/// An EN 1995-1-1 rule family (8.7.1 + A2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// A screw of d ≤ 6: the nail rules.
    Nail,
    /// A larger screw or a bolt: the bolt rules.
    Bolt,
}

/// A fastener's least spacings under the Timber set, mm, tightened by the company set's factors,
/// with the limits they come from.
#[derive(Clone, Copy, Debug)]
pub struct TimberMins<'a> {
    pub family: Family,
    /// The family's limits.
    pub rules: &'a TimberSpacing,
    /// The plate's factor on a₁ and a₂, under the nail rules only.
    pub plate_factor: Option<&'a Limit>,
    /// a₁ and a₂, × the plate's factor and the company set's pitch factor.
    pub pitch: f64,
    pub gauge: f64,
    /// a₃ to a loaded and to an unloaded end, × the company set's edge factor.
    pub end_loaded: f64,
    pub end_unloaded: f64,
    /// a₄, × the company set's edge factor: the band the holes keep to.
    pub side: f64,
    /// a₂ and a₄ on a member running through the joint (across its grain), factored as a₂ and a₄,
    /// and the a₄ limit for this fastener's d.
    pub gauge_through: f64,
    pub side_through: f64,
    pub side_through_rule: &'a Limit,
    /// A plywood plate's least edge distance at a loaded and at an unloaded member, × the company
    /// set's edge factor, under the nail rules (8.3.1.3 is a nailed panel's clause); none for a
    /// steel plate (ruling 6) or under the bolt rules.
    pub plywood_edge: Option<[f64; 2]>,
}

impl TimberMins<'_> {
    /// The least end distance at a member whose end is `loaded`.
    pub fn end(&self, loaded: bool) -> f64 {
        if loaded { self.end_loaded } else { self.end_unloaded }
    }
}

/// Most plate thicknesses a company set lists.
pub const MAX_THICKNESSES: usize = 64;
/// Longest company set name, in characters.
pub const MAX_NAME_CHARS: usize = 128;
/// The least and greatest company set factor: a set only tightens its base, at most fivefold.
pub const MIN_FACTOR: f64 = 1.0;
pub const MAX_FACTOR: f64 = 5.0;
/// The thickest plate (mm) a company set may list.
pub const MAX_THICKNESS: f64 = 1000.0;

/// A company's rule set (spec §6.6 "Company sets"): a built-in set made only stricter. Empty
/// `bolts` or `thicknesses` take any.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Company {
    pub name: String,
    /// The built-in set it tightens.
    pub base: Set,
    /// Scales the least edge and end distances.
    pub edge_factor: f64,
    /// Scales the least pitch, gauges and staggered hole spacing.
    pub pitch_factor: f64,
    /// The bolt designations allowed, from the base set's bolts.
    pub bolts: Vec<String>,
    /// The plate thicknesses allowed, mm.
    pub thicknesses: Vec<f64>,
    /// Whether holes may be punched.
    pub punching: bool,
}

impl Company {
    /// Refuses anything that would loosen the base set, naming the set and the field: factors
    /// finite and [`MIN_FACTOR`]…[`MAX_FACTOR`], bolts from the base set's once each, thicknesses
    /// finite in (0, [`MAX_THICKNESS`]] mm once each and at most [`MAX_THICKNESSES`], a base other
    /// than None, and a name of 1…[`MAX_NAME_CHARS`] characters, trimmed, with no control
    /// characters or text direction marks.
    pub fn validate(&self) -> Result<(), String> {
        let n = self.name.chars().count();
        if n == 0 || n > MAX_NAME_CHARS || self.name.trim() != self.name || self.name.chars().any(hidden_char) {
            return Err(name_rule());
        }
        let fail = |field: &str, why: String| Err(format!("company set \"{}\": {field} {why}", self.name));
        let Some(base) = snapshot(self.base) else {
            return fail("base", "must be eurocode, aisc, as or timber: the None set has no limits to tighten".into());
        };
        for (field, f) in [("edge_factor", self.edge_factor), ("pitch_factor", self.pitch_factor)] {
            if !(MIN_FACTOR..=MAX_FACTOR).contains(&f) {
                return fail(field, format!("must be {MIN_FACTOR} to {MAX_FACTOR}, not {f}"));
            }
        }
        for (i, b) in self.bolts.iter().enumerate() {
            if base.bolt(b).is_none() {
                // A hostile name is shown cut short.
                let shown: String = b.chars().take(MAX_BOLT_NAME_CHARS).collect();
                return fail("bolts", format!("takes {}, not {shown:?}", base.bolt_list()));
            }
            if self.bolts.iter().take(i).any(|x| x == b) {
                return fail("bolts", format!("lists {b} twice"));
            }
        }
        if self.thicknesses.len() > MAX_THICKNESSES {
            return fail("thicknesses", format!("lists at most {MAX_THICKNESSES}"));
        }
        for (i, &t) in self.thicknesses.iter().enumerate() {
            if !(t.is_finite() && t > 0.0 && t <= MAX_THICKNESS) {
                return fail("thicknesses", format!("must be over 0 and at most {MAX_THICKNESS} mm, not {t}"));
            }
            if self.thicknesses.iter().take(i).any(|x| (x - t).abs() <= THICKNESS_TOLERANCE) {
                return fail("thicknesses", format!("lists {t} mm twice"));
            }
        }
        Ok(())
    }
}

/// A control character or a text direction mark: an embedding, override or isolate mark
/// (U+202A–U+202E, U+2066–U+2069) or a standalone one (U+200E, U+200F, U+061C), which can make a
/// name read as something it isn't.
pub(crate) fn hidden_char(c: char) -> bool {
    c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{061c}')
}

/// What a company set's name must be, as a refusal gives it.
pub fn name_rule() -> String {
    format!("a company set's name must be 1 to {MAX_NAME_CHARS} characters, without spaces at either end, control characters or text direction marks")
}

/// A company set's name as names are compared, ignoring case: lower case, with a final sigma
/// taken as σ, so "ΟΣ" and "οσ" are one name.
pub fn name_key(name: &str) -> String {
    name.to_lowercase().replace('ς', "σ")
}

/// How near a plate's thickness must be to a listed one, mm.
const THICKNESS_TOLERANCE: f64 = 1e-6;

/// Company set `company` resolved: validated, then its base set's numbers carrying it.
pub fn resolve(company: &Company) -> Result<Snapshot, String> {
    company.validate()?;
    let mut s = snapshot(company.base).ok_or_else(|| format!("company set \"{}\": base has no limits", company.name))?;
    s.company = Some(company.clone());
    Ok(s)
}

/// The metric bolt sizes (the ISO coarse sizes M12–M36, `thread_forms::ISO_COARSE` from M12 up),
/// by designation: the Eurocode and AS sets take them all.
pub const BOLTS: &[(&str, f64)] = &[
    ("M12", 12.0),
    ("M14", 14.0),
    ("M16", 16.0),
    ("M18", 18.0),
    ("M20", 20.0),
    ("M22", 22.0),
    ("M24", 24.0),
    ("M27", 27.0),
    ("M30", 30.0),
    ("M36", 36.0),
];

/// 1 in, mm (exact).
const INCH: f64 = 25.4;

/// The inch bolt sizes the AISC set takes, by designation, diameter in mm.
pub const INCH_BOLTS: &[(&str, f64)] = &[
    ("1/2 in", 0.5 * INCH),
    ("5/8 in", 0.625 * INCH),
    ("3/4 in", 0.75 * INCH),
    ("7/8 in", 0.875 * INCH),
    ("1 in", INCH),
    ("1-1/8 in", 1.125 * INCH),
    ("1-1/4 in", 1.25 * INCH),
    ("1-3/8 in", 1.375 * INCH),
    ("1-1/2 in", 1.5 * INCH),
];

/// Every bolt designation any set takes, for the command's schema.
pub fn bolt_names() -> Vec<&'static str> {
    BOLTS.iter().chain(INCH_BOLTS).map(|(n, _)| *n).collect()
}

/// AISC 360-22 Table J3.3M's holes and Table J3.4M's least edge distances: designation, d, d₀ and
/// edge, mm. M14 and M18 aren't listed.
const AISC_METRIC: [(&str, f64, f64, f64); 8] = [
    ("M12", 12.0, 14.0, 18.0),
    ("M16", 16.0, 18.0, 22.0),
    ("M20", 20.0, 22.0, 26.0),
    ("M22", 22.0, 24.0, 28.0),
    ("M24", 24.0, 27.0, 30.0),
    ("M27", 27.0, 30.0, 34.0),
    ("M30", 30.0, 33.0, 38.0),
    ("M36", 36.0, 39.0, 46.0),
];

/// Table J3.3's holes and Table J3.4's least edge distances of each of [`INCH_BOLTS`], inches: d +
/// 1/8 from 1-1/8 in, and no tabulated edge past 1-1/4 in (1.25 d applies).
const AISC_INCH: [(f64, Option<f64>); 9] = [
    (0.5625, Some(0.75)),
    (0.6875, Some(0.875)),
    (0.8125, Some(1.0)),
    (0.9375, Some(1.125)),
    (1.125, Some(1.25)),
    (1.25, Some(1.5)),
    (1.375, Some(1.625)),
    (1.5, None),
    (1.625, None),
];

const EN_1993: &str = "EN 1993-1-8:2005";
const EN_1090: &str = "EN 1090-2:2018";
const TABLE_3_3: &str = "EN 1993-1-8 Table 3.3";
const NOTE_5: &str = "EN 1993-1-8 Table 3.3 note 5";
const TABLE_11: &str = "EN 1090-2 6.6.1 Table 11";
const AISC: &str = "AISC 360-22";
const J3_4: &str = "AISC 360-22 J3.4";
const J3_6: &str = "AISC 360-22 J3.6";
const AS_2020: &str = "AS 4100:2020";
const AS_1998: &str = "AS 4100:1998";
const EN_1995: &str = "EN 1995-1-1:2004 + A1 + A2";
const ISO_273: &str = "ISO 273";

/// The wood screws' outer thread diameters the Timber set takes, mm (Appendix A, "Clearance in the
/// plate").
pub const SCREWS: [f64; 6] = [4.0, 5.0, 6.0, 8.0, 10.0, 12.0];

fn checked(value: f64, clause: &str, edition: &str) -> Limit {
    Limit { value, clause: clause.into(), edition: edition.into(), confidence: Confidence::Checked }
}

fn unconfirmed(value: f64, clause: &str, edition: &str) -> Limit {
    Limit { confidence: Confidence::Unconfirmed, ..checked(value, clause, edition) }
}

/// The metric bolts with holes d + `clearance(d)`, cited to `clause` of `edition`.
fn metric_bolts(clearance: fn(f64) -> f64, clause: &str, edition: &str) -> Vec<BoltRow> {
    BOLTS.iter().map(|&(name, d)| BoltRow { name: name.into(), d, hole: checked(d + clearance(d), clause, edition), edge: None }).collect()
}

/// A set's resolved numbers; `None` for [`Set::None`], which checks geometry only.
pub fn snapshot(set: Set) -> Option<Snapshot> {
    match set {
        Set::None => None,
        Set::Eurocode => Some(Snapshot {
            set,
            edition: format!("{EN_1993} + {EN_1090}"),
            draft: true,
            basis: Basis::D0,
            bolts: metric_bolts(
                |d| {
                    if d <= 14.0 {
                        1.0
                    } else if d <= 24.0 {
                        2.0
                    } else {
                        3.0
                    }
                },
                TABLE_11,
                EN_1090,
            ),
            edge_min: Some(checked(1.2, TABLE_3_3, EN_1993)),
            edge_min_cut: None,
            end_min: Some(checked(1.2, "EN 1993-1-8 1.5", EN_1993)),
            pitch_min: Some(checked(2.2, TABLE_3_3, EN_1993)),
            gauge_min: Some(checked(2.4, TABLE_3_3, EN_1993)),
            pitch_max_factor: Some(checked(14.0, TABLE_3_3, EN_1993)),
            pitch_max_cap: Some(checked(200.0, TABLE_3_3, EN_1993)),
            pitch_max_weathering: None,
            edge_max_factor: Some(checked(4.0, TABLE_3_3, EN_1993)),
            edge_max_add: Some(checked(40.0, TABLE_3_3, EN_1993)),
            edge_max_cap: None,
            edge_max_exposed_only: true,
            stagger_gauge: Some(checked(1.2, NOTE_5, EN_1993)),
            stagger_pair: Some(checked(2.4, NOTE_5, EN_1993)),
            punch: Some(checked(1.0, "EN 1090-2 6.6.3", EN_1090)),
            p3_radius: Some(checked(2.0, "ISO 8501-3 Table 1", "ISO 8501-3:2006")),
            setscrew_engagement: Some(checked(1.11, "EN 1993-1-8:2024 5.9.3 Table 5.10", "EN 1993-1-8:2024")),
            company: None,
            timber: None,
        }),
        Set::Aisc => {
            let metric = AISC_METRIC.iter().map(|&(name, d, hole, edge)| BoltRow {
                name: name.into(),
                d,
                hole: checked(hole, "AISC 360-22 Table J3.3M", AISC),
                edge: Some(checked(edge, "AISC 360-22 Table J3.4M", AISC)),
            });
            let inch = INCH_BOLTS.iter().zip(AISC_INCH).map(|(&(name, d), (hole, edge))| BoltRow {
                name: name.into(),
                d,
                hole: checked(hole * INCH, "AISC 360-22 Table J3.3", AISC),
                edge: edge.map(|e| checked(e * INCH, "AISC 360-22 Table J3.4", AISC)),
            });
            Some(Snapshot {
                set,
                edition: format!("{AISC} + AWS D1.1:2025"),
                draft: true,
                basis: Basis::D,
                bolts: metric.chain(inch).collect(),
                edge_min: Some(checked(1.25, "AISC 360-22 Table J3.4", AISC)),
                edge_min_cut: None,
                end_min: Some(unconfirmed(1.25, "AISC 360-22 Table J3.4", AISC)),
                pitch_min: Some(checked(8.0 / 3.0, J3_4, AISC)),
                gauge_min: Some(checked(8.0 / 3.0, J3_4, AISC)),
                pitch_max_factor: Some(checked(24.0, J3_6, AISC)),
                pitch_max_cap: Some(checked(300.0, J3_6, AISC)),
                pitch_max_weathering: Some([checked(14.0, J3_6, AISC), checked(180.0, J3_6, AISC)]),
                edge_max_factor: Some(checked(12.0, J3_6, AISC)),
                edge_max_add: None,
                edge_max_cap: Some(checked(150.0, J3_6, AISC)),
                edge_max_exposed_only: false,
                stagger_gauge: None,
                stagger_pair: Some(checked(8.0 / 3.0, J3_4, AISC)),
                punch: None,
                p3_radius: None,
                setscrew_engagement: None,
                company: None,
                timber: None,
            })
        }
        Set::As => {
            let cut = |v| checked(v, "AS 4100 9.5.2", AS_2020);
            Some(Snapshot {
                set,
                edition: format!("{AS_2020} + AS/NZS 5131"),
                draft: true,
                basis: Basis::D,
                bolts: metric_bolts(|d| if d <= 24.0 { 2.0 } else { 3.0 }, "AS 4100 14.3.5.2", AS_1998),
                edge_min: Some(cut(1.75)),
                edge_min_cut: Some([cut(1.75), cut(1.5), cut(1.25)]),
                end_min: Some(unconfirmed(1.75, "AS 4100 9.5.2", AS_2020)),
                pitch_min: Some(checked(2.5, "AS 4100 9.5.1", AS_2020)),
                gauge_min: Some(checked(2.5, "AS 4100 9.5.1", AS_2020)),
                pitch_max_factor: Some(checked(15.0, "AS 4100 9.6.3", AS_1998)),
                pitch_max_cap: Some(checked(200.0, "AS 4100 9.6.3", AS_1998)),
                pitch_max_weathering: None,
                edge_max_factor: Some(checked(12.0, "AS 4100 9.6.4", AS_1998)),
                edge_max_add: None,
                edge_max_cap: Some(checked(150.0, "AS 4100 9.6.4", AS_1998)),
                edge_max_exposed_only: false,
                stagger_gauge: None,
                stagger_pair: Some(checked(2.5, "AS 4100 9.5.1", AS_2020)),
                punch: None,
                p3_radius: None,
                setscrew_engagement: None,
                company: None,
                timber: None,
            })
        }
        Set::Timber => {
            let screws = SCREWS
                .iter()
                .map(|&d| {
                    let hole = crate::hole_clearance::clearance_diameter(&format!("M{d}"), "medium")?;
                    Some(BoltRow { name: format!("{d} mm"), d, hole: checked(hole, "ISO 273 medium", ISO_273), edge: None })
                })
                .collect::<Option<Vec<_>>>()?;
            // Rule 10.4.3's d + 1 has no public source quoting it (?).
            let bolts = BOLTS.iter().map(|&(name, d)| BoltRow {
                name: name.into(),
                d,
                hole: unconfirmed(d + 1.0, "EN 1995-1-1 10.4.3", EN_1995),
                edge: None,
            });
            let t = |v: f64, clause: &str| checked(v, clause, EN_1995);
            let family = |clause: &str, [a1, a2, end_loaded, end_unloaded, side, a2_through, small, large]: [f64; 8]| TimberSpacing {
                a1: t(a1, clause),
                a2: t(a2, clause),
                end_loaded: t(end_loaded, clause),
                end_unloaded: t(end_unloaded, clause),
                side: t(side, clause),
                a2_through: t(a2_through, clause),
                side_through: [t(small, clause), t(large, clause)],
            };
            Some(Snapshot {
                set,
                edition: EN_1995.into(),
                draft: true,
                basis: Basis::D,
                bolts: bolts.collect(),
                edge_min: None,
                edge_min_cut: None,
                end_min: None,
                pitch_min: None,
                gauge_min: None,
                pitch_max_factor: None,
                pitch_max_cap: None,
                pitch_max_weathering: None,
                edge_max_factor: None,
                edge_max_add: None,
                edge_max_cap: None,
                edge_max_exposed_only: false,
                stagger_gauge: None,
                stagger_pair: None,
                punch: None,
                p3_radius: None,
                setscrew_engagement: None,
                company: None,
                timber: Some(Timber {
                    screws,
                    nail_max_d: t(6.0, "EN 1995-1-1 8.7.1 + A2"),
                    // A member running through the joint at α = 90° (Paul, 2026-12-21).
                    nail: family("EN 1995-1-1 Table 8.2", [5.0, 3.0, 12.0, 7.0, 3.0, 4.0, 5.0, 7.0]),
                    bolt: family("EN 1995-1-1 Table 8.4", [5.0, 4.0, 7.0, 4.0, 3.0, 4.0, 4.0, 4.0]),
                    bolt_end_floor: t(80.0, "EN 1995-1-1 Table 8.4"),
                    steel_plate: t(0.7, "EN 1995-1-1 8.3.1.4"),
                    plywood_plate: t(0.85, "EN 1995-1-1 8.3.1.3"),
                    plywood_edge_loaded: t(7.0, "EN 1995-1-1 8.3.1.3"),
                    plywood_edge_unloaded: t(3.0, "EN 1995-1-1 8.3.1.3"),
                    pilot: t(0.7, "EN 1995-1-1 10.4.5"),
                }),
            })
        }
    }
}

/// `v` rounded up to a whole `step`, so a value set to it never falls under it. The tolerance keeps
/// a value that is a whole step up to rounding from going up one.
pub fn round_up(v: f64, step: f64) -> f64 {
    // Dividing by the steps per unit keeps 0.1 mm steps exact (3 × 0.1 isn't 0.3).
    let per = 1.0 / step;
    (v * per - 1e-9).ceil() / per
}

/// A least limit as a value to type: itself when it is a whole 0.01 mm, else rounded up to 0.1 mm
/// (rulings 3 and 4: 2⅔ d = 53.333… is held at 53.4), so a value set to it passes its check.
pub fn least_to_type(v: f64) -> f64 {
    if ((v * 100.0) - (v * 100.0).round()).abs() <= 1e-6 { v } else { round_up(v, 0.1) }
}

/// A fillet's throat over its leg: a = 0.7 z.
pub const THROAT: f64 = 0.7;

/// A fillet's least size.
#[derive(Clone, Debug, PartialEq)]
pub enum LegMin {
    /// The throat a ≥ value, mm, whatever the parts (Eurocode).
    Throat(Limit),
    /// The leg by the thinner part: each row's f64 is its upper bound, mm, inclusive; the last row
    /// is unbounded (AISC Table J2.4).
    ByThickness(Vec<(f64, Limit)>),
}

/// What a fillet run's length factor multiplies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LengthOf {
    Throat,
    Leg,
}

/// A built-in set's weld limits (Appendix A, "Fillet weld size" and "Weld preparation"). They
/// aren't in the [`Snapshot`]: a plate saved before welds has none to read.
#[derive(Clone, Debug, PartialEq)]
pub struct WeldLimits {
    pub leg_min: LegMin,
    /// The greatest leg along a plate's edge (AISC J2.2b): the plate's thickness under the first
    /// value, mm, else the thickness less the second.
    pub leg_max: Option<[Limit; 2]>,
    /// A fillet run's length ≥ max(`length_min`, `length_factor` × the throat or the leg), mm.
    pub length_min: Limit,
    pub length_factor: Limit,
    pub length_of: LengthOf,
    /// A single bevel's angle β from the plate's normal (radians), least and most.
    pub bevel_angle: [Limit; 2],
    /// Its land (root face), mm, least and, where there is one, most.
    pub bevel_land_min: Limit,
    pub bevel_land_max: Option<Limit>,
    /// The plate thicknesses it covers, mm, least and most; none: any.
    pub bevel_thickness: Option<[Limit; 2]>,
    /// The flare-bevel throat is the set's rule (AISC Table J2.2), not a guide.
    pub flare_rule: bool,
}

/// The weld limits of `set`; `None` for [`Set::None`], which checks geometry only, and for
/// [`Set::As`], which Appendix A has no confirmed values for (ruling 8), and for [`Set::Timber`]:
/// timber isn't welded (ruling 3).
pub fn weld_limits(set: Set) -> Option<WeldLimits> {
    const ISO_9692: &str = "ISO 9692-1:2013";
    const REF_1_9_1: &str = "ISO 9692-1 ref 1.9.1";
    const J2_4: &str = "AISC 360-22 Table J2.4";
    const J2_2B: &str = "AISC 360-22 J2.2b";
    const D1_1: &str = "AWS D1.1:2025";
    const BTC_P4: &str = "AWS D1.1 Figure 5.2 BTC-P4";
    match set {
        Set::None | Set::As | Set::Timber => None,
        Set::Eurocode => Some(WeldLimits {
            leg_min: LegMin::Throat(checked(3.0, "EN 1993-1-8 4.5.2", EN_1993)),
            leg_max: None,
            length_min: checked(30.0, "EN 1993-1-8 4.5.1", EN_1993),
            length_factor: checked(6.0, "EN 1993-1-8 4.5.1", EN_1993),
            length_of: LengthOf::Throat,
            bevel_angle: [checked(35f64.to_radians(), REF_1_9_1, ISO_9692), checked(60f64.to_radians(), REF_1_9_1, ISO_9692)],
            bevel_land_min: checked(1.0, REF_1_9_1, ISO_9692),
            bevel_land_max: Some(checked(2.0, REF_1_9_1, ISO_9692)),
            bevel_thickness: Some([checked(3.0, REF_1_9_1, ISO_9692), checked(10.0, REF_1_9_1, ISO_9692)]),
            flare_rule: false,
        }),
        Set::Aisc => Some(WeldLimits {
            leg_min: LegMin::ByThickness(vec![
                (6.0, checked(3.0, J2_4, AISC)),
                (13.0, checked(5.0, J2_4, AISC)),
                (19.0, checked(6.0, J2_4, AISC)),
                (f64::INFINITY, checked(8.0, J2_4, AISC)),
            ]),
            leg_max: Some([checked(6.0, J2_2B, AISC), checked(2.0, J2_2B, AISC)]),
            length_min: checked(0.0, J2_2B, AISC),
            length_factor: checked(4.0, J2_2B, AISC),
            length_of: LengthOf::Leg,
            bevel_angle: [checked(45f64.to_radians(), BTC_P4, D1_1), checked(55f64.to_radians(), BTC_P4, D1_1)],
            bevel_land_min: checked(3.0, BTC_P4, D1_1),
            bevel_land_max: None,
            bevel_thickness: None,
            flare_rule: true,
        }),
    }
}

impl WeldLimits {
    /// The least fillet leg where the thinner part is `thinner` mm, rounded up to 0.01 mm so a leg
    /// set to it never falls under it.
    pub fn leg_min(&self, thinner: f64) -> f64 {
        let leg = match &self.leg_min {
            LegMin::Throat(l) => l.value / THROAT,
            LegMin::ByThickness(_) => self.leg_min_limit(thinner).map_or(0.0, |l| l.value),
        };
        round_up(leg, 0.01)
    }

    /// The limit the least leg comes from where the thinner part is `thinner` mm: the throat's, or
    /// the row's (none of an empty table).
    pub fn leg_min_limit(&self, thinner: f64) -> Option<&Limit> {
        match &self.leg_min {
            LegMin::Throat(l) => Some(l),
            // A thickness past every bound (or not a number) takes the last row.
            LegMin::ByThickness(rows) => rows.iter().find(|(upto, _)| thinner <= *upto).or(rows.last()).map(|(_, l)| l),
        }
    }

    /// The greatest fillet leg along the edge of a part `t` mm thick; none where the set has none.
    pub fn leg_max(&self, t: f64) -> Option<f64> {
        self.leg_max.as_ref().map(|[under, less]| if t < under.value { t } else { t - less.value })
    }

    /// The least length of a fillet run of leg `leg`.
    pub fn run_min(&self, leg: f64) -> f64 {
        let size = match self.length_of {
            LengthOf::Throat => THROAT * leg,
            LengthOf::Leg => leg,
        };
        self.length_min.value.max(self.length_factor.value * size)
    }
}

impl Snapshot {
    /// Refuses a stored snapshot whose limits don't fit its set, naming the set: a steel set
    /// without one of its limits, with a limit not finite and positive (an addend may be 0) or
    /// with Timber's block, Timber with a steel limit, without its block, or with a factor, size
    /// or spacing not finite and positive. A company set it carries is held to the bounds of a new
    /// one ([`Company::validate`]) and must tighten this set, so a hand-edited design can't loosen
    /// its base through it.
    pub fn validate(&self) -> Result<(), String> {
        let name = crate::joint_plate::set_name(self.set);
        if let Some(c) = &self.company {
            c.validate()?;
            if c.base != self.set {
                return Err(format!("company set \"{}\": base {} isn't the stored rule set {name}", c.name, crate::joint_plate::set_name(c.base)));
            }
        }
        let steel = [
            &self.edge_min,
            &self.end_min,
            &self.pitch_min,
            &self.gauge_min,
            &self.pitch_max_factor,
            &self.pitch_max_cap,
            &self.edge_max_factor,
            &self.stagger_pair,
        ];
        match &self.timber {
            None if self.set == Set::Timber => Err("the Timber rule set's stored limits are missing".into()),
            None if steel.iter().any(|l| l.is_none()) => Err(format!("the {name} rule set's stored limits are incomplete")),
            None => {
                let optional = [&self.edge_max_cap, &self.stagger_gauge, &self.punch, &self.p3_radius, &self.setscrew_engagement];
                let arrays = self.edge_min_cut.iter().flatten().chain(self.pitch_max_weathering.iter().flatten());
                let positive = steel.into_iter().chain(optional).flatten().chain(arrays).all(|l| l.value.is_finite() && l.value > 0.0);
                if !positive || self.edge_max_add.as_ref().is_some_and(|l| !(l.value.is_finite() && l.value >= 0.0)) {
                    return Err(format!("the {name} rule set's stored limits must be finite and positive"));
                }
                Ok(())
            }
            Some(_) if self.set != Set::Timber => Err(format!("the {name} rule set stores no timber limits")),
            Some(t) => {
                let other = [&self.edge_max_add, &self.edge_max_cap, &self.stagger_gauge, &self.punch, &self.p3_radius, &self.setscrew_engagement];
                if steel.iter().chain(&other).any(|l| l.is_some()) || self.edge_min_cut.is_some() || self.pitch_max_weathering.is_some() {
                    return Err("the Timber rule set stores no steel limits".into());
                }
                let spacing = |s: &TimberSpacing| {
                    let [small, large] = &s.side_through;
                    [s.a1.value, s.a2.value, s.end_loaded.value, s.end_unloaded.value, s.side.value, s.a2_through.value, small.value, large.value]
                };
                let factors = [
                    t.nail_max_d.value,
                    t.bolt_end_floor.value,
                    t.steel_plate.value,
                    t.plywood_plate.value,
                    t.plywood_edge_loaded.value,
                    t.plywood_edge_unloaded.value,
                    t.pilot.value,
                ];
                if !spacing(&t.nail).into_iter().chain(spacing(&t.bolt)).chain(factors).all(|v| v.is_finite() && v > 0.0) {
                    return Err("the Timber rule set's stored factors, sizes and spacings must be finite and positive".into());
                }
                // The pilot is narrower than the screw, so narrower than its plate hole.
                if t.pilot.value >= 1.0 {
                    return Err("the Timber rule set's stored pilot must be under 1 d".into());
                }
                if t.screws.iter().any(|s| self.bolts.iter().any(|b| b.name == s.name)) {
                    return Err("the Timber rule set's stored screws and bolts must be named apart".into());
                }
                // A fastener passes its hole: each stored hole is wider than its d.
                if let Some(b) = t.screws.iter().chain(&self.bolts).find(|b| b.hole.value <= b.d) {
                    return Err(format!("the Timber rule set's stored hole for {} must be wider than its {} mm", b.name, b.d));
                }
                Ok(())
            }
        }
    }

    /// The bolt `name` (an exact designation) if the set takes it, or under Timber the screw.
    pub fn bolt(&self, name: &str) -> Option<&BoltRow> {
        self.bolts.iter().chain(self.timber.iter().flat_map(|t| &t.screws)).find(|b| b.name == name)
    }

    /// The set's bolt designations, as error texts list them: "M12, M14, …", Timber's screws
    /// first.
    pub fn bolt_list(&self) -> String {
        self.timber.iter().flat_map(|t| &t.screws).chain(&self.bolts).map(|b| b.name.as_str()).collect::<Vec<_>>().join(", ")
    }

    /// The Timber set's least spacings for `bolt` (one of its screws or bolts) under a `plate`
    /// plate: the nail rules for a screw of d up to the threshold, factored by the plate; the bolt
    /// rules, unfactored, for a larger screw or a bolt, the loaded end at least the floor. A
    /// company set's edge factor scales a₃, a₄ and the plywood edges, its pitch factor a₁ and
    /// a₂. None under a steel set.
    pub fn timber_mins(&self, bolt: &BoltRow, plate: PlateMaterial) -> Option<TimberMins<'_>> {
        let t = self.timber.as_ref()?;
        let screw = t.screws.iter().any(|s| s.name == bolt.name);
        let family = if screw && bolt.d <= t.nail_max_d.value + 1e-9 { Family::Nail } else { Family::Bolt };
        let (rules, plate_factor) = match family {
            Family::Nail => (&t.nail, Some(if plate == PlateMaterial::Plywood { &t.plywood_plate } else { &t.steel_plate })),
            Family::Bolt => (&t.bolt, None),
        };
        let (d, ef) = (bolt.d, self.edge_factor());
        let pf = self.pitch_factor() * plate_factor.map_or(1.0, |l| l.value);
        let floor = if family == Family::Bolt { t.bolt_end_floor.value } else { 0.0 };
        let [small, large] = &rules.side_through;
        let side_through = if d < 5.0 { small } else { large };
        Some(TimberMins {
            family,
            rules,
            plate_factor,
            pitch: rules.a1.value * d * pf,
            gauge: rules.a2.value * d * pf,
            end_loaded: (rules.end_loaded.value * d).max(floor) * ef,
            end_unloaded: rules.end_unloaded.value * d * ef,
            side: rules.side.value * d * ef,
            gauge_through: rules.a2_through.value * d * pf,
            side_through: side_through.value * d * ef,
            side_through_rule: side_through,
            plywood_edge: (plate == PlateMaterial::Plywood && family == Family::Nail)
                .then_some([t.plywood_edge_loaded.value * d * ef, t.plywood_edge_unloaded.value * d * ef]),
        })
    }

    /// The normal round hole d₀ of bolt `name`, if the set takes it.
    pub fn hole(&self, name: &str) -> Option<f64> {
        self.bolt(name).map(|b| b.hole.value)
    }

    /// What the spacing factors multiply, for bolt `d` in hole `d0`.
    fn basis(&self, d: f64, d0: f64) -> f64 {
        match self.basis {
            Basis::D0 => d0,
            Basis::D => d,
        }
    }

    /// The company set's edge factor, 1 without one.
    pub fn edge_factor(&self) -> f64 {
        self.company.as_ref().map_or(1.0, |c| c.edge_factor)
    }

    /// The company set's pitch factor, 1 without one.
    pub fn pitch_factor(&self) -> f64 {
        self.company.as_ref().map_or(1.0, |c| c.pitch_factor)
    }

    /// The edge factor for edges cut as `cut`, where the set has one per cut (AS 4100 9.5.2).
    fn cut_factor(&self, cut: EdgeCut) -> Option<&Limit> {
        match (&self.edge_min_cut, cut) {
            (Some([l, _, _]), EdgeCut::Sheared) | (Some([_, l, _]), EdgeCut::Machine) | (Some([_, _, l]), EdgeCut::Rolled) => Some(l),
            (None, _) => None,
        }
    }

    /// The least edge or end distance of a bolt `d` in hole `d0` with edges cut as `cut`, and the
    /// limit it comes from: the tabulated distance `edge` if there is one, else `factor` (the cut's
    /// where the set has one, AS 4100 9.5.2) × basis; either × the company set's edge factor. A
    /// fastener with no bolt row (a rivet) passes no `edge`.
    pub fn edge_rule<'a>(&'a self, factor: &'a Limit, edge: Option<&'a Limit>, d: f64, d0: f64, cut: EdgeCut) -> (f64, &'a Limit) {
        let (v, l) = match edge {
            Some(e) => (e.value, e),
            None => {
                let f = self.cut_factor(cut).unwrap_or(factor);
                (f.value * self.basis(d, d0), f)
            }
        };
        (v * self.edge_factor(), l)
    }

    /// Least edge distance (e₁, e₂) of `bolt` in hole `d0` with edges cut as `cut`. A steel limit
    /// the set doesn't have (all of them under Timber) holds nothing: 0 here and in the least
    /// limits below, no greatest pitch or edge.
    pub fn edge_min(&self, bolt: &BoltRow, d0: f64, cut: EdgeCut) -> f64 {
        self.edge_min.as_ref().map_or(0.0, |f| self.edge_rule(f, bolt.edge.as_ref(), bolt.d, d0, cut).0)
    }

    /// Least distance from a hole to a member's end: `end_min` × basis, or under AISC and AS the
    /// edge rule applied to the end (Appendix A, ?), so the table and the cut factors hold for it
    /// as they do for [`Snapshot::edge_min`].
    pub fn end_min(&self, bolt: &BoltRow, d0: f64, cut: EdgeCut) -> f64 {
        self.end_min.as_ref().map_or(0.0, |f| self.edge_rule(f, bolt.edge.as_ref(), bolt.d, d0, cut).0)
    }

    /// Least pitch along a line (p₁).
    pub fn pitch_min(&self, d: f64, d0: f64) -> f64 {
        self.pitch_min.as_ref().map_or(0.0, |l| l.value) * self.pitch_factor() * self.basis(d, d0)
    }

    /// Least gauge between lines: p₂ for opposite holes, the staggered gauge (none where the set
    /// has no gauge minimum) for staggered ones.
    pub fn gauge_min(&self, d: f64, d0: f64, staggered: bool) -> f64 {
        let factor = if staggered { &self.stagger_gauge } else { &self.gauge_min }.as_ref().map_or(0.0, |l| l.value);
        factor * self.pitch_factor() * self.basis(d, d0)
    }

    /// Least distance between any two holes of staggered lines.
    pub fn stagger_pair_min(&self, d: f64, d0: f64) -> f64 {
        self.stagger_pair.as_ref().map_or(0.0, |l| l.value) * self.pitch_factor() * self.basis(d, d0)
    }

    /// Least pitch along a line: p₁, and for staggered lines also note 5's pair spacing, which
    /// holds two holes of one line as well as a diagonal pair.
    pub fn line_pitch_min(&self, d: f64, d0: f64, staggered: bool) -> f64 {
        let p = self.pitch_min(d, d0);
        if staggered { p.max(self.stagger_pair_min(d, d0)) } else { p }
    }

    /// Least gauge of staggered lines at `pitch` that also keeps every pair of holes apart (note 5):
    /// the staggered gauge, or the gauge whose pairs half a pitch along are the least pair spacing,
    /// rounded up to 0.1 mm so a stored value never falls under it.
    pub fn stagger_gauge_min(&self, d: f64, d0: f64, pitch: f64) -> f64 {
        // The pair spacing as the check holds it (53.33… at 53.4).
        let pair = least_to_type(self.stagger_pair_min(d, d0));
        let gauge = self.gauge_min(d, d0, true).max(solidcraft_feature_frames::frames_route::joint_plate_stagger_gauge(pair, pitch));
        round_up(gauge, 0.1)
    }

    /// Greatest pitch for the thinnest part `t` of steel `steel` (ruling 6: A847 is bare
    /// weathering steel, with its own factor and cap where the set has them).
    pub fn pitch_max(&self, t: f64, steel: SteelGrade) -> f64 {
        self.pitch_max_limits(steel).map_or(f64::INFINITY, |(factor, cap)| (factor.value * t).min(cap.value))
    }

    /// The greatest pitch's factor and cap for steel `steel`; none where the set has none.
    pub fn pitch_max_limits(&self, steel: SteelGrade) -> Option<(&Limit, &Limit)> {
        match (&self.pitch_max_weathering, steel) {
            (Some([f, c]), SteelGrade::A847) => Some((f, c)),
            _ => self.pitch_max_factor.as_ref().zip(self.pitch_max_cap.as_ref()),
        }
    }

    /// Greatest edge distance for the thinnest part `t`; none when it holds only for exposed joints
    /// and this one isn't.
    pub fn edge_max(&self, t: f64, exposed: bool) -> Option<f64> {
        let factor = self.edge_max_factor.as_ref().filter(|_| exposed || !self.edge_max_exposed_only)?;
        let e = factor.value * t + self.edge_max_add.as_ref().map_or(0.0, |l| l.value);
        Some(self.edge_max_cap.as_ref().map_or(e, |c| e.min(c.value)))
    }

    /// Whether holes of `d0` may be punched through `t`: never when the company set forbids it.
    /// The checks word this themselves (`rule_checks`); the tests pin the rule.
    #[cfg(test)]
    pub fn punch_allowed(&self, t: f64, d0: f64) -> bool {
        self.punch.as_ref().is_none_or(|p| t <= p.value * d0) && self.company.as_ref().is_none_or(|c| c.punching)
    }

    /// Whether the company set takes bolt `name` (any without a set or a list).
    pub fn bolt_allowed(&self, name: &str) -> bool {
        self.company.as_ref().is_none_or(|c| c.bolts.is_empty() || c.bolts.iter().any(|b| b == name))
    }

    /// Whether the company set takes plate thickness `t` mm (any without a set or a list).
    pub fn thickness_allowed(&self, t: f64) -> bool {
        self.company.as_ref().is_none_or(|c| c.thicknesses.is_empty() || c.thicknesses.iter().any(|x| (x - t).abs() <= THICKNESS_TOLERANCE))
    }
}

/// The rule set a joint plate follows, as it stores it: the set's resolved numbers and the
/// choices the checks read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Use {
    /// Stored by stages 4 to 6 of #21885 in their own shape too ([`stored_snapshot`]).
    #[serde(deserialize_with = "stored_snapshot")]
    pub snapshot: Snapshot,
    pub mode: Mode,
    /// For display: a rebuild never re-applies it.
    pub preset: Preset,
    /// The bolt's designation, one of the snapshot's bolts, or under Timber one of its screws.
    pub bolt: String,
    /// The bolt grade and (below) the members' steel; Timber checks neither.
    pub bolt_grade: BoltGrade,
    pub exc: Exc,
    pub edge_grade: EdgeGrade,
    pub holes: HoleMaking,
    /// Exposed to the weather: the greatest edge distance applies where it holds only then.
    pub exposed: bool,
    /// The members' steel; a plate saved before steel grades means S355.
    #[serde(default)]
    pub steel: SteelGrade,
    /// How the plate's edges are cut (AS 4100 9.5.2); sheared when missing.
    #[serde(default)]
    pub edge_cut: EdgeCut,
    /// The plate's material, which the Timber set's checks read; steel when missing.
    #[serde(default, skip_serializing_if = "PlateMaterial::is_steel")]
    pub plate: PlateMaterial,
}

/// A snapshot as stages 4 to 6 of #21885 stored it: Eurocode's numbers with the hole clearance by
/// bolt size in place of a bolt table, and no options the other sets brought. Those builds reach
/// main and nightlies one stage at a time, so their plates are read, never written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stage4Snapshot {
    set: Set,
    edition: String,
    draft: bool,
    clearance_small: Limit,
    clearance_medium: Limit,
    clearance_large: Limit,
    edge_min: Limit,
    end_min: Limit,
    pitch_min: Limit,
    gauge_min: Limit,
    pitch_max_factor: Limit,
    pitch_max_cap: Limit,
    edge_max_factor: Limit,
    edge_max_add: Limit,
    stagger_gauge: Limit,
    stagger_pair: Limit,
    punch: Limit,
    #[serde(default)]
    setscrew_engagement: Option<Limit>,
    #[serde(default)]
    company: Option<Company>,
}

impl Stage4Snapshot {
    /// The snapshot it was: the Eurocode bolt table with its clearances (M12–M14, M16–M24, M27 up),
    /// edge distances by d₀ and the greatest edge only when exposed, as stage 4 checked them, and
    /// the options it didn't have at their Eurocode values.
    fn snapshot(self) -> Snapshot {
        let hole = |d: f64| {
            let c = if d <= 14.0 {
                &self.clearance_small
            } else if d <= 24.0 {
                &self.clearance_medium
            } else {
                &self.clearance_large
            };
            Limit { value: d + c.value, ..c.clone() }
        };
        let bolts = BOLTS.iter().map(|&(name, d)| BoltRow { name: name.into(), d, hole: hole(d), edge: None }).collect();
        let p3_radius = snapshot(Set::Eurocode).and_then(|s| s.p3_radius);
        Snapshot {
            set: self.set,
            edition: self.edition,
            draft: self.draft,
            basis: Basis::D0,
            bolts,
            edge_min: Some(self.edge_min),
            edge_min_cut: None,
            end_min: Some(self.end_min),
            pitch_min: Some(self.pitch_min),
            gauge_min: Some(self.gauge_min),
            pitch_max_factor: Some(self.pitch_max_factor),
            pitch_max_cap: Some(self.pitch_max_cap),
            pitch_max_weathering: None,
            edge_max_factor: Some(self.edge_max_factor),
            edge_max_add: Some(self.edge_max_add),
            edge_max_cap: None,
            edge_max_exposed_only: true,
            stagger_gauge: Some(self.stagger_gauge),
            stagger_pair: Some(self.stagger_pair),
            punch: Some(self.punch),
            p3_radius,
            setscrew_engagement: self.setscrew_engagement,
            company: self.company,
            timber: None,
        }
    }
}

/// A stored snapshot: this build's shape, or stage 4 to 6's ([`Stage4Snapshot`], one with hole
/// clearances and no bolt table) as the snapshot it stood for.
fn stored_snapshot<'de, D: Deserializer<'de>>(de: D) -> Result<Snapshot, D::Error> {
    let v = serde_json::Value::deserialize(de)?;
    let stage4 = v.get("bolts").is_none() && v.get("clearance_small").is_some();
    if stage4 {
        serde_json::from_value::<Stage4Snapshot>(v).map(Stage4Snapshot::snapshot).map_err(serde::de::Error::custom)
    } else {
        serde_json::from_value(v).map_err(serde::de::Error::custom)
    }
}

/// A preset's edge distance, pitch, gauge and end clearance.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spacing {
    pub edge: f64,
    pub pitch: f64,
    pub gauge: f64,
    pub end: f64,
}

/// Typical: `v` × 1.25 rounded up to a whole 5 mm. The tolerance keeps a product that is a whole
/// 5 mm up to rounding from going up a step.
fn typical(v: f64) -> f64 {
    ((v * 1.25 / 5.0) - 1e-9).ceil() * 5.0
}

/// The spacings a steel set's preset gives `bolt` with edges cut as `cut`; `None` for
/// [`Preset::Custom`] and under Timber, whose presets depend on the plate ([`timber_preset`]).
/// Minimum is the limits rounded up to 0.1 mm (ruling 4), so each passes its own check. Typical is
/// the minimum × 1.25, rounded up to a whole 5 mm. A staggered gauge is the least for the preset's
/// own pitch ([`Snapshot::stagger_gauge_min`]).
pub fn preset(s: &Snapshot, bolt: &BoltRow, preset: Preset, staggered: bool, cut: EdgeCut) -> Option<Spacing> {
    if s.timber.is_some() {
        return None;
    }
    let (d, d0) = (bolt.d, bolt.hole.value);
    let gauge = |pitch: f64| if staggered { s.stagger_gauge_min(d, d0, pitch) } else { s.gauge_min(d, d0, false) };
    let (edge, pitch, end) = (s.edge_min(bolt, d0, cut), s.line_pitch_min(d, d0, staggered), s.end_min(bolt, d0, cut));
    match preset {
        Preset::Minimum => {
            let [edge, pitch, end] = [edge, pitch, end].map(|v| round_up(v, 0.1));
            Some(Spacing { edge, pitch, gauge: round_up(gauge(pitch), 0.1), end })
        }
        Preset::Typical => {
            let pitch = typical(pitch);
            Some(Spacing { edge: typical(edge), pitch, gauge: typical(gauge(pitch)), end: typical(end) })
        }
        Preset::Custom => None,
    }
}

/// The spacings a Timber preset gives `bolt` (a screw or a bolt of the set) under a `plate` plate;
/// `None` for [`Preset::Custom`] and under a steel set. As [`preset`], from the set's least
/// limits ([`Snapshot::timber_mins`]): a₁, a₂ (also for staggered lines, which have no rule of
/// their own: ruling 9), the loaded end (the members' default), and for the plate's edge a
/// plywood plate's loaded edge under the nail rules; a plate EN 1995-1-1 gives no edge rule
/// (ruling 6: steel, or plywood under the bolt rules) takes the timber's side distance a₄ as it is,
/// rounded up to 0.1 mm but not raised by Typical.
pub fn timber_preset(s: &Snapshot, bolt: &BoltRow, preset: Preset, plate: PlateMaterial) -> Option<Spacing> {
    let m = s.timber_mins(bolt, plate)?;
    let edge = |f: fn(f64) -> f64| m.plywood_edge.map_or_else(|| round_up(m.side, 0.1), |[loaded, _]| f(loaded));
    // The gauge holds on a member running through the joint too, across its grain.
    let at = |f: fn(f64) -> f64| Spacing { edge: edge(f), pitch: f(m.pitch), gauge: f(m.gauge.max(m.gauge_through)), end: f(m.end_loaded) };
    match preset {
        Preset::Minimum => Some(at(|v| round_up(v, 0.1))),
        Preset::Typical => Some(at(typical)),
        Preset::Custom => None,
    }
}

#[cfg(test)]
mod tests {
    /// A plate stored by stage 4 to 6 (Eurocode with M12–M14 +1, M16–M24 +2, M27 up +3 clearances
    /// and no bolt table) opens: its snapshot is the Eurocode table with those holes, d₀ the basis,
    /// the greatest edge only when exposed.
    #[test]
    fn a_stage_4_snapshot_reads_as_eurocode() {
        let l = |v: f64, clause: &str, ed: &str| serde_json::json!({"value": v, "clause": clause, "edition": ed, "confidence": "checked"});
        let (t33, n5, t11, e93, e90) = (TABLE_3_3, NOTE_5, TABLE_11, EN_1993, EN_1090);
        let snapshot = serde_json::json!({
            "set": "eurocode", "edition": format!("{e93} + {e90}"), "draft": true,
            "clearance_small": l(1.0, t11, e90), "clearance_medium": l(2.0, t11, e90), "clearance_large": l(3.0, t11, e90),
            "edge_min": l(1.2, t33, e93), "end_min": l(1.2, "EN 1993-1-8 1.5", e93), "pitch_min": l(2.2, t33, e93),
            "gauge_min": l(2.4, t33, e93), "pitch_max_factor": l(14.0, t33, e93), "pitch_max_cap": l(200.0, t33, e93),
            "edge_max_factor": l(4.0, t33, e93), "edge_max_add": l(40.0, t33, e93), "stagger_gauge": l(1.2, n5, e93),
            "stagger_pair": l(2.4, n5, e93), "punch": l(1.4, "EN 1090-2 6.6.3", e90),
        });
        let stored = serde_json::json!({
            "snapshot": snapshot, "mode": "enforce", "preset": "typical", "bolt": "M20", "bolt_grade": "8.8", "exc": "exc2",
            "edge_grade": "p1", "holes": "drilled", "exposed": true,
        });
        let used: Use = serde_json::from_value(stored).unwrap();
        let s = &used.snapshot;
        assert_eq!((s.set, s.basis, s.edge_max_exposed_only), (Set::Eurocode, Basis::D0, true));
        for (name, d0) in [("M12", 13.0), ("M14", 15.0), ("M16", 18.0), ("M20", 22.0), ("M24", 26.0), ("M27", 30.0), ("M36", 39.0)] {
            assert_eq!(s.hole(name), Some(d0), "{name}");
        }
        assert_eq!(s.edge_max(10.0, true), Some(80.0));
        assert_eq!(s.edge_max(10.0, false), None);
        // A stored limit stays as it was stored: a later edition doesn't change a plate already made.
        assert_eq!(s.punch.as_ref().map(|p| p.value), Some(1.4));
    }

    use super::*;
    use cad_geom::det::DetMath;

    fn eurocode() -> Snapshot {
        snapshot(Set::Eurocode).expect("the Eurocode set has a snapshot")
    }

    fn aisc() -> Snapshot {
        snapshot(Set::Aisc).expect("the AISC set has a snapshot")
    }

    fn aus() -> Snapshot {
        snapshot(Set::As).expect("the AS set has a snapshot")
    }

    fn timber() -> Snapshot {
        snapshot(Set::Timber).expect("the Timber set has a snapshot")
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    /// Bolt `name` of `s`, which the set takes.
    fn row<'a>(s: &'a Snapshot, name: &str) -> &'a BoltRow {
        s.bolt(name).unwrap_or_else(|| panic!("{name} in {:?}", s.set))
    }

    /// Clearance holes step +1, +2, +3 mm by bolt range (EN 1090-2 Table 11).
    #[test]
    fn eurocode_clearances_follow_en_1090_2_table_11() {
        let s = eurocode();
        for (name, d0) in [("M12", 13.0), ("M14", 15.0), ("M16", 18.0), ("M24", 26.0), ("M27", 30.0), ("M36", 39.0)] {
            assert_eq!(s.hole(name), Some(d0), "{name}");
        }
        assert!(snapshot(Set::None).is_none());
    }

    /// Every d₀-based minimum at M20 (d₀ 22) and M12 (d₀ 13).
    #[test]
    fn eurocode_limits_at_two_sizes() {
        let s = eurocode();
        for (name, edge, pitch, opposite, staggered, pair) in [("M20", 26.4, 48.4, 52.8, 26.4, 52.8), ("M12", 15.6, 28.6, 31.2, 15.6, 31.2)] {
            let b = row(&s, name);
            let (d, d0) = (b.d, b.hole.value);
            assert!(close(s.edge_min(b, d0, EdgeCut::Sheared), edge));
            assert!(close(s.end_min(b, d0, EdgeCut::Sheared), edge));
            assert!(close(s.pitch_min(d, d0), pitch));
            assert!(close(s.gauge_min(d, d0, false), opposite));
            assert!(close(s.gauge_min(d, d0, true), staggered));
            assert!(close(s.stagger_pair_min(d, d0), pair));
        }
    }

    /// Max pitch min(14t, 200) and max edge 4t + 40 (exposed only).
    #[test]
    fn max_pitch_and_edge_follow_the_thinner_part() {
        let s = eurocode();
        assert!(close(s.pitch_max(8.0, SteelGrade::S355), 112.0));
        assert_eq!(s.edge_max(8.0, true), Some(72.0));
        assert_eq!(s.edge_max(8.0, false), None);
        assert!(close(s.pitch_max(20.0, SteelGrade::S355), 200.0));
        assert_eq!(s.edge_max(20.0, true), Some(120.0));
    }

    /// AISC: 24t ≤ 300 and 12t ≤ 150, exposed or not; A847 (bare weathering) 14t ≤ 180 (J3.6). AS:
    /// 15t ≤ 200 and 12t ≤ 150 (AS 4100:1998 9.6.3, 9.6.4).
    #[test]
    fn max_pitch_and_edge_per_set() {
        let (a, s) = (aisc(), aus());
        for exposed in [true, false] {
            assert!(close(a.pitch_max(8.0, SteelGrade::A500C), 192.0));
            assert_eq!(a.edge_max(8.0, exposed), Some(96.0));
            assert!(close(a.pitch_max(30.0, SteelGrade::A1085), 300.0));
            assert_eq!(a.edge_max(30.0, exposed), Some(150.0));
            assert!(close(s.pitch_max(8.0, SteelGrade::C350L0), 120.0));
            assert_eq!(s.edge_max(8.0, exposed), Some(96.0));
            assert!(close(s.pitch_max(20.0, SteelGrade::C350L0), 200.0));
            assert_eq!(s.edge_max(20.0, exposed), Some(150.0));
        }
        assert!(close(a.pitch_max(8.0, SteelGrade::A847), 112.0));
        assert!(close(a.pitch_max(20.0, SteelGrade::A847), 180.0));
    }

    /// AISC Table J3.3M/J3.3 holes and Table J3.4M/J3.4 edges, row by row (1 in = 25.4 mm); M14 and
    /// M18 aren't listed; past the tables d + 1/8 in and 1.25 d. Spacings are 2⅔ d.
    #[test]
    fn aisc_holes_and_edges_follow_tables_j3_3_and_j3_4() {
        let s = aisc();
        assert_eq!(s.basis, Basis::D);
        for (name, d0, edge) in [
            ("M12", 14.0, 18.0),
            ("M16", 18.0, 22.0),
            ("M20", 22.0, 26.0),
            ("M22", 24.0, 28.0),
            ("M24", 27.0, 30.0),
            ("M27", 30.0, 34.0),
            ("M30", 33.0, 38.0),
            ("M36", 39.0, 46.0),
        ] {
            let b = row(&s, name);
            assert_eq!((b.hole.value, s.edge_min(b, d0, EdgeCut::Sheared)), (d0, edge), "{name}");
        }
        for name in ["M14", "M18"] {
            assert_eq!(s.bolt(name), None, "{name}");
        }
        let inch = |x: f64| x * 25.4;
        for (name, d, d0, edge) in [
            ("1/2 in", 0.5, 0.5625, Some(0.75)),
            ("5/8 in", 0.625, 0.6875, Some(0.875)),
            ("3/4 in", 0.75, 0.8125, Some(1.0)),
            ("7/8 in", 0.875, 0.9375, Some(1.125)),
            ("1 in", 1.0, 1.125, Some(1.25)),
            ("1-1/8 in", 1.125, 1.25, Some(1.5)),
            ("1-1/4 in", 1.25, 1.375, Some(1.625)),
            ("1-3/8 in", 1.375, 1.5, None),
            ("1-1/2 in", 1.5, 1.625, None),
        ] {
            let b = row(&s, name);
            assert!(close(b.d, inch(d)) && close(b.hole.value, inch(d0)), "{name}: {b:?}");
            let want = edge.map_or(1.25 * inch(d), inch);
            assert!(close(s.edge_min(b, b.hole.value, EdgeCut::Rolled), want), "{name}");
            // The member's end takes the edge rule (Appendix A, ?).
            assert!(close(s.end_min(b, b.hole.value, EdgeCut::Rolled), want), "{name}");
        }
        // 1-3/8 in: 34.925 + 3.175 = 38.1 mm, edge 1.25 × 34.925 = 43.65625 mm.
        let b = row(&s, "1-3/8 in");
        assert!(close(b.hole.value, 38.1) && close(s.edge_min(b, 38.1, EdgeCut::Sheared), 43.65625));
        // 3/4 in: hole 13/16 in = 20.6375 mm.
        assert_eq!(s.hole("3/4 in").map(|h| (h * 1e4).round() / 1e4), Some(20.6375));
        let b = row(&s, "M20");
        assert!(close(s.pitch_min(b.d, b.hole.value), 160.0 / 3.0) && close(s.gauge_min(20.0, 22.0, false), 160.0 / 3.0));
        assert_eq!(s.gauge_min(20.0, 22.0, true), 0.0, "no staggered gauge minimum");
        assert!(close(s.stagger_pair_min(20.0, 22.0), 160.0 / 3.0));
        assert_eq!(s.bolts.len(), 17);
    }

    /// AS 4100 9.5.2: 1.75 d sheared or hand flame-cut, 1.5 d machine-cut, 1.25 d rolled; holes d + 2
    /// to M24, d + 3 above (AS 4100:1998 14.3.5.2); spacings 2.5 d.
    #[test]
    fn as_edges_follow_the_cutting() {
        let s = aus();
        let b = row(&s, "M20");
        for (cut, edge) in [(EdgeCut::Sheared, 35.0), (EdgeCut::Machine, 30.0), (EdgeCut::Rolled, 25.0)] {
            assert!(close(s.edge_min(b, 22.0, cut), edge), "{cut:?}");
            assert!(close(s.end_min(b, 22.0, cut), edge), "{cut:?}: the end takes the edge rule");
        }
        for (name, d0) in [("M12", 14.0), ("M14", 16.0), ("M24", 26.0), ("M27", 30.0), ("M36", 39.0)] {
            assert_eq!(s.hole(name), Some(d0), "{name}");
        }
        assert!(close(s.pitch_min(20.0, 22.0), 50.0) && close(s.stagger_pair_min(20.0, 22.0), 50.0));
        assert_eq!(s.bolts.len(), BOLTS.len());
    }

    /// Punching only when t ≤ d₀: the nominal thickness no greater than the nominal hole
    /// diameter (EN 1090-2 6.6.3). AISC has no thickness limit.
    #[test]
    fn punching_needs_t_at_most_d0() {
        let s = eurocode();
        assert!(s.punch_allowed(22.0, 22.0));
        assert!(!s.punch_allowed(23.0, 22.0));
        assert!(aisc().punch_allowed(100.0, 22.0));
    }

    /// Minimum is the limits; Typical is 1.25 × them up to a whole 5 mm; Custom has none.
    #[test]
    fn presets_minimum_and_typical() {
        let s = eurocode();
        let m20 = row(&s, "M20");
        let min = preset(&s, m20, Preset::Minimum, false, EdgeCut::Sheared).expect("minimum");
        for (got, want) in [(min.edge, 26.4), (min.pitch, 48.4), (min.gauge, 52.8), (min.end, 26.4)] {
            assert!(close(got, want), "{min:?}");
        }
        assert_eq!(preset(&s, m20, Preset::Typical, false, EdgeCut::Sheared), Some(Spacing { edge: 35.0, pitch: 65.0, gauge: 70.0, end: 35.0 }));
        // Staggered (note 5): every pair is 2.4 d₀ = 52.8 apart, two holes of one line too, so the
        // pitch is at least 52.8 (Typical 66 → 70); the gauge keeps the diagonal pairs at 52.8 at
        // the preset's pitch: √(52.8² − 26.4²) = 45.73 → 45.8 at pitch 52.8; √(52.8² − 35²) = 39.53
        // → 39.6 at pitch 70, × 1.25 = 49.5 → 50.
        let min = preset(&s, m20, Preset::Minimum, true, EdgeCut::Sheared).expect("minimum");
        for (got, want) in [(min.edge, 26.4), (min.pitch, 52.8), (min.gauge, 45.8), (min.end, 26.4)] {
            assert!(close(got, want), "{min:?}");
        }
        assert!(min.gauge.det_hypot(min.pitch / 2.0) >= s.stagger_pair_min(20.0, 22.0), "{min:?}");
        assert!(min.pitch >= s.stagger_pair_min(20.0, 22.0), "{min:?}");
        assert_eq!(preset(&s, m20, Preset::Typical, true, EdgeCut::Sheared), Some(Spacing { edge: 35.0, pitch: 70.0, gauge: 50.0, end: 35.0 }));
        // A wide pitch leaves note 5's 1.2 d₀ gauge: 26.4 at pitch 200.
        assert!(close(s.stagger_gauge_min(20.0, 22.0, 200.0), 26.4));
        assert_eq!(preset(&s, m20, Preset::Custom, false, EdgeCut::Sheared), None);
    }

    /// Ruling 4: Minimum rounds up to 0.1 mm, so every value passes its own limit. AISC M20: pitch
    /// 2⅔ × 20 = 53.33 → 53.4, edge 26 (Table J3.4M); Eurocode's Minimum is unchanged.
    #[test]
    fn presets_round_up_and_pass_their_own_limits() {
        assert_eq!(round_up(53.333_333_333, 0.1), 53.4);
        assert_eq!(round_up(26.400_000_000_000_002, 0.1), 26.4);
        assert_eq!(round_up(4.285_714, 0.01), 4.29);
        let a = aisc();
        let min = preset(&a, row(&a, "M20"), Preset::Minimum, false, EdgeCut::Sheared).expect("minimum");
        // The end follows the edge rule (Appendix A, ?): Table J3.4M's 26 for M20.
        assert_eq!(min, Spacing { edge: 26.0, pitch: 53.4, gauge: 53.4, end: 26.0 });
        let e = eurocode();
        assert_eq!(
            preset(&e, row(&e, "M20"), Preset::Minimum, false, EdgeCut::Sheared),
            Some(Spacing { edge: 26.4, pitch: 48.4, gauge: 52.8, end: 26.4 })
        );
        let s = aus();
        for (s, name, staggered, cut) in [
            (&a, "M20", false, EdgeCut::Sheared),
            (&a, "3/4 in", true, EdgeCut::Sheared),
            (&a, "1-3/8 in", false, EdgeCut::Sheared),
            (&s, "M20", true, EdgeCut::Machine),
            (&e, "M12", true, EdgeCut::Sheared),
        ] {
            let b = row(s, name);
            let (d, d0) = (b.d, b.hole.value);
            let m = preset(s, b, Preset::Minimum, staggered, cut).expect("minimum");
            assert!(m.edge >= s.edge_min(b, d0, cut) && m.pitch >= s.pitch_min(d, d0) && m.end >= s.end_min(b, d0, cut), "{name}: {m:?}");
            assert!(m.gauge >= s.gauge_min(d, d0, staggered), "{name}: {m:?}");
            assert!(!staggered || m.gauge.det_hypot(m.pitch / 2.0) >= s.stagger_pair_min(d, d0) - 1e-9, "{name}: {m:?}");
        }
        // 3/4 in: edge 1 in = 25.4 mm from the table.
        let min = preset(&a, row(&a, "3/4 in"), Preset::Minimum, false, EdgeCut::Sheared).expect("minimum");
        assert_eq!(min.edge, 25.4);
    }

    /// Every limit of `s`, named, destructured in full so a new limit can't skip the tests below.
    fn every_limit(s: Snapshot) -> Vec<(String, Limit)> {
        let Snapshot {
            set: _,
            edition: _,
            draft: _,
            basis: _,
            bolts,
            edge_min,
            edge_min_cut,
            end_min,
            pitch_min,
            gauge_min,
            pitch_max_factor,
            pitch_max_cap,
            pitch_max_weathering,
            edge_max_factor,
            edge_max_add,
            edge_max_cap,
            edge_max_exposed_only: _,
            stagger_gauge,
            stagger_pair,
            punch,
            p3_radius,
            setscrew_engagement,
            company: _,
            timber,
        } = s;
        let mut out: Vec<(String, Limit)> = Vec::new();
        for (n, l) in [
            ("edge_min", edge_min),
            ("end_min", end_min),
            ("pitch_min", pitch_min),
            ("gauge_min", gauge_min),
            ("pitch_max_factor", pitch_max_factor),
            ("pitch_max_cap", pitch_max_cap),
            ("edge_max_factor", edge_max_factor),
            ("stagger_pair", stagger_pair),
            ("edge_max_add", edge_max_add),
            ("edge_max_cap", edge_max_cap),
            ("stagger_gauge", stagger_gauge),
            ("punch", punch),
            ("p3_radius", p3_radius),
            ("setscrew_engagement", setscrew_engagement),
        ] {
            out.extend(l.map(|l| (n.to_string(), l)));
        }
        out.extend(edge_min_cut.into_iter().flatten().map(|l| ("edge_min_cut".to_string(), l)));
        out.extend(pitch_max_weathering.into_iter().flatten().map(|l| ("pitch_max_weathering".to_string(), l)));
        if let Some(Timber {
            screws,
            nail_max_d,
            nail,
            bolt,
            bolt_end_floor,
            steel_plate,
            plywood_plate,
            plywood_edge_loaded,
            plywood_edge_unloaded,
            pilot,
        }) = timber
        {
            for (family, TimberSpacing { a1, a2, end_loaded, end_unloaded, side, a2_through, side_through: [small, large] }) in
                [("nail", nail), ("bolt", bolt)]
            {
                for (n, l) in [
                    ("a1", a1),
                    ("a2", a2),
                    ("end_loaded", end_loaded),
                    ("end_unloaded", end_unloaded),
                    ("side", side),
                    ("a2_through", a2_through),
                    ("side_through_small", small),
                    ("side_through", large),
                ] {
                    out.push((format!("{family} {n}"), l));
                }
            }
            for (n, l) in [
                ("nail_max_d", nail_max_d),
                ("bolt_end_floor", bolt_end_floor),
                ("steel_plate", steel_plate),
                ("plywood_plate", plywood_plate),
                ("plywood_edge_loaded", plywood_edge_loaded),
                ("plywood_edge_unloaded", plywood_edge_unloaded),
                ("pilot", pilot),
            ] {
                out.push((n.to_string(), l));
            }
            out.extend(screws.into_iter().map(|b| (format!("{} hole", b.name), b.hole)));
        }
        for b in bolts {
            out.push((format!("{} hole", b.name), b.hole));
            out.extend(b.edge.map(|e| (format!("{} edge", b.name), e)));
        }
        out
    }

    /// Every limit of `s` names its clause and edition, and is ✓ but those named `unconfirmed` (?).
    fn assert_marks(s: Snapshot, unconfirmed: &[&str]) {
        assert_eq!(s.validate(), Ok(()), "{:?}", s.set);
        for (name, l) in every_limit(s) {
            assert!(!l.clause.is_empty() && !l.edition.is_empty(), "{name}: {l:?}");
            let want = if unconfirmed.contains(&name.as_str()) { Confidence::Unconfirmed } else { Confidence::Checked };
            assert_eq!(l.confidence, want, "{name}: {l:?}");
        }
    }

    /// Every Eurocode limit names its clause and edition and is ✓; the set is a draft.
    #[test]
    fn every_eurocode_limit_carries_clause_edition_and_a_tick() {
        let s = eurocode();
        assert_eq!((s.set, s.basis, s.draft, s.edge_max_exposed_only, &s.company), (Set::Eurocode, Basis::D0, true, true, &None));
        assert_eq!(s.edition, "EN 1993-1-8:2005 + EN 1090-2:2018");
        let engagement = s.setscrew_engagement.clone().expect("the Table 5.10 limit");
        assert_eq!((engagement.value, engagement.edition.as_str()), (1.11, "EN 1993-1-8:2024"));
        assert_eq!(s.p3_radius.as_ref().map(|l| l.value), Some(2.0));
        assert!(s.edge_min_cut.is_none() && s.pitch_max_weathering.is_none() && s.edge_max_cap.is_none());
        assert_eq!(s.bolts.len(), BOLTS.len());
        assert_marks(s, &[]);
    }

    /// Every AISC limit names its clause and edition and is ✓ but the member's end (?); the set is a
    /// draft with no staggered gauge, punching, P3 radius or setscrew limit.
    #[test]
    fn every_aisc_limit_carries_clause_edition_and_a_mark() {
        let s = aisc();
        assert_eq!((s.set, s.basis, s.draft, s.edge_max_exposed_only, &s.company), (Set::Aisc, Basis::D, true, false, &None));
        assert_eq!(s.edition, "AISC 360-22 + AWS D1.1:2025");
        assert!(s.stagger_gauge.is_none() && s.punch.is_none() && s.p3_radius.is_none() && s.setscrew_engagement.is_none());
        assert!(s.edge_max_add.is_none() && s.edge_min_cut.is_none());
        assert_eq!(s.pitch_max_weathering.as_ref().map(|[f, c]| (f.value, c.value)), Some((14.0, 180.0)));
        assert_marks(s, &["end_min"]);
    }

    /// Every AS limit names its clause and edition and is ✓ but the member's end (?); the set is a
    /// draft with no staggered gauge, punching, P3 radius or setscrew limit.
    #[test]
    fn every_as_limit_carries_clause_edition_and_a_mark() {
        let s = aus();
        assert_eq!((s.set, s.basis, s.draft, s.edge_max_exposed_only, &s.company), (Set::As, Basis::D, true, false, &None));
        assert_eq!(s.edition, "AS 4100:2020 + AS/NZS 5131");
        assert!(s.stagger_gauge.is_none() && s.punch.is_none() && s.p3_radius.is_none() && s.setscrew_engagement.is_none());
        assert!(s.edge_max_add.is_none() && s.pitch_max_weathering.is_none());
        assert_eq!(s.edge_min_cut.as_ref().map(|c| c.clone().map(|l| l.value)), Some([1.75, 1.5, 1.25]));
        assert_marks(s, &["end_min"]);
    }

    /// Appendix A's weld limits: a ≥ 3 (4.5.2), so z ≥ 4.29; runs ≥ max(30, 6a) (4.5.1); single
    /// bevel β 35–60°, land 1–2, t 3–10 (ISO 9692-1:2013 ref 1.9.1); all ✓. None and AS have none.
    #[test]
    fn weld_limits_follow_appendix_a() {
        assert_eq!(weld_limits(Set::None), None);
        assert_eq!(weld_limits(Set::As), None);
        let w = weld_limits(Set::Eurocode).expect("the Eurocode set has weld limits");
        for t in [3.0, 10.0, 40.0] {
            assert!(close(w.leg_min(t), 4.29) && THROAT * w.leg_min(t) >= 3.0, "{}", w.leg_min(t));
        }
        assert_eq!(w.leg_max(10.0), None);
        assert!(close(w.run_min(6.0), 30.0) && close(w.run_min(10.0), 42.0));
        let WeldLimits {
            leg_min: LegMin::Throat(throat_min),
            leg_max: None,
            length_min,
            length_factor,
            length_of: LengthOf::Throat,
            bevel_angle: [a0, a1],
            bevel_land_min: l0,
            bevel_land_max: Some(l1),
            bevel_thickness: Some([t0, t1]),
            flare_rule: false,
        } = w
        else {
            panic!("Eurocode's weld limits have the Eurocode shape")
        };
        assert_eq!((throat_min.value, throat_min.clause.as_str()), (3.0, "EN 1993-1-8 4.5.2"));
        assert!(close(a0.value.to_degrees(), 35.0) && close(a1.value.to_degrees(), 60.0));
        assert_eq!([l0.value, l1.value, t0.value, t1.value], [1.0, 2.0, 3.0, 10.0]);
        for l in [&throat_min, &length_min, &length_factor] {
            assert_eq!(l.edition, "EN 1993-1-8:2005", "{l:?}");
        }
        assert_eq!(length_min.clause, "EN 1993-1-8 4.5.1");
        for l in [&a0, &a1, &l0, &l1, &t0, &t1] {
            assert_eq!((l.clause.as_str(), l.edition.as_str()), ("ISO 9692-1 ref 1.9.1", "ISO 9692-1:2013"), "{l:?}");
        }
        for l in [throat_min, length_min, length_factor, a0, a1, l0, l1, t0, t1] {
            assert_eq!(l.confidence, Confidence::Checked, "{l:?}");
        }
    }

    /// AISC Table J2.4 by the thinner part (bounds inclusive), J2.2b's greatest leg along an edge,
    /// runs ≥ 4 × leg, BTC-P4's 45–55° bevel with a land ≥ 3 and no thickness range; all ✓.
    #[test]
    fn aisc_weld_limits() {
        let w = weld_limits(Set::Aisc).expect("the AISC set has weld limits");
        for (t, leg) in [(3.0, 3.0), (5.0, 3.0), (6.0, 3.0), (6.01, 5.0), (10.0, 5.0), (13.0, 5.0), (16.0, 6.0), (19.0, 6.0), (25.0, 8.0)] {
            assert_eq!(w.leg_min(t), leg, "t {t}");
        }
        assert_eq!((w.leg_max(5.0), w.leg_max(6.0), w.leg_max(10.0)), (Some(5.0), Some(4.0), Some(8.0)));
        assert!(close(w.run_min(6.0), 24.0) && close(w.run_min(1.0), 4.0));
        assert!(close(w.bevel_angle[0].value.to_degrees(), 45.0) && close(w.bevel_angle[1].value.to_degrees(), 55.0));
        assert_eq!((w.bevel_land_min.value, &w.bevel_land_max, &w.bevel_thickness, w.flare_rule), (3.0, &None, &None, true));
        let LegMin::ByThickness(rows) = &w.leg_min else { panic!("by thickness") };
        let limits = rows.iter().map(|(_, l)| l).chain(w.leg_max.iter().flatten()).chain([&w.length_min, &w.length_factor]).chain(&w.bevel_angle);
        for l in limits.chain([&w.bevel_land_min]) {
            assert!(!l.clause.is_empty() && !l.edition.is_empty() && l.confidence == Confidence::Checked, "{l:?}");
        }
    }

    /// Bolts are known by exact designation only; the metric ones are ISO coarse sizes, and every
    /// set's bolts are among the schema's names.
    #[test]
    fn bolts_are_named_exactly() {
        let s = eurocode();
        assert_eq!(s.bolt("M20").map(|b| b.d), Some(20.0));
        for name in ["m20", "M20 ", "M33", "M999", "", "3/4 in"] {
            assert_eq!(s.bolt(name), None, "{name:?}");
        }
        for &(name, d) in BOLTS {
            let t = crate::tapped_thread(name).unwrap();
            assert_eq!(t.series, crate::thread_forms::ThreadItem::IsoMetricCoarse, "{name}");
            assert_eq!(t.major_diameter, d, "{name}");
        }
        let names = bolt_names();
        assert_eq!(names.len(), BOLTS.len() + INCH_BOLTS.len());
        for s in [eurocode(), aisc(), aus()] {
            assert!(s.bolts.iter().all(|b| names.contains(&b.name.as_str())), "{:?}", s.set);
        }
    }

    /// Grades and steels belong to one set each, and each set's defaults are its own (ruling 13).
    #[test]
    fn grades_and_steels_belong_to_their_set() {
        for set in [Set::Eurocode, Set::Aisc, Set::As] {
            assert_eq!((BoltGrade::default_for(set).set(), SteelGrade::default_for(set).set()), (set, set));
        }
        assert_eq!((BoltGrade::default_for(Set::Aisc), SteelGrade::default_for(Set::As)), (BoltGrade::A325, SteelGrade::C350L0));
        assert_eq!((BoltGrade::G8_8TF.name(), SteelGrade::A847.set()), ("8.8/TF", Set::Aisc));
    }

    /// The stored names are stable: lower-case enums, "4.6"-style bolt grades, and a snapshot
    /// that round-trips and refuses unknown keys.
    #[test]
    fn joint_rules_serde_names() -> serde_json::Result<()> {
        let names = serde_json::to_string(&(
            [Set::None, Set::Eurocode, Set::Aisc, Set::As, Set::Timber],
            Mode::Warn,
            Preset::Typical,
            Exc::Exc2,
            EdgeGrade::P3,
            HoleMaking::Punched,
            [BoltGrade::G4_6, BoltGrade::G5_6, BoltGrade::G8_8, BoltGrade::G10_9],
            [BoltGrade::A307, BoltGrade::A325, BoltGrade::A490, BoltGrade::G4_6S, BoltGrade::G8_8S, BoltGrade::G8_8TB, BoltGrade::G8_8TF],
            Confidence::Unconfirmed,
            [SteelGrade::S235, SteelGrade::S275, SteelGrade::S355, SteelGrade::S420, SteelGrade::S460],
            [SteelGrade::A500C, SteelGrade::A1085, SteelGrade::A847, SteelGrade::C250L0, SteelGrade::C350L0, SteelGrade::C450L0],
            [EdgeCut::Sheared, EdgeCut::Machine, EdgeCut::Rolled],
            [Basis::D0, Basis::D],
            [PlateMaterial::Steel, PlateMaterial::Plywood],
        ))?;
        assert_eq!(
            names,
            r#"[["none","eurocode","aisc","as","timber"],"warn","typical","exc2","p3","punched",["4.6","5.6","8.8","10.9"],["a307","a325","a490","4.6/s","8.8/s","8.8/tb","8.8/tf"],"unconfirmed",["s235","s275","s355","s420","s460"],["a500c","a1085","a847","c250l0","c350l0","c450l0"],["sheared","machine","rolled"],["d0","d"],["steel","plywood"]]"#
        );
        // A snapshot made before setscrews reads with no engagement limit.
        let mut old = serde_json::to_value(eurocode())?;
        if let Some(o) = old.as_object_mut() {
            o.remove("setscrew_engagement");
        }
        assert_eq!(serde_json::from_value::<Snapshot>(old)?.setscrew_engagement, None);
        for s in [eurocode(), aisc(), aus(), timber()] {
            let json = serde_json::to_value(&s)?;
            // No company set: no key, so a stage 4a snapshot reads and writes the same; a steel
            // set writes no timber key, and Timber no steel limit.
            assert!(json.get("company").is_none(), "{json}");
            assert_eq!(json.get("timber").is_some(), s.set == Set::Timber, "{json}");
            assert_eq!(json.get("pitch_min").is_some(), s.set != Set::Timber, "{json}");
            assert_eq!(serde_json::from_value::<Snapshot>(json.clone())?, s);
            let mut extra = json;
            if let Some(o) = extra.as_object_mut() {
                o.insert("bogus".into(), 1.into());
            }
            assert!(serde_json::from_value::<Snapshot>(extra).is_err());
        }
        Ok(())
    }

    /// A stored bolt table is hostile input: more than 32 rows, a diameter, hole or edge that isn't
    /// finite and positive, or a name that is empty, long or hidden is refused on load.
    #[test]
    fn stored_bolt_tables_are_bounded() -> serde_json::Result<()> {
        use serde_json::Value;
        let good = serde_json::to_value(aisc())?;
        let with = |f: &dyn Fn(&mut Value)| {
            let mut v = good.clone();
            f(&mut v);
            serde_json::from_value::<Snapshot>(v)
        };
        assert!(with(&|_| {}).is_ok());
        let first = good["bolts"][0].clone();
        let named = |n: usize| {
            (0..n)
                .map(|i| {
                    let mut r = first.clone();
                    r["name"] = format!("B{i}").into();
                    r
                })
                .collect::<Vec<_>>()
        };
        assert!(with(&|v| v["bolts"] = Value::Array(named(MAX_BOLTS))).is_ok());
        let bad: [(&str, &dyn Fn(&mut Value)); 8] = [
            ("at most 32", &|v| v["bolts"] = Value::Array(named(MAX_BOLTS + 1))),
            ("list M12 twice", &|v| v["bolts"][1] = first.clone()),
            ("finite and positive", &|v| v["bolts"][0]["d"] = 0.into()),
            ("finite and positive", &|v| v["bolts"][0]["hole"]["value"] = (-14.0).into()),
            ("finite and positive", &|v| v["bolts"][0]["edge"]["value"] = 0.into()),
            ("names", &|v| v["bolts"][0]["name"] = "".into()),
            ("names", &|v| v["bolts"][0]["name"] = "M".repeat(17).into()),
            ("names", &|v| v["bolts"][0]["name"] = "M\u{202e}20".into()),
        ];
        for (want, f) in bad {
            let e = with(f).expect_err(want).to_string();
            assert!(e.contains(want) && e.len() < 300, "{e}");
        }
        // JSON has no NaN or infinity; a number too large to hold is refused by the parser.
        assert!(serde_json::from_str::<Snapshot>(&good.to_string().replacen("\"d\":12.0", "\"d\":1e999", 1)).is_err());
        Ok(())
    }

    /// Appendix A's Timber table, value by value and clause by clause: ISO 273 medium plate holes
    /// for the 4…12 mm screws (✓), bolts M12–M36 in d + 1 holes (10.4.3, ?), the nail rules (Table
    /// 8.2) and bolt rules (Table 8.4) with the 80 mm loaded end floor, the d ≤ 6 threshold
    /// (8.7.1 + A2), the 0.7 steel (8.3.1.4) and 0.85 plywood (8.3.1.3) factors, plywood edges 7 d
    /// and 3 d (8.3.1.3, ruling 6) and the pilot 0.7 d (10.4.5); no steel limit, a draft.
    #[test]
    fn timber_limits_follow_appendix_a() {
        let s = timber();
        assert_eq!((s.set, s.basis, s.draft, s.edition.as_str(), &s.company), (Set::Timber, Basis::D, true, "EN 1995-1-1:2004 + A1 + A2", &None));
        let Some(Timber {
            screws,
            nail_max_d,
            nail,
            bolt,
            bolt_end_floor,
            steel_plate,
            plywood_plate,
            plywood_edge_loaded,
            plywood_edge_unloaded,
            pilot,
        }) = s.timber.clone()
        else {
            panic!("the Timber block")
        };
        let fields =
            |b: &BoltRow| (b.name.clone(), b.d, b.hole.value, b.hole.clause.clone(), b.hole.edition.clone(), b.hole.confidence, b.edge.clone());
        let iso = |name: &str, d: f64, hole: f64| {
            (name.to_string(), d, hole, "ISO 273 medium".to_string(), "ISO 273".to_string(), Confidence::Checked, None)
        };
        assert_eq!(
            screws.iter().map(fields).collect::<Vec<_>>(),
            [
                iso("4 mm", 4.0, 4.5),
                iso("5 mm", 5.0, 5.5),
                iso("6 mm", 6.0, 6.6),
                iso("8 mm", 8.0, 9.0),
                iso("10 mm", 10.0, 11.0),
                iso("12 mm", 12.0, 13.5)
            ]
        );
        let ed = "EN 1995-1-1:2004 + A1 + A2";
        assert_eq!(
            s.bolts.iter().map(fields).collect::<Vec<_>>(),
            BOLTS
                .iter()
                .map(|&(n, d)| (n.to_string(), d, d + 1.0, "EN 1995-1-1 10.4.3".to_string(), ed.to_string(), Confidence::Unconfirmed, None))
                .collect::<Vec<_>>()
        );
        let l = |l: Limit| (l.value, l.clause, l.edition, l.confidence);
        let want = |v: f64, clause: &str| (v, clause.to_string(), ed.to_string(), Confidence::Checked);
        let family = |f: TimberSpacing| {
            let TimberSpacing { a1, a2, end_loaded, end_unloaded, side, a2_through, side_through: [small, large] } = f;
            [a1, a2, end_loaded, end_unloaded, side, a2_through, small, large].map(l)
        };
        let t82 = "EN 1995-1-1 Table 8.2";
        let t84 = "EN 1995-1-1 Table 8.4";
        // Then a₂ and a₄,t (d < 5, d ≥ 5) across the grain, on a member running through.
        assert_eq!(family(nail), [5.0, 3.0, 12.0, 7.0, 3.0, 4.0, 5.0, 7.0].map(|v| want(v, t82)));
        assert_eq!(family(bolt), [5.0, 4.0, 7.0, 4.0, 3.0, 4.0, 4.0, 4.0].map(|v| want(v, t84)));
        assert_eq!(
            [nail_max_d, bolt_end_floor, steel_plate, plywood_plate, plywood_edge_loaded, plywood_edge_unloaded, pilot].map(l),
            [
                want(6.0, "EN 1995-1-1 8.7.1 + A2"),
                want(80.0, t84),
                want(0.7, "EN 1995-1-1 8.3.1.4"),
                want(0.85, "EN 1995-1-1 8.3.1.3"),
                want(7.0, "EN 1995-1-1 8.3.1.3"),
                want(3.0, "EN 1995-1-1 8.3.1.3"),
                want(0.7, "EN 1995-1-1 10.4.5"),
            ]
        );
        // No steel limit is stored, not even as a made-up number; every limit carries its clause,
        // edition and mark.
        assert!(
            [&s.edge_min, &s.end_min, &s.pitch_min, &s.gauge_min, &s.pitch_max_factor, &s.pitch_max_cap, &s.edge_max_factor, &s.stagger_pair]
                .iter()
                .all(|l| l.is_none())
        );
        let bolts: Vec<String> = BOLTS.iter().map(|(n, _)| format!("{n} hole")).collect();
        assert_marks(s.clone(), &bolts.iter().map(String::as_str).collect::<Vec<_>>());
        // Screws and bolts are both found by name; the list gives the screws first.
        assert_eq!((s.hole("6 mm"), s.hole("M16")), (Some(6.6), Some(17.0)));
        assert!(s.bolt_list().starts_with("4 mm, 5 mm, 6 mm, 8 mm, 10 mm, 12 mm, M12"), "{}", s.bolt_list());
        // A steel set's presets don't apply, and the steel limits hold nothing.
        let m16 = row(&s, "M16");
        assert_eq!(preset(&s, m16, Preset::Minimum, false, EdgeCut::Sheared), None);
        assert_eq!((s.pitch_min(16.0, 17.0), s.pitch_max(10.0, SteelGrade::S355), s.edge_max(10.0, true)), (0.0, f64::INFINITY, None));
    }

    /// The Timber spacings: a 6 mm screw takes the nail rules × 0.7 under steel (pitch 21, gauge
    /// 12.6, across the grain 16.8, which the presets give) or × 0.85 under plywood (pitch 25.5), ends 72 / 42, side 18, plywood edges 42 / 18;
    /// an 8 mm screw and an M16 bolt the bolt rules, unfactored, the loaded end at least 80 mm.
    /// Minimum rounds up to 0.1 mm, Typical × 1.25 to 5 mm; a steel plate's edge is a₄ under both,
    /// and the bolt rules give a plywood plate no edge rule (8.3.1.3 is for nails), so a₄ too.
    #[test]
    fn timber_spacings_and_presets() {
        let s = timber();
        let six = row(&s, "6 mm");
        let m = s.timber_mins(six, PlateMaterial::Steel).expect("timber");
        assert_eq!(m.family, Family::Nail);
        for (got, want) in [(m.pitch, 21.0), (m.gauge, 12.6), (m.end(true), 72.0), (m.end(false), 42.0), (m.side, 18.0)] {
            assert!(close(got, want), "{got} != {want}");
        }
        assert_eq!(m.plywood_edge, None);
        let ply = s.timber_mins(six, PlateMaterial::Plywood).expect("timber");
        assert!(close(ply.pitch, 25.5) && ply.plywood_edge == Some([42.0, 18.0]), "{ply:?}");
        for (name, end, unloaded) in [("8 mm", 80.0, 32.0), ("M16", 112.0, 64.0)] {
            let m = s.timber_mins(row(&s, name), PlateMaterial::Plywood).expect("timber");
            let d = row(&s, name).d;
            assert_eq!(m.family, Family::Bolt, "{name}");
            assert!(close(m.pitch, 5.0 * d) && close(m.gauge, 4.0 * d) && close(m.end(true), end) && close(m.end(false), unloaded), "{name}: {m:?}");
            assert_eq!(m.plywood_edge, None, "{name}");
        }
        assert_eq!(timber_preset(&s, six, Preset::Minimum, PlateMaterial::Steel), Some(Spacing { edge: 18.0, pitch: 21.0, gauge: 16.8, end: 72.0 }));
        assert_eq!(timber_preset(&s, six, Preset::Typical, PlateMaterial::Steel), Some(Spacing { edge: 18.0, pitch: 30.0, gauge: 25.0, end: 90.0 }));
        assert_eq!(
            timber_preset(&s, six, Preset::Minimum, PlateMaterial::Plywood),
            Some(Spacing { edge: 42.0, pitch: 25.5, gauge: 20.4, end: 72.0 })
        );
        let m16 = row(&s, "M16");
        assert_eq!(timber_preset(&s, m16, Preset::Minimum, PlateMaterial::Steel), Some(Spacing { edge: 48.0, pitch: 80.0, gauge: 64.0, end: 112.0 }));
        assert_eq!(
            timber_preset(&s, m16, Preset::Typical, PlateMaterial::Steel),
            Some(Spacing { edge: 48.0, pitch: 100.0, gauge: 80.0, end: 140.0 })
        );
        assert_eq!(timber_preset(&s, m16, Preset::Typical, PlateMaterial::Plywood).map(|p| p.edge), Some(48.0));
        assert_eq!(timber_preset(&s, m16, Preset::Custom, PlateMaterial::Steel), None);
        assert_eq!(timber_preset(&eurocode(), row(&eurocode(), "M16"), Preset::Minimum, PlateMaterial::Steel), None);
        // A company set on Timber: its edge factor scales a₃, a₄ and the plywood edges, its pitch
        // factor a₁ and a₂.
        let c = Company { base: Set::Timber, edge_factor: 1.5, pitch_factor: 2.0, bolts: vec!["6 mm".into(), "M16".into()], ..acme() };
        let s = resolve(&c).expect("a Timber company set");
        let m = s.timber_mins(row(&s, "6 mm"), PlateMaterial::Plywood).expect("timber");
        for (got, want) in [(m.pitch, 51.0), (m.gauge, 30.6), (m.end(true), 108.0), (m.end(false), 63.0), (m.side, 27.0)] {
            assert!(close(got, want), "{got} != {want}");
        }
        assert_eq!(m.plywood_edge, Some([63.0, 27.0]));
        assert!(close(s.timber_mins(row(&s, "M16"), PlateMaterial::Steel).expect("timber").end(true), 168.0));
        assert!(s.bolt_allowed("6 mm") && !s.bolt_allowed("8 mm"));
        let e = Company { base: Set::Timber, bolts: vec!["7 mm".into()], ..acme() }.validate().expect_err("7 mm");
        assert!(e.contains("bolts") && e.contains("4 mm, 5 mm"), "{e}");
    }

    /// A stored snapshot is held to its set: a steel set missing a limit or carrying Timber's
    /// block, Timber carrying a steel limit, missing its block, with a factor that isn't positive,
    /// a pilot of 1 d or more, or a screw's or bolt's hole no wider than its d, is refused naming
    /// the set.
    #[test]
    fn stored_snapshots_fit_their_set() {
        let t = timber();
        let block = t.timber.clone();
        let e = eurocode();
        // A screw or bolt row whose hole is no wider than its d (CodeRabbit 4917972012).
        let narrow =
            |rows: &[BoltRow]| rows.iter().map(|b| BoltRow { hole: Limit { value: b.d, ..b.hole.clone() }, ..b.clone() }).collect::<Vec<_>>();
        let narrow_screws = block.clone().map(|b| Timber { screws: narrow(&b.screws), ..b });
        let bad: [(Snapshot, &str); 9] = [
            (Snapshot { timber: narrow_screws, ..t.clone() }, "the Timber rule set's stored hole for 4 mm must be wider than its 4 mm"),
            (Snapshot { bolts: narrow(&t.bolts), ..t.clone() }, "the Timber rule set's stored hole for M12 must be wider than its 12 mm"),
            (Snapshot { pitch_min: None, ..eurocode() }, "the Eurocode rule set's stored limits are incomplete"),
            (Snapshot { timber: block.clone(), ..aisc() }, "the AISC rule set stores no timber limits"),
            (Snapshot { timber: None, ..t.clone() }, "the Timber rule set's stored limits are missing"),
            (Snapshot { pitch_min: e.pitch_min.clone(), ..t.clone() }, "the Timber rule set stores no steel limits"),
            (Snapshot { punch: e.punch.clone(), ..t.clone() }, "the Timber rule set stores no steel limits"),
            (
                Snapshot { timber: block.clone().map(|b| Timber { steel_plate: Limit { value: 0.0, ..b.steel_plate.clone() }, ..b }), ..t.clone() },
                "finite and positive",
            ),
            (
                Snapshot { timber: block.map(|b| Timber { pilot: Limit { value: 1.0, ..b.pilot.clone() }, ..b }), ..t.clone() },
                "pilot must be under 1 d",
            ),
        ];
        for (s, want) in bad {
            let e = s.validate().expect_err(want);
            assert!(e.contains(want), "{e}");
        }
        for s in [eurocode(), aisc(), aus(), timber()] {
            assert_eq!(s.validate(), Ok(()));
        }
    }

    /// A stored steel limit, the optional ones too, must be finite and positive (an addend may
    /// be 0), and a stored company set is held to a new one's bounds before its factors are used:
    /// a hand-edited design can't loosen a limit or overflow a check's text.
    #[test]
    fn stored_limits_are_finite_and_positive() {
        let at = |l: &Option<Limit>, value: f64| l.clone().map(|l| Limit { value, ..l });
        let (e, a, au) = (eurocode(), aisc(), aus());
        let cut = |value: f64| au.edge_min_cut.clone().map(|[x, y, z]| [Limit { value, ..x }, y, z]);
        let weathering = |value: f64| a.pitch_max_weathering.clone().map(|[x, y]| [x, Limit { value, ..y }]);
        let positive = "rule set's stored limits must be finite and positive";
        let bad: Vec<(Snapshot, &str)> = vec![
            (Snapshot { edge_min: at(&e.edge_min, f64::NAN), ..eurocode() }, positive),
            (Snapshot { pitch_max_cap: at(&e.pitch_max_cap, f64::INFINITY), ..eurocode() }, positive),
            (Snapshot { gauge_min: at(&e.gauge_min, -2.4), ..eurocode() }, positive),
            (Snapshot { punch: at(&e.punch, 0.0), ..eurocode() }, positive),
            (Snapshot { p3_radius: at(&e.p3_radius, -2.0), ..eurocode() }, positive),
            (Snapshot { edge_max_add: at(&e.edge_max_add, -40.0), ..eurocode() }, positive),
            (Snapshot { edge_max_add: at(&e.edge_max_add, f64::INFINITY), ..eurocode() }, positive),
            (Snapshot { edge_min_cut: cut(f64::NAN), ..aus() }, positive),
            (Snapshot { edge_max_cap: at(&au.edge_max_cap, f64::NEG_INFINITY), ..aus() }, positive),
            (Snapshot { pitch_max_weathering: weathering(-180.0), ..aisc() }, positive),
            (Snapshot { company: Some(Company { edge_factor: -5.0, ..acme() }), ..eurocode() }, "edge_factor must be 1 to 5"),
            (Snapshot { company: Some(Company { pitch_factor: f64::NAN, ..acme() }), ..eurocode() }, "pitch_factor must be 1 to 5"),
            (Snapshot { company: Some(acme()), ..aisc() }, "base Eurocode isn't the stored rule set AISC"),
        ];
        for (s, want) in bad {
            let e = s.validate().expect_err(want);
            assert!(e.contains(want), "{e}");
        }
        assert_eq!(Snapshot { edge_max_add: at(&e.edge_max_add, 0.0), ..eurocode() }.validate(), Ok(()));
        assert_eq!(Snapshot { company: Some(acme()), ..eurocode() }.validate(), Ok(()));
    }

    fn acme() -> Company {
        Company {
            name: "Acme".into(),
            base: Set::Eurocode,
            edge_factor: 1.0,
            pitch_factor: 1.0,
            bolts: Vec::new(),
            thicknesses: Vec::new(),
            punching: true,
        }
    }

    /// A company set only tightens its base: anything looser, unknown or unbounded is refused,
    /// naming the set and the field; the bounds themselves pass.
    #[test]
    fn company_validation_refuses_anything_looser() {
        for c in [
            acme(),
            Company { edge_factor: 5.0, ..acme() },
            Company { name: "A".repeat(128), bolts: vec!["M20".into(), "M12".into()], ..acme() },
            Company { thicknesses: (1..=64).map(f64::from).collect(), ..acme() },
            Company { thicknesses: vec![1000.0, 0.5], punching: false, ..acme() },
        ] {
            assert_eq!(c.validate(), Ok(()), "{c:?}");
            let s = resolve(&c).expect("resolves");
            assert_eq!(s.company.as_ref(), Some(&c));
            assert_eq!(Snapshot { company: None, ..s }, eurocode());
        }
        let bad = [
            ("edge_factor", Company { edge_factor: 0.99, ..acme() }),
            ("pitch_factor", Company { pitch_factor: 5.01, ..acme() }),
            ("edge_factor", Company { edge_factor: f64::NAN, ..acme() }),
            ("pitch_factor", Company { pitch_factor: f64::INFINITY, ..acme() }),
            ("bolts", Company { bolts: vec!["M99".into()], ..acme() }),
            ("bolts", Company { bolts: vec!["M20".into(), "M16".into(), "M20".into()], ..acme() }),
            ("thicknesses", Company { thicknesses: vec![0.0], ..acme() }),
            ("thicknesses", Company { thicknesses: vec![-1.0], ..acme() }),
            ("thicknesses", Company { thicknesses: vec![f64::NAN], ..acme() }),
            ("thicknesses", Company { thicknesses: vec![1000.5], ..acme() }),
            ("thicknesses", Company { thicknesses: vec![8.0, 10.0, 8.0], ..acme() }),
            ("thicknesses", Company { thicknesses: (1..=65).map(f64::from).collect(), ..acme() }),
            ("base", Company { base: Set::None, ..acme() }),
        ];
        let hostile = Company { bolts: vec!["X".repeat(100_000)], ..acme() };
        let e = hostile.validate().expect_err("hostile bolt");
        assert!(e.len() < 200 && e.contains(&format!("{:?}", "X".repeat(16))), "{e}");
        for (field, c) in bad {
            let e = c.validate().expect_err(field);
            assert!(e.starts_with("company set \"Acme\": ") && e.contains(field), "{e}");
            assert_eq!(resolve(&c), Err(e));
        }
        let long = "A".repeat(129);
        // A standalone direction mark (LRM, RLM, ALM) is refused too.
        for name in ["", " A", "A ", &long, "A\u{7}B", "A\nB", "A\u{202e}B", "A\u{2066}B", "Acme\u{200f}Fab", "Acme\u{200e}Fab", "Acme\u{61c}Fab"] {
            let c = Company { name: name.into(), ..acme() };
            let e = c.validate().expect_err(name);
            assert!(e.contains("name"), "{e}");
            assert!(resolve(&c).is_err());
        }
        // An ordinary right-to-left name is fine.
        assert_eq!(Company { name: "شركة الحديد".into(), ..acme() }.validate(), Ok(()));
    }

    /// A company set may tighten AISC or AS too, with bolts from its base's list: inch bolts on
    /// AISC, M14 on AS but not on AISC (Table J3.3M doesn't list it); None is no base.
    #[test]
    fn company_sets_tighten_any_base() {
        let on = |base, bolts: &[&str]| Company { base, bolts: bolts.iter().map(|b| b.to_string()).collect(), ..acme() };
        let s = resolve(&Company { edge_factor: 1.1, ..on(Set::Aisc, &["3/4 in", "M20"]) }).expect("an AISC company set");
        assert_eq!(s.set, Set::Aisc);
        assert!(s.bolt_allowed("3/4 in") && !s.bolt_allowed("M16"));
        // The tabulated edge is tightened too: 1 in × 1.1.
        assert!(close(s.edge_min(row(&s, "3/4 in"), 20.6375, EdgeCut::Sheared), 27.94));
        assert!(resolve(&on(Set::As, &["M14"])).is_ok());
        for (c, field) in [(on(Set::Aisc, &["M14"]), "bolts"), (on(Set::Eurocode, &["3/4 in"]), "bolts"), (on(Set::None, &[]), "base")] {
            let e = c.validate().expect_err(field);
            assert!(e.starts_with("company set \"Acme\": ") && e.contains(field), "{e}");
        }
        let e = on(Set::Aisc, &["M14"]).validate().unwrap_err();
        assert!(e.contains("1-1/2 in") && e.contains("\"M14\""), "{e}");
    }

    /// Edge 1.1 and pitch 1.25 on M20 (d₀ 22): e 1.2 × 1.1 × 22 = 29.04, end 29.04, p₁ 2.2 × 1.25 ×
    /// 22 = 60.5, p₂ and the staggered pair 2.4 × 1.25 × 22 = 66; the greatest pitch and edge stay.
    #[test]
    fn company_factors_scale_the_minimums() {
        let s = resolve(&Company { edge_factor: 1.1, pitch_factor: 1.25, ..acme() }).expect("resolves");
        let m20 = row(&s, "M20");
        let d0 = m20.hole.value;
        assert!(close(d0, 22.0));
        for (got, want) in [
            (s.edge_min(m20, d0, EdgeCut::Sheared), 29.04),
            (s.end_min(m20, d0, EdgeCut::Sheared), 29.04),
            (s.pitch_min(20.0, d0), 60.5),
            (s.gauge_min(20.0, d0, false), 66.0),
            (s.gauge_min(20.0, d0, true), 33.0),
            (s.stagger_pair_min(20.0, d0), 66.0),
            (s.pitch_max(8.0, SteelGrade::S355), 112.0),
        ] {
            assert!(close(got, want), "{got} != {want}");
        }
        assert_eq!(s.edge_max(8.0, true), Some(72.0));
        // The staggered gauge follows the scaled pair: √(66² − 30.25²) = 58.66 → 58.7 at p 60.5.
        assert!(close(s.stagger_gauge_min(20.0, d0, 60.5), 58.7));
        // Minimum rounds up to 0.1 mm (ruling 4): 29.04 → 29.1.
        let min = preset(&s, m20, Preset::Minimum, false, EdgeCut::Sheared).expect("minimum");
        assert_eq!(min, Spacing { edge: 29.1, pitch: 60.5, gauge: 66.0, end: 29.1 });
    }

    /// Every steel set's staggered presets keep every pair of holes, two of one line and a diagonal
    /// pair, as far apart as the check asks: the least pair spacing rounded up as a value to type,
    /// also under a company set whose factor puts it between two steps. Eurocode M20's stay.
    #[test]
    fn staggered_presets_pass_the_pair_check() {
        for base in [Set::Eurocode, Set::Aisc, Set::As] {
            for pitch_factor in [1.0, 1.01] {
                let s = resolve(&Company { base, pitch_factor, ..acme() }).expect("resolves");
                for b in &s.bolts {
                    let (d, d0) = (b.d, b.hole.value);
                    for p in [Preset::Minimum, Preset::Typical] {
                        let got = preset(&s, b, p, true, EdgeCut::Sheared).expect("spacings");
                        let pair = solidcraft_feature_frames::frames_route::joint_plate_stagger_pair(got.gauge, got.pitch).min(got.pitch);
                        let least = least_to_type(s.stagger_pair_min(d, d0));
                        assert!(pair >= least - 1e-9, "{base:?} × {pitch_factor} {} {p:?}: {pair} under {least}, {got:?}", b.name);
                        assert!(got.gauge >= least_to_type(s.gauge_min(d, d0, true)) - 1e-9, "{base:?} × {pitch_factor} {}: {got:?}", b.name);
                    }
                }
            }
        }
        assert!(close(eurocode().stagger_gauge_min(20.0, 22.0, 52.8), 45.8));
    }

    /// Restrictions: listed bolts and thicknesses (to 1e-6 mm) only, and no punching when off;
    /// empty lists and no company set take anything.
    #[test]
    fn company_restrictions_allow_only_the_listed() {
        let c = Company { bolts: vec!["M16".into(), "M24".into()], thicknesses: vec![8.0, 10.0, 12.0], punching: false, ..acme() };
        let s = resolve(&c).expect("resolves");
        assert!(s.bolt_allowed("M16") && !s.bolt_allowed("M20"));
        assert!(s.thickness_allowed(10.0 + 5e-7) && !s.thickness_allowed(9.0) && !s.thickness_allowed(10.0 + 1e-5));
        assert!(!s.punch_allowed(10.0, 22.0));
        for s in [eurocode(), resolve(&acme()).expect("resolves")] {
            assert!(s.bolt_allowed("M20") && s.thickness_allowed(9.0) && s.punch_allowed(10.0, 22.0));
        }
    }
}
