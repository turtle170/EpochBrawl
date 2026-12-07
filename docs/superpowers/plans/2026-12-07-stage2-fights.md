# Stage 2 Fights Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Eight data-described fighters fight on a map the player edits, with pixel sprites, effects and sound, driven by a scripted brain.

**Architecture:** A headless simulation (`world`, `fighter`, `sim`, `brain`) with no GPU or audio dependency, and a `game` layer that turns it into a `Scene`, sounds, and JSON state. The C# app sends JSON commands and polls JSON state.

**Tech Stack:** Rust (wgpu, serde, serde_json, png, rodio), C# Avalonia, Blender (art), sfx-api (sound).

**Spec:** `docs/superpowers/specs/2026-12-07-epochbrawl-design.md`

## Global Constraints
- Free dependencies only, with licences compatible with Apache 2.0.
- No outbound network calls, no telemetry.
- A Rust panic never crosses the C ABI.
- The simulation runs headless.
- Art and sound are original (Blender, sfx-api).

## Fixed brain interface (changing it discards every trained brain)

World: 48 x 32 tiles, 4 levels. Tick 1/30 s. A fighter decides every 6 ticks.

Observation, `OBS = 96` floats, in this order:

| Part | Count | Values |
|---|---|---|
| self | 9 | hp fraction, max hp/200, speed/6, radius, level/3, on ladder, under cover, allies alive/20, enemies alive/20 |
| move slots | 4 x 10 | exists, usable now, cooldown left, range/12, cooldown/6, power/60, radius/4, harms, heals, moves self |
| nearest enemies | 3 x 7 | present, dx/16, dy/16, distance/16, hp fraction, line of sight, longest range/12 |
| nearest allies | 2 x 5 | present, dx/16, dy/16, distance/16, hp fraction |
| terrain | 8 x 2 | blocked 1 tile away, blocked 3 tiles away, per compass direction |

Action: `Action { movement: u8, slot: u8, target: u8 }`
- movement (8): stay, approach, retreat, strafe left, strafe right, go to ally, take cover, go high
- slot (5): none, move 1 to 4
- target (3): nearest enemy, weakest enemy in reach, most hurt ally

Mask (`u8` bit set, bit 0 always on): slot usable when the move is off cooldown and a valid target is in range (line of sight required unless the move damages blocks). Moves that harm ignore the ally target; heals ignore the enemy targets.

## Review Focus
- A command with unknown name, missing field, NaN or huge number: error string, no panic.
- Placing on a wall, water, or outside the map: ignored.
- Hundreds of fighters placed by dragging: capped at 400.
- Window resized to 1 x 1 or minimised: still renders.
- No audio device: game runs silent.

## Tasks

### Task 1: Art and sound assets
**Files:** `assets/3d/fighters.py`, `assets/graphics/atlas.png`, `assets/sfx/<name>.wav`
- [ ] Voxel fighters rendered by Blender in a new scene, 32 x 32 cells, 8 columns x 10 rows. Rows 0 to 7: one fighter each, columns 0 to 3 = idle, walk A, walk B, attack. Row 8: slash x3, muzzle x2, arrow, shuriken, bomb. Row 9: explosion x5, heal x3. Team colour parts are magenta.
- [ ] Look at the atlas image. Sounds renamed to `swing, hit, bow, musket, heal, explosion, crumble, hurt, dash, click`.

### Task 2: World
**Files:** `engine/src/world.rs`
**Produces:** `World::new()`, `walkable(p: Cell) -> bool`, `set_wall/set_floor/set_ladder/set_water`, `damage(x,y,z,amount) -> Vec<Cell>` (destroyed and fallen), `line_of_sight(a, b, z) -> bool`, `flow_field(goals: &[Cell]) -> Vec<u16>`, `next_step(field, from) -> Option<Cell>`.
- [ ] Tests: wall blocks sight and walking; path goes around a wall and up a ladder; destroying a support drops the unsupported blocks; out-of-range coordinates are not walkable and do not panic.

### Task 3: Fighters, simulation, scripted brain
**Files:** `engine/src/fighter.rs`, `engine/src/sim.rs`, `engine/src/brain.rs`
**Produces:** `fighter::roster() -> Vec<FighterDef>`; `Sim::new(defs, seed)`, `Sim::spawn(kind, side, x, y) -> Option<u32>`, `Sim::observe(i, &mut [f32; OBS]) -> u8`, `Sim::act(i, Action)`, `Sim::step()`, `Sim::events`; `brain::scripted(&Sim, i) -> Action`.
- [ ] Tests: eight fighters each with 1 to 4 moves; two swordsmen under the scripted brain end with one side dead; a healer raises an ally's hp; a wall stops an arrow; a bomb breaks a wall; observation is finite and 96 long; same seed gives the same result.
- [ ] Benchmark test (ignored by default) printing sim ticks per second for 8 v 8.

### Task 4: Game layer, commands, rendering, sound
**Files:** `engine/src/game.rs`, `engine/src/view.rs`, `engine/src/audio.rs`, modify `engine/src/lib.rs`
**Produces:** `Game::command(json) -> Result<(), String>`, `Game::update(dt)`, `Game::scene(w, h) -> (Camera, Scene)`, `Game::state() -> String`.
- [ ] Tests: a pointer down in the middle of the view places a fighter (input reaches Rust through `eb_command`); malformed commands return errors; team mode does not fight until `start`; erase and clear remove; the fighter cap holds.

### Task 5: App controls
**Files:** `app/Toolbar.cs`, modify `app/MainWindow.cs`, `app/GameView.cs`
- [ ] Fighter, side, tool, map and mode buttons; pause, clear, mute, speed; live count per type. Keyboard: space pauses, 1 to 8 pick a fighter.
- [ ] Selftest still passes; screenshot of the packaged app shows a fight.

## Licences
Add `THIRD-PARTY.md` entries as dependencies arrive; generated in stage 6.
