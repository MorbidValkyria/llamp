//! Internet radio: a file that never ends, sent over the web.
//!
//! One thread per station connects, decodes the sound and puts it in a queue
//! of several seconds. The sound card takes it out at the other end. When the
//! network hiccups, only the queue gets shorter.

use std::{
    collections::HashMap,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
    },
    time::{Duration, Instant},
};

use rodio::{ChannelCount, Decoder, SampleRate, Source};
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig},
};

use crate::recorder::Tape;

/// Samples travel through the queue in pieces of this size.
const PIECE: usize = 4096;
/// The queue holds this many pieces, about 9 seconds of stereo.
const QUEUE: usize = 200;
/// How many pieces it takes to start: about a second.
const ENOUGH: usize = 22;

pub fn is_address(path: &Path) -> bool {
    let start = |scheme: &str| {
        let bytes = path.as_os_str().as_encoded_bytes();
        bytes
            .get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme.as_bytes()))
    };
    start("http://") || start("https://")
}

/// Sets up web access. It gives up on a server that stays silent.
pub fn web() -> Agent {
    // Trust the same organizations to vouch for a website as the rest of
    // the computer does.
    let encryption = TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    Agent::config_builder()
        .user_agent(concat!("Llamp/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(10)))
        .timeout_per_read(Some(Duration::from_secs(15)))
        .tls_config(encryption)
        .build()
        .into()
}

pub enum Status {
    Connecting,
    /// There is sound. The player takes it out and plays it.
    Ready(Option<RadioSound>),
    Failed(String),
}

/// What a station tells about itself.
#[derive(Clone, Default)]
pub struct About {
    pub name: String,
    /// The song that is on now.
    pub song: String,
    pub kbps: u32,
}

struct Shared {
    stop: AtomicBool,
    /// Pieces in the queue.
    queued: AtomicUsize,
    /// Has the queue run dry?
    waiting: AtomicBool,
    status: Mutex<Status>,
    about: Mutex<About>,
    tape: Mutex<Tape>,
}

/// A connection to a station. Dropping it hangs up.
pub struct Stream(Arc<Shared>);

impl Stream {
    pub fn open(address: String) -> Self {
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            queued: AtomicUsize::new(0),
            waiting: AtomicBool::new(true),
            status: Mutex::new(Status::Connecting),
            about: Mutex::default(),
            tape: Mutex::default(),
        });
        let for_thread = shared.clone();
        std::thread::spawn(move || {
            if let Err(error) = receive(&address, &for_thread) {
                *for_thread.status.lock().expect("no thread crashed") = Status::Failed(error);
            }
        });
        Self(shared)
    }

    pub fn about(&self) -> About {
        self.0.about.lock().expect("no thread crashed").clone()
    }

    pub fn is_waiting(&self) -> bool {
        self.0.waiting.load(Ordering::Relaxed)
    }

    /// The recorder. Remember to stop it before hanging up.
    pub fn tape(&self) -> MutexGuard<'_, Tape> {
        self.0.tape.lock().expect("no thread crashed")
    }

    /// The sound, once, when it is ready. An error means the station is gone.
    pub fn sound(&self) -> Result<Option<RadioSound>, String> {
        match &mut *self.0.status.lock().expect("no thread crashed") {
            Status::Connecting => Ok(None),
            Status::Ready(sound) => Ok(sound.take()),
            Status::Failed(error) => Err(error.clone()),
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

/// Keeps the queue filled until the player hangs up. Stations do drop
/// listeners now and then, so it calls back a few times.
fn receive(address: &str, shared: &Arc<Shared>) -> Result<(), String> {
    let web = web();
    let mut queue: Option<(SyncSender<Vec<f32>>, ChannelCount, SampleRate)> = None;
    let mut failures = 0;
    loop {
        let started = Instant::now();
        let error = match connect(&web, address, shared) {
            Ok(mut sound) => {
                let format = (sound.channels(), sound.sample_rate());
                let sender = match &queue {
                    None => {
                        let (sender, receiver) = sync_channel(QUEUE);
                        let radio = RadioSound::new(receiver, shared.clone(), format);
                        *shared.status.lock().expect("no thread crashed") =
                            Status::Ready(Some(radio));
                        queue = Some((sender.clone(), format.0, format.1));
                        sender
                    }
                    Some((sender, channels, rate)) if (*channels, *rate) == format => {
                        sender.clone()
                    }
                    Some(_) => return Err("the station changed its format".to_owned()),
                };
                loop {
                    let piece: Vec<f32> = sound.by_ref().take(PIECE).collect();
                    // Half a piece would swap left and right.
                    if piece.len() < PIECE {
                        break;
                    }
                    shared.queued.fetch_add(1, Ordering::Relaxed);
                    // This waits while the queue is full.
                    if sender.send(piece).is_err() || shared.stop.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                }
                "the station stopped sending".to_owned()
            }
            Err(error) => error,
        };
        if shared.stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        // It did well for a while, so this is a new problem.
        if started.elapsed() > Duration::from_secs(20) {
            failures = 0;
        }
        failures += 1;
        // An address that never worked isn't worth much patience.
        if failures >= if queue.is_some() { 5 } else { 2 } {
            return Err(error);
        }
        std::thread::sleep(Duration::from_millis(500 * failures));
    }
}

/// Opens an address and starts to decode what it sends.
fn connect(web: &Agent, address: &str, shared: &Arc<Shared>) -> Result<Decoder<Body>, String> {
    let mut address = address.to_owned();
    // Many addresses lead to a small text file with the real one in it.
    for _ in 0..4 {
        let answer = web
            .get(&address)
            .header("Icy-MetaData", "1")
            .call()
            .map_err(|error| error.to_string())?;
        let headers: HashMap<String, String> = answer
            .headers()
            .iter()
            .map(|(name, value)| {
                let value = String::from_utf8_lossy(value.as_bytes()).trim().to_owned();
                (name.as_str().to_lowercase(), value)
            })
            .collect();
        let header = |name: &str| headers.get(name).map_or("", String::as_str);
        let kind = header("content-type").to_lowercase();
        let body = answer.into_body().into_reader();

        let ending = address.split(['?', '#']).next().unwrap_or_default();
        let ending = ending.to_lowercase();
        let is_sound = kind.starts_with("audio/") && !kind.contains("url") && !kind.contains("pls");
        if kind.contains("mpegurl")
            || kind.contains("scpls")
            || !is_sound
                && [".pls", ".m3u", ".m3u8"]
                    .iter()
                    .any(|e| ending.ends_with(e))
        {
            let mut text = Vec::new();
            let mut start = body.take(64 * 1024);
            start.read_to_end(&mut text).map_err(|e| e.to_string())?;
            address = address_in(&String::from_utf8_lossy(&text))?;
            continue;
        }
        if kind.starts_with("text/") {
            return Err("this address is a web page, not a station".to_owned());
        }

        {
            let mut about = shared.about.lock().expect("no thread crashed");
            about.name = header("icy-name").to_owned();
            // Some send two numbers, as in "128,128".
            let kbps = header("icy-br").split(',').next().unwrap_or_default();
            about.kbps = kbps.trim().parse().unwrap_or(0);
        }
        let gap = header("icy-metaint").parse().unwrap_or(0);
        let hint = match kind.as_str() {
            kind if kind.contains("aac") => "aac",
            kind if kind.contains("ogg") => "ogg",
            kind if kind.contains("flac") => "flac",
            _ => "mp3",
        };
        // The others need their first few bytes in every file.
        let extension = if matches!(hint, "mp3" | "aac") {
            hint
        } else {
            ""
        };
        let mut tape = shared.tape.lock().expect("no thread crashed");
        tape.tune_in(extension, header("icy-name"));
        drop(tape);
        let body = Body {
            inner: Mutex::new(Box::new(body)),
            shared: shared.clone(),
            gap,
            left: gap,
        };
        return Decoder::builder()
            .with_data(body)
            .with_hint(hint)
            .with_seekable(false)
            .build()
            .map_err(|error| error.to_string());
    }
    Err("the address keeps pointing somewhere else".to_owned())
}

/// Finds the first web address in a `.m3u` or `.pls` file.
fn address_in(text: &str) -> Result<String, String> {
    if text.contains("#EXT-X-") {
        // HLS, a different system that sends lots of tiny files.
        return Err("this kind of station (HLS) isn't supported".to_owned());
    }
    text.lines()
        .map(|line| match line.split_once('=') {
            Some((name, value)) if name.trim().to_lowercase().starts_with("file") => value.trim(),
            _ => line.trim(),
        })
        .find(|line| is_address(Path::new(line)))
        .map(str::to_owned)
        .ok_or_else(|| "there is no station in that file".to_owned())
}

/// The bytes a station sends, without the song titles hidden in between.
///
/// After every `gap` bytes of sound comes one byte with the length of a note,
/// in units of 16, and then the note: `StreamTitle='Artist - Song';`.
struct Body {
    // The decoder wants to be able to share this between threads. It never
    // really does, but only a `Mutex` can promise that it would be fine.
    inner: Mutex<Box<dyn Read + Send>>,
    shared: Arc<Shared>,
    /// Zero if there are no notes.
    gap: usize,
    /// Bytes left until the next one.
    left: usize,
}

impl Read for Body {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.shared.stop.load(Ordering::Relaxed) {
            return Ok(0);
        }
        let inner = self.inner.get_mut().expect("no thread crashed");
        let tape = || self.shared.tape.lock().expect("no thread crashed");
        if self.gap == 0 {
            let count = inner.read(buffer)?;
            tape().write(&buffer[..count]);
            return Ok(count);
        }
        if self.left == 0 {
            let mut length = [0];
            inner.read_exact(&mut length)?;
            let mut note = vec![0; usize::from(length[0]) * 16];
            inner.read_exact(&mut note)?;
            if let Some(song) = song_in(&note) {
                tape().new_song(&song);
                self.shared.about.lock().expect("no thread crashed").song = song;
            }
            self.left = self.gap;
        }
        let most = buffer.len().min(self.left);
        let count = inner.read(&mut buffer[..most])?;
        tape().write(&buffer[..count]);
        self.left -= count;
        Ok(count)
    }
}

/// The decoder asks for this too, but nobody can rewind live radio.
impl Seek for Body {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

fn song_in(note: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(note);
    let rest = text.split_once("StreamTitle='")?.1;
    // The title may contain a ' itself.
    let end = rest.find("';").or_else(|| rest.rfind('\''))?;
    Some(rest[..end].trim().to_owned())
}

/// The end of the queue that the sound card reads. While the queue is empty
/// it is silent, because making the sound card wait would stop everything.
pub struct RadioSound {
    pieces: Receiver<Vec<f32>>,
    shared: Arc<Shared>,
    channels: ChannelCount,
    rate: SampleRate,
    piece: std::vec::IntoIter<f32>,
}

impl RadioSound {
    fn new(
        pieces: Receiver<Vec<f32>>,
        shared: Arc<Shared>,
        (channels, rate): (ChannelCount, SampleRate),
    ) -> Self {
        Self {
            pieces,
            shared,
            channels,
            rate,
            piece: Vec::new().into_iter(),
        }
    }

    fn next_piece(&mut self) -> Option<Vec<f32>> {
        let silence = || vec![0.0; usize::from(self.channels.get()) * 256];
        let queued = self.shared.queued.load(Ordering::Relaxed);
        // After running dry, save up a little first.
        if self.shared.waiting.load(Ordering::Relaxed) && (1..ENOUGH).contains(&queued) {
            return Some(silence());
        }
        match self.pieces.try_recv() {
            Ok(piece) => {
                self.shared.queued.fetch_sub(1, Ordering::Relaxed);
                self.shared.waiting.store(false, Ordering::Relaxed);
                Some(piece)
            }
            Err(TryRecvError::Empty) => {
                self.shared.waiting.store(true, Ordering::Relaxed);
                Some(silence())
            }
            Err(TryRecvError::Disconnected) => None,
        }
    }
}

impl Iterator for RadioSound {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        loop {
            if let Some(sample) = self.piece.next() {
                return Some(sample);
            }
            self.piece = self.next_piece()?.into_iter();
        }
    }
}

impl Source for RadioSound {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        self.channels
    }
    fn sample_rate(&self) -> SampleRate {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZero;

    fn shared() -> Arc<Shared> {
        Stream::open("http://127.0.0.1:1/".to_owned()).0.clone()
    }

    #[test]
    fn takes_the_titles_out_of_the_sound() {
        let mut sent = b"abcd".to_vec();
        let note = b"StreamTitle='It's - On';StreamUrl='';";
        sent.push(3);
        sent.extend(note);
        sent.resize(4 + 1 + 48, 0);
        sent.extend(b"efgh\0ij");
        let shared = shared();
        shared.stop.store(false, Ordering::Relaxed);
        let mut body = Body {
            inner: Mutex::new(Box::new(io::Cursor::new(sent))),
            shared: shared.clone(),
            gap: 4,
            left: 4,
        };
        let mut sound = Vec::new();
        body.read_to_end(&mut sound).unwrap();
        assert_eq!(sound, b"abcdefghij");
        assert_eq!(shared.about.lock().unwrap().song, "It's - On");
    }

    #[test]
    fn finds_the_address_in_a_playlist() {
        let pls = "[playlist]\nNumberOfEntries=1\nFile1=http://a.example/x\nTitle1=A\n";
        assert_eq!(address_in(pls).unwrap(), "http://a.example/x");
        let m3u = "#EXTM3U\r\n#EXTINF:-1,A\r\nhttps://b.example/?a=1\r\n";
        assert_eq!(address_in(m3u).unwrap(), "https://b.example/?a=1");
        assert!(address_in("#EXTM3U\n#EXT-X-VERSION:3\nhttp://x/").is_err());
        assert!(address_in("nothing").is_err());
    }

    #[test]
    fn is_silent_while_the_queue_is_short() {
        let (sender, receiver) = sync_channel(QUEUE);
        let shared = shared();
        let format = (NonZero::new(2).unwrap(), NonZero::new(44100).unwrap());
        let mut sound = RadioSound::new(receiver, shared.clone(), format);
        let send = |count: usize| {
            for _ in 0..count {
                shared.queued.fetch_add(1, Ordering::Relaxed);
                sender.send(vec![1.0; PIECE]).unwrap();
            }
        };
        assert_eq!(sound.next(), Some(0.0));
        send(ENOUGH - 1);
        assert!(sound.by_ref().take(5000).all(|sample| sample == 0.0));
        send(1);
        let loud = sound.by_ref().take(PIECE * ENOUGH + 512);
        assert!(loud.filter(|&sample| sample == 1.0).count() >= PIECE * ENOUGH - 512);
        assert!(sound.by_ref().take(10_000).last() == Some(0.0));
        drop(sender);
        assert_eq!(sound.last(), Some(0.0));
    }
}
