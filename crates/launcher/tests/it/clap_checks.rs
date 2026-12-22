//! The binaries' argument definitions are checked only by clap's debug
//! assertions, which the dev profile keeps on for clap (`Cargo.toml`).

use clap::{Arg, Command};

#[test]
fn a_bad_command_definition_is_refused() {
    let refused = std::panic::catch_unwind(|| {
        Command::new("bad")
            .arg(Arg::new("a").long("a").requires("nope"))
            .try_get_matches_from(["bad"])
    });
    assert!(refused.is_err(), "clap's debug assertions are off");
}
