//! The window that lists all keyboard shortcuts.

use crate::canvas::{Align, Canvas};

const SHORTCUTS: [(&str, &str); 26] = [
    ("Z  X  C  V  B", "previous, play, pause, stop, next"),
    ("Left, Right", "5 seconds back or forward"),
    ("Up, Down", "volume"),
    ("S  R", "shuffle, repeat"),
    ("L  Shift+L", "open files, open a folder"),
    ("Ctrl+1 to 5", "rate the song (Ctrl+0: no rating)"),
    ("Shift+R", "record the radio, or stop"),
    ("", ""),
    ("J", "library and internet radio"),
    ("G", "visualizer window"),
    ("E  P", "equalizer, playlist"),
    ("W", "roll up"),
    ("D", "window size"),
    ("T", "time played or left"),
    ("K", "choose a skin"),
    ("F1", "this list"),
    ("", ""),
    ("In the playlist", ""),
    ("Enter, Delete", "play or remove what is selected"),
    ("Ctrl+A", "select all"),
    ("In the library", ""),
    ("Letters", "search"),
    ("Enter, Shift+Enter", "play, or add to the playlist"),
    ("Space", "pause"),
    ("In the visualizer", ""),
    ("1 to 5, F", "choose a view, full screen"),
];

const ROW: i32 = 19;
pub const WIDTH: u32 = 400;
pub const HEIGHT: u32 = (SHORTCUTS.len() as i32 * ROW + 24) as u32;

pub fn draw(canvas: &mut Canvas) {
    let colors = *canvas.colors;
    let (row, left) = (canvas.size(ROW), canvas.size(16));
    let (keys, width) = (canvas.size(130), canvas.width);
    canvas.fill([0, 0, width, canvas.height], colors.background);
    let mut y = canvas.size(12);
    for (key, what) in SHORTCUTS {
        let is_heading = what.is_empty();
        let (area, color) = if is_heading {
            ([left, y, width - left, row], canvas.faded(0.6))
        } else {
            ([left, y, keys, row], colors.current)
        };
        canvas.text(key, area, Align::Left, color);
        let start = left + keys;
        let area = [start, y, width - start, row];
        canvas.text(what, area, Align::Left, colors.normal);
        y += row;
    }
}
