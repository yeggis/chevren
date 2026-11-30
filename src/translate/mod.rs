//! Translation: protocol, engines and fallback chain.

pub mod chain;
pub mod engine;
pub mod gemini;
pub mod limit;
pub mod openai;
pub mod protocol;

pub use chain::{EngineChain, Slot, TranslatedGroup, Translation};
pub use engine::{Engine, EngineError};
pub use gemini::GeminiEngine;
pub use openai::OpenAiCompatEngine;
pub use protocol::{
    BatchRequest, ProtocolError, build_prompt, language_name, parse_reply, parse_reply_partial,
};
