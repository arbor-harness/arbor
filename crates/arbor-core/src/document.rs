//! Reading a Markdown file an agent wrote or pointed at, so an interface can show it formatted.
//!
//! Agents keep their plans, reports and notes in Markdown files. This hands one over as text;
//! drawing it is the interface's business. Only Markdown files are read, and only up to a size
//! a person would read, so this is no way to fetch whatever else is on the machine.

use std::path::{Component, Path, PathBuf};

use serde::Serialize;

/// The largest file handed over. A longer one is not something to read in a window.
const MAX_BYTES: u64 = 2 * 1024 * 1024;

/// The endings a Markdown file goes by.
const EXTENSIONS: [&str; 4] = ["md", "markdown", "mdx", "mdown"];

/// A Markdown file, as it is on disk now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Document {
    /// Where it is, in full, so that the links inside it can be followed from there.
    pub path: String,
    pub text: String,
}

/// Whether `path` names a Markdown file, going by its ending.
pub fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(extension))
        })
}

/// Read the Markdown file at `path`, which may be relative to `folder` or begin with `~`.
/// The error is a sentence for the person.
pub async fn read(folder: &str, path: &str) -> Result<Document, String> {
    let path = resolve(folder, path);
    let shown = path.display().to_string();
    if !is_markdown(&path) {
        return Err(format!("{shown} is not a Markdown file."));
    }
    let details = tokio::fs::metadata(&path)
        .await
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => format!("There is no file at {shown}."),
            _ => format!("{shown} could not be read: {error}."),
        })?;
    if !details.is_file() {
        return Err(format!("{shown} is not a file."));
    }
    if details.len() > MAX_BYTES {
        return Err(format!("{shown} is too large to show here."));
    }
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|error| format!("{shown} could not be read: {error}."))?;
    Ok(Document {
        path: shown,
        text: String::from_utf8_lossy(&bytes).into_owned(),
    })
}

/// The full path meant by `path`, with `.` and `..` worked out without touching the disk.
fn resolve(folder: &str, path: &str) -> PathBuf {
    let path = path.trim();
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let joined = match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => Path::new(folder).join(path),
    };
    let mut resolved = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            other => resolved.push(other),
        }
    }
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_a_markdown_file_relative_to_the_folder() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("docs")).unwrap();
        std::fs::write(folder.path().join("docs/plan.md"), "# Plan\n").unwrap();
        let base = folder.path().display().to_string();

        let document = read(&base, "docs/../docs/./plan.md").await.unwrap();
        assert_eq!(document.text, "# Plan\n");
        assert_eq!(
            document.path,
            folder.path().join("docs/plan.md").display().to_string()
        );

        // A full path is taken as it is, whatever the folder.
        let again = read("/nowhere", &document.path).await.unwrap();
        assert_eq!(again, document);
    }

    #[tokio::test]
    async fn refuses_what_is_not_markdown() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("secret.txt"), "hush").unwrap();
        std::fs::create_dir(folder.path().join("folder.md")).unwrap();
        let base = folder.path().display().to_string();

        assert!(
            read(&base, "secret.txt")
                .await
                .unwrap_err()
                .contains("not a Markdown file")
        );
        assert!(
            read(&base, "folder.md")
                .await
                .unwrap_err()
                .contains("not a file")
        );
        assert!(
            read(&base, "missing.md")
                .await
                .unwrap_err()
                .contains("no file")
        );
    }

    #[tokio::test]
    async fn refuses_a_file_too_large_to_read() {
        let folder = tempfile::tempdir().unwrap();
        let file = std::fs::File::create(folder.path().join("huge.md")).unwrap();
        file.set_len(MAX_BYTES + 1).unwrap();
        let base = folder.path().display().to_string();
        assert!(
            read(&base, "huge.md")
                .await
                .unwrap_err()
                .contains("too large")
        );
    }

    #[test]
    fn knows_markdown_by_its_ending() {
        assert!(is_markdown(Path::new("README.md")));
        assert!(is_markdown(Path::new("notes/Plan.MARKDOWN")));
        assert!(!is_markdown(Path::new("main.rs")));
        assert!(!is_markdown(Path::new("md")));
    }
}
