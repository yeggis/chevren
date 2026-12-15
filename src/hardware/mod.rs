//! Hardware detection (GPU name/VRAM, RAM), the static model catalog and the tier
//! calculation behind "which model fits this machine".
//!
//! `nvidia-smi` is the only external process: no shell, 3 s limit, `kill_on_drop`.
//! Nothing here panics on missing/garbled hardware data; unknown hardware just means
//! no local-model recommendation.

use std::future::Future;
use std::time::Duration;

use crate::model_quality;

mod catalog;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(any(target_os = "linux", windows)))]
mod other;
#[cfg(windows)]
mod windows;

pub use catalog::{CatalogModel, Source, Verified, catalog};
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(not(any(target_os = "linux", windows)))]
use other as platform;
#[cfg(windows)]
use windows as platform;

/// Time limit for the `nvidia-smi` query.
pub const SMI_TIMEOUT: Duration = Duration::from_secs(3);

/// Whisper model recommended when no GPU is known.
const CPU_WHISPER: &str = "small-q5_1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpu {
    pub name: String,
    pub vram_mb: u64,
    pub vendor: Vendor,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hardware {
    pub gpu: Option<Gpu>,
    pub ram_mb: Option<u64>,
}

/// Parse `nvidia-smi --query-gpu=name,memory.total --format=csv,noheader,nounits`.
/// Several cards: the one with the most memory. Unparseable lines are skipped.
pub fn parse_nvidia_smi(out: &str) -> Option<Gpu> {
    out.lines()
        .filter_map(|line| {
            let (name, mem) = line.rsplit_once(',')?;
            let name = name.trim();
            let vram_mb = mem.trim().parse::<u64>().ok()?;
            (!name.is_empty() && vram_mb > 0).then(|| Gpu {
                name: name.to_owned(),
                vram_mb,
                vendor: Vendor::Nvidia,
            })
        })
        .max_by_key(|g| g.vram_mb)
}

/// `MemTotal` of `/proc/meminfo` in MiB.
pub fn parse_meminfo(s: &str) -> Option<u64> {
    let line = s.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    (kb > 0).then_some(kb / 1024)
}

/// Run `run` (which yields `nvidia-smi` stdout, or `None` on any failure) under the
/// 3 s limit and parse it. Dropping the timed-out future kills the child.
async fn nvidia_gpu<F, Fut>(run: F) -> Option<Gpu>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Option<String>>,
{
    let out = tokio::time::timeout(SMI_TIMEOUT, run()).await.ok()??;
    parse_nvidia_smi(&out)
}

async fn run_nvidia_smi() -> Option<String> {
    let mut cmd = tokio::process::Command::new("nvidia-smi");
    cmd.args([
        "--query-gpu=name,memory.total",
        "--format=csv,noheader,nounits",
    ])
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null())
    .kill_on_drop(true);
    platform::configure_command(&mut cmd);
    let out = cmd.output().await.ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Detect this machine's GPU and RAM. Never fails; missing parts are `None`.
/// The sysfs / meminfo reads are blocking, so they run off the async threads.
pub async fn detect() -> Hardware {
    let smi = nvidia_gpu(run_nvidia_smi).await;
    tokio::task::spawn_blocking(move || Hardware {
        gpu: smi.or_else(platform::fallback_gpu),
        ram_mb: platform::ram_mb(),
    })
    .await
    .unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Recommended,
    Demanding,
    Weak,
    Other,
}

/// Best measured overall score of a model across language pairs.
fn quality_score(m: &CatalogModel, quality: &model_quality::Table) -> Option<f64> {
    let name = m.quality_ref.as_deref()?;
    quality
        .pairs
        .values()
        .flatten()
        .filter(|e| e.engine == "openai_compat" && e.model == name)
        .filter_map(|e| e.overall)
        .max_by(f64::total_cmp)
}

/// Sort the models of `source` into tiers for `hw`.
///
/// - `Weak`: flagged `weak`.
/// - `Demanding`: needs more VRAM than the GPU has.
/// - `Recommended` (one): among models that fit, the best measured quality (ties:
///   larger). Ollama models without a measurement are never recommended; Whisper has
///   no measurements, so the largest fitting one wins.
/// - No GPU: no local-translation recommendation; Whisper recommends `small-q5_1`.
pub fn tiers(
    hw: &Hardware,
    source: Source,
    quality: &model_quality::Table,
) -> Vec<(&'static CatalogModel, Tier)> {
    let models: Vec<&'static CatalogModel> =
        catalog().iter().filter(|m| m.source == source).collect();
    let best: Option<&str> = match &hw.gpu {
        Some(gpu) => models
            .iter()
            .filter(|m| !m.weak && m.need_vram_mb <= gpu.vram_mb)
            .filter_map(|m| {
                let score = match source {
                    Source::Ollama => quality_score(m, quality)?,
                    Source::Whisper => 0.0,
                };
                Some((score, m.size_mb, m.name.as_str()))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|(_, _, n)| n),
        None => match source {
            Source::Whisper => models
                .iter()
                .find(|m| m.name == CPU_WHISPER && !m.weak)
                .map(|m| m.name.as_str()),
            Source::Ollama => None,
        },
    };
    models
        .into_iter()
        .map(|m| {
            let tier = if m.weak {
                Tier::Weak
            } else if best == Some(m.name.as_str()) {
                Tier::Recommended
            } else if hw.gpu.as_ref().is_some_and(|g| m.need_vram_mb > g.vram_mb) {
                Tier::Demanding
            } else {
                Tier::Other
            };
            (m, tier)
        })
        .collect()
}

/// Ollama names a model with its tag; no tag means `latest`.
fn tagged(name: &str) -> String {
    if name.contains(':') {
        name.to_string()
    } else {
        format!("{name}:latest")
    }
}

/// Whether two Ollama model names are the same model (`llama3` is
/// `llama3:latest`). The one comparison first run and Settings both use.
pub fn same_model(a: &str, b: &str) -> bool {
    tagged(a) == tagged(b)
}

/// The quality table cut down to one language pair, so `tiers` ranks only what
/// was measured for the pair the user translates.
pub fn pair_table(from: &str, to: &str) -> model_quality::Table {
    let full = model_quality::table();
    let key = format!("{}-{}", from.to_lowercase(), to.to_lowercase());
    model_quality::Table {
        schema: full.schema,
        measured: full.measured.clone(),
        method: full.method.clone(),
        pairs: full
            .pairs
            .iter()
            .filter(|(k, _)| **k == key)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    }
}

/// The local translation models in tiers for this machine and this language
/// pair. First run and Settings both rank through this, so a model is
/// recommended only with a measurement for the pair.
pub fn translation_tiers(
    hw: &Hardware,
    from: &str,
    to: &str,
) -> Vec<(&'static CatalogModel, Tier)> {
    tiers(hw, Source::Ollama, &pair_table(from, to))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::model::CATALOG;

    fn hw(vram_mb: Option<u64>) -> Hardware {
        Hardware {
            gpu: vram_mb.map(|v| Gpu {
                name: "Test GPU".into(),
                vram_mb: v,
                vendor: Vendor::Nvidia,
            }),
            ram_mb: Some(16_000),
        }
    }

    fn tier_of(t: &[(&CatalogModel, Tier)], name: &str) -> Tier {
        t.iter().find(|(m, _)| m.name == name).unwrap().1
    }

    #[test]
    fn recommendations_need_a_measurement_for_the_pair() {
        let h = hw(Some(8192));
        // en→tr is measured: something is recommended, with a measurement.
        let en_tr = translation_tiers(&h, "en", "tr");
        assert!(en_tr.iter().any(|(_, t)| *t == Tier::Recommended));
        // tr→en has none: nothing is recommended, so no row can read both
        // "recommended" and "not measured".
        for (from, to) in [("tr", "en"), ("de", "fr"), ("en", "en")] {
            let rows = translation_tiers(&h, from, to);
            assert!(
                rows.iter().all(|(_, t)| *t != Tier::Recommended),
                "{from}-{to}"
            );
        }
        for (m, t) in &en_tr {
            if *t == Tier::Recommended {
                let q = m.quality_ref.as_deref().unwrap();
                assert!(model_quality::lookup("openai_compat", q, "en", "tr").is_some());
            }
        }
    }

    #[test]
    fn ollama_names_match_with_or_without_latest() {
        assert!(same_model("llama3", "llama3:latest"));
        assert!(same_model("gemma4:e4b", "gemma4:e4b"));
        assert!(!same_model("gemma4:e4b", "gemma4:e2b"));
        assert!(!same_model("llama3", "llama3:8b"));
    }

    #[test]
    fn parse_nvidia_smi_cases() {
        assert_eq!(
            parse_nvidia_smi("NVIDIA GeForce RTX 4060, 8188\n")
                .unwrap()
                .vram_mb,
            8188
        );
        assert_eq!(parse_nvidia_smi("A, 4096\nB, 12288\n").unwrap().name, "B");
        assert!(parse_nvidia_smi("").is_none());
        assert!(parse_nvidia_smi("NVIDIA-SMI has failed").is_none());
        assert!(parse_nvidia_smi("X, [N/A]\n").is_none());
        assert_eq!(
            parse_nvidia_smi("junk\nGood Card, 6144\n").unwrap().name,
            "Good Card"
        );
    }

    #[test]
    fn parse_meminfo_reads_total() {
        assert_eq!(parse_meminfo("MemTotal:       32768000 kB\n"), Some(32000));
        assert_eq!(parse_meminfo("MemFree: 5 kB\n"), None);
        assert_eq!(parse_meminfo(""), None);
    }

    #[test]
    fn catalog_parses_and_matches_whisper_sizes() {
        let c = catalog();
        assert!(c.iter().any(|m| m.source == Source::Ollama));
        for m in c {
            assert!(!m.verified.date.is_empty() && m.verified.url.starts_with("https://"));
            assert!(m.need_vram_mb >= m.size_mb || m.source == Source::Whisper);
            if let Some(q) = &m.quality_ref {
                assert!(
                    model_quality::lookup("openai_compat", q, "en", "tr").is_some(),
                    "{q} not in model-quality.json"
                );
            }
        }
        for m in c.iter().filter(|m| m.source == Source::Whisper) {
            let w = CATALOG
                .iter()
                .find(|w| w.name == m.name)
                .unwrap_or_else(|| panic!("{} not in asr CATALOG", m.name));
            let mib = (w.size + 524_288) / (1024 * 1024);
            assert!(
                m.size_mb.abs_diff(mib) <= 1,
                "{}: {} vs {mib}",
                m.name,
                m.size_mb
            );
        }
        for w in CATALOG {
            assert!(
                c.iter()
                    .any(|m| m.source == Source::Whisper && m.name == w.name),
                "{} missing from hardware catalog",
                w.name
            );
        }
    }

    #[test]
    fn recommend_8gb_nvidia() {
        let q = model_quality::table();
        let h = hw(Some(8192));
        let o = tiers(&h, Source::Ollama, q);
        assert_eq!(tier_of(&o, "gemma4:e4b"), Tier::Recommended);
        assert_eq!(o.iter().filter(|(_, t)| *t == Tier::Recommended).count(), 1);
        assert_eq!(tier_of(&o, "gemma4:26b"), Tier::Demanding);
        assert_eq!(tier_of(&o, "translategemma:4b"), Tier::Weak);
        assert_eq!(tier_of(&o, "gemma4:e2b"), Tier::Other);
        let w = tiers(&h, Source::Whisper, q);
        assert!(matches!(
            w.iter()
                .find(|(_, t)| *t == Tier::Recommended)
                .unwrap()
                .0
                .name
                .as_str(),
            "large-v3-turbo" | "large-v3-turbo-q5_0"
        ));
        assert_eq!(w.iter().filter(|(_, t)| *t == Tier::Recommended).count(), 1);
    }

    #[test]
    fn recommend_with_unknown_hardware() {
        let q = model_quality::table();
        let h = Hardware::default();
        let o = tiers(&h, Source::Ollama, q);
        assert!(o.iter().all(|(_, t)| *t != Tier::Recommended));
        assert!(o.iter().all(|(_, t)| *t != Tier::Demanding));
        let w = tiers(&h, Source::Whisper, q);
        assert_eq!(tier_of(&w, "small-q5_1"), Tier::Recommended);
        assert_eq!(w.iter().filter(|(_, t)| *t == Tier::Recommended).count(), 1);
    }

    #[test]
    fn small_gpu_recommends_nothing_local() {
        let o = tiers(&hw(Some(2048)), Source::Ollama, model_quality::table());
        assert!(o.iter().all(|(_, t)| *t != Tier::Recommended));
    }

    #[tokio::test(start_paused = true)]
    async fn detect_times_out() {
        let start = tokio::time::Instant::now();
        let gpu = nvidia_gpu(std::future::pending::<Option<String>>).await;
        assert!(gpu.is_none());
        assert_eq!(start.elapsed(), SMI_TIMEOUT);
    }

    #[tokio::test(start_paused = true)]
    async fn runner_output_and_failure() {
        let ok = nvidia_gpu(|| async { Some("RTX, 8192\n".to_owned()) }).await;
        assert_eq!(ok.unwrap().vram_mb, 8192);
        assert!(nvidia_gpu(|| async { None }).await.is_none());
        assert!(
            nvidia_gpu(|| async { Some("garbage".to_owned()) })
                .await
                .is_none()
        );
    }

    /// Real machine probe: `cargo test hardware::tests::real_detect -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "runs the real nvidia-smi"]
    async fn real_detect() {
        println!("{:?}", detect().await);
    }
}
