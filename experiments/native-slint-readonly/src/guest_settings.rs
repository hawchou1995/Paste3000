mod model;

use model::{GuestStore, SettingsSession, StoreError};
use slint::{Color, ComponentHandle, Timer};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

slint::slint! {
    #[edition = "1.19"]
    import { Button } from "std-widgets.slint";
    export component SettingsPanel inherits Window {
        title: "Paste3000 · Native settings";
        width: 600px; height: 514px;
        in property <color> base;
        in property <color> surface;
        in property <color> ink;
        in property <color> muted;
        in property <color> accent;
        in property <color> line;
        in property <length> rounding;
        in property <string> result;
        in property <string> saved;
        in property <string> peers;
        in property <string> risk;
        in property <bool> ocr;
        in property <bool> excluded;
        callback act(string);
        background: root.base;
        VerticalLayout {
            padding: 22px; spacing: 12px;
            HorizontalLayout {
                height: 31px;
                Text { text: "Paste3000"; font-size: 24px; font-weight: 700; color: root.ink; vertical-alignment: center; }
                Text { text: "Settings   /   Offline lab"; color: root.accent; font-size: 15px; horizontal-alignment: right; vertical-alignment: center; }
            }
            Rectangle { background: root.line; height: 1px; }
            HorizontalLayout {
                height: 34px; spacing: 8px;
                Text { text: "Appearance"; color: root.ink; vertical-alignment: center; horizontal-stretch: 1; }
                Button { text: "Light"; clicked => {root.act("light");} }
                Button { text: "Dark"; clicked => {root.act("dark");} }
                Button { text: "Ocean"; clicked => {root.act("preset-a");} }
                Button { text: "Paper"; clicked => {root.act("preset-b");} }
            }
            Rectangle { background: root.surface; border-radius: root.rounding; height: 124px;
                VerticalLayout { padding: 13px; spacing: 8px;
                    HorizontalLayout { spacing: 9px;
                        Button {text: root.ocr ? "Image OCR   On" : "Image OCR   Off"; clicked => {root.act("image_ocr");}}
                        Button {text: root.excluded ? "Sample source excluded" : "Exclude sample source"; clicked => {root.act("filter_app");}}
                    }
                    Text {text: root.risk; color: root.ink; font-size: 14px;}
                    Text {text: "AI and OCR input checks only. No network, engine or MCP grant."; color: root.muted; font-size: 13px;}
                }
            }
            HorizontalLayout { height: 27px;
                Text { text: "Device sync"; color: root.ink; font-size: 17px; font-weight: 650; }
                Text { text: root.peers; horizontal-alignment: right; color: root.accent; font-size: 14px; }
            }
            HorizontalLayout { height: 34px; spacing: 8px;
                Button { text: "Pair sample"; clicked => {root.act("peer");} }
                Button { text: "Remove"; clicked => {root.act("revoke");} }
                Button { text: "Queue sample"; clicked => {root.act("queue");} }
                Button { text: "Verify replay"; clicked => {root.act("probe");} }
            }
            Text { text: "Synthetic queue in memory. Cloud transfers are disabled here."; color: root.muted; font-size: 13px; }
            Rectangle { background: root.line; height: 1px; }
            Text { text: root.saved; color: root.ink; font-size: 14px; }
            HorizontalLayout {height: 34px;spacing: 8px;
                Button { text: "Check privacy";clicked => {root.act("privacy");} }
                Button { text: "Save";clicked => {root.act("save");} }
                Button { text: "Reopen";clicked => {root.act("reopen");} }
            }
            Text { text: root.result; color: root.accent; font-size: 14px; }
        }
    }
}

fn apply(s: &mut SettingsSession, key: &str) -> model::Result<()> {
    match key {
        "light" | "dark" => s.commit(|next| {
            use paste3000_core::settings::Theme;
            next.appearance.theme = if key == "dark" {
                Theme::Dark
            } else {
                Theme::Light
            };
            next.appearance.custom_theme_css.clear();
            Ok(())
        }),
        "preset-a" | "preset-b" => s.set_theme_preset(key),
        "filter_app" | "image_ocr" => s.toggle_setting(key),
        "peer" => s.sync_action("pair-a").map(|_| ()),
        "revoke" => s.sync_action("revoke-a").map(|_| ()),
        "queue" => s.sync_action("enqueue").map(|_| ()),
        "privacy" => s.run_privacy_probe(),
        "probe" => s.run_sync_probe(),
        "save" => s.save_now(),
        "reopen" => s.reopen(),
        _ => Err(StoreError::UnknownControl),
    }
}

fn render(panel: &SettingsPanel, s: &SettingsSession, key: &str) -> model::Result<()> {
    let palette = model::palette_for(s.settings())?;
    let color = |hex: &str| {
        model::hex_rgb(hex)
            .map(|(r, g, b)| Color::from_rgb_u8(r, g, b))
            .ok_or(StoreError::Validation)
    };
    panel.set_base(color(&palette.base)?);
    panel.set_ink(color(&palette.text)?);
    panel.set_muted(color(&palette.muted)?);
    panel.set_surface(color(&palette.surface)?);
    panel.set_accent(color(&palette.accent)?);
    panel.set_line(color(&palette.border)?);
    panel.set_rounding(palette.radius.into());
    let view = model::ViewState::from_session(s, key, "");
    panel.set_saved(view.persistence_status.into());
    panel.set_peers(view.sync_stats.into());
    panel.set_ocr(view.image_ocr);
    panel.set_excluded(view.filter_app);
    panel.set_risk(
        format!(
            "Privacy checks passed: {}     ·     MCP revocation triggers: {}",
            s.privacy_probes_passed, s.mcp_revoke_triggers
        )
        .into(),
    );
    panel.set_result(match key {
        "reopen" => "Settings verified against the saved copy".into(),
        "probe" => "Replay, sequence gap and conflict checks passed".into(),
        "privacy" => "Synthetic sensitive inputs rejected".into(),
        "" => "Private test folder".into(),
        _ => "Settings and session state updated".into(),
    });
    Ok(())
}

/// Exercise the same Slint callbacks as the controls, without a production profile or network.
pub(crate) fn run() -> Result<(), Box<dyn std::error::Error>> {
    crate::reader::require_guest()?;
    model::validate_invocation(&std::env::args().skip(1).collect::<Vec<_>>())?;
    let s = Rc::new(RefCell::new(SettingsSession::create(
        GuestStore::open_runner_temp()?,
    )?));
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()?;
    let panel = SettingsPanel::new()?;
    let valid = Rc::new(Cell::new(true));
    let state = s.clone();
    let ok = valid.clone();
    let handle = panel.as_weak();
    panel.on_act(move |key| {
        let Some(ui) = handle.upgrade() else {
            return;
        };
        let mut session = state.borrow_mut();
        if apply(&mut session, &key)
            .and_then(|_| render(&ui, &session, &key))
            .is_err()
        {
            ok.set(false);
            ui.set_result("Update refused".into());
        }
    });
    render(&panel, &s.borrow(), "")?;
    panel.show()?;
    let weak = panel.as_weak();
    Timer::single_shot(Duration::from_millis(450), move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        for key in [
            "light",
            "preset-b",
            "dark",
            "preset-a",
            "filter_app",
            "image_ocr",
            "privacy",
            "probe",
            "peer",
            "queue",
            "save",
            "reopen",
        ] {
            ui.invoke_act(key.into());
        }
        println!("SETTINGS_READY");
        Timer::single_shot(Duration::from_secs(10), || {
            let _ = slint::quit_event_loop();
        });
    });
    slint::run_event_loop_until_quit()?;
    let session = s.borrow();
    if !valid.get()
        || session.mcp_revoke_triggers != 2
        || session.reopens_verified != 1
        || session.saves_verified != 1
        || !panel.get_excluded()
        || panel.get_ocr()
        || panel.get_base() != Color::from_rgb_u8(16, 42, 67)
        || session.journal.pending_count() != 1
        || session.journal.peers() != [model::PEER_A]
    {
        return Err("settings binding check failed".into());
    }
    println!("SETTINGS_PASS {}", model::contract_value(&session));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_controls_round_trip_through_the_store() {
        let root = tempfile::tempdir().unwrap();
        let mut session =
            model::SettingsSession::create(model::GuestStore::create_in(root.path()).unwrap())
                .unwrap();
        let original = session.settings().clone();
        for key in [
            "light",
            "preset-b",
            "dark",
            "preset-a",
            "filter_app",
            "image_ocr",
            "privacy",
            "probe",
            "peer",
            "queue",
            "save",
            "reopen",
        ] {
            apply(&mut session, key).unwrap();
        }
        assert_ne!(&original, session.settings());
        assert_eq!(session.applied_updates, 6);
        assert_eq!(session.journal.pending_count(), 1);
        assert_eq!(session.mcp_revoke_triggers, 2);
        assert_eq!(session.reopens_verified, 1);
        assert!(apply(&mut session, "external-target").is_err());
    }
}
