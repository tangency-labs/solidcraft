//! Deterministic spread preview. Filter candidates by the signed distance of
//! the final, possibly jittered position, so the requested margin still holds.
use super::{Argument, Evaluator, ExprId, ExprKind, Kind, Locals, MAX_POINTS, MAX_WORK, Result, Value, finite, named, spelling};

type Point = [f64; 2];
enum Region {
    Circle { center: Point, radius: f64 },
    Rectangle { center: Point, half: Point, corner: f64, sin: f64, cos: f64 },
    Polygon(Vec<Point>),
}

impl Region {
    fn bounds(&self) -> (Point, Point) {
        let ([x, y], [dx, dy]) = match self {
            Self::Circle { center, radius: r } => (*center, [*r, *r]),
            Self::Rectangle { center, half: [a, b], sin, cos, corner: r } => {
                (*center, [(a - r) * cos.abs() + (b - r) * sin.abs() + r, (b - r) * cos.abs() + (a - r) * sin.abs() + r])
            }
            Self::Polygon(points) => {
                let mut lo = [f64::INFINITY; 2];
                let mut hi = [f64::NEG_INFINITY; 2];
                for p in points {
                    for i in 0..2 {
                        lo[i] = lo[i].min(p[i]);
                        hi[i] = hi[i].max(p[i]);
                    }
                }
                return (lo, hi);
            }
        };
        ([x - dx, y - dy], [x + dx, y + dy])
    }

    // Distance to the nearest edge, positive on the inside.
    fn clearance(&self, [x, y]: Point) -> Result<f64> {
        let distance = match self {
            Self::Circle { center: [a, b], radius } => radius - libm::hypot(x - a, y - b),
            Self::Rectangle { center: [a, b], half: [w, h], sin, cos, corner: r } => {
                let u = ((x - a) * cos + (y - b) * sin).abs() - w + r;
                let v = ((y - b) * cos - (x - a) * sin).abs() - h + r;
                r - libm::hypot(u.max(0.), v.max(0.)) - u.max(v).min(0.)
            }
            Self::Polygon(vertices) => {
                let mut inside = false;
                let mut nearest = f64::INFINITY;
                for (&[a, b], &[c, d]) in vertices.iter().zip(vertices.iter().cycle().skip(1)) {
                    let (dx, dy) = (c - a, d - b);
                    let length = finite(libm::hypot(dx, dy))?;
                    if length == 0. {
                        continue;
                    }
                    let (u, v) = (dx / length, dy / length);
                    let along = finite((x - a) * u + (y - b) * v)?.clamp(0., length);
                    nearest = nearest.min(libm::hypot(x - a - along * u, y - b - along * v));
                    if (b > y) != (d > y) && x < a + (y - b) / dy * dx {
                        inside = !inside;
                    }
                }
                if inside { nearest } else { -nearest }
            }
        };
        finite(distance)
    }
}

fn point(value: &Value) -> Result<Point> {
    value.point()?.try_into().map_err(|_| "spread needs a two-dimensional point")
}

// The source format does not define a random stream. Mix integer lattice
// indices instead of depending on traversal order or host randomness.
fn jitter(col: i64, row: i64, radius: f64) -> Point {
    if radius == 0. {
        return [0., 0.];
    }
    let mut n = (col as u64).wrapping_mul(0x9e3779b97f4a7c15).wrapping_add(row as u64);
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
    n ^= n >> 31;
    let unit = f64::from(u32::MAX);
    let r = radius * libm::sqrt(f64::from(n as u32) / unit);
    let (sin, cos) = libm::sincos(std::f64::consts::TAU * f64::from((n >> 32) as u32) / unit);
    [r * cos, r * sin]
}

fn indices(low: f64, high: f64, origin: f64, pitch: f64) -> Result<std::ops::RangeInclusive<i64>> {
    let a = finite((low - origin) / pitch)?;
    let b = finite((high - origin) / pitch)?;
    if a.abs() > 1e12 || b.abs() > 1e12 || b - a > MAX_WORK as f64 {
        return Err("spread lattice exceeds work or precision limit");
    }
    Ok(libm::ceil(a - 1e-10) as i64..=libm::floor(b + 1e-10) as i64)
}

impl<'a> Evaluator<'a> {
    fn spread_region(&mut self, mut id: ExprId, env: &Locals<'a>, depth: usize) -> Result<Region> {
        let source = self.source;
        let file = self.file;
        let expr = file.expressions.get(id).ok_or("missing spread expression")?;
        if expr.kind == ExprKind::Name {
            let key = spelling(source, file, id);
            let mut found = None;
            for def in &file.definitions {
                self.spend(def.items.len())?;
                if let Some(sketch) = def.items.iter().find(|i| i.kind == Kind::Sketch && i.span.contains(&expr.span.start)) {
                    self.spend(sketch.children.len())?;
                    found = sketch
                        .children
                        .iter()
                        .find(|item| item.kind == Kind::Entity && item.name == key && item.span.end <= expr.span.start)
                        .and_then(|item| item.values.first().copied());
                    break;
                }
            }
            id = found.ok_or("spread requires a previously defined sketch shape")?;
        }
        let ExprKind::Call { callee, args } = &file.expressions.get(id).ok_or("missing sketch expression")?.kind else {
            return Err("expected a spread shape");
        };
        let shape = spelling(source, file, *callee);
        let positional = args.partition_point(|a| a.label.is_none());
        let (n, labels): (usize, &[&str]) = match shape {
            "circle" => (0, &["center", "d", "r"]),
            "rect" => (2, &["center", "corner", "turn"]),
            "polygon" => (1, &[]),
            _ => return Err("spread supports circle, rect, and straight-edged polygon shapes"),
        };
        if positional != n || args[n..].iter().any(|a| !a.label.as_ref().is_some_and(|s| labels.contains(&s.as_str()))) {
            return Err("unsupported spread shape arguments");
        }
        let center = match named(args, "center") {
            Some(id) => point(&self.eval(id, env, depth)?)?,
            None => [0., 0.],
        };
        match shape {
            "circle" => {
                let radius = match (named(args, "r"), named(args, "d")) {
                    (Some(r), None) => self.eval(r, env, depth)?.length()?,
                    (None, Some(d)) => self.eval(d, env, depth)?.length()? / 2.,
                    _ => return Err("expected circle radius or diameter"),
                };
                if radius <= 0. {
                    return Err("spread radius must be positive");
                }
                Ok(Region::Circle { center, radius })
            }
            "rect" => {
                let half = [self.eval(args[0].value, env, depth)?.length()? / 2., self.eval(args[1].value, env, depth)?.length()? / 2.];
                let corner = match named(args, "corner") {
                    Some(id) => self.eval(id, env, depth)?.length()?,
                    None => 0.,
                };
                if corner < 0. || half.iter().any(|&x| x <= 0. || x < corner) {
                    return Err("invalid spread rectangle or corner radius");
                }
                let (sin, cos) = match named(args, "turn") {
                    Some(id) => libm::sincos(self.eval(id, env, depth)?.angle()?),
                    None => (0., 1.),
                };
                Ok(Region::Rectangle { center, half, corner, sin, cos })
            }
            _ => {
                let Value::List(values) = self.eval(args[0].value, env, depth)? else { return Err("expected polygon points") };
                if values.len() < 3 {
                    return Err("expected at least three polygon points");
                }
                let vertices = values.iter().map(point).collect::<Result<Vec<_>>>()?;
                let area = vertices.iter().zip(vertices.iter().cycle().skip(1)).map(|([a, b], [c, d])| a * d - b * c).sum::<f64>();
                if finite(area)? == 0. {
                    return Err("degenerate polygon");
                }
                Ok(Region::Polygon(vertices))
            }
        }
    }

    pub(super) fn spread(&mut self, args: &[Argument], env: &Locals<'a>, depth: usize) -> Result<Value> {
        let Some((shape, opts)) = args.split_first() else { return Err("missing spread shape") };
        if shape.label.is_some() || opts.iter().any(|arg| !matches!(arg.label.as_deref(), Some("center" | "step" | "stagger" | "jitter" | "margin")))
        {
            return Err("invalid spread arguments");
        }
        let region = self.spread_region(shape.value, env, depth)?;
        let (low, high) = region.bounds();
        let center = match named(opts, "center") {
            Some(id) => point(&self.eval(id, env, depth)?)?,
            None => [(low[0] + high[0]) / 2., (low[1] + high[1]) / 2.],
        };
        let stagger = match named(opts, "stagger").map(|id| spelling(self.source, self.file, id)) {
            Some("true") => true,
            Some("false") | None => false,
            _ => return Err("expected boolean stagger"),
        };
        let step = self.eval(named(opts, "step").ok_or("missing spread step")?, env, depth)?;
        let [dx, dy] = if matches!(step, Value::List(_)) {
            point(&step)?
        } else {
            let d = step.length()?;
            [d, if stagger { d * libm::sqrt(3.) / 2. } else { d }]
        };
        let mut length = |name| match named(opts, name) {
            Some(id) => self.eval(id, env, depth)?.length(),
            None => Ok(0.),
        };
        let margin = length("margin")?;
        let radius = length("jitter")?;
        if dx <= 0. || dy <= 0. || margin < 0. || radius < 0. {
            return Err("invalid spread step, margin or jitter");
        }
        let cost = match &region {
            Region::Polygon(points) => points.len(),
            _ => 1,
        };
        let mut points = Vec::new();
        for j in indices(low[1], high[1], center[1], dy)? {
            self.spend(1)?;
            let x0 = center[0] + if stagger && j % 2 != 0 { dx / 2. } else { 0. };
            for i in indices(low[0], high[0], x0, dx)? {
                self.spend(cost)?;
                let [u, v] = jitter(i, j, radius);
                let (x, y) = (x0 + (i as f64) * dx + u, center[1] + (j as f64) * dy + v);
                if region.clearance([x, y])? >= margin {
                    if points.len() >= MAX_POINTS {
                        return Err("spread exceeds 4096 points");
                    }
                    points.push(Value::xy(x, y)?);
                }
            }
        }
        Ok(Value::List(points.into()))
    }
}

#[cfg(test)]
mod tests {
    use crate::generator::points;

    #[test]
    fn spread_is_centered_clipped_stable_and_limited() {
        let input = "partdown 3\npart \"Screen\" {\nlet sites = spread(circle(d: 24 mm), step: 5 mm, margin: 2 mm)\n}";
        let stations = points(input, "Screen.sites").unwrap();
        assert_eq!(stations.len(), 13);
        assert_eq!(stations[6].position, [0., 0.]);
        let shifted = input.replace("step: 5 mm", "step: 5 mm, stagger:true, jitter: 2 mm");
        let results = points(&shifted, "Screen.sites").unwrap();
        assert_eq!(results, points(&shifted, "Screen.sites").unwrap());
        assert!(results.iter().all(|p| libm::hypot(p.position[0], p.position[1]) <= 10.));
        for step in ["0", "1e-12 mm", "3 deg", "[1 mm,-1 mm]", "4 mm,stagger:1", "5 mm,unsupported:1"] {
            assert!(points(&input.replace("5 mm", step), "Screen.sites").is_err(), "{step}");
        }
    }

    #[test]
    fn spread_in_sketch_can_refer_to_prior_entity() {
        let src = "partdown 3\npart \"Grille\" {
            sketch side on yz {
                plate = rect(12 mm, 32 mm, center:[4 mm,0],turn:90 deg, corner:1 mm)
                vents = repeat(circle(d:2 mm),at:spread(plate,step:[8 mm,6 mm],margin:1 mm))
            }
        }";
        let v = points(src, "Grille.side.vents").unwrap();
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].position, [-4., 0.]);
        assert_eq!(v[2].position, [12., 0.]);
        let poly = src.replace("rect(12 mm, 32 mm, center:[4 mm,0],turn:90 deg, corner:1 mm)", "polygon([[0,0],[32 mm,0],[0,24 mm]])");
        let v = points(&poly, "Grille.side.vents").unwrap();
        assert_eq!(v.len(), 3);
        assert!(v.iter().all(|p| p.position[0] / 32. + p.position[1] / 24. < 1.));
    }
}
