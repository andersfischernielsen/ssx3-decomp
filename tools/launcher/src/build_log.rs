use iced::widget::{container, scrollable, text};
use iced::{Element, Font, Length};

const HISTORY: usize = 32 * 1024;
const LINE_HEIGHT: f32 = 17.0;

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

    fn display(&self) -> String {
        String::from_utf8_lossy(&self.0)
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .trim_end_matches('\n')
            .to_owned()
    }

    pub fn view<Message: 'static>(&self) -> Element<'_, Message> {
        container(
            scrollable(
                text(self.display())
                    .font(Font::MONOSPACE)
                    .size(13)
                    .line_height(iced::Pixels(LINE_HEIGHT)),
            )
            .anchor_bottom()
            .width(Length::Fill)
            .height(3.0 * LINE_HEIGHT),
        )
        .padding(4)
        .style(container::rounded_box)
        .into()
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
