//! audio: what the machine plays, as a WAV file and in words.
//!
//! A recording goes to its file while the machine runs, so its length costs no memory.
//! An agent cannot listen to it, so `report` reads the file back and says how loud it is
//! over time and which frequencies are the strongest.
//!
//! Levels are dBFS of the RMS: 0 dB is a square wave at full scale, and a sine at full
//! scale is -3 dB. A constant offset, which many a beeper has, makes no sound and is not
//! counted.

use emu_modules::emu_core::{Machine, Time, MS, SEC};
use std::f64::consts::TAU;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// The rate the machines are asked for, in Hz.
pub const RATE: u32 = 48000;
/// The machine runs this long at a time, as it does in the desktop version. The mixer
/// only keeps the last second for a host that does not take its sound, and a sound
/// device may be no more exact than this about when a signal turned it on or off.
const SLICE: Time = 10 * MS;
const HEADER: u64 = 44;
/// Bytes of a stereo frame of 16-bit samples.
const FRAME: u64 = 4;
/// A WAV file counts its bytes in 32 bits.
const MAX_FRAMES: u64 = (u32::MAX as u64 - HEADER) / FRAME;

/// Let the machine run, as `Machine::run_for`, and give its sound to the recording. The
/// slices are the same without one: recording changes nothing in the machine.
pub fn run_for(m: &mut Machine, rec: &mut Option<Recording>, dt: Time) {
    let end = m.now().saturating_add(dt);
    while m.now() < end {
        let before = m.now();
        m.run_until(end.min(before.saturating_add(SLICE)));
        if let Some(r) = rec {
            r.push(&m.take_audio());
        }
        // (a breakpoint holds it)
        if m.debug_stopped() || m.now() == before {
            break;
        }
    }
}

// ====================================================================== recording

pub struct Recording {
    pub path: PathBuf,
    file: BufWriter<File>,
    frames: u64,
    /// the machine's time when it began
    pub since: Time,
    /// why nothing more goes into the file
    pub failed: Option<String>,
}

impl Recording {
    pub fn start(path: &Path, m: &mut Machine) -> Result<Recording, String> {
        let file = File::create(path).map_err(|e| format!("{}: {}", path.display(), e))?;
        // what was played before is not part of it
        m.take_audio();
        let mut r = Recording { path: path.to_path_buf(), file: BufWriter::new(file), frames: 0, since: m.now(), failed: None };
        r.sync()?;
        Ok(r)
    }

    pub fn seconds(&self) -> f64 {
        self.frames as f64 / RATE as f64
    }

    fn push(&mut self, samples: &[f32]) {
        if self.failed.is_some() {
            return;
        }
        let room = (MAX_FRAMES - self.frames).min(samples.len() as u64 / 2) as usize;
        let bytes: Vec<u8> = samples[..room * 2].iter().flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()).collect();
        match self.file.write_all(&bytes) {
            Ok(()) => self.frames += room as u64,
            Err(e) => self.failed = Some(format!("{}: {}", self.path.display(), e)),
        }
        if room < samples.len() / 2 {
            self.failed = Some("the file is full (a WAV file ends at 4 GB)".into());
        }
    }

    /// Bring the file up to date, its header too: it can be read from now on.
    pub fn sync(&mut self) -> Result<(), String> {
        let data = (self.frames * FRAME) as u32;
        let mut h = Vec::with_capacity(HEADER as usize);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(HEADER as u32 - 8 + data).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes()); // PCM
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&RATE.to_le_bytes());
        h.extend_from_slice(&(RATE * FRAME as u32).to_le_bytes());
        h.extend_from_slice(&(FRAME as u16).to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&data.to_le_bytes());
        let mut write = || {
            self.file.seek(SeekFrom::Start(0))?;
            self.file.write_all(&h)?;
            self.file.seek(SeekFrom::Start(HEADER + self.frames * FRAME))?;
            self.file.flush()
        };
        write().map_err(|e| format!("{}: {}", self.path.display(), e))
    }
}

/// A recording that nobody stopped is a whole file all the same.
impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.sync();
    }
}

// ====================================================================== reading

/// A WAV file of 16-bit samples, mono or stereo, read in parts.
struct Wav {
    file: BufReader<File>,
    rate: u32,
    channels: usize,
    data: u64,
    frames: u64,
}

impl Wav {
    fn open(path: &Path) -> Result<Wav, String> {
        let fail = |e: std::io::Error| format!("{}: {}", path.display(), e);
        let bad = |what: &str| format!("{}: {}", path.display(), what);
        let file = File::open(path).map_err(fail)?;
        let len = file.metadata().map_err(fail)?.len();
        let mut file = BufReader::new(file);
        let mut head = [0u8; 12];
        if file.read_exact(&mut head).is_err() || &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
            return Err(bad("not a WAV file"));
        }
        let u16_at = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        let u32_at = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let (mut at, mut format) = (12u64, None);
        loop {
            let mut h = [0u8; 8];
            file.seek(SeekFrom::Start(at)).map_err(fail)?;
            file.read_exact(&mut h).map_err(|_| bad("a WAV file without samples"))?;
            let size = u32_at(&h, 4) as u64;
            at += 8;
            match &h[..4] {
                b"fmt " => {
                    let mut f = [0u8; 16];
                    file.read_exact(&mut f).map_err(fail)?;
                    let (tag, channels, rate, bits) = (u16_at(&f, 0), u16_at(&f, 2) as usize, u32_at(&f, 4), u16_at(&f, 14));
                    if !(tag == 1 || tag == 0xFFFE) || bits != 16 || !(1..=2).contains(&channels) || rate == 0 {
                        return Err(bad("only 16-bit PCM, mono or stereo, can be read"));
                    }
                    format = Some((rate, channels));
                }
                b"data" => {
                    let (rate, channels) = format.ok_or_else(|| bad("a WAV file without a format"))?;
                    let frames = size.min(len.saturating_sub(at)) / (2 * channels as u64);
                    return Ok(Wav { file, rate, channels, data: at, frames });
                }
                _ => {}
            }
            at += size + (size & 1);
        }
    }

    /// `n` frames from `from`; a mono file has the same on both sides.
    fn read(&mut self, from: u64, n: usize) -> Result<Vec<[f32; 2]>, String> {
        let size = 2 * self.channels;
        let mut b = vec![0u8; n * size];
        self.file.seek(SeekFrom::Start(self.data + from * size as u64)).map_err(|e| e.to_string())?;
        self.file.read_exact(&mut b).map_err(|e| e.to_string())?;
        let v = |b: &[u8]| i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0;
        Ok(b.chunks_exact(size).map(|f| [v(f), v(&f[size - 2..])]).collect())
    }
}

// ====================================================================== levels

/// The level of a stretch, each side by itself.
#[derive(Clone, Copy, Default)]
struct Level {
    n: u64,
    sum: [f64; 2],
    square: [f64; 2],
    peak: f32,
    peak_at: u64,
    /// samples at full scale, where the mixer cuts off what is louder
    full: u64,
}

impl Level {
    fn add(&mut self, frames: &[[f32; 2]], from: u64) {
        for (i, f) in frames.iter().enumerate() {
            for (c, &v) in f.iter().enumerate() {
                self.sum[c] += v as f64;
                self.square[c] += v as f64 * v as f64;
                if v.abs() > self.peak {
                    self.peak = v.abs();
                    self.peak_at = from + i as u64;
                }
                self.full += u64::from(v.abs() >= 1.0);
            }
        }
        self.n += frames.len() as u64;
    }

    /// The mean square of one side without its offset.
    fn power(&self, c: usize) -> f64 {
        let n = self.n.max(1) as f64;
        (self.square[c] / n - (self.sum[c] / n).powi(2)).max(0.0)
    }
}

/// A mean square in dBFS; below what 16 bits can hold there is nothing.
fn db(power: f64) -> Option<f64> {
    (power > 1e-10).then(|| 10.0 * power.log10())
}

fn db_text(power: f64) -> String {
    db(power).map_or("silent".into(), |d| format!("{:.1} dBFS", d))
}

/// What `report` is to look at.
#[derive(Default)]
pub struct Part {
    /// seconds from the start of the recording
    pub from: Option<f64>,
    pub to: Option<f64>,
    pub interval_ms: Option<u64>,
}

/// How many levels are shown at most, and how many when nobody says.
const MAX_ROWS: u64 = 1000;
const ROWS: u64 = 40;

/// The length, the level over time and the strongest frequencies of a WAV file or a part
/// of it.
pub fn report(path: &Path, part: &Part) -> Result<String, String> {
    let mut w = Wav::open(path)?;
    let rate = w.rate as f64;
    let secs = |f: u64| f as f64 / rate;
    let mut s = format!("{}: {:.3} s, {} Hz, 16-bit {}\n", path.display(), secs(w.frames), w.rate, if w.channels == 2 { "stereo" } else { "mono" });
    if w.frames == 0 {
        return Ok(s + "nothing in it: the machine did not run\n");
    }
    // (a file ends at the frame, so its length as shown is not past the end)
    let frame = |t: f64| (t.max(0.0) * rate).round() as u64;
    let from = part.from.map_or(0, frame);
    let to = part.to.map_or(w.frames, frame).min(w.frames);
    if from >= w.frames {
        return Err(format!("from: the recording ends at {:.3} s", secs(w.frames)));
    }
    if from >= to {
        return Err("to: later than from".into());
    }
    let len = to - from;
    let step_ms = match part.interval_ms {
        Some(0) => return Err("interval_ms: 1 or more".into()),
        Some(ms) => ms,
        None => {
            let nice = [10u64, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10_000, 20_000, 60_000, 300_000];
            nice.into_iter().find(|ms| len as f64 <= (ms * ROWS) as f64 * rate / 1000.0).unwrap_or(1_200_000)
        }
    };
    let step = ((step_ms as f64 * rate / 1000.0).round() as u64).max(1);
    if len.div_ceil(step) > MAX_ROWS {
        return Err(format!("interval_ms: over {} levels; take a longer one, or a shorter part with from and to", MAX_ROWS));
    }

    let (mut all, mut rows, mut power) = (Level::default(), vec![], [0.0f64; 2]);
    let mut at = from;
    while at < to {
        // (a scrap at the end belongs to the last one: a run is a sample longer than its time)
        let end = if to - at < step + step / 10 + 2 { to } else { at + step };
        let mut row = Level::default();
        let mut p = at;
        while p < end {
            let n = (end - p).min(1 << 16) as usize;
            let frames = w.read(p, n)?;
            row.add(&frames, p);
            all.add(&frames, p);
            p += n as u64;
        }
        for (c, sum) in power.iter_mut().enumerate() {
            *sum += row.power(c) * row.n as f64;
        }
        rows.push((at, (row.power(0) + row.power(1)) / 2.0));
        at = end;
    }
    let power = power.map(|v| v / len as f64);

    if (from, to) != (0, w.frames) {
        s += &format!("the part from {:.3} to {:.3} s\n", secs(from), secs(to));
    }
    if rows.iter().all(|r| db(r.1).is_none()) {
        return Ok(s + "silent all the way\n");
    }
    s += &format!("peak {:.1} dBFS at {:.3} s", 20.0 * all.peak.log10(), secs(all.peak_at));
    s += &format!("; RMS {} (left {}, right {})\n", db_text((power[0] + power[1]) / 2.0), db_text(power[0]), db_text(power[1]));
    if all.full > 0 {
        s += &format!("{} samples at full scale: it may be clipped\n", all.full);
    }
    let offset = all.sum.map(|v| v / len as f64);
    if offset.iter().any(|v| v.abs() > 0.001) {
        s += &format!("offset (no sound, not in the RMS): left {:.3}, right {:.3}\n", offset[0], offset[1]);
    }
    s += &format!("RMS in dBFS, one per {} ms ('-': silent):\n", step_ms);
    for line in rows.chunks(10) {
        let v: Vec<String> = line.iter().map(|r| format!("{:>6}", db(r.1).map_or("-".into(), |d| format!("{:.1}", d)))).collect();
        s += &format!("{:>9.3} s {}\n", secs(line[0].0), v.join(" "));
    }

    let tones = tones(&mut w, from, to)?;
    if tones.is_empty() {
        s += "no frequency stands out\n";
    } else {
        s += "strongest frequencies (RMS over the part):\n";
        for (i, t) in tones.iter().enumerate() {
            s += &format!("{:>9.1} Hz {:>6.1} dBFS  {}{}\n", t.hz, 10.0 * t.power.log10(), note(t.hz), harmonic(t, &tones[..i]));
        }
    }
    Ok(s)
}

// ====================================================================== frequencies

struct Tone {
    hz: f64,
    power: f64,
}

/// The transform's length: 1.4 s at 48 kHz, which tells the low notes apart.
const FFT: usize = 1 << 16;
/// How many transforms a part gets at most (enough for 20 minutes); a longer one is
/// looked at with gaps.
const MAX_FFTS: u64 = 4000;
const TONES: usize = 12;

/// The strongest frequencies between two frames, the strongest first: peaks of the power
/// spectrum, averaged over the part. Both sides count, also where they are out of phase.
///
/// Two averages are taken. One is of the windows that lie inside the part: it is clean,
/// but what sounds at the part's edges is faint in it, as the windows fade there. The
/// other has windows across the edges too, so that every moment counts the same, and
/// gives the levels; the cut at the edges blurs it, so a faint tone near a loud one may
/// only show in the first.
fn tones(w: &mut Wav, from: u64, to: u64) -> Result<Vec<Tone>, String> {
    let len = to - from;
    let n = len.min(FFT as u64) as usize;
    if n < 64 {
        return Ok(vec![]);
    }
    // a short part is padded, so that its peaks are still found between the lines
    let size = (n * 2).next_power_of_two().min(FFT);
    // Blackman-Harris: a loud tone hides nothing 90 dB below it a few lines away
    let win: Vec<f64> = (0..n)
        .map(|i| {
            let x = TAU * (i as f64 + 0.5) / n as f64;
            0.35875 - 0.48829 * x.cos() + 0.14128 * (2.0 * x).cos() - 0.01168 * (3.0 * x).cos()
        })
        .collect();
    let win_power: f64 = win.iter().map(|v| v * v).sum();
    let twiddles: Vec<(f64, f64)> = (0..size / 2).map(|k| (TAU * k as f64 / size as f64).sin_cos()).map(|(s, c)| (c, -s)).collect();

    // four windows over every moment add up to the same everywhere; one of them begins
    // where the part does, so there is always one inside
    let hop = (n as u64 / 4).max(len.div_ceil(MAX_FFTS));
    let before = (n as u64 - 1) / hop;
    let (mut inside, mut across, mut count) = (vec![0.0f64; size / 2], vec![0.0f64; size / 2], 0u64);
    let mut start = from as i64 - (before * hop) as i64;
    while start < to as i64 {
        let (a, b) = (start.max(from as i64) as u64, (start + n as i64).min(to as i64) as u64);
        let frames = w.read(a, (b - a) as usize)?;
        let mean = [0, 1].map(|c| frames.iter().map(|f| f[c] as f64).sum::<f64>() / frames.len() as f64);
        let win = &win[(a as i64 - start) as usize..];
        // left as the real part and right as the imaginary: one transform for both
        let mut z: Vec<(f64, f64)> = frames.iter().zip(win).map(|(f, k)| ((f[0] as f64 - mean[0]) * k, (f[1] as f64 - mean[1]) * k)).collect();
        z.resize(size, (0.0, 0.0));
        fft(&mut z, &twiddles);
        let whole = b - a == n as u64;
        count += u64::from(whole);
        let square = |v: (f64, f64)| v.0 * v.0 + v.1 * v.1;
        for k in 1..size / 2 {
            // |L|² + |R|²: the mean of the two, and as much again for the negative half
            let v = (square(z[k]) + square(z[size - k])) / 2.0;
            across[k] += v;
            if whole {
                inside[k] += v;
            }
        }
        start += hop as i64;
    }
    // as a line's part of the mean square
    let scale = 1.0 / (size as f64 * win_power);
    inside.iter_mut().for_each(|v| *v *= scale / count as f64);
    across.iter_mut().for_each(|v| *v *= scale * hop as f64 / len as f64);

    // how far a tone spreads to each side of its peak
    let lobe = (4 * size).div_ceil(n) + 1;
    let line = w.rate as f64 / size as f64;
    let near = |a: &Tone, b: &Tone| (a.hz - b.hz).abs() <= (lobe as f64 * line).max(a.hz * 0.03);
    let clean = peaks(&inside, lobe, line);
    let mut found = peaks(&across, lobe, line);
    for t in &mut found {
        if let Some(c) = clean.iter().find(|c| near(t, c)) {
            t.hz = c.hz;
        }
    }
    for c in clean {
        if !found.iter().any(|t| near(t, &c)) {
            found.push(c);
        }
    }
    found.sort_by(|a, b| b.power.total_cmp(&a.power));
    let floor = found.first().map_or(0.0, |t| t.power * 1e-6).max(1e-10);
    found.retain(|t| t.power >= floor);
    found.truncate(TONES);
    Ok(found)
}

/// The peaks of a spectrum, the strongest first, with the power each has in all.
fn peaks(spectrum: &[f64], lobe: usize, line: f64) -> Vec<Tone> {
    // (nobody hears what is below 20 Hz, and a slow change of the level is there)
    let first = lobe.max((20.0 / line) as usize);
    let mut tops: Vec<usize> = (first..spectrum.len() - 1).filter(|&k| spectrum[k] > spectrum[k - 1] && spectrum[k] >= spectrum[k + 1]).collect();
    tops.sort_by(|a, b| spectrum[*b].total_cmp(&spectrum[*a]));
    let (mut found, mut taken): (Vec<Tone>, Vec<usize>) = (vec![], vec![]);
    for k in tops {
        if spectrum[k] < 1e-12 || found.len() == 2 * TONES {
            break;
        }
        // the skirt of a stronger one, also of one that wavers: within half a semitone
        if taken.iter().any(|&t| k.abs_diff(t) <= lobe.max(t * 3 / 100)) {
            continue;
        }
        // clicks, noise and the far skirts are as strong all around: a tone stands out
        let wide = (8 * lobe).max(k * 6 / 100);
        let mut around: Vec<f64> = spectrum[k.saturating_sub(wide).max(1)..(k + wide + 1).min(spectrum.len())].to_vec();
        let mid = around.len() / 2;
        if spectrum[k] < 20.0 * *around.select_nth_unstable_by(mid, f64::total_cmp).1 {
            continue;
        }
        let power: f64 = spectrum[k - lobe..(k + lobe + 1).min(spectrum.len())].iter().sum();
        // the top of the parabola through the three lines, in dB
        let [a, b, c] = [spectrum[k - 1], spectrum[k], spectrum[k + 1]].map(|v| v.max(1e-30).ln());
        let bend = a - 2.0 * b + c;
        let off = if bend < 0.0 { (a - c) / (2.0 * bend) } else { 0.0 };
        found.push(Tone { hz: (k as f64 + off) * line, power });
        taken.push(k);
    }
    found
}

/// " = 3 x 2000.0 Hz" for what may be a harmonic of a stronger tone.
fn harmonic(t: &Tone, stronger: &[Tone]) -> String {
    let of = stronger.iter().find(|s| {
        let times = (t.hz / s.hz).round();
        (2.0..=20.0).contains(&times) && (t.hz / s.hz / times - 1.0).abs() < 0.002
    });
    of.map_or(String::new(), |s| format!("  = {:.0} x {:.1} Hz", t.hz / s.hz, s.hz))
}

/// The transform in place; the length is a power of two, `twiddles` e^(-2πik/length).
fn fft(z: &mut [(f64, f64)], twiddles: &[(f64, f64)]) {
    let n = z.len();
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if i < j {
            z.swap(i, j);
        }
    }
    let mut half = 1;
    while half < n {
        let stride = n / 2 / half;
        for block in z.chunks_exact_mut(half * 2) {
            let (lo, hi) = block.split_at_mut(half);
            for (k, (a, b)) in lo.iter_mut().zip(hi).enumerate() {
                let t = twiddles[k * stride];
                let v = (b.0 * t.0 - b.1 * t.1, b.0 * t.1 + b.1 * t.0);
                *b = (a.0 - v.0, a.1 - v.1);
                *a = (a.0 + v.0, a.1 + v.1);
            }
        }
        half *= 2;
    }
}

/// The nearest note of the scale with A4 = 440 Hz, and how far off it is: "A4 +3 cents".
fn note(hz: f64) -> String {
    let semitones = 69.0 + 12.0 * (hz / 440.0).log2();
    let near = semitones.round();
    let names = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let i = near as i64;
    format!("{}{} {:+.0} cents", names[i.rem_euclid(12) as usize], i.div_euclid(12) - 1, (semitones - near) * 100.0)
}

/// When a recording began, and how long it is.
pub fn progress(r: &Recording) -> String {
    let mut s = format!("recording to {}: {:.3} s, since t = {:.3} s", r.path.display(), r.seconds(), r.since as f64 / SEC as f64);
    if let Some(e) = &r.failed {
        s += &format!("; nothing more goes in: {}", e);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stereo WAV file of what `f` gives for each time.
    fn wav(tag: &str, seconds: f64, f: impl Fn(f64) -> [f64; 2]) -> PathBuf {
        let dir = std::env::temp_dir().join("emu-mcp-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{}.wav", tag));
        let file = BufWriter::new(File::create(&path).unwrap());
        let mut r = Recording { path: path.clone(), file, frames: 0, since: 0, failed: None };
        r.sync().unwrap();
        let n = (seconds * RATE as f64) as usize;
        let v: Vec<f32> = (0..n).flat_map(|i| f(i as f64 / RATE as f64)).map(|v| v as f32).collect();
        // in uneven pieces, with a look at the file in between
        for part in v.chunks(9998) {
            r.push(part);
            r.sync().unwrap();
        }
        path
    }

    fn sine(t: f64, hz: f64) -> f64 {
        (TAU * hz * t).sin()
    }

    fn found(path: &Path, from: f64, to: f64) -> Vec<Tone> {
        let mut w = Wav::open(path).unwrap();
        tones(&mut w, (from * RATE as f64) as u64, (to * RATE as f64) as u64).unwrap()
    }

    #[test]
    fn the_file_is_what_was_played() {
        let path = wav("samples", 0.5, |t| [sine(t, 100.0) * 0.5, -0.25]);
        let b = std::fs::read(&path).unwrap();
        assert_eq!(b.len(), 44 + 24000 * 4);
        assert_eq!(&b[4..8], &(b.len() as u32 - 8).to_le_bytes());
        assert_eq!(&b[40..44], &(24000u32 * 4).to_le_bytes());
        let mut w = Wav::open(&path).unwrap();
        assert_eq!((w.rate, w.channels, w.frames), (RATE, 2, 24000));
        let f = w.read(120, 1).unwrap()[0];
        assert!((f[0] - 0.5).abs() < 1e-4 && (f[1] + 0.25).abs() < 1e-4, "{:?}", f);
    }

    /// Frequency and level of tones far apart in level, on one side or out of phase.
    #[test]
    fn tones_are_found_with_their_levels() {
        let path = wav("tones", 3.0, |t| {
            let faint = sine(t, 466.16) * 0.001;
            [sine(t, 440.0) * 0.5 + faint, -sine(t, 440.0) * 0.5 + sine(t, 3000.5) * 0.1 - faint]
        });
        let t = found(&path, 0.0, 3.0);
        assert_eq!(t.len(), 3, "{:?}", t.iter().map(|t| t.hz).collect::<Vec<_>>());
        for (t, hz, level) in [(&t[0], 440.0, -9.03), (&t[1], 3000.5, -26.02), (&t[2], 466.16, -63.01)] {
            assert!((t.hz - hz).abs() < 0.1, "{} for {}", t.hz, hz);
            let d = 10.0 * t.power.log10();
            assert!((d - level).abs() < 0.3, "{} Hz: {} for {}", hz, d, level);
        }
        // a short part is enough for a rough answer
        let t = found(&path, 1.0, 1.05);
        assert!((t[0].hz - 440.0).abs() < 1.0, "{}", t[0].hz);
    }

    /// What this is for: a note that is held after the music, too faint to see under it.
    #[test]
    fn a_held_note_shows_in_the_levels_and_by_name() {
        let path = wav("held", 6.0, |t| {
            let v = if t < 2.0 { sine(t, 1000.0) * 0.5 } else { 0.0 } + sine(t, 220.0) * 0.003;
            [v + 0.1, v + 0.1]
        });
        let r = report(&path, &Part { interval_ms: Some(1000), ..Part::default() }).unwrap();
        assert!(r.contains("6.000 s, 48000 Hz, 16-bit stereo"), "{}", r);
        assert!(r.contains("  -9.0   -9.0  -53.5  -53.5  -53.5  -53.5\n"), "{}", r);
        assert!(r.contains("offset (no sound, not in the RMS): left 0.100"), "{}", r);
        let r = report(&path, &Part { from: Some(2.5), ..Part::default() }).unwrap();
        assert!(r.contains("the part from 2.500 to 6.000 s"), "{}", r);
        let tones: Vec<&str> = r.lines().skip_while(|l| !l.starts_with("strongest")).skip(1).collect();
        assert_eq!(tones, ["    220.0 Hz  -53.5 dBFS  A3 +0 cents"], "{}", r);
    }

    /// A beep counts the same wherever it is in the part, also at its very edge, and a
    /// click is no tone.
    #[test]
    fn a_short_beep_is_found_at_the_edge() {
        for (tag, at) in [("first", 0.0), ("middle", 1.7), ("last", 3.95)] {
            let path = wav(tag, 4.0, |t| if t >= at && t < at + 0.05 { [sine(t, 2000.0) * 0.5; 2] } else { [0.0; 2] });
            let t = found(&path, 0.0, 4.0);
            let level = 10.0 * t[0].power.log10();
            // -9.0 for 1/80 of the time is -28.1, of which some is in its skirts
            assert!((t[0].hz - 2000.0).abs() < 3.0 && (-33.0..-27.0).contains(&level), "{}: {} Hz {}", tag, t[0].hz, level);
            assert_eq!(t.len(), 1, "{}: {:?}", tag, t.iter().map(|t| t.hz).collect::<Vec<_>>());
        }
        let path = wav("click", 2.0, |t| if t < 1.003 { [0.0; 2] } else { [0.3; 2] });
        let r = report(&path, &Part::default()).unwrap();
        assert!(r.ends_with("no frequency stands out\n"), "{}", r);
    }

    #[test]
    fn a_part_must_be_in_the_recording() {
        let path = wav("part", 1.0, |_| [0.0; 2]);
        let of = |from, to, interval_ms| report(&path, &Part { from, to, interval_ms });
        assert!(of(None, None, None).unwrap().ends_with("silent all the way\n"));
        assert!(of(Some(0.5), Some(99.0), None).unwrap().contains("from 0.500 to 1.000 s"));
        assert!(of(Some(1.0), None, None).unwrap_err().contains("ends at 1.000 s"));
        assert!(of(Some(0.5), Some(0.2), None).unwrap_err().starts_with("to:"));
        assert!(of(None, None, Some(0)).is_err());
        assert!(Wav::open(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml").as_path()).is_err());
    }

    #[test]
    fn notes_have_their_names() {
        assert_eq!(note(440.0), "A4 +0 cents");
        assert_eq!(note(261.63), "C4 +0 cents");
        assert_eq!(note(1000.0), "B5 +21 cents");
        assert_eq!(note(27.5), "A0 +0 cents");
    }
}
