//! The pictures in a file that is not one: the pages of a PDF, each drawn as an image, and the
//! images put into a document, a deck of slides or a spreadsheet.
//!
//! An agent told only where such a file is reads the words out of it, if it can read it at
//! all, and never sees a design, a chart or a photograph in it. So when one is kept, its
//! pictures are made here, to be kept beside it and shown to the agent as any image is.
//!
//! A PDF is drawn by this program itself, so nothing else has to be on the machine. The other
//! kinds are archives with their pictures in them as files, which are taken out as they are:
//! Word, PowerPoint and Excel files, the OpenDocument ones, Keynote, Pages and Numbers, EPUB.
//! Their pages are not drawn, only the pictures placed on them found.

use std::io::{Cursor, Read};
use std::time::{Duration, Instant};

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

/// The most pictures made of one file. A long document is not drawn to its end.
pub const MOST: usize = 40;

/// How long is spent making the pictures of one file before it is left as it is. The person
/// is waiting to send what they wrote.
pub const LONGEST: Duration = Duration::from_secs(45);

/// How long is spent drawing pages before those drawn so far are what there is.
const DRAWING: Duration = Duration::from_secs(20);

/// The longer side of a drawn page, in pixels. A model looks at no more than about this.
const LONGER_SIDE: f32 = 1568.0;

/// How much larger than its own size a small page is drawn at most.
const MOST_ENLARGED: f32 = 4.0;

/// The largest picture kept, in bytes: what the providers take.
const LARGEST: usize = crate::images::LARGEST;

/// The smallest picture taken out of a document, in bytes. Anything less is a bullet or a
/// rule, not something to look at.
const SMALLEST: usize = 1024;

/// The most files looked at in an archive, and the most read of it in all, so that one made
/// to be endless is not read to its end.
const MOST_ENTRIES: usize = 5000;
const MOST_READ: usize = 200 * 1024 * 1024;

/// The pictures made of a file.
#[derive(Debug, Default)]
pub struct Made {
    /// How many pages the file has, if the pictures are its pages, which may be more than
    /// were drawn.
    pub pages: Option<usize>,
    /// Each picture, in order: the ending its kind of image is kept under, and what is in it.
    pub pictures: Vec<(&'static str, Vec<u8>)>,
}

/// The pictures in the file with `bytes` in it. `None` if it is not of a kind that has any,
/// could not be read, or has none. This can take seconds, and is not to be run where others
/// are waiting.
pub fn made(bytes: &[u8]) -> Option<Made> {
    let made = if is_pdf(bytes) {
        pages(bytes)
    } else if bytes.starts_with(b"PK\x03\x04") {
        placed(bytes)
    } else {
        None
    }?;
    (!made.pictures.is_empty()).then_some(made)
}

/// Whether `bytes` is a PDF. One may have a little before where it says so.
fn is_pdf(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(1024)]
        .windows(5)
        .any(|part| part == b"%PDF-")
}

/// The pages of the PDF `bytes`, each drawn as a PNG on white.
fn pages(bytes: &[u8]) -> Option<Made> {
    // A file that is not what its drawing expects must not take Arbor down with it.
    std::panic::catch_unwind(|| {
        let pdf = Pdf::new(bytes.to_vec()).ok()?;
        let pages = pdf.pages();
        let cache = RenderCache::new();
        let interpreting = InterpreterSettings::default();
        let began = Instant::now();
        let mut pictures = Vec::new();
        for page in pages.iter().take(MOST) {
            if began.elapsed() > DRAWING {
                break;
            }
            let (width, height) = page.render_dimensions();
            let longer = width.max(height);
            if !(longer.is_finite() && width.min(height) >= 1.0) {
                continue;
            }
            let mut scale = (LONGER_SIDE / longer).min(MOST_ENLARGED);
            // A page that is a photograph can be too large a file at its full size.
            for _ in 0..4 {
                let drawn = render(
                    page,
                    &cache,
                    &interpreting,
                    &RenderSettings::default(),
                    &PixmapSettings {
                        x_scale: scale,
                        y_scale: scale,
                        bg_color: WHITE,
                    },
                );
                match drawn.into_png() {
                    Ok(png) if png.len() <= LARGEST => {
                        pictures.push(("png", png));
                        break;
                    }
                    Ok(_) => scale *= 0.7,
                    Err(_) => break,
                }
            }
        }
        Some(Made {
            pages: Some(pages.len()),
            pictures,
        })
    })
    .ok()
    .flatten()
}

/// The images placed in the document `bytes`, which is an archive of its parts, in the order
/// their names put them.
fn placed(bytes: &[u8]) -> Option<Made> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut found: Vec<(String, &'static str, Vec<u8>)> = Vec::new();
    let mut read = 0;
    for at in 0..archive.len().min(MOST_ENTRIES) {
        let Ok(part) = archive.by_index(at) else {
            continue;
        };
        let Ok(name) = part.name().map(|name| name.into_owned()) else {
            continue;
        };
        // A small picture shown in place of the whole document says nothing the rest does not.
        if !named_as_image(&name) || name.to_ascii_lowercase().contains("thumbnail") {
            continue;
        }
        let mut inside = Vec::new();
        if part
            .take(LARGEST as u64 + 1)
            .read_to_end(&mut inside)
            .is_err()
        {
            continue;
        }
        read += inside.len();
        if read > MOST_READ {
            break;
        }
        let Some(kind) = kind_of(&inside) else {
            continue;
        };
        if (SMALLEST..=LARGEST).contains(&inside.len())
            && !found.iter().any(|(_, _, other)| *other == inside)
        {
            found.push((name, kind, inside));
        }
    }
    found.sort_by_cached_key(|(name, _, _)| in_order(name));
    found.truncate(MOST);
    Some(Made {
        pages: None,
        pictures: found
            .into_iter()
            .map(|(_, kind, inside)| (kind, inside))
            .collect(),
    })
}

/// Whether a part of a document is called as an image agents can be shown is.
fn named_as_image(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp"]
        .iter()
        .any(|ending| name.rsplit_once('.').is_some_and(|(_, has)| has == *ending))
}

/// The kind of image `bytes` is, of those agents can be shown, by the ending it is kept under.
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

/// What `name` is put in order by: its letters, with each number in it by how much it is, so
/// that `image2` comes before `image10`.
fn in_order(name: &str) -> Vec<(String, u64)> {
    let mut parts = Vec::new();
    let mut letters = String::new();
    let mut digits = String::new();
    for letter in name.chars() {
        if letter.is_ascii_digit() {
            digits.push(letter);
        } else {
            if !digits.is_empty() {
                parts.push((
                    std::mem::take(&mut letters),
                    digits.parse().unwrap_or(u64::MAX),
                ));
                digits.clear();
            }
            letters.push(letter);
        }
    }
    parts.push((letters, digits.parse().unwrap_or(0)));
    parts
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;

    use super::*;

    /// A PDF of so many pages, each with a square drawn on it.
    pub(crate) fn pdf(pages: usize) -> Vec<u8> {
        let drawn = "1 0 0 rg 20 20 60 60 re f";
        let kids = (0..pages)
            .map(|page| format!("{} 0 R", 4 + page))
            .collect::<Vec<_>>()
            .join(" ");
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            format!("<< /Type /Pages /Kids [{kids}] /Count {pages} >>"),
            format!("<< /Length {} >>\nstream\n{drawn}\nendstream", drawn.len()),
        ];
        objects.extend((0..pages).map(|_| {
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 3 0 R >>".to_owned()
        }));
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut starts = Vec::new();
        for (at, object) in objects.iter().enumerate() {
            starts.push(out.len());
            out.extend(format!("{} 0 obj\n{object}\nendobj\n", at + 1).bytes());
        }
        let table = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
        for start in starts {
            out.extend(format!("{start:010} 00000 n \n").bytes());
        }
        out.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n",
                objects.len() + 1
            )
            .bytes(),
        );
        out
    }

    /// An image of a kind, long enough to be worth looking at.
    fn image(begins: &[u8], fill: u8) -> Vec<u8> {
        let mut bytes = begins.to_vec();
        bytes.resize(SMALLEST + 10, fill);
        bytes
    }

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

    /// A document as an archive with `parts` in it.
    pub(crate) fn archive(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, inside) in parts {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(inside).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    /// A Word document with two pictures in it.
    pub(crate) fn document() -> Vec<u8> {
        archive(&[
            ("word/document.xml", b"<w:document/>"),
            ("word/media/image1.png", &image(PNG, 1)),
            ("word/media/image2.jpg", &image(&[0xff, 0xd8, 0xff], 2)),
        ])
    }

    #[test]
    fn each_page_of_a_pdf_is_drawn_as_a_picture() {
        let made = made(&pdf(3)).unwrap();
        assert_eq!(made.pages, Some(3));
        assert_eq!(made.pictures.len(), 3);
        for (ending, png) in &made.pictures {
            assert_eq!(*ending, "png");
            assert!(png.starts_with(PNG));
            // Twice as wide as it is high, as the page is, and a small page made larger.
            assert_eq!(&png[16..24], &[0, 0, 0x03, 0x20, 0, 0, 0x01, 0x90]);
        }
    }

    #[test]
    fn a_long_pdf_is_drawn_only_so_far_and_says_how_long_it_is() {
        let made = made(&pdf(MOST + 5)).unwrap();
        assert_eq!(made.pages, Some(MOST + 5));
        assert_eq!(made.pictures.len(), MOST);
    }

    #[test]
    fn the_pictures_placed_in_a_document_are_taken_out_in_order() {
        let small = image(PNG, 9)[..SMALLEST - 1].to_vec();
        let made = made(&archive(&[
            ("ppt/media/image10.png", &image(PNG, 10)),
            ("ppt/media/image2.gif", &image(b"GIF89a", 2)),
            ("ppt/media/image3.png", &image(PNG, 2 + 8)),
            ("ppt/media/image1.jpeg", &image(&[0xff, 0xd8, 0xff], 1)),
            ("ppt/media/bullet.png", &small),
            (
                "ppt/media/image4.png",
                b"not one, whatever it is called, and long enough",
            ),
            ("ppt/media/drawing.emf", &image(PNG, 4)),
            ("docProps/thumbnail.jpeg", &image(&[0xff, 0xd8, 0xff], 5)),
            ("ppt/slides/slide1.xml", b"<p:sld/>"),
        ]))
        .unwrap();
        assert_eq!(made.pages, None);
        let kinds: Vec<_> = made.pictures.iter().map(|(kind, _)| *kind).collect();
        // The same picture placed twice is there once.
        assert_eq!(kinds, ["jpg", "gif", "png"]);
        assert_eq!(made.pictures[2].1, image(PNG, 10));
    }

    #[test]
    fn a_file_with_no_pictures_in_it_has_none_made() {
        assert!(made(b"Only words.").is_none());
        assert!(made(b"%PDF-1.7\nnot one after all").is_none());
        assert!(made(b"PK\x03\x04 nor this").is_none());
        assert!(made(&archive(&[("word/document.xml", b"<w:document/>")])).is_none());
        assert!(made(&pdf(0)).is_none());
    }
}
