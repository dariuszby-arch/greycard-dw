//! Explicit archive operations, outside the normal edit/save workflow.

use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use clap::Subcommand;
use greycard_edit::{Placement, Sidecar};
use greycard_edit_io::embedded_gcd as archive;

#[derive(Subcommand)]
pub(crate) enum Action {
    /// Write a new JXL copy containing the complete original GCD
    Embed {
        image: PathBuf,
        output: PathBuf,
        /// Explicit source sidecar; otherwise detect beside or .greycard
        #[arg(long)]
        gcd: Option<PathBuf>,
        /// Complete size cap in bytes, inclusive of the archive
        #[arg(long)]
        max_bytes: Option<u64>,
    },
    /// Carry the source photograph's full GCD to a previously converted JXL.
    /// The archive is not automatically applied to the rendered pixels.
    Carry {
        /// Original photograph, of any format, with a GCD
        source: PathBuf,
        /// Previously converted JXL with the exported pixels
        converted: PathBuf,
        /// New output file, never overwritten
        output: PathBuf,
        #[arg(long)]
        gcd: Option<PathBuf>,
        #[arg(long)]
        max_bytes: Option<u64>,
    },
    /// Convert a queue to JPEG XL, archiving complete GCDs if they exist.
    /// Uses the ordinary exporter without applying saved edits.
    Convert {
        /// Existing output directory
        output_dir: PathBuf,
        /// Input images (one or more), processed sequentially
        #[arg(required = true, num_args = 1..)]
        images: Vec<PathBuf>,
        #[arg(long, default_value_t = 16, value_parser = clap::value_parser!(u8).range(8..=16))]
        bits: u8,
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=100), conflicts_with_all = ["lossless", "max_bytes"])]
        quality: Option<u8>,
        #[arg(long, conflicts_with = "max_bytes")]
        lossless: bool,
        /// Maximum complete file size in bytes, inclusive of GCD
        #[arg(long)]
        max_bytes: Option<u64>,
        #[arg(long)]
        cpu: bool,
    },
    /// Extract the archived GCD exactly into a new file
    Extract { image: PathBuf, output: PathBuf },
    /// Write a new JXL copy without its archived GCD
    Remove { image: PathBuf, output: PathBuf },
    /// Synchronize a JXL and its existing external GCD by last saved
    /// revision time. Close the editor and other writers first.
    Sync {
        image: PathBuf,
        /// New backup file for the replaced GCD (never overwritten)
        #[arg(long)]
        backup: PathBuf,
        /// Legacy external mode: prefer external even if embedded is newer
        #[arg(long)]
        external_primary: bool,
    },
    /// Verify the embedded GCD and report its uncompressed size
    Verify { image: PathBuf },
}

fn source_gcd(image: &Path, explicit: Option<PathBuf>) -> Result<Option<Vec<u8>>> {
    if let Some(path) = explicit {
        return Ok(Some(archive::read_gcd_file(&path)?));
    }
    let beside = Sidecar::path_in(image, Placement::Beside);
    let hidden = Sidecar::path_in(image, Placement::Folder);
    let read = |p: &Path| match archive::read_gcd_file(p) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    };
    let mut found = match (read(&beside)?, read(&hidden)?) {
        (Some(a), Some(b)) => Some(archive::newest(&a, &b)?.to_vec()),
        (Some(a), _) | (_, Some(a)) => Some(a),
        _ => None,
    };
    // Only read archived GCDs from real containers: a bare JXL has no
    // metadata boxes and can still have an ordinary external GCD.
    if image
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jxl"))
    {
        use std::io::Read;
        let mut signature = [0; 2];
        std::fs::File::open(image)?.read_exact(&mut signature)?;
        if signature != [0xff, 0x0a]
            && let Some(embedded) = archive::read(image)?
        {
            found = Some(match found {
                Some(external) => archive::newest(&external, &embedded)?.to_vec(),
                None => embedded,
            });
        }
    }
    Ok(found)
}

fn required_gcd(image: &Path, explicit: Option<PathBuf>) -> Result<Vec<u8>> {
    source_gcd(image, explicit)?
        .context("no GCD found beside the image, in .greycard, or in its JXL container")
}

struct Conversion {
    bits: u8,
    quality: Option<u8>,
    lossless: bool,
    max_bytes: Option<u64>,
    cpu: bool,
}

impl Conversion {
    fn one(
        &self,
        image: &Path,
        output_dir: &Path,
        shared: &greycard_engine::settings::Shared,
    ) -> Result<()> {
        use greycard_core::output::OnExists;
        use greycard_engine::headless;
        ensure!(image.is_file(), "not a regular input file");
        let mut name = image
            .file_name()
            .context("missing input name")?
            .to_os_string();
        name.push(".jxl");
        let output = output_dir.join(name);
        ensure!(
            !output.exists(),
            "output already exists: {}",
            output.display()
        );

        let gcd = source_gcd(image, None)?;
        let budget = match (self.max_bytes, gcd.as_deref()) {
            (Some(max), Some(bytes)) => Some(
                max.checked_sub(archive::overhead(bytes)?)
                    .filter(|&n| n > 0)
                    .context("not enough bytes for embedded GCD and image")?,
            ),
            (max, _) => max,
        };
        let staging = tempfile::tempdir_in(output_dir)?;
        let encoded = staging.path().join("converted.jxl");
        // Share the established export pipeline, but never read/write
        // source edits. A converted frame may have new rendered pixels,
        // so the original recipe is archival, not a second develop.
        let mut settings = shared.clone();
        settings.jpegs_apart = true;
        settings.export_preset.clear();
        settings.export.format = "JPEG XL".into();
        settings.export.size = "Full".into();
        settings.export.border = false;
        settings.export.mark = "Off".into();
        settings.export.sharpen = "Off".into();
        settings.export.metadata = "All".into();
        settings.export.embed = true;
        settings.export.jxl.exif = true;
        settings.export.jxl.xmp = true;
        settings.export.jxl.max_bytes = None;
        settings.neutral_pictures = true;
        let request = headless::Request {
            paths: vec![image.to_owned()],
            target: encoded.clone(),
            on_exists: Some(OnExists::Skip),
            no_sidecars: true,
            jxl_quality: if budget.is_some() || self.lossless {
                None
            } else {
                Some(self.quality.unwrap_or(95))
            },
            jxl_lossless: Some(self.lossless),
            jxl_bits: Some(self.bits),
            jxl_max_bytes: budget,
            ..Default::default()
        };
        let plan = headless::plan(&request, &settings, None, None)?;
        ensure!(
            plan.frames.len() == 1
                && plan.frames[0].source.canonicalize()? == image.canonicalize()?,
            "export plan did not select the named image"
        );
        ensure!(
            plan.placement.is_none(),
            "conversion must not save source edits"
        );
        let done = headless::run(plan, crate::export::lent(self.cpu));
        ensure!(
            done.code() == headless::WRITTEN && done.tally.exported == 1,
            "conversion failed: {}",
            done.line
        );
        if let Some(bytes) = gcd {
            archive::embed_limited(&encoded, &output, &bytes, self.max_bytes)?;
        } else {
            // Publish without overwriting even if a different process
            // creates this destination while the exporter runs.
            let mut out = tempfile::NamedTempFile::new_in(output_dir)?;
            let n = io::copy(&mut std::fs::File::open(&encoded)?, &mut out)?;
            ensure!(
                self.max_bytes.is_none_or(|cap| n <= cap),
                "maximum file size exceeded"
            );
            out.as_file().sync_all()?;
            out.persist_noclobber(&output).map_err(|e| e.error)?;
        }
        println!("Converted {} -> {}", image.display(), output.display());
        Ok(())
    }

    fn queue(&self, inputs: &[PathBuf], output: &Path) -> Result<()> {
        ensure!(output.is_dir(), "output folder must already exist");
        ensure!(matches!(self.bits, 8 | 16), "bits must be 8 or 16");
        ensure!(self.max_bytes != Some(0), "size limit must be positive");
        let mut failed = 0;
        let settings = greycard_engine::settings::Shared::load();
        for image in inputs {
            if let Err(e) = self.one(image, output, &settings) {
                eprintln!("{}: {e:#}", image.display());
                failed += 1;
            }
        }
        ensure!(
            failed == 0,
            "{failed} conversion(s) failed; source files are unmodified"
        );
        Ok(())
    }
}

pub(crate) fn run(action: Action) -> Result<()> {
    match action {
        Action::Embed {
            image,
            output,
            gcd,
            max_bytes,
        } => {
            let bytes = required_gcd(&image, gcd)?;
            archive::embed_limited(&image, &output, &bytes, max_bytes)?;
            println!("Archived {} GCD bytes in {}", bytes.len(), output.display());
        }
        Action::Carry {
            source,
            converted,
            output,
            gcd,
            max_bytes,
        } => {
            let bytes = required_gcd(&source, gcd)?;
            archive::embed_limited(&converted, &output, &bytes, max_bytes)?;
            println!(
                "Carried {} archival GCD bytes to {}",
                bytes.len(),
                output.display()
            );
        }
        Action::Convert {
            output_dir,
            images,
            bits,
            quality,
            lossless,
            max_bytes,
            cpu,
        } => {
            Conversion {
                bits,
                quality,
                lossless,
                max_bytes,
                cpu,
            }
            .queue(&images, &output_dir)?;
        }
        Action::Extract { image, output } => {
            archive::extract(&image, &output)?;
            println!("Recovered {}", output.display());
        }
        Action::Remove { image, output } => {
            archive::remove(&image, &output)?;
            println!("Wrote {}", output.display());
        }
        Action::Sync {
            image,
            backup,
            external_primary,
        } => {
            let beside = Sidecar::path_in(&image, Placement::Beside);
            let hidden = Sidecar::path_in(&image, Placement::Folder);
            let path = match (beside.try_exists()?, hidden.try_exists()?) {
                (true, false) => beside,
                (false, true) => hidden,
                (false, false) => bail!("no external GCD; extract the archive first"),
                (true, true) => bail!("two external GCD locations; resolve before offline sync"),
            };
            let policy = if external_primary {
                archive::SyncPolicy::ExternalPrimary
            } else {
                archive::SyncPolicy::Newest
            };
            let result = archive::synchronize(&image, &path, &backup, policy)?;
            println!("GCD sync: {result:?}");
            if result != archive::SyncResult::AlreadyEqual {
                println!("Replaced GCD backed up to {}", backup.display());
            }
        }
        Action::Verify { image } => {
            let bytes = archive::read(&image)?.context("no embedded GCD")?;
            println!("Verified {} GCD bytes", bytes.len());
            match archive::saved_at(&bytes) {
                Ok(Some(at)) => println!("Last edit saved at Unix UTC seconds: {at}"),
                _ => println!("Last edit save time unavailable"),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_engine::settings::Shared;
    use std::fs;

    #[test]
    fn gcd_conversion_keeps_source_gcd_archival_and_counts_its_size() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        fs::create_dir(&out).unwrap();
        let source = d.path().join("input.png");
        let pixels =
            image::RgbImage::from_fn(32, 24, |x, y| image::Rgb([x as u8 * 7, y as u8 * 9, 100]));
        pixels.save(&source).unwrap();
        let original = fs::read(&source).unwrap();
        let mut sidecar = Sidecar::starting_at(&greycard_edit::Edit::for_picture_neutral());
        let mut edit = sidecar.current().clone();
        edit.light.exposure = 2.0;
        edit.adjustments.push(greycard_edit::Adjustment::default());
        sidecar.record(edit);
        sidecar.save_unchecked(&source, Placement::Beside).unwrap();
        let gcd_path = Sidecar::path_for(&source);
        let before = fs::read(&gcd_path).unwrap();

        let conversion = Conversion {
            bits: 16,
            quality: None,
            lossless: false,
            max_bytes: Some(100_000),
            cpu: true,
        };
        conversion.one(&source, &out, &Shared::default()).unwrap();
        let result = out.join("input.png.jxl");
        assert_eq!(archive::read(&result).unwrap().unwrap(), before);
        assert!(fs::metadata(&result).unwrap().len() <= 100_000);
        assert!(greycard_core::picture::decode_picture_path(&result).is_ok());
        assert_eq!(fs::read(&source).unwrap(), original);
        assert_eq!(fs::read(&gcd_path).unwrap(), before);
        assert!(Sidecar::find(&result).is_none());
        assert!(conversion.one(&source, &out, &Shared::default()).is_err());
    }

    #[test]
    fn gcd_conflicting_external_copies_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let source = d.path().join("input.tif");
        let beside = Sidecar::path_in(&source, Placement::Beside);
        let hidden = Sidecar::path_in(&source, Placement::Folder);
        fs::create_dir(hidden.parent().unwrap()).unwrap();
        fs::write(&beside, b"{}").unwrap();
        fs::write(&hidden, br#"{"different":true}"#).unwrap();
        assert!(source_gcd(&source, None).is_err());
        assert_eq!(source_gcd(&source, Some(beside)).unwrap().unwrap(), b"{}");
    }
}
