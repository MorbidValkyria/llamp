//! The playlist window: positions and drawing.

use std::{ops::Range, time::Duration};

use crate::{
    frame::Label,
    playlist::Playlist,
    skin::{Picture, Skin, sprite},
    text::draw_text,
    ui::{Control, SHADE_HEIGHT, WIDTH, draw_small_clock, find_control, format_time},
};

const TOP: i32 = 20;
const BOTTOM: i32 = 38;
/// The window grows in steps of one piece of the skin's side border.
pub const STEP: i32 = 29;
const SMALLEST: i32 = 116;
pub const MAX_STEPS: i32 = 20;

const LEFT: i32 = 12;
const RIGHT: i32 = 255;
const ROW: i32 = 13;
const SCROLL_KNOB: i32 = 18;

/// The size and scroll position of the window.
pub struct Shape {
    /// How many steps the window is taller than the smallest size.
    pub steps: i32,
    pub shaded: bool,
    /// The first track that is visible.
    pub scroll: usize,
}

impl Shape {
    pub fn height(&self) -> i32 {
        if self.shaded {
            SHADE_HEIGHT
        } else {
            self.full_height()
        }
    }

    fn full_height(&self) -> i32 {
        SMALLEST + self.steps * STEP
    }

    pub fn rows(&self) -> usize {
        ((self.full_height() - TOP - BOTTOM - 4) / ROW) as usize
    }

    fn last_scroll(&self, tracks: usize) -> usize {
        tracks.saturating_sub(self.rows())
    }

    pub fn scroll_to(&mut self, row: i64, tracks: usize) {
        self.scroll = row.clamp(0, self.last_scroll(tracks) as i64) as usize;
    }

    /// Scrolls just far enough to make a track visible.
    pub fn reveal(&mut self, index: usize, tracks: usize) {
        let first = (index + 1).saturating_sub(self.rows());
        self.scroll_to(self.scroll.clamp(first, index) as i64, tracks);
    }

    /// The scroll position for a mouse height on the scroll bar.
    pub fn scroll_at(&self, y: f64, tracks: usize) -> i64 {
        let travel = f64::from(self.full_height() - TOP - BOTTOM - SCROLL_KNOB);
        let down = (y - f64::from(TOP) - f64::from(SCROLL_KNOB) / 2.0) / travel;
        (down.clamp(0.0, 1.0) * self.last_scroll(tracks) as f64).round() as i64
    }

    /// The row under a mouse height, which may lie outside the window.
    pub fn row_at(&self, y: f64) -> i64 {
        ((y - f64::from(TOP + 2)) / f64::from(ROW)).floor() as i64 + self.scroll as i64
    }

    pub fn steps_for_height(height: f64) -> i32 {
        let steps = (height - f64::from(SMALLEST)) / f64::from(STEP);
        (steps.round() as i32).clamp(0, MAX_STEPS)
    }

    pub fn control_at(&self, x: f64, y: f64) -> Option<Control> {
        let title = [
            (Control::ListShade, [254, 3, 9, 9]),
            (Control::ListClose, [264, 3, 9, 9]),
        ];
        if self.shaded {
            return find_control(&title, x, y);
        }
        let h = self.full_height();
        let middle = h - TOP - BOTTOM;
        let mut areas = title.to_vec();
        areas.extend([
            (Control::ListRows, [LEFT, TOP, RIGHT - LEFT, middle]),
            (Control::ListScrollBar, [RIGHT, TOP, 20, middle]),
            (Control::ListAdd, [14, h - 30, 22, 18]),
            (Control::ListRemove, [43, h - 30, 22, 18]),
            (Control::ListSelect, [72, h - 30, 22, 18]),
            (Control::ListMisc, [101, h - 30, 22, 18]),
            (Control::ListFile, [231, h - 30, 22, 18]),
            (Control::ListScrollUp, [260, h - 36, 8, 5]),
            (Control::ListScrollDown, [260, h - 30, 8, 5]),
            (Control::ListResize, [255, h - 20, 20, 20]),
            (Control::Time, [191, h - 16, 31, 8]),
        ]);
        let small_buttons = [
            Control::Previous,
            Control::Play,
            Control::Pause,
            Control::Stop,
            Control::Next,
            Control::Eject,
        ];
        for (i, control) in small_buttons.into_iter().enumerate() {
            areas.push((control, [128 + i as i32 * 10, h - 16, 10, 10]));
        }
        find_control(&areas, x, y)
    }
}

/// What the playlist window shows, besides the list itself.
pub struct View<'a> {
    pub skin: &'a Skin,
    pub focused: bool,
    pub pressed: Option<Control>,
    pub playlist: &'a Playlist,
    pub shape: &'a Shape,
    pub clock: Option<Duration>,
    pub clock_is_remaining: bool,
}

/// Draws the window. The titles come back separately, as labels.
pub fn draw(view: &View) -> (Picture, Vec<Label>) {
    if view.shape.shaded {
        return draw_shaded(view);
    }
    let sheet = &view.skin.pledit;
    let colors = &view.skin.list_colors;
    let h = view.shape.full_height();
    let mut canvas = Picture::new(WIDTH, h);

    // The title bar: corners, a repeated piece on both sides, the name.
    let y = if view.focused { 0 } else { 21 };
    for x in [25, 37, 62, 187, 212, 237] {
        canvas.draw(sheet, sprite(127, y, 25, TOP), x, 0);
    }
    canvas.draw(sheet, sprite(0, y, 25, TOP), 0, 0);
    canvas.draw(sheet, sprite(26, y, 100, TOP), 87, 0);
    canvas.draw(sheet, sprite(153, y, 25, TOP), 250, 0);
    if view.pressed == Some(Control::ListShade) {
        canvas.draw(sheet, sprite(62, 42, 9, 9), 254, 3);
    }
    if view.pressed == Some(Control::ListClose) {
        canvas.draw(sheet, sprite(52, 42, 9, 9), 264, 3);
    }

    for y in (TOP..h - BOTTOM).step_by(STEP as usize) {
        canvas.draw(sheet, sprite(0, 42, LEFT, STEP), 0, y);
        canvas.draw(sheet, sprite(31, 42, 20, STEP), RIGHT, y);
    }
    canvas.fill(
        [LEFT, TOP, RIGHT - LEFT, h - TOP - BOTTOM],
        colors.background,
    );
    let labels = draw_rows(&mut canvas, view);

    let tracks = view.playlist.len();
    let travel = h - TOP - BOTTOM - SCROLL_KNOB;
    let down = match view.shape.last_scroll(tracks) {
        0 => 0,
        last => (view.shape.scroll * travel as usize / last) as i32,
    };
    let held = view.pressed == Some(Control::ListScrollBar);
    let x = if held { 61 } else { 52 };
    canvas.draw(sheet, sprite(x, 53, 8, SCROLL_KNOB), 260, TOP + down);

    canvas.draw(sheet, sprite(0, 72, 125, BOTTOM), 0, h - BOTTOM);
    canvas.draw(sheet, sprite(126, 72, 150, BOTTOM), 125, h - BOTTOM);
    let times = format!(
        "{}/{}",
        total_time(view.playlist, true),
        total_time(view.playlist, false)
    );
    draw_text(&mut canvas, &view.skin.text, &times, 0, (132, h - 28), 90);
    if let Some(time) = view.clock {
        let at = (191, h - 15);
        draw_small_clock(
            &mut canvas,
            &view.skin.text,
            time,
            view.clock_is_remaining,
            at,
        );
    }
    (canvas, labels)
}

fn visible(view: &View) -> Range<usize> {
    let end = (view.shape.scroll + view.shape.rows()).min(view.playlist.len());
    view.shape.scroll.min(end)..end
}

fn draw_rows(canvas: &mut Picture, view: &View) -> Vec<Label> {
    let colors = &view.skin.list_colors;
    let current = view.playlist.current_index();
    let mut labels = Vec::new();
    for (row, index) in visible(view).enumerate() {
        let track = &view.playlist.tracks()[index];
        let y = TOP + 2 + row as i32 * ROW;
        if track.selected {
            canvas.fill([LEFT, y, RIGHT - LEFT, ROW], colors.selected_background);
        }
        let color = if current == Some(index) {
            colors.current
        } else {
            colors.normal
        };
        let duration = track.duration();
        let time = if duration.is_zero() {
            String::new()
        } else {
            format_time(duration)
        };
        let time_width = time.len() as i32 * 5 + 2;
        labels.push(Label {
            text: format!("{}. {}", index + 1, track.title()),
            area: [LEFT + 3, y, RIGHT - LEFT - 8 - time_width, ROW],
            align_right: false,
            color,
        });
        labels.push(Label {
            text: time,
            area: [RIGHT - 3 - time_width, y, time_width, ROW],
            align_right: true,
            color,
        });
    }
    labels
}

fn total_time(playlist: &Playlist, only_selected: bool) -> String {
    let tracks = playlist.tracks().iter();
    format_time(
        tracks
            .filter(|t| t.selected || !only_selected)
            .map(|t| t.duration())
            .sum(),
    )
}

fn draw_shaded(view: &View) -> (Picture, Vec<Label>) {
    let sheet = &view.skin.pledit;
    let mut canvas = Picture::new(WIDTH, SHADE_HEIGHT);
    for x in (0..WIDTH).step_by(25) {
        canvas.draw(sheet, sprite(72, 57, 25, SHADE_HEIGHT), x, 0);
    }
    canvas.draw(sheet, sprite(72, 42, 25, SHADE_HEIGHT), 0, 0);
    let y = if view.focused { 42 } else { 57 };
    canvas.draw(sheet, sprite(99, y, 50, SHADE_HEIGHT), WIDTH - 50, 0);
    if view.pressed == Some(Control::ListShade) {
        canvas.draw(sheet, sprite(150, 42, 9, 9), 254, 3);
    }
    if view.pressed == Some(Control::ListClose) {
        canvas.draw(sheet, sprite(52, 42, 9, 9), 264, 3);
    }

    if let Some(index) = view.playlist.current_index() {
        let track = &view.playlist.tracks()[index];
        let time = format_time(track.duration());
        let width = time.len() as i32 * 5;
        let title = format!("{}. {}", index + 1, track.title());
        let font = &view.skin.text;
        draw_text(&mut canvas, font, &title, 0, (5, 4), 205);
        draw_text(&mut canvas, font, &time, 0, (WIDTH - 30 - width, 4), width);
    }
    (canvas, Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(steps: i32) -> Shape {
        Shape {
            steps,
            shaded: false,
            scroll: 0,
        }
    }

    #[test]
    fn scrolling_stays_inside_the_list() {
        let mut shape = shape(2);
        let rows = shape.rows();
        shape.scroll_to(1000, 100);
        assert_eq!(shape.scroll, 100 - rows);
        shape.scroll_to(-5, 100);
        assert_eq!(shape.scroll, 0);
        shape.scroll_to(5, 3);
        assert_eq!(shape.scroll, 0);
        shape.reveal(50, 100);
        assert_eq!(shape.scroll, 51 - rows);
        shape.reveal(50, 100);
        assert_eq!(shape.scroll, 51 - rows);
        shape.reveal(10, 100);
        assert_eq!(shape.scroll, 10);
        assert_eq!(shape.scroll_at(0.0, 100), 0);
        assert_eq!(shape.scroll_at(500.0, 100), 100 - rows as i64);
    }

    #[test]
    fn finds_rows_and_buttons() {
        let shape = shape(0);
        assert_eq!(shape.row_at(23.0), 0);
        assert_eq!(shape.row_at(22.0 + 13.0 * 2.5), 2);
        assert_eq!(shape.control_at(20.0, 92.0), Some(Control::ListAdd));
        assert_eq!(shape.control_at(265.0, 100.0), Some(Control::ListResize));
        assert_eq!(shape.control_at(140.0, 103.0), Some(Control::Play));
        assert_eq!(Shape::steps_for_height(116.0 + 29.0 * 3.4), 3);
    }
}
