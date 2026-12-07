# EpochBrawl design

Date: 2026-12-07. Status: approved for building on 2026-12-07 (the owner asked to build until published without further design questions). Working folder name: DarwinBox (the project's former name).

Marking: statements without a mark are the owner's decisions. **[Call]** marks a decision made by the author that the owner can overturn. **[Open]** marks a point that needs the owner.

## 1. Intent

EpochBrawl is a desktop battle sandbox for general entertainment. A player places fighters, watches them fight, and watches them get better, because they are driven by reinforcement learning (RL) models that train against themselves while the player plays. The starting inspiration is neal.fun's Battle Draw. The look is 2.5D: 2D pixel-art fighters in a 3D world.

## 2. Goals, non-goals, anti-goals

### Goals for version 1
- Place fighters on a map and watch them fight.
- Eight built-in fighters: swordsman, spear and shield, archer, musketeer, cavalry, ninja, healer, bomber.
- Fighters learn live. They start with a small head start (approach and attack).
- Learning is saved on the player's machine and can be reset.
- Buildings that fighters can enter, climb, and break holes through, to hide in or walk through.
- Players tune the learning.
- Players create their own characters and movesets.
- macOS and Windows desktop app, with optional play in a browser on localhost.

### Non-goals, in every version
- Online multiplayer.
- Data collection of any kind.
- Accounts.

### Non-goals for version 1
- **[Call]** More than eight built-in fighters.
- **[Call]** An in-app sharing service or content browser. Players share creations as files.
- **[Call]** A built-in pixel editor.
- Linux, mobile, or a hosted web version.

### Anti-goals (the project fails if these happen)
- **[Call]** Learning is so slow or invisible that a player cannot tell fighters improve.
- **[Call]** Fighting stutters because training takes the machine.
- Anything costs money to build or publish.
- Anything published identifies the owner.

## 3. Constraints
- Building and publishing must be completely free.
- The owner is anonymous.
- Code is licensed under Apache 2.0. Project assets are all rights reserved.
- Players have all rights to what they create. **[Call]** This includes brains trained on their machine.
- Players are responsible for having the rights to images they import.
- Engine in Rust. Frontend and UI in C# with Avalonia UI.
- All art and sound are original. Battle Draw and Paper Mario are inspiration only.
- Development machine: Apple M5, 16 GB RAM.

## 4. Experience

### Modes
- **[Call]** Sandbox: place fighters at any time. The player picks a side colour (up to four), and any type can join any side. This differs from Battle Draw, where each type is its own side; here a healer needs allies of other types. Fights start at once.
- **[Call]** Team battle: two halves, place both teams, press Start.

### Maps
- **[Call]** A few preset maps with buildings, plus a blank one. The player can place and erase ready-made buildings. No full map editor in version 1.

### Tools
- **[Call]** Place by dragging on the map. Erase, clear, pause, mute.
- **[Call]** Paint walls and water.
- **[Call]** A live count per type, and a generation counter per type that rises as its brain trains.

### Look and sound
- 2D pixel-art fighters in a lit, low-poly 3D world.
- 3D buildings and visual effects. Buildings crumble into small cubes.
- Visual assets are made in Blender. Sound effects are made with the local sfx-api tool.
- **[Call]** Camera: a tilted three-quarter view with pan and zoom, so the player can both paint on the map and read the pixel fighters.

### Buildings
- Fighters enter, climb, and break holes through them. A hole can be used as cover or as a passage.
- **[Call]** Buildings are made of small blocks, so a hole appears where the damage lands.
- **[Call]** Walls and roofs near hidden fighters fade so the player can see inside.
- **[Call]** Bombs destroy many blocks, cavalry charges and musket shots few, arrows none.
- **[Call]** Simulation space. The owner said characters and movement are 2D, so fighters move on a 2D ground plane plus discrete floor levels (ground, upper floors, roof), connected by stairs and ladders. No free 3D movement. Structural collapse is limited to unsupported blocks falling.

## 5. Learning

### Decided
- Classic RL: PPO with a league of frozen past versions.
- Live learning with a small head start.
- Sliders for simple tuning and an advanced panel for the real settings.

### How it works
- Opponents come mostly from the latest brains, sometimes from older ones, favouring old ones that still win (prioritized fictitious self-play).
- A fixed scripted opponent measures skill. If skill drops, the brain rolls back to its best snapshot.
- Players can reset to defaults and save or restore brain snapshots.
- **[Call]** One brain per fighter type, shared by every fighter of that type, whatever its side.
- **[Call]** Practice fights use mixed teams, so brains learn to work with other types.
- **[Call]** Besides the visible fight, headless practice fights run on spare CPU cores. A player setting limits how much CPU they use. Visible frame rate has priority.
- **[Call]** The head start is built into the new brain: its starting weights favour approaching and attacking. This replaces an earlier plan to ship a brain pretrained offline. New custom characters start the same way.
- **[Call]** Sliders change reward weights and learning speed, for example aggressive against cautious and loner against team player. The advanced panel exposes PPO settings and individual rewards.

### What a brain sees and does
Custom characters mean a brain cannot be hard-coded to a particular fighter.
- Every fighter, built-in ones included, is described by data: stats and a list of moves.
- **[Call]** Each fighter has a fixed number of move slots. The brain chooses movement, a move slot or none, and a target.
- **[Call]** The brain observes its own stats, a numeric description of each of its moves, nearby fighters, and a local grid of terrain and blocks.
- **[Call]** Luau never drives the brain. A script only carries out what a move does, through a limited engine API. The brain learns when to use it.
- The moves' numeric description must therefore be declared by the author (range, cooldown, effect kind, strength), and the engine must enforce those declared limits on the script.

This interface must exist from stage 2. Changing it later discards every trained brain.

## 6. Player creations
- Movesets are written in Luau.
- Looks are PNG sprite sheets that follow a template we provide.
- **[Call]** A character is one folder: `character.json` (stats, moves), `sprite.png`, Luau scripts, and optionally `brain.brain`. Players share it by zipping it themselves. This replaces an earlier plan for a single package file, and removes the archive-handling risk.

Packages from other people are untrusted:
- Scripts run sandboxed with time and memory limits, and no file, network, or process access.
- Import validates sizes, image dimensions, and script file names, and refuses links, so a folder cannot reach outside itself.
- **[Call]** A failing or over-budget script disables that move and tells the player. It never stops the game.
- **[Call]** Brain files are plain numeric data, never a format that can execute code.

Scripts run inside training fights, so their cost multiplies. The builder must measure Luau overhead early.

## 7. Architecture

- **Rust engine:** simulation, pathfinding, destruction, RL training and inference, 3D rendering with `wgpu`, Luau hosting through `mlua`.
- **C# Avalonia app:** windows, controls, tuning panels, character import, and showing the rendered frame.
- **Frames:** Rust renders into a GPU texture shared with Avalonia. macOS uses IOSurface with Metal. Windows uses a shared D3D texture handle.
- **[Call]** Link: a C ABI inside one process, with generated bindings. Input and settings go to Rust; counts and events come back. A Rust panic must never cross the boundary.
- **[Call]** The simulation runs headless without the renderer, so training and tests need no window.

### Browser play
- Optional localhost port.
- **[Call]** Off by default. Binds to 127.0.0.1 only, requires a random token, and checks the Origin header, so other web pages cannot reach it.
- **[Call]** It shows a stream of the desktop game and sends input back. This needs a GPU-to-CPU frame readback and encoding, in addition to the shared texture.

### Network
**[Call]** The app makes no outbound network calls of its own. Updating means running the installer again.

## 8. Installation and release
- macOS: a `curl` script. Windows: an `irm | iex` script.
- The script fetches the latest release and anything needed, puts the app in the applications location, sets it up, and code-signs it on the user's machine. The only supported systems are macOS and Windows.
- **[Call]** Ship a self-contained .NET build, so nothing else needs installing.
- **[Call]** Verify a checksum for every download.
- **[Call]** Install per user without administrator rights where the system allows it.
- **[Call]** macOS: ad hoc signature with `codesign -s -`.
- **[Call]** Windows signing: not done, although the owner asked for signing on the user's machine, because trusting a self-made certificate adds to the user's trust store and weakens that computer.
- **[Open]** Where releases are hosted.

### Anonymity before the first commit or release
- Repo-local git identity "Anonymous" with a no-reply address.
- Remove local paths from binaries (Rust `--remap-path-prefix`, .NET `PathMap`).
- Keep names, emails, and home-folder paths out of files and asset metadata.
- Ignore `.mcp.json`, `Vault/`, `Reference/`, and `.superpowers/` in git.
- Opt out of .NET CLI telemetry and check what Avalonia build tooling sends.

### Licence files
Apache 2.0 for code; a separate notice reserving rights to project assets; a statement that players own their creations and must hold rights to what they import; third-party notices for dependencies.

Never copy sfx-api or its GPL dependency (pedalboard) into the repository. Only rendered audio is used.

## 9. Approaches

### Showing the 3D world
- Copy each frame to Avalonia: one code path, simpler, extra work per frame. The author recommended this.
- **Shared GPU texture: chosen by the owner** for speed. Separate code per system, higher risk.
- C# draws, Rust only simulates: easy link, weaker 3D tooling, less in Rust.
- A native child window was dropped because Avalonia controls cannot be drawn over it.

If the shared texture cannot be made to work on a system, the fallback is copied frames **[Call]**, which browser play needs anyway.

### Learning method
- **PPO with a league: chosen.** The owner wanted classic RL that forgets less than plain PPO.
- Neuroevolution: simpler and sturdier, not classic RL.
- Hybrid: most to build.

### Player movesets
- Building blocks only: safest and easiest for brains. The author recommended this.
- **Scripting: chosen by the owner**, in Luau. Rhai and WebAssembly mods were the other options.

## 10. Stages

One design, built in order. Each stage ends with something that runs. Each gets its own plan.

1. **Foundation.** Rust renders; Avalonia shows it through the shared texture. Done when it runs on macOS and Windows, with frame time measured, and input reaches Rust.
2. **Fights.** Eight data-described fighters on an open field with a scripted brain, pixel sprites in 3D, sound, sandbox and team modes. The observation and action interface is fixed here.
3. **Learning.** PPO, league, benchmark and rollback, saving, head-start brain, sliders and advanced panel. Done when a trained brain reliably beats the scripted opponent.
4. **Buildings.** Blocks, entering, climbing, holes, fading, and brains that use them.
5. **Creation.** Luau moves, package import, sprite sheets.
6. **Release.** Installer, browser play, licences, anonymity checks.

**[Call]** Performance target to design against: 200 fighters at 60 frames per second on the development machine, with training running in the background. This is a target, not a measured fact.

## 11. Risks
- The shared texture is unproven on both systems, and Windows cannot be tested on the development machine.
- Live learning on one laptop may be too slow to be noticeable, especially with buildings.
- Buildings and custom moves both make learning much harder.
- Version 1 is large.
- The name EpochBrawl has not been checked for clashes.

## 12. Left to the builder
- Crate choices, including the RL or tensor library. It must be free, work on the CPU, and run on the development machine.
- Network size, observation details, reward formulas, snapshot counts.
- Binding generator.
- File layout, package format details, testing approach.
- Stat and balance numbers for the fighters.

## 13. Open for the owner
1. Is there a Windows machine to test on?
2. Where will releases be hosted, with an account that keeps the owner anonymous?
3. May the name "EpochBrawl" be searched on the web for clashes?

## Learning as built

- [Call] The fight on screen does not add experience. Practice fights in the background do the learning, and they favour the player's map and fighter types.
- [Call] Choices on screen are sharpened (less random than during practice).
- [Open] In a 4 minute run, ranged fighters beat the scripted opponent; swordsman, cavalry and healer did not yet.

## Scripting as built

- [Call] A script returns a function and asks for effects: hit, shoot, explode, knock, dash, heal. The engine applies them within the move's declared power, range, radius and block damage.
- [Call] `pcall`, `require`, `loadstring`, `print` and random numbers are removed. Limits: 4000 interrupt checks and 4 MB per script.
- Measured cost on the development machine: about 2.7 microseconds per use of the example move.

## Release as built

- [Call] Releases are GitHub releases, built by `.github/workflows/release.yml` from a `v*` tag on free standard runners (public repository). The workflow writes the repository name into the installers.
- [Call] macOS installs to `~/Applications`, Windows to `%LOCALAPPDATA%\Programs\EpochBrawl`. Both check SHA-256 and keep the old copy until the new one is ready.
- [Call] The Windows engine links the C runtime statically, so no redistributable is needed.
- [Call] Browser play checks the Host header and token on every request, and Origin on commands.
- [Call] WAV is decoded with `hound`, which keeps MPL-licensed code out of the build.
- [Open] Windows has not been run by a person.
