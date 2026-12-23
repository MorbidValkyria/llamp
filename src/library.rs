//! The music collection: every song in a folder, sorted into a tree, and
//! what is chosen in it.
//!
//! The trick that keeps this short: the songs are sorted so that everything
//! under one branch of the tree sits next to each other. Then a branch is
//! nothing more than a name and a range, such as "songs 120 to 135".

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use lofty::{
    config::ParseOptions,
    file::{AudioFile, TaggedFile, TaggedFileExt},
    picture::PictureType,
    probe::Probe,
    tag::{Accessor, ItemKey, Tag},
};
use winit::event_loop::EventLoopProxy;

use crate::{
    dialogs::Event,
    itunes::Import,
    playlist::{Found, find_audio_files},
    radio::is_address,
    records::{AlbumKey, Records, seconds},
    skin::Picture,
    smart::{Facts, SmartList},
    stations::{self, GENRES},
    ui::format_time,
};

/// What the library knows about a file.
#[derive(Clone, Default)]
pub struct Song {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    /// The artist the whole album is filed under.
    pub album_artist: String,
    pub album: String,
    pub year: u16,
    pub disc: u32,
    pub track: u32,
    pub duration: Duration,
    /// Only filled in for radio stations.
    pub kbps: u32,
    pub genre: String,
    /// When the file came to this computer, in seconds since 1970.
    pub added: u64,
    /// All of the text in lower case, for searching.
    pub search: String,
}

impl Song {
    pub fn read(path: PathBuf) -> Self {
        let options = ParseOptions::new().read_cover_art(false);
        let file = read_file(&path, options);
        let mut song = Self::default();
        if let Some(file) = &file {
            song.duration = file.properties().duration();
        }
        if let Some(tag) = file.as_ref().and_then(best_tag) {
            let text = |value: Option<&str>| value.unwrap_or_default().trim().to_owned();
            song.title = text(tag.title().as_deref());
            song.artist = text(tag.artist().as_deref());
            song.album = text(tag.album().as_deref());
            song.album_artist = text(tag.get_string(ItemKey::AlbumArtist));
            song.genre = text(tag.genre().as_deref());
            song.year = tag.date().map_or(0, |date| date.year);
            song.disc = tag.disk().unwrap_or(0);
            song.track = tag.track().unwrap_or(0);
        }
        // Not every disk knows when a file was created.
        let file = std::fs::metadata(&path);
        let created = file.and_then(|file| file.created().or_else(|_| file.modified()));
        song.added = created.map_or(0, seconds);
        song.path = path;
        song.complete();
        song
    }

    /// What the rating of its album is filed under, if it has an album.
    pub fn album_key(&self) -> Option<AlbumKey> {
        let key = (self.album_artist.to_lowercase(), self.album.to_lowercase());
        (!key.1.is_empty()).then_some(key)
    }

    fn has_words(&self, words: &[String]) -> bool {
        words.iter().all(|word| self.search.contains(word))
    }

    /// Fills the gaps with what the file name says.
    fn complete(&mut self) {
        let name = self.path.file_stem().unwrap_or_default().to_string_lossy();
        let mut name = name.trim();
        // "03 - Title" or "03. Title"
        let digits = name.chars().take_while(char::is_ascii_digit).count();
        let rest = name[digits..].trim_start();
        if (1..=3).contains(&digits)
            && let Some(rest) = rest.strip_prefix(['-', '.', '_'])
            && !rest.trim().is_empty()
        {
            if self.track == 0 {
                self.track = name[..digits].parse().unwrap_or(0);
            }
            name = rest.trim();
        }
        if self.title.is_empty() {
            self.title = name.to_owned();
            // "Artist - Title"
            if let Some((artist, title)) = name.split_once(" - ") {
                if self.artist.is_empty() {
                    self.artist = artist.trim().to_owned();
                }
                if self.artist.eq_ignore_ascii_case(artist.trim()) {
                    self.title = title.trim().to_owned();
                }
            }
        }
        if self.album_artist.is_empty() {
            self.album_artist = self.artist.clone();
        }
        let file = self.path.file_name().unwrap_or_default().to_string_lossy();
        self.search = format!(
            "{} {} {} {} {file}",
            self.title, self.artist, self.album_artist, self.album
        )
        .to_lowercase();
    }
}

fn read_file(path: &Path, options: ParseOptions) -> Option<TaggedFile> {
    Probe::open(path).ok()?.options(options).read().ok()
}

fn best_tag(file: &TaggedFile) -> Option<&Tag> {
    file.primary_tag().or_else(|| file.first_tag())
}

/// How the tree is arranged.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Artists,
    Folders,
    /// The smart playlists.
    Smart,
    /// Stations instead of songs, by genre.
    Radio,
}

/// A branch of the tree.
pub struct Branch {
    pub name: String,
    /// How far it is from the root.
    pub depth: usize,
    /// Its songs, as positions in `Library::order`.
    songs: Range<usize>,
    /// The names on the way here. Unlike a position, this still means the
    /// same when more songs arrive.
    place: Vec<String>,
    pub has_branches: bool,
}

/// A search for songs that is still running.
struct Scan {
    stop: Arc<AtomicBool>,
    done: usize,
    total: usize,
}

#[derive(Clone, PartialEq, Debug)]
pub enum SearchState {
    Busy,
    Done,
    Failed(String),
}

pub struct Library {
    pub roots: Vec<PathBuf>,
    pub songs: Vec<Song>,
    /// Play counts, ratings and smart playlists.
    pub records: Records,
    /// Counts the scans, to recognize songs that arrive from an old one.
    scan_number: usize,
    scan: Option<Scan>,

    /// The stations that were found last.
    stations: Vec<Song>,
    /// When to look for stations again. It waits until you stop typing.
    search_at: Option<Instant>,
    /// Counts the searches, to recognize outdated answers.
    search_number: usize,
    /// How the search for stations is going.
    pub search_state: SearchState,

    pub view: View,
    pub search: String,
    /// The songs that match the search, in the order of the tree.
    order: Vec<usize>,
    pub branches: Vec<Branch>,
    expanded: HashSet<Vec<String>>,
    /// The chosen branch, by the names on the way to it.
    place: Vec<String>,

    /// The chosen rows of the list, and the last one clicked.
    pub rows: BTreeSet<usize>,
    pub cursor: usize,
}

impl Library {
    pub fn new() -> Self {
        Self {
            roots: Vec::new(),
            songs: Vec::new(),
            records: Records::new(),
            scan_number: 0,
            scan: None,
            stations: Vec::new(),
            search_at: None,
            search_number: 0,
            search_state: SearchState::Done,
            view: View::Artists,
            search: String::new(),
            order: Vec::new(),
            branches: Vec::new(),
            expanded: HashSet::from([Vec::new()]),
            place: Vec::new(),
            rows: BTreeSet::new(),
            cursor: 0,
        }
    }

    // ----- Finding music -----

    /// Forgets everything and reads these folders.
    pub fn scan(&mut self, roots: Vec<PathBuf>, events: EventLoopProxy<Event>) {
        if let Some(scan) = &self.scan {
            scan.stop.store(true, Ordering::Relaxed);
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.scan = Some(Scan {
            stop: stop.clone(),
            done: 0,
            total: 0,
        });
        self.scan_number += 1;
        self.songs.clear();
        self.roots = roots.clone();
        self.place.clear();
        self.rebuild();
        let number = self.scan_number;
        std::thread::spawn(move || read_songs(&roots, number, &stop, &events));
    }

    /// Takes in songs from the scan. Returns false if they are outdated.
    pub fn receive(&mut self, batch: Batch) -> bool {
        let Some(scan) = self
            .scan
            .as_mut()
            .filter(|_| batch.scan == self.scan_number)
        else {
            return false;
        };
        scan.done += batch.songs.len();
        scan.total = batch.total;
        if scan.done >= scan.total {
            self.scan = None;
        }
        let is_done = self.scan.is_none();
        // The rows only mean something with the old songs, so add the new
        // ones as part of `refresh`.
        self.refresh(|library| {
            library.songs.extend(batch.songs);
            if is_done {
                library.records.follow_moved(&library.songs);
            }
        });
        true
    }

    /// Adds or replaces one song, such as a new recording.
    pub fn add_song(&mut self, song: Song) {
        self.refresh(
            |library| match library.songs.iter_mut().find(|old| old.path == song.path) {
                Some(old) => *old = song,
                None => library.songs.push(song),
            },
        );
    }

    /// Makes a change that may move songs around in the list, and keeps the
    /// same ones chosen.
    fn refresh(&mut self, change: impl FnOnce(&mut Self)) {
        // The rows move, so remember the songs instead.
        let chosen: HashSet<usize> = self.chosen().collect();
        let cursor = self.song_at(self.cursor);
        change(self);
        self.rebuild();
        let shown = self.shown().to_vec();
        self.rows = (0..shown.len())
            .filter(|&row| chosen.contains(&shown[row]))
            .collect();
        self.cursor = shown
            .iter()
            .position(|&song| Some(song) == cursor)
            .unwrap_or(0);
    }

    /// How many files were read, and how many there are.
    pub fn progress(&self) -> Option<(usize, usize)> {
        self.scan.as_ref().map(|scan| (scan.done, scan.total))
    }

    // ----- Ratings and smart playlists -----

    /// Rates the chosen songs. Returns how many there were.
    pub fn rate_chosen(&mut self, stars: u8) -> usize {
        if self.view == View::Radio {
            return 0;
        }
        let chosen: Vec<usize> = self.chosen().collect();
        self.refresh(|library| {
            for &song in &chosen {
                library.records.rate(&library.songs[song], stars);
            }
        });
        chosen.len()
    }

    pub fn rate_song(&mut self, song: &Song, stars: u8) {
        self.refresh(|library| library.records.rate(song, stars));
    }

    pub fn rate_album(&mut self, album: AlbumKey, stars: u8) {
        self.refresh(|library| library.records.rate_album(album, stars));
    }

    pub fn count_play(&mut self, song: &Song) {
        self.refresh(|library| library.records.count_play(song));
    }

    /// Takes over the counts and ratings from iTunes, and says how it went.
    pub fn import(&mut self, songs: Vec<Import>) -> String {
        let count = songs.len();
        self.refresh(|library| {
            library.records.import(songs);
            library.records.follow_moved(&library.songs);
        });
        let known = self.records.count_known(&self.songs);
        format!("iTunes: read {count} songs. {known} songs here have plays or stars now.")
    }

    /// The stars of an album, and whether you gave them yourself. If not,
    /// they are the average of its songs, like in iTunes.
    pub fn album_stars(&self, album: &AlbumKey) -> (u8, bool) {
        match self.records.album_stars(album) {
            0 => {
                let songs = self.songs.iter();
                let songs = songs.filter(|song| song.album_key().as_ref() == Some(album));
                let mut average = Average::default();
                songs.for_each(|song| average.add(self.records.of(&song.path).stars));
                (average.stars(), false)
            }
            stars => (stars, true),
        }
    }

    /// The songs that fit a smart playlist, as positions in `songs`.
    pub fn pick(&self, list: &SmartList) -> Vec<usize> {
        let mut averages: HashMap<AlbumKey, Average> = HashMap::new();
        for song in &self.songs {
            if let Some(album) = song.album_key() {
                let stars = self.records.of(&song.path).stars;
                averages.entry(album).or_default().add(stars);
            }
        }
        let album_stars = |album: AlbumKey| match self.records.album_stars(&album) {
            0 => averages.get(&album).map_or(0, Average::stars),
            stars => stars,
        };
        let songs = self.songs.iter().map(|song| Facts {
            song,
            record: self.records.of(&song.path),
            album_stars: song.album_key().map_or(0, album_stars),
        });
        list.pick(&songs.collect::<Vec<_>>())
    }

    /// The smart playlist that is chosen in the tree, by its position.
    pub fn chosen_list(&self) -> Option<usize> {
        let is_smart = self.view == View::Smart;
        self.place.first().filter(|_| is_smart)?.parse().ok()
    }

    /// Replaces a smart playlist, or adds a new one at the end.
    pub fn save_list(&mut self, at: Option<usize>, list: SmartList) {
        let lists = &mut self.records.lists;
        let at = at.filter(|&at| at < lists.len()).unwrap_or(lists.len());
        lists.splice(at..(at + 1).min(lists.len()), [list]);
        self.records.lists_changed();
        self.place = vec![at.to_string()];
        self.rebuild();
    }

    pub fn delete_list(&mut self, at: usize) {
        if at < self.records.lists.len() {
            self.records.lists.remove(at);
            self.records.lists_changed();
            self.place.clear();
            self.rebuild();
        }
    }

    /// The smart playlists, and the songs of the chosen one.
    fn rebuild_smart(&mut self) {
        let lists = &self.records.lists;
        let chosen = self.chosen_list().filter(|&list| list < lists.len());
        let chosen = chosen.unwrap_or(0);
        self.place = vec![chosen.to_string()];
        let words = self.search_words();
        let mut songs = lists.get(chosen).map_or(Vec::new(), |list| self.pick(list));
        songs.retain(|&song| self.songs[song].has_words(&words));
        self.branches = (lists.iter().enumerate())
            .map(|(i, list)| Branch {
                name: list.name.clone(),
                depth: 0,
                songs: 0..songs.len(),
                place: vec![i.to_string()],
                has_branches: false,
            })
            .collect();
        self.order = songs;
        self.unselect();
    }

    fn search_words(&self) -> Vec<String> {
        let words = self.search.split_whitespace();
        words.map(str::to_lowercase).collect()
    }

    // ----- Radio -----

    /// What the list shows: songs, or stations.
    pub fn items(&self) -> &[Song] {
        match self.view {
            View::Radio => &self.stations,
            _ => &self.songs,
        }
    }

    /// Asks for other stations soon.
    fn want_stations(&mut self, wait: Duration) {
        self.search_number += 1;
        self.stations.clear();
        let address = self.search.trim();
        if is_address(Path::new(address)) {
            // No need to search for this one.
            self.stations.push(Song {
                path: PathBuf::from(address),
                title: address.to_owned(),
                artist: "Press Enter to play".to_owned(),
                ..Song::default()
            });
            self.search_state = SearchState::Done;
            self.search_at = None;
        } else {
            self.search_state = SearchState::Busy;
            self.search_at = Some(Instant::now() + wait);
        }
    }

    pub fn is_waiting_to_search(&self) -> bool {
        self.search_at.is_some()
    }

    /// Starts the search for stations when it is time. Call this regularly.
    pub fn update(&mut self, events: &EventLoopProxy<Event>) {
        if self.search_at.is_none_or(|at| Instant::now() < at) {
            return;
        }
        self.search_at = None;
        let number = self.search_number;
        let genre = self.place.last().cloned().unwrap_or_default();
        let name = self.search.trim().to_owned();
        let events = events.clone();
        std::thread::spawn(move || {
            let found = stations::find(&genre, &name);
            let _ = events.send_event(Event::Stations(number, found));
        });
    }

    pub fn receive_stations(&mut self, number: usize, found: Result<Vec<Song>, String>) {
        if number != self.search_number || self.view != View::Radio {
            return;
        }
        self.search_state = match found {
            Ok(stations) => {
                self.stations = stations;
                SearchState::Done
            }
            Err(error) => SearchState::Failed(error),
        };
        self.rebuild();
    }

    /// The stations as they came, below a fixed list of genres.
    fn rebuild_radio(&mut self) {
        self.order = (0..self.stations.len()).collect();
        let everything = [("Popular", Vec::new())];
        let genres = GENRES.map(|genre| (genre, vec![genre.to_owned()]));
        self.branches = everything
            .into_iter()
            .chain(genres)
            .map(|(name, place)| Branch {
                name: name.to_owned(),
                depth: 0,
                songs: 0..self.stations.len(),
                place,
                has_branches: false,
            })
            .collect();
        self.unselect();
    }

    // ----- The tree -----

    /// The names from the root of the tree to a song. Each comes with a key
    /// to sort by.
    fn place_of(&self, song: &Song) -> Vec<(String, String)> {
        let or = |text: &str, other: &str| {
            let text = if text.is_empty() { other } else { text };
            text.to_owned()
        };
        match self.view {
            View::Radio | View::Smart => Vec::new(),
            View::Artists => {
                let artist = or(&song.album_artist, "Unknown artist");
                let album = or(&song.album, "No album");
                // Songs without a name to file them under go last.
                let last = |missing: bool| if missing { "1" } else { "0" };
                let artist_key = last(song.album_artist.is_empty()).to_owned();
                let album_key = format!("{}{:04}", last(song.album.is_empty()), song.year);
                let album = match song.year {
                    _ if song.album.is_empty() => album,
                    0 => album,
                    year => format!("{album} ({year})"),
                };
                vec![
                    (artist_key + &artist.to_lowercase(), artist),
                    (album_key + &album.to_lowercase(), album),
                ]
            }
            View::Folders => {
                let folder = song.path.parent().unwrap_or(Path::new(""));
                let root = self.roots.iter().find(|root| folder.starts_with(root));
                let below = root.and_then(|root| folder.strip_prefix(root).ok());
                let mut names: Vec<String> = below
                    .unwrap_or(folder)
                    .iter()
                    .map(|name| name.to_string_lossy().into_owned())
                    .collect();
                if self.roots.len() > 1
                    && let Some(name) = root.and_then(|root| root.file_name())
                {
                    names.insert(0, name.to_string_lossy().into_owned());
                }
                names
                    .into_iter()
                    .map(|name| (name.to_lowercase(), name))
                    .collect()
            }
        }
    }

    /// Sorts the songs and grows the tree again.
    fn rebuild(&mut self) {
        match self.view {
            View::Radio => return self.rebuild_radio(),
            View::Smart => return self.rebuild_smart(),
            View::Artists | View::Folders => {}
        }
        let words = self.search_words();
        let mut found: Vec<(Vec<(String, String)>, usize)> = (0..self.songs.len())
            .filter(|&i| self.songs[i].has_words(&words))
            .map(|i| (self.place_of(&self.songs[i]), i))
            .collect();
        found.sort_by(|(place_a, a), (place_b, b)| {
            let number = |i: &usize| {
                let song = &self.songs[*i];
                (song.disc, song.track)
            };
            let path = |i: &usize| &self.songs[*i].path;
            place_a.cmp(place_b).then_with(|| match self.view {
                View::Artists => number(a).cmp(&number(b)).then_with(|| path(a).cmp(path(b))),
                _ => path(a).cmp(path(b)),
            })
        });

        let mut branches = vec![Branch {
            name: "All music".to_owned(),
            depth: 0,
            songs: 0..found.len(),
            place: Vec::new(),
            has_branches: false,
        }];
        // The branches that the last song was on, one per level.
        let mut open = vec![0];
        for (at, (place, _)) in found.iter().enumerate() {
            let same = place
                .iter()
                .zip(&branches[*open.last().expect("the root is never closed")].place)
                .take_while(|((_, name), last)| name == *last)
                .count();
            for closed in open.drain(same + 1..) {
                branches[closed].songs.end = at;
            }
            for depth in same..place.len() {
                branches[open[depth]].has_branches = true;
                open.push(branches.len());
                branches.push(Branch {
                    name: place[depth].1.clone(),
                    depth: depth + 1,
                    songs: at..found.len(),
                    place: place[..=depth].iter().map(|(_, n)| n.clone()).collect(),
                    has_branches: false,
                });
            }
        }
        self.branches = branches;
        self.order = found.into_iter().map(|(_, song)| song).collect();
        if !self.branches.iter().any(|b| b.place == self.place) {
            self.place.clear(); // the search left nothing of it
        }
        self.unselect();
    }

    /// The branches that aren't hidden inside a closed one.
    pub fn visible_branches(&self) -> Vec<usize> {
        let mut visible = Vec::new();
        let mut closed_at = usize::MAX;
        for (i, branch) in self.branches.iter().enumerate() {
            if branch.depth > closed_at {
                continue;
            }
            visible.push(i);
            closed_at = if self.is_expanded(i) {
                usize::MAX
            } else {
                branch.depth
            };
        }
        visible
    }

    pub fn is_expanded(&self, branch: usize) -> bool {
        self.expanded.contains(&self.branches[branch].place)
    }

    pub fn is_chosen(&self, branch: usize) -> bool {
        self.branches[branch].place == self.place
    }

    pub fn toggle_branch(&mut self, branch: usize) {
        let place = self.branches[branch].place.clone();
        if !self.expanded.remove(&place) {
            self.expanded.insert(place);
        }
    }

    pub fn choose_branch(&mut self, branch: usize) {
        self.place = self.branches[branch].place.clone();
        self.unselect();
        match self.view {
            View::Radio => self.want_stations(Duration::ZERO),
            View::Smart => {}
            _ => return,
        }
        self.rebuild();
    }

    pub fn set_view(&mut self, view: View) {
        if view == self.view {
            return;
        }
        // What you typed was meant for the other kind of list.
        if view == View::Radio || self.view == View::Radio {
            self.search.clear();
        }
        self.view = view;
        self.place.clear();
        if view == View::Radio {
            self.want_stations(Duration::ZERO);
        }
        self.rebuild();
    }

    pub fn set_search(&mut self, search: String) {
        self.search = search;
        // Search everything, not just the chosen branch or genre. Only a
        // smart playlist is searched on its own.
        if self.view != View::Smart {
            self.place.clear();
        }
        if self.view == View::Radio {
            self.want_stations(Duration::from_millis(500));
        }
        self.rebuild();
    }

    // ----- The list -----

    /// The songs of the chosen branch.
    pub fn shown(&self) -> &[usize] {
        let branch = self.branches.iter().find(|b| b.place == self.place);
        branch.map_or(&[], |branch| &self.order[branch.songs.clone()])
    }

    fn song_at(&self, row: usize) -> Option<usize> {
        self.shown().get(row).copied()
    }

    pub fn chosen(&self) -> impl Iterator<Item = usize> {
        self.rows.iter().filter_map(|&row| self.song_at(row))
    }

    pub fn current_song(&self) -> Option<&Song> {
        Some(&self.items()[self.song_at(self.cursor)?])
    }

    fn unselect(&mut self) {
        self.rows.clear();
        self.cursor = 0;
    }

    /// Chooses a row. `extend` (Shift) takes everything since the last one,
    /// `add` (Ctrl) keeps the others.
    pub fn choose_row(&mut self, row: usize, extend: bool, add: bool) {
        if row >= self.shown().len() {
            return;
        }
        if extend {
            // The end that stays is the one away from the cursor.
            let first = self.rows.first().copied().unwrap_or(self.cursor);
            let last = self.rows.last().copied().unwrap_or(self.cursor);
            let fixed = if self.cursor == first { last } else { first };
            self.rows = (fixed.min(row)..=fixed.max(row)).collect();
        } else if add {
            if !self.rows.remove(&row) {
                self.rows.insert(row);
            }
        } else {
            self.rows = BTreeSet::from([row]);
        }
        self.cursor = row;
    }

    pub fn choose_all(&mut self) {
        self.rows = (0..self.shown().len()).collect();
    }

    fn found(&self, song: usize) -> Found {
        let song = &self.items()[song];
        let is_named = self.view == View::Radio && !is_address(Path::new(&song.title));
        Found {
            path: song.path.clone(),
            name: is_named.then(|| song.title.clone()),
        }
    }

    /// The files to play: the chosen songs or, with less than two of those,
    /// everything shown. Also which one goes first.
    pub fn to_play(&self) -> (Vec<Found>, usize) {
        let path = |song: usize| self.found(song);
        if self.rows.len() > 1 {
            (self.chosen().map(path).collect(), 0)
        } else {
            let all = self.shown().iter().map(|&song| path(song)).collect();
            (all, self.rows.first().copied().unwrap_or(0))
        }
    }

    /// The files to add to the playlist: the chosen songs or, without any,
    /// everything shown.
    pub fn to_add(&self) -> Vec<Found> {
        let path = |song: usize| self.found(song);
        if self.rows.is_empty() {
            self.shown().iter().map(|&song| path(song)).collect()
        } else {
            self.chosen().map(path).collect()
        }
    }
}

/// The average rating of an album, without the songs that have none.
#[derive(Default)]
struct Average {
    sum: u32,
    count: u32,
}

impl Average {
    fn add(&mut self, stars: u8) {
        self.sum += u32::from(stars);
        self.count += u32::from(stars > 0);
    }

    fn stars(&self) -> u8 {
        match self.count {
            0 => 0,
            count => ((self.sum + count / 2) / count) as u8,
        }
    }
}

/// Songs that were just read.
pub struct Batch {
    scan: usize,
    songs: Vec<Song>,
    total: usize,
}

/// Reads all tags, on a few threads at once.
fn read_songs(roots: &[PathBuf], scan: usize, stop: &AtomicBool, events: &EventLoopProxy<Event>) {
    const BATCH_TIME: Duration = Duration::from_millis(400);
    let files = find_audio_files(roots).into_iter().map(|file| file.path);
    // A playlist in the folder may name stations.
    let files: Vec<PathBuf> = files.filter(|path| !is_address(path)).collect();
    let total = files.len();
    let send = |songs| {
        let batch = Batch { scan, songs, total };
        // This only fails when the program is already closing.
        let _ = events.send_event(Event::Songs(batch));
    };
    send(Vec::new());
    let next = AtomicUsize::new(0);
    let ready = Mutex::new((Vec::new(), Instant::now()));
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
    // Threads in a scope may borrow, because the scope waits for them.
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed)
                    && let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    let song = Song::read(path.clone());
                    let mut ready = ready.lock().expect("no thread crashed");
                    ready.0.push(song);
                    if ready.1.elapsed() > BATCH_TIME {
                        send(std::mem::take(&mut ready.0));
                        ready.1 = Instant::now();
                    }
                }
            });
        }
    });
    let rest = ready.into_inner().expect("no thread crashed").0;
    if !rest.is_empty() {
        send(rest);
    }
}

/// Everything worth showing about one file.
pub struct Details {
    pub path: PathBuf,
    /// `None` for a radio station.
    pub song: Option<Song>,
    /// Names and values, such as "Genre" and "Metal".
    pub facts: Vec<(&'static str, String)>,
    pub art: Option<Picture>,
}

impl Details {
    pub fn of_station(station: &Song) -> Self {
        let mut facts = vec![
            ("Station", station.title.clone()),
            ("Genre", station.artist.clone()),
            ("Country", station.album.clone()),
        ];
        if station.kbps > 0 {
            facts.push(("Bit rate", format!("{} kbps", station.kbps)));
        }
        facts.push(("Address", station.path.display().to_string()));
        facts.retain(|(_, value)| !value.is_empty());
        Self {
            path: station.path.clone(),
            song: None,
            facts,
            art: None,
        }
    }

    pub fn read(path: PathBuf) -> Self {
        let song = Song::read(path.clone());
        let whole_song = song.clone();
        let file = read_file(&path, ParseOptions::new());
        let tag = file.as_ref().and_then(best_tag);
        let mut facts = Vec::new();
        let mut fact = |name, value: Option<String>| {
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                facts.push((name, value));
            }
        };
        let number = |n: u32| (n > 0).then(|| n.to_string());
        fact("Title", Some(song.title));
        fact("Artist", Some(song.artist.clone()));
        fact("Album", Some(song.album));
        if song.album_artist != song.artist {
            fact("Filed under", Some(song.album_artist));
        }
        fact("Year", number(song.year.into()));
        fact("Track", number(song.track));
        fact("Disc", number(song.disc));
        fact("Genre", Some(song.genre));
        let composer = tag.and_then(|t| t.get_string(ItemKey::Composer));
        fact("Composer", composer.map(str::to_owned));
        if !song.duration.is_zero() {
            fact("Length", Some(format_time(song.duration)));
        }
        let extension = path.extension().map(|e| e.to_string_lossy().to_uppercase());
        fact("Format", extension);
        if let Some(properties) = file.as_ref().map(|file| file.properties()) {
            let bitrate = properties.audio_bitrate().filter(|&rate| rate > 0);
            fact("Bit rate", bitrate.map(|rate| format!("{rate} kbps")));
            let rate = properties.sample_rate();
            fact(
                "Sample rate",
                rate.map(|rate| format!("{} kHz", f64::from(rate) / 1000.0)),
            );
            let bits = properties.bit_depth();
            fact("Bits", bits.map(|bits| bits.to_string()));
            fact(
                "Channels",
                properties.channels().map(|channels| match channels {
                    1 => "Mono".to_owned(),
                    2 => "Stereo".to_owned(),
                    more => more.to_string(),
                }),
            );
        }
        let bytes = std::fs::metadata(&path).map_or(0, |data| data.len());
        fact("Size", Some(format!("{:.1} MB", bytes as f64 / 1e6)));
        let name = |path: Option<&std::ffi::OsStr>| Some(path?.to_string_lossy().into_owned());
        fact("File", name(path.file_name()));
        fact("Folder", name(path.parent().map(Path::as_os_str)));

        let art = tag
            .and_then(|tag| {
                let pictures = tag.pictures();
                let front = |p: &&lofty::picture::Picture| p.pic_type() == PictureType::CoverFront;
                let picture = pictures.iter().find(front).or(pictures.first())?;
                Picture::from_image_file(picture.data())
            })
            .or_else(|| art_in_folder(path.parent()?));
        Self {
            path,
            song: Some(whole_song),
            facts,
            art,
        }
    }
}

/// Looks for a picture like `cover.jpg` next to the music.
fn art_in_folder(folder: &Path) -> Option<Picture> {
    const NAMES: [&str; 5] = ["cover", "folder", "front", "album", "albumart"];
    let files = std::fs::read_dir(folder).ok()?.flatten();
    let mut found: Vec<(usize, PathBuf)> = files
        .filter_map(|file| {
            let path = file.path();
            let extension = path.extension()?.to_str()?.to_lowercase();
            let name = path.file_stem()?.to_str()?.to_lowercase();
            let rank = NAMES.iter().position(|&n| n == name)?;
            matches!(extension.as_str(), "jpg" | "jpeg" | "png").then_some((rank, path))
        })
        .collect();
    found.sort();
    found
        .iter()
        .find_map(|(_, path)| Picture::from_image_file(&std::fs::read(path).ok()?))
}

pub fn home() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?))
}

/// The folder where the desktop keeps music, usually `~/Music`.
pub fn music_folder() -> Option<PathBuf> {
    let home = home()?;
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map_or_else(|| home.join(".config"), PathBuf::from)
        .join("user-dirs.dirs");
    // It has lines like XDG_MUSIC_DIR="$HOME/Music".
    let named = std::fs::read_to_string(config).ok().and_then(|text| {
        let line = text
            .lines()
            .find_map(|line| line.trim().strip_prefix("XDG_MUSIC_DIR="))?;
        let folder = line.trim_matches('"');
        Some(match folder.strip_prefix("$HOME/") {
            Some(rest) => home.join(rest),
            None => PathBuf::from(folder),
        })
    });
    [named, Some(home.join("Music"))]
        .into_iter()
        .flatten()
        .find(|folder| folder.is_dir() && *folder != home)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(path: &str, artist: &str, album: &str, track: u32) -> Song {
        let mut song = Song {
            path: PathBuf::from(path),
            artist: artist.to_owned(),
            album: album.to_owned(),
            track,
            ..Song::default()
        };
        song.complete();
        song
    }

    fn library() -> Library {
        let mut library = Library::new();
        library.roots = vec![PathBuf::from("/m")];
        library.songs = vec![
            song("/m/b/2.mp3", "beta", "Two", 2),
            song("/m/a/x/1.mp3", "Alpha", "One", 1),
            song("/m/b/1.mp3", "beta", "Two", 1),
            song("/m/loose.mp3", "", "", 0),
            song("/m/b/3.mp3", "beta", "First", 1),
        ];
        library.rebuild();
        library
    }

    fn names(library: &Library) -> Vec<(usize, &str, usize)> {
        let branches = library.branches.iter();
        branches
            .map(|b| (b.depth, b.name.as_str(), b.songs.len()))
            .collect()
    }

    #[test]
    fn sorts_songs_into_a_tree_of_artists() {
        let library = library();
        assert_eq!(
            names(&library),
            [
                (0, "All music", 5),
                (1, "Alpha", 1),
                (2, "One", 1),
                (1, "beta", 3),
                (2, "First", 1),
                (2, "Two", 2),
                (1, "Unknown artist", 1),
                (2, "No album", 1),
            ]
        );
        assert_eq!(library.shown(), [1, 4, 2, 0, 3]);
        assert_eq!(library.visible_branches(), [0, 1, 3, 6]);
    }

    #[test]
    fn sorts_songs_into_folders() {
        let mut library = library();
        library.set_view(View::Folders);
        assert_eq!(
            names(&library),
            [(0, "All music", 5), (1, "a", 1), (2, "x", 1), (1, "b", 3)]
        );
        library.choose_branch(3);
        assert_eq!(library.shown(), [2, 0, 4]);
    }

    #[test]
    fn searches_for_every_word() {
        let mut library = library();
        library.set_search("TWO bet".to_owned());
        assert_eq!(library.shown(), [2, 0]);
        library.set_search("nothing like it".to_owned());
        assert!(library.shown().is_empty());
        assert_eq!(library.to_play(), (vec![], 0));
    }

    #[test]
    fn plays_from_the_chosen_row() {
        let mut library = library();
        library.choose_row(2, false, false);
        let (files, first) = library.to_play();
        assert_eq!((files.len(), first), (5, 2));
        library.choose_row(4, true, false);
        assert_eq!(library.rows, BTreeSet::from([2, 3, 4]));
        library.choose_row(1, true, false);
        assert_eq!(library.rows, BTreeSet::from([1, 2]));
        assert_eq!(library.to_play().0.len(), 2);
    }

    #[test]
    fn file_names_fill_in_missing_tags() {
        let named = |name: &str| {
            let song = song(&format!("/{name}.mp3"), "", "", 0);
            (song.artist, song.title, song.track)
        };
        let expect =
            |artist: &str, title: &str, track| (artist.to_owned(), title.to_owned(), track);
        assert_eq!(
            named("Judas Priest - Painkiller"),
            expect("Judas Priest", "Painkiller", 0)
        );
        assert_eq!(named("03 - Song"), expect("", "Song", 3));
        assert_eq!(named("04. A - B"), expect("A", "B", 4));
        assert_eq!(named("99 Problems"), expect("", "99 Problems", 0));
        assert_eq!(named("1979"), expect("", "1979", 0));
    }

    #[test]
    fn a_typed_address_becomes_a_station() {
        let mut library = library();
        library.set_view(View::Radio);
        assert!(library.is_waiting_to_search());
        assert!(library.shown().is_empty());
        library.set_search("https://radio.example/live".to_owned());
        assert!(!library.is_waiting_to_search());
        let (found, _) = library.to_play();
        assert_eq!(found[0].path, PathBuf::from("https://radio.example/live"));
        library.set_view(View::Artists);
        assert_eq!(library.shown().len(), 5);
    }
}
