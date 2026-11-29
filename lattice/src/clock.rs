#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
pub(crate) struct Deadline(Instant);

#[cfg(not(target_arch = "wasm32"))]
impl Deadline {
    pub fn start() -> Self {
        Self(Instant::now() + Duration::from_secs(5))
    }

    pub fn extend(&mut self, duration: Duration) {
        self.0 += duration;
    }

    pub fn expired(self) -> bool {
        Instant::now() > self.0
    }
}

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "lattice")]
extern "C" {
    fn monotonic_ms() -> f64;
}

#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
pub(crate) struct Deadline(f64);

#[cfg(target_arch = "wasm32")]
impl Deadline {
    pub fn start() -> Self {
        // The host provides milliseconds from its monotonic performance clock.
        Self(unsafe { monotonic_ms() } + 5_000.0)
    }

    pub fn expired(self) -> bool {
        unsafe { monotonic_ms() > self.0 }
    }
}
