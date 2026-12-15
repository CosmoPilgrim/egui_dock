use duplicate::duplicate;
use egui::{
    Context, CornerRadius, CursorIcon, EventFilter, Key, Pos2, Rect, Sense, StrokeKind, Ui, Vec2,
};
use paste::paste;

use super::{
    drag_and_drop::{DragData, HoverData, TreeComponent, hover_refused},
    state::State,
    tab_removal::TabRemoval,
};
use crate::NodePath;
use crate::TabPath;
use crate::dock_area::tab_removal::ForcedRemoval;
use crate::tab_viewer::OnCloseResponse;
use crate::{
    AllowedSplits, DockArea, DockState, MoveRegion, Node, NodeIndex, OverlayType, Style,
    SurfaceIndex, TabDestination, TabMove, TabViewer,
    utils::{expand_to_pixel, fade_dock_style, map_to_pixel},
};

mod leaf;
mod main_surface;
mod window_surface;

/// What a position is over, as the last frame drew the dock.
enum Under {
    /// A place a tab can be hovered on: a leaf, a tab title in its tab bar,
    /// or an empty surface.
    Place(HoverData),
    /// A floating window that takes nothing there: one that refuses the
    /// dragged tab, a minimised one, or its frame around the leaves.
    /// Nothing behind it counts.
    Shut,
    /// None of the dock's surfaces.
    Outside,
}

/// The egui id of the window that shows a floating surface.
fn window_id(surface: SurfaceIndex) -> egui::Id {
    egui::Id::new(format!("window {surface:?}"))
}

/// Where the primary button went up in this frame, if it did: the first
/// such event's own position. A drag held into the frame ends at its first
/// button-up; whatever the pointer did after it, moves and clicks alike,
/// belongs to no drag.
fn release_pos(ui: &Ui) -> Option<Pos2> {
    ui.input(|i| {
        i.events.iter().find_map(|event| match *event {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                ..
            } => Some(pos),
            _ => None,
        })
    })
}

/// The egui id of what the dock area `dock_area` draws for the node at
/// `path`: its leaf's `Ui` is the `"node"`, its splitter the `"separator"`.
/// It is the node's own. It takes nothing from what is drawn before it, so
/// a move elsewhere in the tree leaves it as it was.
fn node_id(dock_area: egui::Id, path: NodePath, part: &str) -> egui::Id {
    dock_area
        .with((path.surface, "surface"))
        .with((path.node, part))
}

impl<Tab> DockArea<'_, Tab> {
    /// Shows the docking hierarchy inside a [`Ui`].
    pub fn show_inside(mut self, ui: &mut Ui, tab_viewer: &mut impl TabViewer<Tab = Tab>) {
        self.style
            .get_or_insert(Style::from_egui(ui.style().as_ref()));
        self.window_bounds.get_or_insert(ui.ctx().content_rect());

        let mut state = State::load(ui.ctx(), self.id);
        let released = ui.input(|i| i.pointer.primary_released());

        // Delay hover position one frame. On touch screens hover_pos() is None when any_released()
        if !ui.input(|i| i.pointer.any_released()) {
            state.last_hover_pos = ui.input(|i| i.pointer.hover_pos());
        } else if let Some(pos) = release_pos(ui) {
            // A drop is judged where the button went up.
            state.last_hover_pos = Some(pos);
        }

        let drag_data = ui.memory_mut(|mem| {
            mem.data
                .remove_temp::<Option<DragData>>(self.id.with("drag_data"))
                .flatten()
        });

        if let Some(source) = drag_data {
            if released {
                // A release is judged afresh: no target held from an earlier
                // frame decides it.
                state.dnd = None;
            }
            if let Some(under) = self.hover_under(ui.ctx(), &mut state, &source, tab_viewer) {
                // A target held from before yields at once to a different
                // place under the pointer, so the highlight always previews
                // the place a release takes: a held drop button can lie
                // under a floating window in front of it.
                if let Some(held) = state.dnd.as_mut()
                    && !held.hover.same_place(&under)
                {
                    held.release_hold();
                }
                let style = self.style.as_ref().unwrap();
                state.set_drag_and_drop(source, under.clone(), ui.ctx(), style);
                let tab_dst = self.show_drag_drop_overlay(ui, &mut state, tab_viewer, &under);
                if released && let Some(destination) = tab_dst {
                    let source = {
                        match state.dnd.as_ref().unwrap().drag.src {
                            TreeComponent::Tab(src) => src,
                            _ => todo!(
                                "collections of tabs, like nodes and surfaces can't be docked (yet)"
                            ),
                        }
                    };
                    self.dock_state.move_tab(source, destination);
                }
            }
        }

        // This frame records the tab titles' places afresh as it draws them.
        state.tab_rects.clear();
        state.empty_main = None;

        if released {
            state.reset_drag();
        }

        let style = self.style.as_ref().unwrap();
        let fade_surface =
            self.hovered_window_surface(&mut state, style.overlay.feel.fade_hold_time, ui.ctx());
        let fade_style = {
            fade_surface.is_some().then(|| {
                let mut fade_style = style.clone();
                fade_dock_style(&mut fade_style, style.overlay.surface_fade_opacity);
                (fade_style, style.overlay.surface_fade_opacity)
            })
        };

        for &surface_index in self.dock_state.valid_surface_indices().iter() {
            self.show_surface_inside(
                surface_index,
                ui,
                tab_viewer,
                &mut state,
                fade_style.as_ref().map(|(style, factor)| {
                    (style, *factor, fade_surface.unwrap_or(SurfaceIndex::main()))
                }),
            );
        }

        for removal in self.to_remove.drain(..).rev() {
            match removal {
                TabRemoval::Tab(path, ForcedRemoval(is_forced)) => {
                    if is_forced {
                        self.dock_state.remove_tab(path);
                    } else {
                        let leaf = &mut self.dock_state.leaf_mut(path.node_path()).unwrap();
                        match tab_viewer.on_close(&mut leaf.tabs[path.tab.0]) {
                            OnCloseResponse::Close => {
                                self.dock_state.remove_tab(path);
                            }
                            OnCloseResponse::Focus => {
                                leaf.active = path.tab;
                                self.new_focused = Some(path.node_path());
                            }
                            OnCloseResponse::Ignore => {
                                // no-op
                            }
                        }
                    }
                }
                TabRemoval::Node(path) => {
                    let mut all_tabs_are_closable = true;
                    for tab in self.dock_state[path].iter_tabs_mut() {
                        if !(tab_viewer.is_closeable(tab)
                            && matches!(tab_viewer.on_close(tab), OnCloseResponse::Close))
                        {
                            all_tabs_are_closable = false;
                        }
                    }
                    if all_tabs_are_closable {
                        self.dock_state.remove_leaf(path);
                    }
                }
                TabRemoval::Window(surface) => {
                    let mut all_tabs_are_closable = true;
                    for node in self.dock_state[surface].iter_mut() {
                        for tab in node.iter_tabs_mut() {
                            if !(tab_viewer.is_closeable(tab)
                                && matches!(tab_viewer.on_close(tab), OnCloseResponse::Close))
                            {
                                all_tabs_are_closable = false;
                            }
                        }
                    }
                    if all_tabs_are_closable {
                        self.dock_state.remove_surface(surface);
                    }
                }
            }
        }

        for path in self.to_detach.drain(..).rev() {
            let mouse_pos = state.last_hover_pos;
            self.dock_state.detach_tab(
                path,
                Rect::from_min_size(
                    mouse_pos.unwrap_or(Pos2::ZERO),
                    self.dock_state[path.node_path()]
                        .rect()
                        .map_or(Vec2::new(100., 150.), |rect| rect.size()),
                ),
            );
        }

        if let Some(focused) = self.new_focused {
            self.dock_state.set_focused_node_and_surface(focused);
        }

        state.store(ui.ctx(), self.id);
    }

    /// Returns some when windows are fading, and what surface index is being hovered over
    #[inline(always)]
    fn hovered_window_surface(
        &self,
        state: &mut State,
        hold_time: f32,
        ctx: &Context,
    ) -> Option<SurfaceIndex> {
        if let Some(dnd_state) = &state.dnd
            && dnd_state.is_locked(self.style.as_ref().unwrap(), ctx)
        {
            state.window_fade =
                Some((ctx.input(|i| i.time), dnd_state.hover.dst.surface_address()));
        }

        state.window_fade.and_then(|(time, surface)| {
            ctx.request_repaint();
            (hold_time > (ctx.input(|i| i.time) - time) as f32).then_some(surface)
        })
    }

    /// The place under the pointer, which the overlay previews and a
    /// release takes; on a release the pointer is where the button went up.
    /// It is hit-tested from the last frame's layout, topmost surface
    /// first, down to the tab title or the empty surface's drawn bounds, so
    /// where floating windows overlap, the one in front offers its place. A
    /// window that takes nothing there offers nothing and lets go of a
    /// target held from before. Nothing cached from an earlier frame
    /// decides the place.
    fn hover_under(
        &mut self,
        ctx: &Context,
        state: &mut State,
        source: &DragData,
        tab_viewer: &mut impl TabViewer<Tab = Tab>,
    ) -> Option<HoverData> {
        let pos = state.last_hover_pos?;
        let windows = match source.src {
            TreeComponent::Tab(path) => match &mut self.dock_state[path.node_path()] {
                Node::Leaf(leaf) => tab_viewer.allowed_in_windows(&mut leaf.tabs[path.tab.0]),
                _ => true,
            },
            _ => true,
        };
        match self.hover_at(ctx, pos, &state.tab_rects, state.empty_main, windows) {
            Under::Place(hover) => Some(hover),
            Under::Shut => {
                if let Some(held) = state.dnd.as_mut() {
                    held.release_hold();
                }
                None
            }
            Under::Outside => None,
        }
    }

    /// Resolve where a dragged tab would land given it's dropped this frame, returns `None` when the resulting drop is an invalid move.
    ///
    /// `under` is the place under the pointer, from [`Self::hover_under`].
    fn show_drag_drop_overlay(
        &mut self,
        ui: &Ui,
        state: &mut State,
        tab_viewer: &impl TabViewer<Tab = Tab>,
        under: &HoverData,
    ) -> Option<TabDestination> {
        let drag_state = state.dnd.as_mut().unwrap();
        let style = self.style.as_ref().unwrap();

        let deserted_node = {
            match (
                drag_state.drag.src.node_address(),
                drag_state.hover.dst.node_address(),
            ) {
                ((src_surf, Some(src_node)), (dst_surf, Some(dst_node))) => {
                    src_surf == dst_surf
                        && src_node == dst_node
                        && self.dock_state[src_surf][src_node].tabs_count() == 1
                }
                _ => false,
            }
        };

        // Not all scenarios can house all splits.
        let restricted_splits = if drag_state.hover.dst.is_surface() || deserted_node {
            AllowedSplits::None
        } else {
            AllowedSplits::All
        };
        let allowed_splits = self.allowed_splits & restricted_splits;

        let (source, allowed_in_window) = match drag_state.drag.src {
            TreeComponent::Tab(path) => {
                let Node::Leaf(leaf) = &mut self.dock_state[path.node_path()] else {
                    unreachable!("tab drags can only come from leaf nodes")
                };
                (
                    path,
                    tab_viewer.allowed_in_windows(&mut leaf.tabs[path.tab.0]),
                )
            }
            _ => todo!("collections of tabs, like nodes or surfaces, can't be dragged! (yet)"),
        };

        if let Some(pointer) = state.last_hover_pos {
            drag_state.pointer = pointer;
        }

        // The tab viewer's answer decides both the highlight and the drop.
        let dock_state: &DockState<Tab> = self.dock_state;
        let allowed = |destination: &TabDestination, region: MoveRegion| {
            tab_viewer.allowed_move(
                dock_state,
                &TabMove {
                    source,
                    destination: *destination,
                    region,
                },
            )
        };

        // The place under the pointer decides first: the overlay may still
        // hold an earlier target, so a refused place under the pointer wins
        // over it, and over the window fallback. On a release nothing is
        // held, and the hover is that place.
        let deserted = matches!(under.dst, TreeComponent::Node(path)
            if path == source.node_path() && self.dock_state[path].tabs_count() == 1);
        let under_splits = if deserted {
            AllowedSplits::None
        } else {
            self.allowed_splits
        };
        if hover_refused(under, under_splits, &allowed) {
            drag_state.release_hold();
            return None;
        }

        let window_bounds = self.window_bounds.unwrap();
        match (style.overlay.overlay_type, drag_state.is_on_title_bar()) {
            (OverlayType::HighlightedAreas, _) | (_, true) => drag_state.resolve_traditional(
                ui,
                style,
                allowed_splits,
                allowed_in_window,
                window_bounds,
                &allowed,
            ),
            (OverlayType::Widgets, false) => drag_state.resolve_icon_based(
                ui,
                style,
                allowed_splits,
                allowed_in_window,
                window_bounds,
                &allowed,
            ),
        }
    }

    /// What is under `pos`, topmost first: the floating window there, else
    /// the main surface. A window that refuses the dragged tab (`windows`
    /// is false), a minimised one and a window's frame take nothing, and
    /// hide what is behind them. In a surface, the place is its leaf under
    /// `pos`; in a leaf's tab bar, the tab title under `pos`, found among
    /// `tab_rects`, or else the bar itself. An empty main surface is a
    /// place within `empty_main`, its drawn bounds.
    fn hover_at(
        &self,
        ctx: &Context,
        pos: Pos2,
        tab_rects: &[(TabPath, Rect)],
        empty_main: Option<Rect>,
        windows: bool,
    ) -> Under {
        let layer = ctx.layer_id_at(pos).map(|layer| layer.id);
        let window = self
            .dock_state
            .valid_surface_indices()
            .iter()
            .copied()
            .find(|surface| !surface.is_main() && Some(window_id(*surface)) == layer);
        let surface = match window {
            Some(surface) => {
                let minimized = matches!(
                    self.dock_state.get_surface(surface),
                    Some(crate::Surface::Window(_, window)) if window.is_minimized()
                );
                if !windows || minimized {
                    return Under::Shut;
                }
                surface
            }
            None => SurfaceIndex::main(),
        };
        if self.dock_state[surface].is_empty() {
            return match empty_main {
                Some(rect) if surface.is_main() && rect.contains(pos) => Under::Place(HoverData {
                    rect,
                    dst: TreeComponent::Surface(surface),
                    tab: None,
                }),
                _ => Under::Outside,
            };
        }
        let Some(style) = self.style.as_ref() else {
            return Under::Outside;
        };
        let bar = style.tab_bar.height;
        let place = self.dock_state[surface]
            .breadth_first_index_iter()
            .find_map(|node| {
                let rect = match &self.dock_state[surface][node] {
                    Node::Leaf(leaf) => leaf.rect,
                    _ => return None,
                };
                rect.contains(pos).then(|| {
                    let path = NodePath { surface, node };
                    let tabbar = Rect::from_min_size(rect.min, Vec2::new(rect.width(), bar));
                    if !tabbar.contains(pos) {
                        return HoverData {
                            rect,
                            dst: TreeComponent::Node(path),
                            tab: None,
                        };
                    }
                    match tab_rects
                        .iter()
                        .find(|(tab, title)| tab.node_path() == path && title.contains(pos))
                    {
                        Some(&(tab, title)) => HoverData {
                            rect,
                            dst: TreeComponent::Tab(tab),
                            tab: Some(title),
                        },
                        None => HoverData {
                            rect,
                            dst: TreeComponent::Node(path),
                            tab: Some(tabbar),
                        },
                    }
                })
            });
        match (place, window) {
            (Some(hover), _) => Under::Place(hover),
            (None, Some(_)) => Under::Shut,
            (None, None) => Under::Outside,
        }
    }

    /// Show a single surface of a [`DockState`].
    fn show_surface_inside(
        &mut self,
        surf_index: SurfaceIndex,
        ui: &mut Ui,
        tab_viewer: &mut impl TabViewer<Tab = Tab>,
        state: &mut State,
        fade_style: Option<(&Style, f32, SurfaceIndex)>,
    ) {
        if surf_index.is_main() {
            self.show_root_surface_inside(ui, tab_viewer, state);
        } else {
            self.show_window_surface(ui, surf_index, tab_viewer, state, fade_style);
        }
    }

    /// Draws the surface's tree in a scope of the tree's shape: its leaves'
    /// indices, which no two ways of splitting share. A move can give a leaf
    /// or a splitter another node and leave it in its place on screen. egui
    /// then sees another layout there, with another parent, not a widget
    /// whose id is not stable. The shape is the one that is drawn: a drop is
    /// taken before this.
    ///
    /// The scope around it is the same whatever the tree. It has the same
    /// rect, so egui does not take the scope of the shape itself for a
    /// widget whose id changed.
    fn render_nodes(
        &mut self,
        ui: &mut Ui,
        tab_viewer: &mut impl TabViewer<Tab = Tab>,
        state: &mut State,
        surf_index: SurfaceIndex,
        fade_style: Option<(&Style, f32)>,
    ) {
        let shape: Vec<usize> = self.dock_state[surf_index]
            .iter()
            .enumerate()
            .filter(|(_, node)| node.is_leaf())
            .map(|(index, _)| index)
            .collect();
        ui.push_id("nodes", |ui| {
            ui.push_id(shape, |ui| {
                self.render_nodes_inside(ui, tab_viewer, state, surf_index, fade_style);
            });
        });
    }

    fn render_nodes_inside(
        &mut self,
        ui: &mut Ui,
        tab_viewer: &mut impl TabViewer<Tab = Tab>,
        state: &mut State,
        surf_index: SurfaceIndex,
        fade_style: Option<(&Style, f32)>,
    ) {
        // First compute all rect sizes in the node graph.
        let max_rect = self.allocate_area_for_root_node(ui, surf_index);
        for node_index in self.dock_state[surf_index].breadth_first_index_iter() {
            let path = NodePath {
                surface: surf_index,
                node: node_index,
            };
            if self.dock_state[path].is_parent() {
                self.compute_rect_sizes(ui, path, max_rect);
            }
        }

        // Then, draw the bodies of each leaves.
        for node_index in self.dock_state[surf_index].breadth_first_index_iter() {
            let path = NodePath {
                surface: surf_index,
                node: node_index,
            };
            if self.dock_state[path].is_leaf() {
                self.show_leaf(ui, state, path, tab_viewer, fade_style);
            }
        }

        // Finally, draw separators so that their "interaction zone" is above
        // bodies (see `SeparatorStyle::extra_interact_width`).
        let fade_style = fade_style.map(|(style, _)| style);
        for node_index in self.dock_state[surf_index].breadth_first_index_iter() {
            let path = NodePath {
                surface: surf_index,
                node: node_index,
            };
            if self.dock_state[surf_index][node_index].is_parent() {
                self.show_separator(ui, path, fade_style);
            }
        }
    }

    fn allocate_area_for_root_node(&mut self, ui: &mut Ui, surface: SurfaceIndex) -> Rect {
        let style = self.style.as_ref().unwrap();
        let mut rect = ui.available_rect_before_wrap();

        if let Some(margin) = style.dock_area_padding {
            rect.min += margin.left_top();
            rect.max -= margin.right_bottom();
        }

        ui.painter().rect_stroke(
            rect,
            style.main_surface_border_rounding,
            style.main_surface_border_stroke,
            StrokeKind::Inside,
        );
        if surface == SurfaceIndex::main() {
            rect = rect.expand(-style.main_surface_border_stroke.width / 2.0);
        }
        ui.allocate_rect(rect, Sense::hover());

        if self.dock_state[surface].is_empty() {
            return rect;
        }
        self.dock_state[surface][NodeIndex::root()].set_rect(rect);
        rect
    }

    fn compute_rect_sizes(&mut self, ui: &Ui, path: NodePath, max_rect: Rect) {
        assert!(self.dock_state[path].is_parent());

        let style = self.style.as_ref().unwrap();
        let pixels_per_point = ui.ctx().pixels_per_point();

        let left_collapsed_count = self.dock_state[path.left_node()].collapsed_leaf_count();
        let right_collapsed_count = self.dock_state[path.right_node()].collapsed_leaf_count();
        let left_collapsed = self.dock_state[path.left_node()].is_collapsed();
        let right_collapsed = self.dock_state[path.right_node()].is_collapsed();

        if (left_collapsed || right_collapsed)
            && let Node::Vertical(split) = &mut self.dock_state[path.surface][path.node]
        {
            let rect = split.rect();
            debug_assert!(!rect.any_nan() && rect.is_finite());
            let rect = expand_to_pixel(rect, pixels_per_point);

            if left_collapsed {
                // EITHER only left collapsed OR left and right both collapsed
                let border_y = rect.min.y + (left_collapsed_count as f32) * style.tab_bar.height;
                let left_separator_border = map_to_pixel(
                    border_y - style.separator.width * 0.5,
                    pixels_per_point,
                    f32::round,
                );
                let right_separator_border = map_to_pixel(
                    border_y + style.separator.width * 0.5,
                    pixels_per_point,
                    f32::round,
                );
                let left = rect
                    .intersect(Rect::everything_above(left_separator_border))
                    .intersect(max_rect);
                let right = rect
                    .intersect(Rect::everything_below(right_separator_border))
                    .intersect(max_rect);
                self.dock_state[path.left_node()].set_rect(left);
                self.dock_state[path.right_node()].set_rect(right);
            } else {
                // Only right collapsed
                let border_y = rect.max.y - (right_collapsed_count as f32) * style.tab_bar.height;
                let left_separator_border = map_to_pixel(
                    border_y - style.separator.width * 0.5,
                    pixels_per_point,
                    f32::round,
                );
                let right_separator_border = map_to_pixel(
                    border_y + style.separator.width * 0.5,
                    pixels_per_point,
                    f32::round,
                );
                let left = rect
                    .intersect(Rect::everything_above(left_separator_border))
                    .intersect(max_rect);
                let right = rect
                    .intersect(Rect::everything_below(right_separator_border))
                    .intersect(max_rect);
                self.dock_state[path.left_node()].set_rect(left);
                self.dock_state[path.right_node()].set_rect(right);
            }
            return;
        }

        duplicate! {
            [
                orientation   dim_point  dim_size  left_of    right_of;
                [Horizontal]  [x]        [width]   [left_of]  [right_of];
                [Vertical]    [y]        [height]  [above]    [below];
            ]
            if let Node::orientation(split) = &mut self.dock_state[path.surface][path.node] {
                let rect = split.rect;
                debug_assert!(!rect.any_nan() && rect.is_finite());
                let rect = expand_to_pixel(rect, pixels_per_point);

                let dim_size = rect.dim_size();
                let midpoint = if dim_size > 0.0 {
                    rect.min.dim_point + dim_size * split.fraction
                } else {
                    rect.min.dim_point
                };

                let left_separator_border = map_to_pixel(
                    midpoint - style.separator.width * 0.5,
                    pixels_per_point,
                    f32::round
                );
                let right_separator_border = map_to_pixel(
                    midpoint + style.separator.width * 0.5,
                    pixels_per_point,
                    f32::round
                );

                paste! {
                    let left = rect.intersect(Rect::[<everything_ left_of>](left_separator_border)).intersect(max_rect);
                    let right = rect.intersect(Rect::[<everything_ right_of>](right_separator_border)).intersect(max_rect);
                }

                self.dock_state[path.left_node()].set_rect(left);
                self.dock_state[path.right_node()].set_rect(right);
            }
        }
    }

    fn show_separator(&mut self, ui: &mut Ui, path: NodePath, fade_style: Option<&Style>) {
        assert!(self.dock_state[path.surface][path.node].is_parent());

        // If either of the children is collapsed, we don't want the user to interact with the separator
        if (self.dock_state[path.left_node()].is_collapsed()
            || self.dock_state[path.right_node()].is_collapsed())
            && self.dock_state[path.surface][path.node].is_vertical()
        {
            return;
        }

        let style = fade_style.unwrap_or_else(|| self.style.as_ref().unwrap());
        let pixels_per_point = ui.ctx().pixels_per_point();
        let id = node_id(self.id, path, "separator");

        duplicate! {
            [
                orientation   dim_point  dim_size;
                [Horizontal]  [x]        [width];
                [Vertical]    [y]        [height];
            ]
            if let Node::orientation(split) = &mut self.dock_state[path.surface][path.node] {
                let rect = split.rect;
                let mut separator = rect;

                let midpoint = rect.min.dim_point + rect.dim_size() * split.fraction;
                separator.min.dim_point = midpoint - style.separator.width * 0.5;
                separator.max.dim_point = midpoint + style.separator.width * 0.5;

                let mut expand = Vec2::ZERO;
                expand.dim_point += style.separator.extra_interact_width / 2.0;
                let interact_rect = separator.expand2(expand);

                let response = ui.interact(interact_rect, id, Sense::click_and_drag())
                    .on_hover_and_drag_cursor(paste!{ CursorIcon::[<Resize orientation>]});

                let should_respond_to_arrow_keys = ui.input(|i| i.modifiers.command || i.modifiers.shift);

                if response.has_focus() {
                    // Prevent the default behaviour of removing focus from the separators when the
                    // arrow keys are pressed
                    ui.memory_mut(|m| m.set_focus_lock_filter(response.id, EventFilter {
                        horizontal_arrows: should_respond_to_arrow_keys,
                        vertical_arrows: should_respond_to_arrow_keys,
                        tab: false,
                        escape: false
                    }));
                }

                let arrow_key_offset = if response.has_focus() && should_respond_to_arrow_keys {
                    if ui.input(|i| i.key_pressed(Key::ArrowUp)) {
                        Some(egui::vec2(0., -16.))
                    } else if ui.input(|i| i.key_pressed(Key::ArrowDown)) {
                        Some(egui::vec2(0., 16.))
                    } else if ui.input(|i| i.key_pressed(Key::ArrowLeft)) {
                        Some(egui::vec2(-16., 0.))
                    } else if ui.input(|i| i.key_pressed(Key::ArrowRight)) {
                        Some(egui::vec2(16., 0.))
                    } else {
                        None
                    }
                } else {
                    None
                };

                let midpoint = rect.min.dim_point + rect.dim_size() * split.fraction;
                separator.min.dim_point = map_to_pixel(
                    midpoint - style.separator.width * 0.5,
                    pixels_per_point,
                    f32::round,
                );
                separator.max.dim_point = map_to_pixel(
                    midpoint + style.separator.width * 0.5,
                    pixels_per_point,
                    f32::round,
                );

                let color = if response.dragged() {
                    style.separator.color_dragged
                } else if response.hovered() || response.has_focus() {
                    style.separator.color_hovered
                } else {
                    style.separator.color_idle
                };

                ui.painter().rect_filled(separator, CornerRadius::ZERO, color);

                // Update 'fraction' interaction after drawing separator,
                // otherwise it may overlap on other separator / bodies when
                // shrunk fast.
                let range = rect.max.dim_point - rect.min.dim_point;
                if range > 0.0 {
                    let min = (style.separator.extra / range).min(1.0);
                    let max = 1.0 - min;
                    let (min, max) = (min.min(max), max.max(min));
                    let delta = arrow_key_offset.unwrap_or(response.drag_delta()).dim_point;
                    split.fraction = (split.fraction + delta / range).clamp(min, max);
                }

                if response.double_clicked() {
                    split.fraction = 0.5;
                }
            }
        }
    }
}
