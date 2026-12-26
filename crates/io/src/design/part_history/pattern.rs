//! Feature patterns reuse the original native operation. The very same
//! placement matrices drive named hole frames, excluding the source instance.
use super::*;
use solidcraft_doc::{Dir, FeatureId, ModelState, PatternKind, apply_point, apply_vector, feature_pattern_matrices};
use std::collections::BTreeSet;

const MAX_COPIES: usize = 4096;

fn pattern(features: &[FeatureId], pattern: PatternKind) -> FeatureKind {
    FeatureKind::Pattern {
        body_name_template: None,
        body_name_start: None,
        features: features.to_vec(),
        pattern,
        faces: vec![],
        faces_body: None,
        bodies: vec![],
        placements: vec![],
        components: vec![],
        occurrences: vec![],
        seeds: vec![],
        join: false,
        blend_copies_together: true,
    }
}

fn row(seeds: &[FeatureId], count: usize, by: Vec3) -> Result<FeatureKind> {
    let (spacing, dir) = cad_geom::vector::length_and_unit(by.into()).ok_or("repeat needs nonzero spacing")?;
    Ok(pattern(
        seeds,
        PatternKind::Rectangular {
            dir1: Dir(dir.into()),
            count1: count.to_string().into(),
            spacing1: format!("{spacing} mm").into(),
            dir2: None,
            count2: None,
            spacing2: None,
            reference1: None,
            reference2: None,
            skip: vec![],
            skip_members: vec![],
            alignment: Default::default(),
            alignment2: Default::default(),
            reversed: false,
            reversed2: false,
            distance1: Default::default(),
            distance2: Default::default(),
            extent1: None,
            extent2: None,
            copy_at_end1: false,
            copy_at_end2: false,
            spacing_list1: vec![],
            spacing_list2: vec![],
        },
    ))
}

// Bound nested pattern expansion by the total number of leaf operations,
// not just by the number of pattern lines in the source.
fn cost(doc: &Document, seeds: &[FeatureId]) -> Result<usize> {
    let mut totals = BTreeMap::new();
    let total = |costs: &BTreeMap<u64, usize>, ids: &[FeatureId]| -> Result<usize> {
        ids.iter().try_fold(0usize, |a, id| costs.get(&id.0).map(|b| a.saturating_add(*b)).ok_or_else(|| "unknown pattern seed".into()))
    };
    for f in &doc.features {
        let count = match &f.kind {
            FeatureKind::Pattern { features, .. } | FeatureKind::Mirror { features, .. } => {
                let n = feature_pattern_matrices(doc, &ModelState::default(), f).map_err(|e| e.to_string())?.len();
                total(&totals, features)?.saturating_mul(n)
            }
            _ => 1,
        };
        totals.insert(f.id, count);
    }
    total(&totals, seeds)
}

impl Context<'_> {
    fn pattern_seeds(&self, id: ExprId) -> Result<(Vec<FeatureId>, Vec<Plane>)> {
        let mut pending = vec![id];
        let mut seen = BTreeSet::new();
        let mut seeds = Vec::new();
        let mut axes = Vec::new();
        while let Some(i) = pending.pop() {
            match self.kind(i)? {
                ExprKind::Group(item) => pending.push(*item),
                ExprKind::Binary { left, op, right } if op == "+" => {
                    pending.push(*right);
                    pending.push(*left);
                }
                ExprKind::Name => {
                    let name = self.text(i);
                    if !seen.insert(name) {
                        return Err(format!("repeated pattern seed {name}"));
                    }
                    let ids = self.groups.get(name).ok_or_else(|| format!("unknown feature {name}"))?;
                    seeds.extend(ids.iter().copied().map(FeatureId));
                    if let Some(group) = self.axes.get(name) {
                        if group.len() + axes.len() > MAX_COPIES {
                            return Err("too many hole frames".into());
                        }
                        axes.extend_from_slice(group);
                    }
                }
                _ => return Err("expected feature names separated by +".into()),
            }
        }
        Ok((seeds, axes))
    }

    fn spin_pattern(&mut self, seeds: &[FeatureId], args: &[Argument]) -> Result<(FeatureKind, usize)> {
        validate(args, 1, &["count", "about", "step"])?;
        let n = self.count(need(args, "count")?)?;
        let axis = match self.text(need(args, "about")?) {
            "x" => Vec3::X,
            "y" => Vec3::Y,
            "z" => Vec3::Z,
            _ => return Err("spin about an origin axis x, y or z".into()),
        };
        let total = if let Some(step) = arg(args, "step") {
            let step = self.eval.in_unit(step, "rad")?;
            let total = step * (n - 1) as f64;
            if total == 0. || total.abs() >= std::f64::consts::TAU - 1e-9 {
                return Err("spin requires distinct stations within one turn".into());
            }
            total
        } else {
            std::f64::consts::TAU
        };
        Ok((
            pattern(
                seeds,
                PatternKind::Circular {
                    origin: point(Vec3::ZERO),
                    axis: Dir(axis),
                    count: n.to_string().into(),
                    angle: format!("{total} rad").into(),
                    alignment: Default::default(),
                    reversed: false,
                    axis_ref: None,
                    axis_feature: None,
                    skip: vec![],
                    skip_members: vec![],
                },
            ),
            n - 1,
        ))
    }

    pub(super) fn pattern(&mut self, doc: &mut Document, name: &str, op: &str, args: &[Argument]) -> Result<()> {
        let seed = args.first().ok_or("missing pattern seed")?;
        let (seeds, axes) = self.pattern_seeds(seed.value)?;
        let weight = cost(doc, &seeds)?.max(axes.len());
        if weight == 0 || weight > MAX_COPIES {
            return Err("invalid pattern seed size".into());
        }
        let mut features = Vec::new();
        let copies = match op {
            "mirror" => {
                validate(args, 1, &["across"])?;
                let p = self.plane(doc, need(args, "across")?)?;
                let plane = PlaneRef::Placed { origin: point(p.o), x_dir: p.x, y_dir: p.y() };
                features.push(FeatureKind::Mirror { features: seeds, plane, bodies: vec![], combine: false, placements: vec![] });
                1
            }
            "spin" => {
                let (feature, copies) = self.spin_pattern(&seeds, args)?;
                features.push(feature);
                copies
            }
            "repeat" if arg(args, "at").is_some() => {
                validate(args, 1, &["at"])?;
                let points = self.eval.points(need(args, "at")?)?;
                let (first, rest) = points.split_first().ok_or("empty repeat")?;
                if rest.len() > MAX_COPIES / weight || rest.len() > 256 {
                    return Err("repeat expansion too large".into());
                }
                let base = vec3(first)?;
                for p in rest {
                    features.push(row(&seeds, 2, vec3(p)? - base)?);
                }
                rest.len()
            }
            "repeat" => {
                validate(args, 1, &["count", "by"])?;
                let n = self.count(need(args, "count")?)?;
                features.push(row(&seeds, n, vec3(&self.eval.point(need(args, "by")?)?)?)?);
                n - 1
            }
            _ => return Err(format!("unsupported pattern {op}")),
        };
        if copies > MAX_COPIES / weight {
            return Err("pattern expansion too large".into());
        }
        let mut placed = Vec::new();
        for (index, feature) in features.into_iter().enumerate() {
            let label = if index == 0 { name.to_owned() } else { format!("{name}[{index}]") };
            let id = doc.add_feature(feature, Some(&label)).map_err(|e| e.to_string())?;
            if !axes.is_empty() {
                let added = doc.features.last().filter(|f| f.id == id).ok_or("missing pattern")?;
                for m in feature_pattern_matrices(doc, &ModelState::default(), added).map_err(|e| e.to_string())? {
                    for p in &axes {
                        placed.push(Plane { o: apply_point(&m, p.o), x: apply_vector(&m, p.x), z: apply_vector(&m, p.z) });
                    }
                }
            }
        }
        if !axes.is_empty() {
            if placed.len() != axes.len() * copies {
                return Err("pattern station count mismatch".into());
            }
            self.axes.insert(name.to_owned(), placed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(copy: &str) -> PartSource {
        PartSource {
            root: format!(
                r#"partdown 3
part "Drill test" {{
    sketch shape on xy {{ edge = rect(72 mm, 60 mm) }}
    blank = extrude(shape, 4 mm)
    hole_a = hole(blank.top, at: [12 mm, 0], d: 3 mm)
    group = {copy}
    frame more = axis(group, at: blank.top)
}}"#
            ),
            ..Default::default()
        }
    }

    #[test]
    fn native_station_matrices_also_place_the_exported_frames() {
        for (copy, points) in [
            ("repeat(hole_a, by: [0, 6 mm, 0], count: 3)", vec![[12., 6.], [12., 12.]]),
            ("spin(hole_a, count: 4, about: z)", vec![[0., 12.], [-12., 0.], [0., -12.]]),
            ("spin(hole_a, count: 2, step: -90 deg, about: z)", vec![[0., -12.]]),
            ("mirror(hole_a, across: yz)", vec![[-12., 0.]]),
            ("repeat(hole_a, at: [[4 mm, 0, 0], [10 mm, 6 mm, 0], [-8 mm, 0, 0]])", vec![[18., 6.], [0., 0.]]),
        ] {
            let (doc, frames) = compile(&source(copy)).unwrap();
            assert!(matches!(&doc.features.last().unwrap().kind, FeatureKind::Pattern { .. } | FeatureKind::Mirror { .. }));
            assert_eq!(frames["more"].len(), points.len());
            for ((p, _, _), [x, y]) in frames["more"].iter().zip(points) {
                assert!((p[0] - x).abs() < 1e-8 && (p[1] - y).abs() < 1e-8 && (p[2] - 4.).abs() < 1e-8, "{copy} {p:?}");
            }
        }
    }

    #[test]
    fn bad_and_unbounded_patterns_are_rejected() {
        for bad in [
            "repeat(hole_a, count: 0, by: [0,0,0])",
            "spin(hole_a, count: 4097, about: z)",
            "mirror(hole_a, across: not_a_plane)",
            "repeat(hole_a, at: [[0,0], [2 mm,0]])",
        ] {
            assert!(compile(&source(bad)).is_err(), "{bad}");
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn circular_hole_pattern_cuts_all_stations() {
        let doc = document(&source("spin(hole_a, count: 4, about: z)")).unwrap();
        let mut model = solidcraft_doc::Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let cut = solidcraft_kernel::measure_mass(&model.state().bodies[0].body).unwrap();
        assert!((cut.volume - (72. * 60. * 4. - 36. * std::f64::consts::PI)).abs() < 0.01);
    }
}
