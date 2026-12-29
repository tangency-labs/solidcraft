//! How a sweep's profile turns along its path, for the kernel ([`turn`]): the stored orientation,
//! and for Square to Faces ([`crate::SweepOrientation::Faces`]) the stations the kernel finds on
//! the faces the path lies on.

use std::collections::BTreeMap;

use kernel::{PathSeg, PointPath};
use solidcraft_kernel as kernel;

use super::{ModelState, Value, edge_path_body, val};
use crate::expr::Kind;
use crate::{DocError, Document, Expr, Result, SweepFaces, SweepOrientation};

/// The path a sweep follows, as its kernel call takes it.
#[derive(Clone, Copy)]
pub(crate) enum PathOn<'a> {
    Segs(&'a [PathSeg]),
    Points(&'a PointPath),
}

/// A sweep's turn along one path ([`kernel::SweepOptions`]' `orientation`, `lean` and `twist`).
#[derive(Clone, Debug)]
pub(crate) struct Turn {
    pub orientation: kernel::SweepOrientation,
    pub lean: f64,
    pub twist: f64,
}

/// The turn of a sweep of component `comp` along `path`, with its `twist` over the whole path.
pub(crate) fn turn(
    doc: &Document,
    st: &ModelState,
    vals: &BTreeMap<String, Value>,
    comp: u64,
    orientation: &SweepOrientation,
    twist: Option<&Expr>,
    path: PathOn,
) -> Result<Turn> {
    let angle = |e: Option<&Expr>| e.map_or(Ok(0.0), |e| val(vals, e, Kind::Angle));
    let twist = angle(twist)?;
    let plain = |orientation| Ok(Turn { orientation, lean: 0.0, twist });
    match orientation {
        SweepOrientation::Perpendicular => plain(kernel::SweepOrientation::Perpendicular),
        SweepOrientation::Parallel => plain(kernel::SweepOrientation::Parallel),
        SweepOrientation::Direction(d) => plain(kernel::SweepOrientation::Direction(d.0)),
        SweepOrientation::Faces(on) => {
            // Refused before the faces are measured: the stations would follow such a twist.
            if !(twist.abs() <= kernel::SweepOptions::MAX_TWIST) {
                return Err(DocError::Invalid("the sweep's twist must be within four turns".into()));
            }
            Ok(Turn { orientation: on_faces(doc, st, comp, on, twist, path)?, lean: angle(on.angle.as_ref())?, twist })
        }
    }
}

/// The kernel's orientation for the faces `on` names, each pick on the one face it is on, read
/// where the feature sees their body (its component's frame).
fn on_faces(doc: &Document, st: &ModelState, comp: u64, on: &SweepFaces, twist: f64, path: PathOn) -> Result<kernel::SweepOrientation> {
    let body = edge_path_body(doc, st, comp, &on.body)?;
    if body.body.is_mesh() {
        return Err(DocError::Invalid(format!("the sweep can't be square to faces of `{}`: it is a mesh, which has no exact faces", on.body)));
    }
    let mut faces: Vec<usize> = Vec::new();
    for pick in &on.faces {
        let face = crate::appearance::one_face_at(&body, pick.0)
            .map_err(|held| DocError::Invalid(format!("the faces of the sweep: {}", crate::appearance::one_face_problem(&on.body, pick.0, &held))))?;
        if !faces.contains(&face) {
            faces.push(face);
        }
    }
    if faces.is_empty() {
        return Err(DocError::Invalid("pick the faces the sweep's path lies on".into()));
    }
    Ok(match path {
        PathOn::Segs(segs) => kernel::sweep_over_faces(&body.body, &faces, segs, twist)?,
        PathOn::Points(path) => kernel::sweep_over_faces_point_path(&body.body, &faces, path, twist)?,
    })
}
