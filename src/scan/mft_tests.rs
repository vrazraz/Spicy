use super::*;
use std::io::Cursor;
use std::sync::atomic::AtomicBool;

fn u16_at(b: &mut [u8], i: usize, n: u16) {
    b[i..i + 2].copy_from_slice(&n.to_le_bytes())
}
fn u32_at(b: &mut [u8], i: usize, n: u32) {
    b[i..i + 4].copy_from_slice(&n.to_le_bytes())
}
fn u64_at(b: &mut [u8], i: usize, n: u64) {
    b[i..i + 8].copy_from_slice(&n.to_le_bytes())
}
pub(super) fn reference(id: u64) -> u64 {
    (1 << 48) | id
}
fn resident(ty: u32, val: &[u8]) -> Vec<u8> {
    let len = (24 + val.len()).next_multiple_of(8);
    let mut b = vec![0; len];
    u32_at(&mut b, 0, ty);
    u32_at(&mut b, 4, len as u32);
    u32_at(&mut b, 16, val.len() as u32);
    u16_at(&mut b, 20, 24);
    b[24..24 + val.len()].copy_from_slice(val);
    b
}
pub(super) fn name(parent: u64, s: &str, ns: u8) -> Vec<u8> {
    let mut val = vec![0; 66];
    u64_at(&mut val, 0, parent);
    val[64] = s.encode_utf16().count() as u8;
    val[65] = ns;
    for c in s.encode_utf16() {
        val.extend(c.to_le_bytes())
    }
    resident(0x30, &val)
}
pub(super) fn stream(size: u64, runs: &[u8]) -> Vec<u8> {
    let len = (64 + runs.len()).next_multiple_of(8);
    let mut b = vec![0; len];
    u32_at(&mut b, 0, 0x80);
    u32_at(&mut b, 4, len as u32);
    b[8] = 1;
    u16_at(&mut b, 32, 64);
    u64_at(&mut b, 24, size.div_ceil(1024) - 1);
    u64_at(&mut b, 40, size.next_multiple_of(1024));
    u64_at(&mut b, 48, size);
    u64_at(&mut b, 56, size);
    b[64..64 + runs.len()].copy_from_slice(runs);
    b
}

pub(super) fn record(id: u32, flags: u16, base: u64, attrs: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0; 1024];
    b[..4].copy_from_slice(b"FILE");
    u16_at(&mut b, 4, 48);
    u16_at(&mut b, 6, 3);
    u16_at(&mut b, 16, 1);
    u16_at(&mut b, 18, 1);
    u16_at(&mut b, 20, 56);
    u16_at(&mut b, 22, flags);
    u32_at(&mut b, 28, 1024);
    u64_at(&mut b, 32, base);
    u32_at(&mut b, 44, id);
    let mut at = 56;
    for a in attrs {
        b[at..at + a.len()].copy_from_slice(a);
        at += a.len();
    }
    u32_at(&mut b, at, u32::MAX);
    u32_at(&mut b, 24, at as u32 + 8);
    u16_at(&mut b, 48, 0xabcd);
    b.copy_within(510..512, 50);
    b.copy_within(1022..1024, 52);
    u16_at(&mut b, 510, 0xabcd);
    u16_at(&mut b, 1022, 0xabcd);
    b
}

// The second run starts at LCN 1, sixteen clusters BEFORE the first.
fn image() -> Vec<u8> {
    let mut v = vec![0; 33 * 1024];
    v[3..11].copy_from_slice(b"NTFS    ");
    u16_at(&mut v, 11, 512);
    v[13] = 2;
    u64_at(&mut v, 40, 66);
    u64_at(&mut v, 48, 17);
    v[64] = (-10i8) as u8;
    let mut put = |id: usize, r: Vec<u8>| {
        let start = if id < 16 { 17 + id } else { id - 15 } * 1024;
        v[start..start + 1024].copy_from_slice(&r);
    };
    put(
        0,
        record(
            0,
            1,
            0,
            &[stream(32 * 1024, &[0x11, 16, 17, 0x11, 16, 0xf0, 0])],
        ),
    );
    put(5, record(5, 3, 0, &[name(reference(5), ".", 1)]));
    put(
        16,
        record(
            16,
            1,
            0,
            &[
                name(reference(22), "данные", 1),
                name(reference(22), "SHORT~1", 2),
                stream(5_000_000_000, &[0]),
            ],
        ),
    );
    put(
        17,
        record(
            17,
            1,
            0,
            &[name(reference(5), "tiny", 1), resident(0x80, b"12345")],
        ),
    );
    put(
        18,
        record(
            18,
            0,
            0,
            &[name(reference(5), "deleted", 1), stream(8888, &[0])],
        ),
    );
    put(
        19,
        record(
            19,
            1,
            0,
            &[
                name(reference(5), "link", 1),
                resident(0xc0, &[0; 8]),
                stream(9000, &[0]),
            ],
        ),
    );
    put(
        20,
        record(
            20,
            1,
            0,
            &[
                name(reference(5), "big", 3),
                name(reference(22), "hardlink", 1),
                stream(8192, &[0]),
            ],
        ),
    );
    put(
        21,
        record(
            21,
            1,
            0,
            &[name(reference(5), "split", 0), resident(0x20, &[])],
        ),
    );
    put(22, record(22, 3, 0, &[name(reference(5), "folder", 1)]));
    put(23, record(23, 1, reference(21), &[stream(4096, &[0])]));
    put(
        24,
        record(
            24,
            1,
            0,
            &[name(22 | (2 << 48), "stale", 1), stream(9999, &[0])],
        ),
    );
    v
}
fn parse(v: Vec<u8>) -> Result<FsTree, String> {
    mft::image(
        &mut Cursor::new(v),
        &AtomicBool::new(false),
        &mut |_, _, _| {},
    )
}

#[test]
fn layout_follows_mft_attribute_list_into_extension() {
    let mut v = image();
    let mut list = vec![0; 32];
    u32_at(&mut list, 0, 0x80);
    u16_at(&mut list, 4, 32);
    u64_at(&mut list, 8, 16);
    u64_at(&mut list, 16, reference(12));
    let mut base = stream(32 * 1024, &[0x11, 16, 17, 0]);
    u64_at(&mut base, 24, 15);
    let mut ext = stream(32 * 1024, &[0x11, 16, 1, 0]);
    u64_at(&mut ext, 16, 16);
    v[17 * 1024..18 * 1024].copy_from_slice(&record(0, 1, 0, &[resident(0x20, &list), base]));
    v[29 * 1024..30 * 1024].copy_from_slice(&record(12, 1, reference(0), &[ext]));
    assert_eq!(parse(v.clone()).unwrap().total_size(), 5_000_020_485);
    // Stale sequence number: an unrelated record must never provide mappings.
    u16_at(&mut v, 29 * 1024 + 16, 2);
    assert!(parse(v).is_err());
}

#[test]
fn missing_data_in_a_split_file_is_not_silently_counted_as_empty() {
    let mut v = image();
    v[8 * 1024..9 * 1024].fill(0);
    assert!(parse(v).is_err());
}

#[test]
fn missing_stream_in_ntfs_metadata_does_not_discard_the_users_tree() {
    // Record 11 ($Extend) is outside the scanned directory tree. Its files can
    // have named streams but no ordinary DATA attribute.
    let mut v = image();
    let mut named = stream(8192, &[0]);
    named[9] = 1;
    let r = record(
        25,
        1,
        0,
        &[
            name(reference(11), "$UsnJrnl", 1),
            resident(0x20, &[]),
            named,
        ],
    );
    v[10 * 1024..11 * 1024].copy_from_slice(&r);
    let tree = parse(v).unwrap();
    assert_eq!(
        (
            tree.root().file_count,
            tree.root().dir_count,
            tree.total_size()
        ),
        (5, 1, 5_000_020_485)
    );
}

#[test]
fn unresolved_file_below_an_excluded_subtree_is_irrelevant() {
    let mut v = image();
    let junction = record(
        25,
        3,
        0,
        &[name(reference(5), "junction", 1), resident(0xc0, &[0; 8])],
    );
    let child = record(26, 3, 0, &[name(reference(25), "child", 1)]);
    let missing = record(
        27,
        1,
        0,
        &[name(reference(26), "split", 1), resident(0x20, &[])],
    );
    v[10 * 1024..11 * 1024].copy_from_slice(&junction);
    v[11 * 1024..12 * 1024].copy_from_slice(&child);
    v[12 * 1024..13 * 1024].copy_from_slice(&missing);
    assert_eq!(parse(v).unwrap().total_size(), 5_000_020_485);
}

#[test]
fn unresolved_hard_link_is_checked_after_split_directories_are_attached() {
    let mut v = image();
    let folder = record(
        25,
        3,
        0,
        &[name(reference(5), "nested", 1), resident(0x20, &[])],
    );
    let missing = record(
        26,
        1,
        0,
        &[
            name(reference(11), "hidden", 1),
            name(reference(25), "visible", 1),
            resident(0x20, &[]),
        ],
    );
    v[10 * 1024..11 * 1024].copy_from_slice(&folder);
    v[11 * 1024..12 * 1024].copy_from_slice(&missing);
    assert!(parse(v).is_err());
}

#[cfg(windows)]
#[test]
fn metadata_lookup_by_file_reference_reads_only_the_length() {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
    };
    let file = std::fs::File::open("Cargo.toml").unwrap();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info).unwrap() };
    let id = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    assert_eq!(
        mft::file_size_by_id(&file, id).unwrap(),
        file.metadata().unwrap().len()
    );
}

#[test]
fn multi_block_read_and_early_failure_release_the_reader() {
    // A contiguous table spanning three read buffers.
    let mut v = image();
    let n = 16390usize;
    v.resize((n + 17) * 1024, 0);
    u64_at(&mut v, 40, ((n + 17) * 2) as u64);
    let r = record(
        0,
        1,
        0,
        &[stream(n as u64 * 1024, &[0x12, 0x06, 0x40, 17, 0])],
    );
    v[17 * 1024..18 * 1024].copy_from_slice(&r);
    let file = record(
        16389,
        1,
        0,
        &[name(reference(5), "tail", 1), stream(4096, &[0])],
    );
    v[(n + 16) * 1024..].copy_from_slice(&file);
    assert_eq!(parse(v.clone()).unwrap().total_size(), 4096);
    v[33 * 1024..34 * 1024].copy_from_slice(&file);
    v[33 * 1024 + 510] = 0;
    assert!(parse(v).is_err());
}

#[test]
fn skip_alternate_stream_and_reparse_subtree() {
    let mut v = image();
    let mut ads = stream(99999, &[0]);
    ads[9] = 1;
    let r = record(
        25,
        1,
        0,
        &[name(reference(5), "ads", 1), resident(0x80, b"xy"), ads],
    );
    v[10 * 1024..11 * 1024].copy_from_slice(&r);
    let r = record(
        22,
        3,
        0,
        &[name(reference(5), "junction", 1), resident(0xc0, &[0; 8])],
    );
    v[7 * 1024..8 * 1024].copy_from_slice(&r);
    let t = parse(v).unwrap();
    assert_eq!(
        (t.root().file_count, t.root().dir_count, t.total_size()),
        (4, 0, 12295)
    );
}

#[test]
fn fragmented_mft_extension_record_hardlinks_and_dos_alias() {
    let t = parse(image()).unwrap();
    assert_eq!(
        (t.root().file_count, t.root().dir_count, t.root().size),
        (5, 1, 5_000_020_485)
    );
    assert_eq!(
        (t.root().tiny_files_count, t.root().tiny_files_size),
        (1, 5)
    );
    let p = NodePath::from_raw_steps(vec![0, 0]);
    assert_eq!(t.name(p.resolve(&t).unwrap().name_id()), "данные");
}

#[test]
fn torn_records_and_bad_mapping_do_not_report_success() {
    let mut v = image();
    v[1024 + 510] = 0;
    assert!(parse(v).is_err());
    let mut v = image();
    v[17 * 1024 + 56 + 64] = 0x19;
    assert!(parse(v).is_err());
    let mut v = image();
    v.truncate(20 * 1024);
    assert!(parse(v).is_err());
    let mut v = image();
    u32_at(&mut v, 1024 + 60, u32::MAX);
    assert!(parse(v).is_err());
}

#[test]
fn path_components_cannot_escape_the_parent() {
    let mut v = image();
    v[1024..2048].copy_from_slice(&record(
        16,
        1,
        0,
        &[name(reference(5), r"..\escape", 1), stream(4096, &[0])],
    ));
    assert!(parse(v).is_err());
}

#[test]
fn cancelled_image_does_not_finish() {
    assert!(mft::image(
        &mut Cursor::new(image()),
        &AtomicBool::new(true),
        &mut |_, _, _| {}
    )
    .is_err());
}

#[test]
#[ignore = "set SPACI_TEST_IMAGE to ntfs-0.4.0/testdata/testfs1"]
fn mkntfs_volume() {
    let mut source = std::fs::File::open(std::env::var_os("SPACI_TEST_IMAGE").unwrap()).unwrap();
    let t = mft::image(&mut source, &AtomicBool::new(false), &mut |_, _, _| {}).unwrap();
    assert_eq!(
        (t.root().file_count, t.root().dir_count, t.root().size),
        (4, 513, 501010)
    );
}
