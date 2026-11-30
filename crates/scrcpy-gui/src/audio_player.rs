use std::collections::VecDeque;
use std::fs::File;
use std::io::BufWriter;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, StreamConfig};
use scrcpy_media::aac::AacDecoder;
use scrcpy_media::recorder::MkvRecorder;
use scrcpy_media::{AudioDecoder, DemuxedItem, StreamDemuxer};
use scrcpy_protocol::CodecId;
use tracing::{info, warn};

/// Target sample rate used by `scrcpy-server` for `audio_codec=raw`.
const SCRCPY_AUDIO_SAMPLE_RATE: u32 = 48_000;
const SCRCPY_AUDIO_CHANNELS: usize = 2;

/// Pre-buffer ~25ms before starting playback to absorb 21.3ms packet jitter.
const PREBUFFER_SAMPLES: usize = (SCRCPY_AUDIO_SAMPLE_RATE as usize * SCRCPY_AUDIO_CHANNELS * 25) / 1000;
/// Trim back to ~35ms if network bursts push the queue past ~75ms.
const TARGET_BUFFER_SAMPLES: usize = (SCRCPY_AUDIO_SAMPLE_RATE as usize * SCRCPY_AUDIO_CHANNELS * 35) / 1000;
const MAX_BUFFER_SAMPLES: usize = (SCRCPY_AUDIO_SAMPLE_RATE as usize * SCRCPY_AUDIO_CHANNELS * 75) / 1000;

struct RingState {
    samples: VecDeque<i16>,
    primed: bool,
}

pub struct AudioPlayer {
    stop: Arc<AtomicBool>,
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl AudioPlayer {
    pub fn start(
        audio_stream: TcpStream,
        recorder: Option<Arc<Mutex<MkvRecorder<BufWriter<File>>>>>,
    ) -> Option<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_audio = Arc::clone(&stop);

        let state = Arc::new(Mutex::new(RingState {
            samples: VecDeque::with_capacity(MAX_BUFFER_SAMPLES),
            primed: false,
        }));
        let prod_state = Arc::clone(&state);
        let stop_reader = Arc::clone(&stop);

        // Spawn reader thread for `scrcpy-server` raw PCM_S16LE audio stream.
        thread::spawn(move || {
            let mut demuxer = match StreamDemuxer::connect(audio_stream) {
                Ok(d) => d,
                Err(e) => {
                    warn!(error = %e, "audio stream connect failed");
                    return;
                }
            };
            info!(codec = ?demuxer.codec_id(), "audio stream connected");

            let mut aac_decoder = if demuxer.codec_id() == CodecId::Aac {
                Some(AacDecoder::new())
            } else {
                None
            };
            let mut scratch = Vec::with_capacity(2048);
            let mut pcm_bytes = Vec::with_capacity(4096);

            while !stop_reader.load(Ordering::Relaxed) {
                match demuxer.next_item() {
                    Ok(DemuxedItem::Media { header, payload }) => {
                        scratch.clear();
                        if let Some(dec) = &mut aac_decoder {
                            match dec.decode(&header, &payload) {
                                Ok(chunks) => {
                                    for ch in chunks {
                                        scratch.extend_from_slice(&ch.pcm_i16);
                                    }
                                }
                                Err(e) => {
                                    warn!(error = %e, "AAC decode error");
                                    continue;
                                }
                            }
                            if scratch.is_empty() {
                                continue;
                            }
                            if let Some(rec) = &recorder {
                                pcm_bytes.clear();
                                for &s in &scratch {
                                    pcm_bytes.extend_from_slice(&s.to_le_bytes());
                                }
                                if let Ok(mut r) = rec.lock() {
                                    let _ = r.write_audio(&header, &pcm_bytes);
                                }
                            }
                        } else {
                            if header.is_config || payload.is_empty() {
                                continue;
                            }
                            if let Some(rec) = &recorder {
                                if let Ok(mut r) = rec.lock() {
                                    let _ = r.write_audio(&header, &payload);
                                }
                            }
                            scratch.extend(
                                payload
                                    .chunks_exact(2)
                                    .map(|c| i16::from_le_bytes([c[0], c[1]])),
                            );
                        }

                        if let Ok(mut st) = prod_state.lock() {
                            st.samples.extend(&scratch);
                            if !st.primed && st.samples.len() >= PREBUFFER_SAMPLES {
                                st.primed = true;
                            }
                            if st.samples.len() > MAX_BUFFER_SAMPLES {
                                while st.samples.len() > TARGET_BUFFER_SAMPLES {
                                    st.samples.pop_front();
                                }
                            }
                        }
                    }
                    Ok(DemuxedItem::Session(_)) => {}
                    Err(_) => break,
                }
            }
        });

        // Spawn audio output on a dedicated thread to avoid COM STA conflicts with `winit`.
        thread::spawn(move || {
            let host = cpal::default_host();
            let Some(device) = host.default_output_device() else {
                warn!("no default audio output device found");
                return;
            };

            let supported = match device.default_output_config() {
                Ok(c) => c,
                Err(e) => {
                    warn!(error = %e, "failed to query default audio output config");
                    return;
                }
            };

            let sample_format = supported.sample_format();
            let out_channels = supported.channels() as usize;
            let out_rate = supported.sample_rate().0;
            let buffer_size = match supported.buffer_size() {
                cpal::SupportedBufferSize::Range { min, max } if *min <= 480 && 480 <= *max => {
                    BufferSize::Fixed(480)
                }
                _ => BufferSize::Default,
            };
            let mut config: StreamConfig = supported.into();
            config.buffer_size = buffer_size;

            info!(
                out_rate,
                out_channels,
                ?sample_format,
                "starting pure-Rust cpal audio output"
            );

            let cons_state = Arc::clone(&state);
            let err_fn = |err| warn!(error = %err, "cpal audio stream error");

            let stream = match sample_format {
                SampleFormat::F32 => device.build_output_stream(
                    &config,
                    move |data: &mut [f32], _| {
                        fill_output(data, out_channels, &cons_state, |s| s as f32 / 32768.0);
                    },
                    err_fn,
                    None,
                ),
                SampleFormat::I16 => device.build_output_stream(
                    &config,
                    move |data: &mut [i16], _| {
                        fill_output(data, out_channels, &cons_state, |s| s);
                    },
                    err_fn,
                    None,
                ),
                SampleFormat::U16 => device.build_output_stream(
                    &config,
                    move |data: &mut [u16], _| {
                        fill_output(data, out_channels, &cons_state, |s| {
                            (s as i32 + 32768) as u16
                        });
                    },
                    err_fn,
                    None,
                ),
                other => {
                    warn!(?other, "unsupported cpal sample format");
                    return;
                }
            };

            let stream = match stream {
                Ok(s) => s,
                Err(e) => {
                    warn!(error = %e, "failed to build cpal output stream");
                    return;
                }
            };

            if let Err(e) = stream.play() {
                warn!(error = %e, "failed to start cpal audio playback");
                return;
            }

            while !stop_audio.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(50));
            }
        });

        Some(Self { stop })
    }
}

fn fill_output<T: Copy + Default>(
    data: &mut [T],
    out_channels: usize,
    state: &Arc<Mutex<RingState>>,
    convert: impl Fn(i16) -> T,
) {
    let Ok(mut st) = state.lock() else {
        data.fill(T::default());
        return;
    };

    if !st.primed {
        data.fill(T::default());
        return;
    }

    let needed = data.len() / out_channels.max(1) * 2;
    if st.samples.len() < needed && st.samples.is_empty() {
        st.primed = false;
        data.fill(T::default());
        return;
    }

    for frame in data.chunks_mut(out_channels.max(1)) {
        let l = st.samples.pop_front().unwrap_or(0);
        let r = st.samples.pop_front().unwrap_or(l);
        if out_channels == 1 {
            let mono = ((l as i32 + r as i32) / 2) as i16;
            frame[0] = convert(mono);
        } else {
            frame[0] = convert(l);
            frame[1] = convert(r);
            for ch in frame.iter_mut().skip(2) {
                *ch = T::default();
            }
        }
    }
}
