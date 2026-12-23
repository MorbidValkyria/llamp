//! What the library window looks like and what happens where you click.

use std::time::Instant;

use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::{
    app::DOUBLE_CLICK,
    canvas::{Align, Canvas, stars, zoomed},
    library::{Details, Library, SearchState, View},
    records::time_ago,
    skin::Picture,
    smart::SmartList,
    smart_editor::{Editor, star_at},
    ui::{Area, format_time, is_inside},
};

/// Something for the player to do.
#[derive(Debug, PartialEq)]
pub enum Order {
    Play,
    Add,
    ChooseFolder,
    /// Put what was copied elsewhere in the search.
    Paste,
    /// Another song was clicked, so show its details.
    ShowDetails,
    Pause,
    /// Give this many stars to the song that the details are about.
    RateSong(u8),
    RateAlbum(u8),
    ImportItunes,
    /// Start or stop recording the radio.
    Record,
}

/// The parts of the window that react to the mouse.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Artists,
    Folders,
    Smart,
    Radio,
    SongStars,
    AlbumStars,
    Tree,
    TreeBar,
    List,
    ListBar,
    Play,
    Add,
    Choose,
    More,
}

/// Where everything goes. It is worked out again for each window size.
struct Layout {
    row: i32,
    bar: i32,
    tabs: [Area; 4],
    search: Area,
    tree: Area,
    heading: Area,
    list: Area,
    /// Hidden while the window is narrow.
    side: Option<Area>,
    /// In there, the stars of the song and of its album.
    stars: [Area; 2],
    status: Area,
    /// Play and add. What the other two do depends on the tab.
    buttons: [Area; 4],
    zoom: f32,
}

/// The columns of the list, each with its left edge and width.
struct Columns {
    /// Number, title, artist, album.
    texts: [(i32, i32); 4],
    stars: (i32, i32),
    plays: (i32, i32),
    time: (i32, i32),
}

impl Layout {
    fn new(width: i32, height: i32, zoom: f32) -> Self {
        let size = |length| zoomed(length, zoom);
        let (gap, row) = (size(8), size(19));
        let top = gap + row + gap;
        let bottom = (height - gap - row).max(top);
        let tall = (bottom - gap - top).max(0);

        let left = (width * 27 / 100).clamp(size(180), size(320));
        let side = if width >= size(720) {
            (width * 27 / 100).min(size(340))
        } else {
            0
        };
        let list_x = gap + left + gap;
        let list_end = width - gap - if side > 0 { side + gap } else { 0 };
        let list_w = (list_end - list_x).max(0);
        let tab = |i: i32| [gap + left * i / 4, gap, left / 4, row];
        let art = (tall / 2).min(side).max(0);
        let names = size(88).min(side / 2);
        let star = |i: i32| {
            let (x, y) = (width - gap - side + names, top + art + size(6) + i * row);
            [x, y, (side - names).min(size(90)), row]
        };
        let button =
            |from_right: i32, w: i32| [width - gap - size(from_right), bottom, size(w), row];
        Self {
            row,
            bar: size(12),
            tabs: [tab(0), tab(1), tab(2), tab(3)],
            search: [list_x, gap, (width - gap - list_x).max(0), row],
            tree: [gap, top, left, tall],
            heading: [list_x, top, list_w, row],
            list: [list_x, top + row, list_w, (tall - row).max(0)],
            side: (side > 0).then_some([width - gap - side, top, side, tall]),
            stars: match side {
                0 => [[0; 4]; 2],
                _ => [star(0), star(1)],
            },
            status: [gap, bottom, (width - 3 * gap - size(402)).max(0), row],
            buttons: [
                button(402, 54),
                button(342, 110),
                button(226, 110),
                button(110, 110),
            ],
            zoom,
        }
    }

    fn part_at(&self, x: f64, y: f64) -> Option<Part> {
        let bar = |[x, y, w, h]: Area| [x + w - self.bar, y, self.bar, h];
        [
            (Part::Artists, self.tabs[0]),
            (Part::Folders, self.tabs[1]),
            (Part::Smart, self.tabs[2]),
            (Part::Radio, self.tabs[3]),
            (Part::SongStars, self.stars[0]),
            (Part::AlbumStars, self.stars[1]),
            (Part::TreeBar, bar(self.tree)),
            (Part::Tree, self.tree),
            (Part::ListBar, bar(self.list)),
            (Part::List, self.list),
            (Part::Play, self.buttons[0]),
            (Part::Add, self.buttons[1]),
            (Part::Choose, self.buttons[2]),
            (Part::More, self.buttons[3]),
        ]
        .into_iter()
        .find(|(_, area)| is_inside(*area, x, y))
        .map(|(part, _)| part)
    }

    /// The columns share the width. The less important ones go first when it
    /// gets narrow.
    fn columns(&self, view: View) -> Columns {
        let size = |length| zoomed(length, self.zoom);
        let pad = size(6);
        let [x, _, w, _] = self.heading;
        let (number, time) = (size(26), size(48));
        let is_radio = view == View::Radio;
        let has_stars = !is_radio && w > size(300);
        let has_plays = !is_radio && w > size(360);
        let stars = if has_stars { size(72) } else { 0 };
        let plays = if has_plays { size(42) } else { 0 };
        let rest = (w - number - stars - plays - time - self.bar - pad).max(0);
        let widths = if rest > size(if is_radio { 300 } else { 270 }) {
            [number, rest * 42 / 100, rest * 28 / 100, rest * 30 / 100]
        } else {
            [number, rest * 60 / 100, rest * 40 / 100, 0]
        };
        let mut left = x + pad;
        let mut place = |width: i32| {
            let column = (left, (width - pad).max(0));
            left += width;
            column
        };
        Columns {
            texts: widths.map(&mut place),
            stars: place(stars),
            plays: place(plays),
            time: (x + w - self.bar - pad - time, time),
        }
    }

    /// How many whole rows fit in an area.
    fn rows(&self, area: Area) -> usize {
        (area[3] / self.row.max(1)).max(0) as usize
    }
}

/// The state of the window that has nothing to do with music.
pub struct LibraryWindow {
    width: i32,
    height: i32,
    zoom: f32,
    tree_scroll: usize,
    list_scroll: usize,
    mouse: (f64, f64),
    held: Option<Part>,
    /// What was clicked last, to notice double clicks.
    last_click: Option<(Part, usize, Instant)>,
    /// The cover at the size it was last drawn, because shrinking it is slow.
    art: Option<Picture>,
    art_space: (i32, i32),
    /// The form for a smart playlist, while it is open.
    editor: Option<Editor>,
    /// Is the radio being recorded?
    pub recording: bool,
    /// Some news for the bottom line, until the next click.
    pub news: Option<String>,
}

impl LibraryWindow {
    pub fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            zoom: 1.0,
            tree_scroll: 0,
            list_scroll: 0,
            mouse: (-1.0, -1.0),
            held: None,
            last_click: None,
            art: None,
            art_space: (0, 0),
            editor: None,
            recording: false,
            news: None,
        }
    }

    fn layout(&self) -> Layout {
        Layout::new(self.width, self.height, self.zoom)
    }

    pub fn resized(&mut self, width: i32, height: i32, zoom: f32) {
        (self.width, self.height, self.zoom) = (width, height, zoom);
    }

    /// Call this when there is another cover to show.
    pub fn new_art(&mut self) {
        self.art = None;
        self.art_space = (0, 0);
    }

    /// Keeps the scrolling within its limits.
    fn limit_scrolling(&mut self, library: &Library) {
        let layout = self.layout();
        let limit = |count: usize, area| count.saturating_sub(layout.rows(area));
        let branches = library.visible_branches().len();
        self.tree_scroll = self.tree_scroll.min(limit(branches, layout.tree));
        self.list_scroll = self
            .list_scroll
            .min(limit(library.shown().len(), layout.list));
    }

    // ----- Mouse -----

    /// Returns true if something may look different now.
    pub fn mouse_moved(&mut self, x: f64, y: f64, library: &Library) -> bool {
        self.mouse = (x, y);
        let has_menu = self.editor.as_ref().is_some_and(Editor::is_menu_open);
        self.drag_bar(library) || has_menu
    }

    fn drag_bar(&mut self, library: &Library) -> bool {
        let layout = self.layout();
        let row_at = |[_, y, _, h]: Area, count: usize| {
            let rows = layout.rows([0, y, 0, h]);
            // The middle of the knob follows the mouse.
            let part = (self.mouse.1 - f64::from(y)) / f64::from(h.max(1));
            (part * count as f64 - rows as f64 / 2.0).max(0.0) as usize
        };
        match self.held {
            Some(Part::TreeBar) => {
                self.tree_scroll = row_at(layout.tree, library.visible_branches().len());
            }
            Some(Part::ListBar) => self.list_scroll = row_at(layout.list, library.shown().len()),
            _ => return false,
        }
        self.limit_scrolling(library);
        true
    }

    pub fn mouse_down(&mut self, library: &mut Library, keys: ModifiersState) -> Option<Order> {
        let layout = self.layout();
        let part = layout.part_at(self.mouse.0, self.mouse.1);
        self.held = part;
        self.news = None;
        if let Some(editor) = &mut self.editor {
            // Only the form and its buttons work now, so that a wrong click
            // can't throw it away.
            editor.mouse_down(self.mouse.0, self.mouse.1);
            return None;
        }
        self.drag_bar(library);
        let row = |area: Area| (self.mouse.1 as i32 - area[1]).max(0) / layout.row.max(1);
        match part? {
            Part::Artists => self.show_view(library, View::Artists),
            Part::Folders => self.show_view(library, View::Folders),
            Part::Smart => self.show_view(library, View::Smart),
            Part::Radio => self.show_view(library, View::Radio),
            Part::SongStars => {
                return Some(Order::RateSong(star_at(layout.stars[0], self.mouse.0)));
            }
            Part::AlbumStars => {
                return Some(Order::RateAlbum(star_at(layout.stars[1], self.mouse.0)));
            }
            Part::Tree => {
                let visible = library.visible_branches();
                let branch = *visible.get(row(layout.tree) as usize + self.tree_scroll)?;
                let arrow = layout.tree[0] + indent(library.branches[branch].depth + 1, layout.row);
                if library.branches[branch].has_branches && self.mouse.0 < f64::from(arrow) {
                    library.toggle_branch(branch);
                    return None;
                }
                library.choose_branch(branch);
                self.list_scroll = 0;
                let double = self.is_double_click(Part::Tree, branch);
                return double.then_some(Order::Play);
            }
            Part::List => {
                let row = row(layout.list) as usize + self.list_scroll;
                if row >= library.shown().len() {
                    library.rows.clear();
                    return None;
                }
                let (left, width) = layout.columns(library.view).stars;
                let column = [left, layout.list[1], width, layout.list[3]];
                if is_inside(column, self.mouse.0, self.mouse.1) {
                    library.choose_row(row, false, false);
                    let song = library.songs[library.shown()[row]].clone();
                    let clicked = star_at(column, self.mouse.0);
                    // The same star again takes the rating away.
                    let same = library.records.of(&song.path).stars == clicked;
                    library.rate_song(&song, if same { 0 } else { clicked });
                    return Some(Order::ShowDetails);
                }
                let plain = !keys.shift_key() && !keys.control_key();
                library.choose_row(row, keys.shift_key(), keys.control_key());
                return Some(if plain && self.is_double_click(Part::List, row) {
                    Order::Play
                } else {
                    Order::ShowDetails
                });
            }
            Part::TreeBar | Part::ListBar | Part::Play | Part::Add | Part::Choose | Part::More => {}
        }
        None
    }

    fn is_double_click(&mut self, part: Part, row: usize) -> bool {
        let last = self.last_click.take();
        let double = last.is_some_and(|(last_part, last_row, at)| {
            (last_part, last_row) == (part, row) && at.elapsed() < DOUBLE_CLICK
        });
        if !double {
            self.last_click = Some((part, row, Instant::now()));
        }
        double
    }

    fn show_view(&mut self, library: &mut Library, view: View) {
        library.set_view(view);
        (self.tree_scroll, self.list_scroll) = (0, 0);
    }

    /// Opens the form for the chosen smart playlist, or for a new one.
    fn edit_list(&mut self, library: &Library, is_new: bool) {
        let at = library.chosen_list().filter(|_| !is_new);
        let list = at.and_then(|at| library.records.lists.get(at));
        if is_new || list.is_some() {
            let list = list.cloned().unwrap_or(SmartList::fresh());
            self.editor = Some(Editor::new(at, list));
        }
    }

    fn save_list(&mut self, library: &mut Library) {
        if let Some(editor) = self.editor.take() {
            library.save_list(editor.at, editor.list());
            self.list_scroll = 0;
        }
    }

    pub fn mouse_up(&mut self, library: &mut Library) -> Option<Order> {
        let held = self.held.take()?;
        if self.layout().part_at(self.mouse.0, self.mouse.1) != Some(held) {
            return None;
        }
        if let Some(editor) = &self.editor {
            let at = editor.at;
            match held {
                Part::Play => self.save_list(library),
                Part::Add => self.editor = None,
                Part::Choose if at.is_some() => {
                    self.editor = None;
                    library.delete_list(at?);
                }
                _ => {}
            }
            return None;
        }
        match (held, library.view) {
            (Part::Choose, View::Smart) => self.edit_list(library, true),
            (Part::More, View::Smart) => self.edit_list(library, false),
            _ => {}
        }
        match held {
            Part::Play => Some(Order::Play),
            Part::Add => Some(Order::Add),
            Part::Choose if library.view == View::Radio => Some(Order::Paste),
            Part::Choose if library.view == View::Smart => None,
            Part::Choose => Some(Order::ChooseFolder),
            Part::More => match library.view {
                View::Radio => Some(Order::Record),
                View::Smart => None,
                View::Artists | View::Folders => Some(Order::ImportItunes),
            },
            _ => None,
        }
    }

    pub fn wheel(&mut self, up: f32, library: &Library) {
        let rows = (up * 3.0).round() as i64;
        let over_tree = self.mouse.0 < f64::from(self.layout().heading[0]);
        let scroll = if over_tree {
            &mut self.tree_scroll
        } else {
            &mut self.list_scroll
        };
        *scroll = (*scroll as i64 - rows).max(0) as usize;
        self.limit_scrolling(library);
    }

    // ----- Keyboard -----

    /// Letters go to the search, the rest moves through the list.
    pub fn key(&mut self, key: &Key, keys: ModifiersState, library: &mut Library) -> Option<Order> {
        if let Some(editor) = &mut self.editor {
            match key {
                Key::Named(NamedKey::Escape) if editor.is_menu_open() => editor.close_menu(),
                Key::Named(NamedKey::Escape) => self.editor = None,
                Key::Named(NamedKey::Enter) => self.save_list(library),
                _ if keys.control_key() || keys.super_key() => {}
                _ => editor.key(key),
            }
            return None;
        }
        let page = self.layout().rows(self.layout().list).max(1) as i64;
        let steps = match key {
            Key::Named(NamedKey::Enter) if keys.shift_key() => return Some(Order::Add),
            Key::Named(NamedKey::Enter) => return Some(Order::Play),
            Key::Named(NamedKey::Escape) => {
                self.search_for(library, String::new());
                return None;
            }
            Key::Named(NamedKey::Backspace) => {
                let mut search = library.search.clone();
                search.pop();
                self.search_for(library, search);
                return None;
            }
            Key::Named(NamedKey::Space) if library.search.is_empty() => return Some(Order::Pause),
            Key::Named(NamedKey::Space) => {
                self.search_for(library, format!("{} ", library.search));
                return None;
            }
            Key::Character(letter) if keys.control_key() => {
                match letter.to_lowercase().as_str() {
                    "a" => library.choose_all(),
                    "v" => return Some(Order::Paste),
                    number => {
                        if let Ok(stars @ 0..=5) = number.parse() {
                            library.rate_chosen(stars);
                        }
                    }
                }
                return None;
            }
            Key::Character(letters) if !keys.alt_key() && !keys.super_key() => {
                self.search_for(library, format!("{}{letters}", library.search));
                return None;
            }
            Key::Named(NamedKey::ArrowDown) => 1,
            Key::Named(NamedKey::ArrowUp) => -1,
            Key::Named(NamedKey::PageDown) => page,
            Key::Named(NamedKey::PageUp) => -page,
            Key::Named(NamedKey::End) => i64::MAX / 2,
            Key::Named(NamedKey::Home) => i64::MIN / 2,
            _ => return None,
        };
        let count = library.shown().len();
        if count == 0 {
            return None;
        }
        // The first press only makes the cursor visible.
        let steps = match library.rows.is_empty() && steps.abs() == 1 {
            true => 0,
            false => steps,
        };
        let row = (library.cursor as i64 + steps).clamp(0, count as i64 - 1) as usize;
        library.choose_row(row, keys.shift_key(), false);
        let rows = self.layout().rows(self.layout().list).max(1);
        self.list_scroll = self.list_scroll.clamp((row + 1).saturating_sub(rows), row);
        Some(Order::ShowDetails)
    }

    pub fn search_for(&mut self, library: &mut Library, search: String) {
        if search != library.search {
            library.set_search(search);
            (self.tree_scroll, self.list_scroll) = (0, 0);
        }
    }

    // ----- Drawing -----

    pub fn draw(
        &mut self,
        canvas: &mut Canvas,
        library: &Library,
        details: Option<&Details>,
        playing: Option<&std::path::Path>,
    ) {
        self.resized(canvas.width, canvas.height, canvas.zoom);
        self.limit_scrolling(library);
        let layout = self.layout();
        let colors = *canvas.colors;
        let (dim, line) = (canvas.faded(0.6), canvas.faded(0.2));
        let pad = canvas.size(6);
        let inside = |[x, y, w, h]: Area| [x + pad, y, (w - 2 * pad).max(0), h];
        canvas.fill([0, 0, canvas.width, canvas.height], colors.background);

        // The top: the tabs and the search.
        for (area, name, view) in [
            (layout.tabs[0], "Artists", View::Artists),
            (layout.tabs[1], "Folders", View::Folders),
            (layout.tabs[2], "Smart", View::Smart),
            (layout.tabs[3], "Radio", View::Radio),
        ] {
            let is_on = library.view == view;
            let color = if is_on { colors.current } else { dim };
            canvas.text(name, inside(area), Align::Center, color);
            let thick = canvas.size(if is_on { 2 } else { 1 });
            let [x, y, w, h] = area;
            let color = if is_on { colors.current } else { line };
            canvas.fill([x, y + h - thick, w, thick], color);
        }
        frame(canvas, layout.search, line);
        if library.search.is_empty() {
            let hint = match library.view {
                View::Radio => "Type a station name, or paste a web address",
                View::Smart => "Type to search in this playlist",
                _ => "Type to search",
            };
            canvas.text(hint, inside(layout.search), Align::Left, dim);
        } else {
            let text = format!("{}|", library.search);
            canvas.text(&text, inside(layout.search), Align::Left, colors.normal);
            let hint = "Escape clears";
            canvas.text(hint, inside(layout.search), Align::Right, dim);
        }

        // The tree.
        frame(canvas, layout.tree, line);
        let visible = library.visible_branches();
        let [x, y, w, _] = layout.tree;
        let rows = visible.iter().skip(self.tree_scroll);
        for (i, &branch) in rows.take(layout.rows(layout.tree)).enumerate() {
            let top = y + i as i32 * layout.row;
            let chosen = library.is_chosen(branch);
            if chosen {
                let area = [x + 1, top + 1, w - 2, layout.row - 1];
                canvas.fill(area, colors.selected_background);
            }
            let left = x + indent(library.branches[branch].depth, layout.row);
            if library.branches[branch].has_branches {
                let open = library.is_expanded(branch);
                let middle = (left + layout.row / 2, top + layout.row / 2);
                arrow(canvas, middle, open, dim);
            }
            let left = left + layout.row;
            let area = [left, top, (x + w - layout.bar - left).max(0), layout.row];
            let color = if chosen {
                colors.current
            } else {
                colors.normal
            };
            canvas.text(&library.branches[branch].name, area, Align::Left, color);
        }
        scroll_bar(
            canvas,
            &layout,
            layout.tree,
            self.tree_scroll,
            visible.len(),
        );

        if let Some(editor) = &mut self.editor {
            let [x, y, w, h] = layout.tree;
            let left = x + w + layout.tree[0];
            let area = [left, y, (canvas.width - left - x).max(0), h];
            editor.draw(canvas, area, self.mouse, library);
        } else {
            self.draw_list(canvas, &layout, library, playing);
            if let Some(side) = layout.side {
                self.draw_details(canvas, side, &layout, details, library);
            }
        }

        // The bottom.
        let shown = library.shown();
        let status = match library.progress() {
            _ if self.editor.is_some() => "Enter saves, Escape cancels".to_owned(),
            _ if let Some(news) = &self.news => news.clone(),
            _ if library.view == View::Radio => match &library.search_state {
                SearchState::Busy => "Asking radio-browser.info...".to_owned(),
                SearchState::Failed(error) => format!("No answer: {error}"),
                SearchState::Done if shown.is_empty() => "No stations found".to_owned(),
                SearchState::Done if shown.len() == 1 => "1 station".to_owned(),
                SearchState::Done => format!("{} stations", shown.len()),
            },
            Some((_, 0)) => "Looking for music...".to_owned(),
            Some((done, total)) => format!("Reading songs: {done} of {total}"),
            None if library.songs.is_empty() => "No music found. Choose a folder.".to_owned(),
            None => {
                let time = shown.iter().map(|&song| library.songs[song].duration).sum();
                let songs = if shown.len() == 1 { "song" } else { "songs" };
                format!("{} {songs}, {}", shown.len(), format_time(time))
            }
        };
        canvas.text(&status, layout.status, Align::Left, dim);
        let names = match (&self.editor, library.view) {
            (Some(editor), _) if editor.at.is_some() => ["Save", "Cancel", "Delete", ""],
            (Some(_), _) => ["Save", "Cancel", "", ""],
            (None, View::Radio) if self.recording => {
                ["Play", "Add to playlist", "Paste address", "Stop recording"]
            }
            (None, View::Radio) => ["Play", "Add to playlist", "Paste address", "Record"],
            (None, View::Smart) => ["Play", "Add to playlist", "New playlist", "Edit playlist"],
            (None, _) => ["Play", "Add to playlist", "Choose folder", "Import iTunes"],
        };
        let parts = [Part::Play, Part::Add, Part::Choose, Part::More];
        for ((area, name), part) in layout.buttons.into_iter().zip(names).zip(parts) {
            if name.is_empty() {
                continue;
            }
            let held = self.held == Some(part);
            canvas.fill(area, if held { dim } else { line });
            canvas.text(name, inside(area), Align::Center, colors.normal);
        }
    }

    fn draw_list(
        &self,
        canvas: &mut Canvas,
        layout: &Layout,
        library: &Library,
        playing: Option<&std::path::Path>,
    ) {
        let colors = *canvas.colors;
        let (dim, line) = (canvas.faded(0.6), canvas.faded(0.2));
        let top = layout.heading[1];
        let columns = layout.columns(library.view);
        let write = |canvas: &mut Canvas, y: i32, texts: [&str; 6], strong: u32, weak: u32| {
            for (i, (left, width)) in columns.texts.into_iter().enumerate() {
                let color = if i == 1 { strong } else { weak };
                canvas.text(texts[i], [left, y, width, layout.row], Align::Left, color);
            }
            for (text, (left, width)) in [(texts[4], columns.plays), (texts[5], columns.time)] {
                canvas.text(text, [left, y, width, layout.row], Align::Right, weak);
            }
        };
        let names = match library.view {
            View::Radio => ["", "Station", "Genre", "Country", "", "Kbps"],
            _ => ["#", "Title", "Artist", "Album", "Plays", "Length"],
        };
        write(canvas, top, names, dim, dim);
        let star_area = |y: i32| [columns.stars.0, y, columns.stars.1, layout.row];
        if columns.stars.1 > 0 {
            canvas.text("Rating", star_area(top), Align::Left, dim);
        }

        frame(canvas, layout.list, line);
        let [x, y, w, _] = layout.list;
        let shown = library.shown();
        let rows = shown.iter().enumerate().skip(self.list_scroll);
        for (i, (row, &song)) in rows.take(layout.rows(layout.list)).enumerate() {
            let song = &library.items()[song];
            let top = y + i as i32 * layout.row;
            if library.rows.contains(&row) {
                let area = [x + 1, top + 1, w - 2, layout.row - 1];
                canvas.fill(area, colors.selected_background);
            }
            let is_playing = playing == Some(song.path.as_path());
            let (strong, weak) = match is_playing {
                true => (colors.current, colors.current),
                false => (colors.normal, canvas.faded(0.75)),
            };
            let number = match song.track {
                0 => String::new(),
                track => track.to_string(),
            };
            let time = match song.duration.as_secs() {
                0 if song.kbps > 0 => song.kbps.to_string(),
                0 => String::new(),
                _ => format_time(song.duration),
            };
            let record = library.records.of(&song.path);
            let plays = match record.plays {
                0 => String::new(),
                plays => plays.to_string(),
            };
            let texts = [
                &number,
                &song.title,
                &song.artist,
                &song.album,
                &plays,
                &time,
            ];
            write(canvas, top, texts.map(String::as_str), strong, weak);
            if columns.stars.1 > 0 {
                stars(canvas, star_area(top), record.stars, colors.current, line);
            }
        }
        scroll_bar(canvas, layout, layout.list, self.list_scroll, shown.len());
    }

    /// The cover, and the facts below it.
    fn draw_details(
        &mut self,
        canvas: &mut Canvas,
        [x, y, w, h]: Area,
        layout: &Layout,
        details: Option<&Details>,
        library: &Library,
    ) {
        let row = layout.row;
        let colors = *canvas.colors;
        let (dim, line) = (canvas.faded(0.6), canvas.faded(0.2));
        let pad = canvas.size(6);
        let art_height = w.min(h / 2).max(0);
        frame(canvas, [x, y, w, art_height], line);
        let Some(details) = details else {
            let text = match library.view {
                View::Radio => "Choose a station",
                _ => "Choose a song",
            };
            canvas.text(text, [x, y, w, art_height], Align::Center, dim);
            return;
        };
        let space = (w - 2, art_height - 2);
        if let Some(art) = &details.art
            && space.0 > 0
            && space.1 > 0
        {
            if self.art_space != space {
                self.art = Some(art.fitted(space.0, space.1));
                self.art_space = space;
            }
            if let Some(art) = &self.art {
                let left = x + (w - art.width) / 2;
                canvas.picture(art, (left, y + (art_height - art.height) / 2));
            }
        } else {
            canvas.text("No cover", [x, y, w, art_height], Align::Center, dim);
        }

        let mut top = y + art_height + pad;
        let names = canvas.size(88).min(w / 2);
        let write = |canvas: &mut Canvas, y: i32, name: &str, value: &str| {
            canvas.text(name, [x, y, names - pad, row], Align::Left, dim);
            let area = [x + names, y, w - names, row];
            canvas.text(value, area, Align::Left, colors.normal);
        };
        let mut facts = Vec::new();
        if let Some(song) = &details.song {
            let record = library.records.of(&song.path);
            write(canvas, layout.stars[0][1], "Rating", "");
            stars(canvas, layout.stars[0], record.stars, colors.current, line);
            if let Some(album) = song.album_key() {
                // The average of the songs is fainter than your own rating.
                let (count, is_yours) = library.album_stars(&album);
                let color = if is_yours { colors.current } else { dim };
                write(canvas, layout.stars[1][1], "Album rating", "");
                stars(canvas, layout.stars[1], count, color, line);
            }
            top += 2 * row;
            facts.push(("Plays", record.plays.to_string()));
            facts.push(("Last played", time_ago(record.last_played)));
        }
        facts.extend(details.facts.iter().cloned());
        let fits = ((y + h - top) / row.max(1)).max(0) as usize;
        for (i, (name, value)) in facts.iter().take(fits).enumerate() {
            write(canvas, top + i as i32 * row, name, value);
        }
    }
}

/// How far a branch of the tree is moved to the right.
fn indent(depth: usize, row: i32) -> i32 {
    depth as i32 * row * 3 / 4
}

/// Draws the outline of an area.
pub fn frame(canvas: &mut Canvas, [x, y, w, h]: Area, color: u32) {
    for side in [
        [x, y, w, 1],
        [x, y + h - 1, w, 1],
        [x, y, 1, h],
        [x + w - 1, y, 1, h],
    ] {
        canvas.fill(side, color);
    }
}

/// A small triangle: down when open, right when closed.
fn arrow(canvas: &mut Canvas, (x, y): (i32, i32), open: bool, color: u32) {
    let size = canvas.size(4);
    for i in 0..size {
        let long = (size - i) * 2 - 1;
        let (across, along) = (i - size / 2, i + 1 - size);
        let area = if open {
            [x + along, y + across, long, 1]
        } else {
            [x + across, y + along, 1, long]
        };
        canvas.fill(area, color);
    }
}

fn scroll_bar(canvas: &mut Canvas, layout: &Layout, area: Area, scroll: usize, count: usize) {
    let rows = layout.rows(area);
    if count <= rows {
        return;
    }
    let [x, y, w, h] = area;
    let part = |row: usize| (row as i64 * i64::from(h) / count as i64) as i32;
    let tall = part(rows).max(canvas.size(16)).min(h);
    let top = part(scroll).min(h - tall);
    let color = canvas.faded(0.5);
    let thin = layout.bar / 2;
    canvas.fill([x + w - thin - 1, y + top, thin, tall], color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fonts::Fonts, library::Song, skin::Skin};

    #[test]
    fn any_window_size_works() {
        let colors = &Skin::built_in().list_colors;
        let library = Library::new();
        let details = Details {
            path: "x".into(),
            song: Some(Song::default()),
            facts: vec![("Title", "x".to_owned())],
            art: Some(Picture::new(30, 20)),
        };
        for (width, height) in [(1, 1), (30, 9), (40, 700), (1500, 20), (1000, 700)] {
            for zoom in [1.0, 2.5] {
                let mut canvas = Canvas {
                    pixels: &mut vec![0; (width * height) as usize],
                    width,
                    height,
                    zoom,
                    fonts: &mut Fonts::none(),
                    colors,
                };
                let mut window = LibraryWindow::new();
                window.draw(&mut canvas, &library, Some(&details), None);
                window.editor = Some(Editor::new(None, SmartList::fresh()));
                window.draw(&mut canvas, &library, Some(&details), None);
            }
        }
    }
}
