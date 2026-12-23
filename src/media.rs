//! Media keys, and the player controls that desktops show.
//!
//! On Linux these don't send key presses to the player. The desktop talks to
//! it over D-Bus, a message service that connects programs, in a language
//! called MPRIS. It says which methods a player has ("PlayPause", "Next") and
//! what it tells about itself ("PlaybackStatus", "Metadata").

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, mpsc},
    time::Duration,
};

use winit::event_loop::EventLoopProxy;
use zbus::{ObjectPath, OwnedVariant, Variant};

use crate::dialogs::Event;

const PATH: &str = "/org/mpris/MediaPlayer2";

/// What the desktop asks us to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Quit,
    Next,
    Previous,
    Play,
    Pause,
    PlayPause,
    Stop,
    /// By this many microseconds, which can be negative.
    SeekBy(i64),
    SeekTo(Duration),
    Volume(f32),
    Shuffle(bool),
    Repeat(bool),
    Open(String),
}

/// What the desktop can know about us.
#[derive(Clone, Default, PartialEq)]
pub struct Now {
    pub status: &'static str,
    /// A number for the track, or nothing when there is none.
    pub track: Option<u64>,
    pub title: String,
    pub artist: String,
    pub address: String,
    pub length: Duration,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: bool,
}

type Shared = Arc<Mutex<(Now, Duration)>>;

/// Our side of the connection.
pub struct Media {
    shared: Shared,
    changed: mpsc::Sender<()>,
}

impl Media {
    /// Connects on a thread of its own. Without D-Bus, nothing happens.
    pub fn new(events: EventLoopProxy<Event>) -> Self {
        let shared = Shared::default();
        let (changed, changes) = mpsc::channel();
        let for_thread = shared.clone();
        std::thread::spawn(move || {
            if let Err(error) = serve(for_thread, events, changes) {
                eprintln!("Media keys won't work: {error}");
            }
        });
        Self { shared, changed }
    }

    pub fn update(&self, now: Now, position: Duration) {
        let mut shared = lock(&self.shared);
        shared.1 = position;
        if shared.0 != now {
            shared.0 = now;
            let _ = self.changed.send(());
        }
    }
}

fn lock(shared: &Shared) -> MutexGuard<'_, (Now, Duration)> {
    shared.lock().expect("no thread crashed")
}

fn serve(
    shared: Shared,
    events: EventLoopProxy<Event>,
    changes: mpsc::Receiver<()>,
) -> zbus::Result<()> {
    let player = Player {
        shared: shared.clone(),
        events: events.clone(),
    };
    // The D-Bus library is "async": calling its functions only makes a plan,
    // and `block_on` carries it out and waits for the result.
    let build = |name: String| {
        let builder = zbus::connection::Builder::session()
            .serve_at(PATH, Root(events.clone()))
            .serve_at(PATH, player.clone())
            .name(name);
        zbus::block_on(builder.build())
    };
    let name = "org.mpris.MediaPlayer2.llamp".to_owned();
    let connection = match build(name.clone()) {
        // A second player needs a name of its own.
        Err(zbus::Error::NameTaken) => build(format!("{name}.instance{}", std::process::id()))?,
        other => other?,
    };
    let server = connection.object_server();
    let interface = zbus::block_on(server.interface::<_, Player>(PATH))?;
    // While this waits, the library answers questions on its own thread.
    while changes.recv().is_ok() {
        while changes.try_recv().is_ok() {}
        zbus::block_on(async {
            let player = interface.get().await;
            let emitter = interface.signal_emitter();
            player.playback_status_changed(emitter).await?;
            player.metadata_changed(emitter).await?;
            player.volume_changed(emitter).await?;
            player.shuffle_changed(emitter).await?;
            player.loop_status_changed(emitter).await
        })?;
    }
    Ok(())
}

struct Root(EventLoopProxy<Event>);

/// The names of methods and properties come from the MPRIS standard. The
/// macro turns `can_quit` into `CanQuit`.
#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {}
    fn quit(&self) {
        let _ = self.0.send_event(Event::Media(Command::Quit));
    }
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> &str {
        "Llamp"
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        "llamp"
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        ["file", "http", "https"].map(str::to_owned).to_vec()
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        ["audio/mpeg", "audio/flac", "audio/ogg", "audio/mp4"]
            .map(str::to_owned)
            .to_vec()
    }
}

#[derive(Clone)]
struct Player {
    shared: Shared,
    events: EventLoopProxy<Event>,
}

impl Player {
    fn send(&self, command: Command) {
        let _ = self.events.send_event(Event::Media(command));
    }

    fn now(&self) -> Now {
        lock(&self.shared).0.clone()
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn next(&self) {
        self.send(Command::Next);
    }
    fn previous(&self) {
        self.send(Command::Previous);
    }
    fn pause(&self) {
        self.send(Command::Pause);
    }
    fn play_pause(&self) {
        self.send(Command::PlayPause);
    }
    fn stop(&self) {
        self.send(Command::Stop);
    }
    fn play(&self) {
        self.send(Command::Play);
    }
    fn seek(&self, offset: i64) {
        self.send(Command::SeekBy(offset));
    }
    fn set_position(&self, _track: ObjectPath<'_>, position: i64) {
        if let Ok(position) = position.try_into() {
            self.send(Command::SeekTo(Duration::from_micros(position)));
        }
    }
    fn open_uri(&self, address: String) {
        self.send(Command::Open(address));
    }

    #[zbus(property)]
    fn playback_status(&self) -> String {
        match self.now().status {
            "" => "Stopped".to_owned(),
            status => status.to_owned(),
        }
    }
    #[zbus(property)]
    fn loop_status(&self) -> String {
        if self.now().repeat {
            "Playlist"
        } else {
            "None"
        }
        .to_owned()
    }
    #[zbus(property)]
    fn set_loop_status(&self, status: String) {
        self.send(Command::Repeat(status != "None"));
    }
    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.now().shuffle
    }
    #[zbus(property)]
    fn set_shuffle(&self, on: bool) {
        self.send(Command::Shuffle(on));
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.now().volume.into()
    }
    #[zbus(property)]
    fn set_volume(&self, volume: f64) {
        self.send(Command::Volume(volume as f32));
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedVariant> {
        let now = self.now();
        let mut facts: Vec<(&str, Variant)> = Vec::new();
        if let Some(track) = now.track
            && let Ok(path) = ObjectPath::try_from(format!("/org/llamp/track/{track}"))
        {
            facts.push(("mpris:trackid", path.into()));
            facts.push(("xesam:title", now.title.into()));
            facts.push(("xesam:url", now.address.into()));
            if !now.artist.is_empty() {
                facts.push(("xesam:artist", vec![now.artist].into()));
            }
            if !now.length.is_zero() {
                facts.push(("mpris:length", (now.length.as_micros() as i64).into()));
            }
        }
        facts
            .into_iter()
            .filter_map(|(name, value)| Some((name.to_owned(), value.try_into().ok()?)))
            .collect()
    }
    /// Programs ask for this when they need it, so changes aren't announced.
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        lock(&self.shared).1.as_micros() as i64
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}
