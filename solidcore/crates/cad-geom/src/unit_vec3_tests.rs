//! The unit vector's tests: its reading as a vector, and that [`UnitVec3::new`] normalises as
//! [`Vec3Geom::normalized`](crate::vec_geom::Vec3Geom::normalized) does, bit for bit.

use crate::UnitVec3;
use crate::prelude::*;
use cad_values::Vec3;

#[test]
fn a_unit_vector_has_length_one() {
    let d = Vec3::new(0.0, 3.0, 4.0).unit().unwrap();
    assert_eq!(*d, Vec3::new(0.0, 0.6, 0.8));
    assert_eq!(d * 5.0, Vec3::new(0.0, 3.0, 4.0));
    assert_eq!(*-d, Vec3::new(0.0, -0.6, -0.8));
    assert_eq!(d.dot(Vec3::Z), 0.8);
    assert_eq!(UnitVec3::Z.cross(UnitVec3::X), Vec3::Y);
    assert_eq!(Vec3::X.dot(d), 0.0);
    assert_eq!(Vec3::X + d, Vec3::new(1.0, 0.6, 0.8));
    assert!((d - UnitVec3::Z).dist(Vec3::new(0.0, 0.6, -0.2)) < 1e-15);
}

#[test]
fn no_length_no_unit_vector() {
    assert_eq!(Vec3::ZERO.unit(), None);
    assert_eq!(Vec3::new(f64::NAN, 0.0, 1.0).unit(), None);
    assert_eq!(Vec3::new(f64::INFINITY, 0.0, 0.0).unit(), None);
}

/// The unit vector is the vector maths' normalisation ([`Vec3Geom::normalized`]) to the bit,
/// over lengths from far below `EPS` to far above 1, every sign, and the special values.
#[test]
fn the_unit_vector_is_the_vector_normalisation_bit_for_bit() {
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut values = vec![
        0.0,
        -0.0,
        1.0,
        -1.0,
        1e-9,
        1.0000000001e-9,
        f64::NAN,
        f64::INFINITY,
        f64::MIN_POSITIVE,
        1e300,
    ];
    for _ in 0..20_000 {
        let mantissa = (next() >> 11) as f64 / (1u64 << 53) as f64 - 0.5;
        let exponent = (next() % 40) as i32 - 20;
        values.push(mantissa * crate::det::powi(10.0, exponent));
    }
    let bits = |v: Option<Vec3>| v.map(|v| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]);
    for w in values.windows(3) {
        let v = Vec3::new(w[0], w[1], w[2]);
        assert_eq!(
            bits(UnitVec3::new(v).map(UnitVec3::vec)),
            bits(v.normalized()),
            "{v:?}"
        );
    }
    assert_eq!(
        UnitVec3::from_unit(Vec3::new(0.0, 0.6, 0.8)).map(UnitVec3::vec),
        Some(Vec3::new(0.0, 0.6, 0.8))
    );
}

/// The box of points moved by a map ([`Aabb3::of_moved`]) is the box of the moved copy an
/// application makes, each point moved `x a + y b + z c + t` and then added in order, to the bit.
mod moved_box {
    use crate::Aabb3;
    use cad_values::Vec3;

    /// The application's move of a point (`m[0][0] * p.x + m[1][0] * p.y + ...`), the reference.
    fn moved(m: &[[f64; 4]; 4], p: Vec3) -> Vec3 {
        let c = |i: usize| m[0][i] * p.x + m[1][i] * p.y + m[2][i] * p.z + m[3][i];
        Vec3::new(c(0), c(1), c(2))
    }

    fn bits(b: Aabb3) -> [u64; 6] {
        [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(f64::to_bits)
    }

    fn copy_box(m: &[[f64; 4]; 4], points: &[Vec3]) -> Aabb3 {
        points.iter().map(|p| moved(m, *p)).collect()
    }

    #[test]
    fn the_box_of_moved_points_is_the_moved_copys_to_the_bit() {
        let mut seed = 28851_u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 200.0 - 100.0
        };
        for _ in 0..200 {
            let m = [
                [next(), next(), next(), 0.0],
                [next(), next(), next(), 0.0],
                [next(), next(), next(), 0.0],
                [next(), next(), next(), 1.0],
            ];
            let points: Vec<Vec3> = (0..50).map(|_| Vec3::new(next(), next(), next())).collect();
            assert_eq!(
                bits(Aabb3::of_moved(&points, &m)),
                bits(copy_box(&m, &points))
            );
        }
    }

    /// The identity moves `-0.0` to `0.0`, so it gets no shortcut; points that move to numbers
    /// not finite are skipped, and no points give the empty box.
    #[test]
    fn the_identity_and_the_special_values_move_as_the_copy_does() {
        let id = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let zeros = [Vec3::new(-0.0, -0.0, -0.0), Vec3::new(-0.0, 1.0, 2.0)];
        let b = Aabb3::of_moved(&zeros, &id);
        assert_eq!(bits(b), bits(copy_box(&id, &zeros)));
        assert_eq!(b.min.x.to_bits(), 0.0_f64.to_bits());
        let odd = [
            Vec3::new(f64::NAN, 0.0, 0.0),
            Vec3::new(1e300, 0.0, 0.0),
            Vec3::new(1.0, 2.0, 3.0),
        ];
        let big = [
            [1e10, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [5.0, 0.0, 0.0, 1.0],
        ];
        assert_eq!(
            bits(Aabb3::of_moved(&odd, &big)),
            bits(copy_box(&big, &odd))
        );
        assert_eq!(Aabb3::of_moved(&odd, &big).min.x, 1e10 + 5.0);
        assert_eq!(bits(Aabb3::of_moved(&[], &big)), bits(Aabb3::EMPTY));
    }
}
