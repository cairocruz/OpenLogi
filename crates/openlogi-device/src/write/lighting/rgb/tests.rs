use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use openlogi_core::color::Rgb;

use crate::channel::scripted::{ScriptedRawHidChannel, feature_error, scripted_channel};
use crate::write::lighting::rgb::{PowerModes, RgbControlLease};
use crate::write::{
    HidppFeatureErrorKind, HidppOperation, LightEffect, LightingMethod, LightingWrite, WriteError,
    release_rgb_control, rgb_control_kept,
};
use crate::{DeviceRoute, SharedChannel};
use hidpp::feature::rgb_effects::{EventsNotificationFlags, SwControlFlags};

fn write() -> LightingWrite {
    LightingWrite {
        method: LightingMethod::Auto,
        color: Rgb::new(0x17, 0x82, 0xc4),
        effect: LightEffect::Fixed,
    }
}

async fn device(
    respond: impl Fn(&[u8]) -> Option<Vec<u8>> + Send + Sync + 'static,
) -> (SharedChannel, crate::replay::ReplayChannelHandle) {
    let (raw, handle) = ScriptedRawHidChannel::with_dynamic_responder(respond);
    let channel = scripted_channel(raw).await;
    (
        SharedChannel::new(
            channel,
            DeviceRoute::Unifying {
                receiver_uid: "rgb-test".into(),
                slot: 3,
            },
        ),
        handle,
    )
}

// Nonzero pre-existing control/event flags catch restoring zero, clearing
// unrelated bits on claim, or mistakenly treating the claim as the snapshot.
// The snapshot holds the power modes (0x02): a steady colour hands them to
// the firmware, and an animation keeps them.
const PREVIOUS: [u8; 3] = [1, 0x82, 0x45];
const CLAIM: [u8; 3] = [1, 0x81, 0x45];
const ANIMATION_CLAIM: [u8; 3] = [1, 0x83, 0x45];
/// The control flags of a device whose clusters were already claimed over
/// [`PREVIOUS`].
const HELD: u8 = 0x83;

fn is_control(request: &[u8], payload: [u8; 3]) -> bool {
    request[2] == 8 && request[3] >> 4 == 5 && request[4..7] == payload
}

fn is_effect(request: &[u8]) -> bool {
    request[2] == 8 && request[3] >> 4 == 1
}

fn control_writes(reports: &[Vec<u8>]) -> Vec<&[u8]> {
    reports
        .iter()
        .filter(|r| r[2] == 8 && r[3] >> 4 == 5 && r[4] == 1)
        .map(|r| &r[4..7])
        .collect()
}

fn assert_no_fallback(reports: &[Vec<u8>]) {
    assert!(
        reports
            .iter()
            .all(|r| !(r[2] == 0 && r[3] >> 4 == 0 && r[4..6] == [0x80, 0x81])),
        "must not fall back after a claim"
    );
}

fn is_paint(request: &[u8]) -> bool {
    request[2] == 7 && request[3] >> 4 == 6
}

fn is_frame_end(request: &[u8]) -> bool {
    request[2] == 7 && request[3] >> 4 == 7
}

/// The unit ID [`response`] reports through `0x0003`.
const UNIT: [u8; 4] = [0xa1, 0xb2, 0xc3, 0xd4];
/// The unit ID of another device paired to the same receiver slot.
const OTHER_UNIT: [u8; 4] = [1, 2, 3, 4];

/// The lease a steady colour takes over `control` on `device`.
fn lease(control: u8, device: Option<[u8; 4]>) -> RgbControlLease {
    RgbControlLease {
        control: SwControlFlags::from_bits_retain(control),
        events: EventsNotificationFlags::from_bits_retain(PREVIOUS[2]),
        device,
        power: PowerModes::Firmware,
    }
}

fn is_unit_id_read(request: &[u8]) -> bool {
    request[2] == 9 && request[3] >> 4 == 0
}

/// `respond`, but the device reports `unit` as its unit ID, or has no
/// `0x0003` at all with `None`.
fn unit(
    respond: impl Fn(&[u8]) -> Option<Vec<u8>> + Send + Sync + 'static,
    unit: Option<[u8; 4]>,
) -> impl Fn(&[u8]) -> Option<Vec<u8>> + Send + Sync + 'static {
    move |request| {
        let mut reply = respond(request)?;
        match unit {
            None if request[2] == 0 && request[3] >> 4 == 0 && request[4..6] == [0, 3] => {
                reply[4] = 0;
            }
            Some(unit) if is_unit_id_read(request) => reply[5..9].copy_from_slice(&unit),
            _ => {}
        }
        Some(reply)
    }
}

/// Cluster 1 offers no Static effect, so `0x8071` alone cannot colour the
/// device; with `empty`, the device reports no clusters at all.
fn partial(empty: bool) -> impl Fn(&[u8]) -> Option<Vec<u8>> + Send + Sync + 'static {
    move |request| {
        let mut reply = response(request)?;
        if request[2] == 8 && request[3] >> 4 == 0 {
            if empty && request[4..6] == [0xff, 0xff] {
                reply[6] = 0;
            }
            if !empty && request[4..6] == [1, 0] {
                reply[6..8].copy_from_slice(&2u16.to_be_bytes());
            }
        }
        Some(reply)
    }
}

/// `respond`, but the device already reports cluster control as held.
fn held(
    respond: impl Fn(&[u8]) -> Option<Vec<u8>> + Send + Sync + 'static,
) -> impl Fn(&[u8]) -> Option<Vec<u8>> + Send + Sync + 'static {
    move |request| {
        let mut reply = respond(request)?;
        if request[2] == 8 && request[3] >> 4 == 5 && request[4] == 0 {
            reply[5] |= 1;
        }
        Some(reply)
    }
}

#[tokio::test]
async fn rgb_success_preflights_every_cluster_and_keeps_software_control() {
    let (shared, handle) = device(response).await;
    write().apply_on(&shared, || false, || true).await.unwrap();
    let reports = handle.written_reports();
    assert!(
        reports.iter().all(|r| r[1] == 3),
        "receiver slot is not the direct index"
    );
    assert_eq!(control_writes(&reports), [CLAIM.as_slice()]);
    let claim = reports.iter().position(|r| is_control(r, CLAIM)).unwrap();
    let last_info = reports
        .iter()
        .rposition(|r| r[2] == 8 && r[3] >> 4 == 0)
        .unwrap();
    assert!(
        last_info < claim,
        "all discovery precedes the first mutation"
    );
    let effects: Vec<_> = reports.iter().filter(|r| is_effect(r)).collect();
    assert_eq!(effects.len(), 2);
    for (report, (cluster, effect)) in effects.iter().zip([(0, 1), (1, 0)]) {
        assert_eq!(&report[4..9], &[cluster, effect, 0x17, 0x82, 0xc4]);
        assert_eq!(report[16], 1, "volatile, full-power effects only");
    }
    assert_no_fallback(&reports);
}

#[tokio::test]
async fn rgb_per_key_paints_under_a_compensated_claim_with_a_static_base() {
    for (method, empty) in [
        (LightingMethod::Auto, false),
        (LightingMethod::Auto, true),
        (LightingMethod::PerKeyV2, false),
    ] {
        let (shared, handle) = device(partial(empty)).await;
        let lease = LightingWrite { method, ..write() }
            .apply_on(&shared, || false, || true)
            .await
            .unwrap();
        assert_eq!(lease, Some(self::lease(PREVIOUS[1], Some(UNIT))));
        let reports = handle.written_reports();
        assert_eq!(control_writes(&reports), [CLAIM.as_slice()]);
        let claim = reports.iter().position(|r| is_control(r, CLAIM)).unwrap();
        let last_read = reports
            .iter()
            .rposition(|r| r[3] >> 4 == 0 && matches!(r[2], 7 | 8))
            .unwrap();
        assert!(
            last_read < claim,
            "zone and cluster discovery precede the claim"
        );

        // The Static base goes only on the cluster that offers it.
        let effects: Vec<_> = reports.iter().filter(|r| is_effect(r)).collect();
        let expected: &[[u8; 5]] = if empty {
            &[]
        } else {
            &[[0, 1, 0x17, 0x82, 0xc4]]
        };
        assert_eq!(
            effects.iter().map(|r| &r[4..9]).collect::<Vec<_>>(),
            expected.iter().map(<[u8; 5]>::as_slice).collect::<Vec<_>>()
        );

        // A fresh claim replays the first frame once.
        let paints: Vec<_> = reports.iter().filter(|r| is_paint(r)).collect();
        assert_eq!(paints.len(), 2);
        assert!(paints.iter().all(|r| r[4..9] == [0x17, 0x82, 0xc4, 1, 4]));
        let frame_ends: Vec<_> = reports.iter().filter(|r| is_frame_end(r)).collect();
        assert_eq!(frame_ends.len(), 2);
        assert!(
            frame_ends.iter().all(|r| r[4..7] == [0, 0, 0]),
            "0x8081 frameEnd uses persistence 0 for RAM only"
        );
        let first_paint = reports.iter().position(|r| is_paint(r)).unwrap();
        assert!(claim < first_paint, "per-key frames follow the claim");
    }
}

#[tokio::test]
async fn rgb_per_key_under_held_control_paints_once() {
    let (shared, handle) = device(held(partial(false))).await;
    let lease = write().apply_on(&shared, || false, || true).await.unwrap();
    assert_eq!(lease, Some(self::lease(HELD, Some(UNIT))));
    let reports = handle.written_reports();
    assert_eq!(control_writes(&reports), [CLAIM.as_slice()]);
    assert_eq!(reports.iter().filter(|r| is_paint(r)).count(), 1);
    assert_eq!(reports.iter().filter(|r| is_frame_end(r)).count(), 1);
}

#[tokio::test]
async fn rgb_per_key_failure_restores_the_snapshot() {
    let respond = partial(false);
    let (shared, handle) = device(move |request| {
        if is_paint(request) {
            return Some(feature_error(request, 9));
        }
        respond(request)
    })
    .await;
    let error = write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            WriteError::HidppFeature {
                feature_hex: 0x8081,
                ..
            }
        ),
        "{error:?}"
    );
    let reports = handle.written_reports();
    assert_eq!(
        control_writes(&reports),
        [CLAIM.as_slice(), PREVIOUS.as_slice()]
    );
    assert!(
        reports
            .iter()
            .all(|r| !(r[2] == 0 && r[4..6] == [0x80, 0x80])),
        "a failure after the claim must not fall back to 0x8080"
    );
}

#[tokio::test]
async fn rgb_per_key_without_an_effect_engine_never_claims() {
    let (shared, handle) = device(|request| {
        let mut reply = response(request)?;
        if request[2] == 0 && request[3] >> 4 == 0 && request[4..6] == [0x80, 0x71] {
            reply[4] = 0;
        }
        Some(reply)
    })
    .await;
    let lease = write().apply_on(&shared, || false, || true).await.unwrap();
    assert_eq!(lease, None);
    let reports = handle.written_reports();
    assert!(
        reports.iter().all(|r| r[2] != 8),
        "no 0x8071 request at all"
    );
    assert_eq!(reports.iter().filter(|r| is_paint(r)).count(), 1);
}

#[tokio::test]
async fn rgb_per_key_retirement_stops_the_frame_between_requests() {
    for engine in [true, false] {
        let current = Arc::new(AtomicBool::new(true));
        let retire = Arc::clone(&current);
        let respond = partial(false);
        let (shared, handle) = device(move |request| {
            if is_paint(request) {
                retire.store(false, Ordering::Release);
            }
            let mut reply = respond(request)?;
            if !engine && request[2] == 0 && request[3] >> 4 == 0 && request[4..6] == [0x80, 0x71] {
                reply[4] = 0;
            }
            Some(reply)
        })
        .await;
        let error = write()
            .apply_on(&shared, || false, || current.load(Ordering::Acquire))
            .await
            .unwrap_err();
        assert_eq!(error, WriteError::DeviceNotFound);
        let reports = handle.written_reports();
        assert_eq!(reports.iter().filter(|r| is_paint(r)).count(), 1);
        assert!(
            !reports.iter().any(|r| is_frame_end(r)),
            "no request after retirement, engine={engine}"
        );
        let claims: &[&[u8]] = if engine { &[&CLAIM] } else { &[] };
        assert_eq!(
            control_writes(&reports),
            claims,
            "no cleanup through a retired channel"
        );
    }
}

#[tokio::test]
async fn rgb_partial_engine_without_per_key_falls_back_before_claiming() {
    let respond = partial(false);
    let (shared, handle) = device(move |request| {
        let mut reply = respond(request)?;
        if request[2] == 0 && request[3] >> 4 == 0 && request[4..6] == [0x80, 0x81] {
            reply[4] = 0;
        }
        Some(reply)
    })
    .await;
    let error = write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap_err();
    assert_eq!(
        error,
        WriteError::FeatureUnsupported {
            feature_hex: 0x8080
        }
    );
    let reports = handle.written_reports();
    assert!(control_writes(&reports).is_empty());
    assert!(reports.iter().all(|r| !is_effect(r)));
}

#[tokio::test]
async fn rgb_release_clears_only_cluster_control_and_keeps_the_events() {
    for already_held in [false, true] {
        let (shared, handle) = if already_held {
            device(held(response)).await
        } else {
            device(response).await
        };
        let lease = write()
            .apply_on(&shared, || false, || true)
            .await
            .unwrap()
            .unwrap();
        // Every write identifies the device, held control or not.
        let previous = if already_held { HELD } else { PREVIOUS[1] };
        assert_eq!(lease, self::lease(previous, Some(UNIT)));

        release_rgb_control(&shared, lease, || true).await.unwrap();
        let reports = handle.written_reports();
        assert_eq!(
            control_writes(&reports),
            [CLAIM.as_slice(), PREVIOUS.as_slice()],
            "a lease taken over a stale claim still hands the clusters back"
        );
    }
}

#[tokio::test]
async fn rgb_release_never_writes_through_a_retired_channel() {
    let (shared, handle) = device(response).await;
    let lease = write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap()
        .unwrap();
    let error = release_rgb_control(&shared, lease, || false)
        .await
        .unwrap_err();
    assert_eq!(error, WriteError::DeviceNotFound);
    assert_eq!(
        control_writes(&handle.written_reports()),
        [CLAIM.as_slice()]
    );
}

#[tokio::test]
async fn rgb_cancellation_after_claim_or_last_effect_restores_the_snapshot() {
    for after_claim in [true, false] {
        let cancel = Arc::new(AtomicBool::new(false));
        let trigger = Arc::clone(&cancel);
        let (shared, handle) = device(move |request| {
            if (after_claim && is_control(request, CLAIM))
                || (!after_claim && is_effect(request) && request[4] == 1)
            {
                trigger.store(true, Ordering::Release);
            }
            response(request)
        })
        .await;
        let error = write()
            .apply_on(&shared, || cancel.load(Ordering::Acquire), || true)
            .await
            .unwrap_err();
        assert_eq!(
            error,
            WriteError::RequestTimedOut {
                operation: HidppOperation::Lighting
            }
        );
        let reports = handle.written_reports();
        assert_eq!(
            control_writes(&reports),
            [CLAIM.as_slice(), PREVIOUS.as_slice()]
        );
        assert_no_fallback(&reports);
    }
}

#[tokio::test]
async fn rgb_lost_claim_reply_still_requires_rollback() {
    let (shared, handle) = device(|request| {
        if is_control(request, CLAIM) {
            None
        } else {
            response(request)
        }
    })
    .await;
    let error = write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap_err();
    assert_eq!(
        error,
        WriteError::RequestTimedOut {
            operation: HidppOperation::Lighting
        }
    );
    let reports = handle.written_reports();
    assert_eq!(
        control_writes(&reports),
        [CLAIM.as_slice(), PREVIOUS.as_slice()]
    );
    assert!(reports.iter().all(|r| !is_effect(r)));
    assert_no_fallback(&reports);
}

#[tokio::test]
async fn rgb_write_failure_restores_and_cleanup_failure_is_not_hidden() {
    for restore_fails in [false, true] {
        let (shared, handle) = device(move |request| {
            if is_effect(request) {
                return Some(feature_error(request, 9));
            }
            if restore_fails && is_control(request, PREVIOUS) {
                return Some(feature_error(request, 8));
            }
            response(request)
        })
        .await;
        let error = write()
            .apply_on(&shared, || false, || true)
            .await
            .unwrap_err();
        assert_eq!(
            error,
            WriteError::HidppFeature {
                operation: HidppOperation::Lighting,
                feature_hex: 0x8071,
                kind: if restore_fails {
                    HidppFeatureErrorKind::Busy
                } else {
                    HidppFeatureErrorKind::Unsupported
                },
            }
        );
        let reports = handle.written_reports();
        assert_eq!(
            control_writes(&reports),
            [CLAIM.as_slice(), PREVIOUS.as_slice()]
        );
        assert_no_fallback(&reports);
    }
}

#[tokio::test]
async fn rgb_retirement_stops_further_writes_including_stale_cleanup() {
    let current = Arc::new(AtomicBool::new(true));
    let retire = Arc::clone(&current);
    let (shared, handle) = device(move |request| {
        if is_effect(request) {
            retire.store(false, Ordering::Release);
        }
        response(request)
    })
    .await;
    let error = write()
        .apply_on(&shared, || false, || current.load(Ordering::Acquire))
        .await
        .unwrap_err();
    assert_eq!(error, WriteError::DeviceNotFound);
    let reports = handle.written_reports();
    assert_eq!(control_writes(&reports), [CLAIM.as_slice()]);
    assert_eq!(reports.iter().filter(|r| is_effect(r)).count(), 1);
    assert_no_fallback(&reports);
}

fn response(request: &[u8]) -> Option<Vec<u8>> {
    let mut reply = vec![0; 20];
    reply[..4].copy_from_slice(&request[..4]);
    reply[0] = 0x11;
    match (request[2], request[3] >> 4) {
        (0, 1) => reply[4] = 4,
        (0, 0) => {
            reply[4] = match &request[4..6] {
                [0x80, 0x71] => 8,
                [0x80, 0x81] => 7,
                [0x00, 0x03] => 9,
                _ => 0,
            }
        }
        (9, 0) => {
            reply[4] = 1;
            reply[5..9].copy_from_slice(&UNIT);
        }
        (8, 0) => {
            reply[4..7].copy_from_slice(&request[4..7]);
            match (request[4], request[5]) {
                (0xff, 0xff) => reply[6] = 2,
                (0, 0xff) => reply[8] = 2,
                (1, 0xff) => reply[8] = 1,
                (cluster @ (0 | 1), effect) => {
                    let id: u16 = if (cluster, effect) == (0, 1) || (cluster, effect) == (1, 0) {
                        1
                    } else {
                        2
                    };
                    reply[6..8].copy_from_slice(&id.to_be_bytes());
                }
                _ => return None,
            }
        }
        (8, 5) => {
            if request[4] == 0 {
                reply[4..7].copy_from_slice(&[0, 0x82, 0x45]);
            } else {
                reply[4..7].copy_from_slice(&request[4..7]);
            }
        }
        // setRgbClusterEffect returns no payload (v4 spec, p. 18).
        (8, 1) => {}
        (8, 8) => reply[4..7].copy_from_slice(&request[4..7]),
        (7, 0) => {
            if request[5] == 0 {
                reply[6] = 0b0001_0010;
            }
        }
        (7, 6 | 7) => reply[4..].copy_from_slice(&request[4..]),
        _ => return None,
    }
    Some(reply)
}

#[tokio::test]
async fn rgb_release_leaves_another_device_on_the_route_alone() {
    // Since the claim, another device was paired to the receiver slot behind
    // the same connection: one with another unit ID, one with an ID where the
    // claimed device had none, and one with none where it had UNIT.
    for (claimed, answering) in [
        (Some(UNIT), Some(OTHER_UNIT)),
        (None, Some(UNIT)),
        (Some(UNIT), None),
    ] {
        let (shared, handle) = device(unit(response, answering)).await;
        let error = release_rgb_control(&shared, lease(PREVIOUS[1], claimed), || true)
            .await
            .unwrap_err();

        assert_eq!(error, WriteError::DeviceNotFound);
        assert!(
            control_writes(&handle.written_reports()).is_empty(),
            "control is never handed back on a device the lease did not claim"
        );
    }
}

#[tokio::test]
async fn rgb_held_writes_identify_the_device_they_reached() {
    // A device paired into the slot since the session's first claim, and
    // already under software control: the write must not pass for a
    // continuation of the departed device's claim.
    let (shared, handle) = device(held(unit(response, Some(OTHER_UNIT)))).await;
    let lease = write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(lease, self::lease(HELD, Some(OTHER_UNIT)));
    assert_eq!(
        handle
            .written_reports()
            .iter()
            .filter(|r| is_unit_id_read(r))
            .count(),
        1
    );
    assert!(!lease.continues(&self::lease(PREVIOUS[1], Some(UNIT))));
    assert!(lease.continues(&self::lease(PREVIOUS[1], Some(OTHER_UNIT))));

    // Its own lease hands it back.
    release_rgb_control(&shared, lease, || true).await.unwrap();
    assert_eq!(
        control_writes(&handle.written_reports()),
        [CLAIM.as_slice(), PREVIOUS.as_slice()]
    );
}

#[tokio::test]
async fn rgb_without_device_information_claims_and_releases_unchecked() {
    let (shared, handle) = device(unit(response, None)).await;
    let lease = write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(lease, self::lease(PREVIOUS[1], None));
    // Nor does it pass for a continuation of a device that had a unit ID.
    assert!(!lease.continues(&self::lease(PREVIOUS[1], Some(UNIT))));

    release_rgb_control(&shared, lease, || true).await.unwrap();
    assert_eq!(
        control_writes(&handle.written_reports()),
        [CLAIM.as_slice(), PREVIOUS.as_slice()]
    );
}

#[tokio::test]
async fn rgb_unreadable_unit_id_fails_before_claiming() {
    for already_held in [false, true] {
        let unreadable = |request: &[u8]| {
            if is_unit_id_read(request) {
                return Some(feature_error(request, 0x05));
            }
            response(request)
        };
        let (shared, handle) = if already_held {
            device(held(unreadable)).await
        } else {
            device(unreadable).await
        };
        let error = write()
            .apply_on(&shared, || false, || true)
            .await
            .unwrap_err();

        assert!(
            matches!(
                error,
                WriteError::HidppFeature {
                    operation: HidppOperation::Lighting,
                    feature_hex: 0x0003,
                    ..
                }
            ),
            "unexpected error: {error:?}"
        );
        let reports = handle.written_reports();
        assert!(control_writes(&reports).is_empty(), "nothing was claimed");
        assert!(reports.iter().all(|r| !is_effect(r)));
    }
}

/// `respond`, but cluster 0 lists the effect `id` first and Static second,
/// and cluster 1 lists Static and then `id`.
fn listing(
    id: u16,
    respond: impl Fn(&[u8]) -> Option<Vec<u8>> + Send + Sync + 'static,
) -> impl Fn(&[u8]) -> Option<Vec<u8>> + Send + Sync + 'static {
    move |request| {
        let mut reply = respond(request)?;
        if request[2] == 8 && request[3] >> 4 == 0 {
            match (request[4], request[5]) {
                (1, 0xff) => reply[8] = 2,
                (0, 0) | (1, 1) => reply[6..8].copy_from_slice(&id.to_be_bytes()),
                (1, 0) => reply[6..8].copy_from_slice(&1_u16.to_be_bytes()),
                _ => {}
            }
        }
        Some(reply)
    }
}

fn is_full_power(request: &[u8]) -> bool {
    request[2] == 8 && request[3] >> 4 == 8 && request[4..6] == [1, 1]
}

fn breathing_write() -> LightingWrite {
    LightingWrite {
        effect: LightEffect::Breathing {
            period_ms: std::num::NonZeroU16::new(3000).unwrap(),
        },
        ..write()
    }
}

#[tokio::test]
async fn rgb_breathing_fades_every_cluster_under_one_claim() {
    let (shared, handle) = device(listing(0x0a, response)).await;
    breathing_write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap();
    let reports = handle.written_reports();
    assert_eq!(
        control_writes(&reports),
        [ANIMATION_CLAIM.as_slice()],
        "an animation holds the power modes"
    );
    let claim = reports
        .iter()
        .position(|r| is_control(r, ANIMATION_CLAIM))
        .unwrap();
    let wake = reports.iter().position(|r| is_full_power(r)).unwrap();
    let first_effect = reports.iter().position(|r| is_effect(r)).unwrap();
    assert!(
        claim < wake && wake < first_effect,
        "the keys are woken under the claim, before the effect"
    );
    let effects: Vec<_> = reports.iter().filter(|r| is_effect(r)).collect();
    assert_eq!(
        effects.len(),
        2,
        "one Breathing write per cluster, no Static"
    );
    for (report, (cluster, effect)) in effects.iter().zip([(0, 0), (1, 1)]) {
        assert_eq!(&report[4..6], &[cluster, effect]);
        assert_eq!(
            &report[6..16],
            &[0x17, 0x82, 0xc4, 0x0b, 0xb8, 0, 100, 0, 0, 0],
            "colour, big-endian period, default waveform, full intensity"
        );
        assert_eq!(report[16], 1, "volatile, full-power effects only");
    }
    assert_no_fallback(&reports);
}

#[tokio::test]
async fn rgb_breathing_without_the_effect_shows_the_colour_steady() {
    let (shared, handle) = device(response).await;
    breathing_write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap();
    let reports = handle.written_reports();
    assert_eq!(
        control_writes(&reports),
        [CLAIM.as_slice()],
        "the missing effect is found before anything is claimed"
    );
    let effects: Vec<_> = reports.iter().filter(|r| is_effect(r)).collect();
    assert_eq!(effects.len(), 2);
    for (report, (cluster, effect)) in effects.iter().zip([(0, 1), (1, 0)]) {
        assert_eq!(&report[4..6], &[cluster, effect], "each cluster's Static");
        assert_eq!(&report[6..16], &[0x17, 0x82, 0xc4, 0, 0, 0, 0, 0, 0, 0]);
    }
}

#[tokio::test]
async fn rgb_a_steady_colour_hands_the_power_modes_back_to_the_firmware() {
    // The clusters and the power modes are held, as an animation leaves them.
    let (shared, handle) = device(held(response)).await;
    let lease = write().apply_on(&shared, || false, || true).await.unwrap();
    assert_eq!(lease, Some(self::lease(HELD, Some(UNIT))));
    let reports = handle.written_reports();
    assert_eq!(control_writes(&reports), [CLAIM.as_slice()]);
    assert!(
        !reports.iter().any(|r| is_full_power(r)),
        "the firmware wakes and dims the keys again"
    );
}

/// Each animation, played on a device that lists its effect: the effect ID it
/// looks for and the parameters it writes. The colour is the write's
/// (`17 82 c4`), already lit at its brightness.
#[tokio::test]
async fn rgb_each_animation_writes_its_own_effect_and_parameters() {
    let period = |ms| std::num::NonZeroU16::new(ms).unwrap();
    for (effect, id, params) in [
        (
            LightEffect::Cycle {
                period_ms: period(5000),
                brightness: 80,
            },
            0x15,
            [0, 0xff, 0, 0, 0, 0, 0x13, 0x88, 80, 0],
        ),
        (
            LightEffect::Wave {
                period_ms: period(3000),
                brightness: 60,
            },
            0x16,
            [0, 0xff, 0, 0, 0, 0, 0x0b, 0xb8, 60, 1],
        ),
        (
            LightEffect::Ripple,
            0x17,
            [0x17, 0x82, 0xc4, 0xff, 1, 0, 0, 20, 0, 0],
        ),
    ] {
        let (shared, handle) = device(listing(id, response)).await;
        LightingWrite { effect, ..write() }
            .apply_on(&shared, || false, || true)
            .await
            .unwrap();
        let reports = handle.written_reports();
        assert_eq!(
            control_writes(&reports),
            [ANIMATION_CLAIM.as_slice()],
            "{effect:?} holds the power modes"
        );
        let effects: Vec<_> = reports.iter().filter(|r| is_effect(r)).collect();
        assert_eq!(effects.len(), 2, "{effect:?}: one write per cluster");
        for (report, (cluster, index)) in effects.iter().zip([(0, 0), (1, 1)]) {
            assert_eq!(&report[4..6], &[cluster, index], "{effect:?}");
            assert_eq!(&report[6..16], &params, "{effect:?}");
            assert_eq!(report[16], 1, "{effect:?}: volatile, full power");
        }
    }
}

/// `response`, but the device reports `control` as its control flags and
/// `mode` as its RGB power mode.
fn reporting(control: u8, mode: u8) -> impl Fn(&[u8]) -> Option<Vec<u8>> + Send + Sync + 'static {
    move |request| {
        let mut reply = response(request)?;
        if request[2] == 8 && request[4] == 0 {
            match request[3] >> 4 {
                5 => reply[5] = control,
                8 => reply[5] = mode,
                _ => {}
            }
        }
        Some(reply)
    }
}

/// Any `0x8071` request that changes the device: an effect, or a set of the
/// control flags, power mode or power-mode configuration.
fn changes_the_lights(request: &[u8]) -> bool {
    request[2] == 8 && (request[3] >> 4 == 1 || request[4] == 1)
}

#[tokio::test]
async fn rgb_a_steady_colour_is_kept_while_its_clusters_stay_claimed() {
    let steady = lease(PREVIOUS[1], Some(UNIT));
    for (control, kept) in [(0x81, true), (0x83, true), (0x82, false), (0, false)] {
        let (shared, handle) = device(reporting(control, 2)).await;
        assert_eq!(
            rgb_control_kept(&shared, &steady, || true).await.unwrap(),
            kept,
            "control {control:#04x}"
        );
        assert!(
            !handle
                .written_reports()
                .iter()
                .any(|r| changes_the_lights(r)),
            "a check only reads"
        );
    }
}

#[tokio::test]
async fn rgb_an_animation_is_kept_only_with_the_power_modes_held_at_full_power() {
    let animation = RgbControlLease {
        power: PowerModes::Host,
        ..lease(PREVIOUS[1], Some(UNIT))
    };
    for (control, mode, kept, why) in [
        (0x83, 1, true, "held at full power"),
        (0x83, 2, false, "dimmed to power save"),
        (0x83, 3, false, "turned off"),
        (0x81, 1, false, "the power modes went back to the firmware"),
        (0x82, 1, false, "the clusters went back to the firmware"),
    ] {
        let (shared, handle) = device(reporting(control, mode)).await;
        assert_eq!(
            rgb_control_kept(&shared, &animation, || true)
                .await
                .unwrap(),
            kept,
            "{why}"
        );
        assert!(
            !handle
                .written_reports()
                .iter()
                .any(|r| changes_the_lights(r)),
            "a check only reads"
        );
    }
}

#[tokio::test]
async fn rgb_a_check_the_device_refuses_is_an_error_not_a_loss() {
    let (shared, _) = device(|request| {
        if request[2] == 8 && request[3] >> 4 == 5 {
            return Some(feature_error(request, 9));
        }
        response(request)
    })
    .await;
    let error = rgb_control_kept(&shared, &lease(PREVIOUS[1], Some(UNIT)), || true)
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            WriteError::HidppFeature {
                feature_hex: 0x8071,
                ..
            }
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn rgb_a_check_without_device_access_sends_nothing() {
    let (shared, handle) = device(response).await;
    let error = rgb_control_kept(&shared, &lease(PREVIOUS[1], Some(UNIT)), || false)
        .await
        .unwrap_err();
    assert!(matches!(error, WriteError::DeviceNotFound), "{error:?}");
    assert!(handle.written_reports().is_empty());
}

#[tokio::test]
async fn rgb_an_animation_lease_records_the_power_modes_it_holds() {
    let (shared, _) = device(listing(0x0a, response)).await;
    let lease = breathing_write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap();
    assert_eq!(
        lease,
        Some(RgbControlLease {
            power: PowerModes::Host,
            ..self::lease(PREVIOUS[1], Some(UNIT))
        })
    );
}

/// A device with a channel to itself, as over USB or Bluetooth.
async fn direct_device(
    respond: impl Fn(&[u8]) -> Option<Vec<u8>> + Send + Sync + 'static,
) -> (SharedChannel, crate::replay::ReplayChannelHandle) {
    let (raw, handle) = ScriptedRawHidChannel::with_dynamic_responder(respond);
    let channel = scripted_channel(raw).await;
    (
        SharedChannel::new(
            channel,
            DeviceRoute::Direct {
                vendor_id: 0x046d,
                product_id: 0xb389,
            },
        ),
        handle,
    )
}

/// A root `getFeature` lookup, a `0x0003` unit read or an `0x8071` listing:
/// what a device is asked about its layout before a write changes anything.
fn asks_the_layout(request: &[u8]) -> bool {
    request[2] == 0 || request[2] == 9 || (request[2] == 8 && request[3] >> 4 == 0)
}

#[tokio::test]
async fn rgb_a_direct_keyboard_is_asked_its_layout_only_once() {
    let (shared, handle) = direct_device(listing(0x0a, response)).await;
    breathing_write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap();
    let first = handle.written_reports();
    assert!(
        first.iter().any(|r| asks_the_layout(r)),
        "the first write probes"
    );
    breathing_write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap();
    let second = &handle.written_reports()[first.len()..];
    assert!(
        !second.iter().any(|r| asks_the_layout(r)),
        "the second write only claims and plays: {second:02x?}"
    );
    assert!(second.iter().any(|r| r[2] == 8 && r[3] >> 4 == 1));
}

#[tokio::test]
async fn rgb_a_receiver_slot_is_asked_its_unit_on_every_write() {
    let (shared, handle) = device(listing(0x0a, response)).await;
    for _ in 0..2 {
        breathing_write()
            .apply_on(&shared, || false, || true)
            .await
            .unwrap();
    }
    let unit_reads = handle
        .written_reports()
        .iter()
        .filter(|r| r[2] == 9)
        .count();
    assert_eq!(unit_reads, 2, "another device may be paired into the slot");
}

#[tokio::test]
async fn rgb_a_refused_write_has_a_direct_keyboard_asked_its_layout_again() {
    let refuse = Arc::new(AtomicBool::new(false));
    let refusing = Arc::clone(&refuse);
    let (shared, handle) = direct_device(listing(0x0a, move |request| {
        if refusing.load(Ordering::Relaxed) && request[2] == 8 && request[3] >> 4 == 1 {
            return Some(feature_error(request, 2));
        }
        response(request)
    }))
    .await;
    breathing_write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap();
    refuse.store(true, Ordering::Relaxed);
    breathing_write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap_err();
    refuse.store(false, Ordering::Relaxed);
    let before = handle.written_reports().len();
    breathing_write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap();
    assert!(
        handle.written_reports()[before..]
            .iter()
            .any(|r| asks_the_layout(r)),
        "a refusal means the layout may have changed"
    );
}

#[tokio::test]
async fn rgb_a_direct_keyboard_without_0x8070_is_asked_for_it_once() {
    let (shared, handle) = direct_device(response).await;
    for _ in 0..2 {
        write().apply_on(&shared, || false, || true).await.unwrap();
    }
    let asked = handle
        .written_reports()
        .iter()
        .filter(|r| r[2] == 0 && r[3] >> 4 == 0 && r[4..6] == [0x80, 0x70])
        .count();
    assert_eq!(asked, 1);
}

#[tokio::test]
async fn rgb_a_direct_keyboard_hands_control_back_without_asking_its_unit() {
    let (shared, handle) = direct_device(response).await;
    let lease = write()
        .apply_on(&shared, || false, || true)
        .await
        .unwrap()
        .unwrap();
    let before = handle.written_reports().len();
    release_rgb_control(&shared, lease, || true).await.unwrap();
    let release = &handle.written_reports()[before..];
    assert!(
        !release.iter().any(|r| asks_the_layout(r)),
        "{release:02x?}"
    );
    assert_eq!(control_writes(release).len(), 1, "one hand-back");
}
