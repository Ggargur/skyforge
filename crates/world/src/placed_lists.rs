//! Lists of placed references that depend on nothing but the plugins, each
//! built once, on first use.

use std::collections::HashMap;

use sky_loadorder::GlobalFormId;
use sky_records::world::Achr;
use sky_records::{RecordBody, RecordView};

use crate::World;

/// Record header flags.
const DELETED: u32 = 0x20;
const PERSISTENT: u32 = 0x400;

impl World<'_> {
    /// Every persistent reference and actor that is not deleted: the
    /// `REFR`s, then the `ACHR`s, each in FormID order. Reads the record
    /// headers, and the data of the compressed records only.
    pub fn persistent_references(&self) -> &[GlobalFormId] {
        self.persistent_references.get_or_init(|| {
            let mut out = Vec::new();
            for sig in [*b"REFR", *b"ACHR"] {
                let ids = self.ids_with_signature(sig).into_iter();
                out.extend(ids.filter(|&id| self.is_persistent(id)));
            }
            out
        })
    }

    fn is_persistent(&self, id: GlobalFormId) -> bool {
        let Some(Ok(record)) = self.record(id) else {
            return false;
        };
        record.flags() & (PERSISTENT | DELETED) == PERSISTENT
            // One whose data does not inflate is no reference.
            && (!record.is_compressed() || RecordBody::new(&record).is_ok())
    }

    /// The placed reference of unique actor `npc`: the first `ACHR` in
    /// FormID order whose base it is.
    pub fn unique_reference(&self, npc: GlobalFormId) -> Option<GlobalFormId> {
        let all = self.unique_references.get_or_init(|| {
            let order = self.load_order();
            let mut map = HashMap::new();
            for id in self.ids_with_signature(*b"ACHR") {
                let base = self.with_record(id, |info, body| {
                    let achr = Achr::decode(body, false).ok()?;
                    achr.0.base?.resolve(order, info.plugin).ok()
                });
                if let Some(Ok(Some(base))) = base {
                    map.entry(base).or_insert(id);
                }
            }
            map
        });
        all.get(&npc).copied()
    }
}

#[cfg(test)]
mod tests {
    use sky_esp::testutil::{compressed_record, group, record, sub, tes4};
    use sky_loadorder::GlobalFormId;

    use crate::testutil::world_of;

    const PERSISTENT: u32 = 0x400;
    const DELETED: u32 = 0x20;
    const COMPRESSED: u32 = 0x0004_0000;

    fn plugin(records: &[Vec<u8>]) -> Vec<u8> {
        let mut out = tes4(1, 0, &[], None);
        out.extend(group(*b"CELL", 0, &records.concat()));
        out
    }

    fn base(npc: u32) -> Vec<u8> {
        sub(b"NAME", &npc.to_le_bytes())
    }

    fn g(n: u32) -> GlobalFormId {
        GlobalFormId::new(0, n)
    }

    #[test]
    fn persistent_references_are_the_references_then_the_actors() {
        let w = world_of(vec![(
            "A.esm",
            plugin(&[
                record(b"ACHR", PERSISTENT, 0x801, &base(7)),
                record(b"REFR", PERSISTENT, 0x803, &base(9)),
                record(b"REFR", PERSISTENT, 0x802, &base(9)),
                record(b"REFR", 0, 0x804, &base(9)),
                record(b"REFR", PERSISTENT | DELETED, 0x805, &base(9)),
                compressed_record(b"REFR", PERSISTENT | COMPRESSED, 0x806, &base(9)),
                // Says it is compressed and is not: unreadable.
                record(b"REFR", PERSISTENT | COMPRESSED, 0x807, &base(9)),
            ]),
        )])
        .expect("world");
        assert_eq!(
            w.persistent_references(),
            [g(0x802), g(0x803), g(0x806), g(0x801)]
        );
    }

    #[test]
    fn a_unique_actors_reference_is_the_first_by_form_id() {
        let w = world_of(vec![(
            "A.esm",
            plugin(&[
                record(b"ACHR", 0, 0x803, &base(0x10)),
                record(b"ACHR", 0, 0x802, &base(0x10)),
                record(b"REFR", 0, 0x801, &base(0x10)),
                record(b"ACHR", 0, 0x804, &[]),
            ]),
        )])
        .expect("world");
        assert_eq!(w.unique_reference(g(0x10)), Some(g(0x802)));
        assert_eq!(w.unique_reference(g(0x11)), None);
    }
}
