//! Loading `.wsz` skins and copying pictures ("sprites") out of them.
//!
//! A `.wsz` file is a ZIP archive of BMP pictures. Each picture is a "sheet"
//! that packs many small sprites together: `cbuttons.bmp`, for example, holds
//! every transport button, both normal and pressed. The position of each
//! sprite inside its sheet is the same for every skin ever made, which is
//! why any skin works in any player that knows the coordinates.

use std::{
    error::Error,
    io::{Cursor, Read, Seek},
    path::Path,
};

use zip::ZipArchive;

/// The skin that ships inside the program (made by `examples/make_skin.rs`).
const DEFAULT_SKIN: &[u8] = include_bytes!("../assets/default.wsz");

/// No real skin sheet comes close to this. It stops a broken or hostile
/// archive from expanding until memory runs out.
const MAX_SHEET_BYTES: u64 = 16 * 1024 * 1024;

/// A picture in memory: one `u32` per pixel, laid out as `0x00RRGGBB`.
#[derive(Clone, PartialEq)]
pub struct Picture {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
}

/// Where a sprite sits inside its sheet.
#[derive(Clone, Copy)]
pub struct Sprite {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Shorthand, because the drawing code mentions a lot of sprites.
pub const fn sprite(x: i32, y: i32, w: i32, h: i32) -> Sprite {
    Sprite { x, y, w, h }
}

impl Picture {
    pub fn new(width: i32, height: i32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; (width * height) as usize],
        }
    }

    /// Copies one sprite from `sheet` to position (`to_x`, `to_y`).
    ///
    /// Many skins have sheets that are smaller than they should be, so any
    /// pixel outside either picture is skipped.
    pub fn draw(&mut self, sheet: &Picture, from: Sprite, to_x: i32, to_y: i32) {
        // The part of each row that lies inside both pictures.
        let first = 0.max(-from.x).max(-to_x);
        let last = from.w.min(sheet.width - from.x).min(self.width - to_x);
        if first >= last {
            return;
        }
        for row in 0..from.h {
            let (sy, dy) = (from.y + row, to_y + row);
            if (0..sheet.height).contains(&sy) && (0..self.height).contains(&dy) {
                let source = (sy * sheet.width + from.x + first) as usize;
                let target = (dy * self.width + to_x + first) as usize;
                let length = (last - first) as usize;
                self.pixels[target..target + length]
                    .copy_from_slice(&sheet.pixels[source..source + length]);
            }
        }
    }

    /// Copies a picture of the same width in at a certain height.
    pub fn stack(&mut self, other: &Picture, top: i32) {
        self.draw(other, sprite(0, 0, other.width, other.height), 0, top);
    }

    /// Fills an area with one color.
    pub fn fill(&mut self, [x, y, w, h]: [i32; 4], color: u32) {
        for row in y.max(0)..(y + h).min(self.height) {
            for col in x.max(0)..(x + w).min(self.width) {
                self.pixels[(row * self.width + col) as usize] = color;
            }
        }
    }

    /// A smaller or larger copy that fits in this space, in the same shape.
    pub fn fitted(&self, width: i32, height: i32) -> Self {
        let scale = f64::min(
            f64::from(width) / f64::from(self.width),
            f64::from(height) / f64::from(self.height),
        );
        let size = |length: i32| (f64::from(length) * scale).round().max(1.0) as u32;
        let bytes = self.pixels.iter().flat_map(|pixel| {
            let [_, r, g, b] = pixel.to_be_bytes();
            [r, g, b]
        });
        let image =
            image::RgbImage::from_raw(self.width as u32, self.height as u32, bytes.collect());
        let image = image.expect("three bytes per pixel");
        let filter = image::imageops::FilterType::Triangle;
        let (width, height) = (size(self.width), size(self.height));
        Self::from_rgb(&image::imageops::resize(&image, width, height, filter))
    }

    pub fn from_image_file(bytes: &[u8]) -> Option<Self> {
        let rgb = image::load_from_memory(bytes).ok()?.to_rgb8();
        Some(Self::from_rgb(&rgb))
    }

    fn from_rgb(rgb: &image::RgbImage) -> Self {
        Self {
            width: rgb.width() as i32,
            height: rgb.height() as i32,
            pixels: rgb
                .pixels()
                .map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]]))
                .collect(),
        }
    }
}

/// The colors of the song list. Skins set them in a text file, `pledit.txt`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ListColors {
    pub normal: u32,
    pub current: u32,
    pub background: u32,
    pub selected_background: u32,
}

impl ListColors {
    const DEFAULT: Self = Self {
        normal: 0x00ff00,
        current: 0xffffff,
        background: 0x000000,
        selected_background: 0x0000c6,
    };

    /// Reads lines such as `NormalBG=#000000`. Anything odd is skipped.
    fn parse(text: &str) -> Self {
        let mut colors = Self::DEFAULT;
        for line in text.lines() {
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            let digits: String = value
                .trim()
                .trim_start_matches('#')
                .chars()
                .take(6)
                .collect();
            let Ok(color) = u32::from_str_radix(&digits, 16) else {
                continue;
            };
            match name.trim().to_ascii_lowercase().as_str() {
                "normal" => colors.normal = color,
                "current" => colors.current = color,
                "normalbg" => colors.background = color,
                "selectedbg" => colors.selected_background = color,
                _ => {}
            }
        }
        colors
    }
}

/// The colors of the small visualizer, from `viscolor.txt`: background, dots,
/// 16 for the bars from top to bottom, 5 for the oscilloscope and 1 for the
/// peaks. These are the ones Winamp uses when a skin has none.
const VISUALIZER_COLORS: [u32; 24] = [
    0x000000, 0x182129, 0xef3110, 0xce2910, 0xd65a00, 0xd66600, 0xd67300, 0xc67b08, 0xdea518,
    0xd6b521, 0xbdde29, 0x94de21, 0x29ce10, 0x32be10, 0x39b510, 0x319c08, 0x299400, 0x188408,
    0xffffff, 0xd6d6de, 0xb5bdbd, 0xa0aaaf, 0x949ca5, 0x969696,
];

/// Reads lines such as `24,33,41, // color 1 = dots`.
fn parse_visualizer_colors(text: &str) -> [u32; 24] {
    let mut colors = VISUALIZER_COLORS;
    let lines = text.lines().filter_map(|line| {
        let line = line.split("//").next()?;
        let mut parts = line.split(',').map(|part| part.trim().parse::<u8>());
        let mut part = || parts.next()?.ok();
        Some(u32::from_be_bytes([0, part()?, part()?, part()?]))
    });
    for (color, line) in colors.iter_mut().zip(lines) {
        *color = line;
    }
    colors
}

/// The sheets that the windows need.
pub struct Skin {
    pub main: Picture,
    pub titlebar: Picture,
    pub cbuttons: Picture,
    pub numbers: Picture,
    /// True when `numbers` came from `nums_ex.bmp`, a later variant of the
    /// sheet that stores its minus sign as a full-size digit.
    pub numbers_extended: bool,
    pub playpaus: Picture,
    pub monoster: Picture,
    pub posbar: Picture,
    pub shufrep: Picture,
    pub text: Picture,
    pub volume: Picture,
    pub balance: Picture,
    /// The equalizer window.
    pub eqmain: Picture,
    /// The playlist window ("playlist editor").
    pub pledit: Picture,
    pub list_colors: ListColors,
    pub visualizer_colors: [u32; 24],
}

impl Skin {
    pub fn built_in() -> Self {
        let mut archive =
            ZipArchive::new(Cursor::new(DEFAULT_SKIN)).expect("the built-in skin is a valid ZIP");
        Self::from_archive(&mut archive, None).expect("the built-in skin is complete")
    }

    pub fn load(path: &Path) -> Result<Self, Box<dyn Error>> {
        let mut archive = ZipArchive::new(std::fs::File::open(path)?)?;
        if read_sheet(&mut archive, "main").is_none() {
            return Err("this file has no main.bmp, so it is not a classic skin".into());
        }
        // Winamp takes any sheet that a skin leaves out from its own default
        // skin, and plenty of skins rely on that.
        Self::from_archive(&mut archive, Some(Self::built_in()))
    }

    fn from_archive<R: Read + Seek>(
        archive: &mut ZipArchive<R>,
        fallback: Option<Self>,
    ) -> Result<Self, Box<dyn Error>> {
        // For each sheet: use the one in the archive, or else the fallback's.
        macro_rules! sheet {
            ($name:ident) => {
                match (read_sheet(archive, stringify!($name)), &fallback) {
                    (Some(picture), _) => picture,
                    (None, Some(skin)) => skin.$name.clone(),
                    (None, None) => {
                        return Err(concat!("missing ", stringify!($name), ".bmp").into())
                    }
                }
            };
        }

        let extended = read_sheet(archive, "nums_ex");
        let volume = sheet!(volume);
        Ok(Self {
            main: sheet!(main),
            titlebar: sheet!(titlebar),
            cbuttons: sheet!(cbuttons),
            numbers_extended: extended.is_some(),
            numbers: match extended {
                Some(picture) => picture,
                None => sheet!(numbers),
            },
            playpaus: sheet!(playpaus),
            monoster: sheet!(monoster),
            posbar: sheet!(posbar),
            shufrep: sheet!(shufrep),
            text: sheet!(text),
            // Older skins have no balance sheet and reuse the volume one.
            balance: read_sheet(archive, "balance").unwrap_or_else(|| volume.clone()),
            volume,
            eqmain: sheet!(eqmain),
            pledit: sheet!(pledit),
            list_colors: match read_file(archive, &["pledit.txt"]) {
                Some(bytes) => ListColors::parse(&String::from_utf8_lossy(&bytes)),
                None => ListColors::DEFAULT,
            },
            visualizer_colors: match read_file(archive, &["viscolor.txt"]) {
                Some(bytes) => parse_visualizer_colors(&String::from_utf8_lossy(&bytes)),
                None => VISUALIZER_COLORS,
            },
        })
    }
}

fn read_sheet<R: Read + Seek>(archive: &mut ZipArchive<R>, name: &str) -> Option<Picture> {
    let bytes = read_file(archive, &[&format!("{name}.bmp"), &format!("{name}.png")])?;
    Picture::from_image_file(&bytes)
}

/// Reads the file that has one of these names.
///
/// Skins were made on Windows, where `MAIN.BMP` and `main.bmp` are the same
/// file, and some were zipped with a folder around them. So only the last
/// part of the path is compared, ignoring case.
fn read_file<R: Read + Seek>(archive: &mut ZipArchive<R>, names: &[&str]) -> Option<Vec<u8>> {
    let index = (0..archive.len()).rev().find(|&i| {
        let Some(Ok(path)) = archive.name_for_index(i) else {
            return false;
        };
        let file = path.rsplit(['/', '\\']).next().unwrap_or(&path);
        names.iter().any(|name| file.eq_ignore_ascii_case(name))
    })?;

    let mut bytes = Vec::new();
    archive
        .by_index(index)
        .ok()?
        .take(MAX_SHEET_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn built_in_skin_has_a_full_size_main_window() {
        let skin = Skin::built_in();
        assert_eq!((skin.main.width, skin.main.height), (275, 116));
    }

    #[test]
    fn reads_list_colors() {
        let colors = ListColors::parse(
            "[Text]\r\nNormal=#ABCDEF\r\ncurrent = 010203\r\nNormalBG=#1234567\r\nFont=Arial",
        );
        assert_eq!(colors.normal, 0xabcdef);
        assert_eq!(colors.current, 0x010203);
        assert_eq!(colors.background, 0x123456);
        assert_eq!(
            colors.selected_background,
            ListColors::DEFAULT.selected_background
        );
    }

    #[test]
    fn drawing_outside_either_picture_is_ignored() {
        let mut canvas = Picture::new(4, 4);
        let mut sheet = Picture::new(2, 2);
        sheet.pixels.fill(7);
        canvas.draw(&sheet, sprite(0, 0, 10, 10), 3, 3);
        canvas.draw(&sheet, sprite(-5, -5, 3, 3), -2, -2);
        assert_eq!(canvas.pixels.iter().filter(|&&p| p == 7).count(), 1);
    }

    #[test]
    fn finds_sheets_in_folders_with_odd_capitals() {
        let mut bmp = Cursor::new(Vec::new());
        image::RgbImage::from_pixel(3, 2, image::Rgb([1, 2, 3]))
            .write_to(&mut bmp, image::ImageFormat::Bmp)
            .unwrap();
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("My Skin/MaIn.BMP", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bmp.get_ref()).unwrap();
        let mut archive = ZipArchive::new(zip.finish().unwrap()).unwrap();

        let main = read_sheet(&mut archive, "main").unwrap();
        assert_eq!((main.width, main.height, main.pixels[0]), (3, 2, 0x010203));
        assert!(read_sheet(&mut archive, "text").is_none());
    }

    #[test]
    fn reads_the_visualizer_colors() {
        let colors = parse_visualizer_colors("1,2,3, // background\r\n// note\r\n 255 , 0,16\r\n");
        assert_eq!(colors[..2], [0x010203, 0xff0010]);
        assert_eq!(colors[2..], VISUALIZER_COLORS[2..]);
    }
}
