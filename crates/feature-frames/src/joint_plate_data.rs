//! A joint plate as data (#21885): a joint's frame and its member lines' axes ([`Joint`],
//! [`Axes`]), each member's body measured in its own frame ([`Measured`]), the layout asked for
//! ([`Settings`], [`HoleSettings`], [`Band`], [`Edges`], [`Lines`], [`Sides`]) and the plates and
//! packers laid out ([`Layout`], [`Slab`], [`Note`]), with each hole's axis and the depths it
//! passes ([`HoleCut`]), the runs along the plates' and members' edges ([`Run`]) and the tools that
//! cut a bevel along the edge runs ([`BevelSettings`], [`BevelFace`], [`BevelTool`]).
//!
//! These are the plain values of the `ops::frame_joint_plate` recipe, so an application can pass
//! them without holding the layout's types. Plain data: finding the joint, laying the plates out
//! and checking the numbers are `joint_plate`'s (on `cad_geom::plate_layout`), and the recipe
//! turns each into the layout's value (`frame_joint_plate::Joint::from_data`,
//! `Settings::from_data`, `Layout::data`).
use serde::{Deserialize, Serialize};

use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};

/// One member line at the joint: its direction there and its frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Axes {
    /// Unit direction away from J, in the joint frame's x/y.
    pub dir: Vec2,
    /// Runs past J on both sides (a chord).
    pub through: bool,
    /// World → the member's own frame at J: x along `dir`, y its left normal in the plate plane,
    /// z the plate normal, origin J. Column-major: `m[column][row]`, the translation in `m[3]`.
    pub to_local: [[f64; 4]; 4],
}

/// A joint: the plate's frame (origin J on the picked face's plane, z its outward normal) and each
/// member line's axes there, in line order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Joint {
    /// The plate's frame.
    pub frame: Plane,
    /// Each line's direction at J, through or a branch, and its world → member frame matrix.
    pub axes: Vec<Axes>,
}

/// A member's body measured in its [`Axes::to_local`] frame: its exact bounds, its section's
/// stored sides and outer corner radius, its reach (used unless holes are fitted), and optionally
/// the outer loop(s) of its actual trimmed planar face(s) on the plate side.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    /// The bounds' low corner.
    pub lo: Vec3,
    /// The bounds' high corner.
    pub hi: Vec3,
    /// The section's stored width: with `height`, what the bounds' y and z spans must be (a
    /// member turned about its axis is refused).
    pub width: f64,
    /// The section's stored height.
    pub height: f64,
    /// The section's outer corner radius.
    pub outer_radius: f64,
    /// The section's wall: how deep the member's near and far walls are; a solid section's whole
    /// depth.
    pub wall: f64,
    /// The plate corner's distance from J along the member. Checked even when
    /// [`Settings::fit_holes`] is set, which replaces it: pass a valid placeholder then.
    pub reach: f64,
    /// Outer loop(s) of the member's actual planar face(s) on the plate side, in the joint
    /// frame's 2D coordinates (empty when only the body's bounds are given).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<Loop2>,
}

/// Which sides of the joint are plated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sides {
    /// A plate on the members' top faces.
    One,
    /// A plate on the top faces and one under the bottom faces.
    Both,
}

/// How the outline runs between corners the plate covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edges {
    /// Straight from corner to corner.
    Straight,
    /// One circle through all the corners.
    Arc,
}

/// The hole lines along each member.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lines {
    /// One line on the axis.
    One,
    /// Two lines `gauge` apart about the axis, staggered or opposite each other.
    Two {
        /// Distance (mm) between the lines.
        gauge: f64,
        /// Each line's holes half a pitch along from the other's.
        staggered: bool,
    },
}

/// Where across a member hole centres may sit.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Band {
    /// Within a tube's flat face.
    Flat,
    /// Within the member's whole width.
    Whole,
    /// Within the member's whole width less this side distance (mm) from each side.
    WholeLess(f64),
}

/// How holes are laid out, within each member's band.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleSettings {
    /// Hole diameter d0 in the plate.
    pub d0: f64,
    /// The holes' diameter in the members, held within the band; `None`: `d0`.
    #[serde(default)]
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

/// How the plates are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// The outline's edges between covered corners.
    pub edges: Edges,
    /// Set-back s (mm) of the outside edges.
    pub setback: f64,
    /// Corner cut-back c (mm).
    pub cutback: f64,
    /// Sharp-corner angle threshold (radians; 0 = disabled).
    #[serde(default)]
    pub sharp_corner_angle: f64,
    /// Sharp-corner cut-back (mm) applied to corners sharper than `sharp_corner_angle`.
    #[serde(default)]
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

/// The face of a plate a bevel opens onto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BevelFace {
    /// The face away from the members.
    Outer,
    /// The face against the members.
    Inner,
}

/// A bevel along the plates' edge runs.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BevelSettings {
    /// The height of edge left square, at the face the bevel doesn't open onto.
    pub land: f64,
    /// The bevel's angle (radians) from the plate's normal.
    pub angle: f64,
    /// The face it opens onto, named on each plate: [`BevelFace::Outer`] is the face away from
    /// the members, on the far plate too.
    pub face: BevelFace,
}

/// A run along a plate's edge or a member's side edge, as points to draw.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Run {
    /// The plate it is along or under: 0 the near plate, 1 the far one.
    pub plate: usize,
    /// The member whose side edge an overhang run is along; `None` for an edge run.
    pub member: Option<usize>,
    /// Its length, the kernel's.
    pub length: f64,
    /// Its points.
    pub points: Vec<Vec3>,
}

/// A tool that cuts the bevel along one piece of an edge run: what a loft or a revolve takes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BevelTool {
    /// A loft between two sections: each a plane and a closed triangle, counter-clockwise, in it,
    /// with corresponding vertices in the same order.
    Loft {
        /// The two end sections.
        sections: [(Plane, Loop2); 2],
    },
    /// A triangle revolved about an axis in its plane, toward the plane's normal (`x × y`).
    Revolve {
        /// The profile's plane.
        plane: Plane,
        /// The triangle, off the axis.
        region: Region2,
        /// A point on the axis, in `plane`'s coordinates.
        axis_origin: Vec2,
        /// The axis direction, in `plane`'s coordinates.
        axis_dir: Vec2,
        /// How far (radians, positive, at most a turn) it turns.
        angle: f64,
    },
}

/// Something the outline changed from what was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Note {
    /// The corners don't sit on one circle: straight edges instead.
    ArcRefused,
    /// The cut-back was limited by a short edge.
    CutbackLimited,
}

/// One body to extrude: its plane, region and extrusion range along the plane's normal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slab {
    /// The plane the region lies in.
    pub plane: Plane,
    /// The region, in the plane's coordinates.
    pub region: Region2,
    /// Where the extrusion starts, along `plane`'s normal from `plane`.
    pub from: f64,
    /// Where it ends, along `plane`'s normal from `plane`.
    pub to: f64,
}

/// A joint's plates and packers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    /// The near plate, then the far one when [`Sides::Both`].
    pub plates: Vec<Slab>,
    /// The packers under the near plate: (member index, slab), in member order.
    pub packers: Vec<(usize, Slab)>,
    /// The packers over the far plate, as `packers`; none with [`Sides::One`].
    pub far_packers: Vec<(usize, Slab)>,
    /// The gaps under the near plate too thin for a packer: (member index, gap).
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
    /// Each hole's axis and the depths it passes, in the kernel's hole order.
    pub holes: Vec<HoleCut>,
    /// The plates' edge runs on members' faces, at each plate's face against the members: the
    /// near plate's, then the far plate's (the same runs).
    pub edges: Vec<Run>,
    /// The length of edge run on each member, in member order: the same on both plates.
    pub edge_per_member: Vec<f64>,
    /// The members' side edges under the plates' overhang, at the member's face on that plate's
    /// side: the near plate's, then the far plate's.
    pub overhangs: Vec<Run>,
    /// The tools that cut the bevel along the edge runs, by plate; none without
    /// [`Settings::bevel`].
    pub bevels: Vec<(usize, BevelTool)>,
    /// A point in each outline edge of each plate's outer face, by plate.
    pub outline_points: Vec<(usize, Vec<Vec3>)>,
    /// The plate's area on each member's face, in member order.
    pub contact: Vec<f64>,
}

/// One hole's axis and the depth ranges it passes, each measured along `dir` from `origin`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleCut {
    /// The member it's on.
    pub member: usize,
    /// The hole centre on the near plate's outer face.
    pub origin: Vec3,
    /// The plate normal into the members.
    pub dir: Vec3,
    /// The near plate.
    pub plate: (f64, f64),
    /// The far plate, with [`Sides::Both`].
    pub far_plate: Option<(f64, f64)>,
    /// The member's near wall, under any packer.
    pub near_wall: (f64, f64),
    /// The member's far wall.
    pub far_wall: (f64, f64),
    /// The pilot from the near wall's start, with [`HoleSettings::pilot_depth`].
    pub pilot: Option<(f64, f64)>,
    /// The pilot from the far wall's end, with a pilot depth and [`Sides::Both`].
    pub far_pilot: Option<(f64, f64)>,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn joint_plate_data_keeps_its_serde_names() {
        assert_eq!(serde_json::to_string(&Sides::Both).unwrap(), "\"both\"");
        assert_eq!(serde_json::to_string(&Note::ArcRefused).unwrap(), "\"arc_refused\"");
        let two = Lines::Two { gauge: 55.0, staggered: true };
        let json = serde_json::to_string(&two).unwrap();
        assert!(json.starts_with("{\"two\":"), "{json}");
        assert_eq!(serde_json::from_str::<Lines>(&json).unwrap(), two);
        assert_eq!(serde_json::to_string(&BevelFace::Outer).unwrap(), "\"outer\"");
        let band = Band::WholeLess(12.0);
        let json = serde_json::to_string(&band).unwrap();
        assert_eq!(json, "{\"whole_less\":12.0}");
        assert_eq!(serde_json::from_str::<Band>(&json).unwrap(), band);
    }
}
