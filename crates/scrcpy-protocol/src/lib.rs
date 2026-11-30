//! Wire protocol types, serialization, and deserialization for `scrcpy`.
//!
//! Matches upstream `Genymobile/scrcpy` v5.0.1 (`app/src/control_msg.*`,
//! `app/src/device_msg.*`, `app/src/demuxer.c`, `app/src/coords.h`).

pub mod codec;
pub mod control_msg;
pub mod coords;
pub mod device_msg;
pub mod packet;

pub use codec::CodecId;
pub use control_msg::{
    ControlMsg, CopyKey, POINTER_ID_GENERIC_FINGER, POINTER_ID_MOUSE, POINTER_ID_VIRTUAL_FINGER,
};
pub use coords::{Point, Position, Size};
pub use device_msg::DeviceMsg;
pub use packet::{DeviceInfo, MediaPacketHeader, PacketHeader, SessionPacket};

use thiserror::Error;

/// Maximum serialized size of a control or device message (256 KiB).
pub const MSG_MAX_SIZE: usize = 1 << 18;

/// Errors returned by protocol serialization or deserialization.
#[derive(Debug, Error, PartialEq)]
pub enum ProtocolError {
    #[error("unknown codec id: 0x{0:08x}")]
    UnknownCodecId(u32),

    #[error("unknown device message type: {0}")]
    UnknownDeviceMsgType(u8),

    #[error("invalid packet length: 0")]
    ZeroPacketLength,

    #[error("invalid UTF-8 in device message")]
    InvalidUtf8,

    #[error("UHID report descriptor or input exceeds maximum size ({0} bytes)")]
    UhidTooLarge(usize),

    #[error("device message exceeds maximum size ({0} bytes)")]
    MessageTooLarge(usize),

    #[error("float value {0} out of range [{1}, {2}]")]
    FloatOutOfRange(f32, f32, f32),
}
