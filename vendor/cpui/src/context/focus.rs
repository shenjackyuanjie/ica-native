//! Keyboard: focus movement, revealing the focused widget, claimed keys and Escape.

use cpui_render::Rect;

use super::Context;
use crate::id::Id;
use crate::input::{Key, KeySet, Shortcut};
use crate::layout::NONE;

impl Context {
    /// Claims `keys`, so [`Ui::key_pressed`](crate::Ui::key_pressed) no longer reports them.
    pub(crate) fn claim_keys(&mut self, keys: KeySet) {
        self.handling = self.handling.union(keys);
    }

    pub(crate) fn key_claimed(&self, key: Key) -> bool {
        self.handled.union(self.handling).contains(key)
    }

    pub(crate) fn shortcut_claimed(&self, shortcut: Shortcut) -> bool {
        self.handled.union(self.handling).covers(shortcut)
    }

    /// Focuses a widget and builds again to apply it this frame. Key-driven focus shows the ring.
    pub(crate) fn request_focus(&mut self, id: Id) {
        // Skip if focused, else per-frame callers never idle or scroll away.
        if self.has_focus(id) {
            return;
        }
        (self.focus, self.reveal_focus) = (Some(id), true);
        self.focus_visible = !self.input.shortcuts.is_empty() || !self.input.keys.is_empty();
        self.settle = true;
    }

    /// Whether widget `id` has the keyboard, itself or in one of its parts.
    pub(crate) fn has_focus(&self, id: Id) -> bool {
        let mut parts = self.parts.iter().chain(&self.parts_before);
        self.focus == Some(id)
            || parts.any(|&(whole, part)| whole == id && self.focus == Some(part))
    }

    /// Whether `id` has the focus or is about to, so that a widget keeps it built.
    pub(crate) fn wants_focus(&self, id: Id) -> bool {
        self.focus == Some(id) || self.deferred_focus == Some(id)
    }

    /// Hands what was asked of a widget made of parts, which is no Tab stop itself, to the part
    /// that stands for it.
    pub(super) fn focus_parts(&mut self) {
        let part_of = |asked: Option<Id>| {
            let whole = asked?;
            if self.focusables.iter().any(|&(id, _)| id == whole) {
                return None;
            }
            self.parts
                .iter()
                .find(|&&(of, _)| of == whole)
                .map(|&(_, part)| part)
        };
        let (focus, deferred) = (part_of(self.focus), part_of(self.deferred_focus));
        if focus.is_some() {
            (self.focus, self.settle) = (focus, true);
        }
        self.deferred_focus = deferred.or(self.deferred_focus);
    }

    /// Waits for layout to establish which widgets are inside an open or just closing modal.
    pub(crate) fn request_widget_focus(&mut self, id: Id) {
        if self.modal_before || self.modal.is_some() {
            self.deferred_focus = Some(id);
        } else {
            self.deferred_focus = None;
            self.request_focus(id);
        }
    }

    /// Takes the keyboard focus from the widget that has it, except an item of an open menu or
    /// select, whose arrows are claimed from the app either way.
    pub(crate) fn clear_focus(&mut self) {
        // A request waiting for a modal would take the focus back once the modal closes.
        self.deferred_focus = None;
        // The menu may be declared after this call: then the last pass knows its items.
        let mut items = self.menu_items.iter().chain(&self.menu_items_before);
        if self
            .focus
            .is_some_and(|focus| items.any(|&(id, _)| id == focus))
        {
            return;
        }
        // Built again, widgets declared before this show no focus, and no input method opens.
        self.settle |= self.focus.take().is_some();
        // A widget Tab just reached would still select its text.
        self.tabbed = None;
    }

    pub(super) fn apply_deferred_focus(&mut self) {
        let Some(id) = self.deferred_focus else {
            return;
        };
        let node = self
            .focusables
            .iter()
            .chain(&self.menu_items)
            .find(|&&(target, _)| target == id)
            .map(|&(_, node)| node);
        let Some(node) = node else {
            // A row far from view is built only once asked for: look once more after the next
            // pass. Once, or asking each frame for what cannot take focus would never rest.
            if self.sought_focus.replace(id) == Some(id) {
                self.deferred_focus = None;
            } else {
                self.settle = true;
            }
            return;
        };
        self.sought_focus = None;
        if self.layers[node as usize] >= self.modal_floor() {
            self.deferred_focus = None;
            self.request_focus(id);
        }
    }

    /// Returns whether Escape should close this popup: it is the topmost closable one, or none was
    /// laid out last pass. Also registers it as closable and claims Escape.
    pub(crate) fn escape_closes(&mut self, closer: Id) -> bool {
        self.register_closer(closer);
        self.input.keys.contains(&Key::Escape) && self.escape_target.is_none_or(|t| t == closer)
    }

    /// Registers `closer` as closable with Escape without closing it this pass.
    pub(crate) fn register_closer(&mut self, closer: Id) {
        self.closers.push((closer, None));
        self.claim_keys(KeySet::of(&[Key::Escape]));
    }

    /// Registers `closer`, laid out as `node` and passed through by the pointer, as closable with
    /// Escape, which [`Self::is_top_closer`] then tells next pass.
    pub(crate) fn register_closer_at(&mut self, closer: Id, node: u32) {
        self.closers.push((closer, Some(node)));
        self.claim_keys(KeySet::of(&[Key::Escape]));
    }

    /// Returns whether the previous pass had anything for Escape to close.
    pub(crate) fn has_closer(&self) -> bool {
        self.escape_target.is_some()
    }

    /// Returns whether `closer` was the topmost closable popup in the previous pass.
    pub(crate) fn is_top_closer(&self, closer: Id) -> bool {
        self.escape_target == Some(closer)
    }

    pub(crate) fn modal_floor(&self) -> u16 {
        self.modal.map_or(0, |node| self.layers[node as usize])
    }

    /// Drops keyboard focus below the top modal, after its opening has saved the prior focus.
    pub(super) fn contain_modal_focus(&mut self) {
        if std::mem::take(&mut self.modal_focus_restored) {
            // A button can close its own dialog after this pass laid out its scrim.
            self.settle = true;
            return;
        }
        let Some(focus) = self.focus.filter(|_| self.modal.is_some()) else {
            return;
        };
        let floor = self.modal_floor();
        let inside = self
            .focusables
            .iter()
            .chain(&self.menu_items)
            .any(|&(id, node)| id == focus && self.layers[node as usize] >= floor);
        if !inside {
            self.focus = None;
            self.settle = true;
        }
    }

    /// Tab and Shift+Tab: cycles through visible focusables, within the modal dialog if any.
    pub(super) fn move_focus(&mut self) {
        let floor = self.modal_floor();
        let (tree, clips, layers) = (&self.tree, &self.clips, &self.layers);
        // What a table has scrolled away across is still reached, and then shown.
        let panned = |n: usize| {
            let rect = tree.nodes[n].rect;
            let mut at = tree.nodes[n].parent;
            while at != NONE && !tree.nodes[at as usize].pans {
                at = tree.nodes[at as usize].parent;
            }
            at != NONE && {
                let area = clips[at as usize].intersect(tree.nodes[at as usize].rect);
                let beside = rect.x >= area.right() || rect.right() <= area.x;
                let level = rect.y < area.bottom() && rect.bottom() > area.y;
                area.w > 0.0 && area.h > 0.0 && beside && level
            }
        };
        // A link inside text counts by its own part shown, not its paragraph's.
        let reachable = |&&(id, node): &&(Id, u32)| {
            let n = node as usize;
            let seen = clips[n].intersect(tree.nodes[n].rect);
            layers[n] >= floor
                && (seen.w > 0.0 && seen.h > 0.0 || panned(n))
                && self.link_shown(id, node)
        };
        let all = || self.focusables.iter().filter(reachable).map(|&(id, _)| id);
        let stops = || all().filter(|id| !self.tab_skipped.contains(id));
        // From where the focus is, even on one Tab passes over, as after a click; around the
        // ends, or from them without one.
        let current = self.focus;
        let other = |id: &Id| Some(*id) != current;
        let next = match self.input.shift {
            false => (all().skip_while(other).skip(1))
                .find(|id| !self.tab_skipped.contains(id))
                .or_else(|| stops().next()),
            true => (all()
                .take_while(other)
                .filter(|id| !self.tab_skipped.contains(id)))
            .last()
            .or_else(|| stops().last()),
        };
        // None reachable, or Tab passes over them all.
        if next.is_none() {
            return;
        }
        self.focus = next;
        (self.focus_visible, self.tabbed, self.reveal_focus) = (true, next, true);
    }

    /// Up and Down: cycles through the topmost menu, starting at an end if focus is outside.
    pub(super) fn move_in_menu(&mut self) {
        let step = (self.input.keys.iter()).fold(0i32, |step, key| match key {
            Key::Down => step + 1,
            Key::Up => step - 1,
            _ => step,
        });
        let layer_of = |&(_, node): &(Id, u32)| self.layers[node as usize];
        let floor = self.modal_floor();
        let Some(top) = self
            .menu_items
            .iter()
            .map(layer_of)
            .max()
            .filter(|&layer| step != 0 && layer >= floor)
        else {
            return;
        };
        let items = || self.menu_items.iter().filter(|item| layer_of(item) == top);
        let count = items().count() as i32;
        let current = items().position(|&(id, _)| Some(id) == self.focus);
        let next = match current {
            Some(i) => (i as i32 + step).rem_euclid(count),
            None if step > 0 => 0,
            None => count - 1,
        };
        self.focus = items().nth(next as usize).map(|&(id, _)| id);
        self.focus_visible = true;
        // Scroll the item into view in a tall menu.
        self.reveal_focus = true;
    }

    /// Scrolls enclosing scroll areas minimally to show the focused widget; laid out next pass.
    pub(super) fn reveal_focused(&mut self) {
        let Some(focus) = self.focus else {
            return;
        };
        // Menu items are not tab stops but arrows focus them.
        let mut candidates = self.focusables.iter().chain(&self.menu_items);
        if let Some(&(_, node)) = candidates.find(|&&(id, _)| id == focus) {
            self.reveal_link_or_node(focus, node);
        } else {
            // A row far from view is built only once it has the focus, as the next pass does.
            self.reveal_focus = self.settle;
        }
    }

    /// Scrolls enclosing scroll areas minimally to show widget `id`, if it was declared this
    /// pass; laid out next pass.
    pub(super) fn reveal_widget(&mut self, id: Id) {
        let mut candidates = self.widgets.iter().chain(&self.focusables);
        if let Some(&(_, node)) = candidates.find(|&&(widget, _)| widget == id) {
            self.reveal_link_or_node(id, node);
        }
    }

    /// Scrolls the scroll areas around `node` minimally to show `rect`, part of it.
    pub(super) fn reveal_rect(&mut self, node: u32, mut rect: Rect) {
        /// Margin to the scroll area edge.
        const MARGIN: f32 = 8.0;
        let mut parent = self.tree.nodes[node as usize].parent;
        while parent != NONE {
            let n = &self.tree.nodes[parent as usize];
            // Down and across, for an area that scrolls both ways.
            let own = self.scrollers.iter().filter(|s| s.1 == parent).map(|s| s.0);
            let followed = self.followers.iter().filter(|f| f.1 == parent);
            for id in own.chain(followed.map(|f| super::across(f.0))) {
                let Some(state) = self.scroll.get_mut(&id) else {
                    continue;
                };
                let p = n.style.padding;
                let len = state.viewport;
                let (start, item) = if state.horizontal {
                    (n.rect.x + p.left, (rect.x, rect.w))
                } else {
                    (n.rect.y + p.top, (rect.y, rect.h))
                };
                // Past the end scrolls back; if too big, align the start.
                let before = item.0 - (start + MARGIN);
                let after = item.0 + item.1 - (start + len - MARGIN);
                let delta = if before < 0.0 {
                    before
                } else if after > 0.0 {
                    after.min(before)
                } else {
                    0.0
                };
                let max = (state.extent - len).max(0.0);
                let offset = (state.offset + delta).clamp(0.0, max);
                let moved = offset - state.offset;
                if moved != 0.0 {
                    state.offset = offset;
                    self.inertia.iter_mut().for_each(|i| i.stop(id));
                    self.relayout = true;
                    if state.horizontal {
                        rect.x -= moved;
                    } else {
                        rect.y -= moved;
                    }
                }
            }
            parent = n.parent;
        }
    }
}
