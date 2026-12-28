//! The spot weld rule check (#24180 W47): how near one another and how near an edge the resistance
//! spots of a weld lie, and how wide the flat under them is, against what the standards ask.
//! Notices only: no weld is refused or changed for them.
//!
//! | Rule              | ISO documents            | AWS documents              |
//! |-------------------|--------------------------|----------------------------|
//! | Pitch             | 16 t, clause 7, Figure 1 | C1.1 Table 1, weld spacing; 30 % more for three sheets (page 46) |
//! | Width of the flat | 2.5 d, Figure 1          | C1.1 Table 1, overlap      |
//! | Edge distance     | 1.25 d, clause 7         | the same: C1.1 has none    |
//!
//! ISO: ISO/DIS 14373:2013, a draft (the published edition is not on hand), so every notice from it
//! says so. AWS: C1.1M/C1.1:2012; its Tables 4 and 5, for stronger steels, give the same two columns.
//!
//! Both are for low-carbon steel. For sheets of stainless steel or aluminium AWS documents have tables of
//! their own ([`metals`]); in ISO documents, and for other materials, the weld says that its spots are not
//! checked. The builder knows no materials: it tells the rules for steel, and the design, which knows what
//! each part is made of, has them told anew ([`spots_told_by_metal`]). A weld whose quality names ISO 10042 is
//! aluminium, whatever its parts are made of: it says that it is not checked. Outside the
//! thicknesses a standard covers nothing is said.
//!
//! The spots of two welds are compared by [`between`].

pub mod between;
mod metals;

pub use metals::Metal;

use std::f64::consts::FRAC_PI_2;

use solidcraft_kernel::{Body, Members, affine, point_closest, profiles, segment_closest, tangent_face_chain_of_faces};

use crate::weld::WeldSettings;
use crate::weld_build::{WeldNotice, level};
use crate::weld_seam::{len, sub};
use crate::weld_spot::{SpotRefusal, SpotSite, along, cut_down, hits_from, reach, stack_reach};
use crate::weld_tolerance::{Deviation, Family, Joint, Sizes};

/// Rounding (mm): a value right at its limit keeps it.
const ROUNDING: f64 = 1e-6;

/// ISO/DIS 14373:2013 clause 7 and Figure 1: the least pitch in sheet thicknesses, and the least
/// edge distance and flange width in spot diameters.
const PITCH: f64 = 16.0;
const EDGE: f64 = 1.25;
const FLANGE: f64 = 2.5;

/// The draft's scope (clause 1): sheets of 0.4 to 3 mm, none more than three times another.
const DRAFT_SHEETS: [f64; 2] = [0.4, 3.0];
const DRAFT_RATIO: f64 = 3.0;

/// The most sheets either standard covers (the draft's clause 1; C1.1 Table 36).
const MOST_SHEETS: usize = 3;

/// AWS C1.1M/C1.1:2012 page 46, after Table 36: three sheets ask 30 percent more than the least "electrode
/// spacing" of two, read as [`TABLE_1`]'s weld spacing, the only one there is.
const THREE_SHEETS: f64 = 1.3;

/// AWS C1.1M/C1.1:2012 Table 1 (page 5): sheet thickness, minimum weld spacing, minimum contact
/// overlap, mm; the steps between may be interpolated (note c). At 1.14 and 1.27 the page gives
/// 20.3 mm beside 0.94 in, which is 23.9 mm: the inch value, as it fits the rows on both sides.
const TABLE_1: &[[f64; 3]] = &[
    [0.51, 9.5, 11.2],
    [0.64, 15.9, 11.9],
    [0.76, 15.9, 11.9],
    [0.89, 19.0, 13.5],
    [1.02, 19.0, 13.5],
    [1.14, 23.9, 15.0],
    [1.27, 23.9, 15.0],
    [1.40, 27.0, 16.0],
    [1.52, 27.0, 16.0],
    [1.78, 30.0, 16.8],
    [2.03, 34.9, 18.3],
    [2.29, 39.7, 19.8],
    [2.67, 42.7, 21.3],
    [3.05, 46.0, 22.4],
];

/// A measure under the least its rule asks, mm.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Short {
    pub is: f64,
    pub least: f64,
}

impl Short {
    /// `is` where it is less than `least`.
    fn of(is: f64, least: f64) -> Option<Self> {
        (is < least - ROUNDING).then_some(Self { is, least })
    }
}

/// What the rules ask of a spot on sheets of one metal: the least pitch, and where it falls short of the rest.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Asks {
    pub pitch: Option<f64>,
    pub near_edge: Option<Short>,
    pub flange: Option<Short>,
}

/// One resistance spot as built, as far as the rules need it.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SpotLaid {
    /// Its number, from 1 in the order laid.
    pub spot: u32,
    /// Its centre between the first two sheets.
    pub at: [f64; 3],
    /// Where its line meets its sheets again, outside its own stack: the other flange of a channel.
    pub layers: Vec<[f64; 3]>,
    /// The sheet thickness the rules go by: the thinner of two.
    pub sheet: f64,
    /// Whether the document's standard is AWS.
    pub aws: bool,
    /// Whether it joins three sheets.
    pub three: bool,
    /// The least pitch to another spot, where the standard covers its sheets.
    pub pitch: Option<f64>,
    /// How far it lies from the nearest edge of its sheets, where that is too near.
    pub near_edge: Option<Short>,
    /// How wide the flat under it is, where that is too narrow.
    pub flange: Option<Short>,
    /// What its sheets are made of, as far as the three above go by it.
    pub metal: Metal,
    /// The parts it joins; none where the weld's quality tells its metal, not they (ISO 10042).
    pub on: Vec<String>,
    /// What the standard asks on sheets of other metals, where it has values for them.
    pub others: Vec<(Metal, Asks)>,
}

impl SpotLaid {
    /// The spot as the builder told it, by the rules for what its parts are made of, as `made_of` says.
    pub fn by_metal(self, made_of: &impl Fn(&str) -> Option<Metal>) -> Self {
        if self.on.is_empty() {
            return self;
        }
        let metal = Metal::of_sheets(self.on.iter().filter_map(|part| made_of(part)));
        if metal == self.metal {
            return self;
        }
        let Asks { pitch, near_edge, flange } = self.others.iter().find(|(of, _)| *of == metal).map(|(_, asks)| *asks).unwrap_or_default();
        Self { metal, pitch, near_edge, flange, ..self }
    }

    /// Whether the two lie over one another, on two layers of a bent part (the two flanges of a channel), not beside each
    /// other along a sheet, which is how the pitch is measured: the one is nearer to where the other's line meets another
    /// layer than to the other. On one flat sheet it never is: that place lies off the sheet, square over the other.
    fn over(&self, other: &Self) -> bool {
        let apart = len(sub(self.at, other.at));
        let past = |a: &Self, b: &Self| a.layers.iter().any(|&layer| len(sub(layer, b.at)) < apart);
        past(self, other) || past(other, self)
    }

    /// The largest least pitch any metal asks of it.
    fn most_pitch(&self) -> Option<f64> {
        self.others.iter().filter_map(|(_, asks)| asks.pitch).chain(self.pitch).reduce(f64::max)
    }
}

/// A rule the spots of a weld do not keep: the worst place of it.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SpotRule {
    /// Two spots too near each other.
    Pitch { spots: [u32; 2], found: Short, sheet: f64, aws: bool, three: bool, metal: Metal },
    /// A spot too near an edge of its sheets.
    Edge { spot: u32, found: Short, metal: Metal },
    /// The flat of the sheets under a spot too narrow.
    Flange { spot: u32, found: Short, sheet: f64, aws: bool, metal: Metal },
    /// The document's standard has no rule for sheets of `metal`: nothing is checked.
    Unchecked { metal: Metal },
    /// The document's standard gives stainless steel no edge distance: that one is not checked.
    NoEdgeRule,
}

impl SpotRule {
    /// The rule in words, with its value, its limit and where that comes from.
    pub(crate) fn text(&self) -> String {
        let is = |found: &Short| cut_down(found.is, 100.0);
        let said = match self {
            Self::Unchecked { metal: Metal::Other } => {
                return format!(
                    "{NOT_CHECKED}: the sheets are of two metals, of one there are no values for here, or of a material whose name does not \
                     tell its metal."
                );
            }
            Self::Unchecked { metal } => {
                return format!("{NOT_CHECKED}: ISO/DIS 14373:2013 is for low-carbon steel, and the sheets are {}.", metal.word());
            }
            Self::NoEdgeRule => {
                return format!("The edge distance of the spots is not checked: {} gives none for stainless steel.", Metal::Stainless.table());
            }
            Self::Pitch { spots: [a, b], found, sheet, aws, three, metal } => format!(
                "Spots {a} and {b} lie {:.2} mm apart, centre to centre: {} sheets {sheet:.2} mm thick ask for at least {:.2} mm ({})",
                is(found),
                metal.word(),
                found.least,
                pitch_source(*aws, *three, *metal)
            ),
            Self::Edge { spot, found, metal: Metal::Aluminium } => format!(
                "Spot {spot} lies {:.2} mm from the nearest edge of its sheets: on aluminium at least {:.2} mm is asked ({})",
                is(found),
                found.least,
                Metal::Aluminium.table()
            ),
            Self::Edge { spot, found, .. } => format!(
                "Spot {spot} lies {:.2} mm from the nearest edge of its sheets: on steel at least {:.2} mm is asked \
                 (1.25 d, ISO/DIS 14373:2013 clause 7, a draft standard)",
                is(found),
                found.least
            ),
            Self::Flange { spot, found, sheet, aws: true, metal } => format!(
                "The sheets lie flat together over {:.2} mm at spot {spot}: {} sheets {sheet:.2} mm thick ask for an overlap of at least {:.2} mm \
                 ({})",
                is(found),
                metal.word(),
                found.least,
                metal.table()
            ),
            Self::Flange { spot, found, aws: false, .. } => format!(
                "The flange is {:.2} mm wide at spot {spot}: on steel at least {:.2} mm is asked \
                 (2.5 d, ISO/DIS 14373:2013 Figure 1, a draft standard)",
                is(found),
                found.least
            ),
        };
        format!("{said}. A notice only, the weld is not changed for it.")
    }

    /// The spot told to lie too near an edge, where that is the rule.
    pub fn near_edge(&self) -> Option<u32> {
        match self {
            Self::Edge { spot, .. } => Some(*spot),
            _ => None,
        }
    }

    /// Whether this only says what was not checked: no fault of the weld.
    pub fn unchecked(&self) -> bool {
        matches!(self, Self::Unchecked { .. } | Self::NoEdgeRule)
    }
}

/// How the notice begins that there is no rule for the sheets of a weld.
const NOT_CHECKED: &str = "The pitch, edge distance and flange width of the spots are not checked";

/// Where the least pitch comes from, between spots that join `three` sheets of `metal` or two.
fn pitch_source(aws: bool, three: bool, metal: Metal) -> &'static str {
    match (aws, three) {
        (true, true) if metal == Metal::Steel => "AWS C1.1M/C1.1:2012 Table 1, and 30 % more for three sheets, page 46",
        (true, _) => metal.table(),
        (false, _) => "16 t, ISO/DIS 14373:2013 clause 7, a draft standard",
    }
}

/// The thickness a stack's rules go by: of two sheets the thinner, of three the thinner of each two
/// that touch, the larger of these (ISO/DIS 14373:2013 8.2; AWS C1.1 Table 1 note e).
fn governing(thicknesses: &[f64]) -> Option<f64> {
    thicknesses.windows(2).map(|two| two.iter().copied().fold(f64::INFINITY, f64::min)).reduce(f64::max)
}

/// The least weld spacing and contact overlap of [`TABLE_1`] at thickness `t`, `None` outside it.
fn table_1(t: f64) -> Option<[f64; 2]> {
    metals::row(TABLE_1, t).map(|[_, pitch, wide]| [pitch, wide])
}

/// Whether the draft ISO/DIS 14373:2013 covers sheets of `thicknesses` (its clause 1).
fn draft_covers(thicknesses: &[f64]) -> bool {
    let thinnest = thicknesses.iter().copied().fold(f64::INFINITY, f64::min);
    let thickest = thicknesses.iter().copied().fold(0.0, f64::max);
    thinnest >= DRAFT_SHEETS[0] - ROUNDING && thickest <= DRAFT_SHEETS[1] + ROUNDING && thickest <= DRAFT_RATIO * thinnest + ROUNDING
}

/// What the rules need of a spot of `d` of weld `s`, built at `site` on `sheets`, the parts `on`: its number is
/// left for the caller. `None` where no rule is for it: another process, more than three sheets.
pub(crate) fn laid(s: &WeldSettings, sheets: &[&Body], on: Vec<String>, site: &SpotSite, d: f64) -> Option<SpotLaid> {
    let family = Family::of_weld(&s.symbol_standard, s.quality.as_deref());
    // (ultrasonic spots, process 41, are built as resistance spots too)
    let resistance = s.process.as_deref().is_none_or(|p| p.starts_with('2'));
    if !resistance || site.sheets.len() > MOST_SHEETS {
        return None;
    }
    let thicknesses: Vec<f64> = site.sheets.iter().map(|x| x.thickness).collect();
    let sheet = governing(&thicknesses)?;
    if family == Family::IsoAluminium {
        return Some(SpotLaid { at: site.at, sheet, metal: Metal::Aluminium, ..SpotLaid::default() });
    }
    let (aws, three, draft) = (family == Family::Aws, thicknesses.len() == 3, draft_covers(&thicknesses));
    // the least pitch, flat width and edge distance on steel (whose edge distance is the draft's in AWS documents
    // too), then on the other metals the standard has values for
    let edge = draft.then_some(EDGE * d);
    let steel = if aws {
        let more = if three { THREE_SHEETS } else { 1.0 };
        table_1(sheet).map_or([None, None, edge], |[pitch, wide]| [Some(more * pitch), Some(wide), edge])
    } else {
        [draft.then_some(PITCH * sheet), draft.then_some(FLANGE * d), edge]
    };
    let others = if aws { metals::least(sheet) } else { Vec::new() };
    // (no flat is narrower than twice the way to its nearest edge: most spots need no measuring. One the
    // kernel does not measure is not told: the weld is built all the same)
    let widest = others.iter().map(|(_, least)| least).chain([&steel]).filter_map(|[_, wide, _]| *wide).reduce(f64::max);
    let flat = widest.filter(|wide| 2.0 * site.room < wide - ROUNDING).and_then(|_| flat_width(sheets, site, aws).ok().flatten());
    // (the user's own tolerance, or the table's, is how much nearer counts as near enough)
    let nearer = s.tolerance(Joint::Resistance, Deviation::Toe, Sizes::default(), level(s)).map_or(0.0, |band| band.silent);
    let asks = |[pitch, wide, edge]: [Option<f64>; 3]| {
        let flange = flat.zip(wide).and_then(|(is, least)| Short::of(is, least));
        let near_edge = edge
            .filter(|least| {
                // on a flat too narrow for the edge distance on both sides, that is the fault, told once
                let no_room = flange.is_some_and(|flat| flat.is < 2.0 * least - ROUNDING);
                !no_room && least - site.room > nearer + ROUNDING
            })
            .and_then(|least| Short::of(to_edge(sheets, site).ok()?, least))
            .filter(|found| found.least - found.is > nearer + ROUNDING);
        Asks { pitch, near_edge, flange }
    };
    let Asks { pitch, near_edge, flange } = asks(steel);
    let others = others.into_iter().map(|(metal, least)| (metal, asks(least))).collect();
    Some(SpotLaid {
        spot: 0,
        at: site.at,
        layers: other_layers(sheets, site).unwrap_or_default(),
        sheet,
        aws,
        three,
        pitch,
        near_edge,
        flange,
        metal: Metal::Steel,
        on,
        others,
    })
}

/// Where the line of `site` meets its sheets outside its stack: each time but the one by the spot itself on every face it
/// was read from (a whole tube is one face, met twice).
fn other_layers(sheets: &[&Body], site: &SpotSite) -> Result<Vec<[f64; 3]>, SpotRefusal> {
    let back = stack_reach(sheets, 0.0)?;
    let from_spot = |distance: f64| (distance - back).abs();
    let mut layers = Vec::new();
    for (i, &b) in sheets.iter().enumerate() {
        let own: Vec<usize> = site.sheets.iter().filter(|x| x.sheet == i).flat_map(|x| [x.near, x.far]).collect();
        if own.is_empty() {
            continue;
        }
        let hits = b.face_hits_by_ray(along(site.at, site.normal, -back), site.normal)?;
        for hit in &hits {
            let by_spot =
                own.contains(&hit.face) && hits.iter().filter(|x| x.face == hit.face).all(|x| from_spot(hit.distance) <= from_spot(x.distance));
            if !by_spot {
                layers.push(hit.point);
            }
        }
    }
    Ok(layers)
}

/// How far the spot of `site` lies from the nearest edge of its sheets, "the edge of the component" (the
/// draft's 3.5): a face its line crosses goes on round a bend, whose own line is none, though
/// [`SpotSite::room`] stops there. Infinite where no edge is met.
fn to_edge(sheets: &[&Body], site: &SpotSite) -> Result<f64, SpotRefusal> {
    let tol = profiles::zone_tolerance()?;
    let start = along(site.at, site.normal, -site.sheets.first().map_or(0.0, |top| top.thickness));
    let mut nearest = f64::INFINITY;
    for sheet in &site.sheets {
        let Some(&b) = sheets.get(sheet.sheet) else { continue };
        let hits = hits_from(b, start, site.normal, tol)?;
        for face in [sheet.near, sheet.far] {
            let Some(hit) = hits.iter().find(|hit| hit.face == face) else { continue };
            let edges = b.rim_edges(&tangent_face_chain_of_faces(b, &[face], solidcraft_geom::TANGENT_CHAIN)?)?;
            if !edges.is_empty()
                && let Some(c) = point_closest(hit.point.into(), b, Members::Edges(&edges))?
            {
                nearest = nearest.min(c.distance);
            }
        }
    }
    Ok(nearest)
}

/// How wide the flat is that the spot of `site` lies on: from edge to edge of the faces its line
/// crosses, straight across it by the way to the nearest edge and square to that, the lesser. Of the faces
/// that touch alone where `faying` (C1.1's contact overlap), else of the outer ones too (the draft's
/// Figure 1 measures a flange from the inside of its web). `None` on curved sheets, or where no edge
/// is met.
fn flat_width(sheets: &[&Body], site: &SpotSite, faying: bool) -> Result<Option<f64>, SpotRefusal> {
    let tol = profiles::zone_tolerance()?;
    let last = site.sheets.len().saturating_sub(1);
    let mut faces: Vec<(&Body, Vec<usize>, [f64; 3])> = Vec::new();
    let mut nearest: Option<(f64, [f64; 3])> = None;
    for (i, sheet) in site.sheets.iter().enumerate() {
        let Some(&b) = sheets.get(sheet.sheet) else { return Ok(None) };
        for (face, outer) in [(sheet.near, i == 0), (sheet.far, i == last)] {
            if faying && outer {
                continue;
            }
            let Some(plane) = b.planar_face(face) else { return Ok(None) };
            let edges = b.rim_edges(&[face])?;
            if edges.is_empty() {
                continue;
            }
            let at = along(site.at, site.normal, affine::distance_along(site.at, site.normal, plane.origin.into()));
            let Some(c) = point_closest(at.into(), b, Members::Edges(&edges))? else { return Ok(None) };
            if nearest.is_none_or(|(distance, _)| c.distance < distance) {
                nearest = Some((c.distance, sub(c.to.into(), at)));
            }
            faces.push((b, edges, at));
        }
    }
    let Some((_, out)) = nearest else { return Ok(None) };
    let [normal, out] = affine::orthonormal_axes(site.normal, out)?;
    let square = affine::apply_point(&affine::rotation([0.0; 3], normal, FRAC_PI_2)?, out);
    let mut width = f64::INFINITY;
    for way in [out, square] {
        let mut across = 0.0;
        for way in [way, way.map(|v| -v)] {
            let mut free = f64::INFINITY;
            for (b, edges, at) in &faces {
                free = free.min(first_edge(b, edges, *at, way, tol)?);
            }
            across += free;
        }
        width = width.min(across);
    }
    Ok(width.is_finite().then_some(width))
}

/// How far from `at`, on a flat face of `b`, the line along unit `way` in the face first meets one of
/// its `edges`; infinite where it meets none (a face tilted off it).
fn first_edge(b: &Body, edges: &[usize], at: [f64; 3], way: [f64; 3], tol: f64) -> Result<f64, SpotRefusal> {
    let (mut first, mut end) = (f64::INFINITY, reach(b, 0.0)?);
    // of several edges met, the solve gives any: asked again short of it until none is left (a line or a
    // round edge is met twice at most)
    for _ in 0..=2 * edges.len() {
        let met = segment_closest(at.into(), along(at, way, end).into(), b, Members::Edges(edges))?.filter(|c| c.distance <= tol);
        let Some(c) = met else { break };
        first = affine::distance_along(at, way, c.from.into());
        end = first - 2.0 * tol;
        if end <= tol {
            break;
        }
    }
    Ok(first)
}

/// The rules the spots `laid` do not keep, each once, at its worst place.
fn rules(laid: &[SpotLaid]) -> Vec<SpotRule> {
    let share = |found: &Short| found.is / found.least;
    let mut pitch: Option<SpotRule> = None;
    let mut nearest = f64::INFINITY;
    for (i, a) in laid.iter().enumerate() {
        for b in laid.iter().skip(i + 1).filter(|b| !a.over(b)) {
            let asks = if b.pitch > a.pitch { b } else { a };
            let Some(found) = asks.pitch.and_then(|least| Short::of(len(sub(a.at, b.at)), least)) else { continue };
            if share(&found) < nearest {
                nearest = share(&found);
                pitch =
                    Some(SpotRule::Pitch { spots: [a.spot, b.spot], found, sheet: asks.sheet, aws: asks.aws, three: asks.three, metal: asks.metal });
            }
        }
    }
    let worst =
        |of: fn(&SpotLaid) -> Option<Short>| laid.iter().filter_map(|x| Some((x, of(x)?))).min_by(|(_, a), (_, b)| share(a).total_cmp(&share(b)));
    let edge = worst(|x| x.near_edge).map(|(x, found)| SpotRule::Edge { spot: x.spot, found, metal: x.metal });
    let flange = worst(|x| x.flange).map(|(x, found)| SpotRule::Flange { spot: x.spot, found, sheet: x.sheet, aws: x.aws, metal: x.metal });
    let unchecked = laid.iter().find(|x| x.metal.has_no_rule(x.aws)).map(|x| SpotRule::Unchecked { metal: x.metal });
    let no_edge = laid.iter().any(|x| x.aws && x.metal == Metal::Stainless).then_some(SpotRule::NoEdgeRule);
    pitch.into_iter().chain(edge).chain(flange).chain(unchecked).chain(no_edge).collect()
}

/// Adds to `notices` the rules its spots ([`WeldNotice::SpotLaid`]) do not keep.
pub(crate) fn tell(notices: &mut Vec<WeldNotice>) {
    let laid: Vec<SpotLaid> = notices.iter().filter_map(|n| if let WeldNotice::SpotLaid(x) = n { Some(SpotLaid::clone(x)) } else { None }).collect();
    notices.extend(rules(&laid).into_iter().map(WeldNotice::SpotRule));
}

/// `notices` with the rules between the spots told for what their parts are made of, as `made_of` says of a part (`None`
/// where no material is given to it); `None` where they stand as they are.
pub fn spots_told_by_metal(notices: &[WeldNotice], made_of: impl Fn(&str) -> Option<Metal>) -> Option<Vec<WeldNotice>> {
    let mut changed = false;
    let mut all: Vec<WeldNotice> = Vec::new();
    for notice in notices {
        match notice {
            WeldNotice::SpotRule(_) => {}
            WeldNotice::SpotLaid(x) => {
                let by_metal = SpotLaid::clone(x).by_metal(&made_of);
                changed |= by_metal.metal != x.metal;
                all.push(WeldNotice::SpotLaid(Box::new(by_metal)));
            }
            other => all.push(other.clone()),
        }
    }
    tell(&mut all);
    changed.then_some(all)
}

/// The notices of a spot weld whose first `before` spots told `shown` and whose others, built alone
/// ([`crate::weld_build::spots_added`]), told `added`: the rules are checked over all of them.
pub fn spots_told_together(shown: &[WeldNotice], added: &[WeldNotice], before: usize) -> Vec<WeldNotice> {
    let before = u32::try_from(before).unwrap_or(u32::MAX);
    let added = added.iter().cloned().map(|n| match n {
        WeldNotice::SpotLaid(mut x) => {
            x.spot = x.spot.saturating_add(before);
            WeldNotice::SpotLaid(x)
        }
        other => other,
    });
    let mut all: Vec<WeldNotice> = shown.iter().cloned().chain(added).filter(|n| !matches!(n, WeldNotice::SpotRule(_))).collect();
    tell(&mut all);
    all
}

#[cfg(test)]
mod tests {
    use super::{draft_covers, governing, table_1};

    /// AWS C1.1 Table 1: 1.52 mm asks 27.0 and 16.0; 1.905, half way from 1.78 to 2.03, half way between their
    /// rows: 32.45 and 17.55; 1.2 mm the 23.9 of 0.94 in. No row for 0.5 or 3.2.
    #[test]
    fn table_1_is_read_between_its_rows_w47() {
        for (t, want) in [(1.52, [27.0, 16.0]), (1.905, [32.45, 17.55]), (1.2, [23.9, 15.0]), (0.51, [9.5, 11.2]), (3.05, [46.0, 22.4])] {
            let got = table_1(t);
            assert!(got.is_some_and(|got| got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9)), "{t}: {got:?}, not {want:?}");
        }
        assert_eq!((table_1(0.5), table_1(3.2)), (None, None));
    }

    /// The thinner of two sheets; 1 on 2 on 3: 1 and 2 are the thinner of each two, 2 the larger. The draft
    /// covers 0.4 to 3 mm, up to 3 to 1.
    #[test]
    fn a_stack_s_rules_go_by_the_thinner_sheet_of_each_two_w47() {
        assert_eq!((governing(&[1.5, 4.0]), governing(&[1.0, 2.0, 3.0]), governing(&[2.0])), (Some(1.5), Some(2.0), None));
        assert!(draft_covers(&[1.0, 3.0]) && !draft_covers(&[0.9, 3.0]) && !draft_covers(&[2.0, 4.0]) && !draft_covers(&[0.3, 0.6]));
    }
}
