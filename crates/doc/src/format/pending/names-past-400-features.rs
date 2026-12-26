//! A body with 400 features or more before it is named from its exact history, as an earlier one
//! is, instead of by the numbers of its faces (`Cleat:face:3`), so what is picked on it is saved
//! under those names (#38339). The model cache holds them too, each face's number as one of its
//! other names, and how many features the body itself was made by (`chain`). An older design opens
//! without `chain`, which then reads as the features before the body, and what it picked by number
//! is found by it. The last release warns about the newer format number; evaluated again there, such
//! a design loses what was picked past the 400 features under the new names.
