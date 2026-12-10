# Steam Audio

`phonon.dll`, beside `nvforever.exe` in this archive, is the Steam Audio library by Valve
Corporation, version {VERSION}, as Valve released it: unmodified, in binary form.

- Copyright Valve Corporation and its contributors.
- Licensed under the Apache License, Version 2.0: `LICENSE-APACHE-2.0.txt` in this folder.
- Its source and releases: https://github.com/ValveSoftware/steam-audio
- The third-party software built into it, with each licence and notice, is in
  `THIRDPARTY.md` in this folder, copied unchanged from Valve's SDK. Part of it (Intel
  Integrated Performance Primitives) is binary only and may not be modified or reverse
  engineered.

It is not part of NVForever and not under NVForever's licence. NVForever loads it at run
time when the Advanced audio renderer is chosen, and plays without it when the file is
absent: deleting `phonon.dll` removes it.