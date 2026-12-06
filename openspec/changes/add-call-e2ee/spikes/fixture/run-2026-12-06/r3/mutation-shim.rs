// MUTATION SHIM ONLY: the 1dd7e54e implementation lacks these names; they add no behaviour.
pub use std::time::Instant;
pub const INTERRUPTED: &str = "owner dropped while its close was still draining; the resumed drain did not join";
impl TaskScope {
    pub fn joined(&self) -> bool { lock(&self.node).closed && self.live_tasks() == 0 }
    pub fn drains_resumed(&self) -> u64 { 0 }
    pub fn set_drop_bound(&mut self, _b: Duration) {}
}
