//! Tests of the installed crouch and brake slews at different tick rates.

mod tests {
    use crate::difftest::{GAME_GP, fresh};
    use ssx3_ee_rt::cpu::reg::{A0, GP};
    use ssx3_game_base::difftest::Portable as _;

    /// `Rider_SetCrouchBrakeTargets`'s (0x113f88) slew steps are per tick: the
    /// approach fractions (`dist · a` for the crouch, `clamp(|Δ|, 0.1, 1) · k`
    /// for the brake between its clamps) become `1 - (1-a)^(60/rate)`, and the
    /// fixed steps (the crouch's floor, the brake at either clamp and the two
    /// "clear the other slew" steps) `x · 60/rate`, so both slews move the
    /// same amount per second at any rate. At 60 the loaded entries are used
    /// unchanged.
    #[test]
    fn set_slew3_and4_targets_follows_the_rate() {
        use crate::tick;
        // The game's entries: crouch fraction, its floor (a·0.1), brake
        // fraction, 0.1.
        const A: u32 = 0x3dcc_cdc2; // 0.100001827
        const FLOOR: u32 = 0x3c23_d7cf; // 0.010000183
        const K: u32 = 0x3d2a_a635; // 0.0416624136
        const TENTH: u32 = 0x3dcc_cccd;
        const MINUS_TENTH: u32 = 0xbdcc_cccd;
        // The crouch (`+0x220`) and brake (`+0x214`) `maxStep` the function
        // writes for a crouch request, a brake request, and the two "clear the
        // other slew" cases.
        let steps =
            |hz: u32, crouch: f32, brake: f32, crouch_cur: f32, brake_cur: f32| -> (u32, u32) {
                let mut c = fresh();
                c.g[GP][0] = GAME_GP as u64;
                let p = 0x0080_0000u32;
                c.g[A0][0] = p as u64;
                c.bus.write32(p + 0x1f0, 0); // slew #0 (steer) cur
                c.bus.write32(p + 0x214, brake_cur.to_bits());
                c.bus.write32(p + 0x220, crouch_cur.to_bits());
                for (off, bits) in [
                    (0x7c20u32, K),
                    (0x7c1c, A),
                    (0x7c18, TENTH),
                    (0x7c14, A),
                    (0x7c10, FLOOR),
                    (0x7c0c, TENTH),
                    (0x7c08, MINUS_TENTH),
                    (0x7c04, TENTH),
                    (0x7c00, K),
                ] {
                    c.bus.write32(GAME_GP.wrapping_sub(off), bits);
                }
                c.f[12] = crouch.to_bits();
                c.f[13] = brake.to_bits();
                tick::set_for_test(&mut c, hz);
                // Resolve dispatch so an unregistered body cannot pass.
                let owner = crate::overrides()
                    .into_iter()
                    .find(|&(a, _, _)| a == 0x0011_3f88)
                    .map(|(_, f, _)| f)
                    .unwrap_or(|c: &mut ssx3_ee_rt::Cpu| {
                        ssx3_game_base::ports::call(c, 0x0011_3f88)
                    });
                owner(&mut c);
                (c.bus.read32(p + 0x224), c.bus.read32(p + 0x218))
            };
        // 60 Hz: the entries as stored.
        assert_eq!(steps(60, 1.0, 0.0, 0.0, 0.0).0, A, "crouch step");
        assert_eq!(steps(60, 0.0, 1.0, 0.0, 0.0).1, K, "brake step");
        assert_eq!(steps(60, 1.0, 0.0, 0.0, 0.5).1, K, "clear brake");
        assert_eq!(steps(60, 0.0, 1.0, 0.5, 0.0).0, A, "clear crouch");
        assert_eq!(steps(60, 0.05, 0.0, 0.0, 0.0).0, FLOOR, "crouch floor");
        for hz in [120u32, 240] {
            let frac = 60.0f32 / hz as f32;
            let a = 1.0f32 - (1.0f32 - f32::from_bits(A)).ppowf(frac);
            let k = 1.0f32 - (1.0f32 - f32::from_bits(K)).ppowf(frac);
            let crouch = f32::from_bits(steps(hz, 1.0, 0.0, 0.0, 0.0).0);
            assert!(
                (crouch - a).abs() < 1e-7,
                "{hz} Hz crouch {crouch}, want {a}"
            );
            let brake = f32::from_bits(steps(hz, 0.0, 1.0, 0.0, 0.0).1);
            assert!((brake - k).abs() < 1e-7, "{hz} Hz brake {brake}, want {k}");
            assert_eq!(
                steps(hz, 1.0, 0.0, 0.0, 0.5).1,
                (f32::from_bits(K) * frac).to_bits(),
                "{hz} Hz clear brake"
            );
            assert_eq!(
                steps(hz, 0.0, 1.0, 0.5, 0.0).0,
                (f32::from_bits(A) * frac).to_bits(),
                "{hz} Hz clear crouch"
            );
            assert_eq!(
                steps(hz, 0.05, 0.0, 0.0, 0.0).0,
                (f32::from_bits(FLOOR) * frac).to_bits(),
                "{hz} Hz crouch floor"
            );
        }
    }

    /// Repeated brake motion through the registered `0x113f88` owner and the
    /// real slew update, compared with the 60 Hz run at every stock
    /// (1/60 s) endpoint. Inside one clamp region the converted steps
    /// compose to the stock step per interval (tolerance 2e-5, float
    /// rounding only). A trajectory that crosses a clamp boundary inside a
    /// stock interval cannot compose exactly — stock chooses its region
    /// once per interval, the finer ticks re-choose per tick — so those
    /// cases use 3e-4, above the largest modelled crossing residual
    /// (2.3e-4 near the upper clamp at 120/240 Hz).
    #[test]
    fn brake_slew_clamp_regions_follow_the_rate() {
        use crate::tick;
        const A: u32 = 0x3dcc_cdc2; // 0.100001827
        const FLOOR: u32 = 0x3c23_d7cf; // 0.010000183
        const K: u32 = 0x3d2a_a635; // 0.0416624136
        const TENTH: u32 = 0x3dcc_cccd;
        const MINUS_TENTH: u32 = 0xbdcc_cccd;
        // Resolve dispatch so an unregistered body cannot pass.
        let owner = crate::overrides()
            .into_iter()
            .find(|&(a, _, _)| a == 0x0011_3f88)
            .map(|(_, f, _)| f)
            .unwrap_or(|c: &mut ssx3_ee_rt::Cpu| ssx3_game_base::ports::call(c, 0x0011_3f88));
        // Brake value (+0x214) after each stock interval, starting from
        // `cur0` with a constant brake request (crouch request 0).
        let run = |hz: u32, cur0: f32, req: f32, intervals: usize| -> Vec<f32> {
            let mut c = fresh();
            let p = 0x0080_0000u32;
            c.bus.write32(p + 0x214, cur0.to_bits());
            c.bus.write32(p + 0x220, 0);
            for (off, bits) in [
                (0x7c20u32, K),
                (0x7c1c, A),
                (0x7c18, TENTH),
                (0x7c14, A),
                (0x7c10, FLOOR),
                (0x7c0c, TENTH),
                (0x7c08, MINUS_TENTH),
                (0x7c04, TENTH),
                (0x7c00, K),
            ] {
                c.bus.write32(GAME_GP.wrapping_sub(off), bits);
            }
            tick::set_for_test(&mut c, hz);
            let mut out = Vec::new();
            for _ in 0..intervals {
                for _ in 0..hz / 60 {
                    c.g[GP][0] = GAME_GP as u64;
                    c.g[A0][0] = p as u64;
                    c.f[12] = 0;
                    c.f[13] = req.to_bits();
                    owner(&mut c);
                    crate::game::ai::rider::slew(&mut c, p + 0x214);
                    c.bus.write32(p + 0x214, c.f[1]);
                }
                out.push(f32::from_bits(c.bus.read32(p + 0x214)));
            }
            out
        };
        // (case, start, request, stock intervals, tolerance)
        let cases: [(&str, f32, f32, usize, f32); 8] = [
            ("below the lower clamp", 0.05, 0.0, 6, 2e-5),
            ("below the lower clamp, snapping", 0.003, 0.0, 2, 2e-5),
            ("between the clamps", 0.0, 0.9, 10, 2e-5),
            ("above the upper clamp", 1.5, 0.0, 6, 2e-5),
            ("crossing the lower clamp", 0.11, 0.0, 10, 3e-4),
            ("just above the lower clamp", 0.1005, 0.0, 10, 3e-4),
            ("crossing the upper clamp", 1.05, 0.0, 10, 3e-4),
            ("just above the upper clamp", 1.005, 0.0, 10, 3e-4),
        ];
        for (name, cur0, req, intervals, tol) in cases {
            let stock = run(60, cur0, req, intervals);
            for hz in [120u32, 240] {
                let got = run(hz, cur0, req, intervals);
                for (i, (g, w)) in got.iter().zip(&stock).enumerate() {
                    assert!(
                        (g - w).abs() < tol,
                        "{hz} Hz {name} interval {i}: {g} vs stock {w} (tol {tol})"
                    );
                }
            }
        }
    }
}
