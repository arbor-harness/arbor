//! What has changed in a feature's folder, read from git, so an interface can show it the way
//! a pull request is reviewed: file by file, the lines taken out and the lines put in.
//!
//! Three things can be asked for: what is not committed yet, everything a session has done
//! since the commit it started from, and what one commit changed. Git works the differences
//! out; this reads its patch into files and hunks, and adds the files git is not tracking yet,
//! which a patch leaves out. Drawing them is the interface's business.
//!
//! What a session has done is not everything that differs from where it started. A folder
//! gains other people's commits along the way, each time it is rebased onto the main branch,
//! merged with it or pulled, and none of that is the session's work. So the session's own
//! commits are told from the rest by git's record of what was done in the folder (see
//! [`made_here`]), and only they are counted, with what is not committed yet.

use std::collections::HashSet;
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
/// The most commits looked through for the ones a session made.
const MAX_COMMITS: usize = 2000;
/// The most of git's record of what was done in a folder that is read.
const MAX_RECORD: usize = 20000;
/// What git calls a tree with nothing in it: what to compare with before the first commit.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Which changes are wanted.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Scope {
    /// What differs from the last commit, with the files git is not tracking yet.
    Uncommitted,
    /// Everything done in this folder since it was at `commit`: the commits made here after
    /// it, and what is not committed yet. What came in from elsewhere since is left out.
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
    /// For [`Scope::Since`], the commits made in the folder since then, newest first.
    pub commits: Vec<Made>,
}

/// A commit made in the folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Made {
    pub id: String,
    /// The first line of what it says it does.
    pub subject: String,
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

    let mut commits = Vec::new();
    // Not all of a session's work could be told from the rest.
    let mut partial = false;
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
        Scope::Since { commit: id } => {
            let start = commit(root_path, id).await.ok_or_else(|| {
                format!("The commit this feature started from, {id}, is no longer in {root}.")
            })?;
            let session = session(root_path, &start).await;
            commits = session.commits;
            partial = session.partial;
            let (patch, cut) = patch(root_path, &["diff"], &session.before).await?;
            (patch, cut, untracked(root_path).await)
        }
        Scope::Uncommitted => {
            // Before the first commit, everything there is has been put in.
            let base = commit(root_path, "HEAD")
                .await
                .unwrap_or_else(|| EMPTY_TREE.to_owned());
            let (patch, cut) = patch(root_path, &["diff"], &base).await?;
            (patch, cut, untracked(root_path).await)
        }
    };

    let mut files = parse(&patch);
    // A patch cut short ends in the middle of a file: that one is not whole.
    if cut && let Some(last) = files.last_mut() {
        last.truncated = true;
    }
    let mut truncated = cut || partial;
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
        commits,
    })
}

/// What a session has done in a folder, as far as its commits go.
struct Session {
    /// What to compare the folder with: the folder as it would be had the session done
    /// nothing, which is where it is now with the session's own commits taken back out.
    before: String,
    /// The commits the session made, newest first.
    commits: Vec<Made>,
    /// Some of its commits could not be taken back out, so their changes are not counted.
    partial: bool,
}

/// One commit on the way back from where the folder is to where the session started.
struct Step {
    id: String,
    tree: String,
    /// What it was made on top of: its first parent, or nothing for the very first commit.
    parent: String,
    subject: String,
    /// The session made it, rather than its having come in from elsewhere.
    own: bool,
}

/// Tell the commits made in the repository at `root` since it was at `start` from the ones
/// that came in from elsewhere, and work out what the folder would hold without the former.
///
/// The commits between `start` and now are walked from the newest back. Where the session's
/// are the last ones, as they are until other work is brought in and again once the session's
/// are rebased onto it, taking them out is stepping back to the commit before them. Where
/// someone else's commit sits on top of one of the session's, the session's is undone
/// underneath it, the way `git revert` would, without touching the folder.
async fn session(root: &Path, start: &str) -> Session {
    let steps = steps(root, start).await;
    let commits = steps
        .iter()
        .filter(|step| step.own)
        .map(|step| Made {
            id: step.id.clone(),
            subject: step.subject.clone(),
        })
        .collect();
    let mut before = "HEAD".to_owned();
    // The tree `before` is known to hold, while that is some commit's.
    let mut holds = steps.first().map(|step| step.tree.clone());
    let mut partial = false;
    let mut at = 0;
    while at < steps.len() {
        let step = &steps[at];
        if !step.own {
            // It stays: whatever is taken out from here on is taken out from under it.
            if holds.take().is_some() {
                before = step.id.clone();
            }
            at += 1;
            continue;
        }
        if holds.as_deref() == Some(step.tree.as_str()) {
            // Nothing of anyone else's is on top of it: without it, there is its parent.
            before = step.parent.clone();
            holds = steps.get(at + 1).map(|next| next.tree.clone());
            at += 1;
            continue;
        }
        // The session's commits from here back to the next that is not, undone as one.
        let last = (at..steps.len())
            .take_while(|&n| steps[n].own)
            .last()
            .unwrap_or(at);
        match undo(root, &before, &step.id, &steps[last].parent).await {
            Some(tree) => before = tree,
            None => {
                partial = true;
                break;
            }
        }
        at = last + 1;
    }
    Session {
        before,
        commits,
        partial,
    }
}

/// The commits from where the repository is back to `start`, newest first, following what
/// each was made on top of. A merge is followed down the side it was merged into.
async fn steps(root: &Path, start: &str) -> Vec<Step> {
    let made = made(root).await;
    let listed = git(
        root,
        &[
            "log",
            "--first-parent",
            &format!("--max-count={MAX_COMMITS}"),
            "--format=%H%x09%T%x09%P%x09%s",
            &format!("{start}..HEAD"),
            "--",
        ],
    )
    .await
    .unwrap_or_default();
    listed
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\t');
            let (id, tree, parents) = (parts.next()?, parts.next()?, parts.next()?);
            let subject = parts.next().unwrap_or_default();
            let mut parents = parents.split(' ').filter(|parent| !parent.is_empty());
            let parent = parents.next().unwrap_or(EMPTY_TREE);
            // What a merge changed is what it brought in, which is someone else's work.
            let merge = parents.next().is_some();
            Some(Step {
                id: id.to_owned(),
                tree: tree.to_owned(),
                parent: parent.to_owned(),
                subject: subject.to_owned(),
                own: !merge && made.contains(id),
            })
        })
        .collect()
}

/// The commits that were made in the folder at `root`, by git's record of what was done
/// there. Each folder a repository is checked out in has its own record.
async fn made(root: &Path) -> HashSet<String> {
    let record = git(
        root,
        &[
            "reflog",
            "show",
            &format!("--max-count={MAX_RECORD}"),
            "--format=%H%x09%gs",
            "HEAD",
            "--",
        ],
    )
    .await
    .unwrap_or_default();
    record
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(_, did)| made_here(did))
        .map(|(id, _)| id.to_owned())
        .collect()
}

/// Whether what git recorded was done, such as `commit: Fix the door` or `rebase (pick): Fix
/// the door`, made a commit there and then. Committing does, and so does everything that
/// writes a commit again: amending one, picking one from elsewhere, and each commit moved by
/// a rebase. Moving to commits that already exist does not: checking out, resetting, merging,
/// pulling, and the start and finish of a rebase. Those are how other people's work arrives.
fn made_here(did: &str) -> bool {
    let (what, said) = did.split_once(": ").unwrap_or((did, ""));
    if what.starts_with("commit") || ["cherry-pick", "revert", "am"].contains(&what) {
        return true;
    }
    // A rebase is recorded under whatever began it, `pull --rebase origin main` for one.
    if let Some((_, step)) = what.rsplit_once(" (") {
        return matches!(
            step.trim_end_matches(')'),
            "pick" | "reword" | "edit" | "squash" | "fixup" | "continue" | "amend"
        );
    }
    // How a rebase that applies patches records each commit, between `checkout` and the rest.
    what == "rebase" && !said.starts_with("checkout ") && !said.starts_with("fast-forward")
}

/// `onto` with the changes from `from` to `to` made to it too, which undoes commits when
/// `to` is the older. Where the lines to undo were changed again since, they are left as
/// they are. `None` if git could not, as one before 2.40 cannot.
///
/// Git merges commits, not trees, so the answer is a commit: one that is on no branch and
/// says nothing, there only to hold the tree.
async fn undo(root: &Path, onto: &str, from: &str, to: &str) -> Option<String> {
    let nothing;
    let to = if to == EMPTY_TREE {
        nothing = holding(root, EMPTY_TREE).await?;
        &nothing
    } else {
        to
    };
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["merge-tree", "--write-tree", "--no-messages", "-X", "ours"])
        .arg(format!("--merge-base={from}"))
        .args([onto, to])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    // One says the two did not go together cleanly, and the tree is written all the same.
    if !matches!(output.status.code(), Some(0 | 1)) {
        return None;
    }
    let printed = String::from_utf8_lossy(&output.stdout);
    let tree = printed.lines().next()?.trim();
    if tree.len() < 40 || !tree.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    holding(root, tree).await
}

/// A commit holding `tree` and nothing else. The same tree always gets the same commit, so
/// asking again adds nothing to the repository.
async fn holding(root: &Path, tree: &str) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "commit-tree",
            "--no-gpg-sign",
            "-m",
            "Held by Arbor to compare with",
            tree,
        ])
        .envs([
            ("GIT_AUTHOR_NAME", "Arbor"),
            ("GIT_AUTHOR_EMAIL", "arbor@localhost"),
            ("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z"),
            ("GIT_COMMITTER_NAME", "Arbor"),
            ("GIT_COMMITTER_EMAIL", "arbor@localhost"),
            ("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z"),
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && !id.is_empty()).then_some(id)
}

/// The full id of the commit `id` names, if it is one. Only an id or `HEAD` is taken, so that
/// nothing handed in can be read by git as an option or a path.
async fn commit(root: &Path, id: &str) -> Option<String> {
    let named =
        id == "HEAD" || ((4..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit()));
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
    git(
        folder,
        &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
    )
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
            [
                "fn main() {",
                "-    old();",
                "+    new();",
                "+    more();",
                " }",
                ""
            ]
            .map(|line| if line == "fn main() {" {
                " fn main() {"
            } else {
                line
            })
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
            .map(|file| {
                (
                    file.path.as_str(),
                    file.old_path.as_deref(),
                    file.status,
                    file.binary,
                )
            })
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

    #[test]
    fn tells_making_a_commit_from_moving_to_one() {
        for did in [
            "commit: Fix the door",
            "commit (amend): Fix the door",
            "commit (initial): Start",
            "cherry-pick: Fix the door",
            "revert: Revert \"Fix the door\"",
            "rebase (pick): Fix the door",
            "rebase (continue): Fix the door",
            "rebase -i (squash): Fix the door",
            "pull --rebase origin main (pick): Fix the door",
            "rebase: Fix the door",
        ] {
            assert!(made_here(did), "{did}");
        }
        for did in [
            "checkout: moving from main to work",
            "reset: moving to HEAD",
            "merge origin/main: Fast-forward",
            "merge origin/main: Merge made by the 'ort' strategy.",
            "pull: Fast-forward",
            "rebase (start): checkout origin/main",
            "rebase (finish): returning to refs/heads/work",
            "pull --rebase origin main (start): checkout abc",
            "rebase: checkout origin/main",
            "clone: from somewhere",
        ] {
            assert!(!made_here(did), "{did}");
        }
    }

    /// The paths that changed, with the lines put in and taken out of each.
    fn counted(changes: &Changes) -> Vec<(&str, u32, u32)> {
        changes
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.added, file.removed))
            .collect()
    }

    fn subjects(changes: &Changes) -> Vec<&str> {
        changes
            .commits
            .iter()
            .map(|made| made.subject.as_str())
            .collect()
    }

    /// A project with a few lines in a shared file, and a copy of it for a session to work in.
    fn project_and_copy() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let project = folder.path().join("project");
        let copy = folder.path().join("copy");
        std::fs::create_dir(&project).unwrap();
        run(&project, &["init", "--quiet", "-b", "main"]);
        let shared: String = (1..=30).map(|n| format!("line {n}\n")).collect();
        std::fs::write(project.join("shared.txt"), shared).unwrap();
        run(&project, &["add", "."]);
        run(&project, &["commit", "--quiet", "-m", "first"]);
        run(
            &project,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                "work",
                copy.to_str().unwrap(),
            ],
        );
        (folder, project, copy)
    }

    /// Change one numbered line of the shared file.
    fn change_line(at: &Path, line: u32, to: &str) {
        let path = at.join("shared.txt");
        let text = std::fs::read_to_string(&path).unwrap();
        let from = format!("line {line}\n");
        assert!(text.contains(&from));
        std::fs::write(path, text.replace(&from, &format!("{to}\n"))).unwrap();
    }

    #[tokio::test]
    async fn a_session_is_shown_only_what_it_did_itself() {
        let (_folder, project, copy) = project_and_copy();
        let start = head(&copy).await.unwrap();
        let since = Scope::Since { commit: start };
        let here = copy.display().to_string();

        // The session commits a change of its own.
        change_line(&copy, 2, "mine, early");
        std::fs::write(copy.join("mine.txt"), "mine\n").unwrap();
        run(&copy, &["add", "."]);
        run(&copy, &["commit", "--quiet", "-m", "my first"]);

        // Meanwhile the project moves on: someone else's work, in the same file and elsewhere.
        change_line(&project, 28, "theirs");
        std::fs::write(project.join("theirs.txt"), "theirs\n").unwrap();
        run(&project, &["add", "."]);
        run(&project, &["commit", "--quiet", "-m", "their first"]);

        // The session takes that in under its own work, as it does before it ships.
        run(&copy, &["rebase", "--quiet", "main"]);
        let changes = read(&here, &since).await.unwrap();
        assert_eq!(
            counted(&changes),
            [("mine.txt", 1, 0), ("shared.txt", 1, 1)]
        );
        assert_eq!(subjects(&changes), ["my first"]);
        assert!(!changes.truncated);

        // Its work goes into the project, more of someone else's lands on top of it, and the
        // session carries on from there: its commits now have another's between them.
        run(&project, &["merge", "--quiet", "--ff-only", "work"]);
        change_line(&project, 15, "theirs again");
        run(&project, &["commit", "--quiet", "-am", "their second"]);
        run(&copy, &["merge", "--quiet", "--ff-only", "main"]);
        change_line(&copy, 8, "mine, late");
        run(&copy, &["commit", "--quiet", "-am", "my second"]);
        // And something it has not committed yet.
        std::fs::write(copy.join("draft.txt"), "draft\n").unwrap();

        let changes = read(&here, &since).await.unwrap();
        assert_eq!(
            counted(&changes),
            [
                ("draft.txt", 1, 0),
                ("mine.txt", 1, 0),
                ("shared.txt", 2, 2)
            ]
        );
        let shared = &changes.files[2];
        let put_in: Vec<_> = shared
            .hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .filter(|line| line.starts_with('+'))
            .collect();
        assert_eq!(put_in, ["+mine, early", "+mine, late"]);
        assert_eq!(subjects(&changes), ["my second", "my first"]);
        assert!(!changes.truncated);

        // Merging the project in, rather than rebasing onto it, brings in nothing of its own.
        change_line(&project, 22, "theirs, merged");
        run(&project, &["commit", "--quiet", "-am", "their third"]);
        run(&copy, &["merge", "--quiet", "--no-edit", "main"]);
        let changes = read(&here, &since).await.unwrap();
        assert_eq!(
            counted(&changes),
            [
                ("draft.txt", 1, 0),
                ("mine.txt", 1, 0),
                ("shared.txt", 2, 2)
            ]
        );
        assert_eq!(subjects(&changes), ["my second", "my first"]);
    }

    #[tokio::test]
    async fn a_session_that_only_took_in_others_work_changed_nothing() {
        let (_folder, project, copy) = project_and_copy();
        let start = head(&copy).await.unwrap();
        change_line(&project, 3, "theirs");
        run(&project, &["commit", "--quiet", "-am", "their first"]);
        run(&copy, &["merge", "--quiet", "--ff-only", "main"]);
        let since = Scope::Since { commit: start };
        let changes = read(&copy.display().to_string(), &since).await.unwrap();
        assert!(changes.files.is_empty() && changes.commits.is_empty());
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
