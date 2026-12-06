//! `NavigationView` in its left mode: a pane of items beside the content,
//! open at 320px or compact at 48px, never hidden.
//!
//! `NavigationView_themeresources.xaml`: items at least 36px tall
//! (`NavigationViewItemOnLeftMinHeight`), 4,2 apart from the pane and each
//! other, with 4px corners, a 40px icon column for a 16px icon, and the text
//! after it; `SubtleFillColorSecondary` under the pointer and while
//! selected, `SubtleFillColorTertiary` pressed, and a 3 by 16 accent
//! indicator with 2px corners at the selected item's leading edge. Section
//! headers are in secondary text (`NavigationViewItemHeaderForeground`). The
//! pane toggle is a subtle button in a 40px column. The pane sits on the
//! window background; the content beside it is `LayerFillColorDefault` with
//! a 1px `CardStrokeColorDefault` edge on its top and leading sides and an
//! 8px top-leading corner (`NavigationViewContentGridCornerRadius`).
//!
//! Keyboard: the pane is one tab stop; Up and Down move through the items,
//! skipping headers and separators and stopping at the ends; Home and End
//! jump; Enter or Space selects. In the compact pane each item names itself
//! in a tooltip.
//!
//! A search box can sit above the items (`AutoSuggestBox` in WinUI's
//! `NavigationView.AutoSuggestBox` slot): 16px in from either side of the
//! open pane in a 40px row (`NavigationViewAutoSuggestBoxMargin`,
//! `NavigationViewAutoSuggestAreaHeight`). In the compact pane it becomes a
//! search icon button (`NavigationViewPaneSearchButtonStyle`) that opens the
//! pane, so the search is never out of reach. An item can carry an
//! [`InfoBadge`] at its trailing edge, or over its icon when the pane is
//! compact.
//!
//! In a narrow window the pane opens over the content instead of pushing it
//! aside, as WinUI's compact display mode does: the content keeps its 48px
//! offset, the open pane floats on the flyout fill with a shadow, and a press
//! outside it closes it.
//!
//! The view reaches the window's bottom corners, so its fills and the pane's
//! list keep inside them (ticket 141, [`super::window_frame::CornerFill`]).

use std::rc::Rc;

use crate::icon_set::{Glyph, Placement};
use gpui::{
    AnyElement, App, BoxShadow, Edges, ElementId, InteractiveElement, IntoElement, ParentElement,
    Pixels, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, hsla, point,
    prelude::FluentBuilder as _, px,
};
use gpui_component::IconName;

use super::badge::{Badge, InfoBadge};
use super::button::{Button, ButtonKind};
use super::hit_area::{ROW_GROUP, RowInset, hit_row};
use super::window_frame::{corner_clip, corner_depth, corner_fill};
use super::words::Locale;
use super::{
    BODY, BODY_STRONG, Interaction, Key, Palette, ShownState, keyed_focus, palette, radius,
    shows_focus, size, step_index, text, with_alpha, with_focus_ring,
};
use super::{Handler, ValueHandler};
use crate::system_frame::CornerRadii;

/// One line of the pane.
#[derive(Clone)]
pub enum NavEntry {
    Item(NavItem),
    /// A section header. In the compact pane it becomes a separator.
    Header(SharedString),
    Separator,
}

/// A destination.
#[derive(Clone)]
pub struct NavItem {
    pub label: SharedString,
    /// A symbol, a window's own SVG, or a picture.
    pub icon: Glyph,
    pub disabled: bool,
    pub shown: ShownState,
    /// A count or a dot at the item's trailing edge.
    pub badge: Option<InfoBadge>,
    /// A second line in secondary text, such as a drive's state. The item
    /// grows to the two-line height while it has one; the compact pane shows
    /// it in the tooltip.
    pub caption: Option<SharedString>,
    /// Draws the caption in the caution color, for a state that needs a look.
    pub caption_warning: bool,
    /// One trailing icon action, such as Eject on a drive. Only drawn in the
    /// open pane; a window offers the same action in the item's context menu.
    pub action: Option<NavAction>,
    /// A small mark on the icon's bottom trailing corner, such as the star a
    /// pinned folder wears beside its own icon.
    pub emblem: Option<Glyph>,
    /// A slim bar under the label, such as how full a drive is: the share
    /// filled (0.0 to 1.0), and whether it is drawn in the caution colour.
    pub meter: Option<(f32, bool)>,
}

/// A trailing icon action on a navigation item.
#[derive(Clone)]
pub struct NavAction {
    pub icon: Glyph,
    /// Its name, shown as the tooltip.
    pub label: SharedString,
    pub on_click: super::Handler,
}

impl NavAction {
    pub fn new(
        icon: impl Into<Glyph>,
        label: impl Into<SharedString>,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            icon: icon.into(),
            label: label.into(),
            on_click: Rc::new(on_click),
        }
    }
}

impl NavItem {
    pub fn new(label: impl Into<SharedString>, icon: impl Into<Glyph>) -> Self {
        Self {
            label: label.into(),
            icon: icon.into(),
            disabled: false,
            shown: ShownState::Live,
            badge: None,
            caption: None,
            caption_warning: false,
            action: None,
            emblem: None,
            meter: None,
        }
    }

    /// Draws this SVG (served by the window's asset source) as the icon.
    pub fn icon_path(mut self, path: impl Into<SharedString>) -> Self {
        self.icon = Glyph::Path(path.into());
        self
    }

    /// Puts a small mark on the icon's corner; the item keeps its own icon.
    pub fn emblem(mut self, emblem: impl Into<Glyph>) -> Self {
        self.emblem = Some(emblem.into());
        self
    }

    pub fn caption(mut self, caption: impl Into<SharedString>) -> Self {
        self.caption = Some(caption.into());
        self
    }

    pub fn caption_warning(mut self, warning: bool) -> Self {
        self.caption_warning = warning;
        self
    }

    pub fn action(mut self, action: NavAction) -> Self {
        self.action = Some(action);
        self
    }

    /// The item's height in the open pane: one line, or two with a caption.
    pub fn height(&self) -> Pixels {
        let base = if self.caption.is_some() {
            size::TWO_LINE_ROW_HEIGHT
        } else {
            size::ROW_HEIGHT
        };
        // The meter takes its own line: 4px and the gap above it.
        if self.meter.is_some() {
            base + px(10.0)
        } else {
            base
        }
    }

    /// A slim bar under the label: `fraction` filled, in the caution colour
    /// when `warning`.
    pub fn meter(mut self, fraction: f32, warning: bool) -> Self {
        self.meter = Some((fraction.clamp(0.0, 1.0), warning));
        self
    }

    pub fn badge(mut self, badge: Option<InfoBadge>) -> Self {
        self.badge = badge;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn shown(mut self, shown: ShownState) -> Self {
        self.shown = shown;
        self
    }

    pub fn entry(self) -> NavEntry {
        NavEntry::Item(self)
    }
}

impl NavEntry {
    fn selectable(&self) -> bool {
        matches!(self, NavEntry::Item(item) if !item.disabled)
    }
}

/// The pane's width.
pub fn pane_width(compact: bool) -> Pixels {
    if compact {
        size::ICON_PANE_WIDTH
    } else {
        size::LIST_PANE_WIDTH
    }
}

/// Where Up, Down, Home, and End move the pane's keyboard position, over the
/// items followed by the footer items, counted as one list.
pub fn nav_step(current: Option<usize>, entries: &[NavEntry], key: Key) -> Option<usize> {
    match key {
        Key::Up | Key::Down | Key::Home | Key::End => {
            step_index(current, entries.len(), key, false, |i| {
                !entries[i].selectable()
            })
        }
        _ => None,
    }
}

/// An item's fill in one state (`NavigationViewItemBackground*`).
pub fn item_fill(selected: bool, state: Interaction, p: &Palette) -> gpui::Rgba {
    match (selected, state) {
        (true, Interaction::PointerOver) => p.subtle_fill_tertiary,
        (_, Interaction::Pressed) => p.subtle_fill_tertiary,
        (true, _) => p.subtle_fill,
        (false, Interaction::PointerOver) => p.subtle_fill,
        (false, _) => with_alpha(p.subtle_fill, 0.0),
    }
}

/// The toggle's tooltip, which says what it will do.
pub fn toggle_tooltip(locale: Locale, compact: bool) -> &'static str {
    match (locale, compact) {
        (Locale::English, true) => "Open navigation",
        (Locale::English, false) => "Close navigation",
        (Locale::TraditionalChinese, true) => "展開導覽窗格",
        (Locale::TraditionalChinese, false) => "收合導覽窗格",
    }
}

/// What the pane draws in its search row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchSlot {
    /// No search box was given.
    None,
    /// The field itself, in the open pane.
    Field,
    /// A search icon button, in the compact pane.
    Button,
}

/// Which search row a pane draws.
pub fn search_slot(has_search: bool, compact: bool) -> SearchSlot {
    match (has_search, compact) {
        (false, _) => SearchSlot::None,
        (true, false) => SearchSlot::Field,
        (true, true) => SearchSlot::Button,
    }
}

/// How a window draws its pane at its current width.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaneLayout {
    /// 48px, icons only.
    pub compact: bool,
    /// When open, the pane floats over the content instead of pushing it.
    pub overlay: bool,
}

/// The person's own choice about a window's pane, kept apart for a wide
/// and a narrow window: closed with ☰ while wide, opened while narrow.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PaneChoice {
    pub wide_collapsed: bool,
    pub narrow_open: bool,
}

impl PaneChoice {
    /// The pane in a window that is `narrow` or not. A wide window's pane is
    /// open unless the person closed it; a narrow window's is compact unless
    /// the person opened it, and then it floats so the content keeps its
    /// width, as WinUI's `NavigationView` does in its compact mode.
    pub fn layout(self, narrow: bool) -> PaneLayout {
        if narrow {
            PaneLayout {
                compact: !self.narrow_open,
                overlay: true,
            }
        } else {
            PaneLayout {
                compact: self.wide_collapsed,
                overlay: false,
            }
        }
    }

    /// Takes the pane's own ☰: `compact` is what it asks for, in a window
    /// that is `narrow` or not.
    pub fn toggle(&mut self, compact: bool, narrow: bool) {
        if narrow {
            self.narrow_open = !compact;
        } else {
            self.wide_collapsed = compact;
        }
    }

    /// A narrow window's open pane closes once a page is chosen, as WinUI's
    /// overlay pane does.
    pub fn page_chosen(&mut self) {
        self.narrow_open = false;
    }
}

/// Whether an open pane floats over the content rather than pushing it:
/// only in a window the pane would otherwise crowd, and only while open.
pub fn floats_over_content(compact: bool, overlay: bool) -> bool {
    overlay && !compact
}

/// The width the content's leading edge sits at: the pane's, or the compact
/// pane's when an open pane floats over the content.
pub fn content_offset(compact: bool, overlay: bool) -> Pixels {
    if floats_over_content(compact, overlay) {
        size::ICON_PANE_WIDTH
    } else {
        pane_width(compact)
    }
}

/// Whether a keystroke asks for a context menu: the menu key, or Shift+F10.
pub fn is_menu_key(keystroke: &gpui::Keystroke) -> bool {
    let m = &keystroke.modifiers;
    match keystroke.key.as_str() {
        "menu" | "contextmenu" => !m.control && !m.alt,
        "f10" => m.shift && !m.control && !m.alt,
        _ => false,
    }
}

/// The keyboard position in a pane, kept across frames.
#[derive(Default)]
struct Cursor(Option<usize>);

type IndexHandler = ValueHandler<usize>;

/// The pane and the content beside it.
#[derive(IntoElement)]
pub struct NavigationView {
    id: ElementId,
    entries: Vec<NavEntry>,
    footer: Vec<NavItem>,
    selected: Option<usize>,
    compact: bool,
    title: Option<SharedString>,
    locale: Locale,
    content: Option<AnyElement>,
    search: Option<(AnyElement, SharedString)>,
    overlay: bool,
    shown: ShownState,
    on_select: Option<IndexHandler>,
    on_toggle: Option<ValueHandler<bool>>,
    on_search_open: Option<Handler>,
    on_context: Option<ContextHandler>,
    /// The open pane's width when the window lets the person set it, and
    /// the grab strip drawn on its trailing edge.
    open_width: Option<Pixels>,
    edge: Option<AnyElement>,
    decorate: Option<RowDecorator>,
}

/// Adds behaviour to an item's row (by its index in the pane), such as
/// dragging it to reorder or taking a drop onto it. The window owns what is
/// dragged; the kit only draws the rows.
pub type RowDecorator = Rc<dyn Fn(usize, gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div>>;

/// Called with the item's index and the pointer position on a right click,
/// or the item's own position for the keyboard's menu key.
type ContextHandler = Rc<dyn Fn(usize, gpui::Point<Pixels>, &mut Window, &mut App)>;

impl NavigationView {
    /// `selected` indexes the entries and then the footer items, as one list.
    pub fn new(id: impl Into<ElementId>, entries: Vec<NavEntry>, selected: Option<usize>) -> Self {
        Self {
            id: id.into(),
            entries,
            footer: Vec::new(),
            selected,
            compact: false,
            title: None,
            locale: Locale::English,
            content: None,
            search: None,
            overlay: false,
            shown: ShownState::Live,
            on_select: None,
            on_toggle: None,
            on_search_open: None,
            on_context: None,
            open_width: None,
            edge: None,
            decorate: None,
        }
    }

    /// Adds behaviour to every item's row: `decorate(index, row)`.
    pub fn decorate_rows(
        mut self,
        decorate: impl Fn(usize, gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> + 'static,
    ) -> Self {
        self.decorate = Some(Rc::new(decorate));
        self
    }

    /// The open pane's width, for a window whose pane edge can be dragged
    /// (Better Files' sidebar). The compact pane stays 48px.
    pub fn open_width(mut self, width: Pixels) -> Self {
        self.open_width = Some(width);
        self
    }

    /// An element drawn on the open pane's trailing edge, centred on it:
    /// the strip that drags it. Not drawn while the pane is compact or
    /// floats over the content.
    pub fn edge(mut self, edge: impl IntoElement) -> Self {
        self.edge = Some(edge.into_any_element());
        self
    }

    /// A search box above the items, usually an
    /// [`AutoSuggestBox`](super::auto_suggest::AutoSuggestBox). `label` names
    /// the compact pane's search button in its tooltip.
    pub fn search(mut self, field: impl IntoElement, label: impl Into<SharedString>) -> Self {
        self.search = Some((field.into_any_element(), label.into()));
        self
    }

    /// Opens the pane over the content rather than beside it. A window sets
    /// this when it is too narrow for an open pane and its content.
    pub fn overlay(mut self, overlay: bool) -> Self {
        self.overlay = overlay;
        self
    }

    /// Called after the compact pane's search button has opened the pane, so
    /// the window can put the keyboard in the field.
    pub fn on_search_open(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_search_open = Some(Rc::new(handler));
        self
    }

    /// A right click on an item, or Shift+F10 or the menu key while the pane
    /// has the keyboard: the window opens that item's context menu.
    pub fn on_context(
        mut self,
        handler: impl Fn(usize, gpui::Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_context = Some(Rc::new(handler));
        self
    }

    /// Items pinned to the bottom of the pane, such as Settings.
    pub fn footer(mut self, footer: Vec<NavItem>) -> Self {
        self.footer = footer;
        self
    }

    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    /// The pane's title, beside the toggle when the pane is open.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn locale(mut self, locale: Locale) -> Self {
        self.locale = locale;
        self
    }

    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    /// Draws the pane's focus ring, for the gallery.
    pub fn shown(mut self, shown: ShownState) -> Self {
        self.shown = shown;
        self
    }

    pub fn on_select(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    /// Called with the compact state the toggle asks for.
    pub fn on_toggle(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

struct RowContext<'a> {
    compact: bool,
    focus: gpui::FocusHandle,
    on_select: Option<IndexHandler>,
    on_context: Option<ContextHandler>,
    decorate: Option<RowDecorator>,
    p: &'a Palette,
}

fn item_row(
    index: usize,
    item: &NavItem,
    selected: bool,
    ring: bool,
    c: &RowContext,
) -> AnyElement {
    let p = c.p;
    let forced = super::resolve(item.disabled, item.shown);
    let disabled = forced == Some(Interaction::Disabled);
    let state = forced.unwrap_or(Interaction::Rest);
    let foreground = match state {
        Interaction::Disabled => p.text_disabled,
        Interaction::Pressed => p.text_secondary,
        _ => p.text_primary,
    };
    let hover = item_fill(selected, Interaction::PointerOver, p);
    let pressed = item_fill(selected, Interaction::Pressed, p);
    let pressed_text = p.text_secondary;
    let mut row = text(
        div()
            .id("look")
            .relative()
            .h(if c.compact {
                size::ROW_HEIGHT
            } else {
                item.height()
            })
            .flex()
            .flex_none()
            .items_center()
            .rounded(radius::SM)
            .bg(item_fill(selected, state, p))
            .text_color(foreground),
        BODY,
    )
    .child(
        div().w(px(40.0)).flex_none().flex().justify_center().child(
            div()
                .relative()
                .child(
                    item.icon
                        .element(size::ICON, Placement::Labelled, p, item.disabled),
                )
                .children(item.emblem.clone().map(|emblem| {
                    // No disc behind it: a disc of any one fill is a wrong
                    // dot on a hovered or selected row. The mark sits off the
                    // icon's corner, clear of its strokes.
                    div()
                        .absolute()
                        .right(px(-7.0))
                        .bottom(px(-5.0))
                        .text_color(p.accent_text)
                        .child(emblem.element(px(10.0), Placement::Labelled, p, false))
                })),
        ),
    )
    .when(!c.compact, |row| {
        let caption_color = if item.caption_warning {
            p.caution
        } else {
            p.text_secondary
        };
        row.child(
            div()
                .ml(px(4.0))
                .mr(px(8.0))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().truncate().child(item.label.clone()))
                .children(item.meter.map(|(fraction, warning)| {
                    let fill = if warning { p.caution } else { p.accent };
                    div()
                        .mt(px(4.0))
                        .mb(px(2.0))
                        .w_full()
                        .h(px(4.0))
                        .rounded(px(2.0))
                        .bg(p.strong_stroke_disabled)
                        .overflow_hidden()
                        .child(div().h_full().w(gpui::relative(fraction)).bg(fill))
                }))
                .children(item.caption.clone().map(|caption| {
                    text(div(), super::CAPTION)
                        .text_color(caption_color)
                        .truncate()
                        .child(caption)
                })),
        )
        .children(item.action.clone().map(|action| {
            let handler = action.on_click.clone();
            div().mr(px(4.0)).child(
                Button::new(
                    ElementId::named_usize("nav-item-action", index),
                    ButtonKind::Subtle,
                )
                .icon(action.icon.clone())
                .tooltip(action.label.clone())
                .on_click(move |window, cx| handler(window, cx)),
            )
        }))
        .children(
            item.badge
                .map(|badge| div().mr(px(12.0)).flex_none().child(Badge::new(badge))),
        )
    })
    .when(c.compact, |row| {
        // Over the icon's top trailing corner, so the compact pane still
        // says which page has something waiting. A count ends at the row's
        // trailing edge, so a wide one ("99+") grows over the icon instead
        // of past the pane, where it would be cut off and lie under the
        // scrollbar.
        row.children(item.badge.map(|badge| {
            let at = div().absolute();
            match badge {
                InfoBadge::Dot => at.top(px(7.0)).left(px(27.0)),
                InfoBadge::Count(_) => at.top(px(2.0)).right_0(),
            }
            .child(Badge::new(badge))
        }))
    });
    if selected {
        row = row.child(
            div()
                .absolute()
                .left_0()
                .top(px(10.0))
                .w(size::SELECTION_BAR_WIDTH)
                .h(size::SELECTION_BAR_HEIGHT)
                .rounded(px(2.0))
                .bg(if disabled {
                    p.accent_disabled
                } else {
                    p.accent
                }),
        );
    }
    if forced.is_none() {
        row = row
            .group_hover(ROW_GROUP, move |s| s.bg(hover))
            .group_active(ROW_GROUP, move |s| s.bg(pressed).text_color(pressed_text));
    }
    // The inset item is drawn inside a hit area that fills the pane's width
    // and meets the next item (`hit_area`): no dead pixel between two.
    let mut hit = hit_row(
        ElementId::named_usize("nav-item", index),
        RowInset::NAVIGATION,
    )
    .debug_selector(|| format!("nav-item-{index}"));
    if c.compact {
        let tip = match &item.caption {
            Some(caption) => SharedString::from(format!("{} · {}", item.label, caption)),
            None => item.label.clone(),
        };
        hit = hit.tooltip(super::dialog::tooltip_builder(tip));
    }
    if let Some(handler) = c.on_context.clone() {
        hit = hit.on_mouse_down(gpui::MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            handler(index, event.position, window, cx)
        });
    }
    if !disabled && let Some(handler) = c.on_select.clone() {
        let focus = c.focus.clone();
        hit = hit.on_click(move |_, window, cx| {
            focus.focus(window, cx);
            handler(index, window, cx)
        });
    }
    if let Some(decorate) = &c.decorate {
        hit = decorate(index, hit);
    }
    hit.child(with_focus_ring(row, ring, radius::SM, p))
        .into_any_element()
}

/// The vertical scroll offset that shows an item spanning `top` to `bottom`
/// whole in a view spanning `view_top` to `view_bottom` (all as laid out at
/// `offset`), moving as little as possible; GPUI's offset is 0 at the top
/// and down to `-max` at the end.
pub fn reveal_offset(
    top: f32,
    bottom: f32,
    view_top: f32,
    view_bottom: f32,
    offset: f32,
    max: f32,
) -> f32 {
    let mut next = offset;
    if bottom > view_bottom {
        next -= bottom - view_bottom;
    }
    if top + (next - offset) < view_top {
        next = offset + (view_top - top);
    }
    next.clamp(-max.max(0.0), 0.0)
}

/// Scrolls the list so its item `index` is whole above `end`, the padding
/// the list keeps over the window's rounded corner.
fn reveal(scroll: &gpui::ScrollHandle, index: usize, end: Pixels) {
    let Some(item) = scroll.bounds_for_item(index) else {
        return;
    };
    let view = scroll.bounds();
    let offset = scroll.offset();
    let y = reveal_offset(
        f32::from(item.top()),
        f32::from(item.bottom()),
        f32::from(view.top()),
        f32::from(view.bottom() - end),
        f32::from(offset.y),
        f32::from(scroll.max_offset().y),
    );
    scroll.set_offset(gpui::point(offset.x, px(y)));
}

/// Fixed in size, like the rows: in a pane that overflows and scrolls, a
/// shrinkable divider or header would be squeezed to nothing.
fn divider(p: &Palette) -> AnyElement {
    div()
        .flex_none()
        .mx(px(4.0))
        .my(px(4.0))
        .h(px(1.0))
        .bg(p.divider)
        .into_any_element()
}

impl RenderOnce for NavigationView {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette(cx);
        let focus = keyed_focus(self.id.clone(), window, cx);
        let ring = shows_focus(&focus, self.shown, window);
        let cursor = window.use_keyed_state(super::child_id(&self.id, "cursor"), cx, |_, _| {
            Cursor::default()
        });
        let at = cursor.read(cx).0.or(self.selected);
        let compact = self.compact;
        let all: Vec<NavEntry> = self
            .entries
            .iter()
            .cloned()
            .chain(self.footer.iter().cloned().map(NavEntry::Item))
            .collect();
        let main_len = self.entries.len();
        let row_context = RowContext {
            compact,
            focus: focus.clone(),
            on_select: self.on_select.clone(),
            on_context: self.on_context.clone(),
            decorate: self.decorate.clone(),
            p,
        };

        let mut toggle = Button::new(super::child_id(&self.id, "toggle"), ButtonKind::Subtle)
            .icon(IconName::Menu)
            .tooltip(toggle_tooltip(self.locale, compact));
        if let Some(handler) = self.on_toggle.clone() {
            toggle = toggle.on_click(move |window, cx| handler(!compact, window, cx));
        }
        let top = div()
            .h(px(40.0))
            .flex()
            .flex_none()
            .items_center()
            .px(px(4.0))
            .gap(px(4.0))
            .child(div().w(px(40.0)).flex().justify_center().child(toggle))
            .when(!compact, |top| {
                top.children(self.title.clone().map(|title| {
                    text(div(), BODY)
                        .text_color(p.text_primary)
                        .truncate()
                        .child(title)
                }))
            });

        let floating = floats_over_content(compact, self.overlay);
        let width = match self.open_width {
            Some(width) if !compact => width,
            _ => pane_width(compact),
        };
        let edge = self.edge.take().filter(|_| !compact && !floating);
        let search_row = match (search_slot(self.search.is_some(), compact), self.search) {
            (SearchSlot::Field, Some((field, _))) => Some(
                div()
                    .h(px(40.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .px(px(16.0))
                    .child(div().flex_1().min_w_0().child(field))
                    .into_any_element(),
            ),
            (SearchSlot::Button, Some((_, label))) => {
                let mut button =
                    Button::new(super::child_id(&self.id, "search"), ButtonKind::Subtle)
                        .icon(IconName::Search)
                        .tooltip(label);
                let toggle = self.on_toggle.clone();
                let open = self.on_search_open.clone();
                button = button.on_click(move |window, cx| {
                    if let Some(toggle) = toggle.as_ref() {
                        toggle(false, window, cx);
                    }
                    if let Some(open) = open.as_ref() {
                        open(window, cx);
                    }
                });
                Some(
                    div()
                        .h(px(40.0))
                        .flex()
                        .flex_none()
                        .items_center()
                        .px(px(4.0))
                        .child(div().w(px(40.0)).flex().justify_center().child(button))
                        .into_any_element(),
                )
            }
            _ => None,
        };

        // Where the list reaches the window's bottom leading corner (nothing
        // under it), its scroll extent ends with the curve's depth at the
        // rows' 4px inset, and so does the scrollbar's track.
        let list_end = if self.footer.is_empty() {
            corner_depth(px(4.0), window, cx)
        } else {
            px(0.0)
        };
        let mut list = div()
            .id(super::child_id(&self.id, "items"))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            // Rows end 8px before the pane's edge (their own 4px margin and
            // this), so the scrollbar at rest, 3px wide and 3px in with its
            // 1px outline, lies in that gap and never over a row's text,
            // highlight, trailing action or badge; only while the pointer is
            // over it does it widen over the rows' last 6px, as GTK's does.
            // Kept whether or not the pane overflows, so nothing moves when
            // it starts to.
            .pr(px(4.0))
            // With nothing under it the list reaches the window's bottom
            // leading corner: the curve's depth at the rows' 4px inset is
            // padding at its end, so the last row scrolls fully above the
            // curve (ticket 141).
            .pb(list_end)
            .overflow_y_scroll();
        // A pane taller than the window scrolls, with a scrollbar that stays
        // in sight while there is more below (a compact pane at 960×720
        // holds more rows than fit).
        let scroll = window
            .use_keyed_state(super::child_id(&self.id, "scroll"), cx, |_, _| {
                gpui::ScrollHandle::new()
            })
            .read(cx)
            .clone();
        list = list.track_scroll(&scroll);
        for (index, entry) in self.entries.iter().enumerate() {
            list = list.child(match entry {
                NavEntry::Item(item) => item_row(
                    index,
                    item,
                    self.selected == Some(index),
                    ring && at == Some(index),
                    &row_context,
                ),
                NavEntry::Header(label) if !compact => text(div(), BODY_STRONG)
                    .h(px(40.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(16.0))
                    .text_color(p.text_secondary)
                    .truncate()
                    .child(label.clone())
                    .into_any_element(),
                NavEntry::Header(_) | NavEntry::Separator => divider(p),
            });
        }
        let mut footer = div().flex().flex_col().flex_none().pb(px(4.0));
        if !self.footer.is_empty() {
            footer = footer.child(divider(p));
        }
        for (offset, item) in self.footer.iter().enumerate() {
            let index = main_len + offset;
            footer = footer.child(item_row(
                index,
                item,
                self.selected == Some(index),
                ring && at == Some(index),
                &row_context,
            ));
        }

        let handler = self.on_select.clone();
        let context = self.on_context.clone();
        let key_cursor = cursor.clone();
        let key_scroll = scroll.clone();
        let key_list_end = list_end;
        let selected = self.selected;
        let mut pane = div()
            .id(self.id.clone())
            .w(width)
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .overflow_hidden()
            .child(top)
            .children(search_row)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    // Rows scrolled past the window's bottom leading corner
                    // stop the curve's depth at their inset above it.
                    .child(corner_clip(px(4.0), list))
                    .child(
                        super::scrollbar::Scrollbar::vertical(
                            super::child_id(&self.id, "scrollbar"),
                            &scroll,
                        )
                        .show(super::scrollbar::Show::Always)
                        .end(list_end),
                    ),
            )
            .child(footer);
        let mut floating_fill = None;
        if floating {
            // Open over the content: the flyout fill, an edge, and the
            // shadow WinUI gives an overlay pane (`PaneOverlayShadowDepth`),
            // drawn as one fill so its bottom-leading corner follows the
            // window's.
            let md = f32::from(radius::MD);
            let fill = corner_fill(p.flyout)
                .rounded(CornerRadii {
                    top_right: md,
                    bottom_right: md,
                    ..CornerRadii::SQUARE
                })
                .border(
                    Edges {
                        right: px(1.0),
                        ..Edges::default()
                    },
                    p.flyout_stroke,
                )
                .shadow(vec![
                    BoxShadow {
                        color: hsla(0., 0., 0., 0.1),
                        offset: point(px(0.), px(10.)),
                        blur_radius: px(15.),
                        spread_radius: px(-3.),
                        inset: false,
                    },
                    BoxShadow {
                        color: hsla(0., 0., 0., 0.1),
                        offset: point(px(0.), px(4.)),
                        blur_radius: px(6.),
                        spread_radius: px(-4.),
                        inset: false,
                    },
                ]);
            floating_fill = Some(fill);
            // The search box's suggestions float past the pane's edge; a
            // press in them is not a press outside (`light_dismiss`).
            let order = super::light_dismiss::PanelOrder::default();
            pane = pane.child(super::light_dismiss::panel_marker(&order));
            if let Some(toggle) = self.on_toggle.clone() {
                pane = pane.on_mouse_down_out(move |_, window, cx| {
                    if !super::light_dismiss::pointer_in_child_panel(&order, window, cx) {
                        toggle(true, window, cx)
                    }
                });
            }
        }
        let pane_focus = focus.clone();
        let pane = pane
            .track_focus(&focus.tab_index(0).tab_stop(self.shown.is_live()))
            .on_key_down(move |event, window, cx| {
                // Only the pane's own keys: a key typed into the search box
                // inside it bubbles here too, and a space there is a space.
                if !pane_focus.is_focused(window) {
                    return;
                }
                let now = key_cursor.read(cx).0.or(selected);
                if is_menu_key(&event.keystroke) {
                    if let (Some(index), Some(handler)) = (now, context.as_ref()) {
                        cx.stop_propagation();
                        let at = window.mouse_position();
                        handler(index, at, window, cx);
                    }
                    return;
                }
                let Some(key) = Key::from_keystroke(&event.keystroke) else {
                    return;
                };
                if key.invokes() {
                    if let (Some(index), Some(handler)) = (now, handler.as_ref())
                        && all.get(index).is_some_and(NavEntry::selectable)
                    {
                        cx.stop_propagation();
                        handler(index, window, cx);
                    }
                } else if let Some(next) = nav_step(now, &all, key) {
                    cx.stop_propagation();
                    // The item the cursor moves to scrolls fully into view,
                    // above the curve's depth the list keeps at its end.
                    if next < main_len {
                        reveal(&key_scroll, next, key_list_end);
                    }
                    key_cursor.update(cx, |c, cx| {
                        c.0 = Some(next);
                        cx.notify();
                    });
                }
            });

        // The layer's fill and its top and leading edge, as one fill so the
        // corner that meets the window's bottom trailing corner follows it.
        let content = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                corner_fill(p.layer)
                    .rounded(CornerRadii {
                        top_left: f32::from(radius::MD),
                        ..CornerRadii::SQUARE
                    })
                    .border(
                        Edges {
                            top: px(1.0),
                            left: px(1.0),
                            ..Edges::default()
                        },
                        p.card_stroke,
                    ),
            )
            // The edge's width stays in the layout; the fill draws it.
            .border_t_1()
            .border_l_1()
            .border_color(gpui::transparent_black())
            .overflow_hidden()
            // A page keeps its own side padding away from the corner; one
            // whose list or panel reaches it uses the same rule as the pane
            // (`corner_clip`, `corner_depth`, `corner_fill`).
            .children(self.content);
        div()
            .relative()
            .flex()
            .size_full()
            .min_h_0()
            .child(corner_fill(p.window_background))
            .map(|root| {
                if floating {
                    // The fill and its shadow sit outside the pane, which
                    // clips its own contents.
                    root.child(div().w(content_offset(compact, true)).flex_none())
                        .child(content)
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .bottom_0()
                                .flex()
                                .children(floating_fill)
                                .child(pane),
                        )
                } else {
                    root.child(pane).child(content).children(edge.map(|edge| {
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(width)
                            .w(px(0.0))
                            .child(edge)
                    }))
                }
            })
    }
}
