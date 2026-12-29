# Guest-stack writer brief (#408)

Typed functions still keep data on the guest stack: per-file scratch helpers (`framed`,
`with_stack`, `with_frame`, `scratch`, ...) that lower `sp` and hand the closure an address,
`Frame::open`, and hand-written `c.g[SP][0] = ...`. This pass leaves the guest stack only where a
callee needs guest memory, through one helper, and makes everything else Rust.

Read `docs/porting/native-brief.md` first (writer rules, boundary tests); this brief adds the
rules of this pass. The inventory is `python3 tools/guest_stack.py` (`--tsv` for one row per
site); your list is a slice of it: every function of your files that moves `sp` (`open`) or
calls a scratch helper (`use`), and the helper copies (`helper`).

## The rules

For every function on your list, look at what the guest memory below `sp` is used for:

1. **A frame nothing reads** (the closure ignores its address, or the memory only saved `ra`,
   callee-saved registers or values the function reads back itself): delete it. The body runs
   directly.
2. **A buffer only this function uses** (no callee receives its address, or an address inside
   it): a Rust local (an array, a struct, a tuple, a `[u8; N]` for text). Its guest reads and
   writes become plain Rust.
3. **A buffer whose address a callee receives** (an argument of `gcall`, `gvcall`, `call_ptr`,
   `call_full`, an address bridge, or a typed function that takes a guest address), or stack
   arguments (the ninth argument and later, at the callee's `sp + 0`): keep it as guest memory,
   through `ssx3_game_base::scratch::lend(c, bytes, |c, at| ...)`, the only way. `lend` lowers
   `sp` by `bytes` (16-byte aligned) for the time of the closure, gives the address, and puts
   `sp` back whatever the closure returns. Lend only what the callee reads, fills or keeps the
   address of; keep the rest of the function's values in Rust. When a callee fills the buffer
   and the function reads the result, read it once into a Rust value right after the call.
   Stack arguments go at `at + 0` (lend at least 0x10 bytes) with the buffers after them.
4. **Delete the file's own scratch helpers** once nothing uses them. After your pass no
   function in your files writes `c.g[SP][0]` or calls `Frame::open`; `lend` is the only
   remaining guest-stack user. A helper that only forwards to `lend` is not allowed either: call
   `lend` directly.
5. **Do not change anything else.** Calls stay as they are (a `gcall` by address stays a
   `gcall`: the boundary test's call log must match the old body's), RAM writes outside the
   stack stay, results stay. Cycle charges (`c.cycles += ...`) belong to another pass (#409):
   leave them as they are. Do not change fixtures unless a test needs it.

## What the tests see

The boundary test ignores RAM in the stack window below the fixture's `sp`, records pointers into
it as one token, and does not compare `sp`. So deleting a frame, turning a buffer into a Rust
local or lending a buffer at a different offset changes no outcome. Fixtures that write a value
into the old frame for a callee to read (a stack argument, a pre-filled buffer) must now write it
where the typed side lends it, or the typed side writes it itself. A test that drives a function
which reads `sp` itself (a slot adapter reading its ninth argument at `sp + 0`) keeps that read.

## Lessons from the first waves

- **The inventory is incomplete.** `tools/guest_stack.py` misses functions that read `sp`
  without moving it and helpers that move it through `abi::set_word(c, SP, ..)`. Before you
  delete a helper, grep your files for every user and convert them all, listed or not.
- **Harnesses that compare raw words.** Some crate-local harnesses or fixtures log `sp`, `v0` or
  argument registers raw into compared RAM. Make them record a value inside the stack window as
  one token (`difftest::vectors::value_or_stack(v, &STACK)` with the fixture's stack window, as
  `fakes::boundary` does) and not compare `sp` after an unwind (`lend` puts it back, the old body
  left its frame open). Do this only in files you own; name any other in your report.
- **Loops that resume at a head.** A body that left a frame open so it could be resumed at a loop
  head after an unwinding event becomes a plain Rust loop; the adapter accepts only the entry
  `pc` and sends any other to `jump_out` or halts with a message.
- **Stack copies of vtables** (gcc's ctor/dtor building an object on the stack whose address
  stays in an object's vtable word) keep the old frame size and offsets inside one `lend`.
- **Addresses that escape.** A callee that stores a lent address in guest RAM outside the stack
  (an object word, a list, a pointer table) needs the old frame size and offsets, so the address
  stays the same. Never lend less than the callee may write: check the record's real size.
- **Stack bytes nobody writes.** The boundary harness ignores only `sp-0x1000..sp`: a buffer
  deeper than that is compared RAM, so frames over 0x1000 keep their address. It fills
  `SP-0x100..SP` with random bytes, so when a fake callee writes nothing, both sides read
  whatever is there: a buffer moved into or out of that range reads different bytes. A fake that
  copies unwritten bytes (padding, tails) into compared RAM must zero or mask them.
- **C++ throws and longjmps** set `sp` themselves; `lend` would overwrite it. Frames that a
  throw's landing pads run in stay on their own frame (`eh.rs`).
- **Imports.** Move imports only the tests use (`sx`, `SP`) into the test module: an unused
  import fails the build.

## Report

Per file: the functions converted and which rule each got (1, 2 or 3), the helper copies
deleted, any function left on the guest stack and why (with the callee that needs it), fixtures
changed, and anything uncertain. Do not run cargo; the orchestrator builds and tests.
