//! ADB orchestration, tunnel management, and `scrcpy-server` lifecycle.

use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use scrcpy_protocol::packet::DEVICE_NAME_FIELD_LENGTH;
use scrcpy_protocol::{CodecId, DeviceInfo};
use thiserror::Error;
use tracing::{debug, info};

/// Remote path on the Android device where `scrcpy-server` is pushed.
pub const DEVICE_SERVER_PATH: &str = "/data/local/tmp/scrcpy-server.jar";

#[derive(Debug, Error)]
pub enum AdbError {
    #[error("adb command failed: {0}")]
    CommandFailed(String),

    #[error("failed to execute adb: {0}")]
    Io(#[from] std::io::Error),

    #[error("timed out waiting for scrcpy-server connection")]
    Timeout,

    #[error("unexpected EOF during server handshake")]
    UnexpectedEof,
}

/// Tunnel direction between host and device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunnelMode {
    Reverse,
    Forward { local_port: u16 },
}

/// Parameters passed to `com.genymobile.scrcpy.Server` on the Android device.
#[derive(Debug, Clone)]
pub struct ServerParams {
    pub client_version: String,
    pub scid: u32,
    pub log_level: String,
    pub video: bool,
    pub audio: bool,
    pub control: bool,
    pub video_codec: CodecId,
    pub audio_codec: CodecId,
    pub audio_source: Option<String>,
    pub audio_dup: bool,
    pub max_size: u16,
    pub video_bit_rate: u32,
    pub audio_bit_rate: u32,
    pub max_fps: Option<f32>,
    pub stay_awake: bool,
    pub power_off_on_close: bool,
    pub clipboard_autosync: bool,
    pub tunnel_forward: bool,
    pub send_dummy_byte: bool,
    pub send_device_meta: bool,
    pub send_codec_meta: bool,
    pub send_frame_meta: bool,
}

impl Default for ServerParams {
    fn default() -> Self {
        Self {
            client_version: "5.0.1".to_string(),
            scid: 0x1234_5678,
            log_level: "info".to_string(),
            video: true,
            audio: true,
            control: true,
            video_codec: CodecId::H264,
            audio_codec: CodecId::Opus,
            audio_source: None,
            audio_dup: false,
            max_size: 0,
            video_bit_rate: 8_000_000,
            audio_bit_rate: 128_000,
            max_fps: None,
            stay_awake: false,
            power_off_on_close: false,
            clipboard_autosync: true,
            tunnel_forward: false,
            send_dummy_byte: true,
            send_device_meta: true,
            send_codec_meta: true,
            send_frame_meta: true,
        }
    }
}

impl ServerParams {
    /// Format arguments for `app_process / com.genymobile.scrcpy.Server <version> ...`.
    pub fn to_server_args(&self) -> Vec<String> {
        let mut args = vec![
            self.client_version.clone(),
            format!("scid={:08x}", self.scid),
            format!("log_level={}", self.log_level),
            format!("video={}", self.video),
            format!("audio={}", self.audio),
            format!("control={}", self.control),
            format!("video_codec={}", self.video_codec.as_server_name()),
            format!("audio_codec={}", self.audio_codec.as_server_name()),
        ];

        if let Some(src) = &self.audio_source {
            args.push(format!("audio_source={src}"));
        }
        if self.audio_dup {
            args.push("audio_dup=true".to_string());
        }
        if self.max_size > 0 {
            args.push(format!("max_size={}", self.max_size));
        }
        if self.video_bit_rate > 0 {
            args.push(format!("video_bit_rate={}", self.video_bit_rate));
        }
        if self.audio_bit_rate > 0 {
            args.push(format!("audio_bit_rate={}", self.audio_bit_rate));
        }
        if let Some(fps) = self.max_fps {
            args.push(format!("max_fps={fps}"));
        }
        if self.stay_awake {
            args.push("stay_awake=true".to_string());
        }
        if self.power_off_on_close {
            args.push("power_off_on_close=true".to_string());
        }
        if !self.clipboard_autosync {
            args.push("clipboard_autosync=false".to_string());
        }
        if self.tunnel_forward {
            args.push("tunnel_forward=true".to_string());
        }
        if !self.send_dummy_byte {
            args.push("send_dummy_byte=false".to_string());
        }
        if !self.send_device_meta {
            args.push("send_device_meta=false".to_string());
        }
        if !self.send_codec_meta {
            args.push("send_codec_meta=false".to_string());
        }
        if !self.send_frame_meta {
            args.push("send_frame_meta=false".to_string());
        }
        args
    }

    pub fn socket_name(&self) -> String {
        format!("scrcpy_{:08x}", self.scid)
    }
}

/// An Android device reported by `adb devices -l`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbDevice {
    pub serial: String,
    pub state: String,
    pub model: Option<String>,
    pub is_wireless: bool,
}

/// Thin wrapper around the `adb` CLI.
#[derive(Debug, Clone)]
pub struct AdbClient {
    pub adb_bin: String,
    pub serial: Option<String>,
}

impl AdbClient {
    pub fn new(serial: Option<String>) -> Self {
        let adb_bin = std::env::var("ADB").unwrap_or_else(|_| {
            let exe_name = if cfg!(windows) { "adb.exe" } else { "adb" };
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|dir| dir.join(exe_name)))
                .filter(|p| p.exists())
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "adb".to_string())
        });
        Self { adb_bin, serial }
    }

    fn base_cmd(&self) -> Command {
        let mut cmd = Command::new(&self.adb_bin);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        if let Some(serial) = &self.serial {
            cmd.arg("-s").arg(serial);
        }
        cmd
    }

    fn run_checked(&self, args: &[&str]) -> Result<String, AdbError> {
        debug!(?args, "running adb");
        let output = self.base_cmd().args(args).output()?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(AdbError::CommandFailed(stderr));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    pub fn push_server(&self, local_path: &Path) -> Result<(), AdbError> {
        let resolved = if local_path.exists() {
            local_path.to_path_buf()
        } else if local_path.is_relative() {
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|dir| dir.join(local_path)))
                .filter(|p| p.exists())
                .unwrap_or_else(|| local_path.to_path_buf())
        } else {
            local_path.to_path_buf()
        };
        let local = resolved.to_string_lossy();
        info!(%local, remote = DEVICE_SERVER_PATH, "pushing scrcpy-server");
        self.run_checked(&["push", &local, DEVICE_SERVER_PATH])?;
        Ok(())
    }

    pub fn reverse_create(&self, remote_socket: &str, local_port: u16) -> Result<(), AdbError> {
        let remote = format!("localabstract:{remote_socket}");
        let local = format!("tcp:{local_port}");
        self.run_checked(&["reverse", &remote, &local])?;
        Ok(())
    }

    pub fn reverse_remove(&self, remote_socket: &str) -> Result<(), AdbError> {
        let remote = format!("localabstract:{remote_socket}");
        self.run_checked(&["reverse", "--remove", &remote])?;
        Ok(())
    }

    pub fn forward_create(&self, local_port: u16, remote_socket: &str) -> Result<(), AdbError> {
        let local = format!("tcp:{local_port}");
        let remote = format!("localabstract:{remote_socket}");
        self.run_checked(&["forward", &local, &remote])?;
        Ok(())
    }

    pub fn forward_remove(&self, local_port: u16) -> Result<(), AdbError> {
        let local = format!("tcp:{local_port}");
        self.run_checked(&["forward", "--remove", &local])?;
        Ok(())
    }

    /// List connected USB and wireless devices via `adb devices -l`.
    pub fn list_devices() -> Result<Vec<AdbDevice>, AdbError> {
        let client = Self::new(None);
        let out = client.run_checked(&["devices", "-l"])?;
        let mut devices = Vec::new();
        for line in out.lines().skip(1) {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let Some(serial) = parts.next() else { continue };
            let Some(state) = parts.next() else { continue };
            let model = parts
                .find_map(|tok| tok.strip_prefix("model:"))
                .map(|m| m.replace('_', " "));
            let is_wireless = serial.contains(':');
            devices.push(AdbDevice {
                serial: serial.to_string(),
                state: state.to_string(),
                model,
                is_wireless,
            });
        }
        Ok(devices)
    }

    /// Query the device's Wi-Fi IPv4 address via `ip route` (preferring `wlan*`).
    pub fn get_device_ip(&self) -> Result<String, AdbError> {
        let out = self.run_checked(&["shell", "ip", "route"])?;
        let mut fallback = None;
        for line in out.lines() {
            if let Some(idx) = line.find("src ") {
                if let Some(ip) = line[idx + 4..].split_whitespace().next() {
                    if ip.starts_with("127.") {
                        continue;
                    }
                    if line.contains(" dev wlan") {
                        return Ok(ip.to_string());
                    }
                    if fallback.is_none()
                        && (ip.starts_with("192.168.")
                            || ip.starts_with("10.")
                            || ip.starts_with("172."))
                    {
                        fallback = Some(ip.to_string());
                    }
                }
            }
        }
        fallback.ok_or_else(|| {
            AdbError::CommandFailed(
                "could not determine device Wi-Fi IP (is Wi-Fi connected?)".to_string(),
            )
        })
    }

    /// Restart `adbd` on the device listening on TCP port `port` (e.g. 5555).
    pub fn enable_tcpip(&self, port: u16) -> Result<(), AdbError> {
        let port_str = port.to_string();
        self.run_checked(&["tcpip", &port_str])?;
        Ok(())
    }

    /// Connect to a wireless ADB device (`ip:port`).
    pub fn connect_wireless(addr: &str) -> Result<String, AdbError> {
        let client = Self::new(None);
        let out = client.run_checked(&["connect", addr])?;
        let trimmed = out.trim().to_string();
        if trimmed.contains("failed") || trimmed.contains("cannot") || trimmed.contains("unable") {
            return Err(AdbError::CommandFailed(trimmed));
        }
        Ok(trimmed)
    }

    /// Disconnect a wireless ADB device (`ip:port`).
    pub fn disconnect_wireless(addr: &str) -> Result<String, AdbError> {
        let client = Self::new(None);
        Ok(client.run_checked(&["disconnect", addr])?.trim().to_string())
    }

    /// Spawn `scrcpy-server` on the Android device via `app_process`.
    pub fn spawn_server(&self, params: &ServerParams) -> Result<Child, AdbError> {
        let server_args = params.to_server_args().join(" ");
        let shell_cmd = format!(
            "CLASSPATH={DEVICE_SERVER_PATH} app_process / com.genymobile.scrcpy.Server {server_args}"
        );
        info!(%shell_cmd, "starting scrcpy-server");
        let child = self
            .base_cmd()
            .args(["shell", &shell_cmd])
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()?;
        Ok(child)
    }
}

/// Active sockets connected to `scrcpy-server`.
pub struct ServerStreams {
    pub device_info: DeviceInfo,
    pub video: Option<TcpStream>,
    pub audio: Option<TcpStream>,
    pub control: Option<TcpStream>,
}

/// Accept reverse-tunnel sockets from `scrcpy-server` and read the 64-byte `DeviceInfo`.
pub fn accept_reverse_streams(
    listener: &TcpListener,
    params: &ServerParams,
    timeout: Duration,
) -> Result<ServerStreams, AdbError> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + timeout;

    let accept_one = || -> Result<TcpStream, AdbError> {
        loop {
            match listener.accept() {
                Ok((stream, _addr)) => {
                    stream.set_nonblocking(false)?;
                    let _ = stream.set_nodelay(true);
                    return Ok(stream);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Err(AdbError::Timeout);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(AdbError::Io(e)),
            }
        }
    };

    let video = if params.video { Some(accept_one()?) } else { None };
    let audio = if params.audio { Some(accept_one()?) } else { None };
    let control = if params.control { Some(accept_one()?) } else { None };

    // The server sends the 64-byte device name on the first opened socket.
    let first_socket = video
        .as_ref()
        .or(audio.as_ref())
        .or(control.as_ref())
        .ok_or(AdbError::UnexpectedEof)?;

    let mut name_buf = [0u8; DEVICE_NAME_FIELD_LENGTH];
    (&*first_socket)
        .read_exact(&mut name_buf)
        .map_err(|_| AdbError::UnexpectedEof)?;
    let device_info = DeviceInfo::from_bytes(&name_buf);

    Ok(ServerStreams {
        device_info,
        video,
        audio,
        control,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_args_contain_expected_keys() {
        let params = ServerParams {
            scid: 0x00ab_cdef,
            max_size: 1920,
            max_fps: Some(60.0),
            ..Default::default()
        };
        let args = params.to_server_args();
        assert!(args.contains(&"scid=00abcdef".to_string()));
        assert!(args.contains(&"video_codec=h264".to_string()));
        assert!(args.contains(&"audio_codec=opus".to_string()));
        assert!(args.contains(&"max_size=1920".to_string()));
        assert!(args.contains(&"max_fps=60".to_string()));
        assert_eq!(params.socket_name(), "scrcpy_00abcdef");
    }
}
