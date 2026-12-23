use std::time::{Duration, Instant};

use openlogi_hid::write::LightEffect;
use openlogi_ipc::ClaudeHookEvent::{
    self, Failure, Idle, Permission, Prompt, SessionEnd, SessionStart, Stop, ToolDone,
};

use super::{
    ASKING_FOR, ClaudeLights, ClaudeLook, ClaudeSessions, FAILED_FOR, FINISHED_FOR, FORGET_AFTER,
    Repaint, WORKING_FOR,
};

const MS: Duration = Duration::from_millis(1);

fn sessions(events: &[(&str, ClaudeHookEvent, u64)], now: Instant) -> ClaudeSessions {
    let mut sessions = ClaudeSessions::default();
    for &(session, event, at_ms) in events {
        sessions.report(session, event, at_ms, now);
    }
    sessions
}

#[test]
fn each_hook_sets_its_look() {
    let now = Instant::now();
    for (event, look) in [
        (SessionStart, ClaudeLook::Resting),
        (Prompt, ClaudeLook::Working),
        (Permission, ClaudeLook::Asking),
        (ToolDone, ClaudeLook::Working),
        (Stop, ClaudeLook::Finished),
        (Failure, ClaudeLook::Failed),
        (Idle, ClaudeLook::Resting),
        (SessionEnd, ClaudeLook::Resting),
    ] {
        assert_eq!(
            sessions(&[("a", event, 1)], now).look(now),
            look,
            "{event:?}"
        );
    }
    assert_eq!(ClaudeSessions::default().look(now), ClaudeLook::Resting);
}

/// Every look, just before and exactly at the moment it would end.
#[test]
fn each_look_lasts_its_own_time() {
    for (look, lasts) in [
        (ClaudeLook::Working, Some(WORKING_FOR)),
        (ClaudeLook::Asking, Some(ASKING_FOR)),
        (ClaudeLook::Finished, Some(FINISHED_FOR)),
        (ClaudeLook::Failed, Some(FAILED_FOR)),
        (ClaudeLook::Resting, None),
    ] {
        match lasts {
            Some(lasts) => {
                assert_eq!(
                    look.after(lasts.saturating_sub(MS)),
                    look,
                    "{look:?} before it ends"
                );
                assert_eq!(
                    look.after(lasts),
                    ClaudeLook::Resting,
                    "{look:?} at its end"
                );
            }
            None => assert_eq!(look.after(FORGET_AFTER), look, "{look:?} for good"),
        }
    }
}

#[test]
fn a_permission_answered_returns_to_work_and_the_turn_flashes_green() {
    let now = Instant::now();
    let mut sessions = ClaudeSessions::default();
    sessions.report("a", Prompt, 1, now);
    sessions.report("a", Permission, 2, now);
    assert_eq!(sessions.look(now), ClaudeLook::Asking);
    sessions.report("a", ToolDone, 3, now);
    assert_eq!(sessions.look(now), ClaudeLook::Working);
    sessions.report("a", Stop, 4, now);
    assert_eq!(sessions.look(now), ClaudeLook::Finished);
    assert_eq!(sessions.changes_at(now), Some(now + FINISHED_FOR));
    assert_eq!(sessions.look(now + FINISHED_FOR), ClaudeLook::Resting);
    assert_eq!(sessions.changes_at(now + FINISHED_FOR), None);
}

/// Hooks run in the background, so a later hook's process can reach the
/// agent first.
#[test]
fn a_hook_that_arrives_late_changes_nothing() {
    let now = Instant::now();
    let mut sessions = ClaudeSessions::default();
    sessions.report("a", Prompt, 20, now);
    sessions.report("a", Stop, 10, now);
    assert_eq!(sessions.look(now), ClaudeLook::Working);
    sessions.report("a", Permission, 20, now);
    assert_eq!(
        sessions.look(now),
        ClaudeLook::Asking,
        "two hooks in one millisecond keep the order they arrived in"
    );
}

#[test]
fn an_ended_session_stays_at_rest_against_its_late_hooks() {
    let now = Instant::now();
    let mut sessions = ClaudeSessions::default();
    sessions.report("a", Prompt, 1, now);
    sessions.report("a", SessionEnd, 5, now);
    sessions.report("a", ToolDone, 4, now);
    assert_eq!(sessions.look(now), ClaudeLook::Resting);
    assert_eq!(sessions.changes_at(now), None);
}

#[test]
fn the_most_urgent_session_wins() {
    let now = Instant::now();
    let looks = [
        (Prompt, ClaudeLook::Working),
        (Stop, ClaudeLook::Finished),
        (Failure, ClaudeLook::Failed),
        (Permission, ClaudeLook::Asking),
    ];
    for (lower, (lower_event, lower_look)) in looks.iter().enumerate() {
        for (higher_event, higher_look) in &looks[lower + 1..] {
            for order in [
                [("a", *lower_event, 1), ("b", *higher_event, 1)],
                [("b", *higher_event, 1), ("a", *lower_event, 1)],
            ] {
                assert_eq!(
                    sessions(&order, now).look(now),
                    *higher_look,
                    "{higher_look:?} over {lower_look:?}"
                );
            }
        }
    }
}

#[test]
fn a_session_shows_again_when_a_more_urgent_one_ends() {
    let now = Instant::now();
    let sessions = sessions(&[("a", Prompt, 1), ("b", Stop, 1)], now);
    assert_eq!(sessions.look(now), ClaudeLook::Finished);
    assert_eq!(sessions.changes_at(now), Some(now + FINISHED_FOR));
    let later = now + FINISHED_FOR;
    assert_eq!(sessions.look(later), ClaudeLook::Working);
    assert_eq!(sessions.changes_at(later), Some(now + WORKING_FOR));
}

#[test]
fn a_session_that_goes_quiet_is_forgotten() {
    let now = Instant::now();
    let mut sessions = ClaudeSessions::default();
    sessions.report("a", SessionStart, 1, now);
    let later = now + FORGET_AFTER;
    sessions.report("b", Prompt, 2, later);
    sessions.report("a", Stop, 0, later);
    assert_eq!(
        sessions.look(later),
        ClaudeLook::Finished,
        "a forgotten session takes a hook as new, whatever its stamp"
    );
}

#[test]
fn only_an_active_look_shows_over_the_keys() {
    assert_eq!(ClaudeLook::Resting.shown(), None);
    for (look, breathes) in [
        (ClaudeLook::Working, true),
        (ClaudeLook::Asking, true),
        (ClaudeLook::Finished, false),
        (ClaudeLook::Failed, false),
    ] {
        let (_, effect) = look.shown().expect("an active look shows");
        assert_eq!(
            matches!(effect, LightEffect::Breathing { .. }),
            breathes,
            "{look:?}"
        );
    }
    let breathing = |look: ClaudeLook| match look.shown() {
        Some((_, LightEffect::Breathing { period_ms })) => period_ms,
        other => panic!("{look:?} breathes, not {other:?}"),
    };
    assert!(
        breathing(ClaudeLook::Asking) < breathing(ClaudeLook::Working),
        "a question fades faster than work"
    );
}

#[test]
fn a_tool_hook_repaints_only_when_the_look_changes() {
    let lights = ClaudeLights::default();
    let now = Instant::now();
    assert_eq!(
        lights.report("a", Prompt, 1, now),
        Repaint {
            look: Some(ClaudeLook::Working),
            wake_at: Some(now + WORKING_FOR),
        }
    );
    assert_eq!(
        lights.report("a", ToolDone, 2, now),
        Repaint {
            look: None,
            wake_at: None,
        },
        "the same look, and its wake is already owed"
    );
    assert_eq!(lights.look(now), ClaudeLook::Working);
}

#[test]
fn an_earlier_wake_is_asked_for_and_a_later_one_comes_from_the_wake() {
    let lights = ClaudeLights::default();
    let now = Instant::now();
    let working = lights.report("a", Prompt, 1, now).wake_at.unwrap();
    let finished = lights.report("b", Stop, 1, now);
    assert_eq!(
        finished,
        Repaint {
            look: Some(ClaudeLook::Finished),
            wake_at: Some(now + FINISHED_FOR),
        }
    );
    let at = now + FINISHED_FOR;
    assert_eq!(
        lights.wake(at, at),
        Repaint {
            look: Some(ClaudeLook::Working),
            wake_at: Some(working),
        },
        "the wake for the finished turn asks again for the working one"
    );
    assert_eq!(
        lights.wake(working, working),
        Repaint {
            look: Some(ClaudeLook::Resting),
            wake_at: None,
        }
    );
}

#[test]
fn a_wake_after_the_session_moved_on_only_asks_for_the_next_one() {
    let lights = ClaudeLights::default();
    let now = Instant::now();
    let wake = lights.report("a", Stop, 1, now).wake_at.unwrap();
    assert_eq!(
        lights.report("a", Prompt, 2, now),
        Repaint {
            look: Some(ClaudeLook::Working),
            wake_at: None,
        },
        "the earlier wake is still owed"
    );
    assert_eq!(
        lights.wake(wake, wake),
        Repaint {
            look: None,
            wake_at: Some(now + WORKING_FOR),
        }
    );
}

#[test]
fn every_step_of_a_turn_repaints_even_on_the_same_look() {
    let lights = ClaudeLights::default();
    let now = Instant::now();
    for (at_ms, event, look) in [
        (1, Prompt, ClaudeLook::Working),
        (2, Prompt, ClaudeLook::Working),
        (3, Permission, ClaudeLook::Asking),
        (4, Permission, ClaudeLook::Asking),
        (5, Stop, ClaudeLook::Finished),
        (6, Stop, ClaudeLook::Finished),
        (7, Failure, ClaudeLook::Failed),
        (8, Failure, ClaudeLook::Failed),
    ] {
        assert_eq!(
            lights.report("a", event, at_ms, now).look,
            Some(look),
            "{event:?} at {at_ms}"
        );
    }
}

#[test]
fn a_hook_that_arrives_late_repaints_nothing() {
    let lights = ClaudeLights::default();
    let now = Instant::now();
    lights.report("a", Prompt, 5, now);
    assert_eq!(
        lights.report("a", Stop, 4, now),
        Repaint {
            look: None,
            wake_at: None,
        },
        "older than the prompt it follows"
    );
    assert_eq!(lights.look(now), ClaudeLook::Working);
}

#[test]
fn a_wake_that_never_ran_does_not_hold_back_the_next_one() {
    let lights = ClaudeLights::default();
    let now = Instant::now();
    // Owed at the end of the flash, but nothing calls `wake` for it.
    let lost = lights.report("a", Stop, 1, now).wake_at.unwrap();
    let later = lost + 5 * MS;
    assert_eq!(
        lights.report("a", Stop, 2, later),
        Repaint {
            look: Some(ClaudeLook::Finished),
            wake_at: Some(later + FINISHED_FOR),
        },
        "the next flash still ends"
    );
}
