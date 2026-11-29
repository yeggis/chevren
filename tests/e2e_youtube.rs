//! Manual end-to-end check against a real YouTube video (network + user's API key).
//!
//! Run: `CHEVREN_E2E_URL=<url> [CHEVREN_E2E_FROM=tr CHEVREN_E2E_TO=en] \
//!       cargo test --test e2e_youtube -- --ignored --nocapture`

use chevren::app::{Deps, RunOptions, run};
use chevren::cache::Cache;
use chevren::config::Config;
use chevren::cue::Origin;
use chevren::source::youtube::{TrackChoice, fetch_info, fetch_text, select_track};
use chevren::subtitle::srt::parse_srt;
use chevren::subtitle::vtt::{clean_auto, parse_vtt};

#[ignore]
#[tokio::test]
async fn real_captioned_video_translates_aligned() {
    let Ok(url) = std::env::var("CHEVREN_E2E_URL") else {
        eprintln!("CHEVREN_E2E_URL not set; skipping real-video e2e check");
        return;
    };
    let from = std::env::var("CHEVREN_E2E_FROM").ok();
    let to = std::env::var("CHEVREN_E2E_TO").ok();

    // Real config and engines, but a throwaway cache so the user's cache is untouched
    // and the run is guaranteed to translate.
    let cache_dir = tempfile::tempdir().unwrap();
    let mut deps = Deps::real();
    deps.cache = Cache::new(cache_dir.path().to_path_buf());

    let cfg = Config::load_or_init(&deps.config_path)
        .unwrap()
        .with_langs(from.clone(), to.clone());

    // Independently compute the expected source cues.
    let info = fetch_info(&url).await.expect("fetch_info");
    let choice = select_track(&info, &cfg.source_lang, &cfg.target_lang)
        .expect("video has no usable captions");
    let (track_url, lang, origin, ready) = match choice {
        TrackChoice::Ready { lang, url } => (url, lang, Origin::Channel, true),
        TrackChoice::Translate { lang, url, origin } => (url, lang, origin, false),
    };
    let text = fetch_text(&track_url).await.expect("fetch_text");
    let mut expected = parse_vtt(&text, origin).expect("parse_vtt");
    if matches!(origin, Origin::Auto) {
        expected = clean_auto(expected);
    }
    assert!(!expected.is_empty());

    let report = run(
        &url,
        RunOptions {
            no_play: true,
            from,
            to,
        },
        &deps,
    )
    .await
    .unwrap_or_else(|e| panic!("run failed: {}", e.user_message()));
    assert!(!report.from_cache, "fresh cache must not hit");

    let srt_path = deps.cache.srt_path(&report.video_id, &report.lang);
    let got = parse_srt(
        &std::fs::read_to_string(&srt_path).unwrap(),
        Origin::Channel,
    )
    .expect("parse_srt");

    println!("--- chevren e2e evidence ---");
    println!("url: {url}");
    println!(
        "track: {lang} ({}), ready={ready}",
        match origin {
            Origin::Channel => "channel",
            Origin::Auto => "auto",
            Origin::Whisper => "whisper",
        }
    );
    println!("target: {}", report.lang);
    println!("cues: source={} output={}", expected.len(), got.len());
    println!("untranslated: {}", report.untranslated);
    let mut next = 0usize;
    for g in got.iter().take(4) {
        let Some(j) = (next..expected.len()).find(|&j| expected[j].end_ms == g.end_ms) else {
            break;
        };
        let src: Vec<String> = expected[next..=j]
            .iter()
            .map(|c| c.text.replace('\n', " "))
            .collect();
        println!(
            "  [{}..{}] {} -> {}",
            next,
            j,
            src.join(" | "),
            g.text.replace('\n', " / ")
        );
        next = j + 1;
    }

    // Sentence grouping: each output cue covers a contiguous range of source
    // cues; the ranges are ordered and together cover every source cue once.
    assert!(!got.is_empty() && got.len() <= expected.len());
    let mut next = 0usize;
    for (k, g) in got.iter().enumerate() {
        assert_eq!(
            g.start_ms, expected[next].start_ms,
            "output cue {k} does not start at source cue {next}"
        );
        let j = (next..expected.len())
            .find(|&j| expected[j].end_ms == g.end_ms)
            .unwrap_or_else(|| panic!("output cue {k} end matches no source cue end"));
        next = j + 1;
    }
    assert_eq!(next, expected.len(), "source cues left uncovered");
}
