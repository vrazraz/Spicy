use super::*;
use crate::scan::{self, Mode};
use egui::{Pos2, Rect};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

fn sample() -> FsTree {
    let folder = tempfile::tempdir().unwrap();
    for name in ["first", "second", "third", "fourth"] {
        let path = folder.path().join(name);
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("sample.tmp"), [1; 8192]).unwrap();
    }
    let mut tree = scan::run(
        folder.path(),
        Mode::Walk,
        &Default::default(),
        None,
        |_, _, _| {},
    )
    .unwrap()
    .tree;
    tree.display_root = r"C:\Example".into();
    tree
}

fn add(q: &mut Questions, tree: &FsTree, index: u32) {
    let item = Item::new(tree, &NodePath::root().push(index), 0, true).unwrap();
    q.add(item, index as usize, index.is_multiple_of(2));
}

fn response(name: &str) -> Explanation {
    Explanation {
        contents: name.to_string(),
        purpose: "example".into(),
        advice: "keep".into(),
        candidate: false,
    }
}

#[test]
fn answers_follow_paths_across_dive_back_reorder_and_unrelated_scans() {
    let mut tree = sample();
    let mut q = Questions::default();
    for i in 0..2 {
        add(&mut q, &tree, i);
        q.entries[i as usize].state = State::Answer(response("result"));
    }
    let root = NodePath::root();
    let view = root.push(0);
    let scan::ResolvedNode::Dir(id, _) = view.resolve(&tree).unwrap() else {
        panic!()
    };
    q.bind(&tree, &view, &sunburst::build_sunburst(&tree, id, None));
    assert_eq!(q.entries[0].anchor, Anchor::Hub);
    assert_eq!(q.entries[1].anchor, Anchor::Away);
    q.detach();
    let mut data = sunburst::build_sunburst(&tree, 0, None);
    data.segments.reverse();
    q.bind(&tree, &root, &data);
    for entry in &q.entries {
        let Anchor::Segment(i) = entry.anchor else {
            panic!()
        };
        assert_eq!(data.segments[i].path.full_path(&tree), entry.path);
    }
    tree.display_root = r"D:\Different".into();
    q.bind(&tree, &root, &data);
    assert!(q.entries.iter().all(|e| e.anchor == Anchor::Away));
    q.cancel_pending();
    assert_eq!(q.entries.len(), 2);
}

#[test]
fn narrow_and_wide_question_columns_leave_the_chart_clickable() {
    let tree = sample();
    let mut q = Questions::default();
    for i in 0..4 {
        add(&mut q, &tree, i);
    }
    for (w, h) in [(752., 456.), (1092., 690.), (2440., 1290.), (752., 154.)] {
        let outer = Rect::from_min_size(Pos2::ZERO, vec2(w, h));
        let controls = Rect::from_min_max(outer.max - vec2(312., 60.), outer.max);
        let layout = q.layout(outer, controls);
        assert!(layout.chart.width() >= 440.);
        for lane in layout.lanes.iter().flatten() {
            assert!(lane.height() > 0.);
            assert!(!lane.intersects(controls));
            assert!(!lane.intersects(layout.chart));
        }
    }
}

fn receive(socket: &TcpStream) -> String {
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut r = BufReader::new(socket);
    let mut len = 0;
    loop {
        let mut line = String::new();
        assert!(r.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        if let Some(n) = line.to_lowercase().strip_prefix("content-length: ") {
            len = n.trim().parse().unwrap();
        }
    }
    let mut msg = vec![0; len];
    r.read_exact(&mut msg).unwrap();
    String::from_utf8(msg).unwrap()
}

#[test]
fn independent_requests_finish_out_of_order_and_cancel_their_own_socket() {
    let tree = sample();
    let ctx = Context::default();
    let mut q = Questions::default();
    for i in 0..4 {
        add(&mut q, &tree, i);
    }
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut agent = Connection::new(Agent::Api, None);
    agent.base = format!("http://{}/v1", server.local_addr().unwrap());
    agent.model = "local-test".into();
    server.set_nonblocking(true).unwrap();
    q.poll(&ctx, Some(&agent));
    assert!(matches!(q.entries[3].state, State::Queued(..)));
    add(&mut q, &tree, 1);
    assert_eq!(q.entries.len(), 4);
    assert!(matches!(q.entries[1].state, State::Thinking(_)));
    let mut sockets = std::collections::HashMap::new();
    let deadline = Instant::now() + Duration::from_secs(6);
    while sockets.len() < PARALLEL {
        if let Ok((socket, _)) = server.accept() {
            socket.set_nonblocking(false).unwrap();
            let request = receive(&socket);
            let id = q
                .entries
                .iter()
                .find(|e| request.contains(e.path.file_name().unwrap().to_str().unwrap()))
                .unwrap()
                .id;
            assert!(sockets.insert(id, socket).is_none());
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    // Finish the third request first. Leave the first two blocked.
    let json = serde_json::json!({"choices":[{"message":{"content":r#"{"contents":"third answer","purpose":"example","advice":"keep","candidate":false}"#}}]}).to_string();
    write!(
        sockets.get_mut(&3).unwrap(),
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{json}",
        json.len()
    )
    .unwrap();
    while q.entries[2].state.pending() {
        q.poll(&ctx, Some(&agent));
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(matches!(&q.entries[2].state, State::Answer(a) if a.contents=="third answer"));
    assert!(matches!(q.entries[3].state, State::Thinking(_)));
    q.entries.remove(0);
    let closed = sockets.get_mut(&1).unwrap().read(&mut [0; 1]);
    assert!(
        matches!(closed, Ok(0))
            || closed.is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset)
    );
    q.poll(&ctx, Some(&agent));
    assert!(matches!(q.entries[0].state, State::Thinking(_)));
    q.cancel_pending();
    assert_eq!(q.entries.len(), 1);
    assert_eq!(q.entries[0].id, 3);
}
