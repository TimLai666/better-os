//! The WinUI 3 (Windows 11 Fluent) control kit every Better OS window is
//! built from.
//!
//! This file holds the tokens: the two color palettes, the type ramp, the 4px
//! spacing grid, the two corner radii, the standard sizes, and the pieces every
//! control shares — the visual states, the keyboard focus ring, and the key
//! names a control reacts to. Each control lives in its own module below and
//! reads only these tokens, so a window that uses the kit cannot drift from
//! `DESIGN.md`.
//!
//! The color values are WinUI's own theme resources, read from
//! `microsoft/microsoft-ui-xaml` at commit
//! `e38939f2680f0da968d7536a0b7863617ab5793e`:
//! `controls/dev/CommonStyles/Common_themeresources_any.xaml` for the fills,
//! strokes, text, and status colors, and
//! `controls/dev/Materials/Acrylic/AcrylicBrush_themeresources.xaml` for the
//! flyout fill. WinUI takes the accent shades from the operating system
//! (`SystemAccentColorDark1` and friends); the values here are Windows 11's
//! default blue, which the source does not contain. Change a value in
//! `DESIGN.md` and here together.
//!
//! Every control has the WinUI states — rest, pointer over, pressed, focused,
//! disabled — and accepts [`ShownState`] so the gallery can draw any one of
//! them without a pointer over it.

pub mod auto_suggest;
pub mod badge;
pub mod breadcrumb;
pub mod button;
pub mod chart;
pub mod chip;
pub mod chrome;
pub mod command_bar;
pub mod dialog;
pub mod glyphs;
pub mod hit_area;
pub mod hyperlink;
pub mod info_bar;
pub mod lanes;
pub mod light_dismiss;
pub mod list;
pub mod menu;
pub mod navigation;
pub mod progress;
pub mod scrollbar;
pub mod selection;
pub mod settings_card;
pub mod staged_bar;
pub mod swatch;
pub mod tabs;
pub mod text_box;
pub mod theme;
pub mod time_picker;
pub mod toast;
pub mod toggle;
pub mod window_frame;

#[cfg(all(test, target_os = "linux"))]
mod corner_tests;
#[cfg(test)]
mod interaction_tests;
#[cfg(all(test, target_os = "linux"))]
mod scrollbar_interaction_tests;
#[cfg(test)]
mod scrollbar_tests;
#[cfg(test)]
mod tests;

pub use theme::{apply_to_component_theme, set_appearance};
pub use window_frame::root;

use gpui::{
    App, Div, FontWeight, InteractiveElement, Keystroke, ParentElement, Pixels, Rgba, Stateful,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::ActiveTheme;

/// One appearance's colors, named after the WinUI theme resource each one
/// is. Translucent values are kept translucent, as WinUI draws them: a control
/// fill over a card reads differently from the same fill over the window, and
/// that difference is part of the look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// `SolidBackgroundFillColorBase`: behind everything else.
    pub window_background: Rgba,
    /// `CardBackgroundFillColorDefault`: cards, settings cards, panes.
    pub card: Rgba,
    /// `CardBackgroundFillColorSecondary`: an expanded settings card's body.
    pub card_secondary: Rgba,
    /// `LayerFillColorDefault`: the content area beside a navigation pane.
    pub layer: Rgba,
    /// A content dialog's body: `LayerFillColorAlt` over the window
    /// background, composited, because the dialog sits over a smoke layer and
    /// not over the page.
    pub dialog: Rgba,
    /// `SolidBackgroundFillColorTertiary`: the selected tab, joined to its
    /// content.
    pub tab_selected: Rgba,
    /// `LayerOnMicaBaseAltFillColorSecondary`: a tab under the pointer.
    pub tab_hover: Rgba,
    /// `LayerOnMicaBaseAltFillColorDefault`: a tab pressed.
    pub tab_pressed: Rgba,
    /// `AcrylicInAppFillColorDefault`'s fallback color: flyouts, menus, combo
    /// box drop-downs, tooltips. A Wayland client gets no acrylic.
    pub flyout: Rgba,
    /// `TextFillColorPrimary`.
    pub text_primary: Rgba,
    /// `TextFillColorSecondary`.
    pub text_secondary: Rgba,
    /// `TextFillColorTertiary`: pressed placeholder and chevron text.
    pub text_tertiary: Rgba,
    /// `TextFillColorDisabled`.
    pub text_disabled: Rgba,
    /// `TextFillColorInverse`: the glyph inside an info bar's status icon.
    pub text_inverse: Rgba,
    /// `AccentFillColorDefault`. The one primary action, the selection
    /// indicator, and focus; never decoration.
    pub accent: Rgba,
    /// `AccentFillColorSecondary`: accent under the pointer.
    pub accent_secondary: Rgba,
    /// `AccentFillColorTertiary`: accent pressed.
    pub accent_tertiary: Rgba,
    /// `AccentFillColorDisabled`.
    pub accent_disabled: Rgba,
    /// `AccentTextFillColorPrimary`: a hyperlink, an accent-colored word. A
    /// desktop accent gives it the nearest tone that keeps body text's 4.5:1
    /// on every surface (see [`accent_text_for`]).
    pub accent_text: Rgba,
    /// `TextOnAccentFillColorPrimary`.
    pub text_on_accent: Rgba,
    /// `TextOnAccentFillColorSecondary`: text on a pressed accent fill.
    pub text_on_accent_secondary: Rgba,
    /// `TextOnAccentFillColorDisabled`.
    pub text_on_accent_disabled: Rgba,
    /// `ControlFillColorDefault`: a standard control at rest.
    pub control_fill: Rgba,
    /// `ControlFillColorSecondary`: under the pointer.
    pub control_fill_secondary: Rgba,
    /// `ControlFillColorTertiary`: pressed.
    pub control_fill_tertiary: Rgba,
    /// `ControlFillColorDisabled`.
    pub control_fill_disabled: Rgba,
    /// `ControlFillColorInputActive`: a focused text field.
    pub control_fill_input_active: Rgba,
    /// `ControlStrongFillColorDefault`: a slider's track, an unchecked knob.
    pub control_strong_fill: Rgba,
    /// `ControlStrongFillColorDisabled`.
    pub control_strong_fill_disabled: Rgba,
    /// `ControlSolidFillColorDefault`: the ring around a slider's thumb.
    pub control_solid_fill: Rgba,
    /// `ControlAltFillColorSecondary`: an unchecked check box or radio.
    pub control_alt_fill: Rgba,
    /// `ControlAltFillColorTertiary`: the same under the pointer.
    pub control_alt_fill_tertiary: Rgba,
    /// `ControlAltFillColorQuarternary`: the same pressed.
    pub control_alt_fill_quarternary: Rgba,
    /// `SubtleFillColorSecondary`: hover and selection on a row, a menu
    /// item, a command bar button.
    pub subtle_fill: Rgba,
    /// `SubtleFillColorTertiary`: the same pressed.
    pub subtle_fill_tertiary: Rgba,
    /// `ControlStrokeColorDefault`: the 1px edge of a control.
    pub stroke: Rgba,
    /// `ControlStrokeColorSecondary`: the darker edge of a control's
    /// elevation border (the bottom in light, the top in dark).
    pub stroke_secondary: Rgba,
    /// `ControlStrokeColorOnAccentDefault`: an accent control's edge.
    pub stroke_on_accent: Rgba,
    /// `ControlStrokeColorOnAccentSecondary`: an accent control's darker edge.
    pub stroke_on_accent_secondary: Rgba,
    /// `ControlStrongStrokeColorDefault`: a check box's or radio's outline, a
    /// text field's bottom edge.
    pub strong_stroke: Rgba,
    /// `ControlStrongStrokeColorDisabled`.
    pub strong_stroke_disabled: Rgba,
    /// `CardStrokeColorDefault`: the edge of a card or pane.
    pub card_stroke: Rgba,
    /// `DividerStrokeColorDefault`: separators in menus and lists.
    pub divider: Rgba,
    /// `SurfaceStrokeColorFlyout`: the edge of a flyout or menu.
    pub flyout_stroke: Rgba,
    /// `SurfaceStrokeColorDefault`: the edge of a content dialog.
    pub surface_stroke: Rgba,
    /// `FocusStrokeColorOuter`: the 2px outer keyboard focus ring.
    pub focus_outer: Rgba,
    /// `FocusStrokeColorInner`: the 1px inner keyboard focus ring.
    pub focus_inner: Rgba,
    /// `SmokeFillColorDefault`: behind a content dialog.
    pub smoke: Rgba,
    /// `SystemFillColorCritical`.
    pub critical: Rgba,
    /// `SystemFillColorSuccess`.
    pub success: Rgba,
    /// `SystemFillColorCaution`.
    pub caution: Rgba,
    /// `SystemFillColorCriticalBackground`: an error info bar.
    pub critical_background: Rgba,
    /// `SystemFillColorSuccessBackground`: a success info bar.
    pub success_background: Rgba,
    /// `SystemFillColorCautionBackground`: a warning info bar.
    pub caution_background: Rgba,
    /// `SystemFillColorAttentionBackground`: an informational info bar.
    pub attention_background: Rgba,
    /// An action icon's minor layer when its body is the accent (DESIGN.md,
    /// Icons): [`second_layer`] of the accent in force.
    pub icon_accent_2: Rgba,
    /// An action icon's minor layer when its body is [`Palette::critical`].
    pub icon_critical_2: Rgba,
    /// An action icon's body beside a text label: a solid secondary text
    /// colour, so the words lead.
    pub icon_quiet: Rgba,
    /// [`Palette::icon_quiet`]'s minor layer.
    pub icon_quiet_2: Rgba,
    /// An action icon's body when it stands alone: the accent in force when
    /// it reads on every surface an icon is drawn on, otherwise the accent
    /// moved toward the primary text colour until it does (see
    /// [`icon_accent_for`]). Fills, the selection, and focus keep
    /// [`Palette::accent`].
    pub icon_accent: Rgba,
    /// An action icon's body on an accent fill: the text on accent when it
    /// reads on that fill, otherwise moved toward black or white until it
    /// does (see [`icon_on_accent_for`]).
    pub icon_on_accent: Rgba,
    /// [`Palette::icon_on_accent`]'s minor layer, toward the fill.
    pub icon_on_accent_2: Rgba,
}

/// The contrast an icon's main layer keeps against what it is drawn on:
/// WCAG 2.1's 3:1 for the graphics a control is understood by (1.4.11).
pub const ICON_CONTRAST: f32 = 3.0;

/// The contrast an icon's second layer keeps from its main layer and from
/// what it is drawn on. The main layer carries the shape at
/// [`ICON_CONTRAST`]; the second layer only has to read as a tone of its
/// own, so it needs less, but more than a divider's barely-there 1.1 to 1.2:
/// 1.5:1 is the smallest step that still reads as a separate tone at 16px,
/// and the shipped quiet grey and critical colours already keep 1.76:1 and
/// more.
pub const LAYER_CONTRAST: f32 = 1.5;

/// How far one step moves a colour that does not read yet: small, so the
/// result is the nearest tone that reads rather than the text colour.
const CONTRAST_STEP: f32 = 0.05;

/// WCAG 2.1's relative luminance of an opaque colour.
pub fn relative_luminance(color: Rgba) -> f32 {
    let channel = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

/// WCAG 2.1's contrast ratio between two opaque colours, from 1 to 21.
pub fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (a, b) = (relative_luminance(a), relative_luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `top` painted over the opaque `under`, as an opaque colour.
pub fn over(top: Rgba, under: Rgba) -> Rgba {
    if top.a >= 1.0 {
        return top;
    }
    mix(under, top, top.a)
}

/// Every opaque surface an action icon or accent text is drawn on in this
/// appearance, each translucent fill composited over what it sits on: the
/// window, a card, the content layer beside a navigation pane, a menu, a
/// dialog, and a selected tab; on each of them a subtle button or row at
/// rest, under the pointer, and pressed (`subtle_fill`,
/// `subtle_fill_tertiary`), a standard button's fills (`control_fill` and its
/// secondary and tertiary), and a tab under the pointer or pressed; and the
/// four info bar backgrounds over the window and over a card. A check box's
/// or radio's own fills (`control_alt_fill*`) are left out: that square
/// only ever holds its check mark, which is text on accent, never an action.
pub fn icon_surfaces(palette: &Palette) -> Vec<Rgba> {
    let window = palette.window_background;
    let card = over(palette.card, window);
    let bases = [
        window,
        card,
        over(palette.layer, window),
        over(palette.flyout, window),
        over(palette.dialog, window),
        over(palette.tab_selected, window),
    ];
    let fills = [
        palette.subtle_fill,
        palette.subtle_fill_tertiary,
        palette.control_fill,
        palette.control_fill_secondary,
        palette.control_fill_tertiary,
        palette.tab_hover,
        palette.tab_pressed,
    ];
    let status = [
        palette.critical_background,
        palette.success_background,
        palette.caution_background,
        palette.attention_background,
    ];
    let mut surfaces = bases.to_vec();
    for base in bases {
        surfaces.extend(fills.iter().map(|fill| over(*fill, base)));
    }
    for base in [window, card] {
        surfaces.extend(status.iter().map(|fill| over(*fill, base)));
    }
    surfaces
}

/// Every opaque fill an accent button or checked toggle shows `fill` as:
/// at rest, under the pointer (90%) and pressed (80%), over the window and
/// over a card, as [`with_accent`] builds `accent_secondary` and
/// `accent_tertiary`.
pub fn accent_surfaces(palette: &Palette, fill: Rgba) -> Vec<Rgba> {
    let window = palette.window_background;
    let card = over(palette.card, window);
    let mut surfaces = Vec::new();
    for base in [window, card] {
        for alpha in [fill.a, fill.a * 0.9, fill.a * 0.8] {
            surfaces.push(over(with_alpha(fill, alpha), base));
        }
    }
    surfaces
}

/// The contrast accent text keeps against what it is drawn on: WCAG 2.1's
/// 4.5:1 for body text (1.4.3). Links and accent words are body size.
pub const TEXT_CONTRAST: f32 = 4.5;

/// Whether an icon in `main` with its second layer in `second` reads on
/// every one of `surfaces`.
pub fn icon_reads(main: Rgba, second: Rgba, surfaces: &[Rgba]) -> bool {
    contrast(main, second) >= LAYER_CONTRAST
        && surfaces.iter().all(|surface| {
            contrast(main, *surface) >= ICON_CONTRAST
                && contrast(second, *surface) >= LAYER_CONTRAST
        })
}

/// `start` moved toward `toward` in [`CONTRAST_STEP`]s until `reads`
/// accepts it, or all the way when nothing short of `toward` does.
fn step_until(start: Rgba, toward: Rgba, reads: impl Fn(Rgba) -> bool) -> Rgba {
    let start = Rgba { a: 1.0, ..start };
    let mut step = 0;
    loop {
        let t = (step as f32 * CONTRAST_STEP).min(1.0);
        let candidate = mix(start, toward, t);
        if t >= 1.0 || reads(candidate) {
            return candidate;
        }
        step += 1;
    }
}

/// The colour an action icon alone is drawn in for `accent` in `base`'s
/// appearance: the accent itself when it and its [`second_layer`] read on
/// every one of [`icon_surfaces`], otherwise the accent mixed toward the
/// primary text colour, in small steps that keep its hue as far as a mix
/// does, until they read.
pub fn icon_accent_for(base: &Palette, accent: Rgba) -> Rgba {
    let dark = base.is_dark();
    let surfaces = icon_surfaces(base);
    let text = over(base.text_primary, base.window_background);
    step_until(accent, text, |c| {
        icon_reads(c, second_layer(c, dark), &surfaces)
    })
}

/// The colour accent text (a link, an accent word) is drawn in for
/// `accent` in `base`'s appearance: the accent when it keeps
/// [`TEXT_CONTRAST`] on every one of [`icon_surfaces`], otherwise the
/// accent mixed toward the primary text colour in the same small steps.
pub fn accent_text_for(base: &Palette, accent: Rgba) -> Rgba {
    let surfaces = icon_surfaces(base);
    let text = over(base.text_primary, base.window_background);
    step_until(accent, text, |c| {
        surfaces.iter().all(|s| contrast(c, *s) >= TEXT_CONTRAST)
    })
}

/// The colour an action icon on an accent `fill` is drawn in: the theme's
/// own text on accent when it and its minor layer read on every one of
/// [`accent_surfaces`] (at rest, under the pointer, pressed), otherwise
/// moved toward black or white, whichever the fill is further from, until
/// they do. A pale fill so gets a dark icon.
pub fn icon_on_accent_for(base: &Palette, fill: Rgba, on_fill: Rgba) -> Rgba {
    let rest = over(fill, base.window_background);
    let surfaces = accent_surfaces(base, fill);
    let black = hex(0x000000);
    let white = hex(0xffffff);
    let toward = if contrast(black, rest) >= contrast(white, rest) {
        black
    } else {
        white
    };
    step_until(over(on_fill, rest), toward, |c| {
        icon_reads(c, on_accent_second_layer(c, rest), &surfaces)
    })
}

/// An action icon's minor layer on an accent fill: its body mixed toward
/// the fill.
pub fn on_accent_second_layer(body: Rgba, fill: Rgba) -> Rgba {
    mix(body, fill, 0.45)
}

/// Mixes `a` toward `b` by `t` (0 is `a`, 1 is `b`), as an opaque colour.
pub const fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: 1.0,
    }
}

/// The lighter shade an action icon's minor layer is drawn in, from the
/// colour its body is drawn in: the body mixed toward the window background,
/// 55% in light and 40% in dark. A colour of its own, never the body made
/// transparent, which turns muddy on a dark background (DESIGN.md, Icons).
/// One rule for every body colour, so a desktop accent gets its own shade.
pub const fn second_layer(body: Rgba, dark: bool) -> Rgba {
    if dark {
        mix(body, DARK_WINDOW, 0.4)
    } else {
        mix(body, LIGHT_WINDOW, 0.55)
    }
}

const LIGHT_WINDOW: Rgba = hex(0xf3f3f3);
const DARK_WINDOW: Rgba = hex(0x202020);
const LIGHT_CRITICAL: Rgba = hex(0xc42b1c);
const DARK_CRITICAL: Rgba = hex(0xff99a4);
const LIGHT_QUIET: Rgba = hex(0x77736c);
const DARK_QUIET: Rgba = hex(0xa9a59d);

/// `0xRRGGBB` as an opaque color.
pub const fn hex(rgb: u32) -> Rgba {
    Rgba {
        r: ((rgb >> 16) & 0xff) as f32 / 255.0,
        g: ((rgb >> 8) & 0xff) as f32 / 255.0,
        b: (rgb & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

/// `0xAARRGGBB`, the order XAML writes a translucent color in.
pub const fn argb(value: u32) -> Rgba {
    Rgba {
        r: ((value >> 16) & 0xff) as f32 / 255.0,
        g: ((value >> 8) & 0xff) as f32 / 255.0,
        b: (value & 0xff) as f32 / 255.0,
        a: ((value >> 24) & 0xff) as f32 / 255.0,
    }
}

/// A color at an opacity between 0 and 1, for the stroke and status tints.
pub const fn with_alpha(color: Rgba, alpha: f32) -> Rgba {
    Rgba {
        r: color.r,
        g: color.g,
        b: color.b,
        a: alpha,
    }
}

/// Windows 11's default blue accent, as the operating system hands it to
/// WinUI. `SystemAccentColorDark1` is the light theme's accent fill,
/// `SystemAccentColorLight2` the dark theme's.
pub mod accent {
    use super::{Rgba, hex};
    pub const DARK_1: Rgba = hex(0x005fb8);
    pub const DARK_2: Rgba = hex(0x003e92);
    pub const LIGHT_2: Rgba = hex(0x60cdff);
    pub const LIGHT_3: Rgba = hex(0x99ebff);
}

pub const LIGHT: Palette = Palette {
    window_background: LIGHT_WINDOW,
    card: argb(0xb3ffffff),
    card_secondary: argb(0x80f6f6f6),
    layer: argb(0x80ffffff),
    dialog: hex(0xffffff),
    tab_selected: hex(0xf9f9f9),
    tab_hover: argb(0x0a000000),
    tab_pressed: argb(0xb3ffffff),
    flyout: hex(0xf9f9f9),
    text_primary: argb(0xe4000000),
    text_secondary: argb(0x9e000000),
    text_tertiary: argb(0x72000000),
    text_disabled: argb(0x5c000000),
    text_inverse: hex(0xffffff),
    accent: accent::DARK_1,
    accent_secondary: with_alpha(accent::DARK_1, 0.9),
    accent_tertiary: with_alpha(accent::DARK_1, 0.8),
    accent_disabled: argb(0x37000000),
    accent_text: accent::DARK_2,
    text_on_accent: hex(0xffffff),
    text_on_accent_secondary: argb(0xb3ffffff),
    text_on_accent_disabled: hex(0xffffff),
    control_fill: argb(0xb3ffffff),
    control_fill_secondary: argb(0x80f9f9f9),
    control_fill_tertiary: argb(0x4df9f9f9),
    control_fill_disabled: argb(0x4df9f9f9),
    control_fill_input_active: hex(0xffffff),
    control_strong_fill: argb(0x72000000),
    control_strong_fill_disabled: argb(0x51000000),
    control_solid_fill: hex(0xffffff),
    control_alt_fill: argb(0x06000000),
    control_alt_fill_tertiary: argb(0x0f000000),
    control_alt_fill_quarternary: argb(0x18000000),
    subtle_fill: argb(0x09000000),
    subtle_fill_tertiary: argb(0x06000000),
    stroke: argb(0x0f000000),
    stroke_secondary: argb(0x29000000),
    stroke_on_accent: argb(0x14ffffff),
    stroke_on_accent_secondary: argb(0x66000000),
    strong_stroke: argb(0x72000000),
    strong_stroke_disabled: argb(0x37000000),
    card_stroke: argb(0x0f000000),
    divider: argb(0x0f000000),
    flyout_stroke: argb(0x0f000000),
    surface_stroke: argb(0x66757575),
    focus_outer: argb(0xe4000000),
    focus_inner: argb(0xb3ffffff),
    smoke: argb(0x4d000000),
    critical: LIGHT_CRITICAL,
    success: hex(0x0f7b0f),
    caution: hex(0x9d5d00),
    critical_background: hex(0xfde7e9),
    success_background: hex(0xdff6dd),
    caution_background: hex(0xfff4ce),
    attention_background: argb(0x80f6f6f6),
    icon_accent_2: second_layer(accent::DARK_1, false),
    icon_critical_2: second_layer(LIGHT_CRITICAL, false),
    icon_quiet: LIGHT_QUIET,
    icon_quiet_2: second_layer(LIGHT_QUIET, false),
    // Windows 11's blue and white read here as they are: a test runs
    // icon_accent_for and icon_on_accent_for on them.
    icon_accent: accent::DARK_1,
    icon_on_accent: hex(0xffffff),
    icon_on_accent_2: mix(hex(0xffffff), accent::DARK_1, 0.45),
};

pub const DARK: Palette = Palette {
    window_background: DARK_WINDOW,
    card: argb(0x0dffffff),
    card_secondary: argb(0x08ffffff),
    layer: argb(0x4c3a3a3a),
    dialog: hex(0x2b2b2b),
    tab_selected: hex(0x282828),
    tab_hover: argb(0x0fffffff),
    tab_pressed: argb(0x733a3a3a),
    flyout: hex(0x2c2c2c),
    text_primary: hex(0xffffff),
    text_secondary: argb(0xc5ffffff),
    text_tertiary: argb(0x87ffffff),
    text_disabled: argb(0x5dffffff),
    text_inverse: argb(0xe4000000),
    accent: accent::LIGHT_2,
    accent_secondary: with_alpha(accent::LIGHT_2, 0.9),
    accent_tertiary: with_alpha(accent::LIGHT_2, 0.8),
    accent_disabled: argb(0x28ffffff),
    accent_text: accent::LIGHT_3,
    text_on_accent: hex(0x000000),
    text_on_accent_secondary: argb(0x80000000),
    text_on_accent_disabled: argb(0x87ffffff),
    control_fill: argb(0x0fffffff),
    control_fill_secondary: argb(0x15ffffff),
    control_fill_tertiary: argb(0x08ffffff),
    control_fill_disabled: argb(0x0bffffff),
    control_fill_input_active: argb(0xb31e1e1e),
    control_strong_fill: argb(0x8bffffff),
    control_strong_fill_disabled: argb(0x3fffffff),
    control_solid_fill: hex(0x454545),
    control_alt_fill: argb(0x19000000),
    control_alt_fill_tertiary: argb(0x0bffffff),
    control_alt_fill_quarternary: argb(0x12ffffff),
    subtle_fill: argb(0x0fffffff),
    subtle_fill_tertiary: argb(0x0affffff),
    stroke: argb(0x12ffffff),
    stroke_secondary: argb(0x18ffffff),
    stroke_on_accent: argb(0x14ffffff),
    stroke_on_accent_secondary: argb(0x23000000),
    strong_stroke: argb(0x8bffffff),
    strong_stroke_disabled: argb(0x28ffffff),
    card_stroke: argb(0x19000000),
    divider: argb(0x15ffffff),
    flyout_stroke: argb(0x33000000),
    surface_stroke: argb(0x66757575),
    focus_outer: hex(0xffffff),
    focus_inner: argb(0xb3000000),
    smoke: argb(0x4d000000),
    critical: DARK_CRITICAL,
    success: hex(0x6ccb5f),
    caution: hex(0xfce100),
    critical_background: hex(0x442726),
    success_background: hex(0x393d1b),
    caution_background: hex(0x433519),
    attention_background: argb(0x08ffffff),
    icon_accent_2: second_layer(accent::LIGHT_2, true),
    icon_critical_2: second_layer(DARK_CRITICAL, true),
    icon_quiet: DARK_QUIET,
    icon_quiet_2: second_layer(DARK_QUIET, true),
    icon_accent: accent::LIGHT_2,
    icon_on_accent: hex(0x000000),
    icon_on_accent_2: mix(hex(0x000000), accent::LIGHT_2, 0.45),
};

/// The palette for one appearance.
pub const fn palette_for(dark: bool) -> &'static Palette {
    if dark { &DARK } else { &LIGHT }
}

/// The palette for the appearance gpui-component is in right now, with the
/// desktop's accent when the GTK theme has one (see [`set_system_accent`]).
pub fn palette(cx: &App) -> &'static Palette {
    palette_with_system_accent(cx.theme().is_dark())
}

/// The desktop's accent fill and the text drawn on it, as the GTK theme
/// names them (`accent_bg_color`, `accent_fg_color`), while one is known.
static SYSTEM_ACCENT: std::sync::RwLock<Option<(Rgba, Rgba)>> = std::sync::RwLock::new(None);

/// Palettes built for a system accent, kept for the life of the process: a
/// desktop has a handful of accents, and every control holds a `&'static`.
static ACCENTED: std::sync::Mutex<Vec<(bool, [u32; 2], &'static Palette)>> =
    std::sync::Mutex::new(Vec::new());

/// Follows the desktop's accent, as ticket 108 asks: the window frame reads
/// it from the GTK theme and sets it here; `None` goes back to Windows 11's
/// blue. The accent is still only the primary action, the selection, and
/// focus.
pub fn set_system_accent(accent: Option<(Rgba, Rgba)>) {
    if let Ok(mut current) = SYSTEM_ACCENT.write() {
        *current = accent;
    }
}

/// The accent [`set_system_accent`] last set.
pub fn system_accent() -> Option<(Rgba, Rgba)> {
    SYSTEM_ACCENT.read().ok().and_then(|a| *a)
}

/// Sets the system accent and, when it changed, points gpui-component's own
/// controls (focus rings, selection, switches, sliders, links) at it and
/// repaints every window, so the whole window changes at once rather than at
/// the next light/dark switch. `None` goes back to Windows 11's blue.
pub fn follow_system_accent(accent: Option<(Rgba, Rgba)>, cx: &mut App) {
    let packed = |a: Option<(Rgba, Rgba)>| a.map(|(fill, on)| [pack(fill), pack(on)]);
    if packed(system_accent()) == packed(accent) {
        return;
    }
    set_system_accent(accent);
    theme::apply_to_component_theme(gpui_component::Theme::global_mut(cx));
    cx.refresh_windows();
}

fn pack(color: Rgba) -> u32 {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (c(color.r) << 24) | (c(color.g) << 16) | (c(color.b) << 8) | c(color.a)
}

/// `palette_for(dark)` with the system accent, when one is set.
pub fn palette_with_system_accent(dark: bool) -> &'static Palette {
    let accent = system_accent();
    let Some((fill, on_fill)) = accent else {
        return palette_for(dark);
    };
    let key = [pack(fill), pack(on_fill)];
    let Ok(mut built) = ACCENTED.lock() else {
        return palette_for(dark);
    };
    if let Some((_, _, palette)) = built.iter().find(|(d, k, _)| *d == dark && *k == key) {
        return palette;
    }
    let palette: &'static Palette =
        Box::leak(Box::new(with_accent(palette_for(dark), fill, on_fill)));
    built.push((dark, key, palette));
    palette
}

/// `base` with its accent roles taken from a desktop accent. The fills keep
/// the accent as it is; the icon roles and the accent text are the nearest
/// colours that read on what they are drawn on.
pub fn with_accent(base: &Palette, fill: Rgba, on_fill: Rgba) -> Palette {
    let icon_accent = icon_accent_for(base, fill);
    let icon_on_accent = icon_on_accent_for(base, fill, on_fill);
    Palette {
        icon_accent,
        icon_accent_2: second_layer(icon_accent, base.is_dark()),
        icon_on_accent,
        icon_on_accent_2: on_accent_second_layer(
            icon_on_accent,
            over(fill, base.window_background),
        ),
        accent: fill,
        accent_secondary: with_alpha(fill, 0.9),
        accent_tertiary: with_alpha(fill, 0.8),
        accent_text: accent_text_for(base, fill),
        text_on_accent: on_fill,
        text_on_accent_secondary: with_alpha(on_fill, 0.8),
        ..*base
    }
}

impl Palette {
    /// Whether this is the dark palette. The elevation border puts its darker
    /// edge at the bottom in light and at the top in dark.
    pub fn is_dark(&self) -> bool {
        self.window_background == DARK.window_background
    }
}

/// One step of the WinUI type ramp: size over line height, and weight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeStyle {
    pub size: f32,
    pub line_height: f32,
    pub weight: FontWeight,
}

/// Metadata, hints, timestamps.
pub const CAPTION: TypeStyle = TypeStyle {
    size: 12.0,
    line_height: 16.0,
    weight: FontWeight::NORMAL,
};
/// Everything a person reads or clicks.
pub const BODY: TypeStyle = TypeStyle {
    size: 14.0,
    line_height: 20.0,
    weight: FontWeight::NORMAL,
};
/// A row's name, a field's label, a selected item.
pub const BODY_STRONG: TypeStyle = TypeStyle {
    size: 14.0,
    line_height: 20.0,
    weight: FontWeight::SEMIBOLD,
};
/// A section or pane title.
pub const SUBTITLE: TypeStyle = TypeStyle {
    size: 20.0,
    line_height: 28.0,
    weight: FontWeight::SEMIBOLD,
};
/// The page title, once per page.
pub const TITLE: TypeStyle = TypeStyle {
    size: 28.0,
    line_height: 36.0,
    weight: FontWeight::SEMIBOLD,
};
/// Code, diffs, paths, and hashes, in the platform monospace font.
pub const CODE: TypeStyle = TypeStyle {
    size: 13.0,
    line_height: 20.0,
    weight: FontWeight::NORMAL,
};

/// Applies one step of the type ramp to an element. The font family is left
/// to the element: monospace text sets it alongside [`CODE`].
pub fn text<E: Styled>(element: E, style: TypeStyle) -> E {
    element
        .text_size(px(style.size))
        .line_height(px(style.line_height))
        .font_weight(style.weight)
}

/// A block of text in one style and color: the shorthand every control uses.
pub fn label(content: impl Into<gpui::SharedString>, style: TypeStyle, color: Rgba) -> Div {
    text(div(), style).text_color(color).child(content.into())
}

/// The 4px spacing grid.
pub mod spacing {
    use super::{Pixels, px};

    /// Between an icon and its label.
    pub const XS: Pixels = px(4.0);
    /// Between related controls.
    pub const SM: Pixels = px(8.0);
    /// Inside a control row.
    pub const MD: Pixels = px(12.0);
    /// A card's padding, and between cards.
    pub const LG: Pixels = px(16.0);
    /// A page's margin.
    pub const XL: Pixels = px(24.0);
}

/// The two corner radii.
pub mod radius {
    use super::{Pixels, px};

    /// Everything that sits in the page (`ControlCornerRadius`).
    pub const SM: Pixels = px(4.0);
    /// What floats above it (`OverlayCornerRadius`).
    pub const MD: Pixels = px(8.0);
}

/// Standard sizes from `DESIGN.md`'s layout section and WinUI's resources.
pub mod size {
    use super::{Pixels, px};

    /// A button, a single-line field.
    pub const CONTROL_HEIGHT: Pixels = px(32.0);
    /// A list row with one line.
    pub const ROW_HEIGHT: Pixels = px(36.0);
    /// A list row with a second line of caption text.
    pub const TWO_LINE_ROW_HEIGHT: Pixels = px(48.0);
    /// A navigation pane holding a list a person works in
    /// (`OpenPaneLength`'s default).
    pub const LIST_PANE_WIDTH: Pixels = px(320.0);
    /// A navigation pane holding only icons (`NavigationViewCompactPaneLength`).
    pub const ICON_PANE_WIDTH: Pixels = px(48.0);
    /// The accent bar at a selected row's leading edge
    /// (`NavigationViewSelectionIndicatorWidth`/`Height`).
    pub const SELECTION_BAR_WIDTH: Pixels = px(3.0);
    pub const SELECTION_BAR_HEIGHT: Pixels = px(16.0);
    /// A small glyph inside a control.
    pub const ICON: Pixels = px(16.0);
}

/// Which of WinUI's visual states a control is drawn in. Focus is separate,
/// because a control can be focused and under the pointer at once.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Interaction {
    Rest,
    PointerOver,
    Pressed,
    Disabled,
}

/// A state the gallery asks a control to draw itself in, whatever the
/// pointer and the keyboard are doing. `Live` is the default and means "draw
/// what is really happening".
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum ShownState {
    #[default]
    Live,
    Rest,
    PointerOver,
    Pressed,
    Focused,
    Disabled,
}

impl ShownState {
    /// The five states every control is shown in, in WinUI's order.
    pub const ALL: [ShownState; 5] = [
        ShownState::Rest,
        ShownState::PointerOver,
        ShownState::Pressed,
        ShownState::Focused,
        ShownState::Disabled,
    ];

    /// The visual state to draw, or `None` to follow the pointer.
    pub fn forced(self) -> Option<Interaction> {
        match self {
            ShownState::Live => None,
            ShownState::Rest | ShownState::Focused => Some(Interaction::Rest),
            ShownState::PointerOver => Some(Interaction::PointerOver),
            ShownState::Pressed => Some(Interaction::Pressed),
            ShownState::Disabled => Some(Interaction::Disabled),
        }
    }

    /// Whether to draw the focus ring regardless of the real focus.
    pub fn shows_focus(self) -> bool {
        self == ShownState::Focused
    }

    pub fn is_live(self) -> bool {
        self == ShownState::Live
    }

    pub fn is_disabled(self) -> bool {
        self == ShownState::Disabled
    }

    /// The English name the gallery prints over a column.
    pub fn name(self) -> &'static str {
        match self {
            ShownState::Live => "Live",
            ShownState::Rest => "Rest",
            ShownState::PointerOver => "Pointer over",
            ShownState::Pressed => "Pressed",
            ShownState::Focused => "Focused",
            ShownState::Disabled => "Disabled",
        }
    }
}

/// The colors one control is drawn with in one state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlColors {
    pub background: Rgba,
    pub foreground: Rgba,
    pub border: Rgba,
    /// The darker edge of WinUI's elevation border, when the state has one.
    pub elevation: Option<Rgba>,
}

/// A control's colors for every visual state, worked out once so the live
/// hover and press refinements and a forced gallery state agree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StateColors {
    pub rest: ControlColors,
    pub pointer_over: ControlColors,
    pub pressed: ControlColors,
    pub disabled: ControlColors,
}

impl StateColors {
    pub fn from_fn(f: impl Fn(Interaction) -> ControlColors) -> Self {
        Self {
            rest: f(Interaction::Rest),
            pointer_over: f(Interaction::PointerOver),
            pressed: f(Interaction::Pressed),
            disabled: f(Interaction::Disabled),
        }
    }

    pub fn get(&self, state: Interaction) -> ControlColors {
        match state {
            Interaction::Rest => self.rest,
            Interaction::PointerOver => self.pointer_over,
            Interaction::Pressed => self.pressed,
            Interaction::Disabled => self.disabled,
        }
    }
}

/// The group name the elevation edge listens to for its pressed state.
const CONTROL_GROUP: &str = "fluent-control";

/// The state to draw: `Disabled` wins, then the gallery's forced state, and
/// `None` means follow the pointer.
pub fn resolve(disabled: bool, shown: ShownState) -> Option<Interaction> {
    if disabled || shown.is_disabled() {
        Some(Interaction::Disabled)
    } else {
        shown.forced()
    }
}

/// Paints a control's fill, text color, and border for its state, and wires
/// the hover and press refinements when it follows the pointer.
pub(crate) fn paint(
    element: Stateful<Div>,
    colors: StateColors,
    state: Option<Interaction>,
    radius: Pixels,
    dark: bool,
) -> Stateful<Div> {
    let base = colors.get(state.unwrap_or(Interaction::Rest));
    let element = element
        .relative()
        .group(CONTROL_GROUP)
        .bg(base.background)
        .text_color(base.foreground)
        .border_1()
        .border_color(base.border)
        .rounded(radius);
    let element = match state {
        Some(_) => element,
        None => {
            let hover = colors.pointer_over;
            let pressed = colors.pressed;
            element
                .hover(move |style| {
                    style
                        .bg(hover.background)
                        .text_color(hover.foreground)
                        .border_color(hover.border)
                })
                .active(move |style| {
                    style
                        .bg(pressed.background)
                        .text_color(pressed.foreground)
                        .border_color(pressed.border)
                })
        }
    };
    match base.elevation {
        Some(edge) => {
            let pressed_edge = colors.pressed.elevation;
            element.child(
                elevation_edge(edge, radius, dark).when(state.is_none(), |edge_el| {
                    edge_el.group_active(CONTROL_GROUP, move |style| match pressed_edge {
                        Some(color) => style.bg(color),
                        None => style.opacity(0.0),
                    })
                }),
            )
        }
        None => element,
    }
}

/// The 1px darker edge of WinUI's `ControlElevationBorderBrush`: at the bottom
/// in light, at the top in dark, inset by the corner radius so it meets the
/// rounded border rather than squaring it.
pub(crate) fn elevation_edge(color: Rgba, radius: Pixels, dark: bool) -> Stateful<Div> {
    div()
        .id("elevation-edge")
        .absolute()
        .left(radius)
        .right(radius)
        .h(px(1.0))
        .when(dark, |edge| edge.top(px(-1.0)))
        .when(!dark, |edge| edge.bottom(px(-1.0)))
        .bg(color)
}

/// WinUI's keyboard focus visual: a 2px outer ring and a 1px inner ring,
/// drawn 3px outside the control (`FocusVisualMargin="-3"`). The element it is
/// added to must be `relative()`.
pub fn focus_ring(radius: Pixels, p: &Palette) -> Div {
    div()
        .absolute()
        .top(px(-3.0))
        .left(px(-3.0))
        .right(px(-3.0))
        .bottom(px(-3.0))
        .rounded(radius + px(3.0))
        .border_2()
        .border_color(p.focus_outer)
        .child(
            div()
                .size_full()
                .rounded(radius + px(1.0))
                .border_1()
                .border_color(p.focus_inner),
        )
}

/// Adds the focus ring to a control when it should show one.
pub fn with_focus_ring<E: ParentElement>(element: E, show: bool, radius: Pixels, p: &Palette) -> E {
    if show {
        let mut element = element;
        element.extend([gpui::IntoElement::into_any_element(focus_ring(radius, p))]);
        element
    } else {
        element
    }
}

/// Whether a control with this focus handle shows its focus ring: when it
/// holds focus and the last input was the keyboard, as WinUI's
/// `FocusState::Keyboard`, or when the gallery forces it.
pub fn shows_focus(handle: &gpui::FocusHandle, shown: ShownState, window: &gpui::Window) -> bool {
    shown.shows_focus() || (handle.is_focused(window) && window.last_input_was_keyboard())
}

/// A focus handle that lives as long as the element with this id keeps
/// being drawn, so a builder-style control can be a tab stop.
pub fn keyed_focus(
    id: impl Into<gpui::ElementId>,
    window: &mut gpui::Window,
    cx: &mut App,
) -> gpui::FocusHandle {
    window
        .use_keyed_state(id, cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone()
}

/// An id for a part of a control, derived from the control's own id so two
/// controls' parts never share state.
pub fn child_id(id: &gpui::ElementId, part: &'static str) -> gpui::ElementId {
    gpui::ElementId::NamedChild(std::sync::Arc::new(id.clone()), part.into())
}

/// A handler a key press can call as well as a pointer.
pub type Handler = std::rc::Rc<dyn Fn(&mut gpui::Window, &mut App)>;

/// A handler that is told the value a control changed to.
pub type ValueHandler<T> = std::rc::Rc<dyn Fn(T, &mut gpui::Window, &mut App)>;

/// The keys a control reacts to, named once so every control's keyboard
/// handling is a pure function of this enum and can be tested without a
/// window.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Key {
    Enter,
    Space,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// Alt+Down and F4: open a drop-down.
    OpenDropDown,
    /// Ctrl+Tab.
    NextTab,
    /// Ctrl+Shift+Tab.
    PreviousTab,
    /// Ctrl+W and Ctrl+F4.
    CloseTab,
}

impl Key {
    /// Reads a key from GPUI's key name and modifiers.
    pub fn parse(name: &str, control: bool, alt: bool, shift: bool) -> Option<Key> {
        Some(match (name, control, alt, shift) {
            ("down", false, true, _) | ("f4", false, false, false) => Key::OpenDropDown,
            ("tab", true, false, false) => Key::NextTab,
            ("tab", true, false, true) => Key::PreviousTab,
            ("w", true, false, false) | ("f4", true, false, false) => Key::CloseTab,
            (_, true, _, _) | (_, _, true, _) => return None,
            ("enter", ..) => Key::Enter,
            ("space", ..) => Key::Space,
            ("escape", ..) => Key::Escape,
            ("up", ..) => Key::Up,
            ("down", ..) => Key::Down,
            ("left", ..) => Key::Left,
            ("right", ..) => Key::Right,
            ("home", ..) => Key::Home,
            ("end", ..) => Key::End,
            ("pageup", ..) => Key::PageUp,
            ("pagedown", ..) => Key::PageDown,
            _ => return None,
        })
    }

    pub fn from_keystroke(keystroke: &Keystroke) -> Option<Key> {
        let m = &keystroke.modifiers;
        Key::parse(&keystroke.key, m.control, m.alt, m.shift)
    }

    /// Whether the key invokes a button: Space, or Enter
    /// (`ButtonBaseKeyProcess.h`'s `IsPress`).
    pub fn invokes(self) -> bool {
        matches!(self, Key::Enter | Key::Space)
    }
}

/// Moves a highlight through `len` items with the arrow, Home, and End keys,
/// skipping the indices `skip` says cannot take it (headers, separators,
/// disabled items). `wrap` makes the ends meet, as a menu does; a list stops
/// at its ends. Returns `None` when the key does not move anything.
pub fn step_index(
    current: Option<usize>,
    len: usize,
    key: Key,
    wrap: bool,
    skip: impl Fn(usize) -> bool,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let first = (0..len).find(|&i| !skip(i))?;
    let last = (0..len).rev().find(|&i| !skip(i))?;
    let walk = |from: usize, forward: bool| -> Option<usize> {
        let mut i = from;
        for _ in 0..len {
            i = match (forward, i + 1 >= len, i == 0) {
                (true, true, _) if wrap => 0,
                (true, true, _) => return None,
                (true, false, _) => i + 1,
                (false, _, true) if wrap => len - 1,
                (false, _, true) => return None,
                (false, _, false) => i - 1,
            };
            if !skip(i) {
                return Some(i);
            }
        }
        None
    };
    let next = match (key, current) {
        (Key::Home, _) => Some(first),
        (Key::End, _) => Some(last),
        (Key::Down | Key::Right, None) => Some(first),
        (Key::Up | Key::Left, None) => Some(last),
        (Key::Down | Key::Right, Some(at)) => walk(at.min(len - 1), true),
        (Key::Up | Key::Left, Some(at)) => walk(at.min(len - 1), false),
        _ => None,
    };
    next.filter(|&n| Some(n) != current)
}

/// The words every window says the same way, in English and in Taiwan
/// Mandarin, so on/off, common states, and units read the same in all eight
/// windows. A window's own copy stays in its own `i18n` module; these are the
/// shared ones.
pub mod words {
    /// A language as every language picker in the suite names it: in its
    /// own language, whatever the window is drawn in, so a person who cannot
    /// read the current one still finds theirs (audit A7: one wording for
    /// the whole suite, not "English (US)" in one window and "English" in
    /// the next).
    pub fn language_name(language: Locale) -> &'static str {
        match language {
            Locale::English => "English",
            Locale::TraditionalChinese => "繁體中文",
        }
    }

    /// The choice that follows the desktop's language, in the window's.
    pub fn follow_system_language(ui: Locale) -> &'static str {
        ui.pick("Use system setting", "跟隨系統")
    }

    /// A language picker's three choices in the suite's one order: follow
    /// the system, English, Traditional Chinese.
    pub fn language_choices(ui: Locale) -> [&'static str; 3] {
        [
            follow_system_language(ui),
            language_name(Locale::English),
            language_name(Locale::TraditionalChinese),
        ]
    }

    /// The two languages Better OS ships. `system` in a window's settings
    /// resolves to one of these through [`Locale::from_tag`].
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
    pub enum Locale {
        #[default]
        English,
        /// zh-TW.
        TraditionalChinese,
    }

    impl Locale {
        /// Reads a locale tag such as `zh_TW.UTF-8`, `zh-Hant`, or `en_US`.
        /// Any Chinese tag that is not Simplified reads as zh-TW; anything
        /// else is English.
        pub fn from_tag(tag: &str) -> Locale {
            let tag = tag.to_ascii_lowercase().replace('_', "-");
            let simplified = ["zh-cn", "zh-sg", "zh-hans"]
                .iter()
                .any(|prefix| tag.starts_with(prefix));
            if tag.starts_with("zh") && !simplified {
                Locale::TraditionalChinese
            } else {
                Locale::English
            }
        }

        /// The process's locale, read the way glibc does: `LC_ALL`, then
        /// `LC_MESSAGES`, then `LANG`.
        pub fn from_environment() -> Locale {
            ["LC_ALL", "LC_MESSAGES", "LANG"]
                .iter()
                .filter_map(|name| std::env::var(name).ok())
                .find(|value| !value.is_empty())
                .map(|value| Locale::from_tag(&value))
                .unwrap_or_default()
        }

        fn pick(self, en: &'static str, zh: &'static str) -> &'static str {
            match self {
                Locale::English => en,
                Locale::TraditionalChinese => zh,
            }
        }
    }

    /// A toggle switch's On and Off (`ToggleSwitch.OnContent`/`OffContent`).
    pub fn on_off(locale: Locale, on: bool) -> &'static str {
        if on {
            locale.pick("On", "開啟")
        } else {
            locale.pick("Off", "關閉")
        }
    }

    pub fn yes_no(locale: Locale, yes: bool) -> &'static str {
        if yes {
            locale.pick("Yes", "是")
        } else {
            locale.pick("No", "否")
        }
    }

    /// States a status line or a badge reports.
    #[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
    pub enum State {
        Enabled,
        Disabled,
        Running,
        Stopped,
        Loading,
        Ready,
        Applying,
        Failed,
        Unavailable,
        Unknown,
    }

    pub fn state(locale: Locale, state: State) -> &'static str {
        match state {
            State::Enabled => locale.pick("Enabled", "已啟用"),
            State::Disabled => locale.pick("Disabled", "已停用"),
            State::Running => locale.pick("Running", "執行中"),
            State::Stopped => locale.pick("Stopped", "已停止"),
            State::Loading => locale.pick("Loading", "正在載入"),
            State::Ready => locale.pick("Ready", "就緒"),
            State::Applying => locale.pick("Applying settings", "正在套用設定"),
            State::Failed => locale.pick("Failed", "失敗"),
            State::Unavailable => locale.pick("Unavailable", "無法使用"),
            State::Unknown => locale.pick("Unknown", "未知"),
        }
    }

    /// The words of the buttons every dialog and bar uses.
    #[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
    pub enum Action {
        Ok,
        Cancel,
        Close,
        Save,
        Apply,
        Retry,
        Dismiss,
        ShowDetails,
        HideDetails,
        CopyDetails,
        More,
    }

    pub fn action(locale: Locale, action: Action) -> &'static str {
        match action {
            Action::Ok => locale.pick("OK", "確定"),
            Action::Cancel => locale.pick("Cancel", "取消"),
            Action::Close => locale.pick("Close", "關閉"),
            Action::Save => locale.pick("Save", "儲存"),
            Action::Apply => locale.pick("Apply", "套用"),
            Action::Retry => locale.pick("Try again", "再試一次"),
            Action::Dismiss => locale.pick("Dismiss", "關閉通知"),
            Action::ShowDetails => locale.pick("Show details", "顯示詳細資料"),
            Action::HideDetails => locale.pick("Hide details", "隱藏詳細資料"),
            Action::CopyDetails => locale.pick("Copy details", "複製詳細資料"),
            Action::More => locale.pick("More options", "更多選項"),
        }
    }

    /// A byte count in binary units with one decimal, as Windows shows sizes:
    /// `512 B`, `1.5 KB`, `3.2 GB`. Windows writes KB for 1024 bytes and so
    /// does this; the units are the same words in both languages.
    pub fn bytes(value: u64) -> String {
        const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
        if value < 1024 {
            return format!("{value} B");
        }
        let mut amount = value as f64;
        let mut unit = 0;
        while amount >= 1024.0 && unit < UNITS.len() - 1 {
            amount /= 1024.0;
            unit += 1;
        }
        if amount >= 100.0 {
            format!("{amount:.0} {}", UNITS[unit])
        } else {
            format!("{amount:.1} {}", UNITS[unit])
        }
    }

    /// A temperature in whole degrees Celsius, the same in both languages:
    /// `52 °C`.
    pub fn celsius(degrees: f64) -> String {
        format!("{} °C", degrees.round() as i64)
    }

    /// A fan speed with thousands separated, the same in both languages:
    /// `4,800 RPM`.
    pub fn rpm(speed: f64) -> String {
        let whole = speed.max(0.0).round() as u64;
        let digits = whole.to_string();
        let mut grouped = String::new();
        for (index, digit) in digits.chars().enumerate() {
            if index > 0 && (digits.len() - index).is_multiple_of(3) {
                grouped.push(',');
            }
            grouped.push(digit);
        }
        format!("{grouped} RPM")
    }

    /// A percentage from a fraction between 0 and 1, clamped, no decimals.
    pub fn percent(fraction: f32) -> String {
        let value = if fraction.is_nan() {
            0.0
        } else {
            fraction.clamp(0.0, 1.0)
        };
        format!("{}%", (value * 100.0).round() as u32)
    }

    /// A duration a person reads, to the largest two units:
    /// `45 s`, `3 min 20 s`, `2 h 5 min` / `45 秒`, `3 分 20 秒`, `2 小時 5 分`.
    pub fn duration(locale: Locale, seconds: u64) -> String {
        let (h, m, s) = (seconds / 3600, (seconds % 3600) / 60, seconds % 60);
        let (hu, mu, su, sep) = match locale {
            Locale::English => (" h", " min", " s", " "),
            Locale::TraditionalChinese => (" 小時", " 分", " 秒", " "),
        };
        match (h, m) {
            (0, 0) => format!("{s}{su}"),
            (0, _) if s == 0 => format!("{m}{mu}"),
            (0, _) => format!("{m}{mu}{sep}{s}{su}"),
            _ if m == 0 => format!("{h}{hu}"),
            _ => format!("{h}{hu}{sep}{m}{mu}"),
        }
    }
}
