//! Fold an extruded plate using the document's sheet metal engine. The same
//! engine locates the bend's virtual sharp and any subsequent flange's pick.
use super::*;
use cad_geom::vector;
use features::{mm, positive};
use solidcraft_doc::{FlangeEdge, Model, sheet::HeightFrom};
use solidcraft_sketch::Sketch;
use std::f64::consts::{FRAC_PI_2, PI};

/// A tab with two rounded free corners. The straight bottom edge is on the
/// outer virtual sharp, as required by the native profile-flange feature.
fn rounded(width: f64, height: f64, radius: f64) -> Result<Sketch> {
    let mut sketch = Sketch::new();
    let h = height - radius;
    let w = width - radius;
    if h <= 0. || w <= radius {
        return Err("flange corner radius does not fit".into());
    }
    let p = Vec2::new;
    let vertices = [Vec2::ZERO, p(width, 0.), p(width, h), p(w, height), p(radius, height), p(0., h)];
    let mut ids = Vec::new();
    for &v in &vertices {
        ids.push(sketch.add_point(v, None).map_err(|e| e.to_string())?);
    }
    for (a, b) in [(0, 1), (1, 2), (3, 4), (5, 0)] {
        sketch.add_line_pts(ids[a], ids[b], None).map_err(|e| e.to_string())?;
    }
    for (a, b, x) in [(2, 3, w), (4, 5, radius)] {
        sketch.add_arc(p(x, h), vertices[a], vertices[b], [None, Some(ids[a]), Some(ids[b])], None).map_err(|e| e.to_string())?;
    }
    Ok(sketch)
}

impl Context<'_> {
    /// Promote the original extrusion in place. Existing picks, sketch and
    /// body references must keep their IDs when the first fold is added.
    fn sheet(&mut self, doc: &mut Document, stock: &str) -> Result<(Vec3, Vec3, f64)> {
        let layer = self
            .file
            .definitions
            .first()
            .and_then(|p| p.items.iter().find(|i| i.name == stock && i.kind == Kind::Feature))
            .ok_or("missing sheet stock")?;
        let ("extrude", args) = self.call(root(layer)?)? else { return Err("flange requires extruded stock".into()) };
        validate(args, 2, &[])?;
        let d = self.drawing(args[0].value)?;
        if !d.rectangular {
            return Err("flange requires rectangular plate stock".into());
        }
        let t = positive(self.eval.length(args[1].value)?)?;
        let center = (d.bounds.0 + d.bounds.1) * 0.5;
        let base = cad_values::Plane { origin: d.plane.o, x: d.plane.x, y: d.plane.y() };
        let middle = base.to_world(center);
        let id = *self.groups.get(stock).and_then(|g| g.first()).ok_or("missing sheet extrusion")?;
        let mut rule = doc.sheet_rule(None);
        let f = doc.feature_mut(id).ok_or("missing sheet extrusion")?;
        match f.kind {
            FeatureKind::Extrude { .. } => {
                rule.name = format!("{stock} sheet");
                rule.thickness = format!("{t} mm");
                rule.bend_radius = "Thickness".into();
                f.kind = FeatureKind::SheetBase { sketch: d.id, profiles: d.profiles, rule: Some(rule.name.clone()), flip: false };
                doc.sheet.active = Some(rule.name.clone());
                doc.sheet.rules.push(rule);
            }
            FeatureKind::SheetBase { .. } => {}
            _ => return Err("flange requires sheet stock".into()),
        }
        Ok((middle, d.plane.z, t))
    }

    pub(super) fn flange(&mut self, doc: &mut Document, item: &Item, args: &[Argument]) -> Result<()> {
        let stock = self.stock.ok_or("flange needs stock")?;
        let flat = arg(args, "flat");
        validate(args, if flat.is_some() { 1 } else { 2 }, &["angle", "radius", "flat", "width", "corner", "flush", "inset", "wider", "relief"])?;
        let (center, normal, t) = self.sheet(doc, stock)?;
        let angle = arg(args, "angle").map(|id| self.eval.in_unit(id, "rad")).transpose()?.unwrap_or(FRAC_PI_2);
        if !angle.is_finite() || angle.abs() >= PI || angle == 0. {
            return Err("flange needs a nonzero bend below 180 degrees".into());
        }
        let radius = positive(arg(args, "radius").map(|id| self.eval.length(id)).transpose()?.unwrap_or(t))?;
        let bend = HeightFrom::Outer.before_leg(angle.abs(), radius, t);
        let height = match flat {
            Some(id) => positive(self.eval.length(id)?)? + bend,
            None => positive(self.eval.length(args[1].value)?)?,
        };
        let position = if self.flag(args, "flush")? { "inside" } else { "outside" };
        let side = self.text(args[0].value);
        let wall = self.faces.get(side).ok_or_else(|| format!("unknown sheet side {side}"))?;
        let pick = if side.strip_prefix(stock).is_some_and(|s| s.starts_with('.')) && vector::dot(wall.z.into(), normal.into()).abs() < 1e-9 {
            let reach = vector::distance_along(wall.o.into(), center.into(), wall.z.into());
            center + normal * t + wall.z * reach
        } else if side.ends_with(".side(top)") {
            wall.o
        } else {
            return Err("expected a plate side or the top of a folded wall".into());
        };
        let mut model = Model::new();
        model.evaluate(doc);
        if let Some(e) = model.results.iter().find_map(|r| r.error.as_ref()) {
            return Err(e.to_string());
        }
        let state = model.state();
        let sheet = state.surface_sheets.iter().find(|s| s.body == stock).ok_or("could not recover sheet")?;
        if sheet.sheet.panels.len() > 32 {
            return Err("too many sheet panels".into());
        }
        let edge = sheet.free_edge_at(pick).map_err(|e| e.to_string())?.ok_or("flange needs an unbent straight edge")?;
        let span = (edge.b - edge.a).len();
        let width = arg(args, "width").map(|id| self.eval.length(id)).transpose()?.map(positive).transpose()?;
        let inset = arg(args, "inset").map(|id| self.eval.length(id)).transpose()?;
        if width.is_some() && inset.is_some() {
            return Err("use width or inset".into());
        }
        let setback = width.map(|w| (span - w) / 2.).or(inset).unwrap_or(0.);
        let extra = arg(args, "wider").map(|id| self.eval.length(id)).transpose()?.unwrap_or(0.);
        if setback < 0. || 2. * setback >= span || extra < 0. {
            return Err("invalid flange width or setback".into());
        }
        let corner = arg(args, "corner").map(|id| self.eval.length(id)).transpose()?.unwrap_or(0.);
        if corner < 0. || (corner > 0. && (extra != 0. || corner >= height - bend)) {
            return Err("corner does not fit the straight flange".into());
        }
        let relief = match arg(args, "relief").map(|id| self.eval.length(id)).transpose()? {
            None => None,
            Some(0.) => Some("tear".into()),
            Some(_) => return Err("individual bend relief widths are not supported".into()),
        };

        // The point is always on the parent's inside face. Flip the bend for
        // a signed reverse angle. Use the kernel's frame even for a plain leg.
        let flip = angle < 0.;
        let mut probe = sheet.clone();
        let panel = probe.sheet.panels.len();
        probe.add_flange_on(edge, height, angle.abs(), radius, position, HeightFrom::Outer, flip).map_err(|e| e.to_string())?;
        let (frame, length, _) = probe.profile_frame(panel).ok_or("missing flange frame")?;
        let toward = edge.far_face != flip;
        let out = if toward { frame.normal() } else { -frame.normal() };
        let inner = frame.offset(if toward { -t } else { t });
        self.face(&item.name, "start", frame.origin, out);
        self.face(&item.name, "end", inner.origin, -out);
        let top = Plane { o: inner.to_world(Vec2::new(length / 2., height)), x: frame.x, z: frame.y };
        self.faces.insert(format!("{}.side(top)", item.name), top);
        let profile = if corner > 0. {
            let sketch = rounded(length - 2. * setback, height, corner)?;
            let plane = PlaneRef::Placed { origin: point(frame.to_world(Vec2::new(setback, 0.))), x_dir: frame.x, y_dir: frame.y };
            let id = doc.add_feature(FeatureKind::Sketch { plane, sketch }, Some(&format!("{}.profile", item.name))).map_err(|e| e.to_string())?;
            Some(SketchId(id))
        } else {
            None
        };
        let set = (profile.is_none() && setback != 0.).then(|| mm(setback));
        let more = (extra != 0.).then(|| mm(extra));
        let kind = FeatureKind::SheetFlange {
            edges: vec![FlangeEdge::at(pick)],
            height: mm(height),
            angle: format!("{} deg", angle.abs().to_degrees()).into(),
            radius: arg(args, "radius").map(|_| mm(radius)),
            position: position.into(),
            flip,
            body: Some(stock.into()),
            corner_relief_shape: None,
            corner_relief: None,
            height_from: None,
            profile,
            bend_relief_shape: relief,
            corners: vec![],
            offset: None,
            start_setback: set.clone(),
            end_setback: set,
            start_extension: more.clone(),
            end_extension: more,
            k_factor: None,
            bend_allowance: None,
        };
        let names = solidcraft_doc::sheet::sheet_edge_names(&state, &[pick]);
        let id = doc.add_feature(kind, Some(&item.name)).map_err(|e| e.to_string())?;
        doc.feature_mut(id).ok_or("missing new flange")?.edge_names = names;
        Ok(())
    }
}

#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use super::*;
    fn sample(folds: &str) -> Result<Document> {
        document(&PartSource {
            root: format!(
                "partdown 3\npart \"Bracket\" {{\nsketch blank on xy {{ outline = rect(70 mm, 50 mm) }}\nbase = extrude(blank, 1.5 mm)\n{folds}\n}}\n"
            ),
            ..Default::default()
        })
    }
    fn build(folds: &str) -> Model {
        let doc = sample(folds).unwrap();
        assert!(matches!(doc.features[1].kind, FeatureKind::SheetBase { .. }));
        let mut model = Model::new();
        model.evaluate(&doc);
        for r in &model.results {
            assert!(r.error.is_none(), "{:?}", r.error);
        }
        model
    }
    #[test]
    fn outside_wall_and_flat_measurements_agree() {
        for spec in ["16 mm", "flat: 13 mm"] {
            let model = build(&format!("riser = flange(base.front, {spec}, flush: true)"));
            let b = model.state().bodies[0].body.exact_bounds().unwrap();
            assert!((b.max.z - 16.).abs() < 1e-6 && (b.min.y + 25.).abs() < 1e-6, "{b:?}");
        }
    }
    #[test]
    fn reverse_lip_with_rounded_corners_and_partial_back_tab() {
        let model = build(
            "upright = flange(base.front, 16 mm, flush: true)\nreturn_leg = flange(upright.side(top), 9 mm, angle: -90 deg, corner: 2 mm)\nclip = flange(base.back, 8 mm, width: 24 mm)",
        );
        let st = model.state();
        let sheet = st.surface_sheets.first().unwrap();
        assert_eq!(sheet.sheet.panels.len(), 4);
        let b = st.bodies[0].body.exact_bounds().unwrap();
        assert!(b.min.y < -32. && b.max.y > 27., "{b:?}");
        let (_, width, _) = sheet.profile_frame(3).unwrap();
        assert!((width - 24.).abs() < 1e-6, "{width}");
    }
    #[test]
    fn linked_sheet_keeps_its_thickness_rule() {
        let part = "partdown 3\npart \"Arm\" {\nsketch plan on xy { outside = rect(40 mm, 22 mm) }\nplate = extrude(plan, 1.2 mm)\nleg = flange(plate.left, 8 mm)\n}";
        let package = PartSource {
            root: "partdown 3\nassembly \"Folded\" {\nuse arm = part(\"arm.part\")\n}".into(),
            modules: BTreeMap::from([("arm.part".into(), part.into())]),
            ..Default::default()
        };
        let doc = super::super::super::part_assembly::document(&package).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let state = model.state();
        let sheet = state.surface_sheets.first().unwrap();
        assert_eq!(sheet.sheet.panels.len(), 2);
        assert!((sheet.thickness - 1.2).abs() < 1e-9);
    }

    #[test]
    fn invalid_bend_geometry_is_rejected() {
        for spec in [
            "base.top, 10 mm",
            "base.back, 1 mm",
            "base.front, 12 mm, width: 90 mm",
            "base.front, 5 mm, corner: 4 mm",
            "base.front, 20 mm, angle: 0 deg",
        ] {
            assert!(sample(&format!("fold = flange({spec})")).is_err(), "{spec}");
        }
    }
}
