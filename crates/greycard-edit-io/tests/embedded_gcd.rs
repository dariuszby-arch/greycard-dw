use std::fs;

use greycard_core::picture::decode_picture;
use greycard_edit::{
    Adjustment, Edit, Placement, Sidecar,
    brush::Stroke,
    mask::{Component, Shape},
    retouch::Patch,
};
use greycard_edit_io::{embedded_gcd, on_disk};

// 8x8 test pattern, generated with ffmpeg's synthetic testsrc and
// libjxl lossless. The codestream is wrapped in a standard container.
const CODESTREAM: &[u8] = &[
    0xff, 0x0a, 0x41, 0x40, 0x24, 0x08, 0x04, 0x01, 0x00, 0xfc, 0x00, 0x4b, 0x28, 0x34, 0x16, 0xfe,
    0xa6, 0xa0, 0x20, 0xe1, 0x04, 0x19, 0xde, 0x37, 0xa1, 0x2e, 0x10, 0x03, 0xc0, 0x00, 0xfa, 0x9f,
    0x7f, 0xff, 0xf3, 0xff, 0xfd, 0xfc, 0xd7, 0xf7, 0xff, 0x1a, 0x82, 0x07, 0x82, 0x62, 0x82, 0x07,
    0x02, 0x8a, 0x3a, 0xf7, 0x92, 0xbf, 0x5f, 0xb4, 0xa2, 0xef, 0x43, 0xef, 0x00, 0x00, 0x00, 0xc1,
    0xe2, 0xea, 0xea, 0x6b, 0x74, 0xb7, 0x76, 0x33, 0x12, 0x00,
];

#[test]
fn actual_sidecar_with_masks_versions_and_history_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.jxl");
    let archive = dir.path().join("archive.jxl");

    let mut image = b"\0\0\0\x0cJXL \r\n\x87\n\0\0\0\x14ftypjxl \0\0\0\0jxl ".to_vec();
    image.extend_from_slice(&((CODESTREAM.len() + 8) as u32).to_be_bytes());
    image.extend_from_slice(b"jxlc");
    image.extend_from_slice(CODESTREAM);
    fs::write(&source, &image).unwrap();

    let mut sidecar = Sidecar::starting_at(&Edit::for_picture_neutral());
    let mut edit = sidecar.current().clone();
    let mut adj = Adjustment {
        id: 12,
        name: "brush and sky".into(),
        ..Adjustment::default()
    };
    adj.mask.components.push(Component {
        shape: Shape::Brush {
            strokes: vec![Stroke {
                points: vec![[0.25, 0.3], [0.5, 0.6]],
                ..Stroke::default()
            }],
        },
        ..Component::default()
    });
    adj.mask.components.push(Component {
        shape: Shape::Sky { picks: vec![] },
        ..Component::default()
    });
    adj.opacity = 0.5;
    edit.adjustments.push(adj);
    edit.retouch.patches.push(Patch {
        id: 13,
        points: vec![[0.3, 0.2]],
        source: Some([0.1, 0.2]),
        ..Patch::default()
    });
    edit.light.exposure = 1.0;
    assert!(sidecar.record(edit.clone()));
    edit.light.exposure = 2.0;
    assert!(sidecar.record(edit));
    let version = sidecar.new_version(None, Some("alternate")).unwrap();
    sidecar.meta.rating = 3;
    sidecar.save_unchecked(&source, Placement::Beside).unwrap();

    let gcd_path = Sidecar::path_for(&source);
    let bytes = fs::read(&gcd_path).unwrap();
    let expected = Sidecar::load_as_file(&source).unwrap().unwrap();
    embedded_gcd::embed(&source, &archive, &bytes).unwrap();
    // Existing readers are unaffected: an archive is not an edit that
    // should silently be applied to an already-rendered export.
    assert!(Sidecar::load_as_file(&archive).unwrap().is_none());
    assert_eq!(fs::read(&gcd_path).unwrap(), bytes);

    let extracted = Sidecar::path_for(&archive);
    embedded_gcd::extract(&archive, &extracted).unwrap();
    assert_eq!(fs::read(&extracted).unwrap(), bytes);
    let (reopened, trouble) = on_disk::read_sidecar_said(&archive, on_disk::Lift::Left);
    assert!(trouble.is_none());
    assert_eq!(
        reopened.current().adjustments,
        expected.current().adjustments
    );
    assert_eq!(reopened.current().retouch, expected.current().retouch);
    assert_eq!(reopened.current().light.exposure, 2.0);
    assert_eq!(reopened.history.len(), expected.history.len());
    assert!(reopened.version(&version).is_some());
    assert_eq!(reopened.meta.rating, 3);

    let before = decode_picture(&image).unwrap();
    let after = decode_picture(&fs::read(&archive).unwrap()).unwrap();
    assert_eq!(before.image, after.image);
    assert_eq!(before.bits, after.bits);
    assert_eq!(before.space, after.space);
    let restored = dir.path().join("restored.jxl");
    embedded_gcd::remove(&archive, &restored).unwrap();
    assert_eq!(fs::read(restored).unwrap(), image);
}

#[test]
fn bare_jxl_live_migration_preserves_exact_codestream_and_decoded_samples() {
    use embedded_gcd::{LiveMode, LiveResult};
    let d = tempfile::tempdir().unwrap();
    let photo = d.path().join("bare.jxl");
    fs::write(&photo, CODESTREAM).unwrap();
    let mut sidecar = Sidecar::starting_at(&Edit::for_picture_neutral());
    let mut edit = sidecar.current().clone();
    edit.light.exposure = 0.7;
    sidecar.record(edit);
    sidecar.save_unchecked(&photo, Placement::Beside).unwrap();
    let gcd = fs::read(Sidecar::path_for(&photo)).unwrap();
    assert_eq!(
        embedded_gcd::mirror_live(&photo, Placement::Beside, LiveMode::Embedded).unwrap(),
        LiveResult::EmbeddedSaved
    );
    let after = fs::read(&photo).unwrap();
    assert!(after.ends_with(CODESTREAM));
    assert_eq!(embedded_gcd::read(&photo).unwrap().unwrap(), gcd);
    assert_eq!(
        decode_picture(CODESTREAM).unwrap().image,
        decode_picture(&after).unwrap().image
    );
    fs::remove_file(Sidecar::path_for(&photo)).unwrap();
    assert_eq!(
        embedded_gcd::prepare_live(&photo, Placement::Beside, LiveMode::Embedded).unwrap(),
        LiveResult::ExternalRestored
    );
    assert_eq!(fs::read(Sidecar::path_for(&photo)).unwrap(), gcd);
}

#[test]
#[ignore = "96 MP fixture generated by the DW10 CI job"]
fn dw10_large_jxl_gcd_live_round_trip() {
    use embedded_gcd::{LiveMode, LiveResult};
    let source =
        std::path::PathBuf::from(std::env::var_os("GREYCARD_DW_LARGE_JXL").expect("fixture path"));
    let d = tempfile::tempdir_in(source.parent().unwrap()).unwrap();
    let photo = d.path().join("gcd-large.jxl");
    fs::copy(&source, &photo).unwrap();
    let mut sidecar = Sidecar::starting_at(&Edit::for_picture_neutral());
    let mut edit = sidecar.current().clone();
    edit.light.exposure = 0.5;
    sidecar.record(edit);
    sidecar.save_unchecked(&photo, Placement::Beside).unwrap();
    let gcd = fs::read(Sidecar::path_for(&photo)).unwrap();
    let started = std::time::Instant::now();
    assert_eq!(
        embedded_gcd::mirror_live(&photo, Placement::Beside, LiveMode::Embedded).unwrap(),
        LiveResult::EmbeddedSaved
    );
    println!(
        "DW10 96 MP GCD mirror: {:.3} s",
        started.elapsed().as_secs_f64()
    );
    assert_eq!(embedded_gcd::read(&photo).unwrap().unwrap(), gcd);
    let restored = d.path().join("restored.jxl");
    embedded_gcd::remove(&photo, &restored).unwrap();
    let before = fs::read(&source).unwrap();
    let after = fs::read(&restored).unwrap();
    if before.starts_with(&[0xff, 0x0a]) {
        assert_eq!(&after[40..], before);
    } else {
        assert_eq!(after, before);
    }
}
