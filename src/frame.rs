//! One finished image of the whole window, before it is scaled up.
//!
//! The skin is made of pixels and should look that way, however large the
//! window is. Song titles are different: they are drawn with a normal font,
//! at full sharpness, after the scaling. So a frame keeps the two apart.

use crate::{
    fonts::{Fonts, TextScale},
    skin::Picture,
    ui::Area,
};

/// A line of text in a normal font. Positions are in skin pixels.
#[derive(Clone, PartialEq)]
pub struct Label {
    pub text: String,
    /// The text is centered vertically in this area, and cut off with "…"
    /// when it is too wide.
    pub area: Area,
    pub align_right: bool,
    pub color: u32,
}

/// A box in front of everything else, such as a menu.
#[derive(Clone, PartialEq)]
pub struct Popup {
    pub area: Area,
    pub background: u32,
    pub border: u32,
    /// A highlighted part.
    pub highlight: Option<(Area, u32)>,
    pub labels: Vec<Label>,
}

#[derive(Clone, PartialEq)]
pub struct Frame {
    pub picture: Picture,
    pub labels: Vec<Label>,
    pub popup: Option<Popup>,
}

/// The pixels of the real window.
struct Target<'a> {
    pixels: &'a mut [u32],
    width: usize,
    height: usize,
    /// How many real pixels one skin pixel takes up.
    scale: (f32, f32),
}

impl Frame {
    /// Paints the frame on a window of any size.
    pub fn show(&self, pixels: &mut [u32], width: usize, height: usize, fonts: &mut Fonts) {
        let (from_width, from_height) = (self.picture.width as usize, self.picture.height as usize);
        // Work out the columns once, instead of dividing for every pixel.
        let columns: Vec<usize> = (0..width).map(|x| x * from_width / width).collect();
        for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
            let start = y * from_height / height * from_width;
            for (pixel, column) in row.iter_mut().zip(&columns) {
                *pixel = self.picture.pixels[start + column];
            }
        }

        let mut target = Target {
            pixels,
            width,
            height,
            scale: (
                width as f32 / from_width as f32,
                height as f32 / from_height as f32,
            ),
        };
        for label in &self.labels {
            target.write(label, fonts);
        }
        if let Some(popup) = &self.popup {
            let [x, y, w, h] = popup.area;
            target.fill(popup.area, popup.border);
            target.fill([x + 1, y + 1, w - 2, h - 2], popup.background);
            if let Some((area, color)) = popup.highlight {
                target.fill(area, color);
            }
            for label in &popup.labels {
                target.write(label, fonts);
            }
        }
    }
}

/// Paints a small picture over a finished window, at the same scale.
pub fn overlay(
    pixels: &mut [u32],
    (width, height): (usize, usize),
    (from_width, from_height): (i32, i32),
    picture: &Picture,
    (left, top): (i32, i32),
) {
    let mut target = Target {
        pixels,
        width,
        height,
        scale: (
            width as f32 / from_width as f32,
            height as f32 / from_height as f32,
        ),
    };
    for (y, row) in (top..).zip(picture.pixels.chunks_exact(picture.width as usize)) {
        for (x, color) in (left..).zip(row) {
            target.fill([x, y, 1, 1], *color);
        }
    }
}

impl Target<'_> {
    fn fill(&mut self, [x, y, w, h]: Area, color: u32) {
        let left = ((x as f32 * self.scale.0).round() as usize).min(self.width);
        let right = (((x + w) as f32 * self.scale.0).round() as usize).min(self.width);
        let top = ((y as f32 * self.scale.1).round() as usize).min(self.height);
        let bottom = (((y + h) as f32 * self.scale.1).round() as usize).min(self.height);
        for row in top..bottom {
            self.pixels[row * self.width + left..row * self.width + right].fill(color);
        }
    }

    fn write(&mut self, label: &Label, fonts: &mut Fonts) {
        let (sx, sy) = self.scale;
        let [x, y, w, h] = label.area;
        let size = TextScale::new(sx, sy);
        let text = fonts.fit(&label.text, w as f32 * sx, size);
        let left = if label.align_right {
            (x + w) as f32 * sx - fonts.width(&text, size)
        } else {
            x as f32 * sx
        };
        let (width, height) = (self.width, self.height);
        let middle = (y as f32 + h as f32 / 2.0) * sy;
        fonts.draw(&text, left, middle, size, |px, py, strength| {
            if (0..width as i32).contains(&px) && (0..height as i32).contains(&py) {
                let pixel = &mut self.pixels[py as usize * width + px as usize];
                *pixel = blend(*pixel, label.color, strength);
            }
        });
    }
}

/// Mixes two colors. A strength of 0.0 keeps `under`, 1.0 gives `over`.
pub fn blend(under: u32, over: u32, strength: f32) -> u32 {
    let strength = strength.clamp(0.0, 1.0);
    [16, 8, 0].into_iter().fold(0, |color, shift| {
        let from = (under >> shift & 0xff) as f32;
        let to = (over >> shift & 0xff) as f32;
        color | ((from + (to - from) * strength).round() as u32) << shift
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blending_mixes_each_color() {
        assert_eq!(blend(0x000000, 0xff8000, 1.0), 0xff8000);
        assert_eq!(blend(0x102030, 0xffffff, 0.0), 0x102030);
        assert_eq!(blend(0x000000, 0xfe00fe, 0.5), 0x7f007f);
    }

    #[test]
    fn a_popup_past_the_edge_is_cut_off() {
        let frame = Frame {
            picture: Picture::new(4, 4),
            labels: Vec::new(),
            popup: Some(Popup {
                area: [2, 2, 10, 10],
                background: 1,
                border: 2,
                highlight: None,
                labels: Vec::new(),
            }),
        };
        let mut pixels = vec![9; 64];
        frame.show(&mut pixels, 8, 8, &mut Fonts::none());
        assert_eq!(pixels[0], 0);
        assert_eq!(pixels[63], 1);
    }
}
