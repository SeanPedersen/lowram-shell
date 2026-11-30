//! Pure notification state: the stack (newest first), expiry deadlines and timeout policy.
//! Deadlines start only once a notification becomes visible, so queued ones never expire unseen.

use gfx::Pixmap;
use std::time::{Duration, Instant};

pub const MAX_VISIBLE: usize = 4;
/// From this many notifications on, a footer offers "Clear all".
pub const FOOTER_MIN_COUNT: usize = 3;
pub const DEFAULT_ACTION: &str = "default";

const LOW_TIMEOUT: Duration = Duration::from_secs(4);
const NORMAL_TIMEOUT: Duration = Duration::from_secs(6);
const ACTIONS_TIMEOUT: Duration = Duration::from_secs(10);
const SPEC_DEFAULT_TIMEOUT: i32 = -1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Urgency {
    Low,
    Normal,
    Critical,
}

impl Urgency {
    pub fn from_byte(level: u8) -> Self {
        match level {
            0 => Self::Low,
            2 => Self::Critical,
            _ => Self::Normal,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub key: String,
    pub label: String,
}

pub struct Icon {
    pub pixmap: Pixmap,
    /// Photos/avatars get rounded corners; app icons keep their own shape.
    pub is_image: bool,
}

pub struct Notification {
    pub id: u32,
    pub app_name: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<Action>,
    pub urgency: Urgency,
    pub resident: bool,
    pub icon: Option<Icon>,
    pub expire_after: Option<Duration>,
    deadline: Option<Instant>,
}

impl Notification {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: u32,
        app_name: String,
        summary: String,
        body: String,
        actions: Vec<Action>,
        urgency: Urgency,
        resident: bool,
        icon: Option<Icon>,
        timeout_ms: i32,
    ) -> Self {
        let expire_after = expire_after(timeout_ms, urgency, !actions.is_empty());
        Self { id, app_name, summary, body, actions, urgency, resident, icon, expire_after, deadline: None }
    }

    /// Actions shown as buttons (the default action is the card click itself).
    pub fn button_actions(&self) -> impl Iterator<Item = (usize, &Action)> {
        self.actions.iter().enumerate().filter(|(_, action)| action.key != DEFAULT_ACTION)
    }
}

/// `expire_timeout` of the spec: -1 = server default, 0 = never, otherwise milliseconds.
pub fn expire_after(timeout_ms: i32, urgency: Urgency, has_actions: bool) -> Option<Duration> {
    if timeout_ms > 0 {
        return Some(Duration::from_millis(timeout_ms as u64));
    }
    if timeout_ms != SPEC_DEFAULT_TIMEOUT && timeout_ms != i32::MIN {
        return None;
    }
    match urgency {
        Urgency::Critical => None,
        Urgency::Low => Some(LOW_TIMEOUT),
        Urgency::Normal if has_actions => Some(ACTIONS_TIMEOUT),
        Urgency::Normal => Some(NORMAL_TIMEOUT),
    }
}

#[derive(Default)]
pub struct Stack {
    items: Vec<Notification>,
}

impl Stack {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn get(&self, id: u32) -> Option<&Notification> {
        self.items.iter().find(|n| n.id == id)
    }

    /// A replacement keeps its place in the stack and restarts its timeout.
    pub fn upsert(&mut self, notification: Notification) {
        match self.items.iter().position(|n| n.id == notification.id) {
            Some(index) => self.items[index] = notification,
            None => self.items.insert(0, notification),
        }
    }

    pub fn remove(&mut self, id: u32) -> Option<Notification> {
        let index = self.items.iter().position(|n| n.id == id)?;
        Some(self.items.remove(index))
    }

    pub fn clear(&mut self) -> Vec<u32> {
        self.items.drain(..).map(|n| n.id).collect()
    }

    pub fn visible(&self) -> &[Notification] {
        &self.items[..self.items.len().min(MAX_VISIBLE)]
    }

    pub fn hidden_count(&self) -> usize {
        self.items.len().saturating_sub(MAX_VISIBLE)
    }

    pub fn start_timers(&mut self, now: Instant) {
        let visible = self.items.len().min(MAX_VISIBLE);
        for n in &mut self.items[..visible] {
            if n.deadline.is_none() {
                n.deadline = n.expire_after.map(|after| now + after);
            }
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.items.iter().filter_map(|n| n.deadline).min()
    }

    pub fn take_expired(&mut self, now: Instant) -> Vec<u32> {
        let expired: Vec<u32> = self.items.iter().filter(|n| n.deadline.is_some_and(|d| d <= now)).map(|n| n.id).collect();
        self.items.retain(|n| !expired.contains(&n.id));
        expired
    }

    /// After hovering, every running timeout gets at least until `until`.
    pub fn defer_deadlines(&mut self, until: Instant) {
        for deadline in self.items.iter_mut().filter_map(|n| n.deadline.as_mut()) {
            *deadline = (*deadline).max(until);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u32, timeout_ms: i32) -> Notification {
        Notification::new(id, "app".into(), "s".into(), String::new(), Vec::new(), Urgency::Normal, false, None, timeout_ms)
    }

    #[test]
    fn timeout_policy() {
        assert_eq!(expire_after(-1, Urgency::Normal, false), Some(NORMAL_TIMEOUT));
        assert_eq!(expire_after(-1, Urgency::Normal, true), Some(ACTIONS_TIMEOUT));
        assert_eq!(expire_after(-1, Urgency::Critical, false), None);
        assert_eq!(expire_after(0, Urgency::Low, false), None);
        assert_eq!(expire_after(1500, Urgency::Critical, false), Some(Duration::from_millis(1500)));
    }

    #[test]
    fn newest_first_and_replace_in_place() {
        let mut stack = Stack::default();
        stack.upsert(note(1, -1));
        stack.upsert(note(2, -1));
        stack.upsert(note(1, -1));
        let ids: Vec<u32> = stack.visible().iter().map(|n| n.id).collect();
        assert_eq!(ids, [2, 1]);
    }

    #[test]
    fn only_visible_notifications_expire() {
        let mut stack = Stack::default();
        for id in 1..=(MAX_VISIBLE as u32 + 1) {
            stack.upsert(note(id, 1000));
        }
        let now = Instant::now();
        stack.start_timers(now);
        let expired = stack.take_expired(now + Duration::from_secs(2));
        assert_eq!(expired.len(), MAX_VISIBLE);
        assert_eq!(stack.visible()[0].id, 1);
        assert!(stack.next_deadline().is_none());
    }

    #[test]
    fn hover_defers_expiry() {
        let mut stack = Stack::default();
        stack.upsert(note(1, 1000));
        let now = Instant::now();
        stack.start_timers(now);
        stack.defer_deadlines(now + Duration::from_secs(5));
        assert!(stack.take_expired(now + Duration::from_secs(2)).is_empty());
    }
}
