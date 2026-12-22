//! Work package D7: the sound driver's mutex rows. The mutex is native in
//! [`crate::game::lib::mutex`]; the rest of the package is native in `ssx3_game_sound` and
//! `ssx3_game_sys`.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x003c_3380,
        crate::game::lib::mutex::snd_mutex_lock,
        "SND_MutexLock",
    ),
    (
        0x003c_33e0,
        crate::game::lib::mutex::snd_mutex_unlock,
        "SND_MutexUnlock",
    ),
];
