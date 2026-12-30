//! Mouse events, in the form programs like vim and htop ask for.

use alacritty_terminal::term::TermMode;
use smithay_client_toolkit::seat::keyboard::Modifiers;

pub const RELEASED: u8 = 3; // no button, for motion
pub const WHEEL_UP: u8 = 64;
pub const WHEEL_DOWN: u8 = 65;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Press,
    Release,
    Motion,
}

/// `button`: 0 left, 1 middle, 2 right, or a constant above. Cells are counted from 0.
pub fn encode(button: u8, kind: Kind, (column, line): (usize, usize), m: Modifiers, mode: TermMode) -> Option<Vec<u8>> {
    let mods = 4 * m.shift as u8 + 8 * m.alt as u8 + 16 * m.ctrl as u8;
    let code = button + mods + if kind == Kind::Motion { 32 } else { 0 };
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if kind == Kind::Release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{};{}{end}", column + 1, line + 1).into_bytes());
    }
    // the old form has a byte for each, and can't say which button was let go
    let byte = |v: usize| u8::try_from(v + 33).ok();
    let code = if kind == Kind::Release { RELEASED + mods } else { code };
    if mode.contains(TermMode::UTF8_MOUSE) {
        // DECSET 1005 extends the coordinates to two UTF-8 bytes.
        if column > 2014 || line > 2014 {
            return None;
        }
        let coord = |n: usize| char::from_u32(n as u32 + 33);
        return Some(format!("\x1b[M{}{}{}", char::from(32 + code), coord(column)?, coord(line)?).into_bytes());
    }
    Some(vec![0x1b, b'[', b'M', 32 + code, byte(column)?, byte(line)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes() {
        let (none, sgr) = (Modifiers::default(), TermMode::SGR_MOUSE);
        let utf = TermMode::UTF8_MOUSE;
        assert_eq!(encode(0, Kind::Press, (95, 2014), none, utf).unwrap(), b"\x1b[M \xc2\x80\xdf\xbf");
        assert!(encode(0, Kind::Press, (2015, 0), none, utf).is_none());
        let ctrl = Modifiers { ctrl: true, ..none };
        let s = |b: Option<Vec<u8>>| String::from_utf8(b.unwrap()).unwrap();
        assert_eq!(s(encode(0, Kind::Press, (0, 4), none, sgr)), "\x1b[<0;1;5M");
        assert_eq!(s(encode(2, Kind::Release, (300, 4), none, sgr)), "\x1b[<2;301;5m");
        assert_eq!(s(encode(0, Kind::Motion, (0, 0), ctrl, sgr)), "\x1b[<48;1;1M");
        assert_eq!(s(encode(0, Kind::Press, (0, 0), none, TermMode::NONE)), "\x1b[M !!");
        assert_eq!(s(encode(0, Kind::Release, (0, 0), none, TermMode::NONE)), "\x1b[M#!!");
        assert_eq!(encode(0, Kind::Press, (300, 0), none, TermMode::NONE), None);
    }
}
