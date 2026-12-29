//! Where a leader with one bend bends, on the plane it is drawn on. On plain numbers.

/// How much of the straight leader's length its last piece takes.
const LAST: f64 = 0.4;

/// Where a leader from `elbow` to `arrow` bends. Its last piece goes toward `toward` (any length), leaned halfway to
/// the straight leader's own way so that it still comes from the elbow's side; with none, toward the axis the straight
/// leader leans to less, so that the bend always shows. None for points that are not finite or fall together.
pub fn leader_bend(elbow: [f64; 2], arrow: [f64; 2], toward: Option<[f64; 2]>) -> Option<[f64; 2]> {
    let unit = |v: [f64; 2]| {
        let length = (v[0] * v[0] + v[1] * v[1]).sqrt();
        (length.is_finite() && length > 1e-9).then(|| ([v[0] / length, v[1] / length], length))
    };
    let (along, length) = unit([arrow[0] - elbow[0], arrow[1] - elbow[1]])?;
    let toward = match toward {
        Some(way) => unit(way)?.0,
        None if along[0].abs() <= along[1].abs() => [1f64.copysign(along[0]), 0.0],
        None => [0.0, 1f64.copysign(along[1])],
    };
    // (the leader coming from the very side it must point to: straight that way, there is no halfway)
    let last = unit([along[0] + toward[0], along[1] + toward[1]])
        .filter(|(_, sum)| *sum > 0.2)
        .map_or(toward, |(way, _)| way);
    let back = LAST * length;
    Some([arrow[0] - last[0] * back, arrow[1] - last[1] * back])
}

#[cfg(test)]
mod tests {
    use super::leader_bend;

    /// From (30, -40) to the origin the straight leader is 50 long and goes (-0.6, 0.8): its last piece is 20 long.
    #[test]
    fn a_leader_bends_so_that_its_last_piece_points_where_asked() {
        let bend = |toward| leader_bend([30.0, -40.0], [0.0, 0.0], toward).unwrap();
        let near = |a: [f64; 2], b: [f64; 2]| {
            assert!((a[0] - b[0]).abs() < 1e-4, "{a:?}");
            assert!((a[1] - b[1]).abs() < 1e-4, "{a:?}");
        };
        // nothing asked: toward (-1, 0), so along (-1.6, 0.8) / 1.788854 = (-0.894427, 0.447214)
        near(bend(None), [17.88854, -8.94427]);
        // to the right, any length: along (0.4, 0.8) / 0.894427 = (0.447214, 0.894427)
        near(bend(Some([7.0, 0.0])), [-8.94427, -17.88854]);
        // back the way it comes: that way alone, (0.6, -0.8)
        near(bend(Some([3.0, -4.0])), [-12.0, 16.0]);
        assert_eq!(leader_bend([1.0, 1.0], [1.0, 1.0], None), None);
        assert_eq!(leader_bend([f64::NAN, 1.0], [0.0, 0.0], None), None);
        assert_eq!(leader_bend([1.0, 1.0], [0.0, 0.0], Some([0.0, 0.0])), None);
    }
}
