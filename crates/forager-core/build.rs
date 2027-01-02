//! Tell cargo to rebuild this crate when the commit it is told it is built
//! from changes.
//!
//! `src/version.rs` reads `FORAGER_COMMIT` and `FORAGER_COMMIT_TIME` with
//! `option_env!`, and cargo does not put a variable read that way into the
//! fingerprint it compares to decide a rebuild. A target directory that
//! survives a build — CI keeps one in a cache (#994) — would then keep the
//! previous build's commit in the program until the sources change, and the
//! test `the_program_knows_its_commit_when_the_build_was_told` compares the
//! two. The directives below make cargo rerun this script, and with it the
//! crate, whenever either variable changes. `scripts/build-linux.sh` sets
//! both for the build and the tests alike; a plain `cargo build` sets
//! neither and gets a `None` commit as before.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=FORAGER_COMMIT");
    println!("cargo:rerun-if-env-changed=FORAGER_COMMIT_TIME");
    for name in ["FORAGER_COMMIT", "FORAGER_COMMIT_TIME"] {
        // The value also reaches rustc's environment, where `option_env!`
        // reads it; writing it into the script's output is what makes a
        // change rebuild the crate.
        if let Ok(value) = std::env::var(name) {
            println!("cargo:rustc-env={name}={value}");
        }
    }
}
