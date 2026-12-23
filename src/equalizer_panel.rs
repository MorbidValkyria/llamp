//! The equalizer window: positions and drawing.

use crate::{
    equalizer::{BANDS, MAX_GAIN, Settings},
    skin::{Picture, Skin, sprite},
    ui::{Area, Control, HEIGHT, SHADE_HEIGHT, WIDTH, find_control},
};

const SLIDER_TOP: i32 = 38;
const SLIDER_HEIGHT: i32 = 63;
const KNOB: i32 = 11;
const TITLE_AREAS: [(Control, Area); 2] = [
    (Control::EqShade, [254, 3, 9, 9]),
    (Control::EqClose, [264, 3, 9, 9]),
];

fn band_x(band: usize) -> i32 {
    78 + 18 * band as i32
}

pub fn height(shaded: bool) -> i32 {
    if shaded { SHADE_HEIGHT } else { HEIGHT }
}

pub fn control_at(x: f64, y: f64, shaded: bool) -> Option<Control> {
    if let Some(control) = find_control(&TITLE_AREAS, x, y) {
        return Some(control);
    }
    if shaded {
        return None;
    }
    let mut areas = vec![
        (Control::EqOn, [14, 18, 26, 12]),
        (Control::EqAuto, [40, 18, 32, 12]),
        (Control::EqPresets, [217, 18, 44, 12]),
        (Control::EqPreamp, [21, SLIDER_TOP, 14, SLIDER_HEIGHT]),
    ];
    for band in 0..BANDS {
        areas.push((
            Control::EqBand(band),
            [band_x(band), SLIDER_TOP, 14, SLIDER_HEIGHT],
        ));
    }
    find_control(&areas, x, y)
}

/// Turns a mouse height into decibels. Close to the middle counts as zero.
pub fn slider_gain(y: f64) -> f32 {
    let travel = f64::from(SLIDER_HEIGHT - 1 - KNOB);
    let down = (y - f64::from(SLIDER_TOP) - f64::from(KNOB) / 2.0) / travel;
    let gain = (1.0 - 2.0 * down.clamp(0.0, 1.0)) as f32 * MAX_GAIN;
    if gain.abs() < 0.6 { 0.0 } else { gain }
}

pub fn draw(skin: &Skin, focused: bool, pressed: Option<Control>, settings: &Settings) -> Picture {
    let sheet = &skin.eqmain;
    let mut canvas = Picture::new(WIDTH, HEIGHT);
    canvas.draw(sheet, sprite(0, 0, WIDTH, HEIGHT), 0, 0);
    draw_title(&mut canvas, skin, focused, pressed);

    // Each switch comes in four forms: off, on, and both held down.
    let on = if settings.is_on() { 59 } else { 0 };
    let held = |control| if pressed == Some(control) { 118 } else { 0 };
    canvas.draw(
        sheet,
        sprite(10 + on + held(Control::EqOn), 119, 26, 12),
        14,
        18,
    );
    canvas.draw(
        sheet,
        sprite(36 + held(Control::EqAuto), 119, 32, 12),
        40,
        18,
    );
    let y = if pressed == Some(Control::EqPresets) {
        176
    } else {
        164
    };
    canvas.draw(sheet, sprite(224, y, 44, 12), 217, 18);

    let gains = settings.gains();
    let mut slider = |control, x, gain: f32| {
        // From 0.0 at the bottom to 1.0 at the top.
        let level = (gain / MAX_GAIN + 1.0) / 2.0;
        // 28 backgrounds in two rows, so the color can follow the knob.
        let step = (level * 27.0).round() as i32;
        let background = sprite(13 + step % 14 * 15, 164 + step / 14 * 65, 14, SLIDER_HEIGHT);
        canvas.draw(sheet, background, x, SLIDER_TOP);
        let y = if pressed == Some(control) { 176 } else { 164 };
        let down = ((1.0 - level) * (SLIDER_HEIGHT - 1 - KNOB) as f32).round() as i32;
        canvas.draw(sheet, sprite(0, y, KNOB, KNOB), x + 1, SLIDER_TOP + down);
    };
    slider(Control::EqPreamp, 21, settings.preamp());
    for (band, gain) in gains.iter().enumerate() {
        slider(Control::EqBand(band), band_x(band), *gain);
    }

    draw_graph(&mut canvas, sheet, settings.preamp(), &gains);
    canvas
}

pub fn draw_shaded(skin: &Skin, focused: bool, pressed: Option<Control>) -> Picture {
    let mut canvas = Picture::new(WIDTH, SHADE_HEIGHT);
    draw_title(&mut canvas, skin, focused, pressed);
    canvas
}

fn draw_title(canvas: &mut Picture, skin: &Skin, focused: bool, pressed: Option<Control>) {
    let bar = if focused { 134 } else { 149 };
    canvas.draw(&skin.eqmain, sprite(0, bar, WIDTH, SHADE_HEIGHT), 0, 0);
    if pressed == Some(Control::EqClose) {
        canvas.draw(&skin.eqmain, sprite(0, 125, 9, 9), 264, 3);
    }
}

/// The little curve at the top, which goes smoothly through all the bands.
fn draw_graph(canvas: &mut Picture, sheet: &Picture, preamp: f32, gains: &[f32; BANDS]) {
    const LEFT: i32 = 86;
    const TOP: i32 = 17;
    const BOTTOM_ROW: f32 = 18.0;
    let row = |gain: f32| {
        let row = (1.0 - gain / MAX_GAIN) / 2.0 * BOTTOM_ROW;
        row.round().clamp(0.0, BOTTOM_ROW) as i32
    };

    canvas.draw(sheet, sprite(0, 294, 113, 19), LEFT, TOP);
    canvas.draw(sheet, sprite(0, 314, 113, 1), LEFT, TOP + row(preamp));
    let mut last = row(gains[0]);
    for x in 0..=(BANDS as i32 - 1) * 12 {
        let y = row(curve(gains, x as f32 / 12.0));
        // Fill the gap to the last point, so steep parts stay connected.
        for y in y.min(last)..=y.max(last) {
            canvas.draw(sheet, sprite(115, 294 + y, 1, 1), LEFT + 2 + x, TOP + y);
        }
        last = y;
    }
}

/// A smooth curve through the points (a "Catmull-Rom spline"). At whole
/// numbers it gives exactly the value of that band.
fn curve(points: &[f32; BANDS], at: f32) -> f32 {
    let index = at.floor() as i32;
    let t = at - index as f32;
    let point = |i: i32| points[(index + i).clamp(0, BANDS as i32 - 1) as usize];
    let (a, b, c, d) = (point(-1), point(0), point(1), point(2));
    b + t / 2.0 * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliders_reach_both_ends_and_rest_in_the_middle() {
        assert_eq!(slider_gain(0.0), MAX_GAIN);
        assert_eq!(slider_gain(116.0), -MAX_GAIN);
        assert_eq!(slider_gain(69.0), 0.0);
        assert_eq!(control_at(80.0, 60.0, false), Some(Control::EqBand(0)));
        assert_eq!(control_at(245.0, 60.0, false), Some(Control::EqBand(9)));
        assert_eq!(control_at(80.0, 10.0, true), None);
    }

    #[test]
    fn the_curve_passes_through_every_band() {
        let gains = [0.0, 3.0, -6.0, 12.0, 0.0, 1.0, 2.0, -12.0, 5.0, 4.0];
        for (i, gain) in gains.iter().enumerate() {
            assert!((curve(&gains, i as f32) - gain).abs() < 1e-4);
        }
    }
}
