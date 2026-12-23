//! Playing sound.
//!
//! rodio decodes the file and feeds the sound card on a thread of its own.
//! Our window never touches the samples, it only sends commands.

use std::{
    error::Error,
    fs::File,
    io::BufReader,
    num::NonZero,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use lofty::{
    file::{AudioFile, TaggedFileExt},
    tag::Accessor,
};
use rodio::{
    ChannelCount, Decoder, DeviceSinkBuilder, MixerDeviceSink, SampleRate, Source,
    source::SeekError,
};

use crate::{
    analyzer::{Samples, Tap},
    equalizer::{Equalizer, Settings},
    radio::{Stream, is_address},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Stopped,
    Playing,
    Paused,
}

/// What the window shows about a track.
#[derive(Clone, Default)]
pub struct TrackInfo {
    /// "Artist - Song", if both are known.
    pub title: String,
    pub artist: String,
    pub duration: Duration,
    pub kbps: u32,
    pub khz: u32,
    pub channels: u32,
}

/// What to go back to once a lost sound card is found again.
struct Lost {
    since: Instant,
    next_try: Instant,
    position: Duration,
    state: State,
}

pub struct Player {
    /// The connection to the sound card. Opened when the first track plays.
    device: Option<MixerDeviceSink>,
    current: Option<rodio::Player>,
    /// The radio station, if that is what plays.
    radio: Option<Stream>,
    /// Recordings that nobody asked about yet.
    recorded: Vec<PathBuf>,
    pub track: Option<TrackInfo>,
    /// The file being played, to start it again if the sound card goes away.
    path: PathBuf,
    /// Errors that the sound card reported since the last check.
    errors: Arc<AtomicU32>,
    lost: Option<Lost>,
    volume: f32,
    balance: Arc<SharedF32>,
    pub equalizer: Arc<Settings>,
    /// A copy of what is playing, for the visualizers.
    pub samples: Arc<Samples>,
}

impl Player {
    pub fn new() -> Self {
        Self {
            device: None,
            current: None,
            radio: None,
            recorded: Vec::new(),
            track: None,
            path: PathBuf::new(),
            errors: Arc::new(AtomicU32::new(0)),
            lost: None,
            volume: 0.8,
            balance: Arc::new(SharedF32::new(0.0)),
            equalizer: Arc::new(Settings::new()),
            samples: Arc::new(Samples::new()),
        }
    }

    /// Opens a file and starts playing it.
    pub fn play_file(&mut self, path: &Path) -> Result<(), Box<dyn Error>> {
        self.stop();
        if is_address(path) {
            // `update_radio` starts the sound when it arrives.
            self.path = path.to_owned();
            self.track = Some(TrackInfo::default());
            self.radio = Some(Stream::open(path.display().to_string()));
            return Ok(());
        }

        let file = File::open(path)?;
        let length = file.metadata()?.len();
        let mut decoder = Decoder::builder()
            .with_data(BufReader::new(file))
            // Seeking backwards only works when the length is known.
            .with_byte_len(length)
            .with_seekable(true);
        if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
            decoder = decoder.with_hint(extension);
        }
        let sound = decoder.build()?;
        self.track = Some(TrackInfo::read(path).with_sound(&sound, length));

        self.start(sound)?;
        self.path = path.to_owned();
        Ok(())
    }

    /// Sends a sound through the effects to the sound card.
    fn start(&mut self, sound: impl Source + Send + 'static) -> Result<(), Box<dyn Error>> {
        if self.device.is_none() {
            self.device = Some(self.open_device()?);
        }
        let device = self.device.as_ref().expect("opened just above");
        let player = rodio::Player::connect_new(device.mixer());
        player.set_volume(loudness(self.volume));
        // Each effect wraps the one before it.
        let sound = Equalizer::new(sound, self.equalizer.clone());
        let sound = Balance::new(sound, self.balance.clone());
        let sound = Tap::new(sound, self.samples.clone());
        player.append(sound);
        self.current = Some(player);
        Ok(())
    }

    /// Plays the radio station once it answers, and passes on what it tells.
    /// Call this regularly. An error means that the station is gone.
    pub fn update_radio(&mut self) -> Result<(), Box<dyn Error>> {
        let Some(radio) = &self.radio else {
            return Ok(());
        };
        let about = radio.about();
        let sound = radio.sound()?;
        if let Some(track) = &mut self.track {
            track.title = about.name;
            track.kbps = about.kbps;
            if let Some(sound) = &sound {
                track.khz = sound.sample_rate().get() / 1000;
                track.channels = sound.channels().get().into();
            }
        }
        if let Some(sound) = sound {
            self.start(sound)?;
        }
        Ok(())
    }

    pub fn is_radio(&self) -> bool {
        self.radio.is_some()
    }

    /// Is the radio connecting, or waiting for more sound?
    pub fn is_waiting(&self) -> bool {
        self.radio.as_ref().is_some_and(Stream::is_waiting)
    }

    /// The song that is on the radio now.
    pub fn radio_song(&self) -> Option<String> {
        let song = self.radio.as_ref()?.about().song;
        (!song.is_empty()).then_some(song)
    }

    /// Records the station into this folder. An error says what is wrong.
    pub fn record(&mut self, folder: &Path) -> Result<(), &'static str> {
        match &self.radio {
            Some(radio) => radio.tape().start(folder),
            None => Err("PLAY A STATION FIRST"),
        }
    }

    pub fn stop_recording(&mut self) {
        if let Some(radio) = &self.radio {
            radio.tape().stop();
        }
        self.collect_recordings();
    }

    pub fn is_recording(&self) -> bool {
        self.radio.as_ref().is_some_and(|r| r.tape().is_recording())
    }

    fn collect_recordings(&mut self) {
        if let Some(radio) = &self.radio {
            self.recorded.extend(radio.tape().take_saved());
        }
    }

    /// The files that were finished since the last time.
    pub fn take_recorded(&mut self) -> Vec<PathBuf> {
        self.collect_recordings();
        std::mem::take(&mut self.recorded)
    }

    fn open_device(&self) -> Result<MixerDeviceSink, Box<dyn Error>> {
        let errors = self.errors.clone();
        errors.store(0, Ordering::Relaxed);
        let mut device = DeviceSinkBuilder::from_default_device()?
            // A single error is harmless, so they are only counted here.
            .with_error_callback(move |error| {
                if errors.fetch_add(1, Ordering::Relaxed) == 0 {
                    eprintln!("Sound card: {error}");
                }
            })
            .open_sink_or_fallback()?;
        device.log_on_drop(false);
        Ok(device)
    }

    /// Reconnects if the sound card stopped working, for example because
    /// headphones were unplugged or the sound system restarted. Call this
    /// regularly. An error means that it gave up.
    pub fn keep_connected(&mut self) -> Result<(), Box<dyn Error>> {
        // A lost connection gives errors by the dozen.
        if self.errors.swap(0, Ordering::Relaxed) >= 10 && self.lost.is_none() {
            let now = Instant::now();
            self.lost = Some(Lost {
                since: now,
                next_try: now,
                position: self.elapsed(),
                state: self.state(),
            });
            self.stop();
            self.device = None;
        }
        let Some(lost) = &mut self.lost else {
            return Ok(());
        };
        if Instant::now() < lost.next_try {
            return Ok(());
        }
        lost.next_try = Instant::now() + Duration::from_millis(500);
        let (since, position, state) = (lost.since, lost.position, lost.state);
        if state == State::Stopped {
            self.lost = None; // the next track will open a new connection
            return Ok(());
        }

        let path = self.path.clone();
        match self.play_file(&path) {
            Ok(()) => {
                self.lost = None;
                self.seek(position)?;
                if state == State::Paused {
                    self.pause();
                }
                Ok(())
            }
            // The sound system may need a moment to come back.
            Err(_) if since.elapsed() < Duration::from_secs(8) => Ok(()),
            Err(error) => {
                self.lost = None;
                Err(error)
            }
        }
    }

    pub fn is_reconnecting(&self) -> bool {
        self.lost.is_some()
    }

    /// Stops playing, and stops trying to reconnect.
    pub fn cancel(&mut self) {
        self.lost = None;
        self.stop();
    }

    pub fn stop(&mut self) {
        // Dropping rodio's player also silences it.
        self.current = None;
        self.stop_recording();
        self.radio = None;
    }

    pub fn pause(&self) {
        if let Some(player) = &self.current {
            player.pause();
        }
    }

    pub fn resume(&self) {
        if let Some(player) = &self.current {
            player.play();
        }
    }

    pub fn state(&self) -> State {
        match &self.current {
            None if self.radio.is_some() => State::Playing, // almost
            None => State::Stopped,
            Some(player) if player.is_paused() => State::Paused,
            Some(_) => State::Playing,
        }
    }

    /// True once the current track has played to its end.
    pub fn finished(&self) -> bool {
        self.current.as_ref().is_some_and(|player| player.empty())
    }

    pub fn elapsed(&self) -> Duration {
        let elapsed = self
            .current
            .as_ref()
            .map_or(Duration::ZERO, |p| p.get_pos());
        // Don't let rounding push the clock past the end.
        match self.duration() {
            Duration::ZERO => elapsed,
            duration => elapsed.min(duration),
        }
    }

    /// The file that was played last.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn duration(&self) -> Duration {
        self.track.as_ref().map_or(Duration::ZERO, |t| t.duration)
    }

    pub fn seek(&self, to: Duration) -> Result<(), SeekError> {
        match &self.current {
            Some(player) => player.try_seek(to),
            None => Ok(()),
        }
    }

    /// From 0.0 (silent) to 1.0 (full).
    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        if let Some(player) = &self.current {
            player.set_volume(loudness(self.volume));
        }
    }

    /// From -1.0 (left only) to 1.0 (right only).
    pub fn balance(&self) -> f32 {
        self.balance.get()
    }

    pub fn set_balance(&self, balance: f32) {
        self.balance.set(balance.clamp(-1.0, 1.0));
    }
}

/// Ears don't hear loudness in a straight line: half the signal still sounds
/// much louder than "half". Squaring makes the slider feel even.
fn loudness(slider: f32) -> f32 {
    slider * slider
}

impl TrackInfo {
    pub fn named(title: String) -> Self {
        Self {
            title,
            ..Self::default()
        }
    }

    /// Reads the tags and properties of a file, without playing it.
    pub fn read(path: &Path) -> Self {
        let file_name = path
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut info = Self {
            title: file_name,
            ..Self::default()
        };
        // Tags are a bonus: without them the file name is good enough.
        let Ok(tagged) = lofty::read_from_path(path) else {
            return info;
        };
        let properties = tagged.properties();
        info.duration = properties.duration();
        info.kbps = properties.audio_bitrate().unwrap_or(0);

        if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag())
            && let Some(title) = tag.title().filter(|t| !t.trim().is_empty())
        {
            info.title = match tag.artist().filter(|a| !a.trim().is_empty()) {
                Some(artist) => {
                    info.artist = artist.clone().into_owned();
                    format!("{artist} - {title}")
                }
                None => title.into_owned(),
            };
        }
        info
    }

    /// Fills in what the decoder knows better than the tags.
    fn with_sound(mut self, sound: &impl Source, file_length: u64) -> Self {
        self.khz = sound.sample_rate().get() / 1000;
        self.channels = sound.channels().get().into();
        if let Some(duration) = sound.total_duration().filter(|d| !d.is_zero()) {
            self.duration = duration;
        }
        if self.kbps == 0 && !self.duration.is_zero() {
            let seconds = self.duration.as_secs_f64();
            self.kbps = (file_length as f64 * 8.0 / 1000.0 / seconds) as u32;
        }
        self
    }
}

/// A number that two threads can share without locking. The standard library
/// has no atomic `f32`, so the bits travel inside an atomic `u32`.
pub struct SharedF32(AtomicU32);

impl SharedF32 {
    pub fn new(value: f32) -> Self {
        Self(AtomicU32::new(value.to_bits()))
    }
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
    pub fn set(&self, value: f32) {
        self.0.store(value.to_bits(), Ordering::Relaxed);
    }
}

/// Wraps a sound and turns down one side of it.
///
/// In rodio a sound is an iterator of samples, and effects are iterators
/// wrapped around other iterators. The equalizer works the same way.
struct Balance<S> {
    inner: S,
    balance: Arc<SharedF32>,
    /// Which channel the next sample belongs to: left, right, left, right...
    channel: u16,
    /// Mono sound has one sample for both sides. It is played on the left,
    /// kept here, then played again on the right.
    mono_sample: Option<f32>,
}

impl<S: Source> Balance<S> {
    fn new(inner: S, balance: Arc<SharedF32>) -> Self {
        Self {
            inner,
            balance,
            channel: 0,
            mono_sample: None,
        }
    }

    fn is_mono(&self) -> bool {
        self.inner.channels().get() == 1
    }
}

impl<S: Source> Iterator for Balance<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let balance = self.balance.get();
        let left = 1.0 - balance.max(0.0);
        let right = 1.0 + balance.min(0.0);

        if let Some(sample) = self.mono_sample.take() {
            return Some(sample * right);
        }
        if self.is_mono() {
            let sample = self.inner.next()?;
            self.mono_sample = Some(sample);
            return Some(sample * left);
        }

        let sample = self.inner.next()?;
        let gain = match self.channel {
            0 => left,
            1 => right,
            _ => 1.0, // the extra speakers of surround sound
        };
        self.channel = (self.channel + 1) % self.inner.channels().get();
        Some(sample * gain)
    }
}

impl<S: Source> Source for Balance<S> {
    fn current_span_len(&self) -> Option<usize> {
        let length = self.inner.current_span_len()?;
        Some(if self.is_mono() {
            length * 2 + usize::from(self.mono_sample.is_some())
        } else {
            length
        })
    }

    fn channels(&self) -> ChannelCount {
        self.inner
            .channels()
            .max(const { NonZero::new(2).unwrap() })
    }

    fn sample_rate(&self) -> SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, to: Duration) -> Result<(), SeekError> {
        self.inner.try_seek(to)?;
        self.channel = 0;
        self.mono_sample = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;

    fn play(channels: u16, balance: f32, samples: &[f32]) -> Vec<f32> {
        let sound = SamplesBuffer::new(
            NonZero::new(channels).unwrap(),
            NonZero::new(44_100).unwrap(),
            samples,
        );
        Balance::new(sound, Arc::new(SharedF32::new(balance))).collect()
    }

    #[test]
    fn balance_turns_down_the_opposite_side() {
        assert_eq!(play(2, 0.0, &[1.0, 1.0]), [1.0, 1.0]);
        assert_eq!(play(2, -1.0, &[1.0, 1.0, 1.0, 1.0]), [1.0, 0.0, 1.0, 0.0]);
        assert_eq!(play(2, 0.5, &[1.0, 1.0]), [0.5, 1.0]);
    }

    #[test]
    fn mono_plays_on_both_sides() {
        assert_eq!(play(1, 0.0, &[0.1, 0.2]), [0.1, 0.1, 0.2, 0.2]);
        assert_eq!(play(1, 1.0, &[0.1, 0.2]), [0.0, 0.1, 0.0, 0.2]);
    }
}
