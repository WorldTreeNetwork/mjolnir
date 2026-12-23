//! When a signed head may move. A release is never rewritten.

pub const DAY: u64 = 86_400;
/// D20 keeps frequent builds under the retention cap.
pub const RETAIN: u64 = 30 * DAY;
/// Long enough that a weekly renewal still has the alert window left.
pub const HEAD_LIFETIME: u64 = 90 * DAY;
/// D20: alert when fewer than 30 days remain. This client only reports it.
pub const ALERT_WINDOW: u64 = 30 * DAY;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadMove {
    /// This name has no head yet.
    First,
    /// The published head names a release with a smaller build number.
    Advance { current_build: u64 },
    /// This build is older or the same. Keep the release. Do not move `latest`.
    Stale { current_build: u64 },
}

/// CI rule from D20. A signed rollback is a different command and never
/// comes from this function.
pub fn decide_head(current_build: Option<u64>, new_build: u64) -> Result<HeadMove, &'static str> {
    if new_build == 0 {
        return Err("build number must be the workflow run number, at least 1");
    }
    Ok(match current_build {
        None => HeadMove::First,
        Some(current) if current < new_build => HeadMove::Advance {
            current_build: current,
        },
        Some(current) => HeadMove::Stale {
            current_build: current,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_build_does_not_advance() {
        assert_eq!(decide_head(None, 4).unwrap(), HeadMove::First);
        assert_eq!(
            decide_head(Some(3), 4).unwrap(),
            HeadMove::Advance { current_build: 3 }
        );
        assert_eq!(
            decide_head(Some(9), 4).unwrap(),
            HeadMove::Stale { current_build: 9 }
        );
        assert_eq!(
            decide_head(Some(4), 4).unwrap(),
            HeadMove::Stale { current_build: 4 }
        );
        assert!(decide_head(None, 0).is_err());
    }
}
