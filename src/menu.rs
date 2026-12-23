//! Pop-up menus.

use crate::{
    frame::{Label, Popup},
    skin::ListColors,
    ui::{Area, WIDTH, is_inside},
};

const ROW: i32 = 12;
const LETTER: i32 = 5; // a guess at the average, to size the menu
const PADDING: i32 = 5;

/// A menu, where each line of text comes with the action it stands for.
pub struct Menu<A> {
    items: Vec<(String, A)>,
    area: Area,
    rows: i32,
    column_width: i32,
}

impl<A: Copy> Menu<A> {
    /// Places a menu just above `anchor`, or as close to that as fits in a
    /// window of this height. A long menu gets several columns.
    pub fn new(items: Vec<(String, A)>, (x, bottom): (i32, i32), window_height: i32) -> Self {
        let count = items.len() as i32;
        let rows = ((window_height - 2) / ROW).clamp(1, count.max(1));
        let columns = (count + rows - 1) / rows;
        let longest = items.iter().map(|(text, _)| text.chars().count()).max();
        let column_width =
            (longest.unwrap_or(0) as i32 * LETTER + PADDING * 2).min((WIDTH - 2) / columns.max(1));

        let (w, h) = (column_width * columns + 2, rows * ROW + 2);
        let area = [
            x.clamp(0, (WIDTH - w).max(0)),
            (bottom - h).clamp(0, (window_height - h).max(0)),
            w,
            h,
        ];
        Self {
            items,
            area,
            rows,
            column_width,
        }
    }

    fn item_area(&self, index: usize) -> Area {
        let (column, row) = (index as i32 / self.rows, index as i32 % self.rows);
        [
            self.area[0] + 1 + column * self.column_width,
            self.area[1] + 1 + row * ROW,
            self.column_width,
            ROW,
        ]
    }

    fn index_at(&self, x: f64, y: f64) -> Option<usize> {
        (0..self.items.len()).find(|&i| is_inside(self.item_area(i), x, y))
    }

    pub fn action_at(&self, x: f64, y: f64) -> Option<A> {
        self.index_at(x, y).map(|i| self.items[i].1)
    }

    pub fn draw(&self, (x, y): (f64, f64), colors: &ListColors) -> Popup {
        let hovered = self.index_at(x, y);
        let labels = self.items.iter().enumerate().map(|(i, (text, _))| {
            let [x, y, w, h] = self.item_area(i);
            Label {
                text: text.clone(),
                area: [x + PADDING, y, w - PADDING * 2, h],
                align_right: false,
                color: if hovered == Some(i) {
                    colors.current
                } else {
                    colors.normal
                },
            }
        });
        Popup {
            area: self.area,
            background: colors.background,
            border: colors.normal,
            highlight: hovered.map(|i| (self.item_area(i), colors.selected_background)),
            labels: labels.collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_can_be_reached_even_in_a_short_window() {
        let items: Vec<_> = (0..18).map(|i| (format!("Item {i}"), i)).collect();
        for height in [130, 232, 500] {
            let menu = Menu::new(items.clone(), (217, 34), height);
            for i in 0..18 {
                let [x, y, w, h] = menu.item_area(i);
                assert!(x >= 0 && y >= 0 && x + w <= WIDTH && y + h <= height);
                let middle = (f64::from(x + w / 2), f64::from(y + h / 2));
                assert_eq!(menu.action_at(middle.0, middle.1), Some(i));
            }
            assert_eq!(menu.action_at(-5.0, -5.0), None);
        }
    }
}
