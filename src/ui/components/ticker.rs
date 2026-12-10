// SPDX-License-Identifier: GPL-3.0-only
//! The live transcript: the words of the dictation under way, along the
//! panel like a caption.
//!
//! The words hold still while they're read. Each new word appears in place
//! after the last, fading in. When the next one wouldn't fit, the line moves
//! over once, by whole words: about a third of it, or to the end of a phrase
//! if one ends near there, slides out at the left, fading away, and the rest
//! comes to rest at the left end, with room after it for the words to come.
//! Then it holds still again.
//!
//! A realtime model may still change its last few words, so those are drawn
//! fainter until they hold, then come up to full strength. A change redraws
//! only the words it changed, in place: the words before it don't move.
//!
//! The words are drawn as their glyphs' outlines, in the panel's text color
//! and the interface font, as the clock beside them is, so they read as
//! part of the panel, and at the clock's size.
use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::Duration;

use cosmic::{
    Element, Renderer, Theme,
    iced::{
        Color, Point, Rectangle, Size,
        advanced::{graphics::text::Paragraph, text::Paragraph as _},
        alignment::Vertical,
        core::{
            Pixels, mouse,
            text::{Alignment, Ellipsize, LineHeight, Shaping, Text as Measured, Wrapping},
        },
        time::Instant,
        widget::{
            Canvas,
            canvas::{
                Fill, Frame, Geometry, Gradient, Path, Program, Text, gradient::Linear, stroke,
            },
        },
    },
};

use crate::app::Message;

/// How far the fade at the left edge runs, in ems: a short word's width.
/// The words that leave the line fade out across it.
const FADE_EM: f32 = 1.25;

/// How far the words keep off each end of the box, in ems: a letter that
/// reached the edge would show cut through.
const MARGIN_EM: f32 = 0.25;

/// How much short of the right end a line must stop to fit, in ems: what
/// a word measures and what it draws at another size may differ by a hair,
/// and a letter past the end isn't drawn.
const FIT_SLACK_EM: f32 = 0.1;

/// The size text is measured at, in pixels. Widths are kept in ems, which
/// hold at any size, so the ticker needn't know the panel's to measure.
const MEASURE_PX: f32 = 64.0;

/// How long a new word takes to fade in: quick, so it reads as it's said,
/// slow enough not to blink.
const FADE_IN: Duration = Duration::from_millis(140);

/// How long the line takes to move over when it's full: one short glide,
/// easing out, so the eye can follow where the words went.
const SHIFT: Duration = Duration::from_millis(220);

/// How full the line is just after it moves over, against the room: the
/// rest is left for the words to come, so it needn't move again right away.
const REFILL: f32 = 2.0 / 3.0;

/// How far from where [`REFILL`] would start the line a phrase may start,
/// against the room, and the line start there instead: a line reads better
/// from the start of a phrase.
const PHRASE_REACH: f32 = 1.0 / 6.0;

/// How many of the last words may still be tentative: a realtime model
/// changes its mind about the last few words, not the ones before.
const TENTATIVE_WORDS: usize = 3;

/// How many previews in a row a word must come through unchanged to hold.
const STEADY_PREVIEWS: u32 = 2;

/// How long a word must go unchanged to hold, however few previews came:
/// a pause in the speech settles the words before it.
const STEADY_FOR: Duration = Duration::from_millis(1200);

/// How strong a tentative word is drawn, against a word that holds.
const TENTATIVE_ALPHA: f32 = 0.55;

/// How long a word that holds takes to come up to full strength.
const FIRM_UP: Duration = Duration::from_millis(150);

/// One word of the line.
#[derive(Debug, Clone)]
struct Word {
    text: String,
    /// Where it starts along the line, in ems from the take's first word.
    x: f32,
    /// How wide it is, in ems.
    width: f32,
    /// When it began to fade in. Later than now, it hasn't yet.
    shown: Instant,
    /// When its text last changed.
    changed: Instant,
    /// How many previews since have left it as it is.
    steady: u32,
    /// When it came to hold, or `None` while it's tentative.
    firm: Option<Instant>,
}

impl Word {
    fn end(&self) -> f32 {
        self.x + self.width
    }

    /// How opaque the word is at `now`, before the line moves over: how far
    /// it has faded in, and how firm it is.
    fn alpha(&self, now: Instant) -> f32 {
        let strength = self.firm.map_or(TENTATIVE_ALPHA, |firm| {
            TENTATIVE_ALPHA + (1.0 - TENTATIVE_ALPHA) * ease_out(progress(now, firm, FIRM_UP))
        });
        ease_out(progress(now, self.shown, FADE_IN)) * strength
    }

    /// Whether it's still fading in or firming up at `now`.
    fn changing(&self, now: Instant) -> bool {
        now < self.shown + FADE_IN || self.firm.is_some_and(|firm| now < firm + FIRM_UP)
    }
}

/// The line moving over: from where it rested, at `from` ems along it, to
/// its first word, since `start`.
#[derive(Debug, Clone, Copy)]
struct Slide {
    from: f32,
    start: Instant,
}

#[derive(Debug, Clone)]
pub struct TickerComponent {
    /// The text shown, without the whitespace around it.
    text: String,
    words: Vec<Word>,
    /// The first word on the line: the ones before it have left at the left.
    first: usize,
    /// The line moving over, while it does.
    slide: Option<Slide>,
    /// Whether the take's final text came: no word is tentative then.
    finished: bool,
    /// The time the line is drawn at: the last preview or tick.
    now: Instant,
    /// How big the text is, in pixels: the clock's, from
    /// [`panel_text_size`].
    size: f32,
}

impl TickerComponent {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            words: Vec::new(),
            first: 0,
            slide: None,
            finished: false,
            now: Instant::now(),
            size: panel_text_size(&cosmic::applet::Context::default()),
        }
    }

    /// Draw the text `size` pixels big, from the next preview on: the
    /// clock's, from [`panel_text_size`].
    pub fn set_text_size(&mut self, size: f32) {
        self.size = size;
    }

    /// Show `text` from `now`, in a box `bounds` big. The words it shares
    /// with what was shown, from the start, stay as and where they are; the
    /// rest are laid out after them, the new ones fading in.
    pub fn show(&mut self, text: &str, bounds: Size, now: Instant) {
        self.now = now;
        let text = text.trim();
        let new: Vec<&str> = text.split_whitespace().collect();
        let same = self
            .words
            .iter()
            .zip(&new)
            .take_while(|(word, new)| word.text == **new)
            .count();
        for word in &mut self.words[..same] {
            word.steady = word.steady.saturating_add(1);
        }
        let first_was = self.words.get(self.first).map(|word| word.x);
        // A word changed in place is on show already: it doesn't fade in
        // again.
        let shown: Vec<Instant> = self.words[same..].iter().map(|word| word.shown).collect();
        self.words.truncate(same);
        let space = space_em();
        for (i, text) in new[same..].iter().enumerate() {
            let x = self.words.last().map_or(0.0, |word| word.end() + space);
            self.words.push(Word {
                text: (*text).to_owned(),
                x,
                width: width_em(text),
                shown: shown.get(i).copied().unwrap_or(now),
                changed: now,
                steady: 0,
                firm: None,
            });
        }
        text.clone_into(&mut self.text);
        // A change before the first word on the line moves where it starts
        // along the take, and the line with it: what shows stays put.
        if let (Some(was), Some(slide)) = (first_was, &mut self.slide)
            && same < self.first
            && let Some(first) = self.words.get(self.first)
        {
            slide.from += first.x - was;
        }
        self.fit(bounds, now);
        self.firm_up(now);
    }

    /// The take is over and `text` is its final word: show it, every word
    /// holding.
    pub fn finish(&mut self, text: &str, bounds: Size, now: Instant) {
        self.finished = true;
        self.show(text, bounds, now);
    }

    /// Show nothing.
    pub fn clear(&mut self) {
        self.text.clear();
        self.words.clear();
        self.first = 0;
        self.slide = None;
        self.finished = false;
    }

    /// Bring the line to `now`: words that held long enough firm up, and a
    /// glide that's over ends.
    pub fn tick(&mut self, now: Instant) {
        self.now = now;
        self.firm_up(now);
        if self.slide.is_some_and(|slide| now >= slide.start + SHIFT) {
            self.slide = None;
        }
    }

    /// Whether something is still changing on the line, so it needs frames:
    /// a word fading in or firming up, or the line moving over.
    pub fn moving(&self) -> bool {
        let now = self.now;
        self.slide.is_some_and(|slide| now < slide.start + SHIFT)
            || self.words.iter().rev().any(|word| word.changing(now))
    }

    /// Whether a word is still tentative: it holds once it's gone long
    /// enough unchanged, so time must keep passing for it, if slowly.
    pub fn waiting(&self) -> bool {
        self.words.iter().rev().any(|word| word.firm.is_none())
    }

    /// How far along the take the line starts at its rest, in ems: where
    /// its first word starts.
    fn rest(&self) -> f32 {
        self.words.get(self.first).map_or(0.0, |word| word.x)
    }

    /// How far along the take the line starts at `now`, in ems.
    fn scroll(&self, now: Instant) -> f32 {
        let rest = self.rest();
        self.slide.map_or(rest, |slide| {
            slide.from + (rest - slide.from) * ease_out(progress(now, slide.start, SHIFT))
        })
    }

    /// Move the line over if its last word runs past the right end of a box
    /// `bounds` big.
    fn fit(&mut self, bounds: Size, now: Instant) {
        let size = self.size;
        let room = (bounds.width - 2.0 * MARGIN_EM * size).max(0.0) / size - FIT_SLACK_EM;
        let Some(last) = self.words.last() else {
            self.first = 0;
            self.slide = None;
            return;
        };
        if self.first >= self.words.len() {
            // The text got shorter than the line was: it starts again from
            // where it fits, at once.
            self.first = self.first_that_fits(room);
            self.slide = None;
            return;
        }
        if last.end() - self.rest() <= room {
            return;
        }
        let first = self.first_that_fits(room);
        if first <= self.first {
            // A single word wider than the room: nothing to move over by.
            return;
        }
        let from = self.scroll(now);
        self.first = first;
        self.slide = Some(Slide { from, start: now });
        // The words that came with the move fade in as the line arrives,
        // not while they're still past the end.
        let arrive = now + SHIFT.mul_f32(0.4);
        for word in self.words.iter_mut().rev() {
            if word.shown != now {
                break;
            }
            word.shown = arrive;
        }
    }

    /// Where the line starts, when it moves over in `room` ems: from a word
    /// that leaves a third of the room free, or the start of a phrase near
    /// it, but never one that leaves the last word past the end.
    fn first_that_fits(&self, room: f32) -> usize {
        let words = &self.words;
        let last = words.len().saturating_sub(1);
        let end = words.last().map_or(0.0, Word::end);
        let fits = (0..=last)
            .find(|&i| end - words[i].x <= room)
            .unwrap_or(last);
        let ideal = (fits..=last)
            .find(|&i| end - words[i].x <= room * REFILL)
            .unwrap_or(last);
        let reach = room * PHRASE_REACH;
        (fits.max(1)..=last)
            .filter(|&i| ends_phrase(&words[i - 1].text))
            .filter(|&i| (words[i].x - words[ideal].x).abs() <= reach)
            .min_by(|&a, &b| {
                let off = |i: usize| (words[i].x - words[ideal].x).abs();
                off(a).total_cmp(&off(b))
            })
            .unwrap_or(ideal)
    }

    /// Settle which words are tentative at `now`: of the last few, those
    /// changed in the last couple of previews and not long ago. A word that
    /// holds stays so, until it changes.
    fn firm_up(&mut self, now: Instant) {
        let len = self.words.len();
        let finished = self.finished;
        for (i, word) in self.words.iter_mut().enumerate() {
            let tentative = !finished
                && i + TENTATIVE_WORDS >= len
                && word.steady < STEADY_PREVIEWS
                && now < word.changed + STEADY_FOR;
            if tentative {
                word.firm = None;
            } else if word.firm.is_none() {
                word.firm = Some(now);
            }
        }
    }
}

/// What the app's tests read back.
#[cfg(test)]
impl TickerComponent {
    pub(crate) fn text(&self) -> &str {
        &self.text
    }
}

impl Default for TickerComponent {
    fn default() -> Self {
        Self::new()
    }
}

/// The color the panel draws its text in, from `theme`: the clock's, as
/// libcosmic styles an applet's button (`Button::AppletIcon`), so the words
/// follow light and dark and the theme's changes as the clock does.
pub fn panel_text_color(theme: &Theme) -> Color {
    theme.cosmic().background(theme.transparent).on.into()
}

/// `color` across `bounds`, but clear at the left edge and coming in over
/// the first `fade` pixels, and clear past the left edge too.
fn fading_in_from_left(color: Color, bounds: Rectangle, fade: f32) -> stroke::Style {
    if fade <= 0.0 || bounds.width <= 0.0 {
        return stroke::Style::Solid(color);
    }
    let start = Point::new(bounds.x, bounds.y);
    let end = Point::new(bounds.x + bounds.width, bounds.y);
    let clear = Color { a: 0.0, ..color };
    let linear = Linear::new(start, end)
        .add_stop(0.0, clear)
        .add_stop((fade / bounds.width).min(1.0), color)
        .add_stop(1.0, color);
    stroke::Style::Gradient(Gradient::Linear(linear))
}

/// Whether a word ends a phrase: a sentence or a clause.
fn ends_phrase(word: &str) -> bool {
    word.ends_with(['.', ',', ';', ':', '!', '?'])
}

/// How far along `span` the time from `start` to `now` is, from 0 to 1.
fn progress(now: Instant, start: Instant, span: Duration) -> f32 {
    (now.saturating_duration_since(start).as_secs_f32() / span.as_secs_f32()).clamp(0.0, 1.0)
}

/// Quick at first, slowing to a stop: a cubic ease-out of `t`, 0 to 1.
fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// How wide `text` is on one line, in ems of the font the ticker draws in.
fn width_em(text: &str) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let paragraph = Paragraph::with_text(Measured {
        content: text,
        bounds: Size::INFINITE,
        size: Pixels(MEASURE_PX),
        line_height: LineHeight::default(),
        font: cosmic::font::default(),
        align_x: Alignment::Default,
        align_y: Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::None,
        ellipsize: Ellipsize::None,
    });
    paragraph.min_width() / MEASURE_PX
}

/// How wide the space between two words is, in ems.
fn space_em() -> f32 {
    static SPACE: OnceLock<f32> = OnceLock::new();
    *SPACE.get_or_init(|| width_em("n n") - width_em("nn"))
}

/// How big the clock's text is on `applet`'s panel, in pixels: what
/// libcosmic's [`cosmic::applet::Context::text`] picks for the panel's size.
/// The text it makes keeps its size to itself, so it's read off a line laid
/// out in it, made one size tall. Measured once for each panel size.
pub fn panel_text_size(applet: &cosmic::applet::Context) -> f32 {
    use cosmic::iced::advanced::{Widget, layout::Limits, widget::Tree};
    thread_local! {
        static MEASURED: RefCell<Option<(cosmic::applet::Size, f32)>> =
            const { RefCell::new(None) };
    }
    let known = MEASURED.with_borrow(|measured| {
        measured
            .as_ref()
            .filter(|(of, _)| *of == applet.size)
            .map(|(_, size)| *size)
    });
    if let Some(size) = known {
        return size;
    }
    let mut line = applet.text("0").line_height(LineHeight::Relative(1.0));
    let mut tree = Tree::new(&line as &dyn Widget<Message, Theme, Renderer>);
    let renderer = Renderer::new(cosmic::font::default(), Pixels(MEASURE_PX));
    let size = Widget::<Message, Theme, Renderer>::layout(
        &mut line,
        &mut tree,
        &renderer,
        &Limits::new(Size::ZERO, Size::INFINITE),
    )
    .size()
    .height;
    MEASURED.set(Some((applet.size.clone(), size)));
    size
}

/// How far left and right `path` reaches: its outermost points, curves'
/// control points included, so never short of them. `None` for an empty
/// path.
fn extent(path: &Path) -> Option<(f32, f32)> {
    use cosmic::iced::widget::canvas::path::lyon_path::Event;
    path.raw()
        .iter()
        .map(|event| match event {
            Event::Begin { at } => (at.x, at.x),
            Event::Line { from, to } => (from.x.min(to.x), from.x.max(to.x)),
            Event::Quadratic { from, ctrl, to } => {
                (from.x.min(ctrl.x).min(to.x), from.x.max(ctrl.x).max(to.x))
            }
            Event::Cubic {
                from,
                ctrl1,
                ctrl2,
                to,
            } => (
                from.x.min(ctrl1.x).min(ctrl2.x).min(to.x),
                from.x.max(ctrl1.x).max(ctrl2.x).max(to.x),
            ),
            Event::End { last, first, .. } => (last.x.min(first.x), last.x.max(first.x)),
        })
        .reduce(|(left, right), (l, r)| (left.min(l), right.max(r)))
}

impl<'a> From<TickerComponent> for Element<'a, Message> {
    fn from(ticker: TickerComponent) -> Element<'a, Message> {
        Canvas::new(ticker)
            .width(cosmic::iced::Length::Fill)
            .height(cosmic::iced::Length::Fill)
            .into()
    }
}

impl Program<Message, Theme, Renderer> for TickerComponent {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        // In the canvas's own frame, as for the visualization: iced moves the
        // drawing to where the canvas sits in the window.
        let strip = Rectangle::with_size(bounds.size());
        let size = self.size;
        // The words keep off the box's ends, so none shows cut through.
        let margin = MARGIN_EM * size;
        let line = Rectangle {
            x: margin,
            width: (strip.width - 2.0 * margin).max(0.0),
            ..strip
        };
        let end = line.x + line.width;
        let now = self.now;
        // Where each word starts is measured from the first word on the
        // line, so a change to the words before it moves none on it. As the
        // line glides, it's off its rest by whole pixels: every word moves by
        // as many, so none shifts against its neighbors.
        let rest = self.rest();
        let glide = ((self.scroll(now) - rest) * size).round();
        // The words leaving at the left fade out as the line moves over.
        let leaving = self.slide.map_or(0.0, |slide| {
            1.0 - ease_out(progress(now, slide.start, SHIFT))
        });
        let color = panel_text_color(theme);
        // The whole box, in nothing at all, so the renderer repaints all of
        // it. From one frame to the next, iced's tiny-skia renderer clears
        // and repaints only where the shapes drawn lie, while a letter's
        // antialiased edge shades the pixel just past its outline. As the
        // line moved, that pixel was left behind, and the tops of the
        // tallest letters, the dots of the i's, drew a thin line along the
        // panel above the words.
        frame.fill_rectangle(Point::ORIGIN, strip.size(), Color::TRANSPARENT);
        for (i, word) in self.words.iter().enumerate() {
            let left = margin + (word.x - rest) * size - glide;
            if left >= end {
                break;
            }
            if left + word.width * size <= 0.0 {
                continue;
            }
            let (alpha, fade) = if i < self.first {
                // Clear at the left margin, and past it, as it goes: the
                // fill holds its clear end out to the edge.
                (word.alpha(now) * leaving, FADE_EM * size)
            } else {
                (word.alpha(now), 0.0)
            };
            if alpha <= 0.0 {
                continue;
            }
            let fill = fading_in_from_left(
                Color {
                    a: color.a * alpha,
                    ..color
                },
                line,
                fade,
            );
            Text {
                content: word.text.clone(),
                position: Point::new(left, strip.height / 2.0),
                size: Pixels(size),
                font: cosmic::font::default(),
                align_x: Alignment::Left,
                align_y: Vertical::Center,
                ..Text::default()
            }
            .draw_with(|glyph, _| {
                // A letter shows only whole: not one still past the right
                // end, nor one already past the left edge. A space has no
                // outline to fill.
                if extent(&glyph).is_none_or(|(left, right)| right > end || left < 0.0) {
                    return;
                }
                frame.fill(
                    &glyph,
                    Fill {
                        style: fill,
                        ..Fill::default()
                    },
                );
            });
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::ui::components::visualizations::test_support::{
        HEIGHT, Pixels as Drawn, WIDTH, render_program, theme,
    };
    use crate::util::u32_to_f32;

    /// The panel's box the tests lay the line out in, unless they say.
    fn boxed() -> Size {
        Size::new(u32_to_f32(WIDTH), u32_to_f32(HEIGHT))
    }

    /// The user's box: an extra small panel, 600 pixels of words.
    const PANEL: (u32, u32) = (600, 24);

    fn panel() -> Size {
        Size::new(u32_to_f32(PANEL.0), u32_to_f32(PANEL.1))
    }

    /// A ticker showing `text`, settled: faded in, every word holding.
    fn ticker(text: &str) -> TickerComponent {
        let mut ticker = TickerComponent::new();
        let now = Instant::now();
        ticker.show(text, boxed(), now);
        ticker.tick(now + Duration::from_secs(5));
        ticker
    }

    impl TickerComponent {
        /// Where each word starts, in pixels, as drawn now.
        fn lefts(&self) -> Vec<(String, f32)> {
            let size = self.size;
            let rest = self.rest();
            let glide = ((self.scroll(self.now) - rest) * size).round();
            self.words
                .iter()
                .map(|word| {
                    let left = MARGIN_EM * size + (word.x - rest) * size - glide;
                    // To a hundredth of a pixel: sums of ems in a different
                    // order may differ in the last float bit.
                    (word.text.clone(), (left * 100.0).round() / 100.0)
                })
                .collect()
        }

        /// Where the words on show start, by word.
        fn on_show(&self) -> Vec<(String, f32)> {
            self.lefts().split_off(self.first)
        }

        fn alpha_of(&self, i: usize) -> f32 {
            self.words[i].alpha(self.now)
        }
    }

    fn draw_in(ticker: &TickerComponent, width: u32, height: u32) -> Drawn {
        let theme = theme(true);
        let bounds = Rectangle::new(
            Point::new(10.0, 4.0),
            Size::new(u32_to_f32(width), u32_to_f32(height)),
        );
        render_program(width, height, |renderer| {
            ticker.draw(&(), renderer, &theme, bounds, mouse::Cursor::Unavailable)
        })
    }

    fn draw(ticker: &TickerComponent) -> Drawn {
        draw_in(ticker, WIDTH, HEIGHT)
    }

    fn draw_panel(ticker: &TickerComponent) -> Drawn {
        draw_in(ticker, PANEL.0, PANEL.1)
    }

    /// The painted columns' extent, as `(left, right)`.
    fn columns(drawn: &Drawn) -> (i32, i32) {
        let (left, _, right, _) = drawn.painted_box().expect("something painted");
        (left, right)
    }

    /// The strip's margin at each end, in whole pixels, rounded down.
    #[allow(clippy::cast_possible_truncation)]
    fn margin() -> i32 {
        (MARGIN_EM * TickerComponent::new().size) as i32
    }

    /// Whether the two frames paint the same in `columns`, every row.
    fn same_in(a: &Drawn, b: &Drawn, columns: std::ops::Range<i32>, height: u32) -> bool {
        columns
            .flat_map(|x| (0..height as i32).map(move |y| (x, y)))
            .all(|(x, y)| a.alpha(x, y).abs_diff(b.alpha(x, y)) <= 1)
    }

    /// Words fed to a ticker on the panel one at a time, a preview every
    /// 200 ms, with every frame in between ticked: what a take does.
    struct Take {
        ticker: TickerComponent,
        now: Instant,
    }

    impl Take {
        fn new() -> Self {
            Self {
                ticker: TickerComponent::new(),
                now: Instant::now(),
            }
        }

        fn say(&mut self, text: &str) {
            self.ticker.show(text, panel(), self.now);
        }

        fn wait(&mut self, ms: u64) {
            for _ in 0..ms / 16 {
                self.now += Duration::from_millis(16);
                self.ticker.tick(self.now);
            }
        }
    }

    const SPEECH: &str = "so I think we have an issue with the dots on the panel, because \
        when the words come in they kind of jump around and it's hard to read them while \
        I'm still talking. Anyway the quick brown fox jumps over the lazy dog and then we \
        can see whether the line comes to rest";

    #[test]
    fn nothing_to_say_draws_nothing() {
        assert_eq!(draw(&ticker("")).painted(), 0);
    }

    /// A take starts at the left end, as a caption does, just off the edge.
    #[test]
    fn the_first_words_start_at_the_left_end() {
        let (left, right) = columns(&draw(&ticker("hi")));
        let margin = margin();
        assert!(
            (margin..margin + 4).contains(&left),
            "starts at {left}, not just inside {margin}"
        );
        assert!(right < WIDTH as i32 / 2, "a short word fills the strip");
    }

    /// New words appear in place after the last: the words before them
    /// don't move, not on the frame they come nor on any after.
    #[test]
    fn words_hold_still_as_more_come() {
        let mut take = Take::new();
        let words: Vec<&str> = SPEECH.split(' ').collect();
        let mut shifts = 0;
        for count in 1..=words.len() {
            let before = take.ticker.on_show();
            let first = take.ticker.first;
            take.say(&words[..count].join(" "));
            if take.ticker.first != first {
                shifts += 1;
                take.wait(400);
                continue;
            }
            for _ in 0..12 {
                let now = take.ticker.on_show();
                assert_eq!(now[..before.len()], before[..], "at word {count}");
                take.wait(16);
            }
        }
        assert!(shifts >= 2, "the take never filled the line: {shifts}");
    }

    /// The same, drawn: the words already there paint the same pixels as a
    /// word is added after them.
    #[test]
    fn a_new_word_leaves_the_others_as_they_were() {
        let mut take = Take::new();
        take.say("the cat");
        take.wait(3000);
        let before = draw_panel(&take.ticker);
        take.say("the cat sat");
        take.wait(32);
        let during = draw_panel(&take.ticker);
        take.wait(3000);
        let after = draw_panel(&take.ticker);
        let (_, cat_end) = columns(&before);
        assert!(same_in(&before, &during, 0..cat_end + 1, PANEL.1));
        assert!(same_in(&before, &after, 0..cat_end + 1, PANEL.1));
        assert!(columns(&after).1 > cat_end + 10, "no new word");
    }

    /// A model changing its last word changes only that word, in place: the
    /// words before it stay where they were, to the pixel.
    #[test]
    fn a_revision_moves_nothing_before_it() {
        let mut take = Take::new();
        take.say("the cat sat on");
        take.wait(3000);
        let before = take.ticker.lefts();
        let drawn = draw_panel(&take.ticker);
        take.say("the cat sad on the mat");
        let after = take.ticker.lefts();
        assert_eq!(
            after[..3],
            [
                before[0].clone(),
                before[1].clone(),
                (String::from("sad"), before[2].1)
            ]
        );
        // "sad" is narrower than "sat": what follows closes up behind it.
        take.wait(3000);
        let redrawn = draw_panel(&take.ticker);
        let cat_end = before[2].1 as i32 - 2;
        assert!(same_in(&drawn, &redrawn, 0..cat_end, PANEL.1));
    }

    /// A word changed in place is already on show: it doesn't fade in
    /// again from nothing.
    #[test]
    fn a_changed_word_does_not_fade_in_again() {
        let mut take = Take::new();
        take.say("hello jor");
        take.wait(500);
        take.say("hello Jorge");
        assert!(take.ticker.alpha_of(1) >= TENTATIVE_ALPHA - 0.01);
    }

    /// A change to words already off the line, at the left, moves none of
    /// the words on it.
    #[test]
    fn a_revision_off_the_line_moves_nothing_on_it() {
        let mut take = Take::new();
        let words: Vec<&str> = SPEECH.split(' ').collect();
        let mut count = 0;
        while take.ticker.first < 3 {
            count += 1;
            take.say(&words[..count].join(" "));
            take.wait(200);
        }
        take.wait(1000);
        let before = take.ticker.on_show();
        let revised = words[..count].join(" ").replacen("think", "thought", 1);
        take.say(&revised);
        assert_eq!(take.ticker.on_show(), before);
    }

    /// The line moves over only when the next word won't fit; then by whole
    /// words, so a word starts the line at the left end again, with about a
    /// third of the room free; and it's over within its glide.
    #[test]
    fn the_line_moves_over_by_whole_words_when_full() {
        let mut take = Take::new();
        let words: Vec<&str> = SPEECH.split(' ').collect();
        let size = take.ticker.size;
        let room = panel().width / size - 2.0 * MARGIN_EM - FIT_SLACK_EM;
        let mut moves = 0;
        for count in 1..=words.len() {
            let first = take.ticker.first;
            let rest = take.ticker.rest();
            take.say(&words[..count].join(" "));
            let end = take.ticker.words.last().unwrap().end();
            if take.ticker.first == first {
                assert!(take.ticker.slide.is_none(), "moved with room to spare");
                assert!(end - rest <= room, "word {count} runs past the end");
            } else {
                moves += 1;
                assert!(end - rest > room, "moved at word {count}, with room for it");
                take.wait(SHIFT.as_millis() as u64 + 16);
                assert!(take.ticker.slide.is_none(), "still gliding after {SHIFT:?}");
                let shown = take.ticker.on_show();
                let margin = MARGIN_EM * size;
                assert!(
                    (shown[0].1 - margin).abs() < 1.0,
                    "starts at {}",
                    shown[0].1
                );
                let fill = (end - take.ticker.rest()) / room;
                assert!((0.45..0.85).contains(&fill), "the line is {fill} full");
            }
            take.wait(200);
        }
        assert!(moves >= 2, "{moves} moves");
    }

    /// The glide eases out, quick at first and slowing, always leftward.
    #[test]
    fn the_glide_eases_out() {
        let mut take = Take::new();
        let words: Vec<&str> = SPEECH.split(' ').collect();
        let mut count = 0;
        while take.ticker.slide.is_none() {
            count += 1;
            take.say(&words[..count].join(" "));
            if take.ticker.slide.is_none() {
                take.wait(200);
            }
        }
        let start = take.now;
        let mut at = vec![take.ticker.scroll(start)];
        for ms in [40, 80, 120, 160, 200, 220] {
            take.ticker.tick(start + Duration::from_millis(ms));
            at.push(take.ticker.scroll(take.ticker.now));
        }
        let steps: Vec<f32> = at.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(steps.iter().all(|s| *s >= 0.0), "{at:?}");
        assert!(steps[..5].windows(2).all(|w| w[0] > w[1]), "{at:?}");
        assert!((at[6] - take.ticker.rest()).abs() < 1e-4, "{at:?}");
    }

    /// A phrase ending near where the line would move to starts the line
    /// there instead.
    #[test]
    fn the_line_moves_over_to_the_start_of_a_phrase() {
        let now = Instant::now();
        let room = 30.0;
        let words: Vec<String> = (0..20).map(|i| format!("w{i:02}")).collect();
        let first = |words: &[String]| {
            let mut ticker = TickerComponent::new();
            ticker.show(&words.join(" "), boxed(), now);
            ticker.first_that_fits(room)
        };
        let plain = first(&words);
        assert!(plain > 2, "{plain}");
        // A comma two words before, ending the phrase the word before starts.
        let mut phrased = words.clone();
        phrased[plain - 2].push(',');
        assert_eq!(first(&phrased), plain - 1);
        // One too far off counts for nothing.
        let mut far = words;
        far[plain - 8].push(',');
        assert_eq!(first(&far), plain);
    }

    /// The last few words, still new, are drawn fainter; once they come
    /// through a couple of previews unchanged, they hold and come up to full
    /// strength.
    #[test]
    fn tentative_words_are_fainter_until_they_hold() {
        let mut take = Take::new();
        take.say("one two three four five");
        take.wait(400);
        let alphas: Vec<f32> = (0..5).map(|i| take.ticker.alpha_of(i)).collect();
        assert!(
            alphas[..2].iter().all(|a| (a - 1.0).abs() < 1e-3),
            "{alphas:?}"
        );
        assert!(
            alphas[2..]
                .iter()
                .all(|a| (a - TENTATIVE_ALPHA).abs() < 1e-3),
            "{alphas:?}"
        );
        let drawn = draw_panel(&take.ticker);
        let lefts = take.ticker.lefts();
        let ink = |i: usize| {
            let from = lefts[i].1 as i32;
            drawn.ink_in(from..from + 8, 0..PANEL.1 as i32)
        };
        // "one" and "four" open with letters about as inky.
        assert!(ink(3) * 10 < ink(0) * 7, "{} {}", ink(3), ink(0));

        take.say("one two three four five six");
        take.wait(100);
        // "four" and "five" came through one preview.
        assert!((take.ticker.alpha_of(3) - TENTATIVE_ALPHA).abs() < 1e-3);
        take.say("one two three four five six");
        take.wait(400);
        for i in 0..5 {
            assert!((take.ticker.alpha_of(i) - 1.0).abs() < 1e-3, "word {i}");
        }
        assert!((take.ticker.alpha_of(5) - TENTATIVE_ALPHA).abs() < 1e-3);
        assert!(take.ticker.waiting());
    }

    /// A pause settles the words before it, and the final text all of them.
    #[test]
    fn a_pause_or_the_end_settles_every_word() {
        let mut take = Take::new();
        take.say("one two three");
        take.wait(STEADY_FOR.as_millis() as u64 + 400);
        assert!((0..3).all(|i| (take.ticker.alpha_of(i) - 1.0).abs() < 1e-3));
        assert!(!take.ticker.waiting() && !take.ticker.moving());

        take.say("one two three four");
        take.ticker
            .finish("One, two, three, four.", panel(), take.now);
        take.wait(400);
        assert!((0..4).all(|i| (take.ticker.alpha_of(i) - 1.0).abs() < 1e-3));
    }

    /// A new word fades in quickly, from nothing.
    #[test]
    fn a_new_word_fades_in() {
        let mut take = Take::new();
        take.say("one two three four");
        take.wait(2000);
        take.say("one two three four five");
        assert!(take.ticker.alpha_of(4) < 0.01);
        assert!(take.ticker.moving());
        take.wait(64);
        let partway = take.ticker.alpha_of(4);
        assert!(partway > 0.1 && partway < TENTATIVE_ALPHA, "{partway}");
        take.wait(FADE_IN.as_millis() as u64);
        assert!((take.ticker.alpha_of(4) - TENTATIVE_ALPHA).abs() < 1e-3);
    }

    /// The same words again move nothing and need no frames.
    #[test]
    fn nothing_changes_nothing_moves() {
        let mut take = Take::new();
        take.say("hello there");
        take.wait(3000);
        assert!(!take.ticker.moving());
        let before = draw_panel(&take.ticker);
        take.say("hello there");
        assert!(!take.ticker.moving());
        assert!(take.ticker.slide.is_none());
        assert_eq!(draw_panel(&take.ticker).difference(&before), 0);
    }

    /// No letter shows cut through at either end: the margins stay clear,
    /// at rest, as words come in, and as the line moves over.
    #[test]
    fn nothing_shows_in_the_margins() {
        let mut take = Take::new();
        let words: Vec<&str> = SPEECH.split(' ').collect();
        let mut frames = Vec::new();
        for count in 1..=words.len() {
            take.say(&words[..count].join(" "));
            let gliding = take.ticker.slide.is_some();
            for _ in 0..8 {
                take.wait(32);
                if gliding || count % 5 == 0 {
                    frames.push(draw_panel(&take.ticker));
                }
            }
        }
        let (width, height) = (PANEL.0 as i32, PANEL.1 as i32);
        let margin = margin();
        for (i, drawn) in frames.iter().enumerate() {
            let shown = |x: i32| (0..height).any(|y| drawn.alpha(x, y) > 16);
            let in_margins: Vec<i32> = (0..margin)
                .chain(width - margin..width)
                .filter(|&x| shown(x))
                .collect();
            assert!(in_margins.is_empty(), "frame {i}: columns {in_margins:?}");
            assert!((margin..width - margin).any(shown), "frame {i} is blank");
        }
    }

    /// The words that leave as the line moves over fade out at the left
    /// edge.
    #[test]
    fn what_leaves_fades_at_the_left_edge() {
        let mut take = Take::new();
        let words: Vec<&str> = SPEECH.split(' ').collect();
        let mut count = 0;
        while take.ticker.slide.is_none() {
            count += 1;
            take.say(&words[..count].join(" "));
            if take.ticker.slide.is_none() {
                take.wait(200);
            }
        }
        take.wait(48);
        let drawn = draw_panel(&take.ticker);
        let rows = 0..PANEL.1 as i32;
        let edge = drawn.ink_in(0..12, rows.clone());
        let middle = drawn.ink_in(294..306, rows);
        assert!(middle > 0);
        assert!(edge * 4 < middle, "edge {edge}, middle {middle}");
        take.wait(400);
        let rested = draw_panel(&take.ticker);
        assert!(
            rested.ink_in(0..12, 0..PANEL.1 as i32) > edge,
            "the new first word"
        );
    }

    #[test]
    fn clearing_stops_everything_and_shows_nothing() {
        let mut take = Take::new();
        take.say("hello world");
        take.ticker.clear();
        assert!(!take.ticker.moving() && !take.ticker.waiting());
        assert_eq!(draw_panel(&take.ticker).painted(), 0);
    }

    /// The text is the size it's given, the clock's, not the box's: a
    /// taller box leaves the letters as they were, and a bigger size draws
    /// them taller.
    #[test]
    fn the_text_keeps_the_clocks_size() {
        let height = |drawn: &Drawn| {
            let (_, top, _, bottom) = drawn.painted_box().expect("painted");
            bottom - top
        };
        let small = ticker("hello");
        let short = height(&draw_in(&small, WIDTH, 24));
        let tall = height(&draw_in(&small, WIDTH, 60));
        assert!((short - tall).abs() <= 1, "{short}px against {tall}px");
        let mut big = TickerComponent::new();
        big.set_text_size(small.size * 2.0);
        let now = Instant::now();
        big.show("hello", boxed(), now);
        big.tick(now + Duration::from_secs(5));
        let bigger = height(&draw_in(&big, WIDTH, 60));
        assert!(bigger > tall + 4, "{tall}px against {bigger}px");
    }

    /// The text is centered across the box.
    #[test]
    fn the_text_sits_in_the_middle_of_the_box() {
        let (_, top, _, bottom) = draw(&ticker("hello")).painted_box().expect("painted");
        let middle = (top + bottom) / 2;
        assert!(
            (middle - HEIGHT as i32 / 2).abs() <= 4,
            "rows {top}..{bottom}"
        );
    }

    /// The words are drawn in the panel's text color, the clock's, in a
    /// dark theme and a light one: every pixel a letter covers whole is
    /// that color, and no other color shows anywhere, faint or strong.
    #[test]
    fn the_words_take_the_panels_text_color() {
        for dark in [true, false] {
            let theme = theme(dark);
            let color = panel_text_color(&theme);
            let mut take = Take::new();
            take.say("Hello, the quick brown fox jumps over the lazy dog");
            take.ticker.finish(
                "Hello, the quick brown fox jumps over the lazy dog",
                panel(),
                take.now,
            );
            take.wait(1000);
            let bounds = Rectangle::with_size(panel());
            let drawn = render_program(PANEL.0, PANEL.1, |renderer| {
                take.ticker
                    .draw(&(), renderer, &theme, bounds, mouse::Cursor::Unavailable)
            });
            let mut solid = 0;
            for y in 0..PANEL.1 as i32 {
                for x in 0..PANEL.0 as i32 {
                    if drawn.alpha(x, y) < 64 {
                        continue;
                    }
                    let got = drawn.color_at(x, y);
                    let want = [color.r, color.g, color.b];
                    let off = got
                        .iter()
                        .zip(want)
                        .map(|(g, w)| (g - w).abs())
                        .fold(0.0, f32::max);
                    // Antialiased edges round in premultiplied color.
                    assert!(
                        off < 0.04,
                        "dark {dark}: {got:?} at ({x}, {y}), not {want:?}"
                    );
                    solid += usize::from(drawn.alpha(x, y) == 255);
                }
            }
            // At the clock's size, the strokes are thin: a hundred or so
            // pixels are covered whole.
            assert!(solid > 80, "dark {dark}: {solid} solid pixels");
        }
        assert_ne!(
            panel_text_color(&theme(true)),
            panel_text_color(&theme(false)),
            "light and dark draw alike"
        );
    }

    /// Tentative words are the same color, fainter.
    #[test]
    fn tentative_words_are_the_same_color_fainter() {
        let theme = theme(true);
        let color = panel_text_color(&theme);
        let mut take = Take::new();
        take.say("mmm mmm");
        take.wait(400);
        let bounds = Rectangle::with_size(panel());
        let drawn = render_program(PANEL.0, PANEL.1, |renderer| {
            take.ticker
                .draw(&(), renderer, &theme, bounds, mouse::Cursor::Unavailable)
        });
        let strongest = (0..PANEL.1 as i32)
            .flat_map(|y| (0..PANEL.0 as i32).map(move |x| (x, y)))
            .max_by_key(|&(x, y)| drawn.alpha(x, y))
            .expect("pixels");
        let alpha = f32::from(drawn.alpha(strongest.0, strongest.1)) / 255.0;
        assert!((alpha - TENTATIVE_ALPHA * color.a).abs() < 0.02, "{alpha}");
        let got = drawn.color_at(strongest.0, strongest.1);
        assert!(
            (got[0] - color.r).abs() < 0.04 && (got[2] - color.b).abs() < 0.04,
            "{got:?}"
        );
    }

    #[test]
    fn widths_are_measured_in_ems() {
        assert!(width_em("") == 0.0);
        let word = width_em("hello");
        assert!(word > 1.0 && word < 4.0, "{word}");
        let space = space_em();
        assert!(space > 0.1 && space < 0.5, "{space}");
        assert!((width_em("hello world") - (word + space + width_em("world"))).abs() < 0.05);
    }

    /// Where the renderer repaints for `drawn`, as iced's tiny-skia renderer
    /// works it out: where each shape lies, inside the frame.
    fn damage_of(drawn: &[Geometry<Renderer>]) -> Vec<Rectangle> {
        type Drawing = Geometry<Renderer>;
        drawn
            .iter()
            .flat_map(|geometry| match geometry {
                Drawing::Live {
                    primitives,
                    clip_bounds,
                    ..
                } => primitives
                    .iter()
                    .filter_map(|shape| shape.visible_bounds().intersection(clip_bounds))
                    .collect::<Vec<_>>(),
                Drawing::Cache(cache) => vec![cache.clip_bounds],
            })
            .collect()
    }

    /// The ticker drawn whole, `width`×`height`, and where the renderer
    /// would repaint for it.
    fn frame(ticker: &TickerComponent, width: u32, height: u32) -> (Drawn, Vec<Rectangle>) {
        let theme = theme(true);
        let bounds = Rectangle::with_size(Size::new(u32_to_f32(width), u32_to_f32(height)));
        let mut damage = Vec::new();
        let drawn = render_program(width, height, |renderer| {
            let geometry = ticker.draw(&(), renderer, &theme, bounds, mouse::Cursor::Unavailable);
            damage = damage_of(&geometry);
            geometry
        });
        (drawn, damage)
    }

    /// On the panel the renderer doesn't draw each frame whole: it repaints
    /// the damage, what the shapes of the frame before and this one cover,
    /// and keeps the rest of the frame before. As words fade in and the
    /// line moves over, what shows must still be the line, with nothing
    /// left behind where its letters were.
    ///
    /// The panel here is the thinnest, an extra small one, 24 pixels of
    /// room, and the words full of dotted i's, which stand tallest.
    #[test]
    fn the_moving_line_leaves_nothing_behind() {
        let (width, height) = PANEL;
        let viewport = Rectangle::with_size(Size::new(u32_to_f32(width), u32_to_f32(height)));
        let mut ticker = TickerComponent::new();
        let (first, mut damage) = frame(&ticker, width, height);
        let alpha = |drawn: &Drawn, x: i32, y: i32| f32::from(drawn.alpha(x, y)) / 255.0;
        let mut shown: Vec<f32> = (0..height as i32)
            .flat_map(|y| (0..width as i32).map(move |x| (x, y)))
            .map(|(x, y)| alpha(&first, x, y))
            .collect();
        let mut now = Instant::now();
        let text = "like the eye literally, it is in the dot of the i in this, I think, \
            and it is visible in it if it is lit in this light, in its little bit of it";
        let words: Vec<&str> = text.split(' ').collect();
        let mut moved = false;
        for count in 1..=words.len() {
            ticker.show(&words[..count].join(" "), viewport.size(), now);
            moved |= ticker.slide.is_some();
            for _ in 0..8 {
                now += Duration::from_millis(16);
                ticker.tick(now);
                let (whole, current) = frame(&ticker, width, height);
                let mut repaint = damage;
                repaint.extend(current.iter().copied());
                let repaint = cosmic::iced::advanced::graphics::damage::group(repaint, viewport);
                for (i, (x, y)) in (0..height as i32)
                    .flat_map(|y| (0..width as i32).map(move |x| (x, y)))
                    .enumerate()
                {
                    let center = Point::new(x as f32 + 0.5, y as f32 + 0.5);
                    let new = alpha(&whole, x, y);
                    shown[i] = if repaint.iter().any(|r| r.contains(center)) {
                        new
                    } else {
                        // Outside the damage, it paints over what was there.
                        new + shown[i] * (1.0 - new)
                    };
                }
                damage = current;
            }
        }
        assert!(moved, "the line never moved over");
        let (whole, _) = frame(&ticker, width, height);
        let left: Vec<(i32, i32)> = (0..height as i32)
            .flat_map(|y| (0..width as i32).map(move |x| (x, y)))
            .zip(&shown)
            .filter(|((x, y), shown)| (alpha(&whole, *x, *y) - **shown).abs() > 0.03)
            .map(|(at, _)| at)
            .collect();
        assert!(
            left.is_empty(),
            "{} pixels left behind: {left:?}",
            left.len()
        );
    }

    /// At the clock's size, the tallest of capitals, accented, and the
    /// longest descenders stay inside the box the panel gives the words, on
    /// every size of panel.
    #[test]
    fn the_tallest_letters_fit_in_the_box() {
        use crate::app::layout::AppletLayout;
        use cosmic::applet::cosmic_panel_config::{PanelAnchor, PanelSize};
        let theme = theme(true);
        for size in [
            PanelSize::XS,
            PanelSize::S,
            PanelSize::M,
            PanelSize::L,
            PanelSize::XL,
        ] {
            let applet = cosmic::applet::Context {
                size: cosmic::applet::Size::PanelSize(size.clone()),
                anchor: PanelAnchor::Top,
                ..cosmic::applet::Context::default()
            };
            let content = AppletLayout::compute(&applet, true, 600).content;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let height = content.height.round() as u32;
            let mut ticker = TickerComponent::new();
            ticker.set_text_size(panel_text_size(&applet));
            let now = Instant::now();
            let bounds = Rectangle::with_size(Size::new(600.0, u32_to_f32(height)));
            ticker.show("ÉÅÇ gjpqy |[]() i", bounds.size(), now);
            ticker.tick(now + Duration::from_secs(5));
            let mut outlines = Vec::new();
            render_program(600, height, |renderer| {
                let geometry =
                    ticker.draw(&(), renderer, &theme, bounds, mouse::Cursor::Unavailable);
                outlines = unclipped(&geometry);
                geometry
            });
            assert!(outlines.len() > 1, "nothing drawn");
            for outline in outlines {
                assert!(
                    outline.y >= 0.0 && outline.y + outline.height <= u32_to_f32(height),
                    "{size:?}, {height}px: a letter at {outline:?}"
                );
            }
        }
    }

    /// Where each shape lies, however far past the frame.
    fn unclipped(drawn: &[Geometry<Renderer>]) -> Vec<Rectangle> {
        type Drawing = Geometry<Renderer>;
        drawn
            .iter()
            .flat_map(|geometry| match geometry {
                Drawing::Live { primitives, .. } => primitives
                    .iter()
                    .map(|shape| shape.visible_bounds())
                    .collect::<Vec<_>>(),
                Drawing::Cache(_) => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn it_becomes_a_canvas_element() {
        let element: Element<'_, Message> = ticker("hello").into();
        drop(element);
    }
}
