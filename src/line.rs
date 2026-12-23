//! One message: text that wraps, with emotes in it. iced's own rich text has no room for pictures, so
//! each emote is a stretch of spaces in the text, and its picture is drawn over them. That way the
//! text system does all the wrapping, also for Arabic and Hebrew.
use crate::app::Message;
use crate::emotes::{FRAME_MS, Picture};
use crate::view::REGULAR;
use std::{cell::RefCell, collections::HashMap};
use iced::advanced::{Layout, Renderer as _, Shell, Text, Widget, image::{self, Renderer as _}, layout, mouse, renderer, text::{Alignment, Difference, LineHeight, Paragraph as _, Renderer as _, Shaping, Wrapping}, widget::{Tree, tree}};
use iced::{Event, Fill, Font, Length, Point, Rectangle, Shrink, Size, Theme, Vector, alignment, window};
use std::{sync::LazyLock, time::{Duration, Instant}};

pub type Span<'a> = iced::advanced::text::Span<'a, (), Font>;
type Paragraph = <iced::Renderer as iced::advanced::text::Renderer>::Paragraph;

/// Emotes that move all do so on this clock, so the same one looks the same everywhere.
static START: LazyLock<Instant> = LazyLock::new(Instant::now);
/// How wide a space is in the font built in, for a size of 1. Measured for other fonts.
const SPACE: f32 = 0.28;
/// Spaces that a line cannot break at.
const ROOM: &str = "\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}";

/// Pictures on top of each other, over the span with this number.
pub struct Pile<'a> { pub span: usize, pub pictures: Vec<&'a Picture> }
pub struct Line<'a> { pub spans: Vec<Span<'a>>, pub piles: Vec<Pile<'a>>, pub size: f32, pub font: Font, pub moving: bool, pub faded: bool }

/// Enough spaces for a picture this wide.
pub fn room(width: f32, size: f32, font: Font) -> &'static str {
    let count = (width / (space(font) * size)).ceil() as usize;
    &ROOM[..(count * '\u{a0}'.len_utf8()).min(ROOM.len())]
}

/// How wide one unbreakable space is in this font, for a size of 1.
fn space(font: Font) -> f32 {
    if font == REGULAR { return SPACE; }
    thread_local! { static MEASURED: RefCell<HashMap<Font, f32>> = RefCell::default(); }
    MEASURED.with(|m| *m.borrow_mut().entry(font).or_insert_with(|| {
        const COUNT: usize = 20;
        let spaces = "\u{a0}".repeat(COUNT);
        let text = Text { content: spaces.as_str(), bounds: Size::INFINITE, size: 100.0.into(), line_height: LineHeight::default(), font, align_x: Alignment::Default, align_y: alignment::Vertical::Top, shaping: Shaping::Advanced, wrapping: Wrapping::None };
        let width = Paragraph::with_text(text).min_bounds().width / (COUNT as f32 * 100.0);
        // A font without the character would leave no room at all.
        if width > 0.05 { width } else { SPACE }
    }))
}

struct State { spans: Vec<Span<'static>>, paragraph: Paragraph, now: Instant }

impl Widget<Message, Theme, iced::Renderer> for Line<'_> {
    fn tag(&self) -> tree::Tag { tree::Tag::of::<State>() }
    fn state(&self) -> tree::State { tree::State::new(State { spans: Vec::new(), paragraph: Paragraph::default(), now: Instant::now() }) }
    fn size(&self) -> Size<Length> { Size::new(Fill, Shrink) }

    fn layout(&mut self, tree: &mut Tree, _: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        layout::sized(limits, Fill, Shrink, |limits| {
            fn text<T>(content: T, bounds: Size, size: f32, font: Font) -> Text<T, Font> {
                Text { content, bounds, size: size.into(), line_height: LineHeight::default(), font, align_x: Alignment::Default, align_y: alignment::Vertical::Top, shaping: Shaping::Advanced, wrapping: Wrapping::default() }
            }
            let bounds = limits.max();
            // Shaping text is slow, so it happens only when something about it has changed.
            let change = if state.spans == self.spans { state.paragraph.compare(text((), bounds, self.size, self.font)) } else { Difference::Shape };
            match change {
                Difference::None => {}
                Difference::Bounds => state.paragraph.resize(bounds),
                Difference::Shape => {
                    state.paragraph = Paragraph::with_spans(text(&self.spans, bounds, self.size, self.font));
                    state.spans = self.spans.iter().cloned().map(Span::to_static).collect();
                }
            }
            state.paragraph.min_bounds()
        })
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, _: mouse::Cursor, _: &iced::Renderer, _: &mut dyn iced::advanced::Clipboard, shell: &mut Shell<'_, Message>, viewport: &Rectangle) {
        let Event::Window(window::Event::RedrawRequested(now)) = event else { return };
        // Emotes that are scrolled away cost nothing.
        if !self.moving || !layout.bounds().intersects(viewport) { return; }
        let ms = now.saturating_duration_since(*START).as_millis() as u64;
        let next = self.piles.iter().flat_map(|p| &p.pictures).filter(|p| p.is_moving()).map(|p| p.at(ms).1).min();
        if let Some(wait) = next {
            tree.state.downcast_mut::<State>().now = *now;
            // Only at multiples of the shortest time, so that many emotes share one redraw.
            shell.request_redraw_at(*START + Duration::from_millis((ms + wait).next_multiple_of(FRAME_MS.into())));
        }
    }

    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, _: &Theme, style: &renderer::Style, layout: Layout<'_>, _: mouse::Cursor, viewport: &Rectangle) {
        let Some(visible) = layout.bounds().intersection(viewport) else { return };
        let state = tree.state.downcast_ref::<State>();
        let corner = layout.position() - Point::ORIGIN;
        for (n, span) in self.spans.iter().enumerate().filter(|(_, s)| s.strikethrough) {
            for part in state.paragraph.span_bounds(n) {
                let line = Rectangle { x: part.x, y: (part.y + part.height * 0.55).round(), width: part.width, height: 1.0 } + corner;
                renderer.fill_quad(renderer::Quad { bounds: line, ..renderer::Quad::default() }, span.color.unwrap_or(style.text_color));
            }
        }
        let ms = state.now.saturating_duration_since(*START).as_millis() as u64;
        for pile in &self.piles {
            let Some(room) = state.paragraph.span_bounds(pile.span).into_iter().next() else { continue };
            for picture in &pile.pictures {
                let handle = if self.moving { picture.at(ms).0 } else { picture.first() };
                let size = Size::new(picture.width, picture.height);
                let place = Rectangle::new(room.center() - Vector::new(size.width / 2.0, size.height / 2.0), size) + corner;
                renderer.draw_image(image::Image { opacity: if self.faded { 0.35 } else { 1.0 }, ..image::Image::new(handle.clone()) }, place, visible);
            }
        }
        renderer.fill_paragraph(&state.paragraph, layout.position(), style.text_color, visible);
    }
}
impl<'a> From<Line<'a>> for iced::Element<'a, Message> { fn from(line: Line<'a>) -> Self { Self::new(line) } }
