//! The routes behind and ahead of the one on show, for back and forward.

use crate::catalog::Hit;

use super::Route;

/// How many places back are kept.
const KEPT: usize = 50;

/// Which way through the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Back,
    Forward,
}

/// A place that was on show. A hit's page also keeps the hit, which a newer
/// search would otherwise have forgotten.
#[derive(Debug, Clone)]
pub(super) struct Visit {
    pub(super) route: Route,
    pub(super) hit: Option<Hit>,
    pub(super) entry: u64,
}

/// Both stacks have their nearest place last.
#[derive(Debug, Default)]
pub(super) struct History {
    back: Vec<Visit>,
    forward: Vec<Visit>,
}

impl History {
    pub(super) fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub(super) fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// `left` was on show until the user went somewhere new.
    pub(super) fn record(&mut self, left: Visit) {
        self.forward.clear();
        push(&mut self.back, left);
    }

    /// Takes the nearest place that way, keeping `current` for the way back.
    pub(super) fn step(&mut self, way: Step, current: Visit) -> Option<Visit> {
        let (from, to) = match way {
            Step::Back => (&mut self.back, &mut self.forward),
            Step::Forward => (&mut self.forward, &mut self.back),
        };
        let next = from.pop()?;
        push(to, current);
        Some(next)
    }

    /// Takes a deleted playlist out of both ways. No step is left that would
    /// show the same place again; `showing` is the place on show now.
    pub(super) fn forget_playlist(&mut self, id: &str, showing: &Route) {
        for stack in [&mut self.back, &mut self.forward] {
            stack.retain(
                |visit| !matches!(&visit.route, Route::Playlist { id: gone } if gone == id),
            );
            stack.dedup_by(|a, b| a.route == b.route);
            while stack.last().is_some_and(|visit| visit.route == *showing) {
                stack.pop();
            }
        }
    }
}

fn push(stack: &mut Vec<Visit>, visit: Visit) {
    stack.push(visit);
    if stack.len() > KEPT {
        stack.remove(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::test_support::{album_route, playlist_route, state_with_album, submit};
    use crate::state::{AppState, NavigationState, PageAsk};

    fn route(state: &AppState) -> Route {
        state.snapshot().navigation.route
    }

    fn can(navigation: &NavigationState) -> (bool, bool) {
        (navigation.can_go_back, navigation.can_go_forward)
    }

    #[test]
    fn there_is_nowhere_to_go_at_the_start() {
        let mut state = AppState::default();

        assert_eq!(can(&state.snapshot().navigation), (false, false));
        assert_eq!(state.step(Step::Back), None);
        assert_eq!(state.step(Step::Forward), None);
        assert_eq!(state.snapshot().navigation.revision, 0);
    }

    #[test]
    fn back_and_forward_walk_the_places_that_were_shown() {
        let mut state = AppState::default();
        let searched = state.navigate(Route::Search).unwrap().unwrap();
        assert_eq!(can(&searched), (true, false));
        state.navigate(Route::Library).unwrap();

        let back = state.step(Step::Back).unwrap();
        assert_eq!(
            (back.route.clone(), can(&back)),
            (Route::Search, (true, true))
        );
        assert_eq!(back.revision, 3);

        let home = state.step(Step::Back).unwrap();
        assert_eq!(
            (home.route.clone(), can(&home)),
            (Route::Home, (false, true))
        );

        let forward = state.step(Step::Forward).unwrap();
        assert_eq!(forward.route, Route::Search);
        assert_eq!(state.step(Step::Forward).unwrap().route, Route::Library);
        assert_eq!(state.step(Step::Forward), None);
    }

    #[test]
    fn a_step_returns_to_the_entry_that_was_left_and_a_new_place_gets_its_own() {
        let mut state = AppState::default();
        let search = state.navigate(Route::Search).unwrap().unwrap().entry;
        let home = state.navigate(Route::Home).unwrap().unwrap().entry;
        assert!(home != search && home != 0);

        assert_eq!(state.toggle_queue().entry, home);
        assert_eq!(state.step(Step::Back).unwrap().entry, search);
        assert_eq!(state.step(Step::Back).unwrap().entry, 0);
        assert_eq!(state.step(Step::Forward).unwrap().entry, search);
        assert_eq!(state.step(Step::Forward).unwrap().entry, home);
    }

    #[test]
    fn going_somewhere_new_drops_what_was_ahead() {
        let mut state = AppState::default();
        state.navigate(Route::Search).unwrap();
        state.step(Step::Back);

        let settings = state.navigate(Route::Settings).unwrap().unwrap();

        assert_eq!(can(&settings), (true, false));
    }

    #[test]
    fn showing_the_current_place_again_leaves_no_trace() {
        let mut state = AppState::default();

        state.navigate(Route::Home).unwrap();

        assert_eq!(can(&state.snapshot().navigation), (false, false));
    }

    #[test]
    fn the_queue_stays_as_it_is_across_steps() {
        let mut state = AppState::default();
        state.navigate(Route::Search).unwrap();
        let toggled = state.toggle_queue();
        assert_eq!(can(&toggled), (true, false));

        assert!(state.step(Step::Back).unwrap().queue_open);
    }

    #[test]
    fn only_the_latest_fifty_places_are_kept() {
        let mut state = AppState::default();
        for turn in 0..60 {
            let next = if turn % 2 == 0 {
                Route::Search
            } else {
                Route::Library
            };
            state.navigate(next).unwrap();
        }

        let steps = std::iter::from_fn(|| state.step(Step::Back)).count();

        assert_eq!(steps, KEPT);
    }

    #[test]
    fn a_hit_page_opens_again_after_a_newer_search_forgot_the_hit() {
        let mut state = state_with_album();
        state.navigate(album_route()).unwrap();
        state.navigate(Route::Home).unwrap();
        submit(&mut state, "something else");
        state.opened = None;
        assert!(state.navigate(album_route()).is_err());

        let back = state.step(Step::Back).unwrap();

        assert_eq!(back.route, album_route());
        let Route::Hit { id } = back.route else {
            panic!("not a hit page");
        };
        assert!(matches!(state.page_for(id, false), Ok(PageAsk::Ask(..))));
    }

    #[test]
    fn a_deleted_playlist_is_not_stepped_to() {
        let mut state = AppState::default();
        state.navigate(Route::Library).unwrap();
        state.navigate_known(playlist_route("mine"));
        state.navigate(Route::Settings).unwrap();
        state.navigate_known(playlist_route("mine"));

        let left = state.leave_playlist("mine").unwrap();

        assert_eq!(
            (left.route.clone(), can(&left)),
            (Route::Library, (true, false))
        );
        // Settings, then the Library it came from, then Home. Never the playlist.
        let walked: Vec<_> = std::iter::from_fn(|| state.step(Step::Back))
            .map(|navigation| navigation.route)
            .collect();
        assert_eq!(walked, [Route::Settings, Route::Library, Route::Home]);
    }

    #[test]
    fn deleting_a_playlist_that_was_the_only_way_back_says_so() {
        let mut state = AppState::default();
        let mine = playlist_route("mine");
        state.navigate_known(mine);
        state.navigate(Route::Home).unwrap();
        state.step(Step::Back);
        state.step(Step::Back);
        state.step(Step::Forward);
        state.step(Step::Forward);
        assert_eq!(route(&state), Route::Home);

        // Home, the playlist, Home: without the playlist there is nowhere to go.
        let changed = state.leave_playlist("mine").unwrap();

        assert_eq!(changed.route, Route::Home);
        assert_eq!(can(&changed), (false, false));
    }

    #[test]
    fn deleting_a_playlist_that_changes_nothing_on_show_is_not_announced() {
        let mut state = AppState::default();
        state.navigate_known(playlist_route("mine"));
        state.navigate(Route::Library).unwrap();
        state.step(Step::Back);
        state.step(Step::Back);

        assert_eq!(state.leave_playlist("mine"), None);
        assert_eq!(state.step(Step::Forward).unwrap().route, Route::Library);
    }
}
