//! `assembly.joint_groups` lists the joints each Rigid Group made, kept together as one entry:
//! `{"id": 41, "name": "Rigid Group1", "joints": [38, 39, 40]}`. The joints themselves are saved in
//! `assembly.joints` as before and place the parts without it. An older design has no
//! `joint_groups`, so its rigid joints stay separate entries and nothing in it is rewritten. The
//! last release opens a design that has them with a warning about the newer format, shows the
//! joints one by one and keeps the key as it came.
