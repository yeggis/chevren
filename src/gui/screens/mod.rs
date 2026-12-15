//! Screens of GUI v3. Built only from `gui::ui` controls.

pub mod first_run;
pub mod jobs;
pub mod library;
pub mod quota;
pub mod settings;

#[cfg(test)]
mod tests {
    use std::path::Path;

    fn banned() -> [String; 5] {
        [
            concat!("ui.", "button(").to_string(),
            concat!("Button", "::new(").to_string(),
            concat!("ui.small", "_button(").to_string(),
            concat!("ui.selectable", "_label(").to_string(),
            concat!("ui.check", "box(").to_string(),
        ]
    }

    fn scan(dir: &Path, bad: &mut Vec<String>) {
        let pats = banned();
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                scan(&p, bad);
            } else if p.extension().is_some_and(|x| x == "rs") {
                let src = std::fs::read_to_string(&p).unwrap();
                for (i, line) in src.lines().enumerate() {
                    if line.trim_start().starts_with("//") {
                        continue;
                    }
                    if pats.iter().any(|b| line.contains(b.as_str())) {
                        bad.push(format!("{}:{}", p.display(), i + 1));
                    }
                }
            }
        }
    }

    #[test]
    fn screens_use_only_gui_ui_controls() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui/screens");
        let mut bad = Vec::new();
        scan(&dir, &mut bad);
        assert!(bad.is_empty(), "raw egui controls in screens: {bad:?}");
    }

    #[test]
    fn guard_catches_a_raw_control() {
        let dir = std::env::temp_dir().join(format!("chevren-guard-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("x.rs"),
            format!(
                "fn f() {{ {}\"a\") }}\n// {}\"b\")\n",
                concat!("ui.", "button("),
                concat!("ui.", "button(")
            ),
        )
        .unwrap();
        let mut bad = Vec::new();
        scan(&dir, &mut bad);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(bad.len(), 1);
    }
}
