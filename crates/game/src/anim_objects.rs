//! The objects idles put in actors' hands (`ANIO` records: a broom, a
//! woodchopper's axe, a tankard), as their behavior graphs ask for them.
//!
//! A graph's state or clip trigger raises `AnimObjLoad` with the editor
//! id of the record as the event's text, `AnimObjDraw` to show it (with
//! the text, one of them; without, all that are loaded) and
//! `AnimObjectUnequip` to take them away (the record's unload event, `BNAM`;
//! Creation Kit wiki, "AnimObject"; UESP, "Mod File Format/ANIO": every
//! vanilla record names that one, but `AnimObjectSeekerBook`, which names
//! `AnimObjUnequip`, and `AnimObjectLog`, which names none). The mesh
//! hangs from the node its `Prn` string names, as a shield does.
//!
//! The vanilla human graph leaves some furniture without an unload event
//! (the cooking pot and spit, the smelter, the oven, the sawmill, the
//! standing writing table, Solstheim's chisels), and would keep the spoon
//! or the shovel for good: standing up from furniture
//! ([`crate::animation::GRAPH_UP`]) takes everything away too.
//! TODO(unverified): what the original lets go on there.
//!
//! What is held comes from the graph alone and is not saved: a graph
//! started over (a load, a restart) enters its states again and they ask
//! again.
//!
//! TODO(unverified): no source says what `AnimObjectEquip` does (the table
//! drinks raise it with the tankard's name just before drawing it); it is
//! taken as a load. That `AnimObjLoad` loads without showing is read from
//! the names, and from the woodchopper's state, which loads the split logs
//! with the axe and draws them only in its chopping state.

use std::collections::HashMap;

use sky_world::World;

/// The mesh of every `ANIO` record, by lowercase editor id.
#[derive(Debug, Default)]
pub struct Models(HashMap<String, String>);

impl Models {
    pub fn read(world: &World<'_>) -> Models {
        let mut map = HashMap::new();
        // Two vanilla editor ids are two records' (Dawnguard's and
        // HearthFires' `AnimObjectDrawBlade` and `AnimObjectWoodScrap`):
        // the later in the load order. TODO(unverified): which one the
        // original takes.
        let mut ids = world.ids_with_signature(*b"ANIO");
        ids.sort();
        for id in ids {
            let found = world.with_record(id, |_, body| {
                let edid = sky_esp::Subrecords::new(body.data())
                    .filter_map(Result::ok)
                    .filter(|s| &s.signature.0 == b"EDID")
                    .map(|s| sky_records::field::text(s.data).to_ascii_lowercase())
                    .next()?;
                let model = sky_records::model::world_model(body).ok().flatten()?;
                let model = sky_vfs::normalize_path(&format!("meshes/{model}"));
                Some((edid, model))
            });
            if let Some(Ok(Some((edid, model)))) = found {
                map.insert(edid, model);
            }
        }
        Models(map)
    }

    /// The meshes of what `held` shows; a name no record has is left out.
    pub fn shown(&self, held: &Held) -> Vec<String> {
        held.drawn()
            .filter_map(|n| self.0.get(&n.to_ascii_lowercase()).cloned())
            .collect()
    }
}

/// Objects one actor holds or has loaded, at most (the woodchopper has
/// three).
pub const MAX_HELD: usize = 8;

/// What one graph has its actor hold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Held {
    /// The record's editor id, and whether it is shown.
    items: Vec<(String, bool)>,
}

impl Held {
    /// Takes in one update of the graph: the events it `raised`, and
    /// those among them that carried a text.
    pub fn follow<'a>(
        &mut self,
        raised: impl Iterator<Item = &'a str>,
        texts: impl Iterator<Item = (&'a str, &'a str)>,
    ) {
        let (mut unload, mut draw_all) = (false, false);
        for event in raised {
            unload |= is_unload(event);
            draw_all |= is_draw(event);
        }
        // What the state left takes away goes before what the state
        // entered asks for.
        if unload {
            self.clear();
        }
        for (event, name) in texts {
            let draw = is_draw(event);
            // A draw that says what it draws is not one of everything.
            draw_all &= !draw;
            if draw
                || event.eq_ignore_ascii_case("AnimObjLoad")
                || event.eq_ignore_ascii_case("AnimObjectEquip")
            {
                self.load(name, draw);
            }
        }
        if draw_all {
            self.items.iter_mut().for_each(|i| i.1 = true);
        }
    }

    fn load(&mut self, name: &str, draw: bool) {
        let full = self.items.len() >= MAX_HELD;
        let found = self
            .items
            .iter_mut()
            .find(|i| i.0.eq_ignore_ascii_case(name));
        match found {
            Some(item) => item.1 |= draw,
            None if !full => self.items.push((name.to_owned(), draw)),
            None => {}
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// The editor ids of the objects shown.
    pub fn drawn(&self) -> impl Iterator<Item = &str> {
        self.items.iter().filter(|i| i.1).map(|i| i.0.as_str())
    }

    /// Whether anything is loaded or shown.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

fn is_draw(event: &str) -> bool {
    event.eq_ignore_ascii_case("AnimObjDraw") || event.eq_ignore_ascii_case("NPCAnimObjDraw")
}

fn is_unload(event: &str) -> bool {
    event.eq_ignore_ascii_case("AnimObjectUnequip") || event.eq_ignore_ascii_case("AnimObjUnequip")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn follow(h: &mut Held, raised: &[&str], texts: &[(&str, &str)]) {
        h.follow(raised.iter().copied(), texts.iter().copied());
    }

    fn drawn(h: &Held) -> Vec<&str> {
        h.drawn().collect()
    }

    #[test]
    fn an_object_is_loaded_drawn_swapped_and_taken_away() {
        let mut h = Held::default();
        follow(&mut h, &["AnimObjLoad"], &[("AnimObjLoad", "Axe")]);
        assert!(drawn(&h).is_empty() && !h.is_empty());
        follow(&mut h, &["AnimObjDraw"], &[]);
        assert_eq!(drawn(&h), ["Axe"]);
        // The next idle's state is entered as this one is left.
        follow(
            &mut h,
            &["AnimObjectUnequip", "AnimObjDraw"],
            &[("AnimObjLoad", "Broom"), ("AnimObjDraw", "Broom")],
        );
        assert_eq!(drawn(&h), ["Broom"]);
        follow(&mut h, &["AnimObjectUnequip"], &[]);
        assert!(h.is_empty());
    }

    #[test]
    fn a_draw_that_names_one_leaves_the_rest_hidden() {
        let mut h = Held::default();
        follow(
            &mut h,
            &["AnimObjLoad", "AnimObjDraw"],
            &[
                ("AnimObjLoad", "Axe"),
                ("AnimObjLoad", "Log"),
                ("AnimObjDraw", "axe"),
            ],
        );
        assert_eq!(drawn(&h), ["Axe"]);
        for n in 0..100 {
            follow(&mut h, &[], &[("AnimObjLoad", &format!("x{n}"))]);
        }
        assert_eq!(h.items.len(), MAX_HELD);
    }
}
