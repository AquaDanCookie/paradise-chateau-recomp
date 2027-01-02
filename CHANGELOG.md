# Changelog

## [1.3.0] (2027-01-02)

### Changed

- The game now draws with Vulkan instead of OpenGL and needs a graphics driver
  with Vulkan support. The picture stays the same: across all 23 rooms, about 1
  pixel in 34,000 differs from 1.2.0 on an RTX 3060
- Higher frame rates without a cap. On an RTX 3060 the front yard went from 228
  to over 270 FPS at 2560x1440, and from 489 to 697 FPS at 640x480
- The game's shaders are compiled when the program is built, so your driver no
  longer has to translate them from text

## [1.2.0] (2027-01-01)

### Added

- Support for RecompLauncher: every release has a `recomplauncher.json` with the
  setup, 15 settings and the place of the saves. Started from the launcher, the
  game downloads nothing and leaves updates to it
- `--game=<file>` starts the game with an `index.pck` from anywhere

## [1.1.2] (2026-12-31)

### Changed

- With a saved game, the main menu's buttons sit lower, so "Continue" no longer
  touches the title

### Fixed

- In shapes wider than 4:3, the guest book's paper covered only part of the page
- Text lost a row of dots in places at resolutions between whole steps, such as
  1440x1080

## [1.1.1] (2026-12-31)

### Fixed

- Walking diagonally with the keyboard made the character flicker between facing
  sideways and facing forwards or back
- In shapes wider than 4:3, fades to black left the right side of the picture
  uncovered. The clock puzzle's board had gaps at its sides

## [1.1.0] (2026-12-30)

### Added

- Widescreen. The picture can be 4:3, 16:9, 16:10, 21:9 or the shape of the
  window, which leaves no border. Wider shapes show more of the room
- Walking with WASD and the arrow keys
- Discord status with the game's icon and the current room. It can be turned off
  in the menu
- An updater in the menu. It can also install new versions at every start, which
  is off until you turn it on. Downloads are checked and removed afterwards
- "Add to the app menu" on Linux, which also gives the window its taskbar icon

### Changed

- The front yard, the heaviest scene, went from about 95 to 570 FPS at the
  original resolution on an RTX 3060
- The menu has tabs, and the game's own window and fullscreen choice moved there
- Fullscreen, the window's size and whether it was maximized are kept for the
  next start

### Fixed

- After dragging a volume bar or turning an item, every click went to that same
  control until the right button was pressed
- The right half of the front door was dark. Mirrored objects were lit from the
  wrong side
- Dialogue choices sat one pixel off, and their lower edge was cut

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
