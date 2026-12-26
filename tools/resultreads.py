#!/usr/bin/env python3
# resultreads.py ELF > crates/ssx3-game-base/src/difftest/results.tsv
# The functions that return a result, as `address registers` (v0 and/or f0), inferred from the
# executable. The boundary oracle compares these registers after the call (difftest/fakes.rs):
# all of `v0`, or its low half for `v0:32`.
# A register is a result when
# - a direct caller reads it: some path from the call reaches an instruction that reads the register
#   before one that writes it, the next call or the caller's end; or
# - a direct caller hands it on as its own result (it returns right after, or ends in a jump to the
#   function), and the register is a result of that caller; or
# - the function writes it, the value reaches the return, and nothing in the function reads it
#   (a getter that is only called through a method table); or
# - INDIRECT says so.
# Two groups are missed: a function that is called only through a pointer and hands on the result of
# a call, unless INDIRECT has it, and a result that a caller reads only after another call.
import os, sys
sys.argv = [sys.argv[0], sys.argv[1], os.devnull]  # argreads as a library: no queries
import argreads
from argreads import always_taken, branch_likely, call, complete_merge, fpr, functions, is_branch, jump, regs, target, word

RESULTS = {'v0': 2, 'f0': fpr(0)}
# Functions without a result in v0 that leave a value there which nothing reads.
NO_RESULT = {
    0x0010b250,  # ComputerActorRider_ThinkSpin: the -1 of a comparison
    0x002f5d30,  # WorldLightMan_LightContribution: a loop test; its result is f0
    0x00369cf8,  # GraphicsMan_DrawIndexedTriangles: a loop test
    0x0038c590,  # PS2BezierMan_DebugDrawGrid: a loop test
    0x00418790,  # abort: does not return
    0x00425320,  # libkernl_SioPutc: the last status read; its callers ignore it
}
# Functions whose port returns the low half of v0 alone.
LOW_HALF = {
    0x0041e9e0,  # strtol: a 64-bit long, which its three callers use as an int
}
# Functions called only through a pointer that hand on the result of a call: who reads it.
INDIRECT = {
    # cFEStateCharSelect_HandleInput (1802a0: slot +0x124) and cFEStateCharEquip_HandleInput
    'f0': [0x001802a0, 0x001802c0, 0x001802e0],  # FEUIInput_GetCamZoom, _GetCamPan, _GetCamRotate
    'v0': [
        # Slots whose callers read the result: App_RunModuleLoop (31700c), SndBank_SetMemory (28b5ec),
        # cPS2MemCard_MarkSlotsWithoutSpace (2c62c0), cFELoadScreen_Render (233a20),
        # PS2GraphicsMan_WaitForRenderIdle (369c9c)
        0x00232cf8, 0x0028bf10, 0x002c5338, 0x00395f60, 0x00395f80,
        # FEUIInput_IsStart .. _IsCamRotate: the HandleInput methods of the menu states
        *range(0x0017fe80, 0x001802a0, 0x20),
        # cFEStateRewardGallery_IsItemOwned: cFEStateRewardGallery_UpdateItemInfo (slot +0x12c)
        0x001d05f0,
        # The six galleries' item textures: cFEStateRewardGallery_UpdateSelection (+0xd4, +0xdc)
        0x001d11a8, 0x001d1340, 0x001d14d8, 0x001d1670, 0x001d1808, 0x001d1a60,
        # Orders of a sort: Rider_AddBoltNamesToLoadList, LobbyMan_CreateLists (users, rooms)
        0x0011b678, 0x00259398, 0x002593b8,
        # The steps SLogin_InitStepFuncs installs: SLogin_StepUpdate, SLogin_StepPoll
        0x003f73a8, 0x003f73f0, 0x003f7438, 0x003f7478, 0x003f7528, 0x003f75d8, 0x003f7658, 0x003f76d8,
    ],
}

def jump_table(pc, start, end):
    """The targets of the `jr` at `pc`: the table that the lui and lw (and addiu) before it address."""
    low, add = None, 0
    for a in range(pc - 4, max(pc - 48, start), -4):
        w = word(a)
        op, imm = w >> 26, ((w & 0xffff) ^ 0x8000) - 0x8000
        if op == 0x23 and low is None: low = imm
        elif op == 9 and low is not None and (w >> 21) & 31 == (w >> 16) & 31: add += imm
        elif op == 0xf and low is not None:
            entry = ((w & 0xffff) << 16) + low + add
            while (t := word(entry)) is not None and start <= t < end:
                yield t
                entry += 4
            return

def follow(starts, r, start, end):
    """Where the value of `r` goes from `starts`: (some instruction reads it, it reaches a return)."""
    pending, seen, returned = list(starts), set(), False
    while pending:
        pc = pending.pop()
        if pc in seen or not start <= pc < end: continue
        seen.add(pc)
        w = word(pc)
        if complete_merge(w, word(pc + 4), r): continue
        rd, wr = regs(w)
        if r in rd: return True, returned
        jr = w >> 26 == 0 and w & 63 == 8
        if not (call(w) or w >> 26 == 2 or is_branch(w) or jr):
            if r not in wr: pending.append(pc + 4)
            continue
        if is_branch(w) and branch_likely(w) and not always_taken(w): pending.append(pc + 8)
        rd, wr = regs(word(pc + 4))
        if r in rd: return True, returned
        if r in wr or call(w): continue
        if jr:
            pending.extend(jump_table(pc, start, end))
            returned |= (w >> 21) & 31 == 31
        elif w >> 26 == 2: pending.append(jump(pc, w))
        else:
            pending.append(target(pc, w))
            if not (always_taken(w) or branch_likely(w)): pending.append(pc + 8)
    return False, returned

def after(pc):
    """Where control goes from the instruction at `pc`, or None for the delay slot of a return."""
    w = word(pc - 4)
    if w >> 26 == 0 and w & 63 == 8: return None if (w >> 21) & 31 == 31 else []
    if is_branch(w): return [target(pc - 4, w)] + ([] if always_taken(w) or branch_likely(w) else [pc + 4])
    if w >> 26 == 2: return [jump(pc - 4, w)]
    return [] if call(w) else [pc + 4]

def leaves(r, start, end):
    """Whether the function writes `r` for its caller alone."""
    for pc in range(start, end, 4):
        w = word(pc)
        if call(w) or r not in regs(w)[1]: continue
        nexts = after(pc)
        if nexts is None or follow(nexts, r, start, end) == (False, True): return True
    return False

def direct_calls(bounds):
    """Per callee: (caller, pc, whether it is a jump that ends the caller)."""
    sites = {}
    for start, end in bounds.items():
        for pc in range(start, end, 4):
            w = word(pc)
            if w >> 26 not in (2, 3) or (to := jump(pc, w)) not in bounds: continue
            if w >> 26 == 2 and start <= to < end: continue
            sites.setdefault(to, []).append((start, pc, w >> 26 == 2))
    return sites

def main():
    bounds, _ = functions()
    sites = direct_calls(bounds)
    found = {n: {a for a, end in bounds.items() if leaves(r, a, end)} | set(INDIRECT[n]) for n, r in RESULTS.items()}
    for n, r in RESULTS.items():
        handed_on = {}  # caller: the functions whose result it returns
        for callee, calls in sites.items():
            for caller, pc, tail in calls:
                read, returned = (False, True) if tail else follow([pc + 8], r, caller, bounds[caller])
                if read: found[n].add(callee)
                if returned: handed_on.setdefault(caller, set()).add(callee)
        pending = list(found[n])
        while pending:
            new = handed_on.get(pending.pop(), set()) - found[n]
            found[n] |= new
            pending.extend(new)
    found['v0'] -= NO_RESULT
    print('# Functions that return a result. Generated by tools/resultreads.py.')
    for address in sorted(found['v0'] | found['f0']):
        registers = ','.join(n for n in RESULTS if address in found[n])
        if address in LOW_HALF: registers = registers.replace('v0', 'v0:32')
        print(f'{address:08x}\t{registers}')

if __name__ == '__main__': main()
