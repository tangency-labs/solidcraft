//! Frame-stock path preparation: exact curves, traversal, section planes and bend clearance.
//!
//! [`crate::sweep_member`] computes every geometric quantity. This facade converts the record
//! and runs each check guarded by the kernel ([`Runtime::guarded_refusable`]), so a refusal is
//! the kernel call's failure as before, and returns their values or typed refusals.

use crate::sweep_member as km;
use crate::vec::{Frame, record_v3, v2, v3};
use solidcraft_kernel_api::{Plane, Region2, Regions, Runtime, Seg2, Vec2, Vec3};

pub use solidcraft_kernel_api::record::frame::{PieceData, Segment};

pub use km::{Refusal, VERTICAL_TOLERANCE};

/// A refusal of stock-path geometry, or a guarded kernel-call failure.
#[derive(Clone, Debug)]
pub enum Failure<E> {
    /// The exact path cannot be used, with a path index when one is involved.
    Geometry(Refusal),
    /// The kernel call itself failed.
    Kernel(E),
}

impl<E: std::fmt::Display> std::fmt::Display for Failure<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Geometry(e) => e.fmt(f),
            Self::Kernel(e) => e.fmt(f),
        }
    }
}

impl<E: std::fmt::Debug + std::fmt::Display> std::error::Error for Failure<E> {}

/// `f` run guarded by `kernel` as the call `frame_member`, its refusal that call's failure.
fn query<K: Runtime, T>(kernel: &K, f: impl FnOnce() -> Result<T, Refusal>) -> Result<T, Failure<K::Error>> {
    kernel.guarded_refusable("frame_member", "FrameMember", f).map_err(Failure::Kernel)?.map_err(Failure::Geometry)
}

/// One validated stock-path piece. Construction and calculations stay in the kernel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece(km::Piece);

impl Piece {
    /// Its terminal and sweep data, field for field.
    #[must_use]
    pub fn data(&self) -> PieceData {
        crate::convert::record_piece(&self.0)
    }

    /// The piece whose data is `data`, checked as the kernel checks its own pieces
    /// (`crate::sweep_member::Piece::from_parts`): every piece's own [`Piece::data`] makes
    /// that piece again, field for field.
    ///
    /// # Errors
    /// [`Refusal::Line`] or [`Refusal::Arc`] for data no line or arc of the kernel has, or a
    /// guarded kernel-call failure.
    pub fn from_data<K: Runtime>(kernel: &K, data: &PieceData) -> Result<Self, Failure<K::Error>> {
        query(kernel, || {
            km::Piece::from_parts(
                v3(data.a),
                v3(data.b),
                v3(data.t0),
                v3(data.t1),
                crate::convert::segment(&data.segment),
            )
            .map(Piece)
        })
    }

    /// The line's length; `None` for a bend.
    ///
    /// # Errors
    /// A guarded kernel-call failure.
    pub fn line_length<K: Runtime>(&self, kernel: &K) -> Result<Option<f64>, Failure<K::Error>> {
        query(kernel, || Ok(self.0.line_length()))
    }
}

/// One finite straight stock segment.
///
/// # Errors
/// [`Refusal::Line`] or a guarded kernel-call failure.
pub fn line<K: Runtime>(kernel: &K, a: Vec3, b: Vec3) -> Result<Piece, Failure<K::Error>> {
    query(kernel, || km::Piece::line(v3(a), v3(b)).map(Piece))
}

/// One open spatial sketch arc, defined by its exact circle and terminal points.
///
/// # Errors
/// [`Refusal::Arc`] or a guarded kernel-call failure.
pub fn spatial_arc<K: Runtime>(kernel: &K, a: Vec3, b: Vec3, center: Vec3, normal: Vec3, radius: f64) -> Result<Piece, Failure<K::Error>> {
    query(kernel, || km::Piece::spatial_arc(v3(a), v3(b), v3(center), v3(normal), radius).map(Piece))
}

/// A planar sketch line or arc, placed in the component's frame.
///
/// # Errors
/// [`Refusal::Line`], [`Refusal::Arc`] or a guarded kernel-call failure.
pub fn planar<K: Runtime>(kernel: &K, plane: &Plane, segment: &Seg2) -> Result<Piece, Failure<K::Error>> {
    query(kernel, || km::Piece::planar(&Frame::of(plane), segment).map(Piece))
}

/// A retained exact line over its parameter interval.
///
/// # Errors
/// [`Refusal::Line`] or a guarded kernel-call failure.
pub fn retained_line<K: Runtime>(kernel: &K, start: Vec3, end: Vec3, interval: [f64; 2]) -> Result<Piece, Failure<K::Error>> {
    query(kernel, || km::Piece::retained_line(v3(start), v3(end), interval).map(Piece))
}

/// Reverse curves as needed to traverse one open tangent chain in the supplied order.
/// The caller's array is changed only on success.
///
/// # Errors
/// The kernel's path refusal or a guarded kernel-call failure.
pub fn orient<K: Runtime>(kernel: &K, pieces: &mut [Piece]) -> Result<(), Failure<K::Error>> {
    if pieces.is_empty() || pieces.len() > 1000 {
        return Err(Failure::Geometry(Refusal::Count));
    }
    let mut path: Vec<km::Piece> = pieces.iter().map(|p| p.0).collect();
    query(kernel, || km::orient(&mut path))?;
    for (p, oriented) in pieces.iter_mut().zip(path) {
        p.0 = oriented;
    }
    Ok(())
}

/// Section axes with y as near world up as possible and the requested turn about the path.
///
/// # Errors
/// A guarded kernel-call failure. A degenerate direction has no axes.
pub fn member_axes<K: Runtime>(kernel: &K, direction: Vec3, turn: f64) -> Result<Option<(Vec3, Vec3)>, Failure<K::Error>> {
    query(kernel, || Ok(km::member_axes(v3(direction), turn).map(|(x, y)| (record_v3(x), record_v3(y)))))
}

/// The starting section plane, including its anchor offset and turn.
///
/// # Errors
/// [`Refusal::Frame`] or a guarded kernel-call failure.
pub fn section_plane<K: Runtime>(kernel: &K, first: &Piece, at: Vec2, turn: f64) -> Result<Plane, Failure<K::Error>> {
    query(kernel, || km::section_plane(&first.0, v2(at), turn).map(|f| f.plane()))
}

/// The section planes at both stock ends, carried through all bends. The final frame is
/// squared to the last tangent, including after compound spatial bends.
/// Both normals point along travel. Origins include the transported anchor offset: pass
/// `Vec2::ZERO` to obtain planes centred on the path endpoints.
///
/// # Errors
/// [`Refusal::Count`], [`Refusal::Frame`] or a guarded kernel-call failure.
pub fn terminal_planes<K: Runtime>(kernel: &K, path: &[Piece], at: Vec2, turn: f64) -> Result<[Plane; 2], Failure<K::Error>> {
    if path.is_empty() || path.len() > 1000 {
        return Err(Failure::Geometry(Refusal::Count));
    }
    let path: Vec<km::Piece> = path.iter().map(|p| p.0).collect();
    query(kernel, || km::terminal_planes(&path, v2(at), turn).map(|f| f.map(|f| f.plane())))
}

/// Check section clearance at every bend using its exact control-hull enclosure.
///
/// # Errors
/// The kernel's clearance refusal or a guarded kernel-call failure.
pub fn check_bend_clearance<K: Runtime + Regions>(kernel: &K, path: &[Piece], region: &Region2, at: Vec2, turn: f64) -> Result<(), Failure<K::Error>> {
    if path.is_empty() || path.len() > 1000 {
        return Err(Failure::Geometry(Refusal::Count));
    }
    let path: Vec<km::Piece> = path.iter().map(|p| p.0).collect();
    query(kernel, || km::check_bend_clearance(kernel, &path, region, v2(at), turn))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;
    use solidcraft_kernel::Solidcore;

    #[test]
    fn a_pieces_data_makes_it_again_and_other_data_is_refused() {
        let v = Vec3::new;
        let mut path = vec![
            line(&Solidcore, v(100.0, -200.0, 0.0), v(100.0, 0.0, 0.0)).unwrap(),
            spatial_arc(&Solidcore, v(100.0, 0.0, 0.0), v(0.0, 100.0, 0.0), Vec3::ZERO, v(0.0, 0.0, 1.0), 100.0).unwrap(),
        ];
        // Picked back to front: orienting reverses both.
        path.reverse();
        orient(&Solidcore, &mut path).unwrap();
        for p in &path {
            let data = p.data();
            let again = Piece::from_data(&Solidcore, &data).unwrap();
            assert_eq!(&again, p);
            assert_eq!(again.data(), data);
        }
        let data = path[0].data();
        let moved = PieceData { a: v(0.0, 0.0, 5.0), ..data };
        assert!(matches!(Piece::from_data(&Solidcore, &moved), Err(Failure::Geometry(Refusal::Arc))));
        let data = path[1].data();
        let turned = PieceData { t0: -data.t1, ..data };
        assert!(matches!(Piece::from_data(&Solidcore, &turned), Err(Failure::Geometry(Refusal::Line))));
    }
}
