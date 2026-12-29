use std::collections::HashMap;
use std::sync::Arc;

use rusty_style::{
    AlignItems, AlignSelf, Color, CssCombinator, CssRule, CssSelectorPart, CssStylesheet,
    Dimension, Display, Edges, FlexDirection, FlexWrap, FontWeight, GridTrack, JustifyContent,
    NativeStyle, Overflow, PointerEvents, Position, PseudoSelector, TextAlign, Visibility,
};
use taffy::prelude::*;

use crate::font::FontEngine;
use crate::gpu::types::GpuSurface;
use crate::vdom::VNode;

/// Inheritable CSS typography properties propagated down the layout tree.
#[derive(Debug, Clone)]
pub struct InheritedStyle {
    pub color: Color,
    pub font_size: f32,
    pub font_weight: FontWeight,
    pub line_height: Option<f32>,
    pub text_align: TextAlign,
    pub letter_spacing: f32,
    pub underline: bool,
    pub line_through: bool,
}

impl Default for InheritedStyle {
    fn default() -> Self {
        Self {
            color: Color::rgb(241, 245, 249),
            font_size: 16.0,
            font_weight: FontWeight::Normal,
            line_height: None,
            text_align: TextAlign::Left,
            letter_spacing: 0.0,
            underline: false,
            line_through: false,
        }
    }
}

impl InheritedStyle {
    pub fn apply(&self, style: &NativeStyle) -> Self {
        Self {
            color: style.color.unwrap_or(self.color),
            font_size: style.font_size.unwrap_or(self.font_size),
            font_weight: style.font_weight.unwrap_or(self.font_weight),
            line_height: style.line_height.or(self.line_height),
            text_align: style.text_align.unwrap_or(self.text_align),
            letter_spacing: style.letter_spacing.unwrap_or(self.letter_spacing),
            underline: style.text_decoration_underline.unwrap_or(self.underline),
            line_through: style
                .text_decoration_line_through
                .unwrap_or(self.line_through),
        }
    }
}

#[derive(Debug, Clone)]
pub enum ComputedNodeKind {
    Element { tag: String },
    Text(String),
}

/// Flattened, laid-out node with absolute logical coordinates for hit-testing and painting.
pub struct ComputedNode {
    pub id: usize,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub content_x: f32,
    pub content_y: f32,
    pub content_width: f32,
    pub content_height: f32,
    pub(crate) subtree_bounds: [f32; 4],
    pub kind: ComputedNodeKind,
    pub style: NativeStyle,
    pub inherited: InheritedStyle,
    pub attrs: HashMap<String, String>,
    pub disabled: bool,
    pub checked: Option<bool>,
    pub tab_index: Option<i32>,
    pub on_click: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_change: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub on_change_checked: Option<Arc<dyn Fn(bool) + Send + Sync>>,
    pub on_submit: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_key_down: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub on_key_up: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub on_focus: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_blur: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_mouse_enter: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_mouse_leave: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_double_click: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_mouse_down: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_mouse_up: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_scroll: Option<Arc<dyn Fn(f32, f32) + Send + Sync>>,
    pub sibling_index: usize,
    pub sibling_count: usize,
    pub is_group_host: bool,
    pub scroll_offset_x: f32,
    pub scroll_offset_y: f32,
    pub content_scroll_width: f32,
    pub content_scroll_height: f32,
    pub gpu_surface: Option<GpuSurface>,
    pub input_value: Option<String>,
    pub placeholder: Option<String>,
    pub input_type: Option<String>,
    pub text_lines: Vec<String>,
    pub line_height: f32,
    pub focus_key: String,
    pub hidden: bool,
}

impl ComputedNode {
    pub fn tag(&self) -> Option<&str> {
        match &self.kind {
            ComputedNodeKind::Element { tag } => Some(tag.as_str()),
            ComputedNodeKind::Text(_) => None,
        }
    }

    pub fn is_input(&self) -> bool {
        matches!(self.tag(), Some("input" | "textarea"))
    }

    pub fn is_clips_children(&self) -> bool {
        matches!(
            self.style.overflow_x,
            Some(Overflow::Hidden | Overflow::Scroll | Overflow::Auto | Overflow::Clip)
        ) || matches!(
            self.style.overflow_y,
            Some(Overflow::Hidden | Overflow::Scroll | Overflow::Auto | Overflow::Clip)
        )
    }

    pub fn contains_point(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.width && py >= self.y && py <= self.y + self.height
    }
}

/// Complete layout tree computed by Taffy for one frame.
pub struct LayoutTree {
    pub nodes: Vec<ComputedNode>,
    pub root: Option<usize>,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub content_height: f32,
    pub background_color: Color,
}

impl Default for LayoutTree {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            root: None,
            viewport_width: 0.0,
            viewport_height: 0.0,
            content_height: 0.0,
            background_color: Color::rgb(15, 23, 42),
        }
    }
}

impl LayoutTree {
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn max_scroll_y(&self) -> f32 {
        (self.content_height - self.viewport_height).max(0.0)
    }

    pub fn has_gpu_surface(&self) -> bool {
        self.nodes
            .iter()
            .any(|n| !n.hidden && n.gpu_surface.is_some())
    }

    /// Hit-test a logical viewport coordinate `(x, y)` adjusted by `scroll_y`.
    /// Returns the topmost visible node containing the point, respecting `z_index`,
    /// `pointer-events`, `visibility`, and nested scroll offsets.
    pub fn hit_test(&self, x: f32, y: f32, scroll_y: f32) -> Option<usize> {
        let root = self.root?;
        let world_y = y + scroll_y;
        self.hit_test_node(root, x, world_y, None, PointerEvents::Auto)
    }

    fn hit_test_node(
        &self,
        node_id: usize,
        px: f32,
        py: f32,
        clip: Option<[f32; 4]>,
        inherited_pointer_events: PointerEvents,
    ) -> Option<usize> {
        let node = self.nodes.get(node_id)?;
        if node.hidden
            || node.style.opacity.unwrap_or(1.0) <= 0.001
            || node.style.visibility == Some(Visibility::Hidden)
        {
            return None;
        }
        if let Some([cx, cy, cw, ch]) = clip
            && (px < cx || px > cx + cw || py < cy || py > cy + ch)
        {
            return None;
        }
        if !node.contains_point(px, py) {
            return None;
        }

        let effective_pe = node
            .style
            .pointer_events
            .unwrap_or(inherited_pointer_events);
        let child_clip = if node.is_clips_children() {
            let own = [node.x, node.y, node.width, node.height];
            Some(match clip {
                Some(parent) => intersect_rect(parent, own),
                None => own,
            })
        } else {
            clip
        };
        let next_px = px + node.scroll_offset_x;
        let next_py = py + node.scroll_offset_y;
        let shifted_clip = child_clip
            .map(|[cx, cy, cw, ch]| [cx + node.scroll_offset_x, cy + node.scroll_offset_y, cw, ch]);

        let mut order: Vec<(i32, usize, usize)> = node
            .children
            .iter()
            .enumerate()
            .map(|(dom_idx, &cid)| {
                let z = self.nodes[cid].style.z_index.unwrap_or(0);
                (z, dom_idx, cid)
            })
            .collect();
        order.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

        for (_, _, child_id) in order {
            if let Some(hit) =
                self.hit_test_node(child_id, next_px, next_py, shifted_clip, effective_pe)
            {
                return Some(hit);
            }
        }
        (effective_pe != PointerEvents::None).then_some(node_id)
    }

    /// Walk up from `node_id` to find the nearest interactive element (`on_click`, input, or
    /// submit button inside a form). Stops at disabled `<button>`/`<input>` controls so callers
    /// see `disabled == true` instead of bubbling to a parent `on_click`.
    pub fn find_interactive_ancestor(&self, node_id: usize) -> Option<usize> {
        let mut cur = Some(node_id);
        while let Some(id) = cur {
            let node = self.nodes.get(id)?;
            if !node.hidden {
                let is_disabled_control =
                    node.disabled && (node.tag() == Some("button") || node.is_input());
                let is_summary_toggle = node.tag() == Some("summary")
                    && node
                        .parent
                        .and_then(|pid| self.nodes.get(pid))
                        .is_some_and(|p| p.tag() == Some("details"));
                if is_disabled_control
                    || node.on_click.is_some()
                    || node.is_input()
                    || is_summary_toggle
                    || self.should_submit_form(id)
                {
                    return Some(id);
                }
            }
            cur = node.parent;
        }
        None
    }

    /// Find the nearest enclosing `<form>` ancestor that has an `on_submit` handler.
    pub fn find_enclosing_form(&self, node_id: usize) -> Option<usize> {
        let mut cur = Some(node_id);
        while let Some(id) = cur {
            let node = self.nodes.get(id)?;
            if node.tag() == Some("form") && node.on_submit.is_some() {
                return Some(id);
            }
            cur = node.parent;
        }
        None
    }

    /// Return true if clicking `node_id` should trigger its enclosing `<form>`'s `on_submit`.
    pub fn should_submit_form(&self, node_id: usize) -> bool {
        let Some(node) = self.nodes.get(node_id) else {
            return false;
        };
        if node.disabled || node.tag() != Some("button") {
            return false;
        }
        if self.find_enclosing_form(node_id).is_none() {
            return false;
        }
        let btn_type = node
            .input_type
            .as_deref()
            .or_else(|| node.attrs.get("type").map(String::as_str))
            .map(|s| s.trim().to_ascii_lowercase());
        match btn_type.as_deref() {
            Some("submit") => true,
            Some("button" | "reset") => false,
            Some(_) | None => node.on_click.is_none(),
        }
    }

    /// Collect all visible non-empty text strings in document order.
    pub fn text_content(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(root) = self.root {
            self.collect_texts(root, &mut out);
        }
        out
    }

    fn collect_texts(&self, node_id: usize, out: &mut Vec<String>) {
        let Some(node) = self.nodes.get(node_id) else {
            return;
        };
        if node.hidden {
            return;
        }
        match &node.kind {
            ComputedNodeKind::Text(t) => {
                let trimmed = t.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_string());
                }
            }
            ComputedNodeKind::Element { .. } => {
                if let Some(ref val) = node.input_value
                    && !val.is_empty()
                {
                    out.push(val.clone());
                }
                for &child in &node.children {
                    self.collect_texts(child, out);
                }
            }
        }
    }

    /// Concatenate all visible text inside `node_id` and its descendants.
    pub fn collect_subtree_text(&self, node_id: usize) -> String {
        let mut parts = Vec::new();
        self.collect_texts(node_id, &mut parts);
        parts.join(" ")
    }

    /// Find the most specific visible node whose text matches `needle`.
    /// Prefers exact trimmed matches before substring matches.
    pub fn find_node_by_text(&self, needle: &str) -> Option<usize> {
        let target = needle.trim();
        if target.is_empty() {
            return None;
        }

        // First pass: exact match on text nodes
        for node in &self.nodes {
            if node.hidden {
                continue;
            }
            if let ComputedNodeKind::Text(ref t) = node.kind
                && t.trim() == target
            {
                return Some(node.id);
            }
        }

        // Second pass: exact match on element subtree text (e.g. multi-span buttons/links)
        for node in self.nodes.iter().rev() {
            if node.hidden {
                continue;
            }
            if node.tag().is_some()
                && (node.on_click.is_some() || self.should_submit_form(node.id))
                && self.collect_subtree_text(node.id).trim() == target
            {
                return Some(node.id);
            }
        }

        // Third pass: substring match on text nodes
        for node in &self.nodes {
            if node.hidden {
                continue;
            }
            if let ComputedNodeKind::Text(ref t) = node.kind
                && t.contains(target)
            {
                return Some(node.id);
            }
        }

        // Fourth pass: substring match on clickable element subtree text
        for node in self.nodes.iter().rev() {
            if node.hidden {
                continue;
            }
            if node.tag().is_some()
                && (node.on_click.is_some() || self.should_submit_form(node.id))
                && self.collect_subtree_text(node.id).contains(target)
            {
                return Some(node.id);
            }
        }

        None
    }
}

pub(crate) fn intersect_rect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let x1 = a[0].max(b[0]);
    let y1 = a[1].max(b[1]);
    let x2 = (a[0] + a[2]).min(b[0] + b[2]);
    let y2 = (a[1] + a[3]).min(b[1] + b[3]);
    [x1, y1, (x2 - x1).max(0.0), (y2 - y1).max(0.0)]
}

fn union_rect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let a_empty = a[2] <= 0.0 || a[3] <= 0.0;
    let b_empty = b[2] <= 0.0 || b[3] <= 0.0;
    if a_empty {
        return b;
    }
    if b_empty {
        return a;
    }
    let x1 = a[0].min(b[0]);
    let y1 = a[1].min(b[1]);
    let x2 = (a[0] + a[2]).max(b[0] + b[2]);
    let y2 = (a[1] + a[3]).max(b[1] + b[3]);
    [x1, y1, (x2 - x1).max(0.0), (y2 - y1).max(0.0)]
}

pub(crate) fn expand_shadow_bounds(
    style: &NativeStyle,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    extra_pad: f32,
) -> [f32; 4] {
    let mut x0 = x - extra_pad;
    let mut y0 = y - extra_pad;
    let mut x1 = x + w + extra_pad;
    let mut y1 = y + h + extra_pad;
    for shadow in style.effective_box_shadows() {
        if shadow.inset {
            continue;
        }
        let pad = (shadow.spread + shadow.blur.max(0.0) * 0.5).max(0.0);
        x0 = x0.min(x + shadow.offset_x - pad);
        y0 = y0.min(y + shadow.offset_y - pad);
        x1 = x1.max(x + w + shadow.offset_x + pad);
        y1 = y1.max(y + h + shadow.offset_y + pad);
    }
    [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
}

enum MeasureKind {
    Text {
        content: String,
        font_size: f32,
        font_weight: FontWeight,
        line_height: Option<f32>,
        letter_spacing: f32,
    },
    Input {
        display_text: String,
        placeholder_text: Option<String>,
        font_size: f32,
        font_weight: FontWeight,
        line_height: Option<f32>,
        letter_spacing: f32,
        is_textarea: bool,
    },
    Intrinsic {
        width: Option<f32>,
        height: f32,
    },
}

struct DraftNode {
    kind: ComputedNodeKind,
    style: NativeStyle,
    inherited: InheritedStyle,
    attrs: HashMap<String, String>,
    disabled: bool,
    checked: Option<bool>,
    tab_index: Option<i32>,
    on_click: Option<Arc<dyn Fn() + Send + Sync>>,
    on_change: Option<Arc<dyn Fn(String) + Send + Sync>>,
    on_change_checked: Option<Arc<dyn Fn(bool) + Send + Sync>>,
    on_submit: Option<Arc<dyn Fn() + Send + Sync>>,
    on_key_down: Option<Arc<dyn Fn(String) + Send + Sync>>,
    on_key_up: Option<Arc<dyn Fn(String) + Send + Sync>>,
    on_focus: Option<Arc<dyn Fn() + Send + Sync>>,
    on_blur: Option<Arc<dyn Fn() + Send + Sync>>,
    on_mouse_enter: Option<Arc<dyn Fn() + Send + Sync>>,
    on_mouse_leave: Option<Arc<dyn Fn() + Send + Sync>>,
    on_double_click: Option<Arc<dyn Fn() + Send + Sync>>,
    on_mouse_down: Option<Arc<dyn Fn() + Send + Sync>>,
    on_mouse_up: Option<Arc<dyn Fn() + Send + Sync>>,
    on_scroll: Option<Arc<dyn Fn(f32, f32) + Send + Sync>>,
    sibling_index: usize,
    sibling_count: usize,
    is_group_host: bool,
    gpu_surface: Option<GpuSurface>,
    input_value: Option<String>,
    placeholder: Option<String>,
    input_type: Option<String>,
    focus_key: String,
    hidden: bool,
    children: Vec<NodeId>,
}

struct AncestorInfo {
    tag: String,
    id: Option<String>,
    classes: Vec<String>,
    sibling_index: usize,
    sibling_count: usize,
}

fn element_info(
    tag_lower: &str,
    attrs: &HashMap<String, String>,
    sibling_index: usize,
    sibling_count: usize,
) -> AncestorInfo {
    let id = attrs
        .get("id")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let classes = attrs
        .get("class")
        .or_else(|| attrs.get("className"))
        .map(|s| s.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default();
    AncestorInfo {
        tag: tag_lower.to_string(),
        id,
        classes,
        sibling_index,
        sibling_count,
    }
}

pub(crate) fn is_bool_attr_open(attrs: &HashMap<String, String>) -> bool {
    match attrs.get("open") {
        None => false,
        Some(v) => {
            let trimmed = v.trim();
            !(trimmed.eq_ignore_ascii_case("false") || trimmed == "0")
        }
    }
}

fn parse_svg_dimension_attr(attrs: &HashMap<String, String>, key: &str) -> Option<f32> {
    attrs
        .get(key)
        .and_then(|s| s.trim().trim_end_matches("px").parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
}

fn selector_part_matches(part: &CssSelectorPart, info: &AncestorInfo, is_target: bool) -> bool {
    if let Some(ref tag) = part.tag
        && info.tag != *tag
    {
        return false;
    }
    if let Some(ref id) = part.id
        && info.id.as_deref() != Some(id.as_str())
    {
        return false;
    }
    for cls in &part.classes {
        if !info.classes.iter().any(|c| c == cls) {
            return false;
        }
    }
    match part.pseudo {
        None => true,
        Some(PseudoSelector::FirstChild) => info.sibling_count > 0 && info.sibling_index == 0,
        Some(PseudoSelector::LastChild) => {
            info.sibling_count > 0 && info.sibling_index + 1 == info.sibling_count
        }
        Some(PseudoSelector::NthChildOdd) => {
            info.sibling_count > 0 && info.sibling_index.is_multiple_of(2)
        }
        Some(PseudoSelector::NthChildEven) => {
            info.sibling_count > 0 && !info.sibling_index.is_multiple_of(2)
        }
        Some(
            PseudoSelector::Hover
            | PseudoSelector::Focus
            | PseudoSelector::Active
            | PseudoSelector::Disabled,
        ) => is_target,
    }
}

fn match_segments_prefix(
    segments: &[(CssSelectorPart, Option<CssCombinator>)],
    seg_idx: usize,
    ancestors: &[AncestorInfo],
    anc_len: usize,
) -> bool {
    let (ref part, comb_opt) = segments[seg_idx];
    let comb = comb_opt.unwrap_or(CssCombinator::Descendant);
    match comb {
        CssCombinator::Child => {
            if anc_len == 0 {
                return false;
            }
            let idx = anc_len - 1;
            if !selector_part_matches(part, &ancestors[idx], false) {
                return false;
            }
            seg_idx == 0 || match_segments_prefix(segments, seg_idx - 1, ancestors, idx)
        }
        CssCombinator::Descendant => {
            for idx in (0..anc_len).rev() {
                if selector_part_matches(part, &ancestors[idx], false)
                    && (seg_idx == 0
                        || match_segments_prefix(segments, seg_idx - 1, ancestors, idx))
                {
                    return true;
                }
            }
            false
        }
    }
}

fn rule_matches(rule: &CssRule, target: &AncestorInfo, ancestors: &[AncestorInfo]) -> bool {
    let Some((last_part, _)) = rule.segments.last() else {
        return false;
    };
    if !selector_part_matches(last_part, target, true) {
        return false;
    }
    if rule.segments.len() == 1 {
        return true;
    }
    match_segments_prefix(
        &rule.segments,
        rule.segments.len() - 2,
        ancestors,
        ancestors.len(),
    )
}

fn merge_interactive_slot(slot: &mut Option<Box<NativeStyle>>, overlay: &NativeStyle) {
    match slot {
        Some(existing) => **existing = existing.merge(overlay),
        None => *slot = Some(Box::new(overlay.clone())),
    }
}

fn apply_matching_rules(
    style: &mut NativeStyle,
    stylesheet: &CssStylesheet,
    target: &AncestorInfo,
    ancestors: &[AncestorInfo],
    viewport_w: f32,
) {
    if stylesheet.rules.is_empty() {
        return;
    }
    let mut matched: Vec<((u16, u16, u16), usize, &CssRule)> = stylesheet
        .rules
        .iter()
        .enumerate()
        .filter(|(_, rule)| rule_matches(rule, target, ancestors))
        .map(|(idx, rule)| (rule.specificity, idx, rule))
        .collect();
    if matched.is_empty() {
        return;
    }
    matched.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for (_, _, rule) in matched {
        let rule_style = rule.style.resolve_for_viewport(viewport_w);
        match rule.segments.last().and_then(|(p, _)| p.pseudo) {
            Some(PseudoSelector::Hover) => merge_interactive_slot(&mut style.hover, &rule_style),
            Some(PseudoSelector::Focus) => merge_interactive_slot(&mut style.focus, &rule_style),
            Some(PseudoSelector::Active) => merge_interactive_slot(&mut style.active, &rule_style),
            Some(PseudoSelector::Disabled) => {
                merge_interactive_slot(&mut style.disabled, &rule_style);
            }
            None
            | Some(
                PseudoSelector::FirstChild
                | PseudoSelector::LastChild
                | PseudoSelector::NthChildOdd
                | PseudoSelector::NthChildEven,
            ) => {
                *style = style.merge(&rule_style);
            }
        }
    }
}

fn apply_structural_variants(
    mut style: NativeStyle,
    sibling_index: usize,
    sibling_count: usize,
    viewport_w: f32,
) -> NativeStyle {
    if sibling_count == 0 {
        return style;
    }
    if sibling_index.is_multiple_of(2)
        && let Some(odd) = style.odd_child.clone()
    {
        style = style.merge(&odd.resolve_for_viewport(viewport_w));
    }
    if !sibling_index.is_multiple_of(2)
        && let Some(even) = style.even_child.clone()
    {
        style = style.merge(&even.resolve_for_viewport(viewport_w));
    }
    if sibling_index == 0
        && let Some(first) = style.first_child.clone()
    {
        style = style.merge(&first.resolve_for_viewport(viewport_w));
    }
    if sibling_index + 1 == sibling_count
        && let Some(last) = style.last_child.clone()
    {
        style = style.merge(&last.resolve_for_viewport(viewport_w));
    }
    style
}

struct FlattenedChild<'v> {
    node: &'v VNode,
    parent_path: String,
    dom_index: usize,
    child_hidden: bool,
    counted_element: bool,
}

struct LayoutBuilder<'a> {
    taffy: TaffyTree<MeasureKind>,
    drafts: HashMap<NodeId, DraftNode>,
    viewport_w: f32,
    viewport_h: f32,
    stylesheet: Option<&'a CssStylesheet>,
    node_scrolls: &'a HashMap<String, (f32, f32)>,
    details_open: &'a HashMap<String, bool>,
    ancestors: Vec<AncestorInfo>,
}

impl<'a> LayoutBuilder<'a> {
    fn new(
        viewport_w: f32,
        viewport_h: f32,
        stylesheet: Option<&'a CssStylesheet>,
        node_scrolls: &'a HashMap<String, (f32, f32)>,
        details_open: &'a HashMap<String, bool>,
    ) -> Self {
        Self {
            taffy: TaffyTree::new(),
            drafts: HashMap::new(),
            viewport_w,
            viewport_h,
            stylesheet,
            node_scrolls,
            details_open,
            ancestors: Vec::new(),
        }
    }

    fn flatten_children<'v>(
        &self,
        children: &'v [VNode],
        parent_path: &str,
        parent_hidden: bool,
        details_closed: bool,
        out: &mut Vec<FlattenedChild<'v>>,
    ) {
        for (i, child) in children.iter().enumerate() {
            match child {
                VNode::Empty => {}
                VNode::Fragment(items) => {
                    let frag_path = format!("{parent_path}/f{i}");
                    self.flatten_children(items, &frag_path, parent_hidden, details_closed, out);
                }
                VNode::Text(_) => {
                    out.push(FlattenedChild {
                        node: child,
                        parent_path: parent_path.to_string(),
                        dom_index: i,
                        child_hidden: parent_hidden || details_closed,
                        counted_element: false,
                    });
                }
                VNode::Element(elem) => {
                    let tag_lower = elem.tag.to_ascii_lowercase();
                    let hidden_by_details = details_closed && tag_lower != "summary";
                    let hidden_by_dialog = tag_lower == "dialog" && !is_bool_attr_open(&elem.attrs);
                    let child_hidden = parent_hidden || hidden_by_details || hidden_by_dialog;
                    let display_none = elem.style.resolve_for_viewport(self.viewport_w).display
                        == Some(Display::None);
                    let counted_element = !child_hidden && !display_none;
                    out.push(FlattenedChild {
                        node: child,
                        parent_path: parent_path.to_string(),
                        dom_index: i,
                        child_hidden,
                        counted_element,
                    });
                }
            }
        }
    }

    fn build_children(
        &mut self,
        children: &[VNode],
        inherited: &InheritedStyle,
        parent_path: &str,
        parent_hidden: bool,
        details_closed: bool,
        out: &mut Vec<NodeId>,
    ) {
        let mut flat = Vec::new();
        self.flatten_children(
            children,
            parent_path,
            parent_hidden,
            details_closed,
            &mut flat,
        );
        let sibling_count = flat.iter().filter(|c| c.counted_element).count();
        let mut visible_idx = 0usize;
        for entry in flat {
            let (sib_idx, sib_cnt) = if entry.counted_element {
                let idx = visible_idx;
                visible_idx += 1;
                (idx, sibling_count)
            } else {
                (0, 0)
            };
            if let Some(id) = self.build_node(
                entry.node,
                inherited,
                &entry.parent_path,
                entry.dom_index,
                entry.child_hidden,
                sib_idx,
                sib_cnt,
            ) {
                out.push(id);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_node(
        &mut self,
        node: &VNode,
        parent_inherited: &InheritedStyle,
        parent_path: &str,
        index: usize,
        parent_hidden: bool,
        sibling_index: usize,
        sibling_count: usize,
    ) -> Option<NodeId> {
        match node {
            VNode::Empty | VNode::Fragment(_) => None,
            VNode::Text(content) => {
                let focus_key = format!("{parent_path}/t{index}");
                let style = Style::default();
                let ctx = MeasureKind::Text {
                    content: content.clone(),
                    font_size: parent_inherited.font_size,
                    font_weight: parent_inherited.font_weight,
                    line_height: parent_inherited.line_height,
                    letter_spacing: parent_inherited.letter_spacing,
                };
                let taffy_id = self
                    .taffy
                    .new_leaf_with_context(style, ctx)
                    .expect("failed to allocate taffy text leaf");
                self.drafts.insert(
                    taffy_id,
                    DraftNode {
                        kind: ComputedNodeKind::Text(content.clone()),
                        style: NativeStyle::default(),
                        inherited: parent_inherited.clone(),
                        attrs: HashMap::new(),
                        disabled: false,
                        checked: None,
                        tab_index: None,
                        on_click: None,
                        on_change: None,
                        on_change_checked: None,
                        on_submit: None,
                        on_key_down: None,
                        on_key_up: None,
                        on_focus: None,
                        on_blur: None,
                        on_mouse_enter: None,
                        on_mouse_leave: None,
                        on_double_click: None,
                        on_mouse_down: None,
                        on_mouse_up: None,
                        on_scroll: None,
                        sibling_index: 0,
                        sibling_count: 0,
                        is_group_host: false,
                        gpu_surface: None,
                        input_value: None,
                        placeholder: None,
                        input_type: None,
                        focus_key,
                        hidden: parent_hidden,
                        children: Vec::new(),
                    },
                );
                Some(taffy_id)
            }
            VNode::Element(elem) => {
                let tag_lower = elem.tag.to_ascii_lowercase();
                let mut resolved_style = elem.style.resolve_for_viewport(self.viewport_w);
                let target_info =
                    element_info(&tag_lower, &elem.attrs, sibling_index, sibling_count);
                if let Some(sheet) = self.stylesheet {
                    apply_matching_rules(
                        &mut resolved_style,
                        sheet,
                        &target_info,
                        &self.ancestors,
                        self.viewport_w,
                    );
                }
                resolved_style = apply_structural_variants(
                    resolved_style,
                    sibling_index,
                    sibling_count,
                    self.viewport_w,
                );
                let focus_key = if let Some(k) = elem
                    .key
                    .as_deref()
                    .or_else(|| elem.attrs.get("id").map(String::as_str))
                {
                    format!("{parent_path}/{}:{k}", elem.tag)
                } else if let Some(ph) = elem.placeholder.as_deref() {
                    format!("{parent_path}/{}:{index}:{ph}", elem.tag)
                } else {
                    format!("{parent_path}/{}:{index}", elem.tag)
                };
                let is_group_host = resolved_style.group == Some(true);
                let is_dialog = tag_lower == "dialog";
                let is_dialog_open = is_dialog && is_bool_attr_open(&elem.attrs);
                let is_details = tag_lower == "details";
                let is_details_open = is_details
                    && self
                        .details_open
                        .get(&focus_key)
                        .copied()
                        .unwrap_or_else(|| is_bool_attr_open(&elem.attrs));
                let details_children_closed = is_details && !is_details_open;
                if is_dialog_open {
                    if resolved_style.position.is_none() {
                        resolved_style.position = Some(Position::Fixed);
                    }
                    if resolved_style.z_index.is_none() {
                        resolved_style.z_index = Some(50);
                    }
                }
                let hidden = parent_hidden
                    || resolved_style.display == Some(Display::None)
                    || (is_dialog && !is_dialog_open);
                let inherited = parent_inherited.apply(&resolved_style);

                let mut taffy_style =
                    to_taffy_style(&resolved_style, self.viewport_w, self.viewport_h);
                if hidden {
                    taffy_style.display = taffy::Display::None;
                }
                let lower_input_type = elem
                    .input_type
                    .as_deref()
                    .or_else(|| elem.attrs.get("type").map(String::as_str))
                    .map(|s| s.trim().to_ascii_lowercase());

                let is_svg = tag_lower == "svg";
                if is_svg {
                    let (_, _, vb_w, vb_h) =
                        crate::svg::parse_svg_view_box(&elem.attrs, 24.0, 24.0);
                    if resolved_style.width.is_none() {
                        let w = parse_svg_dimension_attr(&elem.attrs, "width").unwrap_or(vb_w);
                        taffy_style.size.width = length(w.max(0.0));
                    }
                    if resolved_style.height.is_none() {
                        let h = parse_svg_dimension_attr(&elem.attrs, "height").unwrap_or(vb_h);
                        taffy_style.size.height = length(h.max(0.0));
                    }
                }

                let is_select_with_children = tag_lower == "select" && !elem.children.is_empty();
                let intrinsic = match (tag_lower.as_str(), lower_input_type.as_deref()) {
                    ("input", Some("checkbox" | "radio")) => {
                        if resolved_style.width.is_none() {
                            taffy_style.size.width = length(18.0_f32);
                        }
                        if resolved_style.height.is_none() {
                            taffy_style.size.height = length(18.0_f32);
                        }
                        Some((Some(18.0), 18.0))
                    }
                    ("input", Some("range")) => Some((Some(160.0), 24.0)),
                    ("select", _) if !is_select_with_children => Some((Some(160.0), 36.0)),
                    ("select", _) => {
                        if resolved_style.width.is_none() {
                            taffy_style.size.width = length(160.0_f32);
                        }
                        if resolved_style.height.is_none() {
                            taffy_style.size.height = length(36.0_f32);
                        }
                        None
                    }
                    ("hr", _) => {
                        if resolved_style.width.is_none() {
                            taffy_style.size.width = percent(1.0_f32);
                        }
                        Some((None, 2.0))
                    }
                    ("progress", _) => {
                        if resolved_style.width.is_none() {
                            taffy_style.size.width = length(180.0_f32);
                        }
                        if resolved_style.height.is_none() {
                            taffy_style.size.height = length(12.0_f32);
                        }
                        Some((Some(180.0), 12.0))
                    }
                    ("img", _) => {
                        if resolved_style.width.is_none()
                            && resolved_style.height.is_none()
                            && let Some(src) = elem.attrs.get("src")
                        {
                            let (iw, ih) = crate::image_cache::load_image(src)
                                .map(|pm| (pm.width() as f32, pm.height() as f32))
                                .unwrap_or((100.0, 100.0));
                            taffy_style.size.width = length(iw);
                            taffy_style.size.height = length(ih);
                            Some((Some(iw), ih))
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                let is_input = tag_lower == "input" || tag_lower == "textarea";

                let (taffy_id, child_ids) = if let Some((width, height)) = intrinsic {
                    let id = self
                        .taffy
                        .new_leaf_with_context(
                            taffy_style,
                            MeasureKind::Intrinsic { width, height },
                        )
                        .expect("failed to allocate taffy intrinsic leaf");
                    (id, Vec::new())
                } else if is_select_with_children || is_svg {
                    // Keep <option> and <svg> primitive children attached (hidden from layout,
                    // hit-testing, and text collection) so renderers can inspect their attributes.
                    self.ancestors.push(target_info);
                    let mut child_ids = Vec::new();
                    self.build_children(
                        &elem.children,
                        &inherited,
                        &focus_key,
                        true,
                        false,
                        &mut child_ids,
                    );
                    self.ancestors.pop();
                    let id = self
                        .taffy
                        .new_with_children(taffy_style, &child_ids)
                        .expect("failed to allocate taffy select/svg node");
                    (id, child_ids)
                } else if is_input {
                    let display_text = elem
                        .value
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .or(elem.placeholder.as_deref())
                        .unwrap_or(" ")
                        .to_string();
                    let ctx = MeasureKind::Input {
                        display_text,
                        placeholder_text: elem.placeholder.clone(),
                        font_size: inherited.font_size,
                        font_weight: inherited.font_weight,
                        line_height: inherited.line_height,
                        letter_spacing: inherited.letter_spacing,
                        is_textarea: tag_lower == "textarea",
                    };
                    let id = self
                        .taffy
                        .new_leaf_with_context(taffy_style, ctx)
                        .expect("failed to allocate taffy input leaf");
                    (id, Vec::new())
                } else {
                    self.ancestors.push(target_info);
                    let mut child_ids = Vec::new();
                    self.build_children(
                        &elem.children,
                        &inherited,
                        &focus_key,
                        hidden,
                        details_children_closed,
                        &mut child_ids,
                    );
                    self.ancestors.pop();
                    let id = self
                        .taffy
                        .new_with_children(taffy_style, &child_ids)
                        .expect("failed to allocate taffy element node");
                    (id, child_ids)
                };

                self.drafts.insert(
                    taffy_id,
                    DraftNode {
                        kind: ComputedNodeKind::Element {
                            tag: elem.tag.clone(),
                        },
                        style: resolved_style,
                        inherited,
                        attrs: elem.attrs.clone(),
                        disabled: elem.disabled,
                        checked: elem.checked,
                        tab_index: elem.tab_index,
                        on_click: elem.on_click.clone(),
                        on_change: elem.on_change.clone(),
                        on_change_checked: elem.on_change_checked.clone(),
                        on_submit: elem.on_submit.clone(),
                        on_key_down: elem.on_key_down.clone(),
                        on_key_up: elem.on_key_up.clone(),
                        on_focus: elem.on_focus.clone(),
                        on_blur: elem.on_blur.clone(),
                        on_mouse_enter: elem.on_mouse_enter.clone(),
                        on_mouse_leave: elem.on_mouse_leave.clone(),
                        on_double_click: elem.on_double_click.clone(),
                        on_mouse_down: elem.on_mouse_down.clone(),
                        on_mouse_up: elem.on_mouse_up.clone(),
                        on_scroll: elem.on_scroll.clone(),
                        sibling_index,
                        sibling_count,
                        is_group_host,
                        gpu_surface: elem.gpu_surface.clone(),
                        input_value: elem.value.clone(),
                        placeholder: elem.placeholder.clone(),
                        input_type: elem.input_type.clone(),
                        focus_key,
                        hidden,
                        children: child_ids,
                    },
                );
                Some(taffy_id)
            }
        }
    }

    fn flatten(
        &mut self,
        taffy_id: NodeId,
        parent: Option<usize>,
        offset_x: f32,
        offset_y: f32,
        font_engine: &FontEngine,
        out: &mut Vec<ComputedNode>,
    ) -> usize {
        let layout = *self
            .taffy
            .layout(taffy_id)
            .expect("taffy layout missing for node");
        let draft = self
            .drafts
            .remove(&taffy_id)
            .expect("draft node missing during flatten");

        let is_centered_dialog = matches!(
            &draft.kind,
            ComputedNodeKind::Element { tag } if tag.eq_ignore_ascii_case("dialog")
        ) && !draft.hidden
            && draft.style.inset.is_empty();
        let (abs_x, abs_y) = if is_centered_dialog {
            (
                ((self.viewport_w - layout.size.width) * 0.5).max(0.0),
                ((self.viewport_h - layout.size.height) * 0.5).max(0.0),
            )
        } else {
            (offset_x + layout.location.x, offset_y + layout.location.y)
        };
        let content_x = abs_x + layout.padding.left + layout.border.left;
        let content_y = abs_y + layout.padding.top + layout.border.top;
        let content_width = (layout.size.width
            - layout.padding.left
            - layout.padding.right
            - layout.border.left
            - layout.border.right)
            .max(0.0);
        let content_height = (layout.size.height
            - layout.padding.top
            - layout.padding.bottom
            - layout.border.top
            - layout.border.bottom)
            .max(0.0);

        let is_input = matches!(&draft.kind, ComputedNodeKind::Element { tag } if tag == "input" || tag == "textarea");
        let focus_pad = if is_input { 2.0 } else { 0.0 };
        let base_bounds = expand_shadow_bounds(
            &draft.style,
            abs_x,
            abs_y,
            layout.size.width,
            layout.size.height,
            focus_pad,
        );
        let own_bounds = if let Some(ref hover) = draft.style.hover {
            union_rect(
                base_bounds,
                expand_shadow_bounds(
                    hover,
                    abs_x,
                    abs_y,
                    layout.size.width,
                    layout.size.height,
                    focus_pad,
                ),
            )
        } else {
            base_bounds
        };

        let line_height =
            FontEngine::resolve_line_height(draft.inherited.font_size, draft.inherited.line_height);
        let text_lines = match &draft.kind {
            ComputedNodeKind::Text(content) => font_engine.wrap_text(
                content,
                draft.inherited.font_size,
                draft.inherited.font_weight,
                draft.inherited.letter_spacing,
                Some((layout.size.width + 0.5).max(1.0)),
            ),
            ComputedNodeKind::Element { .. } => Vec::new(),
        };

        let (initial_scroll_x, initial_scroll_y) = self
            .node_scrolls
            .get(&draft.focus_key)
            .copied()
            .unwrap_or((0.0, 0.0));
        let id = out.len();
        out.push(ComputedNode {
            id,
            parent,
            children: Vec::new(),
            x: abs_x,
            y: abs_y,
            width: layout.size.width,
            height: layout.size.height,
            content_x,
            content_y,
            content_width,
            content_height,
            subtree_bounds: own_bounds,
            kind: draft.kind,
            style: draft.style,
            inherited: draft.inherited,
            attrs: draft.attrs,
            disabled: draft.disabled,
            checked: draft.checked,
            tab_index: draft.tab_index,
            on_click: draft.on_click,
            on_change: draft.on_change,
            on_change_checked: draft.on_change_checked,
            on_submit: draft.on_submit,
            on_key_down: draft.on_key_down,
            on_key_up: draft.on_key_up,
            on_focus: draft.on_focus,
            on_blur: draft.on_blur,
            on_mouse_enter: draft.on_mouse_enter,
            on_mouse_leave: draft.on_mouse_leave,
            on_double_click: draft.on_double_click,
            on_mouse_down: draft.on_mouse_down,
            on_mouse_up: draft.on_mouse_up,
            on_scroll: draft.on_scroll,
            sibling_index: draft.sibling_index,
            sibling_count: draft.sibling_count,
            is_group_host: draft.is_group_host,
            scroll_offset_x: initial_scroll_x,
            scroll_offset_y: initial_scroll_y,
            content_scroll_width: layout.size.width,
            content_scroll_height: layout.size.height,
            gpu_surface: draft.gpu_surface,
            input_value: draft.input_value,
            placeholder: draft.placeholder,
            input_type: draft.input_type,
            text_lines,
            line_height,
            focus_key: draft.focus_key,
            hidden: draft.hidden,
        });

        let clips = out[id].is_clips_children();
        let mut subtree_bounds = own_bounds;
        let mut max_child_right = 0.0f32;
        let mut max_child_bottom = 0.0f32;
        let mut has_visible_child = false;
        let mut child_indices = Vec::with_capacity(draft.children.len());
        for child_taffy_id in draft.children {
            let child_idx = self.flatten(child_taffy_id, Some(id), abs_x, abs_y, font_engine, out);
            if !out[child_idx].hidden {
                has_visible_child = true;
                let rel_x = out[child_idx].x - abs_x;
                let rel_y = out[child_idx].y - abs_y;
                let child_r = if out[child_idx].is_clips_children() {
                    rel_x + out[child_idx].width
                } else {
                    rel_x
                        + out[child_idx]
                            .content_scroll_width
                            .max(out[child_idx].width)
                };
                let child_b = if out[child_idx].is_clips_children() {
                    rel_y + out[child_idx].height
                } else {
                    rel_y
                        + out[child_idx]
                            .content_scroll_height
                            .max(out[child_idx].height)
                };
                max_child_right = max_child_right.max(child_r);
                max_child_bottom = max_child_bottom.max(child_b);
                if !clips {
                    subtree_bounds = union_rect(subtree_bounds, out[child_idx].subtree_bounds);
                }
            }
            child_indices.push(child_idx);
        }
        let content_scroll_width = if has_visible_child {
            (max_child_right + layout.padding.right + layout.border.right).max(layout.size.width)
        } else {
            layout.size.width
        };
        let content_scroll_height = if has_visible_child {
            (max_child_bottom + layout.padding.bottom + layout.border.bottom)
                .max(layout.size.height)
        } else {
            layout.size.height
        };
        let scrolls_x = matches!(
            out[id].style.overflow_x,
            Some(Overflow::Scroll | Overflow::Auto)
        );
        let scrolls_y = matches!(
            out[id].style.overflow_y,
            Some(Overflow::Scroll | Overflow::Auto)
        );
        out[id].scroll_offset_x = if scrolls_x {
            let max_x = (content_scroll_width - layout.size.width).max(0.0);
            out[id].scroll_offset_x.clamp(0.0, max_x)
        } else {
            0.0
        };
        out[id].scroll_offset_y = if scrolls_y {
            let max_y = (content_scroll_height - layout.size.height).max(0.0);
            out[id].scroll_offset_y.clamp(0.0, max_y)
        } else {
            0.0
        };
        out[id].content_scroll_width = content_scroll_width;
        out[id].content_scroll_height = content_scroll_height;
        out[id].children = child_indices;
        out[id].subtree_bounds = subtree_bounds;
        id
    }
}

/// Lay out a [`VNode`] tree against `(viewport_width, viewport_height)` logical pixels using Taffy.
pub fn compute_layout(
    root: &VNode,
    viewport_width: f32,
    viewport_height: f32,
    font_engine: &FontEngine,
) -> LayoutTree {
    compute_layout_with_scroll(
        root,
        viewport_width,
        viewport_height,
        font_engine,
        None,
        &HashMap::new(),
    )
}

/// Lay out a [`VNode`] tree with optional stylesheet `body` background fallback and per-node
/// scroll offsets for nested scroll containers.
pub fn compute_layout_with_scroll(
    root: &VNode,
    viewport_width: f32,
    viewport_height: f32,
    font_engine: &FontEngine,
    stylesheet: Option<&CssStylesheet>,
    node_scrolls: &HashMap<String, (f32, f32)>,
) -> LayoutTree {
    compute_layout_with_state(
        root,
        viewport_width,
        viewport_height,
        font_engine,
        stylesheet,
        node_scrolls,
        &HashMap::new(),
    )
}

/// Lay out a [`VNode`] tree with optional stylesheet `body` background fallback, per-node scroll
/// offsets, and interactive `<details>` open/closed overrides keyed by node `focus_key`.
pub fn compute_layout_with_state(
    root: &VNode,
    viewport_width: f32,
    viewport_height: f32,
    font_engine: &FontEngine,
    stylesheet: Option<&CssStylesheet>,
    node_scrolls: &HashMap<String, (f32, f32)>,
    details_open: &HashMap<String, bool>,
) -> LayoutTree {
    let viewport_w = viewport_width.max(1.0);
    let viewport_h = viewport_height.max(1.0);
    let default_bg = Color::rgb(15, 23, 42);
    let body_bg = stylesheet
        .and_then(|s| s.tags.get("body"))
        .and_then(|b| b.background_color);
    let fallback_bg = body_bg.unwrap_or(default_bg);

    let root_bg = match root {
        VNode::Element(elem) => elem
            .style
            .resolve_for_viewport(viewport_w)
            .background_color
            .unwrap_or(fallback_bg),
        _ => fallback_bg,
    };

    let mut builder = LayoutBuilder::new(
        viewport_w,
        viewport_h,
        stylesheet,
        node_scrolls,
        details_open,
    );
    let inherited = InheritedStyle::default();

    let effective_root_id = match root {
        VNode::Empty => None,
        VNode::Fragment(items) => {
            let mut children = Vec::new();
            builder.build_children(items, &inherited, "root", false, false, &mut children);
            if children.is_empty() {
                None
            } else {
                let id = builder
                    .taffy
                    .new_with_children(
                        Style {
                            display: taffy::Display::Flex,
                            flex_direction: taffy::FlexDirection::Column,
                            size: Size {
                                width: length(viewport_w),
                                height: auto(),
                            },
                            ..Default::default()
                        },
                        &children,
                    )
                    .expect("failed to create synthetic fragment root");
                builder.drafts.insert(
                    id,
                    DraftNode {
                        kind: ComputedNodeKind::Element {
                            tag: "div".to_string(),
                        },
                        style: NativeStyle::default(),
                        inherited,
                        attrs: HashMap::new(),
                        disabled: false,
                        checked: None,
                        tab_index: None,
                        on_click: None,
                        on_change: None,
                        on_change_checked: None,
                        on_submit: None,
                        on_key_down: None,
                        on_key_up: None,
                        on_focus: None,
                        on_blur: None,
                        on_mouse_enter: None,
                        on_mouse_leave: None,
                        on_double_click: None,
                        on_mouse_down: None,
                        on_mouse_up: None,
                        on_scroll: None,
                        sibling_index: 0,
                        sibling_count: 1,
                        is_group_host: false,
                        gpu_surface: None,
                        input_value: None,
                        placeholder: None,
                        input_type: None,
                        focus_key: "root".to_string(),
                        hidden: false,
                        children,
                    },
                );
                Some(id)
            }
        }
        _ => builder.build_node(root, &inherited, "root", 0, false, 0, 1),
    };

    let Some(root_taffy_id) = effective_root_id else {
        return LayoutTree {
            viewport_width: viewport_w,
            viewport_height: viewport_h,
            background_color: root_bg,
            ..Default::default()
        };
    };

    // Ensure root container fills viewport width when its width is unspecified.
    if let Ok(mut root_style) = builder.taffy.style(root_taffy_id).cloned()
        && root_style.size.width == auto()
    {
        root_style.size.width = length(viewport_w);
        let _ = builder.taffy.set_style(root_taffy_id, root_style);
    }

    builder
        .taffy
        .compute_layout_with_measure(
            root_taffy_id,
            Size {
                width: AvailableSpace::Definite(viewport_w),
                height: AvailableSpace::Definite(viewport_h),
            },
            |known, available, _node_id, ctx, _style| {
                let Some(ctx) = ctx else {
                    return Size::ZERO;
                };
                match ctx {
                    MeasureKind::Text {
                        content,
                        font_size,
                        font_weight,
                        line_height,
                        letter_spacing,
                    } => {
                        let max_w = match known.width {
                            Some(w) => Some(w),
                            None => match available.width {
                                AvailableSpace::Definite(w) => Some(w),
                                AvailableSpace::MinContent => Some(1.0),
                                AvailableSpace::MaxContent => None,
                            },
                        };
                        let (measured_w, measured_h, _) = font_engine.measure_wrapped(
                            content,
                            *font_size,
                            *font_weight,
                            *line_height,
                            *letter_spacing,
                            max_w,
                        );
                        Size {
                            width: known.width.unwrap_or(measured_w),
                            height: known.height.unwrap_or(measured_h),
                        }
                    }
                    MeasureKind::Input {
                        display_text,
                        placeholder_text,
                        font_size,
                        font_weight,
                        line_height,
                        letter_spacing,
                        is_textarea,
                    } => {
                        let lh = FontEngine::resolve_line_height(*font_size, *line_height);
                        let ph_w = placeholder_text
                            .as_deref()
                            .map(|ph| {
                                ph.split('\n')
                                    .map(|line| {
                                        font_engine.measure_line(
                                            line,
                                            *font_size,
                                            *font_weight,
                                            *letter_spacing,
                                        )
                                    })
                                    .fold(0.0f32, f32::max)
                            })
                            .unwrap_or(0.0);
                        if *is_textarea {
                            let default_w = ph_w.clamp(240.0, 400.0).ceil();
                            let width = known.width.unwrap_or(default_w);
                            let lines = font_engine.wrap_preserved_lines(
                                display_text,
                                *font_size,
                                *font_weight,
                                *letter_spacing,
                                width.max(1.0),
                            );
                            let default_h = (lines.len().max(3) as f32 * lh).ceil();
                            Size {
                                width,
                                height: known.height.unwrap_or(default_h),
                            }
                        } else {
                            let default_w = ph_w.clamp(200.0, 320.0).ceil();
                            Size {
                                width: known.width.unwrap_or(default_w),
                                height: known.height.unwrap_or(lh.ceil()),
                            }
                        }
                    }
                    MeasureKind::Intrinsic { width, height } => {
                        let default_w = width.unwrap_or_else(|| match available.width {
                            AvailableSpace::Definite(w) => w,
                            AvailableSpace::MinContent | AvailableSpace::MaxContent => 0.0,
                        });
                        Size {
                            width: known.width.unwrap_or(default_w),
                            height: known.height.unwrap_or(*height),
                        }
                    }
                }
            },
        )
        .expect("taffy layout computation failed");

    let mut nodes = Vec::new();
    let root_idx = builder.flatten(root_taffy_id, None, 0.0, 0.0, font_engine, &mut nodes);
    let content_height = visible_content_bottom(&nodes, root_idx).max(0.0);

    LayoutTree {
        nodes,
        root: Some(root_idx),
        viewport_width: viewport_w,
        viewport_height: viewport_h,
        content_height,
        background_color: root_bg,
    }
}

fn visible_content_bottom(nodes: &[ComputedNode], node_id: usize) -> f32 {
    let Some(node) = nodes.get(node_id) else {
        return 0.0;
    };
    if node.hidden {
        return 0.0;
    }
    let own_bottom = node.y + node.height;
    if node.is_clips_children() {
        return own_bottom;
    }
    node.children.iter().fold(own_bottom, |acc, &cid| {
        acc.max(visible_content_bottom(nodes, cid))
    })
}

fn align_items_to_taffy(ai: AlignItems) -> taffy::AlignItems {
    match ai {
        AlignItems::Stretch => taffy::AlignItems::Stretch,
        AlignItems::FlexStart => taffy::AlignItems::FlexStart,
        AlignItems::FlexEnd => taffy::AlignItems::FlexEnd,
        AlignItems::Center => taffy::AlignItems::Center,
        AlignItems::Baseline => taffy::AlignItems::Baseline,
    }
}

fn align_self_to_taffy(aself: AlignSelf) -> Option<taffy::AlignItems> {
    match aself {
        AlignSelf::Auto => None,
        AlignSelf::Stretch => Some(taffy::AlignItems::Stretch),
        AlignSelf::FlexStart => Some(taffy::AlignItems::FlexStart),
        AlignSelf::FlexEnd => Some(taffy::AlignItems::FlexEnd),
        AlignSelf::Center => Some(taffy::AlignItems::Center),
        AlignSelf::Baseline => Some(taffy::AlignItems::Baseline),
    }
}

fn grid_track_to_taffy(track: GridTrack) -> TrackSizingFunction {
    match track {
        GridTrack::Fr(v) => fr(v),
        GridTrack::Px(v) => length(v),
        GridTrack::Percent(v) => percent(v / 100.0),
        GridTrack::Auto => auto(),
        GridTrack::MinMax { min_px, max_fr } => minmax(length(min_px), fr(max_fr)),
    }
}

fn to_taffy_style(native: &NativeStyle, viewport_w: f32, viewport_h: f32) -> Style {
    let has_gap = native.gap.is_some() || native.row_gap.is_some() || native.column_gap.is_some();
    let promoted_block = matches!(native.display, Some(Display::Block)) && has_gap;
    let display = match native.display {
        Some(Display::None) => taffy::Display::None,
        Some(Display::Flex) => taffy::Display::Flex,
        Some(Display::Grid) => taffy::Display::Grid,
        Some(Display::Block) => {
            if promoted_block {
                taffy::Display::Flex
            } else {
                taffy::Display::Block
            }
        }
        Some(Display::Inline) => taffy::Display::Flex,
        None => {
            if native.grid_columns.is_some()
                || native.grid_rows.is_some()
                || native.grid_template_columns.is_some()
                || native.grid_template_rows.is_some()
            {
                taffy::Display::Grid
            } else if native.flex_direction.is_some()
                || native.justify_content.is_some()
                || native.align_items.is_some()
                || has_gap
                || native.flex_wrap.is_some()
            {
                taffy::Display::Flex
            } else {
                taffy::Display::Block
            }
        }
    };
    let mut style = Style {
        display,
        ..Default::default()
    };

    if let Some(dir) = native.flex_direction {
        style.flex_direction = match dir {
            FlexDirection::Row => taffy::FlexDirection::Row,
            FlexDirection::Column => taffy::FlexDirection::Column,
            FlexDirection::RowReverse => taffy::FlexDirection::RowReverse,
            FlexDirection::ColumnReverse => taffy::FlexDirection::ColumnReverse,
        };
    } else if promoted_block {
        style.flex_direction = taffy::FlexDirection::Column;
    }

    if let Some(wrap) = native.flex_wrap {
        style.flex_wrap = match wrap {
            FlexWrap::NoWrap => taffy::FlexWrap::NoWrap,
            FlexWrap::Wrap => taffy::FlexWrap::Wrap,
            FlexWrap::WrapReverse => taffy::FlexWrap::WrapReverse,
        };
    }

    if let Some(jc) = native.justify_content {
        style.justify_content = Some(match jc {
            JustifyContent::FlexStart => taffy::JustifyContent::FlexStart,
            JustifyContent::FlexEnd => taffy::JustifyContent::FlexEnd,
            JustifyContent::Center => taffy::JustifyContent::Center,
            JustifyContent::SpaceBetween => taffy::JustifyContent::SpaceBetween,
            JustifyContent::SpaceAround => taffy::JustifyContent::SpaceAround,
            JustifyContent::SpaceEvenly => taffy::JustifyContent::SpaceEvenly,
        });
    }

    if let Some(ai) = native.align_items {
        style.align_items = Some(align_items_to_taffy(ai));
    }

    if let Some(aself) = native.align_self {
        style.align_self = align_self_to_taffy(aself);
    }

    if let Some(ji) = native.justify_items {
        style.justify_items = Some(align_items_to_taffy(ji));
    }

    if let Some(js) = native.justify_self {
        style.justify_self = align_self_to_taffy(js);
    }

    if let Some(ar) = native.aspect_ratio
        && ar.is_finite()
        && ar > 0.0
    {
        style.aspect_ratio = Some(ar);
    }

    if let Some(grow) = native.flex_grow {
        style.flex_grow = grow;
    }
    if let Some(shrink) = native.flex_shrink {
        style.flex_shrink = shrink;
    }
    if let Some(basis) = native.flex_basis {
        style.flex_basis = dim_to_taffy(basis, viewport_w, viewport_h);
    }

    let gap_x = native.column_gap.or(native.gap).unwrap_or(0.0);
    let gap_y = native.row_gap.or(native.gap).unwrap_or(0.0);
    style.gap = Size {
        width: length(gap_x),
        height: length(gap_y),
    };

    if let Some(ref tracks) = native.grid_template_columns
        && !tracks.is_empty()
    {
        style.grid_template_columns = tracks.iter().copied().map(grid_track_to_taffy).collect();
    } else if let Some(cols) = native.grid_columns {
        let count = cols.max(1) as usize;
        style.grid_template_columns = (0..count)
            .map(|_| minmax(length(0.0_f32), fr(1.0_f32)))
            .collect();
    }

    if let Some(ref tracks) = native.grid_template_rows
        && !tracks.is_empty()
    {
        style.grid_template_rows = tracks.iter().copied().map(grid_track_to_taffy).collect();
    } else if let Some(rows) = native.grid_rows {
        let count = rows.max(1) as usize;
        style.grid_template_rows = vec![auto(); count];
    }

    if let Some(span) = native.grid_column_span {
        style.grid_column = taffy::Line {
            start: taffy::GridPlacement::Auto,
            end: taffy::GridPlacement::Span(span.max(1)),
        };
    }

    if let Some(span) = native.grid_row_span {
        style.grid_row = taffy::Line {
            start: taffy::GridPlacement::Auto,
            end: taffy::GridPlacement::Span(span.max(1)),
        };
    }

    style.position = match native.position {
        Some(Position::Absolute | Position::Fixed | Position::Sticky) => taffy::Position::Absolute,
        Some(Position::Relative) | None => taffy::Position::Relative,
    };

    style.inset = edges_to_lpa(&native.inset, viewport_w, viewport_h);
    style.margin = edges_to_lpa(&native.margin, viewport_w, viewport_h);
    style.padding = edges_to_lp(&native.padding, viewport_w, viewport_h);

    let (bt, br, bb, bl) = native.effective_border_widths();
    style.border = Rect {
        top: length(bt.max(0.0)),
        right: length(br.max(0.0)),
        bottom: length(bb.max(0.0)),
        left: length(bl.max(0.0)),
    };

    if let Some(w) = native.width {
        style.size.width = dim_to_taffy(w, viewport_w, viewport_h);
    }
    if let Some(h) = native.height {
        style.size.height = dim_to_taffy(h, viewport_w, viewport_h);
    }
    if let Some(mw) = native.min_width {
        style.min_size.width = dim_to_taffy(mw, viewport_w, viewport_h);
    }
    if let Some(mh) = native.min_height {
        style.min_size.height = dim_to_taffy(mh, viewport_w, viewport_h);
    }
    if let Some(mw) = native.max_width {
        style.max_size.width = dim_to_taffy(mw, viewport_w, viewport_h);
    }
    if let Some(mh) = native.max_height {
        style.max_size.height = dim_to_taffy(mh, viewport_w, viewport_h);
    }

    if let Some(ox) = native.overflow_x {
        style.overflow.x = match ox {
            Overflow::Visible => taffy::Overflow::Visible,
            Overflow::Hidden | Overflow::Clip => taffy::Overflow::Hidden,
            Overflow::Scroll | Overflow::Auto => taffy::Overflow::Scroll,
        };
    }
    if let Some(oy) = native.overflow_y {
        style.overflow.y = match oy {
            Overflow::Visible => taffy::Overflow::Visible,
            Overflow::Hidden | Overflow::Clip => taffy::Overflow::Hidden,
            Overflow::Scroll | Overflow::Auto => taffy::Overflow::Scroll,
        };
    }

    style
}

fn dim_to_taffy(dim: Dimension, viewport_w: f32, viewport_h: f32) -> taffy::Dimension {
    match dim {
        Dimension::Auto => auto(),
        Dimension::Px(v) => length(v),
        Dimension::Percent(p) => percent(p / 100.0),
        Dimension::Vw(v) => length(v / 100.0 * viewport_w),
        Dimension::Vh(v) => length(v / 100.0 * viewport_h),
    }
}

fn dim_to_lp(dim: Option<Dimension>, viewport_w: f32, viewport_h: f32) -> LengthPercentage {
    match dim {
        Some(Dimension::Px(v)) => length(v),
        Some(Dimension::Percent(p)) => percent(p / 100.0),
        Some(Dimension::Vw(v)) => length(v / 100.0 * viewport_w),
        Some(Dimension::Vh(v)) => length(v / 100.0 * viewport_h),
        Some(Dimension::Auto) | None => length(0.0_f32),
    }
}

fn dim_to_lpa(dim: Option<Dimension>, viewport_w: f32, viewport_h: f32) -> LengthPercentageAuto {
    match dim {
        Some(Dimension::Auto) => auto(),
        Some(Dimension::Px(v)) => length(v),
        Some(Dimension::Percent(p)) => percent(p / 100.0),
        Some(Dimension::Vw(v)) => length(v / 100.0 * viewport_w),
        Some(Dimension::Vh(v)) => length(v / 100.0 * viewport_h),
        None => length(0.0_f32),
    }
}

fn edges_to_lp(edges: &Edges, viewport_w: f32, viewport_h: f32) -> Rect<LengthPercentage> {
    Rect {
        left: dim_to_lp(edges.left, viewport_w, viewport_h),
        right: dim_to_lp(edges.right, viewport_w, viewport_h),
        top: dim_to_lp(edges.top, viewport_w, viewport_h),
        bottom: dim_to_lp(edges.bottom, viewport_w, viewport_h),
    }
}

fn edges_to_lpa(edges: &Edges, viewport_w: f32, viewport_h: f32) -> Rect<LengthPercentageAuto> {
    Rect {
        left: dim_to_lpa(edges.left, viewport_w, viewport_h),
        right: dim_to_lpa(edges.right, viewport_w, viewport_h),
        top: dim_to_lpa(edges.top, viewport_w, viewport_h),
        bottom: dim_to_lpa(edges.bottom, viewport_w, viewport_h),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vdom::{el, text};

    #[test]
    fn flexbox_row_and_column_layout() {
        let engine = FontEngine::bitmap_only();
        let tree = el("div")
            .style(NativeStyle {
                display: Some(Display::Flex),
                flex_direction: Some(FlexDirection::Row),
                width: Some(Dimension::Px(400.0)),
                padding: Edges::all(Dimension::Px(10.0)),
                gap: Some(20.0),
                ..Default::default()
            })
            .child(el("div").style(NativeStyle {
                width: Some(Dimension::Px(100.0)),
                height: Some(Dimension::Px(50.0)),
                ..Default::default()
            }))
            .child(el("div").style(NativeStyle {
                flex_grow: Some(1.0),
                height: Some(Dimension::Px(60.0)),
                ..Default::default()
            }))
            .build();

        let layout = compute_layout(&tree, 800.0, 600.0, &engine);
        assert_eq!(layout.node_count(), 3);
        let first = &layout.nodes[1];
        let second = &layout.nodes[2];
        assert!((first.x - 10.0).abs() < 0.1);
        assert!((first.y - 10.0).abs() < 0.1);
        assert!((first.width - 100.0).abs() < 0.1);
        assert!((second.x - 130.0).abs() < 0.1);
        assert!((second.width - 260.0).abs() < 0.1);
    }

    #[test]
    fn grid_three_column_layout() {
        let engine = FontEngine::bitmap_only();
        let tree = el("div")
            .style(NativeStyle {
                display: Some(Display::Grid),
                grid_columns: Some(3),
                width: Some(Dimension::Px(320.0)),
                gap: Some(10.0),
                ..Default::default()
            })
            .children((0..3).map(|i| {
                el("div")
                    .style(NativeStyle {
                        height: Some(Dimension::Px(40.0)),
                        ..Default::default()
                    })
                    .child(text(format!("Cell {i}")))
                    .build()
            }))
            .build();

        let layout = compute_layout(&tree, 800.0, 600.0, &engine);
        let c0 = &layout.nodes[1];
        let c1 = &layout.nodes[3];
        let c2 = &layout.nodes[5];
        assert!((c0.width - 100.0).abs() < 0.5);
        assert!((c1.width - 100.0).abs() < 0.5);
        assert!((c2.width - 100.0).abs() < 0.5);
        assert!((c1.x - 110.0).abs() < 0.5);
        assert!((c2.x - 220.0).abs() < 0.5);
    }

    #[test]
    fn sibling_inputs_with_same_placeholder_have_distinct_focus_keys() {
        let engine = FontEngine::bitmap_only();
        let tree = el("div")
            .child(el("input").placeholder("Search"))
            .child(el("input").placeholder("Search"))
            .build();
        let layout = compute_layout(&tree, 800.0, 600.0, &engine);
        let inputs: Vec<&ComputedNode> = layout.nodes.iter().filter(|n| n.is_input()).collect();
        assert_eq!(inputs.len(), 2);
        assert_ne!(inputs[0].focus_key, inputs[1].focus_key);
    }

    #[test]
    fn input_width_stays_fixed_and_textarea_measures_multiline() {
        let engine = FontEngine::bitmap_only();
        let row_style = || NativeStyle {
            display: Some(Display::Flex),
            flex_direction: Some(FlexDirection::Row),
            ..Default::default()
        };
        let short_input = el("div")
            .style(row_style())
            .child(el("input").placeholder("Name").value("a"))
            .build();
        let long_input = el("div")
            .style(row_style())
            .child(
                el("input")
                    .placeholder("Name")
                    .value("a very long string typed by the user that should not grow the box"),
            )
            .build();
        let short_layout = compute_layout(&short_input, 800.0, 600.0, &engine);
        let long_layout = compute_layout(&long_input, 800.0, 600.0, &engine);
        assert_eq!(short_layout.nodes[1].width, long_layout.nodes[1].width);
        assert_eq!(short_layout.nodes[1].width, 200.0);

        let ta = el("div")
            .style(row_style())
            .child(el("textarea").value("line 1\nline 2\nline 3\nline 4\nline 5"))
            .build();
        let ta_layout = compute_layout(&ta, 800.0, 600.0, &engine);
        let lh = ta_layout.nodes[1].line_height;
        assert!(ta_layout.nodes[1].height >= lh * 5.0 - 0.1);
    }

    #[test]
    fn disabled_button_blocks_parent_click_and_opacity_zero_skips_hit_test() {
        let engine = FontEngine::bitmap_only();
        let tree = el("div")
            .style(NativeStyle {
                width: Some(Dimension::Px(200.0)),
                height: Some(Dimension::Px(100.0)),
                ..Default::default()
            })
            .on_click(|| {})
            .child(
                el("button")
                    .disabled(true)
                    .style(NativeStyle {
                        width: Some(Dimension::Px(100.0)),
                        height: Some(Dimension::Px(40.0)),
                        ..Default::default()
                    })
                    .child(text("Nope")),
            )
            .child(
                el("div")
                    .style(NativeStyle {
                        position: Some(Position::Absolute),
                        inset: Edges::all(Dimension::Px(0.0)),
                        opacity: Some(0.0),
                        ..Default::default()
                    })
                    .on_click(|| {}),
            )
            .build();

        let layout = compute_layout(&tree, 800.0, 600.0, &engine);
        // Opacity 0 overlay must not intercept hit-testing at (10, 10).
        let hit = layout.hit_test(10.0, 10.0, 0.0).expect("should hit button");
        let interactive = layout
            .find_interactive_ancestor(hit)
            .expect("should stop at disabled button");
        assert!(layout.nodes[interactive].disabled);
        assert_eq!(layout.nodes[interactive].tag(), Some("button"));
    }
}
