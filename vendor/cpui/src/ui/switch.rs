use std::fmt::Display;
use std::ops::Range;

use super::{Element, Kind, Response, Ui, Widget};
use crate::element::Content;
use crate::input::KeySet;
use crate::style::Style;

/// A switch, declared with [`Ui::switch`].
///
/// # Examples
///
/// ```
/// # let mut sync = true;
/// # cpui::doctest::show(move |ui| {
/// ui.switch(&mut sync, "Sync").tooltip("Keep this device in sync");
/// # });
/// ```
#[derive(Debug)]
pub struct Switch<'v> {
    on: &'v mut bool,
    text: Range<u32>,
}

impl<'a> Ui<'a> {
    /// A switch that toggles `on` when clicked, or with Space while focused.
    ///
    /// # Examples
    ///
    /// ```
    /// # let mut autosave = true;
    /// # cpui::doctest::show(move |ui| {
    /// if ui.switch(&mut autosave, "Autosave").changed() {
    ///     // Store the new setting.
    /// }
    /// # });
    /// ```
    pub fn switch<'u>(
        &'u mut self,
        on: &'u mut bool,
        text: impl Display,
    ) -> Element<'u, 'a, Switch<'u>> {
        let text = self.push_text(text);
        Element::new(self, Switch { on, text })
    }
}

impl Widget for Switch<'_> {
    fn show(self, ui: &mut Ui<'_>) -> Response {
        let id = ui.next_id(Kind::Switch);
        let disabled = ui.disabled;
        let mut response = ui.respond(id);
        let (focused, ring) = ui.take_focus(id, KeySet::ACTIVATE);
        if response.clicked || ui.activated(focused) {
            *self.on = !*self.on;
            response.changed = true;
        }
        let theme = ui.ctx.theme;
        let on = ui.ctx.animate(id, 0, if *self.on { 1.0 } else { 0.0 });
        // Kept only while they move or are on, unlike `animate`.
        let hover = ui.ctx.fade(id, 1, response.hovered && !disabled, 1.0);
        let press = ui.ctx.fade(id, 2, response.pressed && !disabled, 1.0);
        let style = Style::row().gap(8).dimmed(&theme, disabled);
        let node = ui.open(style, Content::Box);
        ui.interactive(id, node);
        ui.leaf(
            // The ring goes around the track, not the label.
            Style::default().w(36).h(20).rounded(10).focus_ring(&theme, ring),
            (0.0, 0.0),
            Content::Switch { on, hover, press },
        );
        ui.text_leaf_range(self.text.clone(), theme.font_size, theme.foreground, false);
        ui.ctx.tree.close();
        let access = ui.describe(id, node, accesskit::Role::Switch);
        (access.label, access.toggled) = (self.text, Some(*self.on));
        access.disabled = disabled;
        response
    }
}
