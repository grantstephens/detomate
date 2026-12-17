//! Native signal modules. Rules: `docs/contracts/modules.md`.

pub mod ua;
pub mod util;

pub mod asn_geo_rdns;
pub mod clock_tz_consistency;
pub mod hardware_probes;
pub mod hash_rate_vs_device;
pub mod heavy_rate_vs_device;
pub mod heavy_rate_vs_probe;
pub mod hidden_url_timing;
pub mod latency_probe;
pub mod resource_fetch_coherence;
pub mod tls_ua_coherence;
pub mod upload_vs_network;

use detomate_core::Module;

/// Every built-in module, in declaration order.
pub fn all() -> Vec<Box<dyn Module>> {
    vec![
        Box::new(asn_geo_rdns::AsnGeoRdns::new()),
        Box::new(tls_ua_coherence::TlsUaCoherence::new()),
        Box::new(resource_fetch_coherence::ResourceFetchCoherence::new()),
        Box::new(hash_rate_vs_device::HashRateVsDevice::new()),
        Box::new(clock_tz_consistency::ClockTzConsistency::new()),
        Box::new(hidden_url_timing::HiddenUrlTiming::new()),
        Box::new(heavy_rate_vs_probe::HeavyRateVsProbe::new()),
        Box::new(heavy_rate_vs_device::HeavyRateVsDevice::new()),
        Box::new(latency_probe::LatencyProbe::new()),
        Box::new(upload_vs_network::UploadVsNetwork::new()),
        Box::new(hardware_probes::HardwareProbes::new()),
    ]
}
