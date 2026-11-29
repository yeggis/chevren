//! Whisper model catalog and downloader.
//!
//! Models are ggml files from the `ggerganov/whisper.cpp` Hugging Face repo, stored in
//! `<data_dir>/models/`. Downloads stream to `<file>.part`, resume with an HTTP Range
//! request, are SHA-256 verified and renamed into place atomically.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::messages;

/// Name of the model used when none is given.
pub const DEFAULT_MODEL: &str = "large-v3-turbo-q5_0";

const BASE_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelInfo {
    pub name: &'static str,
    pub file: &'static str,
    pub sha256: &'static str,
    pub size: u64,
}

// SHA-256 and size values come from Hugging Face's file metadata:
// https://huggingface.co/api/models/ggerganov/whisper.cpp/tree/main (`lfs.oid` and `lfs.size`),
// fetched 2026-11-29.
pub const CATALOG: &[ModelInfo] = &[
    ModelInfo {
        name: "tiny",
        file: "ggml-tiny.bin",
        sha256: "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21",
        size: 77_691_713,
    },
    ModelInfo {
        name: "base",
        file: "ggml-base.bin",
        sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
        size: 147_951_465,
    },
    ModelInfo {
        name: "small",
        file: "ggml-small.bin",
        sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        size: 487_601_967,
    },
    ModelInfo {
        name: "small-q5_1",
        file: "ggml-small-q5_1.bin",
        sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
        size: 190_085_487,
    },
    ModelInfo {
        name: "medium",
        file: "ggml-medium.bin",
        sha256: "6c14d5adee5f86394037b4e4e8b59f1673b6cee10e3cf0b11bbdbee79c156208",
        size: 1_533_763_059,
    },
    ModelInfo {
        name: "large-v3-turbo",
        file: "ggml-large-v3-turbo.bin",
        sha256: "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
        size: 1_624_555_275,
    },
    ModelInfo {
        name: "large-v3-turbo-q5_0",
        file: "ggml-large-v3-turbo-q5_0.bin",
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        size: 574_041_195,
    },
];

#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("{}", messages::err_model_unknown(.0))]
    Unknown(String),
    #[error("{}", messages::err_model_missing(.0))]
    Missing(String),
    #[error("{}", messages::err_model_declined(.0))]
    Declined(String),
    #[error("{}", messages::err_model_sha(.0))]
    ShaMismatch(String),
    #[error("{}", messages::err_model_http(.0))]
    Http(String),
    #[error("{}", messages::err_model_io(.0))]
    Io(String),
}

impl From<std::io::Error> for ModelError {
    fn from(e: std::io::Error) -> Self {
        ModelError::Io(e.to_string())
    }
}

pub fn lookup(name: &str) -> Result<&'static ModelInfo, ModelError> {
    CATALOG
        .iter()
        .find(|m| m.name == name)
        .ok_or_else(|| ModelError::Unknown(name.to_string()))
}

pub fn models_dir() -> PathBuf {
    match directories::ProjectDirs::from("", "", "chevren") {
        Some(d) => d.data_dir().join("models"),
        None => PathBuf::from("models"),
    }
}

pub fn model_path_in(dir: &Path, info: &ModelInfo) -> PathBuf {
    dir.join(info.file)
}

pub fn is_installed_in(dir: &Path, info: &ModelInfo) -> bool {
    std::fs::metadata(model_path_in(dir, info))
        .map(|m| m.is_file())
        .unwrap_or(false)
}

fn human_size(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1000.0)
    } else {
        format!("{mb:.0} MB")
    }
}

/// One line per catalog entry: `name`, size, installed status (tab separated).
pub fn format_list(dir: &Path) -> String {
    let mut out = String::new();
    for m in CATALOG {
        let status = if is_installed_in(dir, m) {
            messages::MODEL_INSTALLED
        } else {
            messages::MODEL_NOT_INSTALLED
        };
        let star = if m.name == DEFAULT_MODEL { " *" } else { "" };
        out.push_str(&format!(
            "{}{}\t{}\t{}\n",
            m.name,
            star,
            human_size(m.size),
            status
        ));
    }
    out
}

/// Download `info` into `dir` from `base_url`. Resumes `<file>.part`, verifies SHA-256.
pub async fn download_from(
    base_url: &str,
    dir: &Path,
    info: &ModelInfo,
    progress: bool,
) -> Result<PathBuf, ModelError> {
    tokio::fs::create_dir_all(dir).await?;
    let dest = model_path_in(dir, info);
    let part = dir.join(format!("{}.part", info.file));
    let url = format!("{}/{}", base_url.trim_end_matches('/'), info.file);

    let mut have = tokio::fs::metadata(&part)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    let client = reqwest::Client::new();
    let mut req = client.get(&url);
    if have > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let mut resp = req
        .send()
        .await
        .map_err(|e| ModelError::Http(e.to_string()))?;
    let status = resp.status();
    let mut file = if have > 0 && status == reqwest::StatusCode::PARTIAL_CONTENT {
        tokio::fs::OpenOptions::new()
            .append(true)
            .open(&part)
            .await?
    } else if status.is_success() {
        have = 0; // server ignored the Range header: start over
        tokio::fs::File::create(&part).await?
    } else if have > 0 && status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        // The .part is stale or already complete: verify it as is.
        tokio::fs::OpenOptions::new()
            .append(true)
            .open(&part)
            .await?
    } else {
        return Err(ModelError::Http(format!("HTTP {status}")));
    };

    let started = std::time::Instant::now();
    let mut done = have;
    let mut last_print = std::time::Instant::now();
    if status.is_success() {
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| ModelError::Http(e.to_string()))?
        {
            file.write_all(&chunk).await?;
            done += chunk.len() as u64;
            if progress && last_print.elapsed().as_millis() >= 250 {
                last_print = std::time::Instant::now();
                eprint!("\r{}", messages::model_progress(info.name, done, info.size));
            }
        }
    }
    file.flush().await?;
    drop(file);
    if progress {
        eprintln!(
            "\r{} ({:.0} s)",
            messages::model_progress(info.name, done, info.size),
            started.elapsed().as_secs_f32()
        );
    }

    let digest = sha256_file(&part).await?;
    if digest != info.sha256 {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(ModelError::ShaMismatch(info.name.to_string()));
    }
    tokio::fs::rename(&part, &dest).await?;
    Ok(dest)
}

async fn sha256_file(path: &Path) -> Result<String, ModelError> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<String, std::io::Error> {
        use std::io::Read;
        let mut f = std::fs::File::open(path)?;
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
        }
        Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
    })
    .await
    .map_err(|e| ModelError::Io(e.to_string()))?
    .map_err(ModelError::from)
}

/// Download from the official repo into the default models directory.
pub async fn download(name: &str) -> Result<PathBuf, ModelError> {
    let info = lookup(name)?;
    download_from(BASE_URL, &models_dir(), info, true).await
}

/// Path of the installed model, asking to download it when missing and `interactive`.
pub async fn ensure_model(name: &str, interactive: bool) -> Result<PathBuf, ModelError> {
    ensure_model_in(BASE_URL, &models_dir(), name, interactive, &mut StdinAnswer).await
}

/// Source of the y/N answer (stdin in production, scripted in tests).
pub trait Answer {
    fn confirm(&mut self, question: &str) -> bool;
}

struct StdinAnswer;

impl Answer for StdinAnswer {
    fn confirm(&mut self, question: &str) -> bool {
        eprint!("{question} ");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line).is_err() {
            return false;
        }
        matches!(
            line.trim().to_lowercase().as_str(),
            "y" | "yes" | "e" | "evet"
        )
    }
}

pub async fn ensure_model_in(
    base_url: &str,
    dir: &Path,
    name: &str,
    interactive: bool,
    answer: &mut dyn Answer,
) -> Result<PathBuf, ModelError> {
    let info = lookup(name)?;
    if is_installed_in(dir, info) {
        return Ok(model_path_in(dir, info));
    }
    if !interactive {
        return Err(ModelError::Missing(name.to_string()));
    }
    if !answer.confirm(&messages::model_ask_download(name, &human_size(info.size))) {
        return Err(ModelError::Declined(name.to_string()));
    }
    download_from(base_url, dir, info, true).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn test_info(body: &[u8]) -> ModelInfo {
        let sha: String = Sha256::digest(body)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        ModelInfo {
            name: "t",
            file: "ggml-t.bin",
            sha256: Box::leak(sha.into_boxed_str()),
            size: body.len() as u64,
        }
    }

    #[test]
    fn catalog_lookup() {
        let m = lookup("large-v3-turbo-q5_0").unwrap();
        assert_eq!(m.file, "ggml-large-v3-turbo-q5_0.bin");
        assert_eq!(m.sha256.len(), 64);
        assert!(lookup(DEFAULT_MODEL).is_ok());
        assert!(matches!(lookup("nope"), Err(ModelError::Unknown(_))));
        for m in CATALOG {
            assert_eq!(m.sha256.len(), 64, "{}", m.name);
            assert!(m.file.starts_with("ggml-") && m.file.ends_with(".bin"));
        }
    }

    #[test]
    fn list_formatting_marks_installed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ggml-tiny.bin"), b"x").unwrap();
        let out = format_list(dir.path());
        let tiny = out.lines().find(|l| l.starts_with("tiny\t")).unwrap();
        assert!(tiny.contains("78 MB"), "{tiny}");
        assert!(tiny.ends_with(messages::MODEL_INSTALLED), "{tiny}");
        let big = out.lines().find(|l| l.starts_with("medium\t")).unwrap();
        assert!(big.contains("1.5 GB"), "{big}");
        assert!(big.ends_with(messages::MODEL_NOT_INSTALLED), "{big}");
        let def = out.lines().find(|l| l.starts_with(DEFAULT_MODEL)).unwrap();
        assert!(def.starts_with(&format!("{DEFAULT_MODEL} *")));
        assert_eq!(out.lines().count(), CATALOG.len());
    }

    #[tokio::test]
    async fn full_download() {
        let body = b"hello whisper model".repeat(100);
        let info = test_info(&body);
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/ggml-t.bin"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let p = download_from(&server.uri(), dir.path(), &info, false)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), body);
        assert!(!dir.path().join("ggml-t.bin.part").exists());
    }

    #[tokio::test]
    async fn resumes_from_part_with_range() {
        let body = b"0123456789abcdef".repeat(50);
        let info = test_info(&body);
        let server = MockServer::start().await;
        let have = 300usize;
        Mock::given(method("GET"))
            .and(path("/ggml-t.bin"))
            .and(header("range", format!("bytes={have}-").as_str()))
            .respond_with(ResponseTemplate::new(206).set_body_bytes(body[have..].to_vec()))
            .expect(1)
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ggml-t.bin.part"), &body[..have]).unwrap();
        let p = download_from(&server.uri(), dir.path(), &info, false)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), body);
    }

    #[tokio::test]
    async fn sha_mismatch_deletes_file() {
        let body = b"corrupt".repeat(10);
        let mut info = test_info(&body);
        info.sha256 = "0".repeat(64).leak();
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let err = download_from(&server.uri(), dir.path(), &info, false)
            .await
            .unwrap_err();
        assert!(matches!(err, ModelError::ShaMismatch(_)));
        assert!(!dir.path().join("ggml-t.bin").exists());
        assert!(!dir.path().join("ggml-t.bin.part").exists());
    }

    struct Scripted(bool, Vec<String>);
    impl Answer for Scripted {
        fn confirm(&mut self, q: &str) -> bool {
            self.1.push(q.to_string());
            self.0
        }
    }

    #[tokio::test]
    async fn ensure_non_interactive_names_command() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Scripted(true, vec![]);
        let err = ensure_model_in("http://unused", dir.path(), "tiny", false, &mut a)
            .await
            .unwrap_err();
        assert!(matches!(err, ModelError::Missing(_)));
        assert!(err.to_string().contains("chevren model get tiny"));
        assert!(a.1.is_empty());
    }

    #[tokio::test]
    async fn ensure_declined_and_installed() {
        let dir = tempfile::tempdir().unwrap();
        let mut no = Scripted(false, vec![]);
        let err = ensure_model_in("http://unused", dir.path(), "tiny", true, &mut no)
            .await
            .unwrap_err();
        assert!(matches!(err, ModelError::Declined(_)));
        assert!(no.1[0].contains("tiny") && no.1[0].contains("[y/N]"));
        std::fs::write(dir.path().join("ggml-tiny.bin"), b"x").unwrap();
        let p = ensure_model_in("http://unused", dir.path(), "tiny", false, &mut no)
            .await
            .unwrap();
        assert!(p.ends_with("ggml-tiny.bin"));
    }
}
