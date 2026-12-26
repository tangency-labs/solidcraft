use super::*;
use cad_geom::{frame::z_frame, vector};

#[derive(Clone, Copy, Debug)]
pub(super) struct Plane {
    pub(super) o: Vec3,
    pub(super) x: Vec3,
    pub(super) z: Vec3,
}
impl Plane {
    pub(super) fn y(self) -> Vec3 {
        vector::cross(self.z.into(), self.x.into()).into()
    }
    fn plane(self) -> cad_values::Plane {
        cad_values::Plane { origin: self.o, x: self.x, y: self.y() }
    }
    pub(super) fn data(self) -> ([f64; 3], [f64; 3], [f64; 3]) {
        let coords = |v: Vec3| [v.x, v.y, v.z];
        (coords(self.o), coords(self.z), coords(self.x))
    }
    pub(super) fn of(o: Vec3, z: Vec3, x: Option<Vec3>) -> Result<Self> {
        let (_, normal) = vector::length_and_unit(z.into()).ok_or("zero frame normal")?;
        let x = x.unwrap_or_else(|| if normal[0].abs() > 0.999 { Vec3::Y } else { Vec3::X });
        let [x, _, z] = z_frame(normal, Some(x.into())).map_err(|_| "parallel frame axes")?;
        Ok(Self { o, z: z.into(), x: x.into() })
    }
    pub(super) fn face(p: Vec3, z: Vec3) -> Self {
        let x = if z.x.abs() > 0.99999999 {
            Vec3::Y * z.x.signum()
        } else if z.y > 0.99999999 {
            -Vec3::X
        } else {
            Vec3::X
        };
        let o = z * vector::dot(p.into(), z.into());
        Self::of(o, z, Some(x)).unwrap_or(Self { o, x, z })
    }
    pub(super) fn position(self, v: &[f64]) -> Result<Vec3> {
        let p = self.plane();
        let xy = if let [x, y] = v { Vec2::new(*x, *y) } else { p.to_local(vec3(v)?) };
        Ok(p.to_world(xy))
    }
    pub(super) fn spin(self, axis: Vec3, radians: f64) -> Self {
        let rotate = |v| cad_geom::path::rotate_about(v, Vec3::ZERO, axis, radians);
        Self { o: rotate(self.o), x: rotate(self.x), z: rotate(self.z) }
    }
}
fn base(name: &str) -> Option<Plane> {
    let z = match name {
        "xy" => Vec3::Z,
        "xz" => -Vec3::Y,
        "yz" => Vec3::X,
        _ => return None,
    };
    Some(Plane::face(Vec3::ZERO, z))
}
impl Context<'_> {
    pub(super) fn plane(&mut self, doc: &Document, id: ExprId) -> Result<Plane> {
        let name = self.text(id);
        if let Some(p) = base(name).or_else(|| self.faces.get(name).copied()) {
            return Ok(p);
        }
        if let Some(set) = self.named.get(name) {
            let [p] = set.as_slice() else { return Err("select one frame with an index".into()) };
            return Ok(*p);
        }
        if let ExprKind::Index { base, index } = self.kind(id)? {
            let index = self.eval.scalar(*index)?;
            if index.fract() != 0. || index < 0. {
                return Err("invalid frame index".into());
            }
            return self.named.get(self.text(*base)).and_then(|s| s.get(index as usize)).copied().ok_or_else(|| "frame index out of range".into());
        }
        if matches!(self.kind(id)?, ExprKind::Member { .. }) || self.call(id).is_ok_and(|(name, _)| name.contains('.')) {
            let (point, normal) = part_step::plane(doc, self.src, self.file, id, self.stock.ok_or("face needs stock")?)?;
            let p = Plane::face(point, normal);
            self.faces.insert(name.to_owned(), p);
            return Ok(p);
        }
        let (op, args) = self.call(id).map_err(|_| format!("unknown sketch or frame support {name}"))?;
        if let Some(mut p) = base(op) {
            validate(args, 1, &[])?;
            p.o = p.z * self.eval.length(args[0].value)?;
            return Ok(p);
        }
        if op == "mid" {
            validate(args, 2, &[])?;
            let a = self.plane(doc, args[0].value)?;
            let mut b = self.plane(doc, args[1].value)?;
            if vector::dot(a.z.into(), b.z.into()).abs() < 1. - 1e-9 {
                return Err("mid needs parallel planes".into());
            }
            if vector::distance_along(b.o.into(), a.o.into(), b.z.into()) < 0. {
                b.z = -b.z;
            }
            return Ok(Plane::face((a.o + b.o) * 0.5, b.z));
        }
        Err(format!("unsupported support {name}"))
    }
    fn hole_axes(&self, id: ExprId, out: &mut Vec<Plane>) -> Result<()> {
        if let ExprKind::Binary { left, op, right } = self.kind(id)?
            && op == "+"
        {
            self.hole_axes(*left, out)?;
            return self.hole_axes(*right, out);
        }
        let set = self.axes.get(self.text(id)).ok_or("unknown hole axis")?;
        if out.len() + set.len() > 4096 {
            return Err("too many axes".into());
        }
        out.extend_from_slice(set);
        Ok(())
    }
    pub(super) fn frame_set(&mut self, doc: &Document, id: ExprId, depth: usize) -> Result<Vec<Plane>> {
        if depth > 16 {
            return Err("too many nested frame generators".into());
        }
        let (op, a) = self.call(id)?;
        let x = arg(a, "x").map(|i| self.eval.direction(i).map(Vec3::from)).transpose()?;
        match op {
            "place" if arg(a, "origin").is_some() => {
                validate(a, 0, &["origin", "z", "x"])?;
                let o = vec3(&self.eval.point(need(a, "origin")?)?)?;
                let z = self.eval.direction(need(a, "z")?)?.into();
                Ok(vec![Plane::of(o, z, x)?])
            }
            "place" => {
                validate(a, 1, &["at", "x"])?;
                let p = self.plane(doc, a[0].value)?;
                let o = p.position(&self.eval.point(need(a, "at")?)?)?;
                Ok(vec![Plane::of(o, p.z, x.or(Some(p.x)))?])
            }
            "axis" => {
                validate(a, 1, &["at", "x"])?;
                let p = self.plane(doc, need(a, "at")?)?;
                let mut axes = Vec::new();
                let at = self.text(need(a, "at")?);
                if at.strip_suffix(".end").or_else(|| at.strip_suffix(".start")) == Some(self.text(a[0].value)) && self.axes.contains_key(at) {
                    axes.extend_from_slice(&self.axes[at]);
                } else {
                    self.hole_axes(a[0].value, &mut axes)?;
                }
                axes.into_iter()
                    .map(|axis| {
                        let den = vector::dot(axis.z.into(), p.z.into());
                        if den.abs() < 1e-10 {
                            return Err("axis is parallel to plane".into());
                        }
                        let at = p.plane().intersect_ray(axis.o, axis.z).ok_or("axis misses plane")?;
                        Plane::of(at, axis.z * den.signum(), x.or(Some(p.x)))
                    })
                    .collect()
            }
            "spin" => {
                validate(a, 1, &["about", "count", "step"])?;
                let seeds = self.frame_set(doc, a[0].value, depth + 1)?;
                let n = self.count(need(a, "count")?)?;
                if seeds.len() * n > 4096 {
                    return Err("too many rotated frames".into());
                }
                let angle = arg(a, "step").map(|i| self.eval.in_unit(i, "rad")).transpose()?.unwrap_or(std::f64::consts::TAU / n as f64);
                let axis = match self.text(need(a, "about")?) {
                    "x" => Vec3::X,
                    "y" => Vec3::Y,
                    "z" => Vec3::Z,
                    _ => return Err("expected x, y or z".into()),
                };
                Ok((0..n).flat_map(|i| seeds.iter().map(move |p| p.spin(axis, angle * i as f64))).collect())
            }
            _ => Err(format!("unsupported frame {op}")),
        }
    }
    pub(super) fn face(&mut self, name: &str, label: &str, o: Vec3, z: Vec3) {
        let p = Plane::face(o, z);
        if !label.is_empty() {
            self.faces.insert(format!("{name}.{label}"), p);
        }
        let key = match (z.x, z.y, z.z) {
            (1., _, _) => "right",
            (-1., _, _) => "left",
            (_, 1., _) => "back",
            (_, -1., _) => "front",
            (_, _, 1.) => "top",
            (_, _, -1.) => "bottom",
            _ => return,
        };
        self.faces.insert(format!("{name}.{key}"), p);
    }
}
