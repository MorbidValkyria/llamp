//! The visualizers: the small one in the main window, and the big ones in
//! a window of their own, like those of foobar2000.
//!
//! The small one is made of skin pixels. The big ones use every pixel the
//! screen has, so they draw straight into the window.

use crate::{
    analyzer::{Analyzer, BANDS, FLOOR, HISTORY, height, place_of},
    canvas::{Align, Canvas},
    frame::blend,
    skin::Picture,
    ui::Area,
};

/// What the small visualizer shows. Clicking it moves on to the next.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Small {
    Bars,
    Scope,
    Off,
}

impl Small {
    const ALL: [Self; 3] = [Self::Bars, Self::Scope, Self::Off];

    /// Its place in the list above, to remember it by.
    pub fn number(self) -> usize {
        self as usize
    }

    pub fn from_number(number: usize) -> Self {
        Self::ALL.get(number).copied().unwrap_or(Self::Bars)
    }

    pub fn next(self) -> Self {
        match self {
            Self::Bars => Self::Scope,
            Self::Scope => Self::Off,
            Self::Off => Self::Bars,
        }
    }
}

pub const SMALL_WIDTH: i32 = 76;
pub const SMALL_HEIGHT: i32 = 16;

/// Draws the small visualizer. The skin chooses its 24 colors.
pub fn draw_small(mode: Small, analyzer: &Analyzer, colors: &[u32; 24]) -> Picture {
    let mut canvas = Picture::new(SMALL_WIDTH, SMALL_HEIGHT);
    canvas.fill([0, 0, SMALL_WIDTH, SMALL_HEIGHT], colors[0]);
    for y in (1..SMALL_HEIGHT).step_by(2) {
        for x in (0..SMALL_WIDTH).step_by(2) {
            canvas.fill([x, y, 1, 1], colors[1]);
        }
    }
    let rows = |height: f32| (height * SMALL_HEIGHT as f32).round() as i32;
    match mode {
        Small::Bars => {
            for (i, bar) in analyzer.small.iter().enumerate() {
                let x = i as i32 * 4;
                for y in SMALL_HEIGHT - rows(bar.height)..SMALL_HEIGHT {
                    canvas.fill([x, y, 3, 1], colors[2 + y as usize]);
                }
                if rows(bar.peak) > 0 {
                    canvas.fill([x, SMALL_HEIGHT - rows(bar.peak), 3, 1], colors[23]);
                }
            }
        }
        Small::Scope => {
            let mut last = None;
            let wave = analyzer.wave(SMALL_WIDTH as usize, 0.013);
            for (x, [left, right]) in wave.enumerate() {
                let y = (7.5 - (left + right) * 6.0).round().clamp(0.0, 15.0) as i32;
                // Join it to the last point, so steep waves have no gaps.
                let from: i32 = last.replace(y).unwrap_or(y);
                for y in from.min(y)..=from.max(y) {
                    let from_middle = if y < 8 { 7 - y } else { y - 8 };
                    let color = colors[18 + (from_middle as usize / 2).min(4)];
                    canvas.fill([x as i32, y, 1, 1], color);
                }
            }
        }
        Small::Off => {}
    }
    canvas
}

/// What the big window shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    All,
    Spectrum,
    Spectrogram,
    Waves,
    Levels,
}

impl Mode {
    /// In the order of the keys 1 to 5.
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Spectrum,
        Self::Spectrogram,
        Self::Waves,
        Self::Levels,
    ];

    pub fn number(self) -> usize {
        self as usize
    }

    pub fn from_number(number: usize) -> Self {
        Self::ALL.get(number).copied().unwrap_or(Self::All)
    }

    pub fn next(self) -> Self {
        let here = Self::ALL.iter().position(|&mode| mode == self);
        Self::ALL[(here.unwrap_or(0) + 1) % Self::ALL.len()]
    }
}

const FREQUENCIES: [(f32, &str); 10] = [
    (20.0, "20"),
    (50.0, "50"),
    (100.0, "100"),
    (200.0, "200"),
    (500.0, "500"),
    (1000.0, "1k"),
    (2000.0, "2k"),
    (5000.0, "5k"),
    (10000.0, "10k"),
    (20000.0, "20k"),
];

impl Canvas<'_> {
    pub fn draw(&mut self, mode: Mode, analyzer: &Analyzer) {
        let everything = [0, 0, self.width, self.height];
        self.fill(everything, self.colors.background);
        let gap = self.size(8);
        let area = [
            gap,
            gap,
            (self.width - 2 * gap).max(0),
            (self.height - 2 * gap).max(0),
        ];
        match mode {
            Mode::Spectrum => self.spectrum(area, analyzer),
            Mode::Spectrogram => self.spectrogram(area, analyzer),
            Mode::Waves => self.waves(area, analyzer),
            Mode::Levels => self.levels(area, analyzer),
            Mode::All => {
                let [x, y, w, h] = area;
                let bottom = h / 5;
                let top = (h - bottom - 2 * gap).max(0) / 2;
                self.spectrum([x, y, w, top], analyzer);
                self.spectrogram([x, y + top + gap, w, top], analyzer);
                let y = y + h - bottom;
                let left = w * 11 / 20;
                self.waves([x, y, left, bottom], analyzer);
                self.levels([x + left + gap, y, w - left - gap, bottom], analyzer);
            }
        }
    }

    /// Bars for 120 notes, from 20 Hz to 20 kHz.
    fn spectrum(&mut self, [x, y, w, h]: Area, analyzer: &Analyzer) {
        let (margin, below) = (self.size(28), self.size(16));
        let [x, y, w, h] = [x + margin, y, w - margin, h - below];
        if w <= 0 || h <= 0 {
            return;
        }
        let line = self.faded(0.15);
        let from_top = |level: f32| ((1.0 - height(level)) * h as f32) as i32;
        // Leave out lines when they would sit too close together.
        let every = if h < self.size(110) { 2 } else { 1 };
        for step in (0..=(-FLOOR / 10.0) as i32).step_by(every) {
            let row = y + from_top(step as f32 * -10.0);
            self.fill([x, row, w, 1], line);
            if step % 2 == 0 && step > 0 {
                let label = format!("-{}", step * 10);
                self.write(&label, x - self.size(5), row, Align::Right);
            }
        }
        for (hertz, name) in FREQUENCIES {
            let at = x + (place_of(hertz) * w as f32) as i32;
            self.fill([at, y, 1, h], line);
            // On a narrow window, only some of the names fit.
            let is_main = matches!(name, "100" | "1k" | "10k");
            if is_main || w > self.size(300) {
                self.write(name, at, y + h + below / 2 + 1, Align::Center);
            }
        }

        let bars = analyzer.bars.len() as i32;
        let gap = i32::from(w >= bars * 3) * self.size(1);
        for (i, bar) in analyzer.bars.iter().enumerate() {
            let left = x + w * i as i32 / bars;
            let width = (x + w * (i as i32 + 1) / bars - left - gap).max(1);
            let tall = (bar.height * h as f32) as i32;
            self.fill([left, y + h - tall, width, tall], self.colors.normal);
            let peak = (bar.peak * h as f32) as i32;
            if peak > 0 {
                let thick = self.size(1).max(1);
                self.fill([left, y + h - peak, width, thick], self.colors.current);
            }
        }
    }

    /// The history of the spectrum: time runs to the right, high notes are at
    /// the top, and brighter means louder.
    fn spectrogram(&mut self, [x, y, w, h]: Area, analyzer: &Analyzer) {
        let margin = self.size(28);
        let [x, w] = [x + margin, (w - margin).min(HISTORY as i32)];
        if w <= 0 || h <= 0 {
            return;
        }
        let palette = heat_colors();
        let mut drawn: Option<(usize, usize)> = None;
        for row in 0..h {
            let band = BANDS - 1 - (row as usize * BANDS / h as usize);
            let start = ((y + row) * self.width + x) as usize;
            match drawn {
                // On a tall window a band covers several rows. Copy those.
                Some((same, from)) if same == band => {
                    self.pixels.copy_within(from..from + w as usize, start);
                }
                _ => {
                    let (old, new) = analyzer.history(band);
                    let newest_first = new.iter().rev().chain(old.iter().rev());
                    let pixels = self.pixels[start..start + w as usize].iter_mut().rev();
                    for (pixel, &level) in pixels.zip(newest_first) {
                        *pixel = palette[usize::from(level)];
                    }
                    drawn = Some((band, start));
                }
            }
        }
        for (hertz, name) in FREQUENCIES {
            if h > self.size(180) || matches!(name, "100" | "1k" | "10k") {
                let row = y + ((1.0 - place_of(hertz)) * h as f32) as i32;
                let row = row.min(y + h - self.size(5)).max(y + self.size(5));
                self.write(name, x - self.size(5), row, Align::Right);
            }
        }
    }

    /// The shape of the sound, left above right.
    fn waves(&mut self, [x, y, w, h]: Area, analyzer: &Analyzer) {
        let margin = self.size(28);
        let [x, w] = [x + margin, w - margin];
        if w <= 0 || h <= 1 {
            return;
        }
        let points: Vec<[f32; 2]> = analyzer.wave(w as usize, 0.03).collect();
        let half = h / 2;
        let line = self.faded(0.15);
        for (side, name) in ["L", "R"].into_iter().enumerate() {
            let middle = y + half * side as i32 + half / 2;
            self.fill([x, middle, w, 1], line);
            self.write(name, x - self.size(5), middle, Align::Right);
            let reach = half as f32 / 2.0 - 1.0;
            let mut last = None;
            for (i, point) in points.iter().enumerate() {
                let row = middle - (point[side].clamp(-1.0, 1.0) * reach) as i32;
                let from: i32 = last.replace(row).unwrap_or(row);
                let (top, bottom) = (from.min(row), from.max(row));
                let thick = self.size(1).max(1);
                self.fill(
                    [x + i as i32, top, 1, bottom - top + thick],
                    self.colors.normal,
                );
            }
        }
    }

    /// How loud each side is. The bar is the average, the line the peak.
    fn levels(&mut self, [x, y, w, h]: Area, analyzer: &Analyzer) {
        let (margin, below) = (self.size(28), self.size(16));
        let right = self.size(30);
        let [x, w, h] = [x + margin, w - margin - right, h - below];
        if w <= 0 || h <= 2 {
            return;
        }
        let lowest = -60.0;
        let place = |level: f32| ((1.0 - level / lowest).clamp(0.0, 1.0) * w as f32) as i32;
        let gap = self.size(4);
        let thick = ((h - gap) / 2).clamp(1, self.size(60));
        let top = y + (h - thick * 2 - gap) / 2;
        for (side, name) in ["L", "R"].into_iter().enumerate() {
            let bar = &analyzer.sides[side];
            let row = top + side as i32 * (thick + gap);
            self.write(name, x - self.size(5), row + thick / 2, Align::Right);
            self.fill([x, row, w, thick], self.faded(0.12));
            let level = |height: f32| FLOOR * (1.0 - height);
            let end = place(level(bar.height));
            self.fill([x, row, end, thick], self.colors.normal);
            // The part that is close to the limit stands out.
            let loud = place(-6.0);
            self.fill([x + loud, row, end - loud, thick], self.colors.current);
            let peak = place(level(bar.peak));
            if peak > 0 {
                let line = self.size(2).max(1);
                self.fill([x + peak - line, row, line, thick], self.colors.current);
                let text = format!("{:.1}", level(bar.peak));
                self.write(&text, x + w + self.size(4), row + thick / 2, Align::Left);
            }
        }
        let row = top + thick * 2 + gap;
        for mark in [-60.0, -40.0, -20.0, -12.0, -6.0, 0.0_f32] {
            if w > self.size(170) || matches!(mark, -60.0 | -40.0 | -20.0 | 0.0) {
                let at = x + place(mark);
                self.write(
                    &format!("{mark:.0}"),
                    at,
                    row + below / 2 + 1,
                    Align::Center,
                );
            }
        }
    }
}

/// 256 colors from black through purple and orange to pale yellow.
fn heat_colors() -> [u32; 256] {
    const STOPS: [u32; 8] = [
        0x000004, 0x280b54, 0x65156e, 0x9f2a63, 0xd44842, 0xf57d15, 0xfac127, 0xfcffa4,
    ];
    std::array::from_fn(|level| {
        // The quietest fifth is mostly noise, so it stays black.
        let at = ((level as f32 / 255.0 - 0.2) / 0.75).clamp(0.0, 0.999) * 7.0;
        let stop = at as usize;
        blend(STOPS[stop], STOPS[stop + 1], at.fract())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{analyzer::Samples, fonts::Fonts, skin::Skin};
    use std::sync::Arc;

    #[test]
    fn small_bars_use_the_colors_of_the_skin() {
        let mut analyzer = Analyzer::new(Arc::new(Samples::new()));
        analyzer.small[0].height = 0.5;
        analyzer.small[0].peak = 1.0;
        let colors = std::array::from_fn(|i| i as u32 + 100);
        let drawn = draw_small(Small::Bars, &analyzer, &colors);
        let pixel = |x: i32, y: i32| drawn.pixels[(y * SMALL_WIDTH + x) as usize];
        assert_eq!(pixel(0, 0), 123); // the peak
        assert_eq!(pixel(0, 4), 100); // nothing
        assert_eq!(pixel(0, 8), 110); // the top of the bar
        assert_eq!(pixel(2, 15), 117); // the bottom
        assert_eq!(pixel(3, 14), 100); // the gap
    }

    #[test]
    fn any_window_size_works() {
        let analyzer = Analyzer::new(Arc::new(Samples::new()));
        let colors = &Skin::built_in().list_colors;
        for (width, height) in [(1, 1), (30, 9), (40, 400), (900, 20), (5000, 30)] {
            for zoom in [1.0, 2.5] {
                for mode in Mode::ALL {
                    let mut canvas = Canvas {
                        pixels: &mut vec![0; (width * height) as usize],
                        width,
                        height,
                        zoom,
                        fonts: &mut Fonts::none(),
                        colors,
                    };
                    canvas.draw(mode, &analyzer);
                }
            }
        }
    }
}
