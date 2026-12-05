// Data linter for the bundled `hardware.json` and `games.json`.
//
// The hardware and games tables are the project's most community-edited
// files; a typo there silently downgrades every affected match. The linter
// runs as part of `cargo test` and in CI, and reports:
//
// - unsupported `schema_version`s
// - score values outside the documented ranges
// - keys that tokenize identically (one silently shadows the other)
// - game requirements naming parts that are missing from the hardware table
// - recommended tiers weaker than the minimums they accompany
// - duplicate Steam app ids

use crate::db::{self, tokenize};
use anyhow::{Context, Result};

// The schema version these tables were last migrated to. Bump when the
// on-disk format gains fields, and add a migration note in the loader.
pub const HARDWARE_SCHEMA_VERSION: u32 = 2;
pub const GAMES_SCHEMA_VERSION: u32 = 2;

pub fn lint() -> Result<Vec<String>> {
    let mut problems = Vec::new();
    lint_hardware(&mut problems);
    lint_games(&mut problems);
    Ok(problems)
}

fn lint_hardware(problems: &mut Vec<String>) {
    let d = db::db();
    // Duplicate token sequences: two keys that normalize to the same tokens
    // make the longest-match rule pick one silently.
    let mut seen: std::collections::HashMap<Vec<String>, &str> = std::collections::HashMap::new();
    let cpu_entries = d.cpu_keys().collect::<Vec<_>>();
    let gpu_entries = d.gpu_keys().collect::<Vec<_>>();
    for (kind, entries) in [("cpu", cpu_entries), ("gpu", gpu_entries)] {
        for (key, score) in entries {
            if score < 1 || score > 1_000_000 {
                problems.push(format!(
                    "{kind} `{key}`: score {score} outside the documented range"
                ));
            }
            if key
                .chars()
                .any(|c| c.is_ascii_uppercase() || matches!(c, '®' | '™'))
            {
                problems.push(format!(
                    "{kind} `{key}`: keys must be lowercase without ®/™"
                ));
            }
            if let Some(previous) = seen.insert(tokenize(key), key) {
                problems.push(format!(
                    "{kind} `{key}` tokenizes identically to `{previous}`; one shadows the other"
                ));
            }
        }
    }
}

fn lint_games(problems: &mut Vec<String>) {
    let d = db::db();
    let games = match crate::games::load(None) {
        Ok(games) => games,
        Err(e) => {
            problems.push(format!("games.json failed to load: {e:#}"));
            return;
        }
    };
    let mut appids: std::collections::HashMap<u32, &str> = std::collections::HashMap::new();
    for game in &games {
        let levels = std::iter::once(&game.minimum).chain(game.recommended.as_ref());
        for level in levels {
            if level.ram_gb < 0.0 || level.ram_gb > 1024.0 {
                problems.push(format!(
                    "{}: implausible RAM requirement {}",
                    game.name, level.ram_gb
                ));
            }
            if level.vram_gb < 0.0 || level.vram_gb > 64.0 {
                problems.push(format!(
                    "{}: implausible VRAM requirement {}",
                    game.name, level.vram_gb
                ));
            }
            for cpu in &level.cpu {
                if d.cpu_key(cpu).is_none() {
                    problems.push(format!(
                        "{}: required CPU `{cpu}` is not in the hardware table",
                        game.name
                    ));
                }
            }
            for gpu in &level.gpu {
                if d.gpu_key(gpu).is_none() {
                    problems.push(format!(
                        "{}: required GPU `{gpu}` is not in the hardware table",
                        game.name
                    ));
                }
            }
        }
        // A recommended tier that is weaker than its own minimum is a data bug.
        if let Some(rec) = &game.recommended {
            let min = &game.minimum;
            let weakest_cpu = |keys: &[String]| {
                keys.iter()
                    .filter_map(|k| d.cpu_key(k))
                    .min()
                    .unwrap_or(u32::MAX)
            };
            let weakest_gpu = |keys: &[String]| {
                keys.iter()
                    .filter_map(|k| d.gpu_key(k))
                    .min()
                    .unwrap_or(u32::MAX)
            };
            if weakest_cpu(&min.cpu) > weakest_cpu(&rec.cpu)
                || weakest_gpu(&min.gpu) > weakest_gpu(&rec.gpu)
                || min.ram_gb > rec.ram_gb
            {
                problems.push(format!(
                    "{}: the recommended tier is weaker than the minimum tier",
                    game.name
                ));
            }
        }
        if let Some(appid) = game.steam_appid
            && let Some(previous) = appids.insert(appid, game.name.as_str())
        {
            problems.push(format!(
                "{} and {previous} both claim Steam appid {appid}",
                game.name
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bundled_data_files_pass_the_linter() {
        let problems = super::lint().unwrap();
        assert!(
            problems.is_empty(),
            "bundled data has problems:\n{}",
            problems.join("\n")
        );
    }
}
