//! What lighting writes learned about a device that has a channel to itself,
//! so the next write need not ask again.
//!
//! Without it every write re-read the feature table, the unit ID and the
//! effect listing: around nine requests before the first change, each one a
//! wait on a Bluetooth keyboard idling between connection events, together
//! enough to run a write past its deadline. Only a channel to the HID++
//! self-index (a device over USB or Bluetooth) is remembered: a receiver slot
//! can be re-paired with another device, whose lease must name the device
//! that answers.
//!
//! Entries hold their channel weakly, as the haptics location does: a `Weak`
//! cannot pin a retired channel, and the allocation it keeps cannot be
//! recycled into a false match.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use hidpp::channel::HidppChannel;

use crate::DIRECT_DEVICE_INDEX;
use crate::write::WriteError;

/// What one device's `0x8071` engine showed: where the feature sits, the
/// unit ID the device reported, and where each probed effect is listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct KnownRgb {
    pub(super) feature_index: u8,
    pub(super) unit: Option<[u8; 4]>,
    listings: Vec<Listing>,
}

/// Where every cluster lists one effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Listing {
    pub(super) effect: u16,
    /// `(cluster, effect index)` for every cluster that offers the effect.
    pub(super) effects: Vec<(u8, u8)>,
    pub(super) complete: bool,
}

impl KnownRgb {
    /// Where `effect` is listed, if a probe looked for it.
    pub(super) fn listing(&self, effect: u16) -> Option<&Listing> {
        self.listings
            .iter()
            .find(|listing| listing.effect == effect)
    }
}

struct Learned {
    channel: Weak<HidppChannel>,
    /// `0x8070` answered as missing.
    no_color_effects: bool,
    rgb: Option<KnownRgb>,
}

static LEARNED: Mutex<Vec<Learned>> = Mutex::new(Vec::new());

fn learned() -> MutexGuard<'static, Vec<Learned>> {
    LEARNED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn is_for(entry: &Learned, channel: &Arc<HidppChannel>) -> bool {
    entry
        .channel
        .upgrade()
        .is_some_and(|live| Arc::ptr_eq(&live, channel))
}

/// Apply `change` to what is known of `channel`, starting an entry if there is
/// none. Nothing for a receiver slot.
fn learn(channel: &Arc<HidppChannel>, index: u8, change: impl FnOnce(&mut Learned)) {
    if index != DIRECT_DEVICE_INDEX {
        return;
    }
    let mut learned = learned();
    learned.retain(|entry| entry.channel.strong_count() > 0);
    if let Some(entry) = learned.iter_mut().find(|entry| is_for(entry, channel)) {
        change(entry);
        return;
    }
    let mut entry = Learned {
        channel: Arc::downgrade(channel),
        no_color_effects: false,
        rgb: None,
    };
    change(&mut entry);
    learned.push(entry);
}

/// What `channel` showed of its `0x8071` engine, if a probe found one.
pub(super) fn rgb(channel: &Arc<HidppChannel>, index: u8) -> Option<KnownRgb> {
    if index != DIRECT_DEVICE_INDEX {
        return None;
    }
    learned()
        .iter()
        .find(|entry| is_for(entry, channel))
        .and_then(|entry| entry.rgb.clone())
}

/// Remember that `channel` keeps `0x8071` at `feature_index`, reported `unit`,
/// and lists an effect as `listing` says.
pub(super) fn remember_rgb(
    channel: &Arc<HidppChannel>,
    index: u8,
    feature_index: u8,
    unit: Option<[u8; 4]>,
    listing: Listing,
) {
    learn(channel, index, |entry| {
        let rgb = entry.rgb.get_or_insert_with(|| KnownRgb {
            feature_index,
            unit,
            listings: Vec::new(),
        });
        if rgb.feature_index != feature_index || rgb.unit != unit {
            *rgb = KnownRgb {
                feature_index,
                unit,
                listings: Vec::new(),
            };
        }
        rgb.listings.retain(|known| known.effect != listing.effect);
        rgb.listings.push(listing);
    });
}

/// Whether `channel` answered that it has no `0x8070`.
pub(super) fn lacks_color_effects(channel: &Arc<HidppChannel>, index: u8) -> bool {
    index == DIRECT_DEVICE_INDEX
        && learned()
            .iter()
            .any(|entry| is_for(entry, channel) && entry.no_color_effects)
}

/// Remember that `channel` answered that it has no `0x8070`.
pub(super) fn remember_no_color_effects(channel: &Arc<HidppChannel>, index: u8) {
    learn(channel, index, |entry| entry.no_color_effects = true);
}

/// Forget all of `channel` when `error` says what was learned may no longer
/// hold: the device refused a request, or answered one it should not have.
/// A timeout or a device out of reach says nothing about its features.
pub(super) fn after_error(channel: &Arc<HidppChannel>, error: &WriteError) {
    if matches!(
        error,
        WriteError::FeatureUnsupported { .. }
            | WriteError::Hidpp(_)
            | WriteError::HidppFeature { .. }
            | WriteError::UnsupportedResponse { .. }
    ) {
        learned().retain(|entry| !is_for(entry, channel));
    }
}
