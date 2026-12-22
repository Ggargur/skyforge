//! Every integration test of `sky-loadorder`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-loadorder --test it <file>::`.

mod loadorder;
mod real_data;
