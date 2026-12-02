//! The Bethesda BSA filename hash.
//!
//! The 64-bit hash is two 32-bit halves. The low half packs the last
//! character, the second-to-last character (only when the stem is longer
//! than two characters), the stem length and the first character, plus a
//! few bits for well-known extensions. The high half is a rolling
//! multiply-add (factor `0x1003F`) over the stem's middle characters plus
//! the same rolling hash of the extension (including the dot).
//!
//! Names are lowercased (ASCII) and `/` is mapped to `\` before hashing.

const MULT: u32 = 0x1003F;

fn normalize_byte(b: u8) -> u8 {
    match b {
        b'/' => b'\\',
        _ => b.to_ascii_lowercase(),
    }
}

fn rolling(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0u32, |h, &c| {
        h.wrapping_mul(MULT)
            .wrapping_add(u32::from(normalize_byte(c)))
    })
}

fn hash_parts(stem: &[u8], ext: &[u8]) -> u64 {
    let n = stem.len();
    let mut low: u32 = 0;
    if let (Some(&first), Some(&last)) = (stem.first(), stem.last()) {
        low = u32::from(normalize_byte(last))
            | ((n as u32 & 0xFF) << 16)
            | (u32::from(normalize_byte(first)) << 24);
        if n > 2 {
            low |= u32::from(normalize_byte(stem[n - 2])) << 8;
        }
    }
    let ext_bits = match ext.len() {
        3 | 4 => {
            let mut e = [0u8; 4];
            for (d, &s) in e.iter_mut().zip(ext) {
                *d = normalize_byte(s);
            }
            match &e[..ext.len()] {
                b".kf" => 0x80,
                b".nif" => 0x8000,
                b".dds" => 0x8080,
                b".wav" => 0x8000_0000,
                _ => 0,
            }
        }
        _ => 0,
    };
    low |= ext_bits;
    let middle = if n > 2 { rolling(&stem[1..n - 2]) } else { 0 };
    let high = middle.wrapping_add(rolling(ext));
    (u64::from(high) << 32) | u64::from(low)
}

/// Hash a folder path (e.g. `meshes\actors`). Case-insensitive, `/` and `\` equivalent.
pub fn hash_folder(path: &str) -> u64 {
    hash_folder_bytes(path.as_bytes())
}

/// [`hash_folder`] over raw (single-byte code page) name bytes.
pub fn hash_folder_bytes(path: &[u8]) -> u64 {
    hash_parts(path, b"")
}

/// Hash a bare file name (e.g. `skeleton.nif`). Case-insensitive.
///
/// The extension is everything from the last `.` onwards.
pub fn hash_file(name: &str) -> u64 {
    hash_file_bytes(name.as_bytes())
}

/// [`hash_file`] over raw (single-byte code page) name bytes.
pub fn hash_file_bytes(b: &[u8]) -> u64 {
    match b.iter().rposition(|&c| c == b'.') {
        Some(i) => hash_parts(&b[..i], &b[i..]),
        None => hash_parts(b, b""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference values computed by an independent Python implementation
    // of the documented algorithm.
    #[test]
    fn file_hashes_match_reference() {
        assert_eq!(hash_file("a.nif"), 0x92cd45fd61018061);
        assert_eq!(hash_file("skeleton.nif"), 0x875cfa7e7308ef6e);
        assert_eq!(hash_file("ab.dds"), 0x8ddba9c5610280e2);
        assert_eq!(hash_file("abc.wav"), 0x9733cf9ee1036263);
        assert_eq!(hash_file("x.kf"), 0x1711e3e9780100f8);
        assert_eq!(hash_file("readme"), 0x321d362872066d65);
    }

    #[test]
    fn folder_hashes_match_reference() {
        assert_eq!(hash_folder("meshes"), 0x322f3a9a6d066573);
        assert_eq!(hash_folder("meshes\\actors\\character"), 0x3f4d4ef26d176572);
    }

    #[test]
    fn hash_is_case_and_separator_insensitive() {
        assert_eq!(
            hash_folder("Meshes/Actors/Character"),
            hash_folder("meshes\\actors\\character")
        );
        assert_eq!(hash_file("SKELETON.NIF"), hash_file("skeleton.nif"));
    }

    #[test]
    fn empty_name_hashes_to_zero() {
        assert_eq!(hash_folder(""), 0);
    }
}
