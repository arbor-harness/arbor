//! The images and other files a person puts in with what they say: a screenshot of what is
//! wrong, a drawing of what is wanted, a log, a spreadsheet, a PDF.
//!
//! Each is kept as a file in a folder beside the board, named by what is in it, so the same
//! file put in twice is kept once. What a feature's brief, a message and a terminal carry is
//! an [`Image`], whichever it is: that name, and what the person called the file. An agent is
//! shown an image itself, in whatever form its CLI takes one, and is told where every file is,
//! images and the rest, so that it can read one and point a sub-agent at it.
//!
//! An image is only taken as one if it is of a kind every provider takes, going by what is in
//! it rather than what it is called, and only up to the size they take. Anything else is kept
//! as a plain file, up to a size of its own, and only ever handed over as where it is. Nothing
//! is kept under a name of the person's choosing, nor read back from one, so this is no way to
//! write whatever one likes wherever one likes on the machine, nor to read it back.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::oauth::{STANDARD, base64};

/// The largest image kept, in bytes. The providers refuse one any larger.
pub const LARGEST: usize = 5 * 1024 * 1024;

/// The largest file kept that is not an image, in bytes. An agent reads it from where it is
/// kept rather than being sent it, so it can be larger than an image, but not without end.
pub const LARGEST_FILE: usize = 10 * 1024 * 1024;

/// The most images and files that go with one message or one brief.
pub const MOST: usize = 12;

/// How long a file nothing refers to is left alone. One just put in belongs to a message
/// still being written.
const UNUSED_FOR: Duration = Duration::from_secs(24 * 60 * 60);

/// The kinds of image kept: the ending each file is given, and what the kind is called when
/// it is handed over.
const KINDS: [(&str, &str); 4] = [
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
];

/// The endings a file that is not an image is never kept under, since they would make it look
/// like one: what a file calls itself is not taken as what it is.
const IMAGE_ENDINGS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

/// The ending of a kept file that is not an image and had no ending that could be used.
const PLAIN: &str = "bin";

/// The longest ending a kept file is given.
const LONGEST_ENDING: usize = 12;

/// An image or other file that is kept. It is called an image for what it was first, and
/// because that is how it is written down.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Image {
    /// The name of its file in the folder images and files are kept in.
    pub id: String,
    /// What the person's own file was called, to show beside it.
    #[serde(default)]
    pub name: String,
}

/// An image as an agent's CLI is handed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attached {
    pub path: PathBuf,
    /// Such as `image/png`.
    pub media_type: &'static str,
}

impl Attached {
    /// What is in the file, in base64, for a CLI that takes an image that way.
    pub fn encoded(&self) -> std::io::Result<String> {
        Ok(base64(&std::fs::read(&self.path)?, STANDARD))
    }
}

/// An image or other file as an agent is told of it: where it is kept, what the person called
/// it, and, for an image, what kind it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handed {
    pub path: PathBuf,
    pub name: String,
    /// Such as `image/png`, for an image. Nothing for any other file.
    pub media_type: Option<&'static str>,
}

impl Handed {
    /// It as an agent's CLI is shown it, if it is an image.
    pub fn shown(&self) -> Option<Attached> {
        Some(Attached {
            path: self.path.clone(),
            media_type: self.media_type?,
        })
    }
}

/// Where images and files are kept, for a board kept at `store`.
pub fn folder(store: &Path) -> PathBuf {
    store.with_file_name("images")
}

/// Whether `id` is a name [`keep`] could have given, image or not: nothing else is ever looked
/// for in the folder, so no name can lead out of it.
pub fn kept_name(id: &str) -> bool {
    let Some((hash, ending)) = id.split_once('.') else {
        return false;
    };
    hash.len() == 32
        && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && (1..=LONGEST_ENDING).contains(&ending.len())
        && ending
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'z'))
}

/// Whether `path` is that of a file kept in `folder`: directly in it, by a name [`keep`]
/// gives. Taken as written, never through the file system, so that no `..`, link or the like
/// can lead out of the folder. An agent reads such a file without being asked, as the person
/// handed it over.
pub fn is_kept(folder: &Path, path: &str) -> bool {
    let path = Path::new(path);
    path.is_absolute()
        && path.components().all(|part| {
            matches!(
                part,
                Component::Prefix(_) | Component::RootDir | Component::Normal(_)
            )
        })
        && path.parent() == Some(folder)
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(kept_name)
}

/// What kind of image `id` names, if it is the name [`keep`] gives an image. Nothing for any
/// other file.
pub fn media_type(id: &str) -> Option<&'static str> {
    let (_, ending) = id.split_once('.').filter(|_| kept_name(id))?;
    KINDS
        .iter()
        .find(|(known, _)| *known == ending)
        .map(|(_, kind)| *kind)
}

/// The image `id` in `folder`, as an agent's CLI is handed it. `None` if `id` is not the name
/// of an image.
pub fn attached(folder: &Path, id: &str) -> Option<Attached> {
    Some(Attached {
        media_type: media_type(id)?,
        path: folder.join(id),
    })
}

/// The image or file `image` in `folder`, as an agent is told of it. `None` if its name is not
/// one that is kept.
pub fn handed(folder: &Path, image: &Image) -> Option<Handed> {
    kept_name(&image.id).then(|| Handed {
        path: folder.join(&image.id),
        name: image.name.clone(),
        media_type: media_type(&image.id),
    })
}

/// `images` without what cannot be one that is kept, or is there twice, and no more than go
/// with one message. What an interface sends is not taken at its word.
pub fn checked(images: Vec<Image>) -> Vec<Image> {
    let mut seen = HashSet::new();
    images
        .into_iter()
        .filter(|image| kept_name(&image.id) && seen.insert(image.id.clone()))
        .take(MOST)
        .map(|image| Image {
            name: tidy(&image.name),
            id: image.id,
        })
        .collect()
}

/// How many images and how many other files there are, in words: "an image", "2 files", "an
/// image and 3 files". Nothing when there are none.
pub fn counted(images: &[Image]) -> String {
    let shown = images
        .iter()
        .filter(|image| media_type(&image.id).is_some())
        .count();
    words(shown, images.len() - shown)
}

/// [`counted`], for so many images and so many other files.
fn words(images: usize, files: usize) -> String {
    let some = |count: usize, one: &str, many: &str| match count {
        0 => None,
        1 => Some(one.to_owned()),
        count => Some(format!("{count} {many}")),
    };
    [
        some(images, "an image", "images"),
        some(files, "a file", "files"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" and ")
}

/// `text` with its first letter a capital.
pub fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

/// A file's name as it is shown: one line, and not a long one.
fn tidy(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// What kind of image `bytes` is, going by how it begins rather than by what it is called.
fn kind_of(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => Some("png"),
        [0xff, 0xd8, 0xff, ..] => Some("jpg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("webp"),
        _ => None,
    }
}

/// The ending a file that is not an image is kept under: the one its own name has, if that is
/// short and plain and does not make it look like an image, and otherwise [`PLAIN`].
fn ending_for(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|ending| ending.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|ending| {
            (1..=LONGEST_ENDING).contains(&ending.len())
                && ending.bytes().all(|b| b.is_ascii_alphanumeric())
                && !IMAGE_ENDINGS.contains(&ending.as_str())
        })
        .unwrap_or_else(|| PLAIN.to_owned())
}

/// Keep `data`, given in base64, in `folder`: an image if it is one of the kinds agents can be
/// shown, and otherwise a plain file. `name` is what the person's file was called. The error
/// is a sentence for the person.
pub async fn keep(folder: &Path, name: &str, data: &str) -> Result<Image, String> {
    let shown = match tidy(name) {
        name if name.is_empty() => "The file".to_owned(),
        name => name,
    };
    let too_large = || format!("{shown} is too large: a file can be 10 MB at most.");
    // Base64 is four letters for every three bytes.
    if data.len() / 4 * 3 > LARGEST_FILE + 3 {
        return Err(too_large());
    }
    let bytes = decoded(data).ok_or_else(|| format!("{shown} did not arrive whole."))?;
    if bytes.is_empty() {
        return Err(format!("{shown} is empty."));
    }
    let ending = match kind_of(&bytes) {
        Some(_) if bytes.len() > LARGEST => {
            return Err(format!(
                "{shown} is too large: an image can be 5 MB at most."
            ));
        }
        Some(kind) => kind.to_owned(),
        None if bytes.len() > LARGEST_FILE => return Err(too_large()),
        None => ending_for(name),
    };
    let hash = Sha256::digest(&bytes);
    let id = format!(
        "{}.{ending}",
        hash[..16]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    let path = folder.join(&id);
    let cannot = |error: std::io::Error| format!("{shown} could not be kept: {error}.");
    tokio::fs::create_dir_all(folder).await.map_err(cannot)?;
    // What a person hands an agent is theirs alone, like the rest of what is kept.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700));
    }
    // Written beside and moved into place, so a file by this name is always a whole one.
    let beside = folder.join(format!("{id}.{}.part", std::process::id()));
    tokio::fs::write(&beside, &bytes).await.map_err(cannot)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&beside, std::fs::Permissions::from_mode(0o600));
    }
    if let Err(error) = tokio::fs::rename(&beside, &path).await {
        let _ = tokio::fs::remove_file(&beside).await;
        return Err(cannot(error));
    }
    Ok(Image {
        id,
        name: tidy(name),
    })
}

/// The image `id` in `folder` as a `data:` address an interface can show. Only an image is
/// read back this way: any other file is not shown. The error is a sentence for the person.
pub async fn read(folder: &Path, id: &str) -> Result<String, String> {
    let Some(kind) = media_type(id) else {
        return Err("That is not an image Arbor keeps.".to_owned());
    };
    match tokio::fs::read(folder.join(id)).await {
        Ok(bytes) => Ok(format!("data:{kind};base64,{}", base64(&bytes, STANDARD))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err("This image is no longer kept.".to_owned())
        }
        Err(error) => Err(format!("The image could not be read: {error}.")),
    }
}

/// What an agent is told along with the images and files it is sent: what there is, and where
/// each is kept. An image is shown to it as well, but its sub-agents are not shown what it is
/// shown, and a file is how one of them gets to look. Any other file it is only told of, by
/// the name the person gave it, since it is kept under one made from what is in it.
pub fn told(sent: &[Handed]) -> String {
    let shown = sent.iter().filter(|one| one.media_type.is_some()).count();
    let files = sent.len() - shown;
    let alone = shown == 0 || files == 0;
    let mut said = vec![format!(
        "{} {} attached to this message.",
        capitalised(&words(shown, files)),
        if sent.len() == 1 { "is" } else { "are" }
    )];
    if shown > 0 {
        let (they, kept) = match (shown, alone) {
            (1, true) => ("It is", "a file"),
            (_, true) => ("They are", "files, in the order shown"),
            (1, false) => ("The image is", "a file"),
            (_, false) => ("The images are", "files, in the order shown"),
        };
        said.push(format!(
            "{they} also kept as {kept}, for when a sub-agent needs to look, since a sub-agent \
             sees only what you hand it, and in case you were not shown one yourself."
        ));
    }
    if files > 0 {
        let (they, them, each) = match (files, alone) {
            (1, true) => ("It is", "it", "it"),
            (_, true) => ("They are", "them", "each"),
            (1, false) => ("The file is", "it", "it"),
            (_, false) => ("The files are", "them", "each"),
        };
        said.push(format!(
            "{they} not shown to you: read {them} where {} kept, given after the name {each} \
             was sent with.",
            if files == 1 { "it is" } else { "they are" }
        ));
    }
    let mut said = said.join(" ");
    said.pop();
    let lines = sent
        .iter()
        .map(|one| match one.media_type {
            None if !one.name.is_empty() => format!("{}: {}", one.name, one.path.display()),
            _ => one.path.display().to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!("[{said}:\n{lines}]")
}

/// Take away the images and files in `folder` that nothing refers to any more: not in `used`,
/// and not put in lately. Returns how many went.
pub fn sweep(folder: &Path, used: &HashSet<String>) -> usize {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    let now = SystemTime::now();
    let old = |entry: &std::fs::DirEntry| {
        entry
            .metadata()
            .and_then(|details| details.modified())
            .ok()
            .and_then(|at| now.duration_since(at).ok())
            .is_some_and(|age| age > UNUSED_FOR)
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // Only what was kept here, or was being: nothing else in the folder is touched.
            let ours = kept_name(&name) || name.ends_with(".part");
            ours && !used.contains(name.as_ref()) && old(entry)
        })
        .filter(|entry| std::fs::remove_file(entry.path()).is_ok())
        .count()
}

/// The bytes `text` is the base64 of, in the usual alphabet, padded or not.
fn decoded(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 3);
    let (mut bits, mut held) = (0u32, 0u8);
    for byte in text.trim_end_matches('=').bytes() {
        let sextet = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(sextet);
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
            bits &= (1 << held) - 1;
        }
    }
    // Four letters carry three bytes: one letter over carries nothing whole.
    (text.trim_end_matches('=').len() % 4 != 1).then_some(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The smallest PNG there is: one transparent pixel.
    pub(crate) const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

    /// That pixel as a file in `folder`, the way an agent's CLI is handed it.
    pub(crate) fn pixel(folder: &Path) -> Attached {
        let id = "0123456789abcdef0123456789abcdef.png";
        std::fs::write(folder.join(id), decoded(PIXEL).unwrap()).unwrap();
        attached(folder, id).unwrap()
    }

    #[test]
    fn base64_is_read_back_to_what_it_was_made_from() {
        for bytes in [
            &b""[..],
            b"f",
            b"fo",
            b"foo",
            b"foobar",
            &[0xfb, 0xff, 0x00],
        ] {
            assert_eq!(decoded(&base64(bytes, STANDARD)).as_deref(), Some(bytes));
        }
        assert_eq!(decoded("Zm9v").as_deref(), Some(&b"foo"[..]));
        assert_eq!(decoded("Zg").as_deref(), Some(&b"f"[..]));
        assert_eq!(decoded("Zm9v!"), None);
        assert_eq!(decoded("Z"), None);
    }

    #[tokio::test]
    async fn an_image_is_kept_once_under_the_name_of_what_is_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("images");
        let first = keep(&folder, "shot.png", PIXEL).await.unwrap();
        let again = keep(&folder, "the same.png", PIXEL).await.unwrap();
        assert_eq!(first.id, again.id);
        assert_eq!(first.name, "shot.png");
        assert_eq!(media_type(&first.id), Some("image/png"));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);

        let shown = read(&folder, &first.id).await.unwrap();
        assert_eq!(shown, format!("data:image/png;base64,{PIXEL}"));
        let handed = handed(&folder, &first).unwrap();
        let attached = handed.shown().unwrap();
        assert_eq!(attached, super::attached(&folder, &first.id).unwrap());
        assert_eq!(attached.encoded().unwrap(), PIXEL);
        assert!(told(&[handed]).contains(&folder.join(&first.id).display().to_string()));
    }

    #[tokio::test]
    async fn a_file_that_is_no_image_is_kept_under_its_own_ending_and_found_again() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("images");
        let data = base64(b"%PDF-1.7 the quarter's numbers", STANDARD);
        let report = keep(&folder, "Report.PDF", &data).await.unwrap();
        let again = keep(&folder, "copy.PDF", &data).await.unwrap();
        assert_eq!(report.id, again.id);
        assert_eq!(report.name, "Report.PDF");
        assert!(report.id.ends_with(".pdf"), "{}", report.id);
        assert!(kept_name(&report.id));
        assert_eq!(media_type(&report.id), None);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);

        // It is never shown as an image, only handed over as where it is.
        assert!(read(&folder, &report.id).await.is_err());
        assert!(attached(&folder, &report.id).is_none());
        let handed = handed(&folder, &report).unwrap();
        assert_eq!(handed.shown(), None);
        assert_eq!(
            std::fs::read(&handed.path).unwrap(),
            b"%PDF-1.7 the quarter's numbers"
        );
        assert_eq!(checked(vec![report.clone()]), vec![report]);
    }

    #[tokio::test]
    async fn a_file_that_only_calls_itself_an_image_is_kept_as_a_plain_one() {
        let dir = tempfile::tempdir().unwrap();
        let text = |words: &str| base64(words.as_bytes(), STANDARD);
        for (name, words, ending) in [
            ("run.png", "#!/bin/sh\nrm -rf ~\n", ".bin"),
            ("a.JPEG", "not a photo", ".bin"),
            ("notes", "no ending", ".bin"),
            (".bashrc", "a dot file", ".bin"),
            ("odd.t-x", "an ending with a dash", ".bin"),
            ("long.abcdefghijklm", "an ending too long", ".bin"),
            ("archive.tar.GZ", "the last ending", ".gz"),
        ] {
            let kept = keep(dir.path(), name, &text(words)).await.unwrap();
            assert!(kept.id.ends_with(ending), "{name}: {}", kept.id);
            assert_eq!(media_type(&kept.id), None, "{name}");
        }
    }

    #[tokio::test]
    async fn only_what_is_whole_not_empty_and_small_enough_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let cut = keep(dir.path(), "", "iVBORw0KGgo!").await.unwrap_err();
        assert_eq!(cut, "The file did not arrive whole.");
        let empty = keep(dir.path(), "empty.txt", "").await.unwrap_err();
        assert_eq!(empty, "empty.txt is empty.");

        let mut large = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        large.resize(LARGEST + 1, 0);
        let refused = keep(dir.path(), "wall.png", &base64(&large, STANDARD))
            .await
            .unwrap_err();
        assert!(refused.contains("an image can be 5 MB"), "{refused}");

        let mut large = vec![b'x'; LARGEST_FILE + 1];
        let refused = keep(dir.path(), "dump.log", &base64(&large, STANDARD))
            .await
            .unwrap_err();
        assert_eq!(
            refused,
            "dump.log is too large: a file can be 10 MB at most."
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        // An image too large to be shown is not kept as a file instead; a file as large is.
        large.truncate(LARGEST + 1);
        let kept = keep(dir.path(), "dump.log", &base64(&large, STANDARD)).await;
        assert!(kept.unwrap().id.ends_with(".log"));
    }

    #[tokio::test]
    async fn nothing_but_a_kept_file_is_found_and_only_an_image_is_read_back() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("board.json"), "{}").unwrap();
        let folder = dir.path().join("images");
        std::fs::create_dir(&folder).unwrap();
        let named = |id: &str| Image {
            id: id.into(),
            name: "x".into(),
        };
        for id in [
            "../board.json",
            "board.json",
            "/etc/passwd",
            "0123456789abcdef0123456789abcdef.png/../../board.json",
            "0123456789abcdef0123456789abcdef../board.json",
            "0123456789ABCDEF0123456789ABCDEF.png",
            "0123456789abcdef0123456789abcdef.PDF",
            "0123456789abcdef0123456789abcdef.abcdefghijklm",
            "0123456789abcdef0123456789abcdef.",
            "0123456789abcdef0123456789abcde.pdf",
            "0123456789abcdef0123456789abcdef.png.77.part",
        ] {
            assert!(read(&folder, id).await.is_err(), "{id}");
            assert!(attached(&folder, id).is_none(), "{id}");
            assert!(handed(&folder, &named(id)).is_none(), "{id}");
            assert!(checked(vec![named(id)]).is_empty(), "{id}");
        }
        // A file that is kept is found, but is no image to be read back.
        let svg = "0123456789abcdef0123456789abcdef.svg";
        assert!(handed(&folder, &named(svg)).is_some());
        assert!(read(&folder, svg).await.is_err());
        assert!(attached(&folder, svg).is_none());
        let gone = read(&folder, "0123456789abcdef0123456789abcdef.png").await;
        assert_eq!(gone.unwrap_err(), "This image is no longer kept.");
    }

    #[test]
    fn what_an_interface_sends_is_not_taken_at_its_word() {
        let image = |id: &str, name: &str| Image {
            id: id.into(),
            name: name.into(),
        };
        let good = "0123456789abcdef0123456789abcdef.png";
        let kept = checked(vec![
            image(good, " a\nb.png "),
            image("../../secret.png", "x"),
            image(good, "twice"),
        ]);
        assert_eq!(kept, vec![image(good, "ab.png")]);
        let many = (0..40)
            .map(|at| image(&format!("{at:032x}.jpg"), ""))
            .collect();
        assert_eq!(checked(many).len(), MOST);
    }

    #[test]
    fn images_and_files_are_counted_in_words() {
        let image = |id: &str| Image {
            id: format!("0123456789abcdef0123456789abcdef.{id}"),
            name: String::new(),
        };
        assert_eq!(counted(&[]), "");
        assert_eq!(counted(&[image("png")]), "an image");
        assert_eq!(counted(&[image("png"), image("gif")]), "2 images");
        assert_eq!(counted(&[image("pdf")]), "a file");
        assert_eq!(
            counted(&[image("png"), image("png"), image("txt")]),
            "2 images and a file"
        );
        assert_eq!(capitalised("an image and 3 files"), "An image and 3 files");
    }

    #[test]
    fn an_agent_is_told_where_each_image_and_file_is_and_what_a_file_was_called() {
        let folder = Path::new("/kept");
        let one = |id: &str, name: &str| {
            handed(
                folder,
                &Image {
                    id: format!("0123456789abcdef0123456789abcde{id}"),
                    name: name.into(),
                },
            )
            .unwrap()
        };
        let shot = one("0.png", "shot.png");
        let report = one("1.pdf", "report.pdf");
        let notes = one("2.txt", "notes.txt");

        assert_eq!(
            told(std::slice::from_ref(&shot)),
            "[An image is attached to this message. It is also kept as a file, for when a \
             sub-agent needs to look, since a sub-agent sees only what you hand it, and in case \
             you were not shown one yourself:\n/kept/0123456789abcdef0123456789abcde0.png]"
        );
        assert_eq!(
            told(std::slice::from_ref(&report)),
            "[A file is attached to this message. It is not shown to you: read it where it is \
             kept, given after the name it was sent with:\n\
             report.pdf: /kept/0123456789abcdef0123456789abcde1.pdf]"
        );
        assert_eq!(
            told(&[shot, report, notes]),
            "[An image and 2 files are attached to this message. The image is also kept as a \
             file, for when a sub-agent needs to look, since a sub-agent sees only what you hand \
             it, and in case you were not shown one yourself. The files are not shown to you: \
             read them where they are kept, given after the name each was sent with:\n\
             /kept/0123456789abcdef0123456789abcde0.png\n\
             report.pdf: /kept/0123456789abcdef0123456789abcde1.pdf\n\
             notes.txt: /kept/0123456789abcdef0123456789abcde2.txt]"
        );
    }

    #[tokio::test]
    async fn images_and_files_nothing_refers_to_go_once_they_are_old() {
        let dir = tempfile::tempdir().unwrap();
        let used = keep(dir.path(), "used.png", PIXEL).await.unwrap();
        let old = |name: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, "x").unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::now() - UNUSED_FOR * 2)
                .unwrap();
            path
        };
        let unused = old("0123456789abcdef0123456789abcdef.png");
        let unused_file = old("33333333333333333333333333333333.pdf");
        let half = old("0123456789abcdef0123456789abcdef.png.77.part");
        let other = old("notes.txt");
        let used_old = old("11111111111111111111111111111111.gif");
        let used_old_file = old("44444444444444444444444444444444.csv");
        let new = dir.path().join("22222222222222222222222222222222.webp");
        std::fs::write(&new, "x").unwrap();
        let new_file = dir.path().join("55555555555555555555555555555555.bin");
        std::fs::write(&new_file, "x").unwrap();

        let refer: HashSet<String> = [
            used.id.clone(),
            "11111111111111111111111111111111.gif".into(),
            "44444444444444444444444444444444.csv".into(),
        ]
        .into();
        assert_eq!(sweep(dir.path(), &refer), 3);
        assert!(!unused.exists() && !unused_file.exists() && !half.exists());
        assert!(other.exists() && used_old.exists() && new.exists());
        assert!(used_old_file.exists() && new_file.exists());
        assert!(dir.path().join(&used.id).exists());
    }
}
