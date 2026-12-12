//! The schedules of a workspace: requests to its agent that start by themselves, once or
//! again and again.
//!
//! A schedule is a request, when it runs, and what its runs may do without a person
//! (`Grants`). A run it starts reads like any run; what it proposes within its grants is
//! applied at once, and the rest waits for a person, as do the questions it has. They are
//! kept in `.otake/agent/schedules.json`. Times of day are the server's own.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use chrono::{DateTime, Datelike as _, Days, Duration, Local, NaiveDate, NaiveTime, TimeZone as _};
use otake_core::history::Actor;
use otake_core::{now_ms, Error, Result};
use serde::{Deserialize, Serialize};

use super::runs::Grants;
use crate::instance::Access;

const FILE: &str = "schedules.json";
/// Schedules one workspace may keep.
const MOST: usize = 50;
const TITLE_MAX: usize = 80;
/// Longest request of a schedule, in characters: a workflow takes more words than a question.
pub const ASK_MAX: usize = 6000;
/// The shortest time between two runs of a schedule that repeats by the minute.
const EVERY_MIN: u32 = 15;
const EVERY_MAX: u32 = 7 * 24 * 60;
/// Times one schedule is listed in a stretch of the calendar.
const OCCURRENCES_MAX: usize = 400;
/// Times walked past to reach a stretch that lies far ahead.
const OCCURRENCE_STEPS: usize = 20_000;
const DAY_NAMES: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// When a schedule runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum When {
    /// Once, at a moment (unix milliseconds).
    Once { at: i64 },
    /// Every day at a time of day (`HH:MM`).
    Daily { time: String },
    /// On days of the week (1 Monday to 7 Sunday) at a time of day.
    Weekly { days: Vec<u8>, time: String },
    /// On a day of the month at a time of day. A month without that day runs on its last.
    Monthly { day: u8, time: String },
    /// Every so many minutes.
    Every { minutes: u32 },
}

fn time_of(text: &str) -> Result<NaiveTime> {
    NaiveTime::parse_from_str(text.trim(), "%H:%M").map_err(|_| {
        Error::invalid(format!(
            "`{text}` is not a time of day: write it as 08:30 or 17:00"
        ))
    })
}

/// A date and a time of day as a moment of the server's clock. An hour the clock skips
/// (when summer time begins) is the hour after it.
fn moment(date: NaiveDate, time: NaiveTime) -> DateTime<Local> {
    let naive = date.and_time(time);
    Local
        .from_local_datetime(&naive)
        .earliest()
        .or_else(|| {
            Local
                .from_local_datetime(&(naive + Duration::hours(1)))
                .earliest()
        })
        .unwrap_or_else(|| Local.from_utc_datetime(&naive))
}

/// The day `day` of the month `date` is in, or its last day when the month is shorter.
fn day_of_month(date: NaiveDate, day: u8) -> NaiveDate {
    (1..=u32::from(day))
        .rev()
        .find_map(|d| date.with_day(d))
        .unwrap_or(date)
}

impl When {
    /// The form it is kept in, or why it is none.
    fn checked(self) -> Result<When> {
        Ok(match self {
            When::Once { at } => When::Once { at },
            When::Daily { time } => When::Daily {
                time: time_of(&time)?.format("%H:%M").to_string(),
            },
            When::Weekly { mut days, time } => {
                days.sort_unstable();
                days.dedup();
                if days.is_empty() || days.iter().any(|day| !(1..=7).contains(day)) {
                    return Err(Error::invalid(
                        "a weekly schedule names its days: 1 for Monday to 7 for Sunday",
                    ));
                }
                When::Weekly {
                    days,
                    time: time_of(&time)?.format("%H:%M").to_string(),
                }
            }
            When::Monthly { day, time } => {
                if !(1..=31).contains(&day) {
                    return Err(Error::invalid(
                        "a monthly schedule names a day of the month, 1 to 31",
                    ));
                }
                When::Monthly {
                    day,
                    time: time_of(&time)?.format("%H:%M").to_string(),
                }
            }
            When::Every { minutes } => {
                if !(EVERY_MIN..=EVERY_MAX).contains(&minutes) {
                    return Err(Error::invalid(format!(
                        "a schedule repeats every {EVERY_MIN} minutes at the least, and every week at the most"
                    )));
                }
                When::Every { minutes }
            }
        })
    }

    /// The first time it runs after `after`. `None`: never again.
    pub fn next(&self, after: DateTime<Local>) -> Option<DateTime<Local>> {
        let today = after.date_naive();
        match self {
            When::Once { at } => Local
                .timestamp_millis_opt(*at)
                .single()
                .filter(|at| *at > after),
            When::Daily { time } => {
                let time = time_of(time).ok()?;
                (0..=1)
                    .filter_map(|ahead| today.checked_add_days(Days::new(ahead)))
                    .map(|date| moment(date, time))
                    .find(|at| *at > after)
            }
            When::Weekly { days, time } => {
                let time = time_of(time).ok()?;
                (0..=7)
                    .filter_map(|ahead| today.checked_add_days(Days::new(ahead)))
                    .filter(|date| days.contains(&(date.weekday().number_from_monday() as u8)))
                    .map(|date| moment(date, time))
                    .find(|at| *at > after)
            }
            When::Monthly { day, time } => {
                let time = time_of(time).ok()?;
                let first = today.with_day(1)?;
                (0..=2)
                    .filter_map(|ahead| first.checked_add_months(chrono::Months::new(ahead)))
                    .map(|month| moment(day_of_month(month, *day), time))
                    .find(|at| *at > after)
            }
            When::Every { minutes } => Some(after + Duration::minutes(i64::from(*minutes))),
        }
    }

    /// When it runs, in words.
    pub fn text(&self) -> String {
        match self {
            When::Once { at } => match Local.timestamp_millis_opt(*at).single() {
                Some(at) => format!("Once, on {}", at.format("%-d %B %Y at %H:%M")),
                None => "Once".to_owned(),
            },
            When::Daily { time } => format!("Every day at {time}"),
            When::Weekly { days, time } => {
                let names: Vec<&str> = days
                    .iter()
                    .filter_map(|day| DAY_NAMES.get(usize::from(*day).wrapping_sub(1)).copied())
                    .collect();
                match names.as_slice() {
                    [_, _, _, _, _, _, _] => format!("Every day at {time}"),
                    ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday"] => {
                        format!("Every working day at {time}")
                    }
                    [one] => format!("Every {one} at {time}"),
                    [first @ .., last] => {
                        format!("Every {} and {last} at {time}", first.join(", "))
                    }
                    [] => format!("Weekly at {time}"),
                }
            }
            When::Monthly { day, time } => format!("On day {day} of every month at {time}"),
            When::Every { minutes } => match (minutes / 60, minutes % 60) {
                (0, m) => format!("Every {m} minutes"),
                (1, 0) => "Every hour".to_owned(),
                (h, 0) => format!("Every {h} hours"),
                (h, m) => format!("Every {h} hours and {m} minutes"),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: String,
    pub title: String,
    /// The request its runs are given.
    pub ask: String,
    /// A folder its runs are limited to; "" for the whole workspace.
    #[serde(default)]
    pub scope: String,
    pub when: When,
    pub enabled: bool,
    #[serde(default)]
    pub grants: Grants,
    /// Who made it: a person, or the person whose run made it.
    pub by: Option<Actor>,
    /// What its runs may read and change in the workspace: what its maker might.
    pub access: Access,
    /// Made by the agent, in a run.
    #[serde(default)]
    pub by_agent: bool,
    pub created: i64,
    /// When it runs next (unix milliseconds); `None`: not again.
    pub next: Option<i64>,
    /// When it last started a run, and that run.
    #[serde(default)]
    pub last: Option<i64>,
    #[serde(default)]
    pub last_run: Option<String>,
    /// Why it did not run when it was due.
    #[serde(default)]
    pub note: Option<String>,
}

/// What a person or the agent writes to make or change a schedule. What is `None` stays.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub title: Option<String>,
    pub ask: Option<String>,
    pub scope: Option<String>,
    pub when: Option<When>,
    pub enabled: Option<bool>,
    pub grants: Option<Grants>,
}

/// The schedules of one workspace.
pub struct Schedules {
    path: PathBuf,
    list: Mutex<Vec<Schedule>>,
}

impl Schedules {
    pub fn open(dir: &Path) -> Schedules {
        let path = dir.join(FILE);
        let list = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Schedules {
            path,
            list: Mutex::new(list),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Schedule>> {
        self.list.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, list: &[Schedule]) {
        let write = || -> std::io::Result<()> {
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = self.path.with_extension("json.tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(list).unwrap_or_default())?;
            std::fs::rename(&tmp, &self.path)
        };
        if let Err(e) = write() {
            tracing::warn!("could not save the schedules of the agent: {e}");
        }
    }

    /// Every schedule, the one that runs soonest first; the ones that run no more last.
    pub fn all(&self) -> Vec<Schedule> {
        let mut list = self.lock().clone();
        list.sort_by_key(|schedule| {
            let next = schedule.next.filter(|_| schedule.enabled);
            (next.is_none(), next, schedule.title.to_lowercase())
        });
        list
    }

    pub fn get(&self, id: &str) -> Option<Schedule> {
        self.lock().iter().find(|s| s.id == id).cloned()
    }

    /// Makes a schedule. `maker` is who it runs for, with what they may do.
    pub fn create(
        &self,
        draft: Draft,
        maker: (Option<Actor>, Access),
        by_agent: bool,
    ) -> Result<Schedule> {
        let mut list = self.lock();
        if list.len() >= MOST {
            return Err(Error::conflict(format!(
                "this workspace has {MOST} schedules: remove one first"
            )));
        }
        let now = now_ms();
        let mut schedule = Schedule {
            id: uuid::Uuid::new_v4().simple().to_string(),
            title: String::new(),
            ask: String::new(),
            scope: String::new(),
            when: draft
                .when
                .clone()
                .ok_or_else(|| Error::invalid("a schedule says when it runs"))?,
            enabled: true,
            grants: Grants::default(),
            by: maker.0,
            access: maker.1,
            by_agent,
            created: now,
            next: None,
            last: None,
            last_run: None,
            note: None,
        };
        change(&mut schedule, draft)?;
        list.push(schedule.clone());
        self.save(&list);
        Ok(schedule)
    }

    /// Changes the schedule `id`. `maker` is who changed it: its runs are theirs from now on.
    pub fn update(
        &self,
        id: &str,
        draft: Draft,
        maker: Option<(Option<Actor>, Access)>,
    ) -> Result<Schedule> {
        let mut list = self.lock();
        let schedule = list
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| Error::not_found("there is no such schedule"))?;
        let mut changed = schedule.clone();
        change(&mut changed, draft)?;
        if let Some((by, access)) = maker {
            changed.by = by;
            changed.access = access;
        }
        *schedule = changed.clone();
        self.save(&list);
        Ok(changed)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let mut list = self.lock();
        let before = list.len();
        list.retain(|s| s.id != id);
        if list.len() == before {
            return Err(Error::not_found("there is no such schedule"));
        }
        self.save(&list);
        Ok(())
    }

    /// The schedules that are due at `now`, each moved on to its next time. A schedule that
    /// was due while the server was off runs once now, not once for every time it missed.
    pub fn take_due(&self, now: i64) -> Vec<Schedule> {
        let mut list = self.lock();
        let mut due = Vec::new();
        for schedule in list.iter_mut() {
            if !schedule.enabled || schedule.next.is_none_or(|next| next > now) {
                continue;
            }
            let after = Local
                .timestamp_millis_opt(now)
                .single()
                .unwrap_or_else(Local::now);
            schedule.next = schedule.when.next(after).map(|at| at.timestamp_millis());
            if schedule.next.is_none() {
                // A schedule that ran its one time is kept, switched off, for its record.
                schedule.enabled = false;
            }
            due.push(schedule.clone());
        }
        if !due.is_empty() {
            self.save(&list);
        }
        due
    }

    /// Notes that the schedule `id` started `run` at `at`, or why it did not.
    pub fn ran(&self, id: &str, at: i64, outcome: std::result::Result<String, String>) {
        let mut list = self.lock();
        let Some(schedule) = list.iter_mut().find(|s| s.id == id) else {
            return;
        };
        match outcome {
            Ok(run) => {
                schedule.last = Some(at);
                schedule.last_run = Some(run);
                schedule.note = None;
            }
            Err(why) => schedule.note = Some(why),
        }
        self.save(&list);
    }

    /// Puts a schedule that could not start back to run at `at`: the workspace was busy.
    pub fn retry(&self, id: &str, at: i64) {
        let mut list = self.lock();
        if let Some(schedule) = list.iter_mut().find(|s| s.id == id) {
            schedule.next = Some(schedule.next.map_or(at, |next| next.min(at)));
            schedule.enabled = true;
            self.save(&list);
        }
    }

    /// When the enabled schedules run between `from` and `to`, from their next time on: for
    /// a calendar. What ran before is in the runs.
    pub fn occurrences(&self, from: i64, to: i64) -> Vec<(String, i64)> {
        let mut out = Vec::new();
        for schedule in self.lock().iter().filter(|s| s.enabled) {
            let Some(mut next) = schedule.next else {
                continue;
            };
            let (mut listed, mut steps) = (0, 0);
            while next <= to && listed < OCCURRENCES_MAX && steps < OCCURRENCE_STEPS {
                if next >= from {
                    out.push((schedule.id.clone(), next));
                    listed += 1;
                }
                steps += 1;
                let following = Local
                    .timestamp_millis_opt(next)
                    .single()
                    .and_then(|at| schedule.when.next(at));
                match following {
                    Some(following) => next = following.timestamp_millis(),
                    None => break,
                }
            }
        }
        out.sort_by_key(|(_, at)| *at);
        out
    }
}

/// Applies a draft to a schedule and works out when it runs next.
fn change(schedule: &mut Schedule, draft: Draft) -> Result<()> {
    if let Some(title) = draft.title {
        schedule.title = title.trim().chars().take(TITLE_MAX).collect();
    }
    if let Some(ask) = draft.ask {
        schedule.ask = ask.trim().to_owned();
    }
    if schedule.ask.is_empty() {
        return Err(Error::invalid(
            "a schedule needs the request its runs are given",
        ));
    }
    if schedule.ask.chars().count() > ASK_MAX {
        return Err(Error::invalid(format!(
            "the request is longer than {ASK_MAX} characters"
        )));
    }
    if schedule.title.is_empty() {
        schedule.title = schedule
            .ask
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(TITLE_MAX)
            .collect();
    }
    if let Some(scope) = draft.scope {
        schedule.scope = otake_core::paths::normalize(&scope)?;
    }
    if let Some(grants) = draft.grants {
        schedule.grants = grants;
    }
    let timing = draft.when.is_some() || draft.enabled.is_some();
    if let Some(when) = draft.when {
        schedule.when = when.checked()?;
    }
    if let Some(enabled) = draft.enabled {
        schedule.enabled = enabled;
    }
    if timing || schedule.next.is_none() {
        schedule.next = schedule
            .enabled
            .then(|| schedule.when.next(Local::now()))
            .flatten()
            .map(|at| at.timestamp_millis());
        if schedule.enabled && schedule.next.is_none() {
            return Err(Error::invalid(
                "that time has passed: a schedule that runs once names a time that is still to come",
            ));
        }
        schedule.note = None;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Local> {
        let naive = chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").expect("a time");
        Local
            .from_local_datetime(&naive)
            .earliest()
            .expect("a moment")
    }

    fn next(when: &When, after: &str) -> String {
        when.next(at(after))
            .map(|found| found.format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|| "never".into())
    }

    /// Each kind of schedule finds its next time: later today, another day, the last day of
    /// a short month, and never for a single time that has passed.
    #[test]
    fn a_schedule_knows_when_it_runs_next() {
        let daily = When::Daily {
            time: "08:30".into(),
        };
        assert_eq!(next(&daily, "2026-12-14 07:00"), "2026-12-14 08:30");
        assert_eq!(next(&daily, "2026-12-14 08:30"), "2026-12-15 08:30");

        // 2026-12-14 is a Monday.
        let weekly = When::Weekly {
            days: vec![1, 4],
            time: "09:00".into(),
        };
        assert_eq!(next(&weekly, "2026-12-14 08:00"), "2026-12-14 09:00");
        assert_eq!(next(&weekly, "2026-12-14 09:00"), "2026-12-17 09:00");
        assert_eq!(next(&weekly, "2026-12-18 10:00"), "2026-12-21 09:00");

        let monthly = When::Monthly {
            day: 31,
            time: "07:00".into(),
        };
        assert_eq!(next(&monthly, "2027-01-31 08:00"), "2027-02-28 07:00");
        assert_eq!(next(&monthly, "2027-02-28 07:00"), "2027-03-31 07:00");
        let first = When::Monthly {
            day: 1,
            time: "00:05".into(),
        };
        assert_eq!(next(&first, "2026-12-14 12:00"), "2027-01-01 00:05");

        let every = When::Every { minutes: 90 };
        assert_eq!(next(&every, "2026-12-14 23:00"), "2026-12-15 00:30");

        let once = When::Once {
            at: at("2026-12-20 10:00").timestamp_millis(),
        };
        assert_eq!(next(&once, "2026-12-14 12:00"), "2026-12-20 10:00");
        assert_eq!(next(&once, "2026-12-20 10:00"), "never");
    }

    #[test]
    fn a_schedule_says_when_it_runs_in_words() {
        let words = |when: When| when.text();
        assert_eq!(
            words(When::Daily {
                time: "08:30".into()
            }),
            "Every day at 08:30"
        );
        assert_eq!(
            words(When::Weekly {
                days: vec![1, 2, 3, 4, 5],
                time: "09:00".into()
            }),
            "Every working day at 09:00"
        );
        assert_eq!(
            words(When::Weekly {
                days: vec![1, 4],
                time: "09:00".into()
            }),
            "Every Monday and Thursday at 09:00"
        );
        assert_eq!(
            words(When::Weekly {
                days: vec![6],
                time: "10:00".into()
            }),
            "Every Saturday at 10:00"
        );
        assert_eq!(
            words(When::Monthly {
                day: 1,
                time: "07:00".into()
            }),
            "On day 1 of every month at 07:00"
        );
        assert_eq!(words(When::Every { minutes: 30 }), "Every 30 minutes");
        assert_eq!(words(When::Every { minutes: 120 }), "Every 2 hours");
    }

    /// A schedule is checked when it is made, runs when it is due and once only for the
    /// times it missed, and a single time is switched off after it ran.
    #[test]
    fn schedules_are_checked_kept_and_taken_when_due() {
        let dir = tempfile::tempdir().expect("a folder");
        let schedules = Schedules::open(dir.path());
        let draft = |when: When| Draft {
            ask: Some("Summarize what changed since yesterday".into()),
            when: Some(when),
            ..Draft::default()
        };
        let maker = || (None, Access::Write);

        for bad in [
            When::Daily {
                time: "25:00".into(),
            },
            When::Weekly {
                days: vec![],
                time: "09:00".into(),
            },
            When::Weekly {
                days: vec![8],
                time: "09:00".into(),
            },
            When::Monthly {
                day: 0,
                time: "09:00".into(),
            },
            When::Every { minutes: 5 },
            When::Once {
                at: now_ms() - 1000,
            },
        ] {
            let refused = schedules.create(draft(bad.clone()), maker(), false);
            assert!(
                matches!(refused, Err(Error::Invalid(_))),
                "{bad:?}: {refused:?}"
            );
        }
        let no_ask = schedules.create(
            Draft {
                when: Some(When::Every { minutes: 60 }),
                ..Draft::default()
            },
            maker(),
            false,
        );
        assert!(matches!(no_ask, Err(Error::Invalid(_))));

        let hourly = schedules
            .create(draft(When::Every { minutes: 60 }), maker(), true)
            .expect("made");
        assert_eq!(hourly.title, "Summarize what changed since yesterday");
        assert!(hourly.by_agent && hourly.enabled);
        let first = hourly.next.expect("a next time");
        let soon = now_ms() + 5000;
        let once = schedules
            .create(draft(When::Once { at: soon }), maker(), false)
            .expect("made");

        assert!(
            schedules.take_due(now_ms()).is_empty(),
            "nothing is due yet"
        );
        // Three hours on, the hourly one missed three times and runs once.
        let later = first + 3 * 60 * 60 * 1000;
        let due = schedules.take_due(later);
        let ids: Vec<&str> = due.iter().map(|s| s.id.as_str()).collect();
        assert!(ids.contains(&hourly.id.as_str()) && ids.contains(&once.id.as_str()));
        assert_eq!(due.len(), 2);
        assert!(schedules.take_due(later).is_empty());
        let kept = Schedules::open(dir.path());
        assert_eq!(
            kept.get(&hourly.id).expect("kept").next,
            Some(later + 60 * 60 * 1000)
        );
        let done = kept.get(&once.id).expect("kept");
        assert!(!done.enabled && done.next.is_none());

        // Switched off, it is not due; switched on again, it has a next time.
        let off = kept
            .update(
                &hourly.id,
                Draft {
                    enabled: Some(false),
                    ..Draft::default()
                },
                None,
            )
            .expect("changed");
        assert!(off.next.is_none());
        assert!(kept.take_due(later + 10 * 60 * 60 * 1000).is_empty());
        let on = kept
            .update(
                &hourly.id,
                Draft {
                    enabled: Some(true),
                    ..Draft::default()
                },
                None,
            )
            .expect("changed");
        assert!(on.next.is_some_and(|next| next > now_ms()));

        // The calendar lists each time of a stretch.
        let daily = kept
            .create(
                draft(When::Daily {
                    time: "08:00".into(),
                }),
                maker(),
                false,
            )
            .expect("made");
        let from = at("2030-01-01 00:00").timestamp_millis();
        let to = at("2030-01-07 23:59").timestamp_millis();
        let listed: Vec<i64> = kept
            .occurrences(from, to)
            .into_iter()
            .filter(|(id, _)| *id == daily.id)
            .map(|(_, at)| at)
            .collect();
        assert_eq!(listed.len(), 7);
        assert_eq!(listed[0], at("2030-01-01 08:00").timestamp_millis());

        kept.remove(&daily.id).expect("removed");
        assert!(kept.get(&daily.id).is_none());
    }
}
