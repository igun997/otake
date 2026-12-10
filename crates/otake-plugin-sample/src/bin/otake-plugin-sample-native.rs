//! The sample plugin as a program of its own.

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    otake_plugin_sample::serve_native();
}
