//! `LZWDecode`, honouring `/EarlyChange`.

use weezl::decode::Decoder as LzwDecoder;
use weezl::{BitOrder, LzwStatus};

use super::{Step, StepStatus};

pub(super) fn lzw(input: &[u8], early_change: bool, limit: usize) -> Step {
    let mut decoder = if early_change {
        LzwDecoder::with_tiff_size_switch(BitOrder::Msb, 8)
    } else {
        LzwDecoder::new(BitOrder::Msb, 8)
    };
    let mut out = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut rest = input;
    loop {
        let r = decoder.decode_bytes(rest, &mut buf);
        out.extend_from_slice(&buf[..r.consumed_out]);
        rest = &rest[r.consumed_in..];
        if out.len() >= limit {
            out.truncate(limit);
            return Step {
                bytes: out,
                status: StepStatus::Limit,
            };
        }
        match r.status {
            // Many writers omit the EOD code; running out of input cleanly is not an error.
            Ok(LzwStatus::Done | LzwStatus::NoProgress) => {
                return Step {
                    bytes: out,
                    status: StepStatus::Done,
                };
            }
            // `Ok` means "call again", as weezl's own `into_vec` treats it: a clear code read
            // from the decoder's bit buffer consumes no input and writes no output, yet it is
            // progress. Every `Ok` consumes at least one code, so the loop ends.
            Ok(LzwStatus::Ok) => {}
            Err(_) => {
                return Step {
                    bytes: out,
                    status: StepStatus::Corrupt,
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use proptest::prelude::*;
    use weezl::BitOrder;

    use super::super::test_util::{dict, identity, run, with_filter};
    use super::super::{DecodeIssue, Decoded, decode_with};
    use crate::{Name, Object};

    /// ISO 32000-2 §7.4.4.2: 45 45 45 45 45 65 45 45 45 66.
    const SPEC_EXAMPLE: [u8; 9] = [0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01];

    fn lzw_decoded(bytes: &[u8], complete: bool, issues: Vec<DecodeIssue>) -> Decoded {
        Decoded {
            bytes: bytes.to_vec(),
            filters: vec![Name::new("LZWDecode")],
            complete,
            applied: 1,
            issues,
        }
    }

    #[test]
    fn lzw_decodes_the_pdf_spec_example() {
        let out = run(&SPEC_EXAMPLE, &with_filter("LZWDecode"));

        assert_eq!(out.bytes, [45, 45, 45, 45, 45, 65, 45, 45, 45, 66]);
        assert!(out.complete);
    }

    fn lzw_encode(data: &[u8], early_change: bool) -> Vec<u8> {
        let mut encoder = if early_change {
            weezl::encode::Encoder::with_tiff_size_switch(BitOrder::Msb, 8)
        } else {
            weezl::encode::Encoder::new(BitOrder::Msb, 8)
        };
        encoder.encode(data).unwrap()
    }

    #[test]
    fn lzw_honours_early_change_in_both_modes() {
        let payload: Vec<u8> = (0..6000u32)
            .map(|i| u8::try_from(i % 7 * 31 % 256).unwrap())
            .collect();
        for early in [true, false] {
            let parms = dict(vec![("EarlyChange", Object::Int(i64::from(early)))]);
            let d = dict(vec![
                ("Filter", Object::Name(Name::new("LZWDecode"))),
                ("DecodeParms", Object::Dict(parms)),
            ]);
            let out = run(&lzw_encode(&payload, early), &d);

            assert_eq!(out.bytes, payload, "early change {early}");
            assert!(out.complete);
        }
        // Smoke: decoding with the wrong mode does not reproduce the data.
        let wrong = dict(vec![
            ("Filter", Object::Name(Name::new("LZW"))),
            (
                "DecodeParms",
                Object::Dict(dict(vec![("EarlyChange", Object::Int(0))])),
            ),
        ]);
        assert_ne!(run(&lzw_encode(&payload, true), &wrong).bytes, payload);
    }

    #[test]
    fn lzw_one_stray_byte_is_empty_and_complete() {
        // Eight bits cannot hold a 9-bit code: the data ends before the first code, cleanly.
        let out = run(&[0x80], &with_filter("LZWDecode"));

        assert_eq!(out, lzw_decoded(b"", true, vec![]));
        // Smoke: a first code above the table (511) is corrupt, not an early end.
        assert_eq!(
            run(&[0xFF, 0xFF], &with_filter("LZWDecode")),
            lzw_decoded(b"", false, vec![DecodeIssue::Corrupt(Name::new("LZWDecode"))])
        );
    }

    #[test]
    fn lzw_output_stops_at_exactly_the_limit() {
        // The spec example decodes to exactly 10 bytes; the limit is 10.
        let d = with_filter("LZWDecode");
        let out = decode_with(&SPEC_EXAMPLE, &d, &identity, 10).unwrap();

        assert_eq!(
            out,
            lzw_decoded(
                &[45, 45, 45, 45, 45, 65, 45, 45, 45, 66],
                false,
                vec![DecodeIssue::OutputLimit(Name::new("LZWDecode"))]
            )
        );
        // Smoke: one byte of headroom decodes it completely.
        assert_eq!(
            decode_with(&SPEC_EXAMPLE, &d, &identity, 11).unwrap(),
            lzw_decoded(&[45, 45, 45, 45, 45, 65, 45, 45, 45, 66], true, vec![])
        );
    }

    #[test]
    fn lzw_a_repeated_clear_code_does_not_end_the_data() {
        // 9-bit codes 256 (clear), 256 (clear), 65 ('A'), 257 (EOD). Clear codes may repeat
        // (ISO 32000-2 §7.4.4.2); the second one consumes no whole input byte and no output.
        let out = run(&[0x80, 0x40, 0x08, 0x30, 0x10], &with_filter("LZWDecode"));

        assert_eq!(out, lzw_decoded(b"A", true, vec![]));
        // Smoke: the same data with a single clear code decodes the same way.
        assert_eq!(
            run(&[0x80, 0x10, 0x60, 0x20], &with_filter("LZWDecode")),
            lzw_decoded(b"A", true, vec![])
        );
    }
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Random bytes, or a valid encoding of them in the same mode, possibly with one byte
        /// corrupted: decoding finishes and never returns more than `limit` bytes.
        #[test]
        fn lzw_on_arbitrary_bytes_finishes_within_the_limit(
            bytes in proptest::collection::vec(any::<u8>(), 0..2048),
            early in 0..=1i64,
            limit in 1..4096usize,
            encode in any::<bool>(),
            flip in proptest::option::of((any::<usize>(), 1..=u8::MAX)),
        ) {
            let mut input = if encode { lzw_encode(&bytes, early == 1) } else { bytes.clone() };
            if let Some((at, mask)) = flip.filter(|_| !input.is_empty()) {
                let len = input.len();
                input[at % len] ^= mask;
            }
            let d = dict(vec![
                ("Filter", Object::Name(Name::new("LZWDecode"))),
                ("DecodeParms", Object::Dict(dict(vec![("EarlyChange", Object::Int(early))]))),
            ]);
            let out = decode_with(&input, &d, &identity, limit).unwrap();

            prop_assert!(out.bytes.len() <= limit, "{} bytes over a limit of {limit}", out.bytes.len());
            if encode && flip.is_none() {
                prop_assert_eq!(&out.bytes[..], &bytes[..bytes.len().min(limit)]);
            }
        }
    }
}
