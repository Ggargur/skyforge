//! Hit effects: what a blow shows and plays where it lands.
//!
//! # Model (xEdit TES5 `IPDS`/`IPCT`/`MATT`/`WEAP`/`ARMO`/`RACE`, UESP)
//!
//! A blow's look and sound come from two records: the **impact data set**
//! (`IPDS`) of what struck, and the **material** (`MATT`) of what was
//! struck. The set pairs materials with **impacts** (`IPCT`); an impact
//! has an effect model (the spray of blood, the sparks), a decal (its
//! texture set `TXST` and size, `DODT`) and sounds (`SNAM`, `NAM1`).
//!
//! What struck ([`impact_set`]):
//!
//! - a weapon's blow: the weapon's `INAM` (`WPNzBlade1HandImpactSet` for
//!   the iron sword); a shot: the bow's or crossbow's `INAM`
//!   (`WPNzArrowImpactSet`);
//! - a bash: the shield's `BIDS` (`WPNBashShieldLightImpactSet`), or the
//!   weapon's when bashing with it;
//! - bare hands: the attacker's race's `NAM5` (`WPNzUnarmedImpactSet`).
//!
//! What was struck ([`struck_material`]):
//!
//! - a blocked blow: the shield's or the blocking weapon's `BAMT`
//!   (`MaterialShieldLight`, `MaterialBlockBlade1Hand`);
//! - otherwise the target's race's `NAM4` (`MaterialSkin` for the
//!   humans, `MaterialBoneActor` for the draugr).
//!
//! The impact is the set's entry for the material ([`pick`]); a material
//! the set does not list is looked for as its parent (`MATT` `PNAM`),
//! then its parent's, and so on. The blade on skin is
//! `WPNBlade1HandVsFleshImpact`: `BloodSprayImpact01.nif`, the decal
//! `DecalBloodBladeHit`, `WPNImpactBladeVsFleshSD`; on a light shield
//! `WPNBlade1HandVsShieldLightImpact`.
//!
//! What the world is made of is met too ([`Impacts::on_material`]): a
//! collision shape names its material by the Havok id of its name
//! ([`Impacts::havok_material`]), the land by its texture
//! ([`Impacts::land_material`]).
//!
//! An actor whose base has the "doesn't bleed" flag (`ACBS` 0x10000:
//! the vanilla ghosts) leaves no blood decal ([`Impact::decal`] is not
//! used for it). TODO(unverified): what else the flag stops.
//!
//! Records are read on first use and kept: a set or an impact is read
//! once per run, so a blow costs map lookups.

use std::collections::HashMap;
use std::sync::Arc;

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_records::items::{Armo, Txst, Weap};
use sky_records::sound::{DecalData, ImpactData, Ipct, Ipds, Matt};
use sky_records::{FormRef, Race, RecordBody, RecordView};
use sky_world::World;

use crate::audio::bank::{Materials, read_defaults, read_materials};
use crate::audio::read::{LandMaterials, read_land_materials};

/// `ACBS` flag: the actor does not bleed.
pub const ACBS_DOESNT_BLEED: u32 = 0x0001_0000;

/// How deep a material's parent chain is followed.
const MAX_PARENTS: usize = 8;

/// Land cells whose materials are kept.
const MAX_LAND: usize = 32;

/// A cell's side, game units.
const CELL_SIZE: f32 = 4096.0;

/// What a blow struck with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Striker {
    /// A weapon's blow, or a shot from a bow or crossbow (the weapon).
    Weapon(GlobalFormId),
    /// A bash with a shield or a weapon.
    Bash(GlobalFormId),
    /// Bare hands: the attacker's race's.
    Unarmed,
}

/// The impact fields of a weapon or a shield.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ItemImpacts {
    /// `WEAP` `INAM`: its blows' set.
    pub impacts: Option<GlobalFormId>,
    /// `BIDS`: its bashes' set.
    pub bash: Option<GlobalFormId>,
    /// `BAMT`: what it is when it blocks.
    pub block_material: Option<GlobalFormId>,
}

/// The impact fields of a race.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RaceImpacts {
    /// `NAM4`: the material its body is.
    pub material: Option<GlobalFormId>,
    /// `NAM5`: its unarmed blows' set.
    pub unarmed: Option<GlobalFormId>,
}

/// The impact data set of a blow (see the module docs).
pub fn impact_set(
    striker: Striker,
    item: Option<&ItemImpacts>,
    attacker_race: &RaceImpacts,
) -> Option<GlobalFormId> {
    match striker {
        Striker::Weapon(_) => item?.impacts,
        Striker::Bash(_) => item?.bash,
        Striker::Unarmed => attacker_race.unarmed,
    }
}

/// The material a blow struck: the blocking shield's or weapon's, else
/// the target's body's.
pub fn struck_material(
    blocked_with: Option<&ItemImpacts>,
    target_race: &RaceImpacts,
) -> Option<GlobalFormId> {
    blocked_with
        .and_then(|b| b.block_material)
        .or(target_race.material)
}

/// The impact a set gives `material`: its own entry, else its nearest
/// ancestor's (`parent` names a material's parent).
pub fn pick(
    set: &HashMap<GlobalFormId, GlobalFormId>,
    material: GlobalFormId,
    parent: &dyn Fn(GlobalFormId) -> Option<GlobalFormId>,
) -> Option<GlobalFormId> {
    let mut m = material;
    for _ in 0..=MAX_PARENTS {
        if let Some(&i) = set.get(&m) {
            return Some(i);
        }
        m = parent(m)?;
    }
    None
}

/// A decal: its textures and size.
#[derive(Debug, Clone, PartialEq)]
pub struct Decal {
    /// `TX00`, as stored (relative to `textures\`).
    pub diffuse: String,
    /// `TX01`.
    pub normal: Option<String>,
    /// The texture set's `DODT`, else the impact's.
    pub data: DecalData,
}

/// The decal a texture set (`TXST` with a `DODT`) is drawn as.
pub(crate) fn texture_decal(world: &World<'_>, set: GlobalFormId) -> Option<Decal> {
    read(world, set, |_, body, localized, _| {
        let t = Txst::decode(body, localized).ok()?;
        Some(Decal {
            diffuse: t.textures[0].as_deref()?.to_owned(),
            normal: t.textures[1].as_deref().map(str::to_owned),
            data: t.decal?,
        })
    })
}

/// An impact (`IPCT`), read.
#[derive(Debug, Clone, PartialEq)]
pub struct Impact {
    pub id: GlobalFormId,
    pub edid: String,
    /// `MODL`: the effect model, as stored (relative to `meshes\`).
    pub model: Option<String>,
    pub data: ImpactData,
    /// `None` for an impact without decal data.
    pub decal: Option<Decal>,
    /// `SNAM`, `NAM1` (`SNDR`).
    pub sound: Option<GlobalFormId>,
    pub sound2: Option<GlobalFormId>,
}

/// The impact sets, impacts, materials and the item and race fields
/// they hang from, read on first use (see the module docs).
pub struct Impacts {
    world: Arc<World<'static>>,
    sets: HashMap<GlobalFormId, Option<Arc<HashMap<GlobalFormId, GlobalFormId>>>>,
    impacts: HashMap<GlobalFormId, Option<Arc<Impact>>>,
    parents: HashMap<GlobalFormId, Option<GlobalFormId>>,
    items: HashMap<GlobalFormId, ItemImpacts>,
    races: HashMap<GlobalFormId, RaceImpacts>,
    /// Addon nodes (`ADDN`): their index (`DATA`) and model (`MODL`).
    addons: Option<Arc<HashMap<i32, String>>>,
    materials: Option<Materials>,
    land: HashMap<(GlobalFormId, i32, i32), LandMaterials>,
    default_land: Option<Option<GlobalFormId>>,
}

/// Decodes the winning record `id` as `V` and maps it with a resolver of
/// its plugin's form references.
fn read<T>(
    world: &World<'_>,
    id: GlobalFormId,
    f: impl FnOnce(
        [u8; 4],
        &RecordBody<'_>,
        bool,
        &dyn Fn(Option<FormRef>) -> Option<GlobalFormId>,
    ) -> Option<T>,
) -> Option<T> {
    world
        .with_record(id, |info, body| {
            let order = world.load_order();
            let res = |r: Option<FormRef>| {
                r.filter(|r| !r.is_null())
                    .and_then(|r| order.resolve(info.plugin, r.raw()).ok())
            };
            f(info.signature.0, body, info.localized, &res)
        })?
        .ok()?
}

impl Impacts {
    pub fn new(world: Arc<World<'static>>) -> Impacts {
        Impacts {
            world,
            sets: HashMap::new(),
            impacts: HashMap::new(),
            parents: HashMap::new(),
            items: HashMap::new(),
            races: HashMap::new(),
            addons: None,
            materials: None,
            land: HashMap::new(),
            default_land: None,
        }
    }

    /// The addon nodes (`ADDN`) by index: an effect model's
    /// `BSValueNode` named `AddOnNode<N>` stands for the model of the
    /// addon whose `DATA` is its value (`BloodSprayImpact01.nif` holds
    /// nodes 2, 41 and 42; 41 is `MPS\MPSBloodSplatImpact02.nif`). Read
    /// once.
    pub fn addons(&mut self) -> Arc<HashMap<i32, String>> {
        if let Some(a) = &self.addons {
            return Arc::clone(a);
        }
        let world = Arc::clone(&self.world);
        let mut map = HashMap::new();
        for id in world.ids_with_signature(*b"ADDN") {
            let got = world
                .with_record(id, |_, body| {
                    let (mut model, mut index) = (None, None);
                    for s in sky_esp::Subrecords::new(body.data()).map_while(Result::ok) {
                        match &s.signature.0 {
                            b"MODL" => model = Some(sky_esp::decode_zstring(s.data)),
                            b"DATA" if s.data.len() >= 4 => {
                                index = Some(i32::from_le_bytes([
                                    s.data[0], s.data[1], s.data[2], s.data[3],
                                ]));
                            }
                            _ => {}
                        }
                    }
                    Some((index?, model?))
                })
                .and_then(|r| r.ok())
                .flatten();
            if let Some((i, m)) = got {
                map.insert(i, m);
            }
        }
        let map = Arc::new(map);
        self.addons = Some(Arc::clone(&map));
        map
    }

    /// A weapon's or an armor's (a shield's) impact fields.
    pub fn item(&mut self, id: GlobalFormId) -> ItemImpacts {
        if let Some(i) = self.items.get(&id) {
            return *i;
        }
        let w = &*self.world;
        let got = read(w, id, |sig, body, loc, res| match &sig {
            b"WEAP" => {
                let r = Weap::decode(body, loc).ok()?;
                Some(ItemImpacts {
                    impacts: res(r.impacts),
                    bash: res(r.bash_impacts),
                    block_material: res(r.block_material),
                })
            }
            b"ARMO" => {
                let r = Armo::decode(body, loc).ok()?;
                Some(ItemImpacts {
                    impacts: None,
                    bash: res(r.bash_impacts),
                    block_material: res(r.block_material),
                })
            }
            _ => None,
        })
        .unwrap_or_default();
        self.items.insert(id, got);
        got
    }

    /// A race's impact fields.
    pub fn race(&mut self, id: GlobalFormId) -> RaceImpacts {
        if let Some(r) = self.races.get(&id) {
            return *r;
        }
        let got = read(&self.world, id, |_, body, loc, res| {
            let r = Race::decode(body, loc).ok()?;
            Some(RaceImpacts {
                material: res(r.impact_material),
                unarmed: res(r.unarmed_impacts),
            })
        })
        .unwrap_or_default();
        self.races.insert(id, got);
        got
    }

    /// An impact data set: material to impact.
    pub fn set(&mut self, id: GlobalFormId) -> Option<Arc<HashMap<GlobalFormId, GlobalFormId>>> {
        if let Some(s) = self.sets.get(&id) {
            return s.clone();
        }
        let got = read(&self.world, id, |_, body, loc, res| {
            let s = Ipds::decode(body, loc).ok()?;
            let mut map = HashMap::new();
            for (m, i) in &s.impacts {
                if let (Some(m), Some(i)) = (res(Some(*m)), res(Some(*i))) {
                    map.entry(m).or_insert(i);
                }
            }
            Some(Arc::new(map))
        });
        self.sets.insert(id, got.clone());
        got
    }

    /// A material's parent (`MATT` `PNAM`).
    pub fn parent(&mut self, material: GlobalFormId) -> Option<GlobalFormId> {
        if let Some(p) = self.parents.get(&material) {
            return *p;
        }
        let got = read(&self.world, material, |_, body, loc, res| {
            res(Matt::decode(body, loc).ok()?.parent)
        });
        self.parents.insert(material, got);
        got
    }

    /// An impact, read.
    pub fn impact(&mut self, id: GlobalFormId) -> Option<Arc<Impact>> {
        if let Some(i) = self.impacts.get(&id) {
            return i.clone();
        }
        let w = Arc::clone(&self.world);
        let got = read(&w, id, |_, body, loc, res| {
            let i = Ipct::decode(body, loc).ok()?;
            let decal = if i.has_decal() {
                res(i.texture_set).and_then(|t| {
                    read(&w, t, |_, tb, tl, _| {
                        let t = Txst::decode(tb, tl).ok()?;
                        Some(Decal {
                            diffuse: t.textures[0].as_deref()?.to_owned(),
                            normal: t.textures[1].as_deref().map(str::to_owned),
                            data: t.decal.or(i.decal)?,
                        })
                    })
                })
            } else {
                None
            };
            Some(Arc::new(Impact {
                id,
                edid: i.edid.to_string(),
                model: i.model.as_deref().map(str::to_owned),
                data: i.data.unwrap_or_default(),
                decal,
                sound: res(i.sound),
                sound2: res(i.sound2),
            }))
        });
        self.impacts.insert(id, got.clone());
        got
    }

    /// The impact of a blow by `striker` (from an attacker of
    /// `attacker_race`) on a target of `target_race`, blocked with
    /// `blocked_with` (a shield or a weapon), if any.
    pub fn blow(
        &mut self,
        striker: Striker,
        attacker_race: Option<GlobalFormId>,
        target_race: Option<GlobalFormId>,
        blocked_with: Option<GlobalFormId>,
    ) -> Option<Arc<Impact>> {
        let item = match striker {
            Striker::Weapon(w) | Striker::Bash(w) => Some(self.item(w)),
            Striker::Unarmed => None,
        };
        let attacker = attacker_race.map(|r| self.race(r)).unwrap_or_default();
        let set_id = impact_set(striker, item.as_ref(), &attacker)?;
        let set = self.set(set_id)?;
        let target = target_race.map(|r| self.race(r)).unwrap_or_default();
        let block = blocked_with.map(|b| self.item(b));
        let material = struck_material(block.as_ref(), &target)?;
        self.of_set(&set, material)
    }

    /// The impact of `striker` on `material`: a blow or an arrow that
    /// meets the world.
    pub fn on_material(
        &mut self,
        striker: Striker,
        attacker_race: Option<GlobalFormId>,
        material: GlobalFormId,
    ) -> Option<Arc<Impact>> {
        let item = match striker {
            Striker::Weapon(w) | Striker::Bash(w) => Some(self.item(w)),
            Striker::Unarmed => None,
        };
        let attacker = attacker_race.map(|r| self.race(r)).unwrap_or_default();
        let set = self.set(impact_set(striker, item.as_ref(), &attacker)?)?;
        self.of_set(&set, material)
    }

    /// The impact `set` gives `material` or its nearest ancestor.
    fn of_set(
        &mut self,
        set: &HashMap<GlobalFormId, GlobalFormId>,
        material: GlobalFormId,
    ) -> Option<Arc<Impact>> {
        // The parents are read as the walk needs them.
        let mut chain = vec![material];
        while chain.len() <= MAX_PARENTS {
            let last = *chain.last()?;
            if set.contains_key(&last) {
                break;
            }
            match self.parent(last) {
                Some(p) if !chain.contains(&p) => chain.push(p),
                _ => break,
            }
        }
        let parents: HashMap<GlobalFormId, GlobalFormId> =
            chain.windows(2).map(|w| (w[0], w[1])).collect();
        let id = pick(set, material, &|m| parents.get(&m).copied())?;
        self.impact(id)
    }

    /// The material (`MATT`) of the Havok material id a collision shape
    /// carries. All of them are read once, at the first call.
    pub fn havok_material(&mut self, id: u32) -> Option<GlobalFormId> {
        let world = &self.world;
        let all = self.materials.get_or_insert_with(|| read_materials(world));
        all.by_havok.get(&id).copied()
    }

    /// The material of the land of `worldspace` at `at`: that of the
    /// texture showing most there, else the default land material
    /// (`DOBJ` `DLMT`). A cell is read once; 32 are kept.
    pub fn land_material(&mut self, worldspace: GlobalFormId, at: Vec3) -> Option<GlobalFormId> {
        let (gx, gy) = ((at.x / CELL_SIZE).floor(), (at.y / CELL_SIZE).floor());
        let key = (worldspace, gx as i32, gy as i32);
        if self.land.len() >= MAX_LAND && !self.land.contains_key(&key) {
            self.land.clear();
        }
        let world = &self.world;
        let land = self
            .land
            .entry(key)
            .or_insert_with(|| read_land_materials(world, worldspace, key.1, key.2));
        land.at(at.x - gx * CELL_SIZE, at.y - gy * CELL_SIZE)
            .or_else(|| {
                *self
                    .default_land
                    .get_or_insert_with(|| read_defaults(world).land_material)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(x: u32) -> GlobalFormId {
        GlobalFormId(u64::from(x))
    }

    const SKIN: u32 = 0x12F3F;
    const BONE_ACTOR: u32 = 0xF0EA8;
    const SHIELD_LIGHT: u32 = 0x16978;
    const BLOCK_BLADE: u32 = 0x774C2;
    const FLESH: u32 = 0x13CAD;
    const DRAUGR_FLESH: u32 = 0x3E0001;
    const VS_SHIELD: u32 = 0x3E0002;
    const VS_BLOCK: u32 = 0x3E0003;

    /// `WPNzBlade1HandImpactSet`, cut down.
    fn blade_set() -> HashMap<GlobalFormId, GlobalFormId> {
        [
            (SKIN, FLESH),
            (BONE_ACTOR, DRAUGR_FLESH),
            (SHIELD_LIGHT, VS_SHIELD),
            (BLOCK_BLADE, VS_BLOCK),
        ]
        .into_iter()
        .map(|(m, i)| (g(m), g(i)))
        .collect()
    }

    const SWORD: ItemImpacts = ItemImpacts {
        impacts: Some(GlobalFormId(0x13CAC)),
        bash: Some(GlobalFormId(0x183FF)),
        block_material: Some(GlobalFormId(BLOCK_BLADE as u64)),
    };
    const SHIELD: ItemImpacts = ItemImpacts {
        impacts: None,
        bash: Some(GlobalFormId(0x1BA9D)),
        block_material: Some(GlobalFormId(SHIELD_LIGHT as u64)),
    };
    const NORD: RaceImpacts = RaceImpacts {
        material: Some(GlobalFormId(SKIN as u64)),
        unarmed: Some(GlobalFormId(0xC190F)),
    };
    const DRAUGR: RaceImpacts = RaceImpacts {
        material: Some(GlobalFormId(BONE_ACTOR as u64)),
        unarmed: Some(GlobalFormId(0xC190F)),
    };

    #[test]
    fn the_set_is_the_weapons_the_shields_bash_or_the_races_fists() {
        let sword = Striker::Weapon(g(0x12EB7));
        assert_eq!(impact_set(sword, Some(&SWORD), &NORD), SWORD.impacts);
        let bash = Striker::Bash(g(0x12EB6));
        assert_eq!(impact_set(bash, Some(&SHIELD), &NORD), SHIELD.bash);
        assert_eq!(impact_set(bash, Some(&SWORD), &NORD), SWORD.bash);
        assert_eq!(impact_set(Striker::Unarmed, None, &NORD), NORD.unarmed);
        // A weapon without a set shows nothing.
        assert_eq!(
            impact_set(sword, Some(&ItemImpacts::default()), &NORD),
            None
        );
        assert_eq!(impact_set(sword, None, &NORD), None);
    }

    #[test]
    fn the_material_is_the_blockers_else_the_body() {
        assert_eq!(struck_material(None, &NORD), NORD.material);
        assert_eq!(struck_material(None, &DRAUGR), DRAUGR.material);
        assert_eq!(struck_material(Some(&SHIELD), &NORD), SHIELD.block_material);
        assert_eq!(struck_material(Some(&SWORD), &NORD), SWORD.block_material);
        // A blocker without a block material: the body.
        assert_eq!(
            struck_material(Some(&ItemImpacts::default()), &NORD),
            NORD.material
        );
    }

    /// Weapon x material: a sword on a Nord bleeds, on a draugr it is
    /// the draugr's flesh, on a shield or a blocking blade it is theirs.
    #[test]
    fn weapon_and_material_pick_the_impact() {
        let set = blade_set();
        let none = |_: GlobalFormId| None;
        let on = |blocked: Option<&ItemImpacts>, race: &RaceImpacts| {
            pick(&set, struck_material(blocked, race)?, &none)
        };
        assert_eq!(on(None, &NORD), Some(g(FLESH)));
        assert_eq!(on(None, &DRAUGR), Some(g(DRAUGR_FLESH)));
        assert_eq!(on(Some(&SHIELD), &NORD), Some(g(VS_SHIELD)));
        assert_eq!(on(Some(&SWORD), &DRAUGR), Some(g(VS_BLOCK)));
    }

    #[test]
    fn an_unlisted_material_takes_its_parents_impact() {
        let set = blade_set();
        // SkinSmall -> Skin; a loop or a dead end is nothing.
        let small = g(0x99);
        let parent = |m: GlobalFormId| (m == small).then_some(g(SKIN));
        assert_eq!(pick(&set, small, &parent), Some(g(FLESH)));
        assert_eq!(pick(&set, g(0x98), &parent), None);
        let looped = |m: GlobalFormId| Some(m);
        assert_eq!(pick(&set, g(0x98), &looped), None);
    }
}
