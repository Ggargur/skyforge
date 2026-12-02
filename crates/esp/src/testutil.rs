//! Test-only builders for synthetic plugin data.

use std::io::Write;

/// A subrecord with a u16 size.
pub fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend_from_slice(&(data.len() as u16).to_le_bytes());
    v.extend_from_slice(data);
    v
}

/// An XXXX-prefixed oversized subrecord.
pub fn big_sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sub(b"XXXX", &(data.len() as u32).to_le_bytes());
    v.extend_from_slice(sig);
    v.extend_from_slice(&0u16.to_le_bytes());
    v.extend_from_slice(data);
    v
}

/// A full record header (24 bytes) followed by `body`.
pub fn record(sig: &[u8; 4], flags: u32, form_id: u32, body: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend_from_slice(&(body.len() as u32).to_le_bytes());
    v.extend_from_slice(&flags.to_le_bytes());
    v.extend_from_slice(&form_id.to_le_bytes());
    v.extend_from_slice(&0x1234u16.to_le_bytes()); // timestamp
    v.extend_from_slice(&0x5678u16.to_le_bytes()); // vc info
    v.extend_from_slice(&44u16.to_le_bytes()); // version
    v.extend_from_slice(&0u16.to_le_bytes()); // unknown
    v.extend_from_slice(body);
    v
}

/// A compressed record: body is zlib-compressed with a u32 size prefix.
pub fn compressed_record(sig: &[u8; 4], flags: u32, form_id: u32, body: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(body).expect("vec write");
    let z = enc.finish().expect("vec write");
    let mut payload = (body.len() as u32).to_le_bytes().to_vec();
    payload.extend_from_slice(&z);
    record(
        sig,
        flags | crate::record::FLAG_COMPRESSED,
        form_id,
        &payload,
    )
}

/// A GRUP with the given label/type wrapping `contents`.
pub fn group(label: [u8; 4], group_type: i32, contents: &[u8]) -> Vec<u8> {
    let mut v = b"GRUP".to_vec();
    v.extend_from_slice(&((contents.len() + 24) as u32).to_le_bytes());
    v.extend_from_slice(&label);
    v.extend_from_slice(&group_type.to_le_bytes());
    v.extend_from_slice(&0x0102u16.to_le_bytes()); // stamp
    v.extend_from_slice(&0u16.to_le_bytes());
    v.extend_from_slice(&0u16.to_le_bytes());
    v.extend_from_slice(&0u16.to_le_bytes());
    v.extend_from_slice(contents);
    v
}

/// A TES4 header record.
pub fn tes4(flags: u32, num_records: i32, masters: &[&str], author: Option<&str>) -> Vec<u8> {
    let mut hedr = 1.71f32.to_le_bytes().to_vec();
    hedr.extend_from_slice(&num_records.to_le_bytes());
    hedr.extend_from_slice(&0x800u32.to_le_bytes());
    let mut body = sub(b"HEDR", &hedr);
    if let Some(a) = author {
        body.extend(sub(b"CNAM", &zstr(a)));
    }
    for m in masters {
        body.extend(sub(b"MAST", &zstr(m)));
        body.extend(sub(b"DATA", &0u64.to_le_bytes()));
    }
    record(b"TES4", flags, 0, &body)
}

pub fn zstr(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}
