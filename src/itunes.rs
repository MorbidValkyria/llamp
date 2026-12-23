//! Brings over play counts and ratings from iTunes, or from Apple's Music
//! app. Both can export the whole library as one XML file.
//!
//! The song files in there usually have paths from another computer. That is
//! fine: `Records::follow_moved` finds the same songs here by their tags.

use std::path::{Path, PathBuf};

use plist::{Dictionary, Value};

use crate::{
    library::Song,
    records::{AlbumKey, seconds},
};

/// One song from iTunes.
pub struct Import {
    /// Its tags, and the path it had.
    pub song: Song,
    pub plays: u32,
    pub last_played: u64,
    /// 0 if you didn't rate it.
    pub stars: u8,
    pub album: Option<(AlbumKey, u8)>,
}

pub fn read(file: &Path) -> Result<Vec<Import>, String> {
    let library = Value::from_file(file).map_err(|error| {
        eprintln!("Can't read {}: {error}", file.display());
        "that is not an iTunes library in XML".to_owned()
    })?;
    songs_in(&library).ok_or_else(|| "there are no songs in that file".to_owned())
}

fn songs_in(library: &Value) -> Option<Vec<Import>> {
    let tracks = library.as_dictionary()?.get("Tracks")?.as_dictionary()?;
    let tracks = tracks.iter().filter_map(|(_, track)| track.as_dictionary());
    let songs: Vec<Import> = tracks.filter_map(import).collect();
    (!songs.is_empty()).then_some(songs)
}

fn import(track: &Dictionary) -> Option<Import> {
    let text = |name: &str| {
        let text = track.get(name).and_then(Value::as_string);
        text.unwrap_or_default().trim().to_owned()
    };
    let number = |name: &str| {
        let number = track.get(name).and_then(Value::as_signed_integer);
        u32::try_from(number.unwrap_or(0)).unwrap_or(0)
    };
    let is = |name: &str| track.get(name).and_then(Value::as_boolean) == Some(true);
    let date = |name: &str| {
        let date = track.get(name).and_then(Value::as_date);
        date.map_or(0, |date| seconds(date.into()))
    };
    if is("Podcast") || is("Has Video") || is("Movie") || is("TV Show") {
        return None;
    }
    let mut song = Song {
        path: match text("Location") {
            address if !address.is_empty() => path_in(&address),
            // Songs from the store may have no file.
            _ => PathBuf::from(format!("itunes/{}", text("Persistent ID"))),
        },
        title: text("Name"),
        artist: text("Artist"),
        album_artist: text("Album Artist"),
        album: text("Album"),
        duration: std::time::Duration::from_millis(number("Total Time").into()),
        added: date("Date Added"),
        ..Song::default()
    };
    if song.title.is_empty() {
        return None;
    }
    if song.album_artist.is_empty() {
        song.album_artist = song.artist.clone();
    }
    // iTunes counts 20 for each star. "Computed" ratings are its own guess,
    // made from the album or its songs.
    let stars = |name: &str| match is(&format!("{name} Computed")) {
        true => 0,
        false => (number(name).min(100) / 20) as u8,
    };
    let album = song.album_key().zip(Some(stars("Album Rating")));
    Some(Import {
        plays: number("Play Count"),
        last_played: date("Play Date UTC"),
        stars: stars("Rating"),
        album: album.filter(|(_, stars)| *stars > 0),
        song,
    })
}

/// `file://localhost/C:/Music/a%20b.mp3` means `C:/Music/a b.mp3`.
fn path_in(address: &str) -> PathBuf {
    let path = address.strip_prefix("file://").unwrap_or(address);
    let path = path.strip_prefix("localhost").unwrap_or(path);
    let path = crate::app::decode_address(path);
    let is_windows = path.as_bytes().get(2) == Some(&b':');
    PathBuf::from(if is_windows { &path[1..] } else { &path })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIBRARY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple Computer//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Major Version</key><integer>1</integer>
  <key>Tracks</key><dict>
    <key>101</key><dict>
      <key>Track ID</key><integer>101</integer>
      <key>Name</key><string>Rock &#38; Roll</string>
      <key>Artist</key><string>Björk</string>
      <key>Album</key><string>Post</string>
      <key>Total Time</key><integer>200400</integer>
      <key>Date Added</key><date>2004-05-06T07:08:09Z</date>
      <key>Play Count</key><integer>321</integer>
      <key>Play Date</key><integer>3500000000</integer>
      <key>Play Date UTC</key><date>2020-01-01T00:00:00Z</date>
      <key>Rating</key><integer>80</integer>
      <key>Album Rating</key><integer>100</integer>
      <key>Location</key><string>file://localhost/C:/Music/Bj%C3%B6rk/01%20Rock.mp3</string>
    </dict>
    <key>102</key><dict>
      <key>Name</key><string>Guess</string>
      <key>Rating</key><integer>60</integer>
      <key>Rating Computed</key><true/>
      <key>Location</key><string>file:///Users/me/a.m4a</string>
    </dict>
    <key>103</key><dict>
      <key>Name</key><string>Talk</string>
      <key>Podcast</key><true/>
    </dict>
  </dict>
</dict></plist>"#;

    #[test]
    fn reads_an_itunes_library() {
        let library = Value::from_reader_xml(LIBRARY.as_bytes()).unwrap();
        let songs = songs_in(&library).unwrap();
        assert_eq!(songs.len(), 2);
        let rock = &songs[0];
        assert_eq!(rock.song.title, "Rock & Roll");
        assert_eq!(rock.song.path, PathBuf::from("C:/Music/Björk/01 Rock.mp3"));
        assert_eq!(rock.song.duration.as_secs(), 200);
        assert_eq!(rock.song.added, 1_083_827_289);
        assert_eq!((rock.plays, rock.stars), (321, 4));
        assert_eq!(rock.last_played, 1_577_836_800);
        let key = ("björk".to_owned(), "post".to_owned());
        assert_eq!(rock.album, Some((key, 5)));
        assert_eq!(songs[1].stars, 0);
        assert_eq!(songs[1].song.path, PathBuf::from("/Users/me/a.m4a"));
    }

    #[test]
    fn other_files_are_refused() {
        assert!(
            songs_in(&Value::from_reader_xml("<plist><dict/></plist>".as_bytes()).unwrap())
                .is_none()
        );
        assert!(read(Path::new("/dev/null")).is_err());
    }
}
