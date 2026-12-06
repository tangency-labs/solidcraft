//! solidcore's control nets ([`ControlNets`]): `solidcore_ops::surface_cvs::face_surface_net` on
//! the body's record, its answer copied into the interface's types.

use solidcore_ops::surface_cvs::{FaceNet as OpsNet, NetRefusal, face_surface_net};
use solidcraft_kernel_api::{ControlNets, FaceNet, NetRefused};

use super::Solidcore;
use crate::body::Body;

/// The interface's words for solidcore's refusal.
fn refused(r: NetRefusal) -> NetRefused {
    match r {
        NetRefusal::NoFace { face, faces } => NetRefused::NoFace { face, faces },
        NetRefusal::NotSpline { kind } => NetRefused::NotSpline { kind },
        NetRefusal::TooLarge { count, max } => NetRefused::TooLarge { count, max },
        NetRefusal::Trimmed => NetRefused::Trimmed,
        NetRefusal::Periodic => NetRefused::Periodic,
        NetRefusal::Unclamped => NetRefused::Unclamped,
        NetRefusal::Unreadable => NetRefused::Unreadable,
    }
}

/// solidcore's net as the interface's.
fn face_net(read: OpsNet) -> FaceNet {
    let editable = read.edit_refusal().map_or(Ok(()), |r| Err(refused(r)));
    let net = read.net;
    FaceNet {
        rational: read.rational,
        trimmed: read.trimmed,
        same_sense: read.same_sense,
        degree: net.degree,
        count: [net.rows, net.cols],
        knots: net.knots,
        clamped: net.clamped,
        periodic: net.periodic,
        domain: net.domain,
        points: net.points,
        weights: read.rational.then_some(net.weights),
        ties: net.ties.into_iter().map(|g| g.into_iter().map(|(i, j)| [i, j]).collect()).collect(),
        editable,
    }
}

impl ControlNets for Solidcore {
    fn face_net(&self, body: &Body, face: usize, max_points: usize) -> Result<FaceNet, NetRefused> {
        if body.is_mesh() {
            return Err(NetRefused::NoRecord);
        }
        // A panic in the kernel's reading is its internal error, logged by the guard: the face
        // reads as unreadable.
        let read = crate::guard("control net", || Ok(face_surface_net(body.record(), face, max_points))).map_err(|_| NetRefused::Unreadable)?;
        read.map(face_net).map_err(refused)
    }
}

#[cfg(test)]
mod tests {
    use solidcore_record::Vec3;
    use solidcraft_kernel_api::nets::MAX_NET_POINTS;
    use solidcraft_kernel_api::{ControlNets, NetRefused};

    use crate::backend::Solidcore;

    /// A box's faces are planes: each is refused by its kind, and a face past the six by its
    /// index; a mesh body has no exact face to read.
    #[test]
    fn a_box_face_is_no_spline_and_a_mesh_has_no_record() {
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0)).unwrap();
        assert_eq!(Solidcore.face_net(&b, 0, MAX_NET_POINTS), Err(NetRefused::NotSpline { kind: "plane" }));
        assert_eq!(Solidcore.face_net(&b, 6, MAX_NET_POINTS), Err(NetRefused::NoFace { face: 6, faces: 6 }));
        let points = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let mesh = crate::mesh_body(&points, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
        assert_eq!(Solidcore.face_net(&mesh, 0, MAX_NET_POINTS), Err(NetRefused::NoRecord));
    }
}
