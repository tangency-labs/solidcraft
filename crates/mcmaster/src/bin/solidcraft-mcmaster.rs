//! The McMaster-Carr window as a program of its own (Linux packages ship it beside `solidcraft`):
//! `solidcraft-mcmaster [--mcmaster-browser] <parts folder> <profile folder> [start page]`. It
//! prints its events on standard output and ends when its standard input closes. A start page on
//! 127.0.0.1 tries the download handling without going to mcmaster.com.
#![allow(clippy::print_stderr)]

use solidcraft_mcmaster::browser::{Options, run};

fn main() {
    let mut args = std::env::args_os().skip(1).peekable();
    // The app starts it the way it starts itself: the window's argument first.
    if args.peek().is_some_and(|a| a == solidcraft_mcmaster::launcher::ARG) {
        args.next();
    }
    let Some(mut options) = Options::from_args(&mut args) else {
        eprintln!("usage: solidcraft-mcmaster <parts folder> <profile folder> [start page]");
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
