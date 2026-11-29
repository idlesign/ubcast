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
