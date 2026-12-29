// Copyright 2023 System76 <info@system76.com>
// SPDX-License-Identifier: GPL-3.0-only

use crate::{
    fl,
    wayland_subscription::{
        OutputUpdate, ToplevelRequest, ToplevelUpdate, WaylandImage, WaylandRequest, WaylandUpdate,
        wayland_subscription,
    },
};
use cctk::{
    sctk::{output::OutputInfo, reexports::calloop::channel::Sender},
    toplevel_info::ToplevelInfo,
    wayland_client::protocol::{
        wl_data_device_manager::DndAction, wl_output::WlOutput, wl_seat::WlSeat,
    },
    wayland_protocols::ext::{
        foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
        workspace::v1::client::ext_workspace_handle_v1::ExtWorkspaceHandleV1,
    },
};
use cosmic::{
    Apply, Element, Task, app,
    applet::{
        Context, Size,
        cosmic_panel_config::{PanelAnchor, PanelSize},
    },
    cosmic_config::{Config, CosmicConfigEntry},
    desktop::IconSourceExt,
    iced::runtime::{core::event, dnd::peek_dnd},
    iced::{
        self, Alignment, Background, Border, Length, Limits, Padding, Subscription,
        advanced::text::{Ellipsize, EllipsizeHeightLimit},
        clipboard::mime::{AllowedMimeTypes, AsMimeTypes},
        event::listen_with,
        keyboard,
        mouse::ScrollDelta,
        platform_specific::shell::commands::popup::{destroy_popup, get_popup},
        widget::{
            Column, Row, column, mouse_area, row, rule::vertical as vertical_rule,
            space::horizontal as horizontal_space, space::vertical as vertical_space, stack,
        },
        window,
    },
    surface,
    theme::{self, Button, Container},
    widget::{
        DndDestination, Image, button, container, divider, dnd_source,
        icon::{self, from_name},
        image::Handle,
        rectangle_tracker::{RectangleTracker, RectangleUpdate, rectangle_tracker_subscription},
        svg, text,
    },
};
use cosmic::{
    cosmic_config::ConfigGet,
    desktop::fde::{self, DesktopEntry, get_languages_from_env, unicase::Ascii},
    iced::ContentFit,
    widget::{DndSource, scrollable, toggler},
};
use cosmic_app_list_config::{
    AppListConfig, ButtonShape, ButtonSpacing, ClickAction, DoubleClickAction, GroupClickAction,
    IconScale, IndicatorStyle, LabelContent, LabelEllipsis, LabelWidth, MiddleClickAction,
    MinimizedDisplay, PinnedPosition, SortOrder, ToplevelFilter,
};

// Taskbar fork: its own application id so it gets a separate config namespace
// (own panel entry, own — empty by default — favorites) and never clashes with
// the stock com.system76.CosmicAppList applet.
const APP_ID: &str = "com.cosmicext.Taskbar";
use cosmic_protocols::toplevel_info::v1::client::zcosmic_toplevel_handle_v1::State;
use futures::future::pending;
use rustc_hash::FxHashMap;
use std::{
    borrow::Cow,
    path::PathBuf,
    rc::Rc,
    str::FromStr,
    time::{Duration, Instant},
};
use switcheroo_control::Gpu;
use tokio::time::sleep;
use url::Url;

static MIME_TYPE: &str = "text/uri-list";

pub fn run() -> cosmic::iced::Result {
    cosmic::applet::run::<CosmicAppList>(())
}

#[derive(Debug, Clone)]
struct AppletIconData {
    icon_size: u16,
    icon_spacing: f32,
    dot_radius: f32,
    bar_size: f32,
    padding: Padding,
}

static DND_FAVORITES: u64 = u64::MAX;

impl AppletIconData {
    fn new(applet: &Context, config: &AppListConfig) -> Self {
        let icon_size = taskbar_scaled_icon_size(applet, config);
        let (major_padding, cross_padding) = applet.suggested_padding(false);
        let (h_padding, v_padding) = if applet.is_horizontal() {
            (major_padding as f32, cross_padding as f32)
        } else {
            (cross_padding as f32, major_padding as f32)
        };
        let icon_spacing = applet.spacing as f32 * spacing_multiplier(config.button_spacing);

        let (dot_radius, bar_size) = match applet.size {
            Size::Hardcoded(_) => (2.0, 8.0),
            Size::PanelSize(ref s) => {
                let size = s.get_applet_icon_size_with_padding(false);
                // Define size thresholds, to handle custom sizes
                let small_size_threshold = PanelSize::S.get_applet_icon_size_with_padding(false);
                let medium_size_threshold = PanelSize::M.get_applet_icon_size_with_padding(false);
                if size <= small_size_threshold {
                    (1.0, 8.0)
                } else if size <= medium_size_threshold {
                    (2.0, 8.0)
                } else {
                    (2.0, 12.0)
                }
            }
        };
        let padding = match applet.anchor {
            PanelAnchor::Top => [
                v_padding - (dot_radius * 2. + 1.),
                h_padding,
                v_padding,
                h_padding,
            ],
            PanelAnchor::Bottom => [
                v_padding,
                h_padding,
                v_padding - (dot_radius * 2. + 1.),
                h_padding,
            ],
            PanelAnchor::Left => [
                v_padding,
                h_padding,
                v_padding,
                h_padding - (dot_radius * 2. + 1.),
            ],
            PanelAnchor::Right => [
                v_padding,
                h_padding - (dot_radius * 2. + 1.),
                v_padding,
                h_padding,
            ],
        };
        AppletIconData {
            icon_size,
            icon_spacing,
            dot_radius,
            bar_size,
            padding: padding.into(),
        }
    }
}

/// Widest (logical px) a taskbar button's title label gets before it ellipsizes
/// (~Windows-taskbar density). Labels only reach this when the panel has room:
/// as windows pile up they shrink toward [`taskbar_label_min_width`] first, and
/// only then do windows move into the overflow popup.
fn taskbar_label_width(icon_size: u16, width: LabelWidth) -> f32 {
    icon_size as f32 * width.max_multiplier()
}

/// Narrowest a title label may shrink to. Past this a label is too short to tell
/// windows apart, so extra windows go into the overflow popup instead.
fn taskbar_label_min_width(icon_size: u16, width: LabelWidth) -> f32 {
    icon_size as f32 * width.min_multiplier()
}

/// Gap between a window button's icon and its title label (see `as_icon`).
const TASKBAR_LABEL_SPACING: f32 = 8.0;

fn spacing_multiplier(spacing: ButtonSpacing) -> f32 {
    match spacing {
        ButtonSpacing::Compact => 0.5,
        ButtonSpacing::Normal => 1.0,
        ButtonSpacing::Spacious => 1.75,
    }
}

fn icon_scale_multiplier(scale: IconScale) -> f32 {
    match scale {
        IconScale::Small => 0.85,
        IconScale::Normal => 1.0,
        IconScale::Large => 1.15,
    }
}

fn scroll_step(delta: ScrollDelta) -> i8 {
    let amount = match delta {
        ScrollDelta::Lines { x, y } => {
            if y.abs() >= x.abs() {
                y
            } else {
                x
            }
        }
        ScrollDelta::Pixels { x, y } => {
            if y.abs() >= x.abs() {
                y
            } else {
                x
            }
        }
    };
    if amount > 0.0 {
        1
    } else if amount < 0.0 {
        -1
    } else {
        0
    }
}

fn taskbar_scaled_icon_size(applet: &Context, config: &AppListConfig) -> u16 {
    let base = applet.suggested_size(false).0 as f32;
    (base * icon_scale_multiplier(config.icon_scale))
        .round()
        .max(1.0) as u16
}

/// Major-axis space a window button spends on everything *except* the label:
/// icon + button padding + icon↔label gap + the spacing to the next button.
/// Kept next to `as_icon` so the layout math and the rendered button agree.
fn taskbar_button_chrome(applet: &Context, config: &AppListConfig) -> f32 {
    (taskbar_scaled_icon_size(applet, config) + applet.suggested_padding(false).0 * 2) as f32
        + TASKBAR_LABEL_SPACING
        + applet.spacing as f32 * spacing_multiplier(config.button_spacing)
}

/// Major-axis space a button without a label spends (icon + padding + gap).
fn taskbar_plain_button_extent(applet: &Context, config: &AppListConfig) -> f32 {
    (taskbar_scaled_icon_size(applet, config) + applet.suggested_padding(false).0 * 2) as f32
        + applet.spacing as f32 * spacing_multiplier(config.button_spacing)
}

/// Major-axis size of the "⌃" overflow button. It uses the symbolic icon size,
/// so it is far narrower than a window button and must be measured separately —
/// charging a full button's width for it wastes most of a slot.
fn taskbar_chevron_extent(applet: &Context, config: &AppListConfig) -> f32 {
    (applet.suggested_size(true).0 + applet.suggested_padding(true).0 * 2) as f32
        + applet.spacing as f32 * spacing_multiplier(config.button_spacing)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DockItemId {
    Item(u32),
    ActiveOverflow,
    FavoritesOverflow,
    Placeholder,
}

impl From<u32> for DockItemId {
    fn from(id: u32) -> Self {
        DockItemId::Item(id)
    }
}

impl From<usize> for DockItemId {
    fn from(id: usize) -> Self {
        DockItemId::Item(id as u32)
    }
}

#[derive(Debug, Clone)]
struct DockItem {
    // ID used internally in the applet. Each dock item
    // have an unique id
    id: u32,
    toplevels: Vec<(ToplevelInfo, Option<WaylandImage>)>,
    // Information found in the .desktop file
    desktop_info: DesktopEntry,
    // We must use this because the id in `DesktopEntry` is an estimation.
    // Thus, if we unpin an item, we want to be sure to use the real id
    original_app_id: String,
}

impl DockItem {
    fn as_icon(
        &self,
        applet: &Context,
        config: &AppListConfig,
        is_pinned: bool,
        labels_visible: bool,
        rectangle_tracker: Option<&RectangleTracker<DockItemId>>,
        interaction_enabled: bool,
        dnd_source_enabled: bool,
        _gpus: Option<&[Gpu]>,
        is_focused: bool,
        _dot_border_radius: [f32; 4],
        window_id: window::Id,
        filter: Option<&dyn Fn(&ToplevelInfo) -> bool>,
        // Width for the title label, so the panel can shrink buttons when many
        // windows are open (popups always pass the full width).
        label_width: f32,
    ) -> Element<'_, Message> {
        let Self {
            toplevels,
            desktop_info,
            id,
            original_app_id,
            ..
        } = self;

        let filtered_toplevels: Vec<_> = if let Some(filter_fn) = filter {
            toplevels
                .iter()
                .filter(|(info, _)| filter_fn(info))
                .collect()
        } else {
            toplevels.iter().collect()
        };
        let filtered_toplevels: Vec<_> = filtered_toplevels
            .into_iter()
            .filter(|(info, _)| {
                config.minimized_display != MinimizedDisplay::Hide
                    || !info.state.contains(&State::Minimized)
            })
            .collect();
        let toplevel_count = filtered_toplevels.len();
        let dimmed = config.minimized_display == MinimizedDisplay::Dim
            && toplevel_count > 0
            && filtered_toplevels
                .iter()
                .all(|(info, _)| info.state.contains(&State::Minimized));

        // Taskbar: window title shown beside the icon (Win7-style). Many windows
        // (e.g. rustdesk) report an empty title, so fall back to the app's display
        // name, then its app_id, so every button is labelled. No manual truncation:
        // the label is width-capped and ellipsized below. Locales are cached once
        // (get_languages_from_env re-reads the environment on every call).
        static LOCALES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
        let locales = LOCALES.get_or_init(get_languages_from_env);
        let app_name: String = desktop_info
            .full_name(locales)
            .map(|c| c.into_owned())
            .unwrap_or_else(|| original_app_id.clone());
        let window_title: String = filtered_toplevels
            .first()
            .map(|t| t.0.title.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| Some(app_name.clone()))
            .unwrap_or_else(|| original_app_id.clone());
        let taskbar_title: String = if toplevel_count > 1 {
            // A grouped button (an app with several windows, or a pinned app
            // that is running) is labelled with the app name and a count.
            format!("{app_name} ({toplevel_count})")
        } else {
            match config.label_content {
                LabelContent::WindowTitle => window_title,
                LabelContent::AppName => app_name.clone(),
                LabelContent::TitleAndApp => {
                    if window_title == app_name || window_title.is_empty() {
                        app_name.clone()
                    } else {
                        format!("{window_title} — {app_name}")
                    }
                }
            }
        };

        let app_icon = AppletIconData::new(applet, config);

        let mut cosmic_icon = cosmic::widget::icon(
            fde::IconSource::from_unknown(desktop_info.icon().unwrap_or_default()).as_cosmic_icon(),
        )
        // sets the preferred icon size variant
        .size(128)
        .width(app_icon.icon_size.into())
        .height(app_icon.icon_size.into());
        if dimmed {
            cosmic_icon = cosmic_icon.class(cosmic::theme::Svg::custom(|theme| {
                let color: iced::Color = theme.cosmic().on_bg_color().into();
                svg::Style {
                    color: Some(iced::Color { a: 0.42, ..color }),
                }
            }));
        }

        let indicator: Element<_> = if toplevel_count == 0
            || !config.show_indicators
            || config.indicator_style == IndicatorStyle::Off
        {
            container(vertical_space().height(Length::Fixed(0.0)))
                .padding(0)
                .into()
        } else {
            let (line_len, thickness, radius) = match config.indicator_style {
                IndicatorStyle::Dot => (
                    app_icon.bar_size * 0.65,
                    (app_icon.dot_radius * 3.0).max(2.5),
                    (app_icon.dot_radius * 1.5).max(1.25),
                ),
                IndicatorStyle::Underline => (app_icon.icon_size as f32, 2.0, 1.0),
                IndicatorStyle::Pill => (app_icon.bar_size * 1.25, 4.5, 2.25),
                IndicatorStyle::Off => unreachable!(),
            };
            let color = if is_focused && !config.neutral_indicator_color {
                theme::active().cosmic().accent_color().into()
            } else {
                theme::active().cosmic().on_bg_color().into()
            };
            let bar: Element<_> = match applet.anchor {
                PanelAnchor::Left | PanelAnchor::Right => vertical_space()
                    .height(Length::Fixed(line_len))
                    .width(Length::Fixed(thickness))
                    .into(),
                PanelAnchor::Top | PanelAnchor::Bottom => horizontal_space()
                    .width(Length::Fixed(line_len))
                    .height(Length::Fixed(thickness))
                    .into(),
            };
            container(bar)
                .padding(0)
                .class(theme::Container::custom(move |_theme| container::Style {
                    background: Some(Background::Color(color)),
                    border: Border {
                        radius: radius.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }))
                .into()
        };

        let icon_wrapper: Element<_> = match applet.anchor {
            PanelAnchor::Left => row([
                indicator.into(),
                horizontal_space().width(Length::Fixed(1.0)).into(),
                cosmic_icon.clone().into(),
            ])
            .align_y(Alignment::Center)
            .into(),
            PanelAnchor::Right => row([
                cosmic_icon.clone().into(),
                horizontal_space().width(Length::Fixed(1.0)).into(),
                indicator.into(),
            ])
            .align_y(Alignment::Center)
            .into(),
            PanelAnchor::Top => column([
                indicator.into(),
                vertical_space().height(Length::Fixed(1.0)).into(),
                cosmic_icon.clone().into(),
            ])
            .align_x(Alignment::Center)
            .into(),
            PanelAnchor::Bottom => column([
                cosmic_icon.clone().into(),
                vertical_space().height(Length::Fixed(1.0)).into(),
                indicator.into(),
            ])
            .align_x(Alignment::Center)
            .into(),
        };

        // Taskbar: on horizontal panels, place the window title to the right of the
        // icon so each button reads "[icon] Window Title", like the Windows taskbar.
        // Vertical panels are too narrow for labels, so they keep icon-only buttons.
        let display_title = if config.label_uppercase {
            taskbar_title.to_uppercase()
        } else {
            taskbar_title
        };
        let label_ellipsis = match config.label_ellipsis {
            LabelEllipsis::End => Ellipsize::End(EllipsizeHeightLimit::Lines(1)),
            LabelEllipsis::Start => Ellipsize::Start(EllipsizeHeightLimit::Lines(1)),
            LabelEllipsis::Middle => Ellipsize::Middle(EllipsizeHeightLimit::Lines(1)),
        };
        let icon_wrapper: Element<_> = if toplevel_count >= 1
            && labels_visible
            && !(is_pinned && config.pinned_icon_only)
            && !display_title.is_empty()
            && matches!(applet.anchor, PanelAnchor::Top | PanelAnchor::Bottom)
        {
            // Use the panel's own text helper so the label is sized for the panel,
            // and force a single line — without Wrapping::None a long title wraps to
            // a second row and doubles the panel's height.
            // Fixed max width + end-ellipsis => uniform, predictable buttons
            // (long titles become "Foo…" instead of stretching the panel). Width
            // scales with the panel's icon size so it looks right at any panel size.
            let label = applet
                .text(display_title)
                .wrapping(cosmic::iced::core::text::Wrapping::None)
                .ellipsize(label_ellipsis)
                .font_maybe(config.label_monospace.then(cosmic::font::mono))
                .width(Length::Fixed(label_width))
                .height(Length::Fixed(app_icon.icon_size as f32));
            row([icon_wrapper, label.into()])
                .spacing(TASKBAR_LABEL_SPACING)
                .align_y(Alignment::Center)
                .into()
        } else {
            icon_wrapper
        };

        let highlight = config.highlight_focused && is_focused;
        let icon_button = button::custom(icon_wrapper)
            .padding(app_icon.padding)
            .selected(highlight)
            .class(app_list_icon_style(highlight, config.button_shape));

        let icon_button: Element<_> = if interaction_enabled {
            let icon_id = *id;
            let icon_parent = window_id;
            mouse_area(
                icon_button
                    .on_press(Message::ItemClick(icon_id, icon_parent))
                    .width(Length::Shrink)
                    .height(Length::Shrink),
            )
            .on_double_click(Message::ItemDoubleClick(icon_id, icon_parent))
            .on_right_release(Message::Popup(icon_id, icon_parent))
            .on_middle_release(Message::MiddleClick(icon_id, icon_parent))
            .on_scroll(move |delta| Message::ItemScroll(icon_id, scroll_step(delta)))
            .on_enter(Message::ItemHover(icon_id, icon_parent, true))
            .on_exit(Message::ItemHover(icon_id, icon_parent, false))
            .into()
        } else {
            icon_button.into()
        };

        let path = desktop_info.path.clone();
        let icon_button = if dnd_source_enabled && interaction_enabled {
            DndSource::with_id(icon_button, cosmic::widget::Id::new("asdfasdfadfs"))
                .window(window_id)
                .drag_icon(move |_| {
                    (
                        cosmic_icon.clone().into(),
                        iced::core::widget::tree::State::None,
                        iced::Vector::ZERO,
                    )
                })
                .drag_threshold(16.)
                .drag_content(move || DndPathBuf(path.clone()))
                .on_start(Some(Message::StartDrag(*id)))
                .on_cancel(Some(Message::DragFinished))
                .on_finish(Some(Message::DragFinished))
        } else {
            dnd_source(icon_button)
        };

        if let Some(tracker) = rectangle_tracker {
            tracker.container((*id).into(), icon_button).into()
        } else {
            icon_button.into()
        }
    }

    /// Full (un-truncated) label for this window's hover tooltip: its title,
    /// else the app's display name, else its app_id. Complements the on-button
    /// label, which is ellipsized — the tooltip always shows the whole thing.
    fn window_label(&self, locales: &[String], prefer_app_name: bool) -> String {
        if prefer_app_name {
            return self
                .desktop_info
                .full_name(locales)
                .map(|c| c.into_owned())
                .unwrap_or_else(|| self.original_app_id.clone());
        }
        self.toplevels
            .first()
            .map(|t| t.0.title.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| self.desktop_info.full_name(locales).map(|c| c.into_owned()))
            .unwrap_or_else(|| self.original_app_id.clone())
    }
}

#[derive(Debug, Clone, Default)]
struct DndOffer {
    dock_item: Option<DockItem>,
    preview_index: usize,
}

#[derive(Debug, Clone)]
pub struct Popup {
    parent: window::Id,
    id: window::Id,
    dock_item: DockItem,
    popup_type: PopupType,
}

#[derive(Clone, Default)]
struct CosmicAppList {
    core: cosmic::app::Core,
    popup: Option<Popup>,
    subscription_ctr: u32,
    item_ctr: u32,
    desktop_entries: Vec<DesktopEntry>,
    active_list: Vec<DockItem>,
    pinned_list: Vec<DockItem>,
    dnd_source: Option<(window::Id, DockItem, DndAction, Option<usize>)>,
    config: AppListConfig,
    wayland_sender: Option<Sender<WaylandRequest>>,
    seat: Option<WlSeat>,
    rectangle_tracker: Option<RectangleTracker<DockItemId>>,
    rectangles: FxHashMap<DockItemId, iced::Rectangle>,
    dnd_offer: Option<DndOffer>,
    is_listening_for_dnd: bool,
    gpus: Option<Vec<Gpu>>,
    active_workspaces: Vec<ExtWorkspaceHandleV1>,
    output_list: FxHashMap<WlOutput, OutputInfo>,
    locales: Vec<String>,
    hovered_toplevel: Option<ExtForeignToplevelHandleV1>,
    overflow_favorites_popup: Option<window::Id>,
    overflow_active_popup: Option<window::Id>,
    settings_popup: Option<window::Id>,
    hover_popup: Option<Popup>,
    hovered_item: Option<u32>,
    pending_click: Option<(u64, u32, window::Id)>,
    click_seq: u64,
    suppress_clicks_until: Option<Instant>,
    focus_order: FxHashMap<ExtForeignToplevelHandleV1, u64>,
    focus_counter: u64,
    modifiers: keyboard::Modifiers,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PopupType {
    RightClickMenu,
    ToplevelList,
    HoverPreview,
}

#[derive(Debug, Clone)]
enum Message {
    Wayland(WaylandUpdate),
    PinApp(u32),
    UnpinApp(u32),
    Popup(u32, window::Id),
    Pressed(window::Id),
    ToplevelListPopup(u32, window::Id),
    ItemClick(u32, window::Id),
    CommitClick(u64),
    ItemDoubleClick(u32, window::Id),
    MiddleClick(u32, window::Id),
    ItemScroll(u32, i8),
    ItemHover(u32, window::Id, bool),
    HoverShow(u32, window::Id),
    ModifiersChanged(keyboard::Modifiers),
    ToplevelHoverChanged(ExtForeignToplevelHandleV1, bool),
    GpuRequest(Option<Vec<Gpu>>),
    CloseRequested(window::Id),
    ClosePopup,
    Activate(ExtForeignToplevelHandleV1),
    Toggle(ExtForeignToplevelHandleV1),
    Exec(String, Option<usize>, bool),
    CloseToplevel(ExtForeignToplevelHandleV1),
    Quit(String),
    MinimizeToplevel(ExtForeignToplevelHandleV1),
    ToggleMaximizeToplevel(ExtForeignToplevelHandleV1, bool),
    ToggleFullscreenToplevel(ExtForeignToplevelHandleV1, bool),
    ToggleStickyToplevel(ExtForeignToplevelHandleV1, bool),
    MoveToNextWorkspace(ExtForeignToplevelHandleV1),
    MinimizeAll(u32),
    CloseWindow(ExtForeignToplevelHandleV1),
    OpenSettings(window::Id, Option<u32>),
    CloseSettings,
    ResetSettings,
    SetShowLabels(bool),
    SetLabelContent(LabelContent),
    SetLabelWidth(LabelWidth),
    SetShowIndicators(bool),
    SetHighlightFocused(bool),
    SetShowPreviews(bool),
    SetGroupWindows(bool),
    SetFilter(Option<ToplevelFilter>),
    SetClickAction(ClickAction),
    SetDoubleClickAction(DoubleClickAction),
    SetMiddleClickAction(MiddleClickAction),
    SetSortOrder(SortOrder),
    SetMoveToFront(bool),
    SetMinimizedDisplay(MinimizedDisplay),
    SetIndicatorStyle(IndicatorStyle),
    SetNeutralIndicatorColor(bool),
    SetButtonShape(ButtonShape),
    SetButtonSpacing(ButtonSpacing),
    SetIconScale(IconScale),
    SetAutoIconOnly(bool),
    SetLabelEllipsis(LabelEllipsis),
    SetTooltipAppName(bool),
    SetLabelUppercase(bool),
    SetLabelMonospace(bool),
    SetScrollCyclesWindows(bool),
    SetHoverPreviews(bool),
    SetShowPinned(bool),
    SetPinnedPosition(PinnedPosition),
    SetPinnedIconOnly(bool),
    SetReservePinnedSpace(bool),
    SetUnpinWhenClosed(bool),
    SetPinOnlyMode(bool),
    SetShowPinnedSeparator(bool),
    SetGroupClickAction(GroupClickAction),
    SetGroupPinnedOnly(bool),
    NewSeat(WlSeat),
    RemovedSeat,
    Rectangle(RectangleUpdate<DockItemId>),
    StartDrag(u32),
    DragFinished,
    DndEnter(f64, f64),
    DndLeave,
    DndMotion(f64, f64),
    DndDropFinished,
    DndData(Option<DndPathBuf>),
    StartListeningForDnd,
    StopListeningForDnd,
    IncrementSubscriptionCtr,
    ConfigUpdated(AppListConfig),
    OpenFavorites,
    OpenActive,
    Surface(surface::Action),
}

fn index_in_list(
    mut list_len: usize,
    item_size: f32,
    divider_size: f32,
    existing_preview: Option<usize>,
    pos_in_list: f32,
) -> usize {
    if existing_preview.is_some() {
        list_len += 1;
    }

    let index = if (list_len == 0) || (pos_in_list < item_size / 2.0) {
        0
    } else {
        let mut i = 1;
        let mut pos = item_size / 2.0;
        while i < list_len {
            let next_pos = pos + item_size + divider_size;
            if pos < pos_in_list && pos_in_list < next_pos {
                break;
            }
            pos = next_pos;
            i += 1;
        }
        i
    };

    if let Some(existing_preview) = existing_preview {
        if index >= existing_preview {
            index.saturating_sub(1)
        } else {
            index
        }
    } else {
        index
    }
}

async fn try_get_gpus() -> Option<Vec<Gpu>> {
    let connection = zbus::Connection::system().await.ok()?;
    let proxy = switcheroo_control::SwitcherooControlProxy::new(&connection)
        .await
        .ok()?;

    if !proxy.has_dual_gpu().await.ok()? {
        return None;
    }

    let gpus = proxy.get_gpus().await.ok()?;
    if gpus.is_empty() {
        return None;
    }

    Some(gpus)
}

const TOPLEVEL_BUTTON_WIDTH: f32 = 192.0;
const TOPLEVEL_BUTTON_HEIGHT: f32 = 156.0;

fn toplevel_button<'a>(
    img: Option<WaylandImage>,
    title: String,
    handle: ExtForeignToplevelHandleV1,
    is_focused: bool,
    is_hovered: bool,
) -> Element<'a, Message> {
    let border = 1.0;
    let preview = column![
        container(if let Some(img) = img {
            Element::from(Image::new(Handle::from_rgba(
                img.width,
                img.height,
                img.img.clone(),
            )))
        } else {
            Image::new(Handle::from_rgba(1, 1, [0u8, 0u8, 0u8, 255u8].as_slice())).into()
        })
        .class(Container::custom(move |theme| container::Style {
            border: Border {
                color: theme.cosmic().bg_divider().into(),
                width: border,
                radius: 1.0.into(),
            },
            ..Default::default()
        }))
        .padding(border as u16)
        .apply(container)
        .center(Length::Fill),
        text::body(title)
            .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)))
            .width(Length::Fill)
            .center()
    ]
    .spacing(4)
    .padding([4, 4, 0, 4]);
    let close_button_overlay = if is_hovered {
        row![
            horizontal_space(),
            button::custom(icon::from_name("window-close-symbolic").size(16))
                .class(Button::Destructive)
                .on_press(Message::CloseToplevel(handle.clone()))
                .padding(4)
        ]
    } else {
        row![]
    }
    .width(Length::Fill)
    .height(Length::Fill);

    stack![preview, close_button_overlay]
        .apply(button::custom)
        .on_press(Message::Toggle(handle.clone()))
        .class(window_menu_style(is_focused))
        .width(Length::Fixed(TOPLEVEL_BUTTON_WIDTH))
        .height(Length::Fixed(TOPLEVEL_BUTTON_HEIGHT))
        .padding(4)
        .selected(is_focused)
        .apply(mouse_area)
        .on_enter(Message::ToplevelHoverChanged(handle.clone(), true))
        .on_middle_press(Message::CloseToplevel(handle.clone()))
        .on_exit(Message::ToplevelHoverChanged(handle, false))
        .apply(Element::from)
}

fn window_menu_style(selected: bool) -> cosmic::theme::Button {
    let radius = theme::active()
        .cosmic()
        .radius_m()
        .map(|x| if x < 8.0 { x } else { x - 4.0 });

    Button::Custom {
        active: Box::new(move |focused, theme| {
            let a = button::Catalog::active(theme, focused, selected, &Button::AppletMenu);
            button::Style {
                background: if selected {
                    Some(Background::Color(
                        theme.cosmic().icon_button.selected_state_color().into(),
                    ))
                } else {
                    a.background
                },
                border_radius: radius.into(),
                outline_width: 0.0,
                ..a
            }
        }),
        hovered: Box::new(move |focused, theme| {
            let focused = selected || focused;
            let text = button::Catalog::hovered(theme, focused, focused, &Button::AppletMenu);
            button::Style {
                border_radius: radius.into(),
                outline_width: 0.0,
                ..text
            }
        }),
        disabled: Box::new(move |theme| {
            let text = button::Catalog::disabled(theme, &Button::AppletMenu);
            button::Style {
                border_radius: radius.into(),
                outline_width: 0.0,
                ..text
            }
        }),
        pressed: Box::new(move |focused, theme| {
            let focused = selected || focused;
            let text = button::Catalog::pressed(theme, focused, focused, &Button::AppletMenu);
            button::Style {
                border_radius: radius.into(),
                outline_width: 0.0,
                ..text
            }
        }),
    }
}

fn settings_toggle<'a>(
    label: impl Into<Cow<'a, str>> + 'a,
    checked: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    row![
        text::body(label).width(Length::Fill),
        toggler(checked).on_toggle(on_toggle)
    ]
    .align_y(Alignment::Center)
    .spacing(12)
    .into()
}

fn settings_choices<'a>(
    label: impl Into<Cow<'a, str>> + 'a,
    choices: Vec<(String, bool, Message)>,
) -> Element<'a, Message> {
    let mut buttons: Vec<Element<'_, Message>> = Vec::with_capacity(choices.len());
    for (name, selected, msg) in choices {
        let class = if selected {
            Button::Suggested
        } else {
            Button::Standard
        };
        buttons.push(
            button::custom(text::body(name))
                .class(class)
                .padding([4, 8])
                .on_press(msg)
                .into(),
        );
    }
    let row_choices = Row::with_children(buttons)
        .spacing(4)
        .align_y(Alignment::Center)
        .wrap();
    column![text::body(label), row_choices]
        .spacing(4)
        .into()
}

fn shape_radius(shape: ButtonShape, theme: &cosmic::Theme) -> Option<[f32; 4]> {
    match shape {
        ButtonShape::Panel => None,
        ButtonShape::Square => Some([0.0; 4]),
        ButtonShape::Rounded => Some(theme.cosmic().radius_m()),
        ButtonShape::Pill => Some([999.0; 4]),
    }
}

fn app_list_icon_style(selected: bool, shape: ButtonShape) -> cosmic::theme::Button {
    Button::Custom {
        active: Box::new(move |focused, theme| {
            let a = button::Catalog::active(theme, focused, selected, &Button::AppletIcon);
            let mut style = button::Style {
                background: if selected {
                    Some(Background::Color(
                        theme.cosmic().icon_button.selected_state_color().into(),
                    ))
                } else {
                    a.background
                },
                ..a
            };
            if let Some(radius) = shape_radius(shape, theme) {
                style.border_radius = radius.into();
            }
            style
        }),
        hovered: Box::new(move |focused, theme| {
            let mut style = button::Catalog::hovered(theme, focused, selected, &Button::AppletIcon);
            if let Some(radius) = shape_radius(shape, theme) {
                style.border_radius = radius.into();
            }
            style
        }),
        disabled: Box::new(move |theme| {
            let mut style = button::Catalog::disabled(theme, &Button::AppletIcon);
            if let Some(radius) = shape_radius(shape, theme) {
                style.border_radius = radius.into();
            }
            style
        }),
        pressed: Box::new(move |focused, theme| {
            let mut style = button::Catalog::pressed(theme, focused, selected, &Button::AppletIcon);
            if let Some(radius) = shape_radius(shape, theme) {
                style.border_radius = radius.into();
            }
            style
        }),
    }
}

#[inline]
pub fn menu_control_padding() -> Padding {
    let spacing = theme::spacing();
    [spacing.space_xxs, spacing.space_s].into()
}

fn find_desktop_entries<'a>(
    desktop_entries: &'a [fde::DesktopEntry],
    app_ids: &'a [String],
) -> impl Iterator<Item = fde::DesktopEntry> + 'a {
    app_ids.iter().map(|fav| {
        let unicase_fav = fde::unicase::Ascii::new(fav.as_str());
        fde::find_app_by_id(desktop_entries, unicase_fav).map_or_else(
            || fde::DesktopEntry::from_appid(fav.clone()),
            ToOwned::to_owned,
        )
    })
}

/// Whether a taskbar button belongs to the app with `app_id` / desktop entry id.
fn item_matches_app(item: &DockItem, app_id: &str, desktop_id: &str) -> bool {
    (!app_id.is_empty() && item.original_app_id.eq_ignore_ascii_case(app_id))
        || (!desktop_id.is_empty() && item.desktop_info.id().eq_ignore_ascii_case(desktop_id))
}

fn cosmic_config_path(version: u64) -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(
        base.join("cosmic")
            .join(APP_ID)
            .join(format!("v{version}")),
    )
}

/// Load the config without throwing away fields that loaded when a newly-added
/// field is still missing on disk (e.g. upgrading from v1.1.0). Also migrates
/// the handful of fields from the original v1 config namespace.
fn load_config() -> AppListConfig {
    // One RON file per field under ~/.config/cosmic/<APP_ID>/v<version>/.
    const CONFIG_KEYS: &[&str] = &[
        "filter_top_levels",
        "favorites",
        "enable_drag_source",
        "show_labels",
        "label_content",
        "group_windows",
        "middle_click_close",
        "show_indicators",
        "highlight_focused",
        "click_focused_minimizes",
        "show_previews",
        "label_width",
        "click_action",
        "double_click_action",
        "middle_click_action",
        "sort_order",
        "move_to_front_on_focus",
        "minimized_display",
        "indicator_style",
        "neutral_indicator_color",
        "button_shape",
        "button_spacing",
        "icon_scale",
        "auto_icon_only",
        "label_ellipsis",
        "tooltip_app_name",
        "label_uppercase",
        "label_monospace",
        "scroll_cycles_windows",
        "hover_previews",
        "show_pinned",
        "pinned_position",
        "pinned_icon_only",
        "reserve_pinned_space",
        "unpin_when_closed",
        "pin_only_mode",
        "show_pinned_separator",
        "group_click_action",
        "group_pinned_only",
    ];
    let v2_path = cosmic_config_path(AppListConfig::VERSION);
    let v2_existed = v2_path.as_ref().is_some_and(|p| {
        p.is_dir()
            && std::fs::read_dir(p)
                .map(|mut d| d.next().is_some())
                .unwrap_or(false)
    });
    let v2_complete = v2_path
        .as_ref()
        .is_some_and(|p| CONFIG_KEYS.iter().all(|key| p.join(key).is_file()));
    let Some(cfg) = Config::new(APP_ID, AppListConfig::VERSION).ok() else {
        return AppListConfig::default();
    };
    let (mut config, had_errors) = match AppListConfig::get_entry(&cfg) {
        Ok(config) => (config, false),
        Err((errors, partial)) => {
            for why in errors {
                tracing::debug!(?why, "Config field missing or invalid; using default");
            }
            (partial, true)
        }
    };
    if !v2_existed {
        if let Ok(old) = Config::new(APP_ID, 1) {
            if let Ok(v) = old.get::<Vec<String>>("favorites") {
                config.favorites = v;
            }
            if let Ok(v) = old.get::<Option<ToplevelFilter>>("filter_top_levels") {
                config.filter_top_levels = v;
            }
            if let Ok(v) = old.get::<bool>("enable_drag_source") {
                config.enable_drag_source = v;
            }
        }
    }
    // Migrate the legacy v1.1.0 booleans into the newer choice enums.
    if !config.click_focused_minimizes && config.click_action == ClickAction::Minimize {
        config.click_action = ClickAction::DoNothing;
    }
    if config.middle_click_close && config.middle_click_action == MiddleClickAction::NewWindow {
        config.middle_click_action = MiddleClickAction::CloseWindow;
    }
    if had_errors || !v2_existed || !v2_complete {
        if let Err(why) = config.write_entry(&cfg) {
            tracing::error!(?why, "Error saving config");
        }
    }
    config
}

impl CosmicAppList {
    // Cache all desktop entries to use when new apps are added to the dock.
    fn update_desktop_entries(&mut self) {
        self.desktop_entries = fde::Iter::new(fde::default_paths())
            .filter_map(|p| fde::DesktopEntry::from_path(p, Some(&self.locales)).ok())
            .collect::<Vec<_>>();
    }

    fn is_on_current_monitor_and_workspace(&self, toplevel_info: &ToplevelInfo) -> bool {
        let on_active_workspace = self.active_workspaces.is_empty()
            || toplevel_info.workspace.is_empty()
            || self
                .active_workspaces
                .iter()
                .any(|workspace| toplevel_info.workspace.contains(workspace));

        match &self.config.filter_top_levels {
            None => true,
            Some(ToplevelFilter::ActiveWorkspace) => on_active_workspace,
            Some(ToplevelFilter::ConfiguredOutput) => {
                let on_active_output = self
                    .output_list
                    .iter()
                    .find(|(_, info)| info.name.as_ref() == Some(&self.core.applet.output_name))
                    .map_or(true, |(active_output, _)| {
                        toplevel_info
                            .output
                            .iter()
                            .any(|output| output == active_output)
                    });

                on_active_output && on_active_workspace
            }
        }
    }

    fn show_labels_for_layout(&self) -> bool {
        self.config.show_labels && self.core.applet.is_horizontal()
    }

    fn icon_size(&self) -> u16 {
        taskbar_scaled_icon_size(&self.core.applet, &self.config)
    }

    fn label_max_width(&self) -> f32 {
        taskbar_label_width(self.icon_size(), self.config.label_width)
    }

    fn label_min_width(&self) -> f32 {
        taskbar_label_min_width(self.icon_size(), self.config.label_width)
    }

    /// Whether a window should be considered at all by the taskbar (workspace /
    /// output filter plus the "hide minimized windows" option).
    fn is_toplevel_shown(&self, info: &ToplevelInfo) -> bool {
        self.is_on_current_monitor_and_workspace(info)
            && (!self.config.pin_only_mode || self.is_on_active_workspace(info))
            && !(self.config.minimized_display == MinimizedDisplay::Hide
                && info.state.contains(&State::Minimized))
    }

    fn is_on_active_workspace(&self, info: &ToplevelInfo) -> bool {
        self.active_workspaces.is_empty()
            || info.workspace.is_empty()
            || self
                .active_workspaces
                .iter()
                .any(|workspace| info.workspace.contains(workspace))
    }

    /// Visibility rule for non-pinned buttons. In "only pinned + current
    /// workspace" mode, unpinned windows from other workspaces are hidden even
    /// when the general filter is "everywhere".
    fn is_active_toplevel_shown(&self, info: &ToplevelInfo) -> bool {
        self.is_toplevel_shown(info)
            && (!self.config.pin_only_mode || self.is_on_active_workspace(info))
    }

    fn active_item_is_visible(&self, item: &DockItem) -> bool {
        item.toplevels
            .iter()
            .any(|(info, _)| self.is_active_toplevel_shown(info))
    }

    fn pinned_item_is_visible(&self, item: &DockItem) -> bool {
        self.config.show_pinned
            || item
                .toplevels
                .iter()
                .any(|(info, _)| self.is_toplevel_shown(info))
    }

    fn pinned_item_has_windows(&self, item: &DockItem) -> bool {
        item.toplevels
            .iter()
            .any(|(info, _)| self.is_toplevel_shown(info))
    }

    fn pinned_labels_enabled(&self) -> bool {
        self.show_labels_for_layout() && !self.config.pinned_icon_only
    }

    fn pinned_labeled_count(&self) -> usize {
        if !self.pinned_labels_enabled() {
            return 0;
        }
        self.pinned_list
            .iter()
            .filter(|item| self.pinned_item_is_visible(item) && self.pinned_item_has_windows(item))
            .count()
    }

    /// Major-axis panel space taken by pinned apps. A pinned app with visible
    /// windows carries a label (when labels are on); an idle pinned launcher is
    /// icon-only.
    fn pinned_reserved_extent(&self, applet: &Context) -> f32 {
        let labels = self.pinned_labels_enabled();
        self.pinned_list
            .iter()
            .filter(|item| self.pinned_item_is_visible(item))
            .map(|item| {
                let has_windows = self.pinned_item_has_windows(item);
                if labels && has_windows && self.config.reserve_pinned_space {
                    taskbar_button_chrome(applet, &self.config) + self.label_max_width()
                } else {
                    taskbar_plain_button_extent(applet, &self.config)
                }
            })
            .sum()
    }

    fn save_config(&self) {
        if let Ok(config) = Config::new(APP_ID, AppListConfig::VERSION) {
            if let Err(why) = self.config.write_entry(&config) {
                tracing::error!(?why, "Error saving config");
            }
        }
    }

    /// Put one window into the right button: into its pinned app if it has one,
    /// otherwise into an existing grouped button, otherwise a fresh button.
    fn place_toplevel(&mut self, info: ToplevelInfo, desktop_info: DesktopEntry) {
        let desktop_id = desktop_info.id().to_string();
        if let Some(item) = self
            .pinned_list
            .iter_mut()
            .find(|item| item_matches_app(item, &info.app_id, &desktop_id))
        {
            item.toplevels.push((info, None));
            return;
        }
        if self.config.group_windows && !self.config.group_pinned_only {
            if let Some(item) = self
                .active_list
                .iter_mut()
                .find(|item| item_matches_app(item, &info.app_id, &desktop_id))
            {
                item.toplevels.push((info, None));
                return;
            }
        }
        self.item_ctr += 1;
        self.active_list.push(DockItem {
            id: self.item_ctr,
            original_app_id: info.app_id.clone(),
            toplevels: vec![(info, None)],
            desktop_info,
        });
    }

    /// Apply the `group_windows` setting to the non-pinned buttons.
    fn normalize_active_grouping(&mut self) {
        let items = std::mem::take(&mut self.active_list);
        if self.config.group_windows && !self.config.group_pinned_only {
            let mut merged: Vec<DockItem> = Vec::new();
            for item in items {
                if item.toplevels.is_empty() {
                    continue;
                }
                let app_id = item.original_app_id.clone();
                let desktop_id = item.desktop_info.id().to_string();
                if let Some(existing) = merged
                    .iter_mut()
                    .find(|e| item_matches_app(e, &app_id, &desktop_id))
                {
                    existing.toplevels.extend(item.toplevels);
                } else {
                    merged.push(item);
                }
            }
            self.active_list = merged;
        } else {
            let mut split = Vec::new();
            for mut item in items {
                if item.toplevels.is_empty() {
                    continue;
                }
                let mut toplevels = std::mem::take(&mut item.toplevels);
                item.toplevels.push(toplevels.remove(0));
                let de = item.desktop_info.clone();
                let app_id = item.original_app_id.clone();
                split.push(item);
                for t in toplevels {
                    self.item_ctr += 1;
                    split.push(DockItem {
                        id: self.item_ctr,
                        original_app_id: app_id.clone(),
                        toplevels: vec![t],
                        desktop_info: de.clone(),
                    });
                }
            }
            self.active_list = split;
        }
    }

    /// Reconcile `pinned_list`/`active_list` with the config after a config
    /// change: pinned apps stay in order and absorb their windows; active buttons
    /// are grouped or split according to `group_windows`.
    fn rebuild_lists(&mut self) {
        let mut pool: Vec<DockItem> = self
            .pinned_list
            .drain(..)
            .chain(self.active_list.drain(..))
            .collect();
        let favorites = self.config.favorites.clone();
        let mut new_pinned = Vec::with_capacity(favorites.len());
        for fav in favorites {
            let de = find_desktop_entries(&self.desktop_entries, std::slice::from_ref(&fav))
                .next()
                .unwrap_or_else(|| DesktopEntry::from_appid(fav.clone()));
            let desktop_id = de.id().to_string();
            let item = if let Some(pos) = pool
                .iter()
                .position(|it| item_matches_app(it, &fav, &desktop_id))
            {
                let mut item = pool.remove(pos);
                item.desktop_info = de;
                item.original_app_id = fav.clone();
                item
            } else {
                self.item_ctr += 1;
                DockItem {
                    id: self.item_ctr,
                    toplevels: Vec::new(),
                    desktop_info: de,
                    original_app_id: fav.clone(),
                }
            };
            new_pinned.push(item);
        }
        // Stray windows of a pinned app that were not part of its button yet.
        self.pinned_list = new_pinned;
        let mut active = Vec::new();
        for item in pool {
            let desktop_id = item.desktop_info.id().to_string();
            if let Some(pinned) = self
                .pinned_list
                .iter_mut()
                .find(|p| item_matches_app(p, &item.original_app_id, &desktop_id))
            {
                pinned.toplevels.extend(item.toplevels);
            } else {
                active.push(item);
            }
        }
        self.active_list = active;
        self.normalize_active_grouping();
    }

    /// Close any open popups.
    fn close_popups(&mut self) -> Task<cosmic::Action<Message>> {
        let mut commands = Vec::new();
        if let Some(popup) = self.popup.take() {
            commands.push(destroy_popup(popup.id));
        }
        if let Some(popup) = self.overflow_active_popup.take() {
            commands.push(destroy_popup(popup));
        }
        if let Some(popup) = self.overflow_favorites_popup.take() {
            commands.push(destroy_popup(popup));
        }
        if let Some(popup) = self.settings_popup.take() {
            commands.push(destroy_popup(popup));
        }
        if let Some(popup) = self.hover_popup.take() {
            commands.push(destroy_popup(popup.id));
        }
        Task::batch(commands)
    }

    /// Major-axis space the panel gave this applet (minus the divider), or `None`
    /// while the panel has not sent a size yet.
    fn taskbar_slot_width(&self) -> Option<f32> {
        self.core.applet.suggested_bounds.as_ref().map(|c| {
            // if we have a configure for width and height, we're in a overflow popup
            let len = match self.core.applet.anchor {
                PanelAnchor::Top | PanelAnchor::Bottom => c.width,
                PanelAnchor::Left | PanelAnchor::Right => c.height,
            };
            (len - 1.0).max(0.0)
        })
    }

    /// Indices into `active_list` of the buttons that are visible right now,
    /// ordered according to the configured sort order.
    fn visible_active_indices(&self) -> Vec<usize> {
        let mut indices: Vec<usize> = self
            .active_list
            .iter()
            .enumerate()
            .filter(|(_, item)| self.active_item_is_visible(item))
            .map(|(i, _)| i)
            .collect();
        let config = &self.config;
        indices.sort_by(|&a, &b| {
            let ia = &self.active_list[a];
            let ib = &self.active_list[b];
            if config.move_to_front_on_focus {
                let fa = ia
                    .toplevels
                    .iter()
                    .any(|(info, _)| info.state.contains(&State::Activated));
                let fb = ib
                    .toplevels
                    .iter()
                    .any(|(info, _)| info.state.contains(&State::Activated));
                match fb.cmp(&fa) {
                    std::cmp::Ordering::Equal => {}
                    ord => return ord,
                }
            }
            match config.sort_order {
                SortOrder::Creation => a.cmp(&b),
                SortOrder::AppName => {
                    let na = ia
                        .desktop_info
                        .full_name(&self.locales)
                        .map(|c| c.into_owned())
                        .unwrap_or_else(|| ia.original_app_id.clone());
                    let nb = ib
                        .desktop_info
                        .full_name(&self.locales)
                        .map(|c| c.into_owned())
                        .unwrap_or_else(|| ib.original_app_id.clone());
                    na.to_lowercase()
                        .cmp(&nb.to_lowercase())
                        .then_with(|| ia.id.cmp(&ib.id))
                }
                SortOrder::WindowTitle => {
                    let ta = ia
                        .toplevels
                        .first()
                        .map(|(i, _)| i.title.to_lowercase())
                        .unwrap_or_default();
                    let tb = ib
                        .toplevels
                        .first()
                        .map(|(i, _)| i.title.to_lowercase())
                        .unwrap_or_default();
                    ta.cmp(&tb).then_with(|| ia.id.cmp(&ib.id))
                }
                SortOrder::RecentlyFocused => {
                    let recency = |item: &DockItem| {
                        item.toplevels
                            .iter()
                            .filter_map(|(info, _)| {
                                self.focus_order.get(&info.foreign_toplevel).copied()
                            })
                            .max()
                            .unwrap_or(0)
                    };
                    recency(ib)
                        .cmp(&recency(ia))
                        .then_with(|| ia.id.cmp(&ib.id))
                }
            }
        });
        indices
    }

    /// Windows that actually get a button right now. `active_list` also holds
    /// windows from other workspaces/monitors, which `view` filters out — the
    /// layout math has to filter identically or it budgets for phantom buttons.
    fn visible_active_count(&self) -> usize {
        self.visible_active_indices().len()
    }

    fn labels_fit_at_min(&self, count: usize, available: f32) -> bool {
        let applet = &self.core.applet;
        let min_button =
            taskbar_button_chrome(applet, &self.config) + self.label_min_width();
        count as f32 * min_button <= available
    }

    /// Whether labels should actually be rendered for the current panel width.
    /// With `auto_icon_only`, labels are dropped before buttons overflow.
    fn effective_labels_for_active(&self, count: usize, reserve_chevron: bool) -> bool {
        if !self.show_labels_for_layout() {
            return false;
        }
        if !self.config.auto_icon_only || count == 0 {
            return true;
        }
        let Some(slot) = self.taskbar_slot_width() else {
            return true;
        };
        let applet = &self.core.applet;
        let reserved = self.pinned_reserved_extent(applet)
            + if reserve_chevron {
                taskbar_chevron_extent(applet, &self.config)
            } else {
                0.0
            };
        let available = (slot - reserved).max(0.0);
        self.labels_fit_at_min(count, available)
    }

    /// Label width to use when `count` window buttons share the panel: full width
    /// while there is room, shrinking toward the minimum as windows pile up (like
    /// the Windows taskbar) rather than pushing buttons off the panel edge.
    fn taskbar_fitted_label_width(&self, count: usize, reserve_chevron: bool) -> f32 {
        let applet = &self.core.applet;
        let max = self.label_max_width();
        // Vertical panels are icon-only, so the label width never applies.
        if !applet.is_horizontal() || count == 0 {
            return max;
        }
        let Some(slot) = self.taskbar_slot_width() else {
            return max;
        };
        let reserved = self.pinned_reserved_extent(applet)
            + if reserve_chevron {
                taskbar_chevron_extent(applet, &self.config)
            } else {
                0.0
            };
        let effective_count = if self.config.reserve_pinned_space {
            count
        } else {
            count + self.pinned_labeled_count()
        };
        let per_button =
            (slot - reserved).max(0.0) / effective_count.max(1) as f32
                - taskbar_button_chrome(applet, &self.config);
        per_button.clamp(self.label_min_width(), max)
    }

    /// How many buttons stay on the panel; anything past the cutoff moves into the
    /// overflow popup behind the "⌃" button. `None` means the whole list fits.
    ///
    /// Returns `(favorites_cutoff, active_cutoff)`.
    fn panel_overflow_lengths(&self) -> (Option<usize>, Option<usize>) {
        let Some(slot) = self.taskbar_slot_width() else {
            return (None, None);
        };
        let applet = &self.core.applet;
        let active_cnt = self.visible_active_count();
        let available = (slot - self.pinned_reserved_extent(applet)).max(0.0);
        let plain = taskbar_plain_button_extent(applet, &self.config);
        let labels_visible = self.show_labels_for_layout();
        let min_button = if labels_visible {
            if self.config.auto_icon_only && !self.labels_fit_at_min(active_cnt, available) {
                plain
            } else {
                taskbar_button_chrome(applet, &self.config) + self.label_min_width()
            }
        } else {
            plain
        };

        if active_cnt as f32 * min_button <= available {
            return (None, None);
        }
        // The chevron takes panel space too, but only an icon's worth.
        let fits =
            ((available - taskbar_chevron_extent(applet, &self.config)) / min_button).floor();
        let fits = if fits.is_finite() && fits >= 1.0 {
            fits as usize
        } else {
            1
        };
        // Stay strictly below the list length so `view` actually draws the
        // chevron — otherwise the hidden windows become unreachable.
        (None, Some(fits.min(active_cnt.saturating_sub(1)).max(1)))
    }

    fn currently_active_toplevel(&self) -> Vec<ExtForeignToplevelHandleV1> {
        if self.active_workspaces.is_empty() {
            return Vec::new();
        }
        let current_output = &self.core.applet.output_name;
        let mut focused_toplevels: Vec<ExtForeignToplevelHandleV1> = Vec::new();
        let active_workspaces = &self.active_workspaces;
        for toplevel_list in self.active_list.iter().chain(self.pinned_list.iter()) {
            for (t_info, _) in &toplevel_list.toplevels {
                if t_info.state.contains(&State::Activated)
                    && active_workspaces
                        .iter()
                        .any(|workspace| t_info.workspace.contains(workspace))
                    && t_info.output.iter().any(|x| {
                        self.output_list.get(x).is_some_and(|val| {
                            val.name.as_ref().is_some_and(|n| n == current_output)
                        })
                    })
                {
                    focused_toplevels.push(t_info.foreign_toplevel.clone());
                }
            }
        }
        focused_toplevels
    }

    fn find_desktop_entry_for_toplevel(
        &mut self,
        info: &ToplevelInfo,
        unicase_appid: Ascii<&str>,
    ) -> DesktopEntry {
        if let Some(appid) = fde::find_app_by_id(&self.desktop_entries, unicase_appid) {
            appid.clone()
        } else {
            // Update desktop entries in case it was not found.
            self.update_desktop_entries();
            if let Some(appid) = fde::find_app_by_id(&self.desktop_entries, unicase_appid) {
                appid.clone()
            } else {
                tracing::error!(id = info.app_id, "could not find desktop entry for app");
                let mut fallback_entry = fde::DesktopEntry::from_appid(info.app_id.clone());
                // proton opens games as steam_app_X, where X is either
                // the steam appid or "default". games with a steam appid
                // can have a desktop entry generated elsewhere; this
                // specifically handles non-steam games opened
                // under proton
                // in addition, try to match WINE entries who have its
                // appid = the full name of the executable (incl. .exe)
                let is_proton_game = info.app_id == "steam_app_default";
                if is_proton_game || info.app_id.ends_with(".exe") {
                    for entry in &self.desktop_entries {
                        let localised_name = entry.name(&self.locales).unwrap_or_default();
                        if localised_name == info.title {
                            // if this is a proton game, we only want
                            // to look for game entries
                            if is_proton_game
                                && !entry.categories().unwrap_or_default().contains(&"Game")
                            {
                                continue;
                            }
                            fallback_entry = entry.clone();
                            break;
                        }
                    }
                }
                fallback_entry
            }
        }
    }

    // Check if a specific toplevel is focused
    fn is_focused(&self, handle: &ExtForeignToplevelHandleV1) -> bool {
        self.currently_active_toplevel().contains(handle)
    }

    /// Whether this exact window is active according to the compositor,
    /// regardless of which output/workspace this applet lives on. Used for
    /// click-to-minimize so a taskbar on one screen can minimize an active
    /// window shown from another screen.
    fn is_toplevel_activated(&self, handle: &ExtForeignToplevelHandleV1) -> bool {
        self.active_list
            .iter()
            .chain(self.pinned_list.iter())
            .flat_map(|item| item.toplevels.iter())
            .any(|(info, _)| {
                &info.foreign_toplevel == handle && info.state.contains(&State::Activated)
            })
    }

    // Check if a specific toplevel button is currently hovered
    fn is_hovered(&self, handle: &ExtForeignToplevelHandleV1) -> bool {
        self.hovered_toplevel.as_ref() == Some(handle)
    }

    fn find_item(&self, id: u32) -> Option<&DockItem> {
        self.pinned_list
            .iter()
            .chain(self.active_list.iter())
            .find(|item| item.id == id)
    }

    fn item_is_pinned(&self, id: u32) -> bool {
        self.pinned_list.iter().any(|item| item.id == id)
    }

    fn send_toplevel(&self, request: ToplevelRequest) {
        if let Some(tx) = self.wayland_sender.as_ref() {
            let _ = tx.send(WaylandRequest::Toplevel(request));
        }
    }

    /// Toplevels of an item that are currently shown on the taskbar.
    fn shown_toplevels(&self, item: &DockItem, is_pinned: bool) -> Vec<ToplevelInfo> {
        item.toplevels
            .iter()
            .filter(|(info, _)| {
                if is_pinned {
                    self.is_toplevel_shown(info)
                } else {
                    self.is_active_toplevel_shown(info)
                }
            })
            .map(|(info, _)| info.clone())
            .collect()
    }

    fn target_toplevel_shown(&self, item: &DockItem, is_pinned: bool) -> Option<ToplevelInfo> {
        let shown = self.shown_toplevels(item, is_pinned);
        shown
            .iter()
            .find(|info| info.state.contains(&State::Activated))
            .or_else(|| shown.first())
            .cloned()
    }

    fn next_item_toplevel(&self, item: &DockItem, is_pinned: bool) -> Option<ToplevelInfo> {
        let shown = self.shown_toplevels(item, is_pinned);
        if shown.is_empty() {
            return None;
        }
        let current = shown
            .iter()
            .position(|info| info.state.contains(&State::Activated));
        let next = match current {
            Some(pos) => (pos + 1) % shown.len(),
            None => 0,
        };
        Some(shown[next].clone())
    }

    fn launch_item(&mut self, item: &DockItem) -> Task<cosmic::Action<Message>> {
        if let Some(msg) = launch_on_preferred_gpu(&item.desktop_info, self.gpus.as_deref()) {
            cosmic::Application::update(self, msg)
        } else {
            Task::none()
        }
    }

    fn handle_item_click(
        &mut self,
        id: u32,
        parent: window::Id,
    ) -> Task<cosmic::Action<Message>> {
        let Some(item) = self.find_item(id).cloned() else {
            return Task::none();
        };
        let is_pinned = self.item_is_pinned(id);
        let shown = self.shown_toplevels(&item, is_pinned);
        if shown.is_empty() {
            return self.launch_item(&item);
        }
        if shown.len() > 1 {
            match self.config.group_click_action {
                GroupClickAction::OpenList => {
                    return cosmic::Application::update(self, Message::ToplevelListPopup(id, parent));
                }
                GroupClickAction::ActivateLast => {
                    let chosen = shown
                        .iter()
                        .max_by_key(|info| {
                            self.focus_order
                                .get(&info.foreign_toplevel)
                                .copied()
                                .unwrap_or(0)
                        })
                        .cloned()
                        .unwrap_or_else(|| shown[0].clone());
                    self.send_toplevel(ToplevelRequest::Activate(chosen.foreign_toplevel));
                }
                GroupClickAction::Cycle => {
                    let next = self
                        .next_item_toplevel(&item, is_pinned)
                        .unwrap_or_else(|| shown[0].clone());
                    self.send_toplevel(ToplevelRequest::Activate(next.foreign_toplevel));
                }
            }
        } else {
            let info = &shown[0];
            let handle = info.foreign_toplevel.clone();
            let active = self.is_toplevel_activated(&handle);
            if active {
                match self.config.click_action {
                    ClickAction::Minimize => {
                        self.send_toplevel(ToplevelRequest::Minimize(handle));
                    }
                    ClickAction::DoNothing => {}
                    ClickAction::CycleWindows => {
                        if let Some(next) = self.next_item_toplevel(&item, is_pinned) {
                            if next.foreign_toplevel != handle {
                                self.send_toplevel(ToplevelRequest::Activate(
                                    next.foreign_toplevel,
                                ));
                            }
                        }
                    }
                }
            } else {
                self.send_toplevel(ToplevelRequest::Activate(handle));
            }
        }
        if let Some(p) = self.popup.take() {
            return destroy_popup(p.id);
        }
        Task::none()
    }

    fn handle_item_double_click(
        &mut self,
        id: u32,
        _parent: window::Id,
    ) -> Task<cosmic::Action<Message>> {
        if self.config.double_click_action == DoubleClickAction::Disabled {
            return Task::none();
        }
        let Some(item) = self.find_item(id).cloned() else {
            return Task::none();
        };
        let is_pinned = self.item_is_pinned(id);
        let Some(target) = self.target_toplevel_shown(&item, is_pinned) else {
            return self.launch_item(&item);
        };
        match self.config.double_click_action {
            DoubleClickAction::MaximizeRestore => {
                let maximized = target.state.contains(&State::Maximized);
                self.send_toplevel(ToplevelRequest::SetMaximized(
                    target.foreign_toplevel,
                    !maximized,
                ));
            }
            DoubleClickAction::CloseWindow => {
                self.send_toplevel(ToplevelRequest::Quit(target.foreign_toplevel));
            }
            DoubleClickAction::Disabled => {}
        }
        Task::none()
    }

    fn handle_middle_click(
        &mut self,
        id: u32,
        _parent: window::Id,
    ) -> Task<cosmic::Action<Message>> {
        let Some(item) = self.find_item(id).cloned() else {
            return Task::none();
        };
        let is_pinned = self.item_is_pinned(id);
        let target = self.target_toplevel_shown(&item, is_pinned);
        match self.config.middle_click_action {
            MiddleClickAction::NewWindow => self.launch_item(&item),
            MiddleClickAction::CloseWindow => {
                if let Some(target) = target {
                    self.send_toplevel(ToplevelRequest::Quit(target.foreign_toplevel));
                }
                Task::none()
            }
            MiddleClickAction::Minimize => {
                if let Some(target) = target {
                    self.send_toplevel(ToplevelRequest::Minimize(target.foreign_toplevel));
                }
                Task::none()
            }
        }
    }

    fn taskbar_handles_in_order(&self) -> Vec<ExtForeignToplevelHandleV1> {
        let mut handles = Vec::new();
        let mut push_item = |item: &DockItem, pinned: bool| {
            for info in self.shown_toplevels(item, pinned) {
                handles.push(info.foreign_toplevel);
            }
        };
        if self.config.pinned_position == PinnedPosition::Start {
            for item in &self.pinned_list {
                if self.pinned_item_is_visible(item) {
                    push_item(item, true);
                }
            }
            for idx in self.visible_active_indices() {
                push_item(&self.active_list[idx], false);
            }
        } else {
            for idx in self.visible_active_indices() {
                push_item(&self.active_list[idx], false);
            }
            for item in &self.pinned_list {
                if self.pinned_item_is_visible(item) {
                    push_item(item, true);
                }
            }
        }
        handles
    }

    fn cycle_taskbar_windows(&mut self, step: i8) {
        let handles = self.taskbar_handles_in_order();
        if handles.is_empty() {
            return;
        }
        let current = handles.iter().position(|h| self.is_toplevel_activated(h));
        let len = handles.len() as isize;
        let next = match current {
            Some(i) => (i as isize + step as isize).rem_euclid(len) as usize,
            None if step >= 0 => 0,
            None => len as usize - 1,
        };
        self.send_toplevel(ToplevelRequest::Activate(handles[next].clone()));
    }

    fn reorder_item(&mut self, id: u32, step: i8) {
        if step == 0 {
            return;
        }
        if let Some(pos) = self.pinned_list.iter().position(|item| item.id == id) {
            let target = pos as isize + step as isize;
            if target >= 0 && (target as usize) < self.pinned_list.len() {
                self.pinned_list.swap(pos, target as usize);
                self.config.favorites = self
                    .pinned_list
                    .iter()
                    .map(|item| item.original_app_id.clone())
                    .collect();
                self.save_config();
            }
            return;
        }
        let visible = self.visible_active_indices();
        let Some(pos) = visible
            .iter()
            .position(|&idx| self.active_list[idx].id == id)
        else {
            return;
        };
        let target_pos = pos as isize + step as isize;
        if target_pos < 0 || target_pos as usize >= visible.len() {
            return;
        }
        let a = visible[pos];
        let b = visible[target_pos as usize];
        self.active_list.swap(a, b);
    }

    fn close_hover_popup(&mut self) -> Task<cosmic::Action<Message>> {
        if let Some(popup) = self.hover_popup.take() {
            return destroy_popup(popup.id);
        }
        Task::none()
    }
}

impl CosmicAppList {
    fn view_settings(&self) -> Element<'_, Message> {
        let config = &self.config;
        let settings_col = column![
            row![
                text::title3(fl!("settings-title")).width(Length::Fill),
                button::custom(text::body(fl!("done")))
                    .class(Button::Suggested)
                    .padding([4, 10])
                    .on_press(Message::CloseSettings),
            ]
            .align_y(Alignment::Center)
            .spacing(8),
            divider::horizontal::light(),
            text::heading(fl!("section-appearance")),
            settings_toggle(
                fl!("show-labels"),
                config.show_labels,
                Message::SetShowLabels
            ),
            settings_toggle(
                fl!("auto-icon-only"),
                config.auto_icon_only,
                Message::SetAutoIconOnly
            ),
            settings_choices(
                fl!("label-content"),
                vec![
                    (
                        fl!("label-title"),
                        config.label_content == LabelContent::WindowTitle,
                        Message::SetLabelContent(LabelContent::WindowTitle),
                    ),
                    (
                        fl!("label-app"),
                        config.label_content == LabelContent::AppName,
                        Message::SetLabelContent(LabelContent::AppName),
                    ),
                    (
                        fl!("label-both"),
                        config.label_content == LabelContent::TitleAndApp,
                        Message::SetLabelContent(LabelContent::TitleAndApp),
                    ),
                ],
            ),
            settings_choices(
                fl!("label-width"),
                vec![
                    (
                        fl!("width-compact"),
                        config.label_width == LabelWidth::Compact,
                        Message::SetLabelWidth(LabelWidth::Compact),
                    ),
                    (
                        fl!("width-normal"),
                        config.label_width == LabelWidth::Normal,
                        Message::SetLabelWidth(LabelWidth::Normal),
                    ),
                    (
                        fl!("width-wide"),
                        config.label_width == LabelWidth::Wide,
                        Message::SetLabelWidth(LabelWidth::Wide),
                    ),
                ],
            ),
            settings_choices(
                fl!("label-ellipsis"),
                vec![
                    (
                        fl!("ellipsis-end"),
                        config.label_ellipsis == LabelEllipsis::End,
                        Message::SetLabelEllipsis(LabelEllipsis::End),
                    ),
                    (
                        fl!("ellipsis-start"),
                        config.label_ellipsis == LabelEllipsis::Start,
                        Message::SetLabelEllipsis(LabelEllipsis::Start),
                    ),
                    (
                        fl!("ellipsis-middle"),
                        config.label_ellipsis == LabelEllipsis::Middle,
                        Message::SetLabelEllipsis(LabelEllipsis::Middle),
                    ),
                ],
            ),
            settings_toggle(
                fl!("tooltip-app-name"),
                config.tooltip_app_name,
                Message::SetTooltipAppName
            ),
            settings_toggle(
                fl!("label-uppercase"),
                config.label_uppercase,
                Message::SetLabelUppercase
            ),
            settings_toggle(
                fl!("label-monospace"),
                config.label_monospace,
                Message::SetLabelMonospace
            ),
            settings_toggle(
                fl!("show-indicators"),
                config.show_indicators,
                Message::SetShowIndicators
            ),
            settings_choices(
                fl!("indicator-style"),
                vec![
                    (
                        fl!("indicator-dot"),
                        config.indicator_style == IndicatorStyle::Dot,
                        Message::SetIndicatorStyle(IndicatorStyle::Dot),
                    ),
                    (
                        fl!("indicator-underline"),
                        config.indicator_style == IndicatorStyle::Underline,
                        Message::SetIndicatorStyle(IndicatorStyle::Underline),
                    ),
                    (
                        fl!("indicator-pill"),
                        config.indicator_style == IndicatorStyle::Pill,
                        Message::SetIndicatorStyle(IndicatorStyle::Pill),
                    ),
                    (
                        fl!("indicator-off"),
                        config.indicator_style == IndicatorStyle::Off,
                        Message::SetIndicatorStyle(IndicatorStyle::Off),
                    ),
                ],
            ),
            settings_toggle(
                fl!("neutral-indicator"),
                config.neutral_indicator_color,
                Message::SetNeutralIndicatorColor
            ),
            settings_toggle(
                fl!("highlight-focused"),
                config.highlight_focused,
                Message::SetHighlightFocused
            ),
            settings_toggle(
                fl!("show-previews"),
                config.show_previews,
                Message::SetShowPreviews
            ),
            settings_toggle(
                fl!("hover-previews"),
                config.hover_previews,
                Message::SetHoverPreviews
            ),
            settings_choices(
                fl!("minimized-windows"),
                vec![
                    (
                        fl!("minimized-show"),
                        config.minimized_display == MinimizedDisplay::Show,
                        Message::SetMinimizedDisplay(MinimizedDisplay::Show),
                    ),
                    (
                        fl!("minimized-dim"),
                        config.minimized_display == MinimizedDisplay::Dim,
                        Message::SetMinimizedDisplay(MinimizedDisplay::Dim),
                    ),
                    (
                        fl!("minimized-hide"),
                        config.minimized_display == MinimizedDisplay::Hide,
                        Message::SetMinimizedDisplay(MinimizedDisplay::Hide),
                    ),
                ],
            ),
            settings_choices(
                fl!("icon-size"),
                vec![
                    (
                        fl!("size-small"),
                        config.icon_scale == IconScale::Small,
                        Message::SetIconScale(IconScale::Small),
                    ),
                    (
                        fl!("size-normal"),
                        config.icon_scale == IconScale::Normal,
                        Message::SetIconScale(IconScale::Normal),
                    ),
                    (
                        fl!("size-large"),
                        config.icon_scale == IconScale::Large,
                        Message::SetIconScale(IconScale::Large),
                    ),
                ],
            ),
            settings_choices(
                fl!("button-shape"),
                vec![
                    (
                        fl!("shape-panel"),
                        config.button_shape == ButtonShape::Panel,
                        Message::SetButtonShape(ButtonShape::Panel),
                    ),
                    (
                        fl!("shape-square"),
                        config.button_shape == ButtonShape::Square,
                        Message::SetButtonShape(ButtonShape::Square),
                    ),
                    (
                        fl!("shape-rounded"),
                        config.button_shape == ButtonShape::Rounded,
                        Message::SetButtonShape(ButtonShape::Rounded),
                    ),
                    (
                        fl!("shape-pill"),
                        config.button_shape == ButtonShape::Pill,
                        Message::SetButtonShape(ButtonShape::Pill),
                    ),
                ],
            ),
            settings_choices(
                fl!("button-spacing"),
                vec![
                    (
                        fl!("spacing-compact"),
                        config.button_spacing == ButtonSpacing::Compact,
                        Message::SetButtonSpacing(ButtonSpacing::Compact),
                    ),
                    (
                        fl!("spacing-normal"),
                        config.button_spacing == ButtonSpacing::Normal,
                        Message::SetButtonSpacing(ButtonSpacing::Normal),
                    ),
                    (
                        fl!("spacing-spacious"),
                        config.button_spacing == ButtonSpacing::Spacious,
                        Message::SetButtonSpacing(ButtonSpacing::Spacious),
                    ),
                ],
            ),
            divider::horizontal::light(),
            text::heading(fl!("section-behavior")),
            settings_toggle(
                fl!("group-windows"),
                config.group_windows,
                Message::SetGroupWindows
            ),
            settings_toggle(
                fl!("group-pinned-only"),
                config.group_pinned_only,
                Message::SetGroupPinnedOnly
            ),
            settings_choices(
                fl!("group-click"),
                vec![
                    (
                        fl!("group-click-list"),
                        config.group_click_action == GroupClickAction::OpenList,
                        Message::SetGroupClickAction(GroupClickAction::OpenList),
                    ),
                    (
                        fl!("group-click-last"),
                        config.group_click_action == GroupClickAction::ActivateLast,
                        Message::SetGroupClickAction(GroupClickAction::ActivateLast),
                    ),
                    (
                        fl!("group-click-cycle"),
                        config.group_click_action == GroupClickAction::Cycle,
                        Message::SetGroupClickAction(GroupClickAction::Cycle),
                    ),
                ],
            ),
            settings_choices(
                fl!("click-focused"),
                vec![
                    (
                        fl!("click-minimize"),
                        config.click_action == ClickAction::Minimize,
                        Message::SetClickAction(ClickAction::Minimize),
                    ),
                    (
                        fl!("click-nothing"),
                        config.click_action == ClickAction::DoNothing,
                        Message::SetClickAction(ClickAction::DoNothing),
                    ),
                    (
                        fl!("click-cycle"),
                        config.click_action == ClickAction::CycleWindows,
                        Message::SetClickAction(ClickAction::CycleWindows),
                    ),
                ],
            ),
            settings_choices(
                fl!("double-click"),
                vec![
                    (
                        fl!("double-maximize"),
                        config.double_click_action == DoubleClickAction::MaximizeRestore,
                        Message::SetDoubleClickAction(DoubleClickAction::MaximizeRestore),
                    ),
                    (
                        fl!("double-close"),
                        config.double_click_action == DoubleClickAction::CloseWindow,
                        Message::SetDoubleClickAction(DoubleClickAction::CloseWindow),
                    ),
                    (
                        fl!("double-off"),
                        config.double_click_action == DoubleClickAction::Disabled,
                        Message::SetDoubleClickAction(DoubleClickAction::Disabled),
                    ),
                ],
            ),
            settings_choices(
                fl!("middle-click"),
                vec![
                    (
                        fl!("middle-click-launch"),
                        config.middle_click_action == MiddleClickAction::NewWindow,
                        Message::SetMiddleClickAction(MiddleClickAction::NewWindow),
                    ),
                    (
                        fl!("middle-click-close"),
                        config.middle_click_action == MiddleClickAction::CloseWindow,
                        Message::SetMiddleClickAction(MiddleClickAction::CloseWindow),
                    ),
                    (
                        fl!("middle-click-minimize"),
                        config.middle_click_action == MiddleClickAction::Minimize,
                        Message::SetMiddleClickAction(MiddleClickAction::Minimize),
                    ),
                ],
            ),
            settings_choices(
                fl!("sort-order"),
                vec![
                    (
                        fl!("sort-creation"),
                        config.sort_order == SortOrder::Creation,
                        Message::SetSortOrder(SortOrder::Creation),
                    ),
                    (
                        fl!("sort-app"),
                        config.sort_order == SortOrder::AppName,
                        Message::SetSortOrder(SortOrder::AppName),
                    ),
                    (
                        fl!("sort-title"),
                        config.sort_order == SortOrder::WindowTitle,
                        Message::SetSortOrder(SortOrder::WindowTitle),
                    ),
                    (
                        fl!("sort-recent"),
                        config.sort_order == SortOrder::RecentlyFocused,
                        Message::SetSortOrder(SortOrder::RecentlyFocused),
                    ),
                ],
            ),
            settings_toggle(
                fl!("move-to-front"),
                config.move_to_front_on_focus,
                Message::SetMoveToFront
            ),
            settings_toggle(
                fl!("scroll-cycles"),
                config.scroll_cycles_windows,
                Message::SetScrollCyclesWindows
            ),
            settings_choices(
                fl!("windows-from"),
                vec![
                    (
                        fl!("filter-all"),
                        config.filter_top_levels.is_none(),
                        Message::SetFilter(None),
                    ),
                    (
                        fl!("filter-workspace"),
                        config.filter_top_levels == Some(ToplevelFilter::ActiveWorkspace),
                        Message::SetFilter(Some(ToplevelFilter::ActiveWorkspace)),
                    ),
                    (
                        fl!("filter-output"),
                        config.filter_top_levels == Some(ToplevelFilter::ConfiguredOutput),
                        Message::SetFilter(Some(ToplevelFilter::ConfiguredOutput)),
                    ),
                ],
            ),
            divider::horizontal::light(),
            text::heading(fl!("section-pinned")),
            text::caption(fl!("pinned-hint")),
            settings_toggle(
                fl!("show-pinned"),
                config.show_pinned,
                Message::SetShowPinned
            ),
            settings_choices(
                fl!("pinned-position"),
                vec![
                    (
                        fl!("pinned-start"),
                        config.pinned_position == PinnedPosition::Start,
                        Message::SetPinnedPosition(PinnedPosition::Start),
                    ),
                    (
                        fl!("pinned-end"),
                        config.pinned_position == PinnedPosition::End,
                        Message::SetPinnedPosition(PinnedPosition::End),
                    ),
                ],
            ),
            settings_toggle(
                fl!("pinned-icon-only"),
                config.pinned_icon_only,
                Message::SetPinnedIconOnly
            ),
            settings_toggle(
                fl!("reserve-pinned-space"),
                config.reserve_pinned_space,
                Message::SetReservePinnedSpace
            ),
            settings_toggle(
                fl!("unpin-when-closed"),
                config.unpin_when_closed,
                Message::SetUnpinWhenClosed
            ),
            settings_toggle(
                fl!("pin-only-mode"),
                config.pin_only_mode,
                Message::SetPinOnlyMode
            ),
            settings_toggle(
                fl!("show-pinned-separator"),
                config.show_pinned_separator,
                Message::SetShowPinnedSeparator
            ),
            divider::horizontal::light(),
            row![
                horizontal_space(),
                button::custom(text::body(fl!("reset-settings")))
                    .class(Button::Destructive)
                    .padding([4, 10])
                    .on_press(Message::ResetSettings),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(10)
        .padding(16)
        .max_width(380);

        let themed = container(scrollable(settings_col).height(Length::Shrink))
            .padding(1)
            .class(theme::Container::custom(|theme| {
                let cosmic = theme.cosmic();
                let component = &cosmic.background.component;
                container::Style {
                    icon_color: Some(component.on.into()),
                    text_color: Some(component.on.into()),
                    background: Some(Background::Color(component.base.into())),
                    border: Border {
                        radius: cosmic.radius_s().into(),
                        width: 1.0,
                        color: component.divider.into(),
                    },
                    ..Default::default()
                }
            }))
            .height(Length::Shrink)
            .width(Length::Fill);

        self.core
            .applet
            .popup_container(themed)
            .limits(
                Limits::NONE
                    .min_width(300.)
                    .min_height(200.)
                    .max_width(380.)
                    .max_height(640.),
            )
            .into()
    }
}

impl cosmic::Application for CosmicAppList {
    type Message = Message;
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = ();
    const APP_ID: &'static str = APP_ID;

    fn init(core: cosmic::app::Core, _flags: Self::Flags) -> (Self, app::Task<Self::Message>) {
        let config = load_config();

        let mut app_list = Self {
            core,
            config,
            locales: get_languages_from_env(),
            ..Default::default()
        };

        app_list.update_desktop_entries();
        app_list.rebuild_lists();
        app_list.item_ctr = app_list.item_ctr.max(app_list.pinned_list.len() as u32);

        (
            app_list,
            Task::perform(try_get_gpus(), |gpus| {
                cosmic::Action::App(Message::GpuRequest(gpus))
            }),
        )
    }

    fn core(&self) -> &cosmic::app::Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut cosmic::app::Core {
        &mut self.core
    }

    fn update(&mut self, message: Self::Message) -> app::Task<Self::Message> {
        match message {
            Message::Popup(id, parent_window_id) => {
                if let Some(Popup {
                    parent,
                    id: popup_id,
                    ..
                }) = self.popup.take()
                {
                    if parent == parent_window_id {
                        return destroy_popup(popup_id);
                    } else {
                        self.overflow_active_popup = None;
                        self.overflow_favorites_popup = None;
                        return Task::batch([destroy_popup(popup_id), destroy_popup(parent)]);
                    }
                }
                if let Some(toplevel_group) = self
                    .active_list
                    .iter()
                    .chain(self.pinned_list.iter())
                    .find(|t| t.id == id)
                {
                    let Some(rectangle) = self.rectangles.get(&toplevel_group.id.into()) else {
                        tracing::error!("No rectangle found for toplevel group");
                        return Task::none();
                    };

                    if self.config.show_previews {
                        for (info, _) in &toplevel_group.toplevels {
                            if let Some(tx) = self.wayland_sender.as_ref() {
                                let _ = tx.send(WaylandRequest::Screencopy(
                                    info.foreign_toplevel.clone(),
                                ));
                            }
                        }
                    }

                    let new_id = window::Id::unique();
                    self.popup = Some(Popup {
                        parent: parent_window_id,
                        id: new_id,
                        dock_item: toplevel_group.clone(),
                        popup_type: PopupType::RightClickMenu,
                    });

                    let mut popup_settings = self.core.applet.get_popup_settings(
                        parent_window_id,
                        new_id,
                        None,
                        None,
                        None,
                    );
                    let iced::Rectangle {
                        x,
                        y,
                        width,
                        height,
                    } = *rectangle;
                    popup_settings.positioner.anchor_rect = iced::Rectangle::<i32> {
                        x: x as i32,
                        y: y as i32,
                        width: width as i32,
                        height: height as i32,
                    };

                    let gpu_update = Task::perform(try_get_gpus(), |gpus| {
                        cosmic::Action::App(Message::GpuRequest(gpus))
                    });
                    let mut cmds = vec![gpu_update, get_popup(popup_settings)];
                    if let Some(p) = self.settings_popup.take() {
                        cmds.push(destroy_popup(p));
                    }
                    return Task::batch(cmds);
                }
            }
            Message::ToplevelListPopup(id, parent_window_id) => {
                if let Some(Popup {
                    parent,
                    id: popup_id,
                    ..
                }) = self.popup.take()
                {
                    if parent == parent_window_id {
                        return destroy_popup(popup_id);
                    } else {
                        self.overflow_active_popup = None;
                        self.overflow_favorites_popup = None;
                        return Task::batch([destroy_popup(popup_id), destroy_popup(parent)]);
                    }
                }
                if let Some(toplevel_group) = self
                    .active_list
                    .iter()
                    .chain(self.pinned_list.iter())
                    .find(|t| t.id == id)
                {
                    for (info, _) in &toplevel_group.toplevels {
                        if let Some(tx) = self.wayland_sender.as_ref() {
                            let _ =
                                tx.send(WaylandRequest::Screencopy(info.foreign_toplevel.clone()));
                        }
                    }

                    let Some(rectangle) = self.rectangles.get(&toplevel_group.id.into()) else {
                        return Task::none();
                    };

                    let new_id = window::Id::unique();
                    self.popup = Some(Popup {
                        parent: parent_window_id,
                        id: new_id,
                        dock_item: toplevel_group.clone(),
                        popup_type: PopupType::ToplevelList,
                    });

                    let mut popup_settings = self.core.applet.get_popup_settings(
                        parent_window_id,
                        new_id,
                        None,
                        None,
                        None,
                    );
                    let iced::Rectangle {
                        x,
                        y,
                        width,
                        height,
                    } = *rectangle;
                    popup_settings.positioner.anchor_rect = iced::Rectangle::<i32> {
                        x: x as i32,
                        y: y as i32,
                        width: width as i32,
                        height: height as i32,
                    };
                    let max_windows = 7.0;
                    let window_spacing = 8.0;
                    popup_settings.positioner.size_limits = match self.core.applet.anchor {
                        PanelAnchor::Right | PanelAnchor::Left => Limits::NONE
                            .min_width(100.0)
                            .min_height(30.0)
                            .max_width(window_spacing * 2.0 + TOPLEVEL_BUTTON_WIDTH)
                            .max_height(
                                TOPLEVEL_BUTTON_HEIGHT * max_windows
                                    + window_spacing * (max_windows + 1.0),
                            ),
                        PanelAnchor::Bottom | PanelAnchor::Top => Limits::NONE
                            .min_width(30.0)
                            .min_height(100.0)
                            .max_width(
                                TOPLEVEL_BUTTON_WIDTH * max_windows
                                    + window_spacing * (max_windows + 1.0),
                            )
                            .max_height(window_spacing * 2.0 + TOPLEVEL_BUTTON_HEIGHT),
                    };

                    return get_popup(popup_settings);
                }
            }
            Message::ToplevelHoverChanged(handle, entering) => {
                match (entering, &self.hovered_toplevel) {
                    (true, _) => self.hovered_toplevel = Some(handle),
                    // prevents race condition
                    (false, Some(h)) if h == &handle => self.hovered_toplevel = None,
                    _ => {}
                }
            }
            Message::PinApp(id) => {
                if let Some(i) = self.active_list.iter().position(|t| t.id == id) {
                    let entry = self.active_list.remove(i);
                    self.config.add_pinned(
                        entry.original_app_id.clone(),
                        &Config::new(APP_ID, AppListConfig::VERSION).unwrap(),
                    );
                    self.pinned_list.push(entry);
                }
                self.rebuild_lists();
                if let Some(Popup { id: popup_id, .. }) = self.popup.take() {
                    return destroy_popup(popup_id);
                }
            }
            Message::UnpinApp(id) => {
                if let Some(i) = self.pinned_list.iter().position(|t| t.id == id) {
                    let entry = self.pinned_list.remove(i);

                    self.config.remove_pinned(
                        &entry.original_app_id,
                        &Config::new(APP_ID, AppListConfig::VERSION).unwrap(),
                    );

                    self.rectangles.remove(&entry.id.into());
                    if !entry.toplevels.is_empty() {
                        self.active_list.push(entry);
                    }
                }
                self.rebuild_lists();
                if let Some(Popup { id: popup_id, .. }) = self.popup.take() {
                    return destroy_popup(popup_id);
                }
            }
            Message::Activate(handle) => {
                if let Some(tx) = self.wayland_sender.as_ref() {
                    let _ = tx.send(WaylandRequest::Toplevel(ToplevelRequest::Activate(handle)));
                }
                if let Some(p) = self.popup.take() {
                    return destroy_popup(p.id);
                }
            }
            Message::Toggle(handle) => {
                if self.is_toplevel_activated(&handle)
                    && self.config.click_action == ClickAction::DoNothing
                {
                    return Task::none();
                }
                let minimize = self.is_toplevel_activated(&handle)
                    && self.config.click_action != ClickAction::CycleWindows;
                if let Some(tx) = self.wayland_sender.as_ref() {
                    let _ = tx.send(WaylandRequest::Toplevel(if minimize {
                        ToplevelRequest::Minimize(handle)
                    } else {
                        ToplevelRequest::Activate(handle)
                    }));
                }
                if let Some(p) = self.popup.take() {
                    return destroy_popup(p.id);
                }
            }
            Message::ItemClick(id, parent) => {
                if self
                    .suppress_clicks_until
                    .is_some_and(|until| Instant::now() < until)
                {
                    return Task::none();
                }
                if self.config.double_click_action == DoubleClickAction::Disabled {
                    return self.handle_item_click(id, parent);
                }
                self.click_seq = self.click_seq.wrapping_add(1);
                let seq = self.click_seq;
                self.pending_click = Some((seq, id, parent));
                return Task::perform(
                    sleep(Duration::from_millis(220)),
                    move |()| Message::CommitClick(seq),
                )
                .map(cosmic::action::app);
            }
            Message::CommitClick(seq) => {
                if let Some((pending_seq, id, parent)) = self.pending_click.take() {
                    if pending_seq == seq {
                        let task = self.handle_item_click(id, parent);
                        let close = self.close_hover_popup();
                        return Task::batch([task, close]);
                    }
                }
            }
            Message::ItemDoubleClick(id, parent) => {
                self.click_seq = self.click_seq.wrapping_add(1);
                self.pending_click = None;
                self.suppress_clicks_until = Some(Instant::now() + Duration::from_millis(280));
                let task = self.handle_item_double_click(id, parent);
                let close = self.close_hover_popup();
                return Task::batch([task, close]);
            }
            Message::MiddleClick(id, parent) => {
                let task = self.handle_middle_click(id, parent);
                let close = self.close_hover_popup();
                return Task::batch([task, close]);
            }
            Message::ItemScroll(id, step) => {
                if self.modifiers.shift() {
                    self.reorder_item(id, step);
                } else if self.config.scroll_cycles_windows {
                    self.cycle_taskbar_windows(step);
                }
            }
            Message::ItemHover(id, parent, entering) => {
                if entering {
                    if !self.config.hover_previews
                        || self.popup.is_some()
                        || self.settings_popup.is_some()
                        || self.overflow_active_popup.is_some()
                        || self.overflow_favorites_popup.is_some()
                    {
                        return Task::none();
                    }
                    self.hovered_item = Some(id);
                    if let Some(item) = self.find_item(id).cloned() {
                        let is_pinned = self.item_is_pinned(id);
                        for info in self.shown_toplevels(&item, is_pinned) {
                            if let Some(tx) = self.wayland_sender.as_ref() {
                                let _ = tx.send(WaylandRequest::Screencopy(
                                    info.foreign_toplevel,
                                ));
                            }
                        }
                    }
                    return Task::perform(
                        sleep(Duration::from_millis(450)),
                        move |()| Message::HoverShow(id, parent),
                    )
                    .map(cosmic::action::app);
                } else if self.hovered_item == Some(id) {
                    self.hovered_item = None;
                    if self
                        .hover_popup
                        .as_ref()
                        .is_some_and(|popup| popup.dock_item.id == id)
                    {
                        return self.close_hover_popup();
                    }
                }
            }
            Message::HoverShow(id, parent) => {
                if self.hovered_item != Some(id)
                    || !self.config.hover_previews
                    || self.popup.is_some()
                    || self.settings_popup.is_some()
                    || self.overflow_active_popup.is_some()
                    || self.overflow_favorites_popup.is_some()
                {
                    return Task::none();
                }
                let Some(item) = self.find_item(id).cloned() else {
                    return Task::none();
                };
                let Some(rectangle) = self.rectangles.get(&DockItemId::Item(id)).copied() else {
                    return Task::none();
                };
                let mut cmds = Vec::new();
                if let Some(p) = self.hover_popup.take() {
                    cmds.push(destroy_popup(p.id));
                }
                let new_id = window::Id::unique();
                self.hover_popup = Some(Popup {
                    parent,
                    id: new_id,
                    dock_item: item,
                    popup_type: PopupType::HoverPreview,
                });
                let mut popup_settings =
                    self.core
                        .applet
                        .get_popup_settings(parent, new_id, None, None, None);
                popup_settings.positioner.anchor_rect = iced::Rectangle::<i32> {
                    x: rectangle.x as i32,
                    y: rectangle.y as i32,
                    width: rectangle.width as i32,
                    height: rectangle.height as i32,
                };
                popup_settings.positioner.size_limits = Limits::NONE
                    .min_width(1.)
                    .min_height(1.)
                    .max_width(320.)
                    .max_height(230.);
                cmds.push(get_popup(popup_settings));
                return Task::batch(cmds);
            }
            Message::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers;
            }
            Message::CloseToplevel(handle) => {
                if let Some(tx) = self.wayland_sender.as_ref() {
                    let _ = tx.send(WaylandRequest::Toplevel(ToplevelRequest::Quit(handle)));
                }
            }
            Message::MinimizeToplevel(handle) => {
                if let Some(tx) = self.wayland_sender.as_ref() {
                    let _ = tx.send(WaylandRequest::Toplevel(ToplevelRequest::Minimize(handle)));
                }
                if let Some(p) = self.popup.take() {
                    return destroy_popup(p.id);
                }
            }
            Message::ToggleMaximizeToplevel(handle, maximized) => {
                if let Some(tx) = self.wayland_sender.as_ref() {
                    let _ = tx.send(WaylandRequest::Toplevel(ToplevelRequest::SetMaximized(
                        handle, maximized,
                    )));
                }
                if let Some(p) = self.popup.take() {
                    return destroy_popup(p.id);
                }
            }
            Message::ToggleFullscreenToplevel(handle, fullscreen) => {
                self.send_toplevel(ToplevelRequest::SetFullscreen(handle, fullscreen));
                if let Some(p) = self.popup.take() {
                    return destroy_popup(p.id);
                }
            }
            Message::ToggleStickyToplevel(handle, sticky) => {
                self.send_toplevel(ToplevelRequest::SetSticky(handle, sticky));
                if let Some(p) = self.popup.take() {
                    return destroy_popup(p.id);
                }
            }
            Message::MoveToNextWorkspace(handle) => {
                self.send_toplevel(ToplevelRequest::MoveToNextWorkspace(handle));
                if let Some(p) = self.popup.take() {
                    return destroy_popup(p.id);
                }
            }
            Message::MinimizeAll(id) => {
                if let Some(item) = self.find_item(id).cloned() {
                    let is_pinned = self.item_is_pinned(id);
                    for info in self.shown_toplevels(&item, is_pinned) {
                        self.send_toplevel(ToplevelRequest::Minimize(info.foreign_toplevel));
                    }
                }
                if let Some(p) = self.popup.take() {
                    return destroy_popup(p.id);
                }
            }
            Message::CloseWindow(handle) => {
                if let Some(tx) = self.wayland_sender.as_ref() {
                    let _ = tx.send(WaylandRequest::Toplevel(ToplevelRequest::Quit(handle)));
                }
                if let Some(p) = self.popup.take() {
                    return destroy_popup(p.id);
                }
            }
            Message::OpenSettings(parent_window_id, item_id) => {
                let anchor_id = item_id
                    .map(DockItemId::Item)
                    .unwrap_or(DockItemId::Placeholder);
                let rect = self.rectangles.get(&anchor_id).copied();
                let mut cmds = vec![self.close_popups()];
                let new_id = window::Id::unique();
                self.settings_popup = Some(new_id);
                let mut popup_settings = self.core.applet.get_popup_settings(
                    parent_window_id,
                    new_id,
                    None,
                    None,
                    None,
                );
                if let Some(iced::Rectangle {
                    x,
                    y,
                    width,
                    height,
                }) = rect
                {
                    popup_settings.positioner.anchor_rect = iced::Rectangle::<i32> {
                        x: x as i32,
                        y: y as i32,
                        width: width as i32,
                        height: height as i32,
                    };
                }
                popup_settings.positioner.size_limits = Limits::NONE
                    .min_width(300.0)
                    .max_width(380.0)
                    .min_height(240.0)
                    .max_height(640.0);
                cmds.push(get_popup(popup_settings));
                return Task::batch(cmds);
            }
            Message::CloseSettings => {
                if let Some(id) = self.settings_popup.take() {
                    return destroy_popup(id);
                }
            }
            Message::ResetSettings => {
                let favorites = self.config.favorites.clone();
                self.config = AppListConfig::default();
                self.config.favorites = favorites;
                self.save_config();
                self.rebuild_lists();
            }
            Message::SetShowLabels(v) => {
                self.config.show_labels = v;
                self.save_config();
            }
            Message::SetLabelContent(v) => {
                self.config.label_content = v;
                self.save_config();
            }
            Message::SetLabelWidth(v) => {
                self.config.label_width = v;
                self.save_config();
            }
            Message::SetShowIndicators(v) => {
                self.config.show_indicators = v;
                self.save_config();
            }
            Message::SetHighlightFocused(v) => {
                self.config.highlight_focused = v;
                self.save_config();
            }
            Message::SetShowPreviews(v) => {
                self.config.show_previews = v;
                self.save_config();
            }
            Message::SetGroupWindows(v) => {
                self.config.group_windows = v;
                self.save_config();
                self.normalize_active_grouping();
            }
            Message::SetFilter(v) => {
                self.config.filter_top_levels = v;
                self.save_config();
            }
            Message::SetClickAction(v) => {
                self.config.click_action = v;
                self.config.click_focused_minimizes = v == ClickAction::Minimize;
                self.save_config();
            }
            Message::SetDoubleClickAction(v) => {
                self.config.double_click_action = v;
                self.save_config();
            }
            Message::SetMiddleClickAction(v) => {
                self.config.middle_click_action = v;
                self.config.middle_click_close = v == MiddleClickAction::CloseWindow;
                self.save_config();
            }
            Message::SetSortOrder(v) => {
                self.config.sort_order = v;
                self.save_config();
            }
            Message::SetMoveToFront(v) => {
                self.config.move_to_front_on_focus = v;
                self.save_config();
            }
            Message::SetMinimizedDisplay(v) => {
                self.config.minimized_display = v;
                self.save_config();
            }
            Message::SetIndicatorStyle(v) => {
                self.config.indicator_style = v;
                self.save_config();
            }
            Message::SetNeutralIndicatorColor(v) => {
                self.config.neutral_indicator_color = v;
                self.save_config();
            }
            Message::SetButtonShape(v) => {
                self.config.button_shape = v;
                self.save_config();
            }
            Message::SetButtonSpacing(v) => {
                self.config.button_spacing = v;
                self.save_config();
            }
            Message::SetIconScale(v) => {
                self.config.icon_scale = v;
                self.save_config();
            }
            Message::SetAutoIconOnly(v) => {
                self.config.auto_icon_only = v;
                self.save_config();
            }
            Message::SetLabelEllipsis(v) => {
                self.config.label_ellipsis = v;
                self.save_config();
            }
            Message::SetTooltipAppName(v) => {
                self.config.tooltip_app_name = v;
                self.save_config();
            }
            Message::SetLabelUppercase(v) => {
                self.config.label_uppercase = v;
                self.save_config();
            }
            Message::SetLabelMonospace(v) => {
                self.config.label_monospace = v;
                self.save_config();
            }
            Message::SetScrollCyclesWindows(v) => {
                self.config.scroll_cycles_windows = v;
                self.save_config();
            }
            Message::SetHoverPreviews(v) => {
                self.config.hover_previews = v;
                self.save_config();
            }
            Message::SetShowPinned(v) => {
                self.config.show_pinned = v;
                self.save_config();
            }
            Message::SetPinnedPosition(v) => {
                self.config.pinned_position = v;
                self.save_config();
            }
            Message::SetPinnedIconOnly(v) => {
                self.config.pinned_icon_only = v;
                self.save_config();
            }
            Message::SetReservePinnedSpace(v) => {
                self.config.reserve_pinned_space = v;
                self.save_config();
            }
            Message::SetUnpinWhenClosed(v) => {
                self.config.unpin_when_closed = v;
                self.save_config();
            }
            Message::SetPinOnlyMode(v) => {
                self.config.pin_only_mode = v;
                self.save_config();
            }
            Message::SetShowPinnedSeparator(v) => {
                self.config.show_pinned_separator = v;
                self.save_config();
            }
            Message::SetGroupClickAction(v) => {
                self.config.group_click_action = v;
                self.save_config();
            }
            Message::SetGroupPinnedOnly(v) => {
                self.config.group_pinned_only = v;
                self.save_config();
                self.normalize_active_grouping();
            }
            Message::Quit(id) => {
                if let Some(toplevel_group) = self
                    .active_list
                    .iter()
                    .chain(self.pinned_list.iter())
                    .find(|t| t.desktop_info.id() == id)
                {
                    for (info, _) in &toplevel_group.toplevels {
                        if let Some(tx) = self.wayland_sender.as_ref() {
                            let _ = tx.send(WaylandRequest::Toplevel(ToplevelRequest::Quit(
                                info.foreign_toplevel.clone(),
                            )));
                        }
                    }
                }
                if let Some(Popup { id: popup_id, .. }) = self.popup.take() {
                    return destroy_popup(popup_id);
                }
            }
            Message::StartDrag(id) => {
                if let Some((_, toplevel_group, pos)) = self
                    .active_list
                    .iter()
                    .find_map(|t| {
                        if t.id == id {
                            Some((false, t.clone(), None))
                        } else {
                            None
                        }
                    })
                    .or_else(|| {
                        self.pinned_list
                            .iter()
                            .position(|t| t.id == id)
                            .map(|pos| (true, self.pinned_list[pos].clone(), Some(pos)))
                    })
                {
                    let icon_id = window::Id::unique();
                    self.dnd_source =
                        Some((icon_id, toplevel_group.clone(), DndAction::empty(), pos));
                }
            }
            Message::DragFinished => {
                if let Some((_, mut toplevel_group, _, _pinned_pos)) = self.dnd_source.take() {
                    if self.dnd_offer.take().is_some() {
                        if let Some((_, toplevel_group, _, pinned_pos)) = self.dnd_source.as_ref() {
                            let mut pos = 0;
                            self.pinned_list.retain_mut(|pinned| {
                                let matched_id =
                                    pinned.desktop_info.id() == toplevel_group.desktop_info.id();
                                let pinned_match =
                                    pinned_pos.is_some_and(|pinned_pos| pinned_pos == pos);
                                let ret = !matched_id || pinned_match;

                                pos += 1;
                                ret
                            });
                        }
                    }

                    if !self
                        .pinned_list
                        .iter()
                        .chain(self.active_list.iter())
                        .any(|t| t.desktop_info.id() == toplevel_group.desktop_info.id())
                        && !toplevel_group.toplevels.is_empty()
                    {
                        self.item_ctr += 1;
                        toplevel_group.id = self.item_ctr;
                        self.active_list.push(toplevel_group);
                    }
                }
            }
            Message::DndEnter(x, y) => {
                let item_size = self.core.applet.suggested_size(false).0
                    + 2 * self.core.applet.suggested_padding(false).0;
                let pos_in_list = match self.core.applet.anchor {
                    PanelAnchor::Top | PanelAnchor::Bottom => x as f32,
                    PanelAnchor::Left | PanelAnchor::Right => y as f32,
                };
                let num_pinned = self.pinned_list.len();
                let index = index_in_list(num_pinned, item_size as f32, 4.0, None, pos_in_list);
                self.dnd_offer = Some(DndOffer {
                    preview_index: index,
                    ..DndOffer::default()
                });
                if let Some(dnd_source) = self.dnd_source.as_ref() {
                    self.dnd_offer.as_mut().unwrap().dock_item = Some(dnd_source.1.clone());
                } else {
                    // TODO dnd
                    return peek_dnd::<DndPathBuf>()
                        .map(Message::DndData)
                        .map(cosmic::Action::App);
                }
            }
            Message::DndMotion(x, y) => {
                let item_size = self.core.applet.suggested_size(false).0
                    + 2 * self.core.applet.suggested_padding(false).0;
                let pos_in_list = match self.core.applet.anchor {
                    PanelAnchor::Top | PanelAnchor::Bottom => x as f32,
                    PanelAnchor::Left | PanelAnchor::Right => y as f32,
                };
                let num_pinned = self.pinned_list.len();
                let index = index_in_list(
                    num_pinned,
                    item_size as f32,
                    4.0,
                    self.dnd_offer.as_ref().map(|o| o.preview_index),
                    pos_in_list,
                );
                if let Some(o) = self.dnd_offer.as_mut() {
                    o.preview_index = index;
                }
            }
            Message::DndLeave => {
                if let Some((_, toplevel_group, _, pinned_pos)) = self.dnd_source.as_ref() {
                    let mut pos = 0;
                    self.pinned_list.retain_mut(|pinned| {
                        let matched_id =
                            pinned.desktop_info.id() == toplevel_group.desktop_info.id();
                        let pinned_match = pinned_pos.is_some_and(|pinned_pos| pinned_pos == pos);
                        let ret = !matched_id || pinned_match;

                        pos += 1;
                        ret
                    });
                }
                self.dnd_offer = None;
            }
            Message::DndData(file_path) => {
                let Some(file_path) = file_path else {
                    tracing::error!("Couldn't peek at hovered path.");
                    return Task::none();
                };
                if let Some(DndOffer { dock_item, .. }) = self.dnd_offer.as_mut() {
                    if let Ok(de) = fde::DesktopEntry::from_path(file_path.0, Some(&self.locales)) {
                        self.item_ctr += 1;
                        *dock_item = Some(DockItem {
                            id: self.item_ctr,
                            toplevels: Vec::new(),
                            original_app_id: de.id().to_string(),
                            desktop_info: de,
                        });
                    }
                }
            }
            Message::DndDropFinished => {
                // we actually should have the data already, if not, we probably shouldn't do
                // anything anyway
                if let Some((mut dock_item, index)) = self
                    .dnd_offer
                    .take()
                    .and_then(|o| o.dock_item.map(|i| (i, o.preview_index)))
                {
                    self.item_ctr += 1;

                    if let Some((pos, is_pinned)) = self
                        .active_list
                        .iter()
                        .position(|de| de.original_app_id == dock_item.original_app_id)
                        .map(|pos| (pos, false))
                        .or_else(|| {
                            self.pinned_list
                                .iter()
                                .position(|de| de.original_app_id == dock_item.original_app_id)
                                .map(|pos| (pos, true))
                        })
                    {
                        let t = if is_pinned {
                            let t = self.pinned_list.remove(pos);
                            self.config.remove_pinned(
                                &t.original_app_id,
                                &Config::new(APP_ID, AppListConfig::VERSION).unwrap(),
                            );
                            t
                        } else {
                            self.active_list.remove(pos)
                        };
                        dock_item.toplevels = t.toplevels;
                    }
                    dock_item.id = self.item_ctr;

                    if dock_item.desktop_info.exec().is_some() {
                        self.pinned_list
                            .insert(index.min(self.pinned_list.len()), dock_item);
                        self.config.update_pinned(
                            self.pinned_list
                                .iter()
                                .map(|dock_item| dock_item.original_app_id.clone())
                                .collect(),
                            &Config::new(APP_ID, AppListConfig::VERSION).unwrap(),
                        );
                    }
                }
            }
            Message::Wayland(event) => {
                match event {
                    WaylandUpdate::Init(tx) => {
                        self.wayland_sender.replace(tx);
                    }
                    WaylandUpdate::Image(handle, img) => {
                        'img_update: for x in self
                            .active_list
                            .iter_mut()
                            .chain(self.pinned_list.iter_mut())
                        {
                            if let Some((_, handle_img)) = x
                                .toplevels
                                .iter_mut()
                                .find(|(info, _)| info.foreign_toplevel == handle)
                            {
                                *handle_img = Some(img.clone());
                                break 'img_update;
                            }
                        }
                        // The open popup holds a snapshot of its DockItem; keep
                        // its preview image in sync so it renders when captured.
                        if let Some(popup) = self.popup.as_mut() {
                            if let Some((_, handle_img)) = popup
                                .dock_item
                                .toplevels
                                .iter_mut()
                                .find(|(info, _)| info.foreign_toplevel == handle)
                            {
                                *handle_img = Some(img.clone());
                            }
                        }
                        if let Some(popup) = self.hover_popup.as_mut() {
                            if let Some((_, handle_img)) = popup
                                .dock_item
                                .toplevels
                                .iter_mut()
                                .find(|(info, _)| info.foreign_toplevel == handle)
                            {
                                *handle_img = Some(img);
                            }
                        }
                    }
                    WaylandUpdate::Finished => {
                        for t in &mut self.pinned_list {
                            t.toplevels.clear();
                        }
                        self.active_list.clear();
                        let subscription_ctr = self.subscription_ctr;
                        let rand_d = fastrand::u64(0..100);
                        return iced::Task::perform(
                            async move {
                                if let Some(millis) = 2u64
                                    .checked_pow(subscription_ctr)
                                    .and_then(|d| d.checked_add(rand_d))
                                {
                                    sleep(Duration::from_millis(millis)).await;
                                } else {
                                    pending::<()>().await;
                                }
                            },
                            |()| Message::IncrementSubscriptionCtr,
                        )
                        .map(cosmic::action::app);
                    }
                    WaylandUpdate::Toplevel(event) => match event {
                        ToplevelUpdate::Add(mut info) => {
                            let unicase_appid = fde::unicase::Ascii::new(&*info.app_id);
                            let new_desktop_info =
                                self.find_desktop_entry_for_toplevel(&info, unicase_appid);

                            // Taskbar: one button per window. Never merge windows of
                            // the same app into a shared dock item — every toplevel
                            // gets its own DockItem (and its own unique id).
                            if info.app_id.is_empty() {
                                info.app_id = format!("Unknown Application {}", self.item_ctr);
                            }
                            if info.state.contains(&State::Activated) {
                                self.focus_counter += 1;
                                self.focus_order.insert(
                                    info.foreign_toplevel.clone(),
                                    self.focus_counter,
                                );
                            }
                            self.place_toplevel(info, new_desktop_info);
                        }
                        ToplevelUpdate::Remove(handle) => {
                            let closed_pinned_id = self
                                .pinned_list
                                .iter()
                                .find(|item| {
                                    item.toplevels
                                        .iter()
                                        .any(|(info, _)| info.foreign_toplevel == handle)
                                })
                                .map(|item| item.id);
                            for t in self
                                .active_list
                                .iter_mut()
                                .chain(self.pinned_list.iter_mut())
                            {
                                t.toplevels
                                    .retain(|(info, _)| info.foreign_toplevel != handle);
                            }
                            self.active_list.retain(|t| !t.toplevels.is_empty());

                            if self.config.unpin_when_closed {
                                if let Some(pid) = closed_pinned_id {
                                    let now_empty = self
                                        .pinned_list
                                        .iter()
                                        .any(|item| item.id == pid && item.toplevels.is_empty());
                                    if now_empty {
                                        self.pinned_list.retain(|item| item.id != pid);
                                        self.config.favorites = self
                                            .pinned_list
                                            .iter()
                                            .map(|item| item.original_app_id.clone())
                                            .collect();
                                        self.save_config();
                                    }
                                }
                            }

                            if let Some(popup) = &mut self.popup
                                && popup.popup_type == PopupType::ToplevelList
                            {
                                popup
                                    .dock_item
                                    .toplevels
                                    .retain(|(info, _)| info.foreign_toplevel != handle);

                                if popup.dock_item.toplevels.is_empty() {
                                    let id = popup.id;
                                    self.popup = None;
                                    return destroy_popup(id);
                                }
                            }
                        }
                        ToplevelUpdate::Update(info) => {
                            // TODO probably want to make sure it is removed
                            if info.app_id.is_empty() {
                                return Task::none();
                            }
                            let mut updated_appid = false;

                            let mut became_activated = false;
                            'toplevel_loop: for toplevel_list in self
                                .active_list
                                .iter_mut()
                                .chain(self.pinned_list.iter_mut())
                            {
                                for (t_info, _) in &mut toplevel_list.toplevels {
                                    if info.foreign_toplevel == t_info.foreign_toplevel {
                                        if info.app_id != t_info.app_id {
                                            updated_appid = true;
                                        }
                                        let was_activated =
                                            t_info.state.contains(&State::Activated);
                                        if !was_activated
                                            && info.state.contains(&State::Activated)
                                        {
                                            became_activated = true;
                                        }

                                        *t_info = info.clone();
                                        break 'toplevel_loop;
                                    }
                                }
                            }
                            if became_activated {
                                self.focus_counter += 1;
                                self.focus_order.insert(
                                    info.foreign_toplevel.clone(),
                                    self.focus_counter,
                                );
                            }
                            if let Some(popup) = self.popup.as_mut() {
                                for (t_info, _) in &mut popup.dock_item.toplevels {
                                    if info.foreign_toplevel == t_info.foreign_toplevel {
                                        *t_info = info.clone();
                                    }
                                }
                            }
                            if let Some(popup) = self.hover_popup.as_mut() {
                                for (t_info, _) in &mut popup.dock_item.toplevels {
                                    if info.foreign_toplevel == t_info.foreign_toplevel {
                                        *t_info = info.clone();
                                    }
                                }
                            }

                            if updated_appid {
                                // Taskbar: remove ONLY this specific window (by its
                                // foreign_toplevel handle) — not every window sharing
                                // the app_id — then give it a fresh one-window button
                                // with the newly-resolved desktop entry (icon).
                                for t in self
                                    .active_list
                                    .iter_mut()
                                    .chain(self.pinned_list.iter_mut())
                                {
                                    t.toplevels.retain(|(t_info, _)| {
                                        t_info.foreign_toplevel != info.foreign_toplevel
                                    });
                                }
                                self.active_list.retain(|t| !t.toplevels.is_empty());

                                let new_desktop_entry = self.find_desktop_entry_for_toplevel(
                                    &info,
                                    Ascii::new(&info.app_id),
                                );
                                self.place_toplevel(info, new_desktop_entry);
                            }
                        }
                    },
                    WaylandUpdate::Workspace(workspaces) => self.active_workspaces = workspaces,
                    WaylandUpdate::Output(event) => match event {
                        OutputUpdate::Add(output, info) => {
                            self.output_list.insert(output, info);
                        }
                        OutputUpdate::Update(output, info) => {
                            self.output_list.insert(output, info);
                        }
                        OutputUpdate::Remove(output) => {
                            self.output_list.remove(&output);
                        }
                    },
                    WaylandUpdate::ActivationToken {
                        token,
                        app_id,
                        exec,
                        gpu_idx,
                        terminal,
                    } => {
                        let mut envs = Vec::new();
                        if let Some(token) = token {
                            envs.push(("XDG_ACTIVATION_TOKEN".to_string(), token.clone()));
                            envs.push(("DESKTOP_STARTUP_ID".to_string(), token));
                        }
                        if let (Some(gpus), Some(idx)) = (self.gpus.as_ref(), gpu_idx) {
                            envs.extend(
                                gpus[idx]
                                    .environment
                                    .iter()
                                    .map(|(k, v)| (k.clone(), v.clone())),
                            );
                        }
                        tokio::spawn(async move {
                            cosmic::desktop::spawn_desktop_exec(
                                exec,
                                envs,
                                app_id.as_deref(),
                                terminal,
                            )
                            .await;
                        });
                    }
                }
            }
            Message::NewSeat(s) => {
                self.seat.replace(s);
            }
            Message::RemovedSeat => {
                self.seat.take();
            }
            Message::Exec(exec, gpu_idx, terminal) => {
                if let Some(tx) = self.wayland_sender.as_ref() {
                    let _ = tx.send(WaylandRequest::TokenRequest {
                        app_id: Self::APP_ID.to_string(),
                        exec,
                        gpu_idx,
                        terminal,
                    });
                }
            }
            Message::Rectangle(u) => match u {
                RectangleUpdate::Rectangle(r) => {
                    self.rectangles.insert(r.0, r.1);
                }
                RectangleUpdate::Init(tracker) => {
                    self.rectangle_tracker.replace(tracker);
                }
            },
            Message::ClosePopup => {
                let mut cmds = Vec::new();
                if let Some(p) = self.popup.take() {
                    cmds.push(destroy_popup(p.id));
                }
                if let Some(p) = self.hover_popup.take() {
                    cmds.push(destroy_popup(p.id));
                }
                return Task::batch(cmds);
            }
            Message::StartListeningForDnd => {
                self.is_listening_for_dnd = true;
            }
            Message::StopListeningForDnd => {
                self.is_listening_for_dnd = false;
            }
            Message::IncrementSubscriptionCtr => {
                self.subscription_ctr += 1;
            }
            Message::ConfigUpdated(config) => {
                self.config = config;
                self.rebuild_lists();
            }
            Message::CloseRequested(id) => {
                if Some(id) == self.popup.as_ref().map(|p| p.id) {
                    self.popup = None;
                }
                if self.overflow_active_popup.is_some_and(|p| p == id) {
                    self.overflow_active_popup = None;
                }
                if self.overflow_favorites_popup.is_some_and(|p| p == id) {
                    self.overflow_favorites_popup = None;
                }
                if self.settings_popup.is_some_and(|p| p == id) {
                    self.settings_popup = None;
                }
                if self.hover_popup.as_ref().is_some_and(|p| p.id == id) {
                    self.hover_popup = None;
                }
            }
            Message::GpuRequest(gpus) => {
                self.gpus = gpus;
            }
            Message::OpenActive => {
                let create_new = self.overflow_active_popup.is_none();
                let mut cmds = vec![self.close_popups()];

                // create a popup with the active list
                if create_new {
                    let new_id = window::Id::unique();
                    self.overflow_active_popup = Some(new_id);
                    let rectangle = self.rectangles.get(&DockItemId::ActiveOverflow);
                    let mut popup_settings = self.core.applet.get_popup_settings(
                        self.core.main_window_id().unwrap(),
                        new_id,
                        None,
                        None,
                        None,
                    );
                    if let Some(iced::Rectangle {
                        x,
                        y,
                        width,
                        height,
                    }) = rectangle
                    {
                        popup_settings.positioner.anchor_rect = iced::Rectangle::<i32> {
                            x: *x as i32,
                            y: *y as i32,
                            width: *width as i32,
                            height: *height as i32,
                        };
                    }
                    let applet_suggested_size = (self.core.applet.suggested_size(false).0
                        + 2 * self.core.applet.suggested_padding(false).0)
                        as f32;
                    let (_favorite_popup_cutoff, active_popup_cutoff) =
                        self.panel_overflow_lengths();
                    // Windows past the cutoff are the ones in the popup. Size it
                    // for labelled buttons, not bare icons, or the titles clip.
                    let popup_applet_count = self
                        .visible_active_count()
                        .saturating_sub(active_popup_cutoff.unwrap_or_default())
                        as f32;
                    let popup_button_size = if self.show_labels_for_layout() {
                        taskbar_button_chrome(&self.core.applet, &self.config) + self.label_max_width()
                    } else {
                        taskbar_plain_button_extent(&self.core.applet, &self.config)
                    };
                    let popup_applet_size = popup_button_size * popup_applet_count
                        + 4.0 * (popup_applet_count - 1.).max(0.);
                    let (max_width, max_height) = match self.core.applet.anchor {
                        PanelAnchor::Top | PanelAnchor::Bottom => {
                            (popup_applet_size, applet_suggested_size)
                        }
                        PanelAnchor::Left | PanelAnchor::Right => {
                            (applet_suggested_size, popup_applet_size)
                        }
                    };
                    popup_settings.positioner.size_limits = Limits::NONE
                        .max_width(max_width)
                        .min_width(1.)
                        .max_height(max_height)
                        .min_height(1.);
                    cmds.push(get_popup(popup_settings));
                }
                return Task::batch(cmds);
            }
            Message::OpenFavorites => {
                let create_new = self.overflow_favorites_popup.is_none();
                let mut cmds = vec![self.close_popups()];

                // create a popup with the favorites list
                if create_new {
                    let new_id = window::Id::unique();
                    self.overflow_favorites_popup = Some(new_id);
                    let rectangle = self.rectangles.get(&DockItemId::FavoritesOverflow);
                    let mut popup_settings = self.core.applet.get_popup_settings(
                        self.core.main_window_id().unwrap(),
                        new_id,
                        None,
                        None,
                        None,
                    );
                    if let Some(iced::Rectangle {
                        x,
                        y,
                        width,
                        height,
                    }) = rectangle
                    {
                        popup_settings.positioner.anchor_rect = iced::Rectangle::<i32> {
                            x: *x as i32,
                            y: *y as i32,
                            width: *width as i32,
                            height: *height as i32,
                        };
                    }
                    let applet_suggested_size = self.core.applet.suggested_size(false).0
                        + 2 * self.core.applet.suggested_padding(false).0;
                    let (favorite_popup_cutoff, _active_popup_cutoff) =
                        self.panel_overflow_lengths();
                    let popup_applet_count =
                        self.pinned_list.len().saturating_sub(
                            favorite_popup_cutoff.unwrap_or_default().saturating_sub(1),
                        ) as f32;
                    let popup_applet_size = applet_suggested_size as f32 * popup_applet_count
                        + 4.0 * (popup_applet_count - 1.);
                    let (max_width, max_height) = match self.core.applet.anchor {
                        PanelAnchor::Top | PanelAnchor::Bottom => {
                            (popup_applet_size, applet_suggested_size as f32)
                        }
                        PanelAnchor::Left | PanelAnchor::Right => {
                            (applet_suggested_size as f32, popup_applet_size)
                        }
                    };
                    popup_settings.positioner.size_limits = Limits::NONE
                        .max_width(max_width)
                        .min_width(1.)
                        .max_height(max_height)
                        .min_height(1.);
                    cmds.push(get_popup(popup_settings));
                }
                return Task::batch(cmds);
            }
            Message::Pressed(id) => {
                if (self.popup.is_some()
                    || self.settings_popup.is_some()
                    || self.overflow_active_popup.is_some()
                    || self.overflow_favorites_popup.is_some()
                    || self.hover_popup.is_some())
                    && self.core.main_window_id() == Some(id)
                {
                    return self.close_popups();
                }
            }
            Message::Surface(a) => {
                return cosmic::task::message(cosmic::Action::Cosmic(
                    cosmic::app::Action::Surface(a),
                ));
            }
        }

        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let focused_item = self.currently_active_toplevel();
        let theme = self.core.system_theme();
        let dot_radius = theme.cosmic().radius_xs();
        let app_icon = AppletIconData::new(&self.core.applet, &self.config);
        let is_horizontal = match self.core.applet.anchor {
            PanelAnchor::Top | PanelAnchor::Bottom => true,
            PanelAnchor::Left | PanelAnchor::Right => false,
        };
        let divider_padding = match self.core.applet.size {
            Size::Hardcoded(_) => 4,
            Size::PanelSize(ref s) => {
                let size = s.get_applet_icon_size_with_padding(false);

                let small_size_threshold = PanelSize::S.get_applet_icon_size_with_padding(false);

                if size <= small_size_threshold { 4 } else { 8 }
            }
        };
        let (_favorite_popup_cutoff, active_popup_cutoff) = self.panel_overflow_lengths();

        let filtered_active_indices: Vec<usize> = self.visible_active_indices();
        let active_visible = active_popup_cutoff
            .map_or(filtered_active_indices.len(), |n| {
                n.min(filtered_active_indices.len())
            });
        let labels_visible = self.effective_labels_for_active(
            active_visible,
            active_popup_cutoff.is_some(),
        );
        let active_label_width =
            self.taskbar_fitted_label_width(active_visible, active_popup_cutoff.is_some());
        let favorites_label_width = if self.config.reserve_pinned_space {
            self.label_max_width()
        } else {
            active_label_width
        };

        let pinned_visible: Vec<&DockItem> = self
            .pinned_list
            .iter()
            .filter(|item| self.pinned_item_is_visible(item))
            .collect();
        let mut favorites: Vec<Element<'_, Message>> = pinned_visible
            .iter()
            .map(|dock_item| {
                let filtered_is_focused = dock_item
                    .toplevels
                    .iter()
                    .filter(|(info, _)| self.is_toplevel_shown(info))
                    .any(|y| focused_item.contains(&y.0.foreign_toplevel));

                self.core
                    .applet
                    .applet_tooltip::<Message>(
                        dock_item.as_icon(
                            &self.core.applet,
                            &self.config,
                            true,
                            labels_visible,
                            self.rectangle_tracker.as_ref(),
                            self.popup.is_none(),
                            self.config.enable_drag_source,
                            self.gpus.as_deref(),
                            filtered_is_focused,
                            dot_radius,
                            self.core.main_window_id().unwrap(),
                            Some(&|info| self.is_toplevel_shown(info)),
                            favorites_label_width,
                        ),
                        dock_item
                            .desktop_info
                            .full_name(&self.locales)
                            .unwrap_or_default()
                            .into_owned(),
                        self.popup.is_some(),
                        Message::Surface,
                        None,
                    )
                    .into()
            })
            .collect();

        if let Some((item, index)) = self
            .dnd_offer
            .as_ref()
            .and_then(|o| o.dock_item.as_ref().map(|item| (item, o.preview_index)))
        {
            let filtered_is_focused = item
                .toplevels
                .iter()
                .filter(|(info, _)| self.is_toplevel_shown(info))
                .any(|y| focused_item.contains(&y.0.foreign_toplevel));

            favorites.insert(
                index.min(favorites.len()),
                item.as_icon(
                    &self.core.applet,
                    &self.config,
                    true,
                    labels_visible,
                    None,
                    false,
                    self.config.enable_drag_source,
                    self.gpus.as_deref(),
                    filtered_is_focused,
                    dot_radius,
                    self.core.main_window_id().unwrap(),
                    Some(&|info| self.is_toplevel_shown(info)),
                    favorites_label_width,
                ),
            );
        } else if self.is_listening_for_dnd && self.pinned_list.is_empty() {
            // show star indicating pinned_list is drag target
            favorites.push(
                container(
                    icon::from_name("starred-symbolic.symbolic")
                        .size(self.icon_size()),
                )
                .padding(self.core.applet.suggested_padding(false).1) // TODO
                .into(),
            );
        }

        let filtered_active_list: Vec<&DockItem> = filtered_active_indices
            .iter()
            .take(active_visible)
            .map(|&idx| &self.active_list[idx])
            .collect();
        let active_total = filtered_active_indices.len();

        let mut active: Vec<Element<'_, Message>> = filtered_active_list
            .iter()
            .map(|dock_item| {
                let filtered_is_focused = dock_item
                    .toplevels
                    .iter()
                    .filter(|(info, _)| self.is_active_toplevel_shown(info))
                    .any(|y| focused_item.contains(&y.0.foreign_toplevel));

                self.core
                    .applet
                    .applet_tooltip(
                        dock_item.as_icon(
                            &self.core.applet,
                            &self.config,
                            false,
                            labels_visible,
                            self.rectangle_tracker.as_ref(),
                            self.popup.is_none(),
                            self.config.enable_drag_source,
                            self.gpus.as_deref(),
                            filtered_is_focused,
                            dot_radius,
                            self.core.main_window_id().unwrap(),
                            Some(&|info| self.is_active_toplevel_shown(info)),
                            active_label_width,
                        ),
                        dock_item.window_label(&self.locales, self.config.tooltip_app_name),
                        self.popup.is_some(),
                        Message::Surface,
                        None,
                    )
                    .into()
            })
            .collect();

        if active_popup_cutoff.is_some_and(|n| n < active_total) {
            // button to show more active
            let icon = match self.core.applet.anchor {
                PanelAnchor::Bottom => "go-up-symbolic",
                PanelAnchor::Left => "go-next-symbolic",
                PanelAnchor::Right => "go-previous-symbolic",
                PanelAnchor::Top => "go-down-symbolic",
            };
            let btn = self
                .core
                .applet
                .icon_button(icon)
                .on_press(Message::OpenActive);
            let btn: Element<_> = if let Some(rectangle_tracker) = self.rectangle_tracker.as_ref() {
                rectangle_tracker
                    .container(DockItemId::ActiveOverflow, btn)
                    .into()
            } else {
                btn.into()
            };
            active.push(btn);
        }

        let favorites_empty = favorites.is_empty();
        let active_empty = active.is_empty();

        let (w, h, favorites, active, divider) = if is_horizontal {
            (
                Length::Shrink,
                Length::Shrink,
                DndDestination::for_data::<DndPathBuf>(
                    row(favorites).spacing(app_icon.icon_spacing),
                    |_, _| Message::DndDropFinished,
                )
                .drag_id(DND_FAVORITES),
                row(active).spacing(app_icon.icon_spacing).into(),
                container(vertical_rule(1))
                    .height(Length::Fill)
                    .padding([divider_padding, 0])
                    .into(),
            )
        } else {
            (
                Length::Shrink,
                Length::Shrink,
                DndDestination::for_data(
                    column(favorites).spacing(app_icon.icon_spacing),
                    |_data: Option<DndPathBuf>, _| Message::DndDropFinished,
                )
                .drag_id(DND_FAVORITES),
                column(active).spacing(app_icon.icon_spacing).into(),
                container(divider::horizontal::default())
                    .width(Length::Fill)
                    .padding([0, divider_padding])
                    .into(),
            )
        };

        let favorites = favorites
            .on_enter(|x, y, _| Message::DndEnter(x, y))
            .on_motion(Message::DndMotion)
            .on_leave(|| Message::DndLeave);

        let show_divider = self.config.show_pinned_separator;
        let content_list: Vec<Element<_>> = if !favorites_empty && !active_empty {
            match self.config.pinned_position {
                PinnedPosition::Start => {
                    if show_divider {
                        vec![favorites.into(), divider, active]
                    } else {
                        vec![favorites.into(), active]
                    }
                }
                PinnedPosition::End => {
                    if show_divider {
                        vec![active, divider, favorites.into()]
                    } else {
                        vec![active, favorites.into()]
                    }
                }
            }
        } else if !favorites_empty {
            vec![favorites.into()]
        } else if !active_empty {
            vec![active]
        } else {
            // No windows and no pinned apps: show the applet icon and let a
            // right-click open Taskbar settings.
            let placeholder: Element<_> = icon::from_name("com.system76.CosmicAppList")
                .size(self.icon_size())
                .into();
            let placeholder = mouse_area(container(placeholder))
                .on_right_release(Message::OpenSettings(
                    self.core.main_window_id().unwrap(),
                    None,
                ));
            let placeholder: Element<_> =
                if let Some(rectangle_tracker) = self.rectangle_tracker.as_ref() {
                    rectangle_tracker
                        .container(DockItemId::Placeholder, placeholder)
                        .into()
                } else {
                    placeholder.into()
                };
            vec![placeholder]
        };

        let mut content = match &self.core.applet.anchor {
            PanelAnchor::Left | PanelAnchor::Right => container(
                Column::with_children(content_list)
                    .spacing(4.0)
                    .align_x(Alignment::Center)
                    .height(h)
                    .width(w),
            ),
            PanelAnchor::Top | PanelAnchor::Bottom => container(
                Row::with_children(content_list)
                    .spacing(4.0)
                    .align_y(Alignment::Center)
                    .height(h)
                    .width(w),
            ),
        };
        if favorites_empty && active_empty && !self.is_listening_for_dnd {
            let suggested_size = self.core.applet.suggested_size(false);
            content = content.width(suggested_size.0).height(suggested_size.1);
        }

        let mut limits = Limits::NONE.min_width(1.).min_height(1.);

        if let Some(b) = self.core.applet.suggested_bounds {
            if b.width as i32 > 0 {
                limits = limits.max_width(b.width);
            }
            if b.height as i32 > 0 {
                limits = limits.max_height(b.height);
            }
        }

        self.core
            .applet
            .autosize_window(content)
            .limits(limits)
            .into()
    }

    fn view_window(&self, id: window::Id) -> Element<'_, Message> {
        let theme = self.core.system_theme();

        if let Some((_, item, _, _)) = self.dnd_source.as_ref().filter(|s| s.0 == id) {
            cosmic::widget::icon(
                fde::IconSource::from_unknown(item.desktop_info.icon().unwrap_or_default())
                    .as_cosmic_icon(),
            )
            .size(self.core.applet.suggested_size(false).0)
            .into()
        } else if let Some(popup) = self.hover_popup.as_ref().filter(|p| p.id == id) {
            let mut content = column![].align_x(Alignment::Center).spacing(6).padding(8);
            let is_pinned = self.item_is_pinned(popup.dock_item.id);
            let shown = self.shown_toplevels(&popup.dock_item, is_pinned);
            let title = popup
                .dock_item
                .window_label(&self.locales, self.config.tooltip_app_name);
            if shown.len() > 1 {
                content = content.push(text::caption(title.clone()));
            }
            let mut any_image = false;
            for info in shown.iter().take(4) {
                if let Some((_, Some(img))) = popup
                    .dock_item
                    .toplevels
                    .iter()
                    .find(|(t, _)| t.foreign_toplevel == info.foreign_toplevel)
                {
                    any_image = true;
                    let preview = Image::new(Handle::from_rgba(
                        img.width,
                        img.height,
                        img.img.clone(),
                    ))
                    .width(Length::Fixed(280.0))
                    .height(Length::Fixed(158.0))
                    .content_fit(ContentFit::Contain);
                    let mut col = column![preview].spacing(2).align_x(Alignment::Center);
                    if !info.title.is_empty() {
                        col = col.push(text::caption(info.title.clone()));
                    }
                    content = content.push(col);
                }
            }
            if !any_image {
                content = content.push(text::body(title));
            }
            self.core
                .applet
                .popup_container(content)
                .limits(
                    Limits::NONE
                        .min_width(1.)
                        .min_height(1.)
                        .max_width(320.)
                        .max_height(720.),
                )
                .into()
        } else if let Some(Popup {
            dock_item: DockItem { id, .. },
            popup_type,
            parent,
            ..
        }) = self.popup.as_ref().filter(|p| id == p.id)
        {
            let (dock_item, is_pinned) = match self.pinned_list.iter().find(|i| i.id == *id) {
                Some(e) => (e, true),
                None => match self.active_list.iter().find(|i| i.id == *id) {
                    Some(e) => (e, false),
                    None => return text::body("").into(),
                },
            };

            // Filter toplevels to the same set the taskbar button represents.
            let filtered_toplevels: Vec<_> = dock_item
                .toplevels
                .iter()
                .filter(|(toplevel_info, _)| {
                    if is_pinned {
                        self.is_toplevel_shown(toplevel_info)
                    } else {
                        self.is_active_toplevel_shown(toplevel_info)
                    }
                })
                .collect();

            let toplevels = &filtered_toplevels;
            let desktop_info = &dock_item.desktop_info;

            match popup_type {
                PopupType::RightClickMenu => {
                    fn menu_button<'a, Message: Clone + 'a>(
                        content: impl Into<Element<'a, Message>>,
                    ) -> cosmic::widget::Button<'a, Message> {
                        button::custom(content)
                            .height(20 + 2 * theme::spacing().space_xxs)
                            .class(Button::MenuItem)
                            .padding(menu_control_padding())
                            .width(Length::Fill)
                    }

                    let mut content = column![].align_x(Alignment::Center);

                    // Window preview at the top of the context menu.
                    if self.config.show_previews {
                        if let Some((_, Some(img))) = toplevels
                            .iter()
                            .find(|(info, img)| {
                                img.is_some() && info.state.contains(&State::Activated)
                            })
                            .or_else(|| toplevels.iter().find(|(_, img)| img.is_some()))
                        {
                            let preview = Image::new(Handle::from_rgba(
                                img.width,
                                img.height,
                                img.img.clone(),
                            ))
                            .width(Length::Fixed(260.0))
                            .height(Length::Fixed(146.0))
                            .content_fit(ContentFit::Contain);
                            content = content.push(
                                container(preview)
                                    .center(Length::Fill)
                                    .padding(4)
                                    .class(theme::Container::custom(|theme| container::Style {
                                        background: Some(Background::Color(
                                            theme.cosmic().background.component.base.into(),
                                        )),
                                        border: Border {
                                            radius: theme.cosmic().radius_s().into(),
                                            ..Default::default()
                                        },
                                        ..Default::default()
                                    })),
                            );
                            content = content.push(divider::horizontal::light());
                        }
                    }

                    if let Some(exec) = desktop_info.exec() {
                        if !toplevels.is_empty() {
                            content =
                                content.push(menu_button(text::body(fl!("new-window"))).on_press(
                                    Message::Exec(exec.to_string(), None, desktop_info.terminal()),
                                ));
                        } else if let Some(gpus) = self.gpus.as_ref() {
                            let default_idx = preferred_gpu_idx(desktop_info, gpus.iter());
                            for (i, gpu) in gpus.iter().enumerate() {
                                content = content.push(
                                    menu_button(text::body(format!(
                                        "{} {}",
                                        fl!("run-on", gpu = gpu.name.clone()),
                                        if i == default_idx {
                                            fl!("run-on-default")
                                        } else {
                                            String::new()
                                        }
                                    )))
                                    .on_press(Message::Exec(
                                        exec.to_string(),
                                        Some(i),
                                        desktop_info.terminal(),
                                    )),
                                );
                            }
                        } else {
                            content = content.push(menu_button(text::body(fl!("run"))).on_press(
                                Message::Exec(exec.to_string(), None, desktop_info.terminal()),
                            ));
                        }
                        for action in desktop_info.actions().into_iter().flatten() {
                            if action == "new-window" {
                                continue;
                            }

                            let Some(exec) = desktop_info.action_entry(action, "Exec") else {
                                continue;
                            };
                            let Some(name) =
                                desktop_info.action_entry_localized(action, "Name", &self.locales)
                            else {
                                continue;
                            };
                            content = content.push(menu_button(text::body(name)).on_press(
                                Message::Exec(exec.into(), None, desktop_info.terminal()),
                            ));
                        }
                        content = content.push(divider::horizontal::light());
                    }

                    if !toplevels.is_empty() {
                        let mut list_col = column![];
                        for (info, _) in toplevels {
                            list_col = list_col.push(
                                menu_button(
                                    text::body(if info.title.is_empty() {
                                        desktop_info
                                            .full_name(&self.locales)
                                            .map(|n| n.into_owned())
                                            .unwrap_or_else(|| desktop_info.id().to_string())
                                    } else {
                                        info.title.clone()
                                    })
                                    .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1))),
                                )
                                .on_press(Message::Activate(info.foreign_toplevel.clone())),
                            );
                        }
                        content = content.push(list_col);
                        content = content.push(divider::horizontal::light());

                        // Quick window actions for the focused (or only) window.
                        if let Some(target) = toplevels
                            .iter()
                            .find(|(info, _)| info.state.contains(&State::Activated))
                            .or_else(|| toplevels.first())
                            .map(|(info, _)| info)
                        {
                            let handle = target.foreign_toplevel.clone();
                            content = content.push(
                                menu_button(text::body(fl!("minimize")))
                                    .on_press(Message::MinimizeToplevel(handle.clone())),
                            );
                            let maximized = target.state.contains(&State::Maximized);
                            content = content.push(
                                menu_button(text::body(if maximized {
                                    fl!("restore")
                                } else {
                                    fl!("maximize")
                                }))
                                .on_press(Message::ToggleMaximizeToplevel(handle.clone(), !maximized)),
                            );
                            content = content
                                .push(menu_button(text::body(fl!("close-window"))).on_press(
                                    Message::CloseWindow(handle.clone()),
                                ));
                            let fullscreen = target.state.contains(&State::Fullscreen);
                            content = content.push(
                                menu_button(text::body(if fullscreen {
                                    fl!("exit-fullscreen")
                                } else {
                                    fl!("fullscreen")
                                }))
                                .on_press(Message::ToggleFullscreenToplevel(handle.clone(), !fullscreen)),
                            );
                            let sticky = target.state.contains(&State::Sticky);
                            content = content.push(
                                menu_button(text::body(if sticky {
                                    fl!("unsticky")
                                } else {
                                    fl!("sticky")
                                }))
                                .on_press(Message::ToggleStickyToplevel(handle.clone(), !sticky)),
                            );
                            content = content.push(
                                menu_button(text::body(fl!("move-next-workspace")))
                                    .on_press(Message::MoveToNextWorkspace(handle)),
                            );
                            content = content.push(
                                menu_button(text::body(fl!("minimize-all")))
                                    .on_press(Message::MinimizeAll(*id)),
                            );
                            content = content.push(
                                menu_button(text::body(fl!("close-all")))
                                    .on_press(Message::Quit(desktop_info.id().to_string())),
                            );
                            content = content.push(divider::horizontal::light());
                        }
                    }

                    let svg_accent = Rc::new(|theme: &cosmic::Theme| {
                        let color = theme.cosmic().accent_color().into();
                        svg::Style { color: Some(color) }
                    });
                    content = content.push(
                        menu_button(
                            if is_pinned {
                                row![
                                    icon::icon(from_name("checkbox-checked-symbolic").into())
                                        .size(16)
                                        .class(cosmic::theme::Svg::Custom(svg_accent.clone())),
                                    text::body(fl!("pin"))
                                ]
                            } else {
                                row![text::body(fl!("pin"))]
                            }
                            .spacing(8),
                        )
                        .on_press(if is_pinned {
                            Message::UnpinApp(*id)
                        } else {
                            Message::PinApp(*id)
                        }),
                    );

                    if toplevels.len() > 1 {
                        content = content.push(
                            menu_button(text::body(fl!("quit-all")))
                                .on_press(Message::Quit(desktop_info.id().to_string())),
                        );
                    }
                    content = content.push(divider::horizontal::light());
                    content = content.push(
                        menu_button(text::body(fl!("settings-title")))
                            .on_press(Message::OpenSettings(*parent, Some(*id))),
                    );
                    self.core
                        .applet
                        .popup_container(
                            container(content)
                                .padding(1)
                                //TODO: move style to libcosmic
                                .class(theme::Container::custom(|theme| {
                                    let cosmic = theme.cosmic();
                                    let component = &cosmic.background.component;
                                    container::Style {
                                        icon_color: Some(component.on.into()),
                                        text_color: Some(component.on.into()),
                                        background: Some(Background::Color(component.base.into())),
                                        border: Border {
                                            radius: cosmic.radius_s().into(),
                                            width: 1.0,
                                            color: component.divider.into(),
                                        },
                                        ..Default::default()
                                    }
                                }))
                                .height(Length::Shrink)
                                .width(Length::Fill),
                        )
                        .limits(
                            Limits::NONE
                                .min_width(1.)
                                .min_height(1.)
                                .max_width(300.)
                                .max_height(1000.),
                        )
                        .into()
                }
                PopupType::HoverPreview => text::body("").into(),
                PopupType::ToplevelList => match self.core.applet.anchor {
                    PanelAnchor::Left | PanelAnchor::Right => {
                        let mut content =
                            column![].padding(8).align_x(Alignment::Center).spacing(8);
                        for (info, img) in toplevels {
                            content = content.push(toplevel_button(
                                img.clone(),
                                info.title.clone(),
                                info.foreign_toplevel.clone(),
                                self.is_focused(&info.foreign_toplevel),
                                self.is_hovered(&info.foreign_toplevel),
                            ));
                        }
                        self.core
                            .applet
                            .popup_container(content)
                            .limits(Limits::NONE.min_width(1.).min_height(1.).max_height(1000.))
                            .into()
                    }
                    PanelAnchor::Bottom | PanelAnchor::Top => {
                        let mut content = row![].padding(8).align_y(Alignment::Center).spacing(8);
                        for (info, img) in toplevels {
                            content = content.push(toplevel_button(
                                img.clone(),
                                info.title.clone(),
                                info.foreign_toplevel.clone(),
                                self.is_focused(&info.foreign_toplevel),
                                self.is_hovered(&info.foreign_toplevel),
                            ));
                        }
                        self.core
                            .applet
                            .popup_container(content)
                            .limits(Limits::NONE.min_width(1.).min_height(1.).max_height(1000.))
                            .into()
                    }
                },
            }
        } else if self
            .overflow_active_popup
            .as_ref()
            .is_some_and(|overflow_id| overflow_id == &id)
        {
            let (_favorite_popup_cutoff, active_popup_cutoff) = self.panel_overflow_lengths();

            let focused_item = self.currently_active_toplevel();
            let dot_radius = theme.cosmic().radius_xs();

            let visible_indices = self.visible_active_indices();
            let active: Vec<_> = visible_indices
                .iter()
                .rev()
                // The panel keeps the first `cutoff` buttons; the popup shows the
                // remainder (taken from the end, hence the `.rev()` above).
                .take(active_popup_cutoff.map_or(0, |n| {
                    visible_indices.len().saturating_sub(n)
                }))
                .map(|&idx| {
                    let dock_item = &self.active_list[idx];
                    let filtered_is_focused = dock_item
                        .toplevels
                        .iter()
                        .filter(|(info, _)| self.is_active_toplevel_shown(info))
                        .any(|y| focused_item.contains(&y.0.foreign_toplevel));

                    self.core
                        .applet
                        .applet_tooltip(
                            dock_item.as_icon(
                                &self.core.applet,
                                &self.config,
                                false,
                                self.show_labels_for_layout(),
                                self.rectangle_tracker.as_ref(),
                                self.popup.is_none(),
                                self.config.enable_drag_source,
                                self.gpus.as_deref(),
                                filtered_is_focused,
                                dot_radius,
                                id,
                                Some(&|info| self.is_active_toplevel_shown(info)),
                                // Popups are not squeezed by the panel width, so
                                // items there keep full-width labels.
                                self.label_max_width(),
                            ),
                            dock_item.window_label(&self.locales, self.config.tooltip_app_name),
                            self.popup.is_some(),
                            Message::Surface,
                            Some(id),
                        )
                        .into()
                })
                .collect();
            let content = match &self.core.applet.anchor {
                PanelAnchor::Left | PanelAnchor::Right => container(
                    Column::with_children(active)
                        .spacing(4.0)
                        .align_x(Alignment::Center)
                        .width(Length::Shrink)
                        .height(Length::Shrink),
                ),
                PanelAnchor::Top | PanelAnchor::Bottom => container(
                    Row::with_children(active)
                        .spacing(4.0)
                        .align_y(Alignment::Center)
                        .width(Length::Shrink)
                        .height(Length::Shrink),
                ),
            };
            // send clear popup on press content if there is an active popup
            let content: Element<_> = if self.popup.is_some() {
                mouse_area(content)
                    .on_release(Message::ClosePopup)
                    .on_right_release(Message::ClosePopup)
                    .into()
            } else {
                content.into()
            };
            self.core
                .applet
                .popup_container(content)
                .limits(
                    Limits::NONE
                        .min_width(1.)
                        .min_height(1.)
                        .max_width(1920.)
                        .max_height(1000.),
                )
                .into()
        } else if self.settings_popup.as_ref().is_some_and(|sid| sid == &id) {
            self.view_settings()
        } else if self
            .overflow_favorites_popup
            .as_ref()
            .is_some_and(|popup_id| popup_id == &id)
        {
            let (favorite_popup_cutoff, _active_popup_cutoff) = self.panel_overflow_lengths();

            let focused_item = self.currently_active_toplevel();
            let dot_radius = theme.cosmic().radius_xs();
            // show the overflow popup for favorites list

            let mut favorite_to_remove = if let Some(cutoff) = favorite_popup_cutoff {
                if cutoff < self.pinned_list.len() {
                    self.pinned_list.len() - cutoff + 1
                } else {
                    0
                }
            } else {
                0
            };
            let mut favorites_extra = Vec::with_capacity(favorite_to_remove);
            let mut favorites: Vec<_> = self
                .pinned_list
                .iter()
                .rev()
                .filter(|f| {
                    if favorite_to_remove > 0 && f.toplevels.is_empty() {
                        favorite_to_remove -= 1;
                        true
                    } else {
                        favorites_extra.push(*f);
                        false
                    }
                })
                .collect();
            favorites.extend(favorites_extra[..favorite_to_remove].iter().copied());
            let favorites: Vec<_> = favorites
                .iter()
                .rev()
                .map(|dock_item| {
                    let filtered_is_focused = dock_item
                        .toplevels
                        .iter()
                        .filter(|(info, _)| self.is_on_current_monitor_and_workspace(info))
                        .any(|y| focused_item.contains(&y.0.foreign_toplevel));

                    self.core
                        .applet
                        .applet_tooltip(
                            dock_item.as_icon(
                                &self.core.applet,
                                &self.config,
                                true,
                                self.show_labels_for_layout(),
                                self.rectangle_tracker.as_ref(),
                                self.popup.is_none(),
                                self.config.enable_drag_source,
                                self.gpus.as_deref(),
                                filtered_is_focused,
                                dot_radius,
                                id,
                                Some(&|info| self.is_on_current_monitor_and_workspace(info)),
                                // Popups are not squeezed by the panel width, so
                                // items there keep full-width labels.
                                self.label_max_width(),
                            ),
                            dock_item.window_label(&self.locales, self.config.tooltip_app_name),
                            self.popup.is_some(),
                            Message::Surface,
                            Some(id),
                        )
                        .into()
                })
                .collect();
            let content = match &self.core.applet.anchor {
                PanelAnchor::Left | PanelAnchor::Right => container(
                    Column::with_children(favorites)
                        .spacing(4.0)
                        .align_x(Alignment::Center)
                        .width(Length::Shrink)
                        .height(Length::Shrink),
                ),
                PanelAnchor::Top | PanelAnchor::Bottom => container(
                    Row::with_children(favorites)
                        .spacing(4.0)
                        .align_y(Alignment::Center)
                        .width(Length::Shrink)
                        .height(Length::Shrink),
                ),
            };
            let content: Element<_> = if self.popup.is_some() {
                mouse_area(content)
                    .on_right_release(Message::ClosePopup)
                    .on_press(Message::ClosePopup)
                    .into()
            } else {
                content.into()
            };
            self.core
                .applet
                .popup_container(content)
                .limits(
                    Limits::NONE
                        .min_width(1.)
                        .min_height(1.)
                        .max_width(1920.)
                        .max_height(1000.),
                )
                .into()
        } else {
            let suggested = self.core.applet.suggested_size(false);
            iced::widget::row!()
                .width(Length::Fixed(suggested.0 as f32))
                .height(Length::Fixed(suggested.1 as f32))
                .into()
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            wayland_subscription().map(Message::Wayland),
            listen_with(|e, _, id| match e {
                cosmic::iced::core::Event::PlatformSpecific(event::PlatformSpecific::Wayland(
                    event::wayland::Event::Seat(e, seat),
                )) => match e {
                    event::wayland::SeatEvent::Enter => Some(Message::NewSeat(seat)),
                    event::wayland::SeatEvent::Leave => Some(Message::RemovedSeat),
                },
                cosmic::iced::core::Event::Mouse(
                    cosmic::iced::core::mouse::Event::ButtonPressed(_),
                ) => Some(Message::Pressed(id)),
                _ => None,
            }),
            keyboard::listen().filter_map(|event| match event {
                keyboard::Event::ModifiersChanged(modifiers) => {
                    Some(Message::ModifiersChanged(modifiers))
                }
                _ => None,
            }),
            rectangle_tracker_subscription(0).map(|update| Message::Rectangle(update.1)),
            self.core.watch_config(APP_ID).map(|u| {
                for why in u.errors {
                    tracing::error!(why = why.to_string(), "Error watching config");
                }
                Message::ConfigUpdated(u.config)
            }),
        ])
    }

    fn style(&self) -> Option<iced::theme::Style> {
        Some(cosmic::applet::style())
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        Some(Message::CloseRequested(id))
    }
}

fn launch_on_preferred_gpu(desktop_info: &DesktopEntry, gpus: Option<&[Gpu]>) -> Option<Message> {
    let exec = desktop_info.exec()?;

    let gpu_idx = gpus.map(|gpus| preferred_gpu_idx(desktop_info, gpus.iter()));

    Some(Message::Exec(
        exec.to_string(),
        gpu_idx,
        desktop_info.terminal(),
    ))
}

fn preferred_gpu_idx<'a, I>(desktop_info: &DesktopEntry, mut gpus: I) -> usize
where
    I: Iterator<Item = &'a Gpu>,
{
    gpus.position(|gpu| gpu.default ^ desktop_info.prefers_non_default_gpu())
        .unwrap_or(0)
}

#[derive(Debug, Default, Clone)]
pub struct DndPathBuf(PathBuf);

impl AllowedMimeTypes for DndPathBuf {
    fn allowed() -> std::borrow::Cow<'static, [String]> {
        std::borrow::Cow::Owned(vec![MIME_TYPE.to_string()])
    }
}

impl TryFrom<(Vec<u8>, String)> for DndPathBuf {
    type Error = anyhow::Error;

    fn try_from((data, mime_type): (Vec<u8>, String)) -> Result<Self, Self::Error> {
        if mime_type == MIME_TYPE {
            if let Some(p) = String::from_utf8(data)
                .ok()
                .and_then(|s| Url::from_str(&s).ok())
                .and_then(|u| u.to_file_path().ok())
            {
                Ok(DndPathBuf(p))
            } else {
                anyhow::bail!("Failed to parse.")
            }
        } else {
            anyhow::bail!("Invalid mime type.")
        }
    }
}

impl AsMimeTypes for DndPathBuf {
    fn available(&self) -> std::borrow::Cow<'static, [String]> {
        std::borrow::Cow::Owned(vec![MIME_TYPE.to_string()])
    }

    fn as_bytes(&self, _mime_type: &str) -> Option<std::borrow::Cow<'static, [u8]>> {
        Some(Cow::Owned(self.0.to_str()?.as_bytes().to_vec()))
    }
}
