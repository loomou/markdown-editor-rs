//! Opt-in loader diagnostics for the existing `bench-support` feature.
//! Nested stages are inclusive and must not be added together.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::Instant;

#[derive(Default)]
struct Timings {
    totals: BTreeMap<&'static str, f64>,
}

thread_local! {
    static ACTIVE: RefCell<Option<Timings>> = const { RefCell::new(None) };
}

pub fn begin() {
    ACTIVE.with(|active| {
        *active.borrow_mut() = Some(Timings::default());
    });
}

pub fn take() -> BTreeMap<&'static str, f64> {
    ACTIVE.with(|active| active.borrow_mut().take().unwrap_or_default().totals)
}

pub(crate) struct Span {
    stage: &'static str,
    started: Option<Instant>,
}

impl Span {
    pub(crate) fn new(stage: &'static str) -> Self {
        let enabled = ACTIVE.with(|active| active.borrow().is_some());
        Self {
            stage,
            started: enabled.then(Instant::now),
        }
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some(started) = self.started {
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            ACTIVE.with(|active| {
                if let Some(timings) = active.borrow_mut().as_mut() {
                    *timings.totals.entry(self.stage).or_default() += elapsed;
                }
            });
        }
    }
}
