//! `solidcraft-cli` with the scx kernel compiled in: `SOLIDCRAFT_KERNEL=scx` makes the router
//! ask scx first for every operation it takes (the crate docs). Without the variable it is
//! `solidcraft-cli`, solidcore running everything.

fn main() -> std::process::ExitCode {
    solidcraft_cli::run_with_kernels(vec![std::sync::Arc::new(solidcraft_kernel_scx::ScxKernel)])
}
