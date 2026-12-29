//! An assembly can save `intended_contacts`: pairs of parts that touch or overlap by design, each
//! side a body (`{"body": name}`) or an occurrence (`{"occurrence": id}`), with the reason the user
//! gave (#32248). A body side whose body is gone and whose name another body was later renamed to
//! is saved as `{"gone_body": name}` and matches no body. Interference and Clearance list such a pair as intended instead of as a clash or
//! a near miss. An older design has none, and every overlap and near miss is listed as before. The
//! last release opens a design that has them with its notice that a newer SolidCraft saved it,
//! ignores the list, and lists those pairs among the clashes and near misses again.
