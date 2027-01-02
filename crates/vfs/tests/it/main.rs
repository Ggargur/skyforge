//! Every integration test of `sky-vfs`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-vfs --test it <file>::`.

mod layers;
mod real_data;
mod vfs;
