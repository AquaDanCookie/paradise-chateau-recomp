<p align="center">
  <img src="assets/icon.png?v=1" width="112" alt="Paradise Chateau icon">
</p>

<h1 align="center">Paradise Chateau Recompiled</h1>

<p align="center">
  The browser game <a href="https://paradisechateau.com/">Paradise Chateau</a>
  as a native Rust program for Linux and Windows. The game's scripts are
  translated to Rust and compiled, and a small runtime written for this port
  takes the place of the Godot engine. The first start downloads the game's art
  and music, and from then on it runs offline.
</p>

<p align="center">
  <img alt="Rust 1.90+" src="https://emblem.xdan.cc/badge.svg?label=rust&amp;message=1.90%2B&amp;look=connected&amp;labelColor=%233D3D3D&amp;color=%23903C3C&amp;icon=rust">
  <img alt="Platform: Linux and Windows" src="https://emblem.xdan.cc/badge.svg?label=platform&amp;message=Linux%20%7C%20Windows&amp;look=connected&amp;labelColor=%233D3D3D&amp;color=%23903C3C&amp;icon=linux">
  <img alt="License: MIT" src="https://emblem.xdan.cc/badge.svg?label=license&amp;message=MIT&amp;look=connected&amp;labelColor=%233D3D3D&amp;color=%23903C3C&amp;icon=material-symbols:license">
</p>

<p align="center">
  <img src="docs/menu.png?v=1" alt="The main menu running in the native build" width="49%">
  <img src="docs/foyer.png?v=1" alt="The foyer of the chateau in the native build" width="49%">
</p>

---

This is an unofficial fan project. It is not affiliated with Lucy Bedroque or
the people who made the game.

## What works

- The whole game as published in version 0.3.5: every room, puzzle, cutscene
  and dialogue, the platformer section, and the credits
- Saving and continuing, with one save slot as in the original
- The intro video, music, and positional sound
- Whole-number scaling, with the website's wallpaper and frame around the
  picture when the window is larger than the game
- Widescreen, fullscreen on F11, and any frame rate at normal game speed
- Walking with WASD, the arrow keys or the mouse
- A Discord status with the current room
- Updates from inside the game

## Settings

Press F1 in the game to open the menu, and F1 or Esc to close it. The picture
starts at the original look, and a button restores it.

<img src="docs/settings.png?v=2" alt="The settings menu open over the ballroom in widescreen" width="640">

- **Picture** sets the shape (4:3 up to 21:9, or the whole window without a
  border), the resolution, the scaling, fullscreen, vertical sync and an FPS cap.
  The game runs at the same speed at any frame rate.
- **Effects** has a switch each for the posterize filter, dithering, fear
  vignette, TV filter, light shafts and moonlight shadows.
- **Game** has keyboard walking, the Discord status, and updates. Automatic
  updates are off until you turn them on.

The settings are kept in `display.cfg` next to the saves. On Linux, "Add to the
app menu" makes a launcher. Wayland desktops take the taskbar icon from it.

## Install

Download the archive for your system from the
[latest release](https://github.com/AquaDanCookie/paradise-chateau-recomp/releases/latest).

### Linux

```bash
tar -xzf paradise-chateau-recomp-*-linux.tar.gz
cd paradise-chateau-recomp-*-linux
./paradise-chateau
```

You need a graphics driver with Vulkan support and ALSA (`libasound.so.2`),
which desktop distributions normally include.

### Windows

1. Extract `paradise-chateau-recomp-*-windows.zip`.
2. Open `paradise-chateau.exe`.

The program is not signed, so SmartScreen may ask before the first start.
Choose **More info**, then **Run anyway**. You need a graphics driver with
Vulkan support.

### RecompLauncher

Each release carries a `recomplauncher.json`, so
[RecompLauncher](https://recomplauncher.com) can set the game up, show its
settings and back up the saves. Its rules leave getting the game data to you:
download [index.pck](https://paradisechateau.com/index.pck) (85 MB) and choose it
when the launcher asks. Started from there, the game keeps its saves in the
launcher's folder, downloads nothing, and leaves updates to the launcher.

### Game data

The art, music and text belong to the game's authors and are not part of this
project. On the first start the program downloads them (85 MB) from
paradisechateau.com, checks them against a known SHA-256, and keeps them for
later starts, which need no connection. Only the updater goes online after that,
and only when you use it or turn on automatic updates.

If the website has moved on to another version, the program looks for the
original file in the Wayback Machine and accepts it only if the SHA-256 matches.
`PC_DATA_URL` can name another place to download it from, under the same check.

To use a file you already have, start the program with
`--game=/path/to/index.pck`. To set up a computer without internet access, download
[index.pck](https://paradisechateau.com/index.pck) elsewhere and put it in a
folder named `data` next to the program. `border-tile.png` and
`border-frame.png` from the same site are optional.

| | Linux | Windows |
| --- | --- | --- |
| Game data | `~/.local/share/paradise-chateau/data` | `%APPDATA%\Paradise Chateau\data` |
| Saves and settings | `~/.local/share/paradise-chateau/save` | `%APPDATA%\Paradise Chateau\save` |

## Build from source

The translated scripts are made from the game data, so they are not in the
repository. Generate them first. On Linux you also need the ALSA headers
(`libasound2-dev` on Debian and Ubuntu).

```bash
git clone https://github.com/AquaDanCookie/paradise-chateau-recomp
cd paradise-chateau-recomp
curl -fLo index.pck "https://paradisechateau.com/index.pck?v=0.3.5"
cargo run --release -p pc-recompiler -- index.pck crates/game/src/generated
cargo build --release
```

The program is then at `target/release/paradise-chateau`.

## How it is put together

| Folder | Contents |
| --- | --- |
| `crates/format` | Readers for the pack file, binary scenes and resources, and compiled GDScript |
| `crates/shaders` | Translates the game's shaders to GLSL for Vulkan |
| `crates/recompiler` | Turns the 256 script classes in the pack into about 60,000 lines of Rust, and the shaders into SPIR-V |
| `crates/runtime` | Scenes, physics, navigation, animation, interface, text, Vulkan renderer, audio and video |
| `crates/game` | The program itself: finds or downloads the data, starts the game and installs updates |
| `tools` | Scripts that produced the engine class tables and the licence list |

The runtime was checked against the original game running in Godot 4.7.1, by
driving both with the same input and comparing screenshots, positions and text
in all 23 rooms. With both running frame by frame on the same software
renderer, about 1 pixel in 14,000 differs. That count comes from the OpenGL
renderer used until version 1.2.0. The Vulkan one was then compared with it in
the same rooms: about 1 pixel in 34,000 differs on an RTX 3060, and 1 in 19,000
on a software renderer.

## Known limitations

- A build works with one version of the game. If the website replaces it and no
  archived copy exists, new installs need a new release of this project or an
  `index.pck` you saved earlier. Copies that already have their data keep
  working.
- The Windows build has been run under Wine, not yet on Windows itself.

## License

The code is under the [MIT License](LICENSE). Licences of the libraries it uses
are in [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt). Neither covers the
game's own content, including the icon and the screenshots shown here, which
belongs to its authors.
