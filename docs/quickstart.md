# Using ubcast

## Share your screen

On the computer whose screen you want to share, open a terminal in the directory
containing the executable. With the
[runtime dependencies](https://github.com/idlesign/ubcast/blob/HEAD/INSTALL.md#runtime-dependencies)
in place, run:

```bash
./ubcast
```

On Wayland, select a screen or a window when prompted. On X11, ubcast shares the
entire desktop. Open the printed address on a device on the same local network.
Include the PIN after `#` in the address, or enter it on the connection page.
The viewer uses English unless the browser’s primary language is Russian. It tries
to enter fullscreen when playback starts and leaves fullscreen after disconnecting.
If the browser requires a user gesture, use the fullscreen icon. Select the **X**
on the right to return to the connection screen without stopping the sender. The
viewer also returns to that screen if the sender stops sharing. To stop the sender, press
`Ctrl+C` in its terminal. The terminal shows the viewer’s IP address when it
connects or disconnects.

## Share video with sound

ubcast shares the sound sent to the default PipeWire playback device. It does
not open a microphone. This includes other apps playing through that device,
even if you selected only one window. When PulseAudio compatibility and `pactl`
are available, ubcast uses that interface for steadier audio buffering; otherwise
it captures through PipeWire directly. If audio capture fails, video continues.
If the browser starts muted, select **Enable sound** in the viewer. Adjust
the listening volume on the viewing device.

To silence only the sender, mute its speakers, not the player app. This keeps
the stream audible when the sound system provides audio before speaker volume
and mute are applied. If the stream also goes silent, use a virtual output
with no speakers instead:

1. On a PipeWire desktop with PulseAudio support, install `pactl` if needed
   (`sudo apt install pulseaudio-utils` on Ubuntu), then run:

   ```bash
   pactl load-module module-null-sink sink_name=ubcast_silent sink_properties=device.description=ubcast-silent
   ```

2. In system sound settings, select **ubcast-silent** as the output and leave
   it unmuted. Reconnect the viewer if it was already open.
3. When you are done, select your speakers again and run
   `pactl unload-module <module-id>` with the number printed by the first command.

To disable audio capture entirely, run:

```bash
./ubcast --no-audio
```

## Reduce the load on the sender

ubcast captures only while a viewer is connected. It defaults to 720p, up to
30 frames per second. For photos, lower the frame rate without reducing the
picture size:

```bash
./ubcast --fps 10
```

If playback stutters, try `--fps 15`. The default video bitrate is 4000 kbit/s
for 1080p and 3000 kbit/s for 720p. To override it, pass `--vrate` in kbit/s,
for example:

```bash
./ubcast --vrate 6000
```

Audio defaults to 96 kbit/s and has a separate `--arate` option:

```bash
./ubcast --arate 128
```

For a sharper picture on a faster computer and network, use `--resolution 1080p`.

## Troubleshoot a connection

- Run `./ubcast --test-pattern` to check video playback without sharing your
  desktop or its audio.
- Add `--debug` to enable diagnostic reports, including audio RTP timing.
- If ubcast chose the wrong network interface, pass your computer's local IPv4
  address with `--bind`.
- The page uses TCP and the stream uses UDP, both on port `8081` unless changed
  with `--port`. If the page opens but playback does not start, check the firewall
  and make sure the router is not isolating the devices.
- On Wayland, check that PipeWire, a session manager such as WirePlumber, and a
  screencast portal backend are running if the desktop dialog or video is missing.
  ubcast automatically uses VA-API and DMABuf when available. On GNOME, this also
  avoids a Mutter bug that stopped other kinds of capture during fullscreen playback.
  If a fullscreen application freezes, shifts, or crops the cast, install the
  [Disable Unredirect](https://extensions.gnome.org/extension/8008/disable-unredirect/)
  extension for a persistent workaround on GNOME 48–50. This keeps fullscreen
  windows composited and may slightly reduce graphics performance. For a
  one-session check, run `global.compositor.disable_unredirect()` in Looking Glass
  (Alt+F2, then `lg`). Keep Mutter up to date for upstream fixes.
- If there is no sound, check the viewing device’s audio output and volume.
  On the sender, make sure ubcast was started without `--no-audio`, PipeWire is
  running, and the app is playing to the default output. Reconnect after
  changing that output.

## Keep access local

Use ubcast only on a trusted local network and do not forward its port to the
internet. WebRTC encrypts video and audio, but the page and PIN exchange use HTTP.
The PIN changes at each restart. Only one viewer can watch at a time; a new
connection replaces the previous one. After five incorrect PINs, wait 30 seconds
before trying again.

On a trusted network, `--no-pin` disables PIN validation and connects the viewer
automatically after the page loads. Anyone on the selected network can watch or
replace the stream. Leaving through the viewer's **X** button does not reconnect
automatically. The sender prints no PIN in this mode.

## Check the build version

The connection page, startup output, and `./ubcast --version` show the same build
identifier. The ten digits after the hyphen record the build time in UTC
(`YYMMDDHHMM`).
