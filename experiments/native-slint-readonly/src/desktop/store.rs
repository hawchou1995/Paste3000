//! Exclusive desktop history store for the dedicated `Paste3000-Native` directory.
//!
//! No application profile discovery, no guest entry point and no fallback. The
//! caller opens this store only from a synchronous context, controls clipboard
//! monitoring itself, and passes in events after monitoring is explicitly on.
//! Error messages are fixed strings and never include paths, ids or content.

use chrono::{DateTime, Utc};
use paste3000_core::{
    category_rules::CompiledRules,
    detect::detect_text_sub_kind,
    history_query::{ClipboardItemQuery, PreparedHistoryQuery},
    history_read,
    history_view::redact_list_summary,
    history_write::{content_hash, upsert_item, CaptureItem},
    secrets::contains_secret,
    settings::{validate_settings, Language, Settings},
    settings_file, ClipboardKind, Platform,
};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
    SqlitePool,
};
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::runtime::{Builder, Handle, Runtime};

const DIR_NAME: &str = "Paste3000-Native";
const DB_FILE: &str = "history.sqlite3";
const SETTINGS_FILE: &str = "settings.json";
const LOCK_FILE: &str = "store.lock";
const PAGE_SIZE: i64 = 20;
const MAX_OFFSET: i64 = 20_000;
const MAX_QUERY_CHARS: usize = 256;
const MAX_TEXT_BYTES: usize = 4096;
const MAX_ID_CHARS: usize = 256;
const ALLOWED_ENTRIES: [&str; 7] = [
    DB_FILE,
    "history.sqlite3-wal",
    "history.sqlite3-shm",
    "history.sqlite3-journal",
    SETTINGS_FILE,
    "settings.json.tmp",
    LOCK_FILE,
];

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// One exclusive owner of `history.sqlite3` and `settings.json` in a dedicated
/// `Paste3000-Native` directory. Dropping the store closes the pool and releases
/// the lock file; reopening restores the persisted history and language.
pub(super) struct Store {
    pool: SqlitePool,
    runtime: Runtime,
    settings: Settings,
    root: PathBuf,
    _lock: File,
}

impl Store {
    /// Opens the dedicated directory, taking the exclusive lock before any
    /// writable SQLite pool exists. Missing settings or database files are
    /// created together only when neither exists; a half-initialized or corrupt
    /// store is rejected.
    pub(super) fn open(root: &Path) -> Result<Self, String> {
        if Handle::try_current().is_ok() {
            return Err("store cannot be constructed inside an async runtime".into());
        }
        validate_root(root)?;
        let lock = acquire_lock(root)?;
        let db_path = root.join(DB_FILE);
        let settings_path = root.join(SETTINGS_FILE);
        let db_present = regular_file_state(&db_path)?;
        let settings_present = regular_file_state(&settings_path)?;
        for sibling in [
            "history.sqlite3-wal",
            "history.sqlite3-shm",
            "history.sqlite3-journal",
            "settings.json.tmp",
        ] {
            regular_file_state(&root.join(sibling))?;
        }
        if db_present != settings_present {
            return Err("initialized store is incomplete".into());
        }
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|_| "store runtime unavailable".to_string())?;
        if !db_present {
            return Self::create(root, runtime, lock, &db_path, &settings_path);
        }
        let settings = load_settings(&settings_path)?;
        let pool = match runtime.block_on(open_pool(&db_path, false)) {
            Ok(pool) => pool,
            Err(error) => return Err(error),
        };
        if let Err(error) = runtime.block_on(validate_database(&pool)) {
            let _ = runtime.block_on(pool.close());
            return Err(error);
        }
        Ok(Self {
            pool,
            runtime,
            settings,
            root: root.to_path_buf(),
            _lock: lock,
        })
    }

    fn create(
        root: &Path,
        runtime: Runtime,
        lock: File,
        db_path: &Path,
        settings_path: &Path,
    ) -> Result<Self, String> {
        let settings = Settings::default();
        let pool = match runtime.block_on(open_pool(db_path, true)) {
            Ok(pool) => pool,
            Err(error) => {
                cleanup_new(root);
                return Err(error);
            }
        };
        let initialized = runtime.block_on(async {
            sqlx::migrate!("../../src-tauri/migrations")
                .run(&pool)
                .await
                .map_err(|_| "store database migration failed".to_string())?;
            integrity_ok(&pool).await
        });
        if let Err(error) = initialized {
            let _ = runtime.block_on(pool.close());
            cleanup_new(root);
            return Err(error);
        }
        if let Err(error) = persist_settings(settings_path, &settings) {
            let _ = runtime.block_on(pool.close());
            cleanup_new(root);
            return Err(error);
        }
        Ok(Self {
            pool,
            runtime,
            settings,
            root: root.to_path_buf(),
            _lock: lock,
        })
    }

    /// Stores one plain-text event. Blank, control-character, secret or oversize
    /// input is rejected without echoing the text. Duplicate content is bumped
    /// by the shared core upsert instead of creating another row.
    pub(super) fn capture(&self, text: &str) -> Result<(), String> {
        if text.is_empty() || text.trim().is_empty() {
            return Err("blank text rejected".into());
        }
        if text.len() > MAX_TEXT_BYTES {
            return Err("text exceeds limit".into());
        }
        if text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\n' | '\r'))
        {
            return Err("text contains control characters".into());
        }
        if contains_secret(text) {
            return Err("sensitive text rejected".into());
        }
        let now = Utc::now();
        let summary: String = text.trim().chars().take(256).collect();
        let hash = content_hash(ClipboardKind::Text, text);
        let sub_kind = detect_text_sub_kind(text);
        let id = new_id();
        let item = CaptureItem {
            id: &id,
            kind: ClipboardKind::Text,
            sub_kind,
            group_id: None,
            source_app_id: None,
            content: text,
            content_hash: &hash,
            search_text: Some(text),
            summary: Some(&summary),
            file_types: None,
            size: Some(text.len() as i64),
            width: None,
            height: None,
            use_count: 1,
            is_favorite: false,
            is_pinned: false,
            is_sensitive: false,
            platform: Platform::Windows,
            note: None,
            created_at: now,
            updated_at: now,
        };
        self.runtime.block_on(async {
            upsert_item(&self.pool, &item)
                .await
                .map(|_| ())
                .map_err(|_| "capture failed".to_string())
        })
    }

    /// Returns one fixed-size page of `(id, redacted summary)` pairs and the
    /// total matching count. Summaries always apply the shared text redaction
    /// policy; non-text sensitive rows never expose a summary.
    pub(super) fn page(
        &self,
        query: &str,
        offset: i64,
    ) -> Result<(Vec<(String, String)>, i64), String> {
        let keyword = query.trim();
        if keyword.chars().count() > MAX_QUERY_CHARS || !(0..=MAX_OFFSET).contains(&offset) {
            return Err("query bounds exceeded".into());
        }
        let request = ClipboardItemQuery {
            keyword: (!keyword.is_empty()).then(|| keyword.to_owned()),
            limit: PAGE_SIZE,
            offset,
            ..Default::default()
        };
        let prepared = PreparedHistoryQuery::new(&request);
        self.runtime.block_on(async {
            let rows = history_read::fetch_history_list_page::<DateTime<Utc>>(&self.pool, &prepared)
                .await
                .map_err(|_| "history query failed".to_string())?;
            let total = history_read::count_history_list(&self.pool, &prepared)
                .await
                .map_err(|_| "history query failed".to_string())?;
            let page = rows
                .into_iter()
                .map(|raw| {
                    let mut summary = raw.summary;
                    redact_list_summary(&mut summary, raw.kind, raw.is_sensitive, true);
                    if raw.is_sensitive && raw.kind != ClipboardKind::Text {
                        summary = None;
                    }
                    (
                        raw.id,
                        summary.unwrap_or_else(|| "[summary unavailable]".into()),
                    )
                })
                .collect();
            Ok((page, total))
        })
    }

    /// Resolves a selected row to plain text that is safe to write back.
    /// Missing, stale, non-text, sensitive or unsafe rows are rejected.
    pub(super) fn resolve(&self, id: &str) -> Result<String, String> {
        if id.is_empty()
            || id.chars().count() > MAX_ID_CHARS
            || id.chars().any(char::is_control)
        {
            return Err("selection unavailable".into());
        }
        let row: Option<(String, String, i64)> = self
            .runtime
            .block_on(
                sqlx::query_as("SELECT kind, content, is_sensitive FROM clipboard_items WHERE id = ?")
                    .bind(id)
                    .fetch_optional(&self.pool),
            )
            .map_err(|_| "selection unavailable".to_string())?;
        let Some((kind, content, sensitive)) = row else {
            return Err("selection unavailable".into());
        };
        if kind != "text" || sensitive != 0 {
            return Err("selection is not plain text".into());
        }
        if content.is_empty()
            || content.len() > MAX_TEXT_BYTES
            || content.trim().is_empty()
            || content
                .chars()
                .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\n' | '\r'))
            || contains_secret(&content)
        {
            return Err("selection is not safe plain text".into());
        }
        Ok(content)
    }

    /// Persisted language preference, Chinese by default.
    pub(super) fn chinese(&self) -> bool {
        matches!(self.settings.appearance.language, Language::ZhCN)
    }

    /// Persists only the language preference. A failed write leaves memory and
    /// the previous `settings.json` bytes unchanged.
    pub(super) fn set_chinese(&mut self, enabled: bool) -> Result<(), String> {
        let mut next = self.settings.clone();
        next.appearance.language = if enabled { Language::ZhCN } else { Language::EnUS };
        persist_settings(&self.root.join(SETTINGS_FILE), &next)?;
        self.settings = next;
        Ok(())
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if Handle::try_current().is_err() {
            let _ = self.runtime.block_on(self.pool.close());
        }
    }
}

fn new_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    format!("{nanos:032x}{:08x}{:04x}", std::process::id(), seq & 0xffff)
}

fn is_reparse(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    false
}

fn validate_root(root: &Path) -> Result<(), String> {
    if !root.is_absolute() {
        return Err("store path must be absolute".into());
    }
    if root.file_name().and_then(|name| name.to_str()) != Some(DIR_NAME) {
        return Err("store path must end with Paste3000-Native".into());
    }
    let mut current = Some(root);
    let mut missing = false;
    while let Some(path) = current {
        if path.as_os_str().is_empty() {
            break;
        }
        match fs::symlink_metadata(path) {
            Ok(meta) => {
                if is_reparse(&meta) {
                    return Err("store path contains a reparse link".into());
                }
                if missing {
                    if !meta.is_dir() {
                        return Err("store path is not a directory".into());
                    }
                } else if path == root && !meta.is_dir() {
                    return Err("store path is not a directory".into());
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => missing = true,
            Err(_) => return Err("store path is unavailable".into()),
        }
        current = path.parent();
    }
    if !missing {
        for entry in fs::read_dir(root).map_err(|_| "store directory is unreadable".to_string())? {
            let entry = entry.map_err(|_| "store directory is unreadable".to_string())?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "store directory contains unrelated data".to_string())?;
            if !ALLOWED_ENTRIES.contains(&name.as_str()) {
                return Err("store directory contains unrelated data".into());
            }
        }
    }
    Ok(())
}

fn regular_file_state(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.file_type().is_file() || is_reparse(&meta) {
                return Err("store contains a link or non-file entry".into());
            }
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("store entry is unavailable".into()),
    }
}

fn acquire_lock(root: &Path) -> Result<File, String> {
    if fs::symlink_metadata(root).is_err() {
        fs::create_dir(root).map_err(|_| "store directory could not be created".to_string())?;
        let meta = fs::symlink_metadata(root)
            .map_err(|_| "store directory could not be created".to_string())?;
        if !meta.is_dir() || is_reparse(&meta) {
            return Err("store path contains a reparse link".into());
        }
    }
    let path = root.join(LOCK_FILE);
    if let Ok(meta) = fs::symlink_metadata(&path) {
        if !meta.file_type().is_file() || is_reparse(&meta) {
            return Err("store lock is not a regular file".into());
        }
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|_| "store lock unavailable".to_string())?;
    if !file
        .metadata()
        .map(|meta| meta.is_file())
        .unwrap_or(false)
    {
        return Err("store lock is not a regular file".into());
    }
    file.try_lock()
        .map_err(|_| "store is already locked".to_string())?;
    Ok(file)
}

fn load_settings(path: &Path) -> Result<Settings, String> {
    let settings = settings_file::read(path)
        .map_err(|_| "store settings are unreadable".to_string())?
        .ok_or_else(|| "initialized store is incomplete".to_string())?;
    validate_settings(&settings).map_err(|_| "store settings are invalid".to_string())?;
    CompiledRules::compile(&settings.clipboard.category_rules)
        .map_err(|_| "store settings are invalid".to_string())?;
    Ok(settings)
}

fn check_settings_target(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.file_type().is_file() || is_reparse(&meta) {
                return Err("store settings target is not a regular file".into());
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("store settings target is unavailable".into()),
    }
}

fn persist_settings(path: &Path, settings: &Settings) -> Result<(), String> {
    validate_settings(settings).map_err(|_| "store settings are invalid".to_string())?;
    let tmp = path.with_extension("json.tmp");
    check_settings_target(path)?;
    check_settings_target(&tmp)?;
    settings_file::write_atomic(path, settings)
        .map_err(|_| "store settings could not be saved".to_string())?;
    check_settings_target(path)?;
    let saved = settings_file::read(path)
        .map_err(|_| "store settings could not be verified".to_string())?;
    if saved.as_ref() != Some(settings) {
        return Err("store settings could not be verified".into());
    }
    Ok(())
}

fn cleanup_new(root: &Path) {
    for name in [
        DB_FILE,
        "history.sqlite3-wal",
        "history.sqlite3-shm",
        "history.sqlite3-journal",
        SETTINGS_FILE,
        "settings.json.tmp",
    ] {
        let _ = fs::remove_file(root.join(name));
    }
}

async fn open_pool(path: &Path, create: bool) -> Result<SqlitePool, String> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(create)
        .foreign_keys(true);
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .map_err(|_| "store database unavailable".to_string())
}

async fn integrity_ok(pool: &SqlitePool) -> Result<(), String> {
    let rows: Vec<String> = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_all(pool)
        .await
        .map_err(|_| "store database is invalid".to_string())?;
    if rows.len() == 1 && rows[0].eq_ignore_ascii_case("ok") {
        Ok(())
    } else {
        Err("store database is invalid".into())
    }
}

async fn validate_database(pool: &SqlitePool) -> Result<(), String> {
    let migrated: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'",
    )
    .fetch_one(pool)
    .await
    .map_err(|_| "store database is invalid".to_string())?;
    if migrated == 0 {
        return Err("store database is not initialized".into());
    }
    sqlx::migrate!("../../src-tauri/migrations")
        .run(pool)
        .await
        .map_err(|_| "store database is invalid".to_string())?;
    integrity_ok(pool).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join(DIR_NAME);
        (temp, root)
    }

    fn insert_row(
        store: &Store,
        id: &str,
        kind: ClipboardKind,
        content: &str,
        summary: Option<&str>,
        sensitive: bool,
    ) {
        let hash = content_hash(kind, content);
        let now = Utc::now();
        let item = CaptureItem {
            id,
            kind,
            sub_kind: None,
            group_id: None,
            source_app_id: None,
            content,
            content_hash: &hash,
            search_text: Some(content),
            summary,
            file_types: None,
            size: Some(content.len() as i64),
            width: None,
            height: None,
            use_count: 1,
            is_favorite: false,
            is_pinned: false,
            is_sensitive: sensitive,
            platform: Platform::Windows,
            note: None,
            created_at: now,
            updated_at: now,
        };
        store
            .runtime
            .block_on(upsert_item(&store.pool, &item))
            .unwrap();
    }

    #[test]
    fn reopen_keeps_dedup_history_and_plain_resolution() {
        let (_temp, root) = root();
        let store = Store::open(&root).unwrap();
        assert!(store.chinese());
        store.capture("Paste3000 alpha signal").unwrap();
        store.capture("Paste3000 beta signal").unwrap();
        store.capture("Paste3000 alpha signal").unwrap();
        let (rows, total) = store.page("", 0).unwrap();
        assert_eq!(total, 2);
        assert_eq!(rows.len(), 2);
        let alpha = rows
            .iter()
            .find(|(_, summary)| summary.contains("alpha"))
            .unwrap()
            .0
            .clone();
        assert_eq!(store.resolve(&alpha).unwrap(), "Paste3000 alpha signal");
        drop(store);
        let store = Store::open(&root).unwrap();
        assert_eq!(store.page("", 0).unwrap().1, 2);
        store.capture("Paste3000 alpha signal").unwrap();
        assert_eq!(store.page("", 0).unwrap().1, 2);
        let uses: i64 = store
            .runtime
            .block_on(
                sqlx::query_scalar("SELECT use_count FROM clipboard_items WHERE id = ?")
                    .bind(&alpha)
                    .fetch_one(&store.pool),
            )
            .unwrap();
        assert_eq!(uses, 3);
        assert_eq!(store.resolve(&alpha).unwrap(), "Paste3000 alpha signal");
    }

    #[test]
    fn corrupt_or_incomplete_store_is_rejected_without_replacement() {
        let (_temp, root) = root();
        {
            let store = Store::open(&root).unwrap();
            store.capture("Paste3000 persisted row").unwrap();
        }
        let settings_path = root.join(SETTINGS_FILE);
        let db_path = root.join(DB_FILE);
        let original_settings = fs::read(&settings_path).unwrap();
        let original_db = fs::read(&db_path).unwrap();

        for bad in [
            &b"{invalid"[..],
            br#"{"appearance":{"language":"fr-FR"}}"#,
            br#"{"clipboard":{"capture":{"ocrPort":80}}}"#,
        ] {
            fs::write(&settings_path, bad).unwrap();
            assert!(Store::open(&root).is_err());
        }
        fs::write(&settings_path, &original_settings).unwrap();

        fs::write(&db_path, b"not a sqlite database").unwrap();
        assert!(Store::open(&root).is_err());
        fs::write(&db_path, b"").unwrap();
        assert!(Store::open(&root).is_err());

        fs::remove_file(&db_path).unwrap();
        assert!(Store::open(&root).is_err());
        assert!(!db_path.exists(), "failed open must not recreate a missing db");

        fs::write(&db_path, &original_db).unwrap();
        fs::remove_file(&settings_path).unwrap();
        assert!(Store::open(&root).is_err());
        assert!(!settings_path.exists());

        fs::write(&settings_path, &original_settings).unwrap();
        let store = Store::open(&root).unwrap();
        assert_eq!(store.page("", 0).unwrap().1, 1);
    }

    #[test]
    fn second_open_conflicts_on_lock_and_close_releases_it() {
        let (_temp, root) = root();
        let store = Store::open(&root).unwrap();
        let error = Store::open(&root).err().unwrap();
        assert!(error.contains("locked"));
        assert!(!error.contains(root.to_str().unwrap()));
        assert_eq!(store.page("", 0).unwrap().1, 0);
        drop(store);
        let reopened = Store::open(&root).unwrap();
        assert_eq!(reopened.page("", 0).unwrap().1, 0);
    }

    #[test]
    fn path_boundary_rejects_relative_wrong_name_foreign_data_and_links() {
        assert!(Store::open(Path::new("relative/Paste3000-Native")).is_err());
        let temp = tempfile::tempdir().unwrap();
        assert!(Store::open(&temp.path().join("Other")).is_err());

        let root = temp.path().join(DIR_NAME);
        fs::create_dir(&root).unwrap();
        fs::write(root.join("foreign.txt"), b"x").unwrap();
        let error = Store::open(&root).err().unwrap();
        assert!(error.contains("unrelated"));
        assert!(!error.contains(temp.path().to_str().unwrap()));
        fs::remove_file(root.join("foreign.txt")).unwrap();

        let bad_parent = temp.path().join("bad");
        fs::create_dir(&bad_parent).unwrap();
        let file_root = bad_parent.join(DIR_NAME);
        fs::write(&file_root, b"x").unwrap();
        assert!(Store::open(&file_root).is_err());

        let outside = temp.path().join("outside.txt");
        fs::write(&outside, b"{}").unwrap();
        let link_root = temp.path().join("link-parent");
        fs::create_dir(&link_root).unwrap();
        let link_root = link_root.join(DIR_NAME);
        fs::create_dir(&link_root).unwrap();
        #[cfg(windows)]
        let linked =
            std::os::windows::fs::symlink_file(&outside, link_root.join(SETTINGS_FILE)).is_ok();
        #[cfg(not(windows))]
        let linked =
            std::os::unix::fs::symlink(&outside, link_root.join(SETTINGS_FILE)).is_ok();
        if linked {
            let error = Store::open(&link_root).err().unwrap();
            assert!(error.contains("link"), "{error}");
        }
    }

    #[test]
    fn privacy_rejects_bad_input_and_masks_stored_sensitive_rows() {
        let (_temp, root) = root();
        let store = Store::open(&root).unwrap();
        let secret = ["client", "_secret = abcdefghijklmnopqrstuvwxyz123456"].concat();
        let token = ["ghp", "_abcdefghijklmnopqrstuvwxyzABCDE1234567890"].concat();
        for rejected in [
            String::new(),
            "   \t\r\n ".to_string(),
            "a".repeat(MAX_TEXT_BYTES + 1),
            secret.clone(),
            token.clone(),
            "bad\u{0}text".to_string(),
        ] {
            let error = store.capture(&rejected).err().unwrap();
            if !rejected.is_empty() {
                assert!(!error.contains(rejected.as_str()));
            }
            assert!(!error.contains("abcdefghijklmnopqrstuvwxyz"));
            assert!(!error.contains("ghp_"));
        }
        assert_eq!(store.page("", 0).unwrap().1, 0);

        store.capture("Paste3000 normal visible text").unwrap();
        insert_row(
            &store,
            "sensitive-row",
            ClipboardKind::Text,
            "secret!!",
            Some("secret!!"),
            true,
        );
        insert_row(
            &store,
            "image-row",
            ClipboardKind::Image,
            "image-payload",
            Some("raw image summary"),
            true,
        );
        let (rows, total) = store.page("", 0).unwrap();
        assert_eq!(total, 3);
        let masked = rows.iter().find(|(id, _)| id == "sensitive-row").unwrap();
        assert_eq!(masked.1, "********");
        let hidden = rows.iter().find(|(id, _)| id == "image-row").unwrap();
        assert_eq!(hidden.1, "[summary unavailable]");
        assert!(store.resolve("sensitive-row").is_err());
        assert!(store.resolve("image-row").is_err());

        drop(store);
        let mut raw: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join(SETTINGS_FILE)).unwrap()).unwrap();
        raw["clipboard"]["sensitive"]["redactSecrets"] = serde_json::Value::Bool(false);
        raw["clipboard"]["sensitive"]["collectSecrets"] = serde_json::Value::Bool(true);
        fs::write(
            root.join(SETTINGS_FILE),
            serde_json::to_vec_pretty(&raw).unwrap(),
        )
        .unwrap();
        let store = Store::open(&root).unwrap();
        assert!(store.capture(&secret).is_err());
        let (rows, _) = store.page("", 0).unwrap();
        assert_eq!(
            rows.iter().find(|(id, _)| id == "sensitive-row").unwrap().1,
            "********"
        );
    }

    #[test]
    fn page_bounds_fts_and_pagination_work() {
        let (_temp, root) = root();
        let store = Store::open(&root).unwrap();
        for i in 0..25 {
            store
                .capture(&format!("Paste3000 batch item {i:02} signal"))
                .unwrap();
        }
        store.capture("剪贴板中文检索样本").unwrap();
        store.capture("alpha beta gamma").unwrap();

        let (rows, total) = store.page("", 0).unwrap();
        assert_eq!(rows.len(), 20);
        assert_eq!(total, 27);
        let (rows, total) = store.page("", 20).unwrap();
        assert_eq!(rows.len(), 7);
        assert_eq!(total, 27);
        let (rows, total) = store.page("", 40).unwrap();
        assert!(rows.is_empty());
        assert_eq!(total, 27);

        let (rows, total) = store.page("signal", 0).unwrap();
        assert_eq!(total, 25);
        assert_eq!(rows.len(), 20);
        let (_, total) = store.page("剪贴板", 0).unwrap();
        assert_eq!(total, 1);
        let (_, total) = store.page("中文", 0).unwrap();
        assert_eq!(total, 1);
        let (_, total) = store.page("mm", 0).unwrap();
        assert_eq!(total, 1);
        assert!(store.page("\"sig*", 0).is_ok());
        assert_eq!(store.page("nomatchxyz", 0).unwrap(), (vec![], 0));

        assert!(store.page(&"x".repeat(MAX_QUERY_CHARS + 1), 0).is_err());
        assert!(store.page("", -1).is_err());
        assert!(store.page("", MAX_OFFSET + 1).is_err());
    }

    #[test]
    fn stale_or_unsafe_selection_is_rejected() {
        let (_temp, root) = root();
        let store = Store::open(&root).unwrap();
        store.capture("Paste3000 stale candidate").unwrap();
        let (rows, _) = store.page("", 0).unwrap();
        let id = rows[0].0.clone();
        store
            .runtime
            .block_on(
                sqlx::query("DELETE FROM clipboard_items WHERE id = ?")
                    .bind(&id)
                    .execute(&store.pool),
            )
            .unwrap();
        let error = store.resolve(&id).err().unwrap();
        assert!(!error.contains(id.as_str()));
        assert!(store.resolve("missing-id").is_err());
        assert!(store.resolve("").is_err());
        assert!(store.resolve(&"i".repeat(MAX_ID_CHARS + 1)).is_err());
    }

    #[test]
    fn language_preference_persists_and_failed_write_keeps_state() {
        let (_temp, root) = root();
        let mut store = Store::open(&root).unwrap();
        assert!(store.chinese());
        store.set_chinese(false).unwrap();
        assert!(!store.chinese());
        let raw = fs::read_to_string(root.join(SETTINGS_FILE)).unwrap();
        let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(json["appearance"]["language"], "en-US");
        drop(store);

        let mut store = Store::open(&root).unwrap();
        assert!(!store.chinese());
        let tmp = root.join(SETTINGS_FILE).with_extension("json.tmp");
        fs::create_dir(&tmp).unwrap();
        assert!(store.set_chinese(true).is_err());
        assert!(!store.chinese());
        fs::remove_dir(&tmp).unwrap();
        store.set_chinese(true).unwrap();
        assert!(store.chinese());
        drop(store);
        assert!(Store::open(&root).unwrap().chinese());
    }

    #[tokio::test]
    async fn open_is_rejected_inside_an_async_runtime() {
        let (_temp, root) = root();
        let error = Store::open(&root).err().unwrap();
        assert!(error.contains("async runtime"));
        assert!(!root.exists());
    }
}
