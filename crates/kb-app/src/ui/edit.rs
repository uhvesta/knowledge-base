//! Editing the note in place, in source preview: click a block and its
//! markdown opens where it was drawn, or click under the last block to add
//! a paragraph. Leaving the field, or Cmd-Enter, saves it; Escape puts it
//! back as it was.

use std::ops::Range;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use gpui_kit::component::input::{InputEvent, Position, Textarea, TextareaState};

use super::Workspace;
use crate::markdown::Block;
use crate::model::{Action, Route};
use crate::theme::*;

/// The field over one block of the open note.
pub(super) struct BlockEditor {
    pub note: String,
    /// The block's index, or the number of blocks for a new paragraph.
    pub index: usize,
    /// The block's markdown in the body, and what it read.
    range: Range<usize>,
    original: String,
    pub input: Entity<TextareaState>,
    look: Look,
    _subscription: Subscription,
}

impl BlockEditor {
    /// Where the block's markdown was in the body when its field opened.
    pub(super) fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// What the block's markdown read when its field opened.
    pub(super) fn original(&self) -> &str {
        &self.original
    }
}

/// How the field's text is drawn: like the block it stands for.
#[derive(Clone, Copy)]
enum Look {
    Text(f32),
    Code,
}

fn look(block: Option<&Block>) -> Look {
    match block {
        Some(Block::Heading { level, .. }) => Look::Text(match level {
            1 => 22.,
            2 => 17.,
            3 => 15.,
            _ => 14.,
        }),
        Some(Block::Code { .. } | Block::Flowchart { .. }) => Look::Code,
        _ => Look::Text(14.),
    }
}

impl Workspace {
    /// Opens block `index` of the open note for editing, or a new paragraph
    /// at the end when `index` is past the last block.
    pub(super) fn edit_block(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.as_ref().is_some_and(|e| e.index == index) {
            return;
        }
        self.commit_block(cx);
        // Parsed again if that save changed the body.
        self.blocks();
        let Some(parsed) = &self.parsed else {
            return;
        };
        let (range, look) = match parsed.ranges.get(index) {
            Some(range) => (range.clone(), look(parsed.blocks.get(index))),
            None => (parsed.body.len()..parsed.body.len(), Look::Text(14.)),
        };
        let note = parsed.id.clone();
        let original = parsed.body.get(range.clone()).unwrap_or_default().to_string();
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .soft_wrap(true)
                .auto_grow(1, 40)
                .default_value(original.clone())
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Blur => this.commit_block(cx),
            InputEvent::PressEnter { secondary: true, .. } => {
                this.commit_block(cx);
                this.focus.focus(window, cx);
            }
            _ => {}
        });
        // The cursor goes at the end of the text.
        let line = original.lines().count().saturating_sub(1);
        let column = original.lines().last().map_or(0, |l| l.encode_utf16().count());
        input.update(cx, |input, cx| {
            input.set_cursor_position(Position::new(line as u32, column as u32), window, cx)
        });
        self.selection = None;
        self.editing = Some(BlockEditor {
            note,
            index,
            range,
            original,
            input,
            look,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Saves the block being edited, if it changed, and closes its field.
    pub(super) fn commit_block(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editing.take() else {
            return;
        };
        let text = editor.input.read(cx).value().to_string();
        if text != editor.original {
            self.send(
                Action::EditBlock {
                    note: editor.note,
                    range: editor.range,
                    original: editor.original,
                    text,
                },
                cx,
            );
        }
        cx.notify();
    }

    /// Closes the block's field without saving. True if one was open.
    pub(super) fn cancel_block(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.editing.take().is_none() {
            return false;
        }
        self.focus.focus(window, cx);
        cx.notify();
        true
    }

    /// Saves and closes the block's field once its note no longer shows
    /// rendered.
    pub(super) fn sync_editing(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.editing.as_ref().map(|e| e.note.clone()) else {
            return;
        };
        let shown = self.store.with_state(|s| {
            s.route == Route::Note
                && s.note_mode() == crate::model::NoteMode::Preview
                && s.open_detail().is_some_and(|d| d.view.note.id == note)
        });
        if !shown {
            self.commit_block(cx);
        }
    }

    /// The text in the block's field, while one is open.
    pub fn editing_text(&self, cx: &gpui_kit::App) -> Option<String> {
        self.editing.as_ref().map(|e| e.input.read(cx).value().to_string())
    }
}

/// The field, drawn where its block was.
pub(super) fn field(editor: &BlockEditor) -> AnyElement {
    let (font, size) = match editor.look {
        Look::Text(size) => (sans(), size),
        Look::Code => (mono(), 12.5),
    };
    div()
        .id("block-editor")
        .test_support()
        .mx(px(-9.))
        .child(
            Textarea::new(&editor.input)
                .accessibility_id("block-input")
                .aria_label("Edit block")
                .appearance(false)
                .px(px(8.))
                .py(px(6.))
                .rounded(px(6.))
                .border_1()
                .border_color(color(ACCENT))
                .bg(color(WHITE))
                .font_family(font)
                .text_size(px(size))
                .line_height(relative(1.6))
                .text_color(color(TEXT)),
        )
        .into_any_element()
}

/// A block of the note in source preview, which opens for editing on a
/// click.
pub(super) fn editable(index: usize, block: AnyElement, cx: &mut Context<Workspace>) -> AnyElement {
    div()
        .id(SharedString::from(format!("block-{index}")))
        .test_support()
        .cursor(CursorStyle::IBeam)
        .rounded(px(4.))
        .hover(|s| s.bg(color(HOVER)))
        // On the release: the press focuses the window's own view.
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseUpEvent, window, cx| this.edit_block(index, window, cx)),
        )
        .child(block)
        .into_any_element()
}

/// The space under the last block: a click there starts a new paragraph.
pub(super) fn end(blocks: usize, empty: bool, cx: &mut Context<Workspace>) -> AnyElement {
    div()
        .id("note-end")
        .test_support()
        .aria_label("Add a paragraph")
        .min_h(px(if empty { 120. } else { 56. }))
        .cursor(CursorStyle::IBeam)
        .text_size(px(14.))
        .text_color(color(MUTED))
        .when(empty, |d| d.child("Click to start writing."))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.edit_block(blocks, window, cx)))
        .into_any_element()
}
