//! Every integration test of `sky-ai`, in one binary: each binary links the
//! whole engine again. A new test file goes in this directory with a `mod`
//! line here. One file's tests: `cargo test -p sky-ai --test it <file>::`.

mod act;
mod actors;
mod branches;
mod greet;
mod navmesh;
mod riding;
mod sleep;
