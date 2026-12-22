#!/usr/bin/env python3
# argreads.py ELF AUDIT (or - for stdin). Stdout: target register READ|SAVE|no|?.
# For extended audit rows, stderr: target register old-ra caller callee check|skip, and for a
# check its status in docs/porting/late-args.tsv (or NEW) and the tests that made the call.
# Review every READ. For SAVE and ?, use the old caller to prioritize likely arguments.
# A pair printed as no had nothing selected for review. The callee may still read the register.
# A SAVE is still a potential argument. Inspect the format or other vararg consumer.
from functools import lru_cache
from bisect import bisect_right
from pathlib import Path
import re, struct, sys

# Cache sizes affect speed only. The callee walk is bounded by depth and steps.
MAX_DEPTH, MAX_STEPS = 6, 400
FIXTURE_TARGETS = {0x200ac0, 0x20a4e0}
PROLOGUE_BYTES, ARG_BYTES = 128, 8
T_REGS = range(8, 12)

elf = open(sys.argv[1], 'rb').read()
e_phoff = struct.unpack_from('<I', elf, 28)[0]; e_phnum = struct.unpack_from('<H', elf, 44)[0]
segs = []
for i in range(e_phnum):
    t, off, va, pa, fsz, msz = struct.unpack_from('<6I', elf, e_phoff + 32 * i)[:6]
    if t == 1: segs.append((va, off, fsz))
@lru_cache(maxsize=65536)
def word(a):
    for va, off, fsz in segs:
        if va <= a < va + fsz: return struct.unpack_from('<I', elf, off + a - va)[0]
    return None
# Keep FPRs distinct from the integer base and transfer registers.
def fpr(n): return 32 + n

@lru_cache(maxsize=16384)
def regs(w):
    """(reads, writes) register sets of one instruction (enough for argument liveness)."""
    op = w >> 26; rs = (w >> 21) & 31; rt = (w >> 16) & 31; rd = (w >> 11) & 31; fn = w & 63
    if w == 0: return set(), set()
    if op == 0:  # SPECIAL
        if fn in (10, 11): return {rs, rt}, set()                 # movz/movn may preserve rd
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
    if op in (0x1a, 0x1b, 0x22, 0x26): return {rs, rt}, set()       # merge with old rt
    if op in (0x20, 0x21, 0x23, 0x24, 0x25, 0x27, 0x1e, 0x37): return {rs}, {rt}  # loads
    if op in (0x28, 0x29, 0x2a, 0x2b, 0x2c, 0x2d, 0x2e, 0x3f, 0x1f): return {rs, rt}, set()  # stores
    if op == 0x31: return {rs}, {fpr(rt)}                            # lwc1
    if op == 0x39: return {rs, fpr(rt)}, set()                       # swc1
    if op in (0x35, 0x36, 0x3d, 0x3e): return {rs}, set()
    if op == 0x11:  # COP1
        fs, ft, fd = fpr(rd), fpr(rt), fpr((w >> 6) & 31)
        if rs == 0: return {fs}, {rt}                                # mfc1
        if rs == 4: return {rt}, {fs}                                # mtc1
        # EE operands follow ssx3-recomp/src/eegen.rs lower_cop1.
        if rs == 0x14 and fn == 0x20: return {fs}, {fd}              # cvt.s.w
        if rs == 0x10:
            if fn == 4: return {ft}, {fd}                            # sqrt.s
            if fn in (5, 6, 7, 0x24): return {fs}, {fd}              # abs/mov/neg/cvt.w
            if fn in (0, 1, 2, 3, 0x16, 0x1c, 0x1d, 0x28, 0x29):
                return {fs, ft}, {fd}
            if fn in (0x18, 0x19, 0x1a, 0x1e, 0x1f, 0x32, 0x34, 0x36):
                return {fs, ft}, set()                               # accumulator or compare
        if rs in (2, 6): return ({rt} if rs == 6 else set()), ({rt} if rs == 2 else set())
        return set(), set()
    if op == 0x12:  # COP2
        if rs in (1, 2, 5, 6): return ({rt} if rs in (5, 6) else set()), ({rt} if rs in (1, 2) else set())
        return set(), set()
    return set(), set()
def is_branch(w):
    op = w >> 26; rs = (w >> 21) & 31
    if op == 1: return (w >> 16) & 31 in (0, 1, 2, 3, 16, 17, 18, 19)
    return op in (4, 5, 6, 7, 0x14, 0x15, 0x16, 0x17) or (op in (0x11, 0x12) and rs == 8)
def target(a, w): return (a + 4 + (((w & 0xffff) ^ 0x8000) - 0x8000) * 4) & 0xffffffff
def complete_merge(w, other, r):
    # An adjacent complementary pair with unchanged base covers every
    # byte (cpu.rs lwl/lwr and ldl/ldr). Never look past a delay slot.
    op = w >> 26
    if op not in (0x1a, 0x22) or (w >> 16) & 31 != r or (w >> 21) & 31 == r:
        return False
    right, delta = (0x1b, 7) if op == 0x1a else (0x26, 3)
    offset = ((w & 0xffff) ^ 0x8000) - 0x8000
    if other is None or other >> 26 != right or (w ^ other) & 0x03ff0000: return False
    return offset - delta == ((other & 0xffff) ^ 0x8000) - 0x8000

# Many paths rejoin with the same live register. Cache at equal depth so
# every path keeps its own remaining budget. Cycles hit the unknown cutoff.
@lru_cache(maxsize=65536)
def effects(a, r, depth=0):
    """Return (read verdict, whether the input can survive a return)."""
    if depth > MAX_DEPTH: return '?', True
    pc = a
    answer = 'no'
    returns_live = False
    for _ in range(MAX_STEPS):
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
        if r in rd_:
            if complete_merge(w, word(pc + 4), r): return answer, returns_live
            return 'READ', False
        if call(w):  # call: delay slot, then the callee
            d = word(pc + 4) or 0; dr, dw = regs(d)
            if r in dr: return 'READ', False
            if r in wr or r in dw: return answer, returns_live
            if op == 3:
                t = jump(pc, w)
                x, survives = callee_effects(t, r, depth + 1)
            else:
                x, survives = '?', True
            if x in ('READ', 'SAVE'): return x, False
            if x == '?': answer = '?'
            if not survives: return answer, returns_live
            # Caller-saved is an ABI permission, not proof the callee wrote it.
            pc += 8; continue
        if op == 2:  # j
            d = word(pc + 4) or 0; dr, dw = regs(d)
            if r in dr: return 'READ', False
            if r in dw: return answer, returns_live
            pc = jump(pc, w); continue
        if is_branch(w):
            d = word(pc + 4) or 0; dr, dw = regs(d)
            if r in dr: return 'READ', False
            t = target(pc, w)
            x, survives = effects(t, r, depth + 1) if r not in dw else ('no', False)
            if x in ('READ', 'SAVE'): return x, False
            if x == '?': answer = '?'
            returns_live |= survives
            if always_taken(w) or (r in dw and not branch_likely(w)): return answer, returns_live
            pc += 8; continue
        if r in wr: return answer, returns_live
        pc += 4
    return '?', True
def call(w):
    return w >> 26 == 3 or (w >> 26 == 0 and w & 63 == 9)

def jump(pc, w):
    return ((pc + 4) & 0xf0000000) | ((w & 0x3ffffff) << 2)

def always_taken(w):  # beq/beql rX, rX: the assembler's plain b
    return w >> 26 in (4, 0x14) and (w >> 21) & 31 == (w >> 16) & 31

def branch_likely(w):
    op = w >> 26
    return (op in (0x14, 0x15, 0x16, 0x17)
            or (op == 1 and (w >> 16) & 31 in (2, 3, 18, 19))
            or (op in (0x11, 0x12) and w & (2 << 16)))

@lru_cache(maxsize=1)
def functions():
    # Use the same function ranges as the generated oracle.
    bounds = {}
    path = Path(__file__).resolve().parents[1] / 'generated' / 'ee-symbols.tsv'
    for line in path.read_text().splitlines():
        if line.startswith('#'): continue
        _, lo, hi, *_ = line.split()
        bounds[int(lo, 16)] = int(hi, 16)
    return bounds, sorted(bounds)

def containing(pc):
    bounds, starts = functions()
    i = bisect_right(starts, pc) - 1
    if i >= 0 and pc < bounds[starts[i]]:
        return starts[i]

@lru_cache(maxsize=None)
def caller_flow(entry, r):
    """Possible origins at each call, and whether the body reads its own input."""
    end = functions()[0][entry]
    pending = [(entry, 'INCOMING')]
    seen, sites = set(), {}
    used_input = False

    def step(w, state):
        nonlocal used_input
        rd, wr = regs(w)
        if r in rd and state == 'INCOMING': used_input = True
        if r in wr: return {'SET'}
        states = {'LEFTOVER' if r in rd and state == 'SET' and not is_branch(w) else state}
        # Also propagate a possible new argument on the writing path.
        if ((w >> 26 == 0 and w & 63 in (10, 11) and (w >> 11) & 31 == r)
                or (w >> 26 in (0x1a, 0x1b, 0x22, 0x26) and (w >> 16) & 31 == r)):
            states.add('SET')
        return states

    while pending:
        pc, state = pending.pop()
        if not entry <= pc < end or (pc, state) in seen: continue
        seen.add((pc, state))
        w = word(pc)
        if w is None: continue
        for current in step(w, state):
            op = w >> 26
            if not (call(w) or op == 2 or is_branch(w) or (op == 0 and w & 63 == 8)):
                pending.append((pc + 4, current))
                continue
            equal = (w >> 21) & 31 == (w >> 16) & 31
            taken = not (equal and op in (5, 0x15))
            likely = branch_likely(w)
            after = step(word(pc + 4) or 0, current) if taken or not likely else set()
            if call(w):
                sites.setdefault(pc, set()).update(after)
                pending.append((pc + 8, 'LEFTOVER'))
            elif op == 2:
                pending.extend((jump(pc, w), s) for s in after)
            elif is_branch(w):
                if taken: pending.extend((target(pc, w), s) for s in after)
                if not always_taken(w):
                    pending.extend((pc + 8, s) for s in ({current} if likely else after))
    return sites, used_input

@lru_cache(maxsize=1)
def direct_calls():
    incoming = {}
    for start, end in functions()[0].items():
        for pc in range(start, end, 4):
            w = word(pc)
            if w is not None and w >> 26 == 3:
                incoming.setdefault(jump(pc, w), []).append((start, pc))
    return incoming

@lru_cache(maxsize=None)
def takes_input(entry, r):
    # Require evidence independent of the callee in question.
    return (caller_flow(entry, r)[1] or
            any('SET' in caller_flow(start, r)[0].get(pc, ())
                for start, pc in direct_calls().get(entry, ())))

def origin(ra, callee, r):
    """Classify the old call and flag evidence of an actual argument.
    An indirect fixture can name a real function (see verify_decisions.py).
    A tail call can inherit the return address of an unrelated call.
    """
    pc = ra - 8
    w = word(pc)
    entry = containing(pc)
    if (entry is None or pc % 4 or w is None or not call(w)
            or callee not in functions()[0] or word(pc + 4) is None
            or (w >> 26 == 3 and jump(pc, w) != callee)
            or (w >> 26 == 0 and ((w >> 11) & 31 != 31 or callee in FIXTURE_TARGETS))):
        return '?', False
    states = caller_flow(entry, r)[0].get(pc)
    if not states: return '?', False
    if 'SET' in states: return 'SET', True
    if 'INCOMING' in states: return 'INCOMING', takes_input(entry, r)
    return 'LEFTOVER', False

@lru_cache(maxsize=None)
def saved_args(entry):
    """As in sprintf (00417828), t0..t3 fill the last four doublewords."""
    frame = 0
    saved, touched = set(), set()
    delay = False
    for pc in range(entry, entry + PROLOGUE_BYTES, 4):
        w = word(pc)
        if w is None: break
        op, rs, rt = w >> 26, (w >> 21) & 31, (w >> 16) & 31
        off = ((w & 0xffff) ^ 0x8000) - 0x8000
        if op in (9, 0x19) and rs == rt == 29: frame = -off
        if frame >= len(T_REGS) * ARG_BYTES and rs == 29:
            if (op == 0x3f and rt in T_REGS and rt not in touched
                    and off == frame - ARG_BYTES * (T_REGS.stop - rt)):
                saved.add(rt)
            if op == 0x39 and rt == 14 and off == frame - 8 * ARG_BYTES + 4 and fpr(rt) not in touched:
                saved.add(fpr(rt))
        rd, wr = regs(w)
        touched.update(rd | wr)
        if op == 0 and w & 63 in (10, 11):  # movz/movn may have replaced rd
            touched.add((w >> 11) & 31)
        if delay: break
        delay = call(w) or op == 2 or is_branch(w) or (op == 0 and w & 63 == 8)
    return saved if saved.issuperset(T_REGS) else set()

def callee_effects(a, r, depth=0):
    if r >= 8 and r in saved_args(a): return 'SAVE', False
    return effects(a, r, depth)

names = {'a0': 4, 'a1': 5, 'a2': 6, 'a3': 7, 't0': 8, 't1': 9, 't2': 10, 't3': 11, 'f14': fpr(14), 'f15': fpr(15)}
pairs = {}
# Also accept explicit two-column callee queries. Keep them independent of sites.
queries = set()
row = re.compile(r"(?i)[0-9a-f]{8} (?:t[0-3] (?:[0-9a-f]{1,16} ){2}|f1[45] (?:[0-9a-f]{1,8} ){2})"
                 r"[0-9a-f]{8} [0-9]+ [0-9]+ [^ ]+")
source = sys.stdin if sys.argv[2] == "-" else open(sys.argv[2])
for n, line in enumerate(source, 1):
    p = line.split()
    if not p: continue
    if len(p) < 2 or p[1] not in names:
        sys.exit(f"invalid argument audit row {n}")
    key = p[0], p[1]
    sites = pairs.setdefault(key, {})
    if len(p) == 2 or p[1][0] == 'a':
        queries.add(key)
    elif row.fullmatch(' '.join(p)):
        sites.setdefault(int(p[4], 16), set()).add(p[7])
    else:
        sys.exit(f"invalid extended audit row {n}")

# Decisions already recorded, by (target, register, call PC).
known = {}
ledger = Path(__file__).resolve().parent.parent / 'docs/porting/late-args.tsv'
if ledger.exists():
    for line in ledger.read_text().splitlines()[1:]:
        t, _, lanes, status, pcs, _ = line.split('\t')
        known.update({(int(t, 16), lane, int(pc, 16)): status
                      for lane in lanes.split(',') for pc in pcs.split(',')})

for (t, reg), sites in sorted(pairs.items()):
    a, r = int(t, 16), names[reg]
    verdict, _ = callee_effects(a, r)
    review = (t, reg) in queries
    for ra in sorted(sites):
        kind, supported = origin(ra, a, r)
        check = verdict == 'READ' or (supported and verdict in ('SAVE', '?'))
        action = f"check {known.get((a, reg, ra - 8), 'NEW')} {','.join(sorted(sites[ra]))}" if check else 'skip'
        print(t, reg, f'{ra:08x}', kind, verdict, action, file=sys.stderr)
        review |= check
    # A skipped site proves nothing about the argument, even if the pair says no.
    print(t, reg, verdict if review else 'no')
