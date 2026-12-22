//! Keyboard RGB and standalone light settings, including colour parsing and its legacy form.

use super::*;

#[test]
fn lighting_roundtrips_per_device() {
    let mut cfg = Config::default();
    cfg.set_lighting(
        "g513",
        Lighting {
            enabled: true,
            color: "00aabb".parse().expect("valid hex"),
            brightness: 75,
            theme: LightingTheme::Claude,
            effect: LightingEffect::Wave,
            speed: 80,
        },
    );
    let restored = write_and_read(&cfg);
    assert_eq!(
        restored.lighting("g513"),
        Some(Lighting {
            enabled: true,
            color: "00aabb".parse().expect("valid hex"),
            brightness: 75,
            theme: LightingTheme::Claude,
            effect: LightingEffect::Wave,
            speed: 80,
        })
    );
    assert_eq!(restored.lighting("absent"), None);
}

/// A saved lighting table from before themes keeps its colour, and the
/// Claude Code theme is written by name.
#[test]
fn lighting_without_a_theme_stays_on_its_color() {
    let cfg = toml::from_str::<Config>(
        r#"
            schema_version = 3
            [devices.g513.lighting]
            enabled = true
            color = "ff0000"
            brightness = 50
            [devices.g515.lighting]
            theme = "claude"
        "#,
    )
    .expect("parse lighting");
    assert_eq!(
        cfg.lighting("g513").map(|lighting| lighting.theme),
        Some(LightingTheme::Fixed)
    );
    assert_eq!(
        cfg.lighting("g515").map(|lighting| lighting.theme),
        Some(LightingTheme::Claude)
    );
    assert!(
        toml::from_str::<Config>(
            r#"
                schema_version = 3
                [devices.g515.lighting]
                theme = "dracula"
            "#,
        )
        .is_err(),
        "an unknown theme is rejected, not read as the fixed colour"
    );
}

#[test]
fn standalone_light_settings_roundtrip_per_device() {
    let mut cfg = Config::default();
    cfg.set_light(
        "raw:046d:c900:ff43:0202:serial:glow",
        LightSettings {
            enabled: false,
            auto_camera: false,
            brightness_percent: 65,
            temperature_kelvin: Some(4600),
            color: None,
        },
    );
    let restored = write_and_read(&cfg);
    assert_eq!(
        restored.light("raw:046d:c900:ff43:0202:serial:glow"),
        Some(LightSettings {
            enabled: false,
            auto_camera: false,
            brightness_percent: 65,
            temperature_kelvin: Some(4600),
            color: None,
        })
    );
    assert_eq!(restored.light("absent"), None);
}

#[test]
fn standalone_light_brightness_outside_percentage_range_is_rejected() {
    let error = toml::from_str::<Config>(
        r"
            schema_version = 3
            [devices.glow.light]
            enabled = true
            brightness_percent = 255
        ",
    )
    .expect_err("out-of-range brightness must fail");
    assert!(error.to_string().contains("between 0 and 100"));
}

#[test]
fn standalone_light_camera_automation_roundtrips() {
    let mut cfg = Config::default();
    cfg.set_light(
        "raw:046d:c900:ff43:0202:serial:glow",
        LightSettings {
            enabled: true,
            auto_camera: true,
            brightness_percent: 80,
            temperature_kelvin: Some(5000),
            color: None,
        },
    );

    let restored = write_and_read(&cfg);
    assert_eq!(
        restored
            .light("raw:046d:c900:ff43:0202:serial:glow")
            .map(|light| light.auto_camera),
        Some(true)
    );
}

#[test]
fn unparseable_lighting_color_is_rejected() {
    let error = toml::from_str::<Config>(
        r#"
            schema_version = 3
            [devices.g513.lighting]
            enabled = true
            color = "red"
            brightness = 50
        "#,
    )
    .expect_err("invalid RGB must fail");
    assert!(error.to_string().contains("invalid RGB color"));
}

#[test]
fn hash_prefixed_lighting_color_migrates_to_canonical_hex() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    fs::write(
        &path,
        r##"
            schema_version = 3
            [devices.g513.lighting]
            enabled = true
            color = "#ff0000"
            brightness = 50
        "##,
    )
    .expect("write config");

    let cfg = Config::load_from_path(&path).expect("load hash-prefixed color");
    assert_eq!(
        cfg.lighting("g513").map(|lighting| lighting.color),
        Some(crate::color::Rgb::new(0xff, 0x00, 0x00))
    );

    cfg.save_to_path(&path).expect("save canonical color");
    let saved = fs::read_to_string(path).expect("read saved config");
    assert!(saved.contains("color = \"ff0000\""));
    assert!(!saved.contains("color = \"#"));
}

/// A light that takes a command outside the settings app keeps it in the
/// settings saved for it. A light with none stays without: the agent writes
/// nothing to it when it reconnects, so saving defaults alongside the one
/// command would change the controls the user left alone.
#[test]
fn a_light_command_is_saved_only_in_settings_the_light_already_has() {
    use crate::device_order::{DeviceIdentity as Identity, DeviceStableId};
    use crate::hid::{DIRECT_DEVICE_INDEX, DeviceRoute, LightCommand};

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let route = DeviceRoute::RawHid {
        vendor_id: 0x046d,
        product_id: 0xc900,
        usage_page: 0xff43,
        usage_id: 0x0202,
        identity: "serial:glow".to_owned(),
    };
    let stable =
        DeviceStableId::from_parts(Some(&route), DIRECT_DEVICE_INDEX, Some("glow"), [0; 4]);
    let identity = Identity::from_parts(Some("glow"), [0; 4]);
    let key = Config::default()
        .resolve_device_key(&stable, Some(&identity))
        .expect("a serial names the light");
    let dim = |path: &std::path::Path| {
        let mut edit = DeviceEdit::load(path, &stable, Some(&identity)).expect("load");
        edit.set(DeviceSetting::Light(LightCommand::BrightnessPercent(40)))
            .expect("a light command is never refused");
        edit.commit().expect("save");
        Config::load_from_path(path)
            .expect("reload")
            .light(key.as_str())
    };

    Config::default().save_to_path(&path).expect("save");
    assert_eq!(dim(&path), None);

    let mut config = Config::default();
    config.set_light(key.as_str(), LightSettings::new(false, 80, Some(4000)));
    config.save_to_path(&path).expect("save");
    assert_eq!(dim(&path), Some(LightSettings::new(false, 40, Some(4000))));
}

/// A lighting table from before effects stays steady at the middle speed;
/// an effect is written by name, and a speed outside 1–100 is rejected.
#[test]
fn lighting_effect_and_speed_parse_and_default() {
    let cfg = toml::from_str::<Config>(
        r#"
            schema_version = 3
            [devices.g513.lighting]
            color = "ff0000"
            [devices.g515.lighting]
            effect = "onboard"
            speed = 100
        "#,
    )
    .expect("parse lighting");
    let g513 = cfg.lighting("g513").expect("g513 lighting");
    assert_eq!((g513.effect, g513.speed), (LightingEffect::Fixed, 50));
    let g515 = cfg.lighting("g515").expect("g515 lighting");
    assert_eq!((g515.effect, g515.speed), (LightingEffect::Onboard, 100));
    for speed in [0, 101] {
        let toml = format!("schema_version = 3\n[devices.g515.lighting]\nspeed = {speed}\n");
        assert!(
            toml::from_str::<Config>(&toml).is_err(),
            "speed {speed} is rejected"
        );
    }
}
