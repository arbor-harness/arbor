//! Finding the person's tools when the app was not started from a terminal.
//!
//! An app opened from the Dock, Finder or a desktop launcher gets a bare `PATH` such as
//! `/usr/bin:/bin`. Wherever `claude`, `codex`, `git` or `node` were installed (Homebrew, nvm, `~/.local`)
//! is missing from it, so the agents would not start, or would start and find nothing. The fix
//! is to ask the person's login shell what `PATH` it has, once, at startup.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MARK: &str = "__ARBOR_PATH__";
/// A shell profile that waits for input must not keep the app from opening.
const SHELL_DEADLINE: Duration = Duration::from_secs(4);

/// The `PATH` to give agents: this process's own, extended by the login shell's when one of
/// the CLIs in `binaries` cannot be found without it.
pub fn agent_path(binaries: &[&str]) -> String {
    let own = std::env::var("PATH").unwrap_or_default();
    if binaries.iter().all(|binary| find(binary, &own).is_some()) {
        // Started from a terminal with everything installed: the environment is already right.
        return own;
    }
    match login_shell_path() {
        Some(shell) => merge(&shell, &own),
        None => own,
    }
}

/// Where `binary` is, looking through `path` and then the places these CLIs install themselves.
pub fn find(binary: &str, path: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let usual = home
        .iter()
        .flat_map(|home| [home.join(".claude/local"), home.join(".local/bin")]);
    std::env::split_paths(path)
        .chain(usual)
        .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
        .map(|dir| dir.join(binary))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    path.is_file()
}

/// Ask the login shell for its `PATH`. `None` if there is no shell to ask or it did not answer.
fn login_shell_path() -> Option<String> {
    let shell = std::env::var_os("SHELL").filter(|shell| !shell.is_empty())?;
    // Login and interactive, so both kinds of profile file are read. The markers separate the
    // answer from whatever those files print.
    let script = format!("printf '{MARK}%s{MARK}' \"$PATH\"");
    let mut child = Command::new(shell)
        .args([OsString::from("-ilc"), OsString::from(script)])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    // Read on another thread: a profile that prints a lot would otherwise block on a full pipe.
    let reader = std::thread::spawn(move || {
        let mut output = Vec::new();
        let _ = stdout.read_to_end(&mut output);
        output
    });
    let deadline = Instant::now() + SHELL_DEADLINE;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    parse(&String::from_utf8_lossy(&reader.join().ok()?))
}

/// The text between the markers, if the shell printed them.
fn parse(output: &str) -> Option<String> {
    let start = output.find(MARK)? + MARK.len();
    let end = output[start..].find(MARK)? + start;
    let path = output[start..end].trim();
    (!path.is_empty()).then(|| path.to_owned())
}

/// `first`'s directories followed by those of `second` it does not already have.
fn merge(first: &str, second: &str) -> String {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in std::env::split_paths(first).chain(std::env::split_paths(second)) {
        if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs)
        .map(|joined| joined.to_string_lossy().into_owned())
        .unwrap_or_else(|_| first.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_is_found_between_whatever_else_the_shell_prints() {
        let noisy =
            format!("Welcome back!\n\u{1b}[0m{MARK}/opt/homebrew/bin:/usr/bin{MARK}\nbye\n");
        assert_eq!(parse(&noisy).as_deref(), Some("/opt/homebrew/bin:/usr/bin"));
        assert_eq!(parse("no markers here"), None);
        assert_eq!(parse(&format!("{MARK}{MARK}")), None);
        assert_eq!(
            parse(&format!("{MARK}/usr/bin")),
            None,
            "cut off before the end"
        );
    }

    #[test]
    fn merging_keeps_order_and_drops_repeats() {
        assert_eq!(merge("/a:/b", "/b:/c::/a"), "/a:/b:/c");
        assert_eq!(merge("", "/usr/bin"), "/usr/bin");
    }

    #[cfg(unix)]
    #[test]
    fn only_executable_files_count_as_found() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("arbor-find-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tool = dir.join("arbor-test-tool");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        let path = dir.display().to_string();

        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(find("arbor-test-tool", &path), None);
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(find("arbor-test-tool", &path), Some(tool));
        assert_eq!(find("arbor-test-tool", "/nonexistent"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_real_shell_answers() {
        // Whatever shell this machine has, it reports a PATH that at least contains /bin or
        // /usr/bin. Skipped where there is no SHELL at all.
        if std::env::var_os("SHELL").is_none() {
            return;
        }
        let path = login_shell_path().expect("the login shell did not report a PATH");
        assert!(path.contains("/bin"), "{path}");
    }
}
