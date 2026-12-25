use super::super::p21;
use super::*;

/// What is not used of a file with the entities `data`.
fn found(data: &str) -> Vec<NotUsed> {
    let text = format!("ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n{data}\nENDSEC;\nEND-ISO-10303-21;\n");
    find(&p21::parse(&text).unwrap())
}

/// The same as `(kind, count)` pairs.
fn counts(data: &str) -> Vec<(NotUsedKind, usize)> {
    found(data).iter().map(|n| (n.kind, n.count)).collect()
}
