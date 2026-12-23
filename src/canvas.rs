//! Drawing at the full sharpness of the screen, for the windows that are not
//! made of skin pixels: the visualizer and the library.

use crate::{
    fonts::{Fonts, TextScale},
    frame::blend,
    skin::{ListColors, Picture},
    ui::Area,
};

/// The pixels of a window, and what is needed to draw on them.
pub struct Canvas<'a> {
    pub pixels: &'a mut [u32],
    pub width: i32,
    pub height: i32,
    /// 2.0 on a high-resolution screen where everything is twice as big.
    pub zoom: f32,
    pub fonts: &'a mut Fonts,
    pub colors: &'a ListColors,
}

#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Center,
    Right,
}

impl Canvas<'_> {
    /// A length that grows with the zoom.
    pub fn size(&self, length: i32) -> i32 {
        zoomed(length, self.zoom)
    }

    /// The skin's text color, mixed with the background.
    pub fn faded(&self, strength: f32) -> u32 {
        blend(self.colors.background, self.colors.normal, strength)
    }

    pub fn fill(&mut self, [x, y, w, h]: Area, color: u32) {
        let (left, right) = (x.clamp(0, self.width), (x + w).clamp(0, self.width));
        for row in y.max(0)..(y + h).min(self.height) {
            let start = (row * self.width) as usize;
            if left < right {
                self.pixels[start + left as usize..start + right as usize].fill(color);
            }
        }
    }

    /// Copies a picture in, pixel for pixel.
    pub fn picture(&mut self, picture: &Picture, (left, top): (i32, i32)) {
        for (row, line) in (top..).zip(picture.pixels.chunks_exact(picture.width as usize)) {
            for (col, &color) in (left..).zip(line) {
                if (0..self.width).contains(&col) && (0..self.height).contains(&row) {
                    self.pixels[(row * self.width + col) as usize] = color;
                }
            }
        }
    }

    /// Draws a five-pointed star. Not every font has one.
    fn star(&mut self, (x, y): (f32, f32), size: f32, color: u32) {
        // Ten corners, alternating between the points and the dents.
        let corners: [(f32, f32); 10] = std::array::from_fn(|i| {
            let angle = i as f32 * std::f32::consts::PI / 5.0;
            let far = if i % 2 == 0 { size } else { size * 0.45 };
            (x + far * angle.sin(), y - far * angle.cos())
        });
        // A point is inside if a line from it to the right crosses the
        // outline an odd number of times.
        let is_inside = |px: f32, py: f32| {
            let next = corners.iter().cycle().skip(1);
            let crossings = corners.iter().zip(next).filter(|&(&(ax, ay), &(bx, by))| {
                (ay > py) != (by > py) && px < ax + (py - ay) / (by - ay) * (bx - ax)
            });
            crossings.count() % 2 == 1
        };
        let range = |middle: f32, end: i32| {
            let (from, to) = ((middle - size) as i32 - 1, (middle + size) as i32 + 2);
            from.max(0)..to.min(end)
        };
        for row in range(y, self.height) {
            for column in range(x, self.width) {
                // Look at 16 places in each pixel, for smooth edges.
                let part = |i: i32| (i as f32 + 0.5) / 4.0;
                let places = (0..16).map(|i| (part(i % 4), part(i / 4)));
                let hits = places
                    .filter(|(dx, dy)| is_inside(column as f32 + dx, row as f32 + dy))
                    .count();
                if hits > 0 {
                    let pixel = &mut self.pixels[(row * self.width + column) as usize];
                    *pixel = blend(*pixel, color, hits as f32 / 16.0);
                }
            }
        }
    }

    /// Writes text at a point, for the marks along a graph.
    pub fn write(&mut self, text: &str, x: i32, y: i32, align: Align) {
        let size = self.text_size(1.2);
        let width = self.fonts.width(text, size);
        let left = match align {
            Align::Left => x as f32,
            Align::Center => x as f32 - width / 2.0,
            Align::Right => x as f32 - width,
        };
        let everything = [0, 0, self.width, self.height];
        self.letters(text, left, y as f32, size, self.faded(0.65), everything);
    }

    /// Writes a line of text in an area, shortened with "…" if necessary.
    pub fn text(&mut self, text: &str, area: Area, align: Align, color: u32) {
        let [x, y, w, h] = area;
        let size = self.text_size(1.4);
        let text = self.fonts.fit(text, w as f32, size);
        let space = match align {
            Align::Left => 0.0,
            Align::Center => (w as f32 - self.fonts.width(&text, size)) / 2.0,
            Align::Right => w as f32 - self.fonts.width(&text, size),
        };
        let middle = y as f32 + h as f32 / 2.0;
        self.letters(&text, x as f32 + space, middle, size, color, area);
    }

    fn text_size(&self, size: f32) -> TextScale {
        TextScale::new(self.zoom * size, self.zoom * size)
    }

    fn letters(
        &mut self,
        text: &str,
        left: f32,
        middle: f32,
        size: TextScale,
        color: u32,
        [x, y, w, h]: Area,
    ) {
        let columns = x.max(0)..(x + w).min(self.width);
        let rows = y.max(0)..(y + h).min(self.height);
        let (pixels, width) = (&mut self.pixels, self.width);
        self.fonts
            .draw(text, left, middle, size, |px, py, strength| {
                if columns.contains(&px) && rows.contains(&py) {
                    let pixel = &mut pixels[(py * width + px) as usize];
                    *pixel = blend(*pixel, color, strength);
                }
            });
    }
}

/// Draws five stars next to each other. The first `count` are bright.
pub fn stars(canvas: &mut Canvas, [x, y, w, h]: Area, count: u8, bright: u32, dark: u32) {
    let step = w as f32 / 5.0;
    let size = (step * 0.46).min(h as f32 * 0.42);
    for i in 0..5 {
        let middle = (
            x as f32 + step * (i as f32 + 0.5),
            y as f32 + h as f32 / 2.0,
        );
        let color = if i < count { bright } else { dark };
        canvas.star(middle, size, color);
    }
}

pub fn zoomed(length: i32, zoom: f32) -> i32 {
    (length as f32 * zoom).round() as i32
}
