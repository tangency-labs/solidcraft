//! What an FBX file is written for: any program, Blender 4.5 LTS or Unity 2022.3. All that differs
//! between them is in [`Preset`]; the writer is one.

use std::collections::HashMap;

use crate::frame::Frame;
use crate::scene::Names;
use crate::{Node, Scene};

/// The program a file is written for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Target {
    /// Any program that reads FBX.
    #[default]
    Any,
    /// Blender 4.5 LTS.
    Blender,
    /// Unity 2022.3 (2022.3.22f1).
    Unity,
}

/// How an FBX file is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub target: Target,
    /// A custom FBX: written so that the target reads all of it with its default import settings.
    /// Without a target it changes nothing.
    pub custom: bool,
}

/// How a target's custom file says its materials.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Looks {
    /// FBX's own Phong material, with numbers where Blender's files have them.
    Phong,
    /// Beside those, a 3ds Max Physical Material, which has metallic, roughness and refraction.
    /// `alpha` says what makes a surface see-through: its cut-out weight, or its transparency.
    Physical { alpha: Alpha },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Alpha {
    Cutout,
    Transparency,
}

/// Where a target wants names to differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unique {
    /// Each object in the file has a name of its own.
    Everywhere,
    /// The objects below one parent do.
    Siblings,
}

/// What a file for a target is like.
#[derive(Clone, Copy, Debug)]
pub(super) struct Preset {
    /// The FBX version: 7400 is 7.4 (FBX 2014), 7700 is 7.7 (FBX 2020).
    pub version: u32,
    pub frame: Frame,
    /// `UpAxis`, then `FrontAxis` and its sign, as the file states `frame`; X is to the side.
    pub axes: (i64, i64, i64),
    pub looks: Looks,
    names: Option<Naming>,
    /// Everything is put below one object: Unity drops a lone object at the top and gives the
    /// model the file's name instead.
    root: bool,
}

/// What a target takes as it is.
#[derive(Clone, Copy, Debug)]
struct Naming {
    program: &'static str,
    unique: Unique,
    /// The longest name, in bytes.
    longest: usize,
    /// What it makes of glass.
    glass: &'static str,
}

impl Options {
    pub(super) fn preset(self) -> Preset {
        const Y_UP: Preset = Preset { version: 7400, frame: Frame::Y_UP, axes: (1, 2, 1), looks: Looks::Phong, names: None, root: false };
        // As Blender's own files: FBX 7.4, but with its axes, so that no object is turned.
        const BLENDER: Preset = Preset { frame: Frame::BLENDER, axes: (2, 1, -1), ..Y_UP };
        // The version of the FBX SDK 2020 that Unity 2022.3 reads files with.
        const UNITY: Preset = Preset { version: 7700, ..Y_UP };
        match (self.target, self.custom) {
            (Target::Any, _) => Y_UP,
            (Target::Blender, false) => BLENDER,
            (Target::Blender, true) => Preset {
                looks: Looks::Physical { alpha: Alpha::Cutout },
                names: Some(Naming {
                    program: "Blender",
                    unique: Unique::Everywhere,
                    longest: 63,
                    glass: "Blender's older FBX importer, which reads dropped files, shows glass as a see-through surface; its newer one reads it as glass",
                }),
                ..BLENDER
            },
            (Target::Unity, false) => UNITY,
            (Target::Unity, true) => Preset {
                looks: Looks::Physical { alpha: Alpha::Transparency },
                names: Some(Naming {
                    program: "Unity",
                    unique: Unique::Siblings,
                    longest: 250,
                    glass: "Unity shows glass as a see-through surface, which doesn't bend light",
                }),
                root: true,
                ..UNITY
            },
        }
    }
}

impl Preset {
    /// Makes the scene one the target reads as it is, and says in `notes` what that changed.
    pub fn fit(&self, scene: &mut Scene, notes: &mut Vec<String>) {
        let Some(names) = self.names else { return };
        // Neither program hides what is below a hidden object.
        let shown = scene.shown();
        for (node, shown) in scene.nodes.iter_mut().zip(shown) {
            (node.visible, node.drawn) = (true, shown);
        }
        if self.root {
            for node in &mut scene.nodes {
                node.parent = Some(node.parent.map_or(0, |p| p + 1));
            }
            scene.nodes.insert(0, Node::new(scene.name.clone()));
        }
        names.fit(scene, notes);
        let glass: Vec<&str> = scene.materials.iter().filter(|m| m.transmission > 0.0).map(|m| m.name.as_str()).collect();
        if !glass.is_empty() {
            notes.push(format!("{}: {}", glass.join(", "), names.glass));
        }
    }
}

impl Naming {
    fn fit(self, scene: &mut Scene, notes: &mut Vec<String>) {
        let mut taken: HashMap<Option<usize>, Names> = HashMap::new();
        let mut changed = Vec::new();
        let mut rename = |name: &mut String, names: &mut Names| {
            let fitted = names.unique(name, "Object");
            if fitted != *name {
                changed.push(format!("\"{name}\" as \"{fitted}\""));
                *name = fitted;
            }
        };
        for node in &mut scene.nodes {
            let below = if self.unique == Unique::Siblings { node.parent } else { None };
            rename(&mut node.name, taken.entry(below).or_insert_with(|| Names::up_to(self.longest)));
        }
        // Both programs know a material by its name.
        let mut names = Names::up_to(self.longest);
        for material in &mut scene.materials {
            rename(&mut material.name, &mut names);
        }
        if changed.is_empty() {
            return;
        }
        let more = changed.len().saturating_sub(SHOWN_NAMES);
        changed.truncate(SHOWN_NAMES);
        if more > 0 {
            changed.push(format!("… (+{more})"));
        }
        notes.push(format!(
            "{} takes names of at most {} bytes that differ from each other, so these are renamed: {}",
            self.program,
            self.longest,
            changed.join(", ")
        ));
    }
}

/// Most renamed objects a note lists.
const SHOWN_NAMES: usize = 12;

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(names: &[(&str, Option<usize>)]) -> Scene {
        let nodes = names.iter().map(|(name, parent)| Node { parent: *parent, ..Node::new(*name) }).collect();
        Scene { name: "Robot".into(), nodes, ..Default::default() }
    }

    fn fitted(target: Target, names: &[(&str, Option<usize>)]) -> (Vec<String>, Vec<Option<usize>>, Vec<String>) {
        let (mut scene, mut notes) = (tree(names), Vec::new());
        Options { target, custom: true }.preset().fit(&mut scene, &mut notes);
        (scene.nodes.iter().map(|n| n.name.clone()).collect(), scene.nodes.iter().map(|n| n.parent).collect(), notes)
    }

    #[test]
    fn blender_gets_names_that_differ_and_unity_ones_that_differ_below_a_parent() {
        let arms = [("Arm:1", None), ("Plate", Some(0)), ("Arm:2", None), ("Plate", Some(2)), ("Plate", Some(2))];
        let (names, parents, notes) = fitted(Target::Blender, &arms);
        assert_eq!(names, ["Arm:1", "Plate", "Arm:2", "Plate.001", "Plate.002"]);
        assert_eq!(parents, [None, Some(0), None, Some(2), Some(2)]);
        assert!(notes.len() == 1 && notes[0].contains("\"Plate\" as \"Plate.001\", \"Plate\" as \"Plate.002\""), "{notes:?}");
        let (names, parents, notes) = fitted(Target::Unity, &arms);
        assert_eq!(names, ["Robot", "Arm:1", "Plate", "Arm:2", "Plate", "Plate.001"]);
        assert_eq!(parents, [None, Some(0), Some(1), Some(0), Some(3), Some(3)]);
        assert_eq!(notes.len(), 1);
        assert!(fitted(Target::Blender, &arms[..3]).2.is_empty(), "nothing changed, nothing said");
    }

    #[test]
    fn long_names_are_cut_between_characters() {
        let long = "部".repeat(30);
        let (names, _, notes) = fitted(Target::Blender, &[(long.as_str(), None), (long.as_str(), None), ("", None)]);
        assert_eq!(names[0], "部".repeat(21));
        assert_eq!(names[1], format!("{}.001", "部".repeat(19)));
        assert_eq!(names[2], "Object");
        assert!(names.iter().all(|n| n.len() <= 63) && notes.len() == 1);
    }

    #[test]
    fn what_is_below_a_hidden_object_is_hidden_and_any_program_gets_the_scene_as_it_is() {
        let mut scene = tree(&[("Arm", None), ("Plate", Some(0))]);
        scene.nodes[0].visible = false;
        let before = scene.clone();
        for options in [Options::default(), Options { target: Target::Blender, custom: false }, Options { target: Target::Any, custom: true }] {
            options.preset().fit(&mut scene, &mut Vec::new());
            assert_eq!(scene, before);
        }
        Options { target: Target::Blender, custom: true }.preset().fit(&mut scene, &mut Vec::new());
        assert!(scene.nodes.iter().all(|n| n.visible && !n.drawn));
    }
}
