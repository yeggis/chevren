//! "Dene" buttons: cheap connection checks that never touch a quota.
//! The Gemini key travels in a header only and is never logged.

use std::time::Duration;

use serde::Deserialize;

use super::text;

const GEMINI_TIMEOUT: Duration = Duration::from_secs(8);
const OLLAMA_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConnectError {
    /// The service answered but refused the key.
    #[error("{}", text::tx().connect_bad_key)]
    BadKey,
    /// No answer, or an answer that is not what was expected.
    #[error("{}", text::tx().connect_network)]
    Network,
}

fn client(timeout: Duration) -> Result<reqwest::Client, ConnectError> {
    reqwest::Client::builder()
        .timeout(timeout)
        // The key header must never follow a redirect to another host.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| ConnectError::Network)
}

fn trim_base(base: &str) -> &str {
    base.trim_end_matches('/')
}

/// Lists Gemini models (free of quota). 200 is a good key; 400 and 403 are
/// how Google says "bad key"; anything else is a network problem.
pub async fn test_gemini(key: &str, base: &str) -> Result<(), ConnectError> {
    let url = format!("{}/v1beta/models", trim_base(base));
    let resp = client(GEMINI_TIMEOUT)?
        .get(url)
        .header("x-goog-api-key", key)
        .send()
        .await
        .map_err(|_| ConnectError::Network)?;
    match resp.status().as_u16() {
        200 => Ok(()),
        400 | 403 => Err(ConnectError::BadKey),
        _ => Err(ConnectError::Network),
    }
}

#[derive(Deserialize)]
struct Tags {
    #[serde(default)]
    models: Vec<TagModel>,
}

#[derive(Deserialize)]
struct TagModel {
    name: String,
}

/// Names of the models a local Ollama has (`GET /api/tags`, 2 s).
pub async fn ollama_models(base: &str) -> Result<Vec<String>, ConnectError> {
    let url = format!("{}/api/tags", trim_base(base));
    let resp = client(OLLAMA_TIMEOUT)?
        .get(url)
        .send()
        .await
        .map_err(|_| ConnectError::Network)?;
    if !resp.status().is_success() {
        return Err(ConnectError::Network);
    }
    let tags: Tags = resp.json().await.map_err(|_| ConnectError::Network)?;
    Ok(tags.models.into_iter().map(|m| m.name).collect())
}

/// A pull that goes quiet this long is given up.
const PULL_STALL: Duration = Duration::from_secs(120);
/// Layers smaller than this (manifest, config, licence) do not move the bar.
const PULL_MIN_LAYER: u64 = 1_000_000;
/// A line of the stream is never this long; more means it is not Ollama.
const PULL_MAX_LINE: usize = 1 << 20;

/// One parsed line of `/api/pull`'s streaming answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullLine {
    Progress { completed: u64, total: u64 },
    Success,
    Error,
}

impl PullLine {
    /// Fraction of a `Progress` line, 0..=1.
    pub fn fraction(self) -> Option<f32> {
        match self {
            PullLine::Progress { completed, total } if total > 0 => {
                Some((completed as f64 / total as f64).clamp(0.0, 1.0) as f32)
            }
            _ => None,
        }
    }
}

/// Parses one JSON line; lines that say nothing useful are `None`.
pub fn parse_pull_line(line: &str) -> Option<PullLine> {
    #[derive(Deserialize)]
    struct Raw {
        status: Option<String>,
        error: Option<String>,
        total: Option<u64>,
        completed: Option<u64>,
    }
    let r: Raw = serde_json::from_str(line.trim()).ok()?;
    if r.error.is_some() {
        return Some(PullLine::Error);
    }
    if r.status.as_deref() == Some("success") {
        return Some(PullLine::Success);
    }
    Some(PullLine::Progress {
        completed: r.completed?,
        total: r.total?,
    })
}

/// A pull downloads several layers one after the other; the bar follows the
/// big ones and never goes back.
#[derive(Default)]
struct PullBar {
    best: f32,
}

impl PullBar {
    fn feed(&mut self, line: PullLine) -> Option<f32> {
        let PullLine::Progress { total, .. } = line else {
            return None;
        };
        if total < PULL_MIN_LAYER {
            return None;
        }
        let f = line.fraction()?;
        if f > self.best {
            self.best = f;
            Some(f)
        } else {
            None
        }
    }
}

/// Downloads `model` into the Ollama at `base` (`POST /api/pull`, streamed).
/// `on_progress` gets the fraction as it grows. Dropping the future stops
/// the download. Only called after the user's click.
pub async fn ollama_pull(
    base: &str,
    model: &str,
    mut on_progress: impl FnMut(f32),
) -> Result<(), ConnectError> {
    let url = format!("{}/api/pull", trim_base(base));
    // No total timeout: a pull takes minutes. Silence is what ends it.
    let client = reqwest::Client::builder()
        .connect_timeout(OLLAMA_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| ConnectError::Network)?;
    let mut resp = client
        .post(url)
        .json(&serde_json::json!({ "model": model, "stream": true }))
        .send()
        .await
        .map_err(|_| ConnectError::Network)?;
    if !resp.status().is_success() {
        return Err(ConnectError::Network);
    }
    let mut buf: Vec<u8> = Vec::new();
    let mut bar = PullBar::default();
    loop {
        let chunk = tokio::time::timeout(PULL_STALL, resp.chunk())
            .await
            .map_err(|_| ConnectError::Network)?
            .map_err(|_| ConnectError::Network)?;
        let Some(chunk) = chunk else {
            // The stream ended: a last line may come without a newline.
            return match parse_pull_line(&String::from_utf8_lossy(&buf)) {
                Some(PullLine::Success) => Ok(()),
                _ => Err(ConnectError::Network),
            };
        };
        buf.extend_from_slice(&chunk);
        while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            match parse_pull_line(&String::from_utf8_lossy(&line)) {
                Some(PullLine::Success) => return Ok(()),
                Some(PullLine::Error) => return Err(ConnectError::Network),
                Some(l) => {
                    if let Some(f) = bar.feed(l) {
                        on_progress(f);
                    }
                }
                None => {}
            }
        }
        if buf.len() > PULL_MAX_LINE {
            return Err(ConnectError::Network);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn gemini_with(status: u16, key: &str) -> Result<(), ConnectError> {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1beta/models"))
            .and(header("x-goog-api-key", "SECRET"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&s)
            .await;
        test_gemini(key, &s.uri()).await
    }

    #[tokio::test]
    async fn gemini_test_ok() {
        assert_eq!(gemini_with(200, "SECRET").await, Ok(()));
    }

    #[tokio::test]
    async fn gemini_bad_key_is_bad_key() {
        for st in [400, 403] {
            assert_eq!(gemini_with(st, "SECRET").await, Err(ConnectError::BadKey));
        }
    }

    #[tokio::test]
    async fn gemini_other_statuses_are_network() {
        for st in [401, 404, 429, 500] {
            assert_eq!(gemini_with(st, "SECRET").await, Err(ConnectError::Network));
        }
    }

    #[tokio::test]
    async fn gemini_key_not_in_url() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&s)
            .await;
        test_gemini("SECRET", &s.uri()).await.unwrap();
        let reqs = s.received_requests().await.unwrap();
        assert_eq!(reqs.len(), 1);
        assert!(!reqs[0].url.as_str().contains("SECRET"));
        assert_eq!(reqs[0].headers.get("x-goog-api-key").unwrap(), "SECRET");
    }

    #[tokio::test]
    async fn gemini_redirect_is_not_followed() {
        let s = MockServer::start().await;
        let other = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&other)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1beta/models"))
            .respond_with(
                ResponseTemplate::new(302).insert_header("location", other.uri().as_str()),
            )
            .mount(&s)
            .await;
        assert_eq!(
            test_gemini("SECRET", &s.uri()).await,
            Err(ConnectError::Network)
        );
        assert!(other.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn gemini_unreachable_is_network() {
        // Nothing listens on port 1.
        assert_eq!(
            test_gemini("k", "http://127.0.0.1:1").await,
            Err(ConnectError::Network)
        );
    }

    #[tokio::test]
    async fn ollama_tags_parsed() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/tags"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "models": [{"name": "gemma4:e4b"}, {"name": "qwen3:8b"}]
            })))
            .mount(&s)
            .await;
        assert_eq!(
            ollama_models(&s.uri()).await.unwrap(),
            vec!["gemma4:e4b", "qwen3:8b"]
        );
    }

    #[tokio::test]
    async fn ollama_without_models_key_is_empty() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
            .mount(&s)
            .await;
        assert_eq!(ollama_models(&s.uri()).await.unwrap(), Vec::<String>::new());
    }

    #[tokio::test]
    async fn ollama_timeout_is_network() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/tags"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&s)
            .await;
        assert_eq!(ollama_models(&s.uri()).await, Err(ConnectError::Network));

        let g = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string("<html>"))
            .mount(&g)
            .await;
        assert_eq!(ollama_models(&g.uri()).await, Err(ConnectError::Network));

        let slow = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(4)))
            .mount(&slow)
            .await;
        assert_eq!(ollama_models(&slow.uri()).await, Err(ConnectError::Network));
    }

    #[test]
    fn ollama_pull_progress_parses() {
        let p = parse_pull_line(r#"{"status":"pulling","total":100,"completed":40}"#).unwrap();
        assert_eq!(p.fraction(), Some(0.4));
        assert_eq!(
            parse_pull_line(r#"{"status":"success"}"#),
            Some(PullLine::Success)
        );
        assert_eq!(
            parse_pull_line(r#"{"error":"pull model manifest: file does not exist"}"#),
            Some(PullLine::Error)
        );
        // No numbers (manifest lines), junk and an empty line say nothing.
        assert_eq!(parse_pull_line(r#"{"status":"pulling manifest"}"#), None);
        assert_eq!(parse_pull_line("not json"), None);
        assert_eq!(parse_pull_line(""), None);
        // Zero total gives no fraction instead of dividing by zero.
        let z = parse_pull_line(r#"{"status":"x","total":0,"completed":0}"#).unwrap();
        assert_eq!(z.fraction(), None);
    }

    #[test]
    fn pull_bar_ignores_small_layers_and_never_goes_back() {
        let mut b = PullBar::default();
        let big = |c| PullLine::Progress {
            completed: c,
            total: 4_000_000,
        };
        let small = PullLine::Progress {
            completed: 90,
            total: 100,
        };
        assert_eq!(b.feed(small), None);
        assert_eq!(b.feed(big(1_000_000)), Some(0.25));
        assert_eq!(b.feed(big(500_000)), None);
        assert_eq!(b.feed(big(2_000_000)), Some(0.5));
        assert_eq!(b.feed(PullLine::Success), None);
    }

    #[tokio::test]
    async fn pull_streams_progress_and_ends_on_success() {
        let s = MockServer::start().await;
        let body = concat!(
            "{\"status\":\"pulling manifest\"}\n",
            "{\"status\":\"pulling abc\",\"total\":4000000,\"completed\":1000000}\n",
            "{\"status\":\"pulling abc\",\"total\":4000000,\"completed\":4000000}\n",
            "{\"status\":\"success\"}\n"
        );
        Mock::given(method("POST"))
            .and(path("/api/pull"))
            .respond_with(ResponseTemplate::new(200).set_body_string(body))
            .mount(&s)
            .await;
        let mut seen = Vec::new();
        let r = ollama_pull(&s.uri(), "gemma4:e2b", |f| seen.push(f)).await;
        assert_eq!(r, Ok(()));
        assert_eq!(seen, vec![0.25, 1.0]);
    }

    #[tokio::test]
    async fn pull_without_success_or_with_an_error_fails() {
        let cases = [
            "{\"status\":\"pulling abc\",\"total\":4000000,\"completed\":1}\n",
            "{\"error\":\"nope\"}\n",
        ];
        for body in cases {
            let s = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(200).set_body_string(body))
                .mount(&s)
                .await;
            assert_eq!(
                ollama_pull(&s.uri(), "m", |_| {}).await,
                Err(ConnectError::Network)
            );
        }
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&s)
            .await;
        assert_eq!(
            ollama_pull(&s.uri(), "m", |_| {}).await,
            Err(ConnectError::Network)
        );
    }

    #[tokio::test]
    async fn a_final_success_without_a_newline_counts() {
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string("{\"status\":\"pulling a\"}\n{\"status\":\"success\"}"),
            )
            .mount(&s)
            .await;
        assert_eq!(ollama_pull(&s.uri(), "m", |_| {}).await, Ok(()));
    }
}
