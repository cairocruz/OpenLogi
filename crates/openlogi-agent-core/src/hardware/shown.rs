//! The lighting each route last showed from a write of this agent, so the
//! keeper can check that the keys still show it.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use openlogi_hid::DeviceRoute;
use openlogi_hid::write::{LightingWrite, RgbControlLease};

/// What every route last showed. Only lighting jobs write it, and they run
/// one at a time per route, so each record follows the write before it.
pub(crate) static SHOWN: LazyLock<Shown> = LazyLock::new(Shown::default);

/// How long after the keeper wrote a lighting again it leaves keys that lost
/// it once more alone: keys that drop it right after each write would
/// otherwise restart a fade every check.
const REWRITE_AT_MOST_EVERY: Duration = Duration::from_secs(10);

/// The last write that succeeded on each route.
#[derive(Default)]
pub(crate) struct Shown {
    routes: Mutex<HashMap<String, Showing<RgbControlLease>>>,
}

/// A write that succeeded, and the `0x8071` control lease it left, if it took
/// any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Showing<L> {
    pub(crate) write: LightingWrite,
    pub(crate) lease: Option<L>,
    /// When the keeper made this write because the keys had lost it; `None`
    /// for a write the lighting itself asked for.
    pub(crate) rewritten: Option<Instant>,
}

impl<L> Showing<L> {
    /// Whether the keeper may write this again at `now`, when the keys lost
    /// it.
    pub(crate) fn may_rewrite(&self, now: Instant) -> bool {
        self.rewritten
            .is_none_or(|at| now.saturating_duration_since(at) >= REWRITE_AT_MOST_EVERY)
    }
}

impl Shown {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Showing<RgbControlLease>>> {
        self.routes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `route` now shows `showing`.
    pub(crate) fn record(&self, route: &DeviceRoute, showing: Showing<RgbControlLease>) {
        self.lock().insert(route.to_string(), showing);
    }

    /// `route` shows nothing this agent wrote: a write failed, or the keys
    /// went back to their own lighting.
    pub(crate) fn forget(&self, route: &DeviceRoute) {
        self.lock().remove(&route.to_string());
    }

    /// What `route` last showed.
    pub(crate) fn get(&self, route: &DeviceRoute) -> Option<Showing<RgbControlLease>> {
        self.lock().get(&route.to_string()).copied()
    }
}

/// What the keeper owes a route whose lighting wants a write shown now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Keep<L> {
    /// Write it: the keys never showed it (the write failed or never ran),
    /// or showed something else since.
    Write,
    /// Check through this lease that the keys still show it.
    Check(L),
    /// Nothing: it went out through no `0x8071` control to check, as a
    /// `0x8070` colour does.
    Trust,
}

/// The keeper's rule for `wanted` against what the route last `shown`.
pub(crate) fn keep<L>(wanted: LightingWrite, shown: Option<Showing<L>>) -> Keep<L> {
    match shown {
        Some(showing) if showing.write == wanted => showing.lease.map_or(Keep::Trust, Keep::Check),
        _ => Keep::Write,
    }
}

#[cfg(test)]
mod tests {
    use openlogi_core::color::Rgb;
    use openlogi_hid::LightingMethod;
    use openlogi_hid::write::{LightEffect, LightingWrite};

    use std::time::{Duration, Instant};

    use super::{Keep, REWRITE_AT_MOST_EVERY, Showing, keep};

    fn steady(color: Rgb) -> LightingWrite {
        LightingWrite {
            method: LightingMethod::Auto,
            color,
            effect: LightEffect::Fixed,
        }
    }

    #[test]
    fn the_keeper_writes_what_was_never_shown_and_checks_what_was() {
        let wanted = steady(Rgb::new(0xd9, 0x77, 0x57));
        let other = steady(Rgb::new(0x4a, 0xde, 0x80));
        for (shown, owed) in [
            (None, Keep::Write),
            (
                Some(Showing {
                    write: other,
                    lease: Some(7),
                    rewritten: None,
                }),
                Keep::Write,
            ),
            (
                Some(Showing {
                    write: other,
                    lease: None,
                    rewritten: None,
                }),
                Keep::Write,
            ),
            (
                Some(Showing {
                    write: wanted,
                    lease: Some(7),
                    rewritten: None,
                }),
                Keep::Check(7),
            ),
            (
                Some(Showing {
                    write: wanted,
                    lease: None,
                    rewritten: None,
                }),
                Keep::Trust,
            ),
        ] {
            assert_eq!(keep(wanted, shown), owed, "{shown:?}");
        }
    }

    #[test]
    fn the_keeper_writes_a_lighting_again_at_most_every_ten_seconds() {
        let now = Instant::now();
        let showing = |rewritten| Showing::<u8> {
            write: steady(Rgb::new(0xd9, 0x77, 0x57)),
            lease: Some(7),
            rewritten,
        };
        assert!(showing(None).may_rewrite(now), "the lighting's own write");
        assert!(!showing(Some(now)).may_rewrite(now));
        let just_before = REWRITE_AT_MOST_EVERY.saturating_sub(Duration::from_millis(1));
        assert!(!showing(Some(now)).may_rewrite(now + just_before));
        assert!(showing(Some(now)).may_rewrite(now + REWRITE_AT_MOST_EVERY));
    }
}
