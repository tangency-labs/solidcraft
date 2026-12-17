//! The section of a face on a surface of revolution by a plane through its axis, in closed
//! form: the kernel's [`solidcore::geom::axial_section::axial_section`] on records' numbers
//! (#17496, #17498, #17499, #17500). Ops converts.

pub use solidcore::geom::axial_section::AxisSpread;
use solidcore::geom::axial_section::{
    self as k, AxialPiece as KPiece, CommonAxis as KCommonAxis, Revolved as KRevolved,
};
use solidcore::geom::vector3d::Vec3;
use solidcore_record::brep::Surface;

/// A surface of revolution ([`k::Revolved`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Revolved {
    /// A cylinder: a point on its axis, the axis and the radius.
    Cylinder {
        /// A point on the axis.
        origin: [f64; 3],
        /// The axis direction (any length).
        axis: [f64; 3],
        /// The radius.
        radius: f64,
    },
    /// A cone: its apex, its axis pointing into the cone and its half angle (radians).
    Cone {
        /// The apex.
        apex: [f64; 3],
        /// The axis direction from the apex into the cone (any length).
        axis: [f64; 3],
        /// The angle between the axis and each line of the cone (radians).
        half_angle: f64,
    },
    /// A sphere.
    Sphere {
        /// The centre.
        centre: [f64; 3],
        /// The radius.
        radius: f64,
    },
    /// A plane: revolved about any axis along its normal.
    Plane {
        /// A point on the plane.
        point: [f64; 3],
        /// Its normal (any length).
        normal: [f64; 3],
    },
    /// A torus: its centre, axis, ring (major) and tube (minor) radii.
    Torus {
        /// The centre of the ring.
        centre: [f64; 3],
        /// The axis direction (any length).
        axis: [f64; 3],
        /// The radius of the circle the tube's centre runs on.
        major: f64,
        /// The tube's radius.
        minor: f64,
    },
}

/// A piece of an axial section, in the plane ([`k::AxialPiece`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AxialPiece {
    /// A segment of a line of a cylinder or a cone.
    Line {
        /// Where it starts.
        start: [f64; 3],
        /// Where it ends.
        end: [f64; 3],
    },
    /// An arc, counter-clockwise about the plane's normal from `start` to `end`.
    Arc {
        /// The circle's centre.
        centre: [f64; 3],
        /// Where it starts.
        start: [f64; 3],
        /// Where it ends.
        end: [f64; 3],
    },
    /// A whole circle.
    Circle {
        /// The circle's centre.
        centre: [f64; 3],
        /// Its radius.
        radius: f64,
    },
}

fn vec([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn surface(s: &Revolved) -> KRevolved {
    match *s {
        Revolved::Cylinder {
            origin,
            axis,
            radius,
        } => KRevolved::Cylinder {
            origin: vec(origin),
            axis: vec(axis),
            radius,
        },
        Revolved::Cone {
            apex,
            axis,
            half_angle,
        } => KRevolved::Cone {
            apex: vec(apex),
            axis: vec(axis),
            half_angle,
        },
        Revolved::Sphere { centre, radius } => KRevolved::Sphere {
            centre: vec(centre),
            radius,
        },
        Revolved::Plane { point, normal } => KRevolved::Plane {
            point: vec(point),
            normal: vec(normal),
        },
        Revolved::Torus {
            centre,
            axis,
            major,
            minor,
        } => KRevolved::Torus {
            centre: vec(centre),
            axis: vec(axis),
            major,
            minor,
        },
    }
}

fn piece(p: KPiece) -> AxialPiece {
    match p {
        KPiece::Line { start, end } => AxialPiece::Line {
            start: start.to_array(),
            end: end.to_array(),
        },
        KPiece::Arc { centre, start, end } => AxialPiece::Arc {
            centre: centre.to_array(),
            start: start.to_array(),
            end: end.to_array(),
        },
        KPiece::Circle { centre, radius } => AxialPiece::Circle {
            centre: centre.to_array(),
            radius,
        },
    }
}

/// How far a line leaves the plane through `plane_origin` spanned by `plane_x` and `plane_y`:
/// `(tilt, offset)`, the line's unit direction's component along the plane's unit normal, and the height of `line_point` above the plane (the kernel's
/// [`k::line_plane_deviation`]). `None` for a number that is not finite, axes that do not span a
/// plane or a direction of no length.
#[must_use]
pub fn line_plane_deviation(
    plane_origin: [f64; 3],
    plane_x: [f64; 3],
    plane_y: [f64; 3],
    line_point: [f64; 3],
    line_dir: [f64; 3],
) -> Option<(f64, f64)> {
    k::line_plane_deviation(
        vec(plane_origin),
        vec(plane_x),
        vec(plane_y),
        vec(line_point),
        vec(line_dir),
    )
}

/// Gives the ends of section `pieces` within `gap` of each other one shared point, in place
/// (the kernel's [`k::weld_piece_ends`]): an arc's end when one is there, else where the first
/// two lines there that are not parallel meet, else the first end. Nothing moves for a `gap`
/// that is not finite and positive.
pub fn weld_piece_ends(pieces: &mut [AxialPiece], gap: f64) {
    let mut made: Vec<KPiece> = pieces.iter().map(|p| kpiece(*p)).collect();
    k::weld_piece_ends(&mut made, gap);
    for (out, p) in pieces.iter_mut().zip(made) {
        *out = piece(p);
    }
}

/// A section piece in the kernel's numbers.
fn kpiece(p: AxialPiece) -> KPiece {
    match p {
        AxialPiece::Line { start, end } => KPiece::Line {
            start: vec(start),
            end: vec(end),
        },
        AxialPiece::Arc { centre, start, end } => KPiece::Arc {
            centre: vec(centre),
            start: vec(start),
            end: vec(end),
        },
        AxialPiece::Circle { centre, radius } => KPiece::Circle {
            centre: vec(centre),
            radius,
        },
    }
}

/// The range `(lowest, highest)` of the speed across the plane spanned by `plane_x` and
/// `plane_y` of `points` on it, under the screw motion about the line through `axis_point` along
/// `axis_dir` rising `pitch` per turn (the kernel's [`k::screw_speed_range`]): a section on the
/// plane sweeps without passing back over itself while the speed keeps one sign over it. `None`
/// for a number that is not finite, axes that do not span a plane, a direction of no length or
/// no points.
#[must_use]
pub fn screw_speed_range(
    plane_x: [f64; 3],
    plane_y: [f64; 3],
    axis_point: [f64; 3],
    axis_dir: [f64; 3],
    pitch: f64,
    points: &[[f64; 3]],
) -> Option<(f64, f64)> {
    let points: Vec<Vec3> = points.iter().map(|&p| vec(p)).collect();
    k::screw_speed_range(
        vec(plane_x),
        vec(plane_y),
        vec(axis_point),
        vec(axis_dir),
        pitch,
        &points,
    )
}

/// How `points` lie about the line through `axis_point` along `axis_dir`, with `normals` of the
/// surfaces they lie on (the kernel's [`k::spread_about_axis`]): their least and greatest
/// distance from it, the widest turn about it with none of them in it, and the most a normal
/// leans along it. `None` for a number that is not finite, a direction of no length or no points.
#[must_use]
pub fn spread_about_axis(
    axis_point: [f64; 3],
    axis_dir: [f64; 3],
    points: &[[f64; 3]],
    normals: &[[f64; 3]],
) -> Option<AxisSpread> {
    let points: Vec<Vec3> = points.iter().map(|&p| vec(p)).collect();
    let normals: Vec<Vec3> = normals.iter().map(|&n| vec(n)).collect();
    k::spread_about_axis(vec(axis_point), vec(axis_dir), &points, &normals)
}

/// `count` points `radius` from the line through `axis_point` along `axis_dir`, at `level` along
/// it, evenly round it (the kernel's [`k::points_round_axis`]). `None` for a number that is not
/// finite or a direction of no length.
#[must_use]
pub fn points_round_axis(
    axis_point: [f64; 3],
    axis_dir: [f64; 3],
    level: f64,
    radius: f64,
    count: usize,
) -> Option<Vec<[f64; 3]>> {
    let points = k::points_round_axis(vec(axis_point), vec(axis_dir), level, radius, count)?;
    Some(points.into_iter().map(|p| [p.x, p.y, p.z]).collect())
}

/// Whether the plane through `plane_point` square to `plane_normal` holds the axis of `on`
/// within `tol` (the model's tolerance) wherever it passes `extent` (a box around the face), or
/// a sphere's centre (the kernel's [`k::holds_axis`]): whether [`axial_section`] sections the
/// face there.
#[must_use]
pub fn holds_axis(
    on: &Revolved,
    plane_point: [f64; 3],
    plane_normal: [f64; 3],
    extent: &[[f64; 3]],
    tol: f64,
) -> bool {
    let extent: Vec<Vec3> = extent.iter().map(|p| vec(*p)).collect();
    k::holds_axis(
        &surface(on),
        vec(plane_point),
        vec(plane_normal),
        &extent,
        tol,
    )
}

/// Whether the record surface `surface` is one of revolution about the line through `origin`
/// along `axis` (any length): a cylinder, cone, sphere or torus whose frame's z, or a placed
/// revolution whose axis mapped by its matrix, is that line (the axis its seam is a profile
/// about) within `tol` over `reach` either side of the origins (the kernel's
/// [`solidcore::eval::surface::turns_about`]). `false` for any other surface, one the kernel
/// does not take, and an axis of no length.
#[must_use]
pub fn turns_about(
    surface: &Surface,
    origin: [f64; 3],
    axis: [f64; 3],
    tol: f64,
    reach: f64,
) -> bool {
    solidcore_convert::surface(surface).is_ok_and(|surface| {
        solidcore::eval::surface::turns_about(&surface, vec(origin), vec(axis), tol, reach)
    })
}

/// The section of a face on `surface` by the plane through `plane_point` square to
/// `plane_normal`, when the plane holds the surface's axis within `tol` (the model's
/// tolerance) wherever it passes `extent` (a box around the face, [`holds_axis`]); `cuts` are where the face's boundary crosses the
/// plane, and `on_face` says whether a point of the surface is the face's (the kernel's
/// [`k::axial_section`]). `Ok(None)` when the plane does not hold the axis or a number is not
/// usable; `Ok(Some(vec![]))` when the plane misses the face.
///
/// # Errors
///
/// `on_face`'s error.
pub fn axial_section<E>(
    on: &Revolved,
    plane_point: [f64; 3],
    plane_normal: [f64; 3],
    extent: &[[f64; 3]],
    tol: f64,
    cuts: &[[f64; 3]],
    mut on_face: impl FnMut([f64; 3]) -> Result<bool, E>,
) -> Result<Option<Vec<AxialPiece>>, E> {
    let cuts: Vec<Vec3> = cuts.iter().map(|p| vec(*p)).collect();
    let extent: Vec<Vec3> = extent.iter().map(|p| vec(*p)).collect();
    let made = k::axial_section(
        &surface(on),
        vec(plane_point),
        vec(plane_normal),
        &extent,
        tol,
        &cuts,
        |p| on_face(p.to_array()),
    )?;
    Ok(made.map(|pieces| pieces.into_iter().map(piece).collect()))
}

/// A piece of a section with the indices into the cuts of the points each of its ends is made of.
pub type OwnedPiece = (AxialPiece, [Vec<usize>; 2]);

/// [`axial_section`], each piece with the indices into `cuts` of the points each of its two ends
/// `[start, end]` is made of ([`k::axial_section_owned`]): none for an end no cut made.
///
/// # Errors
///
/// `on_face`'s error.
pub fn axial_section_owned<E>(
    on: &Revolved,
    plane_point: [f64; 3],
    plane_normal: [f64; 3],
    extent: &[[f64; 3]],
    tol: f64,
    cuts: &[[f64; 3]],
    mut on_face: impl FnMut([f64; 3]) -> Result<bool, E>,
) -> Result<Option<Vec<OwnedPiece>>, E> {
    let cuts: Vec<Vec3> = cuts.iter().map(|p| vec(*p)).collect();
    let extent: Vec<Vec3> = extent.iter().map(|p| vec(*p)).collect();
    let made = k::axial_section_owned(
        &surface(on),
        vec(plane_point),
        vec(plane_normal),
        &extent,
        tol,
        &cuts,
        |p| on_face(p.to_array()),
    )?;
    Ok(made.map(|pieces| {
        pieces
            .into_iter()
            .map(|(p, ends)| (piece(p), ends))
            .collect()
    }))
}

/// The axis a set of faces share ([`k::CommonAxis`] in records' numbers), as [`common_axis`]
/// finds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CommonAxis {
    /// Every face is revolved about the line through `origin` along the unit `axis`; `by` is the
    /// face whose axis it is (an index into the faces passed).
    About {
        /// A point on the axis.
        origin: [f64; 3],
        /// The unit axis.
        axis: [f64; 3],
        /// The face that gave it.
        by: usize,
    },
    /// No face gives an axis: only planes and spheres.
    Undetermined,
    /// Face `face` is not revolved about the first axis tried, and no other face's axis holds
    /// every face.
    NotAbout {
        /// The face, as an index into the faces passed.
        face: usize,
    },
    /// Face `face` is no surface of revolution or plane (`None` passed for it).
    Unproved {
        /// The face, as an index into the faces passed.
        face: usize,
    },
}

/// The axis every face is revolved about within `tol` (the kernel's [`k::common_axis`]), each
/// face given by its surface (`None` for one that is no surface of revolution or plane) and the
/// corners of a box around it.
#[must_use]
pub fn common_axis(faces: &[(Option<Revolved>, Vec<[f64; 3]>)], tol: f64) -> CommonAxis {
    let mut surfaces = Vec::with_capacity(faces.len());
    for (face, (on, extent)) in faces.iter().enumerate() {
        let Some(on) = on else {
            return CommonAxis::Unproved { face };
        };
        surfaces.push((surface(on), extent.iter().map(|p| vec(*p)).collect()));
    }
    match k::common_axis(&surfaces, tol) {
        KCommonAxis::About { origin, axis, by } => CommonAxis::About {
            origin: origin.to_array(),
            axis: axis.to_array(),
            by,
        },
        KCommonAxis::Undetermined => CommonAxis::Undetermined,
        KCommonAxis::NotAbout { surface } => CommonAxis::NotAbout { face: surface },
    }
}

/// The axis a body is a whole solid of revolution about, as a point on it and its unit
/// direction: the [`common_axis`] of all of its `faces`, when they close (`closed`: no edge
/// bounds a face on one side only). Every face then lies on a surface turned about that axis or
/// on a plane square to it, and two such surfaces meet only in circles about it, so a closed
/// shell of them is whole about it: turning the body about that axis leaves the space it fills
/// as it was. `None` for a body turned only part of the way round (a half cylinder: the cut's
/// face is no surface about the axis), for an open sheet (it can stop short of a whole turn), and
/// for a body none of whose faces gives an axis.
#[must_use]
pub fn whole_revolution(
    faces: &[(Option<Revolved>, Vec<[f64; 3]>)],
    closed: bool,
    tol: f64,
) -> Option<([f64; 3], [f64; 3])> {
    if !closed || faces.is_empty() {
        return None;
    }
    match common_axis(faces, tol) {
        CommonAxis::About { origin, axis, .. } => Some((origin, axis)),
        CommonAxis::Undetermined | CommonAxis::NotAbout { .. } | CommonAxis::Unproved { .. } => {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{whole_revolution, Revolved};

    /// The corners of the box 40 x 40 x 20 round a cylinder of radius 20 about Z.
    fn corners() -> Vec<[f64; 3]> {
        let mut out = Vec::new();
        for x in [-20.0, 20.0] {
            for y in [-20.0, 20.0] {
                for z in [0.0, 20.0] {
                    out.push([x, y, z]);
                }
            }
        }
        out
    }

    fn plane(point: [f64; 3], normal: [f64; 3]) -> Revolved {
        Revolved::Plane { point, normal }
    }

    /// A cone's section starts at its apex though no cut is there, and that end is made of none;
    /// the end at the cut is made of that cut, by its place in the list, whatever lies near it.
    #[test]
    fn a_cones_apex_end_is_made_of_no_cut() {
        use super::axial_section_owned;
        let half_angle: f64 = 0.5;
        let cone = Revolved::Cone {
            apex: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            half_angle,
        };
        let cut = [5.463_024_898_437_905, 0.0, 10.0]; // 10 * tan(0.5)
        let plain = axial_section_owned::<()>(
            &cone,
            [0.0; 3],
            [0.0, 1.0, 0.0],
            &corners(),
            1e-6,
            &[cut],
            |_| Ok(true),
        )
        .unwrap()
        .unwrap();
        assert_eq!(plain.len(), 1, "{plain:?}");
        let mut plain_ends = plain[0].1.to_vec();
        plain_ends.sort();
        assert_eq!(
            plain_ends,
            vec![Vec::<usize>::new(), vec![0]],
            "the apex has no cut"
        );
        // A second cut a hair from the apex (an edge ending there): merged, but not the apex's owner.
        let near_apex = [1e-9, 0.0, 1e-9];
        let found = axial_section_owned::<()>(
            &cone,
            [0.0; 3],
            [0.0, 1.0, 0.0],
            &corners(),
            1e-6,
            &[cut, near_apex],
            |_| Ok(true),
        )
        .unwrap()
        .unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        let ends = &found[0].1;
        assert!(
            ends.iter().any(|e| e == &vec![0]),
            "the end at the cut: {ends:?}"
        );
        assert!(
            ends.iter().any(Vec::is_empty),
            "a cut within the tolerance of the apex does not own it: {ends:?}"
        );
    }

    /// A whole cylinder is whole about its axis; a half one (its cut a plane through the axis),
    /// an open tube, one with a spline face and planes alone are not.
    #[test]
    fn only_a_closed_body_turned_all_round_is_whole() {
        let ends = vec![
            (Some(plane([0.0, 0.0, 0.0], [0.0, 0.0, -1.0])), corners()),
            (Some(plane([0.0, 0.0, 20.0], [0.0, 0.0, 1.0])), corners()),
        ];
        let side = Revolved::Cylinder {
            origin: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            radius: 20.0,
        };
        let mut whole = vec![(Some(side), corners())];
        whole.extend(ends.iter().cloned());
        let found = whole_revolution(&whole, true, 1e-6);
        assert!(
            found.is_some_and(|(on, axis)| on[0].abs() < 1e-12
                && on[1].abs() < 1e-12
                && (axis[2].abs() - 1.0).abs() < 1e-12),
            "{found:?}"
        );
        assert_eq!(whole_revolution(&whole, false, 1e-6), None, "an open tube");

        let mut half = whole.clone();
        half.push((Some(plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0])), corners()));
        assert_eq!(whole_revolution(&half, true, 1e-6), None, "a half cylinder");

        let mut spline = whole.clone();
        spline.push((None, corners()));
        assert_eq!(whole_revolution(&spline, true, 1e-6), None, "a spline face");
        assert_eq!(whole_revolution(&ends, true, 1e-6), None, "planes only");
    }
}
