//! `src/lib/cdvd.cpp`: hand-written CD/DVD (`libcdvd_*`, `sceCd*`) replacements.

use crate::call::Callee;
use ssx3_ee as ee;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Shared direct-call targets (address, readable alias in the generated shard).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    /// `sceSifAddCmdHandler` (`0x0042_6020`).
    pub(crate) const ADD_CMD_HANDLER: Callee = Callee {
        addr: 0x0042_6020,
        f: ee::s15::sceSifAddCmdHandler,
    };

    pub(crate) use crate::game::lib::kernel::DINTR;
}

#[cfg(test)]
pub(crate) mod tests {
    use super::ee;
    use crate::difftest::DATA;
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    /// Gate block of [`fake_delay_thread`] (in the machine's RAM, so only the
    /// fixtures that set it see the fake).
    const DELAY_GATE: u32 = DATA + 0x6120;
    const DELAY_MAGIC: u32 = 0x444c_4159;
    /// Delays left before the drive goes idle.
    const DELAY_LEFT: u32 = DATA + 0x6124;

    /// `libcdvd_DelayThread` with its gate set: a fixed 20-cycle delay instead
    /// of the alarm and semaphore (the real one blocks the thread), and once
    /// the countdown runs out the drive is idle: no pending callback and no
    /// N- or S-command RPC in flight.
    fn fake_delay_thread(c: &mut Cpu) {
        if c.bus.read32(DELAY_GATE) != DELAY_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(fake_delay_thread),
                ee::s15::f_00400838__generated,
            );
        }
        let left = c.bus.read32(DELAY_LEFT).saturating_sub(1);
        c.bus.write32(DELAY_LEFT, left);
        if left == 0 {
            c.bus.write32(0x0045_1634, 0);
            c.bus.write32(0x0045_27d0, 0);
            c.bus.write32(0x0045_3180, 0);
        }
        c.g[V0][0] = 0;
        c.cycles += 20;
        crate::abi::ret(c);
    }

    /// Gate block of [`fake_wait_sema`].
    const WAIT_GATE: u32 = DATA + 0x6100;
    const WAIT_MAGIC: u32 = 0x5250_4c59;
    /// Waits that come back before the server has answered.
    const WAIT_SILENT: u32 = DATA + 0x6104;
    /// Where the answer goes (a client's server word) and its value.
    const WAIT_REPLY_AT: u32 = DATA + 0x6108;
    const WAIT_REPLY: u32 = DATA + 0x610c;
    /// One shot: the next event this many cycles after the wait returns.
    const WAIT_ARM: u32 = DATA + 0x6110;

    /// `WaitSema` with its gate set: the RPC's semaphore is already signalled
    /// (the server answered at once), so the wait returns its id without
    /// blocking. After the silent waits it also writes the server's answer
    /// (the bound server word), and it can arm the next event. Hooked into
    /// `WaitSema`'s override slot through `fakes::hook`, gated on `WAIT_GATE`.
    fn fake_wait_sema(c: &mut Cpu) {
        if c.bus.read32(WAIT_GATE) != WAIT_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(fake_wait_sema),
                ee::s15::f_00423de0__generated,
            );
        }
        c.cycles += 4;
        let silent = c.bus.read32(WAIT_SILENT);
        if silent > 0 {
            c.bus.write32(WAIT_SILENT, silent - 1);
        } else {
            let at = c.bus.read32(WAIT_REPLY_AT);
            if at != 0 {
                let reply = c.bus.read32(WAIT_REPLY);
                c.bus.write32(at, reply);
            }
        }
        let arm = c.bus.read32(WAIT_ARM);
        if arm != 0 {
            c.next_event = c.cycles + arm as u64;
            c.bus.write32(WAIT_ARM, 0);
        }
        c.g[V0][0] = sx(c.g[A0][0] as u32);
        crate::abi::ret(c);
    }

    /// Hooks the two fakes into their override slots (once per process).
    fn hook_drive_fakes() {
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00400838),
            fake_delay_thread,
            crate::difftest::fakes::prev_cell(fake_delay_thread),
        );
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00423DE0),
            fake_wait_sema,
            crate::difftest::fakes::prev_cell(fake_wait_sema),
        );
    }

    /// The SIF RPC packet pool the answered-RPC fixtures use.
    const RPC_PACKETS: u32 = DATA + 0x7040;

    /// Binds and calls that the server answers: the RPC library already set
    /// up, four free packets, commands sent to plain IOP memory (no reply
    /// packet ever comes back), and the fake `WaitSema` returning at once and,
    /// after `silent` waits, writing `client`'s server word.
    pub(crate) fn rpc_answered(c: &mut Cpu, client: u32, silent: u32) {
        hook_drive_fakes();
        c.bus.write32(0x0045_5180, 1); // sceSifInitRpc already ran
        c.bus.write32(0x0052_d680, 0x11); // request id counter
        c.bus.write32(0x0052_d684, RPC_PACKETS);
        c.bus.write32(0x0052_d688, 4);
        // Flag word (+0x10) bit 0 clear: every packet free.
        for i in 0..0x40 {
            c.bus.write32(RPC_PACKETS + i * 4, 0x5a5a_5a5a);
        }
        c.bus.write32(0x0052_bce0, 0x0001_f000); // IOP command buffer: plain IOP RAM
        c.bus.write32(client + 0x14, 0x0001_f400); // server's receive buffer
        c.bus.write32(WAIT_GATE, WAIT_MAGIC);
        c.bus.write32(WAIT_SILENT, silent);
        c.bus.write32(WAIT_REPLY_AT, client + 0x24);
        c.bus.write32(WAIT_REPLY, 0x0001_d2c4);
        c.bus.write32(WAIT_ARM, 0);
    }

    // -------------------------------------------------------------------
    // libcdvd_CallbackThread
}
