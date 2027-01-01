// The maths of the audio bridge, the way apple-music-edge/helper/audio.ps1 does it: captured bytes become samples
// in a ring, and the ring becomes one line of visualizer bars. Pure: nothing here calls Windows.
//
// The order of every floating-point step is the script's, on purpose. The tests reproduce testdata/audio-golden.txt,
// which tools/audio-golden.ps1 makes by running the script's own code on made-up input.

use std::f64::consts::PI;

const FFT: usize = 4096;
const RING: usize = FFT * 2;
/// The automatic gain's reference level before anything was heard, in dB.
const GAIN_START: f64 = -60.0;
/// How far the reference comes down per frame once the sound gets quieter, in dB.
const GAIN_DECAY: f64 = 0.12;
/// dB shown between an empty and a full bar.
const RANGE: f64 = 38.0;
/// dB of headroom above the reference, so loud bands aren't pinned.
const HEADROOM: f64 = 5.0;
/// A bar's level is one of 0..=LEVELS, written as the character '0' + level.
const LEVELS: f64 = 63.0;

const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
/// KSDATAFORMAT_SUBTYPE_IEEE_FLOAT (00000003-0000-0010-8000-00aa00389b71) as it lies in memory.
const SUBTYPE_IEEE_FLOAT: [u8; 16] = [
    0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71,
];

/// The format Windows mixes the output in, as far as the bridge needs it.
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Format {
    pub sample_rate: u32,
    pub channels: u16,
    /// Bits per sample as stored: 24-bit sound in 32-bit samples says 32.
    pub bits: u16,
    pub float: bool,
    /// Bytes per frame, as Windows states it.
    pub block_align: u16,
}

impl Format {
    /// How many bytes of a WAVEFORMATEX have to be handed to `parse`: the 18 of the structure itself, and the
    /// rest of a WAVEFORMATEXTENSIBLE when it is one. `start` is the structure's first 18 bytes.
    pub fn header_len(start: &[u8; 18]) -> usize {
        let tag = u16::from_le_bytes([start[0], start[1]]);
        let extra = usize::from(u16::from_le_bytes([start[16], start[17]]));
        if tag == WAVE_FORMAT_EXTENSIBLE && extra >= 22 {
            40
        } else {
            18
        }
    }

    /// Reads a WAVEFORMATEX, or a WAVEFORMATEXTENSIBLE with its sub-format. None when it is cut short.
    pub fn parse(header: &[u8]) -> Option<Self> {
        if header.len() < 16 {
            return None;
        }
        let word = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
        let float = match word(0) {
            WAVE_FORMAT_IEEE_FLOAT => true,
            WAVE_FORMAT_EXTENSIBLE => header.get(24..40) == Some(&SUBTYPE_IEEE_FLOAT[..]),
            _ => false,
        };
        Some(Self {
            sample_rate: u32::from_le_bytes([header[4], header[5], header[6], header[7]]),
            channels: word(2),
            bits: word(14),
            float,
            block_align: word(12),
        })
    }

    /// What the bridge says on stderr when it starts capturing.
    pub fn describe(&self) -> String {
        format!(
            "capturing {} Hz, {} ch, {}-bit {}",
            self.sample_rate,
            self.channels,
            self.bits,
            if self.float { "float" } else { "pcm" }
        )
    }

    fn bytes_per_sample(&self) -> usize {
        usize::from(self.bits / 8)
    }

    /// One sample, read from the start of `at`, as a number from -1 to 1. A format the script does not read
    /// (8-bit, 64-bit float) is silence.
    fn sample(&self, at: &[u8]) -> f32 {
        match (self.float, self.bits) {
            (true, 32) => f32::from_le_bytes([at[0], at[1], at[2], at[3]]),
            (_, 16) => f32::from(i16::from_le_bytes([at[0], at[1]])) / 32768.0,
            (_, 32) => i32::from_le_bytes([at[0], at[1], at[2], at[3]]) as f32 / 2147483648.0,
            (_, 24) => {
                let value = i32::from(at[0]) | i32::from(at[1]) << 8 | i32::from(at[2] as i8) << 16;
                value as f32 / 8388608.0
            }
            _ => 0.0,
        }
    }
}

/// How many captured frames are averaged into one sample, to bring the rate down to about 48 kHz before the FFT.
/// A tie goes to the even neighbour, like Math.Round in the script: 120 kHz is averaged by 2, not by 3.
pub fn decimation(sample_rate: u32) -> u32 {
    ((f64::from(sample_rate) / 48000.0).round_ties_even() as u32).max(1)
}

/// The last 8192 samples that were captured: one channel (the average of all), at about 48 kHz.
pub struct Samples {
    format: Format,
    decim: u32,
    /// Frames taken into `decim_sum` so far.
    decim_n: u32,
    decim_sum: f32,
    ring: Vec<f32>,
    /// Where the next sample goes.
    pos: usize,
}

impl Samples {
    /// A ring of silence.
    pub fn new(format: Format) -> Self {
        Self {
            format,
            decim: decimation(format.sample_rate),
            decim_n: 0,
            decim_sum: 0.0,
            ring: vec![0.0; RING],
            pos: 0,
        }
    }

    pub fn format(&self) -> &Format {
        &self.format
    }

    /// Takes in one packet from the device: `frames` frames of every channel's sample, or silence when the device
    /// says so. A packet that is shorter than its frames (Windows never hands one over) counts as silence too.
    pub fn push(&mut self, data: &[u8], frames: usize, silent: bool) {
        let channels = usize::from(self.format.channels);
        let bytes_per = self.format.bytes_per_sample();
        let silent = silent || data.len() / (channels * bytes_per).max(1) < frames;
        for frame in 0..frames {
            let mut sum = 0f32;
            if !silent {
                for channel in 0..channels {
                    sum += self
                        .format
                        .sample(&data[(frame * channels + channel) * bytes_per..]);
                }
            }
            self.decim_sum += sum / channels.max(1) as f32;
            self.decim_n += 1;
            if self.decim_n >= self.decim {
                self.ring[self.pos] = self.decim_sum / self.decim as f32;
                self.pos = (self.pos + 1) % RING;
                self.decim_n = 0;
                self.decim_sum = 0.0;
            }
        }
    }
}

/// Turns the ring into bars. It keeps the automatic gain, which carries over from one line of bars to the next.
pub struct Analyzer {
    /// The Hann window.
    window: Vec<f64>,
    re: Vec<f64>,
    im: Vec<f64>,
    band_db: Vec<f64>,
    /// The loudest band of late, in dB: a full bar is a little above it.
    gain_ref: f64,
}

impl Analyzer {
    pub fn new() -> Self {
        let window = (0..FFT)
            .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / (FFT - 1) as f64).cos())
            .collect();
        Self {
            window,
            re: vec![0.0; FFT],
            im: vec![0.0; FFT],
            band_db: Vec::new(),
            gain_ref: GAIN_START,
        }
    }

    /// One character per band for the newest 4096 samples: '0' (empty) to 'o' (full).
    /// The bands are spaced evenly on a logarithmic scale from 45 Hz to 12 kHz, or to half the sample rate when
    /// that is lower.
    pub fn bars(&mut self, samples: &Samples, bands: usize) -> String {
        let start = (samples.pos + RING - FFT) % RING;
        for i in 0..FFT {
            self.re[i] = f64::from(samples.ring[(start + i) % RING]) * self.window[i];
            self.im[i] = 0.0;
        }
        fft(&mut self.re, &mut self.im);
        let power = |i: usize| self.re[i] * self.re[i] + self.im[i] * self.im[i];

        let (sample_rate, decim) = (samples.format.sample_rate, samples.decim.max(1));
        let lo = 45.0;
        // The script divides whole numbers here, and so does this.
        let hi = f64::min(12000.0, f64::from(sample_rate / decim) / 2.0);
        let rate = f64::from(sample_rate) / f64::from(decim);
        let bin_hz = rate / FFT as f64;
        self.band_db.resize(bands, 0.0);
        let mut frame_max = -200.0;
        for (band, level) in self.band_db.iter_mut().enumerate() {
            let f0 = lo * (hi / lo).powf(band as f64 / bands as f64);
            let f1 = lo * (hi / lo).powf((band + 1) as f64 / bands as f64);
            let fc = (f0 * f1).sqrt();
            let (i0, i1) = ((f0 / bin_hz).ceil() as i64, (f1 / bin_hz).floor() as i64);
            let band_power = if i1 > i0 {
                // Wide band: the average energy of the bins inside it.
                let (mut sum, mut count) = (0.0, 0u32);
                let mut i = i0.max(1);
                while i <= i1 && i < (FFT / 2) as i64 {
                    sum += power(i as usize);
                    count += 1;
                    i += 1;
                }
                if count > 0 {
                    sum / f64::from(count)
                } else {
                    0.0
                }
            } else {
                // A band narrower than a bin (bass): between the two nearest bins.
                let x = fc / bin_hz;
                // Never above FFT - 2 for a real sample rate: the cap only keeps the index inside the arrays.
                let k = (x.floor() as i64).clamp(1, FFT as i64 - 2);
                let t = x - k as f64;
                power(k as usize) * (1.0 - t) + power(k as usize + 1) * t
            };
            let mut db = 10.0 * (band_power / (FFT as f64 * FFT as f64) + 1e-14).log10();
            // Music falls off with frequency: lift the highs a little, 3 dB an octave. Math.Log(x, 2) in the
            // script is ln(x) / ln(2).
            db += 3.0 * ((fc / 1000.0).ln() / 2f64.ln());
            *level = db;
            // Not in the script: a level that is not a finite number leaves the gain alone. It takes a sample that
            // is not one to get there, and in the script an endless level would then blank the bars for good.
            if db > frame_max && db.is_finite() {
                frame_max = db;
            }
        }

        // Automatic gain: follow the loudest band, coming down slowly so quiet passages still read as quieter.
        if frame_max > self.gain_ref {
            self.gain_ref = frame_max;
        } else {
            self.gain_ref = f64::max(frame_max, self.gain_ref - GAIN_DECAY);
        }
        let mut bars = String::with_capacity(bands);
        for &db in &self.band_db {
            let level = (db - (self.gain_ref - RANGE)) / (RANGE + HEADROOM);
            // Not a number is an empty bar, as it comes out in the script.
            let level = if level.is_nan() {
                0.0
            } else {
                level.clamp(0.0, 1.0)
            };
            // Ease: keeps the floor quiet and the peaks punchy.
            let level = level * level * (3.0 - 2.0 * level);
            bars.push(char::from(b'0' + (level * LEVELS).round_ties_even() as u8));
        }
        bars
    }
}

/// In-place radix-2 FFT. The twiddle factors are stepped the way the script steps them, so that the rounding is
/// the same.
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut k = 0;
    for j in 1..n {
        let mut bit = n >> 1;
        while k & bit != 0 {
            k ^= bit;
            bit >>= 1;
        }
        k ^= bit;
        if j < k {
            re.swap(j, k);
            im.swap(j, k);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -2.0 * PI / len as f64;
        let (wr, wi) = (angle.cos(), angle.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0, 0.0);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let (xr, xi) = (re[b] * cr - im[b] * ci, re[b] * ci + im[b] * cr);
                re[b] = re[a] - xr;
                im[b] = im[a] - xi;
                re[a] += xr;
                im[a] += xi;
                let next_cr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = next_cr;
            }
        }
        len <<= 1;
    }
}

// The golden vectors are testdata/audio-golden.txt. Nothing here opens a sound device.
#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN: &str = include_str!("../testdata/audio-golden.txt");

    /// The harness's random numbers: tools/audio-golden.ps1, class Lcg.
    struct Lcg(u32);
    impl Lcg {
        fn next(&mut self) -> u32 {
            self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
            self.0
        }
    }

    /// The harness's sine, Signal.Sin: whole numbers and + - * / only, so it comes out the same in .NET and here.
    fn sin(phase: u32) -> f64 {
        let quarter = phase >> 30;
        let mut rest = phase & 0x3FFF_FFFF;
        if quarter & 1 != 0 {
            rest = 0x4000_0000 - rest;
        }
        let t = (f64::from(rest) / 1073741824.0) * (PI / 2.0);
        let t2 = t * t;
        let mut s = 1.0 - t2 / 210.0;
        for divisor in [156.0, 110.0, 72.0, 42.0, 20.0, 6.0] {
            s = 1.0 - t2 / divisor * s;
        }
        let v = t * s;
        if quarter & 2 != 0 {
            -v
        } else {
            v
        }
    }

    /// Signal.Quantize and Signal.Encode.
    fn encode(v: f64, format: &str, to: &mut Vec<u8>) {
        let s24 = (v.clamp(-1.0, 1.0) * 8388607.0 + 0.5).floor() as i32;
        match format {
            "pcm16" => to.extend_from_slice(&((s24 >> 8) as i16).to_le_bytes()),
            "pcm24" => to.extend_from_slice(&s24.to_le_bytes()[..3]),
            "pcm32" => to.extend_from_slice(&(s24 << 8).to_le_bytes()),
            "f32" => to.extend_from_slice(&((f64::from(s24) / 8388608.0) as f32).to_le_bytes()),
            other => panic!("format {other}"),
        }
    }

    fn format_of(name: &str, sample_rate: u32, channels: u16) -> Format {
        let bits = match name {
            "pcm16" => 16,
            "pcm24" => 24,
            _ => 32,
        };
        Format {
            sample_rate,
            channels,
            bits,
            float: name == "f32",
            block_align: channels * (bits / 8),
        }
    }

    enum Part {
        Sine { step: u32, level: f64 },
        Noise { random: Lcg, level: f64 },
    }

    /// The value of `key=` on a "case" or "convert" line.
    fn field<'a>(line: &'a str, key: &str) -> &'a str {
        line.split(' ')
            .find_map(|word| word.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_else(|| panic!("no {key} in {line}"))
    }

    fn number<T: std::str::FromStr>(line: &str, key: &str) -> T {
        field(line, key)
            .parse()
            .unwrap_or_else(|_| panic!("{key} in {line}"))
    }

    fn f64_of(hex: &str) -> f64 {
        f64::from_bits(u64::from_str_radix(hex, 16).unwrap())
    }

    /// What the script made of one case: every frame's bars and gain reference, and for some frames every band's dB.
    struct Expected {
        bars: String,
        gain_ref: f64,
        band_db: Option<Vec<f64>>,
    }

    /// The "case" lines with the lines that follow each.
    fn cases() -> Vec<(&'static str, Vec<Expected>)> {
        let mut cases: Vec<(&str, Vec<Expected>)> = Vec::new();
        for line in GOLDEN.lines() {
            if line.starts_with("case ") {
                cases.push((line, Vec::new()));
            } else if let Some(frame) = line.strip_prefix("frame ") {
                let (bars, gain_ref) = frame.split_once(' ').unwrap();
                cases.last_mut().unwrap().1.push(Expected {
                    bars: bars.to_string(),
                    gain_ref: f64_of(gain_ref),
                    band_db: None,
                });
            } else if let Some(db) = line.strip_prefix("db ") {
                let frame = cases.last_mut().unwrap().1.last_mut().unwrap();
                frame.band_db = Some(db.split(' ').map(f64_of).collect());
            }
        }
        cases
    }

    /// How far a level in dB may be from the script's. See the test below for what was measured.
    const TOLERANCE_DB: f64 = 1e-6;

    /// How far this code is from the script over all golden cases.
    #[derive(Debug, Default)]
    struct Distance {
        frames: usize,
        bars: usize,
        /// Bars that are not the script's.
        bars_off: usize,
        /// The largest difference in a band's level, in dB.
        db: f64,
        /// The largest difference in the gain reference, in dB.
        gain: f64,
    }

    /// Plays one case the way the harness does (Ref.Case): 33 ms of sound in packets of 10 ms, then a line of bars.
    fn play(case: &str, expected: &[Expected], distance: &mut Distance) {
        let (rate, channels): (u32, u16) = (number(case, "rate"), number(case, "channels"));
        let (format, bands): (&str, usize) = (field(case, "format"), number(case, "bands"));
        let mut gains = Vec::new();
        for step in field(case, "envelope").split(',') {
            let (count, gain) = step.split_once('x').unwrap();
            for _ in 0..count.parse::<usize>().unwrap() {
                gains.push(f64::from(gain.parse::<u32>().unwrap()) / 1000.0);
            }
        }
        let mut parts: Vec<Part> = field(case, "signal")
            .split('+')
            .map(|part| {
                let words: Vec<&str> = part.split(':').collect();
                let level = f64::from(words[2].parse::<u32>().unwrap()) / 1000.0;
                match words[0] {
                    "sine" => Part::Sine {
                        step: ((words[1].parse::<u64>().unwrap() << 32) / u64::from(rate)) as u32,
                        level,
                    },
                    "noise" => Part::Noise {
                        random: Lcg(words[1].parse().unwrap()),
                        level,
                    },
                    other => panic!("signal {other}"),
                }
            })
            .collect();
        assert_eq!(gains.len(), expected.len(), "{case}");

        let mut samples = Samples::new(format_of(format, rate, channels));
        assert_eq!(samples.decim, number::<u32>(case, "decim"), "{case}");
        let mut analyzer = Analyzer::new();
        let (per_frame, per_packet) = (rate as usize * 33 / 1000, rate as usize / 100);
        let mut n = 0u64;
        for (frame, want) in expected.iter().enumerate() {
            let mut done = 0;
            while done < per_frame {
                let count = per_packet.min(per_frame - done);
                let mut data = Vec::new();
                for _ in 0..count {
                    for channel in 0..u32::from(channels) {
                        let mut v = 0.0;
                        for part in &mut parts {
                            match part {
                                Part::Sine { step, level } => {
                                    let phase = (u64::from(*step).wrapping_mul(n) as u32)
                                        .wrapping_add(channel.wrapping_mul(0x1000_0000));
                                    v += *level * sin(phase);
                                }
                                Part::Noise { random, level } => {
                                    v += *level * (f64::from(random.next() >> 8) / 8388608.0 - 1.0);
                                }
                            }
                        }
                        encode(v * gains[frame], format, &mut data);
                    }
                    n += 1;
                }
                samples.push(&data, count, false);
                done += count;
            }

            let bars = analyzer.bars(&samples, bands);
            let where_ = format!("frame {frame} of {case}");
            assert_eq!(bars, want.bars, "{where_}");
            distance.frames += 1;
            distance.bars += bars.len();
            distance.bars_off += bars
                .bytes()
                .zip(want.bars.bytes())
                .filter(|(a, b)| a != b)
                .count();
            let gain = (analyzer.gain_ref - want.gain_ref).abs();
            assert!(gain <= TOLERANCE_DB, "{where_}: the gain is {gain} dB off");
            distance.gain = distance.gain.max(gain);
            if let Some(band_db) = &want.band_db {
                assert_eq!(analyzer.band_db.len(), band_db.len(), "{where_}");
                for (band, (have, want)) in analyzer.band_db.iter().zip(band_db).enumerate() {
                    let off = (have - want).abs();
                    assert!(off <= TOLERANCE_DB, "{where_}: band {band} is {off} dB off");
                    distance.db = distance.db.max(off);
                }
            }
        }
    }

    // Every frame of every case comes out with exactly the script's bars: no bar may differ, not by one level
    // either. Measured on the PC this was written on, over all 16 cases (370 frames, 19718 bars): 0 bars differ.
    // The levels in dB that the bars are made from were compared with the script's own doubles, which the golden
    // file holds bit for bit: the largest difference in any band is 1.9e-11 dB, and in the gain reference 7.1e-15
    // dB. They are not the same bits because cos, sin, pow, ln and log10 come from the C runtime, and .NET's copy
    // of it rounds a last bit differently here and there. One level of a bar is about 0.7 dB, so a bar only
    // changes if such a difference falls on a rounding step. The test allows 1e-6 dB, to leave room for the C
    // runtime of another build machine.
    #[test]
    fn the_bars_are_the_scripts_for_every_golden_case() {
        let cases = cases();
        let mut distance = Distance::default();
        for (case, expected) in &cases {
            play(case, expected, &mut distance);
        }
        println!("{} cases: {distance:?}", cases.len());
        assert_eq!(distance.bars_off, 0);
        // The file is the one the harness makes, with nothing left out.
        assert_eq!((cases.len(), distance.frames), (16, 370));
    }

    #[test]
    fn the_golden_cases_cover_what_they_should() {
        let cases = cases();
        let has = |key: &str, value: &str| cases.iter().any(|(case, _)| field(case, key) == value);
        for name in [
            "sine-440",
            "three-tones",
            "noise",
            "loud-then-quiet",
            "silence",
        ] {
            assert!(
                cases
                    .iter()
                    .any(|(case, _)| case.split(' ').nth(1) == Some(name)),
                "{name}"
            );
        }
        for (rate, decim) in [
            ("44100", "1"),
            ("48000", "1"),
            ("96000", "2"),
            ("192000", "4"),
        ] {
            assert!(
                cases
                    .iter()
                    .any(|(case, _)| field(case, "rate") == rate && field(case, "decim") == decim),
                "{rate}"
            );
        }
        for bands in ["1", "24", "48", "96", "256"] {
            assert!(has("bands", bands), "{bands} bands");
        }
        for format in ["f32", "pcm16", "pcm24", "pcm32"] {
            assert!(has("format", format), "{format}");
        }
        // A sequence each, so that the gain carries over; and bars that are neither all empty nor all the same.
        for (case, frames) in &cases {
            assert!(frames.len() >= 6, "{case}");
            assert!(frames.first().unwrap().band_db.is_some(), "{case}");
            assert!(frames.last().unwrap().band_db.is_some(), "{case}");
        }
        let loud = &cases
            .iter()
            .find(|(case, _)| case.contains("loud-then-quiet"))
            .unwrap()
            .1;
        assert_ne!(loud[5].bars, loud[30].bars);
        assert!(loud[5].gain_ref > loud[30].gain_ref);
        assert!(loud[30].gain_ref > loud[45].gain_ref);
        assert_eq!(loud.last().unwrap().bars, "0".repeat(48));
    }

    #[test]
    fn the_decimation_is_the_scripts_for_every_golden_rate() {
        let mut rates = 0;
        for line in GOLDEN.lines().filter(|line| line.starts_with("decim ")) {
            let words: Vec<u32> = line
                .split(' ')
                .skip(1)
                .map(|w| w.parse().unwrap())
                .collect();
            assert_eq!(decimation(words[0]), words[1], "{line}");
            rates += 1;
        }
        assert_eq!(rates, 19);
        // A tie goes to the even neighbour.
        assert_eq!(decimation(72000), 2);
        assert_eq!(decimation(120000), 2);
        assert_eq!(decimation(216000), 4);
        assert_eq!(decimation(0), 1);
    }

    /// Makes the packets of a "convert" line the way the harness does (Ref.Convert) and takes them in.
    fn convert(line: &str) -> Samples {
        let format = Format {
            sample_rate: 48000 * number::<u32>(line, "decim"),
            channels: number(line, "channels"),
            bits: number(line, "bits"),
            float: field(line, "float") == "1",
            block_align: 0,
        };
        let mut samples = Samples::new(format);
        samples.pos = number(line, "start");
        assert_eq!(samples.decim, number::<u32>(line, "decim"));
        let mut random = Lcg(number(line, "seed"));
        for packet in field(line, "packets").split(',') {
            let silent = packet.ends_with('s');
            let frames: usize = packet.trim_end_matches('s').parse().unwrap();
            let count = frames * usize::from(format.channels);
            let mut data = Vec::new();
            if format.float && format.bits == 32 {
                for _ in 0..count {
                    let fraction = random.next() & 0x807F_FFFF;
                    let exponent = 100 + (random.next() >> 16) % 27;
                    data.extend_from_slice(&(fraction | exponent << 23).to_le_bytes());
                }
            } else {
                for _ in 0..count * usize::from(format.bits / 8) {
                    data.push((random.next() >> 24) as u8);
                }
            }
            samples.push(&data, frames, silent);
        }
        samples
    }

    // Every format, 1, 2 and 6 channels, decimation by 1, 2 and 4, packets that end in the middle of a decimation
    // step, the end of the ring, packets flagged as silent, and formats the script reads as silence: the ring
    // holds the script's floats bit for bit.
    #[test]
    fn bytes_become_the_scripts_samples_for_every_golden_packet() {
        let mut lines = GOLDEN.lines();
        let (mut vectors, mut values, mut formats) = (0, 0, Vec::new());
        while let Some(line) = lines.next() {
            if !line.starts_with("convert ") {
                continue;
            }
            let samples = convert(line);
            let ring: Vec<&str> = lines.next().unwrap().split(' ').collect();
            assert_eq!(ring[0], "ring", "{line}");
            assert_eq!(samples.pos, ring[1].parse::<usize>().unwrap(), "{line}");
            assert_eq!(samples.decim_n, ring[2].parse::<u32>().unwrap(), "{line}");
            assert_eq!(
                format!("{:08x}", samples.decim_sum.to_bits()),
                ring[3],
                "{line}"
            );
            let start: usize = number(line, "start");
            for (i, want) in ring[4..].iter().enumerate() {
                let have = samples.ring[(start + i) % RING];
                assert_eq!(
                    format!("{:08x}", have.to_bits()),
                    *want,
                    "value {i} of {line}"
                );
                values += 1;
            }
            // Nothing was written past them.
            assert_eq!((start + ring.len() - 4) % RING, samples.pos, "{line}");
            vectors += 1;
            formats.push((number::<u16>(line, "bits"), field(line, "float") == "1"));
        }
        assert_eq!((vectors, values), (45, 1090));
        for format in [
            (32, true),
            (16, false),
            (24, false),
            (32, false),
            (8, false),
            (64, true),
        ] {
            assert!(formats.contains(&format), "{format:?}");
        }
    }

    fn mono(bits: u16, float: bool) -> Format {
        Format {
            sample_rate: 48000,
            channels: 1,
            bits,
            float,
            block_align: bits / 8,
        }
    }

    #[test]
    fn a_sample_is_read_as_a_number_from_minus_one_to_one() {
        assert_eq!(mono(32, true).sample(&0.25f32.to_le_bytes()), 0.25);
        assert_eq!(mono(32, true).sample(&(-1.0f32).to_le_bytes()), -1.0);
        assert_eq!(mono(16, false).sample(&16384i16.to_le_bytes()), 0.5);
        assert_eq!(mono(16, false).sample(&i16::MIN.to_le_bytes()), -1.0);
        assert_eq!(
            mono(16, false).sample(&i16::MAX.to_le_bytes()),
            32767.0 / 32768.0
        );
        assert_eq!(mono(24, false).sample(&[0x00, 0x00, 0x40]), 0.5);
        assert_eq!(mono(24, false).sample(&[0x00, 0x00, 0x80]), -1.0);
        assert_eq!(
            mono(24, false).sample(&[0xff, 0xff, 0xff]),
            -1.0 / 8388608.0
        );
        assert_eq!(
            mono(24, false).sample(&[0xff, 0xff, 0x7f]),
            8388607.0 / 8388608.0
        );
        assert_eq!(mono(32, false).sample(&(1i32 << 30).to_le_bytes()), 0.5);
        assert_eq!(mono(32, false).sample(&i32::MIN.to_le_bytes()), -1.0);
        // Float is only read as float at 32 bits; at 16 it is read as whole numbers, as the script does.
        assert_eq!(mono(16, true).sample(&16384i16.to_le_bytes()), 0.5);
        // What the script does not read is silence.
        assert_eq!(mono(8, false).sample(&[200]), 0.0);
        assert_eq!(mono(64, true).sample(&0.5f64.to_le_bytes()), 0.0);
    }

    #[test]
    fn the_channels_are_averaged_and_the_frames_decimated() {
        let stereo = Format {
            sample_rate: 96000,
            channels: 2,
            bits: 16,
            float: false,
            block_align: 4,
        };
        let mut samples = Samples::new(stereo);
        assert_eq!(samples.decim, 2);
        let frames: Vec<u8> = [8192i16, 24576, 16384, 16384, -32768, 0]
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        samples.push(&frames, 3, false);
        // (0.25 + 0.75) / 2 and (0.5 + 0.5) / 2, averaged; the third frame waits for a fourth.
        assert_eq!(samples.ring[0], 0.5);
        assert_eq!(
            (samples.pos, samples.decim_n, samples.decim_sum),
            (1, 1, -0.5)
        );
        samples.push(&frames[..4], 1, false);
        assert_eq!(samples.ring[1], 0.0);
        assert_eq!(
            (samples.pos, samples.decim_n, samples.decim_sum),
            (2, 0, 0.0)
        );
    }

    #[test]
    fn a_silent_or_short_packet_is_silence() {
        let mut samples = Samples::new(mono(16, false));
        let loud = 16384i16.to_le_bytes().repeat(4);
        samples.push(&loud, 4, true);
        assert_eq!((samples.pos, &samples.ring[..4]), (4, &[0.0f32; 4][..]));
        // Fewer bytes than the frames need: nothing is read past the end.
        samples.push(&loud[..7], 4, false);
        assert_eq!((samples.pos, &samples.ring[4..8]), (8, &[0.0f32; 4][..]));
        samples.push(&[], 3, false);
        assert_eq!(samples.pos, 11);
        samples.push(&loud, 4, false);
        assert_eq!(&samples.ring[11..15], &[0.5f32; 4][..]);
        // A format without channels or without bytes is silence as well.
        for (channels, bits) in [(0, 16), (2, 0), (2, 4)] {
            let mut odd = Samples::new(Format {
                channels,
                bits,
                ..mono(16, false)
            });
            odd.push(&loud, 4, false);
            assert_eq!((odd.pos, &odd.ring[..4]), (4, &[0.0f32; 4][..]));
        }
    }

    #[test]
    fn the_ring_goes_round() {
        let mut samples = Samples::new(mono(16, false));
        samples.pos = RING - 2;
        samples.push(&16384i16.to_le_bytes().repeat(5), 5, false);
        assert_eq!(samples.pos, 3);
        assert_eq!(&samples.ring[RING - 2..], &[0.5f32; 2][..]);
        assert_eq!(&samples.ring[..4], &[0.5, 0.5, 0.5, 0.0][..]);
    }

    fn wave_format(tag: u16, channels: u16, rate: u32, bits: u16, extra: &[u8]) -> Vec<u8> {
        let block = channels * (bits / 8);
        let mut header = Vec::new();
        header.extend_from_slice(&tag.to_le_bytes());
        header.extend_from_slice(&channels.to_le_bytes());
        header.extend_from_slice(&rate.to_le_bytes());
        header.extend_from_slice(&(rate * u32::from(block)).to_le_bytes());
        header.extend_from_slice(&block.to_le_bytes());
        header.extend_from_slice(&bits.to_le_bytes());
        header.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        header.extend_from_slice(extra);
        header
    }

    /// The 22 bytes that make a WAVEFORMATEX a WAVEFORMATEXTENSIBLE: valid bits, channel mask, sub-format.
    fn extension(valid_bits: u16, subtype: u8) -> Vec<u8> {
        let mut extra = Vec::new();
        extra.extend_from_slice(&valid_bits.to_le_bytes());
        extra.extend_from_slice(&3u32.to_le_bytes());
        extra.push(subtype);
        extra.extend_from_slice(&SUBTYPE_IEEE_FLOAT[1..]);
        extra
    }

    #[test]
    fn a_mix_format_is_read_from_its_bytes() {
        let float = Format::parse(&wave_format(3, 2, 48000, 32, &[])).unwrap();
        assert_eq!(
            float,
            Format {
                sample_rate: 48000,
                channels: 2,
                bits: 32,
                float: true,
                block_align: 8
            }
        );
        assert_eq!(float.describe(), "capturing 48000 Hz, 2 ch, 32-bit float");
        let pcm = Format::parse(&wave_format(1, 6, 44100, 16, &[])).unwrap();
        assert_eq!(
            (pcm.float, pcm.channels, pcm.bits, pcm.block_align),
            (false, 6, 16, 12)
        );
        assert_eq!(pcm.describe(), "capturing 44100 Hz, 6 ch, 16-bit pcm");
        // The usual one: extensible, with the float sub-format.
        let usual = Format::parse(&wave_format(0xFFFE, 2, 192000, 32, &extension(32, 3))).unwrap();
        assert_eq!(
            (usual.float, usual.sample_rate, usual.bits),
            (true, 192000, 32)
        );
        // Extensible with the PCM sub-format, 24 valid bits in 32, is read as 32-bit whole numbers.
        let pcm24in32 =
            Format::parse(&wave_format(0xFFFE, 2, 96000, 32, &extension(24, 1))).unwrap();
        assert_eq!((pcm24in32.float, pcm24in32.bits), (false, 32));
        let pcm24 = Format::parse(&wave_format(0xFFFE, 2, 48000, 24, &extension(24, 1))).unwrap();
        assert_eq!((pcm24.float, pcm24.bits, pcm24.block_align), (false, 24, 6));
    }

    #[test]
    fn a_mix_format_that_is_cut_short_is_not_read_past_its_end() {
        let whole = wave_format(0xFFFE, 2, 48000, 32, &extension(32, 3));
        assert_eq!(whole.len(), 40);
        assert_eq!(Format::header_len(whole[..18].try_into().unwrap()), 40);
        // Without its sub-format it is not float.
        assert!(!Format::parse(&whole[..39]).unwrap().float);
        assert!(!Format::parse(&whole[..18]).unwrap().float);
        assert_eq!(Format::parse(&whole[..15]), None);
        assert_eq!(Format::parse(&[]), None);
        // Only an extensible format that says it has the 22 bytes is read as 40.
        let plain = wave_format(3, 2, 48000, 32, &[]);
        assert_eq!(Format::header_len(plain[..18].try_into().unwrap()), 18);
        let short = wave_format(0xFFFE, 2, 48000, 32, &[0; 4]);
        assert_eq!(Format::header_len(short[..18].try_into().unwrap()), 18);
        // A plain format that is followed by other bytes ignores them.
        let mut odd = wave_format(1, 2, 48000, 16, &[0; 22]);
        odd[24..40].copy_from_slice(&SUBTYPE_IEEE_FLOAT);
        assert!(!Format::parse(&odd).unwrap().float);
    }

    #[test]
    fn silence_is_empty_bars_and_the_gain_comes_down_slowly() {
        let samples = Samples::new(mono(32, true));
        let mut analyzer = Analyzer::new();
        for frame in 1..=5 {
            assert_eq!(analyzer.bars(&samples, 48), "0".repeat(48));
            assert!(
                (analyzer.gain_ref - (GAIN_START - GAIN_DECAY * f64::from(frame))).abs() < 1e-9
            );
        }
        assert_eq!(analyzer.bars(&samples, 1), "0");
        assert_eq!(analyzer.bars(&samples, 256).len(), 256);
    }

    #[test]
    fn samples_that_are_not_numbers_give_empty_bars_and_leave_the_gain_alone() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut samples = Samples::new(mono(32, true));
            let mut analyzer = Analyzer::new();
            let tone: Vec<u8> = (0..FFT)
                .flat_map(|i| {
                    (0.5 * sin((i as u32).wrapping_mul(0x0400_0000)) as f32).to_le_bytes()
                })
                .collect();
            samples.push(&tone, FFT, false);
            let before = analyzer.bars(&samples, 48);
            assert_ne!(before, "0".repeat(48));
            let gain = analyzer.gain_ref;

            samples.push(&bad.to_le_bytes(), 1, false);
            let bars = analyzer.bars(&samples, 48);
            assert!(
                bars.bytes().all(|bar| (b'0'..=b'o').contains(&bar)),
                "{bars}"
            );
            assert!(
                analyzer.gain_ref.is_finite() && analyzer.gain_ref <= gain,
                "{bad}"
            );
            // And once it is out of the window the bars are back.
            samples.push(&tone, FFT, false);
            assert_eq!(analyzer.bars(&samples, 48), before);
        }
    }

    #[test]
    fn no_sample_rate_or_band_count_can_make_it_panic() {
        for sample_rate in [0, 1, 7, 8000, 11025, 44100, 384000, 1_000_000, u32::MAX] {
            let format = Format {
                sample_rate,
                ..mono(16, false)
            };
            let mut samples = Samples::new(format);
            samples.push(&12345i16.to_le_bytes().repeat(300), 300, false);
            let mut analyzer = Analyzer::new();
            for bands in [1, 2, 48, 256, 1000] {
                assert_eq!(
                    analyzer.bars(&samples, bands).len(),
                    bands,
                    "{sample_rate} Hz"
                );
            }
        }
    }

    #[test]
    fn a_tone_lights_the_band_it_is_in() {
        // 1 kHz at 48 kHz: 48 bands from 45 Hz to 12 kHz put it in band 26.
        let mut samples = Samples::new(mono(32, true));
        let step = ((1000u64 << 32) / 48000) as u32;
        let tone: Vec<u8> = (0..FFT as u32)
            .flat_map(|i| (0.5 * sin(step.wrapping_mul(i)) as f32).to_le_bytes())
            .collect();
        samples.push(&tone, FFT, false);
        let bars = Analyzer::new().bars(&samples, 48);
        let loudest = bars
            .bytes()
            .enumerate()
            .max_by_key(|&(_, bar)| bar)
            .unwrap();
        assert_eq!(loudest.0, 26, "{bars}");
        assert!(loudest.1 >= b'0' + 50, "{bars}");
        assert_eq!(&bars[..20], "0".repeat(20), "{bars}");
    }
}
