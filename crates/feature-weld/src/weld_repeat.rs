//! One small body a weld lays many times over (a spot's marks, a tack's dome, a stud's collar): built
//! once, the rest laid by a rigid move.
//!
//! The moved body is the kernel's own solid with the same faces, its record moved exactly when it is
//! first read ([`solidcraft_kernel::transform_matrix`]). What is built is kept in one [`Repeats`],
//! opened by the weld's builder and dropped with it, so nothing kept outlives the parts it was read
//! from. With none open, every body is built.

use std::cell::RefCell;

use solidcraft_kernel::{Body, affine, profiles, transform_matrix};

use crate::weld_spot::{SpotPiece, SpotSide, SpotZone};

/// Bodies built in the frame `at`: any others of the same name and sizes are the same shape in
/// their own frame.
struct Made {
    what: &'static str,
    sizes: Vec<f64>,
    at: affine::Matrix,
    pieces: Vec<SpotPiece>,
}

thread_local! {
    static MADE: RefCell<Option<Vec<Made>>> = const { RefCell::new(None) };
}

/// Keeps the bodies built while it lives, for one weld; one started inside it shares it.
pub(crate) struct Repeats(bool);

impl Repeats {
    pub(crate) fn start() -> Self {
        MADE.with_borrow_mut(|made| {
            let opens = made.is_none();
            if opens {
                *made = Some(Vec::new());
            }
            Repeats(opens)
        })
    }
}

impl Drop for Repeats {
    fn drop(&mut self) {
        if self.0 {
            MADE.with_borrow_mut(|made| *made = None);
        }
    }
}

/// The frame at `at` with the unit axes `x`, `y` and `z`, as the map from it.
pub(crate) fn frame([x, y, z]: [[f64; 3]; 3], at: [f64; 3]) -> affine::Matrix {
    let row = |v: [f64; 3], k: f64| [v[0], v[1], v[2], k];
    [row(x, 0.0), row(y, 0.0), row(z, 0.0), row(at, 1.0)]
}

/// The body `make` builds in the frame `at` from `sizes` alone: every number its shape depends on,
/// read in that frame. One built already with the same sizes, to the kernel's zone tolerance, is moved
/// here instead.
pub(crate) fn body<E>(what: &'static str, sizes: &[f64], at: &affine::Matrix, make: impl FnOnce() -> Result<Body, E>) -> Result<Body, E> {
    if let Some(piece) = again(what, sizes, at).and_then(|mut pieces| pieces.pop()) {
        return Ok(piece.body);
    }
    let body = make()?;
    keep(what, sizes, at, &[SpotPiece { body: body.clone(), zone: SpotZone::Inside, side: SpotSide::Through }]);
    Ok(body)
}

/// [`body`] for a weld of several pieces.
pub(crate) fn pieces<E>(
    what: &'static str,
    sizes: &[f64],
    at: &affine::Matrix,
    make: impl FnOnce() -> Result<Vec<SpotPiece>, E>,
) -> Result<Vec<SpotPiece>, E> {
    if let Some(pieces) = again(what, sizes, at) {
        return Ok(pieces);
    }
    let pieces = make()?;
    keep(what, sizes, at, &pieces);
    Ok(pieces)
}

fn again(what: &str, sizes: &[f64], at: &affine::Matrix) -> Option<Vec<SpotPiece>> {
    MADE.with_borrow(|made| {
        let made = made.as_ref().filter(|made| !made.is_empty())?;
        let tol = profiles::zone_tolerance().ok()?;
        let same = |m: &&Made| m.what == what && m.sizes.len() == sizes.len() && m.sizes.iter().zip(sizes).all(|(a, b)| (a - b).abs() <= tol);
        let first = made.iter().find(same)?;
        let by = motion(&first.at, at)?;
        // (a move the kernel refuses: built)
        first.pieces.iter().map(|p| Some(SpotPiece { body: transform_matrix(&p.body, by).ok()?, zone: p.zone, side: p.side })).collect()
    })
}

fn keep(what: &'static str, sizes: &[f64], at: &affine::Matrix, pieces: &[SpotPiece]) {
    MADE.with_borrow_mut(|made| {
        if let Some(made) = made {
            let pieces = pieces.iter().map(|p| SpotPiece { body: p.body.clone(), zone: p.zone, side: p.side }).collect();
            made.push(Made { what, sizes: sizes.to_vec(), at: *at, pieces });
        }
    });
}

/// The rigid move from the frame `from` to the frame `to`: between frames turned alike a move along,
/// with no rounding of a turn in it.
fn motion(from: &affine::Matrix, to: &affine::Matrix) -> Option<affine::Matrix> {
    let ([fx, fy, fz, f], [tx, ty, tz, t]) = (*from, *to);
    if [fx, fy, fz] == [tx, ty, tz] {
        return affine::translation_between([f[0], f[1], f[2]], [t[0], t[1], t[2]]).ok();
    }
    affine::then(&affine::inverse(from).ok()?, to).ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use solidcraft_kernel::{KernelError, box_solid};

    const AXES: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    /// A 1 x 2 x 3 box is built once and then moved: 5 along x, and turned a quarter about z, where it
    /// spans x -2 to 0 and y 0 to 1. Another size, and any body with no [`Repeats`] open, is built.
    #[test]
    fn a_body_with_the_same_sizes_is_built_once_and_moved() {
        let mut count = 0;
        let mut lay = |size: [f64; 3], axes: [[f64; 3]; 3], at: [f64; 3]| {
            body("box", &size, &frame(axes, at), || {
                count += 1;
                box_solid([0.0; 3].into(), size.into())
            })
            .map(|b: Body| (count, b))
            .map_err(|e: KernelError| e.to_string())
            .unwrap()
        };
        let size = [1.0, 2.0, 3.0];
        {
            let _repeats = Repeats::start();
            assert_eq!(lay(size, AXES, [0.0; 3]).0, 1);
            let quarter = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
            for (axes, x, lo, hi) in [(AXES, 5.0, [5.0, 0.0, 0.0], [6.0, 2.0, 3.0]), (quarter, 0.0, [-2.0, 0.0, 0.0], [0.0, 1.0, 3.0])] {
                let (built, b) = lay(size, axes, [x, 0.0, 0.0]);
                assert_eq!((built, b.face_count()), (1, 6));
                assert!((b.volume_at(1e-9).unwrap() - 6.0).abs() < 1e-9);
                let bounds = b.exact_bounds().unwrap();
                for (got, want) in [(bounds.min, lo), (bounds.max, hi)] {
                    let got: [f64; 3] = got.into();
                    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-9), "{got:?} against {want:?}");
                }
            }
            assert_eq!(lay([1.0, 2.0, 4.0], AXES, [0.0; 3]).0, 2, "another height");
        }
        assert_eq!(lay(size, AXES, [0.0; 3]).0, 3, "nothing is kept once the weld is built");
    }
}
