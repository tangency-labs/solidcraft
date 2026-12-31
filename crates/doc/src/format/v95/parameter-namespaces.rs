//! Parameter groups can have parents and explicitly name a namespace. Qualified
//! user parameter names use dots. Older groups remain ordinary root groups and
//! old names stay flat. The last release warns on opening a newer design and
//! keeps unknown fields when saving, but cannot evaluate qualified names.
