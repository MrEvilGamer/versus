//! Live graphics sync & external UI launcher (`F8` opens `versus-graphics.exe`
//! next to the current executable). Watches `%LOCALAPPDATA%\victory\live_graphics.ini`
//! for timestamp changes (~8 Hz) and applies every setting on the next frame.

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F8};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use crate::ambient;

const POLL_EVERY: Duration = Duration::from_millis(120);

fn focused() -> bool {
    let mut process = 0;
    // SAFETY: plain Win32 query with valid out-pointer.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
    process == std::process::id()
}

fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("victory").join("live_graphics.ini"))
}

fn launch_ui() {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent() else { return };
    let ui = dir.join("versus-graphics.exe");
    if ui.is_file() {
        let _ = Command::new(ui).spawn();
    }
}

fn apply_ini(text: &str) {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else { continue };
        let key = key.trim();
        let val = val.trim();
        match key {
            "ambient" => {
                if let Ok(v) = val.parse::<f32>() {
                    ambient::set_live_ambient(v);
                }
            }
            "specular" => {
                if let Ok(v) = val.parse::<f32>() {
                    ambient::set_live_specular(v);
                }
            }
            "once" => {
                ambient::set_live_once(val == "1" || val.eq_ignore_ascii_case("true"));
            }
            "air" => {
                if let Ok(v) = val.parse::<f32>() {
                    ambient::set_live_air(v);
                }
            }
            "shade" => {
                if let Ok(v) = val.parse::<f32>() {
                    ambient::set_live_shade(v);
                }
            }
            "filter" => {
                if let Ok(v) = val.parse::<u32>() {
                    ambient::set_live_filter(v);
                }
            }
            "floor" => {
                if let Ok(v) = val.parse::<f32>() {
                    ambient::set_live_floor(v);
                }
            }
            "mip_bias" => {
                crate::mip_bias::set(val);
            }
            "alpha" => {
                if let Ok(v) = val.parse::<f32>() {
                    ambient::set_live_alpha(v);
                }
            }
            "sharpen" => {
                crate::sharpen::set(val);
            }
            "sharpener" => {
                crate::sharpen::set_sharpener(val);
            }
            "reflex" => {
                crate::streamline::set_reflex_live(val);
            }
            _ => {}
        }
    }
}

pub(super) struct Dial {
    k_toggle: bool,
    last_poll: Instant,
    last_mtime: Option<SystemTime>,
    path: Option<PathBuf>,
}

impl Dial {
    pub(super) fn new() -> Self {
        Self {
            k_toggle: false,
            last_poll: Instant::now() - POLL_EVERY,
            last_mtime: None,
            path: config_path(),
        }
    }

    pub(super) fn frame(&mut self) {
        if focused() {
            // SAFETY: plain Win32 key state query.
            let down = unsafe { GetAsyncKeyState(i32::from(VK_F8)) } < 0;
            if down && !self.k_toggle {
                launch_ui();
            }
            self.k_toggle = down;
        }
        let now = Instant::now();
        if now - self.last_poll < POLL_EVERY {
            return;
        }
        self.last_poll = now;
        let Some(path) = &self.path else { return };
        let Ok(meta) = std::fs::metadata(path) else { return };
        let Ok(mtime) = meta.modified() else { return };
        if self.last_mtime == Some(mtime) {
            return;
        }
        self.last_mtime = Some(mtime);
        if let Ok(text) = std::fs::read_to_string(path) {
            apply_ini(&text);
        }
    }
}
