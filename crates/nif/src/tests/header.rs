use crate::testutil::{NifBuilder, W};
use crate::{Nif, NifError};

fn two_unknown_blocks() -> NifBuilder {
    let mut b = NifBuilder::new();
    b.string("Scene Root");
    b.string("Other");
    b.block("NiFooBar", vec![1, 2, 3]);
    b.block("NiBaz", vec![]);
    b
}

#[test]
fn parses_header_fields() {
    let nif = Nif::parse(&two_unknown_blocks().build()).unwrap();
    let h = nif.header();
    assert_eq!(h.header_string, "Gamebryo File Format, Version 20.2.0.7");
    assert_eq!(h.version, 0x1402_0007);
    assert!(h.little_endian);
    assert_eq!(h.user_version, 12);
    assert_eq!(h.bs_version, 100);
    assert_eq!(h.author, "tester");
    assert_eq!(h.process_script, "proc");
    assert_eq!(h.export_script, "export");
    assert_eq!(h.block_types, vec!["NiFooBar", "NiBaz"]);
    assert_eq!(h.block_type_index, vec![0, 1]);
    assert_eq!(h.block_sizes, vec![3, 0]);
    assert_eq!(h.strings, vec!["Scene Root", "Other"]);
    assert_eq!(h.max_string_length, 10);
    assert!(h.groups.is_empty());
    assert_eq!(nif.root_refs(), &[Some(0)]);
}

#[test]
fn unknown_blocks_are_kept_raw_using_block_sizes() {
    let nif = Nif::parse(&two_unknown_blocks().build()).unwrap();
    assert_eq!(nif.blocks().len(), 2);
    match nif.block(0).unwrap() {
        crate::Block::Unknown { type_name, bytes } => {
            assert_eq!(type_name, "NiFooBar");
            assert_eq!(bytes, &[1, 2, 3]);
        }
        other => panic!("expected unknown, got {other:?}"),
    }
    assert!(nif.block(1).unwrap().is_unknown());
    assert_eq!(nif.type_name(1), Some("NiBaz"));
}

#[test]
fn rejects_non_gamebryo_files() {
    assert!(matches!(
        Nif::parse(b"DDS \x7c\x00\x00\x00"),
        Err(NifError::BadHeader(_))
    ));
    assert!(matches!(
        Nif::parse(b"NetImmerse File Format, Version 4.0.0.2\n"),
        Err(NifError::BadHeader(_))
    ));
}

#[test]
fn rejects_other_versions() {
    let mut data = two_unknown_blocks().build();
    let p = data.iter().position(|&c| c == b'\n').unwrap() + 1;
    data[p..p + 4].copy_from_slice(&0x1400_0005u32.to_le_bytes());
    assert!(matches!(
        Nif::parse(&data),
        Err(NifError::UnsupportedVersion {
            version: 0x1400_0005,
            ..
        })
    ));
}

#[test]
fn rejects_block_type_index_out_of_range() {
    let b = two_unknown_blocks();
    let mut data = b.build();
    // Type index table follows the type names; patch block 1 → type 7.
    let needle = b"NiBaz";
    let p = data
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap()
        + needle.len();
    data[p + 2..p + 4].copy_from_slice(&7u16.to_le_bytes());
    assert!(matches!(
        Nif::parse(&data),
        Err(NifError::BadTypeIndex { block: 1, index: 7 })
    ));
}

#[test]
fn every_truncation_is_an_error() {
    let data = two_unknown_blocks().build();
    for len in 0..data.len() {
        assert!(
            Nif::parse(&data[..len]).is_err(),
            "prefix of {len} bytes parsed"
        );
    }
}

#[test]
fn huge_counts_do_not_allocate() {
    // A header claiming 4 billion strings must fail cleanly.
    let mut w = W::new();
    w.bytes(b"Gamebryo File Format, Version 20.2.0.7\n");
    w.u32(0x1402_0007).u8(1).u32(12).u32(0);
    w.u32(100)
        .export_string("a")
        .export_string("b")
        .export_string("c");
    w.u16(0); // no block types
    w.u32(u32::MAX).u32(0); // num strings, max length
    assert!(matches!(
        Nif::parse(&w.take()),
        Err(NifError::Truncated { .. })
    ));
}
