//! Images brought in from outside the window: a file dragged out of a file manager, a
//! screenshot on the clipboard, files copied in a file manager. Where the window is handed
//! these itself the interface takes them from it; on Linux it is told only that something
//! was pasted or where a dropped file is, so they are fetched here.

use std::path::Path;

use tauri::ipc::Response;

/// The largest file read, in bytes. The interface makes a large image smaller before it is
/// kept, so this is well over what is kept.
const LARGEST: u64 = 40 * 1024 * 1024;

/// How the names of image files end.
const ENDINGS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "avif"];

/// Whether `path` is called as an image file is.
fn named_as_image(path: &Path) -> bool {
    path.extension()
        .and_then(|ending| ending.to_str())
        .is_some_and(|ending| {
            ENDINGS
                .iter()
                .any(|known| ending.eq_ignore_ascii_case(known))
        })
}

/// What is in the image file at `path`: one that was dropped on the window, or copied.
#[tauri::command]
pub async fn read_image_file(path: String) -> Result<Response, String> {
    let file = Path::new(&path);
    let name = file
        .file_name()
        .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
    if !file.is_absolute() || !named_as_image(file) {
        return Err(format!("{name} is not an image."));
    }
    let unread = || format!("{name} could not be read.");
    let size = std::fs::metadata(file).map_err(|_| unread())?.len();
    if size > LARGEST {
        return Err(format!(
            "{name} is too large: an image can be 40 MB at most."
        ));
    }
    std::fs::read(file).map(Response::new).map_err(|_| unread())
}

/// The image on the clipboard, as a PNG. Nothing if there is none, or the window is handed
/// pasted images itself.
#[tauri::command]
pub async fn clipboard_image(app: tauri::AppHandle) -> Result<Response, String> {
    Ok(Response::new(clipboard::image(&app).await))
}

/// The files on the clipboard, as copied in a file manager, by their paths.
#[tauri::command]
pub async fn clipboard_files(app: tauri::AppHandle) -> Result<Vec<String>, String> {
    Ok(clipboard::files(&app).await)
}

#[cfg(target_os = "linux")]
mod clipboard {
    use gtk::gdk;
    use tokio::sync::oneshot;

    /// Ask the clipboard for something, which GTK allows only where the window is run.
    async fn asked<T: Send + Default + 'static>(
        app: &tauri::AppHandle,
        ask: impl FnOnce(gtk::Clipboard, oneshot::Sender<T>) + Send + 'static,
    ) -> T {
        let (answer, answered) = oneshot::channel();
        let sent = app.run_on_main_thread(move || {
            ask(gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD), answer);
        });
        match sent {
            Ok(()) => answered.await.unwrap_or_default(),
            Err(_) => T::default(),
        }
    }

    pub async fn image(app: &tauri::AppHandle) -> Vec<u8> {
        asked(app, |clipboard, answer| {
            clipboard.request_image(move |_, image| {
                let png = image.and_then(|image| image.save_to_bufferv("png", &[]).ok());
                let _ = answer.send(png.unwrap_or_default());
            });
        })
        .await
    }

    pub async fn files(app: &tauri::AppHandle) -> Vec<String> {
        asked(app, |clipboard, answer| {
            clipboard.request_uris(move |_, addresses| {
                let paths = addresses
                    .iter()
                    .filter_map(|address| gtk::glib::filename_from_uri(address).ok())
                    .map(|(path, _)| path.to_string_lossy().into_owned())
                    .collect();
                let _ = answer.send(paths);
            });
        })
        .await
    }
}

#[cfg(not(target_os = "linux"))]
mod clipboard {
    pub async fn image(_: &tauri::AppHandle) -> Vec<u8> {
        Vec::new()
    }

    pub async fn files(_: &tauri::AppHandle) -> Vec<String> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_called_as_images_are_read() {
        assert!(named_as_image(Path::new("/home/someone/Shot 1.PNG")));
        assert!(named_as_image(Path::new("/tmp/a.jpeg")));
        assert!(!named_as_image(Path::new("/home/someone/.ssh/id_ed25519")));
        assert!(!named_as_image(Path::new("/tmp/png")));
    }

    #[test]
    fn a_path_that_is_no_image_file_is_refused() {
        let refused =
            |path: &str| tauri::async_runtime::block_on(read_image_file(path.to_owned())).is_err();
        assert!(refused("/etc/passwd"));
        assert!(refused("shot.png"));
        assert!(refused("/nowhere/at/all.png"));
    }
}
