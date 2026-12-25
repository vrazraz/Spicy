use super::*;
use std::io::Cursor;

const KIB: usize = 1024;
const MIB: usize = 1024 * KIB;
const RECORDS: usize = 12 * KIB;

fn geometry() -> Geometry {
    Geometry {
        cluster: KIB as u64,
        record: KIB,
        sector: 512,
        start: 16,
        clusters: 16384,
        valid: Some((RECORDS * KIB) as u64),
    }
}

// The two halves of the bitmap occupy clusters 2 and 8. Bit 8193 is
// deliberately set in the second run to catch physically contiguous reads.
fn fragmented() -> (Cursor<Vec<u8>>, Vec<u8>) {
    let mut disk = vec![0u8; 9 * KIB];
    disk[2 * KIB] = 0x21; // MFT and root
    disk[8 * KIB] = 2;
    let mut attr = vec![0u8; 72];
    attr[0] = 0xb0;
    attr[4] = 72;
    attr[8] = 1;
    attr[24] = 1;
    attr[32] = 64;
    attr[40..48].copy_from_slice(&2048u64.to_le_bytes());
    attr[48..56].copy_from_slice(&1536u64.to_le_bytes());
    attr[56..64].copy_from_slice(&1536u64.to_le_bytes());
    attr[64..71].copy_from_slice(&[0x11, 1, 2, 0x11, 1, 6, 0]);
    (Cursor::new(disk), attr)
}

#[test]
fn a_record_after_a_free_span_uses_its_original_mft_ordinal() {
    let (mut disk, attr) = fragmented();
    let g = geometry();
    let gaps = bitmap::gaps(&mut disk, &g, &attr).unwrap();
    assert_eq!(
        gaps,
        [
            2 * MIB as u64..8 * MIB as u64,
            10 * MIB as u64..12 * MIB as u64
        ]
    );
    let layout = Layout {
        runs: Vec::new(),
        length: g.valid.unwrap(),
        record: g.record,
        gaps,
    };
    let reads: Vec<_> = layout.read_ranges().collect();
    assert_eq!(reads, [0..2 * MIB as u64, 8 * MIB as u64..10 * MIB as u64]);
    assert_eq!(reads[1].start / KIB as u64 + 1, 8193);
    assert_eq!(layout.read_len(), 4 * MIB as u64);
}

#[test]
fn bitmap_must_cover_all_records_and_have_consistent_geometry() {
    for (at, byte) in [
        (8, 2),
        (9, 1),
        (12, 1),
        (16, 1),
        (24, 2),
        (32, 90),
        (41, 0),
        (49, 4),
        (57, 4),
        (64, 1),
        (67, 0x99),
    ] {
        let (mut disk, mut attr) = fragmented();
        attr[at] = byte;
        assert!(
            bitmap::gaps(&mut disk, &geometry(), &attr).is_err(),
            "offset {at}"
        );
    }
    let (mut disk, attr) = fragmented();
    disk.get_mut()[2 * KIB] = 1; // inconsistent root allocation
    assert!(bitmap::gaps(&mut disk, &geometry(), &attr).is_err());
    disk.get_mut()[2 * KIB] = 0x21;
    disk.get_mut().truncate(8 * KIB + 511);
    assert!(bitmap::gaps(&mut disk, &geometry(), &attr).is_err());
}

#[test]
fn dense_tables_and_offline_images_are_always_read_in_full() {
    let (mut disk, attr) = fragmented();
    let mut g = geometry();
    g.valid = None;
    assert!(bitmap::gaps(&mut disk, &g, &attr).unwrap().is_empty());
    disk.get_mut().fill(255);
    assert!(bitmap::gaps(&mut disk, &geometry(), &attr)
        .unwrap()
        .is_empty());
}

#[test]
fn stale_hint_or_missing_driver_confirmation_forces_a_full_read() {
    let (mut disk, attr) = fragmented();
    let g = geometry();
    let gaps = bitmap::gaps(&mut disk, &g, &attr).unwrap();
    let layout = Layout {
        runs: Vec::new(),
        length: g.valid.unwrap(),
        record: g.record,
        gaps,
    };
    // A live allocation at slot 2048 contradicts the hint. The partial scan
    // must be discarded even though its decoder reported success.
    for reported in [Some(2048), None] {
        let mut reads = Vec::new();
        let result = layout
            .clone()
            .checked(
                &mut disk,
                &AtomicBool::new(false),
                |_, plan| {
                    reads.push(plan.read_len());
                    Ok(plan.read_len())
                },
                |_, _, _| reported,
            )
            .unwrap();
        assert_eq!(reads, [4 * MIB as u64, 12 * MIB as u64]);
        assert_eq!(result, 12 * MIB as u64);
    }
    let result = layout
        .checked(
            &mut disk,
            &AtomicBool::new(false),
            |_, plan| Ok(plan.read_len()),
            |_, pos, _| match pos {
                8191 => Some(5),
                12287 => Some(8193),
                _ => None,
            },
        )
        .unwrap();
    assert_eq!(result, 4 * MIB as u64);
}

// Two physical $MFT extents, with the extent boundary inside a free span.
// A file after that span references its directory by the original ordinal.
fn sparse_disk() -> Cursor<Vec<u8>> {
    let (mut disk, bitmap) = fragmented();
    let bytes = disk.get_mut();
    bytes.resize(13 * MIB, 0);
    bytes[8 * KIB] = 6; // records 8193 and 8194
    let mut put = |slot: usize, flags: u8, attrs: &[u8]| {
        let at = (16 + slot + if slot >= 6144 { 256 } else { 0 }) * KIB;
        let b = &mut bytes[at..at + KIB];
        b[..4].copy_from_slice(b"FILE");
        b[4] = 48;
        b[6] = 3;
        b[16] = 1;
        b[20] = 56;
        b[22] = flags;
        b[24..28].copy_from_slice(&(64 + attrs.len() as u32).to_le_bytes());
        b[48] = 42;
        b[510] = 42;
        b[1022] = 42;
        b[56..56 + attrs.len()].copy_from_slice(attrs);
        b[56 + attrs.len()..60 + attrs.len()].fill(255);
    };
    let mut data = vec![0u8; 80];
    data[0] = 0x80;
    data[4] = 80;
    data[8] = 1;
    data[24..32].copy_from_slice(&12287u64.to_le_bytes());
    data[32] = 64;
    data[48..56].copy_from_slice(&(12 * MIB as u64).to_le_bytes());
    data[64..74].copy_from_slice(&[0x12, 0, 0x18, 16, 0x22, 0, 0x18, 0, 0x19, 0]);
    data.extend(bitmap);
    put(0, 1, &data);
    put(5, 3, &[]);
    let mut link = vec![0u8; 96];
    link[0] = 0x30;
    link[4] = 96;
    link[16] = 68;
    link[20] = 24;
    link[24..32].copy_from_slice(&((1u64 << 48) | 5).to_le_bytes());
    link[88] = 1;
    link[89] = 1;
    link[90] = b'd';
    put(8193, 3, &link);
    link[24..32].copy_from_slice(&((1u64 << 48) | 8193).to_le_bytes());
    link[90] = b'f';
    let mut file = vec![0u8; 32];
    file[0] = 0x80;
    file[4] = 32;
    file[16] = 5;
    file[20] = 24;
    link.extend(file);
    put(8194, 1, &link);
    disk
}

#[test]
fn skipping_and_retrying_preserve_the_late_directory_and_its_file() {
    let mut disk = sparse_disk();
    for scenario in ["valid", "stale", "malformed", "missing"] {
        match scenario {
            "stale" => disk.get_mut()[8 * KIB] = 0, // contradictory free bits
            "malformed" => disk.get_mut()[16 * KIB + 56 + 80 + 64] = 0xff,
            "missing" => disk.get_mut()[16 * KIB + 56 + 80..16 * KIB + 56 + 84].fill(255),
            _ => {}
        }
        let cancel = AtomicBool::new(false);
        let layout = Layout::load(&mut disk, &geometry()).unwrap();
        let mut reads = Vec::new();
        let index = layout
            .checked(
                &mut disk,
                &cancel,
                |source, plan| {
                    reads.push(plan.read_len());
                    super::super::stream(
                        source,
                        plan,
                        "test".into(),
                        &cancel,
                        &mut |_, _, _| {},
                        false,
                    )
                },
                |_, end, _| if end >= 8194 { Some(8194) } else { Some(5) },
            )
            .unwrap();
        let tree = index
            .finish(&cancel, |_| panic!("unexpected lookup"))
            .unwrap();
        assert_eq!(
            (
                tree.root().dir_count,
                tree.root().file_count,
                tree.total_size()
            ),
            (1, 1, 5),
            "{scenario}"
        );
        match scenario {
            "valid" => assert_eq!(reads, [4 * MIB as u64]),
            "stale" => assert_eq!(reads, [2 * MIB as u64, 12 * MIB as u64]),
            _ => assert_eq!(reads, [12 * MIB as u64]),
        }
    }
}
