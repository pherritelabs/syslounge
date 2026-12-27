//! Chooses the sessions and helpers that are shown, and keeps their order.
//!
//! There is room for a few only. The agents list more than that, because their
//! logs cannot tell which sessions have ended. The collector drops those first,
//! or they would take the places of sessions that still run.

use std::cmp::Reverse;
use std::collections::HashMap;

use crate::model::{Activity, Session, SessionKey};

const MAX_SESSIONS: usize = 8;
/// Over all sessions together.
const MAX_HELPERS: usize = 6;

/// What is shown now, in order.
#[derive(Default)]
pub(crate) struct Places {
    sessions: Vec<SessionKey>,
    /// By session and ID.
    helpers: Vec<(SessionKey, String)>,
}

impl Places {
    /// Those of these sessions that have a place, in its order. A session keeps
    /// its place until it is gone, or another one needs it more.
    pub(crate) fn fill(&mut self, mut sessions: Vec<Session>) -> Vec<Session> {
        // The busy ones come first, then those that changed last.
        let rank = |session: &Session| (idle_since(session).is_some(), Reverse(session.seen_ms));
        sessions.sort_by(|a, b| (rank(a), &a.key).cmp(&(rank(b), &b.key)));
        let keys: Vec<SessionKey> = sessions.iter().map(|session| session.key.clone()).collect();
        keep_places(&mut self.sessions, &keys, MAX_SESSIONS);
        self.make_room_for_busy(&sessions);
        sessions.retain(|session| self.sessions.contains(&session.key));
        sessions.sort_by_key(|session| self.sessions.iter().position(|key| *key == session.key));

        let helpers_of = |session: &Session| -> Vec<(SessionKey, String)> {
            let helpers = session.helpers.iter();
            let id = |id: &String| (session.key.clone(), id.clone());
            helpers.map(|helper| id(&helper.id)).collect()
        };
        let helpers: Vec<_> = sessions.iter().flat_map(helpers_of).collect();
        keep_places(&mut self.helpers, &helpers, MAX_HELPERS);
        for Session { key, helpers, .. } in &mut sessions {
            helpers.retain(|helper| {
                let mut shown = self.helpers.iter();
                shown.any(|(session, id)| session == key && *id == helper.id)
            });
        }
        sessions
    }

    /// Gives each of these sessions that is not shown, but has something to do,
    /// the place of the one that has waited longest for the user.
    fn make_room_for_busy(&mut self, sessions: &[Session]) {
        let idle: HashMap<&SessionKey, u64> = sessions
            .iter()
            .filter_map(|session| Some((&session.key, idle_since(session)?)))
            .collect();
        for Session { key, .. } in sessions {
            if idle.contains_key(key) || self.sessions.contains(key) {
                continue;
            }
            let shown = self.sessions.iter_mut();
            let longest = shown
                .filter_map(|shown| Some((*idle.get(shown)?, shown)))
                .min_by_key(|(since_ms, _)| *since_ms);
            let Some((_, place)) = longest else { return };
            *place = key.clone();
        }
    }
}

/// Since when a session has waited for the user. One with a running helper has
/// something to do, even while it waits.
fn idle_since(session: &Session) -> Option<u64> {
    let is_idle = session.activity == Activity::Waiting && session.helpers.is_empty();
    is_idle.then_some(session.since_ms)
}

/// Drops from `shown` what is no longer a candidate, and fills the free places
/// with the first of the others.
fn keep_places<T: PartialEq + Clone>(shown: &mut Vec<T>, candidates: &[T], places: usize) {
    shown.retain(|item| candidates.contains(item));
    for item in candidates {
        if shown.len() < places && !shown.contains(item) {
            shown.push(item.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AgentKind, Helper, HelperKind};

    /// A session that has done this since `since_ms`, when its log also changed.
    fn session(id: &str, activity: Activity, since_ms: u64) -> Session {
        Session {
            key: SessionKey {
                agent: AgentKind::Claude,
                id: id.to_string(),
            },
            project: "robot".to_string(),
            activity,
            since_ms,
            seen_ms: since_ms,
            steps: Vec::new(),
            helpers: Vec::new(),
        }
    }

    fn busy(id: &str, since_ms: u64) -> Session {
        session(id, Activity::Command, since_ms)
    }

    fn waiting(id: &str, since_ms: u64) -> Session {
        session(id, Activity::Waiting, since_ms)
    }

    fn with_helpers(mut session: Session, ids: &[&str]) -> Session {
        let helper = |id: &&str| Helper {
            id: id.to_string(),
            kind: HelperKind::General,
            activity: Activity::Thinking,
            since_ms: 0,
            steps: Vec::new(),
        };
        session.helpers = ids.iter().map(helper).collect();
        session
    }

    fn ids(sessions: &[Session]) -> Vec<&str> {
        let ids = sessions.iter().map(|session| session.key.id.as_str());
        ids.collect()
    }

    /// Eight sessions, of which f, g and h wait, g for the longest time.
    fn full_room() -> (Places, Vec<Session>) {
        let mut sessions: Vec<Session> = ["a", "b", "c", "d", "e"]
            .iter()
            .zip((60..=100).rev().step_by(10))
            .map(|(id, since_ms)| busy(id, since_ms))
            .collect();
        sessions.extend([waiting("h", 30), waiting("f", 20), waiting("g", 10)]);
        let mut places = Places::default();
        let shown = places.fill(sessions.clone());
        assert_eq!(ids(&shown), ["a", "b", "c", "d", "e", "h", "f", "g"]);
        (places, sessions)
    }

    #[test]
    fn at_most_eight_sessions_keep_their_place() {
        let names = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
        let mut sessions: Vec<Session> = names
            .iter()
            .zip((0..100).rev())
            .map(|(id, since_ms)| busy(id, since_ms))
            .collect();
        let mut places = Places::default();
        assert_eq!(ids(&places.fill(sessions.clone())), names[..8]);
        // Newer work elsewhere does not push out or reorder those shown.
        sessions[9].seen_ms = 200;
        sessions[5].seen_ms = 200;
        assert_eq!(ids(&places.fill(sessions.clone())), names[..8]);
        // A free place goes to the one that changed last.
        sessions.remove(2);
        let expected = ["0", "1", "3", "4", "5", "6", "7", "9"];
        assert_eq!(ids(&places.fill(sessions)), expected);
    }

    #[test]
    fn a_busy_session_replaces_the_one_that_waited_longest() {
        let (mut places, mut sessions) = full_room();
        sessions.push(busy("i", 200));
        let expected = ["a", "b", "c", "d", "e", "h", "f", "i"];
        assert_eq!(ids(&places.fill(sessions.clone())), expected);
        // Two more take the other places. The next one finds none.
        sessions.extend([busy("j", 303), busy("k", 302), busy("l", 301)]);
        let expected = ["a", "b", "c", "d", "e", "k", "j", "i"];
        assert_eq!(ids(&places.fill(sessions.clone())), expected);
        // At the first look, the busy ones get all the places.
        let shown = Places::default().fill(sessions);
        assert_eq!(shown.len(), 8);
        assert!(shown.iter().all(|s| s.activity == Activity::Command));
    }

    #[test]
    fn a_session_with_a_running_helper_is_not_replaced() {
        let (mut places, mut sessions) = full_room();
        // g has waited longest, but its helper works. f is next.
        sessions[7] = with_helpers(sessions[7].clone(), &["1"]);
        sessions.push(busy("i", 200));
        let shown = places.fill(sessions.clone());
        assert_eq!(ids(&shown), ["a", "b", "c", "d", "e", "h", "i", "g"]);
        assert_eq!(shown[7].helpers.len(), 1);
        // Once the helper has finished, g can be replaced.
        sessions[7].helpers.clear();
        sessions.push(busy("j", 200));
        let shown = places.fill(sessions);
        assert_eq!(ids(&shown), ["a", "b", "c", "d", "e", "h", "i", "j"]);
    }

    #[test]
    fn a_waiting_session_gets_a_place_only_with_a_running_helper() {
        let (mut places, mut sessions) = full_room();
        sessions.push(waiting("i", 200));
        let expected = ["a", "b", "c", "d", "e", "h", "f", "g"];
        assert_eq!(ids(&places.fill(sessions.clone())), expected);
        sessions[8] = with_helpers(sessions[8].clone(), &["1"]);
        let shown = places.fill(sessions);
        assert_eq!(ids(&shown), ["a", "b", "c", "d", "e", "h", "f", "i"]);
        assert_eq!(shown[7].helpers.len(), 1);
    }

    #[test]
    fn a_free_place_goes_to_a_busy_session_first() {
        let (mut places, mut sessions) = full_room();
        sessions.remove(0);
        sessions.extend([waiting("i", 201), busy("j", 200)]);
        let expected = ["b", "c", "d", "e", "h", "f", "g", "j"];
        assert_eq!(ids(&places.fill(sessions)), expected);
    }

    #[test]
    fn at_most_six_helpers_keep_their_place() {
        let mut places = Places::default();
        let mut shown = |a: &[&str], b: &[&str]| {
            let sessions = [(busy("a", 2), a), (busy("b", 1), b)];
            let sessions = sessions.map(|(session, helpers)| with_helpers(session, helpers));
            places
                .fill(sessions.to_vec())
                .into_iter()
                .map(|session| {
                    let ids = session.helpers.into_iter().map(|helper| helper.id);
                    ids.collect::<Vec<_>>().join(" ")
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            shown(&["1", "2", "3"], &["1", "2", "3"]),
            ["1 2 3", "1 2 3"]
        );
        assert_eq!(
            shown(&["1", "2", "3", "4"], &["1", "2", "3"]),
            ["1 2 3", "1 2 3"]
        );
        assert_eq!(
            shown(&["1", "2", "3", "4"], &["1", "3"]),
            ["1 2 3 4", "1 3"]
        );
    }

    #[test]
    fn helpers_of_hidden_sessions_take_no_places() {
        let (mut places, mut sessions) = full_room();
        for session in &mut sessions {
            session.activity = Activity::Command;
        }
        let many = ["1", "2", "3", "4", "5", "6"];
        sessions.insert(0, with_helpers(busy("i", 200), &many));
        sessions[8] = with_helpers(sessions[8].clone(), &["7"]);
        let shown = places.fill(sessions);
        assert_eq!(ids(&shown), ["a", "b", "c", "d", "e", "h", "f", "g"]);
        assert_eq!(shown[7].helpers[0].id, "7");
    }
}
