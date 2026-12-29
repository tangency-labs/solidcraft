//! A straight one-sided groove weld cut square, half way along its joint, with its passes: what a
//! picture of the weld's passes draws ([`groove_section`]). The groove is read as the weld's own
//! build reads it ([`super::butt_on`]), up to its section; no pass is made a body.

use std::cell::RefCell;

use cad_geom::rigid::Rigid2;

use super::*;
use crate::weld_groove::GrooveWeld;
use crate::weld_passes::{PassSection, each_on_threads};

/// The grooves a picture is drawn of: prepared from one side.
pub const DRAWN_GROOVES: &[&str] = &["square", "v", "bevel", "u", "j", "y", "hy"];

/// How far a part is drawn beside the weld across the joint (mm), at least: past the ends of a usual
/// backing strip.
const BESIDE: f64 = 25.0;
/// How far a part is drawn above and below the weld (mm), at least: a thick plate under a partial
/// weld, a stem standing on a plate.
const ABOVE: f64 = 50.0;

/// A straight groove as [`super::butt_bead`] read it.
#[derive(Debug, Clone)]
pub(super) struct GrooveRead {
    section: Section,
    frame: Plane,
    /// Each plate: its index in the parts, and its face on the side welded.
    plates: [(usize, usize); 2],
    /// Whether the weld has a root bead of its own behind a T's stem (melt-through, a backing run), beside
    /// the groove's bead.
    pub(super) back_run: bool,
}

/// Where [`super::butt_on`] leaves the straight groove it reads, in place of laying its passes:
/// the last one left is the one it built.
pub(super) type Reading<'a> = Option<&'a RefCell<Option<GrooveRead>>>;

impl GrooveRead {
    #[cfg(test)]
    pub(super) fn section(&self) -> &Section {
        &self.section
    }

    /// The groove `g` between `plates`, read.
    ///
    /// # Errors
    /// [`PassRefusal`] for a bead that does not run straight along its frame.
    pub(super) fn of(g: &GrooveWeld, plates: [(usize, usize); 2]) -> std::result::Result<Self, PassRefusal> {
        let section = match g.prism() {
            Some((region, along)) => Section::prism(&g.frame, region, along),
            None => Section::straight(&g.body, &g.frame)?,
        };
        Ok(Self { section, frame: g.frame, plates, back_run: false })
    }
}

/// Where a layout of passes comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutFrom {
    /// Given by the caller.
    Given,
    /// Saved with the weld, whether its beads are shown pass by pass or as one.
    Saved,
    /// Laid by itself from the weld's size, its process and position, or its pass height.
    ByItself,
}

/// One part cut by the section's plane, kept to the picture's window.
#[derive(Debug, Clone)]
pub struct PartSection {
    /// Its index in the parts.
    pub part: usize,
    pub regions: Vec<Region2>,
}

/// A groove weld's section, in millimetres: x across the joint, y out of it towards the side
/// welded.
#[derive(Debug, Clone)]
pub struct GrooveSection {
    /// The weld itself.
    pub weld: Vec<Region2>,
    /// Its passes, root first, together the weld.
    pub passes: Vec<PassSection>,
    /// Passes per layer, root first.
    pub layout: Vec<u32>,
    pub layout_from: LayoutFrom,
    pub parts: Vec<PartSection>,
    /// The box the parts are kept to: a part's edge on it is where the picture ends, not the part.
    pub window: [Vec2; 2],
    /// How thick each plate is beside the weld, where it can be measured.
    pub thickness: [Option<f64>; 2],
}

/// The section of the groove weld `s` describes on `parts`, its passes laid out as `layout`
/// (passes per layer, root first), else as saved, else by themselves.
///
/// # Errors
/// [`WeldBuildRefusal::WrongJoint`] in words for a weld that is no straight groove welded from one
/// side; [`build_weld`]'s refusals where the weld does not build; the passes' own for a layout
/// they do not take.
pub fn groove_section(s: &WeldSettings, parts: &[(&str, &Body)], layout: Option<&[u32]>) -> Result<GrooveSection> {
    let _span = solidcraft_profile::span("weld", "groove_section");
    let _asking = Asking::start(parts);
    drawn(s)?;
    if let Some(layout) = layout {
        check_layout(layout)?;
    }
    if curved::chosen(s, parts) || relief_fill(s, parts).is_some() {
        return Err(NOT_STRAIGHT);
    }
    let read = RefCell::new(None);
    butt_on(s, parts, Some(&read))?;
    let GrooveRead { section, frame, plates, back_run } = read.into_inner().ok_or(NOT_STRAIGHT)?;
    if back_run {
        return Err(WeldBuildRefusal::WrongJoint(
            "a pass diagram is not drawn of a T joint's groove with a root bead behind the stem (melt-through, backing run): it is a bead of its own beside the groove's",
        ));
    }
    // a weld on a stretch of its joint: cut half way along the stretch
    let section = match stretch_ends(s, parts)? {
        Some([p, q]) => {
            let mid = (frame.height(Vec3::from(p)) + frame.height(Vec3::from(q))) / 2.0;
            section.placed(frame.offset(mid))
        }
        None => section,
    };
    // layers side by side: laid out with the plane turned a quarter, and turned back after
    let (laid, back) = if s.passes_vertical {
        let to_turned = Rigid2::along_unit(Vec2::new(0.0, -1.0), Vec2::ZERO);
        let turned = section.regions().iter().map(|r| to_turned.region(r)).collect();
        (section.clone().with_regions(turned), Some(Rigid2::along_unit(Vec2::new(0.0, 1.0), Vec2::ZERO)))
    } else {
        (section.clone(), None)
    };
    let (layout, layout_from) = match layout {
        Some(layout) => (layout.to_vec(), LayoutFrom::Given),
        None if !s.passes.is_empty() => (s.passes.clone(), LayoutFrom::Saved),
        None => {
            let limits = pass_limits(s.process.as_deref(), s.position.as_deref(), false);
            let (height, width, area) = laid.size()?;
            let own = auto_layout(false, height, width, area, 0.0, limits.as_ref(), s.pass_height);
            (own.unwrap_or_else(|| vec![1]), LayoutFrom::ByItself)
        }
    };
    let mut passes = laid.pass_sections(&[], &layout)?;
    if let Some(back) = back {
        for region in passes.iter_mut().flat_map(|p| &mut p.regions) {
            *region = back.region(region);
        }
    }
    let [lo, hi] = section.corners()?;
    let (height, _, _) = section.size()?;
    let (beside, above) = (BESIDE.max(height / 2.0), ABOVE.max(height));
    let window = [Vec2::new(lo.x - beside, lo.y - above), Vec2::new(hi.x + beside, hi.y + above)];
    let bodies: Vec<(usize, &Body)> = parts.iter().enumerate().map(|(part, (_, body))| (part, *body)).collect();
    let mut cut = each_on_threads(&bodies, |&(part, body)| Ok(PartSection { part, regions: section.part_within(body, window)? }))?;
    cut.retain(|part| !part.regions.is_empty());
    let plane = *section.plane();
    // beside each toe, on the plate's own face
    let thickness = plates.map(|(part, face)| {
        let body = parts[part].1;
        [Vec2::new(lo.x - 1.0, hi.y), Vec2::new(hi.x + 1.0, hi.y)].into_iter().find_map(|p| {
            let p = plane.to_world(p);
            thickness_at(body, face, [p.x, p.y, p.z], height)
        })
    });
    Ok(GrooveSection { weld: section.regions().to_vec(), passes, layout, layout_from, parts: cut, window, thickness })
}

const NOT_STRAIGHT: WeldBuildRefusal = WeldBuildRefusal::WrongJoint(
    "a pass diagram is drawn of a straight groove between two parts: this weld is not one (it runs round, bends, or fills no groove)",
);

/// Whether a picture is drawn of a weld with these settings, or why not.
fn drawn(s: &WeldSettings) -> Result<()> {
    let why = if s.weld_type != "butt" {
        "a pass diagram is drawn of a groove (butt) weld only"
    } else if s.path.is_some() {
        "a pass diagram is not drawn of a floating weld: it has no parts to cut"
    } else if ["x", "k", "uu", "jj"].contains(&s.groove.as_str()) {
        "a pass diagram is not drawn of a groove prepared from both sides (X, K, double U, double J): its passes are laid from two sides, and only one order from one side is saved"
    } else if s.both_sides {
        "a pass diagram is not drawn of a weld made from both sides: its passes are laid from two sides, and only one order from one side is saved"
    } else if !DRAWN_GROOVES.contains(&s.groove.as_str()) {
        "a pass diagram is not drawn of a flare groove"
    } else if s.add_fillet {
        "a pass diagram is not drawn of a groove with a fillet added over it"
    } else {
        return Ok(());
    };
    Err(WeldBuildRefusal::WrongJoint(why))
}

/// How thick `body` is in from its face `face` at the point of it nearest `at` (within `reach`),
/// to 0.01 mm: the face behind, met by a ray square to it. `None` where it cannot be read.
fn thickness_at(body: &Body, face: usize, at: [f64; 3], reach: f64) -> Option<f64> {
    const OFF: f64 = 0.05;
    let (p, n) = on_face(body, face, at, reach)?;
    let hits = body.face_hits_by_ray(vsub(p, vscale(n, OFF)), vscale(n, -1.0)).ok()?;
    let through = hits.iter().map(|hit| hit.distance).filter(|d| *d > 1e-6).min_by(f64::total_cmp)? + OFF;
    Some((through * 100.0).round() / 100.0)
}
