applet := 'super-cosmic-applet'
bin_dir := '/usr/local/bin'
share_dir := '/usr/local/share'

# Clippy, with the same gate as CI and as Super Voice: library and binary,
# not the tests
check *args:
    cargo clippy {{ args }} -- -W clippy::pedantic -D warnings -D unused_must_use

# Check formatting without modifying files
fmt-check:
    cargo fmt --all -- --check

# Format the code
fmt:
    cargo fmt --all

test *args:
    cargo test {{ args }}

# The tests live in the modules they test, so the report counts them along
# with the code; there is no tests/ directory to leave out.
#
# Measure coverage, requires cargo-llvm-cov. Usage: just coverage [--html]
coverage *args:
    cargo llvm-cov --locked --remap-path-prefix {{ args }}

# Coverage for CI: write lcov.info and print a summary.
coverage-lcov:
    cargo llvm-cov --locked --remap-path-prefix --lcov --output-path lcov.info
    cargo llvm-cov report --summary-only

build-release *args:
    cargo build --release {{ args }}

# Fail if the applet binary carries the wgpu renderer. A GPU renderer in a
# panel applet is ~85 MB of RSS per instance and no visible symptom, and
# nothing in the manifest can refuse the feature that brings it: only the
# artifact tells.
check-renderer: build-release (check-binary-renderer 'target/release/' + applet)

# The same check, on the binary at `bin`
check-binary-renderer bin:
    #!/usr/bin/env bash
    set -euo pipefail
    if grep -aq iced_wgpu '{{ bin }}'; then
        echo "{{ bin }} links iced_wgpu. The applet must render with tiny-skia." >&2
        exit 1
    fi
    echo "{{ bin }} renders with tiny-skia, without wgpu."

# Everything CI runs
ci: fmt-check check test check-renderer

# Remove build artifacts
clean:
    cargo clean

# Remove build artifacts, and what coverage leaves outside target/: the lcov
# report `coverage-lcov` writes and the profile data a run can drop here.
clean-all: clean
    rm -f lcov.info *.profraw *.profdata

# Fail unless `tag` is v<the version in Cargo.toml>, e.g. v0.1.0 or
# v0.2.0-beta.1
check-tag tag:
    #!/usr/bin/env bash
    set -euo pipefail
    version=$(cargo metadata --no-deps --format-version 1 | jq -r '.packages[0].version')
    if [ '{{ tag }}' != "v$version" ]; then
        echo "Tag {{ tag }} does not match Cargo.toml's version, $version. Tag v$version, or bump the version first." >&2
        exit 1
    fi
    echo "Tag {{ tag }} matches Cargo.toml."

# Build the tarball a release publishes for `target`, into dist/:
# super-cosmic-applet-<target>[-beta].tar.gz, holding the binary, its launcher
# entries and its icon where super-engine's installer looks for them. A
# prerelease `tag` (one with a `-`, like v0.2.0-beta.1) gets the -beta suffix.
package target tag='':
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build --release --locked --target '{{ target }}'
    bin='target/{{ target }}/release/{{ applet }}'
    just check-binary-renderer "$bin"
    stage=$(mktemp -d)
    trap 'rm -rf "$stage"' EXIT
    chmod 0755 "$stage"
    install -Dm0755 "$bin" "$stage/{{ applet }}"
    for side in full left right clock; do
        install -Dm0644 "resources/{{ applet }}-$side.desktop" "$stage/resources/{{ applet }}-$side.desktop"
    done
    install -Dm0644 'resources/icons/hicolor/scalable/apps/{{ applet }}.svg' \
        "$stage/resources/icons/hicolor/scalable/apps/{{ applet }}.svg"
    suffix=''
    case '{{ tag }}' in v*-*) suffix='-beta' ;; esac
    mkdir -p dist
    tarball="dist/{{ applet }}-{{ target }}$suffix.tar.gz"
    tar -czf "$tarball" -C "$stage" .
    echo "$tarball"

# Install the applet, its launcher entries and its icon under /usr/local, as
# Super Voice's installer does. Escalates with sudo for the copy.
install: build-release
    sudo install -Dm0755 target/release/{{ applet }} {{ bin_dir }}/{{ applet }}
    for side in full left right clock; do \
      sudo install -Dm0644 resources/{{ applet }}-$side.desktop {{ share_dir }}/applications/{{ applet }}-$side.desktop; \
    done
    sudo install -Dm0644 resources/icons/hicolor/scalable/apps/{{ applet }}.svg {{ share_dir }}/icons/hicolor/scalable/apps/{{ applet }}.svg

# Remove what `install` put in place
uninstall:
    sudo rm -f {{ bin_dir }}/{{ applet }}
    sudo rm -f {{ share_dir }}/applications/{{ applet }}-full.desktop {{ share_dir }}/applications/{{ applet }}-left.desktop {{ share_dir }}/applications/{{ applet }}-right.desktop {{ share_dir }}/applications/{{ applet }}-clock.desktop
    sudo rm -f {{ share_dir }}/icons/hicolor/scalable/apps/{{ applet }}.svg

# Run one side against the running Super Voice daemon, for development
run side="full":
    cargo run -- --side {{ side }}
