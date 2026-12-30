//! Colors, and going between their notations.

pub type Rgb = [u8; 3];

pub fn rgba(c: Rgb, a: f32) -> [f32; 4] {
    [
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
        a,
    ]
}

pub fn hex(s: &str) -> Option<Rgb> {
    let h = s
        .strip_prefix('#')
        .filter(|h| h.len() == 6 && h.is_ascii())?;
    let n = u32::from_str_radix(h, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| (a[i] as f32 * (1.0 - t) + b[i] as f32 * t).round() as u8)
}

pub fn to_hls(c: Rgb) -> (f32, f32, f32) {
    let [r, g, b] = c.map(|v| v as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((max + min) / 2.0, max - min);
    if d == 0.0 {
        return (0.0, l, 0.0);
    }
    let s = if l <= 0.5 {
        d / (max + min)
    } else {
        d / (2.0 - max - min)
    };
    let h = if r == max {
        (g - b) / d
    } else if g == max {
        2.0 + (b - r) / d
    } else {
        4.0 + (r - g) / d
    };
    ((h / 6.0).rem_euclid(1.0), l, s)
}

pub fn from_hls(h: f32, l: f32, s: f32) -> Rgb {
    let q = if l <= 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    [h + 1.0 / 3.0, h, h - 1.0 / 3.0].map(|t| {
        let t = t.rem_euclid(1.0);
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v * 255.0).round() as u8
    })
}

/// Black or white, whichever stands out more on `c` (WCAG contrast), as the shell does it.
pub fn readable_on(c: Rgb) -> Rgb {
    let [r, g, b] = c.map(|v| {
        let v = v as f32 / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if 1.05 / (l + 0.05) >= (l + 0.05) / 0.05 {
        [255; 3]
    } else {
        [0; 3]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hls_round_trips() {
        for c in [[137, 123, 255], [8, 8, 13], [255, 107, 107]] {
            let (h, l, s) = to_hls(c);
            assert_eq!(from_hls(h, l, s), c);
        }
    }

    #[test]
    fn text_on_accents_is_readable() {
        assert_eq!(readable_on([255, 230, 80]), [0; 3]);
        assert_eq!(readable_on([60, 20, 140]), [255; 3]);
    }
}
