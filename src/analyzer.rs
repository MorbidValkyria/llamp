//! Listening in on the music, for the visualizers.
//!
//! Three things happen here. `Tap` sits at the end of the chain of effects
//! and copies every sample into `Samples`, a loop of memory that both threads
//! can use. `Fft` turns a short piece of sound into its frequencies. And
//! `Analyzer` does that 60 times a second, and remembers what it found.

use std::{
    f32::consts::TAU,
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use rodio::{ChannelCount, SampleRate, Source, source::SeekError};

/// Measurements per second.
const STEPS: f32 = 60.0;
/// Frequencies are split in bands that sound equally wide: 24 per octave
/// (doubling), for ten octaves, starting at 20 Hz.
pub const BANDS: usize = 240;
const LOWEST: f32 = 20.0;
const OCTAVES: f32 = 10.0;
/// Anything quieter than this, in decibels, counts as silence.
pub const FLOOR: f32 = -90.0;
/// How many measurements the spectrogram remembers: a bit over a minute.
pub const HISTORY: usize = 4096;

/// The bars of the small visualizer in the main window.
pub const SMALL_BARS: usize = 19;

/// The most recent sound, shared between the sound thread and the window.
///
/// The sound thread must never wait, or the music would stutter. So there is
/// no lock: samples are written round and round in a loop, and `written`
/// tells the reader how far they got.
pub struct Samples {
    frames: Box<[[AtomicU32; 2]]>,
    written: AtomicU64,
    rate: AtomicU32,
}

impl Samples {
    const LENGTH: usize = 1 << 16;

    pub fn new() -> Self {
        Self {
            frames: (0..Self::LENGTH).map(|_| Default::default()).collect(),
            written: AtomicU64::new(0),
            rate: AtomicU32::new(44100),
        }
    }

    fn push(&self, left: f32, right: f32) {
        let at = self.written.load(Ordering::Relaxed);
        let [l, r] = &self.frames[at as usize % Self::LENGTH];
        l.store(left.to_bits(), Ordering::Relaxed);
        r.store(right.to_bits(), Ordering::Relaxed);
        // `Release` here and `Acquire` below promise that whoever sees the
        // new count also sees the samples it counts.
        self.written.store(at + 1, Ordering::Release);
    }

    fn written(&self) -> u64 {
        self.written.load(Ordering::Acquire)
    }

    /// The left and right sample at a point in time, or silence.
    fn get(&self, at: i64) -> [f32; 2] {
        if at < 0 {
            return [0.0; 2];
        }
        let [l, r] = &self.frames[at as usize % Self::LENGTH];
        [l, r].map(|side| f32::from_bits(side.load(Ordering::Relaxed)))
    }
}

/// Passes a sound on unchanged, and keeps a copy.
pub struct Tap<S> {
    inner: S,
    samples: Arc<Samples>,
    channel: u16,
    left: f32,
}

impl<S: Source> Tap<S> {
    pub fn new(inner: S, samples: Arc<Samples>) -> Self {
        Self {
            inner,
            samples,
            channel: 0,
            left: 0.0,
        }
    }
}

impl<S: Source> Iterator for Tap<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let sample = self.inner.next()?;
        match self.channel {
            0 => self.left = sample,
            1 => {
                let rate = self.inner.sample_rate().get();
                self.samples.rate.store(rate, Ordering::Relaxed);
                self.samples.push(self.left, sample);
            }
            _ => {} // the extra speakers of surround sound
        }
        self.channel = (self.channel + 1) % self.inner.channels().get();
        Some(sample)
    }
}

impl<S: Source> Source for Tap<S> {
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
        Ok(())
    }
}

/// The fast Fourier transform: which frequencies are in a piece of sound?
///
/// The trick is that a transform of 4096 samples can be put together from
/// two of 2048, each of those from two of 1024, and so on down to single
/// samples. That takes about 25 thousand steps instead of 16 million.
struct Fft {
    size: usize,
    /// Fades the piece in and out, so that its cut edges don't add noise.
    window: Vec<f32>,
    /// Points around a circle, as (cosine, sine).
    circle: Vec<(f32, f32)>,
    /// Complex numbers, as (real, imaginary).
    work: Vec<(f32, f32)>,
}

impl Fft {
    /// The size must be a power of two.
    fn new(size: usize) -> Self {
        let turn = |i: usize| TAU * i as f32 / size as f32;
        Self {
            size,
            window: (0..size).map(|i| 0.5 - 0.5 * turn(i).cos()).collect(),
            circle: (0..size / 2)
                .map(|i| (turn(i).cos(), -turn(i).sin()))
                .collect(),
            work: vec![(0.0, 0.0); size],
        }
    }

    /// Writes the strength of each frequency to `out`. A pure tone at full
    /// volume gives 1.0. Entry `i` stands for `i * rate / size` Hz.
    fn run(&mut self, sample: impl Fn(usize) -> f32, out: &mut Vec<f32>) {
        // Sort the samples the way the halving would: by their index with its
        // bits in reverse order.
        let shift = usize::BITS - self.size.trailing_zeros();
        for i in 0..self.size {
            let from = i.reverse_bits() >> shift;
            self.work[i] = (sample(from) * self.window[from], 0.0);
        }
        let mut half = 1;
        while half < self.size {
            let stride = self.size / (half * 2);
            for block in self.work.chunks_exact_mut(half * 2) {
                let (even, odd) = block.split_at_mut(half);
                for (i, (e, o)) in even.iter_mut().zip(odd).enumerate() {
                    let (cos, sin) = self.circle[i * stride];
                    let turned = (o.0 * cos - o.1 * sin, o.0 * sin + o.1 * cos);
                    *o = (e.0 - turned.0, e.1 - turned.1);
                    *e = (e.0 + turned.0, e.1 + turned.1);
                }
            }
            half *= 2;
        }
        let scale = 4.0 / self.size as f32;
        out.clear();
        out.extend(
            self.work[..self.size / 2]
                .iter()
                .map(|(re, im)| re.hypot(*im) * scale),
        );
    }
}

/// A bar that jumps up at once and falls slowly, with a peak that waits a
/// moment before it falls too. Heights go from 0.0 to 1.0.
#[derive(Clone, Copy, Default)]
pub struct Bar {
    pub height: f32,
    pub peak: f32,
    /// How fast the peak falls. Negative while it waits.
    speed: f32,
}

impl Bar {
    fn follow(&mut self, target: f32) {
        self.height = target.clamp(0.0, 1.0).max(self.height - 1.5 / STEPS);
        self.speed += 1.2 / STEPS;
        self.peak = (self.peak - self.speed.max(0.0) / STEPS).max(0.0);
        if self.height >= self.peak {
            self.peak = self.height;
            self.speed = -0.6;
        }
    }

    fn is_moving(&self) -> bool {
        self.height > 0.0 || self.peak > 0.0
    }
}

pub struct Analyzer {
    samples: Arc<Samples>,
    /// The sample that comes out of the speakers about now.
    position: f64,
    last_update: Instant,
    /// How far the sound thread was, and when it last got further.
    heard: (u64, Instant),
    /// Is there sound right now?
    live: bool,
    /// Steps that should have been taken by now, but weren't yet.
    due: f32,

    fft: Fft,
    strengths: Vec<f32>,
    /// The loudness of each band now, in decibels.
    levels: [f32; BANDS],

    pub small: [Bar; SMALL_BARS],
    /// Pairs of bands: twelve bars per octave, one for each piano key.
    pub bars: [Bar; BANDS / 2],
    /// Average loudness of left and right, and their peaks. Here too 0.0 is
    /// silence and 1.0 the loudest a file can go.
    pub sides: [Bar; 2],
    /// One row of `HISTORY` measurements per band, from 0 (silent) to 255.
    history: Vec<u8>,
    /// Where the next measurement goes in every row.
    column: usize,
}

impl Analyzer {
    pub fn new(samples: Arc<Samples>) -> Self {
        Self {
            samples,
            position: 0.0,
            last_update: Instant::now(),
            heard: (0, Instant::now()),
            live: false,
            due: 0.0,
            fft: Fft::new(4096),
            strengths: Vec::new(),
            levels: [FLOOR; BANDS],
            small: Default::default(),
            bars: [Bar::default(); BANDS / 2],
            sides: Default::default(),
            history: vec![0; BANDS * HISTORY],
            column: 0,
        }
    }

    fn rate(&self) -> f32 {
        self.samples.rate.load(Ordering::Relaxed).max(1) as f32
    }

    /// Catches up with the music. Call this as often as the screen changes.
    pub fn update(&mut self, playing: bool) {
        let passed = self.last_update.elapsed().as_secs_f32().min(0.25);
        self.last_update = Instant::now();
        let written = self.samples.written();
        if written != self.heard.0 {
            self.heard = (written, Instant::now());
        }
        // A sound card can take a while to start, and then nothing moves yet.
        self.live = playing && self.heard.1.elapsed() < Duration::from_millis(200);
        if self.live {
            self.follow_music(passed);
        }
        self.due += passed * STEPS;
        while self.due >= 1.0 {
            self.due -= 1.0;
            if self.live {
                let behind = f64::from(self.due * self.rate() / STEPS);
                self.measure((self.position - behind) as i64);
            } else {
                self.settle();
            }
        }
    }

    /// Works out what is audible now. The sound card asks for samples in
    /// bursts, some time before it plays them. So we let our position run
    /// evenly with the clock, and only pull it gently toward the bursts.
    fn follow_music(&mut self, passed: f32) {
        let rate = f64::from(self.rate());
        let written = self.samples.written() as f64;
        let target = written - 0.06 * rate;
        self.position += f64::from(passed) * rate;
        let error = target - self.position;
        if error.abs() > 0.25 * rate {
            self.position = target; // a new track, or the start
        } else {
            self.position += error * f64::from(passed * 2.0).min(1.0);
        }
        self.position = self.position.min(written);
    }

    /// Measures the piece of sound that ends at sample `end`.
    fn measure(&mut self, end: i64) {
        let rate = self.rate();
        // Files with a higher rate need longer pieces for the same detail.
        let size = match rate as u32 {
            0..=50_000 => 4096,
            50_001..=100_000 => 8192,
            _ => 16384,
        };
        if self.fft.size != size {
            self.fft = Fft::new(size);
        }
        let samples = &self.samples;
        let start = end - size as i64;
        self.fft.run(
            |i| {
                let [left, right] = samples.get(start + i as i64);
                (left + right) / 2.0
            },
            &mut self.strengths,
        );
        let per_hertz = size as f32 / rate;
        for (band, level) in self.levels.iter_mut().enumerate() {
            let from = band_frequency(band as f32) * per_hertz;
            let to = band_frequency(band as f32 + 1.0) * per_hertz;
            *level = decibels(strongest(&self.strengths, from, to));
        }

        for (i, bar) in self.bars.iter_mut().enumerate() {
            let level = self.levels[i * 2].max(self.levels[i * 2 + 1]);
            bar.follow(height(level));
        }
        for (i, bar) in self.small.iter_mut().enumerate() {
            // From 50 Hz to 16 kHz. High notes are weaker in nearly all
            // music, so they get some help to fill these tiny bars.
            let edge = |i: usize| 32 + i * (232 - 32) / SMALL_BARS;
            let bands = &self.levels[edge(i)..edge(i + 1)];
            let loudest = bands.iter().copied().fold(FLOOR, f32::max);
            let help = i as f32 * 0.9;
            bar.follow((loudest + help + 58.0) / 52.0);
        }

        let (mut sums, mut peaks) = ([0.0; 2], [0.0_f32; 2]);
        let count = (rate / 20.0) as i64;
        for at in end - count..end {
            for (side, sample) in samples.get(at).into_iter().enumerate() {
                sums[side] += sample * sample;
                peaks[side] = peaks[side].max(sample.abs());
            }
        }
        for (side, bar) in self.sides.iter_mut().enumerate() {
            let average = height(decibels((sums[side] / count as f32).sqrt()));
            // Let the peak rise first, or the bar would overtake it.
            let peak = height(decibels(peaks[side])).min(1.0);
            if peak >= bar.peak {
                bar.peak = peak;
                bar.speed = -1.2;
            }
            bar.follow(average);
        }

        for (row, level) in self.history.chunks_exact_mut(HISTORY).zip(self.levels) {
            row[self.column] = (height(level) * 255.0) as u8;
        }
        self.column = (self.column + 1) % HISTORY;
    }

    /// Lets everything fall when the music stops.
    fn settle(&mut self) {
        let bars = self.bars.iter_mut().chain(&mut self.small);
        for bar in bars.chain(&mut self.sides) {
            bar.follow(0.0);
        }
    }

    pub fn is_settling(&self) -> bool {
        let mut bars = self.bars.iter().chain(&self.small).chain(&self.sides);
        bars.any(Bar::is_moving)
    }

    /// The last measurements of one band, oldest first, in two parts: the
    /// row is a loop too, so it may be cut anywhere.
    pub fn history(&self, band: usize) -> (&[u8], &[u8]) {
        let row = &self.history[band * HISTORY..][..HISTORY];
        (&row[self.column..], &row[..self.column])
    }

    /// The shape of the sound now: `count` points, `seconds` long.
    pub fn wave(&self, count: usize, seconds: f32) -> impl Iterator<Item = [f32; 2]> {
        let length = seconds * self.rate();
        let mut start = self.position as i64 - length as i64;
        // Start where the wave crosses zero going up, or it would jump about.
        let middle = |at| self.samples.get(at).iter().sum::<f32>();
        let search = (self.rate() / 50.0) as i64;
        if let Some(crossing) =
            (start - search..start).rfind(|&at| middle(at - 1) < 0.0 && middle(at) >= 0.0)
        {
            start = crossing;
        }
        let step = length / count.max(1) as f32;
        (0..count).map(move |i| match self.live {
            true => self.samples.get(start + (i as f32 * step) as i64),
            false => [0.0; 2],
        })
    }
}

/// Where a band starts, in Hz.
fn band_frequency(band: f32) -> f32 {
    LOWEST * (band * OCTAVES / BANDS as f32).exp2()
}

/// Where a frequency is, from 0.0 (left) to 1.0 (right).
pub fn place_of(hertz: f32) -> f32 {
    (hertz / LOWEST).log2() / OCTAVES
}

/// From decibels to a height between 0.0 and 1.0.
pub fn height(decibels: f32) -> f32 {
    1.0 - decibels / FLOOR
}

fn decibels(strength: f32) -> f32 {
    (20.0 * strength.max(1e-9).log10()).max(FLOOR)
}

/// The strongest entry between two positions. High bands cover many entries.
/// Low ones fall between two, and get a mix of both.
fn strongest(strengths: &[f32], from: f32, to: f32) -> f32 {
    let get = |i: usize| strengths.get(i).copied().unwrap_or(0.0);
    let between = |at: f32| {
        let part = at.fract();
        get(at as usize) * (1.0 - part) + get(at as usize + 1) * part
    };
    let inside = (from.ceil() as usize..=to as usize).map(get);
    inside.fold(between(from).max(between(to)), f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;
    use std::num::NonZero;

    /// A tone on the left, silence on the right.
    fn listen_to(hertz: f32, rate: u32) -> Analyzer {
        let tone = (0..rate).flat_map(|i| {
            let angle = (i as f32 * hertz / rate as f32).fract() * TAU;
            [angle.sin(), 0.0]
        });
        let sound = SamplesBuffer::new(
            NonZero::new(2).unwrap(),
            NonZero::new(rate).unwrap(),
            tone.collect::<Vec<_>>(),
        );
        let samples = Arc::new(Samples::new());
        let copied = Tap::new(sound, samples.clone()).count();
        assert_eq!(copied, rate as usize * 2);
        let mut analyzer = Analyzer::new(samples);
        analyzer.position = f64::from(rate);
        analyzer.live = true;
        analyzer.measure(i64::from(rate));
        analyzer
    }

    #[test]
    fn a_tone_shows_up_at_its_own_frequency() {
        for (hertz, rate) in [(110.0, 44100), (1000.0, 48000), (9000.0, 96000)] {
            let analyzer = listen_to(hertz, rate);
            let loudest = (0..BANDS)
                .max_by(|&a, &b| analyzer.levels[a].total_cmp(&analyzer.levels[b]))
                .unwrap();
            let expected = place_of(hertz) * BANDS as f32;
            assert!((loudest as f32 - expected).abs() <= 2.0, "{hertz} Hz");
            // Half of a full tone, because the other side is silent.
            assert!((analyzer.levels[loudest] + 6.0).abs() < 1.5, "{hertz} Hz");
        }
    }

    #[test]
    fn left_and_right_stay_apart() {
        let analyzer = listen_to(1000.0, 44100);
        assert!(analyzer.sides[0].peak > 0.99);
        assert_eq!(analyzer.sides[1].peak, 0.0);
        assert!(analyzer.wave(100, 0.01).all(|[_, right]| right == 0.0));
    }

    #[test]
    fn everything_falls_after_the_music() {
        let mut analyzer = listen_to(1000.0, 44100);
        assert!(analyzer.is_settling());
        for _ in 0..5 * STEPS as usize {
            analyzer.settle();
        }
        assert!(!analyzer.is_settling());
    }

    #[test]
    fn the_newest_measurement_comes_last() {
        let analyzer = listen_to(1000.0, 44100);
        let band = (place_of(1000.0) * BANDS as f32) as usize;
        let (old, new) = analyzer.history(band);
        assert_eq!(old.len() + new.len(), HISTORY);
        assert!(*new.last().unwrap() > 200);
        assert!(old.iter().all(|&level| level == 0));
    }
}
