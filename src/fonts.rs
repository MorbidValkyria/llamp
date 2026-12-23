//! Normal, smooth text for song titles.
//!
//! We don't ship a font. Every Linux desktop has "fontconfig", which knows
//! the installed ones, so we ask its `fc-match` command. When a title has
//! letters that the main font lacks, such as Japanese, we ask again for a
//! font that has them.

use std::{collections::HashMap, fs, process::Command};

use ab_glyph::{Font, FontVec, GlyphId, PxScale, ScaleFont, point};

/// The height of the letters, in skin pixels.
const SIZE: f32 = 9.0;

/// The size of the text in real pixels. The two directions can differ a
/// little when the desktop scales windows by a fraction.
#[derive(Clone, Copy)]
pub struct TextScale {
    x: f32,
    y: f32,
}

impl TextScale {
    pub fn new(x: f32, y: f32) -> Self {
        Self {
            x: x * SIZE,
            y: y * SIZE,
        }
    }
}

pub struct Fonts {
    fonts: Vec<FontVec>,
    /// Which font to use for each letter seen so far.
    known: HashMap<char, usize>,
}

impl Fonts {
    pub fn load() -> Self {
        let mut fonts = Self::none();
        // Winamp used Arial. This finds the closest one installed.
        match find_font("Arial") {
            Some(font) => fonts.fonts.push(font),
            None => eprintln!("No font found, so titles can't be shown. Is fontconfig installed?"),
        }
        fonts
    }

    pub fn none() -> Self {
        Self {
            fonts: Vec::new(),
            known: HashMap::new(),
        }
    }

    fn font_for(&mut self, letter: char) -> usize {
        if let Some(&font) = self.known.get(&letter) {
            return font;
        }
        let has_it = |font: &FontVec| font.glyph_id(letter) != GlyphId(0);
        let found = self.fonts.iter().position(has_it).or_else(|| {
            let code = u32::from(letter);
            let font = find_font(&format!("sans-serif:charset={code:x}")).filter(has_it)?;
            self.fonts.push(font);
            Some(self.fonts.len() - 1)
        });
        // With no font for it, the main one draws its "missing" box.
        let font = found.unwrap_or(0);
        self.known.insert(letter, font);
        font
    }

    /// Calls `place` with each letter's font, shape and distance from the
    /// start of the text. Returns the width of the whole text.
    fn lay_out(
        &mut self,
        text: &str,
        size: TextScale,
        mut place: impl FnMut(&FontVec, GlyphId, PxScale, f32),
    ) -> f32 {
        if self.fonts.is_empty() {
            return 0.0;
        }
        let mut x = 0.0;
        let mut previous = None;
        for letter in text.chars().filter(|c| !c.is_control()) {
            let index = self.font_for(letter);
            let font = &self.fonts[index];
            let scale = pixel_scale(font, size);
            let scaled = font.as_scaled(scale);
            let glyph = font.glyph_id(letter);
            // Kerning: pairs like "AV" sit closer together.
            if let Some((other_font, other)) = previous
                && other_font == index
            {
                x += scaled.kern(other, glyph);
            }
            place(font, glyph, scale, x);
            x += scaled.h_advance(glyph);
            previous = Some((index, glyph));
        }
        x
    }

    pub fn width(&mut self, text: &str, size: TextScale) -> f32 {
        self.lay_out(text, size, |_, _, _, _| {})
    }

    /// Shortens the text with "…" until it fits.
    pub fn fit(&mut self, text: &str, width: f32, size: TextScale) -> String {
        if self.width(text, size) <= width {
            return text.to_owned();
        }
        let dots = self.width("…", size);
        let mut end = 0;
        let mut used = 0.0;
        for (start, letter) in text.char_indices() {
            used += self.width(letter.encode_utf8(&mut [0; 4]), size);
            if used + dots > width {
                break;
            }
            end = start + letter.len_utf8();
        }
        format!("{}…", text[..end].trim_end())
    }

    /// Calls `dot` with x, y and strength for each pixel of the text.
    pub fn draw(
        &mut self,
        text: &str,
        left: f32,
        middle: f32,
        size: TextScale,
        mut dot: impl FnMut(i32, i32, f32),
    ) {
        if self.fonts.is_empty() {
            return;
        }
        // Center the capitals of the main font, and put every letter on the
        // same line, whichever font it comes from.
        let main = &self.fonts[0];
        let capital = main
            .outline_glyph(
                main.glyph_id('H')
                    .with_scale_and_position(pixel_scale(main, size), point(0.0, 0.0)),
            )
            .map_or(size.y * 0.7, |h| h.px_bounds().height());
        let line = (middle + capital / 2.0).round();

        self.lay_out(text, size, |font, glyph, scale, x| {
            let glyph = glyph.with_scale_and_position(scale, point(left + x, line));
            if let Some(outline) = font.outline_glyph(glyph) {
                let corner = outline.px_bounds().min;
                outline.draw(|x, y, strength| {
                    dot(
                        corner.x as i32 + x as i32,
                        corner.y as i32 + y as i32,
                        strength,
                    );
                });
            }
        });
    }
}

/// ab_glyph measures a font by its line height. We want the usual "em" size.
fn pixel_scale(font: &FontVec, size: TextScale) -> PxScale {
    let ratio = font.height_unscaled() / font.units_per_em().unwrap_or(1000.0);
    PxScale {
        x: size.x * ratio,
        y: size.y * ratio,
    }
}

fn find_font(pattern: &str) -> Option<FontVec> {
    let output = Command::new("fc-match")
        .args(["-f", "%{index} %{file}", pattern])
        .output()
        .ok()?;
    let answer = String::from_utf8(output.stdout).ok()?;
    let (index, file) = answer.split_once(' ')?;
    // The upper half of the number selects a named style, which we don't use.
    let index = index.parse::<u32>().ok()? & 0xffff;
    FontVec::try_from_vec_and_index(fs::read(file).ok()?, index).ok()
}
