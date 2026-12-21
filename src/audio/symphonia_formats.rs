/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Quick-and-dirty decoding of miscellaneous formats (MP3, AAC) to linear PCM.
//!
//! This should be the only module in touchHLE that makes use of [symphonia].
//! For AAC, Only the LC profile and MPEG-4 container format are supported (see
//! feature list in Cargo.toml).

use std::io::Cursor;
use std::sync::{Arc, Condvar, Mutex};
use symphonia::core::audio::AudioSpec;
use symphonia::core::codecs::audio::well_known::{
    CODEC_ID_AAC, CODEC_ID_ADPCM_IMA_QT, CODEC_ID_ADPCM_IMA_WAV, CODEC_ID_ALAC, CODEC_ID_MP3,
    CODEC_ID_PCM_S16LE,
};
use symphonia::core::io::MediaSourceStream;

/// PCM data decoded from an miscellaneous format file.
pub struct SymphoniaDecodedToPcm {
    pcm: Arc<Pcm>,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count.
    pub channels: u32,
}

/// 16-bit little-endian PCM samples, grouped in frames (one sample per channel
/// in each frame). A thread may still be adding more.
#[derive(Default)]
struct Pcm {
    /// The bytes so far, and whether that's all of them.
    bytes: Mutex<(Vec<u8>, bool)>,
    added: Condvar,
}

impl Pcm {
    fn add(&self, bytes: &mut Vec<u8>, done: bool) {
        let mut all = self.bytes.lock().unwrap();
        all.0.append(bytes);
        all.1 = done;
        self.added.notify_all();
    }
}

impl SymphoniaDecodedToPcm {
    /// Call `f` with the decoded data, which includes the first `needed` bytes
    /// (waiting for them if necessary) unless the file is shorter.
    pub fn with_bytes<R>(&self, needed: u64, f: impl FnOnce(&[u8]) -> R) -> R {
        let bytes = self.pcm.bytes.lock().unwrap();
        let bytes = self
            .pcm
            .added
            .wait_while(bytes, |(bytes, done)| !*done && (bytes.len() as u64) < needed)
            .unwrap();
        f(&bytes.0)
    }
}

/// Decode this much (a few seconds) before returning. Sound effects are
/// shorter; the rest of a song is decoded by another thread while it plays, as
/// that takes long enough to notice.
const DECODE_FIRST: usize = 1024 * 1024;

pub fn decode_symphonia_to_pcm(file: Cursor<Vec<u8>>) -> Result<SymphoniaDecodedToPcm, ()> {
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    // If this failed, the container format is not supported.
    let mut probed = symphonia::default::get_probe()
        .probe(
            &Default::default(),
            mss,
            Default::default(),
            Default::default(),
        )
        .map_err(|_| ())?;

    let track = probed
        .tracks()
        .iter()
        .find(|t| {
            if let Some(codec_params) = &t.codec_params {
                if let Some(audio_codec_params) = codec_params.audio() {
                    audio_codec_params.codec == CODEC_ID_AAC
                        || audio_codec_params.codec == CODEC_ID_ADPCM_IMA_WAV
                        || audio_codec_params.codec == CODEC_ID_ADPCM_IMA_QT
                        || audio_codec_params.codec == CODEC_ID_ALAC
                        || audio_codec_params.codec == CODEC_ID_MP3
                        || audio_codec_params.codec == CODEC_ID_PCM_S16LE
                } else {
                    false
                }
            } else {
                false
            }
        })
        .ok_or(())?;
    let track_id = track.id;

    // Not sure why this would fail, maybe an unusual AAC track.
    let audio_codec_params = track.codec_params.as_ref().unwrap().audio().unwrap();
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(audio_codec_params, &Default::default())
        .map_err(|_| ())?;

    let mut audio_spec: Option<AudioSpec> = None;
    let mut tmp_raw_s16_buf: Option<Vec<u8>> = None;
    // Adds about `limit` bytes to `out_pcm`. Returns whether there may be more.
    let mut decode = move |out_pcm: &mut Vec<u8>, limit: usize| {
        while out_pcm.len() < limit {
            let packet = match probed.next_packet() {
                Ok(packet) => match packet {
                    Some(packet) => packet,
                    // "If Ok(None) is returned, the media has ended and
                    // no more packets will be produced until the reader
                    // is seeked to a new position."
                    None => return Ok((false, audio_spec.clone())),
                },
                // Assume I/O errors can only mean end-of-file, because the
                // entire file is in-memory.
                Err(symphonia::core::errors::Error::IoError(_)) => {
                    return Ok((false, audio_spec.clone()))
                }
                Err(_) => return Err(()),
            };

            if packet.track_id != track_id {
                continue;
            }
            let Ok(decoded_packet) = decoder.decode(&packet) else {
                return Ok((false, audio_spec.clone()));
            };

            // For some reason, the "audio spec" (number of channels etc)
            // is reported per-packet? This is weird because it must be the same
            // for all of them.
            let audio_spec = audio_spec.get_or_insert_with(|| decoded_packet.spec().clone());
            assert_eq!(audio_spec, decoded_packet.spec());

            // Note that this assumes every packet's buffer's capacity is the
            // same, which is a dubious assumption, but Symphonia's own example
            // code does it, so maybe it's fine?
            let tmp_raw_s16_buf = tmp_raw_s16_buf
                .get_or_insert_with(|| Vec::with_capacity(decoded_packet.capacity()));
            tmp_raw_s16_buf.clear();
            decoded_packet.copy_bytes_to_vec_interleaved_as::<i16>(tmp_raw_s16_buf);

            out_pcm.extend_from_slice(tmp_raw_s16_buf);
        }
        Ok((true, audio_spec.clone()))
    };

    let mut out_pcm = Vec::<u8>::new();
    let (more, audio_spec) = decode(&mut out_pcm, DECODE_FIRST)?;
    let audio_spec = audio_spec.ok_or(())?;
    let pcm = Arc::new(Pcm::default());
    pcm.add(&mut out_pcm, !more);
    if more {
        let pcm = pcm.clone();
        std::thread::spawn(move || loop {
            // Treat an error this late as the end of the file.
            let more = decode(&mut out_pcm, DECODE_FIRST).is_ok_and(|(more, _)| more);
            pcm.add(&mut out_pcm, !more);
            // Also stop if the file has been closed.
            if !more || Arc::strong_count(&pcm) == 1 {
                break;
            }
        });
    }
    Ok(SymphoniaDecodedToPcm {
        pcm,
        sample_rate: audio_spec.rate(),
        channels: audio_spec.channels().count().try_into().unwrap(),
    })
}

#[cfg(test)]
#[test]
fn long_files_are_complete() {
    // 3 MB, so most of it is decoded by the other thread.
    let samples: Vec<i16> = (0..1_500_000).map(|i| (i * 7919) as i16).collect();
    let mut wav = Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 44100,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(&mut wav, spec).unwrap();
    for &sample in &samples {
        writer.write_sample(sample).unwrap();
    }
    writer.finalize().unwrap();
    let expected: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();

    let decoded = decode_symphonia_to_pcm(Cursor::new(wav.into_inner())).unwrap();
    assert_eq!((decoded.sample_rate, decoded.channels), (44100, 2));
    // Data near the end, then everything.
    let end = expected.len() as u64;
    decoded.with_bytes(end - 4, |bytes| assert!(expected.starts_with(bytes)));
    decoded.with_bytes(u64::MAX, |bytes| assert!(bytes == expected));
}
