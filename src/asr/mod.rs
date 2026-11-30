//! Speech recognition: the `Transcriber` abstraction and the Whisper backend.

pub mod audio;
pub mod model;
pub mod onset;
pub mod whisper;

use async_trait::async_trait;

/// One recognised stretch of speech. Times are absolute (include the window offset).
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub no_speech_prob: f32,
}

#[derive(Debug, thiserror::Error)]
pub enum AsrError {
    #[error("model load failed: {0}")]
    ModelLoad(String),
    #[error("transcription failed: {0}")]
    Inference(String),
}

#[async_trait]
pub trait Transcriber: Send + Sync {
    /// Transcribe 16 kHz mono f32 PCM. `offset_ms` is added to every segment time;
    /// `lang` is used as given (no auto-detect).
    async fn transcribe(
        &self,
        pcm: &[f32],
        offset_ms: u64,
        lang: &str,
    ) -> Result<Vec<Segment>, AsrError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;

    #[async_trait]
    impl Transcriber for Fake {
        async fn transcribe(
            &self,
            pcm: &[f32],
            offset_ms: u64,
            lang: &str,
        ) -> Result<Vec<Segment>, AsrError> {
            Ok(vec![Segment {
                start_ms: offset_ms,
                end_ms: offset_ms + (pcm.len() as u64 * 1000 / 16_000),
                text: lang.to_string(),
                no_speech_prob: 0.0,
            }])
        }
    }

    #[tokio::test]
    async fn fake_transcriber_works_through_trait_object() {
        let t: Box<dyn Transcriber> = Box::new(Fake);
        let segs = t.transcribe(&[0.0; 16_000], 5_000, "en").await.unwrap();
        assert_eq!(segs[0].start_ms, 5_000);
        assert_eq!(segs[0].end_ms, 6_000);
        assert_eq!(segs[0].text, "en");
    }
}
