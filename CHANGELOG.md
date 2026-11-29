# ubcast changelog

### v0.2.0 [2026-11-29]

* ++ Add `--no-pin` for automatic viewer connections on trusted networks, and enter fullscreen during playback when the browser allows it.
* ++ Add `--debug` for optional diagnostic reports.
* ++ Add separate `--vrate` and `--arate`, default to 720p at 30 fps and 3000/96 kbit/s, and print effective settings at startup.
* ++ Use VA-API with DMABuf on supported Wayland systems to keep fullscreen capture running.
* ++ Stabilize audio with PulseAudio-compatible capture and fixed 20 ms Opus packets, and reconnect after interrupted video capture.
* ++ Clear and focus the PIN field between connections, and hide the stop button with other fullscreen controls.
* ++ Preserve the video aspect ratio on browsers without reliable `object-fit` support.

### v0.1.1 [2026-11-29]

* ++ Initial release: share a Linux desktop and its audio in a browser on the local network.
