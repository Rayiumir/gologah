use crate::benchmark::{
    BenchmarkBundle, BenchmarkObservation, ComponentScoreObservation, FpsEstimate, FpsQuery,
};
use crate::monitor::Sample;
use crate::steam::SteamGame;
use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::path::{Path, PathBuf};
use std::time::Duration;

const SCHEMA_VERSION: i64 = 4;

pub struct Storage {
    connection: Connection,
    path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct MonitorSession {
    pub id: i64,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub sample_count: usize,
}

#[derive(Clone, Debug)]
pub struct CachedSteamGame {
    pub game: SteamGame,
    pub fetched_at: String,
    pub is_stale: bool,
}

impl Storage {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("could not create database directory {}", parent.display())
            })?;
        }
        let connection = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .with_context(|| format!("could not open database {}", path.display()))?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        Self::migrate(&connection)?;
        Ok(Self { connection, path })
    }

    pub fn open_default() -> Result<Self> {
        Self::open(default_path()?)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    pub fn start_monitor_session(&self) -> Result<i64> {
        self.connection.execute(
            "INSERT INTO monitor_sessions (started_at) VALUES (?1)",
            [timestamp_now()?],
        )?;
        Ok(self.connection.last_insert_rowid())
    }

    pub fn stop_monitor_session(&self, id: i64) -> Result<()> {
        self.connection.execute(
            "UPDATE monitor_sessions SET ended_at = ?1 WHERE id = ?2 AND ended_at IS NULL",
            rusqlite::params![timestamp_now()?, id],
        )?;
        Ok(())
    }

    // Sessions still open from an earlier run (the window was closed or the
    // app died while recording) end at their last sample, or at their start
    // when they have none, so retention can prune them. Call only at start-up,
    // before a new recording begins.
    pub fn close_orphaned_monitor_sessions(&self) -> Result<usize> {
        let closed = self.connection.execute(
            "UPDATE monitor_sessions SET ended_at = COALESCE(
                 (SELECT max(m.captured_at) FROM monitor_samples m
                  WHERE m.session_id = monitor_sessions.id),
                 started_at)
             WHERE ended_at IS NULL",
            [],
        )?;
        Ok(closed)
    }

    pub fn record_monitor_sample(&self, session_id: i64, sample: &Sample) -> Result<()> {
        self.connection.execute(
            "INSERT INTO monitor_samples (
                session_id, captured_at, gpu_identity, cpu_total, cpu_max_core,
                gpu_util, vram_pct, ram_pct, swap_used_mb, disk_busy_pct, disk_mb_s, cpu_temp
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            rusqlite::params![
                session_id,
                timestamp_now()?,
                sample.gpu_identity.as_deref(),
                sample.cpu_total,
                sample.cpu_max_core,
                sample.gpu_util,
                sample.vram_pct,
                sample.ram_pct,
                sample.swap_used_mb,
                sample.disk_busy_pct,
                sample.disk_mb_s,
                sample.cpu_temp,
            ],
        )?;
        Ok(())
    }

    pub fn monitor_sessions(&self, limit: usize) -> Result<Vec<MonitorSession>> {
        let mut statement = self.connection.prepare(
            "SELECT s.id, s.started_at, s.ended_at, count(m.id)
             FROM monitor_sessions s LEFT JOIN monitor_samples m ON m.session_id = s.id
             GROUP BY s.id ORDER BY s.id DESC LIMIT ?1",
        )?;
        let rows = statement.query_map([limit as i64], |row| {
            Ok(MonitorSession {
                id: row.get(0)?,
                started_at: row.get(1)?,
                ended_at: row.get(2)?,
                sample_count: row.get::<_, i64>(3)?.max(0) as usize,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn monitor_samples(&self, session_id: i64) -> Result<Vec<Sample>> {
        let mut statement = self.connection.prepare(
            "SELECT cpu_total, cpu_max_core, gpu_util, vram_pct, gpu_identity, ram_pct, swap_used_mb,
                    disk_busy_pct, disk_mb_s, cpu_temp
             FROM monitor_samples WHERE session_id = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map([session_id], |row| {
            Ok(Sample {
                cpu_total: row.get(0)?,
                cpu_max_core: row.get(1)?,
                gpu_util: row.get(2)?,
                vram_pct: row.get(3)?,
                gpu_identity: row.get(4)?,
                ram_pct: row.get(5)?,
                swap_used_mb: row.get(6)?,
                disk_busy_pct: row.get(7)?,
                disk_mb_s: row.get(8)?,
                cpu_temp: row.get(9)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn monitor_csv(&self, session_id: i64) -> Result<String> {
        let mut statement = self.connection.prepare(
            "SELECT captured_at, gpu_identity, cpu_total, cpu_max_core, gpu_util, vram_pct, ram_pct,
                    swap_used_mb, disk_busy_pct, disk_mb_s, cpu_temp
             FROM monitor_samples WHERE session_id = ?1 ORDER BY id",
        )?;
        let mut csv = String::from(
            "captured_at,gpu_identity,cpu_total,cpu_max_core,gpu_util,vram_pct,ram_pct,swap_used_mb,disk_busy_pct,disk_mb_s,cpu_temp\n",
        );
        let mut rows = statement.query([session_id])?;
        while let Some(row) = rows.next()? {
            let values = [
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                row.get::<_, f32>(2)?.to_string(),
                row.get::<_, f32>(3)?.to_string(),
                optional_csv(row.get(4)?),
                optional_csv(row.get(5)?),
                row.get::<_, f32>(6)?.to_string(),
                row.get::<_, f32>(7)?.to_string(),
                optional_csv(row.get(8)?),
                row.get::<_, f32>(9)?.to_string(),
                optional_csv(row.get(10)?),
            ];
            csv.push_str(
                &values
                    .iter()
                    .map(|value| csv_cell(value))
                    .collect::<Vec<_>>()
                    .join(","),
            );
            csv.push('\n');
        }
        Ok(csv)
    }

    pub fn delete_monitor_session(&self, id: i64) -> Result<()> {
        self.connection
            .execute("DELETE FROM monitor_sessions WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Remove every piece of stored data associated with an application:
    /// - its game/app GPU profile (keyed by the display name, as the Games
    ///   page saves it)
    /// - its Steam cache entry (matched by appid when non-zero)
    /// - all benchmark observations recorded against it (their game_id is
    ///   normalized, matching `crate::games::norm`)
    ///
    /// Monitor sessions are recording artefacts, not app-specific, so they
    /// are left untouched.
    pub fn delete_app_history(&self, app_name: &str, steam_appid: Option<u32>) -> Result<()> {
        self.connection
            .execute("DELETE FROM game_profiles WHERE game_id = ?1", [app_name])?;
        if let Some(appid) = steam_appid {
            self.connection
                .execute("DELETE FROM steam_cache WHERE app_id = ?1", [appid])?;
        }
        let game_id = crate::games::norm(app_name);
        self.connection.execute(
            "DELETE FROM benchmark_observations WHERE game_id = ?1",
            [&game_id],
        )?;
        // Also match on the display name for entries that pre-date stable game IDs.
        self.connection.execute(
            "DELETE FROM benchmark_observations WHERE game_name = ?1",
            [app_name],
        )?;
        Ok(())
    }

    pub fn game_gpu_identity(&self, game_id: &str) -> Result<Option<String>> {
        self.connection
            .query_row(
                "SELECT gpu_identity FROM game_profiles WHERE game_id = ?1",
                [game_id],
                |row| row.get(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(Into::into)
    }

    pub fn save_game_gpu_identity(
        &self,
        game_id: &str,
        game_name: &str,
        gpu_identity: Option<&str>,
    ) -> Result<()> {
        self.connection.execute(
            "INSERT INTO game_profiles (game_id, game_name, gpu_identity)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(game_id) DO UPDATE SET
                game_name = excluded.game_name,
                gpu_identity = excluded.gpu_identity",
            rusqlite::params![game_id, game_name, gpu_identity],
        )?;
        Ok(())
    }

    pub fn save_steam_game(&self, game: &SteamGame) -> Result<String> {
        let fetched_at = timestamp_now()?;
        let payload = serde_json::to_string(game)?;
        self.connection.execute(
            "INSERT INTO steam_cache (app_id, name, payload_json, fetched_at, refresh_error)
             VALUES (?1, ?2, ?3, ?4, NULL)
             ON CONFLICT(app_id) DO UPDATE SET name = excluded.name, payload_json = excluded.payload_json,
                 fetched_at = excluded.fetched_at, refresh_error = NULL",
            rusqlite::params![game.appid, game.name, payload, fetched_at],
        )?;
        Ok(fetched_at)
    }

    pub fn cached_steam_game(&self, app_id: u32) -> Result<Option<CachedSteamGame>> {
        let payload = self.connection.query_row(
            "SELECT payload_json, fetched_at FROM steam_cache WHERE app_id = ?1",
            [app_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        );
        let (payload, fetched_at) = match payload {
            Ok(value) => value,
            Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let game = serde_json::from_str(&payload)?;
        let stale_before = (time::OffsetDateTime::now_utc() - time::Duration::days(7))
            .format(&time::format_description::well_known::Rfc3339)?;
        Ok(Some(CachedSteamGame {
            game,
            is_stale: fetched_at < stale_before,
            fetched_at,
        }))
    }

    pub fn import_benchmarks(&self, bundle: &BenchmarkBundle) -> Result<usize> {
        bundle.validate()?;
        let transaction = self.connection.unchecked_transaction()?;
        let mut inserted = 0;
        for observation in &bundle.observations {
            let import_key = serde_json::to_string(observation)?;
            inserted += transaction.execute(
                "INSERT INTO benchmark_observations (
                    game_id, game_name, cpu_model, gpu_model, resolution_width, resolution_height,
                    preset, upscaler, upscaler_mode, fps_average, fps_low, fps_max, captured_at,
                    source_name, source_url, driver_version, import_key
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
                ON CONFLICT(import_key) DO NOTHING",
                rusqlite::params![
                    observation.game_id,
                    observation.game_name,
                    observation.cpu_model,
                    observation.gpu_model,
                    observation.resolution_width,
                    observation.resolution_height,
                    observation.preset,
                    observation.upscaler,
                    observation.upscaler_mode,
                    observation.fps_average,
                    observation.fps_low,
                    observation.fps_max,
                    observation.captured_at,
                    observation.source_name,
                    observation.source_url,
                    observation.driver_version,
                    import_key,
                ],
            )?;
        }
        for score in &bundle.component_scores {
            let import_key = serde_json::to_string(score)?;
            inserted += transaction.execute(
                "INSERT INTO component_benchmark_observations (
                    component, model, benchmark_name, score, unit, captured_at, source_name,
                    source_url, notes, import_key
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                ON CONFLICT(import_key) DO NOTHING",
                rusqlite::params![
                    score.component.to_lowercase(),
                    score.model,
                    score.benchmark_name,
                    score.score,
                    score.unit,
                    score.captured_at,
                    score.source_name,
                    score.source_url,
                    score.notes,
                    import_key,
                ],
            )?;
        }
        transaction.commit()?;
        Ok(inserted)
    }

    pub fn component_benchmark_scores(&self) -> Result<Vec<ComponentScoreObservation>> {
        let mut statement = self.connection.prepare(
            "SELECT component, model, benchmark_name, score, unit, captured_at, source_name, source_url, notes
             FROM component_benchmark_observations ORDER BY captured_at DESC",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(ComponentScoreObservation {
                component: row.get(0)?,
                model: row.get(1)?,
                benchmark_name: row.get(2)?,
                score: row.get(3)?,
                unit: row.get(4)?,
                captured_at: row.get(5)?,
                source_name: row.get(6)?,
                source_url: row.get(7)?,
                notes: row.get(8)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn benchmark_observations(&self) -> Result<Vec<BenchmarkObservation>> {
        let mut statement = self.connection.prepare(
            "SELECT game_id, game_name, cpu_model, gpu_model, resolution_width, resolution_height,
                    preset, upscaler, upscaler_mode, fps_low, fps_average, fps_max, captured_at,
                    source_name, source_url, driver_version
             FROM benchmark_observations ORDER BY captured_at",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(BenchmarkObservation {
                game_id: row.get(0)?,
                game_name: row.get(1)?,
                cpu_model: row.get(2)?,
                gpu_model: row.get(3)?,
                resolution_width: row.get(4)?,
                resolution_height: row.get(5)?,
                preset: row.get(6)?,
                upscaler: row.get(7)?,
                upscaler_mode: row.get(8)?,
                fps_low: row.get(9)?,
                fps_average: row.get(10)?,
                fps_max: row.get(11)?,
                captured_at: row.get(12)?,
                source_name: row.get(13)?,
                source_url: row.get(14)?,
                driver_version: row.get(15)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn estimate_fps(&self, query: &FpsQuery<'_>) -> Result<Option<FpsEstimate>> {
        let observations = self.benchmark_observations()?;
        Ok(crate::benchmark::estimate(&observations, query))
    }

    pub fn export_benchmarks(&self) -> Result<String> {
        serde_json::to_string_pretty(&BenchmarkBundle {
            version: 1,
            observations: self.benchmark_observations()?,
            component_scores: self.component_benchmark_scores()?,
        })
        .map_err(Into::into)
    }

    pub fn prune_monitor_sessions(&self, retention_days: u16) -> Result<usize> {
        if retention_days == 0 {
            return Ok(0);
        }
        let cutoff = (time::OffsetDateTime::now_utc()
            - time::Duration::days(i64::from(retention_days)))
        .format(&time::format_description::well_known::Rfc3339)?;
        let deleted = self.connection.execute(
            "DELETE FROM monitor_sessions WHERE ended_at IS NOT NULL AND started_at < ?1",
            [cutoff],
        )?;
        Ok(deleted)
    }

    fn migrate(connection: &Connection) -> Result<()> {
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            anyhow::bail!(
                "database schema version {version} is newer than supported version {SCHEMA_VERSION}"
            );
        }
        if version == 0 {
            let transaction = connection.unchecked_transaction()?;
            transaction.execute_batch(
                "CREATE TABLE monitor_sessions (
                    id INTEGER PRIMARY KEY,
                    started_at TEXT NOT NULL,
                    ended_at TEXT,
                    label TEXT
                );
                CREATE TABLE monitor_samples (
                    id INTEGER PRIMARY KEY,
                    session_id INTEGER NOT NULL REFERENCES monitor_sessions(id) ON DELETE CASCADE,
                    captured_at TEXT NOT NULL,
                    gpu_identity TEXT,
                    cpu_total REAL NOT NULL,
                    cpu_max_core REAL NOT NULL,
                    gpu_util REAL,
                    vram_pct REAL,
                    ram_pct REAL NOT NULL,
                    swap_used_mb REAL NOT NULL,
                    disk_busy_pct REAL,
                    disk_mb_s REAL NOT NULL,
                    cpu_temp REAL
                );
                CREATE INDEX monitor_samples_session_time ON monitor_samples(session_id, captured_at);
                CREATE TABLE steam_cache (
                    app_id INTEGER PRIMARY KEY,
                    name TEXT NOT NULL,
                    payload_json TEXT NOT NULL,
                    fetched_at TEXT NOT NULL,
                    refresh_error TEXT
                );
                CREATE TABLE benchmark_observations (
                    id INTEGER PRIMARY KEY,
                    game_id TEXT NOT NULL,
                    game_name TEXT NOT NULL,
                    cpu_model TEXT NOT NULL,
                    gpu_model TEXT NOT NULL,
                    resolution_width INTEGER NOT NULL,
                    resolution_height INTEGER NOT NULL,
                    preset TEXT NOT NULL,
                    upscaler TEXT NOT NULL,
                    upscaler_mode TEXT NOT NULL,
                    fps_average REAL NOT NULL,
                    fps_low REAL,
                    fps_max REAL NOT NULL DEFAULT 0,
                    captured_at TEXT NOT NULL,
                    source_name TEXT NOT NULL,
                    source_url TEXT,
                    driver_version TEXT,
                    import_key TEXT NOT NULL,
                    UNIQUE(import_key)
                );
                CREATE INDEX benchmark_game_hardware ON benchmark_observations(game_id, gpu_model, resolution_width, resolution_height);
                CREATE TABLE component_benchmark_observations (
                    id INTEGER PRIMARY KEY,
                    component TEXT NOT NULL,
                    model TEXT NOT NULL,
                    benchmark_name TEXT NOT NULL,
                    score REAL NOT NULL,
                    unit TEXT NOT NULL,
                    captured_at TEXT NOT NULL,
                    source_name TEXT NOT NULL,
                    source_url TEXT,
                    notes TEXT,
                    import_key TEXT NOT NULL UNIQUE
                );
                CREATE INDEX component_benchmark_model ON component_benchmark_observations(component, model, benchmark_name);
                CREATE TABLE game_profiles (
                    game_id TEXT PRIMARY KEY,
                    game_name TEXT NOT NULL,
                    gpu_identity TEXT,
                    resolution_width INTEGER NOT NULL DEFAULT 1920,
                    resolution_height INTEGER NOT NULL DEFAULT 1080,
                    preset TEXT NOT NULL DEFAULT 'High',
                    upscaler TEXT NOT NULL DEFAULT 'Off',
                    upscaler_mode TEXT NOT NULL DEFAULT 'Native'
                );
                CREATE TABLE app_preferences (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );",
            )?;
            transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            transaction.commit()?;
        }
        if version == 1 {
            let transaction = connection.unchecked_transaction()?;
            transaction.execute_batch(
                "ALTER TABLE benchmark_observations ADD COLUMN fps_max REAL NOT NULL DEFAULT 0;
                 UPDATE benchmark_observations SET fps_max = fps_average WHERE fps_max = 0;",
            )?;
            transaction.pragma_update(None, "user_version", 2)?;
            transaction.commit()?;
        }
        if version <= 2 && version > 0 {
            let transaction = connection.unchecked_transaction()?;
            transaction.execute_batch(
                "CREATE TABLE component_benchmark_observations (
                    id INTEGER PRIMARY KEY,
                    component TEXT NOT NULL,
                    model TEXT NOT NULL,
                    benchmark_name TEXT NOT NULL,
                    score REAL NOT NULL,
                    unit TEXT NOT NULL,
                    captured_at TEXT NOT NULL,
                    source_name TEXT NOT NULL,
                    source_url TEXT,
                    notes TEXT,
                    import_key TEXT NOT NULL UNIQUE
                );
                CREATE INDEX component_benchmark_model ON component_benchmark_observations(component, model, benchmark_name);",
            )?;
            transaction.pragma_update(None, "user_version", 3)?;
            transaction.commit()?;
        }
        if version <= 3 && version > 0 {
            // No schema changes in version 4; this step only advances the
            // version stamp so existing databases are not rejected on open.
            let transaction = connection.unchecked_transaction()?;
            transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            transaction.commit()?;
        }
        Ok(())
    }
}

fn timestamp_now() -> Result<String> {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(Into::into)
}

fn optional_csv(value: Option<f32>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

fn csv_cell(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

pub fn default_path() -> Result<PathBuf> {
    let data_dir = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
    }
    .context("could not find the user data directory")?;
    Ok(data_dir.join("gologah").join("gologah.sqlite3"))
}

#[cfg(test)]
mod tests {
    use super::{BenchmarkBundle, ComponentScoreObservation, Sample, Storage};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_database() -> std::path::PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "gologah-storage-{}-{unique}.sqlite3",
            std::process::id()
        ))
    }

    #[test]
    fn creates_schema_and_reopens_existing_database() {
        let path = temp_database();
        {
            let storage = Storage::open(&path).unwrap();
            let version: i64 = storage
                .connection()
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            assert_eq!(version, 4);
            let tables: i64 = storage.connection().query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name IN ('monitor_samples', 'steam_cache', 'benchmark_observations', 'game_profiles')",
                [],
                |row| row.get(0),
            ).unwrap();
            assert_eq!(tables, 4);
        }
        let storage = Storage::open(&path).unwrap();
        let version: i64 = storage
            .connection()
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 4);
        drop(storage);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
    }

    #[test]
    fn rejects_newer_schema_versions() {
        let path = temp_database();
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection.pragma_update(None, "user_version", 99).unwrap();
        drop(connection);
        assert!(Storage::open(&path).is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn stores_sessions_samples_and_csv_rows() {
        let path = temp_database();
        let storage = Storage::open(&path).unwrap();
        let session_id = storage.start_monitor_session().unwrap();
        let sample = Sample {
            cpu_total: 37.5,
            cpu_max_core: 81.0,
            gpu_util: Some(92.0),
            vram_pct: Some(64.0),
            gpu_identity: Some("0000:01:00.0".into()),
            ram_pct: 51.0,
            swap_used_mb: 12.0,
            disk_busy_pct: None,
            disk_mb_s: 4.5,
            cpu_temp: Some(72.0),
        };
        storage.record_monitor_sample(session_id, &sample).unwrap();
        storage.stop_monitor_session(session_id).unwrap();

        let sessions = storage.monitor_sessions(10).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].sample_count, 1);
        assert!(sessions[0].ended_at.is_some());
        let samples = storage.monitor_samples(session_id).unwrap();
        assert_eq!(samples[0].gpu_identity.as_deref(), Some("0000:01:00.0"));
        assert_eq!(samples[0].gpu_util, Some(92.0));
        assert_eq!(samples[0].cpu_total, 37.5);
        let csv = storage.monitor_csv(session_id).unwrap();
        assert!(csv.starts_with("captured_at,gpu_identity,cpu_total,cpu_max_core"));
        assert!(csv.contains("0000:01:00.0"));

        storage.delete_monitor_session(session_id).unwrap();
        assert!(storage.monitor_sessions(10).unwrap().is_empty());
        drop(storage);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
    }

    #[test]
    fn stores_game_gpu_profile_selection() {
        let path = temp_database();
        let storage = Storage::open(&path).unwrap();
        assert_eq!(storage.game_gpu_identity("elden-ring").unwrap(), None);
        storage
            .save_game_gpu_identity("elden-ring", "ELDEN RING", Some("0000:01:00.0"))
            .unwrap();
        assert_eq!(
            storage.game_gpu_identity("elden-ring").unwrap().as_deref(),
            Some("0000:01:00.0")
        );
        storage
            .save_game_gpu_identity("elden-ring", "ELDEN RING", None)
            .unwrap();
        assert_eq!(storage.game_gpu_identity("elden-ring").unwrap(), None);
        drop(storage);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
    }

    #[test]
    fn deleting_app_history_clears_its_profile_and_benchmarks() {
        let path = temp_database();
        let storage = Storage::open(&path).unwrap();
        // The Games page saves the profile under the display name.
        storage
            .save_game_gpu_identity("ELDEN RING", "ELDEN RING", Some("0000:01:00.0"))
            .unwrap();
        // Imported benchmarks key observations by the normalized id.
        let mut observation = crate::benchmark::tests::observation();
        observation.game_id = "cyberpunk2077".into();
        observation.game_name = "Cyberpunk 2077".into();
        storage
            .import_benchmarks(&crate::benchmark::BenchmarkBundle {
                version: 1,
                observations: vec![observation],
                component_scores: vec![],
            })
            .unwrap();

        storage.delete_app_history("Cyberpunk 2077", None).unwrap();
        assert_eq!(
            storage.benchmark_observations().unwrap().len(),
            0,
            "benchmark observations must be removed"
        );
        // A profile saved for another game survives.
        storage
            .save_game_gpu_identity("ELDEN RING", "ELDEN RING", Some("0000:01:00.0"))
            .unwrap();
        storage.delete_app_history("Cyberpunk 2077", None).unwrap();
        assert_eq!(
            storage.game_gpu_identity("ELDEN RING").unwrap().as_deref(),
            Some("0000:01:00.0"),
            "another game's profile must survive"
        );
        storage.delete_app_history("ELDEN RING", None).unwrap();
        assert_eq!(storage.game_gpu_identity("ELDEN RING").unwrap(), None);
        drop(storage);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
    }

    #[test]
    fn retention_removes_only_completed_sessions() {
        let path = temp_database();
        let storage = Storage::open(&path).unwrap();
        let completed = storage.start_monitor_session().unwrap();
        storage.stop_monitor_session(completed).unwrap();
        let active = storage.start_monitor_session().unwrap();
        storage
            .connection()
            .execute(
                "UPDATE monitor_sessions SET started_at = '2000-01-01T00:00:00Z'",
                [],
            )
            .unwrap();

        assert_eq!(storage.prune_monitor_sessions(0).unwrap(), 0);
        assert_eq!(storage.prune_monitor_sessions(30).unwrap(), 1);
        let sessions = storage.monitor_sessions(10).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, active);
        drop(storage);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
    }

    #[test]
    fn sessions_left_open_are_closed_then_pruned() {
        let path = temp_database();
        let storage = Storage::open(&path).unwrap();
        let with_samples = storage.start_monitor_session().unwrap();
        storage
            .record_monitor_sample(with_samples, &Sample::default())
            .unwrap();
        let empty = storage.start_monitor_session().unwrap();
        let stopped = storage.start_monitor_session().unwrap();
        storage.stop_monitor_session(stopped).unwrap();

        assert_eq!(storage.close_orphaned_monitor_sessions().unwrap(), 2);
        let ends = |id: i64| -> (Option<String>, String, Option<String>) {
            storage
                .connection()
                .query_row(
                    "SELECT s.ended_at, s.started_at,
                            (SELECT max(captured_at) FROM monitor_samples WHERE session_id = s.id)
                     FROM monitor_sessions s WHERE s.id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap()
        };
        let (ended, _, last_sample) = ends(with_samples);
        assert_eq!(ended, last_sample, "should end at its last sample");
        let (ended, started, _) = ends(empty);
        assert_eq!(
            ended,
            Some(started),
            "no samples: should end where it started"
        );
        assert_eq!(storage.close_orphaned_monitor_sessions().unwrap(), 0);

        // Now retention treats them like any finished session.
        storage
            .connection()
            .execute(
                "UPDATE monitor_sessions SET started_at = '2000-01-01T00:00:00Z'",
                [],
            )
            .unwrap();
        assert_eq!(storage.prune_monitor_sessions(30).unwrap(), 3);
        drop(storage);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
    }

    #[test]
    fn steam_cache_round_trips_and_marks_old_records_stale() {
        let path = temp_database();
        let storage = Storage::open(&path).unwrap();
        let game = crate::steam::SteamGame {
            appid: 42,
            name: "Example Game".into(),
            header_image: None,
            game: crate::games::Game {
                name: "Example Game".into(),
                steam_appid: Some(42),
                storage_gb: 10.0,
                ssd: false,
                minimum: crate::games::ReqLevel {
                    cpu: vec![],
                    gpu: vec![],
                    ram_gb: 8.0,
                    vram_gb: 0.0,
                },
                recommended: None,
            },
            minimum: crate::steam::RawLevel::default(),
            recommended: None,
            unmatched: vec![],
        };
        storage.save_steam_game(&game).unwrap();
        let cached = storage.cached_steam_game(42).unwrap().unwrap();
        assert_eq!(cached.game.name, "Example Game");
        assert!(!cached.is_stale);
        storage
            .connection()
            .execute(
                "UPDATE steam_cache SET fetched_at = '2000-01-01T00:00:00Z' WHERE app_id = 42",
                [],
            )
            .unwrap();
        assert!(storage.cached_steam_game(42).unwrap().unwrap().is_stale);
        assert!(storage.cached_steam_game(99).unwrap().is_none());
        drop(storage);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
    }

    #[test]
    fn benchmark_import_is_deduplicated_and_exportable() {
        let path = temp_database();
        let storage = Storage::open(&path).unwrap();
        let observation = crate::benchmark::tests::observation();
        let score = ComponentScoreObservation {
            component: "GPU".into(),
            model: "rtx 3060".into(),
            benchmark_name: "Example suite".into(),
            score: 1234.0,
            unit: "points".into(),
            captured_at: "2026-11-20T12:00:00Z".into(),
            source_name: "Lab A".into(),
            source_url: None,
            notes: None,
        };
        let bundle = BenchmarkBundle {
            version: 1,
            observations: vec![observation.clone()],
            component_scores: vec![score.clone()],
        };
        assert_eq!(storage.import_benchmarks(&bundle).unwrap(), 2);
        assert_eq!(storage.import_benchmarks(&bundle).unwrap(), 0);
        assert_eq!(storage.benchmark_observations().unwrap().len(), 1);
        assert_eq!(
            storage.component_benchmark_scores().unwrap()[0].score,
            score.score
        );
        let exported = BenchmarkBundle::from_json(&storage.export_benchmarks().unwrap()).unwrap();
        assert_eq!(
            exported.observations[0].source_name,
            observation.source_name
        );
        assert_eq!(
            exported.component_scores[0].benchmark_name,
            score.benchmark_name
        );
        drop(storage);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
    }

    #[test]
    fn migrates_version_one_database_for_max_fps() {
        let path = temp_database();
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection.execute_batch(
            "CREATE TABLE benchmark_observations (fps_low REAL NOT NULL DEFAULT 0, fps_average REAL NOT NULL DEFAULT 0);
             PRAGMA user_version = 1;",
        ).unwrap();
        drop(connection);
        let storage = Storage::open(&path).unwrap();
        let version: i64 = storage
            .connection()
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        let max_column: i64 = storage.connection().query_row(
            "SELECT count(*) FROM pragma_table_info('benchmark_observations') WHERE name = 'fps_max'",
            [],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(version, 4);
        assert_eq!(max_column, 1);
        drop(storage);
        let _ = std::fs::remove_file(path);
    }
}
