//! A surface may request a display mesh for one native design in a named read grant.
//! No design is opened, no linked designs are read and no file name or bytes go to the guest.
use std::path::Path;

use solidcraft_engine::io::vfs::{self, PathScope};
use solidcraft_engine::{Session, io, plugin};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PreviewSource {
    id: String,
    approval: String,
    package: String,
    grant: plugin::FileGrant,
    shared: bool,
    reference: String,
    caller: Option<PathScope>,
}

fn read_grant<'a>(grants: &'a plugin::Grants, approval: &str, name: &str) -> Option<&'a plugin::FileGrant> {
    if grants.package_hash.as_deref() != Some(approval) || !grants.command_groups.contains("file") || !plugin::grant_store::valid_record(grants) {
        return None;
    }
    grants.folders.iter().find(|g| g.name == name && g.read)
}

/// In-memory policy only. The worker checks the actual package, shared approval and file.
fn permission<'a>(session: &'a Session, id: &str, approval: &str, name: &str) -> Option<(&'a str, &'a plugin::FileGrant)> {
    let state = &session.plugin_state;
    let package = state.packages.get(id)?;
    if session.disabled_plugins.contains(id)
        || state.panels.get(id)?.approval != approval
        || !plugin::is_installed_folder(session, package)
        || Path::new(package).file_name()?.to_str()? != id
    {
        return None;
    }
    Some((package, read_grant(state.grants.get(id)?, approval, name)?))
}

impl PreviewSource {
    pub(super) fn approved(app: &crate::SolveApp, id: &str, approval: &str, reference: &str) -> Option<Self> {
        let (name, relative) = reference.strip_prefix(vfs::GRANT_PREFIX)?.split_once('/')?;
        if relative.len() > 1024
            || relative.chars().any(char::is_control)
            || !io::is_design_container_path(Path::new(relative))
            || relative.contains(['\\', ':'])
            || relative.split('/').any(|part| part.is_empty() || part.ends_with([' ', '.']) || vfs::hidden(part.as_ref()))
        {
            return None;
        }
        let (package, grant) = permission(&app.session, id, approval, name)?;
        Some(Self {
            id: id.into(),
            approval: approval.into(),
            package: package.into(),
            grant: grant.clone(),
            shared: app.plugins.grant_store.is_some() || app.session.plugin_state.stored.is_some(),
            reference: reference.into(),
            caller: vfs::current_scope(),
        })
    }

    pub(super) fn current(&self, session: &Session) -> bool {
        permission(session, &self.id, &self.approval, &self.grant.name) == Some((self.package.as_str(), &self.grant))
            && self.caller == vfs::current_scope()
    }

    /// Worker only. Rehash the installed package before looking up any file supplied by the panel.
    pub(super) fn load(self) -> Option<io::DesignPreview> {
        let package = plugin::read_package(&self.package).ok()?;
        let runtime = package.manifest.runtime.as_ref()?;
        if package.approval != self.approval
            || package.manifest.id != self.id
            || !runtime.ui.as_ref()?.panels.iter().any(|p| p.surface.is_some())
            || !runtime.permissions.command_groups.contains("file")
            || !runtime.permissions.files.iter().any(|p| p.name == self.grant.name && p.read)
        {
            return None;
        }
        drop(package);
        // Another app or the command line can revoke an approval after the drag starts.
        // Only shared sessions have a store. The package parent was checked at scheduling.
        if self.shared {
            let grants = plugin::grant_store::read_all(Path::new(&self.package).parent()?);
            if read_grant(grants.get(&self.id)?, &self.approval, &self.grant.name)? != &self.grant {
                return None;
            }
        }
        let folder = &self.grant.folder;
        let path = vfs::grant_path(&self.reference, &[(&self.grant.name, folder)])?.ok()?;
        vfs::check_design_path(folder.to_str()?, None).ok()?;
        if let Some(caller) = &self.caller {
            caller.check(folder.to_str()?).ok()?;
        }
        let mut scope = PathScope::new([folder.clone()]).without_hidden().with_read_only([folder.clone()]);
        for caller in [self.caller, vfs::current_scope()].into_iter().flatten() {
            scope = scope.intersect(&caller);
        }
        // Resolve links under the folder policy, then narrow to that one regular file.
        vfs::scoped(Some(scope.clone()), || {
            vfs::check_design_path(&path, None).ok()?;
            let file = vfs::destination(&path)?;
            if !scope.contains(&file) || !io::is_design_container_path(&file) {
                return None;
            }
            let only = PathScope::default().with_file_to_read(&file).intersect(&scope);
            vfs::scoped(Some(only), || {
                if !vfs::stat(&path).ok()?.is_file {
                    return None;
                }
                vfs::with_reader(&path, |reader| {
                    let size = reader.seek(std::io::SeekFrom::End(0)).ok()?;
                    if size > io::limits::max_design_bytes().min(io::MAX_DESIGN_BYTES) as u64 {
                        return None;
                    }
                    reader.rewind().ok()?;
                    io::DesignContainerReader::new(reader).ok()?.preview()
                })
                .ok()?
            })
        })
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    const REFERENCE: &str = "grant:library/Plate.scprt";

    fn fixture() -> std::io::Result<(Harness, String)> {
        let mut h = Harness::new();
        let plugins = h.dir.join("plugins");
        let package = plugins.join("shop");
        let folder = h.dir.join("library");
        std::fs::create_dir_all(&package)?;
        std::fs::create_dir_all(&folder)?;
        let manifest = serde_json::json!({
            "id":"shop","name":"Shop","version":"1","capabilities":["commands@0.2","ui@0.1","panel-surface@0.1"],
            "runtime":{"module":"plugin.wasm","commands":[],"entries":["show"],
                "permissions":{"command_groups":["file"],"files":[{"name":"library","read":true}]},
                "ui":{"ui_version":1,"panels":[{"id":"parts","title":"Parts","zones":["right"],
                    "layout":{"root":0,"nodes":[{"widget":{"text":"Parts"}}]},"surface":{"bind":"/view","actions":["show"]}}]}}
        });
        std::fs::write(package.join("plugin.json"), manifest.to_string())?;
        std::fs::write(package.join("plugin.wasm"), [])?;
        let session = &mut h.app.session;
        session.plugin_state.plugins_dir = Some(plugins);
        plugin::sync_panels(session);
        let approval = session.plugin_state.panels["shop"].approval.clone();
        session.plugin_state.grants.insert(
            "shop".into(),
            plugin::Grants {
                package_hash: Some(approval.clone()),
                command_groups: ["file".into()].into(),
                folders: vec![plugin::FileGrant { name: "library".into(), folder, read: true, write: false }],
                ..Default::default()
            },
        );
        Ok((h, approval))
    }

    #[test]
    fn preview_source_requires_the_current_read_grant() {
        let (mut h, approval) = fixture().unwrap();
        let source = PreviewSource::approved(&h.app, "shop", &approval, REFERENCE).unwrap();
        for path in ["/Plate.scprt", "grant:library/../Plate.scprt", "grant:other/Plate.scprt", "grant:library/.hidden/a.sc", "grant:library/a.json"]
        {
            assert!(PreviewSource::approved(&h.app, "shop", &approval, path).is_none(), "{path}");
        }
        let s = &mut h.app.session;
        assert!(source.current(s));
        s.disabled_plugins.insert("shop".into());
        assert!(!source.current(s));
        s.disabled_plugins.remove("shop");
        let grants = s.plugin_state.grants.get_mut("shop").unwrap();
        grants.folders[0].write = true;
        grants.folders[0].read = false;
        assert!(!source.current(s));
        s.plugin_state.grants.get_mut("shop").unwrap().folders[0] = source.grant.clone();
        assert!(source.current(s));
        s.plugin_state.grants.get_mut("shop").unwrap().package_hash = None;
        assert!(!source.current(s));
    }

    fn save_plate(session: &Session, source: &PreviewSource) -> std::io::Result<io::DesignPreview> {
        let mesh = solidcraft_engine::doc::MeshData {
            name: "Plate".into(),
            positions: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].into(),
            triangles: vec![0, 1, 2].into(),
            corner_normals: Default::default(),
            fan_diagonals: Default::default(),
            color: None,
        };
        let preview = io::DesignPreview { meshes: vec![mesh], ..Default::default() };
        let bytes =
            io::write_design_container_with_preview(&session.doc, io::DesignCompression::Fast, Some(&preview)).map_err(std::io::Error::other)?;
        std::fs::write(source.grant.folder.join("Plate.scprt"), bytes)?;
        Ok(preview)
    }

    #[test]
    fn preview_source_rechecks_shared_grants_after_scheduling() {
        let (mut h, approval) = fixture().unwrap();
        let plugins = h.app.session.plugin_state.plugins_dir().unwrap();
        h.app.preferences.plugin_grants = h.app.session.plugin_state.grants.clone();
        h.app.share_plugin_grants();
        let source = PreviewSource::approved(&h.app, "shop", &approval, REFERENCE).unwrap();
        let preview = save_plate(&h.app.session, &source).unwrap();
        assert_eq!(source.clone().load().unwrap().meshes, preview.meshes);

        // A second process can change the store before the desktop sees its next frame.
        let mut grants = h.app.session.plugin_state.grants["shop"].clone();
        grants.folders[0].folder = h.dir.join("other");
        plugin::grant_store::write(&plugins, "shop", &grants).unwrap();
        assert!(source.current(&h.app.session));
        assert!(source.clone().load().is_none());
        grants.folders[0] = source.grant.clone();
        grants.command_groups.clear();
        plugin::grant_store::write(&plugins, "shop", &grants).unwrap();
        assert!(source.clone().load().is_none());
        plugin::grant_store::delete(&plugins, "shop").unwrap();
        assert!(source.load().is_none());
    }

    #[test]
    fn preview_source_loads_only_the_granted_native_mesh() {
        let (mut h, approval) = fixture().unwrap();
        let source = PreviewSource::approved(&h.app, "shop", &approval, REFERENCE).unwrap();
        let preview = save_plate(&h.app.session, &source).unwrap();
        assert_eq!(source.clone().load().unwrap().meshes, preview.meshes);
        let denied = vfs::scoped(Some(PathScope::default()), || PreviewSource::approved(&h.app, "shop", &approval, REFERENCE).unwrap());
        assert!(denied.load().is_none(), "the worker retains the caller's restrictions");
        #[cfg(unix)]
        {
            let outside = h.dir.join("Outside.scprt");
            std::fs::copy(source.grant.folder.join("Plate.scprt"), &outside).unwrap();
            std::os::unix::fs::symlink(outside, source.grant.folder.join("Alias.scprt")).unwrap();
            assert!(PreviewSource::approved(&h.app, "shop", &approval, "grant:library/Alias.scprt").unwrap().load().is_none());
        }
        h.app.session.plugin_state.grants.get_mut("shop").unwrap().folders[0].name = "other".into();
        let undeclared = PreviewSource::approved(&h.app, "shop", &approval, "grant:other/Plate.scprt").unwrap();
        assert!(undeclared.load().is_none(), "a grant the manifest did not request");
        std::fs::write(Path::new(&source.package).join("plugin.wasm"), [1]).unwrap();
        assert!(source.load().is_none(), "the installed package changed since approval");
    }
}
