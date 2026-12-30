use super::*;

/// A colour in the block of `stylesheet` for the dark or the light scheme.
fn value(stylesheet: &str, dark: bool, name: &str) -> Rgb {
    let mut blocks = stylesheet.split("@media (prefers-color-scheme: dark)");
    let block = blocks.nth(usize::from(dark)).unwrap();
    let line = block.lines().find_map(|line| line.trim().strip_prefix(&format!("--{name}: ")));
    let text = line.unwrap_or_else(|| panic!("no --{name} in {block}"));
    Rgb::parse(text.trim_end_matches(';')).unwrap()
}

/// The text and shape pairs of docs/design/app-window.md, with the least
/// contrast of each.
fn check_readable(who: &str, stylesheet: &str) {
    let surfaces = [
        "page", "sidebar", "surface", "field", "hover", "nav-current", "disabled-surface",
        "success-surface", "info-surface", "warning-surface", "danger-surface",
    ];
    let texts = [
        "text", "text-secondary", "text-muted", "nav-text", "nav-current-text", "disabled-text",
    ];
    let shapes = ["control-border", "focus-ring", "primary", "info", "accent-fill"];
    let mut pairs = vec![
        ("on-primary", "primary", TEXT),
        ("on-primary", "primary-hover", TEXT),
        ("switch-thumb", "accent-fill", SHAPE),
        ("accent-fill", "meter-track", SHAPE),
        ("warning", "meter-track", SHAPE),
    ];
    for surface in ["page", "sidebar", "surface", "field"] {
        pairs.extend(["link", "success", "warning", "danger", "danger-text"].map(|text| (text, surface, TEXT)));
    }
    for tint in ["info-surface", "warning-surface", "danger-surface"] {
        pairs.push(("link", tint, TEXT));
    }
    pairs.push(("success", "success-surface", TEXT));
    pairs.push(("warning", "warning-surface", TEXT));
    pairs.push(("danger-text", "danger-surface", TEXT));
    for surface in surfaces {
        pairs.extend(texts.map(|text| (text, surface, TEXT)));
        pairs.extend(shapes.map(|shape| (shape, surface, SHAPE)));
    }
    for dark in [true, false] {
        for (front, back, least) in &pairs {
            let contrast =
                value(stylesheet, dark, front).contrast(value(stylesheet, dark, back));
            assert!(contrast >= *least, "{who}, dark {dark}: {front} on {back} is {contrast:.2}");
        }
    }
}

#[test]
fn everything_can_be_read_in_every_built_in_skin() {
    for (name, _, _) in BUILT_IN {
        let skin = Skin::built_in(name).unwrap_or_else(|| panic!("{name} cannot be used"));
        check_readable(name, &skin.stylesheet());
    }
}

#[test]
fn a_skin_keeps_its_own_colours_where_they_can_be_read() {
    let nord = Skin::built_in("nord").unwrap().stylesheet();
    assert_eq!(value(&nord, true, "page"), Rgb::parse("#2e3440").unwrap());
    assert_eq!(value(&nord, true, "primary"), Rgb::parse("#ebcb8b").unwrap());
    // Nord's blue is too faint for a link.
    assert_ne!(value(&nord, true, "link"), Rgb::parse("#5e81ac").unwrap());
}

/// A hive's stylesheet, with `extra` in place of its line for `--name`.
fn changed(name: &str, extra: &str) -> String {
    let (_, _, nord) = BUILT_IN.iter().find(|(id, _, _)| *id == "nord").unwrap();
    let line = nord.lines().find(|line| line.trim().starts_with(&format!("--{name}:"))).unwrap();
    nord.replacen(line, extra, 1)
}

#[test]
fn only_colours_fonts_and_corners_are_taken() {
    let normal = Skin::built_in("nord").unwrap().stylesheet();
    let more = [
        "\n.sidebar{display:none}\n#btn-stop{position:fixed;left:-900px}",
        "\n:root{--page:#ffffff;--text:#ffffff}",
        "\nbody::before{content:'';background-image:url(https://example.com/x.png)}",
        "\n@import url(https://example.com/x.css);",
    ];
    for more in more {
        let sent = format!("{}{more}", changed("brand", "  --brand: #ebcb8b;"));
        assert_eq!(Skin::read(&sent).unwrap().stylesheet(), normal, "{more}");
    }
    // Other names in the blocks that are read.
    let sent = changed("brand", "  --brand: #ebcb8b;\n  --sidebar-w: 0px;\n  display: none;");
    assert_eq!(Skin::read(&sent).unwrap().stylesheet(), normal);
}

#[test]
fn a_value_that_is_not_a_plain_colour_is_not_used() {
    for value in ["red", "var(--text)", "url(x)", "#12", "", "transparent", "#ffffff80"] {
        assert_eq!(Skin::read(&changed("text", &format!("  --text: {value};"))), None, "{value}");
    }
    assert_eq!(Skin::read(&changed("text", "")), None, "missing");
}

#[test]
fn what_is_not_a_skin_is_none() {
    for text in ["", ":root{", "<html></html>", ":root{}body.light-mode{}", "{\"error\":\"no\"}"] {
        assert_eq!(Skin::read(text), None, "{text}");
    }
}

#[test]
fn colours_on_which_nothing_can_be_read_are_not_used() {
    // The page black and its cards white.
    let mut sent = changed("surface-0", "  --surface-0: #000000;");
    sent = sent.replacen("--surface-2: #3b4252;", "--surface-2: #ffffff;", 1);
    assert_eq!(Skin::read(&sent), None);
}

#[test]
fn a_font_is_a_list_of_names() {
    assert_eq!(
        font("'IBM Plex Sans', Inter, ui-sans-serif, system-ui").unwrap(),
        "\"IBM Plex Sans\", \"Inter\", ui-sans-serif, system-ui, sans-serif"
    );
    assert_eq!(font("Georgia, sans-serif").unwrap(), "\"Georgia\", sans-serif");
    for text in ["", "a,,b", "url(x)", "Inter; color: red", "'a\"b'", "a/b", "'Inter", "\\41"] {
        assert_eq!(font(text), None, "{text}");
    }
    assert_eq!(font(&"a".repeat(301)), None);
}

#[test]
fn a_corner_is_a_number_of_pixels_up_to_the_most() {
    assert_eq!(corner("12px", 28), Some(12));
    assert_eq!(corner("0px", 28), Some(0));
    assert_eq!(corner("900px", 28), Some(28));
    for text in ["12", "-4px", "+4px", "1.5px", "px", "50%", "calc(1px)", "99999999px"] {
        assert_eq!(corner(text, 28), None, "{text}");
    }
    let trek = Skin::built_in("star-trek").unwrap().stylesheet();
    assert!(trek.contains("--radius-card: 28px;") && trek.contains("--radius-control: 18px;"));
}

#[test]
fn preferences_offers_every_skin_that_can_be_saved() {
    let page = include_str!("../../../../ui/preferences.html");
    let named = |name: &str, shown: &str| {
        page.contains(&format!("<option value=\"{name}\">{}</option>", shown.replace('&', "&amp;")))
    };
    for (name, shown, _) in BUILT_IN {
        assert!(is_choice(name) && named(name, shown), "{name}");
    }
    for name in [NORMAL, OF_THE_HIVE] {
        assert!(is_choice(name) && page.contains(&format!("<option value=\"{name}\">")), "{name}");
    }
    assert!(!is_choice("") && !is_choice("../nord") && !is_choice("hive-dark"));
}

/// The choice that follows the hive is not also the name of a skin, so that
/// every skin the page offers can be chosen and kept: a choice that meant two
/// things would be saved as the one the service keeps, `None`.
#[test]
fn the_skin_select_names_no_choice_twice() {
    let page = include_str!("../../../../ui/preferences.html");
    let select = page.split("<select id=\"skin\"").nth(1).unwrap();
    let select = select.split("</select>").next().unwrap();
    let mut named: Vec<&str> = select
        .lines()
        .filter_map(|line| line.trim().strip_prefix("<option value=\""))
        .map(|rest| &rest[..rest.find('"').unwrap()])
        .collect();
    let offered = named.len();
    named.sort_unstable();
    named.dedup();
    assert_eq!(named.len(), offered, "two options of the skin select are one choice");
    assert!(
        !BUILT_IN.iter().any(|(name, _, _)| *name == OF_THE_HIVE),
        "a skin is named {OF_THE_HIVE:?}, the choice that follows the hive"
    );
}

/// The page tests put these on and look at them in a browser.
#[test]
fn the_page_tests_have_the_skins_as_they_are_written() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/skins");
    for name in ["hive", "hive-light", "nord", "star-trek", "terminal"] {
        let file = folder.join(format!("{name}.css"));
        let now = Skin::built_in(name).unwrap().stylesheet();
        if std::env::var_os("FORAGER_WRITE_SKINS").is_some() {
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(&file, &now).unwrap();
        }
        let kept = std::fs::read_to_string(&file).unwrap_or_default();
        assert_eq!(kept, now, "run this test with FORAGER_WRITE_SKINS=1 to write {name}.css");
    }
}
