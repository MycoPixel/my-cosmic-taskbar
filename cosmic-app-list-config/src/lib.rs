// Copyright 2023 System76 <info@system76.com>
// SPDX-License-Identifier: GPL-3.0-only

use cosmic::cosmic_config::{
    self, Config, CosmicConfigEntry, cosmic_config_derive::CosmicConfigEntry,
};
use serde::{Deserialize, Serialize};
use std::fmt::Debug;
pub const APP_ID: &str = "com.system76.CosmicAppList";

#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum ToplevelFilter {
    #[default]
    ActiveWorkspace,
    ConfiguredOutput,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum LabelContent {
    /// The window's title (e.g. "Untitled — Editor").
    #[default]
    #[serde(alias = "Title")]
    WindowTitle,
    /// The application's name (e.g. "Firefox").
    #[serde(alias = "App")]
    AppName,
    /// Both, as "Window title — App name".
    #[serde(alias = "Both")]
    TitleAndApp,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum LabelWidth {
    /// Narrower labels: fits more buttons on the panel.
    Compact,
    #[default]
    Normal,
    /// Wider labels: shows more of long window titles.
    Wide,
}

impl LabelWidth {
    /// How many icons wide a full label is.
    pub fn max_multiplier(self) -> f32 {
        match self {
            Self::Compact => 3.5,
            Self::Normal => 5.0,
            Self::Wide => 7.0,
        }
    }

    /// How many icons wide a label may shrink to before buttons overflow.
    pub fn min_multiplier(self) -> f32 {
        match self {
            Self::Compact => 1.5,
            Self::Normal => 2.0,
            Self::Wide => 2.5,
        }
    }
}

/// What a left click on a focused window button does.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum ClickAction {
    /// Minimize the active window.
    #[default]
    Minimize,
    /// Do nothing when the window is already focused.
    DoNothing,
    /// Cycle through the windows of the same app.
    CycleWindows,
}

/// What a double click on a window button does.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum DoubleClickAction {
    /// Maximize the window, or restore it when already maximized.
    MaximizeRestore,
    /// Close the window.
    CloseWindow,
    /// No double-click action (single clicks act immediately).
    #[default]
    Disabled,
}

/// What a middle click on a window button does.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum MiddleClickAction {
    /// Open a new window of the app.
    #[default]
    NewWindow,
    /// Close the window.
    CloseWindow,
    /// Minimize the window.
    Minimize,
}

/// How taskbar buttons are ordered.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum SortOrder {
    /// Order in which windows were opened.
    #[default]
    Creation,
    /// Alphabetically by application name.
    AppName,
    /// Alphabetically by window title.
    WindowTitle,
    /// Most recently focused first.
    RecentlyFocused,
}

/// How minimized windows are shown on the taskbar.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum MinimizedDisplay {
    /// Show normally.
    #[default]
    Show,
    /// Show, but dimmed.
    Dim,
    /// Hide minimized windows from the taskbar.
    Hide,
}

/// Shape of the running/focused indicator.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum IndicatorStyle {
    /// Small bar/dot (kitchen-sink default).
    #[default]
    Dot,
    /// Thin underline along the icon edge.
    Underline,
    /// Thicker rounded pill.
    Pill,
    /// No indicator.
    Off,
}

/// Corner radius of taskbar buttons.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum ButtonShape {
    /// Follow the COSMIC panel theme.
    #[default]
    Panel,
    /// Square corners.
    Square,
    /// Rounded corners.
    Rounded,
    /// Fully rounded pill.
    Pill,
}

/// Gap between taskbar buttons.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum ButtonSpacing {
    /// Tight spacing.
    Compact,
    #[default]
    Normal,
    /// Generous spacing.
    Spacious,
}

/// Size of the application icon inside buttons.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum IconScale {
    /// Smaller icons.
    Small,
    #[default]
    Normal,
    /// Larger icons.
    Large,
}

/// Which side of the ellipsis is used for truncated labels.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum LabelEllipsis {
    /// `Long window tit…`
    #[default]
    End,
    /// `…ndow title`
    Start,
    /// `Long…title`
    Middle,
}

/// Action when clicking a grouped button (several windows in one button).
#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum GroupClickAction {
    /// Open the window-list popup.
    #[default]
    OpenList,
    /// Activate the last focused window in the group.
    ActivateLast,
    /// Cycle to the next window in the group.
    Cycle,
}

/// Which side the pinned apps are placed on.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
pub enum PinnedPosition {
    /// Before running windows.
    #[default]
    Start,
    /// After running windows.
    End,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, CosmicConfigEntry)]
#[version = 2]
pub struct AppListConfig {
    /// `None` = show windows everywhere, `Some(ActiveWorkspace)` = current
    /// workspace, `Some(ConfiguredOutput)` = current screen + workspace.
    pub filter_top_levels: Option<ToplevelFilter>,
    pub favorites: Vec<String>,
    pub enable_drag_source: bool,

    // ---- v1.1.0 fork options (kept compatible with existing config files) ----
    pub show_labels: bool,
    pub label_content: LabelContent,
    pub group_windows: bool,
    pub middle_click_close: bool,

    // ---- v1.2.0 options ----
    /// Show the small running/active indicator next to the app icon.
    pub show_indicators: bool,
    /// Use the accent background to highlight the focused window.
    pub highlight_focused: bool,
    /// Legacy backing field for `click_action` (kept for config compatibility).
    pub click_focused_minimizes: bool,
    /// Show a window thumbnail at the top of its context menu.
    pub show_previews: bool,
    /// Maximum width of button labels.
    pub label_width: LabelWidth,

    // ---- v1.3.0 options ----
    /// Left click behavior on the focused window.
    pub click_action: ClickAction,
    /// Double click behavior on a window button.
    pub double_click_action: DoubleClickAction,
    /// Middle click behavior on a window button.
    pub middle_click_action: MiddleClickAction,
    /// Order of taskbar buttons.
    pub sort_order: SortOrder,
    /// Keep the focused window as the first button.
    pub move_to_front_on_focus: bool,
    /// How minimized windows are displayed.
    pub minimized_display: MinimizedDisplay,
    /// Running/focused indicator shape.
    pub indicator_style: IndicatorStyle,
    /// Use the neutral text color for the indicator instead of the accent.
    pub neutral_indicator_color: bool,
    /// Corner shape of taskbar buttons.
    pub button_shape: ButtonShape,
    /// Gap between taskbar buttons.
    pub button_spacing: ButtonSpacing,
    /// Icon size inside buttons.
    pub icon_scale: IconScale,
    /// Hide labels (instead of overflowing) when they would get too narrow.
    pub auto_icon_only: bool,
    /// Where truncated labels ellipsize.
    pub label_ellipsis: LabelEllipsis,
    /// Tooltip shows the app name instead of the full window title.
    pub tooltip_app_name: bool,
    /// Render labels in uppercase.
    pub label_uppercase: bool,
    /// Render labels in a monospace font.
    pub label_monospace: bool,
    /// Scroll wheel over the taskbar cycles through windows.
    pub scroll_cycles_windows: bool,
    /// Show a preview popup after hovering a button.
    pub hover_previews: bool,
    /// Show pinned apps/launchers.
    pub show_pinned: bool,
    /// Place pinned apps before or after running windows.
    pub pinned_position: PinnedPosition,
    /// Keep pinned apps icon-only even while their windows are open.
    pub pinned_icon_only: bool,
    /// Always reserve full label width for pinned apps in panel layout math.
    pub reserve_pinned_space: bool,
    /// Remove a pinned app from favorites when its last window closes.
    pub unpin_when_closed: bool,
    /// Only pinned apps plus windows on the current workspace are shown.
    pub pin_only_mode: bool,
    /// Draw the separator between pinned and running apps.
    pub show_pinned_separator: bool,
    /// Click behavior for grouped buttons.
    pub group_click_action: GroupClickAction,
    /// Group only pinned apps; running unpinned windows stay separate.
    pub group_pinned_only: bool,
}

impl Default for AppListConfig {
    fn default() -> Self {
        Self {
            filter_top_levels: None,
            favorites: Vec::new(),
            enable_drag_source: true,
            show_labels: true,
            label_content: LabelContent::WindowTitle,
            group_windows: false,
            middle_click_close: false,
            show_indicators: true,
            highlight_focused: true,
            click_focused_minimizes: true,
            show_previews: true,
            label_width: LabelWidth::Normal,
            click_action: ClickAction::Minimize,
            double_click_action: DoubleClickAction::Disabled,
            middle_click_action: MiddleClickAction::NewWindow,
            sort_order: SortOrder::Creation,
            move_to_front_on_focus: false,
            minimized_display: MinimizedDisplay::Show,
            indicator_style: IndicatorStyle::Dot,
            neutral_indicator_color: false,
            button_shape: ButtonShape::Panel,
            button_spacing: ButtonSpacing::Normal,
            icon_scale: IconScale::Normal,
            auto_icon_only: false,
            label_ellipsis: LabelEllipsis::End,
            tooltip_app_name: false,
            label_uppercase: false,
            label_monospace: false,
            scroll_cycles_windows: true,
            hover_previews: false,
            show_pinned: true,
            pinned_position: PinnedPosition::Start,
            pinned_icon_only: false,
            reserve_pinned_space: true,
            unpin_when_closed: false,
            pin_only_mode: false,
            show_pinned_separator: true,
            group_click_action: GroupClickAction::OpenList,
            group_pinned_only: false,
        }
    }
}

impl AppListConfig {
    pub fn add_pinned(&mut self, id: String, config: &Config) {
        if !self
            .favorites
            .iter()
            .any(|fav| fav.eq_ignore_ascii_case(&id))
        {
            self.favorites.push(id);
            let _ = self.write_entry(config);
        }
    }

    pub fn remove_pinned(&mut self, id: &str, config: &Config) {
        if let Some(pos) = self
            .favorites
            .iter()
            .position(|e| e.eq_ignore_ascii_case(id))
        {
            self.favorites.remove(pos);
            let _ = self.write_entry(config);
        }
    }

    pub fn update_pinned(&mut self, favorites: Vec<String>, config: &Config) {
        self.favorites = favorites;
        let _ = self.write_entry(config);
    }
}
