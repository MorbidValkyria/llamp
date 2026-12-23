//! What the player remembers about your music: how often you played a song,
//! how many stars you gave it, and your smart playlists.
//!
//! The music files themselves are never changed. Everything is in one JSON
//! file, usually `~/.local/share/llamp/library.json`. It may hold years of
//! listening, so the code is careful never to throw it away.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

use crate::{itunes::Import, library::Song, session, smart::SmartList};

pub const DAY: u64 = 24 * 60 * 60;

/// What we remember about one file.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Record {
    pub plays: u32,
    /// In seconds since 1970, or 0 for never.
    pub last_played: u64,
    /// 1 to 5 stars, or 0 without a rating.
    pub stars: u8,
    /// When it came to iTunes, if it was brought over from there.
    pub added: u64,
    name: Name,
}

/// What recognizes a song after its file was moved, in lower case.
#[derive(Clone, Default, PartialEq, Debug)]
struct Name {
    title: String,
    artist: String,
    album: String,
    seconds: u64,
}

impl Name {
    fn of(song: &Song) -> Self {
        Self {
            title: song.title.trim().to_lowercase(),
            artist: song.artist.trim().to_lowercase(),
            album: song.album.trim().to_lowercase(),
            seconds: song.duration.as_secs(),
        }
    }

    /// The same song, though its album may be spelled in another way. The
    /// length tells it apart from other versions, such as a live one.
    fn is_like(&self, other: &Self) -> bool {
        self.title == other.title
            && self.artist == other.artist
            && (self.album == other.album || self.seconds.abs_diff(other.seconds) <= 2)
    }
}

impl Record {
    /// Adds what is known from elsewhere. Doing it twice changes nothing.
    fn merge(&mut self, other: Self) {
        self.plays = self.plays.max(other.plays);
        self.last_played = self.last_played.max(other.last_played);
        if self.stars == 0 {
            self.stars = other.stars;
        }
        if self.added == 0 {
            self.added = other.added;
        }
    }
}

/// The artist and title of an album, in lower case.
pub type AlbumKey = (String, String);

pub struct Records {
    songs: BTreeMap<PathBuf, Record>,
    albums: BTreeMap<AlbumKey, u8>,
    pub lists: Vec<SmartList>,
    /// Is there anything that isn't written down yet?
    changed: bool,
    backed_up: bool,
}

impl Records {
    pub fn new() -> Self {
        Self {
            songs: BTreeMap::new(),
            albums: BTreeMap::new(),
            lists: SmartList::examples(),
            changed: false,
            backed_up: false,
        }
    }

    pub fn of(&self, song: &Path) -> Record {
        self.songs.get(song).cloned().unwrap_or_default()
    }

    fn edit(&mut self, song: &Song) -> &mut Record {
        self.changed = true;
        let record = self.songs.entry(song.path.clone()).or_default();
        record.name = Name::of(song);
        record
    }

    pub fn count_play(&mut self, song: &Song) {
        let record = self.edit(song);
        record.plays += 1;
        record.last_played = now();
    }

    pub fn rate(&mut self, song: &Song, stars: u8) {
        self.edit(song).stars = stars.min(5);
    }

    /// The stars you gave the album as a whole.
    pub fn album_stars(&self, album: &AlbumKey) -> u8 {
        self.albums.get(album).copied().unwrap_or(0)
    }

    pub fn rate_album(&mut self, album: AlbumKey, stars: u8) {
        self.changed = true;
        match stars {
            0 => self.albums.remove(&album),
            stars => self.albums.insert(album, stars.min(5)),
        };
    }

    pub fn lists_changed(&mut self) {
        self.changed = true;
    }

    /// Takes over the counts and ratings from iTunes. What you did here
    /// since then counts more. Follow with `follow_moved`.
    pub fn import(&mut self, songs: Vec<Import>) {
        self.changed = true;
        for import in songs {
            let record = self.songs.entry(import.song.path.clone()).or_default();
            if record.name == Name::default() {
                record.name = Name::of(&import.song);
            }
            record.merge(Record {
                plays: import.plays,
                last_played: import.last_played,
                stars: import.stars,
                added: import.song.added,
                name: Name::default(),
            });
            if let Some((album, stars)) = import.album {
                self.albums.entry(album).or_insert(stars);
            }
        }
    }

    /// When a file was moved or renamed, or comes from another computer, its
    /// record is still under the old path. This finds the song by its tags
    /// and moves the record along. The others wait until their song shows up.
    pub fn follow_moved(&mut self, songs: &[Song]) {
        let here: HashSet<&Path> = songs.iter().map(|song| song.path.as_path()).collect();
        // By title and artist, because the album can be spelled differently.
        let mut lost: HashMap<(String, String), Vec<(Name, PathBuf)>> = HashMap::new();
        for (path, record) in &self.songs {
            // The same file can have two paths, for example through a link.
            // On a Mac, "ö" can even be written in two ways.
            let is_lost = !here.contains(path.as_path())
                && !record.name.title.is_empty()
                && fs::canonicalize(path).map_or(true, |real| here.contains(real.as_path()));
            if is_lost {
                let key = (record.name.title.clone(), record.name.artist.clone());
                let entry = (record.name.clone(), path.clone());
                lost.entry(key).or_default().push(entry);
            }
        }
        // First those that match exactly, then the ones that are close.
        for exactly in [true, false] {
            for song in songs {
                let name = Name::of(song);
                let Some(waiting) = lost.get_mut(&(name.title.clone(), name.artist.clone())) else {
                    continue;
                };
                let fits = |(other, _): &(Name, PathBuf)| match exactly {
                    true => other.album == name.album,
                    false => other.is_like(&name),
                };
                if let Some(at) = waiting.iter().position(fits)
                    && let Some(old) = self.songs.remove(&waiting.swap_remove(at).1)
                {
                    let record = self.songs.entry(song.path.clone()).or_default();
                    record.merge(old);
                    record.name = name;
                    self.changed = true;
                }
            }
        }
    }

    /// How many of these songs were ever played or rated.
    pub fn count_known(&self, songs: &[Song]) -> usize {
        let known = songs.iter().filter_map(|song| self.songs.get(&song.path));
        known.filter(|r| r.plays > 0 || r.stars > 0).count()
    }

    // ----- The file -----

    pub fn load() -> Self {
        let Some(file) = file() else {
            return Self::new();
        };
        match fs::read_to_string(&file) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|| {
                // Keep what is left of it, instead of writing over it.
                let broken = file.with_extension("broken.json");
                eprintln!(
                    "{} is damaged, kept as {}",
                    file.display(),
                    broken.display()
                );
                let _ = fs::rename(&file, broken);
                Self::new()
            }),
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    eprintln!("Can't read {}: {error}", file.display());
                }
                Self::new()
            }
        }
    }

    /// Writes down what changed. The version from before this session stays
    /// next to it as `library.backup.json`.
    pub fn save(&mut self) {
        let Some(file) = file().filter(|_| self.changed) else {
            return;
        };
        if !std::mem::replace(&mut self.backed_up, true) {
            let _ = fs::copy(&file, file.with_extension("backup.json"));
        }
        match session::write(&file, &self.to_text()) {
            Ok(()) => self.changed = false,
            Err(error) => eprintln!("Can't save {}: {error}", file.display()),
        }
    }

    fn to_text(&self) -> String {
        let songs = self.songs.iter().map(|(path, record)| {
            json!({
                "path": path.to_string_lossy(),
                "title": record.name.title,
                "artist": record.name.artist,
                "album": record.name.album,
                "seconds": record.name.seconds,
                "plays": record.plays,
                "last_played": record.last_played,
                "stars": record.stars,
                "added": record.added,
            })
        });
        let albums = self.albums.iter().map(
            |((artist, album), stars)| json!({"artist": artist, "album": album, "stars": stars}),
        );
        let lists = self.lists.iter().map(SmartList::to_json);
        let everything = json!({
            "songs": songs.collect::<Value>(),
            "albums": albums.collect::<Value>(),
            "smart_playlists": lists.collect::<Value>(),
        });
        format!("{everything:#}\n")
    }

    fn parse(text: &str) -> Option<Self> {
        let everything: Value = serde_json::from_str(text).ok()?;
        let text = |value: &Value, name: &str| value[name].as_str().unwrap_or_default().to_owned();
        let number = |value: &Value, name: &str| value[name].as_u64().unwrap_or(0);
        let mut records = Self::new();
        for song in everything["songs"].as_array()? {
            let record = Record {
                plays: number(song, "plays") as u32,
                last_played: number(song, "last_played"),
                stars: number(song, "stars").min(5) as u8,
                added: number(song, "added"),
                name: Name {
                    title: text(song, "title"),
                    artist: text(song, "artist"),
                    album: text(song, "album"),
                    seconds: number(song, "seconds"),
                },
            };
            records.songs.insert(text(song, "path").into(), record);
        }
        for album in everything["albums"].as_array()? {
            let key = (text(album, "artist"), text(album, "album"));
            let stars = number(album, "stars").min(5) as u8;
            records.albums.insert(key, stars);
        }
        if let Some(lists) = everything["smart_playlists"].as_array() {
            records.lists = lists.iter().filter_map(SmartList::from_json).collect();
        }
        Some(records)
    }
}

fn file() -> Option<PathBuf> {
    let data = session::folder("XDG_DATA_HOME", ".local/share")?;
    Some(data.join("library.json"))
}

/// Seconds since 1970.
pub fn now() -> u64 {
    seconds(SystemTime::now())
}

pub fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs())
}

/// How long ago something was, in words.
pub fn time_ago(then: u64) -> String {
    let count = |n: u64, unit: &str| match n {
        1 => format!("1 {unit} ago"),
        n => format!("{n} {unit}s ago"),
    };
    let passed = now().saturating_sub(then);
    match passed / DAY {
        _ if then == 0 => "never".to_owned(),
        0 if passed < 60 => "just now".to_owned(),
        0 if passed < 3600 => count(passed / 60, "minute"),
        0 => count(passed / 3600, "hour"),
        days @ 1..60 => count(days, "day"),
        days @ 60..730 => count(days / 30, "month"),
        days => count(days / 365, "year"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(path: &str, title: &str) -> Song {
        Song {
            path: path.into(),
            title: title.to_owned(),
            artist: "Someone".to_owned(),
            ..Song::default()
        }
    }

    #[test]
    fn survives_being_saved() {
        let mut records = Records::new();
        records.count_play(&song("/m/a \"b\".mp3", "A"));
        records.count_play(&song("/m/a \"b\".mp3", "A"));
        records.rate(&song("/m/c.mp3", "C"), 9);
        records.rate_album(("x".to_owned(), "y".to_owned()), 4);
        records.lists.truncate(2);
        let again = Records::parse(&records.to_text()).unwrap();
        assert_eq!(again.songs, records.songs);
        assert_eq!(again.of(Path::new("/m/a \"b\".mp3")).plays, 2);
        assert_eq!(again.of(Path::new("/m/c.mp3")).stars, 5);
        assert_eq!(again.albums, records.albums);
        assert_eq!(again.lists, records.lists);
    }

    #[test]
    fn a_damaged_file_is_noticed() {
        for text in ["", "{", "[]", "{\"songs\": 3}"] {
            assert!(Records::parse(text).is_none());
        }
    }

    #[test]
    fn records_follow_a_moved_file() {
        let mut records = Records::new();
        records.rate(&song("/gone/a.mp3", "A"), 5);
        records.rate(&song("/gone/b.mp3", "B"), 3);
        records.follow_moved(&[song("/new/a.mp3", "A"), song("/new/copy.mp3", "A")]);
        assert_eq!(records.of(Path::new("/new/a.mp3")).stars, 5);
        assert_eq!(records.of(Path::new("/new/copy.mp3")).stars, 0);
        assert_eq!(records.of(Path::new("/gone/b.mp3")).stars, 3);
        assert_eq!(records.songs.len(), 2);
    }

    #[test]
    fn takes_over_what_itunes_knows() {
        let import = |title: &str, album: &str, seconds: u64, plays| Import {
            song: Song {
                album: album.to_owned(),
                duration: std::time::Duration::from_secs(seconds),
                added: 77,
                ..song(&format!("C:/{title} {album}.mp3"), title)
            },
            plays,
            last_played: 5,
            stars: 4,
            album: Some((("x".to_owned(), "y".to_owned()), 3)),
        };
        let here = |path: &str, title: &str, album: &str, seconds: u64| Song {
            album: album.to_owned(),
            duration: std::time::Duration::from_secs(seconds),
            ..song(path, title)
        };
        let songs = [
            here("/live.mp3", "One", "Live", 300),
            here("/one.mp3", "One", "First (Deluxe)", 201),
            here("/two.mp3", "TWO", "Second", 100),
        ];
        let mut records = Records::new();
        records.rate(&songs[2], 2);
        records.count_play(&songs[2]);
        // Importing again must not count anything twice.
        for _ in 0..2 {
            records.import(vec![
                import("One", "First", 200, 10),
                import("Two", "Second", 100, 20),
                import("Not here", "", 1, 30),
            ]);
            records.follow_moved(&songs);
        }
        let of = |path: &str| records.of(Path::new(path));
        assert_eq!(of("/live.mp3").plays, 0);
        assert_eq!((of("/one.mp3").plays, of("/one.mp3").stars), (10, 4));
        assert_eq!((of("/two.mp3").plays, of("/two.mp3").stars), (20, 2));
        assert_eq!(of("/two.mp3").added, 77);
        assert_eq!(of("C:/Not here .mp3").plays, 30);
        assert_eq!(records.songs.len(), 3);
        assert_eq!(records.count_known(&songs), 2);
        assert_eq!(records.album_stars(&("x".to_owned(), "y".to_owned())), 3);
    }

    #[test]
    fn says_how_long_ago() {
        assert_eq!(time_ago(0), "never");
        assert_eq!(time_ago(now()), "just now");
        assert_eq!(time_ago(now() - DAY), "1 day ago");
        assert_eq!(time_ago(now() - 90 * DAY), "3 months ago");
    }
}
