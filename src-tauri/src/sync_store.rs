//! Encrypted per-destination outbox and incoming review queue.
use crate::core::{AppError, Result};
use paste3000_core::{
    sync_cipher::{seal_delta, LocalKey, MAX_STATE},
    sync_journal::{Delta, Journal, MAX_PENDING},
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub(crate) fn invalid() -> AppError {
    AppError::Clipboard("Unable to verify the encrypted queue, destination or passphrase".into())
}

/// Keep the reviewed identities local. Only the active head gets a sequence and wire bytes.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Queue<T> {
    pub journal: Journal,
    pub outbox: Vec<T>,
    pub wire: Option<Vec<u8>>,
    // Older encrypted journals lack this proof. Treat those prepared heads as possibly sent.
    #[serde(default)]
    pub unattempted: bool,
    pub drive_id: Option<String>,
    pub inbox: Vec<Delta>,
}
impl<T> Queue<T> {
    fn validate(&self) -> Result<()> {
        self.journal.validate().map_err(|_| invalid())?;
        if (self.drive_id.is_some() || self.unattempted) && self.wire.is_none() {
            return Err(invalid());
        }
        if self.outbox.len() > MAX_PENDING
            || self.journal.pending_count() != usize::from(self.wire.is_some())
            || self.wire.as_ref().is_some_and(|b| {
                self.outbox.is_empty() || b.len() > 65536 || !b.starts_with(b"PASTE3000DELTA1")
            })
        {
            return Err(invalid());
        }
        for (i, d) in self.inbox.iter().enumerate() {
            d.validate().map_err(|_| invalid())?;
            if self.journal.next_for(&d.device) != Ok(d.seq)
                || self.inbox[..i].iter().any(|x| x.device == d.device)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
    pub fn pair(&mut self, id: &str) -> Result<()> {
        self.journal.pair(id).map_err(|_| invalid())
    }
    pub fn revoke(&mut self, id: &str) -> Result<()> {
        self.journal.revoke(id).map_err(|_| invalid())?;
        self.inbox.retain(|d| d.device != id);
        Ok(())
    }
    pub fn enqueue(&mut self, reviewed: T) -> Result<()> {
        if self.outbox.len() >= MAX_PENDING {
            return Err(invalid());
        }
        self.outbox.push(reviewed);
        Ok(())
    }
    pub fn discard(&mut self) -> Result<()> {
        if self.outbox.is_empty() || (self.wire.is_some() && !self.unattempted) {
            return Err(AppError::Clipboard(
                "A sent batch needs a verified receipt before removal".into(),
            ));
        }
        if self.unattempted {
            self.journal
                .undo_unsent_reservation()
                .map_err(|_| invalid())?;
            self.unattempted = false;
            self.wire = None;
            self.drive_id = None;
        }
        self.outbox.remove(0);
        Ok(())
    }
    pub fn prepare(&mut self, texts: Vec<String>, pass: &str) -> Result<()> {
        if self.outbox.is_empty() || self.wire.is_some() {
            return Err(invalid());
        }
        self.journal.enqueue(texts).map_err(|_| invalid())?;
        self.unattempted = true;
        self.wire = Some(
            seal_delta(self.journal.pending().ok_or_else(invalid)?, pass).map_err(|_| invalid())?,
        );
        Ok(())
    }
    pub fn reserve_drive_id(&mut self, id: String) -> Result<()> {
        if self.wire.is_none()
            || self.drive_id.is_some()
            || id.is_empty()
            || id.len() > 256
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        {
            return Err(invalid());
        }
        self.drive_id = Some(id);
        Ok(())
    }
    pub fn ack(&mut self, received: &[u8]) -> Result<()> {
        if self.wire.as_deref() != Some(received) || self.outbox.is_empty() {
            return Err(invalid());
        }
        let head = self.journal.pending().ok_or_else(invalid)?.clone();
        self.journal.ack(&head).map_err(|_| invalid())?;
        self.unattempted = false;
        self.wire = None;
        self.drive_id = None;
        self.outbox.remove(0);
        Ok(())
    }
    pub fn stage(&mut self, d: Delta) -> Result<()> {
        d.validate().map_err(|_| invalid())?;
        if self.journal.next_for(&d.device) != Ok(d.seq)
            || self.inbox.iter().any(|x| x.device == d.device)
        {
            return Err(invalid());
        }
        self.inbox.push(d);
        Ok(())
    }
    pub fn accept(&mut self, reviewed: &Delta) -> Result<()> {
        if self.inbox.first() != Some(reviewed) || self.journal.receive(reviewed) != Ok(true) {
            return Err(invalid());
        }
        self.inbox.remove(0);
        Ok(())
    }
}

pub(crate) struct Store<T> {
    pub state: Queue<T>,
    path: PathBuf,
    scope: String,
    key: LocalKey,
    _writer: File,
    revision: blake3::Hash,
}
fn read_current(path: &Path) -> Result<Vec<u8>> {
    let md = fs::symlink_metadata(path).map_err(|_| invalid())?;
    if !md.file_type().is_file() || md.len() > MAX_STATE as u64 {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| invalid())?
        .take(MAX_STATE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.len() > MAX_STATE {
        return Err(invalid());
    }
    Ok(bytes)
}
impl<T: Serialize + DeserializeOwned + Clone> Store<T> {
    pub fn load(root: &Path, scope: &str, pass: &str) -> Result<Self> {
        if !root.is_absolute()
            || !root
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_dir())
        {
            return Err(invalid());
        }
        let path = root.join(format!(
            "stream-{}.p3queue",
            blake3::hash(scope.as_bytes()).to_hex()
        ));
        let lock = path.with_extension("p3lock");
        if lock
            .symlink_metadata()
            .is_ok_and(|m| !m.file_type().is_file())
        {
            return Err(invalid());
        }
        let writer = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock)
            .map_err(|_| invalid())?;
        writer.try_lock().map_err(|_| invalid())?;
        let (key, state, revision) = if path.try_exists().map_err(|_| invalid())? {
            let bytes = read_current(&path)?;
            let (key, state) =
                LocalKey::open::<Queue<T>>(&bytes, pass, scope).map_err(|_| invalid())?;
            state.validate()?;
            (key, state, blake3::hash(&bytes))
        } else {
            let key = LocalKey::new(pass).map_err(|_| invalid())?;
            let state = Queue {
                journal: Journal::new(&uuid::Uuid::new_v4().to_string()).map_err(|_| invalid())?,
                outbox: vec![],
                inbox: vec![],
                wire: None,
                unattempted: false,
                drive_id: None,
            };
            let bytes = key.seal(scope, &state).map_err(|_| invalid())?;
            persist(&path, &bytes, true)?;
            (key, state, blake3::hash(&bytes))
        };
        Ok(Self {
            path,
            scope: scope.into(),
            key,
            state,
            _writer: writer,
            revision,
        })
    }
    pub fn check(&self) -> Result<()> {
        if blake3::hash(&read_current(&self.path)?) != self.revision {
            return Err(invalid());
        }
        Ok(())
    }
    /// Publish the in-memory transition only after the sibling file is installed.
    pub fn commit(&mut self, change: impl FnOnce(&mut Queue<T>) -> Result<()>) -> Result<()> {
        let mut next = self.state.clone();
        change(&mut next)?;
        next.validate()?;
        let bytes = self.key.seal(&self.scope, &next).map_err(|_| invalid())?;
        self.check()?;
        persist(&self.path, &bytes, false)?;
        self.revision = blake3::hash(&bytes);
        self.state = next;
        Ok(())
    }
}
fn persist(path: &Path, bytes: &[u8], new: bool) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or_else(invalid)?)
        .map_err(|_| invalid())?;
    tmp.write_all(bytes)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|_| invalid())?;
    if new {
        tmp.persist_noclobber(path)
    } else {
        tmp.persist(path)
    }
    .map_err(|_| invalid())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const PASS: &str = "offline synthetic sync";
    const PEER: &str = "392cb696-f32e-443f-b276-86166bf2eff5";
    fn put(queue: &mut Store<String>, text: &str) {
        queue.commit(|s| s.enqueue(text.to_owned())).unwrap();
    }
    #[test]
    fn restart_keeps_exact_retry_body_and_conflicts_never_advance() {
        let dir = tempfile::tempdir().unwrap();
        let mut q = Store::<String>::load(dir.path(), "folder", PASS).unwrap();
        assert!(Store::<String>::load(dir.path(), "folder", PASS).is_err());
        put(&mut q, "first synthetic note");
        put(&mut q, "second synthetic note");
        q.commit(|s| s.discard()).unwrap();
        let id = q.state.journal.device().to_owned();
        q.commit(|s| s.prepare(vec!["second synthetic note".into()], PASS))
            .unwrap();
        q.commit(|s| s.reserve_drive_id("preallocated-id".to_owned()))
            .unwrap();
        assert!(q
            .commit(|s| s.reserve_drive_id("other-id".to_owned()))
            .is_err());
        q.commit(|s| {
            s.unattempted = false;
            Ok(())
        })
        .unwrap();
        let expected = q.state.wire.clone().unwrap();
        assert_eq!(q.state.journal.pending().unwrap().seq, 1);
        let file = q.path.clone();
        drop(q);
        assert!(!std::fs::read(&file)
            .unwrap()
            .windows(9)
            .any(|w| w == b"synthetic"));
        assert!(Store::<String>::load(dir.path(), "folder", "wrong synthetic passphrase").is_err());
        let mut q = Store::<String>::load(dir.path(), "folder", PASS).unwrap();
        assert_eq!(q.state.journal.device(), id);
        assert_eq!(q.state.wire.as_ref(), Some(&expected));
        assert_eq!(q.state.drive_id.as_deref(), Some("preallocated-id"));
        assert!(q.commit(|s| s.discard()).is_err());
        assert!(q.commit(|s| s.ack(b"different")).is_err());
        assert_eq!(q.state.outbox.len(), 1);
        q.commit(|s| s.ack(&expected)).unwrap();
        assert_eq!(q.state.outbox.len(), 0);
        drop(q);
        std::fs::write(file, b"invalid").unwrap();
        assert!(Store::<String>::load(dir.path(), "folder", PASS).is_err());
    }
    #[test]
    fn incoming_waits_for_review_and_revoke_removes_cached_delta() {
        let dir = tempfile::tempdir().unwrap();
        let mut q = Store::<String>::load(dir.path(), "folder", PASS).unwrap();
        let d = Delta {
            device: PEER.into(),
            seq: 1,
            items: vec!["synthetic".into()],
        };
        assert!(q.commit(|s| s.stage(d.clone())).is_err());
        q.commit(|s| s.pair(PEER)).unwrap();
        q.commit(|s| s.stage(d.clone())).unwrap();
        assert_eq!(q.state.journal.next_for(PEER).unwrap(), 1);
        assert!(q.commit(|s| s.stage(d.clone())).is_err());
        q.commit(|s| s.revoke(PEER)).unwrap();
        assert!(q.state.inbox.is_empty());
        assert!(q.commit(|s| s.stage(d.clone())).is_err());
        q.commit(|s| s.pair(PEER)).unwrap();
        q.commit(|s| s.stage(d.clone())).unwrap();
        q.commit(|s| s.accept(&d)).unwrap();
        assert_eq!(q.state.journal.next_for(PEER).unwrap(), 2);
        assert!(q.commit(|s| s.stage(d)).is_err());
    }
    #[test]
    fn disk_failure_preserves_last_committed_queue() {
        let dir = tempfile::tempdir().unwrap();
        let mut q = Store::<String>::load(dir.path(), "folder", PASS).unwrap();
        let path = q.path.clone();
        let state = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(q.commit(|s| s.enqueue("secret text".into())).is_err());
        assert!(q.state.outbox.is_empty());
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, state).unwrap();
        drop(q);
        let q = Store::<String>::load(dir.path(), "folder", PASS).unwrap();
        assert!(q.state.outbox.is_empty());
    }
}
