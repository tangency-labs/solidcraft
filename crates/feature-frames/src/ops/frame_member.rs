//! Frame-stock path preparation: exact curves, traversal, section planes and bend clearance.
//!
//! [`crate::sweep_member`] computes every geometric quantity on the record's values. This
//! facade keeps a piece checked ([`Piece`]) and bounds a path's length.

use cad_values::{Plane, Region2, Seg2, Vec2, Vec3};

use crate::sweep_member as km;

pub use crate::frame_data::{PieceData, Segment};
pub use km::{Refusal, VERTICAL_TOLERANCE};

/// One validated stock-path piece. Construction and calculations stay in the kernel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece(PieceData);

impl Piece {
    /// Its terminal and sweep data, field for field.
    #[must_use]
    pub fn data(&self) -> PieceData {
        self.0
    }

    /// The piece whose data is `data`, checked as the kernel checks its own pieces
    /// (`crate::sweep_member::Piece::from_parts`): every piece's own [`Piece::data`] makes
    /// that piece again, field for field.
    ///
    /// # Errors
    /// [`Refusal::Line`] or [`Refusal::Arc`] for data no line or arc has.
    pub fn from_data(data: &PieceData) -> Result<Self, Refusal> {
        km::Piece::from_parts(data.a, data.b, data.t0, data.t1, data.segment).map(Piece)
    }

    /// The line's length; `None` for a bend.
    #[must_use]
    pub fn line_length(&self) -> Option<f64> {
        self.0.line_length()
    }
}

/// One finite straight stock segment.
///
/// # Errors
/// [`Refusal::Line`].
pub fn line(a: Vec3, b: Vec3) -> Result<Piece, Refusal> {
    km::Piece::line(a, b).map(Piece)
}

/// One open spatial sketch arc, defined by its exact circle and terminal points.
///
/// # Errors
/// [`Refusal::Arc`].
pub fn spatial_arc(a: Vec3, b: Vec3, center: Vec3, normal: Vec3, radius: f64) -> Result<Piece, Refusal> {
    km::Piece::spatial_arc(a, b, center, normal, radius).map(Piece)
}

/// A planar sketch line or arc, placed in the component's frame.
///
/// # Errors
/// [`Refusal::Line`], [`Refusal::Arc`].
pub fn planar(plane: &Plane, segment: &Seg2) -> Result<Piece, Refusal> {
    km::Piece::planar(plane, segment).map(Piece)
}

/// A retained exact line over its parameter interval.
///
/// # Errors
/// [`Refusal::Line`].
pub fn retained_line(start: Vec3, end: Vec3, interval: [f64; 2]) -> Result<Piece, Refusal> {
    km::Piece::retained_line(start, end, interval).map(Piece)
}

/// Reverse curves as needed to traverse one open tangent chain in the supplied order.
/// The caller's array is changed only on success.
///
/// # Errors
/// The kernel's path refusal.
pub fn orient(pieces: &mut [Piece]) -> Result<(), Refusal> {
    if pieces.is_empty() || pieces.len() > 1000 {
        return Err(Refusal::Count);
    }
    let mut path: Vec<km::Piece> = pieces.iter().map(|p| p.0).collect();
    km::orient(&mut path)?;
    for (p, oriented) in pieces.iter_mut().zip(path) {
        p.0 = oriented;
    }
    Ok(())
}

/// Section axes with y as near world up as possible and the requested turn about the path.
///
/// A degenerate direction has no axes.
#[must_use]
pub fn member_axes(direction: Vec3, turn: f64) -> Option<(Vec3, Vec3)> {
    km::member_axes(direction, turn)
}

/// The starting section plane, including its anchor offset and turn.
///
/// # Errors
/// [`Refusal::Frame`].
pub fn section_plane(first: &Piece, at: Vec2, turn: f64) -> Result<Plane, Refusal> {
    km::section_plane(&first.0, at, turn)
}

/// The section planes at both stock ends, carried through all bends. The final frame is
/// squared to the last tangent, including after compound spatial bends.
/// Both normals point along travel. Origins include the transported anchor offset: pass
/// `Vec2::ZERO` to obtain planes centred on the path endpoints.
///
/// # Errors
/// [`Refusal::Count`], [`Refusal::Frame`].
pub fn terminal_planes(path: &[Piece], at: Vec2, turn: f64) -> Result<[Plane; 2], Refusal> {
    if path.is_empty() || path.len() > 1000 {
        return Err(Refusal::Count);
    }
    let path: Vec<km::Piece> = path.iter().map(|p| p.0).collect();
    km::terminal_planes(&path, at, turn)
}

/// Check section clearance at every bend using its exact control-hull enclosure.
///
/// # Errors
/// The kernel's clearance refusal.
pub fn check_bend_clearance(path: &[Piece], region: &Region2, at: Vec2, turn: f64) -> Result<(), Refusal> {
    if path.is_empty() || path.len() > 1000 {
        return Err(Refusal::Count);
    }
    let path: Vec<km::Piece> = path.iter().map(|p| p.0).collect();
    km::check_bend_clearance(&path, region, at, turn)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;

    #[test]
    fn a_pieces_data_makes_it_again_and_other_data_is_refused() {
        let v = Vec3::new;
        let mut path = vec![
            line(v(100.0, -200.0, 0.0), v(100.0, 0.0, 0.0)).unwrap(),
            spatial_arc(v(100.0, 0.0, 0.0), v(0.0, 100.0, 0.0), Vec3::ZERO, v(0.0, 0.0, 1.0), 100.0).unwrap(),
        ];
        // Picked back to front: orienting reverses both.
        path.reverse();
        orient(&mut path).unwrap();
        for p in &path {
            let data = p.data();
            let again = Piece::from_data(&data).unwrap();
            assert_eq!(&again, p);
            assert_eq!(again.data(), data);
        }
        let data = path[0].data();
        let moved = PieceData { a: v(0.0, 0.0, 5.0), ..data };
        assert!(matches!(Piece::from_data(&moved), Err(Refusal::Arc)));
        let data = path[1].data();
        let turned = PieceData { t0: -data.t1, ..data };
        assert!(matches!(Piece::from_data(&turned), Err(Refusal::Line)));
    }
}
