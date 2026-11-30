use crate::ProtocolError;

/// Codec identifiers transmitted as 4-byte big-endian ASCII tags by `scrcpy-server`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum CodecId {
    H264 = 0x6832_3634, // "h264"
    H265 = 0x6832_3635, // "h265"
    Av1 = 0x0061_7631,  // "\0av1"
    Vp8 = 0x0076_7038,  // "\0vp8"
    Vp9 = 0x0076_7039,  // "\0vp9"
    Opus = 0x6f70_7573, // "opus"
    Aac = 0x0061_6163,  // "\0aac"
    Flac = 0x666c_6163, // "flac"
    Raw = 0x0072_6177,  // "\0raw"
}

impl CodecId {
    /// Parse a big-endian 32-bit codec tag from the stream header.
    pub fn from_be_u32(raw: u32) -> Result<Self, ProtocolError> {
        match raw {
            0x6832_3634 => Ok(Self::H264),
            0x6832_3635 => Ok(Self::H265),
            0x0061_7631 => Ok(Self::Av1),
            0x0076_7038 => Ok(Self::Vp8),
            0x0076_7039 => Ok(Self::Vp9),
            0x6f70_7573 => Ok(Self::Opus),
            0x0061_6163 => Ok(Self::Aac),
            0x666c_6163 => Ok(Self::Flac),
            0x0072_6177 => Ok(Self::Raw),
            other => Err(ProtocolError::UnknownCodecId(other)),
        }
    }

    /// Return the CLI name expected by `scrcpy-server`.
    pub const fn as_server_name(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::H265 => "h265",
            Self::Av1 => "av1",
            Self::Vp8 => "vp8",
            Self::Vp9 => "vp9",
            Self::Opus => "opus",
            Self::Aac => "aac",
            Self::Flac => "flac",
            Self::Raw => "raw",
        }
    }

    /// Whether this codec is a video codec.
    pub const fn is_video(self) -> bool {
        matches!(self, Self::H264 | Self::H265 | Self::Av1 | Self::Vp8 | Self::Vp9)
    }

    /// Whether this codec is an audio codec.
    pub const fn is_audio(self) -> bool {
        !self.is_video()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_codec_ids() {
        let all = [
            CodecId::H264,
            CodecId::H265,
            CodecId::Av1,
            CodecId::Vp8,
            CodecId::Vp9,
            CodecId::Opus,
            CodecId::Aac,
            CodecId::Flac,
            CodecId::Raw,
        ];
        for codec in all {
            assert_eq!(CodecId::from_be_u32(codec as u32), Ok(codec));
        }
        assert_eq!(
            CodecId::from_be_u32(0x1234_5678),
            Err(ProtocolError::UnknownCodecId(0x1234_5678))
        );
    }
}
