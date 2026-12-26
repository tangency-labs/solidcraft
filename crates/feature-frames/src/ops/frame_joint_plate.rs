//! The joint plate workflow: a steel plate laid over the members meeting at a frame joint, a
//! second one under them when both sides are plated, and packers filling the gaps between the
//! plates and members whose faces stop short of them, each as a planar region to extrude.
//!
//! A recipe of layout calls (`crate::joint_plate`, on `cad_geom::plate_layout`): the layout finds
//! J and the plate's frame, lays each member out from its body's bounds, draws the outline, places
//! or fits the holes, stacks the plates' levels and the gaps under them, cuts the packers, moves a
//! frame to a height, and finds the edge and overhang runs and their points, the bevel tools, the
//! outline's edge points and the contact areas; ops sequences the calls and subtracts the hole
//! circles from the packers with the planar boolean. It computes no geometric quantity.

use cad_values::{Loop2, Plane, Region2, Seg2, Vec3};
use solidcraft_kernel::{BoolOp, KernelError, planar_regions_boolean};

use crate::Refused;
use crate::frames_api::JointPlateFailure;
use crate::joint_plate::{self as kj, Frame};
use crate::joint_plate_data as data;

const EXTRUDE_TOLERANCE: f64 = 1e-7;

pub type Error = JointPlateFailure<KernelError>;
pub type Result<T> = std::result::Result<T, Error>;

/// Most segments a plate's outline has, so most edge runs one plate gives.
pub use crate::joint_plate::MAX_SEGMENTS as MAX_OUTLINE_SEGMENTS;
pub use crate::joint_plate::{
    Axes, Band, BevelFace, Edges, Lines, MAX_HOLES_PER_RUN, MAX_MEMBERS, MAX_REACH, MAX_RUN_POINTS, Note, stagger_gauge, stagger_pair,
};
pub use crate::joint_plate_data::{BevelTool, HoleCut, Measured, Run, Sides, Slab};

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
    /// Sharp-corner angle threshold (radians; 0 = disabled).
    pub sharp_corner_angle: f64,
    /// Sharp-corner cut-back (mm) applied to corners sharper than `sharp_corner_angle`.
    pub sharp_corner_cutback: f64,
    /// Plate thickness t (mm).
    pub thickness: f64,
    /// The sides plated.
    pub sides: Sides,
    /// The holes, if any.
    pub holes: Option<HoleSettings>,
    /// The holes each member must get: the reaches are fitted to it instead of taken as measured.
    pub fit_holes: Option<usize>,
    /// The bevel cut along the plates' edge runs; `None` leaves the edges square.
    pub bevel: Option<BevelSettings>,
}

/// A bevel along the plates' edge runs ([`kj::bevel_tools`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BevelSettings {
    /// The height of edge left square, at the face the bevel doesn't open onto.
    pub land: f64,
    /// The bevel's angle (radians) from the plate's normal.
    pub angle: f64,
    /// The face it opens onto, named on each plate: [`BevelFace::Outer`] is the face away from
    /// the members, on the far plate too.
    pub face: BevelFace,
}

/// A bevel tool ([`kj::BevelTool`]) in the record's types: what a loft or a revolve takes.
fn bevel_tool(tool: kj::BevelTool) -> BevelTool {
    match tool {
        kj::BevelTool::Loft { ends } => BevelTool::Loft { sections: ends.map(|(f, l)| (f.to_plane(), l)) },
        kj::BevelTool::Revolve { frame, profile, axis: (origin, dir), angle } => BevelTool::Revolve {
            plane: frame.to_plane(),
            region: Region2 { outer: profile, holes: Vec::new() },
            axis_origin: origin,
            axis_dir: dir,
            angle,
        },
    }
}

/// How holes are laid out, within each member's band.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoleSettings {
    /// Hole diameter d0 in the plate.
    pub d0: f64,
    /// The holes' diameter in the members, held within the band; `None`: `d0`.
    pub member_d0: Option<f64>,
    /// Least distance from a hole centre to the plate edge.
    pub edge: f64,
    /// Distance between holes along a line.
    pub pitch: f64,
    /// Least distance from a hole centre to another member.
    pub end_clear: f64,
    /// The hole lines.
    pub lines: Lines,
    /// Where across a member hole centres may sit: [`Band::Flat`] on a tube's flat face,
    /// [`Band::WholeLess`] a side distance in from a solid section's sides.
    pub band: Band,
    /// How deep each hole's pilot goes into its member, from each plated side; `None` for none.
    pub pilot_depth: Option<f64>,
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
    /// The plates' edge runs on members' faces ([`kj::edge_runs`]), at each plate's face against
    /// the members: the near plate's, then the far plate's (the same runs).
    pub edges: Vec<Run>,
    /// The length of edge run on each member, in member order: the same on both plates.
    pub edge_per_member: Vec<f64>,
    /// The members' side edges under the plates' overhang ([`kj::overhang_runs`]), at the
    /// member's face on that plate's side: the near plate's, then the far plate's.
    pub overhangs: Vec<Run>,
    /// The tools that cut the bevel along the edge runs, by plate; none without
    /// [`Settings::bevel`].
    pub bevels: Vec<(usize, BevelTool)>,
    /// A point in each outline edge of each plate's outer face ([`kj::edge_points`]), by plate.
    pub outline_points: Vec<(usize, Vec<Vec3>)>,
    /// The plate's area on each member's face ([`kj::contact_area`]), in member order.
    pub contact: Vec<f64>,
}

/// One plate, for its runs, outline points and bevel tools.
struct Side {
    /// 0 for the near plate, 1 for the far one.
    plate: usize,
    /// Its face against the members, in the joint frame's z.
    level: f64,
    /// Each member's face on its side, in the joint frame's z.
    member_faces: Vec<f64>,
    /// The plane of its face against the members, and its outer face's height over that plane.
    outline: (Frame, f64),
    /// The frame [`kj::bevel_tools`] takes (the plate lying under it from 0 to −t), and the
    /// kernel's faces there for this plate's [`BevelFace::Outer`] and [`BevelFace::Inner`].
    bevel: (Frame, [BevelFace; 2]),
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
        let data::Settings { edges, setback, cutback, sharp_corner_angle, sharp_corner_cutback, thickness, sides, holes, fit_holes, bevel } = *d;
        Settings {
            edges: match edges {
                data::Edges::Straight => Edges::Straight,
                data::Edges::Arc => Edges::Arc,
            },
            setback,
            cutback,
            sharp_corner_angle,
            sharp_corner_cutback,
            thickness,
            sides,
            holes: holes.map(|h| {
                let data::HoleSettings { d0, member_d0, edge, pitch, end_clear, lines, band, pilot_depth } = h;
                HoleSettings {
                    d0,
                    member_d0,
                    edge,
                    pitch,
                    end_clear,
                    lines: match lines {
                        data::Lines::One => Lines::One,
                        data::Lines::Two { gauge, staggered } => Lines::Two { gauge, staggered },
                    },
                    band: match band {
                        data::Band::Flat => Band::Flat,
                        data::Band::Whole => Band::Whole,
                        data::Band::WholeLess(x) => Band::WholeLess(x),
                    },
                    pilot_depth,
                }
            }),
            fit_holes,
            bevel: bevel.map(|b| {
                let data::BevelSettings { land, angle, face } = b;
                BevelSettings {
                    land,
                    angle,
                    face: match face {
                        data::BevelFace::Outer => BevelFace::Outer,
                        data::BevelFace::Inner => BevelFace::Inner,
                    },
                }
            }),
        }
    }
}

impl Layout {
    /// As data (`joint_plate_data::Layout`), field for field.
    pub fn data(self) -> data::Layout {
        // Destructured: a field added here can't be dropped from the data unnoticed.
        let Layout {
            plates,
            packers,
            far_packers,
            thin,
            far_thin,
            notes,
            short,
            bare,
            reaches,
            holes,
            edges,
            edge_per_member,
            overhangs,
            bevels,
            outline_points,
            contact,
        } = self;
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
            edges,
            edge_per_member,
            overhangs,
            bevels,
            outline_points,
            contact,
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
/// Each hole gets its axis and the plate, wall and pilot depths it passes ([`kj::hole_cuts`]).
///
/// Each plate gets the edge runs, drawn at its face against the members, and the overhang runs,
/// drawn at each member's face on its side; its outline's edge points on its outer face; and, with
/// [`Settings::bevel`], the bevel tools along the edge runs. The near plate's tools are worked out
/// on its outer face. The far plate's are worked out on its face against the members, which keeps
/// the joint frame's axes (so the runs' coordinates): the plate lies under that plane as
/// [`kj::bevel_tools`] takes it, and its outer face is the kernel's [`BevelFace::Inner`] there.
///
/// # Errors
/// [`Error::Refused`] for a measured body count other than the line count, a hole count to fit
/// of 0 or without holes, a timber hole that can't go on a member within its band
/// ([`Band::misfit`]; one wider than a steel member's flat face leaves it without holes), and the
/// kernel's refusals (a thickness not positive, finite and within 1e6 mm, a member turned off
/// square to the plate, a wall over half its member's depth but not all of it, a pilot depth
/// out of range or meeting the other side's, and a bevel's land or angle out of range among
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
    let outline_spec = kj::OutlineSpec {
        edges: settings.edges,
        setback: settings.setback,
        cutback: settings.cutback,
        sharp_angle: settings.sharp_corner_angle,
        sharp_cutback: settings.sharp_corner_cutback,
    };
    let hole_spec = settings.holes.map(|h| kj::HoleSpec {
        d0: h.d0,
        member_d0: h.member_d0,
        edge: h.edge,
        pitch: h.pitch,
        end_clear: h.end_clear,
        lines: h.lines,
        band: h.band,
    });
    // The kernel leaves such a member without holes. A hole as wide as a steel member's flat face,
    // or wider, stays that way (in `bare`), as plates were built before their members were drilled;
    // a timber hole that can't go on its member is refused.
    let timber = hole_spec.filter(|h| !matches!(h.band, kj::Band::Flat));
    if let Some(reason) = timber.and_then(|h| members.iter().find_map(|m| h.band.misfit(m, h.member_d0.unwrap_or(h.d0)))) {
        return Err(refused(reason));
    }
    let faces: Vec<Vec<cad_values::Loop2>> =
        if measured.iter().any(|m| !m.faces.is_empty()) { measured.iter().map(|m| m.faces.clone()).collect() } else { Vec::new() };
    let (reaches, short) = match (settings.fit_holes, &hole_spec) {
        (None, _) => (members.iter().map(|m| m.reach).collect(), Vec::new()),
        (Some(0), _) => return Err(refused("a hole count to fit of at least 1")),
        (Some(n), Some(spec)) => {
            let fit = kj::fit_reaches_on_faces(&members, &faces, &outline_spec, spec, &vec![n; members.len()]).map_err(kernel)?;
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
            let holes = kj::holes_on_faces(&members, &faces, boundary, spec).map_err(kernel)?;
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
    let pilot = settings.holes.and_then(|h| h.pilot_depth);
    let holes = kj::hole_cuts(&frame, &laid, &walls, &holes, settings.thickness, both, pilot)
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
            pilot: c.pilot,
            far_pilot: c.far_pilot,
        })
        .collect();
    let plate = |face: &Frame, (from, to): (f64, f64)| Slab { plane: face.to_plane(), region: region.clone(), from, to };
    let near_face = kj::lifted(&frame, levels.top).map_err(kernel)?;
    let mut plates = vec![plate(&near_face, levels.near_plate)];
    let mut sides = vec![Side {
        plate: 0,
        level: levels.top,
        member_faces: laid.iter().map(|l| l.top).collect(),
        bevel: (kj::lifted(&near_face, levels.near_plate.1).map_err(kernel)?, [BevelFace::Outer, BevelFace::Inner]),
        outline: (near_face, levels.near_plate.1),
    }];
    let near: Vec<_> = laid.iter().map(|l| (l.top, levels.top)).collect();
    let packers = side_packers(&members, &laid, boundary, &levels.near_gaps, &near, &circles, &joint.frame)?;
    let (mut far_packers, mut far_thin) = (Vec::new(), Vec::new());
    if both {
        let far_face = kj::lifted(&frame, levels.bottom).map_err(kernel)?;
        plates.push(plate(&far_face, levels.far_plate));
        sides.push(Side {
            plate: 1,
            level: levels.bottom,
            member_faces: laid.iter().map(|l| l.bottom).collect(),
            bevel: (far_face, [BevelFace::Inner, BevelFace::Outer]),
            outline: (far_face, levels.far_plate.0),
        });
        let far: Vec<_> = laid.iter().map(|l| (levels.bottom, l.bottom)).collect();
        far_packers = side_packers(&members, &laid, boundary, &levels.far_gaps, &far, &circles, &joint.frame)?;
        far_thin = kj::thin_gaps(&levels.far_gaps);
    }

    let edge_runs = kj::edge_runs(&members, boundary).map_err(kernel)?;
    let overhang_runs = kj::overhang_runs(&members, boundary).map_err(kernel)?;
    let contact = (0..members.len()).map(|i| kj::contact_area(&members, i, boundary)).collect::<crate::Result<_>>().map_err(kernel)?;
    let (mut edges, mut overhangs, mut bevels, mut outline_points) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for side in &sides {
        for r in &edge_runs.runs {
            edges.push(Run { plate: side.plate, member: None, length: r.length, points: points(&frame, &r.segs, side.level)? });
        }
        for r in &overhang_runs {
            let at = *side.member_faces.get(r.member).ok_or_else(|| refused("overhang member out of range"))?;
            overhangs.push(Run {
                plate: side.plate,
                member: Some(r.member),
                length: r.length,
                points: points(&frame, std::slice::from_ref(&r.seg), at)?,
            });
        }
        let (face, outer) = &side.outline;
        let at = kj::edge_points(face, boundary, *outer).map_err(kernel)?;
        outline_points.push((side.plate, at));
        if let Some(b) = settings.bevel {
            let (tool_frame, [outer_face, inner_face]) = &side.bevel;
            let spec = kj::BevelSpec {
                thickness: settings.thickness,
                land: b.land,
                angle: b.angle,
                face: match b.face {
                    BevelFace::Outer => *outer_face,
                    BevelFace::Inner => *inner_face,
                },
            };
            let tools = kj::bevel_tools(tool_frame, boundary, &edge_runs.runs, &spec).map_err(kernel)?;
            bevels.extend(tools.into_iter().map(|t| (side.plate, bevel_tool(t))));
        }
    }

    Ok(Layout {
        plates,
        packers,
        far_packers,
        thin: kj::thin_gaps(&levels.near_gaps),
        far_thin,
        notes: outline.notes,
        short,
        bare,
        reaches,
        holes,
        edges,
        edge_per_member: edge_runs.per_member,
        overhangs,
        bevels,
        outline_points,
        contact,
    })
}

/// `segs` lifted `height` along `frame`'s normal, as the record's points ([`kj::run_points`]).
fn points(frame: &Frame, segs: &[Seg2], height: f64) -> Result<Vec<Vec3>> {
    kj::run_points(frame, segs, height).map_err(kernel)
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
