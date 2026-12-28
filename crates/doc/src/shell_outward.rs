//! Which faces a Shell to the outside, or to both sides, moves on a body of several solids that
//! touch (#41893). Two of its faces can lie on each other, facing apart, and a point where they do
//! names either: the walls it moves are told the kernel by number.

use crate::DocError;
use solidcraft_kernel::{Body, KernelError, PointClass};
use solidcraft_values::Vec3;

/// The faces of a body of several solids that a Shell moves, by number.
pub(crate) struct Walls {
    /// A point on each of them, where no other solid's face lies if it has such a point.
    on: Vec<(usize, Vec3)>,
    /// The faces of the body another solid's face lies on, the opened ones too.
    touched: Vec<usize>,
    /// All of them, to move into their own solids.
    pub(crate) all: Vec<usize>,
    /// Those to move out: not the ones another solid's faces lie on all over.
    /// Outside such a face is the other solid, so a wall grown out of it is all inside the body.
    pub(crate) free: Vec<usize>,
}

impl Walls {
    /// `b` with `faces` moved by `distance`.
    ///
    /// # Errors
    /// The kernel's refusal; a face no point names, where the kernel can't be told it by number.
    pub(crate) fn moved(&self, b: &Body, faces: &[usize], distance: f64) -> std::result::Result<Body, KernelError> {
        if let Some(moved) = solidcraft_kernel::offset_faces_numbered(b, faces, distance)? {
            return Ok(moved);
        }
        let unnamed = |f: &usize| !self.on.iter().any(|(named, _)| named == f);
        let mixed = || KernelError::Invalid("solids of this body touch, and where they do the shell can't tell their faces apart".into());
        if faces.iter().any(unnamed) {
            return Err(mixed());
        }
        let mut points = Vec::new();
        for &(face, p) in self.on.iter().filter(|(f, _)| faces.contains(f)) {
            if b.face_within(p, b.tolerance())?.is_some_and(|found| found != face) {
                return Err(mixed());
            }
            points.push(p);
        }
        solidcraft_kernel::offset_faces(b, &points, distance)
    }

    /// The points of `open`'s faces to push out of the way of the cavity: not those of a face another
    /// solid lies on, which the push would run into. There the wall simply ends at the face.
    pub(crate) fn pushed(&self, open: &[(Option<usize>, Vec3)]) -> Vec<Vec3> {
        open.iter().filter(|(face, _)| face.is_none_or(|f| !self.touched.contains(&f))).map(|(_, p)| *p).collect()
    }

    /// Whether `made`, `b` shelled with walls `out` outward and `inn` inward, has each of them: the
    /// middle of the wall is material at a point of its face, or, outward, the next solid is there.
    ///
    /// # Errors
    /// The kernel's, asked for a normal or where a point lies.
    pub(crate) fn stand_in(&self, b: &Body, made: &Body, out: f64, inn: f64) -> std::result::Result<bool, KernelError> {
        let (mut beyond, mut within) = (Vec::new(), Vec::new());
        for &(face, on) in &self.on {
            let Some(normal) = b.face_normal_at(face, on)? else { continue };
            if self.free.contains(&face) {
                beyond.push(on + normal * (out / 2.0));
            }
            if inn > 0.0 {
                within.push(on - normal * (inn / 2.0));
            }
        }
        let outside = |body: &Body, points: &[Vec3]| -> std::result::Result<Vec<Vec3>, KernelError> {
            let classes = body.classify_points(points)?;
            Ok(points.iter().zip(classes).filter(|(_, c)| *c == PointClass::Outside).map(|(p, _)| *p).collect())
        };
        Ok(outside(made, &within)?.is_empty() && outside(b, &outside(made, &beyond)?)?.is_empty())
    }
}

/// The faces of `b` but those in `open`, for a body with solids that touch; `None` for any other
/// body, whose faces do not lie on each other, and for one whose solids share a wall.
///
/// # Errors
/// The kernel's, asked which faces lie on each other.
pub(crate) fn walls(b: &Body, open: &[usize]) -> std::result::Result<Option<Walls>, KernelError> {
    if b.is_mesh() || b.material_region_count() < 2 {
        return Ok(None);
    }
    let Some(faces) = b.touching_faces()? else { return Ok(None) };
    let mut walls = Walls { on: Vec::new(), touched: Vec::new(), all: Vec::new(), free: Vec::new() };
    for (i, face) in faces.into_iter().enumerate() {
        if face.touched {
            walls.touched.push(i);
        }
        if open.contains(&i) {
            continue;
        }
        walls.all.push(i);
        if face.free.is_some() || face.point.is_none() {
            walls.free.push(i);
        }
        walls.on.extend(face.point.map(|p| (i, Vec3::from(p))));
    }
    // solids that stay clear of each other are shelled as before: a point names their faces
    Ok((!walls.touched.is_empty()).then_some(walls))
}

/// The most a wall between `outer` and the `cavity` inside it can hold, with a millionth of `outer`
/// to spare. Grown solids that touch can count a place twice in `outer`, so a wall can hold less.
///
/// # Errors
/// The kernel's, asked for a volume.
pub(crate) fn between(outer: &Body, cavity: &Body) -> std::result::Result<f64, KernelError> {
    let outer = solidcraft_kernel::measure(outer)?.volume;
    Ok(outer - solidcraft_kernel::measure(cavity)?.volume + outer.abs() * 1e-6)
}

/// Whether no two solids of `made` are proved or may be inside each other: walls grown into one
/// another would fill the same space twice.
///
/// # Errors
/// The kernel's, asked for the solids.
pub(crate) fn none_overlap(made: &Body) -> std::result::Result<bool, KernelError> {
    let solids = made.lumps()?;
    let near = solidcraft_kernel::overlapping_piece_pairs(&solids);
    let clear = |[i, j]: &[usize; 2]| solids.get(*i).zip(solids.get(*j)).and_then(|(a, b)| solidcraft_kernel::interiors_disjoint(a, b)) == Some(true);
    Ok(near.iter().all(clear))
}

/// Shell's refusal of walls that came out open, or left a solid full, where solids touch.
pub(crate) fn not_solid() -> DocError {
    DocError::Invalid("the shell's walls don't come out right where the solids of this body touch; another thickness may work".into())
}
