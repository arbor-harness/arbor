//! What has changed in a feature's folder, read from git, so an interface can show it the way
//! a pull request is reviewed: file by file, the lines taken out and the lines put in.
//!
//! Three things can be asked for: what is not committed yet, everything since a commit (the
//! one a feature started from), and what one commit changed. Git works the differences out;
//! this reads its patch into files and hunks, and adds the files git is not tracking yet,
//! which a patch leaves out. Drawing them is the interface's business.

use std::path::Path;
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

/// The most patch read from git. Past this the rest is left out, and said to be.
const MAX_PATCH_BYTES: u64 = 8 * 1024 * 1024;
/// The most files handed over.
const MAX_FILES: usize = 400;
/// The most lines of one file handed over. A longer change is not read line by line.
const MAX_FILE_LINES: usize = 3000;
/// The largest untracked file read to be shown.
const MAX_NEW_FILE_BYTES: u64 = 512 * 1024;
/// What git calls a tree with nothing in it: what to compare with before the first commit.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Which changes are wanted.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Scope {
    /// What differs from the last commit, with the files git is not tracking yet.
    Uncommitted,
    /// Everything since `commit`: what was committed after it, and what is not committed yet.
    Since { commit: String },
    /// What the one commit `id` changed.
    Commit { id: String },
}

/// The changes asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Changes {
    /// The top folder of the repository; every file's path is relative to it.
    pub root: String,
    /// The changed files, by path.
    pub files: Vec<FileChange>,
    /// There was more than is handed over: files were left out.
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Added,
    Deleted,
    Modified,
    Renamed,
}

/// One file's changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileChange {
    pub path: String,
    /// What it was called before, when it was renamed.
    pub old_path: Option<String>,
    pub status: Status,
    /// Not text, so there are no lines to show.
    pub binary: bool,
    /// Lines put in, and lines taken out.
    pub added: u32,
    pub removed: u32,
    pub hunks: Vec<Hunk>,
    /// It changed more than is handed over: lines were left out.
    pub truncated: bool,
}

/// A run of changed lines, with the unchanged ones around them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hunk {
    /// The number of its first line in the file as it was, and as it is now.
    pub old_start: u32,
    pub new_start: u32,
    /// What git says the lines are inside of, such as the function, when it can tell.
    pub section: String,
    /// Each line led by what became of it: a space for unchanged, `+` for put in, `-` for
    /// taken out, and `\` for git's remark that the file does not end with a newline.
    pub lines: Vec<String>,
}

/// Read the changes in the repository `folder` is in. The error is a sentence for the person.
pub async fn read(folder: &str, scope: &Scope) -> Result<Changes, String> {
    let folder = Path::new(folder);
    if !folder.is_dir() {
        return Err(format!("The folder {} does not exist.", folder.display()));
    }
    let root = git(folder, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(|_| {
            format!(
                "{} is not in a git repository, so there are no changes to show.",
                folder.display()
            )
        })?;
    let root_path = Path::new(&root);

    let (patch, cut, untracked) = match scope {
        Scope::Commit { id } => {
            let commit = commit(root_path, id)
                .await
                .ok_or_else(|| format!("There is no commit {id} in {root}."))?;
            let (patch, cut) = patch(
                root_path,
                &["show", "--format=", "--diff-merges=first-parent"],
                &commit,
            )
            .await?;
            (patch, cut, Vec::new())
        }
        Scope::Uncommitted | Scope::Since { .. } => {
            let base = match scope {
                Scope::Since { commit: id } => commit(root_path, id).await.ok_or_else(|| {
                    format!("The commit this feature started from, {id}, is no longer in {root}.")
                })?,
                // Before the first commit, everything there is has been put in.
                _ => commit(root_path, "HEAD")
                    .await
                    .unwrap_or_else(|| EMPTY_TREE.to_owned()),
            };
            let (patch, cut) = patch(root_path, &["diff"], &base).await?;
            (patch, cut, untracked(root_path).await)
        }
    };

    let mut files = parse(&patch);
    // A patch cut short ends in the middle of a file: that one is not whole.
    if cut && let Some(last) = files.last_mut() {
        last.truncated = true;
    }
    let mut truncated = cut;
    for path in untracked {
        if files.len() >= MAX_FILES {
            truncated = true;
            break;
        }
        files.extend(new_file(root_path, &path).await);
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    if files.len() > MAX_FILES {
        files.truncate(MAX_FILES);
        truncated = true;
    }
    Ok(Changes {
        root,
        files,
        truncated,
    })
}

/// The full id of the commit `id` names, if it is one. Only an id or `HEAD` is taken, so that
/// nothing handed in can be read by git as an option or a path.
async fn commit(root: &Path, id: &str) -> Option<String> {
    let named = id == "HEAD"
        || ((4..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit()));
    if !named {
        return None;
    }
    git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{id}^{{commit}}"),
        ],
    )
    .await
    .ok()
}

/// Git's patch for `what` (`diff`, or `show` with its options) against `commit`, and whether
/// it was cut short for being too long. However git is set up, it comes in the one form
/// [`parse`] reads.
async fn patch(root: &Path, what: &[&str], commit: &str) -> Result<(String, bool), String> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotePath=false"])
        .args(what)
        .args([
            "--patch",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            commit,
            "--",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("Git could not be run: {error}."))?;
    let mut bytes = Vec::new();
    if let Some(out) = child.stdout.take() {
        out.take(MAX_PATCH_BYTES + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|error| format!("Git's answer could not be read: {error}."))?;
    }
    let cut = bytes.len() as u64 > MAX_PATCH_BYTES;
    if cut {
        // It has more to say and nobody to say it to.
        let _ = child.start_kill();
        bytes.truncate(MAX_PATCH_BYTES as usize);
    }
    let status = child.wait().await.ok();
    if !cut && !status.is_some_and(|status| status.success()) {
        return Err(format!(
            "Git could not work out the changes in {}.",
            root.display()
        ));
    }
    Ok((String::from_utf8_lossy(&bytes).into_owned(), cut))
}

/// The files in the repository that git is not tracking and has not been told to ignore.
async fn untracked(root: &Path) -> Vec<String> {
    let listed = git(
        root,
        &["ls-files", "--others", "--exclude-standard", "-z", "--"],
    )
    .await
    .unwrap_or_default();
    listed
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A file git is not tracking, as one that was added. `None` for what is not a file, such as
/// a repository inside this one.
async fn new_file(root: &Path, path: &str) -> Option<FileChange> {
    let full = root.join(path);
    // A link is not followed: what it points at may be anywhere.
    let details = tokio::fs::symlink_metadata(&full).await.ok()?;
    let mut file = FileChange {
        path: path.to_owned(),
        old_path: None,
        status: Status::Added,
        binary: false,
        added: 0,
        removed: 0,
        hunks: Vec::new(),
        truncated: false,
    };
    if details.is_dir() {
        return None;
    }
    if !details.is_file() {
        return Some(file);
    }
    if details.len() > MAX_NEW_FILE_BYTES {
        file.truncated = true;
        return Some(file);
    }
    let bytes = tokio::fs::read(&full).await.ok()?;
    if bytes.contains(&0) {
        file.binary = true;
        return Some(file);
    }
    let text = String::from_utf8_lossy(&bytes);
    if text.is_empty() {
        return Some(file);
    }
    let mut lines: Vec<String> = text
        .strip_suffix('\n')
        .unwrap_or(&text)
        .split('\n')
        .map(|line| format!("+{line}"))
        .collect();
    file.added = lines.len() as u32;
    if lines.len() > MAX_FILE_LINES {
        lines.truncate(MAX_FILE_LINES);
        file.truncated = true;
    } else if !text.ends_with('\n') {
        lines.push("\\ No newline at end of file".to_owned());
    }
    file.hunks.push(Hunk {
        old_start: 0,
        new_start: 1,
        section: String::new(),
        lines,
    });
    Some(file)
}

/// Read git's patch into the files it changes.
pub fn parse(patch: &str) -> Vec<FileChange> {
    let mut files: Vec<FileChange> = Vec::new();
    // How many lines of the hunk being read are still to come, of the file as it was and as
    // it is. Only these say where a hunk ends: a line taken out may itself begin `-- a/`.
    let (mut old_left, mut new_left) = (0u32, 0u32);
    // How many of the file's lines are kept so far.
    let mut kept = 0usize;

    for line in patch.split('\n') {
        if old_left > 0 || new_left > 0 {
            let Some(file) = files.last_mut() else {
                continue;
            };
            match line.bytes().next() {
                Some(b'+') => {
                    new_left = new_left.saturating_sub(1);
                    file.added += 1;
                }
                Some(b'-') => {
                    old_left = old_left.saturating_sub(1);
                    file.removed += 1;
                }
                Some(b'\\') => {}
                // An unchanged line; one that was empty may have lost its leading space.
                _ => {
                    old_left = old_left.saturating_sub(1);
                    new_left = new_left.saturating_sub(1);
                }
            }
            keep(file, line, &mut kept);
            continue;
        }
        if let Some(named) = line.strip_prefix("diff --git ") {
            let (old, new) = header_paths(named);
            files.push(FileChange {
                path: new,
                old_path: Some(old),
                status: Status::Modified,
                binary: false,
                added: 0,
                removed: 0,
                hunks: Vec::new(),
                truncated: false,
            });
            kept = 0;
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if line.starts_with("\\ ") {
            // Said of the last line of a hunk, after its lines have all been counted.
            keep(file, line, &mut kept);
        } else if let Some(hunk) = line.strip_prefix("@@ ") {
            if let Some((old_start, old_count, new_start, new_count, section)) = hunk_header(hunk) {
                (old_left, new_left) = (old_count, new_count);
                file.hunks.push(Hunk {
                    old_start,
                    new_start,
                    section: section.to_owned(),
                    lines: Vec::new(),
                });
            }
        } else if line.starts_with("new file mode ") {
            file.status = Status::Added;
        } else if line.starts_with("deleted file mode ") {
            file.status = Status::Deleted;
        } else if let Some(from) = line.strip_prefix("rename from ") {
            file.status = Status::Renamed;
            file.old_path = Some(unquote(from));
        } else if let Some(to) = line.strip_prefix("rename to ") {
            file.path = unquote(to);
        } else if let Some(old) = line.strip_prefix("--- ") {
            if let Some(old) = side(old, "a/") {
                file.old_path = Some(old);
            }
        } else if let Some(new) = line.strip_prefix("+++ ") {
            if let Some(new) = side(new, "b/") {
                file.path = new;
            }
        } else if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
            file.binary = true;
        }
    }

    for file in &mut files {
        match file.status {
            // What was deleted is known by the name it had.
            Status::Deleted => {
                if let Some(old) = file.old_path.take() {
                    file.path = old;
                }
            }
            Status::Renamed => {}
            Status::Added | Status::Modified => file.old_path = None,
        }
    }
    files
}

/// Add `line` to the hunk being read, unless the file already has all the lines it may.
fn keep(file: &mut FileChange, line: &str, kept: &mut usize) {
    if *kept >= MAX_FILE_LINES {
        file.truncated = true;
        return;
    }
    if let Some(hunk) = file.hunks.last_mut() {
        hunk.lines.push(line.to_owned());
        *kept += 1;
    }
}

/// The numbers in `-12,7 +12,9 @@ fn main()`, and what follows them. A count left out is one.
fn hunk_header(header: &str) -> Option<(u32, u32, u32, u32, &str)> {
    let (ranges, section) = header.split_once(" @@")?;
    let (old, new) = ranges.split_once(' ')?;
    let range = |text: &str| -> Option<(u32, u32)> {
        match text.split_once(',') {
            Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
            None => Some((text.parse().ok()?, 1)),
        }
    };
    let (old_start, old_count) = range(old.strip_prefix('-')?)?;
    let (new_start, new_count) = range(new.strip_prefix('+')?)?;
    Some((old_start, old_count, new_start, new_count, section.trim()))
}

/// The file named after `--- ` or `+++ `, without the `a/` or `b/` git leads it with. `None`
/// for `/dev/null`, which stands for no file.
fn side(named: &str, prefix: &str) -> Option<String> {
    // Git ends a name that has a space in it with a tab.
    let named = unquote(named.strip_suffix('\t').unwrap_or(named));
    named.strip_prefix(prefix).map(str::to_owned)
}

/// The two files named in `a/old b/new`, the rest of a `diff --git` line. Other lines name
/// them more plainly and are preferred; this is all there is for a file with no lines to
/// show, where the two names are the same.
fn header_paths(named: &str) -> (String, String) {
    // A name with something unusual in it is in quotes, and the other may be too.
    if let Some((old, new)) = split_quoted(named) {
        let strip = |quoted: &str, prefix: &str| {
            let plain = unquote(quoted);
            plain.strip_prefix(prefix).unwrap_or(&plain).to_owned()
        };
        return (strip(old, "a/"), strip(new, "b/"));
    }
    // `a/NAME b/NAME`: the same name twice, which may itself have spaces in it.
    let half = named.len().saturating_sub(1) / 2;
    if named.is_char_boundary(half) {
        let (old, new) = (&named[..half], &named[(half + 1).min(named.len())..]);
        if let (Some(old), Some(new)) = (old.strip_prefix("a/"), new.strip_prefix("b/"))
            && old == new
        {
            return (old.to_owned(), new.to_owned());
        }
    }
    match named.split_once(" b/") {
        Some((old, new)) => (
            old.strip_prefix("a/").unwrap_or(old).to_owned(),
            new.to_owned(),
        ),
        None => (named.to_owned(), named.to_owned()),
    }
}

/// The two names of a `diff --git` line of which at least one is in quotes.
fn split_quoted(named: &str) -> Option<(&str, &str)> {
    if !named.starts_with('"') {
        let at = named.ends_with('"').then(|| named.find(" \""))??;
        return Some((&named[..at], &named[at + 1..]));
    }
    let mut escaped = false;
    for (at, c) in named.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return Some((&named[..=at], named[at + 1..].trim_start())),
            _ => {}
        }
    }
    None
}

/// A name as git wrote it: as it is, or in quotes with its unusual characters escaped.
fn unquote(name: &str) -> String {
    let Some(inner) = name
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    else {
        return name.to_owned();
    };
    let mut bytes = Vec::with_capacity(inner.len());
    let mut rest = inner.bytes().peekable();
    while let Some(byte) = rest.next() {
        if byte != b'\\' {
            bytes.push(byte);
            continue;
        }
        match rest.next() {
            Some(b'n') => bytes.push(b'\n'),
            Some(b't') => bytes.push(b'\t'),
            Some(b'r') => bytes.push(b'\r'),
            Some(b'a') => bytes.push(7),
            Some(b'b') => bytes.push(8),
            Some(b'f') => bytes.push(12),
            Some(b'v') => bytes.push(11),
            Some(first @ b'0'..=b'7') => {
                // Up to three digits, counting in eights.
                let mut value = u32::from(first - b'0');
                for _ in 0..2 {
                    match rest.peek() {
                        Some(&digit @ b'0'..=b'7') => {
                            value = value * 8 + u32::from(digit - b'0');
                            rest.next();
                        }
                        _ => break,
                    }
                }
                bytes.push(value as u8);
            }
            Some(other) => bytes.push(other),
            None => bytes.push(b'\\'),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Run git in `cwd` and return what it printed, or fail if it did not succeed.
async fn git(cwd: &Path, args: &[&str]) -> Result<String, ()> {
    let output = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|_| ())?;
    if !output.status.success() {
        return Err(());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// The commit a folder's repository is at, if it is in one that has a commit.
pub async fn head(folder: &Path) -> Option<String> {
    git(folder, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
        .await
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_changed_file_into_hunks() {
        let patch = "\
diff --git a/src/main.rs b/src/main.rs
index 1111111..2222222 100644
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,4 +1,5 @@ fn main() {
 fn main() {
-    old();
+    new();
+    more();
 }

@@ -20 +21 @@
-last
+final
\\ No newline at end of file
";
        let files = parse(patch);
        assert_eq!(files.len(), 1);
        let file = &files[0];
        assert_eq!(file.path, "src/main.rs");
        assert_eq!(file.old_path, None);
        assert_eq!(file.status, Status::Modified);
        assert_eq!((file.added, file.removed), (3, 2));
        assert_eq!(file.hunks.len(), 2);
        assert_eq!(file.hunks[0].section, "fn main() {");
        assert_eq!((file.hunks[0].old_start, file.hunks[0].new_start), (1, 1));
        assert_eq!(
            file.hunks[0].lines,
            ["fn main() {", "-    old();", "+    new();", "+    more();", " }", ""]
                .map(|line| if line == "fn main() {" { " fn main() {" } else { line })
        );
        assert_eq!((file.hunks[1].old_start, file.hunks[1].new_start), (20, 21));
        assert_eq!(
            file.hunks[1].lines,
            ["-last", "+final", "\\ No newline at end of file"]
        );
    }

    #[test]
    fn tells_added_deleted_renamed_and_binary_files_apart() {
        let patch = "\
diff --git a/new.txt b/new.txt
new file mode 100644
index 0000000..3333333
--- /dev/null
+++ b/new.txt
@@ -0,0 +1 @@
+hello
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
index 3333333..0000000
--- a/gone.txt
+++ /dev/null
@@ -1 +0,0 @@
-bye
diff --git a/old name.txt b/new name.txt
similarity index 90%
rename from old name.txt
rename to new name.txt
index 4444444..5555555 100644
--- a/old name.txt\t
+++ b/new name.txt\t
@@ -1 +1 @@
-one
+two
diff --git a/logo.png b/logo.png
index 6666666..7777777 100644
Binary files a/logo.png and b/logo.png differ
diff --git a/run me.sh b/run me.sh
old mode 100644
new mode 100755
";
        let files = parse(patch);
        let seen: Vec<_> = files
            .iter()
            .map(|file| (file.path.as_str(), file.old_path.as_deref(), file.status, file.binary))
            .collect();
        assert_eq!(
            seen,
            [
                ("new.txt", None, Status::Added, false),
                ("gone.txt", None, Status::Deleted, false),
                ("new name.txt", Some("old name.txt"), Status::Renamed, false),
                ("logo.png", None, Status::Modified, true),
                ("run me.sh", None, Status::Modified, false),
            ]
        );
        assert_eq!((files[0].added, files[1].removed), (1, 1));
    }

    #[test]
    fn a_line_that_looks_like_a_header_stays_a_line() {
        // Taking out the line `-- a/x` and putting in `++ b/y` reads like a file's header.
        let patch = "\
diff --git a/notes b/notes
index 1111111..2222222 100644
--- a/notes
+++ b/notes
@@ -1,2 +1,2 @@
--- a/x
+++ b/y
 kept
diff --git a/other b/other
index 1111111..2222222 100644
--- a/other
+++ b/other
@@ -1 +1 @@
-a
+b
";
        let files = parse(patch);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "notes");
        assert_eq!(files[0].hunks[0].lines, ["--- a/x", "+++ b/y", " kept"]);
        assert_eq!(files[1].path, "other");
    }

    #[test]
    fn reads_names_git_put_in_quotes() {
        assert_eq!(unquote("\"tab\\there\""), "tab\there");
        assert_eq!(unquote("\"caf\\303\\251\""), "café");
        assert_eq!(unquote("plain name"), "plain name");
        assert_eq!(
            header_paths("\"a/say \\\"hi\\\"\" \"b/say \\\"hi\\\"\""),
            ("say \"hi\"".to_owned(), "say \"hi\"".to_owned())
        );
        assert_eq!(
            header_paths("a/with space b/with space"),
            ("with space".to_owned(), "with space".to_owned())
        );
    }

    #[test]
    fn leaves_out_the_lines_of_a_very_long_change() {
        let mut patch = format!(
            "diff --git a/big b/big\n--- a/big\n+++ b/big\n@@ -0,0 +1,{} @@\n",
            MAX_FILE_LINES + 10
        );
        for n in 0..MAX_FILE_LINES + 10 {
            patch.push_str(&format!("+line {n}\n"));
        }
        let files = parse(&patch);
        assert!(files[0].truncated);
        assert_eq!(files[0].added as usize, MAX_FILE_LINES + 10);
        assert_eq!(files[0].hunks[0].lines.len(), MAX_FILE_LINES);
    }

    fn run(folder: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    #[tokio::test]
    async fn reads_what_changed_in_a_repository() {
        let folder = tempfile::tempdir().unwrap();
        let at = folder.path();
        run(at, &["init", "--quiet"]);
        std::fs::write(at.join("kept.txt"), "one\ntwo\n").unwrap();
        std::fs::write(at.join("gone.txt"), "bye\n").unwrap();
        run(at, &["add", "."]);
        run(at, &["commit", "--quiet", "-m", "first"]);
        let first = head(at).await.unwrap();

        std::fs::write(at.join("kept.txt"), "one\n2\n").unwrap();
        run(at, &["commit", "--quiet", "-am", "second"]);
        let second = head(at).await.unwrap();

        std::fs::remove_file(at.join("gone.txt")).unwrap();
        std::fs::create_dir(at.join("sub")).unwrap();
        std::fs::write(at.join("sub/new file.txt"), "fresh\nlines").unwrap();
        std::fs::write(at.join("blob.bin"), [1u8, 0, 2]).unwrap();
        let base = at.join("sub").display().to_string();

        // Not committed: the deletion, and the two files git is not tracking. Asked from a
        // folder inside the repository, it is still the whole repository's changes.
        let changes = read(&base, &Scope::Uncommitted).await.unwrap();
        let seen: Vec<_> = changes
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.status, file.binary))
            .collect();
        assert_eq!(
            seen,
            [
                ("blob.bin", Status::Added, true),
                ("gone.txt", Status::Deleted, false),
                ("sub/new file.txt", Status::Added, false),
            ]
        );
        assert_eq!(
            changes.files[2].hunks[0].lines,
            ["+fresh", "+lines", "\\ No newline at end of file"]
        );
        assert!(!changes.truncated);
        assert_eq!(
            std::fs::canonicalize(&changes.root).unwrap(),
            std::fs::canonicalize(at).unwrap()
        );

        // Since the first commit: the second commit's change as well.
        let since = read(&base, &Scope::Since { commit: first }).await.unwrap();
        let paths: Vec<_> = since.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(
            paths,
            ["blob.bin", "gone.txt", "kept.txt", "sub/new file.txt"]
        );
        assert_eq!((since.files[2].added, since.files[2].removed), (1, 1));

        // One commit: only what it changed.
        let one = read(&base, &Scope::Commit { id: second }).await.unwrap();
        assert_eq!(one.files.len(), 1);
        assert_eq!(one.files[0].path, "kept.txt");
        assert_eq!(one.files[0].hunks[0].lines, [" one", "-two", "+2"]);
    }

    #[tokio::test]
    async fn says_why_there_is_nothing_to_show() {
        let folder = tempfile::tempdir().unwrap();
        let base = folder.path().display().to_string();
        // Kept from finding a repository above the temporary folder.
        let not_a_repository = read(&base, &Scope::Uncommitted).await;
        if let Err(why) = &not_a_repository {
            assert!(why.contains("not in a git repository"), "{why}");
        }
        assert!(
            read("/no/such/folder", &Scope::Uncommitted)
                .await
                .unwrap_err()
                .contains("does not exist")
        );

        run(folder.path(), &["init", "--quiet"]);
        // Before the first commit, what is there has all been added.
        std::fs::write(folder.path().join("a.txt"), "a\n").unwrap();
        let changes = read(&base, &Scope::Uncommitted).await.unwrap();
        assert_eq!(changes.files.len(), 1);
        assert_eq!(changes.files[0].status, Status::Added);

        // Only a commit's id is taken for a commit.
        for id in ["--output=/tmp/x", "HEAD~1", "main", "abcdef0"] {
            let scope = Scope::Commit { id: id.to_owned() };
            assert!(read(&base, &scope).await.unwrap_err().contains("no commit"));
        }
    }
}
