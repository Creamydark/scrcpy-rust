use crate::ProtocolError;

/// Fixed length of the device name field sent on the initial connection.
pub const DEVICE_NAME_FIELD_LENGTH: usize = 64;

/// Size in bytes of the packet header preceding each media or session packet.
pub const PACKET_HEADER_SIZE: usize = 12;

/// Bit 62: packet contains codec configuration (e.g. SPS/PPS) rather than a frame.
pub const PACKET_FLAG_CONFIG: u64 = 1 << 62;

/// Bit 61: packet is a key frame (IDR).
pub const PACKET_FLAG_KEY_FRAME: u64 = 1 << 61;

/// Mask for extracting the 61-bit presentation timestamp (in microseconds).
pub const PACKET_PTS_MASK: u64 = PACKET_FLAG_KEY_FRAME - 1;

/// Device metadata received once from `scrcpy-server` on the first socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub device_name: String,
}

impl DeviceInfo {
    /// Parse a 64-byte null-padded UTF-8 device name buffer.
    pub fn from_bytes(buf: &[u8; DEVICE_NAME_FIELD_LENGTH]) -> Self {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let device_name = String::from_utf8_lossy(&buf[..end]).into_owned();
        Self { device_name }
    }
}

/// Session packet emitted on video streams when dimensions change (MSB = 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionPacket {
    pub client_resized: bool,
    pub width: u32,
    pub height: u32,
}

/// Media packet header preceding raw encoded bytes (MSB = 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaPacketHeader {
    pub is_config: bool,
    pub is_key_frame: bool,
    pub pts: u64,
    pub len: u32,
}

/// Parsed 12-byte stream packet header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketHeader {
    Session(SessionPacket),
    Media(MediaPacketHeader),
}

impl PacketHeader {
    /// Parse a 12-byte big-endian stream header.
    pub fn parse(header: &[u8; PACKET_HEADER_SIZE]) -> Result<Self, ProtocolError> {
        if header[0] & 0x80 != 0 {
            let client_resized = (header[3] & 1) != 0;
            let width = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
            let height = u32::from_be_bytes([header[8], header[9], header[10], header[11]]);
            return Ok(Self::Session(SessionPacket {
                client_resized,
                width,
                height,
            }));
        }

        let pts_flags = u64::from_be_bytes([
            header[0], header[1], header[2], header[3], header[4], header[5], header[6], header[7],
        ]);
        let len = u32::from_be_bytes([header[8], header[9], header[10], header[11]]);
        if len == 0 {
            return Err(ProtocolError::ZeroPacketLength);
        }

        let is_config = (pts_flags & PACKET_FLAG_CONFIG) != 0;
        let is_key_frame = (pts_flags & PACKET_FLAG_KEY_FRAME) != 0;
        let pts = pts_flags & PACKET_PTS_MASK;

        Ok(Self::Media(MediaPacketHeader {
            is_config,
            is_key_frame,
            pts,
            len,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_device_name() {
        let mut buf = [0u8; DEVICE_NAME_FIELD_LENGTH];
        buf[..7].copy_from_slice(b"Pixel 8");
        let info = DeviceInfo::from_bytes(&buf);
        assert_eq!(info.device_name, "Pixel 8");
    }

    #[test]
    fn parse_session_header() {
        let mut raw = [0u8; PACKET_HEADER_SIZE];
        raw[0] = 0x80;
        raw[3] = 0x01; // client_resized = true
        raw[4..8].copy_from_slice(&1080u32.to_be_bytes());
        raw[8..12].copy_from_slice(&2400u32.to_be_bytes());

        assert_eq!(
            PacketHeader::parse(&raw),
            Ok(PacketHeader::Session(SessionPacket {
                client_resized: true,
                width: 1080,
                height: 2400,
            }))
        );
    }

    #[test]
    fn parse_media_header_flags_and_pts() {
        let pts_flags = PACKET_FLAG_CONFIG | PACKET_FLAG_KEY_FRAME | 123_456u64;
        let mut raw = [0u8; PACKET_HEADER_SIZE];
        raw[..8].copy_from_slice(&pts_flags.to_be_bytes());
        raw[8..12].copy_from_slice(&4096u32.to_be_bytes());

        assert_eq!(
            PacketHeader::parse(&raw),
            Ok(PacketHeader::Media(MediaPacketHeader {
                is_config: true,
                is_key_frame: true,
                pts: 123_456,
                len: 4096,
            }))
        );
    }

    #[test]
    fn reject_zero_length_media_packet() {
        let raw = [0u8; PACKET_HEADER_SIZE];
        assert_eq!(
            PacketHeader::parse(&raw),
            Err(ProtocolError::ZeroPacketLength)
        );
    }
}
