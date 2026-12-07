//! The table of the icons: the names, the glyphs and the looks.

use std::collections::HashSet;

use ratatui::style::Color;

use super::super::{Icon, Look, Weight};

/// The rows of the icon table of `docs/icons.md`: the variant and the Nerd Font code point.
fn documented_code_points() -> Vec<(String, u32)> {
    include_str!("../../../docs/icons.md")
        .lines()
        .filter_map(|line| {
            let variant = line.strip_prefix("| `")?.split('`').next()?;
            let point = line.trim_end().strip_suffix(" |")?.rsplit("U+").next()?;
            Some((variant.to_owned(), u32::from_str_radix(point, 16).ok()?))
        })
        .collect()
}

#[test]
fn every_icon_has_a_unique_name() {
    let names: HashSet<&str> = Icon::ALL.iter().map(|icon| icon.name()).collect();
    assert_eq!(names.len(), Icon::ALL.len());
    for icon in Icon::ALL {
        let name = icon.name();
        assert!(
            name.bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'-'),
            "{name} is a Phosphor file name"
        );
    }
    assert_eq!(Icon::CloudSun.name(), "cloud-sun");
}

#[test]
fn every_glyph_is_unique_and_in_the_private_use_area() {
    let glyphs: HashSet<char> = Icon::ALL.iter().map(|icon| icon.glyph()).collect();
    assert_eq!(glyphs.len(), Icon::ALL.len());
    for icon in Icon::ALL {
        let point = u32::from(icon.glyph());
        // The `md-` range of Nerd Fonts 3.
        assert!(
            (0xF0000..=0xF1AF0).contains(&point),
            "{icon:?} has U+{point:X}"
        );
    }
}

#[test]
fn the_glyphs_have_the_code_points_of_the_table() {
    let rows = documented_code_points();
    assert_eq!(Icon::ALL.len(), rows.len(), "{rows:?}");
    for ((variant, point), icon) in rows.iter().zip(Icon::ALL) {
        assert_eq!(
            *variant,
            format!("{icon:?}"),
            "the table and `Icon::ALL` share the order"
        );
        assert_eq!(u32::from(icon.glyph()), *point, "{icon:?}");
    }
}

#[test]
fn a_badge_is_black_fill_on_its_ground_and_plain_has_no_ground() {
    assert_eq!(
        Look::badge(Color::Indexed(2)),
        Look {
            weight: Weight::Fill,
            ink: Color::Black,
            ground: Some(Color::Indexed(2)),
        }
    );
    let weather = Look::plain(Weight::Duotone, Color::Yellow);
    assert_eq!(weather.ground, None);
    assert_eq!(weather.ink, Color::Yellow);
    assert_eq!(Weight::ALL.len(), 3);
}
