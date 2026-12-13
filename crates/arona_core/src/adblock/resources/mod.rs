//! Built-in uBlock Origin / Brave scriptlet and `$redirect=` resource registry.

mod core;
mod video_redirects;
mod video_scriptlets;

use std::sync::OnceLock;

use adblock::Engine as BraveEngine;
use adblock::resources::{InMemoryResourceStorage, ResourceImpl, ResourceStorageBackend};

pub(crate) use core::TRUSTED_PERMISSION;

/// Zero-copy shared backend pointing at the process-wide decoded resource registry.
#[derive(Clone, Copy)]
pub(crate) struct SharedResourceStorage(&'static InMemoryResourceStorage);

impl ResourceStorageBackend for SharedResourceStorage {
    fn get_resource(&self, resource_ident: &str) -> Option<ResourceImpl> {
        self.0.get_resource(resource_ident)
    }
}

fn shared_in_memory_resources() -> &'static InMemoryResourceStorage {
    static STORAGE: OnceLock<InMemoryResourceStorage> = OnceLock::new();
    STORAGE.get_or_init(|| {
        let mut resources = core::core_resources();
        resources.extend(video_redirects::video_redirect_resources());
        resources.extend(video_scriptlets::video_scriptlet_resources());
        InMemoryResourceStorage::from_resources(resources)
    })
}

/// Attaches the process-wide built-in scriptlet & `$redirect=` resources in O(1) without cloning.
pub(crate) fn attach_builtin_resources(engine: &mut BraveEngine) {
    engine.use_resource_storage(SharedResourceStorage(shared_in_memory_resources()));
}
