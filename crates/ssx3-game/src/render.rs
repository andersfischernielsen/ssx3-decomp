//! The renderer records packet links and captures draw ranges in the same list.

use ssx3_ee_rt::funcs::GuestFn;

pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// Capture calls this adapter directly when overrides are enabled.
pub fn defer_man_append_packet(c: &mut ssx3_ee_rt::Cpu) {
    ssx3_game_object::draw_packets::defer_man_append_packet(c);
}

/// Forward a DMA chain link to the renderer when it owns the draw list.
pub(super) fn record_link(previous_end: u32, start: u32) -> bool {
    use ssx3_render::direct::{self, Cmd, Recorded};

    if !direct::packetless() {
        return false;
    }
    let at = previous_end & 0x0fff_ffff;
    direct::record(Recorded {
        start: at,
        end: at,
        first_tag: 0,
        cmd: Cmd::Link(start),
    });
    true
}

#[cfg(test)]
mod link_tests {
    use crate::difftest::{DATA, RA, fresh};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, V0, V1};
    use ssx3_ee_rt::funcs::GuestFn;
    use ssx3_render::direct::{self, Cmd, Recorded};

    const PREVIOUS: u32 = DATA + 0x130;
    const START: u32 = DATA + 0x350;
    const END: u32 = DATA + 0x490;
    const SENTINEL: u128 = 0x11223344_55667788_99aabbcc_ddeeff00;

    #[derive(Debug, PartialEq)]
    struct Draw {
        tag: u128,
        links: Vec<Recorded>,
        result: [u64; 2],
    }

    fn draw(append: GuestFn, packetless: bool) -> Draw {
        direct::set_packetless(packetless);
        assert_eq!(direct::packetless(), packetless);
        let mut c = fresh();
        c.g[A0][0] = DATA.into();
        c.g[A1][0] = START.into();
        c.g[A2][0] = END.into();
        c.bus.write32(DATA + 0xc, DATA + 0x50);
        c.bus.write32(DATA + 0x10, PREVIOUS);
        c.bus.write128(PREVIOUS, SENTINEL);
        append(&mut c);
        assert_eq!(c.pc, RA);
        assert_eq!(c.bus.read32(DATA + 0xc), DATA + 0x50);
        assert_eq!(c.bus.read32(DATA + 0x10), END);
        Draw {
            tag: c.bus.read128(PREVIOUS),
            links: direct::take(),
            result: [c.g[V0][0], c.g[V1][0]],
        }
    }

    #[test]
    fn install_routes_packet_links() {
        // install() changes every override slot. Isolate it from concurrent fakes.
        const CHILD: &str = "SSX3_LINK_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "render::link_tests::install_routes_packet_links"])
                .env(CHILD, "1")
                .env_remove("SSX3_DIRECT")
                .env_remove("SSX3_PACKETS")
                .env_remove("SSX3_NO_OVERRIDES")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&child.stdout);
            assert!(
                child.status.success() && stdout.contains("1 passed"),
                "{stdout}{}",
                String::from_utf8_lossy(&child.stderr)
            );
            return;
        }

        direct::set_active(true);
        let append = super::defer_man_append_packet;
        // Every test process has the game's slot table installed before any test runs
        // (`difftest::install_ports`), so the link routing is in place from the start: the
        // packet path (packetless off) is the reference the routed draw must match.
        let stub = draw(append, false);
        assert_eq!(stub.tag, (u128::from(START) << 32) | 0x2000_0000);
        assert!(stub.links.is_empty());
        assert!(crate::install() > 0);
        assert_eq!(draw(append, false), stub);
        let linked = draw(append, true);
        assert_eq!(linked.result, stub.result);
        assert_eq!(linked.tag, SENTINEL);
        assert_eq!(
            linked.links,
            [Recorded {
                start: PREVIOUS,
                end: PREVIOUS,
                first_tag: 0,
                cmd: Cmd::Link(START),
            }]
        );
    }
}
