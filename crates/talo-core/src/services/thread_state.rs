//! What the list of threads says about each one (HU #6): its state, its section, its place and its
//! times. Pure rules: the caller knows what happens in each thread and what time it is.

use std::cmp::Reverse;
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};

use crate::models::RunResult;

/// What happens in a thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity {
    /// Its agent waits to be allowed to do something.
    pub approval: bool,
    /// Its agent waits for an answer.
    pub question: bool,
    /// How its last reply ended, if nobody saw it yet.
    pub unseen: Option<RunResult>,
    /// How long its reply has been running.
    pub running: Option<Duration>,
    /// When something last happened in it.
    pub last: SystemTime,
}

/// The only state a thread shows, by priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Approval,
    Question,
    Failed,
    Working,
    Done,
    /// Nothing to say but when it was last active.
    Idle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Active,
    /// It replies and waits for nothing from me.
    Working,
}

/// The threads of each section, in order.
#[derive(Debug, Clone)]
pub struct Sections<T> {
    pub active: Vec<(T, Activity)>,
    pub working: Vec<(T, Activity)>,
}

impl Activity {
    pub fn state(&self) -> State {
        if self.approval {
            State::Approval
        } else if self.question {
            State::Question
        } else if self.unseen == Some(RunResult::Failed) {
            State::Failed
        } else if self.running.is_some() {
            State::Working
        } else if self.unseen == Some(RunResult::Completed) {
            State::Done
        } else {
            State::Idle
        }
    }

    pub fn section(&self) -> Section {
        if self.running.is_some() && !self.approval && !self.question {
            Section::Working
        } else {
            Section::Active
        }
    }
}

impl State {
    /// What it shows: `Approval`, `Working 2m`, or how long ago `activity` was.
    pub fn label(self, activity: &Activity, now: SystemTime) -> String {
        match self {
            Self::Approval => "Approval".into(),
            Self::Question => "Question".into(),
            Self::Failed => "Failed".into(),
            Self::Working => format!(
                "Working {}",
                running_time(activity.running.unwrap_or_default())
            ),
            Self::Done => "Done".into(),
            Self::Idle => age(activity.last, now),
        }
    }

    /// Its group in `Active`: who waits for me first, then what failed, then the rest.
    fn group(self) -> u8 {
        match self {
            Self::Approval | Self::Question => 0,
            Self::Failed => 1,
            Self::Working | Self::Done | Self::Idle => 2,
        }
    }
}

/// Puts each thread in its section. `Active` goes by group, then the latest activity first;
/// `Working`, the reply that started last first. Ties stay as they came.
pub fn arrange<T>(threads: impl IntoIterator<Item = (T, Activity)>) -> Sections<T> {
    let (mut working, mut active): (Vec<_>, Vec<_>) = threads
        .into_iter()
        .partition(|(_, activity)| activity.section() == Section::Working);
    working.sort_by_key(|(_, activity)| activity.running);
    active.sort_by_key(|(_, activity)| (activity.state().group(), Reverse(activity.last)));
    Sections { active, working }
}

/// How long ago `last` was: `now`, `2m`, `3h`, `5d`. What is later than `now` is `now`.
pub fn age(last: SystemTime, now: SystemTime) -> String {
    let minutes = now.duration_since(last).unwrap_or_default().as_secs() / 60;
    match (minutes, minutes / 60) {
        (0, _) => "now".into(),
        (_, 0) => format!("{minutes}m"),
        (_, hours @ 1..24) => format!("{hours}h"),
        (_, hours) => format!("{}d", hours / 24),
    }
}

/// How long a run has taken: `12s`, `2m`, `1h`, `1h 5m`.
pub fn running_time(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
    match (hours, minutes) {
        (0, 0) => format!("{seconds}s"),
        (0, _) => format!("{minutes}m"),
        (_, 0) => format!("{hours}h"),
        _ => format!("{hours}h {minutes}m"),
    }
}

/// The first line of a request or an error that says something, trimmed: not the empty ones nor
/// those with only marks, such as the `{` of a JSON.
pub fn first_line(text: &str) -> Option<&str> {
    text.lines()
        .map(str::trim)
        .find(|line| line.contains(char::is_alphanumeric))
}

/// A time as the database stores it (`updated_at`); the oldest one if it is not a time.
pub fn timestamp(stored: &str) -> SystemTime {
    stored
        .parse::<DateTime<Utc>>()
        .map_or(SystemTime::UNIX_EPOCH, SystemTime::from)
}
