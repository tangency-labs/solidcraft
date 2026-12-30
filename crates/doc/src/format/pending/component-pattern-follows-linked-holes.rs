//! A link keeps the patterns of features its design has (`patterns` of a design's link: name, holes and the
//! places of their copies), and a pattern of components that follows one of them names it beside the feature
//! that holds the linked bodies (`linked` of the layout `follow`, #44337). An older link has no `patterns`
//! and opens as it did: the next Update Links reads them, and only then can components follow one. So no step
//! is needed. The last release opens a design with either with a newer-format warning and keeps both fields
//! as they are when it saves the design; the copies stay where they were saved.
