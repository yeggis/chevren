//! The single translation queue: a pure state machine (no IO, no threads).
//! The session actor drives it and persists what `changed` reports.

use crate::cache::{JobMeta, JobState, Listing};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub video_id: String,
    pub input: String,
    pub meta: JobMeta,
}

/// What the actor should do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    Start(String),
    Idle,
}

/// Jobs kept sorted by `meta.seq`.
#[derive(Debug, Default)]
pub struct Queue {
    jobs: Vec<Job>,
    dirty: Vec<String>,
}

impl Queue {
    /// Jobs found in the cache; a `Running` job (the app died) becomes
    /// `Queued`, keeping its place.
    pub fn from_cache(listing: &[Listing]) -> Queue {
        let mut q = Queue::default();
        for l in listing {
            let Some(meta) = &l.job else { continue };
            // No way to re-run it (local file without a stored source): skip.
            let Some(input) = crate::gui::launcher::open_input(l) else {
                continue;
            };
            let mut meta = meta.clone();
            if meta.state == JobState::Running {
                meta.state = JobState::Queued;
                q.mark(&l.id);
            }
            q.jobs.push(Job {
                video_id: l.id.clone(),
                input,
                meta,
            });
        }
        q.sort();
        q
    }

    fn sort(&mut self) {
        self.jobs.sort_by_key(|j| j.meta.seq);
    }

    fn mark(&mut self, id: &str) {
        if !self.dirty.iter().any(|d| d == id) {
            self.dirty.push(id.to_string());
        }
    }

    fn max_seq(&self) -> Option<i64> {
        self.jobs.iter().map(|j| j.meta.seq).max()
    }

    fn idx(&self, id: &str) -> Option<usize> {
        self.jobs.iter().position(|j| j.video_id == id)
    }

    /// The video being watched goes to the front and runs; any other
    /// running job waits.
    pub fn watch(
        &mut self,
        video_id: &str,
        input: &str,
        lang: &str,
        from: Option<String>,
        pin_model: Option<String>,
    ) {
        let others_min = self
            .jobs
            .iter()
            .filter(|j| j.video_id != video_id)
            .map(|j| j.meta.seq)
            .min();
        let seq = others_min.map_or(0, |m| m - 1);
        let demoted: Vec<String> = self
            .jobs
            .iter_mut()
            .filter(|j| j.video_id != video_id && j.meta.state == JobState::Running)
            .map(|j| {
                j.meta.state = JobState::Queued;
                j.video_id.clone()
            })
            .collect();
        for id in demoted {
            self.mark(&id);
        }
        let meta = JobMeta {
            state: JobState::Running,
            lang: lang.to_string(),
            from,
            pin_model,
            seq,
            error: None,
        };
        match self.idx(video_id) {
            Some(i) => {
                self.jobs[i].input = input.to_string();
                self.jobs[i].meta = meta;
            }
            None => self.jobs.push(Job {
                video_id: video_id.to_string(),
                input: input.to_string(),
                meta,
            }),
        }
        self.sort();
        self.mark(video_id);
    }

    /// Adds a queued job at the back; an existing job is resumed instead.
    pub fn enqueue(
        &mut self,
        video_id: &str,
        input: &str,
        lang: &str,
        from: Option<String>,
        pin_model: Option<String>,
    ) {
        if self.idx(video_id).is_some() {
            self.resume(video_id);
            return;
        }
        let seq = self.max_seq().map_or(0, |m| m + 1);
        self.jobs.push(Job {
            video_id: video_id.to_string(),
            input: input.to_string(),
            meta: JobMeta {
                state: JobState::Queued,
                lang: lang.to_string(),
                from,
                pin_model,
                seq,
                error: None,
            },
        });
        self.mark(video_id);
    }

    fn set_state(&mut self, id: &str, allowed: &[JobState], to: JobState) -> bool {
        let Some(i) = self.idx(id) else { return false };
        if !allowed.contains(&self.jobs[i].meta.state) {
            return false;
        }
        self.jobs[i].meta.state = to;
        self.jobs[i].meta.error = None;
        self.mark(id);
        true
    }

    pub fn pause(&mut self, id: &str) -> bool {
        self.set_state(id, &[JobState::Running, JobState::Queued], JobState::Paused)
    }

    /// Every running or queued job waits; the paused ids, in queue order.
    pub fn pause_all(&mut self) -> Vec<String> {
        let ids: Vec<String> = self
            .jobs
            .iter()
            .filter(|j| matches!(j.meta.state, JobState::Running | JobState::Queued))
            .map(|j| j.video_id.clone())
            .collect();
        for id in &ids {
            self.pause(id);
        }
        ids
    }

    pub fn resume(&mut self, id: &str) -> bool {
        let Some(i) = self.idx(id) else { return false };
        match self.jobs[i].meta.state {
            JobState::Paused | JobState::Failed => {
                self.set_state(id, &[JobState::Paused, JobState::Failed], JobState::Queued)
            }
            JobState::Cancelled => {
                let seq = self.max_seq().unwrap_or(0) + 1;
                self.jobs[i].meta.seq = seq;
                self.jobs[i].meta.state = JobState::Queued;
                self.jobs[i].meta.error = None;
                self.sort();
                self.mark(id);
                true
            }
            _ => false,
        }
    }

    pub fn cancel(&mut self, id: &str) -> bool {
        self.set_state(
            id,
            &[JobState::Running, JobState::Queued, JobState::Paused],
            JobState::Cancelled,
        )
    }

    /// The job is done: it leaves the queue.
    pub fn finished(&mut self, id: &str) {
        self.remove(id);
    }

    pub fn failed(&mut self, id: &str, msg: String) {
        if let Some(i) = self.idx(id) {
            self.jobs[i].meta.state = JobState::Failed;
            self.jobs[i].meta.error = Some(msg);
            self.mark(id);
        }
    }

    pub fn remove(&mut self, id: &str) {
        if let Some(i) = self.idx(id) {
            self.jobs.remove(i);
            self.mark(id);
        }
    }

    /// The lowest-`seq` job that is `Running` or `Queued`.
    pub fn next(&self) -> Next {
        self.jobs
            .iter()
            .find(|j| matches!(j.meta.state, JobState::Running | JobState::Queued))
            .map_or(Next::Idle, |j| Next::Start(j.video_id.clone()))
    }

    /// A queued job starts running (the actor began its run).
    pub fn start(&mut self, id: &str) -> bool {
        if self
            .get(id)
            .is_some_and(|j| j.meta.state == JobState::Running)
        {
            return true;
        }
        self.set_state(id, &[JobState::Queued], JobState::Running)
    }

    /// Every job, in queue order.
    pub fn iter(&self) -> impl Iterator<Item = &Job> {
        self.jobs.iter()
    }

    pub fn get(&self, id: &str) -> Option<&Job> {
        self.jobs.iter().find(|j| j.video_id == id)
    }

    /// Jobs mutated since the last call, each once; a removed job is
    /// `(id, None)`. Clears the record.
    pub fn changed(&mut self) -> Vec<(String, Option<JobMeta>)> {
        std::mem::take(&mut self.dirty)
            .into_iter()
            .map(|id| {
                let meta = self.get(&id).map(|j| j.meta.clone());
                (id, meta)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q3() -> Queue {
        let mut q = Queue::default();
        q.enqueue("a", "A", "tr", None, None);
        q.enqueue("b", "B", "tr", None, None);
        q.enqueue("c", "C", "tr", None, None);
        q
    }

    fn state(q: &Queue, id: &str) -> JobState {
        q.get(id).unwrap().meta.state
    }

    fn listing(id: &str, job: Option<JobMeta>) -> Listing {
        Listing {
            id: id.into(),
            meta: None,
            langs: vec![],
            bytes: 0,
            legacy: false,
            position_secs: 0,
            thumbnail: None,
            duration_secs: None,
            covered_secs: Default::default(),
            job,
            prev_langs: vec![],
            channel_name: None,
            channel_url: None,
            channel_avatar: None,
        }
    }

    fn jm(state: JobState, seq: i64) -> JobMeta {
        JobMeta {
            state,
            lang: "tr".into(),
            from: None,
            pin_model: None,
            seq,
            error: None,
        }
    }

    #[test]
    fn pause_all_pauses_running_and_queued_only() {
        let mut q = Queue::default();
        q.enqueue("a", "A", "tr", None, None);
        q.enqueue("b", "B", "tr", None, None);
        q.enqueue("c", "C", "tr", None, None);
        q.start("a");
        q.cancel("c");
        assert_eq!(q.pause_all(), vec!["a".to_string(), "b".to_string()]);
        assert_eq!(state(&q, "a"), JobState::Paused);
        assert_eq!(state(&q, "b"), JobState::Paused);
        assert_eq!(state(&q, "c"), JobState::Cancelled);
        assert_eq!(q.next(), Next::Idle);
    }

    #[test]
    fn enqueue_adds_to_back() {
        let mut q = q3();
        assert_eq!(q.get("c").unwrap().meta.seq, 2);
        q.enqueue("a", "A", "tr", None, None);
        assert_eq!(q.jobs.len(), 3);
        q.pause("a");
        q.enqueue("a", "A", "tr", None, None);
        assert_eq!(state(&q, "a"), JobState::Queued);
        assert_eq!(q.get("a").unwrap().meta.seq, 0);
    }

    #[test]
    fn enqueueing_the_same_video_twice_keeps_one_job() {
        let mut q = q3();
        q.enqueue("z", "Z", "tr", Some("en".into()), None);
        q.enqueue("z", "Z", "de", Some("fr".into()), None);
        assert_eq!(q.jobs.iter().filter(|j| j.video_id == "z").count(), 1);
        assert_eq!(q.jobs.len(), 4);
        // The first request stands.
        assert_eq!(q.get("z").unwrap().meta.lang, "tr");
    }

    #[test]
    fn watch_moves_to_front_and_queues_running() {
        let mut q = q3();
        q.watch("a", "A", "tr", None, None);
        q.watch("c", "C", "tr", None, None);
        assert_eq!(state(&q, "c"), JobState::Running);
        assert_eq!(state(&q, "a"), JobState::Queued);
        assert_eq!(q.next(), Next::Start("c".into()));
        assert!(q.get("c").unwrap().meta.seq < q.get("a").unwrap().meta.seq);
        q.watch("new", "N", "tr", None, None);
        assert_eq!(q.next(), Next::Start("new".into()));
        assert_eq!(state(&q, "c"), JobState::Queued);
    }

    #[test]
    fn pause_keeps_place_resume_returns_there() {
        let mut q = q3();
        assert!(q.pause("a"));
        assert_eq!(q.next(), Next::Start("b".into()));
        assert!(q.resume("a"));
        assert_eq!(q.get("a").unwrap().meta.seq, 0);
        assert_eq!(q.next(), Next::Start("a".into()));
        assert!(!q.resume("a"));
    }

    #[test]
    fn cancel_never_auto_next() {
        let mut q = q3();
        for id in ["a", "b", "c"] {
            assert!(q.cancel(id));
        }
        assert_eq!(q.next(), Next::Idle);
        assert!(!q.pause("a"));
    }

    #[test]
    fn cancelled_resume_goes_to_back() {
        let mut q = q3();
        q.cancel("a");
        assert!(q.resume("a"));
        assert_eq!(q.get("a").unwrap().meta.seq, 3);
        assert_eq!(q.next(), Next::Start("b".into()));
    }

    #[test]
    fn failed_skipped_by_next() {
        let mut q = q3();
        q.failed("a", "boom".into());
        assert_eq!(q.get("a").unwrap().meta.error.as_deref(), Some("boom"));
        assert_eq!(q.next(), Next::Start("b".into()));
        assert!(q.resume("a"));
        assert_eq!(q.get("a").unwrap().meta.error, None);
        assert_eq!(q.next(), Next::Start("a".into()));
    }

    #[test]
    fn startup_running_becomes_queued_in_seq_order() {
        let (x, y) = ("xxxxxxxxxx1", "yyyyyyyyyy1");
        let rows = vec![
            listing(x, Some(jm(JobState::Running, 5))),
            listing("none", None),
            listing(y, Some(jm(JobState::Running, 2))),
            listing("dddddddddd1", Some(jm(JobState::Paused, 3))),
            // A local file without a stored source cannot be re-run.
            listing("local", Some(jm(JobState::Queued, 1))),
        ];
        let mut q = Queue::from_cache(&rows);
        assert_eq!(state(&q, x), JobState::Queued);
        assert_eq!(state(&q, y), JobState::Queued);
        assert!(q.get("local").is_none());
        assert_eq!(q.next(), Next::Start(y.into()));
        assert_eq!(
            q.get("dddddddddd1").unwrap().input,
            "https://www.youtube.com/watch?v=dddddddddd1"
        );
        let ch: Vec<_> = q.changed().into_iter().map(|(i, _)| i).collect();
        assert_eq!(ch, [x, y]);
    }

    #[test]
    fn changed_reports_each_mutation_once() {
        let mut q = q3();
        q.changed();
        q.pause("a");
        q.resume("a");
        q.cancel("b");
        let ch = q.changed();
        assert_eq!(ch.len(), 2);
        assert_eq!(ch[0].0, "a");
        assert_eq!(ch[0].1.as_ref().unwrap().state, JobState::Queued);
        assert_eq!(ch[1].1.as_ref().unwrap().state, JobState::Cancelled);
        assert!(q.changed().is_empty());
        q.finished("c");
        q.remove("a");
        q.remove("zzz");
        assert_eq!(
            q.changed(),
            vec![("c".to_string(), None), ("a".to_string(), None)]
        );
    }
}
