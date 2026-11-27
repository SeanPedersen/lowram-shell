//! Window tracking state from wlr-foreign-toplevel-management.

use smithay_client_toolkit::reexports::protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::ZwlrForeignToplevelHandleV1;

const STATE_MAXIMIZED: u32 = 0;
const STATE_MINIMIZED: u32 = 1;
const STATE_ACTIVATED: u32 = 2;
const STATE_FULLSCREEN: u32 = 3;

pub struct Toplevel {
    pub handle: ZwlrForeignToplevelHandleV1,
    pub app_id: String,
    pub title: String,
    pending_states: Vec<u32>,
    states: Vec<u32>,
    pub done: bool,
}

impl Toplevel {
    pub fn new(handle: ZwlrForeignToplevelHandleV1) -> Self {
        Self { handle, app_id: String::new(), title: String::new(), pending_states: Vec::new(), states: Vec::new(), done: false }
    }

    /// States arrive as a packed array of native-endian u32 values.
    pub fn set_pending_states(&mut self, packed: &[u8]) {
        self.pending_states = packed
            .chunks_exact(4)
            .map(|chunk| u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .collect();
    }

    pub fn commit(&mut self) {
        self.states = self.pending_states.clone();
        self.done = true;
    }

    pub fn is_minimized(&self) -> bool {
        self.states.contains(&STATE_MINIMIZED)
    }

    pub fn is_activated(&self) -> bool {
        self.states.contains(&STATE_ACTIVATED)
    }

    pub fn covers_screen(&self) -> bool {
        let large = self.states.contains(&STATE_MAXIMIZED) || self.states.contains(&STATE_FULLSCREEN);
        self.done && large && !self.is_minimized()
    }
}

pub fn any_covering(toplevels: &[Toplevel]) -> bool {
    toplevels.iter().any(Toplevel::covers_screen)
}
