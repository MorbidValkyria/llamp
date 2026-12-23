//! File dialogs, and other slow work that must not freeze the window.
//!
//! Everything here runs on its own thread and reports back with an `Event`.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use rfd::FileDialog;
use winit::event_loop::EventLoopProxy;

use crate::{
    itunes::{self, Import},
    library::{Batch, Details, Song},
    media::Command,
    player::TrackInfo,
    playlist::{AUDIO_EXTENSIONS, TrackId},
};

/// A result from another thread.
pub enum Event {
    /// The dialog was cancelled.
    Nothing,
    /// No dialog could be shown.
    Failed,
    PlayMusic(Vec<PathBuf>),
    AddMusic(Vec<PathBuf>),
    LoadList(PathBuf),
    SaveList(PathBuf),
    LoadSkin(PathBuf),
    Tags(HashMap<TrackId, TrackInfo>),
    ReadLibrary(PathBuf),
    /// The songs from iTunes, or what went wrong.
    Itunes(Result<Vec<Import>, String>),
    /// Some songs of the library.
    Songs(Batch),
    /// Boxed, because it is much larger than the other events.
    Details(Box<Details>),
    /// The answer to a search for stations, with the number of the search.
    Stations(usize, Result<Vec<Song>, String>),
    /// A media key.
    Media(Command),
}

#[derive(Clone, Copy)]
pub enum Dialog {
    PlayFiles,
    PlayFolder,
    AddFiles,
    AddFolder,
    LoadList,
    SaveList,
    Skin,
    LibraryFolder,
    Itunes,
}

impl Dialog {
    /// Shows the dialog and waits for an answer.
    fn ask(self) -> Option<Event> {
        let files = |title| {
            FileDialog::new()
                .set_title(title)
                .add_filter("Music", &AUDIO_EXTENSIONS)
                .pick_files()
                // Cancelling can also arrive as an empty list.
                .filter(|files| !files.is_empty())
        };
        let folder = |title| FileDialog::new().set_title(title).pick_folder();
        let lists = ["m3u", "m3u8"];
        match self {
            Dialog::PlayFiles => files("Play music").map(Event::PlayMusic),
            Dialog::PlayFolder => folder("Play a folder").map(|f| Event::PlayMusic(vec![f])),
            Dialog::AddFiles => files("Add music").map(Event::AddMusic),
            Dialog::AddFolder => folder("Add a folder").map(|f| Event::AddMusic(vec![f])),
            Dialog::LibraryFolder => folder("Choose your music folder").map(Event::ReadLibrary),
            Dialog::Itunes => FileDialog::new()
                .set_title("Choose the library that iTunes or Music exported")
                .add_filter("iTunes library", &["xml"])
                .pick_file()
                .map(|file| Event::Itunes(itunes::read(&file))),
            Dialog::LoadList => FileDialog::new()
                .set_title("Load a playlist")
                .add_filter("Playlists", &lists)
                .pick_file()
                .map(Event::LoadList),
            Dialog::SaveList => FileDialog::new()
                .set_title("Save the playlist")
                .add_filter("Playlists", &lists)
                .set_file_name("playlist.m3u8")
                .save_file()
                .map(Event::SaveList),
            Dialog::Skin => FileDialog::new()
                .set_title("Choose a Winamp skin")
                .add_filter("Winamp skins", &["wsz", "zip", "WSZ", "ZIP"])
                .pick_file()
                .map(Event::LoadSkin),
        }
    }

    pub fn open(self, events: EventLoopProxy<Event>) {
        FAILED.store(false, Ordering::Relaxed);
        std::thread::spawn(move || {
            let event = match self.ask() {
                Some(event) => event,
                None if FAILED.load(Ordering::Relaxed) => Event::Failed,
                None => Event::Nothing,
            };
            // This only fails when the program is already closing.
            let _ = events.send_event(event);
        });
    }
}

/// Reads the tags of many files. The results arrive in batches, so a large
/// folder fills in while you watch.
pub fn read_tags(files: Vec<(TrackId, PathBuf)>, events: EventLoopProxy<Event>) {
    const BATCH_TIME: Duration = Duration::from_millis(150);
    std::thread::spawn(move || {
        let mut batch = HashMap::new();
        let mut started = Instant::now();
        for (id, path) in files {
            batch.insert(id, TrackInfo::read(&path));
            if started.elapsed() > BATCH_TIME {
                if events
                    .send_event(Event::Tags(std::mem::take(&mut batch)))
                    .is_err()
                {
                    return; // the window is gone
                }
                started = Instant::now();
            }
        }
        let _ = events.send_event(Event::Tags(batch));
    });
}

/// Reads everything about one file, including its cover.
pub fn read_details(path: PathBuf, events: EventLoopProxy<Event>) {
    std::thread::spawn(move || {
        let details = Box::new(Details::read(path));
        let _ = events.send_event(Event::Details(details));
    });
}

/// Set when a file dialog could not be shown at all.
static FAILED: AtomicBool = AtomicBool::new(false);

/// The dialog library returns the same "nothing picked" for a cancelled
/// dialog and one that never appeared. The only difference is that it logs
/// an error, so we listen to its log.
pub struct DialogLog;

impl log::Log for DialogLog {
    fn enabled(&self, about: &log::Metadata) -> bool {
        about.level() == log::Level::Error && about.target().starts_with("rfd")
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("File dialog: {}", record.args());
            // It asks the desktop first and then falls back to zenity, so only
            // zenity failing means that no dialog appeared.
            if record.args().to_string().contains("with zenity") {
                FAILED.store(true, Ordering::Relaxed);
            }
        }
    }

    fn flush(&self) {}
}
