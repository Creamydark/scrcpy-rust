use std::net::TcpListener;
use std::path::PathBuf;
use std::time::Duration;

use clap::{Parser, ValueEnum};
use scrcpy_adb::{accept_reverse_streams, AdbClient, ServerParams};
use scrcpy_media::{DemuxedItem, StreamDemuxer};
use scrcpy_protocol::CodecId;
use tracing::{error, info, warn};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum VideoCodecArg {
    H264,
    H265,
    Av1,
}

impl From<VideoCodecArg> for CodecId {
    fn from(val: VideoCodecArg) -> Self {
        match val {
            VideoCodecArg::H264 => CodecId::H264,
            VideoCodecArg::H265 => CodecId::H265,
            VideoCodecArg::Av1 => CodecId::Av1,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum AudioCodecArg {
    Opus,
    Aac,
    Flac,
    Raw,
}

impl From<AudioCodecArg> for CodecId {
    fn from(val: AudioCodecArg) -> Self {
        match val {
            AudioCodecArg::Opus => CodecId::Opus,
            AudioCodecArg::Aac => CodecId::Aac,
            AudioCodecArg::Flac => CodecId::Flac,
            AudioCodecArg::Raw => CodecId::Raw,
        }
    }
}

/// Headless Rust CLI for Genymobile/scrcpy.
#[derive(Debug, Parser)]
#[command(name = "scrcpy-cli", version, about)]
struct Cli {
    /// Android device serial (`adb -s <serial>`).
    #[arg(short = 's', long)]
    serial: Option<String>,

    /// Path to `scrcpy-server` JAR file.
    #[arg(long, default_value = "scrcpy-server")]
    server_path: PathBuf,

    /// Limit both width and height of the video stream (0 = unlimited).
    #[arg(short = 'm', long, default_value_t = 0)]
    max_size: u16,

    /// Video bitrate in bits/sec.
    #[arg(short = 'b', long, default_value_t = 8_000_000)]
    video_bit_rate: u32,

    /// Audio bitrate in bits/sec.
    #[arg(long, default_value_t = 128_000)]
    audio_bit_rate: u32,

    /// Limit capture frame rate.
    #[arg(long)]
    max_fps: Option<f32>,

    /// Video codec.
    #[arg(long, value_enum, default_value_t = VideoCodecArg::H264)]
    video_codec: VideoCodecArg,

    /// Audio codec.
    #[arg(long, value_enum, default_value_t = AudioCodecArg::Opus)]
    audio_codec: AudioCodecArg,

    /// Disable video forwarding.
    #[arg(long)]
    no_video: bool,

    /// Disable audio forwarding.
    #[arg(long)]
    no_audio: bool,

    /// Disable device control (mirroring only).
    #[arg(long)]
    no_control: bool,

    /// Keep device awake while plugged in.
    #[arg(short = 'w', long)]
    stay_awake: bool,

    /// Turn device screen off on exit.
    #[arg(long)]
    power_off_on_close: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    let params = ServerParams {
        video: !cli.no_video,
        audio: !cli.no_audio,
        control: !cli.no_control,
        video_codec: cli.video_codec.into(),
        audio_codec: cli.audio_codec.into(),
        max_size: cli.max_size,
        video_bit_rate: cli.video_bit_rate,
        audio_bit_rate: cli.audio_bit_rate,
        max_fps: cli.max_fps,
        stay_awake: cli.stay_awake,
        power_off_on_close: cli.power_off_on_close,
        ..Default::default()
    };

    if !params.video && !params.audio {
        error!("cannot disable both video and audio");
        std::process::exit(1);
    }

    let adb = AdbClient::new(cli.serial);
    adb.push_server(&cli.server_path)?;

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let local_port = listener.local_addr()?.port();
    let socket_name = params.socket_name();

    adb.reverse_create(&socket_name, local_port)?;
    let mut server_child = adb.spawn_server(&params)?;

    let streams = accept_reverse_streams(&listener, &params, Duration::from_secs(10))?;
    info!(device = %streams.device_info.device_name, "connected to device");

    if let Some(audio_stream) = streams.audio {
        std::thread::spawn(move || match StreamDemuxer::connect(audio_stream) {
            Ok(mut ad) => {
                info!(codec = ?ad.codec_id(), "audio stream ready");
                let mut acount = 0u64;
                while let Ok(item) = ad.next_item() {
                    if let DemuxedItem::Media { header, payload } = item {
                        acount += 1;
                        let peak = payload
                            .chunks_exact(2)
                            .map(|c| i16::from_le_bytes([c[0], c[1]]).unsigned_abs())
                            .max()
                            .unwrap_or(0);
                        if acount <= 10 || acount % 100 == 0 {
                            info!(
                                packet = acount,
                                pts = header.pts,
                                bytes = header.len,
                                peak,
                                config = header.is_config,
                                "received audio packet"
                            );
                        }
                    }
                }
            }
            Err(e) => warn!(error = %e, "audio stream error"),
        });
    }

    if let Some(video_stream) = streams.video {
        let mut demuxer = StreamDemuxer::connect(video_stream)?;
        info!(codec = ?demuxer.codec_id(), "video stream ready");
        let mut count = 0u64;
        while let Ok(item) = demuxer.next_item() {
            match item {
                DemuxedItem::Session(s) => {
                    info!(w = s.width, h = s.height, resized = s.client_resized, "video session");
                }
                DemuxedItem::Media { header, .. } => {
                    count += 1;
                    if count <= 5 || count % 120 == 0 {
                        info!(
                            frame = count,
                            pts = header.pts,
                            bytes = header.len,
                            key = header.is_key_frame,
                            "received video packet"
                        );
                    }
                }
            }
        }
    }

    if let Err(e) = adb.reverse_remove(&socket_name) {
        warn!(error = %e, "failed to remove adb reverse tunnel");
    }
    let _ = server_child.kill();
    let _ = server_child.wait();
    Ok(())
}
