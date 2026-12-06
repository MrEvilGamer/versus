//! A small in-game frame-rate overlay, copied into the presented image.

use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::{Host, HostList};

const EVERY: Duration = Duration::from_millis(500);
const GLYPH: (u32, u32) = (5, 7);
const CELL: (u32, u32) = (6, 9);
const COLUMNS: u32 = 14;
/// The frame rate, the frame rate with generated frames, and the pipelines
/// being made.
const LINES: u32 = 3;
const RIM: u32 = 3;
const UPLOADS: usize = 4;

#[rustfmt::skip]
const fn glyph(c: u8) -> [u8; 7] {
    match c {
        b'0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        b'1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        b'2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        b'3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        b'4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        b'5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        b'6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        b'7' => [0b11111, 0b00001, 0b00010, 0b00010, 0b00100, 0b00100, 0b00100],
        b'8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        b'9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        b'A' => [0b00100, 0b01010, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001],
        b'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        b'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        b'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        b'G' => [0b01111, 0b10000, 0b10000, 0b10011, 0b10001, 0b10001, 0b01111],
        b'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        b'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        b'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        b'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        b'N' => [0b10001, 0b11001, 0b11001, 0b10101, 0b10011, 0b10011, 0b10001],
        b'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        b'.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        b'/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        b'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        b'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        b'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        b'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        b' ' => [0; 7],
        _ => [0b11111, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11111],
    }
}

/// A frame rate in three columns: one decimal below 1 (`0.3`, not a `0`
/// that reads as a stopped picture), else whole.
fn rate(fps: f64) -> String {
    if fps < 0.95 {
        format!("{:.1}", fps.max(0.0))
    } else {
        format!("{:>3}", fps.round().clamp(0.0, 999.0) as u32)
    }
}

/// The pipelines being made, within the line's columns.
fn making_line(making: u64) -> String {
    format!("MAKING {:>7}", making.min(9_999_999))
}

fn size(scale: u32) -> (u32, u32) {
    (
        (COLUMNS * CELL.0 + 2 * RIM) * scale,
        (LINES * CELL.1 + 2 * RIM) * scale,
    )
}

/// The overlay's scale for a back buffer `height` tall: `VICTORY_FPS_SCALE`
/// (1 to 4) when set, else [`scale_for`].
fn scale(height: u32) -> u32 {
    static ASKED: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    ASKED
        .get_or_init(|| scale_asked(std::env::var("VICTORY_FPS_SCALE").ok().as_deref()))
        .unwrap_or_else(|| scale_for(height))
}

/// One up to 1440p, two from 2160p: at two, the two stacked lines at 1080p
/// and 1440p covered the game's own status bar in the same corner (issue
/// #493; the change as PR #512 proposed it, by kwaadrat).
fn scale_for(height: u32) -> u32 {
    (height / 1080).max(1)
}

/// `VICTORY_FPS_SCALE`'s value, 1 to 4 (a number outside is brought in).
fn scale_asked(value: Option<&str>) -> Option<u32> {
    value?.trim().parse::<u32>().ok().map(|s| s.clamp(1, 4))
}

fn colours(format: DXGI_FORMAT) -> Option<[&'static [u8]; 2]> {
    Some(match format {
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM => [&[0, 0, 0, 0xFF], &[0xFF; 4]],
        DXGI_FORMAT_R10G10B10A2_UNORM => [&[0, 0, 0, 0xC0], &[0xFF; 4]],
        DXGI_FORMAT_R16G16B16A16_FLOAT => [
            &[0, 0, 0, 0, 0, 0, 0, 0x3C],
            &[0, 0x3C, 0, 0x3C, 0, 0x3C, 0, 0x3C],
        ],
        _ => return None,
    })
}

fn painted(lines: &[String], scale: u32, colours: [&[u8]; 2], pitch: usize) -> Vec<u8> {
    let (width, height) = size(scale);
    let pixel_bytes = colours[0].len();
    let mut out = vec![0; pitch * height as usize];
    for y in 0..height / scale {
        let inside_y = y.checked_sub(RIM);
        for x in 0..width / scale {
            let lit = match (x.checked_sub(RIM), inside_y) {
                (Some(x), Some(y))
                    if x % CELL.0 < GLYPH.0 && y % CELL.1 < GLYPH.1 && x / CELL.0 < COLUMNS =>
                {
                    let line = (y / CELL.1) as usize;
                    lines
                        .get(line)
                        .and_then(|text| text.as_bytes().get((x / CELL.0) as usize))
                        .is_some_and(|c| {
                            (glyph(c.to_ascii_uppercase())[(y % CELL.1) as usize]
                                >> (GLYPH.0 - 1 - x % CELL.0))
                                & 1
                                != 0
                        })
                }
                _ => false,
            };
            let color = colours[usize::from(lit)];
            let row = pitch * (y * scale) as usize;
            for sy in 0..scale as usize {
                for sx in 0..scale as usize {
                    let at = row + sy * pitch + ((x * scale) as usize + sx) * pixel_bytes;
                    out[at..at + pixel_bytes].copy_from_slice(color);
                }
            }
        }
    }
    out
}

struct Buffers {
    format: DXGI_FORMAT,
    scale: u32,
    pitch: u32,
    uploads: Vec<(
        windows::Win32::Graphics::Direct3D12::ID3D12Resource,
        *mut u8,
    )>,
    turn: usize,
}

// SAFETY: mapped upload resources are only written while the presenter lock
// is held; each upload slot is reused after several hundred milliseconds.
unsafe impl Send for Buffers {}

impl Buffers {
    fn new(host: &Host, format: DXGI_FORMAT, scale: u32) -> Option<Self> {
        let (width, height) = size(scale);
        let pixel_bytes = colours(format)?[0].len() as u32;
        let pitch = (width * pixel_bytes).next_multiple_of(256);
        let bytes = u64::from(pitch) * u64::from(height);
        let uploads = (0..UPLOADS)
            .map(|_| host.upload_buffer(bytes))
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            format,
            scale,
            pitch,
            uploads,
            turn: 0,
        })
    }

    fn write(&mut self, lines: &[String]) {
        let Some(colours) = colours(self.format) else {
            return;
        };
        let picture = painted(lines, self.scale, colours, self.pitch as usize);
        self.turn = (self.turn + 1) % UPLOADS;
        // SAFETY: this upload slot is not used by the GPU after its rotation.
        unsafe {
            std::ptr::copy_nonoverlapping(
                picture.as_ptr(),
                self.uploads[self.turn].1,
                picture.len(),
            )
        };
    }
}

pub(super) struct Overlay {
    last: Instant,
    frames: u32,
    generated: Option<(u64, Instant)>,
    lines: Vec<String>,
    changed: bool,
    buffers: Option<Buffers>,
    failed: bool,
    /// Buffers of an earlier format or scale, with the draw they were let go
    /// at: lists still in flight may read them, so they go [`RETIRE_AFTER`]
    /// draws later (they were forgotten, four leaked at every change).
    retired: Vec<(u64, Buffers)>,
    draws: u64,
    banner: ProgressBanner,
}

/// Top-center pipeline/shader compilation progress banner (on by default; set
/// `VICTORY_PRECOMPILE_UI=0` to hide).
struct ProgressBanner {
    batch_from: u64,
    last_state: Option<(u64, u64)>,
    buffers: Option<Buffers>,
    retired: Vec<(u64, Buffers)>,
    failed: bool,
}

const BANNER_COLS: u32 = 36;
const BANNER_RIM: u32 = 4;
const BANNER_BAR_H: u32 = 4;
const BANNER_GAP: u32 = 3;

fn banner_size(scale: u32) -> (u32, u32) {
    (
        (BANNER_COLS * CELL.0 + 2 * BANNER_RIM) * scale,
        (CELL.1 + BANNER_GAP + BANNER_BAR_H + 2 * BANNER_RIM) * scale,
    )
}

fn precompile_ui_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_PRECOMPILE_UI").is_none_or(|v| v != "0"))
}

fn banner_pixel(format: DXGI_FORMAT, r: u8, g: u8, b: u8) -> Option<[u8; 8]> {
    let mut out = [0u8; 8];
    match format {
        DXGI_FORMAT_R8G8B8A8_UNORM => {
            out[..4].copy_from_slice(&[r, g, b, 0xFF]);
        }
        DXGI_FORMAT_B8G8R8A8_UNORM => {
            out[..4].copy_from_slice(&[b, g, r, 0xFF]);
        }
        DXGI_FORMAT_R10G10B10A2_UNORM => {
            let v: u32 = (u32::from(r) << 2)
                | ((u32::from(g) << 2) << 10)
                | ((u32::from(b) << 2) << 20)
                | (3 << 30);
            out[..4].copy_from_slice(&v.to_le_bytes());
        }
        DXGI_FORMAT_R16G16B16A16_FLOAT => {
            let f16 = |c: u8| -> [u8; 2] {
                let f = f32::from(c) / 255.0;
                // Simple f32->f16 for [0.0, 1.0]
                if f <= 0.0 {
                    return [0, 0];
                }
                let bits = f.to_bits();
                let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
                let mant = (bits >> 13) & 0x3FF;
                let h = if exp <= 0 { 0u16 } else { ((exp as u16) << 10) | (mant as u16) };
                h.to_le_bytes()
            };
            out[0..2].copy_from_slice(&f16(r));
            out[2..4].copy_from_slice(&f16(g));
            out[4..6].copy_from_slice(&f16(b));
            out[6..8].copy_from_slice(&0x3C00u16.to_le_bytes());
        }
        _ => return None,
    }
    Some(out)
}

fn paint_banner(made: u64, total: u64, scale: u32, format: DXGI_FORMAT, pitch: usize) -> Option<Vec<u8>> {
    let pixel_bytes = colours(format)?[0].len();
    let bg = banner_pixel(format, 14, 17, 24)?;
    let border = banner_pixel(format, 58, 70, 92)?;
    let text_col = banner_pixel(format, 245, 248, 255)?;
    let track = banner_pixel(format, 38, 46, 62)?;
    let fill = banner_pixel(format, 120, 170, 255)?;

    let (width, height) = banner_size(scale);
    let logical_w = width / scale;
    let logical_h = height / scale;
    let count = format!("{made} / {total}");
    let title = "COMPILING PIPELINES";
    let pad = (BANNER_COLS as usize).saturating_sub(title.len() + count.len());
    let line = format!("{title}{:pad$}{count}", "");

    let bar_x0 = BANNER_RIM;
    let bar_x1 = logical_w - BANNER_RIM;
    let bar_w = bar_x1.saturating_sub(bar_x0);
    let bar_y0 = BANNER_RIM + CELL.1 + BANNER_GAP;
    let bar_y1 = bar_y0 + BANNER_BAR_H;
    let filled_w = if total == 0 {
        bar_w
    } else {
        ((made.min(total) * u64::from(bar_w)) / total) as u32
    };

    let mut out = vec![0u8; pitch * height as usize];
    for y in 0..logical_h {
        for x in 0..logical_w {
            let color = if x == 0 || y == 0 || x + 1 == logical_w || y + 1 == logical_h {
                &border[..pixel_bytes]
            } else if y >= bar_y0 && y < bar_y1 && x >= bar_x0 && x < bar_x1 {
                if x - bar_x0 < filled_w {
                    &fill[..pixel_bytes]
                } else {
                    &track[..pixel_bytes]
                }
            } else {
                let lit = match (x.checked_sub(BANNER_RIM), y.checked_sub(BANNER_RIM)) {
                    (Some(gx), Some(gy))
                        if gx % CELL.0 < GLYPH.0 && gy < GLYPH.1 && gx / CELL.0 < BANNER_COLS =>
                    {
                        line.as_bytes()
                            .get((gx / CELL.0) as usize)
                            .is_some_and(|c| {
                                (glyph(c.to_ascii_uppercase())[gy as usize]
                                    >> (GLYPH.0 - 1 - gx % CELL.0))
                                    & 1
                                    != 0
                            })
                    }
                    _ => false,
                };
                if lit { &text_col[..pixel_bytes] } else { &bg[..pixel_bytes] }
            };
            let row = pitch * (y * scale) as usize;
            for sy in 0..scale as usize {
                for sx in 0..scale as usize {
                    let at = row + sy * pitch + ((x * scale) as usize + sx) * pixel_bytes;
                    out[at..at + pixel_bytes].copy_from_slice(color);
                }
            }
        }
    }
    Some(out)
}

impl ProgressBanner {
    fn new() -> Self {
        Self {
            batch_from: 0,
            last_state: None,
            buffers: None,
            retired: Vec::new(),
            failed: false,
        }
    }

    fn draw(
        &mut self,
        host: &Host,
        list: &HostList,
        back: &windows::Win32::Graphics::Direct3D12::ID3D12Resource,
        (width, height): (u32, u32),
        format: DXGI_FORMAT,
        draws: u64,
    ) {
        if self.failed || !precompile_ui_on() {
            return;
        }
        self.retired.retain(|(at, _)| draws < at + RETIRE_AFTER);
        #[cfg(windows)]
        let (made_total, waiting) = (crate::pipeline::made(), crate::pipeline::making());
        #[cfg(not(windows))]
        let (made_total, waiting) = (0u64, 0u64);
        if waiting == 0 {
            self.batch_from = made_total;
            self.last_state = None;
            return;
        }
        let made = made_total.saturating_sub(self.batch_from);
        let total = made + waiting;
        // Avoid single-shader flicker during normal gameplay.
        if total < 4 && self.last_state.is_none() {
            return;
        }
        let scale = scale(height);
        let (bw, bh) = banner_size(scale);
        if self.buffers.as_ref().is_none_or(|b| (b.format, b.scale) != (format, scale)) {
            if let Some(old) = self.buffers.take() {
                self.retired.push((draws, old));
            }
            let Some(pixel_bytes) = colours(format).map(|c| c[0].len() as u32) else {
                self.failed = true;
                return;
            };
            let pitch = (bw * pixel_bytes).next_multiple_of(256);
            let bytes = u64::from(pitch) * u64::from(bh);
            let Some(uploads) = (0..UPLOADS).map(|_| host.upload_buffer(bytes)).collect::<Option<Vec<_>>>() else {
                self.failed = true;
                return;
            };
            self.buffers = Some(Buffers { format, scale, pitch, uploads, turn: 0 });
            self.last_state = None;
        }
        let Some(buffers) = &mut self.buffers else {
            return;
        };
        if self.last_state != Some((made, total)) {
            if let Some(picture) = paint_banner(made, total, scale, format, buffers.pitch as usize) {
                buffers.turn = (buffers.turn + 1) % UPLOADS;
                // SAFETY: this upload slot is not used by the GPU after its rotation.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        picture.as_ptr(),
                        buffers.uploads[buffers.turn].1,
                        picture.len(),
                    );
                }
                self.last_state = Some((made, total));
            }
        }
        let from = D3D12_TEXTURE_COPY_LOCATION {
            pResource: unsafe { std::mem::transmute_copy(&buffers.uploads[buffers.turn].0) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: format,
                        Width: bw,
                        Height: bh,
                        Depth: 1,
                        RowPitch: buffers.pitch,
                    },
                },
            },
        };
        let to = D3D12_TEXTURE_COPY_LOCATION {
            pResource: unsafe { std::mem::transmute_copy(back) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        let part = D3D12_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: bw.min(width),
            bottom: bh.min(height),
            back: 1,
        };
        let x = width.saturating_sub(bw) / 2;
        let y = (8 * scale).min(height.saturating_sub(bh));
        unsafe {
            list.list.CopyTextureRegion(&to, x, y, 0, &from, Some(&part));
        }
    }
}

/// Draws after which buffers of an earlier format or scale are let go: more
/// than the presents that can be in flight.
const RETIRE_AFTER: u64 = 16;

/// The counter is shown with the launcher's "Frame-rate counter" row
/// (`VICTORY_FPS_OVERLAY=1`) or its "Statistics on screen" row
/// (`VICTORY_PANEL=1`); off by default, so nothing is drawn over the picture
/// unasked.
fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_FPS_OVERLAY") || crate::switch::on("VICTORY_PANEL"))
}

impl Overlay {
    pub(super) fn new() -> Self {
        Self {
            last: Instant::now(),
            frames: 0,
            generated: None,
            lines: vec!["NATIVE   0 FPS".to_owned()],
            changed: true,
            buffers: None,
            failed: false,
            retired: Vec::new(),
            draws: 0,
            banner: ProgressBanner::new(),
        }
    }

    pub(super) fn frame(&mut self, generated_total: Option<u64>) {
        if !on() {
            return;
        }
        self.frames += 1;
        let now = Instant::now();
        if let Some(total) = generated_total {
            self.generated.get_or_insert((total, now));
        } else {
            self.generated = None;
        }
        let elapsed = now - self.last;
        if elapsed < EVERY {
            return;
        }
        let native_fps = f64::from(self.frames) / elapsed.as_secs_f64();
        let generated_fps = generated_total.and_then(|total| {
            self.generated.replace((total, now)).map(|(before, at)| {
                (total.saturating_sub(before) as f64) / (now - at).as_secs_f64()
            })
        });
        self.lines.clear();
        self.lines.push(format!("NATIVE {} FPS", rate(native_fps)));
        if let Some(generated_fps) = generated_fps {
            self.lines.push(format!("FG {} FPS", rate(native_fps + generated_fps)));
        }
        // While pipelines are made, a frame rate near 0 says why.
        #[cfg(windows)]
        let making = crate::pipeline::making();
        #[cfg(not(windows))]
        let making = 0;
        if making > 0 {
            self.lines.push(making_line(making));
        }
        self.changed = true;
        self.frames = 0;
        self.last = now;
    }

    pub(super) fn draw(
        &mut self,
        host: &Host,
        list: &HostList,
        back: &windows::Win32::Graphics::Direct3D12::ID3D12Resource,
        (width, height): (u32, u32),
        format: DXGI_FORMAT,
    ) {
        self.draws += 1;
        let now = self.draws;
        self.banner.draw(host, list, back, (width, height), format, now);
        if self.failed || !on() {
            return;
        }
        self.retired.retain(|(at, _)| now < at + RETIRE_AFTER);
        let scale = scale(height);
        if self
            .buffers
            .as_ref()
            .is_none_or(|b| (b.format, b.scale) != (format, scale))
        {
            if let Some(buffers) = self.buffers.take() {
                self.retired.push((self.draws, buffers));
            }
            if colours(format).is_none() {
                tracing::warn!(format = format.0, "the FPS counter cannot draw into this display format: not shown");
                self.failed = true;
                return;
            }
            self.buffers = Buffers::new(host, format, scale);
            if self.buffers.is_none() {
                tracing::warn!(format = format.0, "could not allocate the FPS counter's upload buffers: not shown");
                self.failed = true;
                return;
            }
            self.changed = true;
        }
        let Some(buffers) = &mut self.buffers else {
            return;
        };
        if self.changed {
            buffers.write(&self.lines);
            self.changed = false;
        }
        let (overlay_width, _) = size(scale);
        let overlay_height = (2 * RIM + self.lines.len() as u32 * CELL.1) * scale;
        let from = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: the location borrows the upload resource; its owner
            // remains in `buffers` for the whole submission.
            pResource: unsafe { std::mem::transmute_copy(&buffers.uploads[buffers.turn].0) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: format,
                        Width: overlay_width,
                        Height: size(scale).1,
                        Depth: 1,
                        RowPitch: buffers.pitch,
                    },
                },
            },
        };
        let to = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: `back` remains owned by the caller through submission.
            pResource: unsafe { std::mem::transmute_copy(back) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: 0,
            },
        };
        let part = D3D12_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: overlay_width.min(width),
            bottom: overlay_height.min(height),
            back: 1,
        };
        // The statistics panel takes the top left corner: with it shown the
        // counter goes to the top right (it drew over the panel's lines).
        let x = if super::panel::shown_now() { width.saturating_sub(overlay_width) } else { 0 };
        // SAFETY: the upload buffer holds a correctly pitched footprint and
        // the destination is in COPY_DEST for this presentation.
        unsafe {
            list.list
                .CopyTextureRegion(&to, x, 0, 0, &from, Some(&part))
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fps_overlay_text_fits_its_box_and_uses_supported_glyphs() {
        assert_eq!(rate(0.34), "0.3");
        assert_eq!(rate(0.0), "0.0");
        assert_eq!(rate(1.2), "  1");
        assert_eq!(rate(60.4), " 60");
        assert_eq!(rate(5000.0), "999");
        let low = format!("NATIVE {} FPS", rate(0.4));
        let making = making_line(123_456_789);
        for line in ["NATIVE 999 FPS", "FG 999 FPS", low.as_str(), making.as_str()] {
            assert!(line.len() <= COLUMNS as usize, "{line}");
            assert!(
                line.bytes()
                    .all(|c| c == b' ' || !glyph(c).iter().all(|row| *row == 0))
            );
        }
        let lines = ["NATIVE 999 FPS".to_owned(), "FG 999 FPS".to_owned()];
        let (width, height) = size(1);
        // Small beside the game's own corner up to 1440p.
        assert_eq!([720, 1080, 1440, 2160, 4320].map(scale_for), [1, 1, 1, 2, 4]);
        assert_eq!(scale_asked(Some(" 3 ")), Some(3));
        assert_eq!(scale_asked(Some("0")), Some(1));
        assert_eq!(scale_asked(Some("9")), Some(4));
        assert_eq!(scale_asked(Some("big")), None);
        assert_eq!(scale_asked(None), None);
        assert_eq!(
            painted(
                &lines,
                1,
                colours(DXGI_FORMAT_R8G8B8A8_UNORM).unwrap(),
                width as usize * 4
            )
            .len(),
            width as usize * height as usize * 4
        );
    }
}
