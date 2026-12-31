//! The stream rings as Rust buffers. A stream file's ring (`actualbufferstart .. bufferend` of
//! the caller's block) keeps its guest addresses as positions: chunk pointers, `datastart`,
//! `dataend`, the sample pointers the packet player hands the decoders. When this state owns
//! the ring ([`own`]), its bytes are [`StreamFile::ring`]; every access goes through the
//! functions here, which fall back to guest memory for any address outside an owned ring (rings
//! of files whose consumers still read through guest pointers, bank data parsed by the same
//! header parser, the sources of memory requests).

#[cfg(test)]
use super::state::StreamFile;
use super::state::{StreamFiles, files};
use ssx3_ee_rt::Cpu;

/// The owned ring holding `addr`: `(header, offset into the ring)`.
fn locate(s: &StreamFiles, addr: u32) -> Option<(u32, usize)> {
    let (&start, &(end, header)) = s.rings.range(..=addr).next_back()?;
    (addr < end).then(|| (header, (addr - start) as usize))
}

/// The owned ring bytes of the file at `header`.
fn ring_mut(s: &mut StreamFiles, header: u32) -> &mut Vec<u8> {
    s.files
        .get_mut(&header)
        .and_then(|f| f.ring.as_mut())
        .expect("an indexed ring belongs to an open file")
}

/// Take the ring of the stream file at `header` into this state: its current guest bytes become
/// [`StreamFile::ring`] and, in guard builds, the guest bytes are owned (a raw access is a
/// stale read or a lost write). Nothing for an unknown header or a ring already owned.
pub fn own(c: &mut Cpu, header: u32) {
    let Some((start, end)) = files(c)
        .file(header)
        .filter(|f| f.ring.is_none())
        .map(|f| (f.actual_buffer_start, f.buffer_end))
    else {
        return;
    };
    let bytes = c.bus.read_bytes(start, end.wrapping_sub(start) as usize);
    let s = files(c);
    s.files.get_mut(&header).expect("checked above").ring = Some(bytes);
    s.rings.insert(start, (end, header));
    if ssx3_ee_rt::guard::ENABLED {
        c.bus.guard.own(start, end.wrapping_sub(start), true);
    }
}

/// Give an owned ring back to guest memory before its file is dropped (`STREAM_destroy`): the
/// bytes are written back where the old code left them, for whatever reads the block next.
pub fn release(c: &mut Cpu, header: u32) {
    let Some(f) = files(c).files.get_mut(&header) else {
        return;
    };
    let Some(bytes) = f.ring.take() else {
        return;
    };
    let start = f.actual_buffer_start;
    files(c).rings.remove(&start);
    if ssx3_ee_rt::guard::ENABLED {
        c.bus.guard.own(start, bytes.len() as u32, false);
    }
    c.bus.write_bytes(start, &bytes);
}

/// Whether any of the `n` bytes at `addr` is in an owned ring.
fn near_owned(c: &mut Cpu, addr: u32, n: u32) -> bool {
    let s = files(c);
    !s.rings.is_empty()
        && (locate(s, addr).is_some()
            || s.rings.range(addr..addr.saturating_add(n)).next().is_some())
}

/// Whether `addr` is in an owned ring.
pub fn is_owned(c: &mut Cpu, addr: u32) -> bool {
    let s = files(c);
    !s.rings.is_empty() && locate(s, addr).is_some()
}

/// Copy `out.len()` bytes at `addr` (owned ring bytes where an owned ring holds them, guest
/// memory elsewhere).
pub fn read_bytes(c: &mut Cpu, addr: u32, out: &mut [u8]) {
    let mut done = 0usize;
    while done < out.len() {
        let at = addr.wrapping_add(done as u32);
        let s = files(c);
        match (!s.rings.is_empty()).then(|| locate(s, at)).flatten() {
            Some((header, off)) => {
                let ring = ring_mut(s, header);
                let n = (ring.len() - off).min(out.len() - done);
                out[done..done + n].copy_from_slice(&ring[off..off + n]);
                done += n;
            }
            None => {
                // Guest bytes up to the next owned ring (or the end).
                let next = s
                    .rings
                    .range(at..)
                    .next()
                    .map(|(&start, _)| start.wrapping_sub(at) as usize);
                let n = next.unwrap_or(usize::MAX).min(out.len() - done);
                out[done..done + n].copy_from_slice(&c.bus.read_bytes(at, n));
                done += n;
            }
        }
    }
}

/// Store `data` at `addr` (owned ring bytes where an owned ring holds them, guest memory
/// elsewhere).
pub fn write_bytes(c: &mut Cpu, addr: u32, data: &[u8]) {
    if files(c).rings.is_empty() {
        c.bus.write_bytes(addr, data);
        return;
    }
    let mut done = 0usize;
    while done < data.len() {
        let at = addr.wrapping_add(done as u32);
        let s = files(c);
        match locate(s, at) {
            Some((header, off)) => {
                let ring = ring_mut(s, header);
                let n = (ring.len() - off).min(data.len() - done);
                ring[off..off + n].copy_from_slice(&data[done..done + n]);
                done += n;
            }
            None => {
                let next = s
                    .rings
                    .range(at..)
                    .next()
                    .map(|(&start, _)| start.wrapping_sub(at) as usize);
                let n = next.unwrap_or(usize::MAX).min(data.len() - done);
                c.bus.write_bytes(at, &data[done..done + n]);
                done += n;
            }
        }
    }
}

/// The byte at `addr`.
pub fn read8(c: &mut Cpu, addr: u32) -> u8 {
    if !near_owned(c, addr, 1) {
        return c.bus.read8(addr);
    }
    let mut b = [0u8; 1];
    read_bytes(c, addr, &mut b);
    b[0]
}

/// The little-endian halfword at `addr` (rounded down to a halfword, as the bus does).
pub fn read16(c: &mut Cpu, addr: u32) -> u16 {
    let addr = addr & !1;
    if !near_owned(c, addr, 2) {
        return c.bus.read16(addr);
    }
    let mut b = [0u8; 2];
    read_bytes(c, addr, &mut b);
    u16::from_le_bytes(b)
}

/// The little-endian word at `addr` (rounded down to a word, as the bus does).
pub fn read32(c: &mut Cpu, addr: u32) -> u32 {
    let addr = addr & !3;
    if !near_owned(c, addr, 4) {
        return c.bus.read32(addr);
    }
    let mut b = [0u8; 4];
    read_bytes(c, addr, &mut b);
    u32::from_le_bytes(b)
}

/// Store the byte `v` at `addr`.
pub fn write8(c: &mut Cpu, addr: u32, v: u8) {
    write_bytes(c, addr, &[v]);
}

/// Store the little-endian word `v` at `addr` (rounded down to a word, as the bus does).
pub fn write32(c: &mut Cpu, addr: u32, v: u32) {
    let addr = addr & !3;
    write_bytes(c, addr, &v.to_le_bytes());
}

/// `EA_MemCopy(dst, src, n)` over ring positions: a forward byte copy, so an overlapping move
/// towards lower addresses (the ring compaction) gives what the old copy gave.
pub fn copy(c: &mut Cpu, dst: u32, src: u32, n: u32) {
    if dst <= src || src.wrapping_add(n) <= dst {
        let mut buf = vec![0u8; n as usize];
        read_bytes(c, src, &mut buf);
        write_bytes(c, dst, &buf);
    } else {
        // Overlap towards higher addresses: the forward copy repeats the first `dst - src`
        // bytes.
        let period = dst.wrapping_sub(src) as usize;
        let mut head = vec![0u8; period];
        read_bytes(c, src, &mut head);
        let buf: Vec<u8> = (0..n as usize).map(|i| head[i % period]).collect();
        write_bytes(c, dst, &buf);
    }
}

/// The owned ring of `f` (tests).
#[cfg(test)]
fn bytes(f: &StreamFile) -> &[u8] {
    f.ring.as_deref().unwrap_or(&[])
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: u32 = 0x0010_0000;
    const SIZE: u32 = 0x4000;

    fn owned() -> (Box<Cpu>, u32, u32, u32) {
        let mut c = Cpu::detached();
        let f = StreamFile::new(BLOCK, SIZE, 4, 1, 1);
        let (start, end) = (f.actual_buffer_start, f.buffer_end);
        files(&mut c).insert(f);
        c.bus.write32(start, 0x1122_3344);
        own(&mut c, BLOCK);
        (c, BLOCK, start, end)
    }

    #[test]
    fn owning_takes_the_guest_bytes() {
        let (mut c, header, start, end) = owned();
        assert_eq!(read32(&mut c, start), 0x1122_3344);
        assert_eq!(
            bytes(files(&mut c).file(header).unwrap()).len(),
            (end - start) as usize
        );
        assert!(is_owned(&mut c, start));
        assert!(is_owned(&mut c, end - 1));
        assert!(!is_owned(&mut c, end));
        assert!(!is_owned(&mut c, start - 1));
    }

    #[test]
    fn writes_go_to_the_ring_not_the_guest() {
        let (mut c, _, start, _) = owned();
        write32(&mut c, start + 8, 0xdead_beef);
        assert_eq!(read32(&mut c, start + 8), 0xdead_beef);
        assert_eq!(c.bus.read32(start + 8), 0);
    }

    #[test]
    fn accesses_across_the_ring_edge_split() {
        let (mut c, _, start, end) = owned();
        c.bus.write32(end, 0x5566_7788);
        write_bytes(&mut c, end - 2, &[1, 2, 3, 4]);
        assert_eq!(c.bus.read8(end), 3);
        assert_eq!(c.bus.read8(end + 1), 4);
        let mut b = [0u8; 4];
        read_bytes(&mut c, end - 2, &mut b);
        assert_eq!(b, [1, 2, 3, 4]);
        c.bus.write8(start - 2, 9);
        assert_eq!(read32(&mut c, start - 1), 9 << 16);
        assert_eq!(read32(&mut c, start + 3), 0x1122_3344);
    }

    #[test]
    fn release_writes_the_bytes_back() {
        let (mut c, header, start, _) = owned();
        write32(&mut c, start + 4, 0xcafe_f00d);
        release(&mut c, header);
        assert_eq!(c.bus.read32(start + 4), 0xcafe_f00d);
        assert!(!is_owned(&mut c, start));
        assert!(files(&mut c).rings.is_empty());
    }

    #[test]
    fn copy_is_a_forward_byte_copy() {
        let (mut c, _, start, _) = owned();
        write_bytes(&mut c, start + 0x100, &[1, 2, 3, 4, 5, 6]);
        copy(&mut c, start + 0x10, start + 0x100, 6);
        let mut b = [0u8; 6];
        read_bytes(&mut c, start + 0x10, &mut b);
        assert_eq!(b, [1, 2, 3, 4, 5, 6]);
        // Towards higher addresses with overlap: the first two bytes repeat.
        copy(&mut c, start + 0x102, start + 0x100, 4);
        read_bytes(&mut c, start + 0x100, &mut b);
        assert_eq!(b, [1, 2, 1, 2, 1, 2]);
    }

    #[test]
    fn removing_the_file_drops_its_ring_index() {
        let (mut c, header, start, _) = owned();
        files(&mut c).remove(header);
        assert!(!is_owned(&mut c, start));
    }
}
