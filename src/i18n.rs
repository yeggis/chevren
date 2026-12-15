//! Interface language (Turkish / English): the global choice, the system
//! language detection and the `texts!` macro that keeps both languages of a
//! text side by side. The interface language is independent of the
//! translation direction (`source_lang` / `target_lang`).

use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A concrete interface language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Tr,
    En,
}

/// The stored choice: follow the system or pin a language.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UiLang {
    #[default]
    System,
    Tr,
    En,
}

impl UiLang {
    pub fn as_str(self) -> &'static str {
        match self {
            UiLang::System => "system",
            UiLang::Tr => "tr",
            UiLang::En => "en",
        }
    }

    /// Unknown values read as `System`.
    pub fn parse(s: &str) -> UiLang {
        match s.trim().to_lowercase().as_str() {
            "tr" => UiLang::Tr,
            "en" => UiLang::En,
            _ => UiLang::System,
        }
    }
}

impl Serialize for UiLang {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for UiLang {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<UiLang, D::Error> {
        // A value of any other type (or an unknown word) is not an error: the
        // settings file stays usable and the language follows the system.
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Text(String),
            Other(serde::de::IgnoredAny),
        }
        Ok(match Raw::deserialize(d)? {
            Raw::Text(s) => UiLang::parse(&s),
            Raw::Other(_) => UiLang::System,
        })
    }
}

const UNSET: u8 = 0;
#[cfg_attr(test, allow(dead_code))]
const TR: u8 = 1;
const EN: u8 = 2;
static LANG: AtomicU8 = AtomicU8::new(UNSET);

#[cfg(test)]
thread_local! {
    /// Tests pin the language per thread, so parallel tests never see each
    /// other's choice (and the default in tests is Turkish).
    static TEST_LANG: std::cell::Cell<Option<Lang>> = const { std::cell::Cell::new(None) };
}

#[cfg_attr(test, allow(dead_code))]
fn to_u8(l: Lang) -> u8 {
    match l {
        Lang::Tr => TR,
        Lang::En => EN,
    }
}

/// Pure resolution: a pinned language wins; the system locale maps `tr*`
/// (any case) to Turkish and everything else (or nothing) to English.
pub fn resolve(choice: UiLang, locale: Option<&str>) -> Lang {
    match choice {
        UiLang::Tr => Lang::Tr,
        UiLang::En => Lang::En,
        UiLang::System => {
            let is_tr = locale.is_some_and(|l| l.trim().to_lowercase().starts_with("tr"));
            if is_tr { Lang::Tr } else { Lang::En }
        }
    }
}

/// The system language (`LC_ALL` / `LANG` on Unix), if any.
pub fn system_locale() -> Option<String> {
    sys_locale::get_locale()
}

/// The language in force. Unset until `set`; then it follows the system.
pub fn lang() -> Lang {
    // Test builds read a per-thread override (see `test_lock`); a thread spawned
    // inside a test therefore sees the default (Turkish), not the locked language.
    #[cfg(test)]
    {
        if let Some(l) = TEST_LANG.with(|c| c.get()) {
            return l;
        }
        // Tests default to Turkish: most existing assertions read Turkish text.
        match LANG.load(Ordering::Relaxed) {
            EN => Lang::En,
            _ => Lang::Tr,
        }
    }
    #[cfg(not(test))]
    {
        match LANG.load(Ordering::Relaxed) {
            TR => Lang::Tr,
            EN => Lang::En,
            _ => {
                let l = resolve(UiLang::System, system_locale().as_deref());
                LANG.store(to_u8(l), Ordering::Relaxed);
                l
            }
        }
    }
}

/// A number written for display (`"1.5 GB"`): Turkish uses the decimal comma.
pub fn decimal_mark(s: String) -> String {
    match lang() {
        Lang::Tr => s.replace('.', ","),
        Lang::En => s,
    }
}

/// Sets the language in force from the stored choice.
pub fn set(choice: UiLang) {
    set_lang(resolve(choice, system_locale().as_deref()));
}

/// Sets an already resolved language.
pub fn set_lang(l: Lang) {
    #[cfg(test)]
    {
        TEST_LANG.with(|c| c.set(Some(l)));
    }
    #[cfg(not(test))]
    {
        LANG.store(to_u8(l), Ordering::Relaxed);
    }
}

/// Test helper: pins the language for the calling test and holds a lock so
/// tests that exercise the global state one at a time never overlap. The
/// guard restores the previous language when it drops.
#[cfg(test)]
pub(crate) struct TestLang {
    _lock: std::sync::MutexGuard<'static, ()>,
    prev: Option<Lang>,
}

#[cfg(test)]
impl Drop for TestLang {
    fn drop(&mut self) {
        TEST_LANG.with(|c| c.set(self.prev));
    }
}

#[cfg(test)]
pub(crate) fn test_lock(l: Lang) -> TestLang {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let prev = TEST_LANG.with(|c| c.replace(Some(l)));
    TestLang { _lock: lock, prev }
}

/// Declares a table of texts in both languages:
///
/// ```ignore
/// texts! { pub struct Texts; open: "İzle", "Watch"; }
/// ```
///
/// This yields `Texts`, `TR`, `EN` and `Texts::pairs()` ((key, tr, en)). A
/// row missing a language does not compile.
macro_rules! texts {
    (
        $(#[$smeta:meta])*
        $svis:vis struct $sname:ident ;
        $( $(#[$m:meta])* $field:ident : $tr:literal , $en:literal ; )*
    ) => {
        $(#[$smeta])*
        $svis struct $sname {
            $( $(#[$m])* pub $field: &'static str, )*
        }
        pub static TR: $sname = $sname { $( $field: $tr, )* };
        pub static EN: $sname = $sname { $( $field: $en, )* };
        impl $sname {
            /// (key, Turkish, English) of every text.
            #[allow(dead_code)]
            pub fn pairs() -> Vec<(&'static str, &'static str, &'static str)> {
                vec![ $( (stringify!($field), $tr, $en), )* ]
            }
        }
    };
}
pub(crate) use texts;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_locale_maps() {
        assert_eq!(resolve(UiLang::System, Some("tr_TR.UTF-8")), Lang::Tr);
        assert_eq!(resolve(UiLang::System, Some("TR")), Lang::Tr);
        assert_eq!(resolve(UiLang::System, Some("en-US")), Lang::En);
        assert_eq!(resolve(UiLang::System, Some("C")), Lang::En);
        assert_eq!(resolve(UiLang::System, Some("POSIX")), Lang::En);
        assert_eq!(resolve(UiLang::System, None), Lang::En);
        assert_eq!(resolve(UiLang::Tr, Some("en_US")), Lang::Tr);
        assert_eq!(resolve(UiLang::En, Some("tr_TR")), Lang::En);
    }

    #[test]
    fn ui_lang_round_trips_and_unknown_is_system() {
        #[derive(Deserialize, Serialize, PartialEq, Debug)]
        struct W {
            l: UiLang,
        }
        for (l, s) in [
            (UiLang::System, "system"),
            (UiLang::Tr, "tr"),
            (UiLang::En, "en"),
        ] {
            let text = toml::to_string(&W { l }).unwrap();
            assert!(text.contains(s));
            assert_eq!(toml::from_str::<W>(&text).unwrap(), W { l });
        }
        assert_eq!(toml::from_str::<W>("l = 7").unwrap().l, UiLang::System);
        assert_eq!(toml::from_str::<W>("l = \"de\"").unwrap().l, UiLang::System);
    }

    #[test]
    fn test_lock_pins_and_restores_the_language() {
        {
            let _g = test_lock(Lang::En);
            assert_eq!(lang(), Lang::En);
            set(UiLang::Tr);
            assert_eq!(lang(), Lang::Tr);
        }
        assert_eq!(lang(), Lang::Tr);
    }
}
