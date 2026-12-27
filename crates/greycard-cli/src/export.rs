//! `greycard export`: frames written as the editor writes them, each
//! under its sidecar's edit, through the engine's export with no
//! window (`greycard_engine::headless`), the sheet and the presets
//! read from the editor's settings.

use std::path::PathBuf;

use anyhow::Result;
use clap::Args;
use greycard_core::output::OnExists;
use greycard_edit::{DisplayCurve, preset};
use greycard_engine::headless::{Overrides, Request, plan, run};
use greycard_engine::settings::Shared;

#[derive(Args)]
pub(crate) struct ExportArgs {
    /// The frames, then where they go. The frames: a raw, JPEG, PNG or
    /// TIFF, several, or a folder of them; a folder alone exports the
    /// frame last open in it (else its first), with --also the rows
    /// named, with --all every frame. Where they go: the file to
    /// write, or the folder a set goes into (one that is there, or a
    /// path ending in a separator)
    #[arg(required = true, value_name = "PATH")]
    paths: Vec<PathBuf>,
    /// Every frame of the folder named, in its order (with several
    /// paths, every frame of each folder among them)
    #[arg(long, conflicts_with = "also")]
    all: bool,
    /// With a folder: these rows of it as well (from 0, comma-separated)
    #[arg(long, value_name = "ROWS", value_delimiter = ',')]
    also: Vec<usize>,
    /// Lay this develop preset (by name, or a preset file's path) over
    /// the frame's edit first, as a step in its history
    #[arg(long, value_name = "NAME")]
    preset: Option<String>,
    /// Fill the export sheet from this export preset, by name; the
    /// output's extension still names the format
    #[arg(long, value_name = "NAME")]
    export_preset: Option<String>,
    /// The long edge in pixels, over the sheet's size; never enlarges
    #[arg(long, value_name = "PX")]
    long_edge: Option<u32>,
    /// What a file there already gets: increment, overwrite,
    /// overwrite-if-changed, or skip; without it, the sheet's choice
    #[arg(long, value_name = "WHAT", value_parser = crate::common::export_on_exists_named)]
    on_exists: Option<OnExists>,
    /// Export this version of each frame, by its name, rather than the
    /// file's own edit
    #[arg(long, value_name = "NAME")]
    version_name: Option<String>,
    /// Exposure in stops, over the edit's, for this run alone; 0
    /// resets it
    #[arg(long, value_name = "EV", allow_negative_numbers = true)]
    exposure: Option<f32>,
    /// White balance at this temperature, over the edit's, for this
    /// run alone
    #[arg(long, value_name = "K")]
    develop_temperature: Option<f32>,
    /// AgX as the display curve, over the edit's, for this run alone
    #[arg(long)]
    agx: bool,
    /// Neither read nor write sidecars
    #[arg(long)]
    no_sidecars: bool,
    /// Write sidecars under a hidden `.greycard` folder rather than
    /// beside the frame, over the editor's setting
    #[arg(long)]
    sidecar_folder: bool,
    /// Write an `.xmp` with each sidecar, over the editor's setting
    #[arg(long)]
    xmp_sidecars: bool,
    /// The author each file names, over the editor's setting and the
    /// camera's
    #[arg(long, value_name = "NAME")]
    author: Option<String>,
    /// The copyright notice each file carries, over the editor's
    /// setting and the camera's
    #[arg(long, value_name = "TEXT")]
    copyright: Option<String>,
    /// Develop on the CPU alone, without the GPU the editor would use:
    /// the same pixels on every machine
    #[arg(long)]
    cpu: bool,
    /// JPEG XL lossy quality, 1..100 (not a file size percentage)
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=100))]
    jxl_quality: Option<u8>,
    /// Maximum complete JPEG XL file size in decimal MB (0.1..1000).
    #[arg(long = "jxl-max-mb", value_name = "MB", value_parser = parse_jxl_mb,
          conflicts_with_all = ["jxl_quality", "jxl_lossless"])]
    jxl_max_bytes: Option<u64>,
    /// JPEG XL effort, 1..9; independent of quality
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=9))]
    jxl_effort: Option<u8>,
    /// Encode JPEG XL losslessly (quality 100 alone is not this switch)
    #[arg(long, conflicts_with = "jxl_lossy")]
    jxl_lossless: bool,
    /// Use lossy JPEG XL even if the remembered sheet used lossless
    #[arg(long)]
    jxl_lossy: bool,
    /// JPEG XL sample depth, 8 or 16
    #[arg(long, value_parser = ["8", "16"])]
    jxl_bits: Option<String>,
    /// Omit EXIF from JPEG XL
    #[arg(long)]
    jxl_no_exif: bool,
    /// Omit XMP from JPEG XL
    #[arg(long)]
    jxl_no_xmp: bool,
    /// Omit the embedded ICC profile from JPEG XL
    #[arg(long)]
    jxl_no_icc: bool,
}

/// Parse decimal MB without allowing nonfinite, zero or unbounded values.
fn parse_jxl_mb(text: &str) -> std::result::Result<u64, String> {
    let mb: f64 = text.replace(',', ".").parse().map_err(|_| "invalid size in MB".to_string())?;
    if !(0.1..=1000.0).contains(&mb) {
        return Err("JPEG XL maximum size must be 0.1..1000 MB".to_string());
    }
    Ok((mb * 1_000_000.0).round() as u64)
}

impl ExportArgs {
    /// What the engine is asked to write.
    fn request(mut self) -> Result<Request> {
        anyhow::ensure!(
            self.paths.len() >= 2,
            "give the frames, then the file or folder they go to"
        );
        let target = self.paths.pop().expect("two paths at least");
        Ok(Request {
            paths: self.paths,
            target,
            also: self.also,
            all: self.all,
            preset: self.preset,
            export_preset: self.export_preset,
            long_edge: self.long_edge,
            on_exists: self.on_exists,
            version_name: self.version_name,
            overrides: Overrides {
                temperature: self.develop_temperature,
                exposure: self.exposure,
                display_curve: self.agx.then_some(DisplayCurve::Agx),
            },
            no_sidecars: self.no_sidecars,
            sidecar_folder: self.sidecar_folder,
            xmp_sidecars: self.xmp_sidecars,
            author: self.author,
            copyright: self.copyright,
            jxl_quality: self.jxl_quality,
            jxl_max_bytes: self.jxl_max_bytes,
            jxl_effort: self.jxl_effort,
            jxl_lossless: if self.jxl_lossless {
                Some(true)
            } else if self.jxl_lossy {
                Some(false)
            } else {
                None
            },
            jxl_bits: self.jxl_bits.map(|v| if v == "8" { 8 } else { 16 }),
            jxl_no_exif: self.jxl_no_exif,
            jxl_no_xmp: self.jxl_no_xmp,
            jxl_no_icc: self.jxl_no_icc,
        })
    }
}

/// The export, to its exit code: 0 for every frame written as its edit
/// asks, 2 for every frame written but some without something the edit
/// names that this machine has not got, an error (1) for a frame not
/// written or a run that could not begin.
pub(crate) fn export(args: ExportArgs) -> Result<u8> {
    let presets = preset::Store::user();
    let cpu = args.cpu;
    let plan = plan(
        &args.request()?,
        &Shared::load(),
        presets.as_ref(),
        greycard_library::Library::user_path(),
    )?;
    let finished = run(plan, lent(cpu));
    // The line a script wants, whichever way it went.
    eprintln!("{}", finished.line);
    Ok(finished.code())
}

/// The context the run's device stages go on: none under
/// `--cpu`, else one of our own where the machine has a GPU, a
/// software adapter taken only when asked for by hand, as the editor
/// takes one.
pub(crate) fn lent(cpu: bool) -> greycard_engine::headless::Lent {
    if cpu {
        return Err("--cpu".into());
    }
    let asked = greycard_gpu::asked_by_hand(|name| std::env::var_os(name));
    greycard_gpu::Context::for_export(asked).map_err(|d| d.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Line {
        #[command(flatten)]
        args: ExportArgs,
    }

    fn request(args: &[&str]) -> Request {
        let mut all = vec!["export"];
        all.extend_from_slice(args);
        Line::try_parse_from(all).unwrap().args.request().unwrap()
    }

    /// `--exposure` given is the override, 0 and below included, as
    /// the editor's `--export` reads it; absent, the edit's own.
    #[test]
    fn a_given_exposure_is_the_override_and_zero_resets_it() {
        let ev = |args: &[&str]| request(args).overrides.exposure;
        assert_eq!(ev(&["a.CR3", "out.jpg"]), None);
        assert_eq!(ev(&["a.CR3", "out.jpg", "--exposure", "0"]), Some(0.0));
        assert_eq!(ev(&["a.CR3", "--exposure", "-1", "out.jpg"]), Some(-1.0));
        let req = request(&["a.CR3", "b.CR3", "out/"]);
        assert_eq!(req.paths, [PathBuf::from("a.CR3"), PathBuf::from("b.CR3")]);
        assert_eq!(req.target, PathBuf::from("out/"));
        let cpu = |args: &[&str]| {
            let mut all = vec!["export"];
            all.extend_from_slice(args);
            Line::try_parse_from(all).unwrap().args.cpu
        };
        assert!(!cpu(&["a.CR3", "out.jpg"]));
        assert!(cpu(&["a.CR3", "out.jpg", "--cpu"]));
        assert!(
            Line::try_parse_from(["export", "a.CR3"])
                .unwrap()
                .args
                .request()
                .is_err()
        );
    }

    /// `--author` and `--copyright` reach the request as given, a blank
    /// one too; absent, none, and the settings' stand.
    #[test]
    fn the_author_and_copyright_flags_reach_the_request() {
        let req = request(&["a.CR3", "out.jpg"]);
        assert_eq!((req.author, req.copyright), (None, None));
        let req = request(&[
            "a.CR3",
            "out.jpg",
            "--author",
            "Zoë Ångström",
            "--copyright=",
        ]);
        assert_eq!(req.author.as_deref(), Some("Zoë Ångström"));
        assert_eq!(req.copyright.as_deref(), Some(""));
    }

    #[test]
    fn overwrite_if_changed_is_accepted_by_export_and_refused_by_other_commands() {
        let req = request(&["a.CR3", "out.jpg", "--on-exists", "overwrite-if-changed"]);
        assert_eq!(req.on_exists, Some(OnExists::OverwriteIfChanged));
        assert!(crate::common::on_exists_named("overwrite-if-changed").is_err());
        assert!(crate::common::on_exists_named("overwrite if changed").is_err());
        assert_eq!(
            crate::common::on_exists_named("overwrite").ok(),
            Some(OnExists::Overwrite)
        );
    }
}

#[cfg(test)]
mod jxl_tests {
    use super::*;
    use clap::Parser;
    #[derive(Parser)]
    struct Line {
        #[command(flatten)]
        args: ExportArgs,
    }
    #[test]
    fn jxl_flags_are_bounded_and_lossless_is_explicit() {
        let line = Line::try_parse_from([
            "export",
            "in.png",
            "out.jxl",
            "--jxl-quality",
            "99",
            "--jxl-effort",
            "7",
            "--jxl-bits",
            "16",
            "--jxl-lossless",
        ])
        .unwrap();
        let req = line.args.request().unwrap();
        assert_eq!(req.jxl_quality, Some(99));
        assert_eq!(req.jxl_lossless, Some(true));
        for (flag, value) in [
            ("--jxl-quality", "0"),
            ("--jxl-quality", "101"),
            ("--jxl-effort", "10"),
            ("--jxl-bits", "12"),
        ] {
            assert!(Line::try_parse_from(["export", "in.png", "out.jxl", flag, value]).is_err());
        }
        assert!(
            Line::try_parse_from([
                "export",
                "in.png",
                "out.jxl",
                "--jxl-lossless",
                "--jxl-lossy"
            ])
            .is_err()
        );
    }

    #[test]
    fn dw9_jxl_max_mb_cli() {
        let line = Line::try_parse_from([
            "export", "in.png", "out.jxl", "--jxl-max-mb", "10.5",
        ]).unwrap();
        assert_eq!(line.args.request().unwrap().jxl_max_bytes, Some(10_500_000));
        for value in ["0", "NaN", "1001", "inf", "-1"] {
            assert!(Line::try_parse_from(["export", "in.png", "out.jxl", "--jxl-max-mb", value]).is_err());
        }
        for args in [
            vec!["export", "in.png", "out.jxl", "--jxl-max-mb", "10", "--jxl-quality", "85"],
            vec!["export", "in.png", "out.jxl", "--jxl-max-mb", "10", "--jxl-lossless"],
        ] {
            assert!(Line::try_parse_from(args).is_err());
        }
    }
}
