//! Plays a recording's mixed sound through the speakers while the editor previews it.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use openloom_media::{AudioInput, Soundtrack};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::thread::JoinHandle;
use std::time::Duration;

/// Sound prepared per step.
const CHUNK_MS: usize = 10;
/// Chunks queued ahead of the speakers.
const QUEUE: usize = 6;

/// Sound that is playing. Dropping it stops the sound.
pub struct Playback {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Playback {
    /// Play `inputs` mixed together from `from_ms` on the recording clock, over `music` from
    /// `music_ms` on the finished video's clock.
    pub fn start(
        inputs: Vec<AudioInput>,
        from_ms: f64,
        music: Option<AudioInput>,
        music_ms: f64,
    ) -> Result<Playback, String> {
        let (stop, stopped) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        // cpal streams must stay on the thread that built them.
        let thread = std::thread::spawn(move || match open(&inputs, music) {
            Ok(out) => {
                let _ = ready_tx.send(Ok(()));
                feed(out, (from_ms, music_ms), &stopped);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        });
        ready_rx.recv().map_err(|_| "the sound thread stopped".to_string())??;
        Ok(Playback {
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Output {
    // Playing stops when the stream is dropped.
    _stream: cpal::Stream,
    queue: SyncSender<Vec<f32>>,
    mix: Soundtrack,
    rate: u32,
}

fn open(inputs: &[AudioInput], music: Option<AudioInput>) -> Result<Output, String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no speakers found")?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    if supported.sample_format() != cpal::SampleFormat::F32 {
        return Err("the speakers use an unsupported sound format".into());
    }
    let config: cpal::StreamConfig = supported.config();
    let (rate, channels) = (config.sample_rate, config.channels as usize);
    let mix = Soundtrack::load(inputs, music)
        .map_err(|e| e.to_string())?
        .at_rate(rate);
    let (queue, chunks) = mpsc::sync_channel::<Vec<f32>>(QUEUE);
    let mut current = Vec::new().into_iter();
    let mut next_sample = move || {
        if let Some(s) = current.next() {
            return s;
        }
        // An empty queue plays silence rather than waiting inside the sound driver.
        current = chunks.try_recv().unwrap_or_default().into_iter();
        current.next().unwrap_or(0.0)
    };
    let stream = device
        .build_output_stream::<f32, _, _>(
            config,
            move |out, _| {
                for frame in out.chunks_mut(channels) {
                    let (l, r) = (next_sample(), next_sample());
                    match frame {
                        [mono] => *mono = (l + r) / 2.0,
                        [a, b, rest @ ..] => {
                            (*a, *b) = (l, r);
                            rest.fill(0.0);
                        }
                        [] => {}
                    }
                }
            },
            |e: cpal::Error| eprintln!("sound playback error: {e}"),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(Output {
        _stream: stream,
        queue,
        mix,
        rate,
    })
}

/// Keep the queue full until told to stop.
fn feed(mut out: Output, (from_ms, music_ms): (f64, f64), stopped: &mpsc::Receiver<()>) {
    let frames = out.rate as usize * CHUNK_MS / 1000;
    let mut played = 0u64;
    let mut waiting: Option<Vec<f32>> = None;
    loop {
        let chunk = waiting.take().unwrap_or_else(|| {
            let mut chunk = vec![0.0; frames * 2];
            let at = played as f64 * 1000.0 / out.rate as f64;
            out.mix.render(from_ms + at, music_ms + at, &mut chunk);
            played += frames as u64;
            chunk
        });
        let pause = match out.queue.try_send(chunk) {
            Ok(()) => Duration::ZERO,
            Err(TrySendError::Full(c)) => {
                waiting = Some(c);
                Duration::from_millis(CHUNK_MS as u64 / 2)
            }
            Err(TrySendError::Disconnected(_)) => return,
        };
        if !matches!(stopped.recv_timeout(pause), Err(RecvTimeoutError::Timeout)) {
            return;
        }
    }
}
