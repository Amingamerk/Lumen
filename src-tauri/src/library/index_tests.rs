//! That the look-ups which run once per song are served by an index. Asserted on
//! the query plan, which does not depend on how fast the machine is.

use rusqlite::Connection;

use super::{schema, soundcloud, tracks};

fn plan(sql: &str) -> String {
    let mut conn = Connection::open_in_memory().unwrap();
    schema::migrate(&mut conn).unwrap();
    let mut ask = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let values = vec!["x"; ask.parameter_count()];
    let lines: Vec<String> = ask
        .query_map(rusqlite::params_from_iter(values), |row| row.get(3))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    lines.join("\n")
}

#[test]
fn a_staged_soundcloud_song_is_found_by_its_id() {
    for sql in [
        soundcloud::FILL_SONG,
        soundcloud::FILL_ASKED_SONG,
        soundcloud::DROP_ASKED_SONG,
    ] {
        let plan = plan(sql);
        assert!(plan.contains("soundcloud_staging_by_song"), "{sql}\n{plan}");
        assert!(plan.contains("song_id=?"), "{sql}\n{plan}");
    }
}

#[test]
fn a_tracks_playlist_entries_are_found_by_the_track() {
    let plan = plan("SELECT 1 FROM playlist_entries WHERE track_id = ?1");
    assert!(plan.contains("playlist_entries_by_track"), "{plan}");
}

#[test]
fn a_tracks_staged_spotify_places_are_found_by_the_track() {
    let plan = plan("SELECT 1 FROM spotify_staging WHERE track_id = ?1");
    assert!(plan.contains("spotify_staging_by_track"), "{plan}");
}

#[test]
fn a_slice_of_tracks_and_their_refs_are_read_without_a_table_scan() {
    for sql in [tracks::songs_sql(), tracks::refs_sql()] {
        let plan = plan(&sql);
        let scanned = plan.lines().any(|line| {
            ["tracks", "own", "s", "m"].iter().any(|table| {
                line == format!("SCAN {table}") || line.starts_with(&format!("SCAN {table} "))
            })
        });
        assert!(!scanned, "{sql}\n{plan}");
    }
}
