//! Paths remain sketch curves, including 3D fillets with tangency constraints.
use super::features::{mm, positive};
use super::*;
use solidcraft_doc::{PathEntry, PlaneTrim, PlaneTrimPiece};
use solidcraft_sketch::{Sketch, WireSpace};

fn support(p: Plane) -> PlaneRef {
    PlaneRef::Placed { origin: point(p.o), x_dir: p.x, y_dir: p.y() }
}
fn path_sketch(doc: &mut Document, name: &str, sketch: Sketch, plane: PlaneRef) -> Result<SketchId> {
    doc.add_feature(FeatureKind::Sketch { plane, sketch }, Some(&format!("{name}.path"))).map(SketchId).map_err(|e| e.to_string())
}
impl Context<'_> {
    pub(super) fn trim(&mut self, doc: &mut Document, name: &str, op: &str, a: &[Argument]) -> Result<()> {
        let body = self.stock.ok_or("plane trim requires stock")?.into();
        let (p, positive) = if op == "split" {
            validate(a, 0, &["by", "half"])?;
            let keep = match self.eval.scalar(need(a, "half")?)? {
                0. => false,
                1. => true,
                _ => return Err("half must be 0 or 1".into()),
            };
            (self.plane(doc, need(a, "by")?)?, keep)
        } else if let Some(id) = arg(a, "above") {
            validate(a, 0, &["above"])?;
            (self.plane(doc, id)?, false)
        } else {
            validate(a, 0, &["below"])?;
            (self.plane(doc, need(a, "below")?)?, true)
        };
        let plane = support(p);
        let keep_piece = Some(PlaneTrimPiece { sides: vec![positive], at: None });
        let plane_trim = Some(PlaneTrim { planes: vec![plane.clone()], keep_piece });
        let kind = FeatureKind::Split {
            body,
            plane,
            keep_name_at: None,
            plane_trim,
            tool: None,
            tool_plane: false,
            tool_sheet: Default::default(),
            tool_faces: vec![],
            tool_bodies: vec![],
            tool_body_features: vec![],
            sketch: None,
            line: None,
            curves: vec![],
            extend: true,
            whole_curves: false,
        };
        doc.add_feature(kind, Some(name)).map_err(|e| e.to_string())?;
        self.face(name, "floor", p.o, if positive { -p.z } else { p.z });
        Ok(())
    }
    pub(super) fn rib(&mut self, doc: &mut Document, name: &str, a: &[Argument]) -> Result<()> {
        if self.stock.is_none() {
            return Err("rib requires a solid".into());
        }
        validate(a, 1, &["on", "thickness"])?;
        let plane = self.plane(doc, need(a, "on")?)?;
        let pts = self.eval.xy_points(a[0].value)?;
        let [start, end] = pts.as_slice() else { return Err("rib needs two points".into()) };
        let mut sketch = Sketch::new();
        let line = sketch.add_line(Vec2::new(start[0], start[1]), Vec2::new(end[0], end[1]), None, None, None).map_err(|e| e.to_string())?;
        let curves = vec![sketch.curves[line].id.clone()];
        let thickness = mm(positive(self.eval.length(need(a, "thickness")?)?)?);
        let sketch = path_sketch(doc, name, sketch, support(plane))?;
        let kind = FeatureKind::Rib {
            new_body: false,
            sketch,
            curves,
            thickness,
            depth: None,
            draft: None,
            pull: None,
            flip: false,
            web: false,
            normal: false,
            extend: false,
            whole_curves: true,
            symmetric: false,
        };
        doc.add_feature(kind, Some(name)).map_err(|e| e.to_string())?;
        Ok(())
    }
    pub(super) fn path(&mut self, doc: &mut Document, name: &str, op: &str, a: &[Argument]) -> Result<()> {
        let tube = op == "tube" || op == "cut" && arg(a, "d").is_some();
        let cut = op == "cut";
        match (cut, tube) {
            (true, true) => validate(a, 0, &["along", "bend", "outside", "d", "wall"])?,
            (true, false) => validate(a, 1, &["along", "bend", "outside"])?,
            (false, true) => validate(a, 0, &["along", "bend", "d", "wall"])?,
            (false, false) => validate(a, 1, &["along", "bend"])?,
        }
        let operation = if cut {
            if self.stock.is_none() {
                return Err("cut requires a solid".into());
            }
            if self.flag(a, "outside")? { Operation::Intersect } else { Operation::Cut }
        } else if self.stock.is_none() {
            Operation::NewBody
        } else {
            Operation::Join
        };
        let along = need(a, "along")?;
        if let Ok(("helix", helix)) = self.call(along) {
            let kind = self.coil(doc, a, helix, tube, operation)?;
            doc.add_feature(kind, Some(name)).map_err(|e| e.to_string())?;
            return Ok(());
        }
        let (id, spline) = if let Ok(("spline", args)) = self.call(along) {
            validate(args, 1, &[])?;
            (args[0].value, true)
        } else {
            (along, false)
        };
        let pts = self.eval.points(id)?.iter().map(|v| vec3(v)).collect::<Result<Vec<_>>>()?;
        if !(2..=256).contains(&pts.len()) {
            return Err("expected 2..256 path points".into());
        }
        let mut sketch = Sketch::new();
        let mut path = Vec::new();
        let bend = arg(a, "bend").map(|i| self.eval.length(i)).transpose()?;
        if spline {
            if bend.is_some() {
                return Err("a spline does not take a bend".into());
            }
            path.push(sketch.add_drawn_wire_in(&pts, WireSpace::Component).map_err(|e| e.to_string())?);
        } else {
            let r = bend.unwrap_or(0.);
            if r < 0. {
                return Err("negative bend".into());
            }
            for segment in pts.windows(2) {
                let edge = sketch.add_drawn_wire_in(segment, WireSpace::Component).map_err(|e| e.to_string())?;
                if let Some(prev) = path.last()
                    && r > 0.
                {
                    path.push(sketch.fillet_drawn_lines(prev, &edge, r).map_err(|e| e.to_string())?.arc);
                }
                path.push(edge);
            }
        }
        let path_sketch = path_sketch(doc, name, sketch, PlaneRef::Origin { name: "XY".into() })?;
        let kind = if tube {
            let diameter = mm(positive(self.eval.length(need(a, "d")?)?)?);
            let wall = arg(a, "wall").map(|id| positive(self.eval.length(id)?).map(mm)).transpose()?;
            FeatureKind::Pipe {
                path_sketch,
                path,
                path_body: None,
                path_edges: vec![],
                diameter,
                wall,
                operation,
                targets: vec![],
                target_features: vec![],
            }
        } else {
            let d = self.drawing(a[0].value)?;
            FeatureKind::Sweep {
                sketch: d.id,
                profiles: d.profiles,
                path_sketch,
                path: path.into_iter().map(PathEntry::OfPathSketch).collect(),
                path_body: None,
                path_edges: vec![],
                orientation: Default::default(),
                twist: None,
                scale: None,
                rails: vec![],
                rail_fit: Default::default(),
                operation,
                targets: vec![],
                target_features: vec![],
                whole_curves: true,
            }
        };
        doc.add_feature(kind, Some(name)).map_err(|e| e.to_string())?;
        if !spline {
            let j = pts.len() - 1;
            let first = Plane::of(pts[0], pts[0] - pts[1], None)?;
            let last = Plane::of(pts[j], pts[j] - pts[j - 1], None)?;
            self.face(name, "start", first.o, first.z);
            self.face(name, "end", last.o, last.z);
            if tube {
                self.axes.insert(format!("{name}.start"), vec![first]);
                self.axes.insert(format!("{name}.end"), vec![last]);
            }
        }
        Ok(())
    }
}

impl Context<'_> {
    fn coil(&mut self, doc: &mut Document, a: &[Argument], helix: &[Argument], tube: bool, operation: Operation) -> Result<FeatureKind> {
        if arg(a, "bend").is_some() {
            return Err("a helix does not take a bend".into());
        }
        validate(helix, 0, if tube { &["pitch", "turns", "about", "hand", "d"] } else { &["pitch", "turns", "about", "hand"] })?;
        let turns = self.eval.scalar(need(helix, "turns")?)?;
        if !(0.0..=1000.0).contains(&turns) || turns == 0. {
            return Err("expected a positive turn count up to 1000".into());
        }
        let pitch = positive(self.eval.length(need(helix, "pitch")?)?)?;
        let clockwise = match arg(helix, "hand").map(|id| self.text(id)) {
            Some("left") => true,
            None | Some("right") => false,
            _ => return Err("invalid helix hand".into()),
        };
        let frame = match arg(helix, "about") {
            None => Plane::face(Vec3::ZERO, Vec3::Z),
            Some(id) => match self.text(id) {
                "x" => Plane::face(Vec3::ZERO, Vec3::X),
                "y" => Plane::face(Vec3::ZERO, Vec3::Y),
                "z" => Plane::face(Vec3::ZERO, Vec3::Z),
                _ => {
                    let set = self.frame_set(doc, id, 0)?;
                    let [p] = set.as_slice() else { return Err("expected one helix axis".into()) };
                    *p
                }
            },
        };
        let (sketch, profiles) = if tube {
            let radius = positive(self.eval.length(need(a, "d")?)?)? * 0.5;
            let offset = positive(self.eval.length(need(helix, "d")?)?)? * 0.5;
            if offset <= radius || turns >= 1. && pitch <= 2. * radius {
                return Err("self-intersecting helix".into());
            }
            let mut s = Sketch::new();
            let center = Vec2::new(offset, 0.);
            s.add_circle(center, radius, None, None).map_err(|e| e.to_string())?;
            if let Some(id) = arg(a, "wall") {
                let inner = positive(radius - positive(self.eval.length(id)?)?)?;
                s.add_circle(center, inner, None, None).map_err(|e| e.to_string())?;
            }
            let plane = PlaneRef::Placed { origin: point(frame.o), x_dir: frame.x, y_dir: frame.z };
            let id = doc.add_feature(FeatureKind::Sketch { plane, sketch: s }, None).map_err(|e| e.to_string())?;
            (SketchId(id), ProfileSel::DrawnMaterial)
        } else {
            let shape = self.drawing(a[0].value)?;
            (shape.id, shape.profiles)
        };
        Ok(FeatureKind::Coil {
            base: point(frame.o),
            axis: solidcraft_doc::dir_expr(frame.z),
            axis_ref: None,
            reversed: false,
            sketch: Some(sketch),
            profiles,
            diameter: None,
            pitch: mm(pitch),
            turns: turns.to_string().into(),
            section_size: None,
            section: Default::default(),
            position: 0,
            start_angle: None,
            clockwise,
            end_cut: Default::default(),
            operation,
            targets: vec![],
            target_features: vec![],
        })
    }
}
