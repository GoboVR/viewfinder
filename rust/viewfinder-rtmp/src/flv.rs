//! FLV tag payloads for RTMP publishing (H.264/AVC and AAC).
//!
//! Android MediaCodec gives H.264 access units in Annex-B form (start codes).
//! RTMP/FLV needs AVCC form (4-byte big-endian length before each NAL unit).

/// Split an Annex-B buffer into NAL units (without start codes).
pub fn split_annexb(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 {
            if data[i + 2] == 1 {
                starts.push((i, 3));
                i += 3;
                continue;
            }
            if i + 4 <= data.len() && data[i + 2] == 0 && data[i + 3] == 1 {
                starts.push((i, 4));
                i += 4;
                continue;
            }
        }
        i += 1;
    }
    let mut out = Vec::new();
    for (n, &(pos, sc)) in starts.iter().enumerate() {
        let begin = pos + sc;
        let end = if n + 1 < starts.len() { starts[n + 1].0 } else { data.len() };
        if end > begin {
            out.push(&data[begin..end]);
        }
    }
    out
}

fn looks_annexb(data: &[u8]) -> bool {
    data.len() >= 4 && data[0] == 0 && data[1] == 0 && (data[2] == 1 || (data[2] == 0 && data[3] == 1))
}

/// Convert an H.264 access unit to AVCC (length-prefixed NAL units).
/// If the input is already length-prefixed, it is returned unchanged.
pub fn annexb_to_avcc(data: &[u8]) -> Vec<u8> {
    if !looks_annexb(data) {
        return data.to_vec();
    }
    let nalus = split_annexb(data);
    let mut out = Vec::with_capacity(data.len());
    for nalu in nalus {
        out.extend_from_slice(&(nalu.len() as u32).to_be_bytes());
        out.extend_from_slice(nalu);
    }
    out
}

/// Build an AVCDecoderConfigurationRecord from Annex-B SPS/PPS bytes.
pub fn avc_config_record(annexb: &[u8]) -> Option<Vec<u8>> {
    let nalus = split_annexb(annexb);
    let sps = nalus.iter().find(|n| (n[0] & 0x1f) == 7)?;
    let pps = nalus.iter().find(|n| (n[0] & 0x1f) == 8)?;
    if sps.len() > 255 || pps.len() > 255 {
        return None;
    }
    let mut out = Vec::with_capacity(11 + sps.len() + pps.len());
    out.push(1); // configurationVersion
    out.push(sps[1]); // AVCProfileIndication
    out.push(sps[2]); // profile_compatibility
    out.push(sps[3]); // AVCLevelIndication
    out.push(0xFF); // 4-byte NAL lengths
    out.push(0xE1); // one SPS
    out.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    out.extend_from_slice(sps);
    out.push(1); // one PPS
    out.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    out.extend_from_slice(pps);
    Some(out)
}

/// FLV video tag body: AVC sequence header (config).
pub fn avc_config_tag(record: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + record.len());
    out.push(0x17); // keyframe | AVC
    out.push(0x00); // AVC sequence header
    out.extend_from_slice(&[0, 0, 0]); // composition time
    out.extend_from_slice(record);
    out
}

/// FLV video tag body: an AVC access unit. `avcc` must be length-prefixed NAL units.
pub fn video_tag(avcc: &[u8], keyframe: bool, composition_time_ms: i32) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + avcc.len());
    out.push(if keyframe { 0x17 } else { 0x27 }); // frame type | AVC
    out.push(0x01); // AVC NALU
    out.extend_from_slice(&composition_time_ms.to_be_bytes()[1..4]);
    out.extend_from_slice(avcc);
    out
}

/// FLV audio tag body: AAC sequence header. `asc` is the 2-byte AudioSpecificConfig.
pub fn aac_config_tag(asc: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + asc.len());
    out.push(0xAF); // AAC, 44 kHz, 16-bit, stereo
    out.push(0x00); // AAC sequence header
    out.extend_from_slice(asc);
    out
}

/// FLV audio tag body: a raw AAC access unit.
pub fn audio_tag(aac: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + aac.len());
    out.push(0xAF); // AAC, 44 kHz, 16-bit, stereo
    out.push(0x01); // AAC raw
    out.extend_from_slice(aac);
    out
}

/// Build a 2-byte AAC AudioSpecificConfig for AAC-LC at the given sample rate and channels.
pub fn aac_config(sample_rate: u32, channels: u8) -> Option<[u8; 2]> {
    let freq_index: u8 = match sample_rate {
        96000 => 0, 88200 => 1, 64000 => 2, 48000 => 3, 44100 => 4, 32000 => 5,
        24000 => 6, 22050 => 7, 16000 => 8, 12000 => 9, 11025 => 10, 8000 => 11, 7350 => 12,
        _ => return None,
    };
    if channels == 0 || channels > 7 {
        return None;
    }
    // object type 2 (AAC-LC): 5 bits; freq index: 4 bits; channel config: 4 bits; 3 bits zero.
    let v: u16 = (2 << 11) | ((freq_index as u16) << 7) | ((channels as u16) << 3);
    Some([(v >> 8) as u8, (v & 0xff) as u8])
}

/// Write a FLV tag to a file-like buffer (for local test recordings).
pub fn write_flv_tag(out: &mut Vec<u8>, tag_type: u8, timestamp_ms: u32, data: &[u8]) {
    let size = data.len();
    out.push(tag_type); // 8 audio, 9 video
    out.extend_from_slice(&[(size >> 16) as u8, (size >> 8) as u8, size as u8]);
    out.extend_from_slice(&[(timestamp_ms >> 16) as u8, (timestamp_ms >> 8) as u8, timestamp_ms as u8]);
    out.push((timestamp_ms >> 24) as u8);
    out.extend_from_slice(&[0, 0, 0]); // stream id
    out.extend_from_slice(data);
    let total = 11 + size;
    out.extend_from_slice(&(total as u32).to_be_bytes());
}

/// 13-byte FLV file header (video + audio tags present).
pub fn flv_file_header() -> Vec<u8> {
    let mut out = vec![b'F', b'L', b'V', 0x01, 0x05, 0x00, 0x00, 0x00, 0x09];
    out.extend_from_slice(&[0, 0, 0, 0]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annexb_nalus_to_avcc() {
        let data = [0, 0, 0, 1, 0x65, 1, 2, 3, 0, 0, 1, 0x41, 9, 9];
        let avcc = annexb_to_avcc(&data);
        assert_eq!(avcc, vec![0, 0, 0, 4, 0x65, 1, 2, 3, 0, 0, 0, 3, 0x41, 9, 9]);
    }

    #[test]
    fn already_avcc_is_kept() {
        let data = [0, 0, 0, 2, 0x65, 7];
        assert_eq!(annexb_to_avcc(&data), data.to_vec());
    }

    #[test]
    fn config_record_from_sps_pps() {
        let sps = [0, 0, 0, 1, 0x67, 0x42, 0xC0, 0x1E, 0xD9];
        let pps = [0, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80];
        let mut data = Vec::new();
        data.extend_from_slice(&sps);
        data.extend_from_slice(&pps);
        let rec = avc_config_record(&data).unwrap();
        assert_eq!(rec[0], 1);
        assert_eq!(rec[1], 0x42);
        assert_eq!(rec[3], 0x1E);
        assert_eq!(rec[5], 0xE1);
        assert_eq!(&rec[6..8], &[0, (sps.len() - 4) as u8]);
        assert!(rec.ends_with(&pps[4..]));
    }

    #[test]
    fn video_tag_key_and_inter() {
        let key = video_tag(&[0, 0, 0, 1, 0x65], true, 0);
        assert_eq!(&key[..5], &[0x17, 0x01, 0, 0, 0]);
        let inter = video_tag(&[0, 0, 0, 1, 0x41], false, 33);
        assert_eq!(&inter[..5], &[0x27, 0x01, 0, 0, 33]);
    }

    #[test]
    fn aac_config_44k_stereo() {
        assert_eq!(aac_config(44100, 2).unwrap(), [0x12, 0x10]);
        assert!(aac_config(12345, 2).is_none());
    }

    #[test]
    fn audio_tags() {
        assert_eq!(aac_config_tag(&[0x12, 0x10]), vec![0xAF, 0x00, 0x12, 0x10]);
        assert_eq!(audio_tag(&[1, 2, 3]), vec![0xAF, 0x01, 1, 2, 3]);
    }
}
