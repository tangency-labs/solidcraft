//! Mirror of drawn 3D curves and points across a plane (#32686): copies that stay the mirror
//! images of what they were made from.

use std::collections::HashMap;

use cad_geom::constraint::{self, V};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;

use crate::model::{Result, Sketch, SketchError};
use crate::wire::Wire;
use crate::wire_blend::WireBlend;
use crate::wire_solve::{MEET, PlaneOf, WireConstraintKind, WirePoint};

impl Sketch {
    /// Copy the drawn 3D curves and points `ids` to their mirror images across `plane`, each copy
    /// of its source's kind and with its attributes. The 3D constraints added hold every defining
    /// point and its copy symmetric; a point on the plane is held there, its copy joined to it.
    /// A blend that follows its curves is mirrored with both of them, and follows their copies.
    /// Returns the copies, in order, and the constraints. A refusal may leave the sketch partly
    /// changed: mirror in an edit that is dropped then.
    pub fn mirror_wires(&mut self, ids: &[String], plane: &PlaneOf) -> Result<(Vec<String>, Vec<String>)> {
        let refuse = |why: String| Err(SketchError::Invalid(why));
        let Some((origin, normal)) = plane.frame() else { return refuse("the mirror plane is not resolved yet".into()) };
        let image = |p: Vec3| {
            let V { x, y, z } = constraint::across_plane::<f64>(V::of(p.into()), V::of(origin.into()), V::of(normal.into()));
            Vec3::new(x, y, z)
        };
        let mut copies: HashMap<&str, String> = HashMap::new();
        let (mut made, mut kinds, mut blends) = (Vec::new(), Vec::new(), Vec::new());
        for id in ids {
            if copies.contains_key(id.as_str()) {
                continue;
            }
            let source = self.wire_index(id).and_then(|i| self.wires.get(i)).cloned().ok_or_else(|| SketchError::Unknown(id.clone()))?;
            if source.link.is_some() || source.fit.is_empty() || source.ink_diameter.is_some() {
                return refuse(format!("`{id}` is not a curve or point drawn in 3D"));
            }
            let fit: Vec<Vec3> = source.fit.iter().map(|p| image(*p)).collect();
            let on_plane: Vec<bool> = source.fit.iter().zip(&fit).map(|(p, q)| p.dist(*q) < MEET).collect();
            if on_plane.iter().all(|on| *on) {
                return refuse(format!("`{id}` lies on the mirror plane, so it is its own mirror image"));
            }
            let copy = match (&source.arc, source.control) {
                (Some(_), _) => self.add_drawn_arc_in(&fit, source.space)?,
                (None, Some(control)) => self.add_drawn_control_in(&fit, control.degree, source.space)?,
                (None, None) => self.add_drawn_wire_in(&fit, source.space)?,
            };
            // One that no longer follows its curves is a spline like any other.
            match source.blend.clone().filter(|_| self.is_following_blend(id)) {
                Some(link) => blends.push((copy.clone(), link)),
                None => {
                    for (index, on) in on_plane.into_iter().enumerate() {
                        let (a, b) = (WirePoint { wire: id.clone(), index }, WirePoint { wire: copy.clone(), index });
                        if on {
                            kinds.push(WireConstraintKind::OnPlane { p: a.clone(), plane: plane.clone() });
                            kinds.push(WireConstraintKind::Coincident { a, b });
                        } else {
                            kinds.push(WireConstraintKind::Symmetric { a, b, plane: plane.clone() });
                        }
                    }
                }
            }
            // The curve as drawn, with every other attribute of its source.
            if let Some(w) = self.wires.pop() {
                self.wires.push(Wire { id: w.id, pts: w.pts, fit: w.fit, arc: w.arc, control: w.control, exact: w.exact, blend: None, ..source });
            }
            copies.insert(id, copy.clone());
            made.push(copy);
        }
        for (copy, link) in blends {
            let (Some(a), Some(b)) = (copies.get(link.a.as_str()), copies.get(link.b.as_str())) else {
                return refuse(format!("the blend curve `{}` follows `{}` and `{}`: mirror them with it", link.wire, link.a, link.b));
            };
            let link = WireBlend { wire: copy.clone(), a: a.clone(), b: b.clone(), ..link };
            if let Some(w) = self.wire_index(&copy).and_then(|i| self.wires.get_mut(i)) {
                w.blend = Some(link);
            }
        }
        let constraints = kinds.into_iter().map(|kind| self.add_wire_constraint(kind)).collect::<Result<Vec<String>>>()?;
        Ok((made, constraints))
    }
}
