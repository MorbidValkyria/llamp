//! Llamp: a small Winamp-style music player.
//!
//! This file opens the window, passes on what happens to it, and puts the
//! finished picture on the screen. The player itself lives in `app.rs`.

mod analyzer;
mod app;
mod canvas;
mod dialogs;
mod equalizer;
mod equalizer_panel;
mod fonts;
mod frame;
mod itunes;
mod library;
mod library_window;
mod media;
mod menu;
mod player;
mod playlist;
mod playlist_panel;
mod radio;
mod recorder;
mod records;
mod session;
mod shortcuts;
mod skin;
mod smart;
mod smart_editor;
mod stations;
mod sway;
mod text;
mod ui;
mod visualizer;

use std::{
    path::{Path, PathBuf},
    rc::Rc,
    time::Instant,
};

use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalSize},
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, NamedKey},
    window::{Fullscreen, Window, WindowAttributes, WindowId},
};

use app::{App, Request, TICK};
use canvas::Canvas;
use dialogs::{DialogLog, Event};
use fonts::Fonts;
use frame::Frame;
use session::Session;
use skin::Skin;
use visualizer::Small;

/// `Result` with any kind of error, which is enough for messages.
type Result<T, E = Box<dyn std::error::Error>> = std::result::Result<T, E>;

const HELP: &str = "\
Usage: llamp [--skin SKIN.wsz] [FILES, FOLDERS, PLAYLISTS OR WEB ADDRESSES...]

Without any, it goes on where you left off.

Keys:
  Z X C V B     previous, play, pause, stop, next
  Left, Right   go back or forward 5 seconds
  Up, Down      volume (the mouse wheel works too)
  L, Shift+L    play files, play a folder
  E, P          show or hide the equalizer, the playlist
  G             open or close the visualizer window
  J             open or close the library
  Enter, Delete play or remove the selected tracks
  Ctrl+A        select all tracks
  S, R          shuffle, repeat
  Ctrl+1 to 5   rate the song, Ctrl+0 removes the rating
  Shift+R       record the radio, or stop recording
  K             choose a skin (or click the top left corner)
  T             elapsed or remaining time
  D             window size: 1x, 2x, 3x
  F1            show these keys in a window
  W             roll up to just the title bar (or double-click it)

In the visualizer window:
  1             everything
  2, 3, 4, 5    spectrum, spectrogram, waves, levels (or click)
  F             full screen

In the library:
  Letters       search
  Enter         play what is chosen, or the whole list
  Shift+Enter   add it to the playlist";

/// The desktop's side of a window.
struct Screen {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
}

impl Screen {
    fn open(event_loop: &ActiveEventLoop, attributes: WindowAttributes) -> Result<Self> {
        let window = Rc::new(event_loop.create_window(attributes)?);
        let context = softbuffer::Context::new(window.clone())?;
        let surface = softbuffer::Surface::new(&context, window.clone())?;
        window.request_redraw();
        Ok(Self { window, surface })
    }

    /// Lets `paint` fill the pixels, given the width and height, and then
    /// puts them on the screen.
    fn show(&mut self, paint: impl FnOnce(&mut [u32], usize, usize)) -> Result<()> {
        let PhysicalSize { width, height } = self.window.inner_size();
        let (Ok(w), Ok(h)) = (width.try_into(), height.try_into()) else {
            return Ok(()); // a window with no size has nothing to show
        };
        self.surface.resize(w, h)?;
        let mut buffer = self.surface.buffer_mut()?;
        paint(&mut buffer, width as usize, height as usize);
        self.window.pre_present_notify();
        buffer.present()?;
        Ok(())
    }
}

/// This name lets the desktop recognize a window, on Wayland and X11.
fn with_name(attributes: WindowAttributes, name: &str) -> WindowAttributes {
    use winit::platform::wayland::WindowAttributesExtWayland;
    WindowAttributesExtWayland::with_name(attributes, name, name)
}

struct Shell {
    app: App,
    screen: Option<Screen>,
    /// The second window, while it is open.
    visualizer: Option<Screen>,
    library: Option<Screen>,
    shortcuts: Option<Screen>,
    fonts: Fonts,
    /// What the window shows now, except for the small visualizer.
    frame: Frame,
    /// The same, already scaled up, with its width and height.
    scaled: (Vec<u32>, usize, usize),
    /// When to paint the next frame.
    next_frame: Instant,
    /// What the visualizers were doing last time: is anything moving, and
    /// which small one is on screen?
    visuals: (bool, Option<Small>),
    /// When the visualizers move on.
    next_visual: Instant,
    odd: bool,
}

impl Shell {
    fn window_size(&self) -> LogicalSize<u32> {
        let scale = self.app.scale;
        LogicalSize::new(ui::WIDTH as u32 * scale, self.app.height() as u32 * scale)
    }

    fn open_window(&mut self, event_loop: &ActiveEventLoop) -> Result<Screen> {
        // Leave a little room for bars and panels. We can't know which screen
        // the window will open on, so make it fit the smallest.
        let smallest = event_loop
            .available_monitors()
            .map(|m| f64::from(m.size().height) / m.scale_factor())
            .filter(|&height| height > 0.0)
            .reduce(f64::min);
        if let Some(height) = smallest {
            self.app.fit_screen(height * 0.92);
        }

        let attributes = Window::default_attributes()
            .with_title("Llamp")
            .with_inner_size(self.window_size())
            // The skin draws its own title bar. A window that can't be
            // resized also floats by itself on tiling desktops like Sway.
            .with_decorations(false)
            .with_resizable(false);
        Screen::open(event_loop, with_name(attributes, "llamp"))
    }

    /// Opens or closes the other windows, if `app` changed its mind.
    fn sync_windows(&mut self, event_loop: &ActiveEventLoop) {
        // Windows that can be resized are tiled by Sway, the others float.
        for (wanted, window, title, name, width, height, resizable) in [
            (
                &mut self.app.visualizer_open,
                &mut self.visualizer,
                "Llamp visualizer",
                "llamp-visualizer",
                640,
                480,
                true,
            ),
            (
                &mut self.app.library.open,
                &mut self.library,
                "Llamp library",
                "llamp-library",
                1100,
                680,
                true,
            ),
            (
                &mut self.app.shortcuts_open,
                &mut self.shortcuts,
                "Llamp shortcuts",
                "llamp-shortcuts",
                shortcuts::WIDTH,
                shortcuts::HEIGHT,
                false,
            ),
        ] {
            if !*wanted {
                *window = None; // dropping a window closes it
            } else if window.is_none() {
                let attributes = Window::default_attributes()
                    .with_title(title)
                    .with_resizable(resizable)
                    .with_inner_size(LogicalSize::new(width, height));
                match Screen::open(event_loop, with_name(attributes, name)) {
                    Ok(screen) => *window = Some(screen),
                    Err(error) => {
                        eprintln!("Can't open the window: {error}");
                        *wanted = false;
                    }
                }
            }
        }
    }

    /// Does what the player asked for since the last time.
    fn handle_requests(&mut self, event_loop: &ActiveEventLoop) {
        for request in std::mem::take(&mut self.app.requests) {
            let Some(screen) = &self.screen else { return };
            match request {
                Request::Resize => {
                    let _ = screen.window.request_inner_size(self.window_size());
                }
                Request::Drag => {
                    let _ = screen.window.drag_window();
                }
                Request::Minimize => screen.window.set_minimized(true),
                Request::Close => event_loop.exit(),
            }
        }
    }

    /// Paints a new frame, and asks for a redraw only if it differs from the
    /// last one. This keeps the processor nearly idle.
    fn refresh(&mut self) {
        self.next_frame = Instant::now() + TICK;
        let frame = self.app.paint();
        if frame != self.frame {
            self.frame = frame;
            self.scaled = Default::default();
            if let Some(screen) = &self.screen {
                screen.window.request_redraw();
            }
        }
    }

    fn show(&mut self) -> Result<()> {
        let Some(screen) = &mut self.screen else {
            return Ok(());
        };
        let small = self.app.paint_visualizer();
        let size = (self.frame.picture.width, self.frame.picture.height);
        screen.show(|pixels, width, height| {
            // Scaling and writing titles is slow. While only the visualizer
            // moves, the last result can be used again.
            let (scaled, w, h) = &mut self.scaled;
            if (*w, *h) != (width, height) {
                (*w, *h) = (width, height);
                scaled.resize(width * height, 0);
                self.frame.show(scaled, width, height, &mut self.fonts);
            }
            pixels.copy_from_slice(scaled);
            if let Some(small) = small {
                let [x, y, ..] = ui::VISUALIZER;
                frame::overlay(pixels, (width, height), size, &small, (x, y));
            }
        })
    }

    fn show_visualizer(&mut self) -> Result<()> {
        let Some(screen) = &mut self.visualizer else {
            return Ok(());
        };
        let zoom = screen.window.scale_factor() as f32;
        screen.show(|pixels, width, height| {
            let mut canvas = Canvas {
                pixels,
                width: width as i32,
                height: height as i32,
                zoom,
                fonts: &mut self.fonts,
                colors: &self.app.skin.list_colors,
            };
            canvas.draw(self.app.mode, &self.app.analyzer);
        })
    }

    fn show_library(&mut self) -> Result<()> {
        let Some(screen) = &mut self.library else {
            return Ok(());
        };
        let zoom = screen.window.scale_factor() as f32;
        let playing = self.app.playing_file().map(Path::to_owned);
        screen.show(|pixels, width, height| {
            let mut canvas = Canvas {
                pixels,
                width: width as i32,
                height: height as i32,
                zoom,
                fonts: &mut self.fonts,
                colors: &self.app.skin.list_colors,
            };
            let state = &mut self.app.library;
            let details = state.details.as_deref();
            let playing = playing.as_deref();
            state
                .window
                .draw(&mut canvas, &state.library, details, playing);
        })
    }

    fn show_shortcuts(&mut self) -> Result<()> {
        let Some(screen) = &mut self.shortcuts else {
            return Ok(());
        };
        let zoom = screen.window.scale_factor() as f32;
        screen.show(|pixels, width, height| {
            shortcuts::draw(&mut Canvas {
                pixels,
                width: width as i32,
                height: height as i32,
                zoom,
                fonts: &mut self.fonts,
                colors: &self.app.skin.list_colors,
            });
        })
    }

    fn shortcuts_event(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.show_shortcuts() {
                    eprintln!("Can't draw: {error}");
                }
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(screen) = &self.shortcuts {
                    screen.window.request_redraw();
                }
            }
            WindowEvent::CloseRequested
            | WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } => self.app.shortcuts_open = false,
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                match &event.logical_key {
                    Key::Named(NamedKey::Escape) => self.app.shortcuts_open = false,
                    key => self.app.key(key), // try them out!
                }
            }
            _ => {}
        }
    }

    fn library_event(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.app.library.open = false,
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.show_library() {
                    eprintln!("Can't draw: {error}");
                }
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.app.library.changed = true;
            }
            WindowEvent::ModifiersChanged(keys) => self.app.modifiers = keys.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                self.app.library_key(&event.logical_key);
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.app.library_mouse_moved(position.x, position.y);
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => self.app.library_mouse_down(),
                ElementState::Released => self.app.library_mouse_up(),
            },
            WindowEvent::MouseWheel { delta, .. } => self.app.library_wheel(wheel_steps(delta)),
            _ => {}
        }
    }

    fn visualizer_event(&mut self, event: WindowEvent) {
        let Some(screen) = &self.visualizer else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => self.app.visualizer_open = false,
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.show_visualizer() {
                    eprintln!("Can't draw: {error}");
                }
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                screen.window.request_redraw();
            }
            WindowEvent::ModifiersChanged(keys) => self.app.modifiers = keys.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                match &event.logical_key {
                    Key::Character(letter) if letter.eq_ignore_ascii_case("f") => {
                        let is_full = screen.window.fullscreen().is_some();
                        let full = (!is_full).then_some(Fullscreen::Borderless(None));
                        screen.window.set_fullscreen(full);
                    }
                    key => self.app.visualizer_key(key),
                }
                self.redraw_visualizer();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                self.app.mode = self.app.mode.next();
                self.redraw_visualizer();
            }
            _ => {}
        }
    }

    fn redraw_visualizer(&self) {
        if let Some(screen) = &self.visualizer {
            screen.window.request_redraw();
        }
    }
}

/// How far a mouse wheel turned up. Touchpads count in pixels instead.
fn wheel_steps(delta: MouseScrollDelta) -> f32 {
    match delta {
        MouseScrollDelta::LineDelta(_, y) => y,
        MouseScrollDelta::PixelDelta(p) => p.y as f32 / 20.0,
    }
}

/// winit calls these when something happens.
impl ApplicationHandler<Event> for Shell {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.screen.is_some() {
            return;
        }
        match self.open_window(event_loop) {
            Ok(screen) => self.screen = Some(screen),
            Err(error) => {
                eprintln!("Can't open a window: {error}");
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let belongs_to = |screen: &Option<Screen>| {
            let window = screen.as_ref().map(|screen| screen.window.id());
            window == Some(id)
        };
        if !matches!(event, WindowEvent::RedrawRequested) {
            self.next_frame = Instant::now(); // it may change what we show
        }
        if belongs_to(&self.visualizer) {
            return self.visualizer_event(event);
        } else if belongs_to(&self.library) {
            return self.library_event(event);
        } else if belongs_to(&self.shortcuts) {
            return self.shortcuts_event(event);
        } else if !belongs_to(&self.screen) {
            return; // the last words of a window that is already closed
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.show() {
                    eprintln!("Can't draw: {error}");
                }
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(screen) = &self.screen {
                    screen.window.request_redraw();
                }
            }
            WindowEvent::CursorLeft { .. } => self.app.mouse_left(),
            WindowEvent::Focused(focused) => self.app.focused = focused,
            WindowEvent::ModifiersChanged(keys) => self.app.modifiers = keys.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                self.app.key(&event.logical_key);
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(screen) = &self.screen {
                    // The width never changes shape, so it gives the scale
                    // even in the middle of a resize.
                    let width = f64::from(screen.window.inner_size().width.max(1));
                    let scale = width / f64::from(ui::WIDTH);
                    self.app.mouse_moved(position.x / scale, position.y / scale);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => self.app.mouse_down(),
                ElementState::Released => self.app.mouse_up(),
            },
            WindowEvent::MouseWheel { delta, .. } => self.app.wheel(wheel_steps(delta)),
            WindowEvent::DroppedFile(path) => self.app.dropped(path),
            _ => {}
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: Event) {
        self.app.receive(event);
        self.next_frame = Instant::now();
    }

    /// Runs after each batch of events, just before going back to sleep.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.app.update();
        self.handle_requests(event_loop);
        self.sync_windows(event_loop);
        if std::mem::take(&mut self.app.library.changed)
            && let Some(screen) = &self.library
        {
            screen.window.request_redraw();
        }
        let now = Instant::now();
        if now >= self.next_frame {
            self.refresh();
        }
        let wait = self.app.next_update();
        let is_animated = wait.is_some_and(|wait| wait < TICK);
        // When the music ends, one more redraw clears the last bars.
        let visuals = (self.app.has_visuals(), self.app.small_shown());
        let changed = visuals != self.visuals;
        if (is_animated && now >= self.next_visual) || changed {
            self.visuals = visuals;
            self.next_visual = now + wait.unwrap_or(TICK);
            self.redraw_visualizer();
            // With both on screen, the small one moves every second time.
            self.odd = !self.odd;
            if (self.odd || changed || self.visualizer.is_none())
                && let Some(screen) = &self.screen
            {
                screen.window.request_redraw();
            }
        }
        event_loop.set_control_flow(match wait {
            Some(_) if is_animated => ControlFlow::WaitUntil(self.next_frame.min(self.next_visual)),
            Some(_) => ControlFlow::WaitUntil(self.next_frame),
            None => ControlFlow::Wait,
        });
    }
}

fn main() -> Result<()> {
    let mut skin = None;
    let mut paths = Vec::new();
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        if argument == "--help" || argument == "-h" {
            println!("{HELP}");
            return Ok(());
        } else if argument == "--skin" {
            let path = arguments.next().ok_or("--skin needs a file after it")?;
            let loaded = Skin::load(Path::new(&path))
                .map_err(|e| format!("can't load skin {}: {e}", path.display()))?;
            skin = Some((loaded, PathBuf::from(path)));
        } else {
            paths.push(PathBuf::from(argument));
        }
    }

    log::set_logger(&DialogLog)?;
    log::set_max_level(log::LevelFilter::Error);
    let event_loop = EventLoop::with_user_event().build()?;
    let mut app = App::new(event_loop.create_proxy(), Skin::built_in());
    let folders: Vec<PathBuf> = paths.iter().filter(|path| path.is_dir()).cloned().collect();
    if !folders.is_empty() {
        app.set_library_folders(folders);
    }
    let session = Session::load();
    app.restore_settings(&session);
    if let Some((skin, file)) = skin {
        app.set_skin(skin, Some(&file));
    }
    if paths.is_empty() {
        app.restore_playlist(&session);
    } else {
        app.play_music(&paths);
    }
    let mut shell = Shell {
        frame: app.paint(),
        app,
        screen: None,
        visualizer: None,
        library: None,
        shortcuts: None,
        fonts: Fonts::load(),
        scaled: Default::default(),
        next_frame: Instant::now(),
        next_visual: Instant::now(),
        odd: false,
        visuals: (false, None),
    };
    let result = event_loop.run_app(&mut shell);
    shell.app.close();
    result?;
    Ok(())
}
