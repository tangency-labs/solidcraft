//! A canvas whose photo was taken at an angle saves how it is laid flat in `perspective`: the four
//! corners of a rectangle in the photo, the rectangle's width and height in mm, and the canvas's
//! size before (#39296). The photo stays as it was inserted. An older design has no such field and
//! shows its pictures as it always did. The last release opens a design that has it with a warning
//! about the newer format number, keeps the field it can't read, and shows the photo as taken, at
//! the straightened picture's width.
