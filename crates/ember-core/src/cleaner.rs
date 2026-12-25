//! Junk file cleanup: measure and empty well-known cache folders natively.
//!
//! Safety rules: never follow symlinks or junctions (a link inside Temp must not
//! lead the cleaner into another folder), skip files Windows reports as in use,
//! and leave recent files in Temp alone so a running installer keeps its files.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Empty the contents of these folders.
    Folders,
    /// Only files whose name starts with `prefix` and ends with `suffix`.
    Files {
        prefix: &'static str,
        suffix: &'static str,
    },
    /// The Recycle Bin, through the shell.
    RecycleBin,
}

#[derive(Debug, Clone)]
pub struct Target {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub kind: Kind,
    pub paths: Vec<PathBuf>,
    /// Files newer than this are kept.
    pub min_age: Duration,
    /// Writing there requires administrator rights.
    pub needs_admin: bool,
    /// Selected by default in the app.
    pub default_on: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Report {
    pub bytes: u64,
    pub files: u64,
    /// Files left in place because they were in use, protected or too recent.
    pub skipped: u64,
}

impl Report {
    fn add(&mut self, o: Report) {
        self.bytes += o.bytes;
        self.files += o.files;
        self.skipped += o.skipped;
    }
}

fn env_path(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(fallback))
}

/// The targets on this PC, with their folders resolved.
pub fn targets() -> Vec<Target> {
    let windir = env_path("SystemRoot", r"C:\Windows");
    let local = env_path("LOCALAPPDATA", r"C:\Users\Default\AppData\Local");
    let temp = std::env::temp_dir();
    let hour = Duration::from_secs(3600);
    vec![
        Target {
            id: "temp",
            title: "Archivos temporales",
            description: "Restos que dejan instaladores y programas en las carpetas Temp. Se conservan los de la última hora.",
            kind: Kind::Folders,
            paths: vec![temp, windir.join("Temp")],
            min_age: hour,
            needs_admin: false,
            default_on: true,
        },
        Target {
            id: "recyclebin",
            title: "Papelera de reciclaje",
            description: "Vacía la papelera de todas las unidades.",
            kind: Kind::RecycleBin,
            paths: vec![],
            min_age: Duration::ZERO,
            needs_admin: false,
            default_on: true,
        },
        Target {
            id: "windows-update",
            title: "Caché de Windows Update",
            description: "Actualizaciones ya descargadas e instaladas. Windows las vuelve a bajar si le hacen falta.",
            kind: Kind::Folders,
            paths: vec![windir.join("SoftwareDistribution").join("Download")],
            min_age: hour,
            needs_admin: true,
            default_on: true,
        },
        Target {
            id: "shader-cache",
            title: "Caché de shaders de DirectX",
            description: "Shaders compilados de juegos. Se regeneran solos; útil si un juego da tirones tras actualizar el driver.",
            kind: Kind::Folders,
            paths: vec![local.join("D3DSCache")],
            min_age: Duration::ZERO,
            needs_admin: false,
            default_on: false,
        },
        Target {
            id: "thumbnails",
            title: "Caché de miniaturas",
            description: "Miniaturas de imágenes y vídeos del Explorador. Se regeneran al abrir las carpetas.",
            kind: Kind::Files {
                prefix: "thumbcache_",
                suffix: ".db",
            },
            paths: vec![local.join(r"Microsoft\Windows\Explorer")],
            min_age: Duration::ZERO,
            needs_admin: false,
            default_on: false,
        },
        Target {
            id: "crash-dumps",
            title: "Volcados de errores",
            description: "Informes que dejan los programas al cerrarse de golpe.",
            kind: Kind::Folders,
            paths: vec![local.join("CrashDumps")],
            min_age: Duration::ZERO,
            needs_admin: false,
            default_on: true,
        },
        Target {
            id: "prefetch",
            title: "Prefetch",
            description: "Datos con los que Windows acelera el arranque de apps. Al borrarlos, los primeros arranques serán algo más lentos.",
            kind: Kind::Folders,
            paths: vec![windir.join("Prefetch")],
            min_age: Duration::ZERO,
            needs_admin: true,
            default_on: false,
        },
    ]
}

/// Refuses folders that are too high up to empty: drive roots, the Windows
/// folder, the user profile and anything directly under a drive. This guards
/// against a misconfigured `TEMP` pointing at `C:\` or the profile.
pub fn is_safe_dir(dir: &Path) -> bool {
    use std::path::Component;
    let normal = dir
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .count();
    if normal < 2 {
        return false;
    }
    let same = |var: &str| {
        std::env::var_os(var)
            .map(PathBuf::from)
            .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(dir.as_os_str()))
    };
    !(same("SystemRoot")
        || same("USERPROFILE")
        || same("ProgramFiles")
        || same("LOCALAPPDATA")
        || same("APPDATA"))
}

/// Symlinks and junctions are reparse points; the cleaner never enters or deletes through them.
fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || meta.file_type().is_symlink()
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn old_enough(meta: &fs::Metadata, min_age: Duration, now: SystemTime) -> bool {
    if min_age.is_zero() {
        return true;
    }
    let newest = [meta.modified().ok(), meta.created().ok()]
        .into_iter()
        .flatten()
        .max();
    match newest {
        Some(t) => now.duration_since(t).unwrap_or_default() >= min_age,
        None => false,
    }
}

/// Walks `dir` without following links and calls `f` on each file.
fn walk(dir: &Path, f: &mut dyn FnMut(&Path, &fs::Metadata)) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        // On Windows this comes from the directory listing itself, with no extra
        // system call per file, and describes the link rather than its target.
        let Ok(meta) = e.metadata() else { continue };
        if is_link(&meta) {
            continue;
        }
        let path = e.path();
        if meta.is_dir() {
            walk(&path, f);
        } else {
            f(&path, &meta);
        }
    }
}

fn matches(kind: Kind, path: &Path) -> bool {
    match kind {
        Kind::Files { prefix, suffix } => path
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .is_some_and(|n| n.starts_with(prefix) && n.ends_with(suffix)),
        _ => true,
    }
}

/// Files directly in `dir` (for `Files`) or anywhere under it (for `Folders`).
fn files_in(kind: Kind, dir: &Path, f: &mut dyn FnMut(&Path, &fs::Metadata)) {
    match kind {
        Kind::Files { .. } => {
            let Ok(entries) = fs::read_dir(dir) else { return };
            for e in entries.flatten() {
                let path = e.path();
                if let Ok(meta) = e.metadata()
                    && meta.is_file()
                    && !is_link(&meta)
                    && matches(kind, &path)
                {
                    f(&path, &meta);
                }
            }
        }
        _ => walk(dir, f),
    }
}

/// How much the target would free right now.
pub fn measure(t: &Target) -> Report {
    if t.kind == Kind::RecycleBin {
        return recycle_bin_size();
    }
    let now = SystemTime::now();
    let mut r = Report::default();
    for dir in t.paths.iter().filter(|d| is_safe_dir(d)) {
        files_in(t.kind, dir, &mut |_, meta| {
            if old_enough(meta, t.min_age, now) {
                r.bytes += meta.len();
                r.files += 1;
            } else {
                r.skipped += 1;
            }
        });
    }
    r
}

/// Deletes empty folders under `dir` (not `dir` itself), never through links.
fn prune_empty(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        if let Ok(meta) = fs::symlink_metadata(&path)
            && meta.is_dir()
            && !is_link(&meta)
        {
            prune_empty(&path);
            // Fails, as wanted, when something is still inside.
            let _ = fs::remove_dir(&path);
        }
    }
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            // Read-only files: clear the flag and try once more.
            let mut perms = fs::metadata(path)?.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            fs::set_permissions(path, perms)?;
            fs::remove_file(path)
        }
        other => other,
    }
}

/// Empties the target. Files that cannot be deleted are counted, not fatal.
pub fn clean(t: &Target) -> Report {
    if t.kind == Kind::RecycleBin {
        return empty_recycle_bin();
    }
    let now = SystemTime::now();
    let mut total = Report::default();
    for dir in t.paths.iter().filter(|d| is_safe_dir(d)) {
        let mut r = Report::default();
        files_in(t.kind, dir, &mut |path, meta| {
            if !old_enough(meta, t.min_age, now) {
                r.skipped += 1;
                return;
            }
            match remove_file(path) {
                Ok(()) => {
                    r.bytes += meta.len();
                    r.files += 1;
                }
                Err(_) => r.skipped += 1,
            }
        });
        if t.kind == Kind::Folders {
            prune_empty(dir);
        }
        total.add(r);
    }
    total
}

#[cfg(windows)]
fn recycle_bin_size() -> Report {
    use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
    use windows::core::PCWSTR;
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    match unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) } {
        Ok(()) => Report {
            bytes: info.i64Size.max(0) as u64,
            files: info.i64NumItems.max(0) as u64,
            skipped: 0,
        },
        Err(_) => Report::default(),
    }
}

#[cfg(windows)]
fn empty_recycle_bin() -> Report {
    use windows::Win32::UI::Shell::{
        SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW,
    };
    use windows::core::PCWSTR;
    let before = recycle_bin_size();
    let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    // Fails with an "empty" error when there is nothing to remove, which is fine.
    let _ = unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), flags) };
    let after = recycle_bin_size();
    Report {
        bytes: before.bytes.saturating_sub(after.bytes),
        files: before.files.saturating_sub(after.files),
        skipped: after.files,
    }
}

#[cfg(not(windows))]
fn recycle_bin_size() -> Report {
    Report::default()
}

#[cfg(not(windows))]
fn empty_recycle_bin() -> Report {
    Report::default()
}

/// Bytes as a short Spanish label: "1,4 GB".
pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[i]).replace('.', ",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ember-clean-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn folder_target(dir: &Path, min_age: Duration) -> Target {
        Target {
            id: "t",
            title: "t",
            description: "d",
            kind: Kind::Folders,
            paths: vec![dir.to_path_buf()],
            min_age,
            needs_admin: false,
            default_on: true,
        }
    }

    #[test]
    fn empties_contents_but_keeps_the_root() {
        let d = scratch("contents");
        fs::create_dir_all(d.join("a/b")).unwrap();
        fs::write(d.join("x.tmp"), [0u8; 100]).unwrap();
        fs::write(d.join("a/b/y.tmp"), [0u8; 50]).unwrap();
        let t = folder_target(&d, Duration::ZERO);
        assert_eq!(
            measure(&t),
            Report {
                bytes: 150,
                files: 2,
                skipped: 0
            }
        );
        assert_eq!(
            clean(&t),
            Report {
                bytes: 150,
                files: 2,
                skipped: 0
            }
        );
        assert!(d.exists());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 0);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn recent_files_are_kept() {
        let d = scratch("recent");
        fs::write(d.join("new.tmp"), [0u8; 10]).unwrap();
        let t = folder_target(&d, Duration::from_secs(3600));
        assert_eq!(
            clean(&t),
            Report {
                bytes: 0,
                files: 0,
                skipped: 1
            }
        );
        assert!(d.join("new.tmp").exists());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn file_targets_only_touch_matching_names() {
        let d = scratch("files");
        fs::write(d.join("thumbcache_256.db"), [0u8; 10]).unwrap();
        fs::write(d.join("iconcache_256.db"), [0u8; 10]).unwrap();
        fs::create_dir(d.join("thumbcache_dir.db")).unwrap();
        let t = Target {
            kind: Kind::Files {
                prefix: "thumbcache_",
                suffix: ".db",
            },
            ..folder_target(&d, Duration::ZERO)
        };
        assert_eq!(clean(&t).files, 1);
        assert!(d.join("iconcache_256.db").exists());
        assert!(d.join("thumbcache_dir.db").exists());
        let _ = fs::remove_dir_all(d);
    }

    /// The most important rule: a junction inside a cleaned folder must not lead
    /// the cleaner into the folder it points at.
    #[cfg(windows)]
    #[test]
    fn never_follows_junctions() {
        let outside = scratch("outside");
        fs::write(outside.join("precious.txt"), b"keep me").unwrap();
        let d = scratch("junction");
        let link = d.join("link");
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "could not create a junction");
        assert!(link.join("precious.txt").exists());

        let t = folder_target(&d, Duration::ZERO);
        assert_eq!(measure(&t).files, 0);
        clean(&t);
        assert!(outside.join("precious.txt").exists(), "followed the junction");

        let _ = fs::remove_dir(&link);
        let _ = fs::remove_dir_all(d);
        let _ = fs::remove_dir_all(outside);
    }

    #[test]
    fn refuses_dangerous_roots() {
        assert!(!is_safe_dir(Path::new(r"C:\")));
        assert!(!is_safe_dir(Path::new(r"C:\Users")));
        assert!(!is_safe_dir(Path::new(r"D:\Games")));
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            assert!(!is_safe_dir(Path::new(&profile)));
        }
        if let Some(root) = std::env::var_os("SystemRoot") {
            assert!(!is_safe_dir(Path::new(&root)));
            assert!(is_safe_dir(&Path::new(&root).join("Temp")));
        }
        assert!(is_safe_dir(&std::env::temp_dir()));
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human(512), "512 B");
        assert_eq!(human(1536), "1,5 KB");
        assert_eq!(human(3 * 1024 * 1024 * 1024), "3,0 GB");
    }
}
