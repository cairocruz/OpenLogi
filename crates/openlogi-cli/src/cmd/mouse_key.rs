//! `openlogi mouse-key`: print the configuration key of the connected mouse,
//! so an installer writes its config template for the user's own mouse
//! instead of the one it shipped with.
//!
//! The key carries the mouse's serial, which `api devices` deliberately keeps
//! out of its JSON: this command prints it only to whoever asks for it.

use std::process::ExitCode;

use clap::Args;
use openlogi_core::device::{DeviceInventory, DeviceKind};
use openlogi_core::device_order::DeviceIdentity;
use openlogi_ipc::InventoryHealth;
use tarpc::context;

use crate::agent;

/// Arguments for `openlogi mouse-key`.
#[derive(Debug, Args)]
pub struct MouseKeyArgs {}

/// Print the key, or say on stderr why there is none and fail: no agent, an
/// inventory still scanning, or no mouse it could identify.
pub async fn run(_: MouseKeyArgs) -> ExitCode {
    let client = match agent::connect().await {
        Ok(client) => client,
        Err(error) => {
            eprintln!("no agent to ask: {error}");
            return ExitCode::FAILURE;
        }
    };
    let snapshot = match agent::call(client.snapshot(context::current())).await {
        Ok(snapshot) => snapshot,
        Err(failure) => {
            eprintln!("the agent did not answer: {failure:?}");
            return ExitCode::FAILURE;
        }
    };
    if snapshot.status.inventory != InventoryHealth::Ready {
        eprintln!("the agent is still looking for devices");
        return ExitCode::FAILURE;
    }
    if let Some(key) = preferred_mouse_key(&snapshot.inventory) {
        println!("{key}");
        ExitCode::SUCCESS
    } else {
        eprintln!("no connected mouse the agent could identify");
        ExitCode::FAILURE
    }
}

/// The key of the mouse a template is for: an online mouse or trackball that
/// reported an identity, the first with haptic feedback (an MX Master 4)
/// ahead of any other.
fn preferred_mouse_key(inventory: &[DeviceInventory]) -> Option<String> {
    let mice: Vec<(bool, String)> = inventory
        .iter()
        .flat_map(|inventory| &inventory.paired)
        .filter(|device| {
            device.online && matches!(device.kind, DeviceKind::Mouse | DeviceKind::Trackball)
        })
        .filter_map(|device| {
            let model = device.model_info.as_ref()?;
            let key = DeviceIdentity::from_parts(model.serial_number.as_deref(), model.unit_id)
                .config_key()?;
            let haptic = device
                .capabilities
                .as_ref()
                .is_some_and(|capabilities| capabilities.haptic_feedback);
            Some((haptic, key))
        })
        .collect();
    mice.iter()
        .find(|(haptic, _)| *haptic)
        .or_else(|| mice.first())
        .map(|(_, key)| key.clone())
}

#[cfg(test)]
mod tests {
    use super::preferred_mouse_key;
    use openlogi_core::device::{
        Capabilities, DeviceInventory, DeviceKind, DeviceModelInfo, DeviceTransports, PairedDevice,
        ReceiverInfo,
    };

    fn device(slot: u8, kind: DeviceKind, serial: &str, haptic: bool) -> PairedDevice {
        PairedDevice {
            slot,
            codename: None,
            wpid: None,
            kind,
            online: true,
            battery: None,
            model_info: Some(DeviceModelInfo {
                entity_count: 1,
                serial_number: Some(serial.into()),
                unit_id: [1, 2, 3, slot],
                transports: DeviceTransports::default(),
                model_ids: [0; 3],
                extended_model_id: 0,
            }),
            capabilities: Some(Capabilities {
                haptic_feedback: haptic,
                ..Capabilities::default()
            }),
            settings_revision: 0,
            hidpp10: false,
        }
    }

    fn inventory(paired: Vec<PairedDevice>) -> Vec<DeviceInventory> {
        vec![DeviceInventory {
            receiver: ReceiverInfo {
                name: "Receiver".into(),
                vendor_id: 0x046d,
                product_id: 0xc548,
                unique_id: Some("receiver".into()),
            },
            paired,
        }]
    }

    #[test]
    fn the_mouse_with_haptics_is_picked_over_one_found_first() {
        let inventory = inventory(vec![
            device(1, DeviceKind::Keyboard, "keys", true),
            device(2, DeviceKind::Mouse, "plain", false),
            device(3, DeviceKind::Mouse, "mxmaster4", true),
        ]);
        assert_eq!(
            preferred_mouse_key(&inventory).as_deref(),
            Some("serial:mxmaster4")
        );
    }

    #[test]
    fn any_identified_mouse_will_do_and_an_offline_one_will_not() {
        let mut offline = device(3, DeviceKind::Mouse, "away", true);
        offline.online = false;
        let inventory = inventory(vec![
            offline,
            device(4, DeviceKind::Trackball, "ball", false),
        ]);
        assert_eq!(
            preferred_mouse_key(&inventory).as_deref(),
            Some("serial:ball")
        );
    }

    #[test]
    fn no_mouse_is_no_key() {
        let mut unidentified = device(2, DeviceKind::Mouse, "x", true);
        unidentified.model_info = None;
        let inventory = inventory(vec![
            device(1, DeviceKind::Keyboard, "keys", false),
            unidentified,
        ]);
        assert_eq!(preferred_mouse_key(&inventory), None);
    }
}
