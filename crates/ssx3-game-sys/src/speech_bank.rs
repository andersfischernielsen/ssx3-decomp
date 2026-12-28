//! The speech bank table (allocation tag "bank mem", `docs/plans/typed-state.md`): the table
//! `SPCH_AddBank` puts into the driver's slot array (the C++ reference's `SPCHTABLEHDR`).
//!
//! A table is a file image: a 0xc byte header, then the rows (`cols + 2` bytes each), the column
//! mask words, the subset map of a random-subset table, the history ring and the transition
//! matrix. The whole table is one typed array ([`BankBytes`], adopted when the bank is added,
//! dropped with its block when the bank's memory is freed); the accessors here read and write it
//! by offset and use the guest bytes when no array lives there (a fixture's table).

use ssx3_ee_rt::{Bus, Cpu, GuestArray};

/// The bytes of a speech table's block, from the table's start to the block's end: the header,
/// the rows, the column words, the subset map, the history ring and the matrix. Little endian
/// words, as the guest wrote them.
pub struct BankBytes(pub Vec<u8>);

impl GuestArray for BankBytes {
    fn load(bus: &mut Bus, addr: u32, len: u32) -> Self {
        BankBytes(bus.read_bytes(addr, len as usize))
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        bus.write_bytes(addr, &self.0);
    }
}

/// A speech table's header, copied out of the typed object (or the guest bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bank {
    pub id: u32,
    pub sub_id: u32,
    pub flags: u32,
    pub rows: u32,
    pub history: u32,
    pub scale: u32,
    pub total: u32,
    pub entries: u32,
}

impl Bank {
    /// Where the typed header ends and the rows begin.
    pub const ROWS: u32 = 0xc;

    /// The column count.
    pub fn cols(&self) -> u32 {
        self.flags & 0xf
    }

    /// Whether the table is a random-subset table.
    pub fn subset(&self) -> bool {
        self.flags & 0x80 != 0
    }

    /// The header of the table in `b` (its first 0xc bytes).
    pub fn from_bytes(b: &[u8]) -> Bank {
        let h = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]) as u32;
        Bank {
            id: h(0),
            sub_id: h(2),
            flags: b[4] as u32,
            rows: b[5] as u32,
            history: b[6] as u32,
            scale: b[7] as u32,
            total: h(8),
            entries: h(10),
        }
    }

    /// The offset of the end of the row area and the column words: where the subset map (or the
    /// history ring) starts.
    pub fn area_end(&self) -> u32 {
        let cols = self.cols();
        ((self.rows.wrapping_mul(cols + 2).wrapping_add(0xf)) & 0x3ffc).wrapping_add(cols * 4)
    }

    /// The size of the subset map (its count byte and one bit per row), 0 without one.
    pub fn subset_bytes(&self) -> u32 {
        if self.subset() {
            self.rows.div_ceil(8) + 1
        } else {
            0
        }
    }

    /// The offset of the history ring: its write position byte, then the entries.
    pub fn ring(&self) -> u32 {
        self.area_end().wrapping_add(self.subset_bytes())
    }
}

/// The typed table at `table`, if one was adopted.
fn live(c: &mut Cpu, table: u32) -> Option<&mut Vec<u8>> {
    c.live_array::<BankBytes>(table).map(|a| &mut a.0)
}

/// Byte `off` of the table at `table`.
pub fn byte(c: &mut Cpu, table: u32, off: u32) -> u32 {
    if let Some(b) = live(c, table).and_then(|v| v.get(off as usize).copied()) {
        return b as u32;
    }
    c.lbu(table.wrapping_add(off)) as u32
}

/// Set byte `off` of the table at `table`.
pub fn set_byte(c: &mut Cpu, table: u32, off: u32, v: u32) {
    if let Some(slot) = live(c, table).and_then(|v| v.get_mut(off as usize)) {
        *slot = v as u8;
        return;
    }
    c.sb(table.wrapping_add(off), (v & 0xff) as u64);
}

/// The little endian word at `off` of the table at `table`.
pub fn word(c: &mut Cpu, table: u32, off: u32) -> u32 {
    let b = [0, 1, 2, 3].map(|i| byte(c, table, off.wrapping_add(i)) as u8);
    u32::from_le_bytes(b)
}

/// The header of the speech table at `table`.
pub fn bank(c: &mut Cpu, table: u32) -> Bank {
    let mut b = [0u8; 12];
    for (i, x) in b.iter_mut().enumerate() {
        *x = byte(c, table, i as u32) as u8;
    }
    Bank::from_bytes(&b)
}

/// Whether the byte at `off` of the table is `v` for all of `n` bytes from `off` (the history
/// ring check of `AddBank`): the first offset that is not, or `None`.
pub fn first_not(c: &mut Cpu, table: u32, off: u32, n: u32, v: u8) -> Option<u32> {
    if let Some(a) = live(c, table) {
        let end = off as usize + n as usize;
        if end <= a.len() {
            return a[off as usize..end]
                .iter()
                .position(|&x| x != v)
                .map(|i| i as u32);
        }
    }
    (0..n).find(|&i| c.lbu(table.wrapping_add(off + i)) as u8 != v)
}

/// Adopt the table at `table`: its block's bytes are loaded (nothing when `table` is in no live
/// block: the guest bytes stay in use).
pub fn adopt(c: &mut Cpu, table: u32) {
    let _ = c.array::<BankBytes>(table);
}

/// The slot list of the table pointers (`gp + 0x1734`, "bank mem"): one word per slot, from the
/// list's start to the end of its block.
pub struct TableSlots(pub Vec<u32>);

impl GuestArray for TableSlots {
    fn load(bus: &mut Bus, addr: u32, len: u32) -> Self {
        TableSlots(
            (0..len / 4)
                .map(|i| bus.read32(addr.wrapping_add(4 * i)))
                .collect(),
        )
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        for (i, v) in self.0.iter().enumerate() {
            bus.write32(addr.wrapping_add(4 * i as u32), *v);
        }
    }
}

/// Adopt the slot list at `list` (nothing when it is in no live block).
pub fn adopt_slots(c: &mut Cpu, list: u32) {
    let _ = c.array::<TableSlots>(list);
}

/// The table pointer in slot `i` of the list at `list` (the guest word when no typed list lives
/// there or `i` is past it).
pub fn slot(c: &mut Cpu, list: u32, i: u32) -> u32 {
    if let Some(v) = c
        .live_array::<TableSlots>(list)
        .and_then(|a| a.0.get(i as usize).copied())
    {
        return v;
    }
    c.lw(list.wrapping_add(i << 2)) as u32
}

/// Set slot `i` of the list at `list`.
pub fn set_slot(c: &mut Cpu, list: u32, i: u32, v: u32) {
    if let Some(w) = c
        .live_array::<TableSlots>(list)
        .and_then(|a| a.0.get_mut(i as usize))
    {
        *w = v;
        return;
    }
    c.sw(list.wrapping_add(i << 2), v as u64);
}

#[cfg(test)]
mod tests {
    use super::{Bank, adopt, adopt_slots, bank, byte, first_not, set_byte, set_slot, slot, word};
    use ssx3_ee_rt::Cpu;

    #[test]
    fn the_header_decodes() {
        let h = [0x34, 0x12, 0x78, 0x56, 0x83, 9, 4, 1, 0xcd, 0xab, 7, 0];
        let b = Bank::from_bytes(&h);
        assert_eq!(
            b,
            Bank {
                id: 0x1234,
                sub_id: 0x5678,
                flags: 0x83,
                rows: 9,
                history: 4,
                scale: 1,
                total: 0xabcd,
                entries: 7
            }
        );
        assert_eq!(b.cols(), 3);
        assert_eq!(b.subset_bytes(), 3);
        assert_eq!(b.area_end(), ((9 * 5 + 0xf) & 0x3ffc) + 12);
    }

    #[test]
    fn without_a_block_the_guest_bytes_are_used() {
        const AT: u32 = 0x0010_0000;
        let mut c = Cpu::detached();
        for (i, b) in [0x34, 0x12, 0, 0, 3, 2, 0, 0, 0, 0, 0, 0]
            .into_iter()
            .enumerate()
        {
            c.sb(AT + i as u32, b);
        }
        adopt(&mut c, AT);
        assert_eq!(bank(&mut c, AT).id, 0x1234);
        set_byte(&mut c, AT, 0x20, 0xff);
        assert_eq!(byte(&mut c, AT, 0x20), 0xff);
        assert_eq!(c.lbu(AT + 0x20), 0xff);
        assert_eq!(word(&mut c, AT, 0x20), 0xff);
        assert_eq!(first_not(&mut c, AT, 0x20, 1, 0xff), None);
        assert_eq!(first_not(&mut c, AT, 0x20, 2, 0xff), Some(1));
    }

    #[test]
    fn slots_fall_back_to_the_guest_words() {
        const AT: u32 = 0x0010_0400;
        let mut c = Cpu::detached();
        adopt_slots(&mut c, AT);
        set_slot(&mut c, AT, 3, 0xdead);
        assert_eq!(slot(&mut c, AT, 3), 0xdead);
        assert_eq!(c.lw(AT + 12) as u32, 0xdead);
    }
}
