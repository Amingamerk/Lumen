use super::super::AdStep;
use super::super::page::{AdSignals, Location, Media, PageState};
use super::*;

const ID: &str = "4uLU6hMCjMI75M1A2tKUQC";
const OTHER: &str = "7ouMYWpwJ422jRcDASZB7P";
const SONG: u64 = 200;

/// The now-playing bar shows `id` at `position` seconds.
fn bar(id: &str, playing: bool, position: u64) -> PageState {
    PageState {
        path: format!("/track/{ID}"),
        play_button: true,
        track_id: Some(id.to_owned()),
        music_link: true,
        title: Some("Song".to_owned()),
        shown_position: Some(position as f64),
        shown_duration: Some(SONG as f64),
        media: Some(Media {
            paused: !playing,
            current_time: position as f64,
            error_code: None,
        }),
        ..PageState::default()
    }
}

/// The song's own page, before anything has been loaded into the player.
fn track_page() -> PageState {
    PageState {
        path: format!("/track/{ID}"),
        play_button: true,
        ..PageState::default()
    }
}

fn advert() -> PageState {
    PageState {
        path: format!("/track/{ID}"),
        play_button: true,
        title: Some("Advertisement".to_owned()),
        media: Some(Media::default()),
        ad: AdSignals {
            testids: vec!["ad-controls".to_owned()],
            title_says_ad: true,
            skip_disabled: true,
        },
        ..PageState::default()
    }
}

struct Rig {
    session: Session,
    now: Duration,
    actions: Vec<Action>,
    ads: Vec<AdStep>,
}

/// A load that is to play from the start.
fn rig() -> Rig {
    rig_at(0, true)
}

fn rig_at(start: u64, playing: bool) -> Rig {
    let mut session = Session::new(ID, "Song", Duration::from_secs(start), Duration::ZERO);
    session.set_playing(playing, Duration::ZERO);
    Rig {
        session,
        now: Duration::ZERO,
        actions: Vec::new(),
        ads: Vec::new(),
    }
}

impl Rig {
    fn read(&mut self, reading: Option<Reading>) -> Look {
        self.now += Duration::from_millis(500);
        let look = self.session.look(reading.as_ref(), self.now);
        self.actions.extend(look.actions.clone());
        self.ads.extend(look.ads.clone());
        look
    }

    fn look(&mut self, page: PageState) -> Look {
        self.read(Some(Reading {
            location: Location::Player,
            page: Some(page),
        }))
    }

    /// Reads the same page for `secs` seconds; the last look, or the one that
    /// settled something.
    fn hold(&mut self, secs: u64, page: &PageState) -> Look {
        let mut last = Look::default();
        for _ in 0..secs * 2 {
            last = self.look(page.clone());
            if last.outcome.is_some() {
                break;
            }
        }
        last
    }

    /// The song plays from `from` to `to`, a second at a time.
    fn play(&mut self, from: u64, to: u64) {
        for position in from..=to {
            self.look(bar(ID, true, position));
            self.look(bar(ID, true, position));
        }
    }

    fn playing_at(position: u64) -> Self {
        let mut rig = rig();
        rig.play(position - 3, position);
        rig
    }

    fn set_playing(&mut self, playing: bool) {
        self.session.set_playing(playing, self.now);
    }
}

#[test]
fn the_window_is_heard_only_while_it_clearly_plays_the_requested_song() {
    let mut rig = Rig::playing_at(10);
    assert!(rig.look(bar(ID, true, 11)).audible);

    let mut skip_locked = bar(ID, true, 11);
    skip_locked.ad.skip_disabled = true;
    let mut ad_title = bar(ID, true, 11);
    ad_title.track_id = None;
    ad_title.ad.title_says_ad = true;
    let mut ad_element = bar(ID, true, 11);
    ad_element.ad.testids = vec!["ad-link".to_owned()];
    let mut unnamed = bar(ID, true, 11);
    unnamed.track_id = None;
    let mut logged_out = bar(ID, true, 11);
    logged_out.logged_out = true;
    // The id is still the requested one, the title is already another song's.
    let mut retitled = bar(ID, true, 11);
    retitled.title = Some("Another song".to_owned());
    let unclear = [
        bar(ID, false, 11),
        bar(OTHER, true, 11),
        advert(),
        track_page(),
        PageState::default(),
        skip_locked,
        retitled,
        ad_title,
        ad_element,
        unnamed,
        logged_out,
    ];
    for page in unclear {
        assert!(!rig.look(page.clone()).audible, "{page:?}");
        assert!(rig.look(bar(ID, true, 12)).audible);
    }
    assert!(!rig.read(None).audible);
    for location in [Location::Elsewhere, Location::Login] {
        let reading = Reading {
            location,
            page: Some(bar(ID, true, 12)),
        };
        assert!(!rig.read(Some(reading)).audible, "{location:?}");
    }
    let silent = Reading {
        location: Location::Player,
        page: None,
    };
    assert!(!rig.read(Some(silent)).audible);
}

#[test]
fn a_pause_mutes_even_while_the_page_still_plays() {
    let mut rig = Rig::playing_at(10);

    rig.set_playing(false);

    assert!(!rig.look(bar(ID, true, 11)).audible);
}

#[test]
fn nothing_is_heard_before_the_requested_song_plays() {
    let mut rig = rig();

    for page in [
        track_page(),
        advert(),
        bar(OTHER, true, 3),
        bar(ID, false, 0),
    ] {
        let look = rig.look(page);
        assert!(!look.audible && !look.started && look.events.is_empty());
    }
}

#[test]
fn a_song_spotify_has_since_given_a_version_still_starts() {
    let remaster = |id: &str| {
        let mut page = bar(id, true, 1);
        page.title = Some("Song - 2022 Remaster".to_owned());
        page
    };
    let mut rig = rig();
    let mut ad = remaster(ID);
    ad.ad.testids = vec!["ad-link".to_owned()];

    for unclear in [remaster(OTHER), ad] {
        let look = rig.look(unclear);
        assert!(!look.audible && !look.started);
    }
    let look = rig.look(remaster(ID));

    assert!(look.started && look.audible);
}

#[test]
fn a_song_the_page_starts_by_itself_is_never_pressed() {
    let mut rig = rig();
    rig.hold(2, &track_page());

    let started = rig.look(bar(ID, true, 0));
    rig.play(1, 20);

    assert!(started.started);
    assert_eq!(rig.actions, []);
}

#[test]
fn it_reports_the_load_then_the_length_and_the_progress() {
    let mut rig = rig();

    let first = rig.look(bar(ID, true, 0));
    let second = rig.look(bar(ID, true, 1));
    let third = rig.look(bar(ID, true, 1));

    assert_eq!(
        first.events,
        [
            EngineEvent::Loaded,
            EngineEvent::Duration,
            EngineEvent::Progress
        ]
    );
    assert_eq!(second.events, [EngineEvent::Progress]);
    assert_eq!(third.events, []);
    assert!(!second.started);
    assert_eq!(rig.session.position(), Duration::from_secs(1));
    assert_eq!(rig.session.duration(), Duration::from_secs(SONG));
}

#[test]
fn play_is_pressed_once_when_the_page_does_not_start_the_song() {
    let mut rig = rig();

    rig.hold(4, &track_page());
    assert_eq!(rig.actions, [], "the page gets time to start it");
    rig.hold(2, &track_page());
    assert_eq!(rig.actions, [Action::Start]);

    let look = rig.hold(30, &track_page());

    assert_eq!(rig.actions, [Action::Start]);
    assert_eq!(look.outcome, Some(Outcome::Failed));
}

#[test]
fn the_song_shown_paused_is_resumed_once() {
    let mut rig = rig();

    rig.hold(6, &bar(ID, false, 0));

    assert_eq!(rig.actions, [Action::Resume]);
    // It starts and the page pauses it again: still no second press.
    rig.look(bar(ID, true, 0));
    rig.hold(5, &bar(ID, false, 0));
    assert_eq!(rig.actions, [Action::Resume]);
}

/// The signed-in page shows the song in its bar a moment before there is sound.
#[test]
fn a_song_that_has_just_shown_in_the_bar_is_given_time_to_sound() {
    let mut rig = rig();
    rig.hold(3, &track_page());
    let mut shown = bar(ID, false, 0);
    shown.media = None;
    rig.hold(2, &shown);

    let started = rig.look(bar(ID, true, 0));

    assert!(started.started);
    assert_eq!(rig.actions, [], "a press would pause the page's own start");
}

#[test]
fn a_pause_and_resume_before_the_start_give_no_second_press() {
    let mut rig = rig();
    rig.hold(6, &track_page());
    assert_eq!(rig.actions, [Action::Start]);

    rig.set_playing(false);
    rig.hold(1, &track_page());
    rig.set_playing(true);
    rig.hold(10, &track_page());

    assert_eq!(rig.actions, [Action::Start]);
}

#[test]
fn a_song_paused_between_the_press_and_the_start_is_still_paused_once() {
    let mut rig = rig();
    rig.hold(6, &track_page());
    rig.set_playing(false);

    rig.hold(5, &bar(ID, true, 0));

    assert_eq!(rig.actions, [Action::Start, Action::Pause]);
}

#[test]
fn nothing_is_pressed_during_an_ad_or_in_an_unclear_state() {
    let unclear = PageState {
        title: Some("Spotify".to_owned()),
        ..track_page()
    };
    let mut elsewhere = track_page();
    elsewhere.path = "/".to_owned();
    let mut ad_over_song = bar(ID, false, 0);
    ad_over_song.ad.testids = vec!["ad-link".to_owned()];
    for page in [unclear, elsewhere, bar(OTHER, true, 5)] {
        let mut rig = rig();

        rig.hold(20, &page);

        assert_eq!(rig.actions, [], "{page:?}");
    }
    // An ad gets its skip and nothing else.
    for page in [advert(), ad_over_song] {
        let mut rig = rig();

        rig.hold(20, &page);

        assert_eq!(rig.actions, [Action::SkipAd], "{page:?}");
    }
}

#[test]
fn the_wait_before_a_press_starts_over_after_an_unclear_look() {
    let mut rig = rig();
    rig.hold(3, &track_page());
    rig.look(advert());

    rig.hold(3, &track_page());

    assert_eq!(rig.actions, [Action::SkipAd]);
}

#[test]
fn a_load_that_does_not_play_within_15_seconds_fails() {
    let mut rig = rig();

    let before = rig.hold(14, &PageState::default());
    let after = rig.hold(2, &PageState::default());

    assert_eq!(before.outcome, None);
    assert_eq!(after.outcome, Some(Outcome::Failed));
    assert!(!after.audible);
}

#[test]
fn a_page_that_never_answers_fails_the_load() {
    let mut rig = rig();

    let outcomes: Vec<_> = (0..40).filter_map(|_| rig.read(None).outcome).collect();

    assert_eq!(outcomes, [Outcome::Failed]);
}

#[test]
fn nothing_more_comes_after_an_outcome() {
    let mut rig = rig();
    rig.hold(20, &advert());

    let look = rig.look(bar(ID, true, 0));

    assert_eq!(look, Look::default());
}

#[test]
fn a_paused_load_is_loaded_once_shown_pressed_never_and_does_not_fail() {
    let mut rig = rig_at(0, false);

    let first = rig.look(track_page());
    let later = rig.hold(60, &track_page());

    assert_eq!(first.events, [EngineEvent::Loaded]);
    assert_eq!(later.outcome, None);
    assert_eq!(rig.actions, []);
    // Resumed, it gets the usual wait and one press.
    rig.set_playing(true);
    rig.hold(6, &track_page());
    assert_eq!(rig.actions, [Action::Start]);
}

#[test]
fn a_paused_load_the_page_starts_anyway_is_paused_once_and_stays_silent() {
    let mut rig = rig_at(0, false);

    let first = rig.look(bar(ID, true, 0));
    rig.hold(5, &bar(ID, true, 0));

    assert!(first.started && !first.audible);
    assert_eq!(rig.actions, [Action::Pause]);
}

#[test]
fn pause_and_resume_are_each_pressed_once() {
    let mut rig = Rig::playing_at(10);

    rig.set_playing(false);
    rig.hold(3, &bar(ID, true, 10));
    assert_eq!(rig.actions, [Action::Pause]);
    assert_eq!(rig.hold(60, &bar(ID, false, 11)).outcome, None);

    rig.set_playing(true);
    rig.hold(3, &bar(ID, false, 11));
    rig.play(12, 15);

    assert_eq!(rig.actions, [Action::Pause, Action::Resume]);
}

#[test]
fn a_quick_pause_and_resume_still_ends_up_playing() {
    let mut rig = Rig::playing_at(10);
    rig.set_playing(false);
    rig.look(bar(ID, true, 10));
    rig.set_playing(true);
    // The page has not taken the pause yet, then does.
    rig.look(bar(ID, true, 10));

    rig.hold(3, &bar(ID, false, 10));

    assert_eq!(rig.actions, [Action::Pause, Action::Resume]);
}

#[test]
fn a_pause_the_page_makes_itself_is_not_pressed_away_and_ends_in_a_failure() {
    let mut rig = Rig::playing_at(10);

    let look = rig.hold(20, &bar(ID, false, 10));

    assert_eq!(rig.actions, []);
    assert_eq!(look.outcome, Some(Outcome::Failed));
}

#[test]
fn a_song_that_stands_still_for_10_seconds_fails() {
    let mut rig = Rig::playing_at(10);

    let before = rig.hold(9, &bar(ID, true, 10));
    let after = rig.hold(2, &bar(ID, true, 10));

    assert_eq!(before.outcome, None);
    assert_eq!(after.outcome, Some(Outcome::Failed));
}

#[test]
fn a_pause_the_page_never_takes_ends_in_a_failure() {
    let mut rig = Rig::playing_at(10);
    rig.set_playing(false);

    // The page plays on, muted, with its one press spent.
    let mut outcomes = Vec::new();
    for position in 11..=22 {
        outcomes.push(rig.look(bar(ID, true, position)).outcome);
        outcomes.push(rig.look(bar(ID, true, position)).outcome);
    }

    assert_eq!(rig.actions, [Action::Pause]);
    assert_eq!(outcomes[..18], [None; 18]);
    assert!(outcomes.contains(&Some(Outcome::Failed)));
}

#[test]
fn a_pause_the_page_takes_unseen_ends_in_no_failure() {
    let mut rig = Rig::playing_at(10);
    rig.set_playing(false);
    rig.look(bar(ID, true, 11));
    // It stops, and its player shows no song from then on.
    let cleared = PageState {
        media: Some(Media {
            paused: true,
            ..Media::default()
        }),
        ..PageState::default()
    };

    let look = rig.hold(20, &cleared);

    assert_eq!(look.outcome, None);
}

#[test]
fn no_control_is_pressed_while_an_ad_signal_is_up() {
    let mut over_song = bar(ID, true, 50);
    over_song.ad.testids = vec!["ad-link".to_owned()];
    let mut locked = bar(ID, true, 50);
    locked.ad.skip_disabled = true;
    // The skip is for an ad that says it is one, and for nothing else.
    for (page, pressed) in [(over_song, vec![Action::SkipAd]), (locked, vec![])] {
        let mut rig = Rig::playing_at(50);

        rig.set_playing(false);
        rig.hold(2, &page);
        rig.session.seek(Duration::from_secs(100), rig.now);
        rig.set_playing(true);
        let mut paused = page.clone();
        paused.media = Some(Media {
            paused: true,
            ..Media::default()
        });
        rig.hold(2, &paused);

        assert_eq!(rig.actions, pressed, "{page:?}");
    }
}

#[test]
fn a_start_part_way_in_is_sought_once_the_song_plays() {
    let mut rig = rig_at(50, true);
    assert_eq!(rig.session.position(), Duration::from_secs(50));
    rig.hold(2, &track_page());

    rig.look(bar(ID, true, 0));
    rig.look(bar(ID, true, 50));

    assert_eq!(rig.actions, [Action::Seek(0.25)]);
}

#[test]
fn a_seek_is_made_once_and_waits_out_an_unclear_page() {
    let mut rig = Rig::playing_at(10);

    rig.session.seek(Duration::from_secs(100), rig.now);
    assert_eq!(rig.session.position(), Duration::from_secs(100));
    rig.hold(2, &advert());
    assert_eq!(rig.actions, [Action::SkipAd]);
    rig.look(bar(ID, true, 10));
    rig.play(100, 102);

    assert_eq!(rig.actions, [Action::SkipAd, Action::Seek(0.5)]);
}

#[test]
fn the_song_ends_when_its_media_element_says_so() {
    let mut rig = Rig::playing_at(190);
    let mut ended = bar(ID, false, 190);
    ended.ends = 1;

    let look = rig.look(ended);

    assert_eq!(look.outcome, Some(Outcome::Ended));
    assert!(!look.audible);
}

#[test]
fn an_end_heard_early_in_the_song_is_another_elements() {
    let mut rig = Rig::playing_at(10);
    let mut page = bar(ID, true, 11);
    page.ends = 1;

    assert_eq!(rig.look(page.clone()).outcome, None);
    page.shown_position = Some(12.0);
    assert_eq!(rig.look(page).outcome, None);
}

#[test]
fn the_song_ends_when_the_page_moves_on_close_to_its_end() {
    for next in [bar(OTHER, true, 0), advert(), track_page()] {
        let mut rig = Rig::playing_at(197);

        let look = rig.look(next.clone());

        assert_eq!(look.outcome, Some(Outcome::Ended), "{next:?}");
        assert!(!look.audible);
    }
}

#[test]
fn the_song_ends_when_it_stops_at_its_end_or_starts_over() {
    let mut rig = Rig::playing_at(199);
    assert_eq!(rig.look(bar(ID, false, 199)).outcome, None);
    assert_eq!(
        rig.hold(3, &bar(ID, false, 199)).outcome,
        Some(Outcome::Ended)
    );

    let mut rig = Rig::playing_at(198);
    assert_eq!(rig.look(bar(ID, true, 0)).outcome, Some(Outcome::Ended));
}

#[test]
fn it_says_when_the_end_is_near() {
    assert!(!Rig::playing_at(100).session.near_end());
    assert!(Rig::playing_at(196).session.near_end());
    assert!(!rig().session.near_end());
}

#[test]
fn a_page_that_moves_to_another_song_mid_way_fails() {
    let mut rig = Rig::playing_at(50);

    let before = rig.hold(2, &bar(OTHER, true, 1));
    let after = rig.hold(3, &bar(OTHER, true, 1));

    assert_eq!(before.outcome, None);
    assert_eq!(after.outcome, Some(Outcome::Failed));
}

#[test]
fn an_ad_is_muted_at_the_first_look_and_its_skip_pressed_once() {
    let mut rig = Rig::playing_at(50);

    let first = rig.look(advert());

    assert!(!first.audible);
    assert_eq!(first.actions, [Action::SkipAd]);
    assert_eq!(first.ads, [AdStep::Seen]);
    let held = rig.hold(2, &advert());
    assert!(!held.audible && held.outcome.is_none());
    assert_eq!(rig.actions, [Action::SkipAd]);
    assert_eq!(rig.ads, [AdStep::Seen]);
}

#[test]
fn an_ad_that_stays_is_left_for_the_match() {
    for mut rig in [rig(), Rig::playing_at(50)] {
        let before = rig.hold(3, &advert());
        let after = rig.hold(1, &advert());

        assert_eq!(before.outcome, None);
        assert_eq!(after.outcome, Some(Outcome::Failed));
        assert!(!after.audible);
        assert_eq!(rig.actions, [Action::SkipAd]);
        assert_eq!(rig.ads, [AdStep::Seen, AdStep::FellBack]);
    }
}

#[test]
fn an_ad_that_goes_for_the_requested_song_counts_as_skipped() {
    let mut rig = Rig::playing_at(50);
    rig.hold(2, &advert());

    let back = rig.look(bar(ID, true, 51));

    assert!(back.audible);
    assert_eq!(rig.ads, [AdStep::Seen, AdStep::Skipped]);
    // The next one is an ad of its own.
    rig.look(advert());
    assert_eq!(rig.actions, [Action::SkipAd, Action::SkipAd]);
    assert_eq!(rig.ads[2..], [AdStep::Seen]);
}

#[test]
fn a_song_gets_its_full_time_to_start_after_a_skipped_ad() {
    let mut rig = rig();
    rig.hold(13, &PageState::default());
    rig.hold(2, &advert());

    let look = rig.hold(3, &bar(ID, false, 0));

    assert_eq!(look.outcome, None);
    assert_eq!(rig.ads, [AdStep::Seen, AdStep::Skipped]);
    assert!(rig.look(bar(ID, true, 0)).audible);
}

#[test]
fn nothing_but_the_requested_song_ends_an_ad_well() {
    let unclear = [
        // Another song, as after a skip that went too far.
        bar(OTHER, true, 1),
        // Nothing at all.
        PageState::default(),
    ];
    for page in unclear {
        for mut rig in [rig(), Rig::playing_at(50)] {
            rig.look(advert());

            let look = rig.hold(20, &page);

            assert!(!look.audible, "{page:?}");
            assert_eq!(look.outcome, Some(Outcome::Failed), "{page:?}");
            assert_eq!(rig.ads, [AdStep::Seen, AdStep::FellBack], "{page:?}");
        }
    }
}

#[test]
fn another_song_after_an_ad_is_given_up_on_soon_even_before_the_start() {
    let mut rig = rig();
    rig.look(advert());

    let look = rig.hold(4, &bar(OTHER, true, 1));

    assert_eq!(look.outcome, Some(Outcome::Failed));
}

#[test]
fn an_ad_that_ends_part_way_through_does_not_end_the_song() {
    let mut rig = Rig::playing_at(150);
    rig.look(advert());
    let mut over = advert();
    over.ends = 1;

    assert_eq!(rig.look(over).outcome, None);
}

#[test]
fn a_locked_skip_button_alone_mutes_but_is_no_ad_to_count() {
    let mut rig = Rig::playing_at(50);
    let mut locked = bar(ID, true, 51);
    locked.ad.skip_disabled = true;

    let look = rig.hold(5, &locked);

    assert!(!look.audible && look.outcome.is_none());
    assert_eq!(rig.actions, []);
    assert_eq!(rig.ads, []);
}

#[test]
fn a_song_that_comes_back_paused_from_an_ad_is_resumed() {
    let mut rig = Rig::playing_at(50);

    // After one ad and after the next.
    for _ in 0..2 {
        rig.look(advert());
        rig.look(bar(ID, false, 50));
        rig.hold(3, &bar(ID, true, 51));
    }

    assert_eq!(
        rig.actions,
        [
            Action::SkipAd,
            Action::Resume,
            Action::SkipAd,
            Action::Resume
        ]
    );
}

#[test]
fn an_ad_before_the_start_gives_no_second_press_to_start_the_song() {
    let mut rig = rig();
    rig.hold(5, &track_page());
    rig.look(advert());

    rig.hold(8, &bar(ID, false, 0));

    assert_eq!(rig.actions, [Action::Start, Action::SkipAd]);
}

#[test]
fn a_song_that_does_not_come_back_once_the_ad_is_gone_is_left_in_the_ads_time() {
    let mut locked = bar(ID, false, 50);
    locked.ad.skip_disabled = true;
    for page in [PageState::default(), track_page(), locked] {
        for mut rig in [rig(), Rig::playing_at(50)] {
            rig.look(advert());

            let before = rig.hold(2, &page);
            let after = rig.hold(1, &page);

            assert_eq!(before.outcome, None, "{page:?}");
            assert_eq!(after.outcome, Some(Outcome::Failed), "{page:?}");
            assert_eq!(rig.ads, [AdStep::Seen, AdStep::FellBack], "{page:?}");
        }
    }
}

#[test]
fn the_ads_time_does_not_run_out_on_a_paused_song_once_the_ad_is_gone() {
    let mut rig = Rig::playing_at(50);
    rig.look(advert());
    rig.set_playing(false);

    assert_eq!(rig.hold(10, &PageState::default()).outcome, None);

    // Playing again, it has that time once more.
    rig.set_playing(true);
    assert_eq!(rig.hold(2, &PageState::default()).outcome, None);
    assert_eq!(
        rig.hold(2, &PageState::default()).outcome,
        Some(Outcome::Failed)
    );
}

#[test]
fn a_media_error_fails_at_once() {
    let mut rig = Rig::playing_at(10);
    let mut page = bar(ID, true, 11);
    page.media.as_mut().unwrap().error_code = Some(4);

    let look = rig.look(page);

    assert_eq!(look.outcome, Some(Outcome::Failed));
    assert!(!look.audible);
}

#[test]
fn a_challenge_stops_playback_at_once() {
    let mut framed = bar(ID, true, 11);
    framed.challenge = true;
    let readings = [
        Reading {
            location: Location::Player,
            page: Some(framed),
        },
        Reading {
            location: Location::Challenge,
            page: None,
        },
    ];
    for reading in readings {
        let mut rig = Rig::playing_at(10);

        let look = rig.read(Some(reading));

        assert_eq!(look.outcome, Some(Outcome::Stopped(StopReason::Challenge)));
        assert!(!look.audible && look.actions.is_empty());
    }
}

#[test]
fn staying_on_the_login_page_stops_playback_but_passing_it_does_not() {
    let login = Reading {
        location: Location::Login,
        page: None,
    };
    let mut rig = rig();
    for _ in 0..10 {
        assert_eq!(rig.read(Some(login.clone())).outcome, None);
    }
    rig.look(track_page());

    let outcomes: Vec<_> = (0..25)
        .filter_map(|_| rig.read(Some(login.clone())).outcome)
        .collect();

    assert_eq!(outcomes, [Outcome::Stopped(StopReason::SessionRejected)]);
}

#[test]
fn a_login_button_that_stays_stops_playback() {
    let mut page = track_page();
    page.logged_out = true;
    let mut rig = rig();

    let before = rig.hold(4, &page);
    let after = rig.hold(2, &page);

    assert_eq!(before.outcome, None);
    assert_eq!(
        after.outcome,
        Some(Outcome::Stopped(StopReason::SessionRejected))
    );
    assert_eq!(rig.actions, []);
}
