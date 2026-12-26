#![cfg(feature = "sqlite-types")]

mod native_fixture {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/support/native_fixture.rs"
    ));
}

use chrono::{DateTime, Utc};
use paste3000_core::history_query::{ClipboardItemQuery, PreparedHistoryQuery};
use paste3000_core::{history_read, ClipboardKind};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::time::Instant;

const MIGRATIONS: [&str; 3] = [
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../src-tauri/migrations/0001_init.sql"
    )),
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../src-tauri/migrations/0002_html_repair.sql"
    )),
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../src-tauri/migrations/0003_history_hot_path.sql"
    )),
];

async fn migrate(pool: &SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    for sql in MIGRATIONS {
        sqlx::raw_sql(sql).execute(&mut *conn).await.unwrap();
    }
}

async fn memory_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    migrate(&pool).await;
    pool
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(|a, b| a.total_cmp(b));
    values[values.len() / 2]
}

fn expected_kind(i: usize) -> ClipboardKind {
    match i % 5 {
        0 => ClipboardKind::Image,
        1 => ClipboardKind::Files,
        _ => ClipboardKind::Text,
    }
}

fn expected_sub_kind(i: usize) -> Option<&'static str> {
    match (expected_kind(i), i % 3) {
        (ClipboardKind::Text, 0) => Some("html"),
        (ClipboardKind::Text, 1) => Some("rtf"),
        _ => None,
    }
}

fn expected_group(i: usize) -> Option<&'static str> {
    match i % 3 {
        0 => Some("visible"),
        1 => Some("hidden"),
        _ => None,
    }
}

fn expected_search(i: usize) -> String {
    format!(
        "Fixture {i:05}{}{}",
        if i % 7 == 0 { " needle" } else { "" },
        if i % 11 == 0 { " xy" } else { "" }
    )
}

fn expected_sensitive(i: usize) -> bool {
    expected_kind(i) == ClipboardKind::Text && i % 19 == 0
}

fn expected_created(i: usize) -> i64 {
    1_700_000_000 + i as i64
}

#[derive(Debug, sqlx::FromRow)]
struct StoredRow {
    id: String,
    kind: ClipboardKind,
    sub_kind: Option<String>,
    group_id: Option<String>,
    content: String,
    content_hash: String,
    search_text: Option<String>,
    summary: Option<String>,
    use_count: i64,
    is_favorite: bool,
    is_pinned: bool,
    is_sensitive: bool,
    platform: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[tokio::test]
async fn seed_preserves_every_row_column_and_fts_index() {
    const COUNT: usize = native_fixture::COUNTS[2];
    assert_eq!(native_fixture::PAGE_SIZE, ClipboardItemQuery::default().limit);
    let pool = memory_pool().await;
    native_fixture::seed(&pool, COUNT).await.unwrap();

    let groups: Vec<(String, bool, i64)> = sqlx::query_as(
        "SELECT id, is_hidden, sort_order FROM clipboard_groups ORDER BY sort_order",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        groups,
        vec![("visible".into(), false, 0), ("hidden".into(), true, 1)]
    );

    let stored: Vec<StoredRow> = sqlx::query_as(
        "SELECT id,kind,sub_kind,group_id,content,content_hash,search_text,summary,\
         use_count,is_favorite,is_pinned,is_sensitive,platform,created_at,updated_at \
         FROM clipboard_items ORDER BY rowid",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(stored.len(), COUNT);
    for (i, row) in stored.iter().enumerate() {
        let search = expected_search(i);
        assert_eq!(row.id, native_fixture::id(i), "id row {i}");
        assert_eq!(row.kind, expected_kind(i), "kind row {i}");
        assert_eq!(row.sub_kind.as_deref(), expected_sub_kind(i), "sub_kind row {i}");
        assert_eq!(row.group_id.as_deref(), expected_group(i), "group row {i}");
        assert_eq!(row.content, format!("RAW-FIXTURE-{i:05}"), "content row {i}");
        assert_eq!(row.content_hash, format!("hash-{i}"), "hash row {i}");
        assert_eq!(row.search_text.as_deref(), Some(search.as_str()), "search row {i}");
        let summary = if expected_sensitive(i) { "secret!!".to_owned() } else { search };
        assert_eq!(row.summary.as_deref(), Some(summary.as_str()), "summary row {i}");
        assert_eq!(row.use_count, (i % 11 + 1) as i64, "use_count row {i}");
        assert_eq!(row.is_favorite, i % 7 == 0, "favorite row {i}");
        assert_eq!(row.is_pinned, i % 17 == 0, "pinned row {i}");
        assert_eq!(row.is_sensitive, expected_sensitive(i), "sensitive row {i}");
        assert_eq!(row.platform, "windows", "platform row {i}");
        let created = DateTime::<Utc>::from_timestamp(expected_created(i), 0).unwrap();
        let updated = DateTime::<Utc>::from_timestamp(expected_created(i) + (i % 3) as i64, 0).unwrap();
        assert_eq!(row.created_at, created, "created row {i}");
        assert_eq!(row.updated_at, updated, "updated row {i}");
    }

    // The AFTER INSERT trigger must have populated the FTS index for every row.
    sqlx::raw_sql(
        "INSERT INTO clipboard_items_fts(clipboard_items_fts, rank) VALUES('integrity-check', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let fts_total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clipboard_items_fts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(fts_total, COUNT as i64);
    let needle_total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM clipboard_items_fts WHERE clipboard_items_fts MATCH 'needle'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let (_, expected_needle) = native_fixture::expected(
        COUNT,
        &ClipboardItemQuery { keyword: Some("needle".into()), ..Default::default() },
    );
    assert_eq!(needle_total, expected_needle);

    // Every consumer query case, including ordering and pagination, still matches.
    for query in native_fixture::cases() {
        let prepared = PreparedHistoryQuery::new(&query);
        let rows = history_read::fetch_history_list_page::<DateTime<Utc>>(&pool, &prepared)
            .await
            .unwrap();
        let total = history_read::count_history_list(&pool, &prepared).await.unwrap();
        let (expected_ids, expected_total) = native_fixture::expected(COUNT, &query);
        let ids: Vec<String> = rows.into_iter().map(|r| r.id).collect();
        assert_eq!(ids, expected_ids);
        assert_eq!(total, expected_total);
    }
    pool.close().await;
}

#[tokio::test]
async fn synthetic_seed_10k_build_meets_budget() {
    const ROUNDS: usize = 5;
    let dir = tempfile::tempdir().unwrap();
    let mut seed_ms = Vec::new();
    let mut build_ms = Vec::new();
    for round in 0..ROUNDS {
        let path = dir.path().join(format!("synthetic-{round}.sqlite3"));
        let t = Instant::now();
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&path)
                    .create_if_missing(true)
                    .foreign_keys(true),
            )
            .await
            .unwrap();
        migrate(&pool).await;
        let t_seed = Instant::now();
        native_fixture::seed(&pool, 10_000).await.unwrap();
        seed_ms.push(t_seed.elapsed().as_secs_f64() * 1000.0);
        build_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        pool.close().await;
    }
    let seed_median = median(seed_ms);
    let build_median = median(build_ms);
    println!("10k file seed median={seed_median:.2}ms build(migrate+seed) median={build_median:.2}ms");
    assert!(
        seed_median < 400.0,
        "10k synthetic file seed median {seed_median:.2}ms exceeds 400ms"
    );
    assert!(
        build_median < 500.0,
        "10k synthetic file build median {build_median:.2}ms exceeds 500ms"
    );
}
