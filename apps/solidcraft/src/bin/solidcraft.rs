//! The `solidcraft` program: the desktop app in [`solidcraft::run`].
//!
//! Kept to this one call so a binary built outside this tree can run the same app with a kernel of
//! its own registered first (`solidcraft::register_kernel`).

#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

fn main() -> eframe::Result {
    solidcraft::run()
}
