//! Narration: one line shape for every check decision, refusal, transition,
//! and external command. Spec section 10.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LogType {
    State,
    Starting,
    Progress,
    Completed,
    Warning,
    Failure,
    Critical,
    Debug,
}

impl LogType {
    pub fn name(self) -> &'static str {
        match self {
            LogType::State => "STATE",
            LogType::Starting => "STARTING",
            LogType::Progress => "PROGRESS",
            LogType::Completed => "COMPLETED",
            LogType::Warning => "WARNING",
            LogType::Failure => "FAILURE",
            LogType::Critical => "CRITICAL",
            LogType::Debug => "DEBUG",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Narration {
    pub log_type: LogType,
    /// RFC 3339, UTC.
    pub time: String,
    /// The operation name, such as `md.create`.
    pub subject: String,
    pub message: String,
}

impl Narration {
    /// `STATE: 2026-12-28T09:14:02Z - md.create - ~~~ message ~~~`
    pub fn line(&self) -> String {
        let message = Self::escape(&self.message);
        format!("{}: {} - {} - ~~~ {message} ~~~", self.log_type.name(), self.time, self.subject)
    }

    /// Backend output is untrusted: control characters never reach a terminal
    /// or a log line raw.
    pub fn escape(text: &str) -> String {
        text.chars().map(|c| if c.is_control() { format!("\\x{:02x}", c as u32) } else { c.to_string() }).collect()
    }

    /// Serials are shortened in narration: the last four characters.
    pub fn shorten_serial(serial: &str) -> String {
        let tail: String = serial.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
        if serial.chars().count() > 4 { format!("…{tail}") } else { tail }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_matches_the_spec_shape_and_escapes_controls() {
        let n = Narration {
            log_type: LogType::State,
            time: "2026-12-28T09:14:02Z".into(),
            subject: "md.create".into(),
            message: "fifty-l0 verified as md127 by UUID 3bb187c5 after 2.1 s".into(),
        };
        assert_eq!(
            n.line(),
            "STATE: 2026-12-28T09:14:02Z - md.create - ~~~ fifty-l0 verified as md127 by UUID 3bb187c5 after 2.1 s ~~~"
        );
        assert_eq!(Narration::escape("a\x1b[31mb\n"), "a\\x1b[31mb\\x0a");
        assert_eq!(Narration::shorten_serial("S6B0NL0W123456"), "…3456");
    }
}
