//! Copies of the work that has not been saved, to recover it after a failure.
//!
//! Each running program holds a lock on its own files. A copy without a
//! holder belongs to a program that did not close normally.

use super::{lock, Engine, ProjectState};
use serde::{Deserialize, Serialize};
use stataxis_core::events::now_ms;
use stataxis_core::{t, ProjectManifest, Result, StatError};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

pub(super) struct Session {
    dir: PathBuf,
    id: String,
    _lock: File,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recoverable {
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// File of the project, when it had been saved at least once.
    pub path: Option<String>,
    pub saved_at: i64,
}

fn failure(path: &Path) -> impl Fn(std::io::Error) -> StatError + '_ {
    move |e| StatError::io(path.display().to_string(), e)
}

fn remove(dir: &Path, id: &str) {
    for x in ["json", "stataxis", "lock"] {
        let _ = fs::remove_file(dir.join(format!("{id}.{x}")));
    }
}

impl Engine {
    /// Folder of the recovery copies. Without it they are not made.
    pub fn set_recovery_dir(&self, dir: &Path) -> Result<()> {
        fs::create_dir_all(dir).map_err(failure(dir))?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let path = dir.join(format!("{id}.lock"));
        let file = File::create(&path).map_err(failure(&path))?;
        file.lock().map_err(failure(&path))?;
        *lock(&self.0.recovery) = Some(Session { dir: dir.into(), id, _lock: file });
        Ok(())
    }

    /// Writes a copy of the current work; `path` is the file it belongs to.
    pub fn autosave(&self, path: Option<String>) -> Result<()> {
        let Some((dir, id)) = lock(&self.0.recovery).as_ref().map(|s| (s.dir.clone(), s.id.clone())) else { return Ok(()) };
        let m = self.manifest_with_data()?;
        let info = Recoverable { id: id.clone(), name: m.name.clone(), path, saved_at: now_ms() };
        m.save(&dir.join(format!("{id}.stataxis")))?;
        let file = dir.join(format!("{id}.json"));
        fs::write(&file, serde_json::to_vec(&info)?).map_err(failure(&file))
    }

    /// The work is saved or discarded, so its copy is no longer needed.
    pub fn forget_autosave(&self) {
        if let Some(s) = lock(&self.0.recovery).as_ref() {
            for x in ["json", "stataxis"] {
                let _ = fs::remove_file(s.dir.join(format!("{}.{x}", s.id)));
            }
        }
    }

    /// Copies left by programs that did not close normally, latest first.
    pub fn recoverable(&self) -> Vec<Recoverable> {
        let guard = lock(&self.0.recovery);
        let Some(s) = guard.as_ref() else { return vec![] };
        let mut out = Vec::new();
        for path in fs::read_dir(&s.dir).into_iter().flatten().flatten().map(|e| e.path()) {
            let Some(id) = path.file_stem().map(|n| n.to_string_lossy().into_owned()) else { continue };
            if path.extension().is_none_or(|x| x != "lock") || id == s.id {
                continue;
            }
            // Held by another window that is still open.
            if File::open(&path).is_ok_and(|f| f.try_lock().is_err()) {
                continue;
            }
            let info = fs::read(path.with_extension("json")).ok().and_then(|b| serde_json::from_slice::<Recoverable>(&b).ok());
            match info {
                Some(i) if path.with_extension("stataxis").exists() => out.push(Recoverable { id, ..i }),
                _ => remove(&s.dir, &id),
            }
        }
        out.sort_by_key(|r| std::cmp::Reverse(r.saved_at));
        out
    }

    fn orphan(&self, id: &str) -> Result<(PathBuf, Recoverable)> {
        let found = self.recoverable().into_iter().find(|r| r.id == id);
        let dir = lock(&self.0.recovery).as_ref().map(|s| s.dir.clone());
        dir.zip(found).ok_or_else(|| StatError::NotFound(t!("la copia de recuperación").into()))
    }

    /// Opens a copy and takes charge of it.
    pub fn recover(&self, id: &str) -> Result<(ProjectState, Recoverable)> {
        let (dir, info) = self.orphan(id)?;
        let state = self.open_manifest(ProjectManifest::load(&dir.join(format!("{id}.stataxis")))?);
        self.autosave(info.path.clone())?;
        remove(&dir, id);
        Ok((state, info))
    }

    pub fn discard_recovery(&self, id: &str) -> Result<()> {
        let (dir, _) = self.orphan(id)?;
        remove(&dir, id);
        Ok(())
    }
}
