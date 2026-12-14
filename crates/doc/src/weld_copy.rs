//! A weld copied moved or mirrored, onto the same or other parts (#24180 W59, `weld.copy`).
//!
//! The copy keeps the weld's settings. Each pick's point is moved (or mirrored) and its part
//! renamed as asked; the face or edge it names is then found again on that part where the point
//! lands, within the weld tolerance, by the exact geometry. A fixed point is moved alone. What a
//! pick kept to find itself again after its part changed (its persistent name, its distances from
//! two edges) and a spot's id from another system are left off: the copy names its picks the
//! first time it follows its parts, and an id names one spot only.

use std::collections::BTreeMap;

use solidcraft_kernel::Body;

use crate::ModelState;
use crate::weld::WeldSettings;
use crate::weld_build::TOUCH;

/// How a copy is placed: moved by an offset, or mirrored about the plane through a point square
/// to a normal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Placing {
    Offset([f64; 3]),
    Mirror { point: [f64; 3], normal: [f64; 3] },
}

impl Placing {
    /// `p` placed. A mirror's normal is taken as a direction: its length does not matter.
    fn place(&self, p: [f64; 3]) -> [f64; 3] {
        match *self {
            Placing::Offset(d) => std::array::from_fn(|i| p[i] + d[i]),
            Placing::Mirror { point, normal } => {
                let length = (0..3).map(|i| normal[i] * normal[i]).sum::<f64>().sqrt();
                let n: [f64; 3] = std::array::from_fn(|i| normal[i] / length);
                let off: f64 = (0..3).map(|i| (p[i] - point[i]) * n[i]).sum();
                std::array::from_fn(|i| p[i] - 2.0 * off * n[i])
            }
        }
    }

    /// Why it cannot place anything: a number that is not finite, a mirror normal of no length.
    fn refusal(&self) -> Option<&'static str> {
        let finite = |v: &[f64; 3]| v.iter().all(|x| x.is_finite());
        match self {
            Placing::Offset(d) if !finite(d) => Some("the offset is not three finite numbers"),
            Placing::Mirror { point, normal } if !finite(point) || !finite(normal) => Some("the mirror plane is not given in finite numbers"),
            Placing::Mirror { normal, .. } if normal.iter().all(|x| x.abs() < 1e-12) => Some("the mirror plane's normal has no length"),
            _ => None,
        }
    }
}

/// `settings` copied placed by `placing`, its parts renamed by `parts` (a part not named keeps its
/// name), each face and edge pick found again on its part in `state`.
///
/// # Errors
/// The placing refused, a part that is not in `state` or not exact, a pick with no point to find
/// it again by, a point that lands on no face or edge of its part.
pub fn copied(settings: &WeldSettings, parts: &BTreeMap<String, String>, placing: Placing, state: &ModelState) -> Result<WeldSettings, String> {
    if let Some(why) = placing.refusal() {
        return Err(why.into());
    }
    let mut copy = settings.clone();
    for (group, picks) in &mut copy.picks {
        for pick in picks.iter_mut() {
            pick.name = None;
            pick.from_edges = None;
            pick.source = None;
            pick.point = pick.point.map(|p| placing.place(p));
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
                    let q = placing.place(q);
                    pick.edge = Some(q);
                    pick.index = Some(edge_at(&body.body, q).ok_or_else(|| format!("a `{group}` pick lands on no edge of {name}"))?);
                }
                (None, Some(q)) => {
                    let q = placing.place(q);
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

/// The edge of `body` nearest `q`, within the weld tolerance.
fn edge_at(body: &Body, q: [f64; 3]) -> Option<usize> {
    (0..body.edge_count())
        .filter_map(|e| solidcraft_kernel::picks::edge_distance(body, e, q.into()).ok().flatten().map(|d| (e, d)))
        .filter(|&(_, d)| d <= TOUCH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(e, _)| e)
}
