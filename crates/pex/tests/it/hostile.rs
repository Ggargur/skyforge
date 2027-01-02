use crate::common;

use sky_pex::{Error, Pex, disassemble};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// Parse; if it succeeds, writing and disassembling must not panic either.
fn exercise(bytes: &[u8]) {
    if let Ok(p) = Pex::parse(bytes) {
        let _ = p.write();
        let _ = disassemble(&p);
    }
}

#[test]
fn truncation_sweep_never_panics_and_always_errors() {
    let bytes = common::sample();
    for n in 0..bytes.len() {
        let err = Pex::parse(&bytes[..n]).expect_err("truncated input must fail");
        assert!(
            err.offset() <= n,
            "offset {} past input len {n}",
            err.offset()
        );
    }
}

#[test]
fn trailing_garbage_is_an_error() {
    let mut bytes = common::sample();
    bytes.push(0);
    assert!(Pex::parse(&bytes).is_err());
}

#[test]
fn random_corruption_never_panics() {
    let base = common::sample();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..50_000 {
        let mut b = base.clone();
        for _ in 0..(1 + rng.next() % 4) {
            let i = (rng.next() % b.len() as u64) as usize;
            b[i] = rng.next() as u8;
        }
        exercise(&b);
    }
}

#[test]
fn huge_counts_fail_cleanly() {
    let mut b = common::sample();
    // The string-table count follows magic, version, game id, compile time and
    // the three header strings of the sample ("Sample.psc", "user", "machine").
    let at = 4 + 1 + 1 + 2 + 8 + (2 + 10) + (2 + 4) + (2 + 7);
    assert_eq!(
        &b[at..at + 2],
        &(common::STRINGS.len() as u16).to_be_bytes()
    );
    b[at] = 0xFF;
    b[at + 1] = 0xFF;
    let e = Pex::parse(&b).expect_err("65535 strings cannot fit");
    assert!(
        matches!(
            e,
            Error::UnexpectedEof { .. }
                | Error::ObjectSizeMismatch { .. }
                | Error::BadValueType { .. }
                | Error::BadOpcode { .. }
                | Error::TrailingData { .. }
        ),
        "{e:?}"
    );
    assert!(e.offset() <= b.len());
    assert!(Pex::parse(&[0xFA, 0x57, 0xC0, 0xDE]).is_err());
    assert!(Pex::parse(&[]).is_err());
}
