//! A feature can carry `started_component`: the id of the component that the New Component operation of Extrude, Revolve, Sweep, Loft, Pipe, Thicken, Boundary Fill, Coil, Finish Form and the primitives
//! made for it. Its edit window then opens on New Component, and choosing another
//! operation moves it back to the parent component. It is saved only when set. An older design
//! has none, so its Extrudes open as they did. The last release opens a design that has it with
//! a warning about the newer format and keeps the key, which it doesn't read, when it saves.
