//! Finding radio stations with <https://www.radio-browser.info>, a free list
//! kept by its users. What you search for is sent to them, and nothing else.

use std::path::PathBuf;

use serde_json::Value;

use crate::{library::Song, radio};

/// They ask programs to spread over their servers. The first name leads to
/// any of them, the others are for when that doesn't work.
const SERVERS: [&str; 3] = ["all", "de1", "fi1"];
const MOST: &str = "200";

pub const GENRES: [&str; 20] = [
    "rock",
    "metal",
    "classic rock",
    "punk",
    "alternative",
    "pop",
    "80s",
    "90s",
    "hip hop",
    "electronic",
    "techno",
    "ambient",
    "jazz",
    "blues",
    "soul",
    "reggae",
    "latin",
    "country",
    "classical",
    "news",
];

/// The most popular stations with this genre and with this in their name.
/// Both may be empty.
pub fn find(genre: &str, name: &str) -> Result<Vec<Song>, String> {
    let web = radio::web();
    let mut error = String::new();
    for server in SERVERS {
        let address = format!("https://{server}.api.radio-browser.info/json/stations/search");
        let answer = web
            .get(&address)
            .query("tag", genre)
            .query("name", name)
            .query("limit", MOST)
            .query("order", "clickcount")
            .query("reverse", "true")
            .query("hidebroken", "true")
            .call()
            .and_then(|answer| answer.into_body().read_to_string());
        match answer {
            Ok(text) => return Ok(read_stations(&text)),
            Err(problem) => error = problem.to_string(),
        }
    }
    Err(error)
}

/// Reads their answer: a list of stations in JSON. A station is stored like
/// a song, so that the library can show it like one.
fn read_stations(text: &str) -> Vec<Song> {
    let Ok(Value::Array(stations)) = serde_json::from_str(text) else {
        return Vec::new();
    };
    let read = |station: &Value| {
        let text = |name: &str| station[name].as_str().unwrap_or_default().trim().to_owned();
        let address = match text("url_resolved") {
            address if address.is_empty() => text("url"),
            address => address,
        };
        let can_play = matches!(
            text("codec").as_str(),
            "MP3" | "AAC" | "AAC+" | "OGG" | "FLAC" | "UNKNOWN" | ""
        );
        let is_hls = station["hls"].as_i64() == Some(1);
        if !can_play || is_hls || !radio::is_address(address.as_ref()) {
            return None;
        }
        let genres: Vec<_> = text("tags").split(',').take(3).map(str::to_owned).collect();
        let bitrate = station["bitrate"].as_u64().unwrap_or(0);
        Some(Song {
            path: PathBuf::from(address),
            title: text("name"),
            artist: genres.join(", "),
            album: text("country"),
            kbps: bitrate.try_into().unwrap_or(0),
            ..Song::default()
        })
    };
    stations.iter().filter_map(read).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_stations_that_can_be_played() {
        let found = read_stations(
            r#"[
            {"name":" One ","url":"http://a/","url_resolved":"http://b/","tags":"x,y,z,w",
             "country":"Peru","codec":"MP3","bitrate":128,"hls":0},
            {"name":"Two","url":"http://c/","url_resolved":"","codec":"AAC","hls":0},
            {"name":"Hls","url":"http://d/","codec":"AAC","hls":1},
            {"name":"Odd","url":"file:///etc/passwd","codec":"MP3"},
            {"name":5}, null]"#,
        );
        let titles: Vec<_> = found.iter().map(|s| (s.title.as_str(), s.kbps)).collect();
        assert_eq!(titles, [("One", 128), ("Two", 0)]);
        assert_eq!(found[0].path, PathBuf::from("http://b/"));
        assert_eq!(found[0].artist, "x, y, z");
        assert!(read_stations("<html>").is_empty());
    }
}
