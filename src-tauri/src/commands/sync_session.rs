//! Explicit, session-only background synchronization for reviewed text batches.
use super::{
    cloud_sync::{confirm, require_preference},
    reviewed_sync_items, ReviewedItem,
};
use crate::{
    cloud_sync,
    core::{paths, AppError, Result},
    db::DatabaseState,
    drive_login::DriveSession,
    settings::SettingsStore,
    sync_drive,
    sync_exchange::{self, Fault, Objects},
    sync_remote::Remote,
    sync_store::{invalid, Store},
};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, time::Duration};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tokio::sync::{watch, Mutex, MutexGuard};
use zeroize::Zeroizing;

type Batch = Vec<ReviewedItem>;

#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum Destination {
    Storage(Remote),
    Google(DesktopAuthorization),
}
#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum DesktopAuthorization {
    Drive {
        client_id: String,
        client_secret: String,
    },
}

enum Connection {
    Storage(Remote),
    Google(DriveSession),
}
impl Objects for Connection {
    async fn get(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        match self {
            Self::Storage(s) => s.get(name).await,
            Self::Google(d) => sync_drive::get_delta(d.access_token().await?.as_str(), name).await,
        }
    }
    async fn reserve(&mut self) -> Result<Option<String>> {
        match self {
            Self::Storage(_) => Ok(None),
            Self::Google(d) => sync_drive::reserve(d.access_token().await?.as_str())
                .await
                .map(Some),
        }
    }
    async fn create(&mut self, name: &str, body: &[u8], id: Option<&str>) -> Result<bool> {
        match self {
            Self::Storage(s) => Objects::create(s, name, body, id).await,
            Self::Google(d) => {
                sync_drive::create_delta(
                    d.access_token().await?.as_str(),
                    name,
                    id.ok_or_else(invalid)?,
                    body,
                )
                .await
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum SyncAction {
    Status {},
    Connect {
        passphrase: String,
        remote: Destination,
    },
    Pair {
        peer: String,
    },
    Revoke {
        peer: String,
    },
    Automatic {
        enabled: bool,
    },
    Run {},
    Disconnect {},
    Enqueue {
        items: Batch,
    },
    Review {
        target_group_id: Option<String>,
    },
    Discard {},
}

#[derive(Serialize)]
pub(crate) struct SyncStatus {
    /// Request-local receipt. Other commands, including status reads, never replay it.
    enqueued: Option<bool>,
    connected: bool,
    automatic: bool,
    device: String,
    peers: Vec<String>,
    pending: usize,
    incoming: usize,
    provider: &'static str,
    last: &'static str,
}
impl SyncStatus {
    fn disconnected() -> Self {
        Self {
            enqueued: None,
            connected: false,
            automatic: false,
            device: String::new(),
            peers: vec![],
            pending: 0,
            incoming: 0,
            provider: "",
            last: "stopped",
        }
    }
}

pub(crate) struct SyncHub {
    active: Mutex<Option<Live>>,
    stop: watch::Sender<u64>,
}
impl Default for SyncHub {
    fn default() -> Self {
        Self {
            active: Mutex::new(None),
            stop: watch::channel(0).0,
        }
    }
}
impl SyncHub {
    /// Hold this guard through profile replacement. New sessions must wait for a stable database.
    pub(crate) async fn stop_for_change(&self) -> MutexGuard<'_, Option<Live>> {
        self.stop
            .send_modify(|epoch| *epoch = epoch.wrapping_add(1));
        let mut active = self.active.lock().await;
        *active = None;
        active
    }
}

pub(crate) struct Live {
    store: Store<Batch>,
    remote: Connection,
    root: PathBuf,
    pass: Zeroizing<String>,
    target: String,
    provider: &'static str,
    automatic: bool,
    last: &'static str,
}

fn storage_key(remote: &Remote) -> Result<String> {
    let account = match remote {
        Remote::WebDav { username, .. } => username,
        Remote::S3 { key_id, .. } => key_id,
    };
    Ok(format!(
        "{}\n{}",
        remote.reviewed_target()?,
        blake3::hash(account.as_bytes()).to_hex()
    ))
}

fn require_root(app: &AppHandle, root: &std::path::Path) -> Result<()> {
    if paths::state_dir(app)? != root || !root.is_dir() {
        return Err(invalid());
    }
    Ok(())
}

impl Live {
    async fn connect(
        app: &AppHandle,
        remote: Destination,
        pass: Zeroizing<String>,
    ) -> Result<Option<Self>> {
        if !(12..=128).contains(&pass.len()) || pass.chars().any(char::is_control) {
            return Err(invalid());
        }
        let (provider, target) = match &remote {
            Destination::Storage(s) => (
                if matches!(s, Remote::WebDav { .. }) {
                    "webDav"
                } else {
                    "s3"
                },
                s.reviewed_target()?,
            ),
            Destination::Google(_) => ("drive", "Google Drive / appDataFolder".into()),
        };
        if !confirm(app,format!("连接此同步位置？仅处理你确认的批次。持有相同位置访问权限和口令的人可以读取云端记录。\nConnect for reviewed batches only? Anyone with access to this destination and passphrase can read its records.\n\n{target}")) {return Ok(None)}
        let (remote, scope) = match remote {
            Destination::Storage(s) => {
                let scope = storage_key(&s)?;
                (Connection::Storage(s), scope)
            }
            Destination::Google(DesktopAuthorization::Drive {
                client_id,
                client_secret,
            }) => {
                let app_id = blake3::hash(client_id.as_bytes()).to_hex();
                let mut session = DriveSession::authorize(app, client_id, client_secret).await?;
                let account =
                    sync_drive::account_key(session.access_token().await?.as_str()).await?;
                (
                    Connection::Google(session),
                    format!("drive:{app_id}:{account}"),
                )
            }
        };
        let root = paths::state_dir(app)?;
        if !root.is_dir() {
            std::fs::create_dir(&root).map_err(|_| invalid())?;
        }
        let path = root.clone();
        let (store, pass) = tokio::task::spawn_blocking(move || {
            Store::load(&path, &scope, &pass).map(|s| (s, pass))
        })
        .await
        .map_err(|_| invalid())??;
        Ok(Some(Self {
            store,
            remote,
            root,
            pass,
            target,
            provider,
            automatic: false,
            last: "connected",
        }))
    }
    fn status(&self) -> SyncStatus {
        let queue = &self.store.state;
        SyncStatus {
            enqueued: None,
            connected: true,
            automatic: self.automatic,
            device: queue.journal.device().into(),
            peers: queue.journal.peers(),
            pending: queue.outbox.len(),
            incoming: queue.inbox.len(),
            provider: self.provider,
            last: self.last,
        }
    }
    async fn step(&mut self, app: &AppHandle) -> std::result::Result<&'static str, Fault> {
        require_root(app, &self.root)
            .and_then(|_| self.store.check())
            .map_err(|_| Fault::Blocked)?;
        let mut changed = false;
        if let Some(rows) = self.store.state.outbox.first().cloned() {
            let pool = app.state::<DatabaseState>().pool().await;
            if self.store.state.wire.is_none() {
                let texts = reviewed_sync_items(app, &pool, &rows)
                    .await
                    .map_err(|_| Fault::Blocked)?;
                let mut prepared = self.store.state.clone();
                let password = self.pass.clone();
                let next = tokio::task::spawn_blocking(move || {
                    prepared.prepare(texts, &password).map(|_| prepared)
                })
                .await
                .map_err(|_| Fault::Blocked)?
                .map_err(|_| Fault::Blocked)?;
                self.store
                    .commit(|q| {
                        *q = next;
                        Ok(())
                    })
                    .map_err(|_| Fault::Blocked)?;
            }
            let root = &self.root;
            let expected = self
                .store
                .state
                .journal
                .pending()
                .ok_or(Fault::Blocked)?
                .items
                .clone();
            sync_exchange::send(&mut self.store, &mut self.remote, async || {
                require_root(app, root)?;
                if reviewed_sync_items(app, &pool, &rows).await? != expected {
                    return Err(invalid());
                }
                Ok(())
            })
            .await?;
            changed = true;
        }
        for peer in self.store.state.journal.peers() {
            require_root(app, &self.root).map_err(|_| Fault::Blocked)?;
            sync_exchange::receive(&mut self.store, &mut self.remote, &peer, &self.pass).await?;
        }
        Ok(if !self.store.state.inbox.is_empty() {
            "review"
        } else if changed {
            "synced"
        } else {
            "idle"
        })
    }
    async fn run(&mut self, app: &AppHandle) {
        self.last = match tokio::time::timeout(Duration::from_secs(110), self.step(app)).await {
            Ok(Ok(status)) => status,
            Ok(Err(Fault::Conflict)) => {
                self.automatic = false;
                "conflict"
            }
            Ok(Err(Fault::Blocked)) => {
                self.automatic = false;
                "blocked"
            }
            _ => "offline",
        };
    }
    async fn apply(&mut self, app: &AppHandle, action: SyncAction) -> Result<SyncStatus> {
        use SyncAction::*;
        require_root(app, &self.root)?;
        self.store.check()?;
        match action {
            Pair{peer}=>{
                if peer.len()!=36 || !uuid::Uuid::parse_str(&peer).is_ok_and(|id|id.to_string()==peer){return Err(invalid())}
                if confirm(app,format!("信任此设备的收件？导入仍需确认。\nTrust this device for incoming reviews?\n{peer}")){
                    self.store.commit(|q|q.pair(&peer))?;self.last="connected";
                }
            }
            Revoke{peer}=>{self.store.commit(|q|q.revoke(&peer))?;self.last="connected";}
            Automatic{enabled}=>{
                if !enabled || confirm(app,format!("本次运行每分钟发送已审核批次、接收待审文本？退出或断开后停止。\nSync reviewed batches every minute for this session?\n{}",self.target)) { self.automatic=enabled; }
            }
            Run{}=>self.run(app).await,
            Enqueue { items } => {
                let pool = app.state::<DatabaseState>().pool().await;
                let texts = reviewed_sync_items(app, &pool, &items).await?;
                cloud_sync::validate_items(&texts)?;
                let approved = confirm(app, format!(
                    "以下文本将加密后进入待发队列。请排除凭据和机密内容。\nQueue only these reviewed texts for transfer?\n{}\n\n{}",
                    self.target, texts.join("\n---\n")
                ));
                if approved {
                    reviewed_sync_items(app, &pool, &items).await?;
                    self.store.commit(|q| q.enqueue(items))?;
                    self.last = "queued";
                }
                return Ok(SyncStatus { enqueued: Some(approved), ..self.status() });
            }
            Review{target_group_id}=>{
                let Some(delta)=self.store.state.inbox.first().cloned() else{return Err(invalid())};
                let pool=app.state::<DatabaseState>().pool().await;
                let group=target_group_id.as_deref();
                let expected=cloud_sync::group_name(&pool,group).await?;
                let label=expected.as_deref().unwrap_or("未分组 / Ungrouped");
                cloud_sync::validate_items(&delta.items)?;
                if confirm(app,format!("仅向 {label} 追加以下文本？将跳过重复记录。\nAppend to {label} and skip duplicates?\n{} · #{}\n\n{}",delta.device,delta.seq,delta.items.join("\n---\n"))){
                    require_root(app,&self.root)?;
                    if app.state::<SettingsStore>().snapshot().clipboard.filters.excluded_app_ids.iter().any(|id|id.eq_ignore_ascii_case(cloud_sync::IMPORT_SOURCE_ID)){return Err(invalid())}
                    let n=cloud_sync::append_snapshot(&pool,&delta.items,group,expected.as_deref()).await?;
                    self.store.commit(|q|q.accept(&delta))?;
                    if n>0{let _=app.emit("clipboard://updated",serde_json::json!({"id":null,"deduplicated":false,"imported":true}));}
                    self.last="received";
                }
            }
            Discard{}=>{
                if confirm(app,"放弃最早一批尚未发送的记录？\nDiscard the oldest unsent batch?".into()){
                    self.store.commit(|q|q.discard())?;self.last="idle";
                }
            }
            _=>return Err(invalid()),
        }
        Ok(self.status())
    }
}

/// One supervised timer per connected session. Cancellation drops in-flight requests, never their journal.
async fn timer(app: AppHandle, mut cancel: watch::Receiver<u64>) {
    loop {
        tokio::select! {biased;
            _=cancel.changed()=>return,
            _=tokio::time::sleep(Duration::from_secs(60))=>{}
        }
        let hub = app.state::<SyncHub>();
        let Ok(mut guard) = hub.active.try_lock() else {
            continue;
        };
        if cancel.has_changed().unwrap_or(true) {
            return;
        }
        let Some(live) = guard.as_mut() else { return };
        if live.automatic {
            tokio::select! {biased; _=cancel.changed()=>return, _=live.run(&app)=>{} }
        }
    }
}

#[tauri::command]
pub(crate) async fn sync_session(
    app: AppHandle,
    window: WebviewWindow,
    hub: State<'_, SyncHub>,
    action: SyncAction,
) -> Result<SyncStatus> {
    require_preference(&window)?;
    if matches!(action, SyncAction::Disconnect {}) {
        drop(hub.stop_for_change().await);
        return Ok(SyncStatus::disconnected());
    }
    let mut cancel = hub.stop.subscribe();
    let mut guard = hub.active.lock().await;
    if cancel.has_changed().unwrap_or(true) {
        return Ok(SyncStatus::disconnected());
    }
    match action {
        SyncAction::Status {} => {}
        SyncAction::Connect { passphrase, remote } => {
            if guard.is_some() {
                return Err(AppError::Clipboard(
                    "Disconnect before switching destinations".into(),
                ));
            }
            *guard = tokio::select! {biased; _=cancel.changed()=>None, session=Live::connect(&app,remote,Zeroizing::new(passphrase))=>session? };
            if guard.is_some() {
                tauri::async_runtime::spawn(timer(app, cancel));
            }
        }
        action => {
            let live = guard.as_mut().ok_or_else(invalid)?;
            return tokio::select! {
                biased;
                _ = cancel.changed() => Ok(SyncStatus::disconnected()),
                result = live.apply(&app, action) => result,
            };
        }
    }
    Ok(guard
        .as_ref()
        .map(Live::status)
        .unwrap_or_else(SyncStatus::disconnected))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn untrusted_commands_cannot_choose_an_object_or_override_consent() {
        for a in [
            json!({"kind":"run","url":"https://example.invalid"}),
            json!({"kind":"automatic","enabled":true,"allHistory":true}),
            json!({"kind":"review","approved":true}),
            json!({"kind":"connect","passphrase":"test","remote":{"kind":"baidu"}}),
        ] {
            assert!(serde_json::from_value::<SyncAction>(a).is_err());
        }
        for a in [
            json!({"kind":"disconnect"}),
            json!({"kind":"status"}),
            json!({"kind":"review","targetGroupId":null}),
            json!({"kind":"automatic","enabled":false}),
        ] {
            assert!(serde_json::from_value::<SyncAction>(a).is_ok());
        }
    }
    #[test]
    fn drive_connect_accepts_desktop_consent_only() {
        let mut input = json!({"kind":"connect","passphrase":"synthetic test","remote":{
          "kind":"drive","clientId":"test.apps.googleusercontent.com","clientSecret":""}});
        assert!(serde_json::from_value::<SyncAction>(input.clone()).is_ok());
        input["remote"]["accessToken"] = json!("must not be accepted");
        assert!(serde_json::from_value::<SyncAction>(input).is_err());
        for remote in [
            json!({"kind":"webDav","endpoint":"https://cloud.example.invalid/dir/","username":"u","password":"test"}),
            json!({"kind":"s3","endpoint":"https://s3.example.invalid","bucket":"test-bucket","region":"us-west-1","keyId":"example","secret":"test"}),
        ] {
            assert!(serde_json::from_value::<SyncAction>(
                json!({"kind":"connect","passphrase":"local test only","remote":remote})
            )
            .is_ok());
        }
    }
    #[test]
    fn changing_account_isolates_the_local_stream_without_exposing_a_secret() {
        let user = |name: &str| Remote::WebDav {
            endpoint: "https://example.invalid/sync/".into(),
            username: name.into(),
            password: "synthetic-only".into(),
        };
        let a = storage_key(&user("first-user")).unwrap();
        assert_ne!(a, storage_key(&user("second-user")).unwrap());
        assert!(!a.contains("synthetic-only") && !a.contains("first-user"));
    }
    #[tokio::test]
    async fn storage_move_cancels_timers_and_starts_disconnected() {
        let hub = SyncHub::default();
        let mut prior = hub.stop.subscribe();
        let guard = hub.stop_for_change().await;
        prior.changed().await.unwrap();
        assert!(guard.is_none());
        assert!(hub.active.try_lock().is_err());
        drop(guard);
        let status = SyncStatus::disconnected();
        assert!(!status.automatic && !status.connected);
        assert_eq!(status.enqueued, None);
        assert!(status.device.is_empty() && status.peers.is_empty());
    }
}
