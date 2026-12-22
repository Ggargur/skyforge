//! Every integration test of `sky-launcher`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-launcher --test it <file>::`.

mod clap_checks;
mod cli;
mod gui;
mod launcher;
mod manage;
