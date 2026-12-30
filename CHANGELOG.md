# Changelog

## [1.0.2] (2026-12-30)

### Added

- A display settings menu on F1, made with Dear ImGui. It sets the rendered
  resolution (320x240 to 2880x2160, or matching the window), the scaling, the
  window size, vertical sync and an FPS cap
- Switches in that menu for the posterize filter, its dithering and number of
  colours, the fear vignette, the TV filter of the arcade game, the light
  shafts and the moonlight shadows
- Characters move smoothly on monitors faster than 60 Hz. The game itself still
  runs at its normal speed at any frame rate

### Fixed

- The picture now matches the original game almost exactly. Compared frame by
  frame in all 23 rooms, 1 pixel in about 19,000 still differs, nearly always by
  one step of the posterize filter
- Moonlight shadows, blending order, fades, animation timing and text edges
  follow the engine's own rules
- Grass and characters cast the same shadows as in the original

## [1.0.1] (2026-12-30)

### Added

- When the website no longer has the matching game data, the first start looks
  for the original file in the Wayback Machine
- `PC_DATA_URL` sets another address to download the game data from

### Fixed

- Bookshelves and a few other props were lit pixel by pixel. They now use the
  game's own per-corner lighting, which leaves some of their sides black
- The rug in the master bedroom was sharp where the website shows it blurred
- Objects near many lamps now pick their lights by the engine's rules

## [1.0.0] (2026-12-30)

First release, made from version 0.3.5 of the game.

### Added

- The full game as a native program for Linux and Windows, with its scripts
  translated to Rust and compiled
- A first start that downloads the game data from paradisechateau.com and
  checks it. Later starts need no connection
- Support for a `data` folder next to the program, for computers without
  internet access
- Whole-number scaling with the website's wallpaper and frame around the
  picture, and fullscreen on F11
- Saves and settings kept in the user's data folder

The Linux build was tested on Linux. The Windows build was tested under Wine.
