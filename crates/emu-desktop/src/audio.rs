//! Host audio output. With the `audio` feature (default) this uses cpal (WASAPI on
//! Windows, ALSA/PulseAudio/PipeWire via ALSA on Linux, CoreAudio on macOS); without it
//! the emulator runs silently, which keeps the Linux build free of ALSA headers.
//!
//! The stream is supervised: if the device reports an error (ALSA underrun, device
//! unplugged or switched, sleep/resume) or stops asking for samples, `healthy()` turns
//! false and the GUI opens a new stream.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub type AudioBuf = Arc<Mutex<VecDeque<f32>>>;

#[cfg_attr(not(feature = "audio"), allow(dead_code))]
pub struct Output {
    #[cfg(feature = "audio")]
    _stream: cpal::Stream,
    pub rate: f64,
    /// cleared by the stream's error callback
    ok: Arc<AtomicBool>,
    /// milliseconds since `born` at the last data callback
    last_cb: Arc<AtomicU64>,
    born: Instant,
}

#[cfg_attr(not(feature = "audio"), allow(dead_code))]
impl Output {
    /// False when the stream failed or has not asked for data for a while.
    pub fn healthy(&self) -> bool {
        let now = self.born.elapsed().as_millis() as u64;
        let last = self.last_cb.load(Ordering::Relaxed);
        // give a new stream time to start; then expect callbacks at least every second
        self.ok.load(Ordering::Relaxed) && (now < 2000 || now.saturating_sub(last) < 1000)
    }
}

#[cfg(feature = "audio")]
pub fn start(buf: AudioBuf) -> Option<Output> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let dev = host.default_output_device()?;
    let cfg = dev.default_output_config().ok()?;
    let rate = cfg.sample_rate().0 as f64;
    let ch = cfg.channels() as usize;
    let ok = Arc::new(AtomicBool::new(true));
    let last_cb = Arc::new(AtomicU64::new(0));
    let born = Instant::now();
    let ok_e = ok.clone();
    let err = move |e: cpal::StreamError| {
        eprintln!("audio error: {}", e);
        ok_e.store(false, Ordering::Relaxed);
    };
    fn fill<T: Copy>(b: &Arc<Mutex<VecDeque<f32>>>, data: &mut [T], ch: usize, conv: impl Fn(f32) -> T) {
        let mut b = b.lock().unwrap_or_else(|p| p.into_inner());
        for f in data.chunks_mut(ch) {
            let l = b.pop_front().unwrap_or(0.0).clamp(-1.0, 1.0);
            let r = b.pop_front().unwrap_or(l).clamp(-1.0, 1.0);
            f[0] = conv(l);
            if ch > 1 {
                f[1] = conv(r);
            }
            for x in f.iter_mut().skip(2) {
                *x = conv(0.0);
            }
        }
    }
    let stamp = {
        let last_cb = last_cb.clone();
        move || last_cb.store(born.elapsed().as_millis() as u64, Ordering::Relaxed)
    };
    let stream = match cfg.sample_format() {
        cpal::SampleFormat::F32 => {
            let s = stamp.clone();
            dev.build_output_stream(
                &cfg.config(),
                move |d: &mut [f32], _| {
                    s();
                    fill(&buf, d, ch, |v| v)
                },
                err,
                None,
            )
            .ok()?
        }
        cpal::SampleFormat::I16 => {
            let s = stamp.clone();
            dev.build_output_stream(
                &cfg.config(),
                move |d: &mut [i16], _| {
                    s();
                    fill(&buf, d, ch, |v| (v * 32767.0) as i16)
                },
                err,
                None,
            )
            .ok()?
        }
        cpal::SampleFormat::U16 => {
            let s = stamp.clone();
            dev.build_output_stream(
                &cfg.config(),
                move |d: &mut [u16], _| {
                    s();
                    fill(&buf, d, ch, |v| ((v + 1.0) * 32767.5) as u16)
                },
                err,
                None,
            )
            .ok()?
        }
        cpal::SampleFormat::I32 => {
            let s = stamp.clone();
            dev.build_output_stream(
                &cfg.config(),
                move |d: &mut [i32], _| {
                    s();
                    fill(&buf, d, ch, |v| (v as f64 * 2147483647.0) as i32)
                },
                err,
                None,
            )
            .ok()?
        }
        _ => return None,
    };
    stream.play().ok()?;
    Some(Output { _stream: stream, rate, ok, last_cb, born })
}

#[cfg(not(feature = "audio"))]
pub fn start(_buf: AudioBuf) -> Option<Output> {
    None
}
