//! One bounded transfer step. A matching remote readback is the only acknowledgement.
use crate::{
    core::Result,
    sync_remote::Remote,
    sync_store::{invalid, Store},
};
use paste3000_core::sync_cipher::{delta_name, open_delta};
use serde::{de::DeserializeOwned, Serialize};
use zeroize::Zeroizing;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Fault {
    Offline,
    Conflict,
    Blocked,
}

pub(crate) trait Objects {
    async fn get(&mut self, name: &str) -> Result<Option<Vec<u8>>>;
    async fn reserve(&mut self) -> Result<Option<String>> {
        Ok(None)
    }
    async fn create(&mut self, name: &str, bytes: &[u8], id: Option<&str>) -> Result<bool>;
}

impl Objects for Remote {
    async fn get(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        Remote::get(self, name).await
    }
    async fn create(&mut self, name: &str, bytes: &[u8], id: Option<&str>) -> Result<bool> {
        if id.is_some() {
            return Err(invalid());
        }
        Remote::create(self, name, bytes).await
    }
}

/// A failed POST/PUT may have committed. Look up the encrypted bytes first, including after restart.
pub(crate) async fn send<T: Clone + Serialize + DeserializeOwned>(
    store: &mut Store<T>,
    remote: &mut impl Objects,
    recheck: impl AsyncFnOnce() -> Result<()>,
) -> std::result::Result<(), Fault> {
    store.check().map_err(|_| Fault::Blocked)?;
    let delta = store.state.journal.pending().ok_or(Fault::Blocked)?;
    let name = delta_name(&delta.device, delta.seq);
    let received = match remote.get(&name).await.map_err(|_| Fault::Offline)? {
        Some(data) => data,
        None => {
            if store.state.drive_id.is_none() {
                if let Some(id) = remote.reserve().await.map_err(|_| Fault::Offline)? {
                    store
                        .commit(|q| q.reserve_drive_id(id))
                        .map_err(|_| Fault::Blocked)?;
                }
            }
            store.check().map_err(|_| Fault::Blocked)?;
            recheck().await.map_err(|_| Fault::Blocked)?;
            if store.state.unattempted {
                // Commit before the first write. A timeout or crash after this point can lose a receipt.
                store
                    .commit(|q| {
                        q.unattempted = false;
                        Ok(())
                    })
                    .map_err(|_| Fault::Blocked)?;
            }
            let body = store.state.wire.as_deref().ok_or(Fault::Blocked)?;
            remote
                .create(&name, body, store.state.drive_id.as_deref())
                .await
                .map_err(|_| Fault::Offline)?;
            remote
                .get(&name)
                .await
                .map_err(|_| Fault::Offline)?
                .ok_or(Fault::Offline)?
        }
    };
    if Some(received.as_slice()) != store.state.wire.as_deref() {
        return Err(Fault::Conflict);
    }
    store
        .commit(|q| q.ack(&received))
        .map_err(|_| Fault::Blocked)
}

/// Only the next object per explicitly trusted sender is eligible for local review.
pub(crate) async fn receive<T: Clone + Serialize + DeserializeOwned>(
    store: &mut Store<T>,
    remote: &mut impl Objects,
    peer: &str,
    pass: &str,
) -> std::result::Result<bool, Fault> {
    if store.state.inbox.iter().any(|d| d.device == peer) {
        return Ok(false);
    }
    let seq = store
        .state
        .journal
        .next_for(peer)
        .map_err(|_| Fault::Blocked)?;
    store.check().map_err(|_| Fault::Blocked)?;
    let Some(bytes) = remote
        .get(&delta_name(peer, seq))
        .await
        .map_err(|_| Fault::Offline)?
    else {
        return Ok(false);
    };
    let password = Zeroizing::new(pass.to_owned());
    let device = peer.to_owned();
    let delta = tokio::task::spawn_blocking(move || open_delta(&bytes, &password, &device, seq))
        .await
        .map_err(|_| Fault::Blocked)?
        .map_err(|_| Fault::Conflict)?;
    store
        .commit(|q| q.stage(delta))
        .map_err(|_| Fault::Blocked)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    const PASS: &str = "synthetic device exchange";
    #[derive(Default)]
    struct Server {
        objects: BTreeMap<String, Vec<u8>>,
        offline: bool,
        lost_response: bool,
        creates: u32,
    }
    impl Objects for Server {
        async fn get(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
            if self.offline {
                return Err(invalid());
            }
            Ok(self.objects.get(name).cloned())
        }
        async fn create(&mut self, name: &str, bytes: &[u8], _id: Option<&str>) -> Result<bool> {
            if self.objects.contains_key(name) {
                return Ok(false);
            }
            self.creates += 1;
            self.objects.insert(name.into(), bytes.to_vec());
            if self.lost_response {
                return Err(invalid());
            }
            Ok(true)
        }
    }
    #[tokio::test]
    async fn dropped_receipt_survives_restart_and_device_b_reviews_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Store::<String>::load(dir.path(), "test-a", PASS).unwrap();
        let mut b = Store::<String>::load(dir.path(), "test-b", PASS).unwrap();
        let id = a.state.journal.device().to_owned();
        b.commit(|q| q.pair(&id)).unwrap();
        let text = "synthetic payload".to_string();
        a.commit(|q| {
            q.enqueue(text.clone())?;
            q.prepare(vec![text.clone()], PASS)
        })
        .unwrap();
        let mut server = Server {
            lost_response: true,
            ..Default::default()
        };
        assert_eq!(
            send(&mut a, &mut server, async || Ok(())).await,
            Err(Fault::Offline)
        );
        assert_eq!(a.state.outbox.len(), 1);
        drop(a);
        let mut a = Store::<String>::load(dir.path(), "test-a", PASS).unwrap();
        assert!(a.commit(|q| q.discard()).is_err());
        send(&mut a, &mut server, async || Ok(())).await.unwrap();
        assert_eq!(server.creates, 1);
        assert!(a.state.outbox.is_empty());
        assert!(receive(&mut b, &mut server, &id, PASS).await.unwrap());
        assert!(!receive(&mut b, &mut server, &id, PASS).await.unwrap());
        let d = b.state.inbox[0].clone();
        assert_eq!(d.items, vec![text]);
        assert_eq!(b.state.journal.next_for(&id), Ok(1));
        b.commit(|q| q.accept(&d)).unwrap();
        assert_eq!(b.state.journal.next_for(&id), Ok(2));
        assert!(!receive(&mut b, &mut server, &id, PASS).await.unwrap());
    }
    #[tokio::test]
    async fn unsent_batch_can_be_discarded_after_failed_lookup_or_privacy_check() {
        let dir = tempfile::tempdir().unwrap();
        let mut queue = Store::<String>::load(dir.path(), "test-a", PASS).unwrap();
        let mut server = Server::default();
        for offline in [true, false] {
            queue
                .commit(|q| {
                    q.enqueue("cancel before create".into())?;
                    q.prepare(vec!["cancel before create".into()], PASS)
                })
                .unwrap();
            assert_eq!(queue.state.journal.pending().unwrap().seq, 1);
            server.offline = offline;
            let fault = send(&mut queue, &mut server, async || Err(invalid()))
                .await
                .unwrap_err();
            assert_eq!(
                fault,
                if offline {
                    Fault::Offline
                } else {
                    Fault::Blocked
                }
            );
            assert_eq!(server.creates, 0);
            drop(queue);
            queue = Store::<String>::load(dir.path(), "test-a", PASS).unwrap();
            queue.commit(|q| q.discard()).unwrap();
            assert!(queue.state.wire.is_none() && queue.state.journal.pending().is_none());
        }
    }

    #[tokio::test]
    async fn collision_and_changed_privacy_never_upload_or_ack() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = Store::<String>::load(dir.path(), "test-a", PASS).unwrap();
        let mut server = Server::default();
        a.commit(|q| {
            q.enqueue("plain".into())?;
            q.prepare(vec!["plain".into()], PASS)
        })
        .unwrap();
        assert_eq!(
            send(&mut a, &mut server, async || Err(invalid())).await,
            Err(Fault::Blocked)
        );
        let name = delta_name(a.state.journal.device(), 1);
        server.objects.insert(name.clone(), b"different".to_vec());
        assert_eq!(
            send(&mut a, &mut server, async || Ok(())).await,
            Err(Fault::Conflict)
        );
        assert_eq!(server.objects[&name], b"different");
        assert_eq!(server.creates, 0);
        assert_eq!(a.state.outbox.len(), 1);
    }
}
