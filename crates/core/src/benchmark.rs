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
    estimate_inner(observations, query, false)
}

// A nearby-hardware estimate: observations within ±35% component score of the
// queried parts are combined with similarity weights and adjusted for
// resolution and quality preset. Confidence is lower than an exact match and
// the reasons spell out the approximation.
pub fn estimate_similar(
    observations: &[BenchmarkObservation],
    query: &FpsQuery<'_>,
) -> Option<FpsEstimate> {
    estimate_inner(observations, query, true)
}

// Best of both: exact matches win; similar hardware fills the gaps.
pub fn best_estimate(
    observations: &[BenchmarkObservation],
    query: &FpsQuery<'_>,
) -> Option<FpsEstimate> {
    estimate(observations, query).or_else(|| estimate_similar(observations, query))
}

fn estimate_inner(
    observations: &[BenchmarkObservation],
    query: &FpsQuery<'_>,
    fuzzy: bool,
) -> Option<FpsEstimate> {
    let cpu = canonical_model(query.cpu_model, true);
    let gpu = canonical_model(query.gpu_model, false);
    let game_id = crate::games::norm(query.game_id);
    let db = crate::db::db();
    let query_cpu_score = db.cpu_score(&cpu).unwrap_or(0) as f32;
    let query_gpu_score = db.gpu_score(&gpu).unwrap_or(0) as f32;
    let query_pixels = query.resolution_width as f32 * query.resolution_height as f32;

    let mut weighted: Vec<(&BenchmarkObservation, f32)> = observations
        .iter()
        .filter(|item| crate::games::norm(&item.game_id) == game_id)
        .filter_map(|item| {
            if !fuzzy {
                let exact = canonical_model(&item.cpu_model, true) == cpu
                    && canonical_model(&item.gpu_model, false) == gpu
                    && item.resolution_width == query.resolution_width
                    && item.resolution_height == query.resolution_height
                    && item.preset.eq_ignore_ascii_case(query.preset)
                    && item.upscaler.eq_ignore_ascii_case(query.upscaler)
                    && item.upscaler_mode.eq_ignore_ascii_case(query.upscaler_mode);
                return exact.then_some((item, 1.0));
            }
            // Same game only; then similarity in score space.
            let item_cpu = canonical_model(&item.cpu_model, true);
            let item_gpu = canonical_model(&item.gpu_model, false);
            let cpu_score = db.cpu_score(&item_cpu).unwrap_or(0) as f32;
            let gpu_score = db.gpu_score(&item_gpu).unwrap_or(0) as f32;
            if query_cpu_score <= 0.0
                || query_gpu_score <= 0.0
                || cpu_score <= 0.0
                || gpu_score <= 0.0
            {
                return None; // nothing to compare against
            }
            let cpu_ratio = query_cpu_score / cpu_score;
            let gpu_ratio = query_gpu_score / gpu_score;
            if !((0.65..=1.35).contains(&cpu_ratio) && (0.65..=1.35).contains(&gpu_ratio)) {
                return None;
            }
            // Weight from closeness: 1.0 at an exact match, decaying outward.
            let closeness =
                (cpu_ratio.max(1.0 / cpu_ratio) - 1.0) + (gpu_ratio.max(1.0 / gpu_ratio) - 1.0);
            let weight = (-closeness / 0.35).exp();
            // Quality-preset affinity; the resolution adjustment is applied
            // once on the final numbers below.
            let preset_w = preset_affinity(&item.preset, query.preset);
            let upscale_w = if item.upscaler.eq_ignore_ascii_case(query.upscaler)
                && item.upscaler_mode.eq_ignore_ascii_case(query.upscaler_mode)
            {
                1.0
            } else {
                0.85
            };
            Some((item, weight * preset_w * upscale_w))
        })
        .filter(|(_, w)| *w > 0.05)
        .collect();
    if weighted.is_empty() {
        return None;
    }
    weighted.sort_by(|a, b| a.0.captured_at.cmp(&b.0.captured_at));

    let weighted_median = |mut values: Vec<(f32, f32)>| -> f32 {
        values.sort_by(|a, b| a.0.total_cmp(&b.0));
        let total: f32 = values.iter().map(|(_, w)| *w).sum();
        let mut acc = 0.0;
        for (value, w) in &values {
            acc += w;
            if acc >= total / 2.0 {
                return *value;
            }
        }
        values.last().map(|(v, _)| *v).unwrap_or(0.0)
    };

    let oldest = weighted.first()?.0.captured_at.clone();
    let newest = weighted.last()?.0.captured_at.clone();
    let source_names: BTreeSet<String> = weighted
        .iter()
        .map(|(item, _)| item.source_name.clone())
        .collect();
    let source_urls = weighted
        .iter()
        .filter(|(item, _)| item.source_url.is_some())
        .count();
    let total = weighted.len();
    let newest_date =
        time::OffsetDateTime::parse(&newest, &time::format_description::well_known::Rfc3339)
            .ok()?;
    let age_days = (time::OffsetDateTime::now_utc() - newest_date)
        .whole_days()
        .max(0);

    let sample_score = (total.min(8) * 8) as u8;
    let freshness_score = if age_days <= 90 {
        20
    } else if age_days <= 365 {
        10
    } else {
        0
    };
    let provenance_score = if source_urls == total {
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
    let similarity_penalty = if fuzzy { 25 } else { 0 };
    let confidence = (15 + sample_score + freshness_score + provenance_score + source_score)
        .saturating_sub(similarity_penalty)
        .min(95);

    let mut reasons = if fuzzy {
        vec!["Nearby hardware within ±35% of this CPU/GPU score".into()]
    } else {
        vec!["Exact game, CPU, GPU, resolution, quality, and upscaler match".into()]
    };
    reasons.push(format!(
        "{} matching observation(s) from {} source(s)",
        total,
        source_names.len()
    ));
    if source_urls < total {
        reasons.push("Some observations have no source URL".into());
    }
    if age_days > 365 {
        reasons.push("The newest observation is over a year old".into());
    }

    // Resolution adjustment applied to the final numbers: observations taken
    // at other pixel counts are rescaled before aggregation.
    let scaled = |values: Vec<(f32, f32)>| -> Vec<(f32, f32)> {
        weighted
            .iter()
            .zip(values)
            .map(|((item, w), (v, _))| {
                let pixels = item.resolution_width as f32 * item.resolution_height as f32;
                // GPU-bound scaling: sub-linear (render scale ≈ pixels^0.75).
                let factor = ((pixels / query_pixels).powf(0.75)).clamp(0.4, 2.5);
                (v * factor, *w)
            })
            .collect()
    };
    let lows = scaled(weighted.iter().map(|(i, w)| (i.fps_low, *w)).collect());
    let averages = scaled(weighted.iter().map(|(i, w)| (i.fps_average, *w)).collect());
    let highs = scaled(weighted.iter().map(|(i, w)| (i.fps_max, *w)).collect());

    Some(FpsEstimate {
        low: weighted_median(lows),
        typical: weighted_median(averages),
        high: weighted_median(highs),
        sample_count: total,
        confidence,
        sources: source_names.into_iter().collect(),
        captured_from: oldest,
        captured_to: newest,
        confidence_reasons: reasons,
    })
}

// How well an observation's quality preset matches the queried one, as a
// multiplier: same preset 1.0, one step apart 0.9, two steps 0.75.
fn preset_affinity(observed: &str, queried: &str) -> f32 {
    const STEPS: [&str; 6] = ["low", "medium", "high", "very high", "ultra", "max"];
    let step = |name: &str| -> Option<usize> {
        let name = name.to_lowercase();
        STEPS
            .iter()
            .position(|s| name.contains(s))
            .or_else(|| name.contains("medium").then_some(1))
    };
    match (step(observed), step(queried)) {
        (Some(a), Some(b)) => match a.abs_diff(b) {
            0 => 1.0,
            1 => 0.9,
            _ => 0.75,
        },
        _ => 0.9, // unknown presets: mild penalty
    }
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

#[cfg(test)]
pub(crate) mod tests {
    use super::{BenchmarkBundle, BenchmarkObservation, FpsQuery, estimate, estimate_similar};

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

    #[test]
    fn similar_hardware_fills_the_gaps_with_lower_confidence() {
        // The recorded GPU is ~8% slower than the query, CPU ~10%.
        let mut similar = observation();
        similar.cpu_model = "i3-12100f".into();
        similar.gpu_model = "rx 6600".into();
        let query = FpsQuery {
            game_id: "Cyberpunk 2077",
            cpu_model: "i5-12400f",
            gpu_model: "rtx 3060",
            resolution_width: 1920,
            resolution_height: 1080,
            preset: "High",
            upscaler: "DLSS",
            upscaler_mode: "Quality",
        };
        // Exact matching finds nothing; the similarity path does.
        assert!(estimate(&[similar.clone()], &query).is_none());
        let fuzzy = estimate_similar(&[similar], &query).unwrap();
        assert_eq!(fuzzy.sample_count, 1);
        assert!(fuzzy.confidence < 80, "{}", fuzzy.confidence);
        assert!(
            fuzzy
                .confidence_reasons
                .iter()
                .any(|r| r.contains("Nearby"))
        );
        // Numbers stay plausible and ordered.
        assert!(fuzzy.low <= fuzzy.typical && fuzzy.typical <= fuzzy.high);
        assert!(fuzzy.typical > 20.0, "{}", fuzzy.typical);
    }

    #[test]
    fn distant_hardware_is_not_used_for_estimates() {
        let mut distant = observation();
        distant.gpu_model = "rtx 2060".into(); // far below the query GPU
        let query = FpsQuery {
            game_id: "Cyberpunk 2077",
            cpu_model: "i5-12400f",
            gpu_model: "rtx 4090",
            resolution_width: 1920,
            resolution_height: 1080,
            preset: "High",
            upscaler: "DLSS",
            upscaler_mode: "Quality",
        };
        assert!(estimate_similar(&[distant], &query).is_none());
    }
}
