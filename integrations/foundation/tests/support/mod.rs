use foundation::{
    AccessContext, ConfigKey, ConfigStore, Foundation, MountConfig, MountSet, PermissionProfile,
    Request, RequestContext, ResolvedMount, Source, SourceRef,
};
use opentelemetry::Context;
use std::{collections::HashMap, io};
use vfs::opendal::Operator;

pub fn mount(path: &str, id: &str, prefix: &str) -> ResolvedMount {
    ResolvedMount {
        path: path.into(),
        source: SourceRef {
            owner: String::new(),
            id: id.into(),
            revision: "current".into(),
        },
        prefix: prefix.into(),
    }
}

pub async fn request(
    foundation: &Foundation<&'static str>,
    identity: &'static str,
    otel_context: Context,
) -> Request<&'static str> {
    foundation
        .request(
            identity,
            RequestContext::new("workflow/report".parse().unwrap(), otel_context),
        )
        .await
        .unwrap()
}

pub fn foundation(
    access: HashMap<&'static str, AccessContext>,
    stores: HashMap<SourceRef, Operator>,
) -> Foundation<&'static str> {
    let mount_access = access.clone();
    Foundation::new(ConfigStore::new(
        move |identity: &&'static str| -> foundation::BoxFuture<'_, io::Result<PermissionProfile>> {
            let result = access
                .get(*identity)
                .map(|access| PermissionProfile {
                    revision: access.revision.clone(),
                    mount_set: ConfigKey {
                        owner: (*identity).into(),
                        id: "mount-set".into(),
                    },
                    permissions: access.permissions.clone(),
                })
                .ok_or(io::ErrorKind::PermissionDenied.into());
            Box::pin(async move { result })
        },
        move |identity: &&'static str,
              key: &ConfigKey|
              -> foundation::BoxFuture<'_, io::Result<MountSet>> {
            let result = mount_access
                .get(*identity)
                .map(|access| MountSet {
                    revision: access.revision.clone(),
                    mounts: access
                        .mounts
                        .iter()
                        .map(|mount| MountConfig {
                            path: mount.path.clone(),
                            source: ConfigKey {
                                owner: key.owner.clone(),
                                id: mount.source.id.clone(),
                            },
                            prefix: mount.prefix.clone(),
                        })
                        .collect(),
                })
                .ok_or(io::ErrorKind::PermissionDenied.into());
            Box::pin(async move { result })
        },
        move |_: &&'static str, key: &ConfigKey| -> foundation::BoxFuture<'_, io::Result<Source>> {
            let result = stores
                .iter()
                .find(|(reference, _)| reference.id == key.id)
                .map(|(reference, operator)| {
                    Source::new(reference.revision.clone(), operator.clone())
                })
                .ok_or(io::ErrorKind::NotFound.into());
            Box::pin(async move { result })
        },
    ))
}
