//! FaceGen head paths over synthetic load orders.

use sky_esp::Plugin;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::{GlobalFormId, LoadOrder, PluginInfo};
use sky_world::World;

fn npc(id: u32, edid: &str) -> Vec<u8> {
    record(b"NPC_", 0, id, &sub(b"EDID", &zstr(edid)))
}

fn plugin(flags: u32, masters: &[&str], npcs: &[Vec<u8>]) -> Vec<u8> {
    let mut f = tes4(flags, npcs.len() as i32, masters, None);
    if !npcs.is_empty() {
        f.extend(group(*b"NPC_", 0, &npcs.concat()));
    }
    f
}

fn build<'a>(files: &'a [(&'a str, Vec<u8>)]) -> World<'a> {
    let infos = files
        .iter()
        .map(|(n, d)| PluginInfo::from_bytes(*n, d).expect("info"))
        .collect();
    let names: Vec<String> = files.iter().map(|(n, _)| (*n).to_owned()).collect();
    let (order, report) = LoadOrder::build(infos, &names);
    assert!(report.is_clean(), "{report:?}");
    let plugins = files
        .iter()
        .map(|(_, d)| Plugin::from_bytes(d).expect("plugin"))
        .collect();
    World::build(order, plugins).expect("world")
}

const DIR: &str = "meshes/actors/character/facegendata/facegeom";

/// The defining plugin's file first, then the overriding plugins' from
/// the last one back; plugins that do not touch the NPC are not tried.
#[test]
fn facegen_paths_try_the_defining_plugin_then_overrides_last_first() {
    let files = [
        ("Base.esm", plugin(1, &[], &[npc(0x800, "Guard")])),
        (
            "Patch.esp",
            plugin(0, &["Base.esm"], &[npc(0x800, "GuardPatched")]),
        ),
        ("Other.esp", plugin(0, &["Base.esm"], &[])),
        (
            "Mod.esp",
            plugin(
                0,
                &["Base.esm"],
                &[npc(0x800, "GuardMod"), npc(0x0100_0900, "New")],
            ),
        ),
    ];
    let w = build(&files);
    assert_eq!(
        w.facegen_paths(GlobalFormId::new(0, 0x800)),
        [
            format!("{DIR}/base.esm/00000800.nif"),
            format!("{DIR}/mod.esp/00000800.nif"),
            format!("{DIR}/patch.esp/00000800.nif"),
        ]
    );
    // An NPC a plugin adds: only that plugin's file.
    assert_eq!(
        w.facegen_paths(GlobalFormId::new(3, 0x900)),
        [format!("{DIR}/mod.esp/00000900.nif")]
    );
}
