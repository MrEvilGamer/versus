//! `VICTORY_MIP_BIAS`: a texture LOD bias added to the samplers the title makes
//! (`off`, `auto`, `auto-soft`, or a float offset like `-1.5`).
//!
//! - `auto`: NVIDIA's DLSS recommendation (`log2(render/display) - 1.0`) while
//!   DLSS is active.
//! - `auto-soft`: `log2(render/display)` (softer, less shimmer).
//! - `<float>`: explicit offset added to the title's own bias and clamped to
//!   the D3D12 range.
//!
//! Live: updated via `set()` from `live_graphics.ini` (`F8` Versus Settings).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;

const SWITCH: &str = "VICTORY_MIP_BIAS";
const MAX_OFFSET: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Off,
    Auto,
    AutoSoft,
    Offset(f32),
}

pub(crate) fn parse(value: &str) -> Mode {
    let value = value.trim();
    if value.eq_ignore_ascii_case("auto") {
        return Mode::Auto;
    }
    if value.eq_ignore_ascii_case("auto-soft") || value.eq_ignore_ascii_case("autosoft") {
        return Mode::AutoSoft;
    }
    match value.parse::<f32>() {
        Ok(v) if v.is_finite() => Mode::Offset(v.clamp(-MAX_OFFSET, MAX_OFFSET)),
        _ => Mode::Off,
    }
}

fn pack(mode: Mode) -> u64 {
    match mode {
        Mode::Off => 0,
        Mode::Auto => 1 << 32,
        Mode::AutoSoft => 2 << 32,
        Mode::Offset(v) => 3 << 32 | u64::from(v.to_bits()),
    }
}

fn unpack(word: u64) -> Mode {
    match word >> 32 {
        1 => Mode::Auto,
        2 => Mode::AutoSoft,
        3 => Mode::Offset(f32::from_bits(word as u32)),
        _ => Mode::Off,
    }
}

fn cell() -> &'static AtomicU64 {
    static CELL: OnceLock<AtomicU64> = OnceLock::new();
    CELL.get_or_init(|| AtomicU64::new(pack(std::env::var(SWITCH).map_or(Mode::Off, |v| parse(&v)))))
}

pub(crate) fn set(value: &str) {
    let new = parse(value);
    if unpack(cell().swap(pack(new), Relaxed)) != new {
        tracing::info!("VICTORY_MIP_BIAS updated live: {new:?}");
    }
}

fn dlss_ratio() -> Option<f32> {
    if !crate::switch::on("VICTORY_DLSS") {
        return None;
    }
    let name = std::env::var("VICTORY_DLSS_MODE").unwrap_or_else(|_| "performance".into());
    crate::streamline::plan::Mode::from_name(&name).map(|m| m.scale())
}

fn offset(mode: Mode) -> f32 {
    let v = match mode {
        Mode::Off => 0.0,
        Mode::Auto => dlss_ratio().map_or(0.0, |r| r.log2() - 1.0),
        Mode::AutoSoft => dlss_ratio().map_or(0.0, f32::log2),
        Mode::Offset(v) => v,
    };
    if v.is_finite() { v } else { 0.0 }
}

/// Applies the configured texture LOD bias to a newly constructed host sampler,
/// skipping comparison, min/max reduction, flat-LOD, and point-filtered samplers.
pub(crate) fn apply(desc: &mut D3D12_SAMPLER_DESC) {
    let mode = unpack(cell().load(Relaxed));
    if mode == Mode::Off {
        return;
    }
    let delta = offset(mode);
    if delta == 0.0 {
        return;
    }
    // Skip comparison / min / max reduction samplers (bits 7..=8 != 0).
    let filter = desc.Filter.0 as u32;
    if (filter >> 7) != 0 {
        return;
    }
    // Skip flat-LOD samplers (no mip range).
    if desc.MinLOD >= desc.MaxLOD {
        return;
    }
    // Skip pure point samplers (min=point, mag=point, not anisotropic).
    let aniso = (filter & 0x40) != 0;
    let linear_min = (filter & 0x10) != 0;
    let linear_mag = (filter & 0x04) != 0;
    if !aniso && !linear_min && !linear_mag {
        return;
    }
    desc.MipLODBias = (desc.MipLODBias + delta).clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX);
}
