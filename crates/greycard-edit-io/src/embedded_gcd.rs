//! Experimental, opt-in GCD archive in a JPEG XL container.
//!
//! The entire original sidecar is kept as opaque bytes, not a projection
//! of the current edit. This preserves histories, alternate versions,
//! masks, unknown fields, and revision data. The normal sidecar reader,
//! library index, and checked-save machinery are deliberately unchanged.
//! A GCD may still reference external models, LUTs, and profiles.
//!
//! No image is decoded or re-encoded. The private top-level box `gcd ` is
//! separate from EXIF and XMP so their bytes and camera MakerNotes are
//! untouched. Regular archive operations write new files only. The
//! explicit offline sync can replace one stale copy after a backup.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
use tempfile::NamedTempFile;

const SIGNATURE: &[u8; 12] = b"\0\0\0\x0cJXL \r\n\x87\n";
const KIND: [u8; 4] = *b"gcd ";
const MAGIC: &[u8; 8] = b"DWGCD\0\x01\0";
// An editable recipe is explicitly stored against the same source image.
// v1 remains archival (in particular, converted/rendered exports).
const EDITABLE_MAGIC: &[u8; 8] = b"DWGCD\0\x02\0";
const HEADER: usize = MAGIC.len() + 8 + 32;
/// Bound the disk read and the decompressed data separately.
pub const MAX_GCD: u64 = 64 * 1024 * 1024;
const MAX_PAYLOAD: u64 = MAX_GCD + 1024 * 1024;
const MAX_BOXES: usize = 4096;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[derive(Clone, Copy, Debug)]
struct BoxRange {
    start: u64,
    body: u64,
    end: u64,
    kind: [u8; 4],
}

struct Container {
    boxes: Vec<BoxRange>,
    gcd: Option<BoxRange>,
    first_codestream: u64,
}

fn scan(file: &mut (impl Read + Seek)) -> io::Result<Container> {
    let len = file.seek(SeekFrom::End(0))?;
    file.rewind()?;
    let mut sig = [0; 12];
    file.read_exact(&mut sig)?;
    if &sig != SIGNATURE {
        return Err(invalid(
            "expected a JPEG XL container, not a bare codestream",
        ));
    }

    let mut boxes = Vec::new();
    let mut gcd = None;
    let mut first_codestream = None;
    let mut at = SIGNATURE.len() as u64;
    while at < len {
        if boxes.len() >= MAX_BOXES || len - at < 8 {
            return Err(invalid("too many JPEG XL boxes or truncated box header"));
        }
        file.seek(SeekFrom::Start(at))?;
        let mut h = [0; 8];
        file.read_exact(&mut h)?;
        let kind = h[4..8].try_into().expect("four bytes");
        let (size, head) = match u32::from_be_bytes(h[..4].try_into().expect("four bytes")) {
            0 => (len - at, 8),
            1 => {
                let mut extended = [0; 8];
                file.read_exact(&mut extended)?;
                (u64::from_be_bytes(extended), 16)
            }
            n => (u64::from(n), 8),
        };
        let end = at
            .checked_add(size)
            .filter(|&end| size >= head && end <= len)
            .ok_or_else(|| invalid("invalid JPEG XL box length"))?;
        let range = BoxRange {
            start: at,
            body: at + head,
            end,
            kind,
        };
        if boxes.is_empty() {
            if kind != *b"ftyp" || end - range.body < 8 {
                return Err(invalid("missing JPEG XL file type box"));
            }
            let mut brand = [0; 4];
            file.seek(SeekFrom::Start(range.body))?;
            file.read_exact(&mut brand)?;
            if brand != *b"jxl " {
                return Err(invalid("not a JPEG XL file type"));
            }
        }
        if kind == *b"jxlc" || kind == *b"jxlp" {
            first_codestream.get_or_insert(at);
        }
        if kind == KIND && gcd.replace(range).is_some() {
            return Err(invalid("multiple embedded GCD boxes"));
        }
        // Do not mistake a second, Brotli-wrapped private box for an
        // unrelated metadata box.
        if kind == *b"brob" && end - range.body >= 4 {
            file.seek(SeekFrom::Start(range.body))?;
            let mut wrapped = [0; 4];
            file.read_exact(&mut wrapped)?;
            if wrapped == KIND {
                return Err(invalid("unsupported Brotli-wrapped GCD box"));
            }
        }
        boxes.push(range);
        at = end;
    }
    let first_codestream = first_codestream.ok_or_else(|| invalid("missing JPEG XL codestream"))?;
    Ok(Container {
        boxes,
        gcd,
        first_codestream,
    })
}

fn check_json(bytes: &[u8]) -> io::Result<()> {
    // Preserve bytes verbatim, including unknown fields and version
    // floors. Do not deserialize/re-serialize with this build's schema.
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err(invalid("GCD must be a JSON object"));
    }
    // A streaming validation avoids allocating a second DOM of a
    // potentially large history or brush stroke list.
    serde_json::from_slice::<serde::de::IgnoredAny>(bytes)
        .map_err(|e| invalid(&format!("invalid GCD JSON: {e}")))?;
    Ok(())
}

pub fn read_gcd_file(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_GCD + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_GCD {
        return Err(invalid("GCD exceeds 64 MiB limit"));
    }
    check_json(&bytes)?;
    Ok(bytes)
}

/// Actual last-save time recorded in the GCD's revision list (UTC Unix
/// seconds), never the filesystem's copy/rename time. Read only this
/// field and keep the original GCD bytes, including future fields.
pub fn saved_at(bytes: &[u8]) -> io::Result<Option<u64>> {
    check_json(bytes)?;
    #[derive(serde::Deserialize)]
    struct Times {
        #[serde(default)]
        revisions: Vec<greycard_edit::sync::Revision>,
    }
    let t: Times = serde_json::from_slice(bytes)
        .map_err(|e| invalid(&format!("invalid GCD revisions: {e}")))?;
    Ok(t.revisions.last().map(|r| r.at).filter(|at| *at != 0))
}

/// Pick the newest saved data, preserving every original byte. Unknown
/// or tied save times with different data cannot establish precedence.
pub fn newest<'a>(a: &'a [u8], b: &'a [u8]) -> io::Result<&'a [u8]> {
    if a == b {
        return Ok(a);
    }
    match (saved_at(a)?, saved_at(b)?) {
        (Some(a_time), Some(b_time)) if a_time > b_time => Ok(a),
        (Some(a_time), Some(b_time)) if b_time > a_time => Ok(b),
        (Some(a_time), Some(b_time)) if a_time == b_time && is_parent(a, b) => Ok(b),
        (Some(a_time), Some(b_time)) if a_time == b_time && is_parent(b, a) => Ok(a),
        _ => Err(invalid(
            "different GCDs with equal or unknown save times; resolve manually",
        )),
    }
}

fn pack(bytes: &[u8]) -> io::Result<Vec<u8>> {
    pack_kind(bytes, false)
}

fn pack_kind(bytes: &[u8], editable: bool) -> io::Result<Vec<u8>> {
    if bytes.len() as u64 > MAX_GCD {
        return Err(invalid("GCD exceeds 64 MiB limit"));
    }
    check_json(bytes)?;
    let mut payload = Vec::new();
    payload.extend_from_slice(if editable { EDITABLE_MAGIC } else { MAGIC });
    payload.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
    payload.extend_from_slice(blake3::hash(bytes).as_bytes());
    let mut encoder = GzEncoder::new(payload, Compression::default());
    encoder.write_all(bytes)?;
    let payload = encoder.finish()?;
    if payload.len() as u64 > MAX_PAYLOAD {
        return Err(invalid("compressed GCD exceeds limit"));
    }
    Ok(payload)
}

fn unpack(payload: &[u8]) -> io::Result<Vec<u8>> {
    if payload.len() < HEADER || (&payload[..8] != MAGIC && &payload[..8] != EDITABLE_MAGIC) {
        return Err(invalid("unknown or invalid embedded GCD version"));
    }
    let size = u64::from_be_bytes(payload[8..16].try_into().expect("eight bytes"));
    if size > MAX_GCD {
        return Err(invalid("embedded GCD declares too many bytes"));
    }
    let mut decoder = GzDecoder::new(&payload[HEADER..]);
    let mut bytes = Vec::new();
    (&mut decoder).take(size + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size
        || !decoder.into_inner().is_empty()
        || blake3::hash(&bytes).as_bytes() != &payload[16..HEADER]
    {
        return Err(invalid("embedded GCD length or checksum mismatch"));
    }
    check_json(&bytes)?;
    Ok(bytes)
}

#[derive(Debug)]
struct Record {
    bytes: Vec<u8>,
    editable: bool,
}

fn read_record(file: &mut (impl Read + Seek), c: &Container) -> io::Result<Option<Record>> {
    let Some(b) = c.gcd else { return Ok(None) };
    let n = b.end - b.body;
    if n > MAX_PAYLOAD {
        return Err(invalid("embedded GCD box too large"));
    }
    let mut payload = vec![0; n as usize];
    file.seek(SeekFrom::Start(b.body))?;
    file.read_exact(&mut payload)?;
    let bytes = unpack(&payload)?;
    Ok(Some(Record {
        bytes,
        editable: &payload[..8] == EDITABLE_MAGIC,
    }))
}

fn read_embedded(file: &mut (impl Read + Seek), c: &Container) -> io::Result<Option<Vec<u8>>> {
    Ok(read_record(file, c)?.map(|record| record.bytes))
}

/// Verify and read the complete archived sidecar, or report its absence.
pub fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut file = File::open(path)?;
    let container = scan(&mut file)?;
    read_embedded(&mut file, &container)
}

fn copy_range(
    source: &mut (impl Read + Seek),
    output: &mut impl Write,
    start: u64,
    end: u64,
) -> io::Result<()> {
    source.seek(SeekFrom::Start(start))?;
    let n = end - start;
    if io::copy(&mut source.take(n), output)? != n {
        return Err(invalid("file changed or was truncated while reading"));
    }
    Ok(())
}

struct HashWriter(blake3::Hasher);

impl Write for HashWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Hash the exact bytes of all non-GCD boxes, including their headers.
fn image_hash(file: &mut (impl Read + Seek), c: &Container) -> io::Result<blake3::Hash> {
    let mut hash = HashWriter(blake3::Hasher::new());
    hash.write_all(SIGNATURE)?;
    for b in &c.boxes {
        if b.kind != KIND {
            copy_range(file, &mut hash, b.start, b.end)?;
        }
    }
    Ok(hash.0.finalize())
}

fn output_file(path: &Path) -> io::Result<NamedTempFile> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    NamedTempFile::new_in(parent)
}

fn finish(temp: NamedTempFile, path: &Path) -> io::Result<()> {
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

/// Write an archived copy, refusing existing or conflicting archive data.
/// The source is not changed. All non-GCD bytes are verified before the
/// output is published. A different existing GCD must be extracted first.
pub fn embed(source: &Path, output: &Path, gcd: &[u8]) -> io::Result<()> {
    embed_limited(source, output, gcd, None)
}

/// Complete output size cap (including the archive). Never publishes
/// a file over the cap. A converter can reserve this overhead before
/// the encoder searches for a target size.
pub fn embed_limited(
    source: &Path,
    output: &Path,
    gcd: &[u8],
    max_bytes: Option<u64>,
) -> io::Result<()> {
    rewrite(source, output, Some(gcd), max_bytes)
}

/// Size of the archive box including its header, for a target-size
/// encoder to subtract from the complete-file budget.
pub fn overhead(gcd: &[u8]) -> io::Result<u64> {
    Ok(pack(gcd)?.len() as u64 + 8)
}

/// Write a copy without the archive. Requires a valid archive, and
/// refuses malformed data rather than silently deleting it.
pub fn remove(source: &Path, output: &Path) -> io::Result<()> {
    rewrite(source, output, None, None)
}

fn rewrite(
    source: &Path,
    output: &Path,
    gcd: Option<&[u8]>,
    max_bytes: Option<u64>,
) -> io::Result<()> {
    let out = stage_rewrite(source, output, gcd, max_bytes, None, false)?;
    finish(out, output)
}

// A sync may replace an existing archive only when the old bytes are
// exactly the copy it has compared and intends to preserve as backup.
fn stage_rewrite(
    source: &Path,
    output: &Path,
    gcd: Option<&[u8]>,
    max_bytes: Option<u64>,
    replace_expected: Option<&[u8]>,
    editable: bool,
) -> io::Result<NamedTempFile> {
    let mut file = File::open(source)?;
    let c = scan(&mut file)?;
    let previous = read_embedded(&mut file, &c)?;
    if let Some(expected) = replace_expected
        && previous.as_deref() != Some(expected)
    {
        return Err(invalid("embedded GCD changed during sync"));
    }
    match (gcd, previous.as_deref()) {
        (Some(wanted), Some(old)) if old != wanted && replace_expected != Some(old) => {
            return Err(invalid(
                "different GCD already embedded; extract it before replacing",
            ));
        }
        (None, None) => return Err(invalid("no embedded GCD to remove")),
        _ => {}
    }
    let payload = gcd.map(|bytes| pack_kind(bytes, editable)).transpose()?;
    let expected_hash = image_hash(&mut file, &c)?;
    let mut out = output_file(output)?;
    out.write_all(SIGNATURE)?;
    // Insert before the first codestream section. A final size-zero
    // box extends to EOF and must stay last, with its header unchanged.
    for b in c.boxes {
        if b.start == c.first_codestream
            && let Some(data) = &payload
        {
            let size = u32::try_from(data.len() + 8).map_err(|_| invalid("GCD box too big"))?;
            out.write_all(&size.to_be_bytes())?;
            out.write_all(&KIND)?;
            out.write_all(data)?;
        }
        if b.kind != KIND {
            copy_range(&mut file, &mut out, b.start, b.end)?;
        }
    }
    out.flush()?;
    if let Some(max) = max_bytes
        && out.as_file().metadata()?.len() > max
    {
        return Err(invalid(
            "complete file including GCD would exceed the size limit",
        ));
    }
    let check = scan(&mut out)?;
    if read_embedded(&mut out, &check)?.as_deref() != gcd
        || image_hash(&mut out, &check)? != expected_hash
    {
        return Err(invalid("written archive or image boxes differ"));
    }
    Ok(out)
}

/// The selected storage policy determines which copy is authoritative.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncPolicy {
    /// Embedded mode: accept a newer external revision, otherwise use the
    /// newest embedded revision. Unknown/coincident times are conflicts.
    Newest,
    /// Legacy external mode: the external file is authoritative even when
    /// older. Never discard the differing embedded data without a backup.
    ExternalPrimary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncResult {
    AlreadyEqual,
    EmbeddedUpdated,
    ExternalUpdated,
}

fn file_hash(path: &Path) -> io::Result<blake3::Hash> {
    let mut hash = HashWriter(blake3::Hasher::new());
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(hash.0.finalize())
}

fn ordinary_file(path: &Path) -> io::Result<std::fs::Metadata> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.file_type().is_file() {
        return Err(invalid("sync requires regular files, not symbolic links"));
    }
    Ok(meta)
}

/// Synchronize an existing image/sidecar pair, offline (editor and
/// other writers closed), using the selected storage policy. Only the
/// non-authoritative copy is replaced. Its exact bytes are first saved
/// to an explicitly named, new backup file.
/// No new revision or timestamp is made by copying. Fail closed on
/// ambiguous times, malformed archives, or observed concurrent changes.
/// Not a cross-process locking protocol; do not call from a live editor.
pub fn synchronize(
    image: &Path,
    external: &Path,
    backup: &Path,
    policy: SyncPolicy,
) -> io::Result<SyncResult> {
    let image_meta = ordinary_file(image)?;
    let external_meta = ordinary_file(external)?;
    let image_before = file_hash(image)?;
    let mut image_file = File::open(image)?;
    let container = scan(&mut image_file)?;
    let record = read_record(&mut image_file, &container)?
        .ok_or_else(|| invalid("no embedded GCD to synchronize"))?;
    drop(image_file);
    let inside = record.bytes;
    let outside = read_gcd_file(external)?;
    if inside == outside {
        return Ok(SyncResult::AlreadyEqual);
    }
    let winner = match policy {
        SyncPolicy::Newest => newest(&inside, &outside)?,
        SyncPolicy::ExternalPrimary => outside.as_slice(),
    };
    let (mut staged, destination, old, mode, result) = if winner == outside {
        (
            stage_rewrite(
                image,
                image,
                Some(&outside),
                None,
                Some(&inside),
                record.editable,
            )?,
            image,
            inside.as_slice(),
            image_meta.permissions(),
            SyncResult::EmbeddedUpdated,
        )
    } else {
        let mut out = output_file(external)?;
        out.write_all(&inside)?;
        out.flush()?;
        if read_gcd_file(out.path())? != inside {
            return Err(invalid("staged external GCD differs"));
        }
        (
            out,
            external,
            outside.as_slice(),
            external_meta.permissions(),
            SyncResult::ExternalUpdated,
        )
    };
    staged.flush()?;
    staged.as_file().set_permissions(mode)?;
    staged.as_file().sync_all()?;
    // Backup before the replacement; no overwriting any old backup.
    let mut saved = output_file(backup)?;
    saved.write_all(old)?;
    finish(saved, backup)?;
    if read_gcd_file(backup)? != old {
        return Err(invalid("backup GCD differs"));
    }
    // Re-read both originals immediately before publishing. There is
    // only one replacement, so a failed rename cannot half-update a pair.
    ordinary_file(image)?;
    ordinary_file(external)?;
    if file_hash(image)? != image_before || read_gcd_file(external)? != outside {
        return Err(invalid("image or GCD changed during sync; backup retained"));
    }
    staged.persist(destination).map_err(|e| e.error)?;
    let verified = read(image)?.ok_or_else(|| invalid("archive missing after sync"))?;
    if verified != winner || read_gcd_file(external)? != winner {
        return Err(invalid("sync verification failed; backup retained"));
    }
    Ok(result)
}

/// Editor integration. Ordinary external GCD stays the working copy for
/// index, versions, archive, undo and checked saves. Only marked editable
/// JXL containers participate in automatic reads; rendered-export archives
/// are never silently applied to pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveMode {
    External,
    Embedded,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LiveResult {
    Unchanged,
    EmbeddedSaved,
    ExternalRestored,
    ArchivedOnly,
}

fn jxl_record(path: &Path) -> io::Result<Option<Option<Record>>> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("jxl"))
    {
        return Ok(None);
    }
    let mut file = File::open(path)?;
    let mut first = [0; 2];
    file.read_exact(&mut first)?;
    if first == [0xff, 0x0a] {
        return Ok(None); // bare codestream: keep external
    }
    let c = scan(&mut file)?;
    read_record(&mut file, &c).map(Some)
}

fn bare_jxl(path: &Path) -> io::Result<bool> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("jxl"))
    {
        return Ok(false);
    }
    let mut first = [0; 2];
    File::open(path)?.read_exact(&mut first)?;
    Ok(first == [0xff, 0x0a])
}

/// Jixel can export a bare codestream with no metadata. For an explicit
/// embedded-mode save, wrap its exact bytes in a standard container;
/// no decoder, encoder or full-image allocation is involved.
fn wrap_bare_editable(image: &Path, external: &Path, data: &[u8]) -> io::Result<()> {
    let meta = ordinary_file(image)?;
    ordinary_file(external)?;
    if !bare_jxl(image)? || read_gcd_file(external)? != data {
        return Err(invalid("source changed before wrapping"));
    }
    let before = file_hash(image)?;
    let payload = pack_kind(data, true)?;
    let mut out = output_file(image)?;
    out.write_all(SIGNATURE)?;
    out.write_all(b"\0\0\0\x14ftypjxl \0\0\0\0jxl ")?;
    let size = u32::try_from(payload.len() + 8).map_err(|_| invalid("GCD too large"))?;
    out.write_all(&size.to_be_bytes())?;
    out.write_all(&KIND)?;
    out.write_all(&payload)?;
    out.write_all(b"\0\0\0\0jxlc")?; // final box extends to EOF
    io::copy(&mut File::open(image)?, &mut out)?;
    out.flush()?;
    let container = scan(&mut out)?;
    let record =
        read_record(&mut out, &container)?.ok_or_else(|| invalid("wrapped GCD missing"))?;
    let codestream = container
        .boxes
        .iter()
        .find(|b| b.kind == *b"jxlc")
        .ok_or_else(|| invalid("wrapped codestream missing"))?;
    let mut hash = HashWriter(blake3::Hasher::new());
    copy_range(&mut out, &mut hash, codestream.body, codestream.end)?;
    if !record.editable || record.bytes != data || hash.0.finalize() != before {
        return Err(invalid("wrapped JPEG XL differs"));
    }
    out.as_file().set_permissions(meta.permissions())?;
    out.as_file().sync_all()?;
    ordinary_file(image)?;
    ordinary_file(external)?;
    if file_hash(image)? != before || read_gcd_file(external)? != data {
        return Err(invalid("source changed during wrapping"));
    }
    out.persist(image).map_err(|e| e.error)?;
    Ok(())
}

fn external_path(
    image: &Path,
    placement: greycard_edit::Placement,
) -> io::Result<(std::path::PathBuf, bool)> {
    use greycard_edit::{Placement, Sidecar};
    let beside = Sidecar::path_in(image, Placement::Beside);
    let folder = Sidecar::path_in(image, Placement::Folder);
    match (beside.try_exists()?, folder.try_exists()?) {
        (true, false) => Ok((beside, true)),
        (false, true) => Ok((folder, true)),
        (false, false) => Ok((Sidecar::path_in(image, placement), false)),
        (true, true) => Err(invalid(
            "two external sidecar locations: synchronize them first",
        )),
    }
}

fn backup_slot(image: &Path) -> io::Result<std::path::PathBuf> {
    // Reserve a random name; synchronize's no-clobber write remains the
    // authority on publishing. Backups have a non-GCD extension so the
    // library does not confuse them with a frame's working sidecar.
    let parent = image
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let tempfile = tempfile::Builder::new()
        .prefix(".greycard-gcd-backup-")
        .suffix(".gcd.bak")
        .tempfile_in(parent)?;
    let path = tempfile.path().to_owned();
    tempfile.close()?;
    Ok(path)
}

fn revision_of(bytes: &[u8]) -> io::Result<Vec<greycard_edit::sync::Revision>> {
    #[derive(serde::Deserialize)]
    struct Revisions {
        #[serde(default)]
        revisions: Vec<greycard_edit::sync::Revision>,
    }
    serde_json::from_slice::<Revisions>(bytes)
        .map(|r| r.revisions)
        .map_err(|e| invalid(&format!("invalid GCD revisions: {e}")))
}

// A previously mirrored revision that survives in the checked save's
// own history needs no separate backup on every slider commit. If the
// copies diverge or the relationship cannot be proved, keep the old one.
fn is_parent(old: &[u8], new: &[u8]) -> bool {
    let (Ok(old), Ok(new)) = (revision_of(old), revision_of(new)) else {
        return false;
    };
    let Some(last) = old.last() else {
        return false;
    };
    if new.len() < 2 || new.last().is_none_or(|r| r.at < last.at) {
        return false;
    }
    new[..new.len() - 1]
        .iter()
        .any(|r| !r.hash.is_empty() && r.hash == last.hash)
}

fn replace_editable(
    image: &Path,
    external: &Path,
    current: Option<&Record>,
    data: &[u8],
) -> io::Result<()> {
    let meta = ordinary_file(image)?;
    ordinary_file(external)?;
    let before = file_hash(image)?;
    if read_gcd_file(external)? != data
        || jxl_record(image)?
            .flatten()
            .as_ref()
            .map(|r| (&r.bytes, r.editable))
            != current.map(|r| (&r.bytes, r.editable))
    {
        return Err(invalid(
            "GCD changed before embedded save; reopen the photograph",
        ));
    }
    let staged = stage_rewrite(
        image,
        image,
        Some(data),
        None,
        current.map(|r| r.bytes.as_slice()),
        true,
    )?;
    staged.as_file().set_permissions(meta.permissions())?;
    staged.as_file().sync_all()?;
    if let Some(old) = current
        && old.bytes != data
        && !is_parent(&old.bytes, data)
    {
        let backup = backup_slot(image)?;
        let mut out = output_file(&backup)?;
        out.write_all(&old.bytes)?;
        finish(out, &backup)?;
        if read_gcd_file(&backup)? != old.bytes {
            return Err(invalid("backup GCD differs"));
        }
        log::warn!(
            "{}: divergent GCD preserved at {}",
            image.display(),
            backup.display()
        );
    }
    ordinary_file(image)?;
    ordinary_file(external)?;
    if file_hash(image)? != before || read_gcd_file(external)? != data {
        return Err(invalid(
            "image or external GCD changed during embedded save",
        ));
    }
    staged.persist(image).map_err(|e| e.error)?;
    let checked = jxl_record(image)?
        .flatten()
        .ok_or_else(|| invalid("embedded GCD missing"))?;
    if !checked.editable || checked.bytes != data {
        return Err(invalid("embedded GCD verification failed"));
    }
    Ok(())
}

/// Before loading a frame, restore or synchronize its editable archive.
/// No automatic mutation of bare JXL, RAW, or archival converter output.
/// Call only when the editor permits sidecar writes and before reading
/// the normal sidecar (never on a live, already-loaded edit).
pub fn prepare_live(
    image: &Path,
    placement: greycard_edit::Placement,
    mode: LiveMode,
) -> io::Result<LiveResult> {
    let Some(Some(record)) = jxl_record(image)? else {
        return Ok(LiveResult::Unchanged);
    };
    if !record.editable {
        return Ok(LiveResult::ArchivedOnly);
    }
    let (external, exists) = external_path(image, placement)?;
    if !exists {
        ordinary_file(image)?;
        if placement == greycard_edit::Placement::Folder {
            greycard_edit::Sidecar::folder_under(image.parent().unwrap_or(Path::new(".")))?;
        }
        extract(image, &external)?;
        return Ok(LiveResult::ExternalRestored);
    }
    let outside = read_gcd_file(&external)?;
    if outside == record.bytes {
        return Ok(LiveResult::Unchanged);
    }
    let policy = match mode {
        LiveMode::External => SyncPolicy::ExternalPrimary,
        LiveMode::Embedded => SyncPolicy::Newest,
    };
    let backup = backup_slot(image)?;
    let result = synchronize(image, &external, &backup, policy)?;
    log::info!(
        "{}: divergent GCD backed up to {}",
        image.display(),
        backup.display()
    );
    Ok(match result {
        SyncResult::AlreadyEqual => LiveResult::Unchanged,
        SyncResult::EmbeddedUpdated => LiveResult::EmbeddedSaved,
        SyncResult::ExternalUpdated => LiveResult::ExternalRestored,
    })
}

/// After a checked external save, mirror it into an editable container.
/// In embedded mode, never overwrite a newer divergent archive behind
/// the editor's back: retain both and ask for a reopen. In legacy mode
/// external is authoritative even when older. v1 archival payloads
/// are not overwritten or converted into active edits automatically.
pub fn mirror_live(
    image: &Path,
    placement: greycard_edit::Placement,
    mode: LiveMode,
) -> io::Result<LiveResult> {
    let Some(record) = jxl_record(image)? else {
        if mode == LiveMode::Embedded && bare_jxl(image)? {
            let (external, exists) = external_path(image, placement)?;
            if exists {
                let bytes = read_gcd_file(&external)?;
                wrap_bare_editable(image, &external, &bytes)?;
                return Ok(LiveResult::EmbeddedSaved);
            }
        }
        return Ok(LiveResult::Unchanged);
    };
    if record.as_ref().is_some_and(|r| !r.editable) {
        return Ok(LiveResult::ArchivedOnly);
    }
    if record.is_none() && mode == LiveMode::External {
        return Ok(LiveResult::Unchanged);
    }
    let (external, exists) = external_path(image, placement)?;
    if !exists {
        return Ok(LiveResult::Unchanged);
    }
    let bytes = read_gcd_file(&external)?;
    if let Some(old) = &record {
        if old.bytes == bytes {
            return Ok(LiveResult::Unchanged);
        }
        if mode == LiveMode::Embedded
            && !is_parent(&old.bytes, &bytes)
            && newest(&old.bytes, &bytes)? != bytes
        {
            return Err(invalid(
                "newer embedded GCD retained; reopen to synchronize before editing",
            ));
        }
    }
    replace_editable(image, &external, record.as_ref(), &bytes)?;
    Ok(LiveResult::EmbeddedSaved)
}

/// Extract the verified GCD to a new file, byte for byte.
pub fn extract(source: &Path, output: &Path) -> io::Result<()> {
    let data = read(source)?.ok_or_else(|| invalid("no embedded GCD"))?;
    let mut out = output_file(output)?;
    out.write_all(&data)?;
    finish(out, output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn boxed(kind: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
        let mut b = ((8 + bytes.len()) as u32).to_be_bytes().to_vec();
        b.extend_from_slice(kind);
        b.extend_from_slice(bytes);
        b
    }

    fn image() -> Vec<u8> {
        let mut img = SIGNATURE.to_vec();
        img.extend(boxed(b"ftyp", b"jxl \0\0\0\0jxl "));
        img.extend(boxed(b"Exif", b"unmodified EXIF"));
        img.extend(boxed(b"xml ", b"unmodified XMP"));
        // Test a terminal size-zero codestream, which cannot have a
        // box appended to it.
        img.extend_from_slice(b"\0\0\0\0jxlc\xff\x0aimage data");
        img
    }

    fn dated_gcd(at: u64, exposure: f32) -> Vec<u8> {
        let mut gcd =
            greycard_edit::Sidecar::starting_at(&greycard_edit::Edit::for_picture_neutral());
        let mut edit = gcd.current().clone();
        edit.light.exposure = exposure;
        gcd.record(edit);
        gcd.advance(&greycard_edit::sync::Stamp {
            at,
            host: "test".into(),
        });
        gcd.to_json().into_bytes()
    }

    #[test]
    fn live_mode_restores_cache_and_syncs_both_authorities() {
        use greycard_edit::{Edit, Placement, Sidecar, sync::Stamp};
        let d = tempfile::tempdir().unwrap();
        let photo = d.path().join("photo.jxl");
        let sidecar = Sidecar::path_in(&photo, Placement::Beside);
        fs::write(&photo, image()).unwrap();
        let mut edit = Sidecar::starting_at(&Edit::for_picture_neutral());
        let mut changed = edit.current().clone();
        changed.light.exposure = 1.0;
        edit.record(changed);
        edit.advance(&Stamp {
            at: 1000,
            host: "test".into(),
        });
        let first = edit.to_json().into_bytes();
        fs::write(&sidecar, &first).unwrap();
        assert_eq!(
            mirror_live(&photo, Placement::Beside, LiveMode::External).unwrap(),
            LiveResult::Unchanged
        );
        assert!(read(&photo).unwrap().is_none());
        assert_eq!(
            mirror_live(&photo, Placement::Beside, LiveMode::Embedded).unwrap(),
            LiveResult::EmbeddedSaved
        );
        assert!(jxl_record(&photo).unwrap().unwrap().unwrap().editable);
        assert_eq!(read(&photo).unwrap().unwrap(), first);
        fs::remove_file(&sidecar).unwrap();
        assert_eq!(
            prepare_live(&photo, Placement::Beside, LiveMode::Embedded).unwrap(),
            LiveResult::ExternalRestored
        );
        assert_eq!(fs::read(&sidecar).unwrap(), first);
        // A valid checked-save descendant in the same second is not a
        // divergent conflict and does not produce a backup per slider.
        let mut changed = edit.current().clone();
        changed.light.exposure = 2.0;
        edit.record(changed);
        edit.advance(&Stamp {
            at: 1000,
            host: "test".into(),
        });
        let second = edit.to_json().into_bytes();
        fs::write(&sidecar, &second).unwrap();
        assert_eq!(newest(&first, &second).unwrap(), second);
        assert_eq!(
            mirror_live(&photo, Placement::Beside, LiveMode::Embedded).unwrap(),
            LiveResult::EmbeddedSaved
        );
        assert_eq!(read(&photo).unwrap().unwrap(), second);
        assert!(!fs::read_dir(d.path()).unwrap().any(|e| {
            e.unwrap()
                .path()
                .extension()
                .is_some_and(|ext| ext == "bak")
        }));
        // User explicitly chose external as authoritative, even if the
        // internal revision is newer. Preserve the displaced copy.
        fs::write(&sidecar, &first).unwrap();
        assert_eq!(
            prepare_live(&photo, Placement::Beside, LiveMode::External).unwrap(),
            LiveResult::EmbeddedSaved
        );
        assert_eq!(read(&photo).unwrap().unwrap(), first);
        assert!(fs::read_dir(d.path()).unwrap().any(|e| {
            let p = e.unwrap().path();
            p.extension().is_some_and(|ext| ext == "bak") && fs::read(&p).unwrap() == second
        }));
        // A newer external edit in embedded mode migrates into the image.
        let later = dated_gcd(3000, 3.0);
        fs::write(&sidecar, &later).unwrap();
        assert_eq!(
            prepare_live(&photo, Placement::Beside, LiveMode::Embedded).unwrap(),
            LiveResult::EmbeddedSaved
        );
        assert_eq!(read(&photo).unwrap().unwrap(), later);
        // Newer embedded wins on reopen, with the old external backed up.
        fs::write(&sidecar, &first).unwrap();
        assert_eq!(
            prepare_live(&photo, Placement::Beside, LiveMode::Embedded).unwrap(),
            LiveResult::ExternalRestored
        );
        assert_eq!(fs::read(&sidecar).unwrap(), later);
        let stripped = d.path().join("stripped.jxl");
        remove(&photo, &stripped).unwrap();
        assert_eq!(fs::read(&stripped).unwrap(), image());
    }

    #[test]
    fn converter_archives_and_unsupported_formats_never_auto_apply() {
        use greycard_edit::{Placement, Sidecar};
        let d = tempfile::tempdir().unwrap();
        let source = d.path().join("source.jxl");
        let photo = d.path().join("rendered.jxl");
        let archived = dated_gcd(1000, 1.0);
        fs::write(&source, image()).unwrap();
        embed(&source, &photo, &archived).unwrap();
        let before = fs::read(&photo).unwrap();
        assert_eq!(
            prepare_live(&photo, Placement::Beside, LiveMode::Embedded).unwrap(),
            LiveResult::ArchivedOnly
        );
        let sidecar = Sidecar::path_in(&photo, Placement::Beside);
        assert!(!sidecar.exists());
        fs::write(&sidecar, dated_gcd(2000, 2.0)).unwrap();
        assert_eq!(
            mirror_live(&photo, Placement::Beside, LiveMode::Embedded).unwrap(),
            LiveResult::ArchivedOnly
        );
        assert_eq!(fs::read(&photo).unwrap(), before);
        let bare = d.path().join("bare.jxl");
        fs::write(&bare, b"\xff\x0aimage data").unwrap();
        assert_eq!(
            mirror_live(&bare, Placement::Beside, LiveMode::Embedded).unwrap(),
            LiveResult::Unchanged
        );
        let raw = d.path().join("photo.dng");
        assert_eq!(
            mirror_live(&raw, Placement::Beside, LiveMode::Embedded).unwrap(),
            LiveResult::Unchanged
        );
    }

    #[test]
    fn newest_revision_time_not_file_time_or_copy_order() {
        let earlier = dated_gcd(1000, 1.0);
        let later = dated_gcd(2000, 2.0);
        assert_eq!(saved_at(&earlier).unwrap(), Some(1000));
        assert_eq!(newest(&earlier, &later).unwrap(), later);
        assert_eq!(newest(&later, &earlier).unwrap(), later);
        assert!(newest(&earlier, &dated_gcd(1000, 3.0)).is_err());
        assert!(newest(&earlier, b"{}").is_err());
        assert_eq!(newest(b"{}", b"{}").unwrap(), b"{}");
    }

    #[test]
    fn sync_both_directions_backup_and_no_new_revision() {
        let d = tempfile::tempdir().unwrap();
        let source = d.path().join("source.jxl");
        let archive = d.path().join("archive.jxl");
        let sidecar = d.path().join("archive.jxl.gcd");
        let backup = d.path().join("old1.gcd");
        let old = dated_gcd(1000, 1.0);
        let new = dated_gcd(2000, 2.0);
        let newest_copy = dated_gcd(3000, 3.0);
        fs::write(&source, image()).unwrap();
        embed(&source, &archive, &old).unwrap();
        fs::write(&sidecar, &new).unwrap();
        assert_eq!(
            synchronize(&archive, &sidecar, &backup, SyncPolicy::Newest).unwrap(),
            SyncResult::EmbeddedUpdated
        );
        assert_eq!(fs::read(&backup).unwrap(), old);
        assert_eq!(read(&archive).unwrap().unwrap(), new);
        let stripped = d.path().join("stripped.jxl");
        remove(&archive, &stripped).unwrap();
        assert_eq!(fs::read(&stripped).unwrap(), image());
        // Make an embedded-newer pair without altering that revision.
        let latest_archive = d.path().join("latest.jxl");
        embed(&source, &latest_archive, &newest_copy).unwrap();
        let before = fs::read(&latest_archive).unwrap();
        // Existing backup blocks overwrite of the stale GCD.
        assert!(synchronize(&latest_archive, &sidecar, &backup, SyncPolicy::Newest).is_err());
        assert_eq!(fs::read(&sidecar).unwrap(), new);
        let backup2 = d.path().join("old2.gcd");
        assert_eq!(
            synchronize(&latest_archive, &sidecar, &backup2, SyncPolicy::Newest).unwrap(),
            SyncResult::ExternalUpdated
        );
        assert_eq!(fs::read(&backup2).unwrap(), new);
        assert_eq!(fs::read(&sidecar).unwrap(), newest_copy);
        assert_eq!(fs::read(&latest_archive).unwrap(), before);
        let unused = d.path().join("unused.gcd");
        assert_eq!(
            synchronize(&latest_archive, &sidecar, &unused, SyncPolicy::Newest).unwrap(),
            SyncResult::AlreadyEqual
        );
        assert!(!unused.exists());
    }

    #[test]
    fn external_mode_wins_even_if_older_but_newer_embedded_is_backed_up() {
        let d = tempfile::tempdir().unwrap();
        let source = d.path().join("source.jxl");
        let archive = d.path().join("archive.jxl");
        let sidecar = d.path().join("archive.jxl.gcd");
        let backup = d.path().join("newer.gcd");
        let old = dated_gcd(1000, 1.0);
        let new = dated_gcd(2000, 2.0);
        fs::write(&source, image()).unwrap();
        embed(&source, &archive, &new).unwrap();
        fs::write(&sidecar, &old).unwrap();
        assert_eq!(
            synchronize(&archive, &sidecar, &backup, SyncPolicy::ExternalPrimary).unwrap(),
            SyncResult::EmbeddedUpdated
        );
        assert_eq!(fs::read(&backup).unwrap(), new);
        assert_eq!(read(&archive).unwrap().unwrap(), old);
        assert_eq!(fs::read(&sidecar).unwrap(), old);
        let stripped = d.path().join("stripped.jxl");
        remove(&archive, &stripped).unwrap();
        assert_eq!(fs::read(&stripped).unwrap(), image());
    }

    #[test]
    fn ambiguous_sync_leaves_both_originals_unchanged() {
        let d = tempfile::tempdir().unwrap();
        let source = d.path().join("source.jxl");
        let archive = d.path().join("archive.jxl");
        let sidecar = d.path().join("archive.jxl.gcd");
        let backup = d.path().join("unused.gcd");
        fs::write(&source, image()).unwrap();
        embed(&source, &archive, &dated_gcd(1000, 1.0)).unwrap();
        let before = fs::read(&archive).unwrap();
        for conflicting in [dated_gcd(1000, 2.0), b"{}".to_vec()] {
            fs::write(&sidecar, &conflicting).unwrap();
            assert!(synchronize(&archive, &sidecar, &backup, SyncPolicy::Newest).is_err());
            assert_eq!(fs::read(&archive).unwrap(), before);
            assert_eq!(fs::read(&sidecar).unwrap(), conflicting);
            assert!(!backup.exists());
        }
    }

    #[test]
    fn entire_gcd_round_trips_and_image_is_identical() {
        let d = tempfile::tempdir().unwrap();
        let original = d.path().join("original.jxl");
        let archived = d.path().join("archived.jxl");
        let extracted = d.path().join("extracted.gcd");
        let restored = d.path().join("restored.jxl");
        let gcd = br#"{"current":{"adjustments":[{"mask":{"components":[{"shape":{"kind":"brush","strokes":[1,2,3]}}]}}]},"history":[{"retouch":[1]}],"versions":[{"name":"other"}],"future_field":{"x":1}}"#;
        fs::write(&original, image()).unwrap();
        embed(&original, &archived, gcd).unwrap();
        assert_eq!(read(&archived).unwrap().as_deref(), Some(gcd.as_slice()));
        extract(&archived, &extracted).unwrap();
        assert_eq!(fs::read(extracted).unwrap(), gcd);
        remove(&archived, &restored).unwrap();
        assert_eq!(fs::read(restored).unwrap(), image());
        assert_eq!(fs::read(original).unwrap(), image());
    }

    #[test]
    fn no_overwrite_or_conflict() {
        let d = tempfile::tempdir().unwrap();
        let original = d.path().join("a.jxl");
        let archived = d.path().join("b.jxl");
        let occupied = d.path().join("c.jxl");
        let gcd = br#"{"current":{"version":99}}"#;
        fs::write(&original, image()).unwrap();
        fs::write(&occupied, b"keep me").unwrap();
        assert!(embed(&original, &original, gcd).is_err());
        assert!(embed(&original, &occupied, gcd).is_err());
        assert_eq!(fs::read(&occupied).unwrap(), b"keep me");
        embed(&original, &archived, gcd).unwrap();
        assert!(embed(&archived, &occupied, b"{}").is_err());
        assert!(extract(&archived, &occupied).is_err());
        assert_eq!(fs::read(&original).unwrap(), image());
        assert_eq!(fs::read(&occupied).unwrap(), b"keep me");
    }

    #[test]
    fn complete_size_includes_gcd_and_no_output_on_failure() {
        let d = tempfile::tempdir().unwrap();
        let original = d.path().join("original.jxl");
        let archive = d.path().join("archive.jxl");
        let bytes = image();
        let gcd = br#"{"current":{"adjustments":[]}}"#;
        fs::write(&original, &bytes).unwrap();
        let exact = bytes.len() as u64 + overhead(gcd).unwrap();
        assert!(embed_limited(&original, &archive, gcd, Some(exact - 1)).is_err());
        assert!(!archive.exists());
        embed_limited(&original, &archive, gcd, Some(exact)).unwrap();
        assert_eq!(fs::metadata(&archive).unwrap().len(), exact);
    }

    #[test]
    fn malformed_payload_and_excess_size_are_refused() {
        let mut data = pack(b"{}").unwrap();
        data[16] ^= 1;
        assert!(unpack(&data).is_err());
        data[8..16].copy_from_slice(&(MAX_GCD + 1).to_be_bytes());
        assert!(unpack(&data).is_err());
        assert!(pack(b"not json").is_err());
        let mut data = pack(b"{}").unwrap();
        data.push(0);
        assert!(unpack(&data).is_err());
    }

    #[test]
    fn truncated_and_duplicate_boxes_are_refused() {
        let mut img = image();
        img[12..16].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(scan(&mut io::Cursor::new(img)).is_err());

        let mut img = SIGNATURE.to_vec();
        img.extend(boxed(b"ftyp", b"jxl \0\0\0\0jxl "));
        img.extend(boxed(&KIND, &pack(b"{}").unwrap()));
        img.extend(boxed(&KIND, &pack(b"{}").unwrap()));
        img.extend(boxed(b"jxlc", b"image"));
        assert!(scan(&mut io::Cursor::new(img)).is_err());
    }
}
