#!/usr/bin/env python3
# argreads.py ELF AUDIT (e.g. orig/SLUS_207.72 and the file SSX3_DIFF_ARGS_AUDIT wrote): for each (target, register) of the dropped-argument audit, does the
# callee read that register before writing it? Linear scan of the callee from its entry (both
# branch paths are followed up to a depth), descending into direct `jal` callees while the
# register is still live. Prints "target reg READ|no|?".
import struct, sys
elf = open(sys.argv[1], 'rb').read()
e_phoff = struct.unpack_from('<I', elf, 28)[0]; e_phnum = struct.unpack_from('<H', elf, 44)[0]
segs = []
for i in range(e_phnum):
    t, off, va, pa, fsz, msz = struct.unpack_from('<6I', elf, e_phoff + 32 * i)[:6]
    if t == 1: segs.append((va, off, fsz))
def word(a):
    for va, off, fsz in segs:
        if va <= a < va + fsz: return struct.unpack_from('<I', elf, off + a - va)[0]
    return None
def regs(w):
    """(reads, writes) register sets of one instruction (enough for argument liveness)."""
    op = w >> 26; rs = (w >> 21) & 31; rt = (w >> 16) & 31; rd = (w >> 11) & 31; fn = w & 63
    if w == 0: return set(), set()
    if op == 0:  # SPECIAL
        if fn in (8, 9): return {rs}, ({rd} if fn == 9 else set())  # jr, jalr
        if fn in (0, 2, 3): return {rt}, {rd}                         # shifts by sa
        if fn in (0x10, 0x12): return set(), {rd}                     # mfhi/mflo
        if fn in (0x11, 0x13): return {rs}, set()
        if fn in (0x18, 0x19): return {rs, rt}, {rd}                  # R5900 mult writes rd
        if fn in (0x1a, 0x1b): return {rs, rt}, set()                  # div
        if fn == 0xc or fn == 0xd: return set(), set()               # syscall/break
        return {rs, rt}, {rd}
    if op == 1: return {rs}, set()                                    # REGIMM branches
    if op in (2,): return set(), set()
    if op == 3: return set(), {31}
    if op in (4, 5, 0x14, 0x15): return {rs, rt}, set()
    if op in (6, 7, 0x16, 0x17): return {rs}, set()
    if 8 <= op <= 0xf or op in (0x18, 0x19): return ({rs} if op != 0xf else set()), {rt}
    if op == 0x1c:  # MMI
        return {rs, rt}, {rd}
    if op in (0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x1a, 0x1b, 0x1e, 0x37): return {rs}, {rt}  # loads
    if op in (0x28, 0x29, 0x2a, 0x2b, 0x2c, 0x2d, 0x2e, 0x3f, 0x1f): return {rs, rt}, set()  # stores
    if op in (0x31, 0x35, 0x36): return {rs}, set()                  # lwc1/ldc1/lqc2
    if op in (0x39, 0x3d, 0x3e): return {rs}, set()                  # swc1/sdc1/sqc2
    if op == 0x11:  # COP1
        if rs in (0, 4): return ({rt} if rs == 4 else set()), ({rt} if rs == 0 else set())
        if rs in (2, 6): return ({rt} if rs == 6 else set()), ({rt} if rs == 2 else set())
        return set(), set()
    if op == 0x12:  # COP2
        if rs in (1, 2, 5, 6): return ({rt} if rs in (5, 6) else set()), ({rt} if rs in (1, 2) else set())
        return set(), set()
    return set(), set()
def is_branch(w):
    op = w >> 26; rs = (w >> 21) & 31
    return op in (1, 4, 5, 6, 7, 0x14, 0x15, 0x16, 0x17) or (op in (0x11, 0x12) and rs == 8)
def target(a, w): return (a + 4 + (((w & 0xffff) ^ 0x8000) - 0x8000) * 4) & 0xffffffff
def effects(a, r, depth=0, seen=None):
    """Return (read verdict, whether the input can survive a return)."""
    seen = seen if seen is not None else set()
    if (a, r) in seen or depth > 6: return '?', True
    seen.add((a, r))
    pc = a
    answer = 'no'
    returns_live = False
    for _ in range(400):
        w = word(pc)
        if w is None: return '?', True
        rd_, wr = regs(w)
        op = w >> 26; fn = w & 63
        if op == 0 and fn == 8:  # jr: delay slot then leave (return or tail jump)
            d = word(pc + 4) or 0; dr, dw = regs(d)
            if r in rd_ or r in dr: return 'READ', False
            if r in dw: return answer, returns_live
            if ((w >> 21) & 31) == 31: return answer, True
            return '?', True  # tail jump through a register
        if r in rd_: return 'READ', False
        if op == 3 or (op == 0 and fn == 9):  # call: delay slot, then the callee
            d = word(pc + 4) or 0; dr, dw = regs(d)
            if r in dr: return 'READ', False
            if r in wr or r in dw: return answer, returns_live
            if op == 3:
                t = (pc & 0xf0000000) | ((w & 0x3ffffff) << 2)
                x, survives = effects(t, r, depth + 1, set(seen))
            else:
                x, survives = '?', True
            if x == 'READ': return 'READ', False
            if x == '?': answer = '?'
            if not survives: return answer, returns_live
            # Caller-saved is an ABI permission, not proof the callee wrote it.
            pc += 8; continue
        if op == 2:  # j
            d = word(pc + 4) or 0; dr, dw = regs(d)
            if r in dr: return 'READ', False
            if r in dw: return answer, returns_live
            pc = (pc & 0xf0000000) | ((w & 0x3ffffff) << 2); continue
        if is_branch(w):
            d = word(pc + 4) or 0; dr, dw = regs(d)
            likely = op in (0x14, 0x15, 0x16, 0x17) or (op == 1 and ((w >> 16) & 31) in (2, 3)) or (op in (0x11, 0x12) and ((w >> 16) & 2) != 0)
            if r in dr: return 'READ', False
            t = target(pc, w)
            x, survives = effects(t, r, depth + 1, set(seen)) if r not in dw else ('no', False)
            if x == 'READ': return 'READ', False
            if x == '?': answer = '?'
            returns_live |= survives
            if r in dw and not likely: return answer, returns_live
            pc += 8; continue
        if r in wr: return answer, returns_live
        pc += 4
    return '?', True
def reads(a, r):
    return effects(a, r)[0]
names = {'a0': 4, 'a1': 5, 'a2': 6, 'a3': 7, 't0': 8, 't1': 9, 't2': 10, 't3': 11}
pairs = set()
for l in open(sys.argv[2]):
    p = l.split()
    if len(p) >= 2: pairs.add((p[0], p[1]))
for t, reg in sorted(pairs):
    r = names.get(reg)
    if r is None: continue
    res = reads(int(t, 16), r)
    print(t, reg, res)
