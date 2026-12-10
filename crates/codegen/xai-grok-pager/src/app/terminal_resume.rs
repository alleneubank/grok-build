//! OSC 7577 lets a compatible terminal restore the selected Grok session.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{PagerArgs, app_view::AppView};

const MAX_SEQUENCE_BYTES: usize = 2048;

pub(super) fn supports_launch(args: &PagerArgs) -> bool {
    // The resume command uses the local Build entry point and cannot replay
    // launch-only permission and tool overrides.
    !args.chat()
        && args.sandbox.is_none()
        && args.permission_mode_flag.is_none()
        && args.allow_rules.is_empty()
        && args.deny_rules.is_empty()
        && args.cli_tools.is_none()
        && args.cli_disallowed_tools.is_none()
        && !args.disable_web_search
        && !args.no_subagents
}

pub(super) struct Reporter {
    token: String,
    reported: Option<(Uuid, String)>,
}

impl Reporter {
    pub(super) fn new(token: String) -> Option<Self> {
        let valid = (22..=64).contains(&token.len())
            && token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
        valid.then_some(Self {
            token,
            reported: None,
        })
    }

    pub(super) fn refresh(&mut self, app: &AppView) {
        let target = app.active_agent().and_then(|agent| {
            let session = &agent.session;
            let id = Uuid::try_parse(session.session_id.as_ref()?.0.as_ref()).ok()?;
            let cwd = if session.cwd.as_os_str().is_empty() {
                &app.cwd
            } else {
                &session.cwd
            };
            Some((id, cwd.as_path()))
        });
        let Some((id, cwd)) = target else {
            self.clear(app);
            return;
        };
        if self
            .reported
            .as_ref()
            .is_some_and(|(prior_id, prior_cwd)| *prior_id == id && Path::new(prior_cwd) == cwd)
        {
            return;
        }

        if let Some(cwd) = cwd.to_str().filter(|cwd_text| {
            cwd.is_absolute()
                && cwd_text.len() <= MAX_SEQUENCE_BYTES
                && !cwd_text.chars().any(char::is_control)
        }) {
            let grok = STANDARD.encode("grok");
            let resume = STANDARD.encode("--resume");
            let uuid = STANDARD.encode(id.to_string());
            let cwd_base64 = STANDARD.encode(cwd);
            let fields = format!("argv={grok},{resume},{uuid}:cwd={cwd_base64}");
            if let Some(sequence) = self.sequence(&fields) {
                app.escape_writer.emit(sequence);
                self.reported = Some((id, cwd.to_owned()));
                return;
            }
        }

        self.clear(app);
    }

    pub(super) fn clear(&mut self, app: &AppView) {
        if self.reported.is_some()
            && let Some(sequence) = self.sequence("clear=1")
        {
            app.escape_writer.emit(sequence);
            self.reported = None;
        }
    }

    fn sequence(&self, fields: &str) -> Option<String> {
        let time = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let pid = std::process::id();
        let body = format!("pid={pid}:time={time}:{fields}");
        let mut mac = Sha256::new();
        mac.update(body.as_bytes());
        mac.update(b":");
        mac.update(self.token.as_bytes());
        let sequence = format!("\x1b]7577;{body}:mac={:x}\x1b\\", mac.finalize());
        (sequence.len() <= MAX_SEQUENCE_BYTES).then_some(sequence)
    }
}
