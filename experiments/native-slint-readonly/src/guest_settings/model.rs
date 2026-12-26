//! Pure settings-session model, owned storage boundary and capability policy for
//! the `--guest-settings` Slint experiment. No network, process spawning, clipboard,
//! hotkey, autostart, OCR engine or MCP authorization code exists in this module.

use paste3000_core::{
    category_rules::{CategoryRule, CompiledRules},
    detect::detect_text_sub_kind,
    history_view::redact_list_summary,
    ocr_layout::safe_text as ocr_safe_text,
    secrets::contains_secret,
    settings::{validate_settings, OcrPluginState, OcrProvider, Settings, Theme},
    settings_file,
    sync_journal::{Delta, Journal, JournalError, MAX_PEERS, MAX_PENDING},
    theme_css::validate_theme_css,
    ClipboardKind, ClipboardSubKind,
};
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

pub const DEVICE_ID: &str = "0ef5ebc0-a020-45d4-8910-f74fbce39dfd";
pub const PEER_A: &str = "00000000-0000-4000-8000-0000000000a1";
pub const PEER_B: &str = "00000000-0000-4000-8000-0000000000b2";
pub const DIR_PREFIX: &str = "paste3000-native-settings-";
pub const THEME_PRESET_A: &str = ":root { --atlas-base: #102a43; --atlas-surface: #1f3b57; --atlas-text: #f0f4f8; --atlas-muted: #bcccdc; --atlas-border: #486581; --atlas-primary: #f0b429; --atlas-card-radius: 12px; }";
pub const THEME_PRESET_B: &str = ":root { --atlas-base: #f5f7fa; --atlas-surface: #ffffff; --atlas-text: #1f2933; --atlas-muted: #52606d; --atlas-border: #cbd2d9; --atlas-primary: #0b7285; --atlas-card-radius: 6px; }";
pub const SYNTHETIC_APP_ID: &str = "com.synthetic.lab";
pub const RULE_GROUP_ID: &str = "synthetic-guest";
use paste3000_core::secrets::{ai_input_allowed, MAX_AI_TEXT};
const SAMPLE_TEXT: &str = "Paste3000 synthetic note";
const SHORTCUTS: [&str; 3] = ["Alt+C", "Ctrl+Shift+C", "Alt+Space"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreError {
    Boundary,
    Io,
    Validation,
    Rules,
    Missing,
    Mismatch,
    Sync,
    UnknownControl,
    PluginRemoved,
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = match self {
            Self::Boundary => "owned synthetic settings boundary check failed",
            Self::Io => "settings file IO operation failed",
            Self::Validation => "shared settings validation rejected update",
            Self::Rules => "shared category rule validation rejected update",
            Self::Missing => "settings file missing on reopen",
            Self::Mismatch => "reopened settings differ from committed session settings",
            Self::Sync => "shared sync journal invariant failed",
            Self::UnknownControl => "unknown settings control key rejected",
            Self::PluginRemoved => "removed OCR plugin cannot be enabled",
        };
        f.write_str(message)
    }
}
impl std::error::Error for StoreError {}

pub type Result<T> = std::result::Result<T, StoreError>;

pub fn validate_invocation(args: &[String]) -> Result<()> {
    if args.len() == 1 && args[0] == "--guest-settings" {
        Ok(())
    } else {
        Err(StoreError::UnknownControl)
    }
}

fn check_regular_nonsymlink(file: &Path, allow_missing: bool, expected_dir: &Path) -> Result<()> {
    let meta = match fs::symlink_metadata(file) {
        Ok(meta) => meta,
        Err(err) if allow_missing && err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(StoreError::Boundary),
    };
    if !meta.file_type().is_file() || meta.file_type().is_symlink() {
        return Err(StoreError::Boundary);
    }
    let canonical_dir = expected_dir
        .canonicalize()
        .map_err(|_| StoreError::Boundary)?;
    let canonical_parent = file.canonicalize().map_err(|_| StoreError::Boundary)?;
    if canonical_parent.parent() != Some(canonical_dir.as_path()) {
        return Err(StoreError::Boundary);
    }
    Ok(())
}

fn validate(settings: &Settings) -> Result<()> {
    validate_settings(settings).map_err(|_| StoreError::Validation)?;
    CompiledRules::compile(&settings.clipboard.category_rules).map_err(|_| StoreError::Rules)?;
    Ok(())
}

pub struct GuestStore {
    _owned: TempDir,
    config_dir: PathBuf,
    path: PathBuf,
}

impl GuestStore {
    /// Creates a fresh TempDir under `root` and its own `config/` subdirectory.
    /// Never accepts a settings file path and never opens a pre-existing directory.
    pub fn create_in(root: &Path) -> Result<Self> {
        if !root.is_absolute() {
            return Err(StoreError::Boundary);
        }
        let runner = root.canonicalize().map_err(|_| StoreError::Boundary)?;
        if !runner.is_dir() {
            return Err(StoreError::Boundary);
        }
        let owned = tempfile::Builder::new()
            .prefix(DIR_PREFIX)
            .tempdir_in(&runner)
            .map_err(|_| StoreError::Io)?;
        let owned_path = owned.path().to_path_buf();
        let name = owned_path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(StoreError::Boundary)?;
        let suffix = name.strip_prefix(DIR_PREFIX).ok_or(StoreError::Boundary)?;
        if suffix.is_empty()
            || suffix.len() > 32
            || !suffix.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return Err(StoreError::Boundary);
        }
        let owned_canon = owned_path
            .canonicalize()
            .map_err(|_| StoreError::Boundary)?;
        if owned_canon.parent() != Some(runner.as_path()) {
            return Err(StoreError::Boundary);
        }
        let config_dir = owned_path.join("config");
        fs::create_dir(&config_dir).map_err(|_| StoreError::Io)?;
        let meta = fs::symlink_metadata(&config_dir).map_err(|_| StoreError::Boundary)?;
        if !meta.is_dir()
            || meta.file_type().is_symlink()
            || config_dir
                .canonicalize()
                .map_err(|_| StoreError::Boundary)?
                .parent()
                != Some(owned_canon.as_path())
        {
            return Err(StoreError::Boundary);
        }
        let path = config_dir.join("settings.json");
        let store = Self {
            _owned: owned,
            config_dir,
            path,
        };
        store.verify_target()?;
        if store.path.exists() {
            return Err(StoreError::Boundary);
        }
        Ok(store)
    }

    pub fn open_runner_temp() -> Result<Self> {
        Self::open_runner_temp_from(std::env::var_os("RUNNER_TEMP").as_deref())
    }

    /// Resolves ONLY the caller-supplied RUNNER_TEMP value. Missing or relative
    /// values fail closed; there is no fallback to OS temp or profile directories.
    pub fn open_runner_temp_from(value: Option<&OsStr>) -> Result<Self> {
        let root = value.map(PathBuf::from).ok_or(StoreError::Boundary)?;
        if !root.is_absolute() {
            return Err(StoreError::Boundary);
        }
        Self::create_in(&root)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn verify_target(&self) -> Result<()> {
        if self.path.parent() != Some(self.config_dir.as_path())
            || self.path.file_name().and_then(|s| s.to_str()) != Some("settings.json")
        {
            return Err(StoreError::Boundary);
        }
        let owned_canon = self
            ._owned
            .path()
            .canonicalize()
            .map_err(|_| StoreError::Boundary)?;
        if self
            .config_dir
            .canonicalize()
            .map_err(|_| StoreError::Boundary)?
            .parent()
            != Some(owned_canon.as_path())
        {
            return Err(StoreError::Boundary);
        }
        check_regular_nonsymlink(&self.path, true, &self.config_dir)?;
        // settings_file::write_atomic writes `settings.json.tmp` with File::create;
        // refuse a pre-planted directory/symlink before it can be followed.
        let tmp = self.path.with_extension("json.tmp");
        check_regular_nonsymlink(&tmp, true, &self.config_dir)?;
        Ok(())
    }

    pub fn write(&self, settings: &Settings) -> Result<()> {
        validate(settings)?;
        self.verify_target()?;
        settings_file::write_atomic(&self.path, settings).map_err(|_| StoreError::Io)?;
        self.verify_target()?;
        check_regular_nonsymlink(&self.path, false, &self.config_dir)
    }

    pub fn load_from_disk(&self) -> Result<Option<Settings>> {
        self.verify_target()?;
        match settings_file::read(&self.path).map_err(|_| StoreError::Io)? {
            Some(settings) => {
                validate(&settings)?;
                Ok(Some(settings))
            }
            None => Ok(None),
        }
    }
}

use paste3000_core::settings::requires_mcp_revocation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub settings_model_bound: bool,
    pub theme_tokens_applied: bool,
    pub sync_journal_connected: bool,
    pub ocr_background_policy: bool,
    pub ocr_provider_plugin_enabled: bool,
    pub ocr_provider_loopback: bool,
    pub ocr_runtime_invoked: bool,
    pub sync_transport_connected: bool,
    pub sync_journal_sidecar_persisted: bool,
    pub ai_network_connected: bool,
    pub mcp_share_authorized: bool,
    pub os_side_effects_applied: bool,
}

pub fn capabilities(settings: &Settings) -> Capabilities {
    let capture = &settings.clipboard.capture;
    Capabilities {
        settings_model_bound: true,
        theme_tokens_applied: true,
        sync_journal_connected: true,
        ocr_background_policy: capture.image
            && capture.image_ocr
            && capture.ocr_plugins.enabled(OcrProvider::Native),
        ocr_provider_plugin_enabled: capture.ocr_plugins.enabled(capture.ocr_provider),
        ocr_provider_loopback: capture.ocr_provider.loopback(),
        ocr_runtime_invoked: false,
        sync_transport_connected: false,
        sync_journal_sidecar_persisted: false,
        ai_network_connected: false,
        mcp_share_authorized: false,
        os_side_effects_applied: false,
    }
}

/// Exact shared `ocr_layout::safe_text` re-exported by production `ocr::safe_text`.
pub fn ocr_result_safe(text: &str) -> bool {
    ocr_safe_text(text)
}

/// Returns only the redacted sample; returns None when redaction is off so the UI
/// never receives unmasked sample content.
pub fn masked_sample(settings: &Settings) -> Option<String> {
    let mut summary = Some(SAMPLE_TEXT.to_owned());
    redact_list_summary(
        &mut summary,
        ClipboardKind::Text,
        true,
        settings.clipboard.sensitive.redact_secrets,
    );
    if settings.clipboard.sensitive.redact_secrets {
        summary.filter(|value| value != SAMPLE_TEXT)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteSpec {
    pub base: String,
    pub surface: String,
    pub text: String,
    pub muted: String,
    pub border: String,
    pub accent: String,
    pub on_accent: String,
    pub radius: u8,
    pub dark: bool,
}

pub fn hex_rgb(value: &str) -> Option<(u8, u8, u8)> {
    let hex = value.strip_prefix('#')?;
    let expanded;
    let hex = match hex.len() {
        3 => {
            expanded = hex.chars().flat_map(|c| [c, c]).collect::<String>();
            expanded.as_str()
        }
        6 => hex,
        _ => return None,
    };
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((r, g, b))
}

fn norm_hex(value: &str) -> Result<String> {
    hex_rgb(value)
        .map(|(r, g, b)| format!("#{r:02x}{g:02x}{b:02x}"))
        .ok_or(StoreError::Validation)
}

pub fn palette_for(settings: &Settings) -> Result<PaletteSpec> {
    // Theme::Auto is resolved deterministically to dark in this guest; it never
    // queries the host OS theme. The UI states this explicitly.
    let dark = !matches!(settings.appearance.theme, Theme::Light);
    let (base, surface, text, muted, border, accent, mut radius) = if dark {
        (
            "#172024", "#222e34", "#e8eef0", "#b6c7ce", "#495b64", "#e8c24b", 8u8,
        )
    } else {
        (
            "#f3f5f7", "#ffffff", "#1b2733", "#556575", "#c7d0d8", "#0f6f8c", 8u8,
        )
    };
    let validated = validate_theme_css(&settings.appearance.custom_theme_css)
        .map_err(|_| StoreError::Validation)?;
    let tokens = if dark {
        &validated.dark
    } else {
        &validated.light
    };
    let pick =
        |key: &str, default: &str| norm_hex(tokens.get(key).map(|s| s.as_str()).unwrap_or(default));
    if let Some(px) = tokens
        .get("--atlas-card-radius")
        .and_then(|v| v.strip_suffix("px"))
        .and_then(|n| n.parse::<u8>().ok())
    {
        radius = px;
    }
    let accent = pick("--atlas-primary", accent)?;
    let (r, g, b) = hex_rgb(&accent).ok_or(StoreError::Validation)?;
    let luminance = (u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) / 1000;
    Ok(PaletteSpec {
        base: pick("--atlas-base", base)?,
        surface: pick("--atlas-surface", surface)?,
        text: pick("--atlas-text", text)?,
        muted: pick("--atlas-muted", muted)?,
        border: pick("--atlas-border", border)?,
        on_accent: if luminance >= 150 {
            "#172024".into()
        } else {
            "#ffffff".into()
        },
        accent,
        radius,
        dark,
    })
}

fn toggle_plugin_state(state: &mut OcrPluginState) -> Result<()> {
    *state = match *state {
        OcrPluginState::Enabled => OcrPluginState::Disabled,
        OcrPluginState::Disabled => OcrPluginState::Enabled,
        OcrPluginState::Removed => return Err(StoreError::PluginRemoved),
    };
    Ok(())
}

fn plugin_slot_mut(
    capture: &mut paste3000_core::settings::Capture,
    provider: OcrProvider,
) -> &mut OcrPluginState {
    match provider {
        OcrProvider::Native => &mut capture.ocr_plugins.native,
        OcrProvider::PaddleX => &mut capture.ocr_plugins.paddle_x,
        OcrProvider::UmiOcr => &mut capture.ocr_plugins.umi_ocr,
        OcrProvider::PaddleV6 => &mut capture.ocr_plugins.paddle_v6,
    }
}

fn effective_ocr_port(provider: OcrProvider, configured: u16) -> u16 {
    if configured != 0 {
        return configured;
    }
    match provider {
        OcrProvider::PaddleX => 8080,
        OcrProvider::UmiOcr => 1224,
        OcrProvider::Native | OcrProvider::PaddleV6 => 0,
    }
}

pub struct SettingsSession {
    store: GuestStore,
    settings: Settings,
    pub journal: Journal,
    pub applied_updates: u32,
    pub rejected_updates: u32,
    pub mcp_revoke_triggers: u32,
    pub reopens_verified: u32,
    pub saves_verified: u32,
    pub privacy_probes_passed: u32,
    pub sync_probes_passed: u32,
}

impl SettingsSession {
    pub fn create(store: GuestStore) -> Result<Self> {
        let settings = store.load_from_disk()?.unwrap_or_default();
        store.write(&settings)?;
        let journal = Journal::new(DEVICE_ID).map_err(|_| StoreError::Sync)?;
        Ok(Self {
            store,
            settings,
            journal,
            applied_updates: 0,
            rejected_updates: 0,
            mcp_revoke_triggers: 0,
            reopens_verified: 0,
            saves_verified: 0,
            privacy_probes_passed: 0,
            sync_probes_passed: 0,
        })
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }
    pub fn store(&self) -> &GuestStore {
        &self.store
    }

    pub fn commit<F: FnOnce(&mut Settings) -> Result<()>>(&mut self, mutate: F) -> Result<()> {
        let mut next = self.settings.clone();
        if let Err(err) = mutate(&mut next) {
            self.rejected_updates += 1;
            return Err(err);
        }
        self.commit_next(next, false)
    }

    fn commit_next(&mut self, next: Settings, force_revoke: bool) -> Result<()> {
        // Validate and atomically persist BEFORE mutating in-memory state. A failed
        // write leaves both the previous settings.json bytes and memory untouched.
        if let Err(err) = self.store.write(&next) {
            self.rejected_updates += 1;
            return Err(err);
        }
        let revoke = force_revoke || requires_mcp_revocation(&self.settings, &next);
        self.settings = next;
        self.applied_updates += 1;
        if revoke {
            self.mcp_revoke_triggers += 1;
        }
        Ok(())
    }

    fn unknown<T>(&mut self) -> Result<T> {
        self.rejected_updates += 1;
        Err(StoreError::UnknownControl)
    }

    pub fn toggle_setting(&mut self, key: &str) -> Result<()> {
        match key {
            "tray_icon" => self.commit(|s| {
                s.general.tray_icon = !s.general.tray_icon;
                Ok(())
            }),
            "collect_secrets" => self.commit(|s| {
                s.clipboard.sensitive.collect_secrets = !s.clipboard.sensitive.collect_secrets;
                Ok(())
            }),
            "redact_secrets" => self.commit(|s| {
                s.clipboard.sensitive.redact_secrets = !s.clipboard.sensitive.redact_secrets;
                Ok(())
            }),
            "win_v" => self.commit(|s| {
                s.shortcuts.win_v = !s.shortcuts.win_v;
                Ok(())
            }),
            "image" => self.commit(|s| {
                s.clipboard.capture.image = !s.clipboard.capture.image;
                Ok(())
            }),
            "image_ocr" => self.commit(|s| {
                s.clipboard.capture.image_ocr = !s.clipboard.capture.image_ocr;
                Ok(())
            }),
            "copy_plain" => self.commit(|s| {
                s.clipboard.content.copy_plain = !s.clipboard.content.copy_plain;
                Ok(())
            }),
            "search_focus" => self.commit(|s| {
                s.clipboard.search.default_focus = !s.clipboard.search.default_focus;
                Ok(())
            }),
            "ocr_native" => {
                self.commit(|s| toggle_plugin_state(&mut s.clipboard.capture.ocr_plugins.native))
            }
            "ocr_plugin_selected" => self.commit(|s| {
                let provider = s.clipboard.capture.ocr_provider;
                toggle_plugin_state(plugin_slot_mut(&mut s.clipboard.capture, provider))
            }),
            "category_rule" => self.commit(|s| {
                let rules = &mut s.clipboard.category_rules;
                if let Some(index) = rules.iter().position(|r| r.group_id == RULE_GROUP_ID) {
                    rules.remove(index);
                } else {
                    rules.push(CategoryRule {
                        name: "Synthetic guest rule".to_owned(),
                        pattern: r"^SYNTHETIC-GUEST\b".to_owned(),
                        group_id: RULE_GROUP_ID.to_owned(),
                        enabled: true,
                    });
                }
                Ok(())
            }),
            "filter_app" => self.commit(|s| {
                let ids = &mut s.clipboard.filters.excluded_app_ids;
                if let Some(index) = ids.iter().position(|id| id == SYNTHETIC_APP_ID) {
                    ids.remove(index);
                } else {
                    ids.push(SYNTHETIC_APP_ID.to_owned());
                    ids.sort();
                }
                Ok(())
            }),
            "shortcut" => self.commit(|s| {
                let index = SHORTCUTS
                    .iter()
                    .position(|preset| *preset == s.shortcuts.open_clipboard)
                    .unwrap_or(0);
                s.shortcuts.open_clipboard = SHORTCUTS[(index + 1) % SHORTCUTS.len()].to_owned();
                Ok(())
            }),
            "ocr_port" => self.commit(|s| {
                s.clipboard.capture.ocr_port = if s.clipboard.capture.ocr_port == 0 {
                    18080
                } else {
                    0
                };
                Ok(())
            }),
            _ => self.unknown(),
        }
    }

    pub fn set_theme(&mut self, key: &str) -> Result<()> {
        let theme = match key {
            "auto" => Theme::Auto,
            "light" => Theme::Light,
            "dark" => Theme::Dark,
            _ => return self.unknown(),
        };
        self.commit(|s| {
            s.appearance.theme = theme;
            Ok(())
        })
    }

    pub fn set_theme_preset(&mut self, key: &str) -> Result<()> {
        let css = match key {
            "default" => "",
            "preset-a" => THEME_PRESET_A,
            "preset-b" => THEME_PRESET_B,
            _ => return self.unknown(),
        };
        self.commit(|s| {
            s.appearance.custom_theme_css = css.to_owned();
            Ok(())
        })
    }

    pub fn set_ocr_provider(&mut self, key: &str) -> Result<()> {
        let provider = match key {
            "native" => OcrProvider::Native,
            "paddle-x" => OcrProvider::PaddleX,
            "umi-ocr" => OcrProvider::UmiOcr,
            "paddle-v6" => OcrProvider::PaddleV6,
            _ => return self.unknown(),
        };
        self.commit(|s| {
            s.clipboard.capture.ocr_provider = provider;
            Ok(())
        })
    }

    pub fn sync_action(&mut self, action: &str) -> Result<&'static str> {
        if !matches!(action, "pair-a" | "pair-b" | "revoke-a" | "enqueue" | "ack") {
            return self.unknown();
        }
        let has = |id: &str| self.journal.peers().iter().any(|peer| peer == id);
        let status = match action {
            "pair-a" => {
                if has(PEER_A) {
                    "Peer A already trusted"
                } else {
                    self.journal.pair(PEER_A).map_err(|_| StoreError::Sync)?;
                    "Peer A paired"
                }
            }
            "pair-b" => {
                if has(PEER_B) {
                    "Peer B already trusted"
                } else {
                    self.journal.pair(PEER_B).map_err(|_| StoreError::Sync)?;
                    "Peer B paired"
                }
            }
            "revoke-a" => {
                if has(PEER_A) {
                    self.journal.revoke(PEER_A).map_err(|_| StoreError::Sync)?;
                    "Peer A trust revoked"
                } else {
                    "Peer A not trusted; nothing changed"
                }
            }
            "enqueue" => match self.journal.enqueue(vec!["synthetic alpha".to_owned()]) {
                Ok(()) => "Synthetic batch queued",
                Err(JournalError::QueueFull) => "Queue full; batch rejected",
                Err(_) => return Err(StoreError::Sync),
            },
            "ack" => {
                if let Some(head) = self.journal.pending().cloned() {
                    self.journal.ack(&head).map_err(|_| StoreError::Sync)?;
                    "Pending batch acknowledged"
                } else {
                    "Pending queue already empty"
                }
            }
            _ => unreachable!(),
        };
        self.journal.validate().map_err(|_| StoreError::Sync)?;
        Ok(status)
    }

    pub fn run_sync_probe(&mut self) -> Result<()> {
        verify_sync_security_invariants()?;
        self.journal.validate().map_err(|_| StoreError::Sync)?;
        self.sync_probes_passed += 1;
        Ok(())
    }

    pub fn run_privacy_probe(&mut self) -> Result<()> {
        let token = format!("sk-{}", "A".repeat(40));
        let url_kind = detect_text_sub_kind("https://example.test/sync-item");
        let ok = ai_input_allowed(SAMPLE_TEXT)
            && ocr_result_safe(SAMPLE_TEXT)
            && detect_text_sub_kind(SAMPLE_TEXT).is_none()
            && contains_secret(&token)
            && !ai_input_allowed(&token)
            && !ocr_result_safe(&token)
            && !ai_input_allowed(&"x".repeat(MAX_AI_TEXT + 1))
            && url_kind == Some(ClipboardSubKind::Url);
        if !ok {
            return Err(StoreError::Validation);
        }
        self.privacy_probes_passed += 1;
        Ok(())
    }

    pub fn save_now(&mut self) -> Result<()> {
        self.store.write(&self.settings)?;
        let persisted = self.store.load_from_disk()?.ok_or(StoreError::Missing)?;
        if persisted != self.settings {
            return Err(StoreError::Mismatch);
        }
        self.saves_verified += 1;
        Ok(())
    }

    pub fn reopen(&mut self) -> Result<()> {
        let loaded = self.store.load_from_disk()?.ok_or(StoreError::Missing)?;
        if loaded != self.settings {
            return Err(StoreError::Mismatch);
        }
        self.settings = loaded;
        self.reopens_verified += 1;
        Ok(())
    }

    pub fn reset_defaults(&mut self) -> Result<()> {
        self.commit_next(Settings::default(), true)
    }
}

/// Exercises shared `sync_journal` trust, cursor, replay, conflict and sequence
/// invariants on a separate in-memory instance so UI session state is unchanged.
pub fn verify_sync_security_invariants() -> Result<()> {
    let mut journal = Journal::new(DEVICE_ID).map_err(|_| StoreError::Sync)?;
    let first = Delta {
        device: PEER_A.to_owned(),
        seq: 1,
        items: vec!["synthetic alpha".to_owned()],
    };
    let conflict = Delta {
        device: PEER_A.to_owned(),
        seq: 1,
        items: vec!["different synthetic".to_owned()],
    };
    let third = Delta {
        device: PEER_A.to_owned(),
        seq: 3,
        items: vec!["synthetic gamma".to_owned()],
    };
    let ok = journal.receive(&first) == Err(JournalError::UnknownPeer);
    if !ok {
        return Err(StoreError::Sync);
    }
    journal.pair(PEER_A).map_err(|_| StoreError::Sync)?;
    journal.revoke(PEER_A).map_err(|_| StoreError::Sync)?;
    if journal.receive(&first) != Err(JournalError::UntrustedPeer) {
        return Err(StoreError::Sync);
    }
    journal.pair(PEER_A).map_err(|_| StoreError::Sync)?;
    let checks_ok = journal.next_for(PEER_A) == Ok(1)
        && journal.receive(&first) == Ok(true)
        && journal.next_for(PEER_A) == Ok(2)
        && journal.receive(&first) == Ok(false)
        && journal.receive(&conflict) == Err(JournalError::SequenceConflict)
        && journal.receive(&third) == Err(JournalError::UnexpectedSequence);
    if !checks_ok {
        return Err(StoreError::Sync);
    }
    journal.validate().map_err(|_| StoreError::Sync)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewState {
    pub tray_icon: bool,
    pub collect_secrets: bool,
    pub redact_secrets: bool,
    pub win_v: bool,
    pub image_capture: bool,
    pub image_ocr: bool,
    pub ocr_native: bool,
    pub has_category_rule: bool,
    pub filter_app: bool,
    pub search_focus: bool,
    pub theme_index: i32,
    pub preset_index: i32,
    pub ocr_provider_index: i32,
    pub theme_status: String,
    pub shortcut_text: String,
    pub privacy_status: String,
    pub ocr_status: String,
    pub sync_stats: String,
    pub sync_action_result: String,
    pub ai_policy_status: String,
    pub mcp_status: String,
    pub persistence_status: String,
    pub status: String,
}

impl ViewState {
    pub fn from_session(session: &SettingsSession, status: &str, sync_action_result: &str) -> Self {
        let s = session.settings();
        let capture = &s.clipboard.capture;
        let theme_index = match s.appearance.theme {
            Theme::Auto => 0,
            Theme::Light => 1,
            Theme::Dark => 2,
        };
        let preset_index = match s.appearance.custom_theme_css.as_str() {
            THEME_PRESET_A => 1,
            THEME_PRESET_B => 2,
            _ => 0,
        };
        let (ocr_provider_index, provider_name) = match capture.ocr_provider {
            OcrProvider::Native => (0, "Native"),
            OcrProvider::PaddleX => (1, "PaddleX"),
            OcrProvider::UmiOcr => (2, "UmiOCR"),
            OcrProvider::PaddleV6 => (3, "PaddleV6"),
        };
        let plugin_state = match {
            let slot = match capture.ocr_provider {
                OcrProvider::Native => capture.ocr_plugins.native,
                OcrProvider::PaddleX => capture.ocr_plugins.paddle_x,
                OcrProvider::UmiOcr => capture.ocr_plugins.umi_ocr,
                OcrProvider::PaddleV6 => capture.ocr_plugins.paddle_v6,
            };
            slot
        } {
            OcrPluginState::Enabled => "Enabled",
            OcrPluginState::Disabled => "Disabled",
            OcrPluginState::Removed => "Removed",
        };
        let mode = match s.appearance.theme {
            Theme::Auto => "Auto (fixed dark)",
            Theme::Light => "Light",
            Theme::Dark => "Dark",
        };
        let preset = match preset_index {
            1 => "preset A",
            2 => "preset B",
            _ => "default CSS",
        };
        let port = effective_ocr_port(capture.ocr_provider, capture.ocr_port);
        let port_note = if capture.ocr_provider.loopback() {
            format!("loopback 127.0.0.1:{port} (HTTP NOT CONNECTED, host confirmation required)")
        } else if capture.ocr_provider == OcrProvider::Native {
            "built-in OCR".to_owned()
        } else {
            "worker plugin not launched".to_owned()
        };
        let privacy_status = match masked_sample(s) {
            Some(masked) => format!(
                "Sample {masked} | probes ok: {}",
                session.privacy_probes_passed
            ),
            None => format!(
                "Redaction OFF; raw sample hidden here | probes ok: {}",
                session.privacy_probes_passed
            ),
        };
        Self {
            tray_icon: s.general.tray_icon,
            collect_secrets: s.clipboard.sensitive.collect_secrets,
            redact_secrets: s.clipboard.sensitive.redact_secrets,
            win_v: s.shortcuts.win_v,
            image_capture: capture.image,
            image_ocr: capture.image_ocr,
            ocr_native: capture.ocr_plugins.enabled(OcrProvider::Native),
            has_category_rule: s
                .clipboard
                .category_rules
                .iter()
                .any(|r| r.group_id == RULE_GROUP_ID),
            filter_app: s
                .clipboard
                .filters
                .excluded_app_ids
                .iter()
                .any(|id| id == SYNTHETIC_APP_ID),
            search_focus: s.clipboard.search.default_focus,
            theme_index,
            preset_index,
            ocr_provider_index,
            theme_status: format!("{mode} | {preset} | validated CSS tokens applied"),
            shortcut_text: format!("Hotkey: {}", s.shortcuts.open_clipboard),
            privacy_status,
            ocr_status: format!(
                "{provider_name}: {port_note} | plugin {plugin_state} | runtime not executed"
            ),
            sync_stats: format!(
                "Trusted peers: {}/{} | Pending: {}/{}",
                session.journal.peers().len(),
                MAX_PEERS,
                session.journal.pending_count(),
                MAX_PENDING,
            ),
            sync_action_result: sync_action_result.to_owned(),
            ai_policy_status: format!(
                "AI network: NOT CONNECTED | shared secret/size rules probes ok: {}",
                session.privacy_probes_passed
            ),
            mcp_status: format!(
                "MCP grant: NOT AUTHORIZED | local revoke-trigger matches: {}",
                session.mcp_revoke_triggers
            ),
            persistence_status: format!(
                "Writes verified: {} | Reopens matched: {} | Updates: {}",
                session.saves_verified, session.reopens_verified, session.applied_updates,
            ),
            status: status.to_owned(),
        }
    }
}

/// Fixed-schema sanitized metrics. Never includes paths, UUIDs, raw text or errors.
pub fn contract_value(session: &SettingsSession) -> serde_json::Value {
    let s = session.settings();
    let caps = capabilities(s);
    let persisted_matches_disk = session.store.load_from_disk().ok().flatten().as_ref() == Some(s);
    let final_theme = match s.appearance.theme {
        Theme::Auto => 0,
        Theme::Light => 1,
        Theme::Dark => 2,
    };
    serde_json::json!({
        "scope": "native-settings-alpha25",
        "guestOnly": true,
        "syntheticOnly": true,
        "settingsModelBound": caps.settings_model_bound,
        "atomicWriteUsed": true,
        "themeTokensBound": caps.theme_tokens_applied,
        "syncJournalBound": caps.sync_journal_connected,
        "syncTransportConnected": caps.sync_transport_connected,
        "syncJournalSidecarPersisted": caps.sync_journal_sidecar_persisted,
        "aiNetworkConnected": caps.ai_network_connected,
        "mcpShareAuthorized": caps.mcp_share_authorized,
        "ocrRuntimeInvoked": caps.ocr_runtime_invoked,
        "osSideEffectsApplied": caps.os_side_effects_applied,
        "journalValid": session.journal.validate().is_ok(),
        "persistedMatchesDisk": persisted_matches_disk,
        "finalImageOcr": s.clipboard.capture.image_ocr,
        "finalCollectSecrets": s.clipboard.sensitive.collect_secrets,
        "finalRedactSecrets": s.clipboard.sensitive.redact_secrets,
        "finalTrayIcon": s.general.tray_icon,
        "appliedUpdates": session.applied_updates,
        "rejectedUpdates": session.rejected_updates,
        "mcpRevokeTriggers": session.mcp_revoke_triggers,
        "reopensVerified": session.reopens_verified,
        "savesVerified": session.saves_verified,
        "privacyProbesPassed": session.privacy_probes_passed,
        "syncProbesPassed": session.sync_probes_passed,
        "trustedPeers": session.journal.peers().len(),
        "pendingBatches": session.journal.pending_count(),
        "finalTheme": final_theme,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use paste3000_core::{
        category_rules::CompiledRules,
        settings::{OcrPluginState, OcrProvider, Theme},
        settings_file,
    };
    use std::fs;

    const SAMPLE: &str = "Paste3000 synthetic note";

    fn session() -> (tempfile::TempDir, SettingsSession) {
        let outer = tempfile::tempdir().expect("outer temp");
        let store = GuestStore::create_in(outer.path()).expect("create owned store");
        let session = SettingsSession::create(store).expect("create session");
        (outer, session)
    }

    fn disk_bytes(s: &SettingsSession) -> Vec<u8> {
        fs::read(s.store().path()).unwrap()
    }

    fn is_hex6(value: &str) -> bool {
        value.len() == 7
            && value.starts_with('#')
            && value[1..]
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    }

    #[test]
    fn invocation_accepts_only_exact_mode_flag() {
        assert!(validate_invocation(&["--guest-settings".to_owned()]).is_ok());
        for args in [
            vec![],
            vec!["--guest-settings".to_owned(), "production.db".to_owned()],
            vec![
                "--guest-settings".to_owned(),
                "C:\\real\\settings.json".to_owned(),
            ],
            vec!["--guest-settings".to_owned(), "--guest-ui".to_owned()],
            vec!["--settings".to_owned()],
            vec!["--guest-ui".to_owned()],
        ] {
            assert!(validate_invocation(&args).is_err(), "accepted {args:?}");
        }
    }

    #[test]
    fn store_boundary_is_fresh_exclusive_and_never_falls_back() {
        assert!(GuestStore::open_runner_temp_from(None).is_err());
        assert!(GuestStore::open_runner_temp_from(Some(OsStr::new("relative/temp"))).is_err());
        assert!(GuestStore::create_in(Path::new("relative-temp")).is_err());

        let outer = tempfile::tempdir().unwrap();
        let s1 = GuestStore::create_in(outer.path()).unwrap();
        let s2 = GuestStore::create_in(outer.path()).unwrap();
        assert_ne!(
            s1.path(),
            s2.path(),
            "each store must own a fresh directory"
        );
        assert!(s1.path().starts_with(s1._owned.path()));
        assert_eq!(
            s1.path()
                .parent()
                .and_then(Path::file_name)
                .and_then(|s| s.to_str()),
            Some("config")
        );
        let owned_name = s1._owned.path().file_name().unwrap().to_str().unwrap();
        assert!(owned_name.starts_with(DIR_PREFIX));
        assert_eq!(
            s1._owned.path().parent(),
            s1._owned.path().canonicalize().unwrap().parent()
        );
        assert!(s1.load_from_disk().unwrap().is_none());

        let via_env = GuestStore::open_runner_temp_from(Some(outer.path().as_os_str())).unwrap();
        assert!(via_env
            .path()
            .starts_with(outer.path().canonicalize().unwrap()));
    }

    #[test]
    fn real_settings_toggles_persist_camel_case_json_and_reopen_identically() {
        let (_outer, mut s) = session();
        assert_eq!(s.settings(), &Settings::default());
        assert!(s.store().load_from_disk().unwrap().as_ref() == Some(s.settings()));

        for key in [
            "tray_icon",
            "collect_secrets",
            "redact_secrets",
            "win_v",
            "image",
            "image_ocr",
            "ocr_native",
            "copy_plain",
            "search_focus",
        ] {
            s.toggle_setting(key)
                .unwrap_or_else(|e| panic!("toggle {key}: {e}"));
        }
        assert!(!s.settings().general.tray_icon);
        assert!(s.settings().clipboard.sensitive.collect_secrets);
        assert!(!s.settings().clipboard.sensitive.redact_secrets);
        assert!(s.settings().shortcuts.win_v);
        assert!(!s.settings().clipboard.capture.image);
        assert!(!s.settings().clipboard.capture.image_ocr);
        assert_eq!(
            s.settings().clipboard.capture.ocr_plugins.native,
            OcrPluginState::Disabled
        );
        assert!(s.settings().clipboard.content.copy_plain);
        assert!(s.settings().clipboard.search.default_focus);

        s.set_theme("light").unwrap();
        assert_eq!(s.settings().appearance.theme, Theme::Light);
        s.set_theme("dark").unwrap();
        assert_eq!(s.settings().appearance.theme, Theme::Dark);
        s.set_theme("auto").unwrap();
        assert_eq!(s.settings().appearance.theme, Theme::Auto);
        s.set_theme_preset("preset-a").unwrap();
        assert_eq!(s.settings().appearance.custom_theme_css, THEME_PRESET_A);

        s.set_ocr_provider("paddle-x").unwrap();
        assert_eq!(
            s.settings().clipboard.capture.ocr_provider,
            OcrProvider::PaddleX
        );
        assert!(s.settings().clipboard.capture.ocr_provider.loopback());
        s.set_ocr_provider("paddle-v6").unwrap();
        assert_eq!(
            s.settings().clipboard.capture.ocr_provider,
            OcrProvider::PaddleV6
        );

        s.toggle_setting("category_rule").unwrap();
        assert_eq!(s.settings().clipboard.category_rules.len(), 1);
        let compiled = CompiledRules::compile(&s.settings().clipboard.category_rules).unwrap();
        assert_eq!(
            compiled.first_match("SYNTHETIC-GUEST sample").unwrap(),
            Some(0)
        );
        assert_eq!(compiled.first_match("ordinary text").unwrap(), None);

        s.toggle_setting("filter_app").unwrap();
        assert_eq!(
            s.settings().clipboard.filters.excluded_app_ids,
            vec![SYNTHETIC_APP_ID.to_owned()]
        );
        s.toggle_setting("shortcut").unwrap();
        assert_eq!(s.settings().shortcuts.open_clipboard, "Ctrl+Shift+C");
        s.toggle_setting("ocr_port").unwrap();
        assert_eq!(s.settings().clipboard.capture.ocr_port, 18080);
        s.toggle_setting("ocr_port").unwrap();
        assert_eq!(s.settings().clipboard.capture.ocr_port, 0);

        let raw = fs::read_to_string(s.store().path()).unwrap();
        let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(json["general"]["trayIcon"], false);
        assert_eq!(json["clipboard"]["sensitive"]["collectSecrets"], true);
        assert_eq!(json["clipboard"]["sensitive"]["redactSecrets"], false);
        assert_eq!(json["clipboard"]["capture"]["imageOcr"], false);
        assert_eq!(json["clipboard"]["capture"]["ocrProvider"], "paddleV6");
        assert!(json["appearance"].get("customThemeCss").is_some());

        let expected = s.settings().clone();
        let before_reopens = s.reopens_verified;
        s.reopen().unwrap();
        assert_eq!(s.reopens_verified, before_reopens + 1);
        assert_eq!(s.settings(), &expected);
        assert_eq!(
            settings_file::read(s.store().path()).unwrap(),
            Some(expected)
        );

        s.toggle_setting("category_rule").unwrap();
        assert!(s.settings().clipboard.category_rules.is_empty());
        s.reopen().unwrap();
        assert!(s.settings().clipboard.category_rules.is_empty());
    }

    #[test]
    fn shared_validation_rejects_invalid_updates_without_touching_disk() {
        let (outer, mut s) = session();
        s.toggle_setting("redact_secrets").unwrap();
        let before = s.settings().clone();
        let bytes = disk_bytes(&s);
        let applied = s.applied_updates;
        let rejected = s.rejected_updates;
        let mcp = s.mcp_revoke_triggers;

        assert!(s
            .commit(|next| {
                next.clipboard.capture.ocr_port = 80;
                Ok(())
            })
            .is_err());
        assert!(s
            .commit(|next| {
                next.clipboard.capture.ocr_port = 1023;
                Ok(())
            })
            .is_err());
        assert!(s
            .commit(|next| {
                next.shortcuts.open_preference = "alt+c".into();
                Ok(())
            })
            .is_err());
        assert!(s
            .commit(|next| {
                next.appearance.custom_theme_css =
                    ":root { --atlas-base: url(https://example.test/) }".into();
                Ok(())
            })
            .is_err());
        assert!(s
            .commit(|next| {
                next.clipboard.window.select_group_on_open = "bogus".into();
                Ok(())
            })
            .is_err());
        assert!(s.set_theme("neon").is_err());
        assert!(s.set_theme_preset("custom-untrusted").is_err());
        assert!(s.set_ocr_provider("cloud-ai").is_err());
        assert!(s.toggle_setting("nonexistent-field").is_err());
        assert!(s.sync_action("shell").is_err());

        assert_eq!(s.settings(), &before);
        assert_eq!(disk_bytes(&s), bytes);
        assert_eq!(s.applied_updates, applied);
        assert_eq!(s.rejected_updates, rejected + 10);
        assert_eq!(s.mcp_revoke_triggers, mcp);

        for err in [
            StoreError::Boundary,
            StoreError::Io,
            StoreError::Validation,
            StoreError::UnknownControl,
        ] {
            let msg = err.to_string();
            assert!(!msg.contains('\\') && !msg.contains(":/") && !msg.contains(":/"));
            assert!(!msg.contains(outer.path().to_str().unwrap()));
        }
    }

    #[test]
    fn failed_atomic_write_keeps_memory_and_previous_file_bytes_unchanged() {
        let (_outer, mut s) = session();
        s.toggle_setting("tray_icon").unwrap();
        let before = s.settings().clone();
        let bytes = disk_bytes(&s);
        let tmp = s.store().path().with_extension("json.tmp");
        fs::create_dir(&tmp).unwrap();

        let result = s.toggle_setting("image_ocr");
        assert!(
            result.is_err(),
            "write must fail when sibling tmp is a directory"
        );
        assert_eq!(s.settings(), &before);
        assert_eq!(disk_bytes(&s), bytes);
        assert!(matches!(
            s.store().load_from_disk(),
            Err(StoreError::Boundary)
        ));
        assert_eq!(
            s.mcp_revoke_triggers, 0,
            "failed persistence must not count a committed revocation"
        );

        fs::remove_dir(&tmp).unwrap();
        assert_eq!(s.store().load_from_disk().unwrap(), Some(before));
        s.toggle_setting("image_ocr").unwrap();
        assert!(!s.settings().clipboard.capture.image_ocr);
        assert_eq!(s.mcp_revoke_triggers, 1);
    }

    #[test]
    fn reopen_detects_corruption_and_external_overwrite() {
        let (_outer, mut s) = session();
        s.toggle_setting("tray_icon").unwrap();
        let before = s.settings().clone();
        let reopens = s.reopens_verified;

        fs::write(s.store().path(), b"{not json").unwrap();
        assert!(s.reopen().is_err());
        assert_eq!(s.settings(), &before);
        assert_eq!(s.reopens_verified, reopens);

        let mut external = before.clone();
        external.general.dock_icon = true;
        settings_file::write_atomic(s.store().path(), &external).unwrap();
        assert!(
            s.reopen().is_err(),
            "silent external divergence must not be reported as verified reopen"
        );
        assert_eq!(s.settings(), &before);
        assert_eq!(s.reopens_verified, reopens);
    }

    #[test]
    fn mcp_revoke_trigger_condition_matches_production_store_fields() {
        let base = Settings::default();
        let mut next = base.clone();
        next.general.tray_icon = !base.general.tray_icon;
        assert!(!requires_mcp_revocation(&base, &next));
        next = base.clone();
        next.clipboard.sensitive.redact_secrets = !base.clipboard.sensitive.redact_secrets;
        assert!(
            !requires_mcp_revocation(&base, &next),
            "store.rs revokes on the 4 capture/filter groups, not redact flag"
        );

        next = base.clone();
        next.clipboard.capture.image = !base.clipboard.capture.image;
        assert!(requires_mcp_revocation(&base, &next));
        next = base.clone();
        next.clipboard.capture.image_ocr = !base.clipboard.capture.image_ocr;
        assert!(requires_mcp_revocation(&base, &next));
        next = base.clone();
        next.clipboard.capture.ocr_plugins.native = OcrPluginState::Disabled;
        assert!(requires_mcp_revocation(&base, &next));
        next = base.clone();
        next.clipboard
            .filters
            .excluded_app_ids
            .push(SYNTHETIC_APP_ID.into());
        assert!(requires_mcp_revocation(&base, &next));

        let (_outer, mut s) = session();
        assert_eq!(s.mcp_revoke_triggers, 0);
        s.toggle_setting("tray_icon").unwrap();
        s.toggle_setting("redact_secrets").unwrap();
        assert_eq!(s.mcp_revoke_triggers, 0);
        s.toggle_setting("image").unwrap();
        s.toggle_setting("image_ocr").unwrap();
        s.toggle_setting("ocr_native").unwrap();
        s.toggle_setting("filter_app").unwrap();
        assert_eq!(s.mcp_revoke_triggers, 4);
        s.reset_defaults().unwrap();
        assert_eq!(
            s.mcp_revoke_triggers, 5,
            "production reset revokes unconditionally"
        );
        assert_eq!(s.settings(), &Settings::default());
    }

    #[test]
    fn removed_plugins_stay_uninvoked_and_external_capabilities_stay_false() {
        let (_outer, mut s) = session();
        let c0 = capabilities(s.settings());
        assert!(c0.settings_model_bound && c0.theme_tokens_applied && c0.sync_journal_connected);
        assert!(
            !c0.ocr_runtime_invoked && !c0.sync_transport_connected && !c0.ai_network_connected
        );
        assert!(
            !c0.mcp_share_authorized
                && !c0.sync_journal_sidecar_persisted
                && !c0.os_side_effects_applied
        );

        s.set_ocr_provider("paddle-v6").unwrap();
        let before = s.settings().clone();
        assert_eq!(
            before.clipboard.capture.ocr_plugins.paddle_v6,
            OcrPluginState::Removed
        );
        assert!(s.toggle_setting("ocr_plugin_selected").is_err());
        assert_eq!(
            s.settings(),
            &before,
            "Removed plugin state must not be flipped to Enabled by guest UI"
        );
        assert!(!capabilities(s.settings()).ocr_provider_plugin_enabled);

        for key in ["native", "paddle-x", "umi-ocr"] {
            s.set_ocr_provider(key).unwrap();
            let was_enabled = s
                .settings()
                .clipboard
                .capture
                .ocr_plugins
                .enabled(s.settings().clipboard.capture.ocr_provider);
            s.toggle_setting("ocr_plugin_selected").unwrap();
            let now_enabled = s
                .settings()
                .clipboard
                .capture
                .ocr_plugins
                .enabled(s.settings().clipboard.capture.ocr_provider);
            assert_eq!(was_enabled, !now_enabled);
            s.toggle_setting("ocr_plugin_selected").unwrap();
            assert_eq!(
                capabilities(s.settings()).ocr_provider_plugin_enabled,
                was_enabled
            );
        }

        for _ in 0..2 {
            s.sync_action("pair-a").unwrap();
            s.sync_action("enqueue").unwrap();
        }
        s.toggle_setting("collect_secrets").unwrap();
        s.toggle_setting("image").unwrap();
        s.set_ocr_provider("paddle-x").unwrap();
        let c = capabilities(s.settings());
        assert!(!c.ocr_runtime_invoked && !c.sync_transport_connected && !c.ai_network_connected);
        assert!(
            !c.mcp_share_authorized
                && !c.sync_journal_sidecar_persisted
                && !c.os_side_effects_applied
        );
        s.toggle_setting("collect_secrets").unwrap();

        let view = ViewState::from_session(&s, "ready", "paired");
        assert!(view.ai_policy_status.contains("NOT CONNECTED"));
        assert!(view.mcp_status.contains("NOT AUTHORIZED"));
        assert!(
            view.ocr_status.contains("not executed") || view.ocr_status.contains("NOT CONNECTED")
        );
    }

    #[test]
    fn sync_journal_pair_revoke_queue_and_security_probes_work() {
        let (_outer, mut s) = session();
        assert_eq!(s.journal.device(), DEVICE_ID);
        assert_eq!(s.journal.pair(DEVICE_ID), Err(JournalError::SelfPeer));

        assert_eq!(s.sync_action("pair-a").unwrap(), "Peer A paired");
        assert_eq!(s.sync_action("pair-b").unwrap(), "Peer B paired");
        assert_eq!(s.journal.peers().len(), 2);
        assert!(s.journal.peers().contains(&PEER_A.to_owned()));

        assert_eq!(s.sync_action("revoke-a").unwrap(), "Peer A trust revoked");
        assert_eq!(s.journal.peers(), vec![PEER_B.to_owned()]);
        assert_eq!(
            s.sync_action("revoke-a").unwrap(),
            "Peer A not trusted; nothing changed"
        );

        s.sync_action("enqueue").unwrap();
        s.sync_action("enqueue").unwrap();
        assert_eq!(s.journal.pending_count(), 2);
        assert_eq!(s.sync_action("ack").unwrap(), "Pending batch acknowledged");
        assert_eq!(s.journal.pending_count(), 1);

        let pending_before = s.journal.pending_count();
        let probes_before = s.sync_probes_passed;
        s.run_sync_probe().unwrap();
        assert_eq!(s.sync_probes_passed, probes_before + 1);
        assert_eq!(s.journal.pending_count(), pending_before);
        assert_eq!(s.journal.peers(), vec![PEER_B.to_owned()]);

        let view = ViewState::from_session(&s, "ok", "ok");
        assert!(view.sync_stats.contains("1") && view.sync_stats.contains("64"));
        assert!(!view.sync_stats.contains(PEER_A) && !view.sync_stats.contains(DEVICE_ID));
    }

    #[test]
    fn shared_secret_and_ocr_privacy_rules_gate_fixed_samples() {
        assert!(ai_input_allowed(SAMPLE));
        assert!(ocr_result_safe(SAMPLE));
        let token = format!("sk-{}", "A".repeat(40));
        assert!(paste3000_core::secrets::contains_secret(&token));
        assert!(!ai_input_allowed(&token));
        assert!(!ocr_result_safe(&token));
        assert!(!ai_input_allowed(&"x".repeat(MAX_AI_TEXT + 1)));
        assert!(!ocr_result_safe("   "));

        let mut s = Settings::default();
        let masked = masked_sample(&s).expect("masked sample when redaction on");
        assert_ne!(masked, SAMPLE);
        assert!(!masked.contains(SAMPLE));
        s.clipboard.sensitive.redact_secrets = false;
        assert_eq!(
            masked_sample(&s),
            None,
            "UI must never receive raw sample when redaction is off"
        );

        let (_outer, mut session) = session();
        session.toggle_setting("collect_secrets").unwrap();
        session.run_privacy_probe().unwrap();
        assert_eq!(session.privacy_probes_passed, 1);
        let view = ViewState::from_session(&session, "probed", "none");
        assert!(!view.privacy_status.contains(SAMPLE) && !view.privacy_status.contains("sk-"));
    }

    #[test]
    fn theme_tokens_and_modes_resolve_to_hex6_palette() {
        let mut s = Settings::default();
        s.appearance.theme = Theme::Light;
        let light = palette_for(&s).unwrap();
        assert!(!light.dark);
        assert_eq!(light.base, "#f3f5f7");

        s.appearance.theme = Theme::Dark;
        let dark = palette_for(&s).unwrap();
        assert!(dark.dark);
        assert_eq!(dark.base, "#172024");

        s.appearance.theme = Theme::Auto;
        assert!(
            palette_for(&s).unwrap().dark,
            "guest resolves Auto deterministically to dark"
        );

        s.appearance.theme = Theme::Dark;
        s.appearance.custom_theme_css = THEME_PRESET_A.into();
        let custom_dark = palette_for(&s).unwrap();
        assert_eq!(custom_dark.base, "#102a43");
        assert_eq!(custom_dark.surface, "#1f3b57");
        assert_eq!(custom_dark.accent, "#f0b429");
        assert_eq!(custom_dark.on_accent, "#172024");
        assert_eq!(custom_dark.radius, 12);

        s.appearance.theme = Theme::Light;
        s.appearance.custom_theme_css = THEME_PRESET_B.into();
        let custom_light = palette_for(&s).unwrap();
        assert_eq!(custom_light.base, "#f5f7fa");
        assert_eq!(custom_light.accent, "#0b7285");
        assert_eq!(custom_light.radius, 6);

        s.appearance.custom_theme_css = ":root { --atlas-base: #abc }".into();
        let short_hex = palette_for(&s).unwrap();
        assert_eq!(short_hex.base, "#aabbcc");
        for c in [
            &short_hex.base,
            &short_hex.surface,
            &short_hex.text,
            &short_hex.muted,
            &short_hex.border,
            &short_hex.accent,
            &short_hex.on_accent,
        ] {
            assert!(is_hex6(c), "not normalized hex6: {c}");
        }
        assert!(hex_rgb("#a1b2c3").is_some());
        assert!(hex_rgb("red").is_none());
        assert!(palette_for(&Settings {
            appearance: paste3000_core::settings::Appearance {
                custom_theme_css: "@import url(x)".into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .is_err());
    }

    #[test]
    fn contract_output_is_fixed_schema_and_free_of_paths_ids_or_text() {
        let (outer, mut s) = session();
        s.toggle_setting("image_ocr").unwrap();
        s.sync_action("pair-a").unwrap();
        s.sync_action("enqueue").unwrap();
        s.run_sync_probe().unwrap();
        s.run_privacy_probe().unwrap();
        s.reopen().unwrap();

        let value = contract_value(&s);
        let obj = value.as_object().unwrap();
        let expected_keys: Vec<&str> = vec![
            "scope",
            "guestOnly",
            "syntheticOnly",
            "settingsModelBound",
            "atomicWriteUsed",
            "themeTokensBound",
            "syncJournalBound",
            "syncTransportConnected",
            "syncJournalSidecarPersisted",
            "aiNetworkConnected",
            "mcpShareAuthorized",
            "ocrRuntimeInvoked",
            "osSideEffectsApplied",
            "journalValid",
            "persistedMatchesDisk",
            "finalImageOcr",
            "finalCollectSecrets",
            "finalRedactSecrets",
            "finalTrayIcon",
            "appliedUpdates",
            "rejectedUpdates",
            "mcpRevokeTriggers",
            "reopensVerified",
            "savesVerified",
            "privacyProbesPassed",
            "syncProbesPassed",
            "trustedPeers",
            "pendingBatches",
            "finalTheme",
        ];
        assert_eq!(
            obj.len(),
            expected_keys.len(),
            "unexpected contract keys: {:?}",
            obj.keys().collect::<Vec<_>>()
        );
        for key in &expected_keys {
            assert!(obj.contains_key(*key), "missing {key}");
        }
        assert_eq!(obj["scope"], "native-settings-alpha25");
        assert_eq!(obj["syncTransportConnected"], false);
        assert_eq!(obj["syncJournalSidecarPersisted"], false);
        assert_eq!(obj["aiNetworkConnected"], false);
        assert_eq!(obj["mcpShareAuthorized"], false);
        assert_eq!(obj["ocrRuntimeInvoked"], false);
        assert_eq!(obj["osSideEffectsApplied"], false);
        assert_eq!(obj["journalValid"], true);
        assert_eq!(obj["persistedMatchesDisk"], true);
        assert_eq!(obj["finalImageOcr"], false);
        assert_eq!(obj["trustedPeers"], 1);
        assert_eq!(obj["pendingBatches"], 1);

        let serialized = value.to_string();
        for forbidden in [
            DEVICE_ID,
            PEER_A,
            outer.path().to_str().unwrap(),
            "synthetic alpha",
            SAMPLE,
            "\\",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "contract leaked forbidden fragment"
            );
        }
    }
}
