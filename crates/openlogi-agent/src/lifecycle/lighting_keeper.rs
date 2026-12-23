//! Keep every lit keyboard on its lighting.
//!
//! The agent writes lighting when it changes, when Claude Code changes, after
//! an app switch and when a keyboard reconnects. In between, another program
//! can take the keys (Windows bridges Logitech G keyboards into Dynamic
//! Lighting), keys that slept can wake on their own lighting, and a write
//! that failed is never repeated. Every few seconds the keeper checks each lit
//! keyboard, reading only, and writes its lighting again when the keys lost
//! it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use openlogi_agent_core::hardware::{LightingAction, lighting_action};
use openlogi_agent_core::orchestrator::{Orchestrator, SharedHandles};
use tokio::sync::Mutex;
use tokio::time::{Instant, MissedTickBehavior};
use tracing::{debug, info};

/// How often a keyboard that answers is checked.
const EVERY: Duration = Duration::from_secs(3);
/// The longest wait between checks of a keyboard that stopped answering,
/// such as one asleep.
const SLOWEST: Duration = Duration::from_secs(12);

/// Check every lit keyboard for as long as the agent runs.
pub(super) async fn run(orchestrator: Arc<Mutex<Orchestrator>>, shared: SharedHandles) {
    let mut schedule = Schedule::default();
    let mut ticks = tokio::time::interval_at(Instant::now() + EVERY, EVERY);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let now = ticks.tick().await;
        let lit = orchestrator.lock().await.lit_devices();
        schedule.keep_only(lit.iter().map(|(route, _)| route.to_string()));
        for (route, lighting) in lit {
            let key = route.to_string();
            if !schedule.due(&key, now) {
                continue;
            }
            // Keys handed back to their own lighting have nothing to keep.
            if matches!(
                lighting_action(&lighting, std::time::Instant::now()),
                LightingAction::HandBack
            ) {
                continue;
            }
            // Waited out, not cut short: a rewrite under way would otherwise
            // be cancelled and rolled back. The job bounds its own waits.
            let checked = match shared.device(&route).keep_lighting(&lighting) {
                Ok(job) => job.finish().await,
                Err(error) => Err(error),
            };
            match (schedule.checked(&key, now, checked.is_ok()), checked) {
                (Some(Answering::Stopped), Err(error)) => {
                    info!(%route, ?error, "a keyboard stopped answering its lighting check; checking less often");
                }
                (Some(Answering::Again), _) => {
                    info!(%route, "a keyboard answers its lighting check again");
                }
                (_, Err(error)) => debug!(%route, ?error, "lighting check failed"),
                (_, Ok(())) => {}
            }
        }
    }
}

/// When each lit keyboard is next checked: [`EVERY`] while it answers, and
/// twice as long after each check it fails, up to [`SLOWEST`]. Sans I/O.
#[derive(Debug, Default)]
struct Schedule {
    routes: HashMap<String, Due>,
}

#[derive(Debug, Clone, Copy)]
struct Due {
    at: Instant,
    misses: u32,
}

/// A change in whether a keyboard answers its checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answering {
    /// The first check that failed after one that answered.
    Stopped,
    /// The first check that answered after ones that failed.
    Again,
}

impl Schedule {
    /// Whether `route` is owed a check at the tick `now`.
    fn due(&self, route: &str, now: Instant) -> bool {
        self.routes.get(route).is_none_or(|due| due.at <= now)
    }

    /// Record the check of `route` begun at the tick `now`, and say whether
    /// the keyboard stopped or started answering with it.
    fn checked(&mut self, route: &str, now: Instant, answered: bool) -> Option<Answering> {
        let misses = self.routes.get(route).map_or(0, |due| due.misses);
        let (misses, change) = if answered {
            (0, (misses > 0).then_some(Answering::Again))
        } else {
            (
                misses.saturating_add(1),
                (misses == 0).then_some(Answering::Stopped),
            )
        };
        let wait = 2_u32
            .checked_pow(misses)
            .and_then(|factor| EVERY.checked_mul(factor))
            .map_or(SLOWEST, |wait| wait.min(SLOWEST));
        self.routes.insert(
            route.to_owned(),
            Due {
                at: now + wait,
                misses,
            },
        );
        change
    }

    /// Forget every route not among `lit`: a keyboard that comes back starts
    /// over.
    fn keep_only(&mut self, lit: impl IntoIterator<Item = String>) {
        let lit: Vec<String> = lit.into_iter().collect();
        self.routes.retain(|route, _| lit.contains(route));
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::Instant;

    use super::{Answering, EVERY, SLOWEST, Schedule};

    #[test]
    fn a_keyboard_that_answers_is_checked_every_three_seconds() {
        let mut schedule = Schedule::default();
        let now = Instant::now();
        assert!(
            schedule.due("g515", now),
            "a new keyboard is checked at once"
        );
        assert_eq!(schedule.checked("g515", now, true), None);
        assert!(!schedule.due("g515", now + EVERY - Duration::from_millis(1)));
        assert!(schedule.due("g515", now + EVERY), "the next tick");
    }

    #[test]
    fn a_keyboard_that_stops_answering_is_checked_less_often_until_it_answers() {
        let mut schedule = Schedule::default();
        let mut now = Instant::now();
        for (wait, change) in [
            (EVERY * 2, Some(Answering::Stopped)),
            (EVERY * 4, None),
            (SLOWEST, None),
            (SLOWEST, None),
        ] {
            assert_eq!(schedule.checked("g515", now, false), change);
            assert!(!schedule.due("g515", now + wait - Duration::from_millis(1)));
            assert!(schedule.due("g515", now + wait));
            now += wait;
        }
        assert_eq!(schedule.checked("g515", now, true), Some(Answering::Again));
        assert!(schedule.due("g515", now + EVERY), "back to every tick");
    }

    #[test]
    fn a_keyboard_no_longer_lit_starts_over_when_it_returns() {
        let mut schedule = Schedule::default();
        let now = Instant::now();
        schedule.checked("g515", now, false);
        schedule.checked("other", now, false);
        schedule.keep_only(["other".to_owned()]);
        assert!(schedule.due("g515", now), "forgotten, so due at once");
        assert!(!schedule.due("other", now));
        assert_eq!(
            schedule.checked("g515", now, false),
            Some(Answering::Stopped),
            "its misses started over"
        );
    }
}
