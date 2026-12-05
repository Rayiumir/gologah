use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BenchmarkBundle {
    pub version: u16,
    #[serde(default)]
    pub observations: Vec<BenchmarkObservation>,
    #[serde(default)]
    pub component_scores: Vec<ComponentScoreObservation>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ComponentScoreObservation {
    pub component: String,
    pub model: String,
    pub benchmark_name: String,
    pub score: f64,
    pub unit: String,
    pub captured_at: String,
    pub source_name: String,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BenchmarkObservation {
    pub game_id: String,
    pub game_name: String,
    pub cpu_model: String,
    pub gpu_model: String,
    pub resolution_width: u32,
    pub resolution_height: u32,
    pub preset: String,
    pub upscaler: String,
    pub upscaler_mode: String,
    pub fps_low: f32,
    pub fps_average: f32,
    pub fps_max: f32,
    pub captured_at: String,
    pub source_name: String,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub driver_version: Option<String>,
}

#[derive(Clone, Debug)]
pub struct FpsQuery<'a> {
    pub game_id: &'a str,
    pub cpu_model: &'a str,
    pub gpu_model: &'a str,
    pub resolution_width: u32,
    pub resolution_height: u32,
    pub preset: &'a str,
    pub upscaler: &'a str,
    pub upscaler_mode: &'a str,
}

#[derive(Clone, Debug)]
pub struct FpsEstimate {
    pub low: f32,
    pub typical: f32,
    pub high: f32,
    pub sample_count: usize,
    pub confidence: u8,
    pub sources: Vec<String>,
    pub captured_from: String,
    pub captured_to: String,
    pub confidence_reasons: Vec<String>,
}

impl BenchmarkBundle {
    pub fn from_json(json: &str) -> Result<Self> {
        let bundle: Self = serde_json::from_str(json).context("invalid benchmark bundle JSON")?;
        bundle.validate()?;
        Ok(bundle)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1,
            "unsupported benchmark bundle version {}",
            self.version
        );
        ensure!(
            !self.observations.is_empty() || !self.component_scores.is_empty(),
            "benchmark bundle contains no observations"
        );
        ensure!(
            self.observations.len() + self.component_scores.len() <= 100_000,
            "benchmark bundle is too large"
        );
        for observation in &self.observations {
            ensure!(
                !observation.game_id.trim().is_empty(),
                "game_id is required"
            );
            ensure!(
                !observation.game_name.trim().is_empty(),
                "game_name is required"
            );
            ensure!(
                !observation.cpu_model.trim().is_empty(),
                "cpu_model is required"
            );
            ensure!(
                !observation.gpu_model.trim().is_empty(),
                "gpu_model is required"
            );
            ensure!(
                (320..=16_000).contains(&observation.resolution_width)
                    && (320..=16_000).contains(&observation.resolution_height),
                "resolution is outside the supported range"
            );
            ensure!(!observation.preset.trim().is_empty(), "preset is required");
            ensure!(
                !observation.upscaler.trim().is_empty(),
                "upscaler is required"
            );
            ensure!(
                !observation.upscaler_mode.trim().is_empty(),
                "upscaler_mode is required"
            );
            ensure!(
                observation.fps_low.is_finite()
                    && observation.fps_average.is_finite()
                    && observation.fps_max.is_finite()
                    && observation.fps_low > 0.0
                    && observation.fps_average >= observation.fps_low
                    && observation.fps_max >= observation.fps_average
                    && observation.fps_max <= 1_000.0,
                "FPS values must be finite, positive, and ordered"
            );
            ensure!(
                !observation.source_name.trim().is_empty(),
                "source_name is required"
            );
            time::OffsetDateTime::parse(
                &observation.captured_at,
                &time::format_description::well_known::Rfc3339,
            )
            .context("captured_at must use RFC 3339")?;
        }
        for score in &self.component_scores {
            ensure!(
                score.component.eq_ignore_ascii_case("cpu")
                    || score.component.eq_ignore_ascii_case("gpu"),
                "component must be CPU or GPU"
            );
            ensure!(
                !score.model.trim().is_empty(),
                "component model is required"
            );
            ensure!(
                !score.benchmark_name.trim().is_empty(),
                "benchmark_name is required"
            );
            ensure!(
                score.score.is_finite() && score.score > 0.0 && score.score <= 1_000_000_000.0,
                "component score is invalid"
            );
            ensure!(
                !score.unit.trim().is_empty(),
                "component score unit is required"
            );
            ensure!(
                !score.source_name.trim().is_empty(),
                "source_name is required"
            );
            time::OffsetDateTime::parse(
                &score.captured_at,
                &time::format_description::well_known::Rfc3339,
            )
            .context("captured_at must use RFC 3339")?;
        }
        Ok(())
    }
}

pub fn estimate(
    observations: &[BenchmarkObservation],
    query: &FpsQuery<'_>,
) -> Option<FpsEstimate> {
    let cpu = canonical_model(query.cpu_model, true);
    let gpu = canonical_model(query.gpu_model, false);
    let game_id = crate::games::norm(query.game_id);
    let mut matched: Vec<&BenchmarkObservation> = observations
        .iter()
        .filter(|item| crate::games::norm(&item.game_id) == game_id)
        .filter(|item| canonical_model(&item.cpu_model, true) == cpu)
        .filter(|item| canonical_model(&item.gpu_model, false) == gpu)
        .filter(|item| {
            item.resolution_width == query.resolution_width
                && item.resolution_height == query.resolution_height
        })
        .filter(|item| item.preset.eq_ignore_ascii_case(query.preset))
        .filter(|item| item.upscaler.eq_ignore_ascii_case(query.upscaler))
        .filter(|item| item.upscaler_mode.eq_ignore_ascii_case(query.upscaler_mode))
        .collect();
    if matched.is_empty() {
        return None;
    }
    matched.sort_by_key(|item| {
        time::OffsetDateTime::parse(
            &item.captured_at,
            &time::format_description::well_known::Rfc3339,
        )
        .map(|date| date.unix_timestamp_nanos())
        .unwrap_or_default()
    });
    let mut averages: Vec<f32> = matched.iter().map(|item| item.fps_average).collect();
    let mut lows: Vec<f32> = matched.iter().map(|item| item.fps_low).collect();
    let mut highs: Vec<f32> = matched.iter().map(|item| item.fps_max).collect();
    averages.sort_by(f32::total_cmp);
    lows.sort_by(f32::total_cmp);
    highs.sort_by(f32::total_cmp);
    let oldest = matched.first()?.captured_at.clone();
    let newest = matched.last()?.captured_at.clone();
    let source_names: BTreeSet<String> = matched
        .iter()
        .map(|item| item.source_name.clone())
        .collect();
    let source_urls = matched
        .iter()
        .filter(|item| item.source_url.is_some())
        .count();
    let newest_date =
        time::OffsetDateTime::parse(&newest, &time::format_description::well_known::Rfc3339)
            .ok()?;
    let age_days = (time::OffsetDateTime::now_utc() - newest_date)
        .whole_days()
        .max(0);
    let sample_score = (matched.len().min(8) * 8) as u8;
    let freshness_score = if age_days <= 90 {
        20
    } else if age_days <= 365 {
        10
    } else {
        0
    };
    let provenance_score = if source_urls == matched.len() {
        15
    } else if source_urls > 0 {
        8
    } else {
        0
    };
    let source_score = if source_names.len() >= 3 {
        10
    } else if source_names.len() == 2 {
        7
    } else {
        3
    };
    let confidence =
        (15 + sample_score + freshness_score + provenance_score + source_score).min(95);
    let mut reasons = vec!["Exact game, CPU, GPU, resolution, quality, and upscaler match".into()];
    reasons.push(format!(
        "{} matching observation(s) from {} source(s)",
        matched.len(),
        source_names.len()
    ));
    if source_urls < matched.len() {
        reasons.push("Some observations have no source URL".into());
    }
    if age_days > 365 {
        reasons.push("The newest observation is over a year old".into());
    }
    Some(FpsEstimate {
        low: percentile_mid(&lows),
        typical: percentile_mid(&averages),
        high: percentile_mid(&highs),
        sample_count: matched.len(),
        confidence,
        sources: source_names.into_iter().collect(),
        captured_from: oldest,
        captured_to: newest,
        confidence_reasons: reasons,
    })
}

fn canonical_model(model: &str, cpu: bool) -> String {
    let db = crate::db::db();
    let matched = if cpu { db.cpu(model) } else { db.gpu(model) };
    matched.map(|matched| matched.key).unwrap_or_else(|| {
        model
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    })
}

fn percentile_mid(values: &[f32]) -> f32 {
    if values.len().is_multiple_of(2) {
        let upper = values.len() / 2;
        (values[upper - 1] + values[upper]) / 2.0
    } else {
        values[values.len() / 2]
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{BenchmarkBundle, BenchmarkObservation, FpsQuery, estimate};

    pub(crate) fn observation() -> BenchmarkObservation {
        BenchmarkObservation {
            game_id: "cyberpunk2077".into(),
            game_name: "Cyberpunk 2077".into(),
            cpu_model: "i5-12400f".into(),
            gpu_model: "rtx 3060".into(),
            resolution_width: 1920,
            resolution_height: 1080,
            preset: "High".into(),
            upscaler: "DLSS".into(),
            upscaler_mode: "Quality".into(),
            fps_low: 54.0,
            fps_average: 72.0,
            fps_max: 88.0,
            captured_at: "2026-11-20T12:00:00Z".into(),
            source_name: "Lab A".into(),
            source_url: Some("https://example.com/bench".into()),
            driver_version: Some("1.0".into()),
        }
    }

    #[test]
    fn validates_bundle_version_and_measurements() {
        let mut bundle = BenchmarkBundle {
            version: 1,
            observations: vec![observation()],
            component_scores: vec![],
        };
        assert!(bundle.validate().is_ok());
        bundle.observations[0].fps_low = 75.0;
        assert!(bundle.validate().is_err());
        bundle.version = 2;
        assert!(bundle.validate().is_err());
    }

    #[test]
    fn estimates_only_matching_game_hardware_and_settings() {
        let data = [observation(), observation()];
        let query = FpsQuery {
            game_id: "Cyberpunk 2077",
            cpu_model: "Intel Core i5-12400F",
            gpu_model: "NVIDIA GeForce RTX 3060",
            resolution_width: 1920,
            resolution_height: 1080,
            preset: "high",
            upscaler: "dlss",
            upscaler_mode: "quality",
        };
        let result = estimate(&data, &query).unwrap();
        assert_eq!(result.low, 54.0);
        assert_eq!(result.typical, 72.0);
        assert_eq!(result.high, 88.0);
        assert_eq!(result.sample_count, 2);
        let wrong_resolution = FpsQuery {
            resolution_width: 2560,
            ..query
        };
        assert!(estimate(&data, &wrong_resolution).is_none());
    }
}
