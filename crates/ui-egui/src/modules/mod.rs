mod command_catalog;
pub(crate) mod command_search;
mod status_line;
pub(crate) mod view_navigation;

use crate::SolveApp;
use crate::ui_intent::Runtime;

pub(super) fn runtime() -> Runtime<SolveApp> {
    let mut runtime = Runtime::default();
    match command_catalog::CommandCatalog::new() {
        Ok(catalog) => {
            runtime.register(Box::new(catalog));
        }
        Err(error) => log::error!("Invalid catalog module ID: {error}"),
    }
    match command_search::CommandSearch::new() {
        Ok(search) => {
            runtime.register(Box::new(search));
        }
        Err(error) => log::error!("Invalid search module ID: {error}"),
    }
    match status_line::StatusLine::new() {
        Ok(status) => {
            runtime.register(Box::new(status));
        }
        Err(error) => log::error!("Invalid status module ID: {error}"),
    }
    match view_navigation::ViewNavigation::new() {
        Ok(navigation) => {
            runtime.register(Box::new(navigation));
        }
        Err(error) => log::error!("Invalid navigation module ID: {error}"),
    }
    runtime
}
