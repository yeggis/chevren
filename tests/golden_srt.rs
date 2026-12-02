//! Golden-SRT and line-shift checks (spec §6.7): a known caption file goes
//! through the whole run with a fake engine and fake network; the written SRT
//! must match the golden file and keep every source line, in order, with
//! timestamps taken from the source.
//!
//! Set `CHEVREN_BLESS=1` to rewrite the golden file after an intended change.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use chevren::app::{Deps, RunOptions, run};
use chevren::cache::Cache;
use chevren::config::Config;
use chevren::cue::Origin;
use chevren::source::youtube::{Track, VideoInfo};
use chevren::subtitle::srt::parse_srt;
use chevren::subtitle::vtt::parse_vtt;
use chevren::translate::{Engine, EngineChain, EngineError, Slot};

const SOURCE: &str = include_str!("fixtures/golden_en.vtt");
const GOLDEN: &str = "tests/fixtures/golden_tr.srt";

/// Groups lines into sentences (a line ending in `.?!` closes a group) and
/// "translates" a group to `TR <lines joined>`. A trailing group without end
/// punctuation is reported as `open_tail`, so batch carrying is exercised.
struct Sentences {
    requests: Mutex<Vec<Vec<String>>>,
}

#[async_trait::async_trait]
impl Engine for Sentences {
    async fn complete(&self, _m: &str, _k: &str, prompt: &str) -> Result<String, EngineError> {
        let v: serde_json::Value =
            serde_json::from_str(prompt.rsplit("Input:\n").next().unwrap()).unwrap();
        let lines: Vec<String> = v["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["text"].as_str().unwrap().to_string())
            .collect();
        self.requests.lock().unwrap().push(lines.clone());
        let mut groups = Vec::new();
        let mut cur: Vec<usize> = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            cur.push(i + 1);
            if l.ends_with(['.', '?', '!']) {
                groups.push(std::mem::take(&mut cur));
            }
        }
        let open_tail = !cur.is_empty();
        if open_tail {
            groups.push(cur);
        }
        let groups: Vec<_> = groups
            .iter()
            .map(|ids| {
                let text = ids
                    .iter()
                    .map(|i| lines[i - 1].as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                serde_json::json!({"ids": ids, "text": format!("TR {text}")})
            })
            .collect();
        Ok(serde_json::json!({"groups": groups, "open_tail": open_tail}).to_string())
    }
}

async fn translated() -> (String, Vec<chevren::cue::Cue>, Arc<Sentences>) {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        first_batch_lines: 2,
        batch_lines: 4,
        ..Config::default()
    };
    let config_path = dir.path().join("config.toml");
    std::fs::write(&config_path, toml::to_string(&cfg).unwrap()).unwrap();

    let engine = Arc::new(Sentences {
        requests: Mutex::new(Vec::new()),
    });
    let mut deps = Deps::real();
    deps.config_path = config_path;
    deps.cache = Cache::new(dir.path().join("cache"));
    deps.info = Box::new(|_| {
        let mut subs = BTreeMap::new();
        subs.insert(
            "en".to_string(),
            vec![Track {
                ext: "vtt".into(),
                url: "http://fake/en.vtt".into(),
            }],
        );
        Box::pin(async move {
            Ok(VideoInfo {
                id: "golden".into(),
                title: "t".into(),
                duration: None,
                subtitles: subs,
                automatic_captions: BTreeMap::new(),
                ..VideoInfo::default()
            })
        })
    });
    deps.fetch = Box::new(|_| Box::pin(async { Ok(SOURCE.to_string()) }));
    deps.chain = Some(EngineChain::new(vec![Slot {
        engine: engine.clone(),
        model: "m".into(),
        key: "k".into(),
    }]));

    let report = run(
        "u",
        RunOptions {
            no_play: true,
            ..Default::default()
        },
        &deps,
    )
    .await
    .unwrap_or_else(|e| panic!("run failed: {}", e.user_message()));
    assert_eq!(report.untranslated, 0);
    let srt = std::fs::read_to_string(deps.cache.srt_path(&report.video_id, &report.lang)).unwrap();
    let cues = parse_srt(&srt, Origin::Channel).unwrap();
    (srt, cues, engine)
}

#[tokio::test]
async fn output_matches_the_golden_srt() {
    let (srt, _, _) = translated().await;
    if std::env::var_os("CHEVREN_BLESS").is_some() {
        std::fs::write(GOLDEN, &srt).unwrap();
    }
    // A Windows checkout may turn the golden file's LF into CRLF.
    let golden = std::fs::read_to_string(GOLDEN)
        .expect("golden file")
        .replace("\r\n", "\n");
    assert_eq!(
        srt.replace("\r\n", "\n"),
        golden,
        "output differs from {GOLDEN}"
    );
}

#[tokio::test]
async fn no_line_is_lost_shifted_or_retimed() {
    let (_, out, engine) = translated().await;
    let src = parse_vtt(SOURCE, Origin::Channel).unwrap();

    // The carried sentence really went through a second request.
    let reqs = engine.requests.lock().unwrap().clone();
    assert!(reqs.len() >= 3, "{reqs:?}");
    assert!(
        reqs[1].iter().any(|l| l == &src[1].text),
        "open tail not carried: {reqs:?}"
    );

    // Every source line appears exactly once, in order (line shift = 0).
    let joined: Vec<String> = out
        .iter()
        .map(|c| {
            c.text
                .replace('\n', " ")
                .strip_prefix("TR ")
                .unwrap_or(&c.text)
                .to_string()
        })
        .collect();
    let all_out = joined.join(" ");
    let all_src = src
        .iter()
        .map(|c| c.text.replace('\n', " "))
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(all_out, all_src);

    // Timing: each group starts when its first source cue starts, events are
    // ordered and never overlap, and nothing is invented outside the source.
    let starts: Vec<u64> = src.iter().map(|c| c.start_ms).collect();
    let mut prev_end = 0;
    for (k, c) in out.iter().enumerate() {
        assert!(starts.contains(&c.start_ms), "event {k} start invented");
        assert!(c.end_ms > c.start_ms && c.start_ms >= prev_end, "event {k}");
        prev_end = c.end_ms;
    }
    assert_eq!(out[0].start_ms, src[0].start_ms);
    assert!(prev_end <= src.last().unwrap().end_ms + 2_000);
}
