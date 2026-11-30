#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod apple_ui;
mod audio_player;
mod yuv_renderer;

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use apple_ui::{
    apply_visuals, compact_button, device_row, elevated_card, install_clean_fonts, ios_switch,
    paint_usb_badge, paint_wifi_badge, primary_action_button, secondary_action_button,
    segmented_control, ApplePalette, ThemeMode,
};
use audio_player::AudioPlayer;
use eframe::egui::{self, Color32, Frame, Margin, RichText, Rounding, Stroke, Vec2};
use scrcpy_adb::{accept_reverse_streams, AdbClient, AdbDevice, ServerHandle, ServerParams};
use scrcpy_media::h264::OpenH264Decoder;
use scrcpy_media::recorder::MkvRecorder;
use scrcpy_media::{DemuxedItem, StreamDemuxer, VideoDecoder};
use scrcpy_protocol::{
    CodecId, ControlMsg, CopyKey, DeviceMsg, Size, MSG_MAX_SIZE, POINTER_ID_MOUSE,
};
use scrcpy_ui::map_window_to_device;
use tracing::{info, warn};
use yuv_renderer::YuvGlRenderer;

const LAUNCHER_SIZE: [f32; 2] = [880.0, 690.0];

fn main() -> eframe::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Screen Mirroring")
            .with_inner_size(LAUNCHER_SIZE)
            .with_min_inner_size([240.0, 240.0])
            .with_resizable(true),
        ..Default::default()
    };

    eframe::run_native(
        "Screen Mirroring",
        options,
        Box::new(|cc| {
            install_clean_fonts(&cc.egui_ctx);
            Ok(Box::new(ScrcpyApp::new()))
        }),
    )
}

enum MirrorEvent {
    Session { width: u32, height: u32 },
    Disconnected(String),
}

enum WirelessTaskResult {
    Connected { msg: String, addr: String },
    Error(String),
}

struct ActiveSession {
    socket_name: String,
    video_size: Size,
    rx: Receiver<MirrorEvent>,
    control_tx: Option<Sender<ControlMsg>>,
    server_child: ServerHandle,
    adb: AdbClient,
    yuv_renderer: Arc<Mutex<YuvGlRenderer>>,
    _audio_player: Option<AudioPlayer>,
    recorder: Option<(PathBuf, Arc<Mutex<MkvRecorder<BufWriter<File>>>>)>,
    pointer_down: bool,
    last_sized_for: Option<Size>,
    last_win_size: Option<Vec2>,
    last_resize_at: Option<Instant>,
}

impl ActiveSession {
    fn stop(mut self) -> Option<PathBuf> {
        if let Err(e) = self.adb.reverse_remove(&self.socket_name) {
            warn!(error = %e, "failed to remove adb reverse tunnel");
        }
        let _ = self.server_child.kill();
        let _ = self.server_child.wait();
        if let Some((path, rec)) = self.recorder {
            if let Ok(mut r) = rec.lock() {
                let _ = r.finish();
            }
            return Some(path);
        }
        None
    }
}

struct ScrcpyApp {
    theme_mode: ThemeMode,
    devices: Vec<AdbDevice>,
    selected_usb: Option<String>,
    selected_wifi: Option<String>,
    wireless_addr: String,
    max_size: u16,
    video_bit_rate: u32,
    stay_awake: bool,
    audio_enabled: bool,
    audio_codec: CodecId,
    audio_dup: bool,
    record_enabled: bool,
    record_dir: PathBuf,
    status_msg: String,
    is_error: bool,
    wireless_busy: bool,
    wireless_rx: Option<Receiver<WirelessTaskResult>>,
    session: Option<ActiveSession>,
}

impl ScrcpyApp {
    fn new() -> Self {
        let mut app = Self {
            theme_mode: ThemeMode::Dark,
            devices: Vec::new(),
            selected_usb: None,
            selected_wifi: None,
            wireless_addr: "192.168.1.100:5555".to_string(),
            max_size: 1920,
            video_bit_rate: 16_000_000,
            stay_awake: true,
            audio_enabled: true,
            audio_codec: CodecId::Raw,
            audio_dup: false,
            record_enabled: false,
            record_dir: default_record_dir(),
            status_msg: "Ready to connect via USB or Wi-Fi".to_string(),
            is_error: false,
            wireless_busy: false,
            wireless_rx: None,
            session: None,
        };
        app.refresh_devices();
        app
    }

    fn refresh_devices(&mut self) {
        match AdbClient::list_devices() {
            Ok(list) => {
                self.selected_usb = list
                    .iter()
                    .find(|d| !d.is_wireless && d.state == "device")
                    .map(|d| d.serial.clone());
                self.selected_wifi = list
                    .iter()
                    .find(|d| d.is_wireless && d.state == "device")
                    .map(|d| d.serial.clone());
                if let Some(w) = &self.selected_wifi {
                    self.wireless_addr = w.clone();
                }
                let active_count = list.iter().filter(|d| d.state == "device").count();
                self.status_msg = if active_count == 0 {
                    "No devices connected — connect via USB or enter a Wi-Fi address".to_string()
                } else if active_count == 1 {
                    "1 device available for mirroring".to_string()
                } else {
                    format!("{active_count} devices available for mirroring")
                };
                self.devices = list;
                self.is_error = false;
            }
            Err(e) => {
                self.status_msg = format!("Unable to query ADB devices: {e}");
                self.is_error = true;
            }
        }
    }

    fn pair_wireless_from_usb(&mut self, usb_serial: &str, ctx: &egui::Context) {
        if self.wireless_busy {
            return;
        }
        self.wireless_busy = true;
        self.is_error = false;
        self.status_msg = "Enabling wireless mode on USB device...".to_string();

        let usb_serial = usb_serial.to_string();
        let (tx, rx) = mpsc::channel();
        self.wireless_rx = Some(rx);
        let repaint_ctx = ctx.clone();

        thread::spawn(move || {
            let adb = AdbClient::new(Some(usb_serial));
            let ip = match adb.get_device_ip() {
                Ok(ip) => ip,
                Err(e) => {
                    let _ = tx.send(WirelessTaskResult::Error(format!(
                        "Could not read Wi-Fi IP from device: {e}"
                    )));
                    repaint_ctx.request_repaint();
                    return;
                }
            };
            if let Err(e) = adb.enable_tcpip(5555) {
                let _ = tx.send(WirelessTaskResult::Error(format!(
                    "Could not enable wireless mode: {e}"
                )));
                repaint_ctx.request_repaint();
                return;
            }
            let addr = format!("{ip}:5555");
            thread::sleep(Duration::from_millis(1500));
            let res = match AdbClient::connect_wireless(&addr) {
                Ok(_) => WirelessTaskResult::Connected {
                    msg: format!("Wireless sync enabled at {addr}"),
                    addr,
                },
                Err(_) => {
                    thread::sleep(Duration::from_millis(1000));
                    match AdbClient::connect_wireless(&addr) {
                        Ok(_) => WirelessTaskResult::Connected {
                            msg: format!("Wireless sync enabled at {addr}"),
                            addr,
                        },
                        Err(e) => {
                            WirelessTaskResult::Error(format!("Wireless connection failed: {e}"))
                        }
                    }
                }
            };
            let _ = tx.send(res);
            repaint_ctx.request_repaint();
        });
    }

    fn connect_wireless_async(&mut self, raw_addr: &str, ctx: &egui::Context) {
        if self.wireless_busy {
            return;
        }
        let normalized = match normalize_wireless_addr(raw_addr) {
            Ok(a) => a,
            Err(msg) => {
                self.status_msg = msg;
                self.is_error = true;
                return;
            }
        };

        self.wireless_addr = normalized.clone();
        self.wireless_busy = true;
        self.is_error = false;
        self.status_msg = format!("Connecting to {normalized}...");

        let (tx, rx) = mpsc::channel();
        self.wireless_rx = Some(rx);
        let repaint_ctx = ctx.clone();

        thread::spawn(move || {
            let res = match AdbClient::connect_wireless(&normalized) {
                Ok(msg) => WirelessTaskResult::Connected {
                    msg,
                    addr: normalized,
                },
                Err(e) => WirelessTaskResult::Error(format!("Connection failed: {e}")),
            };
            let _ = tx.send(res);
            repaint_ctx.request_repaint();
        });
    }

    fn start_mirroring(&mut self, serial: String, ctx: &egui::Context) {
        let params = ServerParams {
            video: true,
            audio: self.audio_enabled,
            control: true,
            video_codec: CodecId::H264,
            audio_codec: self.audio_codec,
            audio_source: if self.audio_dup {
                Some("playback".to_string())
            } else {
                None
            },
            audio_dup: self.audio_dup,
            max_size: self.max_size,
            video_bit_rate: self.video_bit_rate,
            stay_awake: self.stay_awake,
            ..Default::default()
        };

        let adb = AdbClient::new(Some(serial.clone()));
        let server_path = PathBuf::from("scrcpy-server");
        if let Err(e) = adb.push_server(&server_path) {
            self.status_msg = format!("Could not push server to device: {e}");
            self.is_error = true;
            return;
        }

        let listener = match TcpListener::bind("127.0.0.1:0") {
            Ok(l) => l,
            Err(e) => {
                self.status_msg = format!("Local socket error: {e}");
                self.is_error = true;
                return;
            }
        };
        let local_port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
        let socket_name = params.socket_name();

        if let Err(e) = adb.reverse_create(&socket_name, local_port) {
            self.status_msg = format!("ADB tunnel setup failed: {e}");
            self.is_error = true;
            return;
        }

        let mut server_child = match adb.spawn_server(&params) {
            Ok(c) => c,
            Err(e) => {
                let _ = adb.reverse_remove(&socket_name);
                self.status_msg = format!("Could not launch device server: {e}");
                self.is_error = true;
                return;
            }
        };

        let streams = match accept_reverse_streams(&listener, &params, Duration::from_secs(10)) {
            Ok(s) => s,
            Err(e) => {
                let _ = adb.reverse_remove(&socket_name);
                let _ = server_child.kill();
                let _ = server_child.wait();
                self.status_msg = format!("Connection timed out: {e}");
                self.is_error = true;
                return;
            }
        };

        let Some(video_stream) = streams.video else {
            self.status_msg = "Video stream unavailable".to_string();
            self.is_error = true;
            return;
        };

        let mut demuxer = match StreamDemuxer::connect(video_stream) {
            Ok(d) => d,
            Err(e) => {
                self.status_msg = format!("Stream initialization failed: {e}");
                self.is_error = true;
                return;
            }
        };

        let recorder = if self.record_enabled {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let _ = std::fs::create_dir_all(&self.record_dir);
            let path = self.record_dir.join(format!("scrcpy-{ts}.mkv"));
            match File::create(&path) {
                Ok(file) => {
                    let rec = Arc::new(Mutex::new(MkvRecorder::new(
                        BufWriter::new(file),
                        1080,
                        2400,
                        self.audio_enabled,
                    )));
                    Some((path, rec))
                }
                Err(e) => {
                    warn!(error = %e, "failed to create recording file");
                    None
                }
            }
        } else {
            None
        };

        let audio_player = streams
            .audio
            .and_then(|s| AudioPlayer::start(s, recorder.as_ref().map(|(_, r)| Arc::clone(r))));
        let control_tx = streams.control.map(spawn_control_io);
        let (tx, rx) = mpsc::channel::<MirrorEvent>();
        let yuv_renderer = YuvGlRenderer::new_shared();
        let decoder_renderer = Arc::clone(&yuv_renderer);
        let vid_recorder = recorder.as_ref().map(|(_, r)| Arc::clone(r));
        let repaint_ctx = ctx.clone();

        thread::spawn(move || {
            let mut decoder = match OpenH264Decoder::new() {
                Ok(d) => d,
                Err(e) => {
                    let _ = tx.send(MirrorEvent::Disconnected(e.to_string()));
                    repaint_ctx.request_repaint();
                    return;
                }
            };

            loop {
                match demuxer.next_item() {
                    Ok(DemuxedItem::Session(s)) => {
                        if let Some(rec) = &vid_recorder {
                            if let Ok(mut r) = rec.lock() {
                                r.update_dimensions(s.width, s.height);
                            }
                        }
                        let _ = tx.send(MirrorEvent::Session {
                            width: s.width,
                            height: s.height,
                        });
                        repaint_ctx.request_repaint();
                    }
                    Ok(DemuxedItem::Media { header, payload }) => {
                        if let Some(rec) = &vid_recorder {
                            if let Ok(mut r) = rec.lock() {
                                let _ = r.write_video(&header, &payload);
                            }
                        }
                        match decoder.decode(&header, &payload) {
                            Ok(frames) => {
                                for frame in frames {
                                    let _ = tx.send(MirrorEvent::Session {
                                        width: frame.width,
                                        height: frame.height,
                                    });
                                    if let Ok(mut r) = decoder_renderer.lock() {
                                        r.queue_frame(frame);
                                    }
                                    repaint_ctx.request_repaint();
                                }
                            }
                            Err(e) => warn!(error = %e, "decode error"),
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(MirrorEvent::Disconnected(e.to_string()));
                        repaint_ctx.request_repaint();
                        return;
                    }
                }
            }
        });

        info!(device = %streams.device_info.device_name, %serial, "mirroring started");
        self.status_msg = format!("Connected to {}", streams.device_info.device_name);
        self.is_error = false;
        self.session = Some(ActiveSession {
            socket_name,
            video_size: Size {
                width: 1080,
                height: 2400,
            },
            rx,
            control_tx,
            server_child,
            adb,
            yuv_renderer,
            _audio_player: audio_player,
            recorder,
            pointer_down: false,
            last_sized_for: None,
            last_win_size: None,
            last_resize_at: None,
        });
    }
}

fn spawn_control_io(mut stream: TcpStream) -> Sender<ControlMsg> {
    if let Ok(mut reader) = stream.try_clone() {
        thread::spawn(move || {
            let mut buf = Vec::with_capacity(4096);
            let mut tmp = [0u8; 4096];
            let mut clipboard = arboard::Clipboard::new().ok();
            loop {
                match reader.read(&mut tmp) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if buf.len() + n > MSG_MAX_SIZE {
                            buf.clear();
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        while let Ok(Some((msg, consumed))) = DeviceMsg::deserialize(&buf) {
                            buf.drain(..consumed);
                            if let DeviceMsg::Clipboard { text } = msg {
                                if let Some(cb) = &mut clipboard {
                                    let _ = cb.set_text(text);
                                }
                            }
                        }
                    }
                }
            }
        });
    }

    let (tx, rx) = mpsc::channel::<ControlMsg>();
    thread::spawn(move || {
        let mut buf = Vec::with_capacity(64);
        while let Ok(msg) = rx.recv() {
            buf.clear();
            if msg.serialize(&mut buf).is_ok() && stream.write_all(&buf).is_err() {
                break;
            }
        }
    });
    tx
}

impl eframe::App for ScrcpyApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(rx) = &self.wireless_rx {
            if let Ok(result) = rx.try_recv() {
                self.wireless_busy = false;
                self.wireless_rx = None;
                match result {
                    WirelessTaskResult::Connected { msg, addr } => {
                        self.wireless_addr = addr;
                        self.refresh_devices();
                        self.status_msg = msg;
                        self.is_error = false;
                    }
                    WirelessTaskResult::Error(err) => {
                        self.status_msg = err;
                        self.is_error = true;
                    }
                }
            }
        }

        let palette = apply_visuals(ctx, self.theme_mode);
        if self.session.is_some() {
            self.render_mirror_view(ctx);
        } else {
            self.render_launcher_view(ctx, &palette);
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(session) = self.session.take() {
            if let Some(gl) = gl {
                if let Ok(mut renderer) = session.yuv_renderer.lock() {
                    renderer.destroy(gl);
                }
            }
            session.stop();
        }
    }
}

impl ScrcpyApp {
    fn render_launcher_view(&mut self, ctx: &egui::Context, p: &ApplePalette) {
        egui::CentralPanel::default()
            .frame(Frame::none().fill(p.bg_canvas).inner_margin(Margin::symmetric(28.0, 24.0)))
            .show(ctx, |ui| {
                // Top Navigation / Header Bar
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Screen Mirroring")
                                .size(24.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new("Mirror and control your Android device over USB or Wi-Fi")
                                .size(13.0)
                                .color(p.text_secondary),
                        );
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if compact_button(ui, "Refresh", false, p).clicked() {
                            self.refresh_devices();
                        }
                        ui.add_space(6.0);
                        segmented_control(
                            ui,
                            &mut self.theme_mode,
                            &[(ThemeMode::Light, "Light"), (ThemeMode::Dark, "Dark")],
                            p,
                        );
                    });
                });

                ui.add_space(14.0);

                // Subtle Apple Status Pill
                Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::symmetric(14.0, 9.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let dot_col = if self.is_error {
                                p.accent_red
                            } else {
                                p.accent_green
                            };
                            let (dot_rect, _) =
                                ui.allocate_exact_size(Vec2::new(8.0, 8.0), egui::Sense::hover());
                            ui.painter().circle_filled(dot_rect.center(), 4.0, dot_col);
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(&self.status_msg)
                                    .size(12.5)
                                    .color(p.text_primary),
                            );
                        });
                    });

                ui.add_space(18.0);

                // Connection Methods Section
                let usb_devices: Vec<AdbDevice> = self
                    .devices
                    .iter()
                    .filter(|d| !d.is_wireless && d.state == "device")
                    .cloned()
                    .collect();
                let wifi_devices: Vec<AdbDevice> = self
                    .devices
                    .iter()
                    .filter(|d| d.is_wireless && d.state == "device")
                    .cloned()
                    .collect();

                ui.columns(2, |cols| {
                    // Left Card: USB Cable
                    elevated_card(p).show(&mut cols[0], |ui| {
                        ui.set_min_height(235.0);
                        ui.horizontal(|ui| {
                            paint_usb_badge(ui, p);
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("USB Cable")
                                        .size(16.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.label(
                                    RichText::new("Direct connection · Lowest latency")
                                        .size(12.0)
                                        .color(p.text_secondary),
                                );
                            });
                        });

                        ui.add_space(14.0);

                        if usb_devices.is_empty() {
                            Frame::none()
                                .fill(p.secondary_fill.gamma_multiply(0.45))
                                .rounding(Rounding::same(10.0))
                                .inner_margin(Margin::same(14.0))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new("No USB Device Connected")
                                            .size(13.0)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    ui.add_space(2.0);
                                    ui.label(
                                        RichText::new(
                                            "Connect your phone with a cable and allow USB Debugging.",
                                        )
                                        .size(12.0)
                                        .color(p.text_secondary),
                                    );
                                });
                        } else {
                            for dev in &usb_devices {
                                let title = dev.model.as_deref().unwrap_or("Android Device");
                                let selected = self.selected_usb.as_deref() == Some(&dev.serial);
                                if device_row(ui, title, &dev.serial, selected, p).clicked() {
                                    self.selected_usb = Some(dev.serial.clone());
                                }
                                ui.add_space(4.0);
                            }
                        }

                        if let Some(usb_serial) = self.selected_usb.clone() {
                            ui.add_space(10.0);
                            if primary_action_button(ui, "Mirror Display", p).clicked() {
                                self.start_mirroring(usb_serial.clone(), ctx);
                            }
                            ui.add_space(4.0);
                            let pair_label = if self.wireless_busy {
                                "Enabling Wireless..."
                            } else {
                                "Enable Wireless Sync"
                            };
                            if secondary_action_button(ui, pair_label, p).clicked()
                                && !self.wireless_busy
                            {
                                self.pair_wireless_from_usb(&usb_serial, ctx);
                            }
                        }
                    });

                    // Right Card: Wi-Fi Network
                    elevated_card(p).show(&mut cols[1], |ui| {
                        ui.set_min_height(235.0);
                        ui.horizontal(|ui| {
                            paint_wifi_badge(ui, p);
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("Wi-Fi Network")
                                        .size(16.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.label(
                                    RichText::new("Wireless mirroring on your local network")
                                        .size(12.0)
                                        .color(p.text_secondary),
                                );
                            });
                        });

                        ui.add_space(14.0);

                        ui.horizontal(|ui| {
                            let edit = egui::TextEdit::singleline(&mut self.wireless_addr)
                                .desired_width(ui.available_width() - 92.0)
                                .margin(Margin::symmetric(10.0, 6.0))
                                .hint_text("IP:Port (e.g. 192.168.1.10:5555)");
                            ui.add(edit);

                            let conn_label = if self.wireless_busy {
                                "Connecting..."
                            } else {
                                "Connect"
                            };
                            if compact_button(ui, conn_label, true, p).clicked()
                                && !self.wireless_busy
                            {
                                let addr = self.wireless_addr.clone();
                                self.connect_wireless_async(&addr, ctx);
                            }
                        });

                        ui.add_space(8.0);

                        if wifi_devices.is_empty() {
                            ui.label(
                                RichText::new("Enter your device IP and port above, or pair via USB first.")
                                    .size(12.0)
                                    .color(p.text_secondary),
                            );
                        } else {
                            for dev in &wifi_devices {
                                let title = dev.model.as_deref().unwrap_or("Wireless Device");
                                let selected = self.selected_wifi.as_deref() == Some(&dev.serial);
                                if device_row(ui, title, &dev.serial, selected, p).clicked() {
                                    self.selected_wifi = Some(dev.serial.clone());
                                }
                                ui.add_space(4.0);
                            }
                        }

                        if let Some(wifi_serial) = self.selected_wifi.clone() {
                            ui.add_space(10.0);
                            if primary_action_button(ui, "Mirror Display", p).clicked() {
                                self.start_mirroring(wifi_serial, ctx);
                            }
                        }
                    });
                });

                ui.add_space(18.0);

                // Apple System Settings Grouped Preferences
                ui.label(
                    RichText::new("DISPLAY & AUDIO")
                        .size(11.0)
                        .strong()
                        .color(p.text_secondary),
                );
                ui.add_space(6.0);

                Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .rounding(Rounding::same(14.0))
                    .shadow(p.shadow)
                    .inner_margin(Margin::symmetric(18.0, 12.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());

                        // Row 1: Resolution & Bitrate
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Resolution")
                                    .size(13.5)
                                    .color(p.text_primary),
                            );
                            ui.add_space(8.0);
                            segmented_control(
                                ui,
                                &mut self.max_size,
                                &[(0, "Native"), (1920, "1080p"), (1280, "720p")],
                                p,
                            );

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    segmented_control(
                                        ui,
                                        &mut self.video_bit_rate,
                                        &[
                                            (16_000_000, "16 Mbps"),
                                            (8_000_000, "8 Mbps"),
                                            (4_000_000, "4 Mbps"),
                                        ],
                                        p,
                                    );
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new("Bitrate")
                                            .size(13.5)
                                            .color(p.text_primary),
                                    );
                                },
                            );
                        });

                        settings_divider(ui, p);

                        // Row 2: Toggles
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Prevent Sleep")
                                    .size(13.5)
                                    .color(p.text_primary),
                            );
                            ios_switch(ui, &mut self.stay_awake, p);

                            ui.add_space(20.0);
                            ui.label(
                                RichText::new("Stream Audio")
                                    .size(13.5)
                                    .color(p.text_primary),
                            );
                            ios_switch(ui, &mut self.audio_enabled, p);

                            if self.audio_enabled {
                                ui.add_space(12.0);
                                segmented_control(
                                    ui,
                                    &mut self.audio_codec,
                                    &[(CodecId::Raw, "Raw"), (CodecId::Aac, "AAC")],
                                    p,
                                );
                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new("Phone Speaker")
                                        .size(13.5)
                                        .color(p.text_primary),
                                );
                                ios_switch(ui, &mut self.audio_dup, p);
                            }

                            ui.add_space(16.0);
                            ui.label(
                                RichText::new("Record (.mkv)")
                                    .size(13.5)
                                    .color(p.text_primary),
                            );
                            ios_switch(ui, &mut self.record_enabled, p);
                        });

                        if self.record_enabled {
                            settings_divider(ui, p);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Save To")
                                        .size(13.5)
                                        .color(p.text_primary),
                                );
                                ui.add_space(8.0);
                                let dir_str = self.record_dir.to_string_lossy().into_owned();
                                ui.label(
                                    RichText::new(dir_str)
                                        .size(12.5)
                                        .color(p.text_secondary),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if compact_button(ui, "Choose Folder...", false, p)
                                            .clicked()
                                        {
                                            if let Some(folder) = rfd::FileDialog::new()
                                                .set_directory(&self.record_dir)
                                                .pick_folder()
                                            {
                                                self.record_dir = folder;
                                            }
                                        }
                                    },
                                );
                            });
                        }
                    });
            });
    }

    fn render_mirror_view(&mut self, ctx: &egui::Context) {
        let mut should_stop = false;
        let mut disconnect_reason: Option<String> = None;

        if let Some(session) = &mut self.session {
            if ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                should_stop = true;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                should_stop = true;
            }

            while let Ok(ev) = session.rx.try_recv() {
                match ev {
                    MirrorEvent::Session { width, height } => {
                        session.video_size = Size {
                            width: width as u16,
                            height: height as u16,
                        };
                    }
                    MirrorEvent::Disconnected(reason) => {
                        disconnect_reason = Some(reason);
                    }
                }
            }

            if session.video_size.width > 0
                && session.video_size.height > 0
                && session.last_sized_for != Some(session.video_size)
            {
                let (max_w, max_h) = ctx
                    .input(|i| i.viewport().monitor_size)
                    .map(|m| (m.x * 0.85, m.y * 0.85))
                    .unwrap_or((1200.0, 880.0));
                let vw = session.video_size.width as f32;
                let vh = session.video_size.height as f32;
                let scale = (max_w / vw).min(max_h / vh).min(1.0);
                let target = Vec2::new(
                    (vw * scale).round().max(240.0),
                    (vh * scale).round().max(240.0),
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(target));
                session.last_sized_for = Some(session.video_size);
                session.last_win_size = Some(target);
            }

            egui::CentralPanel::default()
                .frame(Frame::none().fill(Color32::BLACK).inner_margin(Margin::same(0.0)))
                .show(ctx, |ui| {
                    let has_frame = session
                        .yuv_renderer
                        .lock()
                        .map(|r| r.has_frame())
                        .unwrap_or(false);
                    if has_frame {
                        let avail = ui.available_size();
                        let vid_size = Vec2::new(
                            session.video_size.width.max(1) as f32,
                            session.video_size.height.max(1) as f32,
                        );

                        // Debounce aspect-ratio snap so we never fight Windows' live drag loop.
                        let prev = session.last_win_size.unwrap_or(avail);
                        if (avail.x - prev.x).abs() > 1.5 || (avail.y - prev.y).abs() > 1.5 {
                            session.last_win_size = Some(avail);
                            session.last_resize_at = Some(Instant::now());
                        } else if let Some(t) = session.last_resize_at {
                            if t.elapsed() >= Duration::from_millis(150) {
                                session.last_resize_at = None;
                                let aspect = vid_size.x / vid_size.y;
                                let target_w = (avail.y * aspect).round().max(200.0);
                                let target_h = avail.y.round().max(200.0);
                                let target = Vec2::new(target_w, target_h);
                                if (avail.x - target.x).abs() > 2.0 {
                                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(target));
                                    session.last_win_size = Some(target);
                                }
                            }
                        }

                        let scale = (avail.x / vid_size.x).min(avail.y / vid_size.y);
                        let draw_size = vid_size * scale;

                        let (rect, response) =
                            ui.allocate_exact_size(avail, egui::Sense::click_and_drag());
                        let img_rect = egui::Rect::from_center_size(rect.center(), draw_size);
                        let renderer = Arc::clone(&session.yuv_renderer);
                        let callback = egui::PaintCallback {
                            rect: img_rect,
                            callback: Arc::new(eframe::egui_glow::CallbackFn::new(
                                move |info, painter| {
                                    let vp = info.viewport_in_pixels();
                                    if let Ok(mut r) = renderer.lock() {
                                        r.paint(
                                            painter.gl(),
                                            (vp.left_px, vp.from_bottom_px, vp.width_px, vp.height_px),
                                        );
                                    }
                                },
                            )),
                        };
                        ui.painter().add(callback);

                        // Forward mouse press/drag/release as Android touch events
                        if let Some(ctrl) = &session.control_tx {
                            if let Some(pos) = response.interact_pointer_pos() {
                                if img_rect.contains(pos) {
                                    let rel_x = (pos.x - img_rect.min.x) as i32;
                                    let rel_y = (pos.y - img_rect.min.y) as i32;
                                    let mapped = map_window_to_device(
                                        rel_x,
                                        rel_y,
                                        draw_size.x.max(1.0) as u32,
                                        draw_size.y.max(1.0) as u32,
                                        session.video_size,
                                    );
                                    if response.drag_started()
                                        || (!session.pointer_down
                                            && ui.input(|i| i.pointer.primary_down()))
                                    {
                                        session.pointer_down = true;
                                        let _ = ctrl.send(ControlMsg::InjectTouchEvent {
                                            action: 0,
                                            action_button: 1,
                                            buttons: 1,
                                            pointer_id: POINTER_ID_MOUSE,
                                            position: mapped,
                                            pressure: 1.0,
                                        });
                                    } else if session.pointer_down && response.dragged() {
                                        let _ = ctrl.send(ControlMsg::InjectTouchEvent {
                                            action: 2,
                                            action_button: 0,
                                            buttons: 1,
                                            pointer_id: POINTER_ID_MOUSE,
                                            position: mapped,
                                            pressure: 1.0,
                                        });
                                    }
                                }
                            }
                            if session.pointer_down && ui.input(|i| i.pointer.primary_released()) {
                                session.pointer_down = false;
                                if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                                    let rel_x = (pos.x - img_rect.min.x) as i32;
                                    let rel_y = (pos.y - img_rect.min.y) as i32;
                                    let mapped = map_window_to_device(
                                        rel_x,
                                        rel_y,
                                        draw_size.x.max(1.0) as u32,
                                        draw_size.y.max(1.0) as u32,
                                        session.video_size,
                                    );
                                    let _ = ctrl.send(ControlMsg::InjectTouchEvent {
                                        action: 1,
                                        action_button: 1,
                                        buttons: 0,
                                        pointer_id: POINTER_ID_MOUSE,
                                        position: mapped,
                                        pressure: 0.0,
                                    });
                                }
                            }

                            // Forward scroll wheel events
                            let scroll = ui.input(|i| i.raw_scroll_delta);
                            if scroll.x.abs() > 0.1 || scroll.y.abs() > 0.1 {
                                let hover = ui
                                    .input(|i| i.pointer.hover_pos())
                                    .unwrap_or(img_rect.center());
                                if img_rect.contains(hover) {
                                    let rel_x = (hover.x - img_rect.min.x) as i32;
                                    let rel_y = (hover.y - img_rect.min.y) as i32;
                                    let mapped = map_window_to_device(
                                        rel_x,
                                        rel_y,
                                        draw_size.x.max(1.0) as u32,
                                        draw_size.y.max(1.0) as u32,
                                        session.video_size,
                                    );
                                    let _ = ctrl.send(ControlMsg::InjectScrollEvent {
                                        position: mapped,
                                        hscroll: (scroll.x / 40.0).clamp(-16.0, 16.0),
                                        vscroll: (scroll.y / 40.0).clamp(-16.0, 16.0),
                                        buttons: 0,
                                    });
                                }
                            }

                            // Forward keyboard text, navigation keys, and clipboard shortcuts
                            forward_keyboard_events(ctx, ctrl);
                        }
                    } else {
                        ui.centered_and_justified(|ui| {
                            ui.spinner();
                        });
                    }
                });
        }

        if let Some(reason) = disconnect_reason {
            self.status_msg = format!("Session ended: {reason}");
            self.is_error = true;
            should_stop = true;
        }
        if should_stop {
            let saved = self.session.take().and_then(|s| s.stop());
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::from(LAUNCHER_SIZE)));
            self.refresh_devices();
            if let Some(path) = saved {
                self.status_msg = format!("Saved recording to {}", path.display());
                self.is_error = false;
            }
        }
    }
}

fn forward_keyboard_events(ctx: &egui::Context, ctrl: &Sender<ControlMsg>) {
    let events = ctx.input(|i| i.events.clone());
    for ev in events {
        match ev {
            egui::Event::Text(text) if !text.is_empty() => {
                let _ = ctrl.send(ControlMsg::InjectText { text });
            }
            egui::Event::Paste(text) if !text.is_empty() => {
                let _ = ctrl.send(ControlMsg::SetClipboard {
                    sequence: 0,
                    text,
                    paste: true,
                });
            }
            egui::Event::Copy => {
                let _ = ctrl.send(ControlMsg::GetClipboard {
                    copy_key: CopyKey::Copy,
                });
            }
            egui::Event::Cut => {
                let _ = ctrl.send(ControlMsg::GetClipboard {
                    copy_key: CopyKey::Cut,
                });
            }
            egui::Event::Key {
                key,
                pressed,
                repeat,
                modifiers,
                ..
            } => {
                if modifiers.ctrl || modifiers.command {
                    continue;
                }
                if let Some(keycode) = map_egui_key_to_android(key) {
                    let _ = ctrl.send(ControlMsg::InjectKeycode {
                        action: if pressed { 0 } else { 1 },
                        keycode,
                        repeat: u32::from(repeat),
                        metastate: 0,
                    });
                }
            }
            _ => {}
        }
    }
}

fn map_egui_key_to_android(key: egui::Key) -> Option<u32> {
    use egui::Key;
    match key {
        Key::Enter => Some(66),
        Key::Backspace => Some(67),
        Key::Tab => Some(61),
        Key::Delete => Some(112),
        Key::ArrowUp => Some(19),
        Key::ArrowDown => Some(20),
        Key::ArrowLeft => Some(21),
        Key::ArrowRight => Some(22),
        Key::Home => Some(122),
        Key::End => Some(123),
        Key::PageUp => Some(92),
        Key::PageDown => Some(93),
        _ => None,
    }
}

fn default_record_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let videos = PathBuf::from(&profile).join("Videos");
        if videos.is_dir() {
            return videos;
        }
        return PathBuf::from(profile);
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn normalize_wireless_addr(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter an IP address (e.g. 192.168.1.10:5555)".to_string());
    }
    let candidate = if trimmed.contains(':') {
        trimmed.to_string()
    } else {
        format!("{trimmed}:5555")
    };
    let Some((host, port_str)) = candidate.rsplit_once(':') else {
        return Err("Invalid address format — expected IP:Port".to_string());
    };
    if host.is_empty() || host.contains(char::is_whitespace) {
        return Err("Invalid IP address or hostname".to_string());
    }
    let port: u16 = port_str
        .parse()
        .map_err(|_| "Port must be a number between 1 and 65535".to_string())?;
    if port == 0 {
        return Err("Port must be between 1 and 65535".to_string());
    }
    Ok(format!("{host}:{port}"))
}

fn settings_divider(ui: &mut egui::Ui, p: &ApplePalette) {
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter()
        .line_segment([rect.left_center(), rect.right_center()], Stroke::new(1.0_f32, p.divider));
    ui.add_space(4.0);
}
