use std::path::PathBuf;
#[test]
#[ignore]
fn scratch() {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA").unwrap());
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("cell");
    let out = PathBuf::from(
        "/tmp/claude-1000/-home-tavarinho-skyrim-decomp/d4615015-2b56-4ce0-ac5a-b69506c1f5ad/scratchpad",
    );
    for p in [
        "textures\\blood\\screenbloodalpha01opt.dds",
        "textures\\blood\\screenbloodcolor01opt.dds",
        "textures\\blood\\fxbloodflare.dds",
    ] {
        let b = setup.vfs.read(p).expect(p);
        let d = sky_dds::Dds::parse(&b).expect("dds");
        let rgba = d.decode_rgba8(0, 0).expect("decode");
        eprintln!("{p}: {}x{} {:?}", d.width(), d.height(), d.format());
        let name = p.rsplit('\\').next().unwrap();
        std::fs::write(out.join(format!("{name}.rgba")), &rgba).unwrap();
        std::fs::write(
            out.join(format!("{name}.dim")),
            format!("{} {}", d.width(), d.height()),
        )
        .unwrap();
    }
}
