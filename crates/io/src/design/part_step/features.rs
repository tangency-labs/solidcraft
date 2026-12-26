//! Mapping of supported operations to native timeline features. The reader
//! validates all arguments before building anything, including optional keys.
use super::{Result, Selection, arguments, named, required};
use cad_values::{Plane, Vec3};
use solidcraft_doc::thread_forms::{self, ThreadHand, ThreadItem};
use solidcraft_doc::{Dir, Expr, FacePick, FeatureKind, FilletOverflow, FilletStyle, PlaneRef, Position, expr};
use solidscript_lab::{Argument, ExprId, ExprKind};

impl Selection<'_> {
    pub(super) fn feature(&self, op: &str, args: &[Argument]) -> Result<FeatureKind> {
        let r = &self.reader;
        let owner = self.body.name.clone().into();
        let body = Some(owner);
        match op {
            "offset" => {
                arguments(args, 1, &["by"])?;
                let distance = r.length(required(args, "by")?)?;
                let faces = self.face_picks(args[0].value)?;
                Ok(FeatureKind::OffsetFace { faces, distance, body })
            }
            "delete" => {
                arguments(args, 1, &[])?;
                let faces = self.face_picks(args[0].value)?;
                Ok(FeatureKind::DeleteFace { faces, body, heal: true, grow: false })
            }
            "move" => {
                arguments(args, 1, &["by", "to"])?;
                let faces = self.face_picks(args[0].value)?;
                match (named(args, "by"), named(args, "to")) {
                    (Some(id), None) => {
                        let [face] = faces.as_slice() else { return Err("moving a group of faces as one is unsupported".into()) };
                        Ok(FeatureKind::TransformFace {
                            face: *face,
                            body: self.body.name.clone().into(),
                            translate: r.translation(id)?,
                            rotate_axis: Dir(Vec3::Z),
                            origin: None,
                            angle: None,
                        })
                    }
                    (None, Some(id)) => Ok(FeatureKind::ReplaceFace { faces, target: self.plane(id)?.0, body }),
                    _ => Err("move requires either by: or to:".into()),
                }
            }
            "shell" => {
                arguments(args, 0, &["open", "wall"])?;
                let thickness = r.length(required(args, "wall")?)?;
                let faces = named(args, "open").map(|id| self.face_picks(id)).transpose()?.unwrap_or_default();
                Ok(FeatureKind::Shell { faces, thickness, body, direction: "inside".into(), tangent_chain: false })
            }
            "draft" => {
                arguments(args, 1, &["angle", "from"])?;
                let faces = self.face_picks(args[0].value)?;
                let (neutral, direction) = self.plane(required(args, "from")?)?;
                let angle = self.angle_expr(required(args, "angle")?)?;
                Ok(FeatureKind::Draft { faces, angle, neutral, pull: Dir(direction), body })
            }
            "fillet" | "chamfer" => {
                let (edges, faces, size, style) = if op == "fillet" && named(args, "between").is_some() {
                    arguments(args, 0, &["between", "full", "r", "near"])?;
                    let [a, b] = r.list(required(args, "between")?)? else { return Err("expected two faces for between:".into()) };
                    let one = |id| -> Result<FacePick> {
                        let picks = self.face_picks(id)?;
                        let [face] = picks.as_slice() else { return Err("expected one selected face".into()) };
                        Ok(*face)
                    };
                    match (named(args, "full"), named(args, "r"), named(args, "near")) {
                        (Some(top), None, None) => (Vec::new(), vec![one(*a)?, one(top)?, one(*b)?], "".into(), FilletStyle::FullRound),
                        (None, Some(radius), near) => {
                            let sets = [self.faces(*a)?, self.faces(*b)?];
                            if sets.iter().any(|set| set.len() != 1) {
                                return Err("between: requires two single faces".into());
                            }
                            let edges = self.match_edges(&sets, &[], near.map(|id| r.point(id)).transpose()?)?;
                            if edges.len() != 1 {
                                return Err("ambiguous fillet, use near:".into());
                            }
                            (edges, vec![], r.length(radius)?, FilletStyle::Constant)
                        }
                        _ => return Err("between: needs either full: or r:".into()),
                    }
                } else {
                    arguments(args, 2, &["run_on"])?;
                    (self.edges(args[0].value)?, vec![], r.length(args[1].value)?, FilletStyle::Constant)
                };
                let tangent_chain = match named(args, "run_on").map(|id| r.text(id)).transpose()? {
                    None | Some("true") => true,
                    Some("false") => false,
                    _ => return Err("run_on expects a boolean".into()),
                };
                if op == "fillet" {
                    Ok(FeatureKind::Fillet {
                        faces,
                        edges,
                        radius: size,
                        body,
                        style,
                        fit: Default::default(),
                        corner: Default::default(),
                        setbacks: vec![],
                        turn: Default::default(),
                        tangent_chain,
                        edge_radii: vec![],
                        overflow: FilletOverflow::NEW,
                        saved_radii: vec![],
                    })
                } else {
                    Ok(FeatureKind::Chamfer {
                        edges,
                        distance: size,
                        distance2: None,
                        angle: None,
                        flip: false,
                        body,
                        tangent_chain,
                        measure: solidcraft_doc::ChamferMeasure::NEW,
                        corner: Default::default(),
                        overflow: FilletOverflow::NEW,
                    })
                }
            }
            "thread" => self.thread(args),
            _ => Err(format!("unsupported direct feature {op}")),
        }
    }

    fn angle_expr(&self, id: ExprId) -> Result<Expr> {
        self.reader.quantity(id, expr::Kind::Angle)?;
        Ok(self.reader.text(id)?.into())
    }

    pub(super) fn flat(&self, id: ExprId) -> Result<(Plane, Vec3)> {
        let faces = self.faces(id)?;
        if faces.len() != 1 {
            return Err("expected a single face, use near(...)".into());
        }
        let index = *faces.first().ok_or("no face")?;
        let plane = self.body.body.planar_face(index).ok_or("expected a planar face")?;
        let normal = self.body.body.face_plane_normal(index).map_err(|e| e.to_string())?.ok_or("expected a flat face")?;
        Ok((plane, Vec3::from(normal.value)))
    }

    fn plane(&self, id: ExprId) -> Result<(PlaneRef, Vec3)> {
        let r = &self.reader;
        let (base, offset) = match r.kind(id)? {
            ExprKind::Call { callee, args } if matches!(r.text(*callee)?, "xy" | "xz" | "yz") => {
                arguments(args, 1, &[])?;
                (r.text(*callee)?, Some(r.length(args[0].value)?))
            }
            _ => (r.text(id)?, None),
        };
        let (plane, normal) = match base {
            "xy" => (Plane::XY, Vec3::Z),
            "yz" => (Plane::YZ, Vec3::X),
            "xz" => (Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z }, -Vec3::Y),
            _ => self.flat(id)?,
        };
        let base = PlaneRef::Custom { plane };
        Ok((if let Some(distance) = offset { PlaneRef::Offset { base: Box::new(base), distance } } else { base }, normal))
    }

    fn thread(&self, args: &[Argument]) -> Result<FeatureKind> {
        arguments(args, 1, &["pitch", "length", "from", "hand"])?;
        let r = &self.reader;
        let faces = self.faces(args[0].value)?;
        if faces.len() != 1 {
            return Err("thread needs one cylindrical face".into());
        }
        let index = *faces.first().ok_or("no thread face")?;
        let cylinder = solidcraft_kernel::exact_cylinder_face(&self.body.body, index).ok_or("expected a cylindrical face")?;
        let diameter = 2. * cylinder.radius;
        let pitch = r.quantity(required(args, "pitch")?, expr::Kind::Length)?;
        // Use native metric sizes only. A nearby pitch is not an acceptable
        // substitution for the pitch requested in the source.
        let form = [ThreadItem::IsoMetricCoarse, ThreadItem::IsoMetricFine]
            .into_iter()
            .flat_map(thread_forms::series_sizes)
            .filter_map(|size| thread_forms::read_thread(&size).ok())
            .find(|form| {
                (form.pitch - pitch).abs() < 1e-8
                    && if cylinder.internal { form.fits(true, diameter) == Ok(true) } else { (form.major_diameter - diameter).abs() < 1e-6 }
            })
            .ok_or_else(|| format!("no matching metric thread for diameter {diameter} and pitch {pitch} mm"))?;
        let hand = match named(args, "hand").map(|id| r.text(id)).transpose()? {
            Some("left") => ThreadHand::Left,
            None | Some("right") => ThreadHand::Right,
            _ => return Err("thread hand must be left or right".into()),
        };
        let from = named(args, "from").map(|id| self.flat(id).map(|(plane, _)| Position(plane.origin))).transpose()?;
        let face = FacePick(self.body.body.point_inside_face(index).map_err(|e| e.to_string())?);
        Ok(FeatureKind::Thread {
            face,
            designation: Some(form.designation),
            length: named(args, "length").map(|id| r.length(id)).transpose()?,
            offset: None,
            modeled: true,
            continuous_flanks: true,
            cone_tip: false,
            start_on_face: true,
            from,
            up_to: None,
            series: form.series,
            class: None,
            hand,
            starts: 1,
            ease_out: None,
            to_bottom: false,
            tip: Default::default(),
            chamfer_angle: None,
            chamfer_depth: None,
            clearance: None,
            steep_flank: Default::default(),
            old_auto_size: false,
            face_as_drawn: true,
            series_from_designation: true,
            additional_faces: vec![],
            target_bodies: vec![self.body.name.clone().into()],
            single_face_selection: true,
        })
    }
}
