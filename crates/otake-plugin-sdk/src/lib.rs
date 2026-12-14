//! Write an Otake plugin in Rust.
//!
//! A plugin is a WebAssembly module built for `wasm32-unknown-unknown`. It answers calls from
//! Otake and makes calls to its host, and can do nothing else: no files, no network and no
//! clock of its own. Implement [`Plugin`], hand the type to [`export!`], and reach the host
//! through [`host`].
//!
//! ```ignore
//! use otake_plugin_sdk::{export, host, json, Plugin, Result, Value};
//!
//! #[derive(Default)]
//! struct Hello;
//!
//! impl Plugin for Hello {
//!     fn call(&mut self, method: &str, _params: Value) -> Result<Value> {
//!         host::log(format!("called: {method}"));
//!         Ok(json!({"hello": "world"}))
//!     }
//! }
//!
//! export!(Hello);
//! ```

#[doc(hidden)]
pub mod abi;
pub mod agents;
pub mod connector;
pub mod host;
#[cfg(not(target_arch = "wasm32"))]
pub mod native;
pub mod processor;
pub mod protocol;
pub mod tools;
pub mod views;

pub use protocol::{Agent, Describe, Failure as Error, Tool, View};
pub use serde_json::{self, json, Value};

pub type Result<T> = std::result::Result<T, Error>;

/// A plugin: one value of this type lives as long as its instance does. An instance is
/// dropped when it was not called for a while, and after any failure, so what has to last
/// goes into [`host::state`].
pub trait Plugin: Default + 'static {
    /// What the plugin offers, asked once when the instance starts.
    fn describe(&mut self) -> Result<Describe> {
        Ok(Describe::default())
    }

    /// Every other call of Otake: `connector.list`, `tool.call`, `view.render`, ...
    fn call(&mut self, method: &str, params: Value) -> Result<Value>;
}

/// Answers one call, bytes in and bytes out. [`export!`] wires this to the module's exports.
pub fn dispatch<P: Plugin>(plugin: &mut P, request: &[u8]) -> Vec<u8> {
    let result = match serde_json::from_slice::<protocol::Call>(request) {
        Ok(call) if call.method == "describe" => plugin.describe().and_then(|described| {
            serde_json::to_value(described).map_err(|e| Error::internal(e.to_string()))
        }),
        Ok(call) => plugin.call(&call.method, call.params),
        Err(e) => Err(Error::invalid(format!("the call cannot be read: {e}"))),
    };
    serde_json::to_vec(&protocol::Answer::from(result)).unwrap_or_else(|_| {
        br#"{"error":{"code":"internal","message":"the answer cannot be written"}}"#.to_vec()
    })
}

/// Makes `$plugin` the plugin of this module: defines the three functions Otake calls.
///
/// The functions are `#[no_mangle]`, which Rust counts as unsafe code: a crate that uses this
/// macro can `deny(unsafe_code)` but not `forbid` it.
#[macro_export]
macro_rules! export {
    ($plugin:ty) => {
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        mod otake_plugin_exports {
            use super::*;

            ::std::thread_local! {
                static PLUGIN: ::std::cell::RefCell<$plugin> =
                    ::std::cell::RefCell::new(<$plugin as ::std::default::Default>::default());
            }

            #[no_mangle]
            pub extern "C" fn otake_alloc(len: u32) -> u32 {
                $crate::abi::alloc(len)
            }

            #[no_mangle]
            pub extern "C" fn otake_free(ptr: u32, len: u32) {
                // The host frees only what `otake_call` handed to it.
                drop(unsafe { $crate::abi::take(ptr, len) });
            }

            #[no_mangle]
            pub extern "C" fn otake_call(ptr: u32, len: u32) -> u64 {
                // The host wrote the call into what `otake_alloc` gave it; it is ours now.
                let request = unsafe { $crate::abi::take(ptr, len) };
                PLUGIN.with(|plugin| {
                    $crate::abi::give($crate::dispatch(&mut *plugin.borrow_mut(), &request))
                })
            }
        }
    };
}
