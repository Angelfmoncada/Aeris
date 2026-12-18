//! Choosing the microphone and the speaker (docs/ui-bridge.md §3.2): the host's device lists
//! for the settings, the check of a new choice against them before it is saved, and handing the
//! saved choice to the host.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use aeris_host::{AudioDevice, HostError, HostHandle};
use serde::Serialize;
use tokio::sync::Mutex;

use crate::config::DesktopConfig;
use crate::error::BridgeError;
use crate::state::HOST_NOT_RUNNING;

/// Longest wait for one device list. Listing is local and normally takes milliseconds; a driver
/// that hangs must not keep the settings waiting.
pub const LIST_LIMIT: Duration = Duration::from_secs(5);

/// A settings update checked its device against a host that is no longer the linked one.
const RESTARTED: &str = "Aeris restarted while checking the device; try again";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Microphone,
    Speaker,
}

impl DeviceKind {
    pub const ALL: [DeviceKind; 2] = [DeviceKind::Microphone, DeviceKind::Speaker];

    /// The `DesktopConfig` setting that stores the choice.
    pub fn setting(self) -> &'static str {
        match self {
            Self::Microphone => "microphone",
            Self::Speaker => "speaker",
        }
    }

    fn plural(self) -> &'static str {
        match self {
            Self::Microphone => "microphones",
            Self::Speaker => "speakers",
        }
    }

    /// The saved choice of this kind; `None` follows the system default.
    pub fn chosen(self, config: &DesktopConfig) -> Option<&str> {
        match self {
            Self::Microphone => config.microphone.as_deref(),
            Self::Speaker => config.speaker.as_deref(),
        }
    }
}

/// What the host reported for one kind of device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listing {
    /// No host is running.
    NoHost,
    /// The host cannot use this kind of device on this computer; the reason says why.
    Unavailable(String),
    /// The list did not arrive in time (a slow or stuck driver).
    TimedOut,
    Devices(Vec<AudioDevice>),
}

/// Why `audio_devices` has no list of a kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    /// The host cannot list this kind of device on this computer.
    Unsupported,
    /// The host is not running.
    HostStopped,
    /// The list did not arrive in time; asking again later may work.
    Timeout,
}

impl Listing {
    /// The devices, or why there is no list to choose from.
    pub fn into_parts(self) -> (Option<Vec<AudioDevice>>, Option<Missing>) {
        match self {
            Self::Devices(devices) => (Some(devices), None),
            Self::NoHost => (None, Some(Missing::HostStopped)),
            Self::Unavailable(_) => (None, Some(Missing::Unsupported)),
            Self::TimedOut => (None, Some(Missing::Timeout)),
        }
    }

    /// Accepts `id` only when it names a device of this list.
    pub fn require(&self, kind: DeviceKind, id: &str) -> Result<(), BridgeError> {
        match self {
            Self::Devices(devices) if devices.iter().any(|device| device.id == id) => Ok(()),
            Self::Devices(_) => Err(BridgeError::invalid_params(format!(
                "the chosen {} is not connected: choose one from the list or the system default",
                kind.setting()
            ))),
            Self::Unavailable(reason) => Err(BridgeError::invalid_params(format!(
                "Aeris cannot use {} on this computer: {reason}",
                kind.plural()
            ))),
            Self::NoHost => Err(BridgeError::invalid_params(format!(
                "the {} cannot be checked: {HOST_NOT_RUNNING}",
                kind.setting()
            ))),
            Self::TimedOut => Err(BridgeError::timeout(format!(
                "the {} could not be listed in time; try again",
                kind.plural()
            ))),
        }
    }
}

/// Result of `audio_devices`. A list is `null` when it cannot be had now, and its reason says
/// why; a reason is `null` when its list is there. Each kind stands on its own: one that fails
/// or is slow never hides the other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AudioDevices {
    pub microphones: Option<Vec<AudioDevice>>,
    pub speakers: Option<Vec<AudioDevice>>,
    pub microphones_reason: Option<Missing>,
    pub speakers_reason: Option<Missing>,
}

impl AudioDevices {
    pub fn new(microphones: Listing, speakers: Listing) -> Self {
        let (microphones, microphones_reason) = microphones.into_parts();
        let (speakers, speakers_reason) = speakers.into_parts();
        Self {
            microphones,
            speakers,
            microphones_reason,
            speakers_reason,
        }
    }
}

/// Where the shell lists devices: one listing of each kind at a time. The host lists on a
/// blocking thread that nothing can stop, so a driver that hangs keeps that thread; calls that
/// arrive meanwhile wait for their turn (within their own limit) instead of starting another, and
/// a stuck driver never holds more than one thread per kind.
#[derive(Debug, Default)]
pub struct DeviceLists {
    microphones: Arc<Mutex<()>>,
    speakers: Arc<Mutex<()>>,
}

impl DeviceLists {
    fn turn(&self, kind: DeviceKind) -> Arc<Mutex<()>> {
        Arc::clone(match kind {
            DeviceKind::Microphone => &self.microphones,
            DeviceKind::Speaker => &self.speakers,
        })
    }

    /// One list, waiting at most `limit` in all (for the turn and for the answer). `start`
    /// begins the listing once it is this call's turn; the listing keeps the turn until it really
    /// ends, even when this call stops waiting first.
    pub async fn list<F, Fut>(&self, kind: DeviceKind, start: F, limit: Duration) -> Listing
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Vec<AudioDevice>, HostError>> + Send + 'static,
    {
        let turn = self.turn(kind);
        let listed = async move {
            let held = turn.lock_owned().await;
            let listing = start();
            tokio::spawn(async move {
                let devices = listing.await;
                drop(held);
                devices
            })
            .await
        };
        match tokio::time::timeout(limit, listed).await {
            Ok(Ok(Ok(devices))) => Listing::Devices(devices),
            Ok(Ok(Err(error))) => {
                tracing::debug!("the host cannot list {}: {error}", kind.plural());
                Listing::Unavailable(error.to_string())
            }
            Ok(Err(error)) => {
                tracing::warn!("listing the {} failed: {error}", kind.plural());
                Listing::Unavailable(error.to_string())
            }
            Err(_) => {
                tracing::warn!("the {} were not listed within {limit:?}", kind.plural());
                Listing::TimedOut
            }
        }
    }

    /// The linked host's current list of one kind of device, waiting at most [`LIST_LIMIT`].
    pub async fn host_listing(&self, host: Option<&Arc<HostHandle>>, kind: DeviceKind) -> Listing {
        let Some(host) = host.map(Arc::clone) else {
            return Listing::NoHost;
        };
        match kind {
            DeviceKind::Microphone => {
                let start = move || async move { host.microphones().await };
                self.list(kind, start, LIST_LIMIT).await
            }
            DeviceKind::Speaker => {
                let start = move || async move { host.speakers().await };
                self.list(kind, start, LIST_LIMIT).await
            }
        }
    }
}

/// The device of this kind that `next` picks in place of `current`'s choice. `None` when the
/// choice stays the same or goes back to the system default: neither needs a check.
pub fn newly_chosen<'a>(
    kind: DeviceKind,
    current: &DesktopConfig,
    next: &'a DesktopConfig,
) -> Option<&'a str> {
    let chosen = kind.chosen(next);
    if chosen == kind.chosen(current) {
        None
    } else {
        chosen
    }
}

/// Device ids that a settings update picks and that were found in the host's lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckedChoices {
    microphone: Option<String>,
    speaker: Option<String>,
}

impl CheckedChoices {
    fn get(&self, kind: DeviceKind) -> Option<&str> {
        match kind {
            DeviceKind::Microphone => self.microphone.as_deref(),
            DeviceKind::Speaker => self.speaker.as_deref(),
        }
    }

    fn is_empty(&self) -> bool {
        self.microphone.is_none() && self.speaker.is_none()
    }

    fn insert(&mut self, kind: DeviceKind, id: &str) {
        let slot = match kind {
            DeviceKind::Microphone => &mut self.microphone,
            DeviceKind::Speaker => &mut self.speaker,
        };
        *slot = Some(id.to_string());
    }

    /// Refuses an update that would save a device nobody checked, because the settings changed
    /// between the check and the save. Runs inside the settings update, so it sees the settings
    /// that are actually replaced.
    pub fn cover(&self, current: &DesktopConfig, next: &DesktopConfig) -> Result<(), String> {
        for kind in DeviceKind::ALL {
            if let Some(id) = newly_chosen(kind, current, next)
                && self.get(kind) != Some(id)
            {
                return Err(format!(
                    "the {} setting changed while the device was being checked; try again",
                    kind.setting()
                ));
            }
        }
        Ok(())
    }

    /// Refuses to save checked devices when the host that listed them (`checked_with`) is no
    /// longer the `linked` one: Aeris restarted meanwhile, and its new host was never asked.
    /// Runs inside the settings update, with the host linked at that moment.
    pub fn require_same_host<T>(
        &self,
        checked_with: Option<&Arc<T>>,
        linked: Option<&Arc<T>>,
    ) -> Result<(), String> {
        let same = match (checked_with, linked) {
            (Some(checked_with), Some(linked)) => Arc::ptr_eq(checked_with, linked),
            (None, None) => true,
            _ => false,
        };
        if self.is_empty() || same {
            Ok(())
        } else {
            Err(RESTARTED.to_string())
        }
    }
}

/// Checks each device that `preview` newly picks (compared with `current`) against the host's
/// current list of that kind, from `list`; both kinds are listed at the same time. Nothing is
/// saved when a check fails.
pub async fn check_choices<F, Fut>(
    current: &DesktopConfig,
    preview: &DesktopConfig,
    list: F,
) -> Result<CheckedChoices, BridgeError>
where
    F: Fn(DeviceKind) -> Fut,
    Fut: Future<Output = Listing>,
{
    let lookup = |kind| {
        let listing = newly_chosen(kind, current, preview).map(|_| list(kind));
        async move {
            match listing {
                Some(listing) => Some(listing.await),
                None => None,
            }
        }
    };
    let (microphones, speakers) =
        tokio::join!(lookup(DeviceKind::Microphone), lookup(DeviceKind::Speaker));
    let mut checked = CheckedChoices::default();
    for (kind, listing) in DeviceKind::ALL.into_iter().zip([microphones, speakers]) {
        if let (Some(id), Some(listing)) = (newly_chosen(kind, current, preview), listing) {
            listing.require(kind, id)?;
            checked.insert(kind, id);
        }
    }
    Ok(checked)
}

/// The choices to hand to the host: all of them when it starts (`previous` is `None`), only the
/// changed ones after a settings update.
pub fn to_apply(
    previous: Option<&DesktopConfig>,
    current: &DesktopConfig,
) -> Vec<(DeviceKind, Option<String>)> {
    DeviceKind::ALL
        .into_iter()
        .filter(|kind| {
            previous.is_none_or(|previous| kind.chosen(previous) != kind.chosen(current))
        })
        .map(|kind| (kind, kind.chosen(current).map(String::from)))
        .collect()
}

/// Hands the choices of [`to_apply`] to the host, which uses them from the next recording or
/// spoken reply on.
pub fn apply(host: &HostHandle, previous: Option<&DesktopConfig>, current: &DesktopConfig) {
    for (kind, device) in to_apply(previous, current) {
        match kind {
            DeviceKind::Microphone => host.set_microphone(device),
            DeviceKind::Speaker => host.set_speaker(device),
        }
    }
}

#[cfg(test)]
mod tests;
