//! The game rate lives in `ssx3_game_base::tick` (shared with the area crates); this module
//! re-exports it and keeps the tests that need the game.

#[cfg(test)]
use ssx3_ee_rt::Cpu;
pub use ssx3_game_base::tick::*;

/// `run(hz)` leaves a machine with a rider slew's step and target written.
/// From the same value, one 60 Hz frame of updates must end on the same
/// value at every rate.
#[cfg(test)]
pub fn assert_slew_follows_the_rate(param: u32, run: &dyn Fn(u32) -> Box<Cpu>) {
    for start in [-0.8f32, -0.01, 0.01, 0.8] {
        let got = [60u32, 120, 240].map(|hz| {
            let mut c = run(hz);
            c.bus.write32(param, start.to_bits());
            for _ in 0..hz / 60 {
                crate::game::ai::rider::slew(&mut c, param);
                let moved = c.f[1];
                c.bus.write32(param, moved);
            }
            f32::from_bits(c.bus.read32(param))
        });
        assert!(
            got.iter().all(|v| (v - got[0]).abs() < 2e-6),
            "from {start}: 60/120/240 Hz end on {got:?}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdowns_take_60hz_frames() {
        // A countdown of 30 frames runs out after 30 ticks at 60, 120 at 240.
        for hz in [60u32, 120, 240] {
            let mut c = ssx3_ps2::new_cpu();
            set_for_test(&mut c, hz);
            const A: u32 = 0x0010_0000;
            c.bus.write32(A, 30);
            let mut ticks = 0;
            while c.bus.read32(A) != 0 {
                ticks += 1;
                countdowns60(&mut c, &[A], |c| {
                    let v = c.bus.read32(A);
                    c.bus.write32(A, v - 1);
                    c.pc = c.g[ssx3_ee_rt::cpu::reg::RA][0] as u32;
                });
                assert!(ticks < 1000);
            }
            assert_eq!(ticks, 30 * hz / 60 - (hz / 60 - 1), "{hz} Hz");
        }
    }

    #[test]
    fn per_tick_constants_follow_the_rate() {
        let f = |v: &[(u32, u32)], a: u32| {
            f32::from_bits(v.iter().find(|e| e.0 == a).unwrap().1) as f64
        };
        let v60 = per_tick_values(60);
        // At 60 the executable's values, untouched.
        for &(a, bits, _) in PER_TICK {
            assert_eq!(v60.iter().find(|e| e.0 == a).unwrap().1, bits, "{a:#x}");
        }
        for hz in [120u32, 240] {
            let q = hz as f64 / 60.0;
            let v = per_tick_values(hz);
            // A step: q ticks move as far as one at 60.
            let boost = f(&v, 0x0049_b4fc);
            assert!(
                (boost * q - f(&v60, 0x0049_b4fc)).abs() < 1e-9,
                "{hz}: boost {boost}"
            );
            // A decay: q ticks keep as much as one at 60.
            let k = f(&v, 0x0049_b7d8);
            assert!((k.powf(q) - 0.956).abs() < 1e-6, "{hz}: {k}");
            // A taken share: q ticks at the rescaled share take as much of
            // the gap as one tick at 60 (0.015 of it).
            let share = f(&v, 0x0049_b88c);
            let share60 = f(&v60, 0x0049_b88c);
            let mut x = 1000.0;
            for _ in 0..hz / 60 {
                x += share * (2000.0 - x);
            }
            assert!(
                (x - (1000.0 + share60 * 1000.0)).abs() < 1e-6,
                "{hz}: share {x}"
            );
            // The rumble: q steps of the converted map equal one at 60.
            let (a, b) = (f(&v, 0x0049_b890), f(&v, 0x0049_b894));
            let (a0, b0) = (f(&v60, 0x0049_b890), f(&v60, 0x0049_b894));
            let mut x = 1000.0;
            for _ in 0..hz / 60 {
                x = x * a - b;
            }
            assert!((x - (1000.0 * a0 - b0)).abs() < 1e-2, "{hz}: rumble {x}");
        }
        // The rewrite leaves an entry that does not hold its value alone.
        let mut c = ssx3_ps2::new_cpu();
        for (a, v) in per_tick_values(60) {
            c.bus.write32(a, v);
        }
        c.bus.write32(0x0049_b4fc, 0x1234_5678);
        patch_per_tick(&mut c, 240);
        assert_eq!(c.bus.read32(0x0049_b4fc), 0x1234_5678);
        assert_eq!(
            c.bus.read32(0x0049_b7d8),
            (0.956f64.powf(0.25) as f32).to_bits()
        );
        patch_per_tick(&mut c, 60);
        assert_eq!(c.bus.read32(0x0049_b7d8), 0x3f74_bc6a);
        assert_eq!(c.bus.read32(0x0049_b894), 0x4194_25ed);
    }

    /// The values written offline at boot are rewritten with an online
    /// session's, and back (`on_vblank` repatches when the session flips).
    #[test]
    fn per_tick_constants_follow_the_session() {
        let mut c = ssx3_ps2::new_cpu();
        for (a, v) in per_tick_values(60) {
            c.bus.write32(a, v);
        }
        let holds = |c: &mut Cpu, v: &[(u32, u32)]| v.iter().all(|&(a, b)| c.bus.read32(a) == b);
        patch_per_tick(&mut c, 120);
        let offline = per_tick_values(120);
        let was_offline = holds(&mut c, &offline);
        ssx3_core::session::set(true);
        let online = per_tick_values(120);
        patch_per_tick(&mut c, 120);
        let then_online = holds(&mut c, &online);
        ssx3_core::session::set(false);
        patch_per_tick(&mut c, 120);
        assert!(was_offline && then_online && holds(&mut c, &offline));
    }

    #[test]
    fn step_60_is_the_games_constant() {
        assert_eq!(step_bits(60), (1.0f32 / 60.0).to_bits());
        assert_eq!(f32::from_bits(step_bits(120)), 1.0 / 120.0);
    }

    /// Runs a front end for `secs`: images every `image` s (the display or
    /// the host), returns (updates delivered, VSyncs run).
    fn simulate(
        game_hz: f64,
        image: f64,
        max_vsyncs: u32,
        catch_up: bool,
        secs: f64,
    ) -> (u32, u32) {
        let p = 1.0 / game_hz;
        let mut k = Pacer::default();
        let (mut t, mut updates, mut vsyncs) = (0.0, 0, 0);
        while t < secs {
            let plan = k.plan(t, p, max_vsyncs, catch_up);
            if plan.vsyncs == 0 {
                t += k.wait(t, p).max(1e-4);
                continue;
            }
            updates += plan.vsyncs * plan.updates_per_vsync;
            vsyncs += plan.vsyncs;
            t += image;
        }
        (updates, vsyncs)
    }

    #[test]
    fn pacer_runs_the_game_at_its_rate_whatever_the_display() {
        // 60 Hz game, 60 Hz display; 120 Hz game on 60 Hz (2 VSyncs per
        // image); 60 Hz game on 144 Hz (waits); 240 Hz game on 60 Hz.
        for (game, display) in [
            (60.0, 60.0),
            (120.0, 60.0),
            (60.0, 144.0),
            (240.0, 60.0),
            (144.0, 60.0),
        ] {
            let maxv = (game / display as f64).ceil() as u32;
            let (u, v) = simulate(game, 1.0 / display, maxv, true, 10.0);
            assert!(
                (u as f64 - 10.0 * game).abs() <= 3.0,
                "{game} on {display}: {u} updates"
            );
            // The emulated clock is real time too: one VSync per update.
            assert_eq!(u, v, "{game} on {display}");
        }
    }

    #[test]
    fn pacer_catches_up_on_a_slow_host() {
        // A 40 fps host at 60 Hz: extra updates, game time real.
        let (u, _) = simulate(60.0, 1.0 / 40.0, 1, true, 10.0);
        assert!((u as f64 - 600.0).abs() <= 3.0, "{u}");
        // Without catch-up it slows down (one update per image).
        let (u, _) = simulate(60.0, 1.0 / 40.0, 1, false, 10.0);
        assert!((u as f64 - 400.0).abs() <= 3.0, "{u}");
        // A 10 fps host: capped (the game slows down, no spiral).
        let (u, _) = simulate(60.0, 0.1, 1, true, 10.0);
        assert!(u <= 101 * Pacer::MAX_UPDATES_PER_VSYNC && u < 600, "{u}");
    }

    /// A VSync'd display at `display_hz` with presentation jitter (s, ±):
    /// returns (repeated images, images with extra updates, updates) over
    /// `secs`.
    fn simulate_vsync(
        game_hz: f64,
        display_hz: f64,
        jitter: f64,
        lock: bool,
        secs: f64,
    ) -> (u32, u32, u32) {
        let p = 1.001 / (game_hz.round());
        let d = 1.0 / display_hz;
        let mut k = Pacer::default();
        if lock {
            assert!(k.lock_to_display(game_hz, display_hz));
        }
        let maxv = (game_hz / display_hz - 0.01).ceil().max(1.0) as u32;
        let (mut repeats, mut extra, mut updates) = (0, 0, 0);
        let mut seed = 12345u32;
        let mut i = 0u64;
        while (i as f64) * d < secs {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let j = ((seed >> 8) as f64 / (1u32 << 24) as f64 * 2.0 - 1.0) * jitter;
            let t = i as f64 * d + j;
            let plan = k.plan(t, p, maxv, true);
            if plan.vsyncs == 0 {
                repeats += 1;
                if !lock {
                    // The unlocked front end looks again shortly.
                    let t2 = t + k.wait(t, p).min(0.002);
                    let plan = k.plan(t2, p, maxv, true);
                    updates += plan.vsyncs * plan.updates_per_vsync;
                }
            } else {
                if plan.vsyncs * plan.updates_per_vsync
                    > (game_hz / display_hz).round().max(1.0) as u32
                {
                    extra += 1;
                }
                updates += plan.vsyncs * plan.updates_per_vsync;
            }
            i += 1;
        }
        (repeats, extra, updates)
    }

    #[test]
    fn pacer_locks_to_the_display() {
        // 120 Hz game on a 120 Hz display, 1 ms of jitter, 60 s: about one
        // repeated image per 8.3 s (120 vs 119.88), no extra updates.
        let (r, x, u) = simulate_vsync(120.0, 120.0, 0.001, true, 60.0);
        assert!(r <= 8 && x == 0, "locked: {r} repeats, {x} extra");
        assert!((u as f64 - 60.0 * 120.0 / 1.001).abs() <= 3.0, "{u}");
        // The same with wall-clock rounding stutters while the clocks are in
        // phase.
        let (r, x, _) = simulate_vsync(120.0, 120.0, 0.001, false, 60.0);
        assert!(r + x > 50, "unlocked: {r} repeats, {x} extra");
        // 60 Hz game on 120 Hz: every other image; 240 Hz game on 120 Hz: two
        // updates per image.
        let (r, x, u) = simulate_vsync(60.0, 120.0, 0.001, true, 60.0);
        assert!(x == 0 && (r as f64 - 3600.0).abs() <= 10.0, "{r} {x}");
        assert!((u as f64 - 3600.0 / 1.001).abs() <= 3.0, "{u}");
        let (_, x, u) = simulate_vsync(240.0, 120.0, 0.001, true, 60.0);
        assert!(x == 0, "{x}");
        assert!((u as f64 - 60.0 * 240.0 / 1.001).abs() <= 3.0, "{u}");
        // 120 Hz on 144 Hz does not lock.
        assert!(!Pacer::default().lock_to_display(120.0, 144.0));
        // A display that does not wait for images (a hidden window): the
        // clock paces, no spinning.
        let mut k = Pacer::default();
        k.lock_to_display(120.0, 120.0);
        let p = 1.001 / 120.0;
        let (mut t, mut u, mut shown) = (0.0, 0, 0);
        while t < 10.0 {
            let plan = k.plan(t, p, 1, true);
            if plan.vsyncs > 0 || k.repeat_image() {
                u += plan.vsyncs * plan.updates_per_vsync;
                shown += 1;
                t += 1e-4;
            } else {
                t += k.wait(t, p).clamp(1e-4, 0.002);
            }
        }
        assert!((u as f64 - 1200.0 / 1.001).abs() <= 3.0, "{u}");
        assert!(shown <= 2410, "{shown}");
    }

    #[test]
    fn pacer_jitter_and_pauses() {
        // A host that keeps up with jitter: one update per image.
        let p = 1.0 / 60.0;
        let mut k = Pacer::default();
        let mut t = 0.0;
        for i in 0..600 {
            let plan = k.plan(t, p, 1, true);
            assert_eq!(
                plan,
                Plan {
                    vsyncs: 1,
                    updates_per_vsync: 1
                },
                "image {i}"
            );
            t += p * if i % 2 == 0 { 0.9 } else { 1.1 };
        }
        // A one-second pause is forgotten, not repaid.
        let plan = k.plan(t + 1.0, p, 1, true);
        assert_eq!(plan.updates_per_vsync, 1);
        // One VSync per frame (headless): extra updates when behind.
        let mut k = Pacer::default();
        let mut sum = 0;
        for i in 0..400 {
            sum += k.per_vsync(i as f64 / 40.0, p);
        }
        assert!((sum as f64 - 600.0).abs() <= 3.0, "{sum}");
    }

    #[test]
    fn test_rate_round_trip() {
        let mut c = ssx3_ps2::new_cpu();
        assert_eq!((rate(&mut c), dt(&mut c)), (60, 1.0 / 60.0));
        set_for_test(&mut c, 120);
        assert_eq!((rate(&mut c), dt(&mut c)), (120, 1.0 / 120.0));
        assert_eq!(ticks_from_frames60(&mut c, 30), 60);
    }

    /// The script/animation frame-time entries stay at `1/60`; every other
    /// `1/60` entry of `.lit4` follows the rate.
    #[test]
    fn script_frame_entries_are_not_the_tick_step() {
        let mut c = ssx3_ps2::new_cpu();
        for (i, &e) in NOT_A_STEP.iter().enumerate() {
            assert!((LIT4.0..LIT4.1).contains(&e), "{e:#x} is not in .lit4");
            assert!(!NOT_A_STEP[..i].contains(&e), "{e:#x} is listed twice");
            c.bus.write32(e, STEP_60);
        }
        c.bus.write32(0x0049_b118, STEP_60);
        let pool = collect_pool(&mut c);
        assert!(pool.contains(&0x0049_b118));
        for &e in NOT_A_STEP {
            assert!(!pool.contains(&e), "{e:#x}");
        }
    }

    /// 60 frames per second at any rate, starting on the first update.
    #[test]
    fn frame60_by_count_is_60_per_second() {
        let mut c = ssx3_ps2::new_cpu();
        set_for_test(&mut c, 60);
        for n in 0..60 {
            assert!(frame60_by_count(&mut c, n), "60 Hz update {n}");
        }
        for hz in [120u32, 144, 240] {
            set_for_test(&mut c, hz);
            assert!(frame60_by_count(&mut c, 0), "{hz} Hz: first update");
            let due = (0..hz).filter(|&n| frame60_by_count(&mut c, n)).count();
            assert_eq!(due, 60, "{hz} Hz");
        }
    }

    /// The UI/screen timeline advances one frame per VSync at 60 Hz and one
    /// frame per 60 Hz boundary above it: 60 frames per second at 60, 120,
    /// 144 and 240 Hz, and every VSync at 60.
    #[test]
    fn ui_frames_stay_at_60_per_second() {
        let mut c = ssx3_ps2::new_cpu();
        const APP: u32 = 0x01ff_f000;
        set_for_test(&mut c, 60);
        for t in 1..=60u32 {
            c.bus.write32(APP + APPMAN_VSYNC, t);
            assert!(ui_frame_due(&mut c), "60 Hz VSync {t}");
        }
        for hz in [120u32, 144, 240] {
            set_for_test(&mut c, hz);
            let mut n = 0;
            for t in 1..=hz {
                c.bus.write32(APP + APPMAN_VSYNC, t);
                if ui_frame_due(&mut c) {
                    assert_eq!(vsync_count(&mut c), t);
                    n += 1;
                }
            }
            assert_eq!(n, 60, "{hz} Hz: {n} frames per second");
        }
    }

    /// A 60 Hz frame count in the game's data becomes the same wall-clock
    /// duration in ticks: 300 frames stay 300 at 60 Hz, 600 at 120, 1200 at
    /// 240. It is written only on a rate change, so a live countdown is not
    /// restarted.
    #[test]
    fn frame_count_data_follows_the_rate() {
        let mut c = ssx3_ps2::new_cpu();
        assert_eq!(FRAME_COUNTS, &[(0x004a_17c0, 300)]);
        patch_frame_counts(&mut c, 60);
        assert_eq!(c.bus.read32(0x004a_17c0), 300);
        patch_frame_counts(&mut c, 120);
        assert_eq!(c.bus.read32(0x004a_17c0), 600);
        patch_frame_counts(&mut c, 240);
        assert_eq!(c.bus.read32(0x004a_17c0), 1200);
    }

    #[test]
    fn natural_air_charge_decay_follows_the_rate() {
        use crate::difftest::{fresh, run_generated, DATA, GAME_GP, RA};
        use ssx3_ee_rt::cpu::reg::{A0, GP};
        for initial in [-0.8f32, -0.01, 0.01, 0.8] {
            let mut expected = None;
            for hz in [60, 120, 240] {
                let mut c = fresh();
                set_for_test(&mut c, hz);
                c.g[GP][0] = GAME_GP as u64;
                let sub = DATA;
                let rider = DATA + 0x1000;
                c.bus.write32(sub + 0x14, rider);
                c.bus.write32(0x0049_b9e8, 0x3d08_8889);
                patch_per_tick(&mut c, hz);
                c.g[A0][0] = sub as u64;
                // Zero launch axes take the real entry's no-atan path.
                run_generated(&mut c, ssx3_ee::s00::f_0012f620);
                assert_eq!(c.pc, RA);
                for offset in [0x2a4, 0x2b0] {
                    let param = rider + offset;
                    c.bus.write32(param, initial.to_bits());
                    for _ in 0..hz / 60 {
                        crate::game::ai::rider::slew(&mut c, param);
                        c.bus.write32(param, c.f[1]);
                    }
                    let value = f32::from_bits(c.bus.read32(param));
                    let want = *expected.get_or_insert(value);
                    assert!(
                        (value - want).abs() < 2e-7,
                        "{hz} Hz {offset:x}: {value} vs {want}"
                    );
                }
            }
        }
    }

    #[test]
    fn prewind_carve_return_follows_the_rate() {
        use crate::difftest::{fresh, run_generated, DATA, GAME_GP, RA};
        use ssx3_ee_rt::cpu::reg::{A0, GP};
        for initial in [-0.8f32, -0.01, 0.01, 0.8] {
            let mut expected = None;
            for hz in [60, 120, 240] {
                let mut c = fresh();
                set_for_test(&mut c, hz);
                c.g[GP][0] = GAME_GP as u64;
                let sub = DATA;
                let rider = DATA + 0x1000;
                let anim = DATA + 0x2000;
                c.bus.write32(sub, rider);
                // Centred sticks and an already-playing layer-2 animation
                // take the real directional-animation helper's short path.
                c.bus.write32(rider + 0x784, anim);
                c.bus.write32(anim + 8, 7);
                c.bus.write32(0x0043_d788, 7);
                c.bus.write32(0x0049_b95c, 0x3d08_8889);
                patch_per_tick(&mut c, hz);
                c.g[A0][0] = sub as u64;
                run_generated(&mut c, ssx3_ee::s00::f_0012e980);
                assert_eq!(c.pc, RA);
                let param = rider + 0x1fc;
                c.bus.write32(param, initial.to_bits());
                for _ in 0..hz / 60 {
                    crate::game::ai::rider::slew(&mut c, param);
                    c.bus.write32(param, c.f[1]);
                }
                let value = f32::from_bits(c.bus.read32(param));
                let want = *expected.get_or_insert(value);
                assert!((value - want).abs() < 2e-7, "{hz} Hz: {value} vs {want}");
            }
        }
    }

    /// The start countdown counts 60 Hz frames at any rate, so the HUD's
    /// `(count % 60) * 1/60` digit phase keeps its 1/60.
    #[test]
    fn countdown_digit_phase_is_not_the_tick_step() {
        let mut c = ssx3_ps2::new_cpu();
        for e in [0x0049_db60, 0x0049_b118] {
            c.bus.write32(e, STEP_60);
        }
        let pool = collect_pool(&mut c);
        assert!(pool.contains(&0x0049_b118));
        assert!(!pool.contains(&0x0049_db60));
    }

    /// `AirPredictor_Simulate` (0x113200) forecasts a jump in fixed 1/60
    /// steps and, on contact, takes `hit fraction · steps · 1/60` back off the
    /// predicted air time: both entries stay 1/60 at any rate.
    #[test]
    fn air_predictor_entries_are_not_the_tick_step() {
        let mut c = ssx3_ps2::new_cpu();
        for e in [0x0049_b480, 0x0049_b48c, 0x0049_b118] {
            c.bus.write32(e, STEP_60);
        }
        let pool = collect_pool(&mut c);
        assert!(pool.contains(&0x0049_b118));
        assert!(!pool.contains(&0x0049_b480), "forecast step");
        assert!(!pool.contains(&0x0049_b48c), "contact backtrack");
    }
}
