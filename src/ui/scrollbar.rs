use gpui::{
    canvas, div, fill, point, prelude::*, px, size, AnyElement, Bounds, Context, ListState,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollHandle,
};

use crate::app_state::{ScrollbarDrag, ScrollbarTarget, WhatsAppViewer};

use super::palette::Palette;

const SCROLLBAR_INSET: f32 = 6.0;
const SCROLLBAR_MIN_THUMB_HEIGHT: f32 = 36.0;
const SCROLLBAR_WIDTH: f32 = 5.0;

#[derive(Clone)]
enum ScrollbarControl {
    ChatList(ScrollHandle),
    MessageList(ListState),
}

impl ScrollbarControl {
    fn metrics(&self, viewport_bounds: Bounds<Pixels>) -> Option<ScrollbarMetrics> {
        let (max_offset, scroll_offset) = match self {
            Self::ChatList(handle) => (handle.max_offset().height, -handle.offset().y),
            Self::MessageList(state) => (
                state.max_offset_for_scrollbar().height,
                -state.scroll_px_offset_for_scrollbar().y,
            ),
        };

        scrollbar_metrics(
            viewport_bounds.top(),
            viewport_bounds.size.height,
            max_offset,
            scroll_offset,
        )
    }

    fn drag_started(&self) {
        if let Self::MessageList(state) = self {
            state.scrollbar_drag_started();
        }
    }

    fn drag_ended(&self) {
        if let Self::MessageList(state) = self {
            state.scrollbar_drag_ended();
        }
    }

    fn set_scroll_offset(&self, offset_y: Pixels) {
        match self {
            Self::ChatList(handle) => handle.set_offset(point(px(0.0), -offset_y)),
            Self::MessageList(state) => state.set_offset_from_scrollbar(point(px(0.0), offset_y)),
        }
    }
}

#[derive(Clone, Copy)]
struct ScrollbarMetrics {
    viewport_top: Pixels,
    viewport_height: Pixels,
    max_offset: Pixels,
    thumb_top: Pixels,
    thumb_height: Pixels,
}

pub(super) fn chat_list_scrollbar(
    app: &WhatsAppViewer,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> AnyElement {
    let handle = app.chat_list_scroll_handle.0.borrow().base_handle.clone();

    scrollbar_overlay(
        "chat-list-scrollbar",
        ScrollbarTarget::ChatList,
        ScrollbarControl::ChatList(handle),
        palette,
        cx,
    )
}

pub(super) fn message_list_scrollbar(
    app: &WhatsAppViewer,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> AnyElement {
    scrollbar_overlay(
        "message-list-scrollbar",
        ScrollbarTarget::MessageList,
        ScrollbarControl::MessageList(app.message_list_state.clone()),
        palette,
        cx,
    )
}

fn scrollbar_metrics(
    viewport_top: Pixels,
    viewport_height: Pixels,
    max_offset: Pixels,
    scroll_offset: Pixels,
) -> Option<ScrollbarMetrics> {
    if viewport_height <= px(0.0) || max_offset <= px(0.0) {
        return None;
    }

    let track_height = (viewport_height - px(SCROLLBAR_INSET * 2.0)).max(px(0.0));
    if track_height <= px(0.0) {
        return None;
    }

    let content_height = viewport_height + max_offset;
    let thumb_height = (track_height * (viewport_height / content_height))
        .max(px(SCROLLBAR_MIN_THUMB_HEIGHT))
        .min(track_height);
    let travel = (track_height - thumb_height).max(px(0.0));
    let progress = (scroll_offset.max(px(0.0)).min(max_offset) / max_offset).clamp(0.0, 1.0);

    Some(ScrollbarMetrics {
        viewport_top,
        viewport_height,
        max_offset,
        thumb_top: px(SCROLLBAR_INSET) + travel * progress,
        thumb_height,
    })
}

fn scrollbar_overlay(
    id: &'static str,
    target: ScrollbarTarget,
    control: ScrollbarControl,
    palette: Palette,
    cx: &mut Context<WhatsAppViewer>,
) -> AnyElement {
    let entity = cx.entity();
    let down_control = control.clone();
    let up_control = control.clone();
    let move_control = control;

    div()
        .id(id)
        .absolute()
        .top(px(0.0))
        .right(px(0.0))
        .w(px(SCROLLBAR_INSET * 2.0 + SCROLLBAR_WIDTH))
        .h_full()
        .cursor_pointer()
        .child(
            canvas(
                |_, _, _| (),
                move |canvas_bounds, _, window, _| {
                    let thumb_color = palette.border_variant;
                    let track_color = palette.surface;
                    if let Some(metrics) = move_control.metrics(canvas_bounds) {
                        window.paint_quad(
                            fill(scrollbar_track_bounds(canvas_bounds), track_color)
                                .corner_radii(px(SCROLLBAR_WIDTH / 2.0)),
                        );
                        window.paint_quad(
                            fill(scrollbar_thumb_bounds(canvas_bounds, metrics), thumb_color)
                                .corner_radii(px(SCROLLBAR_WIDTH / 2.0)),
                        );
                    }

                    window.on_mouse_event({
                        let entity = entity.clone();
                        let control = down_control.clone();
                        move |event: &MouseDownEvent, _, _, cx| {
                            let Some(metrics) = control.metrics(canvas_bounds) else {
                                return;
                            };
                            let thumb_bounds = scrollbar_thumb_bounds(canvas_bounds, metrics);
                            if !thumb_bounds.contains(&event.position) {
                                return;
                            }

                            let thumb_offset = event.position.y - thumb_bounds.origin.y;
                            control.drag_started();
                            entity.update(cx, |this, _| {
                                this.scrollbar_drag = Some(ScrollbarDrag {
                                    target,
                                    thumb_offset,
                                });
                            })
                        }
                    });

                    window.on_mouse_event({
                        let entity = entity.clone();
                        let control = up_control.clone();
                        move |_: &MouseUpEvent, _, _, cx| {
                            let active = entity
                                .read(cx)
                                .scrollbar_drag
                                .is_some_and(|drag| drag.target == target);
                            if !active {
                                return;
                            }

                            control.drag_ended();
                            entity.update(cx, |this, _| {
                                this.scrollbar_drag = None;
                            })
                        }
                    });

                    window.on_mouse_event({
                        let entity = entity.clone();
                        let control = move_control.clone();
                        move |event: &MouseMoveEvent, _, _, cx| {
                            if !event.dragging() {
                                return;
                            }

                            let Some(drag) = entity.read(cx).scrollbar_drag else {
                                return;
                            };
                            if drag.target != target {
                                return;
                            }

                            let Some(metrics) = control.metrics(canvas_bounds) else {
                                return;
                            };
                            let offset_y = scrollbar_drag_offset(event.position.y, drag, metrics);
                            control.set_scroll_offset(offset_y);
                            cx.notify(entity.entity_id());
                        }
                    });
                },
            )
            .size_full(),
        )
        .into_any_element()
}

fn scrollbar_track_bounds(canvas_bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        point(
            canvas_bounds.right() - px(SCROLLBAR_INSET + SCROLLBAR_WIDTH),
            canvas_bounds.top() + px(SCROLLBAR_INSET),
        ),
        size(
            px(SCROLLBAR_WIDTH),
            (canvas_bounds.size.height - px(SCROLLBAR_INSET * 2.0)).max(px(0.0)),
        ),
    )
}

fn scrollbar_thumb_bounds(
    canvas_bounds: Bounds<Pixels>,
    metrics: ScrollbarMetrics,
) -> Bounds<Pixels> {
    Bounds::new(
        point(
            canvas_bounds.right() - px(SCROLLBAR_INSET + SCROLLBAR_WIDTH),
            canvas_bounds.top() + metrics.thumb_top,
        ),
        size(px(SCROLLBAR_WIDTH), metrics.thumb_height),
    )
}

fn scrollbar_drag_offset(
    pointer_y: Pixels,
    drag: ScrollbarDrag,
    metrics: ScrollbarMetrics,
) -> Pixels {
    let track_top = px(SCROLLBAR_INSET);
    let track_height = (metrics.viewport_height - px(SCROLLBAR_INSET * 2.0)).max(px(0.0));
    let travel = (track_height - metrics.thumb_height).max(px(0.0));
    if travel <= px(0.0) {
        return px(0.0);
    }

    let pointer_y = pointer_y - metrics.viewport_top;
    let thumb_top = (pointer_y - drag.thumb_offset)
        .max(track_top)
        .min(track_top + travel);
    let progress = ((thumb_top - track_top) / travel).clamp(0.0, 1.0);
    metrics.max_offset * progress
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollbar_metrics_hide_when_content_fits_viewport() {
        assert!(scrollbar_metrics(px(0.0), px(100.0), px(0.0), px(0.0)).is_none());
    }

    #[test]
    fn scrollbar_metrics_clamp_thumb_to_track() {
        let metrics = scrollbar_metrics(px(10.0), px(200.0), px(800.0), px(900.0)).unwrap();

        assert_eq!(metrics.viewport_top, px(10.0));
        assert_eq!(metrics.max_offset, px(800.0));
        assert!(metrics.thumb_height >= px(SCROLLBAR_MIN_THUMB_HEIGHT));
        assert!(metrics.thumb_top + metrics.thumb_height <= px(200.0) - px(SCROLLBAR_INSET));
    }

    #[test]
    fn scrollbar_drag_offset_clamps_to_scroll_extent() {
        let metrics = scrollbar_metrics(px(0.0), px(200.0), px(800.0), px(0.0)).unwrap();
        let drag = ScrollbarDrag {
            target: ScrollbarTarget::MessageList,
            thumb_offset: px(0.0),
        };

        assert_eq!(scrollbar_drag_offset(px(-100.0), drag, metrics), px(0.0));
        assert_eq!(scrollbar_drag_offset(px(500.0), drag, metrics), px(800.0));
    }
}
