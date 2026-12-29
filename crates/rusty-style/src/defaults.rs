use crate::types::{
    AlignItems, BorderWidths, Color, Cursor, Dimension, Display, Edges, FlexDirection, FontFamily,
    FontWeight, JustifyContent, NativeStyle, WhiteSpace,
};

/// Return sensible native default styles for common HTML element tags.
pub fn default_tag_style(tag: &str) -> NativeStyle {
    let mut s = NativeStyle::new();
    match tag.trim().to_ascii_lowercase().as_str() {
        "body" => {
            s.display = Some(Display::Block);
            s.width = Some(Dimension::Percent(100.0));
            s.min_height = Some(Dimension::Vh(100.0));
            s.font_size = Some(16.0);
            s.color = Some(Color::rgb(15, 23, 42));
            s.background_color = Some(Color::WHITE);
        }
        "div" | "main" | "section" | "header" | "nav" | "footer" | "form" | "ul" | "li" => {
            s.display = Some(Display::Block);
        }
        "h1" => {
            s.display = Some(Display::Block);
            s.font_size = Some(32.0);
            s.font_weight = Some(FontWeight::Bold);
        }
        "h2" => {
            s.display = Some(Display::Block);
            s.font_size = Some(24.0);
            s.font_weight = Some(FontWeight::Bold);
        }
        "h3" => {
            s.display = Some(Display::Block);
            s.font_size = Some(20.0);
            s.font_weight = Some(FontWeight::SemiBold);
        }
        "h4" => {
            s.display = Some(Display::Block);
            s.font_size = Some(18.0);
            s.font_weight = Some(FontWeight::SemiBold);
        }
        "h5" => {
            s.display = Some(Display::Block);
            s.font_size = Some(16.0);
            s.font_weight = Some(FontWeight::SemiBold);
        }
        "h6" => {
            s.display = Some(Display::Block);
            s.font_size = Some(14.0);
            s.font_weight = Some(FontWeight::SemiBold);
        }
        "p" => {
            s.display = Some(Display::Block);
            s.font_size = Some(16.0);
            s.font_weight = Some(FontWeight::Normal);
        }
        "span" => {
            s.display = Some(Display::Inline);
        }
        "a" => {
            s.display = Some(Display::Inline);
            s.color = Some(Color::rgb(37, 99, 235));
            s.text_decoration_underline = Some(true);
            s.cursor = Some(Cursor::Pointer);
        }
        "button" => {
            s.display = Some(Display::Flex);
            s.align_items = Some(AlignItems::Center);
            s.justify_content = Some(JustifyContent::Center);
            s.cursor = Some(Cursor::Pointer);
            s.font_size = Some(14.0);
            s.font_weight = Some(FontWeight::Medium);
            s.padding = Edges::xy(Dimension::Px(16.0), Dimension::Px(8.0));
            s.border_radius = Some(6.0);
            s.background_color = Some(Color::rgb(226, 232, 240));
            s.color = Some(Color::rgb(15, 23, 42));
        }
        "input" => {
            s.display = Some(Display::Flex);
            s.align_items = Some(AlignItems::Center);
            s.font_size = Some(14.0);
            s.padding = Edges::xy(Dimension::Px(12.0), Dimension::Px(8.0));
            s.border_width = Some(1.0);
            s.border_color = Some(Color::rgb(203, 213, 225));
            s.border_radius = Some(6.0);
            s.background_color = Some(Color::WHITE);
            s.color = Some(Color::rgb(15, 23, 42));
            s.cursor = Some(Cursor::Text);
        }
        "textarea" => {
            s.display = Some(Display::Flex);
            s.align_items = Some(AlignItems::FlexStart);
            s.font_size = Some(14.0);
            s.min_height = Some(Dimension::Px(80.0));
            s.padding = Edges::xy(Dimension::Px(12.0), Dimension::Px(8.0));
            s.border_width = Some(1.0);
            s.border_color = Some(Color::rgb(203, 213, 225));
            s.border_radius = Some(6.0);
            s.background_color = Some(Color::WHITE);
            s.color = Some(Color::rgb(15, 23, 42));
            s.cursor = Some(Cursor::Text);
        }
        "label" => {
            s.display = Some(Display::Inline);
            s.font_size = Some(14.0);
            s.font_weight = Some(FontWeight::Medium);
        }
        "table" | "thead" | "tbody" | "tfoot" => {
            s.display = Some(Display::Flex);
            s.flex_direction = Some(FlexDirection::Column);
            s.width = Some(Dimension::Percent(100.0));
        }
        "tr" => {
            s.display = Some(Display::Flex);
            s.flex_direction = Some(FlexDirection::Row);
            s.align_items = Some(AlignItems::Center);
            s.width = Some(Dimension::Percent(100.0));
        }
        "th" => {
            s.display = Some(Display::Flex);
            s.flex_grow = Some(1.0);
            s.flex_basis = Some(Dimension::Px(0.0));
            s.font_weight = Some(FontWeight::Bold);
            s.padding = Edges::xy(Dimension::Px(12.0), Dimension::Px(8.0));
        }
        "td" => {
            s.display = Some(Display::Flex);
            s.flex_grow = Some(1.0);
            s.flex_basis = Some(Dimension::Px(0.0));
            s.padding = Edges::xy(Dimension::Px(12.0), Dimension::Px(8.0));
        }
        "details" => {
            s.display = Some(Display::Flex);
            s.flex_direction = Some(FlexDirection::Column);
        }
        "summary" => {
            s.display = Some(Display::Flex);
            s.align_items = Some(AlignItems::Center);
            s.cursor = Some(Cursor::Pointer);
            s.font_weight = Some(FontWeight::SemiBold);
        }
        "dialog" => {
            s.display = Some(Display::Flex);
            s.flex_direction = Some(FlexDirection::Column);
            s.padding = Edges::all(Dimension::Px(20.0));
            s.border_radius = Some(12.0);
            s.background_color = Some(Color::rgb(30, 41, 59));
            s.color = Some(Color::WHITE);
        }
        "pre" => {
            s.display = Some(Display::Block);
            s.font_family = Some(FontFamily::Mono);
            s.white_space = Some(WhiteSpace::Pre);
            s.padding = Edges::all(Dimension::Px(12.0));
            s.border_radius = Some(8.0);
            s.background_color = Some(Color::rgb(15, 23, 42));
        }
        "code" => {
            s.display = Some(Display::Inline);
            s.font_family = Some(FontFamily::Mono);
            s.font_size = Some(13.0);
        }
        "blockquote" => {
            s.display = Some(Display::Block);
            s.padding = Edges {
                top: Some(Dimension::Px(4.0)),
                right: None,
                bottom: Some(Dimension::Px(4.0)),
                left: Some(Dimension::Px(16.0)),
            };
            s.border_widths = BorderWidths {
                left: Some(4.0),
                ..BorderWidths::default()
            };
            s.border_color = Some(Color::rgb(100, 116, 139));
        }
        "hr" => {
            s.display = Some(Display::Block);
            s.width = Some(Dimension::Percent(100.0));
            s.height = Some(Dimension::Px(1.0));
            s.margin = Edges::xy(Dimension::Px(0.0), Dimension::Px(8.0));
        }
        "progress" => {
            s.display = Some(Display::Block);
            s.width = Some(Dimension::Px(180.0));
            s.height = Some(Dimension::Px(12.0));
            s.border_radius = Some(9999.0);
        }
        "select" => {
            s.display = Some(Display::Flex);
            s.align_items = Some(AlignItems::Center);
            s.padding = Edges::xy(Dimension::Px(10.0), Dimension::Px(6.0));
            s.border_width = Some(1.0);
            s.border_radius = Some(6.0);
            s.cursor = Some(Cursor::Pointer);
        }
        _ => {}
    }
    s
}
