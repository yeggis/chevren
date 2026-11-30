//! OpenAI-compatible `chat/completions` adapter (OpenAI, Groq, Ollama, ...).

use std::time::Duration;

use serde_json::{Value, json};

use super::engine::{Engine, EngineError, build_client, network_error, response_error};

pub struct OpenAiCompatEngine {
    base: String,
    client: reqwest::Client,
    thinking: Option<String>,
}

impl OpenAiCompatEngine {
    pub fn new(base_url: String, timeout: Duration) -> Self {
        Self {
            base: base_url.trim_end_matches('/').to_string(),
            client: build_client(timeout),
            thinking: None,
        }
    }

    /// Sends `reasoning_effort` (e.g. "none", "low") so thinking models keep
    /// their answer in `content`; `None` omits it.
    pub fn with_thinking(mut self, thinking: Option<String>) -> Self {
        self.thinking = thinking;
        self
    }
}

#[async_trait::async_trait]
impl Engine for OpenAiCompatEngine {
    async fn complete(&self, model: &str, key: &str, prompt: &str) -> Result<String, EngineError> {
        let url = format!("{}/chat/completions", self.base);
        let mut body = json!({
            "model": model,
            "messages": [{"role": "user", "content": prompt}],
            "response_format": {"type": "json_object"},
            "temperature": 0.3
        });
        if let Some(effort) = &self.thinking {
            body["reasoning_effort"] = json!(effort);
        }
        let mut req = self.client.post(url).json(&body);
        if !key.is_empty() {
            req = req.bearer_auth(key);
        }
        let resp = req.send().await.map_err(network_error)?;
        if !resp.status().is_success() {
            return Err(response_error(resp).await);
        }
        let value: Value = resp
            .json()
            .await
            .map_err(|e| EngineError::BadResponse(e.without_url().to_string()))?;
        let content = value["choices"][0]["message"]["content"]
            .as_str()
            .ok_or_else(|| EngineError::BadResponse("missing choices[0].message.content".into()))?;
        if content.is_empty() {
            return Err(EngineError::BadResponse("empty content".into()));
        }
        Ok(content.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_partial_json, header, method, path};
    use wiremock::{Match, Mock, MockServer, Request, ResponseTemplate};

    const TEST_TIMEOUT: Duration = Duration::from_secs(5);

    struct NoAuthHeader;
    impl Match for NoAuthHeader {
        fn matches(&self, req: &Request) -> bool {
            !req.headers.contains_key("authorization")
        }
    }

    fn ok_body() -> Value {
        json!({"choices":[{"message":{"content":"{\"lines\":[]}"}}]})
    }

    async fn engine_with(status: u16, body: Value) -> (MockServer, OpenAiCompatEngine) {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(&server)
            .await;
        let engine = OpenAiCompatEngine::new(format!("{}/", server.uri()), TEST_TIMEOUT);
        (server, engine)
    }

    #[tokio::test]
    async fn sends_expected_request_and_reads_text() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .and(header("authorization", "Bearer test-key"))
            .and(body_partial_json(json!({
                "model": "m1",
                "messages": [{"role": "user", "content": "hi"}],
                "response_format": {"type": "json_object"}
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
            .mount(&server)
            .await;
        let engine = OpenAiCompatEngine::new(server.uri(), TEST_TIMEOUT);
        let out = engine.complete("m1", "test-key", "hi").await.unwrap();
        assert_eq!(out, "{\"lines\":[]}");
    }

    #[tokio::test]
    async fn reasoning_effort_sent_when_set() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(body_partial_json(json!({"reasoning_effort": "none"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
            .expect(1)
            .mount(&server)
            .await;
        let engine =
            OpenAiCompatEngine::new(server.uri(), TEST_TIMEOUT).with_thinking(Some("none".into()));
        engine.complete("m1", "", "hi").await.unwrap();
    }

    #[tokio::test]
    async fn reasoning_effort_absent_when_unset() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
            .mount(&server)
            .await;
        let engine = OpenAiCompatEngine::new(server.uri(), TEST_TIMEOUT);
        engine.complete("m1", "", "hi").await.unwrap();
        let reqs = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&reqs[0].body).unwrap();
        assert!(body.get("reasoning_effort").is_none());
    }

    #[tokio::test]
    async fn empty_content_is_bad_response() {
        let (_s, e) = engine_with(200, json!({"choices":[{"message":{"content":""}}]})).await;
        assert_eq!(
            e.complete("m1", "", "p").await,
            Err(EngineError::BadResponse("empty content".into()))
        );
    }

    #[tokio::test]
    async fn openai_omits_auth_header_for_empty_key() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .and(NoAuthHeader)
            .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
            .mount(&server)
            .await;
        let engine = OpenAiCompatEngine::new(server.uri(), TEST_TIMEOUT);
        let out = engine.complete("m1", "", "hi").await.unwrap();
        assert_eq!(out, "{\"lines\":[]}");
    }

    #[tokio::test]
    async fn slow_response_times_out_as_network() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(ok_body())
                    .set_delay(Duration::from_millis(1500)),
            )
            .mount(&server)
            .await;
        let engine = OpenAiCompatEngine::new(server.uri(), Duration::from_millis(200));
        let err = engine.complete("m1", "", "p").await.unwrap_err();
        assert!(matches!(err, EngineError::Network(_)), "{err:?}");
    }

    #[tokio::test]
    async fn maps_429_to_rate_limited() {
        let (_s, e) = engine_with(429, json!({})).await;
        assert_eq!(
            e.complete("m1", "test-key", "p").await,
            Err(EngineError::RateLimited)
        );
    }

    #[tokio::test]
    async fn maps_403_to_auth() {
        let (_s, e) = engine_with(403, json!({})).await;
        assert_eq!(
            e.complete("m1", "test-key", "p").await,
            Err(EngineError::Auth)
        );
    }

    #[tokio::test]
    async fn maps_500_to_http() {
        let (_s, e) = engine_with(500, json!({})).await;
        assert_eq!(
            e.complete("m1", "test-key", "p").await,
            Err(EngineError::Http(500))
        );
    }

    #[tokio::test]
    async fn missing_field_is_bad_response() {
        let (_s, e) = engine_with(200, json!({"choices": []})).await;
        assert!(matches!(
            e.complete("m1", "test-key", "p").await,
            Err(EngineError::BadResponse(_))
        ));
    }
}
