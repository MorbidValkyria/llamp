//! The form where you put together a smart playlist. It takes the place of
//! the song list in the library window.

use winit::keyboard::{Key, NamedKey};

use crate::{
    canvas::{Align, Canvas, stars, zoomed},
    library::Library,
    library_window::frame,
    smart::{Arrange, Field, Kind, SmartList},
    ui::{Area, is_inside},
};

/// More rules wouldn't fit in the window.
const MOST_RULES: usize = 8;
const ROW: i32 = 21;

/// The parts of the form. The number says which rule it belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Name,
    Match,
    Field(usize),
    Test(usize),
    Value(usize),
    Remove(usize),
    AddRule,
    Arrange,
    Limit,
}

pub struct Editor {
    /// Which playlist this is, or `None` for a new one.
    pub at: Option<usize>,
    list: SmartList,
    /// The limit as you typed it.
    limit: String,
    /// The text that the keyboard goes to.
    focus: Part,
    /// The next letter replaces the whole text, like after selecting it.
    is_selected: bool,
    /// The part whose choices are shown.
    open: Option<Part>,
    /// Where the form was drawn last.
    area: Area,
    zoom: f32,
}

impl Editor {
    pub fn new(at: Option<usize>, list: SmartList) -> Self {
        Self {
            at,
            limit: list.limit.map_or(String::new(), |limit| limit.to_string()),
            list,
            focus: Part::Name,
            is_selected: true,
            open: None,
            area: [0; 4],
            zoom: 1.0,
        }
    }

    /// The playlist as the form describes it now.
    pub fn list(&self) -> SmartList {
        let mut list = self.list.clone();
        list.limit = self.limit.trim().parse().ok().filter(|&limit| limit > 0);
        list.name = match list.name.trim() {
            "" => "Smart playlist".to_owned(),
            name => name.to_owned(),
        };
        list
    }

    fn size(&self, length: i32) -> i32 {
        zoomed(length, self.zoom)
    }

    /// Where everything is. Drawing and clicking both go by this.
    fn parts(&self) -> Vec<(Part, Area)> {
        let [x, y, w, _] = self.area;
        let (row, step, gap) = (self.size(ROW), self.size(ROW + 6), self.size(6));
        let label = self.size(84);
        let line = |i: usize| y + gap + i as i32 * step;
        let rest = (w - label - gap).max(0);
        let mut parts = vec![
            (
                Part::Name,
                [x + label, line(0), rest.min(self.size(260)), row],
            ),
            (
                Part::Match,
                [x + label, line(1), rest.min(self.size(260)), row],
            ),
        ];
        // Field, test, value, a unit such as "days", and a cross.
        let units = self.size(54);
        let wide = (w - units - row - 5 * gap).clamp(0, self.size(500));
        let (field, test, value) = (wide * 27 / 100, wide * 35 / 100, wide * 38 / 100);
        let rules = self.list.rules.len();
        for i in 0..rules {
            let y = line(2 + i);
            let mut left = x + gap;
            for (part, width) in [
                (Part::Field(i), field),
                (Part::Test(i), test),
                (Part::Value(i), value),
            ] {
                let is_stars =
                    part == Part::Value(i) && self.list.rules[i].field.kind() == Kind::Stars;
                let shown = if is_stars {
                    width.min(self.size(100))
                } else {
                    width
                };
                parts.push((part, [left, y, shown, row]));
                left += width + gap;
            }
            parts.push((Part::Remove(i), [left + units, y, row, row]));
        }
        if rules < MOST_RULES {
            let y = line(2 + rules);
            parts.push((Part::AddRule, [x + gap, y, self.size(84).min(w), row]));
        }
        let y = line(3 + rules);
        parts.push((Part::Arrange, [x + label, y, rest.min(self.size(190)), row]));
        let left = x + label + self.size(190 + 70);
        parts.push((Part::Limit, [left, y, self.size(56), row]));
        parts
    }

    fn area_of(&self, wanted: Part) -> Area {
        let parts = self.parts();
        let found = parts.iter().find(|(part, _)| *part == wanted);
        found.map_or([0; 4], |(_, area)| *area)
    }

    /// The texts to choose from, for the parts that have a list of them.
    fn choices(&self, part: Part) -> Vec<&'static str> {
        match part {
            Part::Match => vec!["all of these rules", "any of these rules"],
            Part::Field(_) => Field::ALL.map(Field::name).to_vec(),
            Part::Test(i) => {
                let tests = self.list.rules[i].field.tests().iter();
                tests.map(|test| test.name()).collect()
            }
            Part::Arrange => Arrange::ALL.map(Arrange::name).to_vec(),
            _ => Vec::new(),
        }
    }

    fn choose(&mut self, part: Part, choice: usize) {
        match part {
            Part::Match => self.list.all = choice == 0,
            Part::Field(i) => {
                self.list.rules[i].set_field(Field::ALL[choice]);
                self.focus_on(Part::Value(i));
            }
            Part::Test(i) => {
                let rule = &mut self.list.rules[i];
                rule.test = rule.field.tests()[choice];
            }
            Part::Arrange => self.list.arrange = Arrange::ALL[choice],
            _ => {}
        }
    }

    /// Where the open choices are: below their part, if there is room.
    fn menu(&self) -> Option<(Part, Area, usize)> {
        let part = self.open?;
        let [x, y, w, h] = self.area_of(part);
        let count = self.choices(part).len();
        let tall = count as i32 * self.size(ROW);
        let bottom = self.area[1] + self.area[3];
        let top = (y + h).min(bottom - tall).max(self.area[1]);
        Some((part, [x, top, w.max(self.size(150)), tall], count))
    }

    fn focus_on(&mut self, part: Part) {
        self.focus = part;
        self.is_selected = true;
    }

    // ----- Mouse and keyboard -----

    pub fn mouse_down(&mut self, x: f64, y: f64) {
        if let Some((part, area, count)) = self.menu() {
            self.open = None;
            if is_inside(area, x, y) {
                let choice = (y as i32 - area[1]) / self.size(ROW).max(1);
                self.choose(part, (choice as usize).min(count - 1));
                return;
            }
        }
        let parts = self.parts();
        let Some(&(part, area)) = parts.iter().find(|(_, area)| is_inside(*area, x, y)) else {
            return;
        };
        match part {
            Part::Match | Part::Field(_) | Part::Test(_) | Part::Arrange => self.open = Some(part),
            Part::Value(i) if self.list.rules[i].field.kind() == Kind::Stars => {
                let clicked = star_at(area, x);
                let rule = &mut self.list.rules[i];
                // The same star again means none at all.
                let same = rule.number() == Some(clicked.into());
                rule.value = if same { 0 } else { clicked }.to_string();
                self.focus_on(part);
            }
            Part::Name | Part::Value(_) | Part::Limit => self.focus_on(part),
            Part::Remove(i) => {
                self.list.rules.remove(i);
                self.focus_on(Part::Name);
            }
            Part::AddRule => {
                let last = self.list.rules.last();
                let rule = last.cloned().unwrap_or(SmartList::fresh().rules.remove(0));
                self.list.rules.push(rule);
                self.focus_on(Part::Value(self.list.rules.len() - 1));
            }
        }
    }

    pub fn is_menu_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn close_menu(&mut self) {
        self.open = None;
    }

    pub fn key(&mut self, key: &Key) {
        self.open = None;
        match key {
            Key::Named(NamedKey::Tab) => {
                let is_text =
                    |part: &Part| matches!(part, Part::Name | Part::Value(_) | Part::Limit);
                let texts = self.parts().into_iter().map(|(part, _)| part);
                let texts: Vec<Part> = texts.filter(is_text).collect();
                let now = texts.iter().position(|&part| part == self.focus);
                self.focus_on(texts[now.map_or(0, |now| (now + 1) % texts.len())]);
            }
            Key::Named(NamedKey::Backspace) => {
                let clear = std::mem::take(&mut self.is_selected);
                if let Some(text) = self.text() {
                    text.pop();
                    if clear {
                        text.clear();
                    }
                }
            }
            Key::Named(NamedKey::Space) => self.type_in(" "),
            Key::Character(letters) => self.type_in(letters),
            _ => {}
        }
    }

    pub fn type_in(&mut self, letters: &str) {
        let clear = std::mem::take(&mut self.is_selected);
        if let Some(text) = self.text() {
            if clear {
                text.clear();
            }
            text.extend(letters.chars().filter(|c| !c.is_control()).take(100));
        }
    }

    /// The text that has the focus.
    fn text(&mut self) -> Option<&mut String> {
        match self.focus {
            Part::Name => Some(&mut self.list.name),
            Part::Limit => Some(&mut self.limit),
            Part::Value(i) => self.list.rules.get_mut(i).map(|rule| &mut rule.value),
            _ => None,
        }
    }

    // ----- Drawing -----

    pub fn draw(&mut self, canvas: &mut Canvas, area: Area, mouse: (f64, f64), library: &Library) {
        (self.area, self.zoom) = (area, canvas.zoom);
        let colors = *canvas.colors;
        let (dim, line) = (canvas.faded(0.6), canvas.faded(0.2));
        frame(canvas, area, line);
        let gap = canvas.size(6);
        let left = |[_, y, _, h]: Area, w: i32| [area[0] + gap, y, w, h];
        let label = canvas.size(78);
        for (part, name) in [
            (Part::Name, "Name"),
            (Part::Match, "Must fit"),
            (Part::Arrange, "Order"),
        ] {
            let area = left(self.area_of(part), label);
            canvas.text(name, area, Align::Left, dim);
        }

        for (part, area) in self.parts() {
            let [x, y, w, h] = area;
            let inside = [x + gap, y, (w - 2 * gap).max(0), h];
            let has_focus = self.focus == part;
            let text = match part {
                Part::Name => self.list.name.clone(),
                Part::Match => self.choices(part)[usize::from(!self.list.all)].to_owned(),
                Part::Field(i) => self.list.rules[i].field.name().to_owned(),
                Part::Test(i) => self.list.rules[i].test.name().to_owned(),
                Part::Value(i) => self.list.rules[i].value.clone(),
                Part::Arrange => self.list.arrange.name().to_owned(),
                Part::Limit => self.limit.clone(),
                Part::Remove(_) => "x".to_owned(),
                Part::AddRule => "Add a rule".to_owned(),
            };
            match part {
                Part::Remove(_) | Part::AddRule => {
                    canvas.fill(area, line);
                    canvas.text(&text, area, Align::Center, colors.normal);
                }
                Part::Match | Part::Field(_) | Part::Test(_) | Part::Arrange => {
                    canvas.fill(area, line);
                    canvas.text(&text, inside, Align::Left, colors.normal);
                }
                Part::Name | Part::Value(_) | Part::Limit => {
                    let border = if has_focus { colors.current } else { dim };
                    frame(canvas, area, border);
                    let rule = match part {
                        Part::Value(i) => Some(&self.list.rules[i]),
                        _ => None,
                    };
                    if let Some(rule) = rule.filter(|rule| rule.field.kind() == Kind::Stars) {
                        let count = rule.number().unwrap_or(0.0) as u8;
                        stars(canvas, area, count, colors.current, line);
                    } else {
                        if has_focus && self.is_selected {
                            let selected = [x + 2, y + 2, w - 4, h - 4];
                            canvas.fill(selected, colors.selected_background);
                        }
                        let caret = if has_focus { "|" } else { "" };
                        let text = format!("{text}{caret}");
                        canvas.text(&text, inside, Align::Left, colors.normal);
                    }
                    let unit = match part {
                        Part::Limit => "songs",
                        _ => rule.map_or("", |rule| rule.field.unit()),
                    };
                    let beside = [x + w + gap, y, canvas.size(54), h];
                    canvas.text(unit, beside, Align::Left, dim);
                }
            }
        }
        let [x, y, _, h] = self.area_of(Part::Limit);
        let width = canvas.size(64);
        canvas.text("At most", [x - width, y, width, h], Align::Left, dim);

        self.draw_result(canvas, y + h + 2 * gap, library);
        if let Some((part, area, _)) = self.menu() {
            let row = canvas.size(ROW);
            canvas.fill(area, colors.background);
            for (i, text) in self.choices(part).into_iter().enumerate() {
                let [x, y, w, _] = area;
                let area = [x, y + i as i32 * row, w, row];
                if is_inside(area, mouse.0, mouse.1) {
                    canvas.fill(area, colors.selected_background);
                }
                let inside = [x + gap, area[1], w - 2 * gap, row];
                canvas.text(text, inside, Align::Left, colors.normal);
            }
            frame(canvas, area, colors.normal);
        }
    }

    /// The songs that fit so far, to see what the rules do.
    fn draw_result(&self, canvas: &mut Canvas, top: i32, library: &Library) {
        let [x, y, w, h] = self.area;
        let (row, gap) = (canvas.size(19), canvas.size(6));
        let found = library.pick(&self.list());
        let count = match found.len() {
            1 => "1 song fits:".to_owned(),
            count => format!("{count} songs fit:"),
        };
        let color = canvas.colors.current;
        let area = [x + gap, top, (w - 2 * gap).max(0), row];
        if top + row > y + h {
            return;
        }
        canvas.text(&count, area, Align::Left, color);
        let fits = ((y + h - top) / row.max(1) - 1).max(0) as usize;
        for (i, &song) in found.iter().take(fits).enumerate() {
            let song = &library.songs[song];
            let text = match song.artist.as_str() {
                "" => song.title.clone(),
                artist => format!("{artist} - {}", song.title),
            };
            let area = [area[0], top + (i as i32 + 1) * row, area[2], row];
            canvas.text(&text, area, Align::Left, canvas.faded(0.75));
        }
    }
}

/// Which of the five stars in this area is under the mouse.
pub fn star_at([x, _, w, _]: Area, mouse: f64) -> u8 {
    let part = (mouse - f64::from(x)) / f64::from(w.max(1));
    (part * 5.0).floor().clamp(0.0, 4.0) as u8 + 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::smart::{Rule, Test};

    fn editor() -> Editor {
        let mut editor = Editor::new(None, SmartList::fresh());
        editor.area = [10, 10, 700, 500];
        editor
    }

    fn click(editor: &mut Editor, part: Part) {
        let [x, y, w, h] = editor.area_of(part);
        editor.mouse_down(f64::from(x + w / 2), f64::from(y + h / 2));
    }

    fn pick(editor: &mut Editor, name: &str) {
        let (part, [x, y, ..], _) = editor.menu().unwrap();
        let at = editor
            .choices(part)
            .iter()
            .position(|&n| n == name)
            .unwrap();
        editor.mouse_down(f64::from(x + 3), f64::from(y + at as i32 * ROW + 3));
    }

    #[test]
    fn fills_in_a_playlist() {
        let mut editor = editor();
        editor.type_in("Loud");
        click(&mut editor, Part::AddRule);
        click(&mut editor, Part::Field(1));
        pick(&mut editor, "Genre");
        editor.type_in("metal");
        click(&mut editor, Part::Test(1));
        pick(&mut editor, "is");
        click(&mut editor, Part::Match);
        pick(&mut editor, "any of these rules");
        click(&mut editor, Part::Arrange);
        pick(&mut editor, "most played first");
        click(&mut editor, Part::Limit);
        editor.type_in("25");
        let list = editor.list();
        assert_eq!(list.name, "Loud");
        assert_eq!(list.rules[1], Rule::new(Field::Genre, Test::Is, "metal"));
        assert!(!list.all);
        assert_eq!((list.arrange, list.limit), (Arrange::MostPlayed, Some(25)));
        click(&mut editor, Part::Remove(0));
        assert_eq!(editor.list().rules.len(), 1);
    }

    #[test]
    fn stars_can_be_clicked() {
        let area = [100, 0, 50, 10];
        assert_eq!(star_at(area, 101.0), 1);
        assert_eq!(star_at(area, 149.0), 5);
        assert_eq!(star_at(area, 500.0), 5);
    }

    #[test]
    fn nothing_overlaps() {
        let mut editor = editor();
        while editor.list.rules.len() < MOST_RULES {
            click(&mut editor, Part::AddRule);
        }
        let parts = editor.parts();
        for (i, (a, [x, y, w, h])) in parts.iter().enumerate() {
            for (b, [x2, y2, w2, h2]) in &parts[i + 1..] {
                let apart = x + w <= *x2 || x2 + w2 <= *x || y + h <= *y2 || y2 + h2 <= *y;
                assert!(apart, "{a:?} and {b:?} overlap");
            }
        }
    }
}
