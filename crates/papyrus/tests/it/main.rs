//! Every integration test of `sky-papyrus`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-papyrus --test it <file>::`.

mod behaviour;
mod opcodes;
mod real_data;
mod snapshot;
