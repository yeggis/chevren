//! Manual end-to-end check of the Whisper path against a real YouTube video
//! that has neither subtitles nor automatic captions (network, GPU/CPU model
//! and the user's API key).
//!
//! Run: `CHEVREN_E2E_WHISPER_URL=<url> cargo test --release --features cuda \
//!       --test e2e_whisper -- --ignored --nocapture`

use chevren::app::{Deps, RunOptions, run};
use chevren::cache::Cache;
use chevren::config::Config;
use chevren::cue::Origin;

#[ignore]
#[tokio::test]
async fn real_captionless_video_gets_whisper_subtitles() {
    let Ok(url) = std::env::var("CHEVREN_E2E_WHISPER_URL") else {
        eprintln!("CHEVREN_E2E_WHISPER_URL not set; skipping");
        return;
    };
    let cache_dir = tempfile::tempdir().unwrap();
    let mut deps = Deps::real();
    deps.cache = Cache::new(cache_dir.path().to_path_buf());
    let cfg = Config::load_or_init(&deps.config_path).unwrap();

    let started = std::time::Instant::now();
    let report = run(
        &url,
        RunOptions {
            no_play: true,
            from: None,
            to: None,
            ..Default::default()
        },
        &deps,
    )
    .await
    .unwrap_or_else(|e| panic!("run failed: {}", e.user_message()));
    let elapsed = started.elapsed();
    assert!(!report.from_cache, "fresh cache must not hit");

    let file = deps
        .cache
        .read_cues(&report.video_id, &report.lang)
        .unwrap()
        .expect("cues.json written");
    assert!(!file.cues.is_empty(), "no cues");

    let rules = &cfg.layout;
    let mut prev_end = 0u64;
    for (k, c) in file.cues.iter().enumerate() {
        assert_eq!(c.origin, Origin::Whisper, "cue {k} is not Whisper");
        assert!(c.end_ms > c.start_ms, "cue {k} has no duration");
        assert!(c.start_ms >= prev_end, "cue {k} overlaps the previous one");
        prev_end = c.end_ms;
        let lines: Vec<&str> = c.text.split('\n').collect();
        assert!(lines.len() <= rules.max_lines, "cue {k}: {:?}", c.text);
        for l in lines {
            assert!(
                l.chars().count() <= rules.max_chars_per_line || !l.contains(' '),
                "cue {k} line too long: {l:?}"
            );
        }
    }

    println!("--- chevren whisper e2e ---");
    println!("url: {url}");
    println!("video: {} lang: {}", report.video_id, report.lang);
    println!("cues: {}", file.cues.len());
    println!("untranslated: {}", report.untranslated);
    println!(
        "windows: {}/{:?}",
        file.windows_done.len(),
        file.whisper_total_windows
    );
    println!(
        "first cue: {} --> {} ms",
        file.cues[0].start_ms, file.cues[0].end_ms
    );
    println!("total run: {:.1} s", elapsed.as_secs_f32());
    for c in file.cues.iter().take(6) {
        println!(
            "  [{} --> {}] {}",
            c.start_ms,
            c.end_ms,
            c.text.replace('\n', " / ")
        );
    }
}
