//! The C compiler of the wasm check on a Mac. The script engine is C code (QuickJS, by
//! `rquickjs-sys`), and Apple's clang, which every Mac builds with, has no WebAssembly target.
//! LLVM's own clang has one, but Homebrew keeps it out of `PATH`.

use std::process::{Command, Stdio};

/// The variables the `cc` crate takes the compiler of a wasm build from.
const CHOSEN: [&str; 4] = ["CC_wasm32-unknown-unknown", "CC_wasm32_unknown_unknown", "TARGET_CC", "CC"];
/// Homebrew's LLVM: on Apple silicon, and on Intel.
const HOMEBREW: [&str; 2] = ["/opt/homebrew/opt/llvm/bin/clang", "/usr/local/opt/llvm/bin/clang"];

/// The compiler to name for a wasm build; `None` when cargo finds a fitting one by itself, as it
/// does on every other system, or the caller has chosen one. The error says what to install.
pub fn find() -> Result<Option<&'static str>, String> {
    if cfg!(target_os = "macos") { choose(|name| std::env::var_os(name).is_some(), builds_wasm) } else { Ok(None) }
}

/// Names the compiler for `c`, a cargo command that builds for wasm.
pub fn set(c: &mut Command) -> Result<(), String> {
    if let Some(clang) = find()? {
        eprintln!("wasm: C code is compiled with {clang}, as the default clang has no wasm target");
        c.env("CC_wasm32_unknown_unknown", clang);
    }
    Ok(())
}

fn choose(is_set: impl Fn(&str) -> bool, builds_wasm: impl Fn(&str) -> bool) -> Result<Option<&'static str>, String> {
    if CHOSEN.into_iter().any(is_set) || builds_wasm("clang") {
        return Ok(None);
    }
    HOMEBREW.into_iter().find(|clang| builds_wasm(clang)).map(Some).ok_or_else(|| {
        "the wasm check compiles C code, and Apple's clang has no wasm target: run `brew install llvm`, \
         or name a clang that has one in CC_wasm32_unknown_unknown (docs/building.md)"
            .into()
    })
}

/// Whether `clang` runs and has a wasm target.
fn builds_wasm(clang: &str) -> bool {
    let out = Command::new(clang).arg("--print-targets").stdin(Stdio::null()).stderr(Stdio::null()).output();
    out.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).split_whitespace().any(|word| word == "wasm32"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_compiler_the_caller_chose_is_left_alone() {
        for name in CHOSEN {
            assert_eq!(choose(|n| n == name, |_| false), Ok(None), "{name}");
        }
    }

    #[test]
    fn homebrews_clang_is_named_only_when_the_default_one_has_no_wasm_target() {
        assert_eq!(choose(|_| false, |_| true), Ok(None), "the default one does");
        for brew in HOMEBREW {
            assert_eq!(choose(|_| false, |clang| clang == brew), Ok(Some(brew)));
        }
    }

    #[test]
    fn without_any_fitting_clang_the_error_says_what_to_install() {
        let e = choose(|_| false, |_| false).unwrap_err();
        assert!(e.contains("brew install llvm") && e.contains("CC_wasm32_unknown_unknown"), "{e}");
        assert!(!builds_wasm("no-such-clang"), "a clang that is not there builds nothing");
    }
}
