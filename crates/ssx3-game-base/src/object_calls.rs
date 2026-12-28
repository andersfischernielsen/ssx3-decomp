//! Calls through a guest object's method table, for functions whose callees see the caller's
//! registers.
//!
//! Compiled code often leaves an argument register alone and lets the callee have it. The calls
//! here do the same: they set whole registers for the arguments they are given and leave the
//! rest. [`crate::call::gcall`] passes words and clears those of `a0` to `a3` it is not given.

use crate::abi::ret;
use crate::call::{Flow, JOB_RA, Unwound, VSlot, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::scratch::lend;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};

#[cfg(feature = "difftest")]
pub mod testing;

/// Set the argument registers from `first` on, up to `t3`.
fn set_args(c: &mut Cpu, first: usize, args: &[u64]) {
    assert!(first + args.len() <= T3 + 1, "too many register arguments");
    for (i, &v) in args.iter().enumerate() {
        c.g[first + i][0] = v;
    }
}

/// Call `target` with `args` in `a0` onwards and answer the whole of `v0`.
pub fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    set_args(c, A0, args);
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// What the original has in `v0` while a method runs. It loads the table into `v0` and the
/// function into `v1`, or the other way round. A method that answers nothing can leave `v0`
/// alone, and then this is what its caller finds there.
#[derive(Clone, Copy)]
pub enum Held {
    Table,
    Function,
}

/// Call the method at byte offset `slot` of `table` on `object`, with `args` after `this`.
pub fn method(
    c: &mut Cpu,
    object: u32,
    table: u32,
    slot: u32,
    held: Held,
    args: &[u64],
) -> Result<u64, Unwound> {
    set_args(c, A1, args);
    let entry = VSlot::read(c, table as u64, slot);
    c.g[V0][0] = match held {
        Held::Table => sx(table),
        Held::Function => sx(entry.func as u32),
    };
    call(c, entry.func as u32, &[entry.this(sx(object))])
}

/// Run `body` as a whole function and return to its caller (the calls in it set `ra`). If a
/// callee unwound, `pc` stays as it left it.
///
/// `body` runs with `frame` bytes lent below `sp` (`scratch::lend`): three callers still use the
/// memory at `sp` as a buffer they hand to a callee (`RootRotation`'s transform, the anim object
/// state's unused save word, the HUD element's vertices). The frame goes, with the argument, when
/// those lend their own buffers (#408).
pub fn enter(c: &mut Cpu, frame: u32, body: impl FnOnce(&mut Cpu) -> Flow) {
    let back = c.g[RA][0];
    if lend(c, frame, |c, _| body(c)).is_ok() {
        c.g[RA][0] = back;
        ret(c);
    }
}

/// The event check on the way back to a loop's `head`.
pub fn back_edge(c: &mut Cpu, head: u32) {
    if event_due(c) {
        deliver_event_here(c, head);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ninth register argument would land in `t4`, which is no argument at all.
    #[test]
    #[should_panic(expected = "too many register arguments")]
    fn nine_arguments_do_not_fit() {
        let _ = call(&mut Cpu::detached(), 0x4000, &[0; 9]);
    }
}
