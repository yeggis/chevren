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
    #[error("{}", text::CONNECT_BAD_KEY)]
    BadKey,
    /// No answer, or an answer that is not what was expected.
    #[error("{}", text::CONNECT_NETWORK)]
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
    async fn gemini_200_is_ok() {
        assert_eq!(gemini_with(200, "SECRET").await, Ok(()));
    }

    #[tokio::test]
    async fn gemini_400_and_403_are_bad_key() {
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
    async fn gemini_key_is_sent_in_the_header_not_the_url() {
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
    async fn ollama_lists_model_names() {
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
    async fn ollama_error_status_garbage_and_timeout_are_network() {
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
}
