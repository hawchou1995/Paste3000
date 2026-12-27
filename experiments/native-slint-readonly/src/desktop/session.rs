/// Only a fresh, focused activation may consume its original target.
pub(super) struct Session<T> {
    pub(super) selected: Option<String>,
    pub(super) target: Option<T>,
    pub(super) offset: i64,
    pub(super) epoch: u64,
    pub(super) revision: u64,
    preedit: bool,
}

impl<T> Default for Session<T> {
    fn default() -> Self {
        Self {
            selected: None,
            target: None,
            offset: 0,
            epoch: 0,
            revision: 0,
            preedit: false,
        }
    }
}

impl<T> Session<T> {
    pub(super) fn toggle(&mut self) -> u64 {
        self.epoch = self.epoch.wrapping_add(1);
        self.epoch
    }

    /// Publish before registering the listener. A failed opt-in retires this generation.
    pub(super) fn change_capture(&mut self, stamp: &std::sync::atomic::AtomicU64,
        register: impl FnOnce(bool) -> Result<(), String>) -> Result<(), String> {
        use std::sync::atomic::Ordering;
        let enable = !self.accepts(self.epoch);
        stamp.store(self.toggle(), Ordering::Release);
        if let Err(error) = register(enable) {
            if enable { stamp.store(self.toggle(), Ordering::Release); }
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn accepts(&self, epoch: u64) -> bool {
        self.epoch == epoch && epoch % 2 == 1
    }

    pub(super) fn wake(&mut self, target: Option<T>) {
        self.revision = self.revision.wrapping_add(1);
        self.target = target;
        self.selected = None;
        self.preedit = false;
    }

    /// Losing focus or hiding the panel cancels any pending selection/target.
    /// The revision is intentionally kept so the panel's own hide for a
    /// confirmed paste does not cancel that in-flight paste.
    pub(super) fn blur(&mut self) {
        self.target = None;
        self.selected = None;
        self.preedit = false;
    }

    /// An explicit cancel also invalidates any paste timer started earlier.
    pub(super) fn cancel(&mut self) {
        self.blur();
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn preedit(&self) -> bool {
        self.preedit
    }

    /// IME composition text must never become a row selection or paste input.
    pub(super) fn set_preedit(&mut self, active: bool) {
        self.preedit = active;
        if active {
            self.selected = None;
        }
    }

    pub(super) fn select(&mut self, id: &str, visible: &[&str]) {
        if self.preedit {
            self.selected = None;
            return;
        }
        self.selected = (!id.is_empty() && visible.contains(&id)).then(|| id.to_owned());
    }

    pub(super) fn navigate(&mut self, offset: i64) {
        self.offset = offset.clamp(0, 20_000);
        self.selected = None;
    }

    pub(super) fn take_paste(&mut self, focused: bool) -> Option<(T, String)> {
        if !focused {
            self.target = None;
            self.selected = None;
            return None;
        }
        if self.preedit {
            return None;
        }
        let target = self.target.take()?;
        let selected = self.selected.take()?;
        Some((target, selected))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listener_sees_live_generation_before_first_callback() {
        use std::sync::atomic::{AtomicU64,Ordering};
        let stamp=AtomicU64::new(0);
        let mut state=Session::<u8>::default();
        let mut at_start=0;
        state.change_capture(&stamp, |on| { assert!(on); at_start=stamp.load(Ordering::Acquire); Ok(()) }).unwrap();
        assert!(state.accepts(at_start));
        state.change_capture(&stamp, |on| { assert!(!on); Ok(()) }).unwrap();
        assert!(!state.accepts(at_start));
        assert!(state.change_capture(&stamp, |_| Err("no listener".into())).is_err());
        assert!(!state.accepts(stamp.load(Ordering::Acquire)));
    }

    #[test]
    fn capture_only_accepts_the_current_opt_in_epoch() {
        let mut state = Session::<u8>::default();
        assert!(!state.accepts(0));
        let first = state.toggle();
        assert!(state.accepts(first));
        state.toggle();
        assert!(!state.accepts(first));
        let next = state.toggle();
        assert!(!state.accepts(first));
        assert!(state.accepts(next));
    }

    #[test]
    fn focus_loss_or_second_use_invalidates_paste() {
        let mut state = Session::default();
        state.wake(Some(1));
        state.select("a", &["a"]);
        state.blur();
        assert!(state.take_paste(true).is_none());
        state.wake(Some(2));
        state.select("a", &["a"]);
        assert!(state.take_paste(false).is_none());
        assert!(state.take_paste(true).is_none());
        state.wake(Some(3));
        state.select("a", &["a"]);
        assert_eq!(state.take_paste(true), Some((3, "a".into())));
        assert!(state.take_paste(true).is_none());
    }

    #[test]
    fn preedit_cannot_consume_a_preexisting_selected_row() {
        let mut state = Session::default();
        state.wake(Some(9));
        state.select("a", &["a"]);
        state.set_preedit(true);
        // A preedit event can race with a stale renderer selection.
        state.selected=Some("a".into());
        assert!(state.take_paste(true).is_none());
        assert_eq!(state.target,Some(9));
        assert_eq!(state.selected.as_deref(),Some("a"));
    }

    #[test]
    fn selection_is_limited_to_visible_rows_and_cleared_on_navigation() {
        let mut state = Session::<u8>::default();
        state.wake(None);
        state.select("hidden", &["shown"]);
        assert!(state.selected.is_none());
        state.select("shown", &["shown"]);
        assert_eq!(state.selected.as_deref(), Some("shown"));
        state.navigate(20);
        assert_eq!(state.offset, 20);
        assert!(state.selected.is_none());
        state.navigate(-20);
        assert_eq!(state.offset, 0);
    }

    #[test]
    fn preedit_blocks_selection_and_paste_without_consuming_target() {
        let mut state = Session::default();
        state.wake(Some(9));
        state.set_preedit(true);
        assert!(state.preedit());
        state.select("a", &["a"]);
        assert!(state.selected.is_none());
        assert!(state.take_paste(true).is_none());
        assert!(state.target.is_some());
        state.set_preedit(false);
        state.select("a", &["a"]);
        assert_eq!(state.take_paste(true), Some((9, "a".into())));
    }

    #[test]
    fn wake_and_cancel_invalidate_pending_paste_revision_but_blur_does_not() {
        let mut state = Session::default();
        state.wake(Some(1));
        state.select("a", &["a"]);
        let first = state.revision;
        assert_eq!(state.take_paste(true), Some((1, "a".into())));
        state.wake(Some(2));
        assert_ne!(state.revision, first);
        state.select("a", &["a"]);
        let second = state.revision;
        state.blur();
        assert_eq!(state.revision, second);
        state.cancel();
        assert_ne!(state.revision, second);
        assert!(state.selected.is_none());
        assert!(state.target.is_none());
        assert!(state.take_paste(true).is_none());
    }

    #[test]
    fn blur_clears_selection_as_well_as_target() {
        let mut state = Session::default();
        state.wake(Some(1));
        state.select("a", &["a"]);
        state.blur();
        assert!(state.selected.is_none());
        assert!(state.target.is_none());
        assert!(state.take_paste(true).is_none());
    }

    #[test]
    fn unfocused_paste_does_not_leave_selection_behind() {
        let mut state = Session::default();
        state.wake(Some(1));
        state.select("a", &["a"]);
        assert!(state.take_paste(false).is_none());
        assert!(state.selected.is_none());
        assert!(state.target.is_none());
    }
}
