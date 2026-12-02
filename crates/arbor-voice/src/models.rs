//! The speech models there are to choose from, and fetching one.
//!
//! A model is a file of tens to hundreds of megabytes, downloaded once and kept. It is read by
//! native code, so a download is only accepted if it is exactly the file expected.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// A speech model that can be downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSpec {
    /// What settings refer to it by.
    pub id: String,
    pub label: String,
    /// What choosing it means, for the person choosing.
    pub note: String,
    /// The name it is kept under.
    pub file: String,
    pub url: String,
    pub bytes: u64,
    /// Of the whole file, in hexadecimal.
    pub sha256: String,
}

impl ModelSpec {
    /// Where this model is kept once downloaded.
    pub fn path(&self, dir: &Path) -> PathBuf {
        dir.join(&self.file)
    }

    /// Whether it has been downloaded. A file of the wrong size is a download that was cut
    /// short, not a model.
    pub fn installed(&self, dir: &Path) -> bool {
        self.path(dir)
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() == self.bytes)
    }
}

/// The models offered: OpenAI's Whisper, in the compact form `whisper.cpp` reads, from that
/// project's own repository. English only, which is both smaller and more accurate than the
/// models for every language at once.
pub fn catalogue() -> Vec<ModelSpec> {
    let model =
        |id: &str, label: &str, note: &str, file: &str, bytes: u64, sha256: &str| ModelSpec {
            id: id.to_owned(),
            label: label.to_owned(),
            note: note.to_owned(),
            file: file.to_owned(),
            url: format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{file}"),
            bytes,
            sha256: sha256.to_owned(),
        };
    vec![
        model(
            "small.en",
            "Accurate",
            "Gets technical words and names right. Takes a few seconds a sentence, longer on \
             older computers.",
            "ggml-small.en-q5_1.bin",
            190_098_681,
            "bfdff4894dcb76bbf647d56263ea2a96645423f1669176f4844a1bf8e478ad30",
        ),
        model(
            "base.en",
            "Fast",
            "Quicker, and a third of the download, but it mishears more, most of all technical \
             words. For computers the accurate one is too slow on.",
            "ggml-base.en-q5_1.bin",
            59_721_011,
            "4baf70dd0d7c4247ba2b81fafd9c01005ac77c2f9ef064e00dcf195d0e2fdd2f",
        ),
    ]
}

/// How often `progress` is told how far a download has got.
const PROGRESS_EVERY: Duration = Duration::from_millis(200);

/// Download `model` into `dir`, telling `progress` how many bytes have arrived as it goes.
/// Returns where it was put. Nothing is left behind unless the whole file arrived and is
/// exactly the one expected.
pub fn download(
    model: &ModelSpec,
    dir: &Path,
    mut progress: impl FnMut(u64),
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("The folder {} could not be made: {error}.", dir.display()))?;
    let partial = dir.join(format!("{}.part", model.file));
    let outcome = fetch(model, &partial, &mut progress);
    let path = model.path(dir);
    let outcome = outcome.and_then(|()| {
        std::fs::rename(&partial, &path)
            .map_err(|error| format!("The speech model could not be saved: {error}."))
    });
    if outcome.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    outcome.map(|()| path)
}

fn fetch(model: &ModelSpec, partial: &Path, progress: &mut impl FnMut(u64)) -> Result<(), String> {
    let failed = |what: &dyn std::fmt::Display| {
        format!(
            "The speech model could not be downloaded: {what}. Check your connection and try again."
        )
    };
    // The system's own certificates and proxy settings, so this works wherever a browser does.
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_connect(Some(Duration::from_secs(30)))
        .build()
        .into();
    let response = agent.get(&model.url).call().map_err(|e| failed(&e))?;
    let mut body = response.into_body().into_reader();
    let mut file = std::fs::File::create(partial)
        .map_err(|error| format!("The speech model could not be saved: {error}."))?;

    let mut hasher = Sha256::new();
    let mut received = 0u64;
    let mut told = Instant::now();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = body.read(&mut buffer).map_err(|e| failed(&e))?;
        if read == 0 {
            break;
        }
        received += read as u64;
        if received > model.bytes {
            return Err(failed(&"more arrived than the model is long"));
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])
            .map_err(|error| format!("The speech model could not be saved: {error}."))?;
        if told.elapsed() >= PROGRESS_EVERY {
            told = Instant::now();
            progress(received);
        }
    }
    file.flush()
        .map_err(|error| format!("The speech model could not be saved: {error}."))?;
    progress(received);

    if received != model.bytes {
        return Err(failed(&format!(
            "only {received} of {} bytes arrived",
            model.bytes
        )));
    }
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if digest != model.sha256 {
        return Err(
            "The speech model that arrived is not the one expected, so it was thrown away. \
             Try again; if it keeps happening, something is interfering with the download."
                .to_owned(),
        );
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    /// Serve `body` once to every request, on a port of this machine. Returns the URL.
    pub(crate) fn serve(status: &'static str, body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.bin", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while request.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        url
    }

    pub(crate) fn sha256(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// A model that is really `content`, served from this machine.
    pub(crate) fn fake_model(content: &[u8]) -> ModelSpec {
        ModelSpec {
            id: "test".into(),
            label: "Test".into(),
            note: String::new(),
            file: "test-model.bin".into(),
            url: serve("200 OK", content.to_vec()),
            bytes: content.len() as u64,
            sha256: sha256(content),
        }
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(|entry| {
                        Some(entry.ok()?.file_name().to_string_lossy().into_owned())
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn a_model_is_downloaded_checked_and_kept() {
        let content: Vec<u8> = (0..300_000u32).map(|n| (n % 251) as u8).collect();
        let model = fake_model(&content);
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        assert!(!model.installed(&models));

        let mut reported = Vec::new();
        let path = download(&model, &models, |bytes| reported.push(bytes)).unwrap();
        assert_eq!(path, models.join("test-model.bin"));
        assert_eq!(std::fs::read(&path).unwrap(), content);
        assert!(model.installed(&models));
        assert_eq!(reported.last(), Some(&(content.len() as u64)));
        assert_eq!(
            leftovers(&models),
            ["test-model.bin"],
            "no partial file remains"
        );
    }

    #[test]
    fn a_download_that_is_not_the_expected_file_is_thrown_away() {
        let dir = tempfile::tempdir().unwrap();

        // The right length, the wrong content: what tampering or a swapped file looks like.
        let mut tampered = fake_model(b"exactly these bytes");
        tampered.sha256 = sha256(b"exactly other bytes");
        let error = download(&tampered, dir.path(), |_| {}).unwrap_err();
        assert!(error.contains("not the one expected"), "{error}");

        // Cut short, as when a connection drops or a login page is served instead.
        let mut short = fake_model(b"a few bytes");
        short.bytes = 5_000;
        let error = download(&short, dir.path(), |_| {}).unwrap_err();
        assert!(error.contains("only 11 of 5000 bytes arrived"), "{error}");

        // And longer than it should be, which is stopped as soon as it is known.
        let mut long = fake_model(&[7u8; 200_000]);
        long.bytes = 1_000;
        let error = download(&long, dir.path(), |_| {}).unwrap_err();
        assert!(error.contains("more arrived"), "{error}");

        assert!(
            leftovers(dir.path()).is_empty(),
            "{:?}",
            leftovers(dir.path())
        );
        assert!(!tampered.installed(dir.path()));
    }

    #[test]
    fn a_server_that_refuses_is_reported_as_a_failed_download() {
        let dir = tempfile::tempdir().unwrap();
        let mut model = fake_model(b"x");
        model.url = serve("404 Not Found", b"no such file".to_vec());
        let error = download(&model, dir.path(), |_| {}).unwrap_err();
        assert!(
            error.starts_with("The speech model could not be downloaded"),
            "{error}"
        );
        assert!(leftovers(dir.path()).is_empty());

        model.url = "http://127.0.0.1:1/unreachable".into();
        assert!(download(&model, dir.path(), |_| {}).is_err());
    }

    #[test]
    fn a_file_of_the_wrong_size_does_not_count_as_installed() {
        let dir = tempfile::tempdir().unwrap();
        let model = &catalogue()[0];
        std::fs::write(model.path(dir.path()), b"cut short").unwrap();
        assert!(!model.installed(dir.path()));
    }

    #[test]
    fn the_catalogue_is_well_formed() {
        let models = catalogue();
        assert_eq!(models[0].id, "small.en", "the default comes first");
        for model in &models {
            assert_eq!(model.sha256.len(), 64, "{}", model.id);
            assert!(model.url.starts_with("https://") && model.url.ends_with(&model.file));
            assert!(model.bytes > 10_000_000);
        }
    }
}
