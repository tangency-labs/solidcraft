//! The saved visibility can list hidden cable routes (`visibility.hidden_routes`, route ids),
//! set by the eyes of the browser's Cable routes folder: their centrelines are not drawn, while
//! the routes, their Cable bodies and their checks stay as they are. A design without it draws
//! every route, as it always did. The last release ignores the list and draws every route; it
//! warns about the newer format and keeps the list when it saves, except in one case: when the
//! file's visibility held nothing it reads (only hidden routes) and an eye was changed there,
//! the last release writes its own visibility in place of the one it kept whole, and the list
//! is lost without a note. That is the shared newer-file merge (`solidcraft_format::newer`),
//! which puts a kept section back only where the writer left it out.
