//! The sheets a resistance spot or seam presses: read for the Weld panel before the weld is built,
//! and named as the parts they are where a refusal numbers them.

use solidcraft_kernel::Body;

use super::{
    Heat, SpotPlace, WeldBuildRefusal, apart_past_second, at, heat, named, on_stack, picked, place_of, seam_line, sheets_under, spot_places, stack,
};
use crate::weld::WeldSettings;
use crate::weld_fusion::FusionRefusal;
use crate::weld_groove::JointPart;
use crate::weld_projection::ProjectionRefusal;
use crate::weld_seam::{SeamPiece, SeamRefusal, nugget_builds, proposed_seam_pitch};
use crate::weld_spot::{SpotRefusal, SpotSite, crossed_site, cut_down, folded_under, proposed_spot_diameter};

/// What the Weld panel reads from the sheets under a resistance spot or seam.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pressed {
    /// How many sheets the weld goes through, the most at any of its places.
    pub sheets: usize,
    /// A spot's proposed diameter: [`proposed_spot_diameter`] of the thinnest sheet at any of its
    /// places, or the largest that fits on their faces where that is less. None for a seam.
    pub diameter: Option<f64>,
    /// Where that largest is less: the place that holds it.
    pub held: Option<Held>,
    /// Whether a seam can show its nugget there; false for a spot.
    pub nugget: bool,
    /// Whether a seam can be laid there as single spots at a pitch; false for a spot.
    pub row: bool,
    /// The pitch proposed for them, by the thinnest sheet ([`proposed_seam_pitch`]).
    pub pitch: Option<f64>,
}

/// The place that holds a spot weld's size under the one proposed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Held {
    /// The diameter proposed for the sheets.
    pub proposed: f64,
    /// The spot nearest an edge of its sheets, counted from 1 in the order laid.
    pub spot: usize,
    /// How far from that edge it lies: half the largest diameter there.
    pub room: f64,
}

/// The sheets the resistance spot or seam `s` presses among `parts`, as [`super::build_weld`] finds
/// them; a projection weld's too, its diameter the size ISO 8167 gives its projections
/// ([`crate::weld_projected::proposed_size`]). `None` for any other weld, where no two sheets lie under it, and
/// for projections the standard gives no size for.
pub fn pressed_sheets(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Pressed> {
    let projects = matches!(heat(s), Ok(Heat::Projection)) && s.weld_type == "spot";
    if !projects && !matches!(heat(s), Ok(Heat::Resistance)) {
        return None;
    }
    if let Some(pressed) = super::asked_whole(s, parts, pressed_sheets) {
        return pressed;
    }
    match s.weld_type.as_str() {
        "spot" => {
            let (points, top, places, _) = spot_places(s, parts).ok()?;
            let area = picked(s, "area", parts).ok()?;
            let named_sheets = named(&[&points, &area]);
            let picked_below = named_sheets.iter().any(|&i| i != top);
            let (mut sheets, mut proposed, mut nearest) = (0, f64::INFINITY, (f64::INFINITY, 0));
            for (spot, place) in (1..).zip(places) {
                let Some(site) = spot_stack_at(s, place, &named_sheets, picked_below, parts) else { continue };
                let thicknesses: Vec<f64> = site.sheets.iter().map(|x| x.thickness).collect();
                let own = if projects { crate::weld_projected::proposed_size(s, &thicknesses) } else { proposed_spot_diameter(&thicknesses).ok() };
                let Some(own) = own else { continue };
                sheets = sheets.max(thicknesses.len());
                proposed = proposed.min(own);
                // (a long or a ring projection keeps the standard's sizes, which go together)
                if site.room < nearest.0 && !(projects && s.projection.is_some()) {
                    nearest = (site.room, spot);
                }
            }
            let (room, spot) = nearest;
            let diameter = proposed.min(2.0 * room);
            let held = (diameter < proposed).then_some(Held { proposed, spot, room });
            (sheets > 0).then_some(Pressed { sheets, diameter: Some(diameter), held, nugget: false, row: false, pitch: None })
        }
        "seam" => {
            let (line, area) = seam_line(s, parts).ok()?;
            let first = line.first()?;
            let start = at(first).ok()?;
            let (mut order, _) = stack(&line, &area, parts);
            if order.len() < 2 {
                order = sheets_under(s, first.part, first.index, &[], start, parts).ok()?;
            } else {
                order.retain(|&i| i != first.part);
                order.insert(0, first.part);
            }
            let sheets: Vec<&Body> = order.iter().map(|&i| parts[i].1).collect();
            let (site, _) = crossed_site(&sheets, first.index, start).ok()?;
            let path: Vec<SeamPiece> = line.iter().skip(1).filter_map(|p| Some(SeamPiece::Line { to: p.at? })).collect();
            let nugget = nugget_builds(&sheets, &site.sheets, site.at, site.normal, &path);
            // (all the way round two tubes it is laid as one band)
            let row = super::round_seam::ring(s, parts).is_none();
            let pitch = proposed_seam_pitch(&site.sheets.iter().map(|x| x.thickness).collect::<Vec<_>>());
            Some(Pressed { sheets: site.sheets.len(), diameter: None, held: None, nugget, row, pitch })
        }
        _ => None,
    }
}

/// The stack of a resistance spot at `place`, by the rules [`super::spot`] builds it by: of sheets
/// found (not picked), one apart past the second is not of it.
fn spot_stack_at(s: &WeldSettings, place: SpotPlace, named_sheets: &[usize], picked_below: bool, parts: &[(&str, &Body)]) -> Option<SpotSite> {
    let (top, face, at) = place;
    let under = sheets_under(s, top, face, named_sheets, at, parts);
    let alone = under.as_ref().map_or(true, |sheets| sheets.len() < 2) && !folded_under(parts[top].1, face, at);
    let found = on_stack(&under, alone, picked_below, parts, |sheets| {
        let (site, notices) = crossed_site(sheets, face, at)?;
        if picked_below || !apart_past_second(s, &notices, |i| place_of(&site, i)) {
            return Ok(site);
        }
        match sheets {
            [own, _] => Ok(crossed_site(&[*own], face, at)?.0),
            _ => Err(WeldBuildRefusal::Picks("a sheet found under the spot lies apart from the stack")),
        }
    });
    found.ok().map(|(site, _)| site)
}

impl WeldBuildRefusal {
    /// This refusal, where it names a sheet by its number in `order` (indices in `parts`), in words
    /// with that part's name; any other as it is.
    pub(super) fn on_sheets(self, order: &[usize], parts: &[(&str, &Body)]) -> Self {
        let name = |sheet: usize| {
            order.get(sheet).and_then(|&i| parts.get(i)).map_or_else(|| format!("sheet {}", sheet + 1), |(name, _)| (*name).to_owned())
        };
        let said = match &self {
            Self::Spot(why) => of_spot(why, "a spot", &name),
            Self::Seam(why) | Self::Fusion(FusionRefusal::Path(why)) => of_seam(why, &name),
            Self::Projection(ProjectionRefusal::AtProjection { projection, why }) => {
                of_spot(why, "a projection weld", &name).map(|said| format!("projection {}: {said}", projection + 1))
            }
            _ => None,
        };
        match said {
            Some(said) => Self::OnSheets { why: Box::new(self), said },
            None => self,
        }
    }
}

impl WeldBuildRefusal {
    /// This refusal, where it begins with one of a groove's two parts ([`JointPart`]), with that part's name instead; any other as
    /// it is.
    pub(super) fn on_plates(self, s: &WeldSettings, parts: &[(&str, &Body)]) -> Self {
        match plate_named(&self.to_string(), s, parts) {
            Some(said) => Self::OnSheets { why: Box::new(self), said },
            None => self,
        }
    }
}

/// `text`, where it begins with one of the two parts of the groove of `s`, with that part's name instead: the first is the one
/// picked first, the second the next one picked, or the only other there. `None` where it does not, or the name is not known.
pub(super) fn plate_named(text: &str, s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<String> {
    let picked = || s.picks.get("groove").into_iter().flatten().filter_map(|p| p.body.as_deref());
    let first = picked().next()?;
    // (the second part picked may be the backing strip, where none is named)
    let strip = crate::weld::BACKING_ROOTS.contains(&s.root.as_str()) && s.picks.get("backing").is_none_or(Vec::is_empty);
    let only = || if let [_, _] = parts { parts.iter().map(|(name, _)| *name).find(|name| *name != first) } else { None };
    let second = picked().find(|name| *name != first).filter(|_| !strip).or_else(only);
    [(JointPart::Left, Some(first)), (JointPart::Right, second)]
        .into_iter()
        .find_map(|(part, name)| Some(format!("{}{}", name?, text.strip_prefix(&part.to_string())?)))
}

/// The largest size that fits, to a hundredth of a mm, never rounded up.
fn most(fits: f64) -> String {
    format!("at most {} mm fits there", cut_down(fits, 100.0))
}

/// What `why` says of the sheet it names, `weld` being what is refused.
fn of_spot(why: &SpotRefusal, weld: &str, name: &impl Fn(usize) -> String) -> Option<String> {
    let across = |d: f64| format!("{weld} {} mm wide", cut_down(d, 100.0));
    let or_most = |fits: Option<f64>| fits.map(|f| format!(": {}", most(f))).unwrap_or_default();
    Some(match *why {
        SpotRefusal::PastFaceEdge { sheet, diameter, fits, .. } => {
            format!("{} passes the edge of {}: {}", across(diameter), name(sheet), most(fits))
        }
        SpotRefusal::FaceNotOuter { sheet } => format!("the face picked is not on the outside: {} lies over it", name(sheet)),
        SpotRefusal::SheetMissed { sheet } => format!("{} does not lie under {weld} there", name(sheet)),
        SpotRefusal::SheetsOverlap { sheet } => format!("{} reaches into the sheet before it", name(sheet)),
        SpotRefusal::SheetsApart { sheet, gap } => format!("{} lies {gap:.2} mm from the sheet before it", name(sheet)),
        SpotRefusal::FaceNotFlat { sheet, .. } => format!("{} is not flat under {weld} there", name(sheet)),
        SpotRefusal::FaceNotSquare { sheet, .. } => format!("{} is tilted under {weld} there", name(sheet)),
        SpotRefusal::FaceNotSingleValued { sheet, diameter, fits, .. } => {
            format!("{} turns away too far under {}{}", name(sheet), across(diameter), or_most(fits))
        }
        SpotRefusal::OffsetFolds { sheet, diameter, fits, .. } => {
            format!("{} is curved too tightly for the marks of {}: {}", name(sheet), across(diameter), most(fits))
        }
        SpotRefusal::DishUnderFace { sheet, diameter, fits, .. } => {
            format!("{} is curved too tightly for the dent of {}{}", name(sheet), across(diameter), or_most(fits))
        }
        SpotRefusal::EdgeNotMeasured { sheet, .. } => format!("how far the edges of {} lie from {weld} was not found", name(sheet)),
        _ => return None,
    })
}

/// [`of_spot`] for a seam: its path's points counted from 1, as clicked.
fn of_seam(why: &SeamRefusal, name: &impl Fn(usize) -> String) -> Option<String> {
    Some(match why {
        SeamRefusal::AtJoint { joint, why } => format!("at point {} of the seam's path, {}", joint + 1, of_spot(why, "a seam", name)?),
        SeamRefusal::PastFaceEdge { sheet, width, fits, .. } => {
            format!("a seam {} mm wide passes the edge of {}: {}", cut_down(*width, 100.0), name(*sheet), most(*fits))
        }
        SeamRefusal::FaceNotSingleValued { sheet, .. } => {
            format!("{} turns away from the seam along its path: split the seam where the sheet curves away", name(*sheet))
        }
        SeamRefusal::EdgeInsideSeam { sheet, .. } => format!("an edge of {} lies within half the seam's width of its path", name(*sheet)),
        SeamRefusal::EdgeNotMeasured { sheet, .. } => format!("how far the edges of {} lie from a seam was not found", name(*sheet)),
        _ => return None,
    })
}
