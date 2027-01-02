//! Built-in components (design 5.3): **one module per component**, holding
//! its struct, its [`Component`](super::Component) impl with the `merge`
//! rule, its systems, its pivot provider and a `register` function.
//!
//! Adding a component is one new module and one name in the
//! [`builtin_components!`] list below (design section 11): the macro
//! declares the module and calls its `register`, so nothing else names it.
//!
//! The list order is the registration order: it decides which titled
//! component names an entity ([`Registry::title_of`]) and the order systems
//! run in within a round.

use super::systems::Registry;

/// Declares each named module and registers it, in list order.
macro_rules! builtin_components {
    ($($name:ident),* $(,)?) => {
        $(pub mod $name;)*

        /// Registers every built-in component module, in list order.
        pub fn register_builtin(r: &mut Registry) {
            $($name::register(r);)*
        }
    };
}

builtin_components! {
    host, port, endpoint, param, credential, finding, os, service, discovered, seen,
    provenance, scope, tags, note, truncated, store, canary_hit, tech, browser_cookie,
    client_storage, reach
}

pub use browser_cookie::BrowserCookie;
pub use client_storage::{ClientStorage, StorageKey};
pub use credential::Credential;
pub use discovered::Discovered;
pub use endpoint::Endpoint;
pub use finding::Finding;
pub use host::{Host, HostName};
pub use note::{Note, NoteError, MAX_NOTE_BYTES};
pub use os::Os;
pub use param::Param;
pub use port::Port;
pub use provenance::{Provenance, SourceSpan, MAX_PROVENANCE};
pub use reach::{Reach, Reached, MAX_REACH};
pub use scope::{Excluded, InScope};
pub use seen::Seen;
pub use service::Service;
pub use store::{AssetHost, AssetService};
pub use tags::{TagError, Tags, MAX_TAGS, MAX_TAG_LEN};
pub use truncated::Truncated;

/// The registry of the built-in components, systems and pivot providers.
pub fn registry() -> Registry {
    let mut registry = Registry::new();
    register_builtin(&mut registry);
    registry
}

/// Field-keeping update: `newer` replaces `slot` only when it holds a value.
pub(super) fn keep<T>(slot: &mut Option<T>, newer: Option<T>) {
    if newer.is_some() {
        *slot = newer;
    }
}

#[cfg(test)]
mod tests;
