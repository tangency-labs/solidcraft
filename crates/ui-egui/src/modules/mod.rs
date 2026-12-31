pub(crate) mod app_menu;
mod command_catalog;
pub(crate) mod command_search;
#[cfg(test)]
mod command_search_tests;
pub(crate) mod notices;
mod selection_filter;
mod status_line;
pub(crate) mod view_navigation;
pub(crate) mod viewport_overlay;

use crate::SolveApp;
use crate::ui_intent::Runtime;

pub(super) fn runtime() -> Runtime<SolveApp> {
    let mut runtime = Runtime::default();
    match app_menu::AppMenu::new() {
        Ok(menu) => {
            runtime.register(Box::new(menu));
        }
        Err(error) => log::error!("Invalid app menu module ID: {error}"),
    }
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
    match selection_filter::SelectionFilter::new() {
        Ok(filter) => {
            runtime.register(Box::new(filter));
        }
        Err(error) => log::error!("Invalid selection filter module ID: {error}"),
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
    match notices::Notices::new() {
        Ok(module) => {
            runtime.register(Box::new(module));
        }
        Err(error) => log::error!("Invalid notices module ID: {error}"),
    }
    match viewport_overlay::ViewportOverlay::new() {
        Ok(module) => {
            runtime.register(Box::new(module));
        }
        Err(error) => log::error!("Invalid viewport overlay module ID: {error}"),
    }
    runtime
}
