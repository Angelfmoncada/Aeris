//! Push-to-talk as a toggle. Platform hotkeys only report presses (`host.hotkey` always arrives
//! with `pressed: true`), so one press starts a voice stream and the next one stops it, whether
//! the stream was started by the shortcut or by the UI.

#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum State {
    #[default]
    Idle,
    /// `voice.start` is on its way; a second press while waiting asks to stop right after.
    Starting { stop_requested: bool },
    /// A stream is open. `mic_seen` turns true once the host reports the microphone open, so
    /// the microphone closing afterwards means the stream ended on its own.
    Active { stream_id: String, mic_seen: bool },
}

/// What the shell must do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PttCommand {
    Start,
    Stop(String),
    Nothing,
}

#[derive(Debug, Default)]
pub struct PushToTalk {
    state: State,
}

impl PushToTalk {
    /// The push-to-talk shortcut was pressed.
    pub fn toggle(&mut self) -> PttCommand {
        match &self.state {
            State::Idle => {
                self.state = State::Starting {
                    stop_requested: false,
                };
                PttCommand::Start
            }
            State::Starting { stop_requested } => {
                self.state = State::Starting {
                    stop_requested: !*stop_requested,
                };
                PttCommand::Nothing
            }
            State::Active { stream_id, .. } => {
                let stream_id = stream_id.clone();
                self.state = State::Idle;
                PttCommand::Stop(stream_id)
            }
        }
    }

    /// `voice.start` succeeded (from the shortcut or from the UI).
    pub fn started(&mut self, stream_id: String) -> PttCommand {
        if matches!(
            self.state,
            State::Starting {
                stop_requested: true
            }
        ) {
            self.state = State::Idle;
            return PttCommand::Stop(stream_id);
        }
        self.state = State::Active {
            stream_id,
            mic_seen: false,
        };
        PttCommand::Nothing
    }

    /// `voice.start` failed.
    pub fn start_failed(&mut self) {
        self.state = State::Idle;
    }

    /// `voice.stop` was sent for this stream (from the UI).
    pub fn stopped(&mut self, stream_id: &str) {
        if matches!(&self.state, State::Active { stream_id: active, .. } if active == stream_id) {
            self.state = State::Idle;
        }
    }

    /// The host reported the microphone state.
    pub fn mic_changed(&mut self, mic_active: bool) {
        if let State::Active {
            stream_id,
            mic_seen,
        } = &self.state
        {
            if mic_active && !mic_seen {
                self.state = State::Active {
                    stream_id: stream_id.clone(),
                    mic_seen: true,
                };
            } else if !mic_active && *mic_seen {
                self.state = State::Idle;
            }
        }
    }

    #[cfg(test)]
    pub fn is_idle(&self) -> bool {
        self.state == State::Idle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presses_alternate_between_start_and_stop() {
        let mut ptt = PushToTalk::default();
        assert_eq!(ptt.toggle(), PttCommand::Start);
        assert_eq!(ptt.started("s1".into()), PttCommand::Nothing);
        assert_eq!(ptt.toggle(), PttCommand::Stop("s1".into()));
        assert!(ptt.is_idle());
        assert_eq!(ptt.toggle(), PttCommand::Start);
    }

    #[test]
    fn a_press_while_starting_stops_as_soon_as_the_stream_exists() {
        let mut ptt = PushToTalk::default();
        assert_eq!(ptt.toggle(), PttCommand::Start);
        assert_eq!(ptt.toggle(), PttCommand::Nothing);
        assert_eq!(ptt.started("s1".into()), PttCommand::Stop("s1".into()));
        assert!(ptt.is_idle());

        // Pressing twice while starting cancels the stop request.
        assert_eq!(ptt.toggle(), PttCommand::Start);
        assert_eq!(ptt.toggle(), PttCommand::Nothing);
        assert_eq!(ptt.toggle(), PttCommand::Nothing);
        assert_eq!(ptt.started("s2".into()), PttCommand::Nothing);
        assert_eq!(ptt.toggle(), PttCommand::Stop("s2".into()));
    }

    #[test]
    fn failures_and_ui_actions_keep_the_state_true() {
        let mut ptt = PushToTalk::default();
        assert_eq!(ptt.toggle(), PttCommand::Start);
        ptt.start_failed();
        assert!(ptt.is_idle());

        // Started from the UI: the shortcut then stops it.
        assert_eq!(ptt.started("ui1".into()), PttCommand::Nothing);
        ptt.stopped("other");
        assert!(!ptt.is_idle());
        ptt.stopped("ui1");
        assert!(ptt.is_idle());
    }

    #[test]
    fn the_microphone_closing_ends_the_stream() {
        let mut ptt = PushToTalk::default();
        ptt.toggle();
        ptt.started("s1".into());
        ptt.mic_changed(false);
        assert!(
            !ptt.is_idle(),
            "closed before it ever opened: still starting up"
        );
        ptt.mic_changed(true);
        ptt.mic_changed(true);
        assert!(!ptt.is_idle());
        ptt.mic_changed(false);
        assert!(ptt.is_idle());
        assert_eq!(ptt.toggle(), PttCommand::Start);
    }
}
