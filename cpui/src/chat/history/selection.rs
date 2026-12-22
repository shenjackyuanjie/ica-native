//! 多选模式下，消息列表的左键按下只在点选和框选之间二选一。

use cpui::{Rect, Response, Sizing, Ui};

use crate::chat::message_ops::Selection;

#[derive(Clone, Copy)]
struct Press {
    origin: (f32, f32),
    message: Option<u64>,
    dragging: bool,
}

pub fn update(
    ui: &mut Ui<'_>,
    list: &Response,
    rows: &[(u64, Rect)],
    selection: &mut Selection,
    menu_open: bool,
) {
    if !selection.active() {
        return;
    }
    let viewport = ui.scroll_viewport(list).unwrap_or_default();
    // 多选时列表为滚动条留槽；仅消息行占据的宽度属于选择区。
    let right = rows
        .iter()
        .map(|(_, rect)| rect.right())
        .fold(viewport.x, f32::max);
    let area = viewport.intersect(Rect::new(
        viewport.x,
        viewport.y,
        right - viewport.x,
        viewport.h,
    ));
    let hit = |(x, y)| {
        rows.iter()
            .find(|(_, row)| row.intersect(area).contains(x, y))
            .map(|(id, _)| *id)
    };
    let input = ui.input();
    let (pressed, released, down, at) = (input.pressed, input.released, input.down, input.pointer);
    let cancel =
        menu_open || input.cancel || input.touch || input.scroll != 0.0 || input.scroll_x != 0.0;
    let start = list.pressed() || (released && !down && list.hovered());
    let (rect, changed) = ui.local_mut(
        "message-selection",
        || None::<Press>,
        |state| {
            let Some(at) = at.filter(|_| !cancel) else {
                *state = None;
                return (None, false);
            };
            let begin = || {
                (start && area.contains(at.0, at.1)).then(|| Press {
                    origin: at,
                    message: hit(at),
                    dragging: false,
                })
            };
            if pressed && !(released && down) {
                *state = begin();
            }
            let Some(press) = state else {
                return (None, false);
            };
            let (dx, dy) = ((at.0 - press.origin.0).abs(), (at.1 - press.origin.1).abs());
            press.dragging |= dx.max(dy) >= 4.0;
            // 一条竖直拖动也应框住经过的消息；至少保留一逻辑像素宽。
            let rect = Rect::new(
                at.0.min(press.origin.0),
                at.1.min(press.origin.1),
                dx.max(1.0),
                dy.max(1.0),
            )
            .intersect(area);
            if released {
                let dragging = press.dragging;
                let message = press.message;
                *state = if down && pressed { begin() } else { None };
                let mut changed = false;
                if dragging {
                    for &(id, row) in rows {
                        let overlap = rect.intersect(row);
                        if overlap.w > 0.0 && overlap.h > 0.0 {
                            changed |= selection.ids.insert(id);
                        }
                    }
                } else if let Some(id) = message.filter(|&id| hit(at) == Some(id)) {
                    selection.toggle(id);
                    changed = true;
                }
                (None, changed)
            } else if !down {
                *state = None;
                (None, false)
            } else {
                (press.dragging.then_some(rect), false)
            }
        },
    );
    if changed {
        ui.request_repaint();
    }
    // 被动画布不会改变消息的行高，不会接收鼠标或滚轮事件。
    ui.column().absolute().inset(0).children(|ui| {
        ui.canvas(Sizing::FILL, Sizing::FILL)
            .pointer_events_none()
            .paint(|p| {
                let Some(rect) = rect.filter(|rect| rect.w > 0.0 && rect.h > 0.0) else {
                    return;
                };
                let bounds = p.response().rect();
                let local = Rect::new(rect.x - bounds.x, rect.y - bounds.y, rect.w, rect.h);
                let accent = p.theme().accent;
                let border = 1.0_f32.min(local.w).min(local.h);
                p.rect(local, accent.alpha(0.18));
                for y in [local.y, local.bottom() - border] {
                    p.rect(Rect::new(local.x, y, local.w, border), accent);
                }
                for x in [local.x, local.right() - border] {
                    p.rect(Rect::new(x, local.y, border, local.h), accent);
                }
            });
    });
}
