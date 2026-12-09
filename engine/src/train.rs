//! Live learning: practice battles on background threads, a league of past brains, a scripted
//! benchmark with rollback, tuning, and brains saved on this machine.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::brain::{self, OBS};
use crate::fighter::{FighterDef, SPECIAL};
use crate::maps;
use crate::ppo::{Hyper, Learner, Net, Sample};
use crate::sim::{Action, Rng, Sim};
use crate::world::{World, H, W};

/// Everything a player can tune. The three sliders scale the detailed values below them.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// 0 careful, 1 reckless.
    pub aggression: f32,
    /// 0 every fighter for itself, 1 the side comes first.
    pub teamwork: f32,
    /// 0 slow and steady, 1 fast and jumpy.
    pub speed: f32,

    pub learning_rate: f32,
    pub discount: f32,
    pub smoothing: f32,
    pub clip: f32,
    pub exploration: f32,
    pub epochs: u32,
    pub batch: u32,
    pub reward_damage: f32,
    pub reward_hurt: f32,
    pub reward_kill: f32,
    pub reward_death: f32,
    pub reward_heal: f32,
    pub reward_win: f32,
    pub reward_closing: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            aggression: 0.5,
            teamwork: 0.4,
            speed: 0.5,
            learning_rate: 7e-4,
            discount: 0.99,
            smoothing: 0.95,
            clip: 0.2,
            exploration: 0.01,
            epochs: 3,
            batch: 2048,
            reward_damage: 1.0,
            reward_hurt: 0.5,
            reward_kill: 0.5,
            reward_death: 0.3,
            reward_heal: 0.8,
            reward_win: 1.0,
            reward_closing: 0.03,
        }
    }
}

impl Settings {
    pub fn sanitize(&mut self) {
        let fix = |v: &mut f32, low: f32, high: f32, fallback: f32| {
            *v = if v.is_finite() { v.clamp(low, high) } else { fallback };
        };
        let d = Settings::default();
        fix(&mut self.aggression, 0.0, 1.0, d.aggression);
        fix(&mut self.teamwork, 0.0, 1.0, d.teamwork);
        fix(&mut self.speed, 0.0, 1.0, d.speed);
        fix(&mut self.learning_rate, 1e-5, 1e-2, d.learning_rate);
        fix(&mut self.discount, 0.5, 0.999, d.discount);
        fix(&mut self.smoothing, 0.5, 1.0, d.smoothing);
        fix(&mut self.clip, 0.05, 0.5, d.clip);
        fix(&mut self.exploration, 0.0, 0.1, d.exploration);
        self.epochs = self.epochs.clamp(1, 10);
        self.batch = self.batch.clamp(256, 16384);
        for (v, fallback) in [
            (&mut self.reward_damage, d.reward_damage),
            (&mut self.reward_hurt, d.reward_hurt),
            (&mut self.reward_kill, d.reward_kill),
            (&mut self.reward_death, d.reward_death),
            (&mut self.reward_heal, d.reward_heal),
            (&mut self.reward_win, d.reward_win),
        ] {
            fix(v, 0.0, 5.0, fallback);
        }
        fix(&mut self.reward_closing, 0.0, 0.1, d.reward_closing);
    }

    /// How much the temper slider weighs what a fighter does to others, and what happens to it.
    fn temper(&self) -> (f32, f32) {
        // The careful half moves half as far. Taken to its full extent, being hurt outweighed
        // hurting, and brains learned to stand about until the time ran out.
        let bold = if self.aggression < 0.5 { 0.25 + self.aggression * 0.5 } else { self.aggression };
        (0.5 + bold, 1.5 - bold)
    }

    fn hyper(&self) -> Hyper {
        Hyper {
            // The speed slider spans a tenth to ten times the base rate, roughly.
            learning_rate: self.learning_rate * 10f32.powf((self.speed - 0.5) * 1.6),
            clip: self.clip,
            entropy: self.exploration,
            epochs: self.epochs as usize,
        }
    }
}

const MAX_LEAGUE: usize = 10;
const LEAGUE_EVERY: u32 = 15;
const BENCHMARK_EVERY: u32 = 20;
/// A benchmark this far below the best brings the best brain back.
const ROLLBACK: f32 = 0.3;
const SAVE_EVERY: u32 = 5;
const SEGMENT: usize = 64;
/// Charged for each decision in which a fighter neither hurt nor healed anyone. Without it waiting
/// is free, and brains learn to stall until the time runs out.
const IDLE_COST: f32 = 0.025;

struct Past {
    net: Arc<Net>,
    /// Share of recent games the newest brain won against this one.
    beaten: f32,
}

struct Study {
    learner: Learner,
    rng: Rng,
    best: Option<(f32, Net)>,
    league: Vec<Past>,
}

/// Everything about one fighter type.
pub struct Kind {
    pub def: FighterDef,
    current: RwLock<Arc<Net>>,
    study: Mutex<Study>,
    inbox: Mutex<Vec<Sample>>,
    pub generation: AtomicU64,
    /// Latest benchmark against the scripted brain, -1 to 1; NaN before the first.
    score: AtomicU64,
}

impl Kind {
    fn new(def: FighterDef, net: Net, generation: u64) -> Self {
        let seed = generation ^ def.name.bytes().fold(7u64, |h, b| h.wrapping_mul(131) + b as u64);
        Self {
            current: RwLock::new(Arc::new(net.clone())),
            study: Mutex::new(Study { learner: Learner::new(net), rng: Rng::new(seed), best: None, league: Vec::new() }),
            inbox: Mutex::new(Vec::new()),
            generation: AtomicU64::new(generation),
            score: AtomicU64::new(f32::NAN.to_bits() as u64),
            def,
        }
    }

    pub fn net(&self) -> Arc<Net> {
        read(&self.current).clone()
    }

    pub fn score(&self) -> Option<f32> {
        let s = f32::from_bits(self.score.load(Ordering::Relaxed) as u32);
        s.is_finite().then_some(s)
    }

    /// Replace the brain, forgetting optimiser state and any experience gathered with the old one.
    fn replace(&self, net: Net, generation: u64) {
        let mut study = lock(&self.study);
        study.learner = Learner::new(net.clone());
        study.best = None;
        study.league.clear();
        lock(&self.inbox).clear();
        *write(&self.current) = Arc::new(net);
        self.generation.store(generation, Ordering::Relaxed);
        self.score.store(f32::NAN.to_bits() as u64, Ordering::Relaxed);
    }
}

// A panicked training thread must not take the game down with it, so poisoned locks are reused.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
fn read<T>(l: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(|e| e.into_inner())
}
fn write<T>(l: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(|e| e.into_inner())
}

/// Where brains and settings live on this machine.
pub fn data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("EPOCHBRAWL_DATA") {
        return Some(dir.into());
    }
    let from = |var: &str, rest: &str| std::env::var_os(var).map(|v| PathBuf::from(v).join(rest));
    if cfg!(target_os = "macos") {
        from("HOME", "Library/Application Support/EpochBrawl")
    } else if cfg!(windows) {
        from("APPDATA", "EpochBrawl")
    } else {
        from("HOME", ".local/share/EpochBrawl")
    }
}

/// A file name for a fighter type that cannot escape the folder it is put in.
pub fn slug(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x1_0000_01b3));
    format!("{}-{:08x}", s.trim_matches('-'), hash as u32)
}

const MAGIC: &[u8; 8] = b"EBBRAIN2";
/// Brains saved by v0.1.0, which are converted on reading and left where they are.
const MAGIC_V1: &[u8; 8] = b"EBBRAIN1";
/// Folders under the data folder. v0.1.0's "brains" and "snapshots" are only ever read.
const BRAINS: &str = "brains2";
const SNAPSHOTS: &str = "snapshots2";

/// A brain file is nothing but numbers.
pub fn encode_brain(net: &Net, generation: u64) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend(generation.to_le_bytes());
    out.extend(net.params().flat_map(f32::to_le_bytes));
    out
}

/// `v1_slots` says where a v0.1.0 brain's moves sit now; see `fighter::v1_slots`.
pub fn decode_brain(bytes: &[u8], v1_slots: &[usize]) -> Result<(Net, u64), String> {
    let wrong = || "not a brain file for this version of the game".to_string();
    let count = match bytes.get(..8) {
        Some(magic) if magic == MAGIC => Net::param_count(),
        Some(magic) if magic == MAGIC_V1 => Net::v1_param_count(),
        _ => return Err(wrong()),
    };
    if bytes.len() != 16 + count * 4 {
        return Err(wrong());
    }
    let generation = u64::from_le_bytes(bytes[8..16].try_into().expect("8 bytes"));
    let params: Vec<f32> = bytes[16..].chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let net = if &bytes[..8] == MAGIC { Net::from_params(&params)? } else { Net::from_v1(&params, v1_slots)? };
    Ok((net, generation))
}

pub struct Hub {
    kinds: RwLock<Vec<Arc<Kind>>>,
    settings: RwLock<Settings>,
    /// The map the player is on, so practice fights prepare for it.
    arena: RwLock<World>,
    /// Types the player has on the field; practice favours them.
    focus: RwLock<Vec<usize>>,
    /// Practice threads at work; zero means nobody learns at all.
    pace: AtomicU64,
    /// Every core at full priority, whatever the pace says. Never saved.
    unleashed: AtomicBool,
    /// Experience learned from since launch.
    learned: AtomicU64,
    stop: AtomicBool,
    pub battles: AtomicU64,
    dir: Option<PathBuf>,
    workers: Mutex<Vec<JoinHandle<()>>>,
}

/// The fastest pace: one practice thread on every core. Their lower priority keeps the game smooth,
/// until the player unleashes them.
pub fn max_pace() -> u64 {
    // Asked on every check by every thread, and the answer is a system call.
    static CORES: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *CORES.get_or_init(|| std::thread::available_parallelism().map_or(2, |n| n.get() as u64))
}

impl Hub {
    /// Load what was learned before, or start fresh. With no folder nothing is written.
    pub fn new(defs: &[FighterDef], dir: Option<PathBuf>) -> Arc<Self> {
        let mut settings: Settings = dir
            .as_ref()
            .and_then(|d| std::fs::read(d.join("settings.json")).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        settings.sanitize();
        // Kept apart from the tuning, so "default settings" leaves the pace alone.
        let pace = dir
            .as_ref()
            .and_then(|d| std::fs::read_to_string(d.join("pace")).ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(max_pace() / 3)
            .min(max_pace());
        let hub = Arc::new(Self {
            kinds: RwLock::new(Vec::new()),
            settings: RwLock::new(settings),
            arena: RwLock::new(World::new()),
            focus: RwLock::new(Vec::new()),
            pace: AtomicU64::new(pace),
            unleashed: AtomicBool::new(false),
            learned: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            battles: AtomicU64::new(0),
            dir,
            workers: Mutex::new(Vec::new()),
        });
        for def in defs {
            hub.add_kind(def.clone(), None);
        }
        hub
    }

    /// Add a fighter type. A saved brain for its name wins over `starting`.
    pub fn add_kind(&self, def: FighterDef, starting: Option<(Net, u64)>) {
        let saved = self.stored(BRAINS, "brains", &def.name).and_then(Result::ok);
        let (net, generation) = saved.or(starting).unwrap_or_else(|| (Net::new(seed_of(&def.name)), 0));
        let kind = Arc::new(Kind::new(def, net, generation));
        let mut kinds = write(&self.kinds);
        match kinds.iter().position(|k| k.def.name == kind.def.name) {
            Some(i) => kinds[i] = kind,
            None => kinds.push(kind),
        }
    }

    pub fn remove_kind(&self, name: &str) {
        write(&self.kinds).retain(|k| k.def.name != name);
        write(&self.focus).clear();
    }

    pub fn kinds(&self) -> Vec<Arc<Kind>> {
        read(&self.kinds).clone()
    }

    pub fn settings(&self) -> Settings {
        *read(&self.settings)
    }

    pub fn set_settings(&self, mut s: Settings) {
        s.sanitize();
        *write(&self.settings) = s;
        if let Some(dir) = &self.dir {
            let _ = std::fs::create_dir_all(dir);
            if let Ok(json) = serde_json::to_vec_pretty(&s) {
                let _ = std::fs::write(dir.join("settings.json"), json);
            }
        }
    }

    pub fn set_arena(&self, world: &World, present: Vec<usize>) {
        *write(&self.arena) = world.clone();
        *write(&self.focus) = present;
    }

    pub fn pace(&self) -> u64 {
        self.pace.load(Ordering::Relaxed)
    }

    pub fn set_pace(&self, cores: u64) {
        let cores = cores.min(max_pace());
        self.pace.store(cores, Ordering::Relaxed);
        if let Some(dir) = &self.dir {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(dir.join("pace"), cores.to_string());
        }
    }

    pub fn unleashed(&self) -> bool {
        self.unleashed.load(Ordering::Relaxed)
    }

    pub fn set_unleashed(&self, on: bool) {
        self.unleashed.store(on, Ordering::Relaxed);
    }

    pub fn learned(&self) -> u64 {
        self.learned.load(Ordering::Relaxed)
    }

    /// Practice threads that should be at work right now.
    fn working(&self) -> u64 {
        if self.unleashed() { max_pace() } else { self.pace() }
    }

    fn brain_path(&self, folder: &str, name: &str) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join(folder).join(format!("{}.brain", slug(name))))
    }

    /// A stored brain: this version's file if there is one, else the one v0.1.0 left.
    fn stored(&self, folder: &str, v1_folder: &str, name: &str) -> Option<Result<(Net, u64), String>> {
        let bytes = [folder, v1_folder].iter().find_map(|f| std::fs::read(self.brain_path(f, name)?).ok())?;
        Some(decode_brain(&bytes, crate::fighter::v1_slots(name)))
    }

    fn write_brain(&self, folder: &str, kind: &Kind) -> Result<(), String> {
        let path = self.brain_path(folder, &kind.def.name).ok_or("there is nowhere to save on this system")?;
        let bytes = encode_brain(&kind.net(), kind.generation.load(Ordering::Relaxed));
        let save = || -> std::io::Result<()> {
            std::fs::create_dir_all(path.parent().expect("inside the data folder"))?;
            // Write beside the target first, so a crash never leaves half a brain.
            let tmp = path.with_extension(format!("tmp{}", std::process::id()));
            std::fs::write(&tmp, &bytes)?;
            std::fs::rename(&tmp, &path)
        };
        save().map_err(|e| format!("could not save the brain: {e}"))
    }

    pub fn save_all(&self) {
        if self.dir.is_none() {
            return;
        }
        for kind in self.kinds() {
            if kind.generation.load(Ordering::Relaxed) > 0 {
                if let Err(e) = self.write_brain(BRAINS, &kind) {
                    eprintln!("{e}");
                }
            }
        }
    }

    /// `action` is "reset", "save" or "restore", for one type or all of them.
    pub fn brain_action(&self, action: &str, index: Option<usize>) -> Result<(), String> {
        let kinds = self.kinds();
        let chosen: Vec<Arc<Kind>> = match index {
            Some(i) => vec![kinds.get(i).ok_or("no such fighter")?.clone()],
            None => kinds,
        };
        let mut restored = 0;
        for kind in &chosen {
            match action {
                "reset" => {
                    kind.replace(Net::new(seed_of(&kind.def.name)), 0);
                    // Written, not deleted, so a v0.1.0 brain does not come back at the next start.
                    if self.dir.is_some() {
                        self.write_brain(BRAINS, kind)?;
                    }
                }
                "save" => self.write_brain(SNAPSHOTS, kind)?,
                "restore" => {
                    let Some(snapshot) = self.stored(SNAPSHOTS, "snapshots", &kind.def.name) else {
                        continue;
                    };
                    let (net, generation) = snapshot?;
                    kind.replace(net, generation);
                    self.write_brain(BRAINS, kind)?;
                    restored += 1;
                }
                _ => return Err("unknown brain action".into()),
            }
        }
        if action == "restore" && restored == 0 {
            return Err("there is no snapshot yet".into());
        }
        Ok(())
    }

    /// Take finished experience; learn once there is enough of it.
    pub fn submit(&self, kind: &Arc<Kind>, mut samples: Vec<Sample>) {
        if self.working() == 0 || samples.is_empty() {
            return;
        }
        let settings = self.settings();
        let batch = {
            let mut inbox = lock(&kind.inbox);
            inbox.append(&mut samples);
            if inbox.len() < settings.batch as usize {
                return;
            }
            // Someone else is already learning from this type: leave the experience for later.
            if inbox.len() < settings.batch as usize * 4 && kind.study.try_lock().is_err() {
                return;
            }
            std::mem::take(&mut *inbox)
        };
        self.learn(kind, batch, &settings);
    }

    fn learn(&self, kind: &Arc<Kind>, mut batch: Vec<Sample>, settings: &Settings) {
        batch.truncate(settings.batch as usize * 2);
        let Ok(mut study) = kind.study.try_lock() else { return };
        let Study { learner, rng, .. } = &mut *study;
        learner.update(&mut batch, &settings.hyper(), rng);
        self.learned.fetch_add(batch.len() as u64, Ordering::Relaxed);
        if learner.net.params().any(|p| !p.is_finite()) {
            // Bad settings blew the numbers up: go back to the best brain known.
            let net = study.best.as_ref().map_or_else(|| Net::new(seed_of(&kind.def.name)), |b| b.1.clone());
            study.learner = Learner::new(net);
        }
        let generation = kind.generation.fetch_add(1, Ordering::Relaxed) + 1;
        *write(&kind.current) = Arc::new(study.learner.net.clone());
        if generation % LEAGUE_EVERY as u64 == 0 {
            let past = Past { net: kind.net(), beaten: 0.5 };
            study.league.push(past);
            if study.league.len() > MAX_LEAGUE {
                // Drop the opponent that teaches the least.
                let easiest = (0..study.league.len() - 1)
                    .max_by(|a, b| study.league[*a].beaten.total_cmp(&study.league[*b].beaten))
                    .unwrap_or(0);
                study.league.remove(easiest);
            }
        }
        if generation % BENCHMARK_EVERY as u64 == 0 {
            let score = benchmark(&kind.def, &study.learner.net, 10);
            kind.score.store(score.to_bits() as u64, Ordering::Relaxed);
            match &study.best {
                Some((best, net)) if score < best - ROLLBACK => {
                    let net = net.clone();
                    study.learner = Learner::new(net.clone());
                    *write(&kind.current) = Arc::new(net);
                }
                Some((best, _)) if score <= *best => {}
                _ => study.best = Some((score, study.learner.net.clone())),
            }
        }
        drop(study);
        if generation % SAVE_EVERY as u64 == 0 && self.dir.is_some() {
            if let Err(e) = self.write_brain(BRAINS, kind) {
                eprintln!("{e}");
            }
        }
    }

    /// A past brain to practise against, favouring the ones that still win.
    fn past_opponent(&self, kind: &Kind, rng: &mut Rng) -> Option<(usize, Arc<Net>)> {
        let study = kind.study.try_lock().ok()?;
        let weight = |p: &Past| (1.0 - p.beaten).powi(2) + 0.02;
        let total: f32 = study.league.iter().map(weight).sum();
        let mut roll = rng.f32() * total;
        for (i, past) in study.league.iter().enumerate() {
            roll -= weight(past);
            if roll <= 0.0 {
                return Some((i, past.net.clone()));
            }
        }
        None
    }

    fn record_result(&self, kind: &Kind, past: usize, won: f32) {
        if let Ok(mut study) = kind.study.try_lock() {
            if let Some(p) = study.league.get_mut(past) {
                p.beaten = p.beaten * 0.9 + won * 0.1;
            }
        }
    }

    /// Start the background threads. Those not needed right now wait.
    pub fn start(self: &Arc<Self>) {
        let mut workers = lock(&self.workers);
        for index in workers.len() as u64..max_pace() {
            let hub = self.clone();
            let spawned = std::thread::Builder::new().name(format!("practice-{index}")).spawn(move || {
                let mut raised = false;
                set_priority(raised);
                let mut rng = Rng::new(seed_of("practice") ^ (index + 1).wrapping_mul(0x5851_F42D_4C95_7F2D));
                while !hub.stop.load(Ordering::Relaxed) {
                    if hub.unleashed() != raised {
                        raised = !raised;
                        set_priority(raised);
                    }
                    if index >= hub.working() {
                        std::thread::sleep(Duration::from_millis(100));
                        continue;
                    }
                    practice(&hub, &mut rng);
                }
            });
            if let Ok(handle) = spawned {
                workers.push(handle);
            }
        }
    }

    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Relaxed);
        for worker in lock(&self.workers).drain(..) {
            let _ = worker.join();
        }
        self.save_all();
    }
}

fn seed_of(name: &str) -> u64 {
    name.bytes().fold(0x9E37u64, |h, b| h.wrapping_mul(1_000_003) ^ b as u64)
}

/// Practice normally gives way to the visible game; Unleashed stops it doing so. Applies to the
/// calling thread only.
fn set_priority(raised: bool) {
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32;
        }
        const QOS_CLASS_UTILITY: u32 = 0x11;
        const QOS_CLASS_USER_INITIATED: u32 = 0x19;
        // SAFETY: only changes the scheduling class of the calling thread.
        unsafe { pthread_set_qos_class_self_np(if raised { QOS_CLASS_USER_INITIATED } else { QOS_CLASS_UTILITY }, 0) };
    }
    #[cfg(windows)]
    {
        extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
        }
        const BELOW_NORMAL: i32 = -1;
        const NORMAL: i32 = 0;
        // SAFETY: only changes the priority of the calling thread.
        unsafe { SetThreadPriority(GetCurrentThread(), if raised { NORMAL } else { BELOW_NORMAL }) };
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = raised;
}

struct Pending {
    obs: [f32; OBS],
    mask: u8,
    action: Action,
    logp: f32,
    value: f32,
    /// Tiles still to cover before it can act on someone.
    gap: f32,
    allies: usize,
    enemies: usize,
}

struct Step {
    pending: Pending,
    reward: f32,
}

struct Track {
    kind: Arc<Kind>,
    side: u8,
    dead: bool,
    pending: Option<Pending>,
    steps: Vec<Step>,
}

/// Turns what fighters do into experience. Used by practice fights and the visible one alike.
#[derive(Default)]
pub struct Recorder {
    /// Fallen fighters stay here until the fight ends, so they share in how it turns out.
    tracks: HashMap<u32, Track>,
}

/// Discounted advantages for one stretch of a fighter's life. `after` is the value that follows it.
fn finish(steps: Vec<Step>, after: f32, discount: f32, smoothing: f32) -> Vec<Sample> {
    let mut out = VecDeque::with_capacity(steps.len());
    let (mut next_value, mut gae) = (after, 0.0);
    for step in steps.into_iter().rev() {
        let p = step.pending;
        let delta = step.reward + discount * next_value - p.value;
        gae = delta + discount * smoothing * gae;
        next_value = p.value;
        out.push_front(Sample { obs: p.obs, mask: p.mask, action: p.action, logp: p.logp, advantage: gae, target: gae + p.value });
    }
    out.into()
}

impl Recorder {
    pub fn clear(&mut self) {
        self.tracks.clear();
    }

    fn reward(sim: &mut Sim, i: usize, p: &Pending, s: &Settings, now: (f32, usize, usize)) -> f32 {
        let tally = std::mem::take(&mut sim.fighters[i].tally);
        let (eager, careful) = s.temper();
        let (gap, allies, enemies) = now;
        let closing = if gap.is_finite() && p.gap.is_finite() { (p.gap - gap).clamp(-1.5, 1.5) } else { 0.0 };
        let team = (p.enemies.saturating_sub(enemies) as f32 - p.allies.saturating_sub(allies) as f32) * s.teamwork * 0.3;
        let idle = if tally.dealt <= 0.0 && tally.healed <= 0.0 { IDLE_COST * eager } else { 0.0 };
        (tally.dealt / 100.0 * s.reward_damage + tally.kills * s.reward_kill) * eager
            - tally.taken / 100.0 * s.reward_hurt * careful
            + tally.healed / 100.0 * s.reward_heal
            + team
            + closing * s.reward_closing * eager
            - idle
    }

    fn situation(sim: &Sim, i: usize) -> (f32, usize, usize) {
        let me = &sim.fighters[i];
        let moves = sim.defs[me.kind].all_moves().filter(|(s, m)| *s != SPECIAL && !m.heals());
        let reach = moves.map(|(_, m)| m.reach()).fold(0.0, f32::max) * 0.8;
        let gap = sim.nearest_enemy(i).map_or(f32::NAN, |j| {
            ((sim.fighters[j].x - me.x).hypot(sim.fighters[j].y - me.y) - reach).max(0.0)
        });
        let sides = sim.sides();
        let allies = sides[me.side as usize];
        (gap, allies, sides.iter().sum::<usize>() - allies)
    }

    /// Choose an action for fighter `i` with `net`, remembering it as experience for `kind`.
    pub fn decide(&mut self, hub: &Hub, sim: &mut Sim, i: usize, kind: &Arc<Kind>, net: &Net, learns: bool) {
        let mut obs = [0.0; OBS];
        let mask = brain::observe(sim, i, &mut obs);
        let choice = net.act(&obs, mask, &mut sim.rng);
        if learns {
            let settings = hub.settings();
            let now = Self::situation(sim, i);
            let id = sim.fighters[i].id;
            let side = sim.fighters[i].side;
            let track = self
                .tracks
                .entry(id)
                .or_insert_with(|| Track { kind: kind.clone(), side, dead: false, pending: None, steps: Vec::new() });
            if let Some(p) = track.pending.take() {
                let reward = Self::reward(sim, i, &p, &settings, now);
                track.steps.push(Step { pending: p, reward });
            } else {
                sim.fighters[i].tally = Default::default();
            }
            if track.steps.len() >= SEGMENT {
                let steps = std::mem::take(&mut track.steps);
                hub.submit(&track.kind, finish(steps, choice.value, settings.discount, settings.smoothing));
            }
            track.pending = Some(Pending {
                obs,
                mask,
                action: choice.action,
                logp: choice.logp,
                value: choice.value,
                gap: now.0,
                allies: now.1,
                enemies: now.2,
            });
        }
        sim.act(i, choice.action);
    }

    fn close(hub: &Hub, mut track: Track, tail: f32, settings: &Settings) {
        if let Some(p) = track.pending.take() {
            track.steps.push(Step { pending: p, reward: tail });
        } else if let Some(last) = track.steps.last_mut() {
            last.reward += tail;
        }
        hub.submit(&track.kind, finish(track.steps, 0.0, settings.discount, settings.smoothing));
    }

    /// Call after a tick and before the dead are removed.
    pub fn deaths(&mut self, hub: &Hub, sim: &mut Sim) {
        if self.tracks.is_empty() {
            return;
        }
        let settings = hub.settings();
        for i in 0..sim.fighters.len() {
            if sim.fighters[i].alive() {
                continue;
            }
            let id = sim.fighters[i].id;
            let Some(track) = self.tracks.get_mut(&id).filter(|t| !t.dead) else { continue };
            track.dead = true;
            if let Some(p) = track.pending.take() {
                let now = Self::situation(sim, i);
                let reward = Self::reward(sim, i, &p, &settings, now) - settings.reward_death * settings.temper().1;
                track.steps.push(Step { pending: p, reward });
            }
        }
    }

    /// The fight is over. The winning side earns the bonus and the others pay it; a fight that
    /// ran out of time costs everyone half, so hiding is no way to do well.
    pub fn end(&mut self, hub: &Hub, sim: &mut Sim, winner: Option<u8>) {
        let settings = hub.settings();
        let mut tracks: Vec<(u32, Track)> = self.tracks.drain().collect();
        tracks.sort_by_key(|t| t.0);
        for (id, track) in tracks {
            let mut tail = 0.0;
            if let (Some(i), Some(p)) = (sim.index_of(id), &track.pending) {
                let now = Self::situation(sim, i);
                tail = Self::reward(sim, i, p, &settings, now);
            }
            tail += match winner {
                Some(w) if track.side == w => settings.reward_win,
                Some(_) => -settings.reward_win,
                None => -settings.reward_win * 0.5,
            };
            Self::close(hub, track, tail, &settings);
        }
    }
}

fn scatter(sim: &mut Sim, rng: &mut Rng, kind: usize, side: u8) -> Option<u32> {
    let half = if side == 0 { 0.0 } else { W as f32 / 2.0 };
    for _ in 0..30 {
        let x = half + 6.0 + rng.f32() * (W as f32 / 2.0 - 12.0);
        let y = 5.0 + rng.f32() * (H as f32 - 10.0);
        if let Some(id) = sim.spawn(kind, side, x, y) {
            return Some(id);
        }
    }
    None
}

/// Health left on a side as a share of what it started with.
fn health(sim: &Sim, side: u8, full: f32) -> f32 {
    sim.fighters.iter().filter(|f| f.side == side).map(|f| f.hp.max(0.0)).sum::<f32>() / full.max(1.0)
}

const PRACTICE_TICKS: u32 = 30 * 40;

/// One practice fight with mixed teams: usually newest brains against newest, sometimes against a
/// past brain or the scripted one.
fn practice(hub: &Arc<Hub>, rng: &mut Rng) {
    let kinds = hub.kinds();
    if kinds.is_empty() {
        return;
    }
    let mut sim = Sim::new(kinds.iter().map(|k| k.def.clone()).collect(), rng.next_u64());
    sim.world = match rng.below(4) {
        0 | 1 => read(&hub.arena).clone(),
        2 => World::new(),
        _ => maps::load(maps::MAPS[rng.below(maps::MAPS.len())]).unwrap_or_default(),
    };
    let size = 1 + rng.below(5);
    // Usually mixed teams, so types learn to work together; sometimes squads of one type.
    let squads = (rng.f32() < 0.3).then(|| [rng.below(kinds.len()), rng.below(kinds.len())]);
    let focus: Vec<usize> = read(&hub.focus).iter().copied().filter(|k| *k < kinds.len()).collect();
    for side in 0..2u8 {
        for _ in 0..size {
            let kind = match squads {
                Some(s) => s[side as usize],
                None if !focus.is_empty() && rng.f32() < 0.4 => focus[rng.below(focus.len())],
                None => rng.below(kinds.len()),
            };
            scatter(&mut sim, rng, kind, side);
        }
    }
    // Side 1's brains: 0 = newest, 1 = past, 2 = scripted.
    let roll = rng.f32();
    let opponent = if roll < 0.2 { 1 } else if roll < 0.4 { 2 } else { 0 };
    let newest: Vec<Arc<Net>> = kinds.iter().map(|k| k.net()).collect();
    let past: Vec<Option<(usize, Arc<Net>)>> =
        kinds.iter().map(|k| if opponent == 1 { hub.past_opponent(k, rng) } else { None }).collect();
    let mut recorder = Recorder::default();
    for _ in 0..PRACTICE_TICKS {
        for i in 0..sim.fighters.len() {
            if !sim.due(i) {
                continue;
            }
            let (k, side) = (sim.fighters[i].kind, sim.fighters[i].side);
            match (side, opponent, &past[k]) {
                (1, 2, _) => {
                    let action = brain::scripted(&sim, i);
                    sim.act(i, action);
                }
                (1, 1, Some((_, old))) => recorder.decide(hub, &mut sim, i, &kinds[k], old, false),
                _ => recorder.decide(hub, &mut sim, i, &kinds[k], &newest[k], true),
            }
        }
        sim.step();
        sim.events.clear();
        recorder.deaths(hub, &mut sim);
        let sides = sim.sides();
        if sides[0] == 0 || sides[1] == 0 {
            break;
        }
        // Turning the pace to zero stops work at once, not at the end of the fight.
        if hub.stop.load(Ordering::Relaxed) || hub.working() == 0 {
            return;
        }
    }
    let sides = sim.sides();
    let winner = match (sides[0], sides[1]) {
        (0, 0) => None,
        (_, 0) => Some(0),
        (0, _) => Some(1),
        _ => None,
    };
    recorder.end(hub, &mut sim, winner);
    if opponent == 1 {
        let won = match winner {
            Some(0) => 1.0,
            Some(_) => 0.0,
            None => 0.5,
        };
        for f in sim.fighters.iter().filter(|f| f.side == 1) {
            if let Some((index, _)) = &past[f.kind] {
                hub.record_result(&kinds[f.kind], *index, won);
            }
        }
    }
    hub.battles.fetch_add(1, Ordering::Relaxed);
}

/// How much better a squad using this brain does than the same squad using the scripted one:
/// -1 to 1, the difference in health left. Fixed seeds, so scores are comparable over time.
pub fn benchmark(def: &FighterDef, net: &Net, games: u64) -> f32 {
    // A healer cannot win alone, so it brings two scripted swordsmen.
    let team: &[usize] = if def.moves.iter().any(|m| m.heals()) { &[0, 1, 1] } else { &[0, 0, 0] };
    let defs = vec![def.clone(), crate::fighter::roster().swap_remove(0)];
    let mut total = 0.0;
    for game in 0..games {
        let mut sim = Sim::new(defs.clone(), 1000 + game);
        let mut place = Rng::new(77 + game);
        // Swap halves every other game so neither side gains from where it starts.
        let learner = (game % 2) as u8;
        let mut full = [0.0; 2];
        for side in 0..2u8 {
            for &kind in team {
                if scatter(&mut sim, &mut place, kind, side).is_some() {
                    full[side as usize] += defs[kind].hp;
                }
            }
        }
        for _ in 0..PRACTICE_TICKS {
            for i in 0..sim.fighters.len() {
                if !sim.due(i) {
                    continue;
                }
                let action = if sim.fighters[i].side == learner && sim.fighters[i].kind == 0 {
                    let mut obs = [0.0; OBS];
                    let mask = brain::observe(&sim, i, &mut obs);
                    net.play(&obs, mask, &mut sim.rng)
                } else {
                    brain::scripted(&sim, i)
                };
                sim.act(i, action);
            }
            sim.step();
            sim.events.clear();
            let sides = sim.sides();
            if sides[0] == 0 || sides[1] == 0 {
                break;
            }
        }
        let other = 1 - learner;
        total += health(&sim, learner, full[learner as usize]) - health(&sim, other, full[other as usize]);
    }
    total / games.max(1) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fighter::roster;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("epochbrawl-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn waiting_is_not_free() {
        let mut sim = Sim::new(roster(), 1);
        sim.spawn(0, 0, 10.5, 10.5).unwrap();
        sim.spawn(0, 1, 30.5, 10.5).unwrap();
        let now = Recorder::situation(&sim, 0);
        let (gap, allies, enemies) = now;
        let p = Pending { obs: [0.0; OBS], mask: 1, action: Default::default(), logp: 0.0, value: 0.0, gap, allies, enemies };
        let settings = Settings::default();
        let mut reward = |dealt: f32, healed: f32| {
            sim.fighters[0].tally.dealt = dealt;
            sim.fighters[0].tally.healed = healed;
            Recorder::reward(&mut sim, 0, &p, &settings, now)
        };
        assert!(reward(0.0, 0.0) < 0.0, "standing about costs something");
        assert!(reward(10.0, 0.0) > 0.0, "hurting someone is worth it");
        assert!(reward(0.0, 10.0) > 0.0, "so is healing");
    }

    #[test]
    fn every_temper_finds_an_even_exchange_worth_taking() {
        let mut sim = Sim::new(roster(), 1);
        sim.spawn(0, 0, 10.5, 10.5).unwrap();
        sim.spawn(0, 1, 20.5, 10.5).unwrap();
        let now = Recorder::situation(&sim, 0);
        let (gap, allies, enemies) = now;
        let p = Pending { obs: [0.0; OBS], mask: 1, action: Default::default(), logp: 0.0, value: 0.0, gap, allies, enemies };
        // Lose a whole health bar and die; do the same to someone.
        let exchange = |sim: &mut Sim, s: &Settings| {
            let tally = &mut sim.fighters[0].tally;
            (tally.dealt, tally.taken, tally.kills) = (100.0, 100.0, 1.0);
            Recorder::reward(sim, 0, &p, s, now) - s.reward_death * s.temper().1
        };
        for aggression in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let s = Settings { aggression, ..Settings::default() };
            assert!(exchange(&mut sim, &s) > 0.0, "at {aggression} fighting back is not worth it");
        }
        // The careful end still minds being hurt more than the middle does.
        let careful = |aggression| Settings { aggression, ..Settings::default() }.temper().1;
        assert!(careful(0.0) > careful(0.25) && careful(0.25) > careful(0.5));
    }

    #[test]
    fn practice_produces_experience_and_new_generations() {
        let hub = Hub::new(&roster(), None);
        hub.set_pace(1);
        hub.set_settings(Settings { batch: 256, ..Settings::default() });
        let mut rng = Rng::new(1);
        for _ in 0..40 {
            practice(&hub, &mut rng);
        }
        let generations: u64 = hub.kinds().iter().map(|k| k.generation.load(Ordering::Relaxed)).sum();
        assert!(generations >= 8, "only {generations} updates");
        assert_eq!(hub.battles.load(Ordering::Relaxed), 40);
    }

    #[test]
    fn unleashed_trains_with_the_slider_off_and_leaves_it_alone() {
        let hub = Hub::new(&roster(), None);
        hub.set_pace(0);
        hub.set_settings(Settings { batch: 256, ..Settings::default() });
        assert!(!hub.unleashed(), "off at launch");
        assert_eq!(hub.working(), 0);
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

    #[test]
    fn brains_save_reset_and_restore() {
        let dir = temp("brains");
        let hub = Hub::new(&roster(), Some(dir.clone()));
        let kind = hub.kinds()[0].clone();
        assert!(hub.brain_action("restore", Some(0)).is_err(), "nothing to restore yet");
        kind.replace(Net::new(42), 7);
        hub.brain_action("save", Some(0)).unwrap();
        hub.brain_action("reset", Some(0)).unwrap();
        assert_eq!(kind.generation.load(Ordering::Relaxed), 0);
        hub.brain_action("restore", None).unwrap();
        assert_eq!(kind.generation.load(Ordering::Relaxed), 7);
        let again = Hub::new(&roster(), Some(dir.clone()));
        assert_eq!(again.kinds()[0].generation.load(Ordering::Relaxed), 7, "loaded at start");
        assert!(hub.brain_action("explode", None).is_err());
        assert!(hub.brain_action("reset", Some(99)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn brains_from_v1_are_converted_and_never_written_over() {
        let dir = temp("v1");
        let old = dir.join("brains").join(format!("{}.brain", slug("Swordsman")));
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        let mut bytes = b"EBBRAIN1".to_vec();
        bytes.extend(42u64.to_le_bytes());
        bytes.extend(std::iter::repeat_n(0.1f32.to_le_bytes(), Net::v1_param_count()).flatten());
        std::fs::write(&old, &bytes).unwrap();
        let hub = Hub::new(&roster(), Some(dir.clone()));
        assert_eq!(hub.kinds()[0].generation.load(Ordering::Relaxed), 42, "carried over");
        hub.save_all();
        assert_eq!(std::fs::read(&old).unwrap(), bytes, "the old file is untouched");
        assert_eq!(Hub::new(&roster(), Some(dir.clone())).kinds()[0].generation.load(Ordering::Relaxed), 42);
        hub.brain_action("reset", Some(0)).unwrap();
        let again = Hub::new(&roster(), Some(dir.clone()));
        assert_eq!(again.kinds()[0].generation.load(Ordering::Relaxed), 0, "a reset stays reset");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn damaged_files_and_wild_settings_are_handled() {
        assert!(decode_brain(b"EBBRAIN1", &[]).is_err() && decode_brain(b"EBBRAIN2", &[]).is_err());
        let mut bytes = encode_brain(&Net::new(1), 3);
        bytes[0] = b'X';
        assert!(decode_brain(&bytes, &[]).is_err());
        let mut s = Settings { aggression: f32::NAN, learning_rate: 9e9, batch: 0, ..Settings::default() };
        s.sanitize();
        assert_eq!((s.aggression, s.learning_rate, s.batch), (0.5, 1e-2, 256));
        assert!(!slug("../../etc/passwd").contains(['/', '.', '\\']));
        assert_ne!(slug("A b"), slug("a-b"));
    }

    #[test]
    fn threads_start_and_stop_cleanly() {
        let hub = Hub::new(&roster(), None);
        hub.set_pace(max_pace());
        hub.start();
        let start = std::time::Instant::now();
        while hub.battles.load(Ordering::Relaxed) == 0 && start.elapsed().as_secs() < 60 {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(hub.battles.load(Ordering::Relaxed) > 0);
        hub.shutdown();
    }

    #[test]
    fn pace_zero_learns_nothing_and_the_pace_is_remembered() {
        let dir = temp("pace");
        let hub = Hub::new(&roster(), Some(dir.clone()));
        hub.set_pace(u64::MAX);
        assert_eq!(hub.pace(), max_pace());
        hub.set_pace(0);
        hub.set_settings(Settings { batch: 256, ..Settings::default() });
        let mut rng = Rng::new(1);
        for _ in 0..10 {
            practice(&hub, &mut rng);
        }
        assert!(hub.kinds().iter().all(|k| k.generation.load(Ordering::Relaxed) == 0));
        assert_eq!(hub.battles.load(Ordering::Relaxed), 0);
        assert_eq!(Hub::new(&roster(), Some(dir.clone())).pace(), 0, "loaded at start");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Does learning actually help? Trains on every core and reports each type against the
    /// scripted brain. Run: cargo test --release learning_report -- --ignored --nocapture
    #[test]
    #[ignore]
    fn learning_report() {
        let seconds: u64 = std::env::var("EB_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(120);
        let hub = Hub::new(&roster(), None);
        let before: Vec<f32> = hub.kinds().iter().map(|k| benchmark(&k.def, &k.net(), 60)).collect();
        hub.set_pace(max_pace());
        hub.start();
        std::thread::sleep(Duration::from_secs(seconds));
        hub.shutdown();
        println!("{} practice fights in {seconds}s on {} threads", hub.battles.load(Ordering::Relaxed), max_pace());
        for (k, b) in hub.kinds().iter().zip(before) {
            println!(
                "{:16} gen {:5}  untrained {b:+.2}  trained {:+.2}",
                k.def.name,
                k.generation.load(Ordering::Relaxed),
                benchmark(&k.def, &k.net(), 60)
            );
        }
    }
}
