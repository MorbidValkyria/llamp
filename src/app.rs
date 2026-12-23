//! The player as a whole: what it is doing, how it reacts to the mouse and
//! keyboard, and what the window should look like right now.
//!
//! This file doesn't open the window itself, `main.rs` does. When something
//! here needs the window to act, it leaves a note in `requests`.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use winit::{
    event_loop::EventLoopProxy,
    keyboard::{Key, ModifiersState, NamedKey},
};

use crate::{
    analyzer::Analyzer,
    dialogs::{self, Dialog, Event},
    equalizer::{BAND_NAMES, PRESETS},
    equalizer_panel,
    frame::{Frame, Label, Popup},
    library::{self, Details, Library, Song},
    library_window::{LibraryWindow, Order},
    media::{Command, Media, Now},
    menu::Menu,
    player::{Player, State, TrackInfo},
    playlist::{Found, Playlist, Sort, Track, TrackId, find_audio_files, has_extension},
    playlist_panel::{self, Shape},
    radio::is_address,
    records::Records,
    session::{self, Session},
    skin::{Picture, Skin},
    sway,
    ui::{self, Control, format_time},
    visualizer::{self, Mode, Small},
};

/// How often the clock and the title are checked for changes.
pub const TICK: Duration = Duration::from_millis(100);
/// How long the title waits before it scrolls by one letter.
const SCROLL_STEP: Duration = Duration::from_millis(220);
/// How long a message covers the title.
const MESSAGE_TIME: Duration = Duration::from_millis(2500);
/// Two clicks closer together than this are a double click.
pub const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// How long the mouse rests on a button before it explains itself.
const HINT_TIME: Duration = Duration::from_millis(700);
/// How often everything is written down, in case the power goes out.
const SAVE_TIME: Duration = Duration::from_secs(10);

/// Things that only the owner of the window can do.
#[derive(Debug, PartialEq)]
pub enum Request {
    Resize,
    Drag,
    Minimize,
    Close,
}

/// Which way to look for another track when one won't play.
#[derive(Clone, Copy)]
enum Skip {
    Forward,
    Back,
}

/// The three windows of Winamp. Here they are panels, stacked in one real
/// window, because a Wayland program can't place its own windows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Main,
    Equalizer,
    Playlist,
}

/// What the items of our menus do.
#[derive(Clone, Copy)]
enum Action {
    Open(Dialog),
    RemoveSelected,
    KeepSelected,
    RemoveAll,
    SelectAll,
    SelectNone,
    InvertSelection,
    Sort(Sort),
    Preset(usize),
    Library,
    Radio,
    Record,
    Shortcuts,
    BuiltInSkin,
    Size,
}

/// How much of a song you heard so far. Half of it, or 4 minutes, counts as
/// a play. Skipping ahead doesn't add to it.
struct Heard {
    path: PathBuf,
    time: Duration,
    checked: Instant,
    counted: bool,
}

/// A drag of the selected tracks.
struct RowDrag {
    row: usize,
    moved: bool,
}

/// The library window and everything it shows.
pub struct LibraryState {
    pub open: bool,
    /// Set when the window must be drawn again.
    pub changed: bool,
    pub library: Library,
    pub window: LibraryWindow,
    pub details: Option<Box<Details>>,
    /// The song that the details are, or will soon be, about.
    subject: Option<PathBuf>,
    /// The song that was playing at the last check.
    playing: Option<PathBuf>,
    folders: Vec<PathBuf>,
    /// The one picked in the window, which is remembered.
    chosen_folder: Option<PathBuf>,
    was_read: bool,
}

impl LibraryState {
    fn new() -> Self {
        Self {
            open: false,
            changed: false,
            library: Library::new(),
            window: LibraryWindow::new(),
            details: None,
            subject: None,
            playing: None,
            folders: Vec::new(),
            chosen_folder: None,
            was_read: false,
        }
    }
}

pub struct App {
    events: EventLoopProxy<Event>,
    pub requests: Vec<Request>,
    dialog_open: bool,

    player: Player,
    playlist: Playlist,
    pub skin: Skin,
    /// Where the skin came from. `None` is the built-in one.
    skin_file: Option<PathBuf>,
    media: Media,
    pub analyzer: Analyzer,

    pub scale: u32,
    main_shaded: bool,
    equalizer_open: bool,
    equalizer_shaded: bool,
    playlist_open: bool,
    /// The window with the big visualizers, which `main.rs` opens for us.
    pub visualizer_open: bool,
    pub mode: Mode,
    pub library: LibraryState,
    small: Small,
    shape: Shape,
    menu: Option<Menu<Action>>,

    pub focused: bool,
    pub modifiers: ModifiersState,
    /// The mouse, in skin pixels from the top left corner of the window.
    mouse: (f64, f64),
    /// The control the mouse button went down on.
    held: Option<Control>,
    /// Where an empty spot is being held, until the window starts to move.
    grabbed_at: Option<(f64, f64)>,
    /// When and where a title bar was last clicked, to notice double clicks.
    last_title_click: Option<(Panel, Instant)>,
    last_row_click: Option<(usize, Instant)>,
    row_drag: Option<RowDrag>,
    /// Where a Shift+click selection starts.
    anchor: usize,
    /// How far below the mouse the bottom edge is while resizing.
    resize_offset: f64,
    /// Where the position knob is being dragged to.
    seeking: Option<f32>,

    /// Covers the title for a moment, for example "VOLUME: 50%".
    message: Option<(String, Instant)>,
    title: String,
    title_since: Instant,
    show_remaining: bool,
    started: Instant,
    /// When to hide the window, after showing how to bring it back.
    hide_at: Option<Instant>,
    hide_explained: bool,
    /// The control under the mouse, and since when.
    hover: Option<(Control, Instant)>,
    /// The window with all keyboard shortcuts.
    pub shortcuts_open: bool,
    /// Where to go on in a track that was playing when we closed.
    resume: Option<(TrackId, Duration)>,
    heard: Option<Heard>,
    /// What was saved last: the session, the playlist and when.
    saved: (Session, String, Instant),
}

impl App {
    pub fn new(events: EventLoopProxy<Event>, skin: Skin) -> Self {
        let player = Player::new();
        let media = Media::new(events.clone());
        let mut library = LibraryState::new();
        library.library.records = Records::load();
        Self {
            events,
            requests: Vec::new(),
            dialog_open: false,
            analyzer: Analyzer::new(player.samples.clone()),
            player,
            playlist: Playlist::default(),
            skin,
            skin_file: None,
            media,
            scale: 2,
            main_shaded: false,
            equalizer_open: true,
            equalizer_shaded: false,
            playlist_open: true,
            visualizer_open: false,
            mode: Mode::All,
            library,
            small: Small::Bars,
            shape: Shape {
                steps: 2,
                shaded: false,
                scroll: 0,
            },
            menu: None,
            focused: true,
            modifiers: ModifiersState::empty(),
            mouse: (-1.0, -1.0),
            held: None,
            grabbed_at: None,
            last_title_click: None,
            last_row_click: None,
            row_drag: None,
            anchor: 0,
            resize_offset: 0.0,
            seeking: None,
            message: None,
            title: String::new(),
            title_since: Instant::now(),
            show_remaining: false,
            started: Instant::now(),
            hide_at: None,
            hide_explained: false,
            hover: None,
            shortcuts_open: false,
            resume: None,
            heard: None,
            saved: (Session::default(), String::new(), Instant::now()),
        }
    }

    // ----- Layout -----

    /// The open panels from top to bottom, with their top edge and height.
    fn panels(&self) -> Vec<(Panel, i32, i32)> {
        let main = if self.main_shaded {
            ui::SHADE_HEIGHT
        } else {
            ui::HEIGHT
        };
        let mut panels = vec![(Panel::Main, main)];
        if self.equalizer_open {
            let height = equalizer_panel::height(self.equalizer_shaded);
            panels.push((Panel::Equalizer, height));
        }
        if self.playlist_open {
            panels.push((Panel::Playlist, self.shape.height()));
        }
        let mut top = 0;
        panels
            .into_iter()
            .map(|(panel, height)| {
                let placed = (panel, top, height);
                top += height;
                placed
            })
            .collect()
    }

    /// The height of the whole window, in skin pixels.
    pub fn height(&self) -> i32 {
        self.panels().iter().map(|(_, _, height)| height).sum()
    }

    fn top_of(&self, wanted: Panel) -> i32 {
        self.panels()
            .iter()
            .find(|(panel, _, _)| *panel == wanted)
            .map_or(0, |(_, top, _)| *top)
    }

    /// Makes the window smaller until it fits on the screen.
    pub fn fit_screen(&mut self, screen_height: f64) {
        let too_tall = |app: &Self| f64::from(app.height() * app.scale as i32) > screen_height;
        while too_tall(self) && self.shape.steps > 0 {
            self.shape.steps -= 1;
        }
        while too_tall(self) && self.scale > 1 {
            self.scale -= 1;
        }
    }

    fn resized(&mut self) {
        self.menu = None;
        self.shape
            .scroll_to(self.shape.scroll as i64, self.playlist.len());
        self.requests.push(Request::Resize);
    }

    // ----- Remembering -----

    fn session(&self) -> Session {
        let mut session = Session::default();
        if let Some(file) = &self.skin_file {
            session.set("skin", file.display());
        }
        session.set("scale", self.scale);
        session.set("main_rolled_up", self.main_shaded);
        session.set("equalizer_open", self.equalizer_open);
        session.set("equalizer_rolled_up", self.equalizer_shaded);
        session.set("playlist_open", self.playlist_open);
        session.set("playlist_rolled_up", self.shape.shaded);
        session.set("playlist_size", self.shape.steps);
        session.set("small_visualizer", self.small.number());
        session.set("visualizer", self.mode.number());
        session.set("visualizer_open", self.visualizer_open);
        session.set("library_open", self.library.open);
        if let Some(folder) = &self.library.chosen_folder {
            session.set("library_folder", folder.display());
        }
        session.set("show_time_left", self.show_remaining);
        session.set("hide_explained", self.hide_explained);
        session.set("volume", self.player.volume());
        session.set("balance", self.player.balance());
        session.set("shuffle", self.playlist.shuffle());
        session.set("repeat", self.playlist.repeat);
        let equalizer = &self.player.equalizer;
        session.set("equalizer_on", equalizer.is_on());
        session.set("preamp", equalizer.preamp());
        for (band, gain) in equalizer.gains().iter().enumerate() {
            session.set(&format!("band_{band}"), gain);
        }
        if let Some(index) = self.playlist.current_index() {
            session.set("track", index);
            let position = match self.resume {
                Some((id, position)) if id == self.playlist.tracks()[index].id => position,
                _ if self.player.state() == State::Stopped => Duration::ZERO,
                _ if self.player.is_radio() => Duration::ZERO,
                _ => self.player.elapsed(),
            };
            session.set("position", position.as_secs());
        }
        session
    }

    /// Writes down what changed since the last time.
    pub fn save(&mut self) {
        let session = self.session();
        let list = self.playlist.to_m3u();
        let write = |name: &str, text: &str| {
            let Some(file) = session::file(name) else {
                return;
            };
            if let Err(error) = session::write(&file, text) {
                eprintln!("Can't save {}: {error}", file.display());
            }
        };
        if list != self.saved.1 {
            write("playlist.m3u8", &list);
        }
        if session != self.saved.0 {
            write("session.txt", &session.to_text());
        }
        self.saved = (session, list, Instant::now());
        self.library.library.records.save();
    }

    /// Call this once, at the very end.
    pub fn close(&mut self) {
        self.save();
        // This also finishes a recording.
        self.player.cancel();
    }

    /// Puts everything back, except the playlist.
    pub fn restore_settings(&mut self, session: &Session) {
        if let Some(file) = session.get::<PathBuf>("skin") {
            self.load_skin(&file);
        }
        let whole = |name, highest: f32| session.number(name, 0.0, highest).map(|n| n as usize);
        let set = |target: &mut bool, name| *target = session.get(name).unwrap_or(*target);
        if let Some(scale @ 1..) = whole("scale", 3.0) {
            self.scale = scale as u32;
        }
        set(&mut self.main_shaded, "main_rolled_up");
        set(&mut self.equalizer_open, "equalizer_open");
        set(&mut self.equalizer_shaded, "equalizer_rolled_up");
        set(&mut self.playlist_open, "playlist_open");
        set(&mut self.shape.shaded, "playlist_rolled_up");
        if let Some(steps) = whole("playlist_size", 60.0) {
            self.shape.steps = steps as i32;
        }
        self.small = Small::from_number(whole("small_visualizer", 9.0).unwrap_or(0));
        self.mode = Mode::from_number(whole("visualizer", 9.0).unwrap_or(0));
        set(&mut self.visualizer_open, "visualizer_open");
        self.library.chosen_folder = session.get("library_folder");
        if session.get("library_open") == Some(true) {
            self.toggle_library();
        }
        set(&mut self.show_remaining, "show_time_left");
        set(&mut self.hide_explained, "hide_explained");
        if let Some(volume) = session.number("volume", 0.0, 1.0) {
            self.player.set_volume(volume);
        }
        if let Some(balance) = session.number("balance", -1.0, 1.0) {
            self.player.set_balance(balance);
        }
        set(&mut self.playlist.repeat, "repeat");
        let equalizer = &self.player.equalizer;
        for band in 0..BAND_NAMES.len() {
            if let Some(gain) = session.number(&format!("band_{band}"), -12.0, 12.0) {
                equalizer.set_gain(band, gain);
            }
        }
        if let Some(gain) = session.number("preamp", -12.0, 12.0) {
            equalizer.set_preamp(gain);
        }
        if let Some(on) = session.get("equalizer_on") {
            equalizer.set_on(on);
        }
        self.playlist
            .set_shuffle(session.get("shuffle").unwrap_or(false));
    }

    /// Puts the playlist back, ready to go on where it was.
    pub fn restore_playlist(&mut self, session: &Session) {
        let Some(file) = session::file("playlist.m3u8").filter(|file| file.exists()) else {
            return;
        };
        let found = find_audio_files(&[file]);
        if found.is_empty() {
            return;
        }
        self.add_found(found);
        self.playlist.set_current(session.get("track").unwrap_or(0));
        self.playlist.set_shuffle(self.playlist.shuffle());
        if let Some(index) = self.playlist.current_index() {
            self.shape.reveal(index, self.playlist.len());
            let position = Duration::from_secs(session.get("position").unwrap_or(0));
            if !position.is_zero() {
                self.resume = Some((self.playlist.tracks()[index].id, position));
                self.say(&format!("PLAY GOES ON AT {}", format_time(position)));
            }
        }
    }

    // ----- Playing -----

    /// Replaces the list and starts playing.
    pub fn play_music(&mut self, paths: &[PathBuf]) {
        self.player.cancel();
        self.playlist.clear();
        self.shape.scroll = 0;
        self.add_music(paths);
        self.play_current(Skip::Forward);
    }

    /// Replaces the list with songs from the library.
    fn play_songs(&mut self, songs: Vec<Found>, first: usize) {
        if songs.is_empty() {
            return;
        }
        self.player.cancel();
        self.playlist.clear();
        self.shape.scroll = 0;
        self.add_found(songs);
        self.playlist.set_current(first);
        // Shuffle again, so that the chosen song comes first.
        self.playlist.set_shuffle(self.playlist.shuffle());
        self.play_current(Skip::Forward);
    }

    fn add_music(&mut self, paths: &[PathBuf]) {
        self.add_found(find_audio_files(paths));
    }

    fn add_found(&mut self, found: Vec<Found>) {
        let added = self.playlist.add(found);
        if added.is_empty() {
            self.say("NO MUSIC FOUND THERE");
            return;
        }
        let tracks = &self.playlist.tracks()[self.playlist.len() - added.len()..];
        let files = tracks
            .iter()
            .filter(|track| !is_address(&track.path))
            .map(|track| (track.id, track.path.clone()))
            .collect();
        dialogs::read_tags(files, self.events.clone());
    }

    /// Plays the current track. Files that won't play are skipped, but each
    /// one is tried only once, so a list of broken files can't loop forever.
    fn play_current(&mut self, broken: Skip) {
        for _ in 0..self.playlist.len() {
            let Some(index) = self.playlist.current_index() else {
                break;
            };
            let path = &self.playlist.tracks()[index].path;
            self.player.cancel();
            match self.player.play_file(path) {
                Ok(()) => {
                    self.shape.reveal(index, self.playlist.len());
                    let track = &self.playlist.tracks()[index];
                    let resume = self.resume.take().filter(|(id, _)| *id == track.id);
                    let position = resume.map_or(Duration::ZERO, |(_, position)| position);
                    self.heard = Some(Heard {
                        path: track.path.clone(),
                        // You heard that part before closing the player.
                        time: position,
                        checked: Instant::now(),
                        counted: is_address(&track.path),
                    });
                    if !position.is_zero() {
                        self.seek(position);
                    }
                    return;
                }
                Err(error) => {
                    eprintln!("Can't play {}: {error}", path.display());
                    self.say("CAN'T PLAY THAT FILE");
                    let moved = match broken {
                        Skip::Forward => self.playlist.next(),
                        Skip::Back => self.playlist.previous(),
                    };
                    if !moved {
                        break;
                    }
                }
            }
        }
        self.player.cancel();
    }

    /// Counts a play once enough of the song was heard.
    fn count_play(&mut self) {
        let is_playing = self.player.state() == State::Playing;
        let duration = self.player.duration();
        let Some(heard) = &mut self.heard else { return };
        let passed = heard.checked.elapsed();
        heard.checked = Instant::now();
        if heard.counted || !is_playing || passed > Duration::from_secs(5) {
            return; // a long gap means that the computer was asleep
        }
        heard.time += passed;
        let enough = match duration {
            Duration::ZERO => Duration::from_secs(30),
            duration => (duration / 2).min(Duration::from_secs(4 * 60)),
        };
        if heard.time >= enough {
            heard.counted = true;
            let path = heard.path.clone();
            let song = self.song(&path);
            self.library.library.count_play(&song);
            self.library.changed = true;
        }
    }

    /// A song from the library or, if it isn't there, from its file.
    fn song(&self, path: &Path) -> Song {
        let mut songs = self.library.library.songs.iter();
        let found = songs.find(|song| song.path == path);
        found
            .cloned()
            .unwrap_or_else(|| Song::read(path.to_owned()))
    }

    /// Rates the song that is playing.
    fn rate_playing(&mut self, stars: u8) {
        let current = self.playlist.current_index();
        let path = current.map(|index| self.playlist.tracks()[index].path.clone());
        let Some(path) = path.filter(|path| !is_address(path)) else {
            self.say("PLAY A SONG TO RATE IT");
            return;
        };
        let song = self.song(&path);
        self.library.library.rate_song(&song, stars);
        self.library.changed = true;
        self.say(&match stars {
            0 => "RATING REMOVED".to_owned(),
            1 => "RATING: 1 STAR".to_owned(),
            stars => format!("RATING: {stars} STARS"),
        });
    }

    // ----- Recording the radio -----

    fn toggle_recording(&mut self) {
        if self.player.is_recording() {
            self.player.stop_recording();
            self.say("RECORDING STOPPED");
            return;
        }
        let folder = self.library.chosen_folder.clone();
        let folder = folder.or_else(library::music_folder);
        let Some(folder) = folder.or_else(library::home) else {
            self.say("NO MUSIC FOLDER TO RECORD TO");
            return;
        };
        match self.player.record(&folder.join("Radio recordings")) {
            Ok(()) => self.say("RECORDING"),
            Err(problem) => self.say(problem),
        }
    }

    /// Puts finished recordings in the library.
    fn update_recording(&mut self) {
        let state = &mut self.library;
        let is_recording = self.player.is_recording();
        state.changed |= state.window.recording != is_recording;
        state.window.recording = is_recording;
        for path in self.player.take_recorded() {
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            let news = format!("Recorded: {name}");
            self.say(&news.to_uppercase());
            let state = &mut self.library;
            state.window.news = Some(news);
            state.changed = true;
            if state.was_read && state.folders.iter().any(|folder| path.starts_with(folder)) {
                state.library.add_song(Song::read(path));
            }
        }
    }

    fn play_row(&mut self, index: usize) {
        self.playlist.set_current(index);
        self.play_current(Skip::Forward);
    }

    fn play(&mut self) {
        if self.player.state() == State::Paused {
            self.player.resume();
        } else if self.playlist.is_empty() {
            self.open(Dialog::PlayFiles);
        } else {
            if self.playlist.current_index().is_none() && !self.playlist.next() {
                self.playlist.set_current(0);
            }
            self.play_current(Skip::Forward);
        }
    }

    fn pause(&mut self) {
        match self.player.state() {
            // Live radio goes on without us, so there is nothing to hold.
            State::Playing if self.player.is_radio() => self.player.cancel(),
            State::Playing => self.player.pause(),
            State::Paused => self.player.resume(),
            State::Stopped => {}
        }
    }

    fn previous(&mut self) {
        // At the start of the list, this restarts the first track.
        self.playlist.previous();
        self.changed_track(Skip::Back);
    }

    fn next(&mut self) {
        if self.playlist.next() {
            self.changed_track(Skip::Forward);
        } else {
            self.say("END OF THE LIST");
        }
    }

    /// Plays the new current track, or only shows it if we were stopped.
    fn changed_track(&mut self, broken: Skip) {
        if self.player.state() != State::Stopped {
            self.play_current(broken);
        } else if let Some(index) = self.playlist.current_index() {
            self.shape.reveal(index, self.playlist.len());
        }
    }

    fn seek_by(&mut self, seconds: i64) {
        let step = Duration::from_secs(seconds.unsigned_abs());
        let now = self.player.elapsed();
        self.seek(if seconds < 0 {
            now.saturating_sub(step)
        } else {
            now + step
        });
    }

    fn seek(&mut self, to: Duration) {
        // Landing exactly on the end confuses some decoders.
        let last = self
            .player
            .duration()
            .saturating_sub(Duration::from_millis(500));
        if let Err(error) = self.player.seek(to.min(last)) {
            eprintln!("Can't seek: {error}");
            self.say("CAN'T SEEK IN THIS FILE");
        }
    }

    fn can_seek(&self) -> bool {
        self.player.state() != State::Stopped && !self.player.duration().is_zero()
    }

    fn set_volume(&mut self, volume: f32) {
        self.player.set_volume(volume);
        self.say(&format!("VOLUME: {:.0}%", self.player.volume() * 100.0));
    }

    fn set_balance(&mut self, balance: f32) {
        // Make the middle easy to hit.
        let balance = if balance.abs() < 0.1 { 0.0 } else { balance };
        self.player.set_balance(balance);
        let percent = (balance.abs() * 100.0).round();
        self.say(&match balance {
            0.0 => "BALANCE: CENTER".to_owned(),
            b if b < 0.0 => format!("BALANCE: {percent}% LEFT"),
            _ => format!("BALANCE: {percent}% RIGHT"),
        });
    }

    fn toggle_shuffle(&mut self) {
        self.playlist.set_shuffle(!self.playlist.shuffle());
    }

    pub fn load_skin(&mut self, path: &Path) {
        match Skin::load(path) {
            Ok(skin) => self.set_skin(skin, Some(path)),
            Err(error) => {
                eprintln!("Can't load skin {}: {error}", path.display());
                self.say("THAT SKIN WON'T LOAD");
            }
        }
    }

    pub fn set_skin(&mut self, skin: Skin, file: Option<&Path>) {
        self.skin = skin;
        self.library.changed = true;
        self.skin_file = file.and_then(|file| std::path::absolute(file).ok());
    }

    /// Music or a skin was dropped on the window. Files arrive one by one,
    /// so they are added to the list instead of replacing it.
    pub fn dropped(&mut self, path: PathBuf) {
        if has_extension(&path, &["wsz"]) {
            self.load_skin(&path);
        } else {
            let was_empty = self.playlist.is_empty();
            self.add_music(&[path]);
            if was_empty {
                self.play_current(Skip::Forward);
            }
        }
    }

    fn say(&mut self, message: &str) {
        self.message = Some((message.to_owned(), Instant::now()));
    }

    // ----- Windows -----

    fn minimize(&mut self) {
        if !sway::is_running() {
            self.requests.push(Request::Minimize);
        } else if self.hide_explained {
            self.hide_at = Some(Instant::now());
        } else {
            // A window on the scratchpad can't tell anyone how to get it
            // back, so say it before leaving. Once is enough.
            self.hide_explained = true;
            match sway::show_shortcut() {
                Some(keys) => self.say(&format!("{keys} BRINGS ME BACK")),
                None => self.say("GET ME BACK: SCRATCHPAD SHOW"),
            }
            self.hide_at = Some(Instant::now() + MESSAGE_TIME);
        }
    }

    fn change_size(&mut self) {
        self.scale = self.scale % 3 + 1;
        self.resized();
    }

    fn toggle_shade(&mut self, panel: Panel) {
        let shaded = match panel {
            Panel::Main => &mut self.main_shaded,
            Panel::Equalizer => &mut self.equalizer_shaded,
            Panel::Playlist => &mut self.shape.shaded,
        };
        *shaded = !*shaded;
        self.resized();
    }

    fn toggle_equalizer(&mut self) {
        self.equalizer_open = !self.equalizer_open;
        self.resized();
    }

    fn toggle_playlist(&mut self) {
        self.playlist_open = !self.playlist_open;
        self.resized();
    }

    // ----- The library -----

    pub fn toggle_library(&mut self) {
        self.library.open = !self.library.open;
        if self.library.open && !self.library.was_read {
            let folders = &mut self.library.folders;
            if let Some(folder) = &self.library.chosen_folder {
                *folders = vec![folder.clone()];
            } else if folders.is_empty() {
                folders.extend(library::music_folder());
            }
            self.read_library();
        }
    }

    /// Which folders the library reads, once it is opened.
    pub fn set_library_folders(&mut self, folders: Vec<PathBuf>) {
        self.library.folders = folders;
    }

    fn read_library(&mut self) {
        let state = &mut self.library;
        state.was_read = true;
        state.changed = true;
        state
            .library
            .scan(state.folders.clone(), self.events.clone());
    }

    pub fn library_key(&mut self, key: &Key) {
        let LibraryState {
            library, window, ..
        } = &mut self.library;
        let order = window.key(key, self.modifiers, library);
        self.obey(order);
    }

    pub fn library_mouse_moved(&mut self, x: f64, y: f64) {
        let state = &mut self.library;
        state.changed |= state.window.mouse_moved(x, y, &state.library);
    }

    pub fn library_mouse_down(&mut self) {
        let state = &mut self.library;
        let order = state.window.mouse_down(&mut state.library, self.modifiers);
        self.obey(order);
    }

    pub fn library_mouse_up(&mut self) {
        let order = self.library.window.mouse_up(&mut self.library.library);
        self.obey(order);
    }

    pub fn library_wheel(&mut self, up: f32) {
        let state = &mut self.library;
        state.window.wheel(up, &state.library);
        state.changed = true;
    }

    fn obey(&mut self, order: Option<Order>) {
        self.library.changed = true;
        match order {
            None => {}
            Some(Order::Play) => {
                let (songs, first) = self.library.library.to_play();
                self.play_songs(songs, first);
            }
            Some(Order::Add) => {
                let songs = self.library.library.to_add();
                if !songs.is_empty() {
                    let count = songs.len();
                    self.add_found(songs);
                    self.say(&format!("ADDED TO THE PLAYLIST: {count}"));
                }
            }
            Some(Order::ChooseFolder) => self.open(Dialog::LibraryFolder),
            Some(Order::Pause) => self.pause(),
            Some(Order::ImportItunes) => self.open(Dialog::Itunes),
            Some(Order::Record) => self.toggle_recording(),
            Some(Order::RateSong(stars)) => {
                if let Some(song) = self.shown_song() {
                    let library = &mut self.library.library;
                    let same = library.records.of(&song.path).stars == stars;
                    library.rate_song(&song, if same { 0 } else { stars });
                }
            }
            Some(Order::RateAlbum(stars)) => {
                if let Some(album) = self.shown_song().and_then(|song| song.album_key()) {
                    let library = &mut self.library.library;
                    let same = library.records.album_stars(&album) == stars;
                    library.rate_album(album, if same { 0 } else { stars });
                }
            }
            Some(Order::Paste) => self.paste(),
            Some(Order::ShowDetails) => {
                let song = self.library.library.current_song();
                if let Some(path) = song.map(|song| song.path.clone()) {
                    self.show_details(path);
                }
            }
        }
    }

    /// The song that the details are about.
    fn shown_song(&self) -> Option<Song> {
        self.library.details.as_ref()?.song.clone()
    }

    /// Searches for what was copied in another program.
    fn paste(&mut self) {
        let output = std::process::Command::new("wl-paste")
            .arg("--no-newline")
            .output();
        let Ok(output) = output else {
            self.say("PASTE NEEDS WL-CLIPBOARD");
            return;
        };
        let text = String::from_utf8_lossy(&output.stdout);
        let line = text.lines().next().unwrap_or_default().trim();
        if line.is_empty() {
            self.say("NOTHING TO PASTE");
            return;
        }
        let line = line.chars().take(1000).collect();
        let state = &mut self.library;
        state.window.search_for(&mut state.library, line);
    }

    /// What we know about a station, from the search or the playlist.
    fn station(&self, address: &Path) -> Song {
        let mut found = self.library.library.items().iter();
        if let Some(song) = found.find(|song| song.path == address) {
            return song.clone();
        }
        let mut tracks = self.playlist.tracks().iter();
        let track = tracks.find(|track| track.path == address);
        Song {
            path: address.to_owned(),
            title: track.map(Track::title).unwrap_or_default(),
            ..Song::default()
        }
    }

    fn show_details(&mut self, path: PathBuf) {
        if self.library.subject.as_ref() != Some(&path) {
            self.library.subject = Some(path.clone());
            if is_address(&path) {
                let details = Details::of_station(&self.station(&path));
                self.library.details = Some(Box::new(details));
                self.library.window.new_art();
                return;
            }
            dialogs::read_details(path, self.events.clone());
        }
    }

    pub fn playing_file(&self) -> Option<&Path> {
        self.library.playing.as_deref()
    }

    /// Follows the music, so that the window shows what is playing.
    fn update_library(&mut self) {
        let playing = (self.player.state() != State::Stopped).then(|| self.player.path());
        if playing != self.library.playing.as_deref() {
            self.library.playing = playing.map(Path::to_owned);
            self.library.changed = true;
            if let Some(path) = self.library.playing.clone() {
                self.show_details(path);
            }
        }
    }

    // ----- Dialogs and menus -----

    fn open(&mut self, dialog: Dialog) {
        if !self.dialog_open {
            self.dialog_open = true;
            self.say("OPENING FILE DIALOG...");
            dialog.open(self.events.clone());
        }
    }

    /// Handles a result from another thread.
    pub fn receive(&mut self, event: Event) {
        let event = match event {
            Event::Tags(tags) => return self.playlist.set_info(tags),
            Event::Songs(batch) => {
                self.library.changed |= self.library.library.receive(batch);
                return;
            }
            Event::Details(details) => {
                // Another song may have been chosen in the meantime.
                if self.library.subject.as_ref() == Some(&details.path) {
                    self.library.details = Some(details);
                    self.library.window.new_art();
                    self.library.changed = true;
                }
                return;
            }
            Event::Stations(number, found) => {
                self.library.library.receive_stations(number, found);
                self.library.changed = true;
                return;
            }
            Event::Media(command) => return self.media_command(command),
            answer => answer,
        };
        self.dialog_open = false;
        self.message = None;
        match event {
            Event::Nothing
            | Event::Tags(_)
            | Event::Songs(_)
            | Event::Details(_)
            | Event::Stations(..)
            | Event::Media(_) => {}
            Event::ReadLibrary(folder) => {
                self.library.chosen_folder = Some(folder.clone());
                self.set_library_folders(vec![folder]);
                self.read_library();
            }
            Event::Itunes(Ok(songs)) => {
                self.library.window.news = Some(self.library.library.import(songs));
                self.library.changed = true;
                self.library.library.records.save();
            }
            Event::Itunes(Err(problem)) => {
                self.library.window.news = Some(format!("iTunes: {problem}"));
                self.library.changed = true;
            }
            Event::Failed => self.say("NO FILE DIALOG: INSTALL ZENITY"),
            Event::PlayMusic(paths) => self.play_music(&paths),
            Event::AddMusic(paths) => self.add_music(&paths),
            Event::LoadSkin(path) => self.load_skin(&path),
            Event::LoadList(path) => {
                self.player.cancel();
                self.playlist.clear();
                self.shape.scroll = 0;
                self.add_music(&[path]);
            }
            Event::SaveList(mut path) => {
                if !has_extension(&path, &["m3u", "m3u8"]) {
                    path.as_mut_os_string().push(".m3u8");
                }
                match self.playlist.save(&path) {
                    Ok(()) => self.say("PLAYLIST SAVED"),
                    Err(error) => {
                        eprintln!("Can't save {}: {error}", path.display());
                        self.say("CAN'T SAVE THERE");
                    }
                }
            }
        }
    }

    /// Does what a media key, or the desktop, asks for.
    fn media_command(&mut self, command: Command) {
        let state = self.player.state();
        match command {
            Command::Quit => self.requests.push(Request::Close),
            Command::Next => self.next(),
            Command::Previous => self.previous(),
            Command::Stop => self.player.cancel(),
            Command::Play if state != State::Playing => self.play(),
            Command::Pause if state == State::Playing => self.pause(),
            Command::PlayPause if state == State::Playing => self.pause(),
            Command::PlayPause => self.play(),
            Command::Play | Command::Pause => {}
            Command::SeekBy(offset) if self.can_seek() => {
                let step = Duration::from_micros(offset.unsigned_abs());
                let now = self.player.elapsed();
                self.seek(if offset < 0 {
                    now.saturating_sub(step)
                } else {
                    now + step
                });
            }
            Command::SeekTo(position) if self.can_seek() => self.seek(position),
            Command::SeekBy(_) | Command::SeekTo(_) => {}
            Command::Volume(volume) => self.set_volume(volume),
            Command::Shuffle(on) => self.playlist.set_shuffle(on),
            Command::Repeat(on) => self.playlist.repeat = on,
            Command::Open(address) => {
                let file = address.strip_prefix("file://").map(decode_address);
                self.play_music(&[PathBuf::from(file.unwrap_or(address))]);
            }
        }
    }

    /// Tells the desktop what is playing.
    fn update_media(&self) {
        let track = self.playlist.current_index();
        let track = track.map(|index| &self.playlist.tracks()[index]);
        let info = track.and_then(|track| track.info.as_ref());
        let artist = info.map(|info| info.artist.clone()).unwrap_or_default();
        let title = track.map(Track::title).unwrap_or_default();
        // They go in separate places here.
        let short = title.strip_prefix(&format!("{artist} - "));
        let title = match self.player.radio_song() {
            Some(song) => format!("{song} ({title})"),
            None => short.map_or(title.clone(), str::to_owned),
        };
        let now = Now {
            status: match self.player.state() {
                State::Playing => "Playing",
                State::Paused => "Paused",
                State::Stopped => "Stopped",
            },
            track: track.map(|track| track.id),
            title,
            artist,
            address: track.map_or(String::new(), |track| match is_address(&track.path) {
                true => track.path.display().to_string(),
                false => format!("file://{}", encode_address(&track.path)),
            }),
            length: track.map_or(Duration::ZERO, Track::duration),
            volume: self.player.volume(),
            shuffle: self.playlist.shuffle(),
            repeat: self.playlist.repeat,
        };
        self.media.update(now, self.player.elapsed());
    }

    /// Opens the menu that belongs to a button.
    fn open_menu(&mut self, button: Control) {
        let list = |items: &[(&str, Action)]| {
            let items = items.iter();
            items
                .map(|(text, action)| ((*text).to_owned(), *action))
                .collect()
        };
        let (x, items): (i32, Vec<(String, Action)>) = match button {
            Control::LetterO => (
                18,
                list(&[
                    ("Keyboard shortcuts", Action::Shortcuts),
                    ("Choose a skin...", Action::Open(Dialog::Skin)),
                    ("Built-in skin", Action::BuiltInSkin),
                    ("Window size", Action::Size),
                    ("Library", Action::Library),
                    ("Internet radio", Action::Radio),
                    ("Record the radio", Action::Record),
                ]),
            ),
            Control::EqPresets => {
                let names = PRESETS.iter().enumerate();
                let items = names.map(|(i, (name, _))| ((*name).to_owned(), Action::Preset(i)));
                (217, items.collect())
            }
            Control::ListAdd => (
                14,
                list(&[
                    ("From the library", Action::Library),
                    ("Add folder...", Action::Open(Dialog::AddFolder)),
                    ("Add files...", Action::Open(Dialog::AddFiles)),
                ]),
            ),
            Control::ListRemove => (
                43,
                list(&[
                    ("Remove all", Action::RemoveAll),
                    ("Keep only selected", Action::KeepSelected),
                    ("Remove selected", Action::RemoveSelected),
                ]),
            ),
            Control::ListSelect => (
                72,
                list(&[
                    ("Invert selection", Action::InvertSelection),
                    ("Select none", Action::SelectNone),
                    ("Select all", Action::SelectAll),
                ]),
            ),
            Control::ListMisc => (
                101,
                list(&[
                    ("Mix up", Action::Sort(Sort::Random)),
                    ("Reverse", Action::Sort(Sort::Reverse)),
                    ("Sort by file name", Action::Sort(Sort::FileName)),
                    ("Sort by title", Action::Sort(Sort::Title)),
                ]),
            ),
            Control::ListFile => (
                231,
                list(&[
                    ("New list", Action::RemoveAll),
                    ("Save list...", Action::Open(Dialog::SaveList)),
                    ("Load list...", Action::Open(Dialog::LoadList)),
                ]),
            ),
            _ => return,
        };
        let bottom = match button {
            Control::LetterO => 100,
            Control::EqPresets => self.top_of(Panel::Equalizer) + 18,
            _ => self.top_of(Panel::Playlist) + self.shape.height() - 30,
        };
        self.menu = Some(Menu::new(items, (x, bottom), self.height()));
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Open(dialog) => self.open(dialog),
            Action::Library if self.library.open => {}
            Action::Library => self.toggle_library(),
            Action::Radio => {
                self.library.library.set_view(library::View::Radio);
                self.library.changed = true;
                if !self.library.open {
                    self.toggle_library();
                }
            }
            Action::Record => self.toggle_recording(),
            Action::Shortcuts => self.shortcuts_open = true,
            Action::BuiltInSkin => self.set_skin(Skin::built_in(), None),
            Action::Size => self.change_size(),
            Action::RemoveSelected => self.playlist.remove(|t| t.selected),
            Action::KeepSelected => self.playlist.remove(|t| !t.selected),
            Action::RemoveAll => self.playlist.clear(),
            Action::SelectAll => self.playlist.select(|_, _| true),
            Action::SelectNone => self.playlist.select(|_, _| false),
            Action::InvertSelection => self.playlist.select(|_, t| !t.selected),
            Action::Sort(how) => self.playlist.sort(how),
            Action::Preset(index) => {
                let (name, gains) = &PRESETS[index];
                self.player.equalizer.load_preset(gains);
                self.player.equalizer.set_on(true);
                self.say(&format!("EQ: {name}"));
            }
        }
        // The list may be shorter now.
        self.shape
            .scroll_to(self.shape.scroll as i64, self.playlist.len());
    }

    // ----- Mouse -----

    fn control_under_mouse(&self) -> Option<Control> {
        let (panel, x, y) = self.panel_under_mouse()?;
        match panel {
            Panel::Main => ui::control_at(x, y, self.main_shaded),
            Panel::Equalizer => equalizer_panel::control_at(x, y, self.equalizer_shaded),
            Panel::Playlist => self.shape.control_at(x, y),
        }
    }

    /// The panel under the mouse, and the mouse position inside it.
    fn panel_under_mouse(&self) -> Option<(Panel, f64, f64)> {
        let (x, y) = self.mouse;
        self.panels().into_iter().find_map(|(panel, top, height)| {
            let inside = y - f64::from(top);
            (0.0..f64::from(height))
                .contains(&inside)
                .then_some((panel, x, inside))
        })
    }

    pub fn mouse_moved(&mut self, x: f64, y: f64) {
        self.mouse = (x, y);
        let control = self.control_under_mouse();
        if self.hover.map(|(control, _)| control) != control {
            self.hover = control.map(|control| (control, Instant::now()));
        }
        self.drag_control();
        self.drag_window();
    }

    pub fn mouse_left(&mut self) {
        self.hover = None;
    }

    pub fn mouse_down(&mut self) {
        self.hover = None; // a click means that you know what it does
        if let Some(menu) = self.menu.take() {
            // This click chooses an item, or closes the menu.
            if let Some(action) = menu.action_at(self.mouse.0, self.mouse.1) {
                self.act(action);
            }
            return;
        }
        let control = self.control_under_mouse();
        self.held = control;
        match control {
            None => self.empty_spot_down(),
            Some(Control::ListRows) => self.row_down(),
            Some(Control::ListResize) => {
                self.resize_offset = f64::from(self.height()) - self.mouse.1;
            }
            Some(control) => {
                self.open_menu(control);
                self.drag_control();
            }
        }
    }

    /// Like in Winamp, any empty spot moves the window, and a double click
    /// on a title bar rolls that panel up or down.
    fn empty_spot_down(&mut self) {
        let Some((panel, _, y)) = self.panel_under_mouse() else {
            return;
        };
        let on_title_bar = y < f64::from(ui::SHADE_HEIGHT);
        if on_title_bar
            && let Some((last, since)) = self.last_title_click.take()
            && last == panel
            && since.elapsed() < DOUBLE_CLICK
        {
            self.toggle_shade(panel);
            return;
        }
        self.last_title_click = on_title_bar.then(|| (panel, Instant::now()));
        self.grabbed_at = Some(self.mouse);
    }

    /// Hands the window to the desktop to move, once the mouse really moves.
    /// From then on we get no mouse events until the button is released, so
    /// doing this on the first press would hide double clicks from us.
    fn drag_window(&mut self) {
        if let Some((x, y)) = self.grabbed_at
            && (self.mouse.0 - x).hypot(self.mouse.1 - y) > 1.5
        {
            self.grabbed_at = None;
            self.last_title_click = None;
            self.requests.push(Request::Drag);
        }
    }

    /// The row of the list under the mouse. It can be past either end.
    fn row_under_mouse(&self) -> i64 {
        let top = f64::from(self.top_of(Panel::Playlist));
        self.shape.row_at(self.mouse.1 - top)
    }

    fn row_down(&mut self) {
        let index = self.row_under_mouse().max(0) as usize;
        let last_click = self.last_row_click.take();
        if index >= self.playlist.len() {
            self.playlist.select(|_, _| false);
            return;
        }
        if self.modifiers.shift_key() {
            let range = self.anchor.min(index)..=self.anchor.max(index);
            self.playlist.select(|i, _| range.contains(&i));
            return;
        }
        self.anchor = index;
        if self.modifiers.control_key() {
            self.playlist.toggle_selected(index);
            return;
        }
        if last_click.is_some_and(|(row, at)| row == index && at.elapsed() < DOUBLE_CLICK) {
            self.play_row(index);
            return;
        }
        self.last_row_click = Some((index, Instant::now()));
        // Pressing a selected track keeps the others selected too, because
        // this may be the start of dragging them all.
        if !self.playlist.tracks()[index].selected {
            self.playlist.select(|i, _| i == index);
        }
        self.row_drag = Some(RowDrag {
            row: index,
            moved: false,
        });
    }

    fn drag_rows(&mut self) {
        let last = self.playlist.len() as i64 - 1;
        let target = self.row_under_mouse().clamp(0, last.max(0)) as usize;
        let Some(drag) = &mut self.row_drag else {
            return;
        };
        while drag.row != target {
            let down = target > drag.row;
            if !self.playlist.move_selected(down) {
                break;
            }
            drag.row = if down { drag.row + 1 } else { drag.row - 1 };
            drag.moved = true;
        }
        if drag.moved {
            self.shape.reveal(drag.row, self.playlist.len());
        }
    }

    /// Follows the mouse while a slider or something else is held.
    fn drag_control(&mut self) {
        let Some(control) = self.held else { return };
        let (x, y) = self.mouse;
        let slider = |control| ui::slider_value(control, x, self.main_shaded);
        let gain = || equalizer_panel::slider_gain(y - f64::from(self.top_of(Panel::Equalizer)));
        match control {
            Control::Volume => self.set_volume(slider(control)),
            Control::Balance => self.set_balance(slider(control) * 2.0 - 1.0),
            Control::Position if self.can_seek() => {
                let value = slider(control);
                self.seeking = Some(value);
                let duration = self.player.duration();
                self.say(&format!(
                    "SEEK TO: {}/{} ({:.0}%)",
                    format_time(duration.mul_f32(value)),
                    format_time(duration),
                    value * 100.0
                ));
            }
            Control::EqPreamp => {
                let gain = gain();
                self.player.equalizer.set_preamp(gain);
                self.say(&format!("EQ: PREAMP: {gain:+.1} DB"));
            }
            Control::EqBand(band) => {
                let gain = gain();
                self.player.equalizer.set_gain(band, gain);
                self.say(&format!("EQ: {}: {gain:+.1} DB", BAND_NAMES[band]));
            }
            Control::ListRows => self.drag_rows(),
            Control::ListScrollBar => {
                let y = y - f64::from(self.top_of(Panel::Playlist));
                let row = self.shape.scroll_at(y, self.playlist.len());
                self.shape.scroll_to(row, self.playlist.len());
            }
            Control::ListResize => {
                let bottom = y + self.resize_offset;
                let top = f64::from(self.top_of(Panel::Playlist));
                let steps = Shape::steps_for_height(bottom - top);
                if steps != self.shape.steps {
                    self.shape.steps = steps;
                    self.resized();
                }
            }
            _ => {}
        }
    }

    pub fn mouse_up(&mut self) {
        self.grabbed_at = None;
        if let Some(position) = self.seeking.take() {
            self.message = None;
            self.seek(self.player.duration().mul_f32(position));
        }
        if let Some(drag) = self.row_drag.take()
            && !drag.moved
        {
            // It was a plain click after all.
            self.playlist.select(|i, _| i == drag.row);
        }
        // A button counts only if the mouse is still over it on release.
        let Some(control) = self.held.take() else {
            return;
        };
        if self.control_under_mouse() == Some(control) {
            self.click(control);
        }
    }

    fn click(&mut self, control: Control) {
        match control {
            Control::Options => self.open(Dialog::Skin),
            Control::Minimize => self.minimize(),
            Control::Shade => self.toggle_shade(Panel::Main),
            Control::Close => self.requests.push(Request::Close),
            Control::Time => self.show_remaining = !self.show_remaining,
            Control::Previous => self.previous(),
            Control::Play => self.play(),
            Control::Pause => self.pause(),
            Control::Stop => self.player.cancel(),
            Control::Next => self.next(),
            Control::Eject => self.open(Dialog::PlayFiles),
            Control::Shuffle => self.toggle_shuffle(),
            Control::Repeat => self.playlist.repeat = !self.playlist.repeat,
            Control::Visualizer => self.small = self.small.next(),
            // In Winamp this keeps the window on top. Wayland leaves that to
            // the desktop, so here it shows all shortcuts.
            Control::LetterA => self.shortcuts_open = !self.shortcuts_open,
            Control::LetterI => self.toggle_library(),
            Control::LetterD => self.change_size(),
            Control::LetterV => self.visualizer_open = !self.visualizer_open,
            Control::Equalizer | Control::EqClose => self.toggle_equalizer(),
            Control::Playlist | Control::ListClose => self.toggle_playlist(),
            Control::EqShade => self.toggle_shade(Panel::Equalizer),
            Control::ListShade => self.toggle_shade(Panel::Playlist),
            Control::EqOn => {
                let on = !self.player.equalizer.is_on();
                self.player.equalizer.set_on(on);
                self.say(if on { "EQUALIZER ON" } else { "EQUALIZER OFF" });
            }
            // In Winamp this loads a preset saved for the song.
            Control::EqAuto => self.say("PRESETS PER SONG: NOT YET"),
            Control::ListScrollUp => self.scroll_list(-1),
            Control::ListScrollDown => self.scroll_list(1),
            // These act when pressed or dragged, not when released. They are
            // all listed, so the compiler reminds us about new controls.
            Control::Volume
            | Control::Balance
            | Control::Position
            | Control::LetterO
            | Control::EqPresets
            | Control::EqPreamp
            | Control::EqBand(_)
            | Control::ListRows
            | Control::ListScrollBar
            | Control::ListResize
            | Control::ListAdd
            | Control::ListRemove
            | Control::ListSelect
            | Control::ListMisc
            | Control::ListFile => {}
        }
    }

    fn scroll_list(&mut self, rows: i64) {
        self.shape
            .scroll_to(self.shape.scroll as i64 + rows, self.playlist.len());
    }

    /// The mouse wheel scrolls the list, or changes the volume elsewhere.
    pub fn wheel(&mut self, up: f32) {
        let over_list = matches!(self.panel_under_mouse(), Some((Panel::Playlist, _, _)));
        if over_list && !self.shape.shaded {
            self.scroll_list((-up * 3.0).round() as i64);
        } else {
            self.set_volume(self.player.volume() + up * 0.04);
        }
    }

    // ----- Keyboard -----

    pub fn key(&mut self, key: &Key) {
        let menu_was_open = self.menu.take().is_some();
        match key {
            Key::Named(NamedKey::Escape) if menu_was_open => {}
            Key::Named(NamedKey::F1) => self.shortcuts_open = !self.shortcuts_open,
            Key::Named(NamedKey::ArrowLeft) => self.seek_by(-5),
            Key::Named(NamedKey::ArrowRight) => self.seek_by(5),
            Key::Named(NamedKey::ArrowUp) => self.set_volume(self.player.volume() + 0.02),
            Key::Named(NamedKey::ArrowDown) => self.set_volume(self.player.volume() - 0.02),
            Key::Named(NamedKey::PageUp) => self.scroll_list(-(self.shape.rows() as i64)),
            Key::Named(NamedKey::PageDown) => self.scroll_list(self.shape.rows() as i64),
            Key::Named(NamedKey::Delete) => self.act(Action::RemoveSelected),
            Key::Named(NamedKey::Enter) => {
                if let Some(row) = self.playlist.tracks().iter().position(|t| t.selected) {
                    self.play_row(row);
                }
            }
            Key::Character(letter) if self.modifiers.control_key() => {
                if letter.eq_ignore_ascii_case("a") {
                    self.act(Action::SelectAll);
                } else if let Ok(stars @ 0..=5) = letter.parse() {
                    self.rate_playing(stars);
                }
            }
            Key::Character(letter) => match letter.to_lowercase().as_str() {
                "z" => self.previous(),
                "x" => self.play(),
                "c" => self.pause(),
                "v" => self.player.cancel(),
                "b" => self.next(),
                "l" if self.modifiers.shift_key() => self.open(Dialog::PlayFolder),
                "l" => self.open(Dialog::PlayFiles),
                "k" => self.open(Dialog::Skin),
                "s" => self.toggle_shuffle(),
                "r" if self.modifiers.shift_key() => self.toggle_recording(),
                "r" => self.playlist.repeat = !self.playlist.repeat,
                "t" => self.show_remaining = !self.show_remaining,
                "d" => self.change_size(),
                "w" => self.toggle_shade(Panel::Main),
                "e" => self.toggle_equalizer(),
                "p" => self.toggle_playlist(),
                "j" => self.toggle_library(),
                "g" => self.visualizer_open = !self.visualizer_open,
                _ => {}
            },
            _ => {}
        }
    }

    /// A key pressed in the visualizer window. Those it has no use for do
    /// what they always do.
    pub fn visualizer_key(&mut self, key: &Key) {
        if let Key::Character(text) = key
            && !self.modifiers.control_key()
            && let Ok(number @ 1..=5) = text.parse::<usize>()
        {
            self.mode = Mode::ALL[number - 1];
        } else {
            self.key(key);
        }
    }

    // ----- Keeping up to date -----

    /// Moves on when a track ends, and clears old messages.
    pub fn update(&mut self) {
        if let Err(error) = self.player.keep_connected() {
            eprintln!("Sound card: {error}");
            self.player.cancel();
            self.say("NO SOUND DEVICE");
        } else if self.player.is_reconnecting() {
            self.say("LOOKING FOR A SOUND DEVICE...");
        }
        if let Err(error) = self.player.update_radio() {
            eprintln!("Radio: {error}");
            self.player.cancel();
            self.say("THE STATION DOESN'T ANSWER");
        } else if self.player.is_waiting() {
            self.say("CONNECTING...");
        } else if self.player.is_radio() {
            self.name_station();
        }
        if self.player.finished() {
            if self.playlist.next() {
                self.play_current(Skip::Forward);
            } else {
                self.player.cancel();
            }
        }
        if let Some((_, since)) = &self.message
            && since.elapsed() > MESSAGE_TIME
            && self.held.is_none()
        {
            self.message = None;
        }
        if self.hide_at.is_some_and(|at| Instant::now() >= at) {
            self.hide_at = None;
            if !sway::hide_window() {
                self.say("SWAY CAN'T HIDE THIS WINDOW");
            }
        }
        self.count_play();
        self.update_recording();
        self.update_library();
        self.library.library.update(&self.events);
        self.update_media();
        if self.saved.2.elapsed() > SAVE_TIME {
            self.save();
        }
        if self.small_visible() || self.visualizer_open {
            self.analyzer.update(self.player.state() == State::Playing);
        }
        let title = self.current_title();
        if title != self.title {
            self.title = title;
            self.title_since = Instant::now();
        }
    }

    /// A station that was added by its address tells its own name.
    fn name_station(&mut self) {
        let name = self.player.track.as_ref().map(|track| track.title.clone());
        if let Some(index) = self.playlist.current_index()
            && let Some(name) = name.filter(|name| !name.is_empty())
        {
            let track = &self.playlist.tracks()[index];
            if track.info.is_none() && track.path == self.player.path() {
                let info = TrackInfo::named(name);
                self.playlist.set_info([(track.id, info)].into());
            }
        }
    }

    fn current_title(&self) -> String {
        if let Some(index) = self.playlist.current_index() {
            let track: &Track = &self.playlist.tracks()[index];
            let title = format!("{}. {}", index + 1, track.title());
            if let Some(song) = self.player.radio_song() {
                let sign = match self.player.is_recording() {
                    true => "[REC] ",
                    false => "",
                };
                format!("{sign}{}. {song} ({})", index + 1, track.title())
            } else if self.player.is_recording() {
                format!("[REC] {title}")
            } else if track.duration().is_zero() {
                title
            } else {
                format!("{title} ({})", format_time(track.duration()))
            }
        } else if let Some(track) = &self.player.track
            && self.player.state() != State::Stopped
        {
            track.title.clone() // still playing, but removed from the list
        } else {
            format!("LLAMP {}", env!("CARGO_PKG_VERSION"))
        }
    }

    fn small_visible(&self) -> bool {
        self.small != Small::Off && !self.main_shaded
    }

    /// True while music plays, and just after, while the bars fall.
    pub fn has_visuals(&self) -> bool {
        self.player.state() == State::Playing || self.analyzer.is_settling()
    }

    /// How soon the screen must change again, if nothing happens before then.
    pub fn next_update(&self) -> Option<Duration> {
        if self.has_visuals() && self.visualizer_open {
            Some(Duration::from_millis(16))
        } else if self.has_visuals() && self.small_visible() {
            Some(Duration::from_millis(33))
        } else {
            self.is_moving().then_some(TICK)
        }
    }

    /// The small visualizer. It changes far more often than the rest of the
    /// window, so it is kept apart from `paint`.
    pub fn paint_visualizer(&self) -> Option<Picture> {
        let mode = self.small_shown()?;
        let colors = &self.skin.visualizer_colors;
        Some(visualizer::draw_small(mode, &self.analyzer, colors))
    }

    /// Which small visualizer is on screen, if any. Without music there is
    /// none, and a menu may need the space.
    pub fn small_shown(&self) -> Option<Small> {
        (self.small_visible() && self.has_visuals() && self.menu.is_none()).then_some(self.small)
    }

    /// Is there anything else on screen that changes by itself?
    fn is_moving(&self) -> bool {
        self.player.state() != State::Stopped
            || self.message.is_some()
            || self.hide_at.is_some()
            || self.player.is_reconnecting()
            || self.library.library.is_waiting_to_search()
            || (self.hover).is_some_and(|(_, since)| since.elapsed() < HINT_TIME + TICK * 2)
            || ui::scrolling_title(&self.title).1.is_some()
    }

    /// The little box that explains the button under the mouse.
    fn hint(&self) -> Option<Popup> {
        let (control, since) = self.hover?;
        if since.elapsed() < HINT_TIME || self.held.is_some() {
            return None;
        }
        let text = ui::hint(control)?.to_owned();
        let colors = &self.skin.list_colors;
        let (width, height) = (text.len() as i32 * 5 + 10, 13);
        let x = (self.mouse.0 as i32 - 4).clamp(0, (ui::WIDTH - width).max(0));
        // Below the mouse, or above it at the bottom of the window.
        let y = self.mouse.1 as i32;
        let y = if y + 14 + height <= self.height() {
            y + 14
        } else {
            (y - height - 4).max(0)
        };
        Some(Popup {
            area: [x, y, width, height],
            background: colors.background,
            border: colors.normal,
            highlight: None,
            labels: vec![Label {
                text,
                area: [x + 5, y, width - 6, height],
                align_right: false,
                color: colors.normal,
            }],
        })
    }

    /// Draws the whole window.
    pub fn paint(&self) -> Frame {
        let state = self.player.state();
        let track = self
            .player
            .track
            .as_ref()
            .filter(|_| state != State::Stopped);
        let (elapsed, duration) = (self.player.elapsed(), self.player.duration());

        let message = self.message.as_ref().map(|(text, _)| text.as_str());
        let (title, scroll) = match message {
            Some(message) => (message.to_owned(), 0),
            None => {
                let (title, lap) = ui::scrolling_title(&self.title);
                let steps = self.title_since.elapsed().as_millis() / SCROLL_STEP.as_millis();
                (title, lap.map_or(0, |lap| steps as usize % lap))
            }
        };

        // The clock blinks once every two seconds while paused.
        let blinked_off = state == State::Paused && self.started.elapsed().as_secs() % 2 == 1;
        let remaining = self.show_remaining && !duration.is_zero();
        let clock = if remaining {
            duration.saturating_sub(elapsed)
        } else {
            elapsed
        };
        let clock = (state != State::Stopped && !blinked_off).then_some(clock);
        let pressed = self.held.filter(|&control| {
            let stays_held = matches!(
                control,
                Control::Volume
                    | Control::Balance
                    | Control::Position
                    | Control::EqPreamp
                    | Control::EqBand(_)
                    | Control::ListScrollBar
            );
            stays_held || self.control_under_mouse() == Some(control)
        });

        let main = ui::View {
            skin: &self.skin,
            focused: self.focused,
            pressed,
            state,
            title: &title,
            message,
            scroll,
            clock,
            clock_is_remaining: remaining,
            kbps: track.map(|t| t.kbps),
            khz: track.map(|t| t.khz),
            channels: track.map_or(0, |t| t.channels),
            volume: self.player.volume(),
            balance: self.player.balance(),
            position: self.can_seek().then(|| {
                self.seeking
                    .unwrap_or(elapsed.as_secs_f32() / duration.as_secs_f32())
            }),
            shuffle: self.playlist.shuffle(),
            repeat: self.playlist.repeat,
            equalizer_open: self.equalizer_open,
            playlist_open: self.playlist_open,
            visualizer_open: self.visualizer_open,
            library_open: self.library.open,
        };

        let mut picture = Picture::new(ui::WIDTH, self.height());
        let mut labels = Vec::new();
        for (panel, top, _) in self.panels() {
            let drawn = match panel {
                Panel::Main if self.main_shaded => ui::draw_shaded(&main),
                Panel::Main => ui::draw(&main),
                Panel::Equalizer if self.equalizer_shaded => {
                    equalizer_panel::draw_shaded(&self.skin, self.focused, pressed)
                }
                Panel::Equalizer => {
                    equalizer_panel::draw(&self.skin, self.focused, pressed, &self.player.equalizer)
                }
                Panel::Playlist => {
                    let (drawn, rows) = playlist_panel::draw(&playlist_panel::View {
                        skin: &self.skin,
                        focused: self.focused,
                        pressed,
                        playlist: &self.playlist,
                        shape: &self.shape,
                        clock,
                        clock_is_remaining: remaining,
                    });
                    labels.extend(rows.into_iter().map(|mut label| {
                        label.area[1] += top;
                        label
                    }));
                    drawn
                }
            };
            picture.stack(&drawn, top);
        }
        Frame {
            picture,
            labels,
            popup: self
                .menu
                .as_ref()
                .map(|menu| menu.draw(self.mouse, &self.skin.list_colors))
                .or_else(|| self.hint()),
        }
    }
}

/// Web addresses write unusual letters as a % and two digits.
fn encode_address(path: &Path) -> String {
    let path = std::path::absolute(path).unwrap_or(path.to_owned());
    let bytes = path.as_os_str().as_encoded_bytes().iter();
    bytes
        .map(|&byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

pub fn decode_address(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let [first, others @ ..] = rest {
        let code = others.get(..2).filter(|_| *first == b'%');
        let code = code.and_then(|code| std::str::from_utf8(code).ok());
        if let Some(byte) = code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            bytes.push(byte);
            rest = &others[2..];
        } else {
            bytes.push(*first);
            rest = others;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_survive_the_round_trip() {
        let path = "/music/Björk - 100% (live)/a+b.mp3";
        let address = encode_address(Path::new(path));
        assert!(address.is_ascii() && !address.contains(' '));
        assert_eq!(decode_address(&address), path);
        assert_eq!(decode_address("/50%"), "/50%");
    }
}
