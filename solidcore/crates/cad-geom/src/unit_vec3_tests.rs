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
