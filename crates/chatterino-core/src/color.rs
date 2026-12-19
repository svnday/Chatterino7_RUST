//! Username colors, ported from Chatterino.
//!
//! - `TWITCH_USERNAME_COLORS` (`providers/twitch/TwitchCommon.cpp`)
//! - `getRandomColor` (`util/Helpers.cpp`)
//! - `Theme::normalizeColor` (`singletons/Theme.cpp`)

use std::f64::consts::PI;

use crate::Rgb;

/// Twitch's username colors, as Chatterino lists them.
pub const TWITCH_USERNAME_COLORS: [Rgb; 15] = [
    [255, 0, 0],     // Red
    [0, 0, 255],     // Blue
    [0, 255, 0],     // Green
    [178, 34, 34],   // FireBrick
    [255, 127, 80],  // Coral
    [154, 205, 50],  // YellowGreen
    [255, 69, 0],    // OrangeRed
    [46, 139, 87],   // SeaGreen
    [218, 165, 32],  // GoldenRod
    [210, 105, 30],  // Chocolate
    [95, 158, 160],  // CadetBlue
    [30, 144, 255],  // DodgerBlue
    [255, 105, 180], // HotPink
    [138, 43, 226],  // BlueViolet
    [0, 255, 127],   // SpringGreen
];

/// `MessageBuilder::usernameColor_`'s starting value: the name color of a
/// user with no color and no user ID.
pub const DEFAULT_NAME_COLOR: Rgb = [153, 153, 153];

/// `getRandomColor`: a color for a user who never picked one, from their
/// numeric user ID.
pub fn random_color(user_id: &str) -> Rgb {
    let seed: i32 = user_id.parse().unwrap_or_else(|_| {
        // Not a number: Chatterino sums each character's digit value, which
        // is -1 for anything that isn't a digit.
        user_id
            .chars()
            .map(|c| c.to_digit(10).map_or(-1, |d| d as i32))
            .fold(0i32, i32::wrapping_add)
    });
    // In C++ the int is converted to an unsigned size_t before `%`.
    let index = (i64::from(seed) as u64) % TWITCH_USERNAME_COLORS.len() as u64;
    TWITCH_USERNAME_COLORS[index as usize]
}

static LIGHT_THEME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the current theme is light (`getTheme()->isLightTheme()`), for
/// colors normalized as messages are built.
pub fn light_theme() -> bool {
    LIGHT_THEME.load(std::sync::atomic::Ordering::Relaxed)
}

/// Called when the theme changes.
pub fn set_light_theme(light: bool) {
    LIGHT_THEME.store(light, std::sync::atomic::Ordering::Relaxed);
}

static COLORIZE_NICKNAMES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// `colorizeNicknames`: users without a color get one picked from their
/// user ID, for messages built from now on.
pub fn colorize_nicknames() -> bool {
    COLORIZE_NICKNAMES.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_colorize_nicknames(on: bool) {
    COLORIZE_NICKNAMES.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// `Theme::normalizeColor`: keeps names readable against the theme's
/// background. On a dark theme, dark colors are raised to 50% lightness
/// and blues and purples get lighter still; a light theme mirrors that.
pub fn normalize(rgb: Rgb, light_theme: bool) -> Rgb {
    let (hue, s, mut l) = to_hsl(rgb);
    let Some(h) = hue else {
        // Qt reports no hue (-1) for grays, so only the first rule applies.
        let l = if light_theme { l.min(0.5) } else { l.max(0.5) };
        return from_hsl(0.0, s, l);
    };
    if light_theme {
        if l > 0.5 {
            l = 0.5;
        }
        if l > 0.4 && h > 0.1 && h < 0.33333 {
            l -= ((h - 0.1) / (0.3333 - 0.1) * PI).sin() * s * 0.4;
        }
    } else {
        if l < 0.5 {
            l = 0.5;
        }
        if l < 0.6 && h > 0.54444 && h < 0.83333 {
            l += ((h - 0.54444) / (0.8333 - 0.54444) * PI).sin() * s * 0.4;
        }
    }
    from_hsl(h, s, l)
}

/// Hue (0..1, `None` for grays), saturation and lightness, like Qt's
/// `hueF`, `saturationF` and `lightnessF`.
fn to_hsl([r, g, b]: Rgb) -> (Option<f64>, f64, f64) {
    let (r, g, b) = (
        f64::from(r) / 255.0,
        f64::from(g) / 255.0,
        f64::from(b) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if max == min {
        return (None, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (Some(h / 6.0), s, l)
}

fn from_hsl(h: f64, s: f64, l: f64) -> Rgb {
    let l = l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h6 = (h * 6.0).rem_euclid(6.0);
    let x = c * (1.0 - (h6 % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h6 as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to_byte = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [to_byte(r), to_byte(g), to_byte(b)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_color_uses_the_user_id() {
        // 22484632 % 15 == 7 (SeaGreen).
        assert_eq!(random_color("22484632"), [46, 139, 87]);
        assert_eq!(random_color("15"), TWITCH_USERNAME_COLORS[0]);
        // Not a number: "1a2" sums to 1 - 1 + 2 = 2.
        assert_eq!(random_color("1a2"), TWITCH_USERNAME_COLORS[2]);
        // "a" sums to -1, which wraps to 2^64 - 1 before `%`.
        assert_eq!(
            random_color("a"),
            TWITCH_USERNAME_COLORS[(u64::MAX % 15) as usize]
        );
    }

    #[test]
    fn bright_colors_are_kept_on_dark() {
        assert_eq!(normalize([255, 105, 180], false), [255, 105, 180]);
        assert_eq!(normalize([0, 255, 127], false), [0, 255, 127]);
    }

    #[test]
    fn dark_colors_reach_half_lightness() {
        // FireBrick (hue 0) only gets the first rule.
        let (_, _, l) = to_hsl(normalize([178, 34, 34], false));
        assert!((l - 0.5).abs() < 0.01, "{l}");
        assert_eq!(normalize([0, 0, 0], false), [128, 128, 128]);
    }

    #[test]
    fn blues_get_lighter_on_dark() {
        let (_, _, l) = to_hsl(normalize([0, 0, 255], false));
        let expected = 0.5 + ((2.0 / 3.0 - 0.54444) / (0.8333 - 0.54444) * PI).sin() * 0.4;
        assert!((l - expected).abs() < 0.01, "{l} vs {expected}");
    }

    #[test]
    fn light_theme_darkens() {
        let (_, _, l) = to_hsl(normalize([255, 200, 200], true));
        assert!(l <= 0.5 + 0.01, "{l}");
    }

    #[test]
    fn hsl_round_trips() {
        for rgb in [[255, 0, 0], [30, 144, 255], [46, 139, 87], [128, 128, 128]] {
            let (h, s, l) = to_hsl(rgb);
            let back = from_hsl(h.unwrap_or(0.0), s, l);
            for i in 0..3 {
                assert!(
                    (i32::from(back[i]) - i32::from(rgb[i])).abs() <= 1,
                    "{rgb:?} -> {back:?}"
                );
            }
        }
    }
}
