//! The images a person puts in with what they say: a screenshot of what is wrong, a drawing of
//! what is wanted.
//!
//! Each is kept as a file in a folder beside the board, named by what is in it, so the same
//! image put in twice is kept once. What a feature's brief, a message and a terminal carry is
//! an [`Image`]: that name, and what the person called the file. An agent is shown the image
//! itself, in whatever form its CLI takes one, and is told where the file is, so that it can
//! point a sub-agent at it.
//!
//! Only images are kept, only of the kinds every provider takes, and only up to the size they
//! take, so this is no way to write whatever one likes onto the machine, nor to read it back.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::oauth::{STANDARD, base64};

/// The largest image kept, in bytes. The providers refuse one any larger.
pub const LARGEST: usize = 5 * 1024 * 1024;

/// The most images that go with one message or one brief.
pub const MOST: usize = 12;

/// How long an image nothing refers to is left alone. One just put in belongs to a message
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

/// An image that is kept.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Image {
    /// The name of its file in the folder images are kept in.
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

/// Where images are kept, for a board kept at `store`.
pub fn folder(store: &Path) -> PathBuf {
    store.with_file_name("images")
}

/// What kind of image `id` names, if it is a name [`keep`] could have given: nothing else is
/// ever looked for in the folder.
pub fn media_type(id: &str) -> Option<&'static str> {
    let (hash, ending) = id.split_once('.')?;
    let named = hash.len() == 32 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    KINDS
        .iter()
        .find(|(known, _)| named && *known == ending)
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

/// `images` without what cannot be one, or is there twice, and no more than go with one
/// message. What an interface sends is not taken at its word.
pub fn checked(images: Vec<Image>) -> Vec<Image> {
    let mut seen = HashSet::new();
    images
        .into_iter()
        .filter(|image| media_type(&image.id).is_some() && seen.insert(image.id.clone()))
        .take(MOST)
        .map(|image| Image {
            name: tidy(&image.name),
            id: image.id,
        })
        .collect()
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

/// Keep the image `data`, given in base64, in `folder`. `name` is what the person's file was
/// called. The error is a sentence for the person.
pub async fn keep(folder: &Path, name: &str, data: &str) -> Result<Image, String> {
    let shown = match tidy(name) {
        name if name.is_empty() => "The image".to_owned(),
        name => name,
    };
    // Base64 is four letters for every three bytes.
    if data.len() / 4 * 3 > LARGEST + 3 {
        return Err(format!(
            "{shown} is too large: an image can be 5 MB at most."
        ));
    }
    let bytes = decoded(data).ok_or_else(|| format!("{shown} did not arrive whole."))?;
    if bytes.len() > LARGEST {
        return Err(format!(
            "{shown} is too large: an image can be 5 MB at most."
        ));
    }
    let Some(ending) = kind_of(&bytes) else {
        return Err(format!(
            "{shown} is not an image agents can be shown. PNG, JPEG, GIF and WebP are."
        ));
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
    // What a person shows an agent is theirs alone, like the rest of what is kept.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700));
    }
    // Written beside and moved into place, so a file by this name is always a whole image.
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

/// The image `id` in `folder` as a `data:` address an interface can show. The error is a
/// sentence for the person.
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

/// What an agent is told along with images it is sent: that there are some, and where each is
/// as a file. Its sub-agents are not shown what it is shown, and a file is how one of them
/// gets to look.
pub fn told(images: &[Attached]) -> String {
    let paths = images
        .iter()
        .map(|image| image.path.display().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let (these, they, files) = match images.len() {
        1 => ("An image is", "It is", "a file"),
        _ => ("Images are", "They are", "files, in the order shown"),
    };
    format!(
        "[{these} attached to this message. {they} also kept as {files}, for when a sub-agent \
         needs to look, since a sub-agent sees only what you hand it, and in case you were not \
         shown one yourself:\n{paths}]"
    )
}

/// Take away the images in `folder` that nothing refers to any more: not in `used`, and not
/// put in lately. Returns how many went.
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
            let ours = media_type(&name).is_some() || name.ends_with(".part");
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
        let handed = attached(&folder, &first.id).unwrap();
        assert_eq!(handed.encoded().unwrap(), PIXEL);
        assert!(told(&[handed]).contains(&folder.join(&first.id).display().to_string()));
    }

    #[tokio::test]
    async fn only_images_are_kept_and_only_ones_small_enough() {
        let dir = tempfile::tempdir().unwrap();
        let text = base64(b"#!/bin/sh\nrm -rf ~\n", STANDARD);
        let refused = keep(dir.path(), "run.png", &text).await.unwrap_err();
        assert!(refused.contains("run.png is not an image"), "{refused}");
        let cut = keep(dir.path(), "", "iVBORw0KGgo!").await.unwrap_err();
        assert_eq!(cut, "The image did not arrive whole.");
        let mut large = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        large.resize(LARGEST + 1, 0);
        let refused = keep(dir.path(), "wall.png", &base64(&large, STANDARD))
            .await
            .unwrap_err();
        assert!(refused.contains("too large"), "{refused}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn nothing_but_a_kept_image_is_read_back() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("board.json"), "{}").unwrap();
        let folder = dir.path().join("images");
        std::fs::create_dir(&folder).unwrap();
        for id in [
            "../board.json",
            "board.json",
            "/etc/passwd",
            "0123456789abcdef0123456789abcdef.svg",
            "0123456789abcdef0123456789abcdef.png/../../board.json",
            "0123456789ABCDEF0123456789ABCDEF.png",
        ] {
            assert!(read(&folder, id).await.is_err(), "{id}");
            assert!(attached(&folder, id).is_none(), "{id}");
        }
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

    #[tokio::test]
    async fn images_nothing_refers_to_go_once_they_are_old() {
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
        let half = old("0123456789abcdef0123456789abcdef.png.77.part");
        let other = old("notes.txt");
        let used_old = old("11111111111111111111111111111111.gif");
        let new = dir.path().join("22222222222222222222222222222222.webp");
        std::fs::write(&new, "x").unwrap();

        let refer: HashSet<String> = [
            used.id.clone(),
            "11111111111111111111111111111111.gif".into(),
        ]
        .into();
        assert_eq!(sweep(dir.path(), &refer), 2);
        assert!(!unused.exists() && !half.exists());
        assert!(other.exists() && used_old.exists() && new.exists());
        assert!(dir.path().join(&used.id).exists());
    }
}
