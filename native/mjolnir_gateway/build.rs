//! Refuses the test seams in a release-profile build.
//!
//! `src/hooks.rs` refuses them when debug assertions are off. A release
//! profile can turn assertions on, so the profile itself is checked here.
//! Cargo sets `PROFILE` to `release` for the release profile and for every
//! profile that inherits from it.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let hooks = std::env::var_os("CARGO_FEATURE_ISSUANCE_TEST_HOOKS").is_some();
    let release = std::env::var("PROFILE").is_ok_and(|profile| profile == "release");
    if hooks && release {
        eprintln!(
            "error: issuance-test-hooks is enabled in a release-profile build. \
             Run the tests with plain `cargo test`."
        );
        std::process::exit(1);
    }
}
