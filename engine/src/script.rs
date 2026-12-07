//! Player-written moves. A Luau script only *asks* for effects; the simulation applies them within
//! the limits the move declares. Scripts get no files, network, clock or process access, and are
//! stopped when they run too long or use too much memory.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use mlua::{Function, Lua, LuaOptions, StdLib, VmState};

pub const MAX_SOURCE: usize = 32 * 1024;
const MAX_EFFECTS: usize = 16;
/// Luau calls the interrupt at loop turns and calls, so this bounds work the same on every machine.
const MAX_INTERRUPTS: u32 = 4000;
const MEMORY: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    Hit(f32),
    Heal(f32),
    Shoot { damage: f32, angle: f32 },
    Explode { damage: f32, x: f32, y: f32 },
    Knock(f32),
    Dash(f32),
}

#[derive(Clone, Copy, Default)]
pub struct Body {
    pub x: f32,
    pub y: f32,
    pub hp: f32,
    pub max_hp: f32,
}

#[derive(Clone, Copy, Default)]
pub struct Context {
    pub me: Body,
    pub target: Body,
    pub range: f32,
    pub power: f32,
    pub radius: f32,
    pub block_damage: u8,
    /// A random number in [0, 1) from the fight's own generator.
    pub roll: f32,
}

struct Script {
    lua: Lua,
    run: Function,
    effects: Rc<RefCell<Vec<Effect>>>,
    interrupts: Rc<Cell<u32>>,
}

fn message(e: mlua::Error) -> String {
    e.to_string().lines().next().unwrap_or("script error").chars().take(200).collect()
}

impl Script {
    fn load(source: &str) -> Result<Self, String> {
        if source.len() > MAX_SOURCE {
            return Err("the script is too large".into());
        }
        Self::build(source).map_err(message)
    }

    fn build(source: &str) -> mlua::Result<Self> {
        let lua = Lua::new_with(StdLib::MATH | StdLib::TABLE, LuaOptions::default())?;
        let effects: Rc<RefCell<Vec<Effect>>> = Rc::default();
        let interrupts: Rc<Cell<u32>> = Rc::default();
        let globals = lua.globals();
        // pcall would let a script swallow the time limit; the rest reaches outside the move.
        for name in ["pcall", "xpcall", "loadstring", "require", "print", "getfenv", "setfenv", "collectgarbage", "newproxy"] {
            globals.set(name, mlua::Nil)?;
        }
        let math: mlua::Table = globals.get("math")?;
        math.set("random", mlua::Nil)?;
        math.set("randomseed", mlua::Nil)?;

        let push = |effects: &Rc<RefCell<Vec<Effect>>>, effect| {
            let mut list = effects.borrow_mut();
            if list.len() < MAX_EFFECTS {
                list.push(effect);
            }
        };
        let list = effects.clone();
        globals.set("hit", lua.create_function(move |_, damage: f32| {
            push(&list, Effect::Hit(damage));
            Ok(())
        })?)?;
        let list = effects.clone();
        globals.set("heal", lua.create_function(move |_, amount: f32| {
            push(&list, Effect::Heal(amount));
            Ok(())
        })?)?;
        let list = effects.clone();
        globals.set("shoot", lua.create_function(move |_, (damage, angle): (f32, Option<f32>)| {
            push(&list, Effect::Shoot { damage, angle: angle.unwrap_or(0.0) });
            Ok(())
        })?)?;
        let list = effects.clone();
        globals.set("explode", lua.create_function(move |_, (damage, x, y): (f32, f32, f32)| {
            push(&list, Effect::Explode { damage, x, y });
            Ok(())
        })?)?;
        let list = effects.clone();
        globals.set("knock", lua.create_function(move |_, distance: f32| {
            push(&list, Effect::Knock(distance));
            Ok(())
        })?)?;
        let list = effects.clone();
        globals.set("dash", lua.create_function(move |_, damage: f32| {
            push(&list, Effect::Dash(damage));
            Ok(())
        })?)?;

        let count = interrupts.clone();
        lua.set_interrupt(move |_| {
            count.set(count.get().saturating_add(1));
            if count.get() > MAX_INTERRUPTS {
                return Err(mlua::Error::runtime("the script ran too long"));
            }
            Ok(VmState::Continue)
        });
        lua.set_memory_limit(MEMORY)?;
        lua.sandbox(true)?;
        let run: Function = lua.load(source).set_name("move").eval()?;
        Ok(Self { lua, run, effects, interrupts })
    }

    fn call(&self, c: &Context) -> mlua::Result<Vec<Effect>> {
        let body = |b: &Body| -> mlua::Result<mlua::Table> {
            let t = self.lua.create_table()?;
            t.set("x", b.x)?;
            t.set("y", b.y)?;
            t.set("hp", b.hp)?;
            t.set("max_hp", b.max_hp)?;
            Ok(t)
        };
        let info = self.lua.create_table()?;
        info.set("range", c.range)?;
        info.set("power", c.power)?;
        info.set("radius", c.radius)?;
        info.set("block_damage", c.block_damage)?;
        info.set("roll", c.roll)?;
        self.effects.borrow_mut().clear();
        self.interrupts.set(0);
        self.run.call::<()>((body(&c.me)?, body(&c.target)?, info))?;
        Ok(std::mem::take(&mut *self.effects.borrow_mut()))
    }
}

thread_local! {
    /// One machine per script per thread, built on first use.
    static LOADED: RefCell<HashMap<String, Rc<Script>>> = RefCell::default();
}

fn loaded(source: &str) -> Result<Rc<Script>, String> {
    if let Some(script) = LOADED.with(|l| l.borrow().get(source).cloned()) {
        return Ok(script);
    }
    let script = Rc::new(Script::load(source)?);
    LOADED.with(|l| {
        let mut map = l.borrow_mut();
        if map.len() >= 64 {
            map.clear();
        }
        map.insert(source.to_string(), script.clone());
    });
    Ok(script)
}

/// Run a move's script once and return what it asked for.
pub fn run(source: &str, context: &Context) -> Result<Vec<Effect>, String> {
    let script = loaded(source)?;
    script.call(context).map_err(|e| {
        // A machine that hit a limit is thrown away.
        LOADED.with(|l| l.borrow_mut().remove(source));
        message(e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(source: &str) -> Result<Vec<Effect>, String> {
        run(source, &Context { power: 20.0, roll: 0.5, ..Context::default() })
    }

    #[test]
    fn a_script_asks_for_effects() {
        let effects = go("return function(me, target, move) hit(move.power / 2) shoot(5, 10) end").unwrap();
        assert_eq!(effects, [Effect::Hit(10.0), Effect::Shoot { damage: 5.0, angle: 10.0 }]);
    }

    #[test]
    fn broken_and_hostile_scripts_are_stopped() {
        for source in [
            "this is not luau",
            "return 5",
            "return function() error('no') end",
            "return function() while true do end end",
            "return function() local f f = function() return f() end f() end",
            "return function() local t = {} while true do t[#t + 1] = table.create(10000, 1) end end",
            "return function() os.exit() end",
            "return function() io.open('x') end",
            "return function() require('x') end",
            "return function() pcall(function() while true do end end) end",
            "while true do end",
        ] {
            assert!(go(source).is_err(), "{source} was not stopped");
        }
        assert!(go(&"-".repeat(MAX_SOURCE + 1)).is_err());
        assert!(go("return function() hit(1) end").is_ok(), "the next script still works");
    }

    #[test]
    fn the_number_of_effects_is_bounded() {
        assert_eq!(go("return function() for i = 1, 100 do hit(1) end end").unwrap().len(), MAX_EFFECTS);
    }

    /// cargo test --release script_cost -- --ignored --nocapture
    #[test]
    #[ignore]
    fn script_cost() {
        let source = "return function(me, target, move) for _, a in { -12, 0, 12 } do shoot(move.power / 3, a) end end";
        let start = std::time::Instant::now();
        for _ in 0..100_000 {
            go(source).unwrap();
        }
        println!("{:.2} microseconds per use", start.elapsed().as_secs_f64() * 1e6 / 100_000.0);
    }
}
