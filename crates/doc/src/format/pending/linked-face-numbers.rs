//! The Import feature of a linked STEP file can save `link_face_numbers`: the digest of the file
//! they are for (`file`) and for each body (`bodies`) the number each of its faces goes by
//! (`faces`, in the file's order) and the first number no face had yet (`next`). Update Links writes it when the new version of the file lists the faces in
//! another order, or adds or removes some, so what is built on a face stays on that face (#39268).
//! Older designs never have it: their faces go by their place in the file, as before, and build as
//! they did. The last release warns about the newer format and keeps the field on save, but numbers
//! the faces by their place in the file. When it takes in a newer file, the digest no longer fits:
//! the numbers are then ignored, and the design opens as that release left it.
