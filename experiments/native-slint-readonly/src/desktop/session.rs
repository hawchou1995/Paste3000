/// Only a fresh, focused activation may consume its original target.
pub(super) struct Session<T> {
    pub(super) selected: Option<String>,
    pub(super) target: Option<T>,
    pub(super) offset: i64,
    pub(super) epoch: u64,
}

impl<T> Default for Session<T> {
    fn default() -> Self {
        Self { selected: None, target: None, offset: 0, epoch: 0 }
    }
}

impl<T> Session<T> {
    pub(super) fn toggle(&mut self) -> u64 {
        self.epoch = self.epoch.wrapping_add(1);
        self.epoch
    }

    pub(super) fn accepts(&self, epoch: u64) -> bool {
        self.epoch == epoch && epoch % 2 == 1
    }

    pub(super) fn wake(&mut self, target: Option<T>) {
        self.target = target;
        self.selected = None;
    }

    pub(super) fn blur(&mut self) {
        self.target = None;
    }

    pub(super) fn select(&mut self, id: &str, visible: &[&str]) {
        self.selected = (!id.is_empty() && visible.contains(&id)).then(|| id.to_owned());
    }

    pub(super) fn navigate(&mut self, offset: i64) {
        self.offset = offset.clamp(0, 20_000);
        self.selected = None;
    }

    pub(super) fn take_paste(&mut self, focused: bool) -> Option<(T, String)> {
        let target = self.target.take()?;
        if !focused { return None; }
        Some((target, self.selected.take()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
