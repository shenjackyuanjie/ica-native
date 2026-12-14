//! Pointer: hover, clicks, drags, scroll routing and which popup a press falls in.

use std::time::Duration;

use cpui_render::Rect;

use super::Context;
use crate::id::Id;
use crate::layout::NONE;
use crate::platform::Instant;

/// Longest gap within a double click.
const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(500);
/// Largest distance within a double click, in logical pixels.
const DOUBLE_CLICK_DISTANCE: f32 = 4.0;

/// How near the edge of a scroll area a drag scrolls it, in logical pixels.
const SCROLL_EDGE: f32 = 32.0;
/// How fast a drag at the very edge of a scroll area scrolls it, in logical pixels per second.
const SCROLL_SPEED: f32 = 960.0;
/// Wheel and trackpad scrolls this close together make one gesture, which keeps to one area,
/// unless [`Input::scroll_began`](crate::Input::scroll_began) tells a new one began.
const GESTURE: Duration = Duration::from_millis(300);
/// Logical pixels of wheel scroll that zoom by a factor of e, with Command over a pinch target.
const WHEEL_ZOOM: f32 = 200.0;

/// What [`Context::under_pointer`] returns.
type Hovered = (Option<Id>, Option<Id>, [Option<Id>; 2], [Option<Id>; 2]);

impl Context {
    /// Returns whether pointer motion changed the hover, requiring a redraw.
    ///
    /// # Examples
    ///
    /// ```
    /// # struct Hello;
    /// # impl cpui::App for Hello {
    /// #     fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
    /// #         ui.button("Hello");
    /// #     }
    /// # }
    /// # fn main() -> Result<(), cpui::Error> {
    /// # let mut target = cpui::Offscreen::new(200.0, 100.0, 1.0)?;
    /// # let mut ctx = cpui::Context::new(cpui::Theme::light());
    /// # let mut app = Hello;
    /// # ctx.frame(&mut target, &mut app);
    /// ctx.input.pointer = Some((10.0, 10.0));
    /// if ctx.hover_changed() {
    ///     ctx.frame(&mut target, &mut app);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn hover_changed(&self) -> bool {
        let hot = (
            self.hot,
            self.hot_decoration,
            self.hot_scroll,
            self.hot_edge,
        );
        self.under_pointer() != hot
    }

    /// The widget under the pointer, the decoration in it the pointer is on, the vertical and
    /// horizontal scroll areas it hovers, which a touch does not, and those of them whose
    /// scrollbar's edge it is at. A finger that scrolls is over nothing.
    pub(super) fn under_pointer(&self) -> Hovered {
        if self.touch_scrolling {
            return (None, None, [None; 2], [None; 2]);
        }
        let top = |hits| self.topmost(hits).map(|(id, _)| id);
        let scrollers = match self.input.touch {
            true => [None; 2],
            false => [top(&self.scroll_hits), top(&self.scroll_hits_x)],
        };
        let edges = scrollers.map(|area| area.filter(|&id| self.on_scrollbar_edge(id)));
        let widget = top(&self.hits);
        match widget.and_then(|id| self.pressed_through.get(&id)) {
            Some(&owner) => (Some(owner), widget, scrollers, edges),
            None => (widget, None, scrollers, edges),
        }
    }

    /// Finds the widget that takes the presses on each decoration: the nearest one it is in on
    /// its layer that is not a decoration itself. A decoration in none takes its own.
    pub(super) fn press_through_decorations(&mut self) {
        self.pressed_through.clear();
        if self.decorations.is_empty() {
            return;
        }
        // The widget of each node, if any, but decorations.
        let owners = &mut self.node_widgets;
        owners.clear();
        owners.resize(self.tree.nodes.len(), None);
        for &(id, node) in &self.widgets {
            owners[node as usize] = Some(id);
        }
        for &(_, node) in &self.decorations {
            owners[node as usize] = None;
        }
        for &(id, node) in &self.decorations {
            let layer = self.layers[node as usize];
            let mut at = self.tree.nodes[node as usize].parent;
            while at != NONE && self.layers[at as usize] == layer {
                if let Some(owner) = owners[at as usize] {
                    self.pressed_through.insert(id, owner);
                    break;
                }
                at = self.tree.nodes[at as usize].parent;
            }
        }
    }

    /// Returns whether the hovered widget handles drags, so touch movement should not scroll.
    ///
    /// # Examples
    ///
    /// ```
    /// # struct Hello;
    /// # impl cpui::App for Hello {
    /// #     fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
    /// #         ui.button("Hello");
    /// #     }
    /// # }
    /// # fn main() -> Result<(), cpui::Error> {
    /// # let mut target = cpui::Offscreen::new(200.0, 100.0, 1.0)?;
    /// # let mut ctx = cpui::Context::new(cpui::Theme::light());
    /// # let mut app = Hello;
    /// # ctx.frame(&mut target, &mut app);
    /// ctx.input.pointer = Some((10.0, 10.0));
    /// // Finger movement scrolls unless the widget under it handles dragging.
    /// let scroll_by_touch = !ctx.pointer_grabbed();
    /// assert!(scroll_by_touch);
    /// # Ok(())
    /// # }
    /// ```
    pub fn pointer_grabbed(&self) -> bool {
        let widget = self.topmost(&self.hits).map(|(id, _)| id);
        let widget = widget.map(|id| self.pressed_through.get(&id).copied().unwrap_or(id));
        widget.is_some_and(|id| self.grabbers.contains(&id))
    }

    /// Whether the scroll area `id` is being dragged or flinging.
    pub(crate) fn scrolls(&self, id: Id) -> bool {
        self.inertia.iter().any(|i| i.target() == Some(id))
    }

    /// Stops a fling on a press in its scroll area that nothing above covers, and returns whether
    /// it did, so that the press is not a click. A press elsewhere reaches its widget, and the
    /// fling goes on.
    pub(crate) fn catch_fling(&mut self) -> bool {
        let Some((x, y)) = self.input.pointer else {
            return false;
        };
        let top = self.topmost(&self.hits).map(|(_, layer)| layer);
        let mut caught = false;
        for (inertia, hits) in self
            .inertia
            .iter_mut()
            .zip([&self.scroll_hits, &self.scroll_hits_x])
        {
            let Some(id) = inertia.flinging() else {
                continue;
            };
            let on = hits.iter().any(|&(area, rect, layer)| {
                area == id && rect.contains(x, y) && top.is_none_or(|top| layer >= top)
            });
            caught |= on && inertia.catch();
        }
        caught
    }

    /// The area a scroll along `axis` (down, across) moves from `hit`, the innermost under the
    /// pointer: the one its gesture started in while the gesture goes on, so that it stops at
    /// that area's edge; else the innermost of `hit` and the areas around it that can still
    /// scroll in `delta`'s direction, so that a new gesture at an edge moves the area around.
    fn gesture_target(&self, axis: usize, hit: Id, delta: f32, now: Instant) -> Id {
        let chain = || std::iter::successors(Some(hit), |id| self.scroll.get(id)?.parent);
        if self.input.touch_scroll {
            if let Some(id) = self.inertia[axis].dragging() {
                return id;
            }
        } else if let Some((id, at)) = self.scroll_gesture[axis]
            && now.saturating_duration_since(at) < GESTURE
            && chain().any(|area| area == id)
        {
            return id;
        }
        let room = |id: &Id| self.scroll.get(id).is_some_and(|s| s.room(delta) > 0.0);
        chain().find(room).unwrap_or(hit)
    }

    /// The axes (down, across) a finger drag moves `targets` along: both of an area scrolling
    /// both ways, else the one the drag started along.
    fn drag_axes(&self, targets: [Option<Id>; 2], (dy, dx): (f32, f32)) -> [bool; 2] {
        let dragging = [0, 1].map(|axis| self.inertia[axis].dragging().is_some());
        if dragging != [false, false] {
            return dragging;
        }
        if let [Some(down), Some(across)] = targets
            && across == super::across(down)
        {
            return [true, true];
        }
        let sideways = targets[1].is_some() && (dx.abs() > dy.abs() || targets[0].is_none());
        [!sideways, sideways]
    }

    /// Finds the widget this frame's pinch zooms: the topmost under its center that asked for
    /// pinches in the last frame, and not covered by a higher layer. Over one, Command with the
    /// wheel pinches instead of scrolling. `top` is the topmost widget under the pointer.
    pub(super) fn route_pinch(&mut self, top: Option<(Id, u16)>) {
        self.pinched = None;
        let input = &self.input;
        let control = input.command || input.wheel_control;
        let wheel = control && !input.touch_scroll && (input.scroll, input.scroll_x) != (0.0, 0.0);
        let Some((x, y)) = input
            .pinch
            .map(|p| p.center)
            .or(input.pointer.filter(|_| wheel))
        else {
            return;
        };
        let mut best: Option<(Id, u16)> = None;
        for &(id, rect, layer) in &self.hits {
            if self.pinchers.contains(&id)
                && rect.contains(x, y)
                && best.is_none_or(|(_, top)| layer >= top)
            {
                best = Some((id, layer));
            }
        }
        let Some((id, layer)) = best else {
            return;
        };
        if top.is_some_and(|(_, above)| layer < above) {
            return;
        }
        self.pinched = Some(id);
        if wheel && input.pinch.is_none() {
            // A wheel notch zooms by about a fifth.
            let factor = (-(input.scroll + input.scroll_x) / WHEEL_ZOOM).exp();
            self.input.pinch_by(factor, (x, y));
            (self.input.scroll, self.input.scroll_x) = (0.0, 0.0);
        }
    }

    /// `top` is the topmost widget under the pointer and its layer.
    pub(super) fn route_scroll(&mut self, top: Option<(Id, u16)>, now: Instant) {
        if self.input.scroll_began {
            self.scroll_gesture = [None; 2];
        }
        let (mut dx, mut dy) = (self.input.scroll_x, self.input.scroll);
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        // Areas covered by a higher layer do not scroll.
        let reachable = |hits| {
            (self.topmost(hits)).filter(|&(_, layer)| top.is_none_or(|(_, above)| layer >= above))
        };
        let hits = [&self.scroll_hits, &self.scroll_hits_x].map(|h| reachable(h).map(|(id, _)| id));
        let touch = self.input.touch_scroll;
        let input = hits[1].is_some_and(|id| self.editables.contains(&id));
        if !touch && hits[0].is_none() && dx == 0.0 && !input {
            // Only a horizontal area: the vertical wheel scrolls it, unless it is a text input,
            // whose text a wheel does not move.
            (dx, dy) = (dy, 0.0);
        }
        let deltas = [dy, dx];
        let targets =
            [0, 1].map(|axis| Some(self.gesture_target(axis, hits[axis]?, deltas[axis], now)));
        let moved = if touch {
            self.drag_axes(targets, (dy, dx))
        } else {
            deltas.map(|delta| delta != 0.0)
        };
        // A wheel's notches glide, unless motion is off.
        let glides = self.input.scroll_notches && !touch && self.theme.motion > 0.0;
        for axis in 0..2 {
            let (Some(id), delta) = (targets[axis], deltas[axis]) else {
                continue;
            };
            if !moved[axis] {
                continue;
            }
            if !touch {
                self.scroll_gesture[axis] = Some((id, now));
            }
            if glides {
                let at = self.input.scroll_at.unwrap_or(now);
                self.inertia[axis].notch(id, delta, at, now, self.dt);
                continue;
            }
            if let Some(state) = self.scroll.get_mut(&id) {
                state.offset += delta;
                state.moved_at = Some(now);
            }
            if touch {
                self.inertia[axis].drag(id, delta, now);
            }
        }
    }

    /// Releasing on the pressed widget clicks it.
    pub(super) fn release(&mut self) {
        self.clicked = self.active.filter(|&a| self.hot == Some(a));
        self.released = self.active.take().or(self.released);
    }

    /// The widget the mouse pointer hovers. A touch does not hover.
    pub(crate) fn hovered(&self) -> Option<Id> {
        self.hot.filter(|_| !self.input.touch)
    }

    /// The decoration the mouse pointer is on in the hovered widget.
    pub(crate) fn hovered_decoration(&self) -> Option<Id> {
        self.hot_decoration.filter(|_| !self.input.touch)
    }

    /// Extends the click count if within [`DOUBLE_CLICK_TIME`] and [`DOUBLE_CLICK_DISTANCE`].
    pub(super) fn count_click(&mut self, now: Instant) {
        let at = self.input.pointer.unwrap_or_default();
        let near = self.last_press.is_some_and(|(t, p)| {
            now.saturating_duration_since(t) <= DOUBLE_CLICK_TIME
                && (at.0 - p.0).abs() <= DOUBLE_CLICK_DISTANCE
                && (at.1 - p.1).abs() <= DOUBLE_CLICK_DISTANCE
        });
        self.clicks = if near { self.clicks + 1 } else { 1 };
        self.last_press = Some((now, at));
    }

    /// Whether the pointer is further from where the primary button was pressed than a click
    /// moves.
    pub(crate) fn moved_from_press(&self) -> bool {
        let (Some((x, y)), Some((_, (px, py)))) = (self.input.pointer, self.last_press) else {
            return false;
        };
        (x - px).abs() > DOUBLE_CLICK_DISTANCE || (y - py).abs() > DOUBLE_CLICK_DISTANCE
    }

    /// Held and moved from the press position.
    pub(crate) fn dragged(&self) -> bool {
        let pressed_at = self.last_press.map(|(_, at)| at);
        self.input.down && self.input.pointer != pressed_at
    }

    /// Moves the window with the press that is held, once the pointer is further from where the
    /// press began than a click moves: until then the press is still a click, and from then it
    /// ends in none.
    pub(crate) fn move_window_with_press(&mut self) {
        self.moves_window = true;
        self.start_window_drag();
    }

    pub(super) fn start_window_drag(&mut self) {
        // Asked of one press, it ends with that press.
        self.moves_window &= self.input.down && !self.input.cancel;
        if self.moves_window && self.moved_from_press() {
            (self.moves_window, self.drag_window, self.active) = (false, true, None);
        }
    }

    /// Higher layers win, then later declarations.
    pub(super) fn topmost(&self, hits: &[(Id, Rect, u16)]) -> Option<(Id, u16)> {
        topmost_at(hits, self.input.pointer?)
    }

    /// Returns whether a widget in a [title bar](crate::Container::drag_window), such as its close
    /// button, is at `(x, y)` by the last layout. A host that resizes a window without decorations
    /// by its edges leaves the pointer to the interface there, so that the button is pressed in
    /// all of itself, its corner too.
    ///
    /// # Examples
    ///
    /// ```
    /// # struct Bar;
    /// # impl cpui::App for Bar {
    /// #     fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
    /// #         ui.row().w_fill().drag_window().children(|ui| {
    /// #             ui.button("Close");
    /// #         });
    /// #     }
    /// # }
    /// # fn main() -> Result<(), cpui::Error> {
    /// # let mut target = cpui::Offscreen::new(200.0, 100.0, 1.0)?;
    /// # let mut ctx = cpui::Context::new(cpui::Theme::light());
    /// # let mut app = Bar;
    /// # ctx.frame(&mut target, &mut app);
    /// let (x, y) = (2.0, 2.0);
    /// if (x < 5.0 || y < 5.0) && !ctx.title_bar_widget_at(x, y) {
    ///     // Resize the window by its top left corner.
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn title_bar_widget_at(&self, x: f32, y: f32) -> bool {
        let widget = topmost_at(&self.hits, (x, y)).map(|(id, _)| id);
        let widget = widget.map(|id| self.pressed_through.get(&id).copied().unwrap_or(id));
        widget.is_some_and(|id| self.title_bar_widgets.contains(&id))
    }

    /// Returns where the widget marked as the window's
    /// [maximize button](crate::Element::maximize_button) is shown, by the last layout, in logical
    /// pixels. A host on Windows answers hit testing there as over the system's maximize button,
    /// for Snap Layouts.
    ///
    /// # Examples
    ///
    /// ```
    /// # struct Bar;
    /// # impl cpui::App for Bar {
    /// #     fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
    /// #         ui.button("Maximize").maximize_button();
    /// #     }
    /// # }
    /// # fn main() -> Result<(), cpui::Error> {
    /// # let mut target = cpui::Offscreen::new(200.0, 100.0, 1.0)?;
    /// # let mut ctx = cpui::Context::new(cpui::Theme::light());
    /// # let mut app = Bar;
    /// ctx.frame(&mut target, &mut app);
    /// if let Some(button) = ctx.maximize_button() {
    ///     // Answer `HTMAXBUTTON` over `button`.
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn maximize_button(&self) -> Option<Rect> {
        let id = self.maximize_button?;
        self.rects.get(&id).map(|&(visible, _)| visible)
    }

    /// Returns whether the pointer is in `panel` or a popup opened from it, by the last layout.
    pub(crate) fn pointer_inside(&self, panel: Id) -> bool {
        let Some((_, mut layer)) = self.topmost(&self.hits) else {
            return false;
        };
        let Some(own) = (self.hits.iter()).find(|h| h.0 == panel).map(|h| h.2) else {
            return false;
        };
        loop {
            if layer == own {
                return true;
            }
            if layer < own {
                return false;
            }
            layer = self.layer_parents[usize::from(layer)];
        }
    }

    /// Returns `(visible, full)` rects of `id` if `(x, y)` lies inside it without being occluded
    /// by a higher overlay layer.
    pub(crate) fn pointer_in_widget(&self, id: Id, x: f32, y: f32) -> Option<(Rect, Rect)> {
        let (visible, full) = self.rects_of(id)?;
        if !visible.contains(x, y) {
            return None;
        }
        let own = self.hits.iter().find(|h| h.0 == id).map(|h| h.2)?;
        if let Some((_, top)) = self.topmost(&self.hits)
            && top > own
        {
            return None;
        }
        Some((visible, full))
    }

    /// Scrolls the area under the pointer toward an edge it is near, faster nearer the edge.
    /// Returns whether it can go on scrolling, so that frames keep coming.
    pub(crate) fn drag_scroll(&mut self) -> bool {
        let Some((x, y)) = self.input.pointer else {
            return false;
        };
        // Areas covered by a higher layer, such as an open menu, do not scroll.
        let top = self.topmost(&self.hits).map(|(_, layer)| layer);
        let mut more = false;
        for horizontal in [false, true] {
            let hits = if horizontal {
                &self.scroll_hits_x
            } else {
                &self.scroll_hits
            };
            let Some((id, layer)) = self.topmost(hits) else {
                continue;
            };
            let Some(&(_, area, _)) = hits.iter().find(|h| h.0 == id) else {
                continue;
            };
            if top.is_some_and(|top| layer < top) {
                continue;
            }
            let (at, start, len) = match horizontal {
                true => (x, area.x, area.w),
                false => (y, area.y, area.h),
            };
            let edge = SCROLL_EDGE.min(len / 4.0);
            let toward = if at < start + edge {
                (at - start) / edge - 1.0
            } else if at > start + len - edge {
                1.0 - (start + len - at) / edge
            } else {
                continue;
            };
            let Some(state) = self.scroll.get_mut(&id) else {
                continue;
            };
            let end = state.metrics().max_offset();
            state.offset = (state.offset + toward * SCROLL_SPEED * self.dt).clamp(0.0, end);
            more |= if toward < 0.0 {
                state.offset > 0.0
            } else {
                state.offset < end
            };
        }
        more
    }
}

/// The hit at `(x, y)`: higher layers win, then later declarations.
fn topmost_at(hits: &[(Id, Rect, u16)], (x, y): (f32, f32)) -> Option<(Id, u16)> {
    let mut best: Option<(Id, u16)> = None;
    for &(id, rect, layer) in hits {
        if rect.contains(x, y) && best.is_none_or(|(_, top)| layer >= top) {
            best = Some((id, layer));
        }
    }
    best
}
