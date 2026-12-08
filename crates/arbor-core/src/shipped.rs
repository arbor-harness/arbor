//! What a feature's agents have shipped: the pull requests they opened and the commits they
//! pushed, as links the person can follow to see the work itself.
//!
//! Agents say what they shipped; Arbor checks it against the repository before keeping it, so
//! a link on a feature points at something that exists where others can see it.

use std::path::Path;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

/// One thing a feature's agents shipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shipped {
    /// Where to see it on the web.
    pub url: String,
    /// What it is, in a few words: "Pull request #12", or a commit's short id and subject.
    pub label: String,
    /// When it was noted, in milliseconds since the Unix epoch.
    pub at_ms: u64,
}

/// What was shipped in the order to read it: pull requests first, then the commits and anything
/// else, each with the latest at the top. `shipped` is as it is kept, oldest first.
pub fn latest_first(shipped: &[Shipped]) -> Vec<&Shipped> {
    let (mut requests, others): (Vec<&Shipped>, Vec<&Shipped>) =
        shipped.iter().rev().partition(|link| is_request(&link.url));
    requests.extend(others);
    requests
}

/// Whether a web address is a pull request's, or a merge request's.
fn is_request(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = path.split('/').collect();
    parts.windows(2).any(
        |pair| matches!(pair, ["pull" | "pulls" | "merge_requests", number] if is_number(number)),
    )
}

/// Turn what an agent said it shipped into links, checking each against the repository in
/// `cwd`. Web addresses are taken as they are; commits must exist there and have been pushed.
/// Returns the links made, and why each of the others could not be.
pub async fn resolve(cwd: &Path, said: &[String], at_ms: u64) -> (Vec<Shipped>, Vec<String>) {
    let mut links = Vec::new();
    let mut problems = Vec::new();
    for item in said {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let made = if is_web_address(item) {
            Ok((item.to_owned(), label_of_url(item)))
        } else if is_commit_id(item) {
            commit_link(cwd, item).await
        } else {
            Err(format!(
                "\"{item}\" is neither a web address nor a commit id."
            ))
        };
        match made {
            Ok((url, label)) => links.push(Shipped { url, label, at_ms }),
            Err(why) => problems.push(why),
        }
    }
    (links, problems)
}

/// The web link for a pushed commit, and its label.
async fn commit_link(cwd: &Path, id: &str) -> Result<(String, String), String> {
    let full = git(
        cwd,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{id}^{{commit}}"),
        ],
    )
    .await
    .map_err(|_| format!("There is no commit {id} in {}.", cwd.display()))?;
    // A commit is shipped once a remote branch holds it; that branch says which remote.
    let branches = git(cwd, &["branch", "-r", "--contains", &full])
        .await
        .unwrap_or_default();
    let Some(remote) = branches
        .lines()
        .map(str::trim)
        .filter(|branch| !branch.contains(" -> "))
        .find_map(|branch| branch.split_once('/').map(|(remote, _)| remote.to_owned()))
    else {
        return Err(format!(
            "Commit {} has not been pushed. Push it, then note it.",
            short(&full)
        ));
    };
    let address = git(cwd, &["remote", "get-url", &remote])
        .await
        .map_err(|_| format!("The remote {remote} has no address."))?;
    let base = web_base(&address)
        .ok_or_else(|| format!("{address} has no web address Arbor knows how to link to."))?;
    let subject = git(cwd, &["log", "-1", "--format=%s", &full])
        .await
        .unwrap_or_default();
    let label = format!("{} {}", short(&full), subject).trim().to_owned();
    Ok((format!("{base}/commit/{full}"), label))
}

/// Run git in `cwd` and return what it printed, or fail if it did not succeed.
async fn git(cwd: &Path, args: &[&str]) -> Result<String, ()> {
    let output = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|_| ())?;
    if !output.status.success() {
        return Err(());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn short(id: &str) -> &str {
    &id[..id.len().min(7)]
}

fn is_web_address(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && !text.contains(char::is_whitespace)
}

fn is_commit_id(text: &str) -> bool {
    (4..=40).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The web address of a repository, from the address git fetches it by:
/// `git@github.com:owner/repo.git`, `ssh://git@host/owner/repo` or `https://host/owner/repo.git`
/// all become `https://host/owner/repo`.
pub fn web_base(remote: &str) -> Option<String> {
    let remote = remote.trim();
    let (host, path) = if let Some(rest) = remote
        .strip_prefix("https://")
        .or_else(|| remote.strip_prefix("http://"))
        .or_else(|| remote.strip_prefix("ssh://"))
        .or_else(|| remote.strip_prefix("git://"))
    {
        rest.split_once('/')?
    } else if !remote.contains("://") {
        // The scp-like form: [user@]host:path
        let (host, path) = remote.split_once(':')?;
        if host.contains('/') {
            return None;
        }
        (host, path)
    } else {
        return None;
    };
    // Drop any user and port; the web is served on the usual one.
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let host = host.split_once(':').map_or(host, |(host, _)| host);
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if host.is_empty() || path.is_empty() || path.contains(char::is_whitespace) {
        return None;
    }
    Some(format!("https://{host}/{path}"))
}

/// A short name for a web link: what kind of thing it points at, where that can be told.
pub fn label_of_url(url: &str) -> String {
    let path = url
        .split_once("://")
        .map_or(url, |(_, rest)| rest)
        .split(['?', '#'])
        .next()
        .unwrap_or_default();
    let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    for pair in parts.windows(2) {
        match pair {
            ["pull" | "pulls", number] if is_number(number) => {
                return format!("Pull request #{number}");
            }
            ["merge_requests", number] if is_number(number) => {
                return format!("Merge request !{number}");
            }
            ["commit" | "commits", id] if is_commit_id(id) => {
                return format!("Commit {}", short(id));
            }
            _ => {}
        }
    }
    path.trim_end_matches('/').to_owned()
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_addresses_of_remotes() {
        for remote in [
            "git@github.com:jo/arbor.git",
            "https://github.com/jo/arbor.git",
            "https://github.com/jo/arbor",
            "https://token@github.com/jo/arbor.git/",
            "ssh://git@github.com:22/jo/arbor.git",
        ] {
            assert_eq!(
                web_base(remote).as_deref(),
                Some("https://github.com/jo/arbor"),
                "{remote}"
            );
        }
        assert_eq!(
            web_base("git@gitlab.com:group/sub/proj.git").as_deref(),
            Some("https://gitlab.com/group/sub/proj")
        );
        assert_eq!(web_base("/srv/git/arbor.git"), None);
        assert_eq!(web_base("file:///srv/git/arbor.git"), None);
    }

    #[test]
    fn labels_of_links() {
        assert_eq!(
            label_of_url("https://github.com/jo/arbor/pull/12"),
            "Pull request #12"
        );
        assert_eq!(
            label_of_url("https://github.com/jo/arbor/pull/12/files#diff"),
            "Pull request #12"
        );
        assert_eq!(
            label_of_url("https://gitlab.com/g/p/-/merge_requests/3"),
            "Merge request !3"
        );
        assert_eq!(
            label_of_url(
                "https://github.com/jo/arbor/commit/fcbcc4726756ca6569172e91776a7485352016a9"
            ),
            "Commit fcbcc47"
        );
        assert_eq!(
            label_of_url("https://example.com/release/"),
            "example.com/release"
        );
    }

    #[test]
    fn requests_come_first_and_the_latest_of_each() {
        let link = |url: &str| Shipped {
            url: url.to_owned(),
            label: String::new(),
            at_ms: 0,
        };
        let kept = [
            link("https://github.com/jo/arbor/commit/aaaaaaa"),
            link("https://github.com/jo/arbor/pull/1"),
            link("https://github.com/jo/arbor/commit/bbbbbbb"),
            link("https://gitlab.com/g/p/-/merge_requests/3"),
            link("https://example.com/release"),
            link("https://github.com/jo/arbor/pull/2/files#diff"),
        ];
        let read: Vec<&str> = latest_first(&kept)
            .into_iter()
            .map(|link| link.url.as_str())
            .collect();
        assert_eq!(
            read,
            [
                "https://github.com/jo/arbor/pull/2/files#diff",
                "https://gitlab.com/g/p/-/merge_requests/3",
                "https://github.com/jo/arbor/pull/1",
                "https://example.com/release",
                "https://github.com/jo/arbor/commit/bbbbbbb",
                "https://github.com/jo/arbor/commit/aaaaaaa",
            ]
        );
    }

    #[test]
    fn what_counts_as_what() {
        assert!(is_commit_id("fcbcc47"));
        assert!(!is_commit_id("main"));
        assert!(!is_commit_id("abc"));
        assert!(is_web_address("https://github.com/jo/arbor/pull/1"));
        assert!(!is_web_address("github.com/jo/arbor"));
    }

    /// A repository with a commit pushed to a remote, and one that is not.
    #[tokio::test]
    async fn commits_are_linked_only_once_pushed() {
        let dir = std::env::temp_dir().join(format!("arbor-shipped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (remote, work) = (dir.join("remote.git"), dir.join("work"));
        std::fs::create_dir_all(&work).unwrap();
        let run = |cwd: &Path, args: &[&str]| {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(cwd)
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        run(&dir, &["init", "-q", "--bare", remote.to_str().unwrap()]);
        run(&work, &["init", "-q", "-b", "main"]);
        run(
            &work,
            &["remote", "add", "origin", "git@github.com:jo/arbor.git"],
        );
        run(
            &work,
            &["config", "remote.origin.pushurl", remote.to_str().unwrap()],
        );
        run(
            &work,
            &["commit", "-q", "--allow-empty", "-m", "First thing"],
        );
        // Pushing by path does not update origin/main, so set it as a fetch would.
        run(&work, &["push", "-q", remote.to_str().unwrap(), "main"]);
        run(&work, &["update-ref", "refs/remotes/origin/main", "main"]);
        run(
            &work,
            &["commit", "-q", "--allow-empty", "-m", "Second thing"],
        );

        let head = |rev: &str| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&work)
                .args(["rev-parse", rev])
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        let (pushed, unpushed) = (head("HEAD~1"), head("HEAD"));
        let said = vec![
            pushed[..9].to_owned(),
            unpushed.clone(),
            "https://github.com/jo/arbor/pull/7".to_owned(),
            "deadbeef".to_owned(),
            "the login page".to_owned(),
        ];
        let (links, problems) = resolve(&work, &said, 5).await;
        assert_eq!(
            links,
            [
                Shipped {
                    url: format!("https://github.com/jo/arbor/commit/{pushed}"),
                    label: format!("{} First thing", &pushed[..7]),
                    at_ms: 5,
                },
                Shipped {
                    url: "https://github.com/jo/arbor/pull/7".to_owned(),
                    label: "Pull request #7".to_owned(),
                    at_ms: 5,
                },
            ]
        );
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems[0].contains("has not been pushed"), "{problems:?}");
        assert!(problems[1].contains("no commit deadbeef"), "{problems:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
