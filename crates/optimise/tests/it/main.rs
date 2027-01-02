//! Every integration test of `sky-optimise`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-optimise --test it <file>::`.

mod policy;
mod real_data;
mod texture;
mod vfs_run;
