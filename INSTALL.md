# Installing ubcast

## Runtime dependencies

The sender needs Linux, an active X11 or Wayland desktop session, GStreamer with
H.264 encoding, and `nice` from GNU coreutils. The viewer only needs a browser
that can play H.264 over WebRTC and, for sound, Opus.

### Ubuntu example

On Ubuntu 24.04 LTS or 26.04 LTS, install the runtime packages:

```bash
sudo apt install coreutils gstreamer1.0-tools pulseaudio-utils \
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad
```

For desktop audio on X11 or Wayland, or for any Wayland screen capture, install
the PipeWire components:

```bash
sudo apt install pipewire wireplumber gstreamer1.0-pipewire
```

On Wayland, also install a screencast portal backend for your desktop. For
GNOME, use `sudo apt install xdg-desktop-portal-gnome`.

`pulseaudio-utils` provides `pactl` for the recommended PulseAudio-compatible
desktop audio capture. Hardware H.264 encoding also needs a VA-API driver for
the GPU, such as `intel-media-va-driver` for supported Intel graphics. Without
one, ubcast falls back to software OpenH264 encoding.

## Run a downloaded executable

Use an executable built for your Linux system and CPU architecture. Save it
in any directory, make it executable if needed, and run it by path from your
graphical session, for example `./ubcast` from that directory. No Rust, Cargo, or
system-wide installation is needed.

## Install from source

Building from source requires Rust 1.91 or newer, `date` from GNU coreutils,
and a C toolchain (`sudo apt install build-essential` on Ubuntu). Install Rust
with [rustup](https://rustup.rs/) if needed.

```bash
git clone https://github.com/idlesign/ubcast.git
cd ubcast
cargo install --locked --path .
```

By default, Cargo installs the executable in `$HOME/.cargo/bin`. From a
terminal in your graphical session, run `ubcast` if that directory is on your
`PATH`, or run `"$HOME/.cargo/bin/ubcast"` directly.
