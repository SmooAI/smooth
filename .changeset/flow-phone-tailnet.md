---
'@smooai/smooth': minor
---

**Your phone can talk to your machine directly.** With `tailscale.phones` on, the pairing code carries your machine's tailnet address, and a paired phone connects straight to it: no Smoo account and no relay in between, still end-to-end encrypted. Only the socket for phones is shared, and devices that aren't paired are turned away. Big Smooth no longer ends other `tailscale serve` shares on the machine when it stops.

**And it finds your machine by itself.** While Settings, Phones is open, the phone app lists the machine, over Wi-Fi or Tailscale. Tap it, check that both screens show the same number, and click Allow. The code to scan is still there.
