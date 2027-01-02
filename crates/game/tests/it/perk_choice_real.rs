//! A perk's choice on an activation, on the game's own records: the blood
//! of "Discerning the Transmundane" taken from a High Elf's body with the
//! choice `DA04BloodHarvestPerk` adds. Needs SKYRIM_DATA.

use sky_loadorder::GlobalFormId;

use crate::common::real::{Place, start};

/// `CurweDeadRef`, disabled until a quest wants her.
const BODY: GlobalFormId = GlobalFormId(0x0007_F42C);
const HARVEST: GlobalFormId = GlobalFormId(0x0007_9AF5);
const DA04: GlobalFormId = GlobalFormId(0x0002_D512);

#[test]
#[ignore]
fn the_blood_is_a_choice_on_an_elf_s_body() {
    let Some(mut r) = start(Place::Cell("LoreiusFarmhouse"), |_| {}) else {
        return;
    };
    for line in [
        "setstage da04 40",
        "player.additem 0001a31c 1",
        "prid 0007f42c",
    ] {
        eprintln!("{line}: {}", r.console(line));
    }
    let rt = r.session.runtime_mut().expect("runtime");
    rt.set_disabled(BODY, false);
    r.wait(60);
    let rt = r.session.runtime_mut().expect("runtime");
    let player = rt.player();
    rt.add_perk(player, HARVEST);
    assert!(rt.has_perk(player, HARVEST));
    let high_elf_taken = |rt: &sky_runtime::Runtime| {
        rt.quest_variables(DA04)
            .iter()
            .any(|(_, var, value)| {
                var.eq_ignore_ascii_case("::GotAltmerBlood_var") && value == "True"
            })
    };
    assert!(!high_elf_taken(rt));
    // Beside searching it, the perk's choice: the box is answered here,
    // as the headless game has no menus.
    assert!(rt.activate_by_player(BODY).handlers == 0);
    let asked = rt.take_choice_box().expect("a box of choices");
    assert_eq!(asked.choices.len(), 2);
    assert!(asked.choices[0].is_none());
    assert!(rt.answer_message(asked.ticket, Some(1)));
    r.wait(60);
    assert!(high_elf_taken(r.session.runtime().expect("runtime")));
}
