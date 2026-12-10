# Super Applet

[![coverage](https://img.shields.io/endpoint?url=https://super-libre.github.io/super-cosmic-applet/coverage.json)](https://super-libre.github.io/super-cosmic-applet/)

<img src="resources/icons/hicolor/scalable/apps/super-cosmic-applet.svg" width="96" height="96" alt="Super Applet">

A COSMIC panel applet for [Super Voice](https://github.com/super-libre/super-voice).
It shows what each of its two features is doing:

1. While speech to text records, it draws your microphone. While it
   transcribes, it shows a working animation.
2. While text to speech speaks, it draws what is playing. While it prepares
   the first audio, it shows the same working animation.
3. When both are active at once, it switches between them every few seconds.
   Both draw in the style and loading animation set in the popup, each in its
   own gradient from the color pair picked there.
4. The rest of the time it shows its icon. Click it for settings and each
   feature's status.

With **Show Live Transcript** on, under **Visualization Style** in the
popup, the Full applet and clock mode show your words while you dictate,
in place of the bars, like a caption: each word appears where it will stay,
and when the line is full it moves over once to make room. The last few
words show fainter while the speech model may still change them. The words
are drawn in the panel's text color and font, like the clock. The bars
show until the first words arrive. The Left and Right halves, and a side
panel, keep their bars. Turning it on asks Super Voice for permission to
read transcripts, in its consent dialog. Words arrive only when Super Voice makes live previews:
with a realtime model, or with **Preview typing** on in Super Voice for
other models.
It's off by default.

It can also stand in for COSMIC's clock. In clock mode it shows the time
and date the way COSMIC's clock applet does, with that applet's settings
from COSMIC Settings. While a feature is active, the clock slides away and
the full visualization slides in, then the clock slides back. Its popup
opens on the calendar; the gear in its header leads to the status and
settings.

The applet talks to the Super Voice daemon over its Unix socket, with one
session for both features.

## Install

Super Voice's installer installs the applet. To try a local build:

```sh
just install     # build, then copy into /usr/local (asks for sudo)
just uninstall
```

Then add "Super Applet" to a panel in COSMIC Settings. Pick Full, or the Left
and Right halves for either side of the panel's center, or Clock in place of
COSMIC's own clock. Every copy shares one
set of settings, in `~/.config/super-cosmic-applet/settings.ron`: a change made
in one popup shows in the others.

## Develop

Run every check through `just`:

```sh
just ci          # format, clippy, tests
just check       # clippy only
just test
just run         # run the full applet against the running daemon
just run clock   # the same, in clock mode
```

The applet takes the daemon's names from Super Voice's registry types crate,
and super-engine's client for the rest. `Cargo.toml` explains why both must
name the same super-engine revision.

## Release

A release publishes the tarballs Super Voice's installer installs the applet
from. To cut one:

1. Set `version` in `Cargo.toml`, run `just check` so `Cargo.lock` picks it
   up, and commit both files.
2. Tag the commit `v<version>`, like `v0.2.0` or `v0.2.0-beta.1`, and push
   the tag.
3. The release workflow checks the tag against `Cargo.toml`. It builds the
   x86_64 and aarch64 tarballs, then publishes them with a `SHA256SUMS`. A tag
   with a `-` publishes a prerelease.

`just package <target> [tag]` builds the same tarball locally, into `dist/`.

## License

GPL-3.0-only. See [LICENSE](LICENSE).
