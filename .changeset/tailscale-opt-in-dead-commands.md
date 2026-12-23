---
'@smooai/smooth': minor
---

Sharing Big Smooth over Tailscale is now off unless you turn it on: `th settings set tailscale.serve true`, then restart with `th down` and `th up`. Before, `th up` shared it with your whole tailnet whenever Tailscale was running. The setup scripts for smoo-hub turn it on explicitly.

Removed `th operatives`, `pause`, `resume`, `steer`, `cancel`, `approve` and `access`. They called daemon routes that no longer exist and could only fail.
