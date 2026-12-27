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
//! untouched. Only new output files are written; never overwrite or
//! remove the source image or its sidecar.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
use tempfile::NamedTempFile;

const SIGNATURE: &[u8; 12] = b"\0\0\0\x0cJXL \r\n\x87\n";
const KIND: [u8; 4] = *b"gcd ";
const MAGIC: &[u8; 8] = b"DWGCD\0\x01\0";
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

fn pack(bytes: &[u8]) -> io::Result<Vec<u8>> {
    if bytes.len() as u64 > MAX_GCD {
        return Err(invalid("GCD exceeds 64 MiB limit"));
    }
    check_json(bytes)?;
    let mut payload = Vec::new();
    payload.extend_from_slice(MAGIC);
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
    if payload.len() < HEADER || &payload[..8] != MAGIC {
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

fn read_embedded(file: &mut (impl Read + Seek), c: &Container) -> io::Result<Option<Vec<u8>>> {
    let Some(b) = c.gcd else { return Ok(None) };
    let n = b.end - b.body;
    if n > MAX_PAYLOAD {
        return Err(invalid("embedded GCD box too large"));
    }
    let mut payload = vec![0; n as usize];
    file.seek(SeekFrom::Start(b.body))?;
    file.read_exact(&mut payload)?;
    unpack(&payload).map(Some)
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
    let mut file = File::open(source)?;
    let c = scan(&mut file)?;
    let previous = read_embedded(&mut file, &c)?;
    match (gcd, previous.as_deref()) {
        (Some(wanted), Some(old)) if old != wanted => {
            return Err(invalid(
                "different GCD already embedded; extract it before replacing",
            ));
        }
        (None, None) => return Err(invalid("no embedded GCD to remove")),
        _ => {}
    }
    let payload = gcd.map(pack).transpose()?;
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
    finish(out, output)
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
