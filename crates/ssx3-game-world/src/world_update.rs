//! The world's update once a game update: stream sections in, age the hull cache, then load.

use crate::abi::{arg, arg64};
use crate::call::Flow;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::object_calls::{call, enter};
use ssx3_game_base::world::world_cache;

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_6928, a_update_world, "World_Update"),
    (UPDATE_CACHE, a_update_cache, "cWorldCache_Update"),
];

const UPDATE_CACHE: u32 = 0x003a_8290;
const UPDATE_STREAMER: u32 = 0x003a_9258;
const UPDATE_HULL_AGES: u32 = 0x003a_8668;
const UPDATE_STREAMS: u32 = 0x003a_7098;

/// Parts of the world cache.
const STREAMER: u32 = 0x10;
const STREAM_MANAGER: u32 = 0x300;

fn update_world(c: &mut Cpu, world: u32) -> Flow {
    let cache = sx(world_cache(c, world));
    call(c, UPDATE_CACHE, &[cache])?;
    Ok(())
}

fn update_cache(c: &mut Cpu, cache: u64) -> Flow {
    let part = |offset: u32| sx((cache as u32).wrapping_add(offset));
    call(c, UPDATE_STREAMER, &[part(STREAMER)])?;
    call(c, UPDATE_HULL_AGES, &[cache])?;
    call(c, UPDATE_STREAMS, &[part(STREAM_MANAGER)])?;
    Ok(())
}

fn a_update_world(c: &mut Cpu) {
    let world = arg(c, 0);
    enter(c, 0x10, |c| update_world(c, world));
}

fn a_update_cache(c: &mut Cpu) {
    let cache = arg64(c, 0);
    enter(c, 0x20, |c| update_cache(c, cache));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::hold_live;
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_game_base::object_calls::testing::*;
    use ssx3_game_base::world::World;
    use ssx3_game_base::{journaled, scripted_callees};

    const WORLD: u32 = BASE + 0x1000;
    const CACHE: u32 = BASE + 0x2000;

    scripted_callees! { arm:
        fake cache = s13::OVERRIDE_003A8290, f_003a8290__generated;
        fake streamer = s13::OVERRIDE_003A9258, f_003a9258__generated;
        fake hull_ages = s13::OVERRIDE_003A8668, f_003a8668__generated;
        fake streams = s13::OVERRIDE_003A7098, f_003a7098__generated;
    }

    journaled!(
        old_world,
        new_world,
        s13::f_003a6928__generated,
        a_update_world,
        V0
    );
    journaled!(
        old_cache,
        new_cache,
        s13::f_003a8290__generated,
        a_update_cache,
        V0
    );

    #[test]
    fn world_update_boundary() {
        compare(old_world, new_world, 40, (1, 0), &[], &|c, seed| {
            arm();
            machine(c, GATE, seed, 0x003a_6928, 1);
            put(c, WORLD, CACHE);
            hold_live::<World>(c, WORLD);
            c.g[A0][0] = WORLD as u64;
        });
    }

    #[test]
    fn world_cache_update_boundary() {
        compare(old_cache, new_cache, 60, (3, 0), &[], &|c, seed| {
            arm();
            machine(c, GATE, seed, UPDATE_CACHE, 3);
            c.g[A0][0] = CACHE as u64 | (seed as u64) << 32;
        });
    }
}
