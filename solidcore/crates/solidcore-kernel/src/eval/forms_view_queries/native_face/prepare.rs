//! Prepare the retained parametric surface and authorize trim joins against native vertex tolerances.
use super::*;
use crate::eval::vec::VecExt;
use crate::eval::{form_guide_curves::restrict_bezier_spans, spline::EvalSurface, SurfaceEval};
type Domain = [[f64; 2]; 2];

/// Builds one native face from its canonical surface and oriented stored pcurves.
pub struct FaceBuilder {
    surface: SurfaceEval,
    domain: Option<Domain>,
    face: PreparedFace,
    trim_controls: usize,
}

impl FaceBuilder {
    /// Extract tensor restrictions over the stored face domain.
    pub fn new(
        surface: SurfaceEval,
        domain: Domain,
        native_face: usize,
        remaining: &mut usize,
    ) -> Result<Self> {
        if domain
            .iter()
            .any(|r| !r[0].is_finite() || !r[1].is_finite() || r[0] >= r[1])
        {
            return Err("Form face has no finite raw parameter domain".into());
        }
        let (tiles, domain) = surface_tiles(&surface, domain, remaining)?;
        Ok(Self {
            surface,
            domain,
            face: PreparedFace {
                native_face,
                tiles,
                trims: Vec::new(),
                joins: Vec::new(),
            },
            trim_controls: 0,
        })
    }
    /// Append the oriented edge restrictions and report the two raw UV endpoints.
    pub fn append(&mut self, pieces: Vec<Vec<[f64; 4]>>) -> Result<[[f64; 2]; 2]> {
        let start = pieces
            .first()
            .and_then(|p| p.first())
            .and_then(spline::project)
            .ok_or("invalid Form trim start")?;
        let end = pieces
            .last()
            .and_then(|p| p.last())
            .and_then(spline::project)
            .ok_or("invalid Form trim end")?;
        let mut count = self.trim_controls;
        if pieces.len() > MAX_CONTROLS.saturating_sub(self.face.trims.len()) {
            return Err("Form face trim extraction exceeds its coefficient budget".into());
        }
        for piece in &pieces {
            count = count.saturating_add(piece.len());
            if count > MAX_CONTROLS || !(2..=MAX_DEGREE + 1).contains(&piece.len()) {
                return Err("Form face trim extraction exceeds its coefficient budget".into());
            }
            if piece
                .iter()
                .any(|h| h.iter().any(|v| !v.is_finite()) || h[3] < f64::MIN_POSITIVE)
            {
                return Err("invalid Form trim coefficients".into());
            }
        }
        self.trim_controls = count;
        self.face.trims.extend(
            pieces
                .into_iter()
                .map(|piece| piece.into_iter().map(control).collect()),
        );
        Ok([[start.x, start.y], [end.x, end.y]])
    }
    /// Certify a connector whose oriented edges share this stored native vertex.
    pub fn join(
        &mut self,
        a: [f64; 2],
        b: [f64; 2],
        point: Vec3,
        vertex_tolerance: f64,
        edge_tolerances: [f64; 2],
        remaining: &mut usize,
    ) -> Result<()> {
        close_native_uv(
            a,
            b,
            &self.surface,
            self.domain.as_ref(),
            NativeJoin {
                point,
                vertex_tolerance,
                edge_tolerances,
                tiles: &self.face.tiles,
            },
            JoinOutput {
                curves: &mut self.face.trims,
                joins: &mut self.face.joins,
            },
            remaining,
        )
    }
    /// Require at least one bounded retained trim.
    pub fn finish(self) -> Result<PreparedFace> {
        if self.face.trims.is_empty() || self.face.trims.len() > MAX_CONTROLS {
            return Err("Form face has no bounded exact trim region".into());
        }
        Ok(self.face)
    }
}
fn surface_tiles(
    surface: &SurfaceEval,
    domain: Domain,
    remaining: &mut usize,
) -> Result<(Vec<Tile>, Option<Domain>)> {
    match surface {
        SurfaceEval::Eval(EvalSurface::Plane { .. }, _) => {
            let mut controls = Vec::with_capacity(4);
            for v in domain[1] {
                for u in domain[0] {
                    controls.push(HPoint::weighted(
                        surface
                            .point([u, v])
                            .ok_or("raw Form plane does not evaluate")?,
                        1.0,
                    ));
                }
            }
            Ok((
                vec![Tile {
                    degree: [1, 1],
                    uv: domain,
                    controls,
                }],
                None,
            ))
        }
        SurfaceEval::Eval(EvalSurface::Nurbs(net), _) => {
            let degree = net.degree();
            let count = net.count();
            let knots = net.knots();
            let ctrl = net.ctrl();
            if degree.iter().any(|&p| p == 0 || p > MAX_DEGREE)
                || ctrl.len() > MAX_CONTROLS
                || count[0].checked_mul(count[1]) != Some(ctrl.len())
            {
                return Err("Form face surface exceeds its exact query budget".into());
            }
            let axes = degree.into_iter().zip(count).zip(knots);
            if axes.clone().any(|((degree, count), knots)| {
                count <= degree
                    || count > MAX_CONTROLS
                    || knots.len() != count + degree + 1
                    || knots.len() > MAX_CONTROLS
            }) {
                return Err("invalid Form tensor shape".into());
            }
            spend(
                remaining,
                ctrl.len() * (degree[0] + degree[1] + 2) + knots[0].len() + knots[1].len(),
            )?;
            let mut natural = [[0.; 2]; 2];
            let mut total_controls = (degree[0] + 1) * (degree[1] + 1);
            let mut single_patch = true;
            for ((((p, n), k), [low, high]), range) in axes.zip(domain).zip(&mut natural) {
                if k.iter().any(|v| !v.is_finite())
                    || k.windows(2).any(|w| matches!(w,[a,b] if a>b))
                    || k.chunk_by(|a, b| a == b).any(|run| run.len() > p + 1)
                {
                    return Err("invalid Form tensor knots".into());
                }
                let spans = k
                    .windows(2)
                    .filter(|w| matches!(*w,[a,b] if a<b && *a<high && *b>low))
                    .count();
                total_controls = total_controls.saturating_mul(spans);
                *range = [
                    *k.get(p).ok_or("missing Form surface domain")?,
                    *k.get(n).ok_or("missing Form surface domain")?,
                ];
                if low < range[0] || high > range[1] {
                    return Err("Form face trims leave the raw NURBS parameter domain".into());
                }
                single_patch &= n == p + 1
                    && k.iter().take(n).all(|v| *v == range[0])
                    && k.iter().skip(n).all(|v| *v == range[1]);
            }
            if total_controls > MAX_CONTROLS {
                return Err("Form surface Bezier extraction exceeds its control budget".into());
            }
            if single_patch {
                let controls = ctrl.iter().copied().map(control).collect::<Vec<_>>();
                if !valid_controls(&controls) {
                    return Err("invalid Form surface coefficients".into());
                }
                return Ok((
                    vec![Tile {
                        degree,
                        uv: natural,
                        controls,
                    }],
                    Some(natural),
                ));
            }
            // Decompose rows along U. For each U span, decompose each of its Bernstein
            // columns along V. Both stages retain their original parameter spans.
            let mut rows = Vec::new();
            let mut stored = 0usize;
            for row in ctrl.chunks_exact(count[0]) {
                spend(remaining, knots[0].len() + row.len())?;
                let spans =
                    restrict_bezier_spans(knots[0].clone(), row.to_vec(), domain[0], remaining)?;
                stored =
                    stored.saturating_add(spans.iter().map(|s| s.controls.len()).sum::<usize>());
                if stored > MAX_CONTROLS {
                    return Err("Form surface Bezier extraction exceeds its control budget".into());
                }
                rows.push(spans);
            }
            let first = rows.first().ok_or("missing Form surface rows")?;
            let mut tiles = Vec::new();
            let mut tile_controls = 0usize;
            for (u_index, u) in first.iter().enumerate() {
                let mut columns = Vec::new();
                for i in 0..=degree[0] {
                    spend(remaining, knots[1].len() + rows.len())?;
                    let col = rows
                        .iter()
                        .map(|row| {
                            row.get(u_index)
                                .and_then(|span| span.controls.get(i))
                                .copied()
                                .ok_or("missing Form tensor coefficient")
                        })
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                    columns.push(restrict_bezier_spans(
                        knots[1].clone(),
                        col,
                        domain[1],
                        remaining,
                    )?);
                }
                for (v_index, v) in columns
                    .first()
                    .ok_or("missing Form tensor columns")?
                    .iter()
                    .enumerate()
                {
                    let n = (degree[0] + 1) * (degree[1] + 1);
                    tile_controls = tile_controls.saturating_add(n);
                    if tile_controls > MAX_CONTROLS {
                        return Err(
                            "Form surface Bezier extraction exceeds its control budget".into()
                        );
                    }
                    spend(remaining, n)?;
                    let mut controls = Vec::with_capacity(n);
                    for j in 0..=degree[1] {
                        for col in &columns {
                            controls.push(control(
                                *col.get(v_index)
                                    .and_then(|s| s.controls.get(j))
                                    .ok_or("missing Form tensor coefficient")?,
                            ));
                        }
                    }
                    if !valid_controls(&controls) {
                        return Err("invalid Form surface coefficients".into());
                    }
                    tiles.push(Tile {
                        degree,
                        uv: [u.parameter, v.parameter],
                        controls,
                    });
                }
            }
            if tiles.is_empty() {
                return Err("Form face has no exact surface tiles".into());
            }
            Ok((tiles, Some(natural)))
        }
        _ => Err("exact Form region selection requires the raw planar or NURBS skin form".into()),
    }
}
fn vector_bounds(point: Vec3) -> [Interval; 3] {
    [point.x, point.y, point.z].map(Interval::point)
}
fn dot_bounds(a: [Interval; 3], b: [Interval; 3]) -> Interval {
    a.into_iter()
        .zip(b)
        .fold(Interval::point(0.0), |sum, (a, b)| sum.add(a.mul(b)))
}
struct JoinOutput<'a> {
    curves: &'a mut Vec<Vec<HPoint>>,
    joins: &'a mut Vec<JoinBand>,
}
struct NativeJoin<'a> {
    point: Vec3,
    vertex_tolerance: f64,
    edge_tolerances: [f64; 2],
    tiles: &'a [Tile],
}
fn close_native_uv(
    a: [f64; 2],
    b: [f64; 2],
    surface: &SurfaceEval,
    spline: Option<&Domain>,
    native: NativeJoin<'_>,
    output: JoinOutput<'_>,
    remaining: &mut usize,
) -> Result<()> {
    let JoinOutput {
        curves: trims,
        joins,
    } = output;
    if a.iter().chain(b.iter()).any(|value| !value.is_finite()) {
        return Err("native Form join endpoints must be finite".into());
    }
    if a == b {
        return Ok(());
    }
    if !matches!(surface, SurfaceEval::Eval(EvalSurface::Plane { .. }, _))
        && close_uv(a, b, spline, native.tiles, trims, remaining).is_ok()
    {
        return Ok(());
    }
    spend(remaining, 128)?;
    if !native.point.is_finite()
        || !native.vertex_tolerance.is_finite()
        || native.vertex_tolerance < 0.0
        || native
            .edge_tolerances
            .iter()
            .any(|value| !value.is_finite() || *value < 0.0)
    {
        return Err("invalid native Form join tolerance".into());
    }
    let radius = Interval::point(native.vertex_tolerance).add(Interval::point(2.0).mul(
        Interval::point(native.edge_tolerances[0].max(native.edge_tolerances[1])),
    ));
    if !radius.is_finite() || radius.lo < 0.0 {
        return Err("invalid native Form join radius".into());
    }
    let SurfaceEval::Eval(EvalSurface::Plane { origin, du, dv }, _) = surface else {
        let spline = spline.ok_or("raw nonplanar Form join has no retained exact tensor chart")?;
        return close_nurbs_native_uv(
            a,
            b,
            spline,
            &native,
            radius,
            JoinOutput {
                curves: trims,
                joins,
            },
            remaining,
        );
    };
    let origin = vector_bounds(*origin);
    let du = vector_bounds(*du);
    let dv = vector_bounds(*dv);
    let point = vector_bounds(native.point);
    let lifted = |uv: [f64; 2]| {
        zip(
            zip(origin, du, |o, u| o.add(u.mul(Interval::point(uv[0])))),
            dv,
            |o, v| o.add(v.mul(Interval::point(uv[1]))),
        )
    };
    let first: [Interval; 3] = lifted(a);
    let last: [Interval; 3] = lifted(b);
    for end in [first, last] {
        let delta: [Interval; 3] = zip(end, point, Interval::sub);
        let squared = delta
            .into_iter()
            .fold(Interval::point(0.0), |sum, value| sum.add(value.square()));
        let distance = Interval {
            lo: squared.lo.max(0.0),
            hi: squared.hi,
        }
        .sqrt();
        if !distance.is_finite() || distance.hi > radius.lo {
            return Err("raw planar Form pcurve endpoints exceed their certified shared native vertex tolerance".into());
        }
    }
    // Endpoints and the full affine connector are in the native tolerance
    // ball. Bound its entire inverse UV ellipse with the certified dual metric.
    let uu = dot_bounds(du, du);
    let vv = dot_bounds(dv, dv);
    let uv_dot = dot_bounds(du, dv);
    let det = uu.mul(vv).sub(uv_dot.square());
    if !det.is_finite() || det.lo <= 0.0 {
        return Err("raw Form join plane metric is singular or cannot be certified".into());
    }
    let delta = zip(point, origin, Interval::sub);
    let a_dot = dot_bounds(delta, du);
    let b_dot = dot_bounds(delta, dv);
    let centers = [
        a_dot.mul(vv).sub(b_dot.mul(uv_dot)).div(det),
        b_dot.mul(uu).sub(a_dot.mul(uv_dot)).div(det),
    ];
    let widths = [
        radius.mul(vv.div(det).sqrt()),
        radius.mul(uu.div(det).sqrt()),
    ];
    if centers
        .iter()
        .chain(&widths)
        .any(|bound| !bound.is_finite())
    {
        return Err("native Form join dual bounds overflowed".into());
    }
    let uv = zip(
        zip(centers, widths, |c, w| (c, Interval::point(w.hi))),
        zip(a, b, |a, b| (a, b)),
        |(c, w), (a, b)| [c.sub(w).lo.min(a).min(b), c.add(w).hi.max(a).max(b)],
    );
    let world = zip(point, zip(first, last, |f, l| f.hull(l)), |p, ends| {
        [p.sub(radius).lo.min(ends.lo), p.add(radius).hi.max(ends.hi)]
    });
    if uv
        .iter()
        .flatten()
        .chain(world.iter().flatten())
        .any(|value| !value.is_finite())
    {
        return Err("native Form join uncertainty overflowed".into());
    }
    joins.push(JoinBand { uv, world });
    trims.push(vec![
        HPoint::weighted(Vec3::new(a[0], a[1], 0.0), 1.0),
        HPoint::weighted(Vec3::new(b[0], b[1], 0.0), 1.0),
    ]);
    Ok(())
}
/// The topology-authorized connector is only a parity closure. Its complete
/// world image must lie in the native tolerance ball; ALL possible chart
/// preimages of that ball are withheld from exact material/boundary decisions.
fn close_nurbs_native_uv(
    a: [f64; 2],
    b: [f64; 2],
    surface: &Domain,
    native: &NativeJoin<'_>,
    radius: Interval,
    output: JoinOutput<'_>,
    remaining: &mut usize,
) -> Result<()> {
    if native.tiles.is_empty() {
        return Err("native Form join has no retained tensor tiles".into());
    }
    let natural = *surface;
    let mut rectangle = zip(a, b, |a, b| [a.min(b), a.max(b)]);
    for (rect, natural) in rectangle.iter_mut().zip(natural) {
        let slack = 8.0 * f64::EPSILON * natural[0].abs().max(natural[1].abs()).max(1.0);
        if rect[0] < natural[0] - slack || rect[1] > natural[1] + slack {
            return Err("native Form join leaves its raw tensor domain".into());
        }
        // Match the canonical raw evaluator's endpoint read. The saved trim
        // endpoints are retained; only its constant clamped surface tails are
        // used for the physical image certificate.
        *rect = rect.map(|value| value.clamp(natural[0], natural[1]));
    }
    let center = vector_bounds(native.point);
    let radius_squared = radius.square();
    let mut chart = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
    for tile in native.tiles {
        for (range, [low, high]) in chart.iter_mut().zip(tile.uv) {
            range[0] = range[0].min(low);
            range[1] = range[1].max(high);
        }
    }
    if rectangle
        .into_iter()
        .zip(chart)
        .any(|([lo, hi], [a, b])| lo < a || hi > b)
    {
        return Err("native Form join escaped its retained tensor chart cover".into());
    }
    let mut restrictions = 0usize;
    for tile in native.tiles {
        spend(remaining, 1)?;
        if rectangle
            .into_iter()
            .zip(tile.uv)
            .any(|([lo, hi], [a, b])| hi < a || lo > b)
        {
            continue;
        }
        let connector = tile_rectangle_controls(tile, rectangle, remaining)?;
        restrictions += 1;
        for control in &connector {
            spend(remaining, 12)?;
            let point = [control.x, control.y, control.z]
                .map(|x| Interval::point(x).div(Interval::point(control.w)));
            let squared = zip(point, center, Interval::sub)
                .into_iter()
                .fold(Interval::ZERO, |sum, v| sum.add(v.square()));
            if !squared.is_finite() || squared.hi > radius_squared.lo {
                return Err(
                    "raw nonplanar Form join exceeds its recorded shared native vertex tolerance"
                        .into(),
                );
            }
        }
    }
    if restrictions == 0 {
        return Err("native Form join has no exact covered connector restriction".into());
    }
    let mut uv: [[f64; 2]; 2] = zip(a, b, |a, b| [a.min(b), a.max(b)]);
    let mut retained = 0usize;
    for root in native.tiles {
        spend(remaining, root.controls.len())?;
        let mut pending = vec![(root.clone(), 0usize)];
        while let Some((tile, depth)) = pending.pop() {
            spend(remaining, tile.controls.len().saturating_mul(8))?;
            let bounds = tile_world_bounds(&tile)?;
            if ball_misses_box(bounds, center, radius_squared) {
                continue;
            }
            let diameter = bounds.into_iter().fold(Interval::ZERO, |sum, bound| {
                sum.add(
                    Interval::point(bound.hi)
                        .sub(Interval::point(bound.lo))
                        .square(),
                )
            });
            if diameter.hi <= radius_squared.lo || depth == MAX_DEPTH {
                retained += 1;
                if retained > MAX_CONTROLS {
                    return Err("native Form join preimage cover exceeds its tile budget".into());
                }
                for (range, [low, high]) in uv.iter_mut().zip(tile.uv) {
                    range[0] = range[0].min(low);
                    range[1] = range[1].max(high);
                }
                continue;
            }
            // Pick the split whose still-possible children have the tighter
            // world cover. In particular a collapsed side refines across its
            // width instead of exponentially subdividing the whole pole.
            spend(
                remaining,
                tile.controls
                    .len()
                    .saturating_mul(2 * (tile.degree[0] + tile.degree[1] + 2) + 8),
            )?;
            let choices = [split_tile(&tile, 0)?, split_tile(&tile, 1)?];
            let mut best = None;
            for children in choices {
                let mut score = 0.0_f64;
                let mut possible = Vec::new();
                for child in children {
                    let bounds = tile_world_bounds(&child)?;
                    if ball_misses_box(bounds, center, radius_squared) {
                        continue;
                    }
                    score += bounds.iter().map(|range| range.hi - range.lo).sum::<f64>();
                    possible.push(child);
                }
                if !score.is_finite() {
                    return Err("native Form join preimage bounds overflowed".into());
                }
                if best.as_ref().is_none_or(|(old, _)| score < *old) {
                    best = Some((score, possible));
                }
            }
            let (_, children) =
                best.ok_or("native Form join preimage lost its subdivision choice")?;
            pending.extend(children.into_iter().map(|child| (child, depth + 1)));
        }
    }
    let world = center.map(|v| [v.sub(radius).lo, v.add(radius).hi]);
    if uv
        .iter()
        .flatten()
        .chain(world.iter().flatten())
        .any(|x| !x.is_finite())
    {
        return Err("native Form join uncertainty bounds overflowed".into());
    }
    output.joins.push(JoinBand { uv, world });
    output.curves.push(vec![
        HPoint::weighted(Vec3::new(a[0], a[1], 0.0), 1.0),
        HPoint::weighted(Vec3::new(b[0], b[1], 0.0), 1.0),
    ]);
    Ok(())
}
/// Tensor de Casteljau restriction of a UV rectangle, including zero-width
/// sides. Intervals round the normalized parameters outward; no knot snapping,
/// chord substitution or inverse-nearest-point repair is involved.
fn tile_rectangle_controls(
    tile: &Tile,
    rectangle: [[f64; 2]; 2],
    remaining: &mut usize,
) -> Result<Vec<HPoint>> {
    let [p, q] = tile.degree;
    if p == 0
        || q == 0
        || p > MAX_DEGREE
        || q > MAX_DEGREE
        || tile.controls.len() != (p + 1) * (q + 1)
        || !valid_controls(&tile.controls)
    {
        return Err("invalid native Form connector tensor".into());
    }
    spend(
        remaining,
        tile.controls.len().saturating_mul(2 * (p + q + 2)),
    )?;
    let ranges: [[f64; 2]; 2] = zip(tile.uv, rectangle, |uv, rect| {
        let width = Interval::point(uv[1]).sub(Interval::point(uv[0]));
        let low = Interval::point(rect[0].max(uv[0]))
            .sub(Interval::point(uv[0]))
            .div(width);
        let high = Interval::point(rect[1].min(uv[1]))
            .sub(Interval::point(uv[0]))
            .div(width);
        [low.lo.max(0.0), high.hi.min(1.0)]
    });
    if ranges
        .iter()
        .any(|r| r.iter().any(|x| !x.is_finite()) || r[0] > r[1])
    {
        return Err("native Form connector parameter bound is unresolved".into());
    }
    let restrict = |row: &[HPoint], range: [f64; 2]| -> Result<Vec<HPoint>> {
        let result = if range[0] == range[1] {
            vec![eval_curve(row, range[0])?]
        } else {
            restricted_controls(row, range)?
        };
        if !valid_controls(&result) {
            return Err("native Form connector restriction has invalid positive weights".into());
        }
        Ok(result)
    };
    let rows = tile
        .controls
        .chunks_exact(p + 1)
        .map(|row| restrict(row, ranges[0]))
        .collect::<Result<Vec<_>>>()?;
    let width = rows
        .first()
        .ok_or("native Form connector has no tensor rows")?
        .len();
    let mut result = Vec::new();
    for column in 0..width {
        let points = rows
            .iter()
            .map(|row| {
                row.get(column)
                    .copied()
                    .ok_or("native Form connector column is incomplete")
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        result.extend(restrict(&points, ranges[1])?);
    }
    Ok(result)
}
fn tile_world_bounds(tile: &Tile) -> Result<[Interval; 3]> {
    let [p, q] = tile.degree;
    if p == 0
        || q == 0
        || p > MAX_DEGREE
        || q > MAX_DEGREE
        || tile.controls.len() != (p + 1) * (q + 1)
        || !valid_controls(&tile.controls)
    {
        return Err("invalid native Form join tile coefficients".into());
    }
    let mut bounds = [Interval {
        lo: f64::INFINITY,
        hi: f64::NEG_INFINITY,
    }; 3];
    for point in &tile.controls {
        for (bound, value) in bounds.iter_mut().zip([point.x, point.y, point.z]) {
            let coordinate = Interval::point(value).div(Interval::point(point.w));
            if !coordinate.is_finite() {
                return Err("native Form join tile bound overflowed".into());
            }
            bound.lo = bound.lo.min(coordinate.lo);
            bound.hi = bound.hi.max(coordinate.hi);
        }
    }
    Ok(bounds)
}
fn ball_misses_box(bounds: [Interval; 3], center: [Interval; 3], radius_squared: Interval) -> bool {
    let squared = zip(bounds, center, Interval::sub)
        .into_iter()
        .fold(Interval::ZERO, |sum, v| sum.add(v.square()));
    squared.is_finite() && squared.lo > radius_squared.hi
}

fn restricted_controls(row: &[HPoint], [a, b]: [f64; 2]) -> Result<Vec<HPoint>> {
    // Cutting first at b, then at a/b works even on a subnormal side strip;
    // a geometric tolerance on knots would collapse that bounded interval.
    let points: Vec<_> = row.iter().map(|p| p.to_array()).collect();
    let (left, _) = crate::eval::query::split_at(&points, b);
    let (_, part) = crate::eval::query::split_at(&left, a / b);
    Ok(part.into_iter().map(control).collect())
}
fn close_uv(
    a: [f64; 2],
    b: [f64; 2],
    domain: Option<&Domain>,
    tiles: &[Tile],
    trims: &mut Vec<Vec<HPoint>>,
    remaining: &mut usize,
) -> Result<()> {
    if a == b {
        return Ok(());
    }
    let domain = domain.ok_or("raw planar Form pcurves do not close")?;
    let fixed = |i: usize| {
        a.get(i)
            .zip(b.get(i))
            .zip(domain.get(i))
            .is_some_and(|((&a, &b), ends)| a == b && ends.contains(&a))
    };
    let (fixed_u, fixed, lo, hi) = if fixed(0) {
        (true, a[0], a[1].min(b[1]), a[1].max(b[1]))
    } else if fixed(1) {
        (false, a[1], a[0].min(b[0]), a[0].max(b[0]))
    } else {
        return Err("raw Form pcurves do not close on a surface side".into());
    };
    let mut point = None;
    let mut covered = lo;
    for tile in tiles {
        spend(remaining, 1)?;
        let (side_range, side_degree, [start, end], degree) = if fixed_u {
            (tile.uv[0], tile.degree[0], tile.uv[1], tile.degree[1])
        } else {
            (tile.uv[1], tile.degree[1], tile.uv[0], tile.degree[0])
        };
        let side = if fixed == side_range[0] {
            0
        } else if fixed == side_range[1] {
            side_degree
        } else {
            continue;
        };
        let (low, high) = (lo.max(start), hi.min(end));
        if low >= high {
            continue;
        }
        if low > covered {
            return Err("uncovered Form pole restriction".into());
        }
        let mut row = Vec::new();
        spend(remaining, (degree + 1).pow(2))?;
        for i in 0..=degree {
            let (u, v) = if fixed_u { (side, i) } else { (i, side) };
            row.push(
                *tile
                    .controls
                    .get(v * (tile.degree[0] + 1) + u)
                    .ok_or("missing Form pole coefficient")?,
            );
        }
        let range = [
            (low - start) / (end - start),
            (high - start) / (end - start),
        ];
        for h in restricted_controls(&row, range)? {
            let p = h.project().ok_or("invalid collapsed Form pole")?;
            if point.is_some_and(|q| q != p) {
                return Err("raw Form trim gap is not an exact collapsed surface side".into());
            }
            point = Some(p);
        }
        covered = high;
    }
    if point.is_none() || covered < hi {
        return Err("uncovered Form pole restriction".into());
    }
    trims.push(vec![
        HPoint::weighted(Vec3::new(a[0], a[1], 0.), 1.),
        HPoint::weighted(Vec3::new(b[0], b[1], 0.), 1.),
    ]);
    Ok(())
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
