//! The game's `qsort` (newlib's BSD 4.4 quicksort, 0x418ef8) over a Rust slice: the same
//! compares in the same order and the same swaps, so a comparator that is not a total order
//! (`cGameAnimMap`'s, which never answers 0, so equal hashes compare unequal both ways) leaves
//! the elements exactly where the game's sort leaves them. The guest port is
//! `ssx3_game_misc::misc_14::libc_qsort`; its test checks the two agree.
//!
//! Insertion sort under 7 elements; the median of three from 8 elements, the pseudo-median of
//! nine from 41; the elements equal to the pivot gathered at both ends and swapped to the middle;
//! insertion sort when a partition swapped nothing; the left part sorted by recursion, the right
//! one by the loop.

use std::cmp::Ordering;

/// Sort `a` as the game's `qsort` does, with `cmp(x, y)` answering below, at or above zero.
pub fn bsd_qsort<T: Copy>(a: &mut [T], cmp: &mut impl FnMut(&T, &T) -> Ordering) {
    sort(a, 0, a.len(), cmp);
}

fn sort<T: Copy>(
    a: &mut [T],
    mut base: usize,
    mut n: usize,
    cmp: &mut impl FnMut(&T, &T) -> Ordering,
) {
    loop {
        if n < 7 {
            insertion(a, base, n, cmp);
            return;
        }
        let mut pm = base + n / 2;
        let pn = base + n - 1;
        if n >= 8 {
            if n > 40 {
                let d = n / 8;
                let l = med3(a, base, base + d, base + 2 * d, cmp);
                let m = med3(a, pm - d, pm, pm + d, cmp);
                let r = med3(a, pn - 2 * d, pn - d, pn, cmp);
                pm = med3(a, l, m, r, cmp);
            } else {
                pm = med3(a, base, pm, pn, cmp);
            }
        }
        a.swap(base, pm);
        let (mut pa, mut pb) = (base + 1, base + 1);
        let (mut pc, mut pd) = (pn, pn);
        let mut swapped = false;
        'partition: loop {
            while pb <= pc {
                match cmp(&a[pb], &a[base]) {
                    Ordering::Greater => break,
                    Ordering::Equal => {
                        swapped = true;
                        a.swap(pa, pb);
                        pa += 1;
                    }
                    Ordering::Less => {}
                }
                pb += 1;
            }
            loop {
                if pc < pb {
                    break 'partition;
                }
                match cmp(&a[pc], &a[base]) {
                    Ordering::Less => break,
                    Ordering::Equal => {
                        swapped = true;
                        a.swap(pc, pd);
                        pd -= 1;
                    }
                    Ordering::Greater => {}
                }
                pc -= 1;
            }
            a.swap(pb, pc);
            swapped = true;
            pb += 1;
            pc -= 1;
        }
        if !swapped {
            insertion(a, base, n, cmp);
            return;
        }
        let end = base + n;
        let r = (pa - base).min(pb - pa);
        vecswap(a, base, pb - r, r);
        let r = (pd - pc).min(end - pd - 1);
        vecswap(a, pb, end - r, r);
        if pb - pa > 1 {
            sort(a, base, pb - pa, cmp);
        }
        if pd - pc <= 1 {
            return;
        }
        n = pd - pc;
        base = end - n;
    }
}

/// `for (pm = base + 1; pm < base + n; pm++) for (pl = pm; pl > base && cmp(pl - 1, pl) > 0;
/// pl--) swap(pl, pl - 1);`.
fn insertion<T: Copy>(
    a: &mut [T],
    base: usize,
    n: usize,
    cmp: &mut impl FnMut(&T, &T) -> Ordering,
) {
    for pm in base + 1..base + n {
        let mut pl = pm;
        while pl > base && cmp(&a[pl - 1], &a[pl]) == Ordering::Greater {
            a.swap(pl, pl - 1);
            pl -= 1;
        }
    }
}

/// The median of `a[x]`, `a[y]`, `a[z]`, in the game's compare order.
fn med3<T: Copy>(
    a: &[T],
    x: usize,
    y: usize,
    z: usize,
    cmp: &mut impl FnMut(&T, &T) -> Ordering,
) -> usize {
    if cmp(&a[x], &a[y]) != Ordering::Less {
        if cmp(&a[y], &a[z]) == Ordering::Greater {
            y
        } else if cmp(&a[x], &a[z]) == Ordering::Less {
            x
        } else {
            z
        }
    } else if cmp(&a[y], &a[z]) == Ordering::Less {
        y
    } else if cmp(&a[x], &a[z]) == Ordering::Less {
        z
    } else {
        x
    }
}

/// Exchange the `n` elements at `x` with those at `y` (the ranges never overlap).
fn vecswap<T: Copy>(a: &mut [T], x: usize, y: usize, n: usize) {
    for i in 0..n {
        a.swap(x + i, y + i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_total_order_sorts() {
        let mut seed = 0x1234_5678u32;
        for n in 0..300 {
            let mut v: Vec<u32> = (0..n)
                .map(|_| {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    seed >> 20
                })
                .collect();
            let mut want = v.clone();
            want.sort();
            bsd_qsort(&mut v, &mut |a, b| a.cmp(b));
            assert_eq!(v, want, "n {n}");
        }
    }
}
