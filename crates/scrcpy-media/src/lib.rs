//! Media demuxing, decoding, and recording abstractions.

pub mod recorder;

use std::io::Read;

use scrcpy_protocol::packet::PACKET_HEADER_SIZE;
use scrcpy_protocol::{CodecId, MediaPacketHeader, PacketHeader, ProtocolError, SessionPacket};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MediaError {
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("decoder error: {0}")]
    Decoder(String),
}

/// Decoded video frame in YUV420P planar memory.
#[derive(Debug, Clone)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub pts: u64,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    pub y_stride: usize,
    pub u_stride: usize,
    pub v_stride: usize,
}

impl VideoFrame {
    /// Convert this YUV420P frame into packed `0x00RRGGBB` pixels for software blitting.
    pub fn to_xrgb8888(&self, out: &mut Vec<u32>) {
        let w = self.width as usize;
        let h = self.height as usize;
        out.resize(w * h, 0);

        for row in 0..h {
            let y_row = &self.y[row * self.y_stride..];
            let u_row = &self.u[(row / 2) * self.u_stride..];
            let v_row = &self.v[(row / 2) * self.v_stride..];
            let dst_row = &mut out[row * w..(row + 1) * w];

            for col in 0..w {
                let y = y_row[col] as i32 - 16;
                let u = u_row[col / 2] as i32 - 128;
                let v = v_row[col / 2] as i32 - 128;

                let c = 298 * y;
                let r = ((c + 409 * v + 128) >> 8).clamp(0, 255) as u32;
                let g = ((c - 100 * u - 208 * v + 128) >> 8).clamp(0, 255) as u32;
                let b = ((c + 516 * u + 128) >> 8).clamp(0, 255) as u32;

                dst_row[col] = (r << 16) | (g << 8) | b;
            }
        }
    }

    /// Convert this YUV420P frame into tightly packed `RGBA` bytes (4 bytes per pixel).
    pub fn to_rgba8(&self, out: &mut Vec<u8>) {
        let w = self.width as usize;
        let h = self.height as usize;
        out.resize(w * h * 4, 255);

        for row in 0..h {
            let y_row = &self.y[row * self.y_stride..];
            let u_row = &self.u[(row / 2) * self.u_stride..];
            let v_row = &self.v[(row / 2) * self.v_stride..];
            let dst_row = &mut out[row * w * 4..(row + 1) * w * 4];

            for col in 0..w {
                let y = y_row[col] as i32 - 16;
                let u = u_row[col / 2] as i32 - 128;
                let v = v_row[col / 2] as i32 - 128;

                let c = 298 * y;
                let r = ((c + 409 * v + 128) >> 8).clamp(0, 255) as u8;
                let g = ((c - 100 * u - 208 * v + 128) >> 8).clamp(0, 255) as u8;
                let b = ((c + 516 * u + 128) >> 8).clamp(0, 255) as u8;

                let idx = col * 4;
                dst_row[idx] = r;
                dst_row[idx + 1] = g;
                dst_row[idx + 2] = b;
                dst_row[idx + 3] = 255;
            }
        }
    }

    /// Convert to `0x00RRGGBB` and bilinearly scale to `(dst_w, dst_h)` when sizes differ.
    pub fn to_xrgb8888_scaled(
        &self,
        dst_w: usize,
        dst_h: usize,
        scratch: &mut Vec<u32>,
        out: &mut Vec<u32>,
    ) {
        let src_w = self.width as usize;
        let src_h = self.height as usize;
        if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
            out.clear();
            return;
        }
        if dst_w == src_w && dst_h == src_h {
            self.to_xrgb8888(out);
            return;
        }

        self.to_xrgb8888(scratch);
        out.resize(dst_w * dst_h, 0);

        let x_ratio = ((src_w as u64) << 16) / (dst_w as u64);
        let y_ratio = ((src_h as u64) << 16) / (dst_h as u64);

        for dy in 0..dst_h {
            let sy_fp = (dy as u64) * y_ratio;
            let y0 = (sy_fp >> 16) as usize;
            let y1 = (y0 + 1).min(src_h - 1);
            let fy = ((sy_fp & 0xffff) >> 8) as u32;
            let inv_fy = 256 - fy;

            let row0 = &scratch[y0 * src_w..];
            let row1 = &scratch[y1 * src_w..];
            let dst_row = &mut out[dy * dst_w..(dy + 1) * dst_w];

            for dx in 0..dst_w {
                let sx_fp = (dx as u64) * x_ratio;
                let x0 = (sx_fp >> 16) as usize;
                let x1 = (x0 + 1).min(src_w - 1);
                let fx = ((sx_fp & 0xffff) >> 8) as u32;
                let inv_fx = 256 - fx;

                let p00 = row0[x0];
                let p10 = row0[x1];
                let p01 = row1[x0];
                let p11 = row1[x1];

                let w00 = inv_fx * inv_fy;
                let w10 = fx * inv_fy;
                let w01 = inv_fx * fy;
                let w11 = fx * fy;

                let r = (((p00 >> 16) & 0xff) * w00
                    + ((p10 >> 16) & 0xff) * w10
                    + ((p01 >> 16) & 0xff) * w01
                    + ((p11 >> 16) & 0xff) * w11)
                    >> 16;
                let g = (((p00 >> 8) & 0xff) * w00
                    + ((p10 >> 8) & 0xff) * w10
                    + ((p01 >> 8) & 0xff) * w01
                    + ((p11 >> 8) & 0xff) * w11)
                    >> 16;
                let b = ((p00 & 0xff) * w00
                    + (p10 & 0xff) * w10
                    + (p01 & 0xff) * w01
                    + (p11 & 0xff) * w11)
                    >> 16;

                dst_row[dx] = (r << 16) | (g << 8) | b;
            }
        }
    }
}

/// Decoded interleaved PCM audio samples.
#[derive(Debug, Clone)]
pub struct AudioSamples {
    pub sample_rate: u32,
    pub channels: u16,
    pub pts: u64,
    pub pcm_i16: Vec<i16>,
}

/// A demuxed item from a `scrcpy` video or audio socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DemuxedItem {
    Session(SessionPacket),
    Media {
        header: MediaPacketHeader,
        payload: Vec<u8>,
    },
}

/// Reads `scrcpy` codec headers and framed packets from any `Read` stream.
pub struct StreamDemuxer<R: Read> {
    reader: R,
    codec_id: CodecId,
}

impl<R: Read> StreamDemuxer<R> {
    /// Read the initial 4-byte big-endian codec ID from `reader` and construct a demuxer.
    pub fn connect(mut reader: R) -> Result<Self, MediaError> {
        let mut raw = [0u8; 4];
        reader.read_exact(&mut raw)?;
        let codec_id = CodecId::from_be_u32(u32::from_be_bytes(raw))?;
        Ok(Self { reader, codec_id })
    }

    pub const fn codec_id(&self) -> CodecId {
        self.codec_id
    }

    /// Read the next session or media packet from the stream.
    pub fn next_item(&mut self) -> Result<DemuxedItem, MediaError> {
        let mut header_buf = [0u8; PACKET_HEADER_SIZE];
        self.reader.read_exact(&mut header_buf)?;
        match PacketHeader::parse(&header_buf)? {
            PacketHeader::Session(session) => Ok(DemuxedItem::Session(session)),
            PacketHeader::Media(header) => {
                let mut payload = vec![0u8; header.len as usize];
                self.reader.read_exact(&mut payload)?;
                Ok(DemuxedItem::Media { header, payload })
            }
        }
    }
}

/// Trait for video decoders (e.g. OpenH264, FFmpeg `libavcodec`).
pub trait VideoDecoder {
    fn decode(
        &mut self,
        header: &MediaPacketHeader,
        payload: &[u8],
    ) -> Result<Vec<VideoFrame>, MediaError>;
}

/// Trait for audio decoders.
pub trait AudioDecoder {
    fn decode(
        &mut self,
        header: &MediaPacketHeader,
        payload: &[u8],
    ) -> Result<Vec<AudioSamples>, MediaError>;
}

#[cfg(feature = "openh264")]
pub mod h264 {
    use super::*;
    use openh264::decoder::Decoder;
    use openh264::formats::YUVSource;

    /// Software H.264 decoder backed by Cisco OpenH264.
    pub struct OpenH264Decoder {
        inner: Decoder,
    }

    impl OpenH264Decoder {
        pub fn new() -> Result<Self, MediaError> {
            let inner = Decoder::new().map_err(|e| MediaError::Decoder(e.to_string()))?;
            Ok(Self { inner })
        }
    }

    impl VideoDecoder for OpenH264Decoder {
        fn decode(
            &mut self,
            header: &MediaPacketHeader,
            payload: &[u8],
        ) -> Result<Vec<VideoFrame>, MediaError> {
            let maybe_yuv = self
                .inner
                .decode(payload)
                .map_err(|e| MediaError::Decoder(e.to_string()))?;

            let Some(yuv) = maybe_yuv else {
                return Ok(Vec::new());
            };

            let (w, h) = yuv.dimensions();
            let (y_stride, u_stride, v_stride) = yuv.strides();
            let frame = VideoFrame {
                width: w as u32,
                height: h as u32,
                pts: header.pts,
                y: yuv.y().to_vec(),
                u: yuv.u().to_vec(),
                v: yuv.v().to_vec(),
                y_stride,
                u_stride,
                v_stride,
            };
            Ok(vec![frame])
        }
    }
}

#[cfg(feature = "aac")]
pub mod aac {
    use super::*;
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::{CodecParameters, Decoder, DecoderOptions, CODEC_TYPE_AAC};
    use symphonia::core::formats::Packet;

    /// Pure-Rust AAC-LC audio decoder backed by `symphonia`.
    pub struct AacDecoder {
        decoder: Option<Box<dyn Decoder>>,
        sample_buf: Option<SampleBuffer<i16>>,
    }

    impl AacDecoder {
        pub fn new() -> Self {
            Self {
                decoder: None,
                sample_buf: None,
            }
        }
    }

    impl Default for AacDecoder {
        fn default() -> Self {
            Self::new()
        }
    }

    impl AudioDecoder for AacDecoder {
        fn decode(
            &mut self,
            header: &MediaPacketHeader,
            payload: &[u8],
        ) -> Result<Vec<AudioSamples>, MediaError> {
            if header.is_config {
                let mut params = CodecParameters::new();
                params
                    .for_codec(CODEC_TYPE_AAC)
                    .with_extra_data(payload.to_vec().into_boxed_slice());
                let dec = symphonia::default::get_codecs()
                    .make(&params, &DecoderOptions::default())
                    .map_err(|e| MediaError::Decoder(e.to_string()))?;
                self.decoder = Some(dec);
                self.sample_buf = None;
                return Ok(Vec::new());
            }

            let Some(dec) = &mut self.decoder else {
                return Ok(Vec::new());
            };

            let pkt = Packet::new_from_slice(0, header.pts, 0, payload);
            let decoded = dec
                .decode(&pkt)
                .map_err(|e| MediaError::Decoder(e.to_string()))?;

            let spec = *decoded.spec();
            let duration = decoded.capacity() as u64;
            let buf = self
                .sample_buf
                .get_or_insert_with(|| SampleBuffer::<i16>::new(duration, spec));
            if buf.capacity() < decoded.frames() * spec.channels.count() {
                *buf = SampleBuffer::<i16>::new(duration, spec);
            }
            buf.copy_interleaved_ref(decoded);

            Ok(vec![AudioSamples {
                sample_rate: spec.rate,
                channels: spec.channels.count() as u16,
                pts: header.pts,
                pcm_i16: buf.samples().to_vec(),
            }])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scrcpy_protocol::packet::PACKET_FLAG_KEY_FRAME;
    use std::io::Cursor;

    #[test]
    fn demux_codec_and_media_packet() {
        let mut stream = Vec::new();
        stream.extend_from_slice(&(CodecId::H264 as u32).to_be_bytes());
        let pts_flags = PACKET_FLAG_KEY_FRAME | 500u64;
        stream.extend_from_slice(&pts_flags.to_be_bytes());
        stream.extend_from_slice(&3u32.to_be_bytes());
        stream.extend_from_slice(&[0x00, 0x00, 0x01]);

        let mut demuxer = StreamDemuxer::connect(Cursor::new(stream)).unwrap();
        assert_eq!(demuxer.codec_id(), CodecId::H264);

        let item = demuxer.next_item().unwrap();
        assert_eq!(
            item,
            DemuxedItem::Media {
                header: MediaPacketHeader {
                    is_config: false,
                    is_key_frame: true,
                    pts: 500,
                    len: 3,
                },
                payload: vec![0x00, 0x00, 0x01],
            }
        );
    }
}
