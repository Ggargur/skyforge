//! Every integration test of `sky-render`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-render --test it <file>::`.

mod ambient_gpu;
mod billboards_real;
mod effects_real;
mod headless;
mod materials_gpu;
mod real_data;
mod skinning_real;
mod soft_gpu;
mod water_gpu;
