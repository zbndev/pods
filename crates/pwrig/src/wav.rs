//! The mono WAV files the stock player reads and the stock recorder writes: 16 bit PCM, and 32 bit float.

use std::fs;
use std::path::Path;

const RIFF: &[u8; 4] = b"RIFF";
const WAVE: &[u8; 4] = b"WAVE";
const FMT: &[u8; 4] = b"fmt ";
const DATA: &[u8; 4] = b"data";
const PCM: u16 = 1;
/// The format tag of IEEE float samples.
const IEEE_FLOAT: u16 = 3;
const BITS: u16 = 16;
const BITS_PER_BYTE: usize = 8;
const MONO: u16 = 1;
pub(crate) const BYTES_PER_SAMPLE: u16 = BITS / 8;
/// The bytes of one 32 bit float sample.
pub(crate) const FLOAT_BYTES_PER_SAMPLE: u16 = 4;
/// The length of a PCM `fmt ` chunk's body.
const FMT_LEN: u32 = 16;
/// The bytes of the header that the RIFF length counts: `WAVE`, the `fmt ` chunk and the `data` chunk's header.
const COUNTED_HEADER_LEN: u32 = 36;
/// `RIFF` and its length field, the bytes the RIFF length does not count.
const RIFF_FIELDS_LEN: u32 = 8;
/// The bytes before the first sample in what `encode` writes, and in every file pw-record wrote here (measured at 16 and 48 kHz).
pub(crate) const HEADER_LEN: u32 = RIFF_FIELDS_LEN + COUNTED_HEADER_LEN;
/// A chunk's id and length fields.
const CHUNK_FIELDS_LEN: u32 = 8;
/// The `fact` chunk pw-record adds for float samples: its frame count.
const FACT_CHUNK_LEN: u32 = CHUNK_FIELDS_LEN + 4;
/// The `PEAK` chunk pw-record adds for mono float samples: version, timestamp, the peak and its position.
const PEAK_CHUNK_LEN: u32 = CHUNK_FIELDS_LEN + 16;
/// The bytes before the first sample of a mono float file pw-record writes, measured on 1.0.5 and 1.4.2.
pub(crate) const FLOAT_HEADER_LEN: u32 = HEADER_LEN + FACT_CHUNK_LEN + PEAK_CHUNK_LEN;

/// A WAV file as the recorder left it, with samples of type `S`.
#[derive(Debug)]
pub(crate) struct Wav<S> {
    pub(crate) rate: u32,
    pub(crate) channels: u16,
    /// The data length the header states: zero until the recorder closes the file.
    declared: u32,
    /// Whether the RIFF length counts every byte after its own field, which `pw-record` writes only on close.
    riff_counts_the_file: bool,
    /// Every whole sample after the data header, however much the header states.
    pub(crate) samples: Vec<S>,
    /// The bytes one sample takes in the file.
    sample_len: usize,
    /// Where in the file the first sample starts.
    pub(crate) samples_at: usize,
}

impl<S> Wav<S> {
    /// Whether the header counts exactly the samples on disk, as it does once the recorder closed the file.
    pub(crate) fn closed(&self) -> bool {
        self.riff_counts_the_file
            && usize::try_from(self.declared).ok()
                == self.samples.len().checked_mul(self.sample_len)
    }
}

/// Writes `samples` as a mono 16 bit PCM file at `rate`.
pub fn write_wav(path: &Path, rate: u32, samples: &[i16]) {
    let bytes = encode(rate, samples)
        .unwrap_or_else(|| panic!("{} samples is too long for a WAV file", samples.len()));
    fs::write(path, bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn encode(rate: u32, samples: &[i16]) -> Option<Vec<u8>> {
    let data_len = u32::try_from(samples.len().checked_mul(usize::from(BYTES_PER_SAMPLE))?).ok()?;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(RIFF);
    bytes.extend_from_slice(&COUNTED_HEADER_LEN.checked_add(data_len)?.to_le_bytes());
    bytes.extend_from_slice(WAVE);
    bytes.extend_from_slice(FMT);
    bytes.extend_from_slice(&FMT_LEN.to_le_bytes());
    bytes.extend_from_slice(&PCM.to_le_bytes());
    bytes.extend_from_slice(&MONO.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    let byte_rate = rate.checked_mul(u32::from(BYTES_PER_SAMPLE))?;
    bytes.extend_from_slice(&byte_rate.to_le_bytes());
    bytes.extend_from_slice(&BYTES_PER_SAMPLE.to_le_bytes());
    bytes.extend_from_slice(&BITS.to_le_bytes());
    bytes.extend_from_slice(DATA);
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    Some(bytes)
}

/// The file's format and samples, or `None` for bytes that are not yet, or never, a 16 bit PCM WAV file.
// Sample input: `RIFF` 36+n `WAVE` `fmt ` 16 [01 00 01 00 80 3e 00 00 00 7d 00 00 02 00 10 00] `data` n, then n bytes of samples.
pub(crate) fn parse(bytes: &[u8]) -> Option<Wav<i16>> {
    parse_as(bytes, PCM, i16::from_le_bytes)
}

/// The file's format and the exact bytes of each sample, or `None` for bytes that are not yet, or never, a 32 bit float WAV file.
// Sample input: `RIFF` 72+n `WAVE` `fmt ` 16 [03 00 01 00 80 bb 00 00 00 ee 02 00 04 00 20 00] `fact` 4 [n/4] `PEAK` 16 [16 bytes] `data` n, then n bytes of samples.
pub(crate) fn parse_float(bytes: &[u8]) -> Option<Wav<[u8; 4]>> {
    parse_as(bytes, IEEE_FLOAT, |sample| sample)
}

/// Walks the chunks of a WAV file whose `fmt ` chunk states format `tag` at `N` bytes a sample, and decodes each sample.
fn parse_as<S, const N: usize>(bytes: &[u8], tag: u16, decode: fn([u8; N]) -> S) -> Option<Wav<S>> {
    let bits = u16::try_from(N.checked_mul(BITS_PER_BYTE)?).ok()?;
    let (riff, rest) = bytes.split_first_chunk::<4>()?;
    let (riff_len, rest) = rest.split_first_chunk::<4>()?;
    let riff_counts_the_file =
        usize::try_from(u32::from_le_bytes(*riff_len)).ok() == Some(rest.len());
    let (wave, mut rest) = rest.split_first_chunk::<4>()?;
    if riff != RIFF || wave != WAVE {
        return None;
    }
    let mut format = None;
    loop {
        let (id, after_id) = rest.split_first_chunk::<4>()?;
        let (len, body) = after_id.split_first_chunk::<4>()?;
        let declared = u32::from_le_bytes(*len);
        if id == DATA {
            let (rate, channels) = format?;
            let samples_at = bytes.len().checked_sub(body.len())?;
            let samples = body
                .as_chunks::<N>()
                .0
                .iter()
                .copied()
                .map(decode)
                .collect();
            return Some(Wav {
                rate,
                channels,
                declared,
                riff_counts_the_file,
                samples,
                sample_len: N,
                samples_at,
            });
        }
        // A chunk of odd length is followed by one byte of padding.
        let padded = usize::try_from(declared)
            .ok()?
            .checked_add(usize::from(declared % 2 == 1))?;
        let (chunk, next) = body.split_at_checked(padded)?;
        if id == FMT {
            format = Some(sample_format(chunk, tag, bits)?);
        }
        rest = next;
    }
}

/// The rate and channels of a `fmt ` chunk body that states format `tag` at `bits` a sample.
// Sample input: `01 00 01 00 80 3e 00 00 00 7d 00 00 02 00 10 00`: PCM, one channel, 16000 Hz, 32000 bytes a second, 2 a frame, 16 bits.
fn sample_format(chunk: &[u8], tag: u16, bits: u16) -> Option<(u32, u16)> {
    let (stated_tag, rest) = chunk.split_first_chunk::<2>()?;
    let (channels, rest) = rest.split_first_chunk::<2>()?;
    let (rate, rest) = rest.split_first_chunk::<4>()?;
    let (_byte_rate_and_block, rest) = rest.split_first_chunk::<6>()?;
    let (stated_bits, _) = rest.split_first_chunk::<2>()?;
    let matches =
        u16::from_le_bytes(*stated_tag) == tag && u16::from_le_bytes(*stated_bits) == bits;
    matches.then(|| (u32::from_le_bytes(*rate), u16::from_le_bytes(*channels)))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{BITS, FLOAT_HEADER_LEN, HEADER_LEN, IEEE_FLOAT, PCM, encode, parse, parse_float};

    proptest! {
        #[test]
        fn any_bytes_parse_without_a_panic(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
            drop(parse(&bytes));
            drop(parse_float(&bytes));
        }

        #[test]
        fn a_written_file_reads_back(rate in 1_u32..200_000, samples in proptest::collection::vec(any::<i16>(), 0..256)) {
            let wav = parse(&encode(rate, &samples).unwrap()).unwrap();
            prop_assert_eq!((wav.rate, wav.channels), (rate, 1));
            prop_assert!(wav.closed());
            prop_assert_eq!(wav.samples_at, usize::try_from(HEADER_LEN).unwrap());
            prop_assert_eq!(wav.samples, samples);
        }

        #[test]
        fn a_closed_float_file_reads_back_bit_for_bit(samples in proptest::collection::vec(any::<[u8; 4]>(), 0..256)) {
            let wav = parse_float(&closed_float(&samples)).unwrap();
            prop_assert_eq!((wav.rate, wav.channels), (48_000, 1));
            prop_assert!(wav.closed());
            prop_assert_eq!(wav.samples_at, usize::try_from(FLOAT_HEADER_LEN).unwrap());
            prop_assert_eq!(wav.samples, samples);
        }
    }

    /// The data length is the last field of the header `encode` writes, and the one a recorder fills in on close.
    const DATA_LEN_AT: std::ops::Range<usize> = 40..44;

    #[test]
    fn a_file_still_being_written_is_not_closed() {
        let mut bytes = encode(16_000, &[1, 2, 3]).unwrap();
        bytes[DATA_LEN_AT].fill(0);
        let wav = parse(&bytes).unwrap();
        assert!(!wav.closed());
        assert_eq!(wav.samples, [1, 2, 3]);
    }

    /// Where `encode` ends its `fmt ` chunk and starts the `data` chunk's header.
    const DATA_CHUNK_AT: usize = 36;

    #[test]
    fn a_chunk_before_the_data_moves_the_first_sample() {
        let mut bytes = encode(16_000, &[1, 2, 3]).unwrap();
        let list = [*b"LIST", 4_u32.to_le_bytes(), *b"INFO"].concat();
        bytes.splice(DATA_CHUNK_AT..DATA_CHUNK_AT, list.iter().copied());
        let wav = parse(&bytes).unwrap();
        assert_eq!(
            wav.samples_at,
            usize::try_from(HEADER_LEN).unwrap() + list.len()
        );
        assert_eq!(wav.samples, [1, 2, 3]);
    }

    /// The RIFF length field, which a recorder fills in on close.
    const RIFF_LEN_AT: std::ops::Range<usize> = 4..8;
    /// The RIFF length `pw-record` 1.4.2 writes when it opens a file, measured.
    const RIFF_LEN_AT_OPEN: u32 = 8;

    #[test]
    fn an_empty_file_still_being_written_is_not_closed() {
        let mut bytes = encode(16_000, &[]).unwrap();
        bytes[RIFF_LEN_AT].copy_from_slice(&RIFF_LEN_AT_OPEN.to_le_bytes());
        let wav = parse(&bytes).unwrap();
        assert!(!wav.closed());
    }

    /// The 80 bytes `pw-record` 1.0.5 wrote on opening a mono 48 kHz float file, measured: `fmt `, `fact`, `PEAK`, then `data`.
    const OPENED_FLOAT_HEADER: [u8; 80] = *b"RIFF\x08\0\0\0WAVEfmt \x10\0\0\0\x03\0\x01\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x20\0fact\x04\0\0\0\0\0\0\0PEAK\x10\0\0\0\x01\0\0\0\x65\xf6\x0f\x6b\0\0\0\0\0\0\0\0data\0\0\0\0";
    /// The bytes of the float header that the RIFF length counts, measured as 72 on a closed 1.0.5 file.
    const FLOAT_COUNTED_HEADER_LEN: u32 = 72;
    /// The frame count in the `fact` chunk, which `pw-record` fills in on close.
    const FACT_FRAMES_AT: std::ops::Range<usize> = 44..48;
    /// The data length in the float header, which `pw-record` fills in on close.
    const FLOAT_DATA_LEN_AT: std::ops::Range<usize> = 76..80;

    /// The measured header with the lengths `pw-record` writes on close, followed by `samples`.
    fn closed_float(samples: &[[u8; 4]]) -> Vec<u8> {
        let data_len = u32::try_from(samples.as_flattened().len()).unwrap();
        let frames = u32::try_from(samples.len()).unwrap();
        let mut bytes = OPENED_FLOAT_HEADER.to_vec();
        let riff_len = FLOAT_COUNTED_HEADER_LEN.checked_add(data_len).unwrap();
        bytes[RIFF_LEN_AT].copy_from_slice(&riff_len.to_le_bytes());
        bytes[FACT_FRAMES_AT].copy_from_slice(&frames.to_le_bytes());
        bytes[FLOAT_DATA_LEN_AT].copy_from_slice(&data_len.to_le_bytes());
        bytes.extend_from_slice(samples.as_flattened());
        bytes
    }

    #[test]
    fn an_opened_float_file_has_its_first_sample_at_the_float_header_length() {
        let wav = parse_float(&OPENED_FLOAT_HEADER).unwrap();
        assert_eq!((wav.rate, wav.channels), (48_000, 1));
        assert_eq!(wav.samples_at, usize::try_from(FLOAT_HEADER_LEN).unwrap());
        assert_eq!(wav.samples, Vec::<[u8; 4]>::new());
        assert!(!wav.closed());
    }

    #[test]
    fn a_float_file_still_being_written_is_not_closed() {
        let mut bytes = closed_float(&[[0; 4]; 3]);
        bytes[FLOAT_DATA_LEN_AT].fill(0);
        let wav = parse_float(&bytes).unwrap();
        assert!(!wav.closed());
        assert_eq!(wav.samples, [[0; 4]; 3]);
    }

    #[test]
    fn float_samples_keep_the_bits_that_are_not_zero() {
        let samples = [
            (-0.0_f32).to_le_bytes(),
            1e-6_f32.to_le_bytes(),
            f32::from_bits(1).to_le_bytes(),
        ];
        let wav = parse_float(&closed_float(&samples)).unwrap();
        assert!(wav.closed());
        assert!(wav.samples.iter().all(|sample| *sample != [0; 4]));
        assert_eq!(wav.samples, samples);
    }

    #[test]
    fn each_parser_refuses_the_other_format() {
        assert!(parse(&closed_float(&[[0; 4]])).is_none());
        assert!(parse_float(&encode(48_000, &[0, 0]).unwrap()).is_none());
    }

    /// The format tag and the bits a sample in the `fmt ` chunk, at the same offsets in both headers.
    const FORMAT_TAG_AT: std::ops::Range<usize> = 20..22;
    const BITS_AT: std::ops::Range<usize> = 34..36;
    /// The bits of a float sample, which a PCM parser refuses.
    const FLOAT_BITS: u16 = 32;

    /// `bytes` with `field` set to `value`.
    fn with(mut bytes: Vec<u8>, field: std::ops::Range<usize>, value: u16) -> Vec<u8> {
        bytes[field].copy_from_slice(&value.to_le_bytes());
        bytes
    }

    #[test]
    fn each_parser_checks_the_tag_and_the_bits_on_their_own() {
        let float = closed_float(&[[0; 4]]);
        let pcm = encode(48_000, &[0, 0]).unwrap();
        assert!(parse_float(&float).is_some());
        assert!(parse(&pcm).is_some());
        assert!(parse_float(&with(float.clone(), FORMAT_TAG_AT, PCM)).is_none());
        assert!(parse_float(&with(float, BITS_AT, BITS)).is_none());
        assert!(parse(&with(pcm.clone(), FORMAT_TAG_AT, IEEE_FLOAT)).is_none());
        assert!(parse(&with(pcm, BITS_AT, FLOAT_BITS)).is_none());
    }
}
