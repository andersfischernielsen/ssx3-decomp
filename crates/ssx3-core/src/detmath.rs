//! `pow`, `powf`, `acos` and `cos` for the per-tick rate scaling whose result the game keeps.
//! In an online session ([`crate::session`]) they come from the `libm` crate, so both players'
//! games get the same bits: Apple's and glibc's `powf` round some inputs 1 ULP apart, which split
//! an arm64 and an x86-64 race. Offline they are the platform's, so offline play is unchanged.

use crate::session;

#[inline]
pub fn powf(x: f32, y: f32) -> f32 {
    if session::on() {
        libm::powf(x, y)
    } else {
        x.powf(y)
    }
}

#[inline]
pub fn pow(x: f64, y: f64) -> f64 {
    pow_in(session::on(), x, y)
}

/// [`pow`] as in an online session (`online`) or offline, whatever the session is now.
#[inline]
pub fn pow_in(online: bool, x: f64, y: f64) -> f64 {
    if online {
        libm::pow(x, y)
    } else {
        x.powf(y)
    }
}

#[inline]
pub fn acos(x: f64) -> f64 {
    if session::on() {
        libm::acos(x)
    } else {
        x.acos()
    }
}

#[inline]
pub fn cos(x: f64) -> f64 {
    if session::on() {
        libm::cos(x)
    } else {
        x.cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hint::black_box;

    /// Offline the platform's functions, in an online session libm's.
    #[test]
    fn platform_offline_libm_online() {
        // `black_box`: calls with constant arguments are folded at build time.
        let (x, y) = (black_box(f32::from_bits(0x3f75_559d)), black_box(0.5f32));
        let (d, e, a) = (black_box(0.956f64), black_box(0.25f64), black_box(0.3f64));
        assert!(!session::on());
        assert_eq!(powf(x, y).to_bits(), x.powf(y).to_bits());
        assert_eq!(pow(d, e).to_bits(), d.powf(e).to_bits());
        assert_eq!(acos(a).to_bits(), a.acos().to_bits());
        assert_eq!(cos(a).to_bits(), a.cos().to_bits());
        session::set(true);
        let online = (powf(x, y), pow(d, e), acos(a), cos(a));
        session::set(false);
        assert_eq!(online.0.to_bits(), 0x3f7a_9c48);
        assert_eq!(online.1.to_bits(), libm::pow(d, e).to_bits());
        assert_eq!(online.2.to_bits(), libm::acos(a).to_bits());
        assert_eq!(online.3.to_bits(), libm::cos(a).to_bits());
    }
}
