//! Read-only access to the skill documents shipped with SolidCraft.

use serde_json::{Map, Value};

struct Skill {
    name: &'static str,
    files: &'static [(&'static str, Text)],
}

/// A skill file: written by hand, or generated from the code once, the first time it is read.
#[derive(Clone, Copy)]
enum Text {
    Fixed(&'static str),
    Built(fn() -> &'static str),
}

impl Text {
    fn text(self) -> &'static str {
        match self {
            Text::Fixed(text) => text,
            Text::Built(build) => build(),
        }
    }
}

/// `solidcraft-modeling/script-commands.md`: every command a script can call, from the registry.
fn script_commands() -> &'static str {
    static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TEXT.get_or_init(solidcraft_engine::script_api::commands_reference)
}

// Exact names only: these are embedded documents, never filesystem paths to open.
const SKILLS: &[Skill] = &[
    Skill {
        name: "solidcraft-checking",
        files: &[
            ("SKILL.md", Text::Fixed(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/skills/solidcraft-checking/SKILL.md")))),
            (
                "reference/porting.md",
                Text::Fixed(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/skills/solidcraft-checking/reference/porting.md"))),
            ),
        ],
    },
    Skill {
        name: "solidcraft-editing",
        files: &[("SKILL.md", Text::Fixed(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/skills/solidcraft-editing/SKILL.md"))))],
    },
    Skill {
        name: "solidcraft-mechanisms",
        files: &[
            ("SKILL.md", Text::Fixed(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/skills/solidcraft-mechanisms/SKILL.md")))),
            ("reference.md", Text::Fixed(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/skills/solidcraft-mechanisms/reference.md")))),
        ],
    },
    Skill {
        name: "solidcraft-modeling",
        files: &[
            ("SKILL.md", Text::Fixed(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/skills/solidcraft-modeling/SKILL.md")))),
            ("reference.md", Text::Fixed(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/skills/solidcraft-modeling/reference.md")))),
            ("scripting.md", Text::Fixed(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/skills/solidcraft-modeling/scripting.md")))),
            ("script-commands.md", Text::Built(script_commands)),
        ],
    },
    Skill {
        name: "solidcraft-reporting",
        files: &[
            ("SKILL.md", Text::Fixed(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/skills/solidcraft-reporting/SKILL.md")))),
            (
                "reference/report-template.md",
                Text::Fixed(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/skills/solidcraft-reporting/reference/report-template.md"))),
            ),
        ],
    },
    Skill {
        name: "solidcraft-sheetmetal",
        files: &[
            ("SKILL.md", Text::Fixed(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/skills/solidcraft-sheetmetal/SKILL.md")))),
            ("reference.md", Text::Fixed(solidcraft_engine::doc::develop::SHEETMETAL_REFERENCE)),
        ],
    },
];

pub(crate) fn get(skill: &str, file: &str) -> Option<&'static str> {
    let entry = SKILLS.iter().find(|s| s.name == skill)?;
    entry.files.iter().find(|(name, _)| *name == file).map(|(_, text)| text.text())
}

pub(crate) fn skill_names() -> Vec<String> {
    SKILLS.iter().map(|s| s.name.to_owned()).collect()
}

pub(crate) fn skill_files(skill: &str) -> Vec<String> {
    SKILLS.iter().find(|s| s.name == skill).map(|s| s.files.iter().map(|(name, _)| (*name).to_owned()).collect()).unwrap_or_default()
}

pub(crate) fn all_skill_files() -> Vec<String> {
    let mut files: Vec<String> = SKILLS.iter().flat_map(|s| s.files.iter().map(|(name, _)| (*name).to_owned())).collect();
    files.sort();
    files.dedup();
    files
}

/// Every skill shipped in this build with the names of its files, in the order they are listed.
/// For a caller outside MCP, such as the CLI's `skill` command.
pub fn skills() -> Vec<(&'static str, Vec<&'static str>)> {
    SKILLS.iter().map(|s| (s.name, s.files.iter().map(|(name, _)| *name).collect())).collect()
}

/// One file of one skill, by exact name. An unknown skill or file is refused with the names
/// there are, worded as `skill_reference` words it.
pub fn skill_file(skill: &str, file: &str) -> Result<&'static str, String> {
    let skill = find(skill)?;
    file_of(skill, file)
}

fn find(name: &str) -> Result<&'static Skill, String> {
    SKILLS
        .iter()
        .find(|s| s.name == name)
        .ok_or_else(|| format!("Unknown skill. Available skills: {}", SKILLS.iter().map(|s| s.name).collect::<Vec<_>>().join(", ")))
}

fn file_of(skill: &'static Skill, file: &str) -> Result<&'static str, String> {
    skill.files.iter().find(|(name, _)| *name == file).map(|(_, text)| text.text()).ok_or_else(|| {
        format!("Unknown file for {}. Available files: {}", skill.name, skill.files.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", "))
    })
}

pub(crate) fn read(args: &Map<String, Value>) -> Result<Value, String> {
    let name = args.get("skill").and_then(Value::as_str).ok_or("`skill` is required and must be a string")?;
    let skill = find(name)?;
    let file = match args.get("file") {
        None | Some(Value::Null) => {
            if skill.files.iter().any(|(name, _)| *name == "reference.md") {
                "reference.md"
            } else {
                "SKILL.md"
            }
        }
        Some(Value::String(file)) => file.as_str(),
        Some(_) => return Err("`file` must be a string".into()),
    };
    file_of(skill, file).map(|text| Value::String(text.into()))
}
