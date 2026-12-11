use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::float;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const PREVIEW_BYTES: u32 = 0xce0;
const REQUEST_CHAR: u32 = 0x0019_e588;
const SET_VISIBLE: u32 = 0x0019_e538;
const APPLY_TRANSFORM: u32 = 0x0019_f2d0;
const POSITION: u32 = 0xc30;
const ROTATION: u32 = 0xc40;
const POSITION2: u32 = 0xc50;
const ROTATION2: u32 = 0xc60;
const UI_STATE_CTOR: u32 = 0x0039_e2a0;
const GET_PAD_MASK: u32 = 0x001a_1cd0;
const STATE_VTABLE: u32 = 0x08;
const STATE_KIND: u32 = 0x0c;
const STATE_ENGINE: u32 = 0x10;
const STATE_PAD_MASK: u32 = 0x15;
const STATE_PLAYER: u32 = 0x44;
const PREVIEW_ACTIVE: u32 = 0x4c;
const ENGINE_CUSTOM: u32 = 0;
const CHAR_SETUP_CTOR_VTABLE: u32 = 0x0046_ce60;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewTransform {
    pub position: [f32; 4],
    pub rotation: [f32; 4],
}

fn read_quad(c: &mut Cpu, address: u32) -> [f32; 4] {
    let bits = c.bus.read128(address);
    std::array::from_fn(|i| f32::from_bits((bits >> (32 * i)) as u32))
}

fn write_quad(c: &mut Cpu, address: u32, quad: [f32; 4]) {
    let bits = quad
        .into_iter()
        .enumerate()
        .fold(0u128, |bits, (i, value)| {
            bits | (value.to_bits() as u128) << (32 * i)
        });
    c.bus.write128(address, bits);
}

fn call_wide(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 4);
    let ra = c.g[RA][0];
    for i in 0..4 {
        c.g[A0 + i][0] = arguments.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    c.g[RA][0] = ra;
    Ok(c.g[V0][0])
}

pub fn get_rider_preview(module: u32, index: i32) -> u32 {
    module.wrapping_add((index as u32).wrapping_mul(PREVIEW_BYTES))
}

pub fn request_preview_char(
    c: &mut Cpu,
    module: u32,
    index: i32,
    character: u64,
    flags: u64,
) -> Result<u64, Unwound> {
    // The legacy forwarding wrapper also leaves flags in a3.
    call_wide(
        c,
        REQUEST_CHAR,
        &[
            sx(get_rider_preview(module, index)),
            character,
            flags,
            flags,
        ],
    )
}

fn request_preview_char_a(c: &mut Cpu) {
    let (module, index, character, flags) = (
        abi::arg(c, 0),
        abi::arg(c, 1) as i32,
        abi::arg64(c, 2),
        abi::arg64(c, 3),
    );
    if let Ok(result) = request_preview_char(c, module, index, character, flags) {
        c.g[V0][0] = result;
        abi::ret(c);
    }
}

fn get_rider_preview_a(c: &mut Cpu) {
    let result = get_rider_preview(abi::arg(c, 0), abi::arg(c, 1) as i32);
    abi::set_ret(c, result);
    abi::ret(c);
}

pub fn set_preview_visible(
    c: &mut Cpu,
    module: u32,
    index: i32,
    visible: u64,
) -> Result<u64, Unwound> {
    call_wide(
        c,
        SET_VISIBLE,
        &[sx(get_rider_preview(module, index)), visible],
    )
}

fn set_preview_visible_a(c: &mut Cpu) {
    let (module, index, visible) = (abi::arg(c, 0), abi::arg(c, 1) as i32, abi::arg64(c, 2));
    if let Ok(result) = set_preview_visible(c, module, index, visible) {
        c.g[V0][0] = result;
        abi::ret(c);
    }
}

pub fn set_transform(c: &mut Cpu, preview: u64, transform: PreviewTransform) -> Flow {
    write_quad(
        c,
        (preview as u32).wrapping_add(POSITION),
        transform.position,
    );
    write_quad(
        c,
        (preview as u32).wrapping_add(ROTATION),
        transform.rotation,
    );
    call_wide(c, APPLY_TRANSFORM, &[preview])?;
    Ok(())
}

fn set_transform_pointer(
    c: &mut Cpu,
    preview: u64,
    source: u32,
    position_offset: u32,
    rotation_offset: u32,
) -> Flow {
    let position = read_quad(c, source);
    write_quad(c, (preview as u32).wrapping_add(position_offset), position);
    // The first store can overwrite the second source quad.
    let rotation = read_quad(c, source.wrapping_add(16));
    write_quad(c, (preview as u32).wrapping_add(rotation_offset), rotation);
    call_wide(c, APPLY_TRANSFORM, &[preview])?;
    Ok(())
}

fn set_transform_a(c: &mut Cpu) {
    let (preview, source) = (abi::arg64(c, 0), abi::arg(c, 1));
    if set_transform_pointer(c, preview, source, POSITION, ROTATION).is_ok() {
        abi::ret(c);
    }
}

pub fn set_transform2(c: &mut Cpu, preview: u64, transform: PreviewTransform) -> Flow {
    write_quad(
        c,
        (preview as u32).wrapping_add(POSITION2),
        transform.position,
    );
    write_quad(
        c,
        (preview as u32).wrapping_add(ROTATION2),
        transform.rotation,
    );
    call_wide(c, APPLY_TRANSFORM, &[preview])?;
    Ok(())
}

fn set_transform2_a(c: &mut Cpu) {
    let (preview, source) = (abi::arg64(c, 0), abi::arg(c, 1));
    if set_transform_pointer(c, preview, source, POSITION2, ROTATION2).is_ok() {
        abi::ret(c);
    }
}

fn cross_bits(left: [u32; 3], right: [u32; 3]) -> [u32; 3] {
    std::array::from_fn(|i| {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        let product = float::mul(left[j], right[k]).0;
        float::msub(product, right[j], left[k]).0
    })
}

fn rotate_delta(rotation: [f32; 4], delta: [f32; 4]) -> [u32; 4] {
    let rotation = rotation.map(f32::to_bits);
    let delta = delta.map(f32::to_bits);
    let axis = [rotation[0], rotation[1], rotation[2]];
    let first = cross_bits(axis, [delta[0], delta[1], delta[2]]);
    let second = cross_bits(axis, first);
    let mut result = [0; 4];
    for i in 0..3 {
        // Keep the separately rounded products and additions of the old rotation.
        let mut value = float::mul(delta[i], float::ONE).0;
        value = float::madd(value, first[i], rotation[3]).0;
        value = float::madd(value, first[i], rotation[3]).0;
        value = float::madd(value, second[i], float::ONE).0;
        result[i] = float::madd(value, second[i], float::ONE).0;
    }
    result
}

fn translate(
    c: &mut Cpu,
    preview: u64,
    position_offset: u32,
    rotation: [f32; 4],
    delta: [f32; 4],
) -> Flow {
    let rotated = rotate_delta(rotation, delta);
    let address = (preview as u32).wrapping_add(position_offset);
    let position = read_quad(c, address);
    let position =
        std::array::from_fn(|i| f32::from_bits(float::add(position[i].to_bits(), rotated[i]).0));
    write_quad(c, address, position);
    call_wide(c, APPLY_TRANSFORM, &[preview])?;
    Ok(())
}

pub fn move_local(c: &mut Cpu, preview: u64, delta: [f32; 4]) -> Flow {
    let rotation = read_quad(c, (preview as u32).wrapping_add(ROTATION));
    translate(c, preview, POSITION, rotation, delta)
}

fn move_local_pointer(
    c: &mut Cpu,
    preview: u64,
    source: u32,
    position_offset: u32,
    rotation_offset: u32,
) -> Flow {
    let rotation = read_quad(c, (preview as u32).wrapping_add(rotation_offset));
    let delta = read_quad(c, source);
    translate(c, preview, position_offset, rotation, delta)
}

fn move_local_a(c: &mut Cpu) {
    let (preview, source) = (abi::arg64(c, 0), abi::arg(c, 1));
    if move_local_pointer(c, preview, source, POSITION, ROTATION).is_ok() {
        abi::ret(c);
    }
}

pub fn move_local2(c: &mut Cpu, preview: u64, delta: [f32; 4]) -> Flow {
    let rotation = read_quad(c, (preview as u32).wrapping_add(ROTATION2));
    translate(c, preview, POSITION2, rotation, delta)
}

fn move_local2_a(c: &mut Cpu) {
    let (preview, source) = (abi::arg64(c, 0), abi::arg(c, 1));
    if move_local_pointer(c, preview, source, POSITION2, ROTATION2).is_ok() {
        abi::ret(c);
    }
}

pub fn char_setup_ctor(c: &mut Cpu, this: u64, engine: u64, player: i8) -> Result<u64, Unwound> {
    call_wide(c, UI_STATE_CTOR, &[this, engine])?;
    let object = this as u32;
    c.sw(object.wrapping_add(STATE_KIND), 12);
    c.sw(
        object.wrapping_add(STATE_VTABLE),
        CHAR_SETUP_CTOR_VTABLE as u64,
    );
    c.sb(object.wrapping_add(STATE_PLAYER), player as u64);
    let engine = c.lw(object.wrapping_add(STATE_ENGINE)) as u32;
    let custom = c.lw(engine.wrapping_add(ENGINE_CUSTOM));
    let mask = call_wide(c, GET_PAD_MASK, &[custom, player as i64 as u64])?;
    c.sb(object.wrapping_add(STATE_PAD_MASK), mask);
    c.sw(object.wrapping_add(PREVIEW_ACTIVE), 0);
    Ok(this)
}

fn char_setup_ctor_a(c: &mut Cpu) {
    let (this, engine, player) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg(c, 2) as i8);
    if let Ok(result) = char_setup_ctor(c, this, engine, player) {
        c.g[V0][0] = result;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001a_0508,
        request_preview_char_a,
        "FEModule_RequestPreviewChar",
    ),
    (0x001a_0548, get_rider_preview_a, "FEModule_GetRiderPreview"),
    (
        0x001a_0570,
        set_preview_visible_a,
        "FEModule_SetPreviewVisible",
    ),
    (
        0x0019_f3e8,
        set_transform_a,
        "FEModule_RiderPreviewSetTransform",
    ),
    (
        0x0019_f548,
        set_transform2_a,
        "FEModule_RiderPreviewSetTransform2",
    ),
    (
        0x001a_0538,
        get_rider_preview_a,
        "FEModule_GetRiderPreview_2",
    ),
    (0x0019_f418, move_local_a, "FEModule_RiderPreviewMoveLocal"),
    (
        0x0019_f578,
        move_local2_a,
        "FEModule_RiderPreviewMoveLocal2",
    ),
    (0x0018_28c0, char_setup_ctor_a, "cFEStateCharSetup_ctor"),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};

    const GATE: u32 = DATA + 0x3f054;
    const MAGIC: u32 = 0x6e12_000a;
    const BASE: u32 = DATA + 0x94000;
    const RESULT: u32 = BASE;
    const OUTCOME: u32 = BASE + 8;
    const COUNTER: u32 = BASE + 0x0c;
    const UNWIND_AT: u32 = BASE + 0x10;
    const CONSTRUCTED_ENGINE: u32 = BASE + 0x14;
    const TEST_SEED: u32 = BASE + 0x18;
    const JOURNAL: u32 = BASE + 0x100;
    const OBJECT: u32 = BASE + 0x1000;
    const SOURCE: u32 = BASE + 0x2200;
    const ENGINE: u32 = BASE + 0x2400;
    const ENGINE2: u32 = BASE + 0x2500;

    fn wide(value: u32, seed: u32) -> u64 {
        let high = [0, 1, 0x8000_0000, u32::MAX][seed as usize % 4];
        (high as u64) << 32 | value as u64
    }

    fn record(c: &mut Cpu, target: u32, arguments: &[usize]) -> u32 {
        let n = c.bus.read32(COUNTER);
        assert!(n < 8, "unbounded preview fixture");
        c.bus.write32(COUNTER, n + 1);
        let at = JOURNAL + n * 0x100;
        c.bus.write32(at, target);
        for &argument in arguments {
            c.bus
                .write64(at + 8 + 8 * argument as u32, c.g[A0 + argument][0]);
        }
        at
    }

    fn finish_fake(c: &mut Cpu, target: u32, result: u64) {
        let n = c.bus.read32(COUNTER) - 1;
        fakes::fake_call(c, target);
        c.g[V0][0] = result;
        for register in A0..=T3 {
            c.g[register][0] = 0xa5a5_5a5a_0000_0000 | target as u64 | (register as u64) << 24;
        }
        for i in 12..16 {
            c.f[i] = 0x3f00_0000 ^ target ^ i as u32;
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn fake_request(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_request),
                ssx3_ee::s03::f_0019e588__generated,
            );
        }
        let at = record(c, REQUEST_CHAR, &[0, 1, 2, 3]);
        // These registers pass through untouched; the indirect request closure
        // leaves their liveness unknown, so retain an explicit wide journal.
        for (i, register) in [T0, T1, T2, T3].into_iter().enumerate() {
            c.bus.write64(at + 0x50 + i as u32 * 8, c.g[register][0]);
        }
        c.bus.write32(at + 0x70, c.f[14]);
        c.bus.write32(at + 0x74, c.f[15]);
        let result = 0xfedc_ba98_8000_0000 | c.bus.read32(at + 16) as u64;
        finish_fake(c, REQUEST_CHAR, result);
    }

    fn fake_visible(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_visible),
                ssx3_ee::s03::f_0019e538__generated,
            );
        }
        let at = record(c, SET_VISIBLE, &[0, 1]);
        let result = 0x1234_abcd_8000_0000 | c.bus.read32(at + 16) as u64;
        finish_fake(c, SET_VISIBLE, result);
    }

    fn fake_apply(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_apply),
                ssx3_ee::s03::f_0019f2d0__generated,
            );
        }
        let at = record(c, APPLY_TRANSFORM, &[0]);
        let object = c.g[A0][0] as u32;
        assert_eq!(object, OBJECT);
        for i in 0..16 {
            let value = c.bus.read32(object + POSITION + i * 4);
            c.bus.write32(at + 0x80 + i * 4, value);
        }
        // The apply closure's indirect calls make t1/t2 liveness unknown.
        // Preserve and journal all extended inputs rather than narrowing it.
        for (i, register) in [T0, T1, T2, T3].into_iter().enumerate() {
            c.bus.write64(at + 0x50 + i as u32 * 8, c.g[register][0]);
        }
        c.bus.write32(at + 0x70, c.f[14]);
        c.bus.write32(at + 0x74, c.f[15]);
        c.bus.write32(object + POSITION, 0x4040_0000);
        c.bus.write32(object + ROTATION, 0xbf00_0000);
        finish_fake(c, APPLY_TRANSFORM, 0xface_cafe_8765_4321);
    }

    fn fake_ui_state_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_state_ctor),
                ssx3_ee::s13::f_0039e2a0__generated,
            );
        }
        record(c, UI_STATE_CTOR, &[0, 1]);
        assert_eq!(c.g[A0][0] as u32, OBJECT);
        let engine = c.bus.read32(CONSTRUCTED_ENGINE);
        c.sw(OBJECT + STATE_ENGINE, engine as u64);
        finish_fake(c, UI_STATE_CTOR, 0x0123_4567_8000_0042);
    }

    fn fake_pad_mask(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pad_mask),
                ssx3_ee::s03::f_001a1cd0__generated,
            );
        }
        let at = record(c, GET_PAD_MASK, &[0, 1]);
        for (i, offset) in [
            STATE_VTABLE,
            STATE_KIND,
            STATE_ENGINE,
            STATE_PLAYER,
            PREVIEW_ACTIVE,
        ]
        .into_iter()
        .enumerate()
        {
            let value = c.bus.read32(OBJECT + offset);
            c.bus.write32(at + 0x80 + i as u32 * 4, value);
        }
        c.sw(OBJECT + PREVIEW_ACTIVE, 0xdead_beef);
        c.sw(OBJECT + STATE_ENGINE, ENGINE as u64);
        c.sb(OBJECT + STATE_PLAYER, 0x7f);
        let seed = c.bus.read32(TEST_SEED);
        finish_fake(c, GET_PAD_MASK, 0xcafe_babe_0102_0300 | seed as u64);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, 0x6e12_000a_0000_0000 ^ entry as u64, 0);
        fill(c, &mut r, BASE, 0x1000);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s03::OVERRIDE_0019E588),
            fake_request,
            prev_cell(fake_request),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s03::OVERRIDE_0019E538),
            fake_visible,
            prev_cell(fake_visible),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s03::OVERRIDE_0019F2D0),
            fake_apply,
            prev_cell(fake_apply),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039E2A0),
            fake_ui_state_ctor,
            prev_cell(fake_ui_state_ctor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s03::OVERRIDE_001A1CD0),
            fake_pad_mask,
            prev_cell(fake_pad_mask),
        );
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(COUNTER, 0);
        c.bus.write32(UNWIND_AT, (seed / 7) % 3);
        c.bus.write32(TEST_SEED, seed);
        c.pc = entry;
        r
    }

    fn capture(c: &mut Cpu, body: GuestFn, returns_value: bool) {
        body(c);
        c.bus.write32(OUTCOME, c.pc);
        if returns_value {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
    }

    fn old_request(c: &mut Cpu) {
        capture(c, ssx3_ee::s03::f_001a0508__generated, true);
    }

    fn new_request(c: &mut Cpu) {
        capture(c, request_preview_char_a, true);
    }

    // Both returns and unwinds, signed/wrapping indices, noncanonical upper
    // argument words and full-width results from the forwarded request.
    #[test]
    fn request_preview_char_boundary() {
        fakes::boundary(old_request, new_request, 48, &|c, seed| {
            let mut r = setup(c, seed, 0x001a_0508);
            c.g[A0][0] = wide(OBJECT, seed);
            c.g[A1][0] = wide([0, 1, u32::MAX, 0x8000_0000][seed as usize % 4], seed + 1);
            c.g[A2][0] = wide(r.next_u32(), seed + 2);
            c.g[A3][0] = wide(r.next_u32(), seed + 3);
        });
    }

    fn old_get_preview(c: &mut Cpu) {
        capture(c, ssx3_ee::s03::f_001a0548__generated, true);
    }

    fn new_get_preview(c: &mut Cpu) {
        capture(c, get_rider_preview_a, true);
    }

    fn setup_index(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = setup(c, seed, entry);
        c.g[A0][0] = wide(r.next_u32(), seed);
        c.g[A1][0] = wide(
            [0, 1, u32::MAX, 0x8000_0000, r.next_u32()][seed as usize % 5],
            seed + 1,
        );
    }

    // Both signs and address/product wraparound; this leaf makes no calls.
    #[test]
    fn get_rider_preview_boundary() {
        fakes::boundary_mapped(
            old_get_preview,
            new_get_preview,
            48,
            &|c, seed| setup_index(c, seed, 0x001a_0548),
            fakes::kernel_map,
            &[],
        );
    }

    fn old_visible(c: &mut Cpu) {
        capture(c, ssx3_ee::s03::f_001a0570__generated, true);
    }

    fn new_visible(c: &mut Cpu) {
        capture(c, set_preview_visible_a, true);
    }

    // Zero/nonzero and full-width visibility, signed/wrapping indices, unwind.
    #[test]
    fn set_preview_visible_boundary() {
        fakes::boundary(old_visible, new_visible, 48, &|c, seed| {
            setup_index(c, seed, 0x001a_0570);
            c.g[A2][0] = wide([0, 1, u32::MAX][seed as usize % 3], seed + 2);
        });
    }

    fn old_transform(c: &mut Cpu) {
        capture(c, ssx3_ee::s03::f_0019f3e8__generated, false);
    }

    fn new_transform(c: &mut Cpu) {
        capture(c, set_transform_a, false);
    }

    fn set_transform_value_a(c: &mut Cpu) {
        let (preview, source) = (abi::arg64(c, 0), abi::arg(c, 1));
        let transform = PreviewTransform {
            position: read_quad(c, source),
            rotation: read_quad(c, source + 16),
        };
        if set_transform(c, preview, transform).is_ok() {
            abi::ret(c);
        }
    }

    fn new_transform_value(c: &mut Cpu) {
        capture(c, set_transform_value_a, false);
    }

    fn setup_transform(c: &mut Cpu, seed: u32, entry: u32, position_offset: u32) {
        setup(c, seed, entry);
        let source = [
            SOURCE,
            OBJECT + position_offset - 16,
            OBJECT + position_offset,
            OBJECT + position_offset + 16,
            OBJECT + position_offset + 32,
        ][seed as usize % 5];
        c.g[A0][0] = wide(OBJECT, seed);
        c.g[A1][0] = wide(source, seed + 1);
    }

    // Disjoint, preceding-quad, identical, following-quad and other-pair aliases;
    // each quad keeps all raw float bits. Apply observes both stores and can
    // change the object or unwind. The value API needs no guest scratch buffer.
    #[test]
    fn set_transform_boundary() {
        fakes::boundary(old_transform, new_transform, 60, &|c, seed| {
            setup_transform(c, seed, 0x0019_f3e8, POSITION);
        });
        fakes::boundary(old_transform, new_transform_value, 24, &|c, seed| {
            setup_transform(c, seed, 0x0019_f3e8, POSITION);
            c.g[A1][0] = wide(SOURCE, seed + 1);
        });
    }

    fn old_transform2(c: &mut Cpu) {
        capture(c, ssx3_ee::s03::f_0019f548__generated, false);
    }

    fn new_transform2(c: &mut Cpu) {
        capture(c, set_transform2_a, false);
    }

    fn set_transform2_value_a(c: &mut Cpu) {
        let (preview, source) = (abi::arg64(c, 0), abi::arg(c, 1));
        let transform = PreviewTransform {
            position: read_quad(c, source),
            rotation: read_quad(c, source + 16),
        };
        if set_transform2(c, preview, transform).is_ok() {
            abi::ret(c);
        }
    }

    fn new_transform2_value(c: &mut Cpu) {
        capture(c, set_transform2_value_a, false);
    }

    // Same aliases and unwind paths for the second position/quaternion pair.
    #[test]
    fn set_transform2_boundary() {
        fakes::boundary(old_transform2, new_transform2, 60, &|c, seed| {
            setup_transform(c, seed, 0x0019_f548, POSITION2);
        });
        fakes::boundary(old_transform2, new_transform2_value, 24, &|c, seed| {
            setup_transform(c, seed, 0x0019_f548, POSITION2);
            c.g[A1][0] = wide(SOURCE, seed + 1);
        });
    }

    fn old_get_preview2(c: &mut Cpu) {
        capture(c, ssx3_ee::s03::f_001a0538__generated, true);
    }

    // The second getter is an independent entry with the same wrapping rule.
    #[test]
    fn get_rider_preview2_boundary() {
        fakes::boundary_mapped(
            old_get_preview2,
            new_get_preview,
            48,
            &|c, seed| setup_index(c, seed, 0x001a_0538),
            fakes::kernel_map,
            &[],
        );
    }

    fn setup_move(c: &mut Cpu, seed: u32, entry: u32, position_offset: u32) {
        let mut r = setup(c, seed, entry);
        for offset in (POSITION..ROTATION2 + 16).step_by(4) {
            c.bus.write32(OBJECT + offset, r.edge_f32());
        }
        for i in 0..4 {
            c.bus.write32(SOURCE + i * 4, r.edge_f32());
        }
        if seed % 8 == 0 {
            write_quad(c, OBJECT + position_offset + 16, [0.0, 0.0, 0.0, 1.0]);
        }
        c.g[A0][0] = wide(OBJECT, seed);
        c.g[A1][0] = wide(
            [
                SOURCE,
                OBJECT + position_offset,
                OBJECT + position_offset + 16,
                OBJECT + POSITION,
                OBJECT + ROTATION2,
            ][seed as usize % 5],
            seed + 1,
        );
    }

    fn old_move(c: &mut Cpu) {
        capture(c, ssx3_ee::s03::f_0019f418__generated, false);
    }

    fn new_move(c: &mut Cpu) {
        capture(c, move_local_a, false);
    }

    fn move_value_a(c: &mut Cpu) {
        let (preview, source) = (abi::arg64(c, 0), abi::arg(c, 1));
        let delta = read_quad(c, source);
        if move_local(c, preview, delta).is_ok() {
            abi::ret(c);
        }
    }

    fn new_move_value(c: &mut Cpu) {
        capture(c, move_value_a, false);
    }

    // Both signs, zeros/denormals/exponent-255/overflow, identity and arbitrary
    // rotations, delta aliased to each live quad, callback mutation and unwind.
    #[test]
    fn move_local_boundary() {
        fakes::boundary(old_move, new_move, 96, &|c, seed| {
            setup_move(c, seed, 0x0019_f418, POSITION);
        });
        fakes::boundary(old_move, new_move_value, 24, &|c, seed| {
            setup_move(c, seed, 0x0019_f418, POSITION);
        });
    }

    fn old_move2(c: &mut Cpu) {
        capture(c, ssx3_ee::s03::f_0019f578__generated, false);
    }

    fn new_move2(c: &mut Cpu) {
        capture(c, move_local2_a, false);
    }

    fn move2_value_a(c: &mut Cpu) {
        let (preview, source) = (abi::arg64(c, 0), abi::arg(c, 1));
        let delta = read_quad(c, source);
        if move_local2(c, preview, delta).is_ok() {
            abi::ret(c);
        }
    }

    fn new_move2_value(c: &mut Cpu) {
        capture(c, move2_value_a, false);
    }

    // The second transform has the same arithmetic, alias and unwind coverage.
    #[test]
    fn move_local2_boundary() {
        fakes::boundary(old_move2, new_move2, 96, &|c, seed| {
            setup_move(c, seed, 0x0019_f578, POSITION2);
        });
        fakes::boundary(old_move2, new_move2_value, 24, &|c, seed| {
            setup_move(c, seed, 0x0019_f578, POSITION2);
        });
    }

    fn old_char_setup_ctor(c: &mut Cpu) {
        capture(c, ssx3_ee::s02::f_001828c0__generated, true);
    }

    fn new_char_setup_ctor(c: &mut Cpu) {
        capture(c, char_setup_ctor_a, true);
    }

    // Signed-byte truncation, full-width this/engine/return, both call unwinds,
    // constructor-repointed engine and custom words aliased to the fields
    // initialized before GetPlayerPadMask. Its callback mutates live state.
    #[test]
    fn char_setup_ctor_boundary() {
        fakes::boundary(old_char_setup_ctor, new_char_setup_ctor, 72, &|c, seed| {
            let mut r = setup(c, seed, 0x0018_28c0);
            c.sw(OBJECT + STATE_ENGINE, ENGINE as u64);
            c.sw(ENGINE, 0x8000_1234);
            c.sw(ENGINE2, 0xfedc_ba98);
            let constructed = [
                ENGINE,
                ENGINE2,
                OBJECT + STATE_VTABLE,
                OBJECT + STATE_KIND,
                OBJECT + STATE_PLAYER,
                OBJECT + STATE_PAD_MASK - 1,
            ][seed as usize % 6];
            c.bus.write32(CONSTRUCTED_ENGINE, constructed);
            c.g[A0][0] = wide(OBJECT, seed);
            c.g[A1][0] = wide(ENGINE, seed + 1);
            c.g[A2][0] = wide(
                [0, 1, 0x7f, 0x80, 0xff, 0x1234_5681, r.next_u32()][seed as usize % 7],
                seed + 2,
            );
        });
    }
}
