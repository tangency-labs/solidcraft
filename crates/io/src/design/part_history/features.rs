use super::*;
use cad_geom::{constraint::frame_point, vector};
use solidcraft_doc::{AxisRef, Dir, Direction, Extent, ExtrudeConvention, HoleKind, LoftSection, RevolveConvention, dir_expr};
use solidcraft_doc::{PathEntry, SweepRail};
use solidcraft_sketch::{Sketch, WireSpace};

pub(super) fn positive(x: f64) -> Result<f64> {
    if x > 0. && x.is_finite() { Ok(x) } else { Err("expected a positive length".into()) }
}
pub(super) fn mm(x: f64) -> solidcraft_doc::Expr {
    format!("{x} mm").into()
}
fn degrees(a: f64) -> solidcraft_doc::Expr {
    format!("{} deg", a.to_degrees()).into()
}

impl Context<'_> {
    pub(super) fn drawing(&self, id: ExprId) -> Result<Drawing> {
        let name = self.text(id);
        self.sketches.get(name).cloned().ok_or_else(|| format!("expected a sketch, got {name}"))
    }
    pub(super) fn solid(&mut self, doc: &mut Document, name: &str, op: &str, a: &[Argument]) -> Result<()> {
        let cut = op == "cut";
        let operation = if cut {
            if self.stock.is_none() {
                return Err("cut requires a solid".into());
            }
            if self.flag(a, "outside")? { Operation::Intersect } else { Operation::Cut }
        } else if self.stock.is_some() {
            Operation::Join
        } else {
            Operation::NewBody
        };
        let mut support = None;
        let kind = if let Some(id) = arg(a, "wrap") {
            if !matches!(op, "cut" | "extrude") {
                return Err("wrap requires an extrude or cut".into());
            }
            let height = if cut {
                validate(a, 1, &["wrap", "depth"])?;
                need(a, "depth")?
            } else {
                validate(a, 2, &["wrap"])?;
                a[1].value
            };
            let stock = self.stock.ok_or("wrap requires a body")?;
            let (face, identity) = part_step::wrap_face(doc, self.src, self.file, id, stock)?;
            support = Some(identity);
            let d = self.drawing(a[0].value)?;
            FeatureKind::Emboss {
                sketch: d.id,
                profiles: d.profiles,
                depth: mm(positive(self.eval.length(height)?)?),
                deboss: cut,
                face: Some(face),
                targets: vec![],
                target_features: vec![],
                offset_x: None,
                offset_y: None,
                angle: None,
            }
        } else if op == "loft" || cut && arg(a, "loft").is_some() {
            self.loft(doc, name, cut, operation, a)?
        } else if op == "revolve" || (cut && arg(a, "axis").is_some()) {
            validate(a, 1, if cut { &["axis", "angle", "at", "outside"] } else { &["axis", "angle", "at"] })?;
            let d = self.drawing(a[0].value)?;
            let (dir, normal) = match self.text(need(a, "axis")?) {
                "x" => (d.plane.x, d.plane.y()),
                "y" => (d.plane.y(), d.plane.x),
                _ => return Err("revolve needs sketch x or y".into()),
            };
            let at = arg(a, "at").map(|i| self.eval.length(i)).transpose()?.unwrap_or(0.);
            let axis = AxisRef::Line { origin: point(d.plane.o + normal * at), dir: Dir(dir) };
            let angle = arg(a, "angle").map(|i| self.eval.in_unit(i, "rad")).transpose()?.unwrap_or(std::f64::consts::TAU);
            FeatureKind::Revolve {
                sketch: d.id,
                profiles: d.profiles,
                axis,
                angle: degrees(angle),
                operation,
                targets: vec![],
                target_features: vec![],
                angle2: None,
                symmetric: false,
                convention: RevolveConvention::SketchNormal,
                join_profile_arcs: false,
                join_profile_curves: false,
                to: None,
                to_ref: None,
            }
        } else {
            self.extrusion(doc, name, cut, operation, a)?
        };
        let id = doc.add_feature(kind, Some(name)).map_err(|e| e.to_string())?;
        if let Some(identity) = support {
            doc.feature_mut(id).ok_or("missing emboss feature")?.face_names = vec![identity];
        }
        Ok(())
    }
    fn extrusion(&mut self, doc: &Document, name: &str, cut: bool, operation: Operation, a: &[Argument]) -> Result<FeatureKind> {
        let to = arg(a, "to");
        let height = if cut {
            validate(a, 1, &["depth", "both", "from", "outside", "draft"])?;
            arg(a, "depth")
        } else if to.is_some() {
            validate(a, 1, &["to", "down"])?;
            None
        } else {
            validate(a, 2, &["down", "both", "from", "draft"])?;
            Some(a[1].value)
        };
        let d = self.drawing(a[0].value)?;
        let plane = d.plane;
        let through_all = cut && height.is_none();
        let negative = cut || self.flag(a, "down")?;
        let both = self.flag(a, "both")? || through_all && !plane_on_face(self, a[0].value);
        if both && self.flag(a, "down")? {
            return Err("cannot combine down and both".into());
        }
        let direction = if both {
            Direction::Symmetric
        } else if negative {
            Direction::Negative
        } else {
            Direction::Positive
        };
        let sign = if negative && !both { -1. } else { 1. };
        let offset = arg(a, "from").map(|i| self.eval.length(i)).transpose()?.unwrap_or(0.) * sign;
        let length = if let Some(id) = to {
            let p = self.plane(doc, id)?;
            if vector::dot(p.z.into(), plane.z.into()).abs() < 1. - 1e-10 {
                return Err("to requires a parallel face".into());
            }
            positive(vector::distance_along(p.o.into(), plane.o.into(), plane.z.into()) * sign)?
        } else if let Some(id) = height {
            positive(self.eval.length(id)?)?
        } else {
            1.
        };
        let taper = arg(a, "draft").map(|i| self.eval.in_unit(i, "rad").map(|v| degrees(-v))).transpose()?;
        let z: Vec3 = vector::scaled(plane.z.into(), sign).into();
        let start = plane.o + Vec3::from(vector::scaled(plane.z.into(), offset - if both { sign * length / 2. } else { 0. }));
        if !through_all {
            if !cut {
                self.face(name, "start", start, -z);
            }
            self.face(name, if cut { "floor" } else { "end" }, start + z * length, if cut { -z } else { z });
        }
        if d.rectangular && taper.is_none() {
            let (lo, hi) = d.bounds;
            for (axis, u, v) in [(plane.x, lo.x, hi.x), (plane.y(), lo.y, hi.y)] {
                let outward = if cut { -axis } else { axis };
                self.face(name, "", plane.o + axis * u, -outward);
                self.face(name, "", plane.o + axis * v, outward);
            }
        }
        if !d.polygon.is_empty() && taper.is_none() {
            // Indices belong to the authored polygon, including clockwise loops.
            let ring = cad_geom::ring::Ring::new(d.polygon);
            let sign = ring.signed_area().signum() * if cut { 1. } else { -1. };
            for (index, (&a, &b)) in ring.edges().enumerate() {
                let n = cad_geom::sketch::line_direction(a, b).ok_or("empty polygon edge")?.perp() * sign;
                let o = frame_point(plane.o.into(), plane.x.into(), plane.y().into(), [a.x, a.y]).into();
                let normal = frame_point([0.; 3], plane.x.into(), plane.y().into(), [n.x, n.y]).into();
                let role = if cut { "wall" } else { "side" };
                self.face(name, &format!("{role}(edge[{index}])"), o, normal);
            }
        }
        let extent = Extent {
            distance: mm(length),
            convention: ExtrudeConvention::TotalDistance,
            direction,
            distance2: None,
            start_offset: (offset != 0.).then(|| mm(offset)),
            symmetric_offset: false,
            through_all,
            through_all_to_corner: true,
            through_all_by_direction: true,
            second_follows_first: false,
            taper,
            taper2: None,
            corner: None,
            to: None,
            to_offset: None,
            from: None,
            through_all2: false,
            to2: None,
            to_offset2: None,
            from_level: false,
            pick_clamped: false,
            from_curved_level: false,
            to_body_apart: false,
            picked_placements: vec![],
            one_sided_direction: None,
            to_ref: None,
            from_ref: None,
            to2_ref: None,
            extend_to_face: false,
            to_snapped_face: false,
            to_next: false,
        };
        Ok(FeatureKind::Extrude { sketch: d.id, profiles: d.profiles, extent, operation, targets: vec![], target_features: vec![], thin: None })
    }
    fn hole_points(&mut self, doc: &Document, p: Plane, id: ExprId) -> Result<Vec<Vec3>> {
        if let Ok(("from", args)) = self.call(id) {
            validate(args, 4, &[])?;
            let a = self.plane(doc, args[0].value)?;
            let b = self.plane(doc, args[2].value)?;
            let (x, y, z) = (a.z.into(), b.z.into(), p.z.into());
            if [vector::dot(x, y), vector::dot(x, z), vector::dot(y, z)].iter().any(|v| v.abs() > 1e-10) {
                return Err("from needs perpendicular faces".into());
            }
            let origin = vector::scaled(z, vector::dot(z, p.o.into()));
            let u = vector::dot(x, a.o.into()) - self.eval.length(args[1].value)?;
            let v = vector::dot(y, b.o.into()) - self.eval.length(args[3].value)?;
            return Ok(vec![frame_point(origin, x, y, [u, v]).into()]);
        }
        self.eval.points(id)?.iter().map(|v| p.position(v)).collect()
    }
    pub(super) fn hole(&mut self, doc: &mut Document, name: &str, a: &[Argument]) -> Result<()> {
        if self.stock.is_none() {
            return Err("hole requires stock".into());
        }
        validate(
            a,
            1,
            &["at", "d", "depth", "counterbore_d", "counterbore_depth", "countersink_d", "countersink_angle", "point", "thread", "thread_depth"],
        )?;
        let p = self.plane(doc, a[0].value)?;
        let locations = self.hole_points(doc, p, need(a, "at")?)?;
        if locations.len() + doc.features.len() > 2048 {
            return Err("too many holes".into());
        }
        let thread = arg(a, "thread").map(|id| serde_json::from_str::<String>(self.text(id)).map_err(|e| e.to_string())).transpose()?;
        let diameter = match (arg(a, "d"), thread.as_ref()) {
            (Some(d), None) => positive(self.eval.length(d)?)?,
            (None, Some(t)) => solidcraft_doc::tapped_thread(t)?.tap_drill()?,
            _ => return Err("hole needs exactly one of d and thread".into()),
        };
        let mut length = |key| -> Result<Option<_>> { arg(a, key).map(|id| Ok(mm(positive(self.eval.length(id)?)?))).transpose() };
        let blind = length("depth")?;
        let tapped = length("thread_depth")?;
        if tapped.is_some() && thread.is_none() {
            return Err("thread_depth requires thread".into());
        }
        let cb = length("counterbore_d")?;
        let cb_depth = length("counterbore_depth")?;
        let cs = length("countersink_d")?;
        let angle = arg(a, "countersink_angle").map(|id| self.eval.in_unit(id, "rad").map(degrees)).transpose()?;
        let tip = arg(a, "point").map(|id| self.eval.in_unit(id, "rad").map(degrees)).transpose()?;
        if tip.is_some() && blind.is_none() {
            return Err("point requires a depth".into());
        }
        let drill = match (cb, cb_depth, cs, angle) {
            (Some(cb_diameter), Some(cb_depth), None, None) => HoleKind::Counterbore { cb_diameter, cb_depth, tip_angle: tip, bridge: None },
            (None, None, Some(cs_diameter), angle) => {
                HoleKind::Countersink { cs_diameter, cs_angle: angle.unwrap_or_else(|| "90 deg".into()), tip_angle: tip, head_clearance: None }
            }
            (None, None, None, None) => tip.map(|tip_angle| HoleKind::Drilled { tip_angle }).unwrap_or_default(),
            _ => return Err("inconsistent hole seat arguments".into()),
        };
        let mut axes = Vec::new();
        for (index, &o) in locations.iter().enumerate() {
            let label = if locations.len() == 1 { name.into() } else { format!("{name}[{index}]") };
            let mut kind = part_model::drill(o, point(o), &format!("{diameter} mm"));
            if let FeatureKind::Hole { direction, depth, hole, thread: designation, thread_depth, .. } = &mut kind {
                *direction = dir_expr(-p.z);
                *depth = blind.clone();
                *hole = drill.clone();
                designation.clone_from(&thread);
                *thread_depth = tapped.clone();
            }
            doc.add_feature(kind, Some(&label)).map_err(|e| e.to_string())?;
            let axis = Plane { o, ..p };
            self.axes.insert(format!("{name}[{index}]"), vec![axis]);
            axes.push(axis);
        }
        self.axes.insert(name.into(), axes);
        Ok(())
    }
}
fn plane_on_face(ctx: &Context<'_>, sketch: ExprId) -> bool {
    ctx.file
        .definitions
        .iter()
        .flat_map(|d| &d.items)
        .find(|it| it.kind == Kind::Sketch && it.name == ctx.text(sketch))
        .and_then(|it| it.values.first())
        .is_some_and(|&i| ctx.faces.contains_key(ctx.text(i)) || ctx.named.contains_key(ctx.text(i)))
}

impl Context<'_> {
    fn loft_tip(&mut self, doc: &mut Document, id: ExprId) -> Result<(Vec3, LoftSection)> {
        let o = vec3(&self.eval.point(id)?)?;
        let plane = PlaneRef::Placed { origin: point(o), x_dir: Vec3::X, y_dir: Vec3::Y };
        let sketch = doc.add_feature(FeatureKind::Sketch { plane, sketch: Sketch::new() }, None).map_err(|e| e.to_string())?;
        Ok((o, LoftSection { sketch: SketchId(sketch), profiles: ProfileSel::All, point: Some("origin".into()), tip: Default::default() }))
    }
    fn loft(&mut self, doc: &mut Document, name: &str, cut: bool, operation: Operation, a: &[Argument]) -> Result<FeatureKind> {
        use solidcraft_kernel::Continuity;
        let list = if cut {
            validate(a, 0, &["loft", "outside", "guides", "leave", "arrive", "from", "to"])?;
            need(a, "loft")?
        } else {
            validate(a, 1, &["guides", "leave", "arrive", "from", "to"])?;
            a[0].value
        };
        let ExprKind::List(seeds) = self.kind(list)? else { return Err("expected loft sections".into()) };
        let from = arg(a, "from");
        let to = arg(a, "to");
        if seeds.is_empty() || !(2..=200).contains(&(seeds.len() + usize::from(from.is_some()) + usize::from(to.is_some()))) {
            return Err("loft needs 2..200 sections".into());
        }
        let mut sections = Vec::new();
        let first = self.drawing(seeds[0])?.plane;
        let last = self.drawing(seeds[seeds.len() - 1])?.plane;
        let mut beginning = first.o;
        let mut end = last.o;
        if let Some(id) = from {
            let (p, tip) = self.loft_tip(doc, id)?;
            beginning = p;
            sections.push(tip)
        }
        for &id in seeds {
            let d = self.drawing(id)?;
            sections.push(LoftSection { sketch: d.id, profiles: d.profiles, point: None, tip: Default::default() });
        }
        if let Some(id) = to {
            let (p, tip) = self.loft_tip(doc, id)?;
            end = p;
            sections.push(tip)
        }
        let cap = |z: Vec3| {
            let sign = vector::distance_along(end.into(), beginning.into(), z.into()).signum();
            Vec3::from(vector::scaled(z.into(), sign))
        };
        if from.is_none() {
            self.face(name, "start", first.o, -cap(first.z));
        }
        if to.is_none() {
            self.face(name, "end", last.o, cap(last.z));
        }
        let mut continuity = [Continuity::G0; 2];
        for (index, key) in ["leave", "arrive"].into_iter().enumerate() {
            if let Some(id) = arg(a, key) {
                continuity[index] = match self.text(id) {
                    "tangent" => Continuity::G1,
                    "curvature" => Continuity::G2,
                    _ => return Err("loft endpoint needs tangent or curvature".into()),
                };
            }
        }
        let mut rails = Vec::new();
        if let Some(id) = arg(a, "guides") {
            if continuity != [Continuity::G0; 2] {
                return Err("cannot combine continuity with guides".into());
            }
            let ExprKind::List(curves) = self.kind(id)? else { return Err("expected guide curves".into()) };
            if !(1..=32).contains(&curves.len()) {
                return Err("expected one to 32 rails".into());
            }
            for &curve in curves {
                let points = self.eval.points(curve)?.iter().map(|p| vec3(p)).collect::<Result<Vec<_>>>()?;
                if !(2..=256).contains(&points.len()) {
                    return Err("expected 2..256 guide points".into());
                }
                let mut sketch = Sketch::new();
                let rail = sketch.add_drawn_wire_in(&points, WireSpace::Component).map_err(|e| e.to_string())?;
                let plane = PlaneRef::Origin { name: "XY".into() };
                let id = doc.add_feature(FeatureKind::Sketch { plane, sketch }, None).map_err(|e| e.to_string())?;
                rails.push(SweepRail { sketch: SketchId(id), curves: vec![PathEntry::OfPathSketch(rail)] });
            }
        }
        Ok(FeatureKind::Loft {
            sections,
            operation,
            targets: vec![],
            target_features: vec![],
            rails,
            rail_fit: Default::default(),
            centerline: None,
            connectors: vec![],
            leave: [None, None],
            continuity,
            rails_leaning: false,
            measured_spacing: false,
        })
    }
}
