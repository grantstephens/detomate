//! Native signal modules. Rules: `docs/contracts/modules.md`.

pub mod ua;
pub mod util;

pub mod asn_geo_rdns;
pub mod clock_tz_consistency;
pub mod gl_signature;
pub mod hardware_probes;
pub mod hash_rate_vs_device;
pub mod heavy_rate_vs_device;
pub mod hidden_url_timing;
pub mod latency_probe;
pub mod render_consistency;
pub mod resource_fetch_coherence;
pub mod tls_ua_coherence;
pub mod upload_vs_network;

use detomate_core::Module;

/// Every built-in module, in declaration order, with default parameters.
pub fn all() -> Vec<Box<dyn Module>> {
    all_with(0)
}

/// Every built-in module, in declaration order. `origin_rtt_ms` is the round trip between a CDN and
/// this origin (0 without one); see `latency_probe`.
pub fn all_with(origin_rtt_ms: u32) -> Vec<Box<dyn Module>> {
    vec![
        Box::new(asn_geo_rdns::AsnGeoRdns::new()),
        Box::new(tls_ua_coherence::TlsUaCoherence::new()),
        Box::new(resource_fetch_coherence::ResourceFetchCoherence::new()),
        Box::new(hash_rate_vs_device::HashRateVsDevice::new()),
        Box::new(clock_tz_consistency::ClockTzConsistency::new()),
        Box::new(hidden_url_timing::HiddenUrlTiming::new()),
        Box::new(heavy_rate_vs_device::HeavyRateVsDevice::new()),
        Box::new(latency_probe::LatencyProbe::with_origin_rtt_ms(
            origin_rtt_ms,
        )),
        Box::new(upload_vs_network::UploadVsNetwork::new()),
        Box::new(hardware_probes::HardwareProbes::new()),
        Box::new(render_consistency::RenderConsistency::new()),
        Box::new(gl_signature::GlSignature::new()),
    ]
}
