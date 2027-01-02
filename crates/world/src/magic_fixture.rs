//! Synthetic magic records for downstream tests: effects, spells,
//! enchantments, a scroll, potions and projectiles, shaped after the
//! vanilla ones (Flames, Firebolt, Healing...). Every form reference is to
//! the plugin itself, so the plugin must have no masters.

use sky_esp::testutil::{group, record, sub, tes4, zstr};

// Actor value indices (xEdit's enumeration).
pub const AV_DESTRUCTION: i32 = 20;
pub const AV_ILLUSION: i32 = 21;
pub const AV_RESTORATION: i32 = 22;
pub const AV_ALTERATION: i32 = 18;
pub const AV_HEALTH: i32 = 24;
pub const AV_MAGICKA: i32 = 25;
pub const AV_DAMAGE_RESIST: i32 = 39;
pub const AV_POISON_RESIST: i32 = 40;
pub const AV_FIRE_RESIST: i32 = 41;
pub const AV_SHOCK_RESIST: i32 = 42;
pub const AV_FROST_RESIST: i32 = 43;
pub const AV_PARALYSIS: i32 = 53;

// Magic effects.
pub const FIRE_EFFECT: u32 = 0x1810;
pub const FIREBOLT_EFFECT: u32 = 0x1811;
pub const HEAL_EFFECT: u32 = 0x1812;
pub const FORTIFY_HEALTH_EFFECT: u32 = 0x1813;
pub const ARMOR_EFFECT: u32 = 0x1814;
pub const RESIST_FROST_EFFECT: u32 = 0x1815;
pub const WEAKNESS_FIRE_EFFECT: u32 = 0x1816;
pub const PARALYSIS_EFFECT: u32 = 0x1817;
pub const CALM_EFFECT: u32 = 0x1818;
pub const FEAR_EFFECT: u32 = 0x1819;
pub const FRENZY_EFFECT: u32 = 0x181A;
pub const LIGHT_EFFECT: u32 = 0x181B;
pub const CLOAK_EFFECT: u32 = 0x181C;
pub const SCRIPT_EFFECT: u32 = 0x181D;
pub const SPARKS_EFFECT: u32 = 0x181E;
pub const ABSORB_EFFECT: u32 = 0x181F;
pub const FROST_EFFECT: u32 = 0x1820;
pub const GIANTS_ONLY_EFFECT: u32 = 0x1821;
/// Unrelenting Force's stagger: aimed, fired and forgotten, as a cone.
pub const PUSH_EFFECT: u32 = 0x1822;
/// A ward: accumulates `WardPower` while held.
pub const WARD_EFFECT: u32 = 0x1823;
/// Summons [`ATRONACH`].
pub const SUMMON_EFFECT: u32 = 0x1824;
pub const KEYWORD: u32 = 0x1828;
/// `WardPower`.
pub const AV_WARD_POWER: i32 = 63;
pub const AV_CONJURATION: i32 = 19;

// Spells.
/// Concentration, aimed: 8 fire damage a second, 14 magicka a second.
pub const FLAMES: u32 = 0x1840;
/// [`FLAMES`] with half a second to charge.
pub const FLAMES_SLOW: u32 = 0x1872;
/// Fire and forget, aimed: 25 fire damage, 41 magicka, half a second to
/// charge.
pub const FIREBOLT: u32 = 0x1841;
/// Firebolt with 40 damage in 15 feet.
pub const FIREBALL: u32 = 0x1842;
/// Concentration, self: 10 health a second, 12 magicka a second.
pub const HEALING: u32 = 0x1843;
/// Fire and forget, self: 50 health.
pub const FAST_HEALING: u32 = 0x1844;
/// 40 armor for 60 seconds (a peak modifier).
pub const OAKFLESH: u32 = 0x1845;
/// 60 armor for 60 seconds.
pub const STONEFLESH: u32 = 0x1846;
/// An ability: 50% frost resistance.
pub const FROST_ABILITY: u32 = 0x1847;
/// A lesser power: it goes in the voice slot.
pub const BATTLE_CRY: u32 = 0x1873;
/// A greater power: once a day.
pub const DAILY_POWER: u32 = 0x1874;
/// Aimed: paralysis for 10 seconds.
pub const PARALYZE: u32 = 0x1848;
/// Aimed: calms up to level 6 for 30 seconds.
pub const CALM: u32 = 0x1849;
pub const FEAR: u32 = 0x184A;
pub const FRENZY: u32 = 0x184B;
/// Self: a light for 60 seconds.
pub const CANDLELIGHT: u32 = 0x184C;
/// Self: a cloak of 10 feet for 60 seconds casting [`CLOAK_BURN`].
pub const FLAME_CLOAK: u32 = 0x184D;
pub const CLOAK_BURN: u32 = 0x184E;
/// Target actor: a scripted effect for 5 seconds.
pub const SCRIPTED: u32 = 0x184F;
/// Concentration, aimed: 8 shock damage a second to health and half that
/// to magicka.
pub const SPARKS: u32 = 0x1850;
/// Concentration, aimed: absorbs 5 health a second.
pub const DRAIN: u32 = 0x1851;
/// Aimed: 50% weakness to fire for 30 seconds.
pub const WEAKNESS: u32 = 0x1852;
/// Touch: 5 fire damage a second for 4 seconds.
pub const BURNING: u32 = 0x1853;
/// A spell with a manual cost of 99.
pub const MANUAL: u32 = 0x1854;
/// Aimed: 20 frost damage; its second effect only reaches a target with
/// over 100000 health.
pub const ICE_SPIKE: u32 = 0x1855;
/// Fortify health 50 for 10 seconds.
pub const FORTIFY: u32 = 0x1856;
/// Self: 30 armor for 60 seconds while the target has over 50 health.
pub const STEADFAST: u32 = 0x1857;
/// An ability: 25% frost resistance while the actor has under 40 health.
pub const LAST_STAND: u32 = 0x1858;
/// A flame-type projectile's spell, like [`FLAMES`] with a short range.
pub const FLAMES_PROJECTILE: u32 = 0x1891;
/// Unrelenting Force's three spells (voice, `SPIT` type 11): stagger
/// 0.75, 1.25 and 1.5 as Skyrim.esm has them.
pub const PUSH_1: u32 = 0x1859;
pub const PUSH_2: u32 = 0x185A;
pub const PUSH_3: u32 = 0x185B;
/// A stagger of magnitude 100 and nothing else (like Turn Undead's, the
/// Stagger enchantment's): it staggers, it never throws down.
pub const STAGGER_100: u32 = 0x1862;
/// A lesser ward: 40 points, concentration on self.
pub const LESSER_WARD: u32 = 0x185C;
pub const WARD_STRENGTH: f32 = 40.0;
/// Conjure Flame Atronach: 60 seconds, at the aimed spot.
pub const CONJURE_ATRONACH: u32 = 0x185D;
pub const SUMMON_SECONDS: u32 = 60;
/// The words Fus, Ro, Dah.
pub const WORD_FUS: u32 = 0x18A0;
pub const WORD_RO: u32 = 0x18A1;
pub const WORD_DAH: u32 = 0x18A2;
/// Unrelenting Force: its words, spells and recovery times (15, 20, 45).
pub const UNRELENTING_FORCE: u32 = 0x18A8;
pub const RECOVERY: [f32; 3] = [15.0, 20.0, 45.0];
/// The atronach a summon brings.
pub const ATRONACH: u32 = 0x18B0;
pub const PUSH_PROJECTILE: u32 = 0x1893;
pub const PUSH_RANGE: f32 = 1800.0;

// Enchantments, a scroll, potions.
/// A weapon's: 10 fire damage on a hit, 10 charge a hit.
pub const FIRE_ENCHANTMENT: u32 = 0x1860;
/// A staff's: casts a firebolt for 20 charge.
pub const STAFF_ENCHANTMENT: u32 = 0x1861;
pub const FIREBALL_SCROLL: u32 = 0x1868;
/// Paralysis for 5 seconds, resisted by poison resistance.
pub const PARALYSIS_POISON: u32 = 0x1870;
/// Restores 25 health.
pub const HEALTH_POTION: u32 = 0x1871;

/// A missile at [`BOLT_SPEED`], without gravity.
pub const BOLT_PROJECTILE: u32 = 0x1890;
pub const BOLT_SPEED: f32 = 2400.0;
/// A flame reaching [`FLAME_RANGE`].
pub const FLAME_PROJECTILE: u32 = 0x1892;
/// What [`FIREBOLT_EFFECT`]'s dual cast data ([`FIREBOLT_DUAL`]) flies
/// as: slower, at [`DUAL_BOLT_SPEED`].
pub const DUAL_BOLT_PROJECTILE: u32 = 0x1894;
pub const DUAL_BOLT_SPEED: f32 = 1800.0;
/// The `DUAL` of [`FIREBOLT_EFFECT`]: [`DUAL_BOLT_PROJECTILE`], scaled
/// by the effect's [`DUAL_SCALE`].
pub const FIREBOLT_DUAL: u32 = 0x18C0;
pub const DUAL_SCALE: f32 = 1.5;
/// [`FIREBOLT`] marked "no dual cast".
pub const FIREBOLT_NO_DUAL: u32 = 0x1869;
/// [`FIREBOLT`] whose effect is conditioned on `EffectWasDualCast == 1`
/// (what the Impact perk's stagger asks).
pub const FIREBOLT_IF_DUAL: u32 = 0x18C1;
/// [`FIREBOLT`] whose effect is conditioned on its target
/// `IsDualCasting == 1`.
pub const FIREBOLT_AT_DUAL_CASTER: u32 = 0x18C2;
pub const FLAME_RANGE: f32 = 600.0;

pub const HOSTILE: u32 = 0x1;
pub const RECOVER: u32 = 0x2;
pub const DETRIMENTAL: u32 = 0x4;
pub const NO_DURATION: u32 = 0x200;
pub const NO_MAGNITUDE: u32 = 0x400;
pub const NO_AREA: u32 = 0x800;

/// One `MGEF` to build.
#[derive(Clone, Default)]
pub struct Effect<'a> {
    pub id: u32,
    pub edid: &'a str,
    pub flags: u32,
    pub base_cost: f32,
    pub archetype: u32,
    pub actor_value: i32,
    pub resist: i32,
    pub skill: i32,
    pub associated: u32,
    pub projectile: u32,
    /// The `EXPL` it goes off as.
    pub explosion: u32,
    /// The `DUAL` and the dual casting scale.
    pub dual: (u32, f32),
    pub casting: u32,
    pub delivery: u32,
    pub second: (i32, f32),
    /// The skill usage multiplier (0 in most: their spells teach
    /// nothing).
    pub skill_usage: f32,
    /// Subrecords put before `DATA` (a `VMAD`), and after it (`CTDA`s).
    pub before: Vec<u8>,
    pub after: Vec<u8>,
}

pub fn mgef(e: &Effect<'_>) -> Vec<u8> {
    let mut d = vec![0u8; 152];
    let mut put = |at: usize, b: [u8; 4]| d[at..at + 4].copy_from_slice(&b);
    put(0, e.flags.to_le_bytes());
    put(4, e.base_cost.to_le_bytes());
    put(8, e.associated.to_le_bytes());
    put(12, e.skill.to_le_bytes());
    put(16, e.resist.to_le_bytes());
    put(60, e.second.1.to_le_bytes());
    put(64, e.archetype.to_le_bytes());
    put(68, e.actor_value.to_le_bytes());
    put(72, e.projectile.to_le_bytes());
    put(76, e.explosion.to_le_bytes());
    put(80, e.casting.to_le_bytes());
    put(84, e.delivery.to_le_bytes());
    put(88, e.second.0.to_le_bytes());
    put(104, e.skill_usage.to_le_bytes());
    put(108, e.dual.0.to_le_bytes());
    put(112, e.dual.1.to_le_bytes());
    let body = [
        sub(b"EDID", &zstr(e.edid)),
        e.before.clone(),
        sub(b"KSIZ", &1u32.to_le_bytes()),
        sub(b"KWDA", &KEYWORD.to_le_bytes()),
        sub(b"DATA", &d),
        e.after.clone(),
    ]
    .concat();
    record(b"MGEF", 0, e.id, &body)
}

/// A `CTDA` on the subject: `function(p1) <op> value`. `op` is xEdit's
/// comparison (0 equal, 2 greater, 4 less).
pub fn ctda(op: u8, value: f32, function: u16, p1: u32) -> Vec<u8> {
    let mut d = vec![0u8; 32];
    d[0] = op << 5;
    d[4..8].copy_from_slice(&value.to_le_bytes());
    d[8..10].copy_from_slice(&function.to_le_bytes());
    d[12..16].copy_from_slice(&p1.to_le_bytes());
    d[28..32].copy_from_slice(&(-1i32).to_le_bytes());
    sub(b"CTDA", &d)
}

/// An effect of an item: `EFID`, `EFIT` and its conditions.
pub fn effect(mgef: u32, magnitude: f32, area: u32, duration: u32, conditions: &[u8]) -> Vec<u8> {
    let mut d = magnitude.to_le_bytes().to_vec();
    d.extend(area.to_le_bytes());
    d.extend(duration.to_le_bytes());
    [
        sub(b"EFID", &mgef.to_le_bytes()),
        sub(b"EFIT", &d),
        conditions.to_vec(),
    ]
    .concat()
}

/// `SPIT` (also a scroll's).
#[derive(Clone, Copy, Default)]
pub struct Spit {
    pub cost: u32,
    pub flags: u32,
    pub kind: u32,
    pub charge_time: f32,
    pub casting: u32,
    pub delivery: u32,
    pub range: f32,
    /// The perk that halves its cost.
    pub perk: u32,
}

impl Spit {
    fn bytes(&self) -> Vec<u8> {
        let mut d = Vec::new();
        for x in [self.cost, self.flags, self.kind] {
            d.extend(x.to_le_bytes());
        }
        d.extend(self.charge_time.to_le_bytes());
        d.extend(self.casting.to_le_bytes());
        d.extend(self.delivery.to_le_bytes());
        d.extend(0.0f32.to_le_bytes());
        d.extend(self.range.to_le_bytes());
        d.extend(self.perk.to_le_bytes());
        d
    }
}

pub fn spel(id: u32, edid: &str, spit: Spit, effects: &[Vec<u8>]) -> Vec<u8> {
    let body = [
        sub(b"EDID", &zstr(edid)),
        sub(b"SPIT", &spit.bytes()),
        effects.concat(),
    ]
    .concat();
    record(b"SPEL", 0, id, &body)
}

/// An `ENCH`: `kind` 6 an enchantment, 12 a staff's.
pub fn ench(
    id: u32,
    edid: &str,
    cost: i32,
    (casting, delivery): (u32, u32),
    kind: u32,
    effects: &[Vec<u8>],
) -> Vec<u8> {
    let mut d = cost.to_le_bytes().to_vec();
    // Manual cost.
    d.extend(1u32.to_le_bytes());
    d.extend(casting.to_le_bytes());
    d.extend(100i32.to_le_bytes());
    d.extend(delivery.to_le_bytes());
    d.extend(kind.to_le_bytes());
    d.extend(0.0f32.to_le_bytes());
    d.extend(0u32.to_le_bytes());
    d.extend(0u32.to_le_bytes());
    let body = [
        sub(b"EDID", &zstr(edid)),
        sub(b"ENIT", &d),
        effects.concat(),
    ]
    .concat();
    record(b"ENCH", 0, id, &body)
}

fn alch(id: u32, edid: &str, flags: u32, effects: &[Vec<u8>]) -> Vec<u8> {
    let mut d = 10i32.to_le_bytes().to_vec();
    d.extend(flags.to_le_bytes());
    d.extend([0u8; 12]);
    let body = [
        sub(b"EDID", &zstr(edid)),
        sub(b"DATA", &0.5f32.to_le_bytes()),
        sub(b"ENIT", &d),
        effects.concat(),
    ]
    .concat();
    record(b"ALCH", 0, id, &body)
}

fn proj(id: u32, edid: &str, kind: u16, speed: f32, range: f32) -> Vec<u8> {
    let mut d = vec![0u8; 92];
    d[2..4].copy_from_slice(&kind.to_le_bytes());
    d[8..12].copy_from_slice(&speed.to_le_bytes());
    d[12..16].copy_from_slice(&range.to_le_bytes());
    record(
        b"PROJ",
        0,
        id,
        &[sub(b"EDID", &zstr(edid)), sub(b"DATA", &d)].concat(),
    )
}

/// The record groups (no `TES4` header), to put in a plugin without
/// masters. `script` is the `VMAD` of [`SCRIPT_EFFECT`].
pub fn magic_groups(script: Option<&[u8]>) -> Vec<u8> {
    let damage = |id, edid, av, resist, proj, casting| Effect {
        id,
        edid,
        flags: HOSTILE | DETRIMENTAL,
        base_cost: 1.5,
        archetype: 0,
        actor_value: av,
        resist,
        skill: AV_DESTRUCTION,
        projectile: proj,
        casting,
        delivery: 2,
        ..Effect::default()
    };
    let mind = |id, edid, archetype, flags| Effect {
        id,
        edid,
        flags,
        base_cost: 0.2,
        archetype,
        actor_value: -1,
        resist: -1,
        skill: AV_ILLUSION,
        projectile: BOLT_PROJECTILE,
        casting: 1,
        delivery: 2,
        ..Effect::default()
    };
    let plain = |id, edid, flags, archetype, av, skill| Effect {
        id,
        edid,
        flags,
        base_cost: 1.0,
        archetype,
        actor_value: av,
        resist: -1,
        skill,
        casting: 1,
        ..Effect::default()
    };
    let effects = [
        mgef(&damage(
            FIRE_EFFECT,
            "FireDamageConcAimed",
            AV_HEALTH,
            AV_FIRE_RESIST,
            FLAME_PROJECTILE,
            2,
        )),
        mgef(&Effect {
            base_cost: 1.2,
            // Nonzero, so that the scroll and the staff (which carry it)
            // teaching nothing is the item kind's doing.
            skill_usage: 1.0,
            dual: (FIREBOLT_DUAL, DUAL_SCALE),
            ..damage(
                FIREBOLT_EFFECT,
                "FireDamageFFAimed",
                AV_HEALTH,
                AV_FIRE_RESIST,
                BOLT_PROJECTILE,
                1,
            )
        }),
        mgef(&plain(
            HEAL_EFFECT,
            "RestoreHealth",
            0,
            0,
            AV_HEALTH,
            AV_RESTORATION,
        )),
        mgef(&plain(
            FORTIFY_HEALTH_EFFECT,
            "FortifyHealth",
            RECOVER,
            0,
            AV_HEALTH,
            AV_RESTORATION,
        )),
        // Armor spells share a keyword (`MagicArmorSpell`), so they do
        // not stack.
        mgef(&Effect {
            associated: KEYWORD,
            ..plain(
                ARMOR_EFFECT,
                "Armor",
                RECOVER,
                34,
                AV_DAMAGE_RESIST,
                AV_ALTERATION,
            )
        }),
        mgef(&plain(
            RESIST_FROST_EFFECT,
            "ResistFrost",
            RECOVER,
            0,
            AV_FROST_RESIST,
            -1,
        )),
        mgef(&Effect {
            flags: HOSTILE | DETRIMENTAL | RECOVER,
            projectile: BOLT_PROJECTILE,
            delivery: 2,
            ..plain(
                WEAKNESS_FIRE_EFFECT,
                "WeaknessFire",
                0,
                0,
                AV_FIRE_RESIST,
                AV_DESTRUCTION,
            )
        }),
        mgef(&Effect {
            actor_value: AV_PARALYSIS,
            resist: AV_POISON_RESIST,
            ..mind(PARALYSIS_EFFECT, "Paralyze", 21, HOSTILE | NO_MAGNITUDE)
        }),
        mgef(&mind(CALM_EFFECT, "Calm", 6, 0)),
        mgef(&mind(FEAR_EFFECT, "Fear", 7, HOSTILE)),
        mgef(&mind(FRENZY_EFFECT, "Frenzy", 8, HOSTILE)),
        mgef(&plain(
            LIGHT_EFFECT,
            "Light",
            NO_MAGNITUDE,
            12,
            -1,
            AV_ALTERATION,
        )),
        mgef(&Effect {
            associated: CLOAK_BURN,
            ..plain(CLOAK_EFFECT, "FlameCloak", 0, 35, -1, AV_DESTRUCTION)
        }),
        mgef(&Effect {
            before: script.map(|v| sub(b"VMAD", v)).unwrap_or_default(),
            delivery: 3,
            ..plain(SCRIPT_EFFECT, "Scripted", HOSTILE, 1, -1, -1)
        }),
        mgef(&Effect {
            second: (AV_MAGICKA, 0.5),
            archetype: 5,
            ..damage(
                SPARKS_EFFECT,
                "ShockDamageConcAimed",
                AV_HEALTH,
                AV_SHOCK_RESIST,
                FLAME_PROJECTILE,
                2,
            )
        }),
        mgef(&Effect {
            archetype: 4,
            ..damage(
                ABSORB_EFFECT,
                "AbsorbHealth",
                AV_HEALTH,
                -1,
                FLAME_PROJECTILE,
                2,
            )
        }),
        mgef(&damage(
            FROST_EFFECT,
            "FrostDamageFFAimed",
            AV_HEALTH,
            AV_FROST_RESIST,
            BOLT_PROJECTILE,
            1,
        )),
        mgef(&Effect {
            // GetActorValue Health > 100000 on the effect itself.
            after: ctda(2, 100_000.0, 14, AV_HEALTH as u32),
            ..damage(
                GIANTS_ONLY_EFFECT,
                "GiantsOnly",
                AV_HEALTH,
                -1,
                BOLT_PROJECTILE,
                1,
            )
        }),
        mgef(&Effect {
            projectile: PUSH_PROJECTILE,
            delivery: 2,
            ..plain(
                PUSH_EFFECT,
                "VoiceUnrelentingForceEffect",
                HOSTILE,
                33,
                -1,
                -1,
            )
        }),
        mgef(&Effect {
            skill_usage: 1.0,
            casting: 2,
            ..plain(
                WARD_EFFECT,
                "WardConcSelf",
                RECOVER,
                32,
                AV_WARD_POWER,
                AV_RESTORATION,
            )
        }),
        mgef(&Effect {
            skill_usage: 1.0,
            associated: ATRONACH,
            delivery: 4,
            ..plain(
                SUMMON_EFFECT,
                "SummonFlameAtronach",
                0,
                18,
                -1,
                AV_CONJURATION,
            )
        }),
    ]
    .concat();
    let spit = |casting, delivery| Spit {
        casting,
        delivery,
        ..Spit::default()
    };
    let spells = [
        spel(
            FLAMES,
            "Flames",
            Spit {
                cost: 14,
                ..spit(2, 2)
            },
            &[effect(FIRE_EFFECT, 8.0, 0, 1, &[])],
        ),
        spel(
            FLAMES_SLOW,
            "FlamesSlow",
            Spit {
                cost: 14,
                charge_time: 0.5,
                ..spit(2, 2)
            },
            &[effect(FIRE_EFFECT, 8.0, 0, 1, &[])],
        ),
        spel(
            FIREBOLT,
            "Firebolt",
            Spit {
                cost: 41,
                charge_time: 0.5,
                ..spit(1, 2)
            },
            &[effect(FIREBOLT_EFFECT, 25.0, 0, 0, &[])],
        ),
        spel(
            FIREBOLT_NO_DUAL,
            "FireboltNoDual",
            Spit {
                cost: 41,
                charge_time: 0.5,
                flags: sky_records::magic::SPELL_NO_DUAL_CAST,
                ..spit(1, 2)
            },
            &[effect(FIREBOLT_EFFECT, 25.0, 0, 0, &[])],
        ),
        spel(
            FIREBOLT_IF_DUAL,
            "FireboltIfDual",
            Spit {
                cost: 41,
                charge_time: 0.5,
                ..spit(1, 2)
            },
            &[effect(FIREBOLT_EFFECT, 5.0, 0, 60, &ctda(0, 1.0, 724, 0))],
        ),
        spel(
            FIREBOLT_AT_DUAL_CASTER,
            "FireboltAtDualCaster",
            Spit {
                cost: 41,
                charge_time: 0.5,
                ..spit(1, 2)
            },
            &[effect(FIREBOLT_EFFECT, 25.0, 0, 0, &ctda(0, 1.0, 627, 0))],
        ),
        spel(
            FIREBALL,
            "Fireball",
            Spit {
                charge_time: 0.5,
                ..spit(1, 2)
            },
            &[effect(FIREBOLT_EFFECT, 40.0, 15, 0, &[])],
        ),
        spel(
            HEALING,
            "Healing",
            spit(2, 0),
            &[effect(HEAL_EFFECT, 10.0, 0, 1, &[])],
        ),
        spel(
            FAST_HEALING,
            "FastHealing",
            spit(1, 0),
            &[effect(HEAL_EFFECT, 50.0, 0, 0, &[])],
        ),
        spel(
            OAKFLESH,
            "Oakflesh",
            spit(1, 0),
            &[effect(ARMOR_EFFECT, 40.0, 0, 60, &[])],
        ),
        spel(
            STONEFLESH,
            "Stoneflesh",
            spit(1, 0),
            &[effect(ARMOR_EFFECT, 60.0, 0, 60, &[])],
        ),
        spel(
            FROST_ABILITY,
            "AbFrostResist",
            Spit {
                kind: 4,
                ..spit(0, 0)
            },
            &[effect(RESIST_FROST_EFFECT, 50.0, 0, 0, &[])],
        ),
        spel(
            DAILY_POWER,
            "DailyPower",
            Spit {
                kind: 2,
                ..spit(0, 0)
            },
            &[effect(RESIST_FROST_EFFECT, 1.0, 0, 30, &[])],
        ),
        spel(
            BATTLE_CRY,
            "BattleCry",
            Spit {
                kind: 3,
                ..spit(0, 0)
            },
            &[effect(RESIST_FROST_EFFECT, 1.0, 0, 30, &[])],
        ),
        spel(
            PARALYZE,
            "Paralyze",
            spit(1, 2),
            &[effect(PARALYSIS_EFFECT, 0.0, 0, 10, &[])],
        ),
        spel(
            CALM,
            "Calm",
            spit(1, 2),
            &[effect(CALM_EFFECT, 6.0, 0, 30, &[])],
        ),
        spel(
            FEAR,
            "Fear",
            spit(1, 2),
            &[effect(FEAR_EFFECT, 9.0, 0, 30, &[])],
        ),
        spel(
            FRENZY,
            "Fury",
            spit(1, 2),
            &[effect(FRENZY_EFFECT, 9.0, 0, 30, &[])],
        ),
        spel(
            CANDLELIGHT,
            "Candlelight",
            spit(1, 0),
            &[effect(LIGHT_EFFECT, 0.0, 0, 60, &[])],
        ),
        spel(
            FLAME_CLOAK,
            "FlameCloak",
            spit(1, 0),
            &[effect(CLOAK_EFFECT, 10.0, 0, 60, &[])],
        ),
        spel(
            CLOAK_BURN,
            "FlameCloakBurn",
            spit(2, 1),
            &[effect(FIRE_EFFECT, 8.0, 0, 1, &[])],
        ),
        spel(
            SCRIPTED,
            "Scripted",
            spit(1, 3),
            &[effect(SCRIPT_EFFECT, 3.0, 0, 5, &[])],
        ),
        spel(
            SPARKS,
            "Sparks",
            spit(2, 2),
            &[effect(SPARKS_EFFECT, 8.0, 0, 1, &[])],
        ),
        spel(
            DRAIN,
            "Drain",
            spit(2, 2),
            &[effect(ABSORB_EFFECT, 5.0, 0, 1, &[])],
        ),
        spel(
            WEAKNESS,
            "WeaknessToFire",
            spit(1, 2),
            &[effect(WEAKNESS_FIRE_EFFECT, 50.0, 0, 30, &[])],
        ),
        spel(
            BURNING,
            "Burning",
            spit(1, 1),
            &[effect(FIRE_EFFECT, 5.0, 0, 4, &[])],
        ),
        spel(
            MANUAL,
            "Manual",
            Spit {
                cost: 99,
                flags: 1,
                ..spit(1, 0)
            },
            &[effect(HEAL_EFFECT, 1.0, 0, 0, &[])],
        ),
        spel(
            ICE_SPIKE,
            "IceSpike",
            spit(1, 2),
            &[
                effect(FROST_EFFECT, 20.0, 0, 0, &[]),
                effect(GIANTS_ONLY_EFFECT, 500.0, 0, 0, &[]),
            ],
        ),
        spel(
            FORTIFY,
            "Fortify",
            spit(1, 0),
            &[effect(FORTIFY_HEALTH_EFFECT, 50.0, 0, 10, &[])],
        ),
        spel(
            STEADFAST,
            "Steadfast",
            spit(1, 0),
            &[effect(
                ARMOR_EFFECT,
                30.0,
                0,
                60,
                &ctda(2, 50.0, 14, AV_HEALTH as u32),
            )],
        ),
        spel(
            LAST_STAND,
            "AbLastStand",
            Spit {
                kind: 4,
                ..spit(0, 0)
            },
            &[effect(
                RESIST_FROST_EFFECT,
                25.0,
                0,
                0,
                &ctda(4, 40.0, 14, AV_HEALTH as u32),
            )],
        ),
        spel(
            FLAMES_PROJECTILE,
            "FlamesShort",
            Spit {
                range: 300.0,
                ..spit(2, 2)
            },
            &[effect(FIRE_EFFECT, 8.0, 0, 1, &[])],
        ),
        spel(
            PUSH_1,
            "VoiceUnrelentingForce1",
            Spit {
                kind: 11,
                ..spit(1, 2)
            },
            &[effect(PUSH_EFFECT, 0.75, 0, 0, &[])],
        ),
        spel(
            PUSH_2,
            "VoiceUnrelentingForce2",
            Spit {
                kind: 11,
                ..spit(1, 2)
            },
            &[effect(PUSH_EFFECT, 1.25, 0, 0, &[])],
        ),
        spel(
            PUSH_3,
            "VoiceUnrelentingForce3",
            Spit {
                kind: 11,
                ..spit(1, 2)
            },
            &[effect(PUSH_EFFECT, 1.5, 0, 0, &[])],
        ),
        spel(
            STAGGER_100,
            "StaggerOnly",
            Spit {
                kind: 11,
                ..spit(1, 2)
            },
            &[effect(PUSH_EFFECT, 100.0, 0, 0, &[])],
        ),
        spel(
            LESSER_WARD,
            "WardLesser",
            spit(2, 0),
            &[effect(WARD_EFFECT, WARD_STRENGTH, 0, 0, &[])],
        ),
        spel(
            CONJURE_ATRONACH,
            "ConjureFlameAtronach",
            spit(1, 4),
            &[effect(SUMMON_EFFECT, 0.0, 0, SUMMON_SECONDS, &[])],
        ),
    ]
    .concat();
    let enchantments = [
        ench(
            FIRE_ENCHANTMENT,
            "EnchFire",
            10,
            (1, 1),
            6,
            &[effect(FIRE_EFFECT, 10.0, 0, 0, &[])],
        ),
        ench(
            STAFF_ENCHANTMENT,
            "StaffFirebolt",
            20,
            (1, 2),
            12,
            &[effect(FIREBOLT_EFFECT, 25.0, 0, 0, &[])],
        ),
    ]
    .concat();
    let scroll = {
        let body = [
            sub(b"EDID", &zstr("FireballScroll")),
            sub(b"DATA", &[0u8; 8]),
            sub(b"SPIT", &spit(1, 2).bytes()),
            effect(FIREBOLT_EFFECT, 40.0, 15, 0, &[]),
        ]
        .concat();
        record(b"SCRL", 0, FIREBALL_SCROLL, &body)
    };
    let potions = [
        alch(
            PARALYSIS_POISON,
            "ParalysisPoison",
            0x20000,
            &[effect(PARALYSIS_EFFECT, 0.0, 0, 5, &[])],
        ),
        alch(
            HEALTH_POTION,
            "RestoreHealth01",
            0,
            &[effect(HEAL_EFFECT, 25.0, 0, 0, &[])],
        ),
    ]
    .concat();
    let projectiles = [
        proj(
            BOLT_PROJECTILE,
            "FireboltProjectile",
            0x01,
            BOLT_SPEED,
            12_000.0,
        ),
        proj(
            DUAL_BOLT_PROJECTILE,
            "FireboltDualProjectile",
            0x01,
            DUAL_BOLT_SPEED,
            12_000.0,
        ),
        proj(
            FLAME_PROJECTILE,
            "FlamesProjectile",
            0x08,
            800.0,
            FLAME_RANGE,
        ),
        proj(
            PUSH_PROJECTILE,
            "VoicePushProjectile",
            0x10,
            2000.0,
            PUSH_RANGE,
        ),
    ]
    .concat();
    let words = [
        (WORD_FUS, "WordFus"),
        (WORD_RO, "WordRo"),
        (WORD_DAH, "WordDah"),
    ]
    .iter()
    .flat_map(|&(id, edid)| record(b"WOOP", 0, id, &sub(b"EDID", &zstr(edid))))
    .collect::<Vec<u8>>();
    let shout = {
        let mut body = sub(b"EDID", &zstr("UnrelentingForceShout"));
        for (i, (word, spell)) in [(WORD_FUS, PUSH_1), (WORD_RO, PUSH_2), (WORD_DAH, PUSH_3)]
            .into_iter()
            .enumerate()
        {
            let mut d = word.to_le_bytes().to_vec();
            d.extend(spell.to_le_bytes());
            d.extend(RECOVERY[i].to_le_bytes());
            body.extend(sub(b"SNAM", &d));
        }
        record(b"SHOU", 0, UNRELENTING_FORCE, &body)
    };
    let dual = {
        let mut d = vec![0u8; 24];
        d[0..4].copy_from_slice(&DUAL_BOLT_PROJECTILE.to_le_bytes());
        // Inherit the scale: the projectile and the hit art.
        d[20..24].copy_from_slice(&3u32.to_le_bytes());
        record(
            b"DUAL",
            0,
            FIREBOLT_DUAL,
            &[
                sub(b"EDID", &zstr("FireboltDualCastData")),
                sub(b"DATA", &d),
            ]
            .concat(),
        )
    };
    let atronach = record(
        b"NPC_",
        0,
        ATRONACH,
        &sub(b"EDID", &zstr("SummonFlameAtronach")),
    );
    let mut f = Vec::new();
    f.extend(group(
        *b"KYWD",
        0,
        &record(b"KYWD", 0, KEYWORD, &sub(b"EDID", &zstr("MagicDamageFire"))),
    ));
    f.extend(group(*b"MGEF", 0, &effects));
    f.extend(group(*b"SPEL", 0, &spells));
    f.extend(group(*b"ENCH", 0, &enchantments));
    f.extend(group(*b"SCRL", 0, &scroll));
    f.extend(group(*b"ALCH", 0, &potions));
    f.extend(group(*b"PROJ", 0, &projectiles));
    f.extend(group(*b"DUAL", 0, &dual));
    f.extend(group(*b"WOOP", 0, &words));
    f.extend(group(*b"SHOU", 0, &shout));
    f.extend(group(*b"NPC_", 0, &atronach));
    f
}

/// A plugin of [`magic_groups`] alone.
pub fn magic_plugin(script: Option<&[u8]>) -> Vec<u8> {
    let mut f = tes4(0, 0, &[], None);
    f.extend(magic_groups(script));
    f
}
