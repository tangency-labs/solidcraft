//! Evaluation of Split at Knot (`FeatureKind::SurfaceSplitAtKnot`,
//! `kernel::nets::split_at_parameter`): a B-spline face split along the line where one of its
//! parameters has a value. The pieces keep the face's name with the side of the line they are on.
//! The step after the feature ([`super::own_surface`]) then gives each piece the net over its own
//! part.

use super::net_edit::{NetRuns, net_runs};
use super::*;
use crate::{KnotDirection, NetMadeOn};
use kernel::nets::{NetDirection, ParameterSplitRefused};

/// The kernel's refusal as the design's error; stopped work is passed on as stopped.
fn refused(why: ParameterSplitRefused) -> DocError {
    match why {
        ParameterSplitRefused::Stopped(words) => DocError::Kernel(kernel::KernelError::Stopped(format!("Split at Knot: {words}"))),
        why => DocError::Invalid(format!("Split at Knot: {why} ({})", why.code())),
    }
}

/// The parameter of the face's net now that is `direction` of the net the split was made on.
fn along_now(direction: KnotDirection, made_on: &NetMadeOn, now: &NetMadeOn) -> Result<NetDirection> {
    match (direction, net_runs(made_on, now)) {
        (KnotDirection::U, Some(NetRuns::AsMade)) | (KnotDirection::V, Some(NetRuns::Transposed)) => Ok(NetDirection::U),
        (KnotDirection::V, Some(NetRuns::AsMade)) | (KnotDirection::U, Some(NetRuns::Transposed)) => Ok(NetDirection::V),
        (_, None) => Err(DocError::Invalid(
            "Split at Knot: can't tell the face's u from its v: the face was turned over since the split was made, or its net changed; \
             split the face again as it is (net_turned)"
                .into(),
        )),
    }
}

/// `SurfaceSplitAtKnot`: the face of `body` at the feature's pick split where its parameter
/// `direction` is `value`.
pub(super) fn eval(f: &Feature, st: &mut ModelState) -> Result<()> {
    let FeatureKind::SurfaceSplitAtKnot { body, face, direction, value, made_on } = &f.kind else {
        return Err(DocError::Invalid("Split at Knot: not a Split at Knot".into()));
    };
    let i = st.bodies.iter().position(|b| &b.name == body).ok_or_else(|| DocError::Unknown(format!("body `{body}`")))?;
    let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    let fi = crate::appearance::one_face_at(&mb, face.0)
        .map_err(|held| DocError::Invalid(format!("Split at Knot: {}", crate::appearance::one_face_problem(body, face.0, &held))))?;
    let net = kernel::nets::face_net(&mb.body, fi, usize::MAX).map_err(|why| refused(ParameterSplitRefused::Net(why)))?;
    let along = along_now(*direction, made_on, &NetMadeOn::of(&mb, fi, face.0, &net))?;
    let split = kernel::nets::split_at_parameter(&mb.body, fi, along, *value).map_err(refused)?;
    let sides = split.past.iter().map(|past| past.map(|past| if past { "+" } else { "-" }.to_string())).collect();
    let made = Traced::step(split.body, &[&mb.traced()]).with_pieces(sides);
    if let Some(slot) = st.bodies.get_mut(i) {
        *slot = mb.remade(made);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NetCounts, NetDirections, NetKnots};

    /// A split along u of a 1 x 3 net goes along v where the face is handed on with u and v swapped,
    /// and along u where a Rebuild traded the degrees of the same face; it is refused where the
    /// face's directions are not known to have been swapped.
    #[test]
    fn the_direction_follows_a_swapped_net() {
        let knots = |d: usize| [vec![0.0; d + 1], vec![1.0; d + 1]].concat();
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let net = |p: u32, q: u32, sense: bool, [u, v]: [Vec3; 2]| NetMadeOn {
            degree: NetCounts { u: p, v: q },
            count: NetCounts { u: p + 1, v: q + 1 },
            same_sense: Some(sense),
            knots: NetKnots { u: knots(p as usize), v: knots(q as usize) },
            runs: Some(NetDirections { u, v }),
        };
        let made_on = net(1, 3, true, [x, y]);
        assert_eq!(along_now(KnotDirection::U, &made_on, &net(1, 3, true, [x, y])), Ok(NetDirection::U));
        assert_eq!(along_now(KnotDirection::U, &made_on, &net(3, 1, false, [y, x])), Ok(NetDirection::V));
        assert_eq!(along_now(KnotDirection::V, &made_on, &net(3, 1, false, [y, x])), Ok(NetDirection::U));
        assert_eq!(along_now(KnotDirection::U, &made_on, &net(3, 1, true, [x, y])), Ok(NetDirection::U));
        let unread = NetMadeOn { runs: None, ..net(3, 1, false, [y, x]) };
        assert!(along_now(KnotDirection::U, &made_on, &unread).is_err());
    }

    /// Stopped work is the kernel's stop; a refusal is the design's input with its code.
    #[test]
    fn a_stopped_split_is_the_kernel_s_stop() {
        assert_eq!(
            refused(ParameterSplitRefused::Stopped("cancelled".into())),
            DocError::Kernel(kernel::KernelError::Stopped("Split at Knot: cancelled".into()))
        );
        let ends = refused(ParameterSplitRefused::Outside { ends: [0.0, 4.0] });
        assert!(matches!(&ends, DocError::Invalid(w) if w.contains("between 0 and 4") && w.contains("(knot_outside)")), "{ends:?}");
    }
}
