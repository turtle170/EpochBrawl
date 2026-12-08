# EpochBrawl

A battle sandbox where pixel-art fighters learn while you watch. Drop fighters from different
eras onto a 3D map, give them sides, and see who wins. They improve by fighting each other.

Offline by design: no accounts, no data collection, no online play.

## Install

macOS 13 or newer (Apple silicon or Intel), in Terminal:

```bash
curl -fsSL https://github.com/turtle170/EpochBrawl/releases/latest/download/install.sh | bash
```

64-bit Windows 10 or 11, in PowerShell:

```powershell
irm https://github.com/turtle170/EpochBrawl/releases/latest/download/install.ps1 | iex
```

Both installers download the latest release, check it against its published checksum and install
it for your user only. Nothing else has to be installed first.

- macOS: the app goes to `~/Applications` and is signed on your own Mac.
- Windows: the game goes to `%LOCALAPPDATA%\Programs\EpochBrawl` with a Start menu entry. It is
  not code-signed, so Windows may ask before running it.

Run the same command again to update.

## Play

- Pick a fighter and a side on the left, choose how many go down per click, then click or drag on
  the map. Walls, water and buildings are on the **Map** tab.
- Eight fighters: Swordsman, Spear & Shield, Archer, Musketeer, Cavalry, Ninja, Healer, Bomber.
- Fighters change the map. Spear & Shield raise barricades and Musketeers dig trenches, which
  soften arrows and shots but not melee or bombs. **Clear** removes what fighters built.
- Each has a basic attack (M1), skills and a special. Every third M1 hits harder. A hit stuns, so
  attacks chain into combos; the fifth hit of a combo frees the victim.
- The gold bar is the special meter. It fills by dealing damage, taking it and healing.
- Paint walls and water, or place buildings. Fighters can enter, climb and break through them.
- Right-drag moves the view, scroll zooms, `P` or space pauses, `1` to `8` pick a fighter.
- The panel on the right controls learning (**Learning** button or `L` hides it): the training
  pace, from off to every processor core, how each fighter behaves, and saving, restoring or
  resetting what they have learned. Brains from v0.1 carry over; their old files are not changed.
- **Unleashed**, in the top bar, trains on every core at full priority whatever the pace says, and
  shows the thousands of steps learned per second. Expect heat, battery drain and some stutter. It is off each
  time the game starts.

## Make your own characters

Press **New character files…**, choose a folder, and edit what appears in `my-character`: stats
and moves in `character.json`, the picture in `sprite.png`, and optional move scripts written in
[Luau](https://luau.org). The `README.md` inside explains each one. Then press
**Import character…** and choose that folder.

Scripts run in a sandbox with no access to your files or network, and a move can never do more
than the numbers it declares. You have all rights to what you create.

## Play in a browser

Tick **Browser play**, then press **Open**. The game shows in a browser on the same computer; the
desktop app stays in charge and must be running. The address contains a one-time key and only
answers on this computer.

## Your data, and removing the game

Learned brains and imported characters live in:

- macOS: `~/Library/Application Support/EpochBrawl`
- Windows: `%APPDATA%\EpochBrawl`

To remove the game, delete `~/Applications/EpochBrawl.app` on macOS, or the
`%LOCALAPPDATA%\Programs\EpochBrawl` folder and the Start menu entry on Windows. Delete the data
folder too if you do not want to keep your creations.

## Build from source

Needs [Rust](https://rustup.rs), the [.NET 11 SDK](https://dotnet.microsoft.com/download) and
Python 3. On macOS also the Xcode command line tools; on Windows the Visual Studio C++ build tools.

```bash
cargo build --release
```

```bash
dotnet run --project app -c Release
```

Run the tests with `cargo test`. Package with `scripts/package-mac.sh [arm64|x64]` or
`scripts/package-windows.ps1`. Pushing a tag like `v0.1.0` builds and publishes a release.

## License

Code: [Apache-2.0](LICENSE). Art, sound and other assets: all rights reserved, see
[ASSETS-LICENSE.md](ASSETS-LICENSE.md). Third-party notices ship inside every build.
