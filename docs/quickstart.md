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
The viewer uses English unless the browser’s primary language is Russian. Use
the fullscreen icon to fill the display, or select the **X** on the right to
return to the connection screen without stopping the sender. The viewer also
returns to that screen if the sender stops sharing. To stop the sender, press
`Ctrl+C` in its terminal. The terminal shows the viewer’s IP address when it
connects or disconnects.

## Share video with sound

ubcast shares the sound sent to the default PipeWire playback device. It does
not open a microphone. This includes other apps playing through that device,
even if you selected only one window. If audio capture fails, video continues.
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

For smoother motion in videos, try `./ubcast --resolution 720p --fps 30`.

## Reduce the load on the sender

ubcast captures only while a viewer is connected. It defaults to 1080p, up to
15 frames per second. For photos, lower the frame rate without reducing the
picture size:

```bash
./ubcast --fps 10
```

If playback still stutters, also pass `--resolution 720p`.

## Troubleshoot a connection

- Run `./ubcast --test-pattern` to check video playback without sharing your
  desktop or its audio.
- If ubcast chose the wrong network interface, pass your computer's local IPv4
  address with `--bind`.
- The page uses TCP and the stream uses UDP, both on port `8081` unless changed
  with `--port`. If the page opens but playback does not start, check the firewall
  and make sure the router is not isolating the devices.
- On Wayland, check that PipeWire, a session manager such as WirePlumber, and a
  screencast portal backend are running if the desktop dialog or video is missing.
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

## Check the build version

The connection page, startup output, and `./ubcast --version` show the same build
identifier. The ten digits after the hyphen record the build time in UTC
(`YYMMDDHHMM`).
