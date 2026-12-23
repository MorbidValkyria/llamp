//! Draws the built-in skin and saves it as `assets/default.wsz`.
//!
//! Winamp's own artwork isn't ours to ship, so this is an original one.
//! Change the colors and run `cargo run --example make_skin` to see how a
//! skin is put together.

use std::{
    fs::File,
    io::{Cursor, Write},
};

use image::{ImageFormat, Rgb, RgbImage};
use zip::{ZipWriter, write::SimpleFileOptions};

type Color = [u8; 3];

const BODY: Color = [44, 48, 62];
const LIGHT: Color = [96, 104, 128];
const DARK: Color = [18, 20, 28];
const SCREEN: Color = [8, 14, 16];
const GLOW: Color = [70, 230, 190];
const DIM: Color = [32, 78, 72];
const FACE: Color = [158, 166, 184];
const FACE_HELD: Color = [118, 126, 146];
const INK: Color = [26, 30, 42];
const ACCENT: Color = [255, 154, 60];

/// A sheet, with a few drawing helpers that ignore anything out of bounds.
struct Sheet(RgbImage);

impl Sheet {
    fn new(w: u32, h: u32, color: Color) -> Self {
        Self(RgbImage::from_pixel(w, h, Rgb(color)))
    }

    fn dot(&mut self, x: i32, y: i32, color: Color) {
        if x >= 0 && y >= 0 && (x as u32) < self.0.width() && (y as u32) < self.0.height() {
            self.0.put_pixel(x as u32, y as u32, Rgb(color));
        }
    }

    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: Color) {
        for dy in 0..h {
            for dx in 0..w {
                self.dot(x + dx, y + dy, color);
            }
        }
    }

    /// A box with one color on its top and left edges, another on the others.
    fn bevel(&mut self, [x, y, w, h]: [i32; 4], face: Color, top: Color, bottom: Color) {
        self.fill(x, y, w, h, bottom);
        self.fill(x, y, w - 1, h - 1, top);
        self.fill(x + 1, y + 1, w - 2, h - 2, face);
    }

    fn button(&mut self, area: [i32; 4], held: bool) {
        if held {
            self.bevel(area, FACE_HELD, INK, FACE);
        } else {
            self.bevel(area, FACE, [226, 232, 244], INK);
        }
    }

    /// Draws a pattern where `#` is ink and anything else is left alone.
    fn pattern(&mut self, x: i32, y: i32, rows: &[&str], color: Color) {
        for (dy, row) in rows.iter().enumerate() {
            for (dx, c) in row.chars().enumerate() {
                if c == '#' {
                    self.dot(x + dx as i32, y + dy as i32, color);
                }
            }
        }
    }

    fn write(&mut self, x: i32, y: i32, text: &str, color: Color) {
        for (i, letter) in text.chars().enumerate() {
            self.letter(x + i as i32 * 5, y, letter, color);
        }
    }

    fn letter(&mut self, x: i32, y: i32, letter: char, color: Color) {
        let Some((_, rows)) = GLYPHS.iter().find(|(c, _)| *c == letter) else {
            return;
        };
        for (dy, digit) in rows.chars().enumerate() {
            let bits = digit.to_digit(16).unwrap();
            for dx in 0..4 {
                if bits & (8 >> dx) != 0 {
                    self.dot(x + dx, y + dy as i32, color);
                }
            }
        }
    }
}

/// A 4x5 font. Each hex digit is one row, and its four bits are the pixels.
const GLYPHS: [(char, &str); 64] = [
    ('A', "69F99"),
    ('B', "E9E9E"),
    ('C', "78887"),
    ('D', "E999E"),
    ('E', "F8E8F"),
    ('F', "F8E88"),
    ('G', "78B97"),
    ('H', "99F99"),
    ('I', "E444E"),
    ('J', "11196"),
    ('K', "9ACA9"),
    ('L', "8888F"),
    ('M', "9FF99"),
    ('N', "9DB99"),
    ('O', "69996"),
    ('P', "E9E88"),
    ('Q', "699B7"),
    ('R', "E9EA9"),
    ('S', "7861E"),
    ('T', "E4444"),
    ('U', "99996"),
    ('V', "999A4"),
    ('W', "99FF9"),
    ('X', "99699"),
    ('Y', "99716"),
    ('Z', "F168F"),
    ('"', "AA000"),
    ('@', "69B87"),
    ('0', "6BD96"),
    ('1', "4C44E"),
    ('2', "E168F"),
    ('3', "E161E"),
    ('4', "99F11"),
    ('5', "F8E1E"),
    ('6', "68E96"),
    ('7', "F1244"),
    ('8', "69696"),
    ('9', "69716"),
    ('…', "0000A"),
    ('.', "00004"),
    (':', "04040"),
    ('(', "24442"),
    (')', "42224"),
    ('-', "00E00"),
    ('\'', "44000"),
    ('!', "44404"),
    ('_', "0000F"),
    ('+', "04E40"),
    ('\\', "88421"),
    ('/', "11248"),
    ('[', "64446"),
    (']', "62226"),
    ('^', "4A000"),
    ('&', "4A4A5"),
    ('%', "91249"),
    (',', "00048"),
    ('=', "0E0E0"),
    ('$', "7C63E"),
    ('#', "AFAFA"),
    ('Å', "469F9"),
    ('Ö', "90696"),
    ('Ä', "906F9"),
    ('?', "E1604"),
    ('*', "0A4A0"),
];

/// Previous, play, pause, stop, next and eject, for the small places.
const SMALL_BUTTONS: [[&str; 5]; 6] = [
    ["#..#", "#.##", "####", "#.##", "#..#"],
    ["#...", "##..", "###.", "##..", "#..."],
    ["#.#.", "#.#.", "#.#.", "#.#.", "#.#."],
    ["####", "####", "####", "####", "...."],
    ["#..#", "##.#", "####", "##.#", "#..#"],
    [".##.", "####", "....", "####", "...."],
];

/// A color part of the way between two others: `step` out of `steps`.
fn mix(from: Color, to: Color, step: i32, steps: i32) -> Color {
    std::array::from_fn(|i| {
        let (from, to) = (i32::from(from[i]), i32::from(to[i]));
        (from + (to - from) * step / steps) as u8
    })
}

fn main_window() -> Sheet {
    let mut s = Sheet::new(275, 116, BODY);
    s.bevel([0, 0, 275, 116], BODY, LIGHT, DARK);
    // The clock, the visualizer, and the strip of letters, which ends at 65.
    s.bevel([8, 20, 94, 47], SCREEN, DARK, LIGHT);
    s.bevel([108, 23, 160, 14], SCREEN, DARK, LIGHT); // title
    s.bevel([108, 40, 21, 12], SCREEN, DARK, LIGHT);
    s.write(131, 44, "KBPS", FACE);
    s.bevel([153, 40, 16, 12], SCREEN, DARK, LIGHT);
    s.write(171, 44, "KHZ", FACE);
    // The colon of the clock.
    s.fill(72, 30, 2, 2, GLOW);
    s.fill(72, 35, 2, 2, GLOW);
    // A small llama in the corner.
    s.pattern(
        250,
        90,
        &[
            "..#.#........",
            "..###........",
            "..#.##.......",
            "..####.......",
            "...##........",
            "...##........",
            "...########..",
            "...#########.",
            "...#########.",
            "...########..",
            "...#.#..#.#..",
            "...#.#..#.#..",
            "...#.#..#.#..",
        ],
        ACCENT,
    );
    s
}

fn title_bar() -> Sheet {
    let mut s = Sheet::new(344, 87, BODY);
    for (y, stripe, ink) in [(0, ACCENT, [240, 244, 255]), (15, LIGHT, FACE)] {
        s.bevel([27, y, 275, 14], DARK, LIGHT, INK);
        for (x, w) in [(27 + 20, 98), (27 + 156, 84)] {
            s.fill(x, y + 5, w, 1, stripe);
            s.fill(x, y + 8, w, 1, stripe);
        }
        s.write(27 + 125, y + 5, "LLAMP", ink);
    }
    // The rolled-up window, with its tiny controls drawn in.
    for (y, stripe, ink) in [(29, ACCENT, GLOW), (42, LIGHT, FACE)] {
        s.bevel([27, y, 275, 14], DARK, LIGHT, INK);
        s.write(27 + 20, y + 5, "LLAMP", ink);
        s.fill(27 + 48, y + 5, 74, 1, stripe);
        s.fill(27 + 48, y + 8, 74, 1, stripe);
        s.fill(27 + 126, y + 3, 33, 8, SCREEN);
        s.fill(27 + 144, y + 5, 2, 1, GLOW);
        s.fill(27 + 144, y + 8, 2, 1, GLOW);
        for (x, icon) in [170, 179, 188, 197, 207, 217]
            .into_iter()
            .zip(&SMALL_BUTTONS)
        {
            s.pattern(27 + x, y + 5, icon, ink);
        }
    }
    s.bevel([0, 36, 17, 7], SCREEN, INK, LIGHT);
    s.fill(17, 36, 9, 7, FACE);
    // Each button twice: normal, then held.
    let options = ["##.##", "#...#", ".....", "#...#", "##.##"];
    let minimize = [".....", ".....", ".....", ".....", "#####"];
    let shade = ["#####", ".....", ".....", ".....", "....."];
    let unshade = ["#####", "#...#", "#...#", "#...#", "#####"];
    let close = ["#...#", ".#.#.", "..#..", ".#.#.", "#...#"];
    for (icon, normal, held) in [
        (options, (0, 0), (0, 9)),
        (minimize, (9, 0), (9, 9)),
        (shade, (0, 18), (9, 18)),
        (close, (18, 0), (18, 9)),
        (unshade, (0, 27), (9, 27)),
    ] {
        s.button([normal.0, normal.1, 9, 9], false);
        s.pattern(normal.0 + 2, normal.1 + 2, &icon, INK);
        s.button([held.0, held.1, 9, 9], true);
        s.pattern(held.0 + 2, held.1 + 2, &icon, INK);
    }
    s.fill(304, 0, 16, 43, SCREEN);
    for (i, letter) in "OAIDV".chars().enumerate() {
        s.letter(306, 3 + i as i32 * 8, letter, DIM);
        // The same strip once more for each letter, with that one lit up.
        let x = 304 + i as i32 * 8;
        s.fill(x, 44, 8, 43, SCREEN);
        s.letter(x + 2, 47 + i as i32 * 8, letter, GLOW);
    }
    s
}

fn transport_buttons() -> Sheet {
    let mut s = Sheet::new(136, 36, BODY);
    let previous = ["##....#", "##..###", "#######", "##..###", "##....#"];
    let play = ["##...", "####.", "#####", "####.", "##..."];
    let pause = ["##.##", "##.##", "##.##", "##.##", "##.##"];
    let stop = ["#####", "#####", "#####", "#####", "#####"];
    let next = ["#....##", "###..##", "#######", "###..##", "#....##"];
    let eject = [
        "...#...", "..###..", ".#####.", "#######", ".......", "#######",
    ];
    for held in [false, true] {
        let nudge = i32::from(held);
        for (i, icon) in [&previous, &play, &pause, &stop, &next]
            .into_iter()
            .enumerate()
        {
            let (x, y) = (i as i32 * 23, 18 * nudge);
            let w = if i == 4 { 22 } else { 23 };
            s.button([x, y, w, 18], held);
            let left = (w - icon[0].len() as i32) / 2;
            s.pattern(x + left + nudge, y + 6 + nudge, icon, INK);
        }
        let y = 16 * nudge;
        s.button([114, y, 22, 16], held);
        s.pattern(121 + nudge, y + 5 + nudge, &eject, INK);
    }
    s
}

/// The big digits of the clock, built from the seven bars of a digital watch.
fn numbers() -> Sheet {
    const BARS: [[i32; 4]; 7] = [
        [1, 0, 5, 1],
        [6, 1, 1, 5],
        [6, 7, 1, 5],
        [1, 12, 5, 1],
        [0, 7, 1, 5],
        [0, 1, 1, 5],
        [1, 6, 5, 1],
    ];
    const LIT: [&str; 10] = [
        "012345", "12", "01346", "01236", "1256", "02356", "023456", "012", "0123456", "012356",
    ];
    let mut s = Sheet::new(99, 13, SCREEN);
    for (digit, lit) in LIT.iter().enumerate() {
        for (i, [x, y, w, h]) in BARS.into_iter().enumerate() {
            if lit.contains(&i.to_string()) {
                s.fill(digit as i32 * 9 + 1 + x, y, w, h, GLOW);
            }
        }
    }
    s
}

fn play_state() -> Sheet {
    let mut s = Sheet::new(42, 9, SCREEN);
    s.pattern(
        2,
        1,
        &[
            "#....", "##...", "###..", "####.", "###..", "##...", "#....",
        ],
        GLOW,
    );
    s.pattern(11, 1, &["##.##"; 7], ACCENT);
    s.fill(20, 2, 5, 5, DIM);
    s
}

fn mono_stereo() -> Sheet {
    let mut s = Sheet::new(56, 24, BODY);
    for (y, color) in [(0, GLOW), (12, DARK)] {
        s.write(0, y + 3, "STEREO", color);
        s.write(32, y + 3, "MONO", color);
    }
    s
}

fn position_bar() -> Sheet {
    let mut s = Sheet::new(307, 10, BODY);
    s.bevel([0, 2, 248, 6], SCREEN, DARK, LIGHT);
    for (x, held) in [(248, false), (278, true)] {
        s.button([x, 0, 29, 10], held);
        for line in [11, 14, 17] {
            s.fill(x + line, 2, 1, 6, INK);
        }
    }
    s
}

fn toggles() -> Sheet {
    let mut s = Sheet::new(92, 85, BODY);
    for on in [false, true] {
        for held in [false, true] {
            let nudge = i32::from(held);
            let light = if on { GLOW } else { DIM };

            let y = 30 * i32::from(on) + 15 * nudge;
            s.button([28, y, 47, 15], held);
            s.fill(31 + nudge, y + 5 + nudge, 3, 4, light);
            s.write(37 + nudge, y + 5 + nudge, "SHUFFLE", INK);
            s.button([0, y, 28, 15], held);
            s.fill(3 + nudge, y + 5 + nudge, 3, 4, light);
            s.write(9 + nudge, y + 5 + nudge, "REP", INK);

            let y = 61 + 12 * i32::from(on);
            for (i, label) in ["EQ", "PL"].iter().enumerate() {
                let x = 46 * nudge + 23 * i as i32;
                s.button([x, y, 23, 12], held);
                s.fill(x + 3 + nudge, y + 4 + nudge, 3, 4, light);
                s.write(x + 9 + nudge, y + 4 + nudge, label, INK);
            }
        }
    }
    s
}

/// Volume or balance: 28 backgrounds that warm up, then the knob twice.
/// The balance track starts 9 pixels in, which is how the format has it.
fn slider(left: i32, width: i32) -> Sheet {
    let mut s = Sheet::new(68, 433, BODY);
    for step in 0..28 {
        let color = mix(DIM, ACCENT, step, 27);
        s.bevel([left, step * 15 + 3, width, 7], color, DARK, LIGHT);
    }
    for (x, held) in [(15, false), (0, true)] {
        s.button([x, 422, 14, 11], held);
        for line in [5, 7] {
            s.fill(x + line, 424, 1, 7, INK);
        }
    }
    s
}

fn equalizer_window() -> Sheet {
    let mut s = Sheet::new(275, 315, BODY);
    s.bevel([0, 0, 275, 116], BODY, LIGHT, DARK);
    s.bevel([84, 16, 117, 21], SCREEN, DARK, LIGHT);
    for (y, label) in [(41, "+12 DB"), (67, "0 DB"), (92, "-12 DB")] {
        s.write(72 - label.len() as i32 * 5, y, label, FACE);
        s.fill(74, y + 2, 185, 1, LIGHT);
        s.fill(17, y + 2, 22, 1, LIGHT);
    }
    s.write(14, 105, "PREAMP", FACE);
    for (i, name) in [
        "60", "170", "310", "600", "1K", "3K", "6K", "12K", "14K", "16K",
    ]
    .iter()
    .enumerate()
    {
        let middle = 78 + 18 * i as i32 + 7;
        s.write(middle - name.len() as i32 * 5 / 2, 105, name, FACE);
    }

    // The close button on its own, normal and held.
    let close = ["#...#", ".#.#.", "..#..", ".#.#.", "#...#"];
    let shade = ["#####", ".....", ".....", ".....", "....."];
    for (y, held) in [(116, false), (125, true)] {
        s.button([0, y, 9, 9], held);
        s.pattern(2, y + 2, &close, INK);
    }
    // The title bar, for a window with and without focus.
    for (y, stripe, ink) in [(134, ACCENT, [240, 244, 255]), (149, LIGHT, FACE)] {
        s.bevel([0, y, 275, 14], DARK, LIGHT, INK);
        for x in [6, 172] {
            let w = if x == 6 { 96 } else { 76 };
            s.fill(x, y + 5, w, 1, stripe);
            s.fill(x, y + 8, w, 1, stripe);
        }
        s.write(114, y + 5, "EQUALIZER", ink);
        for (x, icon) in [(254, &shade), (264, &close)] {
            s.button([x, y + 3, 9, 9], false);
            s.pattern(x + 2, y + 5, icon, INK);
        }
    }

    // ON and AUTO: off, on, off and held, on and held.
    for (i, (on, held)) in [(false, false), (true, false), (false, true), (true, true)]
        .into_iter()
        .enumerate()
    {
        let x = 10 + 59 * i as i32;
        let nudge = i32::from(held);
        let light = if on { GLOW } else { DIM };
        for (x, w, label) in [(x, 26, "ON"), (x + 26, 32, "AUTO")] {
            s.button([x, 119, w, 12], held);
            s.fill(x + 3 + nudge, 123 + nudge, 3, 4, light);
            s.write(x + 9 + nudge, 123 + nudge, label, INK);
        }
    }
    for (y, held) in [(164, false), (176, true)] {
        s.button([224, y, 44, 12], held);
        s.write(224 + 5 + i32::from(held), y + 4, "PRESETS", INK);
        s.button([0, y, 11, 11], held);
        s.fill(2, y + 4, 7, 1, INK);
        s.fill(2, y + 6, 7, 1, INK);
    }

    // 28 slider backgrounds, from a full cut to a full boost.
    for step in 0..28 {
        let (x, y) = (13 + step % 14 * 15, 164 + step / 14 * 65);
        s.fill(x, y, 14, 63, BODY);
        s.bevel([x + 4, y, 6, 63], mix(DIM, ACCENT, step, 27), DARK, LIGHT);
    }

    // The graph: its background, the colors of the curve, the preamp line.
    s.fill(0, 294, 113, 19, SCREEN);
    for x in (2..113).step_by(12) {
        s.fill(x, 294, 1, 19, DARK);
    }
    s.fill(0, 303, 113, 1, DARK);
    for y in 0..19 {
        s.dot(115, 294 + y, mix(ACCENT, GLOW, y, 18));
    }
    s.fill(0, 314, 113, 1, DIM);
    s
}

fn playlist_window() -> Sheet {
    let mut s = Sheet::new(280, 186, BODY);
    let close = ["#...#", ".#.#.", "..#..", ".#.#.", "#...#"];
    let shade = ["#####", ".....", ".....", ".....", "....."];
    let unshade = ["#####", "#...#", "#...#", "#...#", "#####"];

    // The title bar in pieces: left corner, name, repeated part, right corner.
    for (y, stripe, ink) in [(0, ACCENT, [240, 244, 255]), (21, LIGHT, FACE)] {
        for (x, w) in [(0, 25), (26, 100), (127, 25), (153, 25)] {
            s.fill(x, y, w, 20, BODY);
            s.fill(x, y, w, 14, DARK);
            s.fill(x, y, w, 1, LIGHT);
            s.fill(x, y + 13, w, 1, INK);
            s.fill(x, y + 5, w, 1, stripe);
            s.fill(x, y + 8, w, 1, stripe);
            s.fill(x, y + 19, w, 1, DARK);
        }
        s.fill(0, y, 6, 14, DARK);
        s.fill(0, y, 1, 20, LIGHT);
        s.fill(26 + 25, y + 4, 50, 7, DARK);
        s.write(26 + 30, y + 5, "PLAYLIST", ink);
        s.fill(153, y + 4, 25, 6, DARK);
        s.fill(177, y, 1, 20, DARK);
        for (x, icon) in [(157, &shade), (167, &close)] {
            s.button([x, y + 3, 9, 9], false);
            s.pattern(x + 2, y + 5, icon, INK);
        }
        s.fill(0, y + 19, 12, 1, BODY);
        s.fill(166, y + 19, 11, 1, BODY);
    }

    // The sides, and the scroll bar knob.
    s.fill(0, 42, 1, 29, LIGHT);
    s.fill(11, 42, 1, 29, DARK);
    s.fill(31, 42, 1, 29, LIGHT);
    s.fill(35, 42, 10, 29, SCREEN);
    s.fill(35, 42, 1, 29, DARK);
    s.fill(44, 42, 1, 29, LIGHT);
    s.fill(50, 42, 1, 29, DARK);
    for (x, held) in [(52, false), (61, true)] {
        s.button([x, 53, 8, 18], held);
        for y in [60, 62, 64] {
            s.fill(x + 2, y, 4, 1, INK);
        }
    }
    // Held buttons: close, roll up, roll down.
    for (x, icon) in [(52, &close), (62, &shade), (150, &unshade)] {
        s.button([x, 42, 9, 9], true);
        s.pattern(x + 2, 44, icon, INK);
    }

    // The rolled-up window: left end, middle, right end.
    for (x, y, w) in [(72, 42, 25), (72, 57, 25), (99, 42, 50), (99, 57, 50)] {
        s.fill(x, y, w, 14, SCREEN);
        s.fill(x, y, w, 1, LIGHT);
        s.fill(x, y + 13, w, 1, DARK);
    }
    s.fill(72, 42, 1, 14, LIGHT);
    for (y, face) in [(42, DARK), (57, BODY)] {
        s.fill(99 + 27, y + 1, 23, 12, face);
        for (x, icon) in [(128, &unshade), (138, &close)] {
            s.button([x, y + 3, 9, 9], false);
            s.pattern(x + 2, y + 5, icon, INK);
        }
    }

    // The bottom: menu buttons on the left, times and controls on the right.
    s.fill(0, 72, 125, 38, BODY);
    s.fill(126, 72, 150, 38, BODY);
    s.fill(0, 72, 1, 38, LIGHT);
    s.fill(0, 109, 125, 1, DARK);
    s.fill(126, 109, 150, 1, DARK);
    s.fill(275, 72, 1, 38, DARK);
    s.fill(12, 72, 113, 1, LIGHT);
    s.fill(126, 72, 130, 1, LIGHT);
    for (i, label) in ["ADD", "REM", "SEL", "MISC"].iter().enumerate() {
        let x = 14 + 29 * i as i32;
        s.button([x, 80, 22, 18], false);
        s.write(x + 11 - label.len() as i32 * 5 / 2, 87, label, INK);
    }
    s.button([126 + 106, 80, 22, 18], false);
    s.write(126 + 107, 87, "LIST", INK);
    s.bevel([126 + 5, 80, 96, 11], SCREEN, DARK, LIGHT);
    s.bevel([126 + 64, 93, 34, 10], SCREEN, DARK, LIGHT);
    s.fill(126 + 83, 96, 2, 1, GLOW);
    s.fill(126 + 83, 99, 2, 1, GLOW);
    for (i, icon) in SMALL_BUTTONS.iter().enumerate() {
        s.pattern(126 + 6 + 10 * i as i32, 96, icon, FACE);
    }
    for (y, icon) in [
        (74, ["...#...", "..###..", ".#####."]),
        (80, [".#####.", "..###..", "...#..."]),
    ] {
        s.pattern(126 + 135, y + 1, &icon, FACE);
    }
    for i in 0..4 {
        for j in 0..=i {
            s.fill(126 + 145 - j * 3, 95 + i * 3, 2, 2, LIGHT);
        }
    }
    s
}

fn font() -> Sheet {
    const ROWS: [&str; 3] = [
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ\"@",
        "0123456789….:()-'!_+\\/[]^&%,=$#",
        "ÅÖÄ?*",
    ];
    let mut s = Sheet::new(155, 18, SCREEN);
    for (row, letters) in ROWS.iter().enumerate() {
        s.write(0, row as i32 * 6, letters, GLOW);
    }
    s
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut zip = ZipWriter::new(File::create("assets/default.wsz")?);
    for (name, sheet) in [
        ("main", main_window()),
        ("titlebar", title_bar()),
        ("cbuttons", transport_buttons()),
        ("numbers", numbers()),
        ("playpaus", play_state()),
        ("monoster", mono_stereo()),
        ("posbar", position_bar()),
        ("shufrep", toggles()),
        ("text", font()),
        ("volume", slider(0, 68)),
        ("balance", slider(9, 38)),
        ("eqmain", equalizer_window()),
        ("pledit", playlist_window()),
    ] {
        let mut bmp = Cursor::new(Vec::new());
        sheet.0.write_to(&mut bmp, ImageFormat::Bmp)?;
        zip.start_file(format!("{name}.bmp"), SimpleFileOptions::default())?;
        zip.write_all(bmp.get_ref())?;
    }
    zip.start_file("pledit.txt", SimpleFileOptions::default())?;
    let html = |c: Color| format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]);
    write!(
        zip,
        "[Text]\r\nNormal={}\r\nCurrent={}\r\nNormalBG={}\r\nSelectedBG={}\r\n",
        html(GLOW),
        html(ACCENT),
        html(SCREEN),
        html([30, 62, 74]),
    )?;
    zip.start_file("viscolor.txt", SimpleFileOptions::default())?;
    let mix = |from: Color, to: Color, part: f32| -> Color {
        std::array::from_fn(|i| {
            (f32::from(from[i]) + (f32::from(to[i]) - f32::from(from[i])) * part) as u8
        })
    };
    let mut colors = vec![SCREEN, mix(SCREEN, GLOW, 0.12)];
    colors.extend((0..16).map(|row| mix(ACCENT, GLOW, (row as f32 / 9.0).min(1.0))));
    colors.extend((0..5).map(|step| mix(GLOW, ACCENT, step as f32 / 4.0)));
    colors.push([226, 232, 244]);
    for [r, g, b] in colors {
        write!(zip, "{r},{g},{b},\r\n")?;
    }
    zip.finish()?;
    println!("Saved assets/default.wsz");
    Ok(())
}
