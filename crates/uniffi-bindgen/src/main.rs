//! Workspace-local UniFFI binding generator, so the generator version always
//! matches the `uniffi` version the library was built with.

fn main() {
    uniffi::uniffi_bindgen_main();
}
