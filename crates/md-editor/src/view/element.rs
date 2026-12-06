use super::{EditorElement, PrepaintState};
use gpui::{
    App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels, Style,
    Window,
};

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = gpui::relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _rl: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        #[cfg(feature = "bench-support")]
        let token = crate::interact_probe::timeline::editor_start(window, self.state.read(cx));
        let st = self.prepaint_impl(bounds, window, cx);
        #[cfg(feature = "bench-support")]
        let st = {
            let mut st = st;
            st.probe_frame = token;
            st
        };
        st
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _rl: &mut Self::RequestLayoutState,
        st: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        #[cfg(feature = "bench-support")]
        let started = std::time::Instant::now();
        #[cfg(feature = "bench-support")]
        let tracked = crate::interact_probe::timeline::activate_paint(st.probe_frame);
        #[cfg(feature = "bench-support")]
        if tracked {
            crate::interact_probe::timeline::paint_well_offsets(
                st.probe_frame,
                self.state.read(cx).probe_well_offsets(),
            );
            crate::interact_probe::mark_paint_start();
        }
        self.paint_impl(bounds, st, window, cx);
        #[cfg(feature = "bench-support")]
        if tracked {
            let at = std::time::Instant::now();
            crate::interact_probe::timeline::painted(
                st.probe_frame,
                at,
                st.frame.scroll,
                st.refresh || self.state.read(cx).highlights.pending_visual(),
            );
            crate::interact_probe::record_paint((at - started).as_secs_f64() * 1000.0, at);
        }
    }
}
