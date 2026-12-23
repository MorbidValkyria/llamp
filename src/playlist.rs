//! The list of tracks and the order they play in.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::{player::TrackInfo, radio::is_address};

pub const AUDIO_EXTENSIONS: [&str; 8] = ["mp3", "flac", "ogg", "oga", "wav", "m4a", "m4b", "aac"];

/// Names a track for as long as the program runs, wherever it moves to.
pub type TrackId = u64;

pub struct Track {
    pub id: TrackId,
    pub path: PathBuf,
    /// Filled in later, because reading the tags of many files takes a while.
    pub info: Option<TrackInfo>,
    pub selected: bool,
}

impl Track {
    pub fn title(&self) -> String {
        match &self.info {
            Some(info) => info.title.clone(),
            None if is_address(&self.path) => self.path.display().to_string(),
            None => self
                .path
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }

    pub fn duration(&self) -> Duration {
        self.info.as_ref().map_or(Duration::ZERO, |i| i.duration)
    }
}

/// Something to add to the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    /// Radio stations have no tags to read, so their name comes along.
    pub name: Option<String>,
}

impl From<PathBuf> for Found {
    fn from(path: PathBuf) -> Self {
        Self { path, name: None }
    }
}

#[derive(Default)]
pub struct Playlist {
    tracks: Vec<Track>,
    next_id: TrackId,
    current: Option<TrackId>,
    /// If the current track is removed: where it was, so that the music goes
    /// on from there.
    gap: usize,
    /// The order of play while shuffling. Empty when shuffle is off.
    shuffled: Vec<TrackId>,
    shuffle: bool,
    pub repeat: bool,
}

#[derive(Clone, Copy)]
pub enum Sort {
    Title,
    FileName,
    Reverse,
    Random,
}

impl Playlist {
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// Adds tracks to the end. Returns their ids.
    pub fn add(&mut self, found: Vec<Found>) -> Vec<TrackId> {
        let was_empty = self.tracks.is_empty();
        let mut added = Vec::new();
        for Found { path, name } in found {
            let id = self.next_id;
            self.next_id += 1;
            added.push(id);
            self.tracks.push(Track {
                id,
                path,
                info: name.map(TrackInfo::named),
                selected: false,
            });
        }
        if was_empty {
            self.current = self.tracks.first().map(|t| t.id);
        }
        if self.shuffle {
            let mut new = added.clone();
            shuffle(&mut new);
            self.shuffled.extend(new);
        }
        added
    }

    pub fn clear(&mut self) {
        self.tracks.clear();
        self.shuffled.clear();
        self.current = None;
        self.gap = 0;
    }

    pub fn set_info(&mut self, mut infos: HashMap<TrackId, TrackInfo>) {
        for track in &mut self.tracks {
            if let Some(info) = infos.remove(&track.id) {
                track.info = Some(info);
            }
        }
    }

    /// The position of the current track in the list, counted from 0.
    pub fn current_index(&self) -> Option<usize> {
        let id = self.current?;
        self.tracks.iter().position(|t| t.id == id)
    }

    pub fn set_current(&mut self, index: usize) {
        if let Some(track) = self.tracks.get(index) {
            self.current = Some(track.id);
        }
    }

    /// Moves to the next track. Returns false at the end of the list.
    pub fn next(&mut self) -> bool {
        self.step(true)
    }

    /// Moves to the previous track. Returns false at the start of the list.
    pub fn previous(&mut self) -> bool {
        self.step(false)
    }

    fn step(&mut self, forward: bool) -> bool {
        let count = self.tracks.len();
        if count == 0 {
            return false;
        }
        let position = match self.current {
            Some(id) if self.shuffle => self.shuffled.iter().position(|&i| i == id),
            Some(_) => self.current_index(),
            None => None,
        };
        let target = match (position, forward) {
            (Some(at), true) => Some(at + 1),
            (Some(at), false) => at.checked_sub(1),
            // The current track was removed: what came after it slid into
            // its place.
            (None, true) => Some(self.gap),
            (None, false) => self.gap.checked_sub(1),
        };
        let target = match target {
            Some(at) if at < count => at,
            _ if !self.repeat => return false,
            _ if forward => 0,
            _ => count - 1,
        };
        self.current = Some(if self.shuffle {
            self.shuffled[target]
        } else {
            self.tracks[target].id
        });
        true
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    /// Turns shuffle on or off without interrupting the current track.
    pub fn set_shuffle(&mut self, on: bool) {
        self.shuffle = on;
        self.shuffled.clear();
        self.gap = 0;
        if on {
            self.shuffled = self.tracks.iter().map(|t| t.id).collect();
            shuffle(&mut self.shuffled);
            // The current track goes first, so that every other one still plays.
            if let Some(at) = self.shuffled.iter().position(|&i| Some(i) == self.current) {
                self.shuffled.swap(0, at);
            }
        }
    }

    // ----- Selecting and editing -----

    /// Selects exactly the tracks for which `wanted` says yes.
    pub fn select(&mut self, wanted: impl Fn(usize, &Track) -> bool) {
        for i in 0..self.tracks.len() {
            self.tracks[i].selected = wanted(i, &self.tracks[i]);
        }
    }

    pub fn toggle_selected(&mut self, index: usize) {
        if let Some(track) = self.tracks.get_mut(index) {
            track.selected = !track.selected;
        }
    }

    /// Removes the tracks for which `unwanted` says yes.
    pub fn remove(&mut self, unwanted: impl Fn(&Track) -> bool) {
        let position = |list: &mut dyn Iterator<Item = TrackId>, id| {
            let mut kept_before = 0;
            for other in list {
                if Some(other) == id {
                    break;
                }
                kept_before += 1;
            }
            kept_before
        };
        let gone: HashSet<TrackId> = self
            .tracks
            .iter()
            .filter(|t| unwanted(t))
            .map(|t| t.id)
            .collect();

        if self.current.is_some_and(|id| gone.contains(&id)) {
            // Count the tracks before this one that stay.
            let stays = |id: &TrackId| !gone.contains(id) || Some(*id) == self.current;
            self.gap = if self.shuffle {
                position(
                    &mut self.shuffled.iter().copied().filter(stays),
                    self.current,
                )
            } else {
                position(
                    &mut self.tracks.iter().map(|t| t.id).filter(stays),
                    self.current,
                )
            };
            self.current = None;
        }
        self.tracks.retain(|t| !gone.contains(&t.id));
        self.shuffled.retain(|id| !gone.contains(id));
    }

    /// Moves every selected track up or down by one place. Does nothing when
    /// one of them is already at the edge.
    pub fn move_selected(&mut self, down: bool) -> bool {
        let edge = if down {
            self.tracks.last()
        } else {
            self.tracks.first()
        };
        if edge.is_none_or(|track| track.selected) {
            return false;
        }
        if down {
            for i in (0..self.tracks.len() - 1).rev() {
                if self.tracks[i].selected {
                    self.tracks.swap(i, i + 1);
                }
            }
        } else {
            for i in 1..self.tracks.len() {
                if self.tracks[i].selected {
                    self.tracks.swap(i - 1, i);
                }
            }
        }
        true
    }

    pub fn sort(&mut self, how: Sort) {
        match how {
            // "Cached", because making the key is slower than comparing it.
            Sort::Title => self.tracks.sort_by_cached_key(|t| t.title().to_lowercase()),
            Sort::FileName => self.tracks.sort_by_cached_key(|t| {
                let name = t.path.file_name().unwrap_or_default();
                name.to_string_lossy().to_lowercase()
            }),
            Sort::Reverse => self.tracks.reverse(),
            Sort::Random => shuffle(&mut self.tracks),
        }
    }

    // ----- Files -----

    /// Writes the list as M3U, which nearly every player can read.
    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        fs::write(file, self.to_m3u())
    }

    pub fn to_m3u(&self) -> String {
        let mut text = String::from("#EXTM3U\n");
        for track in &self.tracks {
            let path = match std::path::absolute(&track.path) {
                Ok(path) if !is_address(&track.path) => path,
                _ => track.path.clone(),
            };
            let seconds = track.duration().as_secs();
            // Writing to a String can't fail.
            let _ = writeln!(text, "#EXTINF:{seconds},{}", track.title());
            let _ = writeln!(text, "{}", path.display());
        }
        text
    }
}

/// Fisher-Yates shuffle with a tiny random number generator (xorshift),
/// seeded from the clock. Plenty for music, never use it for secrets.
fn shuffle<T>(items: &mut [T]) {
    let mut state = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |t| t.as_nanos() as u64)
        | 1;
    for i in (1..items.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        items.swap(i, (state % (i as u64 + 1)) as usize);
    }
}

pub fn find_audio_files(paths: &[PathBuf]) -> Vec<Found> {
    let mut found = Vec::new();
    for path in paths {
        if is_address(path) {
            found.push(path.clone().into());
        } else if path.is_dir() {
            search_folder(path, &mut found);
        } else if has_extension(path, &["m3u", "m3u8"]) {
            read_m3u(path, &mut found);
        } else {
            // A file that was named directly is always tried.
            found.push(path.clone().into());
        }
    }
    found
}

fn search_folder(folder: &Path, found: &mut Vec<Found>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        // `file_type` does not follow links, so a link that points back to
        // its own parent folder can't trap us in a loop.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            search_folder(&path, found);
        } else if path.is_file() && has_extension(&path, &AUDIO_EXTENSIONS) {
            found.push(path.into());
        }
    }
}

fn read_m3u(file: &Path, found: &mut Vec<Found>) {
    let Ok(bytes) = fs::read(file) else { return };
    let folder = file.parent().unwrap_or(Path::new(""));
    let text = String::from_utf8_lossy(&bytes);
    let mut name = None;
    // Some programs start files with an invisible mark.
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if let Some(note) = line.strip_prefix("#EXTINF:") {
            // The seconds, a comma, and the name.
            name = note.split_once(',').map(|(_, name)| name.trim().to_owned());
        } else if is_address(Path::new(line)) {
            let path = PathBuf::from(line);
            let name = name.take().filter(|name| !name.is_empty());
            found.push(Found { path, name });
        } else if !line.is_empty() && !line.starts_with('#') && !line.contains("://") {
            // Joining an absolute path replaces the folder.
            found.push(folder.join(line).into());
            name = None;
        }
    }
}

pub fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| extensions.iter().any(|a| e.eq_ignore_ascii_case(a)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(count: usize) -> Playlist {
        let paths: Vec<_> = (0..count)
            .map(|i| PathBuf::from(format!("{i}.mp3")))
            .collect();
        let mut playlist = Playlist::default();
        playlist.add(find_audio_files(&paths));
        playlist
    }

    fn names(playlist: &Playlist) -> String {
        playlist.tracks().iter().map(Track::title).collect()
    }

    #[test]
    fn stops_at_the_end_unless_repeating() {
        let mut playlist = list(2);
        assert!(playlist.next());
        assert!(!playlist.next());
        playlist.repeat = true;
        assert!(playlist.next());
        assert_eq!(playlist.current_index(), Some(0));
        assert!(playlist.previous());
        assert_eq!(playlist.current_index(), Some(1));
    }

    #[test]
    fn shuffle_keeps_the_current_track_and_plays_every_track_once() {
        let mut playlist = list(50);
        playlist.set_current(9);
        playlist.set_shuffle(true);
        assert_eq!(playlist.current_index(), Some(9));

        let mut seen = vec![playlist.current_index().unwrap()];
        while playlist.next() {
            seen.push(playlist.current_index().unwrap());
        }
        let last = *seen.last().unwrap();
        seen.sort();
        assert_eq!(seen, (0..50).collect::<Vec<_>>());

        playlist.set_shuffle(false);
        assert_eq!(playlist.current_index(), Some(last));
    }

    #[test]
    fn an_empty_list_is_harmless() {
        let mut playlist = list(0);
        playlist.repeat = true;
        playlist.set_shuffle(true);
        assert!(!playlist.next());
        assert!(!playlist.previous());
        assert!(!playlist.move_selected(true));
        assert!(playlist.current_index().is_none());
    }

    #[test]
    fn removing_the_current_track_continues_with_the_one_after_it() {
        let mut playlist = list(5);
        playlist.set_current(2);
        playlist.select(|i, _| i == 1 || i == 2);
        playlist.remove(|t| t.selected);
        assert_eq!(names(&playlist), "034");
        assert_eq!(playlist.current_index(), None);
        assert!(playlist.next());
        assert_eq!(playlist.current_index(), Some(1)); // track "3"

        playlist.set_shuffle(true);
        playlist.remove(|t| t.title() == "3");
        assert!(playlist.next());
        assert!(playlist.next());
        assert!(!playlist.next());
    }

    #[test]
    fn moving_and_sorting_keep_the_current_track() {
        let mut playlist = list(4);
        playlist.set_current(1);
        playlist.select(|i, _| i == 1 || i == 2);
        assert!(playlist.move_selected(true));
        assert_eq!(names(&playlist), "0312");
        assert!(!playlist.move_selected(true));
        assert_eq!(playlist.current_index(), Some(2));
        playlist.sort(Sort::Title);
        assert_eq!(names(&playlist), "0123");
        assert_eq!(playlist.current_index(), Some(1));
    }

    #[test]
    fn saves_and_loads_m3u() {
        let folder = std::env::temp_dir().join(format!("llamp-test-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("list.m3u8");

        let mut playlist = Playlist::default();
        playlist.add(find_audio_files(&[
            folder.join("Canción.mp3"),
            folder.join("b.ogg"),
        ]));
        playlist.save(&file).unwrap();
        let mut loaded = Playlist::default();
        loaded.add(find_audio_files(std::slice::from_ref(&file)));
        assert_eq!(names(&loaded), "Canciónb");
        assert_eq!(loaded.tracks()[0].path, folder.join("Canción.mp3"));

        fs::write(&file, "# note\r\nsub/c.mp3\r\nhttp://radio/x\r\n").unwrap();
        loaded.clear();
        loaded.add(find_audio_files(&[file]));
        assert_eq!(loaded.tracks()[0].path, folder.join("sub/c.mp3"));
        assert_eq!(loaded.tracks()[1].title(), "http://radio/x");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn stations_keep_their_names_in_a_playlist_file() {
        let folder = std::env::temp_dir().join(format!("llamp-radio-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("list.m3u8");
        let station = Found {
            path: PathBuf::from("https://radio.example/live.m3u"),
            name: Some("One, Two".to_owned()),
        };
        let mut playlist = Playlist::default();
        playlist.add(vec![station.clone(), PathBuf::from("/a/b.mp3").into()]);
        playlist.save(&file).unwrap();
        let loaded = find_audio_files(&[file]);
        assert_eq!(loaded, [station, PathBuf::from("/a/b.mp3").into()]);
        fs::remove_dir_all(folder).unwrap();
    }
}
