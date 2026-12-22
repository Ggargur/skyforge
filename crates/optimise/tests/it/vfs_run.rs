use sky_bsa::{Archive, ArchiveWriter, Version};
use sky_dds::{Dds, Format};
use sky_optimise::ddswrite::{DdsImage, OutFormat};
use sky_optimise::{Decision, Options, optimise_vfs};
use sky_vfs::Vfs;

fn bgrx(w: u32, h: u32) -> Vec<u8> {
    let mut px = Vec::new();
    for y in 0..h {
        for x in 0..w {
            px.extend_from_slice(&[
                (60 + (x + y) / 2) as u8,
                (80 + y) as u8,
                (100 + x) as u8,
                255,
            ]);
        }
    }
    DdsImage {
        format: OutFormat::Bgrx8,
        srgb: false,
        width: w,
        height: h,
        mips: 1,
        cubemap: false,
        surfaces: &[px],
    }
    .to_bytes()
}

#[test]
fn cache_archive_overrides_vanilla_without_touching_it() {
    let dir = tempfile::tempdir().expect("tmp");
    let big = bgrx(32, 32);
    let mut w = ArchiveWriter::new(Version::V105);
    w.add("textures/a/one_d.dds", big.clone()).expect("add");
    w.add("textures/a/two_n.dds", big.clone()).expect("add");
    w.add("meshes/skip.nif", vec![1, 2, 3]).expect("add");
    let src = dir.path().join("Vanilla.bsa");
    std::fs::write(&src, w.write_to_vec().expect("bsa")).expect("write");
    let loose = dir.path().join("loose");
    std::fs::create_dir_all(loose.join("textures/b")).expect("mkdir");
    std::fs::write(loose.join("textures/b/three_d.dds"), &big).expect("write");
    let original = std::fs::read(&src).expect("read");

    let vfs = Vfs::builder()
        .archive(&src)
        .loose_dir(&loose)
        .build()
        .expect("vfs");
    let run = optimise_vfs(&vfs, &Options::default(), None).expect("run");
    assert_eq!(run.report.files.len(), 3);
    assert_eq!(run.converted_count(), 3);
    let s = run.report.summary();
    assert!(s.bytes_after * 4 < s.bytes_before);
    assert!(s.psnr_min >= 36.0);

    let cache = dir.path().join("Skyforge - Optimised.bsa");
    run.write(&cache).expect("cache");
    assert_eq!(std::fs::read(&src).expect("read"), original);

    let a = Archive::open(&cache).expect("open cache");
    assert!(a.get("textures/a/one_d.dds").is_some());
    assert!(a.get("textures/b/three_d.dds").is_some());

    let vfs2 = Vfs::builder()
        .archive(&src)
        .archive(&cache)
        .build()
        .expect("vfs2");
    let data = vfs2.read("textures/a/one_d.dds").expect("read");
    assert_eq!(Dds::parse(&data).expect("dds").format(), Format::Bc1);
    let n = vfs2.read("textures/a/two_n.dds").expect("read");
    assert_eq!(Dds::parse(&n).expect("dds").format(), Format::Bc7);
    // The vanilla archive on its own still serves the uncompressed original.
    let v = Vfs::builder().archive(&src).build().expect("vfs");
    assert_eq!(&*v.read("textures/a/one_d.dds").expect("read"), &big[..]);
    assert!(matches!(
        run.report.files[0].decision,
        Decision::Converted { .. }
    ));
}

#[test]
fn limit_restricts_files() {
    let dir = tempfile::tempdir().expect("tmp");
    let mut w = ArchiveWriter::new(Version::V105);
    for i in 0..5 {
        w.add(&format!("textures/t{i}_d.dds"), bgrx(16, 16))
            .expect("add");
    }
    let src = dir.path().join("V.bsa");
    std::fs::write(&src, w.write_to_vec().expect("bsa")).expect("write");
    let vfs = Vfs::builder().archive(&src).build().expect("vfs");
    let run = optimise_vfs(&vfs, &Options::default(), Some(2)).expect("run");
    assert_eq!(run.report.files.len(), 2);
}
