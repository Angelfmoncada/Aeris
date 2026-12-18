//! Platform-neutral part of the Aeris native host: the [`Desktop`] trait every OS adapter
//! implements, and the pure logic shared by all of them (keys, coordinates, element
//! revalidation, host policy, pixels, settle detection).

pub mod apps;
pub mod audio;
pub mod desktop;
pub mod elements;
pub mod geometry;
pub mod keys;
pub mod pixels;
pub mod policy;
pub mod settle;
pub mod store;

pub use audio::{AudioDevice, MicEvent, MicSink, MicStream, PlaybackQueue, SpeakerStream};
pub use desktop::{
    Desktop, DesktopEvent, ElementOp, ErrorKind, EventSink, PlatformError, TreeLimits,
};
pub use elements::{ElementProbe, Revalidation, revalidate};
pub use keys::{Key, KeyCombo, Modifier, NamedKey};
pub use pixels::Bgra;
pub use policy::{HostPolicy, InterruptState, Refusal};
