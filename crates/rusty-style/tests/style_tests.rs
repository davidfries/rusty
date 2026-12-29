use rusty_style::{
    AlignItems, AlignSelf, BoxShadow, Color, Cursor, Dimension, Display, Edges, FlexDirection,
    FlexWrap, FontWeight, JustifyContent, NativeStyle, Overflow, Position, TextAlign,
    apply_css_property, default_tag_style, parse_color, parse_css, parse_dimension,
    parse_inline_style, parse_tailwind_class, parse_tailwind_classes, resolve_element_style,
    tailwind_color,
};

fn entries(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

#[test]
fn parses_hex_rgb_named_and_tailwind_colors() {
    assert_eq!(parse_color("#fff"), Some(Color::rgb(255, 255, 255)));
    assert_eq!(parse_color("#0f08"), Some(Color::rgba(0, 255, 0, 136)));
    assert_eq!(parse_color("#1e293b"), Some(Color::rgb(30, 41, 59)));
    assert_eq!(parse_color("#1e293b80"), Some(Color::rgba(30, 41, 59, 128)));
    assert_eq!(parse_color("1e293b"), None);

    assert_eq!(parse_color("rgb(10, 20, 30)"), Some(Color::rgb(10, 20, 30)));
    assert_eq!(
        parse_color("rgba(255, 0, 128, 0.5)"),
        Some(Color::rgba(255, 0, 128, 128))
    );
    assert_eq!(
        parse_color("rgba(255, 0, 128, 50%)"),
        Some(Color::rgba(255, 0, 128, 128))
    );
    assert_eq!(
        parse_color("rgb(255 0 0 / 25%)"),
        Some(Color::rgba(255, 0, 0, 64))
    );
    assert_eq!(parse_color("rgb(300, -5, 0)"), Some(Color::rgb(255, 0, 0)));

    for name in [
        "white",
        "black",
        "transparent",
        "red",
        "green",
        "blue",
        "gray",
        "grey",
        "slate",
        "orange",
        "yellow",
        "purple",
        "pink",
        "cyan",
        "indigo",
        "emerald",
        "teal",
        "navy",
        "silver",
        "maroon",
        "olive",
        "aqua",
        "fuchsia",
        "lime",
    ] {
        assert!(parse_color(name).is_some(), "missing named color: {name}");
    }
    assert_eq!(parse_color("TRANSPARENT"), Some(Color::TRANSPARENT));

    let families = [
        "slate", "gray", "zinc", "neutral", "red", "orange", "amber", "yellow", "green", "emerald",
        "teal", "cyan", "sky", "blue", "indigo", "violet", "purple", "pink", "rose",
    ];
    let shades = [
        "50", "100", "200", "300", "400", "500", "600", "700", "800", "900", "950",
    ];
    for family in families {
        for shade in shades {
            let token = format!("{family}-{shade}");
            assert!(
                tailwind_color(&token).is_some(),
                "missing tailwind color: {token}"
            );
        }
    }
    assert_eq!(tailwind_color("white"), Some(Color::WHITE));
    assert_eq!(tailwind_color("black"), Some(Color::BLACK));
    assert_eq!(tailwind_color("transparent"), Some(Color::TRANSPARENT));
    assert_eq!(tailwind_color("slate-900"), Some(Color::rgb(15, 23, 42)));
    assert_eq!(tailwind_color("blue-500"), Some(Color::rgb(59, 130, 246)));
    assert_eq!(parse_color("not-a-color"), None);
}

#[test]
fn parses_css_dimensions() {
    assert_eq!(parse_dimension("auto"), Some(Dimension::Auto));
    assert_eq!(parse_dimension("0"), Some(Dimension::Px(0.0)));
    assert_eq!(parse_dimension("24px"), Some(Dimension::Px(24.0)));
    assert_eq!(parse_dimension("1.5rem"), Some(Dimension::Px(24.0)));
    assert_eq!(parse_dimension("2em"), Some(Dimension::Px(32.0)));
    assert_eq!(parse_dimension("50%"), Some(Dimension::Percent(50.0)));
    assert_eq!(parse_dimension("100vw"), Some(Dimension::Vw(100.0)));
    assert_eq!(parse_dimension("80vh"), Some(Dimension::Vh(80.0)));
    assert_eq!(parse_dimension("-8px"), Some(Dimension::Px(-8.0)));
    assert_eq!(parse_dimension("12"), None);
    assert_eq!(parse_dimension("NaNpx"), None);
}

#[test]
fn applies_css_properties_and_shorthands() {
    let mut s = NativeStyle::new();
    assert!(apply_css_property(&mut s, "display", "flex"));
    assert!(apply_css_property(&mut s, "flex-direction", "column"));
    assert!(apply_css_property(&mut s, "flex-wrap", "wrap"));
    assert!(apply_css_property(
        &mut s,
        "justify-content",
        "space-between"
    ));
    assert!(apply_css_property(&mut s, "align-items", "center"));
    assert!(apply_css_property(&mut s, "align-self", "flex-end"));
    assert!(apply_css_property(&mut s, "flex", "1 0 auto"));
    assert!(apply_css_property(&mut s, "gap", "8px 16px"));
    assert!(apply_css_property(
        &mut s,
        "grid-template-columns",
        "repeat(3, minmax(0, 1fr))"
    ));
    assert!(apply_css_property(&mut s, "position", "absolute"));
    assert!(apply_css_property(&mut s, "top", "10px"));
    assert!(apply_css_property(&mut s, "padding", "4px 8px 12px"));
    assert!(apply_css_property(&mut s, "margin", "1px 2px 3px 4px"));
    assert!(apply_css_property(&mut s, "overflow", "auto"));
    assert!(apply_css_property(&mut s, "background", "#0f172a"));
    assert!(apply_css_property(
        &mut s,
        "border",
        "2px solid rgb(200, 200, 200)"
    ));
    assert!(apply_css_property(&mut s, "border-radius", "10px"));
    assert!(apply_css_property(&mut s, "opacity", "0.75"));
    assert!(apply_css_property(
        &mut s,
        "box-shadow",
        "0 4px 6px -1px rgba(0, 0, 0, 0.25)"
    ));
    assert!(apply_css_property(&mut s, "cursor", "pointer"));
    assert!(apply_css_property(&mut s, "font-size", "1.25rem"));
    assert!(apply_css_property(&mut s, "font-weight", "600"));
    assert!(apply_css_property(&mut s, "line-height", "1.5"));
    assert!(apply_css_property(&mut s, "text-align", "center"));
    assert!(apply_css_property(&mut s, "letter-spacing", "1.5px"));
    assert!(apply_css_property(
        &mut s,
        "text-decoration",
        "underline line-through"
    ));
    assert!(apply_css_property(&mut s, "color", "white !important"));

    assert_eq!(s.display, Some(Display::Flex));
    assert_eq!(s.flex_direction, Some(FlexDirection::Column));
    assert_eq!(s.flex_wrap, Some(FlexWrap::Wrap));
    assert_eq!(s.justify_content, Some(JustifyContent::SpaceBetween));
    assert_eq!(s.align_items, Some(AlignItems::Center));
    assert_eq!(s.align_self, Some(AlignSelf::FlexEnd));
    assert_eq!(s.flex_grow, Some(1.0));
    assert_eq!(s.flex_shrink, Some(0.0));
    assert_eq!(s.flex_basis, Some(Dimension::Auto));
    assert_eq!(s.row_gap, Some(8.0));
    assert_eq!(s.column_gap, Some(16.0));
    assert_eq!(s.grid_columns, Some(3));
    assert_eq!(s.position, Some(Position::Absolute));
    assert_eq!(s.inset.top, Some(Dimension::Px(10.0)));
    assert_eq!(
        s.padding,
        Edges {
            top: Some(Dimension::Px(4.0)),
            right: Some(Dimension::Px(8.0)),
            bottom: Some(Dimension::Px(12.0)),
            left: Some(Dimension::Px(8.0)),
        }
    );
    assert_eq!(
        s.margin,
        Edges {
            top: Some(Dimension::Px(1.0)),
            right: Some(Dimension::Px(2.0)),
            bottom: Some(Dimension::Px(3.0)),
            left: Some(Dimension::Px(4.0)),
        }
    );
    assert_eq!(s.overflow_x, Some(Overflow::Scroll));
    assert_eq!(s.overflow_y, Some(Overflow::Scroll));
    assert_eq!(s.background_color, Some(Color::rgb(15, 23, 42)));
    assert_eq!(s.border_width, Some(2.0));
    assert_eq!(s.border_color, Some(Color::rgb(200, 200, 200)));
    assert_eq!(s.border_radius, Some(10.0));
    assert_eq!(s.opacity, Some(0.75));
    assert_eq!(
        s.box_shadow,
        Some(BoxShadow {
            offset_x: 0.0,
            offset_y: 4.0,
            blur: 6.0,
            spread: -1.0,
            color: Color::rgba(0, 0, 0, 64),
        })
    );
    assert_eq!(s.cursor, Some(Cursor::Pointer));
    assert_eq!(s.font_size, Some(20.0));
    assert_eq!(s.font_weight, Some(FontWeight::SemiBold));
    assert_eq!(s.line_height, Some(1.5));
    assert_eq!(s.text_align, Some(TextAlign::Center));
    assert_eq!(s.letter_spacing, Some(1.5));
    assert_eq!(s.text_decoration_underline, Some(true));
    assert_eq!(s.text_decoration_line_through, Some(true));
    assert_eq!(s.color, Some(Color::WHITE));

    assert!(apply_css_property(&mut s, "flex", "1"));
    assert_eq!(s.flex_grow, Some(1.0));
    assert_eq!(s.flex_shrink, Some(1.0));
    assert_eq!(s.flex_basis, Some(Dimension::Px(0.0)));

    assert!(apply_css_property(
        &mut s,
        "grid-template-columns",
        "1fr 2fr 1fr 1fr"
    ));
    assert_eq!(s.grid_columns, Some(4));

    assert!(!apply_css_property(&mut s, "unknown-prop", "123"));
}

#[test]
fn parses_css_stylesheet_with_comments_hover_ids_and_warnings() {
    let css = r#"
        /* Header comment */
        @import url("foo.css");
        @media (min-width: 768px) {
            .ignored-media { padding: 4px; }
        }

        .btn:hover {
            background-color: #1d4ed8;
            opacity: 0.9;
        }

        .btn, .action {
            display: flex;
            padding: 8px 16px;
            background-color: #2563eb;
            color: white;
            /* unsupported property */
            backdrop-filter: blur(4px);
        }

        button {
            border-radius: 6px;
        }

        button:hover {
            background-color: #e2e8f0;
        }

        #app {
            max-width: 960px;
        }

        .parent .child {
            color: red;
        }
    "#;

    let sheet = parse_css(css);

    let btn = sheet.classes.get("btn").expect("btn class");
    assert_eq!(btn.display, Some(Display::Flex));
    assert_eq!(btn.background_color, Some(Color::rgb(37, 99, 235)));
    assert_eq!(
        btn.padding,
        Edges::xy(Dimension::Px(16.0), Dimension::Px(8.0))
    );
    let btn_hover = btn.hover.as_ref().expect("btn hover");
    assert_eq!(btn_hover.background_color, Some(Color::rgb(29, 78, 216)));
    assert_eq!(btn_hover.opacity, Some(0.9));

    assert!(sheet.classes.contains_key("action"));
    assert_eq!(
        sheet.classes.get("#app").and_then(|s| s.max_width),
        Some(Dimension::Px(960.0))
    );

    let button = sheet.tags.get("button").expect("button tag");
    assert_eq!(button.border_radius, Some(6.0));
    assert_eq!(
        button.hover.as_ref().and_then(|h| h.background_color),
        Some(Color::rgb(226, 232, 240))
    );

    assert_eq!(sheet.warnings.len(), 1);
    assert!(sheet.warnings[0].contains("backdrop-filter"));
}

#[test]
fn parses_tailwind_utilities_prefixes_and_arbitrary_values() {
    let (style, unknown) = parse_tailwind_classes(
        "flex flex-col items-center justify-between gap-4 p-[10px] mx-auto \
         w-[320px] max-w-2xl min-h-screen bg-[#1e293b] text-white text-[15px] \
         font-bold rounded-[10px] border border-slate-700 shadow-lg opacity-80 \
         overflow-y-auto cursor-pointer hover:bg-blue-600 md:hover:opacity-100 \
         focus:outline-none md:grid md:grid-cols-3 space-y-2 w-1/2 -mt-2 \
         bg-black/50 line-through not-a-real-class",
    );

    assert_eq!(unknown, vec!["not-a-real-class".to_string()]);
    assert_eq!(style.display, Some(Display::Grid));
    assert_eq!(style.grid_columns, Some(3));
    assert_eq!(style.flex_direction, Some(FlexDirection::Column));
    assert_eq!(style.align_items, Some(AlignItems::Center));
    assert_eq!(style.justify_content, Some(JustifyContent::SpaceBetween));
    assert_eq!(style.gap, Some(16.0));
    assert_eq!(style.row_gap, Some(8.0));
    assert_eq!(style.padding, Edges::all(Dimension::Px(10.0)));
    assert_eq!(style.margin.left, Some(Dimension::Auto));
    assert_eq!(style.margin.right, Some(Dimension::Auto));
    assert_eq!(style.margin.top, Some(Dimension::Px(-8.0)));
    assert_eq!(style.width, Some(Dimension::Percent(50.0)));
    assert_eq!(style.max_width, Some(Dimension::Px(672.0)));
    assert_eq!(style.min_height, Some(Dimension::Vh(100.0)));
    assert_eq!(style.background_color, Some(Color::rgba(0, 0, 0, 128)));
    assert_eq!(style.color, Some(Color::WHITE));
    assert_eq!(style.font_size, Some(15.0));
    assert_eq!(style.font_weight, Some(FontWeight::Bold));
    assert_eq!(style.border_radius, Some(10.0));
    assert_eq!(style.border_width, Some(1.0));
    assert_eq!(style.border_color, Some(Color::rgb(51, 65, 85)));
    assert!(style.box_shadow.is_some());
    assert_eq!(style.opacity, Some(0.8));
    assert_eq!(style.overflow_y, Some(Overflow::Scroll));
    assert_eq!(style.cursor, Some(Cursor::Pointer));
    assert_eq!(style.text_decoration_line_through, Some(true));

    let hover = style.hover.as_ref().expect("hover style");
    assert_eq!(hover.background_color, Some(Color::rgb(37, 99, 235)));
    assert_eq!(hover.opacity, Some(1.0));

    assert_eq!(
        parse_tailwind_class("w-[320px]").and_then(|s| s.width),
        Some(Dimension::Px(320.0))
    );
    assert_eq!(
        parse_tailwind_class("bg-[#1e293b]").and_then(|s| s.background_color),
        Some(Color::rgb(30, 41, 59))
    );
    assert_eq!(
        parse_tailwind_class("focus:ring-2"),
        Some(NativeStyle::new())
    );
    assert_eq!(parse_tailwind_class("grid-cols-13"), None);
    assert_eq!(parse_tailwind_class(""), None);
}

#[test]
fn parses_inline_camelcase_styles() {
    let (style, warnings) = parse_inline_style(&entries(&[
        ("backgroundColor", "#f1f5f9"),
        ("borderRadius", "12"),
        ("fontSize", "18"),
        ("marginBottom", "24"),
        ("opacity", "0.5"),
        ("flexGrow", "2"),
        ("flexShrink", "0"),
        ("flex", "1"),
        ("fontWeight", "700"),
        ("lineHeight", "1.4"),
        ("zIndex", "10"),
    ]));

    assert_eq!(style.background_color, Some(Color::rgb(241, 245, 249)));
    assert_eq!(style.border_radius, Some(12.0));
    assert_eq!(style.font_size, Some(18.0));
    assert_eq!(style.margin.bottom, Some(Dimension::Px(24.0)));
    assert_eq!(style.opacity, Some(0.5));
    assert_eq!(style.flex_grow, Some(1.0));
    assert_eq!(style.flex_shrink, Some(1.0));
    assert_eq!(style.flex_basis, Some(Dimension::Px(0.0)));
    assert_eq!(style.font_weight, Some(FontWeight::Bold));
    assert_eq!(style.line_height, Some(1.4));

    // Only zIndex should warn, and it must not have been turned into "10px".
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("zIndex"));
    assert!(warnings[0].ends_with(": 10"));
}

#[test]
fn resolves_element_style_cascade() {
    let css = r#"
        button {
            border-radius: 4px;
            background-color: #111111;
        }
        .primary {
            background-color: #2563eb;
            color: white;
            padding: 10px 20px;
        }
        .p-4 {
            padding: 32px;
        }
    "#;
    let sheet = parse_css(css);

    let (resolved, warnings) = resolve_element_style(
        "button",
        Some("primary p-4 rounded-xl unknown-cls"),
        &entries(&[("borderRadius", "16")]),
        Some(&sheet),
    );

    // Default tag style kept when unoverridden.
    assert_eq!(resolved.cursor, Some(Cursor::Pointer));
    // Stylesheet class overrides stylesheet tag and Tailwind fallback when present.
    assert_eq!(resolved.background_color, Some(Color::rgb(37, 99, 235)));
    assert_eq!(resolved.color, Some(Color::WHITE));
    assert_eq!(resolved.padding, Edges::all(Dimension::Px(32.0)));
    // Inline overrides Tailwind (`rounded-xl` = 12) and stylesheet tag (`4px`).
    assert_eq!(resolved.border_radius, Some(16.0));
    // Only unknown class (neither in stylesheet.classes nor Tailwind) warns.
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("unknown-cls"));

    // Verify default div uses Block so `flex` defaults cleanly to Row without stale Column.
    let div_default = default_tag_style("div");
    assert_eq!(div_default.display, Some(Display::Block));
    assert_eq!(div_default.flex_direction, None);
    let (div_flex, div_warnings) = resolve_element_style("div", Some("flex"), &[], None);
    assert!(div_warnings.is_empty());
    assert_eq!(div_flex.display, Some(Display::Flex));
    assert_eq!(div_flex.flex_direction, None);
}
