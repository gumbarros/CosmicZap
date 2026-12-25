//! Keyboard and screen-reader navigation for long lists such as the messages.
//!
//! A list is one focusable container: Tab reaches it once, and the arrows
//! move a cursor among its items. The current item is exposed to AccessKit as
//! the container's active descendant rather than by moving egui focus, so
//! focus never names a row that a later frame skips laying out.

use egui::accesskit::{Rect as AkRect, Role};

pub use cosmiczap_engine::list_nav::{Step, step};

/// A rect in AccessKit's physical pixels.
fn bounds(rect: egui::Rect, ppp: f32) -> AkRect {
    AkRect {
        x0: f64::from(rect.min.x * ppp),
        y0: f64::from(rect.min.y * ppp),
        x1: f64::from(rect.max.x * ppp),
        y1: f64::from(rect.max.y * ppp),
    }
}

/// The focusable list widget: one Tab stop whose node is a labelled ListBox.
///
/// It senses focus only, never clicks, hovers or drags, so every widget in
/// the list keeps its pointer behaviour. Its node is created here, before the
/// rows, so rows that name it as their accessibility parent attach to it.
/// `label` is asked only while a screen reader is attached and the list is
/// drawn visibly, after `interact` has given the node its place in the tree:
/// a node made before that would hang from the window, and one made in a
/// hidden pass would have no role.
pub fn container(
    ui: &mut egui::Ui,
    id: egui::Id,
    rect: egui::Rect,
    label: impl FnOnce() -> String,
    len: usize,
) -> egui::Response {
    let response = ui.interact(rect, id, egui::Sense::focusable_noninteractive());
    outline_only(ui.ctx(), id);
    if ui.ctx().accesskit_node_builder(id, |_| ()).is_some() {
        let label = label();
        let ppp = ui.ctx().pixels_per_point();
        ui.ctx().accesskit_node_builder(id, |node| {
            node.set_role(Role::ListBox);
            node.set_label(label);
            node.set_size_of_set(len);
            node.set_bounds(bounds(rect, ppp));
        });
    }
    if response.has_focus() {
        // The arrows move the cursor, not egui's focus. Tab and Escape keep
        // their usual meaning.
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: false,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: false,
                },
            );
        });
    }
    response
}

/// The builder of a row's `Ui` in the list `list`: the row's node is an item
/// of the list's node rather than of the containers in between, and the
/// row's ids come from `salt` alone, as with `id_salt`. Unlike `id_salt`,
/// which leaves the row's own node id counting the rows drawn before it, the
/// node id is fixed too: a list that lays out only the rows near the view
/// would otherwise rename its current row whenever that count changes, and
/// a screen reader would hear the same item again.
pub fn row_builder(
    ui: &egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    list: egui::Id,
) -> egui::UiBuilder {
    // `id_salt` hashes its salt into an `IdSalt` before combining it with
    // the `Ui`'s id: the same here keeps the row's `Ui` id, and every id
    // made from it, as it was. Automatic ids inside the row now come from
    // the fixed id too, so they no longer shift either.
    egui::UiBuilder::new()
        .scope_id(ui.make_persistent_id(egui::IdSalt::new(salt)))
        .accessibility_parent(list)
}

/// Sets `active_descendant` on the container to `row`. Callers pass only a
/// row whose node was created in this pass: AccessKit must never be told
/// about a node that is not in the tree it receives.
pub fn set_active(ctx: &egui::Context, container: egui::Id, row: Option<egui::Id>) {
    let Some(row) = row else {
        return;
    };
    ctx.accesskit_node_builder(container, |node| {
        node.set_active_descendant(row.accesskit_id());
    });
}

/// Turns a row Ui's node into a ListBoxOption at `index` of `len`. `selected`
/// is for lists with a selection; messages pass `None`.
pub fn mark_row(
    ctx: &egui::Context,
    row: egui::Id,
    label: String,
    index: usize,
    len: usize,
    rect: egui::Rect,
    selected: Option<bool>,
) {
    let ppp = ctx.pixels_per_point();
    ctx.accesskit_node_builder(row, |node| {
        node.set_role(Role::ListBoxOption);
        node.set_label(label);
        node.set_position_in_set(index);
        node.set_size_of_set(len);
        node.set_bounds(bounds(rect, ppp));
        if let Some(selected) = selected {
            node.set_selected(selected);
        }
    });
}

fn outline_only_id(id: egui::Id) -> egui::Id {
    id.with("outline-only")
}

/// Marks `id` as a widget whose focus ring is drawn only through
/// `theme::focus_outline`, around its current item, and never around the
/// widget's own rect. Registered each frame the widget is drawn.
pub fn outline_only(ctx: &egui::Context, id: egui::Id) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|data| data.insert_temp(outline_only_id(id), frame));
}

/// Whether `id` was registered with [`outline_only`] this frame.
pub fn is_outline_only(ctx: &egui::Context, id: egui::Id) -> bool {
    ctx.data(|data| data.get_temp::<u64>(outline_only_id(id))) == Some(ctx.cumulative_frame_nr())
}

/// Whether `id` was registered with [`outline_only`] this frame or the one
/// before: what a check at the start of a frame, before the widget is drawn
/// again, can see.
pub fn was_outline_only(ctx: &egui::Context, id: egui::Id) -> bool {
    let frame = ctx.cumulative_frame_nr();
    ctx.data(|data| data.get_temp::<u64>(outline_only_id(id)))
        .is_some_and(|registered| registered + 1 >= frame)
}

/// The keys a focused list consumes: the arrows, Home, End, PgUp and PgDn
/// without modifiers. Returns this frame's first one as a step, and cancels
/// the focus move egui chose for an arrow at the start of the frame. `page`
/// gives the rows a page key moves; it is asked only when PgUp or PgDn was
/// taken, so the frames without one do not work it out.
pub fn take_step(ctx: &egui::Context, page: impl FnOnce() -> usize) -> Option<Step> {
    let mut found = None;
    ctx.input_mut(|input| {
        for (key, step) in [
            (egui::Key::ArrowUp, Step::Previous),
            (egui::Key::ArrowDown, Step::Next),
            (egui::Key::Home, Step::First),
            (egui::Key::End, Step::Last),
            (egui::Key::PageUp, Step::PageUp(0)),
            (egui::Key::PageDown, Step::PageDown(0)),
        ] {
            if found.is_none() && crate::ui::keys::take_plain(input, key) {
                found = Some(step);
            }
        }
    });
    if found.is_some() {
        ctx.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }
    // Outside the input lock: `page` may read the context.
    found.map(|step| match step {
        Step::PageUp(_) => Step::PageUp(page()),
        Step::PageDown(_) => Step::PageDown(page()),
        other => other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list's node hangs from the node of the Ui around it, and its
    /// label is worked out then; a hidden list has no node and no label.
    #[test]
    fn the_container_node_has_its_place_and_none_while_hidden() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let id = egui::Id::unique("list");
        let list = id.accesskit_id();
        let run = |hidden: bool| {
            let mut asked = false;
            let mut outer = None;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let builder = egui::UiBuilder::new().id_salt("outer");
                let builder = if hidden { builder.invisible() } else { builder };
                ui.scope_builder(builder, |ui| {
                    // A node of its own, as the conversation around the
                    // message list has.
                    outer = Some(ui.unique_id().accesskit_id());
                    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                        node.set_role(Role::GenericContainer);
                    });
                    let rect = ui.max_rect();
                    container(
                        ui,
                        id,
                        rect,
                        || {
                            asked = true;
                            "Messages".to_owned()
                        },
                        3,
                    );
                });
            });
            output.textures_delta.clear();
            let tree = output
                .platform_output
                .accesskit_update
                .expect("accessibility tree");
            (tree, asked, outer.expect("drawn"))
        };
        let (tree, asked, outer) = run(false);
        assert!(asked);
        let parent = tree
            .nodes
            .iter()
            .find(|(_, node)| node.children().contains(&list))
            .map(|(id, _)| *id);
        assert_eq!(parent, Some(outer), "under the Ui around it");
        let (_, node) = tree.nodes.iter().find(|(node, _)| *node == list).unwrap();
        assert_eq!(node.role(), Role::ListBox);
        assert_eq!(node.label(), Some("Messages"));
        let (tree, asked, _) = run(true);
        assert!(!asked, "no label for a hidden list");
        assert!(
            tree.nodes.iter().all(|(node, _)| *node != list),
            "no node for a hidden list"
        );
    }

    /// The page size is worked out only for a page key.
    #[test]
    fn only_a_page_key_asks_for_the_page_size() {
        let ctx = egui::Context::default();
        let press = |key| {
            let mut asked = 0;
            let mut step = None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ui| {
                    step = take_step(ui.ctx(), || {
                        asked += 1;
                        7
                    });
                },
            );
            output.textures_delta.clear();
            (step, asked)
        };
        assert_eq!(press(egui::Key::ArrowDown), (Some(Step::Next), 0));
        assert_eq!(press(egui::Key::End), (Some(Step::Last), 0));
        assert_eq!(press(egui::Key::PageDown), (Some(Step::PageDown(7)), 1));
        assert_eq!(press(egui::Key::PageUp), (Some(Step::PageUp(7)), 1));
        assert_eq!(press(egui::Key::A), (None, 0));
    }
}
