const HISTORY: usize = 32 * 1024;

/// The tail of the build output, as the launcher shows it.
#[derive(Default)]
pub struct BuildLog(Vec<u8>);

impl BuildLog {
    pub fn append(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
        let excess = self.0.len().saturating_sub(HISTORY);
        if excess > 0 {
            self.0.drain(..excess);
        }
    }

    pub fn display(&self) -> String {
        String::from_utf8_lossy(&self.0)
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .trim_end_matches('\n')
            .to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_chunks_preserve_unicode_progress_and_recent_history() {
        let mut log = BuildLog::default();
        log.append(&vec![b'x'; HISTORY]);
        log.append(b"\rstep \xe2");
        log.append(b"\x9c\x93\r\nfinished\n");
        assert_eq!(log.0.len(), HISTORY);
        assert!(log.display().ends_with("\nstep ✓\nfinished"));
    }
}
