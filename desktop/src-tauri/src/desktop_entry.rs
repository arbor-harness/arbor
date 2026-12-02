//! Arbor's icon on Linux when it has not been installed from a package.
//!
//! A Linux desktop does not take a window's icon from the program. It looks for a desktop entry
//! whose name or `StartupWMClass` matches the window, and shows the icon that entry names; with
//! no entry it falls back to a generic one. The `.deb` puts an entry in place. A copy run
//! straight from a build folder, or from an AppImage, has none, so Arbor writes one for itself
//! in the person's own data folder each time it starts.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// What the window is known to the desktop as: the program's name, since Arbor does not give
/// GTK an application id.
const WINDOW_CLASS: &str = "arbor";

/// Marks an entry as one Arbor wrote, and so one it may rewrite or remove.
const OURS: &str = "X-Arbor-Generated=true";

const ICON: &[u8] = include_bytes!("../icons/128x128@2x.png");

/// Makes sure the desktop has an entry for this copy of Arbor. Called before the window opens,
/// so the entry is there when the desktop first looks for it. Failing leaves the generic icon
/// and nothing worse, so it is reported and otherwise ignored.
pub fn register(listed: bool) {
    let Some(data_home) = data_home() else {
        return;
    };
    let program = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok());
    let Some(program) = program else {
        return;
    };
    if let Err(error) = install(&data_home, &system_data_dirs(), &program, listed) {
        eprintln!("Arbor could not register its icon with the desktop: {error}");
    }
}

/// Writes the entry and its icon under `data_home`, unless an entry from somewhere else already
/// speaks for Arbor's window; then any entry of ours is removed so Arbor is not listed twice.
fn install(
    data_home: &Path,
    system_data_dirs: &[PathBuf],
    program: &Path,
    listed: bool,
) -> io::Result<()> {
    let applications = data_home.join("applications");
    let file = applications.join(format!("{WINDOW_CLASS}.desktop"));
    let existing = fs::read_to_string(&file).ok();
    let ours = existing.as_deref().is_some_and(is_ours);

    // Something the person put there themselves under the same name: leave it alone.
    if existing.is_some() && !ours {
        return Ok(());
    }
    let installed_elsewhere = std::iter::once(applications.clone())
        .chain(system_data_dirs.iter().map(|dir| dir.join("applications")))
        .any(|dir| has_other_entry(&dir, &file));
    if installed_elsewhere {
        if ours {
            fs::remove_file(&file)?;
        }
        return Ok(());
    }

    let icon = data_home.join("icons/hicolor/256x256/apps/arbor.png");
    if fs::read(&icon).ok().as_deref() != Some(ICON) {
        fs::create_dir_all(icon.parent().expect("the icon's path has a folder"))?;
        fs::write(&icon, ICON)?;
    }
    let wanted = entry(program, &icon, listed);
    if existing.as_deref() != Some(wanted.as_str()) {
        fs::create_dir_all(&applications)?;
        fs::write(&file, wanted)?;
    }
    Ok(())
}

/// The desktop entry for the copy of Arbor at `program`. An entry that is not `listed` gives the
/// window its icon without putting Arbor among the applications to launch, which is right for a
/// development build that only works while its dev server runs.
fn entry(program: &Path, icon: &Path, listed: bool) -> String {
    let program = program.display().to_string();
    let mut entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Arbor\n\
         Comment=Run teams of coding agents\n\
         Exec={}\n\
         TryExec={}\n\
         Icon={}\n\
         Terminal=false\n\
         Categories=Development;\n\
         StartupWMClass={WINDOW_CLASS}\n\
         {OURS}\n",
        exec(&program),
        value(&program),
        value(&icon.display().to_string()),
    );
    if !listed {
        entry.push_str("NoDisplay=true\n");
    }
    entry
}

/// A string as a desktop entry value, where a backslash starts an escape.
fn value(text: &str) -> String {
    text.replace('\\', "\\\\")
}

/// A program's path as an `Exec` line: quoted, with the characters that mean something inside
/// the quotes escaped, `%` doubled so it is not read as a field code, and the whole then written
/// as a desktop entry value.
fn exec(program: &str) -> String {
    let mut quoted = String::from('"');
    for character in program.chars() {
        match character {
            '"' | '`' | '$' | '\\' => {
                quoted.push('\\');
                quoted.push(character);
            }
            '%' => quoted.push_str("%%"),
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    value(&quoted)
}

fn is_ours(entry: &str) -> bool {
    entry.lines().any(|line| line.trim() == OURS)
}

/// Whether `dir` holds an entry, other than `ours`, that speaks for Arbor's window: one named
/// for it, or one that claims its window class, as the entry in the `.deb` does.
fn has_other_entry(dir: &Path, ours: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().map(|entry| entry.path()).any(|path| {
        if path == ours
            || path
                .extension()
                .is_none_or(|extension| extension != "desktop")
        {
            return false;
        }
        if path.file_stem().is_some_and(|name| name == WINDOW_CLASS) {
            return true;
        }
        fs::read_to_string(&path).is_ok_and(|text| {
            text.lines().any(|line| {
                line.split_once('=').is_some_and(|(key, class)| {
                    key.trim() == "StartupWMClass" && class.trim() == WINDOW_CLASS
                })
            })
        })
    })
}

fn data_home() -> Option<PathBuf> {
    absolute(std::env::var_os("XDG_DATA_HOME"))
        .or_else(|| absolute(std::env::var_os("HOME")).map(|home| home.join(".local/share")))
}

fn system_data_dirs() -> Vec<PathBuf> {
    match std::env::var_os("XDG_DATA_DIRS").filter(|dirs| !dirs.is_empty()) {
        Some(dirs) => std::env::split_paths(&dirs)
            .filter(|dir| dir.is_absolute())
            .collect(),
        None => vec!["/usr/local/share".into(), "/usr/share".into()],
    }
}

fn absolute(path: Option<OsString>) -> Option<PathBuf> {
    path.map(PathBuf::from).filter(|path| path.is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh folder for one test, removed when the test is over.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("arbor-desktop-entry-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const PROGRAM: &str = "/home/someone/arbor/target/release/arbor";

    #[test]
    fn a_copy_run_from_its_build_folder_gets_an_entry_and_an_icon() {
        let scratch = Scratch::new("fresh");
        let home = scratch.0.join("home");
        install(&home, &[scratch.0.join("system")], Path::new(PROGRAM), true).unwrap();

        let icon = home.join("icons/hicolor/256x256/apps/arbor.png");
        assert_eq!(fs::read(&icon).unwrap(), ICON);
        let entry = fs::read_to_string(home.join("applications/arbor.desktop")).unwrap();
        assert!(entry.contains(&format!("Exec=\"{PROGRAM}\"\n")));
        assert!(entry.contains(&format!("Icon={}\n", icon.display())));
        assert!(entry.contains("StartupWMClass=arbor\n"));
        assert!(!entry.contains("NoDisplay"));
    }

    #[test]
    fn a_development_build_gets_its_icon_without_being_listed() {
        let scratch = Scratch::new("dev");
        install(&scratch.0, &[], Path::new(PROGRAM), false).unwrap();
        let entry = fs::read_to_string(scratch.0.join("applications/arbor.desktop")).unwrap();
        assert!(entry.contains("NoDisplay=true\n"));
    }

    #[test]
    fn the_entry_follows_the_copy_that_ran_last() {
        let scratch = Scratch::new("moved");
        install(&scratch.0, &[], Path::new(PROGRAM), true).unwrap();
        install(&scratch.0, &[], Path::new("/opt/arbor/arbor"), true).unwrap();
        let entry = fs::read_to_string(scratch.0.join("applications/arbor.desktop")).unwrap();
        assert!(entry.contains("Exec=\"/opt/arbor/arbor\"\n"));
        assert!(!entry.contains(PROGRAM));
    }

    #[test]
    fn a_packaged_install_is_left_to_speak_for_itself() {
        let scratch = Scratch::new("packaged");
        let home = scratch.0.join("home");
        let system = scratch.0.join("system");
        let ours = home.join("applications/arbor.desktop");
        install(
            &home,
            std::slice::from_ref(&system),
            Path::new(PROGRAM),
            true,
        )
        .unwrap();
        assert!(ours.exists());

        // The package arrives afterwards: ours goes, so Arbor is not listed twice.
        fs::create_dir_all(system.join("applications")).unwrap();
        fs::write(
            system.join("applications/Arbor.desktop"),
            "[Desktop Entry]\nName=Arbor\nExec=arbor\nStartupWMClass=arbor\n",
        )
        .unwrap();
        install(
            &home,
            std::slice::from_ref(&system),
            Path::new(PROGRAM),
            true,
        )
        .unwrap();
        assert!(!ours.exists());

        // And it stays gone.
        install(&home, &[system], Path::new(PROGRAM), true).unwrap();
        assert!(!ours.exists());
    }

    #[test]
    fn an_entry_the_person_wrote_is_not_touched() {
        let scratch = Scratch::new("theirs");
        let file = scratch.0.join("applications/arbor.desktop");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "[Desktop Entry]\nName=My Arbor\n").unwrap();
        install(&scratch.0, &[], Path::new(PROGRAM), true).unwrap();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "[Desktop Entry]\nName=My Arbor\n"
        );
    }

    #[test]
    fn awkward_paths_are_written_so_the_desktop_reads_them_back() {
        assert_eq!(exec("/home/a b/arbor"), "\"/home/a b/arbor\"");
        assert_eq!(exec("/odd/$x/100%/arbor"), "\"/odd/\\\\$x/100%%/arbor\"");
        assert_eq!(value("/odd\\path"), "/odd\\\\path");
    }

    #[test]
    fn the_entry_is_one_the_desktop_accepts() {
        let Ok(found) = std::process::Command::new("desktop-file-validate")
            .arg("--version")
            .output()
        else {
            return; // Not installed here; nothing to check against.
        };
        let _ = found;
        let scratch = Scratch::new("valid");
        install(&scratch.0, &[], Path::new("/home/a b/arbor"), false).unwrap();
        let checked = std::process::Command::new("desktop-file-validate")
            .arg(scratch.0.join("applications/arbor.desktop"))
            .output()
            .unwrap();
        assert!(
            checked.status.success(),
            "{}",
            String::from_utf8_lossy(&checked.stdout)
        );
    }
}
