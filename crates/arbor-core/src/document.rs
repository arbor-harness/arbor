//! Reading a Markdown file an agent wrote or pointed at, so an interface can show it formatted.
//!
//! Agents keep their plans, reports and notes in Markdown files. This hands one over as text;
//! drawing it is the interface's business. Only Markdown files are read, and only up to a size
//! a person would read, so this is no way to fetch whatever else is on the machine.

use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::oauth::{STANDARD, base64};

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

/// The largest picture handed over, in bytes: what an agent is shown at most, too.
const MAX_PICTURE: u64 = crate::images::LARGEST as u64;

/// The picture at `path`, which an agent made and wrote of as a Markdown image, as a `data:`
/// address an interface can show. `path` may be relative to `folder` or begin with `~`. Only
/// a picture is read, going by what is in the file rather than what it is called, and it is
/// only ever drawn as an image, so nothing in a drawing is run. The error is a sentence for
/// the person.
pub async fn picture(folder: &str, path: &str) -> Result<String, String> {
    let path = resolve(folder, path);
    let shown = path.display().to_string();
    let unread = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::NotFound => format!("There is no file at {shown}."),
        _ => format!("{shown} could not be read: {error}."),
    };
    let details = tokio::fs::metadata(&path).await.map_err(unread)?;
    if !details.is_file() {
        return Err(format!("{shown} is not a file."));
    }
    if details.len() > MAX_PICTURE {
        return Err(format!("{shown} is too large to show here."));
    }
    let bytes = tokio::fs::read(&path).await.map_err(unread)?;
    let kind = match crate::images::kind_of(&bytes) {
        Some("png") => "image/png",
        Some("jpg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        _ if is_drawing(&path, &bytes) => "image/svg+xml",
        _ => return Err(format!("{shown} is not a picture.")),
    };
    Ok(format!("data:{kind};base64,{}", base64(&bytes, STANDARD)))
}

/// Whether the file is an SVG drawing: called one, and beginning as one does.
fn is_drawing(path: &Path, bytes: &[u8]) -> bool {
    let called = path
        .extension()
        .is_some_and(|ending| ending.eq_ignore_ascii_case("svg"));
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    let start = start.trim_start_matches('\u{feff}').trim_start();
    called
        && (start.starts_with("<svg")
            || (start.starts_with("<?xml") && start.contains("<svg"))
            || (start.starts_with("<!--") && start.contains("<svg")))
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

    #[tokio::test]
    async fn reads_a_picture_by_what_is_in_it() {
        let folder = tempfile::tempdir().unwrap();
        let png = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0];
        std::fs::write(folder.path().join("chart.png"), png).unwrap();
        std::fs::write(
            folder.path().join("logo.svg"),
            "<?xml version=\"1.0\"?>\n<svg/>",
        )
        .unwrap();
        // Called pictures, but not: a secret is not handed over for being named one.
        std::fs::write(folder.path().join("secret.png"), "hush").unwrap();
        std::fs::write(folder.path().join("secret.svg"), "hush <svg").unwrap();
        let base = folder.path().display().to_string();

        let chart = picture(&base, "./chart.png").await.unwrap();
        assert!(chart.starts_with("data:image/png;base64,iVBORw0KGgo"));
        let logo = picture(&base, "logo.svg").await.unwrap();
        assert!(logo.starts_with("data:image/svg+xml;base64,"));
        for not in ["secret.png", "secret.svg", "missing.png", "."] {
            assert!(picture(&base, not).await.is_err(), "{not}");
        }
    }
}
