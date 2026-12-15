//! Microphone and system-sound recording to WAV files on the recording clock.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::JoinHandle;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::ClockHandle;

/// Turns audio buffers stamped with clock times into a gap-free stream that stays on the clock.
///
/// System sound (loopback) delivers nothing while no app plays audio; without padding
/// those silent stretches would vanish from the file and everything after them would
/// play early. Whenever the written audio falls behind the clock by more than
/// [`AudioTimeline::TOLERANCE_MS`], silence is inserted to catch up.
pub struct AudioTimeline {
    rate: u32,
    channels: u16,
    start_ms: Option<f64>,
    written_frames: u64,
}

impl AudioTimeline {
    /// Lateness that is treated as scheduling jitter rather than a gap.
    pub const TOLERANCE_MS: f64 = 60.0;

    pub fn new(rate: u32, channels: u16) -> AudioTimeline {
        AudioTimeline {
            rate,
            channels: channels.max(1),
            start_ms: None,
            written_frames: 0,
        }
    }

    /// Clock time of the first sample.
    pub fn start_ms(&self) -> Option<f64> {
        self.start_ms
    }

    /// Clock time just after the last written sample.
    pub fn written_ms(&self) -> f64 {
        self.start_ms.unwrap_or(0.0) + self.written_frames as f64 * 1000.0 / self.rate as f64
    }

    /// `samples` (interleaved) arrived at clock time `now_ms`, which is when the buffer ended.
    /// Returns what to append to the file: any catch-up silence, then the samples.
    pub fn push(&mut self, now_ms: f64, samples: &[f32]) -> Vec<f32> {
        let frames = samples.len() / self.channels as usize;
        let buffer_ms = frames as f64 * 1000.0 / self.rate as f64;
        let began = (now_ms - buffer_ms).max(0.0);
        let start = *self.start_ms.get_or_insert(began);
        let mut out = Vec::with_capacity(samples.len());
        let behind_ms = began - (start + self.written_frames as f64 * 1000.0 / self.rate as f64);
        if behind_ms > Self::TOLERANCE_MS {
            let pad = (behind_ms * self.rate as f64 / 1000.0).round() as usize;
            out.resize(pad * self.channels as usize, 0.0);
            self.written_frames += pad as u64;
        }
        out.extend_from_slice(samples);
        self.written_frames += frames as u64;
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioSource {
    Microphone,
    /// Everything the speakers play (WASAPI loopback).
    System,
}

#[derive(Clone, Debug)]
pub struct AudioDevice {
    pub name: String,
}

/// Microphones, default first.
pub fn microphones() -> Vec<AudioDevice> {
    let host = cpal::default_host();
    let default = host.default_input_device().and_then(|d| device_name(&d));
    let mut out: Vec<AudioDevice> = host
        .input_devices()
        .map(|it| {
            it.filter_map(|d| device_name(&d))
                .map(|name| AudioDevice { name })
                .collect()
        })
        .unwrap_or_default();
    if let Some(def) = default {
        if let Some(i) = out.iter().position(|d| d.name == def) {
            let d = out.remove(i);
            out.insert(0, d);
        }
    }
    out
}

fn device_name(d: &cpal::Device) -> Option<String> {
    d.description().ok().map(|desc| desc.name().to_string())
}

/// A finished audio track.
#[derive(Clone, Debug)]
pub struct AudioTrack {
    pub path: PathBuf,
    pub start_ms: f64,
    pub rate: u32,
    pub channels: u16,
    pub duration_ms: f64,
}

enum Msg {
    Data(f64, Vec<f32>),
    Stop,
}

/// Records one audio source to a WAV file until [`AudioRecorder::stop`].
pub struct AudioRecorder {
    tx: mpsc::Sender<Msg>,
    stream_stop: mpsc::Sender<()>,
    stream_thread: Option<JoinHandle<()>>,
    writer_thread: Option<JoinHandle<Result<AudioTrack, String>>>,
}

impl AudioRecorder {
    /// `device`: microphone name from [`microphones`]; `None` uses the default device.
    pub fn start(
        source: AudioSource,
        device: Option<&str>,
        clock: ClockHandle,
        path: &Path,
    ) -> Result<AudioRecorder, String> {
        let host = cpal::default_host();
        let dev = match source {
            AudioSource::System => host.default_output_device(),
            AudioSource::Microphone => match device {
                Some(name) => host
                    .input_devices()
                    .ok()
                    .and_then(|mut it| it.find(|d| device_name(d).as_deref() == Some(name))),
                None => host.default_input_device(),
            },
        }
        .ok_or("no audio device found")?;
        let supported = match source {
            AudioSource::System => dev.default_output_config(),
            AudioSource::Microphone => dev.default_input_config(),
        }
        .map_err(|e| e.to_string())?;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.config();
        let (rate, channels) = (config.sample_rate, config.channels);

        let spec = hound::WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut wav = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::channel::<Msg>();
        let file = path.to_path_buf();
        let writer_thread = std::thread::spawn(move || {
            let mut tl = AudioTimeline::new(rate, channels);
            while let Ok(Msg::Data(now, samples)) = rx.recv() {
                for s in tl.push(now, &samples) {
                    wav.write_sample(s).map_err(|e| e.to_string())?;
                }
            }
            wav.finalize().map_err(|e| e.to_string())?;
            Ok(AudioTrack {
                path: file,
                start_ms: tl.start_ms().unwrap_or(0.0),
                rate,
                channels,
                duration_ms: tl.written_ms() - tl.start_ms().unwrap_or(0.0),
            })
        });

        // cpal streams must stay on the thread that built them.
        let (stream_stop, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let data_tx = tx.clone();
        let stream_thread = std::thread::spawn(move || {
            let send = move |samples: Vec<f32>| {
                if !clock.is_paused() {
                    let _ = data_tx.send(Msg::Data(clock.now_ms(), samples));
                }
            };
            let err = |e: cpal::Error| eprintln!("audio stream error: {e}");
            let built = match format {
                cpal::SampleFormat::F32 => {
                    dev.build_input_stream::<f32, _, _>(config, move |d, _| send(d.to_vec()), err, None)
                }
                cpal::SampleFormat::I16 => dev.build_input_stream::<i16, _, _>(
                    config,
                    move |d, _| send(d.iter().map(|s| *s as f32 / 32_768.0).collect()),
                    err,
                    None,
                ),
                cpal::SampleFormat::I32 => dev.build_input_stream::<i32, _, _>(
                    config,
                    move |d, _| send(d.iter().map(|s| *s as f32 / 2_147_483_648.0).collect()),
                    err,
                    None,
                ),
                other => {
                    let _ = ready_tx.send(Err(format!("unsupported sample format {other:?}")));
                    return;
                }
            };
            let stream = match built
                .map_err(|e| e.to_string())
                .and_then(|s| s.play().map(|_| s).map_err(|e| e.to_string()))
            {
                Ok(s) => s,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            let _ = ready_tx.send(Ok(()));
            let _ = stop_rx.recv();
            drop(stream);
        });
        match ready_rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                let _ = tx.send(Msg::Stop);
                return Err(e);
            }
            Err(_) => return Err("audio thread stopped".into()),
        }
        Ok(AudioRecorder {
            tx,
            stream_stop,
            stream_thread: Some(stream_thread),
            writer_thread: Some(writer_thread),
        })
    }

    pub fn stop(mut self) -> Result<AudioTrack, String> {
        let _ = self.stream_stop.send(());
        if let Some(t) = self.stream_thread.take() {
            let _ = t.join();
        }
        let _ = self.tx.send(Msg::Stop);
        self.writer_thread
            .take()
            .ok_or("already stopped")?
            .join()
            .map_err(|_| "audio writer crashed".to_string())?
    }
}
