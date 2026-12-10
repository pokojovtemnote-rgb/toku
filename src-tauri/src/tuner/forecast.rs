//! Rough speed forecast. Only produced when there is a measured baseline or a
//! memory bandwidth to divide by; otherwise the UI says that speed is available after warm-up.

use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedRange {
    pub min_tok_s: f32,
    pub max_tok_s: f32,
}

#[derive(Debug, Clone)]
pub struct ForecastInput {
    pub active_weight_bytes: u64,
    pub memory_bandwidth_gbps: Option<f64>,
    pub calibrated_tok_s: Option<f64>,
}

pub fn forecast(input: &ForecastInput) -> Option<SpeedRange> {
    if let Some(calibrated) = input.calibrated_tok_s.filter(|value| *value > 0.0) {
        return Some(SpeedRange {
            min_tok_s: (calibrated * 0.85) as f32,
            max_tok_s: (calibrated * 1.15) as f32,
        });
    }

    let bandwidth = input.memory_bandwidth_gbps.filter(|value| *value > 0.0)?;
    if input.active_weight_bytes == 0 {
        return None;
    }

    // Every generated token streams the active weights once.
    let theoretical = bandwidth * 1e9 / input.active_weight_bytes as f64;
    if !theoretical.is_finite() || theoretical <= 0.0 {
        return None;
    }

    Some(SpeedRange {
        min_tok_s: (theoretical * 0.55) as f32,
        max_tok_s: (theoretical * 0.75) as f32,
    })
}
