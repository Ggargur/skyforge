//! Every integration test of `sky-audio`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-audio --test it <file>::`.

mod adpcm;
mod real_data;
