// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Settings kept in flash.

use std::sync::{Arc, Mutex};

use anyhow::Context;
use cec_tap_core::command::SETTINGS;
use esp_idf_svc::nvs::{EspDefaultNvsPartition, EspNvs, NvsDefault};

const NAMESPACE: &str = "cec-tap";
const VALUE_MAX: usize = 160;

#[derive(Clone)]
pub struct Settings(Arc<Mutex<EspNvs<NvsDefault>>>);

impl Settings {
    pub fn open(partition: EspDefaultNvsPartition) -> anyhow::Result<Self> {
        let nvs = EspNvs::new(partition, NAMESPACE, true).context("cannot open the settings")?;
        Ok(Self(Arc::new(Mutex::new(nvs))))
    }

    /// The value, or None if it was never set or is empty.
    pub fn get(&self, name: &str) -> Option<String> {
        let mut buffer = [0; VALUE_MAX];
        let nvs = self.0.lock().ok()?;
        let value = nvs.get_str(name, &mut buffer).ok()??;
        (!value.is_empty()).then(|| value.to_owned())
    }

    pub fn set(&self, name: &str, value: &str) -> anyhow::Result<()> {
        let nvs = self.0.lock().ok().context("the settings are stuck")?;
        Ok(nvs.set_str(name, value)?)
    }

    pub fn clear(&self) -> anyhow::Result<()> {
        let nvs = self.0.lock().ok().context("the settings are stuck")?;
        for name in SETTINGS {
            nvs.remove(name)?;
        }
        Ok(())
    }
}
