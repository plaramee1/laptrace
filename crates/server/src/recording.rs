//! When laps are NOT recorded (#66): a manual pause, and EVO session types we
//! do not know, such as free roam (released after this was written; its value
//! is unknown, so anything outside the documented practice/qualify/race/hotlap
//! types is left out). Live data, the engineer and the shaker keep running.

use laptrace_proto::Game;

/// EVO's documented session types (acc.rs `evo_session_to_csp`).
pub const EVO_KNOWN_SESSIONS: std::ops::RangeInclusive<i32> = 0..=3;

/// Why laps are not being recorded right now, or None when they are.
pub fn skip_reason(game: Option<Game>, evo_session: Option<i32>, paused: bool) -> Option<String> {
    if paused {
        return Some("Recording paused".into());
    }
    match (game, evo_session) {
        (Some(Game::Evo), Some(s)) if !EVO_KNOWN_SESSIONS.contains(&s) => Some(format!("Not recording: EVO session type {s} (free roam?)")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_known_sessions_only() {
        for s in 0..=3 {
            assert_eq!(skip_reason(Some(Game::Evo), Some(s), false), None, "EVO session {s}");
        }
        assert!(skip_reason(Some(Game::Evo), Some(4), false).unwrap().contains("session type 4"));
        assert!(skip_reason(Some(Game::Evo), Some(-1), false).is_some());
        assert_eq!(skip_reason(Some(Game::Evo), None, false), None, "no static page yet");
        assert_eq!(skip_reason(Some(Game::Ac), Some(9), false), None, "AC sessions are not filtered");
    }

    #[test]
    fn pause_wins() {
        assert_eq!(skip_reason(Some(Game::Ac), None, true).as_deref(), Some("Recording paused"));
    }
}
