//! [`Writer`] against the writer it replaced, which made a `String` for each entity's line and
//! one more to find an identical entity by: the same ids and the same text, byte for byte.

use std::collections::HashMap;
use std::fmt::Write as _;

use super::{GeomWriter, Writer, real_into, real_text, text_hash};
use crate::p21::Param;

/// The writer as it was, every part of an entity formatted on its own.
#[derive(Default)]
struct Reference {
    lines: Vec<String>,
    shared: HashMap<String, u64>,
    non_finite: usize,
}

impl Reference {
    fn real(x: f64) -> String {
        if !x.is_finite() {
            return "0.".into();
        }
        let mut o = String::new();
        real_text(&format!("{x:?}"), &mut o);
        o
    }

    fn string(s: &str) -> String {
        let mut o = String::from("'");
        for c in s.chars() {
            match c {
                '\'' => o.push_str("''"),
                '\\' => o.push_str("\\\\"),
                c if c.is_ascii() && !c.is_ascii_control() => o.push(c),
                c if c.is_ascii_control() && !matches!(c, '\t' | '\n' | '\r') => {}
                c if u32::from(c) <= 0xFFFF => write!(o, "\\X2\\{:04X}\\X0\\", u32::from(c)).unwrap(),
                c => write!(o, "\\X4\\{:08X}\\X0\\", u32::from(c)).unwrap(),
            }
        }
        o.push('\'');
        o
    }

    fn param(&mut self, p: &Param) -> String {
        match p {
            Param::Int(i) => format!("{i}"),
            Param::Real(x) => {
                self.non_finite += usize::from(!x.is_finite());
                Self::real(*x)
            }
            Param::Str(s) => Self::string(s),
            Param::Enum(e) => format!(".{e}."),
            Param::Ref(r) => format!("#{r}"),
            Param::List(v) => self.record("", v),
            Param::Typed(name, v) => self.record(name, v),
            Param::Binary(b) => format!("\"{b}\""),
            Param::Null => "$".into(),
            Param::Derived => "*".into(),
        }
    }

    fn record(&mut self, name: &str, v: &[Param]) -> String {
        let params: Vec<String> = v.iter().map(|p| self.param(p)).collect();
        format!("{name}({})", params.join(","))
    }

    fn push_distinct(&mut self, body: &str) -> u64 {
        let id = self.lines.len() as u64 + 1;
        self.lines.push(format!("#{id}={body};"));
        id
    }

    fn push(&mut self, body: String) -> u64 {
        if let Some(id) = self.shared.get(&body) {
            return *id;
        }
        let id = self.push_distinct(&body);
        self.shared.insert(body, id);
        id
    }

    fn add(&mut self, name: &str, p: &[Param]) -> u64 {
        let body = self.record(name, p);
        self.push(body)
    }

    fn add_distinct(&mut self, name: &str, p: &[Param]) -> u64 {
        let body = self.record(name, p);
        self.push_distinct(&body)
    }

    fn add_complex(&mut self, records: &[(&str, Vec<Param>)]) -> u64 {
        let mut sorted: Vec<&(&str, Vec<Param>)> = records.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(b.0));
        let records: String = sorted.into_iter().map(|(name, p)| self.record(name, p)).collect();
        self.push(format!("({records})"))
    }

    fn data(&self) -> String {
        self.lines.iter().map(|l| format!("{l}\n")).collect()
    }
}

/// Reals whose text is out of the ordinary: zeros, the ends of the whole numbers written without
/// an exponent, exponents, the limits, and what Part 21 has no form for.
const REALS: [f64; 34] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    10.0,
    -273.0,
    0.5,
    0.1,
    1.0 / 3.0,
    1e-4,
    9.999e-5,
    1e-5,
    -1.25e-7,
    123_456_789.0,
    123_456_789.5,
    999_999_999_999_999.0,
    -999_999_999_999_999.0,
    1e15,
    1_000_000_000_000_001.0,
    9_007_199_254_740_993.0,
    9_999_999_999_999_998.0,
    1e16,
    -1e16,
    9_223_372_036_854_775_808.0,
    1e19,
    1e300,
    f64::MAX,
    f64::MIN,
    f64::MIN_POSITIVE,
    5e-324,
    f64::EPSILON,
    f64::NAN,
    f64::INFINITY,
    f64::NEG_INFINITY,
];

/// Numbers in a fixed order that looks like none (xorshift).
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }

    fn real(&mut self) -> f64 {
        match self.below(4) {
            0 => self.one(&REALS),
            1 => self.below(200) as f64 - 100.0,
            2 => (self.next() % 2_000_000) as f64 / 1000.0 - 1000.0,
            _ => f64::from_bits(self.next()),
        }
    }

    fn params(&mut self, depth: usize) -> Vec<Param> {
        (0..self.below(5)).map(|_| self.param(depth)).collect()
    }

    fn param(&mut self, depth: usize) -> Param {
        match self.below(if depth == 0 { 8 } else { 10 }) {
            0 => Param::Int(self.one(&[0, 1, -1, 9, 10, 2014, i64::MAX, i64::MIN])),
            1 | 2 => Param::Real(self.real()),
            3 => Param::Str(self.one(&["", "Plate", "it's", "a\\b", "line\nend", "Gehäuse", "圆角 😀", ");"]).into()),
            4 => Param::Enum(self.one(&["T", "F", "UNSPECIFIED"]).into()),
            5 => Param::Ref(self.one(&[1, 9, 10, 4_700_000, u64::MAX])),
            6 if self.below(2) == 0 => Param::Null,
            6 => Param::Derived,
            7 => Param::Binary("0F1".into()),
            8 => Param::List(self.params(depth - 1)),
            _ => Param::Typed("LENGTH_MEASURE".into(), self.params(depth - 1)),
        }
    }
}

#[test]
fn random_entities_are_written_as_before() {
    const NAMES: [&str; 4] = ["LINE", "CARTESIAN_POINT", "AXIS2_PLACEMENT_3D", "A"];
    let mut random = Random(0x5EED_0F57_E9F1_1E5A);
    let (mut new, mut old) = (Writer::new(), Reference::default());
    // Entities met so far, to write again: identical ones must be found among thousands.
    let mut met: Vec<(&str, Vec<Param>)> = Vec::new();
    let mut again = 0;
    for _ in 0..20_000 {
        let before = new.len();
        let entity =
            if !met.is_empty() && random.below(2) == 0 { met[random.below(met.len())].clone() } else { (random.one(&NAMES), random.params(3)) };
        let (name, p) = &entity;
        let ids = match random.below(8) {
            0 => (new.add_distinct(name, p), old.add_distinct(name, p)),
            1 => {
                let records = [("REPRESENTATION_ITEM", p.clone()), (*name, p.clone()), ("BOUNDED_CURVE", vec![])];
                (new.add_complex(&records), old.add_complex(&records))
            }
            _ => (new.add(name, p), old.add(name, p)),
        };
        assert_eq!(ids.0, ids.1, "{entity:?}");
        assert_eq!(new.len(), old.lines.len());
        again += usize::from(new.len() == before);
        met.push(entity);
    }
    assert!(again > 2000 && new.len() > 4000, "{again} shared, {} written", new.len());
    assert!(new.non_finite() > 0);
    assert_eq!(new.non_finite(), old.non_finite);
    let data = new.data();
    assert!(data == old.data(), "the text differs");
    assert_eq!(new.into_text(), data);
}

/// Points and directions are written without a [`Param`] for each number.
#[test]
fn points_and_directions_are_written_as_before() {
    let mut random = Random(0xC0DE);
    let (mut new, mut old) = (Writer::after("HEAD;\n".into()), Reference::default());
    for _ in 0..2000 {
        let p = [random.real(), random.real(), random.real()];
        let coords = Param::List(p.iter().map(|x| Param::Real(*x)).collect());
        let mut g = GeomWriter::new(&mut new);
        for _ in 0..2 {
            assert_eq!(g.point(p), old.add("CARTESIAN_POINT", &[Param::Str(String::new()), coords.clone()]));
            assert_eq!(g.direction(p), old.add("DIRECTION", &[Param::Str(String::new()), coords.clone()]));
        }
    }
    assert_eq!(new.non_finite(), old.non_finite);
    assert!(new.data() == old.data(), "the text differs");
    assert!(new.into_text() == format!("HEAD;\n{}", old.data()), "the text differs");
}

#[test]
fn reals_are_written_as_before() {
    let mut random = Random(0xF10A7);
    let whole = (0..10_000).map(|i| f64::from(i) - 5000.0);
    let powers = (-320..309).flat_map(|e| [1.0, -2.0, 1.5, 9.999_999].map(|m| format!("{m}e{e}").parse::<f64>().unwrap()));
    let bits: Vec<f64> = (0..50_000).map(|_| f64::from_bits(random.next())).collect();
    for x in REALS.into_iter().chain(whole).chain(powers).chain(bits) {
        let mut text = String::new();
        real_into(x, &mut text);
        assert_eq!(text, Reference::real(x), "{:#x}", x.to_bits());
    }
}

/// Two entities of one hash are still two: the text decides.
#[test]
fn entities_of_one_hash_stay_apart() {
    let mut w = Writer::new();
    assert_eq!(w.add("A", &[]), 1);
    // As if `A()` had the hash of `B()`.
    w.shared.insert(text_hash(b"B()"), 1);
    assert_eq!(w.add("B", &[]), 2);
    assert_eq!(w.add("B", &[]), 2);
    assert_eq!(w.add("A", &[]), 1);
    assert_eq!(w.data(), "#1=A();\n#2=B();\n");
}

/// An entity whose text starts another's, or ends before it, is not it.
#[test]
fn an_entity_is_shared_with_the_whole_of_another_only() {
    let mut w = Writer::new();
    for _ in 0..2 {
        assert_eq!(w.add("A", &[Param::Ref(1)]), 1);
        assert_eq!(w.add("A", &[Param::Ref(12)]), 2);
        assert_eq!(w.add("AA", &[Param::Ref(1)]), 3);
    }
    // Ids of two digits and more are found again too.
    for _ in 0..2 {
        for i in 0..1200 {
            assert_eq!(w.add("N", &[Param::Int(i)]), i as u64 + 4);
        }
    }
    assert_eq!(w.len(), 1203);
}

#[test]
fn permitted_metadata_controls_are_encoded_without_loss() {
    // Part 21 X2 encodes UCS-2 code points: TAB=0009, LF=000A, CR=000D.
    assert_eq!(super::string("AB\t12"), "'AB\\X2\\0009\\X0\\12'");
    assert_eq!(super::string("B\n2\r3"), "'B\\X2\\000A\\X0\\2\\X2\\000D\\X0\\3'");
    assert_eq!(super::string("PN-12"), "'PN-12'");
}

/// A transformation inherits two names, one each from representation_item
/// and functionally_defined_transformation, then the latter's description.
#[test]
fn edition_two_replica_keeps_the_operator_axes_in_their_fields() {
    use crate::geom::{Curve, Transform};
    use crate::p21;
    use solidcore_record::step::protocol::Ap242Edition;

    let mut w = Writer::new();
    let context = w.add("APPLICATION_CONTEXT", &[Param::Str("mechanical".into())]);
    w.add(
        "APPLICATION_PROTOCOL_DEFINITION",
        &[
            Param::Str("international standard".into()),
            Param::Str("ap242_managed_model_based_3d_engineering".into()),
            Param::Int(2020),
            Param::Ref(context),
        ],
    );
    let x = [1.0, 0.0, 0.0];
    let transform = Transform { origin: [4.0, 5.0, 6.0], x, y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0], scale: 2.0 };
    let line = Curve::Line { origin: [0.0; 3], direction: x, magnitude: 1.0 };
    GeomWriter::new(&mut w).curve(&Curve::Replica { parent: line.into(), transform });
    let text = w.file("replica.step", &Ap242Edition::Second.schema());
    p21::check_edition_two(&text).unwrap();
    let ex = p21::parse(&text).unwrap();
    let op = ex.entities.values().find(|e| e.name() == "CARTESIAN_TRANSFORMATION_OPERATOR_3D").unwrap();
    assert_eq!(op.params().len(), 8);
    assert_eq!(op.params()[6].as_f64(), Some(2.0));
    let point = ex.get(op.params()[5].as_ref_id().unwrap()).unwrap();
    assert_eq!(point.params()[1], Param::List(vec![Param::Real(4.0), Param::Real(5.0), Param::Real(6.0)]));
}
