//! Remembering how things were when the player closed.
//!
//! It is a small text file with lines like `volume=0.8`, and next to it the
//! playlist as an ordinary M3U file. You can open and edit both.

use std::{
    collections::BTreeMap,
    fmt::Display,
    fs, io,
    path::{Path, PathBuf},
    str::FromStr,
};

#[derive(Default, PartialEq, Clone)]
pub struct Session(BTreeMap<String, String>);

impl Session {
    pub fn parse(text: &str) -> Self {
        let lines = text.lines().filter_map(|line| line.split_once('='));
        Self(lines.map(|(k, v)| (k.to_owned(), v.to_owned())).collect())
    }

    pub fn to_text(&self) -> String {
        self.0.iter().map(|(k, v)| format!("{k}={v}\n")).collect()
    }

    pub fn set(&mut self, name: &str, value: impl Display) {
        // A line break would start a new entry. Hardly any file name has one.
        let value = value.to_string();
        if !value.contains('\n') {
            self.0.insert(name.to_owned(), value);
        }
    }

    /// Reads a value of any type that can be made from text. Missing and
    /// broken values both give `None`, so an old or damaged file can't stop
    /// the player from starting.
    pub fn get<T: FromStr>(&self, name: &str) -> Option<T> {
        self.0.get(name)?.parse().ok()
    }

    /// The same for a number, which has to be within these limits.
    pub fn number(&self, name: &str, lowest: f32, highest: f32) -> Option<f32> {
        self.get(name)
            .filter(|value| (lowest..=highest).contains(value))
    }

    pub fn load() -> Self {
        let text = file("session.txt").and_then(|file| fs::read_to_string(file).ok());
        Self::parse(&text.unwrap_or_default())
    }
}

/// Where these files live, usually `~/.local/state/llamp`.
pub fn file(name: &str) -> Option<PathBuf> {
    Some(folder("XDG_STATE_HOME", ".local/state")?.join(name))
}

/// Our own folder in one of the places that Linux has for such files. A
/// variable can move the place, otherwise it is below your home folder.
pub fn folder(variable: &str, usual: &str) -> Option<PathBuf> {
    let place = match std::env::var_os(variable) {
        Some(folder) if !folder.is_empty() => PathBuf::from(folder),
        _ => PathBuf::from(std::env::var_os("HOME")?).join(usual),
    };
    Some(place.join("llamp"))
}

/// Writes a file in one go. If the computer stops halfway, the old file is
/// still there.
pub fn write(file: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let unfinished = file.with_extension("new");
    fs::write(&unfinished, text)?;
    fs::rename(&unfinished, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_in_comes_out() {
        let mut session = Session::default();
        session.set("volume", 0.25);
        session.set("skin", "/a=b/c d.wsz");
        session.set("bad", "two\nlines");
        let again = Session::parse(&session.to_text());
        assert!(again == session);
        assert_eq!(again.number("volume", 0.0, 1.0), Some(0.25));
        assert_eq!(again.get::<String>("skin").unwrap(), "/a=b/c d.wsz");
        assert_eq!(again.get::<String>("bad"), None);
    }

    #[test]
    fn nonsense_is_ignored() {
        let session = Session::parse("volume=loud\nscale=99\nbalance=NaN\n\u{0}\n=\n");
        assert_eq!(session.number("volume", 0.0, 1.0), None);
        assert_eq!(session.number("scale", 1.0, 3.0), None);
        assert_eq!(session.number("balance", -1.0, 1.0), None);
    }
}
