//! 终端原生存取辅助：`linx debug --ui=tui` 的 raw mode、按键解码与恢复。
//!
//! Windows 通过 `kernel32` 控制台模式（关闭行缓冲/回显，开启 VT 输入）；
//! Unix 通过 `stty raw -echo`。退出（`Drop`）时恢复原状态。

use std::io::Read;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Tab,
    Up,
    Down,
    Left,
    Right,
    Esc,
    CtrlC,
    Unknown,
}

/// 进入 raw mode 的守卫；`Drop` 时恢复控制台/终端状态。
pub struct RawGuard {
    #[cfg(windows)]
    orig: u32,
    #[cfg(windows)]
    orig_out: u32,
    #[cfg(unix)]
    saved: String,
}

pub fn enter_raw() -> Option<RawGuard> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetStdHandle(n_std_handle: u32) -> *mut c_void;
            fn GetConsoleMode(h_console: *mut c_void, mode: *mut u32) -> i32;
            fn SetConsoleMode(h_console: *mut c_void, mode: u32) -> i32;
        }
        unsafe {
            let h = GetStdHandle(0xFFFF_FFF6); // STD_INPUT_HANDLE
            let mut mode: u32 = 0;
            if GetConsoleMode(h, &mut mode) == 0 {
                return None;
            }
            // 关闭 ENABLE_PROCESSED_INPUT(1) / ENABLE_LINE_INPUT(2) / ENABLE_ECHO_INPUT(4)，
            // 开启 ENABLE_VIRTUAL_TERMINAL_INPUT(0x200) 与 ENABLE_EXTENDED_FLAGS(0x80)。
            let raw = (mode & !(0x1 | 0x2 | 0x4)) | 0x200 | 0x80;
            if SetConsoleMode(h, raw) == 0 {
                return None;
            }
            // 输出句柄：开启 ENABLE_VIRTUAL_TERMINAL_PROCESSING(0x4) 以支持清屏/光标定位。
            let ho = GetStdHandle(0xFFFF_FFF5); // STD_OUTPUT_HANDLE
            let mut out_mode: u32 = 0;
            let mut orig_out = 0u32;
            if GetConsoleMode(ho, &mut out_mode) != 0 {
                orig_out = out_mode;
                let _ = SetConsoleMode(ho, out_mode | 0x4);
            }
            Some(RawGuard {
                orig: mode,
                orig_out,
            })
        }
    }
    #[cfg(unix)]
    {
        use std::process::{Command, Stdio};
        let saved = Command::new("stty").arg("-g").output().ok()?;
        if !saved.status.success() {
            return None;
        }
        let saved = String::from_utf8_lossy(&saved.stdout).trim().to_string();
        let st = Command::new("stty")
            .args(["raw", "-echo"])
            .stdin(Stdio::inherit())
            .status()
            .ok()?;
        if !st.success() {
            return None;
        }
        Some(RawGuard { saved })
    }
    #[cfg(not(any(windows, unix)))]
    {
        None
    }
}

impl Drop for RawGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            use std::ffi::c_void;
            #[link(name = "kernel32")]
            extern "system" {
                fn GetStdHandle(n_std_handle: u32) -> *mut c_void;
                fn SetConsoleMode(h_console: *mut c_void, mode: u32) -> i32;
            }
            unsafe {
                let h = GetStdHandle(0xFFFF_FFF6);
                SetConsoleMode(h, self.orig);
                if self.orig_out != 0 {
                    let ho = GetStdHandle(0xFFFF_FFF5);
                    SetConsoleMode(ho, self.orig_out);
                }
            }
        }
        #[cfg(unix)]
        {
            use std::process::Command;
            let _ = Command::new("stty").args([self.saved.as_str()]).status();
        }
    }
}

fn read_byte<R: Read>(r: &mut R) -> Option<u8> {
    let mut b = [0u8; 1];
    match r.read(&mut b) {
        Ok(1) => Some(b[0]),
        _ => None,
    }
}

/// 从字节流读取一个按键（支持方向键 ANSI 序列与 UTF-8 多字节字符）。
pub fn read_key<R: Read>(r: &mut R) -> Option<Key> {
    let b = read_byte(r)?;
    let key = match b {
        3 => Key::CtrlC,
        13 | 10 => Key::Enter,
        127 | 8 => Key::Backspace,
        9 => Key::Tab,
        27 => match read_byte(r) {
            Some(b'[') | Some(b'O') => match read_byte(r) {
                Some(b'A') => Key::Up,
                Some(b'B') => Key::Down,
                Some(b'C') => Key::Right,
                Some(b'D') => Key::Left,
                Some(_) => Key::Unknown,
                None => Key::Esc,
            },
            _ => Key::Esc,
        },
        32..=126 => Key::Char(b as char),
        0xC0..=0xDF => decode_utf8(b, 1, r),
        0xE0..=0xEF => decode_utf8(b, 2, r),
        0xF0..=0xF7 => decode_utf8(b, 3, r),
        _ => Key::Unknown,
    };
    Some(key)
}

fn decode_utf8<R: Read>(first: u8, extra: usize, r: &mut R) -> Key {
    let mut cp = match extra {
        1 => (first & 0x1F) as u32,
        2 => (first & 0x0F) as u32,
        _ => (first & 0x07) as u32,
    };
    for _ in 0..extra {
        let Some(b) = read_byte(r) else {
            return Key::Unknown;
        };
        if b & 0xC0 != 0x80 {
            return Key::Unknown;
        }
        cp = (cp << 6) | (b & 0x3F) as u32;
    }
    match char::from_u32(cp) {
        Some(c) => Key::Char(c),
        None => Key::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn keys(bytes: &[u8]) -> Vec<Key> {
        let mut cur = Cursor::new(bytes.to_vec());
        let mut out = Vec::new();
        while let Some(k) = read_key(&mut cur) {
            out.push(k);
        }
        out
    }

    #[test]
    fn decodes_ascii_controls_and_arrows() {
        assert_eq!(
            keys(b"nq\x03\r\n\x7f\t\x1b[A\x1b[B\x1b[C\x1b[D\x1b"),
            vec![
                Key::Char('n'),
                Key::Char('q'),
                Key::CtrlC,
                Key::Enter,
                Key::Enter,
                Key::Backspace,
                Key::Tab,
                Key::Up,
                Key::Down,
                Key::Right,
                Key::Left,
                Key::Esc,
            ]
        );
    }

    #[test]
    fn decodes_utf8_input() {
        assert_eq!(keys("退".as_bytes()), vec![Key::Char('退')]);
    }
}
