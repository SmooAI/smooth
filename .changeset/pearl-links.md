---
'@smooai/smooth': minor
---

**Say how pearls belong together.** `th pearls link add <pearl> part-of <pearl>` links two pearls, also across projects. A pearl can be part of another, follow it, be a duplicate of it, or be related to it. `th pearls show` lists the links from both ends, and links never hold a pearl back. `th pearls link import` adds many from a file, with a dry run and an undo.

**Projects have a place.** `th pearls projects` now shows every project under the one it is part of. Set that with `th pearls projects set <project> --part-of <project>`. `th pearls graph` prints every pearl on the machine and what connects them as JSON.
