//! Every integration test of `sky-hkx`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-hkx --test it <file>::`.

mod behavior_real;
mod real_data;
mod spline_real;
