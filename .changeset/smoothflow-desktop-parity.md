---
'@smooai/smooth': minor
---

SmoothFlow for Windows and Linux shows the board like the Mac app: projects and agents in one list, questions to answer, everybody's terminals on a project, teams, Start, Resume and Search, in light and dark. Its terminals select, copy, paste and search, open links, and take dropped files and pasted pictures as a path. It has menus, settings, a folder picker, input methods and the Mac app's font. Diffs look and read as on the Mac, unified or side by side, with comments to send as one review. A new Pearls page shows every pearl in 3D, with search, and starts an agent on one.

On Windows agents now run without WSL: `smooth-daemon` hosts their terminals itself, reachable only by the user who started them.

There are packages to install, a setup program for Windows and a tarball for Linux. They bring their own daemon and `th`, which start with the app. Signed automatic updates are built in and switched off until there is a key.
