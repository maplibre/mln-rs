//! Native-only probe for network throttling and ambient SQLite cache controls.

use crate::lab::{
    ButtonStyle, ChoiceOption, Control, ControlValue, HostState, LabEffect, Probe, ProbeCategory, ProbeCx, ProbeMeta,
};

#[derive(Default)]
pub(crate) struct NetworkAndCacheProbe {
    last_action: String,
}

impl Probe for NetworkAndCacheProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "network-cache",
            title: "Network & Ambient Cache",
            category: ProbeCategory::Runtime,
            summary: "Throttle HTTP tile requests (4G / 3G / Offline), disable ambient SQLite caching, or wipe and reload the cache.",
            checklist: &[
                "Pan over an area online, switch to Offline, and verify cached tiles still render",
                "Switch to Slow 4G or 3G to feel progressive tile loading and overzoom fallbacks",
                "Reset the cache to confirm tiles re-fetch from the network",
            ],
            needs_tap: false,
            owns_style: false,
            requires_network_and_cache: true,
        }
    }

    fn controls(&self, host: &HostState) -> Vec<Control> {
        let status = if self.last_action.is_empty() {
            format!(
                "Network: {}\nAmbient cache: {}",
                host.network,
                if host.cache_disabled { "disabled" } else { "enabled" }
            )
        } else {
            self.last_action.clone()
        };
        vec![
            Control::choice(
                "network",
                "Network profile",
                &host.network,
                vec![
                    ChoiceOption::new("online", "Online"),
                    ChoiceOption::new("fast-4g", "Fast 4G"),
                    ChoiceOption::new("slow-4g", "Slow 4G"),
                    ChoiceOption::new("3g", "3G"),
                    ChoiceOption::new("offline", "Offline"),
                ],
            ),
            Control::toggle("disable-cache", "Disable ambient cache", host.cache_disabled)
                .with_hint("Keep nothing the map loads in the cache database"),
            Control::button("reset-cache", "Reset cache & reload map", ButtonStyle::Secondary),
            Control::readout("status", "Status", status),
        ]
    }

    fn activate(&mut self, _cx: &mut ProbeCx<'_>) {}

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("network", ControlValue::String(profile)) => {
                self.last_action = format!("Switched network profile to {profile}.");
                cx.emit(LabEffect::SetNetwork(profile));
            }
            ("disable-cache", ControlValue::Bool(disabled)) => {
                self.last_action = if disabled {
                    "Ambient cache disabled (max size 0).".to_owned()
                } else {
                    "Ambient cache re-enabled.".to_owned()
                };
                cx.emit(LabEffect::SetCacheDisabled(disabled));
            }
            ("reset-cache", ControlValue::Trigger) => {
                self.last_action = "Resetting ambient cache database and clearing renderer tiles…".to_owned();
                cx.emit(LabEffect::ResetCache);
            }
            _ => {}
        }
    }
}
