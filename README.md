# ubcast

ubcast mirrors a Linux desktop and its playback audio to a browser on the same
local network. Share photos, slides, or videos with a computer, phone, tablet,
or TV without installing a viewer app or sending the stream through an online
service.

Visit the [ubcast website](https://idlesign.github.io/ubcast/) for an overview
and a quick start.

## Get started

After installing the [runtime dependencies](https://github.com/idlesign/ubcast/blob/HEAD/INSTALL.md#runtime-dependencies),
open a terminal in the directory where you saved the `ubcast` executable:

```bash
chmod +x ./ubcast
./ubcast
```

Open the address printed in the terminal, including the PIN after `#`, in the
viewer’s browser. Desktop sound is shared when available; use `./ubcast --no-audio`
to share video only.

See [usage and troubleshooting](https://github.com/idlesign/ubcast/blob/HEAD/docs/quickstart.md)
for fullscreen playback and options for slower computers or networks.
