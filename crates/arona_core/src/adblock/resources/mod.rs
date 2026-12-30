//! Built-in uBlock Origin / Brave scriptlet and `$redirect=` resource registry.

mod core;
mod video_redirects;

use std::sync::OnceLock;

use adblock::Engine as BraveEngine;
use adblock::resources::{InMemoryResourceStorage, Resource, ResourceImpl, ResourceStorageBackend};

pub(crate) use core::TRUSTED_PERMISSION;

/// Zero-copy shared backend pointing at the process-wide decoded resource registry.
#[derive(Clone, Copy)]
pub(crate) struct SharedResourceStorage(&'static InMemoryResourceStorage);

impl ResourceStorageBackend for SharedResourceStorage {
    fn get_resource(&self, resource_ident: &str) -> Option<ResourceImpl> {
        self.0.get_resource(resource_ident)
    }
}

fn all_resources() -> Vec<Resource> {
    let mut resources = core::core_resources();
    resources.extend(video_redirects::video_redirect_resources());
    resources
}

fn shared_in_memory_resources() -> &'static InMemoryResourceStorage {
    static STORAGE: OnceLock<InMemoryResourceStorage> = OnceLock::new();
    STORAGE.get_or_init(|| InMemoryResourceStorage::from_resources(all_resources()))
}

/// Attaches the process-wide built-in scriptlet & `$redirect=` resources in O(1) without cloning.
pub(crate) fn attach_builtin_resources(engine: &mut BraveEngine) {
    engine.use_resource_storage(SharedResourceStorage(shared_in_memory_resources()));
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use adblock::resources::{MimeType, ResourceType};
    use base64::Engine as _;

    use super::*;

    /// The library silently drops a resource whose name or alias is taken, so check everything it would.
    #[test]
    fn builtin_resources_load_cleanly() {
        let all = all_resources();
        let mut names = HashSet::new();
        let mut funcs = HashSet::new();
        for r in &all {
            for n in std::iter::once(&r.name).chain(&r.aliases) {
                assert!(names.insert(n.clone()), "duplicate name {n}");
            }
        }
        for r in &all {
            for d in &r.dependencies {
                assert!(all.iter().any(|x| &x.name == d), "{}: missing dependency {d}", r.name);
            }
            // Lossy: some of them are pictures, sounds and videos.
            let bytes = base64::engine::general_purpose::STANDARD.decode(&r.content).unwrap();
            let body = String::from_utf8_lossy(&bytes);
            let is_fn = body.starts_with("function ");
            assert_eq!(r.name.ends_with(".fn"), matches!(r.kind, ResourceType::Mime(MimeType::FnJavascript)));
            if r.name.ends_with(".fn") {
                assert!(is_fn, "{} is not a function", r.name);
            }
            if is_fn {
                assert!(!body.contains("{{"), "{} still has a template placeholder", r.name);
                let f = body["function ".len()..].split('(').next().unwrap().trim().to_owned();
                assert!(funcs.insert(f.clone()), "duplicate function name {f}");
                if r.name.starts_with("trusted-") {
                    assert_eq!(r.permission.to_bits(), TRUSTED_PERMISSION.to_bits(), "{} must be trusted", r.name);
                }
            }
        }
        let mut storage = InMemoryResourceStorage::default();
        for r in all {
            let name = r.name.clone();
            storage.add_resource(r).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        }
    }
}
