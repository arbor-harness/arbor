//! A team design: the roles an architect agent can delegate to, read from a TOML file.
//!
//! ```toml
//! [architect]
//! model = "opus"
//!
//! [[agent]]
//! name = "explorer"
//! model = "haiku"
//! description = "Read-only research. Use it to find where things are and how they work."
//! instructions = "You investigate and report. You never change files."
//! ```

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, bail};
use arbor_core::Role;
use serde::Deserialize;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Team {
    /// Model for the architect; `None` leaves the choice to the command line or the CLI.
    pub architect_model: Option<String>,
    /// Extra instructions for the architect, on top of the ones about its team.
    pub architect_instructions: Option<String>,
    pub roles: Vec<Role>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    architect: Architect,
    #[serde(default, rename = "agent")]
    agents: Vec<Member>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Architect {
    model: Option<String>,
    instructions: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Member {
    name: String,
    description: String,
    model: Option<String>,
    instructions: Option<String>,
}

impl Team {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading team file {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("in team file {}", path.display()))
    }

    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let file: File = toml::from_str(text)?;
        let mut names = HashSet::new();
        let mut roles = Vec::new();
        for member in file.agents {
            let name = member.name;
            let valid = !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
            if !valid {
                bail!("agent name {name:?} may only contain letters, digits, '-' and '_'");
            }
            if !names.insert(name.clone()) {
                bail!("two agents are named {name:?}");
            }
            if member.description.trim().is_empty() {
                bail!(
                    "agent {name:?} needs a description: the architect decides by it when to delegate"
                );
            }
            roles.push(Role {
                instructions: member.instructions.unwrap_or_else(|| {
                    format!("You are the team's {name}. {}", member.description)
                }),
                description: member.description,
                model: member.model,
                effort: None,
                runs_on: None,
                name,
            });
        }
        Ok(Self {
            architect_model: file.architect.model,
            architect_instructions: file.architect.instructions,
            roles,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_team_file_becomes_roles() {
        let team = Team::parse(
            r#"
            [architect]
            model = "opus"
            instructions = "Prefer small changes."

            [[agent]]
            name = "explorer"
            model = "haiku"
            description = "Read-only research."
            instructions = "You never change files."

            [[agent]]
            name = "builder"
            description = "Makes the change."
            "#,
        )
        .unwrap();
        assert_eq!(team.architect_model.as_deref(), Some("opus"));
        assert_eq!(
            team.roles,
            [
                Role {
                    name: "explorer".into(),
                    description: "Read-only research.".into(),
                    instructions: "You never change files.".into(),
                    model: Some("haiku".into()),
                    effort: None,
                    runs_on: None,
                },
                // No instructions given: the role's description stands in.
                Role {
                    name: "builder".into(),
                    description: "Makes the change.".into(),
                    instructions: "You are the team's builder. Makes the change.".into(),
                    model: None,
                    effort: None,
                    runs_on: None,
                },
            ]
        );

        assert_eq!(
            team.architect_instructions.as_deref(),
            Some("Prefer small changes.")
        );
    }

    #[test]
    fn mistakes_in_a_team_file_are_named() {
        let error = |text: &str| format!("{:#}", Team::parse(text).unwrap_err());

        let duplicate = "[[agent]]\nname = \"a\"\ndescription = \"x\"\n".repeat(2);
        assert!(error(&duplicate).contains("two agents are named \"a\""));

        let bad_name = "[[agent]]\nname = \"code reviewer\"\ndescription = \"x\"\n";
        assert!(error(bad_name).contains("may only contain"));

        let no_description = "[[agent]]\nname = \"a\"\ndescription = \" \"\n";
        assert!(error(no_description).contains("needs a description"));

        // A typo in a key must not be silently ignored.
        let typo = "[[agent]]\nname = \"a\"\ndescription = \"x\"\nmodle = \"haiku\"\n";
        assert!(error(typo).contains("modle"));
    }

    #[test]
    fn an_empty_file_is_a_team_of_one() {
        let team = Team::parse("").unwrap();
        assert_eq!(team, Team::default());
    }
}
