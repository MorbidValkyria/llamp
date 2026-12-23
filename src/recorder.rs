//! Records the radio, one file per song.
//!
//! A station already sends MP3 or AAC, so recording means writing the same
//! bytes to a file. Nothing is compressed again, and nothing gets worse.
//!
//! The tape is always running, but in memory: it holds the song that is on
//! now. When you press Record in the middle of a song that you like, you get
//! it from its beginning, or from where you tuned in.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

use lofty::{
    config::WriteOptions,
    file::TaggedFileExt,
    tag::{Accessor, Tag, TagExt},
};

/// The most that is kept in memory: 20 minutes at 128 kbps.
const MOST: usize = 20 * 1024 * 1024;
/// Anything shorter than about a second isn't worth a file.
const LEAST: u64 = 16 * 1024;

#[derive(Default)]
pub struct Tape {
    /// "mp3" or "aac". Empty for sound that can't simply be cut into files.
    extension: &'static str,
    station: String,
    song: String,
    /// Did we miss the start of this song?
    is_partial: bool,
    /// The song so far, while not recording.
    memory: Vec<u8>,
    recording: Option<Recording>,
    /// Finished files that nobody asked about yet.
    saved: Vec<PathBuf>,
}

struct Recording {
    folder: PathBuf,
    /// The file has a temporary name until the song is over.
    path: PathBuf,
    file: File,
    length: u64,
}

impl Tape {
    /// The station answered. This also happens after a lost connection.
    pub fn tune_in(&mut self, extension: &'static str, station: &str) {
        self.is_partial = true;
        self.extension = extension;
        self.station = station.to_owned();
    }

    /// Takes in what the station sent.
    pub fn write(&mut self, bytes: &[u8]) {
        if self.extension.is_empty() {
            return;
        }
        let Some(recording) = &mut self.recording else {
            if self.memory.len() + bytes.len() > MOST {
                self.memory.drain(..MOST / 2);
                self.is_partial = true;
            }
            self.memory.extend(bytes);
            return;
        };
        if let Err(error) = recording.write(bytes, self.extension) {
            eprintln!("Can't record to {}: {error}", recording.path.display());
            self.recording = None;
        }
    }

    /// The station says that another song is on.
    pub fn new_song(&mut self, song: &str) {
        if song == self.song {
            return;
        }
        // The first title arrives just after the first sound.
        let is_first = self.song.is_empty() && self.is_partial;
        if !is_first {
            self.memory.clear();
            if let Some(recording) = self.recording.take() {
                let folder = recording.folder.clone();
                self.finish(recording, true);
                self.recording = self.open(folder);
            }
            self.is_partial = false;
        }
        self.song = song.to_owned();
    }

    /// Starts recording into this folder, with a folder for each station.
    pub fn start(&mut self, folder: &Path) -> Result<(), &'static str> {
        if self.extension.is_empty() {
            return Err("THIS STATION CAN'T BE RECORDED");
        }
        let station = match clean(&self.station) {
            name if name.is_empty() => "Radio".to_owned(),
            name => name,
        };
        self.recording = self.open(folder.join(station));
        let memory = std::mem::take(&mut self.memory);
        self.write(&memory);
        match self.recording {
            Some(_) => Ok(()),
            None => Err("CAN'T WRITE THE RECORDING"),
        }
    }

    /// Stops recording and keeps what there is.
    pub fn stop(&mut self) {
        if let Some(recording) = self.recording.take() {
            self.finish(recording, false);
            self.is_partial = true;
        }
    }

    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    pub fn take_saved(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.saved)
    }

    fn open(&self, folder: PathBuf) -> Option<Recording> {
        let open = || -> io::Result<Recording> {
            fs::create_dir_all(&folder)?;
            let path = unused(&folder, "recording", "part");
            Ok(Recording {
                file: File::create(&path)?,
                folder: folder.clone(),
                path,
                length: 0,
            })
        };
        open()
            .inspect_err(|error| eprintln!("Can't record in {}: {error}", folder.display()))
            .ok()
    }

    /// Gives the file its name and tags.
    fn finish(&mut self, recording: Recording, to_the_end: bool) {
        let Recording {
            folder,
            path,
            length,
            ..
        } = recording;
        if length < LEAST {
            let _ = fs::remove_file(path);
            return;
        }
        let mut title = self.song.clone();
        if title.is_empty() {
            title = format!("{} recording", self.station).trim().to_owned();
        } else if self.is_partial || !to_the_end {
            title.push_str(" (incomplete)");
        }
        let finished = unused(&folder, &clean(&title), self.extension);
        if let Err(error) = fs::rename(&path, &finished) {
            eprintln!("Can't rename {}: {error}", path.display());
            return;
        }
        // Without tags it is still a fine recording.
        if let Err(error) = write_tags(&finished, &title, &self.station) {
            eprintln!("Can't tag {}: {error}", finished.display());
        }
        self.saved.push(finished);
    }
}

impl Recording {
    fn write(&mut self, bytes: &[u8], extension: &str) -> io::Result<()> {
        // A file should start with a whole frame.
        let start = match self.length {
            0 => first_frame(bytes, extension).unwrap_or(bytes.len()),
            _ => 0,
        };
        self.length += (bytes.len() - start) as u64;
        self.file.write_all(&bytes[start..])
    }
}

/// MP3 and AAC are a chain of short frames. Each starts with a header that
/// can be recognized.
fn first_frame(bytes: &[u8], extension: &str) -> Option<usize> {
    bytes.windows(3).position(|header| match header {
        [0xff, second, _] if extension == "aac" => second & 0xf6 == 0xf0,
        // The rest rules out values that don't exist.
        [0xff, second, third] => {
            second & 0xe0 == 0xe0 && second & 0x06 != 0 && third >> 4 != 15 && third & 0x0c != 0x0c
        }
        _ => false,
    })
}

fn write_tags(file: &Path, title: &str, station: &str) -> crate::Result<()> {
    let kind = lofty::read_from_path(file)?.primary_tag_type();
    let mut tag = Tag::new(kind);
    match title.split_once(" - ") {
        Some((artist, title)) => {
            tag.set_artist(artist.trim().to_owned());
            tag.set_title(title.trim().to_owned());
        }
        None => tag.set_title(title.to_owned()),
    }
    if !station.is_empty() {
        tag.set_album(station.to_owned());
    }
    tag.save_to_path(file, WriteOptions::default())?;
    Ok(())
}

/// Makes a file name out of any text. Song titles come from the station, so
/// they must not be able to point to another folder.
fn clean(text: &str) -> String {
    let allowed = |letter: char| match letter {
        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
        letter if letter.is_control() => ' ',
        letter => letter,
    };
    let name: String = text.chars().take(120).map(allowed).collect();
    name.trim_matches([' ', '.']).to_owned()
}

/// A path in this folder that doesn't exist yet.
fn unused(folder: &Path, name: &str, extension: &str) -> PathBuf {
    let paths = (1..).map(|number| match number {
        1 => folder.join(format!("{name}.{extension}")),
        number => folder.join(format!("{name} ({number}).{extension}")),
    });
    let mut free = paths.filter(|path| !path.exists());
    free.next().expect("there is always another number")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(count: usize) -> Vec<u8> {
        // Silent MP3 frames: 128 kbps, 44.1 kHz, 417 bytes each.
        let mut frame = vec![0; 417];
        frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        frame.repeat(count)
    }

    #[test]
    fn cuts_the_radio_into_songs() {
        let folder = std::env::temp_dir().join(format!("llamp-tape-{}", std::process::id()));
        let mut tape = Tape::default();
        tape.tune_in("mp3", "Test: FM");
        tape.write(&frames(50));
        tape.new_song("A - One");
        tape.write(&frames(50));
        tape.new_song("B - Two");
        tape.write(&frames(60));
        // Starting late still gives the whole second song.
        tape.start(&folder).unwrap();
        tape.write(&frames(40));
        tape.new_song("../C/D - Three");
        tape.write(&[1, 2, 3]);
        tape.write(&frames(70));
        tape.stop();
        assert!(!tape.is_recording());

        let saved = tape.take_saved();
        let names: Vec<_> = saved
            .iter()
            .map(|path| path.strip_prefix(&folder).unwrap().to_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "Test- FM/B - Two.mp3",
                "Test- FM/-C-D - Three (incomplete).mp3"
            ]
        );
        let two = lofty::read_from_path(&saved[0]).unwrap();
        let tag = two.primary_tag().unwrap();
        assert_eq!(tag.title().unwrap(), "Two");
        assert_eq!(tag.artist().unwrap(), "B");
        assert_eq!(tag.album().unwrap(), "Test: FM");
        assert!(fs::metadata(&saved[0]).unwrap().len() > 100 * 417);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_failed_start_says_so() {
        let mut tape = Tape::default();
        tape.tune_in("", "Ogg FM");
        assert!(tape.start(Path::new("/tmp")).is_err());
        tape.tune_in("mp3", "MP3 FM");
        assert!(tape.start(Path::new("/dev/null/x")).is_err());
        assert!(!tape.is_recording());
    }

    #[test]
    fn finds_the_first_frame() {
        let mut bytes = vec![0xff, 0x00, 0xff, 0xff, 0xff];
        bytes.extend(frames(1));
        assert_eq!(first_frame(&bytes, "mp3"), Some(5));
        assert_eq!(first_frame(&[3, 0xff, 0xf1, 0x50], "aac"), Some(1));
        assert_eq!(first_frame(&[1, 2, 3], "mp3"), None);
    }
}
