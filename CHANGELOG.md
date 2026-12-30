# Changelog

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
