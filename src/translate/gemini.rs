//! Google Gemini `generateContent` adapter.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Value, json};

use super::engine::{Engine, EngineError, build_client, network_error, response_error};

const DEFAULT_BASE: &str = "https://generativelanguage.googleapis.com";

pub struct GeminiEngine {
    base: String,
    client: reqwest::Client,
    thinking: Option<String>,
    /// Models that answered 400 to a request with `responseSchema`.
    no_schema: Mutex<HashSet<String>>,
}

impl GeminiEngine {
    pub fn new(base_url: Option<String>, timeout: Duration) -> Self {
        let base = base_url.unwrap_or_else(|| DEFAULT_BASE.to_string());
        Self {
            base: base.trim_end_matches('/').to_string(),
            client: build_client(timeout),
            thinking: None,
            no_schema: Mutex::new(HashSet::new()),
        }
    }

    /// Sets `generationConfig.thinkingConfig.thinkingLevel`; `None` omits it.
    pub fn with_thinking(mut self, thinking: Option<String>) -> Self {
        self.thinking = thinking;
        self
    }
}

/// Shape of the reply the protocol asks for, so the service keeps to it
/// (no `id` for `ids`, no broken JSON).
fn reply_schema() -> Value {
    json!({
        "type": "OBJECT",
        "properties": {
            "groups": {
                "type": "ARRAY",
                "items": {
                    "type": "OBJECT",
                    "properties": {
                        "ids": {"type": "ARRAY", "items": {"type": "INTEGER"}},
                        "text": {"type": "STRING"}
                    },
                    "required": ["ids", "text"]
                }
            },
            "open_tail": {"type": "BOOLEAN"}
        },
        "required": ["groups", "open_tail"]
    })
}

#[async_trait::async_trait]
impl Engine for GeminiEngine {
    async fn complete(&self, model: &str, key: &str, prompt: &str) -> Result<String, EngineError> {
        let skip = self
            .no_schema
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(model);
        if skip {
            return self.send(model, key, prompt, false).await;
        }
        match self.send(model, key, prompt, true).await {
            // The model may not accept a schema: once without it, and
            // remember that for the rest of the process.
            Err(EngineError::Http(400)) => {
                self.no_schema
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(model.to_string());
                self.send(model, key, prompt, false).await
            }
            other => other,
        }
    }
}

impl GeminiEngine {
    async fn send(
        &self,
        model: &str,
        key: &str,
        prompt: &str,
        schema: bool,
    ) -> Result<String, EngineError> {
        let url = format!("{}/v1beta/models/{}:generateContent", self.base, model);
        let mut body = json!({
            "contents": [{"parts": [{"text": prompt}]}],
            "generationConfig": {
                "responseMimeType": "application/json",
                "temperature": 0.3
            }
        });
        if schema {
            body["generationConfig"]["responseSchema"] = reply_schema();
        }
        if let Some(level) = &self.thinking {
            body["generationConfig"]["thinkingConfig"] = json!({ "thinkingLevel": level });
        }
        let resp = self
            .client
            .post(url)
            .header("x-goog-api-key", key)
            .json(&body)
            .send()
            .await
            .map_err(network_error)?;
        if !resp.status().is_success() {
            return Err(response_error(resp).await);
        }
        let value: Value = resp
            .json()
            .await
            .map_err(|e| EngineError::BadResponse(e.without_url().to_string()))?;
        value["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| {
                EngineError::BadResponse("missing candidates[0].content.parts[0].text".into())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_partial_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const TEST_TIMEOUT: Duration = Duration::from_secs(5);

    fn ok_text() -> Value {
        json!({"candidates": [{"content": {"parts": [{"text": "x"}]}}]})
    }

    #[tokio::test]
    async fn thinking_level_is_sent_when_set() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(body_partial_json(json!({
                "generationConfig": {"thinkingConfig": {"thinkingLevel": "low"}}
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(ok_text()))
            .expect(1)
            .mount(&server)
            .await;
        let engine =
            GeminiEngine::new(Some(server.uri()), TEST_TIMEOUT).with_thinking(Some("low".into()));
        assert_eq!(engine.complete("m1", "k", "p").await.unwrap(), "x");
    }

    #[tokio::test]
    async fn response_schema_and_mime_type_are_sent() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(ok_text()))
            .mount(&server)
            .await;
        let engine = GeminiEngine::new(Some(server.uri()), TEST_TIMEOUT);
        engine.complete("m1", "k", "p").await.unwrap();
        let reqs = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&reqs[0].body).unwrap();
        let cfg = &body["generationConfig"];
        assert_eq!(cfg["responseMimeType"], "application/json");
        let schema = &cfg["responseSchema"];
        assert_eq!(schema["required"], json!(["groups", "open_tail"]));
        let group = &schema["properties"]["groups"]["items"];
        assert_eq!(group["required"], json!(["ids", "text"]));
        assert_eq!(group["properties"]["ids"]["items"]["type"], "INTEGER");
        assert_eq!(group["properties"]["text"]["type"], "STRING");
        assert_eq!(schema["properties"]["open_tail"]["type"], "BOOLEAN");
    }

    #[tokio::test]
    async fn bad_request_retries_once_without_schema_and_remembers() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(body_partial_json(json!({
                "generationConfig": {"responseSchema": {"type": "OBJECT"}}
            })))
            .respond_with(ResponseTemplate::new(400))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(ok_text()))
            .mount(&server)
            .await;
        let engine = GeminiEngine::new(Some(server.uri()), TEST_TIMEOUT);
        assert_eq!(engine.complete("m1", "k", "p").await.unwrap(), "x");
        assert_eq!(engine.complete("m1", "k", "p").await.unwrap(), "x");
        let reqs = server.received_requests().await.unwrap();
        let has: Vec<bool> = reqs
            .iter()
            .map(|r| {
                let b: Value = serde_json::from_slice(&r.body).unwrap();
                b["generationConfig"].get("responseSchema").is_some()
            })
            .collect();
        // First call: with schema (400), then without; second call: straight
        // without. Another model still tries the schema.
        assert_eq!(has, vec![true, false, false]);
        engine.complete("m2", "k", "p").await.unwrap();
        let n = server.received_requests().await.unwrap().len();
        assert_eq!(n, 5, "m2 still tried the schema first (400, then plain)");
    }

    #[tokio::test]
    async fn thinking_config_is_absent_when_unset() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(ok_text()))
            .mount(&server)
            .await;
        let engine = GeminiEngine::new(Some(server.uri()), TEST_TIMEOUT);
        engine.complete("m1", "k", "p").await.unwrap();
        let reqs = server.received_requests().await.unwrap();
        let body: Value = serde_json::from_slice(&reqs[0].body).unwrap();
        assert!(body["generationConfig"].get("thinkingConfig").is_none());
    }

    #[tokio::test]
    async fn slow_response_times_out_as_network() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(ok_text())
                    .set_delay(Duration::from_millis(1500)),
            )
            .mount(&server)
            .await;
        let engine = GeminiEngine::new(Some(server.uri()), Duration::from_millis(200));
        let err = engine.complete("m1", "k", "p").await.unwrap_err();
        assert!(matches!(err, EngineError::Network(_)), "{err:?}");
    }

    async fn engine_with(status: u16, body: Value) -> (MockServer, GeminiEngine) {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1beta/models/m1:generateContent"))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(&server)
            .await;
        let engine = GeminiEngine::new(Some(format!("{}/", server.uri())), TEST_TIMEOUT);
        (server, engine)
    }

    #[tokio::test]
    async fn sends_expected_request_and_reads_text() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1beta/models/m1:generateContent"))
            .and(header("x-goog-api-key", "test-key"))
            .and(body_partial_json(json!({
                "contents": [{"parts": [{"text": "hi"}]}],
                "generationConfig": {"responseMimeType": "application/json"}
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "candidates": [{"content": {"parts": [{"text": "{\"lines\":[]}"}]}}]
            })))
            .mount(&server)
            .await;
        let engine = GeminiEngine::new(Some(server.uri()), TEST_TIMEOUT);
        let out = engine.complete("m1", "test-key", "hi").await.unwrap();
        assert_eq!(out, "{\"lines\":[]}");
    }

    #[tokio::test]
    async fn key_never_in_url() {
        let (server, engine) = engine_with(
            200,
            json!({"candidates":[{"content":{"parts":[{"text":"x"}]}}]}),
        )
        .await;
        engine.complete("m1", "test-key", "p").await.unwrap();
        let reqs = server.received_requests().await.unwrap();
        assert!(!reqs[0].url.as_str().contains("test-key"));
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
    async fn per_minute_429_carries_the_retry_delay() {
        let (_s, e) = engine_with(
            429,
            json!({"error": {"code": 429, "status": "RESOURCE_EXHAUSTED", "details": [
                {"@type": "type.googleapis.com/google.rpc.QuotaFailure", "violations": [
                    {"quotaId": "GenerateRequestsPerMinutePerProjectPerModel-FreeTier"}]},
                {"@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": "34s"}]}}),
        )
        .await;
        assert_eq!(
            e.complete("m1", "test-key", "p").await,
            Err(EngineError::RateLimitedMinute(Some(Duration::from_secs(
                34
            ))))
        );
    }

    #[tokio::test]
    async fn retry_after_header_on_429_is_per_minute() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "9"))
            .mount(&server)
            .await;
        let e = GeminiEngine::new(Some(server.uri()), TEST_TIMEOUT);
        assert_eq!(
            e.complete("m1", "test-key", "p").await,
            Err(EngineError::RateLimitedMinute(Some(Duration::from_secs(9))))
        );
    }

    #[tokio::test]
    async fn per_day_429_is_a_spent_quota() {
        let (_s, e) = engine_with(
            429,
            json!({"error": {"code": 429, "status": "RESOURCE_EXHAUSTED", "details": [
                {"@type": "type.googleapis.com/google.rpc.QuotaFailure", "violations": [
                    {"quotaId": "GenerateRequestsPerDayPerProjectPerModel-FreeTier"}]},
                {"@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": "20s"}]}}),
        )
        .await;
        assert_eq!(
            e.complete("m1", "test-key", "p").await,
            Err(EngineError::RateLimitedDay)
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
        let (_s, e) = engine_with(200, json!({"candidates": []})).await;
        assert!(matches!(
            e.complete("m1", "test-key", "p").await,
            Err(EngineError::BadResponse(_))
        ));
    }

    #[tokio::test]
    async fn connection_refused_is_network() {
        let e = GeminiEngine::new(Some("http://127.0.0.1:1".into()), TEST_TIMEOUT);
        let err = e.complete("m1", "test-key", "p").await.unwrap_err();
        assert!(matches!(err, EngineError::Network(_)));
        assert!(!err.to_string().contains("test-key"));
    }
}
