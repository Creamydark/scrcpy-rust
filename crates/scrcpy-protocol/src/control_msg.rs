use crate::{Position, ProtocolError, MSG_MAX_SIZE};

pub const INJECT_TEXT_MAX_LENGTH: usize = 300;
/// `MSG_MAX_SIZE - (type: 1 + sequence: 8 + paste: 1 + length: 4)`
pub const CLIPBOARD_TEXT_MAX_LENGTH: usize = MSG_MAX_SIZE - 14;
pub const SCAN_FILE_PATH_MAX_LENGTH: usize = 256;
pub const UHID_NAME_MAX_LENGTH: usize = 127;
pub const UHID_MAX_SIZE: usize = 2048;

pub const POINTER_ID_MOUSE: u64 = u64::MAX;
pub const POINTER_ID_GENERIC_FINGER: u64 = u64::MAX - 1;
pub const POINTER_ID_VIRTUAL_FINGER: u64 = u64::MAX - 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CopyKey {
    None = 0,
    Copy = 1,
    Cut = 2,
}

/// Control messages sent from the desktop client to `scrcpy-server`.
#[derive(Debug, Clone, PartialEq)]
pub enum ControlMsg {
    InjectKeycode {
        action: u8,
        keycode: u32,
        repeat: u32,
        metastate: u32,
    },
    InjectText {
        text: String,
    },
    InjectTouchEvent {
        action: u8,
        action_button: u32,
        buttons: u32,
        pointer_id: u64,
        position: Position,
        pressure: f32,
    },
    InjectScrollEvent {
        position: Position,
        hscroll: f32,
        vscroll: f32,
        buttons: u32,
    },
    BackOrScreenOn {
        action: u8,
    },
    ExpandNotificationPanel,
    ExpandSettingsPanel,
    CollapsePanels,
    GetClipboard {
        copy_key: CopyKey,
    },
    SetClipboard {
        sequence: u64,
        text: String,
        paste: bool,
    },
    SetDisplayPower {
        on: bool,
    },
    RotateDevice,
    UhidCreate {
        id: u16,
        vendor_id: u16,
        product_id: u16,
        name: String,
        report_desc: Vec<u8>,
    },
    UhidInput {
        id: u16,
        data: Vec<u8>,
    },
    UhidDestroy {
        id: u16,
    },
    OpenHardKeyboardSettings,
    StartApp {
        name: String,
    },
    ResetVideo,
    CameraSetTorch {
        on: bool,
    },
    CameraZoomIn,
    CameraZoomOut,
    ResizeDisplay {
        width: u16,
        height: u16,
    },
    ScanFile {
        path: String,
    },
}

impl ControlMsg {
    /// Wire type tag (`enum sc_control_msg_type` in `control_msg.h`).
    pub const fn msg_type(&self) -> u8 {
        match self {
            Self::InjectKeycode { .. } => 0,
            Self::InjectText { .. } => 1,
            Self::InjectTouchEvent { .. } => 2,
            Self::InjectScrollEvent { .. } => 3,
            Self::BackOrScreenOn { .. } => 4,
            Self::ExpandNotificationPanel => 5,
            Self::ExpandSettingsPanel => 6,
            Self::CollapsePanels => 7,
            Self::GetClipboard { .. } => 8,
            Self::SetClipboard { .. } => 9,
            Self::SetDisplayPower { .. } => 10,
            Self::RotateDevice => 11,
            Self::UhidCreate { .. } => 12,
            Self::UhidInput { .. } => 13,
            Self::UhidDestroy { .. } => 14,
            Self::OpenHardKeyboardSettings => 15,
            Self::StartApp { .. } => 16,
            Self::ResetVideo => 17,
            Self::CameraSetTorch { .. } => 18,
            Self::CameraZoomIn => 19,
            Self::CameraZoomOut => 20,
            Self::ResizeDisplay { .. } => 21,
            Self::ScanFile { .. } => 22,
        }
    }

    /// Whether the message can safely be dropped if the control queue is full.
    pub const fn is_droppable(&self) -> bool {
        matches!(
            self,
            Self::InjectScrollEvent { .. } | Self::ResizeDisplay { .. }
        )
    }

    /// Serialize this control message into `buf` using big-endian wire encoding.
    pub fn serialize(&self, buf: &mut Vec<u8>) -> Result<(), ProtocolError> {
        buf.push(self.msg_type());
        match self {
            Self::InjectKeycode {
                action,
                keycode,
                repeat,
                metastate,
            } => {
                buf.push(*action);
                buf.extend_from_slice(&keycode.to_be_bytes());
                buf.extend_from_slice(&repeat.to_be_bytes());
                buf.extend_from_slice(&metastate.to_be_bytes());
            }
            Self::InjectText { text } => {
                write_str_u32(buf, text, INJECT_TEXT_MAX_LENGTH);
            }
            Self::InjectTouchEvent {
                action,
                action_button,
                buttons,
                pointer_id,
                position,
                pressure,
            } => {
                buf.push(*action);
                buf.extend_from_slice(&pointer_id.to_be_bytes());
                position.write_be(buf);
                let p = float_to_u16fp(*pressure)?;
                buf.extend_from_slice(&p.to_be_bytes());
                buf.extend_from_slice(&action_button.to_be_bytes());
                buf.extend_from_slice(&buttons.to_be_bytes());
            }
            Self::InjectScrollEvent {
                position,
                hscroll,
                vscroll,
                buttons,
            } => {
                position.write_be(buf);
                let h_norm = (*hscroll / 16.0).clamp(-1.0, 1.0);
                let v_norm = (*vscroll / 16.0).clamp(-1.0, 1.0);
                let h = float_to_i16fp(h_norm)?;
                let v = float_to_i16fp(v_norm)?;
                buf.extend_from_slice(&h.to_be_bytes());
                buf.extend_from_slice(&v.to_be_bytes());
                buf.extend_from_slice(&buttons.to_be_bytes());
            }
            Self::BackOrScreenOn { action } => {
                buf.push(*action);
            }
            Self::GetClipboard { copy_key } => {
                buf.push(*copy_key as u8);
            }
            Self::SetClipboard {
                sequence,
                text,
                paste,
            } => {
                buf.extend_from_slice(&sequence.to_be_bytes());
                buf.push(u8::from(*paste));
                write_str_u32(buf, text, CLIPBOARD_TEXT_MAX_LENGTH);
            }
            Self::SetDisplayPower { on } | Self::CameraSetTorch { on } => {
                buf.push(u8::from(*on));
            }
            Self::UhidCreate {
                id,
                vendor_id,
                product_id,
                name,
                report_desc,
            } => {
                if report_desc.len() > UHID_MAX_SIZE {
                    return Err(ProtocolError::UhidTooLarge(report_desc.len()));
                }
                buf.extend_from_slice(&id.to_be_bytes());
                buf.extend_from_slice(&vendor_id.to_be_bytes());
                buf.extend_from_slice(&product_id.to_be_bytes());
                write_str_u8(buf, name, UHID_NAME_MAX_LENGTH);
                buf.extend_from_slice(&(report_desc.len() as u16).to_be_bytes());
                buf.extend_from_slice(report_desc);
            }
            Self::UhidInput { id, data } => {
                if data.len() > UHID_MAX_SIZE {
                    return Err(ProtocolError::UhidTooLarge(data.len()));
                }
                buf.extend_from_slice(&id.to_be_bytes());
                buf.extend_from_slice(&(data.len() as u16).to_be_bytes());
                buf.extend_from_slice(data);
            }
            Self::UhidDestroy { id } => {
                buf.extend_from_slice(&id.to_be_bytes());
            }
            Self::StartApp { name } => {
                write_str_u8(buf, name, 255);
            }
            Self::ResizeDisplay { width, height } => {
                buf.extend_from_slice(&width.to_be_bytes());
                buf.extend_from_slice(&height.to_be_bytes());
            }
            Self::ScanFile { path } => {
                write_str_u32(buf, path, SCAN_FILE_PATH_MAX_LENGTH);
            }
            Self::ExpandNotificationPanel
            | Self::ExpandSettingsPanel
            | Self::CollapsePanels
            | Self::RotateDevice
            | Self::OpenHardKeyboardSettings
            | Self::ResetVideo
            | Self::CameraZoomIn
            | Self::CameraZoomOut => {}
        }
        Ok(())
    }
}

/// Truncate `s` to at most `max_len` bytes on a valid UTF-8 code-point boundary.
fn utf8_truncate(s: &str, max_len: usize) -> &str {
    if s.len() <= max_len {
        return s;
    }
    let mut idx = max_len;
    while !s.is_char_boundary(idx) {
        idx -= 1;
    }
    &s[..idx]
}

fn write_str_u32(buf: &mut Vec<u8>, s: &str, max_len: usize) {
    let slice = utf8_truncate(s, max_len).as_bytes();
    buf.extend_from_slice(&(slice.len() as u32).to_be_bytes());
    buf.extend_from_slice(slice);
}

fn write_str_u8(buf: &mut Vec<u8>, s: &str, max_len: usize) {
    let clamped = max_len.min(u8::MAX as usize);
    let slice = utf8_truncate(s, clamped).as_bytes();
    buf.push(slice.len() as u8);
    buf.extend_from_slice(slice);
}

/// Convert a float in `[0.0, 1.0]` to unsigned 16-bit fixed-point (`sc_float_to_u16fp`).
pub fn float_to_u16fp(f: f32) -> Result<u16, ProtocolError> {
    if !(0.0..=1.0).contains(&f) {
        return Err(ProtocolError::FloatOutOfRange(f, 0.0, 1.0));
    }
    let u = (f * 65536.0) as u32;
    Ok(u.min(0xffff) as u16)
}

/// Convert a float in `[-1.0, 1.0]` to signed 16-bit fixed-point (`sc_float_to_i16fp`).
pub fn float_to_i16fp(f: f32) -> Result<i16, ProtocolError> {
    if !(-1.0..=1.0).contains(&f) {
        return Err(ProtocolError::FloatOutOfRange(f, -1.0, 1.0));
    }
    let i = (f * 32768.0) as i32;
    Ok(i.clamp(i16::MIN as i32, i16::MAX as i32) as i16)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Point, Size};

    #[test]
    fn serialize_inject_keycode() {
        let msg = ControlMsg::InjectKeycode {
            action: 0,
            keycode: 26,
            repeat: 1,
            metastate: 0x1000,
        };
        let mut buf = Vec::new();
        msg.serialize(&mut buf).unwrap();
        assert_eq!(buf.len(), 14);
        assert_eq!(buf[0], 0);
        assert_eq!(buf[1], 0);
        assert_eq!(&buf[2..6], &26u32.to_be_bytes());
        assert_eq!(&buf[6..10], &1u32.to_be_bytes());
        assert_eq!(&buf[10..14], &0x1000u32.to_be_bytes());
    }

    #[test]
    fn serialize_inject_touch_event() {
        let msg = ControlMsg::InjectTouchEvent {
            action: 0,
            action_button: 1,
            buttons: 1,
            pointer_id: POINTER_ID_MOUSE,
            position: Position {
                screen_size: Size {
                    width: 1080,
                    height: 2400,
                },
                point: Point { x: 540, y: 1200 },
            },
            pressure: 1.0,
        };
        let mut buf = Vec::new();
        msg.serialize(&mut buf).unwrap();
        assert_eq!(buf.len(), 32);
        assert_eq!(buf[0], 2);
        assert_eq!(&buf[2..10], &u64::MAX.to_be_bytes());
        assert_eq!(&buf[22..24], &0xffffu16.to_be_bytes());
    }

    #[test]
    fn serialize_set_clipboard() {
        let msg = ControlMsg::SetClipboard {
            sequence: 42,
            text: "hello".to_string(),
            paste: true,
        };
        let mut buf = Vec::new();
        msg.serialize(&mut buf).unwrap();
        assert_eq!(buf[0], 9);
        assert_eq!(&buf[1..9], &42u64.to_be_bytes());
        assert_eq!(buf[9], 1);
        assert_eq!(&buf[10..14], &5u32.to_be_bytes());
        assert_eq!(&buf[14..], b"hello");
    }

    #[test]
    fn utf8_truncation_respects_char_boundary() {
        // 'é' is 2 bytes in UTF-8; "aé" is 3 bytes. Truncating to 2 bytes must yield "a".
        assert_eq!(utf8_truncate("aé", 2), "a");
        assert_eq!(utf8_truncate("aé", 3), "aé");
    }
}
