//! The screen itself: whether it can be reached, how large it is, and a picture of it.

use crate::picture::Whole;

#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) use x11::{capture, size, usable};

#[cfg(target_os = "macos")]
pub(crate) use mac::{capture, size, usable};

#[cfg(not(unix))]
pub(crate) use none::{capture, size, usable};

/// The screen of an X11 session, asked of the X server.
#[cfg(all(unix, not(target_os = "macos")))]
mod x11 {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, ImageFormat, ImageOrder, Screen};
    use x11rb::rust_connection::RustConnection;

    use super::Whole;

    /// `Err` when there is no screen here that can be seen and worked, saying why.
    pub(crate) fn usable() -> Result<(), String> {
        let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
        if set("WAYLAND_DISPLAY")
            || std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind == "wayland")
        {
            return Err(
                "This is a Wayland session, which lets no program see the screen or \
                        work the mouse for another. The computer can be used from an X11 \
                        session: the person chooses it where they sign in (\"Xorg\")."
                    .to_owned(),
            );
        }
        if !set("DISPLAY") {
            return Err("There is no screen here: Arbor is running without a display.".to_owned());
        }
        Ok(())
    }

    fn connect() -> Result<(RustConnection, Screen), String> {
        usable()?;
        let (connection, at) = x11rb::connect(None)
            .map_err(|error| format!("The screen could not be reached: {error}."))?;
        let screen = connection.setup().roots[at].clone();
        Ok((connection, screen))
    }

    pub(crate) fn size() -> Result<(u32, u32), String> {
        let (_, screen) = connect()?;
        Ok((
            screen.width_in_pixels.into(),
            screen.height_in_pixels.into(),
        ))
    }

    pub(crate) fn capture() -> Result<Whole, String> {
        let (connection, screen) = connect()?;
        let failed = |why: String| format!("The picture of the screen could not be taken: {why}.");
        let (width, height) = (screen.width_in_pixels, screen.height_in_pixels);
        let image = connection
            .get_image(ImageFormat::Z_PIXMAP, screen.root, 0, 0, width, height, !0)
            .map_err(|error| failed(error.to_string()))?
            .reply()
            .map_err(|error| failed(error.to_string()))?;
        let setup = connection.setup();
        let bytes = setup
            .pixmap_formats
            .iter()
            .find(|format| format.depth == image.depth)
            .map(|format| usize::from(format.bits_per_pixel) / 8)
            .filter(|bytes| (3..=4).contains(bytes))
            .ok_or_else(|| {
                failed(format!(
                    "a screen of depth {} is not understood",
                    image.depth
                ))
            })?;
        // Where each colour is in a pixel, which the screen's own visual says.
        let visual = screen
            .allowed_depths
            .iter()
            .flat_map(|depth| &depth.visuals)
            .find(|visual| visual.visual_id == image.visual)
            .ok_or_else(|| failed("the screen did not say how it keeps its colours".to_owned()))?;
        let shifts = [visual.red_mask, visual.green_mask, visual.blue_mask]
            .map(|mask| mask.trailing_zeros());
        let lowest_first = setup.image_byte_order == ImageOrder::LSB_FIRST;
        let (wide, high) = (usize::from(width), usize::from(height));
        if image.data.len() < wide * high * bytes {
            return Err(failed("it came back short".to_owned()));
        }
        let mut rgb = Vec::with_capacity(wide * high * 3);
        for pixel in image.data.chunks_exact(bytes).take(wide * high) {
            let mut whole = [0u8; 4];
            let value = if lowest_first {
                whole[..bytes].copy_from_slice(pixel);
                u32::from_le_bytes(whole)
            } else {
                whole[4 - bytes..].copy_from_slice(pixel);
                u32::from_be_bytes(whole)
            };
            rgb.extend(shifts.map(|shift| (value >> shift) as u8));
        }
        Ok(Whole {
            width: width.into(),
            height: height.into(),
            rgb,
        })
    }
}

/// The main screen of a Mac, pictured by the `screencapture` that comes with the system.
#[cfg(target_os = "macos")]
mod mac {
    use std::process::Command;

    use super::Whole;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }

    /// `Err` when the person has not allowed pictures of the screen, saying how to. Asking the
    /// system also puts Arbor in the list they have to switch it on in.
    pub(crate) fn usable() -> Result<(), String> {
        // SAFETY: both take nothing and give back a flag; they are in CoreGraphics since 10.15.
        if unsafe { CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() } {
            return Ok(());
        }
        Err(
            "Arbor may not see this Mac's screen yet. The person has to allow it: System \
             Settings, Privacy & Security, Screen & System Audio Recording, switch Arbor on, \
             then open Arbor again."
                .to_owned(),
        )
    }

    pub(crate) fn size() -> Result<(u32, u32), String> {
        capture().map(|whole| (whole.width, whole.height))
    }

    pub(crate) fn capture() -> Result<Whole, String> {
        usable()?;
        let failed = |why: String| format!("The picture of the screen could not be taken: {why}.");
        let folder = tempfile::tempdir().map_err(|error| failed(error.to_string()))?;
        let file = folder.path().join("screen.png");
        // Without a sound, the main screen only, as a PNG.
        let taken = Command::new("/usr/sbin/screencapture")
            .args(["-x", "-m", "-t", "png"])
            .arg(&file)
            .output()
            .map_err(|error| failed(error.to_string()))?;
        if !taken.status.success() {
            return Err(failed(
                String::from_utf8_lossy(&taken.stderr).trim().to_owned(),
            ));
        }
        let opened = std::fs::File::open(&file).map_err(|error| failed(error.to_string()))?;
        let mut decoder = png::Decoder::new(std::io::BufReader::new(opened));
        // Eight bits a colour, whatever the screen keeps.
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder
            .read_info()
            .map_err(|error| failed(error.to_string()))?;
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| failed("it is too large".to_owned()))?;
        let mut pixels = vec![0; size];
        let info = reader
            .next_frame(&mut pixels)
            .map_err(|error| failed(error.to_string()))?;
        pixels.truncate(info.buffer_size());
        let each = match info.color_type {
            png::ColorType::Rgb => 3,
            png::ColorType::Rgba => 4,
            png::ColorType::Grayscale => 1,
            png::ColorType::GrayscaleAlpha => 2,
            png::ColorType::Indexed => {
                return Err(failed("its colours are not understood".to_owned()));
            }
        };
        let rgb = pixels
            .chunks_exact(each)
            .flat_map(|pixel| {
                if each < 3 {
                    [pixel[0]; 3]
                } else {
                    [pixel[0], pixel[1], pixel[2]]
                }
            })
            .collect();
        Ok(Whole {
            width: info.width,
            height: info.height,
            rgb,
        })
    }
}

#[cfg(not(unix))]
mod none {
    use super::Whole;

    const NOT_HERE: &str = "Arbor can use the computer on Linux and on a Mac, and this is neither.";

    pub(crate) fn usable() -> Result<(), String> {
        Err(NOT_HERE.to_owned())
    }

    pub(crate) fn size() -> Result<(u32, u32), String> {
        Err(NOT_HERE.to_owned())
    }

    pub(crate) fn capture() -> Result<Whole, String> {
        Err(NOT_HERE.to_owned())
    }
}
