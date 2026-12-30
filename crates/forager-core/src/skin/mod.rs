//! The skin Forager wears: the colours, the font and the corners of a hive's
//! skin, as a stylesheet of Forager's own.
//!
//! What a hive sends is not trusted. Only the values named in [`VALUES`] are
//! read, each only when it is a plain colour, font name or size, and the
//! stylesheet is written from what was read, never from the hive's text. A
//! hive can therefore not hide, move or restyle a part of Forager.
//!
//! A hive's own pages may show text that is too faint. Forager's may not, so
//! every colour is moved towards black or white until it can be read on all
//! the backgrounds it is used on ([`Look::of`]).

mod colour;
mod wearing;

pub use wearing::Wearing;

use colour::Rgb;
use std::collections::HashMap;
use std::fmt::Write;

/// The saved choice that means Forager's own look, whatever the hive wears.
pub const NORMAL: &str = "normal";
/// The choice that means the skin of the hive Forager works for. It is the
/// default, and saved as no choice. No skin is named this, so that every
/// built-in one can be chosen and kept.
pub const OF_THE_HIVE: &str = "of-the-hive";

/// The skins that can be chosen for every hive: the name a hive has for it,
/// the name shown, and its values.
pub const BUILT_IN: &[(&str, &str, &str)] = &[
    ("cyberpunk", "Cyberpunk", include_str!("themes/cyberpunk.css")),
    ("deep-sea", "Deep Sea", include_str!("themes/deep-sea.css")),
    (
        "dungeons-and-dragons",
        "Dungeons & Dragons",
        include_str!("themes/dungeons-and-dragons.css"),
    ),
    ("hive", "Hive", include_str!("themes/hive.css")),
    ("hive-light", "Hive Light", include_str!("themes/hive-light.css")),
    ("nord", "Nord", include_str!("themes/nord.css")),
    ("sandstone", "Sandstone", include_str!("themes/sandstone.css")),
    ("solarized-dark", "Solarized Dark", include_str!("themes/solarized-dark.css")),
    ("star-trek", "Star Trek", include_str!("themes/star-trek.css")),
    ("star-wars", "Star Wars", include_str!("themes/star-wars.css")),
    ("terminal", "Terminal", include_str!("themes/terminal.css")),
];

/// The values read from a hive's skin. A colour that is not in this list, and
/// anything else in the hive's stylesheet, has no effect.
const VALUES: [&str; 13] = [
    "surface-0", "surface-1", "surface-2", "surface-3", "line-subtle", "line-strong", "text",
    "text-muted", "brand", "status-ok", "status-warn", "status-error", "status-info",
];
/// The largest stylesheet that is read. A hive's own is about 7 KB, and may
/// have 32 KB of free CSS and a picture after the part that is read.
pub const MOST_BYTES: usize = 1024 * 1024;

/// The least contrast of text, and of a line, an icon or a fill that says
/// something, as in docs/design/app-window.md.
const TEXT: f64 = 4.5;
const SHAPE: f64 = 3.0;

/// The largest corner of a card and of a button or field, in pixels.
const MOST_CARD_CORNER: u16 = 28;
const MOST_CONTROL_CORNER: u16 = 18;

/// What Forager takes from a skin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skin {
    dark: Look,
    light: Look,
    font: Option<String>,
    card_corner: Option<u16>,
    control_corner: Option<u16>,
}

/// The colours of one scheme: Forager's names for them, and the colours.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Look(Vec<(&'static str, Rgb)>);

impl Skin {
    /// Read the skin in a hive's stylesheet. None when it has none that can be
    /// used: not every colour in both schemes, or colours on which nothing can
    /// be read.
    pub fn read(stylesheet: &str) -> Option<Self> {
        let dark = block(stylesheet, ":root")?;
        let light = block(stylesheet, "body.light-mode")?;
        Some(Self {
            dark: Look::of(&dark, true)?,
            light: Look::of(&light, false)?,
            font: dark.get("font-ui").and_then(|text| font(text)),
            card_corner: dark.get("r-lg").and_then(|text| corner(text, MOST_CARD_CORNER)),
            control_corner: dark.get("r").and_then(|text| corner(text, MOST_CONTROL_CORNER)),
        })
    }

    /// The built-in skin that a hive calls `name`.
    pub fn built_in(name: &str) -> Option<Self> {
        let (_, _, stylesheet) = BUILT_IN.iter().find(|(known, _, _)| *known == name)?;
        Self::read(stylesheet)
    }

    /// The stylesheet that puts this skin over the values in `ui/app.css`.
    pub fn stylesheet(&self) -> String {
        let mut css = String::from(":root {\n");
        if let Some(font) = &self.font {
            let _ = writeln!(css, "  --font-ui: {font};");
        }
        if let Some(corner) = self.card_corner {
            let _ = writeln!(css, "  --radius-card: {corner}px;");
        }
        if let Some(corner) = self.control_corner {
            let _ = writeln!(css, "  --radius-control: {corner}px;");
        }
        self.light.write(&mut css, "  ");
        css.push_str("}\n@media (prefers-color-scheme: dark) {\n  :root {\n");
        self.dark.write(&mut css, "    ");
        css.push_str("  }\n}\n");
        css
    }
}

impl Look {
    /// Forager's colours from a hive's `values`, each one readable where
    /// Forager uses it. None when a value is missing or is not a plain colour,
    /// or when something cannot be made readable.
    fn of(values: &HashMap<&str, &str>, dark: bool) -> Option<Self> {
        let colours: Vec<Rgb> = VALUES
            .iter()
            .map(|name| values.get(name).and_then(|text| Rgb::parse(text)))
            .collect::<Option<_>>()?;
        let [page, sidebar, card, raised, line, strong_line, text, muted, brand, ok, warn, error, info] =
            colours[..]
        else {
            return None;
        };
        let tint = |colour: Rgb| card.mixed(colour, if dark { 0.14 } else { 0.1 });
        let (ok_tint, warn_tint, error_tint, info_tint) =
            (tint(ok), tint(warn), tint(error), tint(info));
        let (field, current) = if dark { (page, raised) } else { (card, card) };
        // Every background that text or a control can be on.
        let all = [
            page, sidebar, card, raised, field, current, ok_tint, warn_tint, error_tint, info_tint,
        ];
        let words = |colour: Rgb| colour.readable_on(&all, TEXT);
        // A state is written on its own tint only, and a link not on what is
        // under the pointer, so they keep more of the skin's own colour.
        let state = |colour: Rgb, tint: Rgb| {
            colour.readable_on(&[page, sidebar, card, field, tint], TEXT)
        };
        let links = [page, sidebar, card, field, info_tint, warn_tint, error_tint];
        let shape = |colour: Rgb| colour.readable_on(&all, SHAPE);
        // What is on a filled button or switch: the page's colour, when it can
        // be seen there.
        let on = |fill: Rgb, least: f64| {
            let choices = [page, colour::WHITE, colour::BLACK];
            choices.into_iter().find(|colour| colour.contrast(fill) >= least)
        };
        let primary = shape(brand)?;
        let on_primary = on(primary, TEXT)?;
        // Away from its text, so that the text stays readable.
        let away = if on_primary.contrast(colour::BLACK) > on_primary.contrast(colour::WHITE) {
            colour::BLACK
        } else {
            colour::WHITE
        };
        let fill = info.readable_on(&[&all[..], &[line]].concat(), SHAPE)?;
        let (text, muted, link) = (words(text)?, words(muted)?, info.readable_on(&links, TEXT)?);
        let (ok, error) = (state(ok, ok_tint)?, state(error, error_tint)?);
        // The marker of the reserve and a full bar are on the bar's own track.
        let warn = state(state(warn, warn_tint)?.readable_on(&[line], SHAPE)?, warn_tint)?;
        Some(Look(vec![
            ("page", page),
            ("sidebar", sidebar),
            ("surface", card),
            ("field", field),
            ("hover", raised),
            ("nav-current", current),
            ("disabled-surface", raised),
            ("meter-track", line),
            ("border", line),
            ("control-border", shape(strong_line)?),
            ("focus-ring", link.readable_on(&all, SHAPE)?),
            ("text", text),
            ("text-secondary", text),
            ("text-muted", muted),
            ("nav-text", muted),
            ("nav-current-text", text),
            ("link", link),
            ("disabled-text", muted),
            ("primary", primary),
            ("primary-hover", primary.mixed(away, 0.15)),
            ("on-primary", on_primary),
            ("accent-fill", fill),
            ("switch-thumb", on(fill, SHAPE)?),
            ("success", ok),
            ("success-surface", ok_tint),
            ("success-border", ok),
            ("info", link),
            ("info-surface", info_tint),
            ("warning", warn),
            ("warning-surface", warn_tint),
            ("danger", error),
            ("danger-text", error),
            ("danger-surface", error_tint),
        ]))
    }

    fn write(&self, css: &mut String, indent: &str) {
        for (name, colour) in &self.0 {
            let _ = writeln!(css, "{indent}--{name}: {};", colour.css());
        }
    }
}

/// The custom properties in the first block of `selector`, without their `--`.
fn block<'a>(stylesheet: &'a str, selector: &str) -> Option<HashMap<&'a str, &'a str>> {
    let start = stylesheet.find(&format!("{selector}{{"))? + selector.len() + 1;
    let inside = stylesheet[start..].split('}').next()?;
    let declarations = inside.split(';').filter_map(|line| line.split_once(':'));
    Some(
        declarations
            .filter_map(|(name, value)| Some((name.trim().strip_prefix("--")?, value.trim())))
            .collect(),
    )
}

/// The font names in `text`, written again from what was read. A name has
/// letters, digits, spaces and hyphens only.
fn font(text: &str) -> Option<String> {
    const WITHOUT_QUOTES: [&str; 8] = [
        "serif", "sans-serif", "monospace", "system-ui", "ui-sans-serif", "ui-serif",
        "ui-monospace", "-apple-system",
    ];
    if text.len() > 300 {
        return None;
    }
    let mut names = Vec::new();
    for name in text.split(',') {
        let name = name.trim();
        let name = ['"', '\'']
            .iter()
            .find_map(|quote| name.strip_prefix(*quote)?.strip_suffix(*quote))
            .unwrap_or(name);
        let plain = |c: char| c.is_ascii_alphanumeric() || c == ' ' || c == '-';
        if name.trim().is_empty() || !name.chars().all(plain) {
            return None;
        }
        names.push(if WITHOUT_QUOTES.contains(&name) {
            name.to_string()
        } else {
            format!("\"{name}\"")
        });
    }
    names.push("sans-serif".to_string());
    names.dedup();
    Some(names.join(", "))
}

/// The size of a corner in `text`, such as `12px`, up to `most`.
fn corner(text: &str, most: u16) -> Option<u16> {
    let number = text.strip_suffix("px")?;
    if !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    number.parse::<u16>().ok().map(|size| size.min(most))
}

/// Whether `choice` is one that can be saved in the settings.
pub fn is_choice(choice: &str) -> bool {
    [NORMAL, OF_THE_HIVE].contains(&choice) || BUILT_IN.iter().any(|(name, _, _)| *name == choice)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
