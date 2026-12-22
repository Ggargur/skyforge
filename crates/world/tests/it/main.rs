//! Every integration test of `sky-world`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-world --test it <file>::`.

mod exterior;
mod facegen;
mod real_data;
mod synthetic;
mod terrain_real;
mod texture_paths;
mod weather;
