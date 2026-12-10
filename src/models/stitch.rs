// SPDX-License-Identifier: GPL-3.0-only
//! Stitching sliding-window previews into one transcript.
//!
//! A batch model with live previews on re-transcribes only the last few
//! seconds of a take every couple of seconds, so each `partial_stt` from it
//! (`source: "window"`) is a window onto the take, not the take so far. The
//! daemon stitches the same windows together for the text it types; the
//! applet stitches them the same way for the text it shows, so the two read
//! alike.
//!
//! Ported from Super Voice, super-libre/super-voice, GPL-3.0-only, the same
//! project and license as this applet: `find_overlap`, `merge_window_preview`
//! and their helpers and tests, from `super-voice-daemon/src/output/preview.rs`
//! (which `super-voice-daemon/src/output/typer.rs` folds previews in with), as
//! of cbee448. Only the logging is left out. A fix there belongs here too.

/// How much of the two texts the overlap search covers, in chars: the tail of
/// the running transcript and the head of the new window.
const STITCH_SPAN: usize = 160;

/// How far from the end of the transcript, and from the start of the window,
/// the shared text may end and start, in chars. Consecutive windows share
/// their last three seconds of audio, up to about sixty characters of speech,
/// and a small model rewords either end of that stretch freely: "It's more
/// breathing timing" then "a small breathing tiny model" share only
/// "breathing", thirty characters short of the transcript's end and thirty
/// into the window. A run further away than this is a coincidence ("the cat"
/// early in the transcript and again at the front of a window), and stitching
/// on a coincidence cuts the transcript there.
const STITCH_SLACK: usize = 64;

/// The shortest run of identical text that counts as two windows having heard
/// the same speech. Shorter runs (a common word and its space) line up by
/// coincidence, and a false match drops the transcript's tail; a missed one
/// only repeats a word.
const MIN_STITCH_OVERLAP: usize = 6;

/// A shorter run counts when it sits exactly at the seam, ending where the
/// transcript ends and starting where the window starts: a whole word in that
/// position is the seam itself. "…saying to text" followed by "Text right now"
/// is one "text", not two.
const MIN_SEAM_OVERLAP: usize = 3;

/// Where the tail of the running transcript and the head of a new window say
/// the same thing.
#[derive(Debug, PartialEq, Eq)]
struct Overlap {
    /// Byte offset in the transcript just past the shared text.
    session_end: usize,
    /// Byte offset in the window just past the shared text.
    preview_end: usize,
}

/// Case-fold one char to one char, so indices keep lining up.
fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Sentence punctuation the model puts on a window that ends at a pause. It
/// is not part of what the next window says about the same speech.
fn trim_trailing_punctuation(text: &str) -> &str {
    text.trim_end_matches(['.', ',', ';', ':', '!', '?'])
}

/// Whether `text` starts with `prefix`, ignoring case. Two windows that start
/// at the same audio can still differ in how the model capitalized their
/// first word.
fn starts_with_ignoring_case(text: &str, prefix: &str) -> bool {
    let mut text = text.chars();
    prefix
        .chars()
        .all(|p| text.next().is_some_and(|t| fold(t) == fold(p)))
}

/// The longest run of text the end of `session` and the start of `preview`
/// have in common, compared case-insensitively.
///
/// Only a run that ends within [`STITCH_SLACK`] of the end of `session` and
/// starts within [`STITCH_SLACK`] of the start of `preview` counts, and it
/// must be at least [`MIN_STITCH_OVERLAP`] chars, or [`MIN_SEAM_OVERLAP`]
/// when it sits exactly at the seam. Among equally long runs the one starting
/// earliest in the window wins: the window's head is the shared audio.
///
/// The offsets are byte offsets, so slicing either text with them never lands
/// inside a multibyte char.
fn find_overlap(session: &str, preview: &str) -> Option<Overlap> {
    // (byte start, byte end, folded char) for every char in each search span.
    let skip = session.chars().count().saturating_sub(STITCH_SPAN);
    let tail: Vec<(usize, usize, char)> = session
        .char_indices()
        .skip(skip)
        .map(|(b, c)| (b, b + c.len_utf8(), fold(c)))
        .collect();
    let head: Vec<(usize, usize, char)> = preview
        .char_indices()
        .take(STITCH_SPAN)
        .map(|(b, c)| (b, b + c.len_utf8(), fold(c)))
        .collect();
    let earliest_end = tail.len().saturating_sub(STITCH_SLACK);
    // Index in `tail` of the transcript's last char before any closing
    // punctuation: where a run has to end to sit at the seam.
    let core_end = trim_trailing_punctuation(session)
        .chars()
        .count()
        .checked_sub(skip + 1);

    // Longest common substring over two rows: `cur[j + 1]` is the length of
    // the common run ending at `tail[i]` and `head[j]`.
    let mut prev = vec![0usize; head.len() + 1];
    let mut cur = vec![0usize; head.len() + 1];
    // (len, run start in `head`, end index in `tail`, end index in `head`)
    let mut best: Option<(usize, usize, usize, usize)> = None;
    for (i, &(_, _, sc)) in tail.iter().enumerate() {
        for (j, &(_, _, pc)) in head.iter().enumerate() {
            let len = if sc == pc { prev[j] + 1 } else { 0 };
            cur[j + 1] = len;
            let start = j + 1 - len;
            let at_seam = core_end == Some(i) && start == 0;
            let long_enough = len >= MIN_STITCH_OVERLAP || (at_seam && len >= MIN_SEAM_OVERLAP);
            let qualifies = long_enough && i >= earliest_end && start < STITCH_SLACK;
            if qualifies
                && best.is_none_or(|(best_len, best_start, _, _)| {
                    len > best_len || (len == best_len && start < best_start)
                })
            {
                best = Some((len, start, i, j));
            }
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    best.map(|(_, _, i, j)| Overlap {
        session_end: tail[i].1,
        preview_end: head[j].1,
    })
}

/// Fold a sliding-window preview into the running transcript.
///
/// Early in a take the buffer is shorter than the window, so consecutive
/// windows are re-reads of the whole take and one extends the other. Once the
/// take outgrows the window, each window is only its last few seconds, and the
/// text it shares with the transcript ([`find_overlap`]) is where the
/// transcript continues from. With nothing shared, the window is appended
/// whole: a repeated word beats a preview that stops growing, and the final
/// pass replaces the preview anyway.
#[must_use]
pub fn merge_window_preview(session: &str, preview: &str) -> String {
    if session.is_empty() {
        return preview.to_string();
    }
    // A re-read of the whole take so far. The two readings may differ in the
    // capital on the first word or the period at the end, which is not a
    // disagreement about the speech: "after" then "After doing the first
    // review" used to fail this check and be appended as "After After doing".
    let session_core = trim_trailing_punctuation(session);
    if starts_with_ignoring_case(preview, session_core) {
        return preview.to_string();
    }
    if starts_with_ignoring_case(session_core, trim_trailing_punctuation(preview)) {
        return session.to_string();
    }
    if let Some(overlap) = find_overlap(session, preview) {
        let session_tail = &session[overlap.session_end..];
        let preview_tail = &preview[overlap.preview_end..];
        // The transcript never shrinks: a window that ends inside the shared
        // text has nothing new to add yet.
        if preview_tail.chars().count() >= session_tail.chars().count() {
            return format!("{}{preview_tail}", &session[..overlap.session_end]);
        }
        return session.to_string();
    }
    format!("{session} {preview}")
}

#[cfg(test)]
mod tests {
    //! The daemon's own tests of the stitching, as they stand there.
    use super::{find_overlap, merge_window_preview};

    /// The shared text is the end of the transcript and the start of the window.
    #[test]
    fn find_overlap_locates_the_shared_text_at_the_seam() {
        let session = "hello my name is jorge";
        let preview = "name is jorge and i like";
        let o = find_overlap(session, preview).expect("the windows share text");
        assert_eq!(&session[..o.session_end], "hello my name is jorge");
        assert_eq!(&preview[o.preview_end..], " and i like");
    }

    /// A window's first word is capitalized by the model as if it opened a
    /// sentence; that must not hide the overlap.
    #[test]
    fn find_overlap_ignores_case() {
        let session = "hello my name is Jorge";
        let preview = "Name is Jorge and I like";
        let o = find_overlap(session, preview).expect("case must not matter");
        assert_eq!(&preview[o.preview_end..], " and I like");
    }

    /// A run that ends well before the transcript's end is a coincidence, not
    /// the seam: stitching on it would cut the transcript there.
    #[test]
    fn find_overlap_rejects_a_run_far_from_the_seam() {
        assert_eq!(
            find_overlap(
                "the cat sat on the mat and then it slept for a very long time in the warm afternoon sun",
                "the cat sat purring"
            ),
            None
        );
    }

    /// A small model rewords both ends of the shared stretch. "I'm trying
    /// whisper. It's more breathing timing" and "And a whisper, a small
    /// breathing tiny model" share "breathing" thirty characters short of the
    /// transcript's end and thirty into the window, and that is still the
    /// seam.
    #[test]
    fn find_overlap_survives_a_reworded_seam() {
        let session = "I'm trying whisper. It's more breathing timing";
        let preview = "And a whisper, a small breathing tiny model";
        let o = find_overlap(session, preview).expect("breathing is shared");
        // The run is "breathing" plus whatever its neighbours happen to share
        // ("timing" and "tiny" both start with "ti"); where exactly it ends is
        // immaterial as long as the transcript keeps its text up to there and
        // the window supplies the rest.
        assert!(
            session[..o.session_end].contains("more breathing"),
            "run ends at {:?}",
            &session[..o.session_end]
        );
        assert!(
            preview[o.preview_end..].ends_with("ny model"),
            "window continues with {:?}",
            &preview[o.preview_end..]
        );
    }

    /// A whole word exactly at the seam is the seam, however short.
    #[test]
    fn find_overlap_accepts_a_whole_word_exactly_at_the_seam() {
        let o = find_overlap("i went to the", "the store").expect("the seam word");
        assert_eq!(o.session_end, 13);
        assert_eq!(o.preview_end, 3);
        // The transcript's closing period does not move the seam.
        let o = find_overlap("saying to text.", "Text right now").expect("the seam word");
        assert_eq!(o.session_end, 14);
        assert_eq!(o.preview_end, 4);
    }

    /// Short runs that do not sit at the seam are still coincidences.
    #[test]
    fn find_overlap_rejects_a_short_run_away_from_the_seam() {
        // "like" ends the transcript but the window does not start with it.
        assert_eq!(find_overlap("and i like", "we like it"), None);
        // Two characters are never enough, even at the seam.
        assert_eq!(find_overlap("i went to", "to be"), None);
    }

    /// Two equally long runs: "hello " at the window's start and " world"
    /// deeper in. The window's head is the shared audio, so the first wins:
    /// picking the second would splice nothing on and freeze the preview.
    #[test]
    fn find_overlap_prefers_the_run_at_the_windows_start() {
        let o = find_overlap("hello world", "hello there world").expect("runs exist");
        assert_eq!(o.session_end, 6);
        assert_eq!(o.preview_end, 6);
    }

    /// The offsets are byte offsets: slicing with them must not split a
    /// multibyte char.
    #[test]
    fn find_overlap_returns_byte_offsets_safe_for_slicing() {
        let session = "café au lait";
        let preview = "au lait please";
        let o = find_overlap(session, preview).expect("shared text");
        assert_eq!(&session[..o.session_end], "café au lait");
        assert_eq!(&preview[o.preview_end..], " please");
    }

    #[test]
    fn merge_starts_the_transcript_from_the_first_window() {
        assert_eq!(merge_window_preview("", "hello"), "hello");
    }

    /// Early in a take every window is a re-read of the whole take so far.
    #[test]
    fn merge_extends_when_the_window_is_a_re_read_of_the_whole_take() {
        assert_eq!(
            merge_window_preview("hello my name", "hello my name is jorge"),
            "hello my name is jorge"
        );
    }

    /// The model gave the first window lowercase and the second a capital.
    /// Same speech; the second extends the first. This used to type "After
    /// After".
    #[test]
    fn merge_extends_when_the_re_read_differs_only_in_case() {
        assert_eq!(
            merge_window_preview("after", "After doing the first review"),
            "After doing the first review"
        );
    }

    /// A window that ends at a pause gets a period the next re-read does not
    /// repeat mid-sentence.
    #[test]
    fn merge_extends_past_the_windows_closing_punctuation() {
        assert_eq!(
            merge_window_preview("after doing.", "After doing the first review"),
            "After doing the first review"
        );
    }

    #[test]
    fn merge_keeps_the_transcript_when_a_shorter_re_read_differs_only_in_case() {
        assert_eq!(
            merge_window_preview("After doing the first review", "after."),
            "After doing the first review"
        );
    }

    #[test]
    fn merge_keeps_the_transcript_when_the_window_is_a_shorter_re_read() {
        assert_eq!(
            merge_window_preview("hello my name is jorge", "hello my name"),
            "hello my name is jorge"
        );
    }

    #[test]
    fn merge_continues_from_the_shared_text() {
        assert_eq!(
            merge_window_preview("hello my name is jorge", "name is jorge and i like"),
            "hello my name is jorge and i like"
        );
    }

    /// The previous window ended mid-word. The new window heard the whole
    /// word, and its reading replaces the fragment.
    #[test]
    fn merge_takes_the_windows_reading_of_a_word_cut_at_the_seam() {
        assert_eq!(
            merge_window_preview("hello my name is jor", "my name is jorge and i"),
            "hello my name is jorge and i"
        );
    }

    /// A window that ends inside the shared text has nothing new; the
    /// transcript must not lose what it already had.
    #[test]
    fn merge_never_shrinks_the_transcript() {
        assert_eq!(
            merge_window_preview("hello my name is jorge", "name is jorge"),
            "hello my name is jorge"
        );
        assert_eq!(
            merge_window_preview("my name is jorge washington", "name is jorge"),
            "my name is jorge washington"
        );
    }

    /// What the whisper take produced as "…to text. text right now".
    #[test]
    fn merge_stitches_a_whole_word_at_the_seam() {
        assert_eq!(
            merge_window_preview("what I'm saying to text.", "Text right now"),
            "what I'm saying to text right now"
        );
    }

    #[test]
    fn merge_continues_from_a_reworded_seam() {
        assert_eq!(
            merge_window_preview(
                "I'm trying whisper. It's more breathing timing",
                "And a whisper, a small breathing tiny model"
            ),
            "I'm trying whisper. It's more breathing tiny model"
        );
    }

    /// No shared text at all: append rather than stall. The stitched preview
    /// may repeat a word; a preview that stops growing looks like recognition
    /// died.
    #[test]
    fn merge_appends_when_nothing_is_shared() {
        assert_eq!(
            merge_window_preview("hello there", "how are you"),
            "hello there how are you"
        );
    }
}
