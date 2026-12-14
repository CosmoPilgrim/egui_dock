use egui::{Id, Ui, WidgetText};

use crate::{DockState, NodePath, TabDestination, TabPath, TabStyle};

/// What a user aimed at when asking for a tab to move.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum MoveRegion {
    /// A leaf's tab bar, or one of its tabs.
    TabBar,

    /// A leaf's body, or an empty surface: its drop buttons or highlighted
    /// areas, and the new window a drop there may open.
    Body,

    /// The tab context menu, whose eject button opens a new window.
    Menu,
}

/// A move of a tab that the dock asks [`TabViewer::allowed_move`] about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabMove {
    /// Where the tab is.
    pub source: TabPath,

    /// Where the tab would go.
    pub destination: TabDestination,

    /// What the user aimed at.
    pub region: MoveRegion,
}

/// Defines how a tab should behave and be rendered inside a [`Tree`](crate::Tree).
pub trait TabViewer {
    /// The type of tab in which you can store state to be drawn in your tabs.
    type Tab;

    /// The title to be displayed in the tab bar.
    fn title(&mut self, tab: &mut Self::Tab) -> WidgetText;

    /// Actual tab content.
    fn ui(&mut self, ui: &mut Ui, tab: &mut Self::Tab);

    /// Content inside the context menu shown when the tab is right-clicked.
    ///
    /// `_path` specifies which [`Surface`](crate::Surface) and [`Node`](crate::Node)
    /// that this particular context menu belongs to.
    fn context_menu(&mut self, _ui: &mut Ui, _tab: &mut Self::Tab, _path: NodePath) {}

    /// Unique ID for this tab.
    ///
    /// If not implemented, uses tab title text as an ID source.
    fn id(&mut self, tab: &mut Self::Tab) -> Id {
        Id::new(self.title(tab).text())
    }

    /// Called after each tab button is shown, so you can add a tooltip, check for clicks, etc.
    fn on_tab_button(&mut self, _tab: &mut Self::Tab, _response: &egui::Response) {}

    /// This is called when the `_tab` gets closed by the user.
    ///
    /// Returns an `OnCloseResponse` which determines what happens to the tab after this function gets called.
    fn on_close(&mut self, _tab: &mut Self::Tab) -> OnCloseResponse {
        OnCloseResponse::Close
    }

    /// Returns `true` if the user of your app should be able to close a given `_tab`.
    ///
    /// By default, `true` is always returned.
    fn is_closeable(&self, _tab: &Self::Tab) -> bool {
        true
    }

    /// Returns `true` if the user of your app should be able to close a given `_tab`.
    ///
    /// By default, `true` is always returned.
    #[deprecated = "Use the `TabViewer::is_closeable` function instead."]
    fn closeable(&mut self, _tab: &mut Self::Tab) -> bool {
        true
    }

    /// This is called every frame after [`ui`](Self::ui) is called, if the `_tab` is active.
    ///
    /// Returns `true` if the tab should be forced to close, `false` otherwise.
    ///
    /// In the event this function returns true the tab will be removed without calling `on_close`.
    fn force_close(&mut self, _tab: &mut Self::Tab) -> bool {
        false
    }

    /// This is called when the add button is pressed.
    ///
    /// `_path` specifies which [`Surface`](crate::Surface) and on which
    /// [`Node`](crate::Node) this particular add button was pressed.
    fn on_add(&mut self, _path: NodePath) {}

    /// Called when the rectangle of the tab content changes.
    ///
    /// This can happen when the window is resized, panels are docked or undocked,
    /// or when the layout of the dock area is changed in any way that affects
    /// the available space for the tab content.
    ///
    /// This is useful for tabs that need to adjust their content based on the
    /// available space.
    fn on_rect_changed(&mut self, _tab: &mut Self::Tab) {}

    /// Content of the popup under the add button. Useful for selecting what type of tab to add.
    ///
    /// This requires that [`DockArea::show_add_buttons`](crate::DockArea::show_add_buttons) and
    /// [`DockArea::show_add_popup`](crate::DockArea::show_add_popup) are set to `true`.
    fn add_popup(&mut self, _ui: &mut Ui, _path: NodePath) {}

    /// Sets custom style for given tab.
    fn tab_style_override(&self, _tab: &Self::Tab, _global_style: &TabStyle) -> Option<TabStyle> {
        None
    }

    /// Specifies a tab's ability to be shown in a window.
    ///
    /// Returns `false` if this tab should never be turned into a window.
    fn allowed_in_windows(&self, _tab: &mut Self::Tab) -> bool {
        true
    }

    /// Specifies whether a tab may make the move `tab_move`.
    ///
    /// Asked before the dock state changes, for every move a user can
    /// make: a drag that appends the tab to a leaf, inserts it into a tab
    /// bar, splits a leaf, fills an empty surface or opens a new window,
    /// and the tab context menu's eject button. [`TabMove::region`] tells
    /// what the user aimed at, so a drop on a leaf's tab bar and one on its
    /// body can be told apart even when both would append the tab.
    ///
    /// One answer decides both what a drag highlights and what a drop
    /// does:
    ///
    /// - a refused destination is neither highlighted nor taken, and does
    ///   not fall back to a new window; with drop buttons, a refused
    ///   button's place stays a refused target;
    /// - a leaf that refuses every destination its body offers (its append
    ///   and its splits) is a refused target as a whole: a drop anywhere on
    ///   its body opens no window either;
    /// - the place under the pointer decides, topmost surface first, and
    ///   the overlay previews that same place: where floating windows
    ///   overlap, the one in front offers its place; a floating window
    ///   refuses a tab that may not float, and hides what is behind it; a
    ///   target the overlay held from before yields at once to a different
    ///   place under the pointer;
    /// - over a tab title the move is asked as an insert at that tab's
    ///   index, and over the rest of a tab bar as an append. The moved tab
    ///   takes that index once it has left its own place: within its own
    ///   tab bar it lands before the tab under the pointer when it moves
    ///   left, and after it when it moves right;
    /// - a drop is judged where the button that ended the drag went up,
    ///   hit down to the tab title, the drop button, the window zone or the
    ///   empty surface under it, even when the pointer moved or clicked on
    ///   in the same frame: nothing held from an earlier frame decides it;
    /// - a refused eject hides the button.
    ///
    /// `dock_state` is the state before the move. For
    /// [`TabDestination::Window`] the rect is the one the dock passes to
    /// [`DockState::detach_tab`]: a tab leaving the main surface opens at
    /// 80% of its size, and egui then frames the window and keeps it in
    /// the dock area's bounds, so the window on screen can differ.
    ///
    /// This is asked in addition to [`allowed_in_windows`](Self::allowed_in_windows),
    /// never instead of it. By default, every move is allowed.
    fn allowed_move(&self, _dock_state: &DockState<Self::Tab>, _tab_move: &TabMove) -> bool {
        true
    }

    /// Whether the tab body will be cleared with the color specified in
    /// [`TabBarStyle::bg_fill`](crate::TabBarStyle::bg_fill).
    fn clear_background(&self, _tab: &Self::Tab) -> bool {
        true
    }

    /// Returns `true` if the horizontal and vertical scroll bars will be shown for `tab`.
    ///
    /// By default, both scroll bars are shown.
    fn scroll_bars(&self, _tab: &Self::Tab) -> [bool; 2] {
        [true, true]
    }
}

/// Determines what happens to a tab when a user attempts to close it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum OnCloseResponse {
    /// Closes the tab.
    Close,
    /// Focuses on the tab.
    Focus,
    /// Ignores the close request.
    Ignore,
}
