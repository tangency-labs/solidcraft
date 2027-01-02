//! An Intersection Curve (a sketch link `intersection`) saves the persistent name of the face each of
//! its sides was picked on, with the point that side had then (`side_faces`: `a` and `b`, each with
//! `name` and `at`). The curve follows those faces by name, and the sketch says so when one is gone
//! (#43569, #41226); by the point alone a side went to another face that was nearer. A name counts
//! only while its side still has that point. A side that is a body or a sketch curve has none. An
//! older design has none either: its sides are the faces nearest their points, as before, and get
//! their names when the sketch is next edited. The last release opens a design saved with this with a
//! warning about the newer format number and finds the faces by their points, as it always did; where
//! it moves such a point, the name saved with the old one no longer counts here. A face whose name
//! holds a place in the kernel's order gives no name to save, as for `curve-face-names`.
