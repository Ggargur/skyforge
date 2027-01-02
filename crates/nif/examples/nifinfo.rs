//! Prints the block list of a NIF, read from a loose file or from the vanilla
//! mesh archives in `SKYRIM_DATA`.
//!
//! `cargo run -p sky-nif --example nifinfo -- meshes/clutter/bucket01.nif [block-index-to-hexdump]`

use std::path::PathBuf;

use sky_nif::{Block, Nif};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("usage: nifinfo <path> [block]")?;
    let dump: Option<usize> = args.next().and_then(|s| s.parse().ok());
    let bytes = if std::path::Path::new(&path).is_file() {
        std::fs::read(&path)?
    } else {
        let data = PathBuf::from(std::env::var("SKYRIM_DATA")?);
        let vfs = sky_vfs::Vfs::builder()
            .archive(data.join("Skyrim - Meshes0.bsa"))
            .archive(data.join("Skyrim - Meshes1.bsa"))
            .build()?;
        vfs.read(&path)?.into_owned()
    };

    if let Some(i) = dump {
        hexdump_block(&bytes, i);
    }
    let nif = Nif::parse(&bytes)?;
    let h = nif.header();
    println!(
        "{} | user {} | bs {} | {} blocks | roots {:?}",
        h.header_string,
        h.user_version,
        h.bs_version,
        h.num_blocks(),
        nif.root_refs()
    );
    for v in nif.walk_with_roots() {
        let name = v.block.av_object().and_then(|a| a.name()).unwrap_or("");
        println!(
            "{:indent$}[{}] {} {name}",
            "",
            v.index,
            nif.type_name(v.index).unwrap_or("?"),
            indent = v.depth * 2
        );
        if let Block::TriShape(s) = v.block {
            println!(
                "{:indent$}  verts {} tris {} data {} desc {:#018x} skin {:?}",
                "",
                s.num_vertices,
                s.num_triangles,
                s.data_size,
                s.vertex_desc.0,
                s.skin,
                indent = v.depth * 2
            );
        }
    }
    for (i, b) in nif.blocks().iter().enumerate() {
        if let Block::Sequence(s) = b {
            println!(
                "[{i}] NiControllerSequence {:?}: {} blocks, cycle {}, freq {}, {}..{}, text keys {:?}",
                s.name,
                s.blocks.len(),
                s.cycle_type,
                s.frequency,
                s.start_time,
                s.stop_time,
                s.text_keys
            );
            for c in &s.blocks {
                println!(
                    "    node {:?} controller {:?} id {:?}",
                    c.node_name, c.controller_type, c.controller_id
                );
            }
        }
        if let Block::SkinPartition(p) = b {
            println!(
                "[{i}] NiSkinPartition: {} vertices (size {}, desc {:#018x})",
                p.vertices.len(),
                p.vertex_size,
                p.vertex_desc.0
            );
            for (j, part) in p.partitions.iter().enumerate() {
                println!(
                    "  part {j}: verts {} tris {} strips {} map {} copy {} first tri {:?} first copy {:?} map head {:?}",
                    part.num_vertices,
                    part.num_triangles,
                    part.strips.len(),
                    part.vertex_map.len(),
                    part.triangles_copy.len(),
                    part.triangles.first(),
                    part.triangles_copy.first(),
                    &part.vertex_map[..part.vertex_map.len().min(8)]
                );
            }
        }
    }
    for m in nif.meshes() {
        let m = m?;
        println!(
            "mesh [{}] {:?}: {} verts, {} tris, shader {:?}",
            m.block,
            m.name,
            m.positions.len(),
            m.indices.len() / 3,
            m.shader_property.and_then(|i| nif.type_name(i))
        );
        if let Some(s) = nif.get_ref::<sky_nif::BSLightingShaderProperty>(m.shader_property) {
            let tex = nif
                .get_ref::<sky_nif::BSShaderTextureSet>(s.texture_set)
                .and_then(|t| t.textures.first().cloned())
                .unwrap_or_default();
            println!(
                "  lit type {} f1 {:#010x} f2 {:#010x} alpha {} diffuse {tex}",
                s.shader_type, s.shader_flags1, s.shader_flags2, s.alpha
            );
        }
        if let Some(a) = nif.get_ref::<sky_nif::NiAlphaProperty>(m.alpha_property) {
            println!(
                "  NiAlphaProperty {:#06x} threshold {}",
                a.flags, a.threshold
            );
        }
        if !m.colors.is_empty() {
            // Vertex alpha values and how many vertices carry each.
            let mut hist = std::collections::BTreeMap::new();
            for c in &m.colors {
                *hist.entry(c[3]).or_insert(0u32) += 1;
            }
            let shown: Vec<String> = hist.iter().map(|(a, n)| format!("{a}:{n}")).collect();
            println!("  vertex alpha {}", shown.join(" "));
        }
    }
    Ok(())
}

/// Hex-dumps block `i` using the header's block sizes (works even when
/// the block itself fails to parse).
fn hexdump_block(bytes: &[u8], i: usize) {
    // Walk the header by hand: Nif::parse would stop at the broken block.
    // A debugging aid only, so it trusts the header (and may panic on garbage).
    let Some(start) = header_end(bytes) else {
        println!("cannot locate header end");
        return;
    };
    let (sizes, types) = start.1;
    let off: usize = start.0 + sizes.iter().take(i).map(|&s| s as usize).sum::<usize>();
    let size = sizes.get(i).copied().unwrap_or(0) as usize;
    println!(
        "block {i} ({}) at {off:#x}, {size} bytes",
        types.get(i).cloned().unwrap_or_default()
    );
    for (row, chunk) in bytes[off..off + size].chunks(16).enumerate() {
        let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
        println!("{:6x}: {}", row * 16, hex.join(" "));
    }
}

type HeaderInfo = (usize, (Vec<u32>, Vec<String>));

fn header_end(b: &[u8]) -> Option<HeaderInfo> {
    let mut p = b.iter().position(|&c| c == b'\n')? + 1;
    let u32_at = |p: usize| u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]]);
    let u16_at = |p: usize| u16::from_le_bytes([b[p], b[p + 1]]);
    p += 9;
    let nb = u32_at(p) as usize;
    p += 4;
    p += 4; // bs version
    for _ in 0..3 {
        p += 1 + b[p] as usize;
    }
    let nt = u16_at(p) as usize;
    p += 2;
    let mut tnames = Vec::new();
    for _ in 0..nt {
        let n = u32_at(p) as usize;
        tnames.push(String::from_utf8_lossy(&b[p + 4..p + 4 + n]).into_owned());
        p += 4 + n;
    }
    let types: Vec<String> = (0..nb)
        .map(|i| tnames[(u16_at(p + 2 * i) & 0x7fff) as usize].clone())
        .collect();
    p += 2 * nb;
    let sizes: Vec<u32> = (0..nb).map(|i| u32_at(p + 4 * i)).collect();
    p += 4 * nb;
    let ns = u32_at(p) as usize;
    p += 8;
    for _ in 0..ns {
        p += 4 + u32_at(p) as usize;
    }
    let ng = u32_at(p) as usize;
    p += 4 + 4 * ng;
    Some((p, (sizes, types)))
}
