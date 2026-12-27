//! Named standard steel sections (`RSC 203x89`, `IPE 200`, `SHS 100x100x5`…): the sizes a member
//! can be made of by name. Each is a built-in [`Profile`] with the standard's published
//! dimensions, in millimetres and degrees, so picking a size never means typing them.
//!
//! The dimensions are facts from openly published tables, with the source of each family in
//! [`Family::source`]; no other CAD product's library is used. Each entry also keeps the table's
//! area, which the tests hold the built section to (within the table's three significant figures).
//!
//! - RSC: taper flange channels of BS 4-1:1993 (withdrawn, still met in older designs). The inner
//!   faces of the flanges slope at 5°, and the flange thickness is the one at the middle of the
//!   flange's inside length, between the web and the toe.
//! - PFC: parallel flange channels of BS 4-1:2005.
//! - RSA: equal angles of BS EN 10056-1 (and five sizes the table adds to that range).
//! - UA: unequal angles of BS EN 10056-1 (and four sizes the table adds to that range), named
//!   long leg by short leg by thickness (`UA 100x50x8`): the long leg is the profile's height.
//! - SHS, RHS and CHS: hot-finished hollow sections of BS EN 10210-2. Square and rectangular ones
//!   have corner radii of 1.5 × the wall outside and 1.0 × the wall inside, as that standard
//!   gives them for working out section properties.
//! - IPE, HEA, HEB and HEM: parallel flange I and H sections of EN 10365, named by their
//!   designation, not their depth (an `HEA 200` is 190 mm deep). EN 10365 writes the H sections
//!   `HE 200 A`, which names `HEA 200` too.
//! - UPE: parallel flange channels of EN 10365.
//! - UPN: taper flange channels of EN 10365. The inner faces of the flanges slope at 8 % up to
//!   UPN 300 and at 5 % above. The tables give the 8 % sizes' flange thickness half the flange
//!   width from the back of the web, and the 5 % sizes' at the middle of the flange's inside
//!   length: the sizes hold the first converted to the second, which is a channel's own.

use super::Profile;

#[cfg(test)]
#[path = "frame_sizes_tests.rs"]
mod tests;

/// A family of standard sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Rsc,
    Pfc,
    Rsa,
    Ua,
    Shs,
    Rhs,
    Chs,
    Ipe,
    Hea,
    Heb,
    Hem,
    Upe,
    Upn,
}

impl Family {
    pub const ALL: [Family; 13] = [
        Family::Rsc,
        Family::Pfc,
        Family::Rsa,
        Family::Ua,
        Family::Shs,
        Family::Rhs,
        Family::Chs,
        Family::Ipe,
        Family::Hea,
        Family::Heb,
        Family::Hem,
        Family::Upe,
        Family::Upn,
    ];

    /// The letters a size's name starts with.
    pub fn prefix(self) -> &'static str {
        match self {
            Family::Rsc => "RSC",
            Family::Pfc => "PFC",
            Family::Rsa => "RSA",
            Family::Ua => "UA",
            Family::Shs => "SHS",
            Family::Rhs => "RHS",
            Family::Chs => "CHS",
            Family::Ipe => "IPE",
            Family::Hea => "HEA",
            Family::Heb => "HEB",
            Family::Hem => "HEM",
            Family::Upe => "UPE",
            Family::Upn => "UPN",
        }
    }

    /// Every family's letters, as a message lists them: `RSC, PFC, … or UPN`.
    pub fn listed() -> String {
        let all: Vec<&str> = Family::ALL.iter().map(|f| f.prefix()).collect();
        match all.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
            _ => all.concat(),
        }
    }

    /// The standard the family's sizes come from.
    pub fn standard(self) -> &'static str {
        match self {
            Family::Rsc => "BS 4-1:1993 (withdrawn), taper flange channels",
            Family::Pfc => "BS 4-1:2005, parallel flange channels",
            Family::Rsa => "BS EN 10056-1, equal angles",
            Family::Ua => "BS EN 10056-1, unequal angles",
            Family::Shs => "BS EN 10210-2, hot-finished square hollow sections",
            Family::Rhs => "BS EN 10210-2, hot-finished rectangular hollow sections",
            Family::Chs => "BS EN 10210-2, hot-finished circular hollow sections",
            Family::Ipe => "EN 10365:2017, IPE parallel flange I sections",
            Family::Hea => "EN 10365:2017, HE A wide flange H sections",
            Family::Heb => "EN 10365:2017, HE B wide flange H sections",
            Family::Hem => "EN 10365:2017, HE M wide flange H sections",
            Family::Upe => "EN 10365:2017, UPE parallel flange channels",
            Family::Upn => "EN 10365:2017, UPN taper flange channels",
        }
    }

    /// Where the family's dimensions were read: the British tables on 2026-11-12, the European
    /// ones and the unequal angles on 2026-12-27.
    pub fn source(self) -> &'static str {
        match self {
            Family::Rsc => {
                "BS 4:1993 taper flange channel table (dimensions, radii, 5° flange taper, area): roymech.org/Useful_Tables/Sections/chanA_dimprop"
            }
            Family::Pfc => {
                "Steel for Life Blue Book, parallel flange channels: steelforlifebluebook.co.uk/pfc/ec3-ukna/section-properties-dimensions-properties"
            }
            Family::Rsa => {
                "Steel for Life Blue Book, equal angles: steelforlifebluebook.co.uk/l-equal/ec3-ukna/section-properties-dimensions-properties"
            }
            Family::Ua => {
                "Steel for Life Blue Book, unequal angles: steelforlifebluebook.co.uk/l-unequal/ec3-ukna/section-properties-dimensions-properties"
            }
            Family::Shs => {
                "Steel for Life Blue Book, hot-finished SHS: steelforlifebluebook.co.uk/hfshs/ec3-ukna/section-properties-dimensions-properties"
            }
            Family::Rhs => {
                "Steel for Life Blue Book, hot-finished RHS: steelforlifebluebook.co.uk/hfrhs/ec3-ukna/section-properties-dimensions-properties"
            }
            Family::Chs => {
                "Steel for Life Blue Book, hot-finished CHS: steelforlifebluebook.co.uk/hfchs/ec3-ukna/section-properties-dimensions-properties"
            }
            Family::Ipe => "STAD technical data, IPE (dimensions, root radius, area): stad.fr/en/sections-products-ranges-ipe",
            Family::Hea | Family::Heb | Family::Hem => {
                "STAD technical data, HE A, HE B and HE M (dimensions, root radius, area): stad.fr/en/sections-products-ranges-he"
            }
            Family::Upe => "STAD technical data, UPE (dimensions, root radius, area): stad.fr/en/sections-products-ranges-upe",
            Family::Upn => {
                "ArcelorMittal Orange Book, taper flange channels UPN (dimensions, root and toe radii, area): orangebook.arcelormittal.com/node/265"
            }
        }
    }

    /// The family a name's letters mean: its own prefix, or a name other tables use for it
    /// (`EA` and `L` for equal angles; [`find`] takes `RSA` and `L` with unequal legs as UA).
    fn from_prefix(p: &str) -> Option<Family> {
        match p {
            "RSC" => Some(Family::Rsc),
            "PFC" => Some(Family::Pfc),
            "RSA" | "EA" | "L" => Some(Family::Rsa),
            "UA" => Some(Family::Ua),
            "SHS" => Some(Family::Shs),
            "RHS" => Some(Family::Rhs),
            "CHS" => Some(Family::Chs),
            "IPE" => Some(Family::Ipe),
            "HEA" => Some(Family::Hea),
            "HEB" => Some(Family::Heb),
            "HEM" => Some(Family::Hem),
            "UPE" => Some(Family::Upe),
            "UPN" => Some(Family::Upn),
            _ => None,
        }
    }
}

/// One standard size.
#[derive(Clone, Debug, PartialEq)]
pub struct StandardSize {
    pub family: Family,
    /// Its name, such as `RSC 203x89` or `SHS 100x100x6.3`.
    pub name: String,
    /// Its section, every dimension given.
    pub profile: Profile,
    /// The area the table gives, mm².
    pub area: f64,
    /// Not in the standard's own range: a size the table adds to it.
    pub additional: bool,
    /// The numbers its name is matched by; a channel's mass per metre may follow them.
    numbers: Vec<f64>,
    mass: Option<f64>,
}

/// Numbers for a size's name, as the table prints them (no trailing `.0`), joined by `x`.
fn joined(v: &[f64]) -> String {
    v.iter().map(|x| super::short(*x)).collect::<Vec<_>>().join("x")
}

fn size(family: Family, numbers: Vec<f64>, mass: Option<f64>, profile: Profile, area_cm2: f64, additional: bool) -> StandardSize {
    let mut shown = numbers.clone();
    // A PFC is named with its mass, as BS 4-1:2005 names it (`PFC 200x90x30`).
    if family == Family::Pfc
        && let Some(m) = mass
    {
        shown.push(m);
    }
    StandardSize { family, name: format!("{} {}", family.prefix(), joined(&shown)), profile, area: area_cm2 * 100.0, additional, numbers, mass }
}

/// Every standard size, family by family in [`Family::ALL`]'s order, each family as its table
/// lists it.
pub fn standard_sizes() -> Vec<StandardSize> {
    let mut out = Vec::new();
    for &(name, mass, d, b, tw, tf, r1, r2, a) in RSC {
        let numbers = name.split('x').filter_map(|v| v.parse().ok()).collect();
        let profile = Profile::Channel {
            height: d,
            width: b,
            web: tw,
            flange: tf,
            root_radius: Some(r1),
            toe_radius: Some(r2),
            flange_slope: Some(RSC_FLANGE_SLOPE),
        };
        out.push(size(Family::Rsc, numbers, mass.parse().ok(), profile, a, false));
    }
    for &(name, h, b, tw, tf, r, a) in PFC {
        let mut numbers: Vec<f64> = name.split('x').filter_map(|v| v.parse().ok()).collect();
        let mass = numbers.pop();
        let profile =
            Profile::Channel { height: h, width: b, web: tw, flange: tf, root_radius: Some(r), toe_radius: Some(0.0), flange_slope: Some(0.0) };
        out.push(size(Family::Pfc, numbers, mass, profile, a, false));
    }
    for &(leg, t, r1, r2, a, in_range) in RSA {
        let profile = Profile::Angle { width: leg, height: leg, thickness: t, root_radius: Some(r1), toe_radius: Some(r2) };
        out.push(size(Family::Rsa, vec![leg, leg, t], None, profile, a, !in_range));
    }
    for &(h, b, t, r1, r2, a, in_range) in UA {
        // Named long leg by short leg (`UA 100x50x8`), as the table is: the long leg is the profile's height.
        let profile = Profile::Angle { width: b, height: h, thickness: t, root_radius: Some(r1), toe_radius: Some(r2) };
        out.push(size(Family::Ua, vec![h, b, t], None, profile, a, !in_range));
    }
    for (family, table) in [(Family::Shs, SHS), (Family::Rhs, RHS)] {
        for &(h, b, t, a) in table {
            // Named depth by width (`RHS 200x100`), as the tables are: the depth is the profile's height.
            let profile = Profile::RectTube { width: b, height: h, wall: t, outer_radius: Some(1.5 * t), inner_radius: Some(t) };
            out.push(size(family, vec![h, b, t], None, profile, a, false));
        }
    }
    for &(d, t, a) in CHS {
        out.push(size(Family::Chs, vec![d, t], None, Profile::RoundTube { diameter: d, wall: t }, a, false));
    }
    // Named by their designation alone (`IPE 200`, `HEA 200`), as EN 10365 names them.
    for (family, table) in [(Family::Ipe, IPE), (Family::Hea, HEA), (Family::Heb, HEB), (Family::Hem, HEM)] {
        for &(n, h, b, tw, tf, r, a) in table {
            let profile = Profile::IBeam { height: h, width: b, web: tw, flange: tf, root_radius: Some(r) };
            out.push(size(family, vec![n], None, profile, a, false));
        }
    }
    for &(n, h, b, tw, tf, r, a) in UPE {
        let profile =
            Profile::Channel { height: h, width: b, web: tw, flange: tf, root_radius: Some(r), toe_radius: Some(0.0), flange_slope: Some(0.0) };
        out.push(size(Family::Upe, vec![n], None, profile, a, false));
    }
    for &(n, h, b, tw, tf, r1, r2, a) in UPN {
        let (slope, flange) = upn_flange(n, tw, tf);
        let profile =
            Profile::Channel { height: h, width: b, web: tw, flange, root_radius: Some(r1), toe_radius: Some(r2), flange_slope: Some(slope) };
        out.push(size(Family::Upn, vec![n], None, profile, a, false));
    }
    out
}

/// A UPN's flange slope (degrees) and its channel's `flange`, from its designation `n` and its
/// table's web `tw` and flange `tf`. EN 10365 slopes the flanges at 8 % up to UPN 300 and at 5 %
/// above. The 8 % sizes' tables give the flange thickness half the flange width from the back of
/// the web; a channel's `flange` is the thickness at the middle of the flange's inside length,
/// `tw / 2` further from the web, where the slope has thinned it by 8 % of that. The 5 % sizes'
/// tables give the thickness there already. Only that reading gives the published areas: the
/// other way round, UPN 200 is 1.4 % heavy and UPN 320 0.8 % light.
fn upn_flange(n: f64, tw: f64, tf: f64) -> (f64, f64) {
    if n <= 300.0 { (UPN_FLANGE_SLOPE, tf - 0.08 * tw / 2.0) } else { (UPN_DEEP_FLANGE_SLOPE, tf) }
}

/// The longest size name looked up, in bytes.
const MAX_NAME: usize = 64;

/// A name's family letters and its numbers: `rsc 203 × 89`, `RSC203x89` and `RSC 203x89x30` all
/// read as RSC with 203 and 89 (and 30). An H section's series may follow its number, as EN 10365
/// writes it: `HE 200 A` reads as HEA with 200.
fn parse(name: &str) -> Option<(String, Vec<f64>)> {
    if name.len() > MAX_NAME {
        return None;
    }
    let t: String = name.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase().replace(['×', '*'], "X");
    let split = t.find(|c: char| c.is_ascii_digit())?;
    let (prefix, rest) = t.split_at(split);
    let (prefix, rest) = match ['A', 'B', 'M'].into_iter().find_map(|s| rest.strip_suffix(s).map(|number| (s, number))) {
        Some((series, number)) if prefix == "HE" => (format!("HE{series}"), number),
        _ => (prefix.to_string(), rest),
    };
    let numbers = rest.split('X').map(|v| v.parse::<f64>().ok().filter(|x| x.is_finite())).collect::<Option<Vec<_>>>()?;
    Some((prefix, numbers))
}

fn same(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9)
}

impl StandardSize {
    /// Whether this is the size `numbers` names: its numbers, or a channel's numbers followed by
    /// its mass per metre.
    fn named_by(&self, numbers: &[f64]) -> bool {
        same(&self.numbers, numbers)
            || self.mass.is_some_and(|m| numbers.split_last().is_some_and(|(last, first)| (last - m).abs() <= 1e-9 && same(&self.numbers, first)))
    }
}

/// The standard size `name` names, whatever its spacing, case or `×`: `RSC 203x89`,
/// `rsc203x89`, `PFC 200x90` or `PFC 200x90x30`, `EA 50x50x5` for `RSA 50x50x5`, `HE 200 A` for
/// `HEA 200`. A square section named as an RHS is found as the SHS it is (`RHS 100x100x5`), an
/// angle named as an RSA or an L with unequal legs as the UA it is (`L 100x50x8`), and an equal
/// angle may be named by one leg and its thickness (`L 60x6` for `RSA 60x60x6`).
pub fn find(name: &str) -> Option<StandardSize> {
    let (prefix, mut numbers) = parse(name)?;
    let mut family = Family::from_prefix(&prefix)?;
    if family == Family::Rhs && numbers.len() == 3 && numbers.first() == numbers.get(1) {
        family = Family::Shs;
    }
    if family == Family::Rsa && prefix != "EA" && numbers.len() == 3 && numbers.first() != numbers.get(1) {
        family = Family::Ua;
    }
    if family == Family::Rsa
        && numbers.len() == 2
        && let Some(&leg) = numbers.first()
    {
        numbers.insert(0, leg);
    }
    standard_sizes().into_iter().find(|s| s.family == family && s.named_by(&numbers))
}

/// The flange slope of a BS 4-1 taper flange channel, degrees.
pub const RSC_FLANGE_SLOPE: f64 = 5.0;
/// The flange slope of a UPN up to UPN 300, degrees: 8 % (its tangent is 0.08).
pub const UPN_FLANGE_SLOPE: f64 = 4.573_921_259_900_861;
/// The flange slope of a UPN deeper than UPN 300, degrees: 5 % (its tangent is 0.05).
pub const UPN_DEEP_FLANGE_SLOPE: f64 = 2.862_405_226_111_748;

/// BS 4-1:1993 taper flange channels: (depth × width, mass kg/m, D, B, web, flange, root radius, toe radius, area cm²).
const RSC: &[(&str, &str, f64, f64, f64, f64, f64, f64, f64)] = &[
    ("432x102", "65", 431.8, 101.6, 12.2, 16.8, 15.2, 4.8, 83.4),
    ("381x102", "55", 381.0, 101.6, 10.4, 16.3, 15.2, 4.8, 70.1),
    ("305x102", "46", 304.8, 101.6, 10.2, 14.8, 15.2, 4.8, 58.9),
    ("305x89", "42", 304.8, 88.9, 10.2, 13.7, 13.7, 3.2, 53.3),
    ("254x89", "36", 254.0, 88.9, 9.1, 13.6, 13.7, 3.2, 45.4),
    ("254x76", "28", 254.0, 76.2, 8.1, 10.9, 12.2, 3.2, 35.9),
    ("229x89", "33", 228.6, 88.9, 8.6, 13.3, 13.7, 3.2, 41.6),
    ("229x76", "26", 228.6, 76.2, 7.6, 11.2, 12.2, 3.2, 33.2),
    ("203x89", "30", 203.2, 88.9, 8.1, 12.9, 13.7, 3.2, 37.9),
    ("203x76", "24", 203.2, 76.2, 7.1, 11.2, 12.2, 3.2, 30.4),
    ("178x89", "27", 177.8, 88.9, 7.6, 12.3, 13.7, 3.2, 34.1),
    ("178x76", "21", 177.8, 76.2, 6.6, 10.3, 12.2, 3.2, 26.6),
    ("152x89", "24", 152.4, 88.9, 7.1, 11.6, 13.7, 3.2, 30.4),
    ("152x76", "18", 152.4, 76.2, 6.4, 9.0, 12.2, 2.4, 22.8),
    ("127x64", "15", 127.0, 63.5, 6.4, 9.2, 10.7, 2.4, 19.0),
    ("102x51", "10", 101.6, 50.8, 6.1, 7.6, 9.1, 2.4, 13.3),
    ("76x38", "7", 76.2, 38.1, 5.1, 6.8, 7.6, 2.4, 8.56),
];
/// BS 4-1:2005 parallel flange channels: (designation, h, b, web, flange, root radius, area cm²).
const PFC: &[(&str, f64, f64, f64, f64, f64, f64)] = &[
    ("430x100x64", 430.0, 100.0, 11.0, 19.0, 15.0, 82.1),
    ("380x100x54", 380.0, 100.0, 9.5, 17.5, 15.0, 68.7),
    ("300x100x46", 300.0, 100.0, 9.0, 16.5, 15.0, 58.0),
    ("300x90x41", 300.0, 90.0, 9.0, 15.5, 12.0, 52.7),
    ("260x90x35", 260.0, 90.0, 8.0, 14.0, 12.0, 44.4),
    ("260x75x28", 260.0, 75.0, 7.0, 12.0, 12.0, 35.1),
    ("230x90x32", 230.0, 90.0, 7.5, 14.0, 12.0, 41.0),
    ("230x75x26", 230.0, 75.0, 6.5, 12.5, 12.0, 32.7),
    ("200x90x30", 200.0, 90.0, 7.0, 14.0, 12.0, 37.9),
    ("200x75x23", 200.0, 75.0, 6.0, 12.5, 12.0, 29.9),
    ("180x90x26", 180.0, 90.0, 6.5, 12.5, 12.0, 33.2),
    ("180x75x20", 180.0, 75.0, 6.0, 10.5, 12.0, 25.9),
    ("150x90x24", 150.0, 90.0, 6.5, 12.0, 12.0, 30.4),
    ("150x75x18", 150.0, 75.0, 5.5, 10.0, 12.0, 22.8),
    ("125x65x15", 125.0, 65.0, 5.5, 9.5, 12.0, 18.8),
    ("100x50x10", 100.0, 50.0, 5.0, 8.5, 9.0, 13.0),
];
/// BS EN 10056-1 equal angles: (leg, thickness, root radius, toe radius, area cm², in the BS EN 10056-1 range).
const RSA: &[(f64, f64, f64, f64, f64, bool)] = &[
    (200.0, 24.0, 18.0, 9.0, 90.6, true),
    (200.0, 20.0, 18.0, 9.0, 76.3, true),
    (200.0, 18.0, 18.0, 9.0, 69.1, true),
    (200.0, 16.0, 18.0, 9.0, 61.8, true),
    (150.0, 18.0, 16.0, 8.0, 51.2, false),
    (150.0, 15.0, 16.0, 8.0, 43.0, true),
    (150.0, 12.0, 16.0, 8.0, 34.8, true),
    (150.0, 10.0, 16.0, 8.0, 29.3, true),
    (120.0, 15.0, 13.0, 6.5, 34.0, false),
    (120.0, 12.0, 13.0, 6.5, 27.5, true),
    (120.0, 10.0, 13.0, 6.5, 23.2, true),
    (120.0, 8.0, 13.0, 6.5, 18.8, false),
    (100.0, 15.0, 12.0, 6.0, 28.0, false),
    (100.0, 12.0, 12.0, 6.0, 22.7, true),
    (100.0, 10.0, 12.0, 6.0, 19.2, true),
    (100.0, 8.0, 12.0, 6.0, 15.5, true),
    (90.0, 12.0, 11.0, 5.5, 20.3, false),
    (90.0, 10.0, 11.0, 5.5, 17.1, true),
    (90.0, 8.0, 11.0, 5.5, 13.9, true),
    (90.0, 7.0, 11.0, 5.5, 12.2, true),
    (80.0, 10.0, 10.0, 5.0, 15.1, true),
    (80.0, 8.0, 10.0, 5.0, 12.3, true),
    (75.0, 8.0, 9.0, 4.5, 11.4, true),
    (75.0, 6.0, 9.0, 4.5, 8.73, true),
    (70.0, 7.0, 9.0, 4.5, 9.4, true),
    (70.0, 6.0, 9.0, 4.5, 8.13, true),
    (65.0, 7.0, 9.0, 4.5, 8.73, true),
    (60.0, 8.0, 8.0, 4.0, 9.03, true),
    (60.0, 6.0, 8.0, 4.0, 6.91, true),
    (60.0, 5.0, 8.0, 4.0, 5.82, true),
    (50.0, 6.0, 7.0, 3.5, 5.69, true),
    (50.0, 5.0, 7.0, 3.5, 4.8, true),
    (50.0, 4.0, 7.0, 3.5, 3.89, true),
    (45.0, 4.5, 7.0, 3.5, 3.9, true),
    (40.0, 5.0, 6.0, 3.0, 3.79, true),
    (40.0, 4.0, 6.0, 3.0, 3.08, true),
    (35.0, 4.0, 5.0, 2.5, 2.67, true),
    (30.0, 4.0, 5.0, 2.5, 2.27, true),
    (30.0, 3.0, 5.0, 2.5, 1.74, true),
    (25.0, 4.0, 3.5, 1.75, 1.85, true),
    (25.0, 3.0, 3.5, 1.75, 1.42, true),
    (20.0, 3.0, 3.5, 1.75, 1.12, true),
];
/// BS EN 10056-1 unequal angles: (long leg, short leg, thickness, root radius, toe radius, area cm², in the BS EN 10056-1 range).
const UA: &[(f64, f64, f64, f64, f64, f64, bool)] = &[
    (200.0, 150.0, 18.0, 15.0, 7.5, 60.1, false),
    (200.0, 150.0, 15.0, 15.0, 7.5, 50.5, true),
    (200.0, 150.0, 12.0, 15.0, 7.5, 40.8, true),
    (200.0, 100.0, 15.0, 15.0, 7.5, 43.0, true),
    (200.0, 100.0, 12.0, 15.0, 7.5, 34.8, true),
    (200.0, 100.0, 10.0, 15.0, 7.5, 29.2, true),
    (150.0, 90.0, 15.0, 12.0, 6.0, 33.9, true),
    (150.0, 90.0, 12.0, 12.0, 6.0, 27.5, true),
    (150.0, 90.0, 10.0, 12.0, 6.0, 23.2, true),
    (150.0, 75.0, 15.0, 12.0, 6.0, 31.7, true),
    (150.0, 75.0, 12.0, 12.0, 6.0, 25.7, true),
    (150.0, 75.0, 10.0, 12.0, 6.0, 21.7, true),
    (125.0, 75.0, 12.0, 11.0, 5.5, 22.7, true),
    (125.0, 75.0, 10.0, 11.0, 5.5, 19.1, true),
    (125.0, 75.0, 8.0, 11.0, 5.5, 15.5, true),
    (100.0, 75.0, 12.0, 10.0, 5.0, 19.7, true),
    (100.0, 75.0, 10.0, 10.0, 5.0, 16.6, true),
    (100.0, 75.0, 8.0, 10.0, 5.0, 13.5, true),
    (100.0, 65.0, 10.0, 10.0, 5.0, 15.6, false),
    (100.0, 65.0, 8.0, 10.0, 5.0, 12.7, false),
    (100.0, 65.0, 7.0, 10.0, 5.0, 11.2, false),
    (100.0, 50.0, 8.0, 8.0, 4.0, 11.4, true),
    (100.0, 50.0, 6.0, 8.0, 4.0, 8.71, true),
    (80.0, 60.0, 7.0, 8.0, 4.0, 9.38, true),
    (80.0, 40.0, 8.0, 7.0, 3.5, 9.01, true),
    (80.0, 40.0, 6.0, 7.0, 3.5, 6.89, true),
    (75.0, 50.0, 8.0, 7.0, 3.5, 9.41, true),
    (75.0, 50.0, 6.0, 7.0, 3.5, 7.19, true),
    (70.0, 50.0, 6.0, 7.0, 3.5, 6.89, true),
    (65.0, 50.0, 5.0, 6.0, 3.0, 5.54, true),
    (60.0, 40.0, 6.0, 6.0, 3.0, 5.68, true),
    (60.0, 40.0, 5.0, 6.0, 3.0, 4.79, true),
    (60.0, 30.0, 5.0, 5.0, 2.5, 4.28, true),
    (50.0, 30.0, 5.0, 5.0, 2.5, 3.78, true),
    (45.0, 30.0, 4.0, 4.5, 2.25, 2.87, true),
    (40.0, 25.0, 4.0, 4.0, 2.0, 2.46, true),
    (40.0, 20.0, 4.0, 4.0, 2.0, 2.26, true),
    (30.0, 20.0, 4.0, 4.0, 2.0, 1.86, true),
    (30.0, 20.0, 3.0, 4.0, 2.0, 1.43, true),
];
/// BS EN 10210-2 hot-finished SHS: (h, b, wall, area cm²).
const SHS: &[(f64, f64, f64, f64)] = &[
    (40.0, 40.0, 3.2, 4.6),
    (40.0, 40.0, 3.6, 5.1),
    (40.0, 40.0, 4.0, 5.59),
    (40.0, 40.0, 5.0, 6.73),
    (40.0, 40.0, 6.3, 8.07),
    (50.0, 50.0, 3.2, 5.88),
    (50.0, 50.0, 3.6, 6.54),
    (50.0, 50.0, 4.0, 7.19),
    (50.0, 50.0, 5.0, 8.73),
    (50.0, 50.0, 6.3, 10.6),
    (50.0, 50.0, 8.0, 12.8),
    (60.0, 60.0, 3.2, 7.16),
    (60.0, 60.0, 3.6, 7.98),
    (60.0, 60.0, 4.0, 8.79),
    (60.0, 60.0, 5.0, 10.7),
    (60.0, 60.0, 6.3, 13.1),
    (60.0, 60.0, 8.0, 16.0),
    (70.0, 70.0, 3.2, 8.44),
    (70.0, 70.0, 3.6, 9.42),
    (70.0, 70.0, 4.0, 10.4),
    (70.0, 70.0, 5.0, 12.7),
    (70.0, 70.0, 6.3, 15.6),
    (70.0, 70.0, 8.0, 19.2),
    (70.0, 70.0, 10.0, 22.9),
    (80.0, 80.0, 3.2, 9.72),
    (80.0, 80.0, 3.6, 10.9),
    (80.0, 80.0, 4.0, 12.0),
    (80.0, 80.0, 5.0, 14.7),
    (80.0, 80.0, 6.3, 18.1),
    (80.0, 80.0, 8.0, 22.4),
    (80.0, 80.0, 10.0, 26.9),
    (90.0, 90.0, 3.6, 12.3),
    (90.0, 90.0, 4.0, 13.6),
    (90.0, 90.0, 5.0, 16.7),
    (90.0, 90.0, 6.3, 20.7),
    (90.0, 90.0, 8.0, 25.6),
    (90.0, 90.0, 10.0, 30.9),
    (100.0, 100.0, 3.6, 13.7),
    (100.0, 100.0, 4.0, 15.2),
    (100.0, 100.0, 5.0, 18.7),
    (100.0, 100.0, 6.3, 23.2),
    (100.0, 100.0, 8.0, 28.8),
    (100.0, 100.0, 10.0, 34.9),
    (120.0, 120.0, 4.0, 18.4),
    (120.0, 120.0, 5.0, 22.7),
    (120.0, 120.0, 6.3, 28.2),
    (120.0, 120.0, 8.0, 35.2),
    (120.0, 120.0, 10.0, 42.9),
    (120.0, 120.0, 12.5, 52.1),
    (140.0, 140.0, 5.0, 26.7),
    (140.0, 140.0, 6.3, 33.3),
    (140.0, 140.0, 8.0, 41.6),
    (140.0, 140.0, 10.0, 50.9),
    (140.0, 140.0, 12.5, 62.1),
    (140.0, 140.0, 14.2, 69.3),
    (140.0, 140.0, 16.0, 76.6),
    (150.0, 150.0, 4.0, 23.2),
    (150.0, 150.0, 5.0, 28.7),
    (150.0, 150.0, 6.3, 35.8),
    (150.0, 150.0, 8.0, 44.8),
    (150.0, 150.0, 10.0, 54.9),
    (150.0, 150.0, 12.5, 67.1),
    (150.0, 150.0, 14.2, 75.0),
    (150.0, 150.0, 16.0, 83.0),
    (160.0, 160.0, 5.0, 30.7),
    (160.0, 160.0, 6.3, 38.3),
    (160.0, 160.0, 8.0, 48.0),
    (160.0, 160.0, 10.0, 58.9),
    (160.0, 160.0, 12.5, 72.1),
    (160.0, 160.0, 14.2, 80.7),
    (160.0, 160.0, 16.0, 89.4),
    (180.0, 180.0, 6.3, 43.3),
    (180.0, 180.0, 8.0, 54.4),
    (180.0, 180.0, 10.0, 66.9),
    (180.0, 180.0, 12.5, 82.1),
    (180.0, 180.0, 14.2, 92.0),
    (180.0, 180.0, 16.0, 102.0),
    (200.0, 200.0, 5.0, 38.7),
    (200.0, 200.0, 6.3, 48.4),
    (200.0, 200.0, 8.0, 60.8),
    (200.0, 200.0, 10.0, 74.9),
    (200.0, 200.0, 12.5, 92.1),
    (200.0, 200.0, 14.2, 103.0),
    (200.0, 200.0, 16.0, 115.0),
    (200.0, 200.0, 17.5, 124.0),
    (220.0, 220.0, 8.0, 67.2),
    (220.0, 220.0, 10.0, 82.9),
    (220.0, 220.0, 12.5, 102.0),
    (220.0, 220.0, 14.2, 115.0),
    (220.0, 220.0, 16.0, 128.0),
    (220.0, 220.0, 17.5, 138.0),
    (250.0, 250.0, 5.0, 48.7),
    (250.0, 250.0, 6.3, 61.0),
    (250.0, 250.0, 8.0, 76.8),
    (250.0, 250.0, 10.0, 94.9),
    (250.0, 250.0, 12.5, 117.0),
    (250.0, 250.0, 14.2, 132.0),
    (250.0, 250.0, 16.0, 147.0),
    (250.0, 250.0, 17.5, 159.0),
    (260.0, 260.0, 10.0, 98.9),
    (260.0, 260.0, 12.5, 122.0),
    (260.0, 260.0, 14.2, 137.0),
    (260.0, 260.0, 16.0, 153.0),
    (260.0, 260.0, 17.5, 166.0),
    (300.0, 300.0, 6.3, 73.6),
    (300.0, 300.0, 8.0, 92.8),
    (300.0, 300.0, 10.0, 115.0),
    (300.0, 300.0, 12.5, 142.0),
    (300.0, 300.0, 14.2, 160.0),
    (300.0, 300.0, 16.0, 179.0),
    (300.0, 300.0, 17.5, 194.0),
    (350.0, 350.0, 8.0, 109.0),
    (350.0, 350.0, 10.0, 135.0),
    (350.0, 350.0, 12.5, 167.0),
    (350.0, 350.0, 14.2, 189.0),
    (350.0, 350.0, 16.0, 211.0),
    (350.0, 350.0, 17.5, 229.0),
    (400.0, 400.0, 8.0, 125.0),
    (400.0, 400.0, 10.0, 155.0),
    (400.0, 400.0, 12.5, 192.0),
    (400.0, 400.0, 14.2, 217.0),
    (400.0, 400.0, 16.0, 243.0),
    (400.0, 400.0, 17.5, 264.0),
];
/// BS EN 10210-2 hot-finished RHS: (h, b, wall, area cm²).
const RHS: &[(f64, f64, f64, f64)] = &[
    (50.0, 30.0, 3.2, 4.6),
    (50.0, 30.0, 3.6, 5.1),
    (50.0, 30.0, 4.0, 5.59),
    (50.0, 30.0, 5.0, 6.73),
    (50.0, 30.0, 6.3, 8.07),
    (60.0, 40.0, 3.2, 5.88),
    (60.0, 40.0, 3.6, 6.54),
    (60.0, 40.0, 4.0, 7.19),
    (60.0, 40.0, 5.0, 8.73),
    (60.0, 40.0, 6.3, 10.6),
    (60.0, 40.0, 8.0, 12.8),
    (80.0, 40.0, 3.2, 7.16),
    (80.0, 40.0, 3.6, 7.98),
    (80.0, 40.0, 4.0, 8.79),
    (80.0, 40.0, 5.0, 10.7),
    (80.0, 40.0, 6.3, 13.1),
    (80.0, 40.0, 8.0, 16.0),
    (90.0, 50.0, 3.2, 8.44),
    (90.0, 50.0, 3.6, 9.42),
    (90.0, 50.0, 4.0, 10.4),
    (90.0, 50.0, 5.0, 12.7),
    (90.0, 50.0, 6.3, 15.6),
    (90.0, 50.0, 8.0, 19.2),
    (90.0, 50.0, 10.0, 22.9),
    (100.0, 50.0, 3.2, 9.08),
    (100.0, 50.0, 3.6, 10.1),
    (100.0, 50.0, 4.0, 11.2),
    (100.0, 50.0, 5.0, 13.7),
    (100.0, 50.0, 6.3, 16.9),
    (100.0, 50.0, 8.0, 20.8),
    (100.0, 50.0, 10.0, 24.9),
    (100.0, 60.0, 3.2, 9.72),
    (100.0, 60.0, 3.6, 10.9),
    (100.0, 60.0, 4.0, 12.0),
    (100.0, 60.0, 5.0, 14.7),
    (100.0, 60.0, 6.3, 18.1),
    (100.0, 60.0, 8.0, 22.4),
    (100.0, 60.0, 10.0, 26.9),
    (120.0, 60.0, 3.6, 12.3),
    (120.0, 60.0, 4.0, 13.6),
    (120.0, 60.0, 5.0, 16.7),
    (120.0, 60.0, 6.3, 20.7),
    (120.0, 60.0, 8.0, 25.6),
    (120.0, 60.0, 10.0, 30.9),
    (120.0, 80.0, 3.6, 13.7),
    (120.0, 80.0, 4.0, 15.2),
    (120.0, 80.0, 5.0, 18.7),
    (120.0, 80.0, 6.3, 23.2),
    (120.0, 80.0, 8.0, 28.8),
    (120.0, 80.0, 10.0, 34.9),
    (150.0, 100.0, 4.0, 19.2),
    (150.0, 100.0, 5.0, 23.7),
    (150.0, 100.0, 6.3, 29.5),
    (150.0, 100.0, 8.0, 36.8),
    (150.0, 100.0, 10.0, 44.9),
    (150.0, 100.0, 12.5, 54.6),
    (160.0, 80.0, 4.0, 18.4),
    (160.0, 80.0, 5.0, 22.7),
    (160.0, 80.0, 6.3, 28.2),
    (160.0, 80.0, 8.0, 35.2),
    (160.0, 80.0, 10.0, 42.9),
    (160.0, 80.0, 12.5, 52.1),
    (200.0, 100.0, 4.0, 23.2),
    (200.0, 100.0, 5.0, 28.7),
    (200.0, 100.0, 6.3, 35.8),
    (200.0, 100.0, 8.0, 44.8),
    (200.0, 100.0, 10.0, 54.9),
    (200.0, 100.0, 12.5, 67.1),
    (200.0, 100.0, 14.2, 75.0),
    (200.0, 100.0, 16.0, 83.0),
    (200.0, 120.0, 5.0, 30.7),
    (200.0, 120.0, 6.3, 38.3),
    (200.0, 120.0, 8.0, 48.0),
    (200.0, 120.0, 10.0, 58.9),
    (200.0, 120.0, 12.5, 72.1),
    (200.0, 120.0, 14.2, 80.7),
    (200.0, 120.0, 16.0, 89.4),
    (200.0, 150.0, 5.0, 33.7),
    (200.0, 150.0, 6.3, 42.1),
    (200.0, 150.0, 8.0, 52.8),
    (200.0, 150.0, 10.0, 64.9),
    (200.0, 150.0, 12.5, 79.6),
    (200.0, 150.0, 14.2, 89.2),
    (200.0, 150.0, 16.0, 99.0),
    (250.0, 100.0, 5.0, 33.7),
    (250.0, 100.0, 6.3, 42.1),
    (250.0, 100.0, 8.0, 52.8),
    (250.0, 100.0, 10.0, 64.9),
    (250.0, 100.0, 12.5, 79.6),
    (250.0, 100.0, 14.2, 89.2),
    (250.0, 100.0, 16.0, 99.0),
    (250.0, 150.0, 5.0, 38.7),
    (250.0, 150.0, 6.3, 48.4),
    (250.0, 150.0, 8.0, 60.8),
    (250.0, 150.0, 10.0, 74.9),
    (250.0, 150.0, 12.5, 92.1),
    (250.0, 150.0, 14.2, 103.0),
    (250.0, 150.0, 16.0, 115.0),
    (250.0, 150.0, 17.5, 124.0),
    (300.0, 100.0, 5.0, 38.7),
    (300.0, 100.0, 6.3, 48.4),
    (300.0, 100.0, 8.0, 60.8),
    (300.0, 100.0, 10.0, 74.9),
    (300.0, 100.0, 12.5, 92.1),
    (300.0, 100.0, 14.2, 103.0),
    (300.0, 100.0, 16.0, 115.0),
    (300.0, 100.0, 17.5, 124.0),
    (300.0, 200.0, 5.0, 48.7),
    (300.0, 200.0, 6.3, 61.0),
    (300.0, 200.0, 8.0, 76.8),
    (300.0, 200.0, 10.0, 94.9),
    (300.0, 200.0, 12.5, 117.0),
    (300.0, 200.0, 14.2, 132.0),
    (300.0, 200.0, 16.0, 147.0),
    (300.0, 200.0, 17.5, 159.0),
];
/// BS EN 10210-2 hot-finished CHS: (diameter, wall, area cm²).
const CHS: &[(f64, f64, f64)] = &[
    (42.4, 3.2, 3.94),
    (42.4, 3.6, 4.39),
    (42.4, 4.0, 4.83),
    (42.4, 5.0, 5.87),
    (48.3, 3.2, 4.53),
    (48.3, 3.6, 5.06),
    (48.3, 4.0, 5.57),
    (48.3, 5.0, 6.8),
    (48.3, 6.3, 8.31),
    (60.3, 3.2, 5.74),
    (60.3, 3.6, 6.41),
    (60.3, 4.0, 7.07),
    (60.3, 5.0, 8.69),
    (60.3, 6.3, 10.7),
    (60.3, 8.0, 13.1),
    (76.1, 3.2, 7.33),
    (76.1, 3.6, 8.2),
    (76.1, 4.0, 9.06),
    (76.1, 5.0, 11.2),
    (76.1, 6.3, 13.8),
    (76.1, 8.0, 17.1),
    (88.9, 3.2, 8.62),
    (88.9, 3.6, 9.65),
    (88.9, 4.0, 10.7),
    (88.9, 5.0, 13.2),
    (88.9, 6.3, 16.3),
    (88.9, 8.0, 20.3),
    (88.9, 10.0, 24.8),
    (114.3, 3.6, 12.5),
    (114.3, 4.0, 13.9),
    (114.3, 5.0, 17.2),
    (114.3, 6.3, 21.4),
    (114.3, 8.0, 26.7),
    (114.3, 10.0, 32.8),
    (139.7, 3.6, 15.4),
    (139.7, 4.0, 17.1),
    (139.7, 5.0, 21.2),
    (139.7, 6.3, 26.4),
    (139.7, 8.0, 33.1),
    (168.3, 5.0, 25.7),
    (168.3, 6.3, 32.1),
    (168.3, 8.0, 40.3),
    (168.3, 10.0, 49.7),
    (168.3, 12.5, 61.2),
    (193.7, 5.0, 29.6),
    (193.7, 6.3, 37.1),
    (193.7, 8.0, 46.7),
    (193.7, 10.0, 57.7),
    (193.7, 12.5, 71.2),
    (193.7, 14.2, 80.1),
    (193.7, 16.0, 89.3),
    (219.1, 5.0, 33.6),
    (219.1, 6.3, 42.1),
    (219.1, 8.0, 53.1),
    (219.1, 10.0, 65.7),
    (219.1, 12.5, 81.1),
    (219.1, 14.2, 91.4),
    (219.1, 16.0, 102.0),
];
/// EN 10365 IPE sections: (designation, h, b, web, flange, root radius, area cm²).
const IPE: &[(f64, f64, f64, f64, f64, f64, f64)] = &[
    (80.0, 80.0, 46.0, 3.8, 5.2, 5.0, 7.64),
    (100.0, 100.0, 55.0, 4.1, 5.7, 7.0, 10.32),
    (120.0, 120.0, 64.0, 4.4, 6.3, 7.0, 13.21),
    (140.0, 140.0, 73.0, 4.7, 6.9, 7.0, 16.43),
    (160.0, 160.0, 82.0, 5.0, 7.4, 9.0, 20.09),
    (180.0, 180.0, 91.0, 5.3, 8.0, 9.0, 23.95),
    (200.0, 200.0, 100.0, 5.6, 8.5, 12.0, 28.48),
    (220.0, 220.0, 110.0, 5.9, 9.2, 12.0, 33.37),
    (240.0, 240.0, 120.0, 6.2, 9.8, 15.0, 39.12),
    (270.0, 270.0, 135.0, 6.6, 10.2, 15.0, 45.95),
    (300.0, 300.0, 150.0, 7.1, 10.7, 15.0, 53.81),
    (330.0, 330.0, 160.0, 7.5, 11.5, 18.0, 62.61),
    (360.0, 360.0, 170.0, 8.0, 12.7, 18.0, 72.73),
    (400.0, 400.0, 180.0, 8.6, 13.5, 21.0, 84.47),
    (450.0, 450.0, 190.0, 9.4, 14.6, 21.0, 98.82),
    (500.0, 500.0, 200.0, 10.2, 16.0, 21.0, 115.52),
    (550.0, 550.0, 210.0, 11.1, 17.2, 24.0, 134.42),
    (600.0, 600.0, 220.0, 12.0, 19.0, 24.0, 155.99),
];
/// EN 10365 HE A sections: (designation, h, b, web, flange, root radius, area cm²).
const HEA: &[(f64, f64, f64, f64, f64, f64, f64)] = &[
    (100.0, 96.0, 100.0, 5.0, 8.0, 12.0, 21.24),
    (120.0, 114.0, 120.0, 5.0, 8.0, 12.0, 25.34),
    (140.0, 133.0, 140.0, 5.5, 8.5, 12.0, 31.42),
    (160.0, 152.0, 160.0, 6.0, 9.0, 15.0, 38.77),
    (180.0, 171.0, 180.0, 6.0, 9.5, 15.0, 45.25),
    (200.0, 190.0, 200.0, 6.5, 10.0, 18.0, 53.83),
    (220.0, 210.0, 220.0, 7.0, 11.0, 18.0, 64.34),
    (240.0, 230.0, 240.0, 7.5, 12.0, 21.0, 76.84),
    (260.0, 250.0, 260.0, 7.5, 12.5, 24.0, 86.82),
    (280.0, 270.0, 280.0, 8.0, 13.0, 24.0, 97.27),
    (300.0, 290.0, 300.0, 8.5, 14.0, 27.0, 112.53),
    (320.0, 310.0, 300.0, 9.0, 15.5, 27.0, 124.37),
    (340.0, 330.0, 300.0, 9.5, 16.5, 27.0, 133.48),
    (360.0, 350.0, 300.0, 10.0, 17.5, 27.0, 142.76),
    (400.0, 390.0, 300.0, 11.0, 19.0, 27.0, 158.98),
    (450.0, 440.0, 300.0, 11.5, 21.0, 27.0, 178.03),
    (500.0, 490.0, 300.0, 12.0, 23.0, 27.0, 197.54),
    (550.0, 540.0, 300.0, 12.5, 24.0, 27.0, 211.76),
    (600.0, 590.0, 300.0, 13.0, 25.0, 27.0, 226.46),
    (650.0, 640.0, 300.0, 13.5, 26.0, 27.0, 241.64),
    (700.0, 690.0, 300.0, 14.5, 27.0, 27.0, 260.48),
    (800.0, 790.0, 300.0, 15.0, 28.0, 30.0, 285.83),
    (900.0, 890.0, 300.0, 16.0, 30.0, 30.0, 320.53),
    (1000.0, 990.0, 300.0, 16.5, 31.0, 30.0, 346.85),
];
/// EN 10365 HE B sections: (designation, h, b, web, flange, root radius, area cm²).
const HEB: &[(f64, f64, f64, f64, f64, f64, f64)] = &[
    (100.0, 100.0, 100.0, 6.0, 10.0, 12.0, 26.04),
    (120.0, 120.0, 120.0, 6.5, 11.0, 12.0, 34.01),
    (140.0, 140.0, 140.0, 7.0, 12.0, 12.0, 42.96),
    (160.0, 160.0, 160.0, 8.0, 13.0, 15.0, 54.25),
    (180.0, 180.0, 180.0, 8.5, 14.0, 15.0, 65.25),
    (200.0, 200.0, 200.0, 9.0, 15.0, 18.0, 78.08),
    (220.0, 220.0, 220.0, 9.5, 16.0, 18.0, 91.04),
    (240.0, 240.0, 240.0, 10.0, 17.0, 21.0, 105.99),
    (260.0, 260.0, 260.0, 10.0, 17.5, 24.0, 118.45),
    (280.0, 280.0, 280.0, 10.5, 18.0, 24.0, 131.37),
    (300.0, 300.0, 300.0, 11.0, 19.0, 27.0, 149.08),
    (320.0, 320.0, 300.0, 11.5, 20.5, 27.0, 161.35),
    (340.0, 340.0, 300.0, 12.0, 21.5, 27.0, 170.9),
    (360.0, 360.0, 300.0, 12.5, 22.5, 27.0, 180.64),
    (400.0, 400.0, 300.0, 13.5, 24.0, 27.0, 197.78),
    (450.0, 450.0, 300.0, 14.0, 26.0, 27.0, 217.98),
    (500.0, 500.0, 300.0, 14.5, 28.0, 27.0, 238.64),
    (550.0, 550.0, 300.0, 15.0, 29.0, 27.0, 254.06),
    (600.0, 600.0, 300.0, 15.5, 30.0, 27.0, 269.96),
    (650.0, 650.0, 300.0, 16.0, 31.0, 27.0, 286.34),
    (700.0, 700.0, 300.0, 17.0, 32.0, 27.0, 306.38),
    (800.0, 800.0, 300.0, 17.5, 33.0, 30.0, 334.18),
    (900.0, 900.0, 300.0, 18.5, 35.0, 30.0, 371.28),
    (1000.0, 1000.0, 300.0, 19.0, 36.0, 30.0, 400.05),
];
/// EN 10365 HE M sections: (designation, h, b, web, flange, root radius, area cm²).
const HEM: &[(f64, f64, f64, f64, f64, f64, f64)] = &[
    (100.0, 120.0, 106.0, 12.0, 20.0, 12.0, 53.24),
    (120.0, 140.0, 126.0, 12.5, 21.0, 12.0, 66.41),
    (140.0, 160.0, 146.0, 13.0, 22.0, 12.0, 80.56),
    (160.0, 180.0, 166.0, 14.0, 23.0, 15.0, 97.05),
    (180.0, 200.0, 186.0, 14.5, 24.0, 15.0, 113.25),
    (200.0, 220.0, 206.0, 15.0, 25.0, 18.0, 131.28),
    (220.0, 240.0, 226.0, 15.5, 26.0, 18.0, 149.44),
    (240.0, 270.0, 248.0, 18.0, 32.0, 21.0, 199.59),
    (260.0, 290.0, 268.0, 18.0, 32.5, 24.0, 219.65),
    (280.0, 310.0, 288.0, 18.5, 33.0, 24.0, 240.17),
    (300.0, 340.0, 310.0, 21.0, 39.0, 27.0, 303.08),
    (320.0, 359.0, 309.0, 21.0, 40.0, 27.0, 312.05),
    (340.0, 377.0, 309.0, 21.0, 40.0, 27.0, 315.83),
    (360.0, 395.0, 308.0, 21.0, 40.0, 27.0, 318.81),
    (400.0, 432.0, 307.0, 21.0, 40.0, 27.0, 325.78),
    (450.0, 478.0, 307.0, 21.0, 40.0, 27.0, 335.44),
    (500.0, 524.0, 306.0, 21.0, 40.0, 27.0, 344.3),
    (550.0, 572.0, 306.0, 21.0, 40.0, 27.0, 354.38),
    (600.0, 620.0, 305.0, 21.0, 40.0, 27.0, 363.66),
    (650.0, 668.0, 305.0, 21.0, 40.0, 27.0, 373.74),
    (700.0, 716.0, 304.0, 21.0, 40.0, 27.0, 383.02),
    (800.0, 814.0, 303.0, 21.0, 40.0, 30.0, 404.27),
    (900.0, 910.0, 302.0, 21.0, 40.0, 30.0, 423.63),
    (1000.0, 1008.0, 302.0, 21.0, 40.0, 30.0, 444.21),
];
/// EN 10365 UPE parallel flange channels: (designation, h, b, web, flange, root radius, area cm²).
const UPE: &[(f64, f64, f64, f64, f64, f64, f64)] = &[
    (80.0, 80.0, 50.0, 4.0, 7.0, 10.0, 10.1),
    (100.0, 100.0, 55.0, 4.5, 7.5, 10.0, 12.5),
    (120.0, 120.0, 60.0, 5.0, 8.0, 12.0, 15.4),
    (140.0, 140.0, 65.0, 5.0, 9.0, 12.0, 18.4),
    (160.0, 160.0, 70.0, 5.5, 9.5, 12.0, 21.7),
    (180.0, 180.0, 75.0, 5.5, 10.5, 12.0, 25.1),
    (200.0, 200.0, 80.0, 6.0, 11.0, 13.0, 29.0),
    (220.0, 220.0, 85.0, 6.5, 12.0, 13.0, 33.9),
    (240.0, 240.0, 90.0, 7.0, 12.5, 15.0, 38.5),
    (270.0, 270.0, 95.0, 7.5, 13.5, 15.0, 44.8),
    (300.0, 300.0, 100.0, 9.5, 15.0, 15.0, 56.6),
    (330.0, 330.0, 105.0, 11.0, 16.0, 18.0, 67.8),
    (360.0, 360.0, 110.0, 12.0, 17.0, 18.0, 77.9),
    (400.0, 400.0, 115.0, 13.5, 18.0, 18.0, 91.9),
];
/// EN 10365 UPN taper flange channels: (designation, h, b, web, flange as the table gives it,
/// root radius, toe radius, area cm²). [`upn_flange`] gives a channel's flange and slope.
const UPN: &[(f64, f64, f64, f64, f64, f64, f64, f64)] = &[
    (400.0, 400.0, 110.0, 14.0, 18.0, 18.0, 9.0, 91.5),
    (380.0, 380.0, 102.0, 13.5, 16.0, 16.0, 8.0, 80.4),
    (350.0, 350.0, 100.0, 14.0, 16.0, 16.0, 8.0, 77.3),
    (320.0, 320.0, 100.0, 14.0, 17.5, 17.5, 9.0, 75.8),
    (300.0, 300.0, 100.0, 10.0, 16.0, 16.0, 8.0, 58.8),
    (280.0, 280.0, 95.0, 10.0, 15.0, 15.0, 7.5, 53.3),
    (260.0, 260.0, 90.0, 10.0, 14.0, 14.0, 7.0, 48.3),
    (240.0, 240.0, 85.0, 9.5, 13.0, 13.0, 6.5, 42.3),
    (220.0, 220.0, 80.0, 9.0, 12.5, 12.5, 6.5, 37.4),
    (200.0, 200.0, 75.0, 8.5, 11.5, 11.5, 6.0, 32.2),
    (180.0, 180.0, 70.0, 8.0, 11.0, 11.0, 5.5, 28.0),
    (160.0, 160.0, 65.0, 7.5, 10.5, 10.5, 5.5, 24.0),
    (140.0, 140.0, 60.0, 7.0, 10.0, 10.0, 5.0, 20.4),
    (120.0, 120.0, 55.0, 7.0, 9.0, 9.0, 4.5, 17.0),
    (100.0, 100.0, 50.0, 6.0, 8.5, 8.5, 4.5, 13.5),
    (80.0, 80.0, 45.0, 6.0, 8.0, 8.0, 4.0, 11.0),
    (65.0, 65.0, 42.0, 5.5, 7.5, 7.5, 4.0, 9.0),
    (50.0, 50.0, 38.0, 5.0, 7.0, 7.0, 3.5, 7.1),
];
