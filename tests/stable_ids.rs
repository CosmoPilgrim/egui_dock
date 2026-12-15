//! The dock's own widgets keep their ids while the layout stays, and a move
//! looks to egui like another layout, never like a widget whose id is not
//! stable.
//!
//! In a debug build egui compares each pass with the one before it. A rect
//! that has another widget id now, with the same parent, is outlined in red
//! and logged as "changed id between passes". The dock is driven here
//! through real frames, and every pass is counted, the ones egui discards
//! too.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use egui::{
    Color32, Context, Event, FullOutput, Modifiers, Plugin, PointerButton, Pos2, RawInput, Rect,
    Sense, Shape, Ui, WidgetText, epaint::ClippedShape, pos2, vec2,
};
use egui_dock::{
    DockArea, DockState, Node, NodeIndex, NodePath, Split, Style, SurfaceIndex, TabMove, TabPath,
    TabViewer,
};

const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1280.0, 800.0));

/// Counts the rects egui outlines as having changed their id, in every pass.
struct Flags(Arc<AtomicUsize>);

impl Plugin for Flags {
    fn debug_name(&self) -> &'static str {
        "id change flags"
    }

    fn output_hook(&mut self, _ctx: &Context, output: &mut FullOutput) {
        let flags = output
            .shapes
            .iter()
            .filter(|clipped| {
                matches!(&clipped.shape, Shape::Rect(rect)
                    if rect.stroke.color == Color32::RED && rect.stroke.width == 2.0)
            })
            .count();
        self.0.fetch_add(flags, Ordering::Relaxed);
    }
}

struct Viewer {
    /// A refused move leaves the dock as it was.
    allow: bool,
}

impl TabViewer for Viewer {
    type Tab = &'static str;

    fn title(&mut self, tab: &mut Self::Tab) -> WidgetText {
        (*tab).into()
    }

    fn id(&mut self, tab: &mut Self::Tab) -> egui::Id {
        egui::Id::new(*tab)
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut Self::Tab) {
        let _ = ui.button(*tab);
    }

    fn allowed_move(&self, _dock: &DockState<Self::Tab>, _tab_move: &TabMove) -> bool {
        self.allow
    }
}

/// Where a tab is dropped.
#[derive(Clone, Copy, Debug)]
enum Drop {
    /// The centre drop button of a leaf.
    Centre,
    /// A leaf's drop button for that side.
    Side(Split),
    /// The empty end of a leaf's tab bar.
    Bar,
    /// The title of a leaf's first tab.
    Title,
}

const DROPS: [Drop; 7] = [
    Drop::Centre,
    Drop::Side(Split::Left),
    Drop::Side(Split::Right),
    Drop::Side(Split::Above),
    Drop::Side(Split::Below),
    Drop::Bar,
    Drop::Title,
];

struct Harness {
    ctx: Context,
    time: f64,
    state: DockState<&'static str>,
    style: Style,
    viewer: Viewer,
    flags: Arc<AtomicUsize>,
    /// What the last frame drew.
    drawn: Vec<ClippedShape>,
}

impl Harness {
    /// `state`, drawn until it is at rest.
    fn new(state: DockState<&'static str>) -> Self {
        let ctx = Context::default();
        let flags = Arc::new(AtomicUsize::new(0));
        ctx.add_plugin(Flags(flags.clone()));
        let style = Style::from_egui(&ctx.global_style());
        let mut harness = Self {
            ctx,
            time: 0.0,
            state,
            style,
            viewer: Viewer { allow: true },
            flags,
            drawn: Vec::new(),
        };
        for _ in 0..4 {
            harness.frame(vec![]);
        }
        harness.take_flags();
        harness
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.time += 0.1;
        let input = RawInput {
            screen_rect: Some(SCREEN),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let (state, style, viewer) = (&mut self.state, &self.style, &mut self.viewer);
        let output = self.ctx.run_ui(input, |ui| {
            // Above the dock, so the dock is not all of the `Ui` it is in:
            // egui flags nothing at a rect where one id has stayed.
            ui.label("above");
            DockArea::new(state)
                .style(style.clone())
                .show_inside(ui, viewer);
            // What follows the dock in the same `Ui`, named by egui itself.
            ui.interact(
                Rect::from_min_size(pos2(3.0, 3.0), vec2(7.0, 5.0)),
                ui.next_auto_id(),
                Sense::hover(),
            );
        });
        self.drawn = output.shapes;
    }

    /// The flags since the last call.
    fn take_flags(&self) -> usize {
        self.flags.swap(0, Ordering::Relaxed)
    }

    fn find(&self, tab: &'static str) -> TabPath {
        self.state.find_tab(&tab).expect("in the dock")
    }

    fn rect(&self, leaf: NodePath) -> Rect {
        self.state[leaf].rect().expect("drawn")
    }

    /// The middle of the title of `tab`: its text in its leaf's tab bar, as
    /// the last frame drew it.
    fn title(&self, tab: &'static str) -> Pos2 {
        let leaf = self.rect(self.find(tab).node_path());
        let bar = leaf.with_max_y(leaf.min.y + self.style.tab_bar.height);
        self.drawn
            .iter()
            .find_map(|clipped| match &clipped.shape {
                Shape::Text(text) if text.galley.text() == tab => {
                    let at = text.galley.rect.translate(text.pos.to_vec2()).center();
                    bar.contains(at).then_some(at)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{tab}'s title is drawn"))
    }

    fn place(&self, leaf: NodePath, drop: Drop) -> Pos2 {
        let rect = self.rect(leaf);
        let side = match drop {
            Drop::Centre => vec2(0.0, 0.0),
            Drop::Side(Split::Left) => vec2(-1.0, 0.0),
            Drop::Side(Split::Right) => vec2(1.0, 0.0),
            Drop::Side(Split::Above) => vec2(0.0, -1.0),
            Drop::Side(Split::Below) => vec2(0.0, 1.0),
            Drop::Bar => {
                return pos2(
                    rect.max.x - 60.0,
                    rect.min.y + self.style.tab_bar.height / 2.0,
                );
            }
            Drop::Title => return self.title(self.state[leaf].tabs().expect("a leaf")[0]),
        };
        let overlay = &self.style.overlay;
        let spacing = overlay.button_spacing;
        let inner = rect.shrink(spacing);
        let button = ((inner.width() - 2.0 * spacing) / 3.0)
            .min((inner.height() - 2.0 * spacing) / 3.0)
            .min(overlay.max_button_size);
        inner.center() + side * (button + spacing)
    }

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    /// Drags `tab` by its title to `to`, releases it there, and draws the
    /// frames after.
    fn drag(&mut self, tab: &'static str, to: Pos2) {
        let from = self.title(tab);
        self.frame(vec![Event::PointerMoved(from)]);
        self.frame(vec![Self::button(from, true)]);
        for t in [0.3, 0.7, 1.0, 1.0] {
            self.frame(vec![Event::PointerMoved(from.lerp(to, t))]);
        }
        assert!(self.ctx.dragged_id().is_some(), "{tab} is held");
        self.frame(vec![Self::button(to, false)]);
        for _ in 0..3 {
            self.frame(vec![]);
        }
    }

    /// Every leaf with its tabs, surface by surface.
    fn layout(&self) -> Vec<(NodePath, Vec<&'static str>)> {
        self.state
            .iter_leaves()
            .map(|(path, leaf)| (path, leaf.tabs().to_vec()))
            .collect()
    }
}

/// An editor's dock: a view in the middle, a panel on each side and three
/// in one leaf below.
fn editor() -> DockState<&'static str> {
    let mut state = DockState::new(vec!["View"]);
    let tree = state.main_surface_mut();
    let [view, _] = tree.split_below(NodeIndex::root(), 0.7, vec!["Assets", "Console", "History"]);
    let [view, _] = tree.split_right(view, 0.75, vec!["Inspector"]);
    tree.split_left(view, 0.25, vec!["Hierarchy"]);
    state
}

/// The same, with a window of three leaves over the view.
fn editor_with_window() -> DockState<&'static str> {
    let mut state = editor();
    let surface = state.add_window(vec!["Middle"]);
    let window = state.get_window_state_mut(surface).expect("a window");
    window.set_position(pos2(300.0, 60.0));
    window.set_size(vec2(640.0, 420.0));
    let tree = state
        .get_surface_mut(surface)
        .and_then(|surface| surface.node_tree_mut())
        .expect("a window's tree");
    let [middle, _] = tree.split_right(NodeIndex::root(), 0.7, vec!["Right", "Other"]);
    tree.split_left(middle, 0.4, vec!["Left"]);
    state
}

/// The leaves of `state`, by path.
fn leaves(state: &DockState<&'static str>) -> Vec<NodePath> {
    state.iter_leaves().map(|(path, _)| path).collect()
}

/// Drops every tab of `state` on every place of every leaf, each from the
/// layout at rest. Returns what was flagged.
fn drop_everywhere(
    state: fn() -> DockState<&'static str>,
    allow: bool,
) -> Vec<(&'static str, NodePath, Drop, usize)> {
    let tabs: Vec<&'static str> = state().iter_all_tabs().map(|(_, tab)| *tab).collect();
    let mut flagged = Vec::new();
    let mut moved = 0;
    for tab in tabs {
        for leaf in leaves(&state()) {
            for drop in DROPS {
                let mut harness = Harness::new(state());
                harness.viewer.allow = allow;
                let before = harness.layout();
                let to = harness.place(leaf, drop);
                if harness.title(tab).distance(to) < 8.0 {
                    continue; // its own title: a click, not a drag
                }
                harness.drag(tab, to);
                moved += usize::from(harness.layout() != before);
                let flags = harness.take_flags();
                if flags > 0 {
                    flagged.push((tab, leaf, drop, flags));
                }
            }
        }
    }
    assert_eq!(moved > 0, allow, "{moved} moves were taken");
    flagged
}

#[test]
fn a_widget_that_changes_its_id_is_counted() {
    // The control: without it, an egui that flags nothing passes every test
    // below.
    let flags = Arc::new(AtomicUsize::new(0));
    let ctx = Context::default();
    ctx.add_plugin(Flags(flags.clone()));
    for id in ["one", "another"] {
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            let rect = Rect::from_min_size(pos2(3.0, 3.0), vec2(7.0, 5.0));
            ui.interact(rect, egui::Id::new(id), Sense::hover());
        });
    }
    assert_eq!(flags.load(Ordering::Relaxed), 1);
}

#[test]
fn a_drop_anywhere_flags_no_widget() {
    let flagged = drop_everywhere(editor, true);
    assert!(flagged.is_empty(), "{}: {flagged:#?}", flagged.len());
}

#[test]
fn a_drop_in_or_out_of_a_divided_window_flags_no_widget() {
    let flagged = drop_everywhere(editor_with_window, true);
    assert!(flagged.is_empty(), "{}: {flagged:#?}", flagged.len());
}

#[test]
fn a_refused_drop_flags_no_widget() {
    let flagged = drop_everywhere(editor_with_window, false);
    assert!(flagged.is_empty(), "{}: {flagged:#?}", flagged.len());
}

#[test]
fn a_tab_taken_out_between_frames_flags_no_widget() {
    // What a tab's menu and an application do to the tree: the frame after
    // draws the changed layout.
    let tabs: Vec<&'static str> = editor_with_window()
        .iter_all_tabs()
        .map(|(_, tab)| *tab)
        .collect();
    let mut flagged = Vec::new();
    for tab in tabs {
        for eject in [true, false] {
            let mut harness = Harness::new(editor_with_window());
            let path = harness.find(tab);
            if eject {
                let rect = Rect::from_min_size(pos2(420.0, 120.0), vec2(260.0, 200.0));
                harness.state.detach_tab(path, rect);
            } else {
                harness.state.remove_tab(path);
            }
            for _ in 0..4 {
                harness.frame(vec![]);
            }
            let flags = harness.take_flags();
            if flags > 0 {
                flagged.push((tab, eject, flags));
            }
        }
    }
    assert!(flagged.is_empty(), "{flagged:#?}");
}

#[test]
fn a_leaf_that_keeps_its_place_at_another_node_is_not_flagged() {
    // An application may hold a column at its size. Taking a panel out
    // moves the column to another node then, and its leaf and its splitter
    // stay where they were on screen.
    let parent = |harness: &Harness, tab| {
        let path = harness.find(tab);
        NodePath {
            surface: path.surface,
            node: path.node.parent().expect("split off"),
        }
    };
    let hold = |harness: &mut Harness, tab, room: f32| {
        let split = parent(harness, tab);
        match &mut harness.state[split] {
            Node::Horizontal(split) => split.fraction = 200.0 / room,
            _ => panic!("a side by side split"),
        }
        harness.frame(vec![]);
    };
    for (gone, kept) in [("Inspector", "Hierarchy"), ("Right", "Left")] {
        let mut harness = Harness::new(editor_with_window());
        if gone == "Right" {
            let other = harness.find("Other");
            harness.state.remove_tab(other);
        }
        let room = harness.rect(parent(&harness, kept)).width();
        hold(&mut harness, kept, room);
        harness.frame(vec![]);
        harness.take_flags();
        let before = harness.find(kept).node_path();
        let rect = harness.rect(before);

        let room = harness.rect(parent(&harness, gone)).width();
        let path = harness.find(gone);
        harness.state.remove_tab(path);
        hold(&mut harness, kept, room);
        let after = harness.find(kept).node_path();
        assert_ne!(after, before, "{kept} is at another node");
        assert_eq!(harness.rect(after), rect, "{kept} has stayed");
        assert_eq!(harness.take_flags(), 0, "{gone} is taken out");
    }
}

#[test]
fn a_leaf_with_no_room_flags_none_of_the_others() {
    // A leaf with no width or height is not drawn.
    let mut harness = Harness::new(editor());
    let inspector = harness.find("Inspector").node;
    let split = inspector.parent().expect("split off");
    for fraction in [1.0, 0.75] {
        match &mut harness.state[SurfaceIndex::main()][split] {
            Node::Horizontal(split) => split.fraction = fraction,
            _ => panic!("a side by side split"),
        }
        for _ in 0..2 {
            harness.frame(vec![]);
        }
    }
    assert_eq!(harness.take_flags(), 0);
}

#[test]
fn a_splitter_is_dragged_after_a_move() {
    // A splitter's id is its node's, so it is held through a drag wherever
    // the node came from.
    let mut harness = Harness::new(editor());
    let below = harness.find("Assets").node_path();
    let to = harness.place(below, Drop::Side(Split::Left));
    harness.drag("Console", to);
    let console = harness.rect(harness.find("Console").node_path());
    let from = pos2(console.max.x, console.center().y);
    harness.frame(vec![Event::PointerMoved(from)]);
    harness.frame(vec![Harness::button(from, true)]);
    for step in 1..=4 {
        let x = from.x + 20.0 * step as f32;
        harness.frame(vec![Event::PointerMoved(pos2(x, from.y))]);
    }
    harness.frame(vec![Harness::button(from + vec2(80.0, 0.0), false)]);
    harness.frame(vec![]);
    let wider = harness.rect(harness.find("Console").node_path());
    assert!((wider.width() - console.width() - 80.0).abs() < 1.5);
    assert_eq!(harness.take_flags(), 0);
}
