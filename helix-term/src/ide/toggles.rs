//! Two settings ph keeps for itself, readable by the extension through the socket.

use std::sync::atomic::{AtomicBool, Ordering};

static INLINE_EDIT: AtomicBool = AtomicBool::new(false);
static REVIEW: AtomicBool = AtomicBool::new(true);

#[allow(dead_code)] // read by the extension through the socket
pub fn inline_edit() -> bool {
    INLINE_EDIT.load(Ordering::Relaxed)
}

pub fn toggle_inline_edit() -> bool {
    INLINE_EDIT.fetch_xor(true, Ordering::Relaxed) ^ true
}

#[allow(dead_code)] // read by the extension through the socket
pub fn review() -> bool {
    REVIEW.load(Ordering::Relaxed)
}

pub fn toggle_review() -> bool {
    REVIEW.fetch_xor(true, Ordering::Relaxed) ^ true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_flip() {
        let a = toggle_inline_edit();
        let b = toggle_inline_edit();
        assert_eq!(a, !b);
        let a = toggle_review();
        let b = toggle_review();
        assert_eq!(a, !b);
    }
}
