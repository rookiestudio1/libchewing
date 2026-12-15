//! 端點失效時暫停查詢，避免每次按鍵都白白等待。

use std::time::{Duration, Instant};

use log::warn;

/// 連續失敗幾次後開始暫停。
const MAX_FAILURES: u32 = 3;
const FIRST_PAUSE: Duration = Duration::from_secs(30);
const MAX_PAUSE: Duration = Duration::from_secs(600);

/// 斷路器。
#[derive(Debug)]
pub(crate) struct Breaker {
    failures: u32,
    /// 目前的暫停長度與結束時間。
    pause: Option<(Duration, Instant)>,
}

impl Breaker {
    pub(crate) fn new() -> Breaker {
        Breaker {
            failures: 0,
            pause: None,
        }
    }

    /// 現在是否可以查詢。
    pub(crate) fn allow(&self, now: Instant) -> bool {
        self.pause.is_none_or(|(_, until)| now >= until)
    }

    pub(crate) fn success(&mut self) {
        *self = Breaker::new();
    }

    /// 記錄失敗。`hard` 代表端點拒絕或已經改版，重試也不會成功，直接暫停。
    pub(crate) fn failure(&mut self, now: Instant, hard: bool) {
        self.failures += 1;
        let pause = match self.pause {
            Some((last, _)) => (last * 2).min(MAX_PAUSE),
            None if hard || self.failures >= MAX_FAILURES => FIRST_PAUSE,
            None => return,
        };
        warn!("cloud conversion paused for {pause:?}");
        self.pause = Some((pause, now + pause));
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::Breaker;

    const SEC: Duration = Duration::from_secs(1);

    #[test]
    fn opens_after_three_soft_failures() {
        let (mut breaker, now) = (Breaker::new(), Instant::now());
        for _ in 0..2 {
            breaker.failure(now, false);
            assert!(breaker.allow(now));
        }
        breaker.failure(now, false);
        assert!(!breaker.allow(now));
        assert!(!breaker.allow(now + 29 * SEC));
        assert!(breaker.allow(now + 31 * SEC));
    }

    #[test]
    fn opens_immediately_on_hard_failure() {
        let (mut breaker, now) = (Breaker::new(), Instant::now());
        breaker.failure(now, true);
        assert!(!breaker.allow(now + 29 * SEC));
        assert!(breaker.allow(now + 31 * SEC));
    }

    #[test]
    fn doubles_up_to_ten_minutes() {
        let (mut breaker, mut now) = (Breaker::new(), Instant::now());
        for expected in [30, 60, 120, 240, 480, 600, 600] {
            breaker.failure(now, expected == 30);
            assert!(!breaker.allow(now + (expected - 1) * SEC), "{expected}");
            now += (expected + 1) * SEC;
            assert!(breaker.allow(now), "{expected}");
        }
    }

    #[test]
    fn success_resets_everything() {
        let (mut breaker, now) = (Breaker::new(), Instant::now());
        breaker.failure(now, true);
        breaker.failure(now, true);
        breaker.success();
        assert!(breaker.allow(now));
        breaker.failure(now, false);
        breaker.failure(now, false);
        assert!(breaker.allow(now), "次數應重新計算");
        breaker.failure(now, false);
        assert!(breaker.allow(now + 31 * SEC), "暫停時間應重新計算");
    }
}
