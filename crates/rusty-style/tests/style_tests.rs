use rusty_style::{
    AlignItems, AlignSelf, BorderRadii, BorderStyle, BorderWidths, BoxShadow, Breakpoint, Color,
    CssCombinator, CssRule, CssSelectorPart, Cursor, Dimension, Display, Edges, FlexDirection,
    FlexWrap, FontFamily, FontVariantNumeric, FontWeight, GradientStop, GridTrack, JustifyContent,
    LinearGradient, NativeStyle, ObjectFit, Overflow, PointerEvents, Position, PseudoSelector,
    RadialGradient, TextAlign, TextTransform, TouchAction, Transform2D, Visibility, WhiteSpace,
    apply_css_property, default_tag_style, extract_css_variables, parse_color, parse_css,
    parse_css_with_vars, parse_dimension, parse_inline_style, parse_inline_style_with_vars,
    parse_tailwind_class, parse_tailwind_classes, resolve_element_style,
    resolve_element_style_with_id, tailwind_color,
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
    assert_eq!(s.overflow_x, Some(Overflow::Auto));
    assert_eq!(s.overflow_y, Some(Overflow::Auto));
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
            inset: false,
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
            backdrop-filter: blur(4px);
            /* unsupported property */
            writing-mode: vertical-rl;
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
    assert_eq!(btn.backdrop_blur, Some(4.0));
    assert_eq!(
        btn.padding,
        Edges::xy(Dimension::Px(16.0), Dimension::Px(8.0))
    );
    let btn_hover = btn.hover.as_ref().expect("btn hover");
    assert_eq!(btn_hover.background_color, Some(Color::rgb(29, 78, 216)));
    assert_eq!(btn_hover.opacity, Some(0.9));

    assert!(sheet.classes.contains_key("action"));
    assert_eq!(
        sheet.ids.get("app").and_then(|s| s.max_width),
        Some(Dimension::Px(960.0))
    );
    assert!(
        sheet
            .classes
            .get("ignored-media")
            .and_then(|s| s.responsive.get(&Breakpoint::Md))
            .is_some()
    );

    let button = sheet.tags.get("button").expect("button tag");
    assert_eq!(button.border_radius, Some(6.0));
    assert_eq!(
        button.hover.as_ref().and_then(|h| h.background_color),
        Some(Color::rgb(226, 232, 240))
    );

    assert_eq!(sheet.warnings.len(), 1);
    assert!(sheet.warnings[0].contains("writing-mode"));
    assert_eq!(sheet.rules.len(), 1);
    assert_eq!(
        sheet.rules[0].segments,
        vec![
            (
                CssSelectorPart {
                    tag: None,
                    id: None,
                    classes: vec!["parent".to_string()],
                    pseudo: None,
                },
                Some(CssCombinator::Descendant),
            ),
            (
                CssSelectorPart {
                    tag: None,
                    id: None,
                    classes: vec!["child".to_string()],
                    pseudo: None,
                },
                None,
            ),
        ]
    );
    assert_eq!(sheet.rules[0].specificity, (0, 2, 0));
    assert_eq!(sheet.rules[0].style.color, Some(Color::rgb(255, 0, 0)));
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
    assert_eq!(style.display, Some(Display::Flex));
    assert_eq!(style.grid_columns, None);
    let md = style
        .responsive
        .get(&Breakpoint::Md)
        .expect("md breakpoint");
    assert_eq!(md.display, Some(Display::Grid));
    assert_eq!(md.grid_columns, Some(3));
    assert_eq!(md.hover.as_ref().and_then(|h| h.opacity), Some(1.0));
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
    assert_eq!(style.overflow_y, Some(Overflow::Auto));
    assert_eq!(style.cursor, Some(Cursor::Pointer));
    assert_eq!(style.text_decoration_line_through, Some(true));

    let hover = style.hover.as_ref().expect("hover style");
    assert_eq!(hover.background_color, Some(Color::rgb(37, 99, 235)));
    assert_eq!(hover.opacity, None);

    let focus = style.focus.as_ref().expect("focus style");
    assert_eq!(focus.outline_width, Some(0.0));

    assert_eq!(
        parse_tailwind_class("w-[320px]").and_then(|s| s.width),
        Some(Dimension::Px(320.0))
    );
    assert_eq!(
        parse_tailwind_class("bg-[#1e293b]").and_then(|s| s.background_color),
        Some(Color::rgb(30, 41, 59))
    );
    assert_eq!(
        parse_tailwind_class("focus:ring-2")
            .and_then(|s| s.focus)
            .and_then(|f| f.ring_width),
        Some(2.0)
    );
    assert_eq!(parse_tailwind_class("focus:not-a-class"), None);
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
    assert_eq!(style.z_index, Some(10));
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");

    let (vendor_style, vendor_warnings) = parse_inline_style(&entries(&[
        ("WebkitLineClamp", "3"),
        ("--custom", "12"),
        ("order", "2"),
    ]));
    assert_eq!(vendor_style.line_clamp, Some(3));
    assert_eq!(vendor_style.order, Some(2));
    assert_eq!(vendor_warnings.len(), 1);
    assert!(vendor_warnings[0].contains("--custom"));
}

#[test]
fn parses_hsl_extended_named_colors_lime_stone_and_underscores() {
    assert_eq!(
        parse_color("hsl(0, 100%, 50%)"),
        Some(Color::rgb(255, 0, 0))
    );
    assert_eq!(
        parse_color("hsl(120deg, 100%, 50%)"),
        Some(Color::rgb(0, 255, 0))
    );
    assert_eq!(
        parse_color("hsla(240, 100%, 50%, 0.5)"),
        Some(Color::rgba(0, 0, 255, 128))
    );
    assert_eq!(
        parse_color("hsl(0.5turn 100% 50% / 25%)"),
        Some(Color::rgba(0, 255, 255, 64))
    );
    assert_eq!(
        parse_color("hsl(3.1415927rad 100% 50%)"),
        Some(Color::rgb(0, 255, 255))
    );
    assert_eq!(parse_color("rgb(255_0_0)"), Some(Color::rgb(255, 0, 0)));
    assert_eq!(
        parse_color("hsl(0_100%_50%_/_50%)"),
        Some(Color::rgba(255, 0, 0, 128))
    );

    assert_eq!(parse_color("rebeccapurple"), Some(Color::rgb(102, 51, 153)));
    assert_eq!(parse_color("tomato"), Some(Color::rgb(255, 99, 71)));
    assert_eq!(
        parse_color("cornflowerblue"),
        Some(Color::rgb(100, 149, 237))
    );
    assert_eq!(parse_color("yellowgreen"), Some(Color::rgb(154, 205, 50)));
    assert_eq!(parse_color("aliceblue"), Some(Color::rgb(240, 248, 255)));

    for family in ["lime", "stone"] {
        for shade in [
            "50", "100", "200", "300", "400", "500", "600", "700", "800", "900", "950",
        ] {
            let token = format!("{family}-{shade}");
            assert!(tailwind_color(&token).is_some(), "missing {token}");
        }
    }
    assert_eq!(
        parse_tailwind_class("bg-lime-500/[0.5]").and_then(|s| s.background_color),
        Some(Color::rgba(132, 204, 22, 128))
    );
}

#[test]
fn parses_css_variables_ids_states_media_nesting_and_units() {
    let css = r#"
        :root {
            --brand: #0ea5e9;
            --accent: var(--brand);
            --note: "/* keep comment-like text */";
        }

        .card {
            color: var(--accent);
            background-color: var(--missing, #1e293b);
            height: 100dvh;
            width: calc(16px + 2rem);
            min-width: 12pt;
            padding: 1ch;
            max-width: calc(100% - 20px);
            position: sticky;
            overflow-y: clip;
            cursor: grab;
            transition: all 0.2s;
            box-sizing: border-box;
            &:hover {
                opacity: 0.9;
            }
            &:focus-visible {
                outline: 2px solid #38bdf8;
            }
            &:active {
                transform: scale(0.98);
            }
            &:disabled {
                opacity: 0.5;
            }
        }

        #hero {
            z-index: 40;
            aspect-ratio: 16 / 9;
            font-family: "JetBrains Mono", monospace;
            font-style: italic;
            text-transform: uppercase;
            white-space: nowrap;
            text-overflow: ellipsis;
            -webkit-line-clamp: 2;
            visibility: hidden;
            pointer-events: none;
        }

        @media (min-width: 1024px) {
            .card {
                gap: 24px;
            }
        }
    "#;

    let sheet = parse_css(css);
    assert!(sheet.warnings.is_empty(), "warnings: {:?}", sheet.warnings);
    assert_eq!(
        sheet.variables.get("--brand").map(String::as_str),
        Some("#0ea5e9")
    );
    assert!(sheet.variables.get("--note").unwrap().contains("/*"));

    let card = sheet.classes.get("card").expect("card class");
    assert_eq!(card.color, Some(Color::rgb(14, 165, 233)));
    assert_eq!(card.background_color, Some(Color::rgb(30, 41, 59)));
    assert_eq!(card.height, Some(Dimension::Vh(100.0)));
    assert_eq!(card.width, Some(Dimension::Px(48.0)));
    assert_eq!(card.min_width, Some(Dimension::Px(16.0)));
    assert_eq!(card.padding, Edges::all(Dimension::Px(8.0)));
    assert_eq!(card.max_width, Some(Dimension::Percent(100.0)));
    assert_eq!(card.position, Some(Position::Sticky));
    assert_eq!(card.overflow_y, Some(Overflow::Clip));
    assert_eq!(card.cursor, Some(Cursor::Grab));
    assert_eq!(card.hover.as_ref().and_then(|s| s.opacity), Some(0.9));
    assert_eq!(card.focus.as_ref().and_then(|s| s.outline_width), Some(2.0));
    assert_eq!(
        card.active.as_ref().and_then(|s| s.transform.scale_x),
        Some(0.98)
    );
    assert_eq!(card.disabled.as_ref().and_then(|s| s.opacity), Some(0.5));
    assert_eq!(
        card.responsive.get(&Breakpoint::Lg).and_then(|s| s.gap),
        Some(24.0)
    );

    let (hero, warnings) =
        resolve_element_style_with_id("div", Some("hero"), Some("card"), &[], Some(&sheet));
    assert!(warnings.is_empty());
    assert_eq!(hero.z_index, Some(40));
    assert!((hero.aspect_ratio.unwrap() - (16.0 / 9.0)).abs() < 0.001);
    assert_eq!(hero.font_family, Some(FontFamily::Mono));
    assert_eq!(hero.font_italic, Some(true));
    assert_eq!(hero.text_transform, Some(TextTransform::Uppercase));
    assert_eq!(hero.white_space, Some(WhiteSpace::Nowrap));
    assert_eq!(hero.text_overflow_ellipsis, Some(true));
    assert_eq!(hero.line_clamp, Some(2));
    assert_eq!(hero.visibility, Some(Visibility::Hidden));
    assert_eq!(hero.pointer_events, Some(PointerEvents::None));
    assert_eq!(hero.color, Some(Color::rgb(14, 165, 233)));
}

#[test]
fn parses_per_side_borders_radii_gradients_transforms_and_grid_tracks() {
    let (tw, unknown) = parse_tailwind_classes(
        "border border-b border-t-2 border-x-4 border-dashed \
         rounded-md rounded-t-lg rounded-tl-xl \
         bg-gradient-to-r from-sky-500 via-indigo-500 to-purple-600 \
         translate-x-4 -rotate-6 scale-105 \
         grid-cols-[200px_1fr_2fr] grid-rows-3 col-span-2 \
         z-50 aspect-video size-10 truncate uppercase font-mono italic \
         ring-2 ring-blue-500 outline-none active:scale-95 disabled:opacity-50 \
         !p-4 dark:bg-slate-900 group-hover:text-white cursor-zoom-in",
    );
    assert!(unknown.is_empty(), "unexpected unknown: {unknown:?}");
    assert_eq!(
        tw.border_widths,
        BorderWidths {
            top: Some(2.0),
            right: Some(4.0),
            bottom: Some(1.0),
            left: Some(4.0),
        }
    );
    assert_eq!(tw.effective_border_widths(), (2.0, 4.0, 1.0, 4.0));
    assert_eq!(tw.border_style, Some(BorderStyle::Dashed));
    assert_eq!(
        tw.border_radii,
        BorderRadii {
            top_left: Some(12.0),
            top_right: Some(8.0),
            bottom_right: None,
            bottom_left: None,
        }
    );
    assert_eq!(tw.effective_border_radii(), (12.0, 8.0, 6.0, 6.0));
    assert_eq!(
        tw.background_gradient,
        Some(LinearGradient {
            angle_deg: 90.0,
            stops: vec![
                GradientStop {
                    color: tailwind_color("sky-500").unwrap(),
                    position: None,
                },
                GradientStop {
                    color: tailwind_color("indigo-500").unwrap(),
                    position: None,
                },
                GradientStop {
                    color: tailwind_color("purple-600").unwrap(),
                    position: None,
                },
            ],
        })
    );
    assert_eq!(
        tw.transform,
        Transform2D {
            translate_x: Some(Dimension::Px(16.0)),
            translate_y: None,
            scale_x: Some(1.05),
            scale_y: Some(1.05),
            rotate_deg: Some(-6.0),
        }
    );
    assert_eq!(tw.grid_columns, Some(3));
    assert_eq!(
        tw.grid_template_columns,
        Some(vec![
            GridTrack::Px(200.0),
            GridTrack::Fr(1.0),
            GridTrack::Fr(2.0),
        ])
    );
    assert_eq!(tw.grid_rows, Some(3));
    assert_eq!(tw.grid_column_span, Some(2));
    assert_eq!(tw.z_index, Some(50));
    assert!((tw.aspect_ratio.unwrap() - (16.0 / 9.0)).abs() < 0.001);
    assert_eq!(tw.width, Some(Dimension::Px(40.0)));
    assert_eq!(tw.height, Some(Dimension::Px(40.0)));
    assert_eq!(tw.overflow_x, Some(Overflow::Hidden));
    assert_eq!(tw.white_space, Some(WhiteSpace::Nowrap));
    assert_eq!(tw.text_overflow_ellipsis, Some(true));
    assert_eq!(tw.text_transform, Some(TextTransform::Uppercase));
    assert_eq!(tw.font_family, Some(FontFamily::Mono));
    assert_eq!(tw.font_italic, Some(true));
    assert_eq!(tw.ring_width, Some(2.0));
    assert_eq!(tw.ring_color, tailwind_color("blue-500"));
    assert_eq!(tw.outline_width, Some(0.0));
    assert_eq!(
        tw.active.as_ref().and_then(|s| s.transform.scale_x),
        Some(0.95)
    );
    assert_eq!(tw.disabled.as_ref().and_then(|s| s.opacity), Some(0.5));
    assert_eq!(tw.padding, Edges::all(Dimension::Px(16.0)));
    assert_eq!(tw.background_color, tailwind_color("slate-900"));
    assert_eq!(tw.hover, None);
    assert_eq!(
        tw.group_hover.as_ref().and_then(|s| s.color),
        Some(Color::WHITE)
    );
    assert_eq!(tw.cursor, Some(Cursor::ZoomIn));

    let mut css = NativeStyle::new();
    assert!(apply_css_property(
        &mut css,
        "border-bottom",
        "1px dashed #fff"
    ));
    assert!(apply_css_property(
        &mut css,
        "border-radius",
        "2px 4px 6px 8px"
    ));
    assert!(apply_css_property(
        &mut css,
        "background",
        "linear-gradient(135deg, #0ea5e9, #6366f1)"
    ));
    assert!(apply_css_property(
        &mut css,
        "transform",
        "translate(10px, 20px) scale(1.1) rotate(45deg)"
    ));
    assert!(apply_css_property(
        &mut css,
        "grid-template-columns",
        "200px 1fr 2fr"
    ));

    assert_eq!(css.border_widths.bottom, Some(1.0));
    assert_eq!(css.border_style, Some(BorderStyle::Dashed));
    assert_eq!(css.border_color, Some(Color::WHITE));
    assert_eq!(
        css.border_radii,
        BorderRadii {
            top_left: Some(2.0),
            top_right: Some(4.0),
            bottom_right: Some(6.0),
            bottom_left: Some(8.0),
        }
    );
    assert_eq!(
        css.background_gradient,
        Some(LinearGradient {
            angle_deg: 135.0,
            stops: vec![
                GradientStop {
                    color: Color::rgb(14, 165, 233),
                    position: None,
                },
                GradientStop {
                    color: Color::rgb(99, 102, 241),
                    position: None,
                },
            ],
        })
    );
    assert_eq!(
        css.transform,
        Transform2D {
            translate_x: Some(Dimension::Px(10.0)),
            translate_y: Some(Dimension::Px(20.0)),
            scale_x: Some(1.1),
            scale_y: Some(1.1),
            rotate_deg: Some(45.0),
        }
    );
    assert_eq!(
        css.grid_template_columns,
        Some(vec![
            GridTrack::Px(200.0),
            GridTrack::Fr(1.0),
            GridTrack::Fr(2.0),
        ])
    );
    assert_eq!(css.grid_columns, Some(3));

    // CSS `to right` gradient with percentage stops
    let mut grad2 = NativeStyle::new();
    assert!(apply_css_property(
        &mut grad2,
        "background-image",
        "linear-gradient(to right, red 0%, blue 100%)"
    ));
    assert_eq!(
        grad2.background_gradient,
        Some(LinearGradient {
            angle_deg: 90.0,
            stops: vec![
                GradientStop {
                    color: Color::rgb(255, 0, 0),
                    position: Some(0.0),
                },
                GradientStop {
                    color: Color::rgb(0, 0, 255),
                    position: Some(1.0),
                },
            ],
        })
    );

    // Gradient assembly works through resolve_element_style_with_id too
    let (elem, elem_warnings) = resolve_element_style_with_id(
        "div",
        None,
        Some("bg-gradient-to-br from-sky-500 to-indigo-500"),
        &[],
        None,
    );
    assert!(elem_warnings.is_empty());
    assert_eq!(
        elem.background_gradient.as_ref().map(|g| g.angle_deg),
        Some(135.0)
    );
}

#[test]
fn resolves_responsive_breakpoints_for_viewport() {
    let (style, unknown) =
        parse_tailwind_classes("grid-cols-1 md:grid-cols-2 lg:grid-cols-4 2xl:grid-cols-6");
    assert!(unknown.is_empty());
    assert_eq!(style.resolve_for_viewport(500.0).grid_columns, Some(1));
    assert_eq!(style.resolve_for_viewport(768.0).grid_columns, Some(2));
    assert_eq!(style.resolve_for_viewport(1200.0).grid_columns, Some(4));
    assert_eq!(style.resolve_for_viewport(1600.0).grid_columns, Some(6));
    assert!(style.resolve_for_viewport(1600.0).responsive.is_empty());

    assert_eq!(parse_tailwind_class("focus:not-a-class"), None);
    assert_eq!(parse_tailwind_class("active:not-a-class"), None);
    assert_eq!(parse_tailwind_class("disabled:not-a-class"), None);
    assert_eq!(parse_tailwind_class("first:not-a-class"), None);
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

#[test]
fn parses_multilayer_and_inset_box_shadows() {
    let mut s = NativeStyle::new();
    assert!(apply_css_property(
        &mut s,
        "box-shadow",
        "inset 0 2px 4px rgba(0, 0, 0, 0.2), 0 8px 16px -2px rgba(15, 23, 42, 0.5), 1px 1px black inset"
    ));

    let expected = vec![
        BoxShadow {
            offset_x: 0.0,
            offset_y: 2.0,
            blur: 4.0,
            spread: 0.0,
            color: Color::rgba(0, 0, 0, 51),
            inset: true,
        },
        BoxShadow {
            offset_x: 0.0,
            offset_y: 8.0,
            blur: 16.0,
            spread: -2.0,
            color: Color::rgba(15, 23, 42, 128),
            inset: false,
        },
        BoxShadow {
            offset_x: 1.0,
            offset_y: 1.0,
            blur: 0.0,
            spread: 0.0,
            color: Color::BLACK,
            inset: true,
        },
    ];
    assert_eq!(s.box_shadow, Some(expected[0]));
    assert_eq!(s.box_shadows, expected);
    assert_eq!(s.effective_box_shadows(), expected);

    // Merging a single `box_shadow` override (e.g. `shadow-none`) clears inherited `box_shadows`.
    let shadow_none = parse_tailwind_class("shadow-none").unwrap();
    let overridden = s.merge(&shadow_none);
    assert!(overridden.box_shadows.is_empty());
    assert_eq!(
        overridden.effective_box_shadows(),
        vec![BoxShadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur: 0.0,
            spread: 0.0,
            color: Color::TRANSPARENT,
            inset: false,
        }]
    );

    // Merging an unrelated style preserves `box_shadows`.
    let unrelated = parse_tailwind_class("p-4").unwrap();
    assert_eq!(s.merge(&unrelated).effective_box_shadows(), expected);

    // CSS `box-shadow: none` clears `box_shadows` as well.
    assert!(apply_css_property(&mut s, "box-shadow", "none"));
    assert!(s.box_shadows.is_empty());
    assert_eq!(s.effective_box_shadows().len(), 1);
    assert_eq!(s.effective_box_shadows()[0].color, Color::TRANSPARENT);

    // Tailwind `shadow-inner`
    let inner = parse_tailwind_class("shadow-inner").unwrap();
    let expected_inner = BoxShadow {
        offset_x: 0.0,
        offset_y: 2.0,
        blur: 4.0,
        spread: 0.0,
        color: Color::rgba(0, 0, 0, 15),
        inset: true,
    };
    assert_eq!(inner.box_shadow, Some(expected_inner));
    assert_eq!(inner.effective_box_shadows(), vec![expected_inner]);
}

#[test]
fn parses_radial_gradients_object_fit_and_overline() {
    let mut s = NativeStyle::new();
    assert!(apply_css_property(
        &mut s,
        "background",
        "radial-gradient(circle at center, #0ea5e9 0%, #1e293b 100%)"
    ));
    assert_eq!(
        s.background_radial_gradient,
        Some(RadialGradient {
            stops: vec![
                GradientStop {
                    color: Color::rgb(14, 165, 233),
                    position: Some(0.0),
                },
                GradientStop {
                    color: Color::rgb(30, 41, 59),
                    position: Some(1.0),
                },
            ],
        })
    );

    let mut s2 = NativeStyle::new();
    assert!(apply_css_property(
        &mut s2,
        "background-image",
        "radial-gradient(red, blue)"
    ));
    assert_eq!(
        s2.background_radial_gradient,
        Some(RadialGradient {
            stops: vec![
                GradientStop {
                    color: Color::rgb(255, 0, 0),
                    position: None,
                },
                GradientStop {
                    color: Color::rgb(0, 0, 255),
                    position: None,
                },
            ],
        })
    );
    assert!(!apply_css_property(
        &mut s2,
        "background-image",
        "radial-gradient(not-a-prelude, red, blue)"
    ));

    // CSS object-fit and text-decoration overline
    for (css_val, expected) in [
        ("fill", ObjectFit::Fill),
        ("contain", ObjectFit::Contain),
        ("cover", ObjectFit::Cover),
        ("none", ObjectFit::None),
        ("scale-down", ObjectFit::ScaleDown),
    ] {
        let mut fit_style = NativeStyle::new();
        assert!(apply_css_property(&mut fit_style, "object-fit", css_val));
        assert_eq!(fit_style.object_fit, Some(expected));
    }
    assert!(!apply_css_property(
        &mut NativeStyle::new(),
        "object-fit",
        "bogus"
    ));

    assert!(apply_css_property(
        &mut s2,
        "text-decoration-line",
        "overline"
    ));
    assert_eq!(s2.text_decoration_overline, Some(true));
    assert!(apply_css_property(&mut s2, "text-decoration", "none"));
    assert_eq!(s2.text_decoration_overline, Some(false));

    // Tailwind bg-radial, object-*, overline, ring-offset-*, divide-*
    let (tw, unknown) = parse_tailwind_classes(
        "bg-radial from-sky-500 via-indigo-500 to-purple-600 \
         overline object-cover object-center \
         ring-offset-4 ring-offset-slate-900 \
         divide-x divide-y-2 divide-slate-700",
    );
    assert!(unknown.is_empty(), "unexpected unknown: {unknown:?}");
    assert_eq!(tw.background_gradient, None);
    assert_eq!(
        tw.background_radial_gradient,
        Some(RadialGradient {
            stops: vec![
                GradientStop {
                    color: tailwind_color("sky-500").unwrap(),
                    position: None,
                },
                GradientStop {
                    color: tailwind_color("indigo-500").unwrap(),
                    position: None,
                },
                GradientStop {
                    color: tailwind_color("purple-600").unwrap(),
                    position: None,
                },
            ],
        })
    );
    assert_eq!(tw.text_decoration_overline, Some(true));
    assert_eq!(tw.object_fit, Some(ObjectFit::Cover));
    assert_eq!(tw.ring_offset_width, Some(4.0));
    assert_eq!(tw.ring_offset_color, tailwind_color("slate-900"));
    assert_eq!(tw.divide_x_width, Some(1.0));
    assert_eq!(tw.divide_y_width, Some(2.0));
    assert_eq!(tw.divide_color, tailwind_color("slate-700"));

    // Arbitrary bracket widths and all object-fit variants
    let (tw2, unknown2) = parse_tailwind_classes(
        "ring-offset-[3px] divide-x-[5px] divide-y-[6px] object-scale-down object-none object-contain object-fill",
    );
    assert!(unknown2.is_empty(), "unexpected unknown: {unknown2:?}");
    assert_eq!(tw2.ring_offset_width, Some(3.0));
    assert_eq!(tw2.divide_x_width, Some(5.0));
    assert_eq!(tw2.divide_y_width, Some(6.0));
    assert_eq!(tw2.object_fit, Some(ObjectFit::Fill));
    assert_eq!(parse_tailwind_class("object-bogus"), None);
    assert_eq!(parse_tailwind_class("divide-bogus"), None);
    assert_eq!(parse_tailwind_class("ring-offset-bogus"), None);

    // Radial gradient assembly also works through resolve_element_style_with_id
    let (resolved, warnings) = resolve_element_style_with_id(
        "div",
        None,
        Some("bg-radial from-sky-500 to-indigo-500"),
        &[],
        None,
    );
    assert!(warnings.is_empty());
    assert!(resolved.background_radial_gradient.is_some());
}

#[test]
fn parses_tailwind_group_hover_and_structural_variants() {
    let (tw, unknown) = parse_tailwind_classes(
        "group hover:opacity-90 group-hover:text-white \
         first:pt-0 last:pb-0 odd:bg-slate-800 even:bg-slate-900",
    );
    assert!(unknown.is_empty(), "unexpected unknown: {unknown:?}");
    assert_eq!(tw.group, Some(true));
    assert_eq!(tw.hover.as_ref().and_then(|s| s.opacity), Some(0.9));
    assert_eq!(
        tw.group_hover.as_ref().and_then(|s| s.color),
        Some(Color::WHITE)
    );
    assert_eq!(
        tw.first_child.as_ref().and_then(|s| s.padding.top),
        Some(Dimension::Px(0.0))
    );
    assert_eq!(
        tw.last_child.as_ref().and_then(|s| s.padding.bottom),
        Some(Dimension::Px(0.0))
    );
    assert_eq!(
        tw.odd_child.as_ref().and_then(|s| s.background_color),
        tailwind_color("slate-800")
    );
    assert_eq!(
        tw.even_child.as_ref().and_then(|s| s.background_color),
        tailwind_color("slate-900")
    );

    // Merging combines nested variant slots rather than replacing them wholesale.
    let extra = parse_tailwind_classes(
        "group-hover:opacity-50 first:pl-2 last:pr-2 odd:text-white even:text-slate-200",
    )
    .0;
    let merged = tw.merge(&extra);
    assert_eq!(
        merged.group_hover.as_ref().and_then(|s| s.color),
        Some(Color::WHITE)
    );
    assert_eq!(
        merged.group_hover.as_ref().and_then(|s| s.opacity),
        Some(0.5)
    );
    assert_eq!(
        merged.first_child.as_ref().and_then(|s| s.padding.left),
        Some(Dimension::Px(8.0))
    );
    assert_eq!(
        merged.last_child.as_ref().and_then(|s| s.padding.right),
        Some(Dimension::Px(8.0))
    );
    assert_eq!(
        merged.odd_child.as_ref().and_then(|s| s.color),
        Some(Color::WHITE)
    );
    assert_eq!(
        merged.even_child.as_ref().and_then(|s| s.color),
        tailwind_color("slate-200")
    );

    assert_eq!(parse_tailwind_class("group-hover:not-a-class"), None);
    assert_eq!(parse_tailwind_class("last:not-a-class"), None);
    assert_eq!(parse_tailwind_class("odd:not-a-class"), None);
    assert_eq!(parse_tailwind_class("even:not-a-class"), None);
}

#[test]
fn parses_compound_combinator_and_structural_css_rules() {
    let css = r#"
        .card.active {
            border-color: #38bdf8;
        }
        button.primary {
            color: white;
        }
        .card .title {
            font-size: 20px;
        }
        .nav > a {
            padding: 8px;
        }
        .row:first-child {
            opacity: 1;
        }
        .row:last-child {
            opacity: 0.5;
        }
        .row:nth-child(odd) {
            background-color: #0f172a;
        }
        .row:nth-child(even) {
            background-color: #1e293b;
        }
        tr:nth-child(2n+1) {
            color: #f8fafc;
        }
        tr:nth-child(2n) {
            color: #cbd5e1;
        }
        #hero .panel > p.lead:hover {
            opacity: 0.8;
        }
        @media (min-width: 768px) {
            .card > .title {
                font-size: 24px;
            }
        }
        /* Unsupported selectors are ignored safely */
        .a + .b { color: red; }
        .a ~ .b { color: red; }
        input[type="text"] { color: red; }
        .card::before { color: red; }
    "#;

    let sheet = parse_css(css);
    assert!(sheet.warnings.is_empty(), "warnings: {:?}", sheet.warnings);
    assert_eq!(sheet.rules.len(), 12);

    assert_eq!(
        sheet.rules[0],
        CssRule {
            segments: vec![(
                CssSelectorPart {
                    tag: None,
                    id: None,
                    classes: vec!["card".to_string(), "active".to_string()],
                    pseudo: None,
                },
                None,
            )],
            style: NativeStyle {
                border_color: Some(Color::rgb(56, 189, 248)),
                ..NativeStyle::default()
            },
            specificity: (0, 2, 0),
        }
    );
    assert_eq!(sheet.rules[1].specificity, (0, 1, 1));
    assert_eq!(sheet.rules[1].segments[0].0.tag.as_deref(), Some("button"));
    assert_eq!(sheet.rules[1].segments[0].0.classes, vec!["primary"]);

    assert_eq!(
        sheet.rules[2].segments[0].1,
        Some(CssCombinator::Descendant)
    );
    assert_eq!(sheet.rules[3].segments[0].1, Some(CssCombinator::Child));
    assert_eq!(sheet.rules[3].specificity, (0, 1, 1));

    assert_eq!(
        sheet.rules[4].segments[0].0.pseudo,
        Some(PseudoSelector::FirstChild)
    );
    assert_eq!(
        sheet.rules[5].segments[0].0.pseudo,
        Some(PseudoSelector::LastChild)
    );
    assert_eq!(
        sheet.rules[6].segments[0].0.pseudo,
        Some(PseudoSelector::NthChildOdd)
    );
    assert_eq!(
        sheet.rules[7].segments[0].0.pseudo,
        Some(PseudoSelector::NthChildEven)
    );
    assert_eq!(
        sheet.rules[8].segments[0].0.pseudo,
        Some(PseudoSelector::NthChildOdd)
    );
    assert_eq!(
        sheet.rules[9].segments[0].0.pseudo,
        Some(PseudoSelector::NthChildEven)
    );

    // #hero .panel > p.lead:hover -> 1 id, 3 classes+pseudo, 1 tag
    assert_eq!(sheet.rules[10].specificity, (1, 3, 1));
    assert_eq!(sheet.rules[10].segments[0].0.id.as_deref(), Some("hero"));
    assert_eq!(
        sheet.rules[10].segments[0].1,
        Some(CssCombinator::Descendant)
    );
    assert_eq!(sheet.rules[10].segments[1].1, Some(CssCombinator::Child));
    assert_eq!(
        sheet.rules[10].segments[2].0.pseudo,
        Some(PseudoSelector::Hover)
    );

    // @media-wrapped rule stores style under breakpoint
    assert_eq!(
        sheet.rules[11]
            .style
            .responsive
            .get(&Breakpoint::Md)
            .and_then(|s| s.font_size),
        Some(24.0)
    );
}

#[test]
fn provides_rich_html_element_default_styles() {
    for tag in ["table", "thead", "tbody", "tfoot"] {
        let s = default_tag_style(tag);
        assert_eq!(s.display, Some(Display::Flex), "{tag}");
        assert_eq!(s.flex_direction, Some(FlexDirection::Column), "{tag}");
        assert_eq!(s.width, Some(Dimension::Percent(100.0)), "{tag}");
    }

    let tr = default_tag_style("tr");
    assert_eq!(tr.display, Some(Display::Flex));
    assert_eq!(tr.flex_direction, Some(FlexDirection::Row));
    assert_eq!(tr.align_items, Some(AlignItems::Center));
    assert_eq!(tr.width, Some(Dimension::Percent(100.0)));

    let th = default_tag_style("th");
    assert_eq!(th.display, Some(Display::Flex));
    assert_eq!(th.flex_grow, Some(1.0));
    assert_eq!(th.flex_basis, Some(Dimension::Px(0.0)));
    assert_eq!(th.font_weight, Some(FontWeight::Bold));
    assert_eq!(
        th.padding,
        Edges::xy(Dimension::Px(12.0), Dimension::Px(8.0))
    );

    let td = default_tag_style("td");
    assert_eq!(td.display, Some(Display::Flex));
    assert_eq!(td.flex_grow, Some(1.0));
    assert_eq!(td.flex_basis, Some(Dimension::Px(0.0)));
    assert_eq!(td.font_weight, None);
    assert_eq!(
        td.padding,
        Edges::xy(Dimension::Px(12.0), Dimension::Px(8.0))
    );

    let details = default_tag_style("details");
    assert_eq!(details.display, Some(Display::Flex));
    assert_eq!(details.flex_direction, Some(FlexDirection::Column));

    let summary = default_tag_style("summary");
    assert_eq!(summary.display, Some(Display::Flex));
    assert_eq!(summary.align_items, Some(AlignItems::Center));
    assert_eq!(summary.cursor, Some(Cursor::Pointer));
    assert_eq!(summary.font_weight, Some(FontWeight::SemiBold));

    let dialog = default_tag_style("dialog");
    assert_eq!(dialog.display, Some(Display::Flex));
    assert_eq!(dialog.flex_direction, Some(FlexDirection::Column));
    assert_eq!(dialog.padding, Edges::all(Dimension::Px(20.0)));
    assert_eq!(dialog.border_radius, Some(12.0));
    assert_eq!(dialog.background_color, Some(Color::rgb(30, 41, 59)));
    assert_eq!(dialog.color, Some(Color::WHITE));

    let pre = default_tag_style("pre");
    assert_eq!(pre.display, Some(Display::Block));
    assert_eq!(pre.font_family, Some(FontFamily::Mono));
    assert_eq!(pre.white_space, Some(WhiteSpace::Pre));
    assert_eq!(pre.padding, Edges::all(Dimension::Px(12.0)));
    assert_eq!(pre.border_radius, Some(8.0));
    assert_eq!(pre.background_color, Some(Color::rgb(15, 23, 42)));

    let code = default_tag_style("code");
    assert_eq!(code.display, Some(Display::Inline));
    assert_eq!(code.font_family, Some(FontFamily::Mono));
    assert_eq!(code.font_size, Some(13.0));

    let blockquote = default_tag_style("blockquote");
    assert_eq!(blockquote.display, Some(Display::Block));
    assert_eq!(blockquote.padding.left, Some(Dimension::Px(16.0)));
    assert_eq!(blockquote.padding.top, Some(Dimension::Px(4.0)));
    assert_eq!(blockquote.padding.bottom, Some(Dimension::Px(4.0)));
    assert_eq!(blockquote.border_widths.left, Some(4.0));
    assert_eq!(blockquote.border_color, Some(Color::rgb(100, 116, 139)));

    let hr = default_tag_style("hr");
    assert_eq!(hr.display, Some(Display::Block));
    assert_eq!(hr.width, Some(Dimension::Percent(100.0)));
    assert_eq!(hr.height, Some(Dimension::Px(1.0)));
    assert_eq!(hr.margin, Edges::xy(Dimension::Px(0.0), Dimension::Px(8.0)));

    let progress = default_tag_style("progress");
    assert_eq!(progress.display, Some(Display::Block));
    assert_eq!(progress.width, Some(Dimension::Px(180.0)));
    assert_eq!(progress.height, Some(Dimension::Px(12.0)));
    assert_eq!(progress.border_radius, Some(9999.0));

    let select = default_tag_style("select");
    assert_eq!(select.display, Some(Display::Flex));
    assert_eq!(select.align_items, Some(AlignItems::Center));
    assert_eq!(
        select.padding,
        Edges::xy(Dimension::Px(10.0), Dimension::Px(6.0))
    );
    assert_eq!(select.border_width, Some(1.0));
    assert_eq!(select.border_radius, Some(6.0));
    assert_eq!(select.cursor, Some(Cursor::Pointer));
}

#[test]
fn parses_color_mix_oklch_oklab_color_srgb_and_currentcolor() {
    assert_eq!(
        parse_color("color-mix(in srgb, #ff0000 50%, #0000ff 50%)"),
        Some(Color::rgb(128, 0, 128))
    );
    assert_eq!(
        parse_color("color-mix(in srgb, red 40%, transparent)"),
        Some(Color::rgba(255, 0, 0, 102))
    );
    assert_eq!(
        parse_color("color-mix(in srgb, 20% #ff0000, transparent 20%)"),
        Some(Color::rgba(255, 0, 0, 51))
    );
    assert_eq!(
        parse_color("color-mix(in srgb, color-mix(in srgb, #ff0000, #0000ff), #00ff00 50%)"),
        Some(Color::rgb(64, 128, 64))
    );
    assert_eq!(
        parse_color("color-mix(in srgb, currentColor 50%, transparent)"),
        Some(Color::rgba(0, 0, 0, 128))
    );
    assert_eq!(parse_color("currentColor"), Some(Color::BLACK));
    assert_eq!(parse_color("oklch(1 0 0)"), Some(Color::WHITE));
    assert_eq!(parse_color("oklch(0 0 0)"), Some(Color::BLACK));
    assert!(parse_color("oklch(70% 0.15 200deg / 50%)").is_some_and(|c| c.a == 128));
    assert_eq!(parse_color("oklab(1 0 0)"), Some(Color::WHITE));
    assert!(parse_color("oklab(0.6 -0.1 0.1 / 0.25)").is_some_and(|c| c.a == 64));
    assert_eq!(
        parse_color("color(srgb 1 0 0 / 0.5)"),
        Some(Color::rgba(255, 0, 0, 128))
    );
    assert_eq!(
        parse_color("color(srgb 0% 100% 50%)"),
        Some(Color::rgb(0, 255, 128))
    );
}

#[test]
fn parses_min_max_clamp_nested_calc_and_percent_border_radius() {
    assert_eq!(
        parse_dimension("min(200px, 120px, 400px)"),
        Some(Dimension::Px(120.0))
    );
    assert_eq!(
        parse_dimension("max(200px, 120px, 400px)"),
        Some(Dimension::Px(400.0))
    );
    assert_eq!(
        parse_dimension("clamp(12px, 18px, 24px)"),
        Some(Dimension::Px(18.0))
    );
    assert_eq!(
        parse_dimension("min(100%, 480px)"),
        Some(Dimension::Px(480.0))
    );
    assert_eq!(
        parse_dimension("max(100%, 480px)"),
        Some(Dimension::Percent(100.0))
    );
    assert_eq!(
        parse_dimension("clamp(12px, 2vw, 24px)"),
        Some(Dimension::Px(24.0))
    );
    assert_eq!(
        parse_dimension("calc(100vh - 64px)"),
        Some(Dimension::Vh(100.0))
    );
    assert_eq!(
        parse_dimension("calc(100% - 2rem)"),
        Some(Dimension::Percent(100.0))
    );
    assert_eq!(
        parse_dimension("calc(100vw - 20px)"),
        Some(Dimension::Vw(100.0))
    );
    assert_eq!(
        parse_dimension("calc(min(100%, 480px) - 2rem)"),
        Some(Dimension::Px(448.0))
    );
    assert_eq!(
        parse_dimension("calc(10px * 2 / 4)"),
        Some(Dimension::Px(5.0))
    );

    let mut s = NativeStyle::new();
    assert!(apply_css_property(
        &mut s,
        "font-size",
        "clamp(12px, 2vw, 24px)"
    ));
    assert_eq!(s.font_size, Some(24.0));
    assert!(apply_css_property(&mut s, "border-radius", "50%"));
    assert_eq!(s.border_radius, Some(9999.0));
    assert!(apply_css_property(&mut s, "border-top-left-radius", "25%"));
    assert_eq!(s.border_radii.top_left, Some(25.0));
}

#[test]
fn parses_modern_css_properties_and_tailwind_utilities() {
    let mut s = NativeStyle::new();
    assert!(apply_css_property(
        &mut s,
        "-webkit-backdrop-filter",
        "blur(10px) saturate(180%)"
    ));
    assert_eq!(s.backdrop_blur, Some(10.0));
    assert!(apply_css_property(&mut s, "backdrop-filter", "none"));
    assert_eq!(s.backdrop_blur, Some(0.0));
    assert!(apply_css_property(
        &mut s,
        "font-variant-numeric",
        "lining-nums tabular-nums"
    ));
    assert_eq!(
        s.font_variant_numeric,
        Some(FontVariantNumeric::TabularNums)
    );
    assert!(apply_css_property(&mut s, "touch-action", "manipulation"));
    assert_eq!(s.touch_action, Some(TouchAction::Manipulation));

    for (prop, val) in [
        ("overscroll-behavior", "contain"),
        ("isolation", "isolate"),
        ("contain", "layout style"),
        ("content-visibility", "auto"),
        ("filter", "brightness(1.1)"),
        ("mix-blend-mode", "multiply"),
        ("accent-color", "#3b82f6"),
        ("caret-color", "auto"),
        ("scrollbar-width", "thin"),
        ("scrollbar-color", "gray black"),
        ("scrollbar-gutter", "stable"),
        ("text-wrap", "balance"),
        ("word-break", "break-word"),
        ("overflow-wrap", "anywhere"),
        ("hyphens", "auto"),
        ("tab-size", "4"),
        ("-webkit-font-smoothing", "antialiased"),
        ("-moz-osx-font-smoothing", "grayscale"),
        ("text-rendering", "optimizeLegibility"),
        ("font-feature-settings", "\"tnum\""),
        ("vertical-align", "middle"),
        ("list-style", "none"),
        ("border-collapse", "collapse"),
        ("table-layout", "fixed"),
        ("flex-flow", "row wrap"),
        ("place-content", "center"),
        ("place-self", "center"),
        ("grid-auto-flow", "column"),
        ("inset-inline", "0"),
        ("padding-inline", "12px"),
        ("margin-block", "8px"),
        ("inline-size", "100%"),
        ("block-size", "auto"),
        ("outline-style", "solid"),
        ("fill", "currentColor"),
        ("stroke", "currentColor"),
        ("stroke-width", "2"),
        ("background-size", "cover"),
        ("background-position", "center"),
        ("background-repeat", "no-repeat"),
        ("-webkit-background-clip", "text"),
    ] {
        assert!(
            apply_css_property(&mut s, prop, val),
            "expected {prop}: {val} to be accepted"
        );
    }
    assert!(!apply_css_property(&mut s, "writing-mode", "vertical-rl"));

    let (tw, unknown) = parse_tailwind_classes(
        "tabular-nums normal-nums proportional-nums slashed-zero \
         touch-auto touch-none touch-pan-x touch-pan-y touch-manipulation touch-pinch-zoom \
         backdrop-blur backdrop-blur-sm backdrop-blur-xl backdrop-blur-[10px]",
    );
    assert!(unknown.is_empty(), "unexpected unknown: {unknown:?}");
    assert_eq!(
        tw.font_variant_numeric,
        Some(FontVariantNumeric::SlashedZero)
    );
    assert_eq!(tw.touch_action, Some(TouchAction::PinchZoom));
    assert_eq!(tw.backdrop_blur, Some(10.0));
    assert_eq!(
        parse_tailwind_class("backdrop-blur-md").and_then(|st| st.backdrop_blur),
        Some(12.0)
    );
    assert_eq!(
        parse_tailwind_class("backdrop-blur-none").and_then(|st| st.backdrop_blur),
        Some(0.0)
    );
}

#[test]
fn resolves_cross_file_and_inline_css_variables() {
    let vars = extract_css_variables(":root { --accent: #3b82f6; --blur: 8px; }");
    let sheet = parse_css_with_vars(
        r#"
        .chip {
            color: var(--accent);
            backdrop-filter: blur(var(--blur));
            background-color: var(--runtime-bg);
            border-color: var(--missing, #10b981);
            writing-mode: var(--wm);
        }
        "#,
        &vars,
    );
    let chip = sheet.classes.get("chip").expect("chip class");
    assert_eq!(chip.color, Some(Color::rgb(59, 130, 246)));
    assert_eq!(chip.backdrop_blur, Some(8.0));
    assert_eq!(chip.border_color, Some(Color::rgb(16, 185, 129)));
    assert_eq!(sheet.warnings.len(), 1);
    assert!(sheet.warnings[0].contains("writing-mode"));

    let (inline_style, inline_warnings) = parse_inline_style_with_vars(
        &entries(&[
            ("--local", "#ef4444"),
            ("color", "var(--local)"),
            ("borderColor", "var(--accent)"),
            ("backgroundColor", "var(--dynamic-token)"),
            ("padding", "var(--pad, 12px)"),
        ]),
        &vars,
    );
    assert!(inline_warnings.is_empty(), "warnings: {inline_warnings:?}");
    assert_eq!(inline_style.color, Some(Color::rgb(239, 68, 68)));
    assert_eq!(inline_style.border_color, Some(Color::rgb(59, 130, 246)));
    assert_eq!(inline_style.padding, Edges::all(Dimension::Px(12.0)));
}
