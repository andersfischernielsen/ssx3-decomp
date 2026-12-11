#!/usr/bin/env python3
"""mkarea.py CLUSTER AREA "DESC" BUDGET: start a typed area crate (the native loop, AGENTS.md).

Creates crates/ssx3-game-AREA (Cargo.toml copied from ssx3-game-path, lib.rs, one placeholder
module per unit file of crates/ssx3-game/src/game/AREA that has OVERRIDES), registers it in the
workspace, in ssx3-game's dependencies and features and in its typed() list, and writes the
writer lists target/gate/native/CLUSTER/list-CLUSTER-AREA-UNIT-K.txt, cut by MIPS byte budget
(a function over the budget gets a list of its own). Lists after the first of a unit are meant
for modules UNIT_K.rs: add those placeholders and give each module its own test gate word and
magic (see target/gate/native/<cluster>/gates.tsv of earlier clusters).

Skips addresses already installed by native crates/tables, including named u32 constants.
List columns: address, name, old Rust fn, old Rust file, MIPS bytes.
"""
import glob, os, re, sys
from prune_native import installed_typed_addresses

cl, area, desc, budget = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])
cr = f'crates/ssx3-game-{area}'
os.makedirs(f'target/gate/native/{cl}', exist_ok=True)
size = {}
for l in open('generated/ee-symbols.tsv'):
    if l.startswith('#'):
        continue
    p = l.split('\t')
    size[int(p[1], 16)] = int(p[2], 16) - int(p[1], 16)
units = []
installed = installed_typed_addresses()
skipped = 0
for src in sorted(glob.glob(f'crates/ssx3-game/src/game/{area}/**/*.rs', recursive=True)):
    u = os.path.basename(src)[:-3]
    if u == 'mod':
        continue
    s = open(src).read()
    i = s.find('pub const OVERRIDES')
    if i < 0:
        continue
    ents = re.findall(r'\(\s*(0x[0-9a-f_]+),\s*(\w+),\s*"(\w+)",?\s*\)', s[i:s.index('];', i)])
    remaining = [entry for entry in ents
                 if int(entry[0].replace('_', ''), 16) not in installed]
    skipped += len(ents) - len(remaining)
    ents = remaining
    if ents:
        units.append((u, src, ents))
print('already native:', skipped)
if not units:
    sys.exit(f'no untyped overrides remain in {area}')
os.makedirs(cr + '/src', exist_ok=True)
t = open('crates/ssx3-game-path/Cargo.toml').read().replace('ssx3-game-path', f'ssx3-game-{area}')
t = re.sub(r'description = ".*"', f'description = "SSX 3\'s {desc} as typed native Rust."', t)
open(cr + '/Cargo.toml', 'w').write(t)
mods = ''.join(f'pub mod {u};\n' for u, _, _ in units)
tys = ', '.join(f'{u}::TYPED' for u, _, _ in units)
open(cr + '/src/lib.rs', 'w').write(f'''//! # ssx3-game-{area}
//!
//! SSX 3's {desc} as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{{abi, call, events, guest, ps2f}};

use ssx3_ee_rt::funcs::GuestFn;

{mods}
/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {{
    [{tys}].concat()
}}
''')
total = 0
for u, src, ents in units:
    open(cr + f'/src/{u}.rs', 'w').write(f'''//! `{u}` ({desc}).
//! Placeholder: the writer replaces this file.

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
''')
    lists, cur, cb = [], [], 0
    for a, fn, name in ents:
        ad = int(a.replace('_', ''), 16)
        b = size.get(ad, 0)
        if cur and cb + b > budget:
            lists.append(cur)
            cur, cb = [], 0
        cur.append((ad, name, fn, b))
        cb += b
    if cur:
        lists.append(cur)
    for k, l in enumerate(lists, 1):
        with open(f'target/gate/native/{cl}/list-{cl}-{area}-{u}-{k}.txt', 'w') as f:
            for ad, name, fn, b in l:
                f.write(f'0x{ad:08x}\t{name}\t{fn}\t{src}\t{b}\n')
    ub = sum(size.get(int(a.replace('_', ''), 16), 0) for a, _, _ in ents)
    total += ub
    print(area, u, len(ents), 'bytes', ub, 'lists', len(lists))
print('total bytes', total)
w = open('Cargo.toml').read()
w = w.replace('    "crates/ssx3-game-path",\n', f'    "crates/ssx3-game-path",\n    "crates/ssx3-game-{area}",\n', 1)
open('Cargo.toml', 'w').write(w)
g = open('crates/ssx3-game/Cargo.toml').read()
g = g.replace('ssx3-game-path = { path = "../ssx3-game-path" }\n',
              f'ssx3-game-path = {{ path = "../ssx3-game-path" }}\nssx3-game-{area} = {{ path = "../ssx3-game-{area}" }}\n', 1)
g = g.replace('"ssx3-game-path/ee-reference"', f'"ssx3-game-path/ee-reference", "ssx3-game-{area}/ee-reference"', 1)
open('crates/ssx3-game/Cargo.toml', 'w').write(g)
lib = open('crates/ssx3-game/src/lib.rs').read()
lib = lib.replace('    v.extend(ssx3_game_path::typed());\n',
                  f'    v.extend(ssx3_game_path::typed());\n    v.extend(ssx3_game_{area}::typed());\n', 1)
open('crates/ssx3-game/src/lib.rs', 'w').write(lib)
