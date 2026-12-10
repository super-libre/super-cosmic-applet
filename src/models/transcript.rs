// SPDX-License-Identifier: GPL-3.0-only
//! What the user has said so far in the current dictation, as the daemon's
//! previews tell it, for the panel's live transcript.

use super::stitch::merge_window_preview;

/// What a `partial_stt` event's text spans, from its `source`.
///
/// The two read differently, and the daemon says which each one is because a
/// client can't tell from the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewSource {
    /// A realtime model's own running transcript: everything heard so far.
    /// Each one replaces the last.
    Stream,
    /// The last several seconds, re-transcribed: a window onto the take,
    /// stitched onto what came before by the words they share.
    Window,
}

impl PreviewSource {
    /// The source as the event names it. One the applet doesn't know reads
    /// as a [`Self::Stream`]: replacing the text can't repeat any of it.
    pub fn from_wire(name: Option<&str>) -> Self {
        match name {
            Some("window") => Self::Window,
            _ => Self::Stream,
        }
    }
}

/// The current take's words.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transcript {
    text: String,
}

impl Transcript {
    /// Fold a `partial_stt` in. Empty text is not a preview, as the daemon
    /// counts them, so it changes nothing.
    pub fn partial(&mut self, text: &str, source: PreviewSource) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        self.text = match source {
            PreviewSource::Stream => text.to_owned(),
            PreviewSource::Window => merge_window_preview(&self.text, text),
        };
    }

    /// The take's `final_stt`: the model's last word on all of it, which
    /// replaces whatever the previews made of it.
    pub fn finish(&mut self, text: &str) {
        let text = text.trim();
        if !text.is_empty() {
            text.clone_into(&mut self.text);
        }
    }

    /// Forget the take: a new one began, or this one is over.
    pub fn clear(&mut self) {
        self.text.clear();
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::{PreviewSource, Transcript};

    #[test]
    fn a_stream_preview_replaces_the_last() {
        let mut transcript = Transcript::default();
        transcript.partial("hello", PreviewSource::Stream);
        transcript.partial("hello my name", PreviewSource::Stream);
        assert_eq!(transcript.text(), "hello my name");

        // A realtime model may correct itself: its word is the last one.
        transcript.partial("Hello, my name's", PreviewSource::Stream);
        assert_eq!(transcript.text(), "Hello, my name's");
    }

    #[test]
    fn a_window_preview_is_stitched_onto_what_came_before() {
        let mut transcript = Transcript::default();
        transcript.partial("hello my name", PreviewSource::Window);
        transcript.partial("hello my name is jorge", PreviewSource::Window);
        transcript.partial("name is jorge and i like", PreviewSource::Window);
        assert_eq!(transcript.text(), "hello my name is jorge and i like");
    }

    /// A window that has nothing new keeps what the transcript had.
    #[test]
    fn a_window_never_takes_words_away() {
        let mut transcript = Transcript::default();
        transcript.partial("hello my name is jorge", PreviewSource::Window);
        transcript.partial("name is jorge", PreviewSource::Window);
        assert_eq!(transcript.text(), "hello my name is jorge");
    }

    #[test]
    fn an_empty_preview_changes_nothing() {
        let mut transcript = Transcript::default();
        transcript.partial("  ", PreviewSource::Stream);
        assert!(transcript.is_empty());
        transcript.partial("hello", PreviewSource::Stream);
        transcript.partial("", PreviewSource::Stream);
        transcript.finish(" ");
        assert_eq!(transcript.text(), "hello");
    }

    #[test]
    fn the_final_text_replaces_the_previews() {
        let mut transcript = Transcript::default();
        transcript.partial("hello my nam", PreviewSource::Window);
        transcript.finish("Hello, my name is Jorge.");
        assert_eq!(transcript.text(), "Hello, my name is Jorge.");
    }

    #[test]
    fn clearing_forgets_the_take() {
        let mut transcript = Transcript::default();
        transcript.partial("hello", PreviewSource::Window);
        transcript.clear();
        assert!(transcript.is_empty());
        // The next take's first window starts afresh, not stitched on.
        transcript.partial("goodbye", PreviewSource::Window);
        assert_eq!(transcript.text(), "goodbye");
    }

    #[test]
    fn the_source_is_read_from_its_wire_name() {
        assert_eq!(
            PreviewSource::from_wire(Some("window")),
            PreviewSource::Window
        );
        assert_eq!(
            PreviewSource::from_wire(Some("stream")),
            PreviewSource::Stream
        );
        assert_eq!(PreviewSource::from_wire(None), PreviewSource::Stream);
        assert_eq!(
            PreviewSource::from_wire(Some("sideways")),
            PreviewSource::Stream
        );
    }
}
