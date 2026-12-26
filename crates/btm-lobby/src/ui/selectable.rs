//! Text that can be selected with the mouse and copied, which iced's own can't.

use iced::advanced::graphics::text::Paragraph;
use iced::advanced::graphics::text::cosmic_text::{Affinity, Buffer, Cursor};
use iced::advanced::layout::{self, Layout};
use iced::advanced::mouse::{self, Click, click::Kind};
use iced::advanced::widget::{self, Operation, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, clipboard, renderer};
use iced::keyboard::{self, Modifiers};
use iced::widget::Text;
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};

use crate::theme;

/// `words` as they are, to select by dragging over them. A double click takes a word, which is
/// all up to the next space, so also a path, an address or a code; a third one takes the line.
pub fn selectable<'a, M: 'a>(words: Text<'a>) -> Element<'a, M> {
    Element::new(Selectable {
        words: words.into(),
    })
}

struct Selectable<'a, M> {
    /// Always a [`Text`], whose state is read below.
    words: Element<'a, M>,
}

/// From one place in the words to another that isn't before it.
type Piece = (Cursor, Cursor);

#[derive(Default)]
struct State {
    /// The words the rest is about: others that take their place start with nothing selected.
    of: String,
    selected: Option<Piece>,
    /// What the press that started the selection took, which dragging adds to.
    pressed: Option<(Kind, Piece)>,
    click: Option<Click>,
    modifiers: Modifiers,
}

fn paragraph(tree: &Tree) -> &widget::text::State<Paragraph> {
    tree.children[0].state.downcast_ref()
}

/// What a press at `at` takes.
fn piece(buffer: &Buffer, kind: Kind, at: Cursor) -> Piece {
    let line = buffer.lines.get(at.line).map_or("", |l| l.text());
    let (start, end) = match kind {
        Kind::Single => (at.index, at.index),
        Kind::Double => word(line, at.index),
        Kind::Triple => (0, line.len()),
    };
    // where a line wraps, one place is both the end of a row and the start of the next
    (
        Cursor::new_with_affinity(at.line, start, Affinity::After),
        Cursor::new_with_affinity(at.line, end, Affinity::Before),
    )
}

/// The word at a place in a line, without the punctuation of the sentence it is in.
fn word(line: &str, at: usize) -> (usize, usize) {
    let (before, after) = line.split_at(at);
    let start = before.rfind(char::is_whitespace).map_or(0, |i| {
        i + before[i..].chars().next().map_or(0, char::len_utf8)
    });
    let end = after
        .find(char::is_whitespace)
        .map_or(line.len(), |i| at + i);
    let around = |c: char| ".,;:!?()[]{}<>\"'“”‘’…".contains(c);
    let whole = &line[start..end];
    let from = start + whole.len() - whole.trim_start_matches(around).len();
    let to = from + whole.trim_matches(around).len();
    if from < to { (from, to) } else { (start, end) }
}

/// The words of a piece, with a line end between two lines.
fn words_of(buffer: &Buffer, (start, end): Piece) -> String {
    let lines = buffer.lines.iter().enumerate();
    let lines = lines.skip(start.line).take(end.line - start.line + 1);
    let parts = lines.map(|(i, line)| {
        let line = line.text();
        let from = if i == start.line { start.index } else { 0 };
        let to = if i == end.line { end.index } else { line.len() };
        line.get(from..to).unwrap_or_default()
    });
    parts.collect::<Vec<_>>().join("\n")
}

impl State {
    fn is_empty(&self) -> bool {
        self.selected.is_none_or(|(a, b)| same_place(a, b))
    }
}

fn same_place(a: Cursor, b: Cursor) -> bool {
    (a.line, a.index) == (b.line, b.index)
}

impl<M> Widget<M, Theme, Renderer> for Selectable<'_, M> {
    fn size(&self) -> Size<Length> {
        self.words.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.words.as_widget().size_hint()
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.words)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.words));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let words = self.words.as_widget_mut();
        let node = words.layout(&mut tree.children[0], renderer, limits);
        let now = paragraph(tree).content();
        if tree.state.downcast_ref::<State>().of != now {
            let of = now.to_string();
            let state = tree.state.downcast_mut::<State>();
            (state.of, state.selected, state.pressed) = (of, None, None);
        }
        node
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<State>();
        if let Some((start, end)) = state.selected.filter(|_| !state.is_empty()) {
            for run in paragraph(tree).raw().buffer().layout_runs() {
                let Some((x, width)) = run.highlight(start, end).filter(|(_, w)| *w > 0.0) else {
                    continue;
                };
                let row = Rectangle {
                    x,
                    y: run.line_top,
                    width,
                    height: run.line_height,
                };
                let quad = renderer::Quad {
                    bounds: row + Vector::new(bounds.x, bounds.y),
                    ..renderer::Quad::default()
                };
                renderer.fill_quad(quad, theme::selection(theme));
            }
        }
        let words = self.words.as_widget();
        let tree = &tree.children[0];
        words.draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let words = self.words.as_widget_mut();
        words.operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _: &Rectangle,
    ) {
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();
        let words = children[0]
            .state
            .downcast_ref::<widget::text::State<Paragraph>>();
        let buffer = words.raw().buffer();
        let bounds = layout.bounds();
        let before = state.selected;
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let over = cursor.position_over(bounds);
                let at = over.and_then(|p| buffer.hit(p.x - bounds.x, p.y - bounds.y));
                if let (Some(p), Some(at)) = (over, at) {
                    let click = Click::new(p, mouse::Button::Left, state.click);
                    let taken = piece(buffer, click.kind(), at);
                    state.click = Some(click);
                    match state.selected {
                        Some((start, end)) if state.modifiers.shift() => {
                            // the end that stays is the one further from the press
                            let kept = if at < start { end } else { start };
                            let kept = piece(buffer, Kind::Single, kept);
                            state.pressed = Some((Kind::Single, kept));
                            state.selected = Some(joined(kept, taken));
                        }
                        _ => {
                            state.pressed = Some((click.kind(), taken));
                            state.selected = Some(taken);
                        }
                    }
                    shell.capture_event();
                } else {
                    (state.selected, state.pressed) = (None, None);
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.pressed = None;
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                // on past the edges too, where the pointer counts as over something else
                if let Some((kind, pressed)) = state.pressed
                    && let Some(p) = cursor.land().position()
                    && let Some(at) = buffer.hit(p.x - bounds.x, p.y - bounds.y)
                {
                    state.selected = Some(joined(pressed, piece(buffer, kind, at)));
                }
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(now)) => state.modifiers = *now,
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                ..
            }) if modifiers.command() && !state.is_empty() && !shell.is_event_captured() => {
                match key.to_latin(*physical_key) {
                    Some('c') => {
                        let selected = state.selected.map(|s| words_of(buffer, s));
                        clipboard.write(clipboard::Kind::Standard, selected.unwrap_or_default());
                        shell.capture_event();
                    }
                    Some('a') => {
                        let last = buffer.lines.len().saturating_sub(1);
                        let [(start, _), (_, end)] =
                            [0, last].map(|l| piece(buffer, Kind::Triple, Cursor::new(l, 0)));
                        state.selected = Some((start, end));
                        shell.capture_event();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        if state.selected != before {
            shell.request_redraw();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        let dragged = tree.state.downcast_ref::<State>().pressed.is_some();
        if dragged || cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::default()
        }
    }
}

/// From the start of the first of two pieces to the end of the last.
fn joined(a: Piece, b: Piece) -> Piece {
    (a.0.min(b.0), a.1.max(b.1))
}

#[cfg(test)]
mod tests {
    use iced::widget::{column, container, text, text::Wrapping};
    use iced::{Point, Settings, mouse::Cursor as Pointer};
    use iced_test::runtime::user_interface::{Cache, UserInterface};

    use super::*;

    /// What was copied last.
    #[derive(Default)]
    struct Board(Option<String>);

    impl Clipboard for Board {
        fn read(&self, _: clipboard::Kind) -> Option<String> {
            self.0.clone()
        }

        fn write(&mut self, _: clipboard::Kind, contents: String) {
            self.0 = Some(contents);
        }
    }

    /// A window with one text, which can change.
    struct Window {
        renderer: Renderer,
        cache: Cache,
        board: Board,
        says: String,
        width: f32,
    }

    impl Window {
        fn new(says: &str, width: f32) -> Self {
            use iced::advanced::renderer::Headless;
            let font = Settings::default().default_font;
            let new = <Renderer as Headless>::new(font, 16.into(), Some("tiny-skia"));
            Self {
                renderer: iced::futures::executor::block_on(new).unwrap(),
                cache: Cache::new(),
                board: Board::default(),
                says: says.into(),
                width,
            }
        }

        fn send(&mut self, at: Point, events: &[Event]) {
            let words = text(self.says.clone()).wrapping(Wrapping::WordOrGlyph);
            let page: Element<'_, ()> =
                container(column![selectable(words)].width(self.width)).into();
            let mut ui = UserInterface::build(
                page,
                Size::new(800.0, 600.0),
                std::mem::take(&mut self.cache),
                &mut self.renderer,
            );
            let pointer = Pointer::Available(at);
            let _ = ui.update(
                events,
                pointer,
                &mut self.renderer,
                &mut self.board,
                &mut Vec::new(),
            );
            self.cache = ui.into_cache();
        }

        fn press(&mut self, at: Point) {
            let button = mouse::Button::Left;
            self.send(at, &[Event::Mouse(mouse::Event::ButtonPressed(button))]);
        }

        fn release(&mut self, at: Point) {
            let button = mouse::Button::Left;
            self.send(at, &[Event::Mouse(mouse::Event::ButtonReleased(button))]);
        }

        fn drag(&mut self, from: Point, to: Point) {
            self.press(from);
            let moved = mouse::Event::CursorMoved { position: to };
            self.send(to, &[Event::Mouse(moved)]);
            self.release(to);
        }

        fn key(&mut self, c: &str, code: keyboard::key::Code) {
            let key = keyboard::Key::Character(c.into());
            let pressed = keyboard::Event::KeyPressed {
                key: key.clone(),
                modified_key: key,
                physical_key: keyboard::key::Physical::Code(code),
                location: keyboard::Location::Standard,
                modifiers: Modifiers::COMMAND,
                text: None,
                repeat: false,
            };
            self.send(Point::ORIGIN, &[Event::Keyboard(pressed)]);
        }

        /// What Ctrl+C puts on the clipboard, if anything.
        fn copied(&mut self) -> Option<String> {
            self.board.0 = None;
            self.key("c", keyboard::key::Code::KeyC);
            self.board.0.take()
        }
    }

    const FAR: Point = Point::new(790.0, 590.0);
    const START: Point = Point::new(0.0, 5.0);

    #[test]
    fn what_is_dragged_over_is_copied() {
        let mut w = Window::new("exit code 0xC0000005", 700.0);
        assert_eq!(w.copied(), None, "nothing is selected");
        w.drag(START, FAR);
        assert_eq!(w.copied().as_deref(), Some("exit code 0xC0000005"));
        w.drag(FAR, FAR);
        assert_eq!(w.copied(), None, "a press elsewhere lets go of it");
        w.drag(Point::new(300.0, 5.0), START);
        assert_eq!(w.copied(), None, "a press beside the words is elsewhere");
    }

    #[test]
    fn a_double_click_takes_a_word_and_a_third_the_line() {
        let mut w = Window::new("(0x80070057) is what it said\nand more", 700.0);
        let at = Point::new(40.0, 5.0);
        for (i, taken) in ["", "0x80070057", "(0x80070057) is what it said"]
            .into_iter()
            .enumerate()
        {
            w.press(at);
            w.release(at);
            assert_eq!(w.copied().unwrap_or_default(), taken, "click {}", i + 1);
        }
        w.key("a", keyboard::key::Code::KeyA);
        let all = "(0x80070057) is what it said\nand more";
        assert_eq!(w.copied().as_deref(), Some(all));
    }

    #[test]
    fn text_that_wraps_or_isnt_latin_is_copied_whole() {
        let says = "Не удалось: файл «матч.log» не найден, пожалуйста, попробуйте ещё раз";
        let mut w = Window::new(says, 120.0);
        w.drag(START, FAR);
        assert_eq!(w.copied().as_deref(), Some(says));
        // Ctrl+C on a keyboard whose C key types another letter
        w.board.0 = None;
        w.key("с", keyboard::key::Code::KeyC);
        assert_eq!(w.board.0.as_deref(), Some(says));
    }

    #[test]
    fn other_words_in_the_same_place_start_unselected() {
        let mut w = Window::new("one\ntwo\nthree", 700.0);
        w.drag(START, FAR);
        w.says = "another".into();
        assert_eq!(w.copied(), None);
        w.drag(START, FAR);
        assert_eq!(w.copied().as_deref(), Some("another"));
        // the same words in a narrower window keep it
        w.width = 30.0;
        assert_eq!(w.copied().as_deref(), Some("another"));
    }

    #[test]
    fn a_word_is_all_up_to_the_spaces_but_the_punctuation_around_it() {
        let of = |line: &str, at: &str| {
            let (from, to) = word(line, line.find(at).unwrap());
            line[from..to].to_string()
        };
        let path = r"C:\Users\me\btm-20261224.log";
        assert_eq!(of(&format!("see {path}."), "btm-"), path);
        assert_eq!(
            of("wss://relay.example/ (down)", "relay"),
            "wss://relay.example/"
        );
        assert_eq!(of("wss://relay.example/ (down)", "down"), "down");
        assert_eq!(of("a … b", "…"), "…");
        assert_eq!(word("", 0), (0, 0));
        assert_eq!(word("a\u{3000}b", 4), (4, 5), "a wide space");
    }
}
