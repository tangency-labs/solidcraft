//! A weld copied moved or mirrored, onto the same or other parts (#24180 W59, `weld.copy`).
//!
//! The copy keeps the weld's settings and starts from where the weld is now: its picks are first
//! found again on the current parts by their names ([`crate::weld_follow::follow_picks`]; nothing
//! is written back to the weld). Each pick's point is then moved (or mirrored) and its part
//! renamed as asked; the face or edge it names is found again on that part where the point lands,
//! within the weld tolerance, by the exact geometry. A fixed point is moved alone. What a
//! pick kept to find itself again after its part changed (its persistent name, its distances from
//! two edges) and a spot's id from another system are left off: the copy names its picks the
//! first time it follows its parts, and an id names one spot only.

use std::collections::BTreeMap;

use solidcraft_kernel::Body;

use cad_geom::symmetry::MirrorPlane;

use crate::weld::WeldSettings;
use crate::weld_build::TOUCH;
use crate::weld_follow::{WeldStatus, follow_picks};
use crate::{ModelBody, ModelState};

/// How a copy is placed: moved by an offset, or mirrored about the plane through a point square
/// to a normal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Placing {
    Offset([f64; 3]),
    Mirror { point: [f64; 3], normal: [f64; 3] },
}

impl Placing {
    /// `p` placed, by the kernel's move and solidcore's mirror plane. A mirror's normal is taken
    /// as a direction: its length does not matter. `None` for a normal of no length.
    fn place(&self, p: [f64; 3]) -> Option<[f64; 3]> {
        match *self {
            Placing::Offset(d) => Some(solidcraft_kernel::affine::translated_point(p, d)),
            Placing::Mirror { point, normal } => MirrorPlane::through(point.into(), normal.into()).map(|plane| plane.reflect(p.into()).into()),
        }
    }

    /// Whether it leaves every point where it is: no offset at all.
    fn in_place(&self) -> bool {
        matches!(self, Placing::Offset(d) if d.iter().all(|x| *x == 0.0))
    }

    /// Why it cannot place anything: a number that is not finite, a mirror normal of no length.
    fn refusal(&self) -> Option<&'static str> {
        let finite = |v: &[f64; 3]| v.iter().all(|x| x.is_finite());
        match self {
            Placing::Offset(d) if !finite(d) => Some("the offset is not three finite numbers"),
            Placing::Mirror { point, normal } if !finite(point) || !finite(normal) => Some("the mirror plane is not given in finite numbers"),
            Placing::Mirror { point, normal } if MirrorPlane::through((*point).into(), (*normal).into()).is_none() => {
                Some("the mirror plane's normal has no length")
            }
            _ => None,
        }
    }
}

/// `settings` copied placed by `placing`, its parts renamed by `parts` (a part not named keeps its
/// name), each face and edge pick found again on its part in `state`. The weld's picks are first
/// followed to where its parts are now in `state`.
///
/// # Errors
/// The placing refused, the weld's picks not found on the current parts, a copy that leaves every
/// pick where it is (no offset and no part renamed: it would weld the joint twice), a part that
/// is not in `state` or not exact, a pick with no point to find it again by, a point that lands on
/// no face or edge of its part.
pub fn copied(settings: &WeldSettings, parts: &BTreeMap<String, String>, placing: Placing, state: &ModelState) -> Result<WeldSettings, String> {
    if let Some(why) = placing.refusal() {
        return Err(why.into());
    }
    let current: Vec<&ModelBody> = state.bodies.iter().collect();
    let mut copy =
        follow_picks(settings, &current).map_err(|status| format!("the weld is not where its picks were made: {}", not_followed(status)))?;
    let renamed = copy.picks.values().flatten().filter_map(|p| p.body.as_ref()).any(|b| parts.get(b).is_some_and(|to| to != b));
    if placing.in_place() && !renamed {
        return Err("a copy in place on its own parts welds the joint twice: give an offset, a mirror plane or other parts".into());
    }
    let place = |p: [f64; 3]| placing.place(p).ok_or_else(|| String::from("the mirror plane's normal has no length"));
    for (group, picks) in &mut copy.picks {
        for pick in picks.iter_mut() {
            pick.name = None;
            pick.from_edges = None;
            pick.source = None;
            pick.point = pick.point.map(place).transpose()?;
            let Some(old) = pick.body.clone() else {
                continue;
            };
            let name = parts.get(&old).cloned().unwrap_or(old);
            let body = state.body(&name).ok_or_else(|| format!("the part {name} is not in the design"))?;
            if body.body.is_mesh() {
                return Err(format!("the part {name} is a mesh: a weld is copied onto exact parts"));
            }
            match (pick.edge, pick.face) {
                (Some(q), _) => {
                    let q = place(q)?;
                    pick.edge = Some(q);
                    pick.index = Some(edge_at(&body.body, q).ok_or_else(|| format!("a `{group}` pick lands on no edge of {name}"))?);
                }
                (None, Some(q)) => {
                    let q = place(q)?;
                    pick.face = Some(q);
                    let face = body.body.face_within(q.into(), TOUCH).ok().flatten();
                    pick.index = Some(face.ok_or_else(|| format!("a `{group}` pick lands on no face of {name}"))?);
                }
                (None, None) => return Err(format!("a `{group}` pick has no point to find it again by on {name}")),
            }
            pick.body = Some(name);
        }
    }
    copy.validate()?;
    Ok(copy)
}

/// Why a weld's picks were not followed, in the follower's words.
fn not_followed(status: WeldStatus) -> String {
    match status {
        WeldStatus::Lost(why) | WeldStatus::Failed(why) | WeldStatus::Suppressed(why) => why,
        WeldStatus::Ambiguous { why, .. } | WeldStatus::NoLongerFits { why, .. } => why,
        WeldStatus::Built => "it does not build".into(),
    }
}

/// The edge of `body` nearest `q`, within the weld tolerance.
fn edge_at(body: &Body, q: [f64; 3]) -> Option<usize> {
    (0..body.edge_count())
        .filter_map(|e| solidcraft_kernel::picks::edge_distance(body, e, q.into()).ok().flatten().map(|d| (e, d)))
        .filter(|&(_, d)| d <= TOUCH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(e, _)| e)
}
