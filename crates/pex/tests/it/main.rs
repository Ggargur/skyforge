//! Every integration test of `sky-pex`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-pex --test it <file>::`.

mod common;
mod errors;
mod hostile;
mod real_data;
mod synthetic;
