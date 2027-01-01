//! `changed_faces` finds the copies of each body `now` shows by grouping `now`'s bodies once.
//! The old per-body scan is kept here as the reference: same copies, same order, far fewer
//! name comparisons. Pure logic, no rendering.

use super::group_by_key;
use std::cell::Cell;

struct Item {
    name: String,
    definition: Option<String>,
}

impl Item {
    fn definition_name(&self) -> &str {
        self.definition.as_deref().unwrap_or(&self.name)
    }
}

/// The scan `changed_faces` used to make for each body `b`: `now`'s bodies placing `b`.
fn reference<'a>(items: &'a [Item], b: &str, compares: &Cell<usize>) -> Vec<&'a Item> {
    items
        .iter()
        .filter(|c| {
            compares.set(compares.get() + 1);
            c.definition_name() == b
        })
        .collect()
}

fn grouped<'a>(items: &'a [Item], keyed: &Cell<usize>) -> std::collections::HashMap<&'a str, Vec<&'a Item>> {
    group_by_key(items, |c| {
        keyed.set(keyed.get() + 1);
        c.definition_name()
    })
}

fn same(a: &[&Item], b: &[&Item]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| std::ptr::eq(*x, *y))
}

fn item(name: &str, definition: Option<&str>) -> Item {
    Item { name: name.to_string(), definition: definition.map(str::to_string) }
}

/// Parity of both lookups over every name that may be asked for, and the comparison counts.
fn check(items: &[Item], asked: &[String]) -> (usize, usize) {
    let (old, new) = (Cell::new(0), Cell::new(0));
    let groups = grouped(items, &new);
    for b in asked {
        let want = reference(items, b, &old);
        let got = groups.get(b.as_str()).map_or(&[][..], Vec::as_slice);
        assert!(same(&want, got), "copies of {b}");
    }
    (old.get(), new.get())
}

fn lcg(state: &mut u64) -> usize {
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    (*state >> 33) as usize
}

#[test]
fn grouping_matches_the_scan_on_random_placements() {
    let mut seed = 0x5eed_u64;
    for round in 0..40 {
        let n = 1 + lcg(&mut seed) % 60;
        let pool = 1 + lcg(&mut seed) % 12;
        let items: Vec<Item> = (0..n)
            .map(|i| match lcg(&mut seed) % 3 {
                0 => item(&format!("B{}", lcg(&mut seed) % pool), None),
                1 => item(&format!("B{i}.{round}"), Some(&format!("B{}", lcg(&mut seed) % pool))),
                _ => item(&format!("B{}", lcg(&mut seed) % pool), Some(&format!("B{}", lcg(&mut seed) % pool))),
            })
            .collect();
        let asked: Vec<String> = (0..pool + 3).map(|k| format!("B{k}")).collect();
        check(&items, &asked);
    }
}

#[test]
fn grouping_matches_the_scan_on_edge_cases() {
    let items = vec![
        item("A", None),
        item("A", None),
        item("A#2", Some("A")),
        item("", None),
        item("", Some("")),
        item("NaN", None),
        item("inf", Some("1e300")),
        item("A", Some("B")),
    ];
    let asked: Vec<String> = ["A", "B", "", "NaN", "inf", "1e300", "missing", "a"].iter().map(|s| s.to_string()).collect();
    check(&items, &asked);
    check(&[], &asked);
    let groups = group_by_key(&items, |c| c.definition_name());
    let a: Vec<&str> = groups["A"].iter().map(|c| c.name.as_str()).collect();
    assert_eq!(a, ["A", "A", "A#2"], "duplicates stay, in order");
}

#[test]
fn grouping_cuts_the_comparisons_on_a_large_assembly() {
    let items: Vec<Item> = (0..300).map(|i| item(&format!("Part{i}"), None)).collect();
    let asked: Vec<String> = items.iter().map(|c| c.name.clone()).collect();
    let (old, new) = check(&items, &asked);
    assert_eq!(old, 300 * 300);
    assert_eq!(new, 300);
    assert!(old >= new * 100, "{old} against {new}");
}

/// `cargo test -p solidcraft-ui-egui --lib changed_faces_tests::bench -- --ignored --nocapture`
#[test]
#[ignore = "prints the counts"]
fn bench_comparison_counts() {
    println!("| Bodies | Before (name comparisons) | After (key reads) |");
    for n in [100usize, 300, 1000] {
        let items: Vec<Item> = (0..n).map(|i| item(&format!("Part{i}"), None)).collect();
        let asked: Vec<String> = items.iter().map(|c| c.name.clone()).collect();
        let (old, new) = check(&items, &asked);
        println!("| {n} | {old} | {new} |");
    }
}
