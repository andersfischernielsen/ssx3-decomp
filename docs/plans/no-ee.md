# Running without `generated/ee` ✅

The default build and a full run (boot, menus, race replay) use only hand-written crates.
`generated/ee` (the recompiled game, never committed) is needed only by the optional
`ee-reference` feature for the differential tests.

- Every function has a registered port (13,305 installed; 0x3fd810 is the game's import table,
  not code). Production code runs no generated body (`tools/prod_generated.py --check`).
- `crates/ssx3-ee` is committed: its build script emits a skeleton from
  `generated/ee-symbols.tsv` with the generated crates' API (slots, wrappers, `FUNCTIONS`,
  `set_override`) and bodies that panic. A build against it that reproduces the gate's RAM is the
  proof that no generated body runs. `ee-reference` compiles the real `generated/ee` instead.
- The race replay and the nine `SSX3_EVENT` runs finish on the skeleton build.

What is left of the generated code is its role as the oracle of the differential tests; its
future is decided in `roadmap.md` ("Delete the generated code").
