use egui::{Sense, Ui};

use crate::{DockArea, SurfaceIndex, TabViewer, dock_area::state::State};

impl<Tab> DockArea<'_, Tab> {
    pub(super) fn show_root_surface_inside(
        &mut self,
        ui: &mut Ui,
        tab_viewer: &mut impl TabViewer<Tab = Tab>,
        state: &mut State,
    ) {
        let surf_index = SurfaceIndex::main();

        if self.dock_state.main_surface().is_empty() {
            // An empty surface has no leaf to hit: a dragged tab finds it
            // by these bounds, as `DockArea::show_inside` hit-tests it.
            let rect = ui.available_rect_before_wrap();
            ui.allocate_rect(rect, Sense::hover());
            state.empty_main = Some(rect);
            return;
        }

        self.render_nodes(ui, tab_viewer, state, surf_index, None);
    }
}
