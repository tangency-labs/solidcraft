//! The joint plate workflow: a steel plate laid over the members meeting at a frame joint, a
//! second one under them when both sides are plated, and packers filling the gaps between the
//! plates and members whose faces stop short of them, each as a planar region to extrude.
//!
//! A recipe of layout calls (`crate::joint_plate`, on `cad_geom::plate_layout`): the layout finds
//! J and the plate's frame, lays each member out from its body's bounds, draws the outline, places
//! or fits the holes, stacks the plates' levels and the gaps under them, cuts the packers and
//! moves a frame to a height; ops sequences the calls and subtracts the hole circles from the
//! packers with the planar boolean. It computes no geometric quantity.

use cad_values::{Loop2, Plane, Region2, Vec3};
use solidcraft_kernel::{BoolOp, KernelError, planar_regions_boolean};

use crate::Refused;
use crate::frames_api::JointPlateFailure;
use crate::joint_plate as kj;
use crate::joint_plate_data as data;

const EXTRUDE_TOLERANCE: f64 = 1e-7;

pub type Error = JointPlateFailure<KernelError>;
pub type Result<T> = std::result::Result<T, Error>;

pub use crate::joint_plate::{Axes, Edges, Lines, Note, stagger_gauge, stagger_pair};
pub use crate::joint_plate_data::{HoleCut, Measured, Sides, Slab};

/// A joint: the plate's frame (origin J on the picked face's plane, z its outward normal) and each
/// member line's axes there, in line order.
#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    /// The plate's frame.
    pub frame: Plane,
    /// Each line's direction at J, through or a branch, and its world → member frame matrix.
    pub axes: Vec<Axes>,
}

/// How the plates are laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// The outline's edges between covered corners.
    pub edges: Edges,
    /// Set-back s (mm) of the outside edges.
    pub setback: f64,
    /// Corner cut-back c (mm).
    pub cutback: f64,
    /// Plate thickness t (mm).
    pub thickness: f64,
    /// The sides plated.
    pub sides: Sides,
    /// The holes, if any.
    pub holes: Option<HoleSettings>,
    /// The holes each member must get: the reaches are fitted to it instead of taken as measured.
    pub fit_holes: Option<usize>,
}

/// How holes are laid out, within each member's flat face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoleSettings {
    /// Hole diameter d0.
    pub d0: f64,
    /// Least distance from a hole centre to the plate edge.
    pub edge: f64,
    /// Distance between holes along a line.
    pub pitch: f64,
    /// Least distance from a hole centre to another member.
    pub end_clear: f64,
    /// The hole lines.
    pub lines: Lines,
}

/// A joint's plates and packers.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// The near plate, then the far one when [`Sides::Both`].
    pub plates: Vec<Slab>,
    /// The packers under the near plate: (member index, slab), in member order.
    pub packers: Vec<(usize, Slab)>,
    /// The packers over the far plate, as `packers`; none with [`Sides::One`].
    pub far_packers: Vec<(usize, Slab)>,
    /// The gaps under the near plate too thin for a packer ([`kj::thin_gaps`]): (member index,
    /// gap).
    pub thin: Vec<(usize, f64)>,
    /// The gaps over the far plate too thin for a packer, as `thin`.
    pub far_thin: Vec<(usize, f64)>,
    /// What the outline changed from what was asked.
    pub notes: Vec<Note>,
    /// The members reach fitting couldn't give their holes, ascending.
    pub short: Vec<usize>,
    /// The members with hole lines but no hole on them, ascending; none without holes.
    pub bare: Vec<usize>,
    /// The reaches used (fitted or given), in member order.
    pub reaches: Vec<f64>,
    /// Each hole's axis and the depths it passes ([`kj::hole_cuts`]), in the kernel's hole order.
    pub holes: Vec<HoleCut>,
}

/// A point on the bore of `radius` that `cut` drills, half way through `depth` along its axis
/// ([`kj::bore_point`]): where a tapped wall's thread is found.
///
/// # Errors
///
/// The kernel's refusals: a radius not positive, a depth not finite, an axis not of unit length.
pub fn bore_point(cut: &HoleCut, radius: f64, depth: (f64, f64)) -> Result<Vec3> {
    kj::bore_point(cut.origin, cut.dir, radius, depth).map_err(kernel)
}

impl Joint {
    /// As data (`joint_plate_data::Joint`), field for field.
    pub fn data(&self) -> data::Joint {
        data::Joint {
            frame: self.frame,
            axes: self.axes.iter().map(|a| data::Axes { dir: a.dir, through: a.through, to_local: a.to_local }).collect(),
        }
    }

    /// From its data, field for field; [`layout`] checks it.
    pub fn from_data(d: &data::Joint) -> Self {
        Joint { frame: d.frame, axes: d.axes.iter().map(|a| Axes { dir: a.dir, through: a.through, to_local: a.to_local }).collect() }
    }
}

impl Settings {
    /// From its data (`joint_plate_data::Settings`), field for field;
    /// [`layout`] checks it.
    pub fn from_data(d: &data::Settings) -> Self {
        // Destructured: a field added to the data can't be dropped here unnoticed.
        let data::Settings { edges, setback, cutback, thickness, sides, holes, fit_holes } = *d;
        Settings {
            edges: match edges {
                data::Edges::Straight => Edges::Straight,
                data::Edges::Arc => Edges::Arc,
            },
            setback,
            cutback,
            thickness,
            sides,
            holes: holes.map(|h| {
                let data::HoleSettings { d0, edge, pitch, end_clear, lines } = h;
                HoleSettings {
                    d0,
                    edge,
                    pitch,
                    end_clear,
                    lines: match lines {
                        data::Lines::One => Lines::One,
                        data::Lines::Two { gauge, staggered } => Lines::Two { gauge, staggered },
                    },
                }
            }),
            fit_holes,
        }
    }
}

impl Layout {
    /// As data (`joint_plate_data::Layout`), field for field.
    pub fn data(self) -> data::Layout {
        // Destructured: a field added here can't be dropped from the data unnoticed.
        let Layout { plates, packers, far_packers, thin, far_thin, notes, short, bare, reaches, holes } = self;
        data::Layout {
            plates,
            packers,
            far_packers,
            thin,
            far_thin,
            notes: notes
                .iter()
                .map(|n| match n {
                    Note::ArcRefused => data::Note::ArcRefused,
                    Note::CutbackLimited => data::Note::CutbackLimited,
                })
                .collect(),
            short,
            bare,
            reaches,
            holes,
        }
    }
}

fn refused(reason: &'static str) -> Error {
    JointPlateFailure::Refused(reason.to_string())
}

/// The layout helper's refusal as this recipe's.
fn kernel(e: Refused) -> Error {
    refused(e.reason)
}

/// J, the plate frame and each line's axes, from the picked face (its plane, outward normal) and
/// the members' lines.
///
/// # Errors
/// The kernel's refusals ([`kj::joint_frame`], [`kj::axes`]) as [`JointPlateFailure::Refused`].
pub fn joint(face: &Plane, lines: &[(Vec3, Vec3)]) -> Result<Joint> {
    let face_frame = kj::Frame::from_plane(face);
    let j = kj::joint_frame(&face_frame, lines).map_err(kernel)?;
    let axes = lines.iter().map(|&l| kj::axes(&j, l)).collect::<crate::Result<_>>().map_err(kernel)?;
    Ok(Joint { frame: j.frame.to_plane(), axes })
}

/// The joints in the picked face's plane: each a set of line indices, nearest `near` first.
///
/// # Errors
/// The kernel's refusals ([`kj::find_joints`]) as [`Error::Refused`].
pub fn find_joints(face: &Plane, lines: &[(Vec3, Vec3)], band: f64, near: Vec3) -> Result<Vec<Vec<usize>>> {
    kj::find_joints(&kj::Frame::from_plane(face), lines, band, near).map_err(kernel)
}

/// The plates and packers at `joint` for its members `measured` (one per line, in line order).
///
/// The near plate sits on the highest top h, from 0 to t on the joint frame moved to h; with
/// [`Sides::Both`] the far plate sits under the lowest bottom l, from −t to 0 on the frame moved
/// to l. A member whose top is under h by [`kj::MIN_PACKER`] or more gets near packers, less the
/// hole circles, from its top to h on the joint frame; with both sides, one whose bottom is over
/// l the same, from l to its bottom. A gap over 1e-6 mm and under the minimum is listed as thin.
/// Each hole gets its axis and the plate and wall depths it passes ([`kj::hole_cuts`]).
///
/// # Errors
/// [`Error::Refused`] for a measured body count other than the line count, a hole count to fit
/// of 0 or without holes, a hole not narrower than a member's flat face, and the kernel's refusals (a thickness not positive, finite and within
/// 1e6 mm, a member turned off square to the plate and a wall over half its member's depth among
/// them); the planar boolean's errors.
pub fn layout(joint: &Joint, measured: &[Measured], settings: &Settings) -> Result<Layout> {
    if measured.len() != joint.axes.len() {
        return Err(refused("one measured body per member line"));
    }
    let laid = joint
        .axes
        .iter()
        .zip(measured)
        .map(|(a, m)| kj::laid(a, m.lo, m.hi, [m.width, m.height], m.outer_radius, m.reach))
        .collect::<crate::Result<Vec<_>>>()
        .map_err(kernel)?;
    let levels = kj::levels(&laid, settings.thickness).map_err(kernel)?;
    let mut members: Vec<kj::Member> = laid.iter().map(|l| l.member).collect();
    let outline_spec = kj::OutlineSpec { edges: settings.edges, setback: settings.setback, cutback: settings.cutback };
    let hole_spec =
        settings.holes.map(|h| kj::HoleSpec { d0: h.d0, edge: h.edge, pitch: h.pitch, end_clear: h.end_clear, lines: h.lines, band: kj::Band::Flat });
    // The kernel leaves such a member without holes; a typed hole that can't go on it is refused.
    if hole_spec.is_some_and(|h| members.iter().any(|m| h.d0 >= m.flat)) {
        return Err(refused("a hole as wide as a member's flat face, or wider"));
    }
    let (reaches, short) = match (settings.fit_holes, &hole_spec) {
        (None, _) => (members.iter().map(|m| m.reach).collect(), Vec::new()),
        (Some(0), _) => return Err(refused("a hole count to fit of at least 1")),
        (Some(n), Some(spec)) => {
            let fit = kj::fit_reaches(&members, &outline_spec, spec, &vec![n; members.len()]).map_err(kernel)?;
            for (m, &r) in members.iter_mut().zip(&fit.reaches) {
                m.reach = r;
            }
            (fit.reaches, fit.short)
        }
        (Some(_), None) => return Err(refused("a hole count to fit without holes")),
    };
    let outline = kj::outline(&members, &outline_spec).map_err(kernel)?;
    let boundary = &outline.boundary;
    let (region, holes, bare) = match &hole_spec {
        Some(spec) => {
            let holes = kj::holes(&members, boundary, spec).map_err(kernel)?;
            let bare = (0..members.len()).filter(|i| !holes.iter().any(|h| h.member == *i)).collect();
            let region = kj::plate_region(boundary, &holes, spec.d0).map_err(kernel)?;
            (region, holes, bare)
        }
        None => (Region2 { outer: boundary.clone(), holes: Vec::new() }, Vec::new(), Vec::new()),
    };
    let circles: Vec<Region2> = region.holes.iter().map(|l| Region2 { outer: l.clone(), holes: Vec::new() }).collect();

    let frame = kj::Frame::from_plane(&joint.frame);
    let walls: Vec<f64> = measured.iter().map(|m| m.wall).collect();
    let both = settings.sides == Sides::Both;
    let holes = kj::hole_cuts(&frame, &laid, &walls, &holes, settings.thickness, both)
        .map_err(kernel)?
        .into_iter()
        .map(|c| HoleCut {
            member: c.member,
            origin: c.origin,
            dir: c.dir,
            plate: c.plate,
            far_plate: c.far_plate,
            near_wall: c.near_wall,
            far_wall: c.far_wall,
        })
        .collect();
    let plate = |at: f64, (from, to): (f64, f64)| -> Result<Slab> {
        Ok(Slab { plane: kj::lifted(&frame, at).map_err(kernel)?.to_plane(), region: region.clone(), from, to })
    };
    let mut plates = vec![plate(levels.top, levels.near_plate)?];
    let near: Vec<_> = laid.iter().map(|l| (l.top, levels.top)).collect();
    let packers = side_packers(&members, &laid, boundary, &levels.near_gaps, &near, &circles, &joint.frame)?;
    let (mut far_packers, mut far_thin) = (Vec::new(), Vec::new());
    if both {
        plates.push(plate(levels.bottom, levels.far_plate)?);
        let far: Vec<_> = laid.iter().map(|l| (levels.bottom, l.bottom)).collect();
        far_packers = side_packers(&members, &laid, boundary, &levels.far_gaps, &far, &circles, &joint.frame)?;
        far_thin = kj::thin_gaps(&levels.far_gaps);
    }
    Ok(Layout { plates, packers, far_packers, thin: kj::thin_gaps(&levels.near_gaps), far_thin, notes: outline.notes, short, bare, reaches, holes })
}

/// One side's packers on `plane`: each member's [`kj::packer_region`] pieces for `gaps`, cut back
/// to its body ([`kj::trim_packer`], `laid`), less `circles`, extruded over its range in `ranges`.
/// A member's pieces go through one boolean, so touching ones merge: one slab per region it leaves.
fn side_packers(
    members: &[kj::Member],
    laid: &[kj::Laid],
    boundary: &Loop2,
    gaps: &[f64],
    ranges: &[(f64, f64)],
    circles: &[Region2],
    plane: &Plane,
) -> Result<Vec<(usize, Slab)>> {
    let mut out = Vec::new();
    // At most 6 members (`packer_region` refuses more) of at most 243 pieces each.
    for ((i, &(from, to)), l) in ranges.iter().enumerate().zip(laid) {
        let mut pieces = Vec::new();
        for piece in kj::packer_region(members, i, gaps, boundary).map_err(kernel)? {
            if let Some(outer) = kj::trim_packer(&piece, l).map_err(kernel)? {
                pieces.push(Region2 { outer, holes: Vec::new() });
            }
        }
        let Some((first, rest)) = pieces.split_first() else {
            continue;
        };
        // With no circles the subtraction would hand the pieces back unmerged: unite them.
        let left = if circles.is_empty() {
            let first = std::slice::from_ref(first);
            planar_regions_boolean(first, rest, BoolOp::Union, EXTRUDE_TOLERANCE).map_err(JointPlateFailure::Kernel)?
        } else {
            planar_regions_boolean(&pieces, circles, BoolOp::Cut, EXTRUDE_TOLERANCE).map_err(JointPlateFailure::Kernel)?
        };
        out.extend(left.into_iter().map(|region| (i, Slab { plane: *plane, region, from, to })));
    }
    Ok(out)
}
