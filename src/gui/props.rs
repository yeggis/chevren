//! The player's observed properties, as last reported by mpv's event thread.
//!
//! The UI thread reads these instead of asking mpv: a synchronous
//! `mpv_get_property` waits for the mpv core, and the core can be waiting for
//! the video output, which waits for this very thread to render (a deadlock).

use std::collections::HashMap;
use std::sync::Mutex;

/// One property's value as mpv reported it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PropValue {
    Num(f64),
    Flag(bool),
}

/// Properties the window needs, with the format they are observed in.
pub const OBSERVED: &[(&str, ObservedAs)] = &[
    ("time-pos", ObservedAs::Num),
    ("duration", ObservedAs::Num),
    ("pause", ObservedAs::Flag),
    ("volume", ObservedAs::Num),
    ("mute", ObservedAs::Flag),
    ("paused-for-cache", ObservedAs::Flag),
    ("dwidth", ObservedAs::Num),
    ("dheight", ObservedAs::Num),
    ("sub-visibility", ObservedAs::Flag),
    ("sub-margin-y", ObservedAs::Num),
    ("sub-font-size", ObservedAs::Num),
    ("osd-dimensions/h", ObservedAs::Num),
    ("osd-dimensions/mt", ObservedAs::Num),
    ("osd-dimensions/mb", ObservedAs::Num),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservedAs {
    Num,
    Flag,
}

#[derive(Default)]
pub struct PropCache {
    map: Mutex<HashMap<String, PropValue>>,
}

impl PropCache {
    /// Records a new value; `None` means mpv has none now (e.g. nothing loaded).
    /// Returns whether the stored value changed.
    pub fn set(&self, name: &str, value: Option<PropValue>) -> bool {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        match value {
            Some(v) => map.insert(name.to_string(), v) != Some(v),
            None => map.remove(name).is_some(),
        }
    }

    pub fn f64(&self, name: &str) -> Option<f64> {
        match self.map.lock().unwrap_or_else(|e| e.into_inner()).get(name) {
            Some(PropValue::Num(v)) if v.is_finite() => Some(*v),
            _ => None,
        }
    }

    pub fn flag(&self, name: &str) -> Option<bool> {
        match self.map.lock().unwrap_or_else(|e| e.into_inner()).get(name) {
            Some(PropValue::Flag(v)) => Some(*v),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_event_thread_stored() {
        let c = PropCache::default();
        assert_eq!(c.f64("volume"), None);
        assert!(c.set("volume", Some(PropValue::Num(80.0))));
        assert!(!c.set("volume", Some(PropValue::Num(80.0))));
        assert_eq!(c.f64("volume"), Some(80.0));
        assert!(c.set("pause", Some(PropValue::Flag(true))));
        assert_eq!(c.flag("pause"), Some(true));
        // The wrong kind of read finds nothing.
        assert_eq!(c.flag("volume"), None);
        assert_eq!(c.f64("pause"), None);
    }

    #[test]
    fn an_unset_property_reads_as_none() {
        let c = PropCache::default();
        c.set("time-pos", Some(PropValue::Num(3.0)));
        assert!(c.set("time-pos", None));
        assert_eq!(c.f64("time-pos"), None);
        assert!(!c.set("time-pos", None));
    }

    #[test]
    fn non_finite_numbers_are_not_values() {
        let c = PropCache::default();
        c.set("duration", Some(PropValue::Num(f64::NAN)));
        assert_eq!(c.f64("duration"), None);
    }
}
