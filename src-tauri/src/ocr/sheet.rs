//! Local ruled tables. The clipboard is only changed after the source is checked again.

#[cfg(test)]
use super::Word;
use super::{
    file_image, safe_text, verified_bytes, AppError, AppHandle, ClipboardKind, DatabaseState,
    ImageStore, Manager, OcrProvider, Recognition, Reservation, Result, SettingsStore, MAX_PIXELS,
};
use crate::clipboard::WritebackGuard;
use clipboard_rs::{Clipboard, ClipboardContent, ClipboardContext};
use paste3000_core::ocr_table::{ruled_table, Table};

fn invalid() -> AppError {
    AppError::Clipboard("Table source changed or unavailable".into())
}

/// Interpret grid lines only at the resolution actually used by OCR. Never modify the source.
fn extract(doc: &Recognition, bytes: &[u8], format: image::ImageFormat) -> Result<Option<Table>> {
    if !safe_text(&doc.text)
        || doc.width == 0
        || doc.height == 0
        || doc.width > 4096
        || doc.height > 4096
        || u64::from(doc.width) * u64::from(doc.height) > MAX_PIXELS
    {
        return Err(invalid());
    }
    let dimensions = image::ImageReader::with_format(std::io::Cursor::new(bytes), format)
        .into_dimensions()
        .map_err(|_| invalid())?;
    if dimensions != (doc.width, doc.height) {
        return Err(invalid());
    }
    let gray = image::load_from_memory_with_format(bytes, format)
        .map_err(|_| invalid())?
        .into_luma8();
    Ok(ruled_table(doc, gray.as_raw()))
}

fn recognize_png(bytes: &[u8]) -> Result<(Recognition, Option<Table>)> {
    let document = super::engine(bytes)?;
    let table = extract(&document, bytes, image::ImageFormat::Png)?;
    Ok((document, table))
}

/// The card supplies only an identity. The backend obtains original pixels and checks eligibility again.
pub(crate) async fn prepare(app: &AppHandle, id: &str, expected: &str) -> Result<Option<Table>> {
    let _reservation = Reservation::new()?;
    if let Some(item) = file_image::candidate(app, id).await? {
        if item.content_hash != expected {
            return Err(invalid());
        }
        let (table, _) =
            file_image::with_recognition(app.clone(), item, |document, bytes, format| {
                extract(&document, bytes, format)
            })
            .await?;
        return Ok(table);
    }
    let _worker = super::SERIAL.acquire().await.map_err(|_| invalid())?;
    let allowed = || {
        app.state::<SettingsStore>().with_current(|settings| {
            Ok(settings
                .clipboard
                .capture
                .ocr_plugins
                .enabled(OcrProvider::Native))
        })
    };
    if !allowed()? {
        return Err(invalid());
    }
    super::validate_layout_source(app, id, expected).await?;
    let pool = app.state::<DatabaseState>().pool().await;
    let item = super::find_item_by_id(&pool, id)
        .await?
        .filter(|i| {
            i.kind == ClipboardKind::Image
                && i.content_hash == expected
                && !i.is_sensitive
                && super::source_allowed(app, i.source_app_id.as_deref())
        })
        .ok_or_else(invalid)?;
    let hash = item
        .content
        .strip_suffix(".png")
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
        .ok_or_else(invalid)?
        .to_owned();
    let path = app.state::<ImageStore>().origin_path(&item.content);
    let table = tauri::async_runtime::spawn_blocking(move || {
        let bytes = verified_bytes(&path, &hash)?;
        let (_, table) = recognize_png(&bytes)?;
        verified_bytes(&path, &hash)?;
        Ok::<_, AppError>(table)
    })
    .await
    .map_err(|_| invalid())??;
    super::validate_layout_source(app, id, expected).await?;
    if !allowed()? {
        return Err(invalid());
    }
    Ok(table)
}

/// Spreadsheets can use HTML spans. Plain text consumers retain empty cells as tab positions.
pub(crate) fn copy(table: &Table, guard: &WritebackGuard) -> Result<()> {
    let text = table.tsv();
    let html = table.html();
    if !safe_text(&text) || html.len() > 512 * 1024 {
        return Err(invalid());
    }
    let ctx =
        ClipboardContext::new().map_err(|_| AppError::Clipboard("Clipboard unavailable".into()))?;
    let hashes =
        [&text, &html].map(|value| crate::db::items::content_hash(ClipboardKind::Text, value));
    guard
        .with_writeback(hashes, || {
            ctx.set(vec![
                ClipboardContent::Text(text),
                ClipboardContent::Html(html),
            ])
        })
        .map_err(|_| AppError::Clipboard("Could not copy the table".into()))
}

#[cfg(any(windows, test))]
fn valid_root(temp: &std::path::Path, root: &std::path::Path) -> bool {
    root.is_absolute()
        && root.parent() == Some(temp)
        && root
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix("paste3000-sheet-"))
            .is_some_and(|s| {
                s.len() == 32
                    && s.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
}

/// Exercise the installed executable without starting the personal profile or a clipboard listener.
#[cfg(windows)]
pub(crate) fn guest() -> anyhow::Result<()> {
    use anyhow::ensure;
    use std::{
        env, fs,
        io::Write,
        path::PathBuf,
        time::{Duration, Instant},
    };
    for (key, value) in [
        ("GITHUB_ACTIONS", "true"),
        ("RUNNER_ENVIRONMENT", "github-hosted"),
        ("RUNNER_OS", "Windows"),
    ] {
        ensure!(env::var(key).as_deref() == Ok(value));
    }
    let temp = PathBuf::from(env::var("RUNNER_TEMP")?).canonicalize()?;
    let root = PathBuf::from(env::var("PASTE3000_SHEET_ROOT")?).canonicalize()?;
    ensure!(valid_root(&temp, &root));
    let input = root.join("input.png");
    ensure!(input.canonicalize()? == input && !root.join("result.json").exists());
    let meta = fs::symlink_metadata(&input)?;
    ensure!(meta.is_file() && meta.len() <= super::MAX_BYTES as u64);
    let raw = fs::read(&input)?;
    let (doc, table) = recognize_png(&raw)?;
    ensure!(fs::read(&input)? == raw);
    let (rows, columns, tsv, html) = if let Some(grid) = &table {
        copy(grid, &WritebackGuard::new())?;
        (grid.rows, grid.columns, grid.tsv(), grid.html())
    } else {
        (0, 0, String::new(), String::new())
    };
    let result = serde_json::json!({"structured":table.is_some(), "rows":rows, "columns":columns,
        "words":doc.words.iter().map(|w| &w.text).collect::<Vec<_>>(), "tsv":tsv, "html":html});
    let tmp = root.join("result.tmp");
    fs::File::create_new(&tmp)?.write_all(&serde_json::to_vec(&result)?)?;
    fs::rename(tmp, root.join("result.json"))?;
    let start = Instant::now();
    while !root.join("done").exists() && start.elapsed() < Duration::from_secs(90) {
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_accepts_only_a_direct_generated_child() {
        let dir = std::env::temp_dir();
        let name = "paste3000-sheet-0123456789abcdef0123456789abcdef";
        assert!(valid_root(&dir, &dir.join(name)));
        for candidate in [
            dir.join("x").join(name),
            dir.join("paste3000-sheet-ab"),
            dir.join(name.replace('9', "z")),
            dir.join("sheet"),
            dir.clone(),
        ] {
            assert!(!valid_root(&dir, &candidate));
        }
    }

    #[test]
    fn refuses_to_guess_structure_for_an_unruled_image() {
        let image = image::DynamicImage::ImageLuma8(image::GrayImage::from_pixel(
            80,
            60,
            image::Luma([255]),
        ));
        let mut buf = std::io::Cursor::new(Vec::new());
        image.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        let doc = Recognition {
            text: "ITEM".into(),
            width: 80,
            height: 60,
            words: vec![Word {
                text: "ITEM".into(),
                x: 10.,
                y: 10.,
                width: 42.,
                height: 16.,
                tokens: vec![],
            }],
        };
        let original = buf.into_inner();
        let digest = blake3::hash(&original);
        assert!(extract(&doc, &original, image::ImageFormat::Png)
            .unwrap()
            .is_none());
        assert_eq!(blake3::hash(&original), digest);
        let resized = Recognition { width: 81, ..doc };
        assert!(extract(&resized, &original, image::ImageFormat::Png).is_err());
    }
}
