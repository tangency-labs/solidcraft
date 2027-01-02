//! Point cloud files read for a design's point cloud (#5151): PLY ([`crate::ply`]), PCD
//! ([`crate::pcd`]), E57 ([`crate::e57`]) and XYZ text (`x y z` per line, optionally followed by
//! `r g b`, or by an intensity and then `r g b` as PTS files write it; spaces, tabs, commas or
//! semicolons between the values; an ASC file is the same text). A file with more points than asked for is thinned
//! evenly (every n-th point). The points are kept relative to the first one, in single precision.

use cad_geom::min_spacing::MinSpacing;
use cad_values::Vec3;
use solidcraft_doc::point_cloud::{MAX_COORD, MAX_POINTS};

use crate::{IoError, Result};

/// Largest point cloud file read when the preference has not raised the limit. The limit in
/// force is [`crate::limits::Kind::PointCloud`]'s.
pub const MAX_POINT_CLOUD_BYTES: usize = 1 << 30;
/// Points kept from a file unless asked for another number.
pub const DEFAULT_MAX_POINTS: usize = 5_000_000;
/// Is this a point cloud file we read (`.ply`, `.pcd`, `.e57`, `.xyz`, `.pts`, `.asc`, any case)?
pub fn is_point_cloud_path(path: &str) -> bool {
    crate::formats::target_of(path) == Some(crate::formats::ImportTarget::PointCloud)
}

/// Is this a PLY file (`.ply`, any case)?
pub fn is_ply_path(path: &str) -> bool {
    has_extension(path, &["ply"])
}

/// Does `path` end in one of `extensions`, in any case?
fn has_extension(path: &str, extensions: &[&str]) -> bool {
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// A point cloud as read from a file, in millimetres.
#[derive(Debug, Default)]
pub struct CloudFile {
    /// The first point kept: the others are relative to it.
    pub origin: Vec3,
    /// x, y, z per point, from `origin`.
    pub points: Vec<f32>,
    /// r, g, b per point, or empty when the file has no colours.
    pub colors: Vec<u8>,
    /// Points in the file.
    pub source_points: u64,
    /// Segments and triangles (PLY) and the file's other properties (PLY, PCD).
    pub complex: solidcraft_doc::point_cloud::Complex,
    pub warnings: Vec<String>,
}

/// Points kept as they are read.
struct Keep {
    scale: f64,
    origin: Option<Vec3>,
    out: CloudFile,
    colored: bool,
    bad: u64,
    max: usize,
}

/// A file's point in millimetres, or `None` when it is not a number or out of range.
fn scaled_point([x, y, z]: [f64; 3], scale: f64) -> Option<Vec3> {
    let p = Vec3::new(x, y, z) * scale;
    [p.x, p.y, p.z].iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD).then_some(p)
}

/// A point as the cloud stores it, from the first one kept.
fn stored(p: Vec3, origin: Vec3) -> [f32; 3] {
    let d = p - origin;
    [d.x as f32, d.y as f32, d.z as f32]
}

/// How a file is thinned as it is read.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Thin {
    /// The most points kept. A file with more keeps every n-th, unless a spacing thins it.
    pub max: usize,
    /// Millimetres in one of the file's units.
    scale: f64,
    /// The least distance between two points kept (mm).
    pub spacing: Option<f64>,
}

impl From<&crate::formats::ReadOptions> for Thin {
    fn from(o: &crate::formats::ReadOptions) -> Self {
        Thin { max: o.max_points.clamp(1, MAX_POINTS), scale: o.mm_per_unit, spacing: o.spacing }
    }
}

/// By count alone.
impl From<usize> for Thin {
    fn from(max: usize) -> Self {
        Thin { max: max.max(1), scale: 1.0, spacing: None }
    }
}

impl Thin {
    /// Does a file of `points` have to be counted before it is read, to know which are kept?
    pub fn counts(&self, points: u64) -> bool {
        self.spacing.is_none() && points > self.max as u64
    }
    /// One point in how many is kept of `eligible`; 1 with a spacing, which goes by distance.
    pub fn stride(&self, eligible: u64) -> u64 {
        if self.spacing.is_some() { 1 } else { eligible.div_ceil(self.max.max(1) as u64).max(1) }
    }
    /// Chooses among `eligible` points, taken one by one in the file's order.
    pub fn picker(&self, eligible: u64) -> Result<Picker> {
        let apart = match self.spacing {
            None => None,
            // From the first point, the others are at most twice the largest coordinate away.
            Some(s) => Some(MinSpacing::new(s, 2.0 * MAX_COORD).ok_or_else(|| IoError::Invalid("the spacing must be a positive length".into()))?),
        };
        Ok(Picker { thin: *self, stride: self.stride(eligible), seen: 0, origin: None, apart })
    }
}

/// What becomes of a point of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    Keep,
    /// Thinned out.
    Drop,
    /// Has no position the cloud can hold. Only a spacing asks: by count, the reader passes such
    /// a point on and it is left out later.
    Unread,
}

/// Chooses which of a file's points are kept. It depends on the points and their order alone.
pub(crate) struct Picker {
    thin: Thin,
    stride: u64,
    seen: u64,
    origin: Option<Vec3>,
    apart: Option<MinSpacing>,
}

impl Picker {
    pub fn take(&mut self, point: [f64; 3]) -> Result<Pick> {
        let Some(apart) = &mut self.apart else {
            self.seen += 1;
            return Ok(if (self.seen - 1).is_multiple_of(self.stride) { Pick::Keep } else { Pick::Drop });
        };
        let Some(p) = scaled_point(point, self.thin.scale) else { return Ok(Pick::Unread) };
        // The distances are those of the points as they are stored.
        if !apart.offer(stored(p, *self.origin.get_or_insert(p))) {
            return Ok(Pick::Drop);
        }
        if apart.kept().len() > self.thin.max {
            return Err(IoError::Invalid(format!(
                "more than {} points are left at a spacing of {} mm; use a larger spacing, or raise `max_points`",
                self.thin.max,
                self.thin.spacing.unwrap_or_default()
            )));
        }
        Ok(Pick::Keep)
    }
}

impl Keep {
    fn scaled_point(&self, p: [f64; 3]) -> Option<Vec3> {
        scaled_point(p, self.scale)
    }

    fn push(&mut self, coordinates: [f64; 3], rgb: Option<[u8; 3]>) {
        let Some(p) = self.scaled_point(coordinates) else {
            self.bad += 1;
            return;
        };
        if self.out.points.len() / 3 >= self.max {
            self.bad += 1;
            return;
        }
        let o = *self.origin.get_or_insert(p);
        self.out.points.extend(stored(p, o));
        if self.colored {
            self.out.colors.extend(rgb.unwrap_or([255; 3]));
        }
    }
}

/// Read a PLY, PCD, E57 or XYZ file (by `file`'s extension; a file starting with `ply` is PLY
/// whatever its name) whose lengths are `scale` millimetres each, keeping at most `max_points`
/// points.
pub fn read_point_cloud(bytes: &[u8], file: &str, scale: f64, max_points: usize) -> Result<CloudFile> {
    crate::formats::read_cloud(bytes, file, &crate::formats::ReadOptions { mm_per_unit: scale, max_points, ..Default::default() })
}

/// Reads the points of a file, with their properties beside them, thinned as asked.
pub(crate) type CloudTable = fn(&[u8], Thin) -> Result<crate::ply_complex::PlyCloud>;

/// The cloud of a file, in the units and thinned as `options` say: its points as `table` reads
/// them, or lines of numbers without one.
pub(crate) fn read_with(bytes: &[u8], options: &crate::formats::ReadOptions, table: Option<CloudTable>) -> Result<CloudFile> {
    let thin = Thin::from(options);
    let mut keep = Keep { scale: thin.scale, origin: None, out: CloudFile::default(), colored: false, bad: 0, max: thin.max };
    let table = table.map(|read| read(bytes, thin)).transpose()?;
    let (stride, thinned);
    if let Some(r) = table {
        // Points without a position were left out before thinning: they count as unread.
        keep.bad += r.skipped;
        stride = r.vertices.saturating_sub(r.skipped).div_ceil(r.positions.len().max(1) as u64).max(1);
        thinned = r.vertices.saturating_sub(r.skipped) > r.positions.len() as u64;
        keep.colored = r.colors.is_some();
        let colors = r.colors.unwrap_or_default();
        let mut read = Vec::with_capacity(r.positions.len());
        for (i, p) in r.positions.iter().enumerate() {
            let bad = keep.bad;
            keep.push(*p, colors.get(i).copied());
            read.push(keep.bad == bad);
        }
        // A point left out takes with it its numbers and whatever ends on it.
        let (complex, cut) = if keep.bad > 0 { r.complex.induced(&read) } else { (r.complex, 0) };
        if cut > 0 {
            keep.out.warnings.push(format!("{cut} segment(s) and triangle(s) left out, since a point they end on could not be read"));
        }
        if r.bad_faces > 0 {
            keep.out.warnings.push(format!("{} face(s) could not be read and were left out", r.bad_faces));
        }
        if r.cells_left_out > 0 {
            keep.out.warnings.push(format!("{} edge(s) and face(s) left out, since thinning the points would cut them", r.cells_left_out));
        }
        keep.out.source_points = r.vertices;
        keep.out.complex = complex;
    } else {
        (stride, thinned) = read_xyz(bytes, &mut keep, thin)?;
    }
    let mut out = keep.out;
    if out.points.is_empty() {
        return Err(IoError::Invalid("the file has no points SolidCraft can read".into()));
    }
    if keep.bad > 0 {
        out.warnings.push(format!("{} point(s) could not be read and were left out", keep.bad));
    }
    if let Some(spacing) = thin.spacing {
        if thinned {
            out.warnings.push(format!("{} of the file's {} points kept (at least {spacing} mm apart)", out.points.len() / 3, out.source_points));
        }
    } else if stride > 1 {
        out.warnings.push(format!("{} of the file's {} points kept (one in {stride})", out.points.len() / 3, out.source_points));
    }
    out.origin = keep.origin.unwrap_or(Vec3::ZERO);
    Ok(out)
}

/// The numbers of an XYZ line, or `None` for a line that isn't data.
fn numbers(line: &str, out: &mut Vec<f64>) -> bool {
    out.clear();
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
        return false;
    }
    // Where commas are decimal marks, only spaces, tabs and semicolons part the numbers.
    let decimal_commas = has_decimal_commas(line);
    let parts = |c: char| matches!(c, ' ' | '\t' | ';') || (c == ',' && !decimal_commas);
    for tok in line.split(parts).filter(|t| !t.is_empty()) {
        let number = if decimal_commas { tok.replace(',', ".").parse::<f64>() } else { tok.parse::<f64>() };
        match number {
            Ok(v) if out.len() < 16 => out.push(v),
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    true
}

/// Whether a line is written with decimal commas, as `1,5 2,5 3,5` or `1,5;2,5;3,5`: at least
/// the three fields of a point between spaces, tabs or semicolons, with a comma only ever
/// between the digits of one number. `1,2,3` and `4, 5, 6` are commas between numbers.
fn has_decimal_commas(line: &str) -> bool {
    let fields = || line.split([' ', '\t', ';']).filter(|t| !t.is_empty());
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let decimal = |field: &str| match field.split_once(',') {
        None => true,
        Some((whole, fraction)) => {
            // `1e2,3` is two numbers: with a point there it would be none.
            !field.contains('.')
                && digit(whole.chars().last())
                && digit(fraction.chars().next())
                && field.replacen(',', ".", 1).parse::<f64>().is_ok()
        }
    };
    line.contains(',') && fields().count() >= 3 && fields().all(decimal)
}

/// Read an XYZ file into `keep`; returns the thinning stride, and whether points were thinned out.
fn read_xyz(bytes: &[u8], keep: &mut Keep, thin: Thin) -> Result<(u64, bool)> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    // An ESRI grid is an ASC file too, but one of heights in rows: read as points it is nonsense.
    let first = crate::text_lines(text).find_map(|line| line.split_whitespace().next());
    if first.is_some_and(|word| word.eq_ignore_ascii_case("ncols")) {
        return Err(IoError::Invalid("the file is a grid of heights (an ESRI ASCII grid), not a list of points".into()));
    }
    let mut v = Vec::with_capacity(16);
    // Count point rows when the physical lines could exceed the cap. A PTS count line,
    // comments, blank lines and invalid rows are not part of the sampling stride.
    let long = thin.spacing.is_none() && crate::text_lines(text).nth(keep.max).is_some();
    let points = if long {
        crate::text_lines(text).filter(|line| numbers(line, &mut v) && v.len() >= 3 && keep.scaled_point([v[0], v[1], v[2]]).is_some()).count() as u64
    } else {
        1
    };
    let mut picker = thin.picker(points)?;
    // Where the colour is: after x, y, z (6 numbers), or after an intensity too (7, as PTS).
    let mut rgb_at: Option<Option<usize>> = None;
    let (mut data, mut thinned) = (0u64, false);
    for line in crate::text_lines(text) {
        if !numbers(line, &mut v) {
            if !line.trim().is_empty() && !line.trim_start().starts_with('#') && !line.trim_start().starts_with("//") {
                keep.bad += 1;
            }
            continue;
        }
        // A PTS file's first line is its count.
        if v.len() < 3 {
            if data > 0 || v.len() != 1 {
                keep.bad += 1;
            }
            continue;
        }
        data += 1;
        if keep.scaled_point([v[0], v[1], v[2]]).is_none() {
            keep.bad += 1;
            continue;
        }
        let at = *rgb_at.get_or_insert(match v.len() {
            6 => Some(3),
            n if n >= 7 => Some(4),
            _ => None,
        });
        keep.colored = at.is_some();
        if picker.take([v[0], v[1], v[2]])? != Pick::Keep {
            thinned = true;
            continue;
        }
        let rgb = at.and_then(|i| {
            let c = |k: usize| v.get(i + k).filter(|c| c.is_finite()).map(|c| c.round().clamp(0.0, 255.0) as u8);
            Some([c(0)?, c(1)?, c(2)?])
        });
        keep.push([v[0], v[1], v[2]], rgb);
    }
    keep.out.source_points = data;
    Ok((thin.stride(points), thinned))
}

#[cfg(test)]
mod tests {
    use solidcraft_doc::point_cloud::On;

    use super::*;

    fn read_spaced(bytes: &[u8], file: &str, scale: f64, max_points: usize, spacing: f64) -> Result<CloudFile> {
        let options = crate::formats::ReadOptions { mm_per_unit: scale, max_points, spacing: Some(spacing), ..Default::default() };
        crate::formats::read_cloud(bytes, file, &options)
    }

    fn xs(c: &CloudFile) -> Vec<f64> {
        c.points.chunks(3).map(|p| (c.origin.x + f64::from(p[0])).round()).collect()
    }

    /// Four points a unit apart, then two ten apart: at 2 mm every other one of the four goes and
    /// the sparse ones stay, with their own colours and numbers, the same from each format.
    #[test]
    fn a_spacing_thins_the_dense_part_alone_in_every_format() {
        let at = [0, 1, 2, 3, 13, 23];
        let head = "element vertex 6\nproperty float x\nproperty float y\nproperty float z\nproperty int n\n";
        let rows: String = at.iter().map(|x| format!("{x} 0 0 {}\n", x * 7)).collect();
        let ply = format!("ply\nformat ascii 1.0\n{head}end_header\n{rows}");
        let pcd = format!(
            "VERSION .7\nFIELDS x y z n\nSIZE 4 4 4 4\nTYPE F F F I\nCOUNT 1 1 1 1\nWIDTH 6\nHEIGHT 1\nVIEWPOINT 0 0 0 1 0 0 0\nPOINTS 6\nDATA ascii\n{rows}"
        );
        // A PTS file's count and a line of words are no points.
        let pts: String = "6\n".to_string() + &at.iter().map(|x| format!("{x} 0 0 5 {x} 0 0\n")).collect::<String>() + "the end\n";
        for (text, name) in [(&ply, "a.ply"), (&pcd, "a.pcd"), (&pts, "a.pts")] {
            let c = read_spaced(text.as_bytes(), name, 1.0, 4, 2.0).unwrap();
            assert_eq!((xs(&c), c.source_points), (vec![0.0, 2.0, 13.0, 23.0], 6), "{name}");
            assert!(c.warnings.iter().any(|w| w.contains("4 of the file's 6 points kept (at least 2 mm apart)")), "{name}: {:?}", c.warnings);
            if name == "a.pts" {
                assert_eq!(c.colors.chunks(3).map(|c| c[0]).collect::<Vec<_>>(), [0, 2, 13, 23]);
            } else {
                assert_eq!(&*c.complex.column("n", On::Point).unwrap().values.0, &[0.0, 14.0, 91.0, 161.0], "{name}");
            }
            // The spacing is millimetres, whatever the file's unit.
            assert_eq!(read_spaced(text.as_bytes(), name, 10.0, 6, 2.0).unwrap().points.len(), 18, "{name}");
            // One more than the limit is left: refused, never thinned again by count.
            let e = read_spaced(text.as_bytes(), name, 1.0, 3, 2.0).unwrap_err().to_string();
            assert!(e.contains("more than 3 points") && e.contains("2 mm"), "{name}: {e}");
            assert!(read_spaced(text.as_bytes(), name, 1.0, 6, f64::NAN).is_err(), "{name}");
        }
    }

    /// Edges and faces stay while every vertex does, and go when one is thinned out, wherever in
    /// the file they are; a vertex that can't be read takes only what ends on it.
    #[test]
    fn a_spacing_that_drops_a_vertex_leaves_the_edges_out() {
        let vertices = |far: &str| format!("0 0 0\n1 0 0\n{far} 0 0\n9 0 0\n");
        let vertex = "element vertex 4\nproperty float x\nproperty float y\nproperty float z\n";
        let edge = "element edge 2\nproperty int vertex1\nproperty int vertex2\nproperty int role\n";
        let edges = "0 1 5\n2 3 6\n";
        let file = |far: &str, edges_first: bool| {
            let v = vertices(far);
            let (h, b) =
                if edges_first { (format!("{edge}{vertex}"), format!("{edges}{v}")) } else { (format!("{vertex}{edge}"), format!("{v}{edges}")) };
            format!("ply\nformat ascii 1.0\n{h}end_header\n{b}")
        };
        for first in [false, true] {
            let all = read_spaced(file("5", first).as_bytes(), "a.ply", 1.0, 4, 1.0).unwrap();
            assert_eq!((all.points.len(), all.complex.segments.0.len(), all.warnings.len()), (12, 4, 0), "{:?}", all.warnings);
            let thin = read_spaced(file("5", first).as_bytes(), "a.ply", 1.0, 4, 2.0).unwrap();
            assert_eq!(xs(&thin), [0.0, 5.0, 9.0]);
            assert!(thin.complex.segments.0.is_empty() && thin.complex.columns.is_empty());
            assert!(thin.warnings.iter().any(|w| w.starts_with("2 edge(s) and face(s) left out")), "{:?}", thin.warnings);
            let unread = read_spaced(file("1e30", first).as_bytes(), "a.ply", 1.0, 4, 1.0).unwrap();
            assert_eq!((xs(&unread), &*unread.complex.segments.0), (vec![0.0, 1.0, 9.0], &[0, 1][..]));
        }
    }

    fn ply_points(n: usize) -> Vec<u8> {
        let mut b = format!(
            "ply\nformat binary_little_endian 1.0\nelement vertex {n}\nproperty float32 x\nproperty float32 y\nproperty float32 z\nend_header\n"
        )
        .into_bytes();
        for i in 0..n {
            for v in [i as f32, 0.5, 100_000.0] {
                b.extend(v.to_le_bytes());
            }
        }
        b
    }

    #[test]
    fn a_ply_in_metres_is_kept_relative_to_its_first_point_and_thinned() {
        let c = read_point_cloud(&ply_points(10), "scan.ply", 1000.0, 5).unwrap();
        assert_eq!(c.source_points, 10);
        assert_eq!(c.points.len(), 15, "every second point");
        assert_eq!(c.origin, Vec3::new(0.0, 500.0, 1e8));
        assert_eq!(&c.points[3..6], &[2000.0, 0.0, 0.0]);
        assert!(c.colors.is_empty());
        assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
        // A thinned file leaves out the edges thinning would cut, and says so.
        let edged = "ply\nformat ascii 1.0\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\n\
            element edge 2\nproperty int vertex1\nproperty int vertex2\nend_header\n0 0 0\n1 0 0\n2 0 0\n3 0 0\n0 1\n2 3\n";
        let e = read_point_cloud(edged.as_bytes(), "path.ply", 1.0, 2).unwrap();
        assert_eq!((e.points.len(), e.complex.segment_count()), (6, 0));
        assert!(e.warnings.iter().any(|w| w.starts_with("2 edge(s) and face(s) left out")), "{:?}", e.warnings);
        let all = read_point_cloud(&ply_points(10), "scan.PLY", 1.0, DEFAULT_MAX_POINTS).unwrap();
        assert_eq!((all.points.len(), all.warnings.len()), (30, 0));
        assert!(read_point_cloud(&ply_points(10), "scan.ply", 0.0, 5).is_err());
    }

    #[test]
    fn a_point_that_cannot_be_read_takes_only_what_ends_on_it() {
        let text = "ply\nformat ascii 1.0\ncomment role: 7 wall\nelement vertex 5\nproperty float x\nproperty float y\nproperty float z\nproperty float t\n\
            element edge 3\nproperty int vertex1\nproperty int vertex2\nproperty int role\n\
            element face 2\nproperty list uchar int vertex_indices\nproperty int layer\nend_header\n\
            0 0 0 10\nnan 0 0 11\n2 0 0 12\n3 0 0 13\n4 0 0 14\n0 1 7\n2 3 8\n3 4 9\n3 0 2 3 5\n3 1 2 3 6\n";
        let c = read_point_cloud(text.as_bytes(), "path.ply", 1.0, DEFAULT_MAX_POINTS).unwrap();
        assert_eq!(c.points, [0., 0., 0., 2., 0., 0., 3., 0., 0., 4., 0., 0.]);
        assert_eq!(&*c.complex.segments.0, &[1, 2, 2, 3], "numbered among the points that are left");
        assert_eq!(&*c.complex.triangles.0, &[0, 1, 2]);
        assert_eq!(&*c.complex.column("t", On::Point).unwrap().values.0, &[10., 12., 13., 14.]);
        assert_eq!(&*c.complex.column("role", On::Segment).unwrap().values.0, &[8., 9.]);
        assert_eq!(&*c.complex.column("layer", On::Triangle).unwrap().values.0, &[5.]);
        assert_eq!(c.complex.names("role").and_then(|n| n.name(7)), Some("wall"));
        c.complex.check(4).unwrap();
        assert_eq!(
            c.warnings,
            ["2 segment(s) and triangle(s) left out, since a point they end on could not be read", "1 point(s) could not be read and were left out"]
        );
        // Edges alone, no numbers on the points: the same, not a refused file.
        let edged = "ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\n\
            element edge 2\nproperty int vertex1\nproperty int vertex2\nend_header\nnan 0 0\n1 0 0\n2 0 0\n0 1\n1 2\n";
        let e = read_point_cloud(edged.as_bytes(), "path.ply", 1.0, DEFAULT_MAX_POINTS).unwrap();
        assert_eq!((e.points.len(), &*e.complex.segments.0), (6, &[0u32, 1][..]));
    }

    #[test]
    fn xyz_with_decimal_commas() {
        for text in ["1,5 2,5 3,5\n2,5 2,5 -3,5\n", "1,5;2,5;3,5\n2,5; 2,5; -3,5\n", "1,5\t2,5\t3,5\n2,5e0\t2,5\t-3,5\n"] {
            let c = read_point_cloud(text.as_bytes(), "a.xyz", 1.0, DEFAULT_MAX_POINTS).unwrap();
            assert_eq!(c.origin, Vec3::new(1.5, 2.5, 3.5), "{text:?}");
            assert_eq!(c.points, [0.0, 0.0, 0.0, 1.0, 0.0, -7.0], "{text:?}");
            assert!(c.colors.is_empty() && c.warnings.is_empty(), "{text:?}: {:?}", c.warnings);
        }
        // Whole numbers between the fractions, and a colour after them.
        let c = read_point_cloud(b"1,5 2 3 255 0 0\n", "a.xyz", 1.0, DEFAULT_MAX_POINTS).unwrap();
        assert_eq!(c.origin, Vec3::new(1.5, 2.0, 3.0));
        assert_eq!(c.colors, [255, 0, 0]);
        // Commas that part numbers still do: with spaces after them, between groups, and with points.
        for text in ["1, 2, 3\n", "1,2,3 255,0,0\n", "1,2,3\n", "1;2;3\n", "1.0,2.0 3.0\n"] {
            let c = read_point_cloud(text.as_bytes(), "a.xyz", 1.0, DEFAULT_MAX_POINTS).unwrap();
            assert_eq!(c.origin, Vec3::new(1.0, 2.0, 3.0), "{text:?}");
        }
        // No number takes a decimal mark after its exponent, so that comma parts two numbers.
        let c = read_point_cloud(b"1e2,3 4 5\n", "a.xyz", 1.0, DEFAULT_MAX_POINTS).unwrap();
        assert_eq!(c.origin, Vec3::new(100.0, 3.0, 4.0));
    }

    #[test]
    fn xyz_and_pts_text() {
        let xyz = "# x y z r g b\n1 2 3 255 0 0\n4,5,6,0,255,0\n\n7\t8\t9\t0\t0\t255\nnot a point\n";
        let c = read_point_cloud(xyz.as_bytes(), "a.xyz", 1.0, DEFAULT_MAX_POINTS).unwrap();
        assert_eq!(c.source_points, 3);
        assert_eq!(c.origin, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(c.points, [0.0, 0.0, 0.0, 3.0, 3.0, 3.0, 6.0, 6.0, 6.0]);
        assert_eq!(c.colors, [255, 0, 0, 0, 255, 0, 0, 0, 255]);
        assert_eq!(c.warnings.len(), 1, "the line that isn't a point");
        let pts = "2\n0 0 0 -500 10 20 30\n1 1 1 -400 40 50 60\n";
        let c = read_point_cloud(pts.as_bytes(), "a.pts", 25.4, DEFAULT_MAX_POINTS).unwrap();
        assert_eq!((c.source_points, c.warnings.len()), (2, 0));
        assert_eq!(c.colors, [10, 20, 30, 40, 50, 60]);
        assert!((c.points[3] - 25.4).abs() < 1e-6);
        let plain = read_point_cloud(b"0 0 0\n1 0 0\n", "a.xyz", 1.0, 1).unwrap();
        assert_eq!(plain.points.len(), 3, "thinned to one point");
    }

    #[test]
    fn a_pcd_in_metres_keeps_its_colours_and_properties_and_is_thinned() {
        let pcd = "# .PCD v0.7 - Point Cloud Data file format\nVERSION 0.7\nFIELDS x y z rgb intensity\nSIZE 4 4 4 4 4\nTYPE F F F U F\n\
            COUNT 1 1 1 1 1\nWIDTH 4\nHEIGHT 1\nVIEWPOINT 0 0 0 1 0 0 0\nPOINTS 4\nDATA ascii\n\
            1 2 3 16711680 10\nnan nan nan 0 11\n1.5 2 3 65280 12\n2 2 3 255 13\n";
        let c = read_point_cloud(pcd.as_bytes(), "scan.PCD", 1000.0, DEFAULT_MAX_POINTS).unwrap();
        assert_eq!(c.source_points, 4);
        assert_eq!(c.origin, Vec3::new(1000.0, 2000.0, 3000.0));
        assert_eq!(c.points, [0.0, 0.0, 0.0, 500.0, 0.0, 0.0, 1000.0, 0.0, 0.0]);
        assert_eq!(c.colors, [255, 0, 0, 0, 255, 0, 0, 0, 255]);
        assert_eq!(&*c.complex.column("intensity", On::Point).unwrap().values.0, &[10.0, 12.0, 13.0], "the point left out takes its number with it");
        c.complex.check(3).unwrap();
        assert_eq!(c.warnings, ["1 point(s) could not be read and were left out"]);
        // Thinned, the point without a position takes no place: every second of the other three.
        let thinned = read_point_cloud(pcd.as_bytes(), "scan.pcd", 1.0, 2).unwrap();
        assert_eq!((thinned.source_points, &thinned.points[..]), (4, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0][..]));
        assert_eq!(thinned.colors, [255, 0, 0, 0, 0, 255]);
        assert_eq!(&*thinned.complex.column("intensity", On::Point).unwrap().values.0, &[10.0, 13.0]);
        assert_eq!(thinned.warnings, ["1 point(s) could not be read and were left out", "2 of the file's 4 points kept (one in 2)"]);
    }

    #[test]
    fn an_asc_file_reads_as_xyz_text_and_a_grid_of_heights_is_refused() {
        let text = b"# x y z r g b\n1 2 3 255 0 0\n4 5 6 0 255 0\n";
        let asc = read_point_cloud(text, "scan.ASC", 1.0, DEFAULT_MAX_POINTS).unwrap();
        let xyz = read_point_cloud(text, "scan.xyz", 1.0, DEFAULT_MAX_POINTS).unwrap();
        assert_eq!((asc.origin, &asc.points, &asc.colors, asc.source_points), (xyz.origin, &xyz.points, &xyz.colors, 2));
        assert_eq!(asc.points, [0.0, 0.0, 0.0, 3.0, 3.0, 3.0]);
        assert_eq!(asc.colors, [255, 0, 0, 0, 255, 0]);
        assert!(asc.warnings.is_empty());
        // An ESRI grid has the same extension: rows of heights, which are no points.
        let grid = b"ncols 3\nnrows 2\nxllcorner 0\nyllcorner 0\ncellsize 10\nNODATA_value -9999\n1 2 3\n4 5 6\n";
        let refused = read_point_cloud(grid, "terrain.asc", 1.0, DEFAULT_MAX_POINTS).unwrap_err().to_string();
        assert!(refused.contains("grid of heights"), "{refused}");
        // The same with the byte-order mark a Windows editor writes first.
        let marked = [&b"\xef\xbb\xbf"[..], grid].concat();
        let refused = read_point_cloud(&marked, "terrain.asc", 1.0, DEFAULT_MAX_POINTS).unwrap_err().to_string();
        assert!(refused.contains("grid of heights"), "{refused}");
    }

    #[test]
    fn pts_thinning_counts_points_without_headers_comments_or_blank_lines() {
        let pts = b"3\n# scan\n0 0 0 -200 255 0 0\n\n20 0 0 -150 0 255 0\n// end of scan\n40 0 0 -100 0 0 255\n";
        let full = read_point_cloud(pts, "scan.pts", 1.0, 3).unwrap();
        assert_eq!(full.source_points, 3);
        assert_eq!(full.points, [0., 0., 0., 20., 0., 0., 40., 0., 0.]);
        assert_eq!(full.colors, [255, 0, 0, 0, 255, 0, 0, 0, 255]);
        assert!(full.warnings.is_empty());

        let thinned = read_point_cloud(pts, "scan.pts", 1.0, 2).unwrap();
        assert_eq!(thinned.source_points, 3);
        assert_eq!(thinned.points, [0., 0., 0., 40., 0., 0.]);
        assert_eq!(thinned.colors, [255, 0, 0, 0, 0, 255]);
        assert_eq!(thinned.warnings, ["2 of the file's 3 points kept (one in 2)"]);
    }

    #[test]
    fn pts_thinning_samples_only_finite_points_within_the_scaled_range() {
        for (invalid, scale) in [("NaN", 1.), ("inf", 1.), ("1e309", 1.), ("1000000001", 1.), ("1000000", 1e6), ("1e308", 1e6)] {
            let pts = format!("4\n{invalid} 0 0 -200 255 0 0\n1 0 0 -150 0 255 0\n{invalid} 0 0 -200 255 0 0\n2 0 0 -100 0 0 255\n# scan\n");
            let full = read_point_cloud(pts.as_bytes(), "scan.pts", scale, 2).unwrap();
            assert_eq!(full.source_points, 4);
            assert_eq!(full.origin, Vec3::new(scale, 0., 0.));
            assert_eq!(full.points, [0., 0., 0., scale as f32, 0., 0.]);
            assert_eq!(full.colors, [0, 255, 0, 0, 0, 255]);
            assert_eq!(full.warnings, ["2 point(s) could not be read and were left out"]);
        }

        let pts = b"5\nNaN 0 0\n1 0 0 -150 0 255 0\nNaN 0 0\n2 0 0 -100 0 0 255\n3 0 0 -50 255 0 0\n# scan\n";
        let thinned = read_point_cloud(pts, "scan.pts", 1., 2).unwrap();
        assert_eq!(thinned.source_points, 5);
        assert_eq!(thinned.points, [0., 0., 0., 2., 0., 0.]);
        assert_eq!(thinned.colors, [0, 255, 0, 255, 0, 0]);
        assert_eq!(thinned.warnings, ["2 point(s) could not be read and were left out", "2 of the file's 5 points kept (one in 2)"]);
    }

    #[test]
    fn hostile_point_clouds_never_panic() {
        for (b, name) in [
            (&b""[..], "a.ply"),
            (b"", "a.xyz"),
            (b"1e400 0 0\n", "a.xyz"),
            (b"nan nan nan\n", "a.xyz"),
            (b"1 2\n3\n", "a.xyz"),
            (b"\xff\xfe\x00", "a.xyz"),
            (b"ply\nformat ascii 1.0\nelement vertex 1\nproperty float x\nproperty float y\nproperty float z\nend_header\n1e300 0 0\n", "a.ply"),
            (b"PLY", "b.ply"),
            (b"", "a.pcd"),
            (b"", "a.e57"),
            (b"ASTM-E57", "a.e57"),
            (b"1 2 3\n", "a.e57"),
            (b"1 2 3\n", "a.pcd"),
            (b"FIELDS x y z\nSIZE 4 4 4\nTYPE F F F\nPOINTS 1\nDATA ascii\n1e300 0 0\n", "a.pcd"),
            (b"FIELDS x y z\nSIZE 4 4 4\nTYPE F F F\nPOINTS 9\nDATA binary\n", "a.pcd"),
            (b"", "a.asc"),
            (b"NCOLS 2\n1 2 3\n", "a.asc"),
        ] {
            let r = std::panic::catch_unwind(|| read_point_cloud(b, name, 1000.0, DEFAULT_MAX_POINTS).is_ok());
            assert_eq!(r.ok(), Some(false), "{:?}", String::from_utf8_lossy(b));
        }
        assert!(is_point_cloud_path("x.PLY") && is_point_cloud_path("y.xyz") && is_point_cloud_path("z.pts") && !is_point_cloud_path("w.stl"));
        assert!(is_point_cloud_path("x.PCD") && is_point_cloud_path("y.asc") && is_point_cloud_path("z.E57") && !is_point_cloud_path("w.las"));
    }

    #[test]
    fn an_xyz_file_with_carriage_return_line_ends_has_one_point_a_line() {
        let lf = "0 0 0\n1 0 0\n2 0 0\n3 0 0\n";
        for text in [lf.to_string(), lf.replace('\n', "\r\n"), lf.replace('\n', "\r")] {
            let c = read_point_cloud(text.as_bytes(), "a.xyz", 1.0, DEFAULT_MAX_POINTS).unwrap();
            assert_eq!(c.points, [0., 0., 0., 1., 0., 0., 2., 0., 0., 3., 0., 0.], "{text:?}");
            assert!(c.colors.is_empty() && c.warnings.is_empty(), "{text:?}: {:?}", c.warnings);
            // The point limit counts the lines too, so the file is thinned evenly.
            let thinned = read_point_cloud(text.as_bytes(), "a.xyz", 1.0, 2).unwrap();
            assert_eq!((thinned.source_points, &thinned.points[..]), (4, &[0., 0., 0., 2., 0., 0.][..]), "{text:?}");
        }
    }
}
