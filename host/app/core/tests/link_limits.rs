//! The link's limits on connections and bodies (2026-11-12 review, wave 1): idle and
//! oversized connections are dropped, and a TV is still answered.

mod common;

use common::*;
use futures_util::{SinkExt, StreamExt};
use pyrovision_host_core::host::PAIRED_ADDRESS_KEPT;
use pyrovision_host_core::link::{LinkLimits, BODY_LIMIT};
use pyrovision_host_core::util::now_unix;
use serde_json::json;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};

/// A second link server for `h`'s Host with `limits`; its address.
async fn limited_link(h: &Harness, limits: LinkLimits) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(pyrovision_host_core::link::serve_with(
        h.host.clone(),
        listener,
        limits,
    ));
    addr
}

/// A connection to `to` from the loopback address `from` (127.0.0.0/8 is all loopback).
async fn connect_from(from: &str, to: SocketAddr) -> TcpStream {
    let s = TcpSocket::new_v4().unwrap();
    s.bind(format!("{from}:0").parse().unwrap()).unwrap();
    s.connect(to).await.unwrap()
}

/// Whether the server closed `s` within `within` (end of stream or a reset).
async fn closed_within(s: &mut TcpStream, within: Duration) -> bool {
    let mut buf = [0u8; 4096];
    let deadline = tokio::time::Instant::now() + within;
    loop {
        match tokio::time::timeout_at(deadline, s.read(&mut buf)).await {
            Err(_) => return false,
            Ok(Ok(0)) | Ok(Err(_)) => return true,
            Ok(Ok(_)) => continue,
        }
    }
}

/// `GET /v1/hello` over `s` as HTTP/1.1 (keep-alive); the status line.
async fn hello_over(s: &mut TcpStream) -> String {
    s.write_all(b"GET /v1/hello HTTP/1.1\r\nHost: 127.0.0.1:47970\r\n\r\n")
        .await
        .unwrap();
    let mut buf = vec![0u8; 4096];
    let n = tokio::time::timeout(Duration::from_secs(3), s.read(&mut buf))
        .await
        .expect("an answer in time")
        .unwrap();
    String::from_utf8_lossy(&buf[..n])
        .lines()
        .next()
        .unwrap_or("")
        .to_string()
}

fn short_limits() -> LinkLimits {
    LinkLimits {
        max_connections: 8,
        max_per_address: 4,
        paired_reserve: 0,
        first_byte: Duration::from_millis(300),
        // Above `idle`: these tests see the idle time
        header_read: Duration::from_secs(5),
        body_read: Duration::from_secs(5),
        idle: Duration::from_millis(800),
    }
}

#[tokio::test]
async fn quiet_connections_are_closed() {
    let h = Harness::new().await;
    let link = limited_link(&h, short_limits()).await;
    // Nothing sent: closed after the first-byte time
    let mut s = connect_from("127.0.0.1", link).await;
    assert!(!closed_within(&mut s, Duration::from_millis(100)).await);
    assert!(closed_within(&mut s, Duration::from_secs(2)).await);
    // Answered, then quiet: closed after the idle time, not before
    let mut s = connect_from("127.0.0.1", link).await;
    assert_eq!(hello_over(&mut s).await, "HTTP/1.1 200 OK");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(hello_over(&mut s).await, "HTTP/1.1 200 OK");
    assert!(closed_within(&mut s, Duration::from_secs(3)).await);
}

#[tokio::test]
async fn idle_sockets_from_one_address_dont_lock_out_the_tv() {
    let h = Harness::new().await;
    let limits = LinkLimits {
        first_byte: Duration::from_secs(60),
        header_read: Duration::from_secs(60),
        body_read: Duration::from_secs(60),
        idle: Duration::from_secs(60),
        ..short_limits()
    };
    let link = limited_link(&h, limits).await;
    let mut held = vec![];
    for _ in 0..limits.max_per_address {
        held.push(connect_from("127.0.0.2", link).await);
    }
    // Let the server take them all
    tokio::time::sleep(Duration::from_millis(100)).await;
    // One more from that address is closed at once
    let mut extra = connect_from("127.0.0.2", link).await;
    assert!(closed_within(&mut extra, Duration::from_secs(2)).await);
    // The TV (another address) is still answered
    let r = h
        .http
        .get(format!("http://{link}/v1/hello"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    // A place given back is taken again
    held.pop();
    assert!(answered_soon("127.0.0.2", link).await);
}

#[tokio::test]
async fn connections_are_capped_in_all() {
    let h = Harness::new().await;
    let limits = LinkLimits {
        max_connections: 4,
        max_per_address: 4,
        paired_reserve: 0,
        first_byte: Duration::from_secs(60),
        header_read: Duration::from_secs(60),
        body_read: Duration::from_secs(60),
        idle: Duration::from_secs(60),
    };
    let link = limited_link(&h, limits).await;
    let mut held = vec![];
    for from in ["127.0.0.2", "127.0.0.2", "127.0.0.3", "127.0.0.3"] {
        held.push(connect_from(from, link).await);
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut extra = connect_from("127.0.0.4", link).await;
    assert!(closed_within(&mut extra, Duration::from_secs(2)).await);
    drop(held);
    assert!(answered_soon("127.0.0.4", link).await);
}

/// Whether a `GET /v1/hello` from `from` is answered 200 within about 5 s: the server frees
/// a place when it sees the connection close, which may take a moment on a busy machine.
async fn answered_soon(from: &str, link: SocketAddr) -> bool {
    asked_soon(
        from,
        link,
        "GET /v1/hello HTTP/1.1\r\nHost: 127.0.0.1:47970\r\n\r\n",
    )
    .await
}

/// Whether `request` from `from` is answered 200 within about 5 s ([`answered_soon`]).
async fn asked_soon(from: &str, link: SocketAddr, request: &str) -> bool {
    for _ in 0..50 {
        let mut s = connect_from(from, link).await;
        let asked = s.write_all(request.as_bytes()).await.is_ok();
        let mut buf = vec![0u8; 4096];
        if asked {
            if let Ok(Ok(n)) = tokio::time::timeout(Duration::from_secs(1), s.read(&mut buf)).await
            {
                if buf[..n].starts_with(b"HTTP/1.1 200 OK") {
                    return true;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

#[tokio::test]
async fn the_event_socket_outlives_the_idle_time_while_the_tv_pings() {
    let h = Harness::new().await;
    let token = h.pair("tv-ws").await;
    // The header time far below the socket's life: it never applies once upgraded
    let link = limited_link(
        &h,
        LinkLimits {
            header_read: Duration::from_millis(300),
            body_read: Duration::from_millis(300),
            ..short_limits()
        },
    )
    .await;
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
        format!("ws://{link}/v1/events").as_str(),
    )
    .unwrap();
    req.headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let first = ws.next().await.unwrap().unwrap();
    assert!(first.is_text());
    // Three idle times, pinging as the TV does (it pings every 15 s against 120 s)
    let until = tokio::time::Instant::now() + Duration::from_millis(2400);
    while tokio::time::Instant::now() < until {
        ws.send(tokio_tungstenite::tungstenite::Message::Ping(
            b"tv".to_vec().into(),
        ))
        .await
        .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(300);
        loop {
            match tokio::time::timeout_at(deadline, ws.next()).await {
                Err(_) => break,
                Ok(Some(Ok(m))) if m.is_pong() || m.is_text() => {}
                Ok(other) => panic!("the socket ended: {other:?}"),
            }
        }
    }
    // Quiet past the idle time: closed
    let end = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match ws.next().await {
                None | Some(Err(_)) => return,
                Some(Ok(m)) if m.is_close() => return,
                Some(Ok(_)) => {}
            }
        }
    })
    .await;
    assert!(end.is_ok(), "a quiet socket is closed");
}

#[tokio::test]
async fn bodies_have_a_size_limit_above_the_largest_real_one() {
    let h = Harness::new().await;
    // A pairing request with a certificate at its 16 KiB limit goes through
    let cert = format!(
        "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
        "A".repeat(16 * 1024 - 60)
    );
    assert!(cert.len() <= 16 * 1024);
    let post = |body: serde_json::Value| {
        let h = &h;
        async move {
            h.http
                .post(format!("{}/v1/pair/request", h.link))
                .json(&body)
                .send()
                .await
                .unwrap()
        }
    };
    let r = post(json!({"device_id": "tv-big", "device_name": "TV", "moonlight_cert": cert})).await;
    assert_eq!(r.status(), 200);
    let first = h.host.pending_pairings();
    assert_eq!(first.len(), 1);
    // Past the limit: 413, nothing read (the pending request from this address stays)
    let r = post(json!({"device_id": "tv-huge", "device_name": "TV",
                        "moonlight_cert": "A".repeat(BODY_LIMIT)}))
    .await;
    assert_eq!(r.status(), 413);
    let after = h.host.pending_pairings();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].request_id, first[0].request_id);
}

/// A sender that trickles its headers a byte at a time, each well inside the idle time, is
/// closed once the header time is up; a request sent at once is still answered.
#[tokio::test]
async fn headers_sent_slowly_are_cut_off() {
    let h = Harness::new().await;
    let limits = LinkLimits {
        first_byte: Duration::from_secs(60),
        header_read: Duration::from_secs(1),
        body_read: Duration::from_secs(1),
        idle: Duration::from_secs(60),
        ..short_limits()
    };
    let link = limited_link(&h, limits).await;
    let mut s = connect_from("127.0.0.2", link).await;
    let started = tokio::time::Instant::now();
    s.write_all(b"GET /v1/hello HTTP/1.1\r\nHost: 127.0.0.1:47970\r\n")
        .await
        .unwrap();
    let mut closed = false;
    // Up to 8 header times (a busy machine), a byte every 100 ms
    while started.elapsed() < Duration::from_secs(8) {
        if s.write_all(b"x").await.is_err()
            || closed_within(&mut s, Duration::from_millis(100)).await
        {
            closed = true;
            break;
        }
    }
    assert!(closed, "a connection trickling its headers is closed");
    assert!(
        started.elapsed() >= Duration::from_millis(900),
        "not before the header time: {:?}",
        started.elapsed()
    );
    let mut s = connect_from("127.0.0.2", link).await;
    assert_eq!(hello_over(&mut s).await, "HTTP/1.1 200 OK");
}

/// Loopback is never a paired device's address (every program on the PC shares it): a TV
/// that called from there gets no kept place, and is refused with the other addresses once
/// theirs are full. The places themselves: `link::limits::tests`.
#[tokio::test]
async fn loopback_gets_no_place_kept_for_paired_devices() {
    let h = Harness::new().await;
    let token = h.pair("tv-reserve").await;
    let limits = LinkLimits {
        max_connections: 6,
        max_per_address: 4,
        paired_reserve: 2,
        first_byte: Duration::from_secs(60),
        header_read: Duration::from_secs(60),
        body_read: Duration::from_secs(60),
        idle: Duration::from_secs(60),
    };
    let link = limited_link(&h, limits).await;
    let status = format!(
        "GET /v1/status HTTP/1.1\r\nHost: 127.0.0.1:47970\r\nAuthorization: Bearer {token}\r\n\r\n"
    );
    assert!(asked_soon("127.0.0.5", link, &status).await);
    assert!(!h.host.is_paired_address("127.0.0.5".parse().unwrap()));
    // Unknown addresses fill their places (6 - 2): the TV on loopback is one of them
    let mut held = vec![];
    for from in ["127.0.0.2", "127.0.0.2", "127.0.0.3", "127.0.0.3"] {
        held.push(connect_from(from, link).await);
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut tv = connect_from("127.0.0.5", link).await;
    assert!(
        closed_within(&mut tv, Duration::from_secs(2)).await,
        "loopback can't take a kept place"
    );
    drop(held);
    assert!(asked_soon("127.0.0.5", link, &status).await);
}

/// A paired device's last address counts until the device was unseen for
/// [`PAIRED_ADDRESS_KEPT`] (the router may have given it to another device by then), on a
/// clock the test sets; a new request from it counts again.
#[tokio::test]
async fn a_paired_address_is_forgotten_after_days_unseen() {
    let h = Harness::new().await;
    let token = h.pair("tv-away").await;
    let ip: IpAddr = "192.0.2.40".parse().unwrap();
    assert!(h.host.authenticate_from(&token, Some(ip)).is_some());
    let seen = now_unix();
    assert!(h.host.is_paired_address_at(ip, seen));
    assert!(h
        .host
        .is_paired_address_at(ip, seen + PAIRED_ADDRESS_KEPT - 120));
    assert!(!h
        .host
        .is_paired_address_at(ip, seen + PAIRED_ADDRESS_KEPT + 120));
    // Another address, or the same as IPv4-mapped IPv6: as before
    assert!(!h
        .host
        .is_paired_address_at("192.0.2.41".parse().unwrap(), seen));
    assert!(h
        .host
        .is_paired_address_at("::ffff:192.0.2.40".parse().unwrap(), seen));
    // Loopback never, also as a device's last address
    let lo: IpAddr = "127.0.0.1".parse().unwrap();
    assert!(h.host.authenticate_from(&token, Some(lo)).is_some());
    assert!(!h.host.is_paired_address_at(lo, now_unix()));
    assert!(!h
        .host
        .is_paired_address_at("::ffff:127.0.0.1".parse().unwrap(), now_unix()));
}

/// A request whose body trickles in, a byte well inside the idle time, is answered `408`
/// and its connection closed once the body time is up, so it gives its place back; a body
/// sent at once is still read.
#[tokio::test]
async fn bodies_sent_slowly_are_cut_off() {
    let h = Harness::new().await;
    let limits = LinkLimits {
        first_byte: Duration::from_secs(60),
        header_read: Duration::from_secs(60),
        body_read: Duration::from_secs(1),
        idle: Duration::from_secs(60),
        ..short_limits()
    };
    let link = limited_link(&h, limits).await;
    let body = json!({"device_id": "tv-slow", "device_name": "TV"}).to_string();
    let head = format!(
        "POST /v1/pair/request HTTP/1.1\r\nHost: 127.0.0.1:47970\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let mut s = connect_from("127.0.0.2", link).await;
    let started = tokio::time::Instant::now();
    s.write_all(head.as_bytes()).await.unwrap();
    let mut answer = vec![];
    let mut buf = [0u8; 4096];
    let mut closed = false;
    // A byte every 100 ms (over 4 body times), never the whole body; then up to 8 body
    // times in all (a busy machine) for the answer and the close
    let mut bytes = body.as_bytes()[..body.len() - 1].iter();
    while started.elapsed() < Duration::from_secs(8) {
        if let Some(byte) = bytes.next() {
            if s.write_all(&[*byte]).await.is_err() {
                closed = true;
                break;
            }
        }
        match tokio::time::timeout(Duration::from_millis(100), s.read(&mut buf)).await {
            Err(_) => {}
            Ok(Ok(0)) | Ok(Err(_)) => {
                closed = true;
                break;
            }
            Ok(Ok(n)) => answer.extend_from_slice(&buf[..n]),
        }
    }
    let elapsed = started.elapsed();
    assert!(closed, "a connection trickling its body is closed");
    assert!(
        elapsed >= Duration::from_millis(900),
        "not before the body time: {elapsed:?}"
    );
    let answer = String::from_utf8_lossy(&answer);
    assert!(
        answer.starts_with("HTTP/1.1 408 Request Timeout"),
        "{answer}"
    );
    assert!(answer.contains("request_timeout"), "{answer}");
    assert!(h.host.pending_pairings().is_empty());
    // A body sent at once is read
    let r = h
        .http
        .post(format!("http://{link}/v1/pair/request"))
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(h.host.pending_pairings().len(), 1);
}

/// The event socket's message limit (`max_message_size` and `max_frame_size`, A3): a message
/// over [`BODY_LIMIT`], in one frame or in several each under it, ends the socket; one under
/// it is read and the socket stays.
#[tokio::test]
async fn event_socket_messages_over_the_limit_end_it() {
    use tokio_tungstenite::tungstenite::protocol::frame::{
        coding::{Data, OpCode},
        Frame,
    };
    use tokio_tungstenite::tungstenite::Message;
    let h = Harness::new().await;
    let token = h.pair("tv-ws-big").await;
    let link = limited_link(
        &h,
        LinkLimits {
            idle: Duration::from_secs(60),
            ..short_limits()
        },
    )
    .await;
    let open = || async {
        let mut req =
            tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
                format!("ws://{link}/v1/events").as_str(),
            )
            .unwrap();
        req.headers_mut()
            .insert("authorization", format!("Bearer {token}").parse().unwrap());
        let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
        assert!(ws.next().await.unwrap().unwrap().is_text());
        ws
    };
    // Whether the server ends the socket within 5 s (a send may already fail)
    async fn ended<S>(ws: &mut S) -> bool
    where
        S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
    {
        let r = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match ws.next().await {
                    None | Some(Err(_)) => return,
                    Some(Ok(m)) if m.is_close() => return,
                    Some(Ok(_)) => {}
                }
            }
        })
        .await;
        r.is_ok()
    }
    // Under the limit: read, and a ping after it is answered
    let mut ws = open().await;
    ws.send(Message::Binary(vec![7u8; BODY_LIMIT - 1024].into()))
        .await
        .unwrap();
    ws.send(Message::Ping(b"after".to_vec().into()))
        .await
        .unwrap();
    let pong = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await {
                Some(Ok(m)) if m.is_pong() => return true,
                Some(Ok(_)) => {}
                _ => return false,
            }
        }
    })
    .await;
    assert_eq!(pong.ok(), Some(true), "a message under the limit is read");
    // One frame over it
    let mut ws = open().await;
    let _ = ws
        .send(Message::Binary(vec![7u8; BODY_LIMIT + 1].into()))
        .await;
    assert!(
        ended(&mut ws).await,
        "one frame over the limit ends the socket"
    );
    // Three frames, each half the limit: the message is over it
    let mut ws = open().await;
    let half = BODY_LIMIT / 2;
    let frames = [
        Frame::message(vec![7u8; half], OpCode::Data(Data::Binary), false),
        Frame::message(vec![7u8; half], OpCode::Data(Data::Continue), false),
        Frame::message(vec![7u8; half], OpCode::Data(Data::Continue), true),
    ];
    for f in frames {
        if ws.send(Message::Frame(f)).await.is_err() {
            break;
        }
    }
    assert!(
        ended(&mut ws).await,
        "a fragmented message over the limit ends the socket"
    );
}
