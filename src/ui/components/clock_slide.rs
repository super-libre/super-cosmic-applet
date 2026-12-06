// SPDX-License-Identifier: GPL-3.0-only
//! Clock mode's panel: the clock and a product's activity stacked across the
//! panel, sliding one out as the other comes in.
//!
//! The box is as big as the bigger of the two, along the panel and across
//! it, whichever shows: the clock's own length, measured from its text, or
//! the length the user set for the visualization. So the panel doesn't
//! change size as speech starts and stops, which would shove every applet
//! beside it each time. It changes only when the clock's own text does, as
//! COSMIC's clock does, or the user's length. The smaller of the two sits
//! centered in the box.
//!
//! On a top or bottom panel, the activity comes up from below and pushes
//! the clock up and out, and on the way back the clock comes down from
//! above. On a side panel the same happens across the panel's width:
//! the activity from the right, the clock from the left.
use cosmic::{
    Element, Renderer, Theme,
    iced::core::{
        Clipboard, Event, Layout, Length, Point, Rectangle, Renderer as _, Shell, Size, layout,
        mouse, renderer,
        widget::{Operation, Tree, Widget},
    },
};

pub struct ClockSlide<'a, Message> {
    /// The clock, then the activity.
    children: [Element<'a, Message>; 2],
    /// 0 with the clock in place, 1 with the activity.
    position: f32,
    /// Whether the panel runs horizontally, so the two slide vertically.
    horizontal: bool,
}

impl<'a, Message> ClockSlide<'a, Message> {
    pub fn new(
        clock: impl Into<Element<'a, Message>>,
        activity: impl Into<Element<'a, Message>>,
        position: f32,
        horizontal: bool,
    ) -> Self {
        Self {
            children: [clock.into(), activity.into()],
            position: position.clamp(0.0, 1.0),
            horizontal,
        }
    }

    /// The one child at rest in the box, which takes the pointer. Mid-slide,
    /// neither does: a click aimed at one could land on the other.
    fn resting(&self) -> Option<usize> {
        if self.position <= 0.0 {
            Some(0)
        } else if self.position >= 1.0 {
            Some(1)
        } else {
            None
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for ClockSlide<'_, Message> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn children(&self) -> Vec<Tree> {
        self.children.iter().map(Tree::new).collect()
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(&mut self.children);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        // Each at its own size first, to find the box that holds both.
        let natural = [0, 1].map(|i| {
            self.children[i]
                .as_widget_mut()
                .layout(&mut tree.children[i], renderer, &limits.loose())
                .size()
        });
        let size = limits.resolve(
            Length::Shrink,
            Length::Shrink,
            Size::new(
                natural[0].width.max(natural[1].width),
                natural[0].height.max(natural[1].height),
            ),
        );
        // Then each across the whole box, so each centers itself in it and
        // takes a click anywhere in it.
        let exact = layout::Limits::new(size, size);
        let across = if self.horizontal {
            size.height
        } else {
            size.width
        };
        let offsets = [-self.position * across, (1.0 - self.position) * across];
        let children = [0, 1]
            .map(|i| {
                let offset = offsets[i];
                let at = if self.horizontal {
                    Point::new(0.0, offset)
                } else {
                    Point::new(offset, 0.0)
                };
                self.children[i]
                    .as_widget_mut()
                    .layout(&mut tree.children[i], renderer, &exact)
                    .move_to(at)
            })
            .to_vec();
        layout::Node::with_children(size, children)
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
        // Only what is inside the box shows: the rest of each is off past
        // its edge.
        let Some(clip) = layout.bounds().intersection(viewport) else {
            return;
        };
        let resting = self.resting();
        renderer.with_layer(clip, |renderer| {
            for (i, ((child, state), child_layout)) in self
                .children
                .iter()
                .zip(&tree.children)
                .zip(layout.children())
                .enumerate()
            {
                if child_layout.bounds().intersection(&clip).is_none() {
                    continue;
                }
                let cursor = if resting == Some(i) {
                    cursor
                } else {
                    mouse::Cursor::Unavailable
                };
                child
                    .as_widget()
                    .draw(state, renderer, theme, style, child_layout, cursor, &clip);
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let Some(i) = self.resting() else {
            return;
        };
        if let Some(child_layout) = layout.children().nth(i) {
            self.children[i].as_widget_mut().update(
                &mut tree.children[i],
                event,
                child_layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.resting()
            .and_then(|i| {
                layout.children().nth(i).map(|child_layout| {
                    self.children[i].as_widget().mouse_interaction(
                        &tree.children[i],
                        child_layout,
                        cursor,
                        viewport,
                        renderer,
                    )
                })
            })
            .unwrap_or_default()
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        // Only the one at rest: what's out of the box isn't on the panel.
        let Some(i) = self.resting() else {
            return;
        };
        operation.traverse(&mut |operation| {
            if let Some(child_layout) = layout.children().nth(i) {
                self.children[i].as_widget_mut().operate(
                    &mut tree.children[i],
                    child_layout,
                    renderer,
                    operation,
                );
            }
        });
    }
}

impl<'a, Message: 'a> From<ClockSlide<'a, Message>> for Element<'a, Message> {
    fn from(slide: ClockSlide<'a, Message>) -> Self {
        Element::new(slide)
    }
}

#[cfg(test)]
mod tests {
    //! A red "clock" 100x40 and a green "activity" 60x50, on a top panel and
    //! a side one.
    use super::ClockSlide;
    use crate::app::Message;
    use crate::ui::simulator::Simulator;
    use cosmic::{
        Element,
        iced::{Alignment, Background, Color, Length, Point, Size},
        widget::{Space, container, mouse_area},
    };

    const AREA: Size = Size::new(200.0, 200.0);
    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 255, 0];

    /// A block of `color`, centered in whatever box it's given, that sends
    /// `message` from anywhere in that box.
    fn block(color: Color, width: f32, height: f32, message: Message) -> Element<'static, Message> {
        mouse_area(
            container(
                container(Space::new())
                    .width(Length::Fixed(width))
                    .height(Length::Fixed(height))
                    .style(move |_| container::Style {
                        background: Some(Background::Color(color)),
                        ..Default::default()
                    }),
            )
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        )
        .on_press(message)
        .into()
    }

    fn slide(position: f32, horizontal: bool) -> Simulator<'static> {
        Simulator::with_size(
            ClockSlide::new(
                block(
                    Color::from_rgb(1.0, 0.0, 0.0),
                    100.0,
                    40.0,
                    Message::OpenGitHub,
                ),
                block(
                    Color::from_rgb(0.0, 1.0, 0.0),
                    60.0,
                    50.0,
                    Message::LaunchApp,
                ),
                position,
                horizontal,
            ),
            AREA,
        )
    }

    fn color_at(pixels: &[u8], x: f32, y: f32) -> Option<[u8; 3]> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let i = (y as usize * AREA.width as usize + x as usize) * 4;
        (pixels[i + 3] > 0).then(|| [pixels[i], pixels[i + 1], pixels[i + 2]])
    }

    /// The box holds the bigger of each: the clock's length, the activity's
    /// thickness. The same at rest on either, and mid-slide.
    #[test]
    fn the_box_holds_both_whichever_shows() {
        for horizontal in [true, false] {
            for position in [0.0, 0.5, 1.0] {
                let mut ui = slide(position, horizontal);
                let size = ui.containers()[0].size();
                assert!(
                    (size.width - 100.0).abs() < 0.5 && (size.height - 50.0).abs() < 0.5,
                    "{horizontal}/{position}: {size:?}"
                );
            }
        }
    }

    #[test]
    fn at_rest_it_shows_the_one_and_centers_it() {
        let clock = slide(0.0, true).screenshot();
        assert_eq!(color_at(&clock, 50.0, 25.0), Some(RED));
        assert_eq!(color_at(&clock, 50.0, 2.0), None, "centered across");

        let activity = slide(1.0, true).screenshot();
        assert_eq!(color_at(&activity, 50.0, 25.0), Some(GREEN));
        assert_eq!(color_at(&activity, 10.0, 25.0), None, "centered along");
    }

    /// Halfway on a top panel, the clock has gone half up and out, and the
    /// activity come half up from below. On a side panel, the same from
    /// the right.
    #[test]
    fn halfway_each_is_half_in() {
        let pixels = slide(0.5, true).screenshot();
        assert_eq!(color_at(&pixels, 50.0, 10.0), Some(RED), "top half");
        assert_eq!(color_at(&pixels, 50.0, 40.0), Some(GREEN), "bottom half");
        assert_eq!(color_at(&pixels, 50.0, 60.0), None, "clipped to the box");

        let pixels = slide(0.5, false).screenshot();
        assert_eq!(color_at(&pixels, 30.0, 25.0), Some(RED), "left half");
        assert_eq!(color_at(&pixels, 70.0, 25.0), Some(GREEN), "right half");
    }

    #[test]
    fn the_one_at_rest_takes_a_click_anywhere_in_the_box() {
        for (position, expected) in [(0.0, "OpenGitHub"), (1.0, "LaunchApp")] {
            let mut ui = slide(position, true);
            ui.click_at(Point::new(5.0, 3.0));
            let sent: Vec<String> = ui
                .into_messages()
                .iter()
                .map(|m| format!("{m:?}"))
                .collect();
            assert_eq!(sent, [expected]);
        }
    }

    #[test]
    fn neither_takes_a_click_mid_slide() {
        let mut ui = slide(0.5, true);
        ui.click_at(Point::new(50.0, 10.0))
            .click_at(Point::new(50.0, 40.0));
        assert!(ui.into_messages().is_empty());
    }
}
