//! Host scheduling policy with shared raster workers.
pub use craft_nurbs::raster_parallel::{for_each_band, for_each_band_pair, set_usable_cores, workers};
use std::sync::atomic::{AtomicI32, Ordering};
static OVERRIDE: AtomicI32 = AtomicI32::new(-1);
pub fn set_default_threads(n: Option<u16>) {
    OVERRIDE.store(n.map_or(-1, i32::from), Ordering::Relaxed);
    craft_nurbs::raster_parallel::set_default_threads(n.or_else(product_threads));
}
fn product_threads() -> Option<u16> {
    std::env::var_os("VECTORCRAFT_RENDER_THREADS").map(|_| std::env::var("VECTORCRAFT_RENDER_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(0))
}
pub fn default_threads() -> u16 {
    if cfg!(target_arch = "wasm32") {
        return 0;
    }
    let n = OVERRIDE.load(Ordering::Relaxed);
    if n >= 0 {
        return n.min(64) as u16;
    }
    product_threads().unwrap_or_else(craft_nurbs::raster_parallel::default_threads)
}

pub(crate) fn sync_shared_policy() {
    let n = OVERRIDE.load(Ordering::Relaxed);
    craft_nurbs::raster_parallel::set_default_threads(if n >= 0 { Some(n.min(64) as u16) } else { product_threads() });
}
