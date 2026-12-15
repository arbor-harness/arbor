//! A feature's own copy of its project: a git worktree on a branch of its own.
//!
//! Two features started in one folder edit the same files at once. So every feature is given
//! a worktree beside the project instead, on a new branch cut from where the project stood,
//! and all its agents work there. The application made the copy, so it
//! is the application's to take away again: when the feature is done or deleted, and only when
//! nothing in it would be lost by that.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// The copy a feature works in, once it has been made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnCopy {
    /// The top of the project's own checkout, which the copy was made from.
    pub repo: String,
    /// The top of the copy.
    pub root: String,
    /// Where in the copy the agents work: the same place below its top as the feature's folder
    /// is below the project's.
    pub place: String,
    /// The branch the copy is on, made for this feature.
    pub branch: String,
}

/// Where a copy's work is, that made it safe to take the copy away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Safe {
    /// In the project's own checkout.
    InProject,
    /// On the branch the project's checked-out branch follows, named here as git names it
    /// ("origin/main"): pushed, though the project's own checkout has not caught up with it.
    Pushed(String),
}

/// Why a copy was left where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    /// It holds changes that were never committed.
    Uncommitted,
    /// Its branch has commits that the project's checked-out branch, named here, does not,
    /// and neither does the branch that one follows.
    Unmerged(String),
    /// Git would not do it, and said this.
    Failed(String),
}

impl Kept {
    /// The reason, as the end of a sentence that begins "…was kept: ".
    pub fn why(&self) -> String {
        match self {
            Kept::Uncommitted => "it has changes that were never committed".to_owned(),
            Kept::Unmerged(into) => format!("its branch has work that is not in {into} yet"),
            Kept::Failed(said) => format!("git would not remove it ({said})"),
        }
    }
}

fn git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|error| format!("git could not be run: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        let said = String::from_utf8_lossy(&output.stderr);
        let said = said.trim();
        Err(if said.is_empty() {
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        } else {
            said.to_owned()
        })
    }
}

/// Whether `folder` is inside a git checkout.
pub fn possible(folder: &Path) -> bool {
    git(folder, &["rev-parse", "--show-toplevel"]).is_ok()
}

/// Whether `folder`'s checkout has changes that are not committed, which a copy made now would
/// be without.
pub fn uncommitted(folder: &Path) -> bool {
    git(folder, &["status", "--porcelain"]).is_ok_and(|said| !said.is_empty())
}

/// A title as part of a folder's or a branch's name: lower-case words joined by dashes.
fn slug(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
        if slug.len() >= 40 {
            break;
        }
    }
    slug.trim_end_matches('-').to_owned()
}

/// Make the copy for feature `id`, called `title`, whose folder is `folder`: a worktree beside
/// the project on a new branch from where the project stands. Where the branch is already
/// there, left by an earlier copy that was removed by hand, the copy is made on it.
pub fn make(folder: &Path, id: u64, title: &str) -> Result<OwnCopy, String> {
    let repo = PathBuf::from(git(folder, &["rev-parse", "--show-toplevel"])?);
    let below = git(folder, &["rev-parse", "--show-prefix"])?;
    let project = repo
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project".to_owned());
    let name = match slug(title) {
        slug if slug.is_empty() => id.to_string(),
        slug => format!("{id}-{slug}"),
    };
    let beside = repo.parent().unwrap_or(&repo);
    let root = beside.join(format!("{project}-arbor")).join(&name);
    let branch = format!("arbor/{name}");
    if root.exists() {
        return Err(format!(
            "{} is in the way of this feature's own copy.",
            root.display()
        ));
    }
    let at = root.to_string_lossy().into_owned();
    // A copy removed by hand leaves its entry behind; git then refuses the same path.
    let _ = git(&repo, &["worktree", "prune"]);
    let exists = git(
        &repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_ok();
    if exists {
        git(&repo, &["worktree", "add", &at, &branch])?;
    } else {
        git(&repo, &["worktree", "add", "-b", &branch, &at, "HEAD"])?;
    }
    let place = root.join(below.trim_end_matches('/'));
    Ok(OwnCopy {
        repo: repo.to_string_lossy().into_owned(),
        root: at,
        place: place.to_string_lossy().into_owned(),
        branch,
    })
}

/// The branch the project's own checkout is on, or "the project's checkout" where it is on
/// none.
fn checked_out(repo: &Path) -> String {
    git(repo, &["symbolic-ref", "--short", "-q", "HEAD"])
        .ok()
        .filter(|branch| !branch.is_empty())
        .unwrap_or_else(|| "the project's checkout".to_owned())
}

/// The branch the project's checked-out branch follows, as git names it ("origin/main"), and
/// the remote and the branch there that it is ("origin", "main").
fn followed(repo: &Path) -> Option<(String, String, String)> {
    let branch = git(repo, &["symbolic-ref", "--short", "-q", "HEAD"]).ok()?;
    let remote = git(
        repo,
        &["config", "--get", &format!("branch.{branch}.remote")],
    )
    .ok()?;
    let theirs = git(
        repo,
        &["config", "--get", &format!("branch.{branch}.merge")],
    )
    .ok()?;
    let theirs = theirs.strip_prefix("refs/heads/")?.to_owned();
    let name = git(repo, &["rev-parse", "--abbrev-ref", "HEAD@{upstream}"]).ok()?;
    (remote != ".").then_some((name, remote, theirs))
}

/// How long is waited for a remote to say where its branch stands.
const ASKING: Duration = Duration::from_secs(8);

/// Ask `remote` where its `branch` stands now. Given up on quietly where it does not answer:
/// what is already known of it is then all there is to go by.
fn ask(repo: &Path, remote: &str, branch: &str) {
    let asked = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["fetch", "--quiet", "--no-tags", remote, branch])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut asked) = asked else {
        return;
    };
    let since = Instant::now();
    while let Ok(None) = asked.try_wait() {
        if since.elapsed() > ASKING {
            let _ = asked.kill();
            let _ = asked.wait();
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Where the work in `copy` is besides the copy itself, or what would be lost by taking it
/// away. Work that was pushed is as safe as work that was merged here: an agent told to push
/// leaves the project's own checkout behind what it follows, and nothing is lost by that.
fn safe(copy: &OwnCopy) -> Result<Safe, Kept> {
    let repo = Path::new(&copy.repo);
    let root = Path::new(&copy.root);
    if root.is_dir() && uncommitted(root) {
        return Err(Kept::Uncommitted);
    }
    let branch = format!("refs/heads/{}", copy.branch);
    let within = |of: &str| git(repo, &["merge-base", "--is-ancestor", &branch, of]).is_ok();
    if git(repo, &["rev-parse", "--verify", "--quiet", &branch]).is_err() || within("HEAD") {
        return Ok(Safe::InProject);
    }
    if let Some((name, remote, theirs)) = followed(repo) {
        if within(&name) {
            return Ok(Safe::Pushed(name));
        }
        // Merged there by someone else, perhaps, since this checkout last looked.
        ask(repo, &remote, &theirs);
        if within(&name) {
            return Ok(Safe::Pushed(name));
        }
    }
    Err(Kept::Unmerged(checked_out(repo)))
}

/// Take `copy` away, folder and branch, if nothing would be lost by it: no changes left
/// uncommitted, and nothing on its branch that is neither in the project's checked-out branch
/// nor in the branch that one follows. Says where its work is.
pub fn remove(copy: &OwnCopy) -> Result<Safe, Kept> {
    let safe = safe(copy)?;
    discard(copy).map_err(Kept::Failed)?;
    Ok(safe)
}

/// Take `copy` away whatever is in it. Only ever at the person's own word.
pub fn discard(copy: &OwnCopy) -> Result<(), String> {
    let repo = Path::new(&copy.repo);
    if Path::new(&copy.root).exists() {
        git(repo, &["worktree", "remove", "--force", &copy.root])?;
    }
    let _ = git(repo, &["worktree", "prune"]);
    let branch = format!("refs/heads/{}", copy.branch);
    if git(repo, &["rev-parse", "--verify", "--quiet", &branch]).is_ok() {
        git(repo, &["branch", "-D", &copy.branch])?;
    }
    // The folder the copies of one project share, once the last of them is gone.
    if let Some(shared) = Path::new(&copy.root).parent() {
        let _ = std::fs::remove_dir(shared);
    }
    Ok(())
}

/// Bring what was committed in `copy` into the project's checked-out branch, by merging the
/// copy's branch there. Says which branch it went into. A merge that does not go through
/// cleanly is undone, and the project left as it was.
pub fn merge(copy: &OwnCopy) -> Result<String, String> {
    let repo = Path::new(&copy.repo);
    let root = Path::new(&copy.root);
    if root.is_dir() && uncommitted(root) {
        return Err(
            "The copy has changes that are not committed yet. Ask the architect to commit its \
             work, then merge."
                .to_owned(),
        );
    }
    let into = checked_out(repo);
    let branch = format!("refs/heads/{}", copy.branch);
    if git(repo, &["merge-base", "--is-ancestor", &branch, "HEAD"]).is_ok() {
        return Err(format!(
            "There is nothing on {} that {into} is without.",
            copy.branch
        ));
    }
    match git(repo, &["merge", "--no-edit", &copy.branch]) {
        Ok(_) => Ok(into),
        Err(said) => {
            let _ = git(repo, &["merge", "--abort"]);
            Err(format!(
                "{} could not be merged into {into}, which is left as it was: {said}",
                copy.branch
            ))
        }
    }
}

/// The files the work in `copy` changes, committed or not, as paths from the top of the
/// project: those that differ between the copy as it is and where its branch parted from the
/// project's checked-out branch, both paths of a file it moved, and the new files git does not
/// keep yet but does not ignore. Nothing where git cannot tell.
pub fn changed(copy: &OwnCopy) -> Vec<String> {
    let root = Path::new(&copy.root);
    let Ok(base) = git(Path::new(&copy.repo), &["merge-base", "HEAD", &copy.branch]) else {
        return Vec::new();
    };
    let differ = git(root, &["diff", "--name-only", "--no-renames", "-z", &base]);
    let added = git(root, &["ls-files", "--others", "--exclude-standard", "-z"]);
    let (Ok(differ), Ok(added)) = (differ, added) else {
        return Vec::new();
    };
    differ
        .split('\0')
        .chain(added.split('\0'))
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect()
}

/// What a feature's architect is told about working in `copy`.
pub fn brief(copy: &OwnCopy) -> String {
    format!(
        "You are working in this feature's own copy of the project: a git worktree at {} on the \
         branch {}, made for this feature so that other work in the project is not in your way \
         and you are not in its. Stay in this folder and on this branch. Commit your work here \
         as you finish each part of it: only what is committed on this branch can be brought \
         back into the project, which the person does from Arbor. Do not merge or push it \
         yourself unless they ask. Files that git does not keep, such as installed packages, \
         build output and local settings, are not in this copy until you make them. Other \
         features may be at work in copies of their own: get_feature shows which files another \
         feature is changing, so look there rather than assume what it does.",
        copy.root, copy.branch
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a folder");
        let repo = dir.path().join("shop");
        std::fs::create_dir_all(repo.join("api")).expect("a project");
        std::fs::write(repo.join("api/main.txt"), "one\n").expect("a file");
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.name", "t"],
            &["config", "user.email", "t@t"],
            &["add", "."],
            &["commit", "-q", "-m", "first"],
        ] {
            git(&repo, args).expect("git");
        }
        dir
    }

    fn commit(at: &Path, file: &str, text: &str) {
        std::fs::write(at.join(file), text).expect("a file");
        git(at, &["add", "."]).expect("add");
        git(at, &["commit", "-q", "-m", "work"]).expect("commit");
    }

    #[test]
    fn a_copy_is_a_worktree_beside_the_project_on_a_branch_of_its_own() {
        let dir = project();
        let folder = dir.path().join("shop/api");
        let copy = make(&folder, 7, "Add search!").expect("a copy");

        assert_eq!(copy.branch, "arbor/7-add-search");
        assert!(
            copy.root.ends_with("shop-arbor/7-add-search"),
            "{}",
            copy.root
        );
        assert!(
            copy.place.ends_with("shop-arbor/7-add-search/api"),
            "{}",
            copy.place
        );
        assert!(Path::new(&copy.place).join("main.txt").is_file());
        assert!(!uncommitted(Path::new(&copy.root)));
    }

    #[test]
    fn a_copy_with_nothing_to_lose_is_removed_with_its_branch() {
        let dir = project();
        let repo = dir.path().join("shop");
        let copy = make(&repo, 1, "Tidy").expect("a copy");
        // Build output git ignores is no reason to keep it.
        std::fs::write(repo.join(".gitignore"), "out/\n").expect("ignore");
        git(&repo, &["add", "."]).expect("add");
        git(&repo, &["commit", "-q", "-m", "ignore"]).expect("commit");

        remove(&copy).expect("removed");

        assert!(!Path::new(&copy.root).exists());
        assert!(
            !dir.path().join("shop-arbor").exists(),
            "the shared folder goes too"
        );
        assert!(
            git(
                &repo,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    "refs/heads/arbor/1-tidy"
                ]
            )
            .is_err()
        );
    }

    #[test]
    fn a_copy_holding_work_is_kept_until_it_is_merged() {
        let dir = project();
        let repo = dir.path().join("shop");
        let copy = make(&repo, 2, "Search").expect("a copy");
        let root = PathBuf::from(&copy.root);

        std::fs::write(root.join("new.txt"), "draft\n").expect("a file");
        assert_eq!(remove(&copy), Err(Kept::Uncommitted));
        assert!(merge(&copy).is_err(), "nothing uncommitted is merged");

        commit(&root, "new.txt", "done\n");
        assert_eq!(remove(&copy), Err(Kept::Unmerged("main".to_owned())));

        assert_eq!(merge(&copy), Ok("main".to_owned()));
        assert_eq!(
            std::fs::read_to_string(repo.join("new.txt")).expect("merged"),
            "done\n"
        );
        remove(&copy).expect("removed once merged");
        assert!(!root.exists());
    }

    #[test]
    fn a_copy_whose_work_was_pushed_is_removed_though_the_project_is_behind() {
        let dir = project();
        let repo = dir.path().join("shop");
        let hosted = dir.path().join("hosted.git");
        git(
            dir.path(),
            &["init", "-q", "--bare", "-b", "main", "hosted.git"],
        )
        .expect("a remote");
        git(
            &repo,
            &["remote", "add", "origin", &hosted.to_string_lossy()],
        )
        .expect("remote");
        git(&repo, &["push", "-q", "-u", "origin", "main"]).expect("push");

        // Pushed from the copy itself, as an agent does: the project's own main stays behind.
        let pushed = make(&repo, 5, "Pushed").expect("a copy");
        commit(Path::new(&pushed.root), "new.txt", "done\n");
        git(
            Path::new(&pushed.root),
            &["push", "-q", "origin", "HEAD:main"],
        )
        .expect("push");
        assert_eq!(remove(&pushed), Ok(Safe::Pushed("origin/main".to_owned())));
        assert!(!Path::new(&pushed.root).exists());
        assert!(
            !repo.join("new.txt").exists(),
            "the project's checkout is not touched"
        );

        // Brought into the remote's main from somewhere else, which this checkout has not seen.
        let elsewhere = make(&repo, 6, "Elsewhere").expect("a copy");
        commit(Path::new(&elsewhere.root), "more.txt", "done\n");
        let other = dir.path().join("other");
        git(
            dir.path(),
            &["clone", "-q", &hosted.to_string_lossy(), "other"],
        )
        .expect("clone");
        let from = repo.to_string_lossy();
        let pull = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "pull",
            "-q",
            "--no-rebase",
        ];
        git(
            &other,
            &[&pull[..], &["--no-edit", &from, &elsewhere.branch]].concat(),
        )
        .expect("pull");
        git(&other, &["push", "-q", "origin", "main"]).expect("push");
        assert_eq!(
            remove(&elsewhere),
            Ok(Safe::Pushed("origin/main".to_owned()))
        );

        // Work that is nowhere but the copy is still kept.
        let only = make(&repo, 8, "Only here").expect("a copy");
        commit(Path::new(&only.root), "last.txt", "draft\n");
        assert_eq!(remove(&only), Err(Kept::Unmerged("main".to_owned())));
        assert!(Path::new(&only.root).exists());
    }

    #[test]
    fn a_merge_that_conflicts_leaves_the_project_as_it_was() {
        let dir = project();
        let repo = dir.path().join("shop");
        let copy = make(&repo, 3, "Clash").expect("a copy");
        commit(Path::new(&copy.root), "api/main.txt", "theirs\n");
        commit(&repo, "api/main.txt", "ours\n");

        let said = merge(&copy).expect_err("a conflict");

        assert!(said.contains("left as it was"), "{said}");
        assert!(!uncommitted(&repo));
        assert_eq!(
            std::fs::read_to_string(repo.join("api/main.txt")).expect("ours"),
            "ours\n"
        );
    }

    #[test]
    fn a_copy_can_be_discarded_whatever_is_in_it() {
        let dir = project();
        let repo = dir.path().join("shop");
        let copy = make(&repo, 4, "Scrap").expect("a copy");
        commit(Path::new(&copy.root), "new.txt", "work\n");
        std::fs::write(Path::new(&copy.root).join("more.txt"), "x").expect("a file");

        discard(&copy).expect("discarded");

        assert!(!Path::new(&copy.root).exists());
        assert!(make(&repo, 4, "Scrap").is_ok(), "and can be made afresh");
    }

    #[test]
    fn what_a_copy_changes_is_what_it_has_done_since_it_parted_from_the_project() {
        let dir = project();
        let repo = dir.path().join("shop");
        commit(&repo, "old name.txt", "kept\n");
        let copy = make(&repo, 9, "Change").expect("a copy");
        let root = Path::new(&copy.root);
        assert!(changed(&copy).is_empty());

        commit(root, "new.txt", "done\n");
        std::fs::write(root.join("api/main.txt"), "draft\n").expect("a change");
        git(root, &["mv", "old name.txt", "moved.txt"]).expect("a move");
        std::fs::write(root.join("draft.txt"), "not added\n").expect("a new file");
        // The project moving on is none of the copy's doing.
        commit(&repo, "other.txt", "theirs\n");
        assert_eq!(
            changed(&copy),
            [
                "api/main.txt",
                "moved.txt",
                "new.txt",
                "old name.txt",
                "draft.txt"
            ]
        );

        discard(&copy).expect("discarded");
        assert!(changed(&copy).is_empty(), "nothing where git cannot tell");
    }

    #[test]
    fn a_folder_outside_git_cannot_have_a_copy() {
        let dir = tempfile::tempdir().expect("a folder");
        assert!(!possible(dir.path()));
        assert!(make(dir.path(), 1, "x").is_err());
    }
}
