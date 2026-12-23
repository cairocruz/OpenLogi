//! The Claude Code lighting theme: what Claude Code's hooks report, folded
//! into the one look every keyboard on the theme shows over its own lighting.
//!
//! Hooks reach the agent through `openlogi claude-hook` and
//! [`ClaudeLights::report`]. Several sessions can run at once (a terminal, an
//! editor panel, the quick-ask window), so the look is the most urgent state
//! among them. A state that no later hook ends, such as a session killed
//! mid-turn, expires on its own instead of holding the keyboard.

use std::collections::HashMap;
use std::num::NonZeroU16;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use openlogi_core::color::Rgb;
use openlogi_hid::write::LightEffect;
use openlogi_ipc::ClaudeHookEvent;

#[cfg(test)]
mod tests;

/// Claude's terracotta, while it works.
const TERRACOTTA: Rgb = Rgb::new(0xd9, 0x77, 0x57);
/// Waiting for a permission decision.
const AMBER: Rgb = Rgb::new(0xf5, 0xa5, 0x24);
/// A finished turn.
const GREEN: Rgb = Rgb::new(0x4a, 0xde, 0x80);
/// A turn that ended on an API error.
const RED: Rgb = Rgb::new(0xef, 0x44, 0x44);

/// A slow fade while Claude works.
const WORKING_PERIOD: NonZeroU16 = period(3000);
/// A quick fade that asks to be looked at.
const ASKING_PERIOD: NonZeroU16 = period(900);

/// How long a finished turn flashes green.
const FINISHED_FOR: Duration = Duration::from_secs(2);
/// A session that reports no hook for this long while working was most
/// likely killed mid-turn. Tool calls report one each, so a long turn that
/// uses tools keeps renewing it.
const WORKING_FOR: Duration = Duration::from_mins(15);
/// A permission request nobody answered for this long, or whose session was
/// closed without an answer.
const ASKING_FOR: Duration = Duration::from_mins(30);
/// An API error shows until the next prompt, or for this long.
const FAILED_FOR: Duration = Duration::from_mins(10);
/// A session that reports nothing for this long is forgotten.
const FORGET_AFTER: Duration = Duration::from_hours(24);

const fn period(ms: u16) -> NonZeroU16 {
    match NonZeroU16::new(ms) {
        Some(period) => period,
        None => panic!("a fade period is never zero"),
    }
}

/// What keyboards on the Claude Code theme show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaudeLook {
    /// Waiting for the user: nothing over the keyboard's own lighting.
    Resting,
    /// Working on a prompt: terracotta, fading slowly.
    Working,
    /// Waiting for a permission decision: amber, fading quickly.
    Asking,
    /// A turn just finished: green, briefly.
    Finished,
    /// The turn ended on an API error: red.
    Failed,
}

impl ClaudeLook {
    /// The colour the look shows, before brightness, and how: `None` at
    /// rest, when the keys show their own lighting instead.
    #[must_use]
    pub const fn shown(self) -> Option<(Rgb, LightEffect)> {
        match self {
            Self::Resting => None,
            Self::Working => Some((
                TERRACOTTA,
                LightEffect::Breathing {
                    period_ms: WORKING_PERIOD,
                },
            )),
            Self::Asking => Some((
                AMBER,
                LightEffect::Breathing {
                    period_ms: ASKING_PERIOD,
                },
            )),
            Self::Finished => Some((GREEN, LightEffect::Fixed)),
            Self::Failed => Some((RED, LightEffect::Fixed)),
        }
    }

    /// Which look wins when sessions disagree: a question for the user
    /// first, then an error, a finished turn, and work in progress.
    const fn urgency(self) -> u8 {
        match self {
            Self::Resting => 0,
            Self::Working => 1,
            Self::Finished => 2,
            Self::Failed => 3,
            Self::Asking => 4,
        }
    }

    /// How long a session shows this look after the hook that set it, if
    /// not for good.
    const fn lasts(self) -> Option<Duration> {
        match self {
            Self::Resting => None,
            Self::Working => Some(WORKING_FOR),
            Self::Asking => Some(ASKING_FOR),
            Self::Finished => Some(FINISHED_FOR),
            Self::Failed => Some(FAILED_FOR),
        }
    }

    /// The look a session set to this one shows `elapsed` after the hook.
    fn after(self, elapsed: Duration) -> Self {
        match self.lasts() {
            Some(lasts) if elapsed >= lasts => Self::Resting,
            _ => self,
        }
    }
}

/// One session's latest hook.
#[derive(Clone, Copy, Debug)]
struct Session {
    look: ClaudeLook,
    /// When the agent heard it.
    since: Instant,
    /// When the hook ran, in milliseconds since the Unix epoch.
    at_ms: u64,
}

impl Session {
    fn shown(&self, now: Instant) -> ClaudeLook {
        self.look.after(now.saturating_duration_since(self.since))
    }

    /// When [`Self::shown`] next changes without a hook, if it ever does.
    fn changes_at(&self, now: Instant) -> Option<Instant> {
        let ends = self.since + self.look.lasts()?;
        (ends > now).then_some(ends)
    }
}

/// Every session's latest hook, and the look they add up to. Sans I/O: the
/// caller supplies the time and writes the keyboards.
#[derive(Debug, Default)]
pub struct ClaudeSessions {
    sessions: HashMap<String, Session>,
}

impl ClaudeSessions {
    /// Record `event` from `session`, stamped `at_ms` when its hook ran and
    /// heard at `now`, and say whether it was taken. A hook older than the
    /// session's latest changes nothing: hooks run in the background and can
    /// arrive out of order.
    pub fn report(
        &mut self,
        session: &str,
        event: ClaudeHookEvent,
        at_ms: u64,
        now: Instant,
    ) -> bool {
        self.sessions
            .retain(|_, kept| now.saturating_duration_since(kept.since) < FORGET_AFTER);
        if self
            .sessions
            .get(session)
            .is_some_and(|latest| at_ms < latest.at_ms)
        {
            return false;
        }
        let look = match event {
            // An ended session is kept at rest until it is forgotten, so a
            // hook of its that arrives late cannot bring it back.
            ClaudeHookEvent::SessionStart | ClaudeHookEvent::Idle | ClaudeHookEvent::SessionEnd => {
                ClaudeLook::Resting
            }
            ClaudeHookEvent::Prompt | ClaudeHookEvent::ToolDone => ClaudeLook::Working,
            ClaudeHookEvent::Permission => ClaudeLook::Asking,
            ClaudeHookEvent::Stop => ClaudeLook::Finished,
            ClaudeHookEvent::Failure => ClaudeLook::Failed,
        };
        self.sessions.insert(
            session.to_owned(),
            Session {
                look,
                since: now,
                at_ms,
            },
        );
        true
    }

    /// The most urgent look any session shows at `now`.
    #[must_use]
    pub fn look(&self, now: Instant) -> ClaudeLook {
        self.sessions
            .values()
            .map(|session| session.shown(now))
            .max_by_key(|look| look.urgency())
            .unwrap_or(ClaudeLook::Resting)
    }

    /// When [`Self::look`] may next change without a hook, if ever.
    #[must_use]
    pub fn changes_at(&self, now: Instant) -> Option<Instant> {
        self.sessions
            .values()
            .filter_map(|session| session.changes_at(now))
            .min()
    }
}

/// What a caller owes the keyboards after [`ClaudeLights::report`] or
/// [`ClaudeLights::wake`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Repaint {
    /// Show this look on every keyboard on the theme; `None` when they
    /// already show the current one and the hook began nothing new.
    pub look: Option<ClaudeLook>,
    /// Call [`ClaudeLights::wake`] at this instant; `None` when no earlier
    /// wake is already owed.
    pub wake_at: Option<Instant>,
}

/// The Claude Code theme's one owner: the sessions, the look last handed out
/// for painting, and the wake already asked for.
#[derive(Debug, Default)]
pub struct ClaudeLights {
    inner: Mutex<Lights>,
}

#[derive(Debug, Default)]
struct Lights {
    sessions: ClaudeSessions,
    painted: Option<ClaudeLook>,
    armed: Option<Instant>,
}

/// Whether the keys are painted when the look is the one already handed out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Paint {
    /// Only for a changed look: a tool finishing mid-turn would otherwise
    /// restart the fade every few seconds.
    IfChanged,
    /// Every time. A prompt, a question and the end of a turn each begin
    /// what the keys show, so a write lost before (to a keyboard asleep or
    /// another program holding its lights) is made again.
    Always,
}

impl Paint {
    const fn after(event: ClaudeHookEvent) -> Self {
        match event {
            ClaudeHookEvent::Prompt
            | ClaudeHookEvent::Permission
            | ClaudeHookEvent::Stop
            | ClaudeHookEvent::Failure => Self::Always,
            ClaudeHookEvent::SessionStart
            | ClaudeHookEvent::ToolDone
            | ClaudeHookEvent::Idle
            | ClaudeHookEvent::SessionEnd => Self::IfChanged,
        }
    }
}

impl Lights {
    fn repaint(&mut self, now: Instant, paint: Paint) -> Repaint {
        let look = self.sessions.look(now);
        let fresh = paint == Paint::Always || self.painted != Some(look);
        self.painted = Some(look);
        // A wake owed for a moment already past never ran. Waiting on it
        // would stop every timed look for good.
        let owed = self.armed.filter(|armed| *armed > now);
        let wake_at = self
            .sessions
            .changes_at(now)
            .filter(|at| owed.is_none_or(|armed| *at < armed));
        if wake_at.is_some() {
            self.armed = wake_at;
        }
        Repaint {
            look: fresh.then_some(look),
            wake_at,
        }
    }
}

/// The agent's Claude Code theme.
pub static CLAUDE_LIGHTS: LazyLock<ClaudeLights> = LazyLock::new(ClaudeLights::default);

impl ClaudeLights {
    /// Record one hook (see [`ClaudeSessions::report`]) and say what the
    /// keyboards need now.
    pub fn report(
        &self,
        session: &str,
        event: ClaudeHookEvent,
        at_ms: u64,
        now: Instant,
    ) -> Repaint {
        let mut lights = self.lock();
        let paint = if lights.sessions.report(session, event, at_ms, now) {
            Paint::after(event)
        } else {
            Paint::IfChanged
        };
        lights.repaint(now, paint)
    }

    /// The wake asked for at `at` has come, at `now`: say what the keyboards
    /// need.
    pub fn wake(&self, at: Instant, now: Instant) -> Repaint {
        let mut lights = self.lock();
        if lights.armed == Some(at) {
            lights.armed = None;
        }
        lights.repaint(now, Paint::IfChanged)
    }

    /// The look keyboards on the theme show at `now`, for a write that
    /// starts outside [`Self::report`] — a keyboard that just connected, or
    /// a theme just chosen.
    #[must_use]
    pub fn look(&self, now: Instant) -> ClaudeLook {
        self.lock().sessions.look(now)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Lights> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
