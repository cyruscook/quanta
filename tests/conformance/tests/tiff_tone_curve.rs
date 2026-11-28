mod common;

use std::{collections::BTreeMap, fs};

use common::{ProcessEnvironment, Transport, fixture, sha256};
use quanta_service::Command;
use serde_json::{Value, json};

#[tokio::test]
async fn tone_curve_and_linear_tiff_delivery_match_across_transports() {
    let chart: Value =
        serde_json::from_slice(&fs::read(fixture("linear-tiff/cases.json")).unwrap()).unwrap();
    let input = fixture("linear-tiff/linear-rgb16-little.tiff");
    assert_eq!(
        sha256(&fs::read(&input).unwrap()),
        chart["cases"][0]["sha256"]
    );

    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("curve.quanta");
    let destination = temp.path().join("output.tiff");
    let config = ProcessEnvironment::default();
    let mut reference = None;
    for transport in [Transport::Cli, Transport::Mcp] {
        let opened = transport
            .call(
                Command::Open,
                json!({
                    "document": document, "source": input,
                    "plane": chart["request"]["plane"],
                    "interpretation": chart["request"]["interpretation"],
                }),
                &config,
            )
            .await
            .success();
        let head = &opened["head"];
        assert_eq!(
            opened["source"]["identity"]["interpretation"]["domain"],
            "scene_linear"
        );
        let described = transport
            .call(
                Command::Describe,
                json!({
                    "document": document, "operation": "tone_curve", "version": 1
                }),
                &config,
            )
            .await
            .success();
        assert_eq!(described["operation"]["type"], "tone_curve");

        let candidate = transport
            .call(
                Command::Apply,
                json!({
                    "document": document, "base_revision": head,
                    "edits": [{"action": "insert", "node": {
                        "id": "curve", "type": "tone_curve", "version": 1,
                        "params": {"points": [[0.0, 0.0], [0.5, 0.25], [1.0, 1.0]]}
                    }}]
                }),
                &config,
            )
            .await
            .success();
        let revision = &candidate["revision"]["id"];
        transport
            .call(
                Command::Save,
                json!({
                    "document": document, "revision": revision, "expected_head": head
                }),
                &config,
            )
            .await
            .success();
        let exported = transport
            .call(
                Command::Export,
                json!({
                    "document": document, "revision": revision, "destination": destination,
                    "format": "tiff", "bit_depth": 16, "profile": "linear_srgb",
                    "alpha_handling": "straight", "compression": "none",
                    "metadata": "color_only"
                }),
                &config,
            )
            .await
            .success();
        let bytes = fs::read(&destination).unwrap();
        assert_eq!(exported["digest"], sha256(&bytes));
        assert_eq!(exported["format"], "tiff");
        assert_eq!(exported["bit_depth"], 16);
        assert_eq!(exported["width"], 2);
        assert_eq!(exported["height"], 3);

        let image = Tiff::read(&bytes);
        assert_eq!(image.numbers(256), [2]);
        assert_eq!(image.numbers(257), [3]);
        assert_eq!(image.numbers(258), [16, 16, 16, 16]);
        assert_eq!(image.numbers(259), [1]);
        assert_eq!(image.numbers(262), [2]);
        assert_eq!(image.optional_scalar(274, 1), 1);
        assert_eq!(image.numbers(277), [4]);
        assert_eq!(image.optional_scalar(284, 1), 1);
        assert_eq!(image.numbers(338), [2]);
        let icc = image.field(34675).1;
        assert_eq!(&icc[36..40], b"acsp");
        assert_eq!(&icc[16..20], b"RGB ");
        assert_eq!(exported["profile_digest"], sha256(icc));
        assert_eq!(exported["profile"], "scene-linear-srgb-v1");
        for tag in [306, 700, 33723, 34665, 34853] {
            assert!(
                !image.entries.contains_key(&tag),
                "unexpected metadata tag {tag}"
            );
        }

        let decoded = image.samples();
        // A 90 degree clockwise orientation moves source row 1 to the left column.
        let order = [3, 0, 4, 1, 5, 2];
        assert_eq!(decoded.len(), order.len() * 4);
        for (samples, source_index) in decoded.chunks_exact(4).zip(order) {
            for (channel, &actual) in samples[..3].iter().enumerate() {
                let input = chart["expected_rgb16"][source_index][channel]
                    .as_u64()
                    .unwrap() as u16;
                let expected = curve_sample(input);
                // The oracle interpolates rationally on the unsigned 16-bit sample grid.
                assert!(
                    actual.abs_diff(expected) <= 1,
                    "source index {source_index} channel {channel}: {actual} vs {expected}"
                );
            }
            assert_eq!(samples[3], u16::MAX);
        }

        let observation = (candidate, exported, bytes);
        if let Some(expected) = &reference {
            assert_eq!(&observation, expected);
        } else {
            reference = Some(observation);
        }
        fs::remove_file(&destination).unwrap();
        fs::remove_dir_all(&document).unwrap();
    }
}

fn curve_sample(input: u16) -> u16 {
    let scaled = u32::from(input);
    if input <= 32_767 {
        scaled.div_ceil(2) as u16
    } else {
        (3 * scaled - 65_535).div_ceil(2) as u16
    }
}

// Independent reader for the uncompressed, interleaved Classic TIFF fixture.
struct Tiff<'a> {
    bytes: &'a [u8],
    little_endian: bool,
    entries: BTreeMap<u16, &'a [u8]>,
}

impl<'a> Tiff<'a> {
    fn read(bytes: &'a [u8]) -> Self {
        let little_endian = match &bytes[..2] {
            b"II" => true,
            b"MM" => false,
            _ => panic!("invalid TIFF byte order marker"),
        };
        let mut image = Self {
            bytes,
            little_endian,
            entries: BTreeMap::new(),
        };
        assert_eq!(image.short(&bytes[2..]), 42);
        let offset = image.long(&bytes[4..]) as usize;
        let count = usize::from(image.short(&bytes[offset..]));
        let directory_end = offset + 2 + count * 12;
        assert_eq!(
            image.long(&bytes[directory_end..]),
            0,
            "TIFF has multiple IFDs"
        );
        for entry in bytes[offset + 2..directory_end].chunks_exact(12) {
            let tag = image.short(entry);
            assert!(image.entries.insert(tag, entry).is_none());
        }
        image
    }

    fn short(&self, bytes: &[u8]) -> u16 {
        let bytes = bytes[..2].try_into().unwrap();
        if self.little_endian {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        }
    }

    fn long(&self, bytes: &[u8]) -> u32 {
        let bytes = bytes[..4].try_into().unwrap();
        if self.little_endian {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        }
    }

    fn field(&self, tag: u16) -> (u16, &'a [u8]) {
        let entry = self.entries[&tag];
        let kind = self.short(&entry[2..]);
        let component_bytes = match kind {
            1 | 2 | 7 => 1,
            3 => 2,
            4 => 4,
            _ => panic!("unsupported tag type {kind} for {tag}"),
        };
        let length = self.long(&entry[4..]) as usize * component_bytes;
        let field = if length <= 4 {
            &entry[8..8 + length]
        } else {
            let offset = self.long(&entry[8..]) as usize;
            &self.bytes[offset..offset + length]
        };
        (kind, field)
    }

    fn numbers(&self, tag: u16) -> Vec<u32> {
        let (kind, bytes) = self.field(tag);
        match kind {
            3 => bytes
                .chunks_exact(2)
                .map(|word| self.short(word).into())
                .collect(),
            4 => bytes.chunks_exact(4).map(|word| self.long(word)).collect(),
            _ => panic!("tag {tag} must be SHORT or LONG"),
        }
    }

    fn optional_scalar(&self, tag: u16, default: u32) -> u32 {
        if !self.entries.contains_key(&tag) {
            return default;
        }
        let values = self.numbers(tag);
        assert_eq!(values.len(), 1);
        values[0]
    }

    fn samples(&self) -> Vec<u16> {
        let offsets = self.numbers(273);
        let counts = self.numbers(279);
        assert_eq!(offsets.len(), counts.len());
        offsets
            .into_iter()
            .zip(counts)
            .flat_map(|(offset, size)| {
                assert_eq!(size % 2, 0);
                self.bytes[offset as usize..(offset + size) as usize]
                    .chunks_exact(2)
                    .map(|sample| self.short(sample))
            })
            .collect()
    }
}
