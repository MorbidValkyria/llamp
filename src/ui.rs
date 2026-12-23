//! The main window: where every control sits and how it is drawn.
//!
//! Nothing here knows about the desktop or about sound. It takes a `View`
//! (plain facts to show) and paints a 275x116 picture, which makes it easy
//! to test and lets the window be scaled up afterwards.

use std::time::Duration;

use crate::{
    player::State,
    skin::{Picture, Skin, sprite},
    text::{LETTER_WIDTH, draw_text},
};

pub const WIDTH: i32 = 275;
pub const HEIGHT: i32 = 116;
/// "Window shade" rolls the player up until only a title bar is left.
pub const SHADE_HEIGHT: i32 = 14;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Control {
    Options,
    Minimize,
    Shade,
    Close,
    Time,
    Volume,
    Balance,
    Equalizer,
    Playlist,
    Position,
    Previous,
    Play,
    Pause,
    Stop,
    Next,
    Eject,
    Shuffle,
    Repeat,
    /// The small visualizer.
    Visualizer,
    // The strip of letters: options, always on top, info, double, visualizer.
    LetterO,
    LetterA,
    LetterI,
    LetterD,
    LetterV,
    // The equalizer window.
    EqShade,
    EqClose,
    EqOn,
    EqAuto,
    EqPresets,
    EqPreamp,
    EqBand(usize),
    // The playlist window. It also has small copies of the transport buttons.
    ListShade,
    ListClose,
    ListRows,
    ListScrollBar,
    ListScrollUp,
    ListScrollDown,
    ListAdd,
    ListRemove,
    ListSelect,
    ListMisc,
    ListFile,
    ListResize,
}

/// An area: x, y, width, height.
pub type Area = [i32; 4];

pub fn is_inside([left, top, w, h]: Area, x: f64, y: f64) -> bool {
    let (x, y) = (x.floor() as i32, y.floor() as i32);
    (left..left + w).contains(&x) && (top..top + h).contains(&y)
}

/// Finds the control under a point in a list of areas.
pub fn find_control(areas: &[(Control, Area)], x: f64, y: f64) -> Option<Control> {
    areas
        .iter()
        .find(|(_, area)| is_inside(*area, x, y))
        .map(|(control, _)| *control)
}

/// The clickable area of each control: x, y, width, height.
/// These positions are fixed, every classic skin is drawn around them.
const AREAS: [(Control, Area); 24] = [
    (Control::Options, [6, 3, 9, 9]),
    (Control::Minimize, [244, 3, 9, 9]),
    (Control::Shade, [254, 3, 9, 9]),
    (Control::Close, [264, 3, 9, 9]),
    (Control::Time, [36, 26, 63, 13]),
    (Control::Volume, [107, 57, 68, 13]),
    (Control::Balance, [177, 57, 38, 13]),
    (Control::Equalizer, [219, 58, 23, 12]),
    (Control::Playlist, [242, 58, 23, 12]),
    (Control::Position, [16, 72, 248, 10]),
    (Control::Previous, [16, 88, 23, 18]),
    (Control::Play, [39, 88, 23, 18]),
    (Control::Pause, [62, 88, 23, 18]),
    (Control::Stop, [85, 88, 23, 18]),
    (Control::Next, [108, 88, 22, 18]),
    (Control::Eject, [136, 89, 22, 16]),
    (Control::Shuffle, [164, 89, 47, 15]),
    (Control::Repeat, [210, 89, 28, 15]),
    (Control::Visualizer, VISUALIZER),
    (Control::LetterO, [10, 25, 8, 8]),
    (Control::LetterA, [10, 33, 8, 7]),
    (Control::LetterI, [10, 40, 8, 7]),
    (Control::LetterD, [10, 47, 8, 8]),
    (Control::LetterV, [10, 55, 8, 7]),
];

/// Where the small visualizer goes.
pub const VISUALIZER: Area = [24, 43, 76, 16];

/// The same for the rolled-up window. Its tiny transport buttons are part of
/// the background picture.
const SHADE_AREAS: [(Control, Area); 12] = [
    (Control::Options, [6, 3, 9, 9]),
    (Control::Minimize, [244, 3, 9, 9]),
    (Control::Shade, [254, 3, 9, 9]),
    (Control::Close, [264, 3, 9, 9]),
    (Control::Time, [127, 4, 31, 6]),
    (Control::Previous, [169, 2, 7, 10]),
    (Control::Play, [176, 2, 10, 10]),
    (Control::Pause, [186, 2, 9, 10]),
    (Control::Stop, [195, 2, 9, 10]),
    (Control::Next, [204, 2, 10, 10]),
    (Control::Eject, [215, 2, 10, 10]),
    (Control::Position, [226, 4, 17, 7]),
];

/// What a control does, and its key, for when the mouse rests on it.
pub fn hint(control: Control) -> Option<&'static str> {
    Some(match control {
        Control::Options => "Choose a skin (K)",
        Control::Minimize => "Minimize",
        Control::Shade => "Roll up (W)",
        Control::Close => "Close",
        Control::Time => "Time played or left (T)",
        Control::Volume => "Volume (up, down)",
        Control::Balance => "Balance",
        Control::Equalizer => "Equalizer (E)",
        Control::Playlist => "Playlist (P)",
        Control::Previous => "Previous (Z)",
        Control::Play => "Play (X)",
        Control::Pause => "Pause (C)",
        Control::Stop => "Stop (V)",
        Control::Next => "Next (B)",
        Control::Eject => "Open files (L)",
        Control::Shuffle => "Shuffle (S)",
        Control::Repeat => "Repeat (R)",
        Control::Visualizer => "Click to change",
        Control::LetterO => "Options",
        Control::LetterA => "All shortcuts (F1)",
        Control::LetterI => "Library (J)",
        Control::LetterD => "Window size (D)",
        Control::LetterV => "Visualizer (G)",
        Control::EqOn => "Equalizer on or off",
        Control::EqPresets => "Ready-made settings",
        Control::EqPreamp => "Loudness before the equalizer",
        Control::EqShade | Control::ListShade => "Roll up",
        Control::EqClose => "Close (E)",
        Control::ListClose => "Close (P)",
        Control::ListResize => "Drag to resize",
        _ => return None,
    })
}

/// Which control is at this point, if any?
pub fn control_at(x: f64, y: f64, shaded: bool) -> Option<Control> {
    let areas: &[_] = if shaded { &SHADE_AREAS } else { &AREAS };
    find_control(areas, x, y)
}

const VOLUME_KNOB: i32 = 14;
const POSITION_KNOB: i32 = 29;
const SHADE_POSITION_KNOB: i32 = 3;

/// Turns a mouse position into a slider value from 0.0 to 1.0. The middle of
/// the knob follows the mouse.
pub fn slider_value(control: Control, mouse_x: f64, shaded: bool) -> f32 {
    let (left, travel, knob) = match control {
        Control::Volume => (107, 68 - VOLUME_KNOB, VOLUME_KNOB),
        Control::Balance => (177, 38 - VOLUME_KNOB, VOLUME_KNOB),
        _ if shaded => (226, 17 - SHADE_POSITION_KNOB, SHADE_POSITION_KNOB),
        _ => (16, 248 - POSITION_KNOB, POSITION_KNOB),
    };
    let offset = mouse_x - f64::from(left) - f64::from(knob) / 2.0;
    (offset / f64::from(travel)).clamp(0.0, 1.0) as f32
}

/// Everything the main window shows.
pub struct View<'a> {
    pub skin: &'a Skin,
    pub focused: bool,
    /// The control being held down with the mouse over it.
    pub pressed: Option<Control>,
    pub state: State,
    pub title: &'a str,
    /// A message, if that is what `title` holds at the moment. The rolled-up
    /// window has no room for titles, but it does show messages.
    pub message: Option<&'a str>,
    /// How many letters the title has scrolled.
    pub scroll: usize,
    /// `None` hides the clock (stopped, or blinking while paused).
    pub clock: Option<Duration>,
    pub clock_is_remaining: bool,
    pub kbps: Option<u32>,
    pub khz: Option<u32>,
    pub channels: u32,
    pub volume: f32,
    pub balance: f32,
    /// From 0.0 to 1.0, or `None` when there is nothing to seek in.
    pub position: Option<f32>,
    pub shuffle: bool,
    pub repeat: bool,
    pub equalizer_open: bool,
    pub playlist_open: bool,
    pub visualizer_open: bool,
    pub library_open: bool,
}

pub fn draw(view: &View) -> Picture {
    let mut canvas = Picture::new(WIDTH, HEIGHT);
    paint(&mut canvas, view);
    canvas
}

fn paint(canvas: &mut Picture, view: &View) {
    let skin = view.skin;
    let pressed = |control| view.pressed == Some(control);

    canvas.draw(&skin.main, sprite(0, 0, WIDTH, HEIGHT), 0, 0);

    // Title bar and its four buttons.
    let bar = if view.focused { 0 } else { 15 };
    canvas.draw(&skin.titlebar, sprite(27, bar, WIDTH, 14), 0, 0);
    for (control, normal, held, x) in [
        (Control::Options, (0, 0), (0, 9), 6),
        (Control::Minimize, (9, 0), (9, 9), 244),
        (Control::Shade, (0, 18), (9, 18), 254),
        (Control::Close, (18, 0), (18, 9), 264),
    ] {
        let (sx, sy) = if pressed(control) { held } else { normal };
        canvas.draw(&skin.titlebar, sprite(sx, sy, 9, 9), x, 3);
    }
    // The strip of letters down the left side of the display.
    canvas.draw(&skin.titlebar, sprite(304, 0, 8, 43), 10, 22);
    for (i, letter) in [
        Control::LetterO,
        Control::LetterA,
        Control::LetterI,
        Control::LetterD,
        Control::LetterV,
    ]
    .into_iter()
    .enumerate()
    {
        let is_on = match letter {
            Control::LetterI => view.library_open,
            Control::LetterV => view.visualizer_open,
            _ => false,
        };
        if pressed(letter) || is_on {
            // The sheet has five more strips, each with one letter lit up.
            let [x, y, w, h] = AREAS[19 + i].1;
            canvas.draw(
                &skin.titlebar,
                sprite(304 + 8 * i as i32, y + 22, w, h),
                x,
                y,
            );
        }
    }

    let indicator = match view.state {
        State::Playing => 0,
        State::Paused => 9,
        State::Stopped => 18,
    };
    canvas.draw(&skin.playpaus, sprite(indicator, 0, 9, 9), 26, 28);
    if let Some(time) = view.clock {
        draw_clock(canvas, skin, time, view.clock_is_remaining);
    }

    draw_text(
        canvas,
        &skin.text,
        view.title,
        view.scroll,
        (111, 27),
        TITLE_WIDTH,
    );
    let number = |value: Option<u32>, digits: usize| match value {
        Some(v) => format!("{v:>digits$}"),
        None => String::new(),
    };
    // Lossless files can pass 999 kbps. Winamp showed those in hundreds: "14H".
    let kbps = match view.kbps {
        Some(v) if v > 999 => format!("{:>2}H", v / 100),
        v => number(v, 3),
    };
    draw_text(canvas, &skin.text, &kbps, 0, (111, 43), 15);
    draw_text(canvas, &skin.text, &number(view.khz, 2), 0, (156, 43), 10);

    let lit = |on: bool| if on { 0 } else { 12 };
    canvas.draw(
        &skin.monoster,
        sprite(29, lit(view.channels == 1), 27, 12),
        212,
        41,
    );
    canvas.draw(
        &skin.monoster,
        sprite(0, lit(view.channels >= 2), 29, 12),
        239,
        41,
    );

    // Volume and balance have 28 backgrounds each, stacked in the sheet, so
    // that the color can change as the knob moves.
    let step = (view.volume * 27.0).round() as i32;
    canvas.draw(&skin.volume, sprite(0, step * 15, 68, 13), 107, 57);
    let knob = if pressed(Control::Volume) { 0 } else { 15 };
    let x = 107 + (view.volume * (68 - VOLUME_KNOB) as f32).round() as i32;
    canvas.draw(&skin.volume, sprite(knob, 422, VOLUME_KNOB, 11), x, 58);

    let step = (view.balance.abs() * 27.0) as i32;
    canvas.draw(&skin.balance, sprite(9, step * 15, 38, 13), 177, 57);
    let knob = if pressed(Control::Balance) { 0 } else { 15 };
    let x = 177 + ((view.balance + 1.0) / 2.0 * (38 - VOLUME_KNOB) as f32).round() as i32;
    canvas.draw(&skin.balance, sprite(knob, 422, VOLUME_KNOB, 11), x, 58);

    let held = |control| if pressed(control) { 46 } else { 0 };
    let row = |open: bool| if open { 73 } else { 61 };
    canvas.draw(
        &skin.shufrep,
        sprite(held(Control::Equalizer), row(view.equalizer_open), 23, 12),
        219,
        58,
    );
    canvas.draw(
        &skin.shufrep,
        sprite(
            23 + held(Control::Playlist),
            row(view.playlist_open),
            23,
            12,
        ),
        242,
        58,
    );

    canvas.draw(&skin.posbar, sprite(0, 0, 248, 10), 16, 72);
    if let Some(position) = view.position {
        let knob = if pressed(Control::Position) { 278 } else { 248 };
        let x = 16 + (position * (248 - POSITION_KNOB) as f32).round() as i32;
        canvas.draw(&skin.posbar, sprite(knob, 0, POSITION_KNOB, 10), x, 72);
    }

    for (control, sheet_x, w, x) in [
        (Control::Previous, 0, 23, 16),
        (Control::Play, 23, 23, 39),
        (Control::Pause, 46, 23, 62),
        (Control::Stop, 69, 23, 85),
        (Control::Next, 92, 22, 108),
    ] {
        let row = if pressed(control) { 18 } else { 0 };
        canvas.draw(&skin.cbuttons, sprite(sheet_x, row, w, 18), x, 88);
    }
    let row = if pressed(Control::Eject) { 16 } else { 0 };
    canvas.draw(&skin.cbuttons, sprite(114, row, 22, 16), 136, 89);

    let row = |control, on: bool| 30 * i32::from(on) + 15 * i32::from(pressed(control));
    let y = row(Control::Shuffle, view.shuffle);
    canvas.draw(&skin.shufrep, sprite(28, y, 47, 15), 164, 89);
    let y = row(Control::Repeat, view.repeat);
    canvas.draw(&skin.shufrep, sprite(0, y, 28, 15), 210, 89);
}

/// Draws the rolled-up window.
pub fn draw_shaded(view: &View) -> Picture {
    let mut canvas = Picture::new(WIDTH, SHADE_HEIGHT);
    paint_shaded(&mut canvas, view);
    canvas
}

fn paint_shaded(canvas: &mut Picture, view: &View) {
    let sheet = &view.skin.titlebar;
    let skin_text = &view.skin.text;
    let bar = if view.focused { 29 } else { 42 };
    canvas.draw(sheet, sprite(27, bar, WIDTH, SHADE_HEIGHT), 0, 0);
    for (control, normal, held, x) in [
        (Control::Options, (0, 0), (0, 9), 6),
        (Control::Minimize, (9, 0), (9, 9), 244),
        (Control::Shade, (0, 27), (9, 27), 254),
        (Control::Close, (18, 0), (18, 9), 264),
    ] {
        let (sx, sy) = if view.pressed == Some(control) {
            held
        } else {
            normal
        };
        canvas.draw(sheet, sprite(sx, sy, 9, 9), x, 3);
    }

    if let Some(message) = view.message {
        draw_text(canvas, skin_text, message, 0, (20, 4), 105);
    }
    if let Some(time) = view.clock {
        draw_small_clock(canvas, skin_text, time, view.clock_is_remaining, (127, 4));
    }

    canvas.draw(sheet, sprite(0, 36, 17, 7), 226, 4);
    if let Some(position) = view.position {
        // The knob looks different on the left, in the middle and on the right.
        let knob = match position {
            p if p < 0.33 => 17,
            p if p < 0.66 => 20,
            _ => 23,
        };
        let x = 226 + (position * (17 - SHADE_POSITION_KNOB) as f32).round() as i32;
        canvas.draw(sheet, sprite(knob, 36, SHADE_POSITION_KNOB, 7), x, 4);
    }
}

/// The clock of the rolled-up window and of the playlist, in small letters.
pub fn draw_small_clock(
    canvas: &mut Picture,
    font: &Picture,
    time: Duration,
    remaining: bool,
    (x, y): (i32, i32),
) {
    let seconds = time.as_secs();
    let sign = if remaining { "-" } else { " " };
    draw_text(canvas, font, sign, 0, (x + 1, y), 5);
    let minutes = format!("{:02}", seconds / 60 % 100);
    draw_text(canvas, font, &minutes, 0, (x + 7, y), 10);
    // The colon is part of the background, in the gap between the two.
    let seconds = format!("{:02}", seconds % 60);
    draw_text(canvas, font, &seconds, 0, (x + 20, y), 10);
}

fn draw_clock(canvas: &mut Picture, skin: &Skin, time: Duration, remaining: bool) {
    let seconds = time.as_secs();
    let (minutes, seconds) = (seconds / 60 % 100, seconds % 60);
    for (digit, x) in [
        (minutes / 10, 48),
        (minutes % 10, 60),
        (seconds / 10, 78),
        (seconds % 10, 90),
    ] {
        canvas.draw(&skin.numbers, sprite(digit as i32 * 9, 0, 9, 13), x, 26);
    }
    if remaining {
        if skin.numbers_extended {
            canvas.draw(&skin.numbers, sprite(99, 0, 9, 13), 38, 26);
        } else {
            // Classic skins have no minus sign, it is cut out of the "2".
            canvas.draw(&skin.numbers, sprite(20, 6, 5, 1), 40, 32);
        }
    }
}

const TITLE_WIDTH: i32 = 154;
const TITLE_GAP: &str = "  ***  ";

/// Prepares the title for display. One that doesn't fit is doubled up, so it
/// can scroll around forever. Returns the text and the length of one lap.
pub fn scrolling_title(title: &str) -> (String, Option<usize>) {
    let letters = title.chars().count();
    if letters <= (TITLE_WIDTH / LETTER_WIDTH) as usize {
        (title.to_owned(), None)
    } else {
        (
            format!("{title}{TITLE_GAP}{title}{TITLE_GAP}"),
            Some(letters + TITLE_GAP.len()),
        )
    }
}

/// Formats a duration the way Winamp does: `4:07`, or `1:04:07` past an hour.
pub fn format_time(time: Duration) -> String {
    let s = time.as_secs();
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        hours => format!("{hours}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_controls_under_the_mouse() {
        assert_eq!(control_at(40.5, 90.0, false), Some(Control::Play));
        assert_eq!(control_at(264.0, 3.0, false), Some(Control::Close));
        assert_eq!(control_at(130.0, 5.0, false), None);
        assert_eq!(control_at(-1.0, -1.0, false), None);
        assert_eq!(control_at(180.0, 5.0, true), Some(Control::Play));
    }

    #[test]
    fn sliders_reach_both_ends() {
        for control in [Control::Volume, Control::Balance, Control::Position] {
            assert_eq!(slider_value(control, 0.0, false), 0.0);
            assert_eq!(slider_value(control, 275.0, false), 1.0);
        }
        assert_eq!(slider_value(Control::Balance, 196.0, false), 0.5);
    }

    #[test]
    fn long_titles_scroll_and_short_ones_do_not() {
        assert_eq!(scrolling_title("SHORT").1, None);
        assert_eq!(scrolling_title(&"X".repeat(40)).1, Some(47));
    }

    #[test]
    fn formats_times() {
        assert_eq!(format_time(Duration::from_secs(247)), "4:07");
        assert_eq!(format_time(Duration::from_secs(3847)), "1:04:07");
    }
}
