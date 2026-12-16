# Contributing

Thanks for your interest in Cacofone Streamer. Bug reports, ideas and pull requests are welcome.

Before a bigger change, read [ARCHITECTURE.md](ARCHITECTURE.md): it says where a new thing goes and which way the modules may depend on each other.

## Before you start

- For anything bigger than a small fix, open an issue first so we can agree on the approach.
- Security problems go to the address in [SECURITY.md](SECURITY.md), not to a public issue.

## Development

You need the Rust toolchain pinned in `rust-toolchain.toml`. `rustup` installs it automatically. On Linux the build also needs the ALSA headers and `pkg-config`: `sudo apt install libasound2-dev pkg-config` (Debian and Ubuntu). With [mise](https://mise.jdx.dev) you can also run `mise install`.

```sh
cargo build --workspace
cargo test --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
```

With mise, `mise run check` runs formatting, lint and tests together. CI runs the same checks on Linux, macOS and Windows, plus `cargo deny` for licenses and advisories.

## Local install and test scripts

Build, test and install the binaries without `cargo install`. Scripts for macOS and Linux are `.sh`, for Windows `.bat`. With [mise](https://mise.jdx.dev) they are one command on every system:

```sh
mise run install-cli        # builds and installs `streamer` (also: install-tui)
mise run test-cli           # tests the crate and smoke-tests the binary (also: test-core, test-tui)
mise run uninstall-cli      # removes it again (also: uninstall-tui)
```

Pass options after `--`, for example `mise run install-cli -- --prefix /opt/streamer --dry-run`. Without mise, run the script for your platform directly, for example `crates/cli/bin/install.sh` or `crates\cli\bin\install.bat`.

`mise run test-cli -- --live` additionally runs a real `streamer discover` on your network and asks you to confirm that your devices show up. It is for manual checks and never runs in CI.

The web interface has no install script: run it with `mise run web` (or `cargo run -p cacofone-streamer-web --`, from the repository root) and open `http://127.0.0.1:8080/`. Its page (`crates/web/assets/`) is built into the program, so restart it after a change to those files. The README has the details.

The default install location is `~/.local/bin` on macOS and Linux and `%LOCALAPPDATA%\Programs\cacofone-streamer\bin` on Windows. The scripts never change your `PATH`. They only remove binaries that they installed themselves.

The shared implementation is in `scripts/`; the folders `crates/*/bin/` hold thin wrappers per crate. Keep each `.sh` and its `.bat` twin behaving the same. `.bat` files must keep CRLF line endings (`.gitattributes` takes care of this).

## Measuring the web page

```
mise run lighthouse                          # Lighthouse on a phone, 5 runs, against a debug build
mise run lighthouse -- --release             # the same against a release build (minified style sheet): use this before a release
mise run lighthouse -- --runs 9              # more runs: the median of each category is checked, so more runs mean less noise
mise run lighthouse -- --url http://localhost:8080/   # measure a server that already runs, with your own speakers and station list
```

The task builds `streamer-web`, starts it on a free port with an empty configuration (so it sees the page as a first start does: no speaker is chosen) and runs Lighthouse with Chrome (it needs node and Chrome). It checks the median of each category: Performance at least 95, and Accessibility, Best Practices and SEO 100. It prints first and largest paint, total blocking time and layout shift as well, and stops the server at the end. It is not part of `mise run check` and not in CI: it needs a browser, and the speed of a run varies by a point or so.

Measure the address `localhost`. Lighthouse calls a plain `http://` page on another address, such as `http://192.168.0.121:8080/`, insecure and takes about 20 points off Best Practices. That is the address, not the page, and it is expected on a home network. Its tools are in `crates/web/perf/` and are installed on first use; CI's lint job does not install them.

## Fake devices for testing

`fake-upnp` simulates UPnP/DLNA devices on your network, so you can test without the hardware. Every identity is synthetic.

```sh
mise run fake-upnp -- --list                                   # preset names
mise run fake-upnp -- --preset box-with-embedded --announce-interval 5
```

Then run `streamer discover --watch` in another terminal. A simulator on the **same machine** is found through its announcements only, because `streamer` does not receive its own searches; run the simulator on another machine for a full search test. Ctrl-C stops it and sends a goodbye. Options: `--name`, `--count`, `--bind`, `--port`, `--max-age`, `--no-multicast` (see `--help`). The same crate (`crates/testkit`) provides `FakeDevice` for tests.

## Commits and pull requests

- One line per commit in the form `type(scope): message`, for example `fix(core): handle devices that answer discovery twice`.
- Keep pull requests focused and make sure CI passes.
- New dependencies must be licensed under MIT, Apache-2.0 or another license listed in `deny.toml`.

## License

By contributing you agree that your work is dual licensed under the MIT license and the Apache License 2.0, as described in the [README](README.md#license).
