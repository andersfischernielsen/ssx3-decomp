use ssx3_snd::spu2;

/// A voice playing a looping one-block ADPCM sample produces output once keyed on.
#[test]
fn spu2_voice_plays_adpcm() {
    let mut spu = spu2::Spu2::new();
    let base = 0x5000usize;
    spu.ram[base] = 0x0700; // shift 0, filter 0, flags loop-start | loop | end
    for i in 1..8 {
        spu.ram[base + i] = 0x7777;
    }
    let reg = |off: u32| 0x1F90_0000 + off;
    spu.write_reg16(reg(0x1C0), 0); // SSA hi, voice 0
    spu.write_reg16(reg(0x1C2), base as u32); // SSA lo
    spu.write_reg16(reg(0x000), 0x3FFF); // VOLL
    spu.write_reg16(reg(0x002), 0x3FFF); // VOLR
    spu.write_reg16(reg(0x004), 0x1000); // pitch: 48 kHz
    spu.write_reg16(reg(0x006), 0x000F); // ADSR1: fastest attack
    spu.write_reg16(reg(0x008), 0x0000);
    spu.write_reg16(reg(0x1A0), 1); // KON voice 0
    for _ in 0..8 {
        spu.render_next();
    }
    let v = &spu.cores[0].voices[0];
    assert_ne!(v.phase, spu2::Phase::Off);
    assert!(v.env.level > 0x4000, "envelope rises: {}", v.env.level);
}
