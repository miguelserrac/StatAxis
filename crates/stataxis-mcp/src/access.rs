//! Which files external clients may touch.

use stataxis_core::{t, tf};
use stataxis_core::{Result, StatError};
use std::path::{Component, Path, PathBuf};

/// Without folders any local path is accepted; with folders only theirs.
#[derive(Debug, Clone, Default)]
pub struct AccessPolicy {
    pub folders: Vec<PathBuf>,
}

fn denied(path: &Path) -> StatError {
    StatError::PermissionDenied(tf!("«{}» está fuera de las carpetas permitidas para clientes MCP.", path.display()))
}

impl AccessPolicy {
    /// Checks a file that must exist and returns its real location.
    pub fn read(&self, path: &str) -> Result<PathBuf> {
        let path = local(path)?;
        let real = std::fs::canonicalize(&path).map_err(|e| StatError::io(path.display().to_string(), e))?;
        self.inside(&real)?;
        Ok(clean(real))
    }

    /// Checks a destination whose folder must exist.
    pub fn write(&self, path: &str) -> Result<PathBuf> {
        let path = local(path)?;
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(StatError::invalid(t!("Indica la ruta completa del archivo de destino.")));
        };
        let folder = std::fs::canonicalize(folder).map_err(|e| StatError::io(folder.display().to_string(), e))?;
        self.inside(&folder)?;
        let target = folder.join(name);
        // A link could lead outside the allowed folders.
        if target.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(denied(&target));
        }
        Ok(clean(target))
    }

    fn inside(&self, real: &Path) -> Result<()> {
        let ok = self.folders.is_empty() || self.folders.iter().filter_map(|f| std::fs::canonicalize(f).ok()).any(|f| real.starts_with(f));
        if ok { Ok(()) } else { Err(denied(real)) }
    }
}

/// Network locations are rejected: opening them would send the credentials of
/// the session to another machine.
fn local(path: &str) -> Result<PathBuf> {
    let p = PathBuf::from(path);
    let network = path.starts_with("\\\\") || path.starts_with("//");
    #[cfg(windows)]
    let network = network
        || matches!(p.components().next(), Some(Component::Prefix(x)) if !matches!(x.kind(), std::path::Prefix::Disk(_)));
    if network {
        return Err(StatError::PermissionDenied(t!("Los clientes MCP solo pueden usar archivos de este equipo, no rutas de red.").into()));
    }
    if !p.is_absolute() || p.components().any(|c| c == Component::ParentDir) {
        return Err(StatError::invalid(t!("Usa una ruta absoluta y sin «..».")));
    }
    Ok(p)
}

/// Removes the `\\?\` prefix that Windows adds to canonical paths.
fn clean(p: PathBuf) -> PathBuf {
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(s) if !s.starts_with("UNC\\") => PathBuf::from(s),
        _ => p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_enforced() {
        let allowed = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let write = |d: &Path| {
            let f = d.join("a.csv");
            std::fs::write(&f, "x\n1\n").unwrap();
            f.to_str().unwrap().to_string()
        };
        let (a, b) = (write(allowed.path()), write(other.path()));
        let open = AccessPolicy::default();
        assert!(open.read(&a).is_ok() && open.read(&b).is_ok());
        let p = AccessPolicy { folders: vec![allowed.path().into()] };
        assert!(p.read(&a).is_ok());
        assert_eq!(p.read(&b).unwrap_err().code(), "permission_denied");
        assert!(p.write(allowed.path().join("r.html").to_str().unwrap()).is_ok());
        assert_eq!(p.write(other.path().join("r.html").to_str().unwrap()).unwrap_err().code(), "permission_denied");
        for bad in ["relativo.csv", "//servidor/a.csv", "\\\\servidor\\a.csv"] {
            assert!(open.read(bad).is_err(), "{bad}");
        }
        assert!(p.read(&format!("{}/../x", allowed.path().display())).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_cannot_escape() {
        let allowed = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let secret = other.path().join("s.csv");
        std::fs::write(&secret, "x").unwrap();
        let link = allowed.path().join("l.csv");
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        let p = AccessPolicy { folders: vec![allowed.path().into()] };
        assert!(p.read(link.to_str().unwrap()).is_err() && p.write(link.to_str().unwrap()).is_err());
    }
}
