//! `TabViewer::allowed_move`: a refused move is neither highlighted nor
//! taken, and a refused eject hides its button.
//!
//! The dock is driven through real frames with simulated pointer input:
//! two leaves side by side, "A" on the left and "B" on the right, on an
//! 800 × 600 screen.

use std::cell::RefCell;

use egui::{
    Color32, Context, Event, FullOutput, Modifiers, Order, PointerButton, Pos2, RawInput, Rect,
    Shape, Ui, WidgetText, epaint::ClippedShape, pos2, vec2,
};
use egui_dock::{
    DockArea, DockState, MoveRegion, NodeIndex, OverlayType, Split, Style, SurfaceIndex,
    TabDestination, TabInsert, TabMove, TabPath, TabViewer,
};

const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(800.0, 600.0));

/// Unique colours, so the overlay's shapes can be told from the rest.
const SELECTION: Color32 = Color32::from_rgb(10, 20, 30);
const LEAF_HIGHLIGHT: Color32 = Color32::from_rgb(40, 50, 60);
const BUTTON: Color32 = Color32::from_rgb(70, 80, 90);

/// Seconds per simulated frame.
const FRAME: f64 = 0.1;

type Policy = Box<dyn Fn(&DockState<String>, &TabMove) -> bool>;

struct Viewer {
    policy: Policy,
    asked: RefCell<Vec<TabMove>>,
    /// Tabs that may not float in a window.
    grounded: Vec<String>,
}

impl TabViewer for Viewer {
    type Tab = String;

    fn title(&mut self, tab: &mut String) -> WidgetText {
        tab.as_str().into()
    }

    fn id(&mut self, tab: &mut String) -> egui::Id {
        egui::Id::new(tab.as_str())
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut String) {
        ui.label(tab.as_str());
    }

    fn allowed_in_windows(&self, tab: &mut String) -> bool {
        !self.grounded.contains(tab)
    }

    fn allowed_move(&self, dock_state: &DockState<String>, tab_move: &TabMove) -> bool {
        self.asked.borrow_mut().push(*tab_move);
        (self.policy)(dock_state, tab_move)
    }
}

struct Harness {
    ctx: Context,
    /// Seconds; each frame takes [`FRAME`], so the overlay's hold
    /// (`OverlayFeel::max_preference_time`, 0.3 s) lapses as it would.
    time: f64,
    state: DockState<String>,
    style: Style,
    viewer: Viewer,
}

impl Harness {
    fn new(overlay: OverlayType, policy: Policy) -> Self {
        let mut state = DockState::new(vec!["A".to_owned()]);
        state
            .main_surface_mut()
            .split_right(NodeIndex::root(), 0.5, vec!["B".to_owned()]);
        let ctx = Context::default();
        let mut style = Style::from_egui(&ctx.global_style());
        style.overlay.overlay_type = overlay;
        style.overlay.selection_color = SELECTION;
        style.overlay.hovered_leaf_highlight.color = LEAF_HIGHLIGHT;
        style.overlay.button_color = BUTTON;
        Self {
            ctx,
            time: 0.0,
            state,
            style,
            viewer: Viewer {
                policy,
                asked: RefCell::new(Vec::new()),
                grounded: Vec::new(),
            },
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        self.frame_dt(events, FRAME)
    }

    /// One frame of `dt` seconds.
    fn frame_dt(&mut self, events: Vec<Event>, dt: f64) -> FullOutput {
        self.time += dt;
        let input = RawInput {
            screen_rect: Some(SCREEN),
            time: Some(self.time),
            predicted_dt: dt as f32,
            events,
            ..Default::default()
        };
        let (state, style, viewer) = (&mut self.state, &self.style, &mut self.viewer);
        self.ctx.run_ui(input, |ui| {
            DockArea::new(state)
                .style(style.clone())
                .show_inside(ui, viewer);
        })
    }

    /// Presses on tab "A", drags it to `to` and holds it there; releases
    /// it when `release` is true. Returns the last frame while held.
    fn drag_a_to(&mut self, to: Pos2, release: bool) -> FullOutput {
        self.drag("A", to, release)
    }

    /// Presses on `tab`'s title, drags it to `to` and holds it there;
    /// releases it when `release` is true. Returns the last frame while
    /// held.
    fn drag(&mut self, tab: &str, to: Pos2, release: bool) -> FullOutput {
        let from = self.title(tab);
        self.frame(vec![
            Event::PointerMoved(from),
            Event::PointerButton {
                pos: from,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ]);
        let steps = 12;
        for step in 1..=steps {
            let t = step as f32 / steps as f32;
            self.frame(vec![Event::PointerMoved(from.lerp(to, t))]);
        }
        // A few frames at rest: hover data travels one frame behind.
        let mut last = self.frame(vec![Event::PointerMoved(to)]);
        for _ in 0..3 {
            last = self.frame(vec![]);
        }
        if release {
            self.frame(vec![Event::PointerButton {
                pos: to,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }]);
            self.frame(vec![]);
        }
        last
    }

    /// The centre of tab "A"'s title, found on screen: the text "A" in a
    /// tab bar.
    fn tab_a(&mut self) -> Pos2 {
        self.title("A")
    }

    /// The centre of a tab's title, found on screen: its text in a tab bar.
    fn title(&mut self, tab: &str) -> Pos2 {
        let output = self.frame(vec![]);
        let leaf = self.leaf_rect(tab);
        let bar = self.style.tab_bar.height;
        flatten(&output.shapes)
            .iter()
            .find_map(|shape| match shape {
                Shape::Text(text) if text.galley.text() == tab => {
                    let rect = text.galley.rect.translate(text.pos.to_vec2());
                    (leaf.contains(rect.center()) && rect.center().y < leaf.min.y + bar)
                        .then_some(rect.center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("tab {tab}'s title is drawn"))
    }

    /// In one frame: the pointer moves to `release`, the button goes up
    /// there, and the pointer moves on to `after`. Then one more frame.
    fn fast_release(&mut self, release: Pos2, after: Pos2) {
        self.frame_dt(
            vec![
                Event::PointerMoved(release),
                Event::PointerButton {
                    pos: release,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerMoved(after),
            ],
            1.0 / 60.0,
        );
        self.frame(vec![]);
    }

    /// In one frame: the pointer moves to `release` and the button goes up
    /// there; then the pointer moves to `click` and the button goes down
    /// and up again. Then one more frame.
    fn release_then_click(&mut self, release: Pos2, click: Pos2) {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame_dt(
            vec![
                Event::PointerMoved(release),
                button(release, false),
                Event::PointerMoved(click),
                button(click, true),
                button(click, false),
            ],
            1.0 / 60.0,
        );
        self.frame(vec![]);
    }

    /// Every tab's title, surface by surface, node by node, in order.
    fn order(&self) -> Vec<String> {
        self.state
            .iter_all_tabs()
            .map(|(_, tab)| tab.clone())
            .collect()
    }

    /// Splits B's leaf: B above, a new leaf "C" below.
    fn split_c_below_b(&mut self) {
        let b = self.find("B");
        self.state
            .main_surface_mut()
            .split_below(b.node, 0.5, vec!["C".to_owned()]);
    }

    /// Floats a new tab "W" in a window at `rect`.
    fn float_w(&mut self, rect: Rect) -> SurfaceIndex {
        self.float("W", rect)
    }

    /// Floats a new tab `tab` in a window at `rect`.
    fn float(&mut self, tab: &str, rect: Rect) -> SurfaceIndex {
        let surface = self.state.add_window(vec![tab.to_owned()]);
        let window = self.state.get_window_state_mut(surface).expect("a window");
        window.set_position(rect.min);
        window.set_size(rect.size());
        surface
    }

    /// Where a leaf at `rect` draws a drop button: the centre one, or the
    /// one for `split` (`OverlayType::Widgets`).
    fn drop_button(&self, rect: Rect, split: Option<Split>) -> Pos2 {
        let overlay = &self.style.overlay;
        let spacing = overlay.button_spacing;
        let inner = rect.shrink(spacing);
        let side = ((inner.width() - 2.0 * spacing) / 3.0)
            .min((inner.height() - 2.0 * spacing) / 3.0)
            .min(overlay.max_button_size);
        let step = side + spacing;
        inner.center()
            + match split {
                None => vec2(0.0, 0.0),
                Some(Split::Left) => vec2(-step, 0.0),
                Some(Split::Right) => vec2(step, 0.0),
                Some(Split::Above) => vec2(0.0, -step),
                Some(Split::Below) => vec2(0.0, step),
            }
    }

    /// A point in the empty end of a leaf's tab bar.
    fn tab_bar(&self, rect: Rect) -> Pos2 {
        pos2(
            rect.max.x - 24.0,
            rect.min.y + self.style.tab_bar.height / 2.0,
        )
    }

    /// A point in the middle of a leaf's tab bar, away from its title and
    /// from the buttons at the bar's right end: a click there hits nothing.
    fn bar_middle(&self, rect: Rect) -> Pos2 {
        pos2(
            rect.center().x,
            rect.min.y + self.style.tab_bar.height / 2.0,
        )
    }

    /// Every tab's path, for checking that nothing moved.
    fn paths(&self) -> Vec<(String, TabPath)> {
        self.state
            .iter_all_tabs()
            .map(|(path, tab)| (tab.clone(), path))
            .collect()
    }

    fn release(&mut self, at: Pos2, dt: f64) {
        self.frame_dt(
            vec![Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
            dt,
        );
    }

    fn find(&self, title: &str) -> TabPath {
        self.state
            .find_tab(&title.to_owned())
            .expect("the tab is in the dock")
    }

    fn leaf_rect(&self, title: &str) -> Rect {
        let path = self.find(title);
        self.state[path.node_path()].rect().expect("drawn once")
    }

    fn surfaces(&self) -> usize {
        self.state.iter_surfaces().count()
    }
}

fn flatten(shapes: &[ClippedShape]) -> Vec<Shape> {
    fn walk(shape: &Shape, out: &mut Vec<Shape>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
            shape => out.push(shape.clone()),
        }
    }
    let mut out = Vec::new();
    for clipped in shapes {
        walk(&clipped.shape, &mut out);
    }
    out
}

/// The rects filled with `colour`.
fn filled_rects(output: &FullOutput, colour: Color32) -> Vec<Rect> {
    flatten(&output.shapes)
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.fill == colour => Some(rect.rect),
            _ => None,
        })
        .collect()
}

/// How many rects are filled with `colour`.
fn filled(output: &FullOutput, colour: Color32) -> usize {
    flatten(&output.shapes)
        .iter()
        .filter(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == colour))
        .count()
}

fn shows_text(output: &FullOutput, text: &str) -> bool {
    flatten(&output.shapes)
        .iter()
        .any(|shape| matches!(shape, Shape::Text(t) if t.galley.text() == text))
}

fn allow_all() -> Policy {
    Box::new(|_, _| true)
}

/// Refuses every destination in the leaf that holds "B", and new windows.
fn refuse_b_and_windows() -> Policy {
    Box::new(|state, tab_move| match tab_move.destination {
        TabDestination::Node(path, _) => {
            let b = state.find_tab(&"B".to_owned()).expect("B stays");
            path != b.node_path()
        }
        TabDestination::Window(_) => false,
        TabDestination::EmptySurface(_) => true,
    })
}

/// Refuses every destination in the leaf that holds "B", from anywhere;
/// allows new windows.
fn refuse_b() -> Policy {
    Box::new(|state, tab_move| match tab_move.destination {
        TabDestination::Node(path, _) => {
            path != state
                .find_tab(&"B".to_owned())
                .expect("B stays")
                .node_path()
        }
        TabDestination::Window(_) | TabDestination::EmptySurface(_) => true,
    })
}

/// Refuses a right split of the leaf that holds "B" and new windows;
/// allows the rest.
fn refuse_b_right_split() -> Policy {
    Box::new(|state, tab_move| match tab_move.destination {
        TabDestination::Node(path, TabInsert::Split(Split::Right)) => {
            path != state
                .find_tab(&"B".to_owned())
                .expect("B stays")
                .node_path()
        }
        TabDestination::Window(_) => false,
        _ => true,
    })
}

/// Allows inserting at a tab's index and refuses appending, anywhere;
/// refuses new windows.
fn inserts_only() -> Policy {
    Box::new(|_, tab_move| {
        matches!(
            tab_move.destination,
            TabDestination::Node(_, TabInsert::Insert(_) | TabInsert::Split(_))
        )
    })
}

/// A point in B's leaf: `x` and `y` from -0.5 to 0.5 around its centre.
fn in_b(harness: &Harness, x: f32, y: f32) -> Pos2 {
    let rect = harness.leaf_rect("B");
    rect.center() + vec2(x * rect.width(), y * rect.height())
}

#[test]
fn an_allowed_split_moves_the_tab() {
    let mut harness = Harness::new(OverlayType::HighlightedAreas, allow_all());
    harness.frame(vec![]);
    let to = in_b(&harness, 0.45, 0.0);
    let before = harness.find("B").node_path();
    harness.drag_a_to(to, true);

    let asked = harness.viewer.asked.borrow();
    assert!(
        asked.iter().any(|tab_move| tab_move.destination
            == TabDestination::Node(before, TabInsert::Split(Split::Right))),
        "the viewer was asked about the split it then allowed: {asked:?}"
    );
    let (a, b) = (harness.find("A"), harness.find("B"));
    assert_ne!(a.node_path(), b.node_path(), "A has a leaf of its own");
    assert!(
        harness.leaf_rect("A").min.x >= harness.leaf_rect("B").max.x - 1.0,
        "A now stands right of B"
    );
}

#[test]
fn a_refused_split_leaves_the_tree_alone() {
    let mut harness = Harness::new(OverlayType::HighlightedAreas, refuse_b_and_windows());
    harness.frame(vec![]);
    let (a, b) = (harness.find("A"), harness.find("B"));
    let to = in_b(&harness, 0.45, 0.0);
    harness.drag_a_to(to, true);

    assert!(
        !harness.viewer.asked.borrow().is_empty(),
        "the viewer was asked"
    );
    assert_eq!((harness.find("A"), harness.find("B")), (a, b));
    assert_eq!(harness.surfaces(), 1, "no window opened instead");
}

#[test]
fn a_refused_target_is_not_highlighted() {
    for (policy, highlighted) in [(allow_all(), true), (refuse_b_and_windows(), false)] {
        let mut harness = Harness::new(OverlayType::HighlightedAreas, policy);
        harness.frame(vec![]);
        let to = in_b(&harness, 0.45, 0.0);
        let held = harness.drag_a_to(to, false);
        assert_eq!(
            filled(&held, LEAF_HIGHLIGHT) > 0,
            highlighted,
            "the leaf's highlight"
        );
        assert_eq!(filled(&held, SELECTION) > 0, highlighted, "the drop rect");
    }
}

#[test]
fn a_refused_tab_bar_is_not_highlighted() {
    for (policy, moved) in [(allow_all(), true), (refuse_b_and_windows(), false)] {
        let mut harness = Harness::new(OverlayType::HighlightedAreas, policy);
        harness.frame(vec![]);
        let rect = harness.leaf_rect("B");
        let to = pos2(
            rect.center().x,
            rect.min.y + harness.style.tab_bar.height / 2.0,
        );
        let held = harness.drag_a_to(to, false);
        assert_eq!(
            filled(&held, SELECTION) > 0,
            moved,
            "the tab bar's drop rect"
        );

        let b = harness.find("B");
        harness.frame(vec![Event::PointerButton {
            pos: to,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }]);
        harness.frame(vec![]);
        assert_eq!(
            harness.find("A").node_path() == harness.find("B").node_path(),
            moved,
            "A joined B's tab bar"
        );
        if !moved {
            assert_eq!(harness.find("B"), b);
        }
    }
}

#[test]
fn a_refused_window_is_not_opened() {
    // Highlighted areas: between the centre and the edges the pointer asks
    // for a window. Buttons: anywhere off a button does.
    for (overlay, x, y) in [
        (OverlayType::HighlightedAreas, 0.2, 0.0),
        (OverlayType::Widgets, 0.3, 0.3),
    ] {
        for refuse in [false, true] {
            let policy: Policy =
                Box::new(move |_, tab_move| !(refuse && tab_move.destination.is_window()));
            let mut harness = Harness::new(overlay, policy);
            harness.frame(vec![]);
            let to = in_b(&harness, x, y);
            let held = harness.drag_a_to(to, true);

            assert!(
                harness
                    .viewer
                    .asked
                    .borrow()
                    .iter()
                    .any(|tab_move| tab_move.destination.is_window()),
                "{overlay:?}: the viewer was asked about the window"
            );
            if overlay == OverlayType::HighlightedAreas {
                assert_eq!(
                    filled(&held, LEAF_HIGHLIGHT) > 0,
                    !refuse,
                    "{overlay:?}: the leaf's highlight"
                );
            }
            assert_eq!(
                harness.surfaces(),
                if refuse { 1 } else { 2 },
                "{overlay:?}, refused {refuse}: a window opened only when allowed"
            );
        }
    }
}

#[test]
fn a_leaf_that_refuses_everything_floats_nothing() {
    // B refuses every destination in its body, and windows are allowed: a
    // drop over B, off its buttons or in its window zone, opens no window.
    // Over A's own leaf, which takes the tab, the same drop does.
    for (overlay, x, y) in [
        (OverlayType::HighlightedAreas, 0.2, 0.0),
        (OverlayType::Widgets, 0.3, 0.3),
    ] {
        for (over, windows) in [("B", 1), ("A", 2)] {
            let mut harness = Harness::new(overlay, refuse_b());
            harness.frame(vec![]);
            let rect = harness.leaf_rect(over);
            let to = rect.center() + vec2(x * rect.width(), y * rect.height());
            let held = harness.drag_a_to(to, true);
            if over == "B" {
                assert_eq!(
                    filled(&held, LEAF_HIGHLIGHT),
                    0,
                    "{overlay:?}: B is not highlighted"
                );
            }
            assert_eq!(
                harness.surfaces(),
                windows,
                "{overlay:?}: a drop over {over}"
            );
        }
    }
}

#[test]
fn the_drop_buttons_follow_the_answer() {
    let only_append: Policy = Box::new(|_, tab_move| {
        matches!(
            tab_move.destination,
            TabDestination::Node(_, TabInsert::Append)
        )
    });
    let only_splits: Policy = Box::new(|_, tab_move| {
        matches!(
            tab_move.destination,
            TabDestination::Node(_, TabInsert::Split(_))
        )
    });
    // The append from the tab bar is allowed, the same append from the body
    // is not: the centre button goes, the splits stay.
    let appends_from_the_tab_bar: Policy = Box::new(|_, tab_move| {
        tab_move.region == MoveRegion::TabBar
            || matches!(
                tab_move.destination,
                TabDestination::Node(_, TabInsert::Split(_))
            )
    });
    for (policy, buttons) in [
        (allow_all(), 5),
        (only_append, 1),
        (only_splits, 4),
        (appends_from_the_tab_bar, 4),
        (refuse_b_and_windows(), 0),
    ] {
        let mut harness = Harness::new(OverlayType::Widgets, policy);
        harness.frame(vec![]);
        let to = in_b(&harness, 0.3, 0.3);
        let held = harness.drag_a_to(to, false);
        assert_eq!(filled(&held, BUTTON), buttons, "one rim per drop button");
        assert_eq!(
            filled(&held, LEAF_HIGHLIGHT) > 0,
            buttons > 0,
            "the leaf is highlighted only when it offers a button"
        );
    }
}

#[test]
fn a_refused_eject_hides_the_button() {
    for (policy, shown) in [(allow_all(), true), (refuse_b_and_windows(), false)] {
        let mut harness = Harness::new(OverlayType::Widgets, policy);
        harness.frame(vec![]);
        let at = harness.tab_a();
        harness.frame(vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            harness.frame(vec![Event::PointerButton {
                pos: at,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        let menu = harness.frame(vec![]);
        assert!(shows_text(&menu, "Close"), "the tab's menu is open");
        assert_eq!(shows_text(&menu, "Eject"), shown, "the eject button");
    }
}

#[test]
fn a_release_in_the_same_frame_as_the_move_is_judged_where_it_lands() {
    // Codex's P1 on PR #126: held over C's tab bar, which takes the tab, the
    // pointer moves onto B's, which refuses it, and is released in the same
    // frame. The overlay's hover is a frame late; the release must not take
    // the tab to C.
    for overlay in [OverlayType::HighlightedAreas, OverlayType::Widgets] {
        let mut harness = Harness::new(overlay, refuse_b_and_windows());
        harness.split_c_below_b();
        harness.frame(vec![]);
        let before = harness.paths();
        let over_c = harness.tab_bar(harness.leaf_rect("C"));
        let over_b = harness.tab_bar(harness.leaf_rect("B"));
        harness.drag_a_to(over_c, false);
        harness.frame_dt(
            vec![
                Event::PointerMoved(over_b),
                Event::PointerButton {
                    pos: over_b,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
            1.0 / 60.0,
        );
        harness.frame(vec![]);
        assert_eq!(harness.paths(), before, "{overlay:?}: nothing moved");
    }
}

#[test]
fn a_held_window_target_yields_to_a_refused_leaf_under_the_pointer() {
    // Codex's P1 on PR #126: a floating window covers part of B. Held over
    // the window's centre button, the tab moves onto B's uncovered body and
    // is released three idle frames later, inside the overlay's 0.3 s hold
    // on the window. B refuses it, windows are allowed: nothing moves and
    // no window opens.
    let mut harness = Harness::new(OverlayType::Widgets, refuse_b());
    harness.frame(vec![]);
    let b = harness.leaf_rect("B");
    let surface = harness.float_w(Rect::from_min_size(
        pos2(b.min.x - 20.0, b.min.y + 60.0),
        vec2(240.0, 240.0),
    ));
    harness.frame(vec![]);
    harness.frame(vec![]);
    let w = harness.state[surface][NodeIndex::root()]
        .rect()
        .expect("the window's leaf is laid out");
    let before = (harness.paths(), harness.surfaces());
    harness.drag_a_to(harness.drop_button(w, None), false);
    let uncovered = pos2(b.max.x - 40.0, b.max.y - 60.0);
    assert!(
        !w.contains(uncovered),
        "the point is on B, not on the window"
    );
    harness.frame_dt(vec![Event::PointerMoved(uncovered)], 1.0 / 60.0);
    for _ in 0..3 {
        harness.frame_dt(vec![], 1.0 / 60.0);
    }
    harness.release(uncovered, 1.0 / 60.0);
    harness.frame_dt(vec![], 1.0 / 60.0);
    assert_eq!((harness.paths(), harness.surfaces()), before);
}

#[test]
fn a_refused_button_keeps_its_place_from_the_window_fallback() {
    // Codex on PR #126: with B's right split refused and windows allowed, a
    // drop where that button would be must not float the tab; off every
    // button the window fallback still works.
    let refuse_right: fn() -> Policy = || {
        Box::new(|state, tab_move| {
            let b = state
                .find_tab(&"B".to_owned())
                .expect("B stays")
                .node_path();
            tab_move.destination != TabDestination::Node(b, TabInsert::Split(Split::Right))
        })
    };
    for (place, on_button, windows) in [
        ("the refused button", true, 1),
        ("off every button", false, 2),
    ] {
        let mut harness = Harness::new(OverlayType::Widgets, refuse_right());
        harness.frame(vec![]);
        let to = if on_button {
            harness.drop_button(harness.leaf_rect("B"), Some(Split::Right))
        } else {
            in_b(&harness, 0.3, 0.3)
        };
        let before = harness.paths();
        harness.drag_a_to(to, true);
        assert_eq!(harness.surfaces(), windows, "a drop on {place}");
        if on_button {
            assert_eq!(harness.paths(), before, "nothing moved");
        }
    }
}

#[test]
fn the_tab_bar_and_the_body_are_told_apart() {
    // Codex's P3 on PR #126: the centre button and the tab bar's empty end
    // both append; the region tells them apart, so a viewer can take a tab
    // from the tab bar alone.
    let from_the_tab_bar: fn() -> Policy =
        || Box::new(|_, tab_move| tab_move.region == MoveRegion::TabBar);
    for (target, moved) in [("the centre", false), ("the tab bar", true)] {
        let mut harness = Harness::new(OverlayType::Widgets, from_the_tab_bar());
        harness.frame(vec![]);
        let b = harness.leaf_rect("B");
        let to = if moved {
            harness.tab_bar(b)
        } else {
            harness.drop_button(b, None)
        };
        let held = harness.drag_a_to(to, true);
        if !moved {
            assert_eq!(
                filled(&held, LEAF_HIGHLIGHT),
                0,
                "the body is not highlighted"
            );
        }
        assert_eq!(
            harness.find("A").node_path() == harness.find("B").node_path(),
            moved,
            "A dropped on {target}"
        );
        let regions: Vec<MoveRegion> = harness
            .viewer
            .asked
            .borrow()
            .iter()
            .map(|tab_move| tab_move.region)
            .collect();
        let expected = if moved {
            MoveRegion::TabBar
        } else {
            MoveRegion::Body
        };
        assert!(regions.contains(&expected), "{target}: asked {regions:?}");
    }
}

#[test]
fn motion_after_the_button_went_up_decides_nothing() {
    // Codex's second P1 on PR #126: the button goes up over B, which refuses
    // the tab, and the pointer moves back over C in the same frame. The drop
    // is judged where the button went up, not where the frame ends.
    for overlay in [OverlayType::HighlightedAreas, OverlayType::Widgets] {
        let mut harness = Harness::new(overlay, refuse_b_and_windows());
        harness.split_c_below_b();
        harness.frame(vec![]);
        let before = harness.paths();
        let over_c = harness.tab_bar(harness.leaf_rect("C"));
        let over_b = harness.tab_bar(harness.leaf_rect("B"));
        harness.drag_a_to(over_c, false);
        harness.fast_release(over_b, over_c);
        assert_eq!(harness.paths(), before, "{overlay:?}: nothing moved");

        // And the other way round: up over C, then over B — A joins C.
        let mut harness = Harness::new(overlay, refuse_b_and_windows());
        harness.split_c_below_b();
        harness.frame(vec![]);
        let (over_c, over_b) = (
            harness.tab_bar(harness.leaf_rect("C")),
            harness.tab_bar(harness.leaf_rect("B")),
        );
        harness.drag_a_to(over_b, false);
        harness.fast_release(over_c, over_b);
        assert_eq!(
            harness.find("A").node_path(),
            harness.find("C").node_path(),
            "{overlay:?}: A joined C, where the button went up"
        );
    }
}

#[test]
fn a_fast_release_takes_the_place_under_it_not_the_held_one() {
    // Codex's second-round P2 on PR #126: held over B's body off every
    // button, where a drop opens a window, the tab moves onto C's tab bar
    // and is released in the same frame. It joins C; no window opens.
    for overlay in [OverlayType::HighlightedAreas, OverlayType::Widgets] {
        let mut harness = Harness::new(overlay, allow_all());
        harness.split_c_below_b();
        harness.frame(vec![]);
        let window_zone = {
            let b = harness.leaf_rect("B");
            b.left_bottom() + vec2(8.0, -8.0)
        };
        let over_c = harness.tab_bar(harness.leaf_rect("C"));
        harness.drag_a_to(window_zone, false);
        harness.fast_release(over_c, over_c);
        assert_eq!(harness.surfaces(), 1, "{overlay:?}: no window opened");
        assert_eq!(
            harness.find("A").node_path(),
            harness.find("C").node_path(),
            "{overlay:?}: A joined C"
        );
    }
}

#[test]
fn a_fast_release_on_a_refused_button_takes_nothing() {
    // Codex's second-round P2 on PR #126: B takes the tab at its centre and
    // refuses its right split. Held on the centre button, the tab moves onto
    // the right one and is released in the same frame: nothing moves.
    let mut harness = Harness::new(OverlayType::Widgets, refuse_b_right_split());
    harness.frame(vec![]);
    let before = harness.paths();
    let b = harness.leaf_rect("B");
    let centre = harness.drop_button(b, None);
    let right = harness.drop_button(b, Some(Split::Right));
    harness.drag_a_to(centre, false);
    harness.fast_release(right, right);
    assert_eq!(harness.paths(), before, "nothing moved");
    assert_eq!(harness.surfaces(), 1, "no window opened");
}

#[test]
fn an_insert_on_a_tab_title_is_asked_as_an_insert() {
    // Codex's second-round P2 on PR #126: a policy that allows inserting and
    // refuses appending. Held over B's title, A is offered an insert at B's
    // index, before B — highlighted, and taken on release. The empty end of
    // the tab bar is an append, and refused.
    for overlay in [OverlayType::HighlightedAreas, OverlayType::Widgets] {
        let mut harness = Harness::new(overlay, inserts_only());
        harness.frame(vec![]);
        let title = harness.title("B");
        let held = harness.drag_a_to(title, false);
        assert!(
            filled(&held, SELECTION) > 0,
            "{overlay:?}: the insert is highlighted"
        );
        harness.release(title, FRAME);
        harness.frame(vec![]);
        let (a, b) = (harness.find("A"), harness.find("B"));
        assert_eq!(a.node_path(), b.node_path(), "{overlay:?}: A joined B");
        assert!(
            harness
                .viewer
                .asked
                .borrow()
                .iter()
                .any(|tab_move| matches!(
                    tab_move.destination,
                    TabDestination::Node(_, TabInsert::Insert(_))
                ) && tab_move.region == MoveRegion::TabBar),
            "{overlay:?}: asked as an insert from the tab bar"
        );

        let mut harness = Harness::new(overlay, inserts_only());
        harness.frame(vec![]);
        let before = harness.paths();
        let end = harness.tab_bar(harness.leaf_rect("B"));
        let held = harness.drag_a_to(end, false);
        assert_eq!(
            filled(&held, SELECTION),
            0,
            "{overlay:?}: an append is not highlighted"
        );
        harness.release(end, FRAME);
        harness.frame(vec![]);
        assert_eq!(harness.paths(), before, "{overlay:?}: nothing moved");
    }
}

#[test]
fn a_click_after_the_button_went_up_decides_nothing() {
    // Codex's F8 on PR #126: in one frame the button goes up over B, which
    // refuses the tab, and then clicks over C, which would take it. The
    // drag ends at its own button-up; the click belongs to no drag.
    for overlay in [OverlayType::HighlightedAreas, OverlayType::Widgets] {
        let mut harness = Harness::new(overlay, refuse_b_and_windows());
        harness.split_c_below_b();
        harness.frame(vec![]);
        let before = harness.paths();
        let over_c = harness.tab_bar(harness.leaf_rect("C"));
        let over_b = harness.tab_bar(harness.leaf_rect("B"));
        harness.drag_a_to(over_c, false);
        harness.release_then_click(over_b, harness.bar_middle(harness.leaf_rect("C")));
        assert_eq!(harness.paths(), before, "{overlay:?}: nothing moved");

        // And the other way round: up over C, then a click over B — A joins C.
        let mut harness = Harness::new(overlay, refuse_b_and_windows());
        harness.split_c_below_b();
        harness.frame(vec![]);
        let (over_c, over_b) = (
            harness.tab_bar(harness.leaf_rect("C")),
            harness.tab_bar(harness.leaf_rect("B")),
        );
        harness.drag_a_to(over_b, false);
        harness.release_then_click(over_c, harness.bar_middle(harness.leaf_rect("B")));
        assert_eq!(
            harness.find("A").node_path(),
            harness.find("C").node_path(),
            "{overlay:?}: A joined C, where the drag's button went up"
        );
    }
}

#[test]
fn a_floating_window_refuses_for_the_tab_bar_behind_it() {
    // Codex's F9 on PR #126: a floating window covers the empty part of A's
    // tab bar, and B may not float. Over the window, B is neither offered
    // the bar behind it nor dropped there: the window on top refuses.
    for overlay in [OverlayType::HighlightedAreas, OverlayType::Widgets] {
        let mut harness = Harness::new(overlay, allow_all());
        harness.viewer.grounded = vec!["B".to_owned()];
        harness.frame(vec![]);
        let a = harness.leaf_rect("A");
        let surface = harness.float_w(Rect::from_min_size(
            pos2(a.min.x + 150.0, a.min.y + 2.0),
            vec2(200.0, 200.0),
        ));
        harness.frame(vec![]);
        harness.frame(vec![]);
        let w = harness.state[surface][NodeIndex::root()]
            .rect()
            .expect("the window's leaf is laid out");
        let bar = harness.style.tab_bar.height;
        let a_bar = Rect::from_min_size(a.min, vec2(a.width(), bar));
        let over = pos2(w.center().x, (w.min.y + a_bar.max.y) / 2.0);
        assert!(
            w.contains(over) && a_bar.contains(over),
            "the point is on the window and over A's tab bar: {w:?} {a_bar:?} {over:?}"
        );
        assert_eq!(
            harness.ctx.layer_id_at(over).map(|layer| layer.order),
            Some(Order::Middle),
            "the window is on top there"
        );
        let before = (harness.paths(), harness.surfaces());
        let held = harness.drag("B", over, false);
        assert_eq!(
            filled(&held, SELECTION) + filled(&held, LEAF_HIGHLIGHT),
            0,
            "{overlay:?}: nothing is highlighted"
        );
        harness.release(over, FRAME);
        harness.frame(vec![]);
        assert_eq!(
            (harness.paths(), harness.surfaces()),
            before,
            "{overlay:?}: nothing moved"
        );
    }
}

#[test]
fn a_fast_release_reaches_an_empty_main_surface() {
    // Codex's F10 on PR #126: the main surface is empty and W floats. Held
    // over its own window, W moves to the middle of the exposed main
    // surface and is released in the same frame: it docks there.
    let mut harness = Harness::new(OverlayType::Widgets, allow_all());
    let surface = harness.float_w(Rect::from_min_size(pos2(40.0, 60.0), vec2(240.0, 240.0)));
    harness.state.remove_tab(harness.find("A"));
    harness.state.remove_tab(harness.find("B"));
    assert!(harness.state.main_surface().is_empty(), "the main is empty");
    harness.frame(vec![]);
    harness.frame(vec![]);
    let w = harness.state[surface][NodeIndex::root()]
        .rect()
        .expect("the window's leaf is laid out");
    let middle = SCREEN.center();
    assert!(!w.contains(middle), "the middle is not under the window");
    harness.drag("W", harness.drop_button(w, None), false);
    harness.fast_release(middle, middle);
    assert_eq!(
        harness.find("W").surface,
        SurfaceIndex::main(),
        "W docked on the main surface"
    );
}

#[test]
fn a_tab_title_gives_its_index_whichever_way_the_tab_moves() {
    // Codex's F11 on PR #126: a title supplies its tab's index, and the
    // moved tab takes that index once it has left its own place. Moving
    // left, it lands before the tab under the pointer; moving right, after.
    for overlay in [OverlayType::HighlightedAreas, OverlayType::Widgets] {
        for (tab, onto, order) in [("A", "D", ["C", "D", "A"]), ("D", "A", ["D", "A", "C"])] {
            let mut harness = Harness::new(overlay, allow_all());
            harness.state = DockState::new(vec!["A".to_owned(), "C".to_owned(), "D".to_owned()]);
            harness.frame(vec![]);
            let title = harness.title(onto);
            harness.drag(tab, title, true);
            assert_eq!(harness.order(), order, "{overlay:?}: {tab} onto {onto}");
        }
    }
}

#[test]
fn where_windows_overlap_the_front_one_is_previewed_and_takes_the_tab() {
    // Codex's F12 on PR #126: two floating windows overlap, the first made
    // brought to the front. Held over the overlap of their tab bars, A was
    // previewed in the rear window's bar and dropped in the front one's;
    // with the rear window refused, nothing was previewed at all. The front
    // window's place is both previewed and taken.
    let refuse_rear = |rear: SurfaceIndex| -> Policy {
        Box::new(move |_, tab_move| {
            !matches!(tab_move.destination,
                TabDestination::Node(path, _) if path.surface == rear)
        })
    };
    for overlay in [OverlayType::HighlightedAreas, OverlayType::Widgets] {
        for rear_refused in [false, true] {
            let mut harness = Harness::new(overlay, allow_all());
            let front = harness.float(
                "W",
                Rect::from_min_size(pos2(160.0, 100.0), vec2(250.0, 200.0)),
            );
            let rear = harness.float(
                "V",
                Rect::from_min_size(pos2(200.0, 110.0), vec2(250.0, 200.0)),
            );
            if rear_refused {
                harness.viewer.policy = refuse_rear(rear);
            }
            harness.frame(vec![]);
            harness.frame(vec![]);
            let leaf = |harness: &Harness, surface: SurfaceIndex| {
                harness.state[surface][NodeIndex::root()]
                    .rect()
                    .expect("the window's leaf is laid out")
            };
            let (w, v) = (leaf(&harness, front), leaf(&harness, rear));

            // A click on W's exposed part brings it to the front.
            let w_exposed = pos2(w.min.x + 10.0, w.center().y);
            let v_exposed = pos2(v.max.x - 10.0, v.center().y);
            assert!(!v.contains(w_exposed) && !w.contains(v_exposed));
            for pressed in [true, false] {
                harness.frame(vec![
                    Event::PointerMoved(w_exposed),
                    Event::PointerButton {
                        pos: w_exposed,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ]);
            }
            harness.frame(vec![]);

            let bar = harness.style.tab_bar.height;
            let over = pos2(
                (v.min.x + w.max.x) / 2.0,
                (w.min.y.max(v.min.y) + (w.min.y + bar).min(v.min.y + bar)) / 2.0,
            );
            let w_bar = Rect::from_min_size(w.min, vec2(w.width(), bar));
            let v_bar = Rect::from_min_size(v.min, vec2(v.width(), bar));
            assert!(
                w_bar.contains(over) && v_bar.contains(over),
                "over both tab bars: {w_bar:?} {v_bar:?} {over:?}"
            );
            let front_layer = harness.ctx.layer_id_at(w_exposed);
            assert_eq!(
                harness.ctx.layer_id_at(over),
                front_layer,
                "W is in front there"
            );
            assert_ne!(harness.ctx.layer_id_at(v_exposed), front_layer);

            let case = format!("{overlay:?}, rear refused: {rear_refused}");
            let held = harness.drag_a_to(over, false);
            let previewed = filled_rects(&held, SELECTION);
            assert!(!previewed.is_empty(), "{case}: the front bar is previewed");
            for rect in &previewed {
                assert!(
                    w.expand(1.0).contains_rect(*rect),
                    "{case}: {rect:?} is in the front window's leaf {w:?}, not the rear's {v:?}"
                );
            }
            harness.release(over, FRAME);
            harness.frame(vec![]);
            assert_eq!(harness.find("A").surface, front, "{case}: A joined W");
        }
    }
}

#[test]
fn a_held_button_behind_the_front_window_yields_to_the_front_window() {
    // Codex's F12, reopened on PR #126: W floats in front of V, its tab bar
    // across V's centre drop button. Held on the button's exposed part, A
    // moved onto the part W covers and stayed: V's button stayed selected
    // however long A was held, and a release joined W. The held button
    // yields at once to W's bar under the pointer, which is both previewed
    // and taken.
    let mut harness = Harness::new(OverlayType::Widgets, allow_all());
    let front = harness.float(
        "W",
        Rect::from_min_size(pos2(40.0, 151.0), vec2(255.0, 150.0)),
    );
    let rear = harness.float(
        "V",
        Rect::from_min_size(pos2(100.0, 20.0), vec2(400.0, 300.0)),
    );
    harness.frame(vec![]);
    harness.frame(vec![]);
    let leaf = |harness: &Harness, surface: SurfaceIndex| {
        harness.state[surface][NodeIndex::root()]
            .rect()
            .expect("the window's leaf is laid out")
    };
    let (w, v) = (leaf(&harness, front), leaf(&harness, rear));

    // A click on W's exposed part brings it to the front.
    let w_exposed = pos2(w.min.x + 10.0, w.center().y);
    assert!(!v.expand(8.0).contains(w_exposed), "{w:?} {v:?}");
    for pressed in [true, false] {
        harness.frame(vec![
            Event::PointerMoved(w_exposed),
            Event::PointerButton {
                pos: w_exposed,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]);
    }
    harness.frame(vec![]);

    let centre = harness.drop_button(v, None);
    let bar = harness.style.tab_bar.height;
    let w_bar = Rect::from_min_size(w.min, vec2(w.width(), bar));
    let covered = pos2(w.max.x - 4.0, centre.y);
    let exposed = pos2(w.max.x + 14.0, centre.y);
    let front_layer = harness.ctx.layer_id_at(w_exposed);
    assert!(
        w_bar.contains(covered),
        "the covered point is on W's tab bar: {w_bar:?} {covered:?}"
    );
    assert_eq!(
        harness.ctx.layer_id_at(covered),
        front_layer,
        "W is in front there"
    );
    assert_ne!(
        harness.ctx.layer_id_at(exposed),
        front_layer,
        "V shows there"
    );

    let held = harness.drag_a_to(exposed, false);
    let button = filled_rects(&held, SELECTION);
    assert!(
        button
            .iter()
            .any(|rect| !w.expand(1.0).contains_rect(*rect)),
        "V's centre button is selected first: {button:?}"
    );
    assert!(
        button.iter().any(|rect| rect.contains(covered)),
        "the selected button reaches under W: {button:?} {covered:?}"
    );

    harness.frame(vec![Event::PointerMoved(covered)]);
    let mut last = harness.frame(vec![]);
    for _ in 0..20 {
        last = harness.frame(vec![]);
    }
    let previewed = filled_rects(&last, SELECTION);
    assert!(!previewed.is_empty(), "W's bar is previewed");
    for rect in &previewed {
        assert!(
            w.expand(1.0).contains_rect(*rect),
            "{rect:?} is in W's leaf {w:?}, not on V's button"
        );
    }
    harness.release(covered, FRAME);
    harness.frame(vec![]);
    assert_eq!(harness.find("A").surface, front, "A joined W");
}

#[test]
fn a_held_target_yields_at_once_to_another_leaf_of_its_window() {
    // F12's rule beyond overlapping windows: egui_dock kept a floating
    // window's target for `max_preference_time` after the pointer left it,
    // so the next leaf of the same window was taken on release while the
    // first was still previewed. The held target yields at once.
    let mut harness = Harness::new(OverlayType::Widgets, allow_all());
    let surface = harness.float(
        "W",
        Rect::from_min_size(pos2(40.0, 40.0), vec2(400.0, 300.0)),
    );
    harness.state[surface].split_right(NodeIndex::root(), 0.5, vec!["X".to_owned()]);
    harness.frame(vec![]);
    harness.frame(vec![]);
    let (w, x) = (harness.leaf_rect("W"), harness.leaf_rect("X"));
    let held = harness.drag_a_to(harness.drop_button(w, None), false);
    assert!(
        filled_rects(&held, SELECTION)
            .iter()
            .any(|rect| w.expand(1.0).contains_rect(*rect)),
        "W's centre is selected first"
    );
    let next = harness.drop_button(x, None);
    let moved = harness.frame(vec![Event::PointerMoved(next)]);
    let after = harness.frame(vec![]);
    for (frame, output) in [("the move", &moved), ("the frame after", &after)] {
        let previewed = filled_rects(output, SELECTION);
        assert!(!previewed.is_empty(), "{frame}: X is previewed");
        for rect in &previewed {
            assert!(
                x.expand(1.0).contains_rect(*rect),
                "{frame}: {rect:?} is in X's leaf {x:?}, not W's {w:?}"
            );
        }
    }
    harness.release(next, FRAME);
    harness.frame(vec![]);
    assert_eq!(
        harness.find("A").node_path(),
        harness.find("X").node_path(),
        "A joined X"
    );
}
