// gologah-cli — terminal interface for the gologah core library.
//
// The desktop app is the primary interface; this CLI drives the same engine
// for headless machines, CI and scripting: scan hardware, run the live
// monitor while a game runs, check installed games, look up Steam
// requirements and write the HTML report.

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use gologah_core::analyze::{self, Analysis, Severity};
use gologah_core::games::{self, Evaluation, Status, installed::InstalledGame};
use gologah_core::hw::{self, SystemInfo};
use gologah_core::i18n::{self, Lang, t};
use gologah_core::monitor;
use gologah_core::report;
use gologah_core::steam;
use gologah_core::tf;
use gologah_core::ui::{self, bold, cyan, dim, gib, green, red, yellow};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "gologah-cli",
    version,
    about = "System bottleneck detector & game requirement checker"
)]
struct Cli {
    // Output language
    #[arg(long, value_enum, default_value = "fa", global = true)]
    lang: LangArg,
    // Disable colored output
    #[arg(long, global = true)]
    no_color: bool,
    // Override detected CPU model, e.g. "i5-12400"
    #[arg(long, global = true)]
    cpu: Option<String>,
    // Override detected GPU model, e.g. "RTX 3060"
    #[arg(long, global = true)]
    gpu: Option<String>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(ValueEnum, Clone, Copy)]
enum LangArg {
    Fa,
    En,
}

#[derive(Subcommand)]
enum Cmd {
    // Detect hardware and static bottlenecks (default)
    Scan {
        #[arg(long)]
        json: bool,
    },
    // Sample live load (run while playing) and diagnose the bottleneck
    Monitor {
        // Duration in seconds
        #[arg(short, long, default_value_t = 30)]
        duration: u64,
        // Sampling interval in milliseconds
        #[arg(short, long, default_value_t = 1000)]
        interval: u64,
        #[arg(long)]
        json: bool,
    },
    // Compare installed games (Steam/Epic/GOG) and the built-in database with this system
    Games {
        // Show every game in the database, not only installed ones
        #[arg(short, long)]
        all: bool,
        // Filter games by name
        #[arg(short, long)]
        search: Option<String>,
        // Extra game requirement database (JSON, same format as data/games.json)
        #[arg(long)]
        db: Option<PathBuf>,
        // Show the full requirement breakdown for each game
        #[arg(short, long)]
        verbose: bool,
        #[arg(long)]
        json: bool,
    },
    // Search the Steam store and check any game's requirements against this system
    Steam {
        // Game name to search for
        query: Option<String>,
        // Look up a Steam app id directly instead of searching
        #[arg(long)]
        appid: Option<u32>,
        // Which search result to check (1 = first)
        #[arg(short, long, default_value_t = 1)]
        pick: usize,
        #[arg(long)]
        json: bool,
    },
    // Write a full HTML report
    Report {
        #[arg(short, long, default_value = "gologah-report.html")]
        output: PathBuf,
        // Also run live monitoring for N seconds and include it
        #[arg(long)]
        monitor: Option<u64>,
        #[arg(long)]
        db: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    i18n::set_lang(match cli.lang {
        LangArg::Fa => Lang::Fa,
        LangArg::En => Lang::En,
    });
    ui::init_color(cli.no_color);
    let ov = hw::Overrides {
        cpu: cli.cpu.clone(),
        gpu: cli.gpu.clone(),
    };

    match cli.cmd.unwrap_or(Cmd::Scan { json: false }) {
        Cmd::Scan { json } => {
            let sys = hw::detect(&ov);
            let a = analyze::analyze(&sys);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "system": sys, "analysis": a })
                    )?
                );
            } else {
                print_system(&sys);
                print_analysis(&a);
                println!();
                println!(
                    "{}",
                    ui::dim(t(
                        "پیشنهاد: «gologah-cli monitor» را هنگام بازی اجرا کنید و «gologah-cli games» را برای بررسی بازی‌ها.",
                        "Tip: run `gologah-cli monitor` while playing, and `gologah-cli games` to check games."
                    ))
                );
            }
        }
        Cmd::Monitor {
            duration,
            interval,
            json,
        } => {
            if !json {
                println!(
                    "{}",
                    ui::bold(&tf!(
                        "پایش به مدت {} ثانیه… حالا بازی را اجرا کنید (Ctrl+C برای توقف).",
                        "Monitoring for {} s… start your game now (Ctrl+C to stop).",
                        duration
                    ))
                );
            }
            let sum = monitor::run(
                Duration::from_secs(duration),
                Duration::from_millis(interval.max(200)),
            );
            if json {
                println!("{}", serde_json::to_string_pretty(&sum)?);
            } else {
                print_monitor(&sum);
            }
        }
        Cmd::Games {
            all,
            search,
            db,
            verbose,
            json,
        } => {
            let sys = hw::detect(&ov);
            let list = games::load(db.as_deref())?;
            let installed = games::installed::discover();
            let (evals, unknown) = collect_games(
                &sys,
                &list,
                &installed,
                all || search.is_some(),
                search.as_deref(),
            );
            if json {
                let ev: Vec<_> = evals
                    .iter()
                    .map(|(e, i)| serde_json::json!({ "evaluation": e, "installed": i }))
                    .collect();
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "games": ev, "installed_without_data": unknown })
                    )?
                );
            } else {
                print_games(
                    &sys,
                    &evals,
                    &unknown,
                    installed.is_empty() && !all && search.is_none(),
                    verbose,
                );
            }
        }
        Cmd::Steam {
            query,
            appid,
            pick,
            json,
        } => {
            let id = match (appid, query) {
                (Some(id), _) => id,
                (None, Some(q)) => {
                    let hits = steam::search(&q)?;
                    if hits.is_empty() {
                        anyhow::bail!(tf!(
                            "چیزی برای «{}» در استیم پیدا نشد.",
                            "Nothing found on Steam for \"{}\".",
                            q
                        ));
                    }
                    if !json {
                        ui::heading(t("نتایج جستجو در استیم", "Steam search results"));
                        for (i, h) in hits.iter().enumerate().take(10) {
                            let mark = if i + 1 == pick {
                                ui::green("▶")
                            } else {
                                " ".into()
                            };
                            println!(
                                "  {mark} {:>2}. {} {}",
                                i + 1,
                                h.name,
                                ui::dim(&format!("(appid {})", h.id))
                            );
                        }
                    }
                    hits.get(pick.saturating_sub(1))
                        .ok_or_else(|| anyhow::anyhow!("--pick {pick} is out of range"))?
                        .id
                }
                (None, None) => anyhow::bail!(t(
                    "نام بازی یا --appid را بدهید.",
                    "Give a game name or --appid."
                )),
            };
            let sg = steam::details(id)?;
            let sys = hw::detect(&ov);
            let ev = games::evaluate(&sg.game, &sys);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "steam": sg, "evaluation": ev })
                    )?
                );
            } else {
                print_games(&sys, &[(ev, None)], &[], false, true);
                if !sg.unmatched.is_empty() {
                    println!();
                    println!(
                        "  {}",
                        ui::yellow(t(
                            "این قطعه‌ها در پایگاه‌داده نیستند (آن بخش «نامشخص» است):",
                            "These parts are not in the database (that part shows as Unknown):"
                        ))
                    );
                    for u in &sg.unmatched {
                        println!("    • {u}");
                    }
                }
            }
        }
        Cmd::Report {
            output,
            monitor: mon,
            db,
        } => {
            let sys = hw::detect(&ov);
            let a = analyze::analyze(&sys);
            let list = games::load(db.as_deref())?;
            let installed = games::installed::discover();
            let (evals, unknown) = collect_games(&sys, &list, &installed, true, None);
            let summary = mon.map(|d| {
                println!(
                    "{}",
                    tf!("پایش زنده به مدت {} ثانیه…", "Live monitoring for {} s…", d)
                );
                monitor::run(Duration::from_secs(d), Duration::from_secs(1))
            });
            let html = report::render(&report::ReportInput {
                sys: &sys,
                analysis: &a,
                evaluations: &evals,
                unknown_installed: &unknown,
                monitor: summary.as_ref(),
                monitor_samples: &[],
            });
            std::fs::write(&output, html)?;
            println!(
                "{} {}",
                ui::green("✓"),
                tf!("گزارش ذخیره شد: {}", "Report written: {}", output.display())
            );
        }
    }
    Ok(())
}

// Evaluate installed games (and optionally the whole DB). Installed games
// come first; returns installed titles that have no requirement data too
fn collect_games<'a>(
    sys: &SystemInfo,
    list: &[games::Game],
    installed: &'a [InstalledGame],
    include_db: bool,
    search: Option<&str>,
) -> (
    Vec<(Evaluation, Option<&'a InstalledGame>)>,
    Vec<&'a InstalledGame>,
) {
    let q = search.map(games::norm);
    let matches_q = |name: &str| {
        q.as_ref()
            .is_none_or(|q| games::norm(name).contains(q.as_str()))
    };
    let mut evals = Vec::new();
    let mut unknown = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for ig in installed.iter().filter(|g| matches_q(&g.name)) {
        match games::find(list, ig.steam_appid, &ig.name) {
            Some(g) if seen.insert(g.name.clone()) => {
                evals.push((games::evaluate(g, sys), Some(ig)))
            }
            Some(_) => {}
            None => unknown.push(ig),
        }
    }
    if include_db {
        for g in list
            .iter()
            .filter(|g| matches_q(&g.name) && !seen.contains(&g.name))
        {
            evals.push((games::evaluate(g, sys), None));
        }
    }
    (evals, unknown)
}

fn sev_icon(s: Severity) -> String {
    match s {
        Severity::Critical => red("✖"),
        Severity::Warn => yellow("▲"),
        Severity::Info => cyan("ℹ"),
        Severity::Ok => green("✔"),
    }
}

fn status_text(s: Status) -> String {
    let l = s.label();
    match s {
        Status::BelowMinimum => red(l),
        Status::Minimum => yellow(l),
        Status::Recommended | Status::Exceeds => green(l),
        Status::Unknown => dim(l),
    }
}

fn print_system(s: &SystemInfo) {
    ui::heading(t("مشخصات سیستم", "System"));
    let row = |k: &str, v: String| println!("  {:<14} {}", dim(k), v);
    row(t("سیستم‌عامل", "OS"), s.os.clone());
    let cpu_note = match &s.cpu.matched {
        Some(m) => dim(&format!("[{m} · {}]", s.cpu.score)),
        None => yellow(&format!("[{} {}]", t("تخمینی", "estimated"), s.cpu.score)),
    };
    row(
        t("پردازنده", "CPU"),
        format!(
            "{} · {}C/{}T · {:.1} GHz {}",
            s.cpu.brand, s.cpu.physical_cores, s.cpu.logical_cores, s.cpu.max_ghz, cpu_note
        ),
    );
    if s.gpus.is_empty() {
        row(
            t("کارت گرافیک", "GPU"),
            red(t("شناسایی نشد", "not detected")),
        );
    }
    for g in &s.gpus {
        let vram = g
            .vram_bytes
            .map(|v| format!(" · {:.0} GB VRAM", gib(v)))
            .unwrap_or_default();
        let note = match (&g.matched, g.score) {
            (Some(m), Some(sc)) => dim(&format!("[{m} · {sc}]")),
            _ => yellow(&format!("[{}]", t("ناشناخته", "unknown"))),
        };
        let kind = if g.integrated {
            dim(t(" (مجتمع)", " (integrated)"))
        } else {
            String::new()
        };
        row(
            t("کارت گرافیک", "GPU"),
            format!("{}{}{} {}", g.name, kind, vram, note),
        );
    }
    row(
        t("رم", "RAM"),
        format!("{:.1} GB  ·  Swap {:.1} GB", s.ram_gb(), gib(s.swap_bytes)),
    );
    for d in &s.disks {
        let kind = match d.kind.as_str() {
            "HDD" => yellow("HDD"),
            "SSD" => green("SSD"),
            _ => dim("?"),
        };
        row(
            t("دیسک", "Disk"),
            format!(
                "{} {} · {:.0}/{:.0} GB {}",
                i18n::ltr(&d.mount),
                kind,
                gib(d.available_bytes),
                gib(d.total_bytes),
                t("خالی", "free")
            ),
        );
    }
    if s.laptop {
        row(t("فرم فاکتور", "Form factor"), t("لپ‌تاپ", "Laptop").into());
    }
}

fn print_analysis(a: &Analysis) {
    ui::heading(t("تحلیل گلوگاه", "Bottleneck analysis"));
    let gi = a
        .gpu_index
        .map(|g| format!("{g:.0}"))
        .unwrap_or_else(|| "?".into());
    println!(
        "  {} CPU {} {:.0}/100   GPU {} {}/100",
        dim(t("شاخص نسبی:", "Relative index:")),
        ui::bar(a.cpu_index, 10),
        a.cpu_index,
        ui::bar(a.gpu_index.unwrap_or(0.0), 10),
        gi
    );
    println!(
        "  {} {}",
        dim(t(
            "کیفیت مورد انتظار بازی‌های جدید در 1080p:",
            "Expected preset for new games at 1080p:"
        )),
        bold(&a.tier)
    );
    println!();
    for f in &a.findings {
        println!(
            "  {} {} {}",
            sev_icon(f.severity),
            bold(&format!("[{}]", f.component.label())),
            f.title
        );
        if !f.advice.is_empty() {
            println!("     {} {}", dim("→"), dim(&f.advice));
        }
    }
}

fn print_monitor(m: &monitor::Summary) {
    ui::heading(t("نتیجه پایش", "Monitoring result"));
    let pct = |v: Option<f32>| {
        v.map(|x| format!("{x:.0}%"))
            .unwrap_or_else(|| "n/a".into())
    };
    println!("  {:<22} {:>8} {:>8}", "", t("میانگین", "avg"), "p95");
    println!(
        "  {:<22} {:>8} {:>8}",
        "CPU",
        pct(Some(m.avg.cpu_total)),
        pct(Some(m.p95.cpu_total))
    );
    println!(
        "  {:<22} {:>8} {:>8}",
        t("بیشترین هسته CPU", "CPU busiest core"),
        pct(Some(m.avg.cpu_max_core)),
        pct(Some(m.p95.cpu_max_core))
    );
    println!(
        "  {:<22} {:>8} {:>8}",
        "GPU",
        pct(m.avg.gpu_util),
        pct(m.p95.gpu_util)
    );
    println!(
        "  {:<22} {:>8} {:>8}",
        "VRAM",
        pct(m.avg.vram_pct),
        pct(m.p95.vram_pct)
    );
    println!(
        "  {:<22} {:>8} {:>8}",
        t("رم", "RAM"),
        pct(Some(m.avg.ram_pct)),
        pct(Some(m.p95.ram_pct))
    );
    println!(
        "  {:<22} {:>8} {:>8}",
        t("مشغولی دیسک", "Disk busy"),
        pct(m.avg.disk_busy_pct),
        pct(m.p95.disk_busy_pct)
    );
    if let Some(tmp) = m.p95.cpu_temp {
        println!(
            "  {:<22} {:>8} {:>7.0}°",
            t("دمای CPU", "CPU temp"),
            "",
            tmp
        );
    }
    if let Some(tmp) = m.p95.gpu_temp {
        println!(
            "  {:<22} {:>8} {:>7.0}°",
            t("دمای GPU", "GPU temp"),
            "",
            tmp
        );
    }
    if let Some(w) = m.avg.gpu_power_w {
        println!("  {:<22} {:>7.1}W", t("مصرف کارت گرافیک", "GPU power"), w);
    }
    if let Some(c) = m.avg.gpu_clock_mhz {
        println!(
            "  {:<22} {:>6.0} MHz",
            t("فرکانس هسته GPU", "GPU core clock"),
            c
        );
    }
    println!();
    for d in &m.diagnoses {
        let conf = if d.confidence > 0 {
            dim(&format!(" ({}%)", d.confidence))
        } else {
            String::new()
        };
        println!(
            "  {} {}{} {}",
            sev_icon(d.severity),
            bold(&format!("[{}]", d.component.label())),
            conf,
            d.title
        );
        println!("     {} {}", dim("→"), dim(&d.advice));
    }
}

fn print_games(
    sys: &SystemInfo,
    evals: &[(Evaluation, Option<&InstalledGame>)],
    unknown: &[&InstalledGame],
    none_installed: bool,
    verbose: bool,
) {
    ui::heading(t("بازی‌ها و محدودیت‌های سیستم", "Games & system limits"));
    let gpu = sys.primary_gpu().map(|g| g.name.as_str()).unwrap_or("?");
    println!(
        "  {} {} · {} · {:.0} GB RAM",
        dim(t("سیستم:", "System:")),
        sys.cpu.brand,
        gpu,
        sys.ram_gb()
    );
    if none_installed {
        println!(
            "  {}",
            yellow(t(
                "هیچ بازی نصب‌شده‌ای در Steam/Epic پیدا نشد. برای دیدن همه بازی‌های پایگاه‌داده از --all استفاده کنید.",
                "No installed Steam/Epic games found. Use --all to see every game in the database."
            ))
        );
    }
    for (e, inst) in evals {
        println!();
        let installed = inst
            .map(|i| dim(&format!(" ✓ {} · {:.0} GB", i.source, gib(i.size_bytes))))
            .unwrap_or_default();
        println!("  {}{}", bold(&e.game), installed);
        let lim = e.limiting.map(|l| l.label()).unwrap_or("—");
        println!(
            "    {} {}   {} {}   {} {}",
            dim(t("وضعیت:", "Verdict:")),
            status_text(e.verdict),
            dim(t("کیفیت:", "Preset:")),
            e.preset,
            dim(t("محدودکننده:", "Limited by:")),
            yellow(lim)
        );
        let compact: Vec<String> = e
            .checks
            .iter()
            .map(|c| format!("{} {}", c.component.label(), status_text(c.status)))
            .collect();
        println!("    {}", compact.join(dim("  │  ").as_str()));
        if verbose {
            for c in &e.checks {
                println!(
                    "      {:<14} {} {}  {} {}  {} {}",
                    c.component.label(),
                    dim(t("دارید:", "have:")),
                    c.have,
                    dim(t("حداقل:", "min:")),
                    c.need_min,
                    dim(t("پیشنهادی:", "rec:")),
                    c.need_rec
                );
            }
        }
        for n in &e.notes {
            println!("    {} {}", dim("·"), dim(n));
        }
    }
    if !unknown.is_empty() {
        println!();
        println!(
            "  {}",
            dim(t(
                "بازی‌های نصب‌شده بدون اطلاعات سیستم مورد نیاز (با --db اضافه کنید):",
                "Installed games without requirement data (add them with --db):"
            ))
        );
        for g in unknown {
            println!("    • {} {}", g.name, dim(&format!("({})", g.source)));
        }
    }
}
