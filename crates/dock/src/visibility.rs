//! Dock visibility state machine (intellihide + hover reveal), free of Wayland.
//!
//! Autohide: the dock stays shown only while no window is open (or all are minimized). Otherwise
//! only a hover on the bottom-edge strip reveals it; it hides again shortly after the pointer
//! leaves, or at once after a click on the dock focused a window.

#[derive(Default)]
pub struct Visibility {
    covered: bool,
    revealed: bool,
    pointer_inside_dock: bool,
}

impl Visibility {
    pub fn dock_visible(&self) -> bool {
        !self.covered || self.revealed
    }

    pub fn set_covered(&mut self, covered: bool) {
        if covered != self.covered {
            self.revealed = false;
        }
        self.covered = covered;
    }

    pub fn reveal(&mut self) {
        self.revealed = true;
    }

    /// Hides a revealed dock right away (the pointer may still be on it).
    pub fn dismiss(&mut self) {
        self.revealed = false;
        self.pointer_inside_dock = false;
    }

    pub fn pointer_entered_dock(&mut self) {
        self.pointer_inside_dock = true;
    }

    pub fn pointer_left_dock(&mut self) {
        self.pointer_inside_dock = false;
    }

    pub fn dock_hidden(&mut self) {
        self.pointer_inside_dock = false;
    }

    /// Called when the grace period after leaving (or revealing) ends.
    pub fn hide_if_pointer_away(&mut self) {
        if self.covered && !self.pointer_inside_dock {
            self.revealed = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_until_covered_then_revealed_by_hover() {
        let mut state = Visibility::default();
        assert!(state.dock_visible());
        state.set_covered(true);
        assert!(!state.dock_visible());
        state.reveal();
        assert!(state.dock_visible());
        state.pointer_entered_dock();
        state.hide_if_pointer_away();
        assert!(state.dock_visible());
        state.pointer_left_dock();
        state.hide_if_pointer_away();
        assert!(!state.dock_visible());
    }

    #[test]
    fn dismiss_hides_revealed_dock_even_with_pointer_on_it() {
        let mut state = Visibility::default();
        state.set_covered(true);
        state.reveal();
        state.pointer_entered_dock();
        state.dismiss();
        assert!(!state.dock_visible());
    }

    #[test]
    fn uncovering_shows_dock_again() {
        let mut state = Visibility::default();
        state.set_covered(true);
        state.reveal();
        state.set_covered(false);
        assert!(state.dock_visible());
    }
}
