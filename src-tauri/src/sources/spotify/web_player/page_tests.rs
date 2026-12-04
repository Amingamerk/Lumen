use super::*;

const ID: &str = "4uLU6hMCjMI75M1A2tKUQC";

fn state(change: impl FnOnce(&mut PageState)) -> PageState {
    let mut state = PageState {
        path: format!("/track/{ID}"),
        track_id: Some(ID.to_owned()),
        music_link: true,
        title: Some("Song".to_owned()),
        ..PageState::default()
    };
    change(&mut state);
    state
}

#[test]
fn only_a_base62_track_id_may_reach_an_address_or_a_script() {
    assert!(is_track_id(ID));
    for other in [
        "",
        "short",
        "4uLU6hMCjMI75M1A2tKUQC4",
        "4uLU6hMCjMI75M1A2tKUQ/",
        "4uLU6hMCjMI75M1A2tKU')",
        "4uLU6hMCjMI75M1A2tKUæ",
    ] {
        assert!(!is_track_id(other), "{other:?}");
    }
    assert_eq!(
        track_url(ID),
        format!("https://open.spotify.com/track/{ID}")
    );
}

#[test]
fn reads_what_the_script_sends_and_nothing_else() {
    let sent = format!(
        r#"{{"path":"/track/{ID}","play_button":true,"track_id":"{ID}","music_link":true,
        "title":"Song","shown_position":3,"shown_duration":200,"ends":1,"epoch":4,
        "media":{{"paused":false,"current_time":3.5,"error_code":null}},
        "ad":{{"testids":[],"title_says_ad":false,"skip_disabled":false}}}}"#
    );

    let page = parse(&sent).unwrap();

    assert!(page.shows(ID, "Song") && page.playing());
    assert_eq!(page.epoch, 4);
    assert_eq!(page.position(), Some(Duration::from_secs(3)));
    assert_eq!(page.duration(), Some(Duration::from_secs(200)));
    for other in ["null", "", "\"ok\"", "[1]"] {
        assert_eq!(parse(other), None, "{other:?}");
    }
}

#[test]
fn a_clock_the_page_does_not_show_falls_back_to_the_media_element() {
    let page = state(|s| {
        s.media = Some(Media {
            current_time: 7.0,
            ..Media::default()
        });
    });

    assert_eq!(page.position(), Some(Duration::from_secs(7)));
    assert_eq!(page.duration(), None);
}

#[test]
fn odd_numbers_from_the_page_are_not_taken() {
    for odd in [-1.0, f64::NAN, f64::INFINITY, 1e30] {
        let page = state(|s| {
            s.shown_position = Some(odd);
            s.shown_duration = Some(odd);
        });
        assert_eq!((page.position(), page.duration()), (None, None), "{odd}");
    }
}

#[test]
fn the_requested_song_is_shown_only_without_any_ad_signal() {
    assert!(state(|_| {}).shows(ID, "Song"));
    assert!(!state(|s| s.track_id = None).shows(ID, "Song"));
    assert!(!state(|s| s.track_id = Some("x".repeat(22))).shows(ID, "Song"));
    assert!(!state(|s| s.music_link = false).shows(ID, "Song"));
    assert!(!state(|s| s.ad.testids = vec!["ad-link".to_owned()]).shows(ID, "Song"));
    // An ad word beside a named song is the song's own, or left over.
    assert!(state(|s| s.ad.title_says_ad = true).shows(ID, "Song"));
    assert!(!state(|s| s.ad.skip_disabled = true).shows(ID, "Song"));
}

#[test]
fn the_title_on_the_page_must_be_the_requested_songs() {
    let titled = |shown: Option<&str>, asked: &str| {
        state(|s| s.title = shown.map(str::to_owned)).shows(ID, asked)
    };

    assert!(titled(Some("Øde Ø - Remastered"), "Øde Ø - Remastered"));
    // Neither case nor spacing tells two titles apart.
    assert!(titled(
        Some("ØDE  ø\u{a0}- remastered"),
        " øde Ø - Remastered "
    ));
    for other in ["Another song", "Øde Ø", "Øde Ø - Remastered 2", ""] {
        assert!(!titled(Some(other), "Øde Ø - Remastered"), "{other:?}");
    }
    assert!(!titled(None, "Song"));
    assert!(!titled(None, ""));
    assert!(!titled(Some(" "), ""));
}

#[test]
fn a_version_suffix_spotify_added_after_the_import_still_names_the_song() {
    const ASKED: &str = "Never Gonna Give You Up";
    let shown = |id: &str, title: &str, change: fn(&mut PageState)| {
        state(|s| {
            s.track_id = Some(id.to_owned());
            s.title = Some(title.to_owned());
            change(s);
        })
        .shows(ID, ASKED)
    };
    let same = |_: &mut PageState| {};

    for suffixed in [
        "Never Gonna Give You Up - 2022 Remaster",
        "never gonna  give you up -  Remastered 2009",
        "Never Gonna Give You Up - Live",
        "Never Gonna Give You Up - Radio Edit",
    ] {
        assert!(shown(ID, suffixed, same), "{suffixed:?}");
    }
    for other in [
        "Together Forever - 2022 Remaster",
        "Never Gonna Give You Up Again",
        "Never Gonna Give You Upbeat - Live",
        "Never Gonna Give You Up -",
        "Never Gonna Give You Up - ",
        "Never Gonna Give You Up-Live",
        "Never Gonna Give - You Up",
    ] {
        assert!(!shown(ID, other, same), "{other:?}");
    }
    let suffixed = "Never Gonna Give You Up - 2022 Remaster";
    assert!(!shown(&"x".repeat(22), suffixed, same));
    assert!(!shown(&"x".repeat(22), ASKED, same));
    assert!(!shown(ID, suffixed, |s| s.ad.testids = vec!["ad-link".to_owned()]));
    assert!(!shown(ID, suffixed, |s| s.ad.skip_disabled = true));
    assert!(!shown(ID, suffixed, |s| s.music_link = false));
    // No title in the library is not a prefix of every shown one.
    assert!(!state(|s| s.title = Some(" - Live".to_owned())).shows(ID, ""));
}

#[test]
fn a_start_may_be_pressed_only_on_the_requested_track_page_with_nothing_playing() {
    // The bar is empty, as on a fresh player: its skip button is locked.
    let empty = |change: fn(&mut PageState)| {
        let mut page = state(|s| {
            s.track_id = None;
            s.music_link = false;
            s.title = None;
            s.play_button = true;
            s.ad.skip_disabled = true;
        });
        change(&mut page);
        page.can_start(ID)
    };
    assert!(empty(|_| {}));
    assert!(empty(
        |s| s.path = "/intl-da/track/4uLU6hMCjMI75M1A2tKUQC".to_owned()
    ));
    assert!(!empty(|s| s.play_button = false));
    assert!(!empty(|s| s.path = "/".to_owned()));
    assert!(!empty(|s| s.path = format!("/track/{}", "x".repeat(22))));
    assert!(!empty(|s| s.ad.testids = vec!["ad-controls".to_owned()]));
    assert!(!empty(|s| s.ad.title_says_ad = true));
    assert!(!empty(|s| {
        s.media = Some(Media::default());
    }));
    // Something is there that is not clearly music.
    assert!(!empty(|s| s.title = Some("Spotify".to_owned())));
    // The account's last song, paused, does not stand in the way.
    assert!(
        state(|s| {
            s.track_id = Some("x".repeat(22));
            s.play_button = true;
            s.media = Some(Media {
                paused: true,
                ..Media::default()
            });
        })
        .can_start(ID)
    );
}

#[test]
fn tells_the_player_from_the_login_a_challenge_and_other_pages() {
    let at = |url: &str| location(&Url::parse(url).unwrap());

    assert_eq!(at("https://open.spotify.com/track/x"), Location::Player);
    assert_eq!(at("https://accounts.spotify.com/login"), Location::Login);
    assert_eq!(at("https://challenge.spotify.com/c"), Location::Challenge);
    assert_eq!(at("about:blank"), Location::Elsewhere);
    assert_eq!(
        at("https://open.spotify.com.evil.example/"),
        Location::Elsewhere
    );
    assert_eq!(at("http://open.spotify.com/"), Location::Elsewhere);
}

#[test]
fn the_volume_goes_to_the_page_on_the_same_curve_as_the_other_songs() {
    assert_eq!(
        state_call(100),
        "window.__lumenPlayer?.state(1.00000) ?? null"
    );
    assert_eq!(
        state_call(50),
        "window.__lumenPlayer?.state(0.12500) ?? null"
    );
    assert_eq!(
        state_call(0),
        "window.__lumenPlayer?.state(0.00000) ?? null"
    );
}

#[test]
fn only_what_names_itself_an_ad_is_one_to_skip() {
    assert!(state(|s| s.ad.testids = vec!["ad-link".to_owned()]).names_ad());
    let unnamed = state(|s| {
        s.track_id = None;
        s.ad.title_says_ad = true;
    });
    assert!(unnamed.names_ad() && unnamed.ad());
    let song = state(|s| s.ad.title_says_ad = true);
    assert!(!song.names_ad() && !song.ad());
    assert!(!state(|s| s.ad.skip_disabled = true).names_ad());
    assert!(!state(|_| {}).names_ad());
}

#[test]
fn the_word_to_be_heard_carries_the_title_as_the_page_showed_it() {
    assert_eq!(
        hear_call(ID, "Song", 7),
        format!("window.__lumenPlayer?.hear('{ID}', \"Song\", 7)")
    );
    // A title cannot get out of its quotes.
    let call = hear_call(ID, "a\"); alert(1); (\"\\\n", 0);
    assert_eq!(
        call,
        format!(r#"window.__lumenPlayer?.hear('{ID}', "a\"); alert(1); (\"\\\n", 0)"#)
    );
}

#[test]
fn every_press_names_the_song_it_is_meant_for() {
    let call = |action| action_call(&action, ID);

    assert_eq!(call(Action::SkipAd), "window.__lumenPlayer?.skipAd()");
    assert_eq!(
        call(Action::Start),
        format!("window.__lumenPlayer?.start('{ID}')")
    );
    assert_eq!(
        call(Action::Resume),
        format!("window.__lumenPlayer?.resume('{ID}')")
    );
    assert_eq!(
        call(Action::Pause),
        format!("window.__lumenPlayer?.pause('{ID}')")
    );
    assert_eq!(
        call(Action::Seek(0.25)),
        format!("window.__lumenPlayer?.seek('{ID}', 0.25000)")
    );
}

#[test]
fn the_script_defines_every_call() {
    for name in ["state(", "start(", "resume(", "pause(", "seek(", "leave("] {
        assert!(SCRIPT.contains(&format!("    {name}")), "{name}");
    }
    assert!(LEAVE_CALL.ends_with("leave()"));
}
