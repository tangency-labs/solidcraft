//! The McMaster-Carr window on its own, printing its events: `cargo run -p solidcraft-mcmaster
//! --features webview --example mcmaster-browser -- <parts folder> <profile folder> [start page]`.
//! A start page on 127.0.0.1 tries the download handling without going to mcmaster.com.
#![allow(clippy::print_stderr)]

use solidcraft_mcmaster::browser::{Options, run};

fn main() {
    let mut args = std::env::args_os().skip(1);
    let Some(mut options) = Options::from_args(&mut args) else {
        eprintln!("usage: mcmaster-browser <parts folder> <profile folder> [start page]");
        std::process::exit(2);
    };
    if let Some(start) = args.next() {
        options.start = start.to_string_lossy().into_owned();
    }
    if let Err(e) = run(options) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
