//! The same kernel calls, compiled in and through a kernel library: box, union with a second box,
//! fillet of four edges, mass, tessellate, store and restore. Prints per-op medians, both ways.
//!
//! `cargo run --profile profiling -p solidcraft-kernel-dylib --example dylib_bench -- <lib.so> [rounds]`
#![allow(clippy::print_stderr, clippy::print_stdout, clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::time::Instant;

use solidcraft_kernel_api::{BoolOp, FilletTurn, HeldBody, HeldKernel, Primitive, Vec3};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3 { x, y, z }
}

#[derive(Default)]
struct Times(Vec<(&'static str, Vec<f64>)>);
impl Times {
    fn add(&mut self, op: &'static str, ms: f64) {
        match self.0.iter_mut().find(|(o, _)| *o == op) {
            Some((_, v)) => v.push(ms),
            None => self.0.push((op, vec![ms])),
        }
    }
    fn median(&self, op: &str) -> f64 {
        let mut v = self.0.iter().find(|(o, _)| *o == op).map(|(_, v)| v.clone()).unwrap_or_default();
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
    }
}

fn time<T>(t: &mut Times, op: &'static str, f: impl FnOnce() -> T) -> T {
    let s = Instant::now();
    let r = f();
    t.add(op, s.elapsed().as_secs_f64() * 1e3);
    r
}

/// One round; returns (volume, faces, edges, triangles, stored bytes).
fn round(k: &dyn HeldKernel, t: &mut Times) -> (f64, usize, usize, usize, usize) {
    let a = time(t, "box", || k.primitive(&Primitive::Box { a: v(-40.0, -25.0, 0.0), b: v(40.0, 25.0, 20.0) }).unwrap().unwrap());
    let b = k.primitive(&Primitive::Box { a: v(-10.0, -10.0, 0.0), b: v(10.0, 10.0, 30.0) }).unwrap().unwrap();
    let u: Arc<dyn HeldBody> = time(t, "union", || k.boolean(a.as_ref(), b.as_ref(), BoolOp::Union).unwrap().unwrap().unwrap());
    let edges = [v(40.0, 25.0, 10.0), v(-40.0, 25.0, 10.0), v(40.0, -25.0, 10.0), v(-40.0, -25.0, 10.0)];
    let f = time(t, "fillet4", || k.fillet(u.as_ref(), &edges, 5.0, FilletTurn::Mitre).unwrap().unwrap());
    let m = time(t, "mass", || f.mass().unwrap().unwrap());
    let mesh = time(t, "tessellate", || f.tessellate(0.05, None).unwrap().unwrap());
    let stored = time(t, "store", || f.store().unwrap().unwrap());
    let back = time(t, "restore", || k.restore(&stored).unwrap().unwrap());
    let (n_faces, n_edges) = back.counts().unwrap();
    time(t, "bounds", || back.bounds());
    // A drag of the fillet's radius: each frame rounds again and meshes the result.
    time(t, "drag30", || {
        for i in 0..30 {
            let r = 1.0 + f64::from(i) * 0.25;
            let made = k.fillet(u.as_ref(), &edges, r, FilletTurn::Mitre).unwrap().unwrap();
            made.tessellate(0.05, None).unwrap().unwrap();
        }
    });
    // Hover picking: 1000 rays at the rounded body.
    time(t, "ray1000", || {
        for i in 0..1000 {
            let x = -35.0 + f64::from(i % 70);
            f.ray([x, 0.0, 100.0], [0.0, 0.0, -1.0]).unwrap().unwrap();
        }
    });
    (m.volume, n_faces, n_edges, mesh.triangles.len(), stored.bytes.len())
}

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: dylib_bench <lib> [rounds]");
    let rounds: usize = args.next().and_then(|r| r.parse().ok()).unwrap_or(20);
    // `compiled` or `library`: that kernel alone in this process, so neither copy's code evicts
    // the other's from the caches; prints `op median_ms` lines.
    let only = args.next();
    let lib = solidcraft_kernel_dylib::load(std::path::Path::new(&path)).unwrap_or_else(|e| panic!("{e}"));
    let compiled = solidcraft_kernel_solidcore::loopback::LoopbackKernel;
    if let Some(only) = only.as_deref() {
        let k: &dyn HeldKernel = if only == "compiled" { &compiled } else { &lib };
        let mut t = Times::default();
        round(k, &mut Times::default());
        for _ in 0..rounds {
            round(k, &mut t);
        }
        for (op, _) in &t.0 {
            println!("{only} {op} {:.5}", t.median(op));
        }
        return;
    }
    let (mut tc, mut td) = (Times::default(), Times::default());
    let mut last = (None, None);
    // Warm both, then alternate so neither gets the warmer caches.
    round(&compiled, &mut Times::default());
    round(&lib, &mut Times::default());
    for _ in 0..rounds {
        last.0 = Some(round(&compiled, &mut tc));
        last.1 = Some(round(&lib, &mut td));
    }
    // The boundary alone: an empty call, a million times.
    let n = 1_000_000u32;
    let s = Instant::now();
    for _ in 0..n {
        std::hint::black_box(lib.ping());
    }
    println!("ping: {:.1} ns per empty round trip", s.elapsed().as_secs_f64() * 1e9 / f64::from(n));
    println!("results compiled-in: {:?}", last.0);
    println!("results library   : {:?}", last.1);
    println!("same results: {}", last.0 == last.1);
    println!("{:<11} {:>12} {:>12} {:>11} {:>8}", "op", "compiled ms", "library ms", "delta us", "delta %");
    for (op, _) in &tc.0 {
        let (c, d) = (tc.median(op), td.median(op));
        println!("{op:<11} {c:>12.4} {d:>12.4} {:>11.1} {:>8.2}", (d - c) * 1e3, (d - c) / c * 100.0);
    }
}
