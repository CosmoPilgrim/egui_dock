//! `TabViewer::allowed_move`: a refused move is neither highlighted nor
//! taken, and a refused eject hides its button.
//!
//! The dock is driven through real frames with simulated pointer input:
//! two leaves side by side, "A" on the left and "B" on the right, on an
//! 800 × 600 screen.

use std::cell::RefCell;

use egui::{
    Color32, Context, Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, Ui,
    WidgetText, epaint::ClippedShape, pos2, vec2,
};
use egui_dock::{
    DockArea, DockState, NodeIndex, OverlayType, Split, Style, TabDestination, TabInsert, TabPath,
    TabViewer,
};

const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(800.0, 600.0));

/// Unique colours, so the overlay's shapes can be told from the rest.
const SELECTION: Color32 = Color32::from_rgb(10, 20, 30);
const LEAF_HIGHLIGHT: Color32 = Color32::from_rgb(40, 50, 60);
const BUTTON: Color32 = Color32::from_rgb(70, 80, 90);

/// Seconds per simulated frame.
const FRAME: f64 = 0.1;

type Policy = Box<dyn Fn(&DockState<String>, TabPath, &TabDestination) -> bool>;

struct Viewer {
    policy: Policy,
    asked: RefCell<Vec<(TabPath, TabDestination)>>,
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

    fn allowed_move(
        &self,
        dock_state: &DockState<String>,
        source: TabPath,
        destination: &TabDestination,
    ) -> bool {
        self.asked.borrow_mut().push((source, *destination));
        (self.policy)(dock_state, source, destination)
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
            },
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        self.time += FRAME;
        let input = RawInput {
            screen_rect: Some(SCREEN),
            time: Some(self.time),
            predicted_dt: FRAME as f32,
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
        let from = self.tab_a();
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
        let output = self.frame(vec![]);
        let bar = self.style.tab_bar.height;
        flatten(&output.shapes)
            .iter()
            .find_map(|shape| match shape {
                Shape::Text(text) if text.galley.text() == "A" => {
                    let rect = text.galley.rect.translate(text.pos.to_vec2());
                    (rect.center().y < bar).then_some(rect.center())
                }
                _ => None,
            })
            .expect("tab A's title is drawn")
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
    Box::new(|_, _, _| true)
}

/// Refuses every destination in the leaf that holds "B", and new windows.
fn refuse_b_and_windows() -> Policy {
    Box::new(|state, _, destination| match destination {
        TabDestination::Node(path, _) => {
            let b = state.find_tab(&"B".to_owned()).expect("B stays");
            *path != b.node_path()
        }
        TabDestination::Window(_) => false,
        TabDestination::EmptySurface(_) => true,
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
        asked.iter().any(|(_, destination)| *destination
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
                Box::new(move |_, _, destination| !(refuse && destination.is_window()));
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
                    .any(|(_, destination)| destination.is_window()),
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
    let refuse_b: fn() -> Policy = || {
        Box::new(|state, _, destination| match destination {
            TabDestination::Node(path, _) => {
                *path
                    != state
                        .find_tab(&"B".to_owned())
                        .expect("B stays")
                        .node_path()
            }
            TabDestination::Window(_) | TabDestination::EmptySurface(_) => true,
        })
    };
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
    let only_append: Policy = Box::new(|_, _, destination| {
        matches!(destination, TabDestination::Node(_, TabInsert::Append))
    });
    let only_splits: Policy = Box::new(|_, _, destination| {
        matches!(destination, TabDestination::Node(_, TabInsert::Split(_)))
    });
    for (policy, buttons) in [
        (allow_all(), 5),
        (only_append, 1),
        (only_splits, 4),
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
