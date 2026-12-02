# Known limitations (2026-10-22)

## Game

- **Light glows and flares draw through geometry** in places (sun glare,
  point-light glows): [`flare-occlusion.md`](flare-occlusion.md). Required
  before the project is called done.
- **Online** reaches the network configuration screen; there is no network.
- **`SSX3_HOST_CLOCK=1`** (game time follows the host when it falls behind)
  can stall the game on a host that stays behind; off by default and
  superseded by the window's catch-up (`SSX3_CATCHUP`,
  `docs/plans/configurable-tick-rate.md`).
- Paths never scripted are covered only by the hand-written functions'
  differential tests and random menu input
  (`tools/scenarios.py`; the phase-1 coverage log is
  [`../archive/coverage.md`](../archive/coverage.md)).

## Runtime

- **Still a PS2-shaped runtime around the game code:** guest RAM, the EE
  kernel's semaphore and thread records (the threads themselves are async jobs), DMAC/INTC/timer and
  GS register state, VU0 macro ops, PS2 float semantics. Plan to reduce it:
  [`../plans/single-loop.md`](../plans/single-loop.md), [`../plans/roadmap.md`](../plans/roadmap.md).
- **The frame build replays the captured draws through a VIF model** into
  VU memory images for the native VU programs (~10% of the game thread).
- **Movies** match the emulated path byte for byte except +-1-2 in a few
  bidirectional macroblocks with a diagonal backward vector (the native
  decoder follows the MPEG-2 standard there).
- **The browser build** reads the latest depth for the light queries (no
  render thread to wait for), so it is not replay-deterministic there.

## Hand-written code

- Every EE function has a hand-written port (`plans/no-ee.md`). Most are register-level
  translations: they keep the generated code's registers, cycles and guest-RAM state, and call
  the kernel the way the PS2 code did. Removing that is `plans/roadmap.md` ("What is PS2-shaped
  today") and `plans/single-loop.md`.
