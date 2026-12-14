//! Static model catalog (`assets/hardware-models.json`): download sizes, the VRAM each
//! model needs and a pointer into the measured-quality table. Every entry carries the
//! date and source of its size (`verified`); unverified entries do not ship.

use std::sync::OnceLock;

use serde::Deserialize;

const RAW: &str = include_str!("../../assets/hardware-models.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Ollama,
    Whisper,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Verified {
    pub date: String,
    pub source: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CatalogModel {
    pub name: String,
    pub source: Source,
    /// Download size in MiB (the unit `nvidia-smi` reports memory in).
    pub size_mb: u64,
    pub need_vram_mb: u64,
    pub weak: bool,
    /// `openai_compat` model name in `assets/model-quality.json`, when measured.
    pub quality_ref: Option<String>,
    pub verified: Verified,
}

#[derive(Debug, Deserialize)]
struct File {
    schema: u32,
    models: Vec<CatalogModel>,
}

/// The embedded catalog, parsed once.
pub fn catalog() -> &'static [CatalogModel] {
    static C: OnceLock<Vec<CatalogModel>> = OnceLock::new();
    C.get_or_init(|| {
        let f: File = serde_json::from_str(RAW).expect("assets/hardware-models.json is valid");
        assert_eq!(f.schema, 1, "unsupported hardware-models schema");
        f.models
    })
}
