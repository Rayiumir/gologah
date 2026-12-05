// Static bottleneck analysis: what will hold this machine back, based on
// its parts alone (no load needed).

use crate::db::{CPU_REF, GPU_REF};
use crate::hw::SystemInfo;
use crate::i18n::{t, ts};
use crate::tf;
use serde::Serialize;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Ok,
    Info,
    Warn,
    Critical,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Component {
    Cpu,
    Gpu,
    Ram,
    Vram,
    Storage,
    Balance,
}

impl Component {
    pub fn label(self) -> &'static str {
        match self {
            Component::Cpu => t("پردازنده", "CPU"),
            Component::Gpu => t("کارت گرافیک", "GPU"),
            Component::Ram => t("رم", "RAM"),
            Component::Vram => t("حافظه گرافیک", "VRAM"),
            Component::Storage => t("ذخیره‌سازی", "Storage"),
            Component::Balance => t("توازن CPU/GPU", "CPU/GPU balance"),
        }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Finding {
    pub severity: Severity,
    pub component: Component,
    pub title: String,
    pub advice: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Analysis {
    /// CPU and GPU on a common 0–100 scale (100 ≈ Ryzen 7 9800X3D / RTX 4090).
    pub cpu_index: f32,
    pub gpu_index: Option<f32>,
    /// Expected graphics preset for modern AAA games at 1080p.
    pub tier: String,
    pub findings: Vec<Finding>,
}

fn f(severity: Severity, component: Component, title: String, advice: String) -> Finding {
    Finding {
        severity,
        component,
        title,
        advice,
    }
}

pub fn analyze(s: &SystemInfo) -> Analysis {
    use Component::*;
    use Severity::*;
    let mut out = Vec::new();

    let cpu_index = s.cpu.score as f32 / CPU_REF * 100.0;
    let gpu = s.primary_gpu();
    let gpu_index = gpu
        .and_then(|g| g.score)
        .map(|v| v as f32 / GPU_REF * 100.0);

    if s.cpu.matched.is_none() {
        out.push(f(
            Info,
            Cpu,
            tf!("مدل پردازنده «{}» در پایگاه‌داده نیست؛ امتیاز آن از روی فرکانس و تعداد هسته تخمین زده شد.",
                "CPU \"{}\" is not in the database; its score was estimated from clock speed and core count.", s.cpu.brand),
            ts("برای دقت بیشتر با --cpu \"i5-12400\" مدل را مشخص کنید.".into(), "Use --cpu \"i5-12400\" to set the model explicitly.".into()),
        ));
    }

    // CPU/GPU balance
    match (gpu, gpu_index) {
        (None, _) => out.push(f(
            Warn,
            Gpu,
            t("هیچ کارت گرافیکی شناسایی نشد.", "No GPU was detected.").into(),
            t(
                "درایور گرافیک را نصب کنید یا با --gpu \"RTX 3060\" مدل را مشخص کنید.",
                "Install the graphics driver or pass --gpu \"RTX 3060\".",
            )
            .into(),
        )),
        (Some(g), None) => out.push(f(
            Warn,
            Gpu,
            tf!(
                "مدل کارت گرافیک «{}» در پایگاه‌داده نیست؛ مقایسه با بازی‌ها ممکن نیست.",
                "GPU \"{}\" is not in the database; game comparisons are unavailable.",
                g.name
            ),
            t(
                "با --gpu \"RTX 3060\" نام دقیق را بدهید.",
                "Pass the exact model with --gpu \"RTX 3060\".",
            )
            .into(),
        )),
        (Some(_), Some(gi)) => {
            let ratio = gi / cpu_index.max(1.0);
            if ratio > 1.6 {
                out.push(f(
                    if ratio > 2.2 { Critical } else { Warn },
                    Balance,
                    tf!("پردازنده گلوگاه کارت گرافیک است (نسبت GPU به CPU ≈ {:.1}). در رزولوشن 1080p بخشی از توان گرافیک هدر می‌رود.",
                        "The CPU bottlenecks the GPU (GPU/CPU ratio ≈ {:.1}). At 1080p part of the GPU's power is wasted.", ratio),
                    t("رزولوشن یا تنظیمات گرافیکی را بالا ببرید (1440p/4K) تا بار به GPU منتقل شود، یا پردازنده را ارتقا دهید.",
                      "Raise resolution/graphics settings (1440p/4K) to shift load to the GPU, or upgrade the CPU.").into(),
                ));
            } else if ratio < 0.45 {
                out.push(f(
                    if ratio < 0.3 { Critical } else { Warn },
                    Balance,
                    tf!("کارت گرافیک حلقه ضعیف سیستم است (نسبت GPU به CPU ≈ {:.2}). پردازنده خیلی قوی‌تر از گرافیک است.",
                        "The GPU is the weak link (GPU/CPU ratio ≈ {:.2}). The CPU is far stronger than the graphics card.", ratio),
                    t("ارتقای کارت گرافیک بیشترین تأثیر را روی FPS دارد. تا آن موقع از DLSS/FSR و تنظیمات پایین‌تر استفاده کنید.",
                      "A GPU upgrade gives the biggest FPS gain. Until then use DLSS/FSR and lower settings.").into(),
                ));
            } else {
                out.push(f(
                    Ok,
                    Balance,
                    tf!(
                        "پردازنده و کارت گرافیک هم‌تراز هستند (نسبت ≈ {:.2}).",
                        "CPU and GPU are well matched (ratio ≈ {:.2}).",
                        ratio
                    ),
                    String::new(),
                ));
            }
        }
    }

    if let Some(g) = gpu
        && g.integrated
        && s.gpus.iter().all(|x| x.integrated)
    {
        out.push(f(
                Critical,
                Gpu,
                tf!("فقط گرافیک مجتمع ({}) وجود دارد؛ بازی‌های سنگین روی این سیستم اجرا نمی‌شوند یا بسیار کند هستند.",
                    "Only integrated graphics ({}) present; demanding games will not run or will run very poorly.", g.name),
                t("برای بازی، کارت گرافیک مجزا لازم است.", "A discrete graphics card is required for gaming.").into(),
            ));
    }

    // VRAM
    if let Some(vram) = gpu.and_then(|g| if g.integrated { None } else { g.vram_bytes }) {
        let gb = crate::hw::gib(vram);
        let (sev, title) = if gb < 3.5 {
            (
                Critical,
                tf!(
                    "حافظه گرافیک {:.0} گیگابایت است؛ بسیاری از بازی‌های جدید حداقل ۶ گیگ می‌خواهند.",
                    "Only {:.0} GB VRAM; many new games require at least 6 GB.",
                    gb
                ),
            )
        } else if gb < 5.5 {
            (
                Warn,
                tf!(
                    "حافظه گرافیک {:.0} گیگابایت است؛ در بازی‌های جدید کیفیت بافت‌ها را باید پایین آورد.",
                    "{:.0} GB VRAM; texture quality must be lowered in new games.",
                    gb
                ),
            )
        } else if gb < 7.5 {
            (
                Info,
                tf!(
                    "حافظه گرافیک {:.0} گیگابایت است؛ برای 1080p کافی است اما بافت‌های Ultra ممکن است لگ ایجاد کنند.",
                    "{:.0} GB VRAM; fine for 1080p but Ultra textures may stutter.",
                    gb
                ),
            )
        } else {
            (
                Ok,
                tf!(
                    "حافظه گرافیک {:.0} گیگابایت — کافی.",
                    "{:.0} GB VRAM — sufficient.",
                    gb
                ),
            )
        };
        out.push(f(
            sev,
            Vram,
            title,
            if sev >= Warn {
                t(
                    "کیفیت Textures را یک یا دو پله پایین بیاورید.",
                    "Drop Texture quality by one or two steps.",
                )
                .into()
            } else {
                String::new()
            },
        ));
    }

    // CPU cores
    let cores = s.cpu.physical_cores;
    if cores < 4 {
        out.push(f(
            Critical,
            Cpu,
            tf!(
                "پردازنده فقط {} هسته فیزیکی دارد.",
                "The CPU has only {} physical cores.",
                cores
            ),
            t(
                "بازی‌های امروزی حداقل ۴ و ترجیحاً ۶ هسته می‌خواهند.",
                "Modern games need at least 4, ideally 6 cores.",
            )
            .into(),
        ));
    } else if cores < 6 {
        out.push(f(
            Warn,
            Cpu,
            tf!(
                "پردازنده {} هسته فیزیکی دارد؛ در بازی‌های جهان‌باز ممکن است افت فریم و لگ ببینید.",
                "{} physical cores; open-world games may stutter.",
                cores
            ),
            t(
                "برنامه‌های پس‌زمینه (مرورگر، دیسکورد) را هنگام بازی ببندید.",
                "Close background apps (browser, Discord) while gaming.",
            )
            .into(),
        ));
    }

    // RAM
    let ram = s.ram_gb();
    let ram_r = ram.round();
    if ram < 7.5 {
        out.push(f(
            Critical,
            Ram,
            tf!(
                "رم سیستم {} گیگابایت است؛ زیر حداقل اکثر بازی‌ها.",
                "{} GB RAM; below most games' minimum.",
                ram_r
            ),
            t(
                "حداقل به ۱۶ گیگابایت (دوکاناله) ارتقا دهید.",
                "Upgrade to at least 16 GB (dual channel).",
            )
            .into(),
        ));
    } else if ram < 15.0 {
        out.push(f(
            Warn,
            Ram,
            tf!(
                "رم سیستم {} گیگابایت است؛ بازی‌های جدید ۱۶ گیگ پیشنهاد می‌کنند.",
                "{} GB RAM; new games recommend 16 GB.",
                ram_r
            ),
            t(
                "ارتقا به ۱۶ گیگابایت دوکاناله لگ‌ها را کم می‌کند.",
                "Upgrading to 16 GB dual-channel reduces stutter.",
            )
            .into(),
        ));
    } else {
        out.push(f(
            Ok,
            Ram,
            tf!(
                "رم سیستم {} گیگابایت — کافی.",
                "{} GB RAM — sufficient.",
                ram_r
            ),
            String::new(),
        ));
    }
    if s.swap_bytes == 0 && ram < 15.0 {
        out.push(f(
            Warn,
            Ram,
            t(
                "حافظه مجازی (Swap/Pagefile) غیرفعال است.",
                "Swap/pagefile is disabled.",
            )
            .into(),
            t(
                "با رم کم، نبودِ حافظه مجازی باعث کرش بازی می‌شود؛ آن را فعال کنید.",
                "With little RAM this causes crashes; enable it.",
            )
            .into(),
        ));
    }

    // Storage
    for d in &s.disks {
        if d.kind == "HDD" {
            out.push(f(
                if d.is_system { Warn } else { Info },
                Storage,
                tf!(
                    "درایو {} هارد مکانیکی (HDD) است.",
                    "Drive {} is a mechanical hard disk (HDD).",
                    crate::i18n::ltr(&d.mount)
                ),
                t(
                    "بازی‌ها روی HDD زمان لود طولانی و استاتر دارند؛ بازی‌ها را روی SSD نصب کنید.",
                    "Games on an HDD load slowly and stutter; install them on an SSD.",
                )
                .into(),
            ));
        }
        let free_pct = d.available_bytes as f64 / d.total_bytes.max(1) as f64 * 100.0;
        if free_pct < 10.0 {
            out.push(f(
                if free_pct < 5.0 { Critical } else { Warn },
                Storage,
                tf!(
                    "فضای خالی درایو {} فقط {:.0}٪ است.",
                    "Drive {} has only {:.0}% free space.",
                    crate::i18n::ltr(&d.mount),
                    free_pct
                ),
                t(
                    "دیسک پر سرعت نوشتن را کم می‌کند و جایی برای آپدیت بازی‌ها نمی‌گذارد.",
                    "A full disk slows writes and leaves no room for game updates.",
                )
                .into(),
            ));
        }
    }

    out.sort_by_key(|x| std::cmp::Reverse(x.severity));
    Analysis {
        cpu_index,
        gpu_index,
        tier: tier_name(gpu_index, cpu_index).into(),
        findings: out,
    }
}

// Expected preset for current AAA games at 1080p, limited by the weaker of
// CPU and GPU.
fn tier_name(gpu_index: Option<f32>, cpu_index: f32) -> &'static str {
    let Some(gi) = gpu_index else {
        return t("نامشخص", "Unknown");
    };
    let eff = gi.min(cpu_index * 1.1);
    if eff < 8.0 {
        t("خیلی ضعیف (فقط بازی‌های سبک)", "Very low (light games only)")
    } else if eff < 18.0 {
        t("پایین (Low)", "Low")
    } else if eff < 32.0 {
        t("متوسط (Medium)", "Medium")
    } else if eff < 55.0 {
        t("بالا (High)", "High")
    } else {
        t("خیلی بالا (Ultra)", "Ultra")
    }
}
