# EpochBrawl v2: Unleashed and Building Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Spear & Shield raise walls, Musketeers dig trenches, and an Unleashed switch trains on all cores at raised priority.

**Architecture:** Building is two new move kinds that go through the existing skill slots, so the network keeps its shape. Terrain ownership (what fighters built) lives in `World`. Unleashed is a flag on the training `Hub` that overrides the pace and that each practice thread applies to itself.

**Tech Stack:** Rust engine (`engine/`), C# Avalonia 12 app (`app/`).

**Spec:** `docs/superpowers/specs/2026-12-08-v2-design.md`

## Global Constraints

- Free to build and publish; no new dependencies. No online play, accounts or data collection.
- Network inputs and outputs keep their shape; brain files keep their format.
- Walls 6 HP, 40 built tiles at most, 2 uses per fighter life, cooldown 8 s, range 6 for Barricade and 10 for Dig in.
- Trench: projectile damage x0.4, walking speed x0.6; explosions and melee at full.
- Unleashed: off at every launch, never saved; the `pace` file is not touched.
- Never write to `~/Library/Application Support/EpochBrawl`. Test with `EPOCHBRAWL_DATA` or a copy.
- Experiments and counters go in a scratch copy of `engine/`, never in the repository.
- Commits: author Anonymous, `TZ=UTC git commit`, end with `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`. No push, tag or release without the owner's request.
- Version becomes 2.0.0.

## Review Focus

1. Walls cut the two sides off: fighters still reach each other or the fight still ends (Task 2).
2. Player paints, erases or clears over built tiles: player tiles survive Clear, erased tiles leave the built list (Task 1).
3. Player character with `wall` as basic attack, or with a script on a build move: refused, script dropped (Task 2).
4. Builder at the map edge or beside water with no free tile: move not offered, no cooldown or use spent (Task 2).
5. Unleashed switched on with the slider at off, then off again: learns while on, stops after, slider unchanged (Task 4).

---

### Task 1: Trenches and built tiles in the world

**Files:** Modify and test `engine/src/world.rs`

**Interfaces (produces):**
- `pub const BUILT_WALL_HP: u8 = 6; pub const MAX_BUILT: usize = 40;`
- `World::trench(&self, x: i32, y: i32) -> bool`
- `World::build_wall(&mut self, c: Cell)`, `World::dig(&mut self, c: Cell)` (ground cells only; recorded as built, oldest removed past `MAX_BUILT`)
- `World::remove_built(&mut self)`, `World::built(&self) -> usize`

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn built_tiles_are_capped_and_removable_and_player_tiles_stay() {
    let mut w = World::new();
    w.set_wall(Cell::new(1, 1, 0), WALL_HP);
    for x in 0..MAX_BUILT as i32 + 1 {
        w.build_wall(Cell::new(x, 5, 0));
    }
    assert_eq!(w.built(), MAX_BUILT);
    assert_eq!(w.wall(Cell::new(0, 5, 0)), 0, "the oldest went first");
    assert_eq!(w.wall(Cell::new(1, 5, 0)), BUILT_WALL_HP);
    w.dig(Cell::new(3, 9, 0));
    assert!(w.trench(3, 9) && w.walkable(Cell::new(3, 9, 0)));
    w.remove_built();
    assert_eq!((w.built(), w.trench(3, 9), w.wall(Cell::new(5, 5, 0))), (0, false, 0));
    assert_eq!(w.wall(Cell::new(1, 1, 0)), WALL_HP);
}

#[test]
fn editing_or_breaking_a_built_tile_forgets_it() {
    let mut w = World::new();
    let c = Cell::new(4, 4, 0);
    w.build_wall(c);
    w.damage(c, BUILT_WALL_HP);
    assert_eq!(w.built(), 0);
    w.build_wall(c);
    w.set_wall(c, WALL_HP); // the player painted over it
    w.remove_built();
    assert_eq!(w.wall(c), WALL_HP);
    w.clear_tile(4, 4);
    w.dig(c);
    w.set_water(4, 4, true);
    assert_eq!((w.built(), w.trench(4, 4)), (0, false));
}
```

- [ ] **Step 2:** Run `cargo test -p epoch-engine world::` — expected: compile errors naming `build_wall`.
- [ ] **Step 3:** Add `trenches: Vec<bool>` (ground, like `water`) and `built: VecDeque<Cell>`. `set_wall`, `set_water` and `clear_tile` drop the tile from both; `damage` drops a destroyed built wall. Every change bumps `version` only where walkability changes (walls), not for trenches.
- [ ] **Step 4:** Run `cargo test -p epoch-engine world::` — expected: all pass.
- [ ] **Step 5:** Commit `World: trenches and tiles built by fighters`.

### Task 2: Build skills

**Files:** Modify `engine/src/fighter.rs`, `engine/src/sim.rs`, `engine/src/brain.rs`, `engine/src/package.rs` (README text), `app/Controls.cs` (move card, around line 248)

**Interfaces:**
- Consumes Task 1.
- Produces `MoveKind::Wall`, `MoveKind::Trench` (`"wall"`, `"trench"` in JSON), `Move::builds(&self) -> bool`, `pub const BUILD_USES: u8 = 2`, `Fighter::builds_left: u8`, and private `Sim::build_cells(&self, i: usize, t: usize, m: &Move) -> Vec<Cell>`.

Skills: Spear & Shield `mv("Barricade", Wall, 10.0, 8.0, 0.0, 0)`, Musketeer `mv("Dig in", Trench, 10.0, 8.0, 0.0, 0)`, both with stun 0, as the third skill.

- [ ] **Step 1: Write the failing tests** (in `sim.rs`)

```rust
fn builder(kind: usize, enemy_x: f32) -> Sim {
    let mut sim = Sim::new(roster(), 1);
    sim.spawn(kind, 0, 10.5, 10.5).unwrap();
    sim.spawn(0, 1, enemy_x, 10.5).unwrap();
    sim
}

#[test]
fn a_barricade_goes_up_between_builder_and_enemy() {
    let mut sim = builder(1, 17.5);
    use_slot(&mut sim, 0, 2);
    assert_eq!(sim.world.built(), 2);
    assert!(!sim.world.line_of_sight(sim.fighters[0].pos(), sim.fighters[1].pos()));
    assert_eq!(sim.fighters[0].builds_left, BUILD_USES - 1);
    sim.clear();
    assert_eq!(sim.world.built(), 0);
}

#[test]
fn building_stops_after_its_uses() {
    let mut sim = builder(3, 17.5);
    sim.fighters[0].builds_left = 0;
    assert_eq!(sim.usable(0) >> 3 & 1, 0);
}

#[test]
fn a_build_with_nowhere_to_go_is_not_offered_and_costs_nothing() {
    let mut sim = builder(1, 17.5);
    for y in 8..=12 {
        for x in 11..=12 {
            sim.world.set_water(x, y, true);
        }
    }
    assert_eq!(sim.usable(0) >> 3 & 1, 0);
    use_slot(&mut sim, 0, 2);
    assert_eq!((sim.fighters[0].cooldowns[2], sim.fighters[0].builds_left), (0.0, BUILD_USES));
}

#[test]
fn a_trench_softens_shots_but_not_explosions() {
    let lost = |trench: bool, slot_kind: usize, slot: usize| {
        let mut sim = Sim::new(roster(), 1);
        sim.spawn(slot_kind, 0, 10.5, 10.5).unwrap();
        sim.spawn(0, 1, 14.5, 10.5).unwrap();
        if trench {
            sim.world.dig(Cell::new(14, 10, 0));
        }
        let before = sim.fighters[1].hp;
        use_slot(&mut sim, 0, slot);
        for _ in 0..30 {
            sim.step();
        }
        before - sim.fighters[1].hp
    };
    assert!((lost(true, 2, BASIC) - lost(false, 2, BASIC) * 0.4).abs() < 0.01, "arrow");
    assert_eq!(lost(true, 7, 0), lost(false, 7, 0), "bomb");
}

#[test]
fn walls_between_the_sides_do_not_stall_a_fight() {
    let mut sim = builder(0, 17.5);
    for y in 0..H {
        sim.world.build_wall(Cell::new(14, y, 0));
    }
    run(&mut sim, 40.0);
    assert!(sim.fighters.iter().any(|f| f.hp < sim.defs[f.kind].hp), "they got through");
}
```

In `brain.rs`:

```rust
#[test]
fn the_scripted_opponent_never_builds() {
    let mut sim = Sim::new(roster(), 1);
    sim.spawn(1, 0, 10.5, 10.5).unwrap();
    sim.spawn(0, 1, 17.5, 10.5).unwrap();
    assert_eq!(sim.usable(0) >> 3 & 1, 1);
    assert_ne!(scripted(&sim, 0).slot, 3);
}
```

In `fighter.rs`:

```rust
#[test]
fn build_moves_take_no_script_and_cannot_be_the_basic_attack() {
    let mut def = roster().remove(1);
    def.moves[2].script = Some("return 1".into());
    def.moves[2].power = 40.0;
    def.sanitize().unwrap();
    assert_eq!((def.moves[2].script.clone(), def.moves[2].power), (None, 0.0));
    def.basic = def.moves[2].clone();
    assert!(def.sanitize().is_err());
}
```

- [ ] **Step 2:** Run `cargo test -p epoch-engine` — expected: compile errors naming `MoveKind::Wall`.
- [ ] **Step 3:** Implement.
  - `sanitize`: for build moves set `script = None`, `power = 0`, `stun = 0`, `count = 1`; a building basic attack is an error. `package::load` runs `sanitize` before reading scripts, so it needs no change.
  - `build_cells` is the one source of truth, used by `usable()` and `try_move`. Empty when `builds_left == 0` or the builder is above ground. Wall: the ground tile about 1.2 tiles toward the target, plus the tile beside it across that line; each must be dry, with no wall, ladder, trench or fighter. Trench: the builder's tile plus the one beside it across the line; dry, no wall, ladder or trench.
  - `pick_target` ignores the target choice for build moves (always nearest), so `usable()` and use agree.
  - `try_move` returns before spending the cooldown when `build_cells` is empty. `perform` places the tiles, takes one use and raises `EventKind::Break` at each (existing dust and sound).
  - `Sim::clear` calls `world.remove_built()`.
  - Trench rules: speed in `step`, damage in the radius-0 hit branch of `move_projectiles`, the "covered" input in `observe`, the predicate in `find_cover`.
  - `scripted` filters out moves that build.
  - Package README: add `wall` and `trench` to the kinds, with one line on uses and limits.
  - Move card: show "builds a wall" / "digs a trench" with no damage number.
- [ ] **Step 4:** Run `cargo test -p epoch-engine` — expected: all pass, including `every_built_in_move_can_be_used` (give it a build case if it assumes damage).
- [ ] **Step 5:** Commit `Spear & Shield raise walls, Musketeers dig in`.

### Task 3: Draw trenches

**Files:** Modify `engine/src/view.rs`

**Interfaces:** Consumes `World::trench`.

- [ ] **Step 1:** In `world()`, draw a trench tile as sunken brown ground (top at -0.3, colour `[0.42, 0.3, 0.18]` with `grain`). In `scene()`, draw a ground-level fighter standing in one, and its shadow, 0.3 lower.
- [ ] **Step 2:** Run the app with `EPOCHBRAWL_DATA` in the scratchpad, start a team fight with Musketeers against Spear & Shields, and take a screenshot. Expected: walls and trenches both readable, fighters visibly sunk.
- [ ] **Step 3:** Commit `Draw trenches`.

### Task 4: Unleashed in the engine

**Files:** Modify and test `engine/src/train.rs`, `engine/src/game.rs`

**Interfaces (produces):**
- `Hub::set_unleashed(&self, on: bool)`, `Hub::unleashed(&self) -> bool`, `Hub::learned(&self) -> u64` (samples learned from since launch), private `Hub::working(&self) -> u64`
- Command `{"cmd":"unleash","on":bool}`; state `learning.unleashed`, `learning.learned`

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn unleashed_trains_with_the_slider_off_and_leaves_it_alone() {
    let hub = Hub::new(&roster(), None);
    hub.set_pace(0);
    hub.set_settings(Settings { batch: 256, ..Settings::default() });
    assert!(!hub.unleashed(), "off at launch");
    hub.set_unleashed(true);
    assert_eq!((hub.working(), hub.pace()), (max_pace(), 0));
    let mut rng = Rng::new(1);
    for _ in 0..10 {
        practice(&hub, &mut rng);
    }
    assert!(hub.learned() > 0);
    hub.set_unleashed(false);
    assert_eq!(hub.working(), 0);
}
```

Also assert in `game.rs` tests that `unleash` is accepted, and in `web.rs` that it stays out of `ALLOWED`.

- [ ] **Step 2:** Run `cargo test -p epoch-engine unleashed` — expected: compile errors.
- [ ] **Step 3:** Implement. `working()` replaces `pace()` in the worker loop, `practice` and `submit`. `lower_priority()` becomes `set_priority(raised: bool)`: macOS `0x19` (user initiated) or `0x11` (utility), Windows `0` or `-1`. Each worker remembers what it applied and re-applies when the flag differs; check between fights.
- [ ] **Step 4:** Run `cargo test -p epoch-engine` — expected: all pass.
- [ ] **Step 5:** Commit `Unleashed: all cores at raised priority`.

### Task 5: The switch

**Files:** Modify `app/Controls.cs` (`TopBar`), `app/Learning.cs` (pace label), `app/Program.cs` (self-test), `README.md`

**Interfaces:** Consumes the command and state from Task 4.

- [ ] **Step 1:** Look up Avalonia 12 `ToggleSwitch` in Context7. Add one labelled "Unleashed" beside **Learning**, with a tooltip warning of heat and battery drain, and a "steps/s" text computed from `learned` over at least one second (empty when off).
- [ ] **Step 2:** While on, the pace label reads "Unleashed: all N cores at full priority".
- [ ] **Step 3:** `--selftest --unleashed` switches it on before the frames and also prints frames per second.
- [ ] **Step 4:** README: describe the switch under Play, and the two building skills.
- [ ] **Step 5:** `cargo build --release`, `dotnet run --project app -c Release -- --selftest` and again with `--unleashed`, both with scratch data. Expected: exit 0; report `work_ms` and fps for both. Screenshot the top bar at the smallest window size: nothing clipped.
- [ ] **Step 6:** Commit `Unleashed switch`.

### Task 6: Measure, then version

**Files:** Modify `engine/Cargo.toml`, `Cargo.lock`, the spec (results), `Vault/DarwinBox/Home.md`

All measurements use a scratch copy of `engine/` and a copy of the owner's data folder.

- [ ] **Step 1: Old brains with the new skill.** With 1.5.1 brains and no practice, run `benchmark(def, net, 200)` for Spear & Shield and Musketeer, with the skill and with it removed from `def`. Expected: with is not lower by more than 0.05. If it is, zero the third-slot input weights of those two brains once, recorded by a `brains2/.v2` marker file, with a test.
- [ ] **Step 2: Do they build and still fight?** After 300 s of practice: built tiles per practice fight above 0 on average; builders' benchmark not below the no-skill figure; timeouts at about 10 per 400 fights or fewer.
- [ ] **Step 3: Cost.** Steps per second with and without the build skills, three runs each. A loss above 15% means reworking path recalculation before going on.
- [ ] **Step 4: Unleashed for real.** In the running app, switch on, then off, and read `top -pid` each time. Expected: about 6.5 busy cores to about 9 and back. Report steps/s shown.
- [ ] **Step 5:** Set version 2.0.0, record the figures in the spec and the vault, run `cargo test`, commit `v2.0.0`.
- [ ] **Step 6:** Report to the owner. Releasing waits for their word; after a release, install it.
