mod status_line;

use crate::SolveApp;
use crate::ui_intent::Runtime;

pub(super) fn runtime() -> Runtime<SolveApp> {
    let mut runtime = Runtime::default();
    match status_line::StatusLine::new() {
        Ok(status) => {
            runtime.register(Box::new(status));
        }
        Err(error) => log::error!("Invalid status module ID: {error}"),
    }
    runtime
}
