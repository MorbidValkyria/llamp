//! The sound of the equalizer: ten filters, one after another.
//!
//! Each band is a "peaking" filter. It boosts or cuts the sound around one
//! frequency and leaves the rest alone. The math is the well-known Audio EQ
//! Cookbook by Robert Bristow-Johnson.

use std::{
    f64::consts::PI,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};

use rodio::{ChannelCount, SampleRate, Source, source::SeekError};

use crate::player::SharedF32;

pub const BANDS: usize = 10;
pub const MAX_GAIN: f32 = 12.0;

/// The center of each band in hertz, and how narrow it is. The top three sit
/// close together, so they are narrow to keep them from piling up.
const FILTERS: [(f64, f64); BANDS] = [
    (60.0, 1.0),
    (170.0, 1.2),
    (310.0, 1.4),
    (600.0, 1.2),
    (1000.0, 1.0),
    (3000.0, 0.9),
    (6000.0, 1.2),
    (12000.0, 4.0),
    (14000.0, 5.0),
    (16000.0, 4.0),
];

pub const BAND_NAMES: [&str; BANDS] = [
    "60HZ", "170HZ", "310HZ", "600HZ", "1KHZ", "3KHZ", "6KHZ", "12KHZ", "14KHZ", "16KHZ",
];

/// Gains in decibels, from the lowest band to the highest.
#[rustfmt::skip]
pub const PRESETS: [(&str, [f32; BANDS]); 18] = [
    ("Flat",               [0.0; BANDS]),
    ("Classical",          [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -7.2, -7.2, -7.2, -9.6]),
    ("Club",               [0.0, 0.0, 8.0, 5.6, 5.6, 5.6, 3.2, 0.0, 0.0, 0.0]),
    ("Dance",              [9.6, 7.2, 2.4, 0.0, 0.0, -5.6, -7.2, -7.2, 0.0, 0.0]),
    ("Full bass",          [9.6, 9.6, 9.6, 5.6, 1.6, -4.0, -8.0, -10.4, -11.2, -11.2]),
    ("Full bass & treble", [7.2, 5.6, 0.0, -7.2, -4.8, 1.6, 8.0, 11.2, 12.0, 12.0]),
    ("Full treble",        [-9.6, -9.6, -9.6, -4.0, 2.4, 11.2, 12.0, 12.0, 12.0, 12.0]),
    ("Headphones",         [4.8, 11.2, 5.6, -3.2, -2.4, 1.6, 4.8, 9.6, 12.0, 12.0]),
    ("Large hall",         [10.4, 10.4, 5.6, 5.6, 0.0, -4.8, -4.8, -4.8, 0.0, 0.0]),
    ("Live",               [-4.8, 0.0, 4.0, 5.6, 5.6, 5.6, 4.0, 2.4, 2.4, 2.4]),
    ("Party",              [7.2, 7.2, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 7.2, 7.2]),
    ("Pop",                [-1.6, 4.8, 7.2, 8.0, 5.6, 0.0, -2.4, -2.4, -1.6, -1.6]),
    ("Reggae",             [0.0, 0.0, 0.0, -5.6, 0.0, 6.4, 6.4, 0.0, 0.0, 0.0]),
    ("Rock",               [8.0, 4.8, -5.6, -8.0, -3.2, 4.0, 8.8, 11.2, 11.2, 11.2]),
    ("Ska",                [-2.4, -4.8, -4.0, 0.0, 4.0, 5.6, 8.8, 9.6, 11.2, 9.6]),
    ("Soft",               [4.8, 1.6, 0.0, -2.4, 0.0, 4.0, 8.0, 9.6, 11.2, 12.0]),
    ("Soft rock",          [4.0, 4.0, 2.4, 0.0, -4.0, -5.6, -3.2, 0.0, 2.4, 8.8]),
    ("Techno",             [8.0, 5.6, 0.0, -5.6, -4.8, 0.0, 8.0, 9.6, 9.6, 8.8]),
];

/// The slider positions. The window writes them, the sound thread reads them.
pub struct Settings {
    on: AtomicBool,
    preamp: SharedF32,
    gains: [SharedF32; BANDS],
    /// Goes up with every change, so the sound thread can tell cheaply that
    /// its filters are out of date.
    version: AtomicU32,
}

impl Settings {
    pub fn new() -> Self {
        Self {
            on: AtomicBool::new(true),
            preamp: SharedF32::new(0.0),
            gains: std::array::from_fn(|_| SharedF32::new(0.0)),
            version: AtomicU32::new(0),
        }
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    pub fn set_on(&self, on: bool) {
        self.on.store(on, Ordering::Relaxed);
        self.changed();
    }

    pub fn preamp(&self) -> f32 {
        self.preamp.get()
    }

    pub fn set_preamp(&self, gain: f32) {
        self.preamp.set(gain.clamp(-MAX_GAIN, MAX_GAIN));
        self.changed();
    }

    pub fn gains(&self) -> [f32; BANDS] {
        std::array::from_fn(|band| self.gains[band].get())
    }

    pub fn set_gain(&self, band: usize, gain: f32) {
        self.gains[band].set(gain.clamp(-MAX_GAIN, MAX_GAIN));
        self.changed();
    }

    pub fn load_preset(&self, gains: &[f32; BANDS]) {
        for (slider, gain) in self.gains.iter().zip(gains) {
            slider.set(*gain);
        }
        // Leave some room for the boosted bands.
        let highest = gains.iter().copied().fold(0.0, f32::max);
        self.preamp.set(-highest / 2.0);
        self.changed();
    }

    fn changed(&self) {
        // "Release" here and "Acquire" in the reader make sure that whoever
        // sees the new version also sees the new slider positions.
        self.version.fetch_add(1, Ordering::Release);
    }
}

/// The recipe of one filter: how to mix the current sample with older ones.
#[derive(Clone, Copy)]
struct Recipe {
    band: usize,
    b: [f64; 3],
    a: [f64; 2],
}

impl Recipe {
    fn new(band: usize, gain: f32, sample_rate: f64) -> Option<Self> {
        let (frequency, q) = FILTERS[band];
        // Nothing to do, or a band too high for this file to contain.
        if gain == 0.0 || frequency > sample_rate * 0.45 {
            return None;
        }
        let amplitude = 10f64.powf(f64::from(gain) / 40.0);
        let angle = 2.0 * PI * frequency / sample_rate;
        let alpha = angle.sin() / (2.0 * q);
        let a0 = 1.0 + alpha / amplitude;
        let middle = -2.0 * angle.cos() / a0;
        Some(Self {
            band,
            b: [
                (1.0 + alpha * amplitude) / a0,
                middle,
                (1.0 - alpha * amplitude) / a0,
            ],
            a: [middle, (1.0 - alpha / amplitude) / a0],
        })
    }

    fn run(&self, input: f64, memory: &mut [f64; 2]) -> f64 {
        let output = self.b[0] * input + memory[0];
        memory[0] = self.b[1] * input - self.a[0] * output + memory[1];
        memory[1] = self.b[2] * input - self.a[1] * output;
        output
    }
}

/// Wraps a sound and runs it through the filters.
pub struct Equalizer<S> {
    inner: S,
    settings: Arc<Settings>,
    /// The settings that the fields below were made for.
    version: Option<u32>,
    sample_rate: SampleRate,
    on: bool,
    preamp: f64,
    recipes: Vec<Recipe>,
    /// What each filter remembers, for every channel.
    memory: Vec<[[f64; 2]; BANDS]>,
    channel: usize,
}

impl<S: Source> Equalizer<S> {
    pub fn new(inner: S, settings: Arc<Settings>) -> Self {
        Self {
            sample_rate: inner.sample_rate(),
            inner,
            settings,
            version: None,
            on: false,
            preamp: 1.0,
            recipes: Vec::new(),
            memory: Vec::new(),
            channel: 0,
        }
    }

    /// Makes new filters if a slider moved or the sample rate changed.
    fn keep_up(&mut self) {
        let version = Some(self.settings.version.load(Ordering::Acquire));
        let sample_rate = self.inner.sample_rate();
        if version == self.version && sample_rate == self.sample_rate {
            return;
        }
        self.version = version;
        self.sample_rate = sample_rate;
        self.on = self.settings.is_on();
        self.preamp = 10f64.powf(f64::from(self.settings.preamp()) / 20.0);
        let rate = f64::from(sample_rate.get());
        self.recipes = self
            .settings
            .gains()
            .iter()
            .enumerate()
            .filter_map(|(band, gain)| Recipe::new(band, *gain, rate))
            .collect();
    }
}

/// Boosting can push the sound past what a sound card accepts, which it cuts
/// off with a harsh crackle. This bends the loudest peaks gently instead.
fn soft_limit(sample: f64) -> f64 {
    const START: f64 = 0.85;
    let size = sample.abs();
    if size <= START {
        return sample;
    }
    let room = 1.0 - START;
    (START + room * ((size - START) / room).tanh()).copysign(sample)
}

impl<S: Source> Iterator for Equalizer<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let sample = self.inner.next()?;
        if self.channel == 0 {
            self.keep_up();
        }
        let channels = usize::from(self.inner.channels().get());
        if self.memory.len() != channels {
            self.memory.resize(channels, [[0.0; 2]; BANDS]);
            self.channel %= channels;
        }
        let memory = &mut self.memory[self.channel];
        self.channel = (self.channel + 1) % channels;
        if !self.on {
            return Some(sample);
        }

        let mut sample = f64::from(sample) * self.preamp;
        for recipe in &self.recipes {
            sample = recipe.run(sample, &mut memory[recipe.band]);
        }
        Some(soft_limit(sample) as f32)
    }
}

impl<S: Source> Source for Equalizer<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }
    fn channels(&self) -> ChannelCount {
        self.inner.channels()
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
        self.memory.clear(); // forget the sound from before the jump
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;
    use std::num::NonZero;

    /// Plays a quiet tone through the equalizer and measures how many
    /// decibels it gained.
    fn gain_at(frequency: f64, settings: &Arc<Settings>) -> f64 {
        const RATE: u32 = 44_100;
        const LEVEL: f64 = 0.05;
        let tone: Vec<f32> = (0..RATE)
            .map(|i| {
                let time = f64::from(i) / f64::from(RATE);
                (LEVEL * (2.0 * PI * frequency * time).sin()) as f32
            })
            .collect();
        let sound = SamplesBuffer::new(
            NonZero::new(1).unwrap(),
            NonZero::new(RATE).unwrap(),
            tone.as_slice(),
        );
        let output: Vec<f32> = Equalizer::new(sound, settings.clone()).collect();
        let settled = &output[output.len() / 2..];
        let power: f64 = settled.iter().map(|s| f64::from(*s).powi(2)).sum();
        let level = (power / settled.len() as f64 * 2.0).sqrt();
        20.0 * (level / LEVEL).log10()
    }

    #[test]
    fn each_slider_changes_its_own_frequency() {
        for (band, (frequency, _)) in FILTERS.iter().enumerate() {
            for gain in [MAX_GAIN, -6.0] {
                let settings = Arc::new(Settings::new());
                settings.set_gain(band, gain);
                let measured = gain_at(*frequency, &settings);
                assert!(
                    (measured - f64::from(gain)).abs() < 0.2,
                    "{frequency} Hz: wanted {gain} dB, got {measured}"
                );
            }
        }
    }

    #[test]
    fn a_bass_boost_leaves_the_treble_alone() {
        let settings = Arc::new(Settings::new());
        settings.set_gain(0, 12.0);
        assert!(gain_at(3000.0, &settings).abs() < 0.2);
    }

    #[test]
    fn preamp_and_switch_work() {
        let settings = Arc::new(Settings::new());
        settings.set_preamp(-6.0);
        assert!((gain_at(1000.0, &settings) + 6.0).abs() < 0.1);
        settings.set_on(false);
        assert!(gain_at(1000.0, &settings).abs() < 0.01);
    }

    #[test]
    fn never_goes_past_full_volume() {
        for sample in [0.5, 0.9, 1.0, 4.0, -4.0] {
            assert!(soft_limit(sample).abs() <= 1.0);
        }
        assert_eq!(soft_limit(0.5), 0.5);
    }
}
