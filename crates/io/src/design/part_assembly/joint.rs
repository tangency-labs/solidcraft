//! Partdown joint names and axis labels are translated once, then native
//! kinematics resolves all motion, including limits and coupled axes.
use super::*;

fn axis(kind: JointKind, i: usize) -> &'static str {
    use JointKind::*;
    match (kind, i) {
        (Cylindrical, 1) | (Parallel, 2) => "z",
        (PinSlot, 1) | (Planar | Parallel, 0) => "x",
        (Planar | Parallel, 1) => "y",
        _ => "",
    }
}

pub(super) fn coordinate(doc: &Document, name: &str) -> Result<(usize, usize)> {
    let (label, axis_name) = name.split_once('.').unwrap_or((name, ""));
    let (index, j) = doc.assembly.joints.iter().enumerate().find(|(_, j)| j.name == label).ok_or_else(|| format!("unknown joint {label}"))?;
    if j.kind != JointKind::Ball
        && let Some(i) = (0..j.values.len()).find(|&i| axis(j.kind, i) == axis_name)
    {
        return Ok((index, i));
    }
    Err(format!("unknown joint coordinate {name}"))
}

fn origin(doc: &mut Document, key: &str, owner: u64, mat: Mat, offset: Option<Mat>) -> JointOrigin {
    let to_origin = |m: &Mat| {
        JointOrigin::new(owner, Snap::Frame { origin: apply_point(m, Vec3::ZERO), z: apply_vector(m, Vec3::Z), x: Some(apply_vector(m, Vec3::X)) })
    };
    let base = to_origin(&mat);
    if !doc.assembly.origins.iter().any(|p| p.name == key) {
        doc.assembly.origins.push(NamedOrigin { name: key.to_owned(), origin: base.clone(), export_frame: false });
    }
    offset.map_or(base, |extra| to_origin(&mat_mul(&mat, &extra)))
}

pub(super) fn validate_tree(doc: &mut Document) -> Result<()> {
    let first = doc.occurrences.first_mut().ok_or("an assembly needs at least one part")?;
    let mut parent = BTreeMap::new();
    for j in &doc.assembly.joints {
        if j.b.occurrence == 0 || parent.insert(j.b.occurrence, j.a.occurrence).is_some() {
            return Err(format!("{} must attach a new child occurrence", j.name));
        }
    }
    if let Some(&p) = parent.get(&first.id) {
        if p != 0 {
            return Err("first component can only be attached to world".into());
        }
        first.grounded = false;
    } else {
        parent.insert(first.id, 0);
    }
    for occ in doc.occurrences.iter().filter(|o| o.parent == 0) {
        let mut node = occ.id;
        for _ in 0..doc.occurrences.len() {
            node = *parent.get(&node).ok_or("missing joint for part")?;
            if node == 0 {
                break;
            }
        }
        if node != 0 {
            return Err("closed joint loop is unsupported".into());
        }
    }
    Ok(())
}

fn accepts(j: &Joint, index: usize, v: f64) -> bool {
    v.is_finite() && j.limits.get(index).is_some_and(|r| r.is_none_or(|(lo, hi)| (lo..=hi).contains(&v)))
}

fn link(a: &Joint, ia: usize, b: &Joint, ib: usize, ratio: f64) -> Result<MotionLink> {
    let x = a.values.get(ia).ok_or("unknown driving axis")?;
    let y = b.values.get(ib).ok_or("unknown driven axis")?;
    let offset = y - ratio * x;
    if !ratio.is_finite() || ratio == 0. || !offset.is_finite() {
        return Err("invalid motion ratio".into());
    }
    Ok(MotionLink { a: a.id, ia, b: b.id, ib, ratio, offset, offset_expr: None, coupling: None, lift: vec![], carried_cam: false })
}

type Inputs = BTreeMap<(usize, usize), f64>;

impl Reader<'_> {
    pub(super) fn pose(&self, doc: &Document, item: &Item) -> Result<Inputs> {
        let mut inputs = Inputs::new();
        for &entry in self.list(value(item)?)? {
            let ExprKind::Binary { left, op, right } = self.kind(entry)? else { return Err("expected pose assignment".into()) };
            let name = self.text(*left)?;
            let (index, i) = coordinate(doc, name)?;
            let j = doc.assembly.joints.get(index).ok_or("unknown pose joint")?;
            let v = self.number(*right, if j.kind.is_angle(i) { Unit::Angle } else { Unit::Length })?;
            if op != ":" || !accepts(j, i, v) || inputs.insert((index, i), v).is_some() || doc.assembly.links.iter().any(|l| l.b == j.id && l.ib == i)
            {
                return Err(format!("invalid or dependent pose coordinate {name}"));
            }
        }
        Ok(inputs)
    }

    fn offsets(&self, id: Option<ExprId>, count: usize) -> Result<BTreeMap<usize, Mat>> {
        let mut out = BTreeMap::new();
        if let Some(id) = id {
            if let ExprKind::List(items) = self.kind(id)? {
                for &entry in items {
                    let &[index, place] = self.list(entry)? else { return Err("expected index and frame".into()) };
                    let slot = self.text(index)?.parse::<usize>().map_err(|_| "invalid offset index")?;
                    if slot >= count || out.insert(slot, self.place(place)?).is_some() {
                        return Err("invalid or repeated offset index".into());
                    }
                }
            } else {
                let offset = self.place(id)?;
                for i in 0..count {
                    out.insert(i, offset);
                }
            }
        }
        Ok(out)
    }

    pub(super) fn joint(&self, doc: &mut Document, frames: &parts::Frames, item: &Item) -> Result<()> {
        let (function, args) = self.call(value(item)?)?;
        let kind = match function {
            "fixed" => JointKind::Rigid,
            "revolute" => JointKind::Revolute,
            "prismatic" => JointKind::Slider,
            "cylindrical" => JointKind::Cylindrical,
            "pin_slot" => JointKind::PinSlot,
            "planar" => JointKind::Planar,
            "parallel" => JointKind::Parallel,
            "ball" => JointKind::Ball,
            _ => return Err(format!("unsupported joint {function}")),
        };
        let [a, b, options_tail @ ..] = args else { return Err("expected two frames".into()) };
        if a.label.is_some() || b.label.is_some() {
            return Err("expected two positional frames".into());
        }
        let (a, b) = (self.text(a.value)?, self.text(b.value)?);
        let left = frames.resolve(a)?;
        let right = frames.resolve(b)?;
        let count = left.len();
        if count != right.len() || count + doc.assembly.joints.len() > 128 {
            return Err("expected equally sized frame sets, up to 128 joints".into());
        }
        let mut opts = options(options_tail)?;
        let flip = opts.remove("same_way").map(|id| self.boolean(id)).transpose()?.unwrap_or(false);
        let offset_a = self.offsets(opts.remove("offset_a"), count)?;
        let offset_b = self.offsets(opts.remove("offset_b"), count)?;
        let label = |s: &str, i: usize| if count == 1 { s.to_owned() } else { format!("{s}[{i}]") };
        for (slot, ((owner_a, ma), (owner_b, mb))) in left.into_iter().zip(right).enumerate() {
            let id = doc.allocate_id().map_err(|e| e.to_string())?;
            let a = origin(doc, &label(a, slot), owner_a, ma, offset_a.get(&slot).copied());
            let b = origin(doc, &label(b, slot), owner_b, mb, offset_b.get(&slot).copied());
            let mut joint = Joint {
                id,
                kind,
                name: label(&item.name, slot),
                a,
                b,
                flip,
                values: vec![],
                limits: vec![],
                offset: 0.,
                angle: 0.,
                suppressed: false,
                exprs: Default::default(),
                offset_xy: [0.; 2],
                captured: None,
                base_values: None,
                base_exprs: vec![],
                starts_at: None,
                constraint: None,
                center_faces: false,
                dynamics: vec![],
            };
            self.configure(doc, &mut joint, opts.clone())?;
            doc.assembly.joints.push(joint);
        }
        Ok(())
    }

    fn configure(&self, doc: &mut Document, j: &mut Joint, mut opts: Options<'_>) -> Result<()> {
        if j.kind == JointKind::Ball {
            // Native ball coordinates are azimuth, tilt and final rotation.
            let tilt = opts.remove("limit").map(|id| self.number(id, Unit::Angle)).transpose()?.unwrap_or(std::f64::consts::PI);
            if !(0.0..=std::f64::consts::PI).contains(&tilt) {
                return Err("invalid ball tilt".into());
            }
            j.values = vec![0.; 3];
            j.limits = vec![None, Some((0., tilt)), None];
            if let Some(id) = opts.remove("twist")
                && !self.boolean(id)?
            {
                doc.assembly.links.push(link(j, 0, j, 2, -1.)?);
            }
            return consumed(&opts);
        }
        for i in 0..j.kind.dofs().len() {
            let unit = if j.kind.is_angle(i) { Unit::Angle } else { Unit::Length };
            let key = |stem: &str| match axis(j.kind, i) {
                "" => stem.to_string(),
                s => format!("{stem}_{s}"),
            };
            let limit = opts.remove(key("limit").as_str()).map(|id| self.range(id, unit)).transpose()?;
            let v = opts.remove(key("at").as_str()).map(|id| self.number(id, unit)).transpose()?.unwrap_or(0.);
            j.limits.push(limit);
            j.values.push(v);
            if !accepts(j, i, v) {
                return Err(format!("{} value outside its limits", j.name));
            }
        }
        if j.kind == JointKind::Cylindrical
            && let Some(id) = opts.remove("pitch")
        {
            if j.limits.iter().all(Option::is_some) {
                return Err("a screw takes only one limit".into());
            }
            let pitch = self.number(id, Unit::Length)?;
            if pitch <= 0.0 {
                return Err("expected a positive pitch".into());
            }
            let ratio = pitch / std::f64::consts::TAU;
            let coupling = if j.limits.get(1).is_some_and(Option::is_some) { link(j, 1, j, 0, 1. / ratio)? } else { link(j, 0, j, 1, ratio)? };
            doc.assembly.links.push(coupling);
        }
        if matches!(j.kind, JointKind::Slider | JointKind::Revolute)
            && let Some(id) = opts.remove("follows")
        {
            let (index, i) = coordinate(doc, self.text(id)?)?;
            let driver = doc.assembly.joints.get(index).ok_or("unknown driver")?;
            if doc.assembly.links.iter().any(|l| l.b == driver.id && l.ib == i) {
                return Err("cannot follow another follower".into());
            }
            let angular = (driver.kind.is_angle(i), j.kind.is_angle(0));
            let ratio = if let Some(id) = opts.remove("per_turn") {
                let travel = self.number(id, Unit::Length)?;
                match angular {
                    (true, false) => travel / std::f64::consts::TAU,
                    (false, true) => std::f64::consts::TAU / travel,
                    _ => return Err("per_turn requires a rotary axis and a slide".into()),
                }
            } else {
                let ratio = self.number(opts.remove("ratio").ok_or("missing motion ratio")?, Unit::Unitless)?;
                match angular {
                    (true, false) => ratio.to_degrees(),
                    (false, true) => ratio.to_radians(),
                    _ => ratio,
                }
            };
            doc.assembly.links.push(link(driver, i, j, 0, ratio)?);
        }
        consumed(&opts)
    }
}
