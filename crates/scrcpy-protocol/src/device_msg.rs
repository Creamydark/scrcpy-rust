use crate::{ProtocolError, MSG_MAX_SIZE};

/// Messages sent from `scrcpy-server` back to the desktop client over the control socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceMsg {
    Clipboard { text: String },
    AckClipboard { sequence: u64 },
    UhidOutput { id: u16, data: Vec<u8> },
}

impl DeviceMsg {
    /// Attempt to deserialize one device message from the front of `buf`.
    ///
    /// Returns `Ok(None)` when `buf` does not yet contain a complete message,
    /// or `Ok(Some((msg, consumed_bytes)))` on success.
    pub fn deserialize(buf: &[u8]) -> Result<Option<(Self, usize)>, ProtocolError> {
        let Some(&msg_type) = buf.first() else {
            return Ok(None);
        };

        match msg_type {
            0 => {
                // DEVICE_MSG_TYPE_CLIPBOARD: type (1) + len (4) + utf8 bytes
                if buf.len() < 5 {
                    return Ok(None);
                }
                let len = u32::from_be_bytes([buf[1], buf[2], buf[3], buf[4]]) as usize;
                if 5 + len > MSG_MAX_SIZE {
                    return Err(ProtocolError::MessageTooLarge(5 + len));
                }
                if buf.len() < 5 + len {
                    return Ok(None);
                }
                let text = std::str::from_utf8(&buf[5..5 + len])
                    .map_err(|_| ProtocolError::InvalidUtf8)?
                    .to_owned();
                Ok(Some((Self::Clipboard { text }, 5 + len)))
            }
            1 => {
                // DEVICE_MSG_TYPE_ACK_CLIPBOARD: type (1) + sequence (8)
                if buf.len() < 9 {
                    return Ok(None);
                }
                let sequence = u64::from_be_bytes([
                    buf[1], buf[2], buf[3], buf[4], buf[5], buf[6], buf[7], buf[8],
                ]);
                Ok(Some((Self::AckClipboard { sequence }, 9)))
            }
            2 => {
                // DEVICE_MSG_TYPE_UHID_OUTPUT: type (1) + id (2) + size (2) + data
                if buf.len() < 5 {
                    return Ok(None);
                }
                let id = u16::from_be_bytes([buf[1], buf[2]]);
                let size = u16::from_be_bytes([buf[3], buf[4]]) as usize;
                if buf.len() < 5 + size {
                    return Ok(None);
                }
                let data = buf[5..5 + size].to_vec();
                Ok(Some((Self::UhidOutput { id, data }, 5 + size)))
            }
            other => Err(ProtocolError::UnknownDeviceMsgType(other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserialize_clipboard_partial_and_complete() {
        let mut raw = vec![0u8];
        raw.extend_from_slice(&5u32.to_be_bytes());
        raw.extend_from_slice(b"world");

        assert_eq!(DeviceMsg::deserialize(&raw[..4]), Ok(None));
        assert_eq!(DeviceMsg::deserialize(&raw[..7]), Ok(None));
        assert_eq!(
            DeviceMsg::deserialize(&raw),
            Ok(Some((
                DeviceMsg::Clipboard {
                    text: "world".to_string()
                },
                10
            )))
        );
    }

    #[test]
    fn deserialize_ack_clipboard() {
        let mut raw = vec![1u8];
        raw.extend_from_slice(&99u64.to_be_bytes());
        assert_eq!(
            DeviceMsg::deserialize(&raw),
            Ok(Some((DeviceMsg::AckClipboard { sequence: 99 }, 9)))
        );
    }

    #[test]
    fn deserialize_uhid_output() {
        let mut raw = vec![2u8];
        raw.extend_from_slice(&7u16.to_be_bytes());
        raw.extend_from_slice(&3u16.to_be_bytes());
        raw.extend_from_slice(&[0xaa, 0xbb, 0xcc]);
        assert_eq!(
            DeviceMsg::deserialize(&raw),
            Ok(Some((
                DeviceMsg::UhidOutput {
                    id: 7,
                    data: vec![0xaa, 0xbb, 0xcc]
                },
                8
            )))
        );
    }
}
