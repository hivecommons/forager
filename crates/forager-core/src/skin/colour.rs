//! Plain colours, and how well one can be read on another.

/// A colour, without transparency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

pub const BLACK: Rgb = Rgb(0, 0, 0);
pub const WHITE: Rgb = Rgb(255, 255, 255);

/// How many steps [`Rgb::readable_on`] takes from a colour to black or white.
const STEPS: u8 = 50;

impl Rgb {
    /// Read `#rgb` or `#rrggbb`. Anything else is not a plain colour.
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let part = |from: usize, len: usize| u8::from_str_radix(&digits[from..from + len], 16).ok();
        match digits.len() {
            3 => Some(Rgb(part(0, 1)? * 17, part(1, 1)? * 17, part(2, 1)? * 17)),
            6 => Some(Rgb(part(0, 2)?, part(2, 2)?, part(4, 2)?)),
            _ => None,
        }
    }

    pub fn css(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }

    /// This colour with `share` (0 to 1) of `other` in it.
    pub fn mixed(self, other: Rgb, share: f64) -> Rgb {
        let mix = |a: u8, b: u8| (f64::from(a) * (1.0 - share) + f64::from(b) * share).round() as u8;
        Rgb(mix(self.0, other.0), mix(self.1, other.1), mix(self.2, other.2))
    }

    /// The relative luminance of WCAG 2.
    fn luminance(self) -> f64 {
        let channel = |value: u8| {
            let value = f64::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(self.0) + 0.7152 * channel(self.1) + 0.0722 * channel(self.2)
    }

    /// The contrast of WCAG 2 between two colours, from 1 to 21.
    pub fn contrast(self, other: Rgb) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// The lowest contrast of this colour on any of `backgrounds`.
    pub fn lowest_on(self, backgrounds: &[Rgb]) -> f64 {
        let on = backgrounds.iter().map(|background| self.contrast(*background));
        on.fold(21.0, f64::min)
    }

    /// This colour, moved as little as needed towards black or white to have
    /// the contrast `least` on all of `backgrounds`. None when even black and
    /// white have not.
    pub fn readable_on(self, backgrounds: &[Rgb], least: f64) -> Option<Rgb> {
        (0..=STEPS).find_map(|step| {
            let share = f64::from(step) / f64::from(STEPS);
            [WHITE, BLACK]
                .map(|end| self.mixed(end, share))
                .into_iter()
                .find(|colour| colour.lowest_on(backgrounds) >= least)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_colour_is_read() {
        assert_eq!(Rgb::parse("#0fA"), Some(Rgb(0, 255, 170)));
        assert_eq!(Rgb::parse("#f4c75f"), Some(Rgb(244, 199, 95)));
        for text in [
            "", "#", "red", "#12", "#12345", "#1234567", "#12345678", "#gggggg", "#+1+1+1",
            "#é12", "var(--text)", "url(x)", "#fff;", " #fff", "rgb(0 0 0)", "transparent",
        ] {
            assert_eq!(Rgb::parse(text), None, "{text}");
        }
    }

    #[test]
    fn contrast_is_that_of_wcag() {
        assert!((WHITE.contrast(BLACK) - 21.0).abs() < 0.01);
        assert!((WHITE.contrast(WHITE) - 1.0).abs() < 0.01);
        // The value the design document has for this pair.
        let brown = Rgb::parse("#9a5f0b").unwrap();
        assert!((brown.contrast(WHITE) - 5.23).abs() < 0.01);
    }

    #[test]
    fn a_colour_that_can_be_read_stays_and_a_faint_one_moves() {
        let dark = [Rgb::parse("#2e3440").unwrap(), Rgb::parse("#434c5e").unwrap()];
        let good = Rgb::parse("#eceff4").unwrap();
        assert_eq!(good.readable_on(&dark, 4.5), Some(good));
        // Nord's blue for links.
        let faint = Rgb::parse("#5e81ac").unwrap();
        let moved = faint.readable_on(&dark, 4.5).unwrap();
        assert!(faint.lowest_on(&dark) < 4.5 && moved.lowest_on(&dark) >= 4.5);
        assert!(moved != WHITE, "it keeps some of its own colour");
    }

    #[test]
    fn nothing_can_be_read_on_black_grey_and_white_at_once() {
        assert_eq!(WHITE.readable_on(&[BLACK, Rgb(119, 119, 119), WHITE], 4.5), None);
    }
}
