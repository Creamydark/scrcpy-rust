//! Pure-Rust client for the ADB server wire protocol (`127.0.0.1:5037`).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::AdbError;

const ADB_HOST_ADDR: &str = "127.0.0.1:5037";
const SYNC_CHUNK_SIZE: usize = 64 * 1024;

/// Connect to the local ADB server (`127.0.0.1:5037`) with a short timeout.
pub fn connect_adb_server() -> Result<TcpStream, AdbError> {
    let addr: SocketAddr = ADB_HOST_ADDR.parse().unwrap();
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
    Ok(stream)
}

pub fn format_request(payload: &str) -> Vec<u8> {
    let header = format!("{:04x}", payload.len());
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(payload.as_bytes());
    out
}

fn send_request(stream: &mut TcpStream, payload: &str) -> Result<(), AdbError> {
    let req = format_request(payload);
    stream.write_all(&req)?;
    read_okay(stream)
}

fn read_okay(stream: &mut TcpStream) -> Result<(), AdbError> {
    let mut status = [0u8; 4];
    stream.read_exact(&mut status)?;
    match &status {
        b"OKAY" => Ok(()),
        b"FAIL" => {
            let msg = read_len_prefixed_string(stream)?;
            Err(AdbError::CommandFailed(msg))
        }
        other => Err(AdbError::CommandFailed(format!(
            "unexpected ADB status: {}",
            String::from_utf8_lossy(other)
        ))),
    }
}

fn read_len_prefixed_string(stream: &mut TcpStream) -> Result<String, AdbError> {
    let mut len_hex = [0u8; 4];
    stream.read_exact(&mut len_hex)?;
    let len_str = std::str::from_utf8(&len_hex)
        .map_err(|_| AdbError::CommandFailed("invalid ADB hex length".to_string()))?;
    let len = usize::from_str_radix(len_str, 16)
        .map_err(|_| AdbError::CommandFailed(format!("invalid ADB hex length: {len_str}")))?;
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn select_transport(stream: &mut TcpStream, serial: Option<&str>) -> Result<(), AdbError> {
    match serial {
        Some(s) => send_request(stream, &format!("host:transport:{s}")),
        None => send_request(stream, "host:transport-any"),
    }
}

pub fn list_devices_raw() -> Result<String, AdbError> {
    let mut stream = connect_adb_server()?;
    send_request(&mut stream, "host:devices-l")?;
    read_len_prefixed_string(&mut stream)
}

pub fn host_connect(addr: &str) -> Result<String, AdbError> {
    let mut stream = connect_adb_server()?;
    send_request(&mut stream, &format!("host:connect:{addr}"))?;
    read_len_prefixed_string(&mut stream)
}

pub fn host_disconnect(addr: &str) -> Result<String, AdbError> {
    let mut stream = connect_adb_server()?;
    send_request(&mut stream, &format!("host:disconnect:{addr}"))?;
    read_len_prefixed_string(&mut stream)
}

pub fn shell_exec(serial: Option<&str>, cmd: &str) -> Result<String, AdbError> {
    let mut stream = connect_adb_server()?;
    select_transport(&mut stream, serial)?;
    send_request(&mut stream, &format!("shell:{cmd}"))?;
    let mut out = String::new();
    stream.read_to_string(&mut out)?;
    Ok(out)
}

pub fn spawn_shell(serial: Option<&str>, cmd: &str) -> Result<TcpStream, AdbError> {
    let mut stream = connect_adb_server()?;
    select_transport(&mut stream, serial)?;
    send_request(&mut stream, &format!("shell:{cmd}"))?;
    // Clear read timeout for long-lived server session.
    let _ = stream.set_read_timeout(None);
    Ok(stream)
}

pub fn reverse_create(
    serial: Option<&str>,
    remote_socket: &str,
    local_port: u16,
) -> Result<(), AdbError> {
    let mut stream = connect_adb_server()?;
    select_transport(&mut stream, serial)?;
    let cmd = format!("reverse:forward:localabstract:{remote_socket};tcp:{local_port}");
    send_request(&mut stream, &cmd)?;
    // ADB reverse sends a second OKAY/FAIL for the device-side bind.
    read_okay(&mut stream)
}

pub fn reverse_remove(serial: Option<&str>, remote_socket: &str) -> Result<(), AdbError> {
    let mut stream = connect_adb_server()?;
    select_transport(&mut stream, serial)?;
    let cmd = format!("reverse:killforward:localabstract:{remote_socket}");
    send_request(&mut stream, &cmd)?;
    Ok(())
}

pub fn forward_create(
    serial: Option<&str>,
    local_port: u16,
    remote_socket: &str,
) -> Result<(), AdbError> {
    let mut stream = connect_adb_server()?;
    let prefix = match serial {
        Some(s) => format!("host-serial:{s}:forward:"),
        None => "host:forward:".to_string(),
    };
    let cmd = format!("{prefix}tcp:{local_port};localabstract:{remote_socket}");
    send_request(&mut stream, &cmd)?;
    read_okay(&mut stream)
}

pub fn forward_remove(serial: Option<&str>, local_port: u16) -> Result<(), AdbError> {
    let mut stream = connect_adb_server()?;
    let prefix = match serial {
        Some(s) => format!("host-serial:{s}:killforward:"),
        None => "host:killforward:".to_string(),
    };
    send_request(&mut stream, &format!("{prefix}tcp:{local_port}"))?;
    Ok(())
}

pub fn enable_tcpip(serial: Option<&str>, port: u16) -> Result<(), AdbError> {
    let mut stream = connect_adb_server()?;
    select_transport(&mut stream, serial)?;
    send_request(&mut stream, &format!("tcpip:{port}"))?;
    Ok(())
}

/// Push `data` to `remote_path` using the ADB `sync:` protocol (`SEND` / `DATA` / `DONE`).
pub fn sync_push(serial: Option<&str>, remote_path: &str, data: &[u8]) -> Result<(), AdbError> {
    let mut stream = connect_adb_server()?;
    select_transport(&mut stream, serial)?;
    send_request(&mut stream, "sync:")?;

    let spec = format!("{remote_path},33188"); // 0100644 regular file
    stream.write_all(b"SEND")?;
    stream.write_all(&(spec.len() as u32).to_le_bytes())?;
    stream.write_all(spec.as_bytes())?;

    for chunk in data.chunks(SYNC_CHUNK_SIZE) {
        stream.write_all(b"DATA")?;
        stream.write_all(&(chunk.len() as u32).to_le_bytes())?;
        stream.write_all(chunk)?;
    }

    let mtime = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(0);
    stream.write_all(b"DONE")?;
    stream.write_all(&mtime.to_le_bytes())?;
    stream.flush()?;

    let mut status = [0u8; 4];
    stream.read_exact(&mut status)?;
    let mut len_bytes = [0u8; 4];
    stream.read_exact(&mut len_bytes)?;
    let msg_len = u32::from_le_bytes(len_bytes) as usize;
    if &status == b"OKAY" {
        Ok(())
    } else if &status == b"FAIL" {
        let mut msg = vec![0u8; msg_len];
        stream.read_exact(&mut msg)?;
        Err(AdbError::CommandFailed(
            String::from_utf8_lossy(&msg).into_owned(),
        ))
    } else {
        Err(AdbError::CommandFailed("unexpected ADB sync response".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_request_uses_4_hex_digits() {
        assert_eq!(format_request("host:devices-l"), b"000ehost:devices-l");
        assert_eq!(format_request("sync:"), b"0005sync:");
    }
}
