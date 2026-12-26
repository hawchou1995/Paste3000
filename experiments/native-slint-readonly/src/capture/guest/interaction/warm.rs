//! Initialize the software renderer's glyph and layout caches without mapping a window.
use super::{panel_handle, CapturePanel, ComponentHandle, IsWindowVisible, Result};

fn check_hidden(visible: bool, editor_focused: bool) -> Result<()> {
    if visible || !editor_focused { return Err("invalid hidden-window state".into()); }
    Ok(())
}

/// Called only by the Startup transition. The pixel buffer stays in memory and
/// is dropped before the first key is sent. All work is charged to readyMs.
pub(super) fn warm_hidden_once(panel: &CapturePanel, focused: impl Fn() -> bool) -> Result<()> {
    let window = panel.window();
    let handle = panel_handle(panel)?;
    let visible = || window.is_visible() || unsafe { IsWindowVisible(handle) != 0 };
    check_hidden(visible(), focused())?;
    window.set_size(slint::LogicalSize::new(430., 342.));
    let frame = window.take_snapshot()?;
    if frame.width() == 0 || frame.height() == 0 { return Err("empty offscreen frame".into()); }
    drop(frame);
    check_hidden(visible(), focused())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requires_hidden_window_and_unchanged_editor_focus() {
        assert!(check_hidden(false,true).is_ok());
        assert!(check_hidden(false,false).is_err());
        assert!(check_hidden(true,true).is_err());
        assert!(check_hidden(true,false).is_err());
    }
}
