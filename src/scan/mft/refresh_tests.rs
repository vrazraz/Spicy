use super::*;
use crate::scan::mft_tests::{name, record, reference, stream as data};
use std::io::Cursor;

fn put(v: &mut [u8], id: usize, bytes: Vec<u8>) {
    let off = (1 + id) * 1024;
    v[off..off + 1024].copy_from_slice(&bytes);
}

fn fixture() -> (Cursor<Vec<u8>>, Layout, cache::Cache) {
    let mut v = vec![0; 301 * 1024];
    put(
        &mut v,
        0,
        record(0, 1, 0, &[data(300 * 1024, &[0x12, 44, 1, 1, 0])]),
    );
    put(&mut v, 5, record(5, 3, 0, &[]));
    put(
        &mut v,
        16,
        record(16, 3, 0, &[name(reference(5), "dir", 1)]),
    );
    put(
        &mut v,
        270,
        record(
            270,
            1,
            0,
            &[name(reference(16), "old", 1), data(9000, &[0])],
        ),
    );
    let mut src = Cursor::new(v);
    let g = volume::Geometry {
        cluster: 1024,
        record: 1024,
        sector: 512,
        start: 1,
        clusters: 301,
        valid: Some(300 * 1024),
    };
    let layout = Layout::load(&mut src, &g).unwrap();
    let mut index = stream(
        &mut src,
        layout.clone(),
        "test".into(),
        &AtomicBool::new(false),
        &mut |_, _, _| {},
        true,
    )
    .unwrap();
    let batches = index.retained.take().unwrap();
    assert_eq!(batches.len(), 2);
    let mut tree = index.finish(&AtomicBool::new(false), |_| panic!()).unwrap();
    let names = tree.names.share();
    (src, layout, cache::Cache { names, batches })
}

#[test]
fn refresh_replaces_only_dirty_batches_and_handles_tail_growth_and_deletion() {
    let (mut src, layout, mut cache) = fixture();
    let cancel = AtomicBool::new(false);
    // A read of the untouched first batch would encounter invalid data.
    src.get_mut()[17 * 1024] = b'X';
    put(
        src.get_mut(),
        270,
        record(
            270,
            1,
            0,
            &[name(reference(5), "new", 1), data(12345, &[0])],
        ),
    );
    put(
        src.get_mut(),
        299,
        record(
            299,
            1,
            0,
            &[name(reference(16), "other", 1), data(7200, &[0])],
        ),
    );
    let mut update = |src: &mut Cursor<Vec<u8>>, dirty| {
        refresh::rebuild(src, &layout, "test".into(), &mut cache, dirty, &cancel)
            .unwrap()
            .finish(&cancel, |_| panic!())
            .unwrap()
    };
    let tree = update(&mut src, [256].into());
    assert_eq!(tree.root().file_count, 2);
    assert_eq!(tree.total_size(), 19545);
    assert!(search::find(&tree, "old", &cancel).is_empty());
    assert_eq!(search::find(&tree, "new", &cancel).len(), 1);
    put(src.get_mut(), 270, record(270, 0, 0, &[]));
    let tree = update(&mut src, [256].into());
    assert_eq!(tree.total_size(), 7200);
    assert_eq!(update(&mut src, Default::default()).total_size(), 7200);
}

#[test]
fn refresh_rejects_bad_offsets_split_records_and_cancellation() {
    let (mut src, layout, mut cache) = fixture();
    for (batch, cancel) in [(512, false), (0, true)] {
        assert!(refresh::rebuild(
            &mut src,
            &layout,
            "test".into(),
            &mut cache,
            [batch].into(),
            &AtomicBool::new(cancel)
        )
        .is_err());
    }
    put(
        src.get_mut(),
        271,
        record(271, 1, reference(270), &[data(4200, &[0])]),
    );
    assert!(refresh::rebuild(
        &mut src,
        &layout,
        "test".into(),
        &mut cache,
        [256].into(),
        &AtomicBool::new(false)
    )
    .is_err());
}

#[test]
fn retained_links_do_not_keep_a_second_copy_of_names() {
    let (mut src, layout, _) = fixture();
    let cancel = AtomicBool::new(false);
    for id in 17..256 {
        let file_name = format!("{}-{id}", "файл".repeat(16));
        let size = if id % 2 == 0 { 250 } else { 9_000_000_000 };
        put(
            src.get_mut(),
            id,
            record(
                id as u32,
                1,
                0,
                &[name(reference(16), &file_name, 1), data(size, &[0])],
            ),
        );
    }
    let index = stream(
        &mut src,
        layout,
        "test".into(),
        &cancel,
        &mut |_, _, _| {},
        true,
    )
    .unwrap();
    let bytes: usize = index
        .retained
        .as_ref()
        .unwrap()
        .values()
        .map(|b| b.memory())
        .sum();
    // Two batch headers and 241 entries. Even the UTF-8 names alone would
    // take over 30 KiB if the session duplicated them.
    assert!(bytes <= 6 * 1024, "retained {bytes} bytes");
}

#[test]
fn cached_tree_keeps_high_sequence_numbers_hard_links_and_wide_sizes() {
    let (mut src, layout, _) = fixture();
    let cancel = AtomicBool::new(false);
    let mut dir = record(16, 3, 0, &[name(reference(5), "группа", 1)]);
    dir[16..18].copy_from_slice(&u16::MAX.to_le_bytes());
    put(src.get_mut(), 16, dir);
    let parent = (0xffff << 48) | 16;
    put(
        src.get_mut(),
        17,
        record(
            17,
            1,
            0,
            &[
                name(parent, "большой", 1),
                name(reference(5), "дубликат", 1),
                data(9_000_000_000, &[0]),
            ],
        ),
    );
    put(
        src.get_mut(),
        18,
        record(18, 1, 0, &[name(parent, "tiny", 1), data(1234, &[0])]),
    );
    put(
        src.get_mut(),
        270,
        record(270, 1, 0, &[name(parent, "последний", 1), data(9876, &[0])]),
    );
    let mut index = stream(
        &mut src,
        layout.clone(),
        "test".into(),
        &cancel,
        &mut |_, _, _| {},
        true,
    )
    .unwrap();
    let batches = index.retained.take().unwrap();
    let mut first = index.finish(&cancel, |_| panic!()).unwrap();
    let mut cache = cache::Cache {
        names: first.names.share(),
        batches,
    };
    let next = refresh::rebuild(
        &mut src,
        &layout,
        "test".into(),
        &mut cache,
        Default::default(),
        &cancel,
    )
    .unwrap()
    .finish(&cancel, |_| panic!())
    .unwrap();
    for tree in [&first, &next] {
        assert_eq!(tree.root().file_count, 4);
        assert_eq!(tree.total_size(), 18_000_011_110);
        assert_eq!(search::find(tree, "группа", &cancel)[0].size, 9_000_011_110);
        assert_eq!(
            search::find(tree, "дубликат", &cancel)[0].size,
            9_000_000_000
        );
        assert!(search::find(tree, "tiny", &cancel).is_empty());
    }
    assert_eq!(
        first.name(first.dirs[1].name).as_ptr(),
        next.name(next.dirs[1].name).as_ptr()
    );
}
