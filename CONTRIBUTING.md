# Contributing to ubcast

## Report an issue

Open an [issue on GitHub](https://github.com/idlesign/ubcast/issues). Include the
output of `ubcast --version`, your Linux distribution, whether the desktop uses
X11 or Wayland, and the viewer browser. Do not include a PIN, a complete viewer
address, or private screen contents.

## Submit a change

Follow the project's [IDLE.md](https://github.com/idlesign/ubcast/blob/HEAD/IDLE.md)
rules. Run these checks from the project directory before opening a pull request:

```bash
cargo check --locked
cargo test --locked
```

Record user-facing changes in the
[changelog](https://github.com/idlesign/ubcast/blob/HEAD/CHANGELOG.md).

## Build and publish a release

On Linux, use Python 3.12+ and the [source build tools](INSTALL.md#install-from-source):

```bash
python3 release.py
```

The archive in `target/` contains the executable, license, and installation
instructions. Build on the oldest Linux distribution version you intend to support.

To publish, commit all changes, make sure the commit is already on GitHub,
and authenticate the [GitHub CLI](https://cli.github.com/). Then run:

```bash
python3 release.py --publish
```

This builds the archive, creates a new `v<version>` tag from the version in
`Cargo.toml`, and publishes the archive as a GitHub Release asset. It does not
push a branch or replace an existing tag. If publication fails after the tag
is created, check the tag and any draft release on GitHub before finishing
the release manually.
