//! Tests of `solidcraft_engine::schema` that need only its public API.

#[allow(unused_imports)]
pub use solidcraft_engine::schema::*;

#[path = "."]
pub(crate) mod drawing_table {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::drawing_table::*;
    #[path = "drawing_table_tests.rs"]
    mod tests;
}
