//! Zero-transcode Matroska (`.mkv`) muxer for `scrcpy` H.264 + raw PCM streams.

use std::io::{self, Write};

use scrcpy_protocol::MediaPacketHeader;

/// Writes incoming `scrcpy` H.264 video (and optional raw PCM audio) packets
/// directly into a Matroska (`.mkv`) container without re-encoding.
pub struct MkvRecorder<W: Write> {
    writer: W,
    width: u32,
    height: u32,
    has_audio: bool,
    header_written: bool,
    base_pts_us: Option<u64>,
    cluster_timecode_ms: u64,
    in_cluster: bool,
}

impl<W: Write> MkvRecorder<W> {
    pub fn new(writer: W, width: u32, height: u32, has_audio: bool) -> Self {
        Self {
            writer,
            width: width.max(1),
            height: height.max(1),
            has_audio,
            header_written: false,
            base_pts_us: None,
            cluster_timecode_ms: 0,
            in_cluster: false,
        }
    }

    pub fn update_dimensions(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.width = width;
            self.height = height;
        }
    }

    /// Write an H.264 video packet (`is_config` initializes the MKV header & CodecPrivate).
    pub fn write_video(&mut self, header: &MediaPacketHeader, payload: &[u8]) -> io::Result<()> {
        if header.is_config {
            if !self.header_written {
                let avcc = annexb_to_avcc_config(payload);
                self.write_mkv_header(&avcc)?;
                self.header_written = true;
            }
            return Ok(());
        }

        if !self.header_written {
            // Wait for SPS/PPS config packet before writing video frames.
            return Ok(());
        }

        let avcc_frame = annexb_to_avcc_sample(payload);
        if avcc_frame.is_empty() {
            return Ok(());
        }

        let pts_ms = self.relative_ms(header.pts);
        self.ensure_cluster(pts_ms, header.is_key_frame)?;
        let rel_ms = (pts_ms.saturating_sub(self.cluster_timecode_ms)) as i16;
        let flags = if header.is_key_frame { 0x80 } else { 0x00 };
        self.write_simple_block(1, rel_ms, flags, &avcc_frame)
    }

    /// Write a raw 48 kHz stereo `PCM_S16LE` audio packet.
    pub fn write_audio(&mut self, header: &MediaPacketHeader, payload: &[u8]) -> io::Result<()> {
        if !self.has_audio || !self.header_written || header.is_config || payload.is_empty() {
            return Ok(());
        }
        let pts_ms = self.relative_ms(header.pts);
        self.ensure_cluster(pts_ms, false)?;
        let rel_ms = (pts_ms.saturating_sub(self.cluster_timecode_ms)) as i16;
        self.write_simple_block(2, rel_ms, 0x80, payload)
    }

    pub fn finish(&mut self) -> io::Result<()> {
        self.writer.flush()
    }

    fn relative_ms(&mut self, pts_us: u64) -> u64 {
        let base = *self.base_pts_us.get_or_insert(pts_us);
        pts_us.saturating_sub(base) / 1000
    }

    fn ensure_cluster(&mut self, pts_ms: u64, is_key_frame: bool) -> io::Result<()> {
        let diff = pts_ms.saturating_sub(self.cluster_timecode_ms);
        if !self.in_cluster || diff > 30_000 || (is_key_frame && diff > 2_000) {
            self.cluster_timecode_ms = pts_ms;
            self.in_cluster = true;

            let mut timecode_el = Vec::new();
            ebml_uint_el(&mut timecode_el, 0xE7, pts_ms);
            // Unknown-size Cluster (0x01FFFFFFFFFFFFFF) so streaming doesn't need back-patching.
            self.writer.write_all(&[0x1F, 0x43, 0xB6, 0x75])?;
            self.writer
                .write_all(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF])?;
            self.writer.write_all(&timecode_el)?;
        }
        Ok(())
    }

    fn write_simple_block(
        &mut self,
        track_num: u8,
        rel_time_ms: i16,
        flags: u8,
        data: &[u8],
    ) -> io::Result<()> {
        let block_len = 4 + data.len();
        self.writer.write_all(&[0xA3])?; // SimpleBlock ID
        write_ebml_vint(&mut self.writer, block_len as u64)?;
        self.writer.write_all(&[0x80 | track_num])?;
        self.writer.write_all(&rel_time_ms.to_be_bytes())?;
        self.writer.write_all(&[flags])?;
        self.writer.write_all(data)
    }

    fn write_mkv_header(&mut self, avcc: &[u8]) -> io::Result<()> {
        // EBML Header
        let mut ebml = Vec::new();
        ebml_uint_el(&mut ebml, 0x4286, 1); // EBMLVersion
        ebml_uint_el(&mut ebml, 0x42F7, 1); // EBMLReadVersion
        ebml_uint_el(&mut ebml, 0x42F2, 4); // EBMLMaxIDLength
        ebml_uint_el(&mut ebml, 0x42F3, 8); // EBMLMaxSizeLength
        ebml_str_el(&mut ebml, 0x4282, b"matroska"); // DocType
        ebml_uint_el(&mut ebml, 0x4287, 4); // DocTypeVersion
        ebml_uint_el(&mut ebml, 0x4285, 2); // DocTypeReadVersion
        write_ebml_master(&mut self.writer, 0x1A45_DFA3, &ebml)?;

        // Unknown-size Segment
        self.writer.write_all(&[0x18, 0x53, 0x80, 0x67])?;
        self.writer
            .write_all(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF])?;

        // Segment Info (TimecodeScale = 1_000_000 ns = 1 ms)
        let mut info = Vec::new();
        ebml_uint_el(&mut info, 0x2AD7B1, 1_000_000);
        ebml_str_el(&mut info, 0x4D80, b"scrcpy-rust");
        ebml_str_el(&mut info, 0x5741, b"scrcpy-rust");
        write_ebml_master(&mut self.writer, 0x1549_A966, &info)?;

        // Tracks
        let mut tracks = Vec::new();

        // Track 1: Video (H.264 / V_MPEG4/ISO/AVC)
        let mut video_info = Vec::new();
        ebml_uint_el(&mut video_info, 0xB0, self.width as u64);
        ebml_uint_el(&mut video_info, 0xBA, self.height as u64);

        let mut v_entry = Vec::new();
        ebml_uint_el(&mut v_entry, 0xD7, 1); // TrackNumber
        ebml_uint_el(&mut v_entry, 0x73C5, 1); // TrackUID
        ebml_uint_el(&mut v_entry, 0x83, 1); // TrackType: video
        ebml_str_el(&mut v_entry, 0x86, b"V_MPEG4/ISO/AVC");
        if !avcc.is_empty() {
            ebml_bin_el(&mut v_entry, 0x63A2, avcc); // CodecPrivate
        }
        write_ebml_master(&mut v_entry, 0xE0, &video_info)?;
        write_ebml_master(&mut tracks, 0xAE, &v_entry)?;

        // Track 2: Audio (PCM_S16LE)
        if self.has_audio {
            let mut audio_info = Vec::new();
            ebml_f64_el(&mut audio_info, 0xB5, 48_000.0);
            ebml_uint_el(&mut audio_info, 0x9F, 2); // Channels
            ebml_uint_el(&mut audio_info, 0x6264, 16); // BitDepth

            let mut a_entry = Vec::new();
            ebml_uint_el(&mut a_entry, 0xD7, 2); // TrackNumber
            ebml_uint_el(&mut a_entry, 0x73C5, 2); // TrackUID
            ebml_uint_el(&mut a_entry, 0x83, 2); // TrackType: audio
            ebml_str_el(&mut a_entry, 0x86, b"A_PCM/INT/LIT");
            write_ebml_master(&mut a_entry, 0xE1, &audio_info)?;
            write_ebml_master(&mut tracks, 0xAE, &a_entry)?;
        }

        write_ebml_master(&mut self.writer, 0x1654_AE6B, &tracks)?;
        Ok(())
    }
}

fn split_annexb_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut nals = Vec::new();
    let mut i = 0;
    let mut start: Option<usize> = None;
    while i < data.len() {
        let sc_len = if i + 3 < data.len() && data[i..i + 4] == [0, 0, 0, 1] {
            4
        } else if i + 2 < data.len() && data[i..i + 3] == [0, 0, 1] {
            3
        } else {
            0
        };
        if sc_len > 0 {
            if let Some(s) = start {
                if i > s {
                    nals.push(&data[s..i]);
                }
            }
            i += sc_len;
            start = Some(i);
        } else {
            i += 1;
        }
    }
    if let Some(s) = start {
        if s < data.len() {
            nals.push(&data[s..]);
        }
    }
    nals
}

fn annexb_to_avcc_config(config_payload: &[u8]) -> Vec<u8> {
    let nals = split_annexb_nals(config_payload);
    let mut sps_list = Vec::new();
    let mut pps_list = Vec::new();
    for nal in nals {
        if nal.is_empty() {
            continue;
        }
        match nal[0] & 0x1F {
            7 => sps_list.push(nal),
            8 => pps_list.push(nal),
            _ => {}
        }
    }
    let Some(first_sps) = sps_list.first() else {
        return Vec::new();
    };
    let profile = first_sps.get(1).copied().unwrap_or(0x42);
    let compat = first_sps.get(2).copied().unwrap_or(0x00);
    let level = first_sps.get(3).copied().unwrap_or(0x1E);

    let mut out = Vec::new();
    out.push(1); // configurationVersion
    out.push(profile);
    out.push(compat);
    out.push(level);
    out.push(0xFF); // 4-byte lengthSizeMinusOne (3) | reserved
    out.push(0xE0 | (sps_list.len().min(31) as u8));
    for sps in sps_list.iter().take(31) {
        out.extend_from_slice(&(sps.len() as u16).to_be_bytes());
        out.extend_from_slice(sps);
    }
    out.push(pps_list.len().min(255) as u8);
    for pps in pps_list.iter().take(255) {
        out.extend_from_slice(&(pps.len() as u16).to_be_bytes());
        out.extend_from_slice(pps);
    }
    out
}

fn annexb_to_avcc_sample(payload: &[u8]) -> Vec<u8> {
    let nals = split_annexb_nals(payload);
    let mut out = Vec::with_capacity(payload.len() + 16);
    for nal in nals {
        if nal.is_empty() {
            continue;
        }
        out.extend_from_slice(&(nal.len() as u32).to_be_bytes());
        out.extend_from_slice(nal);
    }
    out
}

fn write_ebml_id<W: Write>(w: &mut W, id: u32) -> io::Result<()> {
    let bytes = id.to_be_bytes();
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(3);
    w.write_all(&bytes[start..])
}

fn write_ebml_vint<W: Write>(w: &mut W, val: u64) -> io::Result<()> {
    if val < 0x7F {
        w.write_all(&[0x80 | (val as u8)])
    } else if val < 0x3FFF {
        let v = 0x4000 | (val as u16);
        w.write_all(&v.to_be_bytes())
    } else if val < 0x1F_FFFF {
        let v = 0x20_0000 | (val as u32);
        w.write_all(&v.to_be_bytes()[1..])
    } else {
        let v = 0x1000_0000 | (val as u32);
        w.write_all(&v.to_be_bytes())
    }
}

fn write_ebml_master<W: Write>(w: &mut W, id: u32, body: &[u8]) -> io::Result<()> {
    write_ebml_id(w, id)?;
    write_ebml_vint(w, body.len() as u64)?;
    w.write_all(body)
}

fn ebml_uint_el(out: &mut Vec<u8>, id: u32, val: u64) {
    let _ = write_ebml_id(out, id);
    let bytes = val.to_be_bytes();
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(7);
    let slice = &bytes[start..];
    let _ = write_ebml_vint(out, slice.len() as u64);
    out.extend_from_slice(slice);
}

fn ebml_str_el(out: &mut Vec<u8>, id: u32, s: &[u8]) {
    let _ = write_ebml_id(out, id);
    let _ = write_ebml_vint(out, s.len() as u64);
    out.extend_from_slice(s);
}

fn ebml_bin_el(out: &mut Vec<u8>, id: u32, data: &[u8]) {
    let _ = write_ebml_id(out, id);
    let _ = write_ebml_vint(out, data.len() as u64);
    out.extend_from_slice(data);
}

fn ebml_f64_el(out: &mut Vec<u8>, id: u32, val: f64) {
    let _ = write_ebml_id(out, id);
    let _ = write_ebml_vint(out, 8);
    out.extend_from_slice(&val.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mkv_recorder_writes_valid_ebml_and_cluster() {
        let mut buf = Vec::new();
        let mut rec = MkvRecorder::new(&mut buf, 1080, 2400, true);

        // Annex-B SPS + PPS config packet
        let config_hdr = MediaPacketHeader {
            is_config: true,
            is_key_frame: false,
            pts: 0,
            len: 0,
        };
        let sps_pps = [
            0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1E, // SPS
            0, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80, // PPS
        ];
        rec.write_video(&config_hdr, &sps_pps).unwrap();

        // Keyframe IDR packet
        let idr_hdr = MediaPacketHeader {
            is_config: false,
            is_key_frame: true,
            pts: 10_000,
            len: 0,
        };
        let idr = [0, 0, 0, 1, 0x65, 0x88, 0x84, 0x21];
        rec.write_video(&idr_hdr, &idr).unwrap();

        // Audio packet
        let aud_hdr = MediaPacketHeader {
            is_config: false,
            is_key_frame: false,
            pts: 20_000,
            len: 4,
        };
        rec.write_audio(&aud_hdr, &[1, 0, 2, 0]).unwrap();
        rec.finish().unwrap();

        // Starts with EBML magic 0x1A45DFA3 and contains matroska + Cluster (0x1F43B675)
        assert_eq!(&buf[..4], &[0x1A, 0x45, 0xDF, 0xA3]);
        assert!(buf.windows(8).any(|w| w == b"matroska"));
        assert!(buf.windows(4).any(|w| w == [0x1F, 0x43, 0xB6, 0x75]));
    }
}
