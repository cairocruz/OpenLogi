//! The window's settings, read from and saved back to OpenLogi's config file.

use openlogi_core::config::{Config, ConfigError, ConfigFile, QuickAskConfig};

/// The loaded configuration and the file it came from, so a change the
/// window makes (the model, a favorite repository) is saved without
/// overwriting edits other OpenLogi processes made meanwhile.
pub struct Store {
    config: Config,
    file: Option<ConfigFile>,
}

impl Store {
    /// Load `config.toml`, or fall back to defaults that are never saved.
    pub fn load() -> Self {
        match ConfigFile::load_or_default() {
            Ok((config, file)) => Self {
                config,
                file: Some(file),
            },
            Err(error) => {
                tracing::warn!(%error, "could not read config.toml; using the default quick-ask settings");
                Self {
                    config: Config::default(),
                    file: None,
                }
            }
        }
    }

    pub fn quick_ask(&self) -> &QuickAskConfig {
        &self.config.quick_ask
    }

    /// Apply `change` and save it. When another process saved the file
    /// first, reload it and apply `change` again on top of that.
    pub fn update(&mut self, change: impl Fn(&mut QuickAskConfig)) {
        change(&mut self.config.quick_ask);
        let Some(file) = &mut self.file else {
            return;
        };
        match file.save(&self.config) {
            Ok(()) => {}
            Err(ConfigError::Conflict { .. }) => match file.reload() {
                Ok((mut fresh, mut fresh_file)) => {
                    change(&mut fresh.quick_ask);
                    if let Err(error) = fresh_file.save(&fresh) {
                        tracing::warn!(%error, "could not save the quick-ask settings");
                    }
                    self.config = fresh;
                    self.file = Some(fresh_file);
                }
                Err(error) => tracing::warn!(%error, "could not reload config.toml"),
            },
            Err(error) => tracing::warn!(%error, "could not save the quick-ask settings"),
        }
    }
}
