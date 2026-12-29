//! Folders on this computer and on the network, as GNOME knows them.

use gtk::{gio, gio::prelude::*, glib};
use std::{
    io,
    path::{Path, PathBuf},
};
use telemeta_core::Item;

fn error(e: &glib::Error) -> io::Error {
    let kind = match e.kind::<gio::IOErrorEnum>() {
        Some(gio::IOErrorEnum::NotFound) => io::ErrorKind::NotFound,
        Some(gio::IOErrorEnum::PermissionDenied) => io::ErrorKind::PermissionDenied,
        Some(gio::IOErrorEnum::TimedOut) => io::ErrorKind::TimedOut,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, e.message().to_owned())
}

/// Reads a folder. For a network share this asks for all names and kinds at once, where the standard
/// library would ask about every single file.
pub fn list(dir: &Path) -> io::Result<Vec<Item>> {
    let entries = gio::File::for_path(dir)
        .enumerate_children(
            "standard::name,standard::type",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            gio::Cancellable::NONE,
        )
        .map_err(|e| error(&e))?;
    let mut items = vec![];
    while let Some(info) = entries.next_file(gio::Cancellable::NONE).map_err(|e| error(&e))? {
        if let Some(name) = info.name().to_str() {
            items.push(Item { name: name.to_owned(), folder: info.file_type() == gio::FileType::Directory });
        }
    }
    Ok(items)
}

/// Where a folder is in the file system. A share that is not connected yet is connected first.
pub async fn path_of(file: &gio::File, window: &impl IsA<gtk::Window>) -> Result<PathBuf, String> {
    if let Some(path) = file.path() {
        return Ok(path);
    }
    let operation = gtk::MountOperation::new(Some(window));
    let mounted = file.mount_enclosing_volume_future(gio::MountMountFlags::NONE, Some(&operation)).await;
    if let Some(path) = file.path().or_else(|| mounted_smb(&file.uri())) {
        return Ok(path);
    }
    Err(match mounted {
        Err(e) if !e.matches(gio::IOErrorEnum::AlreadyMounted) => e.message().to_owned(),
        _ => crate::i18n::tr("it is not available as a folder on this computer"),
    })
}

/// The folder through which GNOME offers an SMB share, for when it does not say so itself.
fn mounted_smb(uri: &str) -> Option<PathBuf> {
    let (server, share, rest) = smb_parts(uri)?;
    let mounts = glib::user_runtime_dir().join("gvfs");
    let found = std::fs::read_dir(mounts).ok()?.filter_map(Result::ok).find(|e| {
        let name = e.file_name().to_string_lossy().to_lowercase();
        let Some(values) = name.strip_prefix("smb-share:") else { return false };
        let has = |key: &str, value: &str| values.split(',').any(|v| v.split_once('=') == Some((key, value)));
        has("server", &server) && has("share", &share)
    })?;
    let path = found.path().join(rest);
    path.is_dir().then_some(path)
}

/// Server, share and folder of an address such as `smb://user@nas/media/TV%20Shows`.
fn smb_parts(uri: &str) -> Option<(String, String, String)> {
    let mut parts = uri.strip_prefix("smb://")?.splitn(3, '/');
    let server = parts.next()?.rsplit('@').next()?.split(':').next()?.to_lowercase();
    let plain = |s: &str| glib::Uri::unescape_string(s, None).map(|s| s.to_string());
    let share = plain(parts.next()?)?.to_lowercase();
    Some((server, share, plain(parts.next().unwrap_or(""))?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_of_shares() {
        let p = |u| smb_parts(u).map(|(a, b, c)| format!("{a}|{b}|{c}"));
        assert_eq!(
            p("smb://rex@NAS.local:445/Media/TV%20Shows/Daria").as_deref(),
            Some("nas.local|media|TV Shows/Daria")
        );
        assert_eq!(p("smb://192.168.0.10/media").as_deref(), Some("192.168.0.10|media|"));
        assert_eq!(p("sftp://nas/media"), None);
    }
}
