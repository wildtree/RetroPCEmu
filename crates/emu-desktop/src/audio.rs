//! Host audio output. With the `audio` feature (default) this uses cpal (WASAPI on
//! Windows, ALSA/PulseAudio/PipeWire via ALSA on Linux, CoreAudio on macOS); without it
//! the emulator runs silently, which keeps the Linux build free of ALSA headers.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

pub type AudioBuf = Arc<Mutex<VecDeque<f32>>>;

pub struct Output {
    #[cfg(feature = "audio")]
    _stream: cpal::Stream,
    pub rate: f64,
}

#[cfg(feature = "audio")]
pub fn start(buf: AudioBuf) -> Option<Output> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let dev = host.default_output_device()?;
    let cfg = dev.default_output_config().ok()?;
    let rate = cfg.sample_rate().0 as f64;
    let ch = cfg.channels() as usize;
    let err = |e| eprintln!("audio error: {}", e);
    fn fill<T: Copy>(b: &Arc<Mutex<VecDeque<f32>>>, data: &mut [T], ch: usize, conv: impl Fn(f32) -> T) {
        let mut b = b.lock().unwrap();
        for f in data.chunks_mut(ch) {
            let l = b.pop_front().unwrap_or(0.0);
            let r = b.pop_front().unwrap_or(l);
            f[0] = conv(l);
            if ch > 1 {
                f[1] = conv(r);
            }
            for x in f.iter_mut().skip(2) {
                *x = conv(0.0);
            }
        }
    }
    let stream = match cfg.sample_format() {
        cpal::SampleFormat::F32 => dev
            .build_output_stream(&cfg.config(), move |d: &mut [f32], _| fill(&buf, d, ch, |v| v), err, None)
            .ok()?,
        cpal::SampleFormat::I16 => dev
            .build_output_stream(&cfg.config(), move |d: &mut [i16], _| fill(&buf, d, ch, |v| (v * 32767.0) as i16), err, None)
            .ok()?,
        cpal::SampleFormat::U16 => dev
            .build_output_stream(&cfg.config(), move |d: &mut [u16], _| fill(&buf, d, ch, |v| ((v + 1.0) * 32767.5) as u16), err, None)
            .ok()?,
        _ => return None,
    };
    stream.play().ok()?;
    Some(Output { _stream: stream, rate })
}

#[cfg(not(feature = "audio"))]
pub fn start(_buf: AudioBuf) -> Option<Output> {
    None
}
