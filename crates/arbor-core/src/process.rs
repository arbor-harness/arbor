//! Running a vendor CLI as a child process: reading what it prints, writing what it reads, and
//! making sure it is gone when asked. Shared by every adapter.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::mpsc;
use tokio::time::timeout;

/// How long the CLI gets to exit on its own at each step of shutting down.
const EXIT_GRACE: Duration = Duration::from_millis(1500);

/// How many of a CLI's last error lines are kept, to show if it dies.
pub(crate) const STDERR_KEPT: usize = 6;

pub(crate) enum Io {
    Stdout(String),
    Stderr(String),
    StdoutClosed,
}

/// Forward a pipe line by line. Reading in its own task keeps the caller's `select!` free of
/// partially-read lines, and lossy decoding means stray bytes cannot end the session.
pub(crate) fn pump<R>(reader: R, tx: mpsc::UnboundedSender<Io>, is_stdout: bool)
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut reader = BufReader::new(reader);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&buf);
                    let line = line.trim_end_matches(['\n', '\r']).to_owned();
                    let message = if is_stdout {
                        Io::Stdout(line)
                    } else {
                        Io::Stderr(line)
                    };
                    if tx.send(message).is_err() {
                        return;
                    }
                }
            }
        }
        if is_stdout {
            let _ = tx.send(Io::StdoutClosed);
        }
    });
}

pub(crate) async fn write_line(
    stdin: &mut ChildStdin,
    value: &serde_json::Value,
) -> std::io::Result<()> {
    stdin.write_all(format!("{value}\n").as_bytes()).await?;
    stdin.flush().await
}

/// Wait for the CLI to exit, escalating if it does not: first on its own (the caller has
/// already closed its stdin), then SIGTERM, then SIGKILL. Signals go to the whole process
/// group, so the commands the agent started go with it.
pub(crate) async fn terminate(child: &mut Child) -> Option<i32> {
    if let Ok(Ok(status)) = timeout(EXIT_GRACE, child.wait()).await {
        return status.code();
    }
    signal_group(child, false);
    if let Ok(Ok(status)) = timeout(EXIT_GRACE, child.wait()).await {
        return status.code();
    }
    signal_group(child, true);
    let _ = child.start_kill();
    child.wait().await.ok().and_then(|status| status.code())
}

#[cfg(unix)]
fn signal_group(child: &Child, force: bool) {
    use nix::sys::signal::{Signal, killpg};
    use nix::unistd::Pid;

    let signal = if force {
        Signal::SIGKILL
    } else {
        Signal::SIGTERM
    };
    // `id()` is `None` once the child has been reaped, so a recycled pid is never signalled.
    if let Some(pid) = child.id().and_then(|pid| i32::try_from(pid).ok()) {
        let _ = killpg(Pid::from_raw(pid), signal);
    }
}

#[cfg(not(unix))]
fn signal_group(_child: &Child, _force: bool) {}

/// Kill the process group headed by `pid`, a child that has not been waited for yet.
#[cfg(unix)]
pub(crate) fn kill_group(pid: u32) {
    use nix::sys::signal::{Signal, killpg};
    use nix::unistd::Pid;

    if let Ok(pid) = i32::try_from(pid) {
        let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
    }
}

#[cfg(not(unix))]
pub(crate) fn kill_group(_pid: u32) {}

/// Stop an agent left running by an earlier run of the application that died before it could
/// stop it: `pid`, which was started from the executable called `binary` at the head of a
/// process group of its own. Checked against what is running now, so that a number since
/// given to some other process is left alone. Returns whether anything was stopped.
#[cfg(unix)]
pub(crate) fn stop_leftover(pid: u32, binary: &str) -> bool {
    use nix::sys::signal::{Signal, killpg};
    use nix::unistd::Pid;

    let Ok(raw) = i32::try_from(pid) else {
        return false;
    };
    let looks_like_it = || process_matches(pid, binary);
    if binary.is_empty() || !looks_like_it() {
        return false;
    }
    let group = Pid::from_raw(raw);
    let _ = killpg(group, Signal::SIGTERM);
    for _ in 0..15 {
        std::thread::sleep(Duration::from_millis(100));
        if !looks_like_it() {
            return true;
        }
    }
    let _ = killpg(group, Signal::SIGKILL);
    true
}

#[cfg(not(unix))]
pub(crate) fn stop_leftover(_pid: u32, _binary: &str) -> bool {
    false
}

/// Whether `pid` is still the head of its own process group and running `binary`.
///
/// Paths can contain spaces (common on macOS and in custom installs), so we never split a full
/// command line on whitespace. On Linux `/proc/<pid>/cmdline` separates arguments with NUL
/// bytes and keeps the full executable name without the 15-character truncation of `ps -o comm=`.
/// Elsewhere `ps -o pgid=,comm=` gives the group id followed by the executable path or name
/// without its arguments.
#[cfg(unix)]
fn process_matches(pid: u32, binary: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        if let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) {
            return pgid_is_self(pid) && argv0_matches(&cmdline, binary);
        }
    }
    let seen = std::process::Command::new("ps")
        .args(["-o", "pgid=,comm=", "-p", &pid.to_string()])
        .output();
    let Ok(seen) = seen else {
        return false;
    };
    matches_pgid_and_comm(&String::from_utf8_lossy(&seen.stdout), pid, binary)
}

#[cfg(target_os = "linux")]
fn pgid_is_self(pid: u32) -> bool {
    let Ok(seen) = std::process::Command::new("ps")
        .args(["-o", "pgid=", "-p", &pid.to_string()])
        .output()
    else {
        return false;
    };
    String::from_utf8_lossy(&seen.stdout).trim() == pid.to_string()
}

/// Whether `argv[0]` of a NUL-delimited `/proc/<pid>/cmdline` names `binary`.
#[cfg(any(target_os = "linux", test))]
fn argv0_matches(cmdline: &[u8], binary: &str) -> bool {
    let Some(argv0) = cmdline.split(|&byte| byte == 0).next() else {
        return false;
    };
    if argv0.is_empty() {
        return false;
    }
    let command = String::from_utf8_lossy(argv0);
    std::path::Path::new(command.as_ref())
        .file_name()
        .is_some_and(|name| name.to_string_lossy() == binary)
}

/// Parse one line of `ps -o pgid=,comm=` without splitting a path that contains spaces.
#[cfg(unix)]
fn matches_pgid_and_comm(line: &str, pid: u32, binary: &str) -> bool {
    let trimmed = line.trim();
    let Some((pgid, comm)) = trimmed.split_once(char::is_whitespace) else {
        return false;
    };
    if pgid != pid.to_string() {
        return false;
    }
    let comm = comm.trim();
    !comm.is_empty()
        && std::path::Path::new(comm)
            .file_name()
            .is_some_and(|name| name.to_string_lossy() == binary)
}

/// Keep `line` among the last few things the CLI said on stderr, without its colour codes.
pub(crate) fn remember(kept: &mut VecDeque<String>, line: &str) {
    let mut plain = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // An escape sequence runs to its first letter.
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            plain.push(c);
        }
    }
    let plain = plain.trim();
    if plain.is_empty() {
        return;
    }
    if kept.len() == STDERR_KEPT {
        kept.pop_front();
    }
    kept.push_back(plain.to_owned());
}

/// A file only this user can read, for telling a CLI what must be neither on its command line,
/// which every user of the machine can read, nor in its environment, which it hands on to
/// everything it starts. The file is removed when this is dropped.
#[derive(Debug)]
pub(crate) struct PrivateFile(PathBuf);

impl PrivateFile {
    /// Write `contents` to a new file in a folder that is this user's alone.
    pub fn new(contents: &[u8]) -> io::Result<Self> {
        Self::within(&private_dir()?, contents)
    }

    fn within(dir: &Path, contents: &[u8]) -> io::Result<Self> {
        static COUNT: AtomicU64 = AtomicU64::new(0);

        sweep(dir);
        let name = format!(
            "{}-{}.json",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        Self::create(dir.join(name), contents)
    }

    fn create(path: PathBuf, contents: &[u8]) -> io::Result<Self> {
        use std::io::Write;

        let mut options = std::fs::OpenOptions::new();
        // Never one that is already there: nothing put in its place is written through.
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = match options.open(&path) {
            // Nothing of this copy's has had this name, so what has it was left by an earlier
            // copy that was given the same process number and was killed before it could
            // clear up. The sweep took it for this copy's own.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                std::fs::remove_file(&path)?;
                options.open(&path)?
            }
            opened => opened?,
        };
        let kept = Self(path);
        file.write_all(contents)?;
        Ok(kept)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for PrivateFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The folder such files are kept in: one that nobody else can look into, made if need be. On
/// Linux that is under the folder the system keeps for this user alone, which is never
/// written to a disk and is emptied when they log out.
fn private_dir() -> io::Result<PathBuf> {
    #[cfg(unix)]
    {
        let me = nix::unistd::getuid().as_raw();
        let dir = match std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
            Some(runtime) => PathBuf::from(runtime).join("arbor"),
            None => std::env::temp_dir().join(format!("arbor-{me}")),
        };
        claim(&dir, me)?;
        Ok(dir)
    }
    #[cfg(not(unix))]
    {
        let dir = std::env::temp_dir().join("arbor");
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }
}

/// Make `dir` a folder that only the user numbered `me` can look into. One that is theirs
/// already is closed to everyone else if it was not. One that is somebody else's, or not a
/// folder at all, is refused: where anyone can make folders, anyone can make one of this name.
#[cfg(unix)]
fn claim(dir: &Path, me: u32) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};

    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let found = std::fs::symlink_metadata(dir)?;
    if !found.is_dir() || found.uid() != me {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "{} is not a folder of this user's own, so nothing private can be kept there",
                dir.display()
            ),
        ));
    }
    if found.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Remove the files left in `dir` by copies of the application that are no longer running:
/// one that was killed never got to remove its own. Each file is named for the process that
/// wrote it.
fn sweep(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let writer = name
            .to_string_lossy()
            .split_once('-')
            .and_then(|(pid, _)| pid.parse::<u32>().ok());
        if writer.is_some_and(|pid| !is_running(pid)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(unix)]
fn is_running(pid: u32) -> bool {
    use nix::errno::Errno;
    use nix::sys::signal::kill;
    use nix::unistd::Pid;

    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    // No signal is sent: this only asks whether there is anyone to send one to.
    !matches!(kill(Pid::from_raw(pid), None), Err(Errno::ESRCH))
}

#[cfg(not(unix))]
fn is_running(_pid: u32) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_private_file_is_this_users_alone_and_goes_when_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let file = PrivateFile::within(dir.path(), b"{\"key\":\"s3cret\"}").unwrap();
        let path = file.path().to_owned();
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"key\":\"s3cret\"}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // Two at once do not share a name.
        let other = PrivateFile::within(dir.path(), b"x").unwrap();
        assert_ne!(other.path(), path);
        drop(file);
        assert!(!path.exists());
        assert!(other.path().exists());
    }

    #[cfg(unix)]
    #[test]
    fn files_left_by_a_copy_that_is_gone_are_swept_and_others_are_left() {
        let dir = tempfile::tempdir().unwrap();
        // No process has a number this high; this one, plainly, is running.
        let gone = dir.path().join("4194999-0.json");
        let ours = dir.path().join(format!("{}-999.json", std::process::id()));
        let unrelated = dir.path().join("notes.txt");
        for path in [&gone, &ours, &unrelated] {
            std::fs::write(path, "x").unwrap();
        }
        let _file = PrivateFile::within(dir.path(), b"y").unwrap();
        assert!(!gone.exists());
        assert!(ours.exists() && unrelated.exists());
    }

    #[test]
    fn a_file_left_under_this_copys_own_number_does_not_stand_in_the_way() {
        // An earlier copy with the same process number was killed and left this behind. It
        // looks like one of this copy's own, so it is never swept.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{}-0.json", std::process::id()));
        std::fs::write(&path, "left behind").unwrap();
        let file = PrivateFile::create(path.clone(), b"fresh").unwrap();
        assert_eq!(std::fs::read(file.path()).unwrap(), b"fresh");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_for_private_files_is_closed_to_everyone_else() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |dir: &Path| std::fs::metadata(dir).unwrap().permissions().mode() & 0o777;
        let dir = private_dir().unwrap();
        assert_eq!(mode(&dir) & 0o077, 0, "{}", dir.display());

        let me = nix::unistd::getuid().as_raw();
        let within = tempfile::tempdir().unwrap();
        // Made if it is not there, and closed if it was this user's but open.
        let fresh = within.path().join("fresh");
        claim(&fresh, me).unwrap();
        assert_eq!(mode(&fresh), 0o700);
        let open = within.path().join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        claim(&open, me).unwrap();
        assert_eq!(mode(&open), 0o700);
        // Somebody else's, or no folder at all, is refused.
        assert!(claim(&open, me + 1).is_err());
        let file = within.path().join("file");
        std::fs::write(&file, "x").unwrap();
        assert!(claim(&file, me).is_err());
        let link = within.path().join("link");
        std::os::unix::fs::symlink(&open, &link).unwrap();
        assert!(claim(&link, me).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn leftover_matching_handles_paths_with_spaces_and_rejects_wrong_processes() {
        assert!(matches_pgid_and_comm(
            "  4242 /Applications/My Tools/claude\n",
            4242,
            "claude"
        ));
        assert!(matches_pgid_and_comm("4242 claude", 4242, "claude"));
        assert!(!matches_pgid_and_comm(
            "  9999 /Applications/My Tools/claude\n",
            4242,
            "claude"
        ));
        assert!(!matches_pgid_and_comm(
            "4242 /usr/bin/other",
            4242,
            "claude"
        ));

        assert!(argv0_matches(
            b"/Users/alice/My Apps/claude\0--print\0",
            "claude"
        ));
        assert!(argv0_matches(
            b"/tmp/dir with spaces/a-very-long-binary-name\0",
            "a-very-long-binary-name"
        ));
        // An argument that mentions the binary name must not match a different executable.
        assert!(!argv0_matches(
            b"/usr/bin/other\0/path/to/claude\0",
            "claude"
        ));
        assert!(!argv0_matches(b"", "claude"));
    }

    #[cfg(unix)]
    #[test]
    fn stop_leftover_stops_a_process_started_from_a_folder_with_spaces() {
        use std::os::unix::process::CommandExt;

        let dir = tempfile::tempdir().unwrap();
        let spaced = dir.path().join("folder with spaces");
        std::fs::create_dir(&spaced).unwrap();
        // Copy a real system binary so argv[0] is the executable itself, not an interpreter.
        let sleep = ["/bin/sleep", "/usr/bin/sleep"]
            .into_iter()
            .find(|path| Path::new(path).exists())
            .expect("sleep binary present");
        let binary_name = "arbor-leftover-agent";
        let executable = spaced.join(binary_name);
        std::fs::copy(sleep, &executable).unwrap();

        let mut child = std::process::Command::new(&executable)
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();

        // Wrong name is left alone.
        assert!(!stop_leftover(pid, "other-binary"));
        assert!(child.try_wait().unwrap().is_none());

        // Matching name in a spaced path is recognized and stopped.
        assert!(stop_leftover(pid, binary_name));
        let status = child.wait().unwrap();
        assert!(!status.success());
    }
}
