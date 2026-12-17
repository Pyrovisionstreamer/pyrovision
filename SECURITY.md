# Security

Please report security problems **privately**, through GitHub's
[Report a vulnerability](https://github.com/Pyrovisionstreamer/pyrovision/security/advisories/new) form, and not
as a public issue. Say which part is affected (the engine, the TV app or the Host), which version, and how
to reproduce it. Fixes go into the next snapshot and release.

Pyrovision is pre-release software, designed for your home network. Streaming and pairing listen on
the local network only, and your streams go straight between your PC and your devices, never
through us. Pyrovision Host checks for updates by default, with a plain HTTPS download of a public
update list; you can turn that off under Updates in its settings.

## Known limits

- **The link between the TV app and Pyrovision Host isn't encrypted yet.** They talk over plain
  HTTP on your home network, and a paired TV sends its access token in the clear with every
  request. Someone who can watch that traffic can copy the token. It works from any address on
  your network and is enough to pair a streaming client of their own, which then sees your PC's
  screen and controls it with keyboard, mouse and controller. An encrypted link is designed but
  not built yet, and until every paired TV uses it, the plain link stays. Use Pyrovision only on a
  home network you trust, not on a guest or public network.
- **A fake PC can approve its own pairing.** Pairing doesn't prove to the TV that it's talking to
  your PC, so a device on your network that pretends to be a Pyrovision PC can answer the TV's
  pairing request and approve it at once. The TV then streams from that device and sends it your
  input. Your PC isn't at risk from this, and no pairing request shows on it. This limit is
  accepted for now; it will be looked at again if pairing ever works outside the home network.
