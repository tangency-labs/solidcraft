//! Prepare the retained parametric surface and authorize trim joins against native vertex tolerances.
use super::{
    control, enclosure, spend, valid_controls, zip, HPoint, Interval, JoinBand, PreparedFace,
    Result, Tile, TrimEndpoint, TrimPiece, Vec3, MAX_CONTROLS, MAX_DEGREE, MAX_DEPTH,
};
use crate::eval::vec::VecExt;
use crate::eval::{form_guide_curves::restrict_bezier_spans, spline::EvalSurface, SurfaceEval};
use std::collections::BTreeMap;
type Domain = [[f64; 2]; 2];

/// Builds one native face from its canonical surface and oriented stored pcurves.
pub struct FaceBuilder {
    surface: SurfaceEval,
    domain: Option<Domain>,
    join_chart: Option<Vec<Tile>>,
    face: PreparedFace,
    trim_controls: usize,
}

fn trim_count(previous: usize, add: usize) -> Result<usize> {
    let total = previous.saturating_add(add);
    if total > MAX_CONTROLS {
        return Err("Form face trim extraction exceeds its coefficient budget".into());
    }
    Ok(total)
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
        let (tiles, natural) = surface_tiles(&surface, domain, remaining)?;
        // Native vertices can straddle independently rounded trim endpoints.
        // Keep the original single patch available for their topology proof.
        let join_chart = match (&surface, natural) {
            (SurfaceEval::Eval(EvalSurface::Nurbs(net), _), Some(chart))
                if chart != domain && net.count() == net.degree().map(|d| d + 1) =>
            {
                Some(surface_tiles(&surface, chart, remaining)?.0)
            }
            _ => None,
        };
        Ok(Self {
            surface,
            domain: natural,
            join_chart,
            face: PreparedFace {
                native_face,
                tiles,
                trims: Vec::new(),
                trim_bounds: BTreeMap::new(),
                joins: Vec::new(),
            },
            trim_controls: 0,
        })
    }
    /// Append native source restrictions and preserve their projective endpoints.
    pub fn append(&mut self, pieces: Vec<TrimPiece>) -> Result<[TrimEndpoint; 2]> {
        let start = pieces.first().ok_or("missing Form trim start")?.end(true)?;
        let end = pieces.last().ok_or("missing Form trim end")?.end(false)?;
        let mut count = self.trim_controls;
        if pieces.len() > MAX_CONTROLS.saturating_sub(self.face.trims.len()) {
            return Err("Form face trim extraction exceeds its coefficient budget".into());
        }
        for span in &pieces {
            let piece = &span.nominal;
            count = trim_count(count, piece.len())?;
            if !(2..=MAX_DEGREE + 1).contains(&piece.len()) {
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
        for span in pieces {
            // The interval path accepts the full positive normal weight range,
            // including the smallest normal at which the scalar HLR projector stops.
            let bounds = span.bounds.or_else(|| {
                span.nominal
                    .iter()
                    .any(|h| h[3] == f64::MIN_POSITIVE)
                    .then(|| {
                        span.nominal
                            .iter()
                            .map(|h| h.map(Interval::point))
                            .collect()
                    })
            });
            if let Some(bounds) = bounds {
                self.face.trim_bounds.insert(self.face.trims.len(), bounds);
            }
            self.face
                .trims
                .push(span.nominal.into_iter().map(control).collect());
        }
        Ok([start, end])
    }
    /// Certify a connector whose oriented edges share this stored native vertex.
    pub fn join(
        &mut self,
        a: impl Into<TrimEndpoint>,
        b: impl Into<TrimEndpoint>,
        point: Vec3,
        vertex_tolerance: f64,
        edge_tolerances: [f64; 2],
        remaining: &mut usize,
    ) -> Result<()> {
        let a = a.into();
        let b = b.into();
        let index = self.face.trims.len();
        let next = if a.same(b) {
            self.trim_controls
        } else {
            trim_count(self.trim_controls, 2)?
        };
        close_native_uv(
            a,
            b,
            &self.surface,
            self.domain.as_ref(),
            &NativeJoin {
                point,
                vertex_tolerance,
                edge_tolerances,
                tiles: self.join_chart.as_deref().unwrap_or(&self.face.tiles),
            },
            JoinOutput {
                curves: &mut self.face.trims,
                joins: &mut self.face.joins,
            },
            remaining,
        )?;
        if self.face.trims.len() != index {
            let ends = [a.connector_control(), b.connector_control()];
            if ends.iter().flatten().any(|r| r.lo != r.hi) {
                self.face.trim_bounds.insert(index, Vec::from(ends));
            }
        }
        self.trim_controls = next;
        Ok(())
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
        SurfaceEval::Eval(EvalSurface::Plane { origin, du, dv }, _) => {
            let mut bounds = Vec::new();
            let mut controls = Vec::with_capacity(4);
            for v in domain[1] {
                for u in domain[0] {
                    let ou = zip(vector_bounds(*origin), vector_bounds(*du), |o, d| {
                        o.add(d.scale(u))
                    });
                    let [x, y, z] = zip(ou, vector_bounds(*dv), |o, d| o.add(d.scale(v)));
                    bounds.push([x, y, z, Interval::point(1.0)]);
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
                    enclosed: Tile::restriction(&controls, bounds)?,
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
            if single_patch && natural == domain {
                let controls = ctrl.iter().copied().map(control).collect::<Vec<_>>();
                if !valid_controls(&controls) {
                    return Err("invalid Form surface coefficients".into());
                }
                return Ok((
                    vec![Tile {
                        degree,
                        uv: natural,
                        enclosed: None,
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
            let u_basis =
                enclosure::Extraction::spans(&knots[0], degree[0], count[0], domain[0], remaining)?;
            let v_basis =
                enclosure::Extraction::spans(&knots[1], degree[1], count[1], domain[1], remaining)?;
            let mut tiles = Vec::new();
            let mut tile_controls = 0usize;
            for (u_index, u) in first.iter().enumerate() {
                let basis = u_basis
                    .get(u_index)
                    .filter(|b| b.range == u.parameter)
                    .ok_or("missing native Form U extraction span")?;
                let bounds_columns = basis.columns(net, remaining)?;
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
                    let uv = [u.parameter, v.parameter];
                    let bounds = v_basis
                        .get(v_index)
                        .filter(|b| b.range == v.parameter)
                        .ok_or("missing native Form V extraction span")?
                        .tile(&bounds_columns, remaining)?;
                    tiles.push(Tile {
                        degree,
                        uv,
                        enclosed: Tile::restriction(&controls, bounds)?,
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
    a: impl Into<TrimEndpoint>,
    b: impl Into<TrimEndpoint>,
    surface: &SurfaceEval,
    spline: Option<&Domain>,
    native: &NativeJoin<'_>,
    output: JoinOutput<'_>,
    remaining: &mut usize,
) -> Result<()> {
    let JoinOutput {
        curves: trims,
        joins,
    } = output;
    let [first_end, last_end] = [a.into(), b.into()];
    let [a, b] = [first_end.nominal, last_end.nominal];
    let rectangle = zip(first_end.uv, last_end.uv, Interval::hull);
    if rectangle.iter().any(|r| !r.is_finite())
        || a.iter().chain(b.iter()).any(|value| !value.is_finite())
    {
        return Err("native Form join endpoints must be finite".into());
    }
    if first_end.same(last_end) {
        return Ok(());
    }
    if closes_at_pole(
        rectangle.map(|r| r.lo),
        rectangle.map(|r| r.hi),
        surface,
        spline,
        remaining,
    )? {
        trims.push(vec![
            HPoint::weighted(Vec3::new(a[0], a[1], 0.), 1.),
            HPoint::weighted(Vec3::new(b[0], b[1], 0.), 1.),
        ]);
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
        let SurfaceEval::Eval(EvalSurface::Nurbs(net), _) = surface else {
            return Err("unsupported native Form join surface".into());
        };
        return close_nurbs_native_uv(
            [first_end, last_end],
            net,
            spline,
            native,
            radius,
            &mut JoinOutput {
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
    let lifted = |uv: [Interval; 2]| {
        zip(zip(origin, du, |o, u| o.add(u.mul(uv[0]))), dv, |o, v| {
            o.add(v.mul(uv[1]))
        })
    };
    let first: [Interval; 3] = lifted(first_end.uv);
    let last: [Interval; 3] = lifted(last_end.uv);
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
        rectangle,
        |(c, w), r| [c.sub(w).lo.min(r.lo), c.add(w).hi.max(r.hi)],
    );
    let world = zip(point, zip(first, last, Interval::hull), |p, ends| {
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
    [first, last]: [TrimEndpoint; 2],
    net: &crate::eval::spline::Nurbs,
    surface: &Domain,
    native: &NativeJoin<'_>,
    radius: Interval,
    output: &mut JoinOutput<'_>,
    remaining: &mut usize,
) -> Result<()> {
    if native.tiles.is_empty() {
        return Err("native Form join has no retained tensor tiles".into());
    }
    let [a, b] = [first.nominal, last.nominal];
    let original_rectangle = zip(first.uv, last.uv, Interval::hull).map(Interval::pair);
    let natural = *surface;
    let mut rectangle = original_rectangle;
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
    spend(remaining, native.tiles.len())?;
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
        let chart = enclosure::ChartSpan::new(net, tile.uv)?;
        let clipped = zip(tile.uv, rectangle, |[u, v], [a, b]| [u.max(a), v.min(b)]);
        let mut pending = vec![(clipped, 0usize)];
        while let Some((part, depth)) = pending.pop() {
            let bounds = chart.bounds(part, remaining)?;
            let squared = zip(bounds, center, Interval::sub)
                .into_iter()
                .fold(Interval::ZERO, |sum, x| sum.add(x.square()));
            if squared.is_finite() && squared.hi <= radius_squared.lo {
                continue;
            }
            // Cartesian bounds can include corners beyond the ball even when
            // the complete connector stays inside. Refine both closed children.
            let widths = part.map(|[a, b]| b - a);
            let axis = usize::from(widths[1] > widths[0]);
            let split =
                enclosure::children(part, axis).or_else(|| enclosure::children(part, 1 - axis));
            if squared.lo > radius_squared.hi || depth == MAX_DEPTH || split.is_none() {
                return Err(
                    "raw nonplanar Form join exceeds its recorded shared native vertex tolerance"
                        .into(),
                );
            }
            if let Some(children) = split {
                pending.extend(children.into_iter().map(|child| (child, depth + 1)));
            }
        }
        restrictions += 1;
    }
    if restrictions == 0 {
        return Err("native Form join has no exact covered connector restriction".into());
    }
    let mut uv = original_rectangle;
    for root in native.tiles {
        let chart = enclosure::ChartSpan::new(net, root.uv)?;
        if let Some(part) = preimage_cover(&chart, root.uv, center, radius_squared, remaining)? {
            uv = join_rectangles(uv, part);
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
fn join_rectangles(a: Domain, b: Domain) -> Domain {
    zip(a, b, |[lo, hi], [u, v]| [lo.min(u), hi.max(v)])
}

fn quarters([lo, hi]: [f64; 2]) -> impl Iterator<Item = [f64; 2]> {
    let middle = lo.midpoint(hi);
    let a = lo.midpoint(middle);
    let b = middle.midpoint(hi);
    [[lo, a], [a, middle], [middle, b], [b, hi]]
        .into_iter()
        .filter(|[a, b]| a < b)
}

/// This proof returns one UV bounding rectangle, even for multiple preimages.
/// Contract that rectangle instead of enumerating all the cells inside it.
/// Each partition covers the parent, including cuts merged by rounding. Only
/// a certified miss can remove a cell; the hull of the survivors is therefore
/// an outer cover of every preimage on this original spline span.
fn preimage_cover(
    chart: &enclosure::ChartSpan<'_>,
    mut part: Domain,
    center: [Interval; 3],
    radius_squared: Interval,
    remaining: &mut usize,
) -> Result<Option<Domain>> {
    for _ in 0..MAX_DEPTH {
        let bounds = chart.bounds(part, remaining)?;
        if ball_misses_box(bounds, center, radius_squared) {
            return Ok(None);
        }
        let diameter = bounds.into_iter().fold(Interval::ZERO, |sum, b| {
            sum.add(Interval::point(b.hi).sub(Interval::point(b.lo)).square())
        });
        if diameter.hi <= radius_squared.lo {
            break;
        }
        let mut next = None;
        for u in quarters(part[0]) {
            let rows = chart.u_rows(u, remaining)?;
            for v in quarters(part[1]) {
                let cell = [u, v];
                if !ball_misses_box(
                    chart.v_bounds(rows.clone(), v, remaining)?,
                    center,
                    radius_squared,
                ) {
                    next = Some(next.map_or(cell, |cover| join_rectangles(cover, cell)));
                }
            }
        }
        let Some(next) = next else {
            return Ok(None);
        };
        if next == part {
            break;
        }
        part = next;
    }
    Ok(Some(part))
}

fn ball_misses_box(bounds: [Interval; 3], center: [Interval; 3], radius_squared: Interval) -> bool {
    let squared = zip(bounds, center, Interval::sub)
        .into_iter()
        .fold(Interval::ZERO, |sum, v| sum.add(v.square()));
    squared.is_finite() && squared.lo > radius_squared.hi
}

/// A clamped boundary evaluates to its original control row. Every basis
/// function supported inside the open gap contributes a positive multiple
/// of the same homogeneous point when that entire side is a pole.
fn closes_at_pole(
    a: [f64; 2],
    b: [f64; 2],
    surface: &SurfaceEval,
    domain: Option<&Domain>,
    remaining: &mut usize,
) -> Result<bool> {
    let (SurfaceEval::Eval(EvalSurface::Nurbs(net), _), Some(domain)) = (surface, domain) else {
        return Ok(false);
    };
    let [nu, nv] = net.count();
    let [pu, pv] = net.degree();
    let [uk, vk] = net.knots();
    let u = ([a[0], b[0]], domain[0], nu, pu, uk);
    let v = ([a[1], b[1]], domain[1], nv, pv, vk);
    let (side_axis, gap_axis, fixed_u) = if a[0] == b[0] && domain[0].contains(&a[0]) {
        (u, v, true)
    } else if a[1] == b[1] && domain[1].contains(&a[1]) {
        (v, u, false)
    } else {
        return Ok(false);
    };
    let ([fixed, _], side_domain, side_count, side_degree, side_knots) = side_axis;
    let ([from, to], gap_domain, _, gap_degree, gap_knots) = gap_axis;
    let (lo, hi) = (from.min(to), from.max(to));
    if lo < gap_domain[0] || hi > gap_domain[1] {
        return Ok(false);
    }
    let first = fixed == side_domain[0];
    let mult = side_degree + 1;
    spend(remaining, mult)?;
    let side = if first {
        0
    } else {
        side_count.checked_sub(1).ok_or("missing Form pole side")?
    };
    let end_knots = if first {
        side_knots.get(..mult)
    } else {
        side_knots.get(side_count..)
    };
    if !end_knots.is_some_and(|k| k.len() == mult && k.iter().all(|&x| x == fixed)) {
        return Ok(false);
    }
    let mut previous: Option<[f64; 4]> = None;
    for (i, span) in gap_knots.windows(gap_degree + 2).enumerate() {
        spend(remaining, 1)?;
        let [start, .., end] = span else {
            return Err("invalid Form pole knot span".into());
        };
        if *start >= hi || *end <= lo {
            continue;
        }
        let [u, v] = if fixed_u { [side, i] } else { [i, side] };
        let point = *net
            .ctrl()
            .get(v * nu + u)
            .ok_or("missing Form pole coefficient")?;
        spend(remaining, 4)?;
        if let Some(other) = previous {
            let equal = if point[3] == other[3] {
                point == other
            } else {
                let [x, y, z, w] = point;
                let [ox, oy, oz, ow] = other;
                [x, y, z].into_iter().zip([ox, oy, oz]).all(|(c, oc)| {
                    crate::geom::expansion::diff_products_sign(c, ow, oc, w) == Some(0)
                })
            };
            if !equal {
                return Ok(false);
            }
        } else {
            previous = Some(point);
        }
    }
    Ok(previous.is_some())
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
