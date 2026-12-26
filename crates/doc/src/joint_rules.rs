//! Joint plate rule sets (#21885): the built-in sets as data, the resolved snapshot a plate
//! stores, the limit functions and the spacing presets. Every value, clause, edition and
//! confidence mark comes from the design's Appendix A (`docs/design/joint-plate.md`); none is
//! signed off against a bought copy of the standards yet, so the Eurocode set is a draft.
use serde::{Deserialize, Serialize};

/// A built-in rule set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Set {
    /// Geometry only.
    None,
    /// EN 1993-1-8:2005 + EN 1090-2:2018.
    Eurocode,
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

/// Bolt property class.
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
}

/// The members' steel grade, which the setscrew engagement limit depends on.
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
}

impl SteelGrade {
    pub fn name(self) -> &'static str {
        match self {
            SteelGrade::S235 => "S235",
            SteelGrade::S275 => "S275",
            SteelGrade::S355 => "S355",
            SteelGrade::S420 => "S420",
            SteelGrade::S460 => "S460",
        }
    }
}

impl BoltGrade {
    pub fn name(self) -> &'static str {
        match self {
            BoltGrade::G4_6 => "4.6",
            BoltGrade::G5_6 => "5.6",
            BoltGrade::G8_8 => "8.8",
            BoltGrade::G10_9 => "10.9",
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

/// A rule set's resolved numbers, as a plate stores them: a later edition of the built-in set
/// doesn't change a plate already made.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub set: Set,
    pub edition: String,
    pub draft: bool,
    /// Hole clearance for M12–M14.
    pub clearance_small: Limit,
    /// Hole clearance for M16–M24.
    pub clearance_medium: Limit,
    /// Hole clearance from M27 up.
    pub clearance_large: Limit,
    /// e₁, e₂ ≥ factor × d₀.
    pub edge_min: Limit,
    /// Distance to a member's end ≥ factor × d₀ (e₁ to the adjacent end of any part).
    pub end_min: Limit,
    /// p₁ ≥ factor × d₀.
    pub pitch_min: Limit,
    /// p₂ ≥ factor × d₀.
    pub gauge_min: Limit,
    /// p ≤ min(factor × t, cap).
    pub pitch_max_factor: Limit,
    pub pitch_max_cap: Limit,
    /// e ≤ factor × t + add, when exposed.
    pub edge_max_factor: Limit,
    pub edge_max_add: Limit,
    /// Staggered rows: gauge ≥ factor × d₀ …
    pub stagger_gauge: Limit,
    /// … with every pair ≥ factor × d₀ apart.
    pub stagger_pair: Limit,
    /// Punching allowed when t ≤ factor × d₀.
    pub punch: Limit,
    /// A setscrew's thread engagement in the tapped wall ≥ factor × d, for 8.8 in S355 only (the
    /// only pair Appendix A confirms). Snapshots made before setscrews have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setscrew_engagement: Option<Limit>,
    /// The company set that tightens these limits, if any: its factors scale the minimums and
    /// its restrictions are checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company: Option<Company>,
}

/// Most plate thicknesses a company set lists.
pub const MAX_THICKNESSES: usize = 64;
/// Longest company set name, in characters.
pub const MAX_NAME_CHARS: usize = 128;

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
    /// The bolt designations allowed, from [`BOLTS`].
    pub bolts: Vec<String>,
    /// The plate thicknesses allowed, mm.
    pub thicknesses: Vec<f64>,
    /// Whether holes may be punched.
    pub punching: bool,
}

impl Company {
    /// Refuses anything that would loosen the base set, naming the set and the field: factors
    /// finite and 1…5, bolts from [`BOLTS`] once each, thicknesses finite in (0, 1000] mm once each
    /// and at most [`MAX_THICKNESSES`], a Eurocode base, and a name of 1…[`MAX_NAME_CHARS`]
    /// characters, trimmed, with no control characters or text direction marks.
    pub fn validate(&self) -> Result<(), String> {
        let n = self.name.chars().count();
        if n == 0 || n > MAX_NAME_CHARS || self.name.trim() != self.name || self.name.chars().any(hidden_char) {
            return Err(name_rule());
        }
        let fail = |field: &str, why: String| Err(format!("company set \"{}\": {field} {why}", self.name));
        if self.base != Set::Eurocode {
            return fail("base", "must be eurocode: only the Eurocode set has limits to tighten".into());
        }
        for (field, f) in [("edge_factor", self.edge_factor), ("pitch_factor", self.pitch_factor)] {
            if !(1.0..=5.0).contains(&f) {
                return fail(field, format!("must be 1 to 5, not {f}"));
            }
        }
        for (i, b) in self.bolts.iter().enumerate() {
            if bolt(b).is_none() {
                let names: Vec<&str> = BOLTS.iter().map(|(n, _)| *n).collect();
                // A hostile name is shown cut short.
                let shown: String = b.chars().take(16).collect();
                return fail("bolts", format!("takes {}, not {shown:?}", names.join(", ")));
            }
            if self.bolts.iter().take(i).any(|x| x == b) {
                return fail("bolts", format!("lists {b} twice"));
            }
        }
        if self.thicknesses.len() > MAX_THICKNESSES {
            return fail("thicknesses", format!("lists at most {MAX_THICKNESSES}"));
        }
        for (i, &t) in self.thicknesses.iter().enumerate() {
            if !(t.is_finite() && t > 0.0 && t <= 1000.0) {
                return fail("thicknesses", format!("must be over 0 and at most 1000 mm, not {t}"));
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

/// The bolt sizes a rule set takes (the ISO coarse sizes M12–M36, `thread_forms::ISO_COARSE` from
/// M12 up), by designation.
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

/// A bolt's diameter by its exact designation ("M20"); anything else is `None`.
pub fn bolt(name: &str) -> Option<f64> {
    BOLTS.iter().find(|(n, _)| *n == name).map(|&(_, d)| d)
}

const EN_1993: &str = "EN 1993-1-8:2005";
const EN_1090: &str = "EN 1090-2:2018";
const TABLE_3_3: &str = "EN 1993-1-8 Table 3.3";
const NOTE_5: &str = "EN 1993-1-8 Table 3.3 note 5";
const TABLE_11: &str = "EN 1090-2 6.6.1 Table 11";

fn checked(value: f64, clause: &str, edition: &str) -> Limit {
    Limit { value, clause: clause.into(), edition: edition.into(), confidence: Confidence::Checked }
}

/// A set's resolved numbers; `None` for [`Set::None`], which checks geometry only.
pub fn snapshot(set: Set) -> Option<Snapshot> {
    match set {
        Set::None => None,
        Set::Eurocode => Some(Snapshot {
            set,
            edition: format!("{EN_1993} + {EN_1090}"),
            draft: true,
            clearance_small: checked(1.0, TABLE_11, EN_1090),
            clearance_medium: checked(2.0, TABLE_11, EN_1090),
            clearance_large: checked(3.0, TABLE_11, EN_1090),
            edge_min: checked(1.2, TABLE_3_3, EN_1993),
            end_min: checked(1.2, "EN 1993-1-8 1.5", EN_1993),
            pitch_min: checked(2.2, TABLE_3_3, EN_1993),
            gauge_min: checked(2.4, TABLE_3_3, EN_1993),
            pitch_max_factor: checked(14.0, TABLE_3_3, EN_1993),
            pitch_max_cap: checked(200.0, TABLE_3_3, EN_1993),
            edge_max_factor: checked(4.0, TABLE_3_3, EN_1993),
            edge_max_add: checked(40.0, TABLE_3_3, EN_1993),
            stagger_gauge: checked(1.2, NOTE_5, EN_1993),
            stagger_pair: checked(2.4, NOTE_5, EN_1993),
            punch: checked(1.0, "EN 1090-2 6.6.3", EN_1090),
            setscrew_engagement: Some(checked(1.11, "EN 1993-1-8:2024 5.9.3 Table 5.10", "EN 1993-1-8:2024")),
            company: None,
        }),
    }
}

/// A fillet's throat over its leg: a = 0.7 z.
pub const THROAT: f64 = 0.7;

/// A built-in set's weld limits (Appendix A, "Fillet weld size" and "Weld preparation"). They
/// aren't in the [`Snapshot`]: a plate saved before welds has none to read.
#[derive(Clone, Debug, PartialEq)]
pub struct WeldLimits {
    /// A fillet's throat a ≥ value, mm.
    pub throat_min: Limit,
    /// A fillet run's length ≥ max(`length_min`, `length_factor` × a), mm.
    pub length_min: Limit,
    pub length_factor: Limit,
    /// A single bevel's angle β from the plate's normal (radians), least and most.
    pub bevel_angle: [Limit; 2],
    /// Its land (root face), mm, least and most.
    pub bevel_land: [Limit; 2],
    /// The plate thicknesses it covers, mm, least and most.
    pub bevel_thickness: [Limit; 2],
}

/// The weld limits of `set`; `None` for [`Set::None`], which checks geometry only.
pub fn weld_limits(set: Set) -> Option<WeldLimits> {
    const ISO_9692: &str = "ISO 9692-1:2013";
    const REF_1_9_1: &str = "ISO 9692-1 ref 1.9.1";
    match set {
        Set::None => None,
        Set::Eurocode => Some(WeldLimits {
            throat_min: checked(3.0, "EN 1993-1-8 4.5.2", EN_1993),
            length_min: checked(30.0, "EN 1993-1-8 4.5.1", EN_1993),
            length_factor: checked(6.0, "EN 1993-1-8 4.5.1", EN_1993),
            bevel_angle: [checked(35f64.to_radians(), REF_1_9_1, ISO_9692), checked(60f64.to_radians(), REF_1_9_1, ISO_9692)],
            bevel_land: [checked(1.0, REF_1_9_1, ISO_9692), checked(2.0, REF_1_9_1, ISO_9692)],
            bevel_thickness: [checked(3.0, REF_1_9_1, ISO_9692), checked(10.0, REF_1_9_1, ISO_9692)],
        }),
    }
}

impl WeldLimits {
    /// The least fillet leg, a ≥ `throat_min` over [`THROAT`], rounded up to 0.01 mm so a leg set
    /// to it never falls under it.
    pub fn leg_min(&self) -> f64 {
        // The tolerance keeps a quotient that is a whole 0.01 mm up to rounding from going up a step.
        (self.throat_min.value / THROAT * 100.0 - 1e-9).ceil() / 100.0
    }

    /// The least length of a fillet run of leg `leg`.
    pub fn run_min(&self, leg: f64) -> f64 {
        self.length_min.value.max(self.length_factor.value * THROAT * leg)
    }
}

impl Snapshot {
    /// The normal round hole's clearance for bolt diameter `d`.
    pub fn clearance(&self, d: f64) -> &Limit {
        if d <= 14.0 {
            &self.clearance_small
        } else if d <= 24.0 {
            &self.clearance_medium
        } else {
            &self.clearance_large
        }
    }

    /// The normal round hole d₀ for bolt diameter `d`.
    pub fn hole(&self, d: f64) -> f64 {
        d + self.clearance(d).value
    }

    /// The company set's edge factor, 1 without one.
    pub fn edge_factor(&self) -> f64 {
        self.company.as_ref().map_or(1.0, |c| c.edge_factor)
    }

    /// The company set's pitch factor, 1 without one.
    pub fn pitch_factor(&self) -> f64 {
        self.company.as_ref().map_or(1.0, |c| c.pitch_factor)
    }

    /// Least edge distance (e₁, e₂).
    pub fn edge_min(&self, d0: f64) -> f64 {
        self.edge_min.value * self.edge_factor() * d0
    }

    /// Least distance from a hole to a member's end.
    pub fn end_min(&self, d0: f64) -> f64 {
        self.end_min.value * self.edge_factor() * d0
    }

    /// Least pitch along a line (p₁).
    pub fn pitch_min(&self, d0: f64) -> f64 {
        self.pitch_min.value * self.pitch_factor() * d0
    }

    /// Least gauge between lines: p₂ for opposite holes, the note 5 gauge for staggered ones.
    pub fn gauge_min(&self, d0: f64, staggered: bool) -> f64 {
        let l = if staggered { &self.stagger_gauge } else { &self.gauge_min };
        l.value * self.pitch_factor() * d0
    }

    /// Least distance between any two holes of staggered lines.
    pub fn stagger_pair_min(&self, d0: f64) -> f64 {
        self.stagger_pair.value * self.pitch_factor() * d0
    }

    /// Least pitch along a line: p₁, and for staggered lines also note 5's pair spacing, which
    /// holds two holes of one line as well as a diagonal pair.
    pub fn line_pitch_min(&self, d0: f64, staggered: bool) -> f64 {
        let p = self.pitch_min(d0);
        if staggered { p.max(self.stagger_pair_min(d0)) } else { p }
    }

    /// Least gauge of staggered lines at `pitch` that also keeps every pair of holes apart (note 5):
    /// the note 5 gauge, or the gauge whose pairs half a pitch along are the least pair spacing,
    /// rounded up to 0.1 mm so a stored value never falls under it.
    pub fn stagger_gauge_min(&self, d0: f64, pitch: f64) -> f64 {
        let pair = self.stagger_pair_min(d0);
        let gauge = self.gauge_min(d0, true).max(solidcraft_feature_frames::frames_route::joint_plate_stagger_gauge(pair, pitch));
        // The tolerance keeps a value that is a whole 0.1 mm up to rounding from going up a step.
        (gauge * 10.0 - 1e-9).ceil() / 10.0
    }

    /// Greatest pitch for the thinnest part `t`.
    pub fn pitch_max(&self, t: f64) -> f64 {
        (self.pitch_max_factor.value * t).min(self.pitch_max_cap.value)
    }

    /// Greatest edge distance for the thinnest part `t`; none when the joint isn't exposed.
    pub fn edge_max(&self, t: f64, exposed: bool) -> Option<f64> {
        exposed.then_some(self.edge_max_factor.value * t + self.edge_max_add.value)
    }

    /// Whether holes of `d0` may be punched through `t`: never when the company set forbids it.
    pub fn punch_allowed(&self, t: f64, d0: f64) -> bool {
        t <= self.punch.value * d0 && self.company.as_ref().is_none_or(|c| c.punching)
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
    pub snapshot: Snapshot,
    pub mode: Mode,
    /// For display: a rebuild never re-applies it.
    pub preset: Preset,
    /// The bolt's designation, one of [`BOLTS`].
    pub bolt: String,
    pub bolt_grade: BoltGrade,
    pub exc: Exc,
    pub edge_grade: EdgeGrade,
    pub holes: HoleMaking,
    /// Exposed to the weather: the greatest edge distance applies.
    pub exposed: bool,
    /// The members' steel; a plate saved before steel grades means S355.
    #[serde(default)]
    pub steel: SteelGrade,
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

/// The spacings a preset gives bolt diameter `d`; `None` for [`Preset::Custom`]. Typical is the
/// minimum × 1.25, rounded up to a whole 5 mm. A staggered gauge is the least for the preset's
/// own pitch ([`Snapshot::stagger_gauge_min`]).
pub fn preset(s: &Snapshot, d: f64, preset: Preset, staggered: bool) -> Option<Spacing> {
    let d0 = s.hole(d);
    let gauge = |pitch: f64| if staggered { s.stagger_gauge_min(d0, pitch) } else { s.gauge_min(d0, false) };
    // The tolerance keeps a product that is a whole 5 mm up to rounding from going up a step.
    let typical = |v: f64| ((v * 1.25 / 5.0) - 1e-9).ceil() * 5.0;
    let (edge, pitch, end) = (s.edge_min(d0), s.line_pitch_min(d0, staggered), s.end_min(d0));
    match preset {
        Preset::Minimum => Some(Spacing { edge, pitch, gauge: gauge(pitch), end }),
        Preset::Typical => {
            let pitch = typical(pitch);
            Some(Spacing { edge: typical(edge), pitch, gauge: typical(gauge(pitch)), end: typical(end) })
        }
        Preset::Custom => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    fn eurocode() -> Snapshot {
        snapshot(Set::Eurocode).expect("the Eurocode set has a snapshot")
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    /// Clearance holes step +1, +2, +3 mm by bolt range (EN 1090-2 Table 11).
    #[test]
    fn eurocode_clearances_follow_en_1090_2_table_11() {
        let s = eurocode();
        for (d, d0) in [(12.0, 13.0), (14.0, 15.0), (16.0, 18.0), (24.0, 26.0), (27.0, 30.0), (36.0, 39.0)] {
            assert!(close(s.hole(d), d0), "M{d}: {}", s.hole(d));
        }
        assert!(snapshot(Set::None).is_none());
    }

    /// Every d₀-based minimum at M20 (d₀ 22) and M12 (d₀ 13).
    #[test]
    fn eurocode_limits_at_two_sizes() {
        let s = eurocode();
        for (d0, edge, pitch, opposite, staggered, pair) in [(22.0, 26.4, 48.4, 52.8, 26.4, 52.8), (13.0, 15.6, 28.6, 31.2, 15.6, 31.2)] {
            assert!(close(s.edge_min(d0), edge));
            assert!(close(s.end_min(d0), edge));
            assert!(close(s.pitch_min(d0), pitch));
            assert!(close(s.gauge_min(d0, false), opposite));
            assert!(close(s.gauge_min(d0, true), staggered));
            assert!(close(s.stagger_pair_min(d0), pair));
        }
    }

    /// Max pitch min(14t, 200) and max edge 4t + 40 (exposed only).
    #[test]
    fn max_pitch_and_edge_follow_the_thinner_part() {
        let s = eurocode();
        assert!(close(s.pitch_max(8.0), 112.0));
        assert_eq!(s.edge_max(8.0, true), Some(72.0));
        assert_eq!(s.edge_max(8.0, false), None);
        assert!(close(s.pitch_max(20.0), 200.0));
        assert_eq!(s.edge_max(20.0, true), Some(120.0));
    }

    /// Punching only when t ≤ d₀: the nominal thickness no greater than the nominal hole
    /// diameter (EN 1090-2 6.6.3).
    #[test]
    fn punching_needs_t_at_most_d0() {
        let s = eurocode();
        assert!(s.punch_allowed(22.0, 22.0));
        assert!(!s.punch_allowed(23.0, 22.0));
    }

    /// Minimum is the limits; Typical is 1.25 × them up to a whole 5 mm; Custom has none.
    #[test]
    fn presets_minimum_and_typical() {
        let s = eurocode();
        let min = preset(&s, 20.0, Preset::Minimum, false).expect("minimum");
        for (got, want) in [(min.edge, 26.4), (min.pitch, 48.4), (min.gauge, 52.8), (min.end, 26.4)] {
            assert!(close(got, want), "{min:?}");
        }
        assert_eq!(preset(&s, 20.0, Preset::Typical, false), Some(Spacing { edge: 35.0, pitch: 65.0, gauge: 70.0, end: 35.0 }));
        // Staggered (note 5): every pair is 2.4 d₀ = 52.8 apart, two holes of one line too, so the
        // pitch is at least 52.8 (Typical 66 → 70); the gauge keeps the diagonal pairs at 52.8 at
        // the preset's pitch: √(52.8² − 26.4²) = 45.73 → 45.8 at pitch 52.8; √(52.8² − 35²) = 39.53
        // → 39.6 at pitch 70, × 1.25 = 49.5 → 50.
        let min = preset(&s, 20.0, Preset::Minimum, true).expect("minimum");
        for (got, want) in [(min.edge, 26.4), (min.pitch, 52.8), (min.gauge, 45.8), (min.end, 26.4)] {
            assert!(close(got, want), "{min:?}");
        }
        assert!(min.gauge.det_hypot(min.pitch / 2.0) >= s.stagger_pair_min(22.0), "{min:?}");
        assert!(min.pitch >= s.stagger_pair_min(22.0), "{min:?}");
        assert_eq!(preset(&s, 20.0, Preset::Typical, true), Some(Spacing { edge: 35.0, pitch: 70.0, gauge: 50.0, end: 35.0 }));
        // A wide pitch leaves note 5's 1.2 d₀ gauge: 26.4 at pitch 200.
        assert!(close(s.stagger_gauge_min(22.0, 200.0), 26.4));
        assert_eq!(preset(&s, 20.0, Preset::Custom, false), None);
    }

    /// Every Eurocode limit names its clause and edition and is ✓; the set is a draft.
    #[test]
    fn every_eurocode_limit_carries_clause_edition_and_a_tick() {
        // Destructured in full so a new limit can't skip this test.
        let Snapshot {
            set,
            edition,
            draft,
            clearance_small,
            clearance_medium,
            clearance_large,
            edge_min,
            end_min,
            pitch_min,
            gauge_min,
            pitch_max_factor,
            pitch_max_cap,
            edge_max_factor,
            edge_max_add,
            stagger_gauge,
            stagger_pair,
            punch,
            setscrew_engagement,
            company,
        } = eurocode();
        assert_eq!(set, Set::Eurocode);
        assert_eq!(company, None);
        assert_eq!(edition, "EN 1993-1-8:2005 + EN 1090-2:2018");
        assert!(draft);
        let engagement = setscrew_engagement.expect("the Table 5.10 limit");
        assert_eq!((engagement.value, engagement.edition.as_str()), (1.11, "EN 1993-1-8:2024"));
        for l in [
            engagement,
            clearance_small,
            clearance_medium,
            clearance_large,
            edge_min,
            end_min,
            pitch_min,
            gauge_min,
            pitch_max_factor,
            pitch_max_cap,
            edge_max_factor,
            edge_max_add,
            stagger_gauge,
            stagger_pair,
            punch,
        ] {
            assert!(!l.clause.is_empty() && !l.edition.is_empty(), "{l:?}");
            assert_eq!(l.confidence, Confidence::Checked, "{l:?}");
        }
    }

    /// Appendix A's weld limits: a ≥ 3 (4.5.2), so z ≥ 4.29; runs ≥ max(30, 6a) (4.5.1); single
    /// bevel β 35–60°, land 1–2, t 3–10 (ISO 9692-1:2013 ref 1.9.1); all ✓. None has none.
    #[test]
    fn weld_limits_follow_appendix_a() {
        assert_eq!(weld_limits(Set::None), None);
        let w = weld_limits(Set::Eurocode).expect("the Eurocode set has weld limits");
        assert!(close(w.leg_min(), 4.29) && THROAT * w.leg_min() >= 3.0, "{}", w.leg_min());
        assert!(close(w.run_min(6.0), 30.0) && close(w.run_min(10.0), 42.0));
        assert_eq!((w.throat_min.value, w.throat_min.clause.as_str()), (3.0, "EN 1993-1-8 4.5.2"));
        let WeldLimits { throat_min, length_min, length_factor, bevel_angle: [a0, a1], bevel_land: [l0, l1], bevel_thickness: [t0, t1] } = w;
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

    /// Bolts are known by exact designation only, and are ISO coarse sizes.
    #[test]
    fn bolts_are_named_exactly() {
        assert_eq!(bolt("M20"), Some(20.0));
        for name in ["m20", "M20 ", "M33", "M999", ""] {
            assert_eq!(bolt(name), None, "{name:?}");
        }
        for &(name, d) in BOLTS {
            let t = crate::tapped_thread(name).unwrap();
            assert_eq!(t.series, crate::thread_forms::ThreadItem::IsoMetricCoarse, "{name}");
            assert_eq!(t.major_diameter, d, "{name}");
        }
    }

    /// The stored names are stable: lower-case enums, "4.6"-style bolt grades, and a snapshot
    /// that round-trips and refuses unknown keys.
    #[test]
    fn joint_rules_serde_names() -> serde_json::Result<()> {
        let names = serde_json::to_string(&(
            Set::Eurocode,
            Mode::Warn,
            Preset::Typical,
            Exc::Exc2,
            EdgeGrade::P3,
            HoleMaking::Punched,
            [BoltGrade::G4_6, BoltGrade::G5_6, BoltGrade::G8_8, BoltGrade::G10_9],
            Confidence::Unconfirmed,
            [SteelGrade::S235, SteelGrade::S275, SteelGrade::S355, SteelGrade::S420, SteelGrade::S460],
        ))?;
        assert_eq!(
            names,
            r#"["eurocode","warn","typical","exc2","p3","punched",["4.6","5.6","8.8","10.9"],"unconfirmed",["s235","s275","s355","s420","s460"]]"#
        );
        // A snapshot made before setscrews reads with no engagement limit.
        let mut old = serde_json::to_value(eurocode())?;
        if let Some(o) = old.as_object_mut() {
            o.remove("setscrew_engagement");
        }
        assert_eq!(serde_json::from_value::<Snapshot>(old)?.setscrew_engagement, None);
        let s = eurocode();
        let json = serde_json::to_value(&s)?;
        // No company set: no key, so a stage 4a snapshot reads and writes the same.
        assert!(json.get("company").is_none(), "{json}");
        assert_eq!(serde_json::from_value::<Snapshot>(json.clone())?, s);
        let mut extra = json;
        if let Some(o) = extra.as_object_mut() {
            o.insert("bogus".into(), 1.into());
        }
        assert!(serde_json::from_value::<Snapshot>(extra).is_err());
        Ok(())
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

    /// Edge 1.1 and pitch 1.25 on M20 (d₀ 22): e 1.2 × 1.1 × 22 = 29.04, end 29.04, p₁ 2.2 × 1.25 ×
    /// 22 = 60.5, p₂ and the staggered pair 2.4 × 1.25 × 22 = 66; the greatest pitch and edge stay.
    #[test]
    fn company_factors_scale_the_minimums() {
        let s = resolve(&Company { edge_factor: 1.1, pitch_factor: 1.25, ..acme() }).expect("resolves");
        let d0 = s.hole(20.0);
        assert!(close(d0, 22.0));
        for (got, want) in [
            (s.edge_min(d0), 29.04),
            (s.end_min(d0), 29.04),
            (s.pitch_min(d0), 60.5),
            (s.gauge_min(d0, false), 66.0),
            (s.gauge_min(d0, true), 33.0),
            (s.stagger_pair_min(d0), 66.0),
            (s.pitch_max(8.0), 112.0),
        ] {
            assert!(close(got, want), "{got} != {want}");
        }
        assert_eq!(s.edge_max(8.0, true), Some(72.0));
        // The staggered gauge follows the scaled pair: √(66² − 30.25²) = 58.66 → 58.7 at p 60.5.
        assert!(close(s.stagger_gauge_min(d0, 60.5), 58.7));
        let min = preset(&s, 20.0, Preset::Minimum, false).expect("minimum");
        assert!(close(min.edge, 29.04) && close(min.pitch, 60.5) && close(min.gauge, 66.0) && close(min.end, 29.04), "{min:?}");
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
