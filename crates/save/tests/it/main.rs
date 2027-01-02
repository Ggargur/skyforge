//! Every integration test of `sky-save`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-save --test it <file>::`.

#[path = "../../../runtime/tests/it/common/mod.rs"]
mod common;

mod header;
mod hostile;
mod old_saves;
mod real_data;
mod roundtrip;
mod sections_table;
